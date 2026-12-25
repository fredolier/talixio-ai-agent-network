//! The harness: what the loop of an agent does around its model, the same for every provider.
//!
//! It holds no right and grants none. Each part can be switched off (`[harness] off`), so that
//! `bench/` measures what it brings to a given model:
//! - `repair`: calls that a model writes badly are read as what they are (`model/repair.rs`)
//! - `fold`: old tool results are cut once the conversation is long
//! - `repeat`: a call that keeps failing the same way is not run for ever
//! - `evidence`: a mission is not concluded on files that are not there
//! - `budget`: an agent is told, once, that its token budget is about to end

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::copied::CUT_MARK;
use crate::model::{Block, Message, Role, ToolSpec};
use crate::policy::Capabilities;

/// Characters a token stands for, on average: no tokenizer is common to all the models.
const CHARS_PER_TOKEN: usize = 4;
/// Messages of results never cut: what the model has just read, or not read yet.
const KEPT_RESULTS: usize = 4;
/// What stays of a result once cut, and the length under which cutting saves nothing.
const CUT_TO: usize = 300;
const WORTH_CUTTING: usize = 1_000;
/// Same call, same failure: from this one on the model is told, then the call is no longer run.
const WARN_AT: usize = 3;
const STOP_AT: usize = 5;
/// Paths of a report looked at, at most.
const MAX_PATHS: usize = 50;
/// Calls an agent keeps to hand over its work, once told that its budget ends: a last check, the push, the report.
const LAST_CALLS: u64 = 8;
/// Calls it keeps whatever their size: the push, the report, and one to spare.
const SURE_CALLS: u64 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Part {
    Repair,
    Fold,
    Repeat,
    Evidence,
    Budget,
}

impl Part {
    /// Its name, as the configuration and the journal write it.
    pub fn name(self) -> &'static str {
        match self {
            Part::Repair => "repair",
            Part::Fold => "fold",
            Part::Repeat => "repeat",
            Part::Evidence => "evidence",
            Part::Budget => "budget",
        }
    }
}

/// `[harness]` of the master's configuration, handed down from parent to child.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HarnessConfig {
    /// Size of a conversation, in tokens (estimated), beyond which its old tool results are cut. To
    /// lower for a model with a small window. The default fits a window of 128,000 tokens, with
    /// room for the instructions, the tools and the answer.
    pub context_tokens: usize,
    /// Parts switched off.
    pub off: Vec<Part>,
}

impl Default for HarnessConfig {
    fn default() -> Self {
        Self { context_tokens: 90_000, off: Vec::new() }
    }
}

impl HarnessConfig {
    pub fn on(&self, part: Part) -> bool {
        !self.off.contains(&part)
    }
}

fn size(block: &Block) -> usize {
    match block {
        Block::Text { text } => text.len(),
        Block::ToolUse { input, .. } => input.to_string().len(),
        Block::ToolResult { content, .. } => content.len(),
        Block::Image { data, .. } => data.len(),
    }
}

/// Cuts the oldest tool results of a conversation that has grown past the limit, down to half of
/// it: cutting changes the start of the conversation, which the provider's cache then loses, so it
/// is done rarely and by a lot. Returns how many results were cut.
pub fn fold(history: &mut [Message], context_tokens: usize) -> usize {
    let limit = context_tokens.saturating_mul(CHARS_PER_TOKEN);
    let mut total: usize = history.iter().flat_map(|m| &m.content).map(size).sum();
    if total <= limit {
        return 0;
    }
    let holds_results = |m: &Message| m.role == Role::User && m.content.iter().any(|b| matches!(b, Block::ToolResult { .. }));
    let with_results = history.iter().filter(|m| holds_results(m)).count();
    let mut cut = 0;
    for message in history.iter_mut().filter(|m| holds_results(m)).take(with_results.saturating_sub(KEPT_RESULTS)) {
        for block in &mut message.content {
            if total <= limit / 2 {
                return cut;
            }
            let Block::ToolResult { content, .. } = block else { continue };
            let length = content.chars().count();
            if length < WORTH_CUTTING {
                continue;
            }
            let start: String = content.chars().take(CUT_TO).collect();
            let short = format!("{start}\n{CUT_MARK} {length} characters in all. If you need the rest and the call only reads, make it again.]");
            total = total.saturating_sub(content.len()) + short.len();
            *content = short;
            cut += 1;
        }
    }
    cut
}

