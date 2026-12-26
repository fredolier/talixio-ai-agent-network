//! scripts/setup/fleet-update.sh, run for real against a stand-in master: a shell script as the executable, a small
//! Python server as its API, `systemctl` and `id` as stubs. What is checked is the script's promise: the new version is
//! in place, or everything is exactly as it was before. (scripts/ci/rehearsal does it with apt, systemd and a real master.)
#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

const API: &str = r#"
import http.server, json, os, sys
root = sys.argv[1]
def read(name):
    try: return open(f"{root}/home/.talixio/{name}").read()
    except OSError: return ""
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def say(self, code, body):
        data = json.dumps(body).encode()
        self.send_response(code); self.send_header("Content-Length", str(len(data))); self.end_headers(); self.wfile.write(data)
    def file(self, data):
        self.send_response(200); self.send_header("Content-Length", str(len(data))); self.end_headers(); self.wfile.write(data)
    def github(self):   # one release: what is in root/published, a version, and the two files of root/assets
        base = f"http://127.0.0.1:{self.server.server_port}/repos/o/r/"
        if "/assets/" in self.path: return self.file(open(f"{root}/assets/" + self.path.rsplit("/", 1)[1], "rb").read())
        if not os.path.exists(f"{root}/published"): return self.say(502, {})
        if self.path.endswith("/latest"): return self.say(200, {"tag_name": "v" + open(f"{root}/published").read().strip()})
        if os.path.exists(f"{root}/no-tags"): return self.say(502, {})   # one version cannot be read, the latest one can
        self.say(200, {"prerelease": os.path.exists(f"{root}/prerelease"), "assets": [{"name": n, "url": f"{base}assets/{n}"} for n in os.listdir(f"{root}/assets")]})
    def do_GET(self):
        if self.path.startswith("/repos/"): return self.github()
        up = os.path.exists(f"{root}/up")
        if not up: return self.say(503, {})
        if self.path == "/api/health": return self.say(200, {"ok": True})
        if self.headers.get("Authorization") != "Bearer the-token": return self.say(401, {})
        if self.path == "/api/update": return self.say(200, {"at_work": ["writer"] if os.path.exists(f"{root}/working") else []})
        if self.path == "/api/missions":
            return self.say(200, {"missions": [{"state": "running", "objective": "write a page"}] if os.path.exists(f"{root}/busy") else [{"state": "achieved", "objective": "old"}]})
        installed = open(f"{root}/app/talixio-agent").read()
        secrets = [dict(json.loads(l), stale=json.loads(l)["pinned"] != str(hash_of(installed))) for l in read("secrets").splitlines()]
        self.say(200, {"secrets": secrets})
    def do_POST(self):
        name = self.path.rsplit("/", 1)[1]; body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        lines = [json.loads(l) for l in read("secrets").splitlines()]
        if self.path == "/api/secrets": lines.append({"name": body["name"], "command": body["command"], "pinned": "", "value": body["value"]}); name = body["name"]
        for l in lines:
            if l["name"] == name: l["pinned"] = hash_of(open(f"{root}/app/talixio-agent").read()); l["value"] = body.get("value", l["value"])
        open(f"{root}/home/.talixio/secrets", "w").write("".join(json.dumps(l) + "\n" for l in lines))
        self.say(200, {})
def hash_of(text): return str(len(text)) + text.split("echo")[1].strip()[:40]
s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
open(f"{root}/port.new", "w").write(str(s.server_port)); os.rename(f"{root}/port.new", f"{root}/port")
s.serve_forever()
"#;

/// The service of a master before 0.72.0, whose name is also the one of Talixio Backup's agent.
const OLD_UNIT: &str = "ExecStart=\"/opt/talixio/talixio-agent\" root --config \"/etc/talixio/talixio.toml\"\n";

/// Of the text « the package ».
const PACKAGE_SHA256: &str = "ab326f16dec533ba65139949246581c016b9d4c77d0de0046e65f48e575372a3";

struct World {
    dir: tempfile::TempDir,
    api: Child,
    port: String,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = self.api.kill();
        let _ = self.api.wait();
    }
}

