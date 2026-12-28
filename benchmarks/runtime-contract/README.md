# Runtime contract benchmarks

Times the turul-rt contract on the tokio backend and compares it with plain tokio, using the baseline harness in
[`../baseline/`](../baseline/README.md), measured in the same session. The findings are in
[`docs/plans/runtime-contract.md`](../../docs/plans/runtime-contract.md); the tables there are generated
from the TSV files in this directory. No figure is typed by hand.

## What runs

`harness/` is a workspace member (`turul-rt-contract-harness`). It runs one workload through `turul-rt` and
`turul-rt-tokio` and prints `workload`, `flavour`, `unit`, `value` lines. The workload bodies are
`turul_rt::conformance::{spawn_join, pingpong, mpsc_transfer, sleep_lateness, cancel_to_observe}`, the same
functions the conformance tests call, so what is timed is what is checked. Batch sizes, warm-up counts, units and
the output format match the baseline harness, so one analysis serves both.

| Workload | Through the contract |
| --- | --- |
| `runtime_init` | `Runtime::multi_thread` or `Runtime::current_thread` build time |
| `spawn_join` | `RuntimeHandle::spawn` and `JoinHandle` await |
| `wake_pingpong` | two `mpsc` channels of capacity 1 |
| `mpsc_throughput` | one producer, one consumer, capacity 1024 |
| `timer_accuracy` | `RuntimeHandle::sleep_until` |
| `cancel_latency` | `CancellationToken::cancel` to the observing task finishing |
| `idle_memory` | 10,000 tasks parked on `CancellationToken::cancelled()` |

`broadcast_fanout` is not run: the contract has no broadcast channel yet.

## Scoring application runs

[`score.py`](score.py) scores paired runs of the HTTP application loads, `score.py rows.tsv -- A B`: each measure's
ratio with its 95% interval as pass, fail or inconclusive, and which are wins. It refuses a comparison with a failed,
stranded or leaked request, a load not offered in full, runs that do not pair, or unequal completed work.
[`test_score.py`](test_score.py) also checks that the counts quoted beside committed rows still follow from them; the
gates run it.

**Evidence and scoring rules 2.** A row of an application campaign says `workload_version`, `rt_rev`, `http_rev`,
`rt_settings` (`Runtime::settings()`, joined as `name=value;name=value`) and `validated=yes`, with `invalid=<why>` where
it is not. [`score.py`](score.py) refuses a comparison whose rows lack any of them, mix workload versions or revisions, or
miss a streamed request that the load makes (ADR-001, Confirmation). Files recorded before are listed by hash in
[`historical.sha256`](historical.sha256), a closed list: they are scored as **provisional**, without `stream` and
`progress`. Counts quoted from them beside the rows are by the rules of their time, which took every measure.

**Three comparisons** (ADR-001, Confirmation) are reported for every application campaign that is to say anything about
Tokio: native's default and each native profile against Tokio at its defaults, and tuned native against equally tuned
stable Tokio. A campaign therefore carries a Tokio server at its defaults beside the tuned ones, so that all three come
from the same paired rounds. Each reports CPU a request, p50, p99, cancellation and streaming;
[`traces/named-profiles/three.py`](traces/named-profiles/three.py) prints that table. Experimental Tokio is a control of
its own and in none of the three.

## Reproduce