/// What an agent is told once its budget only has room for a few more calls like the last one, which cost `last`
/// tokens. By nine tenths at the latest, however small its calls. Not before two thirds, unless they are so large that the
/// last ones would be refused: a call leaves only if its whole size, and an answer, still fit.
pub fn budget_notice(limit: u64, spent: u64, last: u64) -> Option<String> {
    let left = limit.saturating_sub(spent);
    let kept = last.saturating_mul(LAST_CALLS).clamp(limit / 10, limit / 3).max(last.saturating_add(crate::node::ANSWER_TOKENS).saturating_mul(SURE_CALLS));
    (left <= kept).then(|| {
        format!(
            "Your token budget is about to end: about {left} tokens left of {limit}, and your last call used {last}. Past it, none of your calls is answered any more, and what you have not handed over is lost. Start nothing new. Put what is done in a state that works, hand it over now the way your role says (send, push, save), without skipping an approval or a check your role asks for. Then conclude your mission and say plainly what is missing."
        )
    })
}

/// What the harness remembers during one turn of an agent.
#[derive(Default)]
pub struct Watch {
    /// Failures in a row of a same call, since something last worked.
    failures: HashMap<(String, String), usize>,
    /// Paths already reported missing: said once, the agent may have meant it.
    reported: BTreeSet<PathBuf>,
}

impl Watch {
    /// Before a call: why it is not run again, if it only ever fails.
    pub fn refuse(&self, name: &str, input: &Value) -> Option<String> {
        let failed = *self.failures.get(&(name.to_string(), input.to_string()))?;
        (failed >= STOP_AT).then(|| {
            format!("not run: this same call has already failed {failed} times and nothing else worked in between. Do something different, ask for what is missing, or conclude that it is impossible as things stand.")
        })
    }

    /// After a call: counts it, and adds to a failure what helps the model out of it.
    pub fn after(&mut self, name: &str, input: &Value, outcome: Result<String, String>, tools: &[ToolSpec]) -> Result<String, String> {
        let mut error = match outcome {
            Ok(output) => {
                self.failures.clear();
                return Ok(output);
            }
            Err(error) => error,
        };
        if !tools.iter().any(|tool| tool.name == name) {
            error.push_str(&format!("\nYour tools are: {}.", tools.iter().map(|tool| tool.name.as_str()).collect::<Vec<_>>().join(", ")));
        }
        let failed = self.failures.entry((name.to_string(), input.to_string())).or_default();
        *failed += 1;
        if *failed >= WARN_AT {
            error.push_str(&format!("\nThis same call has now failed {failed} times: making it again will not change the answer. Read the error, and change the arguments or the way."));
        }
        Err(error)
    }

    /// Before a mission is concluded as achieved: the files its report names, in the agent's own
    /// directories, that are missing or empty. Each is reported once.
    pub fn unproven(&mut self, name: &str, input: &Value, caps: &Capabilities, denied: &[PathBuf]) -> Option<String> {
        if !matches!(name, "finish_mission" | "finish_api_mission") || input["outcome"] != "achieved" {
            return None;
        }
        let report = format!("{}\n{}", input["summary"].as_str().unwrap_or(""), input["evidence"].as_str().unwrap_or(""));
        let missing: Vec<PathBuf> = paths_in(&report)
            .into_iter()
            .filter(|path| caps.resolve_own(path, denied).is_some_and(|real| real.symlink_metadata().map_or(true, |meta| meta.is_file() && meta.len() == 0)))
            .filter(|path| self.reported.insert(path.clone()))
            .collect();
        (!missing.is_empty()).then(|| {
            format!(
                "mission not concluded yet: your report names files that are missing or empty on this machine: {}. Check them, produce what is missing or correct the report, then conclude again. If this is what you meant (a file you deleted, a file on another machine), conclude again with the same report.",
                missing.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
            )
        })
    }
}

