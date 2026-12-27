#!/usr/bin/env bash
# `msg2.sh`: messages for the native default with and without short turns and the busy-event cap.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
printf '#!/bin/sh\nexport TURUL_RT_NATIVE_TURN=tasks:7 TURUL_RT_NATIVE_BUSY_EVENTS=32\nexec %s/bin/native "$@"\n' "$W" > "$W/bin/turn-cap"
chmod +x "$W/bin/turn-cap"
cd "$W/turul-rt/benchmarks/runtime-contract"
LINKS=slot,async-channel WORKERS=1,4,12 PAIRS=1,64 RUNS=7 taskset -c 0-5,12-17 python3 messages.py "$W/messages2.tsv" \
  native="$W/bin/native:turul" turn-cap="$W/bin/turn-cap:turul"