fn write(path: &Path, text: &str, mode: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn exe(version: &str) -> String {
    format!("#!/bin/sh\necho talixio-agent {version}\n")
}

/// The master script of a release, reduced to what the update relies on; `then` runs once the new version is in place.
fn master_script(then: &str) -> String {
    format!(
        "set -e\ncp \"$FLEET_BIN\" \"$FLEET_APP/talixio-agent\"\necho new > \"$FLEET_APP/packs/code/pack.toml\"\necho changed >> \"$FLEET_CONFIG\"\necho migrated >> \"$FLEET_HOME/.talixio/store\"\nsystemctl disable --now talixio-agent\nrm -f \"$FLEET_UNITS/talixio-agent.service\"\necho 'ExecStart=\"x\" root --config \"y\" # new' > \"$FLEET_UNITS/talixio-fleet.service\"\nsystemctl restart talixio-fleet\n{then}\n"
    )
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/setup");
        write(&root.join("app/talixio-agent"), &exe("1.0.0"), 0o755);
        write(&root.join("app/packs/code/pack.toml"), "old\n", 0o644);
        write(&root.join("etc/talixio.toml"), "listen\n", 0o640);
        write(&root.join("home/.talixio/api-token"), "the-token\n", 0o600);
        write(&root.join("home/.talixio/store"), "first\n", 0o600);
        // "mine" was fine for the installed version, "left" was already to confirm
        let pinned = format!("{}talixio-agent 1.0.0", exe("1.0.0").len());
        write(
            &root.join("home/.talixio/secrets"),
            &format!("{{\"name\":\"mine\",\"command\":\"x/y\",\"value\":\"hand-made\",\"pinned\":\"{pinned}\"}}\n{{\"name\":\"left\",\"command\":\"x/z\",\"value\":\"v\",\"pinned\":\"other\"}}\n"),
            0o600,
        );
        write(&root.join("setup/fleet-code"), "key\n", 0o600);
        write(&root.join("setup/fleet.env"), "CODE_SSH_HOST=fleet@h\nCODE_SSH_HOSTKEY=ssh-ed25519 A\nCODE_GIT_TOKEN=g\nCODE_CLAUDE_TOKEN=c\nCODE_PROJECTS=p=https://h/p\n", 0o600);
        write(&root.join("up"), "", 0o644);
        // the stubs: root by name only, and a service that is a file
        write(&root.join("bin/id"), "#!/bin/sh\n[ \"$1\" = -u ] && echo 0\n", 0o755);
        write(
            &root.join("bin/systemctl"),
            &format!("#!/bin/sh\necho \"$*\" >> '{0}/systemctl.log'\ncase \"$*\" in \"stop talixio-\"*|\"disable --now talixio-agent\") rm -f '{0}/up' ;; reset-failed*) : > '{0}/starts' ;; \"start talixio-\"*|\"restart talixio-\"*) echo x >> '{0}/starts'; [ \"$(wc -l < '{0}/starts')\" -le 5 ] || exit 1; touch '{0}/up' ;; esac\n", root.display()),
            0o755,
        );
        write(&root.join("units/talixio-agent.service"), OLD_UNIT, 0o644);
        // as systemd, no more than five starts in a row: four were made just before
        write(&root.join("starts"), "x\nx\nx\nx\n", 0o644);
        // what the package brings: fleet-update.sh and fleet-secrets.sh are the real ones
        let release = root.join("release");
        write(&release.join("talixio-agent"), &exe("2.0.0"), 0o755);
        write(&root.join("etc/agent.toml"), "of another program\n", 0o600);
        write(&release.join("fleet-master.sh"), &master_script(""), 0o755);
        write(&release.join("fleet-check.sh"), "echo 'ok   service'\necho 'FAIL main is not protected'\n", 0o755);
        for name in ["fleet-update.sh", "fleet-auto.sh", "fleet-secrets.sh", "fleet.env.example"] {
            std::fs::copy(scripts.join(name), release.join(name)).unwrap();
        }
        // a release at GitHub, and an apt that does what the package's postinst does
        write(&root.join("published"), "2.0.0\n", 0o644);
        write(&root.join("assets/talixio-fleet_2.0.0_amd64.deb"), "the package", 0o644);
        write(&root.join("assets/SHA256SUMS"), &format!("{}  talixio-fleet_2.0.0_amd64.deb\n", PACKAGE_SHA256), 0o644);
        write(&root.join("bin/dpkg"), "#!/bin/sh\necho amd64\n", 0o755);
        write(
            &root.join("bin/apt-get"),
            &format!("#!/bin/sh\necho \"$*\" >> '{0}/apt.log'\ncase \"$*\" in *install*) exec bash '{0}/release/fleet-update.sh' --from-package ;; esac\n", root.display()),
            0o755,
        );
        write(&root.join("api.py"), API, 0o644);
        let api = Command::new("python3").arg(root.join("api.py")).arg(root).stdout(Stdio::null()).spawn().unwrap();
        let port = (0..100)
            .find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(100));
                std::fs::read_to_string(root.join("port")).ok()
            })
            .expect("the stand-in API did not start");
        World { dir, api, port }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    fn update(&self, args: &[&str]) -> (Output, String) {
        self.script("fleet-update.sh", args)
    }

    fn command(&self, name: &str, args: &[&str]) -> Command {
        let root = self.dir.path();
        let mut command = Command::new("bash");
        command
            .arg(root.join("release").join(name))
            .args(args)
            .env("PATH", format!("{}:{}", root.join("bin").display(), std::env::var("PATH").unwrap()))
            .envs([("FLEET_SETUP", "setup"), ("FLEET_APP", "app"), ("FLEET_CONFIG", "etc/talixio.toml"), ("FLEET_HOME", "home"), ("FLEET_UNITS", "units"), ("FLEET_PAYLOAD", "release")].map(|(k, v)| (k, root.join(v))))
            .env("FLEET_URL", format!("http://127.0.0.1:{}", self.port))
            .env("FLEET_STATUS", root.join("status/update.json"))
            .env("FLEET_GITHUB_API", format!("http://127.0.0.1:{}", self.port))
            .env("TALIXIO_REPO", "o/r")
            .env("FLEET_NOTICE_S", if self.path("notice").exists() { self.read("notice") } else { "0".into() })
            .env("TZ", "Europe/Paris")
            .env("FLEET_WAIT", "2")
            .env("FLEET_RETRY", "0");
        command
    }

    fn script(&self, name: &str, args: &[&str]) -> (Output, String) {
        let out = self.command(name, args).output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        (out, text)
    }

    fn package(&self) -> (Output, String) {
        self.update(&["--from-package"])
    }

    /// Everything the update may change, as one text.
    fn snapshot(&self) -> String {
        ["etc/agent.toml", "app/talixio-agent", "app/packs/code/pack.toml", "etc/talixio.toml", "home/.talixio/store", "home/.talixio/secrets", "home/.talixio/api-token"].map(|f| self.read(f)).join("---\n")
    }
}

#[test]
fn an_update_installs_confirms_the_secrets_that_were_fine_and_can_be_undone() {
    let w = World::new();
    let before = w.snapshot();
    let (out, text) = w.package();
    assert!(out.status.success(), "{text}");
    assert!(w.read("app/talixio-agent").contains("2.0.0") && w.read("home/.talixio/store").contains("migrated"), "{text}");
    assert!(text.contains("UPDATED: 1.0.0 → 2.0.0"), "{text}");
    // the value set by hand is untouched, the one that was already to confirm stays so, the missing ones are added
    let secrets = w.read("home/.talixio/secrets");
    assert!(text.contains("mine: confirmed") && secrets.contains("hand-made"), "{text}{secrets}");
    assert!(text.contains("left left:") && secrets.contains("\"pinned\": \"other\""), "{text}{secrets}");
    assert!(text.contains("code-wait-ssh: added"), "{text}");
    // a check that failed before the update does not undo it
    assert!(text.contains("FAIL main is not protected"), "{text}");
    // the copy holds the master's keys: root's alone
    let mode = |p: &str| std::fs::metadata(w.path(p)).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode("setup"), mode("setup/previous"), mode("setup/update.log")), (0o700, 0o700, 0o600));
    // again: nothing to do, nothing stopped
    let calls = w.read("systemctl.log");
    let (out, text) = w.package();
    assert!(out.status.success() && text.contains("already on version 2.0.0") && w.read("systemctl.log") == calls, "{text}");
    let (out, text) = w.update(&["--rollback"]);
    assert!(out.status.success(), "{text}");
    assert_eq!(w.snapshot(), before);
    assert!(w.path("up").exists());
}

