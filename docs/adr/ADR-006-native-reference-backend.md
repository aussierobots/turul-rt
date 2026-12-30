# ADR-006: Native reference backend on async-executor and async-io

| | |
| --- | --- |
| Status | Accepted (2026-12-25) |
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

Acceptance covers how the backend is built and the reference as a comparison baseline. It does not make the reference eligible as a final default: that executor does not conform at shutdown (D6). Which scheduler is the default, which may become the final one and what is kept are ADR-009 D10's.

**D1. Composition.** `turul-rt-native` is `async-executor` (tasks), `async-io` (timers and sockets) and `async-channel` (worker shutdown), over the `reference-executor` feature of `turul-rt-core`; the first-party executor and the drivers of D8 use its `executor` feature and `mio`. This ADR describes the reference; the backend's development default is ADR-009 D10's. Its public surface is `Runtime` (`multi_thread(n)`, `current_thread()`, `handle()`, `block_on`, `shutdown`, and `TestRuntime`) `net::{TcpListener, TcpStream}`, and the settings of D8 (`Options` and the types it takes), which are experimental. `#![forbid(unsafe_code)]` holds here too; ADR-001 allowed unsafe in this crate and none is used.

**D2. Executor form.** The backend implements both hooks of ADR-002 D1, and its scheduler decides which one answers; the other returns `None`. Either way `RuntimeHandle::spawn` is one allocation.

- On a first-party scheduler (D8), `Backend::executor` lends the runtime's `turul_rt_executor::Executor` by reference, `scoped` on all but `borrowed` and `borrowed-slots`. It is still lent after shutdown, and then drops a task it is given at once.
- On `reference`, `Backend::reference_executor` returns a counted reference to the `async_executor::Executor` in the runtime's slot, and `None` once shutdown has emptied the slot (D6). Only then is `Backend::spawn`, the wrapped form, reached, and it drops what it receives.

Handles report a task dropped so as cancelled.

**D3. Flavours.** `multi_thread(n)` starts `n` threads (at least one), each driving the executor's `run` until the stop channel closes. How a worker waits meanwhile is its driver's (D8): under `async_io::block_on` with `reactor` and `reactor-home`, parked with `park`, and on a reactor of the runtime's own with the `mio` drivers. `current_thread()` starts none and has no driver to choose; tasks run only while a thread is inside `Runtime::block_on`, which runs the executor and the root future together under `async_io::block_on`. On a multi-thread runtime `block_on` runs the root future alone, under `async_io::block_on` or, on a worker that serves a `mio` reactor, on that reactor. It installs the runtime's handle for the root future, as the tokio backend does.

**D4. Time.** `sleep_until` is `async_io::Timer::at`, whatever the driver. `now` and `wall_now` read the operating system clocks, which only a backend may do. There is no paused clock: `TestRuntime::new` with `start_paused` returns `Unsupported`.

**D5. Sockets.** `net::{TcpListener, TcpStream}` wrap `async_io::Async` over the standard library's sockets or, in a runtime with a `mio` driver, `mio`'s sockets; the types, and what the shared socket suite checks of them, are the same. A stream implements `futures_io::{AsyncRead, AsyncWrite}`. The traits a transport is written against, `Listener` and `Connect`, are `turul-rt-core`'s; the facade implements them over these types (ADR-013 D5), and `turul-http`, in its own repository, adapts them to its transport. `set_nodelay` failure on accept is ignored, as on tokio. A host name is resolved on a short-lived thread, because name resolution blocks; an IP literal is not resolved.

How a socket waits differs between the two.

*On `async-io`*: with the drivers `reactor`, `park` and `reactor-home`, in every current-thread runtime, and for a socket made outside a native runtime. On an accepted connection, a read that does not fill its buffer has emptied the socket, so the next read waits for the reactor's report before it asks the operating system again. A connection the process opened keeps reading first and waiting after: with the rule applied to it too, a consumer of a stream of sixteen frames finished a median 43 µs later, because the next frame had often arrived already (`benchmarks/http-candidates/load-generator.tsv`), although request and reply traffic was served faster. `async-io` otherwise reads first and waits after, and reports the event it has just delivered a second time, so a drained socket was read twice in vain on every run of a connection's task: four failed reads for each HTTP request. The report is taken from the read's own waker being woken, not from asking `async-io` again: it records its reactor tick when a waker registers and takes an event of that tick for an old one, so a task run late, after the reactor's next wait has begun, finds every event old. A read that asked was not made when its task ran late (`tests/late_reader.rs`), and so not at all while the workers stayed busy. A first answer of ready can be for a report already acted on, so a new wait asks again, which arms the poller; `async-io` arms it anew each time, so data that has arrived already is reported (`tests/late_reader.rs`). Asking only once cost a read that found nothing for most requests, 23.2 µs of processor a request against 19.8 for echo at saturation (`benchmarks/runtime-contract/socket-wait.tsv`). The cost of the rule is at least one pass through the reactor for data that arrived between a short read and the next, which a read would have taken at once.

