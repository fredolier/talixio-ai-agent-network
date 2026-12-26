//! The code sessions a person asks for by name: opened, listed and stopped through the API, without a model in between.
//!
//! A mission does it too, through an agent of the role `code/lead`, in minutes and with tokens; a person who says "open a
//! session on that project" waits for an address. The master runs the same commands of the `code` pack as that agent
//! would, under the same checks: the installed program, the form of its arguments, and the secrets the operator tied to
//! the command for that role. The rules on projects are the commands' own.

use std::io::Write;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Semaphore;

use crate::node::Node;
use crate::projects::Instead;
use crate::tools::{run_program, Ran};

const PACK: &str = "code";
/// The role whose secrets these commands receive: the operator gave them to it to start sessions.
const ROLE: &str = "code/lead";
/// Commands of this kind at once: each opens an ssh connection to the sessions' machine.
static AT_ONCE: Semaphore = Semaphore::const_new(4);
const MAX_TASK: usize = 8_000;
/// The longest name `code-start` takes for a project, a session or a branch.
const MAX_WORD: usize = 100;
const MAX_REASON: usize = 600;
/// A session without a subject of its own.
const NAME: &str = "companion";
/// What a session is told when the person gave it no task yet.
const NO_TASK: &str = "The person opened this session to work with you, and has not said on what yet. Look at the project (its README, the last commits, this branch) without changing anything, say in three sentences where it stands, then wait for them.";

/// What `code-start` is told besides, that no agent's form of the command holds: the session takes the place of an idle one.
const AGAIN: &str = "--again";
/// The same, asked before it is stopped: whether that start would be refused.
const COULD_AGAIN: &str = "--could-again";
/// Between two looks at the sessions to start again, during the hour it is done at.
const LOOK: Duration = Duration::from_secs(600);
/// Nobody has written to it for this long, and it has nothing under way that it said.
const IDLE_SECONDS: u64 = 2 * 3600;
/// How many looks a session that was stopped, and could not start again, is tried at.
const TRIES: u32 = 12;

/// `[sessions]` in the master's configuration: when the open sessions that nobody uses move to a new version of their image,
/// Claude Code's included.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SessionsConfig {
    pub renew: bool,
    /// The hour of the master's clock, 0 to 23. After the one at which a new version of the fleet installs itself.
    pub renew_hour: u8,
}

impl Default for SessionsConfig {
    fn default() -> Self {
        SessionsConfig { renew: true, renew_hour: 4 }
    }
}

impl SessionsConfig {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.renew_hour < 24, "[sessions] renew_hour: an hour, 0 to 23");
        Ok(())
    }
}

/// The brief of a session, in a file of its own that is gone with it.
struct Brief(PathBuf);

impl Brief {
    fn write(text: &str) -> Result<Self, String> {
        // its real place: the rights are checked against that one, and macOS reaches its temporary folder through a link
        let folder = std::env::temp_dir();
        let path = folder.canonicalize().unwrap_or(folder).join(format!("talixio-brief-{}", crate::random_hex(1)));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let written = options.open(&path).and_then(|mut file| file.write_all(text.as_bytes()));
        written.map(|()| Brief(path)).map_err(|_| "the brief could not be written on the master".to_string())
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap_or_default()
    }
}

