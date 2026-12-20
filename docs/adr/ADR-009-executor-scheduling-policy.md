# ADR-009: A first-party executor for the native backend, with scheduling chosen at construction

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-21 |
| Deciders | Nick |
| Governs | The executor (`turul-rt-executor`), `Backend::executor`, and scheduling in `turul-rt-native` |
| Builds on | ADR-001 (backend model, scheduler milestone, safe Rust), ADR-002 (executor form, D4, D9, D10), ADR-006 (native backend) |
| Amends, in the slice that changes the code | ADR-001 (the native runtime table, requirement 7, the risk rows), ADR-002 (D1 rule 2, D4, the record-hook sentence under option G), ADR-006 (D1 to D3, D6, consequences) |

## Context and problem

ADR-006 builds the native backend on `async-executor`, and ADR-002 D4 lends that executor's type through `Backend::executor`. ADR-001 planned the scheduler as a second milestone (M7) behind the same crate API: worker-local ready queues, an injection queue and configurable stealing. The performance investigation (`docs/plans/performance-investigation.md`) found the cost in `async-executor`'s task registry, and a safe-Rust prototype (`benchmarks/executor`) removes it:

- A static executor given only `async-executor`'s structure (one lock held across the spawn and taken again at the end, two shared reference counts) costs 576 ns at six workers against 591 for `async-executor`: the lock is the cost, and the two counts add 13 to 24 ns. A registry sharded by the worker that first polls a task costs 151 ns; one sharded by the spawning worker is as slow as a single lock.
- The static form cannot shut down: it leaks 97 KiB for each runtime created and drops 0% of the futures it holds. The prototype drops every task at shutdown and its memory does not grow over 400 create-and-drop cycles.
- Per-worker queues with stealing cost 386 and 851 ns for yields and message pairs at twelve workers, against 803 and 1,663 with one shared queue. Over 42 workload cells the local queues are faster in 24 (up to 3.9 times, process ranges that do not overlap) and the shared queue in 2 (by at most 8%, detached tasks). Neither mode has tail-latency data on this executor.
- A fairness test found a defect in the first local-queue rule, which woke a sleeping worker only when a queue held a second task: a task queued behind a long poll waited for it while other workers slept. The rule is now to wake a sleeper on every local push (one failed compare-and-swap when none sleeps), and the test and two others that break it on purpose are in the suite.
- Connected to the native backend (`benchmarks/executor/native-backend.patch`), with the Turul layer on top, a trivial task costs 194, 142 and 125 ns at six workers outside the runtime, on a worker and with four producers, against 829, 814 and 898 for the native backend today, 448, 315 and 189 for the Turul tokio backend and 209, 205 and 147 for plain tokio (the median of 9 processes of each, one process of each in turn, in one session). Yields and message pairs at twelve workers cost 381 and 868 ns (1093 and 1716 today, 386 and 490 on the Turul tokio backend, 259 and 382 on plain tokio).
- The first connection read 311 ns with four producers, behind the tokio backend. Removing the mutex that `Backend::executor` takes on every spawn brought it to 141 ns and borrowing the executor, which also removes a shared reference count, to 126 (the executor alone 85); at eight producers 310, 135 and 117 ns. The mutex was 75% of the layer's cost with four producers.
- With the executor borrowed, the layer costs 41 ns over the executor alone with four producers: 26 for the runtime handle cloned into each task's body, 4 for installing it around each poll, 0 ns, which the intervals do not separate from zero for the panic catch and 11 for the join handle and cancellation state. Eight more virtual calls to `Backend::executor` on every spawn cost no measured time on this path (2 ns, which the intervals do not separate from zero; no more than 0.8 ns a call). A handle installed once for each worker instead would save at most 30 ns (24%), an upper bound that breaks `RuntimeHandle::current()` inside a task.
- Tokio's local queue holds 256 tasks. With four producers the cost of a task does not step between 256 and 257 tasks for any series (at most 1.4%) and native on the executor is ahead of plain tokio at all 7 burst sizes tried; with two producers plain tokio steps up 5.9% there and native is still ahead of it from 128 tasks each. Cache-line padding and batched stealing win in some cells and lose in others and are not kept. A last-in-first-out slot that other workers cannot see lowers yields and message pairs by a third and fails the fairness test; a stealable one passes it and lowers them 18% and 8%; it costs the executor alone 16% and 22% more to spawn with four and eight producers and is not separated from the reference on the connected design. With 1,000 open event streams native on the executor reads 1.30× tokio's CPU for each event with four workers and 1.31× with eight (native today 1.46× and 1.56×); the runs of the two overlap, so no gain is shown.

