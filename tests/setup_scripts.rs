//! The setup scripts of scripts/setup (fleet-master.sh, fleet-sessions-host.sh, fleet-secrets.sh,
//! fleet-check.sh): they parse, and the version the master script asks for exists in this tree.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

#[test]
fn the_setup_scripts_parse_and_ask_for_a_version_that_exists() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/setup");
    for name in ["fleet-master.sh", "fleet-sessions-host.sh", "fleet-secrets.sh", "fleet-check.sh", "fleet-measure.sh"] {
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
    for name in ["fleet-master.sh", "fleet-sessions-host.sh", "fleet-secrets.sh", "fleet-check.sh", "fleet-measure.sh"] {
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
    for name in ["code", "assistant", "watch", "oversight", "publish", "infra", "prospect", "staffing", "debian"] {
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
