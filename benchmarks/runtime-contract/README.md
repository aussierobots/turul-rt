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
