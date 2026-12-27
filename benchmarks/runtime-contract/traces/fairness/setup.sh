#!/usr/bin/env bash
# `setup.sh`: native and Tokio servers from the copies beside this script, and the case without computing calls.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
export CARGO_TARGET_DIR=$W/target
mkdir -p "$W/bin"
cd "$W/turul-http"
cargo build -q --release -p turul-http-rpc
cp "$CARGO_TARGET_DIR/release/turul-http-rpc" "$W/bin/native"
cp benchmarks/rpc/Cargo.toml "$W/Cargo.toml.keep"
sed -i 's|^\[dependencies\]$|[dependencies]\nturul-rt-tokio = { path = "../../../turul-rt/crates/turul-rt-tokio", features = ["tuning"] }|' benchmarks/rpc/Cargo.toml
cargo build -q --release -p turul-http-rpc --features turul-rt/tokio
cp "$CARGO_TARGET_DIR/release/turul-http-rpc" "$W/bin/tokio"
cp "$W/Cargo.toml.keep" benchmarks/rpc/Cargo.toml
python3 -I - "$W/turul-http/benchmarks/rpc/ceiling.py" <<'PY'
import sys
path = sys.argv[1]
text = open(path).read()
anchor = "def agent(name, loads, scratch, live_case=False):"
assert text.count(anchor) == 1
add = 'AGENT["a2a-live-notool-100k"] = {k: v for k, v in AGENT["a2a-live-100k"].items() if k != "tool"}\n\n\n'
open(path, "w").write(text.replace(anchor, add + anchor))
PY
sha256sum "$W"/bin/* | tee "$W/bin.sha256"
