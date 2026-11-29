//! The shelf of the `workshop` pack, read by the master for the interface.
//!
//! The shelf is a directory agents write: packs they propose, each with a status and a review.
//! The master only reads it, to show it to the operator; it believes nothing in it. Nothing is
//! read through a link, nothing outside the shelf, nothing of unexpected shape or size, and
//! what is shown is plain text. A pack on the shelf is never in service.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// Packs shown, and entries shown for one pack, at most.
const MAX_NAMES: usize = 200;
const MAX_ENTRIES: usize = 20;
/// Entries shown in all, names looked at in one directory, and characters of review in all:
/// what one reading may cost, whatever agents put on the shelf.
const MAX_SHOWN: usize = 200;
const MAX_LOOKED: usize = 4000;
const MAX_REVIEWS: usize = 256 * 1024;
/// Characters of a review shown.
const MAX_REVIEW: usize = 6000;
/// A reading is kept this long: the interface asks often, and from several pages at once.
const KEPT: std::time::Duration = std::time::Duration::from_secs(10);

/// What a reading found. `truncated`: there was more than is shown.
#[derive(Debug, Clone, Serialize)]
pub struct Shelf {
    pub entries: Vec<Entry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub name: String,
    /// The first twelve digits of the identifier: the name of the entry on the shelf.
    pub short: String,
    /// `submitted`, `accepted`, `refused`, or `unreadable`.
    pub status: String,
    /// When the status was written (seconds since 1970), as the status file says.
    pub when: u64,
    /// The full identifier and the version, as the status file says.
    pub id: String,
    pub version: String,
    /// The beginning of the review, as plain text. Written by agents.
    pub review: String,
    /// The pack is laid out under `accepted/<name>`, ready for the operator to read.
    pub laid_out: bool,
}

fn name_ok(name: &str) -> bool {
    (1..=40).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !name.starts_with('-')
}

fn real_dir(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

/// Up to `max` bytes of a plain file below the shelf: never a link, never anything else.
fn small_file(path: &Path, max: u64) -> Option<Vec<u8>> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    crate::os::no_follow(&mut options);
    let file = options.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    // a second name elsewhere (hard link) may be a file from outside the shelf
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() > 1 {
            return None;
        }
    }
    let mut bytes = Vec::new();
    file.take(max).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The names in a directory that pass `keep`, sorted, at most `max`; and whether some were
/// left out. No more than `MAX_LOOKED` names are looked at, whatever the directory holds.
fn names(dir: &Path, max: usize, keep: impl Fn(&str) -> bool) -> (Vec<String>, bool) {
    let Ok(read) = std::fs::read_dir(dir) else { return (Vec::new(), false) };
    let mut looked = 0;
    let mut found: Vec<String> = read.take(MAX_LOOKED).inspect(|_| looked += 1).flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| keep(n)).collect();
    found.sort();
    let cut = looked == MAX_LOOKED || found.len() > max;
    found.truncate(max);
    (found, cut)
}

/// The last reading, kept a few seconds: asking often costs one reading.
pub fn read_kept(shelf: &Path, denied: &[PathBuf]) -> Result<Shelf, String> {
    type Kept = Option<(std::time::Instant, PathBuf, Result<Shelf, String>)>;
    static LAST: std::sync::Mutex<Kept> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((when, dir, result)) = &*last {
        if when.elapsed() < KEPT && dir == shelf {
            return result.clone();
        }
    }
    let result = read(shelf, denied);
    *last = Some((std::time::Instant::now(), shelf.to_path_buf(), result.clone()));
    result
}

