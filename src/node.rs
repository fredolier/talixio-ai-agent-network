//! Un nœud de la grappe : l'état d'un agent, ses enfants, son lien vers son parent.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use tokio::sync::{broadcast, mpsc, Notify};

use crate::config::{Bootstrap, RootConfig, Target, Timing};
use crate::link::Uplink;
use crate::model::{Block, ModelRequest, ModelResponse, Providers, ServiceError, ServiceFail, ServiceRequest, ServiceResponse};
use crate::policy::Capabilities;
use crate::protocol::{ActivityEvent, Frame, Msg, NodeInfo, Outbox, ReportKind, Status};
use crate::store::Store;
use crate::now_ms;

/// Ce qui réveille un agent.
#[derive(Debug)]
/// What a child answered about its files.
pub enum FileAnswer {
    Listing { dir: bool, entries: Vec<crate::protocol::FileEntry> },
    Data(Vec<u8>),
}

/// An answer awaited: the child it was asked of, and where to deliver it.
type Wait<T> = (String, tokio::sync::oneshot::Sender<Result<T, String>>);

/// The answers awaited from children, by request.
pub struct Waits<T>(Mutex<BTreeMap<String, Wait<T>>>);

impl<T> Default for Waits<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T> Waits<T> {
    /// Asks a child something and waits for its answer. Not asked twice.
    pub async fn ask(&self, node: &Node, child_id: &str, within: Duration, build: impl FnOnce(String) -> Msg) -> Result<T, String> {
        let request_id = crate::random_hex(1);
        {
            let children = node.children.lock().unwrap();
            let child = children.get(child_id).ok_or("unknown child")?;
            if child.stopped || child.conn.is_none() {
                return Err(format!("the agent {} is stopped or out of reach", child.name));
            }
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.0.lock().unwrap().insert(request_id.clone(), (child_id.to_string(), tx));
        let answer = match node.send_child(child_id, build(request_id.clone()), false) {
            Err(e) => Err(e),
            Ok(()) => match tokio::time::timeout(within, rx).await {
                Ok(Ok(answer)) => answer,
                Ok(Err(_)) => Err("the request was dropped".into()),
                Err(_) => Err("the child did not answer in time".into()),
            },
        };
        self.0.lock().unwrap().remove(&request_id);
        answer
    }

    /// Is an answer awaited from this child, under this request?
    pub fn awaited(&self, child_id: &str, request_id: &str) -> bool {
        self.0.lock().unwrap().get(request_id).is_some_and(|(asked, _)| asked == child_id)
    }

    /// The answer of a child. Only the child that was asked may give it.
    pub fn answer(&self, child_id: &str, request_id: &str, answer: Result<T, String>) {
        let mut waits = self.0.lock().unwrap();
        if waits.get(request_id).is_some_and(|(asked, _)| asked == child_id) {
            if let Some((_, tx)) = waits.remove(request_id) {
                let _ = tx.send(answer);
            }
        }
    }
}

/// How long a child may take to answer about its files.
const FILE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

pub enum Input {
    /// La personne, par l'API du maître.
    User(String),
    /// Le parent.
    Parent(String),
    /// Un enfant. Son texte est une donnée, jamais un ordre.
    Child { id: String, name: String, kind: ReportKind, text: String },
    /// An agent that is neither its parent nor its child, through its parent (decision 83). Data, never an order.
    Peer { from: String, text: String },
    /// Le système lui-même (un enfant perdu, par exemple).
    System(String),
    /// Une tâche planifiée : une consigne de la personne, écrite d'avance, arrivée à son heure.
    Task { name: String, text: String },
    /// A mission given through the API (`POST /api/missions`), to close with `finish_api_mission`.
    Mission { id: String, text: String },
}

pub struct Node {
    pub id: String,
    pub name: String,
    pub role: String,
    pub depth: u32,
    pub parent_id: Option<String>,
    pub parent_name: Option<String>,
    pub instructions: String,
    /// Le modèle avec lequel l'agent réfléchit : lire `model()`. Vide chez un maître qui n'en a
    /// pas encore reçu.
    model: RwLock<String>,
    /// Le modèle ne se change pas pendant que l'agent tourne : il vient de la configuration du
    /// maître, ou du parent.
    pub model_fixed: bool,
    /// Les droits reçus au démarrage. Pour les modèles et les quotas d'appels, lire `rights()` :
    /// chez le maître, ils peuvent s'étendre pendant qu'il tourne.
    pub caps: Capabilities,
    /// La nature de chaque modèle accordé (`llm`, `vision`, `transcription`…). Indicatif
    /// hors du maître, qui seul la connaît vraiment et la revérifie à chaque appel.
    nature_table: RwLock<BTreeMap<String, String>>,
    /// Chez le maître : modèles activés et appels accordés depuis l'interface, en plus de `caps`.
    live: RwLock<Live>,
    pub timing: Timing,
    pub harness: crate::harness::HarnessConfig,
    pub target: String,
    pub state_dir: PathBuf,
    /// Chemins interdits aux outils quoi qu'accordent les droits : l'état de l'agent, les clés.
    pub deny: Vec<PathBuf>,
    /// Marqueur secret des messages authentiques dans la conversation de l'agent.
    pub nonce: String,
    /// Groupes de process des commandes en cours, à tuer si l'agent s'éteint.
    pub running: Mutex<BTreeSet<crate::os::Group>>,
    /// La base locale de l'agent : sa mémoire et, chez le maître, le journal.
    pub store: Arc<Store>,
    /// Consommation de toute la grappe. Tenue chez le maître seulement.
    pub meter: Mutex<Meter>,
    pub started_at_ms: u64,
    pub host: HostInfo,
    pub status: Mutex<Status>,
    pub tokens_used: AtomicU64,
    /// It was told that its token budget ends, and its conversation still says so.
    pub budget_told: AtomicBool,
    pub children: Mutex<BTreeMap<String, ChildRec>>,
    pub inbox: mpsc::UnboundedSender<Input>,
    /// Lien vers le parent. Absent chez le maître.
    pub uplink: Option<Arc<Uplink>>,
    /// Les modèles et leurs clés. Présents chez le maître seulement.
    pub providers: Option<Providers>,
    /// Le journal de toute la grappe. Présent chez le maître seulement.
    pub activity: Option<ActivityLog>,
    /// Adresse où les enfants se connectent, une fois l'écoute ouverte.
    pub listen: OnceLock<SocketAddr>,
    /// Empreinte du certificat TLS de cette écoute.
    pub cert: OnceLock<String>,
    /// Taille maximale d'un journal d'agent, reçue du parent (du fichier de configuration chez le maître).
    pub log_max_bytes: u64,
    /// Nom ou adresse annoncé aux enfants d'autres machines.
    pub advertise: Option<String>,
    /// Cibles de déploiement. Seul le maître en a : lui seul écoute hors de sa machine.
    pub targets: BTreeMap<String, Target>,
    /// Rôles des paquets installés. Seul le maître en a.
    pub pack_roles: BTreeMap<String, crate::pack::InstalledRole>,
    /// The team's roles approved by the person (decision 70), offered beside the packs' ones. The master only.
    pub team_roles: std::sync::RwLock<crate::staffing::TeamRoles>,
    /// The installed packs and the shelf, for the interface. The master only.
    pub packs: Vec<crate::pack::PackInfo>,
    pub shelf_dir: Option<PathBuf>,
    /// Where the machine says how updates went (`update.rs`). The master only.
    pub update_status: Option<PathBuf>,
    /// The files that go with this agent's own role (none for the master).
    pub role_files: Vec<crate::pack::RoleFile>,
    /// The master's vault of secrets for commands. No other agent has one.
    pub vault: Option<crate::secrets::Vault>,
    /// Answers awaited from a child about its files: the request, and the child it was put to.
    pub pending_files: Waits<FileAnswer>,
    /// Answers awaited from a child that was handed a message for an agent of its branch.
    pub relays: Waits<String>,
    /// The exchanges this parent opened between its children, and to agents outside.
    pub openings: Mutex<crate::exchange::Openings>,
    /// Files each branch delivered in the last day.
    pub sent: Mutex<crate::delivery::Sent>,
    /// Requests for secrets per child, in the current minute.
    pub secret_rate: Mutex<BTreeMap<String, (Instant, u32)>>,
    /// Signale que l'arbre a changé et doit être renvoyé au parent.
    pub tree_dirty: Notify,
    /// Où en est la mission confiée par le parent.
    pub mission: Mutex<Mission>,
    /// The master's runs waiting for a person's approval (D9), by request id.
    pub approvals: Mutex<BTreeMap<String, tokio::sync::oneshot::Sender<Result<(), String>>>>,
    /// The master's runs a person just approved: what the secrets of a gated command are given against.
    pub grants: Mutex<crate::approvals::Grants>,
    /// Approval requests waiting, per child they came through.
    pub approval_waits: Mutex<BTreeMap<String, usize>>,
    /// At the master: until when (ms) a model that just failed is passed over by routes.
    pub resting: Mutex<BTreeMap<String, u64>>,
}

/// L'état de la mission en cours d'un agent.
#[derive(Clone, Copy, Debug, Default)]
pub struct Mission {
    /// Une mission a été confiée et n'est pas encore conclue.
    pub open: bool,
    /// L'agent a posé une question à son parent et attend la réponse.
    pub awaiting_parent: bool,
    /// Since when (ms) the agent waits for the answer of another one it wrote to.
    pub awaiting_peer: Option<u64>,
    /// Relances successives sans progrès.
    pub nudges: u32,
}

/// Compteur de tokens. Un appel réserve sa part avant de partir : des appels simultanés ne
/// peuvent pas dépasser ensemble le budget.
#[derive(Debug, Default)]
pub struct Meter {
    pub used: u64,
    reserved: u64,
    in_flight: u32,
    /// Appels aboutis aux modèles de service, par nature.
    pub calls: BTreeMap<String, u64>,
    /// Appels de service en cours, par nature : ils comptent déjà dans le quota.
    calls_in_flight: BTreeMap<String, u64>,
}

impl Meter {
    fn reserve(&mut self, limit: Option<u64>, estimate: u64, max_parallel: u32) -> Result<(), String> {
        if self.in_flight >= max_parallel {
            return Err("trop d'appels de modèle simultanés pour cet agent".into());
        }
        if let Some(limit) = limit {
            if self.used.saturating_add(self.reserved).saturating_add(estimate) > limit {
                return Err(format!("budget de tokens épuisé ({limit})"));
            }
        }
        self.reserved += estimate;
        self.in_flight += 1;
        Ok(())
    }

