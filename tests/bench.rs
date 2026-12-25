//! The bench (`bench/`), tried without any model: its checks, its spending limit, and the fleet's own
//! executable driven from end to end by a scripted model, with and without the harness.
#![cfg(unix)]

use std::process::Command;

#[test]
fn the_bench_judges_and_drives_as_it_says() {
    // tomllib, which the bench reads its files with, came with Python 3.11
    let recent = Command::new("python3").args(["-c", "import tomllib"]).output().is_ok_and(|run| run.status.success());
    if !recent {
        eprintln!("not run: the bench needs Python 3.11 or later");
        return;
    }
    let run = Command::new("python3")
        .args(["-B", concat!(env!("CARGO_MANIFEST_DIR"), "/bench/test_bench.py")])
        .env("TALIXIO_AGENT", env!("CARGO_BIN_EXE_talixio-agent"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{said}");
    assert!(!said.contains("skipped"), "{said}");
}
