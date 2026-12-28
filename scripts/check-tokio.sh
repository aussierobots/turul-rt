#!/usr/bin/env bash
# Enforces the tokio rules:
#   - turul-rt-core and turul-rt-native have no tokio path in the normal graph, on any target and with any
#     feature.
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

# `js-sys` declares tokio for an Emscripten build with an unstable `cfg`, which nothing here makes; what it declares
# is left out. `cargo tree` refuses to prune a package that a tree does not have, so a tree is read again only if it
# has it.
tree_of() {
  local out
  out=$(cargo tree "$@") || { local code=$?; printf '%s\n' "$out"; return "$code"; }
  if grep -Eq '^[0-9]*js-sys ' <<< "$out"; then cargo tree "$@" --prune js-sys; else printf '%s\n' "$out"; fi
}

check_root() { # $1 = workspace root; returns 0 when every guarantee holds
  local fail=0 p tree bad
  cd "$1" || return 1

  # What is left out is left out on one condition only: the packages that declare tokio for the browser bindings may
  # declare it for nothing else.
  if ! cargo metadata --format-version 1 2>/dev/null | python3 -c '
import json, sys
allowed = "cfg(all(target_os = \"emscripten\", wasm_bindgen_unstable_tokio))"
wider = [(p["name"], d["target"]) for p in json.load(sys.stdin)["packages"] if p["name"] in ("js-sys", "wasm-bindgen-futures")
         for d in p["dependencies"] if d["name"] == "tokio" and d["kind"] != "dev" and d["target"] != allowed]
for name, target in wider:
    print(f"{name} declares tokio under {target}")
sys.exit(1 if wider else 0)'; then
    echo "FAIL: the browser bindings declare tokio beyond the Emscripten condition, or their manifests could not be read"; fail=1
  fi

  for p in turul-rt-core turul-rt-native; do
    if ! tree=$(tree_of -p "$p" --all-features --target all -e normal --prefix none 2>&1); then
      echo "FAIL: cargo tree failed for $p"; echo "$tree"; fail=1; continue
    fi
    # Here-strings, not pipes: `grep -q` stops early, and the broken pipe would read as no match.
    if grep -q '^tokio ' <<< "$tree"; then
      echo "FAIL: tokio is reachable from $p"; fail=1
    fi
  done

  local workspace features
  if ! workspace=$(tree_of --workspace --all-features --target all -e normal --prefix none 2>&1); then
    echo "FAIL: cargo tree failed for the workspace"; echo "$workspace"; return 1
  fi
  if grep -q '^tokio ' <<< "$workspace"; then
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
    if ! features=$(tree_of --workspace --all-features --target all -e normal,features -i tokio --prefix depth); then
      echo "FAIL: cargo tree could not list the tokio features"; return 1
    fi
    bad=$(awk -v default_ok="$default_ok" '
      { match($0, /^[0-9]+/); depth = substr($0, 1, RLENGTH) + 0; node = substr($0, RLENGTH + 1); at[depth] = node }
      depth > 0 && at[depth - 1] ~ /^tokio feature "/ && at[depth - 1] !~ /^tokio feature "sync"/ \
          && !(default_ok == 1 && at[depth - 1] ~ /^tokio feature "default"/) {
        split(node, parts, " ")
        if (parts[1] != "tokio" && parts[1] != "turul-rt-tokio") print parts[1] " enables " at[depth - 1]
      }' <<< "$features" | sort -u)
    if [ -n "$bad" ]; then
      echo "FAIL: tokio features other than sync enabled outside turul-rt-tokio:"; echo "$bad"; fail=1
    fi
  else
    echo "tokio absent from the normal graph: feature check not applicable"
  fi

  if [ "$fail" -eq 0 ]; then echo "PASS: tokio guarantees ($1)"; fi
  return "$fail"
}

make_fixture() { # $1 = dir; manifest lines after [dependencies] for $2 = tokio-user, $3 = turul-rt-core, $4 = turul-rt-native
  local dir="$1" user="$2" contract="${3:-}" native="${4:-}"
  mk() { # $1 = crate name, $2 = dependency line or empty
    mkdir -p "$dir/$1/src"; : > "$dir/$1/src/lib.rs"
    printf '[package]\nname = "%s"\nversion = "0.0.1"\nedition = "2024"\n\n[dependencies]\n%s\n' "$1" "$2" > "$dir/$1/Cargo.toml"
  }
  mkdir -p "$dir"
  printf '[workspace]\nresolver = "3"\nmembers = ["turul-rt-core", "turul-rt-native", "turul-rt-tokio", "tokio-user"]\n' > "$dir/Cargo.toml"
  mk turul-rt-core "$contract"
  mk turul-rt-native "$native"
  mk turul-rt-tokio 'tokio = { version = "1", default-features = false, features = ["rt"] }'
  mk tokio-user "$user"
}