The studies also showed that no single placement wins under skew: random pinning without stealing loses the tail; separating heavy work from control and short requests wins the tail and overloads the heavy class at 0.7 of capacity; lending idle workers to the heavy class recovers most of that. Those studies ran on `async-executor`, with a dispatcher that knows each request's class.

The problem: the executor ADR-002 names is the largest measured cost, replacing it changes a Proposed contract and the milestone order ADR-001 set, and the maintainer wants one runtime and one contract with execution strategies chosen when the runtime is built, not several runtimes.

## Decision drivers

1. One definition per algorithm: the executor is written once; a second implementation in production is drift.
2. The task, cancellation, panic, shutdown and ownership semantics of ADR-002 are identical under every strategy, proved by one conformance suite on each.
3. Safe Rust only (ADR-001); no exception is requested.
4. One allocation per spawn; no configuration read on the poll path.
5. Nothing is public that has no measured user: a strategy is exposed when it is implemented, conformance-tested and measured to win somewhere.
6. The contract names no scheduler detail it need not.

## Considered options

1. **Keep `async-executor`.** No contract change. The registry lock stays; native keeps its spawn cost against the tokio backend. The reference backend ADR-001 kept as its fallback stays.
2. **A first-party executor, one fixed policy for each flavour.** Removes the lock and the leak. `multi_thread` runs local queues with stealing; `current_thread` runs the shared queue (it has one worker, and ADR-001 requirement 7 asks for no stealing in a single-worker host).
3. **A first-party executor with a public `Scheduling` choice now.** The same engine with the policy as data. Exposes two modes of which the shared queue wins only on detached tasks, by a few per cent, and has no tail data.
4. **A trait that several executors implement.** The contract names no type. A trait object costs a call per spawn, which measures at no more than 0.8 ns; a generic parameter leaks into `RuntimeHandle` and every public type (ADR-001 option 5), for a saving the measurement cannot see. Not chosen.
5. **Separate runtimes per strategy.** Duplicates the engine; drift by construction. Not chosen.

## Decision outcome

Option 2, built so that option 3 is additive: the policy is data fixed at construction and the builder exists, so the `scheduling` setter arrives with the second policy that qualifies. This is subject to the maintainer's decisions below.

**D1. One executor, one crate.** `turul-rt-executor`, a first-party crate under `crates/` (moved from `benchmarks/executor`), owns the queues, the registry, the shutdown and the idle-worker protocol. Production crates do not depend on anything under `benchmarks/`. Its `spawn` is the backend's entry: `RuntimeHandle` exposes no executor, so only a backend author holds one, and every task spawned through a handle still runs through `Body` (ADR-002 D2). `Task<T>` wraps `async_task::Task<T>` so that `async-task` is not in the public API; the wrapper adds no allocation. The research accessors (`registered`, `state_handles`, `watch`) become test-only.

**D2. `async-executor` leaves production in the same slice.** `turul-rt` (feature `executor`) and `turul-rt-native` stop depending on it, with the tests that name its type (`executor_form`, `executor_allocations`). It stays under `benchmarks/` as the baseline the studies compare against. ADR-002's sentence that ADR-009 adds a second lent hook beside `executor()` is withdrawn: there is one lent type.

**D3. Policies.**

