//! `code-start` of the `code` pack with a stand-in for `docker`: the operator's rules per project
//! (CODE_PROJECTS `name=https://…|client|europe|max=N|pr=…|gitlab`), checked before any container
//! is made, and what the session's file and brief carry for a client's repository.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

/// A fake docker: answers what code-start asks, keeps each call, and copies in the session's files.
fn fake_docker(dir: &Path, running_on_project: usize) {
    let script = format!(
        r#"#!/bin/bash
echo "$*" >> {log}
case "$1" in
  version) echo 27.0 ;;
  image) sed -n 's/^version = "\(.*\)"$/\1/p' {pack} | head -n 1 ;;
  volume) case "$2 $*" in
      *talixio-code-account*) case "$2" in inspect) cat {account} 2>/dev/null ;; create) sed 's/.*account=\([^ ]*\) .*/\1/' <<< "$*" > {account} ;; esac ;;
      *talixio-code-memory*) case "$2" in inspect) cat {memory} 2>/dev/null ;; create) sed 's/.*repository=\([^ ]*\) .*/\1/' <<< "$*" > {memory} ;; esac ;;
      inspect*) [ -f {signed} ] ;;
      ls*) cat {volumes} 2>/dev/null || true ;;
    esac ;;
  info) echo "${{MEMORY_BYTES:-6442450944}}" ;;
  run) case "$*" in *account.sh*) cat {whose} 2>/dev/null; exit ;; esac; exit "$(cat {moves} 2>/dev/null || echo 0)" ;;
  ps) case "$*" in *volume=*) cat {holder} 2>/dev/null || true ;; *exited=3*) cat {kept} 2>/dev/null || true ;; *code-branch=*exited*) echo c-old ;; *code-branch=*running*) cat {live} 2>/dev/null || true ;; *code-companion*) cat {open} 2>/dev/null || true ;; *code-project=*) i=0; while [ $i -lt {n} ]; do i=$((i+1)); echo c$i; done ;; esac ;;
  create) echo 0123456789abcdef ;;
  cp) cp -r "${{2%/.}}/." {copied}/ ;;
  inspect) [ -f {state} ] || exit 1; n=$(wc -l < {calls_inspect} 2>/dev/null || echo 0); echo x >> {calls_inspect}; sed -n "$((n+1))p" {state} | grep . || tail -n 1 {state} ;;
  logs) cat {logs} 2>/dev/null || echo "last line" ;;
  build) cp -r "${{@: -1}}" {built} ;;
  *) ;;
esac
"#,
        log = dir.join("calls").display(),
        pack = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/pack.toml").display(),
        n = running_on_project,
        copied = dir.join("copied").display(),
        state = dir.join("state").display(),
        calls_inspect = dir.join("inspected").display(),
        signed = dir.join("signed-in").display(),
        account = dir.join("account").display(),
        memory = dir.join("memory").display(),
        whose = dir.join("whose").display(),
        volumes = dir.join("volumes").display(),
        moves = dir.join("moves").display(),
        holder = dir.join("holder").display(),
        kept = dir.join("kept").display(),
        open = dir.join("open").display(),
        live = dir.join("live-running").display(),
        logs = dir.join("logs").display(),
        built = dir.join("built").display()
    );
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::create_dir_all(dir.join("copied")).unwrap();
    std::fs::write(dir.join("bin/docker"), script).unwrap();
    std::fs::set_permissions(dir.join("bin/docker"), std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A forge that gives every repository the number at the end of its name, whoever asks.
fn numbering_forge() -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let lines: Vec<String> = BufReader::new(stream.try_clone().unwrap()).lines().map(|l| l.unwrap()).take_while(|l| !l.is_empty()).collect();
            let number = lines[0].split(' ').nth(1).unwrap().rsplit('-').next().unwrap().to_string();
            let body = format!("{{\"id\":{number}}}");
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    address
}

const OWNER: &str = "1290270d-985b-401b-8511-7a96c5755dc3";

/// A shared sign-in is there, and the account the person made it with was noted.
fn signed_in_as(dir: &Path, account: &str) {
    std::fs::write(dir.join("signed-in"), "").unwrap();
    std::fs::write(dir.join("account"), format!("{account}\n")).unwrap();
}

fn start(dir: &Path, projects: &str, project: &str) -> (bool, String) {
    start_with(dir, projects, project, &[], &[])
}

/// code-start with more arguments (`live`) and more settings of the operator.
fn start_with(dir: &Path, projects: &str, project: &str, more: &[&str], settings: &[(&str, &str)]) -> (bool, String) {
    start_on(dir, projects, project, "export", more, settings)
}