impl Drop for Brief {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Runs a command of the pack; its output, or the reason it gave. `readable`: the one file it may be given.
async fn run(node: &Node, command: &str, args: &[&str], readable: Option<&Path>) -> Result<String, String> {
    run_with(node, command, args, readable, None, Instead::default()).await
}

/// The same with an argument no agent's form of the command holds (`beyond`), and other choices or tokens than those kept (`instead`).
pub(crate) async fn run_with(node: &Node, command: &str, args: &[&str], readable: Option<&Path>, beyond: Option<&str>, instead: Instead<'_>) -> Result<String, String> {
    let full = format!("{PACK}/{command}");
    let program = node.packs.iter().flat_map(|p| &p.commands).find(|c| c.name == full).map(|c| c.program.clone());
    let program = program.ok_or("the code sessions are not installed on this master (pack \"code\")")?;
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let mut caps = node.caps.clone();
    caps.fs_read = readable.map(Path::to_path_buf).into_iter().collect();
    let (rule, mut args) = caps.check_exec(&program, &args, &node.deny)?;
    if rule.approval {
        return Err(format!("{full} waits for a person's approval on this master: ask for the session in a mission"));
    }
    crate::pack::check_program(rule)?;
    args.extend(beyond.map(str::to_string));
    let _place = AT_ONCE.acquire().await.map_err(|e| e.to_string())?;
    let Ran { code, stdout, stderr } = run_program(node, rule, &args, node.secrets_as(rule, ROLE, instead)).await?;
    if code == Some(0) && beyond.is_some() && stdout.1 {
        return Err("too many repositories to list at once (64 KiB)".into());   // a line cut in its middle would read as another
    }
    if code == Some(0) {
        return Ok(String::from_utf8_lossy(&stdout.0).into_owned());
    }
    let printed = String::from_utf8_lossy(&stderr.0);
    let reason = printed.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("the command failed without a word");
    let reason = reason.strip_prefix(&format!("{command}: ")).unwrap_or(reason);
    Err(crate::clean(reason, MAX_REASON, false))
}

/// The sessions there, running or ended: one line each, fields between tabs (`code-status list`).
pub async fn list(node: &Node) -> Result<Value, String> {
    let printed = run(node, "code-status", &["list"], None).await?;
    Ok(json!({ "sessions": printed.lines().filter_map(session).collect::<Vec<_>>() }))
}

fn session(line: &str) -> Option<Value> {
    let fields: Vec<&str> = line.split('\t').collect();
    let [id, state, project, branch, started, open, live, address] = fields[..] else { return None };
    Some(json!({
        "id": id,
        "state": if matches!(state, "created" | "running" | "restarting" | "paused") { "running" } else { "ended" },
        "project": project,
        "name": branch.strip_prefix("fleet/").unwrap_or(branch),
        "branch": branch,
        "started": started.parse::<u64>().unwrap_or(0),
        // it stays open and keeps its memory; it can be talked to in the Claude app
        "open": !open.is_empty(),
        "live": !live.is_empty(),
        "address": Some(address).filter(|a| a.starts_with("https://claude.ai/")),
    }))
}

/// The projects a session may be opened on: the operator's, and those of the accounts they opened.
pub async fn projects(node: &Node) -> Result<Value, String> {
    let printed = run(node, "code-repos", &[], None).await?;
    let project = |line: &str| {
        let fields: Vec<&str> = line.split('\t').collect();
        let [name, address, rules, active] = fields[..] else { return None };
        let rules: Vec<&str> = rules.split('|').filter(|r| !r.is_empty()).collect();
        Some(json!({ "name": name, "address": address, "rules": rules, "active": active }))
    };
    Ok(json!({ "projects": printed.lines().filter_map(project).collect::<Vec<_>>() }))
}

/// One word of the request, as the commands take them: never an option, never empty.
fn word<'a>(body: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match body[key].as_str().map(str::trim).filter(|t| !t.is_empty()) {
        Some(w) if w.len() > MAX_WORD || w.starts_with('-') || w.chars().any(|c| c.is_whitespace() || c.is_control()) => Err(format!("« {key} » is not a name")),
        w => Ok(w),
    }
}

/// Opens a session on `project`, under `name`, from `branch`, with `task`. A session of that name that already runs is the
/// answer: nothing is started twice.
pub async fn start(node: &Node, body: &Value, from: &str) -> Result<Value, String> {
    let project = word(body, "project")?.ok_or("« project » is missing")?;
    let name = word(body, "name")?.unwrap_or(NAME);
    let task = body["task"].as_str().map(str::trim).filter(|t| !t.is_empty()).unwrap_or(NO_TASK);
    if task.chars().count() > MAX_TASK {
        return Err(format!("task: {MAX_TASK} characters at most"));
    }
    let brief = Brief::write(&crate::clean(task, MAX_TASK, true))?;
    let mut args = vec![project, name, brief.path(), "live"];
    args.extend(word(body, "branch")?);
    let printed = run(node, "code-start", &args, Some(&brief.0)).await?;
    let started = started(&printed).ok_or("code-start answered something else than a session")?;
    node.emit("input", format!("session {} asked by « {} » on {}: {}", started["id"], crate::clean(from, 40, false), started["project"], started["branch"]));
    Ok(started)
}

/// Reads « session <id> started on …: project <p>, branch <b>… » or « session <id> already runs on project <p>, branch <b>: … ».
fn started(printed: &str) -> Option<Value> {
    let line = printed.lines().find(|l| l.starts_with("session cs-"))?;
    let after = |what: &str| line.split_once(what).map(|(_, rest)| rest.split([',', ' ', ':']).next().unwrap_or("").trim_end_matches('.').to_string());
    let branch = after(", branch ")?;
    Some(json!({ "id": after("session ")?, "project": after("project ")?, "name": branch.strip_prefix("fleet/").unwrap_or(&branch), "branch": branch, "already": line.contains(" already runs ") }))
}

