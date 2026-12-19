# Runtime contract and tokio backend

The first half of ADR-001 milestone M1 (runtime contract): the contract and its tokio backend, without the framework ports. Branch `m1/runtime-contract`, cut from `m0/baseline`. Nothing is pushed or merged. turul-a2a and turul-mcp-framework are read-only and unchanged; their ports are the second half of M1 and need the maintainer's go-ahead.

## Scope

In scope, from the maintainer's instruction:

- `turul-rt` contract surface: `RuntimeHandle`, `TaskScope`, `CancellationToken`, time types, sync types (mpsc), `MaybeSend` and `MaybeSync`.
- `turul-rt-tokio` backend. The only crate allowed to depend on tokio.
- A conformance suite that reuses the M0 tokio-baseline workloads, so each contract figure compares with its M0 counterpart on fig.

Not in scope, and recorded as deviations or deferrals in the findings: `RuntimeHandle::current()`, `set_default`, the free-function facade, per-task context, `shutdown(grace)`, `spawn_local`, `spawn_blocking`, `TaskBuilder`, `capabilities()`, `RuntimeMetrics`, `broadcast`, `watch`, `Notify`, the `local::` primitives, the test macros with virtual time, and the native and wasm backends (M3 and M4).

## Success criteria

Defined before any code. Each is checked by a command, and the result is recorded in this document (findings) and `benchmarks/runtime-contract/` (raw data).

1. **No tokio in the runtime crates.** `scripts/check-tokio.sh` passes. `turul-rt` has no `tokio` in its normal graph, and `#![forbid(unsafe_code)]` holds.
2. **Gates pass.** `scripts/ci-gates.sh` exits 0: rustfmt, build, clippy with `-D warnings` on all targets, tests, the wasm32-unknown-unknown and wasm32-wasip2 checks of the four-crate list, `cargo deny`, and both tokio checks.
3. **Conformance suite passes on the tokio backend** in multi-thread and current-thread flavours. It covers: spawn and join returns each output; abort gives `JoinError::Cancelled`; a panic gives `JoinError::Panicked`; dropping a `JoinHandle` detaches; a scope drop cancels its tasks; parent cancel reaches children at every depth, including below tokens that were dropped, and child cancel does not reach the parent; a token cancelled before `cancelled()` resolves at once; mpsc is FIFO, applies back-pressure at capacity, and closes only when the last sender drops; abort works on a task that has not run and on one that is parked; the monotonic clock advances across a sleep and a sleep never fires early.
4. **Workloads run through the contract on fig.** `benchmarks/runtime-contract/` runs the seven workloads that this half covers (spawn_join, wake_pingpong, mpsc_throughput, timer_accuracy, cancel_latency, idle_memory, runtime_init) with the same parameters, flavours and run count as the M0 baseline harness, on fig, and records the host with the results. The plain-tokio baseline is measured again in the same session, interleaved with the contract runs.
5. **Comparison is generated, not typed.** Every contract figure, and every comparison with plain tokio, comes from a script. The findings tables are rendered from TSV. Overhead is reported with bootstrap confidence intervals. Where a contract interval does not overlap its baseline interval, the findings say so and name the cost. No threshold is invented; ADR-001 sets none for this step.
6. **Deviations are listed.** Every place the implementation differs from ADR-001 is recorded, with the reason, in the findings. ADR-001 is not edited, apart from the authorised Platforms and Lambda edits already on `m0/baseline`.
7. **Versioning and changelog.** The workspace stays at `0.0.1`, with the change recorded under `## [Unreleased]` in CHANGELOG.md. Nothing is published or deployed, so no bump is made. The choice is stated in the changelog entry.

## Known limits