fn start_on(dir: &Path, projects: &str, project: &str, topic: &str, more: &[&str], settings: &[(&str, &str)]) -> (bool, String) {
    std::fs::write(dir.join("brief.md"), "Add the export.\n").unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/code-start"))
        .args([project, topic, dir.join("brief.md").to_str().unwrap()])
        .args(more)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TALIXIO_CODE_DOCKER", dir.join("bin/docker"))
        .env("TMPDIR", dir)
        .env("TALIXIO_AGENT", "/opt/talixio-agent")
        .env("CODE_SSH_KEY", "this-machine")
        .env("CODE_GIT_TOKEN", "secret-git")
        .env("CODE_CLAUDE_TOKEN", "secret-claude")
        .env("CODE_PROJECTS", projects)
        .env("CODE_OPEN_PR", "ready")
        .envs(settings.iter().copied())
        .output()
        .unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn calls(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("calls")).unwrap_or_default()
}

#[test]
fn the_operators_rules_per_project_hold_before_any_container() {
    if Command::new("bash").arg("--version").output().is_err() {
        return;
    }
    // a client's project on GitLab, as a draft merge request: the rule comes before the brief
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    let (ok, out) = start(t.path(), "site=https://github.com/acme/site;client-a=https://gitlab.com/talixio/clients/a|client=claude|pr=draft|max=1", "client-a");
    assert!(ok && out.contains("session cs-") && out.contains("project client-a"), "{out}");
    let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap();
    assert!(env.contains("CODE_REPO_URL=https://gitlab.com/talixio/clients/a\n") && env.contains("CODE_OPEN_PR=draft\n") && env.contains("CODE_FORGE=gitlab\n") && env.contains("CODE_CLIENT=1\n"), "{env}");
    let brief = std::fs::read_to_string(t.path().join("copied/brief.md")).unwrap();
    assert!(brief.starts_with("This repository belongs to a client of the operator.") && brief.ends_with("Add the export.\n"), "{brief}");
    assert!(calls(t.path()).contains("--label talixio.code-client=1"), "{}", calls(t.path()));

    // the same without the owner's word: a client's code does not go through their subscription
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    let (ok, out) = start(t.path(), "client-a=https://gitlab.com/talixio/clients/a|client|pr=draft", "client-a");
    assert!(!ok && out.contains("client=claude") && !calls(t.path()).lines().any(|l| l.starts_with("create")), "{out}");

    // a project of the owner's on GitHub: no client rule, the operator's CODE_OPEN_PR
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    let (ok, out) = start(t.path(), "site=https://github.com/acme/site", "site");
    assert!(ok, "{out}");
    let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap();
    assert!(env.contains("CODE_OPEN_PR=ready\nCODE_FORGE=github\n") && !env.contains("CODE_CLIENT"), "{env}");
    assert_eq!(std::fs::read_to_string(t.path().join("copied/brief.md")).unwrap(), "Add the export.\n");

    // a Europe-only project: refused, nothing made
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    let (ok, out) = start(t.path(), "secret=https://gitlab.example.eu/x/y|client|europe", "secret");
    assert!(!ok && out.contains("stays in Europe") && !calls(t.path()).lines().any(|l| l.starts_with("create")), "{out}");

    // a project at its own cap: refused, nothing made
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 1);
    let (ok, out) = start(t.path(), "a=https://github.com/acme/a|max=1", "a");
    assert!(!ok && out.contains("its cap: 1") && !calls(t.path()).lines().any(|l| l.starts_with("create")), "{out}");

    // how long a question waits on the assistant's board: 30 minutes, the project's own rule, or never
    for (rule, wanted) in [("", "CODE_ASK=30\n"), ("|ask=5", "CODE_ASK=5\n"), ("|ask=off", "CODE_ASK=0\n")] {
        let t = tempfile::tempdir().unwrap();
        fake_docker(t.path(), 0);
        let board = [("CODE_BOARD_URL", "https://assistant.example"), ("CODE_BOARD_TOKEN", "0123456789abcdef0123")];
        let (ok, out) = start_with(t.path(), &format!("a=https://github.com/acme/a{rule}"), "a", &[], &board);
        let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap_or_default();
        assert!(ok && env.contains(wanted), "{rule}: {out}\n{env}");
    }

    // the files that drive the CI: closed to the sessions unless the operator says otherwise
    for (rule, open) in [("", false), ("|ci", true)] {
        let t = tempfile::tempdir().unwrap();
        fake_docker(t.path(), 0);
        let (ok, out) = start(t.path(), &format!("a=https://github.com/acme/a{rule}"), "a");
        let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap_or_default();
        assert!(ok && env.contains("CODE_CI=1\n") == open, "{rule}: {out}\n{env}");
    }

    // a rule the pack does not know: refused, for the operator
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    let (ok, out) = start(t.path(), "a=https://github.com/acme/a|merges", "a");
    assert!(!ok && out.contains("is not a project rule") && !calls(t.path()).lines().any(|l| l.starts_with("create")), "{out}");
}

