# ADR-009: A first-party executor for the native backend, offered as candidates beside the reference

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-21 |
| Deciders | Nick |
| Governs | The executor (`turul-rt-executor`), `Backend::executor`, `Backend::reference_executor` and the candidates of `turul-rt-native` |
| Builds on | ADR-001 (backend model, scheduler milestone, safe Rust), ADR-002 (executor form, D4, D9, D10), ADR-006 (native backend) |
| Amends, in the slice that changes the code | ADR-001 (the native runtime table, requirement 7, the risk rows), ADR-002 (D1 to D4), ADR-006 (D1 to D3, D6, D8, consequences) |

## Context and problem

ADR-006 builds the native backend on `async-executor`, and ADR-002 D4 lends that executor's type through `Backend::executor`. ADR-001 planned the scheduler as a second milestone (M7) behind the same crate API: worker-local ready queues, an injection queue and configurable stealing. The performance investigation (`docs/plans/performance-investigation.md`) found the cost in `async-executor`'s task registry, and a safe-Rust prototype (`crates/turul-rt-executor`) removes it:

- A static executor given only `async-executor`'s structure (one lock held across the spawn and taken again at the end, two shared reference counts) costs 576 ns at six workers against 591 for `async-executor`: the lock is the cost, and the two counts add 13 to 24 ns. A registry sharded by the worker that first polls a task costs 151 ns; one sharded by the spawning worker is as slow as a single lock.
- The static form cannot shut down: it leaks 97 KiB for each runtime created and drops 0% of the futures it holds. The prototype drops every task at shutdown and its memory does not grow over 400 create-and-drop cycles.
- Per-worker queues with stealing cost 386 and 851 ns for yields and message pairs at twelve workers, against 803 and 1,663 with one shared queue. Over 42 workload cells the local queues are faster in 24 (up to 3.9 times, process ranges that do not overlap) and the shared queue in 2 (by at most 8%, detached tasks). Neither mode has tail-latency data on this executor.
- A fairness test found a defect in the first local-queue rule, which woke a sleeping worker only when a queue held a second task: a task queued behind a long poll waited for it while other workers slept. The rule is now to wake a sleeper on every local push (one failed compare-and-swap when none sleeps), and the test and two others that break it on purpose are in the suite.
- Connected to the native backend from a patched tree (revision 45a6451, before the candidates below), with the Turul layer on top, a trivial task costs 194, 142 and 125 ns at six workers outside the runtime, on a worker and with four producers, against 829, 814 and 898 for the native backend today, 448, 315 and 189 for the Turul tokio backend and 209, 205 and 147 for plain tokio (the median of 9 processes of each, one process of each in turn, in one session). Yields and message pairs at twelve workers cost 381 and 868 ns (1093 and 1716 today, 386 and 490 on the Turul tokio backend, 259 and 382 on plain tokio). [`candidate-matrix.md`](../plans/candidate-matrix.md) repeats the comparison with every candidate in one session; it owns the current figures.
- The first connection read 311 ns with four producers, behind the tokio backend. Removing the mutex that `Backend::executor` takes on every spawn brought it to 141 ns and borrowing the executor, which also removes a shared reference count, to 126 (the executor alone 85); at eight producers 310, 135 and 117 ns. The mutex was 75% of the layer's cost with four producers.
- With the executor borrowed, the layer costs 41 ns over the executor alone with four producers: 26 for the runtime handle cloned into each task's body, 4 for installing it around each poll, 0 ns, which the intervals do not separate from zero for the panic catch and 11 for the join handle and cancellation state. Eight more virtual calls to `Backend::executor` on every spawn cost no measured time on this path (2 ns, which the intervals do not separate from zero; no more than 0.8 ns a call). A handle installed once for each worker instead would save at most 30 ns (24%), an upper bound that breaks `RuntimeHandle::current()` inside a task.
- Tokio's local queue holds 256 tasks. With four producers the cost of a task does not step between 256 and 257 tasks for any series (at most 1.4%) and native on the executor is ahead of plain tokio at all 7 burst sizes tried; with two producers plain tokio steps up 5.9% there and native is still ahead of it from 128 tasks each. Cache-line padding and batched stealing win in some cells and lose in others and are not kept. A last-in-first-out slot that other workers cannot see lowers yields and message pairs by a third and fails the fairness test; a stealable one passes it and lowers them 18% and 8%; it costs the executor alone 16% and 22% more to spawn with four and eight producers and is not separated from the reference on the connected design. With 1,000 open event streams native on the executor reads 1.30× tokio's CPU for each event with four workers and 1.31× with eight (native today 1.46× and 1.56×); the runs of the two overlap, so no gain is shown.

