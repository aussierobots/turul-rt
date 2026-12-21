#!/usr/bin/env bash
# Runs the suites that exercise the native backend once for each of its scheduler candidates, chosen through
# TURUL_RT_NATIVE_CANDIDATE. A candidate is correct only if every suite passes on it; the default build runs the reference only.
# The harness packages select their backend by feature, so each runs in its own invocation on the native backend.
set -euo pipefail
cd "$(dirname "$0")/.."

CANDIDATES="${CANDIDATES:-reference borrowed worker-local borrowed-slots worker-local-slots}"
for candidate in $CANDIDATES; do
    echo "== candidate: $candidate"
    export TURUL_RT_NATIVE_CANDIDATE="$candidate"
    cargo test --release \
        -p turul-rt-native --features turul-rt-native/candidates \
        -p turul-http --features turul-http/rt-native,turul-http/hyper,turul-http/conformance \
        -p turul-sse --features turul-sse/stream
    cargo test --release -p turul-rt-concurrency --no-default-features --features native
    cargo test --release -p turul-rt-soak --no-default-features --features native
done
