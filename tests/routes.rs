//! Routes over several providers (PRD: quotas, priorities, the EU rule): a real master and three
//! fake model servers. The first allowed model under its daily cap answers; one that fails hands
//! over to the next; a route that says Europe only never reaches a model outside Europe.

use axum::{extract::Path, routing::post, Json, Router};
use serde_json::{json, Value};

use talixio_agent::config::{prepare_state_dir, RootConfig};
use talixio_agent::model::{Block, Message, ModelRequest, Providers, Role};
use talixio_agent::node::Node;

/// `/down/...` refuses every call (a 400: no retry); `/<name>/...` answers with its name.
async fn fake(Path(name): Path<String>, Json(body): Json<Value>) -> (axum::http::StatusCode, Json<Value>) {
    if name == "down" {
        return (axum::http::StatusCode::BAD_REQUEST, Json(json!({ "error": { "message": "refused" } })));
    }
    let raw_seen = body["messages"].as_array().unwrap().iter().any(|m| m.get("provider_state").is_some());
    let text = format!("{name}{}", if raw_seen { " saw raw" } else { "" });
    (axum::http::StatusCode::OK, Json(json!({ "choices": [{ "message": { "role": "assistant", "content": text } }], "usage": { "prompt_tokens": 10, "completion_tokens": 5 } })))
}

fn ask(model: &str) -> ModelRequest {
    let raw = json!({ "role": "assistant", "content": "earlier", "provider_state": "x" });
    ModelRequest {
        model: model.into(),
        system: String::new(),
        messages: vec![
            Message { role: Role::User, content: vec![Block::Text { text: "hello".into() }], raw: None },
            Message { role: Role::Assistant, content: vec![Block::Text { text: "earlier".into() }], raw: Some(raw) },
            Message { role: Role::User, content: vec![Block::Text { text: "again".into() }], raw: None },
        ],
        tools: vec![],
    }
}

fn text(r: &talixio_agent::model::ModelResponse) -> String {
    r.message.content.iter().filter_map(|b| if let Block::Text { text } = b { Some(text.clone()) } else { None }).collect()
}

#[tokio::test]
async fn a_route_takes_the_first_allowed_model_under_its_cap() {
    let tmp = tempfile::tempdir().unwrap();
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = server.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(server, Router::new().route("/{name}/v1/chat/completions", post(fake))).await.unwrap() });
    let model = |alias: &str, path: &str, extra: &str| format!("[models.{alias}]\nprovider = \"openai\"\nbase_url = \"http://{addr}/{path}/v1\"\nmodel = \"m\"\n{extra}");
    let text_cfg = format!(
        "model = \"world\"\nstate_dir = {:?}\n{}{}{}{}[routes.smart]\nmodels = [\"broken\", \"world\", \"eu\"]\n[routes.private]\nmodels = [\"world\", \"broken\", \"eu\"]\neurope_only = true\n[routes.nowhere]\nmodels = [\"world\"]\neurope_only = true\n",
        tmp.path().join("state"),
        model("broken", "down", "europe = false\n"),
        model("world", "world", "europe = false\nmax_calls_per_day = 2\n"),
        model("eu", "eu", "europe = true\n"),
        model("capped", "capped", "max_tokens_per_day = 10\n"),
    );
    let config = tmp.path().join("talixio.toml");
    std::fs::write(&config, text_cfg).unwrap();
    let mut cfg = RootConfig::load(&config).unwrap();
    cfg.state_dir = prepare_state_dir(&cfg.state_dir).unwrap();
    assert!(cfg.capabilities.models.contains(&"smart".to_string()), "a route is granted like a model");
    let providers = Providers::from_config(&cfg.models).unwrap();
    providers.set_routes(&cfg.routes).unwrap();
    assert_eq!(providers.natures().get("smart").map(String::as_str), Some("llm"));
    let (node, _inbox) = Node::new_root(&cfg, providers).unwrap();

    // the first model fails: the next answers; a provider's own copy of an earlier answer is not sent
    let r = node.complete("test", ask("smart")).await.unwrap();
    assert_eq!(text(&r), "world");
    // a direct call keeps it: same model, same provider
    assert_eq!(text(&node.complete("test", ask("world")).await.unwrap()), "world saw raw");
    // `world` is now at its cap of 2 calls today, and `broken` rests a minute after failing:
    // the route goes on to the next model without calling either
    assert_eq!(text(&node.complete("test", ask("smart")).await.unwrap()), "eu");
    let refused = node.complete("test", ask("world")).await.unwrap_err();
    assert!(refused.contains("daily cap") && refused.contains("2 calls today"), "{refused}");
    // Europe only: the models outside Europe are never called, first in the list or not
    assert_eq!(text(&node.complete("test", ask("private")).await.unwrap()), "eu");
    let none = node.complete("test", ask("nowhere")).await.unwrap_err();
    assert!(none.contains("no model of the route"), "{none}");
    // a token cap counts too: 15 tokens after one call, cap 10
    node.complete("test", ask("capped")).await.unwrap();
    assert!(node.complete("test", ask("capped")).await.unwrap_err().contains("tokens today"));
    // the spend is counted under the model that answered, never the route
    let spend = node.store.spend(talixio_agent::now_ms() / 86_400_000);
    assert!(spend.iter().all(|(_, l)| !["smart", "private", "nowhere"].contains(&l.alias.as_str())), "{spend:?}");
    let calls = |alias: &str| spend.iter().find(|(_, l)| l.alias == alias).map_or(0, |(_, l)| l.calls);
    assert_eq!((calls("broken"), calls("world"), calls("eu")), (1, 2, 2));
    // the hand-over is in the journal
    let journal = node.activity.as_ref().unwrap().after(0, 1000);
    assert!(journal.iter().any(|e| e.text.contains("route smart answered by world (passed: broken: failed)")), "{journal:?}");
}

#[test]
fn a_route_is_checked_when_the_configuration_loads() {
    let tmp = tempfile::tempdir().unwrap();
    let base = "[models.a]\nprovider = \"openai\"\nbase_url = \"http://127.0.0.1:9/v1\"\nmodel = \"m\"\n[models.t]\nprovider = \"openai\"\nbase_url = \"http://127.0.0.1:9/v1\"\nmodel = \"w\"\nnature = \"transcription\"\n";
    for (routes, error) in [
        ("[routes.r]\nmodels = [\"zzz\"]\n", "no model"),
        ("[routes.r]\nmodels = [\"t\"]\n", "conversation"),
        ("[routes.a]\nmodels = [\"a\"]\n", "already has this alias"),
        ("[routes.r]\nmodels = []\n", "one to eight"),
        ("[routes.r]\nmodels = [\"a\", \"a\"]\n", "twice"),
    ] {
        let config = tmp.path().join("c.toml");
        std::fs::write(&config, format!("state_dir = {:?}\n{base}{routes}", tmp.path().join("s"))).unwrap();
        let err = format!("{:#}", RootConfig::load(&config).unwrap_err());
        assert!(err.contains(error), "{routes}: {err}");
    }
}
