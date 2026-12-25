//! The harness in the real loop of an agent, with a scripted model that never gets out of its rut: what
//! the model is sent, and how often a tool really runs.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::{extract::State, routing::post, Json, Router};
use serde_json::{json, Value};

use talixio_agent::agent;
use talixio_agent::config::{prepare_state_dir, RootConfig};
use talixio_agent::model::Providers;
use talixio_agent::node::{Input, Node};

/// Every request the model received, and the call it always makes.
struct Script {
    call: Value,
    times: usize,
    seen: Mutex<Vec<Value>>,
}

async fn stubborn(State(script): State<Arc<Script>>, Json(body): Json<Value>) -> Json<Value> {
    let mut seen = script.seen.lock().unwrap();
    seen.push(body);
    let message = if seen.len() > script.times {
        json!({ "role": "assistant", "content": "I stop." })
    } else {
        json!({ "role": "assistant", "content": null, "tool_calls": [{ "id": format!("c{}", seen.len()), "type": "function", "function": { "name": "read_file", "arguments": script.call.to_string() } }] })
    };
    Json(json!({ "choices": [{ "message": message }], "usage": { "prompt_tokens": 1, "completion_tokens": 1 } }))
}

/// A master that reads `file` again and again: what its model was sent, once it has stopped, and
/// the journal of what the harness did.
async fn run(dir: &Path, harness: &str, file: &str, times: usize) -> (Vec<Value>, Vec<String>) {
    let work = dir.join("work");
    let script = Arc::new(Script { call: json!({ "path": work.join(file) }), times, seen: Mutex::default() });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model = listener.local_addr().unwrap();
    let app = Router::new().route("/v1/chat/completions", post(stubborn)).with_state(script.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let config = dir.join("talixio.toml");
    let text = format!(
        "model = \"main\"\nstate_dir = {:?}\n[harness]\n{harness}\n[models.main]\nprovider = \"openai\"\nbase_url = \"http://{model}/v1\"\nmodel = \"fake\"\n[capabilities]\nfs_read = [{work:?}]\n",
        dir.join("state")
    );
    std::fs::write(&config, text).unwrap();
    let mut cfg = RootConfig::load(&config).unwrap();
    cfg.state_dir = prepare_state_dir(&cfg.state_dir).unwrap();
    let (node, inbox) = Node::new_root(&cfg, Providers::from_config(&cfg.models).unwrap()).unwrap();
    tokio::spawn(agent::run_agent(node.clone(), inbox));
    node.inbox.send(Input::User("Read it.".into())).unwrap();
    let journal = node.activity.as_ref().unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        while !journal.after(0, usize::MAX).iter().any(|e| e.kind == "message" && e.text == "I stop.") {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the turn never ended");
    let did = journal.after(0, usize::MAX).into_iter().filter(|e| e.kind == "harness").map(|e| e.text).collect();
    let seen = script.seen.lock().unwrap().clone();
    (seen, did)
}

fn results(request: &Value) -> Vec<String> {
    let messages = request["messages"].as_array().unwrap();
    messages.iter().filter(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap().to_string()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_conversation_stays_under_its_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    std::fs::create_dir(base.join("work")).unwrap();
    std::fs::write(base.join("work/long.txt"), "a line of text\n".repeat(1_000)).unwrap(); // 15,000 bytes
    let (seen, did) = run(&base, "context_tokens = 25000", "long.txt", 20).await;
    assert_eq!(seen.len(), 21);
    let longest = seen.iter().map(|request| results(request).iter().map(String::len).sum::<usize>()).max().unwrap();
    assert!(longest <= 100_000, "{longest}");
    assert!(did.iter().all(|line| line.starts_with("fold")) && did.len() >= 2, "{did:?}");
    let last = results(seen.last().unwrap());
    assert_eq!(last.len(), 20, "each call keeps an answer");
    assert!(last[0].contains("cut to keep") && last[19].len() == 15_000);

    // the same, without this part: the conversation only grows
    let other = tempfile::tempdir().unwrap();
    let base = other.path().canonicalize().unwrap();
    std::fs::create_dir(base.join("work")).unwrap();
    std::fs::write(base.join("work/long.txt"), "a line of text\n".repeat(1_000)).unwrap();
    let (seen, did) = run(&base, "context_tokens = 25000\noff = [\"fold\"]", "long.txt", 20).await;
    assert!(did.is_empty());
    assert_eq!(results(seen.last().unwrap()).iter().map(String::len).sum::<usize>(), 300_000);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_that_only_fails_is_run_five_times_at_most() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    std::fs::create_dir(base.join("work")).unwrap();
    let (seen, did) = run(&base, "", "absent.txt", 9).await;
    let last = results(seen.last().unwrap());
    assert_eq!(last.iter().filter(|text| text.contains("not run")).count(), 4, "{last:?}");
    assert_eq!(did.len(), 4, "{did:?}");
    assert!(last[2].contains("3 times") && !last[1].contains("times"), "{last:?}");
}
