#!/usr/bin/env bash
# Runs the suites that exercise the native backend once for each of its scheduler candidates, chosen through
# TURUL_RT_NATIVE_CANDIDATE. A candidate is correct only if every suite passes on it; the default build runs the reference only.
set -euo pipefail
cd "$(dirname "$0")/.."

CANDIDATES="${CANDIDATES:-reference borrowed worker-local borrowed-slots worker-local-slots}"
for candidate in $CANDIDATES; do
    echo "== candidate: $candidate"
    TURUL_RT_NATIVE_CANDIDATE="$candidate" cargo test --release \
        -p turul-rt-native \
        -p turul-http --features rt-native,hyper,conformance \
        -p turul-sse \
        -p turul-rt-concurrency
done
