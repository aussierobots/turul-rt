# ADR-013: `turul-rt` is the application facade over `turul-rt-core`

| | |
| --- | --- |
| Status | Accepted (2026-12-25) |
| Date | 2026-12-22 |
| Deciders | Nick |
| Governs | The crates `turul-rt` (facade) and `turul-rt-core` (contract); `#[turul_rt::main]` and `#[turul_rt::test]`; public preludes; `Runtime::builder()`; backend selection; scheduler configuration; the `Listener` and `Connect` traits |
| Builds on | ADR-001 (backends, safe Rust), ADR-002 (the `Backend` contract), ADR-006 (native backend), ADR-009 (schedulers) |
| Amends | ADR-001 (crate table, tokio criteria, runtime defaults, I/O seam), ADR-002 (crate name of the contract, two traits added), ADR-006 (crate names), ADR-009 (D4), and, in the `turul-http` repository, its ADR-001 (backend features, I/O seam), with its ADR-002. ADR-001 and ADR-009 here already point to this decision; the rest changes with the implementation. |

## Context and problem

`turul-rt` is today the runtime contract, and each backend crate depends on it. An application that wants a runtime names a backend type (`turul_rt_native::Runtime`), so every consumer that supports both backends writes `#[cfg]` blocks and feature lists. The examples did so, then moved to a helper crate of their own (`examples/prelude`), which no downstream developer can use. `turul-http` carries a feature, a socket module and a connector for each backend.

The maintainer's direction:

- Turul Native is the intended default for applications, with Tokio and later backends as alternatives, and any number of scheduling policies.
- An application selects its backend once for each runtime, at bootstrap. Consumers hold no selection logic.
- Public preludes are backend-independent.
- Examples use the same public API as downstream developers; no example-only abstractions and no dependency on another repository's examples.
- Bootstrap is a responsibility of the `turul-rt` facade, not of a further crate: `#[turul_rt::main]` backed by `Runtime::builder()`. `turul-http` consumes the configured runtime.
- No macro with a hidden dependency.

The difficulty is direction. The backends depend on the contract, so the contract cannot depend on them: a builder that starts a backend cannot live where `turul_rt` is today.

## Decision drivers

1. One public crate for applications, with dependencies running one way: contract, then backends, then facade.
2. What a macro expands to refers only to the crate that exports the macro.
3. Cargo features make implementations available and add to one another; they never choose.
4. Libraries are backend-independent and compile nothing they did not ask for.
5. Any number of backends and policies: no registry, no added dynamic dispatch without a demonstrated need, and the open `Backend` contract of ADR-002 unchanged.
6. Safe Rust throughout.

## Considered options

1. **`turul-rt` as facade over a renamed `turul-rt-core`.** The pattern of `turul-rpc`, whose facade crate re-exports `turul-rpc-core`, `turul-rpc-jsonrpc` and `turul-rpc-server`, and whose core is for consumers that need only the types. `turul-rt` differs in one respect: its facade also chooses among optional implementations.
2. **A separate bootstrap crate beside today's `turul-rt`** (drafted, not committed). Applications learn two names, and `#[turul_rt::main]` cannot exist without a hidden dependency.
3. **`#[turul_rt::main]` exported by the contract, expanding to the path of another crate.** No cycle, but an application must depend on a crate that nothing it imports mentions.
4. **A macro that takes the runtime type**, as `#[turul_rt::test]` does. Every consumer names a backend type, so selection is not in one place.
5. **A registry of backends** filled by the linker. Hidden set-up before `main`, for a list the facade can state.
6. **A helper crate for the examples only** (`examples/prelude`). Rejected by the maintainer: examples must show the public API.

## Decision outcome

Option 1.

**D1. Crates and direction.**

```
turul-rt-macros        procedural macros; depends on no Turul crate
turul-rt-executor      the first-party executor; depends on no Turul crate
turul-rt-core          the contract, today's turul-rt; optionally on the executor
turul-rt-tokio         depends on core
turul-rt-native        depends on core and the executor
turul-rt-wasm          depends on core
turul-rt               facade: core and macros; native and tokio optional, by feature; wasm on wasm32
applications, examples, binaries                     -> turul-rt
libraries (turul-http, turul-task, the frameworks')  -> turul-rt-core
```

Nothing but an application has a normal dependency on the facade. Integration tests and examples of any crate, in this repository or another, may take it as a development dependency; Cargo allows that cycle for them. Core's own macro tests move to the facade, since a development dependency of core on it would bring the native backend into core's `--cfg loom` build, where it cannot compile. Unit tests inside a backend use `TestRuntime` directly.

**D2. The facade's surface.**

