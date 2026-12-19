#!/usr/bin/env bash
# ADR-001 M0b framework workloads: turul-a2a echo-agent and turul-mcp-framework minimal-server,
# built in release from the plain clones under .inputs/ (pin.sh first), driven by oha on this host.
# Each flavour changes only the server's #[tokio::main] attribute in the clone (multi_thread with 6
# workers, or current_thread) and is reverted afterwards with git in that clone. Each run restarts the server.
# Workloads (from the servers' own examples and routes):
#   A2A:  agent card GET, message/send POST (/message:send), task GET (/tasks/{id}, id from a send)
#   MCP 2026-07-28: tools/list POST, tools/call POST (echo)
# Not measured: A2A task cancel (needs a cancellable task; not in the echo agent).
# Env: RUNS (default 3), DUR (default 15s), CONC (default 50). Writes framework-samples.tsv.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
inputs="$here/.inputs"
RUNS="${RUNS:-3}"; DUR="${DUR:-15s}"; CONC="${CONC:-50}"
A2A="$inputs/turul-a2a"; MCP="$inputs/turul-mcp-framework"
A2A_BIN="$inputs/target/turul-a2a/release/echo-agent"
MCP_BIN="$inputs/target/turul-mcp-framework/release/minimal-server"
A2A_FILE="examples/echo-agent/src/main.rs"; MCP_FILE="examples/minimal-server/src/main.rs"
MCP_META='{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"m0-load","version":"0.0.0"},"io.modelcontextprotocol/clientCapabilities":{}}'
out="$here/framework-samples.tsv"
printf 'run\tflavour\tserver\tendpoint\trps\tp50_ms\tp99_ms\tsuccess_rate\tstatus_codes\n' > "$out"

set_flavour() { # $1 repo dir, $2 file, $3 flavour
  git -C "$1" checkout -q -- "$2"
  if [ "$3" = ct ]; then
    sed -i '' 's/^#\[tokio::main\]$/#[tokio::main(flavor = "current_thread")]/' "$1/$2"
    grep -q 'current_thread' "$1/$2" || { echo "could not patch $2" >&2; exit 1; }
  else
    # Same six workers as the microbenchmarks (performance-core count on this host).
    sed -i '' 's/^#\[tokio::main\]$/#[tokio::main(flavor = "multi_thread", worker_threads = 6)]/' "$1/$2"
    grep -q 'worker_threads = 6' "$1/$2" || { echo "could not patch $2" >&2; exit 1; }
  fi
}

build() { # $1 repo dir, $2 package, $3 target dir
  (cd "$1" && CARGO_TARGET_DIR="$3" cargo build --release --locked -p "$2" --quiet)
}

wait_port() { # $1 url
  for _ in $(seq 1 100); do curl -s -o /dev/null -m 1 "$1" && return 0; sleep 0.2; done
  echo "server did not answer $1" >&2; return 1
}

oha_run() { # $1 run, $2 flavour, $3 server, $4 endpoint, $5 method, $6 url, $7 content-type-or-empty, $8 body-or-empty, $9.. extra headers
  local run=$1 fl=$2 srv=$3 ep=$4 method=$5 url=$6 ct=$7 body=$8; shift 8
  local args=(-z "$DUR" -c "$CONC" --no-tui --output-format json -m "$method")
  [ -n "$ct" ] && args+=(-T "$ct")
  for h in "$@"; do args+=(-H "$h"); done
  [ -n "$body" ] && args+=(-d "$body")
  local json; json=$(oha "${args[@]}" "$url")
  python3 - "$run" "$fl" "$srv" "$ep" "$json" >> "$out" <<'PY'
import json, sys
run, fl, srv, ep, raw = sys.argv[1:6]
d = json.loads(raw)
s, p = d["summary"], d["latencyPercentiles"]
codes = ",".join(f"{k}:{v}" for k, v in sorted(d.get("statusCodeDistribution", {}).items()))
print(f"{run}\t{fl}\t{srv}\t{ep}\t{s['requestsPerSec']:.1f}\t{p['p50']*1e3:.4f}\t{p['p99']*1e3:.4f}\t{s['successRate']:.4f}\t{codes}")
PY
}

A2A_HDR='a2a-version: 1.0'
A2A_BODY='{"message":{"messageId":"m0-load","role":"ROLE_USER","parts":[{"text":"hello"}]}}'
MCP_LIST="{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\",\"params\":{\"_meta\":$MCP_META}}"
MCP_CALL="{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"echo\",\"arguments\":{\"text\":\"hi\"},\"_meta\":$MCP_META}}"
MCP_HDR=('Accept: application/json, text/event-stream' 'MCP-Protocol-Version: 2026-07-28')

for flavour in mt ct; do
  set_flavour "$A2A" "$A2A_FILE" "$flavour"; build "$A2A" echo-agent "$inputs/target/turul-a2a"
  set_flavour "$MCP" "$MCP_FILE" "$flavour"; build "$MCP" minimal-server "$inputs/target/turul-mcp-framework"
  git -C "$A2A" checkout -q -- "$A2A_FILE"; git -C "$MCP" checkout -q -- "$MCP_FILE"
  for run in $(seq 1 "$RUNS"); do
    # A2A: restart the server for each run
    "$A2A_BIN" > "$here/.inputs/a2a-$flavour-$run.log" 2>&1 & pid=$!
    wait_port http://127.0.0.1:3000/.well-known/agent-card.json
    task_id=$(curl -s -m 5 -X POST http://127.0.0.1:3000/message:send -H 'Content-Type: application/json' -H "$A2A_HDR" -d "$A2A_BODY" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(d.get("task",{}).get("id") or d.get("id") or "")')
    [ -n "$task_id" ] || { echo "no task id from message/send" >&2; kill $pid; exit 1; }
    oha_run "$run" "$flavour" a2a agent-card GET http://127.0.0.1:3000/.well-known/agent-card.json "" "" "$A2A_HDR" >/dev/null
    oha_run "$run" "$flavour" a2a message-send POST http://127.0.0.1:3000/message:send application/json "$A2A_BODY" "$A2A_HDR" >/dev/null
    oha_run "$run" "$flavour" a2a task-get GET "http://127.0.0.1:3000/tasks/$task_id" "" "" "$A2A_HDR" >/dev/null
    kill "$pid"; wait "$pid" 2>/dev/null || true

    # MCP: restart the server for each run
    "$MCP_BIN" --port 8641 > "$here/.inputs/mcp-$flavour-$run.log" 2>&1 & pid=$!
    wait_port http://127.0.0.1:8641/mcp
    oha_run "$run" "$flavour" mcp tools-list POST http://127.0.0.1:8641/mcp application/json "$MCP_LIST" "${MCP_HDR[@]}" "Mcp-Method: tools/list" >/dev/null
    oha_run "$run" "$flavour" mcp tools-call POST http://127.0.0.1:8641/mcp application/json "$MCP_CALL" "${MCP_HDR[@]}" "Mcp-Method: tools/call" "Mcp-Name: echo" >/dev/null
    kill "$pid"; wait "$pid" 2>/dev/null || true
    echo "flavour $flavour run $run/$RUNS done" >&2
  done
  set_flavour "$A2A" "$A2A_FILE" mt; git -C "$A2A" checkout -q -- "$A2A_FILE"
  git -C "$MCP" checkout -q -- "$MCP_FILE"
done
cat "$out"
