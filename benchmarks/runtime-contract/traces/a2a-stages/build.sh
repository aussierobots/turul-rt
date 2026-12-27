#!/usr/bin/env bash
# `build.sh`: plain and probed servers for native and Tokio, from clean copies of turul-rt and turul-http beside this
# script, into bin/.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
export CARGO_TARGET_DIR=$W/target
mkdir -p "$W/bin"
cd "$W/turul-http"
cp benchmarks/rpc/Cargo.toml "$W/Cargo.toml.keep"
both() {
  cp "$W/Cargo.toml.keep" benchmarks/rpc/Cargo.toml
  cargo build -q --release -p turul-http-rpc
  cp "$CARGO_TARGET_DIR/release/turul-http-rpc" "$W/bin/$1native"
  sed -i 's|^\[dependencies\]$|[dependencies]\nturul-rt-tokio = { path = "../../../turul-rt/crates/turul-rt-tokio", features = ["tuning"] }|' benchmarks/rpc/Cargo.toml
  cargo build -q --release -p turul-http-rpc --features turul-rt/tokio
  cp "$CARGO_TARGET_DIR/release/turul-http-rpc" "$W/bin/$1tokio"
  cp "$W/Cargo.toml.keep" benchmarks/rpc/Cargo.toml
}
both ""
python3 -I "$W/patch.py" "$W/turul-http"
both probe-
sha256sum "$W"/bin/* | tee "$W/bin.sha256"
