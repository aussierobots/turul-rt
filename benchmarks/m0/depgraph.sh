#!/usr/bin/env bash
# ADR-001 M0a: reproduce the dependency audit (adr-001-impact.md "Dependency audit") and the
# tokio reachability for each framework feature set. Runs `cargo tree` (resolution only, no build)
# in the plain clones under .inputs/ (run pin.sh first). Writes:
#   depgraph-sets.tsv      one row per feature set: packages, tokio presence, tokio features,
#                          tokio direct dependents, workspace crates reached
#   depgraph-packages.tsv  every package in each normal graph (set, package, version)
#   audit.tsv              ADR-named crates per feature set: locked version or "absent"
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
inputs="$here/.inputs"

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
mcp-aws-lambda|turul-mcp-framework|-p turul-mcp-aws-lambda'

# Crates ADR-001 and impact.md name in the dependency audit.
AUDIT_CRATES='hyper hyper-util axum reqwest lambda_runtime lambda_http aws-config aws-smithy-runtime aws-smithy-async aws-smithy-runtime-api aws-smithy-http-client aws-sdk-dynamodb aws-sdk-sqs sqlx tonic turul-jwt-validator wiremock tokio-util tokio-stream'

printf 'set\trepo\tpackages\ttokio_present\ttokio_features\ttokio_direct_dependents\tworkspace_crates\n' > "$here/depgraph-sets.tsv"
printf 'set\tpackage\tversion\n' > "$here/depgraph-packages.tsv"
printf 'set\tcrate\tversion\n' > "$here/audit.tsv"

while IFS='|' read -r set repo args; do
  root="$inputs/$repo"
  # shellcheck disable=SC2086
  pkgs=$(cd "$root" && cargo tree --locked $args -e normal --prefix none -f '{p}' | sort -u)
  printf '%s\n' "$pkgs" | awk -v s="$set" '{print s "\t" $1 "\t" $2}' >> "$here/depgraph-packages.tsv"
  count=$(printf '%s\n' "$pkgs" | wc -l | tr -d ' ')
  ws=$(printf '%s\n' "$pkgs" | grep -c '(/' || true)
  if printf '%s\n' "$pkgs" | grep -q '^tokio '; then
    present=yes
    feats=$(cd "$root" && cargo tree --locked $args -e normal,features -i tokio --prefix none -f '{p} {f}' 2>/dev/null | awk '/^tokio feature/ {gsub(/"/,"",$3); print $3}' | sort -u | paste -sd, -)
    dependents=$(cd "$root" && cargo tree --locked $args -e normal -i tokio --depth 1 --prefix none -f '{p}' 2>/dev/null | awk 'NR>1 {print $1}' | sort -u | paste -sd, -)
  else
    present=no; feats=""; dependents=""
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$set" "$repo" "$count" "$present" "${feats:-none}" "${dependents:-none}" "$ws" >> "$here/depgraph-sets.tsv"
  for c in $AUDIT_CRATES; do
    v=$(printf '%s\n' "$pkgs" | awk -v c="$c" '$1==c {print $2; exit}')
    printf '%s\t%s\t%s\n' "$set" "$c" "${v:-absent}" >> "$here/audit.tsv"
  done
  echo "done $set ($count packages)" >&2
done <<< "$SETS"
column -t -s $'\t' "$here/depgraph-sets.tsv" >&2
