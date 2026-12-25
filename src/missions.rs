//! Missions given to the master through the API: an objective, a measurable criterion, and an
//! object a client (Talixio AI Assistant) can follow: identifier, state, result, spend, and a
//! short summary of the master's thread while it worked on it.
//!
//! A mission reaches the master as a message of its own (`Input::Mission`). The master closes
//! it with the `finish_api_mission` tool, as a child closes its mission with `finish_mission`.
//! A client can stop it; the master is told, and the mission is closed as `stopped`.
//!
//! Spend is the tokens of the whole tree between the start and the end of the mission: when
//! several missions run at once, each one's figure includes the others' work. The assistant
//! should read it as an upper bound.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::node::{Input, Node};
use crate::protocol::NodeInfo;

/// Missions running at once, at most.
pub const MAX_RUNNING: usize = 20;
const MAX_OBJECTIVE: usize = 8_000;
const MAX_CRITERION: usize = 4_000;
const MAX_RESULT: usize = 20_000;
/// Lines of the master's thread shown with a mission.
const THREAD_LINES: usize = 20;
/// Kinds of the master's events that make its thread.
const THREAD_KINDS: [&str; 5] = ["message", "report", "spawn", "tool", "error"];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mission {
    pub id: String,
    pub objective: String,
    #[serde(default)]
    pub criterion: String,
    /// The API token that gave it (`owner` for the master's own token).
    pub from: String,
    /// `running`, `achieved`, `impossible` or `stopped`.
    pub state: String,
    pub created_ms: u64,
    #[serde(default)]
    pub finished_ms: Option<u64>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub evidence: Option<String>,
    /// Tokens of the whole tree when the mission started.
    pub tokens_at_start: u64,
    /// Tokens of the whole tree spent while it ran; set when it ends.
    #[serde(default)]
    pub tokens_spent: Option<u64>,
    /// The journal's last event when it started, and when it ended.
    pub journal_from: u64,
    #[serde(default)]
    pub journal_to: Option<u64>,
}

/// Tokens of an agent and all its descendants.
pub fn tree_tokens(info: &NodeInfo) -> u64 {
    info.tokens_used.saturating_add(info.children.iter().map(tree_tokens).sum())
}

fn save(node: &Node, mission: &Mission) -> Result<(), String> {
    let text = serde_json::to_string(mission).map_err(|e| e.to_string())?;
    node.store.mission_save(&mission.id, &text, mission.created_ms)
}

fn load(node: &Node, id: &str) -> Option<Mission> {
    node.store.mission(id).and_then(|text| serde_json::from_str(&text).ok())
}

fn all(node: &Node, limit: usize) -> Vec<Mission> {
    node.store.missions(limit).into_iter().filter_map(|text| serde_json::from_str(&text).ok()).collect()
}

/// How long a mission may run before it is closed as `expired` (one left behind by a restart
/// would otherwise hold a slot for ever).
pub const MAX_AGE_MS: u64 = 7 * 24 * 3600 * 1000;

/// The missions still running; those past `MAX_AGE_MS` are closed on the way.
pub fn running(node: &Node) -> Vec<Mission> {
    let now = crate::now_ms();
    let (live, old): (Vec<Mission>, Vec<Mission>) =
        all(node, 1000).into_iter().filter(|m| m.state == "running").partition(|m| now.saturating_sub(m.created_ms) < MAX_AGE_MS);
    for mission in old {
        let id = mission.id.clone();
        if close(node, mission, "expired", "closed after seven days without an end".into(), None).is_ok() {
            node.emit("input", format!("mission {id} expired after seven days"));
        }
    }
    live
}

/// The mission a delivered file belongs to: the one named, while it runs (a branch adds nothing to
/// what a person already read), or the only one running; empty when that cannot be told.
pub fn for_delivery(node: &Node, id: &str) -> Result<String, String> {
    if !id.is_empty() {
        return running(node).into_iter().find(|m| m.id == id).map(|m| m.id).ok_or_else(|| format!("no running mission {}", crate::clean(id, 20, false)));
    }
    Ok(match running(node).as_slice() {
        [only] => only.id.clone(),
        _ => String::new(),
    })
}

