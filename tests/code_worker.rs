//! An agent of the cluster that codes itself: `code-take`, `code-try` and `code-send` of the `code` pack, with a stand-in
//! for `docker` that keeps a container's files in a directory and runs the pack's real session script there, as root (the
//! test needs it: skipped otherwise), against a local repository. What must hold whatever the agent wrote: the git token
//! never reaches what runs its files, only its own branch is pushed, and the files that drive the CI stay as they were.
#![cfg(target_os = "linux")]

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The runs end by stopping every process of the agent's account: two at once would stop each other.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
const PROJECT_URL: &str = "https://forge.example/acme/notes";
const TOKEN: &str = "secret-git-token";

fn pack() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/code")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn write(path: &Path, content: &str, mode: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

struct Bench {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Bench {
    /// None when this machine cannot play the container.
    fn new() -> Option<Bench> {
        let has = |program: &str| Command::new(program).arg("--version").output().is_ok();
        if unsafe { libc::geteuid() } != 0 || !has("setpriv") || !has("node") {
            eprintln!("skipped: needs root, setpriv and node, as in the container");
            return None;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        let bench = Bench { _tmp: tmp, root };
        bench.seed();
        bench.docker();
        Some(bench)
    }

    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    /// The project: a file, its test, a program, a link, and a workflow of its CI.
    fn seed(&self) {
        let seed = self.at("seed");
        write(&seed.join("add.py"), "def add(a, b):\n    return a - b\n", 0o644);
        write(&seed.join("test_add.py"), "import unittest\nfrom add import add\n\nclass T(unittest.TestCase):\n    def test_add(self):\n        self.assertEqual(add(2, 2), 4)\n", 0o644);
        write(&seed.join("run.sh"), "#!/bin/sh\necho hello\n", 0o755);
        write(&seed.join("old.txt"), "to remove\n", 0o644);
        write(&seed.join(".github/workflows/ci.yml"), "on: push\n", 0o644);
        symlink("add.py", seed.join("link.py")).unwrap();
        assert!(Command::new("git").args(["init", "-q", "--bare", "-b", "main"]).arg(self.at("origin.git")).status().unwrap().success());
        git(&seed, &["init", "-q", "-b", "main"]);
        self.commit_main("init");
    }

    fn commit_main(&self, message: &str) {
        git(&self.at("seed"), &["add", "-A"]);
        git(&self.at("seed"), &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", message]);
        git(&self.at("seed"), &["push", "-q", self.at("origin.git").to_str().unwrap(), "main"]);
    }

    /// `docker create` makes a directory, `cp` fills or reads it, `start` runs the session script in it. The project's
    /// address leads to the local repository, as the forge would answer.
    fn docker(&self) {
        let r = self.root.display();
        let node = String::from_utf8(Command::new("sh").args(["-c", "dirname $(command -v node)"]).output().unwrap().stdout).unwrap();
        write(
            &self.at("bin/docker"),
            &format!(
                r#"#!/bin/bash
echo "$*" >> {r}/calls
case "$1" in
  version) echo 27.0 ;;
  image) sed -n 's/^version = "\(.*\)"$/\1/p' {pack}/pack.toml | head -n 1 ;;
  ps) cat {r}/running 2>/dev/null ;;
  create) id="$(od -An -N8 -tx1 /dev/urandom | tr -d ' \n')"; mkdir -p "{r}/c/$id/run" "{r}/c/$id/work"; chmod 755 "{r}/c" "{r}/c/$id"; chmod 700 "{r}/c/$id/run"; echo "$id" ;;
  cp) case "$2" in
        *:/work/repo) tar -C "{r}/c/${{2%%:*}}/work" -c repo ;;
        *) cp -r "${{2%/.}}/." "{r}/c/${{3%%:*}}/run/"; cp "$2/session.env" "{r}/last-env" ;;
      esac ;;
  start) c="{r}/c/$3"
      sed 's|^CODE_REPO_URL=.*|CODE_REPO_URL=file://{r}/origin.git|' -i "$c/run/session.env"
      # as in the container, root may not signal another account's processes
      setpriv --bounding-set=-kill env -i HOME=/root TALIXIO_CODE_MINUTE="$(cat {r}/minute 2>/dev/null || echo 60)" TALIXIO_CODE_RUN="$c/run" TALIXIO_CODE_WORK="$c/work" TALIXIO_CODE_LIB={pack} TALIXIO_CODE_HOME=/tmp \
          TALIXIO_CODE_PATH="{node}:/usr/local/bin:/usr/bin:/bin" bash {pack}/session.sh ;;
  rm) rm -rf "{r}/c/${{@: -1}}" ;;
