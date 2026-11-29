//! Files that go up the link: a parent takes a file or a directory from one of its children.
//!
//! The parent asks, the child's process answers from its own rights (what the agent may read,
//! never its reserved directories), and the parent writes what it gets where its own agent may
//! write. Nothing is believed on either side: the child checks every path again, the parent
//! checks every name, every size and every byte count.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::policy::Capabilities;
use crate::protocol::FileEntry;

/// Files in one transfer, at most.
pub const MAX_FILES: usize = 512;
/// Size of one file, at most.
pub const MAX_FILE: u64 = 16 * 1024 * 1024;
/// Size of one transfer, at most.
pub const MAX_TOTAL: u64 = 64 * 1024 * 1024;
/// Bytes per answer: once in base64 and JSON, well under the size of a small frame.
pub const CHUNK: usize = 192 * 1024;
/// Levels of directories below the one asked for.
const MAX_DEPTH: usize = 12;
/// Length of a relative name, in bytes.
const MAX_REL: usize = 512;

/// A relative name as it may travel: plain components separated by `/`, nothing that climbs,
/// nothing that a terminal, a shell or another system would read differently.
pub fn valid_rel(rel: &str) -> bool {
    !rel.is_empty()
        && rel.len() <= MAX_REL
        && rel.split('/').all(|part| {
            !part.is_empty()
                && part.len() <= 255
                && part != "."
                && part != ".."
                && !part.chars().any(|c| c.is_control() || matches!(c, '\\' | ':' | '\u{2028}' | '\u{2029}' | '\u{feff}') || ('\u{202a}'..='\u{202e}').contains(&c) || ('\u{2066}'..='\u{2069}').contains(&c))
        })
}

/// Child side: what `path` holds, if the agent may read it. A file gives one entry with an
/// empty name; a directory gives its regular files, sorted. A link, a device, a file out of
/// the agent's rights or a transfer too large refuses the whole request: nothing is skipped
/// in silence.
pub fn list(caps: &Capabilities, denied: &[PathBuf], path: &Path) -> Result<(bool, Vec<FileEntry>), String> {
    not_a_link(path)?;
    let root = caps.resolve_read(path, denied)?;
    let meta = root.symlink_metadata().map_err(|e| e.to_string())?;
    if meta.is_file() {
        one_name(&meta)?;
        if meta.len() > MAX_FILE {
            return Err(format!("file too large ({} bytes, at most {MAX_FILE})", meta.len()));
        }
        return Ok((false, vec![FileEntry { rel: String::new(), size: meta.len() }]));
    }
    if !meta.is_dir() {
        return Err("neither a file nor a directory".into());
    }
    let mut entries = Vec::new();
    let mut total = 0u64;
    let mut stack = vec![(root.clone(), String::new(), 0usize)];
    while let Some((dir, prefix, depth)) = stack.pop() {
        for item in std::fs::read_dir(&dir).map_err(|e| format!("{} : {e}", dir.display()))? {
            let item = item.map_err(|e| e.to_string())?;
            let name = item.file_name().into_string().map_err(|_| "a name is not valid text".to_string())?;
            let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            if !valid_rel(&rel) {
                return Err(format!("a name cannot travel: {}", crate::clean(&rel, 120, false)));
            }
            let full = item.path();
            // a reserved directory is not walked, and nothing of it is said
            if denied.iter().any(|d| full.starts_with(d)) {
                return Err("the directory holds a directory reserved to the agent".into());
            }
            let meta = full.symlink_metadata().map_err(|e| e.to_string())?;
            if meta.is_dir() {
                if depth >= MAX_DEPTH {
                    return Err(format!("too many levels of directories (at most {MAX_DEPTH})"));
                }
                stack.push((full, rel, depth + 1));
            } else if meta.is_file() {
                caps.resolve_read(&full, denied).map_err(|_| "the directory holds a file the agent may not read".to_string())?;
                one_name(&meta)?;
                if meta.len() > MAX_FILE {
                    return Err(format!("{rel}: file too large ({} bytes, at most {MAX_FILE})", meta.len()));
                }
                total += meta.len();
                if entries.len() >= MAX_FILES || total > MAX_TOTAL {
                    return Err(format!("too much to send at once (at most {MAX_FILES} files and {MAX_TOTAL} bytes)"));
                }
                entries.push(FileEntry { rel, size: meta.len() });
            } else {
                return Err(format!("{rel}: neither a file nor a directory (a link is not sent)"));
            }
        }
    }
    entries.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok((true, entries))
}

