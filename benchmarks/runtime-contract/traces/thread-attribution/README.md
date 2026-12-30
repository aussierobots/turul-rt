# Where native's extra context switches and migrations are

Counting only: no setting was swept and no default changed. 2026-12-30, 07:37 to 07:48, turul-rt `07fb648` for the builds, four workers on CPUs 0 to 3. Not independently checked.

## By thread, on `turul-a2a`'s server

[`attribute.py`](attribute.py), rows in [`threads.tsv`](threads.tsv): `turul-a2a` `d56f9c8` with the `turul-http` revision it pins, its `a2a-load`, five rounds, each thread read over five seconds of the measured window. Medians, per request offered (load and probe). The `tokio-e7-global` setting is the one tuned for another load, not tuned for these.

| Load | Server | Threads | Switches | Migrations | CPU us |
| --- | --- | --- | --- | --- | --- |
| stream 3,500 | native | workers | 27.50 | 0.591 | 194.4 |
| | | `async-io` | 2.62 | 0.620 | 5.2 |
| | | watcher | 0.24 | 0.055 | 0.3 |
| | Tokio | workers | 19.79 | 0.018 | 166.0 |
| get 145,000 | native | workers | 2.21 | 0.005 | 14.1 |
| | Tokio | workers | 0.89 | 0.002 | 11.0 |
| card 160,000 | native | workers | 2.37 | 0.004 | 12.3 |
| | Tokio | workers | 0.87 | 0.002 | 9.6 |

- **Reads (`get`, `card`): all of it is in the workers**, which switch 2.5 to 2.7 times as often as Tokio's and use about 3 us more. No helper thread takes part.
- **Streams:** the `async-io` thread has about a quarter of the extra switches, half of native's migrations and about 5 of the 34 us of extra CPU. Removing it would leave most of the CPU difference, which is in the workers.
- `short-shared` changes little: stream worker switches 25.97, `async-io` migrations 0.28.
- Native's threads of one name are told apart by processor time: the one with the least is taken to be the watcher.

## Executor counts, streamed MCP calls

[`counters.sh`](counters.sh), rows in [`counters.tsv`](counters.tsv): this repository's `turul-http` rpc server (`d485939`, with `counters`), `mcp-stream` at 19,000, three rounds, counts over the server's whole life (157,340 requests). This is not the load of the table above.

| Count | A request |
| --- | --- |
| `timers_registered` | 13.6 |
| `ran` | 33 |
| `wake_requests` | 34 |
| `reactor_woken` | 1.03 |
| `wake_ups` | 0.47 |
| `slept` | 0.47 |
| `woken_for_nothing` | 0.087 |
| `reactor_empty_waits` | 0.085 |
| `drivers_summoned` | 0.17 |

A woken worker runs about 70 tasks. About one wake in five is for nothing. Tokio prints no matching counts.

These counts are from a build with `counters`, whose cost is not measured: they say what happens, not how fast. The timers are the response's keep-alive sleep, one an event ([`timer-sites`](../timer-sites/README.md)).

## Where the workers switch out

[`sites.py`](sites.py), rows in [`sites.tsv`](sites.tsv): the stack at every context switch of the worker threads for one second, one run each, `turul-rt` `07fb648` and `turul-a2a` `d56f9c8` built with line tables. Switches per request offered:

| Load | Server | Reactor wait | Parked | Contended lock | All |
| --- | --- | --- | --- | --- | --- |
| stream 3,500 | native | 10.9 | 12.9 | 1.7 | 25.8 |
| | Tokio | 6.3 | 11.7 | 0.36 | 18.4 |
| get 145,000 | native | 1.10 | 0.81 | under 0.02 | 1.92 |
| | Tokio | 0.70 | 0.10 | under 0.02 | 0.81 |

- **Nearly every switch is a worker going idle**, 93 in a hundred on native's streams: waiting in the reactor or parked. Allocation by the application is not where they switch.
- On streams most of native's excess is reactor waits (4.6 a request), then the contended lock (1.3) and parking (1.2). On reads it is parking (0.7), then reactor waits (0.4).
- The contended lock is one in the C library; one stack looked at by hand was the allocator's arena lock under `realloc`. Its callers were not counted.
- A park is told from a lock by the value the futex wait expected. Tokio parks on a condition variable, which the script reports as `other futex wait`; that this is its park is inferred. Callers above the C library's `syscall` were not recovered.

## Again with the timer fixes, on the rpc server

[`sites_rpc.py`](sites_rpc.py), rows in [`sites-rpc.tsv`](sites-rpc.tsv): 2026-12-30, turul-rt `e431fa0`, `turul-http` `6f56107` and the turul-rt it was built beside, defaults, four workers, three samples of 2 s. `oha` offered streamed calls at 19,000 a second and `echo` calls at 100,000, every one answered. This server and these loads are not those of the tables above, so the two are not before and after. Worker switches a request, median of the three:

| Load | Server | Parked | Reactor wait | Lock | All |
| --- | --- | --- | --- | --- | --- |
| streamed | native | 0.257 | 0.065 to 0.154 | 0.074 | 0.500 |
| | Tokio | 0.139 | 0.051 | 0.083 | 0.277 |
| plain | native | 0.094 | 0.012 | | 0.109 |
| | Tokio | 0.063 | 0.013 | | 0.078 |

- Native still switches more: 1.8 times Tokio's on streams and 1.4 times on plain calls. Parking is the largest part of the excess, 0.12 a streamed request and 0.03 a plain one.
- Native's streamed reactor wait has a range because 0.09 a request were stacks cut short, in the C library's cancellable system call or with no user frame; they are probably reactor waits, which was not shown.

## Not measured

Who woke which thread: it needs kernel tracing, which this account may not read. While a load runs: `sudo perf record -a -g -e sched:sched_waking -e sched:sched_switch -o /tmp/wake.data -- sleep 3`.
