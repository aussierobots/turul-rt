#!/usr/bin/env bash
# Runs the tests of the WebAssembly backend and of the facade on both targets: under Wasmtime for WASI, and in a
# headless browser.
# Needs `wasmtime`, `wasm-bindgen-test-runner` of the version of `wasm-bindgen` in Cargo.lock, and a ChromeDriver that
# matches the installed Chrome, named by CHROMEDRIVER, or in CHROMEWEBDRIVER, or on the path.
set -euo pipefail
cd "$(dirname "$0")/.."

locked=$(awk '$0 == "name = \"wasm-bindgen\"" { getline; gsub(/version = |"/, ""); print }' Cargo.lock)
runner=$(wasm-bindgen-test-runner --version | awk '{ print $NF }')
if [[ "$runner" != "$locked" ]]; then
  echo "FAIL: wasm-bindgen-test-runner is $runner and Cargo.lock has wasm-bindgen $locked"
  exit 1
fi
packages=(-p turul-rt-wasm -p turul-rt)
CARGO_TARGET_WASM32_WASIP2_RUNNER="wasmtime run" \
  cargo test --locked "${packages[@]}" --target wasm32-wasip2
# The examples build unchanged for both targets, but for the one that uses Tokio's own clock. Those that set nothing the
# targets refuse are run as WASI commands.
examples=(mpsc-pipeline scope-cancellation spawn-and-join timeouts-and-intervals token-trees)
for target in wasm32-wasip2 wasm32-unknown-unknown; do
  cargo build --locked "${examples[@]/#/-pexample-}" --target "$target"
done
for example in mpsc-pipeline scope-cancellation timeouts-and-intervals token-trees; do
  CARGO_TARGET_WASM32_WASIP2_RUNNER="wasmtime run" cargo run --locked -p "example-$example" --target wasm32-wasip2
done
for target in wasm32-wasip2 wasm32-unknown-unknown; do
  cargo clippy --locked "${packages[@]}" --target "$target" --all-targets -- -D warnings
  cargo "+$(sed -n 's/^rust-version = "\(.*\)"/\1/p' Cargo.toml)" check --locked "${packages[@]}" --target "$target"
done
# The browser tests come last, so that a machine without a ChromeDriver still runs everything else.
driver="${CHROMEDRIVER:-${CHROMEWEBDRIVER:+$CHROMEWEBDRIVER/chromedriver}}"
driver="${driver:-$(command -v chromedriver || true)}"
if [[ ! -x "$driver" ]]; then
  echo "FAIL: no ChromeDriver: set CHROMEDRIVER"
  exit 1
fi

CHROMEDRIVER="$driver" CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
  cargo test --locked "${packages[@]}" --target wasm32-unknown-unknown
