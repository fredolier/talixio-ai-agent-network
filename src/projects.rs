//! The repositories a person opened to code sessions, closed, or marked as a client's, from the assistant: what they chose,
//! kept on the master beside the operator's list (`CODE_PROJECTS`, which this never writes), and laid over it each time a
//! command of the `code` pack receives it.
//!
//! A choice opens a repository with fixed rules, and only one the git tokens reach: never an address of the request's own.
//! It can add a refusal to a line of the operator's, never take one away.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::node::Node;
use crate::secrets::Given;

const SETTING: &str = "CODE_PROJECTS";
/// What a repository opened by a person gets: sessions that stay open, and pull requests they review.
const OPEN: &str = "companion|pr=draft";
/// The rules that keep a repository's code from Claude Code, as in `packs/code/code-repos`.
const PROTECTED: [&str; 3] = ["client", "europe", "closed"];
/// The list travels in one variable of the environment, which Linux cuts at 128 KiB: about 150 bytes each.
const MAX_CHOICES: usize = 500;
/// The longest name the commands take for a project.
const MAX_NAME: usize = 40;
/// One change at a time: each one reads the list, asks the forges, then writes.
static CHANGING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Open,
    Closed,
    Client,
}

impl State {
    /// The rule that says it, on a line that holds others.
    fn rule(self) -> &'static str {
        match self {
            State::Open => "companion",
            State::Closed => "closed",
            State::Client => "client",
        }
    }
}

/// What a person decided for one repository.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    name: String,
    address: String,
    state: State,
    /// The rules of its line, when the operator's list has none for this address.
    rules: String,
    /// The forge's number for it, which a new name does not change; empty when unknown.
    id: String,
    by: String,
    at_ms: u64,
}

fn file(state_dir: &Path) -> PathBuf {
    state_dir.join("code-projects.json")
}

/// What was chosen. A file that cannot be read is an error, not an empty list: a repository closed by a person would open.
fn load(state_dir: &Path) -> Result<Vec<Choice>, String> {
    let read = match std::fs::read(file(state_dir)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        read => read.map_err(|e| e.to_string()),
    };
    read.and_then(|text| serde_json::from_slice(&text).map_err(|e| e.to_string())).map_err(|detail| {
        eprintln!("projects: {} : {detail}", file(state_dir).display());
        "the choices made for the repositories cannot be read on the master (detail in its error output): no project is open until they can".to_string()
    })
}

fn save(state_dir: &Path, choices: &[Choice]) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(choices).map_err(|e| e.to_string())?;
    crate::connect::write_private(&file(state_dir), &text).map_err(|detail| {
        eprintln!("projects: {detail}");
        "the master could not write its state directory (detail in its error output)".to_string()
    })
}

/// Lays the choices over the operator's list in what a command receives. `instead`: these choices, and not the kept ones.
/// What cannot be read leaves the command without a list, so without a project. Returns what to note in the journal.
pub fn complete(state_dir: &Path, given: &mut Vec<Given>, instead: Option<&[Choice]>) -> Option<String> {
    let list = given.iter_mut().find(|g| !g.secret && g.name == SETTING)?;
    match instead.map_or_else(|| load(state_dir), |choices| Ok(choices.to_vec())) {
        Ok(choices) => {
            list.value = lay(&list.value, &choices);
            None
        }
        Err(reason) => {
            given.retain(|g| g.name != SETTING);
            Some(reason)
        }
    }
}

/// The operator's list with the choices: a rule more on the line of that address, else a line of its own.
fn lay(list: &str, choices: &[Choice]) -> String {
    let mut lines: Vec<String> = list.split(';').filter(|l| !l.is_empty()).map(str::to_string).collect();
    let operators = lines.len();
    for choice in choices {
        let id = if choice.id.is_empty() { String::new() } else { format!("|id={}", choice.id) };
        let theirs = lines[..operators].iter_mut().find(|l| address_of(l).eq_ignore_ascii_case(&choice.address));
        if let Some(line) = theirs {
            // added last: it wins over `client=claude`
            line.push_str(&format!("|{}{id}", choice.state.rule()));
            continue;
        }
        // a name the operator gave since to another repository stays theirs
        let taken = |name: &str| lines.iter().any(|l| l.split('=').next() == Some(name));
        let mut name = choice.name.clone();
        let mut count = 2;
        while taken(&name) {
            let end = format!("-{count}");
            name = format!("{}{end}", &choice.name[..choice.name.len().min(MAX_NAME - end.len())]);
            count += 1;
        }
        lines.push(format!("{name}={}|{}{id}", choice.address, choice.rules));
    }
    lines.join(";")
}

fn address_of(line: &str) -> &str {
    line.split_once('=').map_or("", |(_, rest)| rest.split('|').next().unwrap_or(""))
}

/// A repository as `code-repos --all` tells it.
#[derive(Debug, PartialEq)]
struct Repository {
    name: String,
    address: String,
    /// It is a project already: a line of the list, or a repository of an account that the list opens.
    listed: bool,
    rules: Vec<String>,
    active: String,
    /// The project whose token reaches it, when its forge has none of its own.
    via: String,
    id: String,
}

