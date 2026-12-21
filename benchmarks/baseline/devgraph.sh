#!/usr/bin/env bash
# Dev-dependency audit. For each framework feature set, and for each framework's whole workspace, compares the
# normal graph with the normal-plus-dev graph (`cargo tree`, resolution only, no build) in the plain clones under
# .inputs/ (run pin.sh first). Writes:
#   devgraph-sets.tsv      one row per set: package counts, tokio features and direct dependents, each for the
#                          normal graph and for what the dev graph adds
#   devgraph-packages.tsv  every package only the dev graph reaches (set, package, version)
# With --check the tables are written to a temporary directory and compared with the committed ones; the script exits
# non-zero when they differ, which is how CI enforces the dev-dependency graph.
#
# The graph depends on the host: platform-specific dependencies follow the target, and whatever sits under a procedural
# macro follows the build host. Each host therefore has its own tables, resolved for itself: the two files above on
# aarch64 macOS, and the same names with the host triple before `.tsv` elsewhere.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
target=$(rustc -vV | sed -n 's/^host: //p')
suffix=
[ "$target" = aarch64-apple-darwin ] || suffix=".$target"
sets_table="devgraph-sets$suffix.tsv"
packages_table="devgraph-packages$suffix.tsv"
inputs="$here/.inputs"
out="$here"
check=no
if [ "${1:-}" = "--check" ]; then check=yes; out="$(mktemp -d)"; fi

# set | repo | cargo tree arguments
SETS='turul-a2a-default|turul-a2a|-p turul-a2a
turul-a2a-no-default|turul-a2a|-p turul-a2a --no-default-features
turul-a2a-grpc|turul-a2a|-p turul-a2a --features grpc
turul-a2a-aws-lambda|turul-a2a|-p turul-a2a-aws-lambda
turul-a2a-client|turul-a2a|-p turul-a2a-client
mcp-stateless-2026|turul-mcp-framework|-p turul-mcp-server --no-default-features --features http,sse,protocol-2026-07-28
mcp-default|turul-mcp-framework|-p turul-mcp-server
mcp-lane-2025-11-25|turul-mcp-framework|-p turul-mcp-server --no-default-features --features http,sse,protocol-2025-11-25
mcp-client|turul-mcp-framework|-p turul-mcp-client
mcp-aws-lambda|turul-mcp-framework|-p turul-mcp-aws-lambda
turul-a2a-workspace|turul-a2a|--workspace
turul-mcp-workspace|turul-mcp-framework|--workspace'

printf 'set\trepo\tnormal_packages\tdev_only_packages\ttokio_features_normal\ttokio_features_added_by_dev\ttokio_dependents_added_by_dev\tpublished_server_0_3_in_dev_graph\n' > "$out/$sets_table"
printf 'set\tpackage\tversion\n' > "$out/$packages_table"

# Packages as "name version", one per line, sorted.
packages() { awk '{print $1 " " $2}' | sort -u; }

# tokio features enabled in the graph of the given edge kinds, comma separated.
tokio_features() {
  local root=$1 kinds=$2; shift 2
  (cd "$root" && cargo tree --locked --target "$target" "$@" -e "$kinds,features" -i tokio --prefix none -f '{p} {f}' 2>/dev/null) |
    awk '/^tokio feature/ {gsub(/"/,"",$3); print $3}' | sort -u
}

# Direct dependents of tokio in the graph of the given edge kinds, one per line, sorted.
tokio_dependents() {
  local root=$1 kinds=$2; shift 2
  (cd "$root" && cargo tree --locked --target "$target" "$@" -e "$kinds" -i tokio --depth 1 --prefix none -f '{p}' 2>/dev/null) |
    awk 'NR>1 && $1 != "tokio" {print $1}' | sort -u
}

join_commas() { local joined; joined=$(paste -sd, -); printf '%s\n' "${joined:-none}"; }

while IFS='|' read -r set repo args; do
  root="$inputs/$repo"
  # shellcheck disable=SC2086
  normal=$(cd "$root" && cargo tree --locked --target "$target" $args -e normal --prefix none -f '{p}' | packages)
  # shellcheck disable=SC2086
  with_dev=$(cd "$root" && cargo tree --locked --target "$target" $args -e normal,dev --prefix none -f '{p}' | packages)
  dev_only=$(comm -13 <(printf '%s\n' "$normal") <(printf '%s\n' "$with_dev"))
  printf '%s\n' "$dev_only" | awk -v s="$set" 'NF {print s "\t" $1 "\t" $2}' >> "$out/$packages_table"

  normal_features=none; added_features=none; added_dependents=none
  if printf '%s\n' "$with_dev" | grep -q '^tokio '; then
    # shellcheck disable=SC2086
    normal_list=$(tokio_features "$root" normal $args)
    # shellcheck disable=SC2086
    dev_list=$(tokio_features "$root" normal,dev $args)
    normal_features=$(printf '%s\n' "$normal_list" | awk NF | join_commas)
    added_features=$(comm -13 <(printf '%s\n' "$normal_list") <(printf '%s\n' "$dev_list") | awk NF | join_commas)
    # shellcheck disable=SC2086
    added_dependents=$(comm -13 <(tokio_dependents "$root" normal $args) <(tokio_dependents "$root" normal,dev $args) | awk NF | join_commas)
  fi
  legacy=no
  if printf '%s\n' "$dev_only" | grep -q '^turul-mcp-server v0\.3\.'; then legacy=yes; fi

  normal_count=$(printf '%s\n' "$normal" | grep -c . || true)
  dev_count=$(printf '%s\n' "$dev_only" | grep -c . || true)
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$set" "$repo" "$normal_count" "$dev_count" "$normal_features" "$added_features" "$added_dependents" "$legacy" >> "$out/$sets_table"
  echo "done $set" >&2
done <<< "$SETS"
column -t -s $'\t' "$out/$sets_table" >&2

if [ "$check" = yes ]; then
  status=0
  for table in "$sets_table" "$packages_table"; do
    if [ -f "$here/$table" ]; then
      diff -u "$here/$table" "$out/$table" || status=1
    else
      # Printed so that the table for a new host can be committed from a log.
      echo "no committed $table; the graph here is:" >&2
      cat "$out/$table"
      status=1
    fi
  done
  [ "$status" = 0 ] && echo "the dev-dependency graph matches the committed audit" >&2
  exit "$status"
fi
