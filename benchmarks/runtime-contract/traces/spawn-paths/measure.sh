#!/usr/bin/env bash
# `measure.sh [FUTURES]`: binary size and rebuild time of a program that spawns FUTURES distinct future types on Tokio,
# handing each to `tokio::spawn` as it is (a concrete path, monomorphised for each) or boxed and erased first (what a
# contract that does not name the backend does).
set -euo pipefail
count=${1:-200}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/src"
cat > "$work/Cargo.toml" <<TOML
[package]
name = "spawn-paths"
version = "0.0.0"
edition = "2024"
[dependencies]
tokio = { version = "1.55", default-features = false, features = ["rt-multi-thread"] }
[workspace]
[profile.release]
strip = true
[[bin]]
name = "concrete"
path = "src/concrete.rs"
[[bin]]
name = "erased"
path = "src/erased.rs"
TOML
erased='tokio::spawn(Box::pin(f) as std::pin::Pin<Box<dyn Future<Output = u64> + Send>>)'
for path in concrete erased; do
  [[ $path == concrete ]] && inner='tokio::spawn(f)' || inner=$erased
  {
    for ((i = 0; i < count; i++)); do
      echo "async fn work$i(x: u64) -> u64 { tokio::task::yield_now().await; x.wrapping_mul($((2 * i + 3))) }"
    done
    echo "fn spawn<F: Future<Output = u64> + Send + 'static>(f: F) -> tokio::task::JoinHandle<u64> { $inner }"
    echo 'fn main() { let rt = tokio::runtime::Runtime::new().unwrap(); let out = rt.block_on(async { let mut total = 0;'
    for ((i = 0; i < count; i++)); do echo "total ^= spawn(work$i($i)).await.unwrap();"; done
    echo 'total }); println!("{out}"); }'
  } > "$work/src/$path.rs"
done
export CARGO_TARGET_DIR=$work/target
printf 'path\tfutures\tbytes\trebuild_s\n'
for path in concrete erased; do
  cargo build -q --release --manifest-path "$work/Cargo.toml" --bin "$path"
  for _ in 1 2 3; do
    touch "$work/src/$path.rs"
    seconds=$( { TIMEFORMAT=%R; time cargo build -q --release --manifest-path "$work/Cargo.toml" --bin "$path"; } 2>&1 )
    printf '%s\t%s\t%s\t%s\n' "$path" "$count" "$(wc -c < "$work/target/release/$path" | tr -d ' ')" "$seconds"
  done
done
