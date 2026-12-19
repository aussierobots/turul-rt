#!/usr/bin/env bash
# ADR-001 M0a public-API report: for every library crate in both pinned framework repos (default
# features, locked resolution), build nightly rustdoc JSON and list public items that name tokio.
# Nightly is used only for rustdoc JSON (`cargo +nightly`); turul-rt's rust-toolchain.toml is unchanged.
# Each repo builds into its own target dir under .inputs/target/ (not the shared CARGO_TARGET_ROOT).
# Output: public-api-tokio.tsv (items), public-api-crates.tsv (per crate status and counts).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
inputs="$here/.inputs"
printf 'repo\tcrate\titem\titem_kind\ttokio_path\n' > "$here/public-api-tokio.tsv"
printf 'repo\tcrate\tstatus\tpublic_items\ttokio_items\n' > "$here/public-api-crates.tsv"

for repo in turul-a2a turul-mcp-framework; do
  root="$inputs/$repo"
  export CARGO_TARGET_DIR="$inputs/target/$repo"
  mkdir -p "$CARGO_TARGET_DIR"
  libs=$(cd "$root" && cargo metadata --locked --no-deps --format-version 1 | python3 -c '
import json, sys
m = json.load(sys.stdin)
ids = set(m["workspace_members"])
for p in m["packages"]:
    if p["id"] in ids and any("lib" in t["kind"] or "rlib" in t["kind"] for t in p["targets"]):
        print(p["name"])
')
  while read -r crate; do
    [ -n "$crate" ] || continue
    if (cd "$root" && cargo +nightly rustdoc --locked -p "$crate" --lib -- -Z unstable-options --output-format json > "$CARGO_TARGET_DIR/$crate.rustdoc.log" 2>&1); then
      json="$CARGO_TARGET_DIR/doc/${crate//-/_}.json"
      python3 "$here/public_api_tokio.py" "$json" "$repo" "$crate" >> "$here/public-api-tokio.tsv" 2> "$CARGO_TARGET_DIR/$crate.summary"
      summary=$(cat "$CARGO_TARGET_DIR/$crate.summary")
      pub=$(echo "$summary" | sed -n 's/.*public_items=\([0-9]*\).*/\1/p')
      tok=$(echo "$summary" | sed -n 's/.*tokio_items=\([0-9]*\).*/\1/p')
      printf '%s\t%s\tok\t%s\t%s\n' "$repo" "$crate" "$pub" "$tok" >> "$here/public-api-crates.tsv"
    else
      printf '%s\t%s\tRUSTDOC_FAILED (see %s)\t-\t-\n' "$repo" "$crate" "$CARGO_TARGET_DIR/$crate.rustdoc.log" >> "$here/public-api-crates.tsv"
    fi
    echo "$repo $crate" >&2
  done <<< "$libs"
done
