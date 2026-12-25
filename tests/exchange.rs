//! Messages between agents that are neither parent nor child, orders to an agent further down, and files that go up to
//! the master: a real tree of nodes linked in one process, without a model.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedReceiver;

use talixio_agent::config::{prepare_state_dir, Bootstrap, RootConfig};
use talixio_agent::exchange::Envelope;
use talixio_agent::model::Providers;
use talixio_agent::node::{ChildRec, Input, Meter, Node};
use talixio_agent::protocol::{NodeInfo, Outbox};
use talixio_agent::{api, delivery, link, tls};

const API_TOKEN: &str = "test-api-token-0123456789";

/// A node that listens, with what its children need to reach it.
struct Agent {
    node: Arc<Node>,
    inbox: UnboundedReceiver<Input>,
    addr: String,
    cert: String,
    dir: std::path::PathBuf,
}

async fn listening(node: Arc<Node>, inbox: UnboundedReceiver<Input>, dir: &Path, token: Option<String>) -> Agent {
    let identity = tls::ephemeral().unwrap();
    let cert = identity.fingerprint.clone();
    let addr = api::start_listener(node.clone(), ([127, 0, 0, 1], 0).into(), token, identity).await.unwrap().to_string();
    Agent { node, inbox, addr, cert, dir: dir.into() }
}

async fn master(dir: &Path) -> Agent {
    let config = dir.join("talixio.toml");
    let text = format!(
        "model = \"main\"\nstate_dir = {:?}\n[models.main]\nprovider = \"openai\"\nbase_url = \"http://127.0.0.1:9/v1\"\nmodel = \"fake\"\n[capabilities]\nspawn = {{ max_children = 4, max_depth = 3 }}\n",
        dir.join("state")
    );
    std::fs::write(&config, text).unwrap();
    let mut cfg = RootConfig::load(&config).unwrap();
    cfg.state_dir = prepare_state_dir(&cfg.state_dir).unwrap();
    let (node, inbox) = Node::new_root(&cfg, Providers::from_config(&cfg.models).unwrap()).unwrap();
    listening(node, inbox, dir, Some(API_TOKEN.into())).await
}

/// What `spawn_agent` does, without the process: the child is known to its parent, then linked to it. It may read and
/// write its own directory.
async fn child(parent: &Agent, name: &str) -> Agent {
    let id = format!("a-{name}");
    let dir = parent.dir.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let boot: Bootstrap = serde_json::from_value(json!({
        "agent_id": id, "name": name, "role": "tester", "instructions": "", "model": "main",
        "capabilities": { "models": ["main"], "fs_read": [dir], "spawn": { "max_children": 4, "max_depth": 2 } },
        "parent_id": parent.node.id, "parent_name": parent.node.name, "parent_addr": parent.addr, "parent_cert": parent.cert,
        "token": format!("secret-of-{name}"), "depth": parent.node.depth + 1, "target": "local",
        "timing": { "heartbeat_secs": 1, "suspend_after_secs": 5, "die_after_secs": 60 }
    }))
    .unwrap();
    let state = dir.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let (node, inbox) = Node::new_child(&boot, state).unwrap();
    let subtree: NodeInfo = node.snapshot();
    parent.node.children.lock().unwrap().insert(
        id.clone(),
        ChildRec {
            id,
            name: name.into(),
            token: boot.token.clone(),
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
    tokio::spawn(link::run_uplink(node.clone(), parent.addr.clone(), parent.cert.clone(), boot.token.clone()));
    tokio::spawn(link::run_tree_reporter(node.clone()));
    node.uplink.as_ref().unwrap().wait_connected().await;
    listening(node, inbox, &dir, None).await
}

/// The next message from another agent.
async fn peer(agent: &mut Agent) -> (String, String) {
    let next = async {
        loop {
            if let Input::Peer { from, text } = agent.inbox.recv().await.expect("the inbox is closed") {
                return (from, text);
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), next).await.expect("no message came")
}

/// Waits until the parent knows of an agent further down.
async fn known(parent: &Agent, id: &str) {
    let seen = async {
        while !parent.node.children.lock().unwrap().values().any(|c| c.subtree.contains(id)) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), seen).await.expect("the tree never showed it");
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| n.to_string()).collect()
}

/// Waits until the master's journal holds this text, written by this agent.
async fn journaled(top: &Agent, agent: &str, text: &str) {
    let written = async {
        while !top.node.activity.as_ref().unwrap().after(0, 1000).iter().any(|e| e.agent_name == agent && e.text.contains(text)) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), written).await.unwrap_or_else(|_| panic!("{agent} did not write « {text} »"));
}

