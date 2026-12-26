//! Les paquets : des commandes (des scripts, avec leurs arguments permis) et des rôles (des
//! consignes toutes faites) qu'une personne installe pour son maître.
//!
//! Le maître ne s'en installe jamais lui-même : `talixio-agent pack install` est lancé par
//! l'exploitant, dans un dossier que le maître ne peut pas écrire. À son démarrage, le maître
//! vérifie chaque fichier contre l'empreinte SHA-256 notée à l'installation, et refuse de
//! démarrer si l'un d'eux a changé ou s'il peut lui-même écrire le dossier. Chaque commande
//! d'un paquet porte l'empreinte de son programme, revérifiée à chaque lancement.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::policy::ExecRule;

/// Secrets and settings one command may receive, at most (also bounds a request for secrets).
pub const MAX_VARIABLES: usize = 12;

const MANIFEST: &str = "pack.toml";
const LOCK: &str = "pack.lock";
/// Un paquet reste petit : des scripts et des textes.
pub(crate) const MAX_FILE: u64 = 2 * 1024 * 1024;
pub(crate) const MAX_FILES: usize = 64;

/// Les paquets livrés dans l'exécutable.
type Files = &'static [(&'static str, &'static [u8])];
const EMBEDDED: &[(&str, Files)] = &[(
    "catalogue",
    &[
        (MANIFEST, include_bytes!("../packs/catalogue/pack.toml")),
        ("consigne.md", include_bytes!("../packs/catalogue/consigne.md")),
        ("lire-web", include_bytes!("../packs/catalogue/lire-web")),
        ("lire-page", include_bytes!("../packs/catalogue/lire-page")),
        ("sites.txt", include_bytes!("../packs/catalogue/sites.txt")),
    ],
), (
    "audit",
    &[
        (MANIFEST, include_bytes!("../packs/audit/pack.toml")),
        ("brief.md", include_bytes!("../packs/audit/brief.md")),
        ("report.md", include_bytes!("../packs/audit/report.md")),
        ("fetch-repo", include_bytes!("../packs/audit/fetch-repo")),
        ("repo-map", include_bytes!("../packs/audit/repo-map")),
        ("repo-git", include_bytes!("../packs/audit/repo-git")),
        ("new-report", include_bytes!("../packs/audit/new-report")),
        ("check-report", include_bytes!("../packs/audit/check-report")),
        ("build-report", include_bytes!("../packs/audit/build-report")),
        ("Dockerfile", include_bytes!("../packs/audit/Dockerfile")),
    ],
), (
    "notify",
    &[
        (MANIFEST, include_bytes!("../packs/notify/pack.toml")),
        ("guide.md", include_bytes!("../packs/notify/guide.md")),
        ("send-mail", include_bytes!("../packs/notify/send-mail")),
        ("send-webhook", include_bytes!("../packs/notify/send-webhook")),
        ("Dockerfile", include_bytes!("../packs/notify/Dockerfile")),
    ],
), (
    "inventory",
    &[
        (MANIFEST, include_bytes!("../packs/inventory/pack.toml")),
        ("guide.md", include_bytes!("../packs/inventory/guide.md")),
        ("lib.py", include_bytes!("../packs/inventory/lib.py")),
        ("cloud-offers", include_bytes!("../packs/inventory/cloud-offers")),
        ("cloud-providers", include_bytes!("../packs/inventory/cloud-providers")),
        ("Dockerfile", include_bytes!("../packs/inventory/Dockerfile")),
    ],
), (
    "code",
    &[
        (MANIFEST, include_bytes!("../packs/code/pack.toml")),
        ("guide.md", include_bytes!("../packs/code/guide.md")),
        ("lib.sh", include_bytes!("../packs/code/lib.sh")),
        ("project.sh", include_bytes!("../packs/code/project.sh")),
        ("open.sh", include_bytes!("../packs/code/open.sh")),
        ("worker-run.sh", include_bytes!("../packs/code/worker-run.sh")),
        ("worker.sh", include_bytes!("../packs/code/worker.sh")),
        ("code-image", include_bytes!("../packs/code/code-image")),
        ("code-take", include_bytes!("../packs/code/code-take")),
        ("code-try", include_bytes!("../packs/code/code-try")),
        ("code-send", include_bytes!("../packs/code/code-send")),
        ("code-start", include_bytes!("../packs/code/code-start")),
        ("code-status", include_bytes!("../packs/code/code-status")),
        ("code-wait", include_bytes!("../packs/code/code-wait")),
        ("code-result", include_bytes!("../packs/code/code-result")),
        ("code-repos", include_bytes!("../packs/code/code-repos")),
        ("code-stop", include_bytes!("../packs/code/code-stop")),
        ("session.sh", include_bytes!("../packs/code/session.sh")),
        ("postgres-start", include_bytes!("../packs/code/postgres-start")),
        ("apart.sh", include_bytes!("../packs/code/apart.sh")),
        ("run-apart", include_bytes!("../packs/code/run-apart")),
        ("page-browser", include_bytes!("../packs/code/page-browser")),
        ("egress.js", include_bytes!("../packs/code/egress.js")),
        ("answer.js", include_bytes!("../packs/code/answer.js")),
        ("board.js", include_bytes!("../packs/code/board.js")),
        ("account.js", include_bytes!("../packs/code/account.js")),
        ("account.sh", include_bytes!("../packs/code/account.sh")),
        ("forge.js", include_bytes!("../packs/code/forge.js")),
        ("forge.sh", include_bytes!("../packs/code/forge.sh")),
        ("checks.js", include_bytes!("../packs/code/checks.js")),
        ("held.js", include_bytes!("../packs/code/held.js")),
        ("merge.js", include_bytes!("../packs/code/merge.js")),
        ("open-pr.js", include_bytes!("../packs/code/open-pr.js")),
        ("live.sh", include_bytes!("../packs/code/live.sh")),
        ("live-login.js", include_bytes!("../packs/code/live-login.js")),
        ("live-screen.js", include_bytes!("../packs/code/live-screen.js")),
        ("live-settings.json", include_bytes!("../packs/code/live-settings.json")),
        ("managed-settings.json", include_bytes!("../packs/code/managed-settings.json")),
        ("Dockerfile", include_bytes!("../packs/code/Dockerfile")),
    ],
), (
    "docker",
    &[
        (MANIFEST, include_bytes!("../packs/docker/pack.toml")),
        ("guide.md", include_bytes!("../packs/docker/guide.md")),
        ("build-image", include_bytes!("../packs/docker/build-image")),
    ],
), (
    "task",
    &[
        (MANIFEST, include_bytes!("../packs/task/pack.toml")),
        ("guide.md", include_bytes!("../packs/task/guide.md")),
        ("build-task", include_bytes!("../packs/task/build-task")),
        ("run-task", include_bytes!("../packs/task/run-task")),
    ],
), (
    "assistant",
    &[
        (MANIFEST, include_bytes!("../packs/assistant/pack.toml")),
        ("guide.md", include_bytes!("../packs/assistant/guide.md")),
        ("assistant-library", include_bytes!("../packs/assistant/assistant-library")),
        ("Dockerfile", include_bytes!("../packs/assistant/Dockerfile")),
    ],
), (
    "publish",
    &[
        (MANIFEST, include_bytes!("../packs/publish/pack.toml")),
        ("guide.md", include_bytes!("../packs/publish/guide.md")),
        ("lib.py", include_bytes!("../packs/publish/lib.py")),
        ("linkedin-post", include_bytes!("../packs/publish/linkedin-post")),
        ("site-publish", include_bytes!("../packs/publish/site-publish")),
        ("site-stats", include_bytes!("../packs/publish/site-stats")),
        ("mastodon-post", include_bytes!("../packs/publish/mastodon-post")),
        ("bluesky-post", include_bytes!("../packs/publish/bluesky-post")),
        ("mail-campaign", include_bytes!("../packs/publish/mail-campaign")),
        ("Dockerfile", include_bytes!("../packs/publish/Dockerfile")),
    ],
), (
    "watch",
    &[
        (MANIFEST, include_bytes!("../packs/watch/pack.toml")),
        ("guide.md", include_bytes!("../packs/watch/guide.md")),
        ("new-models", include_bytes!("../packs/watch/new-models")),
        ("Dockerfile", include_bytes!("../packs/watch/Dockerfile")),
    ],
), (
    "infra",
    &[
        (MANIFEST, include_bytes!("../packs/infra/pack.toml")),
        ("guide.md", include_bytes!("../packs/infra/guide.md")),
        ("lib.py", include_bytes!("../packs/infra/lib.py")),
        ("infra-state", include_bytes!("../packs/infra/infra-state")),
        ("infra-cve", include_bytes!("../packs/infra/infra-cve")),
        ("Dockerfile", include_bytes!("../packs/infra/Dockerfile")),
    ],
), (
    "prospect",
    &[
        (MANIFEST, include_bytes!("../packs/prospect/pack.toml")),
        ("guide.md", include_bytes!("../packs/prospect/guide.md")),
        ("company-search", include_bytes!("../packs/prospect/company-search")),
        ("Dockerfile", include_bytes!("../packs/prospect/Dockerfile")),
    ],
), (
    "oversight",
    &[
        (MANIFEST, include_bytes!("../packs/oversight/pack.toml")),
        ("guide.md", include_bytes!("../packs/oversight/guide.md")),
    ],
), (
    "debian",
    &[
        (MANIFEST, include_bytes!("../packs/debian/pack.toml")),
        ("guide.md", include_bytes!("../packs/debian/guide.md")),
        ("lib.py", include_bytes!("../packs/debian/lib.py")),
        ("debian-look", include_bytes!("../packs/debian/debian-look")),
        ("debian-discover", include_bytes!("../packs/debian/debian-discover")),
        ("debian-simulate", include_bytes!("../packs/debian/debian-simulate")),
        ("debian-run", include_bytes!("../packs/debian/debian-run")),
        ("debian-propose", include_bytes!("../packs/debian/debian-propose")),
        ("debian-apply", include_bytes!("../packs/debian/debian-apply")),
        ("Dockerfile", include_bytes!("../packs/debian/Dockerfile")),
    ],
), (
    "park",
    &[
        (MANIFEST, include_bytes!("../packs/park/pack.toml")),
        ("guide.md", include_bytes!("../packs/park/guide.md")),
        ("lib.py", include_bytes!("../packs/park/lib.py")),
        ("park-status", include_bytes!("../packs/park/park-status")),
        ("park-create", include_bytes!("../packs/park/park-create")),
        ("park-run", include_bytes!("../packs/park/park-run")),
        ("park-put", include_bytes!("../packs/park/park-put")),
        ("park-extend", include_bytes!("../packs/park/park-extend")),
        ("park-remove", include_bytes!("../packs/park/park-remove")),
        ("Dockerfile", include_bytes!("../packs/park/Dockerfile")),
    ],
), (
    "staffing",
    &[
        (MANIFEST, include_bytes!("../packs/staffing/pack.toml")),
        ("guide.md", include_bytes!("../packs/staffing/guide.md")),
    ],
), (
    "workshop",
    &[
        (MANIFEST, include_bytes!("../packs/workshop/pack.toml")),
        ("guide.md", include_bytes!("../packs/workshop/guide.md")),
        ("lib.sh", include_bytes!("../packs/workshop/lib.sh")),
        ("pack-format.md", include_bytes!("../packs/workshop/pack-format.md")),
        ("security-rules.md", include_bytes!("../packs/workshop/security-rules.md")),
        ("check-pack", include_bytes!("../packs/workshop/check-pack")),
        ("submit-pack", include_bytes!("../packs/workshop/submit-pack")),
        ("rule-pack", include_bytes!("../packs/workshop/rule-pack")),
        ("list-shelf", include_bytes!("../packs/workshop/list-shelf")),
    ],
)];

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub description: String,
    /// Un fichier du paquet à lire avant d'installer (mode d'emploi, consigne à envoyer au maître).
    #[serde(default)]
    pub guide: Option<String>,
    #[serde(default, rename = "command")]
    pub commands: Vec<Command>,
    #[serde(default, rename = "role")]
    pub roles: Vec<Role>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    /// Le nom d'un fichier du paquet.
    pub program: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Arguments permis, comme dans une règle `exec`. Obligatoires : un paquet ne donne jamais
    /// une commande à arguments libres.
    pub args: Vec<String>,
    /// Environment variables the command accepts a secret in (a token, a password). The
    /// operator decides, on the master, which secret goes there and for which roles.
    #[serde(default)]
    pub secrets: Vec<String>,
    /// Plain settings that go with those secrets (the address a token is valid for, a user
    /// name): the operator fills them next to the secret, and they travel with it.
    #[serde(default)]
    pub env: Vec<String>,
    /// Seconds one run may last, for a command slower than the usual two minutes (at most 1800).
    #[serde(default)]
    pub timeout: Option<u64>,
    /// Each run waits for a human's approval (sending mail, publishing, paying): see D9.
    #[serde(default)]
    pub approval: bool,
}

