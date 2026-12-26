//! The code sessions a person asks for by name: opened, listed and stopped through the API, without a model in between.
//!
//! A mission does it too, through an agent of the role `code/lead`, in minutes and with tokens; a person who says "open a
//! session on that project" waits for an address. The master runs the same commands of the `code` pack as that agent
//! would, under the same checks: the installed program, the form of its arguments, and the secrets the operator tied to
//! the command for that role. The rules on projects are the commands' own.

use std::io::Write;
use std::path::{Path, PathBuf};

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

/// The brief of a session, in a file of its own that is gone with it.
struct Brief(PathBuf);

impl Brief {
    fn write(text: &str) -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("talixio-brief-{}", crate::random_hex(1)));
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

pub async fn stop(node: &Node, id: &str, from: &str) -> Result<Value, String> {
    if !(id.starts_with("cs-") && id.len() == 15 && id[3..].bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err("a session id looks like cs-0123456789ab".into());
    }
    node.emit("input", format!("session {id}: stop asked by « {} »", crate::clean(from, 40, false)));
    let printed = run(node, "code-stop", &[id], None).await?;
    Ok(json!({ "id": id, "result": crate::clean(printed.trim(), MAX_REASON, false) }))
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
    fn a_word_is_never_an_option() {
        for bad in ["--upload-pack=x", "a b", "a\nb", &"a".repeat(101)] {
            assert!(word(&json!({ "project": bad }), "project").is_err(), "{bad}");
        }
        assert_eq!(word(&json!({ "project": " demo " }), "project"), Ok(Some("demo")));
        assert_eq!(word(&json!({ "project": "" }), "project"), Ok(None));
    }
}
