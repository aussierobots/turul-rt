#!/usr/bin/env bash
# Runs the native backend's suites once for each of its scheduler candidates, chosen through
# TURUL_RT_NATIVE_CANDIDATE, and again for some of them with each other way a worker can wait (TURUL_RT_NATIVE_DRIVER).
# A candidate is correct only if every suite passes on it; the default build runs the reference only.
set -euo pipefail
cd "$(dirname "$0")/.."

CANDIDATES="${CANDIDATES:-reference borrowed worker-local borrowed-slots worker-local-slots worker-local-handoff worker-local-watched worker-local-selective owned owned-lending}"
PARKED="${PARKED:-reference worker-local worker-local-watched worker-local-selective}"
HOME_DRIVEN="${HOME_DRIVEN:-worker-local worker-local-handoff worker-local-watched owned owned-lending}"
MIO_DRIVEN="${MIO_DRIVEN:-reference worker-local-handoff}"
for candidate in $CANDIDATES; do
    echo "== candidate: $candidate"
    TURUL_RT_NATIVE_CANDIDATE="$candidate" cargo test --release -p turul-rt-native --features candidates
done
for candidate in $PARKED; do
    echo "== candidate: $candidate, park driver"
    TURUL_RT_NATIVE_CANDIDATE="$candidate" TURUL_RT_NATIVE_DRIVER=park \
        cargo test --release -p turul-rt-native --features candidates
done
for candidate in $HOME_DRIVEN; do
    echo "== candidate: $candidate, reactor-home driver"
    TURUL_RT_NATIVE_CANDIDATE="$candidate" TURUL_RT_NATIVE_DRIVER=reactor-home \
        cargo test --release -p turul-rt-native --features candidates
done
for candidate in $MIO_DRIVEN; do
    for driver in mio mio-per-worker mio-few; do
        echo "== candidate: $candidate, $driver driver"
        TURUL_RT_NATIVE_CANDIDATE="$candidate" TURUL_RT_NATIVE_DRIVER="$driver" \
            cargo test --release -p turul-rt-native --features candidates
    done
done
# The schedulers' counters are off in every other build; this keeps them compiling and lint-free.
cargo clippy -p turul-rt-executor -p turul-rt-native --all-targets \
    --features turul-rt-executor/counters,turul-rt-native/counters -- -D warnings
