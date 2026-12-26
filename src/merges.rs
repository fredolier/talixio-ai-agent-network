//! The repositories where a person let the fleet merge what a code session asks for (packs/code/forge.sh), or forbade it: kept
//! on the master beside the operator's list (`CODE_PROJECTS`), and laid over it each time a command of the `code` pack receives it.
//!
//! Off until somebody says so, repository by repository. A client's never opens, and « merge=off » of the operator's wins.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::projects::{address_of, same};

/// Said of a project that commands know by this name: `merge=<name>`, or `merge=-<name>` when it was forbidden.
const RULE: &str = "merge";
/// What the operator writes to forbid it, whatever a person chooses.
const NEVER: &str = "merge=off";
const MAX: usize = 500;

/// What a person decided for one repository.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Merge {
    address: String,
    on: bool,
    by: String,
    at_ms: u64,
}

fn file(state_dir: &Path) -> PathBuf {
    state_dir.join("code-merges.json")
}

fn load(state_dir: &Path) -> Result<Vec<Merge>, String> {
    let read = match std::fs::read(file(state_dir)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        read => read.map_err(|e| e.to_string()),
    };
    read.and_then(|text| serde_json::from_slice(&text).map_err(|e| e.to_string())).map_err(|detail| {
        eprintln!("merges: {} : {detail}", file(state_dir).display());
        "the choices made for the merges cannot be read on the master (detail in its error output): nothing is merged until they can".to_string()
    })
}

/// Lays the choices over the list. What cannot be read forbids it everywhere. Returns what to note in the journal.
pub(crate) fn complete(state_dir: &Path, list: &mut String) -> Option<String> {
    let (chosen, note) = match load(state_dir) {
        Ok(chosen) => (chosen, None),
        Err(reason) => (Vec::new(), Some(reason)),
    };
    *list = list.split(';').filter(|l| !l.is_empty()).map(|line| if note.is_some() { format!("{line}|{NEVER}") } else { lay(line, &chosen) }).collect::<Vec<_>>().join(";");
    note
}

/// One line of the list, with a rule more for each choice it covers: its own repository's, or one of its account's.
fn lay(line: &str, chosen: &[Merge]) -> String {
    let (name, address) = (line.split('=').next().unwrap_or(""), address_of(line));
    let mut line = line.to_string();
    for merge in chosen {
        let of = match address.strip_suffix("/*") {
            None if same(address) == same(&merge.address) => name.to_string(),
            Some(account) if same(&merge.address).starts_with(&format!("{}/", same(account))) => slug(same(&merge.address).rsplit('/').next().unwrap_or("")),
            _ => continue,
        };
        line.push_str(&format!("|{RULE}={}{of}", if merge.on { "" } else { "-" }));
    }
    line
}

/// A project's name, from its repository's, as `slug` in `code-repos`.
fn slug(repository: &str) -> String {
    let mut name = String::new();
    for c in repository.chars() {
        match c {
            'a'..='z' | '0'..='9' | '_' | '-' => name.push(c),
            _ if name.ends_with('-') => {}
            _ => name.push('-'),
        }
    }
    name.trim_matches(['-', '_']).chars().take(40).collect()
}

/// Whether these rules let the project of this name be merged, as `project_rules` in `packs/code/project.sh`.
pub(crate) fn on(name: &str, rules: &[String]) -> bool {
    let has = |rule: &str| rules.iter().any(|r| r == rule);
    (has(RULE) || has(&format!("{RULE}={name}"))) && !has(&format!("{RULE}=-{name}")) && !forbidden(rules)
}

/// Whether the operator's own settings forbid it: a merge goes through a pull request.
pub(crate) fn forbidden(rules: &[String]) -> bool {
    rules.iter().any(|r| r == NEVER || r == "pr=off")
}

/// Keeps a person's choice for the repository at this address.
pub(crate) fn keep(state_dir: &Path, address: &str, on: bool, by: &str) -> Result<(), String> {
    let mut chosen = load(state_dir)?;
    chosen.retain(|m| same(&m.address) != same(address));
    if chosen.len() >= MAX {
        return Err(format!("{MAX} repositories at most are decided one by one"));
    }
    chosen.push(Merge { address: address.to_string(), on, by: crate::clean(by, 40, false), at_ms: crate::now_ms() });
    let text = serde_json::to_vec_pretty(&chosen).map_err(|e| e.to_string())?;
    crate::connect::write_private(&file(state_dir), &text).map_err(|detail| {
        eprintln!("merges: {detail}");
        "the master could not write its state directory (detail in its error output)".to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(line: &str) -> Vec<String> {
        line.split('|').skip(1).map(str::to_string).collect()
    }

    #[test]
    fn a_choice_is_for_its_repository_alone() {
        let dir = tempfile::tempdir().unwrap();
        let list = "mine=https://github.com/Acme/*|companion|pr=draft;cards=https://gitlab.com/acme/cards|companion;x=https://github.com/other/site|merge";
        let laid = || {
            let mut list = list.to_string();
            assert!(complete(dir.path(), &mut list).is_none());
            list
        };
        assert_eq!(laid(), list, "nothing is merged until somebody says so");
        keep(dir.path(), "https://github.com/acme/My.Site.git", true, "a").unwrap();
        keep(dir.path(), "https://gitlab.com/acme/cards", true, "a").unwrap();
        keep(dir.path(), "https://github.com/other/site", false, "a").unwrap();
        let lines: Vec<Vec<String>> = laid().split(';').map(rules).collect();
        assert!(on("my-site", &lines[0]) && !on("demo", &lines[0]) && !on("mine", &lines[0]), "{lines:?}");
        assert!(on("cards", &lines[1]));
        assert!(!on("x", &lines[2]), "a person's no is stronger than the operator's yes");
        // changed: one choice for each
        keep(dir.path(), "https://www.github.com/acme/my.site", false, "a").unwrap();
        assert!(!on("my-site", &rules(laid().split(';').next().unwrap())) && load(dir.path()).unwrap().len() == 3);
        // the operator's no is stronger than a person's yes, and without a pull request there is nothing to merge
        for no in ["merge=off", "pr=off"] {
            assert!(!on("cards", &rules(&lay(&format!("cards=https://gitlab.com/acme/cards|{no}"), &load(dir.path()).unwrap()))), "{no}");
        }
    }

    #[test]
    fn choices_that_cannot_be_read_forbid_it_everywhere() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(file(dir.path()), "{").unwrap();
        let mut list = "x=https://github.com/other/site|merge".to_string();
        assert!(complete(dir.path(), &mut list).unwrap().contains("nothing is merged"));
        assert!(!on("x", &rules(&list)));
    }
}
