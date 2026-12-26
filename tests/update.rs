//! The update asked for through the API, on a real listener: who may ask, when it is refused, and that nothing but an
//! empty file ever leaves the master. What root does with it: `tests/fleet_update.rs`.

use std::sync::Arc;

use reqwest::StatusCode;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedReceiver;

use talixio_agent::access::{self, Scope};
use talixio_agent::config::{prepare_state_dir, RootConfig};
use talixio_agent::model::Providers;
use talixio_agent::node::{Input, Node};
use talixio_agent::{api, missions, releases, tls};

const OWNER: &str = "the-owner-token-0123456789abcdef";

struct Master {
    dir: tempfile::TempDir,
    node: Arc<Node>,
    _inbox: UnboundedReceiver<Input>,
    http: reqwest::Client,
    base: String,
}

impl Master {
    async fn start() -> Master {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        let text = format!(
            "model = \"main\"\nstate_dir = {:?}\nupdate_status = {:?}\n[models.main]\nprovider = \"openai\"\nbase_url = \"http://127.0.0.1:9/v1\"\nmodel = \"fake\"\n",
            path("state"),
            path("update.json")
        );
        std::fs::write(path("talixio.toml"), text).unwrap();
        let mut cfg = RootConfig::load(&path("talixio.toml")).unwrap();
        cfg.state_dir = prepare_state_dir(&cfg.state_dir).unwrap();
        let (node, inbox) = Node::new_root(&cfg, Providers::from_config(&cfg.models).unwrap()).unwrap();
        let identity = tls::ephemeral().unwrap();
        let pin = identity.fingerprint.clone();
        let addr = api::start_listener(node.clone(), ([127, 0, 0, 1], 0).into(), Some(OWNER.into()), identity).await.unwrap();
        let http = reqwest::Client::builder().use_preconfigured_tls(tls::pinned_client(&pin).unwrap()).build().unwrap();
        Master { dir, node, _inbox: inbox, http, base: format!("https://{addr}/api/update") }
    }

    /// What root wrote last.
    fn status(&self, status: Value) {
        std::fs::write(self.dir.path().join("update.json"), status.to_string()).unwrap();
    }

    async fn view(&self) -> Value {
        self.http.get(&self.base).bearer_auth(OWNER).send().await.unwrap().json().await.unwrap()
    }

    async fn ask(&self, token: &str) -> (StatusCode, String) {
        let r = self.http.post(&self.base).bearer_auth(token).json(&json!({ "version": "0.0.1", "url": "https://elsewhere.example" })).send().await.unwrap();
        (r.status(), r.text().await.unwrap())
    }

    fn wanted(&self) -> std::path::PathBuf {
        self.node.state_dir.join("update-wanted")
    }

    async fn refused(&self, token: &str, status: StatusCode, word: &str) {
        let before = self.wanted().symlink_metadata().is_ok();
        let (got, text) = self.ask(token).await;
        assert!(got == status && text.contains(word), "{word}: {got} {text}");
        assert_eq!(self.wanted().symlink_metadata().is_ok(), before, "{word}: a request was written");
    }
}

#[tokio::test]
async fn off_until_the_machine_says_otherwise() {
    let m = Master::start().await;
    assert_eq!(m.view().await, json!({ "version": releases::VERSION, "mode": "off", "at_work": ["maître"] }));
    m.refused(OWNER, StatusCode::BAD_REQUEST, "fleet-auto button").await;
    // unreadable, or of a mode that does not exist: off too
    for text in [json!({ "mode": "off" }), json!({ "mode": "always" }), json!([]), json!({ "mode": "auto", "detail": "x".repeat(20_000) })] {
        m.status(text);
        assert_eq!(m.view().await["mode"], "off");
        m.refused(OWNER, StatusCode::BAD_REQUEST, "are off").await;
    }
}

#[tokio::test]
async fn a_person_asks_once_and_the_request_says_nothing() {
    let m = Master::start().await;
    m.status(json!({ "mode": "button", "available": "99.1.0", "checked_at": 5 }));
    let view = m.view().await;
    assert_eq!((&view["available"], &view["asked"], &view["last"], &view["checked_at"]), (&json!("99.1.0"), &json!(false), &Value::Null, &json!(5)));

    // the connector that gives missions may not; the assistant's own token may
    let message = access::add(&m.node.state_dir, "claude", Scope::Message).unwrap();
    m.refused(&message, StatusCode::FORBIDDEN, "approve").await;
    m.refused("wrong", StatusCode::UNAUTHORIZED, "").await;
    let approve = access::add(&m.node.state_dir, "assistant", Scope::Approve).unwrap();
    let (status, text) = m.ask(&approve).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(std::fs::read(m.wanted()).unwrap(), b"", "what was sent with the request must not reach the machine");
    assert_eq!(m.view().await["asked"], true);
    m.refused(&approve, StatusCode::BAD_REQUEST, "already asked").await;
}

