//! Missions given through the API, and the spend the assistant reads: a real master (its agent
//! loop and its listener, in this process) and a fake model server.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{routing::post, Json, Router};
use reqwest::StatusCode;
use serde_json::{json, Value};

use talixio_agent::access::{self, Scope};
use talixio_agent::config::{prepare_state_dir, RootConfig};
use talixio_agent::model::Providers;
use talixio_agent::node::Node;
use talixio_agent::{agent, api, tls};

const OWNER: &str = "jeton-du-proprietaire-0123456789abcdef";

/// The fake master: given a mission, it closes it at once; a mission whose objective says
/// « long » it keeps open, to be stopped.
async fn fake_model(Json(body): Json<Value>) -> Json<Value> {
    let messages = body["messages"].as_array().unwrap();
    let last = messages.last().unwrap();
    let text = last["content"].as_str().unwrap_or("");
    let call = |name: &str, args: Value| {
        json!({ "role": "assistant", "content": null, "tool_calls": [
            { "id": "call_1", "type": "function", "function": { "name": name, "arguments": args.to_string() } }
        ] })
    };
    let message = match last["role"].as_str().unwrap() {
        "user" if text.contains("mission=\"m-") && !text.contains("long") => {
            let id = text.split("mission=\"").nth(1).unwrap().split('"').next().unwrap();
            call("finish_api_mission", json!({ "id": id, "outcome": "achieved", "summary": "Le compte est 42.", "evidence": "wc -l : 42" }))
        }
        "user" if text.contains("long") => json!({ "role": "assistant", "content": "Je commence ce long travail." }),
        _ => json!({ "role": "assistant", "content": "Fait." }),
    };
    Json(json!({ "choices": [{ "message": message }], "usage": { "prompt_tokens": 10, "completion_tokens": 5 } }))
}

struct Api {
    http: reqwest::Client,
    base: String,
}

