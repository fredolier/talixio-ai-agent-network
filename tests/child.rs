//! A child as it lives: its own node, linked to a real master in the same process. What it does when
//! its parent is out of reach, and what its parent learns when it stops without finishing.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::routing::{post, MethodRouter};
use axum::{extract::State, Json, Router};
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
    master_on(dir, post(chatty)).await
}

/// The same, with another model behind it.
async fn master_on(dir: &Path, model_route: MethodRouter) -> (Arc<Node>, UnboundedReceiver<Input>, String, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, Router::new().route("/v1/chat/completions", model_route)).await.unwrap() });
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
    child_with(parent, dir, addr, cert, json!({ "models": ["main"] }))
}

fn child_with(parent: &Node, dir: &Path, addr: &str, cert: &str, capabilities: Value) -> (Arc<Node>, UnboundedReceiver<Input>) {
    let boot: Bootstrap = serde_json::from_value(json!({
        "agent_id": ID, "name": "worker", "role": "tester", "instructions": "", "model": "main",
        "capabilities": capabilities, "parent_id": parent.id, "parent_name": parent.name,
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

/// A model that lists a folder again and again, for 10,000 tokens each time, and concludes once it reads that its budget ends.
async fn spender(State((place, seen)): State<(PathBuf, Arc<Mutex<Vec<Value>>>)>, Json(body): Json<Value>) -> Json<Value> {
    let body = &body["messages"];
    let last = body.as_array().unwrap().last().unwrap()["content"].as_str().unwrap_or_default();
    let (name, arguments) = match last.contains("token budget is about to end") {
        true => ("finish_mission", json!({ "outcome": "impossible", "summary": "half done, handed over", "evidence": "none" })),
        false => ("list_dir", json!({ "path": place })),
    };
    let mut seen = seen.lock().unwrap();
    seen.push(body.clone());
    let call = json!({ "id": format!("c{}", seen.len()), "type": "function", "function": { "name": name, "arguments": arguments.to_string() } });
    Json(json!({ "choices": [{ "message": { "role": "assistant", "content": null, "tool_calls": [call] } }], "usage": { "prompt_tokens": 9_900, "completion_tokens": 100 } }))
}

/// Work not handed over is lost with the budget: a child hears of its end while it can still call its model, with the
/// result it was waiting for, in the system's name.
#[tokio::test(flavor = "multi_thread")]
async fn a_child_whose_budget_ends_is_told_in_time_to_hand_over_its_work() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let route: MethodRouter = post(spender).with_state((base.join("notes"), seen.clone()));
    let (parent, mut parent_inbox, addr, cert) = master_on(&base, route).await;
    let budget = json!({ "models": ["main"], "max_tokens": 120_000, "fs_read": [base] });
    let (node, inbox) = child_with(&parent, &base.join("child"), &addr, &cert, budget);
    std::fs::create_dir(base.join("notes")).unwrap();
    std::fs::write(base.join("notes").join(format!("{}.txt", node.nonce)), "").unwrap();
    tokio::spawn(link::run_uplink(node.clone(), addr, cert, TOKEN.into()));
    tokio::spawn(agent::run_agent(node.clone(), inbox));
    node.uplink.as_ref().unwrap().wait_connected().await;
    parent.send_child(ID, Msg::Instruction { text: "Read everything.".into() }, true).unwrap();
    let mut report = async || {
        let read = async {
            loop {
                if let Some(Input::Child { text, .. }) = parent_inbox.recv().await {
                    return text;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(30), read).await.expect("the child never concluded")
    };
    let text = report().await;
    assert!(text.contains("half done, handed over"), "{text}");
    // another mission on what is left of the same budget: told again
    parent.send_child(ID, Msg::Instruction { text: "Read a little more.".into() }, true).unwrap();
    report().await;
    let seen = seen.lock().unwrap();
    // two thirds of 120,000 spent: eight calls, then the one that concludes
    assert_eq!(seen.len(), 9 + 2);
    let last = seen[8].as_array().unwrap().last().unwrap();
    assert_eq!(last["role"], "tool", "with the result, not after it");
    let content = last["content"].as_str().unwrap();
    assert!(content.contains("source=\"système\"") && content.contains("about 40000 tokens left of 120000"), "{content}");
    // the mark that makes it genuine never comes from what a tool read
    assert!(content.contains("[marqueur retiré].txt") && content.matches(&node.nonce).count() == 2, "{content}");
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
