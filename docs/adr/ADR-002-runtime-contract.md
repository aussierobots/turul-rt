# ADR-002: Runtime contract: handles, tasks, cancellation and the backend interface

| Field | Value |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-20 |
| Deciders | Nick (maintainer of turul-a2a and turul-mcp-framework) |
| Repository | `aussierobots/turul-rt`, `docs/adr/ADR-002-runtime-contract.md` |
| Scope | `turul-rt` (the contract), `turul-rt-tokio` (a backend), and the backends that follow (`turul-rt-native`, `turul-rt-wasm`) |
| Related | ADR-001 (Runtime contract, Native runtime, Dependency policy); ADR-006 (native backend, planned); ADR-007 (synchronisation, planned) |
| Supporting material | [Runtime contract and tokio backend](../plans/runtime-contract.md): measurements, deviations, mutation results |
| Amends | ADR-001 "Sketch": the `Backend` trait gains `executor()`; `spawn_local`, `spawn_blocking`, `capabilities` and `shutdown` are staged (see D9) |

## Context and problem statement

ADR-001 fixed the shape of the runtime contract: a `RuntimeHandle` over an erased `Backend`, a task wrapper that every backend runs, `JoinHandle`, `JoinError`, `TaskScope` and `CancellationToken`. It left five things to this ADR: the `Backend::spawn` signature (the native backend must reach one allocation per spawn), the exact semantics of abort, join and panic, the cancellation token, the execution classes with the cooperative budget, and how a backend proves it is compatible.

The contract is built and measured on the tokio backend. What the measurements say:

| Fact | Value | Source |
| --- | --- | --- |
| Allocations per spawn, plain tokio | 1.00 (128 B) | `benchmarks/runtime-contract`, dhat |
| Allocations per spawn, the contract on tokio | 3.00 (256 B): the shared record, the boxed task, tokio's record | same |
| Allocations per spawn, the wrapped form without a backend | 2.00 (128 B) | `allocations.tsv` for the bytes; `crates/turul-rt-core/tests/executor_allocations.rs` for the block count (it counts blocks only) |
| `spawn_join` on the current-thread flavour | 1.04 × plain tokio | runtime-contract.md, Results |
| `spawn_join` on the multi-thread flavour | 1.91 × plain tokio (342.5 against 179.5 ns) | same |
| Spawn phases, medians | spawn 164 ns plain, 254 ns plain with the contract's allocations, 298 ns the contract | `benchmarks/runtime-contract/spawn-phases.tsv` |

The multi-thread gap is mostly the two extra allocations: hand-run experiments that remove the mutex slot, `catch_unwind`, the runner waker or the handle clone each recover under 15 ns of the 173 ns gap, while plain tokio spawning a boxed future costs 196 ns, and mimalloc narrows nothing (runtime-contract.md, "Hand-run experiments"). Nick accepted the cost on tokio (option A) so that `turul-rt` stays free of `unsafe`.

The problem: how does a backend that owns its executor give `turul-rt` one allocation per spawn, without `unsafe` in `turul-rt`, without a second scheduler, and without giving up the one definition of what running a task means.

## Decision drivers

1. One definition of task semantics: the handle installed around every poll, panic capture, the order in which a future is dropped. A backend must not be able to get these wrong.
2. One allocation per spawn on the native backend (ADR-001).
3. Safe Rust only in `turul-rt` and every first-party crate (ADR-001, Native runtime).
4. `Backend` stays object-safe, and anyone can write a backend: the open set is a goal of ADR-001.
5. wasm32: futures are not `Send`, and there is no executor thread.
6. Hand-written concurrent protocols have loom models; maintained crates carry what they already test.
7. Minimum code: nothing is built that no consumer needs yet.

## Considered options for the spawn contract

