# Turul runtime performance investigation

Status: **Findings for the maintainer; no production change made.** Date: 2026-12-21. Branch `m1/runtime-contract`, host fig (Apple M5 Max,
18 cores, macOS aarch64; Linux is measured only in the last two sections). The connection results are in
`docs/plans/connection-burst-investigation.md` in the `turul-http` repository; this document covers the whole investigation. The studies' figures are computed by
`benchmarks/report` from the kept `.tsv` files and rewritten whenever the studies are rerun; the first harness's figures and a published thread-per-core runtime's report are quoted and say so.

Why the native backend trails tokio on spawn and join, whether it fails more under connection bursts, and which architecture is worth building. Thirteen hypotheses, the controlled experiments run on each, and a ranked list of options.

Diagnosis done for spawn and join, connection bursts, timers and HTTP workloads; what makes native costlier per event on open streams is still open. A prototype executor in safe Rust, outside production, is measured against async-executor. No production crate has changed since the frozen baseline. The work is merged to main; no production crate uses the executor. Every figure from these studies is computed by a script from the kept result files; the first harness's figures and a published thread-per-core runtime's report are quoted and say so.

## What the measurements say

- **The lock around the executor's task registry is the largest cost of native's spawn and completion.** `async-executor` keeps every live task in one mutex-guarded registry, taken on every spawn and every completion, and holds the lock across the push to the run queue and the wake-up of a sleeping worker. With six workers and a spawner outside the runtime a trivial task costs 788 ns on the Turul native backend, 598 ns on `async-executor` directly, 116 ns on its static form (no registry, no shared reference count, and no way to shut down) and 211 ns on plain tokio. The spawn call is where the time goes: 740 of the 788 ns. Tasks that spawn and join two children cost 2,789 ns on native, 2,183 on `async-executor` directly and 584 on the static form (tokio 388). *(high for an outside spawner: 5 to 10 runs, six worker counts, and the source confirms the lock)*
- **The lock is the cost. The reference counts are not, and a registry need not be.** The static executor given only `async-executor`'s structure (one lock held across the spawn and taken again at the end, two shared reference counts) costs 576, 566 and 597 ns at six workers, 94% to 101% of `async-executor` (591, 600, 590); the static executor costs 117, 133 and 135, and the two counts alone add 13 to 24 ns. A sharded registry that lists a task in the shard of the worker that first polls it costs 151, 139 and 165 ns and no acquisition finds its lock held. The first model chose the spawning worker's shard, which sends one worker's thousand tasks to one shard: it read 304 and 304 on a worker and with four spawners, as slow as a single lock (298, 324), and the projection built on it was wrong. *(high)*

- **A reclaimable executor in safe Rust runs at the static executor's speed and shuts down.** At six workers it costs 123, 142 and 123 ns (static 118, 134, 134; `async-executor` 600, 593, 589) and allocates once per spawn. Dropped, it drops every task whether never polled, waiting, detached or held by a waker elsewhere, and its memory does not grow over 400 create-and-drop cycles; the static executor drops 0% of the futures and grows 97 KiB a cycle. An earlier idle-worker wait built on the `event-listener` crate was several times slower on message pairs at twelve workers; that run was replaced and is not kept. *(high for the measurement; medium for the semantics: the idle protocol has a loom model, which cannot show that one of its fences is needed)*
- **Per-worker queues with stealing cut the scheduling cost, without unsafe code.** Tasks that yield cost 386 ns and message pairs 851 at twelve workers, against 826 and 1,375 on the static executor and 258 and 382 on plain tokio; trivial tasks from four spawners cost 91 ns against 830 on `async-executor`. Connected to the native backend from a patched tree at revision 20f71cf (the candidates of `turul-rt-native` now replace the patch) and measured in one session, one process of each series in turn (9 processes each), a trivial task at six workers costs 194, 142 and 125 ns outside the runtime, on a worker and with four producers (95% intervals 172 to 196, 133 to 143 and 116 to 127), against 829, 814 and 898 on the native backend now, 448, 315 and 189 on the Turul tokio backend and 209, 205 and 147 on plain tokio. The layer adds 72, 49 and 42 ns to the executor alone, against 190, 256 and 307 on `async-executor`. Yields and message pairs at twelve workers cost 381 and 868 ns, against 386 and 490 on the Turul tokio backend and 259 and 382 on plain tokio. On trivial tasks the native backend is ahead of both at all three spawn sites; on yields it is level with the Turul tokio backend and behind plain tokio, and on message pairs it is behind both. The conformance, stress and allocation suites of the native backend pass on it; the other gates and the HTTP studies were not run. *(medium: one machine, and one shape of trivial task)*

