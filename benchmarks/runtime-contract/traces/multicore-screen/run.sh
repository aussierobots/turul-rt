#!/usr/bin/env bash
# `run.sh ROUNDS DIR`: native and Tokio on 1, 2, 4, 6, 8 and 12 physical cores, one worker a core. DIR holds clean
# clones `turul-rt` and `turul-http` and the server built by the latter's `benchmarks/rpc/build.sh` at DIR/server.
# The server has the first logical processor of each of its cores, the other left idle. The load has the second
# die up to six cores and the four cores left at eight; at twelve none is left, and it shares each core with the
# server, on its other logical processor. The offered rate grows with the cores. Rows into DIR/rows.tsv.
set -euo pipefail
W=$(cd "$2" && pwd)
ulimit -n 65536
unset WORKER_CPUS
b=$W/server
rm -f "$W/rows.tsv"
for r in $(seq "$1"); do
  for cores in 1 2 4 6 8 12; do
    server=$(seq -s, 0 $(( cores - 1 )))
    case $cores in
      8) load=8,20,9,21,10,22,11,23 ;;
      12) load=12,13,14,15,16,17,18,19,20,21,22,23 ;;
      *) load=6,18,7,19,8,20,9,21,10,22,11,23 ;;
    esac
    for family in mcp-long:8000 a2a-live:20000; do
      rate=$(( ${family#*:} * cores ))
      case=${family%:*}-$(( rate / 1000 ))k
      if [[ ${family%:*} == mcp-long ]]; then
        tuned="native-tuned=$b:default,PROFILE=mixed-compute"
        tokio="tokio-tuned=$b,EVENT_INTERVAL=7,TURUL_RPC_BLOCK_IN_PLACE=1"
      else
        tuned="native-tuned=$b:default,TURN=tasks:7,BUSY_EVENTS=32,NEXT_TASK_SLOT=shared,NEXT_TASK_NEWEST=yes"
        tokio="tokio-tuned=$b,EVENT_INTERVAL=7,GLOBAL_QUEUE_INTERVAL=7"
      fi
      arms=("native=$b:default" "tokio=$b" "$tuned" "$tokio")
      (( r % 2 )) || arms=("${arms[3]}" "${arms[2]}" "${arms[1]}" "${arms[0]}")
      rm -f "$W/round.tsv"
      WORKERS=$cores SERVER_CPUS=$server LOAD_CPUS=$load CONTROL_RATE=500 RUNS=1 DURATION=6 WARM=4 RATES=$rate \
        CASES=$case python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" agent "$W/round.tsv" "$b" "${arms[@]}" \
        > /dev/null
      sed "s/\trun=1\t/\trun=$r\t/" "$W/round.tsv" >> "$W/rows.tsv"
    done
    echo "round $r cores $cores $(date +%T)"
  done
done
echo finished
