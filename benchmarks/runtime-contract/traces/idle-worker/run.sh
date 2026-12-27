#!/usr/bin/env bash
# `run.sh ROUNDS`: `a2a-live` on a four-CPU mask, each setting without the probe and with it, the first server
# rotating by round. Request figures into rows.tsv; the probe's totals into out/.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
ulimit -n 65536
export WORKERS=4 SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
unset WORKER_CPUS
short=TURN=tasks:7,BUSY_EVENTS=32
tuned=CANDIDATE=worker-local-slots,$short
for r in $(seq "$1"); do
  servers=("default=$W/bin/native:default" "short=$W/bin/native:default,$short" "tuned=$W/bin/native:default,$tuned"
    "default-probe=$W/bin/probe:default,TURUL_PROBE=$W/out/default-$r"
    "short-probe=$W/bin/probe:default,$short,TURUL_PROBE=$W/out/short-$r"
    "tuned-probe=$W/bin/probe:default,$tuned,TURUL_PROBE=$W/out/tuned-$r")
  k=$(( (r - 1) % ${#servers[@]} ))
  CONTROL_RATE=500 RUNS=1 DURATION=8 WARM=2 RATES=100000 CASES=a2a-live-100k \
    python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" agent "$W/round.tsv" "$W/bin/load" \
    "${servers[@]:$k}" "${servers[@]:0:$k}" > /dev/null
  sed "s/\trun=1\t/\trun=$r\t/" "$W/round.tsv" >> "$W/rows.tsv"
  rm "$W/round.tsv"
  echo "round $r $(date +%T)"
done
echo finished