- Core's public items at the same paths (`turul_rt::RuntimeHandle`, `turul_rt::sync`, `turul_rt::testing`, the `Backend` trait), so code written against `turul_rt` keeps its imports.
- `turul_rt_core::prelude`: the everyday items of the contract, without the traits a backend or a transport implements. `turul_rt::prelude`: the same items, `Runtime`, `Net`, `TcpListener` and `TcpStream`. The socket types are there on every target and under every feature set; where the backend has no sockets, making one returns an error. Neither prelude has a `#[cfg]`, so each is identical under every feature set.
- `Runtime::builder()` with `backend(name)`, `scheduler(name)`, `driver(name)`, `turn(text)`, `admit_shared(bool)`, `watch_period(Duration)`, `summon(name)`, `fresh_first(n)`, `busy_events(n)`, `busy_wake(bool)`, `steal_half(bool)`, `next_task_slot(name)`, `next_task_newest(bool)`, `max_dns_lookups(n)`, `max_waiting_dns_lookups(n)`, `max_blocking_threads(n)`, `max_waiting_blocking_jobs(n)`, `blocking_idle_timeout(Duration)`, `blocking_shutdown_grace(Duration)`, `max_reserved_tasks(n)`, `compute_workers(n)`, `compute_lending(n)`, `control_workers(n)`, `tokio_event_interval(n)`, `tokio_global_queue_interval(n)`, `tokio_busy_events(n)`, `tokio_eager_driver_handoff(bool)`, `tokio_lifo_slot(bool)`, `profile(name)`, `worker_threads(n)`, `current_thread()`, `native(native::Options)` where the native backend is available, and `build()`; `Runtime::handle`, `block_on`, `net` (D5) and `backend` (the chosen name, for reports).
- `Runtime` is one type whatever is compiled in: a public struct over a private enum with a variant for each backend, matched statically.
- Neither `build()` nor `#[turul_rt::main]` sets anything for the whole process. `RuntimeHandle::current()` answers inside `block_on` and in tasks; a thread outside them is given a handle, or the application calls `set_default` itself.

**D3. Selection.** For each runtime: the name given to the builder or the macro, else the environment variable `TURUL_BACKEND`, else native. A named backend that is not in the build is an error. With none named, a build without native is an error. No other backend stands in: a fallback to "whatever is there" would change which backend a program runs on once another dependency turned native on. Runtimes in one process may be on different backends.

This covers native targets. On `wasm32` the only backend is `wasm`, the default there, and a browser's `main` cannot block: [ADR-014](./ADR-014-webassembly-backend.md) D5 and D6 decide selection and bootstrap.

**D4. Features.**

| Feature of the facade | Effect |
| --- | --- |
| `native` (default) | the native backend is available |
| `tokio` | the Tokio backend is available |
| `counters` | what the first-party native schedulers count (`turul-rt-native?/counters`: it does not by itself make native available) |

Features add to one another. Enabling one never changes which backend a runtime that names one, or that relies on the default, runs on; enabling `native` where it was absent turns an error into a start. The native and Tokio backends are dependencies of targets other than `wasm32`, so their features add nothing there; `turul-rt-wasm` is a dependency of `wasm32` builds with no feature (ADR-014 D5). The workspace declares the facade once, with `default-features = false` and `features = ["native"]`, so no member lists a feature for it. The facade is application-facing and is the one crate of this repository that enables a backend by default.

The rule that `turul-rt` never reaches Tokio becomes a rule about `turul-rt-core`. The facade reaches it only through `turul-rt-tokio`, under `tokio`. `CLAUDE.md`, ADR-001's criteria, `deny.toml` and `check-tokio.sh` change with the implementation.

**D5. Sockets, and how a transport consumes the runtime.** A transport must get sockets on the backend the application chose without naming one. Options:

| Option | For a transport | Cost |
| --- | --- | --- |
| A. The facade's concrete socket types, adapted to the transport's traits behind a feature of the transport | depends on the facade | a library on the facade, against D1 |
| **B. `Listener` and `Connect` traits in core, implemented by the facade and by any backend that chooses to** | generic over the traits; depends on core only | two traits and `futures-io` in the contract, to keep stable |
| C. Sockets from `RuntimeHandle` as trait objects | takes only a handle | dynamic dispatch on every read and write, with no measured need |

B is proposed, and approved, in this form:

```rust
pub trait Listener: MaybeSend + MaybeSync + 'static {
    type Io: AsyncRead + AsyncWrite + Unpin + MaybeSend + 'static;
    fn accept(&self) -> BoxFuture<'_, io::Result<(Self::Io, SocketAddr)>>;
    fn local_addr(&self) -> io::Result<SocketAddr>;
    fn runtime(&self) -> Option<RuntimeHandle> { None }
}

pub trait Connect: MaybeSend + MaybeSync + 'static {
    type Io: AsyncRead + AsyncWrite + Unpin + MaybeSend + 'static;
    fn connect(&self, host: &str, port: u16) -> BoxFuture<'static, io::Result<Self::Io>>;
    fn runtime(&self) -> Option<RuntimeHandle> { None }
}
```

