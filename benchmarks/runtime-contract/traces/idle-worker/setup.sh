#!/usr/bin/env bash
# `setup.sh`: native RPC servers from the copies beside this script, without the probe and with it.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
export CARGO_TARGET_DIR=$W/target
mkdir -p "$W/bin" "$W/out"
cd "$W/turul-http"
cargo build -q --release -p turul-http-rpc
cp "$CARGO_TARGET_DIR/release/turul-http-rpc" "$W/bin/native"
cargo build -q --release -p turul-http-rpc --features turul-rt/tokio
cp "$CARGO_TARGET_DIR/release/turul-http-rpc" "$W/bin/load"
python3 -I "$W/patch.py" "$W/turul-rt"
cargo build -q --release -p turul-http-rpc
cp "$CARGO_TARGET_DIR/release/turul-http-rpc" "$W/bin/probe"
sha256sum "$W"/bin/* | tee "$W/bin.sha256"
