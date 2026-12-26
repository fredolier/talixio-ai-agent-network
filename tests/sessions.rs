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

/// A real master on `tmp/source`, its state in `tmp/state`; `more`: what its configuration holds besides.
async fn master(tmp: &std::path::Path, more: &str) -> (Api, tokio::process::Child) {
    let (state, packs) = (tmp.join("state"), tmp.join("packs"));
    let installed = agent(&["pack", "install", "code", "--from", tmp.join("source").to_str().unwrap(), "--dir", packs.to_str().unwrap()]);
    assert!(installed.status.success(), "{}", String::from_utf8_lossy(&installed.stderr));

    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let config = tmp.join("talixio.toml");
    std::fs::write(
        &config,
        format!(
            "model = \"main\"\nlisten = \"127.0.0.1:{port}\"\nstate_dir = {state:?}\npacks_dir = {packs:?}\npacks_unprotected = true\n\
             {more}[models.main]\nprovider = \"openai\"\nbase_url = \"http://127.0.0.1:9/v1\"\nmodel = \"nobody\"\n"
        ),
    )
    .unwrap();
    let root = tokio::process::Command::new(env!("CARGO_BIN_EXE_talixio-agent"))
        .args(["root", "--config", config.to_str().unwrap()])
        .env("TALIXIO_API_TOKEN", TOKEN)
        .env("TZ", "UTC")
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
    (api, root)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_opens_lists_and_stops_a_session_without_a_model() {
    let tmp_guard = tempfile::tempdir().unwrap();
    let tmp = tmp_guard.path().canonicalize().unwrap();
    let (state, source) = (tmp.join("state"), tmp.join("source/code"));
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
    let told = tmp.join("told");
    command(
        "code-stop",
        &format!(
            "case \"$2\" in --merge=*) echo \"$1 $2\" >> {}; [ \"$1\" != cards ] || {{ echo 'code-stop: 1 open session(s) could not be told' >&2; exit 1; }}; exit 0 ;; esac\necho \"session $1 stopped. outcome: stopped by the team; pushed to fleet/export\"",
            told.display()
        ),
    );
    // `--all`: the lines it was given, then two repositories nobody opened, unless they are among those lines
    // `--tokens`: whose each one is; a forge that refuses one repeats it, as a careless one could
    let all = r#"if [ "$1" = --tokens ]; then
        IFS=';'; for l in $CODE_GIT_TOKEN; do case "$l" in *refused*) w=; e="answered 401 to ${l#*=}" ;; *) w="who-${#l}"; e= ;; esac; case "${l%%=*}" in *.*) f="${l%%=*}"; p= ;; *) f=gitlab.com; p="${l%%=*}" ;; esac; printf '%s\t%s\t%s\t2027-01-01\tapi\t%s\n' "$f" "$p" "$w" "$e"; done
        printf 'git.example.org\t\t\t\t\tno token\n'; exit 0
    fi
    if [ "$1" = --all ]; then
        IFS=';'; for l in $CODE_PROJECTS; do n="${l%%=*}"; a="${l#*=}"; r="${a#*|}"; [ "$r" != "$a" ] || r=""; r="$(echo "$r" | sed 's/merge=https[^|]*#7/merge/; s/|merge=-https[^|]*//g')"; printf '%s\t%s\t%s\t2026\t\t7\n' "$n" "${a%%|*}" "$r"; done
        for n in site cards; do case "$CODE_PROJECTS" in *"/acme/$n"*) ;; *) printf '%s\thttps://github.com/acme/%s\t-\t2026\tdemo\t8\n' $n $n ;; esac; done
        printf '\tgit.example.org\t\tanswered 401\t\t\n'; exit 0
    fi"#;
    command("code-repos", &format!("{all}\nprintf 'demo\\thttps://github.com/acme/demo\\tcompanion|pr=draft\\t2026-12-25\\n'"));
    let rule = |name: &str, args: &str| format!("[[command]]\nprogram = '{name}'\nargs = [{args}]\nsecrets = ['CODE_SSH_KEY', 'CODE_GIT_TOKEN']\nenv = ['CODE_PROJECTS']\n");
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
    let (api, _root) = master(&tmp, "").await;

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

    // the repositories: what a person decides is laid over the operator's list, for the next command
    let mut listed = secret("repos", "code/code-repos", json!({ "roles": ["code/lead"], "master": false }));
    listed["env"] = json!({ "CODE_PROJECTS": "demo=https://github.com/acme/demo|companion;their=https://github.com/acme/their|client" });
    assert_eq!(api.call("POST", "/api/secrets", TOKEN, listed).await.0, 200);
    let states = || async {
        let (status, all) = api.call("GET", "/api/sessions/repositories", TOKEN, Value::Null).await;
        assert!(status == 200 && all["silent"][0]["forge"] == "git.example.org", "{all}");
        let row = |r: &Value| format!("{} {}{}", r["name"].as_str().unwrap(), r["state"].as_str().unwrap(), if r["locked"] == true { " locked" } else { "" });
        all["repositories"].as_array().unwrap().iter().map(row).collect::<Vec<_>>().join(", ")
    };
    let choose = |name: &str, state: &str| json!({ "address": format!("https://github.com/acme/{name}"), "state": state });
    assert_eq!(states().await, "demo open, their client locked, site new, cards new");
    for (name, state) in [("demo", "closed"), ("site", "open"), ("cards", "client")] {
        let (status, answer) = api.call("POST", "/api/sessions/repositories", TOKEN, choose(name, state)).await;
        assert!(status == 200 && answer["state"] == state, "{answer}");
    }
    assert_eq!(states().await, "demo closed, their client locked, site open, cards client");
    let kept = std::fs::read_to_string(state.join("code-projects.json")).unwrap();
    assert!(kept.contains("\"via\": \"demo\"") && kept.contains("\"by\": \"owner\""), "{kept}");
    // opened again: nothing is left of the choice
    for (name, state) in [("demo", "open"), ("site", "closed"), ("cards", "open")] {
        assert_eq!(api.call("POST", "/api/sessions/repositories", TOKEN, choose(name, state)).await.0, 200, "{name}");
    }
    assert_eq!(states().await, "demo open, their client locked, site closed, cards open");
    // refused: the operator's own refusal, an address the tokens do not reach, another state
    for (body, why) in [(choose("their", "open"), "only changed there"), (choose("elsewhere", "open"), "do not reach"), (choose("site|worker", "open"), "do not reach"), (choose("site", "worker"), "open, closed or client")] {
        let (status, answer) = api.call("POST", "/api/sessions/repositories", TOKEN, body).await;
        assert!(status == 400 && answer["error"].as_str().unwrap().contains(why), "{answer}");
    }
    // merges by the fleet: off until a person says so, repository by repository, and never where it is not open
    let merges = || async {
        let all = api.call("GET", "/api/sessions/repositories", TOKEN, Value::Null).await.1;
        all["repositories"].as_array().unwrap().iter().map(|r| format!("{} {} {}", r["name"].as_str().unwrap(), r["merge"], r["merge_locked"].as_str().unwrap())).collect::<Vec<_>>().join(", ")
    };
    let let_merge = |name: &str, on: bool| json!({ "address": format!("https://github.com/acme/{name}"), "merge": on });
    assert_eq!(merges().await, "demo false , their false client, site false closed, cards false ");
    assert_eq!(api.call("POST", "/api/sessions/repositories", TOKEN, let_merge("demo", true)).await, (200, json!({ "name": "demo", "address": "https://github.com/acme/demo", "merge": true, "warning": "" })));
    assert_eq!(merges().await, "demo true , their false client, site false closed, cards false ");
    let both = json!({ "address": "https://github.com/acme/demo", "merge": true, "state": "open" });
    for (body, why) in [(let_merge("their", true), "only merged by a person"), (let_merge("site", true), "only merged by a person"), (let_merge("elsewhere", true), "do not reach"), (both, "one change at a time")] {
        let (status, answer) = api.call("POST", "/api/sessions/repositories", TOKEN, body).await;
        assert!(status == 400 && answer["error"].as_str().unwrap().contains(why), "{answer}");
    }
    // closed, then opened again: the yes is not found again by whoever opens it
    for state in ["closed", "open"] {
        assert_eq!(api.call("POST", "/api/sessions/repositories", TOKEN, choose("demo", state)).await.0, 200);
    }
    assert_eq!(merges().await, "demo false , their false client, site false closed, cards false ");
    assert_eq!(api.call("POST", "/api/sessions/repositories", TOKEN, let_merge("demo", true)).await.0, 200);
    // taken back: the open sessions know at once, and one that could not be told is said
    let before = std::fs::read_to_string(&told).unwrap().lines().count();
    assert_eq!(api.call("POST", "/api/sessions/repositories", TOKEN, let_merge("demo", false)).await.1["warning"], "");
    assert_eq!(std::fs::read_to_string(&told).unwrap().lines().skip(before).collect::<Vec<_>>(), ["demo --merge=off"]);
    let (status, answer) = api.call("POST", "/api/sessions/repositories", TOKEN, let_merge("cards", false)).await;
    assert!(status == 200 && answer["warning"].as_str().unwrap().contains("could not be told"), "{answer}");
    assert_eq!(merges().await, "demo false , their false client, site false closed, cards false ");
    // the git tokens: tried at their forge first, kept beside the operator's, never given back
    let mut git = secret("repos-git", "code/code-repos", json!({ "roles": ["code/lead"], "master": false }));
    git["variable"] = json!("CODE_GIT_TOKEN");
    git["value"] = json!("github.com=operators-own-token-1;demo=operators-own-token-22");
    assert_eq!(api.call("POST", "/api/secrets", TOKEN, git).await.0, 200);
    let tokens = || async {
        let (status, all) = api.call("GET", "/api/sessions/tokens", TOKEN, Value::Null).await;
        assert!(status == 200 && !all.to_string().contains("-token-"), "{all}");
        let row = |r: &Value| format!("{}/{} {}{}{}", r["forge"].as_str().unwrap(), r["project"].as_str().unwrap(), r["who"].as_str().unwrap(), r["fault"].as_str().unwrap(), if r["given"] == true { " given" } else { "" });
        all["tokens"].as_array().unwrap().iter().map(row).collect::<Vec<_>>().join(", ")
    };
    let theirs = "github.com/ who-32, gitlab.com/demo who-27, git.example.org/ no token";
    assert_eq!(tokens().await, theirs);
    let give = |forge: &str, token: &str| json!({ "forge": forge, "token": token });
    let mine = "persons-own-token-333-longer";
    let (status, answer) = api.call("POST", "/api/sessions/tokens", TOKEN, give("https://nope", mine)).await;
    assert!(status == 400 && answer["error"].as_str().unwrap().contains("not a forge of this master"), "{answer}");
    let (status, answer) = api.call("POST", "/api/sessions/tokens", TOKEN, give("GitHub.com", mine)).await;
    assert!(status == 200 && answer["who"] == "who-39" && answer["given"] == true && !answer.to_string().contains(mine), "{answer}");
    assert_eq!(tokens().await, "gitlab.com/demo who-27, github.com/ who-39 given, git.example.org/ no token");
    // refused by its forge, whose word on it repeats it: not kept, not shown, and the one before stays
    let refused = "this-one-is-refused-token-4444";
    let (status, answer) = api.call("POST", "/api/sessions/tokens", TOKEN, give("github.com", refused)).await;
    assert!(status == 400 && answer["error"].as_str().unwrap().starts_with("not kept") && !answer.to_string().contains(refused), "{answer}");
    for bad in [give("github.com", "x;gitlab.com=0123456789012345"), give("github.com", "short"), give("github.com", "")] {
        assert_eq!(api.call("POST", "/api/sessions/tokens", TOKEN, bad).await.0, 400);
    }
    let kept = std::fs::read_to_string(state.join("code-tokens.json")).unwrap();
    assert!(kept.contains(mine) && !kept.contains(refused), "the token that worked is the one kept");
    let journal = api.call("GET", "/api/activity?after=0&limit=5000", TOKEN, Value::Null).await.1.to_string();
    assert!(journal.contains("git token of github.com given by « owner » (account who-39)") && !journal.contains(mine) && !journal.contains(refused), "{journal}");
    // removed: the operator's serves again, and is not removed from here
    assert_eq!(api.call("POST", "/api/sessions/tokens/remove", TOKEN, json!({ "forge": "github.com" })).await.0, 200);
    assert_eq!(tokens().await, theirs);
    assert_eq!(api.call("POST", "/api/sessions/tokens/remove", TOKEN, json!({ "forge": "github.com" })).await.0, 400);
    // to open one is a person's: a token that may launch sessions does not
    let made = agent(&["token", "add", "starter", "--scope", "message", "--state-dir", state.to_str().unwrap()]);
    let printed = String::from_utf8_lossy(&made.stdout).into_owned();
    let starter = printed.split_whitespace().find(|w| w.starts_with("tx") && w.len() > 32).unwrap();
    assert_eq!(api.call("GET", "/api/sessions/repositories", starter, Value::Null).await.0, 403);
    assert_eq!(api.call("POST", "/api/sessions/repositories", starter, choose("site", "open")).await.0, 403);
    assert_eq!(api.call("POST", "/api/sessions/repositories", starter, let_merge("demo", true)).await.0, 403);
    assert_eq!(api.call("GET", "/api/sessions/tokens", starter, Value::Null).await.0, 403);
    assert_eq!(api.call("POST", "/api/sessions/tokens", starter, give("github.com", mine)).await.0, 403);
    assert_eq!(api.call("POST", "/api/sessions/tokens/remove", starter, json!({ "forge": "github.com" })).await.0, 403);
    // choices that cannot be read open nothing
    std::fs::write(state.join("code-projects.json"), "{").unwrap();
    let (status, answer) = api.call("GET", "/api/sessions/repositories", TOKEN, Value::Null).await;
    assert!(status == 400 && answer["error"].as_str().unwrap().contains("cannot be read"), "{answer}");

    // a token that may only read sees them, and opens nor stops any
    let made = agent(&["token", "add", "reader", "--scope", "read", "--state-dir", state.to_str().unwrap()]);
    let printed = String::from_utf8_lossy(&made.stdout).into_owned();
    let reader = printed.split_whitespace().find(|w| w.starts_with("tx") && w.len() > 32).unwrap_or_else(|| panic!("{printed}{}", String::from_utf8_lossy(&made.stderr)));
    assert_eq!(api.call("GET", "/api/sessions", reader, Value::Null).await.0, 200);
    assert_eq!(api.call("POST", "/api/sessions", reader, json!({ "project": "demo" })).await.0, 403);
    assert_eq!(api.call("POST", "/api/sessions/cs-0123456789ab/stop", reader, json!({})).await.0, 403);
    assert_eq!(api.call("GET", "/api/sessions", "nobody", Value::Null).await.0, 401);
}