impl Repository {
    fn has(&self, names: &[&str]) -> bool {
        self.rules.iter().any(|rule| names.contains(&rule.split('=').next().unwrap_or("")))
    }

    /// `open`: sessions that stay open; `listed`: a project, for sessions that end with their task only; `new`: nobody
    /// decided anything.
    fn state(&self) -> &'static str {
        match self {
            r if r.has(&["closed"]) => "closed",
            r if r.has(&["client"]) => "client",
            r if r.has(&["europe"]) => "europe",
            r if r.has(&["companion", "live"]) => "open",
            r if r.listed => "listed",
            _ => "new",
        }
    }
}

/// The repositories, and the forges that did not answer (name, reason).
fn read(printed: &str) -> (Vec<Repository>, Vec<(String, String)>) {
    let (mut found, mut silent) = (Vec::new(), Vec::new());
    for line in printed.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [name, address, rules, active, via, id] = fields[..] else { continue };
        if name.is_empty() {
            silent.push((crate::clean(address, 200, false), crate::clean(active, 300, false)));
            continue;
        }
        let own = |text: &str| text.to_string();
        found.push(Repository { name: own(name), address: own(address), listed: rules != "-", rules: rules.split('|').filter(|r| !matches!(*r, "" | "-")).map(own).collect(), active: own(active), via: own(via), id: own(id) });
    }
    (found, silent)
}

async fn ask(node: &Node, instead: Option<&[Choice]>) -> Result<(Vec<Repository>, Vec<(String, String)>), String> {
    Ok(read(&crate::sessions::run_with(node, "code-repos", &[], None, Some("--all"), instead).await?))
}

fn view(repository: &Repository, choices: &[Choice]) -> Value {
    let choice = choices.iter().find(|c| c.address.eq_ignore_ascii_case(&repository.address));
    json!({
        "name": repository.name, "address": repository.address, "state": repository.state(), "active": repository.active, "via": repository.via,
        // decided by the operator, in the master's settings: only changed there
        "locked": choice.is_none() && repository.has(&PROTECTED),
        "by": choice.map(|c| c.by.as_str()), "at_ms": choice.map(|c| c.at_ms),
    })
}

/// Every repository the git tokens reach, with what was decided for it.
pub async fn list(node: &Node) -> Result<Value, String> {
    let choices = load(&node.state_dir)?;
    let (found, silent) = ask(node, Some(&choices)).await?;
    Ok(json!({
        "repositories": found.iter().map(|r| view(r, &choices)).collect::<Vec<_>>(),
        "silent": silent.iter().map(|(forge, reason)| json!({ "forge": forge, "reason": reason })).collect::<Vec<_>>(),
    }))
}

/// Whether this can stand in a line of the list: an https address, and nothing that ends the line or adds a rule.
fn plain_address(address: &str) -> bool {
    address.len() <= 300 && address.starts_with("https://") && !address.contains("/*") && address.bytes().all(|b| b.is_ascii_alphanumeric() || b":/._-".contains(&b))
}

fn plain_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME && !name.starts_with(['-', '_']) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}

/// What to keep for this repository, as it stands without any choice of a person: nothing when it is already so.
fn choose(repository: &Repository, state: State, by: &str) -> Result<Option<Choice>, String> {
    let shown = crate::clean(&repository.address, 200, false);
    if repository.has(&PROTECTED) {
        return Err(format!("{shown} is {} in the master's own settings (CODE_PROJECTS): it is only changed there", repository.state()));
    }
    let plain = plain_address(&repository.address) && plain_name(&repository.name) && (repository.via.is_empty() || plain_name(&repository.via)) && repository.id.bytes().all(|b| b.is_ascii_digit());
    if !plain {
        return Err(format!("{shown} has an address or a name the commands do not take"));
    }
    let rules = match state {
        State::Open if repository.state() == "open" => return Ok(None),
        State::Closed if !repository.listed => return Ok(None),
        State::Open if !repository.listed && !repository.via.is_empty() => format!("{OPEN}|token={}", repository.via),
        State::Open if !repository.listed => OPEN.to_string(),
        State::Open => repository.rules.iter().map(String::as_str).chain([state.rule()]).collect::<Vec<_>>().join("|"),
        State::Closed | State::Client => state.rule().to_string(),
    };
    Ok(Some(Choice { name: repository.name.clone(), address: repository.address.clone(), state, rules, id: repository.id.clone(), by: crate::clean(by, 40, false), at_ms: crate::now_ms() }))
}

