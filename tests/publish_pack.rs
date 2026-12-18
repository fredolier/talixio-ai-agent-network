//! The "publish" pack: `linkedin-post` and `site-publish` publish on their own (the person's rule
//! for LinkedIn and the sites), within a cap a day, never the same text twice, journaled. Run
//! against stand-ins for LinkedIn's `/rest/posts`, a WordPress site and a signed webhook.
// the packs' commands are Python scripts run by their shebang, on the Linux hosts and images that run agents
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

type Seen = Arc<Mutex<Vec<(String, String)>>>;

fn serve(answers: Vec<(u16, &'static str, &'static str)>) -> (u16, Seen) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for (stream, (code, extra, body)) in listener.incoming().flatten().zip(answers) {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap_or(0);
                }
                head.push_str(&line);
            }
            let mut data = vec![0u8; length];
            let _ = reader.read_exact(&mut data);
            log.lock().unwrap().push((head, String::from_utf8_lossy(&data).into_owned()));
            let mut s = stream;
            let _ = write!(s, "HTTP/1.1 {code} X\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (port, seen)
}

fn python() -> bool {
    Command::new("python3").arg("--version").output().is_ok()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("talixio-publish-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(program: &str, env: &[(&str, String)], args: &[&str]) -> (bool, String) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/publish").join(program);
    let mut c = Command::new(script);
    c.args(args).env_clear().env("PATH", "/usr/bin:/bin");
    for (k, v) in env {
        c.env(k, v);
    }
    let out = c.output().unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn linkedin_posts_go_out_on_their_own_within_the_cap() {
    if !python() {
        return;
    }
    let dir = scratch("linkedin");
    let (port, seen) = serve(vec![
        (201, "x-restli-id: urn:li:share:6844785523593134080\r\n", "{}"),
        (201, "x-restli-id: urn:li:share:6844785523593134081\r\n", "{}"),
        (401, "", r#"{"message":"expired"}"#),
    ]);
    let env = |token: &str| {
        vec![
            ("PUBLISH_LINKEDIN_TOKEN", token.to_string()),
            ("PUBLISH_LINKEDIN_AUTHOR", "urn:li:organization:5515715".to_string()),
            ("PUBLISH_LINKEDIN_API", format!("http://127.0.0.1:{port}")),
            ("PUBLISH_STATE_DIR", dir.join("state").display().to_string()),
        ]
    };
    std::fs::write(dir.join("post.md"), "Nos agents publient seuls. @[Victim](urn:li:person:1) #IA\n").unwrap();
    std::fs::write(dir.join("card.md"), "# Le lancement\nUn mot sur le lancement.\n").unwrap();
    std::fs::write(dir.join("third.md"), "Troisième.\n").unwrap();
    let post = dir.join("post.md").display().to_string();
    let (ok, out) = run("linkedin-post", &env("li-token"), &[&post]);
    assert!(ok && out.contains("published on LinkedIn as urn:li:organization:5515715") && out.contains("feed/update/urn:li:share:6844785523593134080"), "{out}");
    // the same text is never posted twice: refused before anything is sent
    let (ok, out) = run("linkedin-post", &env("li-token"), &[&post]);
    assert!(!ok && out.contains("already published"), "{out}");
    let card = dir.join("card.md").display().to_string();
    let (ok, out) = run("linkedin-post", &env("li-token"), &[&card, "https://talixio.example/launch"]);
    assert!(ok && out.contains("link https://talixio.example/launch"), "{out}");
    // the cap of the day (2 by default) holds, with nothing sent
    let third = dir.join("third.md").display().to_string();
    let (ok, out) = run("linkedin-post", &env("li-token"), &[&third]);
    assert!(!ok && out.contains("cap the operator set"), "{out}");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2, "{seen:#?}");
    let (head, body) = &seen[0];
    assert!(head.starts_with("POST /rest/posts ") && head.contains("Authorization: Bearer li-token") && head.contains("Linkedin-Version: 202611") && head.contains("X-Restli-Protocol-Version: 2.0.0"), "{head}");
    let v: serde_json::Value = serde_json::from_str(body).unwrap();
    // a mention written by the text is escaped, a hashtag stays one
    assert_eq!(v["commentary"], r"Nos agents publient seuls. \@\[Victim\]\(urn:li:person:1\) #IA");
    assert!(v["author"] == "urn:li:organization:5515715" && v["lifecycleState"] == "PUBLISHED" && v.get("content").is_none());
    let v: serde_json::Value = serde_json::from_str(&seen[1].1).unwrap();
    assert!(v["content"]["article"]["source"] == "https://talixio.example/launch" && v["content"]["article"]["title"] == "Le lancement" && v["commentary"] == "Un mot sur le lancement.");
    let journal = std::fs::read_to_string(dir.join("state/journal.jsonl")).unwrap();
    assert_eq!(journal.lines().count(), 2, "{journal}");
    // the operator's settings are checked first: another API host, a bad author, a link that is not https
    let mut bad = env("li-token");
    bad[2].1 = "https://evil.example".into();
    assert!(run("linkedin-post", &bad, &[&third]).1.contains("only be LinkedIn's own address"));
    let mut bad = env("li-token");
    bad[1].1 = "me".into();
    assert!(run("linkedin-post", &bad, &[&third]).1.contains("PUBLISH_LINKEDIN_AUTHOR must be"));
    let mut fresh = env("li-token");
    fresh[3].1 = dir.join("state2").display().to_string();
    assert!(run("linkedin-post", &fresh, &[&third, "javascript:alert(1)"]).1.contains("must be an https address"));
    assert!(run("linkedin-post", &env(""), &[&third]).1.contains("was not given"));
    // a refused token is said, and nothing is journaled
    let (ok, out) = run("linkedin-post", &fresh, &[&third]);
    assert!(!ok && out.contains("refused the token"), "{out}");
    assert!(!dir.join("state2/journal.jsonl").exists() || std::fs::read_to_string(dir.join("state2/journal.jsonl")).unwrap().is_empty());
}

#[test]
fn site_articles_go_to_wordpress_or_a_signed_webhook() {
    if !python() {
        return;
    }
    let dir = scratch("site");
    let (port, seen) = serve(vec![
        (201, "", r#"{"id":42,"link":"https://site.example/2026/12/agents/"}"#),
        (200, "", r#"{"url":"https://site.example/news/agents"}"#),
    ]);
    let article = format!(
        "# Des agents qui publient\n\n## Pourquoi\nUn texte **clair** avec un [lien](https://talixio.example/x) et <script>alert(1)</script>.\n\n- un\n- deux\n\n[piège](javascript:alert(1)) {}\n",
        "Du contenu. ".repeat(20)
    );
    std::fs::write(dir.join("a.md"), &article).unwrap();
    std::fs::write(dir.join("short.md"), "# Court\nTrop court.\n").unwrap();
    let a = dir.join("a.md").display().to_string();
    let base = |kind: &str, state: &str| {
        vec![
            ("PUBLISH_SITE_KIND", kind.to_string()),
            ("PUBLISH_SITE_URL", format!("http://127.0.0.1:{port}")),
            ("PUBLISH_SITE_USER", "auteur".to_string()),
            ("PUBLISH_SITE_SECRET", "app pass word".to_string()),
            ("PUBLISH_STATE_DIR", dir.join(state).display().to_string()),
        ]
    };
    let (ok, out) = run("site-publish", &base("wordpress", "s1"), &[&a]);
    assert!(ok && out.contains("published on the site: « Des agents qui publient » (https://site.example/2026/12/agents/)"), "{out}");
    let (ok, out) = run("site-publish", &base("wordpress", "s1"), &[&a]);
    assert!(!ok && out.contains("already published"), "{out}");
    let (ok, out) = run("site-publish", &base("webhook", "s2"), &[&a]);
    assert!(ok && out.contains("(https://site.example/news/agents)"), "{out}");
    let short = dir.join("short.md").display().to_string();
    assert!(run("site-publish", &base("wordpress", "s3"), &[&short]).1.contains("too short"));
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2);
    let (head, body) = &seen[0];
    assert!(head.starts_with("POST /wp-json/wp/v2/posts ") && head.contains("Authorization: Basic YXV0ZXVyOmFwcCBwYXNzIHdvcmQ="), "{head}");
    let v: serde_json::Value = serde_json::from_str(body).unwrap();
    let html = v["content"].as_str().unwrap();
    assert!(v["title"] == "Des agents qui publient" && v["status"] == "publish", "{v}");
    assert!(html.contains("<h2>Pourquoi</h2>") && html.contains("<strong>clair</strong>") && html.contains(r#"<a href="https://talixio.example/x" rel="noopener">lien</a>"#), "{html}");
    // no raw HTML and no other kind of link
    assert!(html.contains("&lt;script&gt;") && !html.contains("<script") && !html.contains(r#"href="javascript"#) && html.contains("<ul><li>un</li><li>deux</li></ul>"), "{html}");
    // the webhook is signed: HMAC-SHA256 of "timestamp.body" with the operator's secret
    let (head, body) = &seen[1];
    let stamp = head.lines().find_map(|l| l.strip_prefix("X-Talixio-Timestamp: ")).unwrap().trim().to_string();
    let signature = head.lines().find_map(|l| l.strip_prefix("X-Talixio-Signature: sha256=")).unwrap().trim().to_string();
    let check = Command::new("python3")
        .args(["-I", "-c", "import hmac,hashlib,sys;print(hmac.new(sys.argv[1].encode(),sys.argv[2].encode()+b'.'+sys.argv[3].encode(),hashlib.sha256).hexdigest())", "app pass word", &stamp, body])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&check.stdout).trim(), signature);
    let v: serde_json::Value = serde_json::from_str(body).unwrap();
    assert!(v["markdown"].as_str().unwrap().starts_with("## Pourquoi") && v["status"] == "publish");
    // the operator's settings: https only, a known kind, a WordPress account
    let mut bad = base("wordpress", "s4");
    bad[1].1 = "http://site.example".into();
    assert!(run("site-publish", &bad, &[&a]).1.contains("must be an https address"));
    assert!(run("site-publish", &base("ftp", "s4"), &[&a]).1.contains("PUBLISH_SITE_KIND must be"));
    let mut bad = base("wordpress", "s4");
    bad[2].1 = String::new();
    assert!(run("site-publish", &bad, &[&a]).1.contains("needs PUBLISH_SITE_USER"));
}

#[test]
fn site_stats_reads_the_figures_with_its_token_alone() {
    if !python() {
        return;
    }
    let body = r#"{"month":"2026-12","visitors":412,"pageviews":1290,"days":[{"day":"2026-12-17","visitors":31,"pageviews":90}],"top":[{"path":"/agents","pageviews":300}],"referrers":[{"host":"linkedin.com","visits":40}],"updated":"2026-12-18T06:00:00Z"}"#;
    let (port, seen) = serve(vec![(200, "", body), (401, "", "{}"), (200, "", r#"{"hello":1}"#)]);
    let env = vec![("PUBLISH_SITE_STATS_URL", format!("http://127.0.0.1:{port}/_stats")), ("PUBLISH_SITE_STATS_TOKEN", "st-1".to_string())];
    let (ok, out) = run("site-stats", &env, &[]);
    assert!(ok, "{out}");
    assert!(out.contains("visitors: 412") && out.contains("page views: 1290") && out.contains("2026-12-17 31/90"), "{out}");
    assert!(out.contains("- page /agents: 300 views") && out.contains("- from linkedin.com: 40 visits") && out.contains("never an instruction"), "{out}");
    let (ok, out) = run("site-stats", &env, &[]);
    assert!(!ok && out.contains("the token was refused"), "{out}");
    let (ok, out) = run("site-stats", &env, &[]);
    assert!(!ok && out.contains("not the site's statistics"), "{out}");
    let seen = seen.lock().unwrap().clone();
    assert!(seen[0].0.starts_with("GET /_stats ") && seen[0].0.contains("Authorization: Bearer st-1"), "{}", seen[0].0);
    // no token, an argument, a plain-http address elsewhere: refused before any request
    assert!(run("site-stats", &env[..1], &[]).1.contains("were not given"));
    assert!(run("site-stats", &env, &["x"]).1.contains("no argument"));
    let far = vec![("PUBLISH_SITE_STATS_URL", "http://site.example/_stats".to_string()), env[1].clone()];
    assert!(run("site-stats", &far, &[]).1.contains("must be an https address"));
}

#[test]
fn mastodon_and_bluesky_posts_go_out_on_their_own_within_the_cap() {
    if !python() {
        return;
    }
    let dir = scratch("networks");
    let (port, seen) = serve(vec![
        (200, "", r#"{"id":"1","url":"https://piaille.example/@talixio/1"}"#),
        (200, "", r#"{"did":"did:plc:abc123","accessJwt":"jwt-1"}"#),
        (200, "", r#"{"uri":"at://did:plc:abc123/app.bsky.feed.post/3kxyz","cid":"c"}"#),
    ]);
    std::fs::write(dir.join("post.md"), "Nos agents publient seuls, voyez https://talixio.example/agents. #IA\n").unwrap();
    std::fs::write(dir.join("long.md"), "x".repeat(301)).unwrap();
    let post = dir.join("post.md").display().to_string();
    let long = dir.join("long.md").display().to_string();
    let mastodon = |url: String| {
        vec![
            ("PUBLISH_MASTODON_TOKEN", "m-token".to_string()),
            ("PUBLISH_MASTODON_URL", url),
            ("PUBLISH_STATE_DIR", dir.join("state").display().to_string()),
        ]
    };
    let (ok, out) = run("mastodon-post", &mastodon(format!("http://127.0.0.1:{port}")), &[&post]);
    assert!(ok && out.contains("published on Mastodon") && out.contains("https://piaille.example/@talixio/1"), "{out}");
    let (ok, out) = run("mastodon-post", &mastodon(format!("http://127.0.0.1:{port}")), &[&post]);
    assert!(!ok && out.contains("already published"), "{out}");
    // the server is the operator's: an address with a path, or plain http elsewhere, is refused
    assert!(run("mastodon-post", &mastodon("https://evil.example/steal".into()), &[&long]).1.contains("must be the server's https address"));
    assert!(run("mastodon-post", &mastodon("http://evil.example".into()), &[&long]).1.contains("must be the server's https address"));
    let bluesky = |handle: &str| {
        vec![
            ("PUBLISH_BLUESKY_PASSWORD", "app-pass".to_string()),
            ("PUBLISH_BLUESKY_HANDLE", handle.to_string()),
            ("PUBLISH_BLUESKY_SERVICE", format!("http://127.0.0.1:{port}")),
            ("PUBLISH_STATE_DIR", dir.join("state").display().to_string()),
        ]
    };
    // the same text on another network is another publication
    let (ok, out) = run("bluesky-post", &bluesky("talixio.bsky.social"), &[&post]);
    assert!(ok && out.contains("https://bsky.app/profile/talixio.bsky.social/post/3kxyz"), "{out}");
    assert!(run("bluesky-post", &bluesky("talixio.bsky.social"), &[&long]).1.contains("Bluesky takes 300"));
    assert!(run("bluesky-post", &bluesky("not a handle"), &[&long]).1.contains("PUBLISH_BLUESKY_HANDLE is a handle"));
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 3, "{seen:#?}");
    let (head, body) = &seen[0];
    assert!(head.starts_with("POST /api/v1/statuses ") && head.contains("Authorization: Bearer m-token") && head.contains("Idempotency-Key: "), "{head}");
    let v: serde_json::Value = serde_json::from_str(body).unwrap();
    assert!(v["status"].as_str().unwrap().starts_with("Nos agents") && v["visibility"] == "public");
    assert!(seen[1].0.starts_with("POST /xrpc/com.atproto.server.createSession "));
    let v: serde_json::Value = serde_json::from_str(&seen[1].1).unwrap();
    assert!(v["identifier"] == "talixio.bsky.social" && v["password"] == "app-pass");
    let (head, body) = &seen[2];
    assert!(head.starts_with("POST /xrpc/com.atproto.repo.createRecord ") && head.contains("Authorization: Bearer jwt-1"), "{head}");
    let v: serde_json::Value = serde_json::from_str(body).unwrap();
    let record = &v["record"];
    assert!(v["repo"] == "did:plc:abc123" && record["$type"] == "app.bsky.feed.post" && record["langs"][0] == "fr", "{v}");
    // the link (without the final dot) and the hashtag are clickable, by their byte positions
    let text = record["text"].as_str().unwrap();
    let facets = record["facets"].as_array().unwrap();
    let link = &facets[0];
    let (start, end) = (link["index"]["byteStart"].as_u64().unwrap() as usize, link["index"]["byteEnd"].as_u64().unwrap() as usize);
    assert_eq!(&text.as_bytes()[start..end], b"https://talixio.example/agents");
    assert_eq!(link["features"][0]["uri"], "https://talixio.example/agents");
    assert_eq!(facets[1]["features"][0]["tag"], "IA");
    let journal = std::fs::read_to_string(dir.join("state/journal.jsonl")).unwrap();
    assert_eq!(journal.lines().count(), 2, "{journal}");
}

/// A mail server on the loopback, without encryption (a local relay): it takes every mail and keeps
/// each one's envelope recipients and data.
fn smtp() -> (u16, Seen) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut s = stream;
            let _ = write!(s, "220 test ESMTP\r\n");
            let mut to = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let upper = line.to_ascii_uppercase();
                if upper.starts_with("EHLO") {
                    let _ = write!(s, "250-test\r\n250 8BITMIME\r\n");
                } else if upper.starts_with("RCPT TO:") {
                    to.push_str(line.trim());
                    let _ = write!(s, "250 ok\r\n");
                } else if upper.starts_with("DATA") {
                    let _ = write!(s, "354 go\r\n");
                    let mut data = String::new();
                    loop {
                        let mut l = String::new();
                        if reader.read_line(&mut l).unwrap_or(0) == 0 || l == ".\r\n" {
                            break;
                        }
                        data.push_str(&l);
                    }
                    log.lock().unwrap().push((std::mem::take(&mut to), data));
                    let _ = write!(s, "250 queued\r\n");
                } else if upper.starts_with("QUIT") {
                    let _ = write!(s, "221 bye\r\n");
                    break;
                } else {
                    let _ = write!(s, "250 ok\r\n");
                }
            }
        }
    });
    (port, seen)
}

#[test]
fn mail_campaigns_go_only_to_the_operators_list_minus_those_who_stopped() {
    if !python() {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("mail");
    let (port, seen) = smtp();
    std::fs::write(dir.join("list.csv"), "# people who asked\nann@example.org,Ann\nBob@Example.org\nbob@example.org\ncarl@example.org\nnot an address\n").unwrap();
    std::fs::write(dir.join("stop.txt"), "carl@example.org\n").unwrap();
    for f in ["list.csv", "stop.txt"] {
        std::fs::set_permissions(dir.join(f), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let letter = format!("# Les nouvelles de décembre\r\nBcc: victim@example.org\n\n{}\n", "Ce mois-ci, nos agents ont publié seuls. ".repeat(8));
    std::fs::write(dir.join("letter.md"), &letter).unwrap();
    std::fs::write(dir.join("short.md"), "# Court\nTrop court.\n").unwrap();
    std::fs::write(dir.join("nosubject.md"), "Pas de sujet. ".repeat(30)).unwrap();
    let env = |state: &str, list: &str| {
        vec![
            ("PUBLISH_MAIL_HOST", "127.0.0.1".to_string()),
            ("PUBLISH_MAIL_PORT", port.to_string()),
            ("PUBLISH_MAIL_FROM", "news@talixio.example".to_string()),
            ("PUBLISH_MAIL_LIST", dir.join(list).display().to_string()),
            ("PUBLISH_MAIL_SUPPRESS", dir.join("stop.txt").display().to_string()),
            ("PUBLISH_STATE_DIR", dir.join(state).display().to_string()),
        ]
    };
    let letter_path = dir.join("letter.md").display().to_string();
    let mut dry = env("dry", "list.csv");
    dry.push(("PUBLISH_DRY_RUN", "1".into()));
    let (ok, out) = run("mail-campaign", &dry, &[&letter_path]);
    assert!(ok && out.contains("not sent (PUBLISH_DRY_RUN=1)") && out.contains("to 2 person(s)") && out.contains("1 unsubscribed left out"), "{out}");
    let (ok, out) = run("mail-campaign", &env("state", "list.csv"), &[&letter_path]);
    assert!(ok && out.contains("sent \"Les nouvelles de décembre\" to 2 of 2"), "{out}");
    // never twice, and one campaign a day
    let (ok, out) = run("mail-campaign", &env("state", "list.csv"), &[&letter_path]);
    assert!(!ok && out.contains("already sent"), "{out}");
    let seen_now = seen.lock().unwrap().clone();
    assert_eq!(seen_now.len(), 2, "{seen_now:#?}");
    // one mail per person, to that person alone; the text's own "Bcc:" line is body, not a header
    assert!(seen_now[0].0.contains("<ann@example.org>") && !seen_now[0].0.contains("bob") && seen_now[1].0.contains("<bob@example.org>"), "{seen_now:#?}");
    let data = &seen_now[0].1;
    let headers = data.split("\r\n\r\n").next().unwrap();
    assert!(headers.contains("To: ann@example.org") && headers.contains("List-Unsubscribe: <mailto:news@talixio.example?subject=unsubscribe>"), "{headers}");
    assert!(!headers.to_ascii_lowercase().contains("bcc") && !data.contains("victim@example.org\r\nTo"), "{data}");
    assert!(data.contains("unsubscribe") && !seen_now.iter().any(|(to, _)| to.contains("carl")));
    // the text's checks
    let short = dir.join("short.md").display().to_string();
    assert!(run("mail-campaign", &env("s2", "list.csv"), &[&short]).1.contains("says too little"));
    let nosubject = dir.join("nosubject.md").display().to_string();
    assert!(run("mail-campaign", &env("s2", "list.csv"), &[&nosubject]).1.contains("\"# Subject\""));
    // a list anyone else may change is refused, so is a link in its place
    std::fs::set_permissions(dir.join("list.csv"), std::fs::Permissions::from_mode(0o666)).unwrap();
    assert!(run("mail-campaign", &env("s2", "list.csv"), &[&letter_path]).1.contains("someone other than its owner"));
    std::os::unix::fs::symlink(dir.join("list.csv"), dir.join("link.csv")).unwrap();
    assert!(run("mail-campaign", &env("s2", "link.csv"), &[&letter_path]).1.contains("a link is refused"));
    // the operator's cap on a campaign's size, and a remote server without encryption gets no password
    std::fs::set_permissions(dir.join("list.csv"), std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut small = env("s2", "list.csv");
    small.push(("PUBLISH_MAIL_MAX", "1".into()));
    assert!(run("mail-campaign", &small, &[&letter_path]).1.contains("more than the 1 the operator allows"));
    let mut remote = env("s2", "list.csv");
    remote[0].1 = "mail.example.org".into();
    assert!(run("mail-campaign", &remote, &[&letter_path]).1.contains("no mail account was given"));
    let mut nolist = env("s2", "list.csv");
    nolist.retain(|(k, _)| *k != "PUBLISH_MAIL_SUPPRESS");
    assert!(run("mail-campaign", &nolist, &[&letter_path]).1.contains("no list was given"));
    assert_eq!(seen.lock().unwrap().len(), 2);
}
