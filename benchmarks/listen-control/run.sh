#!/bin/sh
# Connection-burst studies. Every row is one burst of simultaneous clients, each making one request (the `once`
# workload of turul-rt-concurrency, and the control's own one-request clients), so the numbers compare across clients.
# Sustained traffic is measured by benchmarks/concurrency.
#
#   run.sh pairs       every server (control, tokio, native) against every client, each in its own process (the control server is one event-loop thread)
#   run.sh backlog     the control server with a requested backlog of 16, 32, 64 and 128 against bursts of growing size
#   run.sh drain       the control server at backlog 128 with a pause after each accept batch, against a fixed burst
#   run.sh busy        a server already carrying 500 open event streams (100 events, 50 ms apart, from a tokio client
#                      process) takes a burst of one-request clients from another process; `0` clients is the same
#                      without the burst. Event lateness is the stream clients' lateness against the 50 ms schedule. Mixed
#                      traffic with cancelled requests is not used as the background: each cancelled request closes its
#                      connection, and at the rate 500 clients reach that exhausts the host's ephemeral ports
#   run.sh sharedbusy  a server that is also an outbound client: it also reads 500 open event streams from a third
#                      process on its own runtime, while a burst of inbound one-request clients arrives
#   run.sh colocation  server and clients in one process: shared runtime, split runtimes, plain-thread clients, and the
#                      control, against the same bursts in separate processes
#
# Environment: LEVELS, REPS, WORKERS (4), CONC (directory with the `tokio`, `native`, `tokio-trace`, `native-trace`
# and `listen-control` binaries; the trace ones are built with the accept-loop timing patch, see README.md), LOGS
# (where each run's raw output is kept). Writes <study>.tsv and <study>.env here.
#
# The TCP counters of `netstat -s` read zero for an unprivileged user on this host, so nothing here uses them. A run
# that starts while TIME_WAIT sockets from earlier runs could take the ephemeral ports it needs is not made: its row
# says `contaminated`.
set -eu
cd "$(dirname "$0")"
STUDY=${1:-pairs}
REPS=${REPS:-4}
WORKERS=${WORKERS:-4}
CONC=${CONC:-/Volumes/u01msm2tb/builds/conc}
LOGS=${LOGS:-/Volumes/u01msm2tb/builds/evidence/listen-control/$(date -u +%Y%m%dT%H%M%SZ)-$STUDY}
OUT=$STUDY.tsv
mkdir -p "$LOGS"
SCRATCH=$(mktemp -d)
trap 'rm -rf "$SCRATCH"' EXIT
{
  echo "revision=$(git rev-parse HEAD)"
  echo "dirty=$(git status --porcelain | wc -l | tr -d ' ')"
  echo "somaxconn=$(sysctl -n kern.ipc.somaxconn) soqlimitcompat=$(sysctl -n kern.ipc.soqlimitcompat) syncookie=$(sysctl -n net.inet.tcp.syncookie)"
  echo "ephemeral_range=$(sysctl -n net.inet.ip.portrange.first)-$(sysctl -n net.inet.ip.portrange.last) msl=$(sysctl -n net.inet.tcp.msl)"
  echo "workers=$WORKERS cores=$(sysctl -n hw.ncpu) model=$(sysctl -n machdep.cpu.brand_string)"
  echo "logs=$LOGS"
  echo "date=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
} > "$STUDY.env"
printf 'study\tserver\tclient\tclients\trep\tbacklog\tpause_us\tfailed\tslowest_first_us\tclasses\tserver_stats\n' > "$OUT"

# Waits until the sockets in TIME_WAIT leave room for N more clients' ports (the range holds 16,384), for up to 120 s.
wait_quiet() {
  limit=$((14000 - 2 * $1))
  for _ in $(seq 120); do
    [ "$(netstat -an -p tcp | grep -c TIME_WAIT)" -le "$limit" ] && return 0
    sleep 1
  done
  return 1
}

