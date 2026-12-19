# Runtime contract and tokio backend

The first half of ADR-001 milestone M1 (runtime contract): the contract and its tokio backend, without the framework ports. Branch `m1/runtime-contract`, cut from `m0/baseline`. Nothing is pushed or merged. turul-a2a and turul-mcp-framework are read-only and unchanged; their ports are the second half of M1 and need the maintainer's go-ahead.

## Scope

In scope, from the maintainer's instruction and the review of the first round:

- `turul-rt` contract surface: `RuntimeHandle` with `current()`, `set_default()` and `enter()`, `TaskScope`, `CancellationToken`, time types, sync types (mpsc), `MaybeSend` and `MaybeSync`, and the one task wrapper that every backend runs.
- `turul-rt-tokio` backend. The only crate allowed to depend on tokio.
- A conformance suite, public behind the `conformance` feature, that reuses the baseline tokio workloads, so each contract figure compares with its baseline counterpart on fig.
- Verification of the own cancellation token: loom models, a property test and a differential test against tokio-util's token.
- `#[turul_rt::test]` and manual virtual time on the tokio backend through tokio's paused clock.
- The per-spawn allocation count against plain tokio.

Not in scope, and recorded as deviations or deferrals in the findings: the free-function facade, `shutdown(grace)`, `spawn_local`, `spawn_blocking`, `TaskBuilder`, `AbortHandle`, `capabilities()`, `RuntimeMetrics`, `broadcast`, `watch`, `Notify`, the `local::` primitives, the backend-independent virtual clock (ADR-008), trybuild fixtures, and the native and wasm backends (M3 and M4).

## Success criteria

Defined before any code. Each is checked by a command, and the result is recorded in this document (findings) and `benchmarks/runtime-contract/` (raw data).

1. **No tokio in the runtime crates.** `scripts/check-tokio.sh` passes. `turul-rt` has no `tokio` in its normal graph, and `#![forbid(unsafe_code)]` holds.
2. **Gates pass.** `scripts/ci-gates.sh` exits 0: rustfmt, build, clippy with `-D warnings` on all targets, tests, the same two with the tokio backend's `test-util` feature, the minimum supported Rust version (1.94), the wasm32-unknown-unknown and wasm32-wasip2 checks of the four-crate list, `cargo deny` (which bans `anyhow`), the loom models, and both tokio checks.
3. **Conformance suite passes on the tokio backend** in multi-thread and current-thread flavours. It covers: spawn and join returns each output; abort gives `JoinError::Cancelled`, and aborting a finished task is a no-op whose output is still returned; a panic gives `JoinError::Panicked` with its payload; every poll of a task sees that task's handle through `RuntimeHandle::current()`; dropping a `JoinHandle` detaches; a scope drop cancels its tasks; parent cancel reaches children at every depth, including below tokens that were dropped, and child cancel does not reach the parent; a token cancelled before `cancelled()` resolves at once; mpsc is FIFO, applies back-pressure at capacity, and closes only when the last sender drops; abort works on a task that has not run and on one that is parked; the monotonic clock advances across a sleep and a sleep never fires early.
4. **Workloads run through the contract on fig.** `benchmarks/runtime-contract/` runs the seven workloads that this half covers (spawn_join, wake_pingpong, mpsc_throughput, timer_accuracy, cancel_latency, idle_memory, runtime_init) with the same parameters, flavours and run count as the M0 baseline harness, on fig, and records the host with the results. The plain-tokio baseline is measured again in the same session, interleaved with the contract runs.
5. **Comparison is generated, not typed.** Every contract figure, and every comparison with plain tokio, comes from a script. The findings tables are rendered from TSV. Overhead is reported with bootstrap confidence intervals. Where a contract interval does not overlap its baseline interval, the findings say so and name the cost. No threshold is invented; ADR-001 sets none for this step.
6. **Deviations are listed.** Every place the implementation differs from ADR-001 is recorded, with the reason, in the findings. ADR-001 is edited only where the maintainer's amended decisions say so; every other difference is recorded here.
7. **Versioning and changelog.** The workspace stays at `0.0.1`, with the change recorded under `## [Unreleased]` in CHANGELOG.md. Nothing is published or deployed, so no bump is made. The choice is stated in the changelog entry.
8. **Per-spawn cost.** At most one allocation more per spawn and join than plain tokio, counted with a counting allocator (`benchmarks/runtime-contract/run_allocations.sh`). **Not met**: three against one. The reasons and the options are under "ADR-001 points that need a decision".
9. **The token is verified beyond the conformance checks.** A loom model, a property test over create, clone, cancel and drop sequences, and a differential test against tokio-util's token, each shown to fail on a broken token.
10. **Task context and abort are tested without a runtime.** A hand-driven backend checks nested install and restore of the handle, restoration after a panic, abort before the first poll and of a parked task, abort after finish, and cancellation when the backend drops its tasks.
11. **Virtual time.** `#[turul_rt::test(runtime = ..., start_paused)]` runs a test on tokio's paused clock, and `advance` moves it.