#[test]
fn whatever_fails_the_master_is_back_exactly_as_it_was() {
    let cases: [(&str, &str, &str); 4] = [
        ("the installation stops half way", "fleet-master.sh", "exit 7"),
        ("the new version never answers", "fleet-master.sh", "systemctl stop talixio-fleet"),
        ("something that worked no longer does", "fleet-check.sh", "echo 'ok   service'; echo 'FAIL main is not protected'; grep -q 2.0.0 \"$FLEET_EXE\" && echo 'FAIL ssh to the sessions machine'"),
        ("a secret cannot be saved", "fleet-secrets.sh", "exit 1"),
    ];
    for (why, file, script) in cases {
        let w = World::new();
        let text = if file == "fleet-master.sh" { master_script(script) } else { format!("{script}\n") };
        write(&w.path("release").join(file), &text, 0o755);
        let before = w.snapshot();
        let (out, text) = w.package();
        assert_eq!(out.status.code(), Some(1), "{why}: {text}");
        assert!(text.contains("NOT UPDATED") && text.contains("version 1.0.0 is back"), "{why}: {text}");
        assert_eq!(w.snapshot(), before, "{why}");
        assert!(w.path("up").exists(), "{why}: the service is stopped");
        assert!(!w.path("setup/update-running").exists(), "{why}");
    }
}

#[test]
fn the_last_lines_of_an_update_are_always_shown() {
    let w = World::new();
    // a tail that stops as soon as the process it watches has ended, without a last look at the file
    write(
        &w.path("bin/tail"),
        "#!/bin/sh\ncase \"$*\" in *--pid=*) ;; *) exec /usr/bin/tail \"$@\" ;; esac\nfor f; do case \"$f\" in --pid=*) pid=${f#--pid=} ;; esac; done\nhead -n 2 \"$f\"\nwhile kill -0 \"$pid\" 2>/dev/null; do sleep 0.1; done\n",
        0o755,
    );
    write(&w.path("release/fleet-master.sh"), &master_script("exit 7"), 0o755);
    let (out, text) = w.package();
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("version 1.0.0 is back") && text.contains("NOT UPDATED"), "{text}");
    let log = w.read("setup/update.log");
    assert!(text.contains(&log), "the log is shown once, whole and in order: {text}\n---\n{log}");
}

#[test]
fn nothing_is_touched_when_the_update_should_not_start() {
    let w = World::new();
    let before = w.snapshot();
    let refused = |w: &World, word: &str| {
        let (out, text) = w.package();
        assert!(!out.status.success() && text.contains(word), "{word}: {text}");
        assert_eq!(w.snapshot(), before, "{word}");
        assert_eq!(w.read("systemctl.log"), "", "{word}: the service was touched");
    };
    write(&w.path("busy"), "", 0o644);
    refused(&w, "write a page");
    let (out, text) = w.update(&["--ready"]);   // what the package asks before it writes anything
    assert!(!out.status.success() && text.contains("write a page"), "{text}");
    std::fs::remove_file(w.path("busy")).unwrap();
    assert!(w.update(&["--ready"]).0.status.success());
    // an update cut by a restart of the machine: going back comes first
    write(&w.path("setup/update-running"), "1.0.0", 0o600);
    refused(&w, "--rollback --yes");
    std::fs::remove_file(w.path("setup/update-running")).unwrap();
    // an older package over a newer master
    write(&w.path("release/talixio-agent"), &exe("0.9.0"), 0o755);
    refused(&w, "newer than this package");
}

#[test]
fn a_master_that_was_down_is_updated_without_comparing() {
    let w = World::new();
    std::fs::remove_file(w.path("up")).unwrap();
    let (out, text) = w.package();
    assert!(out.status.success() && text.contains("Not checked") && w.read("app/talixio-agent").contains("2.0.0"), "{text}");
}

