# Changelog

All notable changes to the `turul-rt` workspace are documented here.
This project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
Format inspired by [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

- Documents: the engineering rules are condensed in `CLAUDE.md`; ADR-001 and ADR-009 list what is settled and open; the roadmap lists what is needed before the public API is stable.
- `turul_rt::spawn`, `sleep`, `sleep_until`, `timeout` and `spawn_blocking`, in the prelude too: everyday work on the current runtime without fetching a handle.
- The native `reference` scheduler is built only with the feature `experimental-reference-scheduler`; without it a runtime that would use it is refused.
- `Runtime::block_on` inside a task no longer hangs with a private next-task slot.
- `RuntimeHandle::sleep(duration)`: waits a length of time without reading the clock. `timeout` and the examples read the same way.
- A panic in the destructor of a task's output that nobody takes (a detached or aborted task) is contained; on native it ended the process. `RuntimeHandle::try_current` from a thread-local destructor answers `None`; it ended the process.
- Native compute lending: a compute task no longer waits behind a serving worker's own task while other serving workers sleep.
- `Runtime::shutdown_timeout` on Tokio returns within its grace when Tokio's own blocking work (a name lookup, `tokio::task::spawn_blocking`) is stuck and no blocking job of the runtime is running; it waited without limit.
- `RuntimeHandle::timeout` with a duration too long to add to the clock, such as `Duration::MAX`, waits without limit; it panicked.
- The benchmark scorer refuses a run measured for under 8 s; earlier campaigns are kept unscored, and the three comparisons are recorded on the full window.
- `RuntimeHandle::timeout` asks the backend for a sleep only once its future has to wait, so a future that is ready at once costs no timer. The deadline is unchanged.
- TCP keepalive is on by default (idle 15 s, interval 15 s, 3 retries) on the connections a `Net` opens and its listeners accept, and opened connections have a 30 s user timeout on Linux-family systems (accepted ones only if asked). `Net::with_tcp` and `TcpOptions` change or remove them; `TcpStream::tcp_options` reads them back. Adds `socket2`. The backend crates' streams implement `AsFd` (`AsSocket` on Windows).
- `spawn_blocking` on `RuntimeHandle`, `TaskScope` and `ScopeHandle`: synchronous work on threads kept for it, bounded and refused at once beyond the limit, on the native and Tokio backends; `Unsupported` on WebAssembly. A waiting job that is cancelled frees its place at once; a started one runs to its end. New settings by builder, attribute and variable, `max_blocking_threads` (64), `max_waiting_blocking_jobs` (256), `blocking_idle_timeout` (10 s) and `blocking_shutdown_grace` (30 s), and `Runtime::shutdown_timeout`.
- Workload guides under `docs/workloads/`: what to set for a kind of server, what it costs and what has been measured. Their code is compiled and run, and the commands they show are run, by the gates.
- The native profiles are `balanced` (the default settings, by name), `mixed-compute` and `io-responsive`, all experimental and none recommended over the default. `mixed-compute` now holds `worker-local-slots` with `adaptive:50`, the settings measured for that workload. A profile also says the bound on a busy look and stealing.
- A destructor that panics while a scope's cancel destroys a task's future is discarded and the task reports `Cancelled`, as after an abort; it reported `Panicked`.
- Places for reserved work: `RuntimeHandle::try_reserve` and a task scope's `try_reserve` take one or refuse at once, and `Reservation::hold` keeps it until the future is destroyed. `max_reserved_tasks` on the builder, `#[turul_rt::main]`, a task scope and `TURUL_MAX_RESERVED_TASKS`; no limit unless set. `spawn` is neither counted nor refused.
- `control_workers` (native, off by default): workers of their own for `Control` tasks, so one runs while every other worker is held.
- `compute_lending` (native, off by default): idle serving workers run waiting `Cpu` tasks while every compute worker is busy, always fewer than all of them.
- `TaskClass` (`Control`, `User`, `Cpu`, `Blocking`), `RuntimeHandle::task()`, `TaskScope::task()`, `ScopeHandle::task()` and `RuntimeHandle::schedules`. The native backend can give `Cpu` tasks workers of their own (`compute_workers`, off unless set); no other class is treated apart yet, and defaults are unchanged.
- A wrapped task (the Tokio and WebAssembly backends) registers its abort waker only when it changes, not on every poll.
- The Tokio backend's tuning can be set in code (`turul_rt_tokio::Options`, the builder's `tokio_*` methods and the arguments of those names to `#[turul_rt::main]`), not by variable alone. Defaults are unchanged.

