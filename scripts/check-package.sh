#!/usr/bin/env bash
# Verifies the publishable crates as a consumer would get them: packages them, unpacks the packages beside each other,
# builds and runs their tests there, and builds an application that depends on the unpacked facade through its public
# API alone. Nothing is published and, once dependencies are fetched, nothing is downloaded.
#
# Usage: scripts/check-package.sh [OUT]
#   OUT (default: <target>/package-check) receives the unpacked packages in OUT/crates, for another repository to build
#   against: name each directory in a [patch.crates-io] table. It is removed and rewritten: it has to be new, empty or
#   one that this script made.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
target="${CARGO_TARGET_DIR:-$root/target}"
out="${1:-$target/package-check}"
# In publishing order: each depends only on those before it.
publishable=(turul-rt-macros turul-rt-executor turul-rt-core turul-rt-wasm turul-rt-tokio turul-rt-native turul-rt)
never_published=(turul-rt-fixtures)

# A new crate has to say which it is.
listed=$(printf '%s\n' "${publishable[@]}" "${never_published[@]}" | sort)
present=$(for d in crates/*/; do basename "$d"; done | sort)
if [[ "$listed" != "$present" ]]; then
  echo "FAIL: crates/ and the lists in $0 differ:"
  diff <(echo "$listed") <(echo "$present") || true
  exit 1
fi

# Removed only if this script made it: the marker says so.
marker=.package-check
if [[ -e "$out" || -L "$out" ]]; then
  if [[ -L "$out" || ! -d "$out" || ( ! -f "$out/$marker" && -n "$(ls -A "$out")" ) ]]; then
    echo "FAIL: $out is not empty and this script did not make it; it is left alone"
    exit 1
  fi
fi

cargo fetch --quiet --locked
rm -rf -- "$out"
mkdir -p "$out/crates" "$out/app/src" "$out/source"
: > "$out/$marker"
# Cargo resolves the packages against each other only when they may be published, which in the repository none may:
# package a copy of the tree that lets these be.
git ls-files -co --exclude-standard -z | while IFS= read -r -d '' file; do
  [[ -e "$file" || -L "$file" ]] && printf '%s\0' "$file"
done | tar --null -cf - -T - | tar -xf - -C "$out/source"
for c in "${publishable[@]}"; do
  grep -v '^publish = false$' "crates/$c/Cargo.toml" > "$out/source/crates/$c/Cargo.toml"
done
flags=()
for c in "${publishable[@]}"; do flags+=(-p "$c"); done
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# Cargo unpacks a package it verifies against into its cache and keeps it under the name and version, which stay the
# same while the sources change. Those of these crates from local registries are removed, so that the packages just made
# are what gets built.
for c in "${publishable[@]}"; do
  rm -rf -- "${CARGO_HOME:-$HOME/.cargo}"/registry/src/-*/"$c-$version"
done
# Verification builds them too, and its earlier builds of the same version would be taken as current.
(cd "$out/source" && CARGO_TARGET_DIR="$target/package-check-package" cargo clean --offline --quiet "${flags[@]}")
(cd "$out/source" && CARGO_TARGET_DIR="$target/package-check-package" cargo package --offline --allow-dirty --quiet "${flags[@]}")

patch="[patch.crates-io]"
members=""
for c in "${publishable[@]}"; do
  tar -xzf "$target/package-check-package/package/$c-$version.crate" -C "$out/crates"
  for licence in LICENSE-MIT LICENSE-APACHE; do
    [[ -s "$out/crates/$c-$version/$licence" ]] || { echo "FAIL: $c is packaged without $licence"; exit 1; }
  done
  patch+=$'\n'"$c = { path = \"$c-$version\" }"
  members+="\"$c-$version\", "
done
printf '[workspace]\nresolver = "3"\nmembers = [%s]\n\n%s\n' "$members" "$patch" > "$out/crates/Cargo.toml"
cp Cargo.lock "$out/crates/Cargo.lock"

# A relative link in a packaged document has to resolve inside its package: a consumer has nothing else.
python3 -I - "$out/crates" <<'EOF'
import pathlib, re, sys

root = pathlib.Path(sys.argv[1]).resolve()
broken = []
for document in sorted(root.glob("*/**/*.md")):
    package = root / document.relative_to(root).parts[0]
    for link in re.findall(r"\]\(\s*<?([^)>\s]+)", document.read_text()):
        path = link.split("#")[0]
        if not path or re.match(r"[a-z][a-z0-9+.-]*:", path, re.I):
            continue
        target = (document.parent / path).resolve()
        if not target.is_relative_to(package) or not target.exists():
            broken.append(f"{document.relative_to(root)}: {link}")
if broken:
    sys.exit("FAIL: links that do not resolve inside their package:\n  " + "\n  ".join(broken))
EOF

export CARGO_TARGET_DIR="$target/package-check-build"
# A packaged file carries a fixed old date whatever it holds, so Cargo would take an earlier build of the same version
# as current.
(cd "$out/crates" && cargo clean --offline --quiet "${flags[@]}")
echo "== the tests of each package, beside the other packages only"
(cd "$out/crates" && cargo test --offline --quiet --workspace --all-features)

echo "== an application on the packaged public API"
cat > "$out/app/Cargo.toml" <<EOF
[package]
name = "downstream-app"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
turul-rt = { version = "$version", default-features = false }

[features]
native = ["turul-rt/native"]
tokio = ["turul-rt/tokio"]

[workspace]

$(echo "$patch" | sed 's|path = "|path = "../crates/|')
EOF
cat > "$out/app/src/main.rs" <<'EOF'
use turul_rt::prelude::*;

#[turul_rt::main]
async fn main() {
    let handle = RuntimeHandle::current();
    let task = handle.spawn(async { 6 * 7 });
    assert_eq!(task.await.expect("the task"), 42);
    println!("ran");
}
EOF
cp Cargo.lock "$out/app/Cargo.lock"
(
  cd "$out/app"
  cargo run --offline --quiet --features native
  TURUL_BACKEND=tokio cargo run --offline --quiet --features tokio
  TURUL_BACKEND=tokio cargo run --offline --quiet --features native,tokio
  cargo run --offline --quiet --features native,tokio
  if cargo tree --offline -e normal --features native --prefix none | grep -q '^tokio '; then
    echo "FAIL: the native-only application contains tokio"
    exit 1
  fi
)
echo "PASS: ${#publishable[@]} packages"