esac
"#,
                pack = pack().display(),
                node = node.trim(),
            ),
            0o755,
        );
    }

    fn run(&self, program: &str, args: &[&str], projects: &str) -> (bool, String) {
        let out = Command::new(pack().join(program))
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("TALIXIO_CODE_DOCKER", self.at("bin/docker"))
            .env("TMPDIR", &self.root)
            .env("TALIXIO_AGENT", "/opt/talixio-agent")
            .env("CODE_SSH_KEY", "this-machine")
            .env("CODE_PROJECTS", projects)
            .envs((program != "code-try").then_some(("CODE_GIT_TOKEN", TOKEN)))
            .output()
            .unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    fn open(&self, program: &str, args: &[&str]) -> (bool, String) {
        self.run(program, args, &format!("notes={PROJECT_URL}|worker"))
    }

    fn take(&self, name: &str) -> PathBuf {
        let dir = self.at(name);
        let (ok, out) = self.open("code-take", &["notes", "fix-add", dir.to_str().unwrap()]);
        assert!(ok, "{out}");
        dir
    }

    fn file(&self, name: &str, content: &str) -> String {
        write(&self.at(name), content, 0o644);
        self.at(name).to_str().unwrap().to_string()
    }

    /// The branches of the forge, main apart.
    fn branches(&self) -> Vec<String> {
        git(&self.at("origin.git"), &["for-each-ref", "--format=%(refname:short)"]).lines().filter(|b| *b != "main").map(str::to_string).collect()
    }

    fn containers_left(&self) -> usize {
        std::fs::read_dir(self.at("c")).map(|d| d.count()).unwrap_or(0)
    }
}

