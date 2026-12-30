# ADR-002: Runtime contract: handles, tasks, cancellation and the backend interface

| Field | Value |
| --- | --- |
| Status | Accepted (2026-12-25) |
| Date | 2026-12-20 |
| Deciders | Nick (maintainer of turul-a2a and turul-mcp-framework) |
| Repository | `aussierobots/turul-rt`, `docs/adr/ADR-002-runtime-contract.md` |
| Scope | `turul-rt-core` (the contract; text older than ADR-013 calls it `turul-rt`) and the backends `turul-rt-tokio`, `turul-rt-native` and `turul-rt-wasm` |
| Related | ADR-001 (Runtime contract, Native runtime, Dependency policy); ADR-006 (native backend); ADR-007 (synchronisation, planned); ADR-014 (WebAssembly backend) |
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

The multi-thread gap is mostly the two extra allocations: hand-run experiments that remove the mutex slot, `catch_unwind`, the runner waker or the handle clone each recover under 15 ns of that session's 173 ns gap, while plain tokio spawning a boxed future costs 196 ns, and mimalloc narrows nothing (runtime-contract.md, "Results"). Nick accepted the cost on tokio (option A) so that `turul-rt` stays free of `unsafe`.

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

`Backend::spawn(&self, task: ErasedTask)` stays: it is the portable form, which every backend can run, and the tokio and WebAssembly backends and the hand-driven test backend use it. `ErasedTask` is a boxed future that carries its own handle, output, abort and panic handling. A backend that stops before the task ends drops it, and its handle reports `Cancelled`.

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
4. Its runtime object may be dropped anywhere, including by one of its own tasks, as happens when a task holds the last owner. That drop neither panics nor waits for its own thread: it starts the shutdown and returns, and the workers end after it. `crates/turul-rt-core/tests/common/destruction.rs` holds the native and tokio backends to this.

**Ownership and shutdown.** Every backend must cancel every pending task when it stops and drop its future with the runtime current, or with none if the runtime is already gone (D2). None drains. None promises that every destructor has run when the call returns: a handle tells, since it reports `Cancelled` only once the future has been dropped (D3).

| Backend | What holds the tasks | How it stops | What may still be to run when the call returns |
| --- | --- | --- | --- |
| Native, first-party scheduler | an executor that the backend owns and lends by reference | joins its workers, then `Executor::shutdown` destroys the tasks and closes the queues (ADR-009 D11) | a task whose wake or spawn raced the closing, which a cleanup thread destroys (D2) |
| Native, `reference` | an `async_executor::Executor` in a slot, shared with the workers | empties the slot and joins its workers; the last reference dropped cancels the tasks | the tasks of the fault below, and all of them while a spawn on another thread still holds the executor |
| Native, called on one of its own workers | as above | detaches its threads instead of joining them | first-party: the calling task and what other workers hold; `reference`: every pending task, until the last worker ends |
| Tokio | Tokio's runtime | drops it, or calls `shutdown_background` where a Tokio runtime is current on the thread | dropped, which waits: a task whose spawn raced it, which the spawning thread destroys; after `shutdown_background`: any task |
| Browser | the page's event loop, which cannot be told to drop a task, so each task watches its runtime's token | dropping the runtime cancels the token | every task, until the event loop next polls it |
| WASI | `wstd`'s executor inside `block_on`, and a list of what was spawned outside one | the end of the root future cancels what still runs, and dropping the runtime drops the list | nothing once `block_on` has returned, which it does only when the cancelled tasks have ended |

