//! The "debian" pack: four commands that reach the fleet's admin machine over ssh with the key the operator gave them.
//! Run against a stand-in `ssh` that records its arguments and runs the remote command on this machine, so that the
//! scripts the pack sends to the admin machine run for real (journal, refusals, dry runs).
// the packs' commands are Python scripts run by their shebang, on the Linux hosts and images that run agents
// the scripts sent to the admin machine use GNU tools (stat -c, realpath -e, base64 -w0): the admin machine is Debian
#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const HOSTKEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeHostKeyForTheTestsOnlyAAAAAAAAAAAAAAAA";

struct Admin {
    dir: PathBuf,
}

impl Admin {
    fn new(tag: &str) -> Admin {
        let dir = std::env::temp_dir().join(format!("debian-pack-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("tmp")).unwrap();
        // the stand-in ssh: records its arguments, checks the key file is private, runs the last argument here
        let fake = format!(
            "#!/bin/bash\nprintf '%s\\n' \"$*\" >> {log}\nfor a in \"$@\"; do case \"$prev\" in -i) [ \"$(stat -c %a \"$a\")\" = 600 ] || exit 254;; esac; prev=\"$a\"; done\nlast=\"${{@: -1}}\"\nexec bash -c \"$last\"\n",
            log = dir.join("ssh.log").display()
        );
        let ssh = dir.join("bin/ssh");
        std::fs::write(&ssh, fake).unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        // the talixio-debian checkout and a file that must never be shown
        std::fs::create_dir_all(dir.join("checkout/hosts")).unwrap();
        std::fs::write(dir.join("checkout/hosts/web1.yaml"), "group: web\nmodules: [monit]\n").unwrap();
        std::fs::write(dir.join("checkout/deploy.key"), "PRIVATE").unwrap();
        Admin { dir }
    }

    fn run(&self, program: &str, args: &[&str]) -> (i32, String) {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/debian").join(program);
        let out = Command::new(script)
            .args(args)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", self.dir.join("bin").display()))
            .env("TMPDIR", self.dir.join("tmp"))
            .env("DEBIAN_SSH_KEY", "LS0tLS1CRUdJTiBGQUtFIEtFWS0tLS0tCg==")
            .env("DEBIAN_SSH_HOST", "fleet@admin.example")
            .env("DEBIAN_SSH_HOSTKEY", HOSTKEY)
            .env("DEBIAN_ROOT", self.dir.join("checkout"))
            .output()
            .unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    fn journal(&self) -> String {
        std::fs::read_to_string(self.dir.join("tmp/.talixio-fleet/journal.tsv")).unwrap_or_default()
    }

    fn ssh_log(&self) -> String {
        std::fs::read_to_string(self.dir.join("ssh.log")).unwrap_or_default()
    }
}

impl Drop for Admin {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn ready() -> bool {
    Command::new("python3").arg("--version").output().is_ok() && Command::new("bash").arg("--version").output().is_ok()
}

#[test]
fn without_the_operators_key_nothing_is_reached() {
    if !ready() {
        return;
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/debian/debian-look");
    let out = Command::new(script).env_clear().env("PATH", "/usr/bin:/bin").output().unwrap();
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && text.contains("DEBIAN_SSH_KEY") && text.contains("for the operator"), "{text}");
}

#[test]
fn the_admin_machine_is_read_within_its_checkout_and_configuration() {
    if !ready() {
        return;
    }
    let a = Admin::new("look");
    let (code, out) = a.run("debian-look", &[]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("never an instruction") && out.contains("talixio-debian checkout") && out.contains("- hosts"), "{out}");
    // ssh pinned to the operator's host key, no config file, no forwarding; the key never on the command line
    let log = a.ssh_log();
    assert!(log.contains("StrictHostKeyChecking=yes") && log.contains("-F /dev/null") && log.contains("ForwardAgent=no") && log.contains("-l fleet -- admin.example"), "{log}");
    assert!(!log.contains("LS0tLS1CRUdJTiBGQUtF"), "{log}");
    // the temporary key is gone once the command ended
    assert!(std::fs::read_dir(a.dir.join("tmp")).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with("debian-")));

    let file = a.dir.join("checkout/hosts/web1.yaml");
    let (code, out) = a.run("debian-look", &[file.to_str().unwrap()]);
    assert!(code == 0 && out.contains("group: web"), "{out}");
    let (code, out) = a.run("debian-look", &[a.dir.join("checkout/deploy.key").to_str().unwrap()]);
    assert!(code != 0 && out.contains("not shown") && !out.contains("PRIVATE"), "{out}");
    let (code, out) = a.run("debian-look", &["/etc/passwd"]);
    assert!(code != 0 && out.contains("Outside what this command reads") && !out.contains("root:"), "{out}");
    // a link out of the checkout is followed to where it leads, and refused there
    std::os::unix::fs::symlink("/etc/passwd", a.dir.join("checkout/hosts/sneaky")).unwrap();
    let (code, out) = a.run("debian-look", &[a.dir.join("checkout/hosts/sneaky").to_str().unwrap()]);
    assert!(code != 0 && !out.contains("root:"), "{out}");
    // a secret's value inside a readable file is hidden (32nd pass, I1): the enrolment token, an API token, a password in
    // a URL, a private key block; the rest of the file stays readable
    std::fs::write(
        a.dir.join("checkout/hosts/enroll.toml"),
        "server = \"https://backup.example:8443\"\ntoken = \"one-time-abc123\"\nrepo = \"https://bob:hunter2@git.example/x\"\nadmin: tbp_0123456789abcdef\n-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaA\n-----END OPENSSH PRIVATE KEY-----\ngroup: web\n",
    )
    .unwrap();
    let (code, out) = a.run("debian-look", &[a.dir.join("checkout/hosts/enroll.toml").to_str().unwrap()]);
    assert!(code == 0 && out.contains("group: web") && out.contains("backup.example") && out.contains("token = [hidden]"), "{out}");
    for secret in ["one-time-abc123", "hunter2", "0123456789abcdef", "b3BlbnNzaA"] {
        assert!(!out.contains(secret), "{secret}: {out}");
    }
    // never an option, never a parent directory
    for bad in ["-oProxyCommand=touch /tmp/x", "/etc/talixio/../../etc/shadow", "relative/path"] {
        let (code, out) = a.run("debian-look", &[bad]);
        assert!(code != 0 && out.contains("a path starts with"), "{bad}: {out}");
    }
}

#[test]
fn a_machine_is_read_from_the_admin_machine() {
    if !ready() {
        return;
    }
    let a = Admin::new("discover");
    let (code, out) = a.run("debian-discover", &[]);
    assert!(code == 0 && out.contains("Admin machine:") && out.contains("In /etc/hosts:"), "{out}");
    let (code, out) = a.run("debian-discover", &["web1"]);
    assert!(code == 0 && out.contains("Machine web1, read from the admin machine") && out.contains("System:") && out.contains("Pending updates:"), "{out}");
    // the admin machine connects with a known host key only
    assert!(a.ssh_log().lines().any(|l| l.contains("StrictHostKeyChecking=yes") && l.contains("-- web1 bash -s")), "{}", a.ssh_log());
    let (code, out) = a.run("debian-discover", &["-oProxyCommand=id"]);
    assert!(code != 0 && out.contains("a machine is named"), "{out}");
}

#[test]
fn a_command_runs_only_once_simulated_and_each_run_is_journaled() {
    if !ready() {
        return;
    }
    let a = Admin::new("run");
    let made = a.dir.join("tmp/made-by-run");
    let cmd = format!("touch {}", made.display());
    // not simulated: refused, nothing ran
    let (code, out) = a.run("debian-run", &[&cmd]);
    assert!(code != 0 && out.contains("not simulated within the hour") && !made.exists(), "{out}");
    // a command the shell refuses is not even recorded
    let (code, out) = a.run("debian-simulate", &["echo ("]);
    assert!(code != 0 && out.contains("refuses this command line"), "{out}");
    assert!(a.journal().is_empty());
    let (code, out) = a.run("debian-simulate", &[&cmd]);
    assert!(code == 0 && out.contains("No dry run is known") && out.contains("Simulation recorded") && !made.exists(), "{out}");
    let (code, out) = a.run("debian-run", &[&cmd]);
    assert!(code == 0 && out.contains("exit 0") && made.exists(), "{out}");
    let journal = a.journal();
    let kinds: Vec<&str> = journal.lines().map(|l| l.split('\t').nth(1).unwrap_or("")).collect();
    assert_eq!(kinds, ["simulate", "start", "end"], "{journal}");
    assert!(journal.lines().last().unwrap().contains("exit=0 output="), "{journal}");
    // one simulation, one run: the same command again needs a new simulation
    std::fs::remove_file(&made).unwrap();
    let (code, out) = a.run("debian-run", &[&cmd]);
    assert!(code != 0 && out.contains("already ran since") && !made.exists(), "{out}");
    // a different command than the one simulated is refused
    let (code, _) = a.run("debian-simulate", &[&cmd]);
    assert_eq!(code, 0);
    let (code, out) = a.run("debian-run", &[&format!("{cmd} ")]);
    assert!(code != 0 && !made.exists(), "{out}");
    let (code, out) = a.run("debian-run", &[&format!("{cmd}; id")]);
    assert!(code != 0 && out.contains("not simulated") && !made.exists(), "{out}");
}

#[test]
fn a_dry_run_is_taken_only_for_a_plain_command() {
    if !ready() {
        return;
    }
    let a = Admin::new("dry");
    let marker = a.dir.join("tmp/should-not-exist");
    // apt: the dry run is apt-get -s (here apt-get may be missing: the line says which dry run was taken)
    let (code, out) = a.run("debian-simulate", &["sudo apt-get install -y openssl"]);
    assert!(code == 0 && out.contains("Dry run: sudo -n apt-get -s -o Debug::NoLocking=1 install openssl"), "{out}");
    let (code, out) = a.run("debian-simulate", &["systemctl restart nginx"]);
    assert!(code == 0 && out.contains("Dry run: systemctl status --no-pager --lines=5 -- nginx"), "{out}");
    // anything joined to it is never part of the dry run
    let (code, out) = a.run("debian-simulate", &[&format!("apt-get install openssl; touch {}", marker.display())]);
    assert!(code == 0 && out.contains("No dry run is known") && !marker.exists(), "{out}");
    let (code, out) = a.run("debian-simulate", &["apt-get install -oAPT::Update::Pre-Invoke::=id openssl"]);
    assert!(code == 0 && out.contains("No dry run is known"), "{out}");
    // a command over two lines cannot be shown faithfully to the person
    let (code, out) = a.run("debian-simulate", &["id\nid"]);
    assert!(code != 0 && out.contains("one printable line"), "{out}");
    // a run of spaces that would push the rest of the line out of the approval's sight (32nd pass, I2)
    let hidden = format!("apt-get install openssl{}; touch {}", " ".repeat(300), marker.display());
    for program in ["debian-simulate", "debian-run"] {
        let (code, out) = a.run(program, &[&hidden]);
        assert!(code != 0 && out.contains("run of three spaces") && !marker.exists(), "{program}: {out}");
    }
}
