# Connection bursts

What the operating system does to a burst of simultaneous connects, and how the Turul servers and clients behave in one.
Every row is a burst of clients that each make one request (the `once` workload of `benchmarks/concurrency`, and this
crate's own one-request clients), so rows compare across clients. Sustained traffic is `benchmarks/concurrency`.

`listen-control` is a standalone crate (its own workspace) with no Turul code and no async runtime: safe Rust over `mio` and
`socket2`. It is the independent control. It has a server (one thread, a requested backlog, an optional delay before the
first accept and a pause after each accept batch, statistics on exit), a client (N clients released together by T threads,
each connecting, setting `TCP_NODELAY`, writing a short HTTP request and reading the response; failures by stage and
error, with times), a `both` mode with the two in one process, and `capacity BACKLOG`, which measures how many
connections the kernel holds for a listener nobody accepts from.

```
cargo build --release --manifest-path benchmarks/listen-control/Cargo.toml
listen-control capacity 128                                   # established=128
benchmarks/listen-control/run.sh pairs|backlog|drain|colocation|busy|sharedbusy
```

Studies (each writes `<study>.tsv` and `<study>.env`; `LEVELS`, `REPS`, `WORKERS` set the sweep):

| Study | What it varies |
| --- | --- |
| `pairs` | every server (control, tokio, native) against every client, separate processes |
| `backlog` | the control server's requested backlog, 16 to 128 |
| `drain` | a pause after each accept batch of the control server |
| `colocation` | server and clients in one process: one shared runtime, two runtimes, plain-thread clients, the control |
| `busy` | a server carrying 500 open event streams takes the burst; `0` clients is the baseline |
| `sharedbusy` | the server under test also reads 500 open event streams from another server on its own runtime |

The `busy` and `sharedbusy` background is open event streams. Mixed traffic with cancelled requests is not used: each cancelled
request closes its connection, and at the rate 500 clients reach that exhausts the host's 16,384 ephemeral ports within seconds.
The result files with a level in the name (`busy-levels.tsv`, `busy-4500.tsv`) are two sweeps of one study; the report pools
the runs at 4,500 clients. `colocation-untraced.tsv` and `colocation.tsv` are two independent sets of six runs a cell.

`run.sh` needs the `tokio`, `native`, `tokio-trace`, `native-trace` and `listen-control` binaries in `$CONC`. The two trace
binaries are `turul-rt-concurrency` built with `accept-trace.patch` applied (it records when each accept was called and when
it returned in the HTTP server's accept loop, and prints a summary when the harness server ends); the patch is for
measurement only and is never committed to the crates. Each run keeps its raw server and client output under `$LOGS`, and a
run that would start while `TIME_WAIT` sockets could take the ports it needs is recorded as `contaminated` and not made.

## Facts about this host

- `kern.ipc.somaxconn` is 128 and `kern.ipc.soqlimitcompat` is 1. A listener holds `min(backlog, 128)` connections (a
  backlog of 0 or less gives 128); `capacity` measures it.
- The TCP counters of `netstat -s` read zero for an unprivileged user, including the listen-queue overflow count. No
  result here uses them.
- `async-io` has one process-wide reactor, so two native runtimes in one process share it.
- Linux has not been tested.
