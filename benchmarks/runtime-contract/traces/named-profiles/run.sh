#!/usr/bin/env bash
# `run.sh ROUNDS`, beside `setup.sh` and `inplace.py` of ../qualification and its binaries. Native is selected by profile
# name and nothing else. The first server rotates by round. Rows into confirm-mask.tsv.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
ulimit -n 65536
export WORKERS=4 SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
unset WORKER_CPUS
n=$W/bin/native t=$W/bin/tokio
declare -A S=(
  [balanced]="$n:default,PROFILE=balanced"
  [mixed-compute]="$n:default,PROFILE=mixed-compute"
  [io-responsive]="$n:default,PROFILE=io-responsive"
  [tokio-default]="$t"
  [tokio-e7]="$t,EVENT_INTERVAL=7"
  [tokio-e7-cap-pool]="$t,EVENT_INTERVAL=7,BUSY_EVENTS=32,TURUL_RPC_COMPUTE_WORKERS=4"
  [tokio-e7-inplace]="$t,EVENT_INTERVAL=7,TURUL_RPC_BLOCK_IN_PLACE=1"
)

measure() { # ROUND CASE RATE NAME...
  local round=$1 case=$2 rate=$3
  shift 3
  local specs=() name
  for name in "$@"; do specs+=("$name=${S[$name]}"); done
  local k=$(( (round - 1) % ${#specs[@]} ))
  CONTROL_RATE=500 RUNS=1 DURATION=8 WARM=2 RATES="$rate" CASES="$case" \
    python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" agent "$W/round.tsv" "$t" \
    "${specs[@]:$k}" "${specs[@]:0:$k}" > /dev/null
  sed "s/\trun=1\t/\trun=$round\t/" "$W/round.tsv" >> "$W/confirm-mask.tsv"
  rm "$W/round.tsv"
}

for r in $(seq "$1"); do
  for rate in 30000 60000; do
    measure "$r" "mcp-long-$(( rate / 1000 ))k" "$rate" balanced mixed-compute tokio-default tokio-e7-inplace tokio-e7-cap-pool
  done
  for rate in 50000 100000; do
    measure "$r" "a2a-live-$(( rate / 1000 ))k" "$rate" balanced io-responsive tokio-default tokio-e7
    measure "$r" "combined-$(( rate / 1000 ))k" "$rate" balanced mixed-compute tokio-default tokio-e7-inplace tokio-e7-cap-pool
  done
  echo "round $r $(date +%T)"
done
echo finished
