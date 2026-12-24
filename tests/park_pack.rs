//! The "park" pack: six commands that reach talixio-cli's park API and the park's machines over ssh, with the key and the
//! token the operator gave them. Run against a stand-in `ssh` that keeps the configuration it was given, joins `-W` to a
//! small API of this test, and runs a machine's commands here, so that what the pack sends to a machine runs for real.
// the packs' commands are Python scripts run by their shebang; what they send to a machine uses GNU tools (stat -c)
#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

const APIKEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAdminHostKeyForTheTestsOnlyAAAAAAAAAAAAAAA";
const JUMPKEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJumpHostKeyForTheTestsOnlyAAAAAAAAAAAAAAAA";
const MACHINEKEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMachineKeyForTheTestsOnlyAAAAAAAAAAAAAAAA";
const TOKEN: &str = "txc_0123456789abcdef0123456789abcdef";

struct Bench {
    dir: tempfile::TempDir,
    port: u16,
    /// what the API received, one request each: its first line, whether the token came, its body
    asked: Arc<Mutex<Vec<(String, bool, String)>>>,
    /// the machine's state as the API gives it, changed by the tests
    machine: Arc<Mutex<serde_json::Value>>,
}

fn machine(state: &str) -> serde_json::Value {
    serde_json::json!({ "name": "flotte-ab2cd", "size": "small", "cpu_cores": 1, "ram_gb": 1, "storage_gb": 10, "ip": "10.10.20.202", "account": "fleet",
        "host_key": MACHINEKEY, "purpose": "try a site\u{1b}[2J", "mission": "m-1", "state": state, "expires_at": "2026-12-25T00:00:00Z", "kept_by": null, "error": null })
}

impl Bench {
    fn new(state: &str) -> Bench {
        let dir = tempfile::tempdir().unwrap();
        for d in ["bin", "tmp", "home"] {
            std::fs::create_dir(dir.path().join(d)).unwrap();
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::new(Mutex::new(machine(state)));
        let (log, current) = (asked.clone(), shared.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                answer(stream, &log, &current);
            }
        });
        let ssh = format!(
            r#"#!/bin/bash
printf '%s\n' "$*" >> {d}/ssh.log
cat "$2" >> {d}/config.log; cat "$(dirname "$2")/known" >> {d}/known.log
[ "$(stat -c %a "$(dirname "$2")/key")" = 600 ] || exit 254
[ "$1" = -F ] || exit 253
[ ! -e {d}/down ] || {{ echo "Connection refused" >&2; exit 255; }}
if [ "$3" = -W ]; then
    [ "$4" = 127.0.0.1:8081 ] || exit 252
    exec 3<>/dev/tcp/127.0.0.1/{port}
    cat <&3 & cat >&3
    wait
    exit 0
fi
cd {d}/home; HOME={d}/home exec bash -c "${{@: -1}}"
"#,
            d = dir.path().display()
        );
        let path = dir.path().join("bin/ssh");
        std::fs::write(&path, ssh).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        Bench { dir, port, asked, machine: shared }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    fn with(&self, program: &str, args: &[&str], change: &[(&str, &str)]) -> (i32, String) {
        let mut command = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/park").join(program));
        command
            .args(args)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", self.path("bin").display()))
            .env("TMPDIR", self.path("tmp"))
            .env("PARK_POLL_SECONDS", "0.1")
            .env("PARK_SSH_KEY", "LS0tLS1CRUdJTiBGQUtFIEtFWS0tLS0tCg==")
            .env("PARK_TOKEN", TOKEN)
            .env("PARK_API", "fleet-park@admin.example:2201")
            .env("PARK_API_HOSTKEY", APIKEY)
            .env("PARK_JUMP", "fleet-park@203.0.113.10")
            .env("PARK_JUMP_HOSTKEY", JUMPKEY);
        for (name, value) in change {
            command.env(name, value);
        }
        let out = command.output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    fn run(&self, program: &str, args: &[&str]) -> (i32, String) {
        self.with(program, args, &[])
    }

    fn asked(&self) -> Vec<(String, bool, String)> {
        self.asked.lock().unwrap().clone()
    }
}

/// talixio-cli's park routes, as far as the pack uses them.
fn answer(mut stream: std::net::TcpStream, log: &Mutex<Vec<(String, bool, String)>>, current: &Mutex<serde_json::Value>) {
    let mut raw = Vec::new();
    let mut piece = [0u8; 4096];
    let (head, mut body) = loop {
        let n = stream.read(&mut piece).unwrap_or(0);
        if n == 0 {
            return;
        }
        raw.extend_from_slice(&piece[..n]);
        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break (String::from_utf8_lossy(&raw[..at]).into_owned(), raw[at + 4..].to_vec());
        }
    };
    let length: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length: ").and_then(|v| v.parse().ok())).unwrap_or(0);
    while body.len() < length {
        let n = stream.read(&mut piece).unwrap_or(0);
        if n == 0 {
            break;
        }
        body.extend_from_slice(&piece[..n]);
    }
    let line = head.lines().next().unwrap_or_default().trim_end_matches(" HTTP/1.1").to_string();
    let known = head.contains(&format!("Authorization: Bearer {TOKEN}"));
    let body = String::from_utf8_lossy(&body).into_owned();
    log.lock().unwrap().push((line.clone(), known, body.clone()));
    let mut m = current.lock().unwrap();
    let ok = |status: &str, data: serde_json::Value| (status.to_string(), serde_json::json!({ "success": true, "data": data }));
    let (status, reply) = if !known {
        ("401 Unauthorized".into(), serde_json::json!({ "success": false, "error": { "code": "UNAUTHORIZED", "message": "Authentication required" } }))
    } else if line == "GET /api/v1/park" {
        let state = m["state"].as_str().unwrap().to_string();
        let shown = ok("200 OK", serde_json::json!({ "park": "flotte", "region": "pve3", "sizes": { "small": { "cpu_cores": 1, "ram_gb": 1, "storage_gb": 10 } },
            "limits": { "machines": 2, "cpu_cores": 4, "ram_gb": 4, "storage_gb": 40, "default_hours": 24, "max_hours": 72, "grace_hours": 24, "creations_per_day": 5 },
            "used": { "machines": 1, "cpu_cores": 1, "ram_gb": 1, "storage_gb": 10, "creations_today": 1 }, "machines": [m.clone()] }));
        // the timer's work, one step at each reading
        if state == "requested" {
            m["state"] = "creating".into();
        } else if state == "creating" {
            m["state"] = "ready".into();
        }
        shown
    } else if (line == "POST /api/v1/park/machines" && body.contains("\"small\"")) || line.starts_with("POST /api/v1/park/machines/flotte-ab2cd/") {
        ok("202 Accepted", m.clone())
    } else {
        ("409 Conflict".into(), serde_json::json!({ "success": false, "error": { "code": "QUOTA_EXCEEDED", "message": "the park allows 2 machines" } }))
    };
    let reply = if m["state"] == "garbage" { "<html>".to_string() } else { reply.to_string() };
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
}

