#!/usr/bin/env bash
# Runs the JSON-RPC workloads on plain tokio, the turul-rt tokio backend and every native candidate, in one session, and
# writes rpc-micro.tsv (multi-thread), rpc-micro-ct.tsv (current-thread), rpc-mixed.tsv, rpc-allocations.tsv and
# rpc-usage.tsv (CPU time and peak memory of each process) here; rpc-env.tsv records the machine and revision.
# A run is a fresh process of every series in turn, in rotating order. Assumes a quiet machine and builds nothing while it
# measures.
#
# Usage: run_rpc.sh BIN_DIR   (BIN_DIR receives the built binaries)
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
bin="${1:?a directory for the built binaries}"
mkdir -p "$bin"

cd "$repo"
for counted in "" count-allocations; do
  suffix=${counted:+-counted}
  CARGO_TARGET_DIR="$bin/target-tokio$suffix" cargo build --release --quiet -p turul-rt-contract-harness ${counted:+--features $counted}
  CARGO_TARGET_DIR="$bin/target-native$suffix" cargo build --release --quiet -p turul-rt-contract-harness --no-default-features --features "native,turul-rt-native/experimental-reference-scheduler${counted:+,$counted}"
  (cd benchmarks/baseline/tokio-baseline && CARGO_TARGET_DIR="$bin/target-baseline$suffix" cargo build --release --quiet ${counted:+--features $counted})
done
benchmarks/baseline/env.sh > "$here/rpc-env.tsv"

series() {
  local suffix=$1 c
  printf '%s\n' "plain-tokio=$bin/target-baseline$suffix/release/tokio-baseline" "turul-tokio=$bin/target-tokio$suffix/release/turul-rt-contract-harness"
  for c in reference borrowed worker-local borrowed-slots worker-local-slots; do
    printf '%s\n' "$c=$bin/target-native$suffix/release/turul-rt-contract-harness@$c"
  done
}
timed=() counted=()
while IFS= read -r line; do timed+=("$line"); done < <(series "")
while IFS= read -r line; do counted+=("$line"); done < <(series -counted)

workloads=rpc/unary,rpc/unary_context,rpc/unary_per_request,rpc/concurrent,rpc/notify,rpc/batch,rpc/stream,rpc/cancel
cd "$here"
RUNS="${MICRO_RUNS:-7}" WORKLOADS="$workloads" python3 candidate_matrix.py rpc-micro.tsv "${timed[@]}"
RUNS="${SKEW_RUNS:-5}" WORKERS=4 WORKLOADS=rpc/mixed/0.4,rpc/mixed/0.7 python3 candidate_matrix.py rpc-mixed.tsv "${timed[@]}"
RUNS="${ALLOC_RUNS:-3}" WORKLOADS="$workloads" python3 candidate_matrix.py rpc-allocations.tsv "${counted[@]}"
RUNS="${USAGE_RUNS:-5}" WORKLOADS="$workloads" python3 process_usage.py rpc-usage.tsv "${timed[@]}"
FLAVOUR=ct RUNS="${MICRO_RUNS:-7}" WORKLOADS="$workloads" python3 candidate_matrix.py rpc-micro-ct.tsv "${timed[@]}"
