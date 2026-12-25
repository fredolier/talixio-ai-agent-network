//! What a parent may hand down, right by right: a child gets at most what its parent holds, and a
//! right that is not well-formed is refused as a whole.

#[cfg(unix)]
use std::path::Path;

use serde_json::{json, Value};

use talixio_agent::policy::Capabilities;

fn rights(value: Value) -> Capabilities {
    serde_json::from_value(value).unwrap()
}

/// The refusal of these rights, which must be refused.
#[cfg(unix)]
fn refused(value: Value) -> String {
    rights(value.clone()).validate().expect_err(&format!("accepted: {value}"))
}

#[cfg(unix)]
#[test]
fn rights_that_are_not_well_formed_are_refused() {
    let hash = "a".repeat(64);
    rights(json!({ "exec": [{ "program": "/bin/ls", "args": ["-l", "**"], "cwd": "/srv", "sha256": hash }] })).validate().unwrap();
    for (what, value, said) in [
        ("a relative directory", json!({ "fs_read": ["srv"] }), "non absolu"),
        ("a way up", json!({ "fs_write": ["/srv/../etc"] }), "«"),
        ("a relative working directory", json!({ "exec": [{ "program": "/bin/ls", "cwd": "srv" }] }), "non absolu"),
        ("a short digest", json!({ "exec": [{ "program": "/bin/ls", "sha256": "abc" }] }), "empreinte"),
        ("a digest that is not one", json!({ "exec": [{ "program": "/bin/ls", "sha256": "z".repeat(64) }] }), "empreinte"),
        // a program the agent can rewrite is no closed list any more
        ("a program it can write", json!({ "fs_write": ["/srv"], "exec": [{ "program": "/srv/run.sh" }] }), "inscriptible"),
        ("free arguments that are not last", json!({ "exec": [{ "program": "/bin/ls", "args": ["**", "-l"] }] }), "dernier argument"),
        ("a target that is no name", json!({ "spawn": { "max_depth": 1, "max_children": 1, "targets": ["../ssh"] } }), "cible"),
        ("a call that is not counted", json!({ "max_calls": { "llm": 3 } }), "max_calls"),
    ] {
        let error = refused(value);
        assert!(error.contains(said), "{what}: {error}");
    }
}

#[cfg(unix)]
#[test]
fn a_child_never_gets_more_than_its_parent_holds() {
    let hash = "a".repeat(64);
    let parent = rights(json!({
        "fs_read": ["/srv"], "models": ["main"], "max_tokens": 1000, "max_calls": { "image": 2 },
        "exec": [
            { "program": "/bin/deploy", "args": ["--now"], "sha256": hash, "secrets": ["TOKEN"], "env": ["HOST"], "timeout": 600, "approval": true },
            { "program": "/bin/ls" }
        ],
        "spawn": { "max_depth": 2, "max_children": 3, "targets": ["local"] }
    }));
    let deploy = json!({ "program": "/bin/deploy", "args": ["--now"], "sha256": hash, "secrets": ["TOKEN"], "env": ["HOST"], "timeout": 600, "approval": true });
    let with = |key: &str, value: Value| {
        let mut rule = deploy.clone();
        rule[key] = value;
        json!({ "max_tokens": 10, "exec": [rule] })
    };
    // the same rights, or less
    for value in [
        json!({ "max_tokens": 1000, "models": ["main"], "max_calls": { "image": 2 }, "exec": [deploy.clone()] }),
        json!({ "max_tokens": 10, "exec": [{ "program": "/bin/ls", "args": ["-l"] }] }),
        json!({ "max_tokens": 10, "spawn": { "max_depth": 1, "max_children": 3, "targets": ["local"] } }),
        with("timeout", json!(60)),
        with("secrets", json!([])),
    ] {
        parent.check_grant(&rights(value.clone())).unwrap_or_else(|e| panic!("{value}: {e}"));
    }
    for (what, value) in [
        ("reading elsewhere", json!({ "max_tokens": 10, "fs_read": ["/etc"] })),
        ("reading beside, under a name that starts the same", json!({ "max_tokens": 10, "fs_read": ["/srv2"] })),
        ("writing what the parent only reads", json!({ "max_tokens": 10, "fs_write": ["/srv/a"] })),
        ("a model", json!({ "max_tokens": 10, "models": ["other"] })),
        ("no budget at all", json!({})),
        ("a larger budget", json!({ "max_tokens": 1001 })),
        ("more calls", json!({ "max_tokens": 10, "max_calls": { "image": 3 } })),
        ("calls of another kind", json!({ "max_tokens": 10, "max_calls": { "speech": 1 } })),
        ("another program", json!({ "max_tokens": 10, "exec": [{ "program": "/bin/rm" }] })),
        ("other arguments", with("args", json!(["--force"]))),
        ("free arguments", with("args", Value::Null)),
        ("another working directory", with("cwd", json!("/srv"))),
        ("the program without its digest", with("sha256", Value::Null)),
        ("a secret the parent does not hold", with("secrets", json!(["TOKEN", "ROOT_KEY"]))),
        ("a setting the parent does not hold", with("env", json!(["HOST", "PATH"]))),
        ("a longer run", with("timeout", json!(601))),
        ("the command without a person's approval", with("approval", json!(false))),
        ("as deep as the parent", json!({ "max_tokens": 10, "spawn": { "max_depth": 2, "max_children": 1 } })),
        ("more children", json!({ "max_tokens": 10, "spawn": { "max_depth": 1, "max_children": 4 } })),
        ("another place to deploy", json!({ "max_tokens": 10, "spawn": { "max_depth": 1, "max_children": 1, "targets": ["prod"] } })),
    ] {
        assert!(parent.check_grant(&rights(value.clone())).is_err(), "granted {what}: {value}");
    }
    // the last level has no children
    let last = rights(json!({ "spawn": { "max_depth": 0, "max_children": 3 } }));
    assert!(last.check_grant(&Capabilities::default()).unwrap_err().contains("profondeur"));
}

