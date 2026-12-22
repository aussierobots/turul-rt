#!/usr/bin/env bash
# Makes a throwaway copy of this repository that builds against async-executor with fix.patch applied, so that the patched
# crate can be tried without being carried here.
# Usage: docs/upstream/async-executor-drop-race/with-fix.sh NEW_DIR, then run cargo inside NEW_DIR/tree.
set -euo pipefail
[[ $# -eq 1 ]] || { echo "usage: $0 NEW_DIR" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
root=$(git -C "$here" rev-parse --show-toplevel)
# Refuses a directory that exists, so nothing is ever overwritten.
mkdir "$1"
out=$(cd "$1" && pwd)
case "$out/" in "$root"/*)
  rmdir "$out"
  echo "$1 is inside the repository, which would copy into itself" >&2
  exit 2
  ;;
esac

source_dir=$(cargo metadata --format-version 1 --locked --manifest-path "$root/Cargo.toml" |
  python3 -I -c 'import json, os, sys
print(next(os.path.dirname(p["manifest_path"]) for p in json.load(sys.stdin)["packages"] if p["name"] == "async-executor"))')
cp -R "$source_dir" "$out/async-executor"
chmod -R u+w "$out/async-executor"
patch -s -d "$out/async-executor" -p1 <"$here/fix.patch"

mkdir "$out/tree" "$out/.cargo"
git -C "$root" ls-files -z --cached --others --exclude-standard | tar -C "$root" --null -T - -cf - | tar -C "$out/tree" -xf -
printf '[patch.crates-io]\nasync-executor = { path = "async-executor" }\n' >"$out/.cargo/config.toml"

for manifest in "$out/tree/Cargo.toml" "$out/tree/docs/upstream/async-executor-drop-race/Cargo.toml"; do
  # Cargo reads the configuration above the directory it runs in.
  users=$(cd "$(dirname "$manifest")" && cargo update --quiet -p async-executor && cargo tree --quiet -i async-executor)
  grep -qF "($out/async-executor)" <<<"$users" ||
    { echo "the patched async-executor is not the one $manifest builds with" >&2; exit 1; }
done
echo "$out/tree builds with async-executor patched"
