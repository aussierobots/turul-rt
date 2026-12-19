#!/usr/bin/env bash
# ADR-001 "Dependency policy", acceptance criteria 2 and 3; CLAUDE.md hard rules.
#   - turul-rt, turul-rt-native and turul-rt-wasm have no tokio path in the normal graph.
#   - Outside turul-rt-tokio, tokio (if present) is enabled with `sync` only.
# The wrapper allowlist for tokio is enforced by cargo-deny (deny.toml), not here.
#
# Usage:
#   scripts/check-tokio.sh               check this workspace
#   scripts/check-tokio.sh --root DIR    check the workspace at DIR
#   scripts/check-tokio.sh --self-test   prove both paths on temp workspaces:
#                                        a sync-only tokio user must PASS, a tokio `rt`
#                                        user must FAIL. Exits non-zero if either is wrong.
set -uo pipefail

SELF="$(cd "$(dirname "$0")" && pwd)/$(basename "$0")"

check_root() { # $1 = workspace root; returns 0 when every guarantee holds
  local fail=0 p tree bad
  cd "$1" || return 1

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
          | grep '^tokio feature "' | grep -v '^tokio feature "sync"' || true)
    if [ -n "$bad" ]; then
      echo "FAIL: tokio features other than sync outside turul-rt-tokio:"; echo "$bad"; fail=1
    fi
  else
    echo "tokio absent from the normal graph: feature check not applicable"
  fi

  if [ "$fail" -eq 0 ]; then echo "PASS: tokio guarantees ($1)"; fi
  return "$fail"
}

make_fixture() { # $1 = dir, $2 = features turul-http enables on tokio
  local dir="$1" feat="$2"
  mk() { # $1 = crate name, $2 = dependency line or empty
    mkdir -p "$dir/$1/src"; : > "$dir/$1/src/lib.rs"
    printf '[package]\nname = "%s"\nversion = "0.0.1"\nedition = "2024"\n\n[dependencies]\n%s\n' "$1" "$2" > "$dir/$1/Cargo.toml"
  }
  mkdir -p "$dir"
  printf '[workspace]\nresolver = "3"\nmembers = ["turul-rt", "turul-rt-native", "turul-rt-wasm", "turul-rt-tokio", "turul-http"]\n' > "$dir/Cargo.toml"
  mk turul-rt ""
  mk turul-rt-native ""
  mk turul-rt-wasm ""
  mk turul-rt-tokio 'tokio = { version = "1", default-features = false, features = ["rt"] }'
  mk turul-http "tokio = { version = \"1\", default-features = false, features = [\"$feat\"] }"
}

self_test() {
  local tmp rc_pass rc_fail ok=0
  tmp=$(mktemp -d) || return 1
  make_fixture "$tmp/sync-only" sync
  make_fixture "$tmp/tokio-rt" rt

  "$SELF" --root "$tmp/sync-only" > "$tmp/pass.log" 2>&1; rc_pass=$?
  "$SELF" --root "$tmp/tokio-rt" > "$tmp/fail.log" 2>&1; rc_fail=$?

  if [ "$rc_pass" -eq 0 ]; then echo "  ok   sync-only tokio passes"; else echo "  BAD  sync-only tokio should pass"; cat "$tmp/pass.log"; ok=1; fi
  if [ "$rc_fail" -ne 0 ]; then echo "  ok   tokio rt fails"; else echo "  BAD  tokio rt should fail"; cat "$tmp/fail.log"; ok=1; fi

  rm -rf "$tmp"
  return "$ok"
}

case "${1:-}" in
  --self-test)
    echo "check-tokio self-test"
    self_test
    ;;
  --root)
    check_root "${2:?--root needs a directory}"
    ;;
  "")
    check_root "$(cd "$(dirname "$0")/.." && pwd)"
    ;;
  *)
    echo "usage: $0 [--root DIR | --self-test]"; exit 2
    ;;
esac