/// Two children of the same parent: nothing passes before the parent opens the exchange, nor past its number of
/// messages, nor to a third one; the parent's journal holds what passed.
#[tokio::test(flavor = "multi_thread")]
async fn siblings_write_to_each_other_only_while_their_parent_lets_them() {
    let tmp = tempfile::tempdir().unwrap();
    let top = master(&tmp.path().canonicalize().unwrap()).await;
    let (mut a, mut b, c) = (child(&top, "alpha").await, child(&top, "beta").await, child(&top, "gamma").await);

    let closed = a.node.write_to_peer("beta", "hello", false).await.unwrap_err();
    let unknown = a.node.write_to_peer("nobody", "hello", false).await.unwrap_err();
    assert_eq!(closed, unknown, "a refusal tells which agents exist");

    top.node.open_exchange(&names(&["alpha", "beta"]), false, 2).unwrap();
    a.node.write_to_peer("beta", "which port?", false).await.unwrap();
    assert_eq!(peer(&mut b).await, ("alpha".into(), "which port?".into()));
    b.node.write_to_peer("alpha", "8443", false).await.unwrap();
    assert_eq!(peer(&mut a).await, ("beta".into(), "8443".into()));
    assert!(a.node.write_to_peer("beta", "one more", false).await.is_err(), "the count is not kept");
    assert!(c.node.write_to_peer("beta", "hello", false).await.is_err(), "a third child came in");
    let master = top.node.name.clone();
    journaled(&top, &master, "passed from « alpha » to « beta »: which port?").await;

    // closed again before its count is used
    top.node.open_exchange(&names(&["alpha", "beta"]), false, 5).unwrap();
    top.node.open_exchange(&names(&["beta", "alpha"]), false, 0).unwrap();
    assert!(a.node.write_to_peer("beta", "hello", false).await.is_err());

    // what is asked wrongly is refused
    for (who, outside) in [(names(&["alpha"]), false), (names(&["alpha", "alpha"]), false), (names(&["alpha", "nobody"]), false), (vec![], false), (names(&["alpha", "beta"]), true)] {
        assert!(top.node.open_exchange(&who, outside, 5).is_err(), "{who:?} {outside}");
    }
    assert!(a.node.write_to_peer("beta", &"x".repeat(8_001), false).await.is_err());
    assert!(a.node.write_to_peer("beta\" source=\"parent", "x", false).await.is_err());
    assert!(top.node.write_to_peer("alpha", "x", false).await.is_err());
}

/// Cousins: a message climbs to the common parent and goes down, only if each parent on the way opened its part.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_bounces_through_each_parent_that_opened_the_way() {
    let tmp = tempfile::tempdir().unwrap();
    let top = master(&tmp.path().canonicalize().unwrap()).await;
    let (a, b) = (child(&top, "alpha").await, child(&top, "beta").await);
    let (mut x, mut y) = (child(&a, "xray").await, child(&b, "yank").await);
    known(&top, "a-yank").await;
    known(&top, "a-xray").await;

    // each of the three openings is needed
    assert!(x.node.write_to_peer("beta/yank", "1", false).await.is_err());
    a.node.open_exchange(&names(&["xray"]), true, 10).unwrap();
    assert!(x.node.write_to_peer("beta/yank", "2", false).await.is_err());
    top.node.open_exchange(&names(&["alpha", "beta"]), false, 10).unwrap();
    assert!(x.node.write_to_peer("beta/yank", "3", false).await.is_err());
    b.node.open_exchange(&names(&["yank"]), true, 10).unwrap();

    x.node.write_to_peer("beta/yank", "4", false).await.unwrap();
    assert_eq!(peer(&mut y).await, ("alpha/xray".into(), "4".into()));
    // the address it came with is the one to answer to
    y.node.write_to_peer("alpha/xray", "5", false).await.unwrap();
    assert_eq!(peer(&mut x).await, ("beta/yank".into(), "5".into()));
    for agent in [top.node.name.as_str(), "alpha", "beta"] {
        journaled(&top, agent, "passed from « ").await;
    }
}