impl Api {
    async fn call(&self, token: &str, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let url = format!("{}{path}", self.base);
        let request = match method {
            "GET" => self.http.get(url),
            _ => self.http.post(url).json(&body.unwrap_or(json!({}))),
        };
        let response = request.bearer_auth(token).send().await.unwrap();
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn wait_state(&self, id: &str, state: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let (_, mission) = self.call(OWNER, "GET", &format!("/api/missions/{id}"), None).await;
            if mission["state"] == state {
                return mission;
            }
            assert!(Instant::now() < deadline, "mission {id} never reached {state}: {mission}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

async fn start(dir: &std::path::Path) -> (Arc<Node>, Api) {
    let model = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_addr = model.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(model, Router::new().route("/v1/chat/completions", post(fake_model))).await.unwrap() });
    let config = dir.join("talixio.toml");
    let text = format!(
        "model = \"main\"\nstate_dir = {:?}\n[models.main]\nprovider = \"openai\"\nbase_url = \"http://{model_addr}/v1\"\nmodel = \"faux\"\n",
        dir.join("state")
    );
    std::fs::write(&config, text).unwrap();
    let mut cfg = RootConfig::load(&config).unwrap();
    cfg.state_dir = prepare_state_dir(&cfg.state_dir).unwrap();
    let providers = Providers::from_config(&cfg.models).unwrap();
    let (node, inbox) = Node::new_root(&cfg, providers).unwrap();
    let identity = tls::ephemeral().unwrap();
    let pin = identity.fingerprint.clone();
    let addr = api::start_listener(node.clone(), ([127, 0, 0, 1], 0).into(), Some(OWNER.into()), identity).await.unwrap();
    tokio::spawn(agent::run_agent(node.clone(), inbox));
    let http = reqwest::Client::builder().use_preconfigured_tls(tls::pinned_client(&pin).unwrap()).build().unwrap();
    (node, Api { http, base: format!("https://{addr}") })
}

#[tokio::test]
async fn a_mission_has_an_id_a_state_a_result_and_a_spend() {
    let tmp = tempfile::tempdir().unwrap();
    let (node, api) = start(tmp.path()).await;
    let read = access::add(&node.state_dir, "assistant-read", Scope::Read).unwrap();
    let assistant = access::add(&node.state_dir, "assistant", Scope::Message).unwrap();

    // a read token cannot give a mission
    let (status, _) = api.call(&read, "POST", "/api/missions", Some(json!({ "objective": "compte les lignes" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = api.call(&assistant, "POST", "/api/missions", Some(json!({ "criterion": "sans objectif" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // given by the assistant, closed by the master with its result and evidence
    let (status, mission) =
        api.call(&assistant, "POST", "/api/missions", Some(json!({ "objective": "Compte les lignes du rapport", "criterion": "un nombre" }))).await;
    assert_eq!(status, StatusCode::CREATED, "{mission}");
    let id = mission["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("m-") && mission["state"] == "running" && mission["from"] == "assistant");
    let done = api.wait_state(&id, "achieved").await;
    assert_eq!(done["result"], "Le compte est 42.");
    assert_eq!(done["evidence"], "wc -l : 42");
    assert!(done["tokens_spent"].as_u64().unwrap() >= 15, "{done}");
    assert!(done["thread"].as_array().unwrap().iter().any(|l| l["text"].as_str().unwrap().contains("finish_api_mission")), "{done}");
    // a closed mission cannot be closed again, by the master or by a client
    assert!(talixio_agent::missions::finish(&node, &id, "impossible", "x", "y").is_err());
    assert_eq!(api.call(&assistant, "POST", &format!("/api/missions/{id}/stop"), None).await.0, StatusCode::BAD_REQUEST);

    // a long one is stopped by the client; the master is told
    let (_, long) = api.call(&assistant, "POST", "/api/missions", Some(json!({ "objective": "Un long travail" }))).await;
    let long_id = long["id"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(api.call(&read, "POST", &format!("/api/missions/{long_id}/stop"), None).await.0, StatusCode::FORBIDDEN);
    let (status, stopped) = api.call(&assistant, "POST", &format!("/api/missions/{long_id}/stop"), None).await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    assert_eq!(stopped["state"], "stopped");

    // the read token lists them
    let (status, list) = api.call(&read, "GET", "/api/missions", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["missions"].as_array().unwrap().len(), 2);
    assert_eq!(api.call(&read, "GET", "/api/missions/m-inconnue", None).await.0, StatusCode::NOT_FOUND);

    // the spend: today's calls to the alias, with its provider; and the `claude` caps
    let (status, spend) = api.call(&read, "GET", "/api/spend?days=1", None).await;
    assert_eq!(status, StatusCode::OK, "{spend}");
    let line = &spend["lines"][0];
    assert_eq!((line["alias"].as_str(), line["provider"].as_str()), (Some("main"), Some("openai")));
    assert!(line["calls"].as_u64().unwrap() >= 3 && line["input"].as_u64().unwrap() >= 30, "{spend}");
    assert_eq!(spend["total"]["calls"], line["calls"]);
    assert_eq!(spend["claude"]["max_parallel"], 4);

    // the monthly review (J7-3): closed missions only, drawn at random, with their thread
    let (status, review) = api.call(&read, "GET", "/api/missions/review?n=5&days=30", None).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    let drawn = review["drawn"].as_array().unwrap();
    assert!(!drawn.is_empty() && drawn.len() <= 5, "{review}");
    assert!(drawn.iter().all(|m| m["state"] != "running" && m["thread"].is_array()), "{review}");
    assert!(review["closed"].as_u64().unwrap() as usize >= drawn.len(), "{review}");

    // the improvement notebook (J7-2): readable with read, decided with approve only
    let (status, notebook) = api.call(&read, "GET", "/api/improvements", None).await;
    assert_eq!(status, StatusCode::OK, "{notebook}");
    assert!(notebook["improvements"].as_array().unwrap().is_empty(), "{notebook}");
    let (status, _) = api.call(&assistant, "POST", "/api/improvements/1", Some(json!({ "decision": "accepted" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = api.call(OWNER, "POST", "/api/improvements/1", Some(json!({ "decision": "accepted" }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = api.call(OWNER, "POST", "/api/improvements/1", Some(json!({ "decision": "maybe" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // the audit indicators (J7-1): readable with a read token, never without one
    let (status, audit) = api.call(&read, "GET", "/api/audit", None).await;
    assert_eq!(status, StatusCode::OK, "{audit}");
    assert!(audit["agents"].as_array().unwrap().is_empty(), "{audit}");
    assert_eq!(audit["summary"], "no agent below you");
    assert!(audit["master"]["tokens"].as_u64().unwrap() >= 30, "{audit}");
    let (status, _) = api.call("not-a-token-0123456789abcdef", "GET", "/api/audit", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