/// The package itself: what it holds, and nothing of the machine's own.
#[test]
fn the_debian_package_brings_programs_and_no_setting() {
    if Command::new("dpkg-deb").arg("--version").output().is_err() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    write(&dir.path().join("agent"), &exe(env!("CARGO_PKG_VERSION")), 0o755);
    let run = |program: &str, args: &[&str]| {
        let out = Command::new(program).args(args).output().unwrap();
        assert!(out.status.success(), "{program}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    run("bash", &[root.join("packaging/build-deb.sh").to_str().unwrap(), dir.path().join("agent").to_str().unwrap(), "amd64", dir.path().to_str().unwrap()]);
    let deb = dir.path().join(format!("talixio-fleet_{}_amd64.deb", env!("CARGO_PKG_VERSION")));
    let deb = deb.to_str().unwrap();
    assert_eq!(run("dpkg-deb", &["-f", deb, "Version"]).trim(), env!("CARGO_PKG_VERSION"));
    let list = run("dpkg-deb", &["-c", deb]);
    for line in list.lines() {
        assert!(line.contains(" root/root "), "{line}");
        assert!(!["/etc/", "/var/", "/opt/", "/root/"].iter().any(|d| line.contains(&format!(" .{d}"))), "it would write over the machine's own files: {line}");
    }
    for name in ["talixio-agent", "fleet-master.sh", "fleet-secrets.sh", "fleet-check.sh", "fleet-update.sh", "fleet-auto.sh", "fleet.env.example"] {
        assert!(list.contains(&format!("./usr/lib/talixio-fleet/{name}")), "{name} is missing:\n{list}");
    }
    for unit in ["path", "timer", "service"] {
        assert!(list.contains(&format!("./usr/lib/systemd/system/talixio-fleet-update.{unit}")), "{list}");
    }
    assert!(!list.contains(".wants/"), "updates without a terminal must be off until asked for: {list}");
    run("dpkg-deb", &["-e", deb, dir.path().join("control").to_str().unwrap()]);
    for name in ["preinst", "postinst", "prerm", "postrm"] {
        run("sh", &["-n", dir.path().join("control").join(name).to_str().unwrap()]);
    }
    assert!(dir.path().join("control/fleet-update.sh").exists(), "preinst has nothing to ask with");
}

#[test]
fn a_dropped_connection_does_not_stop_the_update() {
    let w = World::new();
    write(&w.path("release/fleet-master.sh"), &master_script("sleep 3"), 0o755);
    let root = w.dir.path();
    let mut child = Command::new("bash")
        .arg(root.join("release/fleet-update.sh"))
        .arg("--from-package")
        .env("PATH", format!("{}:{}", root.join("bin").display(), std::env::var("PATH").unwrap()))
        .envs([("FLEET_SETUP", "setup"), ("FLEET_APP", "app"), ("FLEET_CONFIG", "etc/talixio.toml"), ("FLEET_HOME", "home"), ("FLEET_UNITS", "units"), ("FLEET_PAYLOAD", "release")].map(|(k, v)| (k, root.join(v))))
        .env("FLEET_URL", format!("http://127.0.0.1:{}", w.port))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let wait = |what: &dyn Fn() -> bool| (0..200).any(|_| { std::thread::sleep(std::time::Duration::from_millis(100)); what() });
    assert!(wait(&|| w.path("setup/update-running").exists()), "{}", w.read("setup/update.log"));
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(wait(&|| w.read("setup/update.log").contains("UPDATED: 1.0.0 → 2.0.0")), "{}", w.read("setup/update.log"));
}

/// Updates without a terminal: scripts/setup/fleet-auto.sh, as systemd runs it.
impl World {
    fn auto(&self, mode: &str) {
        let (out, text) = self.script("fleet-auto.sh", &[mode]);
        assert!(out.status.success(), "{text}");
    }

    /// The button: what the master's API drops.
    fn ask(&self) {
        write(&self.path("home/.talixio/update-wanted"), "", 0o600);
    }

    fn turn(&self) -> serde_json::Value {
        let (_, text) = self.script("fleet-auto.sh", &["run"]);
        assert!(!["wanted", "hold", "check"].iter().any(|r| self.path(&format!("home/.talixio/update-{r}")).exists()), "the request is still there, systemd would run this again at once: {text}");
        serde_json::from_str(&self.read("status/update.json")).unwrap_or_default()
    }

    fn installed(&self, version: &str) -> bool {
        self.read("app/talixio-agent").contains(version)
    }
}

#[test]
fn without_a_word_from_the_person_a_request_does_nothing() {
    let w = World::new();
    w.ask();
    let (out, text) = w.script("fleet-auto.sh", &["run"]);
    assert!(out.status.success() && w.installed("1.0.0") && !w.path("status/update.json").exists() && !w.path("apt.log").exists(), "{text}");
    // turned on, then off again
    w.auto("button");
    assert!(w.read("systemctl.log").contains("enable --now talixio-fleet-update.path talixio-fleet-update.timer"));
    assert!(!w.path("home/.talixio/update-wanted").exists(), "a request from before must not count");
    w.auto("off");
    assert!(w.read("systemctl.log").contains("disable --now talixio-fleet-update.path talixio-fleet-update.timer"));
    assert!(!w.path("status/update.json").exists());
    w.ask();
    w.script("fleet-auto.sh", &["run"]);
    assert!(w.installed("1.0.0") && !w.path("apt.log").exists());
    assert_eq!(w.script("fleet-auto.sh", &["always"]).0.status.code(), Some(2));
}

#[test]
fn the_button_installs_and_the_clock_only_looks() {
    let w = World::new();
    w.auto("button");
    let s = w.turn();
    assert_eq!((&s["available"], &s["state"]), (&"2.0.0".into(), &serde_json::Value::Null));
    assert!(w.installed("1.0.0") && !w.path("apt.log").exists());
    w.ask();
    let s = w.turn();
    assert_eq!((&s["state"], &s["from"], &s["to"], &s["mode"]), (&"updated".into(), &"1.0.0".into(), &"2.0.0".into(), &"button".into()), "{}", w.read("setup/auto.log"));
    assert!(w.installed("2.0.0") && w.read("apt.log").contains("DPkg::Lock::Timeout"));
    // the master reads it, and only root writes it
    let mode = |p: &str| std::fs::metadata(w.path(p)).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode("status"), mode("status/update.json"), mode("setup")), (0o755, 0o644, 0o700));
    w.ask();
    assert_eq!(w.turn()["state"], "current");
}

#[test]
fn a_package_that_is_not_the_published_one_is_never_installed() {
    let w = World::new();
    let before = w.snapshot();
    w.auto("auto");
    write(&w.path("assets/talixio-fleet_2.0.0_amd64.deb"), "another package", 0o644);
    let s = w.turn();
    assert!(s["state"] == "failed" && s["detail"].as_str().unwrap().contains("unexpected checksum"), "{s}");
    assert!(w.snapshot() == before && !w.read("apt.log").contains("install"));
    assert_eq!(w.read("systemctl.log").lines().filter(|l| l.starts_with("stop")).count(), 0);
    // nothing had begun: what may have been a bad download is looked at again an hour later
    write(&w.path("assets/talixio-fleet_2.0.0_amd64.deb"), "the package", 0o644);
    assert_eq!(w.turn()["state"], "updated");
}

#[test]
fn by_itself_it_waits_for_what_is_running() {
    let w = World::new();
    w.auto("auto");
    for (what, word) in [("busy", "missions"), ("working", "agents are at work")] {
        write(&w.path(what), "", 0o644);
        let s = w.turn();
        assert_eq!(s["state"], "busy", "{what}: {s}");
        assert!(w.installed("1.0.0") && !w.path("apt.log").exists(), "{word}");
        std::fs::remove_file(w.path(what)).unwrap();
    }
    assert_eq!(w.turn()["state"], "updated");
    assert!(w.installed("2.0.0"));
}

#[test]
fn a_mission_is_not_cut_by_the_button_either() {
    let w = World::new();
    w.auto("button");
    write(&w.path("busy"), "", 0o644);
    w.ask();
    assert_eq!(w.turn()["state"], "busy");
    // one that starts while the package is on its way: refused by the installation itself, and still not a failure
    std::fs::remove_file(w.path("busy")).unwrap();
    write(&w.path("bin/dpkg"), &format!("#!/bin/sh\ntouch '{}'\necho amd64\n", w.path("busy").display()), 0o755);
    w.ask();
    let s = w.turn();
    assert!(s["state"] == "busy" && w.installed("1.0.0") && !w.path("setup/update-refused").exists(), "{s}{}", w.read("setup/auto.log"));
}

#[test]
fn a_version_that_failed_waits_for_a_person() {
    let w = World::new();
    write(&w.path("release/fleet-master.sh"), &master_script("exit 7"), 0o755);
    let before = w.snapshot();
    w.auto("auto");
    let s = w.turn();
    assert!(s["state"] == "failed" && s["to"] == "2.0.0" && s["detail"].as_str().unwrap().contains("auto.log"), "{s}");
    assert_eq!(w.snapshot(), before, "the version before is not back");
    // an hour later: not again
    write(&w.path("release/fleet-master.sh"), &master_script(""), 0o755);
    let installs = w.read("apt.log");
    assert_eq!(w.turn()["state"], "failed");
    assert_eq!(w.read("apt.log"), installs);
    w.ask();
    assert_eq!(w.turn()["state"], "updated");
    // nor one the person went back from
    assert!(w.update(&["--rollback"]).0.status.success() && w.installed("1.0.0"));
    w.turn();
    assert!(w.installed("1.0.0"), "it undid what the person did");
}

