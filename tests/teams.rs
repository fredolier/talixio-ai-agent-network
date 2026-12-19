//! The team factory (decision 70): a proposal filed from the journal, checked by a reviewer the
//! master created, decided by a person with an `approve` token; the roles it brings are versioned,
//! offered at once, retired, and never carry a secret their template did not have.
#![cfg(unix)]

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use reqwest::StatusCode;
use serde_json::{json, Value};

use talixio_agent::access::{self, Scope};
use talixio_agent::config::{prepare_state_dir, RootConfig};
use talixio_agent::model::Providers;
use talixio_agent::node::{ChildRec, Meter, Node};
use talixio_agent::policy::Capabilities;
use talixio_agent::protocol::{ActivityEvent, NodeInfo, Outbox};
use talixio_agent::{api, staffing, tls};

const OWNER: &str = "jeton-du-proprietaire-0123456789abcdef";

fn agent(args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_talixio-agent")).args(args).output().unwrap()
}

/// A master with one installed pack: `show` accepts a secret, `plain` none; `demo/holder` holds `show`.
fn master(tmp: &Path) -> Arc<Node> {
    let source = tmp.join("source/demo");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("show"), "#!/bin/sh\necho show\n").unwrap();
    std::fs::write(source.join("plain"), "#!/bin/sh\necho plain\n").unwrap();
    std::fs::write(
        source.join("pack.toml"),
        "name = 'demo'\nversion = '1'\ndescription = 'Two commands.'\n\
         [[command]]\nprogram = 'show'\nargs = []\nsecrets = ['DEMO_TOKEN']\n\
         [[command]]\nprogram = 'plain'\nargs = []\n\
         [[role]]\nname = 'holder'\ndescription = 'Runs show.'\ninstructions = 'HOLDER-ROLE'\ncommands = ['show']\n",
    )
    .unwrap();
    let packs = tmp.join("packs");
    let installed = agent(&["pack", "install", "demo", "--from", tmp.join("source").to_str().unwrap(), "--dir", packs.to_str().unwrap()]);
    assert!(installed.status.success(), "{}", String::from_utf8_lossy(&installed.stderr));
    let config = tmp.join("talixio.toml");
    let text = format!(
        "model = \"main\"\nstate_dir = {:?}\npacks_dir = {packs:?}\npacks_unprotected = true\n\
         [models.main]\nprovider = \"openai\"\nbase_url = \"http://127.0.0.1:9/v1\"\nmodel = \"faux\"\n\
         [capabilities.spawn]\nmax_children = 8\nmax_depth = 2\n",
        tmp.join("state")
    );
    std::fs::write(&config, text).unwrap();
    let mut cfg = RootConfig::load(&config).unwrap();
    cfg.state_dir = prepare_state_dir(&cfg.state_dir).unwrap();
    let providers = Providers::from_config(&cfg.models).unwrap();
    Node::new_root(&cfg, providers).unwrap().0
}

/// A child as `spawn_agent` would enroll it, with the role the master gave it.
fn enroll(node: &Node, id: &str, role: &str) {
    let subtree: NodeInfo = serde_json::from_value(json!({
        "id": id, "name": id, "role": role, "parent_id": null, "depth": 1, "status": "idle", "model": "main",
        "target": "local", "host": "h", "os": "o", "ips": [], "pid": 1, "started_at_ms": 0, "last_seen_ms": 0,
        "tokens_used": 0, "capabilities": {}, "children": []
    }))
    .unwrap();
    node.children.lock().unwrap().insert(
        id.into(),
        ChildRec {
            id: id.into(),
            name: id.into(),
            token: "t".into(),
            seal_key: None,
            caps: Capabilities::default(),
            subtree,
            conn: None,
            ever_connected: false,
            last_seen: Instant::now(),
            last_seen_ms: 0,
            stopped: false,
            outbox: Outbox::default(),
            last_recv_seq: 0,
            meter: Meter::default(),
            mission_open: false,
            reports: 0,
            early_events: Vec::new(),
            role: role.into(),
            target: None,
            process: None,
            variant: String::new(),
        },
    );
}

/// The journal line an agent's tool sends, as it reaches the master.
fn line(node: &Node, from: &str, text: String) {
    node.record(ActivityEvent { id: 0, agent_id: from.into(), agent_name: from.into(), ts_ms: 0, kind: "proposal".into(), text });
}