    /// Réserve un appel de service. Une nature absente des droits : aucun appel.
    fn reserve_call(&mut self, limits: &BTreeMap<String, u64>, nature: &str, max_parallel: u64) -> Result<(), String> {
        let limit = limits.get(nature).copied().unwrap_or(0);
        let used = self.calls.get(nature).copied().unwrap_or(0);
        let flying = self.calls_in_flight.get(nature).copied().unwrap_or(0);
        if used.saturating_add(flying) >= limit {
            return Err(match limit {
                0 => format!("aucun appel de nature « {nature} » n'est accordé à cet agent (max_calls)"),
                _ => format!("quota d'appels « {nature} » épuisé ({limit})"),
            });
        }
        if self.calls_in_flight.values().sum::<u64>() >= max_parallel {
            return Err("trop d'appels de service simultanés pour cet agent".into());
        }
        *self.calls_in_flight.entry(nature.to_string()).or_default() += 1;
        Ok(())
    }

    /// Un appel compté est un appel parti chez le fournisseur, abouti ou non.
    fn settle_call(&mut self, nature: &str, done: bool) {
        if let Some(flying) = self.calls_in_flight.get_mut(nature) {
            *flying = flying.saturating_sub(1);
        }
        if done {
            *self.calls.entry(nature.to_string()).or_default() += 1;
        }
    }

