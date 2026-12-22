#!/usr/bin/env bash
# Runs every example under examples/: a binary is run, a library with tests is tested. An example exits non-zero when
# its own assertions fail.
set -euo pipefail
cd "$(dirname "$0")/.."

for dir in examples/*/; do
  package="example-$(basename "$dir")"
  # What the examples import, not an example.
  [ "$package" = example-prelude ] && continue
  if [ -f "$dir/src/main.rs" ]; then
    echo "--- $package"
    cargo run --quiet -p "$package"
    echo "--- $package (tokio backend)"
    cargo run --quiet -p "$package" --features example-prelude/tokio
  else
    echo "--- $package (tests)"
    cargo test --quiet -p "$package"
  fi
done