The released reference does not meet the requirement for a task woken while its executor is dropped (ADR-006 D6, smol-rs/async-executor#167): it is a known non-conforming development implementation, not eligible as a final default (ADR-009 D10).

**Time on the handle.** `sleep_until(deadline)` is what a backend supplies. `sleep(duration)` and `timeout(duration, future)` are the handle's, built on it, so that a caller states a length of time without reading the clock. A duration too long to add to the clock means no end: `timeout` sets no limit and `sleep` does not complete in the life of a process.

**Time on the handle.** `sleep_until(deadline)` is what a backend supplies. `sleep(duration)` and `timeout(duration, future)` are the handle's, built on it, so that a caller states a length of time without reading the clock. A duration too long to add to the clock means no end: `timeout` sets no limit and `sleep` does not complete in the life of a process.

### D2. What running a task means: `Body`

`Body<Fut>` is the one definition. Both forms run it.

- It installs the task's `RuntimeHandle` in a thread-local around every poll, moving it in and out so a poll touches no reference count, and restores the previous handle after. `RuntimeHandle::current()` therefore follows a task across workers on any backend. A task on a scoped backend (`Lent::scoped`) holds no handle and installs nothing: every thread that polls its executor's tasks has entered the runtime (`RuntimeHandle::enter`) for its whole life, and restores the previous handle when it leaves. That includes a thread that ticks the executor by hand. A backend that cannot promise this leaves `scoped` false. `turul-rt-native/tests/runtime_context.rs` pins the observable behaviour on every candidate: every poll on every worker, after migration, in nested runtimes, after a panic, while shutdown waits for a running poll, and for a thread that is not a worker.
- A wake, abort or spawn that races the closing of the first-party executor's queues leaves its task to a cleanup thread, because the call may be running under a lock that the task's destructors take. There is at most one such thread in a process; it is started when there is something to destroy and ends when there is nothing left. If none can be started the task waits for the next one. A destructor that blocks there holds up the others waiting.
- Where a future is dropped on a thread that is not one of the backend's own (that cleanup thread; a spawn once shutdown has begun, which destroys the task inside `spawn`, so a caller holding a lock that the future's destructor takes deadlocks, as it would by dropping the future: queued for the cleanup thread instead, spawns could outrun it without bound), the first-party executor's discard function destroys the task with the runtime current, or with none installed if the runtime is already gone (`RuntimeHandle::try_current` then answers with the process default, if one is set). `RuntimeHandle::new` registers it once and holds the backend weakly, because the backend owns the executor; it costs nothing on the spawn path and the task carries nothing for it. Without it a destructor that calls `RuntimeHandle::current()` would see the wrong runtime, or none, which a test pins (`a_task_woken_on_another_thread_during_shutdown_is_dropped_with_its_runtime`).
- It catches a panic with `catch_unwind` and returns it as `JoinError::Panicked`. With `panic = "abort"` the process aborts, as before.
- It drops the future with the handle installed when the future returns, panics, is cancelled or the task is dropped by its backend or executor (`PinnedDrop`). A panic in a destructor during that drop is caught and discarded: the task has already ended. So is one from the destructor of an output that nobody takes, a detached or aborted task's.
- A task whose future is already gone polls as `Cancelled`.

`Run` (the wrapped form) is `Body` plus the shared record and the abort flag. It no longer carries drop logic of its own.

### D3. `JoinHandle` semantics

| Operation | Contract |
| --- | --- |
| Await | `Ok(output)`, or `Err(JoinError)`. Polling again after `Ready` panics: "`JoinHandle` polled after it returned its result" |
| `abort()` | Requests cancellation. While the runtime runs, the future is dropped by the worker that runs it, never by the caller; once shutdown has begun it may be destroyed by the thread shutting down, by one that finds it after, or by the cleanup thread. Either way its destructor runs with the task's handle current, or with none installed if the runtime is gone |
| Await after `abort()` | `Err(Cancelled)`, and only once the future has been dropped: a future's guards have run before its handle reports the cancellation |
| `abort()` on a finished task | No effect; awaiting returns the output |
| `abort()` on a blocking job that has started (D12) | No effect; awaiting returns what the job did |
| `abort()` racing completion | Either result is allowed. If `is_finished()` was already true before the abort, the output is guaranteed |
| `abort()` twice, or from many threads | The same as once |
| Drop | Detaches: the task keeps running; its waker is released |
| `is_finished()` | True once the result can be taken. After an abort it becomes true only after the future has dropped |
| Panic in the future | `Err(Panicked(PanicPayload))` |
| Waker | A handle polled with a new waker wakes the new one |
| Auto traits | `JoinHandle<T>` is `Unpin` whatever `T` is, and `Send + Sync` when `T: Send` |

The wrapped form implements this with the shared record and its loom models (nine, run without a pre-emption bound). The executor form implements it over the executor's own task, as D4 states.

### D4. The executor form of the handle

The handle holds the executor's task (the `FallibleTask` of either executor, wrapped in one enum) in one of five states behind a lock that allocates nothing: `Running`, `Cancelling` (cancellation requested, future not yet dropped), `Busy` (taken out of the lock while a waker runs), `Done` (an abort found the task finished, or its cancellation has completed) and `Taken`.