    fn settle(&mut self, estimate: u64, actual: Option<u64>) {
        self.reserved = self.reserved.saturating_sub(estimate);
        self.in_flight = self.in_flight.saturating_sub(1);
        self.used = self.used.saturating_add(actual.unwrap_or(0));
    }
}

/// Appels de modèle simultanés au plus pour un enfant et sa descendance.
const MAX_PARALLEL_CALLS: u32 = 16;
/// Comptes rendus au plus entre deux consignes du parent.
pub const MAX_REPORTS: u32 = 20;

/// Images jointes à une demande, au plus ; taille de chacune, une fois en base64 (4 Mio).
const MAX_IMAGES: usize = 8;
const MAX_IMAGE_B64: usize = (4 * 1024 * 1024usize).div_ceil(3) * 4;

/// Ce que le maître a reçu en plus depuis son démarrage : des modèles, et des appels par nature.
#[derive(Default)]
struct Live {
    models: Vec<String>,
    max_calls: BTreeMap<String, u64>,
}

/// Appels de service simultanés au plus pour un enfant et sa descendance.
const MAX_PARALLEL_SERVICES: u64 = 4;

/// What a call keeps for its answer when it reserves its share.
pub const ANSWER_TOKENS: u64 = 4096;

/// Coût probable d'un appel, avant de le lancer : la taille de la demande, plus une réponse.
/// Une image jointe ne coûte pas sa taille en octets : un forfait.
fn estimate(request: &ModelRequest) -> u64 {
    let mut images = 0u64;
    let mut image_bytes = 0u64;
    for block in request.messages.iter().flat_map(|m| &m.content) {
        if let Block::Image { data, .. } = block {
            images += 1;
            image_bytes += data.len() as u64;
        }
    }
    let bytes = serde_json::to_vec(request).map(|bytes| bytes.len() as u64).unwrap_or(0);
    bytes.saturating_sub(image_bytes) / 4 + images * 3000 + ANSWER_TOKENS
}

/// Ce qu'un parent sait d'un enfant.
pub struct ChildRec {
    pub id: String,
    pub name: String,
    pub token: String,
    /// Clé de sa configuration scellée. Remise une seule fois, puis oubliée.
    pub seal_key: Option<String>,
    pub caps: Capabilities,
    /// Dernier état connu de l'enfant et de sa descendance.
    pub subtree: NodeInfo,
    /// Connexion en cours, s'il y en a une.
    pub conn: Option<(u64, mpsc::UnboundedSender<Frame>)>,
    pub ever_connected: bool,
    pub last_seen: Instant,
    pub last_seen_ms: u64,
    pub stopped: bool,
    pub outbox: Outbox,
    pub last_recv_seq: u64,
    /// Tokens consommés par l'enfant et sa descendance, comptés par le parent.
    pub meter: Meter,
    /// L'enfant a une mission en cours : on attend encore son compte rendu.
    pub mission_open: bool,
    /// Comptes rendus reçus depuis la dernière consigne.
    pub reports: u32,
    /// Événements d'un descendant que l'arbre ne montre pas encore : gardés, en nombre borné,
    /// jusqu'au prochain arbre reçu de cet enfant.
    pub early_events: Vec<crate::protocol::ActivityEvent>,
    /// The role its parent gave it: what the master goes by when a secret is tied to a role.
    pub role: String,
    /// La cible où il a été déployé, s'il n'est pas sur la machine du parent.
    pub target: Option<Target>,
    pub process: Option<tokio::process::Child>,
    /// The variant of its instructions (A/B), as its parent labelled it.
    pub variant: String,
}

impl ChildRec {
    fn view(&self) -> NodeInfo {
        let mut node = self.subtree.clone();
        node.last_seen_ms = self.last_seen_ms;
        // le compte du parent fait foi, pas celui que l'enfant déclare
        node.tokens_used = self.meter.used;
        node.calls_used = self.meter.calls.clone();
        node.variant = self.variant.clone();
        if self.stopped {
            node.set_status_deep(Status::Stopped);
        } else if self.conn.is_none() && self.ever_connected {
            node.set_status_deep(Status::Disconnected);
        }
        node
    }
}

#[derive(Clone, Debug)]
pub struct HostInfo {
    pub host: String,
    pub os: String,
    pub ips: Vec<String>,
}

impl HostInfo {
    pub fn detect() -> Self {
        // l'adresse qu'utiliserait cette machine pour sortir : aucun paquet n'est envoyé
        let ip = std::net::UdpSocket::bind("0.0.0.0:0")
            .and_then(|s| s.connect("192.0.2.1:9").and_then(|_| s.local_addr()))
            .map(|a| a.ip().to_string())
            .ok()
            .filter(|ip| ip != "0.0.0.0");
        Self {
            host: gethostname::gethostname().to_string_lossy().into_owned(),
            os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            ips: ip.into_iter().collect(),
        }
    }
}

/// Le journal d'activité de la grappe, tenu par le maître.
pub struct ActivityLog {
    events: Mutex<VecDeque<ActivityEvent>>,
    next_id: AtomicU64,
    pub live: broadcast::Sender<ActivityEvent>,
    store: Arc<Store>,
}

const ACTIVITY_KEPT: usize = 10_000;

impl ActivityLog {
    /// Reprend le journal là où le dernier démarrage l'a laissé.
    fn new(store: Arc<Store>) -> Self {
        let events: VecDeque<ActivityEvent> = store.recent(ACTIVITY_KEPT).into();
        let next_id = events.back().map(|e| e.id + 1).unwrap_or(1);
        Self { events: Mutex::new(events), next_id: AtomicU64::new(next_id), live: broadcast::channel(1024).0, store }
    }

    pub fn push(&self, mut event: ActivityEvent) {
        let mut events = self.events.lock().unwrap();
        event.id = self.next_id.fetch_add(1, Ordering::Relaxed);
        if events.len() >= ACTIVITY_KEPT {
            events.pop_front();
        }
        events.push_back(event.clone());
        self.store.log(&event);
        drop(events);
        let _ = self.live.send(event);
    }

    /// The number of the last event written, 0 if none.
    pub fn last_id(&self) -> u64 {
        self.next_id.load(Ordering::Relaxed).saturating_sub(1)
    }

    pub fn after(&self, id: u64, limit: usize) -> Vec<ActivityEvent> {
        let events = self.events.lock().unwrap();
        events.iter().filter(|e| e.id > id).take(limit).cloned().collect()
    }
}

/// How long a route passes over a model that just failed.
const ROUTE_REST_MS: u64 = 60_000;

/// L'origine d'une demande venue d'un enfant : l'enfant reconnu, puis l'empreinte de ce qu'il déclare.
fn chained(child_id: &str, claimed: &str) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(claimed.as_bytes());
    format!("{}~{}", crate::clean(child_id, 40, false), &crate::hex(&digest)[..16])
}

