//! A parent takes files from its child over the link: real master, real child, fake model.
//! A directory comes up byte for byte; what the child's agent may not read does not; nothing
//! that exists is replaced; nothing half-received stays.
#![cfg(target_os = "linux")]

use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{extract::State, routing::post, Json, Router};
use serde_json::{json, Value};

const TOKEN: &str = "jeton-de-test-0123456789";

struct Ctx {
    data: String,
}

async fn fake_model(State(ctx): State<Arc<Ctx>>, Json(body): Json<Value>) -> Json<Value> {
    let data = &ctx.data;
    let messages = body["messages"].as_array().unwrap();
    let system = messages[0]["content"].as_str().unwrap();
    let master = system.contains("Tu es « maître »");
    let last = messages.last().unwrap();
    let role = last["role"].as_str().unwrap();
    let text = last["content"].as_str().unwrap_or("");
    let call = |name: &str, args: Value| {
        json!({ "role": "assistant", "content": null, "tool_calls": [
            { "id": "call_1", "type": "function", "function": { "name": name, "arguments": args.to_string() } }
        ] })
    };
    let say = |text: &str| json!({ "role": "assistant", "content": text });
    let fetch = |path: &str, to: &str| call("fetch_from_agent", json!({ "agent": "auteur", "path": format!("{data}/{path}"), "to": format!("{data}/{to}") }));
    let user = text.contains("source=\"utilisateur\"");
    let message = match (master, role) {
        (true, "user") if user && text.contains("demarre") => call("spawn_agent", json!({
            "name": "auteur", "role": "auteur", "instructions": "Écris.",
            "objective": "Prépare le dossier.", "success_criteria": "Le dossier est prêt.",
            "capabilities": { "fs_read": [format!("{data}/src")], "max_tokens": 100000 }
        })),
        (true, "user") if text.contains("source=\"enfant\"") && text.contains("PRET") => fetch("src/pack", "in/pack"),
        (true, "user") if user && text.contains("un-fichier") => fetch("src/pack/guide.md", "in/deep/er/guide.md"),
        (true, "user") if user && text.contains("interdit") => fetch("secret", "in/secret"),
        (true, "user") if user && text.contains("lien") => fetch("src/linked", "in/linked"),
        (true, "user") if user && text.contains("existe") => fetch("src/pack", "in/pack"),
        (true, "user") if user && text.contains("dehors") => fetch("src/pack", "out/pack"),
        (true, "tool") if text.contains("now in") => say("RECU"),
        (true, "tool") if text.contains("créé") => say("créé"),
        (true, "tool") => say(&format!("REFUS {text}")),
        (true, _) => say("noté"),
        (false, "user") if text.contains("Mission") => call("finish_mission", json!({ "outcome": "achieved", "summary": "PRET", "evidence": "vu" })),
        (false, _) => say("j'attends"),
    };
    Json(json!({ "choices": [{ "message": message }], "usage": { "prompt_tokens": 10, "completion_tokens": 5 } }))
}

struct Api {
    http: reqwest::Client,
    base: String,
}