The studies also showed that no single placement wins under skew: random pinning without stealing loses the tail; separating heavy work from control and short requests wins the tail and overloads the heavy class at 0.7 of capacity; lending idle workers to the heavy class recovers most of that. Those studies ran on `async-executor`, with a dispatcher that knows each request's class.

The problem: the executor ADR-002 names is the largest measured cost, replacing it changes a Proposed contract and the milestone order ADR-001 set, and the maintainer wants one runtime and one contract with execution strategies chosen when the runtime is built, not several runtimes. The maintainer has also directed that the candidates stay side by side, the reference included, until one comparison selects the defaults: nothing is replaced before the evidence is in.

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
6. **The first-party executor beside the reference, as candidates behind one internal selector, and a default chosen by a comparison.** One contract, one conformance suite, several schedulers that every workload can run against; the reference stays the default and the fallback until the evidence selects another; the losing candidates and the selector are deleted in the slice that selects. Nothing is public that no workload has shown to win.

## Decision outcome

Option 6 now, ending in option 2 or a variant of it: the candidates exist side by side so that every workload can be run against each, and the slice that selects a default deletes the rest. The policy stays data fixed at construction, so a `scheduling` setter (option 3) arrives only with a second policy that qualifies. This is subject to the maintainer's decisions below.

**D1. One executor, one crate.** `turul-rt-executor`, a first-party crate under `crates/`, owns the queues, the registry, the shutdown and the idle-worker protocol. Production crates do not depend on anything under `benchmarks/`. Its `spawn` is the backend's entry: `RuntimeHandle` exposes no executor, so only a backend author holds one, and every task spawned through a handle still runs through `Body` (ADR-002 D2). `Task<T>` wraps `async_task::Task<T>` so that `async-task` is not in the public API; the wrapper adds no allocation. The research accessors (`registered`, `state_handles`, `watch`) are test-only. `Executor::on_discard` registers the one function that destroys a runnable the executor cannot run (a wake or a spawn after shutdown on a foreign thread, and every task shutdown discards), so the owner can drop it with the right runtime current.

**D2. `async-executor` stays as the reference candidate.** `turul-rt-native` runs on it by default; `Backend::reference_executor` lends it (feature `reference-executor` of `turul-rt`) and its tasks always carry their handle. It leaves production in the slice that selects a default other than the reference, together with the hook, the feature, the tests that name its type and the selector; until then a native runtime is the reference unless `TURUL_RT_NATIVE_CANDIDATE` names another (feature `candidates`). There is one lent first-party type (`Lent`), not two: ADR-002's sentence that this ADR adds a second hook beside `executor()` is withdrawn.

**D3. Policies.**

| Policy | State | Where |
| --- | --- | --- |
| Reference on `async-executor` | implemented; candidate `reference`, the default | `multi_thread` and `current_thread` until the comparison selects another |
| Local queues with stealing | implemented; candidates `borrowed` and `worker-local` | `multi_thread`; selected only by the comparison |
| Shared queue | implemented | `current_thread`, and the one-worker host of ADR-001 requirement 7; public as a choice only if a workload shows it winning |
| Worker affinity or adaptive placement (thread-per-core: connections and their I/O owned by a worker) | not implemented | Worker-owned spawning has the best spawn cost and loses the tail under skew; connection and I/O locality are unevaluated. No candidate has it, and the matrix does not claim it |
| Last-in-first-out slot (the task a running task wakes runs next on the same worker; one slot for each worker, which any worker may steal from) | implemented; candidates `borrowed-slots` and `worker-local-slots` | Passes the lifecycle, fairness and allocation tests and has a loom model; it lowers yields and message pairs and costs the executor's spawning at four producers or more ([`candidate-matrix.md`](../plans/candidate-matrix.md)). A slot only its own worker can see failed the fairness test and was not kept |
| Class-aware (protected control capacity, idle workers lent to heavy work) | not implemented | Needs ADR-002 D9 (`TaskClass`), which has no consumer; measured only as placement on `async-executor` |

ADR-001's scheduler requirements 2, 4 and 5 (weighted classes with a minimum share for `User` work, a reserved `Control` worker, a stuck-worker monitor) stay mandatory before the default backend can flip to this scheduler. This ADR stages them as later slices, each with its own measurement and amendment, and the first slice meets none of them. The cooperative budget (requirement 3, ADR-002 D10) stays open. Queue-check interval, shard count and wake rule are private constants.

