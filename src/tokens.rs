//! The git tokens a person typed in the assistant, one per forge: kept on the master beside the operator's `CODE_GIT_TOKEN`
//! (which this never writes), and laid over it each time a command of the `code` pack receives it.
//!
//! A token comes in and never goes out: no route, no journal line and no error holds one. It is only sent to the forge it was
//! given for, and that forge is one the operator's list names, or GitHub or GitLab: a request cannot make the master ask
//! an address of its choice. A project's own token, in the operator's settings, stays that project's.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::node::Node;
use crate::projects::{host_of, hosts, Instead, SETTING};
use crate::secrets::Given;

const VARIABLE: &str = "CODE_GIT_TOKEN";
/// The shortest and longest token taken: GitHub's and GitLab's are between 20 and about 100 characters.
const LENGTHS: std::ops::RangeInclusive<usize> = 20..=255;
/// One change at a time: each one reads the file, asks the forge, then writes.
static CHANGING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The token of one forge.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Token {
    forge: String,
    token: String,
    by: String,
    at_ms: u64,
}

// the token never shows, not even in a debug print
impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Token({})", self.forge)
    }
}

fn file(state_dir: &Path) -> PathBuf {
    state_dir.join("code-tokens.json")
}

/// What the API says of a failure on the disk: the detail goes to the master's error output.
fn hidden(detail: String) -> String {
    eprintln!("tokens: {detail}");
    "the git tokens given from the assistant cannot be read or written on the master (detail in its error output)".to_string()
}

fn load(state_dir: &Path) -> Result<Vec<Token>, String> {
    match std::fs::read(file(state_dir)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        read => read.map_err(|e| e.to_string()).and_then(|text| {
            // serde's message may quote what it read: only where it stopped is told
            serde_json::from_slice(&text).map_err(|e| format!("line {}, column {}: not a list of tokens", e.line(), e.column()))
        }),
    }
    .map_err(hidden)
}

fn save(state_dir: &Path, tokens: &[Token]) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(tokens).map_err(|e| e.to_string())?;
    crate::connect::write_private(&file(state_dir), &text).map_err(hidden)
}

/// Lays the tokens over the operator's in what a command receives. `instead`: these, and not the kept ones. When the kept ones
/// cannot be read, the operator's stand. Returns what to note in the journal.
pub fn complete(state_dir: &Path, given: &mut [Given], instead: Option<&[Token]>) -> Option<String> {
    let list = given.iter().find(|g| !g.secret && g.name == SETTING).map(|g| g.value.clone()).unwrap_or_default();
    let ours = given.iter_mut().find(|g| g.secret && g.name == VARIABLE)?;
    match instead.map_or_else(|| load(state_dir), |tokens| Ok(tokens.to_vec())) {
        Ok(tokens) => {
            ours.value = lay(&ours.value, &list, &tokens);
            None
        }
        Err(reason) => Some(reason),
    }
}

/// `name=token;name=token`, each forge with the person's token when they gave one. The operator's may be a single token, for
/// every forge of their list.
fn lay(operators: &str, list: &str, tokens: &[Token]) -> String {
    if tokens.is_empty() {
        return operators.to_string();
    }
    let mut pairs: Vec<(String, String)> = if operators.contains('=') {
        operators.split(';').filter_map(|item| item.split_once('=')).map(|(name, token)| (name.to_string(), token.to_string())).collect()
    } else {
        hosts(list).into_iter().map(|host| (host, operators.to_string())).collect()
    };
    for token in tokens {
        pairs.retain(|(name, _)| *name != token.forge);
        pairs.push((token.forge.clone(), token.token.clone()));
    }
    pairs.iter().map(|(name, token)| format!("{name}={token}")).collect::<Vec<_>>().join(";")
}

/// One token, or one forge without any, as `code-repos --tokens` tells it.
struct Bearer {
    forge: String,
    /// The project it was given for, in the operator's settings; empty for a forge's own.
    project: String,
    who: String,
    until: String,
    scopes: String,
    /// Why it does not work; empty when it does.
    fault: String,
}

fn read(printed: &str) -> Vec<Bearer> {
    let field = |text: &str| crate::clean(text, 300, false);
    printed
        .lines()
        .filter_map(|line| {
            let [forge, project, who, until, scopes, fault] = line.split('\t').collect::<Vec<_>>()[..] else { return None };
            Some(Bearer { forge: field(forge), project: field(project), who: field(who), until: field(until), scopes: field(scopes), fault: field(fault) })
        })
        .collect()
}

async fn ask(node: &Node, instead: Option<&[Token]>) -> Result<Vec<Bearer>, String> {
    Ok(read(&crate::sessions::run_with(node, "code-repos", &[], None, Some("--tokens"), Instead { choices: None, tokens: instead }).await?))
}