| Policy | State | Where |
| --- | --- | --- |
| Local queues with stealing | implemented; default | `multi_thread` |
| Shared queue | implemented | `current_thread`, and the one-worker host of ADR-001 requirement 7; public as a choice only if a workload shows it winning |
| Worker affinity (Gióng-inspired: connections and their I/O owned by a worker) | not implemented | Worker-owned spawning has the best spawn cost and loses the tail under skew; connection and I/O locality are unevaluated |
| Last-in-first-out slot (the task a running task wakes runs next on the same worker) | measured as a variant, not implemented | A slot other workers can steal from passes the fairness and lifecycle tests and lowers yields and message pairs; it costs the executor's spawning and has no loom model or HTTP measurement (`docs/plans/runtime-abstraction-review.md`) |
| Class-aware (protected control capacity, idle workers lent to heavy work) | not implemented | Needs ADR-002 D9 (`TaskClass`), which has no consumer; measured only as placement on `async-executor` |

ADR-001's scheduler requirements 2, 4 and 5 (weighted classes with a minimum share for `User` work, a reserved `Control` worker, a stuck-worker monitor) stay mandatory before the default backend can flip to this scheduler. This ADR stages them as later slices, each with its own measurement and amendment, and the first slice meets none of them. The cooperative budget (requirement 3, ADR-002 D10) stays open. Queue-check interval, shard count and wake rule are private constants.

**D4. A builder in each backend crate, none in `turul-rt`.** The application chooses the backend by Cargo feature and builds the runtime in `main`; libraries see `RuntimeHandle`. The native builder has `worker_threads` now, and `scheduling` joins it with the second qualified policy:

```rust
let runtime = turul_rt_native::Runtime::builder()
    .worker_threads(6)   // omitted: the host's parallelism
    .build()?;
```

`Runtime::multi_thread(n)` and `Runtime::current_thread()` stay as short forms defined through the builder. The tokio backend's builder has `worker_threads` only: tokio's scheduler is tokio's. Workload profiles are not defined: a profile is a set of measured defaults and no study sets one.

**D5. `Backend::executor` lends a borrow.** `fn executor(&self) -> Option<&Executor>`, not `Option<Arc<...>>`. The slot that made the executor droppable (an `Option` behind a mutex, emptied at shutdown) existed to break the cycle backend, executor, task, handle, backend; the executor's `shutdown` breaks it by dropping every task, so the backend can own the executor outright. This removes the mutex and a shared count from every spawn. What changes: `executor()` no longer returns `None` after shutdown (ADR-002 D1 rule 2 and ADR-006 D6 change); a spawn after shutdown drops the task at once and its handle reports it cancelled, as before; the runtime stops and joins its workers and then calls `Executor::shutdown`, so no task runs after shutdown returns; the backend keeps the executor alive until the last handle drops. If the maintainer prefers to keep `Option<Arc<Executor>>`, the mutex still goes and a spawn costs 141 instead of 126 ns with four producers.

**D6. Semantics are the contract, not the policy.** The `turul-rt` conformance suite, the task and handle tests, the stress checks and the allocation test run against the executor in each mode, and its own lifecycle suite (shutdown, abort, never-polled and detached tasks, the last handle dropping inside a task, state freed, shutdown racing spawn and wake) runs in each. A mode that cannot pass is not offered.

**D7. Reactor wake-ups are open.** A readiness wake from `async-io` arrives while a worker drives the reactor, outside a task's poll, so it is queued on the shared queue and wakes another worker; the gains of local queues may not reach network-bound tasks. Keeping the worker identity for the whole life of the worker thread is the candidate. The event-stream study measured the executor without it: native on the executor reads 1.30× tokio's CPU for each event with four workers and 1.31× with eight, ranges that do not overlap tokio's, and the runs overlap native today's (1.46× and 1.56×). So the gap to tokio remains and the executor is not shown to narrow it; the change is worth one experiment, which is not run.

**D8. Open: the handle for each worker, and a last-in-first-out slot.** A runtime handle installed once for each worker instead of cloned into every task and installed around every poll saves up to 30 ns of a 126 ns spawn with four producers; it changes ADR-002's rule for `RuntimeHandle::current()` inside a task and needs a prototype that keeps `current()` correct. A stealable last-in-first-out slot is a local-queue option that trades message passing against spawning. Neither is part of the first slice; both are measured in `docs/plans/runtime-abstraction-review.md`.

