# Concurrency measurements

`turul-rt-concurrency` serves and loads HTTP on either backend, with the server and the load in separate processes so each can
be either backend, and measures what a server does with many clients at once. Findings are in
[`docs/plans/performance-investigation.md`](../../docs/plans/performance-investigation.md) and
[`docs/plans/connection-burst-investigation.md`](../../docs/plans/connection-burst-investigation.md); the studies' figures there are
computed from the `.tsv` files here and in `../listen-control`.

## Modes

Each mode prints tab-separated lines (the full list with arguments is the header of `src/main.rs`).

| Mode | What it does |
| --- | --- |
| `serve SECONDS [WORKERS]` | A server on a loopback port; prints `listening ADDR`, and `served=N` when it ends (after SECONDS, or when its input has a line or ends) |
| `load ADDR WORKLOAD SECONDS ACTIVE [RAMP_MS [WORKERS]]` | ACTIVE clients against a server in another process; operations, rate, latency percentiles, event lateness, failures by class |
| `inproc` | Server and load on one runtime in one process (the arrangement the old harness measured) |
| `serve-with-load` | A server that also loads another server on its own runtime |
| `timers SECONDS TASKS together\|random` | Tasks that only sleep, no HTTP; sleeps a second and lateness |
| `token SECONDS LIVE` | Four tasks create and drop child tokens of a parent that already has LIVE children; nanoseconds a call |
| `pool` | One client pool sending to several servers in turn |

Workloads of `load`: `immediate`, `once` (one request a client), `fresh` (a new connection a request), `timer`, `json`, `cpu`,
`fanout`, `events` (an open stream), `mixed`.

## Studies

`run.sh STUDY` writes `<study>.tsv` (one line a run) and `<study>.env` (revision, whether the tree was dirty, host settings).
Environment: `RUNS`, `DURATION`, `WORKLOADS`, `LEVELS`, `CLIENT`, `DEADLINES`, `NOPRUNE_DIR`.

| Study | Question |
| --- | --- |
| `matrix` | each workload at several numbers of active clients, against each server backend |
| `prune` | the same on builds with and without the pruning in `child_token` (`no-pruning.patch`; `NOPRUNE_DIR` holds the two builds) |
| `eventworkers` | open event streams against servers of one, two, four and eight workers |
| `candidates` | immediate requests and open event streams against the tokio backend and every native candidate (`CANDIDATES`, spelt as `TURUL_RT_NATIVE_CANDIDATE` spells them), at `SERVER_WORKERS` workers; the order of the servers rotates each run. `eventworkers-executor.tsv` is the record of an earlier study of the first-party executor on this workload, taken from a server built with a patch that is in the history only, in the tree of revision 45a6451; its `native-executor` rows are the `borrowed` candidate |
| `timers` | tasks that only sleep, expiries together or spread, on both backends |
| `token` | the cost of a child token against the children alive |

`sample_events.sh BINARY_DIR OUT_DIR` takes one macOS stack sample of each server under 1,000 open event streams. The
macOS TCP counters read zero for an unprivileged user, so no counter is used. A run that would start while `TIME_WAIT`
sockets could take its ports waits for them to drain.

## Tests

`tests/checks.rs` runs the driver against both backends (`cargo test -p turul-rt-concurrency --no-default-features --features native` for the native one): every workload passes against a correct server, and a wrong status, wrong content, a stream that ends early, events out of order and a server that is not there are each detected and classified.