- `broadcast_fanout` is not run. ADR-001 specifies broadcast as an own primitive, which needs invariants, loom, property and cancellation tests. That is a separate slice.
- `idle_memory` parks tasks on `CancellationToken::cancelled()` instead of M0's `tokio::sync::Notify`. The per-task cost is therefore that of this design, not of Notify. The findings state this.
- The tokio backend enables `rt`, `rt-multi-thread`, `net` and `time`. M0 enabled `full`. Runtime paths for spawn and timers are the same; the difference is recorded as a confound.
- Loom, proptest and Miri are not run. The contract has no `unsafe` code. See the deviations for the own-primitive verification set.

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

Contract against plain tokio, measured in the same session, five independent processes per series, six workers on the multi-thread flavour. Medians with 95% bootstrap intervals over the per-run medians. `ratio` is contract over baseline; for `mpsc_throughput` higher is better, for every other series lower is better. Source: `benchmarks/runtime-contract/comparison.tsv`.

<!-- BEGIN GENERATED: contract-comparison -->
| workload | flavour | unit | baseline median | baseline 95% CI | contract median | contract 95% CI | ratio | intervals overlap |
|---|---|---|---|---|---|---|---|---|
| cancel_latency | ct | us_to_observe | 17.9 | 17.5 to 18.38 | 18.04 | 17.92 to 18.21 | 1.008 | yes |
| cancel_latency | mt | us_to_observe | 21.71 | 20.19 to 22.15 | 21.42 | 19.77 to 21.88 | 0.987 | yes |
| idle_memory | ct | bytes_per_idle_task | 293.3 | 291.6 to 293.3 | 537.4 | 532.5 to 540.7 | 1.832 | no |
| idle_memory | mt | bytes_per_idle_task | 275.3 | 275.3 to 278.5 | 530.8 | 522.6 to 532.5 | 1.928 | no |
| mpsc_throughput | ct | msgs_per_s | 8.602e+06 | 8.576e+06 to 8.702e+06 | 2.545e+07 | 2.365e+07 to 2.683e+07 | 2.959 | no |
| mpsc_throughput | mt | msgs_per_s | 8.957e+06 | 8.761e+06 to 9.035e+06 | 2.304e+07 | 2.24e+07 to 2.979e+07 | 2.572 | no |
| runtime_init | ct | us | 1.292 | 1.25 to 2.083 | 0.8955 | 0.834 to 1.291 | 0.693 | yes |
| runtime_init | mt | us | 61.96 | 42.85 to 96.9 | 86.15 | 42.02 to 94.98 | 1.390 | yes |
| spawn_join | ct | ns_per_task | 291.2 | 289.8 to 291.3 | 330.7 | 328.8 to 337.9 | 1.136 | no |
| spawn_join | mt | ns_per_task | 181 | 177.4 to 199.2 | 344.4 | 322.4 to 373.4 | 1.903 | no |
| timer_accuracy | ct | ms_late | 1.512 | 1.512 to 1.513 | 1.514 | 1.513 to 1.514 | 1.001 | yes |
| timer_accuracy | mt | ms_late | 1.526 | 1.524 to 1.527 | 1.528 | 1.526 to 1.528 | 1.001 | yes |
| wake_pingpong | ct | ns_per_roundtrip | 1.191e+04 | 1.177e+04 to 1.208e+04 | 1.151e+04 | 1.146e+04 to 1.192e+04 | 0.966 | yes |
| wake_pingpong | mt | ns_per_roundtrip | 6879 | 6805 to 6918 | 6985 | 6914 to 7026 | 1.015 | yes |
<!-- END GENERATED: contract-comparison -->

Reading the table, in both flavours unless stated:

- **Intervals overlap** for `cancel_latency`, `runtime_init`, `timer_accuracy` and `wake_pingpong`: no difference larger than the spread across runs is shown.
  - `runtime_init` builds the tokio runtime before any handle exists, so it is a control and not a measure of the contract.
  - `cancel_latency` compares the own `CancellationToken` with tokio-util's, plus the contract's `JoinHandle` wait. It shows no difference at this resolution.
  - `timer_accuracy` reads the same for both harnesses in this session. Lateness on fig is not stable between sessions: the baseline summary recorded earlier (`benchmarks/baseline/micro-summary.tsv`) has a lower bound near 1.26 ms for this series, against about 1.51 ms here. Only a same-session comparison means anything, which is why the baseline is measured beside the contract.
  - `wake_pingpong` is dominated by waking and scheduling, so the channel difference below does not show in it.
- **Intervals do not overlap** for `spawn_join`, `mpsc_throughput` and `idle_memory`.
  - `spawn_join`: the contract costs more per task, and the gap is larger on the multi-thread flavour. This is consistent with the extra allocations per spawn (see the ADR-001 points below); the causes are not separated.
  - `mpsc_throughput`: the contract is faster. That is `async-channel` against `tokio::sync::mpsc`, not a benefit of the contract. One consequence is not measured here: `async-channel` does not take part in tokio's cooperative budget, so a task that loops over channel operations that stay ready is not forced to yield by tokio.
  - `idle_memory`: each idle task holds more memory through the contract. The contract's spawn machinery and the parking primitive both contribute; they are not separated.
- With five runs per series the intervals are coarse.

No threshold is set for this half of M1, so none of the differences above is judged acceptable or not. ADR-001 sets its gates for the native backend against tokio's best flavour, not for the contract's own overhead.

## Differences between the contract harness and the baseline harness

The contract harness (`benchmarks/runtime-contract/harness`) and the baseline harness (`benchmarks/baseline/tokio-baseline`) run the same workloads with the same parameters, in the same session, back to back for each series, alternating which goes first. They differ as follows, so a ratio is the cost of the contract plus these differences, not the contract alone. The differences are not separated here.

| Difference | Affects |
| --- | --- |
| The contract's mpsc is a newtype over `async-channel`; the baseline uses `tokio::sync::mpsc` | `mpsc_throughput`, `wake_pingpong` |
| Every contract spawn allocates a oneshot channel and boxes the future and the task record; tokio's `spawn` allocates one task | `spawn_join`, `idle_memory` |
| The contract's idle tasks park on `CancellationToken::cancelled()`; the baseline parks on `tokio::sync::Notify` | `idle_memory` |
| The contract's token is the own implementation on `event-listener`; the baseline's is `tokio_util::sync::CancellationToken`. The token is the primitive under test, but the timed wait also goes through the contract's `JoinHandle` | `cancel_latency` |
| The tokio backend enables `rt`, `rt-multi-thread`, `net` and `time`; the baseline enables `full` | All; the spawn and timer paths are the same code |
| `wake_pingpong` creates one echo task per 5,000-round batch; the baseline creates one per process | `wake_pingpong` |
| The contract times channel construction (the 1,024 slots are allocated up front) and checks every received value; the baseline builds the channel before starting its clock and only counts | `mpsc_throughput` |
| The contract sleeps until `start + duration` from one clock read; the baseline calls `sleep(duration)`, which takes its deadline when the sleep is created | `timer_accuracy` |
| `broadcast_fanout` is not run: the contract has no broadcast | None |

## Deviations from ADR-001

ADR-001 is not edited. Each row is a place the implementation differs from it, with the reason. Rows that say "later" are deferrals the first half of M1 does not cover; none is a decision to drop the item.