impl Api {
    async fn get(&self, path: &str) -> Value {
        self.http.get(format!("{}{path}", self.base)).bearer_auth(TOKEN).send().await.unwrap().json().await.unwrap()
    }
    async fn say(&self, text: &str) {
        let r = self.http.post(format!("{}/api/messages", self.base)).bearer_auth(TOKEN).json(&json!({ "text": text }));
        assert_eq!(r.send().await.unwrap().status(), 202);
    }
    async fn wait_event(&self, what: &str, matches: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let body = self.get("/api/activity?after=0&limit=5000").await;
            if let Some(event) = body["events"].as_array().unwrap().iter().find(|e| matches(e)) {
                return event.clone();
            }
            assert!(start.elapsed() < Duration::from_secs(40), "never seen: {what}\njournal: {body:#}");
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }
    /// Says something to the master and waits for the n-th refusal it reports.
    async fn refused(&self, word: &str, nth: usize, expect: &str) {
        self.say(word).await;
        let start = Instant::now();
        loop {
            let body = self.get("/api/activity?after=0&limit=5000").await;
            let seen: Vec<String> = body["events"].as_array().unwrap().iter().filter(|e| e["agent_name"] == "maître" && e["kind"] == "message").filter_map(|e| e["text"].as_str()).filter(|t| t.starts_with("REFUS")).map(String::from).collect();
            if seen.len() >= nth {
                assert!(seen[nth - 1].contains(expect), "{word}: expected « {expect} » in « {} »", seen[nth - 1]);
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(40), "no refusal for {word}\njournal: {body:#}");
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_parent_takes_files_from_its_child() {
    let tmp_guard = tempfile::tempdir().unwrap();
    let tmp = tmp_guard.path().canonicalize().unwrap();
    let data = tmp.join("data");
    std::fs::create_dir_all(data.join("src/pack/sub dir")).unwrap();
    std::fs::create_dir_all(data.join("src/linked")).unwrap();
    std::fs::create_dir_all(data.join("in")).unwrap();
    std::fs::create_dir_all(data.join("out")).unwrap();
    std::fs::write(data.join("secret"), "SECRET-42").unwrap();
    std::fs::write(data.join("src/pack/guide.md"), "# Guide\n").unwrap();
    std::fs::write(data.join("src/pack/empty"), "").unwrap();
    // larger than one piece, and not text
    let big: Vec<u8> = (0..500_000u32).map(|i| (i * 31 % 251) as u8).collect();
    std::fs::write(data.join("src/pack/sub dir/tool.bin"), &big).unwrap();
    std::fs::write(data.join("src/linked/plain"), "p").unwrap();
    std::os::unix::fs::symlink(data.join("secret"), data.join("src/linked/way-out")).unwrap();

    let ctx = Arc::new(Ctx { data: data.to_str().unwrap().to_string() });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_port = listener.local_addr().unwrap().port();
    let app = Router::new().route("/v1/chat/completions", post(fake_model)).with_state(ctx.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let config = tmp.join("talixio.toml");
    std::fs::write(&config, format!(r#"
model = "main"
listen = "127.0.0.1:{port}"
state_dir = {state:?}

[models.main]
provider = "openai"
base_url = "http://127.0.0.1:{model_port}/v1"
model = "faux"

[capabilities]
fs_read = [{data:?}]
fs_write = [{inbox:?}]
max_tokens = 5000000

[capabilities.spawn]
max_children = 2
max_depth = 1
"#, state = tmp.join("state"), inbox = data.join("in"))).unwrap();
    let _root = tokio::process::Command::new(env!("CARGO_BIN_EXE_talixio-agent"))
        .args(["root", "--config", config.to_str().unwrap()])
        .env("TALIXIO_API_TOKEN", TOKEN)
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let start = Instant::now();
    let fingerprint = loop {
        if let Ok(f) = std::fs::read_to_string(tmp.join("state/tls-fingerprint")) { break f; }
        assert!(start.elapsed() < Duration::from_secs(15));
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let pinned = talixio_agent::tls::pinned_client(&fingerprint).unwrap();
    let api = Api { http: reqwest::Client::builder().use_preconfigured_tls(pinned).build().unwrap(), base: format!("https://127.0.0.1:{port}") };
    while api.http.get(format!("{}/api/health", api.base)).send().await.is_err() {
        assert!(start.elapsed() < Duration::from_secs(15));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // 1. a directory comes up, byte for byte, sub-directory and empty file included
    api.say("demarre").await;
    api.wait_event("directory received", |e| e["agent_name"] == "maître" && e["kind"] == "message" && e["text"] == "RECU").await;
    assert_eq!(std::fs::read(data.join("in/pack/guide.md")).unwrap(), b"# Guide\n");
    assert_eq!(std::fs::read(data.join("in/pack/empty")).unwrap(), b"");
    assert_eq!(std::fs::read(data.join("in/pack/sub dir/tool.bin")).unwrap(), big);
    // the child's own journal says what its parent took
    api.wait_event("child's journal", |e| e["agent_name"] == "auteur" && e["kind"] == "link" && e["text"].as_str().unwrap().contains("the parent takes") && e["text"].as_str().unwrap().contains("3 file(s), 500008 bytes")).await;
    // received files are plain files, never programs
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(data.join("in/pack/sub dir/tool.bin")).unwrap().permissions().mode() & 0o111, 0);

    // 2. one file, into directories that do not exist yet
    api.say("un-fichier").await;
    let start = Instant::now();
    while std::fs::read(data.join("in/deep/er/guide.md")).ok().as_deref() != Some(b"# Guide\n".as_slice()) {
        assert!(start.elapsed() < Duration::from_secs(40), "single file never received");
        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    // 3. what the child's agent may not read stays where it is, even if the parent may read it
    api.refused("interdit", 1, "the child refused").await;
    assert!(!data.join("in/secret").exists());
    // 4. a directory with a link in it is refused whole
    api.refused("lien", 2, "link").await;
    assert!(!data.join("in/linked").exists());
    // 5. nothing that exists is replaced
    api.refused("existe", 3, "already exists").await;
    assert_eq!(std::fs::read(data.join("in/pack/guide.md")).unwrap(), b"# Guide\n");
    // 6. nor is anything written where the parent's agent may not write
    api.refused("dehors", 4, "hors des dossiers autorisés").await;
    assert!(!data.join("out/pack").exists());
}
