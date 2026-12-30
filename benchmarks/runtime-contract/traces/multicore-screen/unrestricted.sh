#!/usr/bin/env bash
# `unrestricted.sh ROUNDS DIR`: DIR as for `run.sh`. Neither server nor load has an affinity, a worker count or a
# processor limit: native and Tokio at their defaults, native's named profile, and both tuned. The load shares the
# whole machine, so every row is contended. Rows into DIR/unrestricted.tsv.
set -euo pipefail
W=$(cd "$2" && pwd)
ulimit -n 65536
unset WORKER_CPUS SERVER_CPUS LOAD_CPUS
b=$W/server
rm -f "$W/unrestricted.tsv"
for r in $(seq "$1"); do
  for load in mcp-long:32000 mcp-long:96000 a2a-live:80000 a2a-live:240000; do
    family=${load%:*} rate=${load#*:}
    if [[ $family == mcp-long ]]; then
      profile=mixed-compute
      tuned="native-tuned=$b:default,PROFILE=mixed-compute"
      tokio="tokio-tuned=$b,EVENT_INTERVAL=7,TURUL_RPC_BLOCK_IN_PLACE=1"
      arms=("native=$b:default" "tokio=$b" "$tuned" "$tokio")
    else
      profile=io-responsive
      tuned="native-tuned=$b:default,TURN=tasks:7,BUSY_EVENTS=32,NEXT_TASK_SLOT=shared,NEXT_TASK_NEWEST=yes"
      tokio="tokio-tuned=$b,EVENT_INTERVAL=7,GLOBAL_QUEUE_INTERVAL=7"
      arms=("native=$b:default" "tokio=$b" "native-profile=$b:default,PROFILE=$profile" "$tuned" "$tokio")
    fi
    if (( r % 2 == 0 )); then
      reversed=()
      for arm in "${arms[@]}"; do reversed=("$arm" "${reversed[@]}"); done
      arms=("${reversed[@]}")
    fi
    rm -f "$W/round.tsv"
    WORKERS=auto CONTROL_RATE=500 RUNS=1 DURATION=6 WARM=4 RATES=$rate CASES=$family-$(( rate / 1000 ))k \
      python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" agent "$W/round.tsv" "$b" "${arms[@]}" > /dev/null
    sed "s/\trun=1\t/\trun=$r\t/" "$W/round.tsv" >> "$W/unrestricted.tsv"
  done
  echo "round $r $(date +%T)"
done
