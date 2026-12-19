#!/usr/bin/env bash
# ADR-001 "Dependency policy", acceptance criteria 2 and 3; CLAUDE.md hard rules.
#   - turul-rt, turul-rt-native and turul-rt-wasm have no tokio path in the normal graph.
#   - Outside turul-rt-tokio, tokio (if present at all) is enabled with `sync` only.
# Wrapper allowlist for tokio is enforced by cargo-deny (deny.toml), not here.
set -uo pipefail
cd "$(dirname "$0")/.."

fail=0

for p in turul-rt turul-rt-native turul-rt-wasm; do
  if ! tree=$(cargo tree -p "$p" -e normal --prefix none 2>&1); then
    echo "FAIL: cargo tree failed for $p"; echo "$tree"; fail=1; continue
  fi
  if printf '%s\n' "$tree" | grep -q '^tokio '; then
    echo "FAIL: tokio is reachable from $p"; fail=1
  fi
done

if cargo tree --workspace -e normal --prefix none 2>/dev/null | grep -q '^tokio '; then
  bad=$(cargo tree --workspace --exclude turul-rt-tokio -e normal,features -i tokio --prefix none 2>/dev/null \
        | grep 'feature "' | grep -v 'feature "sync"' || true)
  if [ -n "$bad" ]; then
    echo "FAIL: tokio features other than sync outside turul-rt-tokio:"; echo "$bad"; fail=1
  fi
else
  echo "tokio absent from the normal graph: feature check not applicable"
fi

if [ "$fail" -eq 0 ]; then echo "PASS: tokio guarantees"; fi
exit "$fail"
