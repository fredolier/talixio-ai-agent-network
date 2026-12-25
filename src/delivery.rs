//! Files an agent delivers to the person (decision 84): the result of a mission is more than its text.
//!
//! The agent names a file it may read (`deliver_file`); its process sends it up the link, each parent checks its size and
//! how much its branch sent, and the master keeps it, tied to the mission it belongs to, for whoever reads the mission
//! through the API (Talixio AI Assistant puts it in its library). The master never opens nor runs it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::node::Node;
use crate::protocol::Msg;

/// Size of one file, at most: once in base64 it fits in one frame of the link.
pub const MAX_FILE: u64 = 8 * 1024 * 1024;
/// What one branch may send in a day.
const MAX_BRANCH_FILES: usize = 40;
const MAX_BRANCH_BYTES: u64 = 100 * 1024 * 1024;
const DAY: Duration = Duration::from_secs(24 * 3600);
/// What the master keeps: past either, the oldest go first.
const KEPT_BYTES: u64 = 500 * 1024 * 1024;
const KEPT_MS: u64 = 30 * 24 * 3600 * 1000;
/// Files shown in one list.
const LISTED: usize = 200;
const MAX_NAME: usize = 120;
const MAX_TITLE: usize = 200;
const TIMEOUT: Duration = Duration::from_secs(120);
/// Where the master keeps them, in its state directory.
const FOLDER: &str = "delivered";

/// A file on its way up.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Parcel {
    /// The agent it comes from, as a path of names, completed by each parent.
    #[serde(default)]
    pub from: String,
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub mission: String,
    /// The content, in base64.
    pub data: String,
}

/// A file the master keeps.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Delivered {
    pub id: String,
    pub name: String,
    pub title: String,
    pub from: String,
    /// The mission it belongs to; empty when that could not be told.
    pub mission: String,
    pub size: u64,
    pub sha256: String,
    pub created_ms: u64,
}

/// What each branch sent in the last day.
#[derive(Default)]
pub struct Sent(BTreeMap<String, Vec<(Instant, u64)>>);

impl Sent {
    fn count(&mut self, branch: &str, bytes: u64) -> Result<(), String> {
        let sent = self.0.entry(branch.into()).or_default();
        sent.retain(|(at, _)| at.elapsed() < DAY);
        if sent.len() >= MAX_BRANCH_FILES || sent.iter().map(|(_, b)| b).sum::<u64>() + bytes > MAX_BRANCH_BYTES {
            return Err(format!("too much delivered today by this branch (at most {MAX_BRANCH_FILES} files and {} MiB a day): put several files in one, or deliver only what matters", MAX_BRANCH_BYTES / (1024 * 1024)));
        }
        sent.push((Instant::now(), bytes));
        Ok(())
    }
}

/// A name as it may be written on any system and shown anywhere: one component, not hidden.
fn plain_name(name: &str) -> bool {
    crate::transfer::valid_rel(name) && !name.contains('/') && !name.starts_with('.') && name.chars().count() <= MAX_NAME && !name.contains(['"', '<', '>', '|', '?', '*', '%']) && crate::clean(name, MAX_NAME, false) == name
}

impl Parcel {
    fn check(&self) -> Result<u64, String> {
        if !plain_name(&self.name) {
            return Err(format!("this file name cannot travel: rename it (one plain name, {MAX_NAME} characters at most)"));
        }
        let size = self.data.len() as u64 / 4 * 3;
        if size > MAX_FILE + 3 {
            return Err(format!("the file is larger than {} MiB", MAX_FILE / (1024 * 1024)));
        }
        Ok(size)
    }
}

/// The whole file, read with the agent's own rights.
fn read(node: &Node, path: &Path) -> Result<Vec<u8>, String> {
    let (dir, entries) = crate::transfer::list(&node.caps, &node.deny, path)?;
    let size = entries.first().map_or(0, |e| e.size);
    if dir {
        return Err("deliver one file at a time (an archive, for a whole directory)".into());
    }
    if size > MAX_FILE {
        return Err(format!("the file is {size} bytes: at most {} MiB", MAX_FILE / (1024 * 1024)));
    }
    let mut bytes = Vec::with_capacity(size as usize);
    while (bytes.len() as u64) < size {
        let piece = crate::transfer::read(&node.caps, &node.deny, path, "", bytes.len() as u64)?;
        if piece.is_empty() {
            return Err("the file changed while it was read".into());
        }
        bytes.extend(piece);
    }
    if bytes.is_empty() || bytes.len() as u64 > MAX_FILE {
        return Err("the file is empty, or changed while it was read".into());
    }
    Ok(bytes)
}

/// The agent delivers a file: kept here at the master, sent up otherwise. Returns its identifier.
pub async fn deliver(node: &Arc<Node>, path: &str, title: &str, mission: &str) -> Result<String, String> {
    let path = PathBuf::from(path);
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
    let data = {
        let node = node.clone();
        tokio::task::spawn_blocking(move || read(&node, &path)).await.map_err(|e| e.to_string())??
    };
    let parcel = Parcel { from: String::new(), name, title: crate::clean(title, MAX_TITLE, false), mission: mission.into(), data: base64::engine::general_purpose::STANDARD.encode(data) };
    parcel.check()?;
    match &node.uplink {
        None => keep(node, parcel).await,
        Some(uplink) => uplink.relay(TIMEOUT, |request_id| Msg::Deliver { request_id, parcel: Box::new(parcel) }).await,
    }
}