The byte streams are `futures-io`'s. The traits are minimal, say nothing about a transport, and a backend need not implement them. `connect` takes a host and a port, not a URI, so that core does not depend on `http`; `turul-http` keeps its own `Connector`, which sees the scheme, and adapts a `Connect` with a named type. A blanket implementation over every `Connect` is not used: it would stop a type that is one from giving the transport a connector of its own. A future is boxed once for each accept or connect, not for each read or write; the facade's socket types add a static match to each I/O call.

The facade gives a `Net` that is `Clone + 'static`, implements `Connect` and binds listeners; it is `Send + Sync` except on `wasm32`, where a handle may hold a backend that is neither (`MaybeSend`, ADR-002 D7): `Net::current()` for the runtime the caller is running on, an error outside one, and `runtime.net()` for code holding a `Runtime`. `TcpListener::bind` and `TcpStream::connect` use the current one. The facade tells a handle's backend by its type: `RuntimeHandle::backend::<B>()` gives the backend behind a handle, and each backend crate answers `is_backend_of(handle)` for its own, private type. A backend the facade has no sockets for is an error. The application binds and passes the listener to the transport.

**A socket belongs to the runtime that made it, whoever polls it.** This holds between two runtimes of one backend too. `Net` carries its runtime's handle. Tokio's sockets must be created inside a task of their runtime, and a value without the handle could not tell two runtimes apart, so for Tokio a bind or connect is a task of that runtime: a scope, a spawn and a join, measured at 0.4 µs on an Apple M5 Max under load, against some 50 µs for a loopback connect. A shortcut for a caller already on the runtime was not taken: a handle can be entered on a thread whose Tokio context is another runtime's, where the shortcut would register the socket with that one. A native socket is registered with no runtime's reactor, so it is made where it is asked for (the same step would have cost 1.05 µs). Tokio also registers a socket returned by `accept` with the runtime that is polling, so its backend keeps the runtime it bound on and enters it to accept. A listener and a `Connect` report their runtime through `runtime()`, so a transport takes its tasks' runtime from what it was given, with no handle passed, nothing from `current()` and no process default, and refuses a handle that differs.

**After shutdown.** Once a runtime has shut down, `bind`, `connect`, `accept`, reads and writes on its sockets return errors, those already waiting included, whichever thread or runtime runs them, and it makes no more. `local_addr` and `peer_addr` of a socket that is still held keep answering. The backends differ on flush and close, which are not yet held to one rule: the native backend returns an error, and Tokio passes them to the operating system. Tokio does the rest by itself. The native backend notes the sockets made while its runtime is current, keeps a place to wake each waiting operation from, and wakes them all when the runtime shuts down: one atomic load for an operation that finds its socket ready, a waker registration for one that waits, and a lock when a socket is made and when an accept or a connect begins. A native socket made outside any runtime belongs to none.

**D6. Macros.** `#[turul_rt::main]` takes `backend = "..."`, `scheduler = "..."`, `driver = "..."`, `turn = "..."`, `admit_shared = bool`, `watch_period_us = n`, `summon = "..."`, `fresh_first = n`, `busy_events = n`, `busy_wake = bool`, `steal_half = bool`, `next_task_slot = "..."`, `next_task_newest = bool`, `max_dns_lookups = n`, `max_blocking_threads = n`, `max_waiting_blocking_jobs = n`, `blocking_idle_timeout_ms = n`, `blocking_shutdown_grace_ms = n`, `max_waiting_dns_lookups = n`, `max_reserved_tasks = n`, `tokio_event_interval = n`, `tokio_global_queue_interval = n`, `tokio_busy_events = n`, `tokio_eager_driver_handoff = bool`, `tokio_lifo_slot = bool`, `compute_workers = n`, `compute_lending = n`, `control_workers = n`, `profile = "..."`, `worker_threads = n` and `current_thread`, each optional, and `crate = <path>` for a dependency renamed in `Cargo.toml` (`::turul_rt` otherwise), and expands to that path's `Runtime::builder()` with those calls and `build`, then a hidden function of the facade, `__private::run`, which starts the body as the target allows. That is `block_on` everywhere but in a browser, where the body becomes a task of a runtime kept for the life of the page and `main` returns before it has run, so that it can return only `()` or a `Result<(), E>` (ADR-014 D6). A runtime that cannot be built panics with the reason. The function takes no parameters: `main` and every task carry their runtime's handle, so its sockets are to hand through `Net::current()`. `#[turul_rt::test]` keeps its meaning and arguments. Both are defined in `turul-rt-macros`, re-exported only by the facade, expand only to the facade's paths, take `crate =`, and set no process-wide state.

