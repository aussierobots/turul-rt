#!/usr/bin/env bash
# `counters.sh ROUNDS DIR`: the executor's counts for streamed MCP calls. DIR holds `turul-http` and
# `server-counters`, its rpc server built with `--features turul-rt/counters`. Each run's row and the line the server
# prints as it stops, over its whole life, go to DIR/counters.tsv.
set -euo pipefail
W=$(cd "$2" && pwd)
ulimit -n 65536
printf '#!/usr/bin/env bash\nexec %q "$@" > >(tee -a %q)\n' "$W/server-counters" "$W/printed.log" > "$W/tee-server"
# The harness refuses a server that never names a setting it is given, so the wrapper names those the binary does.
echo "# $(grep -ao 'TURUL_[A-Z_]*' "$W/server-counters" | sort -u | tr '\n' ' ')" >> "$W/tee-server"
chmod +x "$W/tee-server"
rm -f "$W/counters.tsv"
for r in $(seq "$1"); do
  for arm in native:default tokio; do
    spec=$W/tee-server
    [[ $arm == tokio ]] || spec=$spec:default
    rm -f "$W/printed.log" "$W/c.tsv"
    CONTROL_RATE=500 RUNS=1 DURATION=8 WARM=4 RATES=19000 CASES=mcp-stream-19k WORKERS=4 SERVER_CPUS=0,1,2,3 \
      LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23 python3 -I "$W/turul-http/benchmarks/rpc/ceiling.py" agent \
      "$W/c.tsv" "$W/server-counters" "${arm%:default}=$spec" > /dev/null 2>&1
    sleep 1
    printf 'round=%s\tarm=%s\t%s\n' "$r" "${arm%:default}" "$(grep 'served=' "$W/printed.log" | tail -1)" >> "$W/counters.tsv"
  done
done