*On the `mio` drivers*, which are experimental (ADR-009 D7): the runtime's own reactor is edge-triggered and keeps for each direction of a socket whether it may be ready. A new socket is taken to be. An operation is tried only while that holds; one that would block ends it, as does, on Linux, Android, macOS, iOS and the BSDs, a transfer that moves less than it was asked to, and the next event restores it. An event that arrives during an operation is not lost, which a loom model checks (`readiness.rs`). Accepted and opened connections are treated alike, so the rule above, its cost and `tests/late_reader.rs` concern `async-io` alone. If the reactor fails, every operation on its sockets does.

**D5a. Listen backlog.** A listener queues at most its backlog of connections that have not been accepted; the system drops further attempts, which the client retries after 1 s and then 2 s. The default is 1024 on every backend, `turul_rt_core::net::DEFAULT_BACKLOG`, where the standard library and `mio` ask for 128; the system may cap it (`net.core.somaxconn` on Linux). An application chooses another for one listener with `Net::listener().backlog(n).bind(addr)`. Each backend binds as before and then calls `listen` again with the backlog, through `socket2`. A backlog is not admission: how many connections are served at once is the transport's limit, and how much work is accepted is D11 of ADR-002.

**D5b. TCP options.** The facade's `Net` sets keepalive (idle 15 s, every 15 s, 3 probes) on the connections it opens and those its listeners accept, and a user timeout of 30 s on those it opens only, since a user timeout also ends a live peer that has stopped reading. `Net::with_tcp` changes or removes each. A user timeout exists on Linux, Android and Fuchsia alone. The backends' own sockets are unchanged.

**D6. Shutdown.** `Runtime::shutdown`, which `Drop` calls, differs by executor. A first-party one: it closes the stop channel, joins the workers and then calls `Executor::shutdown`, which closes the registry, destroys every task with the queues still open, then closes the queues and destroys what arrived meanwhile (ADR-009 D5, D11). The reference: it empties the executor slot first, so `reference_executor()` returns `None` from then on, then closes the stop channel and joins the workers; dropping the last reference to the executor cancels the tasks it holds. On both, a task spawned after shutdown is cancelled, and the runtime's sockets fail as ADR-013 D5 states.

