#!/usr/bin/env bash
# M0 input pinning. Reads ~/turul-a2a and ~/turul-mcp-framework as they are: records their current
# HEAD and compares it with the commit ADR-001's evidence doc was checked against. It never checks
# out an older commit. Builds and benchmarks run in a plain git clone of each repo's HEAD under
# benchmarks/m0/.inputs/ (git-ignored). No git worktrees. Nothing under ~/turul-a2a or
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
  if [ "$(git -C "$src" rev-parse --verify "$evidence^{commit}")" = "$head" ]; then match=same; else match=differs; fi
  printf '%s\t%s\t%s\t%s\t%s\n' "$name" "$head" "$date" "$evidence" "$match"
}

printf 'repo\tsource_head\thead_date\tevidence_commit\tvs_evidence\n'
pin turul-a2a "$HOME/turul-a2a" 83e9a6d
pin turul-mcp-framework "$HOME/turul-mcp-framework" dc8a74e