**D7. Scheduler configuration.** A scheduler belongs to its backend and is named to it; no backend is assumed to have another's. The builder takes a name (`scheduler`), and each backend with settings of its own has a typed setter: `native(native::Options)`, present with the `native` feature. A library sees none of this. A native setting an application may choose is reachable alike through `native::Options`, a method of the builder, an argument of `#[turul_rt::main]` and a `TURUL_RT_NATIVE_*` variable (the maintainer's direction, 2026-12-26).

The native backend's driver, turn, admission, yielded-task bound, the two `mio-few` settings, the busy-look bound and its wake, half stealing, the next-task slot and whether the newest takes it, and the two name-lookup limits can also be set by name, with `driver`, `turn`, `admit_shared`, `fresh_first`, `watch_period`, `summon`, `busy_events`, `busy_wake`, `steal_half`, `next_task_slot`, `next_task_newest`, `max_dns_lookups` and `max_waiting_dns_lookups`, so that `#[turul_rt::main]` can set them and a source file that does builds for every target. The names and the checks are the native backend's own.

A program tuned for one backend runs on the others, WebAssembly included, so a runtime passes over what belongs to another backend, a profile excepted:

| Setting of the native backend | On native | On another backend |
| --- | --- | --- |
| Scheduler, driver, turn, admission, yielded-task bound, watcher period, second wake-up, busy-look bound and wake, half stealing, lookup limits, by name or in `native::Options` | an error if it is not known, cannot apply, or is set both by name and in `native::Options` | ignored and not checked, so a misspelt name passes |
| Profile named in code, by name or in `native::Options` | the same | an error whatever the name, whether or not native is in the build, and also where `TURUL_BACKEND` chose the backend |
| `TURUL_RT_NATIVE_*` variables | read for what code leaves unset (D11) | not read |

`worker_threads` and `current_thread` are no backend's own: asking for both is an error everywhere, and WebAssembly refuses any worker threads (ADR-014 D6a).

A profile (ADR-009 D12) is named with `profile`, on the builder or `#[turul_rt::main]`, in `native::Options`, or by `TURUL_RT_NATIVE_PROFILE`. One named in code is refused on another backend because an application that asks for a workload's settings must not silently run without them; one that names none is unaffected. Which profile a framework would choose for its applications, and how it would say so, is decided with that framework's migration; no mechanism for it exists, and until then an application names it. What a named profile gives a consumer who sets nothing else is compared with Tokio's defaults apart from the other comparisons (ADR-001, Confirmation). On native the two ways of naming it differ:

| | Named in code | Named by the variable |
| --- | --- | --- |
| A setting made in code | overrides it | overrides it |
| The variable of a setting | is not read, whatever it holds | overrides it |
| A runtime without worker threads | is an error | passes over it |
| A name native does not know | is an error | is an error, unless code names a profile |

Either way, what a profile says that no longer fits what code or a variable chose is passed over without an error: its turn, admission and driver on the `reference` scheduler, its admission where tasks belong to workers, its yielded-task bound on any scheduler but `worker-local-handoff`, its second wake-up, watcher period and wake-up after a full busy look on a driver other than `mio-few` or `mio-few-share`, its bound on a busy look on a driver that is not a `mio` one, and its driver off Unix.

What an application configures comes in independent parts: the backend; current-thread or multi-thread execution and the worker count; and what belongs to the backend. For the native backend that is the scheduler, the reactor (its driver) and the scheduler's own policies, such as how long a worker's turn is, whether a yield admits a task of the shared queue, and the watcher period and second wake-up of `mio-few` and `mio-few-share` (ADR-009 D7). All of them are in `native::Options` and are experimental. A backend offers only what it can do: a WebAssembly backend runs on its host's event loop, timers and networking, and has no reactor or driver to choose. What is left unset has a default (ADR-009 D10), so an application that sets nothing gets a working runtime.

**D8. Where a backend is still named.** `Runtime::counts()` and `Runtime::wake_ups()` pass a scheduler's figures through. They exist in every build, empty or `None` where nothing is counted, are hidden from the documentation and are in no prelude. `Runtime::settings()`, hidden in the same way, gives what the runtime runs with as names and values: the backend, the workers and the backend's own settings after precedence, a setting passed over shown as not in force. It is for the evidence of a measurement (ADR-001, Confirmation), and its names and values may change. Two kinds of code name a backend, and only these: a harness that measures a backend's internals (`turul-rt`'s contract harness, which selects by feature so that each measured build holds one backend), and a test or example of one backend's own facility (`examples/paused-clock-test`, for Tokio's paused clock).

