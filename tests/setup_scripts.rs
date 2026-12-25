//! The setup scripts of scripts/setup (fleet-master.sh, fleet-sessions-host.sh, fleet-secrets.sh,
//! fleet-check.sh, fleet-measure.sh, fleet-admin-host.sh, fleet-install.sh): they parse, and the version the master
//! script asks for exists in this tree.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

#[test]
fn the_setup_scripts_parse_and_ask_for_a_version_that_exists() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/setup");
    for name in ["fleet-master.sh", "fleet-sessions-host.sh", "fleet-secrets.sh", "fleet-check.sh", "fleet-measure.sh", "fleet-admin-host.sh", "fleet-jump-host.sh", "fleet-install.sh", "fleet-update.sh", "fleet-auto.sh"] {
        let out = Command::new("bash").arg("-n").arg(dir.join(name)).output().unwrap();
        assert!(out.status.success(), "{name}: {}", String::from_utf8_lossy(&out.stderr));
    }
    let master = std::fs::read_to_string(dir.join("fleet-master.sh")).unwrap();
    let need = master.lines().find_map(|l| l.strip_prefix("NEED=\"")).and_then(|l| l.split('"').next()).expect("NEED in fleet-master.sh");
    let parse = |v: &str| v.split('.').map(|n| n.parse::<u32>().unwrap()).collect::<Vec<_>>();
    assert!(parse(need) <= parse(env!("CARGO_PKG_VERSION")), "fleet-master.sh asks for {need}, this tree is {}", env!("CARGO_PKG_VERSION"));
    // every pack the master script installs is embedded in the executable
    let packs = master.lines().find_map(|l| l.strip_prefix("PACKS=(")).and_then(|l| l.split(')').next()).expect("PACKS");
    let embedded = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/pack.rs")).unwrap();
    for p in packs.split_whitespace() {
        assert!(embedded.contains(&format!("\"../packs/{p}/pack.toml\"")), "pack {p} is not embedded");
    }
    // under `set -o pipefail`, a reader that stops early (awk's `exit`, `head`) kills the writer with SIGPIPE and the
    // whole script with it (fleet-sessions-host.sh stopped on `sshd -T | awk '... exit'` in the CI rehearsal)
    for name in ["fleet-master.sh", "fleet-sessions-host.sh", "fleet-secrets.sh", "fleet-check.sh", "fleet-measure.sh", "fleet-admin-host.sh", "fleet-jump-host.sh", "fleet-install.sh", "fleet-update.sh", "fleet-auto.sh"] {
        let text = std::fs::read_to_string(dir.join(name)).unwrap();
        for line in text.lines().filter(|l| l.contains("$(") && l.contains('|')) {
            assert!(!line.contains("exit }") && !line.contains("| head"), "{name}: a reader that stops early under pipefail: {line}");
        }
    }
    // ssh joins its arguments into one remote command line: a word with a space must be quoted for the remote shell
    // (fleet-check.sh's `docker info --format '{{.ServerVersion}} {{.MemTotal}} {{.NCPU}}'` broke into three words)
    let check = std::fs::read_to_string(dir.join("fleet-check.sh")).unwrap();
    for line in check.lines().filter(|l| l.contains("run(*base")) {
        for word in line.split('"').skip(1).step_by(2) {
            assert!(!word.contains(' ') || word.starts_with('\''), "fleet-check.sh: an argument with a space sent over ssh unquoted: {word}");
        }
    }
    // fleet-check.sh checks the packs fleet-master.sh installs
    for p in packs.split_whitespace() {
        assert!(check.contains(&format!("\"{p}\"")), "fleet-check.sh does not check the pack {p}");
    }
    // and the packs of the person's agent team are all installed (the infra pack was left out when it came after the script)
    for name in ["code", "assistant", "watch", "oversight", "publish", "infra", "prospect", "staffing", "debian", "park"] {
        assert!(packs.split_whitespace().any(|p| p == name), "fleet-master.sh does not install the pack {name}");
    }
    // the python parts of the two scripts that call the master's API compile
    for name in ["fleet-secrets.sh", "fleet-check.sh"] {
        let text = std::fs::read_to_string(dir.join(name)).unwrap();
        let py = text.split("<<'PY'\n").nth(1).and_then(|t| t.split("\nPY\n").next()).expect("embedded python");
        let out = Command::new("python3").args(["-I", "-c", "import sys; compile(sys.stdin.read(), 'x', 'exec')"]).stdin(std::process::Stdio::piped()).spawn().and_then(|mut c| {
            use std::io::Write;
            c.stdin.take().unwrap().write_all(py.as_bytes())?;
            c.wait_with_output()
        });
        if let Ok(out) = out {
            assert!(out.status.success(), "{name}: {}", String::from_utf8_lossy(&out.stderr));
        }
    }
}

