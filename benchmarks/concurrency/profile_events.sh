#!/bin/sh
# CPU of every thread of an event-stream server, by the kernel's counters, while 1,000 open event streams run against it.
#
# Usage: profile_events.sh BINARY_DIR OUT.tsv, where BINARY_DIR holds the `tokio` and `native` builds of turul-rt-concurrency
# (run.sh builds them). Environment: SERVERS (default `tokio reference borrowed worker-local borrowed-slots worker-local-slots`:
# `tokio`, or the native candidate of that name), RUNS (3; the order of the servers rotates each run), SECONDS_SAMPLED (8), CLIENT (`tokio`: the build whose `load` drives every server).
#
# Each server runs alone with the load in another process. After the load's ramp the threads' user and system times are read
# (thread_cpu.py), SECONDS_SAMPLED later they are read again, and the difference is one line of OUT.tsv:
# server, run, thread name, user milliseconds, system milliseconds, events delivered in the interval.
set -eu
[ $# -eq 2 ] || { echo "usage: profile_events.sh BINARY_DIR OUT.tsv" >&2; exit 2; }
bin=$1 out=$2
here=$(cd "$(dirname "$0")" && pwd)
seconds=${SECONDS_SAMPLED:-8}
# One client for every server, so that the load costs the server the same whatever its runtime.
client=${CLIENT:-tokio}
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
set -- ${SERVERS:-tokio reference borrowed worker-local borrowed-slots worker-local-slots}
: > "$out"
"$here/../baseline/env.sh" > "${out%.tsv}.env"
for run in $(seq "${RUNS:-3}"); do
  for server in "$@"; do
    if [ "$server" = tokio ]; then unset TURUL_RT_NATIVE_CANDIDATE; binary=tokio
    else export TURUL_RT_NATIVE_CANDIDATE=$server; binary=native; fi
    for _ in $(seq 60); do [ "$(netstat -an -p tcp | grep -c TIME_WAIT)" -lt 500 ] && break; sleep 1; done
    rm -f "$dir/stop"; mkfifo "$dir/stop"
    # The server ends when its input has a line or ends, so it reads a pipe this shell holds open.
    "$bin/$binary" serve $((seconds + 30)) 4 deadlines < "$dir/stop" > "$dir/serve.out" 2>&1 &
    spid=$!
    exec 3> "$dir/stop"
    for _ in $(seq 100); do grep -q '^listening' "$dir/serve.out" 2>/dev/null && break; sleep 0.1; done
    addr=$(sed -n 's/^listening //p' "$dir/serve.out")
    "$bin/$client" load "$addr" events $((seconds + 8)) 1000 3000 8 > "$dir/load.out" 2>&1 &
    load=$!
    sleep 5
    python3 "$here/thread_cpu.py" "$spid" "$seconds" > "$dir/threads.tsv"
    wait "$load"
    kill "$spid" 2>/dev/null || true
    exec 3>&-
    wait "$spid" 2>/dev/null || true
    # The load's events column is the whole run's; the rate over the interval is that over the load's seconds.
    events=$(awk -F'\t' -v s=$((seconds + 8)) -v w="$seconds" '$2 == "Events" { printf "%d", $12 / s * w }' "$dir/load.out")
    awk -F'\t' -v server="$server" -v run="$run" -v events="$events" '{ print server "\t" run "\t" $1 "\t" $2 "\t" $3 "\t" events }' "$dir/threads.tsv" >> "$out"
  done
  first=$1; shift; set -- "$@" "$first"
done