## Known limits

- `broadcast_fanout` is not run. ADR-001 specifies broadcast as an own primitive, which needs invariants, loom, property and cancellation tests. That is a separate slice.
- `idle_memory` parks tasks on `CancellationToken::cancelled()` instead of the baseline's `tokio::sync::Notify`. The per-task cost is therefore that of this design, not of Notify.
- The tokio backend enables `rt`, `rt-multi-thread`, `net` and `time`. The baseline enabled `full`. Runtime paths for spawn and timers are the same; the difference is recorded as a confound.
- Miri is not run: `turul-rt` and `turul-rt-tokio` contain no `unsafe` code.
- The loom models keep children alive with strong references, because loom has no `Weak`, and explore at most four pre-emptions, because the three-thread model grows quickly (four takes seconds; five about a minute; six about three minutes; no failure appeared up to six). They check how a cancel races a registration or a waiter; they do not check when a token is freed.
- `start_paused` moves only the monotonic clock. `wall_now` still reads the real wall clock.

## Results

Host and toolchain record, from `benchmarks/runtime-contract/env.tsv`:

<!-- BEGIN GENERATED: contract-env -->
| key | value |
|---|---|
| os | macOS 27.3 |
| kernel | Darwin 27.3.0 arm64 |
| hostname | fig.local |
| computer_name | fig |
| hw_model | Mac17,14 |
| cpu | Apple M5 Max |
| logical_cpus | 18 |
| performance_cores | 6 |
| memory_bytes | 68719476736 |
| rustc_stable | rustc 1.100.1 (20ddd0171 2026-11-25) |
| rustc_nightly | rustc 1.102.0-nightly (781473635 2026-12-17) |
| cargo_stable | cargo 1.100.1 (3acc79c0c 2026-11-05) |
<!-- END GENERATED: contract-env -->

Heap allocations per spawn and join on the current-thread runtime, counted with a counting allocator (dhat) over 10,000 spawns after a warm-up. `contract_without_backend` is the contract's own cost: a backend that drops every task. Source: `benchmarks/runtime-contract/allocations.tsv`.

<!-- BEGIN GENERATED: contract-allocations -->
| series | allocations per spawn and join | bytes per spawn and join |
|---|---|---|
| plain_tokio | 1.00 | 128 |
| contract | 3.00 | 256 |
| contract_without_backend | 2.00 | 128 |
<!-- END GENERATED: contract-allocations -->

Contract against plain tokio, measured in the same session, five independent processes per series, six workers on the multi-thread flavour. Medians with 95% bootstrap intervals over the per-run medians. `ratio` is contract over baseline; for `mpsc_throughput` higher is better, for every other series lower is better. Source: `benchmarks/runtime-contract/comparison.tsv`.