/// A command of an installed pack that accepts secrets: what the master shows to the operator.
#[derive(Clone, Debug, Serialize)]
pub struct SecretCommand {
    /// `pack/program`.
    pub name: String,
    pub program: PathBuf,
    pub secrets: Vec<String>,
    pub env: Vec<String>,
    /// The installed roles that hold this command.
    pub roles: Vec<String>,
    /// SHA-256 of the program: a secret tied to it is for this content, not for the name.
    pub sha256: String,
}

/// The name of a variable a pack may receive: its own, in capitals, so that it cannot be one
/// that the system, the shell or a tool gives a meaning to (`PATH`, `LD_PRELOAD`, `GIT_…`).
pub fn variable_ok(pack: &str, name: &str) -> bool {
    let prefix = format!("{}_", pack.to_uppercase().replace('-', "_"));
    name.len() > prefix.len() && name.starts_with(&prefix) && variable_shape_ok(name)
}

/// The shape alone, for an agent that does not know which pack a command comes from.
pub fn variable_shape_ok(name: &str) -> bool {
    const TAKEN: [&str; 26] = [
        "LD_", "DYLD_", "GIT_", "BASH_", "PYTHON", "NODE_", "NPM_", "PERL", "RUBY", "JAVA_", "SSH_", "LC_", "XDG_", "TALIXIO_", "SSL_", "CURL_", "OPENSSL_", "GCONV_",
        "MALLOC_", "RES_", "DOCKER_", "AWS_", "HTTP_", "HTTPS_", "ALL_", "NO_",
    ];
    (3..=64).contains(&name.len())
        && name.contains('_')
        && name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        && !TAKEN.iter().any(|taken| name.starts_with(taken))
        && !name.ends_with("_PROXY")
        && !crate::spawn::SAFE_ENV.contains(&name)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Role {
    pub name: String,
    pub description: String,
    pub instructions: String,
    /// Les commandes du paquet que ce rôle emploie (noms de programmes).
    #[serde(default)]
    pub commands: Vec<String>,
    /// Modèle conseillé, si le maître le détient.
    #[serde(default)]
    pub model: Option<String>,
    /// Cible conseillée, si le maître l'a.
    #[serde(default)]
    pub target: Option<String>,
    /// Files of the pack that go with this role (a Dockerfile, a configuration file): an agent
    /// of this role may read them and copy them where it may write. Not a place for anything
    /// confidential: an agent that may create the role can read them through it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

/// A file that goes with an installed role: where it is, and the content it must still have.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoleFile {
    pub name: String,
    pub path: PathBuf,
    pub sha256: String,
}

/// The name a role gives to a command: one of its own pack, or `pack/program` of another.
fn command_ref(own: &str, name: &str) -> Option<(String, String)> {
    match name.split_once('/') {
        None => Some((own.to_string(), name.to_string())),
        Some((pack, program)) if plain_name(pack) && plain_name(program) && pack != own => Some((pack.to_string(), program.to_string())),
        Some(_) => None,
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct Lock {
    version: String,
    files: BTreeMap<String, String>,
    /// Paquet venu d'un dépôt signé : la clé qui a signé l'index, et la date de celui-ci.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    depot_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    depot_issued: Option<u64>,
}

/// Un paquet lu, d'où qu'il vienne : son manifeste et ses fichiers.
pub struct Pack {
    pub manifest: Manifest,
    pub files: BTreeMap<String, Vec<u8>>,
    /// Venu d'un dépôt signé : la clé de l'index et sa date (secondes depuis 1970).
    pub origin: Option<(String, u64)>,
}

/// Un rôle installé, prêt à servir : ses consignes et les règles de ses commandes.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct InstalledRole {
    pub pack: String,
    /// La version et l'identifiant (empreinte du contenu) du paquet dont il vient.
    pub version: String,
    pub pack_id: String,
    pub role: Role,
    pub exec: Vec<ExecRule>,
    /// The files that go with the role, for the agent that receives it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<RoleFile>,
}

/// The installed roles a child receives: none unless it may create agents, and then only the
/// roles whose every command it holds itself (a role never brings a command its user lacks).
pub fn roles_for_child(roles: &BTreeMap<String, InstalledRole>, caps: &crate::policy::Capabilities) -> BTreeMap<String, InstalledRole> {
    if caps.spawn.is_none() {
        return BTreeMap::new();
    }
    let own = |rule: &ExecRule| caps.exec.iter().find(|own| own.program == rule.program && own.args == rule.args);
    let mut kept = BTreeMap::new();
    for (name, role) in roles.iter().filter(|(_, role)| role.exec.iter().all(|rule| own(rule).is_some())) {
        let mut role = role.clone();
        // nor a secret its user's own rule does not carry
        for rule in &mut role.exec {
            let held = own(rule).map(|own| own.secrets.clone()).unwrap_or_default();
            rule.secrets.retain(|name| held.contains(name));
            if rule.secrets.is_empty() {
                rule.env.clear();
            }
        }
        kept.insert(name.clone(), role);
    }
    kept
}

/// An installed pack, as the master shows it to the operator.
#[derive(Clone, Debug, Serialize)]
pub struct PackInfo {
    pub name: String,
    pub version: String,
    pub id: String,
    pub description: String,
    pub commands: Vec<CommandInfo>,
    /// Its roles, by their full name (`pack/role`).
    pub roles: Vec<String>,
    /// Its other files (a guide, the files of its roles), by name.
    pub files: Vec<String>,
}

/// A command of an installed pack, as the master shows it.
#[derive(Clone, Debug, Serialize)]
pub struct CommandInfo {
    /// `pack/program`.
    pub name: String,
    pub program: PathBuf,
    pub description: String,
    pub args: Vec<String>,
    pub secrets: Vec<String>,
    pub env: Vec<String>,
    pub timeout: Option<u64>,
    /// The installed roles that use it, of this pack or of another.
    pub roles: Vec<String>,
}

/// Ce que le maître tire des paquets installés.
#[derive(Default)]
pub struct Installed {
    /// Each installed pack, for the interface.
    pub packs: Vec<PackInfo>,
    pub exec: Vec<ExecRule>,
    pub secret_commands: Vec<SecretCommand>,
    pub roles: BTreeMap<String, InstalledRole>,
    pub names: Vec<String>,
    /// L'identifiant de chaque paquet installé, par nom.
    pub ids: BTreeMap<String, String>,
}

/// The module the commands of a pack share, next to them.
const SHARED: &str = "lib.py";

/// What a rule remembers of an installed command: its program, and the shared module it loads
/// when its pack has one. A change to either refuses the command.
fn command_digest(program: &[u8], shared: Option<&[u8]>) -> String {
    match shared {
        None => sha256_hex(program),
        Some(shared) => sha256_hex(format!("{}\0{}", sha256_hex(program), sha256_hex(shared)).as_bytes()),
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Un texte d'une ligne, sans rien qui commande un terminal ni qui se cache : il sera affiché à
/// l'exploitant et inséré dans les consignes du maître.
pub(crate) fn plain_line(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= max && crate::clean(text, max, false) == text && !text.contains(['\n', '\r'])
}

/// Un nom de paquet ou de fichier : court, sans rien qui fasse un chemin ou une option.
pub(crate) fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with(['.', '-'])
        && !name.ends_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        // les noms que Windows réserve à ses périphériques
        && !{
            let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
            matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit())
        }
}

impl Pack {
    pub(crate) fn parse(files: BTreeMap<String, Vec<u8>>) -> Result<Self> {
        let text = files.get(MANIFEST).context("pack.toml manque")?;
        // les fins de ligne d'un autre système ne font pas un autre manifeste
        let text = std::str::from_utf8(text).context("pack.toml n'est pas du texte")?.replace("\r\n", "\n");
        // l'erreur recopie la ligne fautive : nettoyée, elle ne commande pas le terminal
        let manifest: Manifest = toml::from_str(&text).map_err(|e| anyhow::anyhow!("pack.toml invalide : {}", crate::clean(&e.to_string(), 600, true)))?;
        if !plain_name(&manifest.name) {
            bail!("nom de paquet invalide : « {} »", crate::clean(&manifest.name, 80, false));
        }
        // "team/<role>" names the roles the person approved (decision 70): no pack takes that name
        if manifest.name.eq_ignore_ascii_case(crate::staffing::PREFIX) || manifest.name.eq_ignore_ascii_case(crate::staffing::TRIAL) {
            bail!("the pack name \"{}\" is reserved for the team's roles", crate::staffing::PREFIX);
        }
        if !plain_name(&manifest.version) {
            bail!("version invalide (lettres, chiffres, points, tirets)");
        }
        if !plain_line(&manifest.description, 300) {
            bail!("description du paquet : une ligne de 300 caractères au plus, sans caractère de commande");
        }
        if files.len() > MAX_FILES {
            bail!("trop de fichiers ({}, {MAX_FILES} au plus)", files.len());
        }
        if let Some(bad) = files.keys().find(|name| !plain_name(name) || *name == LOCK) {
            bail!("nom de fichier invalide : « {} »", crate::clean(bad, 80, false));
        }
        if manifest.guide.as_ref().is_some_and(|g| !files.contains_key(g)) {
            bail!("le guide annoncé n'est pas dans le paquet");
        }
        for command in &manifest.commands {
            if !files.contains_key(&command.program) || command.program == MANIFEST {
                bail!("commande « {} » : ce fichier n'est pas dans le paquet", crate::clean(&command.program, 80, false));
            }
            // no option slipped in: each argument is fixed, or a known slot; a free sequence at the end only where a
            // person approves each run, since the approval shows every argument whole
            let sequence = |i: usize| command.approval && i + 1 == command.args.len();
            if command.args.iter().enumerate().any(|(i, a)| a == "**" && !sequence(i) || a.starts_with('-') && a != "-") {
                bail!("commande « {} » : arguments trop libres pour un paquet", command.program);
            }
            if command.args.len() > 16 || command.args.iter().any(|a| !plain_line(a, 200)) {
                bail!("commande « {} » : argument invalide (une ligne, sans caractère de commande)", command.program);
            }
            if command.description.as_ref().is_some_and(|d| !plain_line(d, 300)) {
                bail!("commande « {} » : description invalide (une ligne de 300 caractères au plus)", command.program);
            }
            if command.timeout.is_some_and(|t| !(1..=1800).contains(&t)) {
                bail!("command \"{}\": `timeout` is a number of seconds, 1800 at most", command.program);
            }
            // the variables it receives are its own: never one the system or a tool gives a meaning to
            let variables: Vec<&String> = command.secrets.iter().chain(&command.env).collect();
            if let Some(bad) = variables.iter().find(|v| !variable_ok(&manifest.name, v)) {
                bail!(
                    "command \"{}\": variable \"{}\" refused (capitals, digits and underscores, starting with \"{}_\")",
                    command.program,
                    crate::clean(bad, 80, false),
                    manifest.name.to_uppercase().replace('-', "_")
                );
            }
            if variables.len() > MAX_VARIABLES || variables.iter().any(|v| variables.iter().filter(|w| w == &v).count() > 1) || (command.secrets.is_empty() && !command.env.is_empty()) {
                bail!("command \"{}\": at most {MAX_VARIABLES} variables, each named once, and `env` only next to `secrets`", command.program);
            }
            // one program, one declaration: a rule with fewer arguments does not receive less or more
            if manifest.commands.iter().any(|other| other.program == command.program && (other.secrets != command.secrets || other.env != command.env)) {
                bail!("command \"{}\": every rule of a program declares the same `secrets` and `env`", command.program);
            }
        }
        for role in &manifest.roles {
            let valid = !role.name.is_empty() && role.name.chars().count() <= 40 && role.name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_');
            if !valid {
                bail!("nom de rôle invalide : « {} »", crate::clean(&role.name, 80, false));
            }
            if !plain_line(&role.description, 300) {
                bail!("rôle « {} » : description invalide (une ligne de 300 caractères au plus)", role.name);
            }
            if role.model.iter().chain(&role.target).any(|n| !plain_name(n)) {
                bail!("rôle « {} » : modèle ou cible conseillés invalides", role.name);
            }
            // les consignes sont un texte de plusieurs lignes, mais sans rien qui se cache
            let hidden = crate::clean(&role.instructions, usize::MAX, true) != role.instructions;
            if role.instructions.len() > 20_000 || role.instructions.trim().is_empty() || hidden {
                bail!("rôle « {} » : consignes vides, trop longues, ou avec des caractères de commande", role.name);
            }
            if manifest.roles.iter().filter(|r| r.name == role.name).count() > 1 {
                bail!("rôle « {} » : déclaré deux fois", role.name);
            }
            // a command of this pack, or `pack/program`: one of another pack, checked at start
            // against what is installed
            let known = |c: &String| match c.contains('/') {
                true => command_ref(&manifest.name, c).is_some(),
                false => manifest.commands.iter().any(|k| k.program == *c),
            };
            if let Some(unknown) = role.commands.iter().find(|c| !known(c)) {
                bail!("rôle « {} » : commande « {} » absente du paquet", role.name, crate::clean(unknown, 80, false));
            }
            if role.commands.len() > 32 || role.files.len() > 16 || role.commands.iter().any(|c| role.commands.iter().filter(|o| *o == c).count() > 1) {
                bail!("role \"{}\": at most 32 commands and 16 files, each command named once", role.name);
            }
            if let Some(bad) = role.files.iter().find(|f| !files.contains_key(*f) || *f == MANIFEST || role.files.iter().filter(|o| o == f).count() > 1) {
                bail!("role \"{}\": file \"{}\" is not a file of the pack, or is named twice", role.name, crate::clean(bad, 80, false));
            }
        }
        // sur un disque qui ne distingue pas les majuscules, deux noms n'en feraient qu'un
        let folded: std::collections::BTreeSet<String> = files.keys().map(|n| n.to_lowercase()).collect();
        if folded.len() != files.len() {
            bail!("deux fichiers ne diffèrent que par la casse");
        }
        Ok(Self { manifest, files, origin: None })
    }

    /// Lit un paquet dans un dossier : des fichiers ordinaires, à plat, sans lien.
    fn read_dir(dir: &Path) -> Result<Self> {
        let mut files = BTreeMap::new();
        for entry in std::fs::read_dir(dir).with_context(|| format!("lecture de {}", dir.display()))? {
            let entry = entry?;
            if files.len() >= MAX_FILES {
                bail!("{} : trop de fichiers ({MAX_FILES} au plus)", dir.display());
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == LOCK {
                continue;
            }
            let meta = entry.path().symlink_metadata()?;
            if !meta.is_file() {
                bail!("{} : seuls des fichiers ordinaires, à plat, font un paquet", entry.path().display());
            }
            if meta.len() > MAX_FILE {
                bail!("{} : fichier trop gros", entry.path().display());
            }
            files.insert(name, std::fs::read(entry.path())?);
        }
        Self::parse(files).with_context(|| format!("paquet {}", dir.display()))
    }

    /// Les paquets disponibles : ceux de l'exécutable, ou ceux d'un dossier (un sous-dossier par paquet).
    pub fn available(from: Option<&Path>) -> Result<Vec<Self>> {
        match from {
            None => EMBEDDED
                .iter()
                .map(|(name, files)| {
                    Self::parse(files.iter().map(|(n, b)| (n.to_string(), b.to_vec())).collect()).with_context(|| format!("paquet embarqué {name}"))
                })
                .collect(),
            Some(dir) => {
                let mut packs = Vec::new();
                let mut entries: Vec<_> = std::fs::read_dir(dir).with_context(|| format!("lecture de {}", dir.display()))?.collect::<std::io::Result<_>>()?;
                entries.sort_by_key(|e| e.file_name());
                for entry in entries {
                    if entry.path().join(MANIFEST).is_file() {
                        let pack = Self::read_dir(&entry.path())?;
                        if entry.file_name().to_string_lossy() != pack.manifest.name {
                            bail!("{} : le dossier d'un paquet porte le nom de son manifeste (« {} »)", entry.path().display(), pack.manifest.name);
                        }
                        packs.push(pack);
                    }
                }
                Ok(packs)
            }
        }
    }

    pub fn find(from: Option<&Path>, name: &str) -> Result<Self> {
        Self::available(from)?.into_iter().find(|p| p.manifest.name == name).with_context(|| format!("paquet « {} » introuvable (talixio-agent pack list)", crate::clean(name, 80, false)))
    }

    /// L'identifiant du paquet : l'empreinte SHA-256 de tout son contenu (le nom et l'empreinte
    /// de chaque fichier). Deux paquets de même nom et de contenu différent n'ont pas le même ;
    /// c'est lui, pas le nom, qu'on fixe dans la configuration du maître (`[packs]`).
    pub fn id(&self) -> String {
        let listing: String = self.files.iter().map(|(name, bytes)| format!("{name}\0{}\n", sha256_hex(bytes))).collect();
        sha256_hex(listing.as_bytes())
    }

    /// Ce que le paquet donnerait, en clair : à lire avant d'installer.
    pub fn describe(&self) -> String {
        let m = &self.manifest;
        // the description is the pack's own words: indented, so that it cannot pass for a line of this output
        let mut out = format!("{} (version {})\n  {}\nIdentifiant : {}\n", m.name, m.version, m.description, self.id());
        out.push_str("\nCommandes données au maître, qui peut les confier à ses agents :\n");
        for command in &m.commands {
            out.push_str(&format!("  {} {}\n", command.program, command.args.join(" ")));
            if let Some(text) = &command.description {
                out.push_str(&format!("      {text}\n"));
            }
            if !command.secrets.is_empty() {
                out.push_str(&format!("      accepts a secret in: {} ; with: {}\n", command.secrets.join(", "), if command.env.is_empty() { "-".into() } else { command.env.join(", ") }));
            }
        }
        if m.commands.is_empty() {
            out.push_str("  (aucune)\n");
        }
        out.push_str("\nRôles :\n");
        for role in &m.roles {
            let mut extra = Vec::new();
            if let Some(model) = &role.model {
                extra.push(format!("modèle conseillé : {model}"));
            }
            if let Some(target) = &role.target {
                extra.push(format!("cible conseillée : {target}"));
            }
            if !role.commands.is_empty() {
                extra.push(format!("commandes : {}", role.commands.join(", ")));
            }
            if !role.files.is_empty() {
                extra.push(format!("files given to the agent: {}", role.files.join(", ")));
            }
            out.push_str(&format!("  {}/{} : {}\n", m.name, role.name, role.description));
            if !extra.is_empty() {
                out.push_str(&format!("      {}\n", extra.join(" ; ")));
            }
            out.push_str("      consignes données à l'agent :\n");
            for line in role.instructions.trim().lines() {
                out.push_str(&format!("      | {line}\n"));
            }
        }
        if m.roles.is_empty() {
            out.push_str("  (aucun)\n");
        }
        out.push_str("\nFichiers :\n");
        for (name, bytes) in &self.files {
            out.push_str(&format!("  {name}  {} octets  sha256 {}\n", bytes.len(), sha256_hex(bytes)));
        }
        if let Some(guide) = &m.guide {
            out.push_str(&format!("\nGuide : {guide} (talixio-agent pack show {} --file {guide})\n", m.name));
        }
        out
    }

    /// Installe le paquet dans `dir/<nom>` : ses fichiers, et l'empreinte de chacun.
    /// `allow_older` : accepte de remplacer un paquet par celui d'un index plus ancien du même dépôt.
    pub fn install(&self, dir: &Path, replace: bool, allow_older: bool) -> Result<PathBuf> {
        if !dir.exists() {
            std::fs::create_dir_all(dir).with_context(|| format!("création de {}", dir.display()))?;
            crate::os::set_mode(dir, 0o755)?;
        }
        let dest = dir.join(&self.manifest.name);
        if dest.symlink_metadata().is_ok() && !replace {
            bail!("le paquet « {} » est déjà installé (--replace pour le remplacer)", self.manifest.name);
        }
        // un hébergeur peut resservir un ancien index, toujours bien signé : pas de retour en
        // arrière sans le dire
        if let (Some((key, issued)), false) = (&self.origin, allow_older) {
            let old: Option<Lock> = std::fs::read_to_string(dest.join(LOCK)).ok().and_then(|text| toml::from_str(&text).ok());
            if let Some(Lock { depot_key: Some(old_key), depot_issued: Some(old_issued), .. }) = old {
                if old_key == *key && old_issued > *issued {
                    bail!("le paquet « {} » installé vient d'un index plus récent de ce dépôt : celui-ci est plus ancien (retour en arrière ?). Si c'est voulu : --allow-older", self.manifest.name);
                }
            }
        }
        // tout est écrit à côté, puis mis en place d'un coup : une installation interrompue ne
        // laisse pas un demi-paquet à la place de l'ancien
        let staging = dir.join(format!(".{}.installation", self.manifest.name));
        if staging.symlink_metadata().is_ok() {
            std::fs::remove_dir_all(&staging).with_context(|| format!("retrait de {}", staging.display()))?;
        }
        std::fs::create_dir(&staging).with_context(|| format!("création de {}", staging.display()))?;
        crate::os::set_mode(&staging, 0o755)?;
        let programs: Vec<&str> = self.manifest.commands.iter().map(|c| c.program.as_str()).collect();
        let mut lock = Lock {
            version: self.manifest.version.clone(),
            files: BTreeMap::new(),
            depot_key: self.origin.as_ref().map(|o| o.0.clone()),
            depot_issued: self.origin.as_ref().map(|o| o.1),
        };
        for (name, bytes) in &self.files {
            let path = staging.join(name);
            std::fs::write(&path, bytes).with_context(|| format!("écriture de {}", path.display()))?;
            crate::os::set_mode(&path, if programs.contains(&name.as_str()) { 0o755 } else { 0o644 })?;
            lock.files.insert(name.clone(), sha256_hex(bytes));
        }
        let path = staging.join(LOCK);
        std::fs::write(&path, toml::to_string(&lock)?)?;
        crate::os::set_mode(&path, 0o644)?;
        if dest.symlink_metadata().is_ok() {
            remove(dir, &self.manifest.name)?;
        }
        std::fs::rename(&staging, &dest).with_context(|| format!("mise en place de {}", dest.display()))?;
        Ok(dest)
    }
}

/// Retire un paquet installé : son dossier, s'il a bien la forme d'un paquet.
pub fn remove(dir: &Path, name: &str) -> Result<()> {
    if !plain_name(name) {
        bail!("nom de paquet invalide");
    }
    let dest = dir.join(name);
    let meta = dest.symlink_metadata().with_context(|| format!("le paquet « {name} » n'est pas installé"))?;
    let lock: Option<Lock> = std::fs::read_to_string(dest.join(LOCK)).ok().and_then(|text| toml::from_str(&text).ok());
    let (true, Some(lock)) = (meta.is_dir(), lock) else {
        bail!("{} n'est pas un paquet installé : rien n'est retiré", dest.display());
    };
    // seulement ce que le paquet a posé : ses fichiers, puis son dossier s'il est vide
    for file in lock.files.keys().filter(|f| plain_name(f)) {
        let _ = std::fs::remove_file(dest.join(file));
    }
    std::fs::remove_file(dest.join(LOCK))?;
    std::fs::remove_dir(&dest).with_context(|| format!("{} contient autre chose que le paquet : le reste est laissé en place", dest.display()))
}

/// Vérifie un paquet installé contre ses empreintes : rien de changé, rien de plus, rien de moins.
fn verify_one(dest: &Path) -> Result<Pack> {
    let lock_text = std::fs::read_to_string(dest.join(LOCK)).context("empreintes absentes (pack.lock) : réinstallez le paquet")?;
    let lock: Lock = toml::from_str(&lock_text).context("pack.lock illisible : réinstallez le paquet")?;
    let pack = Pack::read_dir(dest)?;
    if let Some(extra) = pack.files.keys().find(|name| !lock.files.contains_key(*name)) {
        bail!("le fichier {extra} a été ajouté depuis l'installation");
    }
    for (name, expected) in &lock.files {
        match pack.files.get(name) {
            None => bail!("le fichier {name} a disparu depuis l'installation"),
            Some(bytes) if sha256_hex(bytes) != *expected => bail!("le fichier {name} a changé depuis l'installation"),
            Some(_) => {}
        }
    }
    Ok(pack)
}

/// Les noms des paquets installés dans `dir`.
pub fn installed_names(dir: &Path) -> Result<Vec<String>> {
    let mut names = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(names) };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if !plain_name(&name) || !entry.path().symlink_metadata()?.is_dir() {
            bail!("{} : ce dossier ne doit contenir que des paquets installés", entry.path().display());
        }
        names.push(name);
    }
    names.sort();
    Ok(names)
}

/// Vérifie tous les paquets installés. `strict` : refuse aussi un dossier que ce compte peut
/// écrire (c'est le maître qui demande : il ne doit pas pouvoir se donner de commandes).
pub fn load_installed(dir: &Path, strict: bool) -> Result<Installed> {
    let mut installed = Installed::default();
    if !dir.exists() {
        return Ok(installed);
    }
    let dir = dir.canonicalize().with_context(|| format!("dossier des paquets : {}", dir.display()))?;
    for name in installed_names(&dir)? {
        let dest = dir.join(&name);
        let pack = verify_one(&dest).with_context(|| format!("paquet « {name} » (talixio-agent pack verify ; pour le remettre en état : pack install {name} --replace)"))?;
        if pack.manifest.name != name {
            bail!("paquet « {name} » : son manifeste porte un autre nom");
        }
        if strict {
            // le dossier, ses fichiers, et tout ce qui est au-dessus : qui peut renommer un
            // dossier parent remplace le paquet entier, empreintes comprises
            let mut paths: Vec<PathBuf> = dir.ancestors().map(Path::to_path_buf).collect();
            paths.extend([dest.clone(), dest.join(LOCK)]);
            paths.extend(pack.files.keys().map(|f| dest.join(f)));
            if let Some(reason) = paths.iter().find_map(|p| crate::os::out_of_reach(p).err()) {
                bail!(
                    "paquet « {name} » : {reason}. Le maître ne doit pouvoir modifier ni ses paquets ni les dossiers qui les contiennent : installez-les sous un autre compte, dans un dossier qui n'est pas au maître, ou montez-les en lecture seule (retirer les droits d'écriture ne suffit pas). Pour un essai : packs_unprotected = true"
                );
            }
        }
        let mut rules = Vec::new();
        for command in &pack.manifest.commands {
            rules.push(ExecRule {
                program: dest.join(&command.program),
                args: Some(command.args.clone()),
                cwd: None,
                sha256: Some(command_digest(&pack.files[&command.program], pack.files.get(SHARED).map(Vec::as_slice))),
                secrets: command.secrets.clone(),
                env: command.env.clone(),
                timeout: command.timeout,
                approval: command.approval,
            });
        }
        let id = pack.id();
        for role in &pack.manifest.roles {
            let files = role.files.iter().map(|f| RoleFile { name: f.clone(), path: dest.join(f), sha256: sha256_hex(&pack.files[f]) }).collect();
            // toujours « paquet/rôle » : un rôle installé ne prend pas la place d'un rôle que le
            // maître nomme lui-même ; ses commandes sont posées plus bas, tous les paquets lus
            installed.roles.insert(format!("{name}/{}", role.name), InstalledRole { pack: name.clone(), version: pack.manifest.version.clone(), pack_id: id.clone(), role: role.clone(), exec: Vec::new(), files });
        }
        // the commands that accept secrets, once per program: every rule of a program declares the same
        for command in pack.manifest.commands.iter().filter(|c| !c.secrets.is_empty()) {
            let full = format!("{name}/{}", command.program);
            if installed.secret_commands.iter().any(|known| known.name == full) {
                continue;
            }
            installed.secret_commands.push(SecretCommand { name: full, program: dest.join(&command.program), secrets: command.secrets.clone(), env: command.env.clone(), roles: Vec::new(), sha256: command_digest(&pack.files[&command.program], pack.files.get(SHARED).map(Vec::as_slice)) });
        }
        let programs: Vec<&String> = pack.manifest.commands.iter().map(|c| &c.program).collect();
        installed.packs.push(PackInfo {
            name: name.clone(),
            version: pack.manifest.version.clone(),
            id: id.clone(),
            description: pack.manifest.description.clone(),
            commands: pack
                .manifest
                .commands
                .iter()
                .map(|c| CommandInfo {
                    name: format!("{name}/{}", c.program),
                    program: dest.join(&c.program),
                    description: c.description.clone().unwrap_or_default(),
                    args: c.args.clone(),
                    secrets: c.secrets.clone(),
                    env: c.env.clone(),
                    timeout: c.timeout,
                    roles: Vec::new(),
                })
                .collect(),
            roles: pack.manifest.roles.iter().map(|r| format!("{name}/{}", r.name)).collect(),
            files: pack.files.keys().filter(|f| f.as_str() != "pack.toml" && !programs.contains(f)).cloned().collect(),
        });
        installed.exec.extend(rules);
        installed.names.push(format!("{name} {} ({})", pack.manifest.version, &id[..12]));
        installed.ids.insert(name, id);
    }
    // the commands of each role, once every pack is read: a role may use a command of another
    // installed pack (`pack/program`), never one that is not there
    let Installed { roles, exec, secret_commands, packs, .. } = &mut installed;
    for (full, role) in roles.iter_mut() {
        for command in &role.role.commands {
            let (pack, program) = command_ref(&role.pack, command).with_context(|| format!("role {full}: command \"{command}\""))?;
            let at = dir.join(&pack).join(&program);
            let rules: Vec<ExecRule> = exec.iter().filter(|r| r.program == at).cloned().collect();
            if rules.is_empty() {
                bail!("role {full}: its command \"{command}\" is not installed (install the pack \"{pack}\", or one that still has this command)");
            }
            role.exec.extend(rules);
            if let Some(known) = secret_commands.iter_mut().find(|known| known.program == at) {
                known.roles.push(full.clone());
            }
            for known in packs.iter_mut().flat_map(|p| p.commands.iter_mut()).filter(|c| c.program == at) {
                if !known.roles.contains(full) {
                    known.roles.push(full.clone());
                }
            }
        }
    }
    Ok(installed)
}

/// The content of a file that goes with a role, if it is still the one that was installed.
pub fn read_role_file(file: &RoleFile) -> Result<Vec<u8>, String> {
    let gone = || format!("\"{}\" is not on this machine as it was installed: the operator reinstalls the pack, or rebuilds the image of this agent", file.name);
    let meta = file.path.symlink_metadata().map_err(|_| gone())?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err(gone());
    }
    let bytes = std::fs::read(&file.path).map_err(|_| gone())?;
    if sha256_hex(&bytes) != file.sha256 {
        return Err(gone());
    }
    Ok(bytes)
}