fn propose(node: &Node, from: &str, proposal: Value) -> i64 {
    line(node, from, format!("{}{proposal}", staffing::PROPOSAL));
    node.store.team_proposals(1)[0]["id"].as_i64().unwrap()
}

fn review(node: &Node, from: &str, id: i64, verdict: &str) {
    line(node, from, format!("{}{id}): {verdict}\nChecked rights, cost and overlap.", staffing::REVIEW));
}

fn writer(commands: Value, from: Option<&str>) -> Value {
    let mut role = json!({ "name": "writer", "description": "Writes the posts", "instructions": "Write one post a day in the editorial line, and report the link.", "commands": commands });
    if let Some(from) = from {
        role["from"] = json!(from);
    }
    role
}

#[tokio::test(flavor = "multi_thread")]
async fn a_team_is_proposed_reviewed_approved_versioned_and_retired() {
    let tmp_guard = tempfile::tempdir().unwrap();
    let tmp = tmp_guard.path().canonicalize().unwrap();
    let node = master(&tmp);
    enroll(&node, "arch", "staffing/architect");
    enroll(&node, "rev", "staffing/reviewer");
    enroll(&node, "other", "demo/holder");

    // a proposal naming what is not installed is filed with its problems, and cannot be approved
    let bad = propose(&node, "arch", json!({ "objective": "Visibility", "reason": "No writer", "roles": [writer(json!(["demo/nope"]), Some("demo/ghost"))], "retire": ["nobody"] }));
    let filed = &node.store.team_proposals(1)[0];
    let problems = filed["problems"].as_array().unwrap().iter().map(|p| p.as_str().unwrap().to_string()).collect::<Vec<_>>().join("|");
    assert!(problems.contains("demo/nope") && problems.contains("demo/ghost") && problems.contains("nobody"), "{filed}");
    assert_eq!(staffing::decide(&node, bad, true, true, "").unwrap_err().0, 409);

    // a good one: the author, another role, and the master never review it; the reviewer does, once
    let id = propose(&node, "arch", json!({ "objective": "Visibility", "reason": "No writer", "roles": [writer(json!(["demo/show", "demo/plain"]), Some("demo/holder"))] }));
    review(&node, "other", id, "ok");
    review(&node, &node.id.clone(), id, "ok");
    review(&node, "rev", id, "maybe");
    assert_eq!(node.store.team_proposals(1)[0]["review"]["verdict"], "", "{}", node.store.team_proposals(1)[0]);
    // not reviewed yet: refused without force
    assert_eq!(staffing::decide(&node, id, true, false, "").unwrap_err().0, 409);
    review(&node, "rev", id, "concerns");
    review(&node, "rev", id, "ok");
    assert_eq!(node.store.team_proposals(1)[0]["review"]["verdict"], "concerns");
    // a reviewer reviewing its own proposal is refused
    let own = propose(&node, "rev", json!({ "objective": "x", "reason": "y", "roles": [writer(json!(["demo/plain"]), None)] }));
    review(&node, "rev", own, "ok");
    assert_eq!(node.store.team_proposals(1)[0]["review"]["verdict"], "", "{}", node.store.team_proposals(1)[0]);
    assert!(staffing::decide(&node, own, false, false, "not now").is_ok());
    assert_eq!(staffing::decide(&node, own, true, true, "").unwrap_err().0, 409, "decided once");

    // the master sees the roles in full and the open proposal, to hand them to the architect and the reviewer
    let seen = staffing::view(&node, &json!({}));
    assert!(seen.contains("demo/holder") && seen.contains("HOLDER-ROLE") && seen.contains("demo/show") && seen.contains(&format!("Proposal {id}")) && seen.contains("Review by rev: concerns"), "{seen}");
    assert!(staffing::view(&node, &json!({ "proposal": id })).contains("editorial line"));

    // approved: offered at once, as version 1; the template's secret only for the command it shares
    assert!(!node.all_roles().contains_key("team/writer"));
    let changed = staffing::decide(&node, id, true, false, "go").unwrap();
    assert_eq!(changed, ["team/writer"]);
    let roles = node.all_roles();
    let role = roles.get("team/writer").expect("offered");
    assert_eq!(role.pack, "team");
    let show = role.exec.iter().find(|r| r.program.ends_with("demo/show")).unwrap();
    let plain = role.exec.iter().find(|r| r.program.ends_with("demo/plain")).unwrap();
    assert_eq!(show.secrets, ["DEMO_TOKEN"]);
    assert!(plain.secrets.is_empty());
    assert!(roles.contains_key("demo/holder"), "pack roles stay");

    // without a template, no secret even for a command that accepts one
    let v2 = propose(&node, "arch", json!({ "objective": "Visibility", "reason": "Drop the template", "roles": [writer(json!(["demo/show"]), None)] }));
    staffing::decide(&node, v2, true, true, "force").unwrap();
    let role = node.all_roles().get("team/writer").cloned().unwrap();
    assert!(role.exec.iter().all(|r| r.secrets.is_empty()), "{:?}", role.exec);
    assert_eq!(role.version, "2");
    assert!(node.store.team_role_history(10).len() >= 2);

    // kept across a restart (the store is read again)
    staffing::reload(&node);
    assert!(node.all_roles().contains_key("team/writer"));
    // retired: no longer offered
    let retire = propose(&node, "arch", json!({ "objective": "Visibility", "reason": "Serves nothing", "retire": ["team/writer"] }));
    staffing::decide(&node, retire, true, true, "").unwrap();
    assert!(!node.all_roles().contains_key("team/writer"));
    let overview = staffing::overview(&node);
    assert_eq!(overview["proposals"].as_array().unwrap().len(), 5, "{overview}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_approve_token_decides_on_a_proposal() {
    let tmp_guard = tempfile::tempdir().unwrap();
    let tmp = tmp_guard.path().canonicalize().unwrap();
    let node = master(&tmp);
    enroll(&node, "arch", "staffing/architect");
    let id = propose(&node, "arch", json!({ "objective": "x", "reason": "y", "roles": [writer(json!(["demo/plain"]), None)] }));
    let identity = tls::ephemeral().unwrap();
    let pin = identity.fingerprint.clone();
    let addr = api::start_listener(node.clone(), ([127, 0, 0, 1], 0).into(), Some(OWNER.into()), identity).await.unwrap();
    let http = reqwest::Client::builder().use_preconfigured_tls(tls::pinned_client(&pin).unwrap()).build().unwrap();
    let call = |token: String, method: &'static str, path: String, body: Value| {
        let http = http.clone();
        async move {
            let url = format!("https://{addr}{path}");
            let request = if method == "GET" { http.get(url) } else { http.post(url).json(&body) };
            let response = request.bearer_auth(token).send().await.unwrap();
            let status = response.status();
            (status, response.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let read = access::add(&node.state_dir, "assistant-read", Scope::Read).unwrap();
    let message = access::add(&node.state_dir, "assistant", Scope::Message).unwrap();
    let approve = access::add(&node.state_dir, "assistant-approve", Scope::Approve).unwrap();

    let (status, teams) = call(read.clone(), "GET", "/api/teams".into(), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{teams}");
    assert_eq!(teams["proposals"][0]["id"], id);
    let path = format!("/api/teams/proposals/{id}");
    for token in [read, message] {
        assert_eq!(call(token, "POST", path.clone(), json!({ "decision": "approve", "force": true })).await.0, StatusCode::FORBIDDEN);
    }
    assert!(!node.all_roles().contains_key("team/writer"));
    let (status, body) = call(approve.clone(), "POST", path.clone(), json!({ "decision": "approve" })).await;
    assert_eq!(status, StatusCode::CONFLICT, "unreviewed: {body}");
    assert_eq!(call(approve.clone(), "POST", path.clone(), json!({ "decision": "maybe" })).await.0, StatusCode::BAD_REQUEST);
    let (status, body) = call(approve.clone(), "POST", path.clone(), json!({ "decision": "approve", "force": true, "note": "go" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(node.all_roles().contains_key("team/writer"));
    assert_eq!(call(approve.clone(), "POST", "/api/teams/proposals/999".into(), json!({ "decision": "refuse" })).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(approve, "POST", path, json!({ "decision": "refuse" })).await.0, StatusCode::CONFLICT);
}
