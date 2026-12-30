#!/usr/bin/env bash
# The cost of a message between two tasks, and latency at the same offered load, on every runtime candidate: writes
# placement-env.tsv, placement-messages.tsv and placement-load.tsv here. Assumes a quiet machine and builds nothing while
# it measures.
#
# Usage: run_placement.sh BIN_DIR   (BIN_DIR receives the three built binaries)
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
bin="${1:?a directory for the built binaries}"
mkdir -p "$bin"

cd "$repo"
CARGO_TARGET_DIR="$bin/target-tokio" cargo build --release --quiet -p turul-rt-contract-harness
CARGO_TARGET_DIR="$bin/target-native" cargo build --release --quiet -p turul-rt-contract-harness --no-default-features --features native,turul-rt-native/experimental-reference-scheduler
(cd benchmarks/baseline/tokio-baseline && CARGO_TARGET_DIR="$bin/target-baseline" cargo build --release --quiet)
tokio="$bin/target-tokio/release/turul-rt-contract-harness"
native="$bin/target-native/release/turul-rt-contract-harness"
plain="$bin/target-baseline/release/tokio-baseline"
benchmarks/baseline/env.sh > "$here/placement-env.tsv"

series=(turul-tokio="${tokio}:turul")
for c in reference borrowed worker-local borrowed-slots worker-local-slots worker-local-handoff owned owned-lending \
  reference+park worker-local+park; do
  series+=("$c=${native}:turul@$c")
done

cd "$here"
RUNS="${MSG_RUNS:-7}" python3 messages.py placement-messages.tsv plain-tokio="${plain}:tokio" "${series[@]}"
RUNS="${LOAD_RUNS:-7}" python3 serve_load.py placement-load.tsv "$native" \
  plain-tokio="${plain}:tokio" tokio-per-core="${plain}:tokio-per-core" "${series[@]}"
