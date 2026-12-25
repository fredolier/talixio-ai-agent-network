//! The `code` pack's pull request (CODE_OPEN_PR): `open-pr.js`, run by the session script as root
//! after the push, against a stand-in for GitHub's API. It reuses an open pull request of the
//! branch, opens one on the default branch otherwise, sends root's token and nothing else, and
//! never asks for more than reading pull requests and opening one.
#![cfg(unix)]

use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

/// A stand-in for GitHub: answers each request from `answer(method_and_path)` and keeps them.
fn fake_github(answer: fn(&str) -> (u16, String)) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let kept = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let (mut head, mut length) = (String::new(), 0usize);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" { break; }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") { length = v.trim().parse().unwrap_or(0); }
                head.push_str(&line);
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let request = head.lines().next().unwrap_or("").to_string();
            let (status, json) = answer(&request);
            kept.lock().unwrap().push(format!("{head}\n{}", String::from_utf8_lossy(&body)));
            let _ = (&stream).write_all(format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}", json.len()).as_bytes());
        }
    });
    (port, seen)
}

fn run(port: u16, branch: &str, draft: &str) -> String { run_onto(port, branch, draft, "") }

fn run_onto(port: u16, branch: &str, draft: &str, base: &str) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path();
    std::fs::write(t.join("git-token"), "secret-git-token\n").unwrap();
    std::fs::write(t.join("brief.md"), "# Add the export button\n\nOn the reports page.\n").unwrap();
    std::fs::write(t.join("claude.json"), r#"{"is_error":false,"result":"Added the button and its test."}"#).unwrap();
    let out = Command::new("node")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/open-pr.js"))
        .env("OWNER", "acme").env("REPO", "app").env("BRANCH", branch).env("DRAFT", draft).env("BASE", base)
        .env("TOKEN_FILE", t.join("git-token")).env("BRIEF", t.join("brief.md")).env("ANSWER", t.join("claude.json"))
        .env("API", format!("http://127.0.0.1:{port}"))
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn run_gitlab(port: u16, branch: &str, brief: &str) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path();
    std::fs::write(t.join("git-token"), "secret-git-token\n").unwrap();
    std::fs::write(t.join("brief.md"), brief).unwrap();
    std::fs::write(t.join("claude.json"), r#"{"result":"Done."}"#).unwrap();
    let out = Command::new("node")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/open-pr.js"))
        .env("FORGE", "gitlab").env("PROJECT", "talixio/clients/a").env("BRANCH", branch).env("DRAFT", "draft")
        .env("TOKEN_FILE", t.join("git-token")).env("BRIEF", t.join("brief.md")).env("ANSWER", t.join("claude.json"))
        .env("API", format!("http://127.0.0.1:{port}/api/v4"))
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok { eprintln!("skipped: needs node, as in the session's container"); }
    ok
}

#[test]
fn a_session_opens_its_pull_request_on_the_default_branch_with_roots_token() {
    if !node() { return; }
    let (port, seen) = fake_github(|request| match request {
        r if r.starts_with("GET /repos/acme/app/pulls?") => (200, "[]".into()),
        r if r.starts_with("GET /repos/acme/app ") => (200, r#"{"default_branch":"main","private":true}"#.into()),
        r if r.starts_with("POST /repos/acme/app/pulls ") => (201, r#"{"html_url":"https://github.com/acme/app/pull/7"}"#.into()),
        _ => (404, "{}".into()),
    });
    assert_eq!(run(port, "fleet/export-2026-12-18", "draft"), "pull request: https://github.com/acme/app/pull/7");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 3, "{seen:#?}");
    assert!(seen[0].contains("head=acme:fleet%2Fexport-2026-12-18"), "{seen:#?}");
    assert!(seen.iter().all(|h| h.to_ascii_lowercase().contains("authorization: bearer secret-git-token\r\n")), "{seen:#?}");
    let post = &seen[2];
    assert!(post.contains("\"title\":\"Add the export button\"") && post.contains("\"base\":\"main\"") && post.contains("\"head\":\"fleet/export-2026-12-18\""), "{post}");
    assert!(post.contains("\"draft\":true") && post.contains("Added the button and its test.") && post.contains("Review and merge stay a person"), "{post}");
    // nothing that merges, closes or changes a pull request
    assert!(!seen.iter().any(|h| h.starts_with("PUT") || h.starts_with("PATCH") || h.starts_with("DELETE") || h.contains("/merge")), "{seen:#?}");
}

/// What a person asked, and what was answered, is not for everybody who can read a public repository.
#[test]
fn a_repository_that_is_not_private_never_shows_what_was_asked() {
    if !node() { return; }
    let (port, seen) = fake_github(|request| match request {
        r if r.starts_with("POST ") => (201, r#"{"html_url":"https://github.com/acme/app/pull/7","web_url":"https://gitlab.com/x"}"#.into()),
        r if r.contains("state=open") => (200, "[]".into()),
        r if r.starts_with("GET /api/v4/") => (200, r#"{"default_branch":"main","visibility":"internal"}"#.into()),
        r if r.starts_with("GET /repos/acme/app ") => (200, r#"{"default_branch":"main","private":false}"#.into()),
        _ => (404, "{}".into()),
    });
    assert!(run(port, "fleet/export", "draft").contains("/pull/7"));
    assert!(run_gitlab(port, "fleet/export", "# Add the export\n").contains("gitlab.com/x"));
    let posts: Vec<String> = seen.lock().unwrap().iter().filter(|h| h.starts_with("POST ")).cloned().collect();
    assert_eq!(posts.len(), 2);
    for post in &posts {
        assert!(post.contains("fleet/export\"") && !post.contains("Add the") && !post.contains("Added the button") && !post.contains("Done."), "{post}");
    }
}

#[test]
fn a_session_that_continues_reuses_its_open_pull_request() {
    if !node() { return; }
    let (port, seen) = fake_github(|request| match request {
        r if r.starts_with("GET /repos/acme/app/pulls?") => (200, r#"[{"html_url":"https://github.com/acme/app/pull/5"}]"#.into()),
        _ => (500, "{}".into()),
    });
    assert_eq!(run(port, "fleet/export-2026-12-18", "ready"), "pull request: https://github.com/acme/app/pull/5");
    assert_eq!(seen.lock().unwrap().len(), 1, "no second pull request");
}

#[test]
fn a_refused_pull_request_is_said_and_the_default_branch_is_never_the_head() {
    if !node() { return; }
    let (port, _) = fake_github(|request| match request {
        r if r.starts_with("GET /repos/acme/app/pulls?") => (200, "[]".into()),
        r if r.starts_with("GET /repos/acme/app ") => (200, r#"{"default_branch":"main"}"#.into()),
        r if r.starts_with("POST ") => (403, "{\"message\":\"Resource not accessible by personal access token\"}".into()),
        _ => (404, "{}".into()),
    });
    assert_eq!(run(port, "fleet/export-2026-12-18", "ready"), "pull request: not opened (GitHub answered 403: Resource not accessible by personal access token)");
    let (port, seen) = fake_github(|request| match request {
        r if r.starts_with("GET /repos/acme/app/pulls?") => (200, "[]".into()),
        _ => (200, r#"{"default_branch":"main"}"#.into()),
    });
    assert_eq!(run(port, "main", "ready"), "pull request: not opened (the branch is the default branch)");
    assert!(!seen.lock().unwrap().iter().any(|h| h.starts_with("POST")));
    // a project whose work goes to another branch (`base=`): that one is asked for, and is never the head either
    let (port, seen) = fake_github(|request| match request {
        r if r.starts_with("GET /repos/acme/app/pulls?") => (200, "[]".into()),
        r if r.starts_with("POST ") => (201, r#"{"html_url":"https://github.com/acme/app/pull/8"}"#.into()),
        _ => (200, r#"{"default_branch":"main"}"#.into()),
    });
    assert_eq!(run_onto(port, "fleet/x", "ready", "develop"), "pull request: https://github.com/acme/app/pull/8");
    assert!(seen.lock().unwrap().iter().any(|h| h.starts_with("POST") && h.contains("\"base\":\"develop\"")));
    assert_eq!(run_onto(port, "develop", "ready", "develop"), "pull request: not opened (the branch is the one to merge into)");
    // a branch name that would steer the API path is refused before any request
    let (port, seen) = fake_github(|_| (200, "[]".into()));
    assert_eq!(run(port, "x&head=other:y", "ready"), "pull request: not opened (no repository on this forge)");
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn a_client_session_on_gitlab_opens_a_draft_merge_request_titled_from_the_brief() {
    if !node() { return; }
    let (port, seen) = fake_github(|request| match request {
        r if r.starts_with("GET /api/v4/projects/talixio%2Fclients%2Fa/merge_requests?state=opened&source_branch=fleet%2Fexport-2026-12-18 ") => (200, "[]".into()),
        r if r.starts_with("GET /api/v4/projects/talixio%2Fclients%2Fa ") => (200, r#"{"default_branch":"develop","visibility":"private"}"#.into()),
        r if r.starts_with("POST /api/v4/projects/talixio%2Fclients%2Fa/merge_requests ") => (201, r#"{"web_url":"https://gitlab.com/talixio/clients/a/-/merge_requests/3"}"#.into()),
        _ => (404, "{}".into()),
    });
    let brief = "This repository belongs to a client of the operator. Keep its code and data inside it.\n\n# Add the export\n";
    assert_eq!(run_gitlab(port, "fleet/export-2026-12-18", brief), "pull request: https://gitlab.com/talixio/clients/a/-/merge_requests/3");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 3, "{seen:#?}");
    let post = &seen[2];
    assert!(post.contains("\"title\":\"Draft: Add the export\"") && post.contains("\"target_branch\":\"develop\"") && post.contains("\"source_branch\":\"fleet/export-2026-12-18\""), "{post}");
    assert!(seen.iter().all(|h| h.to_ascii_lowercase().contains("authorization: bearer secret-git-token\r\n")), "{seen:#?}");
    // a project path that would climb is refused before any request
    let (port, seen) = fake_github(|_| (200, "[]".into()));
    let out = Command::new("node")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/open-pr.js"))
        .env("FORGE", "gitlab").env("PROJECT", "../admin").env("BRANCH", "fleet/x").env("TOKEN_FILE", "/nonexistent")
        .env("API", format!("http://127.0.0.1:{port}/api/v4"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "pull request: not opened (no repository on this forge)");
    assert!(seen.lock().unwrap().is_empty());
}