**D4. A builder in each backend crate, none in `turul-rt`, designed here and not built.** The application chooses the backend by Cargo feature and builds the runtime in `main`; libraries see `RuntimeHandle`. Several runtimes of different backends can live in one process: `crates/turul-http/tests/two_runtimes.rs` and `crates/turul-rt-native/tests/runtime_context.rs` show each task seeing its own runtime across nesting, joins and channels. The builder, `#[turul_rt::main]` and any public `Scheduling` are in [`runtime-configuration-design.md`](../plans/runtime-configuration-design.md) as proposals for the maintainer; until then `Runtime::multi_thread(n)` and `Runtime::current_thread()` are the constructors and `TURUL_RT_NATIVE_CANDIDATE` (feature `candidates`, `Runtime::multi_thread_with`) is internal. The tokio backend's builder has `worker_threads` only: tokio's scheduler is tokio's. Workload profiles are not defined: a profile is a set of measured defaults and no study sets one.

**D5. `Backend::executor` lends a borrow.** `fn executor(&self) -> Option<Lent<'_>>`, where `Lent { executor: &Executor, scoped: bool }`; not `Option<Arc<...>>`. The slot that made the executor droppable (an `Option` behind a mutex, emptied at shutdown) existed to break the cycle backend, executor, task, handle, backend; the executor's `shutdown` breaks it by dropping every task, so the backend can own the executor outright. This removes the mutex and a shared count from every spawn. What changes: `executor()` no longer returns `None` after shutdown (ADR-002 D1 rule 2 and ADR-006 D6 change); a spawn after shutdown drops the task at once and its handle reports it cancelled, as before; the runtime stops and joins its workers and then calls `Executor::shutdown`, so no task runs after shutdown returns; the backend keeps the executor alive until the last handle drops.

**D6. Semantics are the contract, not the policy.** The `turul-rt` conformance suite, the task and handle tests, the stress checks and the allocation test run against the executor in each mode, and its own lifecycle suite (shutdown, abort, never-polled and detached tasks, the last handle dropping inside a task, state freed, shutdown racing spawn and wake) runs in each. A mode that cannot pass is not offered.

**D7. Reactor wake-ups.** A readiness or timer wake from `async-io` arrives while a worker drives the reactor, outside a task's poll, so it is queued on the shared queue and wakes another worker. Measured on every candidate (open event streams, [`candidate-matrix.md`](../plans/candidate-matrix.md)): the CPU for an event is above Tokio's on all of them, the processor's instructions for an event are the same on all of them, and the difference from Tokio is system time on the workers, not user time. `async-io` registers every timer with a notification of the reactor; an experiment that notifies only for an earlier timer removes about a fifth of the instruction difference and none of a request's. The cause of the rest is not identified. Keeping the worker identity for the whole life of a worker thread, a timer of our own and an upstream change to `async-io` are the candidates; none is built, and the choice among them is the maintainer's.

**D8. The handle for each worker is a candidate.** `scoped` in `Lent` means every thread that polls the executor's tasks has the runtime current, so a task holds no handle and nothing is installed around its poll (ADR-002 D1, D2). The worker threads, and any thread that ticks the executor or blocks on it, enter the runtime; a future dropped on a foreign thread is dropped by the discard function with its runtime current. `runtime_context.rs`, `executor_form.rs` and the loom models prove nesting, migration, panic containment, shutdown and the foreign-thread drops, each failing first with the discard function removed. The last-in-first-out slot is the second option of this kind. Both are candidates (D3), selected only by the comparison.

**D9. Not decided here.** Worker affinity, class-aware scheduling, profiles, the cooperative budget, stuck-worker hand-off, `spawn_blocking`, `spawn_local`, per-worker reactors and timers.

**D10. Selection.** A candidate becomes the default for a flavour, and the others are deleted with the selector, only when the maintainer approves and the evidence shows: (a) every candidate passes the same conformance, HTTP, SSE, stress and allocation suites; (b) against the reference and plain Tokio on [`candidate-matrix.md`](../plans/candidate-matrix.md), no workload class where it is behind the reference with intervals apart, and an advantage over the reference and over plain Tokio stated for the classes where it leads; (c) fairness and tail data on the skew tier (C6); (d) soaks of the final candidate; (e) a Linux host or the gap named. Until then no candidate's advantage is a default.

## Consequences

- Native spawn and join under the first-party candidates falls to the figures in [`candidate-matrix.md`](../plans/candidate-matrix.md). The crate is 1,000-odd lines of safe Rust to maintain, with loom models of its idle-worker protocol and of shutdown to keep passing and a conformance run in each mode. No unsafe code is added or requested.
- ADR-001 kept `async-executor` as the mature reference and fallback. This ADR keeps it as the reference candidate and the default until the evidence selects another; nothing leaves production before then. The cost is a selector and two executor hooks that exist only for the comparison, and they are deleted with the losers.
- The reference backend's registry-lock paragraph in ADR-006 stays true of the reference; the figures above are what the candidates change.
- The public surface does not grow: the selector is behind the `candidates` feature and the builder and `Scheduling` are proposals.

