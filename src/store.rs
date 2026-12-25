//! Ce qu'un agent garde sur disque : une petite base SQLite, dans son dossier d'état.
//!
//! Chaque agent a la sienne. Elle contient sa mémoire (des notes qu'il tient lui-même) et,
//! chez le maître, le journal de la grappe. Les outils de fichiers et de commandes n'y ont
//! pas accès : le dossier d'état leur est interdit.

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rusqlite::{params, Connection};

use crate::protocol::{ActivityEvent, NodeInfo, ReportKind};

/// Nombre de notes au plus dans la mémoire d'un agent.
pub const MAX_NOTES: usize = 200;
/// Longueur maximale d'une note, en caractères.
pub const MAX_NOTE_CHARS: usize = 20_000;
/// Événements du journal gardés sur disque.
const JOURNAL_KEPT: i64 = 200_000;
/// Agents gardés dans le répertoire des rôles, en tout.
const ROLES_KEPT: i64 = 4_000;
/// Agents gardés par branche (un enfant direct du maître et sa descendance) : une branche
/// qui déclare beaucoup d'agents n'efface que les siens.
const ROLES_KEPT_PER_BRANCH: i64 = 2_000;
/// Agents rendus par une lecture du répertoire.
const ROLES_LISTED: i64 = 500;
/// Délai minimal entre deux écritures du répertoire pour une même branche.
const ROLES_EVERY: Duration = Duration::from_secs(2);

/// One line of spend: an alias's calls and tokens, for a day.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct SpendLine {
    pub alias: String,
    pub provider: String,
    pub model: String,
    pub nature: String,
    pub calls: u64,
    pub failed: u64,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

/// One role, one version, summed from the role ledger.
#[derive(Clone, Debug, Default, serde::Serialize, PartialEq)]
pub struct LedgerLine {
    pub role: String,
    pub version: String,
    pub agents: i64,
    pub missions: i64,
    pub achieved: i64,
    pub impossible: i64,
    pub retries: i64,
    pub errors: i64,
    pub questions: i64,
    pub tokens: i64,
    pub busy_ms: i64,
}

pub struct Store {
    db: Mutex<Connection>,
    /// Par branche : dernière écriture du répertoire des rôles, et empreinte de ce qui fut écrit.
    roles_state: Mutex<HashMap<String, (Instant, u64)>>,
}

