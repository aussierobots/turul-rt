# Turul runtime performance investigation

Status: **Findings for the maintainer; no production change made.** Date: 2026-12-21. Branch `m1/runtime-contract`, host fig (Apple M5 Max,
18 cores, macOS aarch64; Linux unmeasured). The connection results are in
[`connection-burst-investigation.md`](connection-burst-investigation.md); this document covers the whole investigation. The studies' figures are computed by
`benchmarks/report` from the kept `.tsv` files and rewritten whenever the studies are rerun; the first harness's figures and Gióng's own report are quoted and say so.

Why the native backend trails tokio on spawn and join, whether it fails more under connection bursts, and which architecture is worth building. Thirteen hypotheses, the controlled experiments run on each, and a ranked list of options.

Diagnosis done for spawn and join, connection bursts, timers and HTTP workloads; what makes native costlier per event on open streams is still open. A prototype executor in safe Rust, outside production, is measured against async-executor. No production crate has changed since the frozen baseline. The work is merged to main; no production crate uses the executor. Every figure from these studies is computed by a script from the kept result files; the first harness's figures and Gióng's own report are quoted and say so.

## What the measurements say

- **The lock around the executor's task registry is the largest cost of native's spawn and completion.** `async-executor` keeps every live task in one mutex-guarded registry, taken on every spawn and every completion, and holds the lock across the push to the run queue and the wake-up of a sleeping worker. With six workers and a spawner outside the runtime a trivial task costs 788 ns on the Turul native backend, 598 ns on `async-executor` directly, 116 ns on its static form (no registry, no shared reference count, and no way to shut down) and 211 ns on plain tokio. The spawn call is where the time goes: 740 of the 788 ns. Tasks that spawn and join two children cost 2,789 ns on native, 2,183 on `async-executor` directly and 584 on the static form (tokio 388). *(high for an outside spawner: 5 to 10 runs, six worker counts, and the source confirms the lock)*
- **The lock is the cost. The reference counts are not, and a registry need not be.** The static executor given only `async-executor`'s structure (one lock held across the spawn and taken again at the end, two shared reference counts) costs 576, 566 and 597 ns at six workers, 94% to 101% of `async-executor` (591, 600, 590); the static executor costs 117, 133 and 135, and the two counts alone add 13 to 24 ns. A sharded registry that lists a task in the shard of the worker that first polls it costs 151, 139 and 165 ns and no acquisition finds its lock held. The first model chose the spawning worker's shard, which sends one worker's thousand tasks to one shard: it read 304 and 304 on a worker and with four spawners, as slow as a single lock (298, 324), and the projection built on it was wrong. *(high)*

- **A reclaimable executor in safe Rust runs at the static executor's speed and shuts down.** At six workers it costs 123, 142 and 123 ns (static 118, 134, 134; `async-executor` 600, 593, 589) and allocates once per spawn. Dropped, it drops every task whether never polled, waiting, detached or held by a waker elsewhere, and its memory does not grow over 400 create-and-drop cycles; the static executor drops 0% of the futures and grows 97 KiB a cycle. An earlier idle-worker wait built on the `event-listener` crate was several times slower on message pairs at twelve workers; that run was replaced and is not kept. *(high for the measurement; medium for the semantics until a loom model of the idle protocol exists)*
- **Per-worker queues with stealing cut the scheduling cost, without unsafe code.** Tasks that yield cost 386 ns and message pairs 851 at twelve workers, against 826 and 1,375 on the static executor and 258 and 382 on plain tokio; trivial tasks from four spawners cost 91 ns against 830 on `async-executor`. Connected to the native backend in an experiment that is not kept (`benchmarks/executor/native-backend.patch`) and measured in one session, one process of each series in turn (9 processes each), a trivial task at six workers costs 194, 142 and 125 ns outside the runtime, on a worker and with four producers (95% intervals 172 to 196, 133 to 143 and 116 to 127), against 829, 814 and 898 on the native backend now, 448, 315 and 189 on the Turul tokio backend and 209, 205 and 147 on plain tokio. The layer adds 72, 49 and 42 ns to the executor alone, against 190, 256 and 307 on `async-executor`. Yields and message pairs at twelve workers cost 381 and 868 ns, against 386 and 490 on the Turul tokio backend and 259 and 382 on plain tokio. On trivial tasks the native backend is ahead of both at all three spawn sites; on yields it is level with the Turul tokio backend and behind plain tokio, and on message pairs it is behind both. The conformance, stress and allocation suites of the native backend pass on it; the other gates and the HTTP studies were not run. *(medium: one machine, and one shape of trivial task)*