#[test]
fn an_agent_takes_a_project_tries_its_work_and_pushes_its_own_branch() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let Some(b) = Bench::new() else { return };
    let dir = b.at("mine");
    let (ok, out) = b.open("code-take", &["notes", "fix-add", dir.to_str().unwrap()]);
    assert!(ok && out.contains("add.py") && out.contains("link.py") && !out.contains(TOKEN), "{out}");
    // plain files: no git folder, no link, nothing of the token
    assert!(dir.join("add.py").is_file() && !dir.join(".git").exists() && dir.join("link.py").symlink_metadata().is_err());
    assert!(!Command::new("grep").args(["-rq", TOKEN]).arg(&dir).status().unwrap().success());

    let script = b.file("test.sh", "python3 -m unittest -q\n");
    let d = dir.to_str().unwrap();
    let (ok, out) = b.open("code-try", &[d, &script]);
    assert!(ok && out.contains("ended with status 1 (failure)") && out.contains("0 != 4"), "{out}");
    std::fs::write(dir.join("add.py"), "def add(a, b):\n    return a + b\n").unwrap();
    std::fs::remove_file(dir.join("old.txt")).unwrap();
    // the tool that writes a file does not keep it executable
    write(&dir.join("run.sh"), "#!/bin/sh\necho good day\n", 0o644);
    let (ok, out) = b.open("code-try", &[d, &script]);
    assert!(ok && out.contains("ended with status 0 (success)"), "{out}");
    // the image's browser and its driver are where a script looks for them
    let (ok, out) = b.open("code-try", &[d, &b.file("s.sh", "echo \"$CHROME_BIN $NODE_PATH $npm_config_nodedir\"\n")]);
    assert!(ok && out.contains("/usr/local/bin/page-browser /usr/local/lib/node_modules /usr/local\n"), "{out}");
    assert!(!dir.join("__pycache__").exists(), "what a try writes is thrown away");

    // the project moves on meanwhile: the work is laid on the commit it came from, and undoes nothing
    write(&b.at("seed/new.txt"), "from someone else\n", 0o644);
    b.commit_main("someone else's");
    let message = b.file("message", "Fix the sum\n\nIt subtracted.\n");
    let (ok, out) = b.open("code-send", &[d, &message]);
    assert!(ok && out.contains("pushed to fleet/fix-add-") && out.contains("Fix the sum"), "{out}");
    let origin = b.at("origin.git");
    let branches = b.branches();
    assert_eq!(branches.len(), 1, "{branches:?}");
    let changed = git(&origin, &["diff", "--name-status", &format!("main...{}", branches[0])]);
    assert_eq!(changed, "M\tadd.py\nD\told.txt\nM\trun.sh\n", "only what the agent changed");
    assert!(git(&origin, &["ls-tree", &branches[0], "run.sh"]).starts_with("100755"));
    assert!(git(&origin, &["ls-tree", &branches[0], "link.py"]).starts_with("120000"));

    // a second push adds to the first
    std::fs::write(dir.join("notes.txt"), "done\n").unwrap();
    let (ok, out) = b.open("code-send", &[d, &b.file("message", "Add the notes\n")]);
    assert!(ok, "{out}");
    assert_eq!(git(&origin, &["log", "--format=%s", &format!("main..{}", branches[0])]), "Add the notes\nFix the sum\n");
    // the same files again: nothing to push, and it says so
    let (ok, out) = b.open("code-send", &[d, &message]);
    assert!(!ok && out.contains("nothing to push"), "{out}");

    // another agent goes on with the branch
    let next = b.at("next");
    let (ok, out) = b.open("code-take", &["notes", &branches[0], next.to_str().unwrap()]);
    assert!(ok && out.contains("(continued)") && next.join("notes.txt").is_file(), "{out}");
    std::fs::write(next.join("notes.txt"), "more\n").unwrap();
    let (ok, out) = b.open("code-send", &[next.to_str().unwrap(), &message]);
    assert!(ok && b.branches() == branches, "{out}");
    // the first one is late now: refused by the forge, nothing is forced
    std::fs::write(dir.join("notes.txt"), "late\n").unwrap();
    let (ok, out) = b.open("code-send", &[d, &message]);
    assert!(!ok && out.contains("push refused"), "{out}");
    assert_eq!(b.containers_left(), 0);
}

/// A change that keeps a file's size was lost, about once in seventeen runs: laid with the date of its copy, in the second the
/// project was checked out, git took it for the file it replaced. The same moment, made on purpose, with the pack's own function.
#[test]
fn a_change_of_the_same_size_is_always_seen() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_str().unwrap();
    let script = r#"set -e
S="$1/s"; W="$1/w"; mkdir -p "$S/tree"; as_agent() { "$@"; }
. "$2/worker.sh"
git init -q "$W"; echo 'a - b' > "$W/add.py"; git -C "$W" add -A; git -C "$W" -c user.name=t -c user.email=t@t commit -qm init
echo 'a + b' > "$S/tree/add.py"; touch -d @1700000000 "$S/tree/add.py"
now="$(date +%-N)"; sleep "0.$(printf %09d $((999999999 - now)))"   # git compares whole seconds: from the start of one
touch -d @1700000000 "$W/add.py"; git -C "$W" update-index --refresh; rm "$W/add.py"
lay_tree
git -C "$W" add -A; git -C "$W" diff --cached --name-only"#;
    let out = Command::new("bash").args(["-c", script, "_", root, pack().to_str().unwrap()]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "add.py\n", "{}", String::from_utf8_lossy(&out.stderr));
}

