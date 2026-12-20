#!/usr/bin/env bash
# Runs every workload through turul-rt on the native backend and through plain tokio, in both scheduler flavours, RUNS
# independent processes each, back to back for each series, alternating which goes first, then compares the native
# backend with plain tokio and with the tokio backend's summary from run_micro.sh. Assumes a quiet machine.
# Writes native-samples.tsv, native-summary.tsv, native-comparison.tsv and native-vs-tokio-backend.tsv here; the plain
# tokio samples are baseline-samples.tsv from the same session, so run run_micro.sh first.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
RUNS="${RUNS:-5}"
WORKERS="${WORKERS:-6}"

cd "$repo"
cargo build --release --quiet -p turul-rt-contract-harness --no-default-features --features native
target="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
native_bin="$target/release/turul-rt-native-harness"
cp "$target/release/turul-rt-contract-harness" "$native_bin"
baseline_target="$repo/benchmarks/baseline/.inputs/target/tokio-baseline"
(cd "$repo/benchmarks/baseline/tokio-baseline" && CARGO_TARGET_DIR="$baseline_target" cargo build --release --quiet)
baseline_bin="$baseline_target/release/tokio-baseline"

native_out="$here/native-samples.tsv"
baseline_out="$here/native-baseline-samples.tsv"
for out in "$native_out" "$baseline_out"; do printf 'run\tworkload\tflavour\tunit\tvalue\n' > "$out"; done

measure() { # $1 = binary, $2 = output file
  "$1" "$workload" "$flavour" "$WORKERS" | awk -v r="$run" '{print r "\t" $0}' >> "$2"
}

for run in $(seq 1 "$RUNS"); do
  for workload in runtime_init spawn_join wake_pingpong mpsc_throughput timer_accuracy cancel_latency idle_memory; do
    for flavour in mt ct; do
      if [ $((run % 2)) -eq 1 ]; then
        measure "$baseline_bin" "$baseline_out"; measure "$native_bin" "$native_out"
      else
        measure "$native_bin" "$native_out"; measure "$baseline_bin" "$baseline_out"
      fi
    done
  done
  echo "run $run/$RUNS done" >&2
done
python3 "$repo/benchmarks/baseline/analyse_micro.py" "$baseline_out" "$here/native-baseline-summary.tsv"
python3 "$repo/benchmarks/baseline/analyse_micro.py" "$native_out" "$here/native-summary.tsv"
python3 "$here/compare.py" "$here/native-baseline-summary.tsv" "$here/native-summary.tsv" "$here/native-comparison.tsv"
python3 "$here/compare.py" "$here/summary.tsv" "$here/native-summary.tsv" "$here/native-vs-tokio-backend.tsv"
cat "$here/native-comparison.tsv"
