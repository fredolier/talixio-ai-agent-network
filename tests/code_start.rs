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
  volume) [ -f {signed} ] ;;
  ps) case "$*" in *code-live=*exited*) echo c-old ;; *code-live=*) cat {live} 2>/dev/null ;; *code-project=*) i=0; while [ $i -lt {n} ]; do i=$((i+1)); echo c$i; done ;; esac ;;
  create) echo 0123456789abcdef ;;
  cp) cp -r "${{2%/.}}/." {copied}/ ;;
  inspect) [ -f {state} ] || exit 1; n=$(wc -l < {calls_inspect} 2>/dev/null || echo 0); echo x >> {calls_inspect}; sed -n "$((n+1))p" {state} | grep . || tail -n 1 {state} ;;
  logs) echo "last line" ;;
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
        live = dir.join("live-running").display(),
        built = dir.join("built").display()
    );
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::create_dir_all(dir.join("copied")).unwrap();
    std::fs::write(dir.join("bin/docker"), script).unwrap();
    std::fs::set_permissions(dir.join("bin/docker"), std::fs::Permissions::from_mode(0o755)).unwrap();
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
    let (ok, out) = start(t.path(), "a=https://github.com/acme/a|merge", "a");
    assert!(!ok && out.contains("is not a project rule") && !calls(t.path()).lines().any(|l| l.starts_with("create")), "{out}");
}

#[test]
fn a_live_session_needs_the_owners_mark_their_sign_in_and_a_list_of_hosts() {
    if Command::new("bash").arg("--version").output().is_err() {
        return;
    }
    const HOSTS: &[(&str, &str)] = &[("CODE_EGRESS_HOSTS", "registry.npmjs.org")];
    let site = "site=https://github.com/acme/site|live=45";
    let made = |dir: &Path| calls(dir).lines().any(|l| l.starts_with("create"));
    let fresh = |signed_in: bool| {
        let t = tempfile::tempdir().unwrap();
        fake_docker(t.path(), 0);
        if signed_in {
            std::fs::write(t.path().join("signed-in"), "").unwrap();
        }
        t
    };

    // allowed: the person's sign-in is mounted, the master's Claude token stays out, the idle time is the project's
    let t = fresh(true);
    let (ok, out) = start_with(t.path(), site, "site", &["live"], HOSTS);
    assert!(ok && out.contains("under the name \"Fleet: site, export-") && out.contains("after 45 minutes"), "{out}");
    let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap();
    assert!(env.contains("CODE_LIVE=45\n") && env.contains("CLAUDE_CODE_OAUTH_TOKEN=\n") && !env.contains("secret-claude"), "{env}");
    assert!(calls(t.path()).contains("--mount type=volume,src=talixio-code-login-site,dst=/home/agent/.claude --label talixio.code-live=site"), "{}", calls(t.path()));

    // the same project without the word: an ordinary session, without the sign-in
    let t = fresh(true);
    let (ok, out) = start_with(t.path(), site, "site", &[], HOSTS);
    let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap();
    assert!(ok && env.contains("secret-claude") && !env.contains("CODE_LIVE") && !calls(t.path()).contains("talixio-code-login"), "{out}");

    // refused, and nothing made
    for (signed_in, projects, more, hosts, why) in [
        (true, "site=https://github.com/acme/site", "live", HOSTS, "not marked live"),
        (true, "site=https://github.com/acme/site|live|client", "live", HOSTS, "belongs to a client"),
        (true, site, "live", &[][..], "CODE_EGRESS_HOSTS"),
        (false, site, "live", HOSTS, "fleet-live-login.sh site"),
        (true, site, "alive", HOSTS, "usage"),
        (true, "site=https://github.com/acme/site|live=0", "live", HOSTS, "not a project rule"),
    ] {
        let t = fresh(signed_in);
        let (ok, out) = start_with(t.path(), projects, "site", &[more], hosts);
        assert!(!ok && out.contains(why) && !made(t.path()), "{projects} {more}: {out}");
    }

    // a second live session on the same sign-in
    let t = fresh(true);
    std::fs::write(t.path().join("live-running"), "c1\n").unwrap();
    let (ok, out) = start_with(t.path(), site, "site", &["live"], HOSTS);
    assert!(!ok && out.contains("a live session already runs") && !made(t.path()), "{out}");
}

fn wait(dir: &Path, id: &str) -> (bool, String) {
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/code-wait"))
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
    // a forge nobody gave a token for: refused, and no other token is tried there
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    let (ok, out) = start_with(t.path(), projects, "far", &[], &tokens);
    assert!(!ok && out.contains("no git token for project \"far\" nor for git.example.org") && !out.contains("tok-") && !calls(t.path()).lines().any(|l| l.starts_with("create")), "{out}");
    // a branch name git or a program would read otherwise
    for bad in ["--upload-pack=x", "a..b", "/a", "a b", ""] {
        let t = tempfile::tempdir().unwrap();
        fake_docker(t.path(), 0);
        let (ok, out) = start(t.path(), &format!("a=https://github.com/acme/a|base={bad}"), "a");
        assert!(!ok && out.contains("is not a branch name"), "{bad}: {out}");
    }
}

#[test]
fn a_companion_is_the_only_live_session_of_its_project_and_has_no_time_limit() {
    let projects = "cards=https://github.com/acme/cards|companion|live=45";
    let hosts = [("CODE_EGRESS_HOSTS", "registry.npmjs.org"), ("CODE_MAX_PARALLEL", "1")];
    let go = |topic: &str, more: &[&str], projects: &str| {
        let t = tempfile::tempdir().unwrap();
        fake_docker(t.path(), 0);
        std::fs::write(t.path().join("signed-in"), "").unwrap();
        let (ok, out) = start_on(t.path(), projects, "cards", topic, more, &hosts);
        let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap_or_default();
        (ok, out, env, calls(t.path()))
    };
    let (ok, out, env, calls) = go("companion", &["live"], projects);
    assert!(ok && out.contains("branch fleet/companion, open until the person ends it") && !out.contains("without a message"), "{out}");
    assert!(env.contains("CODE_COMPANION=1\n") && env.contains("CODE_LIVE=0\n") && env.contains("CODE_MAX_MINUTES=0\n") && env.contains("CODE_BRANCH=fleet/companion\n") && !env.contains("secret-claude"), "{env}");
    // counted apart, and the one before is cleared away
    assert!(calls.contains("--label talixio.code-companion=cards") && calls.contains("rm --force c-old"), "{calls}");

    // another live session there would clean its memory away
    let (ok, out, ..) = go("export", &["live"], projects);
    assert!(!ok && out.contains("has a companion"), "{out}");
    // an ordinary session goes on beside it, with its time limit
    let (ok, out, env, calls) = go("export", &[], projects);
    assert!(ok && env.contains("CODE_MAX_MINUTES=120\n") && !env.contains("CODE_COMPANION") && !calls.contains("label talixio.code-companion=cards"), "{out}");
    // a client's code: never
    let (ok, out, ..) = go("companion", &["live"], "cards=https://github.com/acme/cards|companion|client=claude");
    assert!(!ok && out.contains("belongs to a client"), "{out}");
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
