//! `code-repos` and what `code-start` makes of it, against a stand-in forge: a whole account opened by one line of the
//! operator's list, whose other lines keep their rules whatever name a repository is asked by.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::process::Command;
use std::sync::{Arc, Mutex};

/// A forge that answers every request with `answer`, and keeps what it was asked (first line and authorization).
fn forge(answer: &'static str, status: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let heard = Arc::new(Mutex::new(Vec::new()));
    let kept = heard.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let lines: Vec<String> = BufReader::new(stream.try_clone().unwrap()).lines().map(|l| l.unwrap()).take_while(|l| !l.is_empty()).collect();
            let auth = lines.iter().find(|l| l.to_lowercase().starts_with("authorization:")).cloned().unwrap_or_default();
            kept.lock().unwrap().push(format!("{} {auth}", lines[0]));
            write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len()).unwrap();
        }
    });
    (address, heard)
}

const GITHUB: &str = r#"[
 {"full_name":"acme/Site.Web","pushed_at":"2026-12-25T10:00:00Z"},
 {"full_name":"acme/cards","pushed_at":"2026-12-24T10:00:00Z"},
 {"full_name":"acme/customer","pushed_at":"2026-12-23T10:00:00Z"},
 {"full_name":"acme/old","archived":true},
 {"full_name":"other/cards"},
 {"full_name":"acme/x\";touch /tmp/planted;\""}]"#;
const TOKENS: &str = "github.com=tok-hub;gitlab.com=tok-lab";

