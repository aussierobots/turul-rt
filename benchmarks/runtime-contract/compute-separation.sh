#!/usr/bin/env bash
# Computing calls on workers of their own, against the same calls beside the I/O, for native and Tokio, on Linux with
# the server held to four CPUs whatever the number of threads. The load is the mixed study of turul-http's ceiling.py.
#
# Usage: compute-separation.sh DIR build|run|summarise
#   DIR holds the two repositories side by side (turul-http, turul-rt); binaries and results are written to it.
#   run: CASES (long10ms,long40ms,overload), RUNS (5), TAG (result file name: all), ARMS (a pattern of arm names),
#   SERVER_CPUS and LOAD_CPUS.
set -euo pipefail
usage() { sed -n '/^# Usage/,/^set -/p' "$0" | sed '$d'; exit 2; }
[ $# -eq 2 ] || usage
d="$(cd "$1" && pwd)"
export PATH="$HOME/.cargo/bin:$PATH" LC_ALL=C

# NAME I/O-WORKERS BACKEND [SETTING,...]. classN: compute workers of the server's runtime, taking calls by their class.
# poolN: a second runtime of N workers that the handler hands the computation to. control1: control requests
# spawned as Control tasks, with one worker for them.
arms() {
  local class=TURUL_RPC_TASK_CLASSES=1,TURUL_RPC_CPU_WORKERS pool=TURUL_RPC_COMPUTE_WORKERS
  local short=CANDIDATE=worker-local-slots,TURN=tasks:7
  local control=TURUL_RPC_CONTROL_CLASS=1,CONTROL_WORKERS=1
  cat <<ARMS
native            4 native default
native-short      4 native default,$short
native-io2-class2 2 native default,$class=2
native-io3-class1 3 native default,$class=1
native-io4-class1 4 native default,$class=1
native-io4-class2 4 native default,$class=2
native-io4-class3 4 native default,$class=3
native-io4-class4 4 native default,$class=4
native-short-class2 4 native default,$short,$class=2
native-io4-class2-lend1 4 native default,$class=2,COMPUTE_LENDING=1
native-io4-class2-lend2 4 native default,$class=2,COMPUTE_LENDING=2
native-io4-class2-lend3 4 native default,$class=2,COMPUTE_LENDING=3
native-short-class2-lend2 4 native default,$short,$class=2,COMPUTE_LENDING=2
native-io4-pool2  4 native default,$pool=2
native-control1   4 native default,$control
native-io4-class2-control1 4 native default,$class=2,$control
tokio             4 tokio -
tokio-e7          4 tokio EVENT_INTERVAL=7
tokio-e7-io2-pool2 2 tokio EVENT_INTERVAL=7,$pool=2
tokio-e7-io4-pool1 4 tokio EVENT_INTERVAL=7,$pool=1
tokio-e7-io4-pool2 4 tokio EVENT_INTERVAL=7,$pool=2
tokio-e7-io4-pool4 4 tokio EVENT_INTERVAL=7,$pool=4
ARMS
}

case "$2" in
build)
  cd "$d/turul-http"
  export CARGO_TARGET_DIR="$d/target"
  mkdir -p "$d/bin" "$d/results"
  cargo build -q --release -p turul-http-rpc
  cp "$CARGO_TARGET_DIR/release/turul-http-rpc" "$d/bin/native"
  # The Tokio server reads its tuning variables only with turul-rt-tokio's `tuning` feature.
  cp benchmarks/rpc/Cargo.toml "$d/Cargo.toml.keep"
  trap 'cp "$d/Cargo.toml.keep" "$d/turul-http/benchmarks/rpc/Cargo.toml"' EXIT
  sed -i 's|^\[dependencies\]$|[dependencies]\nturul-rt-tokio = { path = "../../../turul-rt/crates/turul-rt-tokio", features = ["tuning"] }|' benchmarks/rpc/Cargo.toml
  cargo build -q --release -p turul-http-rpc --features turul-rt/tokio
  cp "$CARGO_TARGET_DIR/release/turul-http-rpc" "$d/bin/tokio"
  ;;
run)
  ulimit -n 65536
  export WORKERS=4 SERVER_CPUS="${SERVER_CPUS:-0,1,2,3}" LOAD_CPUS="${LOAD_CPUS:-6,18,7,19,8,20,9,21,10,22,11,23}"
  out="$d/results/${TAG:-all}.tsv"
  [ ! -e "$out" ] || { echo "$out exists: set TAG" >&2; exit 1; }
  servers=()
  while read -r name workers backend settings; do
    [[ $name =~ ${ARMS:-.} ]] || continue
    # ceiling.py gives every server the same number of workers, so each arm's own is put in its place.
    wrapper="$d/bin/$backend-$workers"
    printf '#!/bin/sh\nexec %s/bin/%s "$1" %s\n' "$d" "$backend" "$workers" > "$wrapper"
    chmod +x "$wrapper"
    spec="$name=$wrapper"
    [ "$backend" != native ] || spec="$spec:${settings%%,*}"
    [ "$backend" != native ] || settings="${settings#default}"
    settings="${settings#,}"
    [ -z "$settings" ] || [ "$settings" = - ] || spec="$spec,$settings"
    servers+=("$spec")
  done < <(arms)
  RUNS="${RUNS:-5}" CASES="${CASES:-long10ms,long40ms,overload}" \
    python3 -I "$d/turul-http/benchmarks/rpc/ceiling.py" mixed "$out" "$d/bin/tokio" "${servers[@]}" >/dev/null
  ;;
summarise)
  python3 -I - "$d/results/${TAG:-all}.tsv" <<'PY'
import collections, statistics, sys
rows = collections.defaultdict(list)
for line in open(sys.argv[1]):
    r = dict(f.split("=", 1) for f in line.rstrip("\n").split("\t") if "=" in f)
    rows[r["case"], r["server"]].append(r)
keys = [("computed/s", "long_per_s"), ("computed p99", "long_p99_us"), ("short p50", "short_during_p50_us"),
        ("short p99", "short_during_p99_us"), ("control p99", "control_p99_us"), ("cancel p99", "release_p99_us"),
        ("stream p99", "tick_delivery_p99_us"), ("cores", "server_cores"), ("cpu s", "burst_cpu_s"), ("backlog s", "backlog_s"), ("failures", "failures")]
for case in dict.fromkeys(c for c, _ in rows):
    print(f"\n{case}", *(k for k, _ in keys), "control p99 range", "runs", sep="\t")
    for (c, server), found in rows.items():
        if c != case:
            continue
        medians = [round(statistics.median(float(r[key]) for r in found), 2) if key in found[0] else "-" for _, key in keys]
        control = [float(r["control_p99_us"]) for r in found]
        print(server, *medians, f"{min(control):.0f}-{max(control):.0f}", len(found), sep="\t")
PY
  ;;
*) usage ;;
esac
