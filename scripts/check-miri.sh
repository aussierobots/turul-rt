#!/usr/bin/env bash
# Runs the tests of turul-rt-core that need no sockets or timers under Miri: the task record, the cancellation
# token, the channel, scopes, the executor form of a spawn and the blocking pool, on real threads. Needs `rustup component add --toolchain nightly miri`.
# Miri also fails a test that leaks, which catches reference cycles between a backend and its tasks. The executor under
# crates/turul-rt-executor runs its lifecycle and fairness tests the same way, three of its thread tests skip themselves under Miri.
# Usage: scripts/check-miri.sh [core|executor]...   (default: both)
set -euo pipefail
cd "$(dirname "$0")/.."

export MIRIFLAGS="${MIRIFLAGS:--Zmiri-disable-isolation}"
parts=("$@")
[[ ${#parts[@]} -gt 0 ]] || parts=(core executor)
for part in "${parts[@]}"; do
  case "$part" in
    core)
      cargo +nightly miri test -p turul-rt-core --features executor,conformance \
        --test default_handle --test handle_api --test mpsc --test scope --test task_record \
        --test token_api --test token_wakeups --test executor_form --test blocking
      ;;
    executor)
      cargo +nightly miri test -p turul-rt-executor --lib --test lifecycle --test fairness
      ;;
    *)
      echo "unknown part: $part" >&2
      exit 2
      ;;
  esac
done
