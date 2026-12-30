#!/usr/bin/env bash
# `run.sh ROUNDS DIR`: DIR holds clean clones `turul-rt` and `turul-http` and the server built by the latter's
# `benchmarks/rpc/build.sh` at DIR/server. Does looking at sockets sooner close the status request's p99 beside
# streams? Uninstrumented, four workers. Rows into DIR/rows.tsv.
set -euo pipefail
W=$(cd "$2" && pwd)
ulimit -n 65536
unset WORKER_CPUS
export WORKERS=4 SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
export CONTROL_RATE=500 RUNS=1 DURATION=13 WARM=4
b=$W/server
arms=("native=$b:default" "native-turn=$b:default,TURN=tasks:7"
      "native-tuned=$b:default,TURN=tasks:7,BUSY_EVENTS=32,NEXT_TASK_SLOT=shared,NEXT_TASK_NEWEST=yes"
      "tokio=$b" "tokio-tuned=$b,EVENT_INTERVAL=7,GLOBAL_QUEUE_INTERVAL=7")
rm -f "$W/rows.tsv"
for r in $(seq "$1"); do
  for load in mcp-stream-19000 a2a-live-50000; do
    rm -f "$W/round.tsv"
    RATES=${load##*-} CASES=${load%-*}-$(( ${load##*-} / 1000 ))k \
      python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" agent "$W/round.tsv" "$b" "${arms[@]}" > /dev/null
    sed "s/\trun=1\t/\trun=$r\t/" "$W/round.tsv" >> "$W/rows.tsv"
    echo "round $r $load $(date +%T)"
  done
  arms=("${arms[@]:1}" "${arms[0]}")
done
echo finished