**D9. Not decided here.** Worker affinity, class-aware scheduling, profiles, the cooperative budget, stuck-worker hand-off, `spawn_blocking`, `spawn_local`, per-worker reactors and timers.

## Consequences

- Native spawn and join falls to the figures above. 837 lines of safe Rust become ours to maintain, with a loom model of its idle-worker protocol to keep passing and a conformance run in each mode. No unsafe code is added or requested.
- ADR-001 kept `async-executor` as the mature reference and fallback ("reference backend and tokio remain"). This ADR removes it from production and leaves the tokio backend as the fallback. That moves the scheduler milestone forward of the framework ports and is the maintainer's call.
- The reference backend's registry-lock paragraph in ADR-006 is replaced by the figures above; `async-executor` and its dependencies leave the production tree.
- The public surface grows by a builder in each backend crate. An enum of policies arrives when one qualifies.

## Confirmation

| Row | Claim | Evidence | State |
| --- | --- | --- | --- |
| C1 | Shutdown drops every task and the state is freed | `benchmarks/executor/tests/lifecycle.rs`, 14 tests in each of two modes, each property broken on purpose and caught; Miri on the library, lifecycle and fairness tests (three of the thread tests skip themselves there) | done |
| C2 | One allocation per spawn | `benchmarks/executor/tests/allocations.rs`; `turul-rt-native` `a_spawn_allocates_once` on the connected backend | done |
| C3 | The native, HTTP transport, soak-harness and concurrency-harness tests pass on the connected backend | `cargo test` of those packages with the patch applied | done for local queues; the `turul-rt` tests that name the lent type are not migrated |
| C4 | Local queues do not hold a task behind a long poll while a worker sleeps | `benchmarks/executor/tests/fairness.rs`; the wake rule broken on purpose is caught | done |
| C5 | The idle-worker protocol loses no wake-up | `benchmarks/executor/src/idle.rs`: a loom model built from the module's own code, two workers and two queued tasks, and a woken worker that goes away; three pre-emptions; removing the fence in `wake_one` or the hand-on in `leave` is caught; the fence in `sleep` is not distinguishable by loom | done |
| C6 | Tail latency and fairness of each mode on this executor | the skew tier on the executor; starvation tests for the shared-queue interval | not done |
| C7 | HTTP and event-stream behaviour on the connected backend, including D7 | `concurrency` harness, CPU per event: measured for 1,000 open event streams at 1, 4 and 8 workers (`benchmarks/concurrency/eventworkers-executor.tsv`); the HTTP matrix and D7 are not | event streams measured, with no gain shown; the rest not done |
| C8 | Soak tiers and a Linux host | `docs/plans/status-2026-12.md` | not done |

## Decisions for the maintainer

1. Bring the scheduler forward: the first-party executor replaces `async-executor` in `turul-rt-native` and leaves production; the tokio backend is the fallback (D2).
2. The contract and placement: `Backend::executor` lends `Option<&Executor>` (recommended) or `Option<Arc<Executor>>`, and the executor is the crate `turul-rt-executor` under `crates/` (D1, D5).
3. A builder in each backend crate and none in `turul-rt` (D4).
4. Whether `Scheduling` is public now with both modes, or arrives with the second qualified policy (recommended; D3).
5. Whether worker affinity and class-aware scheduling continue as research, and in which order (D3).
6. Whether a scratch prototype of the handle installed once for each worker goes ahead (D8; recommended, because it is the one change left in the layer and bounds at 24% of a spawn).
7. Whether a stealable last-in-first-out slot is pursued (D8; not recommended on these figures: it gains on message passing and costs the executor's spawning, and it needs a loom model and an HTTP measurement first).

## Revision log

| Date | Change |
| --- | --- |
| 2026-12-21 | Added the layer split, the burst-size sweep, the padding, batched-stealing and last-in-first-out variants and the event-stream study to the context, the last-in-first-out row to D3, D8 (renumbering the undecided list to D9) and decisions 6 and 7. |
| 2026-12-21 | Proposed. Reviewed by a separate Opus pass, which corrected the claim that the shared queue never wins, found the fairness defect and the post-shutdown poll, and pointed out the staged scheduler requirements and the withdrawn second hook. |