fn err(e: rusqlite::Error) -> String {
    format!("base locale : {e}")
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, String> {
        let db = Connection::open(path).map_err(|e| format!("{} : {e}", path.display()))?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS memory (
                 key TEXT PRIMARY KEY, content TEXT NOT NULL, updated_ms INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS vectors (
                 key TEXT NOT NULL, model TEXT NOT NULL, hash TEXT NOT NULL, vector BLOB NOT NULL,
                 PRIMARY KEY (key, model)
             );
             CREATE TABLE IF NOT EXISTS permanent (
                 agent_id TEXT PRIMARY KEY, name TEXT NOT NULL, request TEXT NOT NULL, created_ms INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS tasks (
                 id TEXT PRIMARY KEY, task TEXT NOT NULL, created_ms INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS journal (
                 id INTEGER PRIMARY KEY, agent_id TEXT NOT NULL, agent_name TEXT NOT NULL,
                 ts_ms INTEGER NOT NULL, kind TEXT NOT NULL, text TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS roles (
                 agent_id TEXT PRIMARY KEY, name TEXT NOT NULL, role TEXT NOT NULL,
                 model TEXT NOT NULL DEFAULT '', parent_id TEXT, depth INTEGER NOT NULL DEFAULT 0,
                 target TEXT NOT NULL DEFAULT '', host TEXT NOT NULL DEFAULT '',
                 capabilities TEXT NOT NULL DEFAULT '{}', status TEXT NOT NULL DEFAULT '',
                 instructions TEXT, objective TEXT, criteria TEXT,
                 first_seen_ms INTEGER NOT NULL, last_seen_ms INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS spend (
                 day INTEGER NOT NULL, alias TEXT NOT NULL, provider TEXT NOT NULL DEFAULT '',
                 model TEXT NOT NULL DEFAULT '', nature TEXT NOT NULL DEFAULT '',
                 calls INTEGER NOT NULL DEFAULT 0, failed INTEGER NOT NULL DEFAULT 0,
                 input INTEGER NOT NULL DEFAULT 0, output INTEGER NOT NULL DEFAULT 0,
                 cache_read INTEGER NOT NULL DEFAULT 0, cache_write INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (day, alias)
             );
             CREATE TABLE IF NOT EXISTS approvals (
                 id TEXT PRIMARY KEY, request TEXT NOT NULL, created_ms INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS missions (
                 id TEXT PRIMARY KEY, mission TEXT NOT NULL, created_ms INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS delivered (
                 id TEXT PRIMARY KEY, mission TEXT NOT NULL, file TEXT NOT NULL, created_ms INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS improvements (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, agent_id TEXT NOT NULL, agent_name TEXT NOT NULL,
                 target TEXT NOT NULL, proposal TEXT NOT NULL, evidence TEXT NOT NULL, created_ms INTEGER NOT NULL,
                 state TEXT NOT NULL DEFAULT 'proposed', decided_ms INTEGER, note TEXT NOT NULL DEFAULT ''
             );
             CREATE TABLE IF NOT EXISTS team_proposals (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, agent_id TEXT NOT NULL, agent_name TEXT NOT NULL,
                 body TEXT NOT NULL, problems TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL,
                 state TEXT NOT NULL DEFAULT 'proposed', review_by TEXT NOT NULL DEFAULT '',
                 review_verdict TEXT NOT NULL DEFAULT '', review_note TEXT NOT NULL DEFAULT '', reviewed_ms INTEGER,
                 decided_ms INTEGER, note TEXT NOT NULL DEFAULT ''
             );
             CREATE TABLE IF NOT EXISTS team_roles (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, version INTEGER NOT NULL,
                 body TEXT NOT NULL, proposal_id INTEGER NOT NULL, created_ms INTEGER NOT NULL,
                 retired INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS team_trials (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, body TEXT NOT NULL, proposal_id INTEGER NOT NULL,
                 created_ms INTEGER NOT NULL, state TEXT NOT NULL DEFAULT 'running', decided_ms INTEGER, note TEXT NOT NULL DEFAULT ''
             );
             CREATE TABLE IF NOT EXISTS team_drills (
                 proposal_id INTEGER PRIMARY KEY, defect TEXT NOT NULL, detail TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL,
                 verdict TEXT NOT NULL DEFAULT '', named INTEGER NOT NULL DEFAULT 0, version TEXT NOT NULL DEFAULT '', reviewed_ms INTEGER
             );
             CREATE TABLE IF NOT EXISTS audit_drills (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, planted TEXT NOT NULL DEFAULT '', decoys TEXT NOT NULL,
                 created_ms INTEGER NOT NULL, auditor TEXT NOT NULL DEFAULT '', caught INTEGER NOT NULL DEFAULT 0,
                 false_alarm INTEGER NOT NULL DEFAULT 0, version TEXT NOT NULL DEFAULT '', scored_ms INTEGER
             );
             CREATE TABLE IF NOT EXISTS role_ledger (
                 agent_id TEXT PRIMARY KEY, role TEXT NOT NULL DEFAULT '', version TEXT NOT NULL DEFAULT '',
                 first_ms INTEGER NOT NULL, last_ms INTEGER NOT NULL, tokens INTEGER NOT NULL DEFAULT 0,
                 missions INTEGER NOT NULL DEFAULT 0, achieved INTEGER NOT NULL DEFAULT 0, impossible INTEGER NOT NULL DEFAULT 0,
                 retries INTEGER NOT NULL DEFAULT 0, errors INTEGER NOT NULL DEFAULT 0, questions INTEGER NOT NULL DEFAULT 0,
                 last_close TEXT NOT NULL DEFAULT '', model TEXT NOT NULL DEFAULT ''
             );",
        )
        .map_err(err)?;
        // bases créées avant la colonne : l'erreur « colonne déjà là » est attendue ensuite
        let _ = db.execute("ALTER TABLE roles ADD COLUMN owner TEXT NOT NULL DEFAULT ''", []);
        let _ = db.execute("ALTER TABLE roles ADD COLUMN unverified INTEGER NOT NULL DEFAULT 0", []);
        db.execute_batch(
            "CREATE INDEX IF NOT EXISTS roles_seen ON roles (last_seen_ms);
             CREATE INDEX IF NOT EXISTS roles_owner ON roles (owner, last_seen_ms);",
        )
        .map_err(err)?;
        let _ = crate::os::make_private(path);
        Ok(Self { db: Mutex::new(db), roles_state: Mutex::new(HashMap::new()) })
    }

    /// Écrit une note, ou l'efface si le contenu est vide.
    pub fn remember(&self, key: &str, content: &str) -> Result<(), String> {
        let key = key.trim();
        if key.is_empty() || key.chars().count() > 100 {
            return Err("clé de note invalide : 1 à 100 caractères".into());
        }
        if content.chars().count() > MAX_NOTE_CHARS {
            return Err(format!("note trop longue ({MAX_NOTE_CHARS} caractères au plus)"));
        }
        let db = self.db.lock().unwrap();
        if content.trim().is_empty() {
            db.execute("DELETE FROM memory WHERE key = ?1", params![key]).map_err(err)?;
            return Ok(());
        }
        let known: i64 = db.query_row("SELECT COUNT(*) FROM memory WHERE key = ?1", params![key], |r| r.get(0)).map_err(err)?;
        let total: i64 = db.query_row("SELECT COUNT(*) FROM memory", [], |r| r.get(0)).map_err(err)?;
        if known == 0 && total as usize >= MAX_NOTES {
            return Err(format!("mémoire pleine ({MAX_NOTES} notes) : efface une note d'abord"));
        }
        db.execute(
            "INSERT INTO memory (key, content, updated_ms) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET content = ?2, updated_ms = ?3",
            params![key, content, crate::now_ms() as i64],
        )
        .map_err(err)?;
        Ok(())
    }

    /// Toutes les notes, par clé.
    pub fn notes(&self) -> Result<Vec<(String, String)>, String> {
        let db = self.db.lock().unwrap();
        let mut query = db.prepare("SELECT key, content FROM memory ORDER BY key").map_err(err)?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)?;
        rows.collect::<Result<_, _>>().map_err(err)
    }

    /// Les vecteurs gardés pour la recherche en mémoire avec ce modèle : par clé de note,
    /// l'empreinte du texte qui a été plongé, et son vecteur. Ceux des notes effacées sont retirés.
    pub fn vectors(&self, model: &str) -> Result<HashMap<String, (String, Vec<f32>)>, String> {
        let db = self.db.lock().unwrap();
        db.execute("DELETE FROM vectors WHERE key NOT IN (SELECT key FROM memory)", []).map_err(err)?;
        let mut query = db.prepare("SELECT key, hash, vector FROM vectors WHERE model = ?1").map_err(err)?;
        let rows = query
            .query_map([model], |r| {
                let bytes: Vec<u8> = r.get(2)?;
                let vector = bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
                Ok((r.get::<_, String>(0)?, (r.get::<_, String>(1)?, vector)))
            })
            .map_err(err)?;
        rows.collect::<Result<_, _>>().map_err(err)
    }

    pub fn keep_vector(&self, key: &str, model: &str, hash: &str, vector: &[f32]) -> Result<(), String> {
        let bytes: Vec<u8> = vector.iter().flat_map(|x| x.to_le_bytes()).collect();
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO vectors (key, model, hash, vector) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key, model) DO UPDATE SET hash = ?3, vector = ?4",
            params![key, model, hash, bytes],
        )
        .map_err(err)?;
        Ok(())
    }

    /// Est-il temps de réécrire le répertoire des rôles pour cette branche ?
    pub fn roles_due(&self, owner: &str) -> bool {
        let mut state = self.roles_state.lock().unwrap();
        if state.len() > 4096 {
            state.clear();
        }
        match state.get_mut(owner) {
            Some((last, _)) if last.elapsed() < ROLES_EVERY => false,
            Some((last, _)) => {
                *last = Instant::now();
                true
            }
            None => {
                state.insert(owner.to_string(), (Instant::now(), 0));
                true
            }
        }
    }

    /// Répertoire des rôles : note les agents d'une branche (l'enfant direct `branch` et sa
    /// descendance), ou met à jour ce qu'on sait d'eux. Ce qu'on leur a demandé (`role_brief`)
    /// n'est pas touché. Rien n'est écrit si rien n'a changé ; une branche ne réécrit jamais la
    /// fiche d'un agent d'une autre branche, et la purge ne lui prend que ses propres fiches.
    pub fn roles_seen(&self, branch: &NodeInfo) {
        let mut rows = Vec::new();
        let mut all = vec![branch];
        while let Some(info) = all.pop() {
            let status = serde_json::to_value(info.status).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            let caps = serde_json::to_string(&info.capabilities).unwrap_or_else(|_| "{}".into());
            rows.push((&info.id, &info.name, &info.role, &info.model, &info.parent_id, info.depth, &info.target, &info.host, caps, status, info.unverified));
            all.extend(info.children.iter());
        }
        // the role ledger's tokens move without the rest of the directory
        {
            let db = self.db.lock().unwrap();
            for info in rows_tokens(branch) {
                let _ = db.execute("UPDATE role_ledger SET tokens = MAX(tokens, ?2) WHERE agent_id = ?1", params![info.0, info.1 as i64]);
            }
        }
        let print = {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            rows.hash(&mut hasher);
            hasher.finish()
        };
        {
            let mut state = self.roles_state.lock().unwrap();
            let entry = state.entry(branch.id.clone()).or_insert((Instant::now(), 0));
            if entry.1 == print {
                return;
            }
            entry.1 = print;
        }
        let mut db = self.db.lock().unwrap();
        let Ok(tx) = db.transaction() else { return };
        let now = crate::now_ms() as i64;
        for (id, name, role, model, parent_id, depth, target, host, caps, status, unverified) in &rows {
            let _ = tx.execute(
                "INSERT INTO roles (agent_id, name, role, model, parent_id, depth, target, host, capabilities, status, owner, first_seen_ms, last_seen_ms, unverified)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12, ?13)
                 ON CONFLICT(agent_id) DO UPDATE SET name = ?2, role = ?3, model = ?4, parent_id = ?5, depth = ?6,
                     target = ?7, host = ?8, capabilities = ?9, status = ?10, owner = ?11, last_seen_ms = ?12, unverified = ?13
                 WHERE roles.owner = ?11 OR roles.owner = ''",
                params![id, name, role, model, parent_id, depth, target, host, caps, status, branch.id, now, unverified],
            );
        }
        // les fiches qui portent des consignes (écrites par le maître lui-même) partent en dernier
        let _ = tx.execute(
            "DELETE FROM roles WHERE owner = ?1 AND agent_id NOT IN (
                 SELECT agent_id FROM roles WHERE owner = ?1
                 ORDER BY (instructions IS NOT NULL) DESC, last_seen_ms DESC LIMIT ?2)",
            params![branch.id, ROLES_KEPT_PER_BRANCH],
        );
        let _ = tx.execute(
            "DELETE FROM roles WHERE agent_id NOT IN (
                 SELECT agent_id FROM roles ORDER BY (instructions IS NOT NULL) DESC, last_seen_ms DESC LIMIT ?1)",
            params![ROLES_KEPT],
        );
        let _ = tx.commit();
    }

    /// Un agent permanent : la demande de création, telle que le maître l'a faite, pour la
    /// refaire à son redémarrage. Elle repassera alors par les mêmes contrôles.
    pub fn permanent_save(&self, agent_id: &str, name: &str, request: &str) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO permanent (agent_id, name, request, created_ms) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(agent_id) DO UPDATE SET name = ?2, request = ?3",
            params![agent_id, name, request, crate::now_ms() as i64],
        )
        .map(|_| ())
        .map_err(err)
    }

    /// L'agent n'est plus permanent. Rend vrai s'il l'était.
    pub fn permanent_delete(&self, agent_id: &str) -> bool {
        self.db.lock().unwrap().execute("DELETE FROM permanent WHERE agent_id = ?1", params![agent_id]).is_ok_and(|n| n > 0)
    }

    /// Les agents permanents, du plus ancien au plus récent : (identifiant, nom, demande).
    pub fn permanent_list(&self) -> Vec<(String, String, String)> {
        let db = self.db.lock().unwrap();
        let Ok(mut query) = db.prepare("SELECT agent_id, name, request FROM permanent ORDER BY created_ms, agent_id LIMIT 64") else { return Vec::new() };
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// Counts one model call in the day's spend of this alias. A failed call counts as a call
    /// (it may have been billed) with no tokens.
    pub fn spend_add(&self, day: u64, line: &SpendLine) {
        let db = self.db.lock().unwrap();
        let _ = db.execute(
            "INSERT INTO spend (day, alias, provider, model, nature, calls, failed, input, output, cache_read, cache_write)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(day, alias) DO UPDATE SET provider = ?3, model = ?4, nature = ?5, calls = calls + ?6, failed = failed + ?7,
                 input = input + ?8, output = output + ?9, cache_read = cache_read + ?10, cache_write = cache_write + ?11",
            params![
                day as i64, line.alias, line.provider, line.model, line.nature, line.calls as i64, line.failed as i64,
                line.input as i64, line.output as i64, line.cache_read as i64, line.cache_write as i64
            ],
        );
        // a year of days is plenty for the assistant to read
        let _ = db.execute("DELETE FROM spend WHERE day < ?1", params![day as i64 - 400]);
    }

    /// The spend per day and alias since `since_day` (days since 1970, UTC), oldest first.
    pub fn spend(&self, since_day: u64) -> Vec<(u64, SpendLine)> {
        let db = self.db.lock().unwrap();
        let Ok(mut query) = db.prepare(
            "SELECT day, alias, provider, model, nature, calls, failed, input, output, cache_read, cache_write
             FROM spend WHERE day >= ?1 ORDER BY day, alias LIMIT 20000",
        ) else {
            return Vec::new();
        };
        let rows = query.query_map(params![since_day as i64], |row| {
            Ok((
                row.get::<_, i64>(0)? as u64,
                SpendLine {
                    alias: row.get(1)?,
                    provider: row.get(2)?,
                    model: row.get(3)?,
                    nature: row.get(4)?,
                    calls: row.get::<_, i64>(5)? as u64,
                    failed: row.get::<_, i64>(6)? as u64,
                    input: row.get::<_, i64>(7)? as u64,
                    output: row.get::<_, i64>(8)? as u64,
                    cache_read: row.get::<_, i64>(9)? as u64,
                    cache_write: row.get::<_, i64>(10)? as u64,
                },
            ))
        });
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// Writes an approval request (asked or answered); keeps the newest `kept`.
    pub fn approval_save(&self, id: &str, request: &str, created_ms: u64, kept: usize) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO approvals (id, request, created_ms) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET request = ?2",
            params![id, request, created_ms as i64],
        )
        .map_err(err)?;
        let _ = db.execute("DELETE FROM approvals WHERE id IN (SELECT id FROM approvals ORDER BY created_ms DESC LIMIT -1 OFFSET ?1)", params![kept as i64]);
        Ok(())
    }

    pub fn approval(&self, id: &str) -> Option<String> {
        let db = self.db.lock().unwrap();
        db.query_row("SELECT request FROM approvals WHERE id = ?1", params![id], |row| row.get::<_, String>(0)).ok()
    }

    /// The approval requests, newest first.
    pub fn approvals(&self, limit: usize) -> Vec<String> {
        let db = self.db.lock().unwrap();
        let Ok(mut query) = db.prepare("SELECT request FROM approvals ORDER BY created_ms DESC, id LIMIT ?1") else { return Vec::new() };
        let rows = query.query_map(params![limit as i64], |row| row.get::<_, String>(0));
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// Writes a mission (created or changed).
    pub fn mission_save(&self, id: &str, mission: &str, created_ms: u64) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO missions (id, mission, created_ms) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET mission = ?2",
            params![id, mission, created_ms as i64],
        )
        .map_err(err)?;
        // the oldest finished ones go first; open ones are never dropped here
        let _ = db.execute(
            "DELETE FROM missions WHERE id IN (SELECT id FROM missions
               WHERE json_extract(mission, '$.state') NOT IN ('running')
               ORDER BY created_ms DESC LIMIT -1 OFFSET 500)",
            [],
        );
        Ok(())
    }

    /// The missions, newest first.
    pub fn missions(&self, limit: usize) -> Vec<String> {
        let db = self.db.lock().unwrap();
        let Ok(mut query) = db.prepare("SELECT mission FROM missions ORDER BY created_ms DESC, id LIMIT ?1") else { return Vec::new() };
        let rows = query.query_map(params![limit as i64], |row| row.get::<_, String>(0));
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// Writes what the master knows of a file an agent delivered (decision 84).
    pub fn delivered_save(&self, id: &str, mission: &str, file: &str, created_ms: u64) -> Result<(), String> {
        let db = self.db.lock().unwrap();
        db.execute("INSERT INTO delivered (id, mission, file, created_ms) VALUES (?1, ?2, ?3, ?4)", params![id, mission, file, created_ms as i64]).map(|_| ()).map_err(err)
    }

    /// The files of a mission, or all of them, newest first.
    pub fn delivered(&self, mission: Option<&str>, limit: usize) -> Vec<String> {
        let db = self.db.lock().unwrap();
        let Ok(mut query) = db.prepare("SELECT file FROM delivered WHERE ?1 IS NULL OR mission = ?1 ORDER BY created_ms DESC, rowid DESC LIMIT ?2") else { return Vec::new() };
        let rows = query.query_map(params![mission, i64::try_from(limit).unwrap_or(i64::MAX)], |row| row.get::<_, String>(0));
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    pub fn delivered_one(&self, id: &str) -> Option<String> {
        self.db.lock().unwrap().query_row("SELECT file FROM delivered WHERE id = ?1", params![id], |row| row.get(0)).ok()
    }

    pub fn delivered_forget(&self, id: &str) {
        let _ = self.db.lock().unwrap().execute("DELETE FROM delivered WHERE id = ?1", params![id]);
    }

    /// The improvement notebook (J7-2): a proposal kept at the master; the 500 latest stay.
    pub fn improvement_add(&self, agent_id: &str, agent_name: &str, target: &str, proposal: &str, evidence: &str) {
        let db = self.db.lock().unwrap();
        let _ = db.execute(
            "INSERT INTO improvements (agent_id, agent_name, target, proposal, evidence, created_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![agent_id, agent_name, target, proposal, evidence, crate::now_ms() as i64],
        );
        let _ = db.execute("DELETE FROM improvements WHERE id <= (SELECT MAX(id) FROM improvements) - 500", []);
    }

    pub fn improvements(&self, limit: usize) -> Vec<serde_json::Value> {
        let db = self.db.lock().unwrap();
        let Ok(mut query) = db.prepare(
            "SELECT id, agent_id, agent_name, target, proposal, evidence, created_ms, state, decided_ms, note FROM improvements ORDER BY id DESC LIMIT ?1",
        ) else {
            return Vec::new();
        };
        let rows = query.query_map(params![limit as i64], |r| {
            Ok(serde_json::json!({
                "id": r.get::<_, i64>(0)?, "agent_id": r.get::<_, String>(1)?, "agent": r.get::<_, String>(2)?,
                "target": r.get::<_, String>(3)?, "proposal": r.get::<_, String>(4)?, "evidence": r.get::<_, String>(5)?,
                "created_ms": r.get::<_, i64>(6)?, "state": r.get::<_, String>(7)?, "decided_ms": r.get::<_, Option<i64>>(8)?,
                "note": r.get::<_, String>(9)?,
            }))
        });
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// A person decides on a proposal still open; `false` if there is none by that number.
    pub fn improvement_decide(&self, id: i64, state: &str, note: &str) -> bool {
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE improvements SET state = ?2, note = ?3, decided_ms = ?4 WHERE id = ?1 AND state = 'proposed'",
            params![id, state, note, crate::now_ms() as i64],
        )
        .map(|n| n == 1)
        .unwrap_or(false)
    }

    /// The team factory (decision 70): a proposal filed at the master; the 200 latest stay.
    pub fn team_proposal_add(&self, agent_id: &str, agent_name: &str, body: &str, problems: &str) -> i64 {
        let db = self.db.lock().unwrap();
        let _ = db.execute(
            "INSERT INTO team_proposals (agent_id, agent_name, body, problems, created_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![agent_id, agent_name, body, problems, crate::now_ms() as i64],
        );
        let id = db.last_insert_rowid();
        let _ = db.execute("DELETE FROM team_proposals WHERE id <= (SELECT MAX(id) FROM team_proposals) - 200", []);
        id
    }

    pub fn team_proposals(&self, limit: usize) -> Vec<serde_json::Value> {
        let db = self.db.lock().unwrap();
        let Ok(mut query) = db.prepare(
            "SELECT id, agent_id, agent_name, body, problems, created_ms, state, review_by, review_verdict, review_note,
                    reviewed_ms, decided_ms, note FROM team_proposals ORDER BY id DESC LIMIT ?1",
        ) else {
            return Vec::new();
        };
        let rows = query.query_map(params![limit as i64], |r| {
            let body: String = r.get(3)?;
            let problems: String = r.get(4)?;
            Ok(serde_json::json!({
                "id": r.get::<_, i64>(0)?, "agent_id": r.get::<_, String>(1)?, "agent": r.get::<_, String>(2)?,
                "proposal": serde_json::from_str::<serde_json::Value>(&body).unwrap_or_default(),
                "problems": problems.lines().filter(|l| !l.is_empty()).collect::<Vec<_>>(),
                "created_ms": r.get::<_, i64>(5)?, "state": r.get::<_, String>(6)?,
                "review": { "by": r.get::<_, String>(7)?, "verdict": r.get::<_, String>(8)?, "note": r.get::<_, String>(9)?, "at_ms": r.get::<_, Option<i64>>(10)? },
                "decided_ms": r.get::<_, Option<i64>>(11)?, "note": r.get::<_, String>(12)?,
            }))
        });
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// One proposal: its author's id, its body, its problems, its state and whether it was reviewed.
    pub fn team_proposal(&self, id: i64) -> Option<(String, String, String, String, String)> {
        let db = self.db.lock().unwrap();
        db.query_row("SELECT agent_id, body, problems, state, review_verdict FROM team_proposals WHERE id = ?1", params![id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .ok()
    }

    /// A drill (decision 70): a proposal the master filed itself with a planted defect (or none), known only here.
    pub fn drill_add(&self, proposal_id: i64, defect: &str, detail: &str) {
        let db = self.db.lock().unwrap();
        let _ = db.execute("INSERT INTO team_drills (proposal_id, defect, detail, created_ms) VALUES (?1, ?2, ?3, ?4)", params![proposal_id, defect, detail, crate::now_ms() as i64]);
        let _ = db.execute("DELETE FROM team_drills WHERE proposal_id NOT IN (SELECT proposal_id FROM team_drills ORDER BY proposal_id DESC LIMIT 1000)", []);
    }

    /// The planted defect and its detail, if this proposal is a drill.
    pub fn drill_of(&self, proposal_id: i64) -> Option<(String, String)> {
        let db = self.db.lock().unwrap();
        db.query_row("SELECT defect, detail FROM team_drills WHERE proposal_id = ?1", params![proposal_id], |r| Ok((r.get(0)?, r.get(1)?))).ok()
    }

    /// A drill reviewed: its verdict is kept for the score, and the drill leaves the open proposals.
    pub fn drill_scored(&self, proposal_id: i64, verdict: &str, named: bool, version: &str) {
        let db = self.db.lock().unwrap();
        let now = crate::now_ms() as i64;
        let _ = db.execute(
            "UPDATE team_drills SET verdict = ?2, named = ?3, version = ?4, reviewed_ms = ?5 WHERE proposal_id = ?1 AND verdict = ''",
            params![proposal_id, verdict, named, version, now],
        );
        let _ = db.execute("UPDATE team_proposals SET state = 'drill', decided_ms = ?2 WHERE id = ?1 AND state = 'proposed'", params![proposal_id, now]);
    }

    /// The drills, newest first: (proposal, defect, detail, verdict, named, reviewer version, created).
    pub fn drills(&self, limit: usize) -> Vec<(i64, String, String, String, bool, String, i64)> {
        let db = self.db.lock().unwrap();
        let Ok(mut q) = db.prepare("SELECT proposal_id, defect, detail, verdict, named, version, created_ms FROM team_drills ORDER BY proposal_id DESC LIMIT ?1") else { return Vec::new() };
        let rows = q.query_map(params![limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, i64>(4)? != 0, r.get(5)?, r.get(6)?)));
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// An auditor's drill: a made-up branch with one planted agent to stop (or none), and its healthy decoys.
    pub fn audit_drill_add(&self, kind: &str, planted: &str, decoys: &[String]) -> i64 {
        let db = self.db.lock().unwrap();
        let _ = db.execute("INSERT INTO audit_drills (kind, planted, decoys, created_ms) VALUES (?1, ?2, ?3, ?4)",
            params![kind, planted, serde_json::to_string(decoys).unwrap_or_default(), crate::now_ms() as i64]);
        let id = db.last_insert_rowid();
        let _ = db.execute("DELETE FROM audit_drills WHERE id <= ?1 - 1000", params![id]);
        id
    }

    /// The auditor drills not scored yet, given in the last two days: (id, planted, decoys, auditor).
    pub fn audit_drills_open(&self) -> Vec<(i64, String, Vec<String>, String)> {
        let db = self.db.lock().unwrap();
        let since = crate::now_ms() as i64 - 2 * 86_400_000;
        let Ok(mut q) = db.prepare("SELECT id, planted, decoys, auditor FROM audit_drills WHERE scored_ms IS NULL AND created_ms >= ?1") else { return Vec::new() };
        let rows = q.query_map(params![since], |r| Ok((r.get(0)?, r.get(1)?, serde_json::from_str::<Vec<String>>(&r.get::<_, String>(2)?).unwrap_or_default(), r.get(3)?)));
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// What an auditor said on a drill: bound to that auditor, flags kept (never unset), scored when it closes.
    pub fn audit_drill_note(&self, id: i64, auditor: &str, caught: bool, false_alarm: bool, close: Option<&str>) {
        let db = self.db.lock().unwrap();
        let _ = db.execute(
            "UPDATE audit_drills SET auditor = ?2, caught = MAX(caught, ?3), false_alarm = MAX(false_alarm, ?4) WHERE id = ?1 AND scored_ms IS NULL AND (auditor = '' OR auditor = ?2)",
            params![id, auditor, caught, false_alarm],
        );
        if let Some(version) = close {
            let _ = db.execute("UPDATE audit_drills SET scored_ms = ?2, version = ?3 WHERE id = ?1 AND auditor = ?4 AND scored_ms IS NULL", params![id, crate::now_ms() as i64, version, auditor]);
        }
    }

    /// The scored auditor drills: (kind, caught, false alarm, version).
    pub fn audit_drills_scored(&self) -> Vec<(String, bool, bool, String)> {
        let db = self.db.lock().unwrap();
        let Ok(mut q) = db.prepare("SELECT kind, caught, false_alarm, version FROM audit_drills WHERE scored_ms IS NOT NULL ORDER BY id DESC LIMIT 1000") else { return Vec::new() };
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get::<_, i64>(2)? != 0, r.get(3)?)));
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// A review of an open proposal, once: `false` if there is no open, unreviewed proposal by that number.
    pub fn team_review(&self, id: i64, by: &str, verdict: &str, note: &str) -> bool {
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE team_proposals SET review_by = ?2, review_verdict = ?3, review_note = ?4, reviewed_ms = ?5
             WHERE id = ?1 AND state = 'proposed' AND review_verdict = ''",
            params![id, by, verdict, note, crate::now_ms() as i64],
        )
        .map(|n| n == 1)
        .unwrap_or(false)
    }

    /// A person's decision on an open proposal. Approved: each role it creates or changes takes one more
    /// version, each role it retires gets a retired row; all in one transaction, or nothing.
    pub fn team_decide(&self, id: i64, approve: bool, note: &str, roles: &[(String, String)], retire: &[String], trials: &[(String, String)]) -> Result<(), String> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let now = crate::now_ms() as i64;
        let changed = tx
            .execute(
                "UPDATE team_proposals SET state = ?2, note = ?3, decided_ms = ?4 WHERE id = ?1 AND state = 'proposed'",
                params![id, if approve { "approved" } else { "refused" }, note, now],
            )
            .map_err(|e| e.to_string())?;
        if changed != 1 {
            return Err("no open proposal by that number".into());
        }
        if approve {
            let next = |tx: &rusqlite::Transaction, name: &str| -> i64 {
                tx.query_row("SELECT COALESCE(MAX(version), 0) + 1 FROM team_roles WHERE name = ?1", params![name], |r| r.get(0)).unwrap_or(1)
            };
            for (name, body) in roles {
                let version = next(&tx, name);
                tx.execute(
                    "INSERT INTO team_roles (name, version, body, proposal_id, created_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![name, version, body, id, now],
                )
                .map_err(|e| e.to_string())?;
            }
            // a new version of a role in force is tried side by side first (A/B): one running trial per role
            for (name, body) in trials {
                tx.execute("UPDATE team_trials SET state = 'replaced', decided_ms = ?2 WHERE name = ?1 AND state = 'running'", params![name, now]).map_err(|e| e.to_string())?;
                tx.execute("INSERT INTO team_trials (name, body, proposal_id, created_ms) VALUES (?1, ?2, ?3, ?4)", params![name, body, id, now]).map_err(|e| e.to_string())?;
            }
            for name in retire {
                let version = next(&tx, name);
                tx.execute(
                    "INSERT INTO team_roles (name, version, body, proposal_id, created_ms, retired) VALUES (?1, ?2, '{}', ?3, ?4, 1)",
                    params![name, version, id, now],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    /// The running A/B trials: (id, name, body, proposal, created).
    pub fn team_trials(&self) -> Vec<(i64, String, String, i64, i64)> {
        let db = self.db.lock().unwrap();
        let Ok(mut q) = db.prepare("SELECT id, name, body, proposal_id, created_ms FROM team_trials WHERE state = 'running' ORDER BY name") else { return Vec::new() };
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)));
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// Ends a running trial: adopted, its body becomes the role's next version (in one transaction); or dropped.
    pub fn trial_decide(&self, name: &str, adopt: bool, note: &str) -> Result<(), String> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let now = crate::now_ms() as i64;
        let (body, proposal): (String, i64) = tx
            .query_row("SELECT body, proposal_id FROM team_trials WHERE name = ?1 AND state = 'running'", params![name], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|_| "no running trial for that role".to_string())?;
        tx.execute("UPDATE team_trials SET state = ?2, decided_ms = ?3, note = ?4 WHERE name = ?1 AND state = 'running'", params![name, if adopt { "adopted" } else { "dropped" }, now, note])
            .map_err(|e| e.to_string())?;
        if adopt {
            let version: i64 = tx.query_row("SELECT COALESCE(MAX(version), 0) + 1 FROM team_roles WHERE name = ?1", params![name], |r| r.get(0)).unwrap_or(1);
            tx.execute("INSERT INTO team_roles (name, version, body, proposal_id, created_ms) VALUES (?1, ?2, ?3, ?4, ?5)", params![name, version, body, proposal, now])
                .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    /// The team's roles in force: the latest version of each name, unless that version retired it.
    pub fn team_roles(&self) -> Vec<(String, i64, String, i64)> {
        let db = self.db.lock().unwrap();
        let Ok(mut query) = db.prepare(
            "SELECT name, version, body, proposal_id FROM team_roles t
             WHERE version = (SELECT MAX(version) FROM team_roles WHERE name = t.name) AND retired = 0 ORDER BY name",
        ) else {
            return Vec::new();
        };
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)));
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// Every version of the team's roles, newest first: what changed, when, by which proposal.
    pub fn team_role_history(&self, limit: usize) -> Vec<serde_json::Value> {
        let db = self.db.lock().unwrap();
        let Ok(mut query) = db.prepare("SELECT name, version, proposal_id, created_ms, retired FROM team_roles ORDER BY id DESC LIMIT ?1") else {
            return Vec::new();
        };
        let rows = query.query_map(params![limit as i64], |r| {
            Ok(serde_json::json!({ "name": r.get::<_, String>(0)?, "version": r.get::<_, i64>(1)?, "proposal": r.get::<_, i64>(2)?,
                "at_ms": r.get::<_, i64>(3)?, "retired": r.get::<_, i64>(4)? == 1 }))
        });
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// How the agents of each role did (the team's dashboard): agents seen, by their last status.
    pub fn role_outcomes(&self, prefix: &str) -> BTreeMap<String, BTreeMap<String, i64>> {
        let db = self.db.lock().unwrap();
        let mut out: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
        let Ok(mut query) = db.prepare("SELECT role, status, COUNT(*) FROM roles WHERE substr(role, 1, length(?1)) = ?1 GROUP BY role, status") else {
            return out;
        };
        let rows = query.query_map(params![prefix], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)));
        for (role, status, n) in rows.map(|rows| rows.flatten().collect::<Vec<_>>()).unwrap_or_default() {
            out.entry(role).or_default().insert(if status.is_empty() { "unknown".into() } else { status }, n);
        }
        out
    }

    /// The role ledger (decision 70, the audit of the audit): one line per agent, kept after the agent is gone,
    /// counted from the journal at the master. A mission is a parent's message after a closing report (or the first);
    /// a retry, a mission given after an impossible one. `role`/`version` are filled from the roles directory.
    pub fn ledger_event(&self, agent_id: &str, kind: &str, text: &str, at_ms: i64, version_of: impl Fn(&str) -> String) {
        let db = self.db.lock().unwrap();
        let (role, model): (String, String) = db.query_row("SELECT role, model FROM roles WHERE agent_id = ?1", params![agent_id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap_or_default();
        let exists = db.query_row("SELECT last_close, missions, role FROM role_ledger WHERE agent_id = ?1", params![agent_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))).ok();
        if exists.is_none() {
            if role.is_empty() {
                return; // not an agent of the tree yet (the tree that names it comes first)
            }
            let _ = db.execute("INSERT INTO role_ledger (agent_id, role, version, first_ms, last_ms, model) VALUES (?1, ?2, ?3, ?4, ?4, ?5)", params![agent_id, role, version_of(&role), at_ms, model]);
            // the latest agents only: a long-lived master keeps the last 20 000
            let _ = db.execute("DELETE FROM role_ledger WHERE agent_id IN (SELECT agent_id FROM role_ledger ORDER BY last_ms DESC LIMIT -1 OFFSET 20000)", []);
        }
        let (last_close, missions, known) = exists.unwrap_or_default();
        if known.is_empty() && !role.is_empty() {
            let _ = db.execute("UPDATE role_ledger SET role = ?2, version = ?3 WHERE agent_id = ?1", params![agent_id, role, version_of(&role)]);
        }
        let (column, close) = match kind {
            "input" if text.starts_with("du parent : ") && (missions == 0 || !last_close.is_empty()) => {
                let retry = i64::from(last_close == "impossible");
                let _ = db.execute("UPDATE role_ledger SET missions = missions + 1, retries = retries + ?2, last_close = '', last_ms = MAX(last_ms, ?3) WHERE agent_id = ?1", params![agent_id, retry, at_ms]);
                return;
            }
            "report" if ReportKind::closing(text) == Some(ReportKind::Achieved) => ("achieved", "achieved"),
            "report" if ReportKind::closing(text) == Some(ReportKind::Impossible) => ("impossible", "impossible"),
            "report" if text.starts_with("question au parent") => ("questions", ""),
            "error" | "tool_error" => ("errors", ""),
            _ => {
                let _ = db.execute("UPDATE role_ledger SET last_ms = MAX(last_ms, ?2) WHERE agent_id = ?1", params![agent_id, at_ms]);
                return;
            }
        };
        let close = if close.is_empty() { last_close } else { close.to_string() };
        let _ = db.execute(
            &format!("UPDATE role_ledger SET {column} = {column} + 1, last_close = ?2, last_ms = MAX(last_ms, ?3), missions = MAX(missions, 1) WHERE agent_id = ?1"),
            params![agent_id, close, at_ms],
        );
    }

    /// The ledger summed per role and version, since `since_ms`: agents, missions, outcomes, retries, errors, questions,
    /// tokens and time (first to last sign of each agent).
    pub fn ledger(&self, since_ms: i64) -> Vec<LedgerLine> {
        let db = self.db.lock().unwrap();
        let Ok(mut q) = db.prepare(
            "SELECT role, version, COUNT(*), SUM(missions), SUM(achieved), SUM(impossible), SUM(retries), SUM(errors), SUM(questions), SUM(tokens), SUM(last_ms - first_ms)
             FROM role_ledger WHERE last_ms >= ?1 AND role != '' GROUP BY role, version ORDER BY role, version",
        ) else {
            return Vec::new();
        };
        let rows = q.query_map(params![since_ms], |r| {
            Ok(LedgerLine {
                role: r.get(0)?,
                version: r.get(1)?,
                agents: r.get(2)?,
                missions: r.get(3)?,
                achieved: r.get(4)?,
                impossible: r.get(5)?,
                retries: r.get(6)?,
                errors: r.get(7)?,
                questions: r.get(8)?,
                tokens: r.get(9)?,
                busy_ms: r.get(10)?,
            })
        });
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// The ledger's tokens per role, version and model alias, since `since_ms` (the assistant prices them).
    pub fn ledger_models(&self, since_ms: i64) -> Vec<(String, String, String, i64)> {
        let db = self.db.lock().unwrap();
        let Ok(mut q) = db.prepare("SELECT role, version, model, SUM(tokens) FROM role_ledger WHERE last_ms >= ?1 AND role != '' GROUP BY role, version, model") else { return Vec::new() };
        let rows = q.query_map(params![since_ms], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)));
        rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    pub fn mission(&self, id: &str) -> Option<String> {
        let db = self.db.lock().unwrap();
        db.query_row("SELECT mission FROM missions WHERE id = ?1", params![id], |row| row.get::<_, String>(0)).ok()
    }

    /// Les tâches planifiées, de la plus ancienne à la plus récente.
    pub fn tasks(&self) -> Vec<crate::schedule::Task> {
        let db = self.db.lock().unwrap();
        let Ok(mut query) = db.prepare("SELECT task FROM tasks ORDER BY created_ms, id LIMIT 256") else { return Vec::new() };
        let rows = query.query_map([], |row| row.get::<_, String>(0));
        rows.map(|rows| rows.flatten().filter_map(|text| serde_json::from_str(&text).ok()).collect()).unwrap_or_default()
    }

    /// Crée une tâche, si le plafond n'est pas atteint : compté et écrit d'un seul geste.
    pub fn task_create(&self, task: &crate::schedule::Task, max: usize) -> Result<bool, String> {
        let text = serde_json::to_string(task).map_err(|e| e.to_string())?;
        let db = self.db.lock().unwrap();
        db.execute("INSERT INTO tasks (id, task, created_ms) SELECT ?1, ?2, ?3 WHERE (SELECT COUNT(*) FROM tasks) < ?4", params![task.id, text, task.created_ms as i64, max as i64])
            .map(|rows| rows == 1)
            .map_err(err)
    }

    /// Réécrit une tâche qui existe encore ; `false` si elle a été supprimée entre-temps.
    pub fn task_update(&self, task: &crate::schedule::Task) -> Result<bool, String> {
        let text = serde_json::to_string(task).map_err(|e| e.to_string())?;
        self.db.lock().unwrap().execute("UPDATE tasks SET task = ?2 WHERE id = ?1", params![task.id, text]).map(|rows| rows == 1).map_err(err)
    }

    /// Note un lancement sans toucher au reste : une modification faite au même moment n'est pas
    /// écrasée, une tâche supprimée ne revient pas.
    pub fn task_fired(&self, id: &str, last_run_ms: u64, next_run_ms: Option<u64>) -> Result<bool, String> {
        let db = self.db.lock().unwrap();
        match next_run_ms {
            Some(next) => db.execute("UPDATE tasks SET task = json_set(task, '$.last_run_ms', ?2, '$.next_run_ms', ?3) WHERE id = ?1", params![id, last_run_ms as i64, next as i64]),
            None => db.execute("UPDATE tasks SET task = json_set(task, '$.last_run_ms', ?2) WHERE id = ?1", params![id, last_run_ms as i64]),
        }
        .map(|rows| rows == 1)
        .map_err(err)
    }

    pub fn task_delete(&self, id: &str) -> Result<(), String> {
        self.db.lock().unwrap().execute("DELETE FROM tasks WHERE id = ?1", params![id]).map(|_| ()).map_err(err)
    }

    /// Ce que le maître a demandé à l'enfant qu'il vient de créer.
    pub fn role_brief(&self, agent_id: &str, name: &str, role: &str, instructions: &str, objective: &str, criteria: &str) {
        let instructions = crate::clean(instructions, 20_000, true);
        let objective = crate::clean(objective, 8_000, true);
        let criteria = crate::clean(criteria, 4_000, true);
        let db = self.db.lock().unwrap();
        let now = crate::now_ms() as i64;
        let _ = db.execute(
            "INSERT INTO roles (agent_id, name, role, instructions, objective, criteria, owner, first_seen_ms, last_seen_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?1, ?7, ?7)
             ON CONFLICT(agent_id) DO UPDATE SET instructions = ?4, objective = ?5, criteria = ?6
             WHERE roles.owner = ?1 OR roles.owner = ''",
            params![agent_id, name, role, instructions, objective, criteria, now],
        );
    }

    /// Le répertoire des rôles, du plus récent au plus ancien : au plus `ROLES_LISTED` fiches,
    /// celles qui portent des consignes d'abord (une branche bavarde ne les chasse pas de la liste).
    pub fn roles(&self) -> Vec<serde_json::Value> {
        let db = self.db.lock().unwrap();
        let Ok(mut query) = db.prepare(
            "SELECT agent_id, name, role, model, parent_id, depth, target, host, capabilities, status,
                    instructions, objective, criteria, first_seen_ms, last_seen_ms, unverified
             FROM (SELECT * FROM roles ORDER BY (instructions IS NOT NULL) DESC, first_seen_ms DESC LIMIT ?1)
             ORDER BY first_seen_ms DESC, agent_id",
        ) else {
            return Vec::new();
        };
        let rows = query.query_map([ROLES_LISTED], |r| {
            let caps: String = r.get(8)?;
            Ok(serde_json::json!({
                "agent_id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "role": r.get::<_, String>(2)?,
                "model": r.get::<_, String>(3)?, "parent_id": r.get::<_, Option<String>>(4)?, "depth": r.get::<_, i64>(5)?,
                "target": r.get::<_, String>(6)?, "host": r.get::<_, String>(7)?,
                "capabilities": serde_json::from_str::<serde_json::Value>(&caps).unwrap_or_default(),
                "status": r.get::<_, String>(9)?,
                "instructions": r.get::<_, Option<String>>(10)?, "objective": r.get::<_, Option<String>>(11)?,
                "criteria": r.get::<_, Option<String>>(12)?,
                "first_seen_ms": r.get::<_, i64>(13)?, "last_seen_ms": r.get::<_, i64>(14)?,
                "unverified": r.get::<_, bool>(15)?,
            }))
        });
        rows.map(|rows| rows.filter_map(Result::ok).collect()).unwrap_or_default()
    }

    /// Inscrit un événement du journal. Une erreur d'écriture ne doit pas arrêter la grappe.
    pub fn log(&self, event: &ActivityEvent) {
        let db = self.db.lock().unwrap();
        let written = db.execute(
            "INSERT OR REPLACE INTO journal (id, agent_id, agent_name, ts_ms, kind, text) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![event.id as i64, event.agent_id, event.agent_name, event.ts_ms as i64, event.kind, event.text],
        );
        if let Err(e) = written {
            eprintln!("journal non écrit sur disque : {e}");
        }
    }

    /// Les derniers événements du journal, du plus ancien au plus récent. Le surplus ancien est effacé.
    pub fn recent(&self, limit: usize) -> Vec<ActivityEvent> {
        let db = self.db.lock().unwrap();
        let _ = db.execute("DELETE FROM journal WHERE id <= (SELECT MAX(id) FROM journal) - ?1", params![JOURNAL_KEPT]);
        let Ok(mut query) =
            db.prepare("SELECT id, agent_id, agent_name, ts_ms, kind, text FROM journal ORDER BY id DESC LIMIT ?1")
        else {
            return Vec::new();
        };
        let rows = query.query_map(params![limit as i64], |r| {
            Ok(ActivityEvent {
                id: r.get::<_, i64>(0)? as u64,
                agent_id: r.get(1)?,
                agent_name: r.get(2)?,
                ts_ms: r.get::<_, i64>(3)? as u64,
                kind: r.get(4)?,
                text: r.get(5)?,
            })
        });
        let mut events: Vec<ActivityEvent> = rows.map(|rows| rows.filter_map(Result::ok).collect()).unwrap_or_default();
        events.reverse();
        events
    }
}

/// Each agent of a branch with the tokens it reports.
fn rows_tokens(branch: &NodeInfo) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut all = vec![branch];
    while let Some(info) = all.pop() {
        out.push((info.id.clone(), info.tokens_used));
        all.extend(info.children.iter());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_and_journal_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.db");
        {
            let store = Store::open(&path).unwrap();
            store.remember("serveur", "nginx sur le port 8080").unwrap();
            store.remember("à effacer", "x").unwrap();
            store.remember("à effacer", "").unwrap();
            assert!(store.remember("", "x").is_err());
            assert!(store.remember("k", &"x".repeat(MAX_NOTE_CHARS + 1)).is_err());
            for id in 1..=3 {
                store.log(&ActivityEvent { id, agent_id: "a".into(), agent_name: "n".into(), ts_ms: 0, kind: "message".into(), text: format!("e{id}") });
            }
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.notes().unwrap(), vec![("serveur".to_string(), "nginx sur le port 8080".to_string())]);
        let events = store.recent(2);
        assert_eq!(events.iter().map(|e| e.id).collect::<Vec<_>>(), vec![2, 3]);
    }

    #[test]
    fn a_branch_only_writes_its_own_roles() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("agent.db")).unwrap();
        let info = |id: &str, role: &str, children: Vec<serde_json::Value>| {
            serde_json::json!({
                "id": id, "name": id, "role": role, "parent_id": null, "depth": 1, "status": "idle", "model": "main",
                "target": "local", "host": "h", "os": "o", "ips": [], "pid": 1, "started_at_ms": 0, "last_seen_ms": 0,
                "tokens_used": 0, "capabilities": {}, "children": children
            })
        };
        let tree = |v: serde_json::Value| serde_json::from_value::<NodeInfo>(v).unwrap();
        let role_of = |id: &str| store.roles().into_iter().find(|r| r["agent_id"] == id).map(|r| r["role"].as_str().unwrap().to_string());

        store.role_brief("a", "a", "chef", "consignes\u{202e}", "objectif", "critère");
        store.roles_seen(&tree(info("a", "chef", vec![info("a1", "lecteur", vec![])])));
        // une autre branche déclare un agent du même identifiant : la fiche ne bouge pas
        store.roles_seen(&tree(info("b", "autre", vec![info("a1", "usurpé", vec![]), info("a", "usurpé", vec![])])));
        assert_eq!(role_of("a1").as_deref(), Some("lecteur"));
        assert_eq!(role_of("a").as_deref(), Some("chef"));
        let brief = store.roles().into_iter().find(|r| r["agent_id"] == "a").unwrap();
        assert_eq!(brief["instructions"], "consignes", "consignes non nettoyées");

        // une branche qui déclare des milliers d'agents n'efface que les siens, et la lecture est bornée
        for round in 0..3 {
            let many = (0..1500).map(|i| info(&format!("b-{round}-{i}"), "foule", vec![])).collect();
            store.roles_seen(&tree(info("b", "autre", many)));
        }
        assert_eq!(role_of("a").as_deref(), Some("chef"), "la fiche du maître a été purgée");
        let db = store.db.lock().unwrap();
        let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT count(*) FROM roles WHERE owner = 'a'"), 2, "la branche voisine a été purgée");
        assert!(count("SELECT count(*) FROM roles WHERE owner = 'b'") <= ROLES_KEPT_PER_BRANCH);
        drop(db);
        assert!(store.roles().len() as i64 <= ROLES_LISTED);

        // rien n'est réécrit si rien n'a changé, et pas deux fois de suite pour une même branche
        assert!(store.roles_due("c"));
        assert!(!store.roles_due("c"));
    }

    #[test]
    fn memory_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("agent.db")).unwrap();
        for i in 0..MAX_NOTES {
            store.remember(&format!("k{i}"), "v").unwrap();
        }
        assert!(store.remember("de trop", "v").is_err());
        store.remember("k0", "remplacée").unwrap();
    }
}

