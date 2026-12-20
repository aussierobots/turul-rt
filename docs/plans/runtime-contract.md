# Runtime contract and tokio backend

ADR-001 milestone M1 (runtime contract): the contract and its tokio backend, the conformance suite, test macros and examples, and the complete testing of `turul-rt`. Branch `m1/runtime-contract`, cut from `m0/baseline`. Nothing is pushed or merged. M1 changes no framework: no framework is ported until `turul-rt-native` works (the milestone table in ADR-001 says so), and turul-a2a and turul-mcp-framework are untouched until the M3 report on the native backend is approved.

## Scope

In scope, from the maintainer's instruction and the review of the first round:

- `turul-rt` contract surface: `RuntimeHandle` with `current()`, `set_default()` and `enter()`, `TaskScope`, `CancellationToken`, time types, sync types (mpsc), `MaybeSend` and `MaybeSync`, and the one task wrapper that every backend runs.
- `turul-rt-tokio` backend. The only crate allowed to depend on tokio.
- A conformance suite, public behind the `conformance` feature, that reuses the baseline tokio workloads, so each contract figure compares with its baseline counterpart on fig.
- Verification of the own cancellation token: loom models, a property test and a differential test against tokio-util's token.
- `#[turul_rt::test]` and manual virtual time on the tokio backend through tokio's paused clock.
- The per-spawn allocation count against plain tokio, and the cause of the multi-thread `spawn_join` gap.
- Unit tests for every public item, trybuild fixtures for the traits a third party implements, a fixtures crate compiled on both wasm32 targets, six examples under `examples/` that run in the gates, and per-crate coverage.

Not in scope, and recorded as deviations or deferrals in the findings: the free-function facade, `shutdown(grace)`, `spawn_local`, `spawn_blocking`, `TaskBuilder`, `AbortHandle`, `capabilities()`, `RuntimeMetrics`, `broadcast`, `watch`, `Notify`, the `local::` primitives, the backend-independent virtual clock (ADR-008), and the native and wasm backends (M3 and M4).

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
12. **Every public item is tested.** Each public item of `turul-rt` and `turul-rt-tokio` has at least one test or example; the traits a third party implements have compile-pass and compile-fail fixtures; six examples run in `scripts/ci-gates.sh`; coverage is reported per crate (`scripts/coverage.sh`).
13. **The task record is model-checked.** Nine loom models cover completion, abort, the join wake-up, the order of a future's drop against the result, and waker re-registration, and each of nine mutants fails one.
14. **The multi-thread `spawn_join` gap has a measured cause.** `benchmarks/runtime-contract/run_spawn_phases.sh` splits the cost into spawning and joining.

## Known limits

- `broadcast_fanout` is not run. ADR-001 specifies broadcast as an own primitive, which needs invariants, loom, property and cancellation tests. That is a separate slice.
- `idle_memory` parks tasks on `CancellationToken::cancelled()` instead of the baseline's `tokio::sync::Notify`. The per-task cost is therefore that of this design, not of Notify.
- The tokio backend enables `rt`, `rt-multi-thread`, `net` and `time`. The baseline enabled `full`. Runtime paths for spawn and timers are the same; the difference is recorded as a confound.
- Miri runs over the socket-free tests of `turul-rt` (`scripts/check-miri.sh`); the tests that need threads, sockets or timers cannot run under it.
- `JoinHandle` and `CancelledFuture` take no part in tokio's cooperative budget, so a task that polls them in a loop while they stay ready is not forced to yield by tokio.
- The `compile_fail` fixtures record the compiler's messages, which change between compiler releases; regenerate them with `TRYBUILD=overwrite`. A bound error from `#[turul_rt::test(runtime = T)]` for a `T` that is not a `TestRuntime` cannot be a fixture, because a `#[test]` function is not compiled outside a test build; the test macro's own tests show the success cases.
- The wasm32 fixtures are compile checks only: no wasm32 test is run.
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

Where the multi-thread `spawn_join` gap is. Spawn and join split into the time the spawning thread spends creating tasks and the time it spends joining them, on the multi-thread runtime with six workers, median of seven processes. `plain tokio with the contract's allocations` is plain tokio spawning a boxed future that carries an `Arc` shared with the joiner, which is what the contract adds and nothing else. Source: `benchmarks/runtime-contract/spawn-phases.tsv`.