| ADR-001 section | ADR-001 says | Implemented | Reason and consequence |
| --- | --- | --- | --- |
| Handles and task context | `RuntimeHandle::current()` returns the running task's handle, else the process default; `set_default`; free functions are a facade; the context lives in the task header | Handles are passed explicitly. There is no default, no `current()`, no facade and no per-task context | ADR-001 line 114 keeps the context in the backend's task header. A tokio task header cannot carry it, so each spawn would need a wrapper or a task-local, at a cost not measured here; ADR-002 (runtime handle and scopes) is the follow-on that decides it. Without `current()`, the framework builders that default to it (ADR-001 line 116) must be given a handle |
| Task semantics | Awaiting an aborted task gives `Err(JoinError::Cancelled)` | A task that completes before the abort takes effect returns its output. Awaiting gives `Cancelled` only if the abort won | The tokio backend cannot make abort win against a task that has already finished. The ADR table should say "if the abort took effect". The `JoinHandle::abort` documentation says so |
| Task semantics | `spawn_local`, `spawn_blocking`, `shutdown(grace)` | Not implemented | Later. Dropping the tokio `Runtime` stops its tasks; there is no drain |
| Task semantics | A handle used after its runtime has shut down | Spawning through it completes as `Cancelled`; `sleep_until` panics, which is tokio's behaviour | Not resolved: the ADR's `shutdown(grace)` (line 129) is where post-shutdown behaviour belongs |
| Handles | `AbortHandle` is in the 1.0 surface (line 466) | Not implemented; `JoinHandle::abort` only | Later |
| Cross-cutting | `spawn` instruments the new task with the caller's `tracing` span (line 451); each backend reports a `RuntimeMetrics` snapshot (line 452) | Neither | Later; no `tracing` dependency yet |
| Execution classes | `TaskBuilder`, `TaskClass`, `capabilities()` | Not implemented | Later |
| Sketch | `Backend::spawn(task, ctx)`, `sleep_until` returns `Pin<Box<dyn RawSleep>>` | `Backend::spawn(task)` and `sleep_until` returns a boxed future | No context to pass without the task-context row above; a plain future suffices for sleeping. `Backend` also lacks `spawn_local`, `spawn_blocking`, `current_context`, `capabilities`, `shutdown` |
| Scopes | A scope closes as well as drops; lifetime table of application, service, request, subscription | `TaskScope` cancels on `cancel()` and on drop, and nests with `child()`. No async close, no drain | The lifetime table belongs to the frameworks. A scope cancels tasks at their next poll; it does not wait for them |
| Time model | Intervals with `Skip`, `Delay` and `Burst`; gap behaviour; virtual time | Monotonic and wall clocks through the handle, and `sleep_until`. `web_time` on wasm32-unknown-unknown | Later (ADR-008 for virtual time). Rule 2, a cached coarse clock, is a backend option and is not used |
| Synchronisation | `mpsc` bounded and unbounded; `oneshot`; `Mutex`, `RwLock`, `Semaphore`, `Barrier`; `Notify`; `watch`; `broadcast`; `local::*` | Bounded `mpsc` only, over `async-channel` as the ADR names. The oneshot is internal to `JoinHandle` and not public | Later (ADR-007). The benchmarks that need the rest are `broadcast_fanout` only |
| Synchronisation | Every own primitive lands with written invariants, loom tests, property tests, cancellation tests, Miri for `unsafe` code, and differential tests against tokio | `CancellationToken` has written invariants in its module documentation and conformance checks; two mutation checks showed the checks fail when propagation is removed or does not recurse. No loom, property, differential or cancellation tests (dropping pending futures) | Not met. `event-listener` supports loom through its `loom` feature, but `CancellationToken`'s own atomic and mutex would need `cfg(loom)` substitutes. Tokio's own `CancellationToken` lives in `tokio-util`, which the ADR replaces, so a differential oracle needs a dev-only dependency |
| Confirmation | trybuild fixtures for each user-implemented trait on native and wasm32 | Not written. `turul-rt` compiles on both wasm32 targets | Later. `Backend` and `RawTask` are public traits that third parties may implement (lines 195, 469) and carry `MaybeSend`, so they need fixtures |
| Confirmation | Target builds list includes x86\_64 and aarch64 Linux | The first host is fig (macOS aarch64) and the check list was not edited | The Platforms row was edited at the end of the baseline work; this row still lists Linux |
| Native runtime | The reference backend is delivered in M1 (line 241) | Not started | Nothing in the first half of M1 needs it. The ADR numbers its milestones two ways: the Native runtime table says reference backend M1 and scheduler M2 (lines 241, 251), the architecture and milestone tables say M3 and M7 (lines 96, 534, 538) |
| Milestones | M1 includes test macros with manual virtual time | Not implemented | Later. Conformance tests use plain `#[test]` and a time limit on each check |