<!-- BEGIN GENERATED: contract-comparison -->
| workload | flavour | unit | baseline median | baseline 95% CI | contract median | contract 95% CI | ratio | intervals overlap |
|---|---|---|---|---|---|---|---|---|
| cancel_latency | ct | us_to_observe | 16.98 | 16.94 to 17.25 | 17.25 | 17.04 to 17.54 | 1.016 | yes |
| cancel_latency | mt | us_to_observe | 21.29 | 20.77 to 22.15 | 20.98 | 19.5 to 21.33 | 0.985 | yes |
| idle_memory | ct | bytes_per_idle_task | 291.6 | 291.6 to 293.3 | 437.5 | 432.5 to 442.4 | 1.500 | no |
| idle_memory | mt | bytes_per_idle_task | 275.3 | 275.3 to 276.9 | 422.7 | 419.4 to 427.6 | 1.535 | no |
| mpsc_throughput | ct | msgs_per_s | 8.696e+06 | 8.613e+06 to 8.736e+06 | 2.59e+07 | 2.56e+07 to 2.79e+07 | 2.978 | no |
| mpsc_throughput | mt | msgs_per_s | 8.759e+06 | 8.675e+06 to 9.016e+06 | 2.162e+07 | 2.147e+07 to 2.201e+07 | 2.468 | no |
| runtime_init | ct | us | 1.292 | 1.25 to 1.5 | 0.875 | 0.8125 to 0.917 | 0.677 | no |
| runtime_init | mt | us | 42.77 | 37.75 to 98 | 60.92 | 36.5 to 77.21 | 1.424 | yes |
| spawn_join | ct | ns_per_task | 289.9 | 287.4 to 291 | 300.8 | 295.2 to 308.6 | 1.038 | no |
| spawn_join | mt | ns_per_task | 179.5 | 177.2 to 199.2 | 342.5 | 339.6 to 402.5 | 1.908 | no |
| timer_accuracy | ct | ms_late | 1.511 | 1.511 to 1.512 | 1.512 | 1.512 to 1.514 | 1.001 | yes |
| timer_accuracy | mt | ms_late | 1.525 | 1.525 to 1.527 | 1.526 | 1.525 to 1.529 | 1.001 | yes |
| wake_pingpong | ct | ns_per_roundtrip | 1.198e+04 | 1.17e+04 to 1.202e+04 | 1.141e+04 | 1.127e+04 to 1.167e+04 | 0.952 | no |
| wake_pingpong | mt | ns_per_roundtrip | 6864 | 6735 to 7021 | 6969 | 6885 to 7347 | 1.015 | yes |
<!-- END GENERATED: contract-comparison -->

Reading the table, in both flavours unless stated:

- **Intervals overlap** for `cancel_latency`, `timer_accuracy`, and `runtime_init` and `wake_pingpong` on the multi-thread flavour: no difference larger than the spread across runs is shown.
  - `runtime_init` builds the tokio runtime before any handle exists, so it is a control and not a measure of the contract.
  - `cancel_latency` compares the own `CancellationToken` with tokio-util's, plus the contract's `JoinHandle` wait. It shows no difference at this resolution.
  - `timer_accuracy` reads the same for both harnesses in this session. Lateness on fig is not stable between sessions: the baseline summary recorded earlier (`benchmarks/baseline/micro-summary.tsv`) has a lower bound near 1.26 ms for this series, against about 1.51 ms here. Only a same-session comparison means anything, which is why the baseline is measured beside the contract.
