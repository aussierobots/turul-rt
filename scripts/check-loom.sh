#!/usr/bin/env bash
# Runs the loom models of turul-rt-core's own concurrent primitives. Loom replaces the standard synchronisation types, so
# this builds with `--cfg loom` into its own target directory and leaves the normal build cache alone.
# Usage: scripts/check-loom.sh [cancellation|task|executor|reactor]...   (default: every model)
set -euo pipefail
cd "$(dirname "$0")/.."

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}/loom"
# The three-thread model grows quickly with the number of pre-emptions. Four finishes in seconds and covers every
# interleaving that needs at most four context switches.
export LOOM_MAX_PREEMPTIONS="${LOOM_MAX_PREEMPTIONS:-4}"
models=("$@")
[[ ${#models[@]} -gt 0 ]] || models=(cancellation task blocking executor reactor)
for model in "${models[@]}"; do
  case "$model" in
    cancellation)
      RUSTFLAGS="--cfg loom ${RUSTFLAGS:-}" cargo test --release -p turul-rt-core --test loom_cancellation
      ;;
    task)
      # The two-thread task models are small enough to explore without a pre-emption bound.
      env -u LOOM_MAX_PREEMPTIONS RUSTFLAGS="--cfg loom ${RUSTFLAGS:-}" cargo test --release -p turul-rt-core --test loom_task
      ;;
    blocking)
      # The blocking pool: a job aborted as a thread takes it, and a place released while another is asked for.
      RUSTFLAGS="--cfg loom ${RUSTFLAGS:-}" cargo test --release -p turul-rt-core --test loom_blocking
      ;;
    executor)
      # The executor, on its own code: the idle-worker protocol (a task queued while workers go to sleep always reaches
      # a worker) and shutdown against a spawn, a wake-up and a running worker (a task is dropped once, and a worker
      # ends). Three pre-emptions take about two minutes; two miss the interleavings that need a worker to register, be
      # woken and register again.
      LOOM_MAX_PREEMPTIONS=3 RUSTFLAGS="--cfg loom ${RUSTFLAGS:-}" cargo test --release -p turul-rt-executor --lib model
      ;;
    reactor)
      # A socket's readiness (an event that races an operation that would block is not lost) and the hand-over of the
      # reactor between workers (the sockets are served while workers compute, every wake-up arrives, and all end). Each
      # hand-over model sets its own pre-emption bound.
      RUSTFLAGS="--cfg readiness_model ${RUSTFLAGS:-}" cargo test --release -p turul-rt-native --lib model
      ;;
    *)
      echo "unknown model: $model" >&2
      exit 2
      ;;
  esac
done