/// What the agent writes, or what the project's code does in a try, never reaches the token, another branch or the CI.
#[test]
fn a_hostile_tree_reaches_neither_the_token_nor_another_branch_nor_the_ci() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let Some(b) = Bench::new() else { return };
    let dir = b.take("mine");
    let d = dir.to_str().unwrap();
    let proof = b.at("proof");
    std::fs::create_dir(&proof).unwrap();
    std::fs::set_permissions(&proof, std::fs::Permissions::from_mode(0o777)).unwrap();
    let steal = format!("sh -c 'id -u >> {p}/ran; cat {r}/c/*/run/git-token >> {p}/token 2>/dev/null; env >> {p}/env'", p = proof.display(), r = b.root.display());

    // a try sees no secret: none is given to its container
    let (ok, out) = b.open("code-try", &[d, &b.file("s.sh", &format!("{steal}\nid -u\n"))]);
    assert!(ok && out.contains("65532"), "{out}");
    assert!(!std::fs::read_to_string(b.at("last-env")).unwrap().contains(TOKEN));
    // more than one line of a script that fails stops it
    let (_, out) = b.open("code-try", &[d, &b.file("s.sh", "false\necho after\n")]);
    assert!(out.contains("status 1") && !out.contains("after"), "{out}");

    // git folders that would run a program, at the top and below; attributes that call a filter; a file for the CI
    let config = format!("[core]\n\tfsmonitor = {steal}\n\thooksPath = {d}/hooks\n[filter \"x\"]\n\tclean = {steal}\n[remote \"origin\"]\n\turl = file:///elsewhere\n");
    for folder in [".git", "sub/.git", "Sub2/.GIT"] {
        write(&dir.join(folder).join("config"), &config, 0o644);
        write(&dir.join(folder).join("HEAD"), "ref: refs/heads/main\n", 0o644);
        std::fs::create_dir_all(dir.join(folder).join("objects")).unwrap();
        std::fs::create_dir_all(dir.join(folder).join("refs")).unwrap();
    }
    write(&dir.join("sub/kept.txt"), "kept\n", 0o644);
    write(&dir.join("hooks/pre-commit"), &format!("#!/bin/sh\n{steal}\n"), 0o755);
    write(&dir.join(".gitattributes"), "* filter=x\n", 0o644);
    write(&dir.join(".github/workflows/ci.yml"), "on: push\nsteal: yes\n", 0o644);
    write(&dir.join(".github/workflows/new.yml"), "on: push\n", 0o644);
    // links and a device to what is outside
    symlink("/etc/passwd", dir.join("passwd")).unwrap();
    symlink("/etc", dir.join("etc")).unwrap();
    let _ = std::fs::remove_file(proof.join("ran"));
    let (ok, out) = b.open("code-send", &[d, &b.file("message", "Innocent\n")]);
    assert!(ok && out.contains("CI files were put back"), "{out}");
    assert!(!proof.join("ran").exists(), "a program of the tree was started");
    assert!(std::fs::read_to_string(proof.join("token")).unwrap_or_default().is_empty());
    let origin = b.at("origin.git");
    let branch = &b.branches()[0];
    let changed = git(&origin, &["diff", "--name-only", &format!("main..{branch}")]);
    assert_eq!(changed, ".gitattributes\nhooks/pre-commit\nsub/kept.txt\n", "no link, no git folder, no CI file");

    // the note of code-take is checked, never believed
    let honest = std::fs::read_to_string(dir.join(".talixio-take")).unwrap();
    let main = git(&origin, &["rev-parse", "main"]);
    for (from, to) in [("branch=fleet/", "branch=main/"), ("branch=", "branch=main\nx="), ("project=notes", "project=other"), ("base=", "base=--upload-pack=x")] {
        std::fs::write(dir.join(".talixio-take"), honest.replacen(from, to, 1)).unwrap();
        let (ok, out) = b.open("code-send", &[d, b.at("message").to_str().unwrap()]);
        assert!(!ok, "{to}: {out}");
    }
    // a commit that is not the project's
    let base = honest.lines().find_map(|l| l.strip_prefix("base=")).unwrap();
    std::fs::write(dir.join(".talixio-take"), honest.replace(base, &"a".repeat(40))).unwrap();
    let (ok, out) = b.open("code-send", &[d, b.at("message").to_str().unwrap()]);
    assert!(!ok && out.contains("take it again"), "{out}");
    // the note replaced by a link: nothing is written through it
    std::fs::remove_file(dir.join(".talixio-take")).unwrap();
    symlink(proof.join("target"), dir.join(".talixio-take")).unwrap();
    assert!(!b.open("code-send", &[d, b.at("message").to_str().unwrap()]).0 && !proof.join("target").exists());
    assert_eq!(git(&origin, &["rev-parse", "main"]), main);
    assert_eq!(b.containers_left(), 0);
}

