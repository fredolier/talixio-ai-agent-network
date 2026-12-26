//! scripts/ci/publish-due.sh, run for real in a small repository, with `gh` as a stub: what a push publishes by itself.
#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

struct Repo {
    dir: tempfile::TempDir,
    sha: String,
}

impl Repo {
    fn new() -> Repo {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("clone/scripts/ci")).unwrap();
        std::fs::create_dir(root.join("bin")).unwrap();
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/ci/publish-due.sh"), root.join("clone/scripts/ci/publish-due.sh")).unwrap();
        std::fs::write(root.join("clone/Cargo.toml"), "[package]\nname = \"x\"\nversion = \"1.2.0\"\n\n[dependencies.y]\nversion = \"9.9.9\"\n").unwrap();
        // what GitHub answers is in root/pulls; the script's own filter reads it
        std::fs::write(root.join("bin/gh"), "#!/bin/sh\n[ \"$1\" = api ] && [ \"$2\" = \"repos/o/r/commits/$GITHUB_SHA/pulls\" ] && [ \"$3\" = --jq ] || exit 9\njq \"$4\" \"$ROOT/pulls\"\n").unwrap();
        std::fs::set_permissions(root.join("bin/gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut repo = Repo { dir, sha: String::new() };
        repo.git(&["init", "-q", "--bare", "../origin"]);
        repo.git(&["init", "-q", "."]);
        repo.git(&["add", "-A"]);
        repo.git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "x"]);
        repo.git(&["remote", "add", "origin", "../origin"]);
        repo.sha = repo.git(&["rev-parse", "HEAD"]);
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git").args(args).current_dir(self.dir.path().join("clone")).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// `None` when the script stopped with an error.
    fn due(&self, event: &str, pulls: &str) -> Option<String> {
        let root = self.dir.path();
        std::fs::write(root.join("pulls"), pulls.replace("SHA", &self.sha)).unwrap();
        let out = Command::new("bash")
            .arg(root.join("clone/scripts/ci/publish-due.sh"))
            .env("PATH", format!("{}:{}", root.join("bin").display(), std::env::var("PATH").unwrap()))
            .envs([("ROOT", root.to_str().unwrap()), ("GITHUB_EVENT_NAME", event), ("GITHUB_REPOSITORY", "o/r"), ("GITHUB_REF_NAME", "work"), ("GITHUB_SHA", &self.sha)])
            .output()
            .unwrap();
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

const MERGED: &str = r#"[{"merged_at":"2026-12-26T06:19:58Z","merge_commit_sha":"SHA","base":{"ref":"work"}}]"#;

#[test]
fn only_a_merge_with_a_new_version_publishes_by_itself() {
    let repo = Repo::new();
    assert_eq!(repo.due("push", MERGED).as_deref(), Some("due=true\n"));
    // pushed straight to the branch; still open; merged by another commit than this one; merged into another branch, then pushed here
    for pulls in [
        "[]",
        r#"[{"merged_at":null,"merge_commit_sha":"SHA","base":{"ref":"work"}}]"#,
        r#"[{"merged_at":"2026-12-26T06:19:58Z","merge_commit_sha":"0000","base":{"ref":"work"}}]"#,
        r#"[{"merged_at":"2026-12-26T06:19:58Z","merge_commit_sha":"SHA","base":{"ref":"some-side-branch"}}]"#,
    ] {
        assert_eq!(repo.due("push", pulls).as_deref(), Some("due=false\n"), "{pulls}");
    }
    // asked for by a person: whatever the commit is
    assert_eq!(repo.due("workflow_dispatch", "[]").as_deref(), Some("due=true\n"));
    repo.git(&["tag", "v1.2.0"]);
    repo.git(&["push", "-q", "origin", "v1.2.0"]);
    assert_eq!(repo.due("push", MERGED).as_deref(), Some("due=false\n"), "published twice");
}

#[test]
fn a_question_without_an_answer_publishes_nothing() {
    let repo = Repo::new();
    assert_eq!(repo.due("push", "not json"), None);
    std::fs::remove_dir_all(repo.dir.path().join("origin")).unwrap();
    assert_eq!(repo.due("push", MERGED), None);
}