- **Intervals do not overlap** for `spawn_join`, `mpsc_throughput`, `idle_memory`, and `runtime_init` and `wake_pingpong` on the current-thread flavour.
  - `spawn_join`: the contract costs more per task, by 4% on the current-thread flavour and by 91% on the multi-thread flavour (342.5 against 179.5 ns). Cutting the allocations per spawn from four to three, with the shared task record, moved the current-thread figure but not the multi-thread one. The cause of the multi-thread gap is not separated. Candidates, none tested: the two allocations that tokio does not make are freed on a different thread from the one that made them; `AtomicCell` takes crossbeam's striped lock for every output, because the stable crossbeam has no lock-free path for these sizes; the task registers its waker on every poll.
  - `mpsc_throughput`: the contract is faster. That is `async-channel` against `tokio::sync::mpsc`, not a benefit of the contract. One consequence is not measured here: `async-channel` does not take part in tokio's cooperative budget, so a task that loops over channel operations that stay ready is not forced to yield by tokio.
  - `idle_memory`: each idle task holds about 146 bytes more through the contract (437.5 against 291.6 on the current-thread flavour, 422.7 against 275.3 on the multi-thread flavour). The 128 bytes of extra allocation per spawn account for most of it. The rest is the token's waiter against `Notify`'s; they are not separated.
  - `runtime_init` and `wake_pingpong` on the current-thread flavour: the contract reads faster. `runtime_init` is a control at about one microsecond, near the clock's resolution. `wake_pingpong` is the channel difference above. Neither is a benefit of the contract.
- With five runs per series the intervals are coarse.

No threshold is set for this half of M1, so none of the differences above is judged acceptable or not. ADR-001 sets its gates for the native backend against tokio's best flavour, not for the contract's own overhead.

## Differences between the contract harness and the baseline harness

The contract harness (`benchmarks/runtime-contract/harness`) and the baseline harness (`benchmarks/baseline/tokio-baseline`) run the same workloads with the same parameters, in the same session, back to back for each series, alternating which goes first. They differ as follows, so a ratio is the cost of the contract plus these differences, not the contract alone. The differences are not separated here.

| Difference | Affects |
| --- | --- |
| The contract's mpsc is a newtype over `async-channel`; the baseline uses `tokio::sync::mpsc` | `mpsc_throughput`, `wake_pingpong` |
| Every contract spawn allocates the boxed erased future and the task record shared with its `JoinHandle`, besides tokio's own task; plain tokio allocates one task | `spawn_join`, `idle_memory` |
| The contract's idle tasks park on `CancellationToken::cancelled()`; the baseline parks on `tokio::sync::Notify` | `idle_memory` |
| The contract's token is the own implementation on `event-listener`; the baseline's is `tokio_util::sync::CancellationToken`. The token is the primitive under test, but the timed wait also goes through the contract's `JoinHandle` | `cancel_latency` |
| Every poll of a contract task installs its handle, registers its waker, checks the abort flag and catches panics; tokio's task does none of these | `spawn_join`, every series that runs a spawned task |
| The tokio backend enables `rt`, `rt-multi-thread`, `net` and `time`; the baseline enables `full` | All; the spawn and timer paths are the same code |
| `wake_pingpong` creates one echo task per 5,000-round batch; the baseline creates one per process | `wake_pingpong` |
| The contract times channel construction (the 1,024 slots are allocated up front) and checks every received value; the baseline builds the channel before starting its clock and only counts | `mpsc_throughput` |
| The contract sleeps until `start + duration` from one clock read; the baseline calls `sleep(duration)`, which takes its deadline when the sleep is created | `timer_accuracy` |
| `broadcast_fanout` is not run: the contract has no broadcast | None |

## Deviations from ADR-001

Each row is a place the implementation differs from it, with the reason. Rows that say "later" are deferrals this half of M1 does not cover; none is a decision to drop the item.

