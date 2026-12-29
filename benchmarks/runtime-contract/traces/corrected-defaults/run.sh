#!/usr/bin/env bash
# `run.sh ROUNDS DIR`: DIR holds clean clones `turul-rt` and `turul-http`, the server built by the latter's
# `benchmarks/rpc/build.sh` at DIR/server. Native is selected by profile name and nothing else, Tokio is left at its
# defaults. The first server rotates by round. Rows into DIR/rows.tsv.
set -euo pipefail
W=$(cd "$2" && pwd)
ulimit -n 65536
export WORKERS=4 SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
unset WORKER_CPUS
b=$W/server
cp "$(dirname "$0")/arms.json" "$W/arms.json" 2>/dev/null || [ -f "$W/arms.json" ]
declare -A S=(
  [balanced]="$b:default,PROFILE=balanced"
  [mixed-compute]="$b:default,PROFILE=mixed-compute"
  [io-responsive]="$b:default,PROFILE=io-responsive"
  [tokio-default]="$b"
)

measure() { # ROUND CASE RATE NAME...
  local round=$1 case=$2 rate=$3
  shift 3
  # Each pair of rounds runs one order and then its reverse, so no server always follows the same one.
  local names=("$@") specs=() name i
  if (( round % 2 == 0 )); then
    names=()
    for (( i = $#; i > 0; i-- )); do names+=("${!i}"); done
  fi
  for name in "${names[@]}"; do specs+=("$name=${S[$name]}"); done
  local k=$(( (round - 1) / 2 % ${#specs[@]} ))
  CONTROL_RATE=500 RUNS=1 DURATION=8 WARM=4 RATES="$rate" CASES="$case" \
    python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" agent "$W/round.tsv" "$b" \
    "${specs[@]:$k}" "${specs[@]:0:$k}" > /dev/null
  sed "s/\trun=1\t/\trun=$round\t/" "$W/round.tsv" >> "$W/rows.tsv"
  rm "$W/round.tsv"
}

for r in $(seq "$1"); do
  for rate in 30000 60000; do
    measure "$r" "mcp-long-$(( rate / 1000 ))k" "$rate" balanced mixed-compute tokio-default
  done
  for rate in 50000 100000; do
    measure "$r" "a2a-live-$(( rate / 1000 ))k" "$rate" balanced io-responsive tokio-default
    measure "$r" "combined-$(( rate / 1000 ))k" "$rate" balanced mixed-compute tokio-default
  done
  echo "round $r $(date +%T)"
done
echo finished
