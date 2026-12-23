# ADR-006: Native reference backend on async-executor and async-io

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-20 |
| Deciders | Nick |
| Governs | `turul-rt-native` |
| Builds on | ADR-001 (backend model, tokio rules), ADR-002 (`Backend`, executor form); the HTTP contract of the `turul-http` repository uses its sockets |

## Context and problem

ADR-001 requires a backend with no tokio in its dependency tree, so that neither framework depends on a tokio runtime, and so that the contract in ADR-002 is proven by an implementation that is not tokio's. ADR-002 added the executor form of a spawn, in which the backend lends an `async_executor::Executor` and the task record is the executor's own. This ADR fixes what the native backend is made of and what it promises.

## Decision drivers

1. No tokio in the dependency tree, direct or transitive, and no tokio type in any public API.
2. The same conformance suite passes on every backend, written once.
3. One allocation per spawn.
4. Minimum code. Safe Rust only (ADR-001); none is needed.

## Decision outcome

**D1. Composition.** `turul-rt-native` is `async-executor` (tasks), `async-io` (timers and sockets) and `async-channel` (worker shutdown), over the `reference-executor` feature of `turul-rt-core` (the `candidates` feature adds `executor`, D8). Its public surface is `Runtime` (`multi_thread(n)`, `current_thread()`, `handle()`, `block_on`, `shutdown`, and `TestRuntime`) and `net::{TcpListener, TcpStream}`. `#![forbid(unsafe_code)]` holds here too; ADR-001 allowed unsafe in this crate and none is used.

**D2. Executor form.** `Backend::reference_executor` returns the runtime's executor, so `RuntimeHandle::spawn` is one allocation (D6). `Backend::spawn`, the wrapped form, drops what it receives: it is reached only after shutdown has emptied the slot, and a stopped runtime drops its tasks, which handles report as cancelled.

**D3. Flavours.** `multi_thread(n)` starts `n` threads (at least one), each running `executor.run` under `async_io::block_on` until the stop channel closes. `current_thread()` starts none; tasks run only while a thread is inside `Runtime::block_on`, which runs the executor and the root future together. `block_on` installs the runtime's handle for the root future, as the tokio backend does.

**D4. Time.** `sleep_until` is `async_io::Timer::at`. `now` and `wall_now` read the operating system clocks, which only a backend may do. There is no paused clock: `TestRuntime::new` with `start_paused` returns `Unsupported`.

**D5. Sockets.** `net` wraps `async_io::Async<std::net::TcpListener>` and `Async<std::net::TcpStream>` and implements `futures_io::{AsyncRead, AsyncWrite}`; `turul-http`, in its own repository, implements its `Listener` and `Connector` for them. `set_nodelay` failure on accept is ignored, as on tokio. A host name is resolved on a short-lived thread, because name resolution blocks; an IP literal is not resolved.

Under the experimental `mio` drivers (ADR-009 D7) a socket made in that runtime waits on its own edge-triggered reactor instead of `async_io::Async`; the socket types and their behaviour are the same.

On an accepted connection, a read that does not fill its buffer has emptied the socket, so the next read waits for the reactor's report before it asks the operating system again. A connection the process opened keeps reading first and waiting after: with the rule applied to it too, a consumer of a stream of sixteen frames finished a median 43 µs later, because the next frame had often arrived already (`benchmarks/http-candidates/load-generator.tsv`), although request and reply traffic was served faster. `async-io` otherwise reads first and waits after, and reports the event it has just delivered a second time, so a drained socket was read twice in vain on every run of a connection's task: four failed reads for each HTTP request. The report is taken from the read's own waker being woken, not from asking `async-io` again: it records its reactor tick when a waker registers and takes an event of that tick for an old one, so a task run late, after the reactor's next wait has begun, finds every event old. A read that asked was not made when its task ran late (`tests/late_reader.rs`), and so not at all while the workers stayed busy. A first answer of ready can be for a report already acted on, so a new wait asks again, which arms the poller; `async-io` arms it anew each time, so data that has arrived already is reported (`tests/late_reader.rs`). Asking only once cost a read that found nothing for most requests, 23.2 µs of processor a request against 19.8 for echo at saturation (`benchmarks/runtime-contract/socket-wait.tsv`). The cost of the rule is at least one pass through the reactor for data that arrived between a short read and the next, which a read would have taken at once.