#[test]
fn the_one_command_installation_carries_every_script_and_keeps_secrets_off_command_lines() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/setup");
    let install = std::fs::read_to_string(dir.join("fleet-install.sh")).unwrap();
    // it copies every file of scripts/setup to the machines (a script added later and forgotten would be missing there)
    let list = install.lines().find_map(|l| l.strip_prefix("SCRIPTS=(")).and_then(|l| l.split(')').next()).expect("SCRIPTS");
    for entry in std::fs::read_dir(&dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name != "fleet-install.sh" {
            assert!(list.split_whitespace().any(|s| s == name), "fleet-install.sh does not carry {name}");
        }
    }
    // the tokens reach the master on standard input, never in an ssh command line (ps would show them)
    for line in install.lines().filter(|l| l.contains("on \"$master\"") || l.contains("ssh ")) {
        assert!(!line.contains("$git_token") && !line.contains("$claude_token"), "a token on a command line: {line}");
    }
    // the merge of fleet.env compiles, and writes the file 0600 through a temporary file
    let merge = install.split("MERGE='\n").nth(1).and_then(|t| t.split("\n'\n").next()).expect("MERGE");
    assert!(merge.contains("0o600") && merge.contains("os.replace"), "fleet.env must be written 0600, atomically");
    if let Ok(mut c) = Command::new("python3").args(["-I", "-c", "import sys; compile(sys.stdin.read(), 'x', 'exec')"]).stdin(std::process::Stdio::piped()).spawn() {
        use std::io::Write;
        c.stdin.take().unwrap().write_all(merge.as_bytes()).unwrap();
        assert!(c.wait().unwrap().success(), "fleet-install.sh: the merge of fleet.env does not compile");
    }
    // the admin machine's sudo rules refuse what would give a shell, and its arguments are checked
    let admin = std::fs::read_to_string(dir.join("fleet-admin-host.sh")).unwrap();
    for word in ["bash|sh|", "visudo -cqf", "passwd -l", "no-port-forwarding"] {
        assert!(admin.contains(word), "fleet-admin-host.sh lost: {word}");
    }
    for (args, why) in [
        (vec!["not-a-key"], "a key that is not ed25519"),
        (vec!["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGzeK607A0ZVcON+DfjzwE/MbYisR+tcymjiXJcAEO3D x", "--sudo", "/bin/bash"], "a shell in sudo"),
        (vec!["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGzeK607A0ZVcON+DfjzwE/MbYisR+tcymjiXJcAEO3D x", "--from", "1.2.3.4;id"], "a bad --from"),
    ] {
        // refused before anything changes: as a normal account it stops on root first, so only check when root
        let out = Command::new("bash").arg(dir.join("fleet-admin-host.sh")).args(&args).output().unwrap();
        assert!(!out.status.success(), "fleet-admin-host.sh accepted {why}");
    }
    // the jump host's account opens ssh to the sessions' machine and nothing else, and never logs in
    let jump = std::fs::read_to_string(dir.join("fleet-jump-host.sh")).unwrap();
    for word in ["restrict,port-forwarding,permitopen=", "permitlisten=\\\"localhost:1\\\"", "nologin", "passwd -l", "allowusers", "allowtcpforwarding"] {
        assert!(jump.contains(word), "fleet-jump-host.sh lost: {word}");
    }
    assert!(!jump.contains("sshd_config.d"), "fleet-jump-host.sh must leave the ssh server's configuration alone");
    // the sessions' machine's ssh file is read before the rest: it must not loosen root's rule (U3), and checks AllowUsers
    let sessions = std::fs::read_to_string(dir.join("fleet-sessions-host.sh")).unwrap();
    let conf = sessions.split("50-fleet.conf <<'CONF'\n").nth(1).and_then(|t| t.split("\nCONF").next()).expect("50-fleet.conf");
    assert!(!conf.contains("PermitRootLogin") && conf.contains("PasswordAuthentication no"), "{conf}");
    assert!(sessions.contains("allowusers"), "fleet-sessions-host.sh must check AllowUsers");
    for (args, why) in [
        (vec!["not-a-key", "--to", "10.10.20.10"], "a key that is not ed25519"),
        (vec!["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGzeK607A0ZVcON+DfjzwE/MbYisR+tcymjiXJcAEO3D x", "--to", "10.10.20.10\",x"], "a quote in --to"),
        (vec!["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGzeK607A0ZVcON+DfjzwE/MbYisR+tcymjiXJcAEO3D x", "--to", "10.10.20.10", "--to", "10.10.20.11\",x"], "a quote in a second --to"),
        (vec!["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGzeK607A0ZVcON+DfjzwE/MbYisR+tcymjiXJcAEO3D x", "--account", "root", "--to", "10.10.20.10"], "another account than fleet-..."),
        (vec!["--revoke", "--account", "root"], "revoking another account than fleet-..."),
        (vec!["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGzeK607A0ZVcON+DfjzwE/MbYisR+tcymjiXJcAEO3D x"], "no --to"),
        (vec!["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGzeK607A0ZVcON+DfjzwE/MbYisR+tcymjiXJcAEO3D x", "--to", "h", "--from", "1.2.3.4\""], "a quote in --from"),
    ] {
        let out = Command::new("bash").arg(dir.join("fleet-jump-host.sh")).args(&args).output().unwrap();
        assert!(!out.status.success(), "fleet-jump-host.sh accepted {why}");
    }
    for (args, why) in [
        (vec!["--master", "root@1.2.3.4;id", "--sessions", "root@h"], "a master that is not user@address"),
        (vec!["--master", "root@h", "--sessions", "root@h", "--admin-root", "../x"], "a relative checkout path"),
        (vec!["--master", "root@h", "--sessions", "root@h", "--from", "$(id)"], "a bad --from"),
        (vec!["--master", "root@h", "--sessions", "root@h", "--jump", "root@h;id"], "a bad --jump"),
        (vec!["--master", "root@h", "--sessions", "root@h", "--sessions-jump", "root@h id"], "a bad --sessions-jump"),
    ] {
        let out = Command::new("bash").arg(dir.join("fleet-install.sh")).args(&args).output().unwrap();
        assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("STOP"), "fleet-install.sh accepted {why}");
    }
}

