#!/usr/bin/env bash
# Runs the WebAssembly backend's tests on both of its targets: under Wasmtime for WASI, and in a headless browser.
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
driver="${CHROMEDRIVER:-${CHROMEWEBDRIVER:+$CHROMEWEBDRIVER/chromedriver}}"
driver="${driver:-$(command -v chromedriver || true)}"
if [[ ! -x "$driver" ]]; then
  echo "FAIL: no ChromeDriver: set CHROMEDRIVER"
  exit 1
fi

CARGO_TARGET_WASM32_WASIP2_RUNNER="wasmtime run" \
  cargo test --locked -p turul-rt-wasm --target wasm32-wasip2
CHROMEDRIVER="$driver" CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
  cargo test --locked -p turul-rt-wasm --target wasm32-unknown-unknown
for target in wasm32-wasip2 wasm32-unknown-unknown; do
  cargo clippy --locked -p turul-rt-wasm --target "$target" --all-targets -- -D warnings
  cargo "+$(sed -n 's/^rust-version = "\(.*\)"/\1/p' Cargo.toml)" check --locked -p turul-rt-wasm --target "$target"
done
