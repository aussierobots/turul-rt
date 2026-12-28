#!/usr/bin/env bash
# Runs every example under examples/: a binary is run, a library with tests is tested. An example exits non-zero when
# its own assertions fail.
set -euo pipefail
cd "$(dirname "$0")/.."

# The backends are made available by features and chosen when a program starts, so the facade, which does both, is checked
# with none, each one and all of them.
for features in "--no-default-features" "" "--no-default-features --features tokio" "--features tokio" \
  "--features tokio,counters"; do
  echo "--- turul-rt ${features:-default features}"
  # shellcheck disable=SC2086
  cargo test --quiet -p turul-rt $features
  # shellcheck disable=SC2086
  cargo clippy --quiet -p turul-rt --all-targets $features -- -D warnings
done

# A build holds only what was asked for. The tree is read whole before it is searched, so that a search that stops early
# cannot fail the pipe and pass the check.
tree=$(cargo tree -p turul-rt -e normal --prefix none)
if grep -q '^tokio ' <<<"$tree"; then
  echo "tokio is in a build that did not ask for it" >&2
  exit 1
fi
tree=$(cargo tree -p turul-rt -e normal --prefix none --no-default-features --features tokio)
if grep -q '^turul-rt-native ' <<<"$tree"; then
  echo "the native backend is in a build that left it out" >&2
  exit 1
fi

for dir in examples/*/; do
  package="example-$(basename "$dir")"
  if [ -f "$dir/src/main.rs" ]; then
    echo "--- $package"
    cargo run --quiet -p "$package"
    echo "--- $package (tokio backend)"
    TURUL_BACKEND=tokio cargo run --quiet -p "$package" --features turul-rt/tokio
  else
    echo "--- $package (tests)"
    cargo test --quiet -p "$package"
  fi
done

# The commands the workload guides show are run as they are written, and each one that sets a variable must be of the
# form run here.
shown=$(grep -h '^TURUL_' docs/workloads/*.md | sort -u)
commands=$(grep -hE '^(TURUL_[A-Z_]+=[A-Za-z0-9_:.-]+ )+cargo run -p example-workload-guides( --features turul-rt/tokio)?$' \
  docs/workloads/*.md | sort -u)
if [[ -z "$commands" || "$commands" != "$shown" ]]; then
  echo "a command in the workload guides is not one this script runs" >&2
  exit 1
fi
while IFS= read -r command; do
  echo "--- $command"
  eval "${command/cargo run/cargo run --quiet}"
done <<<"$commands"

# Naming a backend that the build does not contain fails for that reason, rather than running on another.
if said=$(TURUL_BACKEND=tokio cargo run --quiet -p example-spawn-and-join 2>&1); then
  echo "an example ran although its backend was not in the build" >&2
  exit 1
fi
if ! grep -q 'is not in this build' <<<"$said"; then
  echo "an example failed for another reason than its absent backend:" >&2
  echo "$said" >&2
  exit 1
fi

# A program that renames the dependency names it to the attribute. This needs a manifest of its own, so it is written
# outside the workspace, with the workspace's lock file so that it builds what the workspace builds.
root=$PWD
renamed=$(mktemp -d)
trap 'rm -rf "$renamed"' EXIT
mkdir "$renamed/src"
cp Cargo.lock "$renamed/"
cat > "$renamed/Cargo.toml" <<TOML
[package]
name = "renamed-dependency"
version = "0.0.1"
edition = "2024"

[dependencies]
rt = { package = "turul-rt", path = "$root/crates/turul-rt" }

[workspace]
TOML
cat > "$renamed/src/main.rs" <<'RUST'
#[rt::main(crate = rt, current_thread)]
async fn main() {
    assert!(rt::RuntimeHandle::try_current().is_some());
}
RUST
echo "--- a renamed dependency"
target=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
CARGO_TARGET_DIR="$target/renamed-dependency" cargo run --quiet --manifest-path "$renamed/Cargo.toml"
