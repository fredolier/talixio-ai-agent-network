//! The master's own update, asked for from its API. The master cannot install anything: it drops an empty file in its
//! state directory, which systemd watches as root (`packaging/systemd`, `scripts/setup/fleet-auto.sh`), and reads back
//! what root wrote about it. Off until the person turns it on, on the machine.

use std::io::Read;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::node::Node;
use crate::releases::VERSION;

/// The request, in the state directory: the same name in `talixio-fleet-update.path` and `fleet-auto.sh`.
const WANTED: &str = "update-wanted";
/// The status is a few short fields; anything longer is not ours.
const STATUS_MAX: u64 = 16 * 1024;

/// What `fleet-auto.sh` writes. A field it did not write is empty.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Status {
    mode: String,
    available: String,
    checked_at: u64,
    check_error: String,
    state: String,
    from: String,
    to: String,
    at: u64,
    detail: String,
}

impl Status {
    /// `None` when updates were never turned on, or when the file cannot be read.
    fn read(node: &Node) -> Option<Status> {
        let mut text = String::new();
        std::fs::File::open(node.update_status.as_ref()?).ok()?.take(STATUS_MAX).read_to_string(&mut text).ok()?;
        serde_json::from_str::<Status>(&text).ok().filter(|s| ["button", "auto"].contains(&s.mode.as_str()))
    }

    fn running(&self) -> bool {
        self.state == "running"
    }
}

/// `1.10.0` is after `1.9.3`. Anything that is not a version is after nothing.
fn newer(version: &str, than: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|n| n.parse::<u64>().ok()).collect::<Option<Vec<_>>>().filter(|p| p.len() == 3);
    matches!((parts(version), parts(than)), (Some(a), Some(b)) if a > b)
}

fn asked(node: &Node) -> bool {
    node.state_dir.join(WANTED).symlink_metadata().is_ok()
}

pub fn view(node: &Node) -> Value {
    let Some(s) = Status::read(node) else {
        return json!({ "version": VERSION, "mode": "off" });
    };
    let short = |text: &str| crate::clean(text, 40, false);
    json!({
        "version": VERSION,
        "mode": s.mode,
        "available": if newer(&s.available, VERSION) { json!(s.available) } else { Value::Null },
        "checked_at": s.checked_at,
        "check_error": crate::clean(&s.check_error, 400, false),
        "asked": asked(node),
        "last": if s.state.is_empty() { Value::Null } else {
            json!({ "state": short(&s.state), "from": short(&s.from), "to": short(&s.to), "at": s.at, "detail": crate::clean(&s.detail, 400, false) })
        },
    })
}

/// Drops the request. The machine checks again whether something is running right before it stops the master.
pub fn ask(node: &Node, who: &str) -> Result<Value, String> {
    let status = Status::read(node).ok_or("updates from here are off: on the master, sudo fleet-auto button")?;
    if status.running() {
        return Err("an update is already running".into());
    }
    let missions = crate::missions::running(node).len();
    if missions > 0 {
        return Err(format!("{missions} mission(s) running: an update would cut them. Ask again when they are over"));
    }
    // created, never opened: a link left there is not followed
    match std::fs::OpenOptions::new().write(true).create_new(true).open(node.state_dir.join(WANTED)) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err("an update was already asked for, the machine has not taken it yet".into()),
        Err(e) => return Err(format!("the request could not be written: {e}")),
    }
    node.emit("input", format!("update asked for by {who}"));
    Ok(json!({ "asked": true }))
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn only_a_later_version_is_newer() {
        assert!(newer("0.66.0", "0.65.2") && newer("1.10.0", "1.9.3"));
        for (version, than) in [("0.65.2", "0.65.2"), ("0.9.9", "0.10.0"), ("", "0.1.0"), ("0.66", "0.65.0"), ("9.9.9-x", "0.1.0")] {
            assert!(!newer(version, than), "{version} / {than}");
        }
    }
}
