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

/// A forge that answers each path with its status, a header and a body; the rest is 404.
fn forge_of(pages: Vec<(&'static str, String)>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let here = address.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let lines: Vec<String> = BufReader::new(stream.try_clone().unwrap()).lines().map(|l| l.unwrap()).take_while(|l| !l.is_empty()).collect();
            let path = lines[0].split(' ').nth(1).unwrap().split('?').next().unwrap().to_string();
            let page = pages.iter().find(|(p, _)| *p == path).map(|(_, body)| body.as_str());
            let (status, body) = match page {
                Some(b) if b.starts_with('/') => (format!("301 Moved Permanently\r\nLocation: {here}{b}"), ""),
                Some(b) => ("200 OK".into(), b),
                None => ("404 Not Found".into(), "{}"),
            };
            write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    address
}

/// The hole of the review of 2026-12-25: a client's repository under another address than its line lost the rule `client`.
#[test]
fn a_clients_repository_keeps_its_rule_however_its_address_is_written_and_after_a_new_name() {
    if !has_python() {
        return;
    }
    let listing = r#"[{"full_name":"acme/customer","id":7},{"full_name":"acme/cards","id":8}]"#;
    let api = forge_of(vec![
        ("/user/repos", listing.into()),
        ("/repos/acme/before", "/repositories/7".into()),
        ("/repositories/7", r#"{"id":7}"#.into()),
        ("/repos/acme/elsewhere", r#"{"id":99}"#.into()),
        ("/api/v4/projects", r#"[{"path_with_namespace":"acme/customer","id":7}]"#.into()),
        ("/api/v4/projects/acme%2Fbefore", "/api/v4/projects/7".into()),
        ("/api/v4/projects/7", r#"{"id":7}"#.into()),
    ]);
    for (forge, address) in [
        ("github.com", "https://github.com/acme/before"),
        ("github.com", "https://github.com:443/acme/customer"),
        ("github.com", "https://www.github.com/acme/customer.git/"),
        ("github.com", "https://github.com//acme/./customer"),
        ("gitlab.com", "https://gitlab.com/acme/before"),
    ] {
        let (ok, out) = repos(&format!("client-a={address}|client;mine=https://{forge}/acme/*|companion"), &api, &[]);
        assert!(ok && !out.contains("\ncustomer\t"), "{address}: {out}");
    }
    // a line that is another repository's changes nothing
    let (ok, out) = repos("x=https://github.com/acme/elsewhere|client;mine=https://github.com/acme/*|companion", &api, &[]);
    assert!(ok && out.contains("\ncustomer\t"), "{out}");
    // a client's repository the forge does not show: nothing opens; without that rule, the line only stays as it is
    let (ok, out) = repos("client-a=https://github.com/acme/gone|client=claude;mine=https://github.com/acme/*|companion", &api, &["cards"]);
    assert!(!ok && out.contains("does not show the repository of the line \"client-a\"") && !out.contains("tok-"), "{out}");
    let (ok, out) = repos("eu=https://github.com/acme/gone|europe;mine=https://github.com/acme/*|companion", &api, &["cards"]);
    assert!(!ok && out.contains("the line \"eu\", which keeps it from sessions"), "{out}");
    assert!(repos("old=https://github.com/acme/gone;mine=https://github.com/acme/*|companion", &api, &["cards"]).0);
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
                "#!/bin/bash\necho \"$*\" >> {0}/calls\ncase \"$1\" in version) echo 27.0 ;; image) sed -n 's/^version = \"\\(.*\\)\"$/\\1/p' {1} | head -n 1 ;; info) echo 6442450944 ;; volume) case \"$*\" in *code-account*) echo 1290270d-985b-401b-8511-7a96c5755dc3 ;; esac ;; create) echo 0123456789abcdef ;; cp) cp -r \"${{2%/.}}/.\" {0}/copied/ ;; esac\n",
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

/// `--all`: what the tokens reach and nobody opened, each forge asked with its own token, a project's token when it is all there is.
#[test]
fn everything_the_tokens_reach_is_told_to_the_person() {
    if !has_python() {
        return;
    }
    let api = forge_of(vec![
        ("/user/repos", r#"[{"full_name":"acme/site","pushed_at":"2026-12-25","id":1},{"full_name":"acme/cards","pushed_at":"2026-12-24","id":2},{"full_name":"acme/gone-away","id":3}]"#.into()),
        ("/api/v4/projects", r#"[{"path_with_namespace":"acme/tools/cards","last_activity_at":"2026-12-23","id":12},{"path_with_namespace":"acme/anki","id":13}]"#.into()),
    ]);
    let all = |projects: &str, tokens: &str| {
        let out = Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/packs/code/code-repos"))
            .arg("--all")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("TALIXIO_AGENT", "/opt/talixio-agent")
            .env("TALIXIO_CODE_FORGE_API", &api)
            .env("CODE_GIT_TOKEN", tokens)
            .env("CODE_PROJECTS", projects)
            .output()
            .unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    };
    let anki = "anki=https://gitlab.com/acme/anki|companion";
    let (ok, out) = all(&format!("{anki};cards=https://github.com/acme/cards|closed|id=2;old=https://github.com/acme/before|client|id=3"), "github.com=tok-hub;anki=tok-lab");
    assert!(ok, "{out}");
    // the closed one keeps its line; the client's, renamed since, is told by its line alone; a name that is taken gets its group's
    assert_eq!(
        out,
        "anki\thttps://gitlab.com/acme/anki\tcompanion\t\t\t13\ncards\thttps://github.com/acme/cards\tclosed|id=2\t2026-12-24\t\t2\nold\thttps://github.com/acme/before\tclient|id=3\t\t\t\n\
         site\thttps://github.com/acme/site\t-\t2026-12-25\t\t1\ntools-cards\thttps://gitlab.com/acme/tools/cards\t-\t2026-12-23\tanki\t12\n"
    );
    // a token without a project left goes nowhere; no token shows
    let (ok, out) = all(anki, "anki=tok-lab;lost=tok-hub");
    assert!(ok && out.ends_with("\ncards\thttps://gitlab.com/acme/tools/cards\t-\t2026-12-23\tanki\t12\n") && !out.contains("github.com") && !out.contains("tok-"), "{out}");
    // a forge that refuses says so, and does not hide the others
    let api = forge_of(vec![("/api/v4/projects", r#"[{"path_with_namespace":"acme/anki","id":13}]"#.into())]);
    let out = Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/packs/code/code-repos"))
        .arg("--all")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TALIXIO_AGENT", "/opt/talixio-agent")
        .env("TALIXIO_CODE_FORGE_API", &api)
        .env("CODE_GIT_TOKEN", "github.com=tok-hub;anki=tok-lab")
        .env("CODE_PROJECTS", anki)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.starts_with("anki\t") && out.contains("\n\tgithub.com\t\t") && out.contains(" answered 404 ") && !out.contains("tok-"), "{out}");
}

/// The attacks of the review of 2026-12-25: a repository a person opened, then refused by a line the operator wrote since, in
/// another way; and a client's repositories shown as if nobody had said anything of them.
#[test]
fn a_line_that_refuses_wins_over_a_persons_choice() {
    if !has_python() {
        return;
    }
    let api = forge_of(vec![
        ("/user/repos", r#"[{"full_name":"acme/customer","id":7},{"full_name":"acme/site","id":8}]"#.into()),
        ("/repos/acme/before", "/repositories/7".into()),
        ("/repositories/7", r#"{"id":7}"#.into()),
        ("/repos/acme/site", r#"{"id":8}"#.into()),
        ("/repos/acme/customer", r#"{"id":7}"#.into()),
        ("/api/v4/projects/grp%2Fone", r#"{"id":11}"#.into()),
        ("/api/v4/projects/else%2Fthree", r#"{"id":13}"#.into()),
        ("/api/v4/projects", r#"[{"path_with_namespace":"grp/one","id":11},{"path_with_namespace":"grp/sub/two","id":12},{"path_with_namespace":"else/three","id":13}]"#.into()),
    ]);
    let chosen = "customer=https://github.com/acme/customer|companion|pr=draft|chosen|id=7";
    for since in [
        "c=https://github.com/acme/customer.git|client",
        "c=https://www.github.com:443/Acme//customer|client",
        "c=https://github.com/acme/before|client",
        "c=https://github.com/acme/elsewhere|client|id=7",
        "c=https://github.com/acme/*|client",
    ] {
        let list = format!("{since};{chosen}");
        assert_eq!(repos(&list, &api, &["customer"]), (true, "customer=https://github.com/acme/customer|client\n".into()), "{since}");
        let (ok, out) = repos(&list, &api, &["--all"]);
        assert!(ok && out.contains("customer\thttps://github.com/acme/customer\tclient\t"), "{since}: {out}");
    }
    // a line whose repository the forge does not show may be this one: nothing opens
    let (ok, out) = repos(&format!("c=https://github.com/acme/gone|europe;{chosen}"), &api, &["customer"]);
    assert!(!ok && out.contains("the line \"c\""), "{out}");
    // another repository's line changes nothing; opened by two accounts, the one that refuses counts
    assert!(repos(&format!("c=https://github.com/acme/site|client;{chosen}"), &api, &["customer"]).1.contains("|companion|"), "{chosen}");
    assert!(repos("a=https://github.com/acme/*|companion;b=https://github.com/acme/*|client", &api, &["site"]).1.ends_with("|client\n"));

    // in a sub-group of a client's account
    let (_, out) = repos("grp=https://gitlab.com/grp/*|client", &api, &["--all"]);
    assert!(out.contains("two\thttps://gitlab.com/grp/sub/two\tclient\t") && out.contains("three\thttps://gitlab.com/else/three\t-\t"), "{out}");
    // reached by the token given for a client's project; and what a person opened with that token before
    let app = "app=https://gitlab.com/grp/one|client=claude";
    let with_tokens = |tokens: &str, projects: &str, args: &[&str]| {
        let out = Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/packs/code/code-repos"))
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("TALIXIO_AGENT", "/opt/talixio-agent")
            .env("TALIXIO_CODE_FORGE_API", &api)
            .env("CODE_GIT_TOKEN", tokens)
            .env("CODE_PROJECTS", projects)
            .output()
            .unwrap();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    };
    let with = |projects: &str, args: &[&str]| with_tokens("app=tok-app;site=tok-old", projects, args);
    let out = with(app, &["--all"]);
    assert!(out.contains("three\thttps://gitlab.com/else/three\tclient=claude\t\tapp\t13"), "{out}");
    // the same token given twice, for the forge or for another project too: still the client's
    for tokens in ["app=tok-app;gitlab.com=tok-app", "other=tok-app;app=tok-app"] {
        let out = with_tokens(tokens, &format!("other=https://gitlab.com/grp/sub/two;{app}"), &["--all"]);
        assert!(out.contains("three\thttps://gitlab.com/else/three\tclient=claude\t"), "{tokens}: {out}");
    }
    let three = "three=https://gitlab.com/else/three|companion|chosen|id=13|token=app";
    assert_eq!(with(&format!("{app};{three}"), &["three"]), "three=https://gitlab.com/else/three|client=claude\n");
    // but closing a project says nothing of the others its token reaches
    let shut = "app=https://gitlab.com/grp/one|closed";
    assert_eq!(with(&format!("{shut};{three}"), &["three"]), format!("{three}\n"));
    assert!(with(shut, &["--all"]).contains("three\thttps://gitlab.com/else/three\t-\t"));
    // the token of a project that is gone is not for a repository chosen since under that name
    let out = with(&format!("{app};site=https://github.com/acme/site|companion|chosen|id=8"), &["--all"]);
    assert!(!out.contains("github.com\t") && !out.contains("customer"), "{out}");
}

/// The attack of the second review of 2026-12-25: a repository that a person opened is renamed, and another made at its old address.
#[test]
fn a_repository_put_in_the_place_of_one_a_person_opened_is_not_opened() {
    if !has_python() {
        return;
    }
    let api = forge_of(vec![
        ("/repos/acme/cards", r#"{"id":99}"#.into()),
        ("/repos/acme/before", "/repositories/7".into()),
        ("/repositories/7", r#"{"id":7}"#.into()),
    ]);
    let ask = |rest: &str| repos(&format!("cards=https://github.com/acme/{rest}"), &api, &["cards"]);
    for rest in ["cards|companion|chosen|id=7", "gone|companion|chosen|id=7"] {
        let (ok, out) = ask(rest);
        assert!(!ok && out.contains("is no longer the one that was opened"), "{rest}: {out}");
    }
    // renamed, with nothing in its place: the forge leads there; and a line of the operator's is an address, whatever is there
    assert!(ask("before|companion|chosen|id=7").0 && ask("cards|companion").0);
}

/// `--tokens`: whose each token is, each asked of its own forge only, and never a token.
#[test]
fn the_tokens_are_told_without_being_shown() {
    if !has_python() {
        return;
    }
    let api = forge_of(vec![
        ("/user", r#"{"login":"acme-hub\u001b[31m"}"#.into()),
        ("/api/v4/user", r#"{"username":"acme-lab"}"#.into()),
        ("/api/v4/personal_access_tokens/self", r#"{"name":"x","scopes":["api","write_repository"],"expires_at":"2027-03-01"}"#.into()),
    ]);
    let (ok, out) = repos("a=https://github.com/acme/a;b=https://git.example.org/acme/b;c=https://picked.example/x/c|companion|chosen|id=1", &api, &["--tokens"]);
    assert!(ok && !out.contains("tok-"), "{out}");
    assert_eq!(out, "github.com\t\tacme-hub31m\t\t\t\ngitlab.com\t\tacme-lab\t2027-03-01\tapi, write_repository\t\ngit.example.org\t\t\t\t\tno token\n");
    // a forge that only a project has a token for has none of its own
    let out = Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/packs/code/code-repos"))
        .arg("--tokens")
        .env_clear()
        .envs([("PATH", "/usr/bin:/bin"), ("TALIXIO_AGENT", "/opt/talixio-agent"), ("TALIXIO_CODE_FORGE_API", api.as_str()), ("CODE_GIT_TOKEN", "app=tok-app"), ("CODE_PROJECTS", "app=https://gitlab.com/acme/app")])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "gitlab.com\tapp\tacme-lab\t2027-03-01\tapi, write_repository\t\ngithub.com\t\t\t\t\tno token\ngitlab.com\t\t\t\t\tno token\n");
    // an answer that is not what a forge gives leaves the others told
    let odd = forge_of(vec![
        ("/user", r#"{"login":["x"]}"#.into()),
        ("/api/v4/user", r#"{"username":7}"#.into()),
        ("/api/v4/personal_access_tokens/self", r#"{"scopes":5,"expires_at":{}}"#.into()),
        ("/user/repos", "[5]".into()),
        ("/api/v4/projects", "[5]".into()),
    ]);
    let (ok, out) = repos("a=https://github.com/acme/a", &odd, &["--tokens"]);
    assert!(ok && out.contains("gitlab.com\t\t7\t\t\t\n") && out.contains("github.com\t\t"), "{out}");
    let (ok, out) = repos("a=https://github.com/acme/a", &odd, &["--all"]);
    assert!(ok && out.matches("gave something else than a list of repositories").count() == 2 && !out.contains("Traceback"), "{out}");
    let (refusing, _) = forge("{}", "401 Unauthorized");
    let (ok, out) = repos("a=https://github.com/acme/a", &refusing, &["--tokens"]);
    assert!(ok && out.matches("answered 401: this token is refused there, or has ended").count() == 2, "{out}");
}

/// A person's yes or no is for one repository: neither another of the same name, nor one made later at its address.
#[test]
fn a_persons_word_on_merges_reaches_their_repository_and_no_other() {
    if !has_python() {
        return;
    }
    let all = r#"[{"path_with_namespace":"acme/tools/site","id":5},{"path_with_namespace":"acme/my.site","id":6},{"path_with_namespace":"acme/cards","id":7}]"#;
    let (api, _) = forge(all, "200 OK");
    let rules = |list: &str, name: &str| {
        let (ok, out) = repos(list, &api, &[name]);
        assert!(ok, "{list}: {out}");
        out.trim().split_once('|').map_or(String::new(), |(_, rules)| rules.to_string())
    };
    let lab = "https://gitlab.com/acme";
    // `site` is a name of acme/tools/site, and would be one of acme/site; only the address and the number count
    for (rule, name, open) in [
        (format!("merge={lab}/tools/site#5"), "my-site", false),
        (format!("merge={lab}/my-site#6"), "my-site", false),
        (format!("merge={lab}/my.site#6"), "my-site", true),
        (format!("merge={lab}/My.Site.git#6"), "my-site", true),
        (format!("merge={lab}/cards#99"), "cards", false),   // made again at that address
        (format!("merge={lab}/cards#"), "cards", false),
        (format!("merge|merge=-{lab}/cards#7"), "cards", false),
        (format!("merge|merge=-{lab}/decks#7"), "cards", false),   // renamed since the no
        (format!("merge|merge=-{lab}/decks#8"), "cards", true),
        (format!("merge={lab}/cards#7|merge=-{lab}/cards#7"), "cards", false),
    ] {
        let kept = rules(&format!("lab={lab}/*|companion|{rule}"), name);
        assert_eq!(kept, if open { "companion|merge" } else { "companion" }, "{rule} on {name}");
    }
    // a line of its own: its number is asked for
    let one = |number: &str, rule: &str| {
        let (api, _) = forge(Box::leak(format!(r#"{{"id":{number}}}"#).into_boxed_str()), "200 OK");
        repos(&format!("cards={lab}/cards|companion|{rule}"), &api, &["cards"])
    };
    assert_eq!(one("7", &format!("merge={lab}/cards#7")).1, format!("cards={lab}/cards|companion|merge\n"));
    assert_eq!(one("8", &format!("merge={lab}/cards#7")).1, format!("cards={lab}/cards|companion\n"));
    assert_eq!(one("7", &format!("merge|merge=-{lab}/decks#7")).1, format!("cards={lab}/cards|companion\n"));
    // the forge does not say which one it is: no
    assert_eq!(repos(&format!("cards={lab}/cards|companion|merge={lab}/cards#7"), &forge("{}", "404 Not Found").0, &["cards"]).1, format!("cards={lab}/cards|companion\n"));
}
