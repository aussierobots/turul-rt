#!/usr/bin/env bash
# Input pinning. Reads ~/turul-a2a and ~/turul-mcp-framework as they are: records their current
# HEAD and compares it with the commit docs/plans/adr-001-evidence.md was checked against. It never checks
# out an older commit. Builds and benchmarks run in a plain git clone of each repo's HEAD under
# benchmarks/baseline/.inputs/ (git-ignored). No git worktrees. Nothing under ~/turul-a2a or
# ~/turul-mcp-framework is written (only read-only git commands run there).
# Output: TSV with repo, source HEAD, HEAD date, evidence commit, match flag.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
inputs="$here/.inputs"
mkdir -p "$inputs"

pin() { # $1 name, $2 source repo, $3 evidence-doc commit (short)
  local name=$1 src=$2 evidence=$3 head date dst match
  head=$(git -C "$src" rev-parse HEAD)
  date=$(git -C "$src" log -1 --format=%cs HEAD)
  dst="$inputs/$name"
  if [ ! -d "$dst/.git" ]; then
    git clone -q --no-hardlinks "$src" "$dst"
  fi
  git -C "$dst" checkout -q --detach "$head"
  # A repo that does not track Cargo.lock (turul-mcp-framework) gets a lock captured once into
  # locks/ and reused on every run, so resolved versions are reproducible. Commit the captured lock.
  if ! git -C "$dst" ls-files --error-unmatch Cargo.lock >/dev/null 2>&1; then
    if [ ! -f "$here/locks/$name.Cargo.lock" ]; then
      (cd "$dst" && cargo generate-lockfile >/dev/null 2>&1)
      cp "$dst/Cargo.lock" "$here/locks/$name.Cargo.lock"
    fi
    cp "$here/locks/$name.Cargo.lock" "$dst/Cargo.lock"
  fi
  if [ "$(git -C "$src" rev-parse --verify "$evidence^{commit}")" = "$head" ]; then match=same; else match=differs; fi
  local lock lsha
  if git -C "$dst" ls-files --error-unmatch Cargo.lock >/dev/null 2>&1; then lock=tracked; lsha=$(git -C "$dst" hash-object Cargo.lock); else lock=captured; lsha=$(shasum -a 256 "$here/locks/$name.Cargo.lock" | cut -d' ' -f1); fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$name" "$head" "$date" "$evidence" "$match" "$lock" "$lsha"
}

printf 'repo\tsource_head\thead_date\tevidence_commit\tvs_evidence\tlock\tlock_sha256\n'
pin turul-a2a "$HOME/turul-a2a" 83e9a6d
pin turul-mcp-framework "$HOME/turul-mcp-framework" dc8a74e