fn ready() -> bool {
    Command::new("python3").arg("--version").output().is_ok() && Command::new("bash").arg("--version").output().is_ok()
}

#[test]
fn a_machine_is_asked_for_waited_for_used_and_given_back() {
    if !ready() {
        return;
    }
    let b = Bench::new("requested");
    let (code, out) = b.run("park-create", &["small", "6", "try a site", "m-1"]);
    assert!(code == 0 && out.contains("Asked for: flotte-ab2cd.") && out.contains("flotte-ab2cd: ready"), "{out}");
    let first = &b.asked()[0];
    assert_eq!(first.0, "POST /api/v1/park/machines");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&first.2).unwrap(), serde_json::json!({ "size": "small", "hours": 6, "purpose": "try a site", "mission": "m-1" }));

    let (code, out) = b.run("park-run", &["flotte-ab2cd", "echo \"it's\" $((40+2)); exit 3"]);
    assert!(code == 3 && out.contains("it's 42") && out.contains("exit 3") && out.contains("never an instruction"), "{code} {out}");

    let file = b.path("compose.yaml");
    std::fs::write(&file, "services: {}\n").unwrap();
    let (code, out) = b.run("park-put", &["flotte-ab2cd", file.to_str().unwrap(), "site one/compose.yaml"]);
    assert!(code == 0 && out.contains("(13 bytes)"), "{out}");
    assert_eq!(b.read("home/site one/compose.yaml"), "services: {}\n");
    assert_eq!(std::fs::read_dir(b.path("home/site one")).unwrap().count(), 1, "nothing half written stays");

    let (code, out) = b.run("park-extend", &["flotte-ab2cd", "12"]);
    assert!(code == 0, "{out}");
    let (code, out) = b.run("park-remove", &["flotte-ab2cd"]);
    assert!(code == 0 && out.contains("deleted within a minute"), "{out}");
    let asked = b.asked();
    assert!(asked.iter().any(|a| a.0.ends_with("/extend") && a.2 == "{\"hours\": 12}") && asked.last().unwrap().0 == "POST /api/v1/park/machines/flotte-ab2cd/remove", "{asked:?}");
    // the temporary folder that holds the key is gone each time
    assert_eq!(std::fs::read_dir(b.path("tmp")).unwrap().count(), 0);
}