**A task that blocks its worker waiting on another task hangs shutdown.** On a first-party scheduler the pending tasks are destroyed only after the workers are joined, so a task that waits synchronously for one of them to go (a blocking channel receive, or a blocking executor's wait) is never released. Tokio with two or more workers destroys the other task meanwhile and returns. Such a wait belongs in `spawn_blocking`, which shutdown bounds by its grace. Destroying the tasks before the join would release it, at the cost of a task woken during shutdown being destroyed after the call has returned; that order is not adopted.

Called on one of the runtime's own workers, shutdown joins none of them: it detaches the threads, so tasks may still be being destroyed when it returns (ADR-002 D1), and a worker takes what it needs of the runtime on the thread that starts it, so one that first runs afterwards finds it. A first-party scheduler runs no task from then on. A worker on the reference may run up to 200 more queued tasks before it looks at the stop channel, and the pending tasks are cancelled when the last worker drops the executor.

**Known non-conformance of the reference.** ADR-002 D1 requires every pending task to be cancelled at shutdown, and the reference does not meet it. A task that another thread wakes while `async-executor` 1.14.1 is dropping the executor can stay queued for ever, so its future is never dropped and its handle never resolves: the drop wakes the listed tasks, which does nothing to one already scheduled, empties the queue once and does not close it. Reproduced on 2026-12-21 on macOS with 18 cores: 10 of 16 parallel debug runs of the ignored test `the_reference_scheduler_cancels_tasks_woken_while_the_runtime_is_dropped` left a task unresolved, and 48 of 48 such runs of the first-party candidates did not. It applies to any shutdown, not only one from a task. The development default is first-party (ADR-009 D10), so it affects a runtime that names `reference`; closing it needs a change in `async-executor` ([smol-rs/async-executor#167](https://github.com/smol-rs/async-executor/issues/167)). Its other known fault, a `block_on` entered again on a current-thread runtime, is in ADR-009 C12.

**D7. One suite per contract.** The conformance checks in `turul_rt_core::conformance::CHECKS` run on `turul-rt-native` and on the tokio backend from one definition (ADR-002 D8). The transport and stream suites run on both backends in the `turul-http` repository, which builds against this workspace. The executor-form task tests run on this backend (`tests/tasks.rs`). Two test-only executor backends remain in `crates/turul-rt-core/tests`: a hand-ticked one, `executor_form.rs`, which Miri can run, and one that is never driven, `executor_allocations.rs`. Every example that uses a backend runs on it (the facade's default), except the paused-clock example.

**The reference is opt-in.** It is built only with the feature `experimental-reference-scheduler` of `turul-rt-native` or `turul-rt`, which also brings in `async-executor`. Without it the name still parses and a runtime that would use it is refused with an error that names the feature, so that a variable left set cannot select a scheduler that loses a task at shutdown.

**D8. Candidates.** Beside the reference the backend has the first-party executor of `turul-rt-executor` in nine forms, chosen when a runtime starts: `borrowed` (a handle in each task) and `worker-local` (each worker makes the runtime current once, ADR-002 D2), each with and without a slot for one task per worker that any worker may take (`borrowed-slots`, `worker-local-slots`); and five scheduling policies on the worker-local form, `worker-local-handoff`, `worker-local-watched`, `worker-local-selective`, `owned` and `owned-lending` (ADR-009 D3). `Scheduler::ALL` lists them, `Options` names one with the driver and the turn settings, `Runtime::multi_thread_with` and `Runtime::current_thread_with` start it, and `TURUL_RT_NATIVE_CANDIDATE` names the one `multi_thread` and `current_thread` start where code names none. The default and what is kept are ADR-009 D10's. This is the list as built on 2026-12-25: ADR-009 owns it, and changing it there does not supersede this ADR. `TURUL_RT_NATIVE_DRIVER` chooses how a worker waits among six drivers: `reactor` (`async_io::block_on`), `park`, `reactor-home`, `mio`, `mio-per-worker` and `mio-few` (ADR-009 D7).

**D9. Blocking pool** (2026-12-28; the contract is ADR-002 D12). The pool is `turul-rt-core`'s `BlockingPool`; this backend gives it threads of their own, named `turul-rt-native-blocking`, apart from the serving, compute and `Control` workers. A thread is started when a job waits and fewer than `max_blocking_threads` exist, takes jobs in the order they were accepted, and ends after the idle timeout with none. It works alike under every scheduler and with `current_thread`. `Runtime::shutdown` and drop close the pool first, stop the workers and cancel the tasks, then wait for running jobs up to the grace, so that a job waiting for a task sees it go.

Name lookups were considered for this pool and keep threads of their own. Sharing it would let jobs that never return hold every thread and stop name resolution, and lookups would take threads that jobs wait for. A second pool for lookups alone would change only how often a thread is started, which nothing measured calls for.

### Not built

- Weighted shares between execution classes, `spawn_local`, the cooperative budget (ADR-002 D9, D10) and `shutdown(grace)`.
- TLS in this backend, which `turul-http` layers over its sockets, and the connection cap.
- A final default scheduler: the development default is ADR-009 D10's, and the final one waits for the comparison.

## Consequences

- A task that never yields blocks one worker thread; nothing pre-empts it (ADR-002 D10). On `current_thread` it blocks `block_on`.
- On the reference scheduler, every spawn takes the slot mutex in `Backend::reference_executor`. This is a shared point on the hot path of a multi-thread runtime, and measured 2026-12-20: multi-thread spawn and join takes 596 ns per task against 364 ns on the tokio backend and 182 ns on plain tokio (`benchmarks/runtime-contract/native-vs-tokio-backend.tsv`). Measured 2026-12-20, six runs of 200 batches of 1,000 spawn-and-join tasks on six workers (medians of medians): the native backend 593 ns per task, the same with the slot mutex bypassed 567 ns, and `async-executor` used directly, with no `turul-rt` layer, 521 ns (the earlier `direct_spawn_join` workload; the bypass was a temporary edit, not kept). The mutex is about 26 ns (4%) and the rest of the layer about 46 ns (8%), both near run-to-run noise; about 88% of the cost is the executor's own, against 182 ns on plain tokio. The scheduler study (`docs/plans/performance-investigation.md`) used a different harness and read 788 ns for the native backend and 598 for `async-executor` directly with one outside spawner (a layer of 190 ns, 24% of the native cost), and a layer of 307 ns with four producers against 47 on the tokio backend; the two harnesses are not reconciled. With one spawner the slot mutex is not the cause of the gap; with several producers its share is unmeasured, so removing it is not ruled out.
- `Runtime::shutdown` and `Drop` join the workers, so a task that never yields blocks them, except where the caller is itself one of those workers (D6).
- `async-io` runs one reactor for the process, driven by whichever thread is blocked in `async_io::block_on` and by its helper thread. Two runtimes in one process share it.
- Name resolution uses a thread per lookup, at most 64 at once unless `native::Options::max_dns_lookups` says otherwise; callers outside a runtime of this backend share one such set. A lookup over the bound waits, and one whose caller has given up keeps its place until the resolver returns, so lookups stuck on one dead server delay the rest. How many wait is not bounded unless `max_waiting_dns_lookups` is set; one over it fails with `ResourceBusy`. A resolver cache is not built; lookups stay apart from the blocking pool (D9).
- The backend adds `async-executor`, `async-io`, `async-channel`, `mio`, `parking_lot` (through the executor features of `turul-rt-core`) and their dependencies, 36 crates besides itself on macOS, this repository's two included, none of them tokio (`cargo tree -p turul-rt-native -e normal`).

## Confirmation

| Claim | Evidence |
| --- | --- |
| No tokio in the tree | `cargo tree -p turul-rt-native -e normal` lists no `tokio`; `scripts/check-tokio.sh` fails the gate otherwise |
| Contract conformance on both flavours | `crates/turul-rt-native/tests/conformance.rs` runs `CHECKS` on `multi_thread(6)` and `current_thread()` |
| Executor-form task semantics, shutdown on both flavours, a destructor that spawns during shutdown | `crates/turul-rt-native/tests/tasks.rs` |
| Which runtime is current while a task polls and while its future drops, on every candidate: every worker, migration, nested runtimes, a panic, a panic in a destructor, shutdown that waits for a running poll, a wake from a thread with another runtime current | `crates/turul-rt-native/tests/runtime_context.rs` |
| Every suite passes on every candidate | `scripts/check-candidates.sh` runs the native suites, stress included, once per candidate; the HTTP, SSE and soak-harness suites run for each candidate in the `turul-http` repository; `cargo test -p turul-rt-native` runs the native suites on the candidate `TURUL_RT_NATIVE_CANDIDATE` names |
| Two runtimes of different backends in one process | `two_runtimes.rs` in the `turul-http` repository; `runtime_context.rs` here covers two native runtimes |
| One allocation per spawn, measured on a current-thread runtime that is not driven, so the spawn alone; spawns under running workers are not measured | `crates/turul-rt-native/tests/allocations.rs`: 1.0334 blocks per spawn over 10,000 spawns, asserted in [1.0, 1.1) |
| Examples | `scripts/run-examples.sh` runs every example program on each backend |
| Safe Rust only | `unsafe_code = "forbid"` through the workspace lints, `#![forbid(unsafe_code)]` in the crate, and `scripts/check-lints.sh` |

The sockets of `net` are held to one suite with the tokio backend's, `crates/turul-rt-core/tests/common/sockets.rs`, on both flavours: bytes both ways, a transfer larger than the buffers, half-close, a dropped or aborted end, refused and busy ports, several accept loops on one listener, many connections and IPv6. It found that this backend's `poll_close` only flushed, so a peer reading to the end waited for ever; it now shuts down the sending half. The transport checks run in the `turul-http` repository.

The pool of D9 is held to `conformance::CHECKS`, its own tests and a loom model, and a test holds that a name lookup completes while every blocking thread is held.

A runtime dropped by its own tasks is held to `crates/turul-rt-core/tests/common/destruction.rs`, on both backends and, here, on every candidate.

## Revision log

| Date | Change |
| --- | --- |
| 2026-12-26 | Consequences: name lookups are bounded at 64 at once, configurable, which was stated as open, with an optional limit on those waiting. The maintainer's direction. |
| 2026-12-25 | Accepted by the maintainer. Name lookup and TLS restated after ADR-001's corrections. |
| 2026-12-25 | After an acceptance review, brought into line with the code: both executor hooks (D2), how each driver waits (D3), who owns the socket traits and how `async-io` and `mio` sockets wait (D5), the slot as the reference's alone (D6), the test-only backends that remain (D7). The reference's shutdown fault is stated as a non-conformance, and accepting this ADR as no selection of a scheduler. |
| 2026-12-24 | First-party shutdown order and the reference-only spawn lock stated as built. |
| 2026-12-24 | D1, D8: the first-party schedulers and drivers are built without a feature, and the reference is no longer the default (ADR-009 D10). |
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
| 2026-12-28 | D9: the blocking pool; name lookups considered for it and kept apart. |
| 2026-12-28 | D9 built: the core's pool on threads of this backend. |
| 2026-12-29 | D5a: a configurable listen backlog, 1024 by default on every backend. Connection attempts dropped at a queue of 128 were found delaying bursts by 1 to 3 s (maintainer approved) |
| 2026-12-29 | D5b: TCP keepalive by default on the facade's connections, and a user timeout on opened ones (maintainer approved) |
| 2026-12-31 | D6: says that a task which blocks its worker waiting on another task hangs a first-party shutdown, found in review and reproduced. No behaviour change. |
| 2026-12-31 | The reference scheduler needs the feature `experimental-reference-scheduler` (maintainer approved). |