#[test]
fn what_cannot_be_done_safely_is_said_and_left() {
    let w = World::new();
    w.auto("auto");
    // GitHub does not answer: nothing but a word, and the last result stays
    std::fs::remove_file(w.path("published")).unwrap();
    let s = w.turn();
    assert!(!s["check_error"].as_str().unwrap().is_empty() && s["state"].is_null(), "{s}");
    write(&w.path("published"), "2.0.0\n", 0o644);
    // a master that does not answer is not updated blind
    std::fs::remove_file(w.path("up")).unwrap();
    let s = w.turn();
    assert!(s["state"] == "failed" && s["check_error"] == "" && s["detail"].as_str().unwrap().contains("does not answer") && !w.path("apt.log").exists(), "{s}");
    write(&w.path("up"), "", 0o644);
    // an update cut half way: the way back is a person's
    write(&w.path("setup/update-running"), "1.0.0", 0o600);
    assert_eq!(w.turn()["state"], "interrupted");
    std::fs::remove_file(w.path("setup/update-running")).unwrap();
    assert!(!w.path("apt.log").exists());
    // the service was killed before it began: « running » does not stay
    w.auto("button");
    write(&w.path("status/update.json"), "{\"mode\": \"button\", \"state\": \"running\", \"to\": \"2.0.0\"}", 0o644);
    let s = w.turn();
    assert!(s["state"] == "failed" && s["detail"].as_str().unwrap().contains("stopped"), "{s}");
}

/// Mode « auto » when the GitHub account is not the person's any more: a day to see it, and to stop it.
#[test]
fn by_itself_it_announces_a_version_a_day_before() {
    let w = World::new();
    write(&w.path("notice"), "86400", 0o644);
    w.auto("auto");
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let s = w.turn();
    let planned = s["planned_at"].as_u64().unwrap() / 1000;
    assert!(s["available"] == "2.0.0" && s["state"].is_null() && planned.abs_diff(now() + 86400) < 60, "{s}");
    assert!(w.installed("1.0.0") && !w.path("apt.log").exists());
    // an hour later the moment has not moved
    assert_eq!(w.turn()["planned_at"].as_u64().unwrap() / 1000, planned);
    // the day has passed on this machine
    let seen = w.read("setup/update-announced");
    write(&w.path("setup/update-announced"), &format!("2.0.0 {PACKAGE_SHA256} {}\n", now() - 86401), 0o600);
    assert!(seen.starts_with(&format!("2.0.0 {PACKAGE_SHA256} ")), "{seen}");
    let s = w.turn();
    assert!(s["state"] == "updated" && s["planned_at"] == 0 && w.installed("2.0.0"), "{s}{}", w.read("setup/auto.log"));
}

#[test]
fn a_file_replaced_after_the_announcement_is_not_installed() {
    let w = World::new();
    write(&w.path("notice"), "86400", 0o644);
    w.auto("auto");
    w.turn();
    let old = w.read("setup/update-announced").replace('\n', "");
    let long_ago = format!("{} 1000\n", old.rsplit_once(' ').unwrap().0);
    write(&w.path("setup/update-announced"), &long_ago, 0o600);
    // another package, with the checksum that goes with it
    let other = "5bf8bc8a4f3b7a3c4b1fdd6f1d3d5bb2f8a1c0d9e7f6a5b4c3d2e1f00112233a";
    write(&w.path("assets/SHA256SUMS"), &format!("{other}  talixio-fleet_2.0.0_amd64.deb\n"), 0o644);
    // the button does not take it either
    w.ask();
    let s = w.turn();
    assert!(s["state"] == "failed" && w.installed("1.0.0") && !w.path("apt.log").exists(), "{s}");
    let s = w.turn();
    assert!(s["state"] == "failed" && s["detail"].as_str().unwrap().contains("changed after it was announced"), "{s}");
    assert!(s["planned_at"].as_u64().unwrap() > 86400 * 1000 * 1000 && w.read("setup/update-announced").contains(other) && w.installed("1.0.0"), "{s}");
}

/// 25 and 26 December 2026: six versions in a day, each started the wait again and none was installed.
#[test]
fn a_newer_version_does_not_start_the_wait_again() {
    let w = World::new();
    write(&w.path("notice"), "86400", 0o644);
    w.auto("auto");
    w.turn();
    let since = |at: u64| write(&w.path("setup/update-announced"), &format!("2.0.0 {PACKAGE_SHA256} {at}\n"), 0o600);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    since(now - 3600);
    write(&w.path("published"), "2.0.1\n", 0o644);
    write(&w.path("assets/SHA256SUMS"), &format!("{PACKAGE_SHA256}  talixio-fleet_2.0.0_amd64.deb\n{PACKAGE_SHA256}  talixio-fleet_2.0.1_amd64.deb\n"), 0o644);
    let s = w.turn();
    assert!(s["available"] == "2.0.1" && s["planned"] == "2.0.0" && s["planned_at"] == (now - 3600 + 86400) * 1000 && w.installed("1.0.0"), "{s}");
    // an answer that does not come does not make it lose its night; turned into a pre-release, it is withdrawn
    write(&w.path("no-tags"), "", 0o644);
    let s = w.turn();
    assert!(s["planned"] == "2.0.0" && s["planned_at"] == (now - 3600 + 86400) * 1000 && s["check_error"] != "", "{s}");
    std::fs::remove_file(w.path("no-tags")).unwrap();
    write(&w.path("prerelease"), "", 0o644);
    since(now - 86401);
    let s = w.turn();
    assert!(s["planned_at"] == 0 && w.installed("1.0.0"), "{s}");
    std::fs::remove_file(w.path("prerelease")).unwrap();
    since(now - 86401);
    let s = w.turn();
    assert!(s["state"] == "updated" && s["to"] == "2.0.0" && w.installed("2.0.0"), "{s}{}", w.read("setup/auto.log"));
    // then the newer one has its own wait
    let s = w.turn();
    assert!(s["planned"] == "2.0.1" && s["planned_at"].as_u64().unwrap() >= (now + 86400) * 1000 && w.installed("2.0.0"), "{s}");
    // the one put aside does not come back in the place of a newer one, nor the newer one with it
    write(&w.path("home/.talixio/update-hold"), "", 0o600);
    let s = w.turn();
    assert!(s["state"] == "held" && s["to"] == "2.0.1" && s["planned_at"] == 0, "{s}");
}