fn last_event(node: &Node) -> u64 {
    node.activity.as_ref().map(|log| log.last_id()).unwrap_or(0)
}

/// A mission as the API shows it: with its live spend while it runs, and the master's thread.
fn view(node: &Node, mission: &Mission, thread: bool) -> Value {
    let spent = mission.tokens_spent.unwrap_or_else(|| tree_tokens(&node.snapshot()).saturating_sub(mission.tokens_at_start));
    let mut out = json!({
        "id": mission.id,
        "objective": mission.objective,
        "criterion": mission.criterion,
        "from": mission.from,
        "state": mission.state,
        "created_ms": mission.created_ms,
        "finished_ms": mission.finished_ms,
        "result": mission.result,
        "evidence": mission.evidence,
        "tokens_spent": spent,
    });
    if thread {
        let lines: Vec<Value> = node
            .activity
            .as_ref()
            .map(|log| log.after(mission.journal_from, usize::MAX))
            .unwrap_or_default()
            .into_iter()
            .filter(|e| mission.journal_to.is_none_or(|to| e.id <= to))
            .filter(|e| e.agent_id == node.id && THREAD_KINDS.contains(&e.kind.as_str()))
            .map(|e| json!({ "ts_ms": e.ts_ms, "kind": e.kind, "text": crate::clean(&e.text, 500, true) }))
            .collect();
        let skip = lines.len().saturating_sub(THREAD_LINES);
        out["thread"] = json!(lines[skip..]);
        out["files"] = crate::delivery::list(node, Some(&mission.id));
    }
    out
}

/// Gives the master a mission, from the API. `from` names the token.
pub fn create(node: &Arc<Node>, body: &Value, from: &str) -> Result<Value, String> {
    let objective = body["objective"].as_str().map(str::trim).filter(|t| !t.is_empty()).ok_or("« objective » is missing")?;
    let criterion = body["criterion"].as_str().map(str::trim).unwrap_or("");
    if objective.chars().count() > MAX_OBJECTIVE || criterion.chars().count() > MAX_CRITERION {
        return Err(format!("objective: {MAX_OBJECTIVE} characters at most; criterion: {MAX_CRITERION}"));
    }
    if running(node).len() >= MAX_RUNNING {
        return Err(format!("{MAX_RUNNING} missions are already running: wait for one to end, or stop one"));
    }
    let mission = Mission {
        id: format!("m-{}", &crate::random_hex(1)[..12]),
        objective: crate::clean(objective, MAX_OBJECTIVE, true),
        criterion: crate::clean(criterion, MAX_CRITERION, true),
        from: crate::clean(from, 40, false),
        state: "running".into(),
        created_ms: crate::now_ms(),
        finished_ms: None,
        result: None,
        evidence: None,
        tokens_at_start: tree_tokens(&node.snapshot()),
        tokens_spent: None,
        journal_from: last_event(node),
        journal_to: None,
    };
    save(node, &mission)?;
    node.emit("input", format!("mission {} given by « {} »: {}", mission.id, mission.from, crate::clean(&mission.objective, 300, false)));
    let criterion = if mission.criterion.is_empty() { "(none given: choose a measurable one and say it in your result)".to_string() } else { mission.criterion.clone() };
    let _ = node.inbox.send(Input::Mission {
        id: mission.id.clone(),
        text: format!(
            "Objective: {}\nSuccess criterion: {criterion}\nWhen the criterion is met and checked, or the mission proves impossible, close it with finish_api_mission (id {}).",
            mission.objective, mission.id
        ),
    });
    Ok(view(node, &mission, false))
}

pub fn list(node: &Node) -> Value {
    json!({ "missions": all(node, 200).iter().map(|m| view(node, m, false)).collect::<Vec<_>>(), "max_running": MAX_RUNNING })
}

