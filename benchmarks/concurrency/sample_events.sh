#!/bin/sh
# Takes one stack sample of a harness server while 1,000 open event streams run against it (macOS `sample`, no privileges needed
# for a process of your own). Usage: sample_events.sh BINARY_DIR OUT_DIR, where BINARY_DIR holds the `tokio` and `native` builds
# of turul-rt-concurrency (run.sh builds them). Writes <backend>.sample.txt, .load and .serve to OUT_DIR, and tops.tsv there: the
# top-of-stack sample counts of each backend (backend, function, samples), which is what the investigation report reads.
# BACKENDS (default `native tokio`) lists what to sample; `native@CANDIDATE` runs the native server on that candidate
# (TURUL_RT_NATIVE_CANDIDATE) and labels it `native-CANDIDATE`.
set -eu
[ $# -eq 2 ] || { echo "usage: sample_events.sh BINARY_DIR OUT_DIR" >&2; exit 2; }
bin=$1 out=$2
mkdir -p "$out"
: > "$out/tops.tsv"
for entry in ${BACKENDS:-native tokio}; do
  backend=${entry%%@*}
  if [ "$entry" != "$backend" ]; then export TURUL_RT_NATIVE_CANDIDATE=${entry#*@}; backend=$backend-${entry#*@}; else unset TURUL_RT_NATIVE_CANDIDATE; fi
  binary=${entry%%@*}
  rm -f "$out/$backend.stop"; mkfifo "$out/$backend.stop"
  # The server ends when its input has a line or ends, so it reads a pipe this shell holds open.
  "$bin/$binary" serve 60 4 deadlines < "$out/$backend.stop" > "$out/$backend.serve" 2>&1 &
  spid=$!
  exec 3> "$out/$backend.stop"
  for _ in $(seq 100); do grep -q '^listening' "$out/$backend.serve" 2>/dev/null && break; sleep 0.1; done
  addr=$(sed -n 's/^listening //p' "$out/$backend.serve")
  "$bin/$binary" load "$addr" events 20 1000 3000 8 > "$out/$backend.load" 2>&1 &
  load=$!
  sleep 8
  /usr/bin/sample "$spid" 8 1 -file "$out/$backend.sample.txt" > /dev/null 2>&1
  wait "$load"
  kill "$spid" 2>/dev/null || true
  exec 3>&-
  wait "$spid" 2>/dev/null || true
  rm -f "$out/$backend.stop"
  awk -v backend="$backend" '/^Sort by top of stack/ { on = 1; next } on && NF == 0 { exit } on { count = $NF; print backend "\t" $1 "\t" count }' "$out/$backend.sample.txt" >> "$out/tops.tsv"
done