fn is_id(id: &str) -> bool {
    id.starts_with("cs-") && id.len() == 15 && id[3..].bytes().all(|b| b.is_ascii_hexdigit())
}

pub async fn stop(node: &Node, id: &str, from: &str) -> Result<Value, String> {
    if !is_id(id) {
        return Err("a session id looks like cs-0123456789ab".into());
    }
    node.emit("input", format!("session {id}: stop asked by « {} »", crate::clean(from, 40, false)));
    let printed = run(node, "code-stop", &[id], None).await?;
    Ok(json!({ "id": id, "result": crate::clean(printed.trim(), MAX_REASON, false) }))
}

/// An open session on another version of the image than the master's.
struct Outdated {
    id: String,
    project: String,
    name: String,
    /// The branch it was started from, when it was not the project's own.
    from: Option<String>,
    /// Nothing when it is at work, or waits for an answer.
    idle: Option<u64>,
}

/// One line of `code-status outdated`.
fn outdated(line: &str) -> Option<Outdated> {
    let fields: Vec<&str> = line.split('\t').collect();
    let [id, project, name, from, idle] = fields[..] else { return None };
    let all_words = [project, name].iter().all(|w| !w.is_empty() && !w.starts_with('-')) && !from.starts_with('-');
    (is_id(id) && all_words).then(|| Outdated {
        id: id.into(),
        project: project.into(),
        name: name.into(),
        from: Some(from).filter(|f| !f.is_empty()).map(str::to_string),
        idle: idle.parse().ok(),
    })
}

/// `code-start` for that session, `how`: `AGAIN` or `COULD_AGAIN`. What it printed.
async fn start_again(node: &Node, old: &Outdated, how: &str) -> Result<String, String> {
    let brief = Brief::write(NO_TASK)?;
    let mut args = vec![old.project.as_str(), old.name.as_str(), brief.path(), "live"];
    args.extend(old.from.as_deref());
    run_with(node, "code-start", &args, Some(&brief.0), Some(how), Instead::default()).await
}

/// Moves to the master's version of the image the open sessions nobody uses: each is stopped, its work pushed, and started
/// again under its name, where it finds its conversation. One that could not start again, that somebody uses again, or whose work
/// does not reach the forge, is left as it is. `left`: those stopped that could not start yet, and how often it was tried;
/// `told`: what was said of those left alone, once.
async fn renew(node: &Node, left: &mut Vec<(Outdated, u32)>, told: &mut HashSet<String>, due: bool) -> Result<(), String> {
    let mut stopped: Vec<(Outdated, u32)> = std::mem::take(left);
    let stop = format!("--idle={IDLE_SECONDS}");
    let mut fault = None;
    if due {
        match run(node, "code-status", &["outdated"], None).await {
            Ok(printed) => {
                for old in printed.lines().filter_map(outdated).filter(|o| o.idle.is_some_and(|s| s >= IDLE_SECONDS)) {
                    let gone = match start_again(node, &old, COULD_AGAIN).await {
                        Ok(_) => run_with(node, "code-stop", &[&old.id], None, Some(&stop), Instead::default()).await,
                        Err(e) => Err(e),
                    };
                    match gone {
                        Ok(_) => stopped.push((old, 0)),
                        Err(e) => {
                            let what = format!("session « {} » on {} not moved to the new image: {e}", old.name, old.project);
                            if told.insert(what.clone()) {
                                node.emit("status", what);
                            }
                        }
                    }
                }
            }
            Err(e) => fault = Some(e),
        }
    }
    for (old, tries) in stopped {
        let what = format!("session « {} » on {}", old.name, old.project);
        let again = start_again(node, &old, AGAIN).await;
        let again = again.and_then(|printed| started(&printed).ok_or("code-start answered something else than a session".into()));
        match again.map(|s| s["id"].as_str().unwrap_or_default().to_string()) {
            Ok(id) => node.emit("status", format!("{what} started again on the new image, with its conversation: {id}")),
            Err(e) if tries + 1 < TRIES => {
                if tries == 0 {
                    node.emit("status", format!("{what} was stopped for the new image and could not start again yet: {e}"));
                }
                left.push((old, tries + 1));
            }
            Err(e) => node.emit("status", format!("{what} is closed: it could not start again on the new image ({e}). Its work and its conversation are kept: open it again under the same name")),
        }
    }
    fault.map_or(Ok(()), Err)
}