fn view(bearer: &Bearer, kept: &[Token]) -> Value {
    let ours = kept.iter().find(|t| t.forge == bearer.forge && bearer.project.is_empty());
    json!({
        "forge": bearer.forge, "project": bearer.project, "who": bearer.who, "until": bearer.until, "scopes": bearer.scopes, "fault": bearer.fault,
        // given from the assistant, so removed there too; the others are the operator's
        "given": ours.is_some(), "by": ours.map(|t| t.by.as_str()), "at_ms": ours.map(|t| t.at_ms),
    })
}

/// Each token with its forge's word on it, and each forge that has none.
pub async fn list(node: &Node) -> Result<Value, String> {
    let kept = load(&node.state_dir)?;
    Ok(json!({ "tokens": ask(node, Some(&kept)).await?.iter().map(|b| view(b, &kept)).collect::<Vec<_>>() }))
}

fn plain(token: &str) -> bool {
    LENGTHS.contains(&token.len()) && token.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

/// Keeps the `token` of a `forge`, once that forge has taken it.
pub async fn set(node: &Node, body: &Value, by: &str) -> Result<Value, String> {
    let forge = host_of(body["forge"].as_str().unwrap_or("").trim());
    let token = body["token"].as_str().unwrap_or("").trim();
    if !plain(token) {
        return Err("this is not a git token: 20 characters at least, letters, digits, « _ », « - » and « . »".into());
    }
    let _alone = CHANGING.lock().await;
    let mut kept = load(&node.state_dir)?;
    // before the token is sent anywhere
    if !ask(node, Some(&kept)).await?.iter().any(|b| b.forge == forge) {
        return Err(format!("{} is not a forge of this master: the operator names one of its repositories in CODE_PROJECTS first", crate::clean(&forge, 100, false)));
    }
    kept.retain(|t| t.forge != forge);
    kept.push(Token { forge: forge.clone(), token: token.into(), by: crate::clean(by, 40, false), at_ms: crate::now_ms() });
    let told = ask(node, Some(&kept)).await?;
    let own = told.iter().find(|b| b.forge == forge && b.project.is_empty()).ok_or("the master has no git token in its own settings yet: the operator gives the first one there")?;
    if !own.fault.is_empty() {
        return Err(format!("not kept: {}", own.fault));
    }
    save(&node.state_dir, &kept)?;
    node.emit("secret", format!("git token of {forge} given by « {} » (account {})", crate::clean(by, 40, false), own.who));
    Ok(view(own, &kept))
}

/// Forgets the token given for a `forge`: the operator's, when there is one, serves again.
pub async fn remove(node: &Node, body: &Value, by: &str) -> Result<Value, String> {
    let forge = host_of(body["forge"].as_str().unwrap_or("").trim());
    let _alone = CHANGING.lock().await;
    let mut kept = load(&node.state_dir)?;
    let before = kept.len();
    kept.retain(|t| t.forge != forge);
    if kept.len() == before {
        return Err("no token was given for this forge from the assistant: the master's own is only changed in its settings".into());
    }
    save(&node.state_dir, &kept)?;
    node.emit("secret", format!("git token of {forge} removed by « {} »", crate::clean(by, 40, false)));
    Ok(json!({ "forge": forge, "removed": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(forge: &str, value: &str) -> Token {
        Token { forge: forge.into(), token: value.into(), by: "x".into(), at_ms: 1 }
    }

    #[test]
    fn a_persons_token_is_its_forges_and_no_projects() {
        let ours = [token("gitlab.com", "new-lab")];
        assert_eq!(lay("github.com=hub;gitlab.com=old-lab;anki=own", "", &ours), "github.com=hub;anki=own;gitlab.com=new-lab");
        // a single token of the operator's keeps serving the forges of their list, and not the new one's
        let list = "a=https://github.com/acme/a|companion;b=https://www.git.example.org:443/x/*;c=https://github.com/acme/c";
        assert_eq!(lay("one-for-all", list, &ours), "github.com=one-for-all;git.example.org=one-for-all;gitlab.com=new-lab");
        assert_eq!(lay("one-for-all", list, &[]), "one-for-all");
    }

    #[test]
    fn what_would_add_a_token_or_a_header_is_not_one() {
        let good = "glpat-0123456789_abc.DEF";
        assert!(plain(good));
        for bad in ["short", "0123456789012345678;github.com=x", "0123456789012345678=9", "01234567890123456789\r\nX: y", "0123456789 0123456789", &"a".repeat(256)] {
            assert!(!plain(bad), "{bad}");
        }
    }

    #[test]
    fn a_token_never_shows() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(format!("{:?}", token("gitlab.com", "secret-value")), "Token(gitlab.com)");
        save(dir.path(), &[token("gitlab.com", "secret-value")]).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(file(dir.path())).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // unreadable: the operator's token stands, and the journal is told without a word of the file
        std::fs::write(file(dir.path()), r#"[{"forge":"gitlab.com","token":12345678}]"#).unwrap();
        let mut given = vec![Given { name: VARIABLE.into(), value: "theirs".into(), secret: true }];
        let note = complete(dir.path(), &mut given, None).unwrap();
        assert!(given[0].value == "theirs" && !note.contains("1234"), "{note}");
    }
}
