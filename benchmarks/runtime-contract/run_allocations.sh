#!/usr/bin/env bash
# Counts the heap allocations and bytes of one spawn and join, through plain tokio and through the turul-rt contract on
# the tokio backend, with a counting allocator (crates/turul-rt-tokio/tests/allocations.rs). The count is exact and does
# not depend on machine load. Writes allocations.tsv here.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"

cd "$repo"
cargo test --release --quiet -p turul-rt-tokio --test allocations 2>/dev/null | awk -F'\t' 'NF == 3' > "$here/allocations.tsv"
cat "$here/allocations.tsv"
