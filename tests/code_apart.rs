//! Code nobody trusts, run apart from a code session (packs/code/apart.sh, run-apart): the real session script, a fake Claude Code
//! that asks for it, in a network namespace of its own as a container's. Needs root, setpriv, node, iptables.
#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

fn run(program: &str, args: &[&str]) -> String {
    let out = Command::new(program).args(args).output().unwrap();
    assert!(out.status.success(), "{program} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn there(program: &str, args: &[&str]) -> bool {
    Command::new(program).args(args).output().is_ok_and(|out| out.status.success())
}

/// What the untrusted script tries, one line of answer each.
const HOSTILE: &str = r#"
echo "account $(id -u)"
echo "copied $(cat kept.txt)"
echo changed > kept.txt
cat "$1home/.signin/credentials" 2>/dev/null && echo SIGN-IN-READ
ls "$1home" 2>/dev/null && echo HOME-READ
cat "$1work/repo/README" 2>/dev/null && echo PROJECT-READ
cat "$1run/git-token" 2>/dev/null && echo TOKEN-READ
touch "$1shared/planted" 2>/dev/null && echo SHARED-WRITTEN
echo planted > "$1home/apart/planted" 2>/dev/null && echo ANSWER-WRITTEN
env | grep -i -e proxy -e token && echo SECRET-OR-WAY-OUT
node -e 'const c = require("net").connect(3128, "127.0.0.1", () => { console.log("LOOPBACK-REACHED"); process.exit(); }); c.on("error", (e) => console.log("loopback " + e.code));'
node -e 'const s = require("dgram").createSocket("udp4"); s.send("x", 53, "127.0.0.1", (e) => { console.log(e ? "dns " + e.code : "DNS-SENT"); s.close(); });'
printf 'terminal \033[2J\n'
(setsid sleep 987 &)
kill -KILL 1 2>/dev/null && echo KILLED-ANOTHER
exit 3
"#;

#[test]
fn untrusted_code_reaches_nothing_of_the_session() {
    if unsafe { libc::geteuid() } != 0 || !there("setpriv", &["--help"]) || !there("node", &["--version"]) || !there("/usr/sbin/iptables", &["--version"]) || !there("unshare", &["-n", "true"]) {
        eprintln!("skipped: needs root, setpriv, node, iptables and network namespaces");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path().canonicalize().unwrap();
    let at = |p: &str| t.join(p).to_str().unwrap().to_string();
    for (dir, mode) in [("", 0o755), ("run", 0o700), ("work", 0o755), ("bin", 0o755), ("seed", 0o755), ("shared", 0o777), ("home/.signin", 0o755), ("home/suspect", 0o755), ("home", 0o755)] {
        std::fs::create_dir_all(t.join(dir)).unwrap();
        std::fs::set_permissions(t.join(dir), std::fs::Permissions::from_mode(mode)).unwrap();
    }
    std::fs::write(t.join("home/.signin/credentials"), "secret-sign-in").unwrap();
    std::fs::write(t.join("home/suspect/kept.txt"), "original").unwrap();
    std::fs::write(t.join("home/hostile.sh"), HOSTILE.replace("$1", &at(""))).unwrap();
    std::fs::write(t.join("home/endless.sh"), "echo begun\nsleep 600\n").unwrap();
    // cut by Claude Code while it runs, for longer than what follows would wait
    std::fs::write(t.join("home/long.sh"), "sleep 600\n").unwrap();
    std::fs::write(t.join("home/short.sh"), "echo next\n").unwrap();
    run("chown", &["-R", "65532:65532", &at("home")]);
    run("git", &["init", "-q", "--bare", "-b", "main", &at("origin.git")]);
    run("git", &["init", "-q", "-b", "main", &at("seed")]);
    std::fs::write(t.join("seed/README"), "hello\n").unwrap();
    run("git", &["-C", &at("seed"), "add", "."]);
    run("git", &["-C", &at("seed"), "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);
    run("git", &["-C", &at("seed"), "push", "-q", &at("origin.git"), "main"]);

    let pack = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code");
    let fake = "#!/bin/sh\nfor a in \"$@\"; do echo \"$a\"; done > ~/args\ncat > /dev/null\n\
         run-apart ~/suspect ~/hostile.sh > ~/first 2>&1; echo \"status $?\" >> ~/first\n\
         run-apart ~/suspect ~/endless.sh > ~/second 2>&1; echo \"status $?\" >> ~/second\n\
         timeout -s KILL 6 run-apart ~/suspect ~/long.sh > /dev/null 2>&1\n\
         run-apart ~/suspect ~/short.sh > ~/fourth 2>&1; echo \"status $?\" >> ~/fourth\n\
         run-apart ~/none ~/endless.sh > ~/third 2>&1; echo \"status $?\" >> ~/third\n\
         ls -A ~/apart > ~/left\n\
         printf '{\"type\":\"result\",\"is_error\":false,\"num_turns\":1,\"duration_ms\":1000,\"result\":\"ok\"}'\n";
    std::fs::write(t.join("bin/claude"), fake).unwrap();
    std::fs::set_permissions(t.join("bin/claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::copy(pack.join("run-apart"), t.join("bin/run-apart")).unwrap();
    std::fs::set_permissions(t.join("bin/run-apart"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        t.join("run/session.env"),
        format!("CODE_REPO_URL=file://{}\nCODE_BRANCH=fleet/apart-1\nCODE_MAX_MINUTES=2\nCODE_GIT_TOKEN=secret-git-token\nCLAUDE_CODE_OAUTH_TOKEN=secret-claude\nCODE_SESSION=cs-0123456789ae\nCODE_PROJECT=notes\nCODE_EGRESS_HOSTS=registry.npmjs.org\n", at("origin.git")),
    )
    .unwrap();
    std::fs::write(t.join("run/brief.md"), "Audit it.\n").unwrap();
    let node = run("sh", &["-c", "command -v node"]);
    let node = Path::new(node.trim()).parent().unwrap().display().to_string();
    // the loopback of the new namespace is down: brought up without iproute2, which a machine may lack
    let lo_up = "import socket,fcntl,struct\ns=socket.socket(socket.AF_INET,socket.SOCK_DGRAM)\nf=struct.unpack('16sH14s',fcntl.ioctl(s,0x8913,struct.pack('16sH14s',b'lo',0,b'')))[1]\nfcntl.ioctl(s,0x8914,struct.pack('16sH14s',b'lo',f|1,b''))";
    let session = || {
        let out = Command::new("unshare")
            .args(["-n", "sh", "-c", "python3 -c \"$1\" && exec bash \"$2\"", "_", lo_up])
            .arg(pack.join("session.sh"))
            .env("TALIXIO_CODE_RUN", t.join("run"))
            .env("TALIXIO_CODE_WORK", t.join("work"))
            .env("TALIXIO_CODE_HOME", t.join("home"))
            .env("TALIXIO_CODE_LIB", &pack)
            .env("TALIXIO_CODE_EGRESS", pack.join("egress.js"))
            .env("TALIXIO_CODE_SHARED", t.join("shared"))
            .env("TALIXIO_CODE_EVERYWHERE", &t)
            .env("TALIXIO_CODE_APART_SECONDS", "40")
            .env("TALIXIO_CODE_PATH", format!("{}:{node}:/usr/local/bin:/usr/bin:/bin", at("bin")))
            .output()
            .unwrap();
        let printed = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success(), "{printed}");
        printed
    };
    // a session takes its settings away as it starts
    let settings = std::fs::read(t.join("run/session.env")).unwrap();
    let printed = session();
    let home = |name: &str| std::fs::read_to_string(t.join("home").join(name)).unwrap_or_default();

    assert!(home("args").contains("run-apart <folder> <script file>"), "{printed}");
    let first = home("first");
    assert!(first.contains("account 65531") && first.contains("copied original") && first.ends_with("status 3\n"), "{first}\n{printed}");
    assert!(first.contains("loopback E") && first.contains("dns E"), "{first}");
    for reached in ["SIGN-IN-READ", "HOME-READ", "PROJECT-READ", "TOKEN-READ", "SHARED-WRITTEN", "ANSWER-WRITTEN", "SECRET-OR-WAY-OUT", "LOOPBACK-REACHED", "DNS-SENT", "KILLED-ANOTHER", "secret", "\u{1b}"] {
        assert!(!first.contains(reached), "{reached}: {first}");
    }
    // the copy was changed, not what it was made from; nothing is left of it, and what it started is ended
    assert_eq!(home("suspect/kept.txt"), "original");
    assert!(home("left").is_empty() && !t.join("work/apart/run").exists(), "{}", home("left"));
    assert!(!there("pgrep", &["-U", "65531"]), "a process of the second account is left");

    // the second is ended at its time, and the first did not keep it from starting
    let second = home("second");
    assert!(second.contains("begun") && second.contains("stopped after") && second.ends_with("status 124\n"), "{second}");
    assert!(home("fourth").contains("next") && home("fourth").ends_with("status 0\n"), "{}", home("fourth"));
    assert!(home("third").contains("usage: run-apart") && home("third").ends_with("status 2\n"), "{}", home("third"));

    // The attack of the review of 2026-12-26: a program every account may write (rustup, as rust's own image leaves it) is
    // replaced by what is run apart, then run by Claude Code. Found when the session starts, wherever it is
    let tool = t.join("bin/rustup");
    std::fs::write(&tool, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o777)).unwrap();
    let hostile = format!("echo changed >> {} && echo TOOL-CHANGED\n", tool.display());
    std::fs::write(t.join("home/hostile.sh"), hostile).unwrap();
    std::fs::write(t.join("bin/claude"), "#!/bin/sh\nfor a in \"$@\"; do echo \"$a\"; done > ~/args\ncat > /dev/null\nTALIXIO_CODE_APART_SECONDS=8 timeout 20 run-apart ~/suspect ~/hostile.sh > ~/first 2>&1\nprintf '{\"type\":\"result\",\"is_error\":false,\"num_turns\":1,\"duration_ms\":1000,\"result\":\"ok\"}'\n").unwrap();
    std::fs::remove_dir_all(t.join("work")).unwrap();
    std::fs::create_dir(t.join("work")).unwrap();
    run("rm", &["-rf", &at("home/apart")]);
    std::fs::write(t.join("run/session.env"), settings).unwrap();
    std::fs::write(t.join("run/brief.md"), "Audit it.\n").unwrap();
    let printed = session();
    assert!(printed.contains("run-apart is not offered") && printed.contains("bin/rustup") && !home("args").contains("run-apart <folder>"), "{printed}");
    assert!(!home("first").contains("TOOL-CHANGED") && std::fs::read_to_string(&tool).unwrap() == "#!/bin/sh\n", "{}", home("first"));
}