/// Opens the repository at `address`, closes it, or marks it as a client's (`state`: open, closed, client).
pub async fn set(node: &Node, body: &Value, by: &str) -> Result<Value, String> {
    let address = body["address"].as_str().unwrap_or("").trim();
    let state: State = serde_json::from_value(body["state"].clone()).map_err(|_| "state: open, closed or client")?;
    let _alone = CHANGING.lock().await;
    let mut choices = load(&node.state_dir)?;
    // what it is without what was chosen before: the operator's own word on it
    choices.retain(|c| !c.address.eq_ignore_ascii_case(address));
    let (found, _) = ask(node, Some(&choices)).await?;
    let repository = found.into_iter().find(|r| r.address.eq_ignore_ascii_case(address)).ok_or("the master's git tokens do not reach a repository at this address")?;
    let choice = choose(&repository, state, by)?;
    if choice.is_some() && choices.len() >= MAX_CHOICES {
        return Err(format!("{MAX_CHOICES} repositories at most are decided one by one: open their whole account in the master's settings"));
    }
    choices.extend(choice);
    save(&node.state_dir, &choices)?;
    node.emit("input", format!("repository {} set to « {} » by « {} »", crate::clean(&repository.address, 200, false), body["state"].as_str().unwrap_or(""), crate::clean(by, 40, false)));
    Ok(json!({ "name": repository.name, "address": repository.address, "state": state }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository(line: &str) -> Repository {
        read(line).0.pop().unwrap()
    }

    fn chosen(line: &str, state: State) -> Choice {
        choose(&repository(line), state, "assistant").unwrap().unwrap()
    }

    const NEW: &str = "cards\thttps://gitlab.com/acme/tools/cards\t-\t2026-12-25\tanki\t12";

    #[test]
    fn a_choice_is_a_line_of_its_own_or_one_rule_more() {
        let open = chosen(NEW, State::Open);
        assert_eq!(lay("anki=https://gitlab.com/acme/anki|companion", std::slice::from_ref(&open)), "anki=https://gitlab.com/acme/anki|companion;cards=https://gitlab.com/acme/tools/cards|companion|pr=draft|token=anki|id=12");
        // the operator's line keeps its rules, and the refusal comes last
        let demo = "demo\thttps://github.com/acme/demo\tclient=claude|pr=draft\t\t\t7";
        assert!(choose(&repository(demo), State::Open, "x").is_err());
        let demo = "demo\thttps://github.com/acme/demo\tcompanion|worker\t\t\t7";
        assert_eq!(lay("demo=https://github.com/acme/demo|companion|worker", &[chosen(demo, State::Closed)]), "demo=https://github.com/acme/demo|companion|worker|closed|id=7");
        // a name given since to another repository
        assert!(lay("cards=https://github.com/acme/cards|client", &[open]).ends_with(";cards-2=https://gitlab.com/acme/tools/cards|companion|pr=draft|token=anki|id=12"));
        // of a whole account without sessions that stay open: its rules, and that one
        let site = "site\thttps://github.com/acme/site\tpr=off\t2026\t\t9";
        assert_eq!(lay("mine=https://github.com/acme/*|pr=off", &[chosen(site, State::Open)]), "mine=https://github.com/acme/*|pr=off;site=https://github.com/acme/site|pr=off|companion|id=9");
    }

    #[test]
    fn nothing_is_kept_for_what_is_already_so_and_the_operators_refusals_stand() {
        assert!(choose(&repository(NEW), State::Closed, "x").unwrap().is_none());
        assert!(choose(&repository("a\thttps://github.com/acme/a\tcompanion\t\t\t1"), State::Open, "x").unwrap().is_none());
        for rule in ["client", "client=claude", "europe", "closed"] {
            let line = format!("a\thttps://github.com/acme/a\tcompanion|{rule}\t\t\t1");
            for state in [State::Open, State::Closed, State::Client] {
                assert!(choose(&repository(&line), state, "x").unwrap_err().contains("only changed there"), "{rule}");
            }
        }
    }

    #[test]
    fn what_would_add_a_rule_or_a_line_is_refused() {
        for line in [
            "a\thttps://github.com/acme/a;b=https://x\t-\t2\t\t1",
            "a\thttps://github.com/acme/a|worker\t-\t2\t\t1",
            "a\thttps://github.com/acme/*\t-\t2\t\t1",
            "a\thttp://github.com/acme/a\t-\t2\t\t1",
            "A=b\thttps://github.com/acme/a\t-\t2\t\t1",
            "a\thttps://github.com/acme/a\t-\t2\tx|worker\t1",
            "a\thttps://github.com/acme/a\t-\t2\t\t1|worker",
        ] {
            assert!(choose(&repository(line), State::Open, "x").is_err(), "{line}");
        }
    }

    #[test]
    fn choices_that_cannot_be_read_leave_no_project() {
        let dir = tempfile::tempdir().unwrap();
        let given = || vec![Given { name: SETTING.into(), value: "a=https://github.com/acme/a".into(), secret: false }, Given { name: "CODE_GIT_TOKEN".into(), value: "x".into(), secret: true }];
        let mut kept = given();
        assert!(complete(dir.path(), &mut kept, None).is_none() && kept.len() == 2);
        std::fs::write(file(dir.path()), "{").unwrap();
        let mut kept = given();
        assert!(complete(dir.path(), &mut kept, None).unwrap().contains("cannot be read"));
        assert!(kept.len() == 1 && kept[0].secret);
    }
}
