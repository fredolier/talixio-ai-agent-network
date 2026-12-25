//! Code sessions opened, listed and stopped through the API of a real master, without a model: the installed commands of a
//! pack named `code` (stand-ins that print what the real ones do), with the secrets the operator tied to them for the
//! role `code/lead`, and for it alone.
#![cfg(unix)]

use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const TOKEN: &str = "jeton-de-test-0123456789";
const VALUE: &str = "s3cr3t-value-0123456789";

fn agent(args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_talixio-agent")).args(args).output().unwrap()
}

struct Api {
    http: reqwest::Client,
    base: String,
}

impl Api {
    async fn call(&self, method: &str, path: &str, token: &str, body: Value) -> (u16, Value) {
        let request = self.http.request(method.parse().unwrap(), format!("{}{path}", self.base)).bearer_auth(token);
        let request = if method == "POST" { request.json(&body) } else { request };
        let response = request.send().await.unwrap();
        (response.status().as_u16(), response.json().await.unwrap_or(Value::Null))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_opens_lists_and_stops_a_session_without_a_model() {
    let tmp_guard = tempfile::tempdir().unwrap();
    let tmp = tmp_guard.path().canonicalize().unwrap();
    let (state, packs, source) = (tmp.join("state"), tmp.join("packs"), tmp.join("source/code"));
    std::fs::create_dir_all(&source).unwrap();
    let kept = tmp.join("started");
    let command = |name: &str, text: &str| std::fs::write(source.join(name), format!("#!/bin/sh\n{text}\n")).unwrap();
    command(
        "code-start",
        &format!(
            "[ -n \"$CODE_SSH_KEY\" ] || {{ echo 'code-start: no key' >&2; exit 1; }}\n[ \"$1\" != closed ] || {{ echo 'load of nothing'; echo \"code-start: project \\\"closed\\\" belongs to a client ($CODE_SSH_KEY)\" >&2; exit 1; }}\n\
             {{ echo \"$1|$2|$4|$5\"; cat \"$3\"; ls -l \"$3\"; echo \"$3\"; }} > {}\necho \"session cs-0123456789ab started on the machine the operator chose: project $1, branch fleet/$2, open until the person ends it.\"",
            kept.display()
        ),
    );
    command("code-status", "printf 'cs-0123456789ab\\trunning\\tdemo\\tfleet/export\\t1766685600\\tdemo\\tdemo\\thttps://claude.ai/code/session_01A\\n'");
    command("code-stop", "echo \"session $1 stopped. outcome: stopped by the team; pushed to fleet/export\"");
    command("code-repos", "printf 'demo\\thttps://github.com/acme/demo\\tcompanion|pr=draft\\t2026-12-25\\n'");
    let rule = |name: &str, args: &str| format!("[[command]]\nprogram = '{name}'\nargs = [{args}]\nsecrets = ['CODE_SSH_KEY']\n");
    std::fs::write(
        source.join("pack.toml"),
        format!(
            "name = 'code'\nversion = '1'\ndescription = 'Stand-ins.'\n{}{}{}{}{}[[role]]\nname = 'lead'\ndescription = 'Starts sessions.'\ninstructions = 'x'\ncommands = ['code-start', 'code-status', 'code-stop', 'code-repos']\n",
            rule("code-start", "'*', '*', '{read}', 'live'"),
            rule("code-start", "'*', '*', '{read}', 'live', '*'"),
            rule("code-status", "'*'"),
            rule("code-stop", "'*'"),
            rule("code-repos", "")
        ),
    )
    .unwrap();
    let installed = agent(&["pack", "install", "code", "--from", tmp.join("source").to_str().unwrap(), "--dir", packs.to_str().unwrap()]);
    assert!(installed.status.success(), "{}", String::from_utf8_lossy(&installed.stderr));

    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let config = tmp.join("talixio.toml");
    std::fs::write(
        &config,
        format!(
            "model = \"main\"\nlisten = \"127.0.0.1:{port}\"\nstate_dir = {state:?}\npacks_dir = {packs:?}\npacks_unprotected = true\n\
             [models.main]\nprovider = \"openai\"\nbase_url = \"http://127.0.0.1:9/v1\"\nmodel = \"nobody\"\n"
        ),
    )
    .unwrap();
    let _root = tokio::process::Command::new(env!("CARGO_BIN_EXE_talixio-agent"))
        .args(["root", "--config", config.to_str().unwrap()])
        .env("TALIXIO_API_TOKEN", TOKEN)
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let start = Instant::now();
    let fingerprint = loop {
        if let Ok(fingerprint) = std::fs::read_to_string(state.join("tls-fingerprint")) {
            break fingerprint;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "the master does not start");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let pinned = talixio_agent::tls::pinned_client(&fingerprint).unwrap();
    let api = Api { http: reqwest::Client::builder().use_preconfigured_tls(pinned).build().unwrap(), base: format!("https://127.0.0.1:{port}") };
    while api.http.get(format!("{}/api/health", api.base)).send().await.is_err() {
        assert!(start.elapsed() < Duration::from_secs(15), "the master does not answer");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // without the secret of the role, the command says what it lacks; one given to the master alone does not count
    let ask = json!({ "project": "demo", "name": "export", "branch": "feature/csv", "task": "Add the \u{202e}export.\nThen stop." });
    let secret = |name: &str, command: &str, who: Value| json!({ "name": name, "value": VALUE, "command": command, "variable": "CODE_SSH_KEY", "roles": who["roles"], "master": who["master"] });
    assert_eq!(api.call("POST", "/api/secrets", TOKEN, secret("own", "code/code-start", json!({ "roles": [], "master": true }))).await.0, 200);
    let (status, answer) = api.call("POST", "/api/sessions", TOKEN, ask.clone()).await;
    assert!(status == 400 && answer["error"] == "no key", "{answer}");
    let lead = json!({ "roles": ["code/lead"], "master": false });
    assert_eq!(api.call("POST", "/api/secrets", TOKEN, secret("start", "code/code-start", lead)).await.0, 200);

    // opened: the project, the name, the branch and the brief, in a file nobody else reads and that is gone afterwards
    let (status, answer) = api.call("POST", "/api/sessions", TOKEN, ask).await;
    assert_eq!((status, answer), (200, json!({ "id": "cs-0123456789ab", "project": "demo", "name": "export", "branch": "fleet/export", "already": false })));
    let started = std::fs::read_to_string(&kept).unwrap();
    assert!(started.starts_with("demo|export|live|feature/csv\nAdd the export.\nThen stop.-rw-------"), "{started}");
    assert!(!std::path::Path::new(started.lines().last().unwrap()).exists(), "{started}");
    let journal = api.call("GET", "/api/activity?after=0&limit=5000", TOKEN, Value::Null).await.1.to_string();
    assert!(journal.contains("asked by « owner » on") && !journal.contains(VALUE), "{journal}");
    // without a name nor a task
    assert_eq!(api.call("POST", "/api/sessions", TOKEN, json!({ "project": "demo" })).await.0, 200);
    let started = std::fs::read_to_string(&kept).unwrap();
    assert!(started.starts_with("demo|companion|live|\nThe person opened this session"), "{started}");

    let (_, list) = api.call("GET", "/api/sessions", TOKEN, Value::Null).await;
    assert!(list["sessions"][0]["address"] == "https://claude.ai/code/session_01A" && list["sessions"][0]["name"] == "export", "{list}");
    let (_, projects) = api.call("GET", "/api/sessions/projects", TOKEN, Value::Null).await;
    assert_eq!(projects["projects"][0]["rules"], json!(["companion", "pr=draft"]), "{projects}");
    let (_, stopped) = api.call("POST", "/api/sessions/cs-0123456789ab/stop", TOKEN, json!({})).await;
    assert!(stopped["result"].as_str().unwrap().contains("pushed to fleet/export"), "{stopped}");

    // refused: the command's own reason, without the secret it printed; what is not a name; what is not a session
    let (status, answer) = api.call("POST", "/api/sessions", TOKEN, json!({ "project": "closed" })).await;
    assert!(status == 400 && answer["error"].as_str().unwrap().starts_with("project \"closed\" belongs to a client") && !answer.to_string().contains(VALUE), "{answer}");
    for bad in [json!({}), json!({ "project": "--help" }), json!({ "project": "demo", "branch": "--upload-pack=x" }), json!({ "project": "demo", "task": "x".repeat(8001) })] {
        assert_eq!(api.call("POST", "/api/sessions", TOKEN, bad.clone()).await.0, 400, "{bad}");
    }
    assert_eq!(api.call("POST", "/api/sessions/cs-0123;id/stop", TOKEN, json!({})).await.0, 400);

    // a token that may only read sees them, and opens nor stops any
    let made = agent(&["token", "add", "reader", "--scope", "read", "--state-dir", state.to_str().unwrap()]);
    let printed = String::from_utf8_lossy(&made.stdout).into_owned();
    let reader = printed.split_whitespace().find(|w| w.starts_with("tx") && w.len() > 32).unwrap_or_else(|| panic!("{printed}{}", String::from_utf8_lossy(&made.stderr)));
    assert_eq!(api.call("GET", "/api/sessions", reader, Value::Null).await.0, 200);
    assert_eq!(api.call("POST", "/api/sessions", reader, json!({ "project": "demo" })).await.0, 403);
    assert_eq!(api.call("POST", "/api/sessions/cs-0123456789ab/stop", reader, json!({})).await.0, 403);
    assert_eq!(api.call("GET", "/api/sessions", "nobody", Value::Null).await.0, 401);
}
