# Concurrency measurements

`turul-rt-concurrency` measures two things on either backend (`run.sh` runs both, three times each; a quiet machine):

- `requests SECONDS ACTIVE [RAMP_MS]`: ACTIVE clients, one connection each, one request at a time, against a server whose handler waits 5 ms, so ACTIVE requests are in flight throughout. It prints requests per second and the median, 99th percentile and largest latency (microseconds) after a two-second warm-up.
- `token SECONDS LIVE`: four tasks create and drop child tokens of a parent that already has LIVE children, and it prints nanoseconds per call per task.

Every request the server serves makes two children that prune on creation: its request scope (a child of the server's scope token) and its shutdown token (a child of the server's shutdown token). Both go through `CancellationToken::child_token`, which removes dead children from its parent's list under a mutex on every call.

Files: `summary.tsv` (three runs of each, as `run.sh` wrote them), `control-no-child-token.tsv` and `control-no-pruning.tsv` (the controls below, one line per run).

## Results (fig, Apple M5 Max, 4 worker threads, medians of three runs)

`token`, nanoseconds per call per task:

| Live children | tokio | native |
| --- | --- | --- |
| 0 | 289 | 295 |
| 100 | 674 | 655 |
| 500 | 2,441 | 2,478 |
| 1,000 | 4,349 | 4,811 |

The cost grows linearly with the children alive. Four tasks contending make 4 / 4,349 ns (tokio) and 4 / 4,811 ns (native) calls a second at 1,000 live children, which is 0.92 and 0.83 million, so one call holds the mutex for about 1.1 to 1.2 microseconds; one parent's mutex would saturate near 0.83 to 0.92 million child creations a second with 1,000 live (derived from the table, not measured).

`requests`, with both children (requests per second, p50 and p99 in microseconds):

| Active | tokio | native |
| --- | --- | --- |
| 100 | 14,421 / 6,894 / 8,309 | 16,975 / 5,849 / 6,933 |
| 500 | 73,110 / 6,725 / 8,408 | 97,916 / 5,097 / 5,222 |
| 1,000 | 144,623 / 6,865 / 8,486 | 124,520 / 7,978 / 9,798 |

Controls, same workload:

- **Shutdown child removed** (the handler is given the server's token itself), three runs at 500 and 1,000 active: tokio 73,258 and 144,637 requests a second, p99 8,381 and 8,507; native 97,851 and 124,874, p99 5,258 and 9,642. No difference from the table above. One of the three tokio runs at 500 active in this control recorded 13 failed requests (the other runs, and all runs in the table, none); it was not reproduced and not investigated.
- **Pruning removed from `child_token` for every child** (one build with the `retain` line deleted, one without; clients ramped in over three seconds): at 500 and 1,000 active, tokio 71,109 and 137,035 requests a second with pruning and 71,107 and 138,072 without, p99 8,613 and 8,666 against 8,573 and 8,800; native 94,595 and 124,820 against 95,757 and 124,523, p99 6,111 and 9,630 against 6,023 and 9,693.

Under this workload (up to 1,000 active requests, 4 workers, one machine) pruning the children costs nothing visible, and no change is made to `child_token`. The linear cost is real and would show at a request rate near the saturation figure above or with many more live children; nothing here measures that.

## A finding about native

With all 1,000 clients starting at once, the native backend fails 88 to 232 requests in a run (a connection error or a cancelled operation in the first milliseconds), against none on tokio. Spreading the clients' first requests over two seconds (`RAMP_MS`) gave none in three runs, as did the three-second ramp of the pruning control, and the burst failures are as many with the shutdown child removed (130, 154 and 232). They are a burst of new connections, not the tokens. The listener's backlog is the suspect (`kern.ipc.somaxconn` is 128 on this host and the native listener binds through `std`); it was not isolated.