/// A file a child delivers or passes on: counted for its branch, then kept at the master, or sent further up.
pub async fn from_child(node: &Arc<Node>, child_id: &str, mut parcel: Parcel) -> Result<String, String> {
    let name = node.children.lock().unwrap().get(child_id).filter(|c| !c.stopped).map(|c| c.name.clone()).ok_or("agent stopped")?;
    let size = parcel.check()?;
    node.sent.lock().unwrap().count(child_id, size)?;
    parcel.from = if parcel.from.is_empty() { name } else { crate::clean(&format!("{name}/{}", parcel.from), 300, false) };
    match &node.uplink {
        None => keep(node, parcel).await,
        Some(uplink) => uplink.relay(TIMEOUT, |request_id| Msg::Deliver { request_id, parcel: Box::new(parcel) }).await,
    }
}

/// At the master: the file is written under a name of the master's own, whatever the agent called it.
async fn keep(node: &Arc<Node>, parcel: Parcel) -> Result<String, String> {
    let mission = crate::missions::for_delivery(node, &parcel.mission)?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(&parcel.data).map_err(|_| "the content is not well-formed")?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_FILE {
        return Err("the file is empty or too large".into());
    }
    let file = Delivered {
        id: format!("f-{}", &crate::random_hex(1)[..12]),
        name: parcel.name,
        title: crate::clean(&parcel.title, MAX_TITLE, false),
        from: if parcel.from.is_empty() { node.name.clone() } else { parcel.from },
        mission,
        size: bytes.len() as u64,
        sha256: {
            use sha2::Digest;
            crate::hex(&sha2::Sha256::digest(&bytes))
        },
        created_ms: crate::now_ms(),
    };
    let (kept, node_) = (file.clone(), node.clone());
    tokio::task::spawn_blocking(move || write(&node_, &kept, &bytes)).await.map_err(|e| e.to_string())??;
    let of = if file.mission.is_empty() { String::new() } else { format!(" for mission {}", file.mission) };
    node.emit("message", format!("file {} delivered by « {} »{of}: {} ({} bytes){}", file.id, file.from, file.name, file.size, if file.title.is_empty() { String::new() } else { format!(", {}", file.title) }));
    Ok(file.id)
}

fn write(node: &Node, file: &Delivered, bytes: &[u8]) -> Result<(), String> {
    let folder = node.state_dir.join(FOLDER);
    std::fs::create_dir_all(&folder).map_err(|e| format!("the master cannot keep files ({e})"))?;
    make_room(node, &folder, file.size);
    crate::connect::write_private(&folder.join(&file.id), bytes)?;
    let text = serde_json::to_string(file).map_err(|e| e.to_string())?;
    node.store.delivered_save(&file.id, &file.mission, &text, file.created_ms).inspect_err(|_| drop(std::fs::remove_file(folder.join(&file.id))))
}

/// The files past their time go, then the oldest until the new one fits.
fn make_room(node: &Node, folder: &Path, size: u64) {
    let mut files = parsed(node.store.delivered(None, usize::MAX));
    let mut total: u64 = files.iter().map(|f| f.size).sum();
    let limit = crate::now_ms().saturating_sub(KEPT_MS);
    while files.last().is_some_and(|oldest| oldest.created_ms < limit || total + size > KEPT_BYTES) {
        let Some(oldest) = files.pop() else { break };
        total -= oldest.size;
        let _ = std::fs::remove_file(folder.join(&oldest.id));
        node.store.delivered_forget(&oldest.id);
    }
}

fn parsed(rows: Vec<String>) -> Vec<Delivered> {
    rows.iter().filter_map(|text| serde_json::from_str(text).ok()).collect()
}

/// The files of a mission, or the latest ones, newest first.
pub fn list(node: &Node, mission: Option<&str>) -> Value {
    json!(parsed(node.store.delivered(mission, LISTED)))
}

/// One file with its content.
pub async fn open(node: &Node, id: &str) -> Option<(Delivered, Vec<u8>)> {
    let file: Delivered = serde_json::from_str(&node.store.delivered_one(id)?).ok()?;
    let bytes = tokio::fs::read(node.state_dir.join(FOLDER).join(&file.id)).await.ok()?;
    Some((file, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_would_mislead_does_not_travel() {
        assert!(plain_name("rapport d'août.pdf") && plain_name("données_2026.csv"));
        for bad in ["", ".env", "a/b", "..", "a\\b", "a\nb", "a\"; filename=\"x", "a\u{202e}fdp.exe", &"x".repeat(121)] {
            assert!(!plain_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_branch_has_a_share_a_day() {
        let mut sent = Sent::default();
        assert!(sent.count("a", MAX_BRANCH_BYTES).is_ok() && sent.count("a", 1).is_err());
        for _ in 0..MAX_BRANCH_FILES {
            assert!(sent.count("b", 1).is_ok());
        }
        assert!(sent.count("b", 1).is_err() && sent.count("c", 1).is_ok());
    }
}