#[test]
fn a_live_session_needs_the_owners_mark_and_their_sign_in_and_always_has_a_list_of_hosts() {
    if Command::new("bash").arg("--version").output().is_err() {
        return;
    }
    const HOSTS: &[(&str, &str)] = &[("CODE_EGRESS_HOSTS", "packages.example.org")];
    let site = "site=https://github.com/acme/site|live=45";
    let made = |dir: &Path| calls(dir).lines().any(|l| l.starts_with("create"));
    let fresh = |signed_in: bool| {
        let t = tempfile::tempdir().unwrap();
        fake_docker(t.path(), 0);
        if signed_in {
            signed_in_as(t.path(), OWNER);
        }
        t
    };

    // allowed: the person's sign-in is mounted, the master's Claude token stays out, the idle time is the project's
    let t = fresh(true);
    let (ok, out) = start_with(t.path(), site, "site", &["live"], HOSTS);
    assert!(ok && out.contains("under the name \"Fleet: site, export-") && out.contains("after 45 minutes"), "{out}");
    let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap();
    assert!(env.contains("CODE_LIVE=45\n") && env.contains(&format!("CODE_ACCOUNT={OWNER}\n")) && env.contains("CLAUDE_CODE_OAUTH_TOKEN=\n") && !env.contains("secret-claude"), "{env}");
    assert!(calls(t.path()).contains("--mount type=volume,src=talixio-code-login,dst=/home/agent/.signin --label talixio.code-live=site"), "{}", calls(t.path()));
    assert!(!calls(t.path()).contains("dst=/home/agent/.claude"), "it remembers nothing: {}", calls(t.path()));

    // never on an open network, even when the operator gave no list: what a project's tools need, and not the forge's own address
    for (given, theirs) in [(HOSTS, true), (&[][..], false)] {
        let t = fresh(true);
        let (ok, out) = start_with(t.path(), site, "site", &["live"], given);
        let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap_or_default();
        let hosts: Vec<&str> = env.lines().find_map(|l| l.strip_prefix("CODE_EGRESS_HOSTS=")).unwrap_or_default().split(',').collect();
        assert!(ok && hosts.contains(&"registry.npmjs.org") && !hosts.contains(&"github.com") && !hosts.contains(&"crates.io") && !hosts.contains(&"proxy.golang.org") && hosts.contains(&"packages.example.org") == theirs, "{out}\n{env}");
        assert!(calls(t.path()).contains("--cap-add=NET_ADMIN"));
    }

    // the same project without the word: an ordinary session, without the sign-in
    let t = fresh(true);
    let (ok, out) = start_with(t.path(), site, "site", &[], HOSTS);
    let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap();
    assert!(ok && env.contains("secret-claude") && !env.contains("CODE_LIVE") && !calls(t.path()).contains("talixio-code-login"), "{out}");

    // a sign-in nobody said whose it is: a session may have put it there
    for noted in ["", "someone\n"] {
        let t = fresh(true);
        std::fs::write(t.path().join("account"), noted).unwrap();
        let (ok, out) = start_with(t.path(), site, "site", &["live"], HOSTS);
        assert!(!ok && out.contains("is not known: the owner runs fleet-live-login.sh") && !made(t.path()), "{out}");
    }
    // no session can write where the account is noted
    assert!(!calls(t.path()).contains("src=talixio-code-account"));

    // refused, and nothing made
    for (signed_in, projects, more, hosts, why) in [
        (true, "site=https://github.com/acme/site", "live", HOSTS, "not marked live"),
        (true, "site=https://github.com/acme/site|live|client", "live", HOSTS, "belongs to a client"),
        (false, site, "live", HOSTS, "fleet-live-login.sh there, once for all projects"),
        (true, site, "alive", HOSTS, "usage"),
        (true, "site=https://github.com/acme/site|live=0", "live", HOSTS, "not a project rule"),
    ] {
        let t = fresh(signed_in);
        let (ok, out) = start_with(t.path(), projects, "site", &[more], hosts);
        assert!(!ok && out.contains(why) && !made(t.path()), "{projects} {more}: {out}");
    }
}

fn wait(dir: &Path, id: &str) -> (bool, String) {
    about("code-wait", dir, id)
}

