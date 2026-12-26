//! The models that stop: a real master, its API, a fake provider and a fake inventory.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use talixio_agent::missions::date;

const TOKEN: &str = "jeton-de-test-0123456789";
const DAY: i64 = 86_400;

#[derive(Default)]
struct Fake {
    /// The models the provider was asked for.
    called: Mutex<Vec<String>>,
    /// What the inventory was sent: its key, and the body.
    sent: Mutex<Vec<(String, Value)>>,
    /// The inventory's findings; `None`: it does not answer.
    findings: Mutex<Option<Value>>,
    /// What the inventory was told about the master itself, and its answer.
    software: Mutex<Vec<(String, Value)>>,
    software_answer: Mutex<Option<StatusCode>>,
}

async fn complete(State(fake): State<Arc<Fake>>, Json(body): Json<Value>) -> Json<Value> {
    fake.called.lock().unwrap().push(body["model"].as_str().unwrap_or("").to_string());
    Json(json!({ "choices": [{ "message": { "role": "assistant", "content": "Bonjour." } }], "usage": { "prompt_tokens": 1, "completion_tokens": 1 } }))
}

async fn check(State(fake): State<Arc<Fake>>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let key = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    fake.sent.lock().unwrap().push((key, body));
    match fake.findings.lock().unwrap().clone() {
        Some(findings) => Json(json!({ "data": { "findings": findings } })).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn software(State(fake): State<Arc<Fake>>, headers: HeaderMap, Json(body): Json<Value>) -> StatusCode {
    let key = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    fake.software.lock().unwrap().push((key, body));
    fake.software_answer.lock().unwrap().unwrap_or(StatusCode::OK)
}

/// A day counted from today.
fn day(offset: i64) -> String {
    date((talixio_agent::now_ms() as i64 / 1000 / DAY + offset) as u64)
}

/// The inventory's line about a model that stops.
fn stops(model: &str, verdict: &str, ends: i64, to: &str, auto: bool) -> Value {
    json!({ "provider": "faux", "model": model, "verdict": verdict, "ends_on": day(ends), "usd": { "price_in": 0.5, "price_out": 2.5 },
        "replacement": { "model": to, "auto": auto, "switch_on": day(ends - 14), "usd": { "price_in": 0.4, "price_out": 2 }, "alternatives": [{ "model": "autre-1" }, { "model": "sens-1" }] } })
}

struct Fleet {
    _dir: tempfile::TempDir,
    config: std::path::PathBuf,
    state: std::path::PathBuf,
    port: u16,
    fake: Arc<Fake>,
    root: Option<tokio::process::Child>,
    http: reqwest::Client,
}

impl Fleet {
    /// `vieux` and `muet` stop; `[inventory]` holds the lines given, or is absent.
    async fn start(findings: Value, inventory: Option<&str>) -> Fleet {
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path().canonicalize().unwrap();
        let fake = Arc::new(Fake { findings: Mutex::new(Some(findings)), ..Default::default() });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let there = listener.local_addr().unwrap().port();
        let app = Router::new().route("/v1/chat/completions", post(complete)).route("/api/v1/models/check", post(check)).route("/api/v1/software", post(software)).with_state(fake.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let model = |id: &str, nature: &str, price: f64, more: &str| format!("[[model]]\nname = \"{id}\"\nid = \"{id}\"\nprovider = \"faux\"\nnature = \"{nature}\"\nrank = 5\nprice_in = 1.0\nprice_out = {price:?}\n{more}\n");
        let catalog = tmp.join("catalogue.toml");
        std::fs::write(&catalog, format!(
            "[[provider]]\nid = \"faux\"\nname = \"Faux\"\ncountry = \"France\"\neurope = false\ntrust = \"4\"\nkind = \"Essai\"\nbilling = \"usage\"\napis = [\"openai\"]\nendpoint = \"\"\nhosts = [\"127.0.0.1\"]\n{}{}{}{}{}",
            model("vieux-1", "LLM", 3.0, &format!("deprecated = true\nends = \"{}\"", day(9))), model("neuf-1", "LLM", 2.8, ""), model("autre-1", "LLM", 9.0, ""), model("sens-1", "Embedding", 1.0, ""), model("oeil-1", "Vision", 3.0, ""),
        )).unwrap();
        std::fs::write(tmp.join("inventory.key"), "tix_lecture\n").unwrap();
        let (state, config) = (tmp.join("state"), tmp.join("talixio.toml"));
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let inventory = inventory.map(|more| format!("[inventory]\nurl = \"http://127.0.0.1:{there}/\"\nkey_file = {:?}\n{more}\n", tmp.join("inventory.key"))).unwrap_or_default();
        std::fs::write(&config, format!(
            "model = \"main\"\nlisten = \"127.0.0.1:{port}\"\nstate_dir = {state:?}\ncatalog_file = {catalog:?}\n{inventory}\
             [models.main]\nprovider = \"openai\"\nbase_url = \"http://127.0.0.1:{there}/v1\"\nmodel = \"vieux-1\"\n",
        )).unwrap();
        let mut fleet = Fleet { _dir: dir, config, state, port, fake, root: None, http: reqwest::Client::new() };
        fleet.restart().await;
        fleet
    }

    async fn restart(&mut self) {
        if let Some(mut root) = self.root.take() {
            root.kill().await.unwrap();
        }
        let start = Instant::now();
        // the port is free while the master is down, and another test may take it: the master then ends, and gets another one
        while !self.answers(start).await {
            let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            let config = std::fs::read_to_string(&self.config).unwrap().replace(&format!("\"127.0.0.1:{}\"", self.port), &format!("\"127.0.0.1:{port}\""));
            std::fs::write(&self.config, config).unwrap();
            self.port = port;
        }
    }

    /// Starts the master: true once it answers, false when it ended instead.
    async fn answers(&mut self, start: Instant) -> bool {
        let _ = std::fs::remove_file(self.state.join("tls-fingerprint"));
        let log = self.config.with_extension("log");
        let mut root = spawn(&self.config, &log);
        loop {
            if let Ok(fingerprint) = std::fs::read_to_string(self.state.join("tls-fingerprint")) {
                self.http = reqwest::Client::builder().use_preconfigured_tls(talixio_agent::tls::pinned_client(&fingerprint).unwrap()).build().unwrap();
                if self.http.get(self.url("/api/health")).timeout(Duration::from_secs(2)).send().await.is_ok() {
                    self.root = Some(root);
                    return true;
                }
            }
            let ended = root.try_wait().unwrap();
            assert!(start.elapsed() < Duration::from_secs(20), "the master does not answer ({ended:?}): {}", std::fs::read_to_string(&log).unwrap_or_default());
            if ended.is_some() {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn url(&self, path: &str) -> String {
        format!("https://127.0.0.1:{}{path}", self.port)
    }

    async fn get(&self, path: &str) -> Value {
        self.http.get(self.url(path)).bearer_auth(TOKEN).send().await.unwrap().json().await.unwrap()
    }

    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let r = self.http.post(self.url(path)).bearer_auth(TOKEN).json(&body).send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }

    /// The model behind the alias `main`.
    async fn behind(&self) -> String {
        self.get("/api/models").await["models"][0]["model"].as_str().unwrap().to_string()
    }

    async fn journal(&self, text: &str) {
        let start = Instant::now();
        loop {
            let body = self.get("/api/activity?after=0&limit=5000").await;
            if body["events"].as_array().unwrap().iter().any(|e| e["text"].as_str().unwrap().contains(text)) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "never said: {text}\n{body:#}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn pending(&self) -> Value {
        let start = Instant::now();
        loop {
            let all = self.get("/api/approvals").await;
            if let Some(found) = all["approvals"].as_array().unwrap().iter().find(|a| a["state"] == "pending") {
                return found.clone();
            }
            assert!(start.elapsed() < Duration::from_secs(20), "nothing asked: {all:#}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

fn spawn(config: &Path, log: &Path) -> tokio::process::Child {
    tokio::process::Command::new(env!("CARGO_BIN_EXE_talixio-agent"))
        .args(["root", "--config", config.to_str().unwrap()])
        .env("TALIXIO_API_TOKEN", TOKEN)
        .stderr(std::fs::File::create(log).unwrap())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_equivalent_takes_the_place_and_the_person_can_go_back() {
    let mut fleet = Fleet::start(json!([stops("vieux-1", "retiring", 9, "neuf-1", true)]), Some("")).await;
    fleet.journal("model replaced: « vieux-1 »").await;
    assert_eq!(fleet.behind().await, "neuf-1");

    // only names, kinds and prices leave, with the key; nothing of the configuration
    let (key, body) = fleet.fake.sent.lock().unwrap()[0].clone();
    assert_eq!(key, "Bearer tix_lecture");
    assert_eq!(body.as_object().unwrap().len(), 1);
    for line in body["models"].as_array().unwrap() {
        assert!(line.as_object().unwrap().keys().all(|k| ["provider", "model", "kind", "price_in", "price_out", "used"].contains(&k.as_str())), "{line}");
    }

    // the one behind an alias is marked, the rest of the catalogue is not
    let used: Vec<&str> = body["models"].as_array().unwrap().iter().filter(|m| m["used"] == true).map(|m| m["model"].as_str().unwrap()).collect();
    assert_eq!(used, ["vieux-1"]);
    let (key, made_of) = fleet.fake.software.lock().unwrap()[0].clone();
    assert_eq!((key.as_str(), made_of.as_object().unwrap().len()), ("Bearer tix_lecture", 2));
    assert!(made_of["software"].as_array().unwrap().iter().any(|s| s["name"] == "tokio") && made_of["version"] == env!("CARGO_PKG_VERSION"));

    // the agents keep their alias, and the provider receives the new name
    let models = fleet.get("/api/models").await;
    assert_eq!((models["models"][0]["alias"].clone(), models["models"][0]["replaces"].clone()), (json!("main"), json!("vieux-1")));
    fleet.post("/api/messages", json!({ "text": "bonjour" })).await;
    let start = Instant::now();
    while fleet.fake.called.lock().unwrap().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(20), "the provider was not called");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(fleet.fake.called.lock().unwrap()[0], "neuf-1");
    let item = &models["succession"]["items"][0];
    assert_eq!((item["decided"]["by"].clone(), item["aliases"].clone()), (json!("auto"), json!(["main"])));
    // an embedding model is not a choice for a text model
    assert_eq!(item["choices"].as_array().unwrap().iter().map(|c| c["model"].as_str().unwrap()).collect::<Vec<_>>(), ["neuf-1", "autre-1"]);
    // the inventory's price is shown
    let old = models["catalog"].as_array().unwrap().iter().find(|m| m["id"] == "vieux-1").unwrap();
    assert_eq!((old["price_out"].clone(), old["ends"].clone()), (json!(2.5), json!(day(9))));

    // after a restart, and with the inventory out of reach, it is still replaced
    *fleet.fake.software_answer.lock().unwrap() = Some(StatusCode::FORBIDDEN);
    fleet.restart().await;
    fleet.journal("did not take the list of what the master is made of: it answered HTTP 403").await;
    *fleet.fake.findings.lock().unwrap() = None;
    fleet.restart().await;
    fleet.journal("its last answer stays in use").await;
    assert_eq!(fleet.behind().await, "neuf-1");

    // another choice, then back to the old one, which stays
    assert_eq!(fleet.post("/api/models/replace", json!({ "provider": "faux", "model": "vieux-1", "to": "autre-1" })).await.0, 200);
    assert_eq!(fleet.behind().await, "autre-1");
    assert_eq!(fleet.post("/api/models/replace", json!({ "provider": "faux", "model": "vieux-1" })).await.0, 200);
    assert_eq!(fleet.behind().await, "vieux-1");
    fleet.restart().await;
    assert_eq!(fleet.behind().await, "vieux-1");

    // what is not proposed is refused, and so is a caller without the token
    for to in ["sens-1", "inconnu-1", "../v1/admin", "oeil-1"] {
        assert_eq!(fleet.post("/api/models/replace", json!({ "provider": "faux", "model": "vieux-1", "to": to })).await.0, 400, "{to}");
    }
    let bare = fleet.http.post(fleet.url("/api/models/replace")).json(&json!({ "provider": "faux", "model": "vieux-1" })).send().await.unwrap();
    assert_eq!(bare.status(), 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_equivalent_the_person_is_asked() {
    let fleet = Fleet::start(json!([stops("vieux-1", "retiring", 9, "neuf-1", false)]), Some("")).await;
    let asked = fleet.pending().await;
    assert_eq!((asked["ask"]["program"].clone(), asked["ask"]["args"].clone()), (json!("replace-model"), json!(["vieux-1", "neuf-1"])));
    assert_eq!(fleet.behind().await, "vieux-1");
    let path = format!("/api/approvals/{}", asked["id"].as_str().unwrap());
    let (status, body) = fleet.post(&path, json!({ "decision": "approve" })).await;
    assert_eq!(status, 200, "{body}");
    fleet.journal("replaced by « neuf-1 » by « approval »").await;
    assert_eq!(fleet.behind().await, "neuf-1");
}

#[tokio::test(flavor = "multi_thread")]
async fn always_ask_and_a_no_keeps_the_model() {
    let mut fleet = Fleet::start(json!([stops("vieux-1", "retiring", 9, "neuf-1", true)]), Some("switch = \"ask\"")).await;
    let asked = fleet.pending().await;
    fleet.post(&format!("/api/approvals/{}", asked["id"].as_str().unwrap()), json!({ "decision": "refuse" })).await;
    fleet.journal("« vieux-1 » kept by").await;
    fleet.restart().await;
    let start = Instant::now();
    while fleet.fake.sent.lock().unwrap().len() < 2 || fleet.get("/api/models").await["succession"]["read_at"] == 0 {
        assert!(start.elapsed() < Duration::from_secs(20), "the inventory was not read again");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!((fleet.behind().await, fleet.get("/api/approvals").await["pending"].clone()), ("vieux-1".into(), json!(0)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_stopped_is_not_left_in_use() {
    let fleet = Fleet::start(json!([stops("vieux-1", "ended", -3, "neuf-1", false)]), Some("")).await;
    fleet.journal("has stopped and nobody had chosen").await;
    assert_eq!(fleet.behind().await, "neuf-1");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dearer_model_is_never_used_without_a_yes() {
    // stopped, called equivalent by the inventory, but at more than a quarter above the old price
    let mut line = stops("vieux-1", "ended", -3, "neuf-1", true);
    line["replacement"]["usd"] = json!({ "price_in": 0.5, "price_out": 3.2 });
    let fleet = Fleet::start(json!([line]), Some("")).await;
    fleet.journal("« vieux-1 » has stopped and nothing replaces it").await;
    let asked = fleet.pending().await;
    assert!(asked["ask"]["reason"].as_str().unwrap().contains("never used without your yes"), "{asked}");
    assert_eq!(fleet.behind().await, "vieux-1");
    assert_eq!(fleet.get("/api/models").await["succession"]["items"][0]["auto"], false, "the page does not announce it");
    fleet.post(&format!("/api/approvals/{}", asked["id"].as_str().unwrap()), json!({ "decision": "approve" })).await;
    fleet.journal("replaced by « neuf-1 » by « approval »").await;
    assert_eq!(fleet.behind().await, "neuf-1");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_inventory_is_not_believed_on_everything() {
    // equivalent by its word, but of another kind; a name that is not one; a provider and a model nobody asked about
    let findings = json!([
        stops("vieux-1", "ended", -3, "sens-1", true),
        { "provider": "ailleurs", "model": "vieux-1", "verdict": "ended", "replacement": { "model": "x", "auto": true } },
        stops("jamais-demande", "ended", -3, "neuf-1", true), 5, { "provider": 7 },
    ]);
    let fleet = Fleet::start(findings, Some("")).await;
    fleet.journal("nothing can take its place by itself").await;
    assert_eq!(fleet.behind().await, "vieux-1");
    // written after the journal's line: waited for
    let mut saved = Value::Null;
    for _ in 0..100 {
        if let Some(read) = std::fs::read_to_string(fleet.state.join("succession.json")).ok().and_then(|text| serde_json::from_str(&text).ok()) {
            saved = read;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(saved["found"].as_object().unwrap().keys().collect::<Vec<_>>(), ["faux/vieux-1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_inventory_the_catalogue_dates_serve_and_the_person_is_asked() {
    let fleet = Fleet::start(json!([]), None).await;
    let asked = fleet.pending().await;
    assert_eq!(asked["ask"]["args"], json!(["vieux-1", "neuf-1"]), "the closest in price");
    assert!(fleet.fake.sent.lock().unwrap().is_empty(), "nothing is sent");
    assert_eq!(fleet.behind().await, "vieux-1");
}
