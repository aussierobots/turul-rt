# ADR-001: Shared runtime, transport and durable-execution foundations

| Field | Value |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-19 |
| Deciders | Nick (maintainer of turul-a2a and turul-mcp-framework) |
| Repository | `aussierobots/turul-rt`, `docs/adr/ADR-001-shared-runtime-transport-durable-execution.md` (numbering and naming as in turul-a2a and turul-mcp-framework) |
| Scope | turul-a2a 0.2 → 0.3; turul-mcp-framework 0.4 → 0.5; turul-jwt-validator 0.3 → 0.4; new `turul-rt*`, `turul-http`, `turul-sse`, `turul-task`, `turul-lambda-runtime`, `turul-aws` crates |
| Related | A2A ADR-012 (cancellation), ADR-013 (Lambda push delivery), ADR-029 (executor leases), ADR-033 (client wasm32); MCP ADR-017 (task executor), ADR-028 (extensions), ADR-035 (Lambda builder), ADR-040 (client wasm32), ADR-041 (stateless 2026 build) |
| Follow-on ADRs | ADR-002 to ADR-012 in this repository, listed under Open questions |
| Supporting material | [ADR-001 impact](../plans/adr-001-impact.md) (public API changes, migration inventory, dependency audit) and [ADR-001 evidence](../plans/adr-001-evidence.md) (baseline facts, sources, review disposition) |

## Context and problem statement

turul-a2a and turul-mcp-framework each call tokio directly, expose tokio types in their public APIs, and duplicate the same edge code: HTTP serving, SSE, the Lambda runtime loop and AWS access. Both clients already build for wasm32 (A2A ADR-033, MCP ADR-040), but neither server can, and neither framework can run without a tokio runtime.

MCP targets the 2026-07-28 specification, the framework’s default build. Its Streamable HTTP transport (POST requests answered with JSON or with an SSE stream; SSE is the framing of a streamed response, not a transport) has no protocol sessions, no `initialize`, no standalone GET stream and no resumption: each request stands alone, state that spans requests travels in explicit identifiers (multi-round-trip `requestState`, task ids), and change notifications ride a `subscriptions/listen` response stream (MCP ADR-041). Long-running work uses the tasks extension (`io.modelcontextprotocol/tasks`, SEP-2663): a tool call returns a task handle, a worker runs it, and the client polls `tasks/get`, answers input requests with `tasks/update` and can `tasks/cancel`. The stateful 2025-11-25 lane remains an opt-in feature and is not a requirement for this architecture.

Stateless protocol requests do not mean stateless applications. They mean application state does not live in the HTTP connection or the server instance that handles a request: A2A and MCP tasks, their results and their cancellation state still have to be stored, dispatched and recovered, on every host.

The problem: how should both frameworks execute async work, exchange HTTP messages and adapt to their hosts, so that tokio is optional, an own runtime tuned for A2A and MCP workloads is possible, and servers and clients run on native, Lambda and wasm32 hosts from one codebase?

## Decision drivers

