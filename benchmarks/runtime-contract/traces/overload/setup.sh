#!/usr/bin/env bash
# `setup.sh`: the two servers from the copies of turul-rt and turul-http beside this script.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
export CARGO_TARGET_DIR=$W/target
mkdir -p "$W/bin"
cd "$W/turul-http"
python3 -I "$W/admit.py" "$W/turul-http"
cargo build -q --release -p turul-http-rpc
cp "$CARGO_TARGET_DIR/release/turul-http-rpc" "$W/bin/native"
python3 -I "$W/inplace.py" "$W/turul-http"
sed -i 's|^\[dependencies\]$|[dependencies]\nturul-rt-tokio = { path = "../../../turul-rt/crates/turul-rt-tokio", features = ["tuning"] }|' benchmarks/rpc/Cargo.toml
cargo build -q --release -p turul-http-rpc --features turul-rt/tokio
cp "$CARGO_TARGET_DIR/release/turul-http-rpc" "$W/bin/tokio"
sha256sum "$W"/bin/*