/// A command that takes a session's id.
fn about(command: &str, dir: &Path, id: &str) -> (bool, String) {
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code").join(command))
        .arg(id)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TALIXIO_CODE_DOCKER", dir.join("bin/docker"))
        .env("TMPDIR", dir)
        .env("TALIXIO_AGENT", "/opt/talixio-agent")
        .env("CODE_SSH_KEY", "this-machine")
        .env("TALIXIO_CODE_WAIT", "3")
        .output()
        .unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn code_wait_returns_when_the_session_ends_or_after_its_limit() {
    if Command::new("bash").arg("--version").output().is_err() {
        return;
    }
    // the session runs twice more, then ends: code-wait says it ended and points to code-result
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    std::fs::write(t.path().join("state"), "running\nrunning\nexited\n").unwrap();
    let (ok, out) = wait(t.path(), "cs-0123456789ab");
    assert!(ok && out.contains("has ended (exited)") && out.contains("code-result cs-0123456789ab"), "{out}");

    // still running at the limit: says so, and to call it again
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    std::fs::write(t.path().join("state"), "running\n").unwrap();
    let (ok, out) = wait(t.path(), "cs-0123456789ab");
    assert!(ok && out.contains("is still running") && out.contains("call code-wait cs-0123456789ab again"), "{out}");

    // no such session, and an id that is not one: refused
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    let (ok, out) = wait(t.path(), "cs-0123456789ab");
    assert!(!ok && out.contains("no session"), "{out}");
    let (ok, out) = wait(t.path(), "cs-0123;rm -rf /");
    assert!(!ok && out.contains("a session id looks like"), "{out}");
}

/// A report in French, or in Japanese, comes back as it was written; what drives a terminal or hides text does not.
#[test]
fn code_result_keeps_the_letters_of_every_language() {
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    std::fs::write(t.path().join("state"), "exited\n").unwrap();
    std::fs::write(t.path().join("logs"), "before\n=== talixio-code result ===\nTâche « où ça » — 日本 🙂\n\u{1b}[31mred \u{85}\u{202e}\u{200b}\u{2066}\u{feff}\u{e0041}end\n\u{ad}\u{34f}\u{61c}\u{115f}\u{17b4}\u{180e}\u{2800}\u{3164}\u{fe00}\u{ffa0}\u{fff9}. ❤\u{fe0f} مرحبا 한글\n").unwrap();
    let (ok, out) = about("code-result", t.path(), "cs-0123456789ab");
    assert!(ok && out.contains("Tâche « où ça » — 日本 🙂\n?[31mred ??????end\n???????????. ❤\u{fe0f} مرحبا 한글\n") && !out.contains("before"), "{out:?}");
}

/// An answer longer than what is kept says so, and keeps its end; the question it ends on is still found.
#[test]
fn an_answer_that_is_cut_says_so() {
    let t = tempfile::tempdir().unwrap();
    let read = |text: &str| {
        std::fs::write(t.path().join("claude.json"), serde_json::json!({ "is_error": false, "result": text }).to_string()).unwrap();
        let ran = Command::new("node").arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/answer.js")).arg(t.path().join("claude.json")).arg(t.path()).status();
        ran.is_ok().then(|| ["text", "question"].map(|f| std::fs::read_to_string(t.path().join(format!("answer-{f}"))).unwrap()))
    };
    let Some([text, _]) = read("short") else { return };
    assert_eq!(text, "short\n");
    let [text, question] = read(&format!("START{}\nQUESTION: red or blue?", "x".repeat(12_000))).unwrap();
    assert!(text.starts_with("[the first 28 characters of this answer are cut") && !text.contains("START"), "{}", &text[..200]);
    assert_eq!(question, "red or blue?\n");
}

/// `code-image` sends the build every file the Dockerfile copies (a file missing there only shows on a real Docker).
#[test]
fn the_image_is_built_with_every_file_its_dockerfile_copies() {
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    let pack = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code");
    let out = Command::new(pack.join("code-image"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TALIXIO_CODE_DOCKER", t.path().join("bin/docker"))
        .env("TMPDIR", t.path())
        .env("TALIXIO_AGENT", "/opt/talixio-agent")
        .env("CODE_SSH_KEY", "this-machine")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let dockerfile = std::fs::read_to_string(pack.join("Dockerfile")).unwrap();
    let copied: Vec<&str> = dockerfile
        .lines()
        .filter_map(|line| line.strip_prefix("COPY "))
        .filter(|rest| !rest.starts_with("--from="))
        .flat_map(|rest| rest.rsplit_once(' ').unwrap().0.split(' '))
        .collect();
    assert!(copied.contains(&"board.js"), "{copied:?}");
    for file in copied {
        assert_eq!(std::fs::read(t.path().join("built").join(file)).ok(), std::fs::read(pack.join(file)).ok(), "{file}");
    }
}

#[test]
fn a_forge_receives_its_own_token_and_never_another_ones() {
    let projects = "site=https://github.com/acme/site;cards=https://gitlab.com/acme/cards|base=release/2;own=https://gitlab.com/acme/own;far=https://git.example.org/a/b";
    let tokens = [("CODE_GIT_TOKEN", "github.com=tok-hub;gitlab.com=tok-lab;own=tok-own")];
    for (project, wanted, base) in [("site", "tok-hub", None), ("cards", "tok-lab", Some("release/2")), ("own", "tok-own", None)] {
        let t = tempfile::tempdir().unwrap();
        fake_docker(t.path(), 0);
        let (ok, out) = start_with(t.path(), projects, project, &[], &tokens);
        let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap_or_default();
        assert!(ok && env.contains(&format!("CODE_GIT_TOKEN={wanted}\n")) && env.matches("tok-").count() == 1, "{project}: {out}\n{env}");
        assert_eq!(env.lines().find_map(|l| l.strip_prefix("CODE_FROM=")), base, "{env}");
    }
    // a forge written another way is the same one, in a project's address as in the list of tokens
    for (address, given) in [("www.github.com", "github.com"), ("github.com:443", "github.com"), ("github.com", "www.github.com")] {
        let t = tempfile::tempdir().unwrap();
        fake_docker(t.path(), 0);
        let (ok, out) = start_with(t.path(), &format!("site=https://{address}/acme/site"), "site", &[], &[("CODE_GIT_TOKEN", &format!("{given}=tok-hub;gitlab.com=tok-lab"))]);
        let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap_or_default();
        assert!(ok && env.contains("CODE_GIT_TOKEN=tok-hub\n") && !env.contains("tok-lab"), "{address}: {out}");
    }
    // a forge nobody gave a token for: refused, and no other token is tried there
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    let (ok, out) = start_with(t.path(), projects, "far", &[], &tokens);
    assert!(!ok && out.contains("no git token for project \"far\" nor for git.example.org") && !out.contains("tok-") && !calls(t.path()).lines().any(|l| l.starts_with("create")), "{out}");
    // a repository a person opened with the token of another project: that token, on its forge only; never one given to a
    // project of the operator's that is gone and had its name
    let chosen = format!("{projects};more=https://gitlab.com/acme/more-12|companion|pr=draft|chosen|id=12|token=own;away=https://git.example.org/a/c|token=own;off=https://github.com/acme/off|companion|closed|id=6;gone=https://github.com/acme/gone-5|companion|chosen|id=5");
    let api = numbering_forge();
    let tokens = [("CODE_GIT_TOKEN", "github.com=tok-hub;gitlab.com=tok-lab;own=tok-own;gone=tok-old"), ("TALIXIO_CODE_FORGE_API", api.as_str())];
    for (project, wanted) in [("more", Ok("tok-own")), ("away", Err("no longer a project on git.example.org")), ("off", Err("closed to sessions")), ("gone", Ok("tok-hub"))] {
        let t = tempfile::tempdir().unwrap();
        fake_docker(t.path(), 0);
        let (ok, out) = start_with(t.path(), &chosen, project, &[], &tokens);
        let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap_or_default();
        match wanted {
            Ok(token) => assert!(ok && env.contains(&format!("CODE_GIT_TOKEN={token}\n")) && env.matches("tok-").count() == 1, "{project}: {out}\n{env}"),
            Err(why) => assert!(!ok && out.contains(why) && !out.contains("tok-") && env.is_empty(), "{project}: {out}\n{env}"),
        }
    }
    // a branch name git or a program would read otherwise
    for bad in ["--upload-pack=x", "a..b", "/a", "a b", ""] {
        let t = tempfile::tempdir().unwrap();
        fake_docker(t.path(), 0);
        let (ok, out) = start(t.path(), &format!("a=https://github.com/acme/a|base={bad}"), "a");
        assert!(!ok && out.contains("is not a branch name"), "{bad}: {out}");
    }
}

#[test]
fn a_project_has_as_many_open_sessions_as_the_machine_holds_each_with_its_own_memory() {
    let projects = "cards=https://github.com/acme/cards|companion|live=45|base=release";
    let hosts = [("CODE_EGRESS_HOSTS", "registry.npmjs.org"), ("CODE_MAX_PARALLEL", "1")];
    let go = |topic: &str, more: &[&str], projects: &str, files: &[(&str, &str)]| {
        let t = tempfile::tempdir().unwrap();
        fake_docker(t.path(), 0);
        signed_in_as(t.path(), OWNER);
        for (name, text) in files {
            std::fs::write(t.path().join(name), text).unwrap();
        }
        let (ok, out) = start_on(t.path(), projects, "cards", topic, more, &hosts);
        let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap_or_default();
        (ok, out, env, calls(t.path()))
    };
    let made = |calls: &str| calls.lines().any(|l| l.starts_with("create"));
    let (ok, out, env, calls) = go("companion", &["live"], projects, &[]);
    assert!(ok && out.contains("branch fleet/companion, open until the person ends it") && !out.contains("without a message"), "{out}");
    assert!(env.contains("CODE_COMPANION=1\n") && env.contains("CODE_LIVE=0\n") && env.contains("CODE_MAX_MINUTES=0\n") && env.contains("CODE_BRANCH=fleet/companion\n") && !env.contains("secret-claude"), "{env}");
    // counted apart, the one before is cleared away, and its memory is where the first companions had it
    assert!(calls.contains("--label talixio.code-companion=cards") && calls.contains("rm --force c-old"), "{calls}");
    assert!(calls.contains("src=talixio-code-login,dst=/home/agent/.signin") && calls.contains("src=talixio-code-login-cards,dst=/home/agent/.claude"), "{calls}");

    // another one beside it: its own branch and its own memory, from the branch asked for
    let (ok, out, env, calls) = go("export", &["live", "feature/csv"], projects, &[]);
    assert!(ok && env.contains("CODE_BRANCH=fleet/export\n") && env.contains("CODE_FROM=feature/csv\n") && env.contains("CODE_CONTINUE=0\n"), "{out}\n{env}");
    assert!(calls.contains("src=talixio-code-memory-cards.export,dst=/home/agent/.claude"), "{calls}");
    // a branch an earlier session pushed goes on as one that stays open
    let (ok, out, env, _) = go("fleet/export-20261218-0930", &["live"], projects, &[]);
    assert!(ok && env.contains("CODE_BRANCH=fleet/export-20261218-0930\n") && env.contains("CODE_COMPANION=1\n"), "{out}");
    let (ok, out, _, calls) = go("export", &["live", "--upload-pack=x"], projects, &[]);
    assert!(!ok && out.contains("is not a branch name") && !made(&calls), "{out}");

    // the same name twice: the one that runs is the answer, nothing is started
    let (ok, out, _, calls) = go("export", &["live"], projects, &[("live-running", "cs-0123456789ab\n")]);
    assert!(ok && out.contains("session cs-0123456789ab already runs on project cards, branch fleet/export:") && !made(&calls), "{out}");
    // 6 GiB: five, not six
    let (ok, out, ..) = go("export", &["live"], projects, &[("open", "a\nb\nc\nd\n")]);
    assert!(ok, "{out}");
    let (ok, out, _, calls) = go("export", &["live"], projects, &[("open", "a\nb\nc\nd\ne\n")]);
    assert!(!ok && out.contains("5 sessions are already open") && out.contains("code-stop") && !made(&calls), "{out}");

    // an ordinary session goes on beside them, with its time limit and no memory of theirs
    let (ok, out, env, calls) = go("export", &[], projects, &[]);
    assert!(ok && env.contains("CODE_MAX_MINUTES=120\n") && !env.contains("CODE_COMPANION") && !calls.contains("label talixio.code-companion=cards") && !calls.contains("--mount"), "{out}");
    // a client's code: never
    let (ok, out, ..) = go("companion", &["live"], "cards=https://github.com/acme/cards|companion|client=claude", &[]);
    assert!(!ok && out.contains("belongs to a client"), "{out}");
}

/// At night the master moves idle open sessions to its version of the image: which ones, and what the new one is told.
#[test]
fn an_idle_open_session_is_found_and_started_again_without_a_task() {
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    signed_in_as(t.path(), OWNER);
    let projects = "cards=https://github.com/acme/cards|companion|base=release";
    let (ok, out) = start_on(t.path(), projects, "cards", "export", &["live", "feature/csv", "--again"], &[]);
    let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap_or_default();
    assert!(ok && env.contains("CODE_AGAIN=1\n") && env.contains("CODE_FROM=feature/csv\n") && env.contains("CODE_BRANCH=fleet/export\n"), "{out}\n{env}");
    assert!(calls(t.path()).contains("--label talixio.code-from=feature/csv"), "{}", calls(t.path()));
    // one started as usual is given its brief; an ordinary session is never started again
    let (ok, _) = start_on(t.path(), "cards=https://github.com/acme/cards|companion", "cards", "export", &["live"], &[]);
    assert!(ok && !std::fs::read_to_string(t.path().join("copied/session.env")).unwrap().contains("CODE_AGAIN") && calls(t.path()).contains("--label talixio.code-from=@"));
    let (ok, out) = start_on(t.path(), "cards=https://github.com/acme/cards", "cards", "export", &["--again"], &[]);
    assert!(!ok && out.contains("only a session that stays open"), "{out}");

    let forget = || std::fs::write(t.path().join("calls"), "").unwrap();
    forget();
    // asked first whether it could: nothing is made, nothing cleared away; a rule changed since says no
    let (ok, out) = start_on(t.path(), "cards=https://github.com/acme/cards|companion", "cards", "export", &["live", "--could-again"], &[]);
    assert!(ok && out.contains("it could start again") && !calls(t.path()).contains("\ncreate") && !calls(t.path()).contains("rm "), "{out}\n{}", calls(t.path()));
    let (ok, out) = start_on(t.path(), "cards=https://github.com/acme/cards|client", "cards", "export", &["live", "--could-again"], &[]);
    assert!(!ok && out.contains("belongs to a client"), "{out}");
    // the container whose work the forge did not get is not cleared away with the others
    assert!(start_on(t.path(), "cards=https://github.com/acme/cards|companion", "cards", "export", &["live"], &[]).0 && calls(t.path()).contains("rm --force c-old"));
    std::fs::write(t.path().join("kept"), "c-old\n").unwrap();
    forget();
    let (ok, out) = start_on(t.path(), "cards=https://github.com/acme/cards|companion", "cards", "export", &["live"], &[]);
    assert!(ok && out.contains("is kept on") && !calls(t.path()).contains("rm --force c-old"), "{out}\n{}", calls(t.path()));

    // stopped for it only when still idle, and said to be ready only when all its work left
    let stop = |states: &str, idle: bool| {
        std::fs::write(t.path().join("state"), states).unwrap();
        let _ = std::fs::remove_file(t.path().join("inspected"));
        let docker = t.path().join("bin/docker-stop");
        std::fs::write(&docker, format!("#!/bin/bash\n[ \"$1\" != exec ] || exit {}\nexec {} \"$@\"\n", i32::from(!idle), t.path().join("bin/docker").display())).unwrap();
        std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755)).unwrap();
        let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/code-stop"))
            .args(["cs-0123456789aa", "--idle=7200"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("TALIXIO_CODE_DOCKER", &docker)
            .env("TMPDIR", t.path())
            .env("TALIXIO_AGENT", "/opt/talixio-agent")
            .env("CODE_SSH_KEY", "this-machine")
            .output()
            .unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    };
    let (ok, out) = stop("running\nexited\n0\n", true);
    assert!(ok && out.contains("stopped"), "{out}");
    for (states, idle, why) in [("running\nexited\n3\n", true, "did not get all of its work"), ("running\n", false, "in use again"), ("exited\n", true, "had already ended")] {
        let (ok, out) = stop(states, idle);
        assert!(!ok && out.contains(why), "{out}");
    }

    // those on another version, with the branch they came from; at work or asking: no time. Never one of this version
    let docker = std::fs::read_to_string(t.path().join("bin/docker")).unwrap();
    let mine = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/pack.toml");
    let version = std::fs::read_to_string(mine).unwrap().lines().find_map(|l| l.strip_prefix("version = ").map(|v| v.trim_matches('"').to_string())).unwrap();
    let list = format!("talixio-code:1\\tcs-0123456789aa\\tcards\\tfleet/export\\tfeature/csv\\ntalixio-code:1\\tcs-0123456789ab\\tcards\\tfleet/busy\\t@\\ntalixio-code:{version}\\tcs-0123456789ac\\tcards\\tfleet/new\\t@\\n");
    let docker = docker.replace("  ps) case", &format!("  exec) case \"$*\" in *789aa*) echo 9000 ;; *) exit 1 ;; esac ;;\n  ps) case \"$*\" in *code-from*) printf '{list}'; exit ;; esac; case"));
    std::fs::write(t.path().join("bin/docker"), docker).unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/code-status"))
        .arg("outdated")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TALIXIO_CODE_DOCKER", t.path().join("bin/docker"))
        .env("TMPDIR", t.path())
        .env("TALIXIO_AGENT", "/opt/talixio-agent")
        .env("CODE_SSH_KEY", "this-machine")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "cs-0123456789aa\tcards\texport\tfeature/csv\t9000\ncs-0123456789ab\tcards\tbusy\t\t\n", "{}", String::from_utf8_lossy(&out.stderr));
}

/// The attack of the review of 2026-12-25: a second repository that takes a project's name read the first one's conversation.
#[test]
fn a_session_never_takes_up_the_memory_of_another_repository() {
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    signed_in_as(t.path(), OWNER);
    let api = numbering_forge();
    let go = |projects: &str| start_on(t.path(), projects, "cards", "export", &["live"], &[("TALIXIO_CODE_FORGE_API", api.as_str())]);
    let mark = || std::fs::read_to_string(t.path().join("memory")).unwrap_or_default();
    let mine = "cards=https://github.com/Acme/Cards.git|companion";
    assert!(go(mine).0 && mark() == "github.com/acme/cards\n", "{}", mark());
    assert!(go(mine).0);
    let theirs = "cards=https://gitlab.com/shared/cards-12|companion|chosen|id=12";
    for projects in [theirs, "cards=https://github.com/else/cards|companion"] {
        let (ok, out) = go(projects);
        assert!(!ok && out.contains("is about another repository") && out.contains("--forget cards"), "{out}");
    }
    // a memory made before it was marked: its own project's goes on, a repository chosen since does not get it
    std::fs::write(t.path().join("memory"), "\n").unwrap();
    assert!(go(mine).0 && !go(theirs).0);
    // a chosen one's goes by the forge's number, whatever its new name
    std::fs::remove_file(t.path().join("memory")).unwrap();
    assert!(go(theirs).0 && mark() == "gitlab.com#12\n", "{}", mark());
    assert!(go("cards=https://gitlab.com/shared/decks-12|companion|chosen|id=12").0 && !go("cards=https://gitlab.com/shared/cards-13|companion|chosen|id=13").0);
}

#[test]
fn a_sign_in_made_for_one_project_becomes_everybodys_and_is_never_copied_while_it_is_used() {
    let go = |files: &[(&str, &str)]| {
        let t = tempfile::tempdir().unwrap();
        fake_docker(t.path(), 0);
        for (name, text) in files {
            std::fs::write(t.path().join(name), text).unwrap();
        }
        let (ok, out) = start_on(t.path(), "cards=https://github.com/acme/cards|companion", "cards", "export", &["live"], &[]);
        (ok, out, calls(t.path()))
    };
    // a volume of another name is not one of ours
    let (ok, out, calls) = go(&[("volumes", "somebody-elses\ntalixio-code-login-demo\n"), ("whose", OWNER)]);
    assert!(calls.contains(&format!("volume create --label talixio.code-account={OWNER} talixio-code-account")), "{calls}");
    assert!(ok && out.contains("now serves every project"), "{out}");
    assert!(calls.contains("volume create --label talixio.code-login=shared talixio-code-login") && calls.contains("run --rm --network none --cap-drop=ALL") && calls.contains("src=talixio-code-login-demo,dst=/home/agent/.claude"), "{calls}");
    assert!(!calls.contains("src=somebody-elses"), "{calls}");

    // moved, but the server did not say whose: nothing starts on it
    let (ok, out, calls) = go(&[("volumes", "talixio-code-login-demo\n")]);
    assert!(!ok && out.contains("is not known") && !calls.contains("\ncreate"), "{out}\n{calls}");

    // a session started by an earlier version still uses it: which one to stop
    let (ok, out, calls) = go(&[("volumes", "talixio-code-login-demo\n"), ("holder", "cs-0123456789ab\n")]);
    assert!(!ok && out.contains("code-stop cs-0123456789ab") && !calls.contains("volume create") && !calls.contains("\ncreate"), "{out}\n{calls}");
    // no sign-in in it: the volume made for it goes away again
    let (ok, out, calls) = go(&[("volumes", "talixio-code-login-demo\n"), ("moves", "1")]);
    assert!(!ok && out.contains("fleet-live-login.sh") && calls.contains("volume rm talixio-code-login"), "{out}\n{calls}");
}

/// A name that would be SQL or an option is refused before anything starts.
#[test]
fn the_tests_database_takes_plain_names_only() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/postgres-start");
    for name in ["x\"; DROP DATABASE postgres; --", "--help", "", "a b"] {
        let home = tempfile::tempdir().unwrap();
        let out = Command::new("bash").arg(&script).arg("app_test").arg(name).env("HOME", home.path()).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{name}");
        assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0, "nothing started for {name}");
    }
}