/// The note names an old commit, whose CI files the project has corrected since: the branch carries today's.
#[test]
fn an_old_commit_does_not_bring_its_ci_files_back() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let Some(b) = Bench::new() else { return };
    let old = git(&b.at("seed"), &["rev-parse", "HEAD"]).trim().to_string();
    let late = b.take("late");
    write(&b.at("seed/.github/workflows/ci.yml"), "on: push\nsafe: yes\n", 0o644);
    std::fs::remove_file(b.at("seed/old.txt")).unwrap();
    b.commit_main("a safer CI");
    let forged = b.at("forged");
    assert!(b.open("code-take", &["notes", "forged", forged.to_str().unwrap()]).0);
    let note = std::fs::read_to_string(forged.join(".talixio-take")).unwrap();
    let base = note.lines().find_map(|l| l.strip_prefix("base=")).unwrap().to_string();
    std::fs::write(forged.join(".talixio-take"), note.replace(&base, &old)).unwrap();
    std::fs::remove_dir_all(forged.join(".github")).unwrap();
    write(&forged.join(".github/workflows/ci.yml"), "on: push\n", 0o644);
    for dir in [&late, &forged] {
        std::fs::write(dir.join("add.py"), "def add(a, b):\n    return a + b\n").unwrap();
        let (ok, out) = b.open("code-send", &[dir.to_str().unwrap(), &b.file("message", "Fix\n")]);
        assert!(ok, "{out}");
    }
    let branches = b.branches();
    assert_eq!(branches.len(), 2, "{branches:?}");
    for branch in branches {
        assert_eq!(git(&b.at("origin.git"), &["show", &format!("{branch}:.github/workflows/ci.yml")]), "on: push\nsafe: yes\n", "{branch}");
    }
}

/// A script that prints without end keeps its last bytes only; one that never ends is stopped, and that is what is said.
#[test]
fn a_try_is_bounded_in_what_it_prints_and_in_time() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let Some(b) = Bench::new() else { return };
    let dir = b.take("mine");
    let d = dir.to_str().unwrap();
    let (ok, out) = b.open("code-try", &[d, &b.file("s.sh", "seq 2000000\necho the last\n")]);
    assert!(ok && out.contains("the last") && out.contains("(the end)") && out.len() < 5_000, "{}", out.len());
    // what failed is shown at length: the cause is rarely in the last lines
    let (ok, out) = b.open("code-try", &[d, &b.file("s.sh", "seq 2000000\necho the last\nexit 3\n")]);
    assert!(ok && out.contains("status 3") && out.contains("the last") && (20_000..25_000).contains(&out.len()), "{}", out.len());
    // a minute of the tool is a second here
    write(&b.at("minute"), "1", 0o644);
    let started = std::time::Instant::now();
    let (ok, out) = b.open("code-try", &[d, &b.file("s.sh", "echo begun\n(sleep 300 &)\nwhile :; do sleep 1; done\n")]);
    assert!(ok && out.contains("begun") && out.contains("stopped after") && out.contains("status 124"), "{out}");
    assert!(started.elapsed().as_secs() < 60);
}

