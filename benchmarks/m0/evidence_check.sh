#!/usr/bin/env bash
# ADR-001 M0a: re-count the #[tokio::test] figures that docs/plans/adr-001-evidence.md states
# (its "Baseline facts" first row) and compare. Counts come from grep over the pinned clones.
# Output: evidence-check.tsv (repo, scope, counted, claimed, match).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
inputs="$here/.inputs"
count() { grep -r --include='*.rs' -c '#\[tokio::test' "$1" | awk -F: '{s+=$NF} END {print s+0}'; }
printf 'repo\tscope\tcounted\tclaimed\tmatch\n' > "$here/evidence-check.tsv"
row() { # repo scope counted claimed
  local m=same; [ "$3" = "$4" ] || m=differs
  printf '%s\t%s\t%s\t%s\t%s\n' "$1" "$2" "$3" "$4" "$m" >> "$here/evidence-check.tsv"
}
row turul-a2a "all .rs" "$(count "$inputs/turul-a2a")" 983
row turul-a2a "crates/" "$(count "$inputs/turul-a2a/crates")" 944
row turul-mcp-framework "all .rs" "$(count "$inputs/turul-mcp-framework")" 1541
row turul-mcp-framework "crates/" "$(count "$inputs/turul-mcp-framework/crates")" 983
