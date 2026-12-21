#!/usr/bin/env bash
# Checks that the crates stay independent of each other in the directions the architecture requires, from the resolved
# dependency trees (normal edges, the features named). Every line it prints is evidence: the command and its result.
#   - the runtime contract names no backend, transport or protocol crate, and no tokio;
#   - the native backend names no tokio and no other backend;
#   - the executor crate names no tokio, runtime, backend, transport or protocol crate;
#   - no library source names a protocol (A2A, MCP).
set -uo pipefail
cd "$(dirname "$0")/.."

fail=0
tree() { # $@ = cargo tree arguments; prints the sorted unique crate names
  cargo tree "$@" -e normal --prefix none 2>&1 | sed 's/ (\*)//; s/ (proc-macro)//; s/ v[0-9].*//' | sort -u
}
absent() { # $1 = description, $2 = pattern, rest = cargo tree arguments
  local what="$1" pattern="$2"; shift 2
  local names; names=$(tree "$@")
  if printf '%s\n' "$names" | grep -Eq "$pattern"; then
    echo "FAIL: $what: cargo tree $* has $(printf '%s\n' "$names" | grep -E "$pattern" | tr '\n' ' ')"; fail=1
  else
    echo "ok   $what: cargo tree $* -e normal has none of /$pattern/"
  fi
}
present() { # $1 = description, $2 = crate name, rest = cargo tree arguments
  local what="$1" name="$2"; shift 2
  if tree "$@" | grep -qx "$name"; then echo "ok   $what: cargo tree $* has $name"
  else echo "FAIL: $what: cargo tree $* lacks $name"; fail=1; fi
}

backends='^turul-rt-(tokio|native|wasm)$'
protocols='^turul-(a2a|mcp)'
absent "the runtime contract names no backend, transport or task crate" "$backends|^turul-(http|sse|task)$|^tokio$|$protocols" -p turul-rt --all-features
absent "the native backend names no tokio and no other crate of ours" "^tokio$|^turul-rt-tokio$|^turul-(http|sse|task)$|$protocols" -p turul-rt-native
absent "the executor names no tokio, runtime contract, backend, transport or protocol crate" "^tokio$|^turul-rt$|^turul-rt-(tokio|native|wasm|macros|fixtures)$|^turul-(http|sse|task)$|$protocols" -p turul-rt-executor

if grep -rniE 'a2a|mcp' crates/turul-rt/src crates/turul-rt-native/src crates/turul-rt-tokio/src > /dev/null; then
  echo "FAIL: a library source names a protocol"; fail=1
else
  echo "ok   no source of turul-rt or the backends names A2A or MCP"
fi
exit "$fail"