## Confirmation

| Row | Claim | Evidence | State |
| --- | --- | --- | --- |
| C1 | Shutdown drops every task and the state is freed, and a future dropped on a foreign thread sees its own runtime | `crates/turul-rt-executor/tests/lifecycle.rs` (16 tests in each of three modes, two of them for the discard function, each property broken on purpose and caught); `crates/turul-rt/tests/executor_form.rs` (18 tests, scoped and per-task) and `crates/turul-rt-native/tests/runtime_context.rs` (9), failing first with the discard function removed; Miri on the library, lifecycle and fairness tests (three of the thread tests skip themselves there) | done |
| C2 | One allocation per spawn | `crates/turul-rt-executor/tests/allocations.rs`; `crates/turul-rt/tests/executor_allocations.rs` for both `scoped` values; `turul-rt-native` `a_spawn_allocates_once` on every candidate | done |
| C3 | The native, HTTP transport, SSE, soak-harness and concurrency-harness tests pass on every candidate | `scripts/check-candidates.sh`, one release run of those packages for each of the five candidates | done |
| C4 | Local queues do not hold a task behind a long poll while a worker sleeps | `crates/turul-rt-executor/tests/fairness.rs` in the local-queue and slot modes; the wake rule broken on purpose is caught | done |
| C5 | The idle-worker protocol loses no wake-up | `crates/turul-rt-executor/src/idle.rs`: a loom model built from the module's own code, two workers and two queued tasks, and a woken worker that goes away; three pre-emptions; removing the fence in `wake_one` or the hand-on in `leave` is caught; the fence in `sleep` is not distinguishable by loom | done |
| C5a | Shutdown and spawning races lose or double-drop no task | `crates/turul-rt-executor/src/model.rs`: loom models of the real executor (a spawn while shutdown runs, a wake while shutdown runs, a worker on the shared queue, with a local queue and with a slot ending with shutdown); breaking the registry's closed flag fails three, removing the idle wake in shutdown deadlocks the worker model; `async-task`'s own atomics are opaque to loom | done |
| C6 | Tail latency and fairness of each candidate | the skew study over every candidate (`candidate-skew.tsv`, [`candidate-matrix.md`](../plans/candidate-matrix.md)); `crates/turul-rt-executor/tests/fairness.rs` in the local-queue and slot modes | done for the skewed open-loop load at two loads on macOS; starvation tests for the shared-queue interval not done |
| C7 | HTTP and event-stream behaviour on every candidate | the `candidates` study of the `concurrency` harness (immediate requests and 1,000 open event streams), per-thread CPU and instruction counts, and the timer wake-up experiment, all in [`candidate-matrix.md`](../plans/candidate-matrix.md) | done; the D7 worker-identity experiment is not run |
| C8 | Soak tiers and a Linux host | `docs/plans/status-2026-12.md` | not done |

## Decisions for the maintainer

1. The selection rule (D10): which evidence selects a default for each flavour, and that the losing candidates and the selector are deleted in the same slice. Until then the reference is the default.
2. The contract: `Backend::executor` lends `Option<Lent>` (a borrow with the `scoped` flag), as implemented behind the `executor` feature (D5).
3. Whether the builder in each backend crate and `#[turul_rt::main]` are built now (D4; designed in `runtime-configuration-design.md`).
4. Whether `Scheduling` is public now or arrives with the second policy that qualifies (recommended; D3).
5. Whether worker affinity or adaptive placement and class-aware scheduling are built, and in which order (D3); neither exists today.
6. Whether the reactor wake-up worker-identity experiment goes ahead (D7).

## Revision log

| Date | Change |
| --- | --- |
| 2026-12-21 | The first-party executor moved to `crates/turul-rt-executor` and is a set of candidates beside the reference, not a replacement: `Lent`, `Backend::reference_executor`, the discard function, worker-scoped handles, stealable slots, the `candidates` feature and `TURUL_RT_NATIVE_CANDIDATE`; D2, D3, D4, D5, D7 and D8 rewritten, D10 (selection) added, confirmation rows moved to `crates/` and C5a added, decisions renumbered. Measurements are in `docs/plans/candidate-matrix.md`. |
| 2026-12-21 | Added the layer split, the burst-size sweep, the padding, batched-stealing and last-in-first-out variants and the event-stream study to the context, the last-in-first-out row to D3, D8 (renumbering the undecided list to D9) and decisions 6 and 7. |
| 2026-12-21 | Proposed. Reviewed by a separate Opus pass, which corrected the claim that the shared queue never wins, found the fairness defect and the post-shutdown poll, and pointed out the staged scheduler requirements and the withdrawn second hook. |
