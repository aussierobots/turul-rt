#!/usr/bin/env bash
# Local gate runner for turul-rt; hosted CI runs the same script (.github/workflows/ci.yml).
# Usage: scripts/ci-gates.sh   (runs every gate; exits non-zero if any fails)
set -uo pipefail
cd "$(dirname "$0")/.."

fail=0
run() { echo "=== $1 ==="; shift; if "$@"; then echo "  PASS"; else echo "  FAIL ($*)"; fail=1; fi; }

run "rustfmt (--check)" cargo fmt --all -- --check
run "build" cargo build --workspace
run "clippy (deny warnings)" cargo clippy --workspace --all-targets -- -D warnings
run "test" cargo test --workspace
# The minimum supported Rust version is declared once, in the workspace manifest.
msrv=$(sed -n 's/^rust-version = "\(.*\)"/\1/p' Cargo.toml)
run "clippy, tokio backend with the test clock" cargo clippy -p turul-rt-tokio --all-targets --features test-util -- -D warnings
run "test, tokio backend with the test clock" cargo test -p turul-rt-tokio --features test-util
run "test, HTTP transport checks on both backends" cargo test -p turul-http --features hyper,rt-tokio,rt-native,conformance
run "test, soak harness checks on the native backend" cargo test -p turul-rt-soak --no-default-features --features native
run "test, concurrency harness checks on the native backend" cargo test -p turul-rt-concurrency --no-default-features --features native
run "test, executor lifecycle, fairness and allocation checks" cargo test -p turul-rt-executor
run "test, every native scheduler candidate" ./scripts/check-candidates.sh
run "clippy, independent listen control" cargo clippy --manifest-path benchmarks/listen-control/Cargo.toml --all-targets -- -D warnings
run "minimum supported Rust version ($msrv)" cargo "+$msrv" check --workspace --locked
run "wasm32-unknown-unknown" cargo check -p turul-rt -p turul-rt-fixtures -p turul-sse -p turul-http -p turul-task --target wasm32-unknown-unknown
run "wasm32-wasip2" cargo check -p turul-rt -p turul-rt-fixtures -p turul-sse -p turul-http -p turul-task --target wasm32-wasip2
run "cargo-deny" cargo deny check
run "examples" ./scripts/run-examples.sh
run "loom models" ./scripts/check-loom.sh
run "miri" ./scripts/check-miri.sh
run "safe Rust policy" ./scripts/check-lints.sh
run "crate independence" ./scripts/check-independence.sh
run "tokio check self-test (both paths)" ./scripts/check-tokio.sh --self-test
run "tokio guarantees" ./scripts/check-tokio.sh

exit "$fail"
