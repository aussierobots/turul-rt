#!/usr/bin/env bash
# ADR-001 M0b Lambda baseline through the cargo-lambda local emulator (`cargo lambda watch`), on this
# host. No Docker: this is not AWS's RIE and not real Lambda. What it measures is the invocation path
# through cargo-lambda's emulator: HTTP request in, lambda_runtime handler, response out. It does not
# measure cold starts, init time or memory on Lambda. The first invocation after each watch start is
# recorded as first_invocation_ms, labelled as such. Default flavour only (each example's own
# #[tokio::main]). Each run restarts the emulator.
# Workloads: lambda-turul-mcp-server tools/list (POST /mcp); lambda-agent agent card (GET) and
# message/send (POST /message:send). Env: RUNS (3), DUR (15s), CONC (10).
# Writes lambda-samples.tsv.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
inputs="$here/.inputs"
RUNS="${RUNS:-3}"; DUR="${DUR:-15s}"; CONC="${CONC:-10}"
out="$here/lambda-samples.tsv"
printf 'run\tserver\tendpoint\tfirst_invocation_ms\trps\tp50_ms\tp99_ms\tsuccess_rate\tstatus_codes\n' > "$out"

MCP_META='{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"m0-load","version":"0.0.0"},"io.modelcontextprotocol/clientCapabilities":{}}'
MCP_LIST="{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\",\"params\":{\"_meta\":$MCP_META}}"
A2A_BODY='{"message":{"messageId":"m0-load","role":"ROLE_USER","parts":[{"text":"hello"}]}}'

run_case() { # $1 run, $2 server, $3 repo dir, $4 package, $5 binary name, $6 port, $7 endpoint, $8 method, $9 path, $10 body-or-empty, rest: headers
  local run=$1 srv=$2 repo=$3 pkg=$4 bin=$5 port=$6 ep=$7 method=$8 path=$9 body=${10}; shift 10
  local url="http://127.0.0.1:$port$path"
  export CARGO_TARGET_DIR="$inputs/target/$srv-lambda"
  (cd "$repo" && nohup cargo lambda watch --release -p "$pkg" --invoke-port "$port" > "$here/.inputs/$srv-lambda-$run.log" 2>&1 &)
  local ready=0
  for _ in $(seq 1 300); do
    if curl -s -o /dev/null -m 2 -X "$method" "$url"; then ready=1; break; fi; sleep 1
  done
  [ "$ready" = 1 ] || { echo "$srv emulator did not answer" >&2; pkill -f "$bin" || true; return 1; }

  local args=(-m "$method" -H "Accept: application/json, text/event-stream")
  for h in "$@"; do args+=(-H "$h"); done
  [ -n "$body" ] && args+=(-T application/json -d "$body")
  local first_ms
  first_ms=$(curl -s -o /dev/null -m 60 -X "$method" $(for h in "$@"; do printf -- '-H %q ' "$h"; done) \
    ${body:+-H 'Content-Type: application/json' --data-binary "$body"} -w '%{time_total}' "$url" | awk '{printf "%.4f", $1*1000}')

  oha -z 5s -c "$CONC" --no-tui --output-format json "${args[@]}" "$url" >/dev/null 2>&1 || true
  local json; json=$(oha -z "$DUR" -c "$CONC" --no-tui --output-format json "${args[@]}" "$url")
  python3 - "$run" "$srv" "$ep" "$first_ms" "$json" >> "$out" <<'PY'
import json, sys
run, srv, ep, first, raw = sys.argv[1:6]
d = json.loads(raw)
s, p = d["summary"], d["latencyPercentiles"]
codes = ",".join(f"{k}:{v}" for k, v in sorted(d.get("statusCodeDistribution", {}).items()))
print(f"{run}\t{srv}\t{ep}\t{first}\t{s['requestsPerSec']:.1f}\t{p['p50']*1e3:.4f}\t{p['p99']*1e3:.4f}\t{s['successRate']:.4f}\t{codes}")
PY
  pkill -f "$bin" 2>/dev/null || true
  pkill -f "invoke-port $port" 2>/dev/null || true
  sleep 2
}

for run in $(seq 1 "$RUNS"); do
  run_case "$run" mcp-lambda "$inputs/turul-mcp-framework" lambda-turul-mcp-server lambda-turul-mcp-server 9000 tools-list POST /mcp "$MCP_LIST" \
    "Mcp-Method: tools/list" "MCP-Protocol-Version: 2026-07-28"
  run_case "$run" a2a-lambda "$inputs/turul-a2a" lambda-agent lambda-agent 9001 agent-card GET /.well-known/agent-card.json "" "a2a-version: 1.0"
  run_case "$run" a2a-lambda "$inputs/turul-a2a" lambda-agent lambda-agent 9001 message-send POST /message:send "$A2A_BODY" "a2a-version: 1.0"
  echo "run $run/$RUNS done" >&2
done
cat "$out"
