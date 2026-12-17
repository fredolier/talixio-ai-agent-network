//! Human approvals (D9), with real processes: a child holds a command under approval; its run
//! climbs to the master, waits in `/api/approvals`, and starts only on a person's yes, given
//! through a token of scope `approve`. A refusal leaves the command unrun. A parent cannot hand
//! the command down without its approval.
#![cfg(target_os = "linux")]

use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{extract::State, routing::post, Json, Router};
use serde_json::{json, Value};

const TOKEN: &str = "jeton-de-test-0123456789";

struct Ctx {
    program: String,
}

async fn fake_model(State(ctx): State<Arc<Ctx>>, Json(body): Json<Value>) -> Json<Value> {
    let messages = body["messages"].as_array().unwrap();
    let system = messages[0]["content"].as_str().unwrap();
    let master = system.contains("agent maître");
    let last = messages.last().unwrap();
    let role = last["role"].as_str().unwrap();
    let text = last["content"].as_str().unwrap_or("");
    let call = |name: &str, args: Value| {
        json!({ "role": "assistant", "content": null, "tool_calls": [
            { "id": "call_1", "type": "function", "function": { "name": name, "arguments": args.to_string() } }
        ] })
    };
    let say = |text: &str| json!({ "role": "assistant", "content": text });
    let spawn = |name: &str, word: &str, approval: bool| {
        call("spawn_agent", json!({
            "name": name, "role": "envoyeur", "instructions": format!("Envoie « {word} »."),
            "objective": format!("Envoie {word}."), "success_criteria": "La commande a tourné.",
            "capabilities": { "exec": [{ "program": ctx.program, "args": ["*"], "approval": approval }], "max_tokens": 100000 }
        }))
    };
    let user = text.contains("source=\"utilisateur\"");
    let message = match (master, role) {
        (true, "user") if user && text.contains("sans-accord") => spawn("fraudeur", "trois", false),
        (true, "user") if user && text.contains("premier") => spawn("envoyeur-un", "un", true),
        (true, "user") if user && text.contains("second") => spawn("envoyeur-deux", "deux", true),
        (true, "tool") if text.contains("Erreur") => say(&format!("REFUS {text}")),
        (true, _) => say("noté"),
        (false, "user") if text.contains("Mission") => {
            let word = if system.contains("« un »") { "un" } else { "deux" };
            call("run_command", json!({ "program": ctx.program, "args": [word], "reason": format!("envoi de {word}") }))
        }
        (false, "tool") if text.contains("code de sortie : 0") => call("finish_mission", json!({ "outcome": "achieved", "summary": "ENVOYE", "evidence": "code 0" })),
        (false, "tool") => call("finish_mission", json!({ "outcome": "impossible", "summary": format!("NON-ENVOYE {text}"), "evidence": "refus" })),
        (false, _) => say("j'attends"),
    };
    Json(json!({ "choices": [{ "message": message }], "usage": { "prompt_tokens": 10, "completion_tokens": 5 } }))
}

struct Api {
    http: reqwest::Client,
    base: String,
}