| ADR-001 section | ADR-001 says | Implemented | Reason and consequence |
| --- | --- | --- | --- |
| Handles and task context | `RuntimeHandle::current()` returns the running task's handle, else the process default; `set_default`; free functions are a facade | `current()`, `try_current()`, `set_default()` and `enter()` are implemented. The free-function facade is not | The wrapper that every backend runs installs the task's handle in a thread-local for each poll and restores the previous one after it. The process default is a `OnceLock`, and on wasm32 a thread-local, because handles are not `Send` there. ADR-001 line 114 also says "there is no thread-local override"; the wrapper's thread-local is that mechanism, not an override, and the sentence needs rewording |
| Task semantics | `spawn_local`, `spawn_blocking`, `shutdown(grace)` | Not implemented | Later. Dropping the tokio `Runtime` stops its tasks and each ends as `Cancelled`; there is no drain |
| Task semantics | A handle used after its runtime has shut down | Spawning through it completes as `Cancelled`; `sleep_until` panics, which is tokio's behaviour | Not resolved: the ADR's `shutdown(grace)` (line 129) is where post-shutdown behaviour belongs |
| Task semantics | `JoinError` | `Cancelled` and `Panicked(Box<dyn Any + Send>)`, with `is_cancelled`, `is_panic` and `into_panic`. It is no longer `Copy`, `Clone` or `PartialEq`, and it is not `Sync` | The payload is kept so a caller can re-raise it with `resume_unwind`, as the review asked. Because it is not `Sync`, it does not convert into `Box<dyn Error + Send + Sync>` |
| Handles | `AbortHandle` is in the 1.0 surface (line 466) | Not implemented; `JoinHandle::abort` only | Later |
| Cross-cutting | `spawn` instruments the new task with the caller's `tracing` span (line 451); each backend reports a `RuntimeMetrics` snapshot (line 452) | Neither | Later; no `tracing` dependency yet |
| Execution classes | `TaskBuilder`, `TaskClass`, `capabilities()` | Not implemented | Later |
| Sketch | `Backend::spawn(task, ctx)` with a `RawTask` and `poll_end`, `current_context`, `sleep_until` returns `Pin<Box<dyn RawSleep>>` | `Backend::spawn(task: ErasedTask)` with no return value, and `sleep_until` returns a boxed future | The context, the output slot, the abort flag and panic capture belong to the wrapper in `turul-rt`, so a backend only runs a future and `RawTask`, `ctx` and `current_context` are gone. The ADR sketch at lines 183 to 189 still shows the old shape. `Backend` also lacks `spawn_local`, `spawn_blocking`, `capabilities`, `shutdown` |
| Per-spawn cost | At most one extra allocation (lines 195, 490) | Two extra: three against one | See the decision list below |
| Scopes | A scope closes as well as drops; lifetime table of application, service, request, subscription | `TaskScope` cancels on `cancel()` and on drop, and nests with `child()`. No async close, no drain | The lifetime table belongs to the frameworks. A scope cancels tasks at their next poll; it does not wait for them |
| Time model | Intervals with `Skip`, `Delay` and `Burst`; gap behaviour; virtual time | Monotonic and wall clocks through the handle, and `sleep_until`. `web_time` on wasm32-unknown-unknown. Manual virtual time on the tokio backend through its paused clock | Intervals and gap behaviour later. The paused clock auto-advances when every task is idle, which the ADR lists as the later "auto-advance" mode; it moves the monotonic clock only, not `wall_now`. The backend-independent clock is ADR-008. Rule 2, a cached coarse clock, is a backend option and is not used |
| Synchronisation | `mpsc` bounded and unbounded; `oneshot`; `Mutex`, `RwLock`, `Semaphore`, `Barrier`; `Notify`; `watch`; `broadcast`; `local::*` | Bounded `mpsc` only, over `async-channel` as the ADR names | Later (ADR-007). The benchmarks that need the rest are `broadcast_fanout` only |
| Synchronisation | Every own primitive lands with written invariants, loom tests, property tests, cancellation tests, Miri for `unsafe` code, and differential tests against tokio | `CancellationToken` has written invariants, conformance checks, four loom models, a property test and a differential test against tokio-util. No cancellation test that drops pending futures. No Miri, as there is no `unsafe` code | The loom models use strong references and four pre-emptions (see Known limits), so the model that names a dropped middle token cannot fail for a lost keep-alive; the property and differential tests catch that. Those two compare `is_cancelled` and a fresh `cancelled()` poll, which repeats it, after each step of one thread. Wake-ups are checked by `token_wakeups.rs`, not compared against tokio-util |
| Synchronisation | The task record is an own primitive: loom tests, and Miri for any `unsafe` (line 261) | The task record has no loom model. Its single-threaded tests do not detect a wake-up lost to a wrong ordering: three such mutants (join registers after taking the output, abort flag read before the runner waker is registered, joiner woken before the output is stored) all passed the suite | Not met. The orderings are reasoned and reviewed, not model-checked. A loom model needs `cfg(loom)` shims for `AtomicCell` and `AtomicWaker` |
| Backend | Worker threads are inside the runtime | On the multi-thread tokio backend a worker thread has no current handle outside a turul task's poll, so a drop that runs elsewhere, or a plain `tokio::spawn` task, sees none. The current-thread flavour enters the handle in `block_on` | Not fixed. A future that is dropped by a task's wrapper now sees its handle; the rest needs `on_thread_start` |
| Task semantics | Polling a `JoinHandle` after it returned `Ready` | Returns `Pending` forever; tokio panics. A dropped `JoinHandle` keeps its waker until the task ends. `JoinHandle` and `CancelledFuture` take no part in tokio's cooperative budget | Not fixed |
| Confirmation | trybuild fixtures for each user-implemented trait on native and wasm32 | Not written. `turul-rt` compiles on both wasm32 targets | Later. `Backend` and `TestRuntime` are public traits that third parties may implement and carry `MaybeSend` or are native only, so they need fixtures. The `#[turul_rt::test]` error messages have no compile-fail test |