Quiet machine assumed. `serve_scaling.py` and `mixed.py` run on Linux and macOS. On Linux they need `taskset` and
`perf` (`perf_event_paranoid` low enough to count one's own processes), and `SERVER_CPUS` and `LOAD_CPUS` keep the
server and the load on processors of their own: give the server one processor of each of as many physical cores as it
has workers, all sharing a last-level cache, and the load processors that share neither. `SERVER_CPUS` is a
mask, within which workers still move; `WORKER_CPUS` also gives each worker one processor. Leave both unset for the
unpinned comparison. From the repository root:

```bash
RUNS=5 WORKERS=6 benchmarks/runtime-contract/run_micro.sh   # both sample files, both summaries, comparison.tsv, env.tsv
benchmarks/runtime-contract/run_allocations.sh              # allocations.tsv; exact, so machine load does not matter
RUNS=7 benchmarks/runtime-contract/run_spawn_phases.sh      # spawn-phases.tsv; the regression benchmark below
RUNS=5 RUNS_SKEW=3 benchmarks/runtime-contract/run_scheduler.sh   # the scheduler study; tiers can be named: scaling phases completions shapes floor batches skew skewkey extra wake shards own lifecycle borrow
python3 benchmarks/runtime-contract/render_tables.py        # rewrites the generated blocks in the findings document
```

| File | Content |
| --- | --- |
| `env.tsv` | Host and toolchain record, written by `benchmarks/baseline/env.sh` |
| `scheduler-samples.tsv` (git-ignored), `scheduler-summary.tsv` | The scheduler study (below): one value per process, and the median, minimum and maximum over processes |
| `registry-summary.tsv`, `executor-summary.tsv`, `lifecycle-summary.tsv`, `borrow-summary.tsv` (each with a git-ignored `-samples.tsv`) | The registry study (reference counts, one lock held across a spawn, where a task's entry goes), the reclaimable executor against the others, 400 create-and-drop cycles, and execution classes that lend idle workers; each study carries its own reference series from the same runs |
| `raw-samples.tsv`, `baseline-samples.tsv`, `native-samples.tsv`, `native-baseline-samples.tsv` | Every sample of the contract and of plain tokio: run, workload, flavour, unit, value. Written by the run scripts and not committed (git ignores them); the summaries and comparisons are |
| `summary.tsv`, `baseline-summary.tsv` | Median of per-run medians and p99, with 95% bootstrap intervals (`benchmarks/baseline/analyse_micro.py`) |
| `allocations.tsv` | Heap allocations and bytes per spawn and join: plain tokio, the contract, and the contract's own cost with a backend that drops every task (`crates/turul-rt-tokio/tests/allocations.rs`, counted with dhat) |
| `spawn-phases.tsv` | Spawn and join time per task on the multi-thread runtime, split into the spawning and the joining side, for plain tokio, plain tokio carrying the contract's two extra allocations, and the contract (`crates/turul-rt-tokio/tests/spawn_phases.rs`): run, series, spawn ns per task, join ns per task |
| `comparison.tsv` | Contract against plain tokio per series, with the ratio and whether the intervals overlap (`compare.py`) |

## Reading the comparison

`ratio` is the contract median over the baseline median. `intervals overlap` says whether the two 95% intervals
of the median overlap. When they do not, the difference is larger than the spread across the runs of each series.
Both harnesses run in every run, back to back for each series, alternating which goes first. With five runs the
intervals are the spread of five per-run medians, so they are coarse. The comparison does not
say whether a difference matters; no threshold is set. The differences between the two harnesses besides the
contract itself are listed in the findings document.

## Regression benchmark: spawn phases

`run_spawn_phases.sh` is the regression benchmark for the spawn path. Run it after any change to `RuntimeHandle::spawn`, the task wrapper in `crates/turul-rt-core/src/task.rs`, or a backend's `spawn`, on a quiet machine, and compare the median spawn time of the `contract` series with the committed runs in `spawn-phases.tsv`, whose minimum and maximum the findings document tabulates. A median above the committed maximum, or a join time that grows, needs an explanation before the change lands. The `plain tokio` series is the same run's control: if it moved by the same amount, the machine moved, not the code. The script is measured, not gated: no threshold is set in CI, because the figure depends on the host.

## The scheduler study

`sched/<series>/<site>/<completion>/<shape>` and `skew/<series>/<policy>/<load>` are harness workloads, written once over a
small runtime trait (`harness/src/sites.rs`) so plain tokio (`../baseline/tokio-baseline`), both Turul backends and
`async-executor` used directly run the same code, and every join is checked. `run_scheduler.py` runs them as independent
processes in a rotating order and reduces each process's samples to a median.

- Series: `tokio` (plain tokio), `turul` (the backend the build measures), and on the native build `executor`
  (`async-executor`'s ordinary executor), `static` (its static form, which has no task registry), `tracked` (the static
  executor plus a sharded registry of wakers kept by the harness: it prices a registry, it does not implement shutdown),
  `tracked-<choice>` (the same with the entry's shard chosen by `spawner`, `rotating`, `hashed`, `counter`, `poller` or `one`; `-leaked`, `-s<shards>`; each run reports how the entries spread and how often a lock was found held), `static-counted` and `static-locked` (the static executor given the ordinary executor's reference counts, and its counts and lock), `reclaimable` and `reclaimable-local` (the executor of `crates/turul-rt-executor`, with one shared queue or a queue for each worker), `owned` (one executor for each worker; a task spawned on a worker stays there), `roundrobin` (one executor for each worker, spawns
  going round-robin), `many<N>` (`spawn_many` in batches) and `local` (one thread, tasks that never move).
- Sites: `outside` (a thread outside the runtime), `inside` (one task on a worker), `producers2` and `producers4`. Completions:
  `immediate`, `gated` (submission timed apart from completion), `detached`, `unordered`. Shapes: `trivial`, `cpu`, `yields`,
  `nested`, `nested_inline`, `pingpong`.
- `skew` offers open-loop arrivals (a slow server cannot slow the offered load): 94% short (20 microseconds), 5% heavy (1
  millisecond), 1% control. Policies: `shared`, `local`, `p2c`, `hybrid`, `classes`, `borrow`, `jiq`, `spill`. `lifecycle/<series>` creates and drops an executor 400 times and reports futures dropped, memory growth a cycle and time a cycle.

The findings are in [`docs/plans/performance-investigation.md`](../../docs/plans/performance-investigation.md).

## The candidates

The native backend runs on the first-party executor (`crates/turul-rt-executor`) in nine forms, one of them its development default, or on
`async-executor`, the reference; `TURUL_RT_NATIVE_CANDIDATE` names the one a harness runs (ADR-006 D8, ADR-009). `run_candidates.sh BIN_DIR` builds the
tokio harness, the native harness and the plain-tokio baseline, and runs every candidate through the same
workloads in one session, writing the `candidate-*.tsv` files; `../report/build_schedulers.py` turns them, with the
wake-up and compile-time files, into `docs/plans/scheduler-results.md`. The series of the scheduler harness are `turul` (the Turul layer on the backend the harness was built
for; `turul@CANDIDATE` picks the native candidate), `executor` (`async-executor` alone) and `reclaimable-local` (the first-party executor
alone).

- `integration_check.py OUTPUT.tsv LABEL=BINARY:SERIES[@CANDIDATE] ...` runs the five workload cells with one process of each series in turn,
  so a drift in the machine reaches every series alike, and writes the median of the process medians, a 95% bootstrap interval and
  the smallest and largest process. The committed `integration-check.tsv`, taken before the candidates were selectable, has the native backend now, the patched native backend,
  `async-executor` and the executor on their own, the Turul tokio backend and plain tokio.
- `producer_scaling.py OUTPUT.tsv LABEL=BINARY:SERIES ...` runs one, two, four and eight producers the same way
  (`producer-scaling.tsv`: the first connection with its slot mutex, the mutex removed, the borrowed design, and the borrowed design
  without the handle clone, the per-poll handle install and the panic catch, and with eight extra virtual calls). `SITES` limits the
  sites and `PER_PRODUCER` sets the tasks each producer spawns instead of dividing 1,000 among them
  (`queue-size-sweep.tsv`: 64 to 1,024 tasks each at two and four producers). `RUNS` and `PROCESS_SECONDS` (9 and 1.5 by default)
  shorten a screening run: five processes of 0.8 seconds find a difference of tens of nanoseconds in a quarter of the time, and a
  figure that is reported uses the defaults or says what it used.
- `build_variants.py TREE OUT_DIR TARGET_DIR VARIANT...` builds the variants those files compare, each one edit away from the
  borrowed design, from a copy of the repository with the patch applied. `executor-variants.tsv` and
  `executor-variants-scaling.tsv` compare padding, batched stealing and two last-in-first-out slots with the borrowed design, plain
  tokio and the Turul tokio backend. All eleven variants (`slot-mutex`, `shared-count`, `borrowed`, `no-handle-count`, `no-install`, `no-catch`, `extra-dispatch`, `padded`, `batch-steal`, `lifo`, `lifo-visible`) were rebuilt from the script and are byte for byte the binaries measured. Each series' rows carry the number of processes (`runs`) and their length (`seconds`).

## Echo: the runtime without HTTP

`serve/echo` sends each 16-byte frame straight back and `serve/echo-timed` arms a timer that never fires while it waits, so
that `serve_load.py` can measure sockets and wake-ups alone. `RATES=closed` keeps one request outstanding on every
connection, and under `serve/echo-work` `FRAME_WORK_US` makes each request ask the server for that much computing; `serve_load.py` also writes each run's figures to `<output>-runs.tsv`. [`echo.tsv`](echo.tsv), with [`echo-env.tsv`](echo-env.tsv), holds 5 runs of each server at 1,000 connections and
4 workers: medians, without confidence intervals.

| Server (5 runs) | Saturated: requests/s | CPU µs/request | p99 ms | 75,000/s: CPU µs/request | p99 µs |
| --- | --- | --- | --- | --- | --- |
| Turul on Tokio | 208,100 | 15.2 | 5.41 | 8.08 | 74 |
| `worker-local-handoff` | 185,200 | 20.6 | 6.10 | 10.97 | 87 |
| `worker-local-handoff`, `reactor-home` | 211,400 | 12.9 | 5.63 | 7.64 | 66 |
| the same with edge-triggered `async-io` | 207,500 | 15.1 | 5.47 | 7.74 | 61 |

**The `reactor-home` row does not repeat, and nothing should rest on it.** Saturated, the same server read 189,300 requests/s at
19.9 µs over 10 runs ([`echo-edge.tsv`](echo-edge.tsv)), and 219,900 to 226,900 at 7.5 to 7.7 µs over 6 runs of two builds
interleaved ([`echo-repeat.tsv`](echo-repeat.tsv)), while Turul on Tokio read 206,000 to 208,000 throughout.

It depends on how far the work spreads over the workers. Over 14 further runs
([`echo-reactor-home-runs.tsv`](echo-reactor-home-runs.tsv)) the figures ran continuously from 190,000 requests/s at 16.0 µs to
233,400 at 5.1 µs. In a one-second thread sample of the cheap runs, one worker did all the work and the other three stayed
parked; in the most expensive, all four worked and three of them were parked about a third of the time. Since one worker
serves as many requests as four, this load probably does not saturate the server (the load generator or the loopback is the
likely limit, not tested): read the saturated columns as latency under 1,000 outstanding requests, and CPU a request as mostly
the cost of the threads that were awake.

Over 10 runs ([`echo-edge.tsv`](echo-edge.tsv)), with Turul on Tokio at 208,100 requests/s, 15.4 µs saturated and 8.0 µs, p99
53 µs at 75,000/s:

| `worker-local-handoff` with | Saturated: requests/s | CPU µs/request | 75,000/s: CPU µs/request | p99 µs |
| --- | --- | --- | --- | --- |
| edge-triggered reads and writes, `reactor-home` | 208,800 | 15.3 | 7.66 | 50 |
| [edge-triggered reads](../concurrency/async-io-edge-read.patch) | 207,000 | 16.1 | 9.61 | 74 |
| edge-triggered reads, `reactor-home` | 206,900 | 15.9 | 6.83 | 49 |

`worker-local` without the hand-off slot gained nothing saturated from `reactor-home` (185,600 requests/s, p99 10.6 ms).
These are medians without confidence intervals, and they are not HTTP figures: `turul-http` measures HTTP. CPU a request
moves several-fold between sessions for one server, so compare only within one interleaved run.

### With work for each request

`serve/echo-work` computes for 20 µs before answering, which saturates the server's four workers (3.8 cores). Over 10 runs
([`echo-work.tsv`](echo-work.tsv), each run in [`echo-work-runs.tsv`](echo-work-runs.tsv)), ratios are to Turul on Tokio run
by run, with 95% bootstrap intervals of the median:

| Server | Throughput | CPU a request |
| --- | --- | --- |
| `worker-local-handoff` | 0.958 [0.936, 0.972] | 1.054 [1.045, 1.067] |
| the same, `reactor-home` | 0.946 [0.930, 0.957] | 1.055 [1.048, 1.092] |
| the same with edge-triggered reads | 1.001 [0.986, 1.023] | 0.993 [0.987, 1.005] |
| edge-triggered reads, `reactor-home` | 0.986 [0.968, 1.031] | 0.994 [0.984, 1.010] |

Once the server is loaded, `reactor-home` gains nothing and edge-triggered reads bring native level with Tokio. The edge
patch is macOS only as written and changes `async-io`; adopting it in any form is not decided. It goes with `turul-rt-native` as of
6ed2e64 and earlier: later socket code relies on `async-io` arming the reactor anew at each wait, which the patch leaves
out, and a server built with both can leave data unread.

[`socket-wait.tsv`](socket-wait.tsv) is what a read that empties a socket then costs in echo, with the reference on
`async-io` and five interleaved runs: asking `async-io` once or twice before waiting (`ask-once`, `ask-twice`), the code
before either (`at-6ed2e64`), and Turul on Tokio. It is `SHAPES=1x4 RATES=50000,closed RUNS=5 serve_scaling.py` with
those four servers.

[`socket-delay.tsv`](socket-delay.tsv) counts, rather than times, how long a byte sent to a server with both workers
computing waits to be read: compute slices of 200 µs that ran before the reading task was woken, after it, and in all, for
each turn length, placement of yielding tasks and reactor driver, as the median and largest of twenty sends in each of
three runs. It is printed by `cargo test --release -p turul-rt-native --lib
slices_before_a_read_under_each_setting -- --ignored --nocapture`. In `serve_scaling.py` and `mixed.py` a native server's
settings are named after its binary, as `CANDIDATE[+DRIVER[+TURN[+YIELDED]]]`, and Turul on Tokio's as
`tokio+EVENT_INTERVAL[+GLOBAL_QUEUE_INTERVAL]`, which needs the harness built with `--features tokio-tuning`. Built
also with `RUSTFLAGS="--cfg tokio_unstable"`, two more parts, each `1` or empty, switch on eager hand-off of the I/O
driver and switch off the LIFO slot.

`turn-settings-mixed.tsv`, `turn-factors-mixed.tsv` and `turn-tuned-mixed.tsv` are `mixed.py` under the turn and admission
settings, and the last against Tokio's intervals; `turn-settings-cpu.tsv` and `turn-tuned-cpu.tsv` are echo processor time
for the same settings (`SHAPES=1x4 RATES=50000,closed RUNS=5`). In their series names `adaptive` is `adaptive:1000`, `elapsed` is
`elapsed:1000`, `tasks20` is `tasks:20` and `admit` alone keeps turns of 200 tasks. A series that names a scheduler has the other settings pinned by `native_settings.py` (the shared reactor, turns of 200 tasks, a yield kept on its worker's queue) unless it or the environment says otherwise; one that names none runs the development default. A mix's fourth number is computing of a fixed size per
thousand requests. Cancellable computing runs until its cancel is served, so a server that cancels slowly does more of it:
compare servers on the fixed kind.
`turn-short-mixed.tsv` screens turns below 1 ms against the stable intervals; `turn-short-repeat.tsv` repeats computing that
never yields at two compute loads; `turn-unstable-screen.tsv` adds the settings of an unstable Tokio build, and `turn-unstable-heavy.tsv` repeats it at the
heavier load.

`default-screen-mixed.tsv` and `default-screen-cpu.tsv` screen the native development default against Turul on Tokio,
as it comes and with `event_interval` 31 and 7: `mixed.py` with five runs, and echo processor time at fixed rates with
seven (`SHAPES=1x4 RATES=50000,100000`). `wake-fix-cpu.tsv` is the same echo cost before and after tasks woken between
polls began waking another worker, at d8f17a4 and 10db6f1. Native medians of user and system time a request: 9.12 µs
at 50,000 a second and 10.72 at 100,000, against Tokio's 8.27 and 9.06 in the same rounds; before the change 8.79 and
10.47, against 9.81 and 10.93 after it in the rounds that compare them. p99 at these rates lies either near 70 µs or in
milliseconds from one round to the next, for every series, and settles nothing.

Under echo load at 100,000 requests a second native used 1.7 µs a request more processor time than Turul on Tokio
(`default-screen-cpu.tsv`)
with the same socket calls: more parking and unparking (about 40,800 against 31,800 pairs a second), more contended
mutex waits and more user-space time (one profile each, on a machine with other work, at 227777f). After a look at the
reactor that wakes two tasks or more, the driving worker wakes a worker for the second task and, having work of its own,
another to take the reactor over. `wake-one-mixed-screen.tsv` (three runs), `wake-one-mixed.tsv` and `wake-one-echo.tsv` (five, the fourth
series of the fifth echo run at 100,000 having failed, which ended the script) measure a change that leaves out the
second wake-up, not adopted, at 227777f: `no-summon`, with the watcher as it is, `watch250`, with it looking every
250 µs, and either with 250 µs turns. Echo CPU a request with the change was 0.96 of tuned Tokio's, against 1.09 to 1.17
without, and 0.95 to 0.99 with the faster watcher or the shorter turns too. Beside fixed computation, two of three
rounds of the change in the screen had a p99 near 2 ms and one of five later; a slow round also occurred without it.
Over HTTP, three runs with wide intervals, the change and the 250 µs turn showed no gain (`turul-http` `1ce4fb9`,
`benchmarks/rpc/results/summon-*.tsv`). The change is not in this repository's history.
In earlier rounds of the `watch250` build 9 of 480 four-second loads lost a connection, one of which the server
never accepted; 250 one-second rounds of each of native, both builds and Tokio lost none. Unexplained. The load now
confirms each connection before the next.

`serve/echo-direct` is the echo server on `async-io`'s own sockets, and `cost mt <workers>` times a sleep through the contract,
directly, and through generic and macro forms.

## Linux: the runtime without HTTP, by placement

The native development default against Turul on Tokio as it comes and with `event_interval` 31 and 7, on an AMD
Ryzen 9 9900X ([`linux-env.tsv`](linux-env.tsv)), at ba8858d: `linux-<placement>-cpu.tsv` (echo, 7 runs) and
`linux-<placement>-mixed.tsv` (20,000 requests a second, 5 runs), 4 workers. The load runs on the second core complex
die throughout. The server is on a mask of four cores of the first (`mask`), anywhere (`unpinned`), or on that mask with
each worker on a core of its own (`one-per-core`). Figures are native over Tokio, run by run: the median and its 95% bootstrap
interval; below 1, native is lower.

Against Tokio with `event_interval` 7, the better of the two tuned settings on every mixed p99:

| Load, measure | Mask | Unpinned | One per core |
| --- | --- | --- | --- |
| echo at 50,000/s, CPU a request | 1.00 [1.00, 1.01] | 1.05 [1.04, 1.06] | 1.00 [0.98, 1.01] |
| echo at 100,000/s, CPU a request | 1.01 [0.99, 1.02] | 1.06 [1.06, 1.07] | 1.01 [1.01, 1.02] |
| about one worker computing, short p99 | 1.98 [1.64, 2.01] | 1.65 [1.59, 1.79] | 1.70 [1.67, 1.79] |
| about one worker computing, control p99 | 2.01 [1.54, 2.01] | 1.68 [1.47, 2.10] | 1.95 [1.74, 2.05] |
| about one and a half, cancellable, short p99 | 1.94 [1.74, 2.08] | 1.75 [1.73, 1.84] | 1.82 [1.78, 1.85] |
| about one and a half, cancellable, control p99 | 1.90 [1.66, 2.35] | 1.77 [1.74, 2.14] | 1.86 [1.79, 2.03] |
| about one and a half, cancellable, cancel p99 | 1.95 [1.73, 2.35] | 1.83 [1.78, 2.08] | 1.83 [1.78, 1.92] |
| about three, fixed, short p99 | 1.34 [1.33, 1.52] | 1.36 [1.33, 1.41] | 1.37 [1.26, 1.50] |
| about three, fixed, control p99 | 1.40 [1.25, 1.51] | 1.32 [1.22, 1.46] | 1.37 [1.28, 1.58] |

Against Tokio as it comes:

| Load, measure | Mask | Unpinned | One per core |
| --- | --- | --- | --- |
| echo at 50,000/s, CPU a request | 1.02 [1.01, 1.06] | 1.08 [1.06, 1.10] | 1.01 [0.97, 1.01] |
| echo at 100,000/s, CPU a request | 1.02 [1.00, 1.03] | 1.08 [1.07, 1.08] | 1.02 [1.02, 1.06] |
| about one worker computing, short p99 | 0.49 [0.45, 0.55] | 0.43 [0.42, 0.44] | 0.43 [0.41, 0.45] |
| about one worker computing, control p99 | 0.47 [0.30, 0.56] | 0.36 [0.33, 0.55] | 0.43 [0.35, 0.48] |
| about one and a half, cancellable, short p99 | 0.32 [0.31, 0.37] | 0.28 [0.27, 0.29] | 0.28 [0.26, 0.30] |
| about one and a half, cancellable, control p99 | 0.29 [0.26, 0.43] | 0.29 [0.22, 0.29] | 0.27 [0.25, 0.29] |
| about one and a half, cancellable, cancel p99 | 0.37 [0.34, 0.55] | 0.31 [0.30, 0.33] | 0.31 [0.27, 0.32] |
| about three, fixed, short p99 | 0.49 [0.46, 0.58] | 0.47 [0.44, 0.49] | 0.46 [0.44, 0.51] |
| about three, fixed, control p99 | 0.49 [0.46, 0.55] | 0.43 [0.40, 0.47] | 0.43 [0.42, 0.50] |

- Native is well ahead of default Tokio on tail latency beside computing, and ahead of `event_interval` 31, and well behind
  `event_interval` 7 in every mix and placement. Against that setting it does not meet the p99 criterion of ADR-001
  (no more than 1.05 times).
- The median echo CPU a request is within the 1.03 criterion when the server is pinned, though some intervals cross it,
  and over it when it is not. p99 in echo
  is 12 to 19 µs for every server at medians, too close to the 1 µs it is recorded in to rank them.
- CPU a request in the mixes is level (0.98 to 1.01) but is nearly all the computing asked for, so it does not show what
  a runtime costs.
- Unpinned, every server used less CPU a request in echo (4.4 to 4.9 µs against 6.1 to 6.5). The server may then share
  the load's die and its cache; that was not tested.
- With one worker to a core Tokio all but stops migrating and native, whose watcher and reactor threads stay on the mask,
  still does a little. Neither pinning changes which server is ahead.

Limits: Tokio had three settings here and native only its default, so this is not yet the equal tuning budget the criteria ask for.
The placements ran one after another, so a difference between them may include drift; compare servers within one. The
load is held to a mask, not thread by thread, and desktop processes were not kept off any core. It is not an HTTP result.

### With 250 µs turns

`linux-turn250-mixed.tsv` and `linux-turn250-cpu.tsv` ([`linux-turn250-env.tsv`](linux-turn250-env.tsv), at 8129b5b) add
native with `TURUL_RT_NATIVE_TURN=adaptive:250`, all else at its default, to the same servers and loads in the same rounds,
one worker to a core:

| Load, measure | 250 µs over `event_interval` 7 | Default over `event_interval` 7 | 250 µs over default native |
| --- | --- | --- | --- |
| about one worker computing, short p99 | 0.81 [0.75, 0.83] | 1.73 [1.65, 1.80] | 0.46 [0.46, 0.47] |
| about one worker computing, control p99 | 0.89 [0.79, 0.91] | 1.90 [1.49, 1.93] | 0.47 [0.47, 0.53] |
| about one and a half, cancellable, short p99 | 0.73 [0.70, 0.74] | 1.84 [1.75, 1.90] | 0.40 [0.38, 0.40] |
| about one and a half, cancellable, control p99 | 0.70 [0.62, 0.74] | 1.80 [1.72, 2.02] | 0.39 [0.35, 0.39] |
| about one and a half, cancellable, cancel p99 | 0.87 [0.85, 0.94] | 1.89 [1.82, 1.93] | 0.48 [0.45, 0.49] |
| about three, fixed, short p99 | 1.03 [1.00, 1.07] | 1.35 [1.31, 1.38] | 0.76 [0.75, 0.79] |
| about three, fixed, control p99 | 1.02 [0.87, 1.14] | 1.36 [1.23, 1.43] | 0.78 [0.71, 0.80] |
| echo at 50,000/s, CPU a request | 1.00 [0.99, 1.01] | 1.00 [1.00, 1.01] | 1.00 [0.97, 1.05] |
| echo at 100,000/s, CPU a request | 1.01 [0.99, 1.02] | 1.01 [1.00, 1.01] | 1.00 [0.99, 1.01] |

- The gap to `event_interval` 7 closes. Native is ahead with about one worker computing and beside cancellable computing,
  and level at the median beside about three workers of fixed computing, where the intervals reach past the 1.05 of ADR-001:
  parity there is likely and not established.
- Echo CPU a request does not change with the shorter turn.
- This is not a win by ADR-001's terms: the metric was not chosen beforehand. The computing here yields; computing that
  never does is in the screen below; HTTP with this setting is not in this repository.

### A screen of the other settings

At d53b29c ([`linux-screen-env.tsv`](linux-screen-env.tsv)), runtime-only, one worker to a core: each setting against the
native default in the same rounds, 3 rounds a mix and an echo rate (7 for the echo rows of the second wake-up). The rows are `linux-screen-{mixed,cpu,shapes}.tsv`
and, for the choice of second wake-up, run afterwards with its own default rounds, `linux-summon-{mixed,cpu}.tsv`.
[`linux-screen-summary.tsv`](linux-screen-summary.tsv) has every ratio, p50 included, over default native and over
Tokio with `event_interval` 7, with its lowest and highest round. Below: the median round over default native; below 1,
the setting is lower. In the first table, the first three p99 columns are about one and a half workers of cancellable
computing and the last two about three of fixed computing; both yield.

| Setting | echo CPU 50k | echo CPU 100k | cancellable short p99 | control p99 | cancel p99 | fixed short p99 | control p99 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 250 µs turns | 1.00 | 1.00 | 0.40 | 0.38 | 0.47 | 0.73 | 0.70 |
| `mio`, 250 µs | 1.27 | 1.23 | 0.35 | 0.34 | 0.40 | 0.66 | 0.61 |
| `mio` | 1.27 | 1.22 | 1.03 | 0.98 | 0.98 | 0.94 | 0.92 |
| `reactor` | 1.27 | 1.29 | 1.05 | 1.06 | 0.94 | 0.92 | 0.93 |
| 200-task turns | 0.99 | 0.99 | 21.78 | 22.37 | 18.08 | 9.83 | 9.71 |
| `worker-local-watched` | 1.07 | 1.01 | 0.98 | 0.97 | 0.97 | 0.97 | 0.96 |
| `worker-local-selective` | 1.00 | 1.00 | 1.02 | 1.05 | 1.04 | 1.01 | 0.97 |
| `worker-local-slots` | 1.32 | 1.28 | 1.02 | 1.00 | 1.01 | 1.04 | 0.96 |
| `worker-local`, elapsed 250 µs | 1.33 | 1.29 | 0.35 | 0.35 | 0.46 | 0.75 | 0.70 |
| summon `any` | 1.28 | 1.23 | 1.00 | 0.99 | 0.99 | 0.94 | 0.97 |
| summon `any`, 250 µs | 1.28 | 1.23 | 0.41 | 0.37 | 0.47 | 0.74 | 0.71 |
| default, repeated | 1.00 | 1.00 | 0.99 | 1.01 | 1.00 | 1.00 | 0.98 |
| Tokio, `event_interval` 7 | 0.98 | 0.99 | 0.56 | 0.56 | 0.53 | 0.73 | 0.68 |
| Tokio, `event_interval` 3 | 1.00 | 1.00 | 0.35 | 0.33 | 0.38 | 0.59 | 0.59 |
| Tokio unstable, eager hand-off | 1.27 | 1.19 | 3.62 | 3.68 | 3.14 | 2.12 | 2.15 |

Computing that never yields, 10 ms, in 5 and in 15 requests of a thousand (about one and three workers), p99. Both mixes also carry one request in a thousand of cancellable computing, which
yields and is where the cancel columns come from:

| Setting | 5‰ short | control | cancel | 15‰ short | control | cancel |
| --- | --- | --- | --- | --- | --- | --- |
| 250 µs turns | 0.99 | 1.29 | 0.67 | 1.10 | 1.14 | 0.85 |
| `mio`, 250 µs | 1.01 | 1.11 | 1.17 | 0.61 | 0.61 | 0.35 |
| `mio` | 1.02 | 1.08 | 1.15 | 0.60 | 0.64 | 0.34 |
| `reactor` | 1.20 | 1.39 | 0.99 | 0.60 | 0.61 | 0.50 |
| 200-task turns | 1.50 | 1.59 | 3.09 | 0.67 | 0.69 | 0.51 |
| `worker-local-watched` | 1.15 | 1.74 | 2.95 | 0.99 | 1.00 | 0.95 |
| `worker-local-selective` | 1.00 | 1.23 | 1.27 | 1.00 | 1.07 | 1.13 |
| `worker-local-slots` | 0.96 | 0.93 | 1.17 | 1.02 | 1.02 | 0.54 |
| `worker-local`, elapsed 250 µs | 0.96 | 1.07 | 0.67 | 1.16 | 1.17 | 0.98 |
| summon `any` | 0.95 | 0.82 | 1.41 | 0.91 | 1.00 | 1.12 |
| summon `any`, 250 µs | 0.95 | 0.96 | 0.81 | 1.01 | 0.97 | 1.14 |
| default, repeated | 1.00 | 1.02 | 1.02 | 1.00 | 1.04 | 1.09 |
| Tokio, `event_interval` 7 | 5.58 | 4.96 | 4.78 | 1.22 | 1.18 | 0.72 |
| Tokio, `event_interval` 3 | 6.20 | 5.14 | 4.79 | 1.28 | 1.18 | 0.81 |
| Tokio unstable, eager hand-off | 1.23 | 1.10 | 1.87 | 0.70 | 0.74 | 0.42 |

- 250 µs turns are the only native setting here whose median p99 beside yielding computing is lower by a quarter or
  more while echo CPU a request stays at the default's. Beside computing that never yields it is mixed: with about one
  worker computing, control p99 is 1.29 and cancel p99 0.67. Both are weak evidence: the default rows' own rounds differ
  by as much on control, and a run has only some 160 cancels.
- `mio`, `reactor`, `worker-local-slots`, elapsed 250 µs turns on `worker-local` and summon `any` take 1.22 to 1.33
  times the default's echo CPU a request in one server process of four workers, and 1.25 to 1.34 times that of Tokio
  with `event_interval` 7, over the 1.03 of ADR-001. As four processes of one worker each, `mio` takes 0.98 of the
  default's (`linux-screen-shapes.tsv`, 7 rounds). `worker-local-watched` takes 1.07 at 50,000 a second and 1.01 at
  100,000.
- 200-task turns, which these scripts give a series that names a scheduler unless the turn is given, are far worse beside
  yielding computing and take 1.33 times the CPU a request in the cancellable mix.
- Where computing never yields, the two default rows' medians differ by up to about a fifth on some p99, and single
  rounds by up to a third, so smaller differences there say nothing.
- No setting is dropped by this screen: that needs the same result over HTTP. Three or seven rounds give a range, not
  an interval.

### Paired runs of 250 µs turns: what is judged

Fixed before the runs, and after the screen above, which is why the screen's rows do not count towards it. Native
default, native with 250 µs turns and Tokio with `event_interval` 3 and 7, on the screen's binaries (d53b29c), one worker
to a core, 10 paired runs. The tuned baseline is `event_interval` 3, which the screen had at or below 7 on p99 beside
yielding computing; 7 is reported beside it and decides nothing. Figures are 250 µs turns over the baseline, run by run:
the median and its 95% bootstrap interval, judged at the median.

- Primary: p99 of control requests in `20000:10000,0,15` (cancellable computing that yields). A win is 0.95 or lower.
- Limits: p50 and p99 of short, control and cancel requests in that mix, `20000:10000,0,0,15`, `20000:10000,5,1` and
  `20000:10000,15,1` at most 1.05; CPU a request at most 1.03 in each mix and in echo at 50,000 and 100,000 a second;
  echo p99 at most 1.05, which is recorded in whole microseconds. The echo rows have no p50.
- The mixes that never yield run 30 s a load instead of 8, so that the cancel p99 rests on some 600 cancels.
- Not covered: streaming, HTTP, and the heavy requests' own latency.

### Paired runs of 250 µs turns: the result

**250 µs turns do not win and do not meet the limits.** The primary, control p99 in the cancellable mix, is 1.20
[1.11, 1.30] of the baseline where a win is 0.95 or lower, and 8 of the 30 measures, the primary among them, are over
their limit. The rows are `linux-paired-{yielding,heavy,cpu}.tsv` and every ratio, 250 µs over default native included,
is in [`linux-paired-summary.tsv`](linux-paired-summary.tsv); run 2026-12-25, 01:59 to 03:17 AEST, on the machine and
binaries of [`linux-screen-env.tsv`](linux-screen-env.tsv). Median of 10 paired runs and its 95% bootstrap interval;
below 1, native is lower.

| Load, measure | 250 µs over `event_interval` 3 | over 7 | Default over 3 |
| --- | --- | --- | --- |
| cancellable, yields, short p50 | 1.03 [1.00, 1.03] | 1.02 [1.00, 1.03] | 1.03 [1.03, 1.03] |
| cancellable, yields, short p99 | 1.15 [1.13, 1.20] | 0.74 [0.72, 0.75] | 2.81 [2.76, 2.92] |
| cancellable, yields, control p50 | 1.00 [1.00, 1.04] | 1.00 [1.00, 1.04] | 1.04 [1.00, 1.07] |
| cancellable, yields, control p99 | 1.20 [1.11, 1.30] | 0.74 [0.69, 0.80] | 2.95 [2.80, 3.23] |
| cancellable, yields, cancel p50 | 0.93 [0.92, 0.95] | 0.99 [0.98, 1.02] | 0.92 [0.89, 0.92] |
| cancellable, yields, cancel p99 | 1.26 [1.22, 1.31] | 0.90 [0.86, 0.93] | 2.66 [2.49, 2.76] |
| cancellable, yields, CPU a request | 1.00 [1.00, 1.00] | 1.00 [1.00, 1.00] | 1.01 [1.01, 1.01] |
| fixed, yields, short p50 | 3.99 [3.97, 4.01] | 1.21 [1.20, 1.22] | 7.24 [7.19, 7.29] |
| fixed, yields, short p99 | 1.19 [1.16, 1.23] | 0.95 [0.94, 0.99] | 1.66 [1.62, 1.70] |
| fixed, yields, control p50 | 5.18 [5.03, 5.29] | 1.29 [1.27, 1.39] | 9.86 [9.54, 10.20] |
| fixed, yields, control p99 | 1.21 [1.12, 1.28] | 0.99 [0.91, 1.00] | 1.67 [1.59, 1.76] |
| fixed, yields, CPU a request | 1.00 [1.00, 1.00] | 1.00 [1.00, 1.00] | 1.00 [1.00, 1.00] |
| never yields, 5‰, short p50 | 0.81 [0.81, 0.81] | 0.79 [0.79, 0.79] | 0.81 [0.81, 0.81] |
| never yields, 5‰, short p99 | 0.18 [0.18, 0.18] | 0.18 [0.18, 0.19] | 0.18 [0.18, 0.18] |
| never yields, 5‰, control p50 | 0.60 [0.60, 0.62] | 0.59 [0.58, 0.60] | 0.60 [0.60, 0.62] |
| never yields, 5‰, control p99 | 0.17 [0.17, 0.18] | 0.17 [0.17, 0.18] | 0.17 [0.17, 0.18] |
| never yields, 5‰, cancel p50 | 0.79 [0.78, 0.81] | 0.87 [0.86, 0.89] | 0.76 [0.74, 0.78] |
| never yields, 5‰, cancel p99 | 0.41 [0.40, 0.43] | 0.44 [0.41, 0.45] | 0.43 [0.42, 0.45] |
| never yields, 5‰, CPU a request | 1.02 [1.02, 1.02] | 1.02 [1.02, 1.02] | 1.02 [1.02, 1.02] |
| never yields, 15‰, short p50 | 0.48 [0.48, 0.50] | 0.50 [0.49, 0.51] | 0.51 [0.50, 0.52] |
| never yields, 15‰, short p99 | 0.85 [0.80, 0.87] | 0.93 [0.90, 0.96] | 0.79 [0.75, 0.85] |
| never yields, 15‰, control p50 | 0.48 [0.45, 0.50] | 0.48 [0.47, 0.50] | 0.53 [0.52, 0.54] |
| never yields, 15‰, control p99 | 0.84 [0.82, 0.91] | 0.93 [0.91, 1.01] | 0.82 [0.75, 0.88] |
| never yields, 15‰, cancel p50 | 0.99 [0.91, 1.04] | 0.93 [0.91, 1.07] | 0.99 [0.93, 1.07] |
| never yields, 15‰, cancel p99 | 1.66 [1.34, 1.75] | 1.96 [1.37, 2.13] | 1.45 [1.31, 1.57] |
| never yields, 15‰, CPU a request | 1.01 [1.00, 1.01] | 1.01 [1.00, 1.01] | 1.01 [1.01, 1.01] |
| echo 50,000/s, CPU a request | 0.99 [0.97, 1.00] | 1.00 [0.97, 1.02] | 0.99 [0.97, 1.00] |
| echo 50,000/s, p99 | 0.95 [0.95, 0.97] | 0.95 [0.90, 0.97] | 0.95 [0.92, 0.97] |
| echo 100,000/s, CPU a request | 1.00 [0.99, 1.00] | 1.01 [1.01, 1.03] | 1.00 [0.99, 1.04] |
| echo 100,000/s, p99 | 0.95 [0.92, 0.95] | 0.95 [0.92, 0.97] | 0.95 [0.92, 1.00] |

- Beside computing that yields, native with either turn is behind `event_interval` 3 on p99, and beside fixed computing
  far behind on p50: 4.0 times for short requests and 5.2 for control with 250 µs turns, 7.2 and 9.9 with the default.
- Beside computing that never yields, the median latency of 250 µs turns is below both Tokio settings on every measure
  but the cancel p99 with about three workers computing (1.66 over 3, 1.96 over 7), though some intervals reach 1, at up
  to 1.02 of their CPU a request. With about one worker computing, the short and control p99 are under a fifth of the
  baseline's. The default has most of this already.
- At the median, CPU a request of 250 µs turns is within 1.03 of the baseline everywhere, and echo p99 within 1.05.
- The load average was 1.9 as the runs began, just after another benchmark on the machine ended, which may account for it.

### A turn counted in tasks, beside computing that yields

A diagnostic with no verdict: whether native's higher p50 beside fixed computing comes from measuring the turn in time
where Tokio counts tasks. Native on `worker-local-handoff`, `mio-few` and admission from the shared queue, on the screen's
binaries (d53b29c), 3 runs, 2026-12-25; rows in `linux-turn-tasks-{mixed,cpu}.tsv`. Median run, in µs; fixed is
`20000:10000,0,0,15` and cancellable `20000:10000,0,15`.

| Turn | fixed: short p50 | control p50 | short p99 | control p99 | cancellable: short p99 | control p99 | cancel p99 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| default (1 ms) | 456 | 440 | 1525 | 1499 | 864 | 836 | 1244 |
| 3 tasks | 214 | 191 | 1122 | 1103 | 284 | 257 | 503 |
| 7 tasks | 285 | 258 | 1281 | 1159 | 461 | 431 | 692 |
| 3 tasks, summon `any` | 214 | 192 | 1072 | 1113 | 284 | 255 | 544 |
| adaptive 50 µs | 186 | 164 | 1046 | 1013 | 238 | 220 | 481 |
| Tokio, `event_interval` 3 | 63 | 44 | 940 | 909 | 300 | 266 | 440 |
| Tokio, `event_interval` 7 | 206 | 165 | 1120 | 1046 | 472 | 426 | 644 |

- Counting in tasks narrows the gap and does not close it. With turns of 3 tasks the fixed p50 is 214 and 191 µs (short,
  control), from the default's 456 and 440, against 63 and 44 for `event_interval` 3.
- Turns of 50 µs give 186 and 164, still about 3 and 3.7 times Tokio. The computing here yields every 100 µs and a turn
  ends only between tasks, so by the code such a turn ends after about one slice: it is in effect shorter than 3 tasks,
  and its lead over them does not show that time beats a count. The gap remains with turns close to the shortest.
- From 7 tasks to 3 the fixed short p50 falls by a quarter for native (285 to 214) and by two thirds for Tokio as its
  interval goes from 7 to 3 (206 to 63). The p99 fall by similar shares for both.
- With 3-task turns, summon `any` leaves both fixed p50 as they were (214, 192). It switches more, 0.59 against 0.44 a
  request in the fixed mix and 1.86 against 1.15 in the cancellable, where its CPU a request is the highest.
- On the cancellable mix, 50 µs turns have short and control p99 below `event_interval` 3 and cancel p99 above it; 3-task
  turns are level or slightly below on short and control and above on cancel.
- Work was equal where it is fixed: every server was sent the same stream (180,732 and 183,414 requests), a run ends
  only when every connection's fixed computing has finished, and CPU a request in that mix agrees to 0.3%. Cancellable
  computing runs until its cancel is served and is not counted; CPU a request there is within 2%.
- Echo CPU a request over the default's at 50,000 and 100,000 a second: 1.02 and 1.00 with 3-task turns, 1.00 and 0.98
  with 50 µs turns (`linux-turn-tasks-cpu.tsv`, 3 runs; one 3-task round was 1.07).
- Not shown: what does cause the p50 gap, anything over HTTP, or computing that never yields.

### Woken tasks ahead of yielded ones, and worker-owned connections

Two screens at 371574a, with the harness changes that are in the same commit as these rows
([`linux-ownership-env.tsv`](linux-ownership-env.tsv)), 2026-12-25: runtime-only, one worker to a core, 3 rounds, native with
adaptive 1 ms turns. A difference is called one here only where the three rounds of the two settings do not overlap. The mixes are
those of the screen above, at 20,000 requests a second over 100 connections, 20 of them kept for heavy requests: cancellable `10000,0,15` and fixed
`10000,0,0,15` compute and yield, and `10000,5,1` and `10000,15,1` compute without yielding, with about one and about
three workers' worth.

**Woken ahead of yielded** (`TURUL_RT_NATIVE_FRESH_FIRST`, `worker-local-handoff` on `mio-few`; rows
`linux-fresh-{mixed,cpu}.tsv`). Median run, µs:

| Setting | fixed: short p50 | control p50 | short p99 | control p99 | cancellable: short p99 | control p99 | cancel p99 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| default | 455 | 423 | 1548 | 1483 | 868 | 839 | 1224 |
| 8 | 287 | 269 | 1064 | 1047 | 766 | 747 | 1065 |
| 1 | 510 | 482 | 3382 | 3400 | 1431 | 1365 | 2203 |
| `mio` driver | 516 | 502 | 1457 | 1437 | 885 | 848 | 1157 |
| Tokio, `event_interval` 3 | 63 | 44 | 912 | 840 | 306 | 275 | 454 |

- A bound of 8 lowers the default's p50 and p99 beside fixed computing by about a third, and its p99 on the cancellable
  mix by 11 to 13%; cancel p50 there is slightly worse (58 against 55). It remains 4.6 and 6.1 times Tokio's short and
  control p50 beside fixed computing, and 2.5 and 2.7 times its short and control p99 on the cancellable mix.
- Beside computing that never yields, a bound of 8 betters the default's cancel p99 with about one worker computing
  (1894 against 2595) and is slightly worse on cancel p50 (52 against 51); with about three, the rounds overlap.
- A bound of 1 is worse than the default on p99 beside computing that yields, 1.6 to 2.3 times. Why is not known.
- With either bound, CPU a request in the mixes is within 1.01 of the default's. Echo CPU a request, µs, at 50,000 and 100,000 a second:
  default 6.47 and 6.09, bound 8 6.50 and 6.26, bound 1 6.52 and 6.30, Tokio 6.53 and 6.24, the `mio` driver 8.31 and 7.79.

**Worker-owned connections** (`owned` and `owned-lending` on `mio-per-worker`, a connection's task owned by the worker
whose reactor has its socket; rows `linux-owned-{mixed,cpu,counts}.tsv`). Each mix also ran unevenly loaded: of the
requests that are not heavy, 700 in a thousand were sent to every fourth connection and the rest spread over all of
them, so that those, which under `owned` are one worker's, had about 775.
Heavy requests, and so most of the computing that never yields, stayed spread. Median run, µs, as short p99 / cancel p50;
the fixed mix has no cancels:

| Mix, load | `owned` | `owned-lending` | handoff, `mio-few` | handoff, `mio` | Tokio 3 |
| --- | --- | --- | --- | --- | --- |
| cancellable, even | 1487 / 987 | 1261 / 763 | 844 / 55 | 862 / 61 | 302 / 61 |
| cancellable, uneven | 1935 / 1159 | 1342 / 766 | 856 / 56 | 832 / 61 | 304 / 61 |
| fixed, even | 3359 | 1938 | 1584 | 1461 | 944 |
| fixed, uneven | 262518 | 3039 | 2199 | 1962 | 1250 |
| `10000,5,1`, even | 19392 / 1215 | 15059 / 775 | 2718 / 51 | 2772 / 53 | 17188 / 67 |
| `10000,5,1`, uneven | 23539 / 1341 | 10401 / 849 | 2463 / 50 | 2330 / 52 | 12214 / 63 |
| `10000,15,1`, even | 200178 / 54531 | 58042 / 16851 | 45995 / 4829 | 27873 / 3100 | 55336 / 5413 |
| `10000,15,1`, uneven | 4002878 / 1624156 | 77896 / 11099 | 66053 / 3379 | 46777 / 2213 | 83611 / 5808 |

- `owned-lending` does not beat the shared `worker-local-handoff` on `mio-few`. Of 52 latency measures, the p50 and p99
  of each kind of request in the eight mixes, it is worse on 44, overlapping on 7 and better on one, a heavy p50, by
  less than 1%. Its CPU a request is 0.2 to 1.7% lower, and 4.6% on the uneven cancellable mix, where the amount
  computed is not fixed. No paired runs were made.
- Lending improves on `owned` on 46 of the 52, most where one worker is loaded beyond itself; 4 overlap, and short and
  control p50 on the even cancellable mix are worse (37 against 34, 19 against 15).
- The handoff settings ran with admission from the shared queue and the owned ones without, which does not apply to
  owned tasks.
- Connection moves a request: none under `owned`, 0.09 to 0.32 lending, 0.31 to 0.71 under handoff on `mio` and 0.30 to
  0.68 on `mio-few`. Wake-ups the executor issued a request: 0.06 to 0.67, 0.12 to 0.71, 0.25 to 1.28 and 0.21 to 1.30.
  These are one round of a build that counts, over the server's whole life and divided by all requests sent, warm-up
  included.
- Echo CPU a request, µs, at 50,000 and 100,000 a second: `owned` 6.33 and 6.03, lending 6.38 and 6.07, `mio-few` 6.49
  and 6.23, `mio` 8.33 and 7.80, Tokio 6.29 and 6.25.
- Not shown: anything unpinned or over HTTP. That a socket is on its owner's reactor is covered by the native backend's
  tests, not by these rows.

Raw rows of the HTTP stage trace of 2026-12-25 are not in git: [`linux-stage-trace-archive.tsv`](linux-stage-trace-archive.tsv) gives the archive's hash, revisions, command and where it is: the measuring machine and a copy on the development host.

The same for the measurements of short turns and of queue wait: [`linux-short-turns-archive.tsv`](linux-short-turns-archive.tsv) and [`linux-queue-wait-archive.tsv`](linux-queue-wait-archive.tsv).


The raw samples of the CPU placement study are listed in `linux-placement-archive.tsv`; its scripts and report are in [`traces/placement`](traces/placement). The follow-up by setting is in `linux-stacking-archive.tsv` and [`traces/stacking`](traces/stacking), and the scheduler trace in `linux-sched-trace-archive.tsv` and [`traces/sched-trace`](traces/sched-trace).