/// The hour of this machine's clock, in its own time zone (UTC on Windows).
fn hour_here() -> u8 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    #[cfg(unix)]
    {
        let at = now as libc::time_t;
        let mut there: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are to locals that live through the call; localtime_r keeps none of them.
        if !unsafe { libc::localtime_r(&at, &mut there) }.is_null() {
            return there.tm_hour as u8;
        }
    }
    (now / 3600 % 24) as u8
}

/// Every night, for as long as the master runs.
pub async fn keep_current(node: Arc<Node>, config: SessionsConfig) {
    let installed = node.packs.iter().flat_map(|p| &p.commands).any(|c| c.name == format!("{PACK}/code-start"));
    if !config.renew || !installed {
        return;
    }
    let (mut left, mut told, mut said) = (Vec::new(), HashSet::new(), String::new());
    loop {
        let due = hour_here() == config.renew_hour;
        if due || !left.is_empty() {
            let fault = renew(&node, &mut left, &mut told, due).await.err().unwrap_or_default();
            if !fault.is_empty() && fault != said {
                node.emit("status", format!("open sessions not looked at for a new image: {fault}"));
            }
            said = fault;
        }
        tokio::time::sleep(LOOK).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_of_the_commands_are_read() {
        let s = session("cs-0123456789ab\trunning\tdemo\tfleet/export\t1766685600\tdemo\tdemo\thttps://claude.ai/code/session_01A").unwrap();
        assert_eq!((s["name"].as_str(), s["state"].as_str(), s["open"].as_bool(), s["address"].as_str()), (Some("export"), Some("running"), Some(true), Some("https://claude.ai/code/session_01A")));
        // an address that is not Claude's is not one to open
        let s = session("cs-0123456789ab\texited\tdemo\tfleet/export\t\t\tdemo\thttps://evil.example/x").unwrap();
        assert!(s["address"].is_null() && s["state"] == "ended" && s["open"] == false && s["live"] == true);
        assert!(session("load cs-0: cpu").is_none());

        let new = started("The Claude sign-in made for one project now serves every project.\nsession cs-0123456789ab started on the machine the operator chose: project demo, branch fleet/export, open until the person ends it.\nIt is live").unwrap();
        assert_eq!(new, json!({ "id": "cs-0123456789ab", "project": "demo", "name": "export", "branch": "fleet/export", "already": false }));
        let old = started("session cs-0123456789ab already runs on project demo, branch fleet/export: nothing was started").unwrap();
        assert!(old["already"] == true && old["project"] == "demo" && old["branch"] == "fleet/export");
        assert!(started("nothing").is_none());
    }

    #[test]
    fn only_a_whole_line_makes_a_session_to_start_again() {
        let old = outdated("cs-0123456789ab\tdemo\texport\tfeature/csv\t9000").unwrap();
        assert_eq!((old.id.as_str(), old.project.as_str(), old.name.as_str(), old.from.as_deref(), old.idle), ("cs-0123456789ab", "demo", "export", Some("feature/csv"), Some(9000)));
        let old = outdated("cs-0123456789ab\tdemo\texport\t\t").unwrap();
        assert!(old.from.is_none() && old.idle.is_none());
        for bad in ["", "cs-0123456789ab\tdemo\texport", "cs-1\tdemo\texport\t\t1", "cs-0123456789ab\t\texport\t\t1", "cs-0123456789ab\tdemo\t--again\t\t1", "cs-0123456789ab\tdemo\tx\t--upload-pack=x\t1"] {
            assert!(outdated(bad).is_none(), "{bad}");
        }
        assert!(hour_here() < 24);
        assert!(SessionsConfig::default().validate().is_ok() && SessionsConfig { renew: true, renew_hour: 24 }.validate().is_err());
    }

    #[test]
    fn a_word_is_never_an_option() {
        for bad in ["--upload-pack=x", "a b", "a\nb", &"a".repeat(101)] {
            assert!(word(&json!({ "project": bad }), "project").is_err(), "{bad}");
        }
        assert_eq!(word(&json!({ "project": " demo " }), "project"), Ok(Some("demo")));
        assert_eq!(word(&json!({ "project": "" }), "project"), Ok(None));
    }
}
