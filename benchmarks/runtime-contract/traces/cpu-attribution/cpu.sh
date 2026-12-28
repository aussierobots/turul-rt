#!/usr/bin/env bash
# `cpu.sh stat ROUNDS` or `cpu.sh record`: each server under the harness's own load at a rate all of them hold, with
# perf attached to the serving process for six seconds of it. `stat` counts; `record` samples with call stacks.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
cd "$W"
mkdir -p out
ulimit -n 65536
export WORKERS=4 SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
n=$W/bin/native t=$W/bin/tokio
declare -A S=(
  [native-default]="$n:default"
  [native-io]="$n:default,PROFILE=io-responsive"
  [native-mixed]="$n:default,PROFILE=mixed-compute"
  [tokio-default]="$t"
  [tokio-e7]="$t,EVENT_INTERVAL=7"
  [tokio-inplace]="$t,EVENT_INTERVAL=7,TURUL_RPC_BLOCK_IN_PLACE=1"
)
EVENTS=task-clock,instructions:u,instructions:k,cycles:u,cycles:k,context-switches,cpu-migrations
measure() { # MODE ROUND CASE RATE NAME
  local mode=$1 round=$2 case=$3 rate=$4 name=$5 harness pid
  CONTROL_RATE=500 RUNS=1 DURATION=12 WARM=2 RATES=$rate CASES=$case \
    python3 -I turul-http/benchmarks/rpc/ceiling.py agent round.tsv "$t" "$name=${S[$name]}" > /dev/null &
  harness=$!
  until pgrep -x oha > /dev/null; do sleep 0.2; done
  sleep 3
  pid=$(pgrep -f 'bin/(native|tokio) serve' | head -1)
  if [ "$mode" = stat ]; then
    perf stat -x ';' -e $EVENTS -p "$pid" -o "out/$case.$name.$round.stat" -- sleep 6
  else
    perf record -q -F 999 --call-graph=fp -p "$pid" -o "out/$case.$name.perf" -- sleep 6 2>> out/record.err
  fi
  wait $harness
  sed "s/\trun=1\t/\trun=$round\t/" round.tsv >> "out/$mode.tsv"
  rm round.tsv
}
for r in $(seq "${2:-1}"); do
  for name in native-default native-io tokio-default tokio-e7; do measure "$1" "$r" a2a-live-100k 100000 "$name"; done
  for name in native-default native-mixed tokio-default tokio-inplace; do measure "$1" "$r" mcp-long-60k 60000 "$name"; done
  echo "round $r $(date +%T)"
done