fn repos(projects: &str, api: &str, args: &[&str]) -> (bool, String) {
    let out = Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/packs/code/code-repos"))
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TALIXIO_AGENT", "/opt/talixio-agent")
        .env("TALIXIO_CODE_FORGE_API", api)
        .env("CODE_GIT_TOKEN", TOKENS)
        .env("CODE_PROJECTS", projects)
        .output()
        .unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn has_python() -> bool {
    Command::new("/usr/bin/python3").arg("--version").output().is_ok()
}

#[test]
fn one_line_opens_every_repository_of_an_account() {
    if !has_python() {
        return;
    }
    let (api, heard) = forge(GITHUB, "200 OK");
    let projects = "client-a=https://github.com/Acme/Customer.git|client;mine=https://github.com/acme/*|companion|pr=draft";
    let (ok, out) = repos(projects, &api, &[]);
    // the operator's lines first, then the account's: neither archived ones, nor another account's, nor a name that is not one
    assert!(ok, "{out}");
    assert_eq!(
        out,
        "client-a\thttps://github.com/Acme/Customer.git\tclient\t\nsite-web\thttps://github.com/acme/Site.Web\tcompanion|pr=draft\t2026-12-25T10:00:00Z\ncards\thttps://github.com/acme/cards\tcompanion|pr=draft\t2026-12-24T10:00:00Z\n"
    );
    let heard = heard.lock().unwrap().join("\n");
    assert!(heard.contains("Bearer tok-hub") && !heard.contains("tok-lab"), "{heard}");

    // by its name, however it is written
    for name in ["Site.Web", "site-web"] {
        assert_eq!(repos(projects, &api, &[name]), (true, "site-web=https://github.com/acme/Site.Web|companion|pr=draft\n".into()));
    }
    // a client's repository asked by its own name keeps its line, and its rule
    assert_eq!(repos(projects, &api, &["customer"]), (true, "client-a=https://github.com/Acme/Customer.git|client\n".into()));
    let (ok, out) = repos(projects, &api, &["sites-web"]);
    assert!(!ok && out.contains("no project \"sites-web\"; close to it: site-web"), "{out}");
}

#[test]
fn what_code_repos_refuses() {
    if !has_python() {
        return;
    }
    let (api, heard) = forge(GITHUB, "200 OK");
    for (projects, why) in [
        ("all=https://github.com/*", "must be https://<forge>/<account>/*"),
        ("all=http://github.com/acme/*", "must be https://<forge>/<account>/*"),
        ("all=https://github.com/acme/*|worker", "the rule worker is given project by project"),
        ("all=https://git.example.org/acme/*", "no git token for git.example.org"),
    ] {
        let (ok, out) = repos(projects, &api, &[]);
        assert!(!ok && out.contains(why) && !out.contains("tok-"), "{projects}: {out}");
    }
    assert!(heard.lock().unwrap().is_empty());
    // the same name twice: the person says which
    let (gitlab, _) = forge(r#"[{"path_with_namespace":"acme/cards"},{"path_with_namespace":"acme/Cards_"}]"#, "200 OK");
    let (ok, out) = repos("lab=https://gitlab.com/acme/*", &gitlab, &["cards"]);
    assert!(!ok && out.contains("several repositories are called \"cards\""), "{out}");
    // a refusal, and an address the token would follow elsewhere
    let (refused, _) = forge("{}", "401 Unauthorized");
    let (ok, out) = repos("mine=https://github.com/acme/*", &refused, &[]);
    assert!(!ok && out.contains("answered 401") && !out.contains("tok-"), "{out}");
    let (elsewhere, followed) = forge("[]", "200 OK");
    let (moved, _) = forge("", Box::leak(format!("302 Found\r\nLocation: {elsewhere}/x").into_boxed_str()));
    let (ok, out) = repos("mine=https://github.com/acme/*", &moved, &[]);
    assert!(!ok && out.contains("answered 302") && followed.lock().unwrap().is_empty(), "{out}");
}

/// code-start on a repository nobody listed: its account's rules; on a client's, asked by its other name: refused.
#[test]
fn a_session_starts_on_a_repository_of_an_opened_account() {
    if !has_python() {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let (api, _) = forge(GITHUB, "200 OK");
    let start = |project: &str| {
        let t = tempfile::tempdir().unwrap();
        let at = |p: &str| t.path().join(p);
        std::fs::create_dir(at("copied")).unwrap();
        std::fs::write(at("brief.md"), "Hello.\n").unwrap();
        std::fs::write(
            at("docker"),
            format!(
                "#!/bin/bash\necho \"$*\" >> {0}/calls\ncase \"$1\" in version) echo 27.0 ;; image) sed -n 's/^version = \"\\(.*\\)\"$/\\1/p' {1} | head -n 1 ;; info) echo 6442450944 ;; create) echo 0123456789abcdef ;; cp) cp -r \"${{2%/.}}/.\" {0}/copied/ ;; esac\n",
                t.path().display(),
                concat!(env!("CARGO_MANIFEST_DIR"), "/packs/code/pack.toml")
            ),
        )
        .unwrap();
        std::fs::set_permissions(at("docker"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let out = Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/packs/code/code-start"))
            .args([project, "export", at("brief.md").to_str().unwrap(), "live"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("TMPDIR", t.path())
            .env("TALIXIO_AGENT", "/opt/talixio-agent")
            .env("TALIXIO_CODE_DOCKER", at("docker"))
            .env("TALIXIO_CODE_FORGE_API", &api)
            .env("CODE_SSH_KEY", "this-machine")
            .env("CODE_GIT_TOKEN", TOKENS)
            .env("CODE_PROJECTS", "client-a=https://github.com/acme/customer|client;mine=https://github.com/acme/*|companion")
            .output()
            .unwrap();
        let read = |p: &str| std::fs::read_to_string(at(p)).unwrap_or_default();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)), read("copied/session.env"), read("calls"))
    };
    let (ok, out, env, calls) = start("site.web");
    assert!(!ok && out.contains("a project name is made of"), "{out}{env}{calls}");
    let (ok, out, env, calls) = start("site-web");
    assert!(ok && out.contains("project site-web, branch fleet/export"), "{out}");
    assert!(env.contains("CODE_REPO_URL=https://github.com/acme/Site.Web\n") && env.contains("CODE_GIT_TOKEN=tok-hub\n") && calls.contains("src=talixio-code-memory-site-web.export"), "{env}{calls}");
    for (project, why) in [("customer", "belongs to a client"), ("mine", "opens a whole account"), ("nothing-here", "no project \"nothing-here\"")] {
        let (ok, out, _, calls) = start(project);
        assert!(!ok && out.contains(why) && !calls.contains("create "), "{project}: {out}");
    }
}
