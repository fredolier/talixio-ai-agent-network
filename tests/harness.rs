//! The harness in the real loop of an agent, with a scripted model that never gets out of its rut: what
//! the model is sent, and how often a tool really runs.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::{extract::State, http::StatusCode, routing::post, Json, Router};
use serde_json::{json, Value};

use talixio_agent::agent;
use talixio_agent::config::{prepare_state_dir, RootConfig};
use talixio_agent::model::Providers;
use talixio_agent::node::{Input, Node};

/// Every request the model received, and the call it always makes.
struct Script {
    call: Value,
    times: usize,
    /// The requests it refuses, by their number from 1.
    refuses: Vec<usize>,
    seen: Mutex<Vec<Value>>,
}

async fn stubborn(State(script): State<Arc<Script>>, Json(body): Json<Value>) -> Result<Json<Value>, StatusCode> {
    let mut seen = script.seen.lock().unwrap();
    seen.push(body);
    if script.refuses.contains(&seen.len()) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let message = if seen.len() > script.times {
        json!({ "role": "assistant", "content": "I stop." })
    } else {
        json!({ "role": "assistant", "content": null, "tool_calls": [{ "id": format!("c{}", seen.len()), "type": "function", "function": { "name": "read_file", "arguments": script.call.to_string() } }] })
    };
    Ok(Json(json!({ "choices": [{ "message": message }], "usage": { "prompt_tokens": 1, "completion_tokens": 1 } })))
}

/// A master that reads `file` again and again: what its model was sent, once it has stopped, and
/// the journal of what the harness did.
async fn run(dir: &Path, harness: &str, file: &str, times: usize) -> (Vec<Value>, Vec<String>) {
    run_refused(dir, harness, file, times, &[]).await
}

/// The same, with requests the model refuses: the person says « Go on. » after each, and after a turn cut at its last step.
async fn run_refused(dir: &Path, harness: &str, file: &str, times: usize, refuses: &[usize]) -> (Vec<Value>, Vec<String>) {
    let work = dir.join("work");
    let script = Arc::new(Script { call: json!({ "path": work.join(file) }), times, refuses: refuses.to_vec(), seen: Mutex::default() });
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
    let mut resumed = 0;
    tokio::time::timeout(Duration::from_secs(30), async {
        while !journal.after(0, usize::MAX).iter().any(|e| e.kind == "message" && e.text == "I stop.") {
            let failed = journal.after(0, usize::MAX).iter().filter(|e| e.kind == "error").count();
            // one error at the model's side and one at the agent's, both this node here
            let cut = journal.after(0, usize::MAX).iter().filter(|e| e.kind == "message" && e.text.contains("limite d'étapes")).count();
            while resumed < failed / 2 + cut {
                node.inbox.send(Input::User("Go on.".into())).unwrap();
                resumed += 1;
            }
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

/// Seen on a real provider: a call lost in the middle of a mission, and the agent no longer knew what it had been asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_that_fails_does_not_make_the_agent_forget() {
    let said = |request: &Value| request["messages"].to_string();
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    std::fs::create_dir(base.join("work")).unwrap();
    std::fs::write(base.join("work/note.txt"), "what it read").unwrap();
    let (seen, _) = run_refused(&base, "", "note.txt", 1, &[2]).await;
    assert_eq!(seen.len(), 3);
    let last = seen.last().unwrap();
    assert!(said(last).contains("Read it.") && said(last).contains("Go on."), "{last:#}");
    assert_eq!(results(last), ["what it read"]);

    // refused a second time: it is the step itself the model cannot read. It goes, the mission stays
    let other = tempfile::tempdir().unwrap();
    let base = other.path().canonicalize().unwrap();
    std::fs::create_dir(base.join("work")).unwrap();
    std::fs::write(base.join("work/note.txt"), "what it read").unwrap();
    let (seen, _) = run_refused(&base, "", "note.txt", 1, &[2, 3]).await;
    let last = seen.last().unwrap();
    assert!(said(last).contains("Read it.") && said(last).contains("It had called: read_file"), "{last:#}");
    assert!(results(last).is_empty() && seen.len() == 4, "{last:#}");
    // what the person said meanwhile was not the step: it is still there, the first time and the second
    assert_eq!(said(last).matches("Go on.").count(), 2, "{last:#}");
}

/// Found by a review: a turn that ends on the last step allowed leaves results no model has read. Refused, they were sent for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_cut_at_its_last_step_can_still_be_taken_back() {
    const STEPS: usize = 60;
    let said = |request: &Value| request["messages"].to_string();
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    std::fs::create_dir(base.join("work")).unwrap();
    std::fs::write(base.join("work/note.txt"), "what it read").unwrap();
    // refused with its last results, then with the messages alone, then heard
    let (seen, _) = run_refused(&base, "off = [\"repeat\"]", "note.txt", STEPS, &[STEPS + 1, STEPS + 2]).await;
    let last = seen.last().unwrap();
    assert_eq!(seen.len(), STEPS + 3);
    assert_eq!(results(&seen[STEPS]).len(), STEPS);
    assert_eq!(results(last).len(), STEPS - 1, "the step no model read is gone, the others stay");
    assert!(said(last).contains("It had called: read_file") && said(last).contains("were taken out"), "{}", last["messages"].as_array().unwrap().last().unwrap());
}