**D9. Adding a backend or a policy.** A backend is a crate on core, a feature or a target condition, one table entry in the facade, and its arm in the socket types. A backend outside the facade's list still implements `Backend` and hands out a `RuntimeHandle` from its own runtime type; the facade does not select it, and there is no registry. A policy is internal to its backend.

**D10. The A2A and MCP frameworks.** Their library crates depend on core and take a `RuntimeHandle`; they carry no backend features. Native reaches their users as the default of the facade, which an application depends on in order to start. This replaces the `rt-native` default feature that ADR-001 gives the framework crates, and needs the maintainer's yes (below). Nothing is ported, and ADR-001's gate still decides when.

**D11. Builders, here and in `turul-http`.** `Type::builder()` gives a builder whose consuming setters are named for what they set, with no `with_` or `set_` prefix; `build()` does everything that can fail and returns a `Result`; an unset setting has a documented default; a setting that does not apply to the backend or runtime in use is an error, except one that belongs to another backend, which is ignored unless it is a profile (D7). For each native setting the first of these that says anything decides: code that sets it, the profile named in code, its variable, the profile that `TURUL_RT_NATIVE_PROFILE` names, the default. A profile named in code is complete, so no variable then changes the runtime. Code comes first: the facade reads the backend's name from the environment only when code names none, and the native backend reads its variables, which the documentation of `native::Options` lists, only for what code leaves unset. A setting made in code that cannot apply is an error, and so are variables that cannot apply together. A variable is for every runtime of a process, so it is passed over where code chose a scheduler or driver it does not fit and, if it concerns worker threads, by a runtime that has none. `max_reserved_tasks` (ADR-002 D11) belongs to no backend: the builder's method and the attribute's argument come before the variable `TURUL_MAX_RESERVED_TASKS`, unset is no limit, and a value that is not a whole number of at least one fails the build. The Tokio backend's settings are set alike: `turul_rt_tokio::Options`, the builder's `tokio_event_interval`, `tokio_global_queue_interval`, `tokio_busy_events`, `tokio_eager_driver_handoff` and `tokio_lifo_slot`, the attribute's arguments of those names, and `TURUL_RT_TOKIO_EVENT_INTERVAL`, `TURUL_RT_TOKIO_GLOBAL_QUEUE_INTERVAL`, `TURUL_RT_TOKIO_BUSY_EVENTS`, `TURUL_RT_TOKIO_EAGER_DRIVER_HANDOFF` and `TURUL_RT_TOKIO_DISABLE_LIFO_SLOT`. Code decides over a variable, and every build reads the variables, as it reads native's. A setting left unset is tokio's own default.

**Facilities of one backend** (2026-12-29). `turul_rt_tokio::block_in_place(job)` runs a blocking job where the caller is and has another thread take over the calling worker's other work. It is Tokio's own facility, in the backend's crate and no part of the portable contract: the facade and core have no such call, and applications and frameworks stay backend-independent with `spawn_blocking` and task classes. On a current-thread runtime and outside a runtime the job runs where it is. The calling task runs nothing else until the job returns, so cancellation and deadlines of that task wait; shutdown cannot interrupt the job; the jobs are not counted against the blocking limits and none is refused; it panics in a `LocalSet`, as Tokio's does. WebAssembly has no Tokio backend.

A portable form is not adopted. It would need the native executor to hand a running worker's identity, its queue, next-task slot and turn at the reactor, to a spare thread and to take it back or retire it afterwards, with a bound on spare threads, a rule for shutdown while a worker is handed on, a meaning on a current-thread runtime, and `Unsupported` on WebAssembly. Nothing here has prototyped that, so its cost and safety are unknown. It comes back for review if the corrected comparisons show that handing on beats `Cpu` workers and `spawn_blocking` on a load that matters.

**D12. Publication.** Proposed; nothing is published. Six crates are publishable: `turul-rt-macros`, `turul-rt-executor`, `turul-rt-core`, `turul-rt-tokio`, `turul-rt-native` and `turul-rt`, in that order of publishing, with one shared version until 1.0. Fixtures, examples and harnesses are never published. The executor stays a crate while core's API names its type. No published crate depends on the facade, so the workspace declares it for development use without a version. `scripts/check-package.sh` verifies it: the packages are tested beside each other only, and an application is built on their public API, native only, Tokio only and both. `turul-rt-wasm` (ADR-014) makes seven, after `turul-rt-core` and before `turul-rt`; on wasm its place in the facade and startup are ADR-014 D5 and D6.

