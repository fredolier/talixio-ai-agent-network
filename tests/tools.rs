//! The tools as an agent calls them, by name with JSON: what the files' tools reach, what is refused
//! before anything runs, and a run that waits for a person who never answers.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use talixio_agent::approvals::{self, Ask};
use talixio_agent::config::{prepare_state_dir, RootConfig};
use talixio_agent::model::Providers;
use talixio_agent::node::Node;
use talixio_agent::tools::execute;

/// A master that may read and write `<dir>/work`, and nothing else. No model is called here.
fn master(dir: &Path) -> Arc<Node> {
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let config = dir.join("talixio.toml");
    let text = format!(
        "model = \"main\"\nstate_dir = {:?}\n[models.main]\nprovider = \"openai\"\nbase_url = \"http://127.0.0.1:9/v1\"\nmodel = \"fake\"\n[capabilities]\nfs_read = [{work:?}]\nfs_write = [{work:?}]\n",
        dir.join("state")
    );
    std::fs::write(&config, text).unwrap();
    let mut cfg = RootConfig::load(&config).unwrap();
    cfg.state_dir = prepare_state_dir(&cfg.state_dir).unwrap();
    Node::new_root(&cfg, Providers::from_config(&cfg.models).unwrap()).unwrap().0
}

async fn refused(node: &Arc<Node>, tool: &str, input: Value) -> String {
    execute(node, tool, &input).await.expect_err(&format!("{tool} accepted {input}"))
}

#[cfg(unix)]
#[tokio::test]
async fn the_file_tools_stay_in_the_folders_of_the_agent() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let node = master(&base);
    let work = base.join("work");
    let at = |rel: &str| json!({ "path": work.join(rel) });

    assert_eq!(execute(&node, "list_dir", &json!({ "path": work })).await.unwrap(), "(dossier vide)");
    execute(&node, "make_dir", &at("b/deep")).await.unwrap();
    let mut note = at("a.txt");
    note["content"] = json!("hello");
    execute(&node, "write_file", &note).await.unwrap();
    assert_eq!(execute(&node, "list_dir", &json!({ "path": work })).await.unwrap(), "a.txt\nb/");
    assert_eq!(execute(&node, "read_file", &at("a.txt")).await.unwrap(), "hello");

    // outside: refused by each tool, and nothing is left there
    let outside = base.join("other");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("secret"), "s").unwrap();
    refused(&node, "list_dir", json!({ "path": outside })).await;
    refused(&node, "read_file", json!({ "path": outside.join("secret") })).await;
    refused(&node, "read_file", at("../other/secret")).await;
    refused(&node, "write_file", json!({ "path": outside.join("new"), "content": "x" })).await;
    // the directories on the way are made where the agent may write, and nowhere else
    execute(&node, "write_file", &json!({ "path": work.join("new/deep/note"), "content": "x" })).await.unwrap();
    assert_eq!(std::fs::read_to_string(work.join("new/deep/note")).unwrap(), "x");
    refused(&node, "write_file", json!({ "path": outside.join("new/note"), "content": "x" })).await;
    refused(&node, "write_file", json!({ "path": work.join("../elsewhere/note"), "content": "x" })).await;
    refused(&node, "make_dir", json!({ "path": outside.join("dir") })).await;
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1);
    // the master's own state (its token, its journal) is never read, whatever the rights
    refused(&node, "list_dir", json!({ "path": base.join("state") })).await;

    // what is not a file, what is too large, and a path that would never end
    refused(&node, "read_file", at("b")).await;
    refused(&node, "write_file", json!({ "path": work.join("b"), "content": "x" })).await;
    std::fs::write(work.join("large"), vec![b'x'; 256 * 1024 + 1]).unwrap();
    assert!(refused(&node, "read_file", at("large")).await.contains("maximum"));
    refused(&node, "make_dir", at(&"d/".repeat(18))).await;
    assert!(!work.join("d").exists());
}

#[tokio::test]
async fn a_tool_that_is_not_there_or_not_well_called_does_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let node = master(&tmp.path().canonicalize().unwrap());
    assert!(refused(&node, "format_disk", json!({})).await.contains("format_disk"));
    refused(&node, "read_file", json!("a string")).await;
    refused(&node, "read_file", json!({})).await;
    // no command was granted: none runs
    refused(&node, "run_command", json!({ "program": "/bin/sh", "args": ["-c", "true"] })).await;
    refused(&node, "run_command", json!({ "program": "/bin/sh", "args": "-c true" })).await;
}

/// A run asked for, whose person never answers: it does not start. Too many of them: the next is
/// refused at once, instead of a list nobody can read.
#[tokio::test]
async fn an_approval_without_an_answer_is_a_no() {
    let tmp = tempfile::tempdir().unwrap();
    let node = master(&tmp.path().canonicalize().unwrap());
    let ask = |args: Vec<String>| Ask { agent: "a".into(), program: "/opt/send".into(), args, reason: String::new() };

    let hidden = approvals::wait(&node, ask(vec!["subject\nBcc: x@example.org".into()]), String::new()).await.unwrap_err();
    assert!(hidden.contains("cannot be shown"), "{hidden}");
    assert_eq!(approvals::list(&node)["pending"], 0);

    let waiting: Vec<_> = (0..approvals::MAX_PENDING)
        .map(|n| {
            let (node, ask) = (node.clone(), ask(vec![n.to_string()]));
            tokio::spawn(async move { approvals::wait(&node, ask, String::new()).await })
        })
        .collect();
    tokio::time::timeout(Duration::from_secs(20), async {
        while approvals::list(&node)["pending"] != approvals::MAX_PENDING {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("they never all wait");
    let one_more = approvals::wait(&node, ask(vec!["more".into()]), String::new()).await.unwrap_err();
    assert!(one_more.contains("already waiting"), "{one_more}");

    // no answer will come any more, as when the delay is over
    let id = approvals::list(&node)["approvals"][0]["id"].as_str().unwrap().to_string();
    node.approvals.lock().unwrap().clear();
    for run in waiting {
        let error = run.await.unwrap().unwrap_err();
        assert!(error.contains("it was not started"), "{error}");
    }
    let list = approvals::list(&node);
    assert_eq!(list["pending"], 0);
    assert!(list["approvals"].as_array().unwrap().iter().all(|r| r["state"] == "expired"), "{list}");
    // and a yes that comes too late changes nothing
    assert!(approvals::answer(&node, &id, &json!({ "decision": "approve" }), "owner").unwrap_err().contains("no longer waiting"));
}