#[test]
fn a_private_repository_is_read_with_a_token_that_stays_off_command_lines_and_off_redirects() {
    // 0.55.0 (decision 74, 34th pass T1-T3): TALIXIO_GITHUB_TOKEN, a read-only token, for a private repository
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for name in ["scripts/install.sh", "scripts/setup/fleet-master.sh", "scripts/setup/fleet-install.sh", "scripts/setup/fleet-update.sh"] {
        let text = std::fs::read_to_string(root.join(name)).unwrap();
        assert!(text.contains("TALIXIO_GITHUB_TOKEN"), "{name} does not read a private repository");
        for line in text.lines().filter(|l| !l.trim_start().starts_with('#')) {
            // the header goes from a 0600 file (curl -H @file) or git's environment, never as an argument ps would show
            assert!(!(line.contains("curl") && line.contains("Authorization")), "{name}: a token on curl's command line: {line}");
            assert!(!line.contains("--location-trusted"), "{name}: the token would follow a redirect: {line}");
            assert!(!line.contains("git -c") || !line.contains("TOKEN"), "{name}: a token on git's command line: {line}");
            assert!(!line.contains("x-access-token:$") || line.contains("printf"), "{name}: a token inside an address: {line}");
        }
    }
    // install.sh follows the API's redirect itself, without the token, and gives the token to api.github.com only
    let install = std::fs::read_to_string(root.join("scripts/install.sh")).unwrap();
    assert!(install.contains("%{redirect_url}") && install.contains(r#""$API/repos/"*) ;;"#));
    let follow = install.lines().find(|l| l.contains(r#"-o "$2" "$loc""#)).expect("the redirect is followed");
    assert!(!follow.contains("auth"), "the storage would receive the token: {follow}");
    // fleet-install.sh hands it to the master on standard input, and sudo keeps it
    let one = std::fs::read_to_string(root.join("scripts/setup/fleet-install.sh")).unwrap();
    assert!(one.contains(r#"printf '%s\n' "${TALIXIO_GITHUB_TOKEN:-}" | on "$master""#) && one.contains("--preserve-env=TALIXIO_GITHUB_TOKEN"));
}

#[test]
fn a_public_key_is_checked_whole_before_it_is_quoted_and_revoking_ends_every_connection() {
    // 36th pass, V3: a key read from the master is put between quotes in root's commands on the other machines;
    // a comment with a quote or a tab would end the quoting. V2: on OpenSSH 9.8 and later, a connection's process
    // is `sshd-session`, so `pkill -x sshd` left the revoked account's connections open.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/setup");
    let strict = r"[A-Za-z0-9+/=]{60,}(\ [A-Za-z0-9@._-]+)?$";
    let install = std::fs::read_to_string(dir.join("fleet-install.sh")).unwrap();
    assert!(install.contains(strict) && install.contains(r#"[[ "$pub" =~ $keyline ]]"#) && install.contains(r#"[[ "$dpub" =~ $keyline ]]"#));
    for name in ["fleet-sessions-host.sh", "fleet-jump-host.sh", "fleet-admin-host.sh"] {
        let text = std::fs::read_to_string(dir.join(name)).unwrap();
        assert!(text.contains(strict) && !text.contains(r"(\ [^\ ]+)?$"), "{name}: the key's comment is not checked by its characters");
        assert!(!text.contains("-x sshd"), "{name}: pkill -x sshd misses sshd-session");
    }
    let master = std::fs::read_to_string(dir.join("fleet-master.sh")).unwrap();
    assert!(master.contains(r#"trap 'rm -f "$SETUP/github-auth"' EXIT"#), "the read token stays on the master's disk");
    // the pattern itself: a plain key passes, one with a quote or a command in its comment does not
    let key = format!("ssh-ed25519 {} fleet-code@ct-9801", "A".repeat(68));
    for (line, ok) in [(key.clone(), true), (format!("{key}';id;'"), false), (format!("{key}\tx"), false)] {
        let out = Command::new("bash").args(["-c", &format!(r#"re='^ssh-ed25519\ {strict}'; [[ "$1" =~ $re ]]"#), "_", &line]).status().unwrap();
        assert_eq!(out.success(), ok, "{line:?}");
    }
}

/// Runs a script of `scripts/setup` as root, on a master whose service account put a link to a file of root's in place
/// of its own token; returns what the script printed and what the master's address received.
fn with_a_linked_token(script: &str) -> Option<(String, String)> {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } != 0 || !Command::new("id").arg("nobody").output().is_ok_and(|o| o.status.success()) {
        eprintln!("skipped: needs root and an account nobody");
        return None;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (setup, state) = (tmp.path().join("setup"), tmp.path().join("state"));
    std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir(&setup).unwrap();
    std::fs::create_dir(&state).unwrap();
    for (name, text) in [("fleet.env", ""), ("fleet-code", "key"), ("root-only", "words-only-root-reads")] {
        std::fs::write(setup.join(name), text).unwrap();
        std::fs::set_permissions(setup.join(name), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    std::os::unix::fs::symlink(setup.join("root-only"), state.join("api-token")).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let heard = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let kept = heard.clone();
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for mut stream in listener.incoming().flatten() {
            let mut buffer = [0u8; 4096];
            let n = stream.read(&mut buffer).unwrap_or(0);
            kept.lock().unwrap().push_str(&String::from_utf8_lossy(&buffer[..n]));
            let _ = stream.write_all(b"HTTP/1.1 401 X\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
        }
    });
    let out = Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/setup").join(script))
        .args(["--after-update", "/dev/null"].iter().filter(|_| script == "fleet-secrets.sh"))
        .envs([("FLEET_SETUP", setup.to_str().unwrap()), ("FLEET_STATE", state.to_str().unwrap()), ("FLEET_URL", &url), ("FLEET_ACCOUNT", "nobody"), ("FLEET_EXE", "/bin/true")])
        .env("no_proxy", "127.0.0.1")
        .output()
        .unwrap();
    let heard = heard.lock().unwrap().clone();
    Some((format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)), heard))
}

#[test]
fn a_link_in_place_of_the_masters_token_does_not_have_root_read_its_own_files() {
    // the attack (39th pass X2, closed by the 42nd): the service's account owns the folder that root's scripts read
    if let Some((printed, heard)) = with_a_linked_token("fleet-secrets.sh") {
        assert!(printed.contains("STOP: no ") && printed.contains("api-token") && heard.is_empty(), "{printed}\n{heard}");
    }
    if let Some((printed, heard)) = with_a_linked_token("fleet-check.sh") {
        assert!(!heard.contains("words-only-root-reads") && !printed.contains("words-only-root-reads") && heard.contains("/api/health"), "{printed}\n{heard}");
    }
}

/// The rules of a project (`|email=…`, `|max=2`) follow its address: they are not part of the repository's name.
#[test]
fn a_project_with_rules_is_looked_up_by_its_address_alone() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("fleet.env"), "CODE_GIT_TOKEN=github.com=t;gitlab.com=l\nCODE_PROJECTS=cards=https://gitlab.com/g/cards|companion;far=https://git.example.org/a/b;demo=https://github.com/owner/demo|email=1+owner@users.noreply.github.com|max=2;plain=https://github.com/owner/plain.git\n").unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for mut stream in listener.incoming().flatten() {
            let mut buffer = [0u8; 4096];
            let n = stream.read(&mut buffer).unwrap_or(0);
            let asked = String::from_utf8_lossy(&buffer[..n]).split(' ').nth(1).unwrap_or("").to_string();
            let (status, body) = match asked.as_str() {
                "/repos/owner/demo" | "/repos/owner/plain" => ("200 OK", r#"{"default_branch":"main","permissions":{"push":true}}"#),
                "/repos/owner/demo/branches/main" | "/repos/owner/plain/branches/main" => ("200 OK", r#"{"protected":true}"#),
                "/api/v4/projects/g%2Fcards" if String::from_utf8_lossy(&buffer[..n]).contains("Bearer l\r\n") => ("200 OK", r#"{"default_branch":"main"}"#),
                "/api/v4/projects/g%2Fcards/repository/branches/main" => ("200 OK", r#"{"protected":true,"can_push":true}"#),
                _ => ("404 X", "{}"),
            };
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    let out = Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/setup/fleet-check.sh"))
        .envs([("FLEET_SETUP", tmp.path().to_str().unwrap()), ("FLEET_STATE", tmp.path().to_str().unwrap()), ("FLEET_URL", &url), ("FLEET_GITHUB_API", &url), ("FLEET_GITLAB_API", &url), ("FLEET_EXE", "/bin/true")])
        .env("no_proxy", "127.0.0.1")
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&out.stdout);
    // each forge with its own token; one that could push to the main branch is said
    assert!(printed.contains("ok   cards: the git token reads its GitLab project") && printed.contains("ok   cards: main is protected"), "{printed}");
    assert!(!printed.contains("ok   cards: the token cannot push to main") && !printed.contains("ok   far:") && printed.contains("far: a git token is given for it"), "{printed}");
    for project in ["demo", "plain"] {
        assert!(printed.contains(&format!("ok   {project}: the git token reads owner/{project}\n")), "{printed}");
        assert!(printed.contains(&format!("ok   {project}: main is protected")), "{printed}");
    }
}