<!-- BEGIN GENERATED: contract-spawn-phases -->
| series | runs | spawn ns per task (median) | spawn min to max | join ns per task (median) | join min to max |
|---|---|---|---|---|---|
| plain tokio | 7 | 164 | 153 to 257 | 36 | 36 to 58 |
| plain tokio with the contracts allocations | 7 | 254 | 247 to 276 | 45 | 44 to 45 |
| contract | 7 | 298 | 290 to 311 | 24 | 23 to 24 |
<!-- END GENERATED: contract-spawn-phases -->

The gap is on the spawning side; joining costs no more than on plain tokio. Carrying the contract's two extra allocations on plain tokio, with none of the wrapper's logic, accounts for about two thirds of the extra spawn cost (90 of 134 ns). The allocations are made on the spawning thread and freed on a worker. The remaining 44 ns is the wrapper's own work on the spawn path. On the current-thread runtime the same extra allocations cost about 11 ns, so the gap is a cross-thread cost. The split is scripted and is kept as a regression benchmark (`benchmarks/runtime-contract/README.md`). The experiments that ruled out other causes were run once by hand on fig and are not scripted; the table below is what they measured. Each is the multi-thread `spawn_join` median of nine processes, in nanoseconds per spawn and join, against the same session's plain-tokio figure of 179; with the contract unchanged it measured 352. | Change to the contract, hand-run | Median ns per spawn and join | Against 352 unchanged |
| --- | --- | --- |
| Output slot as a `Mutex` instead of an `AtomicCell` | 351 | no material change |
| No `catch_unwind` and no handle install | 344 | no material change |
| No registration of the runner's waker | 349 | no material change |
| No clone of the runtime handle into each task | 338 | no material change |
| mimalloc as the allocator in both harnesses | plain tokio 165, contract 407 | the gap did not close (the contract was slower) |
| Plain tokio spawning a boxed future | 196 | the box alone costs 17 over plain tokio's 179 |

The allocation count was already accepted at three against one; this shows the multi-thread cost follows the allocation traffic across threads, not the join or wake path. It is not fixed: the allocations are the accepted cost of keeping `turul-rt` free of `unsafe`; the native backend must reach one allocation per spawn, which removes the cost there.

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
  - `spawn_join`: the contract costs more per task, by 4% on the current-thread flavour and by 91% on the multi-thread flavour (342.5 against 179.5 ns). Cutting the allocations per spawn from four to three, with the shared task record, moved the current-thread figure but not the multi-thread one. The spawn-phase table below separates the cause of the multi-thread gap: it is on the spawning side and follows the two extra allocations, which the spawning thread makes and a worker frees.
  - `mpsc_throughput`: the contract is faster. That is `async-channel` against `tokio::sync::mpsc`, not a benefit of the contract. One consequence is not measured here: `async-channel` does not take part in tokio's cooperative budget, so a task that loops over channel operations that stay ready is not forced to yield by tokio.
  - `idle_memory`: each idle task holds about 146 bytes more through the contract (437.5 against 291.6 on the current-thread flavour, 422.7 against 275.3 on the multi-thread flavour). The 128 bytes of extra allocation per spawn account for most of it. The rest is the token's waiter against `Notify`'s; they are not separated.
  - `runtime_init` and `wake_pingpong` on the current-thread flavour: the contract reads faster. `runtime_init` is a control at about one microsecond, near the clock's resolution. `wake_pingpong` is the channel difference above. Neither is a benefit of the contract.
- With five runs per series the intervals are coarse.

No threshold is set for this half of M1, so none of the differences above is judged acceptable or not. ADR-001 sets its gates for the native backend against tokio's best flavour, not for the contract's own overhead.

Coverage of the runtime crates from every test, with the tokio backend's `test-util` feature on (`scripts/coverage.sh`, per-file table in `docs/plans/coverage.tsv`). `turul-rt-fixtures` is compiled, never run, so it reads 0%. The macros crate is a procedural macro, run by the compiler and not by the tests, so its figure covers only what the test builds exercised. The loom models run under `--cfg loom` and are not part of this figure.

<!-- BEGIN GENERATED: contract-coverage -->
| crate | region coverage | function coverage | line coverage |
|---|---|---|---|
| turul-rt | 97.9% | 100.0% | 98.0% |
| turul-rt-fixtures | 0.0% | 0.0% | 0.0% |
| turul-rt-macros | 73.1% | 100.0% | 74.2% |
| turul-rt-tokio | 95.9% | 100.0% | 100.0% |
<!-- END GENERATED: contract-coverage -->

