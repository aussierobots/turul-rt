# Connection bursts: investigation report (interim)

Date: 2026-12-20. Host: fig (Apple M5 Max, 18 cores, macOS, Darwin 27.3.0). Code: `602fdd5` plus uncommitted harness work
(soak, concurrency and `listen-control` crates). Nothing here changes a production crate. Status: **the cause is partly
established and the investigation is open.** The host is macOS only; Linux is unverified throughout.

## The problem

At 1,000 clients starting at once, the native backend's old in-process benchmark reported 96 to 275 failed requests a run
and the tokio backend none. The 489 failures in the `b57af82` logs were 270 `connect failed: Connection reset by peer
(os error 54)`, 173 `protocol error: operation was canceled`, 45 `protocol error: connection error` and 1 `connect failed:
Invalid argument (os error 22)`.

## Facts about the platform

| Statement | Status | Evidence |
| --- | --- | --- |
| A listener holds `min(backlog, kern.ipc.somaxconn)` connections; a backlog of 0 or less gives somaxconn (128) | Verified | `listen-control capacity B` with no accept calls: B = 0, 1, 16, 64, 128, 129, 192, 256, 1024, 4096 held 128, 1, 16, 64, 128, 128, 128, 128, 128, 128; XNU `uipc_socket.c` (read by two reviewers) |
| `kern.ipc.soqlimitcompat` is 1, so the queue limit has no 1.5x factor | Verified from the host setting and the source | `sysctl`; XNU `sonewconn` |
| Both backends ask for a backlog of 128 | Verified | `std` and `mio` sources at the locked versions |
| `netstat -s -p tcp` is unusable here | Verified | every TCP statistic, including "packet sent", reads 0 for this user. Every earlier "listen queue overflow = 0" is void and is removed from the scripts |
| When the queue is full the kernel evicts a half-open connection, whose client then gets `ECONNRESET` on connect or its first I/O | Inferred from XNU source (`tcp_input.c`, `tcp_dropdropablreq`); no packet capture (needs root) | consistent with every failure seen: all are `ECONNRESET` or a connection error at the first operation |
| `async-io` has one process-wide reactor | Verified | `async-io-2.7.0/src/reactor.rs:93-94`; native workers run `async_io::block_on` |
| The accept loop's 50 ms retry sleep is not a cause | Verified for the runs observed | every accept error logged in three runs per backend, including a native run with 283 failures: none |

## Experiments

All bursts are one request per client unless stated. Raw output of every run is kept in
`/Volumes/u01msm2tb/builds/evidence/listen-control/<time>-<study>/` (the first three directories dated `082342Z` and `082352Z`
are from a launch aborted for a script error and are not results). Each study's table is `benchmarks/listen-control/<study>.tsv`.

**Separate processes (study `pairs`).** Every server (the safe-Rust control, tokio, native) against every client, 3
repetitions. Workers: tokio and native have 4 a side; the control server is **one** event-loop thread and the control client has 4
threads, so the worker counts are equal only for the Turul pairs. At 3,000 clients: 1 run in 27 had failures (native server,
control client, 273). At 4,500 clients: 18 runs in 27 had failures; the median over all 27 runs is 32 failed (0.71%) and over the
failing runs 39. By server (9 runs each): control 5 with failures, 236 failed in all (0.58%); tokio 7, 908 (2.24%); native 6,
261 (0.64%). By client: control 7 of 9, tokio 5, native 6. The control server with the control client failed too (92 once).
Tokio's total is the largest, but it comes from two runs (379 and 325; the other seven are 0 to 48) and nine runs a cell is too few to
rank the backends. **The failures are not specific to native, nor to Turul.** Each Turul client run also makes a few `/stats`
requests after its burst to check for leaked handlers; they are after the burst and are not in its latencies, but they are in
the accept trace's count (`accepts` is clients plus one).

**Requested backlog (study `backlog`).** The control server with a requested backlog of 16, 32, 64 and 128, bursts of 64 to
4,096 clients, 4 repetitions. No failures at any backlog up to 2,048 clients, including a backlog of 16. At 4,096: backlog 16, 2 of 4
runs failing (260, 183); 32, 4 of 4 (9, 11, 11, 12); 64, 3 of 4 (23, 559, 27); 128, 2 of 4 (38, 41). The count does not order by
backlog, and `accepted + failed = clients` exactly, with the server's largest accept batch only 6 to 20. **Queue capacity alone
does not set where failures begin; the kernel's accounting of half-open plus complete connections against arrival speed does.**

