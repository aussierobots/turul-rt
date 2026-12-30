#!/usr/bin/env bash
# What a message and a streamed frame cost under each wake policy, what the scheduler did for each, latency at the same
# offered load, and what a runtime costs with little to do: writes wake-ups-env.tsv, wake-ups.tsv, wake-ups-load.tsv and
# wake-ups-idle.tsv (with its own environment file) here. Assumes a quiet machine and builds
# nothing while it measures.
#
# Usage: run_wake_ups.sh BIN_DIR   (BIN_DIR receives the built binaries)
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
bin="${1:?a directory for the built binaries}"
mkdir -p "$bin"

cd "$repo"
CARGO_TARGET_DIR="$bin/target-tokio" cargo build --release --quiet -p turul-rt-contract-harness
CARGO_TARGET_DIR="$bin/target-native" cargo build --release --quiet -p turul-rt-contract-harness --no-default-features --features native,turul-rt-native/experimental-reference-scheduler
CARGO_TARGET_DIR="$bin/target-counters" cargo build --release --quiet -p turul-rt-contract-harness --no-default-features --features counters,turul-rt-native/experimental-reference-scheduler
(cd benchmarks/baseline/tokio-baseline && CARGO_TARGET_DIR="$bin/target-baseline" cargo build --release --quiet)
native="$bin/target-native/release/turul-rt-contract-harness"
counted="$bin/target-counters/release/turul-rt-contract-harness"
plain="$bin/target-baseline/release/tokio-baseline"
tokio="$bin/target-tokio/release/turul-rt-contract-harness"
benchmarks/baseline/env.sh > "$here/wake-ups-env.tsv"
cp "$here/wake-ups-env.tsv" "$here/wake-ups-idle-env.tsv"

candidates=(reference worker-local worker-local-slots worker-local-handoff worker-local-watched worker-local-selective)
series=()
served=()
alone=()
for c in "${candidates[@]}"; do
  series+=("$c=${native}:turul@$c:${counted}")
  served+=("$c=${native}:turul@$c")
  alone+=("$c=${native}@$c")
done

cd "$here"
CELLS="1/slot/spread/1,4/slot/spread/1,4/slot/beside3/1,4/slot/spread/8,4/slot/spread/64,4/async-channel/spread/1,14/slot/spread/1,14/slot/spread/64,1/frames/spread/1,4/frames/spread/1,4/frames/spread/16,4/frames/spread/64" \
  RUNS="${MSG_RUNS:-7}" python3 scheduler_counts.py wake-ups.tsv plain-tokio="${plain}:tokio" "${series[@]}"
RUNS="${LOAD_RUNS:-7}" python3 serve_load.py wake-ups-load.tsv "$native" plain-tokio="${plain}:tokio" "${served[@]}"
RUNS="${IDLE_RUNS:-5}" python3 idle_cost.py wake-ups-idle.tsv turul-tokio="$tokio" "${alone[@]}"