/// Without a wait of its own, « auto » installs at night what was announced at least eight hours before.
#[test]
fn it_installs_at_night_what_the_person_had_time_to_see() {
    let w = World::new();
    write(&w.path("notice"), "", 0o644);
    let script = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/setup/fleet-auto.sh")).unwrap();
    let due = &script[script.find("due() {").unwrap()..];
    let due = &due[..due.find("\n}\n").unwrap() + 3];
    let set: String = script.lines().filter(|l| l.starts_with("NIGHT=") || l.starts_with("LEAST_S=")).map(|l| format!("{l}\n")).collect();
    for (seen, installed) in [
        ("2026-12-26 07:31", "2026-12-27 03:00"),
        ("2026-12-26 19:00", "2026-12-27 03:00"),
        ("2026-12-26 19:01", "2026-12-28 03:00"),
        ("2026-12-27 01:00", "2026-12-28 03:00"),
        ("2026-12-31 23:00", "2027-01-02 03:00"),
        // the clocks move that night
        ("2027-03-27 12:00", "2027-03-28 03:00"),
        ("2027-10-30 12:00", "2027-10-31 03:00"),
    ] {
        let code = format!("set -eu\nNOTICE_S=\n{set}{due}date -d \"@$(due \"$(date -d '{seen}' +%s)\")\" '+%F %H:%M'");
        let out = Command::new("bash").args(["-c", &code]).env("TZ", "Europe/Paris").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), installed, "{seen}: {}", String::from_utf8_lossy(&out.stderr));
    }
    // two versions that would go in the same night: the newer one takes the place; nothing is installed at once
    w.auto("auto");
    let first = w.turn();
    assert!(first["planned"] == "2.0.0" && w.installed("1.0.0"), "{first}");
    write(&w.path("published"), "2.0.1\n", 0o644);
    write(&w.path("assets/SHA256SUMS"), &format!("{PACKAGE_SHA256}  talixio-fleet_2.0.0_amd64.deb\n{PACKAGE_SHA256}  talixio-fleet_2.0.1_amd64.deb\n"), 0o644);
    assert!(w.turn()["planned"] == "2.0.1" && w.installed("1.0.0"));
}

/// Replays the review of PR 51: seen for an hour, withdrawn, back a day later.
#[test]
fn a_version_withdrawn_then_back_is_announced_again() {
    let w = World::new();
    write(&w.path("notice"), "86400", 0o644);
    w.auto("auto");
    w.turn();
    let long_ago = || write(&w.path("setup/update-announced"), &format!("2.0.0 {PACKAGE_SHA256} 1000\n"), 0o600);
    long_ago();
    write(&w.path("published"), "1.0.0\n", 0o644);
    assert_eq!(w.turn()["planned_at"], 0);
    write(&w.path("published"), "2.0.0\n", 0o644);
    assert!(w.turn()["planned_at"].as_u64().unwrap() > 86400 * 1000 * 1000 && w.installed("1.0.0"));
    // the same behind another version, once its own checksums cannot be read any more: it was withdrawn
    long_ago();
    let sums = w.read("assets/SHA256SUMS");
    std::fs::remove_file(w.path("assets/SHA256SUMS")).unwrap();
    write(&w.path("published"), "2.0.1\n", 0o644);
    assert_eq!(w.turn()["planned_at"], 0);
    write(&w.path("assets/SHA256SUMS"), &sums, 0o644);
    write(&w.path("published"), "2.0.0\n", 0o644);
    assert!(w.turn()["planned_at"].as_u64().unwrap() > 86400 * 1000 * 1000 && w.installed("1.0.0"));
    // its checksums cannot be read: it stays announced, and can be stopped
    std::fs::remove_file(w.path("assets/SHA256SUMS")).unwrap();
    let s = w.turn();
    assert!(s["planned_at"].as_u64().unwrap() > 0 && s["check_error"] != "", "{s}");
    write(&w.path("home/.talixio/update-hold"), "", 0o600);
    assert_eq!(w.turn()["state"], "held");
    // published again with another package, the button takes it: the person asks for it
    write(&w.path("assets/SHA256SUMS"), &sums, 0o644);
    w.ask();
    assert_eq!(w.turn()["state"], "updated");
}

/// Replays the review of PR 51: a first line that `sha256sum -c` skips, and that was the one announced.
#[test]
fn two_lines_for_the_package_are_not_a_checksum() {
    let w = World::new();
    let name = "talixio-fleet_2.0.0_amd64.deb";
    for first in ["z".repeat(64), "0".repeat(64)] {
        write(&w.path("assets/SHA256SUMS"), &format!("{first}  {name}\n{PACKAGE_SHA256}  {name}\n"), 0o644);
        assert!(!w.update(&["--to", "2.0.0", "--sum"]).0.status.success());
        let (out, text) = w.update(&[]);
        assert!(!out.status.success() && text.contains("unexpected checksum") && w.installed("1.0.0"), "{text}");
    }
}

/// The stop wins until the master is stopped, whether or not it can be erased; after that it is too late, and nothing pretends otherwise.
#[test]
fn a_stop_counts_until_the_last_moment() {
    let w = World::new();
    write(&w.path("notice"), "86400", 0o644);
    w.auto("auto");
    w.turn();
    write(&w.path("notice"), "0", 0o644);
    write(&w.path("bin/rm"), "#!/bin/sh\ncase \"$*\" in *update-hold*) exit 1 ;; esac\nexec /bin/rm \"$@\"\n", 0o755);
    write(&w.path("home/.talixio/update-hold"), "", 0o600);
    w.script("fleet-auto.sh", &["run"]);
    assert!(w.installed("1.0.0") && w.read("status/update.json").contains("\"held\""), "{}", w.read("status/update.json"));
    // while the package is on its way
    let w = World::new();
    w.auto("auto");
    let apt = w.read("bin/apt-get");
    write(&w.path("bin/apt-get"), &apt.replacen("#!/bin/sh\n", &format!("#!/bin/sh\ntouch '{}'\n", w.path("home/.talixio/update-hold").display()), 1), 0o755);
    w.script("fleet-auto.sh", &["run"]);
    assert!(w.installed("1.0.0") && w.path("up").exists() && !w.path("setup/update-begun").exists());
    assert_eq!(w.turn()["state"], "held");
    // once installed
    write(&w.path("bin/apt-get"), &apt, 0o755);
    w.ask();
    assert_eq!(w.turn()["state"], "updated");
    std::fs::remove_file(w.path("setup/update-refused")).unwrap();
    write(&w.path("home/.talixio/update-hold"), "", 0o600);
    let s = w.turn();
    assert!(s["state"] == "updated" && w.read("setup/update-refused").trim() != "2.0.0", "{s}");
}

