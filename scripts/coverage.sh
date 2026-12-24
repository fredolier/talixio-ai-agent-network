#!/usr/bin/env bash
# The share of the lines and of the branches of src/ that the tests go through, file by file. The master and the children
# that the tests start are counted too, even when they are killed (the counters are written as the program goes).
#   scripts/coverage.sh          the table
#   scripts/coverage.sh --html   and a page per file, in target/llvm-cov/html
# Needs cargo-llvm-cov (cargo install cargo-llvm-cov) and llvm-tools (rustup component add llvm-tools).
set -euo pipefail
html=0
case "${1:-}" in "") ;; --html) html=1 ;; *) echo "usage: $0 [--html]" >&2; exit 2 ;; esac
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="$PWD/target/coverage"  # its own build: the usual one stays as it is
export RUSTC_BOOTSTRAP=1                        # the branches are not yet in the stable compiler
settings=$(cargo llvm-cov show-env --sh --branch)
eval "$settings"
export RUSTFLAGS="${RUSTFLAGS:-} -C llvm-args=-runtime-counter-relocation"
export LLVM_PROFILE_FILE="$CARGO_TARGET_DIR/fleet-%m%c.profraw"
cargo llvm-cov clean --workspace
status=0
cargo test --no-fail-fast || status=$?
cargo llvm-cov report --branch
if [ "$html" = 1 ]; then cargo llvm-cov report --branch --html; fi
exit "$status"
