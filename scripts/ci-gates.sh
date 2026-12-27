#!/usr/bin/env bash
# Every gate: for integration milestones and final verification; hosted CI runs the same script
# (.github/workflows/ci.yml). While working and before a push, scripts/verify.sh checks what a change can affect.
# Usage: scripts/ci-gates.sh   (exits non-zero if any gate fails)
# A gate that has passed on the same code is not run again; FRESH=1 runs them all. SKIP and GATE are patterns of gate
# names to leave out or to run alone: hosted CI gives some gates workflows of their own, so that each runs once.
set -uo pipefail
cd "$(dirname "$0")/.."
. scripts/gate-run.sh

run "rustfmt (--check)" cargo fmt --all -- --check
run "build" cargo build --workspace
run "clippy (deny warnings)" cargo clippy --workspace --all-targets -- -D warnings
run "test" cargo test --workspace
# The minimum supported Rust version is declared once, in the workspace manifest.
msrv=$(sed -n 's/^rust-version = "\(.*\)"/\1/p' Cargo.toml)
run "clippy, tokio backend with the test clock" cargo clippy -p turul-rt-tokio --all-targets --features test-util -- -D warnings
run "test, tokio backend with the test clock" cargo test -p turul-rt-tokio --features test-util
run "test, executor lifecycle, fairness and allocation checks" cargo test -p turul-rt-executor
run "test, every native scheduler candidate" ./scripts/check-candidates.sh
run "minimum supported Rust version ($msrv)" cargo "+$msrv" check --workspace --locked
run "wasm32-unknown-unknown" cargo check -p turul-rt-core -p turul-rt-fixtures --target wasm32-unknown-unknown
run "wasm32-wasip2" cargo check -p turul-rt-core -p turul-rt-fixtures --target wasm32-wasip2
run "WebAssembly backend and facade, under wasmtime and in a headless browser" scripts/check-wasm.sh
run "cargo-deny" cargo deny check
run "examples" ./scripts/run-examples.sh
run "loom models" ./scripts/check-loom.sh
run "miri" ./scripts/check-miri.sh
run "packaged crates" scripts/check-package.sh
run "safe Rust policy" ./scripts/check-lints.sh
run "crate independence" ./scripts/check-independence.sh
run "benchmark scoring tests" python3 -I benchmarks/runtime-contract/test_score.py
run "tokio check self-test (both paths)" ./scripts/check-tokio.sh --self-test
run "tokio guarantees" ./scripts/check-tokio.sh

exit "$fail"
