set -euo pipefail
W=/u01/tmp/claude-1000/s/109187960598/scratchpad/queue
export CARGO_TARGET_DIR=$W/target
cd $W/turul-http
cargo build -q --release --locked -p turul-http-rpc; cp $CARGO_TARGET_DIR/release/turul-http-rpc $W/bin/probe-native
cp benchmarks/rpc/Cargo.toml $W/Cargo.toml.keep
sed -i 's|^\[dependencies\]$|[dependencies]\nturul-rt-tokio = { path = "../../../turul-rt/crates/turul-rt-tokio", features = ["tuning"] }|' benchmarks/rpc/Cargo.toml
cargo build -q --release -p turul-http-rpc --features turul-rt/tokio; cp $CARGO_TARGET_DIR/release/turul-http-rpc $W/bin/probe-tokio
cp $W/Cargo.toml.keep benchmarks/rpc/Cargo.toml
cp $W/../short/bin/native $W/../short/bin/tokio $W/bin/
gcc -O2 -shared -fPIC -o $W/bin/epoll.so $W/epoll.c -ldl -lpthread
