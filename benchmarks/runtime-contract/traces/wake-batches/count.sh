#!/usr/bin/env bash
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
ulimit -n 65536
export SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
unset WORKER_CPUS
n=$W/bin/counted t=$W/bin/tokio
for spec in "plain=$n:default" "short=$n:default,TURN=tasks:7,BUSY_EVENTS=32" \
  "short-private=$n:default,TURN=tasks:7,BUSY_EVENTS=32,NEXT_TASK_SLOT=private,NEXT_TASK_NEWEST=yes"; do
  rm -f $W/counts.*
  WORKERS=4 CONTROL_RATE=500 RUNS=1 DURATION=8 WARM=2 RATES=100000 CASES=a2a-live-100k \
    python3 -I $W/turul-http/benchmarks/rpc/ceiling.py agent $W/round.tsv "$t" "$spec" > /dev/null
  echo "== ${spec%%=*}"
  cat $W/counts.* ; echo
  grep -o "per_s=[0-9]*\|control_p99_us=[0-9]*\|stream_p99_us=[0-9]*" $W/round.tsv | head -3 | tr "\n" " "; echo
  rm -f $W/round.tsv
done