### Added

- A listener's backlog is configurable, `Net::listener().backlog(n)`, and is 1024 by default on both backends, where it
  was 128.
- `sync::mpsc`: `Sender::try_send` and `Receiver::try_recv`.
- `turul_rt_tokio::block_in_place`, Tokio's facility for a job that must block the calling worker's thread.
- Dependencies updated, tokio 1.55.1 and turul-rpc 0.2.6 among them. The tokio checks leave out what `js-sys` declares for an Emscripten build.
- The `TURUL_RT_TOKIO_*` variables are read by every Tokio build; `turul-rt-tokio`'s `tuning` feature is removed.

- `Runtime::settings()`, hidden from the documentation: what a runtime runs with, after precedence, for the evidence of a measurement.
- Benchmark scoring rules 2: a row of an application campaign says its workload version, the revisions it was built from, the runtime's settings and that it was validated, and carries the streamed requests its load makes. Rows recorded before are listed by hash, scored without `stream` and `progress`, and marked provisional.
- A comparison of each native profile with Tokio at its defaults, beside the other two comparisons: ADR-001 now makes all three mandatory, and `traces/named-profiles/three.py` scores them.
- The `mio-few-share` driver: as `mio-few`, except that the driving worker keeps the first task a turn wakes and shares the rest. Experimental.
- `next_task_slot` (`shared` or `private`) and `next_task_newest`, or `TURUL_RT_NATIVE_NEXT_TASK_SLOT` and `TURUL_RT_NATIVE_NEXT_TASK_NEWEST`: a slot for the task a running task spawns or wakes, apart from the rule by which workers wake one another, and whether the newest takes it. A private slot is not taken by idle workers, so its task waits for the running poll. Off unless set, in no profile, and experimental.
- `steal_half`, or `TURUL_RT_NATIVE_STEAL=half`: a worker that steals takes up to half of another's queue, at most 32 tasks, and wakes a worker for what it moves. The default wherever workers steal; `steal_half(false)`, or `TURUL_RT_NATIVE_STEAL=one`, takes one task. The `mixed-compute` and `io-responsive` profiles take one.
- `busy_wake`, or `TURUL_RT_NATIVE_BUSY_WAKE=no`: leaves out the wake-up after a full bounded look, on `mio-few` and `mio-few-share`.
- `busy_events`, `busy_wake`, `steal_half`, `max_dns_lookups` and `max_waiting_dns_lookups` on the builder and `#[turul_rt::main]`, and the variables `TURUL_RT_NATIVE_MAX_DNS_LOOKUPS` and `TURUL_RT_NATIVE_MAX_WAITING_DNS_LOOKUPS`.
- `native::Options::max_dns_lookups`: the most name lookups under way at once on the native backend, 64 unless set.
- `native::Options::max_waiting_dns_lookups`: the most name lookups waiting for one of those, unlimited unless set; a connect over it fails with `ResourceBusy`.
- `TURUL_RT_TOKIO_BUSY_EVENTS`, with `turul-rt-tokio`'s `tuning` feature: Tokio's `max_io_events_per_busy_tick`, for equally tuned comparisons.
- `native::Options::busy_events`, or `TURUL_RT_NATIVE_BUSY_EVENTS`: the most socket events a busy worker takes when it looks at a `mio` reactor without waiting. A look that fills the bound also wakes a worker that stands by on `mio-few`. Off unless set, and experimental.

### Changed