What the tests do not reach: in `turul-rt-macros`, the error arms, which the trybuild fixtures drive through the compiler, a separate process that the coverage tool does not instrument; in `turul-rt`, two lines of `CancelledFuture::poll` that handle a listener completing while the flag is clear (unreachable, because the flag is set before the event is notified), the failure arms of one conformance helper, which run only when a backend fails a check, and the send-error exit of the ping-pong workload.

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
| Handles and task context | `RuntimeHandle::current()` returns the running task's handle, else the process default; `set_default`; free functions are a facade | `current()`, `try_current()`, `set_default()` and `enter()` are implemented. The free-function facade is not | The wrapper that every backend runs installs the task's handle in a thread-local for each poll and restores the previous one after it. The process default is a `OnceLock`, and on wasm32 a thread-local, because handles are not `Send` there. A future that the wrapper drops (abort, shutdown) is dropped with its handle installed. On a multi-thread tokio worker outside a task's poll, `current()` returns the process default, as the ADR now says |
| Task semantics | `spawn_local`, `spawn_blocking`, `shutdown(grace)` | Not implemented | Later. Dropping the tokio `Runtime` stops its tasks and each ends as `Cancelled`; there is no drain |
| Task semantics | A handle used after its runtime has shut down | Spawning through it completes as `Cancelled`; `sleep_until` panics, which is tokio's behaviour | Not resolved: the ADR's `shutdown(grace)` (line 129) is where post-shutdown behaviour belongs |
| Task semantics | `JoinError` | `Cancelled` and `Panicked(PanicPayload)`, with `is_cancelled`, `is_panic` and `into_panic`. It is no longer `Copy`, `Clone` or `PartialEq`; it is `Send` and `Sync` and converts into `Box<dyn Error + Send + Sync>`. Its `Display` is `task panicked: {message}` when the panic carried a `&str` or `String`, and `task panicked` otherwise | `PanicPayload` holds the payload behind a `Mutex<Option<Box<dyn Any + Send>>>` and, beside it, the message read when the panic was caught (`PanicPayload::message`), both made only on the panic path, so a caller can log the message, or re-raise the payload with `resume_unwind` |
| Task semantics | `JoinHandle` | Polling after `Ready` panics; dropping the handle releases its waker; `is_finished` is true only once the result can be taken | The handle takes no part in tokio's cooperative budget (Known limits) |
| Handles | `AbortHandle` is in the 1.0 surface (line 466) | Not implemented; `JoinHandle::abort` only | Later |
| Cross-cutting | `spawn` instruments the new task with the caller's `tracing` span (line 451); each backend reports a `RuntimeMetrics` snapshot (line 452) | Neither | Later; no `tracing` dependency yet |
| Execution classes | `TaskBuilder`, `TaskClass`, `capabilities()` | Not implemented | Later |
| Sketch | `Backend::spawn(task)`, `spawn_local(task)`, `sleep_until` returns `Pin<Box<dyn RawSleep>>` | `Backend::spawn(task: ErasedTask)` with no return value, and `sleep_until` returns a boxed future | A plain future suffices for sleeping. `Backend` lacks `spawn_local`, `spawn_blocking`, `capabilities`, `shutdown`; ADR-002 decides the final signatures, including a backend-owned task record |
| Per-spawn cost | Two extra allocations on the tokio backend, accepted | Three against one | As the ADR now says. The native backend must reach one |
| Scopes | A scope closes as well as drops; lifetime table of application, service, request, subscription | `TaskScope` cancels on `cancel()` and on drop, and nests with `child()`. No async close, no drain | The lifetime table belongs to the frameworks. A scope cancels tasks at their next poll; it does not wait for them |
| Time model | Intervals with `Skip`, `Delay` and `Burst`; gap behaviour; virtual time | Monotonic and wall clocks through the handle, and `sleep_until`. `web_time` on wasm32-unknown-unknown. Manual virtual time on the tokio backend through its paused clock, which also auto-advances when every task is idle (allowed on the tokio backend); `wall_now` stays real | Intervals and gap behaviour later; the `timeouts-and-intervals` example builds both from `sleep_until`. The backend-independent clock is ADR-008. Rule 2, a cached coarse clock, is a backend option and is not used |
| Synchronisation | `mpsc` bounded and unbounded; `oneshot`; `Mutex`, `RwLock`, `Semaphore`, `Barrier`; `Notify`; `watch`; `broadcast`; `local::*` | Bounded `mpsc` only, over `async-channel` as the ADR names | Later (ADR-007). The benchmarks that need the rest are `broadcast_fanout` only |
| Synchronisation | Every own primitive lands with written invariants, loom tests, property tests, cancellation tests, Miri over every test that can run under it, and differential tests against tokio | `CancellationToken` has written invariants, conformance checks, four loom models, a property test, a differential test against tokio-util and wake-up tests. The task record has nine loom models, run without a pre-emption bound. No cancellation test that drops pending futures. No Miri, as there is no `unsafe` code | The token's loom models use strong references and four pre-emptions (see Known limits), so the model that names a dropped middle token cannot fail for a lost keep-alive; the property and differential tests catch that. Those two compare `is_cancelled` and a fresh `cancelled()` poll, which repeats it; wake-ups are checked by `token_wakeups.rs`, not compared against tokio-util. The task record's loom models substitute a loom `Mutex` for the output slot, which crossbeam's `AtomicCell` guards with a lock from a global table for a payload of this size, and loom's `AtomicWaker` for `atomic-waker`, so the protocol around them is checked, and the primitives themselves are not |
| Confirmation | trybuild fixtures for each user-implemented trait on native and wasm32 | Compile-pass and compile-fail fixtures for `Backend`, `TestRuntime` and the test macro's arguments on native; `turul-rt-fixtures` compiles implementations of both traits (holding a non-`Send` type on wasm32) on both wasm32 targets | No compile-fail fixture runs on wasm32, because trybuild runs on the host |

