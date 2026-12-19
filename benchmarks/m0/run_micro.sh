#!/usr/bin/env bash
# ADR-001 M0b microbenchmarks: every workload, both scheduler flavours, RUNS independent processes
# each (fresh runtime per process), after the harness's own warm-up. Quiet machine assumed: close
# other load before running. Writes raw-micro-samples.tsv and then runs analyse_micro.py.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
RUNS="${RUNS:-5}"
WORKERS="${WORKERS:-6}"
export CARGO_TARGET_DIR="$here/.inputs/target/tokio-baseline"
(cd "$here/tokio-baseline" && cargo build --release --quiet)
bin="$CARGO_TARGET_DIR/release/m0-tokio-baseline"
out="$here/raw-micro-samples.tsv"
printf 'run\tworkload\tflavour\tunit\tvalue\n' > "$out"
for run in $(seq 1 "$RUNS"); do
  for workload in runtime_init spawn_join wake_pingpong mpsc_throughput broadcast_fanout timer_accuracy cancel_latency idle_memory; do
    for flavour in mt ct; do
      "$bin" "$workload" "$flavour" "$WORKERS" | awk -v r="$run" '{print r "\t" $0}' >> "$out"
    done
  done
  echo "run $run/$RUNS done" >&2
done
python3 "$here/analyse_micro.py" "$out" "$here/micro-summary.tsv"
cat "$here/micro-summary.tsv"
