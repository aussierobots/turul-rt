#!/usr/bin/env bash
# bin/{native,tokio,stamped}: instrumented. plain/{native,tokio}: the same revisions untouched. Tokio is built with the
# `tuning` feature, without which it ignores TURUL_RT_TOKIO_EVENT_INTERVAL.
set -euo pipefail
W=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$W/bin" "$W/plain" "$W/plainsrc"
for r in turul-rt turul-http; do
  [ -d "$W/plainsrc/$r" ] || git clone -q "/home/nick/$r" "$W/plainsrc/$r"
  git -C "$W/plainsrc/$r" checkout -q "$(git -C "$W/$r" rev-parse HEAD)"
done
servers() { # source-root out-dir
  export CARGO_TARGET_DIR="$W/target-$(basename "$2")"
  cd "$1/turul-http"
  cargo build -q --release --locked -p turul-http-rpc
  cp "$CARGO_TARGET_DIR/release/turul-http-rpc" "$2/native"
  cp benchmarks/rpc/Cargo.toml "$W/Cargo.toml.keep"
  sed -i 's|^\[dependencies\]$|[dependencies]\nturul-rt-tokio = { path = "../../../turul-rt/crates/turul-rt-tokio", features = ["tuning"] }|' benchmarks/rpc/Cargo.toml
  cargo build -q --release -p turul-http-rpc --features turul-rt/tokio
  cp "$CARGO_TARGET_DIR/release/turul-http-rpc" "$2/tokio"
  cp "$W/Cargo.toml.keep" benchmarks/rpc/Cargo.toml
  grep -q -a TURUL_RT_TOKIO_EVENT_INTERVAL "$2/tokio"
}
servers "$W/plainsrc" "$W/plain"
servers "$W" "$W/bin"
cd "$W/stamped" && CARGO_TARGET_DIR="$W/target-stamped" cargo build -q --release --offline && cp "$W/target-stamped/release/stamped" "$W/bin/"
gcc -O2 -shared -fPIC -o "$W/bin/epoll.so" "$W/epoll.c" -ldl -lpthread