## ADR-001 points that need a decision

Places where ADR-001's wording cannot be met as written, or rests on something the implementation contradicts. Two more are in the deviations table (line 124, abort after completion; the two milestone numberings).

- **Per-spawn cost (lines 49, 195, 490).** The ADR dismisses a generic `R: Runtime` because the dispatch boundary is "one virtual call per spawn or sleep", and lists "possibly one extra allocation per spawn" as the consequence. The implementation allocates three more things per spawn than tokio does: the oneshot's shared state, the boxed future and the boxed task record. The measured cost is in Results (`spawn_join`, `idle_memory`). Fewer allocations were not attempted; line 195 says whether a backend task record saves one is "measured, not assumed".
- **`is_cancelled` as one atomic load (line 230).** That forces eager propagation: a parent flags every descendant when it cancels, so each child must be registered with its parent. The ADR is silent on a token dropped between a cancelled ancestor and its descendants. A first version lost those descendants, which the review found; a child now keeps its parent alive, so a descendant keeps its ancestors alive. Deep nesting recurses in `cancel` and in drop (reported at 20,000 levels on a 256 KiB stack, not re-verified), and `child_token` prunes dead children only when it pushes, so it costs time proportional to the live children. Neither is fixed.
- **`turul_rt::conformance` is public (line 501) but absent from the 1.0 surface (line 466).** The module carries benchmark workloads as well as checks, so its public surface would be frozen at 1.0 unless the ADR says otherwise.
- **Virtual-time test macros are in M1 (line 532)** while the virtual clock is designed in ADR-008 (line 579), a follow-on this milestone does not wait for.

## Checks and their results

Run on fig. The benchmark results are under Results above.

| Success criterion | Command | Result |
| --- | --- | --- |
| 1. No tokio in the runtime crates | `scripts/check-tokio.sh` and `scripts/check-tokio.sh --self-test` | Pass. The feature rule now reads who enables each tokio feature, so `turul-rt-tokio` may enable `rt`, `rt-multi-thread`, `net` and `time` and no other crate may enable anything but `sync` |
| 2. Gates pass | `scripts/ci-gates.sh` | Exit 0: rustfmt, build, clippy, tests, both wasm32 checks, cargo-deny, tokio checks |
| 3. Conformance passes on both flavours | `cargo test -p turul-rt-tokio` | 12 tests; eleven run their check on the multi-thread and the current-thread runtime, and `sleep_belongs_to_its_own_runtime` is a backend-specific test |
| Checks detect a break | Removed the parent link of a child token; separately, made `cancel` not recurse; ran the suite each time | Without the parent link, `cancellation_token` and `all_checks_in_order` failed. Without recursion, those two and `scope_nesting` failed (the last on the time limit). Both restored |
| Backend defect found by a check written for it | `sleep_belongs_to_its_own_runtime` | Failed before the fix (a sleep created outside a runtime panicked, and one created inside another runtime would bind to that one); passes after `sleep_until` enters its own runtime |
| Independent review | An Opus review agent read the working tree against ADR-001, CLAUDE.md, the code and the benchmark data | It found the dropped-intermediate-token defect and a hole in `check-tokio.sh` (a crate forwarding a tokio feature through its own feature passed), both now fixed with a check or self-test that fails without the fix. It also found conformance checks that would not fail on a one-level or first-sender-closes break, missing deviation rows, dependency declarations without `default-features = false`, and a baseline that was not measured in the same session; all are addressed above or in the harness |