**D6. Shutdown.** `Runtime::shutdown` (and `Drop`) empties the executor slot first, so `executor()` returns `None` from then on, then closes the stop channel and joins the workers. Dropping the last reference to the executor cancels the tasks it holds. A task spawned after shutdown is cancelled, and the runtime's sockets fail as ADR-013 D5 states. That is the order for the reference. With a first-party candidate (D8), shutdown closes the stop channel, joins the workers and then calls `Executor::shutdown`, which closes the queues and the registry and drops every task it holds (ADR-009 D5).

Called on one of the runtime's own workers, shutdown joins none of them: it detaches the threads, and a worker takes what it needs of the runtime on the thread that starts it, so one that first runs afterwards finds it. A first-party scheduler runs no task from then on. A worker on the reference may run up to 200 more queued tasks before it looks at the stop channel, and the pending tasks are cancelled when the last worker drops the executor.

One gap is the reference's and is not closed here. A task that another thread wakes while `async-executor` 1.14.1 is dropping the executor can stay queued for ever, so its future is never dropped and its handle never resolves: the drop wakes the listed tasks, which does nothing to one already scheduled, empties the queue once and does not close it. Reproduced on 2026-12-21 on macOS with 18 cores: 10 of 16 parallel debug runs of the ignored test `the_reference_scheduler_cancels_tasks_woken_while_the_runtime_is_dropped` left a task unresolved, and 48 of 48 such runs of the first-party candidates did not. It applies to any shutdown, not only one from a task. Closing it needs a change in `async-executor`, or a default other than the reference; both are the maintainer's decision.