/// The absolute paths a text names, without `..` (they would be judged elsewhere than they lead).
fn paths_in(text: &str) -> BTreeSet<PathBuf> {
    text.split(|c: char| c.is_whitespace() || "\"'`«»()[]<>,;|".contains(c))
        .map(|word| word.trim_end_matches(['.', ':', '!', '?', '*']))
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && crate::policy::check_plain_path(path).is_ok())
        .take(MAX_PATHS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn exchange(n: usize, content: &str) -> [Message; 2] {
        let id = format!("c{n}");
        [
            Message { role: Role::Assistant, raw: None, content: vec![Block::ToolUse { id: id.clone(), name: "read_file".into(), input: json!({ "path": format!("/{n}") }) }] },
            Message::user(vec![Block::ToolResult { tool_use_id: id, content: content.into(), is_error: false }]),
        ]
    }

    fn results(history: &[Message]) -> Vec<usize> {
        history.iter().flat_map(|m| &m.content).filter_map(|b| match b { Block::ToolResult { content, .. } => Some(content.len()), _ => None }).collect()
    }

    #[test]
    fn a_long_conversation_loses_its_oldest_results_and_nothing_else() {
        let long = "é".repeat(2_000); // 4,000 bytes
        let mut history = vec![Message::user(vec![Block::Text { text: "the mission".into() }])];
        for n in 0..10 {
            history.extend(exchange(n, if n == 1 { "short" } else { &long }));
        }
        let before = serde_json::to_value(&history).unwrap();
        assert_eq!(fold(&mut history, 10_000), 0, "under the limit, nothing moves");
        assert_eq!(serde_json::to_value(&history).unwrap(), before);

        let cut = fold(&mut history, 8_000);
        let sizes = results(&history);
        assert_eq!(cut, 5, "{sizes:?}");
        assert_eq!(sizes[1], "short".len());
        assert!(sizes[..6].iter().all(|s| *s < 1_000), "{sizes:?}");
        assert!(sizes[6..].iter().all(|s| *s == long.len()), "the last four are whole: {sizes:?}");
        assert_eq!(history[0].text(), "the mission");
        assert_eq!(history.len(), 21, "each call keeps its result");
        // what is cut already is not cut again, even when it is still too long
        assert_eq!(fold(&mut history, 1_000), 0);
    }

    #[test]
    fn it_stops_cutting_at_half_the_limit() {
        let mut history: Vec<Message> = (0..20).flat_map(|n| exchange(n, &"x".repeat(4_000))).collect();
        let cut = fold(&mut history, 19_000);
        assert!((11..=13).contains(&cut), "{cut}");
    }

    #[test]
    fn a_call_that_only_fails_is_said_then_no_longer_run() {
        let tools = [ToolSpec { name: "read_file".into(), description: String::new(), parameters: json!({}) }];
        let (mut watch, input) = (Watch::default(), json!({ "path": "/a" }));
        let fail = |watch: &mut Watch, input: &Value| watch.after("read_file", input, Err("no such file".into()), &tools).unwrap_err();
        assert_eq!(fail(&mut watch, &input), "no such file");
        // another failing call in between does not hide the loop
        fail(&mut watch, &json!({ "path": "/b" }));
        assert_eq!(fail(&mut watch, &input), "no such file");
        assert!(fail(&mut watch, &input).contains("3 times"));
        fail(&mut watch, &input);
        assert!(watch.refuse("read_file", &input).is_none());
        fail(&mut watch, &input);
        assert!(watch.refuse("read_file", &input).unwrap().contains("not run"));
        assert!(watch.refuse("read_file", &json!({ "path": "/b" })).is_none());
        // something worked (a file written, a test repaired): the same call is worth making again
        watch.after("read_file", &json!({ "path": "/c" }), Ok("text".into()), &tools).unwrap();
        assert!(watch.refuse("read_file", &input).is_none());
    }

    #[test]
    fn an_unknown_tool_is_answered_with_the_known_ones() {
        let tools = ["read_file", "list_dir"].map(|name| ToolSpec { name: name.into(), description: String::new(), parameters: json!({}) });
        let error = Watch::default().after("read", &json!({}), Err("unknown".into()), &tools).unwrap_err();
        assert!(error.contains("read_file, list_dir"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn a_report_on_files_that_are_not_there_is_sent_back_once() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        std::fs::write(dir.join("full.md"), "text").unwrap();
        std::fs::write(dir.join("empty.md"), "").unwrap();
        std::fs::create_dir(dir.join("folder")).unwrap();
        let caps = Capabilities { fs_write: vec![dir.clone()], ..Default::default() };
        let d = dir.display();
        let report = |evidence: String| json!({ "outcome": "achieved", "summary": "done", "evidence": evidence });
        let mut watch = Watch::default();

        assert!(watch.unproven("finish_mission", &report(format!("see {d}/full.md, and {d}/folder.")), &caps, &[]).is_none());
        let claim = report(format!("`{d}/full.md`, «{d}/absent.md», ({d}/empty.md)."));
        let refused = watch.unproven("finish_mission", &claim, &caps, &[]).unwrap();
        assert!(refused.contains("absent.md") && refused.contains("empty.md") && !refused.contains("full.md"), "{refused}");
        assert!(watch.unproven("finish_mission", &claim, &caps, &[]).is_none(), "said once");

        // outside its directories, nothing is said of what exists or not
        assert!(watch.unproven("finish_mission", &report(format!("/etc/nothing-here {d}/../elsewhere")), &caps, &[]).is_none());
        let denied = [dir.join("state")];
        assert!(watch.unproven("finish_mission", &report(format!("{d}/state/key")), &caps, &denied).is_none(), "nor of what is kept from it");
        // a link leads out: the same silence whether something is there or not, at any depth
        std::fs::create_dir(dir.join("own")).unwrap();
        let caps = Capabilities { fs_write: vec![dir.join("own")], ..Default::default() };
        let own = dir.join("own").display().to_string();
        std::os::unix::fs::symlink(&dir, dir.join("own/out")).unwrap();
        std::os::unix::fs::symlink(dir.join("nowhere"), dir.join("own/broken")).unwrap();
        for path in ["out/absent.md", "out/empty.md", "out/absent/deep.md", "broken", "broken/deep.md"] {
            assert!(watch.unproven("finish_mission", &report(format!("{own}/{path}")), &caps, &[]).is_none(), "{path}");
        }
        assert!(watch.unproven("finish_mission", &report(format!("{own}/none/deep.md")), &caps, &[]).is_some());
        // giving up is always possible, and no other tool is concerned
        let mut gave_up = report(format!("{d}/other.md"));
        assert!(watch.unproven("ask_parent", &gave_up, &caps, &[]).is_none());
        gave_up["outcome"] = json!("impossible");
        assert!(watch.unproven("finish_mission", &gave_up, &caps, &[]).is_none());
    }

    #[test]
    fn the_end_of_a_budget_is_told_while_there_is_room_to_hand_over() {
        // eight calls like the last one are kept
        assert!(budget_notice(1_000_000, 799_999, 25_000).is_none());
        let told = budget_notice(1_000_000, 800_000, 25_000).unwrap();
        assert!(told.contains("200000 tokens left of 1000000") && told.contains("hand it over"), "{told}");
        // small calls: by nine tenths; larger ones: not before two thirds
        assert!(budget_notice(1_000_000, 899_999, 10).is_none() && budget_notice(1_000_000, 900_000, 10).is_some());
        assert!(budget_notice(900_000, 599_999, 80_000).is_none() && budget_notice(900_000, 600_000, 80_000).is_some());
        // so large that a third holds fewer than three: told while three still leave
        assert!(budget_notice(200_000, 80_000, 40_000).is_some_and(|told| told.contains("120000 tokens left")));
        assert!(budget_notice(200_000, 40_000, 40_000).is_none());
        assert!(budget_notice(1_000, 5_000, 10).unwrap().contains("about 0 tokens left"), "spent beyond it");
    }

    #[test]
    fn the_parts_are_named_in_the_configuration() {
        let config: HarnessConfig = toml::from_str("off = [\"fold\", \"repair\"]").unwrap();
        assert!(!config.on(Part::Fold) && !config.on(Part::Repair) && config.on(Part::Repeat));
        assert_eq!(config.context_tokens, HarnessConfig::default().context_tokens);
        assert!(toml::from_str::<HarnessConfig>("off = [\"folding\"]").is_err());
    }
}
