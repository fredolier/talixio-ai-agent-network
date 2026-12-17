//! Scoped API tokens: what a client of the master's API (Talixio AI Assistant, a script) may do.
//!
//! The master's own token (`api-token`, or `TALIXIO_API_TOKEN`) opens everything. The operator
//! can hand out narrower tokens with `talixio-agent token add`:
//!
//! - `read`: see the tree, the journal, the models, roles, packs, tasks, missions, spend;
//! - `message`: `read`, plus write to the master, start or stop a mission, stop an agent;
//! - `approve`: `message`, plus answer the master's pending approvals (a human's answer, relayed);
//! - `admin`: everything, like the master's own token.
//!
//! Only a SHA-256 of each token is kept, in `<state_dir>/api-tokens.json` (private to the
//! master's account). The token itself is shown once, when it is made. The file is read again
//! when it changes, so adding or removing a token needs no restart.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// File of the scoped tokens, in the state directory.
pub const FILE: &str = "api-tokens.json";
/// A name is short and plain: it is written in the journal.
const MAX_NAME: usize = 40;
/// At most this many scoped tokens.
const MAX_TOKENS: usize = 64;

/// What a token allows. Each scope includes the ones before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Read,
    Message,
    Approve,
    Admin,
}

impl Scope {
    pub fn parse(text: &str) -> Result<Scope, String> {
        match text {
            "read" => Ok(Scope::Read),
            "message" => Ok(Scope::Message),
            "approve" => Ok(Scope::Approve),
            "admin" => Ok(Scope::Admin),
            other => Err(format!("unknown scope « {} »: read, message, approve or admin", crate::clean(other, 20, false))),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Scope::Read => "read",
            Scope::Message => "message",
            Scope::Approve => "approve",
            Scope::Admin => "admin",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub name: String,
    pub scope: Scope,
    /// SHA-256 of the token, in hexadecimal.
    pub hash: String,
    /// Seconds since 1970, when it was made.
    #[serde(default)]
    pub created: u64,
}

/// Who called: the token's name and what it allows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    pub name: String,
    pub scope: Scope,
}

/// The scoped tokens of a master, read again when their file changes.
/// Time, size and inode of the token file.
type Stamp = (SystemTime, u64, u64);

pub struct Tokens {
    path: PathBuf,
    cache: Mutex<(Option<Stamp>, Vec<Entry>)>,
}

fn digest(token: &str) -> String {
    crate::hex(&Sha256::digest(token.as_bytes()))
}

impl Tokens {
    pub fn new(state_dir: &Path) -> Tokens {
        Tokens { path: state_dir.join(FILE), cache: Mutex::new((None, Vec::new())) }
    }

    /// The scoped token matching `given`, if any. A file that is not private to the master's
    /// account, or that does not parse, gives no token at all (and says so once in stderr).
    pub fn check(&self, given: &str) -> Option<Caller> {
        if given.len() < 32 {
            return None;
        }
        let modified = stamp(&self.path);
        let mut cache = self.cache.lock().unwrap();
        if cache.0 != modified {
            cache.1 = match modified {
                None => Vec::new(),
                Some(_) => match load(&self.path) {
                    Ok(entries) => entries,
                    Err(e) => {
                        eprintln!("scoped API tokens ignored: {e}");
                        Vec::new()
                    }
                },
            };
            cache.0 = modified;
        }
        let hash = digest(given);
        // compare against every entry, in constant time each
        let mut found = None;
        for entry in &cache.1 {
            if crate::secret_eq(&hash, &entry.hash) && found.is_none() {
                found = Some(Caller { name: entry.name.clone(), scope: entry.scope });
            }
        }
        found
    }
}

/// What tells a changed file: time, size and, where there is one, the inode (a save renames a new
/// file into place, so a remove within the same clock tick is still seen).
fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let inode = 0;
    Some((meta.modified().ok()?, meta.len(), inode))
}

/// Reads the token file; it must be a private regular file.
pub fn load(path: &Path) -> Result<Vec<Entry>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    crate::config::ensure_private(path).map_err(|e| e.to_string())?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let entries: Vec<Entry> = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    for entry in &entries {
        if entry.hash.len() != 64 || !entry.hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("{}: token « {} » has no valid hash", path.display(), crate::clean(&entry.name, MAX_NAME, false)));
        }
    }
    Ok(entries)
}

