#!/usr/bin/env bash
# count.sh BINARY OUT PATH BODY REQUESTS RATE: one server, one load, its counts and timer sites.
set -euo pipefail
bin=$1; out=$2; path=$3; body=$4; n=$5; rate=$6
rm -f "$out.in"; mkfifo "$out.in"
"$bin" serve 4 < "$out.in" > "$out.server" 2> "$out.sites" &
pid=$!
exec 9> "$out.in"
for _ in $(seq 100); do grep -q '^listening' "$out.server" && break; sleep 0.1; done
addr=$(awk '/^listening/{print $2}' "$out.server")
curl -s -m 5 -X POST "http://$addr$path" -H 'content-type: application/json' -d "$body" | head -c 300 > "$out.reply"
oha -n "$n" -c 80 -q "$rate" --no-tui -m POST -T application/json -d "$body" "http://$addr$path" > "$out.oha"
echo stop >&9
wait $pid
exec 9>&-
rm -f "$out.in"
