set -euo pipefail
W=/u01/tmp/claude-1000/s/109187960598/scratchpad/steal
tune() { sed -i 's|^\[dependencies\]$|[dependencies]\nturul-rt-tokio = { path = "../../../turul-rt/crates/turul-rt-tokio", features = ["tuning"] }|' $W/turul-http/benchmarks/rpc/Cargo.toml; }
build() { # outdir prefix
  cd $W/turul-http
  export CARGO_TARGET_DIR=$W/target-$2
  cargo build -q --release -p turul-http-rpc; cp $CARGO_TARGET_DIR/release/turul-http-rpc $W/bin/$1native
  cp benchmarks/rpc/Cargo.toml $W/Cargo.toml.keep; tune
  cargo build -q --release -p turul-http-rpc --features turul-rt/tokio; cp $CARGO_TARGET_DIR/release/turul-http-rpc $W/bin/$1tokio
  cp $W/Cargo.toml.keep benchmarks/rpc/Cargo.toml; git checkout -q Cargo.lock 2>/dev/null || true
}
build probe- probe
# the untraced binaries: the same revisions with no patch
git -C $W/turul-rt stash -q; git -C $W/turul-http stash -q
build "" plain
git -C $W/turul-rt stash pop -q; git -C $W/turul-http stash pop -q
gcc -O2 -shared -fPIC -o $W/bin/epoll.so $W/epoll.c -ldl -lpthread