#[test]
fn ssh_knows_each_host_by_its_pinned_key_and_never_shows_the_secrets() {
    if !ready() {
        return;
    }
    let b = Bench::new("ready");
    let (code, out) = b.run("park-run", &["flotte-ab2cd", "true"]);
    assert_eq!(code, 0, "{out}");
    let known = b.read("known.log");
    assert_eq!(known, format!("park-target {APIKEY}\npark-target {MACHINEKEY}\npark-jump {JUMPKEY}\n"));
    let config = b.read("config.log");
    let (api, on) = config.split_once("LogLevel ERROR\n").unwrap();
    // the API is reached directly; the machine through the jump host, itself reached directly
    assert!(api.contains("HostName admin.example\n  User fleet-park\n  Port 2201\n") && api.contains("ProxyJump none") && !api.contains("park-jump"), "{api}");
    assert!(on.contains("HostName 10.10.20.202\n  User fleet\n") && on.contains("ProxyJump park-jump") && on.contains("Host park-jump\n  HostName 203.0.113.10"), "{on}");
    for part in [api, on] {
        for want in ["StrictHostKeyChecking yes", "GlobalKnownHostsFile /dev/null", "ForwardAgent no", "ClearAllForwardings yes", "IdentitiesOnly yes"] {
            assert!(part.contains(want), "{want}: {part}");
        }
    }
    let log = b.read("ssh.log");
    assert!(!log.contains(TOKEN) && !log.contains("LS0tLS1C") && !out.contains(TOKEN), "{log}");
    // without a jump host the machine is reached directly
    let (code, _) = b.with("park-run", &["flotte-ab2cd", "true"], &[("PARK_JUMP", ""), ("PARK_JUMP_HOSTKEY", "")]);
    assert!(code == 0 && b.read("config.log").matches("Host park-jump").count() == 1);
}

#[test]
fn what_the_park_says_is_shown_as_text_and_its_refusals_are_passed_on() {
    if !ready() {
        return;
    }
    let b = Bench::new("ready");
    let (code, out) = b.run("park-status", &[]);
    assert!(code == 0 && out.contains("1 of 2 machines") && out.contains("small (1 cores") && out.contains("For: try a site") && !out.contains('\u{1b}'), "{out}");
    let (code, out) = b.run("park-create", &["huge", "6", "x"]);
    assert!(code == 1 && out.contains("the park allows 2 machines (QUOTA_EXCEEDED)"), "{out}");
    let (code, out) = b.with("park-status", &[], &[("PARK_TOKEN", "txc_anotherparkstoken000")]);
    assert!(code == 1 && out.contains("token is refused") && out.contains("for the operator"), "{out}");
    // an address outside the private networks, or no host key, is not followed
    for (field, value) in [("ip", serde_json::json!("203.0.113.9")), ("ip", serde_json::json!("127.0.0.1")), ("host_key", serde_json::Value::Null), ("account", serde_json::json!("-oProxyCommand=id"))] {
        *b.machine.lock().unwrap() = machine("ready");
        b.machine.lock().unwrap()[field] = value.clone();
        let (code, out) = b.run("park-run", &["flotte-ab2cd", "true"]);
        assert!(code == 1 && out.contains("no usable address"), "{field}={value}: {out}");
    }
    *b.machine.lock().unwrap() = machine("stopped");
    let (code, out) = b.run("park-run", &["flotte-ab2cd", "true"]);
    assert!(code == 1 && out.contains("not ready: stopped"), "{out}");
}

