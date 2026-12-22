#!/usr/bin/env bash
# A throwaway copy of async-io, at the locked version, with diagnostic patches applied. For measurement only: nothing
# in the workspace depends on it.
#
# Usage: async-io-variant.sh NEW_DIR PATCH...
# Prints the value to give `cargo --config` so that a build uses the copy. Build in a clone: cargo rewrites Cargo.lock.
set -euo pipefail
repo="$(cd "$(dirname "$0")/../.." && pwd)"
out="${1:?a new directory}"
shift
[[ $# -gt 0 ]] || { echo "at least one patch" >&2; exit 2; }
[[ ! -e "$out" ]] || { echo "$out already exists" >&2; exit 2; }
patches=()
for p in "$@"; do patches+=("$(cd "$(dirname "$p")" && pwd)/$(basename "$p")"); done

source="$(cargo metadata --manifest-path "$repo/Cargo.toml" --format-version 1 --locked |
    python3 -c 'import json, os, sys
print(next(os.path.dirname(p["manifest_path"]) for p in json.load(sys.stdin)["packages"] if p["name"] == "async-io"))')"
mkdir -p "$(dirname "$out")"
cp -R "$source" "$out"
chmod -R u+w "$out"
out="$(cd "$out" && pwd)"
[[ "$out" != "$repo"/* ]] || { rm -rf "$out"; echo "the copy must be outside the repository" >&2; exit 2; }
for p in "${patches[@]}"; do patch -d "$out" -p1 -s <"$p"; done
printf 'patch.crates-io.async-io.path="%s"\n' "$out"