/// At its hour, the master moves the open sessions nobody uses to its version of the image: stopped, then started again under
/// their name and from their branch, without a task. One at work is left alone, one that could not start is told about.
#[tokio::test(flavor = "multi_thread")]
async fn idle_sessions_are_started_again_at_night() {
    let tmp_guard = tempfile::tempdir().unwrap();
    let tmp = tmp_guard.path().canonicalize().unwrap();
    let source = tmp.join("source/code");
    std::fs::create_dir_all(&source).unwrap();
    let calls = tmp.join("calls");
    let command = |name: &str, text: &str| std::fs::write(source.join(name), format!("#!/bin/sh\necho \"{name} $*\" >> {}\n{text}\n", calls.display())).unwrap();
    command("code-start", "case \"$*\" in 'closed '*) echo 'code-start: a client now' >&2; exit 1 ;; *--could-again) exit 0 ;; esac\n[ \"$1\" != full ] || { echo 'code-start: 5 sessions already run' >&2; exit 1; }\necho \"session cs-0123456789ff started on the machine the operator chose: project $1, branch fleet/$2, open until the person ends it.\"");
    command("code-status", "printf 'cs-0123456789aa\\tdemo\\texport\\tfeature/csv\\t7200\\ncs-0123456789ab\\tdemo\\tbusy\\t\\t\\ncs-0123456789ac\\tdemo\\trecent\\t\\t7100\\ncs-0123456789ad\\tfull\\tcompanion\\t\\t90000\\ncs-0123456789ae\\tdemo\\tunsent\\t\\t9000\\ncs-0123456789af\\tclosed\\tcompanion\\t\\t9000\\n'");
    command("code-stop", "[ \"$1\" != cs-0123456789ae ] || { echo 'code-stop: the forge did not get all of its work' >&2; exit 1; }\necho \"session $1 stopped.\"");
    std::fs::write(
        source.join("pack.toml"),
        "name = 'code'\nversion = '1'\ndescription = 'Stand-ins.'\n[[command]]\nprogram = 'code-start'\nargs = ['*', '*', '{read}', 'live']\n[[command]]\nprogram = 'code-start'\nargs = ['*', '*', '{read}', 'live', '*']\n\
         [[command]]\nprogram = 'code-status'\nargs = ['*']\n[[command]]\nprogram = 'code-stop'\nargs = ['*']\n[[role]]\nname = 'lead'\ndescription = 'Starts sessions.'\ninstructions = 'x'\ncommands = ['code-start', 'code-status', 'code-stop']\n",
    )
    .unwrap();
    let hour = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() / 3600 % 24;
    let (api, _root) = master(&tmp, &format!("[sessions]\nrenew_hour = {hour}\n")).await;

    let start = Instant::now();
    let journal = loop {
        let journal = api.call("GET", "/api/activity?after=0&limit=5000", TOKEN, Value::Null).await.1.to_string();
        if journal.contains("could not start again yet") {
            break journal;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{journal}\n{}", std::fs::read_to_string(&calls).unwrap_or_default());
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert!(journal.contains("session « export » on demo started again on the new image") && journal.contains("5 sessions already run") && journal.contains("« unsent » on demo not moved") && journal.contains("a client now"), "{journal}");
    let calls = std::fs::read_to_string(&calls).unwrap();
    let calls: Vec<String> = calls.lines().map(|l| l.split(' ').filter(|w| !w.starts_with('/')).collect::<Vec<_>>().join(" ")).collect();
    assert_eq!(
        calls,
        [
            "code-status outdated",
            "code-start demo export live feature/csv --could-again",
            "code-stop cs-0123456789aa --idle=7200",
            "code-start full companion live --could-again",
            "code-stop cs-0123456789ad --idle=7200",
            // its work did not leave, or its project is closed to it since: not started again
            "code-start demo unsent live --could-again",
            "code-stop cs-0123456789ae --idle=7200",
            "code-start closed companion live --could-again",
            "code-start demo export live feature/csv --again",
            "code-start full companion live --again",
        ]
    );
}
