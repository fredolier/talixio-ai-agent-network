//! The master's own update, asked for from its API. The master cannot install anything: it drops an empty file in its
//! state directory, which systemd watches as root (`packaging/systemd`, `scripts/setup/fleet-auto.sh`), and reads back
//! what root wrote about it. Off until the person turns it on, on the machine.

use std::collections::BTreeSet;
use std::io::Read;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::audit::GONE_S;
use crate::node::Node;
use crate::protocol::{NodeInfo, Status};
use crate::releases::VERSION;

/// The request, in the state directory: the same name in `talixio-fleet-update.path` and `fleet-auto.sh`.
const WANTED: &str = "update-wanted";
/// The other request: not the version announced.
const HOLD: &str = "update-hold";
/// And the last: only look, now rather than within the hour.
const CHECK: &str = "update-check";
/// Not sooner after the last look: systemd allows fifteen starts an hour, the button and the hourly look included
/// (`talixio-fleet-update.service`), and GitHub sixty questions.
const CHECK_EVERY_MS: u64 = 5 * 60 * 1000;
/// The status is a few short fields; anything longer is not ours.
const STATUS_MAX: u64 = 16 * 1024;

/// What `fleet-auto.sh` writes. A field it did not write is empty.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Outcome {
    mode: String,
    available: String,
    checked_at: u64,
    check_error: String,
    /// The version mode « auto » announced: the latest one, or one before it that keeps its night. Empty from a script before 0.79.0.
    planned: String,
    /// When it installs it; 0 when nothing is planned.
    planned_at: u64,
    state: String,
    from: String,
    to: String,
    at: u64,
    detail: String,
}

impl Outcome {
    /// `None` when updates were never turned on, or when the file cannot be read.
    fn read(node: &Node) -> Option<Outcome> {
        let mut text = String::new();
        std::fs::File::open(node.update_status.as_ref()?).ok()?.take(STATUS_MAX).read_to_string(&mut text).ok()?;
        serde_json::from_str::<Outcome>(&text).ok().filter(|s| ["button", "auto"].contains(&s.mode.as_str()))
    }

    fn running(&self) -> bool {
        self.state == "running"
    }

    /// The version that will be installed by itself, if one is coming.
    fn coming(&self) -> Option<&str> {
        let version = if self.planned.is_empty() { &self.available } else { &self.planned };
        (self.planned_at > 0 && self.mode == "auto" && newer(version, VERSION)).then_some(version)
    }

    /// A moment in the future is not believed: it would close the button for good.
    fn just_checked(&self, now_ms: u64) -> bool {
        (self.checked_at..self.checked_at.saturating_add(CHECK_EVERY_MS)).contains(&now_ms)
    }
}

/// `1.10.0` is after `1.9.3`. Anything that is not a version is after nothing.
fn newer(version: &str, than: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|n| n.parse::<u64>().ok()).collect::<Option<Vec<_>>>().filter(|p| p.len() == 3);
    matches!((parts(version), parts(than)), (Some(a), Some(b)) if a > b)
}

fn asked(node: &Node, what: &str) -> bool {
    node.state_dir.join(what).symlink_metadata().is_ok()
}

/// The agents a restart would cut, by name. A child that is not permanent does not come back: alive, it counts even when
/// it only waits (for its parent's or the person's answer). Permanent ones do come back: they count while they work.
fn at_work(tree: &NodeInfo, permanent: &BTreeSet<String>, now_ms: u64) -> Vec<String> {
    let busy = match tree.status {
        Status::Stopped => false,
        Status::Disconnected => now_ms.saturating_sub(tree.last_seen_ms) < GONE_S * 1000,
        Status::Idle => tree.parent_id.is_some() && !permanent.contains(&tree.id),
        Status::Starting | Status::Working | Status::Suspended => true,
    };
    let mut names: Vec<String> = busy.then(|| crate::clean(&tree.name, 80, false)).into_iter().collect();
    names.extend(tree.children.iter().flat_map(|child| at_work(child, permanent, now_ms)));
    names
}

pub fn view(node: &Node) -> Value {
    let permanent = node.store.permanent_list().into_iter().map(|(id, ..)| id).collect();
    let at_work = at_work(&node.snapshot(), &permanent, crate::now_ms());
    let Some(s) = Outcome::read(node) else {
        return json!({ "version": VERSION, "mode": "off", "at_work": at_work });
    };
    let short = |text: &str| crate::clean(text, 40, false);
    json!({
        "version": VERSION,
        "mode": s.mode,
        "at_work": at_work,
        "available": if newer(&s.available, VERSION) { json!(s.available) } else { Value::Null },
        "checked_at": s.checked_at,
        "check_error": crate::clean(&s.check_error, 400, false),
        "asked": asked(node, WANTED),
        "holding": asked(node, HOLD),
        "checking": asked(node, CHECK),
        "can_check": !s.running() && !asked(node, CHECK) && !s.just_checked(crate::now_ms()),
        "planned": s.coming(),
        "planned_at": s.coming().map(|_| s.planned_at),
        "last": if s.state.is_empty() { Value::Null } else {
            json!({ "state": short(&s.state), "from": short(&s.from), "to": short(&s.to), "at": s.at, "detail": crate::clean(&s.detail, 400, false) })
        },
    })
}

