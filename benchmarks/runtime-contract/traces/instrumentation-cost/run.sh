#!/usr/bin/env bash
# `run.sh ROUNDS DIR`: native with its executor's counters against native without. DIR holds clean clones
# `turul-rt` and `turul-http`, and the latter's rpc server built both ways: `server` and `server-counters`
# (`--features turul-rt/counters`). Each round runs both builds on each load, the order reversed on even rounds.
# Rows into DIR/rows.tsv.
set -euo pipefail
W=$(cd "$2" && pwd)
ulimit -n 65536
export WORKERS=4 SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
rm -f "$W/rows.tsv"
for r in $(seq "$1"); do
  for load in mcp-stream-19k:19000 mcp-long-30k:30000; do
    arms=("off=$W/server:default" "on=$W/server-counters:default")
    (( r % 2 )) || arms=("${arms[1]}" "${arms[0]}")
    rm -f "$W/round.tsv"
    CONTROL_RATE=500 RUNS=1 DURATION=8 WARM=4 RATES=${load#*:} CASES=${load%:*} \
      python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" agent "$W/round.tsv" "$W/server" "${arms[@]}" > /dev/null
    sed "s/\trun=1\t/\trun=$r\t/" "$W/round.tsv" >> "$W/rows.tsv"
  done
  echo "round $r $(date +%T)"
done
