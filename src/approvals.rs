//! Human approvals (D9): a command whose rule carries `approval = true` does not start until a
//! person said yes to this very run.
//!
//! The agent that wants to run it asks its parent, which asks its own, up to the master: no
//! parent can answer for a person. The master keeps the request (`/api/approvals`) and tells the
//! journal (kind `approval`). A client holding an `approve` token (Talixio AI Assistant, which
//! asks the person) or the owner answers it. The answer goes back down the same way. Without an
//! answer within `TIMEOUT`, the run is refused. A master that restarts forgets its waiting runs:
//! their requests are shown as `expired`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::node::Node;

/// How the answer to a run a person refused begins.
pub const REFUSED: &str = "a person refused this run";
/// How long a run waits for a person's answer.
pub const TIMEOUT: Duration = Duration::from_secs(3600);
/// Requests waiting at once, at most, in the whole tree.
pub const MAX_PENDING: usize = 50;
/// Requests waiting at once, at most, coming through one child (at every level of the tree): a
/// looping or hostile branch cannot take every slot nor flood the person.
pub const MAX_PER_CHILD: usize = 5;
/// How long after a person's yes the run may still ask for its secrets: it starts at once.
const GRANT: Duration = Duration::from_secs(120);
/// Requests kept and listed, answered or not.
const KEPT: usize = 500;

/// What an agent asks to run: shown to the person as it is, never interpreted.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    /// The agent's name, as the agent says it (the master adds the branch it came through).
    pub agent: String,
    pub program: String,
    pub args: Vec<String>,
    /// Why, in the agent's words: data for the person, not a reason to approve.
    #[serde(default)]
    pub reason: String,
}

impl Ask {
    /// Bounded and cleaned, at every level.
    pub fn bounded(mut self) -> Ask {
        self.agent = crate::clean(&self.agent, 80, false);
        self.program = crate::clean(&self.program, 300, false);
        self.args = self.args.iter().take(64).map(|a| crate::clean(a, 500, false)).collect();
        self.reason = crate::clean(&self.reason, 1000, true);
        self
    }

    /// Whether the person would see exactly what runs: no argument cut, dropped or cleaned of a
    /// character. A run that cannot be shown faithfully is refused, never asked for.
    pub fn faithful(&self) -> bool {
        let shown = self.clone().bounded();
        shown.program == self.program && shown.args == self.args
    }
}

/// At the master: the runs a person just approved, per branch and program. A gated command's secret is given once for
/// each of them, and never without one: the process that asks may lie about having asked for the approval.
#[derive(Default)]
pub struct Grants(Vec<(String, String, Instant)>);

impl Grants {
    pub fn add(&mut self, child_id: &str, program: &str) {
        self.0.retain(|(_, _, at)| at.elapsed() < GRANT);
        self.0.push((child_id.to_string(), program.to_string(), Instant::now()));
    }