- **A second cost remains in the executor's scheduling path.** Tasks that yield four times, and pairs of tasks that trade messages, take 1,074 and 1,703 ns on native at twelve workers, 4.2× and 4.5× the 258 and 382 ns of tokio. The static executor, which has no registry, lowers them by only 23% and 19% (824 and 1,377). What remains is the shared run queue and the wake-up of sleeping workers; its own source carries the note "TODO: If possible, push into the current local queue". The registry is not part of it. A queue for each worker removes most of it (below). *(high for the measurement, low for which part)*
- **The Turul layer adds 190 ns (24% of the native backend's cost) over `async-executor` with an outside spawner at six workers, 256 ns (31%) on a worker and 307 ns (34%) with four producers.** On the tokio backend the same layer costs 290, 111 and 47 ns. It is the join handle, the slot mutex and the handle installed on every poll. With one spawner the slot mutex was about 4%. With four producers it was most of the layer: on the first-party executor the layer cost 312 ns with the mutex, 141 with the mutex removed and 125 with the executor borrowed instead of cloned, against 83 for the executor alone (process medians, seven processes each, `producer-ablation.tsv`). The rest of the layer, 72, 49 and 42 ns at the three spawn sites, is not split between the runtime handle's reference count and the body and join-handle state. *(high for the mutex, none for the split of the rest)*

- **Random placement without stealing loses the tail; separating heavy work wins the tail and starves the heavy class.** With 5% of requests costing 1 ms, pinning each request to a random worker (no stealing) gave a short-request p99 of 3.1 ms at 0.4 of capacity against 1.0 ms for one shared executor. No other placement tried beat the shared executor: two-choice 2.0 ms, and with three runs each hybrid 1.3, queue-length 1.4 and spill 1.2. Putting heavy requests on their own two of four workers gave 0.1 ms and control operations 0.1 ms against 0.9 ms, but heavy requests then wait longer (p50 1.5 ms against 1.1), the dispatcher knows in advance which requests are heavy, and at 0.7 the heavy class needs 2.03 of its two workers. This tests placement; it is not a model of Gióng, which also has connection affinity and I/O locality. *(high that random pinning is worse at 0.4; at 0.7 the shared, two-choice and local ranges overlap and only the classes separate)*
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

The reclaimable executor (`benchmarks/executor`) is one shared queue of `async-task` tasks, a registry with a shard for each worker, a shutdown that closes the shards and queue and drops what waits, and an idle-worker protocol with one flag that keeps a queued task from taking a lock when nobody sleeps. Local queues give each worker a queue that others steal from. It uses no unsafe code. Nested spawns are where a worker's own queue helps most.

### Creating and dropping

| Executor | Futures dropped | Memory growth a cycle, KiB | Microseconds a cycle |
| --- | --- | --- | --- |
| Static executor, abandoned (it cannot be dropped) | 0% | 97 | 51 |
| `async-executor`, dropped | 100% | 0 | 86 |
| Reclaimable executor, dropped | 100% | 0 | 67 |
| Reclaimable executor with local queues, dropped | 100% | 0 | 68 |

400 cycles, each creating an executor, spawning 1,000 tasks that wait for ever, polling 500 of them and dropping the executor. Growth is measured after 100 cycles of warm-up.

The static executor cannot be dropped: its queue, its waiting tasks' futures and its state last for the life of the process, so each runtime created leaks them. The reclaimable executor's design, its requirements, the tests that check them and what is not verified are in `docs/plans/native-executor-design.md`.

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

At 0.7 of capacity the fixed split leaves the heavy class overloaded (heavy p50 312.2 ms, runs from 2.1 to 451.6). Lending idle workers brings it to 1.5 ms while short p99 stays 0.2 ms and control p99 0.2 ms, against 0.9 and 1.1 ms for one shared executor. At 0.4 the shared executor's short p99 ranged from 0.0 to 192.3 ms across its 3 runs, so its median is not stable. The dispatcher knows each request's class in advance, the kept worker is one of four, and the policy was not tuned; this tests placement and is not a model of Gióng.

## Gióng-style worker ownership

Gióng is a thread-per-core runtime on io_uring with worker-owned tasks, a timing wheel and connection affinity. Its authors report 38.3 ns for spawn and join against 621 ns for multi-thread tokio on a 4-vCPU Linux VM, and a 1.83× p99 loss to tokio when short requests mix with 1 ms CPU requests. That is an external report, Linux-first, and it uses `unsafe`. What we measured, in safe Rust over real executors:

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
| Native executor slot mutex | Confirmed with several producers | About 4% of a native spawn with one outside spawner (593 ns, 567 ns with the mutex bypassed; earlier harness). With four producers on the first-party executor it was 312 ns against 141 without it, and the Turul layer's cost over the executor alone fell from 229 to 42 ns with the mutex removed and the executor borrowed (one producer 216, 196, 184; eight 287, 139, 117). | Removed in the connected form by lending the executor by reference (ADR-009 D5). |
| Cancellation-token pruning | Measured | Removing it changed neither backend on the immediate workload: native 165,192 against 162,906 requests a second at 500 clients and 163,401 against 165,747 at 1,000; tokio 186,110 against 183,893 and 190,986 against 188,535. A child token itself costs 297 ns with no live siblings and 4,193 ns with 1,000, on both backends. | Retain. The linear scan matters only for a parent holding thousands of live children. |
| macOS connection backlog | Contributing | A threshold, not a cause: requested backlogs of 16 to 128 fail alike; separate-process failures are alike on every server. | Closed for now. No sysctl, no sudo. |
| Shared async-io reactor | Plausible | One process-wide reactor (source). Native is worse in one process and under 500 open streams, not on an idle server. Native uses 1.3× to 1.9× tokio's CPU per event across one to eight workers (1.51× in the matrix). Not isolated. | Open. The next experiment is a profile that separates reactor, wake-up and writing. |
| Timer registry contention | Tested alone, not a bottleneck | Timer-only runs on four workers, 8,000 tasks with spread expiries: native 1,064,032 sleeps a second with p99 lateness 0.04 ms; tokio 873,636 with 4.7 ms. Neither backend saturated, and native was level or ahead at every size from 100 to 8,000 tasks. | Closed as a cause of the spawn gap. Timers with socket I/O not isolated. |
| Executor active-task registry | Confirmed, outside spawner | `async-executor` directly, trivial spawn and join 598 ns at six workers, 116 on its static form; nested 2,183 to 584. The Turul layer adds 190 ns on top of the executor (788 native). The ordinary executor's structure alone reproduces it (576 ns); a registry sharded by the first-polling worker costs 151, 139 and 165 ns, and a reclaimable executor that shuts down 123, 142 and 123 ns. | Prototype built, outside production. Using it changes the contract's executor type. |
| Cross-thread allocation and destruction | Not isolated | With an outside spawner the static series rises 113 to 119 ns from one worker to twelve, so it is not dominant there. The rise of the first sharded model on a worker and with four producers was its shard choice. Allocator swaps need new dependencies and were not run. | Defer. |
| Gióng-style independent worker executors | Measured, mixed | Cheap local spawn and wake on one thread; round-robin spawning from outside is 2.9× worse (cause not isolated); random placement without stealing loses the tail. Connection affinity, I/O locality and Gióng itself were not modelled. | Not as a replacement. A hybrid with classes is the candidate, unmeasured. |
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
| 3 | Split the Turul layer: handle wrapper, slot mutex, per-poll handle install | 190 ns outside, 256 on a worker, 307 with four producers (24%, 31% and 34% of the native cost at those sites) | Low | The slot mutex is isolated (four producers: 312 ns with it, 141 without, 125 borrowing; 83 alone); the rest, 72, 49 and 42 ns, is not split. Small. |
| 4 | A queue for each worker with stealing (an option of the same executor) | Yields 826 to 386 ns and message pairs 1,375 to 851 at twelve workers; four spawners at twelve workers 830 to 91. Connected to the native backend with the Turul layer, 194, 142 and 125 ns (Turul tokio backend 448, 315, 189; plain tokio 209, 205, 147, in one session). | Stealing and wake policy unexamined; no unsafe code was needed | Medium; decided with option 1. |
| 5 | Pure worker-owned executors as the default | Local spawn flat at about 102 ns; tail latency worse | No balancing: one worker did all the CPU work | Rejected as a replacement. |
| 6 | A detached-task API; allocator swaps; work-first runtime | No measurable gain on these data | New public API | Deferred. |

## What has been built

| Piece | What it does | Checked by |
| --- | --- | --- |
| Scheduler study | One driver over plain tokio, both Turul backends and `async-executor` (ordinary, static, round-robin, tracked, worker-owned); three spawn sites, six worker counts, phases, completions, shapes, open-loop skew with seven dispatch policies. Replaces the earlier direct-executor workload. | Every join is checked; clippy clean on both builds |
| Reclaimable executor (`benchmarks/executor`) | A work-sharing executor on `async-task` in safe Rust: registry sharded by worker, shutdown, optional per-worker queues. Not used by any production crate. | 14 lifecycle tests in each of two modes, fairness and tick tests, an allocation test; every property broken on purpose and caught |
| Registry, executor and lifecycle studies | Reference counts, one lock held across the spawn, six shard choices with lock contention counted, the executors side by side, and 400 create-and-drop cycles with memory read from the process. | Same driver for every series; results in `registry-summary.tsv`, `executor-summary.tsv`, `lifecycle-summary.tsv` |
| Soak harness, rebuilt | Library and binary; counts failed load tasks and failed disconnects; fails on unreadable memory or a missing load. | 11 negative and positive tests, both backends |
| Concurrency harness, rebuilt | Server and clients in separate processes; one-shot burst workload; full error chains; back-off; quiet-socket wait that rejects contaminated runs; a server that also loads another server. | 10 tests, both backends |
| Independent control (`listen-control`) | Safe-Rust `mio` and `socket2` server and client with no Turul code; probes queue capacity directly. | Capacity probe over backlogs 0 to 4,096 |
| Accept trace | A patch, never applied to the crates, that times each accept. | Applies cleanly; crates unchanged |
| Burst studies | `pairs`, `backlog`, `drain`, `colocation`, `busy`, `sharedbusy`; raw logs of every run kept with the revision. | Contamination handling; an invalid first busy study discarded |
| Gates | Safe-Rust gate now covers the two standalone benchmark crates; harness tests on the native backend and the control's lints are in the gate script. | 25 members and 2 standalone crates pass |
| Proposal | ADR-001 amendment: a core performance milestone that requires a measured advantage over tokio, soak tiers, evidence retention with checksums. | For decision |

The corrected connection figures are in `docs/plans/connection-burst-investigation.md`.

## Decisions needed and what is not done

- **The executor is a prototype.** Nothing in production uses it; a patch that connects it to the native backend is kept beside it. To use it, the contract's executor type changes (ADR-002 D4 lends `async_executor::Executor`), which is yours to decide; options and a recommendation are in `docs/plans/native-executor-design.md`. Before promotion: a loom model of the idle-worker protocol, the Turul layer's 190 to 307 ns split, the HTTP and event-stream studies and the soaks repeated on the connected backend, and the tests of `turul-rt` that name the lent type migrated.
- **The ADR-001 amendment** (qualify core performance before the framework ports; soak tiers; evidence retention) is written, revised so that core qualification needs a measured advantage over tokio and not only parity, and waits for a yes or edits.

- Not run: allocator swaps (new dependencies), Linux (no host), packet capture and kernel settings (root, not planned), cancellation responsiveness under a burst, a profile of where the Turul layer's time goes.
- Limits: one host; 3 to 12 runs a cell for bursts, 5 to 10 for the microbenchmarks, 3 to 7 for skew; the skew study has run-to-run spread that hides the order of its middle policies; the old and new harnesses differ on the same question (see Spawn and join); Gióng's own figures are unreproduced.

## Reproduce

All commands run from the repository root on a quiet machine.

```bash
# Spawn and join, completions, shapes, wake, skew (benchmarks/runtime-contract)
RUNS=5 RUNS_SKEW=3 benchmarks/runtime-contract/run_scheduler.sh            # every tier; or name tiers
# Connection bursts (benchmarks/listen-control; needs the binaries named in its README)
benchmarks/listen-control/run.sh pairs|backlog|drain|colocation|busy|sharedbusy
# Timers, HTTP matrix, pruning control, tokens (benchmarks/concurrency)
benchmarks/concurrency/run.sh timers|matrix|prune|token|eventworkers
benchmarks/concurrency/sample_events.sh BINARY_DIR OUT_DIR   # one macOS stack sample of each server under 1,000 event streams; tops.tsv is kept as events-sample-tops.tsv
# This document and the report page
benchmarks/report/render.sh
```

`prune` needs a build with pruning removed: `git apply -p1 benchmarks/concurrency/no-pruning.patch` to a scratch copy, build
`turul-rt-concurrency` for each backend, and point `NOPRUNE_DIR` at the two binaries. The accept trace is built the same way from
`benchmarks/listen-control/accept-trace.patch`. Neither patch is committed to the crates.

## Raw evidence

Per-run sample files are git-ignored (`benchmarks/runtime-contract/scheduler-samples.tsv`); the summaries and the environment
files (`*.env`: revision, whether the tree was dirty, host settings) are committed. The per-run logs of the connection studies
are in `/Volumes/u01msm2tb/builds/evidence/listen-control/<timestamp>-<study>/` on fig. A durable home for them is a decision for
the maintainer ([ADR-001 amendment proposal](adr-001-amendment-proposal.md), amendment C). The two stack samples are kept in `/Volumes/u01msm2tb/builds/evidence/events-profile/`.