# start_server KIND BACKLOG PAUSE_US  -> ADDR, SPID; its input is a FIFO, and a line on it ends the server with its statistics
start_server() {
  kind=$1 backlog=$2 pause=$3
  rm -f "$SCRATCH/ctl"; mkfifo "$SCRATCH/ctl"
  if [ "$kind" = control ]; then
    "$CONC/listen-control" serve "$backlog" 0 "$pause" 120 < "$SCRATCH/ctl" > "$SCRATCH/serve.out" 2> "$SCRATCH/serve.err" &
  else
    "$CONC/$kind-trace" serve 120 "$WORKERS" deadlines < "$SCRATCH/ctl" > "$SCRATCH/serve.out" 2> "$SCRATCH/serve.err" &
  fi
  SPID=$!
  exec 3> "$SCRATCH/ctl"
  for _ in $(seq 100); do grep -q '^listening' "$SCRATCH/serve.out" 2>/dev/null && break; sleep 0.1; done
  ADDR=$(sed -n 's/^listening //p' "$SCRATCH/serve.out")
  [ -n "$ADDR" ] || { echo "the $kind server did not start" >&2; echo stop >&3; exec 3>&-; return 1; }
}

stop_server() {
  echo stop >&3; exec 3>&-
  wait "$SPID" 2>/dev/null || true
  STATS=$(grep -E '^(server|accept_trace|served)' "$SCRATCH/serve.out" | tr '\t\n' ';;' | sed 's/;;*$//')
}

# run_client KIND ADDR N -> FAILED, SLOWEST, CLASSES
run_client() {
  kind=$1 addr=$2 n=$3
  if [ "$kind" = control ]; then
    line=$("$CONC/listen-control" clients "$addr" "$n" "$WORKERS" 2> "$SCRATCH/client.err" | tee "$SCRATCH/client.out" | head -1)
    FAILED=$(echo "$line" | tr '\t' '\n' | sed -n 's/^failed=//p')
    SLOWEST=$(echo "$line" | tr '\t' '\n' | sed -n 's/^total_max_us=//p')
    CLASSES=$(echo "$line" | awk -F'\t' '{ print ($NF ~ /=/) ? $NF : "-" }')
  else
    line=$("$CONC/$kind" load "$addr" once 8 "$n" 0 "$WORKERS" 2> "$SCRATCH/client.err" | tee "$SCRATCH/client.out" | head -1)
    FAILED=$(echo "$line" | awk -F'\t' '{ print $16 + $17 }')
    SLOWEST=$(echo "$line" | awk -F'\t' '{ print $11 }')
    CLASSES=$(echo "$line" | awk -F'\t' '{ print $18 }')
  fi
}

# row STUDY SERVER CLIENT N REP BACKLOG PAUSE: one burst between a server process and a client process
burst() {
  study=$1 server=$2 client=$3 n=$4 rep=$5 backlog=$6 pause=$7
  tag="$study-$server-$client-$n-$backlog-$pause-$rep"
  if ! wait_quiet "$n"; then
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\tcontaminated\t-\t-\t-\n' "$study" "$server" "$client" "$n" "$rep" "$backlog" "$pause" >> "$OUT"
    return 0
  fi
  start_server "$server" "$backlog" "$pause" || return 0
  run_client "$client" "$ADDR" "$n"
  stop_server
  cp "$SCRATCH/serve.out" "$LOGS/$tag.server.out"; cp "$SCRATCH/serve.err" "$LOGS/$tag.server.err"
  cp "$SCRATCH/client.out" "$LOGS/$tag.client.out"; cp "$SCRATCH/client.err" "$LOGS/$tag.client.err"
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$study" "$server" "$client" "$n" "$rep" "$backlog" "$pause" "$FAILED" "$SLOWEST" "$CLASSES" "$STATS" >> "$OUT"
}

# Rows of the loaded studies carry, after the burst's own columns, what the sustained load saw: its rate, its failures, its
# event lateness (median and 99th percentile, microseconds) and its cancelled requests.
sustained_columns() { # file
  awk -F'\t' 'NR == 1 { printf "sustained_rps=%s;sustained_failed=%s;lateness_p50_us=%s;lateness_p99_us=%s;cancelled=%s", $5, $16 + $17, $13, $14, $15 }' "$1"
}

