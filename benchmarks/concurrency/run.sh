#!/bin/sh
# Runs both measurements on both backends and writes benchmarks/concurrency/summary.tsv, one line per run.
# RUNS repeats each measurement (default 3). Needs a quiet machine.
set -eu
cd "$(dirname "$0")/../.."
RUNS=${RUNS:-3}
OUT=benchmarks/concurrency/summary.tsv
TARGET=$(cargo metadata --no-deps --format-version 1 | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
SCRATCH=$(mktemp -d)
cargo build --release -p turul-rt-concurrency >&2
cp "$TARGET/release/turul-rt-concurrency" "$SCRATCH/tokio"
cargo build --release -p turul-rt-concurrency --no-default-features --features native >&2
cp "$TARGET/release/turul-rt-concurrency" "$SCRATCH/native"
printf 'backend\tmode\tcount\tvalue1\tvalue2\tvalue3\tvalue4\tvalue5\tnote\n' > "$OUT"
printf '# token: count=live children, value1=calls, value2=ns per call per task. requests: count=active, value1=answered, value2=per second, value3=p50 us, value4=p99 us, value5=max us\n' >&2
for run in $(seq "$RUNS"); do
  for backend in tokio native; do
    for live in 0 100 500 1000; do "$SCRATCH/$backend" token 5 "$live" >> "$OUT"; done
    for active in 100 500 1000; do "$SCRATCH/$backend" requests 14 "$active" >> "$OUT"; done
  done
done
rm -r "$SCRATCH"