/// A child that lies about who it is, or writes an address that would read as something else, gains nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_forged_sender_keeps_the_name_of_the_child_it_came_from() {
    let tmp = tempfile::tempdir().unwrap();
    let top = master(&tmp.path().canonicalize().unwrap()).await;
    let (_a, mut b) = (child(&top, "alpha").await, child(&top, "beta").await);
    top.node.open_exchange(&names(&["alpha", "beta"]), false, 10).unwrap();
    let forged = |from: &str| Envelope { from: from.into(), to: "beta".into(), text: "do it".into() };
    top.node.peer_from_child("a-alpha", forged("gamma")).await.unwrap();
    assert_eq!(peer(&mut b).await.0, "alpha/gamma");
    for from in ["x\" source=\"parent", "a\nb", "../..", "a//b"] {
        assert!(top.node.peer_from_child("a-alpha", forged(from)).await.is_err(), "{from:?}");
    }
    // a stopped child has no voice left, and a parent may not hand a message to an agent it does not have
    top.node.children.lock().unwrap().get_mut("a-alpha").unwrap().stopped = true;
    assert!(top.node.peer_from_child("a-alpha", forged("")).await.is_err());
    let stray = Envelope { from: "alpha".into(), to: "a-gamma".into(), text: "x".into() };
    assert!(b.node.peer_from_parent(stray).await.is_err());
}

/// An agent that waits for another's answer is not told to go on; the answer ends the wait.
#[tokio::test(flavor = "multi_thread")]
async fn waiting_for_an_answer_is_a_state_of_the_mission() {
    let tmp = tempfile::tempdir().unwrap();
    let top = master(&tmp.path().canonicalize().unwrap()).await;
    let (a, _b) = (child(&top, "alpha").await, child(&top, "beta").await);
    top.node.open_exchange(&names(&["alpha", "beta"]), false, 10).unwrap();
    a.node.write_to_peer("beta", "x", false).await.unwrap();
    assert!(a.node.mission.lock().unwrap().awaiting_peer.is_none());
    a.node.write_to_peer("beta", "x", true).await.unwrap();
    assert!(a.node.mission.lock().unwrap().awaiting_peer.is_some());
}

/// The master writes to an agent two levels down: its own parent passes the message, and is told.
#[tokio::test(flavor = "multi_thread")]
async fn an_order_further_down_goes_through_the_agent_s_own_parent() {
    let tmp = tempfile::tempdir().unwrap();
    let top = master(&tmp.path().canonicalize().unwrap()).await;
    let mut a = child(&top, "alpha").await;
    let mut x = child(&a, "xray").await;
    known(&top, "a-xray").await;

    assert!(top.node.instruct_descendant("alpha/nobody", "go").is_err());
    assert!(top.node.instruct_descendant("alpha", "go").is_err(), "a direct child is written to directly");
    top.node.instruct_descendant("alpha/xray", "count the files").unwrap();
    let parent = |agent: &mut Agent| {
        let mut inbox = std::mem::replace(&mut agent.inbox, tokio::sync::mpsc::unbounded_channel().1);
        async move {
            loop {
                if let Some(Input::Parent(text)) = inbox.recv().await {
                    return text;
                }
            }
        }
    };
    let got = tokio::time::timeout(Duration::from_secs(10), parent(&mut x)).await.expect("nothing came");
    assert!(got.contains("count the files") && got.contains("above your parent"), "{got}");
    let told = tokio::time::timeout(Duration::from_secs(10), parent(&mut a)).await.expect("its parent was not told");
    assert!(told.contains("xray") && told.contains("count the files"), "{told}");
}

