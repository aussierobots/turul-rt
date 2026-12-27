#!/usr/bin/env bash
# `run.sh ROUNDS`: each server with computing on its serving workers and on two workers of its own, under a
# four-CPU mask, the first server rotating by round. Rows into rows.tsv.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
ulimit -n 65536
export WORKERS=4 SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
unset WORKER_CPUS
n="$W/bin/native:default,CANDIDATE=worker-local-slots,TURN=tasks:7,BUSY_EVENTS=32"
t="$W/bin/tokio,EVENT_INTERVAL=7"
pool=TURUL_RPC_COMPUTE_WORKERS=2
servers=("native-default=$W/bin/native:default" "tokio-default=$W/bin/tokio" "native=$n" "tokio=$t" "tokio-cap=$t,BUSY_EVENTS=32" "native-pool=$n,$pool" "tokio-pool=$t,$pool" "tokio-cap-pool=$t,BUSY_EVENTS=32,$pool")
for r in $(seq "$1"); do
  k=$(( (r - 1) % ${#servers[@]} ))
  CONTROL_RATE=500 RUNS=1 DURATION=8 WARM=2 RATES="60000 100000" \
    CASES=a2a-live-100k,a2a-live-notool-100k,mcp-long-60k,combined-100k \
    python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" agent "$W/round.tsv" "$W/bin/tokio" \
    "${servers[@]:$k}" "${servers[@]:0:$k}" > /dev/null
  sed "s/\trun=1\t/\trun=$r\t/" "$W/round.tsv" >> "$W/rows.tsv"
  rm "$W/round.tsv"
  echo "round $r $(date +%T)"
done
echo finished