- `abort()` takes the task out of the lock, boxes `FallibleTask::cancel()` and polls it once with a waker that does nothing. That first poll sets the task cancelled and wakes whoever awaits the handle at once, so the awaiter polls the handle again and registers its own waker. It allocates the box on the abort path only, never on spawn or join.
- `FallibleTask::cancel` is a lazy `async fn`: its body does not run before it is polled. Left unpolled it requests nothing until the handle is next polled; dropped, it would cancel (the captured task's `Drop` does) but lose the output and the wait for the future's drop. The handle polls it once at once, and again later.
- `is_finished()` after an abort polls the stored cancellation with the waker the handle was last polled with since the abort, or one that does nothing if there was none. A poll with another waker would replace the awaiting task's registration, and the awaiting task would never wake (the `checking_whether_a_cancelling_task_finished…` test pins this).
- `poll` takes the state through `&mut self`: it cannot overlap `abort` or `is_finished`, which take `&self`, so it does not lock.
- The lock is `parking_lot::Mutex`. A `std::sync::Mutex` allocated on its first lock on the macOS toolchain used here (a dhat probe: the first lock allocated once, the second none), which would break the one-allocation gate on that host. `parking_lot` is declared once in `[workspace.dependencies]` and gated to targets other than wasm32.
- Dropping the handle detaches the task (`Task::detach`). `async-task`'s own drop cancels, so the detach is explicit.

### D5. `JoinError` and `PanicPayload`

`JoinError` is `#[non_exhaustive]`: `Cancelled` and `Panicked(PanicPayload)`, with `is_cancelled`, `is_panic` and `into_panic`. It is `Send + Sync` and converts into `Box<dyn Error + Send + Sync>`. `Display` is `task panicked: {message}` when the panic carried a `&str` or `String`, and `task panicked` otherwise.

`PanicPayload` holds the payload and, beside it, the message read when the panic was caught (`message(&self) -> Option<&str>`). The payload sits in a `Mutex<Option<Box<dyn Any + Send>>>` that nothing locks and whose `Option` is never `None`: the lock exists only to make the type `Sync`. A caller logs the message or re-raises the payload with `resume_unwind`.

### D6. `CancellationToken`

A token is a clone-shared flag. Cancelling a token cancels every descendant; cancelling a child never reaches its parent. Where another thread is already cancelling the same token, a call may return before that thread has reached every descendant. `child_token` of a cancelled token starts cancelled. `cancelled()` is a future that completes once the token is cancelled, and a cancel between a check and a wait is not lost. `is_cancelled` is one atomic load. Neither `cancel` nor freeing a token takes stack in proportion to the depth of a tree of tokens. The token depends on `event-listener`, which has no runtime dependency, and has no tokio type in its API.

The invariants are written in `cancel.rs`, and checked by five loom models (run with at most four pre-emptions), a property test, a differential test against `tokio-util`'s token on the tokio backend, and wake-up tests. Freeing without recursion, which the models do not run, is checked in `token_api.rs` with deep chains on a small stack and, under Miri, with threads that drop and cancel a tree at once. One limit is recorded in runtime-contract.md and stays: `child_token` clears dropped children only when its list is full.

### D7. `MaybeSend`, `MaybeSync` and `BoxFuture`

`MaybeSend` and `MaybeSync` are `Send` and `Sync` on targets other than wasm32 and are empty on wasm32. Every user-implemented trait and every spawn bound uses them. `BoxFuture<'a, T>` is `Pin<Box<dyn Future<Output = T> + Send + 'a>>` on native and has no `Send` bound on wasm32. trybuild fixtures check each user-implemented trait on native; `turul-rt-fixtures` compiles implementations on both wasm32 targets, holding a non-`Send` type there.

The executor form is `Send`-only and therefore absent on wasm32; wasm32 backends use the wrapped form, which has no `Send` bound.

### D8. The conformance suites are the compatibility test, by capability

`turul_rt_core::conformance::CHECKS` lists every check once, so a new one reaches every backend that runs the list. A backend crate runs it on each flavour it offers, in its own tests, and reports every failure together; on WebAssembly the facade's test runs them and stops at the first failure. What a backend can do decides which suites it must pass; it is compatible when it passes all of those, and one that has not been run on it is not a pass.

| Suite | Mandatory for | Native | Tokio | Browser | WASI |
| --- | --- | --- | --- | --- | --- |
| `CHECKS` but for `check_panic`: spawn and join, ping-pong, abort, drop before result, task context, detach, scopes, token, bounded channel, time | every backend | runs | runs | runs | runs |
| `check_panic` | a target where a panic unwinds | runs | runs | unsupported: a panic aborts | unsupported: a panic aborts |
| `STRESS`: spawns, cancellation, timers | each scheduler of the native backend (ADR-009 D6); of no other backend yet | runs | runs | **not run** | **not run** |
| `destruction.rs`: a runtime dropped by its own task | a backend with worker threads | runs | runs | no worker threads | no worker threads |
| `sockets.rs` | a backend with sockets | runs | runs | unsupported: refused | unsupported: refused |
| Executor-form task tests, one allocation a spawn | a backend that lends an executor | runs | wrapped form | wrapped form | wrapped form |
| Paused clock (`virtual_time.rs`) | none: optional | unsupported: refused | runs, with `test-util` | unsupported | unsupported |

`destruction.rs` and `sockets.rs` are in `crates/turul-rt-core/tests/common`. On the two WebAssembly targets `scripts/check-wasm.sh` runs the checks through the facade (`crates/turul-rt/tests/wasm.rs`, since 2026-12-25), and the backend's own tests of timers released by an abort and of tasks when the runtime goes (`crates/turul-rt-wasm/tests/runtime.rs`). What is still to be shown there is ADR-014's.

`turul-rt-native` (ADR-006) owns an executor on worker threads; the checks and the executor-form tests run on it, in `crates/turul-rt-native/tests`. The contract's second form is therefore proven by a shipped backend, and the wrapped form by the tokio backend and the hand-driven backend in `crates/turul-rt-core/tests/common`.

### D9. Execution classes: semantics decided, the rest staged

The semantics are decided here: `Control`, `User`, `Blocking`, `Cpu`, with durable work accepted into `turul-task` before it runs as `User` or `Cpu`. The four classes are the whole priority vocabulary: a task's priority is its class, and there are no numeric levels.

Decided too: no worker is reserved for `Control` work by rule. Whether any is, and how many, is a setting. What is required is that `Control` work stays responsive under load, shown by measurement (ADR-001, scheduler requirements 4 and 6).

Staged: the interface, inheritance, reservation, blocking execution and capabilities. What follows is the direction proposed; accepting this ADR does not fix it. *Built so far* says which parts exist. A task spawned without a class is `User`.

- *Interface.* `TaskClass`, `RuntimeHandle::task() -> TaskBuilder` with `.class(..)` and `.name(..)`, `RuntimeHandle::spawn_blocking`, and `capabilities() -> &HostCapabilities` (types owned by ADR-004).
- *Inheritance.* A class is set where work starts. A scope or a builder sets it, and `spawn` stays as it is. By default only `User` is inherited: a task spawned from a `Control`, `Cpu` or `Blocking` task without a class is `User`, so that handlers spawned by connection handling, and I/O spawned by heavy work, do not take a class that does not fit them. Which classes are inherited, and the class of a task spawned outside any task (`User`), are settings.
- *Policy* is configuration of the runtime, not of the code that spawns: each class's share of the workers (with a minimum that keeps `User` from starving), its turn, whether workers are reserved for `Control` and how many, the sizes of the `Blocking` and `Cpu` pools and whether idle workers are lent. Each has a default and is set as the other native settings are: in the builder, by the macro or by variable. Code that configures nothing behaves as today.
- *Reservation.* None is reserved by default until measurement shows one is needed, and ADR-009 D10's criteria are judged with whatever setting meets them.
- *Built so far (2026-12-26).* `TaskClass` with the four classes, `RuntimeHandle::task().class(..).spawn(..)`, the same from `TaskScope` and `ScopeHandle`, whose tasks are owned and cancelled as their other tasks are, and `RuntimeHandle::schedules(class)`. A class reaches a backend as a choice of executor: `Backend::compute_executor()` lends a second executor for `Cpu`, and `Backend::schedules` says which classes are treated apart. No class is inherited. Only native treats any apart: `Cpu` with compute workers set and `Control` with control workers set (2026-12-27); `Blocking` on a future runs as `User` does everywhere; `spawn_blocking` is D12's (2026-12-28). `.name(..)`, `capabilities()`, class shares and inheritance settings are not built.
- *Capacity (2026-12-27).* With compute workers, idle serving workers may be lent to waiting `Cpu` tasks (`compute_lending`, off): only while every compute worker is running one, never more at once than the setting, which is below the number of serving workers, so at least one is always free of computing. A lent task holds its worker until it gives it back. `control_workers` (off) gives `Control` tasks workers of their own, which run nothing else: a `Control` task then runs although every serving and compute worker is held. It protects the task spawned as `Control`, not the input that leads to it, which the serving workers still read.
- *Classification (2026-12-27).* No consumer names a class for each operation. An unnamed spawn is `User`. A framework classifies at dispatch from what it knows about the operation; an application may set a default for its own work, and a registration (one tool, skill or method) may set its own, the most specific winning. Control operations of a protocol, such as cancellation and status, stay `Control` whatever a registration says. The runtime sees only the class and knows no protocol.
- *Scope of a class (2026-12-27).* A class is scheduling only. Where an operation runs and what it needs are not classes (ADR-001, execution environments). A backend reports what it treats apart through `RuntimeHandle::schedules`; a setting it cannot honour is an error when named in code and passed over when named by a variable.
- *Cancellation and ownership.* Cancellation is cooperative for every class: a scope that cancels stops its task at its next poll. It does not end a computation that does not give its worker back, and a queued task is dropped when a worker reaches it. A class changes where a task runs, never who owns it: request, agent and background work keep their scopes, and durable execution is owned outside the runtime. `Blocking` on a future gives no isolation; `spawn_blocking` (D12) does.
- Not settled: what looking a class up costs a spawn on a backend without an executor, and what a spawn onto another runtime takes with it.
- Operating system thread priority is a separate setting of a pool of threads, unset by default. It does not stand for a class. How far it can be raised or set at all depends on the platform, and a setting the platform cannot honour is an error.
- *Capabilities and blocking execution.* A backend says through `capabilities()`, which gains a field for it, what it schedules by. One that does not schedule by class (Tokio, WebAssembly) accepts `Control`, `User` and `Cpu`, keeps the class for inheritance and runs the task; `Blocking` follows ADR-001, so `spawn_blocking` is `Unsupported` where there are no threads. A reservation is a setting of the native backend, so another backend passes it over (ADR-013 D7).
- Built first on the native backend, as experimental settings, with a test on every backend.
- What has been measured, in a design investigation only: at 0.7 of capacity, keeping heavy work on its own workers and lending it idle ones held short and control p99 at 0.2 ms (0.9 and 1.1 ms on the shared executor), with the heavy class's median at 1.5 ms against 312.2 under a fixed split. Three runs a cell; the dispatcher knew each request's class in advance and the policy was not tuned ([`performance-investigation.md`](../plans/performance-investigation.md)). A design that works without that knowledge is not built.
- `spawn_local` follows the same rule. `Executor` is `Send`-only, so a local spawn uses `async_executor::LocalExecutor` (a second lent type) or the wrapped form; the first consumer decides. `shutdown(grace)` follows the same rule; what shutdown does today is in D1.
- `TaskScope` is cancel-only today (no join, no drain) and the lifetimes table in ADR-001 belongs to the frameworks that own those lifetimes; no further decision is taken for them here.

### D10. The cooperative budget: deferred

Decided by the maintainer, 2026-12-25:

> The initial runtime contract provides cooperative scheduling without an operation-count budget. Applications yield or isolate CPU-intensive work. A future budget requires a reproducible starvation case involving runtime primitives, a defined policy for the root future, and measured overhead on the supported backends.

What that leaves: a task that loops on operations that are always ready never yields and starves its worker, on every backend. Tokio's primitives are under tokio's budget; `turul-rt-core`'s are not (runtime-contract.md, Known limits).

What a future budget starts from:

- **The design considered.** 128 operations a poll, reset by `Body` before each; the bounded channel, `JoinHandle` and `CancelledFuture` spend one per completion, and an exhausted budget wakes the task and returns `Pending`, so it holds on every backend for these primitives.
- **The root future.** The root future of `block_on` and `enter` never runs through a `Body`, so under that design it would either be unbounded or, once spent, return `Pending` forever; tokio treats that case as unconstrained and so must this.
- **A turn is a different bound.** The budget bounds one poll of one task. The length of a worker's turn between looks at I/O (ADR-009 D7) ends only between tasks and so does nothing against a task that never yields. The computing in the mixed-load measurements there completes no `turul-rt` operation, so a budget counted in operations would not act on it: those figures are no evidence for or against this budget.

### D11. Places for reserved work

Approved by the maintainer, 2026-12-27. It lets a server or framework turn work away before acting on it, without changing what `spawn` promises.

- `RuntimeHandle::try_reserve()` takes one of the runtime's places and returns a `Reservation`, or fails at once with `ReservationsFull`. It never waits, so no holder of a place waits for another.
- `RuntimeHandle::limit_reservations(max)` sets how many may be held at once. It is set once for a runtime, and a later call changes nothing and says so, so that one part of a program cannot raise another's limit. Every clone of the handle, and the handle a task gets from `current()`, counts against the same places. Unset, there is no limit.
- `TaskScope::max_reserved_tasks(max)` gives a scope a limit of its own, which `TaskScope::try_reserve` and `ScopeHandle::try_reserve` take from. A limit counts what was reserved on it alone: a scope's places are not the runtime's, nor its child scopes'. Work that needs two takes both.
- `Reservation::hold(future)` is the future to spawn, with any spawn method and on any backend. It keeps the place until `future` is destroyed, however that happens: it completed, panicked, was aborted or cancelled by its scope, was dropped unstarted or by shutdown. When a task's handle reports its end, its place is free. A `Reservation` dropped unused frees its place.
- `spawn` is neither counted nor refused (D3), and no wake is. The tasks that serve and clean up accepted work cannot be turned away. So a limit bounds the work that reserves, and by itself bounds no memory.
- The places are in the handle and not in `Backend`, so every backend has them and none can ignore them.

### D12. Blocking execution

The maintainer's instruction of 2026-12-28, for the `spawn_blocking` that ADR-001 specifies, with the amendments of a design review the maintainer passed on the same day.

- `RuntimeHandle::spawn_blocking(job) -> Result<JoinHandle<R>, SpawnBlockingError>` runs a synchronous `FnOnce` on a thread that may block, never on a worker. `TaskScope` and `ScopeHandle` have it too, and the job is then the scope's.
- **Admission.** At most `max_blocking_threads` jobs run at once, and at most `max_blocking_threads + max_waiting_blocking_jobs` are accepted and unfinished at once; one more is refused at once with `Full`. Nothing waits for a place. A job is accepted only when a thread that has started will take it, or one started for it has: while every allowed thread is still being started, a further submission waits to learn whether one did, so that no accepted job is left without a thread. The place of a job is free before its handle has the result, and the place of a waiting job that is cancelled is free at once. The limits are the runtime's own and apart from the places an application reserves (D11).
- **Defaults**, provisional and not measured: 64 threads, 256 waiting jobs, an idle thread kept 10 s, shutdown waiting 30 s. They keep a burst of blocking calls from becoming hundreds of threads and a long queue of work nobody is still waiting for; a workload that blocks on many slow calls at once raises them. Each is set in the builder, by the attribute or by `TURUL_MAX_BLOCKING_THREADS`, `TURUL_MAX_WAITING_BLOCKING_JOBS`, `TURUL_BLOCKING_IDLE_TIMEOUT_MS` and `TURUL_BLOCKING_SHUTDOWN_GRACE_MS`, on every backend with threads. Threads start when needed, so a runtime given no blocking work starts none.
- **Errors.** `Unsupported` where the backend has no thread for it (WebAssembly, and a backend that provides none); `Full`; `NoThread` where the system would start none and the runtime has none. A refused job is dropped and never runs.
- **Cancellation before a job starts** (`abort`, or its scope cancelling): the job is never run, its handle reports `Cancelled` and its place is free, though every blocking thread be held. Its destructor never runs inside the wake-up that cancelled it: a thread of the pool runs it, and where those do not keep up, or none can be had, the next caller of `spawn_blocking` runs those left once they are as many as the admission limit. At most about twice that limit of cancelled closures are therefore kept. A caller must not hold a lock that such a destructor takes.
- **Once it has started, nothing stops it.** `abort` and a scope's cancel change nothing: the handle reports what the job returned, or that it panicked. Work that is to stop early holds a token or a scope handle and looks at `is_cancelled` itself. Dropping the handle detaches.
- **Panic.** Reported as `Panicked` with the payload; the thread serves the next job.
- **Context.** `RuntimeHandle::current()` inside a job is the runtime it was spawned on. A job may spawn another, which is accepted or refused like any other; a job that waits for one that has to wait for a thread can wait for ever.
- **Shutdown**, by dropping the runtime or calling `shutdown_timeout(grace)`: new jobs are accepted and report `Cancelled`, waiting jobs are discarded the same way, tasks are cancelled, and running jobs are waited for up to the grace. Waiting then ends; the job does not, and goes on detached. A runtime shut down where it cannot wait waits for no job: from one of its own workers or blocking jobs, and on Tokio inside any Tokio context. On native the grace bounds the wait for blocking jobs only, and tasks are destroyed before the call returns; a task that never returns from a poll holds its worker as before (D5). Tokio has one wait for its workers and blocking threads together: `shutdown_timeout(grace)` bounds all of it, Tokio's own blocking work and the destructors of pending tasks included, so a grace shorter than those take returns before they finish. A drop with no job of the pool running waits as Tokio's drop does, for Tokio's own blocking work without limit.
- **Backends.** `Backend::blocking_pool` gives the runtime's `BlockingPool`, one definition of admission, queue and cancellation in `turul-rt-core`, which asks its backend only for a thread. Native starts them itself (ADR-006 D9). The Tokio backend runs them on Tokio's blocking pool, made larger by `max_blocking_threads` so that jobs never take one of Tokio's own 512; waiting jobs stay in Turul's queue, so the limits are exact there too. Tokio panics where the system starts no thread and it has none, after queuing the work: the pool is told the start failed, and the work, should Tokio run it later, does nothing. Tokio's name lookups and file operations, and the application's own `tokio::task::spawn_blocking`, are not counted and not bounded by these limits. The reverse is not guarded: more than 512 of those at once take the pool's share of Tokio's threads, and a job accepted then waits behind them.
- `TaskClass::Blocking` is not this. It says how a future would be scheduled, and no backend treats it apart: synchronous work goes through `spawn_blocking`.

## Consequences

Good:

- The executor form reaches one allocation per spawn (1.03 blocks per spawn measured on `turul-rt-native`; the fraction is the executor's unbounded queue, which allocates a new 31-slot block every 31 pushes and every wake pushes, so it is a steady cost of about 1/31 per schedule, and the registry growing) without `unsafe` in `turul-rt`; the wrapped form is unchanged for tokio and every other backend.
- Context, panic capture and drop order are defined once, in `Body`, for both forms.
- The reference backend keeps `async-executor` as ADR-001 names it.

Drawbacks and risks:

- `async_executor::Executor` is part of `turul-rt-core`'s public API on native targets. A backend that wants a different executor uses the wrapped form and the cost that comes with it. A change of executor crate is a breaking change.
- Loom cannot model `async-task`. The executor form is covered by its upstream tests, the conformance checks, the executor-form task tests (concurrent aborts, abort racing completion, shutdown), and Miri (`scripts/check-miri.sh`) over the parts of `turul-rt-core` that use no sockets or timers, which includes the executor-form tests on a hand-ticked executor; Miri is single-threaded there, so the concurrent aborts are checked only by the native backend's tests. Seven mutants of the executor handle were each killed by a test when the handle was written; the mutants were hand edits and are not kept in the repository, so that claim cannot be repeated from the tree.
- No loom model covers the executor handle's five states, because loom cannot model `async-task`; the single-threaded Miri run and the native tests of concurrent aborts stand in for it.
- The executor handle takes a lock for `abort` and `is_finished`. The lock is `parking_lot::Mutex`, a dependency of `turul-rt-core` on native targets, and it is the cheapest lock that allocates nothing here.
- `abort` allocates a box. `is_finished` after an abort polls the cancellation, which can wake the awaiting task.
- The tokio backend stays at three allocations per spawn. Nick accepted that (option A).
- There is no budget (D10, deferred), and of execution classes (D9) only the part its last bullets list is built.

## Confirmation

| Decision | Confirmed by |
| --- | --- |
| D1, D2 | `crates/turul-rt-native/tests/tasks.rs`, `conformance.rs`, the existing wrapped-form suites (`task_record`, `handle_api`, `scope`), conformance on both tokio flavours |
| D1 one allocation | `crates/turul-rt-core/tests/executor_allocations.rs` (dhat): executor form in [1.0, 1.1) blocks per spawn, wrapped form in [2.0, 2.1) |
| D2 drop with the handle installed | `a_future_dropped_by_an_abort_sees_its_runtime_handle`, `shutdown_cancels_pending_tasks_…`, `an_aborted_task_is_dropped_with_its_handle_current`, `a_task_dropped_by_its_backend_is_dropped_with_its_handle_current` and `a_destructor_that_panics_on_abort_does_not_escape_the_backend` (wrapped form) |
| D3 | `a_future_is_dropped_before_its_aborted_handle_resolves`, `an_abort_racing_completion_…`, `aborts_and_finished_checks_from_many_threads_agree`, `an_abort_after_the_task_finished_keeps_its_output`, `polling_a_handle_again_after_it_returned_panics`, nine loom models for the wrapped form |
| D4 | the mutants `abort_never_polls_cancel`, `is_finished_polls_with_noop`, `cancelling_waker_not_remembered`, `is_finished_never_polls_cancel`, `abort_keeps_no_output`, `drop_cancels_instead_of_detaching`, `body_drop_without_handle` each failed a test when the handle was written; they are not kept (Consequences) |
| D5 | `task_record.rs` (`a_join_error_prints_both_variants`, the three panic-message tests) |
| D6 | five loom models, `token_properties.rs`, `token_wakeups.rs`, the differential test, `token_api.rs` |
| D7 | `markers.rs`, the trybuild fixtures, `turul-rt-fixtures` on both wasm32 targets |
| D11 | `crates/turul-rt-core/tests/reservations.rs`, its loom model, and `check_reserved_places` in `conformance::CHECKS` |
| D12 | `crates/turul-rt-core/tests/blocking.rs`, its loom model, `check_blocking` in `conformance::CHECKS`, and the facade's tests of the settings, shutdown, self-shutdown and name lookups with every job thread held |
| D8 | `conformance::CHECKS` and `STRESS`, run by `conformance.rs` and `stress.rs` in `crates/turul-rt-tokio/tests` and `crates/turul-rt-native/tests`, and `CHECKS` but for `check_panic` on both WebAssembly targets by `crates/turul-rt/tests/wasm.rs`; `check_abort_drops_the_future_first` covers drop-before-result and the handle in the drop for every backend. The executor form runs on the shipped backend in `crates/turul-rt-native/tests` (`tasks.rs`, `allocations.rs`) and on a hand-ticked executor, under Miri too, in `crates/turul-rt-core/tests/executor_form.rs`; `executor_allocations.rs` beside it compares one allocation with two on a backend that is never driven |
| Dependencies | `cargo deny` bans tokio outside its wrapper list; `scripts/check-tokio.sh`; `async-executor` and `parking_lot` sit under a target condition |
| Exit | `scripts/ci-gates.sh` passes all gates |

Not verified, beside the stress checks on WebAssembly (D8) and the executor handle's states (Consequences): that overdue timers fire in deadline order on native (ADR-001, time rule 3). Only the tokio backend has a test, on its paused clock.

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
| Places for reserved work and for blocking jobs | `Places`, `Reservation` | `crates/turul-rt-core/src/reserve.rs` |
| Blocking execution | `RuntimeHandle::spawn_blocking`, `Backend::blocking_pool`, `BlockingPool`, `BlockingLimits`, `SpawnBlockingError` | `crates/turul-rt-core/src/blocking.rs` |

## Revision log

| Date | Change |
| --- | --- |
| 2026-12-26 | Approved by the maintainer. D1, D2 and `abort()`: a task whose wake, abort or spawn races the closing of the first-party executor's queues is destroyed by a cleanup thread, not by the racing thread, which could deadlock under a lock of its own. |
| 2026-12-25 | Accepted by the maintainer. D9: no `Control` worker is reserved by rule, a reservation is a setting, and `Control` responsiveness is required and measured (ADR-001 amended to match). D10: the budget is deferred. The mutants of D4 are stated as history. |
| 2026-12-25 | After an acceptance review. D1: ownership and shutdown by backend, with no promise that every destructor has run when the call returns. D8: conformance by capability, the WebAssembly targets included. D9: only the semantics are decided, and no reserved `Control` worker is committed to. D10: one proposed decision, to defer the budget, in place of two recommendations. Test paths corrected. |
| 2026-12-24 | Both executor hooks stay while their schedulers are retained. |
| 2026-12-23 | D10: the two recommendations put as one open question. D9: the lending measurement recorded. |
| 2026-12-23 | The two executor hooks and their order; feature and dependency ownership moved to `turul-rt-core`; where cancelled futures are destroyed; the reference named non-conforming at shutdown; budget deferred. |
| 2026-12-23 | D10: told apart from the length of a worker's turn; still open. |
| 2026-12-20 | Proposed. Reviewed by a separate Opus pass: scope of G stated against the scheduler milestone, D4 and D1 text corrected, D10 made an open question, `is_finished` fix for aborting a finished task, dependencies moved behind the `executor` feature |
| 2026-12-20 | `ScopeHandle` (a non-owning spawn and cancellation handle, from `TaskScope::handle`), `RuntimeHandle::timeout` and `Elapsed` added for the HTTP contract (ADR-003 D4). |
| 2026-12-20 | The executor-form tests moved to `turul-rt-native/tests`, so the contract's second form is proven by a shipped backend; two test-only executor backends remain in `turul-rt/tests` (`executor_form.rs`, which runs under Miri, and `executor_allocations.rs`, which is never driven). A shutdown that dropped the executor under the slot lock deadlocked a current-thread runtime whose task destructor spawned; the lock is now released first, and `turul-rt-native/tests/tasks.rs` covers it. |
| 2026-12-21 | Rule 4: a runtime dropped by its own task, which panicked on the tokio backend and failed to join its own thread on the native one. |
| 2026-12-20 | Unsafe policy of ADR-001 applied: driver 3 now reads safe Rust only in every first-party crate, and option C needs an exception under that policy. |
| 2026-12-21 | The executor form has two hooks for two executors, `Backend::executor` (first-party, returning `Lent` with the `scoped` promise) and `Backend::reference_executor` (`async-executor`), behind two features (D1). A scoped backend's tasks carry no handle and its threads enter the runtime once; the first-party executor destroys discarded tasks with the runtime current through a discard function that `RuntimeHandle::new` registers (D2). The handle state wraps either executor's task (D4). Both executors stay until a comparison selects one (ADR-009). |
| 2026-12-21 | Discard cases corrected: an abort reaches the discard function only during or after shutdown, and a task destroyed after its runtime is gone has no runtime current; the executor is driven by `run` or `try_tick`. |
| 2026-12-22 | The first-party executor destroys tasks outside its schedule functions and without recursion (ADR-009 D11). |
| 2026-12-22 | ADR-013 (Proposed) renames the crate this contract lives in to `turul-rt-core`, behind a `turul-rt` facade. The contract itself, `Backend` included, is unchanged. |
| 2026-12-22 | `Backend` requires `Any`, and `RuntimeHandle::backend::<B>()` gives the backend behind a handle by type (ADR-013 D5). |
| 2026-12-24 | D9: a task's priority is its class; classes are inherited, scheduling policy and thread priority are separate runtime settings, and the reserved `Control` worker is a setting rather than a rule. Proposed, not built. |
| 2026-12-26 | D6: neither `cancel` nor freeing a token takes stack in proportion to depth. Both recursed, and a chain of 100,000 tokens aborted the process; that recorded limit is removed. The maintainer's decision. |
| 2026-12-26 | D9: the first part of the execution classes is built, and how a class reaches a backend is settled for executors; approved by the maintainer. |
| 2026-12-27 | D9: lending, `control_workers`, the classification responsibilities and the limits of cancellation are stated; required by the maintainer. |
| 2026-12-27 | D9: a class is scheduling only, and how a backend reports what it honours is stated; required by the maintainer. |
| 2026-12-27 | D9: the statement that none of the staged class interface is built is removed; it is part built, as *Built so far* says. |
| 2026-12-27 | D11: places for reserved work, per runtime and per scope, `spawn` unchanged. The maintainer's approval. |
| 2026-12-28 | D12: blocking execution, specified by ADR-001 and staged by D9, is decided and not yet built; D3 and D9 follow. The maintainer's instruction. |
| 2026-12-28 | D12 amended after a design review and built: a pool in the core shared by both backends, so that a cancelled waiting job frees its place at once and the limits are exact on Tokio; defaults 64 and 256; configurable idle retirement and shutdown grace. |
| 2026-12-28 | D12: two faults found in review and fixed, each with a test that failed first. A job accepted while the only thread was still starting was left unrun if that start failed; cancelled closures were kept without bound where no thread destroyed them. |
| 2026-12-30 | D9, measured, no behaviour change: with computing calls classed at dispatch and two compute workers on four processors, no gain within capacity; in a burst past it (diagnostic evidence), control p99 234 µs against 3.1 s for `mixed-compute` without, computing what a Tokio pool of the same size does, about half as much as without, equal latency not established ([classification](../../benchmarks/runtime-contract/traces/classification/README.md)). |
| 2026-12-31 | D12: two faults found in review and fixed, each with a test that failed first. On Tokio `shutdown_timeout(grace)` waited without limit for Tokio's own blocking work when no job of the pool was running. `timeout` with a duration too long to add to the clock, the usual way to say no limit, panicked on every backend. How the grace differs on Tokio, and that Tokio's own blocking calls can take the pool's share of its threads, are now said. |
| 2026-12-31 | D2: the destructor of an output nobody takes is contained; on native its panic ended the process. D6: says when a second `cancel` may return early. Found in review, the first with a test that failed first; `try_current` in a thread-local destructor, which also ended the process, answers that there is no runtime. |
| 2026-12-31 | `RuntimeHandle::sleep(duration)` added (maintainer approved), and the handle's time operations stated together. |
| 2026-12-31 | `RuntimeHandle::sleep(duration)` added (maintainer approved), and the handle's time operations stated together. |