## ADR-001 points that need a decision

Places where ADR-001's wording cannot be met as written, or rests on something the implementation contradicts.

- **Per-spawn cost (lines 195, 490): three allocations against one, not two.** The ADR's target after the review is at most one more than plain tokio. The floor in safe code is two more, and `turul-rt` forbids `unsafe` outside `turul-rt-native`.
  - Two allocations are the contract's own: the erased future (a `Box`, because `Backend::spawn` is a virtual call and cannot be generic over the future) and the state shared by the task and its `JoinHandle` (output slot, wakers, abort flag). The third is tokio's task.
  - The shared state cannot hold the future without unsafe pin projection. tokio and `async-task` do that with `unsafe`; `async-task` also cannot run on tokio without an allocation per wake or a second scheduler.
  - Inline storage for small futures (a `StackFuture` style) was rejected: it enlarges every tokio task cell and falls back to a `Box` for the large futures that real handlers produce.
  - Three ways forward, none taken: **(A)** accept two extra and amend the target; **(B)** permit an `unsafe` task record in `turul-rt`, which the ADR confines to `turul-rt-native`. That alone is not enough: while `ErasedTask` is a `Pin<Box<dyn Future>>` no single allocation can exist, so `Backend::spawn` would also take a reference-counted erased task, run on tokio through a thin wrapper future, giving two allocations in all; **(C)** inline small futures and accept the larger tokio cell.
  - Finding on the way: `std::sync::Mutex` allocates 64 bytes on its first lock on macOS (the pthread mutex is boxed), so a mutex-guarded output slot would have added a fourth allocation on fig that would not appear on Linux. The slot is an `AtomicCell` instead.
- **`is_cancelled` as one atomic load (line 230).** That forces eager propagation: a parent flags every descendant when it cancels, so each child must be registered with its parent. The ADR now accepts it and states the dropped-intermediate rule. Deep nesting recurses in `cancel` and in drop (reported at 20,000 levels on a 256 KiB stack, not re-verified), and `child_token` prunes dead children only when it pushes, so it costs time proportional to the live children. Neither is fixed.
- **Virtual time (lines 213 to 216).** The ADR lists manual advance first and auto-advance later. tokio's paused clock has both together: a test that awaits a timer without advancing completes at once. A test written against it can therefore pass where the manual-only clock of ADR-008 would block. `wall_now` is not virtual.
- **Wording that no longer matches the code**, left unedited because the repository copy is not rewritten without a decision: line 114 ("no thread-local override"), the `Backend` sketch at lines 183 to 189 (`ctx`, `RawTask`, `current_context`), and line 195 (`ErasedTask` as "a boxed future plus its output slot").
- **`JoinError` is not `Sync`** because it carries the panic payload as the review specified, so it does not convert into `Box<dyn Error + Send + Sync>`. Callers that want that box must map it.
- **The `rt-tokio` named feature** (CLAUDE.md, Dependencies) is not decided: the backend is a crate and a `test-util` feature, and how a framework selects it by default is left to the ports.