    /// Uses up one approval of that program for that branch, if there is one.
    pub fn take(&mut self, child_id: &str, program: &str) -> bool {
        self.0.retain(|(_, _, at)| at.elapsed() < GRANT);
        let found = self.0.iter().position(|(child, granted, _)| child == child_id && granted == program);
        found.map(|i| self.0.remove(i)).is_some()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub id: String,
    pub ask: Ask,
    /// The chain of agents it came through, from the master's child down.
    pub via: String,
    /// `pending`, `approved`, `refused` or `expired`.
    pub state: String,
    pub created_ms: u64,
    #[serde(default)]
    pub answered_ms: Option<u64>,
    /// The token that answered (`owner` for the master's own).
    #[serde(default)]
    pub answered_by: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

fn save(node: &Node, request: &Request) {
    if let Ok(text) = serde_json::to_string(request) {
        let _ = node.store.approval_save(&request.id, &text, request.created_ms, KEPT);
    }
}

fn load(node: &Node, id: &str) -> Option<Request> {
    node.store.approval(id).and_then(|t| serde_json::from_str(&t).ok())
}

/// At the master: records the request and waits for a person's answer. `Ok` means approved.
pub async fn wait(node: &Arc<Node>, ask: Ask, via: String) -> Result<(), String> {
    if !ask.faithful() {
        return Err("this run cannot be shown to a person as it is (too many or too long arguments, or control characters): refused".into());
    }
    let ask = ask.bounded();
    let (id, rx) = {
        let mut waiting = node.approvals.lock().unwrap();
        if waiting.len() >= MAX_PENDING {
            return Err(format!("{MAX_PENDING} approvals are already waiting for a person: try again later"));
        }
        let id = format!("ap-{}", &crate::random_hex(1)[..12]);
        let (tx, rx) = oneshot::channel();
        waiting.insert(id.clone(), tx);
        (id, rx)
    };
    let request = Request { id: id.clone(), ask: ask.clone(), via: crate::clean(&via, 300, false), state: "pending".into(), created_ms: crate::now_ms(), answered_ms: None, answered_by: None, note: None };
    save(node, &request);
    node.emit(
        "approval",
        format!("approval {id} asked by « {} » (via {}): {} {}", ask.agent, request.via, ask.program, serde_json::to_string(&ask.args).unwrap_or_default()),
    );
    let answer = tokio::time::timeout(TIMEOUT, rx).await;
    node.approvals.lock().unwrap().remove(&id);
    match answer {
        Ok(Ok(answer)) => answer,
        _ => {
            if let Some(mut request) = load(node, &id).filter(|r| r.state == "pending") {
                request.state = "expired".into();
                request.answered_ms = Some(crate::now_ms());
                save(node, &request);
            }
            node.emit("approval", format!("approval {id} expired without an answer"));
            Err(format!("no one approved this run within {} minutes: it was not started", TIMEOUT.as_secs() / 60))
        }
    }
}

/// A person's answer, through the API.
pub fn answer(node: &Node, id: &str, body: &Value, by: &str) -> Result<Value, String> {
    let approve = match body["decision"].as_str() {
        Some("approve") => true,
        Some("refuse") => false,
        _ => return Err("« decision »: approve or refuse".into()),
    };
    let mut request = load(node, id).ok_or_else(|| format!("no approval {}", crate::clean(id, 20, false)))?;
    let waiter = node.approvals.lock().unwrap().remove(id);
    let Some(waiter) = waiter.filter(|_| request.state == "pending") else {
        return Err(format!("approval {id} is no longer waiting ({})", if request.state == "pending" { "expired" } else { &request.state }));
    };
    let note = body["note"].as_str().map(|n| crate::clean(n, 1000, true)).filter(|n| !n.is_empty());
    request.state = if approve { "approved" } else { "refused" }.into();
    request.answered_ms = Some(crate::now_ms());
    request.answered_by = Some(crate::clean(by, 40, false));
    request.note = note.clone();
    save(node, &request);
    node.emit("approval", format!("approval {id} {} by « {} »", request.state, crate::clean(by, 40, false)));
    let _ = waiter.send(if approve {
        Ok(())
    } else {
        Err(format!("{REFUSED}{}", note.map(|n| format!(": {n}")).unwrap_or_default()))
    });
    Ok(view(node, &request))
}

fn view(node: &Node, request: &Request) -> Value {
    let mut out = serde_json::to_value(request).unwrap_or_default();
    // a request still marked pending with no one waiting was left by a restart
    if request.state == "pending" && !node.approvals.lock().unwrap().contains_key(&request.id) {
        out["state"] = json!("expired");
    }
    out
}

pub fn list(node: &Node) -> Value {
    let all: Vec<Value> = node.store.approvals(200).iter().filter_map(|t| serde_json::from_str::<Request>(t).ok()).map(|r| view(node, &r)).collect();
    let pending = all.iter().filter(|r| r["state"] == "pending").count();
    json!({ "approvals": all, "pending": pending, "timeout_s": TIMEOUT.as_secs() })
}

#[cfg(test)]
mod tests {
    use super::{Ask, Grants};

    fn ask(args: Vec<String>) -> Ask {
        Ask { agent: "a".into(), program: "/opt/packs/mail/send".into(), args, reason: String::new() }
    }

    #[test]
    fn an_approval_opens_one_run_of_one_program_in_one_branch() {
        let mut grants = Grants::default();
        assert!(!grants.take("a-1", "/p/send"));
        grants.add("a-1", "/p/send");
        assert!(!grants.take("a-2", "/p/send") && !grants.take("a-1", "/p/other"));
        assert!(grants.take("a-1", "/p/send") && !grants.take("a-1", "/p/send"));
    }

    #[test]
    fn a_run_that_cannot_be_shown_as_it_is_is_never_asked_for() {
        assert!(ask(vec!["hello".into(), "a b".into()]).faithful());
        // a hidden header, a zero-width character, an argument cut, an argument dropped
        assert!(!ask(vec!["subject\nBcc: someone@example.org".into()]).faithful());
        assert!(!ask(vec!["pay\u{200B}ee".into()]).faithful());
        assert!(!ask(vec!["x".repeat(501)]).faithful());
        assert!(!ask((0..65).map(|i| i.to_string()).collect()).faithful());
    }
}