- The native backend runs at most 64 name lookups at once for each runtime, where it started a thread for every one; a lookup over that waits.
- `turul-rt-tokio` needs tokio 1.54.1 or later.
- The native backend passes over a profile's bound on yielded tasks where the scheduler has none, and refuses `TURUL_RT_NATIVE_WATCH` and `TURUL_RT_NATIVE_SUMMON` beside `TURUL_RT_NATIVE_CANDIDATE=reference`, which used to be accepted and ignored.
- ADR-002 (runtime contract), ADR-006 (native backend), ADR-013 (facade and bootstrap) and ADR-014 (WebAssembly backend) are accepted.
- A cancellation future polled again with the waker it already registered returns without locking the token's event. A task spawned on a scope polls its token on each of its own polls, so tasks sharing a token queued on that lock.
- The scheduler measurements cover all ten candidates; wake-up, offered-load and idle studies cover six of them; facade compile times are measured (`docs/plans/scheduler-results.md`, written by `benchmarks/report/build_schedulers.py`).
- A token no longer scans all its children for each new child; dropped ones are cleared when the list is full.
- **Breaking:** the runtime contract crate is renamed `turul-rt-core`. Libraries and backends depend on it; applications depend on `turul-rt`, which re-exports it. `#[turul_rt::main]` and `#[turul_rt::test]` take `crate = <path>` for a renamed dependency.
- Once a runtime has shut down, every operation on its sockets returns an error on both backends, waiting ones included. Native sockets used to go on working, and a waiting `accept` waited for ever.
- The tokio backend keeps a socket accepted by another runtime's task on the listener's runtime.
- A multi-thread runtime with no worker threads is refused by both backends; the native one gave it a worker and the tokio one panicked.
- Dependencies updated, among them tokio 1.55.0.
- Verification is tiered: `scripts/verify.sh` checks what a change can affect, a gate passed on the same code and tools is not run again, and the README shows the line coverage of `main`.
- `turul-rt-wasm`: a backend for the browser and WASI preview 2. Its tests and the facade's run under Wasmtime and in headless Chrome (`scripts/check-wasm.sh`).
- `turul-rt` builds for `wasm32` from the same manifest line and imports, on the backend `wasm`: `#[turul_rt::main]` runs its body under `block_on` on WASI, and in a browser starts it and returns, reporting an `Err` as an unhandled rejection. Worker threads and schedulers are refused there, and there are no sockets.
- `deny.toml` lets `anyhow` through only as a dependency of `wstd`.
- The native backend's development default is `worker-local-handoff` with adaptive turns of a millisecond, admission from the shared queue and the `mio-few` driver (`reactor` without workers, off Unix or with the `reference` scheduler). It was the reference on `async-executor`, which `TURUL_RT_NATIVE_CANDIDATE=reference` restores.
- `turul_rt::native::{Options, Scheduler, Driver, Turn}` and `Builder::native`: typed, experimental settings. Code comes before the `TURUL_RT_NATIVE_*` variables; combinations that cannot apply are refused.
- **Breaking:** the `candidates` feature is gone from `turul-rt` and `turul-rt-native`; `Candidate` is `Scheduler`; `multi_thread_with` and `current_thread_with` take `Options` or a `Scheduler`.
- The empty `turul-rt-wasm`, `turul-task`, `turul-aws` and `turul-lambda-runtime` crates are removed until each has an implementation.
- The six publishable crates package: licences and absolute links in each, no development dependency that needs a later crate, and a gate (`scripts/check-package.sh`) that tests the packages and an application built on them.
- CI runs Clippy, loom, Miri, the safe-Rust check and coverage each in a workflow of its own; no check runs twice.
- `turul_rt::conformance::run_all` is removed; backends iterate `CHECKS`.
- `JoinHandle::is_finished` on the executor form never goes from true back to false while a finished task is aborted.
- `scripts/check-tokio.sh` reads which crate enables each tokio feature, instead of excluding `turul-rt-tokio` by name.
- The M0 benchmarks and plans are named for what they are: `benchmarks/baseline/` and `docs/plans/baseline-*.md`.
- ADR-001's milestones follow the maintainer's order: no framework is ported until `turul-rt-native` works. M1 is `turul-rt` and `turul-rt-tokio`, M2 is `turul-http`, `turul-sse` and the hyper adapter on tokio, and M3 is the native backend and native HTTP, then A2A, then MCP.
- `RuntimeHandle::timeout` and `Elapsed`: run a future for at most a duration of the runtime's clock. `ScopeHandle`: a non-owning handle that spawns on a scope and watches its cancellation.
- `scripts/check-tokio.sh` ignores tokio's empty `default` feature, which hyper keeps on while enabling only `sync`; the read from cargo metadata fails the gate if that default stops being empty.
- ADR-001 separates Streamable HTTP (the MCP transport) from SSE (response framing); the spec checks are recorded in `docs/plans/adr-001-evidence.md`.
- `turul-rt-native`: the reference backend on `async-executor` and `async-io`, with multi-thread and current-thread runtimes, `futures-io` sockets in `net`, and no tokio in its tree. A spawn allocates 1.0334 blocks. The conformance checks, the 19 executor-form task tests (moved from `turul-rt`, whose test-only backend is deleted), the 13 transport checks and the stream tests run on it from the same definitions as on tokio. `turul-http` gains the `rt-native` feature, `NativeConnector` and `conformance::NativeTransport`.
- Examples name no backend; `scripts/run-examples.sh` runs each on both.
- The README is written for a first-time user, `docs/README.md` says which document owns each subject, and superseded plans, status records and reports are deleted. Open questions are in the ADRs.

