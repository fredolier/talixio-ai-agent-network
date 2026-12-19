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
  ps) case "$*" in *code-project=*) i=0; while [ $i -lt {n} ]; do i=$((i+1)); echo c$i; done ;; esac ;;
  create) echo 0123456789abcdef ;;
  cp) cp -r "${{2%/.}}/." {copied}/ ;;
  *) ;;
esac
"#,
        log = dir.join("calls").display(),
        pack = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/pack.toml").display(),
        n = running_on_project,
        copied = dir.join("copied").display()
    );
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::create_dir_all(dir.join("copied")).unwrap();
    std::fs::write(dir.join("bin/docker"), script).unwrap();
    std::fs::set_permissions(dir.join("bin/docker"), std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn start(dir: &Path, projects: &str, project: &str) -> (bool, String) {
    std::fs::write(dir.join("brief.md"), "Add the export.\n").unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/code-start"))
        .args([project, "export", dir.join("brief.md").to_str().unwrap()])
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
    let (ok, out) = start(t.path(), "site=https://github.com/acme/site;client-a=https://gitlab.com/talixio/clients/a|client|pr=draft|max=1", "client-a");
    assert!(ok && out.contains("session cs-") && out.contains("project client-a"), "{out}");
    let env = std::fs::read_to_string(t.path().join("copied/session.env")).unwrap();
    assert!(env.contains("CODE_REPO_URL=https://gitlab.com/talixio/clients/a\n") && env.contains("CODE_OPEN_PR=draft\n") && env.contains("CODE_FORGE=gitlab\n") && env.contains("CODE_CLIENT=1\n"), "{env}");
    let brief = std::fs::read_to_string(t.path().join("copied/brief.md")).unwrap();
    assert!(brief.starts_with("This repository belongs to a client of the operator.") && brief.ends_with("Add the export.\n"), "{brief}");
    assert!(calls(t.path()).contains("--label talixio.code-client=1"), "{}", calls(t.path()));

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

    // a rule the pack does not know: refused, for the operator
    let t = tempfile::tempdir().unwrap();
    fake_docker(t.path(), 0);
    let (ok, out) = start(t.path(), "a=https://github.com/acme/a|merge", "a");
    assert!(!ok && out.contains("is not a project rule") && !calls(t.path()).lines().any(|l| l.starts_with("create")), "{out}");
}
