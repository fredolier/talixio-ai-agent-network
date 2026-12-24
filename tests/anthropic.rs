//! Claude through Anthropic's own API: what is sent, and what is made of each kind of answer. A real
//! provider, and a fake server that keeps the requests it receives.

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};

use talixio_agent::config::RootConfig;
use talixio_agent::model::{Block, Message, ModelRequest, Providers, Role, ToolSpec};

#[derive(Default)]
struct Server {
    seen: Mutex<Vec<(HeaderMap, Value)>>,
    /// The answers to give, the next one last.
    answers: Mutex<Vec<(u16, Value)>>,
}

async fn messages(State(server): State<Arc<Server>>, headers: HeaderMap, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
    server.seen.lock().unwrap().push((headers, body));
    let (status, answer) = server.answers.lock().unwrap().pop().expect("a call the test did not expect");
    (StatusCode::from_u16(status).unwrap(), Json(answer))
}

/// A provider under the alias `main`, on a fake server. `extra`: more lines of `[models.main]`.
async fn provider(dir: &std::path::Path, model: &str, extra: &str) -> (Providers, Arc<Server>) {
    let server = Arc::new(Server::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route("/v1/messages", post(messages)).with_state(server.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let key = dir.join("key");
    std::fs::write(&key, "sk-test-key\n").unwrap();
    talixio_agent::os::make_private(&key).unwrap();
    let config = dir.join("talixio.toml");
    let text = format!(
        "model = \"main\"\nstate_dir = {:?}\n[models.main]\nprovider = \"anthropic\"\nbase_url = \"http://{addr}/\"\nmodel = \"{model}\"\napi_key_file = {key:?}\n{extra}",
        dir.join("state")
    );
    std::fs::write(&config, text).unwrap();
    (Providers::from_config(&RootConfig::load(&config).unwrap().models).unwrap(), server)
}

fn user(content: Vec<Block>) -> Message {
    Message { role: Role::User, content, raw: None }
}

fn ask(messages: Vec<Message>, tools: Vec<ToolSpec>) -> ModelRequest {
    ModelRequest { model: "main".into(), system: "Be brief.".into(), messages, tools }
}

fn hello() -> ModelRequest {
    ask(vec![user(vec![Block::Text { text: "hello".into() }])], vec![])
}

#[tokio::test]
async fn a_conversation_with_tools_and_images_is_sent_in_the_shape_the_api_expects() {
    let tmp = tempfile::tempdir().unwrap();
    let (providers, server) = provider(tmp.path(), "claude-opus-5-5", "effort = \"high\"\nmax_tokens = 1234\n").await;
    let answer = json!({ "stop_reason": "end_turn", "content": [{ "type": "text", "text": "done" }],
        "usage": { "input_tokens": 7, "output_tokens": 2, "cache_creation_input_tokens": 4 } });
    server.answers.lock().unwrap().push((200, answer));

    // a tool call this program kept without the provider's own copy, as after a change of model
    let call = Message {
        role: Role::Assistant,
        content: vec![Block::ToolUse { id: "t1".into(), name: "read_file".into(), input: json!({ "path": "/a" }) }],
        raw: None,
    };
    let result = user(vec![
        Block::ToolResult { tool_use_id: "t1".into(), content: "refused".into(), is_error: true },
        Block::Image { media_type: "image/png".into(), data: "AAAA".into() },
    ]);
    let tool = ToolSpec { name: "read_file".into(), description: "Reads a file".into(), parameters: json!({ "type": "object" }) };
    let start = user(vec![Block::Text { text: "read /a".into() }]);
    let response = providers.complete("test", &ask(vec![start, call, result], vec![tool])).await.unwrap();
    assert_eq!(response.message.text(), "done");
    assert_eq!((response.usage.input, response.usage.output, response.usage.cache_write), (7, 2, 4));

    let (headers, body) = server.seen.lock().unwrap().pop().unwrap();
    assert_eq!(headers["x-api-key"], "sk-test-key", "the key, without the line break of its file");
    assert_eq!(headers["anthropic-version"], talixio_agent::model::anthropic::API_VERSION);
    assert_eq!((&body["model"], &body["max_tokens"]), (&json!("claude-opus-5-5"), &json!(1234)));
    assert_eq!(body["system"][0]["text"], "Be brief.");
    assert_eq!(body["output_config"]["effort"], "high");
    assert_eq!(body["tools"], json!([{ "name": "read_file", "description": "Reads a file", "input_schema": { "type": "object" } }]));
    assert_eq!(body["messages"][1], json!({ "role": "assistant", "content": [{ "type": "tool_use", "id": "t1", "name": "read_file", "input": { "path": "/a" } }] }));
    assert_eq!(
        body["messages"][2]["content"],
        json!([
            { "type": "tool_result", "tool_use_id": "t1", "content": "refused", "is_error": true },
            { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "AAAA" } }
        ])
    );
}

#[tokio::test]
async fn another_model_takes_over_a_refusal_only_where_it_exists_and_was_not_turned_off() {
    let done = json!({ "stop_reason": "end_turn", "content": [{ "type": "text", "text": "ok" }] });
    for (model, extra, expected) in [
        ("claude-opus-5-5", "", true),
        ("claude-opus-5-5", "refusal_fallback = false\n", false),
        ("claude-haiku-5-5", "", false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (providers, server) = provider(tmp.path(), model, extra).await;
        server.answers.lock().unwrap().push((200, done.clone()));
        providers.complete("test", &hello()).await.unwrap();
        let (headers, body) = server.seen.lock().unwrap().pop().unwrap();
        assert_eq!(headers.contains_key("anthropic-beta"), expected, "{model} {extra}");
        assert_eq!(body.get("fallbacks").is_some(), expected, "{model} {extra}");
        assert!(body.get("tools").is_none() && body.get("output_config").is_none(), "nothing the configuration did not ask for");
    }
}

#[tokio::test]
async fn an_answer_that_cannot_be_used_is_an_error_and_never_half_an_action() {
    let tmp = tempfile::tempdir().unwrap();
    let (providers, server) = provider(tmp.path(), "claude-haiku-5-5", "").await;
    let cut = |content: Value| json!({ "stop_reason": "max_tokens", "content": content });
    let answer = |status: u16, body: Value| server.answers.lock().unwrap().push((status, body));

    // cut in the middle of a tool call: its arguments may be incomplete, so it must not run
    answer(200, cut(json!([{ "type": "tool_use", "id": "t", "name": "write_file", "input": {} }])));
    assert!(providers.complete("test", &hello()).await.unwrap_err().to_string().contains("max_tokens"));
    // cut in the middle of a text: still a text
    answer(200, cut(json!([{ "type": "text", "text": "half" }])));
    assert_eq!(providers.complete("test", &hello()).await.unwrap().message.text(), "half");
    // a refused key: told as the provider says it, and not tried again
    answer(401, json!({ "error": { "message": "invalid x-api-key" } }));
    let error = providers.complete("test", &hello()).await.unwrap_err().to_string();
    assert!(error.contains("401") && error.contains("invalid x-api-key"), "{error}");
    assert_eq!(server.seen.lock().unwrap().len(), 3);
    // an overload is tried again
    answer(200, json!({ "stop_reason": "end_turn", "content": [{ "type": "text", "text": "back" }] }));
    answer(529, json!({ "error": { "message": "overloaded" } }));
    assert_eq!(providers.complete("test", &hello()).await.unwrap().message.text(), "back");
}

#[test]
fn a_model_without_a_key_stops_the_configuration() {
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().join("talixio.toml");
    let text = format!("model = \"main\"\nstate_dir = {:?}\n[models.main]\nprovider = \"anthropic\"\nmodel = \"claude-haiku-5-5\"\n", tmp.path().join("state"));
    std::fs::write(&config, text).unwrap();
    let refused = RootConfig::load(&config).and_then(|cfg| Providers::from_config(&cfg.models).map(|_| ()));
    assert!(refused.unwrap_err().to_string().contains("clé"));
}
