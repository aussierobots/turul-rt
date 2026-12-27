#!/usr/bin/env bash
# `run.sh screen ROUNDS`, or `run.sh confirm mask|pinned ROUNDS` with MIXED_NATIVE, MIXED_TOKIO, IO_NATIVE and IO_TOKIO
# naming the chosen candidates, then `run.sh capacity ROUNDS` with the same four. The first server rotates by round.
# Rows into screen.tsv, confirm-PLACEMENT.tsv or capacity.tsv.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
ulimit -n 65536
export WORKERS=4 SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
unset WORKER_CPUS
n=$W/bin/native t=$W/bin/tokio
declare -A S=(
  [native-default]="$n:default"
  [native-preset]="$n:default,PROFILE=mixed-compute"
  [native-tuned]="$n:default,CANDIDATE=worker-local-slots,TURN=tasks:7,BUSY_EVENTS=32"
  [native-slots-adaptive]="$n:default,CANDIDATE=worker-local-slots,TURN=adaptive:50"
  [native-short]="$n:default,TURN=tasks:7,BUSY_EVENTS=32"
  [native-slots]="$n:default,CANDIDATE=worker-local-slots,TURN=tasks:7"
  [native-tuned-pool]="$n:default,CANDIDATE=worker-local-slots,TURN=tasks:7,BUSY_EVENTS=32,TURUL_RPC_COMPUTE_WORKERS=4"
  [tokio-default]="$t"
  [tokio-e7]="$t,EVENT_INTERVAL=7"
  [tokio-cap]="$t,BUSY_EVENTS=32"
  [tokio-e7-cap]="$t,EVENT_INTERVAL=7,BUSY_EVENTS=32"
  [tokio-e7-global]="$t,EVENT_INTERVAL=7,GLOBAL_QUEUE_INTERVAL=7"
  [tokio-e7-pool]="$t,EVENT_INTERVAL=7,TURUL_RPC_COMPUTE_WORKERS=4"
  [tokio-e7-cap-pool]="$t,EVENT_INTERVAL=7,BUSY_EVENTS=32,TURUL_RPC_COMPUTE_WORKERS=4"
  [tokio-e7-inplace]="$t,EVENT_INTERVAL=7,TURUL_RPC_BLOCK_IN_PLACE=1"
)

measure() { # OUT ROUND CASE RATE NAME...
  local out=$1 round=$2 case=$3 rate=$4
  shift 4
  local specs=() name
  for name in "$@"; do specs+=("$name=${S[$name]}"); done
  local k=$(( (round - 1) % ${#specs[@]} ))
  CONTROL_RATE=500 RUNS=1 DURATION=8 WARM=2 RATES="$rate" CASES="$case" \
    python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" agent "$W/round.tsv" "$t" \
    "${specs[@]:$k}" "${specs[@]:0:$k}" > /dev/null
  sed "s/\trun=1\t/\trun=$round\t/" "$W/round.tsv" >> "$W/$out"
  rm "$W/round.tsv"
}

case $1 in
  screen)
    # The threads of the server that hands its worker on when a handler computes.
    while sleep 1; do
      for p in $(pgrep -f 'bin/tokio serve'); do
        grep -qz TURUL_RPC_BLOCK_IN_PLACE "/proc/$p/environ" && awk '/^Threads/ {print $2}' "/proc/$p/status"
      done >> "$W/threads-inplace.txt" 2> /dev/null
    done &
    sampler=$!
    trap 'kill $sampler' EXIT
    for r in $(seq "$2"); do
      measure screen.tsv "$r" mcp-long-60k 60000 native-preset native-tuned native-slots-adaptive native-short \
        native-tuned-pool tokio-default tokio-e7 tokio-e7-pool tokio-e7-cap-pool tokio-e7-inplace
      measure screen.tsv "$r" a2a-live-100k 100000 native-default native-tuned native-short native-slots \
        native-slots-adaptive tokio-default tokio-e7 tokio-cap tokio-e7-cap tokio-e7-global
      echo "round $r $(date +%T)"
    done
    ;;
  confirm)
    placement=$2
    [[ $placement == pinned ]] && export WORKER_CPUS=0,1,2,3
    out=confirm-$placement.tsv
    mixed=("$MIXED_NATIVE" "$MIXED_TOKIO")
    io=("$IO_NATIVE" "$IO_TOKIO")
    S[tokio-research]="$W/bin/tokio-unstable${S[$MIXED_TOKIO]#"$t"},EAGER_DRIVER_HANDOFF=1"
    for r in $(seq "$3"); do
      for rate in 30000 60000; do
        mapfile -t servers < <(printf '%s\n' native-default tokio-default "${mixed[@]}" tokio-e7-cap-pool tokio-research | awk '!seen[$0]++')
        measure "$out" "$r" "mcp-long-$(( rate / 1000 ))k" "$rate" "${servers[@]}"
      done
      for rate in 50000 100000; do
        mapfile -t servers < <(printf '%s\n' native-default tokio-default "${io[@]}" | awk '!seen[$0]++')
        measure "$out" "$r" "a2a-live-$(( rate / 1000 ))k" "$rate" "${servers[@]}"
        mapfile -t servers < <(printf '%s\n' native-default tokio-default "${mixed[@]}" tokio-e7-cap-pool | awk '!seen[$0]++')
        measure "$out" "$r" "combined-$(( rate / 1000 ))k" "$rate" "${servers[@]}"
      done
      echo "round $r $(date +%T)"
    done
    ;;
  capacity)
    # One server at a time, so that each row carries how busy the load generator's processors were while it ran.
    busy() {
      awk -v cpus="$LOAD_CPUS" 'BEGIN { split(cpus, c, ","); for (i in c) want["cpu" c[i]] = 1 }
        $1 in want { for (i = 2; i <= 9; i++) total += $i; idle += $5 + $6 }
        END { print total, idle }' /proc/stat
    }
    step() { # ROUND CASE RATE NAME
      local before after
      read -r -a before <<< "$(busy)"
      : > "$W/step.tsv"
      measure step.tsv "$1" "$2" "$3" "$4"
      read -r -a after <<< "$(busy)"
      local used=$(( 100 - 100 * (after[1] - before[1]) / (after[0] - before[0]) ))
      sed "s/$/\tload_busy=$used/" "$W/step.tsv" >> "$W/capacity.tsv"
      rm "$W/step.tsv"
    }
    for r in $(seq "$2"); do
      mapfile -t servers < <(printf '%s\n' native-default tokio-default "$MIXED_NATIVE" "$MIXED_TOKIO" | awk '!seen[$0]++')
      for rate in 60000 80000 100000 120000; do
        for name in "${servers[@]}"; do step "$r" "mcp-long-$(( rate / 1000 ))k" "$rate" "$name"; done
      done
      mapfile -t servers < <(printf '%s\n' native-default tokio-default "$IO_NATIVE" "$IO_TOKIO" | awk '!seen[$0]++')
      for rate in 100000 150000 200000 250000 300000; do
        for name in "${servers[@]}"; do step "$r" "a2a-live-$(( rate / 1000 ))k" "$rate" "$name"; done
      done
      echo "round $r $(date +%T)"
    done
    ;;
esac
echo finished
