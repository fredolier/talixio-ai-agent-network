//! A child as it lives: its own node, linked to a real master in the same process. What it does when
//! its parent is out of reach, and what its parent learns when it stops without finishing.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{routing::post, Json, Router};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedReceiver;

use talixio_agent::approvals::Ask;
use talixio_agent::config::{prepare_state_dir, Bootstrap, RootConfig};
use talixio_agent::model::service::{ServiceInput, ServiceRequest};
use talixio_agent::model::Providers;
use talixio_agent::node::{ChildRec, Input, Meter, Node};
use talixio_agent::protocol::{Msg, NodeInfo, Outbox, ReportKind};
use talixio_agent::secrets::SecretAsk;
use talixio_agent::{agent, api, link, tls};

const ID: &str = "a-worker";
const TOKEN: &str = "the-link-secret";

/// A model that talks, and never calls a tool: it neither finishes its mission nor asks anything.
async fn chatty(Json(_): Json<Value>) -> Json<Value> {
    Json(json!({ "choices": [{ "message": { "role": "assistant", "content": "I am thinking about it." } }], "usage": { "prompt_tokens": 1, "completion_tokens": 1 } }))
}

/// A master with that model, listening, and the address and certificate its children need.
async fn master(dir: &Path) -> (Arc<Node>, UnboundedReceiver<Input>, String, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, Router::new().route("/v1/chat/completions", post(chatty))).await.unwrap() });
    let config = dir.join("talixio.toml");
    let text = format!(
        "model = \"main\"\nstate_dir = {:?}\n[models.main]\nprovider = \"openai\"\nbase_url = \"http://{model}/v1\"\nmodel = \"fake\"\n[capabilities]\nspawn = {{ max_children = 2, max_depth = 1 }}\n",
        dir.join("state")
    );
    std::fs::write(&config, text).unwrap();
    let mut cfg = RootConfig::load(&config).unwrap();
    cfg.state_dir = prepare_state_dir(&cfg.state_dir).unwrap();
    let (node, inbox) = Node::new_root(&cfg, Providers::from_config(&cfg.models).unwrap()).unwrap();
    let identity = tls::ephemeral().unwrap();
    let cert = identity.fingerprint.clone();
    let addr = api::start_listener(node.clone(), ([127, 0, 0, 1], 0).into(), None, identity).await.unwrap();
    (node, inbox, addr.to_string(), cert)
}

/// The child's node, and its place at the parent: what `spawn_agent` does, without the process.
fn child(parent: &Node, dir: &Path, addr: &str, cert: &str) -> (Arc<Node>, UnboundedReceiver<Input>) {
    let boot: Bootstrap = serde_json::from_value(json!({
        "agent_id": ID, "name": "worker", "role": "tester", "instructions": "", "model": "main",
        "capabilities": { "models": ["main"] }, "parent_id": parent.id, "parent_name": parent.name,
        "parent_addr": addr, "parent_cert": cert, "token": TOKEN, "depth": 1, "target": "local",
        "timing": { "heartbeat_secs": 1, "suspend_after_secs": 5, "die_after_secs": 60 }
    }))
    .unwrap();
    std::fs::create_dir_all(dir).unwrap();
    let (node, inbox) = Node::new_child(&boot, dir.to_path_buf()).unwrap();
    let subtree: NodeInfo = node.snapshot();
    parent.children.lock().unwrap().insert(
        ID.into(),
        ChildRec {
            id: ID.into(),
            name: "worker".into(),
            token: TOKEN.into(),
            seal_key: None,
            caps: boot.capabilities.clone(),
            subtree,
            conn: None,
            ever_connected: false,
            last_seen: Instant::now(),
            last_seen_ms: 0,
            stopped: false,
            outbox: Outbox::default(),
            last_recv_seq: 0,
            meter: Meter::default(),
            mission_open: true,
            reports: 0,
            early_events: Vec::new(),
            role: "tester".into(),
            target: None,
            process: None,
            variant: String::new(),
        },
    );
    (node, inbox)
}

/// Out of reach, a child waits for nothing that only its parent can give: each request says so at
/// once, and no action that needs a person's yes starts without it.
#[tokio::test]
async fn out_of_reach_of_its_parent_a_child_gets_no_secret_no_approval_and_no_service() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (parent, _parent_inbox, addr, cert) = master(&base).await;
    let (node, _inbox) = child(&parent, &base.join("child"), &addr, &cert);
    let uplink = node.uplink.clone().unwrap();
    assert!(!uplink.is_connected());

    let at_once = Duration::from_secs(2);
    let secret = SecretAsk { origin: ID.into(), role: None, remote: false, program: "/bin/x".into(), variables: vec!["TOKEN".into()], key: String::new() };
    let refused = tokio::time::timeout(at_once, uplink.secret_request(secret)).await.expect("it waits").unwrap_err();
    assert!(refused.contains("out of reach"), "{refused}");

    let ask = Ask { agent: ID.into(), program: "/bin/x".into(), args: vec![], reason: String::new() };
    let refused = tokio::time::timeout(at_once, uplink.approval_request(ask, String::new())).await.expect("it waits").unwrap_err();
    assert!(refused.contains("out of reach"), "{refused}");

    let call = ServiceRequest { model: "voice".into(), input: ServiceInput::Speech { text: "hello".into(), voice: None } };
    let fail = tokio::time::timeout(at_once, uplink.service_request(ID, call)).await.expect("it waits").err().unwrap();
    assert!(!fail.spent, "a call that never left is not counted: {}", fail.reason);
}

/// A child that stops without a conclusion is asked to go on, three times; then its parent is told
/// that the mission failed, instead of waiting for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_child_that_never_concludes_is_nudged_then_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (parent, mut parent_inbox, addr, cert) = master(&base).await;
    let (node, inbox) = child(&parent, &base.join("child"), &addr, &cert);
    tokio::spawn(link::run_uplink(node.clone(), addr, cert, TOKEN.into()));
    tokio::spawn(agent::run_agent(node.clone(), inbox));
    node.uplink.as_ref().unwrap().wait_connected().await;
    parent.send_child(ID, Msg::Instruction { text: "Count the files.".into() }, true).unwrap();

    let report = async {
        loop {
            if let Some(Input::Child { id, kind, text, .. }) = parent_inbox.recv().await {
                return (id, kind, text);
            }
        }
    };
    let (id, kind, text) = tokio::time::timeout(Duration::from_secs(30), report).await.expect("the parent was never told");
    assert_eq!(id, ID);
    assert!(kind == ReportKind::Impossible, "{text}");
    // the first turn, and one after each of the three nudges: never an endless loop
    let day = talixio_agent::now_ms() / 86_400_000;
    let calls = || parent.store.spend(day).iter().map(|(_, line)| line.calls).sum::<u64>();
    assert_eq!(calls(), 4);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(calls(), 4, "it goes on after its report");
}