- **A second cost remains in the executor's scheduling path.** Tasks that yield four times, and pairs of tasks that trade messages, take 1,074 and 1,703 ns on native at twelve workers, 4.2× and 4.5× the 258 and 382 ns of tokio. The static executor, which has no registry, lowers them by only 23% and 19% (824 and 1,377). What remains is the shared run queue and the wake-up of sleeping workers; its own source carries the note "TODO: If possible, push into the current local queue". The registry is not part of it. A queue for each worker removes most of it (below). *(high for the measurement, low for which part)*
- **The Turul layer adds 190 ns (24% of the native backend's cost) over `async-executor` with an outside spawner at six workers, 256 ns (31%) on a worker and 307 ns (34%) with four producers.** On the tokio backend the same layer costs 290, 111 and 47 ns. It is the join handle, the slot mutex and the handle installed on every poll. With one outside spawner on the first harness the slot mutex was about 4%; with one producer on the first-party executor it was 17 of 181 ns, and with four producers it was most of the layer: on the first-party executor the layer cost 311 ns with the mutex, 141 with the mutex removed and 126 with the executor borrowed instead of cloned, against 85 for the executor alone (process medians, 7 processes of 1.0 seconds each, `producer-scaling.tsv`). Of the 41 ns that remain with four producers, 26 are the runtime handle cloned into each task, 4 its installation around each poll, 0 the panic catch and 11 the join handle and cancellation state. *(high)*

- **Dispatch, padding and batched stealing are not worth building on these figures; a last-in-first-out slot trades message passing against spawning; tokio's 256-task queue does not explain native's lead.** Eight more virtual calls on every spawn cost no measured time (2 ns, which the intervals do not separate from zero, with four producers), so compile-time specialisation of the native executor path cannot materially improve it; the per-spawn box that erasing a task costs the tokio backend was not separated. A handle installed once for each worker would save about 30 ns (24%), an upper bound. With four producers no series steps between 256 and 257 tasks; with two producers plain tokio does (255 to 270 ns) and native is ahead of it from 128 tasks each. A stealable slot lowers yields 18% and message pairs 8%; its cost to spawning shows on the executor alone (16% and 22% with four and eight producers) and is not separated on the connected design. Open event streams cost native on the executor 1.30× tokio's CPU for each event with four workers, 1.46× before; the runs of the two overlap. *(high for the layer and dispatch on the native path; medium for the variants (7 processes a cell), the sweep (5) and event streams (3 runs))*
- **Random placement without stealing loses the tail; separating heavy work wins the tail and starves the heavy class.** With 5% of requests costing 1 ms, pinning each request to a random worker (no stealing) gave a short-request p99 of 3.1 ms at 0.4 of capacity against 1.0 ms for one shared executor. No other placement tried beat the shared executor: two-choice 2.0 ms, and with three runs each hybrid 1.3, queue-length 1.4 and spill 1.2. Putting heavy requests on their own two of four workers gave 0.1 ms and control operations 0.1 ms against 0.9 ms, but heavy requests then wait longer (p50 1.5 ms against 1.1), the dispatcher knows in advance which requests are heavy, and at 0.7 the heavy class needs 2.03 of its two workers. This tests placement; it is not a model of a full thread-per-core runtime, which also has connection affinity and I/O locality. *(high that random pinning is worse at 0.4; at 0.7 the shared, two-choice and local ranges overlap and only the classes separate)*

- **An idle native server fails connection bursts like tokio and like an independent Rust server; a native server already carrying 500 event streams fails more.** With server and clients in separate processes, the three lose a similar small share of a 4,500-client burst. *(medium: nine runs each, which cannot rank them)* With 500 open event streams the native server lost a median of 438 requests (range 203 to 562) and tokio 17 (range 0 to 439, permutation p = 0.003), and event lateness suffers. Tokio's runs are spread from none lost to 439, so its median hides how often it is as bad. *(medium; replicated; the cause is not isolated)*
- **Serving open event streams costs native more CPU per event than tokio.** Native uses 1.30× tokio's server CPU per event on one worker, 1.86× on four and 1.45× on eight. The matrix read 1.48× and 1.51× at 500 and 1,000 streams, so the same four-worker cell read 1.51× in one session and 1.86× in another. A plain request costs native 1.27× to 1.30× tokio's CPU and a request with a timer 1.15× to 1.21×, so there is a general per-request gap and open streams sit above it. *(medium: three runs a cell, and the session-to-session spread is as large as the change with workers; low for the cause)*

- **The detached-task API is not worth building on these figures.** A task whose handle is dropped costs 779 ns on native, against 788 ns when it is joined. The join itself is 47 ns of that; the spawn call is the cost. *(high)*

## Spawn and join

One thousand tasks per batch, 200 batches per process, five or more independent processes per cell, every result checked. The same driver code runs on plain tokio, both Turul backends and `async-executor` directly.

An earlier, simpler harness read 593 ns for the native backend, 521 for `async-executor` and 182 for plain tokio on this question (one spawner, a task that returns its index). This harness reads 788, 598 and 211. The layer's share was 12% there and is 24% here. The difference has not been reconciled; this page uses the new harness throughout because every series runs the same driver code.

| Spawn site, workers | Plain tokio | Turul, tokio backend | Turul, native backend | async-executor used directly | async-executor, static (no registry) | worker-owned executors |
| --- | --- | --- | --- | --- | --- | --- |
| outside, 1 | 289 | 376 | 334 | 241 | 113 | 223 |
| outside, 2 | 190 | 401 | 695 | 426 | 89 | 360 |
| outside, 4 | 206 | 439 | 796 | 565 | 115 | 713 |
| outside, 6 | 211 | 501 | 788 | 598 | 116 | 1712 |
| outside, 8 | 213 | 472 | 841 | 645 | 116 | 1797 |
| outside, 12 | 223 | 490 | 880 | 682 | 119 | 1701 |
| on a worker, 1 | 331 | 365 | 152 | 107 | 75 | 102 |
| on a worker, 2 | 169 | 256 | 361 | 279 | 74 | 101 |
| on a worker, 4 | 206 | 322 | 726 | 508 | 128 | 101 |
| on a worker, 6 | 205 | 316 | 837 | 581 | 135 | 102 |
| on a worker, 8 | 211 | 345 | 869 | 624 | 134 | 102 |
| on a worker, 12 | 202 | 304 | 857 | 694 | 133 | 100 |
| four spawners, 1 | 364 | 434 | 179 | 123 | 94 | 120 |
| four spawners, 2 | 278 | 332 | 402 | 300 | 111 | 80 |
| four spawners, 4 | 181 | 237 | 822 | 531 | 94 | 47 |
| four spawners, 6 | 147 | 194 | 906 | 599 | 135 | 48 |
| four spawners, 8 | 157 | 219 | 1035 | 690 | 133 | 51 |
| four spawners, 12 | 158 | 228 | 1233 | 829 | 138 | 46 |

Nanoseconds per task, spawn and join of a trivial task, median of runs (5 to 10 independent processes per cell). Worker-owned executors keep a task on the spawner's worker, so the figure for tasks spawned on a worker is a single thread's speed, not a balanced load.

### Where the time goes

| Phase, six workers | Plain tokio | Turul, tokio backend | Turul, native backend | async-executor used directly | async-executor, static (no registry) |
| --- | --- | --- | --- | --- | --- |
| Submitting | 98 | 360 | 113 | 82 | 56 |
| Completing and joining | 108 | 145 | 321 | 268 | 123 |
| Whole run | 212 | 509 | 435 | 351 | 180 |

Every task waits at a gate until all are spawned, so submission is timed alone and completion afterwards. Nanoseconds per task, outside spawner.

With the gate, the spawn call alone costs 113 ns on native against 98 on tokio, because nothing completes while the spawner works. Without it the spawn call costs 740 ns on native (558 on `async-executor`, 40 on its static form): workers finishing earlier tasks take the same registry lock. Completing after the gate opens is 321 ns against 108 on tokio and 123 without the registry, but every worker also polls its tasks into the gate at the same moment, so that figure includes a stampede.

### Task shapes

| Task shape, six workers | Plain tokio | Turul, tokio backend | Turul, native backend | async-executor used directly | async-executor, static (no registry) | worker-owned executors |
| --- | --- | --- | --- | --- | --- | --- |
| 5 µs of computing, outside | 914 | 992 | 1238 | 1092 | 874 | 1121 |
| 5 µs of computing, on a worker | 895 | 912 | 1013 | 977 | 837 | 4472 |
| four yields, outside | 252 | 528 | 875 | 843 | 802 | 1629 |
| four yields, on a worker | 263 | 338 | 877 | 865 | 810 | 301 |
| spawns and joins two children, outside | 388 | 656 | 2789 | 2183 | 584 | 1766 |
| spawns and joins two children, on a worker | 403 | 514 | 2701 | 2084 | 638 | 358 |
| pairs trading eight messages, outside | 335 | 688 | 1500 | 1446 | 1389 | 828 |
| pairs trading eight messages, on a worker | 380 | 447 | 1473 | 1463 | 1381 | 1267 |

Nanoseconds per task, median of runs.

### Waking and rescheduling across worker counts

| Shape, workers | Plain tokio | Turul, tokio backend | Turul, native backend | async-executor used directly | async-executor, static (no registry) | worker-owned executors |
| --- | --- | --- | --- | --- | --- | --- |
| four yields, 1 | 1219 | 1245 | 349 | 304 | 266 | 301 |
| four yields, 2 | 276 | 340 | 725 | 654 | 503 | 298 |
| four yields, 4 | 264 | 354 | 776 | 788 | 727 | 302 |
| four yields, 8 | 271 | 408 | 985 | 940 | 819 | 301 |
| four yields, 12 | 258 | 396 | 1074 | 1039 | 824 | 301 |
| message pairs, 1 | 1618 | 1671 | 1331 | 1272 | 1255 | 1330 |
| message pairs, 2 | 885 | 919 | 2183 | 2131 | 2023 | 1275 |
| message pairs, 4 | 462 | 524 | 1671 | 1638 | 1509 | 1281 |
| message pairs, 8 | 382 | 499 | 1712 | 1688 | 1435 | 1280 |
| message pairs, 12 | 382 | 493 | 1703 | 1702 | 1377 | 1282 |

Nanoseconds per task, tasks spawned on a worker. Worker-owned executors run every task on one thread here.

On native a yield costs more with each worker added, and a message pair costs more as soon as a second worker exists and stays high; on tokio both fall after one worker (message pairs 1,618 ns at one worker, 382 at twelve). The static executor lowers native's figures by about a fifth and does not change their shape. One executor for each worker is flat, because every task runs on one thread.

## A registry and an executor of our own

Three questions put to the first draft: is it the lock or the reference counts, did the registry model bias its shard choice, and can a registry in safe Rust shut down and free what it holds? Every series runs the same driver; five independent processes a cell.

### What the lock costs

| Six workers, ns per task | outside | on a worker | four spawners |
| --- | --- | --- | --- |
| `async-executor` | 591 | 600 | 590 |
| static executor given the ordinary executor's structure: one lock held across the spawn and taken again at the end, two shared reference counts | 576 | 566 | 597 |
| static executor with the two shared reference counts only | 140 | 146 | 159 |
| static executor with one registry list, entered at the first poll | 323 | 298 | 324 |
| static executor | 117 | 133 | 135 |

Spawn and join of a trivial task, median of five processes. The single lock found the lock held on 16% to 17% of its acquisitions.

### Where a task's entry goes

| Where a task's entry goes | On a worker, 6 | Four spawners, 6 | On a worker, 12 | Four spawners, 12 | Lock found held (on a worker, 6) |
| --- | --- | --- | --- | --- | --- |
| The spawning worker's shard | 304 | 304 | 332 | 356 | 9% |
| The next shard in turn, from a counter each thread keeps | 154 | 179 | 183 | 231 | 4% |
| A hash of the task's address at its first poll | 153 | 182 | 192 | 221 | 4% |
| The next in turn, from one shared counter | 170 | 182 | 192 | 210 | 4% |
| The shard of the worker that first polls the task | 139 | 165 | 148 | 161 | 0% |
| A single shard | 298 | 324 | 328 | 359 | 9% |
| Hash, 4 shards | 208 | 226 | 274 | 313 | 8% |
| Hash, 64 shards | 136 | 173 | 151 | 188 | 1% |
| Rotating, registry held by reference rather than a count | 169 | 164 | 184 | 201 | 3% |

Nanoseconds per trivial task on the static executor plus a registry of 16 shards (the last three rows differ as named), 6 and 12 workers. When one worker spawns many tasks, the spawning worker's shard takes them all.

The first model took the shard from the spawning worker. One worker spawning a thousand tasks fills one shard, which is one lock again; listing a task where a worker first polls it removes the contention, and the registry's own reference count costs little (last row). The static executor with a registry of this kind still cannot shut down.

### A reclaimable executor

| Executor | Outside, 6 | On a worker, 6 | Four spawners, 6 | Four spawners, 12 | Yields, 12 | Message pairs, 12 | Nested, outside, 6 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `async-executor` | 600 | 593 | 589 | 830 | 1081 | 1731 | 2291 |
| Static executor (no registry, cannot shut down) | 118 | 134 | 134 | 139 | 826 | 1375 | 586 |
| Static executor plus sharded registry (cost model, no shutdown) | 142 | 136 | 167 | 172 | 786 | 1442 | 649 |
| Reclaimable executor, one shared queue | 123 | 142 | 123 | 171 | 803 | 1663 | 598 |
| Reclaimable executor, a queue for each worker | 122 | 98 | 82 | 91 | 386 | 851 | 256 |

Nanoseconds per task, median of five processes. Plain tokio, from the scheduler study: yields and message pairs at twelve workers 258 and 382 ns, nested spawns outside at six workers 388 ns.

The reclaimable executor (`crates/turul-rt-executor`) is one shared queue of `async-task` tasks, a registry with a shard for each worker, a shutdown that closes the shards and queue and drops what waits, and an idle-worker protocol with one flag that keeps a queued task from taking a lock when nobody sleeps. Local queues give each worker a queue that others steal from. It uses no unsafe code. Nested spawns are where a worker's own queue helps most.

### Creating and dropping

| Executor | Futures dropped | Memory growth a cycle, KiB | Microseconds a cycle |
| --- | --- | --- | --- |
| Static executor, abandoned (it cannot be dropped) | 0% | 97 | 51 |
| `async-executor`, dropped | 100% | 0 | 86 |
| Reclaimable executor, dropped | 100% | 0 | 67 |
| Reclaimable executor with local queues, dropped | 100% | 0 | 68 |

400 cycles, each creating an executor, spawning 1,000 tasks that wait for ever, polling 500 of them and dropping the executor. Growth is measured after 100 cycles of warm-up.

The static executor cannot be dropped: its queue, its waiting tasks' futures and its state last for the life of the process, so each runtime created leaks them. The reclaimable executor's design is in the documentation of `crates/turul-rt-executor`; the tests that check it and what is not verified are in ADR-009, Confirmation.

### Lending idle workers to heavy requests

| Load | Placement | Short p99, ms | Control p99, ms | Heavy p50, ms |
| --- | --- | --- | --- | --- |
| 0.4 | One shared executor | 0.2 | 0.2 | 0.9 |
| 0.4 | Fixed split: heavy on two workers | 0.1 | 0.0 | 1.5 |
| 0.4 | Split, one worker kept for control, idle workers lent | 0.1 | 0.1 | 1.1 |
| 0.7 | One shared executor | 0.9 | 1.1 | 0.9 |
| 0.7 | Fixed split: heavy on two workers | 0.1 | 0.1 | 312.2 |
| 0.7 | Split, one worker kept for control, idle workers lent | 0.2 | 0.2 | 1.5 |

Four workers, open-loop arrivals, medians of three runs. The dispatcher knows each request's class in advance.

At 0.7 of capacity the fixed split leaves the heavy class overloaded (heavy p50 312.2 ms, runs from 2.1 to 451.6). Lending idle workers brings it to 1.5 ms while short p99 stays 0.2 ms and control p99 0.2 ms, against 0.9 and 1.1 ms for one shared executor. At 0.4 the shared executor's short p99 ranged from 0.0 to 192.3 ms across its 3 runs, so its median is not stable. The dispatcher knows each request's class in advance, the kept worker is one of four, and the policy was not tuned; this tests placement and is not a model of a thread-per-core runtime.

## The Turul layer on the first-party executor, and what else was tried

Four questions followed the connected experiment: where the rest of the Turul layer's cost goes, whether dynamic dispatch or compile-time specialisation would help, whether four producers of 250 tasks favour tokio because they fit its local queue of 256, and whether padding, batched stealing or a last-in-first-out slot help. Each variant of the contract harness differs from the one before it in one place (`benchmarks/runtime-contract/build_variants.py`, which rebuilds each variant byte for byte). Every table is one session with one process of each series in turn.

### The layer, step by step

| Trivial task, nanoseconds each (95% interval of the median), six workers | One producer | Two | Four | Eight |
| --- | --- | --- | --- | --- |
| Plain tokio | 204 (203 to 204) | 267 (267 to 268) | 147 (147 to 147) | 145 (144 to 146) |
| Turul tokio backend | 318 (311 to 319) | 223 (222 to 224) | 192 (189 to 198) | 183 (182 to 186) |
| Turul native backend today (`async-executor`) | 783 (777 to 807) | 953 (950 to 998) | 903 (900 to 962) | 951 (945 to 966) |
| First-party executor, first connection: a mutex and a shared count on every spawn | 181 (175 to 187) | 298 (296 to 299) | 311 (310 to 325) | 310 (294 to 313) |
| The mutex removed: the executor behind a shared reference count | 164 (156 to 168) | 182 (178 to 184) | 141 (141 to 142) | 135 (134 to 137) |
| The executor borrowed (the connected design) | 143 (135 to 143) | 138 (136 to 141) | 126 (125 to 127) | 117 (106 to 117) |
| Borrowed, and a task's body does not clone the runtime handle | 109 (109 to 111) | 106 (106 to 110) | 100 (99 to 100) | 94 (93 to 95) |
| Also not installing the handle in the thread's context around each poll | 110 (109 to 112) | 106 (106 to 107) | 96 (94 to 96) | 91 (90 to 92) |
| Also not catching a panic around each poll | 110 (110 to 111) | 106 (106 to 107) | 96 (96 to 99) | 90 (90 to 91) |
| The executor alone, without the Turul layer | 94 (92 to 94) | 87 (85 to 89) | 85 (83 to 89) | 82 (81 to 84) |
| Borrowed, with eight more virtual calls to `Backend::executor` on each spawn | 144 (141 to 161) | 137 (136 to 139) | 128 (126 to 131) | 118 (113 to 121) |

One process of each series in turn, in one session, 7 processes of one second each. A producer is a task on a worker that spawns its share of 1,000 tasks; one producer is the same site as 'on a worker'.

- **The mutex was the layer; the rest is small.** With four producers the slot mutex cost 170 ns (17 with one producer, 175 with eight); the executor's shared reference count 15 ns; the runtime handle cloned into each task's body 26 ns (34 with one producer, 23 with eight, so it does not grow with the producers); installing the handle in the thread's context around each poll 4; catching a panic around each poll 0 ns, which the intervals do not separate from zero; and everything else, the join handle and cancellation state, 11 ns.
- **Dynamic dispatch on the native executor path is not a measured cost.** Eight more virtual calls to `Backend::executor` on every spawn cost 2 ns, which the intervals do not separate from zero with four producers (disassembling the spawn function finds eight more indirect calls in this build than in the borrowed one, so none was removed); the interval puts them at no more than 6 ns, 0.8 ns a call, against 126 ns for the whole spawn. That is a warm, monomorphic call, the best case for dispatch; a process that uses both backends was not measured. A generic runtime type would save that one call. It would also remove the box that erasing a task costs the tokio backend on every spawn (`Backend::spawn` takes a boxed future), which this study did not separate from the other 192 against 147 ns the Turul tokio backend costs over plain tokio with four producers.

- **A handle installed once for each worker, not for each task, is the one change left in the layer.** Removing the handle clone and the per-poll install together saves 30 ns (24%) with four producers by the medians and up to 33 by the intervals, 33 (23%) with one and 26 (22%) with eight. That is an upper bound from variants that do the work no longer: inside such a task `RuntimeHandle::current()` is wrong, so the real change, which keeps it right, is not built and may keep part of the cost.

### Do four producers of 250 tasks favour tokio's 256-task local queue?

Tokio's queue for each worker holds 256 tasks and moves half to the global queue when it is full. The newest task a worker spawns waits in a slot outside the queue (tokio 1.54.1, `runtime/scheduler/multi_thread/worker.rs`, `schedule_local`, and `queue.rs`), so a producer that spawns 257 tasks leaves 256 in the queue and the first overflow needs 258. If the queue favoured tokio, the cost of a task would step up above that.

| Trivial task, nanoseconds each, six workers | Plain tokio | Turul tokio | Native on the first-party executor | The executor alone |
| --- | --- | --- | --- | --- |
| 4 producers, 64 tasks each | 194 (194 to 195) | 266 (264 to 266) | 182 (176 to 183) | 142 (140 to 145) |
| 4 producers, 128 tasks each | 161 (161 to 162) | 221 (218 to 222) | 143 (140 to 144) | 104 (103 to 109) |
| 4 producers, 250 tasks each | 147 (147 to 153) | 189 (187 to 195) | 127 (125 to 135) | 86 (84 to 91) |
| 4 producers, 256 tasks each | 146 (146 to 147) | 188 (186 to 188) | 127 (116 to 130) | 82 (82 to 84) |
| 4 producers, 257 tasks each | 148 (148 to 150) | 189 (187 to 200) | 127 (125 to 131) | 82 (82 to 84) |
| 4 producers, 512 tasks each | 139 (139 to 148) | 178 (178 to 189) | 119 (104 to 122) | 75 (73 to 77) |
| 4 producers, 1024 tasks each | 134 (134 to 134) | 172 (170 to 175) | 100 (97 to 116) | 70 (68 to 72) |
| 2 producers, 64 tasks each | 253 (252 to 269) | 366 (364 to 478) | 270 (269 to 281) | 190 (188 to 202) |
| 2 producers, 128 tasks each | 243 (243 to 245) | 284 (282 to 309) | 192 (192 to 196) | 146 (146 to 148) |
| 2 producers, 250 tasks each | 256 (256 to 259) | 235 (235 to 240) | 156 (155 to 157) | 114 (114 to 119) |
| 2 producers, 256 tasks each | 255 (254 to 256) | 238 (230 to 257) | 158 (149 to 162) | 118 (113 to 119) |
| 2 producers, 257 tasks each | 270 (269 to 272) | 234 (232 to 237) | 155 (148 to 159) | 115 (114 to 119) |
| 2 producers, 512 tasks each | 266 (266 to 266) | 223 (222 to 247) | 136 (122 to 138) | 88 (87 to 99) |
| 2 producers, 1024 tasks each | 271 (270 to 275) | 226 (219 to 235) | 136 (126 to 149) | 76 (75 to 78) |

Each producer spawns the number of tasks shown in every round, so a round spawns that many times the number of producers. 5 processes of 0.8 seconds each, one process of each series in turn.

- **With four producers there is no step, and with two there is one for tokio alone; native's lead does not come from the burst size.** With four producers, from 256 to 257 tasks each, plain tokio moves 1.4%, the Turul tokio backend 0.5%, native on the first-party executor 0.0% and the executor alone 0.0%, and every series gets cheaper as the burst grows (64 to 1,024 tasks each: plain tokio 194 to 134 ns, native 182 to 100), which is a round's fixed cost shared among more tasks. With two producers plain tokio steps up 5.9% between 256 and 257 (255 to 270 ns, the intervals apart) and stays there, where native moves 1.9% (158 to 155); this is the behaviour the hypothesis predicts, with the first overflow just above a burst of 257. Native on the first-party executor is ahead of plain tokio at all 7 sizes tried with four producers (64, 128, 250, 256, 257, 512, 1,024) and, with two producers, from 128 tasks each, by the intervals; with 64 tasks each plain tokio's median is lower (253 against 270 ns) and the intervals touch.
- **Overflow and steal counts were not read.** Tokio reports them only when built with `tokio_unstable`; the timings alone show the step with two producers and not with four.

### Padding, batched stealing and a last-in-first-out slot

| Nanoseconds a task (95% interval of the median) | Outside, 6 workers | On a worker, 6 | Four producers, 6 | Eight producers, 6 | Yields, 12 | Message pairs, 12 |
| --- | --- | --- | --- | --- | --- | --- |
| The borrowed design (reference) | 197 (191 to 209) | 143 (135 to 143) | 127 (126 to 135) | 116 (114 to 119) | 384 (372 to 393) | 866 (862 to 872) |
| Registry shards and idle-worker state each on their own cache lines | 212 (202 to 222) | 172 (171 to 175) | 119 (109 to 121) | 112 (100 to 114) | 405 (398 to 411) | 925 (922 to 936) |
| A worker that steals takes up to half of the victim's queue (at most 32) | 195 (188 to 204) | 154 (153 to 154) | 126 (125 to 127) | 111 (110 to 113) | 466 (453 to 470) | 842 (838 to 854) |
| The task a running task woke runs next, from a cell no other worker can see | 200 (195 to 212) | 146 (136 to 167) | 131 (126 to 132) | 123 (120 to 128) | 255 (252 to 256) | 582 (579 to 588) |
| The same from a queue of one that any worker can steal from | 192 (186 to 200) | 146 (138 to 162) | 134 (124 to 137) | 127 (119 to 130) | 314 (312 to 314) | 799 (795 to 802) |
| The executor alone | 123 (123 to 125) | 93 (93 to 96) | 83 (81 to 84) | 83 (81 to 84) | 393 (380 to 405) | 842 (839 to 846) |
| The executor alone with the stealable slot | 119 (118 to 124) | 95 (94 to 95) | 96 (95 to 99) | 101 (96 to 103) | 310 (308 to 313) | 778 (776 to 780) |
| Plain tokio | 209 (207 to 211) | 202 (201 to 206) | 148 (148 to 151) | 144 (144 to 145) | 261 (258 to 262) | 380 (379 to 381) |
| Turul tokio backend | 444 (442 to 476) | 311 (311 to 317) | 190 (189 to 197) | 182 (181 to 185) | 389 (385 to 405) | 486 (483 to 491) |

One process of each series in turn, in one session, 7 processes of one second each.

- **Padding and batched stealing win in some cells and lose in others.** Padded, yields cost 405 ns against 384, message pairs 925 against 866 and a task spawned on a worker 172 against 143 (20% more); with four producers the cell table reads 119 against 127 and the scaling run 121 against 126 with overlapping intervals, so no difference is shown. Batched stealing makes yields 21% slower (466 against 384 ns), a task on a worker 8% slower and message pairs 3% faster. Neither is kept.
- **A slot that other workers cannot see wins message passing and fails the fairness test.** The task a running task spawned or woke last runs next on the same worker, from a cell: yields 255 ns (34% fewer, below plain tokio's 261) and pairs 582 (33% fewer). The executor's fairness test (a task spawned by a long task must run while another worker is idle) fails on it, run in a scratch tree: `local_queues` panics with "the task spawned by a long task waited for it while a worker was idle". It is not a candidate.

- **A slot that any worker can steal from passes both suites and gains less.** Held in a queue of one, the slot gives yields 314 ns (18% fewer) and pairs 799 (8% fewer) against plain tokio's 261 and 380; the fairness tests (3) and the lifecycle tests (28) pass when run on it in the scratch tree. On the connected design it costs trivial tasks 134 ns against 127 with four producers and 127 against 116 with eight, which the intervals do not separate; on the executor alone it costs 96 against 83 (16% more) and 101 against 83 (22% more). A gain on message passing that costs spawning is a trade for the maintainer, and without a loom model of the slot it is not production code. It was run on neither HTTP nor event streams.

### Open event streams on the first-party executor

| Server workers | Tokio, CPU cores (range) | Native today | Native on the first-party executor | Native today over tokio | Executor over tokio |
| --- | --- | --- | --- | --- | --- |
| 1 worker | 0.31 (0.28 to 0.34) | 0.35 (0.30 to 0.38) | 0.34 (0.19 to 0.36) | 1.13 | 1.10 |
| 4 workers | 0.46 (0.38 to 0.49) | 0.67 (0.59 to 0.75) | 0.60 (0.52 to 0.69) | 1.46 | 1.30 |
| 8 workers | 0.48 (0.47 to 0.52) | 0.75 (0.72 to 0.78) | 0.63 (0.57 to 0.72) | 1.56 | 1.31 |

1,000 open event streams, medians of 3 runs with the range of the runs, each run delivering the same number of events (within 200), so the ratio of medians is also the ratio of CPU time per event. The tokio and native-today servers are the unpatched build; the native-executor server is the same source with the executor patch applied.

With four workers native on the first-party executor uses 1.30× tokio's CPU for each event, and with eight 1.31×, ranges that do not overlap tokio's; native today read 1.46× and 1.56×. The medians of the executor are lower than native today's at every worker count, but the ranges of the two overlap, so the study does not show that the executor lowers the cost; with one worker nothing is separated from tokio. A readiness wake from the reactor arrives outside a task's poll, so it goes to the shared queue and wakes another worker; keeping a worker's identity across those wakes was not tried.

## The candidates, compared (2026-12-21)

The first-party executor lives in `crates/turul-rt-executor`, and the native backend offers it, behind the `candidates` feature, as `borrowed`, `worker-local` (the runtime made current once for each worker, so a task carries no handle), each of those with a stealable slot for one task per worker, and the policies added since (ADR-009 D3). Scheduler figures for every candidate are in `docs/plans/scheduler-results.md`. One session over the first four forms, whose HTTP and event-stream files are `benchmarks/concurrency/candidates.tsv`, `candidates-threads.tsv`, `timer-notify.tsv` and `timer-notify-threads.tsv`, showed:

- The worker-local handle lowers the cost of a spawn at every site and does not change yields or message pairs. A stealable slot lowers yields and message pairs and costs spawning at four producers or more.
- Under the skewed load every first-party candidate cuts the tail at 0.7 of capacity and none differs at 0.4; the median of the heavy requests does not move.

- On open event streams every native candidate costs more CPU per event than Tokio, and the processor's instruction count for an event is the same on all of them. The workers' user time is level with Tokio's: the difference is system time on the workers (kernel per-thread counters, `benchmarks/concurrency/profile_events.sh`).
- `async-io` 2.7.0's `insert_timer` notifies the reactor on every timer it registers. An experiment that notifies only for an earlier timer (`benchmarks/concurrency/async-io-timer-notify.patch`, on a scratch copy; timers stay as punctual) removes about a fifth of the instructions that separate native from Tokio on an event, and none on a request. The rest of the difference is not explained. Making the change means a patched dependency, a timer of our own (a per-worker wheel, on ADR-001's list for the first-party scheduler) or an upstream change, each of which is for the maintainer to decide.

## Thread-per-core worker ownership

A published thread-per-core runtime on io_uring has worker-owned tasks, a timing wheel and connection affinity. Its authors report 38.3 ns for spawn and join against 621 ns for multi-thread tokio on a 4-vCPU Linux VM, and a 1.83× p99 loss to tokio when short requests mix with 1 ms CPU requests. That is an external report, Linux-first, and it uses `unsafe`. What we measured, in safe Rust over real executors:

- **Spawning into another worker's executor from outside is expensive here.** One executor for each worker, with spawns going round-robin from outside, takes 1,712 ns per task at six workers, against 598 for the shared executor. Gated, the same round-robin spawn costs 81 ns, so the hand-off is not expensive by itself. A worker that parks after each trivial task and is woken by the next spawn is the leading explanation; it was not isolated.
- **Local spawning and waking are cheap, on one thread.** A task spawning onto its own worker's executor costs 102 ns flat from one worker to twelve; yields cost 301 ns flat; two children spawned and joined cost 358 ns (shared: 2,084). All of that work ran on one worker, so it prices a single-thread executor, not a hand-off between workers.

- **Without stealing, it also gives up parallelism.** The same locality puts 1,000 CPU-shaped children on one worker: 4,472 ns per task against 977.
- **Under a skewed load, random placement without stealing loses the tail** (below). Of the placements tried, none beat the shared executor at 0.4 of capacity. That is a result about those placements, not a proof that none could.

| Load | Executor, policy | Short p99 ms (range) | Control p99 ms | Heavy p50 ms | Runs |
| --- | --- | --- | --- | --- | --- |
| 0.4 | Plain tokio, shared | 1.0 (0.6 to 1.3) | 0.8 | 1.1 | 7 |
| 0.4 | Plain tokio, local | 3.5 (2.9 to 4.0) | 3.5 | 1.1 | 7 |
| 0.4 | Plain tokio, p2c | 2.1 (1.6 to 2.2) | 2.0 | 1.1 | 7 |
| 0.4 | Plain tokio, classes | 0.1 (0.1 to 0.5) | 0.1 | 1.6 | 7 |
| 0.4 | Turul, tokio backend, shared | 1.1 (0.4 to 1.5) | 0.9 | 1.1 | 7 |
| 0.4 | Turul, native backend, shared | 1.0 (0.7 to 1.2) | 0.9 | 1.1 | 7 |
| 0.4 | async-executor used directly, shared | 1.0 (0.1 to 1.7) | 0.9 | 1.1 | 7 |
| 0.4 | async-executor used directly, local | 3.1 (2.4 to 4.0) | 2.7 | 1.1 | 7 |
| 0.4 | async-executor used directly, p2c | 2.0 (1.8 to 2.2) | 1.9 | 1.1 | 7 |
| 0.4 | async-executor used directly, hybrid | 1.3 (1.3 to 1.9) | 1.1 | 1.1 | 3 |
| 0.4 | async-executor used directly, jiq | 1.4 (0.5 to 2.9) | 1.4 | 1.1 | 3 |
| 0.4 | async-executor used directly, spill | 1.2 (1.1 to 1.2) | 1.1 | 1.1 | 3 |
| 0.4 | async-executor used directly, classes | 0.1 (0.1 to 0.2) | 0.1 | 1.5 | 7 |
| 0.7 | Plain tokio, shared | 16.2 (6.4 to 20.5) | 16.2 | 1.1 | 7 |
| 0.7 | Plain tokio, local | 20.1 (2.8 to 30.6) | 21.3 | 1.8 | 7 |
| 0.7 | Plain tokio, p2c | 18.0 (1.7 to 30.0) | 19.1 | 1.1 | 7 |
| 0.7 | Plain tokio, classes | 1.2 (0.1 to 1.8) | 1.6 | 529.0 | 7 |
| 0.7 | Turul, tokio backend, shared | 17.2 (9.6 to 28.2) | 17.2 | 1.1 | 7 |
| 0.7 | Turul, native backend, shared | 12.6 (3.5 to 22.3) | 12.2 | 1.1 | 7 |
| 0.7 | async-executor used directly, shared | 12.8 (3.9 to 20.9) | 13.4 | 1.1 | 7 |
| 0.7 | async-executor used directly, local | 21.5 (7.7 to 26.2) | 21.8 | 1.8 | 7 |
| 0.7 | async-executor used directly, p2c | 16.8 (7.1 to 22.4) | 16.4 | 1.1 | 7 |
| 0.7 | async-executor used directly, hybrid | 12.7 (3.0 to 16.3) | 12.4 | 1.1 | 3 |
| 0.7 | async-executor used directly, jiq | 18.5 (17.0 to 26.9) | 20.7 | 1.1 | 3 |
| 0.7 | async-executor used directly, spill | 19.9 (16.9 to 25.5) | 19.7 | 1.1 | 3 |
| 0.7 | async-executor used directly, classes | 1.4 (0.1 to 2.6) | 1.6 | 449.6 | 7 |

Four workers, open-loop arrivals: 94% short (20 µs), 5% heavy (1 ms), 1% control. Load is the fraction of the four workers' capacity offered. Policies: shared (one executor), local (a request pinned to a random worker, never moves), p2c (less loaded of two random workers), hybrid (as p2c weighted by work, control to the least loaded), jiq (an idle worker if any), spill (hybrid that overflows to a shared executor), classes (heavy requests on two workers, the rest on the other two).

Medians of 7 runs for shared, local, two-choice and classes; hybrid, queue-length and spill have 3. The ranges show how much the 0.7 results overlap. Outside the spread: random pinning is worse than shared at 0.4, and separating heavy work onto its own workers is better for short and control tails at both loads. Two-choice placement was never better than one shared executor. Plain tokio and `async-executor` behave alike under every policy. At 0.7 of capacity the heavy class needs 2.03 of its two workers, so it is overloaded (heavy p50 450 ms) and that cell is not a steady state; a fixed split needs a way to borrow idle capacity, and a design that borrows was not measured. The dispatcher here knows which requests are heavy before they run.

## Connection bursts

N clients connect at once, one request each. All results are for macOS; Linux is unmeasured.

### Servers and clients in separate processes, 4,500 clients, 9 runs per server

| Server | Runs with failures | Failed in all | Rate |
| --- | --- | --- | --- |
| Independent Rust control (one event-loop thread) | 5 of 9 | 236 | 0.58% |
| Tokio backend | 7 of 9 | 908 | 2.24% |
| Native backend | 6 of 9 | 261 | 0.64% |

The median over all 27 runs is 32 failures (0.71%), and 39 over the runs with failures. At 3,000 clients 1 in 27 runs failed. Nine runs per cell cannot rank the backends.

### Requested backlog

Control server, 4 runs each. No run failed at any backlog, including 16, up to 2,048 clients. At 4,096 clients, runs with failures: backlog 16, 2 of 4; backlog 32, 4 of 4; backlog 64, 3 of 4; backlog 128, 2 of 4.

The kernel holds the smaller of the requested backlog and 128 (measured directly). Failure onset does not follow it.

### Slowed accepting

| Pause after each accept batch | 1,000 clients | 2,000 clients | 4,000 clients |
| --- | --- | --- | --- |
| none | 0 of 4 | 0 of 4 | 2 of 4 (49 to 50) |
| 50 µs | 0 of 4 | 0 of 4 | 1 of 4 (41 to 41) |
| 200 µs | 0 of 4 | 0 of 4 | 0 of 4 |
| 1 ms | 4 of 4 (392 to 439) | 4 of 4 (472 to 643) | 4 of 4 (292 to 2360) |

Runs with failures, and the failed requests in them. Control server, one event-loop thread.

Turul's accept loop spends 3 to 14 µs (p99) between accepts.

### Where the clients run

| Configuration | 500 clients | 1,000 | 2,000 |
| --- | --- | --- | --- |
| One shared runtime, tokio | 2 of 12 (0) | 7 of 12 (22) | 9 of 12 (192.5) |
| One shared runtime, native | 6 of 12 (3) | 12 of 12 (158) | 12 of 12 (401.5) |
| Separate runtimes, one process, tokio | 0 of 12 (0) | 2 of 12 (0) | 6 of 12 (8.5) |
| Separate runtimes, one process, native | 3 of 12 (0) | 4 of 12 (0) | 11 of 12 (68.5) |
| Server on a runtime, plain-thread clients, tokio | 0 of 12 (0) | 0 of 12 (0) | 0 of 12 (0) |
| Server on a runtime, plain-thread clients, native | 0 of 12 (0) | 0 of 12 (0) | 0 of 12 (0) |
| Control server and clients, one process | 0 of 12 (0) | 3 of 12 (0) | 8 of 12 (90) |
| Control, separate processes | 0 of 12 (0) | 0 of 12 (0) | 0 of 12 (0) |

Runs with failures out of 12 (two independent sets of six), and the median failures a run in brackets.

Native fails from a smaller burst than tokio in both in-process arrangements. Plain-thread clients never failed. The independent control also fails when its server and clients share a process (8 of 12 at 2,000), and never in separate processes, so an in-process burst is a harsher test for every server.

### A server that is already busy

A server carrying 500 open event streams (100 events, 50 ms apart) takes a burst from another process.

| Burst clients | Tokio runs failing | failed | stream p99 ms | Native runs failing | failed | stream p99 ms |
| --- | --- | --- | --- | --- | --- | --- |
| none | 0 of 3 | 0 | 2.3 | 0 of 3 | 0 | 2.2 |
| 2,000 | 0 of 3 | 0 | 2.6 | 0 of 3 | 0 | 2.3 |
| 3,000 | 0 of 3 | 0 | 3.1 | 1 of 3 | 46 | 5.0 |
| 4,500 | 6 of 7 | 859 | 5.8 | 7 of 7 | 3,026 | 10.3 |

A server carrying 500 open event streams (100 events, 50 ms apart) takes a burst of one-request clients from another process. Stream p99 is the median over runs of the 99th-percentile lateness of an event against its 50 ms schedule.

At 4,500 clients, native failed in 7 of 7 runs with a median of 438 lost requests (range 203 to 562); tokio in 6 of 7 with a median of 17 (range 0 to 439), so tokio's median hides runs as bad as native's. On an idle server the same burst gave native a median of 31 and tokio 39 (nine runs each, three client kinds). A background of mixed traffic with cancelled requests was tried first and abandoned: each cancel closes its connection, and at that rate the host's 16,384 ephemeral ports run out within seconds.

### A server that is also a client

The server under test also reads 500 open event streams from another server, on its own runtime, while the burst arrives.

| Burst clients | Tokio runs failing | failed | Native runs failing | failed |
| --- | --- | --- | --- | --- |
| none | 0 of 3 | 0 | 0 of 3 | 0 |
| 2,000 | 0 of 3 | 0 | 0 of 3 | 0 |
| 3,000 | 2 of 3 | 335 | 2 of 3 | 102 |
| 4,500 | 7 of 7 | 2,089 | 7 of 7 | 2,740 |

The server under test also reads 500 open event streams from another server, on its own runtime, while a burst of inbound one-request clients arrives.

At 4,500 clients: median 337 lost on native (range 13 to 835) and 380 on tokio (range 23 to 578), with failures in 7 of 7 runs on native and 7 of 7 on tokio. No separation here (p = 0.26); both are far above their idle figures, and the spreads are wide.

**Held as inferred:** the kernel mechanism (a full queue evicts a half-open connection and the client later gets a reset). It rests on kernel source; no packet capture was taken. **Held as a hypothesis:** that arrival speed explains the failures at ordinary accept speed, and what a server that carries streams costs native that it does not cost tokio. Event streams hold 500 timers that each fire every 50 ms. Timers alone do not slow native (below), but timers combined with socket reads and writes were not isolated, and the shared reactor and the wake path are untested suspects.

## Timers and HTTP

Timers first: tasks that do nothing but sleep for 5 ms in a loop, with no network, on four workers. Registrations a second equal the task count times 200 when every sleep ends together, and fall below that when expiries are spread.

| Timer-only run, 4 workers | Tokio sleeps/s | p99 late ms | Native sleeps/s | p99 late ms |
| --- | --- | --- | --- | --- |
| 100 tasks, together | 20,014 | 3.39 | 20,014 | 1.88 |
| 100 tasks, random | 11,556 | 2.18 | 13,266 | 0.13 |
| 500 tasks, together | 100,071 | 3.54 | 100,071 | 2.52 |
| 500 tasks, random | 57,698 | 2.18 | 66,529 | 0.04 |
| 1,000 tasks, together | 200,142 | 4.71 | 200,142 | 2.85 |
| 1,000 tasks, random | 114,777 | 2.25 | 133,061 | 0.07 |
| 2,000 tasks, together | 400,285 | 4.60 | 400,285 | 2.03 |
| 2,000 tasks, random | 228,362 | 2.42 | 266,181 | 0.06 |
| 4,000 tasks, together | 800,571 | 6.86 | 800,571 | 2.77 |
| 4,000 tasks, random | 451,893 | 2.69 | 531,842 | 0.09 |
| 8,000 tasks, together | 1,601,401 | 6.97 | 1,601,142 | 4.60 |
| 8,000 tasks, random | 873,636 | 4.71 | 1,064,032 | 0.04 |

Tasks that only sleep 5 ms, in a loop, with no network. Together: all expire at the same instant. Random: expiries spread.

Timers alone do not slow native here. It registers as many sleeps as tokio at every size and ends them more punctually (tokio's wheel works in whole milliseconds). Neither backend was saturated: with every sleep ending together both completed exactly the task count times 200 a second, and with spread expiries the rates follow from the sleep length plus lateness (the ideal for 100 tasks is 13,333 a second; native 13,266, tokio 11,556). So this is not a capacity result. Timer contention is closed as an explanation of the spawn gap. Timers combined with socket I/O, which is what a busy server does, were not isolated.

### HTTP workloads, server and load in separate processes

Three request shapes against each server, 500 and 1,000 clients, three runs a cell: immediate (answer at once), timer (the handler sleeps 5 ms first) and events (an open stream that delivers an event every 50 ms). Throughput is closed-loop, so it falls when a request takes longer.

| Workload, clients | Tokio req/s | p99 ms | server CPU cores | failed | Native req/s | p99 ms | server CPU cores | failed |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| immediate, 500 active | 185,591 | 5.3 | 3.56 | 0 | 162,949 | 8.1 | 3.96 | 0 |
| immediate, 1,000 active | 188,541 | 14.2 | 3.56 | 0 | 163,136 | 13.6 | 3.99 | 0 |
| timer, 500 active | 68,257 | 10.0 | 1.24 | 0 | 89,321 | 7.1 | 1.96 | 0 |
| timer, 1,000 active | 134,711 | 11.0 | 2.29 | 0 | 157,977 | 8.8 | 3.08 | 0 |
| events, 500 active | 68,300 events | 1.1 late | 0.23 | 0 | 68,300 events | 2.4 late | 0.34 | 0 |
| events, 1,000 active | 136,500 events | 1.3 late | 0.33 | 0 | 136,600 events | 2.0 late | 0.50 | 0 |

Server and load in separate processes (server 4 workers, load 8), tokio client throughout, medians of three runs; failed is the total over the runs. For the events workload (open streams) the columns give the events delivered and the p99 lateness of an event in milliseconds.

Server CPU for the same work, native against tokio: 1.27× and 1.30× per request on the immediate workload at 500 and 1,000 clients (native serves 0.88 of tokio's rate at 500), 1.21× and 1.15× per request with a timer, and **1.48× and 1.51× per event on open streams** (0.34 cores against 0.23 at 500 streams, 0.50 against 0.33 at 1,000). Native's higher throughput in the timer workload fits tokio's millisecond timer wheel making each 5 ms sleep last longer; that cause is inferred, not measured. The timer workload runs the server at 1.2 to 3.1 cores, where workers seldom park; event streams run it at 0.2 to 0.5, where wake-ups weigh more. So timers do not explain the event cost at high load, and timers combined with I/O in the mostly idle regime were not isolated. Native's event lateness (p99) at 500 streams ranged from 0.8 to 69.5 ms across its three runs, so the median of that figure is not stable. Where the cost comes from is tested next.

### Event streams against one to eight server workers

| Server workers | Tokio CPU cores | Native CPU cores | Native over tokio |
| --- | --- | --- | --- |
| 1 worker | 0.27 | 0.35 | 1.30 |
| 2 workers | 0.35 | 0.52 | 1.49 |
| 4 workers | 0.37 | 0.69 | 1.86 |
| 8 workers | 0.42 | 0.61 | 1.45 |

1,000 open event streams, medians of three runs. Every run delivered the same number of events (within 100), so the ratio is also the ratio of CPU time per event.

Native costs 1.30× tokio's CPU per event on one worker, 1.49× on two, 1.86× on four and 1.45× on eight. Part of the gap does not need several workers. The change with workers is about the size of the difference between sessions (the same four-worker cell read 1.51× in the matrix), so a growth with workers is not established. A single stack sample of the native server at four workers has 362 samples whose top frame is a condvar signal, a thread waking a parked thread; the stacks are kept outside the repository, and the table of top frames is `benchmarks/concurrency/events-sample-tops.tsv`. The tokio sample cannot be compared: only 9 of its samples are outside blocking waits, which is not what 0.37 cores of CPU looks like, so the sampler missed its busy time. The sample suggests where to look and says nothing about the fixed gap.

## The thirteen hypotheses

| Hypothesis | Status | Evidence | Disposition |
| --- | --- | --- | --- |
| Native executor slot mutex | Confirmed with several producers | About 4% of a native spawn with one outside spawner (593 ns, 567 ns with the mutex bypassed; earlier harness). With four producers on the first-party executor it was 311 ns against 141 without it, and the Turul layer's cost over the executor alone fell from 226 to 41 ns with the mutex removed and the executor borrowed (one producer 181, 164, 143; eight 310, 135, 117). | Removed in the connected form by lending the executor by reference (ADR-009 D5). |
| Cancellation-token pruning | Measured | Removing it changed neither backend on the immediate workload: native 165,192 against 162,906 requests a second at 500 clients and 163,401 against 165,747 at 1,000; tokio 186,110 against 183,893 and 190,986 against 188,535. A child token itself costs 297 ns with no live siblings and 4,193 ns with 1,000, on both backends. | Retain. The linear scan matters only for a parent holding thousands of live children. |
| macOS connection backlog | Contributing | A threshold, not a cause: requested backlogs of 16 to 128 fail alike; separate-process failures are alike on every server. | Closed for now. No sysctl, no sudo. |
| Shared async-io reactor | Plausible | One process-wide reactor (source). Native is worse in one process and under 500 open streams, not on an idle server. Native uses 1.3× to 1.9× tokio's CPU per event across one to eight workers (1.51× in the matrix). Not isolated. | Open. The next experiment is a profile that separates reactor, wake-up and writing. |
| Timer registry contention | Tested alone, not a bottleneck | Timer-only runs on four workers, 8,000 tasks with spread expiries: native 1,064,032 sleeps a second with p99 lateness 0.04 ms; tokio 873,636 with 4.7 ms. Neither backend saturated, and native was level or ahead at every size from 100 to 8,000 tasks. | Closed as a cause of the spawn gap. Timers with socket I/O not isolated. |
| Executor active-task registry | Confirmed, outside spawner | `async-executor` directly, trivial spawn and join 598 ns at six workers, 116 on its static form; nested 2,183 to 584. The Turul layer adds 190 ns on top of the executor (788 native). The ordinary executor's structure alone reproduces it (576 ns); a registry sharded by the first-polling worker costs 151, 139 and 165 ns, and a reclaimable executor that shuts down 123, 142 and 123 ns. | Prototype built, outside production. Using it changes the contract's executor type. |
| Cross-thread allocation and destruction | Not isolated | With an outside spawner the static series rises 113 to 119 ns from one worker to twelve, so it is not dominant there. The rise of the first sharded model on a worker and with four producers was its shard choice. Allocator swaps need new dependencies and were not run. | Defer. |
| Independent worker executors (thread-per-core) | Measured, mixed | Cheap local spawn and wake on one thread; round-robin spawning from outside is 2.9× worse (cause not isolated); random placement without stealing loses the tail. Connection affinity, I/O locality and a full thread-per-core runtime were not modelled. | Not as a replacement. A hybrid with classes is the candidate, unmeasured. |
| Worker-local timers and buffers | Conditional | Waits on the timer result. | Only if profiling points there. |
| Tokio-style local handoff | Measured, large gain | The scheduling path was the second cost. In the prototype executor a queue for each worker, with stealing, brings yields to 386 ns and message pairs to 851 at twelve workers, from 826 and 1,375 on the static executor (plain tokio 258 and 382). No unsafe code was needed. Whether it lowers the HTTP event-stream cost (1.30× tokio's CPU per event on one worker) is untested: the HTTP studies were not run on the connected backend. | Part of the prototype. Fairness and the wake policy are unexamined. |
| Rayon-style work-first execution | Indicated | Two children polled inside the parent cost 793 ns on native; spawned and joined, 2,789. | A usage rule: do not spawn tiny children. No runtime change. |
| Detached task optimisation | Measured, no gain | Dropped handle 779 ns, joined 788 ns on native. | No API change. |
| Custom scheduler (ADR-009) | Deferred | The prototype above is a scheduler of our own, in safe Rust, and no unsafe code was needed for the gains measured. An unsafe exception is not justified by these data. | Decide after the contract question and the Turul layer split. |

## Options ranked

| # | Option | Measured gain | Correctness risk | Complexity and upkeep |
| --- | --- | --- | --- | --- |
| 1 | Replace `async-executor` with a reclaimable executor of our own: one shared queue, a registry with a shard for each worker, shutdown that drops every task | The executor alone at six workers: 600 to 123 ns outside, 593 to 142 on a worker, 589 to 123 with four spawners; one allocation per spawn. | Shutdown, abort, unpolled and detached tasks and the last handle dropping inside a task are tested (each property broken on purpose and caught). The idle-worker protocol has a loom model. The contract's executor type changes. | One small crate of safe Rust and an ADR-002 amendment. Medium. |
| 2 | Protected execution classes: heavy work on its own workers, control and short work on the rest | Short p99 0.1 against 1.0 ms; control p99 0.1 against 0.9 ms at 0.4 | A fixed split starves the heavy class at high load; it needs to borrow idle workers. | Matches the execution classes already in the contract. Medium; needs a design. |
| 3 | Split the Turul layer: handle wrapper, slot mutex, per-poll handle install | 190 ns outside, 256 on a worker, 307 with four producers (24%, 31% and 34% of the native cost at those sites) | Low | The mutex is isolated and removed (four producers: 311 ns with it, 141 without, 126 borrowing; 85 alone); the rest is split: 26 ns for the handle clone, 4 for its install around each poll, 0 for the panic catch, 11 for the join handle and cancellation state. A handle installed once for each worker saves at most 30 ns. Small. |
| 4 | A queue for each worker with stealing (an option of the same executor) | Yields 826 to 386 ns and message pairs 1,375 to 851 at twelve workers; four spawners at twelve workers 830 to 91. Connected to the native backend with the Turul layer, 194, 142 and 125 ns (Turul tokio backend 448, 315, 189; plain tokio 209, 205, 147, in one session). | Stealing and wake policy unexamined; no unsafe code was needed | Medium; decided with option 1. |
| 5 | Pure worker-owned executors as the default | Local spawn flat at about 102 ns; tail latency worse | No balancing: one worker did all the CPU work | Rejected as a replacement. |
| 6 | A detached-task API; allocator swaps; work-first runtime | No measurable gain on these data | New public API | Deferred. |

## Compile-time specialisation

Whether generics or macro-generated code would remove the cost of reaching a backend through the contract (2026-12-23, `benchmarks/runtime-contract/specialisation.tsv`, Apple M5 Max, shared machine). Calling the backend directly is the most either technique can recover, so that gap was measured first.

| Operation | Through the contract | Direct, generic or macro form | Note |
| --- | --- | --- | --- |
| Make, register and drop a sleep (native) | 81 to 84 ns, 1.4 to 1.5 heap blocks | 63 to 75 ns, 0.002 blocks | the compiler folds the three forms into one function body |
| Spawn and join inside a worker, Tokio | 322 ns | 207 ns | `candidate-sites.tsv`; the wrapper's join states, current runtime and second block |
| Spawn and join inside a worker, reference | 790 ns | 616 ns | the same file |
| Echo, saturated, raw `async-io` against the contract's sockets | 240,400 requests/s, 4.63 µs CPU | 231,000, 4.46 µs | 5 runs; no cost visible |

The contract's sleep is a boxed future behind a virtual call. The spawn gaps are mostly what the wrapper does; the share of the virtual call was not separated. The facade's sockets add a match on the backend, which was not measured. A build with one backend carries no code of the other: the `spawn-and-join` example is 672 KB stripped with native alone and 963 KB with both. Compile times are in `facade-compile-times.tsv`.

No specialised design is recommended. What it could remove is some 10 to 20 ns a sleep (two runs; the file holds the second), and `turul-http` now arms one shared timer a connection rather than one a request. A runtime handle generic over its backend would put the backend into every library signature. If the sleep's allocation comes to matter, a timer that can be reset removes it without generics.

## What has been built

| Piece | What it does | Checked by |
| --- | --- | --- |
| Scheduler study | One driver over plain tokio, both Turul backends and `async-executor` (ordinary, static, round-robin, tracked, worker-owned); three spawn sites, six worker counts, phases, completions, shapes, open-loop skew with seven dispatch policies. Replaces the earlier direct-executor workload. | Every join is checked; clippy clean on both builds |
| Reclaimable executor (`crates/turul-rt-executor`) | A work-sharing executor on `async-task` in safe Rust: registry sharded by worker, shutdown, optional per-worker queues and stealable slots. Offered as selectable candidates of the native backend; the reference stays the default. | 14 lifecycle tests in each of two modes, fairness and tick tests, an allocation test; every property broken on purpose and caught |
| Registry, executor and lifecycle studies | Reference counts, one lock held across the spawn, six shard choices with lock contention counted, the executors side by side, and 400 create-and-drop cycles with memory read from the process. | Same driver for every series; results in `registry-summary.tsv`, `executor-summary.tsv`, `lifecycle-summary.tsv` |
| Soak harness, rebuilt | Library and binary; counts failed load tasks and failed disconnects; fails on unreadable memory or a missing load. | 11 negative and positive tests, both backends |
| Concurrency harness, rebuilt | Server and clients in separate processes; one-shot burst workload; full error chains; back-off; quiet-socket wait that rejects contaminated runs; a server that also loads another server. | 10 tests, both backends |
| Independent control (`listen-control`) | Safe-Rust `mio` and `socket2` server and client with no Turul code; probes queue capacity directly. | Capacity probe over backlogs 0 to 4,096 |
| Accept trace | A patch, never applied to the crates, that times each accept. | Applies cleanly; crates unchanged |
| Burst studies | `pairs`, `backlog`, `drain`, `colocation`, `busy`, `sharedbusy`; raw logs of every run kept with the revision. | Contamination handling; an invalid first busy study discarded |
| Gates | Safe-Rust gate now covers the two standalone benchmark crates; harness tests on the native backend and the control's lints are in the gate script. | 25 members and 2 standalone crates pass |
| Proposal | ADR-001 amendment: a core performance milestone that requires a measured advantage over tokio, soak tiers, evidence retention with checksums. | Decided 2026-12-25: tiers and retention adopted, the milestone not |

The corrected connection figures are in `docs/plans/connection-burst-investigation.md` in the `turul-http` repository.

## Decisions needed and what is not done

- **The executor is a set of candidates, not the default.** `turul-rt-native` offers it beside the reference on `async-executor` (`candidates` feature, `TURUL_RT_NATIVE_CANDIDATE`); which one becomes the default, and the deletion of the rest, is decided by the rule in ADR-009 D10 and is yours to approve. The comparison is `docs/plans/scheduler-results.md`; the contract's executor type is ADR-009 D5.
- **The ADR-001 amendment** was decided on 2026-12-25: soak tiers and evidence retention are in ADR-001 (Confirmation), and qualifying core performance before the framework ports was not adopted.

- Not run: allocator swaps (new dependencies), Linux (no host), packet capture and kernel settings (root, not planned), cancellation responsiveness under a burst, a profile of where the Turul layer's time goes.
- Limits: one host; 3 to 12 runs a cell for bursts, 5 to 10 for the microbenchmarks, 3 to 7 for skew; the skew study has run-to-run spread that hides the order of its middle policies; the old and new harnesses differ on the same question (see Spawn and join); the published thread-per-core figures are unreproduced.

## Reproduce

The commands run from the repository root on a quiet machine. The server and load harnesses are in the `turul-http` repository, so the
lines marked `turul-http` run from its root; the result files the document is built from are kept here under the same paths.

```bash
# Spawn and join, completions, shapes, wake, skew (benchmarks/runtime-contract)
RUNS=5 RUNS_SKEW=3 benchmarks/runtime-contract/run_scheduler.sh            # every tier; or name tiers
# turul-http: connection bursts (needs the binaries named in the README there)
benchmarks/listen-control/run.sh pairs|backlog|drain|colocation|busy|sharedbusy
# turul-http: timers, HTTP matrix, tokens, candidates
benchmarks/concurrency/run.sh timers|matrix|token|eventworkers|candidates
benchmarks/concurrency/sample_events.sh BINARY_DIR OUT_DIR   # one macOS stack sample of each server under 1,000 event streams; tops.tsv is kept as events-sample-tops.tsv
# Producer scaling, burst size and executor variants (benchmarks/runtime-contract; the binaries are built as its README says)
python3 benchmarks/runtime-contract/producer_scaling.py producer-scaling.tsv LABEL=BINARY:SERIES ...
SITES=producers2,producers4 PER_PRODUCER=64,128,250,256,257,512,1024 python3 benchmarks/runtime-contract/producer_scaling.py queue-size-sweep.tsv LABEL=BINARY:SERIES ...
python3 benchmarks/runtime-contract/build_variants.py TREE OUT_DIR TARGET_DIR VARIANT...
# This document and the report page
benchmarks/report/render.sh
```

The pruning control (`prune.tsv`) used builds of the harness with `benchmarks/concurrency/no-pruning.patch` applied to a scratch copy, and the
accept trace used `benchmarks/listen-control/accept-trace.patch` of `turul-http` the same way. `turul-http`'s script no longer has the
`prune` study. Neither patch is applied to the crates.

## Raw evidence

Per-run sample files are git-ignored (`benchmarks/runtime-contract/scheduler-samples.tsv`); the summaries and the environment
files (`*.env`: revision, whether the tree was dirty, host settings) are committed. The per-run logs of the connection studies
are in `/Volumes/u01msm2tb/builds/evidence/listen-control/<timestamp>-<study>/` on fig. A durable home for them is a decision for
the maintainer ([ADR-001](../adr/ADR-001-shared-runtime-transport-durable-execution.md), Open questions). The two stack samples are kept in `/Volumes/u01msm2tb/builds/evidence/events-profile/`.

## Wake and lock calls under A2A load

One system trace of each server with call stacks (2.3 to 2.4 s each), 2026-12-24: the `turul-http` `a2a-50k` load (1,000 connections, 4 workers), servers built at `227777f` with `turul-http` `565701a`, tuned Tokio with `event_interval` 7. Calls a second; one trace each, so differences of a tenth mean nothing.

| Calls | Native | Tokio | From |
| --- | --- | --- | --- |
| Worker wake-ups (semaphore on native, condition variable on Tokio) | 10,500 | 8,800 | native: about half the reactor driver summoning a standby worker, the rest the executor queuing work |
| `kevent`, all | 40,700 | 45,600 | mostly the reactor poll; interrupts and timer wake-ups are 7,100 native and 6,700 Tokio |
| `ulock` wait and wake | 12,800 | 4,300 | allocator locks below the application's JSON, header and buffer code; native's was 12,800 and 37,400 in two builds with the same code there |
| Mutex waits | 1,800 | 320 | native: 1,110 on the executor's list of sleeping workers |
| Timers on `async-io`'s thread | 4,700 | none | the thread's own `kevent` and timed waits (3,100), and the workers notifying it (1,550), beside the `mio-few` driver; the `kevent` among them are in the row above |

A socket's next read or write was on another worker for 37.5% of calls on both runtimes, which is what a read and write on one worker and each new request on any of four gives: migration does not tell them apart.

The wake-up change of `wake-one-*.tsv` (a commit on `227777f` that is not in this history) removes the driver's summons, and the executor's own wake-ups take their place (10,500 and 11,200 a second). Over 10 paired runs on `7a86038` with `turul-http` `2f99701` it had no established effect on CPU or p99 (`turul-http` `a584b2b`, `benchmarks/rpc/results/a2a-paired.*`).

In the same runs native against tuned Tokio was level on CPU (1.00 at 50,000 requests a second, 0.99 at 100,000) and not told apart on p99 at 50,000. At 100,000 it is behind: poll p99 1.10 (1.01 to 1.18), and medians of control 254 µs against 81 (3.16 times), poll 570 against 320 (1.61) and stream 520 against 420 (1.23). The traces, taken at 50,000, do not explain that.

The investigation of calls stops here: the one change tried had no effect on the application, and nothing shows that the others cost it. The contention on the sleeping-worker list and the timer thread have not been tried.

## Where a2a-100k waits on Linux (2026-12-24)

`turul-http` found native's default behind Tokio with `event_interval` 7 over HTTP at `a2a-100k` (100,000 requests a second on Linux). This looks for where a ready task waits there. Its binaries were run (`turul-http` `356b3d1`, `turul-rt` `7a86038`; `crates/` is the same at `302e93c`) on a Ryzen 9 9900X (`perf_event_paranoid` 1, `performance` profile), four workers each pinned to a core of CPUs 0 to 3, `oha` 1.17.0 and the cancel client on six other cores, 8 s runs. **These are short single runs, not the paired protocol, so sizes are indicative and nothing here is a result against ADR-001's criteria.** The latencies of the compared runs are in [`linux-a2a-trace-loads.tsv`](../../benchmarks/runtime-contract/linux-a2a-trace-loads.tsv) and each thread's run time, run-queue wait and timeslices over seconds 3 to 7, with those of three earlier runs of each default, in [`linux-a2a-trace-threads.tsv`](../../benchmarks/runtime-contract/linux-a2a-trace-threads.tsv); the context-switch recordings are not kept here. The harness that made them is not in this repository.

Latency in µs, median of five runs and the range, settings alternated in order:

| Server | `stream` p50 | `poll` p50 | `send` p50 | `stream` p99 | `poll` p99 | control p99 |
| --- | --- | --- | --- | --- | --- | --- |
| native default (`mio-few`) | 81 (71 to 105) | 123 (121 to 169) | 143 | 459 | 440 | 342 |
| native, `DRIVER=mio` | 49 (48 to 49) | 99 (95 to 121) | 135 | 352 | 383 | 294 |
| native, `DRIVER=mio-per-worker` | 65 (60 to 73) | 102 (93 to 125) | 152 | 1,283 | 1,248 | 1,218 |
| native, `DRIVER=reactor` | 54 (53 to 56) | 110 (100 to 180) | 144 | 381 | 415 | 359 |
| native, `TURN=adaptive:250` | 116 (65 to 179) | 174 (120 to 202) | 142 | 489 | 450 | 378 |
| native, `CANDIDATE=worker-local` | 76 (59 to 103) | 162 (136 to 199) | 141 | 458 | 429 | 375 |
| Tokio, `event_interval` 7 | 47 (47 to 48) | 74 (74 to 75) | 131 | 441 | 363 | 213 |

Workers used 6.27 s of CPU in 4 s on native's default, 6.32 on `mio` and 6.26 on Tokio. The `TURN` row is noise more than effect: `turul-http` has since run that setting paired, ten runs at this load, and found `poll` a little better (p50 0.86 of the default, 0.76 to 0.98) and nothing else told apart.

The defaults moved between the two series of runs by more than the ranges show: native's `stream` p50 was 88 (67 to 177) in the second, and `mio`'s control p99 340 (287 to 397).

**Where the wake is queued.** In the code `reactor` and `reactor-home` differ only in this: with `reactor-home` what the driving worker wakes is queued on that worker. Six runs each: `stream` p50 54 (52 to 67) against 112 (95 to 148), p99 385 against 474; `poll` p50 111 against 174, p99 408 against 462, where the ranges overlap. It changes more than the queue: `async-io`'s thread ran about 2,950 timeslices a second with `reactor` and 99 with `reactor-home`, so who drives moves too, and a task on the shared queue also wakes a worker. The pair is also on `async-io`'s reactor, not the one `mio` and `mio-few` use. `mio-few` queues on the driver too, and summons another at once only when a turn woke two or more tasks or the driver had itself been summoned, leaving the rest to its watcher; `mio` queues on the shared queue and always summons. The inference is that much of the `stream` gap, and part of `poll`, is a ready task waiting on the driving worker's queue behind that worker's other work. It is an inference: time in a queue was not measured, which needs timestamps in the executor, and `mio` differs from `mio-few` in the summons and the watcher as well as in placement.

| Other places a task could wait | Seen |
| --- | --- |
| A sleeping worker's wake-up | a pinned worker waited for its CPU well under 1 µs a timeslice on both runtimes, less on Tokio. The time from a wake being sent to the thread becoming runnable, processor sleep states included, needs kernel tracing and was not seen then; traced since, below |
| Sockets with no worker in `epoll_wait` while one is parked | 9.1% of the time on native's default, 6.1% on Tokio, 4.6% on `mio`; one 4 s recording of context switches each, native's with 32 lost chunks. A driver that has woken and not yet returned to wait counts too. It may add to the gap and does not account for it |
| A lock, native's list of sleeping workers among them | contended `std` mutex waits, which lock not identified: 82 a second on native, 56 on `mio`, 15 on Tokio; waits in the allocator about 610 on native and 750 on Tokio. Spinning is not seen this way |
| `async-io`'s timer thread and the reactor watcher | they share CPUs 0 to 3 with the workers, wake about 2,100 and 920 times a second and wait 34 to 41 µs a timeslice for a CPU. `mio` keeps the timer thread and closes most of the `stream` gap |

**Not explained:** control p99 (`mio` 294 against Tokio's 213 in the first series) and about 25 µs of `poll` p50.

**The wake itself, traced since (2026-12-25).** `perf sched record` over seconds 3 to 7, three runs of each server, built at `turul-rt` `891b9e2` and `turul-http` `1c0eff6` (`perf_event_paranoid` -1; otherwise as above). Tokio here ran at its default `event_interval`, not 7: the binary was built without the `tuning` feature. Times from a wake being sent to the thread running are in [`linux-a2a-trace-wakes.tsv`](../../benchmarks/runtime-contract/linux-a2a-trace-wakes.tsv), where `idle` and `busy` say what the CPU the thread last ran on was doing. A worker woken on an idle CPU ran 1.5 µs later at the median and 3.5 to 3.8 µs at p99, on both runtimes. So waking a sleeping processor does not explain a gap of tens of microseconds at the median; the tail is not ruled out by these figures. A worker's `busy` rows are mostly the worker itself still going to sleep. Native's two other threads do wait when the CPU they last ran on is busy: the `async-io` thread 24 to 25 µs at the median and about 1 ms at p99, the watcher about 4 µs and 0.8 to 0.9 ms; what that costs a request was not measured. Untraced runs of the same revisions with Tokio built to take `event_interval` 7, three each, showed the gap ([`linux-a2a-trace-rerun.tsv`](../../benchmarks/runtime-contract/linux-a2a-trace-rerun.tsv)): `stream` p50 76 to 104 µs on native against 48, `poll` 127 to 182 against 73 to 78.

Nothing in the crates or a default changed. Next, in order: `turul-http` measures `DRIVER=mio` in its paired protocol, light load included, since `mio-few` was chosen for processor time there (ADR-009); and, for the maintainer to approve, a variant of `mio-few` in which the driver keeps the first task a turn wakes and puts the rest on the shared queue.

## Where a short request waits beside computing that yields (2026-12-25)

A diagnostic with no verdict, on `oats` with one worker to a core: why native's p50 beside fixed computing that yields
(`20000:10000,0,0,15`, about three of four workers) is several times that of Tokio with `event_interval` 3. A clone at
278dcaa, with instrumentation that is not in this repository, stamped each request with the wall-clock time it was due, noted in the
server's connection task when its waker was woken and when it was next polled, and counted the computing slices that the
polling thread ran in between. 3 runs a series. For the default, 50 µs turns and Tokio, the instrumented client p50 is
within 8 µs of uninstrumented builds ([`linux-waits-traced-client.tsv`](../../benchmarks/runtime-contract/linux-waits-traced-client.tsv)).
Short requests that were woken, medians (3 to 10% of requests were already buffered, had no wake and are left out)
([`linux-waits-traced.tsv`](../../benchmarks/runtime-contract/linux-waits-traced.tsv)):

| Series | due to polled, µs | before the wake | wake to poll | 0 slices ahead | 1 | 2 or more |
| --- | --- | --- | --- | --- | --- | --- |
| native default (1 ms turns) | 407 | 109 | 177 | 34% | 36% | 30% |
| `adaptive:50` | 153 | 16 | 125 | 30% | 36% | 34% |
| `worker-local-slots`, 1 ms | 387 | 110 | 149 | 41% | 30% | 30% |
| `worker-local-slots`, 50 µs | 37 | 15 | 0.6 | 62% | 23% | 15% |
| Tokio, `event_interval` 3 | 31 | 25 | 0.2 | 66% | 14% | 20% |

(Each median is taken on its own, so the two parts do not add to the whole.)

- **The admission rule is not the cause.** The task of the shared queue that goes ahead of a yielded one was admitted
  **no times** in any native series: nothing waits there in this mix.
- **A woken request waits on the queue of the worker that woke it, behind computations that yielded.** 97% of the
  default's woken short requests were taken from the polling worker's own queue, about two thirds of them after at least one
  100 µs slice. Tokio's median request has no slice ahead.
- **With 1 ms turns there is a second wait**, before the wake: a median 109 µs, which includes the load's
  lateness and the loopback; that it is mostly time in which no thread looks at the sockets is inferred.
  50 µs turns take it to 16 µs, below Tokio's 25, and leave the queue wait at 125 µs.
- **Of the four settings tried, only the last reaches Tokio.** `worker-local-slots` keeps one freshly woken task in a
  slot, taken ahead of the queue on three turns in four; it also wakes more freely than `worker-local-handoff`, and at
  50 µs the two differences were not separated. With 50 µs turns the client p50 is 70 µs for short and 49 for control
  requests against 64 and 43 for Tokio, and uninstrumented 69 and 49 against 63 and 43, p99 about level (927 and 889
  against 927 and 914; [`linux-waits-check-mixed.tsv`](../../benchmarks/runtime-contract/linux-waits-check-mixed.tsv)).
  At 1 ms turns the slot changes little; it holds one task, and a look then finds many (inferred, not counted).
- **That setting is not eligible as it is.** In echo it takes 1.33 and 1.29 times the default's CPU a request at 50,000
  and 100,000 a second ([`linux-waits-check-cpu.tsv`](../../benchmarks/runtime-contract/linux-waits-check-cpu.tsv)), as
  `worker-local-slots` did at 1 ms (one of the three runs at 100,000 was 1.16). `worker-local` with elapsed 250 µs
  turns, which has no slot and the same wake-up rule, costs the same in echo (`linux-screen-cpu.tsv`), so the rule is
  the likely source. On the cancellable mix its short and control p99 are 218 and 210 µs against 300 and
  257 for Tokio, cancel p99 374 against 438, CPU a request 1.02 of Tokio's.

**A change this suggests, not made and not measured:** in `worker-local-handoff`, run a task woken from outside before
the tasks that yielded on that worker's queue, keeping its wake-up rule, together with a short turn. Both the latency and
the echo CPU of that are inferences, and order among yielded and woken tasks would need a bound so that computations are
not held back.

**Over HTTP, `a2a-50k`** (the `turul-http` server at 356b3d1 on turul-rt 7a86038; 3 runs;
[`linux-waits-a2a.tsv`](../../benchmarks/runtime-contract/linux-waits-a2a.tsv),
[`linux-waits-a2a-polls.tsv`](../../benchmarks/runtime-contract/linux-waits-a2a-polls.tsv)). `ceiling.py agent`,
`CONTROL_RATE=500 DURATION=8 WARM=2 RATES=50000`, server on 0-3, load on the other die; servers
`default:default`, `default:default,TURN=adaptive:50`,
`default:default,CANDIDATE=worker-local-slots,TURN=adaptive:50` and `tokio:default,EVENT_INTERVAL=3`.

- In a clone instrumented in the executor, from wake to poll is p50 6 to 7 µs and p99 113 to 174 µs, over the polls
  that follow a wake; the wait from spawn to first poll and a poll after a yield are not timed. Tokio was not traced, so
  this neither places nor rules out the gap to it, at the median or the p99.
- Uninstrumented, default native against Tokio: poll p50 49 and 46 µs, control p99 136 (100 to 264 by run) and 88
  (72 to 95), 1.19 and 1.18 cores.
- The slot with 50 µs turns did not improve client latency: uninstrumented, poll p99 342 against 188 for the default,
  three runs that range widely. 50 µs turns without the slot were run over HTTP only instrumented, and showed no gain.

Limits: 3 runs and no intervals. The instrumentation adds an allocation a poll, and over HTTP about 5% of CPU. For the
2 to 5% of traced requests that another worker stole, the slices counted are the thief's. Over HTTP the wait before a
wake was not measured and nothing was traced per request. Computing that never yields was not traced.

## Sharing what a driver wakes, and short turns, over HTTP (2026-12-25)

The variant proposed above was built as `DRIVER=mio-few-share` on the branch `driver-shares-woken` (`e5e66ee`) and measured in `turul-http` (10 rounds; `linux-share-*` and the last section of its `performance.md`, at `482e6f7`). It was merged on 2026-12-26 as a driver to choose ([`policy-inventory.md`](policy-inventory.md)). Against the native default it took 8 to 9 per cent off A2A `poll` p99 and 14 to 19 per cent off stream p99, showed no difference in control p99, barely moved the combined p50, and raised A2A delivery p99 to 1.49 times at 100,000 a second. `worker-local-slots` with turns of 7 tasks matched Tokio with `event_interval` 7 on combined control p50 at 100,000 (1.03 times), had a lower combined control p99 (0.15 times) and nothing over on long MCP calls, and roughly doubled A2A `poll` p99. No setting passes, and no default changed.

## Where short turns lose A2A p99 (2026-12-25)

A probe on the server only, `a2a-live-100k` under `oha`, 5 rounds, at `turul-rt` `8a651bd` and `turul-http` `482e6f7`, raw files as in [`linux-queue-wait-archive.tsv`](../../benchmarks/runtime-contract/linux-queue-wait-archive.tsv). The rise in p99 shows with the probe in. In order native default, 7-task turns, `worker-local-slots` with 7-task turns, Tokio with `event_interval` 7:

- polls woken by a busy worker's look at its reactor: 3, 64, 65 and 79 per cent; of the slowest 1 per cent of waits, 13, 89, 87 and 97;
- wake to poll, p99: 300, 491, 546 and 359 µs; for wakes from a busy look 776, 587, 691 and 372;
- tasks polled between wake and poll in the slowest 1 per cent, median: 55, 108, 117 and 81.

The time is after the wake and not before it. So the likely cause, inferred and not shown, is that with short turns most wakes come from a busy look and wait behind a long queue on that worker, where Tokio's wait less. Counters of wake-ups, steals, context switches and migrations did not account for it ([`linux-short-turns-archive.tsv`](../../benchmarks/runtime-contract/linux-short-turns-archive.tsv)). `mio-few-share` did not remove it: with 7-task turns the screen put it only slightly ahead (A2A p99 1.88 times Tokio's against 1.99, geometric mean).


## Stealing half a queue (2026-12-25)

Built as `TURUL_RT_NATIVE_STEAL=half` (at most 32 tasks) at `65353e8`, and compared with stealing one, over HTTP at `turul-http` `482e6f7`, 6 rounds, with 7-task turns. **These runs put no CPU mask on server or load**, unlike the day's earlier ones, so figures do not compare across. Files: [`traces/steal-half`](../../benchmarks/runtime-contract/traces/steal-half).

It fails the bar fixed beforehand (lower A2A `poll` and `send` p99 at 100,000 a second by more than the spread between runs, no MCP p50 or p99 above 1.05 times):

- `a2a-live-100k` p99, half against one, paired: hand-off `poll` 0.91 and `send` 0.95, lower in every round but within the range across rounds; `worker-local-slots` 0.98 and 0.98.
- MCP is worse in places: hand-off `mcp-long-30k` p99 up to 1.09, `mcp-long-60k` p50 control 1.27; better in others (60,000 a second p99 0.80 to 0.87).
- Steals fell from 556,000 to 209,000 a run and moved four tasks each, but the queue depth a task joined barely changed (mean 17.3 to 17.1), and the instrumented runs did not reproduce the gain.

Without the mask the rise in `poll` p99 that short turns showed did not appear (416 µs with hand-off and 396 with slots, against 440 for the default); `send` still rose with hand-off (478 against 430). So the placement is part of that finding, and runs name it.

Stealing half did not meet that bar. Since 2026-12-26 it is on `main` behind a setting that is off unless chosen, with one difference from the code measured here: a steal that moves tasks now wakes a worker, because a worker going to sleep could miss a moved task ([`policy-inventory.md`](policy-inventory.md)).

## Bounding what a busy look takes (2026-12-25)

Built as `TURUL_RT_NATIVE_BUSY_EVENTS` at `aab89a6`; since merged as an off-by-default setting, with a switch for the wake. A full bounded look also wakes a standby worker. Screen over HTTP (`turul-http` `35c34c9`, `linux-busy-*`): 8 rounds, the server held to CPUs 0-3, hand-off, 7-task turns. With a bound of 32 against none, `a2a-live-100k` p99: `poll` 0.70 (95% interval 0.62 to 0.80), control 0.67 (0.60 to 0.74), `send` 0.74. Against Tokio with `event_interval` 7 that leaves `poll` at 1.15 and control at 1.52, from 1.63 and 2.27. A bound of 8 with the wake switched off by `SUMMON=never` was worse than none, which does not separate the bound from the wake, since that setting changes more than the one wake.

**The screen's rule was not met.** It required combined and MCP ratios within 1.05 as measured; some were above, all with intervals taking in the limit and none failing. The fresh validation was run nevertheless, and this is that exception.

Held-stream delivery is timed from the send, so it leaves out how late the event was sent. On `combined-100k` delivery p99 was 876 µs against Tokio's 23, while send lateness p99 was 2.4 ms against 7.6: the delivery figure alone does not show which server's events arrive later. End-to-end lateness per event is still to be calculated.

**Validation** (`turul-http` `de80308`, `linux-busy-validate-*`, 10 paired rounds, both placements). Bound of 32 against none, `a2a-live-100k` p99:

| Scheduler, placement | `poll` | Control |
| --- | --- | --- |
| hand-off, CPU mask | 0.67 (0.56 to 0.79) | 0.61 (0.52 to 0.73) |
| slots, CPU mask | 0.63 (0.52 to 0.75) | 0.98 (0.82 to 1.16) |
| hand-off, pinned | 1.01 (0.92 to 1.10) | 1.14 (1.03 to 1.26) |
| slots, pinned | 0.86 (0.79 to 0.94) | 1.02 (0.91 to 1.14) |

The gain is mostly under the mask. There, hand-off with short turns and no bound has a `poll` p99 of 576 µs, above the default's 448; pinned it is 338, below the default's 405. So the rise that short turns brought to A2A p99 is largely a matter of placement. No setting passes against Tokio with `event_interval` 7. The nearest is slots with the bound, pinned, failing on A2A control p99 (1.25) and stream p99 (1.20) and on combined delivery p99 (1.24).

**The bound and the wake** (`linux-wake-*`, hand-off, `8ecbd84`). Under the mask, the bound without the wake showed no gain over no bound (`poll` p99 0.93, control 0.92, both intervals taking in 1), and against the bound with the wake it was 1.37 and 1.68 times. So the gain needs the wake that a full look sends; the bound alone, which is also what triggers that wake, was not shown to help. A wake on a large batch without a bound was not built. Pinned (6 rounds) the three arms did not differ on these.

**Held events end to end** (due to read, per event): p50 0.06 ms against Tokio's 0.85 on A2A and 0.12 against 0.79 on combined, in both placements; combined p99 0.24 times Tokio's under the mask (2.6 ms against 11.3), and not shown pinned. The delivery figure the criteria use is timed from the send and puts native behind.

## Why the CPU mask differs from a CPU each (2026-12-25)

`a2a-live-100k`, 12 rounds, `turul-rt` `a6b20ef` beside `turul-http` `de80308`; raw samples as in [`linux-placement-archive.tsv`](../../benchmarks/runtime-contract/linux-placement-archive.tsv), report and scripts in [`traces/placement`](../../benchmarks/runtime-contract/traces/placement). `poll` p99 in µs, mask / a CPU a worker / no mask: hand-off with 7-task turns 572 / 346 / 433, with a bound of 32 on busy looks 381 / 320 / 395, Tokio with `event_interval` 7 324 / 301 / 346.

Measured, without the bound: under the mask two runnable workers share a CPU in 4.5% of samples, nearly always while another of the four has no runnable server thread; the workers wait 44 ms a second to run against 2.3 with a CPU each, and migrate 1,750 times a second. Tokio under the same mask shares in 0.4% and migrates 140 times a second. The bound barely changes how often sharing happens (3.3%) but cuts how long it lasts: of shared pairs, 4.5% were still shared 2 ms later against 15.1%, on counts of a few hundred.

Inferred, not shown: the kernel leaves two workers on one CPU, and the one waiting holds its queue and whatever its look took, which the bound keeps small. Pinning removes migration together with sharing, so the two are not separated, and why native's workers move twelve times as often as Tokio's is not established. The `no mask` runs put the load on the server's CPUs too, so they do not test this.

By setting, same load and mask, 12 rounds ([`traces/stacking`](../../benchmarks/runtime-contract/traces/stacking), raw samples in `linux-stacking-archive.tsv`), in order as is / watcher period 100 ms / no second wake-up / shared `mio` / `reactor` / Tokio: worker migrations a second 1,680 / 1,561 / 1,765 / 1,859 / 1,230 / 140; samples with two runnable workers on one CPU 4.0 / 4.0 / 4.9 / 7.0 / 7.1 / 0.4 per cent; `poll` p99 484 / 637 / 693 / 1,167 / 1,204 / 318 µs. So the watcher is not what stacks the workers, and no existing setting brings native near Tokio. Which thread's wakes move workers, and the part the `async-io` thread plays, are in the next section.

## Which wakes move workers under the CPU mask (2026-12-26)

A trace of scheduler wake, migration and switch events on the same load, mask and revisions: hand-off with 7-task turns as it is, against Tokio with `event_interval` 7, 4 runs of 3 s each. Report and scripts in [`traces/sched-trace`](../../benchmarks/runtime-contract/traces/sched-trace), raw trace as in [`linux-sched-trace-archive.tsv`](../../benchmarks/runtime-contract/linux-sched-trace-archive.tsv).

Native's workers moved 1,657 times a second against Tokio's 190.

| Native's moves by cause | Share | Tokio's share |
| --- | --- | --- |
| Another worker's wake | 56% | 58% |
| The kernel's stopper thread moving a running worker, consistent with load balancing | 25% | 36% |
| A wake by the `async-io` timer thread | 14% | none (it has no such thread) |
| The load generator's wake, and other | 5% | 6% |

Per wake, another worker's moves the woken worker 5.0% of the time in native and 0.6% in Tokio, at a similar rate of wakes (22,300 and 19,600 a second, all sources). That is where most of the excess is. An `async-io` wake moves a worker 18.6% of the time; its direct moves are about 240 a second of an excess of about 1,470. Three quarters of the time two workers share a CPU, in both, the episode began with another worker's wake that left the woken worker on its previous CPU, which was busy. A move within 50 µs of a wake, by the waking thread, counts as that wake's.

Not shown: why native's wakes move workers so much more readily; whether `async-io`, which also preempts workers (38% of 792 preemptions a second), causes other moves indirectly; who asks the stopper to run. So moving timers into the reactor is not shown to close the gap, and no change is proposed from this trace.

### The conditions at the wake

The same trace, read again with no new capture: each wake of a server worker by another, binned by whether the worker's previous CPU was busy, how long it had slept and whether one of the four CPUs was idle. The rule was fixed beforehand: if Tokio's moves, reweighted to native's mix of bins, leave less than half the gap, the conditions explain it. Report, script and tables in [`traces/sched-wake`](../../benchmarks/runtime-contract/traces/sched-wake).

| | Native | Tokio |
| --- | --- | --- |
| Worker wakes that move the worker | 5.03% | 0.65% |
| Worker wakes that find the previous CPU busy | 7.1% (5.4 to 8.0 by run) | 0.7% (0.46 to 1.44) |

On the bins both fill (98.6% of native's wakes) the gap is 4.34 points, and -0.02 after reweighting: given the same conditions the kernel moves a woken worker alike in both. Native meets the condition that moves it about ten times as often. Of the 5.03 points, 2.93 are wakes where the thread on the previous CPU is the waker itself, 1.63 where it is another worker, 0.17 `async-io` and 0.03 the watcher. Wake-to-run delay does not differ.

So by the rule the next thing to examine is when native wakes a worker and which one, not the kernel's placement. That the moves are a symptom of where native's threads are when it wakes is an inference: a busy previous CPU is the kernel's own input to placement, so its explaining the moves is expected, and it may itself be fed by earlier moves, a loop this trace does not separate. Nothing is changed.

**How a CPU comes to be busy (2026-12-26, the same trace again).** Two explanations did not hold. Workers waking each other back and forth: where the waker holds the woken worker's previous CPU, it had last been woken by that worker in 5.2% of cases, under the 11.5% of all native wakes. Native passing on more wakes at once: 34.1% of its wakes are sent within 10 µs of the waker waking, against Tokio's 33.4%, though within 50 µs native sends more (55.7% against 48.9%). The difference is concentrated in the quick ones, which find the previous CPU busy 11.9% of the time against 1.5% and make 3.09 of the 4.16 points between the runtimes among wakes both busy and moved. No single route puts one worker on another's CPU: native has 5.7 to 10.2 times as many of each. Busy CPUs with no worker running there are 1.95 points of native's wakes and 0.04 of Tokio's. No mechanism is named and nothing was changed. Figures, scripts and limits: [`traces/sched-chain`](../../benchmarks/runtime-contract/traces/sched-chain).

## Message passing on Linux (2026-12-26)

Rows in [`linux-messages.tsv`](../../benchmarks/runtime-contract/linux-messages.tsv) and [`linux-messages-pingpong.tsv`](../../benchmarks/runtime-contract/linux-messages-pingpong.tsv), measured at `0f0518e` (plain Tokio built at `e8610b8`, its harness not compiling at the later revision; since fixed), 5 processes each, held to one core die (6 cores, so 12 workers share them as SMT siblings). The native schedulers are as the harness compares them, not native's defaults: the `reactor` driver, 200-task turns. Nanoseconds a message, medians; lower is better.

| Channel, workers, pairs | Plain Tokio | Turul on Tokio | `handoff` | `watched` | `slots` |
| --- | --- | --- | --- | --- | --- |
| slot, 4, 1 | 100 | 111 | 223 | 104 | 195 |
| slot, 4, 8 | 21 | 25 | 42 | 37 | 49 |
| slot, 4, 64 | 18 | 22 | 34 | 34 | 41 |
| slot, 12, 1 | 101 | 113 | 217 | 104 | 213 |
| slot, 12, 8 | 13 | 18 | 32 | 18 | 43 |
| slot, 12, 64 | 8.1 | 9.9 | 15 | 15 | 22 |
| async-channel, 4, 1 | 230 | 243 | 298 | 202 | 335 |
| async-channel, 4, 8 | 51 | 54 | 65 | 63 | 79 |
| async-channel, 4, 64 | 44 | 46 | 58 | 59 | 68 |
| async-channel, 12, 1 | 236 | 250 | 293 | 202 | 333 |
| async-channel, 12, 8 | 32 | 34 | 46 | 36 | 51 |
| async-channel, 12, 64 | 20 | 21 | 25 | 25 | 30 |
| spawned pair, 4, per task | 609 | 904 | 778 | 724 | 776 |
| spawned pair, 12, per task | 550 | 991 | 623 | 599 | 605 |

- With one pair, `watched` keeps both tasks on one worker (no moves, about no wake-ups): level with plain Tokio on the hand-written `slot` channel and lower on `async-channel` (202 against 230 and 237 ns), at about half `handoff`'s time on `slot`. `handoff` wakes another worker on roughly one message in two to three, and `slots` is as slow.
- With 8 or 64 pairs every native scheduler is slower than plain Tokio, `watched` included, with almost no wake-ups: the difference there is not cross-worker wake-ups; it is profiled below.
- Turul on Tokio takes 1.04 to 1.21 times plain Tokio a message in all cells but one (1.35), and 1.48 and 1.80 times for a spawned pair, which is the layer's cost on spawning and joining.

**Profiled with 8 and 64 pairs (2026-12-26).** The same binaries (`0f0518e`), 12 workers, the `slot` channel, one 3 s run each under `perf stat`: single runs with no spread. Counts cover the whole process over its messages, start-up and warm-up included, so read them as sizes. The table is from those runs; the shares of misses by function, below, are from separate runs sampled on cache misses (8 pairs `handoff`, 64 pairs `watched` and plain Tokio); the raw samples are kept outside the repository (archive `message-profile-2026-12-26-90d94487….tar.zst`).

| Pairs | Scheduler | ns a message | moves a message | instructions | cycles | cache misses |
| --- | --- | --- | --- | --- | --- | --- |
| 8 | plain Tokio | 12.7 | 0.017 | 663 | 513 | 0.82 |
| 8 | `handoff` | 31.7 | 0.61 | 1,213 | 1,692 | 16.7 |
| 8 | `watched` | 17.7 | 0.0005 | 981 | 653 | 0.43 |
| 64 | plain Tokio | 7.8 | 0.002 | 618 | 461 | 0.18 |
| 64 | `handoff` | 14.7 | 0.013 | 945 | 869 | 1.87 |
| 64 | `watched` | 14.5 | 0.001 | 966 | 864 | 1.52 |

- **With 8 pairs, `handoff` keeps moving tasks.** 0.61 moves a message, and 35% of its sampled cache misses are in taking a task from a run queue. Sleeping workers being woken does not account for it: it sends only 0.014 wake-ups a message. The likely route, not shown, is workers that are already awake and searching taking the tasks. `watched` hardly moves them.
- **With the tasks staying put, native's path is still longer.** About 950 to 980 instructions a message against 620 to 660 (`watched` at 8 pairs, both at 64), and at 64 pairs eight to ten times plain Tokio's cache misses. For `watched` at 64 pairs the largest single share of them, 30%, is in the run queue's `push`; `handoff` was not sampled there. Plain Tokio can run a woken partner from its next-task slot without its queue, for a few polls in a row. Not yet broken down: how much of the extra path is the `turul-rt` task wrapper (Turul on Tokio took 1.22 times plain Tokio's time at 64 pairs and 1.35 at 8, in the table of medians above) and how much the executor, or why the queue misses when nothing moves. That needs a build with debug information and call graphs.
- No code was changed. This is a message-passing benchmark: it says nothing by itself about A2A or MCP.

## The spawn path on the Tokio backend (2026-12-26)

The binaries of the message runs (`0f0518e`), `sched/…/inside/immediate/trivial`, 6 workers on one core die, Linux, one run each under `perf stat` and one sampled: single runs, so sizes only. Raw samples are kept outside the repository.

| Per task | plain Tokio | Turul on Tokio |
| --- | --- | --- |
| spawn | 137 ns | 593 ns |
| join | 76 ns | 61 ns |

- The whole process took 2.7 times the instructions and 4.3 times the cache misses of plain Tokio's.
- The extra time is in spawning. Of Turul's samples 49% are unresolved kernel addresses and 25% are in the C library, much of it allocating and freeing; plain Tokio's are 24% and 15%.
- A wrapped spawn allocates three times: the record the handle shares, the boxed task and Tokio's own task (`task::new`, then `tokio::spawn`). Plain Tokio allocates once. That the two extra allocations are most of the cost is the likely reading, not yet shown by removing one.
- These times are not those of the macOS table under Compile-time specialisation (322 against 207 ns).

**The allocator decides much of what those allocations cost (2026-12-26).** A wrapped spawn makes two allocations more than plain Tokio's. On Linux with glibc, adding the box or the record alone to plain Tokio's spawn takes it from 125 to about 320 ns, and both to 463: 338 ns of the harness's 465 ns gap (614 against 149). With jemalloc the gap is 74 ns (183 against 109). That glibc's cost comes from freeing on other threads is an inference, not isolated, and what makes up the rest of the gap under either allocator is not known. Figures, program and limits: [`traces/spawn-alloc`](../../benchmarks/runtime-contract/traces/spawn-alloc).

**Compile-time specialisation of the spawn path (asked for 2026-12-26).** `RuntimeHandle::spawn` is already generic over the future; what is erased is the backend (`Arc<dyn Backend>`), and libraries spawn through that handle without knowing which backend runs. Core may not name Tokio, so neither a macro nor a feature can hand Tokio a library's concrete future. A separate path for application code that knows it runs on Tokio is not ruled out: Tokio's own handle carries result, abort and panic in its one allocation, so such a path could come near plain Tokio, but it would leave the backend-independent API. Nothing was built. Not measured: binary size, compile time. Both were measured on 2026-12-28, with the recommendation not to build a concrete path: [`traces/spawn-paths`](../../benchmarks/runtime-contract/traces/spawn-paths/README.md).

**Fewer allocations without specialising.** `async-task`, already an optional dependency of core and the route ADR-013 describes for an executor's task record, puts state, future and output in one allocation, which safe code can use: core would hand each runnable to the backend, and Tokio would run it in a task of its own. A task that never waits would then allocate twice where it now allocates three times. But every later wake would spawn a Tokio task, and Tokio would no longer hold a waiting task, so shutdown would need a registry of its own to drop it and report it cancelled. Keeping one Tokio task for its life needs a shared slot, which is another allocation. No crate in `Cargo.lock` that was looked at offers a stable safe lock that keeps its content pinned, which would be the other way.

**A message on one worker, and the wrapper's waker (2026-12-26).** With one worker no task can move, and a message costs 71 ns and 620 instructions on plain Tokio, 81 and 772 on Turul on Tokio, and 106 to 110 ns and 954 to 973 on native. On native the run queue's `push` and `pop` took 31% to 32% of instruction samples, the largest cost found; nothing in native was changed. On Tokio the wrapper registered the task's abort waker again on every poll; it now registers only a waker that differs from the last, and on the Linux machine a message went from 81.1 to 73.0 ns with spawn unchanged. Figures and limits: [`traces/message-path`](../../benchmarks/runtime-contract/traces/message-path/report.md). This is a message benchmark and says nothing by itself about A2A or MCP.

## Why a connection used again soon waits longer (2026-12-28)

Past capacity, reading a request body makes hyper wake the connection's own task, which then queues behind everything on
its worker, so a connection that sends again within a few milliseconds waits with it: on both backends, longer on
native. No connection is starved and no runtime defect was found. Polling the connection again at once helps native's
defaults and `SUMMON=any` and hurts the arrangements that had served idle connections fastest, so it is not adopted.
[Report](../../benchmarks/runtime-contract/traces/busy-connection-waits/README.md).

## Where a request's CPU goes (2026-12-28)

The runtime's own code and the kernel work of sleeping and waking are 12% of native's CPU on `a2a-live` and 4% on
`mcp-long`. Run queues are under 1%, so native's extra instructions a message are not worth optimising for these
workloads. With a runtime that cost nothing, native would use 10% and 3% less CPU than default Tokio, so the framework
gate's 15% cannot come from the runtime here. Native's 2.6% more on `a2a-live` is in its reactor and wake-ups.
[Report](../../benchmarks/runtime-contract/traces/cpu-attribution/README.md).

## What Tokio's next-task slot does that native's does not (2026-12-28)

Read from the code, not measured. Tokio 1.55 keeps the task a running task wakes in a slot no other worker can take,
wakes nobody when the slot was empty, and runs from it at most three times in a row. Native's default has no slot and
asks for a sleeping worker at every local push; `worker-local-slots` has a slot that any worker may take, and asks at
every push into it too. A slot no other worker could see was built and measured (above, "Padding, batched stealing and
a last-in-first-out slot"): yields and message pairs went from 384 and 866 ns to 255 and 582. It was rejected because a
task left in it behind a long poll waits while another worker is idle, which the fairness test forbids
(`crates/turul-rt-executor/tests/fairness.rs`) and Tokio's slot does not promise either.

**The echo CPU cost of `worker-local-slots` is not shown to be the slot's.** That scheduler also keeps the free wake
rule. `worker-local`, which has that rule and no slot, takes 1.33 and 1.29 times the default's echo CPU against the slot
scheduler's 1.32 and 1.28, with context switches doubled in both
([screen](../../benchmarks/runtime-contract/README.md), `linux-screen-cpu.tsv`; its `worker-local` rows also had 250 µs
turns, which alone on the default cost nothing). An independent review pointed out the confusion; the experiments that
separate the two are ADR-009 D13. **Separated (2026-12-28,
[`traces/next-task`](../../benchmarks/runtime-contract/traces/next-task/README.md)):** the wake rule costs the CPU, the slot
almost none. A slot that the newest task takes also lowers A2A `control` p99 by about a fifth with short turns, private
or shared, in a five-round screen not yet confirmed; cancellation p99 in that screen is too noisy to call (1.09 and 1.12,
intervals from 0.4 to 3).

So native is compared with Tokio while holding a stricter guarantee. Whether that accounts for the extra context
switches, the parking and waking CPU ([where a request's CPU goes](../../benchmarks/runtime-contract/traces/cpu-attribution/README.md))
or any of the A2A tail is not known: the hidden slot was never run over HTTP.

## Defect: the agent loads never streamed (found 2026-12-28)

Found by the `turul-http` side and checked here against its source (`6356f2b`): its benchmark server registers `stream`
and `stall` as streaming methods, and the `stream` and `progress` loads of the `agent` shapes post `echo` to the
streaming path, so each got one event carrying a method-not-found error with status 200, counted as a success. So since
`turul-http` `ea24dac` (2026-12-23):

- every `stream` and `progress` figure from the `a2a`, `a2a-live`, `mcp-long` and `combined` loads is withdrawn,
  wherever it is quoted, and no claim about streaming responses rests on them;
- CPU a request and capacity on those loads are of a mix without multi-frame streaming, and will differ once it is fixed;
- held events from the `live` load, the `ticks` load and the runtime harness are unaffected;
- the named-profile verdicts on which loads meet every limit are the same with those measures left out.

The loads are being fixed in `turul-http`; runs that are to say anything about these shapes wait for it.

**Every other result from these loads is provisional** (the maintainer's instruction, after Codex confirmed the defect):
the advantages, those on `control` requests of the MCP and A2A shapes included, as much as the failures. They are kept
as recorded. A row of a later campaign says what it ran, and the scorer refuses one that does not
([ADR-001](../adr/ADR-001-shared-runtime-transport-durable-execution.md), Confirmation). Further scheduler experiments
wait for a confirmed workload.