| Option | One allocation on native | `unsafe` in turul-rt | Native keeps `async-executor` | Open set of backends | Verdict |
| --- | --- | --- | --- | --- | --- |
| A. Status quo: only `Backend::spawn(ErasedTask)` | No: 3 (the wrapped form allocates twice, the executor's record once) | No | Yes | Yes | Fails driver 2 |
| B. `Backend::spawn<F>` generic, or a closed enum of backends | Yes | No | Yes | No: not object-safe, or closed | Fails driver 4 |
| C. A record in `turul-rt` that holds the pinned future, built with `unsafe` | Yes | Yes | n/a | Yes | Fails driver 3; needs an unsafe exception under ADR-001's policy |
| D. `async-task` `Runnable`s handed to `Backend::schedule(Runnable)` | Yes | No | No: native needs its own executor loop | Yes | Native would need its own executor loop now, which is what the scheduler milestone plans and the reference backend deliberately is not; the reference backend would stop using `async-executor`, an ADR-001 table item. Not needed to reach one allocation on the reference backend |
| E. The existing wrapper passed to `executor.spawn(Run)` | No: 2 (shared record and the executor's record) | No | Yes | Yes | Fails driver 2 |
| F. Inline small futures in the shared record | Partly | Yes | n/a | Yes | Enlarges every record for the sake of some; needs `unsafe` |
| **G. `Backend::executor()`: the backend lends its `async_executor::Executor`; `turul-rt` spawns on it and the `JoinHandle` reads the executor's task** | **Yes: 1.03 measured** | **No** | **Yes** | **Yes** | **Chosen** |

Scope of G: it serves the reference backend, whose executor is `async-executor`. ADR-001's own scheduler (ADR-009) has its own executor and cannot return an `async_executor::Executor`, so it has a hook of its own. `turul-rt-core` therefore has two, both default methods, tried in this order: `Backend::executor`, which lends the first-party executor, then `Backend::reference_executor`, which returns the `async_executor::Executor`; a backend with neither is spawned on through the wrapped form. Both name a concrete scheduler crate in the contract, which is debt to be settled before 1.0.

Why G holds: `async-executor` allocates one record per task, holding the future, the output and the awaiter's waker, and `turul-rt` hands it a `Body` (D2) that already does what `Run` does for the wrapped form. The handle then needs no record of its own. The cost moves from `unsafe` in `turul-rt` (C) to a dependency on a maintained crate that the native backend uses anyway (ADR-001 names `async-executor` and `async-task`).

## Decision outcome

### D1. Two forms of a spawn

`Backend::spawn(&self, task: ErasedTask)` stays: it is the portable form, which every backend can run, and the tokio backend and every test backend use it. `ErasedTask` is a boxed future that carries its own handle, output, abort and panic handling. A backend that stops before the task ends drops it, and its handle reports `Cancelled`.

The executor form lends the task allocation to an executor, so a spawn allocates once. It has two hooks, one for each executor under measurement, each with a default that returns `None`:

- `Backend::executor(&self) -> Option<Lent<'_>>`, behind the `executor` feature, lends a `turul_rt_executor::Executor` by reference. `Lent { executor, scoped }` says also whether every thread that polls the executor's tasks has the runtime current (D2).
- `Backend::reference_executor(&self) -> Option<Arc<async_executor::Executor<'static>>>`, behind the `reference-executor` feature, lends an `async-executor` as a counted reference, and its tasks always carry their handle.

Both exist on targets other than wasm32 and outside loom builds, so a backend's own loom builds gate their impl the same way. `RuntimeHandle::spawn` asks for `executor`, then `reference_executor`; when one returns an executor it spawns the task's `Body` on it directly and never calls `Backend::spawn`. When both return `None`, the wrapped form runs through `Backend::spawn`. A backend that returned an executor and later returns `None` (the reference backend after shutdown) therefore receives wrapped tasks, which it drops.

The hooks and their dependencies sit behind two features of `turul-rt-core`, which the native backend enables; a tokio user builds neither `async-executor` nor `turul-rt-executor` nor `parking_lot`. The two executors exist so that the first-party one is measured against the reference; both stay while their schedulers are retained, and removing one is a decision of its own (ADR-009 D10).

Rules for a backend that returns an executor:

1. Its workers run the executor (`run` or `try_tick`); nothing else polls its tasks.
2. Tasks hold a `RuntimeHandle`, which holds the backend, unless the backend is scoped (D2). The last handle can therefore drop on a worker thread, inside a task's drop. A backend whose `Drop` joined its workers would join its own thread, so worker ownership and the shutdown trigger live outside the `Backend` value (in the runtime object the caller holds), as in `turul-rt-native`. A backend that kept the tasks it was given for good could never be dropped while a task is pending, in the wrapped form as much as in the executor form (a test backend with a task list closes the cycle): whatever holds the tasks must be emptied by an owner outside the `Backend` value, as `turul_rt_tokio::Runtime` does by shutting tokio down.
   - The reference executor is kept behind a slot that shutdown empties; `reference_executor()` returns `None` from then on, and the last `Arc` dropped cancels the tasks the executor holds.
   - The first-party executor is owned by the backend and lent by reference. Its `shutdown` drops every task it holds, then closes the queues, which breaks the cycle (ADR-009 D11 orders this); a spawn after shutdown drops its task at once; and `RuntimeHandle::new` registers a discard function (D2) so that these drops happen with the runtime current.

   Their handles report `Cancelled`, after each future has dropped with its runtime current (D2).
3. It supplies time (`now`, `wall_now`, `sleep_until`) as every backend does.
4. Its runtime object may be dropped anywhere, including by one of its own tasks, as happens when a task holds the last owner. That drop neither panics nor waits for its own thread: it starts the shutdown and returns, and the workers end after it. The tasks still pending are cancelled with the runtime current. `crates/turul-rt-core/tests/common/destruction.rs` holds both backends to this, and the reference scheduler's gap in it is in ADR-006 D6.

### D2. What running a task means: `Body`

`Body<Fut>` is the one definition. Both forms run it.

- It installs the task's `RuntimeHandle` in a thread-local around every poll, moving it in and out so a poll touches no reference count, and restores the previous handle after. `RuntimeHandle::current()` therefore follows a task across workers on any backend. A task on a scoped backend (`Lent::scoped`) holds no handle and installs nothing: every thread that polls its executor's tasks has entered the runtime (`RuntimeHandle::enter`) for its whole life, and restores the previous handle when it leaves. That includes a thread that ticks the executor by hand. A backend that cannot promise this leaves `scoped` false. `turul-rt-native/tests/runtime_context.rs` pins the observable behaviour on every candidate: every poll on every worker, after migration, in nested runtimes, after a panic, while shutdown waits for a running poll, and for a thread that is not a worker.
- Where a future is dropped on a thread that is not one of the backend's own (a wake or an abort that raced the closing of the queues; a spawn once shutdown has begun), the first-party executor's discard function destroys the task with the runtime current, or with none installed if the runtime is already gone (`RuntimeHandle::try_current` then answers with the process default, if one is set). `RuntimeHandle::new` registers it once and holds the backend weakly, because the backend owns the executor; it costs nothing on the spawn path and the task carries nothing for it. Without it a destructor that calls `RuntimeHandle::current()` would see the wrong runtime, or none, which a test pins (`a_task_woken_on_another_thread_during_shutdown_is_dropped_with_its_runtime`).
- It catches a panic with `catch_unwind` and returns it as `JoinError::Panicked`. With `panic = "abort"` the process aborts, as before.
- It drops the future with the handle installed when the future returns, panics, is cancelled or the task is dropped by its backend or executor (`PinnedDrop`). A panic in a destructor during that drop is caught and discarded: the task has already ended.
- A task whose future is already gone polls as `Cancelled`.

`Run` (the wrapped form) is `Body` plus the shared record and the abort flag. It no longer carries drop logic of its own.

### D3. `JoinHandle` semantics

| Operation | Contract |
| --- | --- |
| Await | `Ok(output)`, or `Err(JoinError)`. Polling again after `Ready` panics: "`JoinHandle` polled after it returned its result" |
| `abort()` | Requests cancellation. While the runtime runs, the future is dropped by the worker that runs it, never by the caller; once shutdown has begun it may be destroyed by the thread shutting down or by whichever finds the queues closed. Either way its destructor runs with the task's handle current, or with none installed if the runtime is gone |
| Await after `abort()` | `Err(Cancelled)`, and only once the future has been dropped: a future's guards have run before its handle reports the cancellation |
| `abort()` on a finished task | No effect; awaiting returns the output |
| `abort()` racing completion | Either result is allowed. If `is_finished()` was already true before the abort, the output is guaranteed |
| `abort()` twice, or from many threads | The same as once |
| Drop | Detaches: the task keeps running; its waker is released |
| `is_finished()` | True once the result can be taken. After an abort it becomes true only after the future has dropped |
| Panic in the future | `Err(Panicked(PanicPayload))` |
| Waker | A handle polled with a new waker wakes the new one |
| Auto traits | `JoinHandle<T>` is `Unpin` whatever `T` is, and `Send + Sync` when `T: Send` |

The wrapped form implements this with the shared record and its loom models (nine, run without a pre-emption bound). The executor form implements it over the executor's own task, as D4 states.

### D4. The executor form of the handle

The handle holds the executor's task (the `FallibleTask` of either executor, wrapped in one enum) in one of five states behind a lock that allocates nothing: `Running`, `Cancelling` (cancellation requested, future not yet dropped), `Busy` (taken out of the lock while a waker runs), `Done` (an abort found the task finished) and `Taken`.

- `abort()` takes the task out of the lock, boxes `FallibleTask::cancel()` and polls it once with a waker that does nothing. That first poll sets the task cancelled and wakes whoever awaits the handle at once, so the awaiter polls the handle again and registers its own waker. It allocates the box on the abort path only, never on spawn or join.
- `FallibleTask::cancel` is a lazy `async fn`: its body does not run before it is polled. Left unpolled it requests nothing until the handle is next polled; dropped, it would cancel (the captured task's `Drop` does) but lose the output and the wait for the future's drop. The handle polls it once at once, and again later.
- `is_finished()` after an abort polls the stored cancellation with the waker the handle was last polled with. A poll with another waker would replace the awaiting task's registration, and the awaiting task would never wake (the `checking_whether_a_cancelling_task_finished…` test pins this).
- `poll` takes the state through `&mut self`: it cannot overlap `abort` or `is_finished`, which take `&self`, so it does not lock.
- The lock is `parking_lot::Mutex`. A `std::sync::Mutex` allocated on its first lock on the macOS toolchain used here (a dhat probe: the first lock allocated once, the second none), which would break the one-allocation gate on that host. `parking_lot` is declared once in `[workspace.dependencies]` and gated to targets other than wasm32.
- Dropping the handle detaches the task (`Task::detach`). `async-task`'s own drop cancels, so the detach is explicit.

### D5. `JoinError` and `PanicPayload`

`JoinError` is `#[non_exhaustive]`: `Cancelled` and `Panicked(PanicPayload)`, with `is_cancelled`, `is_panic` and `into_panic`. It is `Send + Sync` and converts into `Box<dyn Error + Send + Sync>`. `Display` is `task panicked: {message}` when the panic carried a `&str` or `String`, and `task panicked` otherwise.

`PanicPayload` holds the payload and, beside it, the message read when the panic was caught (`message(&self) -> Option<&str>`). The payload sits in a `Mutex<Option<Box<dyn Any + Send>>>` that nothing locks and whose `Option` is never `None`: the lock exists only to make the type `Sync`. A caller logs the message or re-raises the payload with `resume_unwind`.

### D6. `CancellationToken`

A token is a clone-shared flag. Cancelling a token cancels every descendant; cancelling a child never reaches its parent. `child_token` of a cancelled token starts cancelled. `cancelled()` is a future that completes once the token is cancelled, and a cancel between a check and a wait is not lost. `is_cancelled` is one atomic load. The token depends on `event-listener`, which has no runtime dependency, and has no tokio type in its API.

The invariants are written in `cancel.rs`, and checked by five loom models (run with at most four pre-emptions), a property test, a differential test against `tokio-util`'s token on the tokio backend, and wake-up tests. Two limits are recorded in runtime-contract.md and stay: deep nesting recurses in `cancel` and in drop, and `child_token` clears dropped children only when its list is full.

### D7. `MaybeSend`, `MaybeSync` and `BoxFuture`

`MaybeSend` and `MaybeSync` are `Send` and `Sync` on targets other than wasm32 and are empty on wasm32. Every user-implemented trait and every spawn bound uses them. `BoxFuture<'a, T>` is `Pin<Box<dyn Future<Output = T> + Send + 'a>>` on native and has no `Send` bound on wasm32. trybuild fixtures check each user-implemented trait on native; `turul-rt-fixtures` compiles implementations on both wasm32 targets, holding a non-`Send` type there.

The executor form is `Send`-only and therefore absent on wasm32; wasm32 backends use the wrapped form, which has no `Send` bound.

### D8. The conformance suite is the compatibility test

`turul_rt::conformance::CHECKS` lists every check once. A backend crate runs all of them on each flavour it offers, in its own tests, and reports every failure together. A backend is compatible when every check passes and, for a backend that returns an executor, its allocation test and the executor-form task tests pass on it. The checks cover spawn and join, ping-pong, abort, panic, task context, detach, scope cancellation and nesting, the token, the bounded channel and time. A new check reaches every backend because there is one table.

`turul-rt-native` (ADR-006) owns an executor on worker threads; the checks and the executor-form tests run on it, in `crates/turul-rt-native/tests`. The contract's second form is therefore proven by a shipped backend, and the wrapped form by the tokio backend and the hand-driven backend in `turul-rt/tests/common`.

### D9. Execution classes: decided, staged

The semantics ADR-001 gives stand: `Control`, `User`, `Blocking`, `Cpu`, with durable work accepted into `turul-task` before it runs as `User` or `Cpu`. The four classes are the whole priority vocabulary: a task's priority is its class, and there are no numeric levels.

The API, proposed and not built:

- `TaskClass`, `RuntimeHandle::task() -> TaskBuilder` with `.class(..)` and `.name(..)`, `RuntimeHandle::spawn_blocking`, and `capabilities() -> &HostCapabilities` (types owned by ADR-004).
- A class is set where work starts. A scope or a builder sets it, and `spawn` stays as it is. By default only `User` is inherited: a task spawned from a `Control`, `Cpu` or `Blocking` task without a class is `User`, so that handlers spawned by connection handling, and I/O spawned by heavy work, do not take a class that does not fit them. Which classes are inherited, and the class of a task spawned outside any task (`User`), are settings.
- Policy is configuration of the runtime, not of the code that spawns: each class's share of the workers (with a minimum that keeps `User` from starving), its turn, whether workers are reserved for `Control` and how many, the sizes of the `Blocking` and `Cpu` pools and whether idle workers are lent. Each has a default and is set as the other native settings are: in the builder, by the macro or by variable. Code that configures nothing behaves as today.
- This proposes changing ADR-001 requirements 4 and 7, which reserve a `Control` worker: the reservation becomes a setting, none by default until measurement shows one is needed. ADR-001 is amended when the maintainer agrees, and ADR-009 D10's criteria are judged with whatever setting meets them.
- Not settled: how a class reaches a backend (`Backend::spawn` and `executor()` carry none today), what looking it up costs each spawn, and what a spawn onto another runtime takes with it. The design of the first build answers these.
- Operating system thread priority is a separate setting of a pool of threads, unset by default. It does not stand for a class. How far it can be raised or set at all depends on the platform, and a setting the platform cannot honour is an error.
- A backend says through `capabilities()`, which gains a field for it, what it schedules by. One that does not schedule by class (Tokio, WebAssembly) accepts `Control`, `User` and `Cpu`, keeps the class for inheritance and runs the task; `Blocking` follows ADR-001, so `spawn_blocking` is `Unsupported` where there are no threads; a reservation asked of it is an error.
- Built first on the native backend, as experimental settings, with a test on every backend. Until it lands every task is `User`.

- What has been measured, in a design investigation only: at 0.7 of capacity, keeping heavy work on its own workers and lending it idle ones held short and control p99 at 0.2 ms (0.9 and 1.1 ms on the shared executor), with the heavy class's median at 1.5 ms against 312.2 under a fixed split. Three runs a cell; the dispatcher knew each request's class in advance and the policy was not tuned ([`performance-investigation.md`](../plans/performance-investigation.md)). A design that works without that knowledge is not built.
- `spawn_local` follows the same rule. `Executor` is `Send`-only, so a local spawn uses `async_executor::LocalExecutor` (a second lent type) or the wrapped form; the first consumer decides. `shutdown(grace)` follows the same rule.
- `TaskScope` is cancel-only today (no join, no drain) and the lifetimes table in ADR-001 belongs to the frameworks that own those lifetimes; no further decision is taken for them here.
- Today the tokio backend stops by dropping its runtime, and the executor backend by emptying its executor: each cancels pending tasks and drops their futures, and no backend drains. Cancelling every pending task and dropping its future is required of every backend. The released reference does not meet it for a task woken while its executor is dropped (ADR-006 D6, smol-rs/async-executor#167): it is a known non-conforming development implementation, not eligible as a final default (ADR-009 D10).

### D10. The cooperative budget: open

A task that loops on operations that are always ready never yields and starves its worker. Tokio's primitives are under tokio's budget; `turul-rt`'s are not. Today this is a documented gap on the tokio backend (runtime-contract.md, Known limits) and the native backend inherits it until decided. Nothing is decided here.

This budget bounds one poll of one task. It is not the length of a worker's turn between looks at I/O (ADR-009 D7), which ends only between tasks and so does nothing against a task that never yields. The computing in the mixed-load measurements there completes no `turul-rt` operation, so a budget counted in operations would not act on it: those figures are no evidence for or against this budget.

**One question is open: does the first contract have a budget?** Two recommendations have been made and neither is chosen:

- **A budget of 128 operations.** `turul-rt` owns a per-poll budget of 128 operations that `Body` resets before each poll, the bounded channel, `JoinHandle` and `CancelledFuture` spend one unit per completion, and an exhausted budget wakes the task and returns `Pending`, so the budget holds on every backend for turul primitives.
- **No budget in the first contract.** Document that a caller keeps long CPU work off the runtime, and decide with execution classes (D9) once a workload shows starvation.

What the first must still solve: the root future of `block_on` and `enter` never runs through a `Body`, so it would either be unbounded or, once spent, return `Pending` forever; tokio treats that case as unconstrained and so must this. The native backend has landed without it: the budget is deferred until a single-worker test shows the starvation and the maintainer approves it. None is built before then.

## Consequences

Good:

- The executor form reaches one allocation per spawn (1.03 blocks per spawn measured on `turul-rt-native`; the fraction is the executor's unbounded queue, which allocates a new 31-slot block every 31 pushes and every wake pushes, so it is a steady cost of about 1/31 per schedule, and the registry growing) without `unsafe` in `turul-rt`; the wrapped form is unchanged for tokio and every other backend.
- Context, panic capture and drop order are defined once, in `Body`, for both forms.
- The reference backend keeps `async-executor` as ADR-001 names it.

Drawbacks and risks:

- `async_executor::Executor` is part of `turul-rt-core`'s public API on native targets. A backend that wants a different executor uses the wrapped form and the cost that comes with it. A change of executor crate is a breaking change.
- Loom cannot model `async-task`. The executor form is covered by its upstream tests, the conformance checks, the executor-form task tests (concurrent aborts, abort racing completion, shutdown), and Miri (`scripts/check-miri.sh`) over the parts of `turul-rt-core` that use no sockets, threads or timers, which includes the executor-form tests on a hand-ticked executor; Miri is single-threaded there, so the concurrent aborts are checked only by the native backend's tests. Seven mutants of the executor handle were each killed by a test when the handle was written; the mutants were hand edits and are not kept in the repository, so that claim cannot be repeated from the tree.
- No loom model covers the executor handle's five states, because loom cannot model `async-task`; the single-threaded Miri run and the native tests of concurrent aborts stand in for it.
- The executor handle takes a lock for `abort` and `is_finished`. The lock is `parking_lot::Mutex`, a dependency of `turul-rt-core` on native targets, and it is the cheapest lock that allocates nothing here.
- `abort` allocates a box. `is_finished` after an abort polls the cancellation, which can wake the awaiting task.
- The tokio backend stays at three allocations per spawn. Nick accepted that (option A).
- The budget (D10) is open, and execution classes (D9) are decided and not yet built.

## Confirmation

| Decision | Confirmed by |
| --- | --- |
| D1, D2 | `crates/turul-rt-native/tests/tasks.rs` (24 tests), `conformance.rs`, the existing wrapped-form suites (`task_record`, `handle_api`, `scope`), conformance on both tokio flavours |
| D1 one allocation | `crates/turul-rt-core/tests/executor_allocations.rs` (dhat): executor form in [1.0, 1.1) blocks per spawn, wrapped form in [2.0, 2.1) |
| D2 drop with the handle installed | `a_future_dropped_by_an_abort_sees_its_runtime_handle`, `shutdown_cancels_pending_tasks_…`, `an_aborted_task_is_dropped_with_its_handle_current`, `a_task_dropped_by_its_backend_is_dropped_with_its_handle_current` and `a_destructor_that_panics_on_abort_does_not_escape_the_backend` (wrapped form) |
| D3 | `a_future_is_dropped_before_its_aborted_handle_resolves`, `an_abort_racing_completion_…`, `aborts_and_finished_checks_from_many_threads_agree`, `an_abort_after_the_task_finished_keeps_its_output`, `polling_a_handle_again_after_it_returned_panics`, nine loom models for the wrapped form |
| D4 | the mutants `abort_never_polls_cancel`, `is_finished_polls_with_noop`, `cancelling_waker_not_remembered`, `is_finished_never_polls_cancel`, `abort_keeps_no_output`, `drop_cancels_instead_of_detaching`, `body_drop_without_handle` each fail a test |
| D5 | `task_record.rs` (`a_join_error_prints_both_variants`, the three panic-message tests) |
| D6 | five loom models, `token_properties.rs`, `token_wakeups.rs`, the differential test, `token_api.rs` |
| D7 | `markers.rs`, the trybuild fixtures, `turul-rt-fixtures` on both wasm32 targets |
| D8 | `conformance::CHECKS`, run by `turul-rt-tokio/tests/conformance.rs` and `turul-rt-native/tests/conformance.rs`; `check_abort_drops_the_future_first` covers drop-before-result and the handle in the drop for every backend. The executor-form task tests and the allocation test live in `turul-rt/tests` on a private test backend; the tests of the executor form run on the shipped backend in `turul-rt-native/tests`, and `turul-rt/tests/executor_form.rs` runs the same semantics on a hand-ticked executor under Miri; `executor_allocations.rs` keeps the one-allocation and two-allocation comparison on a backend that is never driven |
| Dependencies | `cargo deny` bans tokio outside its wrapper list; `scripts/check-tokio.sh`; `async-executor` and `parking_lot` sit under a target condition |
| Exit | `scripts/ci-gates.sh` passes all gates |

Owners (one definition each; no wire or persisted artifact here, so no schema digest applies):

| Concept | Owning symbol | File |
| --- | --- | --- |
| What running a task means | `Body` | `crates/turul-rt-core/src/task.rs` |
| The wrapped form | `task::new`, `Run`, `Shared` | `task.rs` |
| The executor form | `task::spawn_on`, `executor::Handle` | `task.rs` |
| The two forms' choice | `RuntimeHandle::spawn_fallible` | `crates/turul-rt-core/src/handle.rs` |
| Backend interface | `Backend` | `handle.rs` |
| Task outcome | `JoinError`, `PanicPayload` | `task.rs` |
| Cancellation | `CancellationToken`, `CancelledFuture` | `crates/turul-rt-core/src/cancel.rs` |
| Platform bounds | `MaybeSend`, `MaybeSync`, `BoxFuture` | `crates/turul-rt-core/src/marker.rs` |
| Backend compatibility checks | `conformance::CHECKS` | `crates/turul-rt-core/src/conformance.rs` |

## Revision log

| Date | Change |
| --- | --- |
| 2026-12-24 | Both executor hooks stay while their schedulers are retained. |
| 2026-12-23 | D10: the two recommendations put as one open question. D9: the lending measurement recorded. |
| 2026-12-23 | The two executor hooks and their order; feature and dependency ownership moved to `turul-rt-core`; where cancelled futures are destroyed; the reference named non-conforming at shutdown; budget deferred. |
| 2026-12-23 | D10: told apart from the length of a worker's turn; still open. |
| 2026-12-20 | Proposed. Reviewed by a separate Opus pass: scope of G stated against the scheduler milestone, D4 and D1 text corrected, D10 made an open question, `is_finished` fix for aborting a finished task, dependencies moved behind the `executor` feature |
| 2026-12-20 | `ScopeHandle` (a non-owning spawn and cancellation handle, from `TaskScope::handle`), `RuntimeHandle::timeout` and `Elapsed` added for the HTTP contract (ADR-003 D4). |
| 2026-12-20 | The executor-form tests moved to `turul-rt-native/tests`, so the contract's second form is proven by a shipped backend; two test-only executor backends remain in `turul-rt/tests` (`executor_form.rs`, which runs under Miri, and `executor_allocations.rs`, which is never driven). A shutdown that dropped the executor under the slot lock deadlocked a current-thread runtime whose task destructor spawned; the lock is now released first, and `turul-rt-native/tests/tasks.rs` covers it. |
| 2026-12-21 | Rule 4: a runtime dropped by its own task, which panicked on the tokio backend and failed to join its own thread on the native one. |
| 2026-12-20 | Unsafe policy of ADR-001 applied: driver 3 now reads safe Rust only in every first-party crate, and option C needs an exception under that policy. |
| 2026-12-21 | The executor form has two hooks for two executors, `Backend::executor` (first-party, returning `Lent` with the `scoped` promise) and `Backend::reference_executor` (`async-executor`), behind two features (D1). A scoped backend's tasks carry no handle and its threads enter the runtime once; the first-party executor destroys discarded tasks with the runtime current through a discard function that `RuntimeHandle::new` registers (D2). The handle state wraps either executor's task (D4). Both executors stay until a comparison selects one (ADR-009).
| 2026-12-21 | Discard cases corrected: an abort reaches the discard function only during or after shutdown, and a task destroyed after its runtime is gone has no runtime current; the executor is driven by `run` or `try_tick`. |
| 2026-12-22 | The first-party executor destroys tasks outside its schedule functions and without recursion (ADR-009 D11). |
| 2026-12-22 | ADR-013 (Proposed) renames the crate this contract lives in to `turul-rt-core`, behind a `turul-rt` facade. The contract itself, `Backend` included, is unchanged. |
| 2026-12-22 | `Backend` requires `Any`, and `RuntimeHandle::backend::<B>()` gives the backend behind a handle by type (ADR-013 D5). |
| 2026-12-24 | D9: a task's priority is its class; classes are inherited, scheduling policy and thread priority are separate runtime settings, and the reserved `Control` worker is a setting rather than a rule. Proposed, not built. |