/// The fleet merges for a project only where it was opened, never for a client's, and never past a no.
#[test]
fn a_merge_is_only_given_where_it_was_opened() {
    let base = "https://github.com/acme/site|companion|pr=draft";
    for (rules, open) in [
        ("", false), ("|merge", true), ("|merge|merge=off", false), ("|merge|pr=off", false), ("|merge|client=claude", false),
    ] {
        let t = tempfile::tempdir().unwrap();
        fake_docker(t.path(), 0);
        let (_, out) = start(t.path(), &format!("site={base}{rules}"), "site");
        let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap_or_default();
        assert!(env.contains("CODE_REPO_URL=") && env.contains("CODE_MERGE=1\n") == open, "{rules}: {out}\n{env}");
    }
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    let (ok, out) = start(t.path(), &format!("site={base}|merge=$(id)"), "site");
    assert!(!ok && out.contains("this is for the operator"), "{out}");
}

/// What a person takes back holds at once in the sessions that are open, and one that cannot be told is not passed over.
#[test]
fn open_sessions_are_told_when_merging_is_taken_back() {
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    std::fs::write(t.path().join("open"), "c1\nc2\n").unwrap();
    let tell = |how: &str, deaf: &str| {
        let docker = t.path().join("bin/docker-tell");
        std::fs::write(&docker, format!("#!/bin/bash\n[ \"$1 $2\" != 'exec {deaf}' ] || exit 1\nexec {} \"$@\"\n", t.path().join("bin/docker").display())).unwrap();
        std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755)).unwrap();
        let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/code-stop"))
            .args(["site", how])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("TALIXIO_CODE_DOCKER", &docker)
            .env("TMPDIR", t.path())
            .env("TALIXIO_AGENT", "/opt/talixio-agent")
            .env("CODE_SSH_KEY", "this-machine")
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stderr).to_string())
    };
    assert_eq!(tell("--merge=off", ""), (true, String::new()));
    let said = calls(t.path());
    assert!(said.contains("exec c1 sh -c touch /run/talixio/no-merge") && said.contains("exec c2 sh -c touch") && said.contains("code-companion=site"), "{said}");
    let (ok, why) = tell("--merge=off", "c1");
    assert!(!ok && why.contains("1 open session(s) of \"site\" could not be told"), "{why}");
    assert!(tell("--merge=on", "").0 && calls(t.path()).contains("exec c1 sh -c rm -f /run/talixio/no-merge"));
}