fn save(path: &Path, entries: &[Entry]) -> Result<(), String> {
    let text = serde_json::to_string_pretty(entries).map_err(|e| e.to_string())?;
    let temp = path.with_extension("json.new");
    let _ = std::fs::remove_file(&temp);
    {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp).map_err(|e| format!("{}: {e}", temp.display()))?;
        crate::os::make_private(&temp)?;
        file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&temp, path).map_err(|e| format!("{}: {e}", path.display()))
}

fn valid_name(name: &str) -> Result<(), String> {
    if name.eq_ignore_ascii_case("owner") {
        return Err("« owner » names the master's own token: choose another name".into());
    }
    if name.is_empty() || name.len() > MAX_NAME || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.') {
        return Err(format!("a token name is 1 to {MAX_NAME} letters, digits, « - », « _ » or « . »"));
    }
    Ok(())
}

/// Makes a token: returns it, once. Its name must be new.
pub fn add(state_dir: &Path, name: &str, scope: Scope) -> Result<String, String> {
    valid_name(name)?;
    let path = state_dir.join(FILE);
    let mut entries = load(&path)?;
    if entries.iter().any(|e| e.name == name) {
        return Err(format!("a token named « {name} » already exists: remove it first"));
    }
    if entries.len() >= MAX_TOKENS {
        return Err(format!("at most {MAX_TOKENS} scoped tokens"));
    }
    let token = format!("tx{}_{}", scope.name().chars().next().unwrap_or('x'), crate::random_hex(2));
    let created = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    entries.push(Entry { name: name.to_string(), scope, hash: digest(&token), created });
    save(&path, &entries)?;
    Ok(token)
}

/// Removes a token by name. Effective at the next request.
pub fn remove(state_dir: &Path, name: &str) -> Result<(), String> {
    let path = state_dir.join(FILE);
    let mut entries = load(&path)?;
    let before = entries.len();
    entries.retain(|e| e.name != name);
    if entries.len() == before {
        return Err(format!("no token named « {} »", crate::clean(name, MAX_NAME, false)));
    }
    save(&path, &entries)
}

/// The tokens, without their hashes.
pub fn list(state_dir: &Path) -> Result<Vec<(String, Scope, u64)>, String> {
    Ok(load(&state_dir.join(FILE))?.into_iter().map(|e| (e.name, e.scope, e.created)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("talixio-access-{}", crate::random_hex(1)));
        std::fs::create_dir_all(&dir).unwrap();
        crate::os::make_private(&dir).unwrap();
        dir
    }

    #[test]
    fn no_scoped_token_takes_the_owners_name() {
        let dir = std::env::temp_dir().join(format!("tx-owner-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(add(&dir, "owner", Scope::Read).is_err() && add(&dir, "Owner", Scope::Read).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_token_opens_its_scope_and_nothing_once_removed() {
        let dir = dir();
        let tokens = Tokens::new(&dir);
        assert!(tokens.check(&"a".repeat(40)).is_none(), "no file, no token");
        let read = add(&dir, "assistant", Scope::Read).unwrap();
        let msg = add(&dir, "assistant-msg", Scope::Message).unwrap();
        assert!(add(&dir, "assistant", Scope::Admin).is_err(), "names are unique");
        assert!(add(&dir, "bad name", Scope::Read).is_err());
        assert_eq!(tokens.check(&read), Some(Caller { name: "assistant".into(), scope: Scope::Read }));
        assert_eq!(tokens.check(&msg).unwrap().scope, Scope::Message);
        assert!(tokens.check(&format!("{read}x")).is_none());
        // the file holds hashes only
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!text.contains(&read) && !text.contains(&msg));
        // removal is effective without restart (mtime may not move within the same tick: force it)
        std::thread::sleep(std::time::Duration::from_millis(20));
        remove(&dir, "assistant").unwrap();
        *tokens.cache.lock().unwrap() = (None, Vec::new());
        assert!(tokens.check(&read).is_none());
        assert!(tokens.check(&msg).is_some());
        assert!(remove(&dir, "assistant").is_err());
        assert_eq!(list(&dir).unwrap().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn scopes_are_ordered_and_parsed() {
        assert!(Scope::Read < Scope::Message && Scope::Message < Scope::Approve && Scope::Approve < Scope::Admin);
        assert_eq!(Scope::parse("approve"), Ok(Scope::Approve));
        assert!(Scope::parse("root").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_others_can_write_gives_no_token() {
        use std::os::unix::fs::PermissionsExt;
        let dir = dir();
        let token = add(&dir, "a", Scope::Admin).unwrap();
        std::fs::set_permissions(dir.join(FILE), std::fs::Permissions::from_mode(0o666)).unwrap();
        assert!(Tokens::new(&dir).check(&token).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