self_test() {
  local tmp rc_pass rc_fail rc_forward rc_default rc_unread rc_features rc_blind rc_target rc_optional rc_bindings rc_wider real ok=0
  tmp=$(mktemp -d) || return 1
  make_fixture "$tmp/sync-only" 'tokio = { version = "1", default-features = false, features = ["sync"] }'
  make_fixture "$tmp/sync-default" 'tokio = { version = "1", features = ["sync"] }'
  make_fixture "$tmp/tokio-rt" 'tokio = { version = "1", default-features = false, features = ["rt"] }'
  make_fixture "$tmp/tokio-forwarded" 'tokio = { version = "1", default-features = false, optional = true }

[features]
default = ["server"]
server = ["dep:tokio", "tokio/net"]'

  # tokio reached only on another target, or only with a feature that is off by default, is still reached.
  make_fixture "$tmp/other-target" "" "
[target.'cfg(target_arch = \"wasm32\")'.dependencies]
tokio = { version = \"1\", default-features = false }"
  make_fixture "$tmp/optional" "" "" 'tokio = { version = "1", default-features = false, optional = true }

[features]
extra = ["dep:tokio"]'

  make_fixture "$tmp/browser-bindings" "" 'js-sys = { path = "../js-sys" }'
  mkdir -p "$tmp/browser-bindings/js-sys/src"; : > "$tmp/browser-bindings/js-sys/src/lib.rs"
  printf '[package]\nname = "js-sys"\nversion = "0.0.1"\nedition = "2024"\n\n[target.%s.dependencies]\ntokio = { version = "1", default-features = false, features = ["rt"] }\n' \
    "'cfg(all(target_os = \"emscripten\", wasm_bindgen_unstable_tokio))'" > "$tmp/browser-bindings/js-sys/Cargo.toml"
  "$SELF" --root "$tmp/browser-bindings" > "$tmp/bindings.log" 2>&1; rc_bindings=$?
  cp -R "$tmp/browser-bindings" "$tmp/wider-bindings"
  sed 's/^\[target\..*\.dependencies\]$/[dependencies]/' "$tmp/browser-bindings/js-sys/Cargo.toml" > "$tmp/wider-bindings/js-sys/Cargo.toml"
  "$SELF" --root "$tmp/wider-bindings" > "$tmp/wider.log" 2>&1; rc_wider=$?

  "$SELF" --root "$tmp/other-target" > "$tmp/target.log" 2>&1; rc_target=$?
  "$SELF" --root "$tmp/optional" > "$tmp/optional.log" 2>&1; rc_optional=$?
  "$SELF" --root "$tmp/sync-only" > "$tmp/pass.log" 2>&1; rc_pass=$?
  "$SELF" --root "$tmp/tokio-rt" > "$tmp/fail.log" 2>&1; rc_fail=$?
  "$SELF" --root "$tmp/tokio-forwarded" > "$tmp/forward.log" 2>&1; rc_forward=$?
  "$SELF" --root "$tmp/sync-default" > "$tmp/default.log" 2>&1; rc_default=$?

  # A check that cannot read the dependency tree has proved nothing: both tree checks must fail when cargo does.
  real=$(command -v cargo)
  mkdir -p "$tmp/no-workspace-tree" "$tmp/no-feature-tree" "$tmp/no-cargo"
  printf '#!/bin/sh\ncase "$*" in *"-i tokio"*) exit 101 ;; esac\nexec "%s" "$@"\n' "$real" > "$tmp/no-feature-tree/cargo"
  printf '#!/bin/sh\ncase "$*" in *"tree --workspace"*) exit 101 ;; esac\nexec "%s" "$@"\n' "$real" > "$tmp/no-workspace-tree/cargo"
  printf '#!/bin/sh\nexit 101\n' > "$tmp/no-cargo/cargo"
  chmod +x "$tmp/no-workspace-tree/cargo" "$tmp/no-feature-tree/cargo" "$tmp/no-cargo/cargo"
  PATH="$tmp/no-workspace-tree:$PATH" "$SELF" --root "$tmp/sync-only" > "$tmp/unread.log" 2>&1; rc_unread=$?
  PATH="$tmp/no-feature-tree:$PATH" "$SELF" --root "$tmp/sync-only" > "$tmp/features.log" 2>&1; rc_features=$?
  PATH="$tmp/no-cargo:$PATH" "$(dirname "$SELF")/check-independence.sh" > "$tmp/blind.log" 2>&1; rc_blind=$?

  if [ "$rc_bindings" -eq 0 ]; then echo "  ok   tokio declared by js-sys passes"; else echo "  BAD  tokio declared by js-sys should pass"; cat "$tmp/bindings.log"; ok=1; fi
  if [ "$rc_wider" -ne 0 ]; then echo "  ok   tokio declared wider by js-sys fails"; else echo "  BAD  tokio declared wider by js-sys should fail"; cat "$tmp/wider.log"; ok=1; fi
  if [ "$rc_unread" -ne 0 ]; then echo "  ok   an unreadable workspace tree fails"; else echo "  BAD  an unreadable workspace tree should fail"; cat "$tmp/unread.log"; ok=1; fi
  if [ "$rc_features" -ne 0 ]; then echo "  ok   an unreadable feature tree fails"; else echo "  BAD  an unreadable feature tree should fail"; cat "$tmp/features.log"; ok=1; fi
  if [ "$rc_target" -ne 0 ]; then echo "  ok   tokio on another target fails"; else echo "  BAD  tokio on another target should fail"; cat "$tmp/target.log"; ok=1; fi
  if [ "$rc_optional" -ne 0 ]; then echo "  ok   tokio behind a feature fails"; else echo "  BAD  tokio behind a feature should fail"; cat "$tmp/optional.log"; ok=1; fi
  if [ "$rc_blind" -ne 0 ]; then echo "  ok   check-independence fails when cargo does"; else echo "  BAD  check-independence should fail when cargo does"; cat "$tmp/blind.log"; ok=1; fi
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