/// Child side: up to `CHUNK` bytes of one file, from `offset`. `rel` is empty when `path` is
/// the file itself. The right is checked on the file that is actually open.
pub fn read(caps: &Capabilities, denied: &[PathBuf], path: &Path, rel: &str, offset: u64) -> Result<Vec<u8>, String> {
    let asked = if rel.is_empty() {
        path.to_path_buf()
    } else {
        if !valid_rel(rel) {
            return Err("invalid name".into());
        }
        path.join(rel)
    };
    not_a_link(path)?;
    // no link on the way below the directory asked for: what was listed is what is read
    if !rel.is_empty() {
        let mut at = caps.resolve_read(path, denied)?;
        for part in rel.split('/') {
            at.push(part);
            if at.symlink_metadata().map_err(|e| e.to_string())?.file_type().is_symlink() {
                return Err("a link is not sent".into());
            }
        }
    }
    let real = caps.resolve_read(&asked, denied)?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    crate::os::no_follow(&mut options);
    let mut file = options.open(&real).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a file".into());
    }
    crate::os::same_file(&file, &caps.resolve_read(&asked, denied)?)?;
    if crate::os::link_count(&file)? > 1 {
        return Err("a file with several names (hard link) is not sent".into());
    }
    if offset > meta.len() || meta.len() > MAX_FILE {
        return Err("the file changed during the transfer".into());
    }
    file.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(CHUNK as u64).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// The path asked for is itself what it names, not a link to something else.
fn not_a_link(path: &Path) -> Result<(), String> {
    match path.symlink_metadata() {
        Ok(meta) if meta.file_type().is_symlink() => Err("a link is not sent".into()),
        Ok(_) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// A file with a second name elsewhere (hard link) is not sent: it may be a file from
/// outside the directories the agent may read.
fn one_name(meta: &std::fs::Metadata) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() > 1 {
            return Err("a file with several names (hard link) is not sent".into());
        }
    }
    let _ = meta;
    Ok(())
}

