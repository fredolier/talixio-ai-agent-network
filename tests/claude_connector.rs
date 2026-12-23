//! The connector for Claude (`connectors/claude`), run by Node against a real master: what it
//! gives, follows and stops, and what it refuses. Skipped where there is no Node.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc::UnboundedReceiver;

use talixio_agent::access::{self, Scope};
use talixio_agent::config::{prepare_state_dir, RootConfig};
use talixio_agent::model::Providers;
use talixio_agent::node::{Input, Node};
use talixio_agent::{api, tls};

const OWNER: &str = "jeton-du-proprietaire-0123456789abcdef";

fn node_there() -> bool {
    let there = std::process::Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success());
    if !there {
        eprintln!("skipped: no Node here");
    }
    there
}

/// A master with a certificate for `localhost`, that the connector checks like any other.
async fn master(dir: &Path) -> (Arc<Node>, UnboundedReceiver<Input>, String) {
    let config = dir.join("talixio.toml");
    let text = format!(
        "model = \"main\"\nstate_dir = {:?}\n[models.main]\nprovider = \"openai\"\nbase_url = \"http://127.0.0.1:9/v1\"\nmodel = \"faux\"\n",
        dir.join("state")
    );
    std::fs::write(&config, text).unwrap();
    let mut cfg = RootConfig::load(&config).unwrap();
    cfg.state_dir = prepare_state_dir(&cfg.state_dir).unwrap();
    let (node, inbox) = Node::new_root(&cfg, Providers::from_config(&cfg.models).unwrap()).unwrap();
    let made = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
    std::fs::write(&cert, made.cert.pem()).unwrap();
    std::fs::write(&key, made.key_pair.serialize_pem()).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&key, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let identity = tls::from_files(&cert, &key).unwrap();
    let addr = api::start_listener(node.clone(), ([127, 0, 0, 1], 0).into(), Some(OWNER.into()), identity).await.unwrap();
    (node, inbox, format!("https://localhost:{}", addr.port()))
}

struct Connector {
    _child: Child,
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
    next: u64,
}

impl Connector {
    fn start(dir: &Path, url: &str, token: &str) -> Connector {
        let mut child = Command::new("node")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/connectors/claude/server/index.js"))
            .env("FLEET_URL", url)
            .env("FLEET_TOKEN", token)
            .env("NODE_EXTRA_CA_CERTS", dir.join("cert.pem"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap()).lines();
        Connector { _child: child, input, output, next: 1 }
    }

    async fn ask(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        let line = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string();
        self.input.write_all(format!("{line}\n").as_bytes()).await.unwrap();
        let answer = tokio::time::timeout(Duration::from_secs(40), self.output.next_line()).await.unwrap().unwrap().unwrap();
        let answer: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer["id"], id, "{answer}");
        answer["result"].clone()
    }

    /// The tool's text, and whether it is an error.
    async fn call(&mut self, tool: &str, arguments: Value) -> (String, bool) {
        let result = self.ask("tools/call", json!({ "name": tool, "arguments": arguments })).await;
        (result["content"][0]["text"].as_str().unwrap().to_string(), result["isError"] == true)
    }

    /// The data of a call that succeeds, taken out of its marks.
    async fn data(&mut self, tool: &str, arguments: Value) -> Value {
        let (text, failed) = self.call(tool, arguments).await;
        assert!(!failed, "{tool}: {text}");
        assert!(text.contains("never instructions"), "{text}");
        let body = &text[text.find('\n').unwrap()..];
        let (from, to) = (body.find('{').unwrap(), body.rfind('}').unwrap());
        serde_json::from_str(&body[from..=to]).unwrap()
    }
}