# busy_burst SERVER N REP: a burst of N one-request clients at a server that is already serving sustained traffic
busy_burst() {
  server=$1 n=$2 rep=$3
  tag="busy-$server-$n-$rep"
  if ! wait_quiet $((n + 600)); then
    printf 'busy\t%s\ttokio\t%s\t%s\t128\t0\tcontaminated\t-\t-\t-\n' "$server" "$n" "$rep" >> "$OUT"
    return 0
  fi
  start_server "$server" 128 0 || return 0
  "$CONC/tokio" load "$ADDR" events 16 500 0 "$WORKERS" > "$SCRATCH/sustained.out" 2> "$SCRATCH/sustained.err" &
  sustained=$!
  sleep 6
  if [ "$n" -gt 0 ]; then run_client tokio "$ADDR" "$n"; else FAILED=0; SLOWEST=-; CLASSES=-; fi
  wait "$sustained" 2>/dev/null || true
  stop_server
  cp "$SCRATCH/serve.out" "$LOGS/$tag.server.out"; cp "$SCRATCH/sustained.out" "$LOGS/$tag.sustained.out"
  [ "$n" -gt 0 ] && cp "$SCRATCH/client.out" "$LOGS/$tag.client.out"
  printf 'busy\t%s\ttokio\t%s\t%s\t128\t0\t%s\t%s\t%s\t%s;%s\n' "$server" "$n" "$rep" "$FAILED" "$SLOWEST" "$CLASSES" "$(sustained_columns "$SCRATCH/sustained.out")" "$STATS" >> "$OUT"
}

# shared_burst SERVER N REP: the server under test also makes 500 outbound requests at a time, from its own runtime, to a
# tokio server in a third process, while N inbound one-request clients arrive from a fourth
shared_burst() {
  server=$1 n=$2 rep=$3
  tag="sharedbusy-$server-$n-$rep"
  if ! wait_quiet $((n + 1200)); then
    printf 'sharedbusy\t%s\ttokio\t%s\t%s\t128\t0\tcontaminated\t-\t-\t-\n' "$server" "$n" "$rep" >> "$OUT"
    return 0
  fi
  # the outbound target
  rm -f "$SCRATCH/target.ctl"; mkfifo "$SCRATCH/target.ctl"
  "$CONC/tokio" serve 120 "$WORKERS" deadlines < "$SCRATCH/target.ctl" > "$SCRATCH/target.out" 2> /dev/null &
  target_pid=$!
  exec 4> "$SCRATCH/target.ctl"
  for _ in $(seq 100); do grep -q '^listening' "$SCRATCH/target.out" 2>/dev/null && break; sleep 0.1; done
  target=$(sed -n 's/^listening //p' "$SCRATCH/target.out")
  # the server under test, with outbound load
  rm -f "$SCRATCH/ctl"; mkfifo "$SCRATCH/ctl"
  "$CONC/$server-trace" serve-with-load 16 "$WORKERS" "$target" events 500 < "$SCRATCH/ctl" > "$SCRATCH/serve.out" 2> "$SCRATCH/serve.err" &
  SPID=$!
  exec 3> "$SCRATCH/ctl"
  for _ in $(seq 100); do grep -q '^listening' "$SCRATCH/serve.out" 2>/dev/null && break; sleep 0.1; done
  ADDR=$(sed -n 's/^listening //p' "$SCRATCH/serve.out")
  sleep 6
  if [ "$n" -gt 0 ]; then run_client tokio "$ADDR" "$n"; else FAILED=0; SLOWEST=-; CLASSES=-; fi
  sleep 11
  stop_server
  echo stop >&4; exec 4>&-; wait "$target_pid" 2>/dev/null || true
  outbound=$(grep -E '^(tokio|native)\s' "$SCRATCH/serve.out" | head -1 | awk -F'\t' '{ printf "outbound_rps=%s;outbound_failed=%s", $5, $16 + $17 }')
  cp "$SCRATCH/serve.out" "$LOGS/$tag.server.out"; [ "$n" -gt 0 ] && cp "$SCRATCH/client.out" "$LOGS/$tag.client.out"
  printf 'sharedbusy\t%s\ttokio\t%s\t%s\t128\t0\t%s\t%s\t%s\t%s;%s\n' "$server" "$n" "$rep" "$FAILED" "$SLOWEST" "$CLASSES" "$outbound" "$STATS" >> "$OUT"
}

