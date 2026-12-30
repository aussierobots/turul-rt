#!/usr/bin/env bash
# Runs the native backend's suites once for each of its scheduler candidates, chosen through
# TURUL_RT_NATIVE_CANDIDATE, and again for some of them with each other way a worker can wait (TURUL_RT_NATIVE_DRIVER).
# A candidate is correct only if every suite passes on it; a run that names none uses the default.
set -euo pipefail
cd "$(dirname "$0")/.."

# The default build, which refuses the reference; every run below builds it in.
cargo test --release -p turul-rt-native

CANDIDATES="${CANDIDATES:-reference borrowed worker-local borrowed-slots worker-local-slots worker-local-handoff worker-local-watched worker-local-selective owned owned-lending}"
PARKED="${PARKED:-reference worker-local worker-local-watched worker-local-selective}"
HOME_DRIVEN="${HOME_DRIVEN:-worker-local worker-local-handoff worker-local-watched owned owned-lending}"
MIO_DRIVEN="${MIO_DRIVEN:-reference worker-local-handoff owned owned-lending}"
SHORT_TURNS="${SHORT_TURNS:-worker-local-handoff worker-local-watched owned}"
for candidate in $CANDIDATES; do
    echo "== candidate: $candidate"
    TURUL_RT_NATIVE_CANDIDATE="$candidate" cargo test --release -p turul-rt-native --features experimental-reference-scheduler
done
for candidate in $PARKED; do
    echo "== candidate: $candidate, park driver"
    TURUL_RT_NATIVE_CANDIDATE="$candidate" TURUL_RT_NATIVE_DRIVER=park \
        cargo test --release -p turul-rt-native --features experimental-reference-scheduler
done
for candidate in $HOME_DRIVEN; do
    echo "== candidate: $candidate, reactor-home driver"
    TURUL_RT_NATIVE_CANDIDATE="$candidate" TURUL_RT_NATIVE_DRIVER=reactor-home \
        cargo test --release -p turul-rt-native --features experimental-reference-scheduler
done
for candidate in $MIO_DRIVEN; do
    for driver in mio mio-per-worker mio-few mio-few-share; do
        echo "== candidate: $candidate, $driver driver"
        TURUL_RT_NATIVE_CANDIDATE="$candidate" TURUL_RT_NATIVE_DRIVER="$driver" \
            cargo test --release -p turul-rt-native --features experimental-reference-scheduler
    done
done
# The measurement-only settings of the Tokio backend.
cargo test -p turul-rt-tokio --lib

# A worker's turn and admission from the shared queue at a yield are settings of the first-party executor. The default
# is a turn of a millisecond on the `mio-few` driver with admission; these are the other ways round.
for candidate in $SHORT_TURNS; do
    # Where tasks belong to workers there is no shared queue to admit from.
    admit=admit-shared
    case "$candidate" in owned*) admit=own ;; esac
    for turn in "elapsed:1000 reactor" "tasks:200 reactor"; do
        read -r budget driver <<<"$turn"
        echo "== candidate: $candidate, $driver driver, turns of $budget, TURUL_RT_NATIVE_YIELDED=$admit"
        TURUL_RT_NATIVE_CANDIDATE="$candidate" TURUL_RT_NATIVE_DRIVER="$driver" \
            TURUL_RT_NATIVE_TURN="$budget" TURUL_RT_NATIVE_YIELDED="$admit" \
            cargo test --release -p turul-rt-native --features experimental-reference-scheduler
    done
done
# Turns of 250 µs, the leading alternative, on the drivers it is measured with.
for driver in mio-few mio; do
    echo "== the default scheduler, $driver driver, turns of adaptive:250"
    TURUL_RT_NATIVE_DRIVER="$driver" TURUL_RT_NATIVE_TURN=adaptive:250 cargo test --release -p turul-rt-native --features experimental-reference-scheduler
done
echo "== the default scheduler, mio-few driver, a second wake-up after any woken task"
TURUL_RT_NATIVE_SUMMON=any cargo test --release -p turul-rt-native --features experimental-reference-scheduler
for waits in 1 8; do
    echo "== the default scheduler, woken tasks ahead of yielded ones, at most $waits"
    TURUL_RT_NATIVE_FRESH_FIRST="$waits" cargo test --release -p turul-rt-native --features experimental-reference-scheduler
done
for candidate in worker-local-handoff worker-local-slots worker-local-watched; do
    echo "== candidate: $candidate, stealing one task"
    TURUL_RT_NATIVE_CANDIDATE="$candidate" TURUL_RT_NATIVE_STEAL=one cargo test --release -p turul-rt-native --features experimental-reference-scheduler
done
# The sharing driver changes where a worker's woken tasks are queued, which the schedulers with workers' queues see.
for candidate in worker-local worker-local-slots worker-local-watched worker-local-selective; do
    echo "== candidate: $candidate, mio-few-share driver"
    TURUL_RT_NATIVE_CANDIDATE="$candidate" TURUL_RT_NATIVE_DRIVER=mio-few-share cargo test --release -p turul-rt-native --features experimental-reference-scheduler
done
echo "== the default scheduler, mio-few driver, busy looks of 32 events"
TURUL_RT_NATIVE_BUSY_EVENTS=32 cargo test --release -p turul-rt-native --features experimental-reference-scheduler
echo "== the default scheduler, mio-few driver, busy looks of one event and no wake-up after a full one"
TURUL_RT_NATIVE_BUSY_EVENTS=1 TURUL_RT_NATIVE_BUSY_WAKE=no cargo test --release -p turul-rt-native --features experimental-reference-scheduler
# The counters are off in every other build; this keeps them compiling, counting and lint-free.
cargo clippy -p turul-rt-executor -p turul-rt-native --all-targets \
    --features turul-rt-executor/counters,turul-rt-native/counters -- -D warnings
cargo test -p turul-rt-native --features counters --lib counted