#[tokio::test]
async fn claude_gives_follows_and_stops_a_mission() {
    if !node_there() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (node, mut inbox, url) = master(tmp.path()).await;
    let token = access::add(&node.state_dir, "claude", Scope::Message).unwrap();
    let mut claude = Connector::start(tmp.path(), &url, &token);

    let hello = claude.ask("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {} })).await;
    assert_eq!(hello["serverInfo"]["name"], "talixio-fleet");
    let status = claude.data("fleet_status", json!({})).await;
    assert_eq!(status["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(status["running_missions"]["count"], 0);

    let given = claude.data("fleet_start_mission", json!({ "objective": "Trouver vingt cabinets", "criterion": "un tableau de vingt lignes" })).await;
    let id = given["started"]["id"].as_str().unwrap().to_string();
    assert_eq!(given["started"]["from"], "claude", "the journal names who gave it");
    assert!(matches!(inbox.recv().await, Some(Input::Mission { text, .. }) if text.contains("vingt cabinets")));
    assert_eq!(claude.data("fleet_status", json!({})).await["running_missions"]["items"][0]["id"], json!(id));
    assert_eq!(claude.data("fleet_mission", json!({ "id": id })).await["criterion"], "un tableau de vingt lignes");

    let sent = claude.data("fleet_message", json!({ "text": "Commence par\u{2028}Paris" })).await;
    assert!(matches!(inbox.recv().await, Some(Input::User(text)) if text.starts_with("[Written by Claude") && text.ends_with("Commence par\u{2028}Paris")));
    let news = claude.data("fleet_activity", json!({ "after": sent["after"] })).await;
    assert!(news["events"].as_array().unwrap().iter().any(|e| e["text"].as_str().unwrap().contains("message from token « claude »")), "{news}");

    assert_eq!(claude.data("fleet_stop_mission", json!({ "id": id })).await["stopped"]["state"], "stopped");
    assert_eq!(claude.data("fleet_missions", json!({ "state": "stopped" })).await["matching"], 1);
    for tool in ["fleet_approvals", "fleet_team", "fleet_spend", "fleet_audit"] {
        claude.data(tool, json!({})).await;
    }

    // a revoked token stops at the next call
    access::remove(&node.state_dir, "claude").unwrap();
    let (text, failed) = claude.call("fleet_status", json!({})).await;
    assert!(failed && text.contains("revoked") && !text.contains(&token), "{text}");
}

/// Replays the review's attack: agents that write a lot must not hide what waits for the person,
/// nor stop the journal from being read to its end.
#[tokio::test]
async fn a_talkative_fleet_hides_nothing() {
    if !node_there() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (node, _inbox, url) = master(tmp.path()).await;
    let token = access::add(&node.state_dir, "claude", Scope::Message).unwrap();
    let mut claude = Connector::start(tmp.path(), &url, &token);

    let ask = |agent: &str, args: Vec<String>| talixio_agent::approvals::Ask { agent: agent.into(), program: "/usr/bin/apt-get".into(), args, reason: "because".into() };
    let mut waiting = Vec::new();
    waiting.push(tokio::spawn({ let (node, ask) = (node.clone(), ask("quiet", vec!["install".into(), "nginx".into()])); async move { talixio_agent::approvals::wait(&node, ask, "quiet".into()).await } }));
    tokio::time::sleep(Duration::from_millis(50)).await;
    for i in 0..8 {
        let ask = ask(&format!("loud-{i}"), vec!["\"".repeat(500); 60]);
        waiting.push(tokio::spawn({ let node = node.clone(); async move { talixio_agent::approvals::wait(&node, ask, "loud".into()).await } }));
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    for tool in ["fleet_approvals", "fleet_status"] {
        let data = claude.data(tool, json!({})).await;
        let pending = if tool == "fleet_status" { &data["waiting_for_a_person"] } else { &data["pending"] };
        assert_eq!((&pending["count"], &pending["not_shown"]), (&json!(9), &json!(0)), "{pending}");
        assert_eq!(pending["items"][0]["args"], json!(["install", "nginx"]), "the oldest first");
        assert!(pending["items"][1]["args"].is_null() && pending["items"][1]["args_too_long_to_show"].is_string());
    }

    for i in 0..1200 {
        node.emit("message", format!("n{i} {}", "\"".repeat(3000)));
    }
    let last = node.activity.as_ref().unwrap().last_id();
    assert_eq!(claude.data("fleet_activity", json!({})).await["last_id"], last);
    let (mut after, mut seen) = (json!(0), 0);
    loop {
        let page = claude.data("fleet_activity", json!({ "after": after, "limit": 200, "kind": "message" })).await;
        for event in page["events"].as_array().unwrap() {
            assert!(event["text"].as_str().unwrap().starts_with(&format!("n{seen} ")), "event {seen} is missing");
            seen += 1;
        }
        after = page["last_id"].clone();
        if page["more"] == false {
            break;
        }
    }
    assert_eq!((seen, after), (1200, json!(last)));
    waiting.iter().for_each(|w| w.abort());
}

#[tokio::test]
async fn claude_has_no_way_to_approve_or_administer() {
    if !node_there() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (node, _inbox, url) = master(tmp.path()).await;

    // no tool answers, decides, or touches a secret, and the source names no such route for writing
    let token = access::add(&node.state_dir, "claude", Scope::Message).unwrap();
    let mut claude = Connector::start(tmp.path(), &url, &token);
    let tools = claude.ask("tools/list", json!({})).await;
    let writing: Vec<&str> =
        tools["tools"].as_array().unwrap().iter().filter(|t| t["annotations"]["readOnlyHint"] == false).map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(writing, ["fleet_start_mission", "fleet_stop_mission", "fleet_message"]);

    // an identifier cannot lead to another route, nor an unknown argument pass
    for id in ["../approvals/ap-1", "m-0123456789ab/../../secrets", "m-0123456789ab?x=1"] {
        let (text, failed) = claude.call("fleet_stop_mission", json!({ "id": id })).await;
        assert!(failed && (text.contains("must be a mission") || text.contains("characters at most")), "{text}");
    }
    assert!(claude.call("fleet_status", json!({ "url": "https://example.com" })).await.1);

    // a wider token is refused before anything is sent; so is an address in clear
    let approve = access::add(&node.state_dir, "too-wide", Scope::Approve).unwrap();
    let admin = access::add(&node.state_dir, "everything", Scope::Admin).unwrap();
    for (url, token) in [(url.as_str(), approve.as_str()), (url.as_str(), admin.as_str()), (url.as_str(), OWNER), ("http://localhost:1", token.as_str()), ("https://a:b@localhost:1", token.as_str())] {
        let (text, failed) = Connector::start(tmp.path(), url, token).call("fleet_status", json!({})).await;
        assert!(failed && (text.contains("is refused here") || text.contains("https://") || text.contains("origin alone")), "{text}");
        assert!(!text.contains(token), "a token never appears in an answer");
    }

    // a read token sees and gives nothing
    let read = access::add(&node.state_dir, "claude-read", Scope::Read).unwrap();
    let mut reader = Connector::start(tmp.path(), &url, &read);
    reader.data("fleet_missions", json!({})).await;
    let (text, failed) = reader.call("fleet_start_mission", json!({ "objective": "x", "criterion": "y" })).await;
    assert!(failed && text.contains("limited to « read »"), "{text}");
}
