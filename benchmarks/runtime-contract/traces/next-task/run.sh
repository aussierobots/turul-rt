#!/usr/bin/env bash
# `run.sh ECHO_RUNS HTTP_ROUNDS`, beside copies of turul-rt and turul-http and the `setup.sh` and `inplace.py` of
# ../qualification, once `setup.sh` has built the servers: what the next-task slot costs and gains apart from the wake
# rule. Echo without HTTP for each pairing of slot and wake rule, then one A2A load over HTTP. Writes echo.tsv and
# http.tsv.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
ulimit -n 65536
export SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23
unset WORKER_CPUS
B=$W/bin
harness=turul-rt-contract-harness
(cd "$W/turul-rt" &&
  CARGO_TARGET_DIR=$W/target-echo cargo build -q --release -p "$harness" --no-default-features --features native &&
  cp "$W/target-echo/release/$harness" "$B/echo-native" &&
  CARGO_TARGET_DIR=$W/target-echo cargo build -q --release -p "$harness" --features tokio-tuning &&
  cp "$W/target-echo/release/$harness" "$B/echo-tokio")
arm() { # NAME BINARY ASSIGNMENTS
  printf '#!/bin/sh\nexport %s\nexec %s "$@"\n' "$3" "$B/$2" > "$B/echo-$1"
  chmod +x "$B/echo-$1"
}
S=TURUL_RT_NATIVE_NEXT_TASK_SLOT
arm local echo-native TURUL_RT_NATIVE_CANDIDATE=worker-local
arm local-slot echo-native TURUL_RT_NATIVE_CANDIDATE=worker-local-slots
arm handoff-slot echo-native "$S=shared"
arm handoff-private echo-native "$S=private TURUL_RT_NATIVE_NEXT_TASK_NEWEST=yes"
arm e7 echo-tokio TURUL_RT_TOKIO_EVENT_INTERVAL=7
(cd "$W/turul-rt/benchmarks/runtime-contract" &&
  SHAPES=1x4 RATES=50000,100000 RUNS="$1" python3 serve_scaling.py "$W/echo.tsv" "$B/echo-tokio" \
    handoff="$B/echo-native:echo" local="$B/echo-local:echo" local-slot="$B/echo-local-slot:echo" \
    handoff-slot="$B/echo-handoff-slot:echo" handoff-private="$B/echo-handoff-private:echo" \
    tokio-e7="$B/echo-e7:echo" > /dev/null)
echo "echo done"

n=$B/native t=$B/tokio
short="TURN=tasks:7,BUSY_EVENTS=32"
private="NEXT_TASK_SLOT=private,NEXT_TASK_NEWEST=yes"
specs=(
  "plain=$n:default"
  "plain-private=$n:default,$private"
  "short=$n:default,$short"
  "short-private=$n:default,$short,$private"
  "short-shared=$n:default,$short,NEXT_TASK_SLOT=shared,NEXT_TASK_NEWEST=yes"
  "io-responsive=$n:default,PROFILE=io-responsive"
  "tokio-e7=$t,EVENT_INTERVAL=7"
)
: > "$W/http.tsv"
for r in $(seq "$2"); do
  # The first server rotates by round.
  k=$(( (r - 1) % ${#specs[@]} ))
  WORKERS=4 CONTROL_RATE=500 RUNS=1 DURATION=8 WARM=2 RATES=100000 CASES=a2a-live-100k \
    python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" agent "$W/round.tsv" "$t" \
    "${specs[@]:$k}" "${specs[@]:0:$k}" > /dev/null
  sed "s/\trun=1\t/\trun=$r\t/" "$W/round.tsv" >> "$W/http.tsv"
  rm "$W/round.tsv"
done
echo finished
