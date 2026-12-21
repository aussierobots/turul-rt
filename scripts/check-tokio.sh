#!/usr/bin/env bash
# Enforces the tokio rules:
#   - turul-rt, turul-rt-native and turul-rt-wasm have no tokio path in the normal graph.
#   - Every tokio feature other than `sync` is enabled by turul-rt-tokio alone. Other crates may enable `sync`.
# The wrapper allowlist for tokio is enforced by cargo-deny (deny.toml), not here.
#
# Usage:
#   scripts/check-tokio.sh               check this workspace
#   scripts/check-tokio.sh --root DIR    check the workspace at DIR
#   scripts/check-tokio.sh --self-test   prove each path on temp workspaces: a sync-only tokio user must PASS;
#                                        a tokio `rt` user, and a crate whose own feature forwards to
#                                        `tokio/net`, must FAIL. Exits non-zero if any is wrong.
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
    # With depth markers, a node listed directly under a `tokio feature "X"` node enables X. It is either the crate
    # itself or one of the crate's own features that forwards to X; either way its first word is the crate name.
    # tokio's own `default` feature is empty, so a dependent that keeps default features enables nothing by it. The
    # exemption holds only while that is true, so it is read from the resolved metadata and not assumed.
    local default_ok=0
    if cargo metadata --format-version 1 2>/dev/null | python3 -c '
import json, sys
packages = json.load(sys.stdin)["packages"]
sys.exit(0 if all(p["features"].get("default") == [] for p in packages if p["name"] == "tokio") else 1)'; then
      default_ok=1
    fi
    bad=$(cargo tree --workspace -e normal,features -i tokio --prefix depth 2>/dev/null | awk -v default_ok="$default_ok" '
      { match($0, /^[0-9]+/); depth = substr($0, 1, RLENGTH) + 0; node = substr($0, RLENGTH + 1); at[depth] = node }
      depth > 0 && at[depth - 1] ~ /^tokio feature "/ && at[depth - 1] !~ /^tokio feature "sync"/ \
          && !(default_ok == 1 && at[depth - 1] ~ /^tokio feature "default"/) {
        split(node, parts, " ")
        if (parts[1] != "tokio" && parts[1] != "turul-rt-tokio") print parts[1] " enables " at[depth - 1]
      }' | sort -u)
    if [ -n "$bad" ]; then
      echo "FAIL: tokio features other than sync enabled outside turul-rt-tokio:"; echo "$bad"; fail=1
    fi
  else
    echo "tokio absent from the normal graph: feature check not applicable"
  fi

  if [ "$fail" -eq 0 ]; then echo "PASS: tokio guarantees ($1)"; fi
  return "$fail"
}

make_fixture() { # $1 = dir, $2 = tokio-user manifest lines after [dependencies]
  local dir="$1" user="$2"
  mk() { # $1 = crate name, $2 = dependency line or empty
    mkdir -p "$dir/$1/src"; : > "$dir/$1/src/lib.rs"
    printf '[package]\nname = "%s"\nversion = "0.0.1"\nedition = "2024"\n\n[dependencies]\n%s\n' "$1" "$2" > "$dir/$1/Cargo.toml"
  }
  mkdir -p "$dir"
  printf '[workspace]\nresolver = "3"\nmembers = ["turul-rt", "turul-rt-native", "turul-rt-wasm", "turul-rt-tokio", "tokio-user"]\n' > "$dir/Cargo.toml"
  mk turul-rt ""
  mk turul-rt-native ""
  mk turul-rt-wasm ""
  mk turul-rt-tokio 'tokio = { version = "1", default-features = false, features = ["rt"] }'
  mk tokio-user "$user"
}

self_test() {
  local tmp rc_pass rc_fail rc_forward rc_default ok=0
  tmp=$(mktemp -d) || return 1
  make_fixture "$tmp/sync-only" 'tokio = { version = "1", default-features = false, features = ["sync"] }'
  make_fixture "$tmp/sync-default" 'tokio = { version = "1", features = ["sync"] }'
  make_fixture "$tmp/tokio-rt" 'tokio = { version = "1", default-features = false, features = ["rt"] }'
  make_fixture "$tmp/tokio-forwarded" 'tokio = { version = "1", default-features = false, optional = true }

[features]
default = ["server"]
server = ["dep:tokio", "tokio/net"]'

  "$SELF" --root "$tmp/sync-only" > "$tmp/pass.log" 2>&1; rc_pass=$?
  "$SELF" --root "$tmp/tokio-rt" > "$tmp/fail.log" 2>&1; rc_fail=$?
  "$SELF" --root "$tmp/tokio-forwarded" > "$tmp/forward.log" 2>&1; rc_forward=$?
  "$SELF" --root "$tmp/sync-default" > "$tmp/default.log" 2>&1; rc_default=$?

  if [ "$rc_pass" -eq 0 ]; then echo "  ok   sync-only tokio passes"; else echo "  BAD  sync-only tokio should pass"; cat "$tmp/pass.log"; ok=1; fi
  if [ "$rc_default" -eq 0 ]; then echo "  ok   sync with tokio default features passes"; else echo "  BAD  sync with default features should pass"; cat "$tmp/default.log"; ok=1; fi
  if [ "$rc_fail" -ne 0 ]; then echo "  ok   tokio rt fails"; else echo "  BAD  tokio rt should fail"; cat "$tmp/fail.log"; ok=1; fi
  if [ "$rc_forward" -ne 0 ]; then echo "  ok   tokio feature forwarded by a crate feature fails"; else echo "  BAD  forwarded tokio feature should fail"; cat "$tmp/forward.log"; ok=1; fi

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