Core has to name a concrete executor: a spawn allocates once because the handle passes the future, by its own type, to the executor that allocates the task, and `dyn Backend` cannot take any future type. So `turul-rt-executor` cannot be a module of native, which depends on core, and `reference_executor` ties core's versions to `async-executor`'s. The way out, core allocating with `async-task` and handing each runnable to the backend, adds an unmeasured virtual call to every schedule and cannot serve `async-executor`. It is revisited when ADR-009 D10 picks a default; until then the `executor` and `reference-executor` features are unstable and for backend authors.

Proposed for when publication is near, none of it decided or built:

- Requirements between the six become exact (`=x.y.z`) from 0.1, so that a mixed set cannot resolve.
- A tag builds the release: the gates on that commit, a check that tag, version and changelog agree, then `cargo publish --workspace` through trusted publishing. Each crate's first release needs a token by hand.
- `turul-http` publishes after these. At the first published 0.1.0 its path dependencies and the two pins (`ci/turul-http.rev` here, `ci/turul-rt.rev` there) give way to version requirements, and a separate CI job builds both `main` branches together. The pins stay until then.
- On 2026-12-19 four of the six names were unclaimed on crates.io ([evidence](../plans/adr-001-evidence.md)); `turul-rt-core` and `turul-rt-executor` have not been checked.

The crates and their dependencies are drawn in [`docs/architecture.md`](../architecture.md).

**D13. Workload guides** (decided 2026-12-28). [`docs/workloads/`](../workloads/README.md) is the developer's way in by workload: an overview with a selection matrix, and a guide each for the general default, `io-responsive`, `mixed-compute`, streaming, overload and cancellation. The configuration reference stays the facade's README; a guide links to it and does not repeat its table. A guide says which of what it describes is experimental and what has not been measured or was found worse, and gives no figure a report owns. Its Rust code is compiled and run, and each command it shows that sets a variable is run as written, so a guide cannot describe a setting that does not work.

### Functions on the current runtime

The facade offers `spawn`, `sleep`, `sleep_until`, `timeout` and `spawn_blocking` as functions, in its root and its prelude, so that application code need not fetch a handle for everyday work. Each does what the method of the same name on `RuntimeHandle::current()` does and adds no task, allocation or wrapper. `spawn`, `sleep`, `sleep_until` and `spawn_blocking` take the runtime at the call; `timeout` takes it when first polled, as the method reads the clock then. Outside a runtime they panic as `RuntimeHandle::current()` does. With several runtimes, the current one is used: the one whose task or `block_on` is running, not the one that made the future. The contract crate has no such functions: a library holds a handle or a scope, which says whose work it is. A task spawned by `spawn` belongs to no scope, and a time limit on its handle stops the waiting, not the task.

## Consequences

- Applications use one crate and one prelude. Examples are ordinary applications of it.
- A rename: every `turul-rt` dependency of a library or backend becomes `turul-rt-core`. Nothing is published, so there is no compatibility crate or alias; the old name keeps working for applications because the facade re-exports core.
- `turul-http` moves in step: core for its libraries, the facade for its examples and harnesses, and its backend features, socket modules and connectors are removed. The two repositories' CI pins move together.
- The contract gains `futures-io` and two traits.
- The facade forwards the features an application needs, which must be kept in step with the backends.
- The facade's default is native, while the frameworks' development default stays Tokio until ADR-001's gate passes. An application that depends on the facade today gets native unless it says otherwise.
- That native runtime schedules on a first-party scheduler by default (ADR-009 D10). The reference executor, which has a known shutdown fault (ADR-006 D6), runs only when it is named.
- `turul-http`'s current figures on the facade's socket types, at 1,000 clients with a plain hyper control, are in its `docs/plans/park-review.md`.
- **Compile time**, measured once the crates existed: a program depending on one entry crate, clean debug build, three runs, on an Apple M5 Max under load (so the times are rough). Core alone: 1.8 to 2.7 s, 17 packages. The facade with native: 2.2 to 2.7 s, 37. With Tokio only: 2.1 s, 24. With both: 2.3 to 3.4 s, 41. Libraries, on core, gain only `futures-io`.
- **Runtime overhead.** A spawn through the facade's handle is the backend's own: the handle is the same value. A socket call adds a static match. A Tokio bind or connect adds the 0.4 µs of D5; transport throughput through the facade's sockets is measured by `turul-http` (its `docs/plans/park-review.md`).

## Confirmation

