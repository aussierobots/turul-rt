#!/usr/bin/env bash
# `ablate.sh`: echo with each part of the tuned setting alone and in pairs, with the binaries `run.sh` built.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
ulimit -n 65536
B=$W/bin
C=TURUL_RT_NATIVE_CANDIDATE=worker-local-slots T=TURUL_RT_NATIVE_TURN=tasks:7 E=TURUL_RT_NATIVE_BUSY_EVENTS=32
arm() { printf '#!/bin/sh\nexport %s\nexec %s/native "$@"\n' "$2" "$B" > "$B/$1"; chmod +x "$B/$1"; }
arm slots "$C"; arm turn "$T"; arm cap "$E"; arm slots-turn "$C $T"; arm slots-cap "$C $E"; arm turn-cap "$T $E"
cd "$W/turul-rt/benchmarks/runtime-contract"
args=(native="$B/native:echo")
for a in slots turn cap slots-turn slots-cap turn-cap tuned; do args+=("$a=$B/$a:echo"); done
SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,7,8,9,10,11,18,19,20,21,22,23 SHAPES=1x4 RATES=50000,100000 RUNS=6 \
  python3 serve_scaling.py "$W/ablate.tsv" "$B/tokio" "${args[@]}" > /dev/null