### Fixed

- The scorer refused too little: it now holds each arm to what its campaign declared, one build for both servers, whole 16-event streams, every operation of a load and no aborted request (scoring rules 3, workload version 3).

- The application loads' streamed requests never streamed, so every result from them is provisional until run on corrected loads.
- A wake or spawn from another thread that raced a native runtime's shutdown destroyed the task inside the call, and could deadlock that thread on a lock the call held. The task is now destroyed by a short-lived cleanup thread.
- Cancelling or dropping a long chain of `CancellationToken` children no longer overflows the stack, which aborted the process: both recursed once a level.
- With a first-party scheduler, tasks woken by a worker's own look at its reactor woke no other worker, so a ready task could wait behind a long one while other workers slept.
- A `block_on` entered again on a current-thread native runtime, after the outer one had slept, waited for ever on a task it spawned. The reference scheduler still does.
- A runtime dropped or shut down by one of its own tasks, or by code a task runs, no longer panics (tokio backend) or fails to join its own thread (native backend). Such a drop does not wait for the workers. A native worker that starts after the runtime has gone no longer panics. A shared suite holds both backends to this.
- The native backend's `TcpStream::poll_close` shuts down the sending half, as the tokio backend's does; it only flushed, so a peer that read to the end waited for ever. A shared socket suite runs on both backends and both flavours.
- `scripts/check-independence.sh` and `scripts/check-tokio.sh` fail when a dependency tree cannot be read, and read every target and feature.
- The native backend read a socket it had just emptied, twice in vain on each run of a connection's task: four failed reads for each HTTP request. On an accepted connection, a read that does not fill its buffer now waits for the reactor's report before the next. It takes the report from being woken, so that a busy runtime cannot leave the data unread.
- The first-party executor overflowed the stack, aborting the process, when shutdown cancelled a long chain of tasks, or when destructors spawned or shut down again. It also destroyed tasks inside their wake-ups. It now destroys them outside the schedule function, one at a time.
- A task that yields no longer takes the next-task slot, so it no longer runs again ahead of queued work (`borrowed-slots`, `worker-local-slots`).

### Known issues

- The native backend's reference scheduler (`async-executor` 1.14.1) can leave a task unresolved when another thread wakes it while the runtime is being dropped: its future is never dropped and its handle never resolves. `async-executor` empties its queue once on drop and does not close it. An ignored test in `turul-rt-native` reproduces it (10 of 16 parallel debug runs on an 18-core macOS host); the first-party candidates passed the same race in 48 of 48 runs. A standalone reproduction and a proposed fix are in `docs/upstream/async-executor-drop-race/`. A proposed fix, tried on a throwaway copy (`with-fix.sh`) and not carried, passes both. Filed upstream as [smol-rs/async-executor#167](https://github.com/smol-rs/async-executor/issues/167).

### Removed

- `turul-http`, `turul-sse`, the hyper adapter, their five examples, the soak and concurrency harnesses, the listen control and ADR-003 moved to the `turul-http` repository. This workspace keeps the runtime crates; its gates no longer run HTTP or SSE suites. The result files the generated documents read stay under `benchmarks/`.

### Added