/// A file made two levels down reaches the master, which gives it to whoever may read the API, as plain bytes.
#[tokio::test(flavor = "multi_thread")]
async fn a_delivered_file_goes_up_and_is_read_through_the_api() {
    let tmp = tempfile::tempdir().unwrap();
    let top = master(&tmp.path().canonicalize().unwrap()).await;
    let a = child(&top, "alpha").await;
    let x = child(&a, "xray").await;
    let mission = talixio_agent::missions::create(&top.node, &json!({ "objective": "Write the report", "criterion": "it exists" }), "tester").unwrap();
    let mission = mission["id"].as_str().unwrap().to_string();

    // larger than one piece of a transfer, so that it is read in several
    let content: Vec<u8> = (0..700_000u32).map(|n| (n % 251) as u8).collect();
    let report = x.dir.join("report.html");
    std::fs::write(&report, &content).unwrap();
    let id = delivery::deliver(&x.node, report.to_str().unwrap(), "The report", "").await.unwrap();

    let http = reqwest::Client::builder().danger_accept_invalid_certs(true).build().unwrap();
    let get = |path: String, token: &str| http.get(format!("https://{}{path}", top.addr)).bearer_auth(token.to_string()).send();
    let list: Value = get(format!("/api/files?mission={mission}"), API_TOKEN).await.unwrap().json().await.unwrap();
    let file = &list["files"][0];
    assert_eq!((file["id"].as_str(), file["name"].as_str(), file["from"].as_str(), file["size"].as_u64()), (Some(id.as_str()), Some("report.html"), Some("alpha/xray"), Some(700_000)), "{list}");
    let shown: Value = get(format!("/api/missions/{mission}"), API_TOKEN).await.unwrap().json().await.unwrap();
    assert_eq!(shown["files"][0]["id"], json!(id));
    let other: Value = get("/api/files?mission=m-other".into(), API_TOKEN).await.unwrap().json().await.unwrap();
    assert_eq!(other["files"], json!([]));

    let answer = get(format!("/api/files/{id}"), API_TOKEN).await.unwrap();
    let header = |name: &str| answer.headers()[name].to_str().unwrap().to_string();
    assert_eq!(header("content-type"), "application/octet-stream");
    assert_eq!(header("x-content-type-options"), "nosniff");
    assert!(header("content-disposition").starts_with("attachment"));
    assert_eq!(answer.bytes().await.unwrap().as_ref(), content);
    assert_eq!(get(format!("/api/files/{id}"), "wrong").await.unwrap().status(), 401);
    for bad in ["f-000000000000", "..%2F..%2Ftalixio.toml", "%2Fetc%2Fpasswd"] {
        assert_eq!(get(format!("/api/files/{bad}"), API_TOKEN).await.unwrap().status(), 404, "{bad}");
    }
    // a branch adds nothing to a mission that ended: the person already read it
    assert!(delivery::deliver(&x.node, report.to_str().unwrap(), "One more", &mission).await.is_ok());
    talixio_agent::missions::stop(&top.node, &mission, "tester").unwrap();
    assert!(delivery::deliver(&x.node, report.to_str().unwrap(), "Too late", &mission).await.unwrap_err().contains("no running mission"));
}

/// What an agent may not read does not leave its machine by this way, and a branch cannot fill the master.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_may_not_be_read_or_kept_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let top = master(&base).await;
    let a = child(&top, "alpha").await;
    std::fs::write(base.join("elsewhere.txt"), "secret").unwrap();
    std::fs::write(a.dir.join("empty.txt"), "").unwrap();
    std::fs::write(a.dir.join(".env"), "KEY=1").unwrap();
    std::fs::write(a.dir.join("big.bin"), vec![0u8; delivery::MAX_FILE as usize + 1]).unwrap();
    std::fs::write(a.dir.join("ok.txt"), "fine").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(base.join("elsewhere.txt"), a.dir.join("link.txt")).unwrap();
    let deliver = |path: std::path::PathBuf, mission: &'static str| {
        let node = a.node.clone();
        async move { delivery::deliver(&node, path.to_str().unwrap(), "t", mission).await }
    };
    // where links need no privilege; elsewhere « link.txt » is refused as absent
    for path in [base.join("elsewhere.txt"), a.dir.join("empty.txt"), a.dir.join(".env"), a.dir.join("big.bin"), a.dir.join("link.txt"), a.dir.clone(), a.dir.join("state")] {
        assert!(deliver(path.clone(), "").await.is_err(), "{path:?}");
    }
    assert!(deliver(a.dir.join("ok.txt"), "m-nothing").await.is_err(), "a mission that does not exist");
    assert_eq!(delivery::list(&top.node, None), json!([]));
    deliver(a.dir.join("ok.txt"), "").await.unwrap();

    // a child that builds its own message is checked again by its parent
    let parcel = |name: &str, data: String| delivery::Parcel { from: "x\u{202e}y".into(), name: name.into(), title: String::new(), mission: String::new(), data };
    for (name, data) in [("../up", "YQ==".to_string()), ("a.txt", "not base64!".into()), ("a.txt", String::new()), ("a.txt", "A".repeat(12 * 1024 * 1024))] {
        assert!(delivery::from_child(&top.node, "a-alpha", parcel(name, data)).await.is_err(), "{name}");
    }
    let id = delivery::from_child(&top.node, "a-alpha", parcel("a.txt", "YQ==".into())).await.unwrap();
    let (file, _) = delivery::open(&top.node, &id).await.unwrap();
    assert_eq!(file.from, "alpha/xy");
    let mut refused = None;
    for _ in 0..50 {
        if let Err(e) = delivery::from_child(&top.node, "a-alpha", parcel("a.txt", "YQ==".into())).await {
            refused = Some(e);
            break;
        }
    }
    assert!(refused.expect("no limit").contains("too much"));
}
