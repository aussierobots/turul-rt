#!/usr/bin/env bash
# `run.sh declare|check|screen|confirm DIR`: what task classes and workers of their own add to the tuned arms. DIR holds
# clean clones `turul-rt` and `turul-http` and the server built by the latter's `benchmarks/rpc/build.sh` at DIR/server.
#   declare  each arm once, for arms.json (`declare.py DIR/probe.tsv arms.json`), committed before the screen
#   check    every reply of every load read whole, apart from any measurement, into DIR/check.tsv
#   screen   three rounds into DIR/screen.tsv, and the overload case into DIR/overload.tsv
#   confirm  ten rounds of the arms `pick.py` wrote to confirm.loads, into DIR/confirm.tsv and DIR/confirm-overload.tsv
# A load is 4 s not measured, then 8.5 s measured.
set -euo pipefail
mode=$1
W=$(cd "$2" && pwd)
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ulimit -n 65536
export WORKERS=4 SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
unset WORKER_CPUS
export CONTROL_RATE=500 RUNS=1 WARM=4 DURATION=13
b=$W/server
n=$b:default
short=TURN=tasks:7,BUSY_EVENTS=32,NEXT_TASK_SLOT=shared,NEXT_TASK_NEWEST=yes
# Computing calls classed so, with four workers for them; and control calls classed so, with one worker for them. All
# run on the same four processors.
cpu=TURUL_RPC_TASK_CLASSES=1,COMPUTE_WORKERS=4
control=TURUL_RPC_CONTROL_CLASS=1,CONTROL_WORKERS=1
global=$b,EVENT_INTERVAL=7,GLOBAL_QUEUE_INTERVAL=7
declare -A S=(
  [mixed-compute]="$n,PROFILE=mixed-compute"
  [mixed-compute-cpu]="$n,PROFILE=mixed-compute,$cpu"
  [mixed-compute-cpu-control]="$n,PROFILE=mixed-compute,$cpu,$control"
  [short-shared]="$n,$short"
  [short-shared-cpu]="$n,$short,$cpu"
  [short-shared-cpu-control]="$n,$short,$cpu,$control"
  [short-shared-control]="$n,$short,$control"
  [tokio-e7-inplace]="$b,EVENT_INTERVAL=7,TURUL_RPC_BLOCK_IN_PLACE=1"
  [tokio-e7-pool]="$b,EVENT_INTERVAL=7,TURUL_RPC_COMPUTE_WORKERS=4"
  [tokio-e7-global]="$global"
  [tokio-e7-global-pool]="$global,TURUL_RPC_COMPUTE_WORKERS=4"
)
# Each load with its arms: the current best native arm first. `a2a-live`'s computing yields, so `block_in_place` has
# nothing to hand on there; `mcp-stream` computes nothing, so only the control class applies to it.
computing="mixed-compute mixed-compute-cpu mixed-compute-cpu-control tokio-e7-inplace tokio-e7-pool"
a2a="short-shared short-shared-cpu short-shared-cpu-control tokio-e7-global tokio-e7-global-pool"
combined="short-shared short-shared-cpu short-shared-cpu-control tokio-e7-inplace tokio-e7-pool"
loads=(
  "mcp-long-30000 $computing" "mcp-long-40000 $computing"
  "a2a-live-50000 $a2a" "a2a-live-100000 $a2a"
  "combined-50000 $combined" "combined-75000 $combined"
  "mcp-stream-18600 short-shared short-shared-control tokio-e7-global"
)
overload=$computing
measure() { # ROUND LOAD STUDY OUT
  local round=$1 load=${2%% *} names specs=() name rate case
  read -ra names <<< "${2#* }"
  if [[ $load == overload ]]; then
    case=overload rate=
  else
    rate=${load##*-}
    case=${load%-*}-$(( (rate + 500) / 1000 ))k
  fi
  # Each pair of rounds runs one order and then its reverse, so no server always follows the same one.
  if (( round % 2 == 0 )); then
    local back=() i
    for (( i = ${#names[@]} - 1; i >= 0; i-- )); do back+=("${names[i]}"); done
    names=("${back[@]}")
  fi
  for name in "${names[@]}"; do specs+=("$name=${S[$name]}"); done
  local k=$(( (round - 1) / 2 % ${#specs[@]} ))
  rm -f "$W/round.tsv"
  env ${rate:+RATES=$rate} CASES="$case" python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" "$3" "$W/round.tsv" "$b" \
    "${specs[@]:$k}" "${specs[@]:0:$k}" > /dev/null
  sed "s/\trun=1\t/\trun=$round\t/" "$W/round.tsv" >> "$4"
  rm "$W/round.tsv"
}
rounds() { # COUNT OUT OVERLOAD_OUT
  rm -f "$2" "$3"
  for r in $(seq "$1"); do
    for load in "${loads[@]}"; do measure "$r" "$load" agent "$2"; done
    [[ -z $overload ]] || measure "$r" "overload $overload" mixed "$3"
    echo "round $r $(date +%T)"
  done
}
case $mode in
  declare) export DURATION=6; rm -f "$W/probe.tsv"; overload=; for load in "${loads[@]}"; do measure 1 "$load" agent "$W/probe.tsv"; done ;;
  check) rm -f "$W/check.tsv"; for load in "${loads[@]}"; do measure 1 "$load" check "$W/check.tsv"; done ;;
  screen) rounds 3 "$W/screen.tsv" "$W/overload.tsv" ;;
  confirm)
    mapfile -t loads < <(grep -v '^overload ' "$HERE/confirm.loads")
    overload=$(sed -n 's/^overload //p' "$HERE/confirm.loads")
    rounds 10 "$W/confirm.tsv" "$W/confirm-overload.tsv" ;;
esac
echo finished
