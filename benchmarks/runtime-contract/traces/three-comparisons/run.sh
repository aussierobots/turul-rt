#!/usr/bin/env bash
# `run.sh declare|check|run DIR`: the three comparisons of each scored load. DIR holds clean clones `turul-rt` and
# `turul-http` and the server built by the latter's `benchmarks/rpc/build.sh` at DIR/server.
#   declare  each arm once, for arms.json (`declare.py DIR/probe.tsv arms.json`), committed before the run
#   check    every reply of every load read whole, apart from any measurement, into DIR/check.tsv
#   run      ten paired rounds into DIR/rows.tsv: 4 s not measured, then 8.5 s measured
set -euo pipefail
mode=$1
W=$(cd "$2" && pwd)
ulimit -n 65536
export WORKERS=4 SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
unset WORKER_CPUS
export CONTROL_RATE=500 RUNS=1 WARM=4 DURATION=13
b=$W/server
declare -A S=(
  [native-default]="$b:default"
  [mixed-compute]="$b:default,PROFILE=mixed-compute"
  [io-responsive]="$b:default,PROFILE=io-responsive"
  [short-shared]="$b:default,TURN=tasks:7,BUSY_EVENTS=32,NEXT_TASK_SLOT=shared,NEXT_TASK_NEWEST=yes"
  [tokio-default]="$b"
  [tokio-e7-inplace]="$b,EVENT_INTERVAL=7,TURUL_RPC_BLOCK_IN_PLACE=1"
  [tokio-e7-global]="$b,EVENT_INTERVAL=7,GLOBAL_QUEUE_INTERVAL=7"
)
# Native default, the profile and the tuned arm, then Tokio default and tuned. An arm that is both is run once.
loads=(
  "mcp-long-30000 native-default mixed-compute tokio-default tokio-e7-inplace"
  "mcp-long-40000 native-default mixed-compute tokio-default tokio-e7-inplace"
  "a2a-live-50000 native-default io-responsive short-shared tokio-default tokio-e7-global"
  "a2a-live-100000 native-default io-responsive short-shared tokio-default tokio-e7-global"
  "combined-50000 native-default mixed-compute short-shared tokio-default tokio-e7-inplace"
  "combined-75000 native-default mixed-compute short-shared tokio-default tokio-e7-inplace"
  "mcp-stream-18600 native-default io-responsive short-shared tokio-default tokio-e7-global"
)
measure() { # ROUND LOAD STUDY OUT
  local round=$1 load=${2%% *} names specs=() name rate case
  read -ra names <<< "${2#* }"
  rate=${load##*-}
  case=${load%-*}-$(( (rate + 500) / 1000 ))k
  # Each pair of rounds runs one order and then its reverse, so no server always follows the same one.
  if (( round % 2 == 0 )); then
    local back=() i
    for (( i = ${#names[@]} - 1; i >= 0; i-- )); do back+=("${names[i]}"); done
    names=("${back[@]}")
  fi
  for name in "${names[@]}"; do specs+=("$name=${S[$name]}"); done
  local k=$(( (round - 1) / 2 % ${#specs[@]} ))
  rm -f "$W/round.tsv"
  RATES=$rate CASES=$case python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" "$3" "$W/round.tsv" "$b" \
    "${specs[@]:$k}" "${specs[@]:0:$k}" > /dev/null
  sed "s/\trun=1\t/\trun=$round\t/" "$W/round.tsv" >> "$4"
  rm "$W/round.tsv"
}
case $mode in
  declare) out=$W/probe.tsv rounds=1 study=agent; export DURATION=6 ;;
  check) out=$W/check.tsv rounds=1 study=check ;;
  run) out=$W/rows.tsv rounds=10 study=agent ;;
esac
rm -f "$out"
for r in $(seq "$rounds"); do
  for load in "${loads[@]}"; do measure "$r" "$load" "$study" "$out"; done
  echo "round $r $(date +%T)"
done
echo finished