/// Parent side: is this listing, sent by a child, one that may be written here? The child is
/// not believed: names, count and sizes are checked again.
pub fn check_listing(dir: bool, entries: &[FileEntry]) -> Result<u64, String> {
    if entries.is_empty() {
        return Err("nothing to take: the directory holds no file".into());
    }
    if entries.len() > MAX_FILES {
        return Err("the child announced too many files".into());
    }
    if !dir && (entries.len() != 1 || !entries[0].rel.is_empty()) {
        return Err("the child's answer is not well-formed".into());
    }
    let mut total = 0u64;
    let mut seen = std::collections::BTreeSet::new();
    for entry in entries {
        if dir && !valid_rel(&entry.rel) {
            return Err("the child announced a name that cannot be written here".into());
        }
        // on a file system that ignores case, two names would be one file
        if !seen.insert(entry.rel.to_lowercase()) {
            return Err("the child announced the same name twice".into());
        }
        if entry.size > MAX_FILE {
            return Err("the child announced a file that is too large".into());
        }
        total = total.saturating_add(entry.size);
    }
    // a file and a directory of the same name cannot both be written
    for entry in entries {
        let lower = entry.rel.to_lowercase();
        let mut at = 0;
        while let Some(slash) = lower[at..].find('/') {
            at += slash;
            if seen.contains(&lower[..at]) {
                return Err("the child announced a name that is both a file and a directory".into());
            }
            at += 1;
        }
    }
    if total > MAX_TOTAL {
        return Err("the child announced too much".into());
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(read: &Path) -> Capabilities {
        Capabilities { fs_read: vec![read.to_path_buf()], ..Default::default() }
    }

    #[test]
    fn names_that_climb_or_deceive_do_not_travel() {
        for good in ["a", "a/b.txt", "dossier/sous dossier/é.md", "-x", ".hidden"] {
            assert!(valid_rel(good), "{good}");
        }
        for bad in ["", "/a", "a/", "a//b", "..", "a/../b", "./a", "a\\b", "a\nb", "c:", "a/\u{202e}b", "a\0"] {
            assert!(!valid_rel(bad), "{bad:?}");
        }
        assert!(!valid_rel(&"a/".repeat(300)));
    }

    #[test]
    fn a_child_lists_and_reads_only_what_its_agent_may_read() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let open = root.join("open");
        std::fs::create_dir_all(open.join("sub")).unwrap();
        std::fs::write(open.join("a.txt"), b"alpha").unwrap();
        std::fs::write(open.join("sub/b.bin"), vec![7u8; CHUNK + 10]).unwrap();
        std::fs::create_dir_all(open.join("empty")).unwrap();
        std::fs::write(root.join("outside.txt"), b"no").unwrap();
        let caps = caps(&open);

        let (dir, entries) = list(&caps, &[], &open).unwrap();
        assert!(dir);
        assert_eq!(entries.iter().map(|e| (e.rel.as_str(), e.size)).collect::<Vec<_>>(), vec![("a.txt", 5), ("sub/b.bin", CHUNK as u64 + 10)]);
        assert_eq!(check_listing(dir, &entries).unwrap(), CHUNK as u64 + 15);
        let (dir, one) = list(&caps, &[], &open.join("a.txt")).unwrap();
        assert!(!dir && one.len() == 1 && one[0].rel.is_empty() && one[0].size == 5);

        assert_eq!(read(&caps, &[], &open, "a.txt", 0).unwrap(), b"alpha");
        assert_eq!(read(&caps, &[], &open.join("a.txt"), "", 2).unwrap(), b"pha");
        assert_eq!(read(&caps, &[], &open, "sub/b.bin", 0).unwrap().len(), CHUNK);
        assert_eq!(read(&caps, &[], &open, "sub/b.bin", CHUNK as u64).unwrap().len(), 10);
        assert!(read(&caps, &[], &open, "sub/b.bin", CHUNK as u64 + 11).is_err());

        // out of the agent's rights, by name or by climbing
        assert!(list(&caps, &[], &root).is_err());
        assert!(list(&caps, &[], &root.join("outside.txt")).is_err());
        assert!(read(&caps, &[], &open, "../outside.txt", 0).is_err());
        assert!(read(&caps, &[], &root.join("outside.txt"), "", 0).is_err());
        // a reserved directory inside a readable one refuses the whole directory, and the file
        let denied = [open.join("sub")];
        assert!(list(&caps, &denied, &open).is_err());
        assert!(read(&caps, &denied, &open, "sub/b.bin", 0).is_err());
        assert!(list(&caps, &denied, &open.join("a.txt")).is_ok());
        // and the refusal says nothing of what the reserved directory holds
        assert!(!list(&caps, &denied, &open).unwrap_err().contains("b.bin"));
        // a file with a second name elsewhere is not sent
        #[cfg(unix)]
        {
            std::fs::hard_link(root.join("outside.txt"), open.join("twin")).unwrap();
            assert!(list(&caps, &[], &open).unwrap_err().contains("several names"));
            assert!(read(&caps, &[], &open, "twin", 0).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_never_sent() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let open = root.join("open");
        std::fs::create_dir_all(&open).unwrap();
        std::fs::write(root.join("secret"), b"s").unwrap();
        std::fs::write(open.join("plain"), b"p").unwrap();
        std::os::unix::fs::symlink(root.join("secret"), open.join("way-out")).unwrap();
        let caps = caps(&open);
        assert!(list(&caps, &[], &open).unwrap_err().contains("link"));
        assert!(read(&caps, &[], &open, "way-out", 0).is_err());
        // a link to a file the agent may read is not sent either: only what is plainly there
        std::fs::remove_file(open.join("way-out")).unwrap();
        std::os::unix::fs::symlink(open.join("plain"), open.join("alias")).unwrap();
        assert!(list(&caps, &[], &open).is_err());
        assert!(read(&caps, &[], &open, "alias", 0).is_err());
        // nor when the path asked for is itself a link
        std::fs::remove_file(open.join("alias")).unwrap();
        std::os::unix::fs::symlink(open.join("plain"), root.join("alias-of-plain")).unwrap();
        std::os::unix::fs::symlink(&open, root.join("alias-of-open")).unwrap();
        let wide = Capabilities { fs_read: vec![root.clone()], ..Default::default() };
        assert!(list(&wide, &[], &root.join("alias-of-plain")).is_err());
        assert!(list(&wide, &[], &root.join("alias-of-open")).is_err());
        assert!(read(&wide, &[], &root.join("alias-of-open"), "plain", 0).is_err());
        std::fs::write(open.join("alias"), b"x").unwrap();
        // nor through a directory that became a link after the listing
        std::fs::remove_file(open.join("alias")).unwrap();
        std::fs::create_dir(open.join("d")).unwrap();
        std::fs::write(open.join("d/f"), b"f").unwrap();
        assert!(read(&caps, &[], &open, "d/f", 0).is_ok());
        std::fs::rename(open.join("d"), open.join("d2")).unwrap();
        std::os::unix::fs::symlink(open.join("d2"), open.join("d")).unwrap();
        assert!(read(&caps, &[], &open, "d/f", 0).is_err());
    }

    #[test]
    fn a_parent_does_not_believe_a_listing() {
        let e = |rel: &str, size: u64| FileEntry { rel: rel.into(), size };
        assert!(check_listing(true, &[]).is_err());
        assert!(check_listing(true, &[e("../x", 1)]).is_err());
        assert!(check_listing(true, &[e("/etc/x", 1)]).is_err());
        assert!(check_listing(true, &[e("", 1)]).is_err());
        assert!(check_listing(true, &[e("a", 1), e("A", 1)]).is_err());
        assert!(check_listing(true, &[e("a", 1), e("a/b", 1)]).is_err());
        assert!(check_listing(true, &[e("a", MAX_FILE + 1)]).is_err());
        assert!(check_listing(true, &(0..5).map(|i| e(&format!("f{i}"), MAX_FILE)).collect::<Vec<_>>()).is_err());
        assert!(check_listing(true, &(0..MAX_FILES + 1).map(|i| e(&format!("f{i}"), 1)).collect::<Vec<_>>()).is_err());
        assert!(check_listing(false, &[e("name", 1)]).is_err());
        assert!(check_listing(false, &[e("", 1), e("b", 1)]).is_err());
        assert_eq!(check_listing(false, &[e("", 9)]).unwrap(), 9);
        assert_eq!(check_listing(true, &[e("a/b", 2), e("a/c", 3), e("ab", 1)]).unwrap(), 6);
    }
}