| Row | Claim | Evidence required | State |
| --- | --- | --- | --- |
| C1 | No library or backend has a normal dependency on the facade | a gate over `cargo tree` | met: `check-independence.sh` over core, both backends, the executor and fixtures |
| C2 | Core has no backend; Tokio enters only through its backend | `check-tokio.sh`, `check-independence.sh` | met |
| C3 | The facade builds, lints and tests with no backend, each one, and all of them | a feature matrix in the gates | met: `run-examples.sh` |
| C4 | The selection rule holds for any set of backends, including one that does not exist | a unit test of the rule as a pure function | met |
| C5 | A named absent backend or scheduler fails, and so does an unnamed build without native; the failure is the stated one, not another | tests that match the message | met |
| C6 | Runtimes of different backends run in one process, each task seeing its own, on the backend asked for | a test that checks the backend's name and the current handle | met |
| C7 | Both preludes are the same under every feature set | neither holds a `#[cfg]`, and a probe that names every item compiles under each | met: `check-independence.sh`; the crates compile under each set |
| C8 | The macro's arguments, that it sets no process default, sockets on the current runtime and only there, return types and rejected forms | tests and `trybuild` cases | met: tests and `trybuild` cases |
| C9 | Examples and binaries name no backend and select nothing, but for the two cases of D8 | a gate that searches them | met: `check-independence.sh` over `examples/` |
| C10 | A socket stays on the runtime that made it, with two runtimes of one backend, including one that accepted for the other; listeners and connectors report the maker | tests on each backend, failing first on tokio | met: facade and tokio backend tests, each failing without its mechanism |
| C11 | `turul-http`'s libraries have only core in their graph | that repository's gates | met: `turul-http` `check-independence.sh`, at `82fd78a` |
| C12 | Safe Rust in every new crate and macro | `check-lints.sh` | met |
| C13 | The macros work when the dependency is renamed | a fixture crate that renames it | met: `run-examples.sh` builds a crate that renames the dependency |
| C14 | Adding a backend's feature leaves the selection of an unnamed and of a named runtime unchanged | the feature matrix of C3 | met: the unnamed runtime is checked in every set of the matrix |
| C15 | The workload guides' Rust code compiles and runs, and their commands that set a variable run as written | the documentation tests of `examples/workload-guides`, and `run-examples.sh` | met |
| C16 | A runtime says what it runs with, after precedence and with what was passed over not in force | `turul-rt`'s `settings` tests; a test of `turul-rt-native` for a passed-over variable | met |

## Decided by the maintainer, 2026-12-22

1. The socket traits go in core, minimal, independent of any transport, and optional for a backend (D5).
2. The frameworks' libraries carry no backend features; their applications get native from the facade (D10).
3. The facade defaults to native now. The performance and correctness gates for moving a framework's default stand, and the reference executor's shutdown fault stays a priority.

Implementation is approved, and the decision was accepted on 2026-12-25.

## Revision log

