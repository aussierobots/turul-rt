#!/bin/sh
# Runs the concurrency studies with the server and the load in separate processes, so each can be either backend.
#
#   run.sh matrix   every workload at several numbers of active clients, each server backend against one fixed client
#   run.sh prune    the matrix's timer and immediate workloads on builds with and without `child_token`'s pruning (see no-pruning.patch)
#   run.sh eventworkers   open event streams (LEVELS clients, 1,000 by default) against servers of 1, 2, 4 and 8 workers on both backends
#   run.sh candidates   immediate requests and open event streams (WORKLOADS, LEVELS) against the tokio backend and every native candidate
#                       (CANDIDATES, in the spelling of TURUL_RT_NATIVE_CANDIDATE), at SERVER_WORKERS workers (4); the order rotates each run.
#                       NATIVE_EXPERIMENT names a second native server (built with a patched dependency, for example
#                       async-io-timer-notify.patch), which runs beside each candidate as `<candidate>+experiment`
#   run.sh timers   tasks that only sleep, no HTTP, with expiries together or random, on both backends
#   run.sh token    the cost of a child token against the children alive, on both backends
#
# Writes benchmarks/concurrency/<study>.tsv, one line per run. Needs a quiet machine. Environment: RUNS (3), DURATION
# (14, the seconds of each run), CLIENT (tokio; the backend of the load in `matrix`), WORKLOADS, LEVELS, DEADLINES (`nodeadlines` leaves out the
# server's request and header-read timeouts).
#
# Each line carries the server and client backends, the load's own columns (see `load` in src/main.rs), the server's
# CPU seconds over the load, its context switches and, for the server's whole life, its user and system seconds and the
# instructions retired and cycles elapsed that `time -l` reports. The ramp, the load's worker count (the server has 4) and whether the
# server's deadlines were on are columns of their own. The listen backlog both backends request is 128 (std's and mio's
# constant); a listener holds min(backlog, kern.ipc.somaxconn) connections, and somaxconn is written to <study>.env.
# The TCP counters of `netstat -s` read zero for an unprivileged user on this host, so no counter of it is used.
set -eu
cd "$(dirname "$0")/../.."
STUDY=${1:-matrix}
RUNS=${RUNS:-3}
SECONDS_RUN=${DURATION:-14}
CLIENT=${CLIENT:-tokio}
OUT=benchmarks/concurrency/$STUDY.tsv
TARGET=$(cargo metadata --no-deps --format-version 1 | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
SCRATCH=$(mktemp -d)
trap 'rm -rf "$SCRATCH"' EXIT
cargo build --release -p turul-rt-concurrency >&2
cp "$TARGET/release/turul-rt-concurrency" "$SCRATCH/tokio"
cargo build --release -p turul-rt-concurrency --no-default-features --features native >&2
cp "$TARGET/release/turul-rt-concurrency" "$SCRATCH/native"

{
  echo "revision=$(git rev-parse HEAD)"
  echo "dirty=$(git status --porcelain | wc -l | tr -d ' ')"
  echo "somaxconn=$(sysctl -n kern.ipc.somaxconn)"
  echo "requested_backlog=128 (std TcpListener::bind and mio's, read from the sources at the locked versions)"
  echo "maxfilesperproc=$(sysctl -n kern.maxfilesperproc) ulimit_n=$(ulimit -n)"
  echo "cores=$(sysctl -n hw.ncpu) model=$(sysctl -n machdep.cpu.brand_string)"
  echo "date=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
} > "benchmarks/concurrency/$STUDY.env"

cpu_seconds() { # $1 = pid
  ps -o time= -p "$1" | awk -F'[:.]' '{ if (NF == 3) print $1 * 60 + $2 + $3 / 100; else print $1 * 3600 + $2 * 60 + $3 + $4 / 100 }'
}

# Waits until the host has few sockets left in TIME_WAIT (at most 60 s), so a run does not inherit the previous run's ports.
wait_quiet() {
  for _ in $(seq 60); do
    [ "$(netstat -an -p tcp | grep -c TIME_WAIT)" -lt 500 ] && return 0
    sleep 1
  done
  echo "TIME_WAIT sockets did not drain" >&2
}

one() { # server client workload active ramp_ms [binary]
  server=$1 client=$2 workload=$3 active=$4 ramp=$5 binary=${6:-$1}
  wait_quiet
  dir=$SCRATCH/run
  rm -rf "$dir"; mkdir "$dir"; mkfifo "$dir/stop"
  # The server ends when its input has a line or ends, and a background job's input is empty, so it reads a pipe this shell holds open.
  /usr/bin/time -l -o "$dir/time.txt" "$SCRATCH/$binary" serve $((SECONDS_RUN + 20)) ${SERVER_WORKERS:-4} ${DEADLINES:-deadlines} < "$dir/stop" > "$dir/serve.out" 2> "$dir/serve.err" &
  timer_pid=$!
  exec 3> "$dir/stop"
  for _ in $(seq 100); do grep -q '^listening' "$dir/serve.out" 2>/dev/null && break; sleep 0.1; done
  addr=$(sed -n 's/^listening //p' "$dir/serve.out")
  # `time` is the parent of the server; the server's own pid is the one whose CPU and exit are measured.
  spid=$(pgrep -P "$timer_pid" | head -1)
  [ -n "$addr" ] && [ -n "$spid" ] || { echo "the $server server did not start" >&2; kill "$timer_pid" 2>/dev/null || true; exec 3>&-; return 1; }
  cpu_before=$(cpu_seconds "$spid")
  row=$("$SCRATCH/$client" load "$addr" "$workload" "$SECONDS_RUN" "$active" "$ramp" 8 2> "$dir/load.err" || echo "load failed")
  cpu_after=$(cpu_seconds "$spid")
  kill "$spid" 2>/dev/null || true; wait "$timer_pid" 2>/dev/null || true
  exec 3>&-
  switches=$(awk '/voluntary context switches/ && !/involuntary/ { v = $1 } /involuntary context switches/ { i = $1 } END { print v "/" i }' "$dir/time.txt")
  rss=$(awk '/maximum resident set size/ { print int($1 / 1024) }' "$dir/time.txt")
  # The whole life of the server: user and system seconds, and the instructions and cycles `time -l` reads from the processor's counters.
  counters=$(awk '/ real .* user .* sys/ { user = $3; sys = $5 } /instructions retired/ { instructions = $1 } /cycles elapsed/ { cycles = $1 } END { print "user_s=" user "\tsys_s=" sys "\tinstructions=" instructions "\tcycles=" cycles }' "$dir/time.txt")
  cpu=$(awk -v a="$cpu_before" -v b="$cpu_after" -v s="$SECONDS_RUN" 'BEGIN { printf "%.2f", (b - a) / s }')
  printf '%s\t%s\tramp_ms=%s\tworkers=%s\tdeadlines=%s\t%s\tcpu_cores=%s\tserver_rss_kib=%s\tswitches=%s\t%s\n' "$server" "$client" "$ramp" 8 "${DEADLINES:-deadlines}" "$row" "$cpu" "$rss" "$switches" "$counters" >> "$OUT"
  head -3 "$dir/load.err" >&2 || true
}

: > "$OUT"
case "$STUDY" in
  matrix)
    for run in $(seq "$RUNS"); do
      for workload in ${WORKLOADS:-immediate timer json cpu fanout mixed}; do
        for level in ${LEVELS:-100 500 1000}; do
          for server in tokio native; do one "$server" "$CLIENT" "$workload" "$level" 3000; done
        done
      done
    done ;;
  prune)
    [ -x "${NOPRUNE_DIR:-/nonexistent}/tokio" ] || { echo "NOPRUNE_DIR must hold the tokio and native builds without pruning" >&2; exit 1; }
    cp "$NOPRUNE_DIR/tokio" "$SCRATCH/tokio-noprune"; cp "$NOPRUNE_DIR/native" "$SCRATCH/native-noprune"
    for run in $(seq "$RUNS"); do
      for workload in ${WORKLOADS:-timer immediate}; do
        for level in ${LEVELS:-500 1000}; do
          for server in tokio native; do
            one "$server" "$CLIENT" "$workload" "$level" 3000
            one "$server-noprune" "$CLIENT" "$workload" "$level" 3000 "$server-noprune"
          done
        done
      done
    done ;;
  eventworkers)
    : > "$OUT"
    for run in $(seq "$RUNS"); do
      for workers in 1 2 4 8; do
        for server in tokio native; do
          SERVER_WORKERS=$workers one "$server-w$workers" "$CLIENT" events "${LEVELS:-1000}" 3000 "$server"
        done
      done
    done ;;
  candidates)
    set -- tokio ${CANDIDATES:-reference borrowed worker-local borrowed-slots worker-local-slots}
    [ -z "${NATIVE_EXPERIMENT:-}" ] || cp "$NATIVE_EXPERIMENT" "$SCRATCH/native-experiment"
    for run in $(seq "$RUNS"); do
      for workload in ${WORKLOADS:-immediate events}; do
        for level in ${LEVELS:-500 1000}; do
          for server in "$@"; do
            if [ "$server" = tokio ]; then unset TURUL_RT_NATIVE_CANDIDATE; binary=tokio
            else export TURUL_RT_NATIVE_CANDIDATE=$server; binary=native; fi
            one "$server" "$CLIENT" "$workload" "$level" 3000 "$binary"
            # The same candidate on the experimental native server, labelled `<candidate>+experiment`.
            if [ "$server" != tokio ] && [ -n "${NATIVE_EXPERIMENT:-}" ]; then
              one "$server+experiment" "$CLIENT" "$workload" "$level" 3000 native-experiment
            fi
          done
        done
      done
      # The next run starts with the next server, so none is always first.
      first=$1; shift; set -- "$@" "$first"
    done ;;
  timers)
    for run in $(seq "$RUNS"); do
      for tasks in ${LEVELS:-100 500 1000 2000}; do
        for expiry in together random; do
          for backend in tokio native; do "$SCRATCH/$backend" timers "$SECONDS_RUN" "$tasks" "$expiry" >> "$OUT"; done
        done
      done
    done ;;
  token)
    : > "$OUT"
    for run in $(seq "$RUNS"); do
      for backend in tokio native; do
        for live in 0 100 500 1000; do "$SCRATCH/$backend" token 5 "$live" >> "$OUT"; done
      done
    done ;;
  *) echo "the study is matrix, prune, eventworkers, candidates, timers or token" >&2; exit 1 ;;
esac
