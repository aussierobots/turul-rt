#!/usr/bin/env bash
# Builds the three harness binaries and runs the scheduler study (see run_scheduler.py for the tiers). Assumes a quiet
# machine. Writes <study>-samples.tsv (ignored by git) and <study>-summary.tsv here for each study the tiers belong to.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
cd "$repo"
target="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
bins="$(mktemp -d)"
trap 'rm -rf "$bins"' EXIT
cargo build --release --quiet -p turul-rt-contract-harness
cp "$target/release/turul-rt-contract-harness" "$bins/turul-tokio"
cargo build --release --quiet -p turul-rt-contract-harness --no-default-features --features native
cp "$target/release/turul-rt-contract-harness" "$bins/turul-native"
baseline_target="$repo/benchmarks/baseline/.inputs/target/tokio-baseline"
(cd "$repo/benchmarks/baseline/tokio-baseline" && CARGO_TARGET_DIR="$baseline_target" cargo build --release --quiet)
cp "$baseline_target/release/tokio-baseline" "$bins/plain-tokio"
FRESH=1 PLAIN_TOKIO="$bins/plain-tokio" TURUL_TOKIO="$bins/turul-tokio" TURUL_NATIVE="$bins/turul-native" python3 "$here/run_scheduler.py" "$@"
