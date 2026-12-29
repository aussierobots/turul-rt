#!/usr/bin/env bash
# `run.sh ROUNDS DIR`: DIR holds clean clones `turul-rt` and `turul-http` and the server built by the latter's
# `benchmarks/rpc/build.sh` at DIR/server. Five arms: native with no setting, stealing half a queue, the
# `owned-lending` scheduler, Tokio's defaults and Tokio with an event interval of 7. Each pair of rounds runs one
# order and then its reverse, and the first server rotates. Rows into DIR/rows.tsv.
set -euo pipefail
W=$(cd "$2" && pwd)
ulimit -n 65536
export WORKERS=4 SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
unset WORKER_CPUS
b=$W/server
declare -A S=(
  [native]="$b:default"
  [steal-half]="$b:default,STEAL=half"
  [owned-lending]="$b:default,CANDIDATE=owned-lending"
  [tokio-default]="$b"
  [tokio-e7]="$b,EVENT_INTERVAL=7"
)
ARMS=(native steal-half owned-lending tokio-default tokio-e7)

measure() { # ROUND CASE RATE
  local round=$1 case=$2 rate=$3 names=("${ARMS[@]}") specs=() name i
  if (( round % 2 == 0 )); then
    names=()
    for (( i = ${#ARMS[@]} - 1; i >= 0; i-- )); do names+=("${ARMS[i]}"); done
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
  measure "$r" mcp-long-30k 30000
  measure "$r" a2a-live-50k 50000
  measure "$r" a2a-live-100k 100000
  measure "$r" combined-50k 50000
  echo "round $r $(date +%T)"
done
echo finished
