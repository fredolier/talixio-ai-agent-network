//! The repositories where a person let the fleet merge what a code session asks for (packs/code/forge.sh), or forbade it: kept
//! on the master beside the operator's list (`CODE_PROJECTS`), and laid over it each time a command of the `code` pack receives it.
//!
//! Off until somebody says so, repository by repository. A client's never opens, and « merge=off » of the operator's wins. A choice
//! goes with its repository's address and the forge's number for it: `code-repos` applies it to the repository a command works on,
//! where both are known, so a yes never reaches another one of the same name, nor one made later at the same address.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::projects::{address_of, same};

/// The rule that lets it. A person's choice is `merge=<address>#<number>`, or `merge=-<address>#<number>` for a no.
const RULE: &str = "merge";
/// The fleet's own repository: a merge there installs itself on the master the next night, these very checks included.
const OWN: &str = "https://github.com/fredolier/talixio-ai-agent-network";
/// What the operator writes to forbid it, whatever a person chooses.
const NEVER: &str = "merge=off";
const MAX: usize = 500;

/// What a person decided for one repository.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Merge {
    address: String,
    /// The forge's number for it, which a new name does not change.
    id: String,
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

/// One line of the list, with a rule more for each choice that may concern a repository of it: a yes where its address is, a no
/// wherever the operator's own rule lets the fleet merge on that forge, since the repository may have another name by now.
fn lay(line: &str, chosen: &[Merge]) -> String {
    let address = same(address_of(line));
    let allows = line.split('|').any(|rule| rule == RULE);
    let own = Merge { address: OWN.into(), id: String::new(), on: false, by: String::new(), at_ms: 0 };
    let covers = |merge: &Merge| match address.strip_suffix("/*") {
        None => same(&merge.address) == address,
        Some(account) => same(&merge.address).starts_with(&format!("{account}/")),
    };
    let mut laid = line.to_string();
    for merge in chosen.iter().chain([&own]) {
        if if merge.on { covers(merge) } else { allows && forge(&merge.address) == forge(&address) } {
            laid.push_str(&format!("|{RULE}={}{}#{}", if merge.on { "" } else { "-" }, merge.address, merge.id));
        }
    }
    laid
}

fn forge(address: &str) -> String {
    same(address).split('/').next().unwrap_or("").to_string()
}

/// Whether this is the same repository, by its address or by its number.
fn is(merge: &Merge, address: &str, id: &str) -> bool {
    same(&merge.address) == same(address) || (!id.is_empty() && merge.id == id && forge(&merge.address) == forge(address))
}

pub(crate) fn is_own(address: &str) -> bool {
    same(address) == same(OWN)
}

/// Whether these rules, as `code-repos` tells them for one repository, let it be merged.
pub(crate) fn on(rules: &[String]) -> bool {
    rules.iter().any(|r| r == RULE) && !forbidden(rules)
}

/// Whether the operator's own settings forbid it: a merge goes through a pull request.
pub(crate) fn forbidden(rules: &[String]) -> bool {
    rules.iter().any(|r| r == NEVER || r == "pr=off")
}

/// Keeps a person's choice for the repository at this address, of this number.
pub(crate) fn keep(state_dir: &Path, address: &str, id: &str, on: bool, by: &str) -> Result<(), String> {
    let mut chosen = load(state_dir)?;
    chosen.retain(|m| !is(m, address, id));
    if chosen.len() >= MAX {
        return Err(format!("{MAX} repositories at most are decided one by one"));
    }
    chosen.push(Merge { address: address.to_string(), id: id.to_string(), on, by: crate::clean(by, 40, false), at_ms: crate::now_ms() });
    save(state_dir, &chosen)
}

/// A repository closed, or given to a client: the yes it had is gone, and somebody says it again if it opens again.
pub(crate) fn forget_yes(state_dir: &Path, address: &str, id: &str) -> Result<(), String> {
    let mut chosen = load(state_dir)?;
    let before = chosen.len();
    chosen.retain(|m| !(m.on && is(m, address, id)));
    if chosen.len() == before { Ok(()) } else { save(state_dir, &chosen) }
}

fn save(state_dir: &Path, chosen: &[Merge]) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(chosen).map_err(|e| e.to_string())?;
    crate::connect::write_private(&file(state_dir), &text).map_err(|detail| {
        eprintln!("merges: {detail}");
        "the master could not write its state directory (detail in its error output)".to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_goes_with_its_address_and_its_number() {
        let dir = tempfile::tempdir().unwrap();
        let list = "mine=https://github.com/Acme/*|companion;all=https://github.com/other/*|merge;cards=https://gitlab.com/acme/cards|companion;lab=https://gitlab.com/x/*";
        let laid = || {
            let mut list = list.to_string();
            assert!(complete(dir.path(), &mut list).is_none());
            list.split(';').map(str::to_string).collect::<Vec<_>>()
        };
        // nothing is merged until somebody says so, and never the fleet's own repository
        assert_eq!(laid().join(";"), list.replace("|merge", &format!("|merge|merge=-{OWN}#")));
        keep(dir.path(), "https://github.com/acme/My.Site", "7", true, "a").unwrap();
        keep(dir.path(), "https://gitlab.com/acme/cards", "8", true, "a").unwrap();
        keep(dir.path(), "https://github.com/other/site", "9", false, "a").unwrap();
        let lines = laid();
        assert_eq!(lines[0], "mine=https://github.com/Acme/*|companion|merge=https://github.com/acme/My.Site#7");
        assert_eq!(lines[1], format!("all=https://github.com/other/*|merge|merge=-https://github.com/other/site#9|merge=-{OWN}#"));
        assert!(lines[2].ends_with("|merge=https://gitlab.com/acme/cards#8") && lines[3] == "lab=https://gitlab.com/x/*", "{lines:?}");
        // changed under another name: one choice for each repository, and another forge's number is another repository
        keep(dir.path(), "https://github.com/acme/renamed", "7", false, "a").unwrap();
        assert!(laid()[0] == "mine=https://github.com/Acme/*|companion" && load(dir.path()).unwrap().len() == 3);
        // closed, or a client's now: the yes goes, a no stays
        forget_yes(dir.path(), "https://github.com/acme/cards", "8").unwrap();
        forget_yes(dir.path(), "https://github.com/other/site", "9").unwrap();
        assert_eq!(load(dir.path()).unwrap().len(), 3);
        forget_yes(dir.path(), "https://gitlab.com/acme/moved", "8").unwrap();
        assert!(laid()[2] == "cards=https://gitlab.com/acme/cards|companion" && load(dir.path()).unwrap().len() == 2);
        // the operator's no, and no pull request, are stronger than a yes
        let rules = |text: &str| text.split('|').map(str::to_string).collect::<Vec<_>>();
        assert!(on(&rules("companion|merge")) && !on(&rules("merge|merge=off")) && !on(&rules("merge|pr=off")) && !on(&rules("merge=https://github.com/a/b#1")));
    }

    #[test]
    fn choices_that_cannot_be_read_forbid_it_everywhere() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(file(dir.path()), "{").unwrap();
        let mut list = "x=https://github.com/other/site|merge".to_string();
        assert!(complete(dir.path(), &mut list).unwrap().contains("nothing is merged"));
        assert_eq!(list, "x=https://github.com/other/site|merge|merge=off");
    }
}
