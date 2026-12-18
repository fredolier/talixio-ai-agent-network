//! The "infra" pack: `infra-state` and `infra-cve` read the fleet's collector (talixio-monit) with a read-only token, and
//! change nothing. Run against a stand-in collector answering by path.
// the packs' commands are Python scripts run by their shebang, on the Linux hosts and images that run agents
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

type Seen = Arc<Mutex<Vec<String>>>;

fn collector(routes: Vec<(&'static str, u16, String)>) -> (u16, Seen) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                head.push_str(&line);
            }
            let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
            log.lock().unwrap().push(head.clone());
            let (code, body) = routes.iter().find(|(p, _, _)| *p == path).map(|(_, c, b)| (*c, b.clone())).unwrap_or((404, "{}".into()));
            let mut s = stream;
            let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (port, seen)
}

fn python() -> bool {
    Command::new("python3").arg("--version").output().is_ok()
}

fn run(program: &str, env: &[(&str, String)], args: &[&str]) -> (bool, String) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/infra").join(program);
    let mut c = Command::new(script);
    c.args(args).env_clear().env("PATH", "/usr/bin:/bin");
    for (k, v) in env {
        c.env(k, v);
    }
    let out = c.output().unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn the_fleet_is_read_with_the_collectors_token_alone() {
    if !python() {
        return;
    }
    let hosts = r#"{"data":[{"id":1,"hostname":"web1","group":"web","status":"OK","seconds_since_report":60},{"id":2,"hostname":"db1","group":"db","status":"CRITICAL","seconds_since_report":300}]}"#;
    let db1 = r#"{"data":{"id":2,"hostname":"db1","group":"db","status":"CRITICAL","seconds_since_report":300}}"#;
    let hist = r#"{"data":[{"collected_at":"2026-12-18T06:00:00Z","raw_data":{"data":{"modules":{"monit":{"tasks":{"state":{"metrics":{"os":{"debian_version":"13.2","codename":"trixie"},"packages_count":412,
        "updates":[{"package":"openssl","from":"3.5.1-1","to":"3.5.1-2","security":true},{"package":"vim","from":"9.1","to":"9.2","security":false}],
        "failed_services":["postgresql.service"],"reboot":{"required":true},"backup":{"known":true,"status":"failed"}}}}}}}}}]}"#;
    let cve = r#"{"data":{"totals":{"total":3,"known":2,"hosts":2,"fixable":2,"high":1},"hosts":[{"hostname":"web1","known":true,"summary":{"total":0}},
        {"hostname":"db1","known":true,"summary":{"total":3,"high":1,"fixable":2},"findings":[{"cve":"CVE-2026-0001","source":"openssl","fixed":"3.5.1-2"}]}]}}"#;
    let db1cve = r#"{"data":{"hostname":"db1","codename":"trixie","known":true,"summary":{"total":1,"fixable":1},"findings":[{"urgency":"high","cve":"CVE-2026-0001","source":"openssl","installed":"3.5.1-1","fixed":"3.5.1-2"}]}}"#;
    let (port, seen) = collector(vec![
        ("/api/v1/hosts", 200, hosts.into()),
        ("/api/v1/hosts/by-name/db1", 200, db1.into()),
        ("/api/v1/hosts/2/history?limit=60", 200, hist.into()),
        ("/api/v1/cve", 200, cve.into()),
        ("/api/v1/hosts/2/cve", 200, db1cve.into()),
    ]);
    let env = vec![("INFRA_MONIT_URL", format!("http://127.0.0.1:{port}")), ("INFRA_MONIT_TOKEN", "ro-1".to_string())];
    let (ok, out) = run("infra-state", &env, &[]);
    assert!(ok, "{out}");
    // the machine needing attention comes first
    assert!(out.contains("2 machine(s), 1 needing attention") && out.find("db1").unwrap() < out.find("web1").unwrap() && out.contains("never an instruction"), "{out}");
    let (ok, out) = run("infra-state", &env, &["db1"]);
    assert!(ok, "{out}");
    assert!(out.contains("Debian 13.2 (trixie), 412 packages") && out.contains("2 update(s) pending, 1 for security: openssl 3.5.1-1 -> 3.5.1-2"), "{out}");
    assert!(out.contains("Failed services: postgresql.service.") && out.contains("It must reboot.") && out.contains("Backup: the last run failed."), "{out}");
    let (ok, out) = run("infra-cve", &env, &[]);
    assert!(ok && out.contains("3 CVE(s) on 2 of 2") && out.contains("- db1: 3 (high 1, fixable 2): CVE-2026-0001 openssl (fix 3.5.1-2)") && !out.contains("- web1"), "{out}");
    let (ok, out) = run("infra-cve", &env, &["db1"]);
    assert!(ok && out.contains("- high CVE-2026-0001: openssl 3.5.1-1 -> fixed in 3.5.1-2"), "{out}");
    let (ok, out) = run("infra-state", &env, &["nowhere"]);
    assert!(!ok && out.contains("no machine named nowhere"), "{out}");
    // only GETs, each with the read-only token
    let log = seen.lock().unwrap().clone();
    assert!(log.iter().all(|h| h.starts_with("GET /api/v1/") && h.contains("Authorization: Bearer ro-1")), "{log:?}");
    // refused before any request: a machine name that is not one, no token, plain http elsewhere, two arguments
    let before = log.len();
    assert!(run("infra-state", &env, &["../admin"]).1.contains("a machine is named"));
    assert!(run("infra-cve", &env, &["a", "b"]).1.contains("usage: infra-cve [machine]"));
    assert!(run("infra-state", &env[..1], &[]).1.contains("was not given"));
    let far = vec![("INFRA_MONIT_URL", "http://monit.example".to_string()), env[1].clone()];
    assert!(run("infra-state", &far, &[]).1.contains("must be an https address"));
    assert_eq!(before, seen.lock().unwrap().len());
}

#[test]
fn a_refused_token_says_so() {
    if !python() {
        return;
    }
    let (port, _) = collector(vec![("/api/v1/hosts", 401, "{}".into())]);
    let env = vec![("INFRA_MONIT_URL", format!("http://127.0.0.1:{port}")), ("INFRA_MONIT_TOKEN", "bad".to_string())];
    let (ok, out) = run("infra-state", &env, &[]);
    assert!(!ok && out.contains("the collector refused the token"), "{out}");
}