## Decisions taken in this round

The maintainer's decisions on the first round's findings, and what was done:

- **Allocations: option A.** Two extra allocations per spawn on the tokio backend are accepted; `turul-rt` stays free of `unsafe`. The native backend must reach one, so `Backend::spawn` stays able to take a backend-owned task record (ADR-002 decides the signature). ADR-001 says so.
- **`spawn_join` on the multi-thread flavour:** the cause is measured (see Results). It is not fixed.
- **Loom model of the task record:** written; each of five ordering mutants fails a model.
- **`JoinError` is `Send` and `Sync`;** `JoinHandle` panics when polled after `Ready` and releases its waker when dropped.
- **`PanicPayload` keeps the message** (`&str` or `String` payloads) beside the payload, readable with `message()` and printed by `Display`, so a log line says what panicked.
- **The paused clock may auto-advance** on the tokio backend, and `wall_now` stays real. The test macro documents both.
- **Stale ADR wording** in the repository copy is replaced with the amended text.
- **Deferred:** the `rt-tokio` named feature, to the framework ports.

Still open: deep token nesting recurses in `cancel` and in drop, and `child_token` prunes dead children only when it pushes (neither fixed); the cooperative-budget gap.

From the second review, not changed:

- **`PanicPayload`:** decided (the message is kept and printed). Nothing locks the `Mutex` and the `Option` is never `None`: the lock exists only to make the type `Sync`.
- **`ended` is touched only by whoever owns the task** (`Run::poll` and the drop guard), so it need not be an atomic in the shared record. A relaxed load and store passes every test and model. Left as a swap because moving it changes the guard's shape for no measured gain.
- **`an_abort_after_the_task_finished_does_not_cancel_it` is weak:** no mutant is caught by it alone. It checks that an abort racing the final poll cannot deadlock.
- **Not modelled:** the panic path (it shares `finish`), two concurrent `abort` calls, and the thread-local that holds the task's handle, which loom does not model per thread.

## Checks and their results

Run on fig. The benchmark results are under Results above.