#[tokio::test]
async fn refused_while_something_runs() {
    let m = Master::start().await;
    m.status(json!({ "mode": "button", "state": "running", "from": "1.0.0", "to": "99.1.0" }));
    m.refused(OWNER, StatusCode::BAD_REQUEST, "already running").await;
    m.status(json!({ "mode": "button", "available": "99.1.0" }));
    missions::create(&m.node, &json!({ "objective": "write a page" }), "assistant").unwrap();
    m.refused(OWNER, StatusCode::BAD_REQUEST, "1 mission").await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_left_in_place_of_the_request_is_not_followed() {
    let m = Master::start().await;
    m.status(json!({ "mode": "button" }));
    let target = m.dir.path().join("elsewhere");
    std::os::unix::fs::symlink(&target, m.wanted()).unwrap();
    m.refused(OWNER, StatusCode::BAD_REQUEST, "already asked").await;
    assert!(!target.exists());
}

#[tokio::test]
async fn how_the_last_one_went_is_told_in_plain_text() {
    let m = Master::start().await;
    m.status(json!({ "mode": "auto", "available": "0.0.1", "state": "failed", "from": "1.0.0", "to": "99.1.0", "at": 7, "detail": "the master\u{202E} does not\nanswer" }));
    let view = m.view().await;
    // an older version is not « available »
    assert_eq!(view["available"], Value::Null);
    assert_eq!(view["last"], json!({ "state": "failed", "from": "1.0.0", "to": "99.1.0", "at": 7, "detail": "the master does notanswer" }));
}

#[tokio::test]
async fn a_version_announced_can_be_stopped_by_who_may_approve() {
    let m = Master::start().await;
    let hold = |token: String| m.http.post(format!("{}/hold", m.base)).bearer_auth(token).send();
    let file = m.node.state_dir.join("update-hold");
    // nothing planned: off, by the button, or no newer version announced
    for status in [json!({}), json!({ "mode": "button", "available": "99.1.0", "planned_at": 9 }), json!({ "mode": "auto", "available": "99.1.0" })] {
        m.status(status);
        assert_eq!(hold(OWNER.into()).await.unwrap().status(), StatusCode::BAD_REQUEST);
        assert!(m.view().await["planned_at"].is_null() && !file.exists());
    }
    m.status(json!({ "mode": "auto", "available": "99.1.0", "planned_at": 9 }));
    assert_eq!((&m.view().await["planned_at"], &m.view().await["holding"]), (&json!(9), &json!(false)));
    // the version that is coming may be one before the latest; one already in place is not coming
    m.status(json!({ "mode": "auto", "available": "99.2.0", "planned": "99.1.0", "planned_at": 9 }));
    let view = m.view().await;
    assert_eq!((&view["available"], &view["planned"], &view["planned_at"]), (&json!("99.2.0"), &json!("99.1.0"), &json!(9)));
    m.status(json!({ "mode": "auto", "available": "99.2.0", "planned": "0.0.1", "planned_at": 9 }));
    let view = m.view().await;
    assert!(view["planned"].is_null() && view["planned_at"].is_null(), "{view}");
    m.status(json!({ "mode": "auto", "available": "99.1.0", "planned_at": 9 }));
    let message = access::add(&m.node.state_dir, "claude", Scope::Message).unwrap();
    assert_eq!(hold(message).await.unwrap().status(), StatusCode::FORBIDDEN);
    assert!(!file.exists());
    let approve = access::add(&m.node.state_dir, "assistant", Scope::Approve).unwrap();
    assert_eq!(hold(approve.clone()).await.unwrap().status(), StatusCode::OK);
    assert_eq!(std::fs::read(&file).unwrap(), b"");
    assert_eq!(m.view().await["holding"], true);
    assert_eq!(hold(approve).await.unwrap().status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_look_now_is_asked_for_by_who_may_approve_and_not_too_often() {
    let m = Master::start().await;
    let check = |token: String| async { m.http.post(format!("{}/check", m.base)).bearer_auth(token).send().await.unwrap().status() };
    let file = m.node.state_dir.join("update-check");
    let now = talixio_agent::now_ms();
    // off, being installed, or looked at a minute ago
    for status in [json!({}), json!({ "mode": "auto", "state": "running" }), json!({ "mode": "auto", "checked_at": now - 60_000 })] {
        m.status(status);
        assert_eq!(check(OWNER.into()).await, StatusCode::BAD_REQUEST);
        assert!(m.view().await["can_check"] != true && !file.exists());
    }
    // a moment that has not come does not close it
    for checked_at in [0, now - 600_000, now + 86_400_000] {
        m.status(json!({ "mode": "button", "checked_at": checked_at }));
        assert_eq!(m.view().await["can_check"], true, "{checked_at}");
    }
    let message = access::add(&m.node.state_dir, "claude", Scope::Message).unwrap();
    assert_eq!(check(message).await, StatusCode::FORBIDDEN);
    assert!(!file.exists());
    let approve = access::add(&m.node.state_dir, "assistant", Scope::Approve).unwrap();
    assert_eq!(check(approve.clone()).await, StatusCode::OK);
    assert_eq!(std::fs::read(&file).unwrap(), b"");
    let view = m.view().await;
    assert_eq!((&view["checking"], &view["can_check"], &view["asked"]), (&json!(true), &json!(false), &json!(false)));
    assert_eq!(check(approve).await, StatusCode::BAD_REQUEST);
}
