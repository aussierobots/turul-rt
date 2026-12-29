#!/usr/bin/env bash
# `run.sh declare DIR` probes every arm once, for what it runs with. `run.sh ROUNDS DIR` runs them.
# DIR holds clean clones `turul-rt` and `turul-http` and the server built by the latter's `benchmarks/rpc/build.sh`
# at DIR/server. Three arms a load: the tuned native setting stealing one task and stealing half a queue, and the
# tuned Tokio arm. Each pair of rounds runs one order and then its reverse, and the first server rotates.
# Rows into DIR/rows.tsv, or DIR/probe.tsv for `declare`.
set -euo pipefail
W=$(cd "$2" && pwd)
ulimit -n 65536
export WORKERS=4 SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
unset WORKER_CPUS
b=$W/server
short=TURN=tasks:7,BUSY_EVENTS=32,NEXT_TASK_SLOT=shared,NEXT_TASK_NEWEST=yes
declare -A S=(
  [mixed-compute-one]="$b:default,PROFILE=mixed-compute,STEAL=one"
  [mixed-compute-half]="$b:default,PROFILE=mixed-compute,STEAL=half"
  [short-shared-one]="$b:default,$short,STEAL=one"
  [short-shared-half]="$b:default,$short,STEAL=half"
  [tokio-e7-inplace]="$b,EVENT_INTERVAL=7,TURUL_RPC_BLOCK_IN_PLACE=1"
  [tokio-e7-global]="$b,EVENT_INTERVAL=7,GLOBAL_QUEUE_INTERVAL=7"
)
mcp=(mixed-compute-one mixed-compute-half tokio-e7-inplace)
a2a=(short-shared-one short-shared-half tokio-e7-global)
combined=(short-shared-one short-shared-half tokio-e7-inplace)
out=$W/rows.tsv
rounds=$1

measure() { # ROUND CASE RATE NAME...
  local round=$1 case=$2 rate=$3
  shift 3
  local names=("$@") specs=() name i
  if (( round % 2 == 0 )); then
    names=()
    for (( i = $#; i > 0; i-- )); do names+=("${!i}"); done
  fi
  for name in "${names[@]}"; do specs+=("$name=${S[$name]}"); done
  local k=$(( (round - 1) / 2 % ${#specs[@]} ))
  CONTROL_RATE=500 RUNS=1 DURATION=${DURATION:-8} WARM=4 RATES="$rate" CASES="$case" \
    python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" agent "$W/round.tsv" "$b" \
    "${specs[@]:$k}" "${specs[@]:0:$k}" > /dev/null
  sed "s/\trun=1\t/\trun=$round\t/" "$W/round.tsv" >> "$out"
  rm "$W/round.tsv"
}

all() { # ROUND
  for rate in 30000 40000; do measure "$1" "mcp-long-$(( rate / 1000 ))k" "$rate" "${mcp[@]}"; done
  for rate in 50000 100000; do measure "$1" "a2a-live-$(( rate / 1000 ))k" "$rate" "${a2a[@]}"; done
  for rate in 50000 75000; do measure "$1" "combined-$(( rate / 1000 ))k" "$rate" "${combined[@]}"; done
}

if [[ $1 == declare ]]; then
  out=$W/probe.tsv
  rm -f "$out"
  all 1
  exit
fi

for r in $(seq "$rounds"); do
  all "$r"
  echo "round $r $(date +%T)"
done
echo finished