| Success criterion | Command | Result |
| --- | --- | --- |
| 1. No tokio in the runtime crates | `scripts/check-tokio.sh` and `scripts/check-tokio.sh --self-test` | Pass. The feature rule reads who enables each tokio feature, so `turul-rt-tokio` may enable `rt`, `rt-multi-thread`, `net`, `time` and, behind its `test-util` feature, `test-util`, and no other crate may enable anything but `sync` |
| 2. Gates pass | `scripts/ci-gates.sh` | Exit 0 across fourteen gates: rustfmt, build, clippy, tests, the same two with the test clock, the minimum supported Rust version (1.94.1 builds the workspace with `--locked`), both wasm32 targets, `cargo deny` (which bans `anyhow`), the examples, the loom models, and both tokio checks. The framework dev-dependency audit runs as its own CI job (`benchmarks/baseline/devgraph.sh --check`) |
| 3. Conformance passes on both flavours | `cargo test -p turul-rt-tokio` | 14 conformance tests; twelve run their check on the multi-thread and the current-thread runtime, and two are backend-specific |
| 8. Per-spawn allocations | `benchmarks/runtime-contract/run_allocations.sh` | Three against one, accepted (option A). `crates/turul-rt-tokio/tests/allocations.rs` asserts at most two extra, so a regression fails |
| 9. Token verification | `scripts/check-loom.sh`; `cargo test -p turul-rt --test token_properties --test token_wakeups`; `cargo test -p turul-rt-tokio --test token_differential` | Pass: four loom models, one property test, one differential test, two wake-up tests. The suite as a whole was run against broken tokens; no single model catches all of them |
| 10. Task context and abort | `cargo test -p turul-rt --test task_record --test default_handle` | 22 and 1 tests on a hand-driven backend. Mutants were each caught: the handle never installed, the previous handle not restored, the abort flag ignored, no cancellation when the backend drops its tasks, and the waker not released on drop |
| 11. Virtual time | `cargo test -p turul-rt-tokio --features test-util` | 10 tests in `virtual_time.rs`. Ignoring the paused clock in the backend failed four tests; dropping `start_paused` or `worker_threads` in the macro failed four and one |
| 12. Every public item tested | `cargo test --workspace`; `scripts/run-examples.sh`; `scripts/coverage.sh` | Unit tests added for the scope, mpsc, handle, token, markers, test macro, `Runtime` and the benchmark workloads; the coverage table is under Results |
| 13. Task record under loom | `scripts/check-loom.sh` | Nine models pass, with no pre-emption bound (they finish in under a second). Nine mutants each fail a model: join registers after taking the output, abort flag read before the runner waker is registered, joiner woken before the output is stored, delivery flagged before the output is stored, abort flag set after the wake, the result reported before the future is dropped on abort, the same on a backend drop, the joiner's waker registered on the first poll only, the runner's waker registered on the first poll only. A loom deadlock aborts the whole test binary, so a failing model hides the results of the others in it; the gate still fails |
| 14. `spawn_join` cause | `benchmarks/runtime-contract/run_spawn_phases.sh` | The gap is in spawning; see Results |
| Errors | `cargo deny check bans` | Passes. With `anyhow` added as a dev-dependency of `turul-rt-tokio` it fails with `crate 'anyhow = 1.0.105' is explicitly banned`; restored |
| Backend defect found by a check written for it | `sleep_belongs_to_its_own_runtime` | Failed before the fix (a sleep created outside a runtime panicked, and one created inside another runtime would bind to that one); passes after `sleep_until` enters its own runtime |
| Independent review, round 2 | An Opus review agent read the loom model, `JoinError` and `JoinHandle`, ran extra loom models and mutants in a copy | Fixed with a model that failed under its mutant first: the result could be reported before the future was dropped, on abort and on a backend drop (two mutants survived every model and test); a waker registered on the first poll only survived for the joiner and for the runner. Corrected: the "lock-free" slot claim (`AtomicCell` takes a lock for this payload), the `Register` and `JoinHandle::poll` docs, and the stale candidate causes of the `spawn_join` gap. Loom's substitution of a `Mutex` for the slot and its `AtomicWaker` were reviewed against the real ones and hide no ordering bug. Recorded, not changed: see the list under Decisions |
| Independent review, round 1 | An Opus review agent read the task wrapper, the allocation claim and the token tests, and ran probes and mutants in a copy | Fixed with a test that failed first: `is_finished` could be true before the output was stored; a future dropped on abort or by its backend ran without its handle and a panicking destructor escaped; `EnterGuard` was `Send`; `cancel` woke waiters while holding the children lock. Corrected in this document: the loom bound, the `AtomicCell` lock claim, the ADR line citations and the description of option B |

## Executor form of a spawn

`Backend::executor` lets a backend lend an `async_executor::Executor`, and the task record is the executor's (ADR-002). Measured with dhat on `turul-rt-native`, which owns an executor (`crates/turul-rt/tests/executor_allocations.rs`, 10,000 spawns): executor form 10,334 blocks (1.03 per spawn; the executor's unbounded queue allocates a 31-slot block every 31 pushes), wrapped form 20,012 (2.00).

Mutants of the executor handle, each run against `turul-rt-native`'s `tasks` and `conformance` tests; every one fails a test or hangs one (a hang is a failure here): abort never polls the cancellation; `is_finished` polls with a waker that does nothing; the cancelling state forgets the last waker; `is_finished` never polls the cancellation; an abort that finds the task finished discards the output; dropping the handle cancels instead of detaching; the future drops without the task's handle current. A review found that aborting a finished task let `is_finished` report false for a moment; `a_finished_task_never_reports_unfinished_while_it_is_aborted` fails without the fix.

Not covered: loom cannot model `async-task`; Miri covers the executor form single-threaded only.
