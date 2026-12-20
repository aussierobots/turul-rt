#!/usr/bin/env bash
# Runs every example under examples/: a binary is run, a library with tests is tested. An example exits non-zero when
# its own assertions fail.
set -euo pipefail
cd "$(dirname "$0")/.."

for dir in examples/*/; do
  package="example-$(basename "$dir")"
  if [ -f "$dir/src/main.rs" ]; then
    echo "--- $package"
    cargo run --quiet -p "$package"
    if grep -q '^native = ' "$dir/Cargo.toml"; then
      echo "--- $package (native backend)"
      cargo run --quiet -p "$package" --no-default-features --features native
    fi
  else
    echo "--- $package (tests)"
    cargo test --quiet -p "$package"
  fi
done
