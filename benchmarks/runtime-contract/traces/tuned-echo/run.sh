#!/usr/bin/env bash
# `run.sh`: builds the harness from the source beside this script, then echo at fixed rates and messages between tasks
# for native as it is by default, native with the tuned setting, and Tokio. Writes echo.tsv and messages.tsv.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$W/bin"
ulimit -n 65536
cd "$W/turul-rt"
CARGO_TARGET_DIR=$W/target-native cargo build -q --release -p turul-rt-contract-harness --no-default-features --features native
CARGO_TARGET_DIR=$W/target-tokio cargo build -q --release -p turul-rt-contract-harness --features tokio-tuning
(cd benchmarks/baseline/tokio-baseline && CARGO_TARGET_DIR=$W/target-plain cargo build -q --release)
cp "$W/target-native/release/turul-rt-contract-harness" "$W/bin/native"
cp "$W/target-tokio/release/turul-rt-contract-harness" "$W/bin/tokio"
cp "$W/target-plain/release/tokio-baseline" "$W/bin/plain"
printf '#!/bin/sh\nexport TURUL_RT_NATIVE_CANDIDATE=worker-local-slots TURUL_RT_NATIVE_TURN=tasks:7 TURUL_RT_NATIVE_BUSY_EVENTS=32\nexec %s/bin/native "$@"\n' "$W" > "$W/bin/tuned"
printf '#!/bin/sh\nexport TURUL_RT_TOKIO_EVENT_INTERVAL=7\nexec %s/bin/tokio "$@"\n' "$W" > "$W/bin/tokio-e7"
chmod +x "$W/bin/tuned" "$W/bin/tokio-e7"
sha256sum "$W"/bin/* > "$W/bin.sha256"
cd "$W/turul-rt/benchmarks/runtime-contract"
B=$W/bin
SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,7,8,9,10,11,18,19,20,21,22,23 SHAPES=1x4 RATES=50000,100000 RUNS=8 \
  python3 serve_scaling.py "$W/echo.tsv" "$B/tokio" native="$B/native:echo" tuned="$B/tuned:echo" \
  tokio="$B/tokio:echo" tokio-e7="$B/tokio-e7:echo"
echo echo done
WORKERS=1,4,12 PAIRS=1,64 RUNS=7 taskset -c 0-5,12-17 python3 messages.py "$W/messages.tsv" \
  plain-tokio="$B/plain:tokio" turul-tokio="$B/tokio:turul" native="$B/native:turul" tuned="$B/tuned:turul"
echo finished