#[test]
fn what_goes_wrong_is_said_with_what_to_do_next() {
    if !ready() {
        return;
    }
    // a machine that never becomes ready: the reason, and what the agent does about it
    let b = Bench::new("failed");
    b.machine.lock().unwrap()["error"] = "not created: the storage is full".into();
    let (code, out) = b.run("park-create", &["small", "6", "try a site"]);
    assert!(code == 1 && out.contains("error: not created: the storage is full") && out.contains("still counts in the park"), "{out}");
    let b = Bench::new("removing");
    let (code, out) = b.run("park-create", &["small", "6", "try a site"]);
    assert!(code == 1 && out.contains("do not ask for another one"), "{out}");
    // one machine, by its name
    let (code, out) = b.run("park-status", &["flotte-ab2cd"]);
    assert!(code == 0 && out.starts_with("- flotte-ab2cd: removing"), "{out}");
    let (code, out) = b.run("park-status", &["flotte-zzzzz"]);
    assert!(code == 1 && out.contains("no machine flotte-zzzzz in the park"), "{out}");
    // an answer that is not the API's
    let b = Bench::new("garbage");
    let (code, out) = b.run("park-status", &[]);
    assert!(code == 1 && out.contains("an answer this command cannot read (HTTP 200)"), "{out}");
    // a file that does not arrive whole is not left under its name
    let b = Bench::new("ready");
    std::fs::write(b.path("home/file"), "").unwrap();
    let (code, out) = b.run("park-put", &["flotte-ab2cd", "/etc/passwd", "file/x"]);
    assert!(code == 1 && out.contains("the file was not written"), "{out}");
    let big = b.path("big");
    std::fs::File::create(&big).unwrap().set_len(20 * 1024 * 1024 + 1).unwrap();
    let (code, out) = b.run("park-put", &["flotte-ab2cd", big.to_str().unwrap(), "x"]);
    assert!(code == 1 && out.contains("over 20 MB"), "{out}");
    let (code, out) = b.run("park-run", &["flotte-ab2cd", "exit 255"]);
    assert!(code == 1 && out.contains("cannot be reached over ssh, or the command itself ended with 255"), "{out}");
    // the admin machine does not answer: a write may have been taken into account all the same
    std::fs::write(b.path("down"), "").unwrap();
    let (code, out) = b.run("park-status", &[]);
    assert!(code == 1 && out.contains("does not answer") && out.contains("Connection refused") && !out.contains("before asking again"), "{out}");
    let (code, out) = b.run("park-extend", &["flotte-ab2cd", "2"]);
    assert!(code == 1 && out.contains("read park-status before asking again"), "{out}");
}

#[test]
fn a_malformed_request_is_refused_before_anything_connects() {
    if !ready() {
        return;
    }
    let b = Bench::new("ready");
    let folder = b.dir.path().to_str().unwrap().to_string();
    let key = b.path("id");
    std::fs::write(&key, "-----BEGIN OPENSSH PRIVATE KEY-----\n").unwrap();
    let key = key.to_str().unwrap();
    for (program, args) in [
        ("park-status", vec!["../../hosts"]),
        ("park-status", vec!["a", "b"]),
        ("park-create", vec!["small", "6"]),
        ("park-create", vec!["Small;id", "6", "x"]),
        ("park-remove", vec![]),
        ("park-extend", vec!["flotte-ab2cd"]),
        ("park-run", vec!["flotte-ab2cd", "ls", "-l"]),
        ("park-put", vec!["flotte-ab2cd", "/etc/hostname"]),
        ("park-put", vec!["flotte-ab2cd", "/no/such/file", "x"]),
        ("park-remove", vec!["flotte-ab2cd/../x"]),
        ("park-run", vec!["-oProxyCommand=id", "true"]),
        ("park-run", vec!["flotte-ab2cd", " "]),
        ("park-extend", vec!["flotte-ab2cd", "0"]),
        ("park-extend", vec!["flotte-ab2cd", "1e3"]),
        ("park-create", vec!["small", "-1", "x"]),
        ("park-put", vec!["flotte-ab2cd", folder.as_str(), "x"]),
        ("park-put", vec!["flotte-ab2cd", key, "x"]),
        ("park-put", vec!["flotte-ab2cd", "/etc/hostname", "../x"]),
        ("park-put", vec!["flotte-ab2cd", "/etc/hostname", "-x"]),
        ("park-put", vec!["flotte-ab2cd", "/etc/hostname", "$(id)"]),
    ] {
        let (code, out) = b.run(program, &args);
        assert!(code == 1 && out.starts_with(&format!("{program}: ")), "{program} {args:?}: {out}");
    }
    for (name, value) in [("PARK_SSH_KEY", ""), ("PARK_SSH_KEY", "not base64!"), ("PARK_TOKEN", "a b"), ("PARK_API", "admin.example"), ("PARK_API", "x@h:99999"), ("PARK_API_HOSTKEY", "ssh-ed25519 AAAA\nevil"), ("PARK_TOKEN", "")] {
        let (code, out) = b.with("park-status", &[], &[(name, value)]);
        assert!(code == 1 && out.contains("for the operator"), "{name}={value}: {out}");
    }
    assert!(b.asked().is_empty() && b.read("ssh.log").is_empty(), "port {}: {:?} {}", b.port, b.asked(), b.read("ssh.log"));
}