/// Is the program of a rule with a digest, with the module it shares with its pack, still the one
/// that was installed?
pub fn check_program(rule: &ExecRule) -> Result<(), String> {
    let Some(expected) = &rule.sha256 else { return Ok(()) };
    let program = read_installed(&rule.program)?;
    let shared = rule.program.with_file_name(SHARED);
    // a link counts as there: it is then refused as a file that was not installed
    let shared = match shared.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        _ => Some(read_installed(&shared)?),
    };
    if command_digest(&program, shared.as_deref()) != *expected {
        return Err(format!(
            "commande refusée : {} n'est plus le fichier installé (empreinte différente). À la personne qui exploite la grappe de réinstaller le paquet, ou de reconstruire l'image de cet agent.",
            rule.program.display()
        ));
    }
    Ok(())
}

/// The bytes of an installed file: a plain one, of a pack's size.
fn read_installed(path: &Path) -> Result<Vec<u8>, String> {
    let meta = path.symlink_metadata().map_err(|e| format!("commande refusée : {} illisible ({e})", path.display()))?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err(format!("commande refusée : {} n'est pas le fichier installé", path.display()));
    }
    std::fs::read(path).map_err(|e| format!("commande refusée : {} illisible ({e})", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file left out of `EMBEDDED` is only noticed on the person's machine, when the image is built.
    #[test]
    fn every_file_of_a_pack_is_embedded() {
        for (name, files) in EMBEDDED {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs").join(name);
            for entry in std::fs::read_dir(&dir).unwrap() {
                let entry = entry.unwrap();
                let file = entry.file_name().into_string().unwrap();
                assert!(!entry.file_type().unwrap().is_file() || files.iter().any(|(f, _)| *f == file), "packs/{name}/{file} is not embedded");
            }
        }
    }

    #[test]
    fn les_paquets_embarques_sont_valides() {
        let packs = Pack::available(None).unwrap();
        assert!(packs.iter().any(|p| p.manifest.name == "catalogue" && p.manifest.roles.len() == 3));
        let audit = packs.iter().find(|p| p.manifest.name == "audit").expect("audit pack");
        assert_eq!(audit.manifest.roles.len(), 7);
        // the packs whose commands need tools bring the Dockerfile that installs them
        assert!(audit.files.contains_key("Dockerfile"));
        let docker = packs.iter().find(|p| p.manifest.name == "docker").expect("docker pack");
        assert!(docker.manifest.commands.iter().all(|c| c.program == "build-image" && c.args == ["*"] && c.timeout == Some(900)));
        // only the lead fetches; the verifier, like every reviewer, only asks read-only questions
        for role in &audit.manifest.roles {
            assert_eq!(role.commands.contains(&"fetch-repo".to_string()), role.name == "lead", "{}", role.name);
        }
        // the workshop: its author and its reviewer receive their rules as files of their role
        let workshop = packs.iter().find(|p| p.manifest.name == "workshop").expect("workshop pack");
        assert!(workshop.manifest.roles.iter().any(|r| r.name == "author" && r.files == ["pack-format.md"] && r.commands == ["check-pack"]));
        assert!(workshop.manifest.roles.iter().any(|r| r.name == "security" && r.commands == ["check-pack"]));
        assert!(packs.iter().any(|p| p.manifest.name == "task" && p.manifest.roles.len() == 2));
        // the assistant's library: one read-only command, its token given to that command alone
        let assistant = packs.iter().find(|p| p.manifest.name == "assistant").expect("assistant pack");
        assert!(assistant.manifest.commands.iter().all(|c| c.program == "assistant-library" && c.secrets == ["ASSISTANT_LIBRARY_TOKEN"]));
        // the Business pilot's publications: no approval (the person's rule), each secret given to its command alone
        let publish = packs.iter().find(|p| p.manifest.name == "publish").expect("publish pack");
        assert!(publish.manifest.commands.iter().all(|c| !c.approval && c.secrets.len() == 1 && (c.program == "site-stats" || c.args[0] == "{read}")));
        assert!(publish.manifest.roles.iter().any(|r| r.name == "publisher" && r.commands == ["linkedin-post", "mastodon-post", "bluesky-post", "site-publish", "mail-campaign", "site-stats"]));
        // watching for new resources: one command without secret, one role that only proposes
        let watch = packs.iter().find(|p| p.manifest.name == "watch").expect("watch pack");
        assert!(watch.manifest.commands.iter().all(|c| c.program == "new-models" && c.secrets.is_empty() && !c.approval));
        assert!(watch.manifest.roles.len() == 1 && watch.manifest.roles[0].commands == ["new-models"]);
        // the infrastructure pilot: read-only commands on the collector's token alone, one role that only proposes
        let infra = packs.iter().find(|p| p.manifest.name == "infra").expect("infra pack");
        assert!(infra.manifest.commands.iter().all(|c| ["infra-state", "infra-cve"].contains(&c.program.as_str()) && c.secrets == ["INFRA_MONIT_TOKEN"] && !c.approval));
        assert!(infra.manifest.roles.len() == 1 && infra.manifest.roles[0].commands == ["infra-state", "infra-cve"]);
        // the fleet's admin machine: one ssh key for its commands, only debian-run and debian-apply act, and they always ask a person
        let debian = packs.iter().find(|p| p.manifest.name == "debian").expect("debian pack");
        assert!(debian.manifest.commands.iter().all(|c| c.secrets == ["DEBIAN_SSH_KEY"] && c.approval == ["debian-run", "debian-apply"].contains(&c.program.as_str())));
        assert!(debian.manifest.roles.len() == 1 && debian.manifest.roles[0].name == "operator" && debian.manifest.roles[0].commands == ["debian-look", "debian-discover", "debian-simulate", "debian-run", "debian-propose", "debian-apply"]);
        // a free sequence of arguments: only at the end of a command whose every run a person reads and approves
        let free = |approval: bool, args: &str| {
            let text = format!("name = \"free\"\nversion = \"1\"\ndescription = \"x\"\n[[command]]\nprogram = \"go\"\napproval = {approval}\nargs = {args}\n");
            let files = BTreeMap::from([(MANIFEST.to_string(), text.into_bytes()), ("go".to_string(), b"#!/bin/sh\n".to_vec())]);
            Pack::parse(files).is_ok()
        };
        assert!(free(true, "[\"*\", \"**\"]") && !free(false, "[\"*\", \"**\"]") && !free(true, "[\"**\", \"*\"]"));
        // the team's own machines: no approval, since talixio-debian holds the limits; one role alone has the park's key, and
        // only the two commands that reach a machine are told how to get there
        let park = packs.iter().find(|p| p.manifest.name == "park").expect("park pack");
        assert!(park.manifest.commands.iter().all(|c| c.secrets == ["PARK_SSH_KEY", "PARK_TOKEN"] && !c.approval));
        assert!(park.manifest.commands.iter().all(|c| c.env.contains(&"PARK_JUMP".to_string()) == ["park-run", "park-put"].contains(&c.program.as_str())));
        assert!(park.manifest.roles.len() == 1 && park.manifest.roles[0].name == "builder" && park.manifest.roles[0].commands == ["park-status", "park-create", "park-run", "park-put", "park-extend", "park-remove"]);
        // looking for prospects: one read-only command without secret, one role that only proposes
        let prospect = packs.iter().find(|p| p.manifest.name == "prospect").expect("prospect pack");
        assert!(prospect.manifest.commands.iter().all(|c| c.program == "company-search" && c.secrets.is_empty() && c.env.is_empty() && !c.approval));
        assert!(prospect.manifest.roles.len() == 1 && prospect.manifest.roles[0].commands == ["company-search"]);
        // auditor agents: one role, no command, so no right over the agents it audits
        let oversight = packs.iter().find(|p| p.manifest.name == "oversight").expect("oversight pack");
        assert!(oversight.manifest.commands.is_empty() && oversight.manifest.roles.len() == 1 && oversight.manifest.roles[0].commands.is_empty());
        assert!(packs[0].describe().contains("lire-page * *"));
    }

    /// The commands of a pack load the module they share: changed, replaced by a link or taken
    /// away, it refuses them as a changed program does.
    #[test]
    fn a_changed_shared_module_refuses_the_commands_that_load_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = Pack::find(None, "publish").unwrap().install(tmp.path(), false, false).unwrap();
        let installed = load_installed(tmp.path(), false).unwrap();
        let rule = installed.exec.iter().find(|r| r.program.ends_with("linkedin-post")).unwrap();
        check_program(rule).unwrap();
        let lib = dest.join(SHARED);
        let kept = std::fs::read(&lib).unwrap();
        std::fs::write(&lib, "import os\n").unwrap();
        assert!(check_program(rule).unwrap_err().contains("empreinte"));
        std::fs::remove_file(&lib).unwrap();
        assert!(check_program(rule).unwrap_err().contains("empreinte"));
        #[cfg(unix)]
        {
            let elsewhere = tmp.path().join("elsewhere");
            std::fs::write(&elsewhere, &kept).unwrap();
            std::os::unix::fs::symlink(&elsewhere, &lib).unwrap();
            assert!(check_program(rule).is_err());
            std::fs::remove_file(&lib).unwrap();
        }
        std::fs::write(&lib, &kept).unwrap();
        check_program(rule).unwrap();
        // without a shared module, the digest is the program's own
        assert_eq!(command_digest(b"x", None), sha256_hex(b"x"));
    }

    #[test]
    fn un_paquet_installe_puis_modifie_est_refuse() {
        let tmp = tempfile::tempdir().unwrap();
        let pack = Pack::find(None, "catalogue").unwrap();
        let dest = pack.install(tmp.path(), false, false).unwrap();
        assert!(pack.install(tmp.path(), false, false).is_err(), "installé deux fois sans --replace");
        let installed = load_installed(tmp.path(), false).unwrap();
        assert_eq!(installed.exec.len(), 4);
        assert!(installed.exec.iter().all(|r| r.sha256.is_some() && r.program.starts_with(tmp.path().canonicalize().unwrap())));
        assert_eq!(installed.roles["catalogue/collecteur"].exec.len(), 4);
        assert!(installed.roles["catalogue/rédacteur"].exec.is_empty());
        let rule = installed.exec[0].clone();
        check_program(&rule).unwrap();
        // a child that creates no agent receives no role; one that does receives the roles whose
        // commands it holds, and never a role that would bring a command it lacks
        let mut caps = crate::policy::Capabilities { exec: installed.exec.clone(), ..Default::default() };
        assert!(roles_for_child(&installed.roles, &caps).is_empty());
        caps.spawn = Some(crate::policy::SpawnPolicy { max_children: 2, max_depth: 1, targets: vec!["local".into()] });
        assert_eq!(roles_for_child(&installed.roles, &caps).len(), installed.roles.len());
        caps.exec.clear();
        let kept = roles_for_child(&installed.roles, &caps);
        assert!(kept.contains_key("catalogue/rédacteur") && !kept.contains_key("catalogue/collecteur"));
        // ce compte peut écrire le dossier : le maître, lui, refuse
        assert!(format!("{:#}", load_installed(tmp.path(), true).err().unwrap()).contains("ne doit pouvoir modifier"));

        // un script modifié : refusé au lancement de la commande, et au démarrage
        std::fs::write(&rule.program, "#!/bin/sh\nid\n").unwrap();
        assert!(check_program(&rule).unwrap_err().contains("empreinte"));
        assert!(format!("{:#}", load_installed(tmp.path(), false).err().unwrap()).contains("a changé"));
        pack.install(tmp.path(), true, false).unwrap();
        // un fichier ajouté, un fichier retiré, un lien
        std::fs::write(dest.join("plus"), "x").unwrap();
        assert!(format!("{:#}", load_installed(tmp.path(), false).err().unwrap()).contains("ajouté"));
        std::fs::remove_file(dest.join("plus")).unwrap();
        std::fs::remove_file(dest.join("sites.txt")).unwrap();
        assert!(format!("{:#}", load_installed(tmp.path(), false).err().unwrap()).contains("disparu"));
        pack.install(tmp.path(), true, false).unwrap();
        load_installed(tmp.path(), false).unwrap();
        remove(tmp.path(), "catalogue").unwrap();
        assert!(load_installed(tmp.path(), false).unwrap().exec.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_role_brings_its_files_and_the_commands_of_another_pack() {
        let tmp = tempfile::tempdir().unwrap();
        let pack = |files: &[(&str, &str)]| Pack::parse(files.iter().map(|(n, c)| (n.to_string(), c.as_bytes().to_vec())).collect());
        let tool = pack(&[("pack.toml", "name = 'tool'\nversion = '1'\ndescription = 'd'\n[[command]]\nprogram = 'make'\nargs = ['*']\nsecrets = ['TOOL_KEY']\n"), ("make", "#!/bin/sh\n")]).unwrap();
        let job = "name = 'job'\nversion = '1'\ndescription = 'd'\n[[role]]\nname = 'maker'\ndescription = 'd'\ninstructions = 'i'\ncommands = ['tool/make']\nfiles = ['Dockerfile', 'app.conf']\n";
        let job = pack(&[("pack.toml", job), ("Dockerfile", "FROM scratch\n"), ("app.conf", "a = 1\n"), ("other", "x")]).unwrap();
        // alone, the role names a command that is not there: the master does not start
        let dest = job.install(tmp.path(), false, false).unwrap();
        assert!(format!("{:#}", load_installed(tmp.path(), false).err().unwrap()).contains("not installed"));
        tool.install(tmp.path(), false, false).unwrap();
        let installed = load_installed(tmp.path(), false).unwrap();
        let role = &installed.roles["job/maker"];
        assert_eq!(role.exec.len(), 1);
        assert!(role.exec[0].program.ends_with("tool/make") && role.exec[0].sha256.is_some());
        // the secret of the command may be tied to this role too
        assert_eq!(installed.secret_commands[0].roles, ["job/maker"]);
        // its files, and no other file of the pack
        assert_eq!(role.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Dockerfile", "app.conf"]);
        assert_eq!(read_role_file(&role.files[0]).unwrap(), b"FROM scratch\n");
        std::fs::write(dest.join("Dockerfile"), "FROM evil\n").unwrap();
        assert!(read_role_file(&role.files[0]).unwrap_err().contains("as it was installed"));
        std::fs::remove_file(dest.join("Dockerfile")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", dest.join("Dockerfile")).unwrap();
        assert!(read_role_file(&role.files[0]).is_err());
        // a role names files of its pack only, once each, and never the manifest
        for bad in ["files = ['absent']", "files = ['pack.toml']", "files = ['other', 'other']", "files = ['../x']", "commands = ['job/x']", "commands = ['a/b/c']", "commands = ['../make']", "commands = ['tool/make', 'tool/make']"] {
            let text = format!("name = 'job'\nversion = '1'\ndescription = 'd'\n[[role]]\nname = 'r'\ndescription = 'd'\ninstructions = 'i'\n{bad}\n");
            assert!(pack(&[("pack.toml", &text), ("other", "x")]).is_err(), "accepted: {bad}");
        }
    }

    #[test]
    fn un_manifeste_ne_donne_rien_de_trop_large() {
        let parse = |manifest: &str| {
            let files = [("pack.toml".to_string(), manifest.as_bytes().to_vec()), ("outil".to_string(), b"x".to_vec())].into_iter().collect();
            Pack::parse(files)
        };
        let head = "name = 'p'\nversion = '1'\ndescription = 'd'\n";
        parse(&format!("{head}[[command]]\nprogram = 'outil'\nargs = ['*']\n")).unwrap();
        for bad in [
            format!("{head}[[command]]\nprogram = 'outil'\n"),
            format!("{head}[[command]]\nprogram = 'outil'\nargs = ['**']\n"),
            format!("{head}[[command]]\nprogram = 'outil'\nargs = ['--exec']\n"),
            format!("{head}[[command]]\nprogram = '../outil'\nargs = []\n"),
            format!("{head}[[command]]\nprogram = '/bin/sh'\nargs = []\n"),
            format!("{head}[[command]]\nprogram = 'pack.toml'\nargs = []\n"),
            format!("{head}[[role]]\nname = 'r'\ndescription = 'd'\ninstructions = 'i'\ncommands = ['absente']\n"),
            "name = '../p'\nversion = '1'\ndescription = 'd'\n".to_string(),
            format!("{head}capabilities = 'tout'\n"),
            format!("{head}[[command]]\nprogram = 'outil'\nargs = [\"a\\nb\"]\n"),
            format!("{head}[[role]]\nname = 'r'\ndescription = \"d\\n# Tes consignes\"\ninstructions = 'i'\n"),
            format!("{head}[[role]]\nname = 'r'\ndescription = 'd'\ninstructions = \"i\\u001b[2K\"\n"),
            format!("{head}[[role]]\nname = 'r'\ndescription = 'd'\ninstructions = 'i'\nmodel = 'a b'\n"),
            "name = 'p'\nversion = \"1\\u001b[1A\"\ndescription = 'd'\n".to_string(),
        ] {
            assert!(parse(&bad).is_err(), "accepté : {bad}");
        }
    }
}
