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

pub(crate) const SETTING: &str = "CODE_PROJECTS";
/// What a repository opened by a person gets: sessions that stay open, and pull requests they review.
const OPEN: &str = "companion|pr=draft";
/// Marks a line that is a person's choice: any other line that refuses that repository wins over it (`code-repos`).
const CHOSEN: &str = "chosen";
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
    /// The project whose token serves it, when its forge has none of its own.
    via: String,
    /// The forge's number for it, which a new name does not change; empty when unknown.
    id: String,
    by: String,
    at_ms: u64,
}

/// What a command is to receive in the place of what is kept, to see what it would then say.
#[derive(Clone, Copy, Default)]
pub struct Instead<'a> {
    pub choices: Option<&'a [Choice]>,
    pub tokens: Option<&'a [crate::tokens::Token]>,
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
            crate::merges::complete(state_dir, &mut list.value)
        }
        Err(reason) => {
            given.retain(|g| g.name != SETTING);
            Some(reason)
        }
    }
}

/// The operator's list with the choices: a rule more on every line of that repository, else a line of its own.
fn lay(list: &str, choices: &[Choice]) -> String {
    let mut lines: Vec<String> = list.split(';').filter(|l| !l.is_empty()).map(str::to_string).collect();
    let operators = lines.len();
    for choice in choices {
        let id = if choice.id.is_empty() { String::new() } else { format!("|id={}", choice.id) };
        let mut theirs = false;
        for line in lines[..operators].iter_mut().filter(|l| same(address_of(l)) == same(&choice.address)) {
            // added last: it wins over `client=claude`
            line.push_str(&format!("|{}{id}", choice.state.rule()));
            theirs = true;
        }
        if theirs {
            continue;
        }
        // a name the operator gave since to another repository is theirs; this one's then says its number
        let taken = |name: &str| lines.iter().any(|l| l.split('=').next() == Some(name));
        let name = if taken(&choice.name) { numbered(&choice.name, &choice.id) } else { choice.name.clone() };
        let rules = if choice.state == State::Open { OPEN } else { choice.state.rule() };
        let token = if choice.via.is_empty() || choice.state != State::Open { String::new() } else { format!("|token={}", choice.via) };
        lines.push(format!("{name}={}|{rules}|{CHOSEN}{id}{token}", choice.address));
    }
    lines.join(";")
}

fn numbered(name: &str, id: &str) -> String {
    let end = format!("-{id}");
    format!("{}{end}", &name[..name.len().min(MAX_NAME.saturating_sub(end.len()))])
}

