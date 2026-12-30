#!/usr/bin/env bash
# Checks that the crates stay independent of each other in the directions the architecture requires, from the resolved
# dependency trees (normal edges, every target and every feature). Every line it prints is evidence: the command and its result.
#   - the runtime contract names no backend, transport or protocol crate, and no tokio;
#   - the native backend names no tokio and no other backend;
#   - the executor crate names no tokio, runtime, backend, transport or protocol crate;
#   - on wasm32 the facade reaches no tokio and no native backend;
#   - no library source names a protocol (A2A, MCP);
#   - the lock file holds one version of `wstd`.
set -uo pipefail
cd "$(dirname "$0")/.."

# `js-sys` declares tokio for an Emscripten build with an unstable `cfg`, which nothing here makes; what it declares
# is left out. `cargo tree` refuses to prune a package that a tree does not have, so a tree is read again only if it
# has it.
tree_of() {
  local out
  out=$(cargo tree "$@") || { local code=$?; printf '%s\n' "$out"; return "$code"; }
  if grep -Eq '^[0-9]*js-sys ' <<< "$out"; then cargo tree "$@" --prune js-sys; else printf '%s\n' "$out"; fi
}

fail=0
# TARGET narrows a check to one platform.
absent() { # $1 = description, $2 = pattern, rest = cargo tree arguments
  local what="$1" pattern="$2" tree names; shift 2
  # A tree that cannot be read proves nothing, so it fails the check.
  if ! tree=$(tree_of "$@" --all-features --target "${TARGET:-all}" -e normal --prefix none 2>&1); then
    echo "FAIL: $what: cargo tree $* failed"; echo "$tree"; fail=1; return
  fi
  names=$(sed 's/ (\*)//; s/ (proc-macro)//; s/ v[0-9].*//' <<< "$tree" | sort -u)
  # Here-strings, not pipes: `grep -q` stops early, and the broken pipe would read as no match.
  if grep -Eq "$pattern" <<< "$names"; then
    echo "FAIL: $what: cargo tree $* has $(grep -E "$pattern" <<< "$names" | tr '\n' ' ')"; fail=1
  else
    echo "ok   $what: cargo tree $* -e normal has none of /$pattern/"
  fi
}

backends='^turul-rt-(tokio|native)$'
protocols='^turul-(a2a|mcp)'
absent "the runtime contract names no backend, transport or task crate" "$backends|^turul-(http|sse|task)$|^tokio$|^turul-rt$|$protocols" -p turul-rt-core
absent "the native backend names no tokio and no other crate of ours" "^tokio$|^turul-rt$|^turul-rt-tokio$|^turul-(http|sse|task)$|$protocols" -p turul-rt-native
absent "the fixtures do not depend on the facade or a backend" "^turul-rt$|^turul-rt-(tokio|native)$|$protocols" -p turul-rt-fixtures

# A consumer names no backend: no example selects by one, but those of one backend's own facility, tokio's paused
# clock and the native scheduling settings.
if grep -rnE 'cfg.*feature *= *"(native|tokio)"|turul_rt_(native|tokio)|\.backend\("|backend *= *"' examples --include='*.rs' | grep -vE '^examples/(paused-clock-test/tests|native-scheduling)/'; then
  echo "FAIL: an example selects or names a backend"; fail=1
else
  echo "ok   no example selects or names a backend"
fi
# The preludes are the same under every feature set.
for source in crates/turul-rt/src/lib.rs crates/turul-rt-core/src/lib.rs; do
  if ! block=$(sed -n '/^pub mod prelude {/,/^}/p' "$source") || [ -z "$block" ]; then
    echo "FAIL: no prelude found in $source"; fail=1
  elif grep -q '#\[cfg' <<<"$block"; then
    echo "FAIL: the prelude in $source depends on a feature"; fail=1
  else
    echo "ok   the prelude in $source depends on no feature"
  fi
done

absent "the tokio backend does not depend on the facade or the native backend" "^turul-rt$|^turul-rt-native$|$protocols" -p turul-rt-tokio
absent "the wasm backend names no tokio and no other backend" "^tokio$|^turul-rt$|^turul-rt-(tokio|native)$|^turul-(http|sse|task)$|$protocols" -p turul-rt-wasm
absent "the executor names no tokio, runtime contract, backend, transport or protocol crate" "^tokio$|^turul-rt$|^turul-rt-(core|tokio|native|wasm|macros|fixtures)$|^turul-(http|sse|task)$|$protocols" -p turul-rt-executor

absent "the macro crate depends on no crate of ours" "^turul-rt$|^turul-rt-(core|tokio|native|wasm|executor|fixtures)$|^turul-(http|sse|task)$|$protocols" -p turul-rt-macros

for target in wasm32-unknown-unknown wasm32-wasip2; do
  TARGET=$target absent "the facade on $target reaches no tokio and no native backend" "^tokio$|^mio$|^turul-rt-(tokio|native|executor)$" -p turul-rt
done

# Two versions of `wstd` would be two event loops.
versions=$(grep -c '^name = "wstd"$' Cargo.lock)
if [ "$versions" = 1 ]; then
  echo "ok   one version of wstd in Cargo.lock"
else
  echo "FAIL: Cargo.lock has $versions versions of wstd"; fail=1
fi

grep -rniE 'a2a|mcp' crates/turul-rt/src crates/turul-rt-core/src crates/turul-rt-native/src crates/turul-rt-tokio/src > /dev/null
case $? in
  1) echo "ok   no source of turul-rt or the backends names A2A or MCP" ;;
  0) echo "FAIL: a library source names a protocol"; fail=1 ;;
  *) echo "FAIL: the library sources could not be read"; fail=1 ;;
esac
exit "$fail"
