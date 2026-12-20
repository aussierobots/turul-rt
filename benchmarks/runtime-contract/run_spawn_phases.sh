#!/usr/bin/env bash
# Splits spawn-and-join on the multi-thread runtime into its spawning and joining time, for plain tokio, plain tokio
# carrying the contract's two extra allocations, and the contract (crates/turul-rt-tokio/tests/spawn_phases.rs). RUNS
# independent processes. Writes spawn-phases.tsv here: run, series, spawn_ns_per_task, join_ns_per_task.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
RUNS="${RUNS:-7}"

cd "$repo"
cargo test --release --quiet -p turul-rt-tokio --test spawn_phases --no-run 2>/dev/null
printf 'run\tseries\tspawn_ns_per_task\tjoin_ns_per_task\n' > "$here/spawn-phases.tsv"
for run in $(seq 1 "$RUNS"); do
  cargo test --release --quiet -p turul-rt-tokio --test spawn_phases -- --ignored --nocapture 2>/dev/null |
    awk -F'\t' -v r="$run" 'NF == 3 && $1 != "series" {print r "\t" $0}' >> "$here/spawn-phases.tsv"
done
python3 - "$here/spawn-phases.tsv" <<'PY'
import csv, statistics, sys
rows = list(csv.DictReader(open(sys.argv[1]), delimiter="\t"))
for series in dict.fromkeys(r["series"] for r in rows):
    mine = [r for r in rows if r["series"] == series]
    print(series, "spawn", statistics.median(float(r["spawn_ns_per_task"]) for r in mine),
          "join", statistics.median(float(r["join_ns_per_task"]) for r in mine))
PY