1. **Tokio optional**, as three separately tested guarantees:
   - *Public API independence*: no turul public interface exposes a tokio type.
   - *Runtime independence* (required without the facade's `tokio` feature): no crate in the resolved production graph enables tokio’s `rt`, `time`, `net`, `process`, `fs` or `io-util` features, so no tokio executor or reactor can exist.
   - *Dependency restriction*: tokio may appear only through allowlisted crates and only with its `sync` feature (Dependency policy states the rule and its one allowance). `turul-rt-core` and `turul-rt-native` themselves have no tokio dependency at all.
2. **Speed on A2A and MCP workloads**: many short JSON-RPC requests, SSE response streams, Lambda cold starts, and long-running agent executors and MCP tasks. Responsiveness of cancellation, status and health requests under heavy user load counts as much as throughput.
3. **wasm32 servers and clients.** “Server” is defined at three levels: (a) protocol logic compiles and runs; (b) the host delivers requests to a handler; (c) the module listens on a network socket. Workers and wasi:http hosts support (a) and (b); browsers support (a) and (b) only through a host bridge (MessagePort, service worker or relay); none support (c).
4. **Stateless-first MCP.** The 2026-07-28 stateless protocol and the tasks extension are the target on every host. The 2025-11-25 stateful lane is kept working but not ported: it stays available only with `rt-tokio` on native and Lambda, maintained while interoperability with 2025-only peers requires it.
5. **Durable work survives its host.** Accepted A2A tasks and MCP tasks must be dispatched reliably, owned by exactly one effective worker, recoverable after a crash and cancellable across processes, on hosts where a request cannot keep work alive.
6. **Edge code written once** for both frameworks: HTTP, SSE, Lambda runtime, AWS access, durable execution.
7. **Isolation**: user tools and executors must not be able to stall protocol infrastructure (cancellation, SSE keep-alives, health checks).
8. **Small, stable public surface** that both frameworks can depend on without lockstep churn.
9. **Reuse mature components** for HTTP parsing, TLS and cryptography; own only what gives an architectural or measured advantage.

## Considered options

| Option | Tokio optional | Speed headroom | wasm servers | Edge code shared | Cost |
| --- | --- | --- | --- | --- | --- |
| 1. Status quo: tokio throughout | No | Tokio’s | No | No | None |
| 2. Thin facade over tokio, plus a wasm backend | Runtime-free only on wasm | Tokio’s | Yes, with host adapters | Yes | Low |
| 3. Adopt smol (async-executor, async-io) as the native runtime | Yes | smol’s; little room to tune | Yes, with host adapters | Yes | Medium |
| **4. Layered portable architecture: runtime contract, HTTP contract and host adapters, with tokio, wasm and own native backends** | Yes | Own scheduler, gated by benchmarks | Yes | Yes | High |
| 5. Option 4 with a generic `R: Runtime` parameter instead of handles | Yes | Best (static dispatch) | Yes | Yes | High, plus a type parameter on every public server, context, storage and macro type |

Option 2 meets drivers 3, 4 and 6 cheaply but fails driver 1 on native and gives no headroom for driver 2. Option 3 meets driver 1 but ties the frameworks to another general-purpose runtime they cannot tune. Option 5’s static dispatch is not worth its ergonomic cost: the dispatch boundary is one virtual call per spawn or sleep.

## Decision outcome

Chosen option: **4, a layered portable architecture**, because it is the only option that meets all seven drivers, and it lets the expensive part (an own scheduler) be built last and gated by measurement. It is delivered in two separable milestones: first a tokio-free reference native backend built from mature components, then an optimised turul scheduler behind the same contract.

The decision consists of:

1. **Four foundations, kept separate**: `turul-rt` (how futures run in one process), `turul-http` (how HTTP messages and streams are exchanged), `turul-task` (how accepted work survives processes, invocations and hosts), and host capabilities (what a host can do). A backend never has to emulate a capability its host lacks, and an application that needs no durable work never pulls in `turul-task`.
2. **Instance-based runtime handles** with a process default as convenience; the handle travels with each task.
3. **Explicit lifetimes**: application, service, request, subscription and durable task. Ending one never silently ends a longer one.
4. **Owned public sync and cancellation types**, implemented first over mature runtime-neutral crates. `turul_rt::CancellationToken` is the local, in-process end of a distributed cancellation that `turul-task` defines.
5. **Explicit time model**: monotonic and wall clocks through the handle, manual virtual time first.
6. **Execution classes** with weighted, not strict, priority: protocol control, async user work, blocking, CPU-intensive and durable work.
7. **One request-handler contract** for all server hosts; hyper only on native.
8. **A shared durable-execution contract** (`turul-task`): acceptance, reliable dispatch, claims with fenced leases, recovery, distributed cancellation and authorisation, mapped by each framework to its own protocol states.
9. **Execution profiles** per framework, checked structurally at compile time and environmentally at start-up; MCP profiles are built on the stateless 2026-07-28 protocol.
10. **Dependency policy** with CI-enforced tokio criteria; the MCP 2025-11-25 lane implies `rt-tokio` and is not migrated.
11. **`MaybeSend` bounds** on user-implemented traits: `Send` on native, absent on wasm32.
12. **Tokio retained as an optional backend** for tokio-bound integrations (tonic, sqlx on tokio, the MCP 2025-11-25 lane, user code).

## What is built

This record describes more than exists. On 2027-01-02:

| Described here | State |
| --- | --- |
| Handles, tasks, scopes, cancellation, bounded `mpsc`, clocks, socket traits, the facade | built (ADR-002, ADR-013) |
| Native, Tokio and WebAssembly backends | built (ADR-006, ADR-009, ADR-014) |
| HTTP/1.1 server and client with TLS, `wasi:http` both ways, browser `fetch`, SSE | built, in the `turul-http` repository |
| `TaskClass`, compute and `Control` workers (experimental), `shutdown_timeout`, `spawn_blocking` | built (ADR-002 D9, D12) |
| Stuck-worker monitor, `spawn_local`, the cooperative budget | not built (ADR-002 D9, D10) |
| `Interval`, virtual time that is backend-independent or advances itself, the other synchronisation primitives | not built |
| `HostCapabilities`, the frameworks' execution profiles, start-up validation | not built |
| `spawn`, `sleep`, `timeout` and `spawn_blocking` on the current runtime | built in the facade (ADR-013) |
| `AbortHandle` | not built |
| `turul-task`, `turul-lambda-runtime`, `turul-aws`, the Workers and browser-bridge adapters | not built, and no crate |
| Tracing, `RuntimeMetrics`, signal handling, stdio | not built |
| Native as the A2A and MCP default | not reached: no released framework uses these crates, and the gate under Confirmation decides |
| Public-API report, `cargo-semver-checks` | not run |

## Settled and open

Written 2027-01-02 for the maintainer's later review; the status stays Proposed. *Settled* is built and relied on, and could be accepted as it stands. *Open* is not built, not shown or not answered.

| Decision above | Settled | Open |
| --- | --- | --- |
| 1 Four foundations | kept separate: runtime here, HTTP and SSE in `turul-http` | durable execution and host capabilities are not built |
| 2 Runtime handles, 4 own sync and cancellation types, 11 `MaybeSend` | built (ADR-002) | the other synchronisation primitives |
| 3 Lifetimes | scopes and cancellation; a task's handle reports its end | no scope can be awaited; subscription and durable lifetimes are the frameworks' and `turul-task`'s |
| 5 Time model | clocks through the handle | `Interval`, virtual time that advances itself |
| 6 Execution classes | the class names; scheduling knows no protocol (ADR-002 D9) | whether class-aware scheduling or weights become a default |
| 7 One request-handler contract | built in `turul-http`, under its ADRs | client gaps ([migration plan](../plans/framework-migration.md)) |
| 8 Durable execution, 9 execution profiles | nothing | all of both |
| 10 Dependency policy | tokio kept out of the runtime graphs, checked in CI | public APIs are checked by hand only |
| 12 Tokio optional | built (ADR-013) | |
| Admission limits | the runtime's places (ADR-002 D11) | the other limits, proposed below |
| Confirmation | three comparisons and their thresholds | qualification is not met |

## Architecture overview

```mermaid
flowchart TB
  FW["turul-a2a and turul-mcp-framework<br/>servers and clients"]
  RT["turul-rt<br/>tasks, scopes, classes<br/>clocks, sync, cancellation"]
  HT["turul-http + turul-sse<br/>Handler, HttpClient<br/>streaming bodies, SSE"]
  TK["turul-task<br/>accept and dispatch<br/>claims, fenced leases<br/>durable cancellation"]
  HC["Host capabilities<br/>profile per framework<br/>checked at build and start-up"]
  FW --> RT & HT & TK & HC
  subgraph Hosts["Backends and host adapters, one per host"]
    N["Native server: turul-rt-native (intended default), hyper 1, rustls"]
    T["Tokio (optional): turul-rt-tokio"]
    L["AWS Lambda: turul-lambda-runtime, turul-aws, SQS dispatcher"]
    W["Cloudflare Workers: turul-rt-wasm, Workers Queues"]
    S["wasi:http hosts: turul-rt-wasm (wasip2)"]
    B["Browser and Node: turul-rt-wasm, host bridge"]
  end
  RT & HT & TK & HC --> Hosts
```

Frameworks depend only on the four foundations. Each host supplies one backend or adapter, its capabilities decide which execution profile a framework may run there, and `turul-task` decides how work that outlives a request is carried across processes.

| Crate | Layer | Contents |
| --- | --- | --- |
| `turul-rt-core` | Runtime contract | Handles, scopes, execution classes, time, sync, cancellation, socket traits, `HostCapabilities`; no tokio dependency |
| `turul-rt` (+ `turul-rt-macros`) | Application facade | The contract re-exported, `Runtime::builder()`, `main` and test attributes, sockets and the choice of backend (ADR-013) |
| `turul-rt-native` | Backend | Reference backend (M3), turul scheduler (M7), sockets, DNS, stdio; no tokio dependency |
| `turul-rt-tokio` | Backend, optional | Adapter over tokio for tokio-bound integrations |
| `turul-rt-wasm` | Backend | wasm32-unknown-unknown (wasm-bindgen, JS timers) and wasm32-wasip2 (`wasi:io/poll`) |
| `turul-http` | Transport contract and adapters | `Handler`, `HttpClient`, `Body`; native (hyper 1, rustls), fetch, Workers and wasi:http adapters as modules |
| `turul-sse` | Transport | SSE encoder and io-free decoder |
| `turul-task` | Durable execution | `TaskStore`, `TaskDispatcher`, `TaskWorker`, `TaskEventSource`, `TaskAuthorizer`; in-process dispatcher; conformance suite |
| `turul-lambda-runtime` | Host adapter | Lambda Runtime API loop, response streaming, invocation scopes |
| `turul-aws` | Integration | AWS SDK `HttpClient` and `AsyncSleep` on `turul-rt`, or minimal own clients; SQS and Lambda dispatchers for `turul-task` |

The table is the design; a crate is created with its first implementation (`CLAUDE.md`, Crates), so `turul-task`, `turul-aws` and `turul-lambda-runtime` have no crate yet; `turul-rt-wasm` is built and is the facade's backend on `wasm32` (ADR-014). Which repository holds durable execution and the AWS and Lambda adapters is decided again when their implementation begins. What is published, and in what order, is in ADR-013.

Adapters start as modules of `turul-http` and become crates only when their dependencies or release cadence require it. Framework libraries carry no backend features; an application makes a backend available through the facade (ADR-013 D10).

**Runtime defaults.** Turul Native is meant to be the runtime an application gets without asking. Five different things are called a default, and they are kept apart:

| Default | What it is |
| --- | --- |
| The `turul-rt` facade | Native, now. An application that names no backend runs on native. |
| Shared infrastructure and protocol libraries (this repository, `turul-http`, the protocol and type crates) | None. They are backend-independent and enable no backend. |
| Intended default of the application-facing A2A and MCP crates | Native, through the facade's default, on native targets, once the benchmark gate under Verification strategy passes for that framework, correctness included. Tokio stays optional and fully supported: an application that wants it makes it available and chooses it at bootstrap (ADR-013). |
| Current development default of those crates | Tokio. No production default switches until the gate passes; experimental integration does not wait for it. |
| Scheduler inside the native backend | `worker-local-handoff` on the first-party executor, for development; the others, the reference on `async-executor` among them, stay selectable (ADR-009 D10). The released reference loses a task woken during shutdown ([smol-rs/async-executor#167](https://github.com/smol-rs/async-executor/issues/167)) and is not eligible as the final default (ADR-009 D10). Which backend an application uses does not depend on this choice. |

## Backends and their selection

The design is for any number of backends and, within a backend, any number of scheduling policies; Tokio, native and `wasm` are the backends that exist. Which backend runs is a choice of the application, made for each runtime at bootstrap; a scheduling policy is configuration of its backend; transports are composed by the application. Cargo features make backends available and never choose one, and public preludes name no backend. [ADR-013](ADR-013-runtime-facade-and-bootstrap.md) governs: it makes `turul-rt` the application facade over `turul-rt-core`, and changes the crate table and the dependency directions above.

## Runtime contract

A `RuntimeHandle` is the unit of runtime ownership. Framework objects take one at construction; the free functions (`turul_rt::spawn`, `sleep`, ...) are a facade over the current handle.

### Handles and task context

- `RuntimeHandle` is cheap to clone and wraps an erased backend. Several handles may coexist in one process: an A2A server and an MCP client can run on different runtimes, and each test builds its own.
- Every task records the handle that spawned it in its task context, which turul-rt’s task wrapper installs around every poll of that task, so it works on any backend (a backend may use its own task-local instead). `RuntimeHandle::current()` returns the running task’s handle, else the process default. Context therefore follows the task across worker threads. Outside a task’s poll (a bare worker thread), `current()` returns the process default.
- The process default is set once (`RuntimeHandle::set_default`), or by a framework builder that finds none, on the backend the application chose at bootstrap (ADR-013 D3); no feature takes precedence over another.
- Builders: `A2aServer::builder().runtime(handle)` and `McpServer::builder().runtime(handle)`, defaulting to `current()`.

### Task semantics

What a `JoinHandle` does when it is dropped, aborted or awaited, and what a panic becomes, is ADR-002 D3's. Beyond that:

| Operation | Contract |
| --- | --- |
| `spawn_local` task | Pinned to the spawning worker; never moved, never stolen; destructor runs on that thread |
| `spawn` task | May move between workers; ADR-002 D3 says which thread drops it |
| `spawn_blocking` | Runs on a bounded blocking pool; returns `Unsupported` on hosts without threads |
| Handle shutdown | `shutdown(grace)`: refuse new spawns, wait up to `grace`, then cancel remaining tasks and drop their futures |

### Lifetimes and scopes

A `TaskScope` owns every task spawned through it and cancels them all when it closes or is dropped. Scopes nest, and each lifetime has its own:

| Lifetime | Owner | Ends when | Ending it does |
| --- | --- | --- | --- |
| Application | `main` | Process exits | Cancels everything below |
| Service | A server or client instance | `shutdown(grace)` | Drains requests and subscriptions, stops local workers |
| Request | One inbound request | Response sent, client disconnects, or deadline | Cancels request-scoped work only |
| Subscription | One event stream (A2A streaming, MCP `subscriptions/listen`) | Client disconnects or stream ends | Stops delivering events to that subscriber only |
| Durable task | `turul-task` (not a `TaskScope`) | Terminal state persisted | Only an explicit cancel or a policy (timeout, recovery) ends it |

Closing an MCP 2026 response stream ends that request’s scope, which is how the spec’s “closing the stream cancels the request” applies: it cancels the request-scoped work of a synchronous tool call. It never cancels an accepted durable task, A2A or MCP; a client watching a task can disconnect and come back, and other clients keep observing it. Each Lambda invocation is a request scope, so nothing outlives it by accident (A2A ADR-013 §4.4); work meant to outlive a request is accepted into `turul-task` first.

### Execution classes

Every spawn has a class. Frameworks assign classes; user code only chooses between async and CPU work.

| Class | Examples | Treatment |
| --- | --- | --- |
| `Control` | Cancellation, status and health requests, keep-alives, connection handling | Latency-sensitive queue with the largest weight |
| `User` | Agent executors and tool handlers that await I/O | Cooperative; no poll budget (ADR-002 D10) |
| `Blocking` | Synchronous libraries, file access | Bounded blocking pool |
| `Cpu` | Local inference, parsing large payloads, image work | Dedicated CPU pool sized to cores minus any reserved workers |
| Durable | Long agent or tool runs | Not a spawn: accepted into `turul-task`, then run as `User` or `Cpu` by a worker |

Priority is weighted, not strict: `Control` gets most polls per tick but `User` keeps a guaranteed minimum share, so sustained protocol traffic cannot starve user work either. No scheduler can pre-empt a future that never yields: a `User` task that runs synchronous code for seconds blocks its worker. The contract therefore requires CPU and blocking work to be declared, the native backend detects and reports long polls, and ADR-009 decides how a stuck worker’s queue is handed to other workers.

### Sketch

```rust
#[derive(Clone)]
pub struct RuntimeHandle(Arc<dyn Backend>);

impl RuntimeHandle {
    pub fn current() -> RuntimeHandle;
    pub fn spawn<F>(&self, f: F) -> JoinHandle<F::Output>
        where F: Future + MaybeSend + 'static, F::Output: MaybeSend + 'static;
    pub fn spawn_local<F: Future + 'static>(&self, f: F) -> JoinHandle<F::Output>;
    pub fn spawn_blocking<R: Send + 'static>(&self, f: impl FnOnce() -> R + Send + 'static)
        -> Result<JoinHandle<R>, SpawnBlockingError>;
    pub fn task(&self) -> TaskBuilder<'_>;      // .class(TaskClass::User).name("tool:x").spawn(f)
    pub fn scope(&self) -> TaskScope;
    pub fn now(&self) -> Instant;               // monotonic
    pub fn wall_now(&self) -> SystemTime;       // wall clock
    pub fn sleep_until(&self, t: Instant) -> Sleep;
    pub fn capabilities(&self) -> &HostCapabilities;
    pub async fn shutdown(&self, grace: Duration);
}

/// Implemented by backend crates. Object-safe: no generics, no async fns.
pub trait Backend: MaybeSend + MaybeSync + 'static {
    fn spawn(&self, task: ErasedTask);
    fn spawn_local(&self, task: LocalErasedTask);
    fn blocking_pool(&self) -> Option<&BlockingPool>;
    fn sleep_until(&self, deadline: Instant) -> Pin<Box<dyn RawSleep>>;
    fn now(&self) -> Instant;
    fn wall_now(&self) -> SystemTime;
    fn capabilities(&self) -> &HostCapabilities;
    fn shutdown(&self, grace: Duration) -> BoxFuture<'static, ()>;
}
```

`ErasedTask` is a boxed future that turul-rt wraps: the wrapper installs the task’s handle for each poll, captures panics, honours abort, and shares one record with the `JoinHandle`. That costs two allocations beyond the backend’s own task on the tokio backend (measured: three per spawn against one for plain tokio), which is accepted so that `turul-rt` stays free of `unsafe`. ADR-002 amends this sketch: `Backend` gains `executor()`, which lends the backend's executor so that a spawn allocates once (1.03 blocks measured on `turul-rt-native`, with no `unsafe`), and `spawn_local`, `spawn_blocking`, `capabilities` and `shutdown` are staged. `MaybeSend` is `Send` on native and empty on wasm32; `BoxFuture`, `ErasedTask` and the derive-macro output are defined per target, and a compile-test fixture suite (trybuild) checks each public trait on each target.

## Time model

Two clocks, both read through the handle so tests can control them:

| Clock | API | Used for | Never used for |
| --- | --- | --- | --- |
| Monotonic | `handle.now() -> Instant` | Timeouts, deadlines, intervals, backoff, stall detection | Values stored or sent to another process |
| Wall | `handle.wall_now() -> SystemTime` | Lease expiry stored in task stores (A2A ADR-029 uses epoch microseconds), credential expiry, SigV4 timestamps | Measuring elapsed time |

Rules:

1. Code outside backends never calls `std::time::Instant::now`, `SystemTime::now` or `chrono::Utc::now` directly; enforced by `clippy.toml` `disallowed-methods`. On wasm32-unknown `Instant` is `web_time::Instant`, because std’s panics there.
2. A backend may keep a coarse clock cached per scheduler tick for timer-wheel bookkeeping; `now()` returns a precise reading.
3. After a long gap (a Lambda freeze, a laptop sleep), all overdue timers fire once, in deadline order. `Interval` coalesces missed ticks under `Skip` and `Delay` and replays them only under `Burst`.
4. Anything that was signed or leased with the wall clock is re-validated after a gap rather than sent; no signed request is retried with its old signature.

Virtual time (tests only):

- **Manual** (first): `clock.advance(d)` moves time; timers due in that span fire in order. In M1 the tokio backend provides it through tokio’s paused clock, which also jumps to the next timer when every task is idle; that is allowed on the tokio backend. `wall_now` stays real. The backend-independent virtual clock is designed in ADR-008.
- **Auto-advance** (later): jumps to the next timer only when every task is idle *and* the test runtime has no real I/O source registered. A test that registers a socket falls back to manual mode and fails loudly if it waits on a timer. This gives the behaviour the 32 paused A2A tests rely on without hiding real-I/O races.

## Synchronisation and cancellation

`turul-rt` owns the public types and their documented semantics; implementations start on mature runtime-neutral crates and are replaced only where semantics or measurement require.

| Primitive | Semantics to document | Initial implementation |
| --- | --- | --- |
| `mpsc` bounded, unbounded | Back-pressure, close on all senders dropped, FIFO per sender; `try_send` and `try_recv` never wait | `async-channel` 2 behind the newtype |
| `oneshot` | Receiver errors when the sender drops | `futures-channel` |
| `Mutex`, `RwLock`, `Semaphore`, `Barrier` | Fairness, cancellation safety of `lock().await` | `async-lock` 3 |
| `Notify` | Stored permit for `notify_one` | Own, on `event-listener` 5 |
| `watch` | Version counter; `changed()` reports updates since last seen | Own, on `event-listener` |
| `broadcast` | Bounded ring; slow receiver gets `Lagged(n)` and skips ahead | Own |
| `CancellationToken` | Parent cancel reaches all children; child cancel never reaches the parent; `is_cancelled` is one atomic load, so propagation is eager; dropping an intermediate token keeps its descendants attached to the nearest live ancestor | Own, on `event-listener` |
| `local::{mpsc, oneshot, watch}` | Same APIs, `!Send`, no atomics | Own, added when a benchmark shows the need |

Fan-out is not durability. `broadcast` delivers notifications only; anything a client must be able to recover lives in framework storage. A2A’s `TaskEventBroker` sends a `()` wake and readers fetch events from the task store. MCP 2026-07-28 has no stream resumption: a closed response stream cancels its request, a dropped `subscriptions/listen` stream is reopened by the client, and task progress is recovered by polling `tasks/get` against the `TaskStore`. A lagging receiver is told so and the stream is closed; nothing is replayed from the ring.

Every own primitive lands with written invariants, loom tests of its atomic paths, property tests over operation sequences, cancellation tests (dropping pending futures), Miri over every test that can run under it, and differential tests against tokio’s equivalent where the semantics are promised to match.

## Native runtime

`turul-rt-native` is delivered in two milestones behind one crate API, so removing tokio does not wait on a faster scheduler.

|  | Reference backend (milestone M3) | Turul scheduler (milestone M7) |
| --- | --- | --- |
| Purpose | Tokio-runtime-free native execution with mature parts | Speed on A2A and MCP workloads |
| Executor | `async-executor` (multi-thread) and `async-task` | Own: worker-local ready queues, a cross-thread injection queue, configurable work stealing |
| Reactor | `async-io` 2 (dedicated reactor thread or driven on park) | Measured choice among dedicated thread, shared, per-worker (`polling` 3), and Linux io\_uring |
| Timers | `async-io` timers | Per-worker hierarchical wheel |
| Blocking | A bounded pool of its own (ADR-002 D12, ADR-006 D9) | Own bounded pool |
| Default for the frameworks? | Only if it passes the benchmark gate against tokio | Only if it beats the reference backend and tokio under the gate |
| Design record | This ADR | ADR-006 (reference backend) and ADR-009 (scheduler), written from M3 measurements |

Scheduling requirements the Turul scheduler (M7) must meet, whatever its design. They are not a description of what is built (ADR-009 D3 and D9, and [`policy-inventory.md`](../plans/policy-inventory.md)): of these, native has workers for `Cpu` tasks and, as a setting, for `Control`, both off by default; weighted shares, the cooperative budget and the stuck-worker monitor are not built. Synchronous work has threads of its own through `spawn_blocking` (ADR-002 D12).

1. `Send` tasks can move between workers; `spawn_local` tasks never move.
2. Weighted priority by class as above, with a guaranteed minimum share for `User` work.
3. A cooperative budget makes a task yield after a fixed number of polls without blocking; this bounds fairness among cooperative tasks only. The initial runtime contract has none (ADR-002 D10).
4. `Blocking` and `Cpu` classes run on their own pools. No worker is reserved for `Control` work by rule: whether any is, and how many, is a setting.
5. A monitor detects a worker stuck in one poll longer than a threshold (default 10 ms), logs the task’s name and class, and moves that worker’s queued tasks to other workers.
6. Mandatory, however it is achieved: cancellation and status latency under saturating CPU-heavy user load is measured and meets the benchmark gate (Confirmation).
7. Lambda mode: one worker, no extra threads, no work stealing. A `Control` lane is reserved there only if the setting asks for one, and requirement 6 holds either way.

ADR-009 and ADR-006 D8 amend this section. A backend is made available by dependency and chosen by the application (Backends and their selection; the defaults are under Runtime defaults), and the native backend's schedulers run side by side: the first-party executor (`turul-rt-executor`, a crate under `crates/`) is the development default, the reference on `async-executor` the comparison baseline, and each stays configurable (ADR-009 D10). A final default waits for a comparison on the same workloads (`docs/plans/scheduler-results.md`) and requirements 2 to 6 above. Whether requirement 3 still applies to it is open (ADR-009, Decisions for the maintainer, 8).

Two choices are separate and are made by different people at different times:

| Choice | Made by | When | State |
| --- | --- | --- | --- |
| Backend: Tokio, native or wasm | the application, among the backends its Cargo features make available (ADR-013) | at bootstrap, for each runtime | Tokio and native built (ADR-002, ADR-006); wasm built, the only one on `wasm32` and chosen by no feature (ADR-014) |
| Native scheduler, driver and turn | the application, through `native::Options`, or a measurement through the backend's environment variables; experimental | when a runtime starts | the development default is ADR-009 D10's |

Neither is visible to a library, which sees only a `RuntimeHandle`, or to a task.

All first-party turul crates use safe Rust. An exception needs its own ADR documenting necessity, alternatives, safety invariants, verification (Miri, loom) and maintenance cost; performance exceptions need reproducible benchmarks. The M7 scheduler is the only anticipated candidate (ADR-009). The workspace sets `unsafe_code = "forbid"` in `[workspace.lints.rust]`, every member inherits it, and a gate fails a member that does not.

## HTTP and streaming contract

`turul-http` defines messages and streams, not sockets. Both frameworks implement one server contract and use one client contract; each host supplies an adapter.

```rust
/// Server side: what A2A and MCP implement once.
pub trait Handler: MaybeSend + MaybeSync + 'static {
    fn handle(&self, req: Request<Body>, cx: RequestContext)
        -> BoxFuture<'static, Response<Body>>;
}

/// Client side: what both framework clients call.
pub trait HttpClient: MaybeSend + MaybeSync + 'static {
    fn send(&self, req: Request<Body>, opts: SendOptions)   // deadline, cancellation
        -> BoxFuture<'static, Result<Response<Body>, HttpError>>;
}

/// http-body 1 compatible, demand-driven: the producer is polled only
/// when the host can accept more bytes, so back-pressure reaches it.
pub struct Body { /* full, streaming, or empty */ }
```

`RequestContext` carries the request id, the request’s `TaskScope` (closed when the client disconnects), its deadline, the authenticated principal and tenant (if any), and the host’s capabilities. Authorisation of task operations uses it but lives in `turul-task` (see Durable execution).

| Host | Server adapter | Client adapter |
| --- | --- | --- |
| Native | hyper 1 (HTTP/1.1; HTTP/2 is future work, ADR-003) on `turul-rt` I/O, rustls via `futures-rustls` | hyper 1 client, connection pool, rustls |
| Lambda | `turul-lambda-runtime` (buffered and response-streaming invocations) | Native client |
| Cloudflare Workers | `fetch` event → `Handler` | Workers `fetch` |
| wasi:http | `incoming-handler` export → `Handler` | `outgoing-handler` import (its own adapter, not browser fetch) |
| Browser, Node | `MessagePort`, service worker or relay bridge → `Handler` | `fetch` via `web-sys` |

ADR-003 amends this section: the I/O seam is `futures-io` plus `Listener` and `Connect` in `turul-rt-core`, and the native server and client are HTTP/1.1 only, because hyper's `http2` feature and `hyper-util` enable tokio features beyond `sync`.

Rules:

1. HTTP parsing, TLS and cryptography come from maintained crates (hyper, rustls, a rustls crypto provider). Turul writes adapters, never parsers or crypto. TLS is built in `turul-http` (its ADR-001 D6).
2. Message limits (header size, body size, SSE event size) are enforced in `turul-http`, the same on every host.
3. `turul-sse` holds the SSE encoder and the io-free decoder (from `turul-a2a-client/src/sse.rs`, which already parses events split across chunks). The decoder is fed the chunks of any HTTP response body, whatever the request method (the published MCP and A2A streaming operations are all POST), and it never uses the browser `EventSource` API, which can only issue GET. It is shared by both frameworks and all hosts; the stream it rides on is host-specific.
4. Each SSE stream has a bounded send buffer. A client that stays behind past a grace period is disconnected, which under MCP 2026-07-28 cancels that request; a `subscriptions/listen` client reconnects, a tasks client polls `tasks/get`, and an A2A client re-subscribes and reads events from the task store.
5. Terminology and ownership. Streamable HTTP is the MCP transport; SSE is the event framing a streamed HTTP response may use. They are not alternatives. Turul MCP implements Streamable HTTP of the 2026-07-28 specification, answering with JSON or SSE; the deprecated HTTP+SSE transport (MCP SEP-2596) is not a migration target. Turul A2A implements its own HTTP+JSON and JSON-RPC bindings, each with SSE streaming. `turul-http` and `turul-sse` hold only what is common: handlers, clients, streaming bodies, SSE encoding and decoding, back-pressure and cancellation. Protocol message flows, headers (such as `Mcp-Method` and `Mcp-Name`), cancellation rules and durable task lifecycles stay in the frameworks.
6. Each host declares its maximum response-stream duration (Lambda response streaming and Workers both cap it); `subscriptions/listen` and A2A streaming send keep-alives and end cleanly before the cap so the client reconnects.
7. Browser clients follow CORS and host-managed credentials; the client contract exposes credentials as a capability, not as raw headers the host may forbid.
8. axum stays usable for A2A routing (`default-features = false`, `Router` as a tower `Service` behind the native adapter) but is never required on wasm hosts.

## Host capabilities and execution profiles

Wasm is a compile target, not a host. Each backend reports a `HostCapabilities` value, and each framework picks an execution profile and advertises only features that profile supports.

```rust
pub struct HostCapabilities {
    pub threads: bool,                       // spawn may run in parallel
    pub blocking_pool: bool,                 // spawn_blocking available
    pub background_tasks: Lifetime,          // Process | Invocation | Request
    pub inbound: Inbound,                    // Listener | HostDelivered | None
    pub max_response_stream: Option<Duration>,
    pub outbound_http: bool,
    pub sockets: bool,
    pub durable_local_state: bool,
    pub max_execution: Option<Duration>,
}
```

| Capability | Native server | Lambda | Workers | wasi:http | Browser, Node |
| --- | --- | --- | --- | --- | --- |
| Inbound | Listener | Host-delivered | Host-delivered | Host-delivered | Host bridge only |
| Background tasks outlive request | Yes | Within invocation only | No (beyond `waitUntil`) | No | While page or process lives |
| Threads, blocking pool | Yes | Yes | No | No | No |
| Sockets | Yes | Yes | No | Host-dependent | No |
| Durable local state | Disk | No | No (KV, D1, Durable Objects are external) | Host-dependent | Browser storage |

Profiles:

| Framework | Profile | Requires | Behaviour |
| --- | --- | --- | --- |
| A2A | In-process | Background tasks: Process | Executors run in the server through the in-process dispatcher; leases and push delivery in-process (today’s long-lived server) |
| A2A | Durable | Durable `TaskStore` and a remote `TaskDispatcher` | Executors run in a later invocation or another worker (today’s Lambda adapter with SQS, `turul-a2a-aws-lambda/src/durable.rs`) |
| A2A | Request-only | Nothing | Blocking sends and short executors only; long tasks rejected |
| MCP | Stateless core (2026-07-28) | Nothing | Every request independent; multi-round-trip state in `requestState`; available on every host |
| MCP | Stateless core + listen | Response streams | `subscriptions/listen` change notifications, bounded by the host’s stream duration |
| MCP | Tasks, in-process | Background tasks: Process; any `TaskStore` | Worker run by the in-process dispatcher (today’s `create_and_spawn`) |
| MCP | Tasks, durable | Durable `TaskStore` (DynamoDB, Postgres, SQLite) and a remote `TaskDispatcher` | Accepted, dispatched, claimed and completed by a worker elsewhere |
| MCP | Legacy stateful (2025-11-25) | `rt-tokio`, native or Lambda | Sessions, GET streams, `Last-Event-ID`; not offered on wasm or without tokio |

On wasi:http hosts the durable profiles need an external dispatcher, a queue service reached over outbound HTTP or one the host provides. Without one, wasi:http supports the stateless and request-only profiles only.

A2A durable tasks and MCP durable tasks run on the same `turul-task` machinery, described next.

Capabilities are checked in two places:

| Kind | Examples | Checked |
| --- | --- | --- |
| Structural | Threads, wasm host bindings, legacy tokio lane, blocking pool | Compile time: an impossible profile does not build |
| Environmental | Store reachable, queue exists, IAM permission to send and receive, stream duration, memory and time limits | Start-up: `validate()` on the server builder probes each (for example SQS `GetQueueAttributes`, a conditional write to the store) and refuses to start, rather than failing at the first request |

Durable stores and dispatchers for Workers and wasi hosts are decided in ADR-011.

### Browser-local and standalone WASI servers

Future deployment models, preserved and not built (maintainer, 2026-12-30). A server may run with no listener: inside a browser, invoked in memory or over browser messaging, or as a standalone WASI component that its host invokes. So protocol dispatch, tool execution, agent execution and cancellation depend on no HTTP listener and no TCP socket: a transport reaches them through `turul-http`'s `Handler` or below it, on the `turul-rt-core` contract. No transport, relay or subsystem is added for this until one is first implemented.

Migration constraints, read from manifests on 2026-12-30. Compatibility with these targets is **unverified** until a cross-compilation shows it, for every crate named here.

| Crate (branch) | Mandatory | Optional |
| --- | --- | --- |
| `turul-mcp-server` (0.5.0) | `tokio`, `tokio-util`, its session storage | `turul-http`, `turul-rt-core`, `hyper`, its server state storage |
| `turul-a2a` (0.3.0) | `tokio`; `turul-http` with its `hyper` and `tls` features | `sqlx`, the AWS SDK, `tonic`, `tower`, `tokio-stream` |

In the manifests of `turul-http` and `turul-sse`, native dependencies are gated by target or feature; `turul-rt` offers no sockets and no blocking execution on these hosts.

## Durable execution (`turul-task`)

`turul-task` owns the life of accepted work that must outlive the request that created it. A2A tasks and MCP tasks share it; it sits beside `turul-rt`, not inside it, because `spawn` schedules a future in this process while dispatch hands responsibility to another process, invocation or host. Each framework keeps its own protocol states and maps them onto the internal ones below.

| Component | Responsibility |
| --- | --- |
| `TaskStore` | Authoritative task record: input, internal state, owner, lease, generation, result, events |
| `TaskDispatcher` | Delivers work for execution: in-process, SQS, Lambda self-invocation, Workers Queues, external |
| `TaskWorker` | Claims a task, runs the framework executor under a lease, persists progress and result |
| `TaskEventSource` | Wakes subscribers when a task changes; never the source of truth |
| `TaskAuthorizer` | Decides whether a principal may perform an operation on a task |

Lifecycle:

1. Authenticate and authorise the request.
2. Accept: write the task record and its dispatch intent in one atomic store operation (an outbox entry, or the record in `PendingDispatch`). Acceptance is idempotent on an idempotency key.
3. Dispatch: a relay sends pending intents to the dispatcher and marks them `Queued`; a reconciliation sweep re-dispatches tasks left `PendingDispatch` or `Queued` and unclaimed past a deadline.
4. Claim: a worker takes ownership with a conditional write that increments the generation and sets lease expiry and worker id. Delivery is at least once; the claim makes ownership single.
5. Run: the worker renews its lease while running and checks for cancellation at each renewal and checkpoint.
6. Persist: every progress, result and terminal write is conditional on the worker’s generation (fencing). A worker whose write is rejected has lost ownership and stops.
7. Notify: the event source wakes subscribers, who read state from the store.

Internal states (not protocol states): `Accepted`, `PendingDispatch`, `Queued`, `Claimed`, `Running`, `CancelRequested`, `Completed`, `Failed`, `Cancelled`, `RecoveryRequired`. A lease that expires without a terminal write moves the task to `RecoveryRequired`; the executor’s declared policy then decides between re-running from the start (only for executors declared idempotent) and `Failed` with reason “owner lost”. Non-idempotent side effects are never re-run blindly. This generalises the leases and stall detection A2A already has (ADR-029).

Cancellation has three stages:

| Stage | Meaning | Mechanism |
| --- | --- | --- |
| Requested | An authorised client asked to cancel | Store moves the task to `CancelRequested`; the call returns without waiting |
| Observed | The running worker knows | Same process: the cancel path signals the worker’s `turul_rt::CancellationToken` directly. Other process: the worker sees the state at its next lease renewal or checkpoint |
| Completed | Execution stopped | Worker persists `Cancelled` under its generation; if the lease expires first, recovery records `Cancelled` |

Each framework must state how `CancelRequested` appears on its wire before the terminal state is reached (A2A and MCP tasks extension mappings are decided in their own ADRs; ADR-005 lists the required cases).

| Dispatcher | Use | Notes |
| --- | --- | --- |
| In-process | Native long-lived servers | Worker runs in a service-scoped `TaskScope`; same contract, no queue |
| SQS | Reference for Lambda | Visibility timeout as the delivery lease, retries, dead-letter queue, concurrency through the event-source mapping |
| Lambda self-invocation | Simpler alternative Lambda profile | Asynchronous invoke with its retry policy and on-failure destination; no queue to provision |
| Workers Queues | Cloudflare Workers | Same shape as SQS |
| External | wasi:http and other hosts | HTTP to a queue service, or a host-provided dispatcher |

Authorisation applies to get, result, cancel, update, list, subscribe and notification delivery. Stored tasks carry tenant and owner; worker writes carry the worker’s identity.

| Identity | Purpose |
| --- | --- |
| Principal | Who made the request |
| Tenant | Which isolation boundary applies |
| Owner | Who owns the task (set at acceptance) |
| Delegated principal | Who may act for another principal |
| Worker | Which worker performed a write |

`TaskAuthorizer` has a default policy (same tenant and owner only); each framework supplies its protocol’s policy. The current MCP gap, where possession of a task id is the whole access check, is fixed in the existing framework now, independently of this ADR’s milestones.

## Dependency policy

Replace what pins a tokio runtime, accept what compiles tokio’s `sync` module only, and put the rest behind `rt-tokio`. The per-dependency audit is in `docs/plans/adr-001-impact.md`.

| Class | Rule | Members |
| --- | --- | --- |
| Replace | Turul provides an equivalent on `turul-rt` | reqwest on native → `turul-http` client; lambda\_runtime and lambda\_http → `turul-lambda-runtime`; tokio-util, tokio-stream → `turul-rt`, `turul-sse` |
| Reconfigure | Keep, with every tokio-pulling feature off | axum (`default-features = false`); aws-config and every `aws-sdk-*` crate with `default-features = false` (no `rt-tokio`, `default-https-client` or aws-config `credentials-process`), plus `turul-aws` `HttpClient` and `AsyncSleep`; sqlx on `runtime-smol` while the native reactor is async-io |
| Allowlisted | May depend on tokio with `sync` only | hyper 1, aws-config, aws-smithy-async, aws-smithy-runtime-api (each `sync`); aws-smithy-runtime, aws-smithy-http-client (no tokio features) |
| Tokio-only | Available only with `rt-tokio` | tonic (A2A `grpc`), sqlx `runtime-tokio`, aws-config’s credential-process provider (`tokio/process`), the MCP 2025-11-25 lane |
| Dev-only | Allowed in tests, audited separately | wiremock, tokio as differential oracle for sync primitives |
| Upgrade | Turul-owned crate moves to `turul-rt` | turul-jwt-validator 0.4 |

Acceptance criteria, enforced in CI for each framework and each supported feature set:

1. **Public API:** a public-API report (`cargo public-api` or rustdoc JSON) of every framework crate without the facade's `tokio` feature contains no `tokio::` path.
2. **Runtime-free:** without the facade's `tokio` feature, `cargo tree -e normal,features -i tokio` on production targets shows tokio’s `sync` feature, and its `default` feature while that is empty, enabled only by allowlisted crates. hyper turns `default` on; `scripts/check-tokio.sh` fails if it stops being empty.
3. **Dependency-restricted:** every production path to tokio passes through an allowlisted crate (`cargo deny` `[bans]` with a wrappers list); `turul-rt-core`, `turul-rt-native` and `turul-rt-wasm` have no path to tokio at all. Dev-dependencies are checked by a separate job.
4. **Feature isolation:** no stateless-profile build resolves a feature that only the 2025-11-25 lane or the facade's `tokio` feature needs (feature-matrix job).
5. **Behaviour:** both framework suites pass on the native and wasm backends with no tokio runtime installed, and the AWS provider matrix passes without the facade's `tokio` feature.

### Lambda and AWS

`turul-lambda-runtime` is a host adapter with its own compatibility contract, tested against the Lambda Runtime Interface Emulator and real Lambda:

| Area | Contract |
| --- | --- |
| Invocation | `/next` polling; request id, deadline and X-Ray trace header exposed in `RequestContext` |
| Results | Buffered response, invocation error and initialisation error endpoints |
| Streaming | Response streaming for SSE (status, headers, body chunks, trailing error) |
| Lifetime | One `TaskScope` per invocation, closed before the next `/next` |
| Concurrency | Several `/next` loops when `AWS_LAMBDA_MAX_CONCURRENCY` > 1 (Managed Instances), declared supported only after testing there |
| Freeze and thaw | Time-model rule 3 and 4; pooled connections revalidated after a gap |

`turul-aws` supplies the AWS SDK with an `HttpClient` and `AsyncSleep` on `turul-rt`. It counts as supported only for the credential providers a test matrix proves (static, environment, Lambda execution role, profile files, ECS, IMDS, STS AssumeRole, SSO), plus retries, timeouts and concurrent credential refresh. Providers not proven require `rt-tokio`. If the matrix fails for a provider that Lambda needs, `turul-aws` ships minimal own DynamoDB, SQS and SNS clients (SigV4 via `aws-sigv4`) instead.

## Cross-cutting concerns

| Concern | Decision |
| --- | --- |
| Tracing | `spawn` instruments the new task with the caller’s current `tracing` span by default; task name and class recorded as span fields |
| Runtime metrics | Each backend reports tasks alive by class, ready-queue depth, poll-time histogram, long polls and blocking-pool use through a `RuntimeMetrics` snapshot |
| Shutdown | `RuntimeHandle::shutdown(grace)` and framework `shutdown()` drain in order: stop accepting, close request scopes, flush SSE, cancel remaining tasks after `grace` |
| Signals | Native host adapter only (SIGTERM, SIGINT → shutdown); not part of `turul-rt` |
| Panics | Captured per task on native; documented as aborting on wasm32-unknown; a panic in a`  Control ` task is logged at error level |
| Memory bounds | What a server, client or framework lets in can be limited by configuration, and every channel, SSE buffer and task map that the runtime or a framework creates has a limit and a documented overflow behaviour (reject, lag, or disconnect). A scheduler's run queues and its registry of live tasks have no limit (Admission limits, below) |
| DNS | The native backend resolves a host name on a thread per lookup, so that no worker is blocked. It stays apart from the blocking pool of `spawn_blocking`, so that jobs that hold every thread cannot stop name resolution (ADR-006 D9). At most 64 lookups are under way at once in each runtime unless `native::Options::max_dns_lookups` says otherwise. One over that waits, and how many wait is not bounded unless `native::Options::max_waiting_dns_lookups` is set, and then one more fails at once |
| Platforms | First host: macOS aarch64 on fig (M5 Mac Studio), where all development, tests and benchmarks run first. Linux x86\_64 and aarch64 and AWS Lambda follow once fig results exist and Nick approves the hosts. Windows: open question. wasm32-unknown-unknown and wasm32-wasip2: tested per host. |
| MSRV | One policy for all turul crates: the higher of the two frameworks’ (A2A declares Rust 1.94, edition 2024; MCP declares none today) |
| Unsafe code | None in first-party crates; exceptions by ADR only (Native runtime) |

### Admission limits (the runtime's places decided, the rest proposed)

Memory is bounded by limiting what is let in, never by limiting a run queue. Limits are configurable, each held by one owner.

| Owner | Limits |
| --- | --- |
| `turul-rt` | Workers and scheduling; places for application tasks and for a task scope; blocking work; name lookups |
| `turul-http` | Connections, active handlers (optional), streaming responses, the TLS handshake's deadline, outbound connections in all and by authority, request, body and frame sizes (its ADR-005) |
| A2A and MCP frameworks | Agent tasks and tool executions |
| The application | Quotas by user or tenant |

- **Work reserves its place before it acts.** A limit that applies when a task is created comes too late: an agent task may already be stored, and a stream already promised. So the runtime offers a place to reserve, which fails at once when none is free, and the task's future holds it. The place is freed when that future is destroyed, however that happens (ADR-002 D11).
- **`spawn` is neither counted nor refused.** Its accepted contract stays (ADR-002), and the tasks that serve and clean up accepted work cannot be turned away. So a runtime limit on tasks covers reserved work only, and memory is bounded as far as what lets work in reserves. Refusing inside `spawn` would drop accepted connections, and a task holding a body's sender that never ran would end the body as if complete.
- **Waiting is only for work that needs no second place**, such as a name lookup. Anything whose holder may need another fails instead, so a parent never waits for a place its children hold.
- **Accepted work is always scheduled.** While the runtime runs, no wake is refused, dropped or made to wait. A run-queue entry points to a task that exists, at most once.
- **Cancel and status.** A framework applies its quota after routing and never to a cancel or status request. HTTP cannot promise that a new connection carrying one gets through a full connection limit: headroom makes it likelier, and only a second listener guarantees it. A full HTTP handler limit refuses one too, since HTTP does not read the method, and a framework's quota runs inside the handler, too late to undo that.
- **What is bounded unless set otherwise:** server connections (1,024), a client's idle connections per authority (8) and native name lookups under way (64). No other count of work has a bound by default: not tasks, handlers, streams, outbound connections in use or lookups waiting.

| Runtime limit | Proposed shape | Default | When full |
| --- | --- | --- | --- |
| Application tasks | Decided (ADR-002 D11): `max_reserved_tasks`, builder, macro and variable, sizing `RuntimeHandle::try_reserve`. It is named for what it counts, and "admission" already names a scheduler setting | None | Fails at once |
| Scope | Decided (ADR-002 D11): `TaskScope::max_reserved_tasks`, apart from the runtime's places | None | Fails at once |
| Name lookups | Built on native: `native::Options::max_dns_lookups`, the place held until the resolver returns, its caller cancelled or not, and `max_waiting_dns_lookups`, unset by default, over which a lookup fails. Both are also on the builder, the macro and variables. Tokio resolves on its blocking pool, which caps the threads and not the wait | 64 (chosen, not measured) | Waits, within the caller's deadline or cancel |
| Blocking work | Built (ADR-002 D12): `max_blocking_threads` and `max_waiting_blocking_jobs`, on the builder, the attribute and variables, on every backend with threads | 64 threads and 256 waiting (provisional, not measured) | Fails at once |

The runtime's places are a count in `turul-rt-core` with no dependency, since nothing waits for one. They are in the runtime handle, so every backend honours them. The lookup bound that waits is a bounded `async-channel`. A proposed limit of another kind that a backend cannot honour is refused and not ignored, so that no limit is silently absent: that would differ from ADR-013 D7, which ignores another backend's tuning settings. The lookup bound that is built is a native setting and, like the others, is ignored on Tokio. The frameworks' own limits are theirs to design.

Built today: worker and scheduling settings; the runtime's and a scope's places for reserved work; `turul-http`'s connection limit (`Config::max_connections`, 1,024, one over it closed at once), its limit on idle client connections, and its limits on header and body sizes; and the native bound on name lookups. Nothing else in the table above is built.

## Versioning and governance

1. Only `turul-rt`, `turul-http` and `turul-task` types appear in framework public APIs, so only they force coordinated framework releases.
2. `turul-rt` 1.0 only after the contract has been exercised by all of: A2A server and client, MCP server and client, the tokio, native-reference and wasm backends, Lambda, and at least one of Workers or wasi:http. `turul-task` 1.0 only after A2A and MCP both run durable tasks on the in-process and SQS dispatchers. Until then frameworks consume them through prereleases.
3. `turul-rt` 1.0 surface: `RuntimeHandle`, free functions, `JoinHandle`/`AbortHandle`/`JoinError`, `TaskScope`, `TaskClass`, time types and `Interval`, `CancellationToken`, sync types and their errors, `HostCapabilities`, `MaybeSend`/`MaybeSync`, the `Backend` trait, test macros, and the `conformance` module behind the `conformance` feature. No I/O beyond the socket traits, no HTTP, no durable execution.
4. `Backend` gains methods only with default bodies; enums are `#[non_exhaustive]`; `cargo-semver-checks` runs in CI.
5. Compatibility: each backend crate declares the `turul-rt` minor versions it supports; a backend built against `turul-rt` 1.x works with every later 1.y.
6. Third-party backends may implement `Backend`, and third-party stores and dispatchers may implement the `turul-task` traits; conformance suites are published for both.
7. Repository: `aussierobots/turul-rt`, holding the `turul-rt*`, `turul-task`, `turul-lambda-runtime` and `turul-aws` crates, with conformance and benchmark suites; `turul-http` and `turul-sse` are in the `turul-http` repository. ADRs live in its `docs/adr/` as `ADR-nnn-title.md`, numbered from ADR-001, the same convention as turul-a2a and turul-mcp-framework.

## Consequences

Good:

- Tokio becomes optional, with three guarantees a CI job can prove.
- A2A and MCP servers run on Workers and wasi:http hosts in the profiles those hosts support; clients run on every target.
- A2A and MCP share one durable-execution model with reliable dispatch, fenced ownership, recovery and distributed cancellation, instead of two partial ones.
- HTTP, SSE, Lambda and AWS code exists once for both frameworks.
- Protocol control work stays responsive under user load on the native backend, and that is measured.
- Several runtimes can coexist in one process, and each test owns its runtime.
- Native trait signatures do not change for adopters.
- If the own scheduler fails its gate, every other milestone still stands.

Bad:

- Turul owns a runtime, an HTTP edge, a durable-execution layer, a Lambda runtime and an AWS adapter: long-term maintenance that tokio and AWS’s crates carry today.
- Durable execution adds infrastructure to deploy (a durable store and, off native, a queue) and correctness obligations (idempotency, fencing, recovery policy) that executors must respect.
- Each framework takes one breaking release, and adopters on tokio-bound crates must turn on `rt-tokio`.
- One virtual call per spawn and sleep, and two extra allocations per spawn on the tokio backend (accepted; see the sketch above).
- Wasm servers without external durable storage and dispatch are limited to stateless or request-only profiles.
- The `tokio` crate stays in the lock file through hyper and the AWS crates (`sync` only).

## Confirmation

The decision is implemented correctly when these checks pass in CI:

| Check | Tool | Gate |
| --- | --- | --- |
| Tokio guarantees | Public-API report, `cargo tree -e normal,features -i tokio`, `cargo deny`, feature-matrix job | Dependency policy criteria 1 to 4, per framework and feature set; dev-dependencies in a separate job |
| Backend conformance | `turul_rt_core::conformance::CHECKS`, which owns the list of checks | Every backend passes what it can do (ADR-002 D8) |
| Durable-execution conformance | `turul_task::conformance` with fault injection | Crash between accept and dispatch, duplicate delivery, lease loss mid-run, stale-generation write, cancel before claim, cancel during run, worker crash after side effect: every store and dispatcher reaches the documented state |
| Framework suites | Converted `#[turul_rt::test]` suites | Pass on native, tokio and (subset) wasm backends |
| Target builds | `cargo build` | aarch64 macOS on fig, wasm32-unknown-unknown, wasm32-wasip2; x86\_64 and aarch64 Linux once a host is approved |
| Public trait bounds | trybuild fixtures | Each user-implemented trait compiles as intended on native and wasm32 |
| Cross-host streaming | One SSE conformance suite run against every server adapter | Chunk splitting, slow consumer and back-pressure, client disconnect, cancellation mid-stream, maximum event size, stream-duration cap |
| Host e2e | Lambda RIE and real Lambda; wrangler for Workers; wasmtime serve for wasi:http; wasm-bindgen-test under Node | A2A send, stream, cancel; MCP 2026-07-28 server/discover, tools/list, tools/call with SSE, subscriptions/listen, tasks create, get, update and cancel |
| Start-up validation | Integration tests with missing queue, missing permission, unreachable store | Server refuses to start with a named cause |
| AWS provider matrix | Integration tests on Lambda and EC2 | Each provider claimed supported passes without `rt-tokio` |

The native backend becomes a framework’s default only when it passes this benchmark gate against tokio’s best flavour:

| Criterion | Gate |
| --- | --- |
| Correctness | All checks above pass |
| Control responsiveness | Cancellation and status p99 under saturating CPU-heavy user load no worse than tokio, and within a stated budget (set in ADR-012) |
| p99 latency, critical workloads | No more than 5% worse |
| Throughput or CPU per request, at least one representative workload | At least 15% better |
| Memory per active SSE stream, Lambda init time, Lambda max memory | No more than 5% worse |
| Overload (2× saturation for 10 minutes) | Memory bounded, no crash, recovers within 30 s |
| Soak (24 h mixed load) | No leak, hang or unexplained error |

**Which Tokio.** Every comparison says which kind of arrangement it is against, and the kinds are never merged: Tokio's defaults; settings only; the application changed to suit Tokio (`block_in_place`, or a second runtime for computing); and experimental Tokio. Both sides run the same application on this contract, so a comparison is of backends and is not evidence about an application written on Tokio directly. A highest rate held among those offered is a bound, not capacity: two servers that held the same rate have not been shown to have equal throughput.

The current performance work has its own criteria, ahead of this gate and not replacing it. Servers are compared at fixed offered rates, with identical completed work; settings that Tokio offers only to unstable builds are reported separately and native is not required to beat them. Each ratio comes from independent paired runs, lower being better, with its 95 per cent confidence interval, and has one of three outcomes against its limit:

| Outcome | Rule |
| --- | --- |
| Pass | The whole interval is at or within the limit |
| Fail | The whole interval is beyond the limit |
| Inconclusive | The interval takes in the limit |

The HTTP comparisons take a paired log-ratio t interval (`turul-http`'s `benchmarks/rpc/summary.py`); the runtime's own benchmarks and the framework gate take bootstrap intervals, over per-run medians or run-by-run ratios as each benchmark's README says. Application runs reported here are scored by `benchmarks/runtime-contract/score.py`, which takes the same t interval and refuses a comparison with a failed, stranded or leaked request, a load not offered in full, runs that do not pair, or completed work more than 1% apart.

**Evidence of an application campaign** (2026-12-28). A row of measurements counts only if it says:

- `workload_version`: which version of the loads it ran. It changes with any change to the bytes requested or to the mix. The historical loads are version 1, and the first with real streamed requests are version 2.
- `rt_rev` and `http_rev`: the revision of each source tree its server was built from. A tree with changes not committed has no revision.
- `rt_settings`: what the runtime says it runs with, after precedence and anything passed over (`Runtime::settings()`), not only what it was given.
- `validated=yes`: the server answered every kind of request of the load successfully before load was offered, a streamed one with all its events, and no response of the run was short or wrong. A row that is not validated says why.

- `binary`, `given` and `load_cpus`: the server run, the settings handed to it, and where the load generator ran.
- `aborted=0`: no request of a load that waits for its replies was given up on.

A campaign **declares its arms before it runs**, in `arms.json` beside its rows: each server name with the `given` and `rt_settings` expected of it. `score.py` refuses a row whose arm is not declared or is not what was declared; a load it does not know by name; a row lacking the p50 or p99 of any operation its load makes; a streamed request without its 16 events, or results without 16 frames each; any workload version but the current one, **4** (2026-12-29: the `mcp` shapes send no client notification, which MCP 2026-07-28 does not have over Streamable HTTP; its share of the traffic went to the other operations, so MCP and combined figures of version 3 and earlier do not compare), in which cancellation is timed only while load is offered; the loads are `mcp-long`, `a2a-live`, `combined` and, since 2026-12-30, `mcp-stream`, streamed tool calls alone at fixed rates with control and cancellation beside them, judged under the same validation, paired runs and limits (maintainer); and two servers built from different trees or binaries, or loaded from different processors. It also refuses a row whose server answered more than 1.02 times what was offered (2026-12-29): requests held back before the measured window were answered inside it, so the window carried a load nobody declared. Computing calls (`tool`, and `busy` in the combined load) decide as the other operations do, p50 and p99 no more than 1.05 times, with as many completed on both sides within a hundredth, and none refused (the maintainer, 2026-12-29, before any run of this version). Those are **scoring rules 3**. Rows recorded before these fields existed are **historical**: listed by the hash of their file in [`historical.sha256`](../../benchmarks/runtime-contract/historical.sha256), a list that is closed, kept as they are, and **provisional**. They were scored by rules 1, which took every measure; no qualification or advantage rests on them until it is confirmed on a current workload. The `stream` and `progress` measures of the historical application loads are of an error reply and are left out of any reading of them.

Which figures decide, adopted by the maintainer on 2026-12-26 after results were seen, so it applies to campaigns run after that date and no earlier result is judged again:

- CPU per request, the p50 and p99 of each application operation, cancellation responsiveness and correctness decide. Scheduler counters only help explain. This removes nothing that decided before.
- An event that a timer schedules is judged from when it was due to when it was read; one that an outside action causes, from when it was created. Both times are recorded, and a workload says which its events are before it is run.
- The operations and the offered rates are named before a campaign, and so is an absolute tolerance for very short timings if a comparison of a server with itself shows one is needed.
- Past capacity, a latency is read with two things beside it: the wait in the load generator apart from the time served (sent to reply), and requests on connections left idle apart from those on connections used again at once. A figure timed from when due on a few connections can be mostly the generator's own queue, and one from many sparse connections does not stand for a busy one. This changes no limit and re-judges no earlier result.

An inconclusive ratio is not a pass: a criterion is met only when every ratio it covers passes, and an inconclusive one is settled by more runs or left open. The metrics are named before the runs, and no limit is relaxed after its result is seen. An absolute tolerance for very short timings is added only once a comparison of a server with itself shows what it must be. The limits are:

| Criterion | Against the Tokio compared with |
| --- | --- |
| Correctness | No error, and no leaked or stranded task |
| CPU per completed request | No more than 1.03 times |
| p50 and p99 of short requests, control, cancellation, streaming and computing calls | Each no more than 1.05 times |
| A win | At least one representative workload metric, chosen before the validation runs, whose whole interval is at least 5% better |

Meeting the first three is parity; only the fourth is a performance advantage, and to beat Tokio is to meet all four. **Three comparisons are mandatory.** A report states all three, always apart, each with CPU a request, every operation's p50 and p99, cancellation and streaming, under the limits above; none replaces another.

| Comparison | Native | Tokio | What it answers |
| --- | --- | --- | --- |
| Out of the box | its default | its defaults | what a developer who configures nothing gets |
| By profile | a workload's profile (ADR-009 D12) | its defaults | what selecting a workload's scheduling gives a consumer who configures nothing else |
| Competitive | tuned for the workload | stable, tuned equally for the workload | engineering qualification: the aim is to beat tuned Tokio |

- **Out of the box** is judged primarily on a combined A2A and MCP workload: both on one server with persistent streams, tools that yield and tools that do not. The default also meets the first three on each single workload at each load, so that the combined figure hides no loss. Tuned Tokio is reported beside it.
- **By profile** is for the framework that would choose the profile, so that its application configures nothing. No framework selects one yet; until then the benchmark application names it, which is the whole of the consumer's part. It says nothing about tuned Tokio and does not qualify a profile.
- **Competitive** is each native profile, or the settings chosen for the workload, against stable Tokio tuned for that workload, with the same experimental budget on both sides. A configuration is chosen in a screen and confirmed in fresh paired runs.

Experimental Tokio, with settings only unstable builds offer, is a separate research control: it is not one of the three, is not part of the gate, and what it shows changes no verdict.

Where computing runs, on the workers that serve or on workers of its own, is part of an arrangement and is stated with each result, as is whether it yields. A runtime of its own for computing is stable Tokio, so a profile beats stable Tokio only against the best stable arrangement measured for its workload, the same kind given to both sides. A result stays true of the configuration and revision it was measured with.

A runtime keeps one frozen configuration across both load levels of a workload, about one and about three of four workers computing, and may adapt itself within it. Comparisons are taken both with and without workers pinned to cores and judged separately; a profile is recommended only once it passes unpinned, since neither backend pins. Capacity (requests a second) is validated on an independent load machine, since one machine's loopback path caps it.

Workloads: microbenchmarks (spawn and join, same- and cross-worker wake, channel throughput, broadcast fan-out, timer accuracy, cancellation, idle memory per task, runtime init); framework benchmarks (A2A agent card, send, task get, cancel, streaming updates; MCP tools/list, tools/call trivial and with network I/O, concurrent subscriptions/listen streams, tasks create-and-poll; SSE fan-out to 1,000 clients; mixed short and long tasks; client connection pooling); Lambda cold start and warm invocation on arm64 and x86\_64 at 128, 512 and 1,769 MB, deferred until AWS runs are approved; until then Lambda mode is measured on fig through a local emulator and reported as such. Repeated independent runs with warm-up, fixed hardware, and bootstrap confidence intervals. Agent workloads (A2A, MCP, agent skills, AI catalog, alone and combined) are designed in [`agent-workloads.md`](../plans/agent-workloads.md). Microbenchmarks, timer tests, connection bursts and skew studies are diagnostic and regression evidence, not gates of their own; ADR-009 D10 says which of them a final default needs.

**Diagnosis apart from qualification** (2026-12-30). Only a release build without the `counters` feature and without tracing qualifies anything; a runtime built with it says `counters=yes` among its settings, and `score.py` refuses such a row. Counts, traces and thread samples explain a result, and what they cost is measured by paired runs of one load with them off and on. A cost is put down to code only after the route the load calls has been read from the load and the cost counted by call site.

**The regression screen** (2026-12-30) covers the operations agents repeat, not only the cheapest: an agent card shows what the runtime costs and is not agent work. For A2A, the loads `turul-http` already has in its shape; `turul-a2a`'s benchmarks serve that repository alone (maintainer, 2026-12-30). For MCP, tool calls that are quick, wait on I/O, compute or stream, resource reads, `subscriptions/listen` and task polling. No end-to-end workflow is built, for one protocol or both, so what the screen shows is about operations and not about an agent's whole task. How often production does each is unknown, so none is weighted. It uses the harnesses the repositories already have.

Every harness in a screen measures and counts alike: 4 s not measured, then 8 s measured (`WARM=4 DURATION=13` in `ceiling.py`, which measures from WARM to half a second before DURATION), every generator of a run measuring one window; processor time over the requests completed in the measured window, with those offered, completed, refused and failed reported; a stream counted with its events. One reply of each kind is checked in full before load, and a measured window has no error and no short reply; where the server counts what it did, that count agrees with the load's. Every reply is checked in full in a separate run that is not measured, once for each build, since checking each one in the load generator would change what is measured. A screen takes three paired rounds and finds only large differences. A comparison that is reported takes ten and the limits above.

| When | What is measured |
| --- | --- |
| A commit | nothing for performance: correctness and the harness's own tests |
| A significant runtime or transport change | the screen |
| Before parking, or before a default changes | the three comparisons in full |
| A performance investigation | what one stated hypothesis needs |

**Multicore scalability** (maintainer, 2026-12-30). Four workers stays the historical comparison. Beside it, 1, 2, 4, 6, 8 and 12 physical cores and the automatic worker count are screened, native and equally tuned Tokio (`block_in_place` where it applies) under the same processor budget. Each run records throughput, CPU a request, p50, p99, cancellation, control and scaling efficiency (throughput a core against the one-core figure), and says which physical cores, SMT siblings and L3 domains the server and the load had; the load has processors of its own, and a second machine where full capacity needs one. Fixed-rate latency, maximum sustainable throughput and recovery from overload are reported apart. The screen also asks whether half stealing, classification and compute separation gain with more workers. Screening runs are short and only material findings are confirmed. One configuration is unrestricted: no affinity, no worker count and no processor limit for either runtime, with defaults, named profiles and equally tuned settings; it records the workers each actually started and the use of physical and logical cores. With the load on the same machine such a run is reported as contended. `turul-http` shares the one matrix: runtime scaling is measured here, HTTP and transport there, and neither repeats the other. It does not hold up framework integration.

**Soaks.** Each run samples memory, connections, handlers and errors, and fails on an unexplained error, memory growth above a stated bound, a live handler left, or a missing reading.

| Tier | When | Length |
| --- | --- | --- |
| Development change | A runtime or transport crate changes | 2 to 5 minutes |
| Performance investigation | Around an experiment | Short paired runs, longer only when justified |
| Milestone | Closing one, per backend, one at a time | 30 to 60 minutes |
| Pre-release | A tagged release | 2 to 4 hours |
| Production readiness | The benchmark gate above | 24 hours |

The 24-hour soak qualifies for production. It does not gate research, development or the acceptance of a decision.

**Evidence retention.** Summaries, scripts, environment records and manifests are committed. Raw samples and logs are archived outside git under a content-hash name, in storage that does not depend on one machine; the manifest gives each archive's hash, revision, whether the tree was dirty, host and command, and a published figure cites its entry. No such store is set up (Open questions). Until one is, summaries are committed, and raw archives not in the repository are on the development host's external volume, which does not meet this rule. What is already committed stays in git history.

## Implementation milestones

The portable architecture comes first; the own scheduler is last, and failing its gate does not undo M1 to M6. No framework adopts these crates for production until `turul-rt-native` works and has passed the Linux ARM64 validation, which runs once this repository and `turul-http` are parked ([roadmap](../plans/roadmap.md)); experimental integration does not wait for it (2026-12-29): M1 and M2 change no framework, and M3 changes one only after the native backend passes conformance, the HTTP suites and the no-tokio checks on fig. Both frameworks' suites must then pass on native and on tokio. The public API changes and migration size are in `docs/plans/adr-001-impact.md`. Separately and now, the MCP task-authorisation gap is fixed in the current framework release line.

| Milestone | Delivers | Exit criterion |
| --- | --- | --- |
| M0 Baseline | Tokio benchmarks (multi-thread and current-thread, Lambda and server); migration inventory classified as in `docs/plans/adr-001-impact.md`; dependency and public-API reports | Reproducible inventories and numbers recorded |
| M1 Runtime contract | `turul-rt`, `turul-rt-tokio`, the conformance suite, test macros with manual virtual time, and examples (prereleases). No framework changes | Unit, conformance and loom suites pass on both tokio flavours; every public item has a test or example |
| M2 HTTP contract | `turul-http`, `turul-sse` with the hyper adapter on the `turul-rt` I/O traits, tested on the tokio backend. No framework changes | HTTP and streaming suites pass on the tokio backend |
| M3 Native reference backend | First `turul-rt-native` on async-executor and async-io, with the native `turul-http` server and client. Then A2A 0.3, then MCP 0.5, on runtime handles: tokio types out of public APIs, `MaybeSend` on user traits, tests converted, tokio still the default backend; MCP’s 2025-11-25 lane gated behind a feature implying the facade's `tokio` feature; turul-jwt-validator 0.4. A framework changes only after native passes conformance, the HTTP suites and the no-tokio checks on fig | No framework is ported until turul-rt-native passes conformance, the HTTP suites and the runtime-free and dependency-restricted criteria on fig. Then both framework suites pass on native and tokio, with API changes exactly as in `docs/plans/adr-001-impact.md` |
| Linux ARM64 validation (after parking `turul-rt` and `turul-http`, before the framework part of M3) | Every gate, the conformance, stress, soak and comparative performance suites and the scheduler candidates on an Ubuntu ARM64 virtual machine; configuration, results and limits recorded | Linux correctness faults resolved; platform behaviour told apart from faults of the architecture |
| M4 Stateless portability | `turul-rt-wasm`; Workers, wasi:http and browser-bridge adapters; MCP stateless and A2A request-only profiles on each host | Host e2e checks pass for the stateless profiles |
| M5 Durable-execution contract | `turul-task` with in-process dispatcher; A2A tasks and MCP tasks extension on it; authorisation policy | Durable-execution conformance passes on the in-process dispatcher and each `TaskStore` |
| M6 Distributed workers | `turul-lambda-runtime`, `turul-aws`, SQS and Lambda self-invocation dispatchers, Workers Queues dispatcher | Durable conformance, Lambda contract tests and AWS provider matrix pass; cancellation and recovery tested across processes |
| M7 Turul scheduler | ADR-009 design and implementation | Benchmark gate passes; the native backend's default scheduler changes in a minor release |
| M8 Stabilise | `turul-rt` and `turul-task` 1.0 | Versioning rule 2 met |

## Risks

| Risk | Likelihood | Impact | Mitigation |
| --- | --- | --- | --- |
| Durable execution loses, duplicates or double-runs work | Medium | Lost tasks, repeated side effects | Atomic accept with outbox, reconciliation, fenced claims, idempotency keys, recovery policy per executor; fault-injection conformance |
| Distributed cancellation is slow or lost | Medium | Users see tasks keep running after cancel | Three-stage model, local token when in-process, lease-renewal checkpoints, wire mapping of `CancelRequested` in each framework |
| Own scheduler is not faster than tokio, or loses under uneven load | Medium | Effort with no speed gain | M7 is last and gated; reference backend and tokio remain |
| Concurrency bugs in own scheduler or primitives | High early | Hangs, lost wake-ups, lost events | Mature crates first; invariants, loom, Miri, property, cancellation and soak tests; tokio as differential oracle |
| User code blocks a worker | High | Control latency spikes | Declared `Blocking` and `Cpu` classes, a `Control` reservation where set, stuck-worker hand-off, responsiveness gate |
| Dependencies need a tokio runtime internally | High | Panics inside a dependency or user code | Dependency policy criteria; `rt-tokio` documented for such adopters |
| AWS SDK credential paths need tokio | Medium | Lambda credential failures | Provider matrix; credential-process provider only with `rt-tokio`; minimal own clients as fallback |
| Task handles usable without authorisation | Present today in MCP | Cross-tenant task access | Fixed now in the current framework; `TaskAuthorizer` in `turul-task` |
| Environment misconfiguration (queue, permissions) | Medium | Durable profile unusable after deploy | Start-up validation refuses to start |
| 2025-11-25 peers lose support too early | Low | Interoperability breaks | Lane kept on `rt-tokio`; deprecation only after an interoperability review |
| `MaybeSend` surprises on public traits and macros | Medium | wasm adopters hit confusing errors | trybuild fixtures per trait and target; native signatures unchanged |
| Host adapters diverge | Medium | Inconsistent streaming and lifetime behaviour | One `Handler` contract, cross-host streaming suite, e2e per host |
| One maintainer | High | Slower releases | Milestone gates; M7 optional |

## Open questions and follow-on ADRs

Open questions for the deciders:

- [ ] Is native Windows a release requirement, and at which tier?
- [ ] Which wasm host comes first: Workers, wasi:http, or the browser bridge? Decided 2026-12-24 for the runtime backend: the browser and WASI are both required before parking. HTTP for them is required too: outgoing requests from the browser, and serving and calling over `wasi:http`; Workers and the browser bridge are not decided.
- [ ] Should CPU-heavy tools and executors be marked by their authors (attribute or builder flag), or should the framework move long-polling handlers to the CPU pool automatically?
- [ ] When is the 2025-11-25 lane reviewed for deprecation, and against which interoperability evidence?
- [ ] Should MCP adopt the A2A minimum Rust version (1.94) now, or at M1?
- [ ] Who owns `Interval`, tracing, `RuntimeMetrics` and the logging of a `Control` panic? None is built and no follow-on ADR has them. Recommended: `Interval` to the time ADR (ADR-008) and the rest to ADR-012, or drop them from the 1.0 surface.
- [ ] Where are raw benchmark archives kept? No store is set up.
- [ ] Admission limits: are the limits not yet built off by default? `turul-http`'s ADR-005 holds its own questions, the default of a write timeout among them.
- [ ] The operations and rates of the next campaign. Proposed by the `turul-http` work: send, poll, call, list, control, stream, progress and held-stream events at both rates of each workload, unpinned deciding and pinned reported; cancellation by release p50 and p99; computing calls reported only.

Follow-on ADRs, each one decision:

| ADR | Decision |
| --- | --- |
| ADR-002 | Runtime handle, task scopes and cancellation lifetimes |
| ADR-003 | HTTP and streaming contract (`turul-http`, `turul-sse`) |
| ADR-004 | Host capabilities, execution profiles and start-up validation |
| ADR-005 | Durable execution (`turul-task`): acceptance, dispatch, ownership, recovery, cancellation, authorisation, and the required protocol mappings |
| ADR-006 | Native reference backend on async-executor and async-io |
| ADR-007 | Synchronisation semantics and correctness testing |
| ADR-008 | Virtual clock and deterministic testing |
| ADR-009 | Turul native scheduler (queues, weights, stealing, reactor, timers, stuck-worker hand-off) |
| ADR-010 | Lambda Runtime API and AWS SDK integration; SQS as reference dispatcher, self-invocation as alternative |
| ADR-011 | Workers and the browser bridge, with their stores and dispatchers; the `wasi:http` and `fetch` adapters are `turul-http`'s ADR-003 |
| ADR-012 | Benchmarks and default-backend acceptance criteria |
| ADR-013 | The `turul-rt` facade over `turul-rt-core`: bootstrap, preludes and backend selection |

## More information

- Public API changes, migration size and dependency audit: [adr-001-impact.md](../plans/adr-001-impact.md)
- Baseline facts with sources, unverified items and external review disposition: [adr-001-evidence.md](../plans/adr-001-evidence.md)

## Execution environments and providers (architecture only)

Three things are kept apart. A **class** (`TaskClass`, ADR-002 D9) says how the runtime schedules a task. An **execution environment** says what runs an operation: a runtime task, a sandboxed WebAssembly tool, an accelerator such as a GPU, or another machine. **Resource requirements** (memory, accelerator, concurrency) are data for admission, not classes. `TaskClass` gains no variant for an environment or a resource.

A future environment is added by an execution provider owned by a framework or a host, not by the scheduler. The runtime owns only the task that awaits the provider, with its scope, deadline and cancellation; whether cancelling also ends the work outside is for the provider to say, and is never assumed. Hosting a whole application on WebAssembly (ADR-014) is not the same as running one sandboxed tool inside a server.

In the A2A and MCP frameworks, protocol and schema crates stay independent of any runtime: what they declare about an operation is plain data, and the framework maps it to a class, an environment and requirements, with application overrides. Consumers need declare nothing. No API, crate or dependency exists for providers, and none is added before its first implementation.

## Revision log

| Date | Change |
| --- | --- |
| 2026-12-30 | Confirmation: only uninstrumented builds qualify; the regression screen's operations, windows and counts; when performance is measured. No limit changes. |
| 2026-12-28 | Confirmation: past capacity, latency is split into the wait in the load generator and the time served, and busy and idle connections are reported apart. From the investigation the maintainer approved ([why a busy connection waits](../../benchmarks/runtime-contract/traces/busy-connection-waits/README.md)). |
| 2026-12-28 | Confirmation: comparisons name the kind of Tokio arrangement, are of backends on one contract, and report rates held as bounds. The maintainer's approval. |
| 2026-12-26 | Open questions gain the conflict between the queue limit requirement and the scheduler's unlimited run queues. Nothing is decided. |
| 2026-12-26 | Proposed, awaiting review: memory is bounded by limits on what is admitted and on outstanding tasks; run queues have none and no wake is refused. The maintainer supports bounding admission at connections, handlers and task creation; nothing new is built. |
| 2026-12-26 | The proposal, revised after review against both repositories: owners, a place reserved before work, `spawn` neither counted nor refused, a name-lookup default of 64, and `turul-http`'s part in its ADR-005. It proposes no handler limit and does not bound plain `spawn`, both narrower than the direction given. Still proposed. |
| 2026-12-26 | Approved by the maintainer: the figures that decide a comparison and the timing of held-stream events, for campaigns after this date; an optional limit on waiting name lookups. |
| 2026-12-26 | After a second review, passed on by the maintainer: native name lookups are bounded at 64, configurable; the interval method of each comparison is named; admission gains HTTP handler and outbound limits and renames the task limit `max_reserved_tasks` (proposed); the open questions gain the waiting lookups, the deciding metrics and the held-stream timing. |
| 2026-12-25 | Performance ratios are judged pass, fail or inconclusive by their confidence interval, with the limits unchanged. The maintainer's decision. |
| 2026-12-25 | The maintainer's approved corrections and amendments: tokio's empty `default` feature allowed; name lookup stated as built; what is built set apart from what is not; the task table is ADR-002 D3's and the check list `conformance::CHECKS`'s; no `Control` worker reserved by rule, its responsiveness mandatory (scheduler requirements 4, 6 and 7, and no budget in requirement 3); soak tiers; evidence retention. The proposed core performance qualification is not adopted, and the fixed-rate criteria stand. Still Proposed, pending review of the wording. |
| 2026-12-24 | The wasm backend is in the facade; no retained-policy setting is separate from the scheduler settings; the planned ADR-011 excludes the adapters `turul-http` decided. |
| 2026-12-24 | The native backend's development default is first-party, and its settings are builder options; nothing is deleted by selecting a default (ADR-009 D10). |
| 2026-12-24 | A WebAssembly backend for the browser and WASI, with HTTP on those hosts, is required before parking. |
| 2026-12-23 | Open questions gain the unapplied corrections and the proposed amendment on performance qualification, soak tiers and evidence retention, which stood in separate documents. TLS stated as staged until the A2A port needs direct TLS. Nothing else is decided. |
| 2026-12-23 | Benchmark strategy: agent workloads, including skills and the AI catalog, designed in a plan document. |
| 2026-12-23 | The criteria of the current performance work are fixed-rate: CPU within 1.03 and p99 within 1.05 of an equally tuned Tokio, one metric at least 5% better for a win, one configuration a runtime across two loads. They replace the throughput target, which waits for a second machine. |
| 2026-12-23 | Performance target stated beside the framework-default gate. |
| 2026-12-22 | Brought into line with ADR-013: no backend features in framework libraries, selection at bootstrap, socket traits in core. |
| 2026-12-22 | A crate is created with its first implementation; the publishable set is stated in ADR-013. |
| 2026-12-22 | Backends and their selection: any number of backends and policies, chosen by the application and never by a feature; ADR-013 proposed for the facade and core. |
| 2026-12-22 | Linux ARM64 validation added as a milestone between parking and framework migration; recorded and deferred. |
| 2026-12-22 | Runtime defaults: Turul Native is the intended default of the application-facing A2A and MCP crates, subject to the gate; shared and protocol libraries enable no backend; nothing switches before the gate passes. |
| 2026-12-24 | Confirmation: p50 joins p99, ratios are judged as measured with their intervals, and Tokio's unstable settings are not part of the gate. The maintainer's decision. |
| 2026-12-22 | Native runtime: backend, scheduler candidate and retained policy are set apart, and what a selected default deletes follows ADR-009 D10. |
| 2026-12-21 | The transport foundation (`turul-http`, `turul-sse`, the hyper adapter and ADR-003) is owned by the `turul-http` repository, which depends on this repository's runtime crates. The dependency directions and rules stated here for HTTP and SSE are unchanged and are gated there. |
| 2026-12-25 | Confirmation: the current performance work makes two comparisons, default against default on a combined workload with each workload within limits, and native profiles against tuned stable Tokio, recommended only once they pass unpinned. They replace one configuration a runtime for every workload. The maintainer's decision. |
| 2026-12-27 | Execution environments and providers: classes, environments and resource requirements are kept apart, as architecture only; required by the maintainer. |
| 2026-12-27 | The M7 scheduling requirements are marked as requirements, with what native has of them today. |
| 2026-12-27 | The runtime's and a scope's places for reserved work are decided (ADR-002 D11): `spawn` uncounted, a count and no semaphore. The maintainer's approval. |
| 2026-12-27 | Confirmation: three comparisons reported apart (out of the box, competitive stable, research with unstable settings), where computing runs stated with each result. The maintainer's direction. Proposed with it and awaiting review: a profile beats stable Tokio only against the best stable arrangement measured. |
| 2026-12-27 | Confirmation: how application runs are scored and when a comparison is refused. No limit changes. |
| 2026-12-28 | `spawn_blocking` is decided and not yet built (ADR-002 D12): the sketch's signatures, the bounds and the name-lookup row follow. The maintainer's instruction. |
| 2026-12-28 | `spawn_blocking` is built (ADR-002 D12): the sketch's `Backend` method, the bounds and the name-lookup row follow. |
| 2026-12-28 | Confirmation: three comparisons are mandatory and each is reported in full: out of the box, by profile against Tokio's defaults (new), and competitive. Experimental Tokio is a control beside them. No limit changes. The maintainer's instruction. |
| 2026-12-28 | Confirmation: what a row of an application campaign must carry; rows without it are historical and provisional. No limit changes. The maintainer's instruction. |
| 2026-12-29 | Confirmation, scoring rules 3: declared arms, binary and settings given, whole streams, every operation of a load, no aborted request, workload version 3 exactly; computing calls decide at the same limit |
| 2026-12-29 | Confirmation: workload version 4, without client notifications in the MCP and combined loads, for all three comparisons (maintainer) |
| 2026-12-29 | A2A's ported release is 0.4: 0.3.0 is taken by other work. Superseded the same day: one 0.3.0 release carries the port (maintainer) |
| 2026-12-29 | `mpsc` gains `try_send` and `try_recv` (maintainer) |
| 2026-12-29 | Milestones and adoption (maintainer): `turul-a2a` 0.3.0, `turul-mcp-framework` 0.5.0 and `turul-rt`/`turul-http` 0.1.0 are internal development milestones and nothing is published. Framework integration may begin, experimentally, once Tokio baselines of the frameworks are recorded; the Linux ARM64 validation and the performance qualification are required before final adoption and do not block integration. Production defaults are unchanged until qualification |
| 2026-12-29 | Confirmation: a row that answered more than 1.02 times its offered rate is refused. Found when connection attempts dropped at the start of a load outlasted the warm-up. No limit changes. |
| 2026-12-30 | Confirmation: `mcp-stream`, streamed MCP replies, joins the scored loads (maintainer) |
| 2026-12-30 | Confirmation: multicore scalability is screened beside the four-worker comparison (maintainer) |
| 2026-12-30 | Confirmation: how the measured window is set is named, and every generator of a run measures one window; the scripts had run `DURATION=8` or `6`, which measure 3.5 or 1.5 s |
| 2026-12-30 | Browser-local and standalone WASI servers kept as future deployment models, with today's blockers (maintainer) |
| 2027-01-02 | What is built brought up to date; settled and open parts listed for review. No decision or status changed. |