/// The published file and its checksum replaced between the look and the download.
#[test]
fn what_is_installed_is_what_was_announced() {
    let w = World::new();
    let (_, text) = w.script("fleet-update.sh", &["--to", "2.0.0", "--sum"]);
    assert_eq!(text.trim(), PACKAGE_SHA256);
    let mut announced = w.command("fleet-update.sh", &["--to", "2.0.0"]);
    let out = announced.env("FLEET_ANNOUNCED_SUM", "0".repeat(64)).output().unwrap();
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("not the one that was announced") && w.installed("1.0.0") && !w.path("apt.log").exists());
}

#[test]
fn a_version_stopped_by_the_person_waits_for_them() {
    let w = World::new();
    write(&w.path("notice"), "86400", 0o644);
    w.auto("auto");
    w.turn();
    let hold = || write(&w.path("home/.talixio/update-hold"), "", 0o600);
    // stopped even when GitHub does not answer, and even if something else asked for it at the same time
    std::fs::remove_file(w.path("published")).unwrap();
    hold();
    w.ask();
    let s = w.turn();
    assert!(s["state"] == "held" && s["to"] == "2.0.0" && s["planned_at"] == 0, "{s}");
    write(&w.path("published"), "2.0.0\n", 0o644);
    write(&w.path("notice"), "0", 0o644);
    let s = w.turn();
    assert!(s["state"] == "held" && w.installed("1.0.0") && !w.path("apt.log").exists(), "{s}");
    // the person changes their mind
    w.ask();
    assert_eq!(w.turn()["state"], "updated");
}