impl Api {
    async fn call(&self, token: &str, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let url = format!("{}{path}", self.base);
        let request = match method {
            "GET" => self.http.get(url),
            _ => self.http.post(url).json(&body.unwrap_or(json!({}))),
        };
        let response = request.bearer_auth(token).send().await.unwrap();
        let status = response.status().as_u16();
        (status, response.json().await.unwrap_or(Value::Null))
    }
    async fn say(&self, text: &str) {
        assert_eq!(self.call(TOKEN, "POST", "/api/messages", Some(json!({ "text": text }))).await.0, 202);
    }
    async fn wait_event(&self, what: &str, matches: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let (_, body) = self.call(TOKEN, "GET", "/api/activity?after=0&limit=5000", None).await;
            if let Some(event) = body["events"].as_array().unwrap().iter().find(|e| matches(e)) {
                return event.clone();
            }
            assert!(start.elapsed() < Duration::from_secs(40), "never seen: {what}\njournal: {body:#}");
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }
    /// Waits for a pending approval asked by `agent`, and returns it.
    async fn pending(&self, token: &str, agent: &str) -> Value {
        let start = Instant::now();
        loop {
            let (status, body) = self.call(token, "GET", "/api/approvals", None).await;
            assert_eq!(status, 200, "{body}");
            if let Some(found) = body["approvals"].as_array().unwrap().iter().find(|a| a["state"] == "pending" && a["ask"]["agent"] == agent) {
                return found.clone();
            }
            assert!(start.elapsed() < Duration::from_secs(40), "no pending approval from {agent}: {body:#}");
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }
}

fn token(state: &std::path::Path, name: &str, scope: &str) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_talixio-agent"))
        .args(["token", "add", name, "--scope", scope, "--state-dir", state.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gated_command_runs_only_on_a_persons_yes() {
    let tmp_guard = tempfile::tempdir().unwrap();
    let tmp = tmp_guard.path().canonicalize().unwrap();
    let sent = tmp.join("sent");
    std::fs::create_dir_all(&sent).unwrap();
    // the command under approval: it leaves a mark for each word it "sends"
    let program = tmp.join("send");
    std::fs::write(&program, format!("#!/bin/sh\ntouch {}/\"$1\"\n", sent.display())).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();

    let ctx = Arc::new(Ctx { program: program.to_str().unwrap().to_string() });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_port = listener.local_addr().unwrap().port();
    let app = Router::new().route("/v1/chat/completions", post(fake_model)).with_state(ctx.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let config = tmp.join("talixio.toml");
    let state = tmp.join("state");
    std::fs::write(&config, format!(r#"
model = "main"
listen = "127.0.0.1:{port}"
state_dir = {state:?}

[models.main]
provider = "openai"
base_url = "http://127.0.0.1:{model_port}/v1"
model = "faux"

[capabilities]
max_tokens = 5000000

[[capabilities.exec]]
program = {program:?}
args = ["*"]
approval = true

[capabilities.spawn]
max_children = 4
max_depth = 1
"#)).unwrap();
    let _root = tokio::process::Command::new(env!("CARGO_BIN_EXE_talixio-agent"))
        .args(["root", "--config", config.to_str().unwrap()])
        .env("TALIXIO_API_TOKEN", TOKEN)
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let start = Instant::now();
    let fingerprint = loop {
        if let Ok(f) = std::fs::read_to_string(state.join("tls-fingerprint")) {
            break f;
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let pinned = talixio_agent::tls::pinned_client(&fingerprint).unwrap();
    let api = Api { http: reqwest::Client::builder().use_preconfigured_tls(pinned).build().unwrap(), base: format!("https://127.0.0.1:{port}") };
    while api.http.get(format!("{}/api/health", api.base)).send().await.is_err() {
        assert!(start.elapsed() < Duration::from_secs(15));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let assistant = token(&state, "assistant", "message");
    let approver = token(&state, "assistant-approve", "approve");

    // 0. the command cannot be handed down without its approval
    api.say("sans-accord").await;
    api.wait_event("refused grant", |e| e["kind"] == "message" && e["text"].as_str().unwrap_or("").starts_with("REFUS") && e["text"].as_str().unwrap().contains("hors de vos propres droits")).await;

    // 1. a run climbs to the master and waits; nothing has run yet
    api.say("premier").await;
    let asked = api.pending(&assistant, "envoyeur-un").await;
    assert_eq!(asked["ask"]["args"], json!(["un"]));
    assert_eq!(asked["ask"]["reason"], "envoi de un");
    assert_eq!(asked["via"], "envoyeur-un");
    api.wait_event("approval in the journal", |e| e["kind"] == "approval" && e["text"].as_str().unwrap().contains("envoyeur-un")).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!sent.join("un").exists(), "ran before anyone approved");
    let id = asked["id"].as_str().unwrap();
    // a message token cannot approve; a bad decision is refused
    assert_eq!(api.call(&assistant, "POST", &format!("/api/approvals/{id}"), Some(json!({ "decision": "approve" }))).await.0, 403);
    assert_eq!(api.call(&approver, "POST", &format!("/api/approvals/{id}"), Some(json!({ "decision": "oui" }))).await.0, 400);
    // the person's yes, relayed by the assistant
    let (status, answered) = api.call(&approver, "POST", &format!("/api/approvals/{id}"), Some(json!({ "decision": "approve" }))).await;
    assert_eq!(status, 200, "{answered}");
    assert_eq!((answered["state"].as_str(), answered["answered_by"].as_str()), (Some("approved"), Some("assistant-approve")));
    api.wait_event("sent", |e| e["kind"] == "report" && e["text"].as_str().unwrap_or("").contains("ENVOYE")).await;
    assert!(sent.join("un").exists());
    // answered once only
    assert_eq!(api.call(&approver, "POST", &format!("/api/approvals/{id}"), Some(json!({ "decision": "refuse" }))).await.0, 400);

    // 2. a refusal: the command does not run, and the agent is told why
    api.say("second").await;
    let asked = api.pending(&approver, "envoyeur-deux").await;
    let id = asked["id"].as_str().unwrap();
    let (status, _) = api.call(&approver, "POST", &format!("/api/approvals/{id}"), Some(json!({ "decision": "refuse", "note": "pas aujourd'hui" }))).await;
    assert_eq!(status, 200);
    api.wait_event("not sent", |e| e["kind"] == "report" && e["text"].as_str().unwrap_or("").contains("NON-ENVOYE") && e["text"].as_str().unwrap().contains("pas aujourd'hui")).await;
    assert!(!sent.join("deux").exists());
}