/// The monthly review (PRD J7-3): up to `n` missions closed in the last `days` days, drawn at
/// random, each with its result, evidence and the master's thread, for the person to check
/// whether what was claimed holds. Drawn anew on each call.
pub fn review(node: &Node, n: usize, days: u64) -> Value {
    let since = crate::now_ms().saturating_sub(days * 86_400_000);
    let mut pool: Vec<Mission> =
        all(node, 2000).into_iter().filter(|m| m.state != "running" && m.finished_ms.is_some_and(|f| f >= since)).collect();
    let closed = pool.len();
    // a partial Fisher–Yates draw, from random v4 UUIDs
    let n = n.min(pool.len());
    for i in 0..n {
        let roll = u64::from_str_radix(&crate::random_hex(1)[..15], 16).unwrap_or(0) as usize;
        let j = i + roll % (pool.len() - i);
        pool.swap(i, j);
    }
    pool.truncate(n);
    json!({ "days": days, "closed": closed, "drawn": pool.iter().map(|m| view(node, m, true)).collect::<Vec<_>>() })
}

pub fn get(node: &Node, id: &str) -> Option<Value> {
    load(node, id).map(|m| view(node, &m, true))
}

fn close(node: &Node, mut mission: Mission, state: &str, result: String, evidence: Option<String>) -> Result<Value, String> {
    mission.state = state.into();
    mission.finished_ms = Some(crate::now_ms());
    mission.result = Some(crate::clean(&result, MAX_RESULT, true));
    mission.evidence = evidence.map(|e| crate::clean(&e, MAX_RESULT, true));
    mission.tokens_spent = Some(tree_tokens(&node.snapshot()).saturating_sub(mission.tokens_at_start));
    mission.journal_to = Some(last_event(node));
    save(node, &mission)?;
    Ok(view(node, &mission, false))
}

/// The master closes a mission (tool `finish_api_mission`).
pub fn finish(node: &Node, id: &str, outcome: &str, summary: &str, evidence: &str) -> Result<String, String> {
    let state = match outcome {
        "achieved" | "impossible" => outcome,
        other => return Err(format!("unknown outcome: {} (achieved or impossible)", crate::clean(other, 20, false))),
    };
    let mission = load(node, id).ok_or_else(|| format!("no mission {}", crate::clean(id, 20, false)))?;
    if mission.state != "running" {
        return Err(format!("mission {id} is already closed ({})", mission.state));
    }
    close(node, mission, state, summary.to_string(), Some(evidence.to_string()))?;
    node.emit("report", format!("mission {id} {state}: {}", crate::clean(summary, 300, false)));
    Ok(format!("mission {id} closed ({state}); the client that gave it will read your result"))
}

/// A client stops a mission. The master is told to drop it.
pub fn stop(node: &Node, id: &str, by: &str) -> Result<Value, String> {
    let mission = load(node, id).ok_or_else(|| format!("no mission {}", crate::clean(id, 20, false)))?;
    if mission.state != "running" {
        return Err(format!("mission {id} is already closed ({})", mission.state));
    }
    let done = close(node, mission, "stopped", format!("stopped by « {} »", crate::clean(by, 40, false)), None)?;
    node.emit("input", format!("mission {id} stopped by « {} »", crate::clean(by, 40, false)));
    let _ = node.inbox.send(Input::System(format!(
        "Mission {id} was stopped by the person. Do not work on it any more; stop the agents you created only for it."
    )));
    Ok(done)
}

/// A day since 1970 as `YYYY-MM-DD` (UTC).
pub fn date(day: u64) -> String {
    // civil-from-days, after Howard Hinnant
    let z = day as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn days_read_as_dates() {
        assert_eq!(super::date(0), "1970-01-01");
        assert_eq!(super::date(20_804), "2026-12-17");
        assert_eq!(super::date(11_016), "2000-02-29");
    }
}