/// What the shelf holds. `denied`: directories never read, whatever the shelf points at.
pub fn read(shelf: &Path, denied: &[PathBuf]) -> Result<Shelf, String> {
    if !shelf.is_absolute() || !real_dir(shelf) {
        return Err("the shelf is not a directory yet".into());
    }
    let root = shelf.canonicalize().map_err(|e| e.to_string())?;
    if denied.iter().any(|d| root.starts_with(d) || d.starts_with(&root)) {
        return Err("the shelf cannot be a directory reserved to the master".into());
    }
    let submitted = root.join("submitted");
    let mut entries = Vec::new();
    let mut reviews = 0;
    if !real_dir(&submitted) {
        return Ok(Shelf { entries, truncated: false });
    }
    let (packs, mut truncated) = names(&submitted, MAX_NAMES, name_ok);
    for name in packs {
        let of_pack = submitted.join(&name);
        if !real_dir(&of_pack) {
            continue;
        }
        let laid_out = real_dir(&root.join("accepted").join(&name));
        let (shorts, cut) = names(&of_pack, MAX_ENTRIES, |n| n.len() == 12 && n.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        truncated |= cut;
        for short in shorts {
            if entries.len() == MAX_SHOWN {
                return Ok(Shelf { entries, truncated: true });
            }
            let entry = of_pack.join(&short);
            if !real_dir(&entry) {
                continue;
            }
            let mut found = Entry { name: name.clone(), short: short.clone(), status: "unreadable".into(), when: 0, id: String::new(), version: String::new(), review: String::new(), laid_out: false };
            // exactly the line the commands write, or nothing
            let line = small_file(&entry.join("status"), 300).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
            let parts: Vec<&str> = line.lines().next().unwrap_or("").split(' ').collect();
            if let [status, when, id, version] = parts[..] {
                let version_ok = (1..=64).contains(&version.len()) && version.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')) && version.as_bytes()[0].is_ascii_alphanumeric();
                let id_ok = id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) && id.starts_with(short.as_str());
                if let (true, Ok(when), true, true) = (matches!(status, "submitted" | "accepted" | "refused"), when.parse::<u64>(), id_ok, version_ok) {
                    found.status = status.into();
                    found.when = when;
                    found.id = id.into();
                    found.version = version.into();
                }
            }
            if (found.status == "accepted" || found.status == "refused") && reviews < MAX_REVIEWS {
                if let Some(bytes) = small_file(&entry.join("review.md"), MAX_REVIEW as u64 * 4) {
                    let text: String = String::from_utf8_lossy(&bytes).chars().map(|c| if c == '\n' || c == '\t' || (' '..='~').contains(&c) { c } else { '?' }).take(MAX_REVIEW).collect();
                    reviews += text.len();
                    found.review = text;
                }
            }
            found.laid_out = laid_out && found.status == "accepted";
            // a directory swapped for a link while it was read: what was read may come from
            // elsewhere, so it is not shown (the root is canonical: any link changes the path)
            if entry.canonicalize().ok().as_deref() != Some(entry.as_path()) {
                continue;
            }
            entries.push(found);
        }
    }
    Ok(Shelf { entries, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shelf_is_read_as_untrusted_text() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let shelf = base.join("shelf");
        assert!(read(&shelf, &[]).is_err());
        std::fs::create_dir_all(&shelf).unwrap();
        assert!(read(&shelf, &[]).unwrap().entries.is_empty());
        let id = "8c1e04a7d2b9".to_string() + &"0".repeat(52);
        let good = shelf.join("submitted/wordcount/8c1e04a7d2b9");
        std::fs::create_dir_all(&good).unwrap();
        std::fs::write(good.join("status"), format!("accepted 1795900000 {id} 1.0\n")).unwrap();
        std::fs::write(good.join("review.md"), "NO OBJECTION\nread \u{202e}all\u{1b}[31m of it").unwrap();
        std::fs::create_dir_all(shelf.join("accepted/wordcount")).unwrap();
        // odd shapes: a status that is not the commands', a name and an entry that are not ones
        let odd = shelf.join("submitted/wordcount/aaaaaaaaaaaa");
        std::fs::create_dir_all(&odd).unwrap();
        std::fs::write(odd.join("status"), "accepted now <script> 1\n").unwrap();
        std::fs::create_dir_all(shelf.join("submitted/Bad Name/aaaaaaaaaaaa")).unwrap();
        std::fs::create_dir_all(shelf.join("submitted/wordcount/not-an-id")).unwrap();
        // an identifier that is not the entry's own
        let other = shelf.join("submitted/wordcount/bbbbbbbbbbbb");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("status"), format!("refused 1 {id} 1.0\n")).unwrap();
        let entries = read(&shelf, &[]).unwrap().entries;
        assert_eq!(entries.len(), 3);
        let first = entries.iter().find(|e| e.short == "8c1e04a7d2b9").unwrap();
        assert_eq!((first.status.as_str(), first.when, first.version.as_str(), first.laid_out), ("accepted", 1795900000, "1.0", true));
        assert_eq!(first.review, "NO OBJECTION\nread ?all?[31m of it");
        for short in ["aaaaaaaaaaaa", "bbbbbbbbbbbb"] {
            let e = entries.iter().find(|e| e.short == short).unwrap();
            assert_eq!((e.status.as_str(), e.id.as_str(), e.review.as_str(), e.laid_out), ("unreadable", "", "", false));
        }
        // a directory reserved to the master is never a shelf, nor a shelf above one
        assert!(read(&shelf, std::slice::from_ref(&shelf)).is_err());
        assert!(read(&base, std::slice::from_ref(&shelf)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn nothing_is_read_through_a_link() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let shelf = base.join("shelf");
        let secret = base.join("secret");
        std::fs::create_dir_all(&secret).unwrap();
        let id = "8c1e04a7d2b9".to_string() + &"0".repeat(52);
        std::fs::write(secret.join("status"), format!("accepted 1 {id} 1.0\n")).unwrap();
        std::fs::write(secret.join("review.md"), "KEY-42").unwrap();
        let entry = shelf.join("submitted/p/8c1e04a7d2b9");
        std::fs::create_dir_all(&entry).unwrap();
        // the files of an entry are links to elsewhere
        std::os::unix::fs::symlink(secret.join("status"), entry.join("status")).unwrap();
        std::os::unix::fs::symlink(secret.join("review.md"), entry.join("review.md")).unwrap();
        let entries = read(&shelf, &[]).unwrap().entries;
        assert_eq!((entries[0].status.as_str(), entries[0].review.as_str()), ("unreadable", ""));
        // an entry, a pack, the `submitted` directory or the shelf itself is a link
        std::os::unix::fs::symlink(&secret, shelf.join("submitted/p/aaaaaaaaaaaa")).unwrap();
        std::os::unix::fs::symlink(&secret, shelf.join("submitted/q")).unwrap();
        assert_eq!(read(&shelf, &[]).unwrap().entries.len(), 1);
        std::os::unix::fs::symlink(&shelf, base.join("alias")).unwrap();
        assert!(read(&base.join("alias"), &[]).is_err());
        // a real status but a review that is a link: the status shows, the review does not
        std::fs::remove_file(entry.join("status")).unwrap();
        std::fs::write(entry.join("status"), format!("accepted 1 {id} 1.0\n")).unwrap();
        let entries = read(&shelf, &[]).unwrap().entries;
        assert_eq!((entries[0].status.as_str(), entries[0].review.as_str()), ("accepted", ""));
    }

    #[test]
    fn a_crowded_shelf_is_cut_and_says_so() {
        let base = std::env::temp_dir().join(format!("talixio-shelf-cut-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let shelf = base.join("shelf");
        let id = format!("{:012x}{}", 1, "0".repeat(52));
        for n in 0..(MAX_ENTRIES + 3) {
            let entry = shelf.join(format!("submitted/p/{n:012x}"));
            std::fs::create_dir_all(&entry).unwrap();
            std::fs::write(entry.join("status"), format!("submitted 1 {id} 1.0\n")).unwrap();
        }
        // a review that has a second name elsewhere is not read
        let secret = base.join("secret");
        std::fs::write(&secret, "KEY-42").unwrap();
        let linked = shelf.join(format!("submitted/p/{:012x}", 1));
        std::fs::write(linked.join("status"), format!("accepted 1 {id} 1.0\n")).unwrap();
        std::fs::hard_link(&secret, linked.join("review.md")).unwrap();
        let found = read(&shelf, &[]).unwrap();
        assert!(found.truncated);
        assert_eq!(found.entries.len(), MAX_ENTRIES);
        assert!(found.entries.iter().all(|e| e.review.is_empty()));
        let _ = std::fs::remove_dir_all(&base);
    }
}
