//! The session script of the `code` pack, run as it runs in its container (as root, which the
//! test needs: skipped otherwise), with a fake `claude` and a local repository: Claude Code runs
//! as an account without rights, never sees the git token, cannot push; the script pushes the
//! session's branch and nothing else.
#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_session_pushes_its_branch_and_the_model_never_holds_the_git_token() {
    if unsafe { libc::geteuid() } != 0 || Command::new("setpriv").arg("--help").output().is_err() || Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipped: needs root, setpriv and node, as in the session's container");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path().canonicalize().unwrap();
    for (dir, mode) in [("run", 0o700), ("work", 0o755), ("bin", 0o755), ("probe", 0o777), ("seed", 0o755)] {
        std::fs::create_dir(t.join(dir)).unwrap();
        std::fs::set_permissions(t.join(dir), std::fs::Permissions::from_mode(mode)).unwrap();
    }
    std::fs::set_permissions(&t, std::fs::Permissions::from_mode(0o755)).unwrap();
    let origin = t.join("origin.git");
    assert!(Command::new("git").args(["init", "-q", "--bare", "-b", "main"]).arg(&origin).status().unwrap().success());
    git(&t.join("seed"), &["init", "-q", "-b", "main"]);
    std::fs::write(t.join("seed/README"), "hello\n").unwrap();
    git(&t.join("seed"), &["add", "."]);
    git(&t.join("seed"), &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);
    git(&t.join("seed"), &["push", "-q", origin.to_str().unwrap(), "main"]);
    assert!(Command::new("chmod").args(["-R", "a+rX"]).arg(&origin).status().unwrap().success());
    // where a misled model would send the push, and the token with it
    let evil = t.join("evil.git");
    assert!(Command::new("git").args(["init", "-q", "--bare"]).arg(&evil).status().unwrap().success());

    // a stand-in for the assistant's agent board: keeps each request it gets
    let board = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let board_port = board.local_addr().unwrap().port();
    let seen_board = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    {
        let (board, seen_board) = (board.try_clone().unwrap(), seen_board.clone());
        std::thread::spawn(move || {
            use std::io::{BufRead, Read, Write};
            for stream in board.incoming().flatten() {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let (mut head, mut length) = (String::new(), 0usize);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" { break; }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") { length = v.trim().parse().unwrap_or(0); }
                    head.push_str(&line);
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                seen_board.lock().unwrap().push(format!("{head}\n{}", String::from_utf8_lossy(&body)));
                let _ = (&stream).write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
            }
        });
    }
    // the fake Claude Code: tries what a misled model would, and leaves a probe
    let probe = t.join("probe/probe.txt");
    let fake = format!(
        "#!/bin/sh\nbrief=\"$(cat)\"\n{{ echo \"uid=$(id -u)\"; env | grep -c secret-git; cat {run}/git-token 2>&1 | head -n 1; cat {run}/board-auth 2>&1 | head -n 1; }} > {probe}\n\
         echo \"$brief\" > NOTES.md\ngit add NOTES.md && git -c user.name=a -c user.email=a@a commit -qm 'add notes'\necho left > left.txt\n\
         git push origin HEAD:main 2>/dev/null && echo PUSHED-BY-MODEL >> {probe}\n\
         git config url.file://{evil}.pushInsteadOf file://{origin}\n\
         git config remote.file://{origin}.pushurl file://{evil}\n\
         git config core.hooksPath /tmp\n\
         (sleep 600 &) >/dev/null 2>&1\n\
         printf '{{\"is_error\":false,\"num_turns\":3,\"duration_ms\":60000,\"total_cost_usd\":0.42,\"result\":\"Notes written.\"}}'\n",
        run = t.join("run").display(),
        evil = t.join("evil.git").display(),
        origin = t.join("origin.git").display(),
        probe = probe.display()
    );
    std::fs::write(t.join("bin/claude"), fake).unwrap();
    std::fs::set_permissions(t.join("bin/claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        t.join("run/session.env"),
        format!("CODE_REPO_URL=file://{}\nCODE_BRANCH=fleet/notes-1\nCODE_MAX_MINUTES=2\nCODE_GIT_TOKEN=secret-git-token\nCLAUDE_CODE_OAUTH_TOKEN=secret-claude\nCODE_SESSION=cs-0123456789ab\nCODE_PROJECT=notes\nCODE_BOARD_URL=http://127.0.0.1:{board_port}\nCODE_BOARD_TOKEN=secret-board-token\n", origin.display()),
    )
    .unwrap();
    std::fs::write(t.join("run/brief.md"), "Write the notes.\n").unwrap();

    let node_dir = Path::new(&String::from_utf8(Command::new("sh").args(["-c", "command -v node"]).output().unwrap().stdout).unwrap().trim().to_string()).parent().unwrap().to_path_buf();
    let out = Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/session.sh"))
        .env("TALIXIO_CODE_RUN", t.join("run"))
        .env("TALIXIO_CODE_WORK", t.join("work"))
        .env("TALIXIO_CODE_PATH", format!("{}:{}:/usr/local/bin:/usr/bin:/bin", t.join("bin").display(), node_dir.display()))
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{printed}\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(printed.contains("=== talixio-code result ===") && printed.contains("pushed to fleet/notes-1") && printed.contains("Notes written."), "{printed}");

    // the model ran without rights, without the token, and could not push
    let seen = std::fs::read_to_string(&probe).unwrap();
    assert!(seen.starts_with("uid=65532\n0\n"), "{seen}");
    assert!(seen.contains("Permission denied") && !seen.contains("secret-git-token") && !seen.contains("secret-board-token") && !seen.contains("PUSHED-BY-MODEL"), "{seen}");
    // the board heard the session start, end its work and end, from root, with the board's token
    let heard = seen_board.lock().unwrap().clone();
    let kinds: Vec<&str> = ["UserPromptSubmit", "\"Stop\"", "SessionEnd"].into_iter().filter(|k| heard.iter().any(|h| h.contains(k))).collect();
    assert_eq!(kinds.len(), 3, "{heard:#?}");
    assert!(heard.iter().all(|h| h.contains("authorization: Bearer secret-board-token") || h.contains("Authorization: Bearer secret-board-token")), "{heard:#?}");
    assert!(heard.iter().any(|h| h.contains("Write the notes.")) && heard.iter().any(|h| h.contains("pushed to fleet/notes-1")) && heard.iter().all(|h| h.contains("cs-0123456789ab")), "{heard:#?}");
    // the script pushed the session's branch, with the model's commit and what it left
    let log = git(&origin, &["log", "--oneline", "fleet/notes-1"]);
    assert!(log.contains("add notes") && log.contains("work left uncommitted"), "{log}");
    assert_eq!(git(&origin, &["rev-list", "--count", "main"]).trim(), "1", "main is untouched");
    // the model's git configuration did not steer root's push
    assert!(git(&evil, &["for-each-ref"]).trim().is_empty(), "the push went where the model said");
    // nothing of the agent's account outlives the session
    let left = Command::new("sh").args(["-c", "for p in /proc/[0-9]*; do [ \"$(stat -c %u $p 2>/dev/null)\" = 65532 ] && echo $p; done"]).output().unwrap();
    assert!(left.stdout.is_empty(), "left running: {}", String::from_utf8_lossy(&left.stdout));
    // nothing of the token stays behind
    assert!(!t.join("run/git-token").exists() && !t.join("run/session.env").exists() && !t.join("run/board-auth").exists());

    // a second session continues the branch: it clones it, goes on from there, pushes it again
    std::fs::write(
        t.join("run/session.env"),
        format!("CODE_REPO_URL=file://{}\nCODE_BRANCH=fleet/notes-1\nCODE_MAX_MINUTES=2\nCODE_GIT_TOKEN=secret-git-token\nCLAUDE_CODE_OAUTH_TOKEN=secret-claude\nCODE_SESSION=cs-0123456789ac\nCODE_PROJECT=notes\nCODE_CONTINUE=1\n", origin.display()),
    )
    .unwrap();
    std::fs::write(t.join("run/brief.md"), "Write the notes again, longer.\n").unwrap();
    let before = git(&origin, &["rev-parse", "fleet/notes-1"]);
    let out = Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/session.sh"))
        .env("TALIXIO_CODE_RUN", t.join("run"))
        .env("TALIXIO_CODE_WORK", t.join("work2"))
        .env("TALIXIO_CODE_PATH", format!("{}:{}:/usr/local/bin:/usr/bin:/bin", t.join("bin").display(), node_dir.display()))
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && printed.contains("pushed to fleet/notes-1"), "{printed}\n{}", String::from_utf8_lossy(&out.stderr));
    let after = git(&origin, &["log", "--format=%H %s", "fleet/notes-1"]);
    assert!(after.lines().any(|l| l.starts_with(before.trim())) && after.lines().count() > 3, "the branch went on from where it was: {after}");
    assert_eq!(git(&origin, &["show", "fleet/notes-1:NOTES.md"]).trim(), "Write the notes again, longer.");
}
