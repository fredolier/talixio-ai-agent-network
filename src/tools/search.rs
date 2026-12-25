//! `search_files`: where a text appears under a directory, with file and line. Each file is opened
//! with the same checks as `read_file`; links are not followed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use super::files::read_bytes_checked;
use super::{blocking, text};
use crate::node::Node;
use crate::policy::Capabilities;

const MAX_FILE: u64 = 1024 * 1024;
const MAX_FILES: usize = 20_000;
const MAX_MATCHES: usize = 200;
const LINE: usize = 240;
/// What a tool made, not what a person wrote: never worth a search.
const SKIPPED: [&str; 7] = [".git", "node_modules", "target", "vendor", "dist", "__pycache__", ".venv"];

pub(super) async fn search_files(node: &Arc<Node>, input: &Value) -> Result<String, String> {
    let (node, asked) = (node.clone(), PathBuf::from(text(input, "path")?));
    let wanted = text(input, "text")?.to_string();
    let ending = input["ending"].as_str().unwrap_or("").to_string();
    blocking(move || search_checked(&node.caps, &node.deny, &asked, &wanted, &ending)).await
}

fn search_checked(caps: &Capabilities, denied: &[PathBuf], asked: &Path, wanted: &str, ending: &str) -> Result<String, String> {
    if wanted.trim().is_empty() || wanted.contains('\n') {
        return Err("`text` is one line, not empty".into());
    }
    let root = caps.resolve_read(asked, denied)?;
    let lower = wanted.to_lowercase();
    let (mut found, mut seen, mut read, mut waiting) = (Vec::new(), 0, 0, vec![root.clone()]);
    'walk: while let Some(at) = waiting.pop() {
        let Ok(kind) = at.symlink_metadata().map(|m| m.file_type()) else { continue };
        if kind.is_dir() {
            let Ok(entries) = std::fs::read_dir(&at) else { continue };
            let mut inside: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| !p.file_name().is_some_and(|n| SKIPPED.iter().any(|s| n == *s))).collect();
            // taken from the end: in the order of the names
            inside.sort_by(|a, b| b.cmp(a));
            waiting.append(&mut inside);
            continue;
        }
        if !kind.is_file() || !at.to_string_lossy().ends_with(ending) {
            continue;
        }
        seen += 1;
        if seen > MAX_FILES {
            found.push(format!("[stopped after {MAX_FILES} files: search a smaller directory]"));
            break;
        }
        // a directory kept from the agent, a file too large, a binary: passed over
        let Ok(bytes) = read_bytes_checked(caps, denied, &at, MAX_FILE) else { continue };
        read += 1;
        if bytes.contains(&0) {
            continue;
        }
        let name = at.strip_prefix(&root).ok().filter(|p| !p.as_os_str().is_empty()).unwrap_or(&at).display().to_string();
        for (n, line) in String::from_utf8_lossy(&bytes).lines().enumerate().filter(|(_, l)| l.to_lowercase().contains(&lower)) {
            if found.len() >= MAX_MATCHES {
                found.push(format!("[stopped at {MAX_MATCHES} lines: search a longer text or a smaller directory]"));
                break 'walk;
            }
            found.push(format!("{name}:{}: {}", n + 1, crate::clean(line.trim_end(), LINE, false)));
        }
    }
    Ok(if found.is_empty() { format!("nothing found ({read} files read)") } else { found.join("\n") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_finds_lines_and_stays_where_the_agent_may_read() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (open, private) = (root.join("open"), root.join("private"));
        for dir in ["open/src", "open/kept", "open/node_modules/x", "private"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for (file, held) in [
            ("open/src/a.py", "one\ndef Total(x):\n"),
            ("open/src/b.md", "the total\n"),
            ("open/kept/k", "total secret\n"),
            ("open/node_modules/x/i.js", "total\n"),
            ("open/bin", "total\0\n"),
            ("private/p", "total elsewhere\n"),
        ] {
            std::fs::write(root.join(file), held).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&private, open.join("link")).unwrap();
        let caps = Capabilities { fs_read: vec![open.clone()], ..Default::default() };
        let search = |at: &Path, wanted: &str, ending: &str| search_checked(&caps, &[open.join("kept")], at, wanted, ending);
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(search(&open, "total", "").unwrap(), format!("src{sep}a.py:2: def Total(x):\nsrc{sep}b.md:1: the total"));
        assert_eq!(search(&open, "total", ".py").unwrap(), format!("src{sep}a.py:2: def Total(x):"));
        assert!(search(&open, "absent", "").unwrap().contains("nothing found (3 files read)"), "the file it may not read is not counted");
        assert!(search(&private, "total", "").is_err() && search(&open.join("kept"), "total", "").is_err());
        assert!(search(&open, " ", "").is_err());
        // bounded
        std::fs::write(open.join("src/many"), "total\n".repeat(5000)).unwrap();
        assert_eq!(search(&open, "total", "").unwrap().lines().count(), MAX_MATCHES + 1);
    }
}