## Checks and their results

Run on fig. The benchmark results are under Results above.

| Success criterion | Command | Result |
| --- | --- | --- |
| 1. No tokio in the runtime crates | `scripts/check-tokio.sh` and `scripts/check-tokio.sh --self-test` | Pass. The feature rule reads who enables each tokio feature, so `turul-rt-tokio` may enable `rt`, `rt-multi-thread`, `net`, `time` and, behind its `test-util` feature, `test-util`, and no other crate may enable anything but `sync` |
| 2. Gates pass | `scripts/ci-gates.sh` | Exit 0 across thirteen gates, including the minimum supported Rust version (1.94.1 builds the workspace with `--locked`), both wasm32 targets with `thiserror`, the loom models and the `anyhow` ban |
| 3. Conformance passes on both flavours | `cargo test -p turul-rt-tokio` | 14 tests; twelve run their check on the multi-thread and the current-thread runtime, and two are backend-specific (`sleep_belongs_to_its_own_runtime`, `block_on_makes_the_runtime_current`) |
| 8. Per-spawn allocations | `benchmarks/runtime-contract/run_allocations.sh` | Not met: 3.00 against 1.00. `crates/turul-rt-tokio/tests/allocations.rs` asserts at most two extra, so a regression fails |
| 9. Token verification | `scripts/check-loom.sh`; `cargo test -p turul-rt --test token_properties --test token_wakeups`; `cargo test -p turul-rt-tokio --test token_differential` | Pass: four loom models, one property test, one differential test, two wake-up tests. The suite as a whole was run against broken tokens; no single model catches all of them. A child with no parent link failed the property and differential tests. A cancel that did not recurse failed the property test and the conformance checks. A child that ignored an already-cancelled parent failed a loom model. A waiter that did not re-check after registering deadlocked two loom models |
| 10. Task context and abort | `cargo test -p turul-rt --test task_record --test default_handle` | 13 tests on a hand-driven backend. Four mutants were each caught: the handle never installed (two tests failed), the previous handle not restored (two), the abort flag ignored (two), no cancellation when the backend drops its tasks (one) |
| 11. Virtual time | `cargo test -p turul-rt-tokio --features test-util` | 10 tests in `virtual_time.rs`. Ignoring the paused clock in the backend failed four tests; dropping `start_paused` or `worker_threads` in the macro failed four and one |
| Errors | `cargo deny check bans` | Passes. With `anyhow` added as a dev-dependency of `turul-rt-tokio` it fails with `crate 'anyhow = 1.0.105' is explicitly banned`; restored |
| Backend defect found by a check written for it | `sleep_belongs_to_its_own_runtime` | Failed before the fix (a sleep created outside a runtime panicked, and one created inside another runtime would bind to that one); passes after `sleep_until` enters its own runtime |
| Independent review | An Opus review agent read the task wrapper, the allocation claim and the token tests, and ran probes and mutants in a copy | Fixed with a test that failed first: `is_finished` could be true before the output was stored (6 in 2,000,000 polls pending; now a separate flag set after the store); a future dropped on abort or by its backend ran without its handle and a panicking destructor escaped (now dropped with the handle installed, inside `catch_unwind`); `EnterGuard` was `Send` (now not); `cancel` woke waiters while holding the children lock, so a waker that used the token deadlocked (now woken after the unlock). Corrected in this document: the loom bound, the `AtomicCell` lock claim, the ADR line citations and the description of option B. Recorded above, not fixed: no loom model for the task record, worker threads without a handle, the `JoinHandle` edge cases |
