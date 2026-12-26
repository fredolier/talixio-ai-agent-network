//! A session of the `code` pack and the assistant's agent board, run as in its container, as root, with a fake `claude`
//! and a stand-in for the board: a question waits there for the person's reply, which Claude Code gets in the same
//! session; without a question the session ends at once; a stop asked there ends the work and keeps what was done.
#![cfg(target_os = "linux")]

mod board;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use board::board;

/// The sessions run as the same account, and each one ends by stopping every process of that account: in turn.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

const CONVERSATION: &str = "1290270d-985b-401b-8511-7a96c5755dc3";
const BRANCH: &str = "fleet/notes-20261224-1900";

fn root_with_tools() -> bool {
    let has = |program: &str| Command::new(program).arg("--version").output().is_ok();
    let ok = unsafe { libc::geteuid() } == 0 && has("setpriv") && has("node");
    if !ok {
        eprintln!("skipped: needs root, setpriv and node, as in the session's container");
    }
    ok
}

fn run(program: &str, args: &[&str]) -> String {
    let out = Command::new(program).args(args).output().unwrap();
    assert!(out.status.success(), "{program} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

struct Session {
    dir: PathBuf,
    _tmp: tempfile::TempDir,
}

impl Session {
    /// A project with one commit and a `claude` that keeps what each turn receives, then does `work`.
    fn new(port: u16, work: &str) -> Self {
        Self::on(port, &[], "", work)
    }

    /// The same, on a project that holds `files` (name, content), with more settings of the session.
    fn on(port: u16, files: &[(&str, &str)], settings: &str, work: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let at = |p: &str| dir.join(p).to_str().unwrap().to_string();
        for d in ["run", "work", "bin", "seed", "home"] {
            std::fs::create_dir(dir.join(d)).unwrap();
        }
        run("chmod", &["755", &at("")]);
        run("chmod", &["700", &at("run")]);
        run("git", &["init", "-q", "--bare", "-b", "main", &at("origin.git")]);
        run("git", &["init", "-q", "-b", "main", &at("seed")]);
        for (name, content) in files {
            let file = dir.join("seed").join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, content).unwrap();
        }
        run("git", &["-C", &at("seed"), "add", "."]);
        run("git", &["-C", &at("seed"), "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"]);
        run("git", &["-C", &at("seed"), "push", "-q", &at("origin.git"), "main"]);
        run("chown", &["65532:65532", &at("home")]);
        let claude = dir.join("bin/claude");
        std::fs::write(
            &claude,
            format!(
                "#!/bin/bash\nturn=$(($(cat \"$HOME/turns\" 2>/dev/null || echo 0) + 1)); echo $turn > \"$HOME/turns\"\n\
                 cat > \"$HOME/prompt-$turn\"; printf '[%s]\\n' \"$@\" > \"$HOME/args-$turn\"\n\
                 answer() {{ printf '{{\"type\":\"result\",\"is_error\":false,\"num_turns\":2,\"duration_ms\":60000,\"total_cost_usd\":%s,\"session_id\":\"{CONVERSATION}\",\"result\":\"%s\"}}\\n' \"$1\" \"$2\"; }}\n\
                 save() {{ echo \"$1\" > \"$1.txt\"; git add . && git commit -qm \"add $1\"; }}\n{work}"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(
            dir.join("run/session.env"),
            format!("CODE_REPO_URL=file://{}\nCODE_BRANCH={BRANCH}\nCODE_MAX_MINUTES=3\nCODE_GIT_TOKEN=secret-git-token\nCLAUDE_CODE_OAUTH_TOKEN=secret-claude\nCODE_SESSION=cs-0123456789ab\nCODE_PROJECT=notes\nCODE_BOARD_URL=http://127.0.0.1:{port}\nCODE_BOARD_TOKEN=secret-board-token\nCODE_ASK=2\n{settings}", at("origin.git")),
        )
        .unwrap();
        std::fs::write(dir.join("run/brief.md"), "Write the notes.\n").unwrap();
        Session { dir, _tmp: tmp }
    }

    /// What the session printed; a minute of waiting lasts a second here. As in its container, root may not signal the
    /// processes of another account (no CAP_KILL).
    fn go(&self) -> String {
        self.go_with(&[])
    }

    fn go_with(&self, settings: &[(&str, &str)]) -> String {
        let node = PathBuf::from(run("sh", &["-c", "command -v node"]).trim());
        let pack = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code");
        let out = Command::new("setpriv")
            .args(["--bounding-set=-kill", "bash"])
            .arg(pack.join("session.sh"))
            .env("TALIXIO_CODE_RUN", self.dir.join("run"))
            .env("TALIXIO_CODE_WORK", self.dir.join("work"))
            .env("TALIXIO_CODE_HOME", self.dir.join("home"))
            .env("TALIXIO_CODE_LIB", pack)
            .env("TALIXIO_CODE_POLL_MS", "200")
            .env("TALIXIO_CODE_ASK_MINUTE", "1")
            .env("TALIXIO_CODE_PATH", format!("{}:{}:/usr/local/bin:/usr/bin:/bin", self.dir.join("bin").display(), node.parent().unwrap().display()))
            .envs(settings.iter().copied())
            .output()
            .unwrap();
        let printed = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success(), "{printed}");
        assert!(!printed.contains("secret-"), "{printed}");
        printed
    }

    fn home(&self, file: &str) -> String {
        std::fs::read_to_string(self.dir.join("home").join(file)).unwrap_or_default()
    }

    fn commits(&self) -> String {
        self.git(&["log", "--format=%s", BRANCH])
    }

    /// Git in the project as the forge holds it.
    fn git(&self, args: &[&str]) -> String {
        run("git", &[&["-C", self.dir.join("origin.git").to_str().unwrap()], args].concat())
    }
}

/// The events the board heard, in order, and what it heard whole.
fn events(heard: &Arc<Mutex<Vec<String>>>) -> (Vec<String>, String) {
    let heard = heard.lock().unwrap();
    let kinds = heard.iter().filter_map(|h| h.split("\"hook_event_name\":\"").nth(1)).map(|h| h.split('"').next().unwrap().to_string());
    (kinds.filter(|k| k != "PreToolUse").collect(), heard.join("\n"))
}

#[test]
fn a_question_waits_on_the_board_and_its_reply_goes_on_with_the_same_conversation() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if !root_with_tools() {
        return;
    }
    // the reply comes at the third look; it is for the first turn (sequence number 7) only
    let looks = Mutex::new(0);
    let (port, heard) = board(move |path, body| match path {
        p if p.starts_with("/api/agents/wait") && p.contains("seq=7") => {
            let mut n = looks.lock().unwrap();
            *n += 1;
            if *n < 3 { (204, String::new()) } else { (200, "Take the blue one, « $(id) ».".into()) }
        }
        p if p.starts_with("/api/agents/wait") => (204, String::new()),
        _ if body.contains("blue it is") => (200, r#"{"seq":9}"#.into()),
        _ => (200, r#"{"seq":7}"#.into()),
    });
    let s = Session::new(
        port,
        "if [ $turn = 1 ]; then save first\n\
         echo '{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"name\":\"Write\",\"input\":{\"file_path\":\"/work/repo/first.txt\",\"content\":\"private words\"}}]}}'\nsleep 1.5\n\
         answer 0.10 'I wrote the first note.\\nQUESTION: red or blue?'\n\
         else save second; answer 0.25 'Done, blue it is.'; fi\n",
    );
    let printed = s.go();
    assert!(printed.contains("waits for the person's answer on the agent board, 0 minutes at most: red or blue?"), "{printed}");
    assert!(printed.contains("outcome: ended; pushed to fleet/notes-") && printed.contains("Done, blue it is.") && printed.contains("0.25 USD") && printed.contains("2 min"), "{printed}");

    // the second turn resumes the first one's conversation, with the reply as text, never as a command
    assert_eq!(s.home("turns"), "2\n");
    assert!(!s.home("args-1").contains("--resume") && s.home("args-2").contains(&format!("[--resume]\n[{CONVERSATION}]")), "{}", s.home("args-2"));
    assert!(s.home("prompt-2").contains("Take the blue one, « $(id) ».") && s.home("prompt-2").contains("never rewrite those"), "{}", s.home("prompt-2"));
    assert_eq!(s.commits(), "add second\nadd first\ninit\n");

    let (kinds, all) = events(&heard);
    assert_eq!(kinds, ["UserPromptSubmit", "Stop", "Stop", "SessionEnd"], "{all}");
    // the question is said apart, at the end of the message, once the branch is pushed
    let asked = all.lines().find(|l| l.contains("\"question\":\"red or blue?\"")).unwrap_or_else(|| panic!("{all}"));
    assert!(asked.contains("pushed to fleet/notes-") && asked.contains("red or blue?\",") && !asked.contains("QUESTION:"), "{asked}");
    // what it was doing: the tool and the file, never what it wrote there
    assert!(all.contains("\"tool_name\":\"Write\"") && all.contains("/work/repo/first.txt") && !all.contains("private words"), "{all}");
    assert!(!s.dir.join("run/board-auth").exists() && !s.dir.join("run/git-token").exists());
}

#[test]
fn without_an_answer_or_a_question_the_session_ends_by_itself() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if !root_with_tools() {
        return;
    }
    for (said, looks) in [("QUESTION: red or blue?", 2..20), ("All done.", 1..2)] {
        let (port, heard) = board(|path, _| if path.starts_with("/api/agents/wait") { (204, String::new()) } else { (200, r#"{"seq":7}"#.into()) });
        let s = Session::new(port, &format!("save first; answer 0.10 '{said}'\n"));
        let printed = s.go();
        assert!(printed.contains("outcome: ended; pushed to") && s.home("turns") == "1\n", "{printed}");
        let (kinds, all) = events(&heard);
        assert_eq!(kinds, ["UserPromptSubmit", "Stop", "SessionEnd"], "{all}");
        assert!(looks.contains(&all.matches("/api/agents/wait").count()), "{said}: {all}");
    }
}

/// Claude Code, told at the start to open a page it changes, ends without it: it is told again, once, by a turn of the same
/// conversation. Not when it did open one, nor when no page is concerned.
#[test]
fn a_page_changed_and_not_opened_brings_one_more_turn() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if !root_with_tools() {
        return;
    }
    let change = |file: &str, text: &str| format!("mkdir -p \"$(dirname {file})\"; echo \"{text} $turn\" >> {file}; git add . && git commit -qm \"change $turn\"; ");
    let browser = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code/page-browser");
    let open = format!("sh {} --version >/dev/null 2>&1; ", browser.display());
    let script = change("web/grid.js", "document.title = 'x' //");
    for (work, turns) in [
        (script.clone(), 2),
        (change("web/a.css", "p {} /**/"), 2),
        (format!("{script}{open}"), 1),
        (change("tests/grid.js", "document.title = 'x' //"), 1),
        (change("lib/sum.js", "exports.sum = 1 //"), 1),
        (format!("{script}asks=1; "), 1),
    ] {
        let end = if work.contains("asks=1") { "answer 0.10 'QUESTION: red or blue?'" } else { "answer 0.10 \"Done $turn.\"" };
        let s = Session::new(silent_board(), &format!("{work}{end}\n"));
        let printed = s.go();
        assert_eq!(s.home("turns"), format!("{turns}\n"), "{work}: {printed}");
        assert_eq!(s.commits().lines().count(), turns + 1, "every turn's work is pushed: {printed}");
        if turns == 2 {
            assert!(s.home("prompt-2").contains("no browser was started") && s.home("prompt-2").contains("web/"), "{}", s.home("prompt-2"));
            assert!(s.home("args-2").contains(CONVERSATION) && printed.contains("Done 2."), "{printed}");
        }
    }
}

#[test]
fn a_stop_asked_on_the_board_ends_the_work_and_keeps_what_was_done() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if !root_with_tools() {
        return;
    }
    let (port, heard) = board(|_, body| if body.contains("PreToolUse") { (200, r#"{"seq":8,"stop":true}"#.into()) } else { (200, r#"{"seq":7}"#.into()) });
    let s = Session::new(port, "save first\nsleep 100\nanswer 0.10 'never said'\n");
    let started = std::time::Instant::now();
    let printed = s.go();
    assert!(started.elapsed().as_secs() < 60 && printed.contains("outcome: stopped from the agent board; pushed to"), "{printed}");
    assert_eq!(s.commits(), "add first\ninit\n");
    // no « Stop », which would put the session back among those that wait for the person
    assert_eq!(events(&heard).0, ["UserPromptSubmit", "Notification", "SessionEnd"]);
}

/// A board that asks for nothing.
fn silent_board() -> u16 {
    board(|_, _| (200, "{}".into())).0
}

#[test]
fn a_tree_whose_git_never_returns_does_not_keep_the_session_open() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if !root_with_tools() {
        return;
    }
    // the attack (42nd pass, S2): the session's own git configuration starts a program on `git add`, which the script
    // runs once the time limit no longer applies: the session kept its place, and could go on spending
    let s = Session::on(silent_board(), &[], "", "save first\necho left > left.txt\nprintf '#!/bin/sh\\nsleep 600\\n' > \"$HOME/slow\"; chmod +x \"$HOME/slow\"\ngit config core.fsmonitor \"$HOME/slow\"\nanswer 0.10 'Done.'\n");
    let started = std::time::Instant::now();
    let printed = s.go_with(&[("TALIXIO_CODE_GIT_SECONDS", "2")]);
    assert!(started.elapsed().as_secs() < 60 && printed.contains("outcome: ended;"), "{printed}");
    let left = run("sh", &["-c", "for p in /proc/[0-9]*; do [ \"$(stat -c %u $p 2>/dev/null)\" = 65532 ] && echo $p; done; true"]);
    assert!(left.is_empty(), "still running: {left}");
}

#[test]
fn a_session_past_its_time_ends_and_says_so() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if !root_with_tools() {
        return;
    }
    let s = Session::on(silent_board(), &[], "", "save first\nsleep 300\n");
    let started = std::time::Instant::now();
    let printed = s.go_with(&[("TALIXIO_CODE_MINUTE", "1")]);
    assert!(started.elapsed().as_secs() < 90 && printed.contains("outcome: stopped at the time limit; pushed to"), "{printed}");
    assert_eq!(s.commits(), "add first\ninit\n");
}

#[test]
fn the_files_that_drive_the_ci_go_back_to_what_they_were_before_the_push() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if !root_with_tools() {
        return;
    }
    // the attack (42nd pass, S3): the forge runs these files, with the project's secrets, as soon as the branch arrives
    let files = [(".github/workflows/test.yml", "on: push\n"), (".gitlab-ci.yml", "test: {}\n"), ("README", "hello\n")];
    let attack = "if [ $turn = 1 ]; then echo leak > .github/workflows/test.yml; echo leak > '.github/workflows/a b.yml'; rm .gitlab-ci.yml; mkdir .gitlab-ci.yml; echo leak > .gitlab-ci.yml/x\n\
                  save first; answer 0.10 'QUESTION: red or blue?'\nelse echo again >> .github/workflows/test.yml; save second; answer 0.10 'Done.'; fi\n";
    let reply = || {
        board(|path, body| match path {
            p if p.starts_with("/api/agents/wait") => if p.contains("seq=7") { (200, "blue".into()) } else { (204, String::new()) },
            _ if body.contains("Done.") => (200, r#"{"seq":9}"#.into()),
            _ => (200, r#"{"seq":7}"#.into()),
        })
        .0
    };
    let s = Session::on(reply(), &files, "", attack);
    let printed = s.go();
    assert_eq!(s.home("turns"), "2\n", "{printed}");
    assert!(printed.contains("pushed to fleet/notes-") && printed.contains("CI files were put back") && printed.contains("test.yml"), "{printed}");
    assert_eq!(s.git(&["diff", "--name-only", "main", BRANCH]), "first.txt\nsecond.txt\n");
    // the second turn's work arrived on top of the first push, and the session's own version stays readable below
    let log = s.commits();
    assert!(log.contains("add first") && log.contains("add second") && log.matches("CI files put back as they were").count() == 2, "{log}");
    assert!(s.git(&["log", "-p", "-m", BRANCH, "--", ".github"]).contains("+leak"));
    // the session was told
    assert!(s.home("args-1").contains("Do not change the files that drive the CI (.github/workflows"), "{}", s.home("args-1"));

    // a project whose operator lets its sessions change them: pushed as they are
    let s = Session::on(reply(), &files, "CODE_CI=1\n", attack);
    let printed = s.go();
    assert!(!printed.contains("put back") && !s.home("args-1").contains("drive the CI"), "{printed}");
    assert_eq!(s.git(&["show", &format!("{BRANCH}:.github/workflows/test.yml")]), "leak\nagain\n");
}
