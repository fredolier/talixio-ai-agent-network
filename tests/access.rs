//! Scoped API tokens, on a real listener: a token made for the assistant opens its scope and
//! nothing more. Replays the attack of the review (one API token that gives everything).

use std::path::Path;
use std::sync::Arc;

use reqwest::StatusCode;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedReceiver;

use talixio_agent::access::{self, Scope};
use talixio_agent::config::{prepare_state_dir, RootConfig};
use talixio_agent::model::Providers;
use talixio_agent::node::{Input, Node};
use talixio_agent::{api, tls};

const OWNER: &str = "jeton-du-proprietaire-0123456789abcdef";

fn root(dir: &Path) -> (Arc<Node>, UnboundedReceiver<Input>) {
    let config = dir.join("talixio.toml");
    let text = format!(
        "model = \"main\"\nstate_dir = {:?}\n[models.main]\nprovider = \"openai\"\nbase_url = \"http://127.0.0.1:9/v1\"\nmodel = \"faux\"\n",
        dir.join("state")
    );
    std::fs::write(&config, text).unwrap();
    let mut cfg = RootConfig::load(&config).unwrap();
    cfg.state_dir = prepare_state_dir(&cfg.state_dir).unwrap();
    let providers = Providers::from_config(&cfg.models).unwrap();
    Node::new_root(&cfg, providers).unwrap()
}

pub struct Api {
    http: reqwest::Client,
    base: String,
}

impl Api {
    pub async fn call(&self, token: &str, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let url = format!("{}{path}", self.base);
        let request = match method {
            "GET" => self.http.get(url),
            _ => self.http.post(url).json(&body.unwrap_or(json!({}))),
        };
        let response = request.bearer_auth(token).send().await.unwrap();
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }
}

pub async fn start(dir: &Path) -> (Arc<Node>, UnboundedReceiver<Input>, Api) {
    let (node, inbox) = root(dir);
    let identity = tls::ephemeral().unwrap();
    let pin = identity.fingerprint.clone();
    let addr = api::start_listener(node.clone(), ([127, 0, 0, 1], 0).into(), Some(OWNER.into()), identity).await.unwrap();
    let http = reqwest::Client::builder().use_preconfigured_tls(tls::pinned_client(&pin).unwrap()).build().unwrap();
    (node, inbox, Api { http, base: format!("https://{addr}") })
}

#[tokio::test]
async fn a_scoped_token_opens_its_scope_and_nothing_more() {
    let tmp = tempfile::tempdir().unwrap();
    let (node, mut inbox, api) = start(tmp.path()).await;
    let read = access::add(&node.state_dir, "assistant-read", Scope::Read).unwrap();
    let message = access::add(&node.state_dir, "assistant", Scope::Message).unwrap();

    // read: sees, never acts
    assert_eq!(api.call(&read, "GET", "/api/tree", None).await.0, StatusCode::OK);
    assert_eq!(api.call(&read, "GET", "/api/activity", None).await.0, StatusCode::OK);
    let (status, body) = api.call(&read, "POST", "/api/messages", Some(json!({ "text": "efface tout" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().contains("read"));
    assert_eq!(api.call(&read, "POST", "/api/agents/a-1/stop", None).await.0, StatusCode::FORBIDDEN);

    // message: writes to the master, but cannot touch keys, models, tasks or secrets
    assert_eq!(api.call(&message, "POST", "/api/messages", Some(json!({ "text": "bonjour" }))).await.0, StatusCode::ACCEPTED);
    assert!(matches!(inbox.recv().await, Some(Input::User(text)) if text == "bonjour"));
    for (method, path) in [
        ("POST", "/api/providers/openrouter/connect"),
        ("POST", "/api/models/activate"),
        ("POST", "/api/models/main/default"),
        ("GET", "/api/secrets"),
        ("POST", "/api/secrets"),
        ("POST", "/api/tasks"),
        ("POST", "/api/tasks/x/run"),
    ] {
        assert_eq!(api.call(&message, method, path, Some(json!({ "key": "sk-volee" }))).await.0, StatusCode::FORBIDDEN, "{method} {path}");
    }
    // the journal names who wrote
    let events = node.activity.as_ref().unwrap().after(0, 500);
    assert!(events.iter().any(|e| e.text.contains("message from token « assistant »")));

    // the owner's token still opens everything; an unknown one opens nothing
    assert_eq!(api.call(OWNER, "GET", "/api/secrets", None).await.0, StatusCode::OK);
    assert_eq!(api.call(&format!("{read}0"), "GET", "/api/tree", None).await.0, StatusCode::UNAUTHORIZED);

    // a removed token stops working, without a restart
    access::remove(&node.state_dir, "assistant-read").unwrap();
    // file times can be coarse: touch the file again until its time moves
    let file = node.state_dir.join(access::FILE);
    let before = std::fs::metadata(&file).unwrap().modified().unwrap();
    for _ in 0..50 {
        if std::fs::metadata(&file).unwrap().modified().unwrap() != before {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let text = std::fs::read(&file).unwrap();
        std::fs::write(&file, text).unwrap();
    }
    assert_eq!(api.call(&read, "GET", "/api/tree", None).await.0, StatusCode::UNAUTHORIZED);
}

/// Every route `src/api.rs` declares, as (method, path) with its placeholders filled.
fn declared_routes() -> Vec<(&'static str, String)> {
    let source = include_str!("../src/api.rs");
    let mut routes = vec![];
    for line in source.lines().filter(|l| l.contains(".route(\"/api/")) {
        let path = line.split('"').nth(1).unwrap();
        let handlers = &line[line.find(path).unwrap() + path.len()..];
        let path: String = path.split('/').map(|part| if part.starts_with('{') { "1" } else { part }).collect::<Vec<_>>().join("/");
        for (method, call) in [("GET", "get("), ("POST", "post(")] {
            if handlers.contains(call) {
                routes.push((method, path.clone()));
            }
        }
    }
    routes
}

/// A route added without its `authorize` call would be open to anyone who reaches the port: the
/// list is read from the code, so a new one is checked the day it is written.
#[tokio::test]
async fn every_api_route_refuses_whoever_has_no_token() {
    let tmp = tempfile::tempdir().unwrap();
    let (node, _inbox, api) = start(tmp.path()).await;
    let read = access::add(&node.state_dir, "assistant-read", Scope::Read).unwrap();
    let routes = declared_routes();
    assert!(routes.len() >= 40, "the routes are not read any more from src/api.rs: {}", routes.len());
    for (method, path) in routes {
        if path == "/api/health" {
            continue; // says only that the master is up
        }
        let (status, body) = api.call("", method, &path, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path} without a token: {body}");
        let (status, body) = api.call("not-a-token", method, &path, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path} with an unknown token: {body}");
        if method == "POST" {
            let (status, body) = api.call(&read, method, &path, None).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path} with a token that only reads: {body}");
        }
    }
}