| Date | Change |
| --- | --- |
| 2026-12-29 | D5: the facade sets TCP keepalive, and a user timeout on opened connections, by default; `Net::with_tcp` changes them. Core's traits are unchanged. The maintainer's approval. |
| 2026-12-25 | Accepted by the maintainer, once hosted CI passed on the two configuration fixes. |
| 2026-12-26 | D6, D7: every native setting is reachable by options, builder, attribute and variable; the watcher period and second wake-up apply to `mio-few-share` as to `mio-few`, and the wake-up after a bounded look is refused on other drivers. The maintainer's direction. |
| 2026-12-25 | D7: a profile's yielded-task bound is passed over where the scheduler has none. The native backend now does that, and refuses the variables of `mio-few` beside a variable that names the `reference` scheduler, as D11 says. |
| 2026-12-24 | D1, D9: the wasm backend, and native's dependency on the executor. |
| 2026-12-24 | D4, D7, D11: the native backend's settings are typed builder options, code comes before variables, and combinations that cannot apply are refused; the `candidates` feature is gone. The maintainer's approval. |
| 2026-12-24 | D2: the builder takes the native backend's settings. D11: every setting that cannot apply is now refused. |
| 2026-12-24 | D3, D4: selection on `wasm32` is ADR-014's, and the backend dependencies are gated by target. |
| 2026-12-24 | D11: the native settings that are ignored; D12: the WebAssembly crate. |
| 2026-12-23 | D12: why the executor is a crate, and what is proposed for the first release, moved here from the publication review. |
| 2026-12-23 | Shutdown guarantee for sockets narrowed to the operations held to it; experimental environment variables stated; stale evidence corrected; diagram linked. |
| 2026-12-22 | Proposed, before implementation. Reviewed by a separate pass and by the `turul-http` session: the socket traits written out, `Net` carrying its runtime, `wasm32` left to `turul-rt-wasm`, the tokio rules moved to core, and the frameworks' features stated. |
| 2026-12-22 | Approved for implementation with amendments: a named connector adapter in place of a blanket implementation; a socket stays on its runtime and a listener reports it; `crate =` on the macros and no process-wide state; shared builder conventions. |
| 2026-12-22 | D5: `Listener` and `Connect` both report their runtime. A single `Network` trait, proposed by `turul-http` and then withdrawn by it, was not taken. |
| 2026-12-22 | D5, D6: `main` takes no parameter. A `Net` argument was proposed on the ground that a current one would be empty in spawned tasks, which is wrong, since each task carries its handle. `Net::current()`, `TcpListener::bind` and `TcpStream::connect` use the current runtime, told apart by `Backend::name`. |
| 2026-12-22 | Implemented; the confirmation table records what is checked. A review found the facade ownership test passing without its mechanism, the `test` attribute hiding caller names, and the facade README sample stale; fixed. |
| 2026-12-22 | D5: the backend is told by type, replacing a name compared as a string; sockets of a shut-down runtime fail on both backends. |
| 2026-12-22 | D12: the publishable set, its order and version, after a packaging trial. |
| 2026-12-23 | D7: the independent parts an application configures, and that experimental options stay until the Linux validation; D11: the two variables for a worker's turns and yielding tasks. |
| 2026-12-23 | D11: Tokio tuning settings behind a measurement-only feature, approved by the maintainer. |
| 2026-12-24 | D6, D7: the builder and `#[turul_rt::main]` take the native driver, turn and admission by name, checked by the native backend. |
| 2026-12-24 | D2: `TcpListener` and `TcpStream` are in the facade's prelude. |
| 2026-12-24 | D2, D6, D7: the watcher period and second wake-up of `mio-few` can be set by name, in the builder and the macro. |
| 2026-12-24 | D7, D11: a backend ignores the settings that belong to another, the scheduler included. The maintainer's decision. |
| 2026-12-24 | D2, D6, D7: the second wake-up of `mio-few` is a choice of `never`, `several` or `any` (`summon`). |
| 2026-12-25 | D2, D6, D7: `fresh_first` is set by name like the other native settings. |
| 2026-12-25 | D2, D6, D7, D11: how a profile is named, what overrides it, and that one named in code on another backend is an error. The maintainer's decision. |
| 2026-12-25 | After an acceptance review: D5, `Net` is `Send + Sync` except on `wasm32`; D6, what the macro runs the body with; D7, which settings another backend ignores or refuses, and how a profile named in code differs from one named by the variable; D11 no longer lists some of the native variables as if they were all. No change of behaviour. |
| 2026-12-26 | D7: states which native settings are set in code only through `native::Options`; D11: the Tokio backend's variables. |
- 2026-12-26: D6 and D11: the Tokio backend's settings can be set in code, by the attribute and by variable, as native's can; asked for by the maintainer.
| 2026-12-26 | D6: `compute_workers`, set as the other native settings are. |
| 2026-12-27 | D6: `compute_lending` and `control_workers`, set as the other native settings are. |
| 2026-12-27 | D11 precedence and validation apply to every class setting; capability reporting is `RuntimeHandle::schedules` (ADR-002 D9). |
| 2026-12-27 | D2's list of builder methods is brought up to date with D6; no behaviour changes. |
| 2026-12-27 | D2, D6, D11: `max_reserved_tasks` by builder, attribute and `TURUL_MAX_RESERVED_TASKS`, for every backend. The maintainer's approval. |
| 2026-12-28 | D7: the parts of a profile now passed over include its bound on a busy look and the wake-up after a full one, which profiles say since ADR-009 D12's amendment. |
| 2026-12-28 | D13 and C15: developer guides by workload, their code and commands run by the gates. The maintainer's request. |
| 2026-12-28 | D6: `max_blocking_threads` and `max_waiting_blocking_jobs`, by builder, attribute, `native::Options` and variable, for every backend with threads, with `blocking_idle_timeout`, `blocking_shutdown_grace` and `Runtime::shutdown_timeout` (ADR-002 D12). Limits named in `native::Options` are complete, and no variable changes them. |
| 2026-12-28 | D4, D6 and D7: `next_task_slot` and `next_task_newest`, native settings reachable by builder, attribute, `native::Options` and variable (ADR-009 D13). |
| 2026-12-28 | D7: a framework's choice of profile is left to its migration; what a named profile gives is compared apart. No change of behaviour. |
| 2026-12-28 | D8: `Runtime::settings()`, what a runtime runs with, for the evidence of a measurement. |
| 2026-12-29 | D11: Tokio's variables are read by every build and the `tuning` feature is gone; `turul_rt_tokio::block_in_place`, a facility of that backend only, and no portable form (both approved by the maintainer) |
| 2026-12-29 | The facade's `Net::listener()` sets one listener's backlog (ADR-006 D5a); `Net::bind` keeps its form and takes the default of 1024. A per-listener setting, so it has no attribute or variable |
| 2026-12-31 | `spawn`, `sleep`, `sleep_until`, `timeout` and `spawn_blocking` as functions of the facade on the current runtime (maintainer approved). |
