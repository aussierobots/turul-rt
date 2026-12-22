#!/usr/bin/env bash
# The HTTP comparison of every work-sharing scheduler with Tokio, run with the harnesses of the turul-http repository at
# fixed revisions of both repositories, in clones of its own. Writes the result files beside this script. Needs a quiet
# machine; takes a little over an hour.
#
# Usage: measure.sh WORK_DIR TURUL_RT_REV TURUL_HTTP_REV BEFORE_REV
#   WORK_DIR holds the clones and build directories. BEFORE_REV is the turul-rt revision that the adapter comparison
#   sets against TURUL_RT_REV. TURUL_HTTP_REPO names the repository to clone turul-http from.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
work="${1:?a directory to work in}" rt="${2:?a turul-rt revision}" http="${3:?a turul-http revision}" before="${4:?a turul-rt revision to compare with}"
http_repo="${TURUL_HTTP_REPO:-$repo/../turul-http}"
# The owned schedulers are left out: the server places no connections, so one worker would take them all.
candidates="reference borrowed worker-local borrowed-slots worker-local-slots worker-local-handoff worker-local-watched worker-local-selective"

clone() { # directory turul-rt-revision
  rm -rf "$1"
  mkdir -p "$1"
  git clone -q "$repo" "$1/turul-rt"
  git -C "$1/turul-rt" checkout -q --detach "$2"
  git clone -q "$http_repo" "$1/turul-http"
  git -C "$1/turul-http" checkout -q --detach "$http"
}
clone "$work/now" "$rt"
clone "$work/before" "$before"

in_clone() { # side command...
  local side=$1
  shift
  (cd "$work/$side/turul-http" && CARGO_TARGET_DIR="$work/target-$side" env "$@")
}

step() { printf '== %s %s\n' "$(date +%H:%M)" "$*"; }

wanted() { [[ " ${STEPS:-immediate saturation offered adapter} " == *" $1 "* ]]; }

if wanted immediate; then
  step "immediate requests, 1,000 clients"
  in_clone now CANDIDATES="$candidates" WORKLOADS=immediate LEVELS=1000 RUNS=5 DURATION=10 benchmarks/concurrency/run.sh candidates
  cp "$work/now/turul-http/benchmarks/concurrency/candidates.tsv" "$here/immediate.tsv"
  cp "$work/now/turul-http/benchmarks/concurrency/candidates.env" "$here/immediate.env"
fi

if wanted saturation; then
  step "JSON-RPC at saturation"
  in_clone now SERVERS="tokio $candidates" TRANSPORTS=http WORKLOADS="unary concurrent stream mixed" RUNS=3 DURATION=8 \
    OUT="$here/saturation.tsv" benchmarks/rpc/run.sh capacity
fi

if wanted offered; then
  step "JSON-RPC at equal offered loads"
  # The load generator of this study is the native build, so it is taken from the revision under test. Five runs: the
  # tail latency of a run on this host can differ a hundredfold from the next.
  in_clone now SERVERS="tokio $candidates" RUNS=5 DURATION=8 OUT="$here/offered.tsv" benchmarks/rpc/run.sh offered
fi

if wanted adapter; then
  step "the socket adapter, before and now in turn"
  : > "$here/adapter.tsv"
  for round in 1 2 3; do
    for side in before now; do
      in_clone "$side" SERVERS="reference worker-local worker-local-watched" TRANSPORTS=http \
        WORKLOADS="unary concurrent stream mixed" RUNS=1 DURATION=8 OUT="$work/adapter-$side.tsv" benchmarks/rpc/run.sh capacity
      sed "s/^/side=$side	round=$round	/" "$work/adapter-$side.tsv" >> "$here/adapter.tsv"
      cp "$work/adapter-$side.env" "$here/adapter-$side.env"
    done
  done
fi

# Not run by default: one Tokio server under the load generator built before and built now, to tell what a change to the
# sockets does to a process that opens connections.
if wanted load-generator; then
  step "the load generator, before and now against one server"
  : > "$here/${LOAD_GENERATOR_OUT:-load-generator.tsv}"
  for round in 1 2 3 4 5 6; do
    for side in before now; do
      in_clone "$side" SERVERS=tokio RUNS=1 DURATION=8 LOADS="concurrent:115000 stream:16000 mixed:65000" \
        OUT="$work/driver-$side.tsv" benchmarks/rpc/run.sh offered
      sed "s/^/driver=$side	round=$round	/" "$work/driver-$side.tsv" >> "$here/${LOAD_GENERATOR_OUT:-load-generator.tsv}"
      # The environment names the revision the load generator was built from.
      [ "$side" = now ] && out=${LOAD_GENERATOR_OUT:-load-generator.tsv} && cp "$work/driver-now.env" "$here/${out%.tsv}.env"
    done
  done
fi
step done
