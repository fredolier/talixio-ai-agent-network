//! The `code` pack reaching the sessions' machine through another host (CODE_SSH_HOST `target,hop`, CODE_SSH_HOSTKEY
//! `key,hopkey`): the ssh configuration it writes goes through the hop, checks both host keys, and the hop itself
//! is reached directly; malformed chains are refused before anything connects.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

const KEY1: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGzeK607A0ZVcON+DfjzwE/MbYisR+tcymjiXJcAEO3D";
const KEY2: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIBk0o9nRbQXr4bF3Uq7cY1ZsWm8d0Jt2pLhVx6eKa9Nf";

/// A fake docker that keeps the ssh configuration and known hosts the pack wrote (it finds them through the
/// ssh wrapper first on PATH), then answers like a Docker that is up.
fn run(dir: &Path, host: &str, hostkey: &str) -> (bool, String) {
    let script = format!(
        r#"#!/bin/bash
cfg="$(sed -n 's/^exec \/usr\/bin\/ssh -F \(.*\) "\$@"$/\1/p' "$(command -v ssh)")"
cp "$cfg" {out}/ssh_config; cp "$(dirname "$cfg")/known" {out}/known; echo "$DOCKER_HOST" > {out}/docker_host
case "$1" in version) echo 27.0 ;; *) ;; esac
"#,
        out = dir.display()
    );
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::write(dir.join("bin/docker"), script).unwrap();
    std::fs::set_permissions(dir.join("bin/docker"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/code-status"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TALIXIO_CODE_DOCKER", dir.join("bin/docker"))
        .env("TMPDIR", dir)
        .env("TALIXIO_AGENT", "/opt/talixio-agent")
        .env("CODE_SSH_KEY", "a2V5Cg==")
        .env("CODE_SSH_HOST", host)
        .env("CODE_SSH_HOSTKEY", hostkey)
        .output()
        .unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn the_sessions_machine_is_reached_through_the_hop_with_both_host_keys_checked() {
    if Command::new("bash").arg("--version").output().is_err() || Command::new("ssh").arg("-V").output().is_err() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let (_, said) = run(t.path(), "fleet@10.10.20.10,fleet-jump@217.20.121.125:2201", &format!("{KEY1},{KEY2}"));
    let cfg = std::fs::read_to_string(t.path().join("ssh_config"))
        .unwrap_or_else(|e| panic!("the pack wrote no ssh configuration ({e}); it said:\n{said}"));
    // the hop comes first, under its own name, reached directly; every other host goes through it
    let hop = cfg.find("Host talixio-code-hop").expect(&cfg);
    let all = cfg.find("Host *").expect(&cfg);
    assert!(hop < all, "{cfg}");
    let hop_block = &cfg[hop..all];
    for want in ["HostName 217.20.121.125", "User fleet-jump", "Port 2201", "ProxyJump none"] {
        assert!(hop_block.contains(want), "{want} missing:\n{cfg}");
    }
    let rest = &cfg[all..];
    for want in ["ProxyJump talixio-code-hop", "StrictHostKeyChecking yes", "GlobalKnownHostsFile /dev/null", "ClearAllForwardings yes", "ForwardAgent no"] {
        assert!(rest.contains(want), "{want} missing:\n{cfg}");
    }
    let known = std::fs::read_to_string(t.path().join("known")).unwrap();
    assert_eq!(known, format!("10.10.20.10 {KEY1}\n[217.20.121.125]:2201 {KEY2}\n"));
    assert_eq!(std::fs::read_to_string(t.path().join("docker_host")).unwrap().trim(), "ssh://fleet@10.10.20.10:22");

    // without a hop: no ProxyJump at all, as before
    let t = tempfile::tempdir().unwrap();
    let (ok, out) = run(t.path(), "fleet@203.0.113.7", KEY1);
    assert!(ok, "{out}");
    let cfg = std::fs::read_to_string(t.path().join("ssh_config")).unwrap();
    assert!(!cfg.contains("ProxyJump") && !cfg.contains("talixio-code-hop"), "{cfg}");
}

#[test]
fn a_malformed_chain_is_refused_before_anything_connects() {
    if Command::new("bash").arg("--version").output().is_err() {
        return;
    }
    for (host, key, why) in [
        ("fleet@10.10.20.10,fleet-jump@217.20.121.125", KEY1.to_string(), "a hop without its host key"),
        ("fleet@10.10.20.10", format!("{KEY1},{KEY2}"), "two keys without a hop"),
        ("fleet@10.10.20.10,fleet-jump@h;id", format!("{KEY1},{KEY2}"), "a hop that is not user@host"),
        ("fleet@10.10.20.10,-oProxyCommand=x", format!("{KEY1},{KEY2}"), "an ssh option as the hop"),
        ("fleet@10.10.20.10,fleet-jump@217.20.121.125", format!("{KEY1},not-a-key"), "a bad second key"),
    ] {
        let t = tempfile::tempdir().unwrap();
        let (ok, out) = run(t.path(), host, &key);
        assert!(!ok && !t.path().join("ssh_config").exists(), "accepted {why}: {out}");
    }
}