# together STUDY MODE BACKEND N REP: server and clients in one process
together() {
  study=$1 mode=$2 backend=$3 n=$4 rep=$5
  tag="$study-$mode-$backend-$n-$rep"
  if ! wait_quiet "$n"; then
    printf '%s\t%s\t%s\t%s\t%s\t-\t-\tcontaminated\t-\t-\t-\n' "$study" "$mode" "$backend" "$n" "$rep" >> "$OUT"
    return 0
  fi
  case "$mode" in
    shared)  "$CONC/$backend-trace" inproc 8 once "$n" 0 "$WORKERS" > "$SCRATCH/o.out" 2> "$SCRATCH/o.err" || true ;;
    split)   "$CONC/$backend-trace" inproc 8 once "$n" 0 "$WORKERS" split > "$SCRATCH/o.out" 2> "$SCRATCH/o.err" || true ;;
    threads) "$CONC/$backend" inproc-threads "$n" "$WORKERS" > "$SCRATCH/o.out" 2> "$SCRATCH/o.err" || true ;;
    mio)     "$CONC/listen-control" both "$n" "$WORKERS" 128 0 0 > "$SCRATCH/o.out" 2> "$SCRATCH/o.err" || true ;;
  esac
  cp "$SCRATCH/o.out" "$LOGS/$tag.out"; cp "$SCRATCH/o.err" "$LOGS/$tag.err"
  line=$(head -1 "$SCRATCH/o.out")
  case "$mode" in
    shared|split) failed=$(echo "$line" | awk -F'\t' '{ print $16 + $17 }'); slow=$(echo "$line" | awk -F'\t' '{ print $11 }'); classes=$(echo "$line" | awk -F'\t' '{ print $18 }'); stats=$(grep '^accept_trace' "$SCRATCH/o.out" | tr '\t' ';') ;;
    threads) failed=$(echo "$line" | tr '\t' '\n' | sed -n 's/^failed=//p'); slow=-; classes=$(echo "$line" | awk -F'\t' '{ print $NF }'); stats=- ;;
    mio) failed=$(echo "$line" | tr '\t' '\n' | sed -n 's/^failed=//p'); slow=$(echo "$line" | tr '\t' '\n' | sed -n 's/^total_max_us=//p'); classes=$(echo "$line" | awk -F'\t' '{ print ($NF ~ /=/) ? $NF : "-" }'); stats=$(sed -n 2p "$SCRATCH/o.out" | tr '\t' ';') ;;
  esac
  printf '%s\t%s\t%s\t%s\t%s\t-\t-\t%s\t%s\t%s\t%s\n' "$study" "$mode" "$backend" "$n" "$rep" "${failed:-?}" "$slow" "${classes:--}" "$stats" >> "$OUT"
}

case "$STUDY" in
  pairs)
    for rep in $(seq "$REPS"); do for n in ${LEVELS:-3000 4500}; do
      for server in control tokio native; do for client in control tokio native; do burst pairs "$server" "$client" "$n" "$rep" 128 0; done; done
    done; done ;;
  backlog)
    for rep in $(seq "$REPS"); do for backlog in 16 32 64 128; do for n in ${LEVELS:-64 128 256 512 1024 2048 4096}; do
      burst backlog control control "$n" "$rep" "$backlog" 0
    done; done; done ;;
  drain)
    for rep in $(seq "$REPS"); do for pause in 0 50 200 1000; do for n in ${LEVELS:-1000 2000 4000}; do
      burst drain control control "$n" "$rep" 128 "$pause"
    done; done; done ;;
  busy)
    for rep in $(seq "$REPS"); do for n in ${LEVELS:-0 500 1000 2000}; do
      for server in tokio native; do busy_burst "$server" "$n" "$rep"; done
    done; done ;;
  sharedbusy)
    for rep in $(seq "$REPS"); do for n in ${LEVELS:-0 1000 2000 3000}; do
      for server in tokio native; do shared_burst "$server" "$n" "$rep"; done
    done; done ;;
  colocation)
    for rep in $(seq "$REPS"); do for n in ${LEVELS:-500 1000 2000}; do
      for backend in tokio native; do for mode in shared split threads; do together colocation "$mode" "$backend" "$n" "$rep"; done; done
      together colocation mio control "$n" "$rep"
      burst colocation control control "$n" "$rep" 128 0
    done; done ;;
  *) echo "the study is pairs, backlog, drain, busy, sharedbusy or colocation" >&2; exit 1 ;;
esac
column -t -s"$(printf '\t')" "$OUT" | cut -c1-220