**Slowed accepting (study `drain`).** The control server at backlog 128 with a pause after each accept batch. Pauses of 0, 50 and
200 microseconds: no effect (0 to 2 runs in 4 with about 50 failures, only at 4,000 clients). A pause of 1 millisecond: every run failed
(390 to 440 at 1,000 clients, 470 to 640 at 2,000, 290 to 2,360 at 4,000). **Accept speed matters once it falls below a few thousand a
second; ordinary servers are far above that.**

**Where the burst runs (study `colocation`).** Two independent sets of six runs a cell (`colocation-untraced.tsv`, then
`colocation.tsv` with the accept trace in the servers), pooled here: runs with failures out of 12, and the median failures
a run in brackets. In each set alone, native has as many runs failing as tokio, or more, in every cell.

| Configuration | 500 clients | 1,000 | 2,000 |
| --- | --- | --- | --- |
| Server and clients on one shared runtime, tokio | 2 of 12 (0) | 7 of 12 (22) | 9 of 12 (192.5) |
| Server and clients on one shared runtime, native | 6 of 12 (3) | 12 of 12 (158) | 12 of 12 (401.5) |
| Server and clients on separate runtimes in one process, tokio | 0 of 12 (0) | 2 of 12 (0) | 6 of 12 (8.5) |
| Server and clients on separate runtimes in one process, native | 3 of 12 (0) | 4 of 12 (0) | 11 of 12 (68.5) |
| Server on a runtime, clients plain OS threads, tokio | 0 of 12 (0) | 0 of 12 (0) | 0 of 12 (0) |
| Server on a runtime, clients plain OS threads, native | 0 of 12 (0) | 0 of 12 (0) | 0 of 12 (0) |
| Control server and clients in one process | 0 of 12 (0) | 3 of 12 (0) | 8 of 12 (90) |
| Control, separate processes | 0 of 12 (0) | 0 of 12 (0) | 0 of 12 (0) |

Three things stand out. Native fails from a smaller burst than tokio in both in-process arrangements, and the gap is large and
replicated (1,000 clients on a shared runtime: 12 of 12 against 7 of 12; 2,000 on split runtimes: 11 of 12 against 6 of 12,
medians 68.5 and 8.5). Clients that are plain OS threads never fail, against either backend. And **the independent control
also fails when its server and clients share a process** (8 of 12 at 2,000 clients), though never when they are in separate
processes (0 of 12). So an in-process burst is a harsher test than a separate-process one for every server, and why a shared
process matters at the kernel level is not established. The traced runs add one weak observation. At 500 and 1,000 clients on a
shared runtime, the longest wait inside one accept call is longer in runs with failures (22 to 48 ms) than in clean runs at the
same client count (3 to 8 ms), on both backends; cells hold 1 to 6 runs, and it does not hold at 2,000 clients on tokio (8.6 ms
failing, 14.7 clean) or in the split arrangement. The work between accepts (p99 3 to 11 microseconds) and the 99th-percentile gap
do not differ. It fits an accept task that waits to be scheduled while client tasks share its workers, but the trace cannot tell
that from a pause in arrivals, so it stays a lead.

**A server that is already busy (study `busy`).** A server carrying 500 open event streams (100 events, 50 ms apart, read by a tokio
client process) takes a burst of one-request clients from another process; three runs a cell for bursts of none, 2,000 and
3,000, then seven at 4,500 (`busy-levels.tsv`, `busy-4500.tsv`). Nothing fails up to 2,000. At 3,000 clients native lost 46 requests
in one run of three and tokio none. **At 4,500 clients native failed in 7 runs of 7 with a median of 438 lost requests; tokio
failed in 6 of 7 with a median of 17** (one-sided permutation test on the run means, p = 0.003). The streams lose no events in
any run. The 99th-percentile event lateness over the run was 2.2 to 2.3 ms with no burst on both backends, and with the 4,500 burst
10.3 ms on native and 5.8 ms on tokio. On an otherwise idle server the same burst gave native a median of 31 and tokio 39
(`pairs`, 9 runs each, p = 0.89 in the other direction), so the difference appears when the server has other work.

**A server that is also a client (study `sharedbusy`).** The server under test also reads 500 open event streams from another
server on its own runtime while the burst arrives (`sharedbusy-levels.tsv`, `sharedbusy-4500.tsv`; same run counts). At 4,500
clients native lost a median of 337 requests and tokio 380, both in 7 runs of 7 (p = 0.26): no difference here. Event lateness p99
was 6.9 ms on native and 5.9 on tokio. The same server being busy with *serving* streams separates the backends; being busy
with *reading* them does not.