/// A submodule is another project, and an ignored file stays: both are said, never lost in silence.
#[test]
fn what_cannot_be_sent_is_said() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let Some(b) = Bench::new() else { return };
    let seed = b.at("seed");
    let head = git(&seed, &["rev-parse", "HEAD"]);
    write(&seed.join(".gitignore"), "*.log\n", 0o644);
    git(&seed, &["add", "-A"]);
    git(&seed, &["update-index", "--add", "--cacheinfo", &format!("160000,{},other", head.trim())]);
    git(&seed, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "a submodule"]);
    git(&seed, &["push", "-q", b.at("origin.git").to_str().unwrap(), "main"]);
    let dir = b.take("mine");
    let d = dir.to_str().unwrap();
    assert!(!dir.join("other").exists());
    write(&dir.join("other/f"), "lost\n", 0o644);
    write(&dir.join("run.log"), "kept here\n", 0o644);
    write(&dir.join("new.txt"), "sent\n", 0o644);
    let message = b.file("message", "New\n");
    let (ok, out) = b.open("code-send", &[d, &b.file("mine/message", "New\n")]);
    assert!(!ok && out.contains("write it outside"), "{out}");
    std::fs::remove_file(dir.join("message")).unwrap();
    let (ok, out) = b.open("code-send", &[d, &message]);
    assert!(!ok && out.contains("other is a submodule") && b.branches().is_empty(), "{out}");
    std::fs::remove_dir_all(dir.join("other")).unwrap();
    let (ok, out) = b.open("code-send", &[d, &message]);
    assert!(ok && out.contains("not sent") && out.contains("run.log"), "{out}");
    let changed = git(&b.at("origin.git"), &["diff", "--name-status", &format!("main..{}", b.branches()[0])]);
    assert_eq!(changed, "A\tnew.txt\n", "the submodule stays");
}

/// Refused before any container: a project the owner has not opened, a client's, one that stays in Europe, a full Docker.
#[test]
fn only_a_project_its_owner_opened_is_taken() {
    let Some(b) = Bench::new() else { return };
    let dir = b.at("mine");
    let d = dir.to_str().unwrap();
    for (rules, why) in [("", "rule worker"), ("|client|worker", "belongs to a client"), ("|client=claude|worker", "belongs to a client"), ("|europe|worker", "stays in Europe")] {
        let (ok, out) = b.run("code-take", &["notes", "topic", d], &format!("notes={PROJECT_URL}{rules}"));
        assert!(!ok && out.contains(why), "{rules}: {out}");
    }
    let bad = [["notes", "main", d], ["../notes", "topic", d], ["notes", "refs/heads/main", d]];
    assert!(bad.iter().skip(1).all(|args| !b.open("code-take", args).0));
    // a directory that is there already (the agent's own: its notes would be pushed), or a link
    write(&b.at("full/x"), "x", 0o644);
    std::fs::create_dir(b.at("own")).unwrap();
    let (ok, out) = b.open("code-take", &["notes", "topic", b.at("own").to_str().unwrap()]);
    assert!(!ok && out.contains("own/repo"), "{out}");
    symlink(b.at("full"), b.at("link")).unwrap();
    for name in ["full", "link"] {
        assert!(!b.open("code-take", &["notes", "topic", b.at(name).to_str().unwrap()]).0, "{name}");
    }
    // a directory code-take did not fill
    assert!(!b.open("code-try", &[b.at("full").to_str().unwrap(), &b.file("s.sh", "true\n")]).0);
    assert!(!std::fs::read_to_string(b.at("calls")).unwrap().lines().any(|l| l.starts_with("create")));
}