/// Drops the request. The machine checks again whether something is running right before it stops the master.
pub fn ask(node: &Node, who: &str) -> Result<Value, String> {
    let status = Outcome::read(node).ok_or("updates from here are off: on the master, sudo fleet-auto button")?;
    if status.running() {
        return Err("an update is already running".into());
    }
    let missions = crate::missions::running(node).len();
    if missions > 0 {
        return Err(format!("{missions} mission(s) running: an update would cut them. Ask again when they are over"));
    }
    drop_request(node, WANTED)?;
    node.emit("input", format!("update asked for by {who}"));
    Ok(json!({ "asked": true }))
}

/// Stops the version announced from being installed by itself. Asking for it later still installs it.
pub fn hold(node: &Node, who: &str) -> Result<Value, String> {
    let status = Outcome::read(node).filter(|s| s.planned_at > 0 && s.mode == "auto").ok_or("no update is planned")?;
    if status.running() {
        return Err("the update has already begun".into());
    }
    drop_request(node, HOLD)?;
    node.emit("input", format!("update {} stopped by {who}", crate::clean(status.coming().unwrap_or(&status.available), 40, false)));
    Ok(json!({ "holding": true }))
}

/// Asks the machine to look for a new version now. Nothing is installed that the hourly look would not install.
pub fn check(node: &Node, who: &str) -> Result<Value, String> {
    let status = Outcome::read(node).ok_or("updates from here are off: on the master, sudo fleet-auto button")?;
    if status.running() {
        return Err("an update is already running".into());
    }
    if status.just_checked(crate::now_ms()) {
        return Err("the machine looked less than five minutes ago".into());
    }
    drop_request(node, CHECK)?;
    node.emit("input", format!("look for a new version asked for by {who}"));
    Ok(json!({ "checking": true }))
}

/// Created, never opened: a link left there is not followed.
fn drop_request(node: &Node, what: &str) -> Result<(), String> {
    match std::fs::OpenOptions::new().write(true).create_new(true).open(node.state_dir.join(what)) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err("already asked for, the machine has not taken it yet".into()),
        Err(e) => Err(format!("the request could not be written: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: &str, status: &str, children: Vec<NodeInfo>) -> NodeInfo {
        let parent = (id != "master").then_some("master");
        serde_json::from_value(json!({
            "id": id, "name": id, "role": "", "parent_id": parent, "depth": 0, "status": status, "model": "", "target": "local", "host": "", "os": "",
            "ips": [], "pid": 0, "started_at_ms": 0, "last_seen_ms": 0, "tokens_used": 0, "capabilities": {}, "children": children
        }))
        .unwrap()
    }

    #[test]
    fn a_child_that_only_waits_would_be_cut_too() {
        let permanent = BTreeSet::from(["watcher".to_string()]);
        let work = |status: &str, children| at_work(&agent("master", status, children), &permanent, GONE_S * 1000);
        assert!(work("idle", vec![agent("done", "stopped", vec![]), agent("watcher", "idle", vec![]), agent("lost", "disconnected", vec![])]).is_empty());
        assert_eq!(work("working", vec![]), ["master"]);
        // it asked its parent something and waits: idle, and gone after a restart
        assert_eq!(work("idle", vec![agent("asks", "idle", vec![])]), ["asks"]);
        assert_eq!(work("idle", vec![agent("watcher", "idle", vec![agent("helper", "suspended", vec![])])]), ["helper"]);
        // cut off a moment ago: it may be at work on another machine
        let mut away = agent("away", "disconnected", vec![]);
        away.last_seen_ms = 60_000;
        assert_eq!(work("idle", vec![away]), ["away"]);
        assert_eq!(work("idle", vec![agent("watcher", "working", vec![])]), ["watcher"]);
    }

    #[test]
    fn only_a_later_version_is_newer() {
        assert!(newer("0.66.0", "0.65.2") && newer("1.10.0", "1.9.3"));
        for (version, than) in [("0.65.2", "0.65.2"), ("0.9.9", "0.10.0"), ("", "0.1.0"), ("0.66", "0.65.0"), ("9.9.9-x", "0.1.0")] {
            assert!(!newer(version, than), "{version} / {than}");
        }
    }
}