**Accept loop timing in the Turul servers** (separate processes, built with `benchmarks/listen-control/accept-trace.patch`,
never applied to the crates). At 4,500 clients, for tokio and native alike: work between an accept returning and the next call, p99
3 to 14 microseconds (largest 409); gap between returns, p99 124 to 350 microseconds; a run of 235 to 595 accepts that returned
within 50 microseconds of being called. The longest gap between two accepts is 38 to 142 milliseconds at 4,096 clients and
above and is the same for the control server, and it is as long in clean runs (median 103 to 106 ms) as in failing ones (99 to
104 ms); below 2,048 clients it is under 0.3 ms. **It does not distinguish failing runs. Whether it is a pause in arrivals or in
accepting is not established:** the trace cannot tell waiting for a connection from waiting to be scheduled after one is
ready. No accept errors.

## What can be said, and with what confidence

1. **Medium.** In separate processes, native, tokio and an independent Rust server (one event-loop thread) each lose a small share
   of a 4,500-client burst (0.6% to 2.2%) and rarely fail at 3,000. Nine runs each cannot rank them, so "alike" means not
   distinguishable. The old harness's gap between the backends was a property of running server and clients in one process:
   it persists with two runtimes in one process (item 2).
2. **High.** In one process, native fails from a smaller burst than tokio (500 against 1,000 on a shared runtime), a shared runtime
   is much worse than a separate one, and clients with no runtime at all (plain threads) produce no failures against either backend
   to 2,000.
3. **Medium to low, a hypothesis.** Slowing accepting to about a millisecond a batch causes failures; that is established. That
   arrival speed against the kernel's handling of half-open and complete connections under a 128 limit explains the failures at
   ordinary accept speed is not: it fits the thread-client and backlog results and nothing contradicts it, but no arrival rate
   was measured.
4. **Medium to low, not isolated.** Native's extra failures in one process fit its shared reactor (split native 11 of 12 at 2,000 against
   split tokio 6 of 12, medians 68.5 and 8.5; tokio's separate runtimes have separate reactors). The thread-client result cannot
   separate this from arrival speed, because it changes both.
5. **Medium, replicated.** A native server that is already serving 500 event streams loses far more burst
   connections than tokio at 4,500 clients (medians 438 against 17 in seven runs each; totals 3,026 against 859; native's runs span 203 to 562 and tokio's 0 to 439, so tokio's median hides runs as bad as native's; idle medians were 31 and 39), and its stream lateness suffers more. The
   same burst on an idle server does not separate them. What the streams cost native that they do not cost tokio is not isolated;
   the timer study found that timers alone do not cost native more, and open event streams cost native 1.3× to 1.9× tokio's CPU per event (`performance-investigation.md`); the shared reactor and the executor queues remain candidates.
6. **Not established.** The packet-level cause (needs root); behaviour on Linux; whether production traffic ever bursts this fast.

## Corrections to earlier statements

- "Every failure is a client's first operation": wrong. Most are, some are later (mostly reconnects after a failed first request).
- "24 runs, zero failures" for separate processes: wrong. 32 ran, 16 rows survived (each run truncated the file); the 28 rows I
  saw were all clean.
- "A platform limit": the wrong framing. The limit sets a threshold; the cause is arrival speed against what the kernel can complete.
- "The overflow counter showed zero": void (see above).
- The first pairing matrix mixed one-shot control clients with sustained Turul clients, and put two different latencies in one
  column; the retry storm exhausted ephemeral ports (`EADDRNOTAVAIL`). It was discarded and the study rerun with the one-shot workload.

## Harness work done

Soak harness rebuilt as a library and binary, with 11 negative tests (wrong status, wrong body, short echo, stream ending early,
events out of order, stream body failing, panicking load task, failed disconnect connects, unreadable memory, missing load,
memory growth) passing on both backends. Concurrency harness rebuilt (10 tests on both backends): validates every response,
classes failures with the full error chain, the client's operation number and time, a `once` workload, a 250 ms back-off after a
failure, a `TIME_WAIT` drain wait that marks a run `contaminated` rather than running it, server and client in separate
processes, and no use of the TCP counters. The `listen-control` crate is a safe-Rust control (`mio`, `socket2`) with a server
that handles fragmented heads and partial writes, clients with stage and error classification, and a capacity probe.

## Not done yet

- Accept timing in the failing in-process runs (needs the trace binaries on the shared and split modes).
- A mixed background load that includes cancelled requests: each cancelled request closes its connection, and at the rate 500
  clients reach that exhausts the host's 16,384 ephemeral ports within seconds. The background is therefore open event streams;
  cancellation responsiveness under a burst is not measured here.
- More repetitions: 3 to 12 runs per cell, no confidence intervals; the host carried a background load average of about 3.
- Dedicated accept or bounded batching: only after the cause is established, and the accept loop is not the bottleneck at ordinary speed.
- No `sysctl` change and no `sudo`, as instructed.