/// The rename of 0.72.0, on a master already installed.
#[test]
fn the_service_changes_its_name_once_and_there_is_never_two() {
    let units = |w: &World| {
        let mut names: Vec<String> = std::fs::read_dir(w.path("units")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    };
    let fleet = ["talixio-fleet.service"];
    // it works, then the person goes back: the former definition under the new name, started with the machine
    let w = World::new();
    assert!(w.package().0.status.success());
    assert_eq!(units(&w), fleet);
    assert!(w.read("systemctl.log").starts_with("stop talixio-agent\n"), "{}", w.read("systemctl.log"));
    let calls = w.read("systemctl.log").len();
    assert!(w.update(&["--rollback"]).0.status.success());
    assert_eq!((units(&w).as_slice(), w.read("units/talixio-fleet.service")), (&fleet.map(String::from)[..], OLD_UNIT.into()));
    assert!(w.read("systemctl.log")[calls..].contains("enable talixio-fleet\n") && w.path("up").exists());
    // stopped before the new name is there: the former one stays
    let w = World::new();
    write(&w.path("release/fleet-master.sh"), "exit 7\n", 0o755);
    assert!(!w.package().0.status.success());
    assert_eq!((units(&w), w.read("units/talixio-agent.service")), (vec!["talixio-agent.service".into()], OLD_UNIT.into()));
    assert!(w.path("up").exists());
    // stopped between the two
    let w = World::new();
    write(&w.path("release/fleet-master.sh"), "cp \"$FLEET_UNITS/talixio-agent.service\" \"$FLEET_UNITS/talixio-fleet.service\"\nexit 7\n", 0o755);
    assert!(!w.package().0.status.success());
    assert_eq!(units(&w), fleet);
    assert!(w.read("systemctl.log").contains("disable --now talixio-agent\n") && w.path("up").exists());
    // the two at once, after an older package was put over this one: both are stopped before the copy, one is left, with its settings
    let w = World::new();
    write(&w.path("units/talixio-fleet.service"), OLD_UNIT, 0o644);
    std::fs::create_dir(w.path("units/talixio-agent.service.d")).unwrap();
    write(&w.path("units/talixio-agent.service.d/override.conf"), "[Service]\nMemoryMax=2G\n", 0o644);
    write(&w.path("release/fleet-master.sh"), "exit 7\n", 0o755);
    assert!(!w.package().0.status.success());
    assert!(w.read("systemctl.log").starts_with("daemon-reload\nstop talixio-agent\nstop talixio-fleet\n"), "{}", w.read("systemctl.log"));
    assert_eq!(units(&w), ["talixio-fleet.service", "talixio-fleet.service.d"]);
    assert!(w.read("units/talixio-fleet.service.d/override.conf").contains("2G") && w.path("up").exists());
    // the backup agent's own service, on a machine whose master has the new name: never touched
    let w = World::new();
    let backup = "ExecStart=/usr/bin/talixio-agent run --config /etc/talixio/agent.toml\n";
    std::fs::rename(w.path("units/talixio-agent.service"), w.path("units/talixio-fleet.service")).unwrap();
    write(&w.path("units/talixio-agent.service"), backup, 0o644);
    write(&w.path("release/fleet-master.sh"), "exit 7\n", 0o755);
    assert!(!w.package().0.status.success());
    assert_eq!(w.read("units/talixio-agent.service"), backup);
    assert!(!w.read("systemctl.log").contains("talixio-agent"), "{}", w.read("systemctl.log"));
}

/// What a tool that manages several machines asks: this version, this file, and not while someone works.
#[test]
fn a_tool_can_ask_for_one_version() {
    let w = World::new();
    // something newer was published since: not that one
    write(&w.path("published"), "3.0.0\n", 0o644);
    let to = |w: &World, more: &[&str]| w.update(&[&["--to", "2.0.0"], more].concat());
    let nothing = |w: &World, (out, text): (Output, String), code: i32, word: &str| {
        assert!(out.status.code() == Some(code) && text.contains(word) && w.installed("1.0.0") && w.path("up").exists(), "{word}: {:?} {text}", out.status);
    };
    nothing(&w, to(&w, &["--check"]), 0, "asked for: 2.0.0");
    nothing(&w, to(&w, &["--sha256", &"0".repeat(64)]), 1, "nothing was changed");
    nothing(&w, to(&w, &["--sha256", "abc"]), 1, "64 hexadecimal");
    nothing(&w, w.update(&["--sha256", PACKAGE_SHA256]), 1, "goes with --to");
    nothing(&w, w.update(&["--to"]), 1, "which version");
    // the stand-in apt does what the package's preinst and postinst do
    write(&w.path("working"), "", 0o644);
    nothing(&w, to(&w, &["--when-idle"]), 75, "agents are at work");
    std::fs::remove_file(w.path("working")).unwrap();
    let (out, text) = to(&w, &["--sha256", PACKAGE_SHA256, "--when-idle"]);
    assert!(out.status.success() && w.installed("2.0.0"), "{text}");
    assert!(to(&w, &[]).0.status.success(), "already there");
    // an older one than what is installed is a way back, not an update
    let (out, text) = w.update(&["--to", "1.5.0"]);
    assert!(out.status.code() == Some(1) && text.contains("newer than 1.5.0") && w.installed("2.0.0"), "{text}");
}

/// Replays what an account turned against its machine could leave in place of the request or of the token (review of PR 50).
#[test]
fn what_a_hostile_account_leaves_does_not_stop_the_hourly_look() {
    let w = World::new();
    w.auto("button");
    let wanted = w.path("home/.talixio/update-wanted");
    // a link to what the account cannot see: « exists » says no, and systemd, as root, says yes
    std::os::unix::fs::symlink("/nowhere/at/all", &wanted).unwrap();
    w.turn();
    assert!(wanted.symlink_metadata().is_err(), "the link is still there");
    // a folder without rights, with something in it
    let w = World::new();
    w.auto("button");
    let wanted = w.path("home/.talixio/update-wanted");
    write(&wanted.join("x"), "", 0o600);
    std::fs::set_permissions(&wanted, std::fs::Permissions::from_mode(0o000)).unwrap();
    w.turn();
    assert!(wanted.symlink_metadata().is_err(), "the folder is still there");
    // erased even when nothing is turned on
    let w = World::new();
    w.ask();
    w.script("fleet-auto.sh", &["run"]);
    assert!(!w.path("home/.talixio/update-wanted").exists());
}

#[test]
fn a_request_that_cannot_be_erased_is_not_one_and_is_not_watched() {
    let w = World::new();
    w.auto("button");
    write(&w.path("bin/rm"), "#!/bin/sh\ncase \"$*\" in *update-wanted*) exit 1 ;; esac\nexec /bin/rm \"$@\"\n", 0o755);
    w.ask();
    let calls = w.read("systemctl.log").len();
    let (out, text) = w.script("fleet-auto.sh", &["run"]);
    let log = w.read("systemctl.log")[calls..].to_string();
    assert!(out.status.success() && log.contains("stop --no-block talixio-fleet-update.path") && !log.contains("start --no-block"), "{text}{log}");
    let s: serde_json::Value = serde_json::from_str(&w.read("status/update.json")).unwrap();
    assert!(s["available"] == "2.0.0" && s["check_error"].as_str().unwrap().contains("blocked") && w.installed("1.0.0"), "{s}");
}

#[test]
fn a_pipe_in_place_of_the_token_is_not_read_for_ever() {
    let w = World::new();
    w.auto("button");
    std::fs::remove_file(w.path("home/.talixio/api-token")).unwrap();
    assert!(Command::new("mkfifo").arg(w.path("home/.talixio/api-token")).status().unwrap().success());
    w.ask();
    let start = std::time::Instant::now();
    let s = w.turn();
    assert!(start.elapsed().as_secs() < 60 && s["state"] == "failed" && w.installed("1.0.0") && w.path("up").exists(), "{s}");
}

#[test]
fn what_changes_while_the_package_is_on_its_way_counts() {
    // done once the package is downloaded and checked, by apt before the installation
    let meanwhile = |w: &World, does: &str| {
        let apt = w.read("bin/apt-get").replacen("#!/bin/sh\n", &format!("#!/bin/sh\n( cd '{}' && {does} )\n", w.dir.path().display()), 1);
        write(&w.path("bin/apt-get"), &apt, 0o755);
    };
    let w = World::new();
    w.auto("auto");
    meanwhile(&w, "touch working");
    let s = w.turn();
    assert!(s["state"] == "busy" && s["detail"].as_str().unwrap().contains("agents are at work") && w.installed("1.0.0"), "{s}");
    // the master stops answering: a person may go on without comparing, a clock may not
    let w = World::new();
    w.auto("auto");
    meanwhile(&w, "rm -f up");
    let s = w.turn();
    assert!(s["state"] == "failed" && w.installed("1.0.0"), "{s}{}", w.read("setup/auto.log"));
}

#[test]
fn a_failure_cannot_pass_for_something_at_work() {
    let w = World::new();
    write(&w.path("release/fleet-master.sh"), &master_script("echo 'missions are running:'; exit 7"), 0o755);
    w.auto("auto");
    assert_eq!(w.turn()["state"], "failed");
    assert_eq!(w.read("setup/update-refused").trim(), "2.0.0");
}

/// « Check now »: the hourly look, at once. It installs nothing the hourly one would not.
#[test]
fn a_look_asked_for_installs_nothing() {
    let w = World::new();
    write(&w.path("notice"), "86400", 0o644);
    let check = || write(&w.path("home/.talixio/update-check"), "", 0o600);
    check();
    assert!(w.turn().is_null() && !w.path("home/.talixio/update-check").exists(), "off");
    for mode in ["button", "auto"] {
        check();
        w.auto(mode);
        assert!(!w.path("home/.talixio/update-check").exists(), "one from before does not count");
        check();
        let status = w.turn();
        assert!(status["available"] == "2.0.0" && status["checked_at"].as_u64() > Some(0) && w.installed("1.0.0"), "{mode}: {status}");
        assert_eq!(status["planned_at"].as_u64() > Some(0), mode == "auto", "the day's notice starts");
    }
}

/// The three places that name the request and the status agree: the unit, the script, the master.
#[test]
fn everyone_means_the_same_files() {
    let read = |p: &str| std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(p)).unwrap();
    let script = read("scripts/setup/fleet-auto.sh");
    for request in ["update-wanted", "update-hold", "update-check"] {
        assert!(read("packaging/systemd/talixio-fleet-update.path").contains(&format!("PathExists=/var/lib/talixio/.talixio/{request}\n")));
        assert!(script.contains(&format!("${{FLEET_HOME:-/var/lib/talixio}}/.talixio/{request}")) && read("src/update.rs").contains(&format!("\"{request}\"")));
    }
    assert!(script.contains("/var/lib/talixio-fleet/update.json") && read("src/config.rs").contains("\"/var/lib/talixio-fleet/update.json\""));
}
