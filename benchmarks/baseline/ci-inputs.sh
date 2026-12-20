#!/usr/bin/env bash
# Prepares .inputs/ the way CI needs it: a plain clone of each framework at the commit pins.tsv records, with the
# captured lock file where the framework does not track one. pin.sh does the same from local checkouts.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
inputs="$here/.inputs"
mkdir -p "$inputs"

while IFS=$'\t' read -r repo head _ _ _ lock _; do
  [ "$repo" = repo ] && continue
  dst="$inputs/$repo"
  if [ ! -d "$dst/.git" ]; then git clone -q "https://github.com/aussierobots/$repo" "$dst"; fi
  git -C "$dst" checkout -q --detach "$head"
  if [ "$lock" = captured ]; then cp "$here/locks/$repo.Cargo.lock" "$dst/Cargo.lock"; fi
done < "$here/pins.tsv"
