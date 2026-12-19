#!/usr/bin/env bash
# Runs the loom models of turul-rt's own concurrent primitives. Loom replaces the standard synchronisation types, so
# this builds with `--cfg loom` into its own target directory and leaves the normal build cache alone.
set -euo pipefail
cd "$(dirname "$0")/.."

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}/loom"
# Unbounded exploration of the two-thread model with a waiter does not finish. Three pre-emptions is loom's
# recommended bound and covers every interleaving that needs at most three context switches.
export LOOM_MAX_PREEMPTIONS="${LOOM_MAX_PREEMPTIONS:-3}"
RUSTFLAGS="--cfg loom ${RUSTFLAGS:-}" cargo test --release -p turul-rt --test loom_cancellation