- On the `mio-per-worker` driver under the `owned` and `owned-lending` schedulers, the task an accept loop spawns for a connection belongs to the worker whose reactor has the connection's socket. Experimental.
- Profiles: named, complete sets of the native backend's settings for a kind of workload, chosen with `profile` on the builder or `#[turul_rt::main]`, in `native::Options`, or by `TURUL_RT_NATIVE_PROFILE`. The first, `mixed-compute`, is an experimental candidate. Naming one in code on another backend is an error. `turul_rt::native` also exports `Summon`, which `native::Options::summon` takes.
- The native backend's `worker-local-handoff` scheduler can run woken tasks ahead of a worker's yielded ones, the oldest of which runs once a set number have gone ahead of it (`native::Options::fresh_first`, or `TURUL_RT_NATIVE_FRESH_FIRST`). Experimental and off by default.
- A runtime ignores the settings that belong to a backend other than its own, the scheduler and `native::Options` included, instead of refusing to start; a profile named in code is the exception.
- The native backend's `Scheduler` and `Driver` and the executor's `Turn` are `#[non_exhaustive]`, so that one can be added without breaking an application that matches on them.
- The native backend's `mio-few` driver takes its watcher's period and which turns summon a second worker, none, those that woke several tasks (the default) or any that woke one (`native::Options::watch_period` and `summon`, or `TURUL_RT_NATIVE_WATCH` and `TURUL_RT_NATIVE_SUMMON`). Experimental; the defaults are as before.
- `TcpListener` and `TcpStream` are in `turul_rt::prelude`, on every target and feature set.
- `#[turul_rt::main]` and `Runtime::builder()` set the native driver, turn and admission from the shared queue by name (`driver`, `turn`, `admit_shared`). Experimental.
- An example, `native-scheduling`, sets the native backend's workers and scheduling in code. `mpsc-pipeline` and `spawn-and-join` set nothing, so they need no change to build for another target.
- Settings for the first-party candidates, apart from the choice of scheduler, to be measured: how long a worker runs tasks before its driver looks at I/O (`TURUL_RT_NATIVE_TURN=tasks:N`, `elapsed:µs` or `adaptive:µs`; the default is `adaptive:1000`), and whether a yielding task lets one task of the shared queue go ahead of it (`TURUL_RT_NATIVE_YIELDED=admit-shared`).
- A `tuning` feature of `turul-rt-tokio`, off by default, for measurement: it reads Tokio's `event_interval` and `global_queue_interval` from `TURUL_RT_TOKIO_EVENT_INTERVAL` and `TURUL_RT_TOKIO_GLOBAL_QUEUE_INTERVAL`. Neither changes a default. A build with `--cfg tokio_unstable` also reads switches for eager hand-off of the I/O driver and for the LIFO slot.
- Experimental socket reactors on `mio` (`TURUL_RT_NATIVE_DRIVER=mio|mio-per-worker|mio-few`), edge-triggered and driven by idle workers; timers stay on `async-io`. Loom models of a socket's readiness and of the reactor's hand-over between workers. A reactor that can no longer wait for events fails the operations on its sockets with the reason, and its workers go on running tasks. A mixed load with cancellation and a runtime reclamation workload in the benchmark harness.
- Experimental scheduler candidate `worker-local-selective`: a worker asks to wake another only while work is still queued, and a lone task that yields wakes nobody.
- `turul-rt` is now the application facade ([ADR-013](docs/adr/ADR-013-runtime-facade-and-bootstrap.md)): `#[turul_rt::main]`, `Runtime::builder()`, sockets from `runtime.net()`, a backend-independent `turul_rt::prelude`, and the choice of backend when a runtime is built (`TURUL_BACKEND`, native by default).
- `Listener` and `Connect` in `turul_rt_core::net`, for transports that name no backend.
- Experimental scheduler candidate `worker-local-watched`: a task queued alone on its worker wakes nobody while an idle worker watches on a 1 ms timer, which runs the task if its owner is held in one poll.
- A `counters` feature on `turul-rt-native` and `turul-rt-executor`: what each scheduler did, and what the drivers of the runtime's own reactor, their watcher and its timers did (`Runtime::counts`), for measurement. Off by default. A runtime built with it says `counters=yes` among its settings.
- Loom models of a wake-up racing shutdown on owned and lending queues, and `idle` and `sparse` workloads with `idle_cost.py`, for what a runtime costs with little to do.
- A `beside<N>` placement and a `frames` workload in the message harness, and `run_wake_ups.sh`.
- CI runs the gates of the `turul-http` repository, at the commit `ci/turul-http.rev` names, against this tree (`scripts/check-turul-http.sh`). The job can pass only once both pinned revisions are on GitHub. The gates job installs Miri, and the dev-dependency audit resolves one named target so that its tables do not depend on the host.
- Message-cost and latency-at-offered-load experiments for every runtime candidate (`benchmarks/runtime-contract/run_placement.sh`).
- Experimental native scheduler candidates: `worker-local-handoff` (only a worker that had slept wakes another, and only while a task waits), `owned` (each task belongs to one worker) and `owned-lending` (idle workers borrow from a worker with a backlog), and a second axis, `TURUL_RT_NATIVE_DRIVER=reactor|park`, for how an idle worker waits.
- JSON-RPC benchmarks over `turul-rpc` 0.2.5 on plain Tokio, the Turul tokio backend and every native candidate, with compile times (`docs/plans/rpc-integration.md`, generated). `turul-rpc` is a dependency of the benchmarks only.
- Performance investigation tooling, benchmark and documentation only (no runtime behaviour changes, so no version bump): the scheduler study (`benchmarks/runtime-contract`: spawn and join across plain tokio, both backends and `async-executor`, skewed open-loop dispatch; `docs/plans/performance-investigation.md`), the burst studies and an independent safe-Rust control (`benchmarks/listen-control`, now in `turul-http`), a rebuilt concurrency harness with the server and load in separate processes, a rebuilt soak harness with negative tests, the `eventworkers` and stack-sample studies of open event streams, the registry, executor, lifecycle and execution-class studies, the reclaimable executor prototype (now `crates/turul-rt-executor`), `integration_check.py` (every series in one session, one process of each in turn) and `producer_scaling.py`, a loom model of the executor's idle-worker protocol in `scripts/check-loom.sh`, fairness tests, ADR-009 (Proposed), the layer ablation, burst-size sweep and executor variants (`build_variants.py`, `producer_scaling.py` with `SITES`, `PER_PRODUCER`, `RUNS` and `PROCESS_SECONDS`), the `eventworkers-executor` study, `*.profraw` ignored and the tracked profile removed, `benchmarks/report` (builds the investigation document and page from the result files), and the safe-Rust gate now covering standalone benchmark crates.
- Removed as superseded: the `direct_spawn_join` workload and the in-process `requests` benchmark with its results.
- Workspace scaffold for ADR-001: ten crates under `crates/` with no dependencies yet, workspace metadata, `clippy.toml`, `deny.toml`, `scripts/check-tokio.sh`, `scripts/ci-gates.sh` and CI.
- `turul-rt` runtime contract: `RuntimeHandle` and the `Backend` trait, `TaskScope`, `CancellationToken`, `JoinHandle` and `JoinError`, monotonic and wall clocks, bounded `mpsc`, `MaybeSend` and `MaybeSync`. `turul_rt::conformance`, behind the `conformance` feature, holds the checks every backend must pass and the workloads the benchmark times.
- Task context: `RuntimeHandle::current()`, `try_current()`, `set_default()` and `enter()`. Every spawned task is run through one wrapper in `turul-rt` that installs its handle for each poll, catches panics and handles abort and shutdown, so these hold on any backend. A task and its `JoinHandle` share one allocation; spawn and join allocate three times against one for plain tokio.
- `JoinError` and `SendError` derive `Display` and `Error` with `thiserror`. `JoinError::Panicked` keeps the panic payload in a `PanicPayload` (`is_panic`, `is_cancelled`, `into_panic`), so `JoinError` is `Send` and `Sync` and converts into `Box<dyn Error + Send + Sync>`. `PanicPayload::message` reads the panic message (a `&str` or `String` payload), and `JoinError`'s `Display` is `task panicked: {message}` when there is one. Polling a `JoinHandle` after it returned its result panics, and dropping it releases its waker.
- Aborting a task that has finished is a no-op, and awaiting it returns its output. `JoinHandle::is_finished`.
- Verification of the cancellation token: loom models (`scripts/check-loom.sh`, a gate), a property test against a plain model, and a differential test against tokio-util's token in `turul-rt-tokio`. Nine loom models of the task record: completion, abort, the join wake-up, the order of a future's drop against its result, and waker re-registration.
- Unit tests for every public item, trybuild fixtures for `Backend`, `TestRuntime` and the test macro's arguments, `turul-rt-fixtures` (implementations of both traits, compiled on both wasm32 targets), six examples under `examples/` run by `scripts/run-examples.sh` in the gates, and per-crate coverage with `scripts/coverage.sh`.
- `#[turul_rt::test(runtime = ..., start_paused, worker_threads = n)]` (feature `macros`) and the `turul_rt::testing::TestRuntime` trait it runs on. `turul-rt-tokio` implements it; its `test-util` feature adds the paused clock and `advance`.
- `turul-rt-tokio`: the tokio backend, with multi-thread and current-thread runtimes. The only crate that depends on tokio.
- `benchmarks/runtime-contract/`: the contract's microbenchmarks, compared with the plain-tokio baseline, and the allocation count per spawn, with the findings in `docs/plans/runtime-contract.md`.
- Repository rules in `CLAUDE.md` for comments and names, for gating dependencies and for errors (`thiserror`, no `anyhow`; `deny.toml` bans it).
- A gate for the minimum supported Rust version, 1.94, and a dev-dependency graph audit of both frameworks (`benchmarks/baseline/devgraph.sh`), enforced by a CI job through `devgraph.sh --check`.
- `Backend::executor` (feature `executor` of `turul-rt`, not on wasm32): a backend lends the first-party executor (`Lent`: a borrow and a `scoped` flag), `RuntimeHandle::spawn` spawns on it, and a spawn allocates once (1.0 to 1.1 blocks measured) where the wrapped form allocates twice beyond the backend's own task. `Backend::reference_executor` (feature `reference-executor`) lends `async-executor` for the reference backend. One `Body` future defines running a task for every form; a `scoped` body carries no handle because every thread that polls it has its runtime current. `RuntimeHandle::new` registers the executor's discard function, which drops a task the executor cannot run with its runtime current.
- `turul_rt::conformance::CHECKS` and `Check`: the one list of checks every backend runs, with a new check that an aborted task's future drops, with its handle current, before its handle reports the cancellation.
- ADR-002 (runtime contract) and ADR-003 (HTTP and streaming contract), Proposed.
- Proving: stress checks (spawn, cancellation, timer storms), HTTP disconnect checks (before dispatch, request and close together, during the handler, during a request body, during a response stream, work outside the request scope), `shutdown_closes_the_listener`, an event stream answered to a POST, a Miri gate over the socket-free tests, a crate-independence gate, `benchmarks/soak`, native backend benchmarks, coverage across all crates and `docs/plans/adr-traceability.md`.
- Safe-Rust policy: `unsafe_code = "forbid"` in `[workspace.lints.rust]`, inherited by every member; `scripts/check-lints.sh` and `scripts/audit-unsafe.sh`.
- `turul-rt-executor` (`crates/`, safe Rust): the first-party executor on `async-task`, with a shared queue, optional local queues with stealing, optional stealable slots and a registry whose shutdown drops every task; `Executor::on_discard` and `Executor::with_stealable_slots`. Lifecycle, fairness and allocation suites in three modes and loom models of the idle-worker protocol and of shutdown and spawning races on the real executor (`scripts/check-loom.sh`).
- `turul-rt-native` schedulers (`Scheduler`, `TURUL_RT_NATIVE_CANDIDATE`, `Runtime::multi_thread_with`, `Runtime::current_thread_with`): `reference` (on `async-executor`), `borrowed`, `worker-local` (the runtime made current once for each worker), `borrowed-slots` and `worker-local-slots`. `scripts/check-candidates.sh` runs the native, HTTP, SSE and concurrency tests on every one of them. `runtime_context.rs` tests the runtime seen from every worker, nesting, panic containment and the foreign-thread drops during shutdown, and `turul-http`'s `two_runtimes.rs` runs a tokio and a native runtime in one process.
- The candidate comparison: `benchmarks/runtime-contract/run_candidates.sh` and `candidate_matrix.py` (every candidate, plain Tokio, the Turul tokio backend and the executors alone in one session), reported in `docs/plans/scheduler-results.md`.

The workspace stays at 0.0.1. Nothing is published or deployed, so there is no version to bump.