impl Node {
    /// `cfg.state_dir` doit être le chemin réel du dossier d'état (voir `prepare_state_dir`).
    pub fn new_root(cfg: &RootConfig, providers: Providers) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<Input>), String> {
        let (inbox, rx) = mpsc::unbounded_channel();
        let store = Arc::new(Store::open(&cfg.state_dir.join("talixio.db"))?);
        let mut deny = vec![cfg.state_dir.clone()];
        deny.extend(cfg.secret_paths().map_err(|e| format!("{e:#}"))?);
        let node = Self {
            id: format!("a-{}", &crate::random_hex(1)[..20]),
            name: cfg.name.clone(),
            role: cfg.role.clone(),
            depth: 0,
            parent_id: None,
            parent_name: None,
            instructions: cfg.instructions.clone(),
            model: RwLock::new(cfg.model.clone()),
            model_fixed: !cfg.model.is_empty(),
            nature_table: RwLock::new(providers.natures().into_iter().filter(|(alias, _)| cfg.capabilities.models.contains(alias)).collect()),
            live: RwLock::default(),
            caps: cfg.capabilities.clone(),
            timing: cfg.timing,
            harness: cfg.harness.clone(),
            target: "root".into(),
            state_dir: cfg.state_dir.clone(),
            deny,
            nonce: crate::random_hex(1)[..16].to_string(),
            running: Mutex::new(BTreeSet::new()),
            meter: Mutex::new(Meter::default()),
            started_at_ms: now_ms(),
            host: HostInfo::detect(),
            status: Mutex::new(Status::Starting),
            tokens_used: AtomicU64::new(0),
            budget_told: AtomicBool::new(false),
            children: Mutex::new(BTreeMap::new()),
            inbox,
            uplink: None,
            providers: Some(providers),
            activity: Some(ActivityLog::new(store.clone())),
            store,
            listen: OnceLock::new(),
            cert: OnceLock::new(),
            log_max_bytes: cfg.log_max_bytes,
            advertise: cfg.advertise.clone(),
            targets: cfg.targets.clone(),
            pack_roles: cfg.pack_roles.clone(),
            team_roles: Default::default(),
            packs: cfg.pack_infos.clone(),
            shelf_dir: cfg.shelf_dir.clone(),
            update_status: Some(cfg.update_status.clone()),
            role_files: Vec::new(),
            vault: Some(crate::secrets::Vault::open(&cfg.state_dir, cfg.secret_commands.clone())?),
            secret_rate: Mutex::default(),
            pending_files: Waits::default(),
            relays: Waits::default(),
            openings: Mutex::default(),
            sent: Mutex::default(),
            tree_dirty: Notify::new(),
            mission: Mutex::new(Mission::default()),
            approvals: Mutex::default(),
            grants: Mutex::default(),
            approval_waits: Mutex::default(),
            resting: Mutex::default(),
        };
        let node = Arc::new(node);
        crate::staffing::reload(&node);
        Ok((node, rx))
    }

    pub fn new_child(boot: &Bootstrap, state_dir: PathBuf) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<Input>), String> {
        let (inbox, rx) = mpsc::unbounded_channel();
        let agents = state_dir.join("agents");
        std::fs::create_dir_all(&agents).map_err(|e| format!("{} : {e}", agents.display()))?;
        let store = Arc::new(Store::open(&agents.join(format!("{}.db", boot.agent_id)))?);
        let node = Self {
            id: boot.agent_id.clone(),
            name: boot.name.clone(),
            role: boot.role.clone(),
            depth: boot.depth,
            parent_id: Some(boot.parent_id.clone()),
            parent_name: Some(boot.parent_name.clone()),
            instructions: boot.instructions.clone(),
            model: RwLock::new(boot.model.clone()),
            model_fixed: true,
            nature_table: RwLock::new(boot.natures.iter().filter(|(alias, _)| boot.capabilities.models.contains(alias)).map(|(a, n)| (crate::clean(a, 80, false), crate::clean(n, 20, false))).collect()),
            live: RwLock::default(),
            caps: boot.capabilities.clone(),
            timing: boot.timing,
            harness: boot.harness.clone(),
            target: boot.target.clone(),
            deny: std::iter::once(state_dir.clone()).chain(boot.deny.iter().cloned()).collect(),
            state_dir,
            nonce: crate::random_hex(1)[..16].to_string(),
            running: Mutex::new(BTreeSet::new()),
            meter: Mutex::new(Meter::default()),
            started_at_ms: now_ms(),
            host: HostInfo::detect(),
            status: Mutex::new(Status::Starting),
            tokens_used: AtomicU64::new(0),
            budget_told: AtomicBool::new(false),
            children: Mutex::new(BTreeMap::new()),
            inbox,
            uplink: Some(Arc::new(Uplink::new())),
            providers: None,
            activity: None,
            store,
            listen: OnceLock::new(),
            cert: OnceLock::new(),
            log_max_bytes: boot.log_max_bytes,
            advertise: None,
            targets: BTreeMap::new(),
            pack_roles: boot.pack_roles.clone(),
            team_roles: Default::default(),
            packs: Vec::new(),
            shelf_dir: None,
            update_status: None,
            role_files: boot.role_files.clone(),
            vault: None,
            secret_rate: Mutex::default(),
            pending_files: Waits::default(),
            relays: Waits::default(),
            openings: Mutex::default(),
            sent: Mutex::default(),
            tree_dirty: Notify::new(),
            mission: Mutex::new(Mission::default()),
            approvals: Mutex::default(),
            grants: Mutex::default(),
            approval_waits: Mutex::default(),
            resting: Mutex::default(),
        };
        Ok((Arc::new(node), rx))
    }

    /// Tokens spent by the agent and its descendants, as far as it knows: its parent's count is the one that decides.
    pub fn spent(&self) -> u64 {
        let below: u64 = self.children.lock().unwrap().values().map(|child| child.meter.used).sum();
        self.tokens_used.load(Ordering::Relaxed).saturating_add(below)
    }

    /// L'agent et toute sa descendance, tels que connus ici.
    pub fn snapshot(&self) -> NodeInfo {
        let children = self.children.lock().unwrap().values().map(ChildRec::view).collect();
        NodeInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            role: self.role.clone(),
            parent_id: self.parent_id.clone(),
            depth: self.depth,
            status: *self.status.lock().unwrap(),
            model: self.model(),
            target: self.target.clone(),
            host: self.host.host.clone(),
            os: self.host.os.clone(),
            ips: self.host.ips.clone(),
            pid: std::process::id(),
            started_at_ms: self.started_at_ms,
            last_seen_ms: now_ms(),
            tokens_used: self.tokens_used.load(Ordering::Relaxed),
            calls_used: self.meter.lock().unwrap().calls.clone(),
            capabilities: self.rights(),
            unverified: false,
            variant: String::new(),
            children,
        }
    }

    /// L'adresse que doit joindre un enfant : sur cette machine (`remote` faux), ou depuis une autre.
    pub fn dial_addr(&self, remote: bool) -> Result<String, String> {
        let listen = self.listen.get().ok_or("cet agent n'accepte pas de connexion d'enfants")?;
        let port = listen.port();
        if !remote {
            let ip = if listen.ip().is_unspecified() { std::net::Ipv4Addr::LOCALHOST.into() } else { listen.ip() };
            return Ok(SocketAddr::new(ip, port).to_string());
        }
        if listen.ip().is_loopback() {
            return Err("cet agent n'écoute que sur sa propre machine : un enfant distant ne pourrait pas le joindre (réglage `listen`)".into());
        }
        let host = match (&self.advertise, listen.ip().is_unspecified()) {
            (Some(host), _) => host.clone(),
            (None, false) => listen.ip().to_string(),
            (None, true) => self.host.ips.first().cloned().ok_or("adresse de cette machine inconnue : réglage `advertise`")?,
        };
        Ok(if host.contains(':') && !host.starts_with('[') { format!("[{host}]:{port}") } else { format!("{host}:{port}") })
    }

    pub fn set_status(&self, status: Status) {
        let changed = {
            let mut current = self.status.lock().unwrap();
            let changed = *current != status;
            *current = status;
            changed
        };
        if changed {
            self.tree_dirty.notify_one();
        }
    }

    /// Ajoute une ligne au journal de la grappe.
    pub fn emit(&self, kind: &str, text: impl Into<String>) {
        let text: String = text.into();
        let text = if text.chars().count() > 4000 {
            format!("{}… [tronqué]", text.chars().take(4000).collect::<String>())
        } else {
            text
        };
        self.record(ActivityEvent {
            id: 0,
            agent_id: self.id.clone(),
            agent_name: self.name.clone(),
            ts_ms: now_ms(),
            kind: kind.to_string(),
            text,
        });
    }

    /// Inscrit un événement (le sien ou celui d'un descendant) : au journal chez le maître, vers le parent sinon.
    pub fn record(&self, event: ActivityEvent) {
        if let Some(log) = &self.activity {
            crate::audit::notebook(&self.store, &event);
            crate::staffing::file(self, &event);
            if event.agent_id != self.id {
                crate::staffing::audit_drill_watch(self, &event);
                self.store.ledger_event(&event.agent_id, &event.kind, &event.text, event.ts_ms as i64, |role| self.role_version(role));
            }
            log.push(event);
        } else if let Some(uplink) = &self.uplink {
            uplink.send_reliable(Msg::Activity { event });
        }
    }

    /// The master counts each call it sends to a provider, per day and alias, for the assistant
    /// to read (`GET /api/spend`). `None`: the call failed; it counts as a call, with no tokens.
    fn count_spend(&self, providers: &Providers, alias: &str, usage: Option<&crate::model::Usage>) {
        let info = providers.catalog().into_iter().find(|m| m.alias == alias);
        let (provider, model, nature) = info.map(|m| (m.provider, m.model, m.nature)).unwrap_or_default();
        let usage = usage.cloned();
        let line = crate::store::SpendLine {
            alias: crate::clean(alias, 80, false),
            provider,
            model,
            nature,
            calls: 1,
            failed: u64::from(usage.is_none()),
            input: usage.as_ref().map_or(0, |u| u.input),
            output: usage.as_ref().map_or(0, |u| u.output),
            cache_read: usage.as_ref().map_or(0, |u| u.cache_read),
            cache_write: usage.as_ref().map_or(0, |u| u.cache_write),
        };
        self.store.spend_add(crate::now_ms() / 86_400_000, &line);
    }

    /// Appelle un modèle : directement chez le maître, en remontant par le parent sinon.
    pub async fn complete(&self, origin: &str, request: ModelRequest) -> Result<ModelResponse, String> {
        self.check_images(&request)?;
        match (&self.providers, &self.uplink) {
            (Some(providers), _) => {
                // a route, or the model itself: the first one allowed, under its daily caps, answers
                let Some((routed, candidates)) = providers.candidates(&request.model) else {
                    return Err(format!("modèle inconnu : « {} »", crate::clean(&request.model, 80, false)));
                };
                let today = self.store.spend(crate::now_ms() / 86_400_000);
                let mut passed = Vec::new();
                let mut failed = false;
                for (alias, limits) in candidates {
                    let rest_until = self.resting.lock().unwrap().get(&alias).copied().unwrap_or(0);
                    if routed && rest_until > crate::now_ms() {
                        passed.push(format!("{alias}: failed a moment ago"));
                        continue;
                    }
                    if let Some(why) = crate::model::over_cap(&limits, today.iter().find(|(_, l)| l.alias == alias).map(|(_, l)| l)) {
                        passed.push(format!("{alias}: {why}"));
                        continue;
                    }
                    let mut call = request.clone();
                    call.model = alias.clone();
                    if routed {
                        // a provider's own copy of an earlier answer may come from another model of
                        // the route, in another API's format: only the plain content goes
                        call.messages.iter_mut().for_each(|m| m.raw = None);
                    }
                    let estimate = estimate(&call);
                    self.meter.lock().unwrap().reserve(self.caps.max_tokens, estimate, u32::MAX)?;
                    let result = providers.complete(origin, &call).await;
                    self.meter.lock().unwrap().settle(estimate, result.as_ref().ok().map(|r| r.usage.total()));
                    self.count_spend(providers, &alias, result.as_ref().ok().map(|r| &r.usage));
                    match result {
                        Ok(response) => {
                            if routed && (!passed.is_empty() || failed) {
                                self.emit("message", format!("route {} answered by {alias} (passed: {})", crate::clean(&request.model, 40, false), passed.join("; ")));
                            }
                            return Ok(response);
                        }
                        // le détail d'une erreur de fournisseur reste chez le maître
                        Err(e) => {
                            self.emit("error", format!("appel du modèle {alias} pour {} : {e:#}", crate::clean(origin, 64, false)));
                            passed.push(format!("{alias}: failed"));
                            // a route passes it over for a minute rather than failing on it at each call
                            self.resting.lock().unwrap().insert(alias.clone(), crate::now_ms() + ROUTE_REST_MS);
                            failed = true;
                        }
                    }
                }
                Err(match (routed, failed) {
                    (_, true) => "le modèle n'a pas pu répondre (détail dans le journal du maître)".to_string(),
                    (false, false) => format!("daily cap reached for « {} »: {}", crate::clean(&request.model, 80, false), passed.join("; ")),
                    (true, false) if passed.is_empty() => format!("no model of the route « {} » may answer (Europe only?)", crate::clean(&request.model, 80, false)),
                    (true, false) => format!("every model of the route « {} » is at its daily cap: {}", crate::clean(&request.model, 80, false), passed.join("; ")),
                })
            }
            (None, Some(uplink)) => uplink.model_request(origin, request).await,
            (None, None) => Err("aucun accès aux modèles".into()),
        }
    }

    /// Les droits de l'agent tels qu'ils valent maintenant.
    pub fn rights(&self) -> Capabilities {
        let live = self.live.read().unwrap();
        let mut rights = self.caps.clone();
        rights.models.extend(live.models.iter().filter(|alias| !self.caps.models.contains(alias)).cloned());
        // un quota fixé par la configuration ne se change pas à chaud
        for (nature, calls) in &live.max_calls {
            rights.max_calls.entry(nature.clone()).or_insert(*calls);
        }
        rights
    }

    /// Le modèle avec lequel l'agent réfléchit ; vide : aucun encore.
    pub fn model(&self) -> String {
        self.model.read().unwrap().clone()
    }

    /// Chez le maître dont la configuration ne fixe pas le modèle : celui-ci le devient
    /// (vide : plus aucun). À l'appelant de vérifier qu'il est dans les droits et tient une conversation.
    pub fn set_model(&self, alias: &str) {
        if !self.model_fixed {
            *self.model.write().unwrap() = alias.to_string();
            self.tree_dirty.notify_one();
        }
    }

    pub fn natures(&self) -> BTreeMap<String, String> {
        self.nature_table.read().unwrap().clone()
    }

    /// Chez le maître : un modèle activé pendant qu'il tourne entre dans ses droits.
    pub fn grant_model(&self, alias: &str, nature: &str) {
        self.nature_table.write().unwrap().insert(alias.to_string(), nature.to_string());
        let mut live = self.live.write().unwrap();
        if !live.models.iter().any(|a| a == alias) {
            live.models.push(alias.to_string());
        }
        drop(live);
        self.tree_dirty.notify_one();
    }

    /// Chez le maître : un modèle désactivé sort de ses droits.
    pub fn revoke_model(&self, alias: &str) {
        self.live.write().unwrap().models.retain(|a| a != alias);
        self.nature_table.write().unwrap().remove(alias);
        self.tree_dirty.notify_one();
    }

    /// Chez le maître : le nombre d'appels permis pour une nature de service.
    pub fn set_calls(&self, nature: &str, calls: u64) {
        self.live.write().unwrap().max_calls.insert(nature.to_string(), calls);
        self.tree_dirty.notify_one();
    }

    /// La configuration fixe-t-elle déjà le nombre d'appels de cette nature ?
    pub fn calls_fixed(&self, nature: &str) -> bool {
        self.caps.max_calls.contains_key(nature)
    }

    /// Chez le maître : plus aucun appel accordé à chaud pour cette nature.
    pub fn clear_calls(&self, nature: &str) {
        self.live.write().unwrap().max_calls.remove(nature);
        self.tree_dirty.notify_one();
    }

    /// Appelle un modèle de service : directement chez le maître, en remontant par le parent
    /// sinon. Le droit, la taille et le quota de cet agent (descendance comprise) sont vérifiés
    /// ici, à chaque niveau. Un appel parti chez le fournisseur est compté, abouti ou non.
    pub async fn service(&self, origin: &str, request: ServiceRequest) -> Result<ServiceResponse, ServiceFail> {
        let rights = self.rights();
        if !rights.models.contains(&request.model) {
            return Err("modèle non autorisé pour cet agent".into());
        }
        request.input.validate()?;
        let nature = request.input.nature().as_str();
        self.meter.lock().unwrap().reserve_call(&rights.max_calls, nature, u64::MAX)?;
        let result = match (&self.providers, &self.uplink) {
            (Some(providers), _) => providers.service(&request).await.inspect(|_| self.count_spend(providers, &request.model, Some(&Default::default()))).map_err(|e| match e {
                ServiceError::Refused(reason) => ServiceFail::refused(reason),
                // le détail d'une erreur de fournisseur reste chez le maître
                ServiceError::Provider(e) => {
                    self.count_spend(providers, &request.model, None);
                    self.emit("error", format!("appel du modèle « {} » pour {} : {e:#}", crate::clean(&request.model, 80, false), crate::clean(origin, 64, false)));
                    ServiceFail { reason: "le modèle n'a pas pu répondre (détail dans le journal du maître) ; l'appel est compté".to_string(), spent: true }
                }
            }),
            (None, Some(uplink)) => uplink.service_request(origin, request).await,
            (None, None) => Err("aucun accès aux modèles".into()),
        };
        let spent = result.as_ref().map_or_else(|fail| fail.spent, |_| true);
        self.meter.lock().unwrap().settle_call(nature, spent);
        self.tree_dirty.notify_one();
        result
    }

    /// The secrets a command of this agent receives for one run. Anything that goes wrong
    /// leaves the command without them: it runs, and says itself what it lacks.
    pub async fn secrets_for(&self, rule: &crate::policy::ExecRule) -> Vec<crate::secrets::Given> {
        use crate::secrets::{Ask, SecretAsk};
        let result: Result<Vec<crate::secrets::Given>, String> = async {
            if let Some(vault) = &self.vault {
                return Ok(self.vault_values(vault, rule, None, crate::projects::Instead::default()));
            }
            let uplink = self.uplink.as_ref().ok_or("no parent to ask")?;
            let ask = Ask::new()?;
            let request = SecretAsk { origin: self.id.clone(), role: None, remote: false, program: rule.program.clone(), variables: rule.secrets.clone(), key: ask.public.clone() };
            let binding = request.binding();
            let sealed = uplink.secret_request(request).await?;
            ask.open(&binding, &sealed)
        }
        .await;
        match result {
            Ok(given) => declared(rule, given),
            Err(reason) => {
                self.emit("error", format!("secrets of {}: {}", rule.program.display(), crate::clean(&reason, 300, false)));
                Vec::new()
            }
        }
    }

    fn vault_values(&self, vault: &crate::secrets::Vault, rule: &crate::policy::ExecRule, role: Option<&str>, instead: crate::projects::Instead<'_>) -> Vec<crate::secrets::Given> {
        self.resolved(vault, &crate::secrets::Asker { agent: &self.id, role, remote: false }, &rule.program, &rule.secrets, instead)
    }

    /// What the vault gives, with the projects a person opened or closed since (`projects.rs`) and the git tokens they gave (`tokens.rs`), or `instead` of those kept.
    fn resolved(&self, vault: &crate::secrets::Vault, asker: &crate::secrets::Asker, program: &std::path::Path, variables: &[String], instead: crate::projects::Instead<'_>) -> Vec<crate::secrets::Given> {
        let (mut given, mut notes) = vault.resolve(asker, program, variables);
        // the tokens first: they are laid by the operator's own list
        notes.extend(crate::tokens::complete(&self.state_dir, &mut given, instead.tokens));
        notes.extend(crate::projects::complete(&self.state_dir, &mut given, instead.choices));
        notes.into_iter().for_each(|note| self.emit("secret", note));
        given
    }

    /// The same for a command the master runs in the place of an agent of `role`, as a person asked through the API: what
    /// the operator tied to the command for that role. Nothing anywhere but at the master.
    pub fn secrets_as(&self, rule: &crate::policy::ExecRule, role: &str, instead: crate::projects::Instead<'_>) -> Vec<crate::secrets::Given> {
        self.vault.as_ref().map(|vault| declared(rule, self.vault_values(vault, rule, Some(role), instead))).unwrap_or_default()
    }

    /// Asks a person to approve a run of this agent's (D9): the master records it and waits;
    /// any other agent asks its parent. `Ok` only on a person's yes.
    pub async fn approval(self: &Arc<Self>, ask: crate::approvals::Ask) -> Result<(), String> {
        match &self.uplink {
            None => crate::approvals::wait(self, ask, "master".into()).await,
            Some(uplink) => uplink.approval_request(ask.bounded(), String::new()).await,
        }
    }

    /// A child's request for an approval: checked against the child's own rights, then passed
    /// up with the name of the child it came through. No agent answers for a person.
    pub async fn approval_for_child(self: &Arc<Self>, child_id: &str, ask: crate::approvals::Ask, via: &str) -> Result<(), String> {
        let name = {
            let children = self.children.lock().unwrap();
            let child = children.get(child_id).ok_or("unknown child")?;
            if child.stopped {
                return Err("agent stopped".into());
            }
            // only a command this branch holds, and holds under approval, can be asked for
            if !child.caps.exec.iter().any(|rule| rule.approval && rule.program.to_str() == Some(ask.program.as_str())) {
                return Err("this agent holds no command under approval by that name".into());
            }
            child.name.clone()
        };
        if !ask.faithful() {
            return Err("this run cannot be shown to a person as it is: refused".into());
        }
        let via = if via.is_empty() { crate::clean(&name, 80, false) } else { format!("{} > {}", crate::clean(&name, 80, false), crate::clean(via, 300, false)) };
        {
            let mut waits = self.approval_waits.lock().unwrap();
            let count = waits.entry(child_id.to_string()).or_default();
            if *count >= crate::approvals::MAX_PER_CHILD {
                return Err(format!("{} approvals from this branch are already waiting: try again later", crate::approvals::MAX_PER_CHILD));
            }
            *count += 1;
        }
        let program = ask.program.clone();
        let result = match &self.uplink {
            None => crate::approvals::wait(self, ask, via).await.inspect(|()| self.grants.lock().unwrap().add(child_id, &program)),
            Some(uplink) => uplink.approval_request(ask, via).await,
        };
        let mut waits = self.approval_waits.lock().unwrap();
        if let Some(count) = waits.get_mut(child_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                waits.remove(child_id);
            }
        }
        result
    }

    /// The roles this agent may create agents of: the packs' ones, and at the master the team's (decision 70).
    /// The version of a role as offered now (a team role's version, or its pack's), for the role ledger.
    pub fn role_version(&self, role: &str) -> String {
        if let Some(r) = self.team_roles.read().unwrap().roles.get(role) {
            return r.version.clone();
        }
        self.pack_roles.get(role).map(|r| r.version.clone()).unwrap_or_default()
    }

    pub fn all_roles(&self) -> BTreeMap<String, crate::pack::InstalledRole> {
        let mut roles = self.pack_roles.clone();
        roles.extend(self.team_roles.read().unwrap().roles.iter().map(|(k, v)| (k.clone(), v.clone())));
        roles
    }

    /// Answers a request for secrets: the master from its vault, sealed for the asker; any
    /// other agent by passing it up.
    pub async fn secret(&self, ask: crate::secrets::SecretAsk) -> Result<String, String> {
        match (&self.vault, &self.uplink) {
            (Some(vault), _) => {
                let role = ask.role.as_deref().ok_or("no role")?;
                // a team role (decision 70) asks as the installed role it starts from, for the commands it shares with it
                let template = self.team_roles.read().unwrap().from.get(role).cloned();
                let role = match template {
                    Some(from) if self.pack_roles.get(&from).is_some_and(|t| t.exec.iter().any(|r| r.program == ask.program)) => from,
                    _ => role.to_string(),
                };
                let asker = crate::secrets::Asker { agent: &ask.origin, role: Some(&role), remote: ask.remote };
                let given = self.resolved(vault, &asker, &ask.program, &ask.variables, crate::projects::Instead::default());
                crate::secrets::seal(&ask.binding(), &ask.key, &given)
            }
            (None, Some(uplink)) => uplink.secret_request(ask).await,
            (None, None) => Err("no vault".into()),
        }
    }

    /// The request of a child, or one it relays: checked against what this parent gave the
    /// child, and stamped with what this parent knows (the role, another machine).
    pub async fn secret_for_child(&self, child_id: &str, mut ask: crate::secrets::SecretAsk) -> Result<String, String> {
        ask.origin = crate::clean(&ask.origin, 64, false);
        let plain = |text: &str, max: usize| text.len() <= max && crate::clean(text, max, false) == text;
        if ask.variables.len() > crate::pack::MAX_VARIABLES || ask.key.len() != 64 || ask.variables.iter().any(|v| !plain(v, 64)) || ask.role.as_deref().is_some_and(|role| !plain(role, 80)) || ask.program.as_os_str().len() > 1024 {
            return Err("request refused".into());
        }
        // a command that needs a secret runs a few times a minute at most
        {
            let mut rate = self.secret_rate.lock().unwrap();
            let slot = rate.entry(child_id.to_string()).or_insert((Instant::now(), 0));
            if slot.0.elapsed() > Duration::from_secs(60) {
                *slot = (Instant::now(), 0);
            }
            slot.1 += 1;
            if slot.1 > 60 {
                return Err("too many requests for secrets: wait a minute".into());
            }
        }
        {
            let children = self.children.lock().unwrap();
            let child = children.get(child_id).ok_or("unknown child")?;
            if child.stopped {
                return Err("agent stopped".into());
            }
            // nothing below a child holds more than the child: its own rule must carry these secrets
            let mut rules = child.caps.exec.iter().filter(|rule| rule.program == ask.program && ask.variables.iter().all(|v| rule.secrets.contains(v))).peekable();
            if rules.peek().is_none() {
                return Err("this agent does not hold a command that accepts these secrets".into());
            }
            // a command under approval gets its secrets for a run the master itself saw approved: the word of the
            // process that asks, or of one it came through, is not enough
            if self.vault.is_some() && rules.all(|rule| rule.approval) && !ask.program.to_str().is_some_and(|program| self.grants.lock().unwrap().take(child_id, program)) {
                return Err("this command runs only once a person approved it, and no approval of this run was given".into());
            }
            if ask.origin == child_id {
                ask.role = Some(child.role.clone());
                ask.remote = false;
            } else {
                // relayed: the child must be able to have created that agent, with that role
                let role = ask.role.as_deref().ok_or("request refused")?;
                // (its tree is what it reports, and arrives later than its agents: not a proof either way)
                if child.caps.spawn.is_none() || !crate::pack::roles_for_child(&self.all_roles(), &child.caps).contains_key(role) {
                    return Err("request refused: not an agent this child could have created with that role".into());
                }
            }
            ask.remote |= child.target.as_ref().is_some_and(|target| target.kind != "docker");
        }
        // and this agent must still hold it itself
        if !self.caps.exec.iter().any(|rule| rule.program == ask.program && ask.variables.iter().all(|v| rule.secrets.contains(v))) {
            return Err("this agent does not hold a command that accepts these secrets".into());
        }
        self.secret(ask).await
    }

    /// Traite l'appel de service d'un enfant, après avoir vérifié qu'il y a droit.
    pub async fn service_for_child(&self, child_id: &str, origin: &str, request: ServiceRequest) -> Result<ServiceResponse, ServiceFail> {
        let nature = request.input.nature().as_str();
        // un modèle retiré du parent depuis la création de l'enfant ne lui sert plus
        if !self.rights().models.contains(&request.model) {
            return Err("modèle non autorisé pour cet agent".into());
        }
        {
            let mut children = self.children.lock().unwrap();
            let child = children.get_mut(child_id).ok_or("enfant inconnu")?;
            if child.stopped {
                return Err("agent arrêté".into());
            }
            if !child.caps.models.contains(&request.model) {
                return Err("modèle non autorisé pour cet agent".into());
            }
            request.input.validate()?;
            child.meter.reserve_call(&child.caps.max_calls, nature, MAX_PARALLEL_SERVICES)?;
        }
        let result = self.service(origin, request).await;
        let spent = result.as_ref().map_or_else(|fail| fail.spent, |_| true);
        if let Some(child) = self.children.lock().unwrap().get_mut(child_id) {
            child.meter.settle_call(nature, spent);
        }
        self.tree_dirty.notify_one();
        result
    }

    /// Les images jointes à une demande : peu nombreuses, de taille bornée, d'un format connu,
    /// et pour un modèle qui lit les images. Revérifié à chaque niveau : un enfant peut forger
    /// sa demande.
    fn check_images(&self, request: &ModelRequest) -> Result<(), String> {
        let mut images = 0;
        for block in request.messages.iter().flat_map(|m| &m.content) {
            let Block::Image { media_type, data } = block else { continue };
            images += 1;
            if images > MAX_IMAGES {
                return Err(format!("trop d'images jointes (maximum {MAX_IMAGES})"));
            }
            if !matches!(media_type.as_str(), "image/png" | "image/jpeg" | "image/webp" | "image/gif") {
                return Err("image jointe d'un format non reconnu".into());
            }
            let plain = data.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
            if data.is_empty() || data.len() > MAX_IMAGE_B64 || !plain {
                return Err("image jointe illisible ou trop grosse (maximum 4 Mo)".into());
            }
        }
        if images > 0 && self.natures().get(&request.model).is_none_or(|nature| nature != "vision") {
            return Err("ce modèle ne lit pas les images".into());
        }
        Ok(())
    }

    /// Traite l'appel de modèle d'un enfant, après avoir vérifié qu'il y a droit.
    pub async fn complete_for_child(
        &self,
        child_id: &str,
        origin: &str,
        request: ModelRequest,
    ) -> Result<ModelResponse, String> {
        let estimate = estimate(&request);
        if !self.rights().models.contains(&request.model) {
            return Err("modèle non autorisé pour cet agent".into());
        }
        {
            let mut children = self.children.lock().unwrap();
            let child = children.get_mut(child_id).ok_or("enfant inconnu")?;
            if child.stopped {
                return Err("agent arrêté".into());
            }
            if !child.caps.models.contains(&request.model) {
                return Err("modèle non autorisé pour cet agent".into());
            }
            child.meter.reserve(child.caps.max_tokens, estimate, MAX_PARALLEL_CALLS)?;
        }
        // ce qu'un enfant dit de l'origine n'est pas cru : à chaque niveau, elle est liée à l'enfant
        // reconnu par le lien. Une session de modèle tenue par agent ne peut donc pas être prise
        // par un autre agent, même de la même branche.
        let origin = chained(child_id, origin);
        let result = self.complete(&origin, request).await;
        if let Some(child) = self.children.lock().unwrap().get_mut(child_id) {
            child.meter.settle(estimate, result.as_ref().ok().map(|r| r.usage.total()));
        }
        self.tree_dirty.notify_one();
        result
    }

    /// Puts a question about its files to a child and waits for the answer. Not asked twice: a
    /// link that drops fails the transfer, which the agent may start again.
    pub async fn file_request(&self, child_id: &str, build: impl FnOnce(String) -> Msg) -> Result<FileAnswer, String> {
        self.pending_files.ask(self, child_id, FILE_TIMEOUT, build).await
    }

    /// Is an answer about files awaited from this child, under this request?
    pub fn file_awaited(&self, child_id: &str, request_id: &str) -> bool {
        self.pending_files.awaited(child_id, request_id)
    }

    /// The answer of a child about its files. Only the child that was asked may give it.
    pub fn file_answer(&self, child_id: &str, request_id: &str, answer: Result<FileAnswer, String>) {
        self.pending_files.answer(child_id, request_id, answer);
    }

    /// Envoie un message à un enfant. `reliable` : il sera renvoyé après une coupure.
    pub fn send_child(&self, child_id: &str, msg: Msg, reliable: bool) -> Result<(), String> {
        let mut children = self.children.lock().unwrap();
        let child = children.get_mut(child_id).ok_or("enfant inconnu")?;
        if child.stopped {
            return Err(format!("l'agent {} est arrêté", child.name));
        }
        if matches!(msg, Msg::Instruction { .. } | Msg::InstructDescendant { .. }) {
            child.mission_open = true;
            child.reports = 0;
        }
        let frame = if reliable { child.outbox.push(msg) } else { Frame { seq: None, msg } };
        if let Some((_, conn)) = &child.conn {
            let _ = conn.send(frame);
        }
        Ok(())
    }

    /// Retrouve un enfant direct par son identifiant ou son nom. Un enfant en vie passe
    /// avant un ancien enfant arrêté du même nom.
    pub fn child_id(&self, id_or_name: &str) -> Option<String> {
        let children = self.children.lock().unwrap();
        let named = |c: &&ChildRec| c.id == id_or_name || c.name == id_or_name;
        children
            .values()
            .filter(|c| !c.stopped)
            .find(named)
            .or_else(|| children.values().find(named))
            .map(|c| c.id.clone())
    }

    /// Arrête un agent de la descendance. L'ordre descend de parent en enfant.
    pub fn stop_descendant(&self, target: &str) -> Result<(), String> {
        let via = {
            let children = self.children.lock().unwrap();
            children
                .values()
                .find(|c| !c.stopped && c.subtree.contains(target))
                .map(|c| c.id.clone())
                .ok_or("agent introuvable ou déjà arrêté")?
        };
        if via == target {
            // un arrêt demandé vaut pour de bon : l'agent ne sera pas recréé au redémarrage
            self.store.permanent_delete(&via);
            self.stop_child(&via, "arrêt demandé");
            Ok(())
        } else {
            self.send_child(&via, Msg::StopDescendant { target: target.to_string() }, true)
        }
    }

    /// Arrête un enfant direct : ordre d'extinction, puis fin du process après un court délai.
    pub fn stop_child(&self, child_id: &str, reason: &str) {
        if self.providers.is_some() {
            crate::model::cli::forget_branch(child_id);
        }
        let (name, mut process, target) = {
            let mut children = self.children.lock().unwrap();
            let Some(child) = children.get_mut(child_id) else { return };
            if child.stopped {
                return;
            }
            if let Some((_, conn)) = &child.conn {
                let _ = conn.send(Frame { seq: None, msg: Msg::Shutdown { reason: reason.to_string() } });
            }
            child.stopped = true;
            child.conn = None;
            (child.name.clone(), child.process.take(), child.target.clone())
        };
        self.emit("status", format!("agent {name} arrêté : {reason}"));
        self.tree_dirty.notify_one();
        let id = child_id.to_string();
        tokio::spawn(async move {
            // le temps pour lui d'éteindre sa propre descendance
            if let Some(mut child) = process.take() {
                if tokio::time::timeout(Duration::from_secs(5), child.wait()).await.is_err() {
                    let _ = child.kill().await;
                }
            } else if target.is_some() {
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
            // déployé ailleurs : il est aussi désinstallé
            if let Some(target) = target {
                if let Err(e) = crate::spawn::uninstall(&target, &id).await {
                    eprintln!("désinstallation de {id} : {e}");
                }
            }
        });
    }

    pub fn live_children(&self) -> usize {
        self.children.lock().unwrap().values().filter(|c| !c.stopped).count()
    }

    /// Des enfants en vie dont on attend encore le compte rendu ?
    pub fn awaiting_children(&self) -> bool {
        self.children.lock().unwrap().values().any(|c| !c.stopped && c.mission_open)
    }

    /// Les enfants en vie dont on attend encore le compte rendu, par leur nom.
    pub fn busy_children(&self) -> Vec<String> {
        let mut names: Vec<String> = self.children.lock().unwrap().values().filter(|c| !c.stopped && c.mission_open).map(|c| c.name.clone()).collect();
        names.sort();
        names
    }

    /// Éteint toute la descendance, puis ce process.
    pub async fn terminate(&self, reason: &str, code: i32) -> ! {
        eprintln!("[{}] extinction : {reason}", self.name);
        let ids: Vec<String> = self.children.lock().unwrap().keys().cloned().collect();
        for id in &ids {
            let _ = self.send_child(id, Msg::Shutdown { reason: reason.to_string() }, false);
        }
        if !ids.is_empty() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let (processes, deployed): (Vec<tokio::process::Child>, Vec<(String, Target)>) = {
            let mut children = self.children.lock().unwrap();
            let deployed = children.iter().filter_map(|(id, c)| Some((id.clone(), c.target.clone()?))).collect();
            (children.values_mut().filter_map(|c| c.process.take()).collect(), deployed)
        };
        // les agents déployés ailleurs sont désinstallés, sans que cela puisse retenir l'extinction
        futures_util::future::join_all(deployed.iter().map(|(id, target)| async move {
            match tokio::time::timeout(Duration::from_secs(15), crate::spawn::uninstall(target, id)).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => eprintln!("désinstallation de {id} : {e}"),
                Err(_) => eprintln!("désinstallation de {id} : cible injoignable"),
            }
        }))
        .await;
        for mut process in processes {
            let _ = process.start_kill();
        }
        // rien de ce que l'agent a lancé ne lui survit
        for group in std::mem::take(&mut *self.running.lock().unwrap()) {
            crate::os::kill_group(group);
        }
        std::process::exit(code);
    }
}

/// Of what was given for a run, only what the rule declares, as a secret or as a setting.
fn declared(rule: &crate::policy::ExecRule, given: Vec<crate::secrets::Given>) -> Vec<crate::secrets::Given> {
    given.into_iter().filter(|g| if g.secret { rule.secrets.contains(&g.name) } else { rule.env.contains(&g.name) && crate::pack::variable_shape_ok(&g.name) }).collect()
}
