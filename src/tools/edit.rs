//! `edit_file`: one passage of a file replaced, without sending the whole file back. A small model
//! that rewrites a file of a thousand lines loses some of them; this one cannot.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use super::files::{read_bytes_checked, write_checked};
use super::{blocking, text};
use crate::node::Node;
use crate::policy::Capabilities;

const MAX_EDIT: u64 = 1024 * 1024;

pub(super) async fn edit_file(node: &Arc<Node>, input: &Value) -> Result<String, String> {
    let (node, asked) = (node.clone(), PathBuf::from(text(input, "path")?));
    let (old, new) = (text(input, "old")?.to_string(), text(input, "new")?.to_string());
    let all = input["all"].as_bool().unwrap_or(false);
    blocking(move || edit_checked(&node.caps, &node.deny, &asked, &old, &new, all)).await
}

/// Both rights are needed: the answer says things about what the file holds.
fn edit_checked(caps: &Capabilities, denied: &[PathBuf], asked: &Path, old: &str, new: &str, all: bool) -> Result<String, String> {
    if old.is_empty() {
        return Err("`old` is empty: give the exact text to replace, or use write_file for a new file".into());
    }
    if old == new {
        return Err("`old` and `new` are the same: nothing to change".into());
    }
    let bytes = read_bytes_checked(caps, denied, asked, MAX_EDIT)?;
    let content = String::from_utf8(bytes).map_err(|_| "this file is not text (UTF-8)".to_string())?;
    let lines: Vec<usize> = content.match_indices(old).map(|(at, _)| line_of(&content, at)).collect();
    match lines.len() {
        0 => return Err(not_found(&content, old)),
        n if n > 1 && !all => {
            return Err(format!("`old` is there {n} times (lines {}): give more of the text around the right one, or set `all`", listed(&lines)));
        }
        _ => {}
    }
    // known before it is made: a short passage found everywhere would grow without end
    let size = content.len() - lines.len() * old.len() + lines.len().saturating_mul(new.len());
    if size as u64 > MAX_EDIT {
        return Err(format!("the file would hold {size} bytes, more than {MAX_EDIT}: nothing was changed"));
    }
    write_checked(caps, denied, asked, content.replace(old, new).as_bytes())?;
    Ok(format!("{} replaced in {}, line {}", if lines.len() == 1 { "1 passage".to_string() } else { format!("{} passages", lines.len()) }, asked.display(), listed(&lines)))
}

fn line_of(content: &str, at: usize) -> usize {
    content[..at].matches('\n').count() + 1
}

fn listed(lines: &[usize]) -> String {
    let shown: Vec<String> = lines.iter().take(10).map(usize::to_string).collect();
    shown.join(", ") + if lines.len() > shown.len() { "…" } else { "" }
}

/// Says where the passage is when only its spaces differ, the usual mistake.
fn not_found(content: &str, old: &str) -> String {
    let wanted: Vec<&str> = old.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let lines: Vec<(usize, &str)> = content.lines().map(str::trim).enumerate().filter(|(_, l)| !l.is_empty()).collect();
    let near = lines.windows(wanted.len().max(1)).find(|w| !wanted.is_empty() && w.iter().map(|(_, l)| *l).eq(wanted.iter().copied()));
    match near {
        Some(window) => format!("`old` is not in this file as given: line {} differs by its spaces only. Read it again and copy it exactly", window[0].0 + 1),
        None => "`old` is not in this file: read it again and copy the text exactly".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_passage_changes_and_nothing_else() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let file = root.join("a.py");
        std::fs::write(&file, "def a():\n    return 1\n\ndef b():\n    return 1\n").unwrap();
        let caps = Capabilities { fs_read: vec![root.clone()], fs_write: vec![root.clone()], ..Default::default() };
        let edit = |old: &str, new: &str, all: bool| edit_checked(&caps, &[], &file, old, new, all);
        let held = || std::fs::read_to_string(&file).unwrap();
        // in two places: refused, with the lines
        assert!(edit("    return 1", "    return 2", false).unwrap_err().contains("2 times (lines 2, 5)"));
        assert!(edit("def b():\n    return 1", "def b():\n    return 2", false).unwrap().contains("line 4"));
        assert_eq!(held(), "def a():\n    return 1\n\ndef b():\n    return 2\n");
        // the same words with other spaces: refused, and said
        assert!(edit("def a():\n  return 1", "x", false).unwrap_err().contains("line 1 differs by its spaces"));
        assert!(edit("nowhere", "x", false).unwrap_err().contains("not in this file"));
        assert!(edit("", "x", false).is_err() && edit("def", "def", false).is_err());
        edit("def ", "async def ", true).unwrap();
        assert_eq!(held().matches("async def ").count(), 2);
        // a passage found everywhere, replaced by a long one
        let before = held();
        assert!(edit("n", &"x".repeat(400_000), true).unwrap_err().contains("nothing was changed"));
        assert_eq!(held(), before);
    }

    #[test]
    fn it_needs_the_right_to_read_and_the_right_to_write() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let file = root.join("a");
        std::fs::write(&file, "one").unwrap();
        for (fs_read, fs_write) in [(vec![root.clone()], vec![]), (vec![], vec![root.clone()]), (vec![], vec![])] {
            let caps = Capabilities { fs_read, fs_write, ..Default::default() };
            assert!(edit_checked(&caps, &[], &file, "one", "two", false).is_err());
        }
        let caps = Capabilities { fs_read: vec![root.clone()], fs_write: vec![root.clone()], ..Default::default() };
        assert!(edit_checked(&caps, std::slice::from_ref(&file), &file, "one", "two", false).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one");
    }
}