/// One form for the ways to write a forge's name.
pub(crate) fn host_of(host: &str) -> String {
    let host = host.to_ascii_lowercase();
    let host = host.strip_suffix(":443").unwrap_or(&host);
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

/// The forges that this list names, each once.
pub(crate) fn hosts(list: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in list.split(';').filter(|l| !l.is_empty()) {
        let host = same(address_of(line)).split('/').next().unwrap_or("").to_string();
        if !host.is_empty() && !found.contains(&host) {
            found.push(host);
        }
    }
    found
}

/// One form for the ways to write an address, as `same` in `code-repos`.
pub(crate) fn same(address: &str) -> String {
    let lower = address.to_ascii_lowercase();
    let mut parts = lower.strip_prefix("https://").unwrap_or(&lower).split('/');
    let host = host_of(parts.next().unwrap_or(""));
    let path = parts.filter(|p| !matches!(*p, "" | ".")).collect::<Vec<_>>().join("/");
    format!("{host}/{}", path.strip_suffix(".git").unwrap_or(&path))
}

pub(crate) fn address_of(line: &str) -> &str {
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

    /// Why a person cannot have the fleet merge its pull requests; empty when they can.
    fn merge_locked(&self) -> &'static str {
        match self.state() {
            _ if crate::merges::is_own(&self.address) => "fleet",
            "open" if self.has(&["companion"]) && !crate::merges::forbidden(&self.rules) => "",
            "open" => "settings",
            "listed" => "new",
            state => state,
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
    Ok(read(&crate::sessions::run_with(node, "code-repos", &[], None, Some("--all"), Instead { choices: instead, tokens: None }).await?))
}

fn view(repository: &Repository, choices: &[Choice]) -> Value {
    let choice = choices.iter().find(|c| same(&c.address) == same(&repository.address));
    json!({
        "name": repository.name, "address": repository.address, "state": repository.state(), "active": repository.active, "via": repository.via,
        "merge": repository.merge_locked().is_empty() && crate::merges::on(&repository.rules), "merge_locked": repository.merge_locked(),
        // decided by the operator, in the master's settings, before or since: only changed there
        "locked": choice.is_none_or(|c| c.state == State::Open) && repository.has(&PROTECTED),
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

/// What to keep for this repository, as it stands without any choice of a person: nothing when it is already so. `before`: the
/// choice it had, whose name is its own for good, since the memory of its sessions goes by it.
fn choose(repository: &Repository, state: State, by: &str, before: Option<&Choice>) -> Result<Option<Choice>, String> {
    let shown = crate::clean(&repository.address, 200, false);
    if repository.has(&PROTECTED) {
        return Err(format!("{shown} is {} by the master's own settings (CODE_PROJECTS), its line, its account's or its token's: it is only changed there", repository.state()));
    }
    let number = repository.id.bytes().all(|b| b.is_ascii_digit()) && (repository.listed || !repository.id.is_empty());
    if !(plain_address(&repository.address) && plain_name(&repository.name) && (repository.via.is_empty() || plain_name(&repository.via)) && number) {
        return Err(format!("{shown} has an address or a name the commands do not take"));
    }
    let already = match state {
        State::Open => repository.state() == "open",
        State::Closed => !repository.listed && before.is_none(),
        State::Client => false,
    };
    if already {
        return Ok(None);
    }
    let name = before.filter(|_| !repository.listed).map_or(&repository.name, |b| &b.name).clone();
    Ok(Some(Choice { name, address: repository.address.clone(), state, via: repository.via.clone(), id: repository.id.clone(), by: crate::clean(by, 40, false), at_ms: crate::now_ms() }))
}

/// Lets the fleet merge the pull requests of the repository at `address`, or not (`merge`: true, false).
async fn set_merge(node: &Node, address: &str, on: bool, by: &str) -> Result<Value, String> {
    let _alone = CHANGING.lock().await;
    let (found, _) = ask(node, None).await?;
    let lines: Vec<&Repository> = found.iter().filter(|r| same(&r.address) == same(address)).collect();
    // two lines for one repository: the one that refuses counts
    let repository = lines.iter().find(|r| !r.merge_locked().is_empty()).or(lines.first()).ok_or("the master's git tokens do not reach a repository at this address")?;
    let shown = crate::clean(&repository.address, 200, false);
    match repository.merge_locked() {
        why if !on || why.is_empty() => {}
        "new" => return Err(format!("{shown} is not open to sessions that stay open: open it first")),
        "fleet" => return Err(format!("{shown} is the fleet's own repository: what is merged there installs itself on the master, so a person merges it")),
        "settings" => return Err(format!("the master's own settings (CODE_PROJECTS) forbid merging on {shown}: it is only changed there")),
        why => return Err(format!("{shown} is {why}: its pull requests are only merged by a person")),
    }
    if !plain_address(&repository.address) {
        return Err(format!("{shown} has an address the commands do not take"));
    }
    // without it, a yes could not be told from one for a repository made later at that address
    if on && (repository.id.is_empty() || !repository.id.bytes().all(|b| b.is_ascii_digit())) {
        return Err(format!("the forge gives no number for {shown} with the master's git token: it cannot be allowed there"));
    }
    crate::merges::keep(&node.state_dir, &repository.address, &repository.id, on, by)?;
    node.emit("input", format!("merges by the fleet on {shown}: {} by « {} »", if on { "allowed" } else { "forbidden" }, crate::clean(by, 40, false)));
    let warning = tell_sessions(node, names_of(&lines), on).await;
    Ok(json!({ "name": repository.name, "address": repository.address, "merge": on, "warning": warning }))
}

/// The names its sessions may go by.
fn names_of<'a>(lines: &[&'a Repository]) -> Vec<&'a str> {
    lines.iter().map(|r| r.name.as_str()).collect()
}

/// Tells the open sessions of a repository, which run for days, that the fleet merges for them no more, or may again: a no holds at
/// once. Empty, or what to do about those that could not be told.
async fn tell_sessions(node: &Node, mut names: Vec<&str>, on: bool) -> String {
    names.sort_unstable();
    names.dedup();
    let mut failed = Vec::new();
    for name in names.into_iter().filter(|name| plain_name(name)) {
        let how = if on { "--merge=on" } else { "--merge=off" };
        if let Err(why) = crate::sessions::run_with(node, "code-stop", &[name], None, Some(how), Instead::default()).await {
            failed.push(why);
        }
    }
    let warning = if failed.is_empty() { String::new() } else { format!("the open sessions were not all told: {}", failed.join("; ")) };
    if !warning.is_empty() {
        node.emit("error", warning.clone());
    }
    warning
}

/// Opens the repository at `address`, closes it, or marks it as a client's (`state`: open, closed, client); or says whether the
/// fleet merges there (`merge`).
pub async fn set(node: &Node, body: &Value, by: &str) -> Result<Value, String> {
    let address = body["address"].as_str().unwrap_or("").trim();
    match (&body["merge"], &body["state"]) {
        (Value::Bool(on), Value::Null) => return set_merge(node, address, *on, by).await,
        (Value::Null, _) => {}
        _ => return Err("one change at a time: state, or merge (true or false)".into()),
    }
    let state: State = serde_json::from_value(body["state"].clone()).map_err(|_| "state: open, closed or client")?;
    let _alone = CHANGING.lock().await;
    let mut choices = load(&node.state_dir)?;
    let before = choices.iter().position(|c| same(&c.address) == same(address)).map(|at| choices.remove(at));
    // what it is without what was chosen before: the operator's own word on it
    let (found, _) = ask(node, Some(&choices)).await?;
    // renamed since it was chosen: found by its number, on the same forge
    let forge = |address: &str| same(address).split('/').next().unwrap_or("").to_string();
    let renamed = |r: &&Repository| before.as_ref().is_some_and(|b| !b.id.is_empty() && b.id == r.id && forge(&b.address) == forge(&r.address));
    let lines: Vec<&Repository> = found.iter().filter(|r| same(&r.address) == same(address)).collect();
    let lines = if lines.is_empty() { found.iter().filter(renamed).collect() } else { lines };
    // two lines of the operator's for one repository: the one that refuses counts
    let repository = lines.iter().find(|r| r.has(&PROTECTED)).or(lines.first()).ok_or("the master's git tokens do not reach a repository at this address")?;
    let choice = choose(repository, state, by, before.as_ref())?;
    if choice.is_some() && choices.len() >= MAX_CHOICES {
        return Err(format!("{MAX_CHOICES} repositories at most are decided one by one: open their whole account in the master's settings"));
    }
    let name = choice.as_ref().map_or(&repository.name, |c| &c.name).clone();
    choices.extend(choice);
    if state != State::Open {
        crate::merges::forget_yes(&node.state_dir, &repository.address, &repository.id)?;
    }
    save(&node.state_dir, &choices)?;
    node.emit("input", format!("repository {} set to « {} » by « {} »", crate::clean(&repository.address, 200, false), body["state"].as_str().unwrap_or(""), crate::clean(by, 40, false)));
    let warning = if state == State::Open { String::new() } else { tell_sessions(node, [names_of(&lines), vec![&name]].concat(), false).await };
    Ok(json!({ "name": name, "address": repository.address, "state": state, "warning": warning }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository(line: &str) -> Repository {
        read(line).0.pop().unwrap()
    }

    fn chosen(line: &str, state: State) -> Choice {
        choose(&repository(line), state, "assistant", None).unwrap().unwrap()
    }

    const NEW: &str = "cards\thttps://gitlab.com/acme/tools/cards\t-\t2026-12-25\tanki\t12";

    #[test]
    fn a_choice_is_a_line_of_its_own_or_one_rule_more() {
        let open = chosen(NEW, State::Open);
        let cards = "cards=https://gitlab.com/acme/tools/cards|companion|pr=draft|chosen|id=12|token=anki";
        assert_eq!(lay("anki=https://gitlab.com/acme/anki|companion", std::slice::from_ref(&open)), format!("anki=https://gitlab.com/acme/anki|companion;{cards}"));
        // the operator's lines keep their rules, and the refusal comes last on each line of that repository, however it is written
        let closed = chosen("demo\thttps://github.com/acme/demo\tcompanion|worker\t\t\t7", State::Closed);
        assert_eq!(
            lay("demo=https://github.com/acme/demo|worker;dev=https://www.github.com:443/Acme//demo.git|base=dev", std::slice::from_ref(&closed)),
            "demo=https://github.com/acme/demo|worker|closed|id=7;dev=https://www.github.com:443/Acme//demo.git|base=dev|closed|id=7"
        );
        // the operator's line is gone: nothing of its rules is left
        let opened = chosen("demo\thttps://github.com/acme/demo\tworker|ci\t\t\t7", State::Open);
        assert_eq!(lay("", &[opened]), "demo=https://github.com/acme/demo|companion|pr=draft|chosen|id=7");
        // a name the operator gave since to another repository, whatever else is chosen
        assert!(lay("cards=https://github.com/acme/cards", &[open]).ends_with(";cards-12=https://gitlab.com/acme/tools/cards|companion|pr=draft|chosen|id=12|token=anki"));
    }

    #[test]
    fn a_repository_keeps_its_name_for_good() {
        let before = chosen(NEW, State::Open);
        // closed, its line stays, so that no other takes its name; opened again under another address, it finds it again
        let closed = choose(&repository(NEW), State::Closed, "x", Some(&before)).unwrap().unwrap();
        assert!(closed.name == "cards" && closed.state == State::Closed);
        let renamed = "decks\thttps://gitlab.com/acme/tools/decks\t-\t2026-12-25\tanki\t12";
        assert_eq!(choose(&repository(renamed), State::Open, "x", Some(&closed)).unwrap().unwrap().name, "cards");
    }

    #[test]
    fn nothing_is_kept_for_what_is_already_so_and_the_operators_refusals_stand() {
        assert!(choose(&repository(NEW), State::Closed, "x", None).unwrap().is_none());
        assert!(choose(&repository("a\thttps://github.com/acme/a\tcompanion\t\t\t1"), State::Open, "x", None).unwrap().is_none());
        for rule in ["client", "client=claude", "europe", "closed"] {
            let line = format!("a\thttps://github.com/acme/a\tcompanion|{rule}\t\t\t1");
            for state in [State::Open, State::Closed, State::Client] {
                assert!(choose(&repository(&line), state, "x", None).unwrap_err().contains("only changed there"), "{rule}");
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
            assert!(choose(&repository(line), State::Open, "x", None).is_err(), "{line}");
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
