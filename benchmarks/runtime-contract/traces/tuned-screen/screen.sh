#!/usr/bin/env bash
# `screen.sh declare DIR` probes every arm once, for what it runs with. `screen.sh ROUNDS DIR` screens them.
# `screen.sh confirm DIR` runs ten rounds of the arm chosen for each side and load, into DIR/confirm.tsv.
# DIR holds clean clones `turul-rt` and `turul-http` and the server built by the latter's `benchmarks/rpc/build.sh`
# at DIR/server. Five arms a side at most. Rows into DIR/rows.tsv, or DIR/probe.tsv for `declare`.
set -euo pipefail
W=$(cd "$2" && pwd)
ulimit -n 65536
export WORKERS=4 SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
unset WORKER_CPUS
b=$W/server
n=$b:default
short=TURN=tasks:7,BUSY_EVENTS=32
declare -A S=(
  [balanced]="$n,PROFILE=balanced"
  [mixed-compute]="$n,PROFILE=mixed-compute"
  [io-responsive]="$n,PROFILE=io-responsive"
  [short-shared]="$n,$short,NEXT_TASK_SLOT=shared,NEXT_TASK_NEWEST=yes"
  [short-private]="$n,$short,NEXT_TASK_SLOT=private,NEXT_TASK_NEWEST=yes"
  [mixed-isolated]="$n,PROFILE=mixed-compute,COMPUTE_WORKERS=4,TURUL_RPC_TASK_CLASSES=1"
  [tokio-default]="$b"
  [tokio-e7]="$b,EVENT_INTERVAL=7"
  [tokio-cap]="$b,BUSY_EVENTS=32"
  [tokio-e7-cap]="$b,EVENT_INTERVAL=7,BUSY_EVENTS=32"
  [tokio-e7-global]="$b,EVENT_INTERVAL=7,GLOBAL_QUEUE_INTERVAL=7"
  [tokio-e7-inplace]="$b,EVENT_INTERVAL=7,TURUL_RPC_BLOCK_IN_PLACE=1"
  [tokio-e7-pool]="$b,EVENT_INTERVAL=7,TURUL_RPC_COMPUTE_WORKERS=4"
  [tokio-e7-cap-pool]="$b,EVENT_INTERVAL=7,BUSY_EVENTS=32,TURUL_RPC_COMPUTE_WORKERS=4"
)
computing_tokio=(tokio-e7 tokio-e7-cap tokio-e7-inplace tokio-e7-pool tokio-e7-cap-pool)
mcp=(balanced mixed-compute short-shared short-private mixed-isolated "${computing_tokio[@]}")
a2a=(balanced io-responsive short-shared short-private tokio-default tokio-e7 tokio-cap tokio-e7-cap tokio-e7-global)
combined=("${mcp[@]}")
out=$W/rows.tsv
rounds=$1
if [[ $1 == confirm ]]; then
  # The arms `pick.py` chose from the screen's rows.
  mcp=(mixed-compute tokio-e7-inplace)
  a2a=(short-shared tokio-e7-global)
  combined=(short-shared tokio-e7-inplace)
  out=$W/confirm.tsv
  rounds=10
  rm -f "$out"
fi

measure() { # ROUND CASE RATE NAME...
  local round=$1 case=$2 rate=$3
  shift 3
  local names=("$@") specs=() name i
  if (( round % 2 == 0 )); then
    names=()
    for (( i = $#; i > 0; i-- )); do names+=("${!i}"); done
  fi
  for name in "${names[@]}"; do specs+=("$name=${S[$name]}"); done
  # Each pair of rounds starts a third of the way further along the arms.
  local k=$(( (round - 1) / 2 * ${#specs[@]} / 3 % ${#specs[@]} ))
  CONTROL_RATE=500 RUNS=1 DURATION=${DURATION:-8} WARM=4 RATES="$rate" CASES="$case" \
    python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" agent "$W/round.tsv" "$b" \
    "${specs[@]:$k}" "${specs[@]:0:$k}" > /dev/null
  sed "s/\trun=1\t/\trun=$round\t/" "$W/round.tsv" >> "$out"
  rm "$W/round.tsv"
}

if [[ $1 == declare ]]; then
  out=$W/probe.tsv
  rm -f "$out"
  export DURATION=3
  measure 1 mcp-long-30k 30000 "${mcp[@]}"
  measure 1 a2a-live-50k 50000 "${a2a[@]}"
  exit
fi

for r in $(seq "$rounds"); do
  for rate in 30000 40000; do
    measure "$r" "mcp-long-$(( rate / 1000 ))k" "$rate" "${mcp[@]}"
  done
  for rate in 50000 100000; do
    measure "$r" "a2a-live-$(( rate / 1000 ))k" "$rate" "${a2a[@]}"
  done
  for rate in 50000 75000; do
    measure "$r" "combined-$(( rate / 1000 ))k" "$rate" "${combined[@]}"
  done
  echo "round $r $(date +%T)"
done
echo finished