**D7. One suite per contract.** The conformance checks in `turul_rt::conformance::CHECKS` run on `turul-rt-native` and on the tokio backend from one definition. The transport and stream suites run on both backends in the `turul-http` repository, which builds against this workspace. The executor-form task tests, which were written against a test-only backend in `turul-rt`, now run against this one, and the test-only backend is deleted. Every example that uses a backend runs on it (the facade's default), except the paused-clock example.

**D8. Candidates.** The feature `candidates` adds the first-party executor of `turul-rt-executor` in nine forms beside the reference, chosen when a runtime starts: `borrowed` (a handle in each task) and `worker-local` (each worker makes the runtime current once, ADR-002 D2), each with and without a slot for one task per worker that any worker may take (`borrowed-slots`, `worker-local-slots`); and five scheduling policies on the worker-local form, `worker-local-handoff`, `worker-local-watched`, `worker-local-selective`, `owned` and `owned-lending` (ADR-009 D3). A second axis, `TURUL_RT_NATIVE_DRIVER`, sets how an idle worker waits for every scheduler: `reactor` (`async_io::block_on`, the default) or `park` (the thread parks and another drives the reactor). `Candidate::ALL` lists them, `Runtime::multi_thread_with` and `Runtime::current_thread_with` start one, and `TURUL_RT_NATIVE_CANDIDATE` names the one that `multi_thread` and `current_thread` start. The reference is the default: no default changes before the comparison of ADR-009. The feature is off by default, so a build without it contains the reference alone, and nothing in the public surface of D1 changes. When the comparison selects a default, the slice that selects it deletes every candidate that ADR-009 D10 does not retain, and the selector if none is retained. Under `candidates`, `TURUL_RT_NATIVE_DRIVER` chooses how a worker waits among six drivers: `reactor` (the default), `park`, `reactor-home`, `mio`, `mio-per-worker` and `mio-few` (ADR-009 D7).

### Not built

- Execution classes, `spawn_blocking`, `spawn_local`, the cooperative budget (ADR-002 D9, D10) and `shutdown(grace)`.
- TLS, and the connection cap.
- The scheduler of ADR-009 as this backend's default: the reference stays the default until the comparison selects another, and the candidates are measured against it.

## Consequences

- A task that never yields blocks one worker thread; nothing pre-empts it (ADR-002 D10). On `current_thread` it blocks `block_on`.
- Every spawn takes the slot mutex in `Backend::executor`. This is a shared point on the hot path of a multi-thread runtime, and measured 2026-12-20: multi-thread spawn and join takes 596 ns per task against 364 ns on the tokio backend and 182 ns on plain tokio (`benchmarks/runtime-contract/native-vs-tokio-backend.tsv`). Measured 2026-12-20, six runs of 200 batches of 1,000 spawn-and-join tasks on six workers (medians of medians): the native backend 593 ns per task, the same with the slot mutex bypassed 567 ns, and `async-executor` used directly, with no `turul-rt` layer, 521 ns (the earlier `direct_spawn_join` workload; the bypass was a temporary edit, not kept). The mutex is about 26 ns (4%) and the rest of the layer about 46 ns (8%), both near run-to-run noise; about 88% of the cost is the executor's own, against 182 ns on plain tokio. The scheduler study (`docs/plans/performance-investigation.md`) used a different harness and read 788 ns for the native backend and 598 for `async-executor` directly with one outside spawner (a layer of 190 ns, 24% of the native cost), and a layer of 307 ns with four producers against 47 on the tokio backend; the two harnesses are not reconciled. With one spawner the slot mutex is not the cause of the gap; with several producers its share is unmeasured, so removing it is not ruled out.
- `Runtime::shutdown` and `Drop` join the workers, so a task that never yields blocks them, except where the caller is itself one of those workers (D6).
- ADR-001 names the `blocking` crate for blocking work; name resolution here uses its own thread per lookup instead, a second blocking mechanism with no bound on threads. Replacing it waits for `spawn_blocking` (ADR-002 D9).
- `async-io` runs one reactor for the process, driven by whichever thread is blocked in `async_io::block_on` and by its helper thread. Two runtimes in one process share it.
- Name resolution costs a thread per lookup of a name. A resolver cache or pool is not built; nothing breaks without it. Whether to bound concurrent lookups before `spawn_blocking` lands is open and the maintainer's: it is a new control (ADR-001, Open questions).
- The backend adds `async-executor`, `async-io`, `async-channel`, `parking_lot` (through `turul-rt`'s `reference-executor` feature) and their dependencies, 34 crates besides itself, none of them tokio (`cargo tree -p turul-rt-native -e normal`).

## Confirmation

| Claim | Evidence |
| --- | --- |
| No tokio in the tree | `cargo tree -p turul-rt-native -e normal` lists no `tokio`; `scripts/check-tokio.sh` fails the gate otherwise |
| Contract conformance on both flavours | `crates/turul-rt-native/tests/conformance.rs` runs `CHECKS` on `multi_thread(6)` and `current_thread()` |
| Executor-form task semantics, shutdown on both flavours, a destructor that spawns during shutdown | `crates/turul-rt-native/tests/tasks.rs`, 24 tests |
| Which runtime is current while a task polls and while its future drops, on every candidate: every worker, migration, nested runtimes, a panic, a panic in a destructor, shutdown that waits for a running poll, a wake from a thread with another runtime current | `crates/turul-rt-native/tests/runtime_context.rs`, 9 tests |
| Every suite passes on every candidate | `scripts/check-candidates.sh` runs the native suites, stress included, once per candidate; the HTTP, SSE and soak-harness suites run for each candidate in the `turul-http` repository; `cargo test -p turul-rt-native` runs the native suites on the candidate `TURUL_RT_NATIVE_CANDIDATE` names |
| Two runtimes of different backends in one process | `two_runtimes.rs` in the `turul-http` repository; `runtime_context.rs` here covers two native runtimes |
| One allocation per spawn, measured on a current-thread runtime that is not driven, so the spawn alone; spawns under running workers are not measured | `crates/turul-rt-native/tests/allocations.rs`: 1.0334 blocks per spawn over 10,000 spawns, asserted in [1.0, 1.1) |
| Examples | `scripts/run-examples.sh` runs every example on each backend |
| Safe Rust only | `unsafe_code = "forbid"` through the workspace lints, `#![forbid(unsafe_code)]` in the crate, and `scripts/check-lints.sh` |

The sockets of `net` are held to one suite with the tokio backend's, `crates/turul-rt-core/tests/common/sockets.rs`, on both flavours: bytes both ways, a transfer larger than the buffers, half-close, a dropped or aborted end, refused and busy ports, several accept loops on one listener, many connections and IPv6. It found that this backend's `poll_close` only flushed, so a peer reading to the end waited for ever; it now shuts down the sending half. The transport checks run in the `turul-http` repository.

A runtime dropped by its own tasks is held to `crates/turul-rt-core/tests/common/destruction.rs`, on both backends and, here, on every candidate.

## Revision log

| Date | Change |
| --- | --- |
| 2026-12-23 | Consequences: bounding name lookups is stated as open. |
| 2026-12-23 | D6: socket failure after shutdown is as ADR-013 D5 states. |
| 2026-12-22 | Brought into line with the facade, and with sockets failing after shutdown. |
| 2026-12-22 | D8: `worker-local-selective` added. |
| 2026-12-22 | D8: `worker-local-watched` added, and what a selected default deletes follows ADR-009 D10. |
| 2026-12-20 | Proposed. |
| 2026-12-20 | Unsafe policy of ADR-001 applied. The consequence about HTTP and tokio no longer calls the criterion open: hyper's `sync` use is allowlisted by ADR-001. The transport row no longer carries a count. |
| 2026-12-20 | The slot mutex was measured and is about 4% of a spawn; the gap to tokio is the executor's own cost (Consequences). |
| 2026-12-20 | The executor's own cost was attributed: its task registry, one lock on every spawn and completion, held across the push to the run queue and the wake-up of a sleeping worker (598 ns directly and 116 ns on its static form, which has no registry and no shared reference count, six workers, outside spawner), and a further cost in its scheduling path that is not separated. `performance-investigation.md`. |
| 2026-12-21 | Refined: with only the ordinary executor's structure (one lock held across the spawn and taken again at the end, two shared reference counts) the static executor costs 576 ns against 591 for `async-executor`, so the lock is the cost and the counts add 13 to 24 ns. A registry sharded by the first-polling worker costs 151 ns; the first model's spawner-chosen shard had inflated the sites where one worker spawns. A reclaimable executor of our own was prototyped (now `crates/turul-rt-executor`; 123 ns outside at six workers) and is not used by this backend; using it changes the executor type that `Backend::executor` lends. The decision is the maintainer's. |
| 2026-12-21 | D1 and the consequences name the `reference-executor` feature; D6 states the shutdown order of the candidates as well as the reference's. |
| 2026-12-21 | The backend is the reference on `async-executor` again and the first-party executor is a set of candidates behind the feature `candidates` (D8); an earlier edit that consolidated the backend onto the first-party executor was reverted before any default was selected. `Backend::executor` of D2 is now `Backend::reference_executor` (ADR-002 D1). |
| 2026-12-21 | D6: shutdown from one of the runtime's own workers, and the reference's gap under a wake during the executor's drop. D8: three scheduling policies and the wait driver as candidates. Confirmation: the shared socket and destruction suites. |
| 2026-12-21 | The HTTP and SSE crates and their suites moved to the `turul-http` repository: D5, D7 and the confirmation rows say where each is checked, and the consequence about hyper's tokio features moved with the adapter. No runtime behaviour changed. |
| 2026-12-22 | D5: a read that empties a socket waits for readiness before the next read. |
| 2026-12-22 | D5: that rule now covers accepted connections only, after it was found to delay a stream's consumer. |
| 2026-12-23 | D5: sockets may wait on an experimental reactor of the runtime's own. |
| 2026-12-23 | D5: a read that has emptied a socket takes the reactor's report from being woken, after asking `async-io` for readiness was found to keep a busy runtime from ever reading. |
