#!/usr/bin/env bash
# Runs every runtime candidate through the same workloads in one session and writes the candidate-*.tsv files here:
# the micro workloads, spawn cost at one site and at one to eight producers, worker scaling, burst size, and the
# yield and message-pair shapes, and tail latency under a skewed load. A run is a fresh process of every series in turn, so a drift in the machine reaches every
# series alike. Assumes a quiet machine and builds nothing while it measures.
#
# Usage: run_candidates.sh BIN_DIR   (BIN_DIR receives the three built binaries)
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
benchmarks/baseline/env.sh > "$here/candidate-env.tsv"

candidates="${CANDIDATES:-reference borrowed worker-local borrowed-slots worker-local-slots worker-local-handoff \
  worker-local-watched worker-local-selective owned owned-lending}"
micro=(plain-tokio="$plain" turul-tokio="$tokio")
sched=(plain-tokio="$plain":tokio turul-tokio="$tokio":turul)
for c in $candidates; do
  micro+=("$c=$native@$c")
  sched+=("$c=$native:turul@$c")
done
sched+=(direct-async-executor="$native":executor direct-first-party="$native":reclaimable-local)

cd "$here"
RUNS="${MICRO_RUNS:-7}" python3 candidate_matrix.py candidate-micro.tsv "${micro[@]}"
RUNS="${SCHED_RUNS:-7}" python3 integration_check.py candidate-sites.tsv "${sched[@]}"
RUNS="${SCHED_RUNS:-7}" python3 producer_scaling.py candidate-producers.tsv "${sched[@]}"
RUNS="${SCALE_RUNS:-5}" CELLS="2:producers4:trivial,4:producers4:trivial,8:producers4:trivial,12:producers4:trivial,18:producers4:trivial,4:inside:yields,18:inside:yields,4:inside:pingpong,18:inside:pingpong" \
  python3 integration_check.py candidate-workers.tsv "${sched[@]}"
RUNS="${SCHED_RUNS:-7}" SITES=producers4 PER_PRODUCER=64,128,256,257,512,1024 python3 producer_scaling.py candidate-bursts.tsv "${sched[@]}"
# Tail latency under a skewed open-loop load: 94% short requests, 5% heavy (1 ms), 1% control; four workers.
RUNS="${SKEW_RUNS:-5}" WORKERS=4 WORKLOADS='skew/{series}/shared/0.4,skew/{series}/shared/0.7' python3 candidate_matrix.py candidate-skew.tsv "${micro[@]}"