/// The parent compared names; the machine the child arrives on has its own links.
#[cfg(unix)]
#[test]
fn a_link_of_the_machine_does_not_lift_its_ceiling() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    for dir in ["open/work", "private"] {
        std::fs::create_dir_all(base.join(dir)).unwrap();
    }
    std::os::unix::fs::symlink(base.join("private"), base.join("open/link")).unwrap();
    std::fs::write(base.join("open/file"), "x").unwrap();
    let ceiling = rights(json!({ "fs_read": [base.join("open")], "fs_write": [base.join("open/work")] }));
    let arrives = |key: &str, path: &Path| {
        let mut caps = rights(json!({ key: [path] }));
        caps.canonicalize()?;
        caps.check_ceiling(&ceiling)
    };
    arrives("fs_read", &base.join("open/work")).unwrap();
    arrives("fs_write", &base.join("open/work")).unwrap();
    assert!(arrives("fs_read", &base.join("open/link")).unwrap_err().contains("plafond"));
    assert!(arrives("fs_write", &base.join("open")).unwrap_err().contains("plafond"));
    assert!(arrives("fs_read", &base.join("open/file")).unwrap_err().contains("n'est pas un dossier"));
    assert!(arrives("fs_read", &base.join("absent")).is_err());
}

/// What a descendant says of its rights is shown to a person: no control character gets through.
#[test]
fn declared_rights_are_shown_harmless() {
    let mut caps = rights(json!({
        "fs_read": ["/srv/\u{1b}[2J"], "models": ["m\u{7}"], "max_calls": { "image": 1, "made-up": 9 },
        "exec": [{ "program": "/bin/\u{1b}x", "args": ["a\nb"], "cwd": "/c\r", "sha256": "\u{0}ab" }],
        "spawn": { "max_depth": 1, "max_children": 1, "targets": ["t\u{1b}"] }
    }));
    caps.tidy_declared();
    let shown = serde_json::to_value(&caps).unwrap();
    fn texts(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(text) => out.push(text.clone()),
            Value::Array(list) => list.iter().for_each(|v| texts(v, out)),
            Value::Object(map) => map.iter().for_each(|(k, v)| {
                out.push(k.clone());
                texts(v, out);
            }),
            _ => {}
        }
    }
    let mut all = Vec::new();
    texts(&shown, &mut all);
    assert!(all.iter().all(|t| !t.chars().any(char::is_control)), "{shown}");
    assert_eq!(caps.max_calls.keys().collect::<Vec<_>>(), ["image"]);
}
