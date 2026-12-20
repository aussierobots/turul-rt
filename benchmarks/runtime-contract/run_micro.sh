#!/usr/bin/env bash
# Runs every workload through turul-rt on the tokio backend and through plain tokio, in both scheduler flavours, RUNS
# independent processes each (a fresh runtime per process), then compares the two. Both harnesses run in the same
# session, back to back for each series, and alternate which goes first. Assumes a quiet machine.
# Writes env.tsv, raw-samples.tsv, baseline-samples.tsv, summary.tsv, baseline-summary.tsv and comparison.tsv here.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
RUNS="${RUNS:-5}"
WORKERS="${WORKERS:-6}"

cd "$repo"
cargo build --release --quiet -p turul-rt-contract-harness
target="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
contract_bin="$target/release/turul-rt-contract-harness"
baseline_target="$repo/benchmarks/baseline/.inputs/target/tokio-baseline"
(cd "$repo/benchmarks/baseline/tokio-baseline" && CARGO_TARGET_DIR="$baseline_target" cargo build --release --quiet)
baseline_bin="$baseline_target/release/tokio-baseline"

"$repo/benchmarks/baseline/env.sh" > "$here/env.tsv"
contract_out="$here/raw-samples.tsv"
baseline_out="$here/baseline-samples.tsv"
for out in "$contract_out" "$baseline_out"; do printf 'run\tworkload\tflavour\tunit\tvalue\n' > "$out"; done

measure() { # $1 = binary, $2 = output file
  "$1" "$workload" "$flavour" "$WORKERS" | awk -v r="$run" '{print r "\t" $0}' >> "$2"
}

for run in $(seq 1 "$RUNS"); do
  for workload in runtime_init spawn_join wake_pingpong mpsc_throughput timer_accuracy cancel_latency idle_memory; do
    for flavour in mt ct; do
      if [ $((run % 2)) -eq 1 ]; then
        measure "$baseline_bin" "$baseline_out"; measure "$contract_bin" "$contract_out"
      else
        measure "$contract_bin" "$contract_out"; measure "$baseline_bin" "$baseline_out"
      fi
    done
  done
  echo "run $run/$RUNS done" >&2
done
python3 "$repo/benchmarks/baseline/analyse_micro.py" "$baseline_out" "$here/baseline-summary.tsv"
python3 "$repo/benchmarks/baseline/analyse_micro.py" "$contract_out" "$here/summary.tsv"
python3 "$here/compare.py" "$here/baseline-summary.tsv" "$here/summary.tsv" "$here/comparison.tsv"
cat "$here/comparison.tsv"
