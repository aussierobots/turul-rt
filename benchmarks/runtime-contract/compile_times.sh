#!/usr/bin/env bash
# Times `cargo check`, `cargo build` and `cargo build --release` for a consumer of each turul-rpc and backend feature set:
# from a clean target directory, then again after touching the consumer's source. Each consumer is a generated crate
# outside the workspace, built offline from the sources already on this machine. Writes compile-times.tsv here
# (columns: consumer, command, state, run, seconds, crates compiled) and compile-times-env.tsv. Needs a quiet machine.
# With SET=facade the consumers are of this repository's own crates, and the files are facade-compile-times*.tsv.
#
# Usage: compile_times.sh SCRATCH_DIR
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
scratch="${1:?a scratch directory outside the repository}"
runs="${RUNS:-3}"
unset RUSTC_WRAPPER CARGO_BUILD_RUSTC_WRAPPER

consumer() { # name, dependency lines, source line
  local dir="$scratch/consumers/$1"
  mkdir -p "$dir/src"
  printf '[package]\nname = "consumer"\nversion = "0.0.0"\nedition = "2024"\npublish = false\n\n[dependencies]\n%b\n[workspace]\n' "$2" > "$dir/Cargo.toml"
  printf 'fn main() {\n    %s\n}\n' "$3" > "$dir/src/main.rs"
  (cd "$dir" && cargo generate-lockfile --offline --quiet)
}

if [[ "${SET:-rpc}" == facade ]]; then
  contract='let _ = turul_rt_core::CancellationToken::new();'
  runtime='let _ = turul_rt::Runtime::builder().build();'
  rt="turul-rt = { path = \"$repo/crates/turul-rt\""
  consumer contract "turul-rt-core = { path = \"$repo/crates/turul-rt-core\" }\n" "$contract"
  consumer native "$rt }\n" "$runtime"
  consumer tokio "$rt, default-features = false, features = [\"tokio\"] }\n" "$runtime"
  consumer both "$rt, features = [\"tokio\"] }\n" "$runtime"
  names="contract native tokio both"
  prefix=facade-compile-times
else
  rpc='version = "=0.2.5", default-features = false'
  use_id='let _ = turul_rpc::RequestId::Number(1);'
  consumer core 'turul-rpc-core = "=0.2.5"\n' 'let _ = turul_rpc_core::types::RequestId::Number(1);'
  consumer codec 'turul-rpc-jsonrpc = "=0.2.5"\n' 'let _ = turul_rpc_jsonrpc::parse_json_rpc_message("{}");'
  consumer facade "turul-rpc = { $rpc }\n" "$use_id"
  consumer server "turul-rpc = { $rpc, features = [\"async\"] }\n" "$use_id"
  consumer streams "turul-rpc = { $rpc, features = [\"streams\"] }\n" "$use_id"
  consumer streams-tokio "turul-rpc = { $rpc, features = [\"streams\"] }\nturul-rt-tokio = { path = \"$repo/crates/turul-rt-tokio\" }\n" "$use_id let _ = turul_rt_tokio::Runtime::current_thread();"
  consumer streams-native "turul-rpc = { $rpc, features = [\"streams\"] }\nturul-rt-native = { path = \"$repo/crates/turul-rt-native\" }\n" "$use_id let _ = turul_rt_native::Runtime::current_thread();"
  consumer streams-native-candidates "turul-rpc = { $rpc, features = [\"streams\"] }\nturul-rt-native = { path = \"$repo/crates/turul-rt-native\", features = [\"candidates\"] }\n" "$use_id let _ = turul_rt_native::Runtime::current_thread();"
  names="core codec facade server streams streams-tokio streams-native streams-native-candidates"
  prefix=compile-times
fi

out="$here/$prefix.tsv"
"$repo/benchmarks/baseline/env.sh" > "$here/$prefix-env.tsv"
printf 'consumer\tcommand\tstate\trun\tseconds\tcrates\n' > "$out"
timed() { # consumer, command words, state, run
  local name=$1 command=$2 state=$3 run=$4 log="$scratch/build.log" began ended
  began=$(python3 -c 'import time; print(time.monotonic())')
  # shellcheck disable=SC2086
  (cd "$scratch/consumers/$name" && CARGO_TARGET_DIR="$scratch/target" cargo $command --offline 2> "$log")
  ended=$(python3 -c 'import time; print(time.monotonic())')
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$name" "$command" "$state" "$run" \
    "$(python3 -c "print(f'{$ended - $began:.2f}')")" "$(grep -cE '^ +(Compiling|Checking) ' "$log" || true)" >> "$out"
}
for run in $(seq "$runs"); do
  for name in $names; do
    for command in check build "build --release"; do
      rm -rf "$scratch/target"
      timed "$name" "$command" clean "$run"
      touch "$scratch/consumers/$name/src/main.rs"
      timed "$name" "$command" touched "$run"
    done
  done
done
