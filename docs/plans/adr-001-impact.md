# ADR-001 impact

Supporting material for [ADR-001](../adr/ADR-001-shared-runtime-transport-durable-execution.md).

What ADR-001 changes in each framework’s public API, how much internal code moves, and how each tokio-coupled dependency is handled. Native trait signatures do not change; `MaybeSend` is `Send` there.

## turul-a2a 0.2.16 to 0.3

| Item | Today | After | Adopter impact |
| --- | --- | --- | --- |
| `ExecutionContext.cancellation` (`executor.rs`) | `tokio_util::sync::CancellationToken` | `turul_rt::CancellationToken` (same method names) | Executors that name the type change one `use` |
| `server::in_flight::InFlightHandle` | pub `cancellation: CancellationToken`; `set_spawned`/`take_spawned` with tokio `JoinHandle<()>` | `turul_rt` types, `#[doc(hidden)]` | None expected: only `turul-a2a-aws-lambda` uses `InFlightRegistry::new()` |
| `streaming::TaskEventBroker::subscribe` | `tokio::sync::broadcast::Receiver<()>` | `turul_rt::sync::broadcast::Receiver<()>` | None expected: the Lambda crate only calls `new()` |
| `AgentExecutor`, storage traits | `Send` futures via `async_trait` | `MaybeSend` futures | None on native |
| `A2aServerBuilder` | No runtime parameter; `build()` errors without a tokio runtime | `.runtime(handle)`; error names a missing turul-rt backend | Tests that match the error text |
| axum | Default features (includes `tokio`) | `default-features = false`; `into_router()` still returns `axum::Router` | None |
| Features | none for runtime | `rt-native`, `rt-wasm`, `rt-tokio`; `grpc` implies `rt-tokio` | `default-features = false` users choose a backend |

## turul-mcp-framework 0.4.x to 0.5

Scope rule: items reachable from the default `protocol-2026-07-28` build and the tasks extension are ported to `turul-rt`. Items used only by the opt-in `protocol-2025-11-25` lane (sessions, GET streams, `Last-Event-ID`, the 2025 task runtime and `turul-mcp-task-storage`) are moved behind that feature, which implies `rt-tokio`; they are not ported.

| Crate | Item | Lane | After | Adopter impact |
| --- | --- | --- | --- | --- |
| `turul-mcp-server` | `prelude::tokio` (`pub use tokio`) | Both | Removed | None in-repo: all 60 examples declare their own `tokio` |
| `turul-mcp-server` | Tool, resource, prompt, middleware traits and derive output | 2026 | `MaybeSend` futures; builder gains `.runtime(handle)` | None on native |
| `turul-mcp-server` | `ext_tasks::create_and_spawn` (worker via `tokio::spawn`) | 2026 tasks | Worker runs in a server-owned `TaskScope` or is enqueued on a `WorkQueue`, chosen by profile | None for tool authors |
| `turul-mcp-server` | `tasks/get`, `tasks/update`, `tasks/cancel` handlers (no caller context) | 2026 tasks | Receive `RequestContext` with the principal; stores key tasks by owner | Custom `TaskStore` implementations add an owner column |
| `turul-mcp-ext-tasks` | `TaskStore: Send + Sync`; in-memory, DynamoDB, Postgres, SQLite stores | 2026 tasks | `MaybeSend`; sqlx stores on `runtime-smol` under `rt-native` | Feature selection only |
| `turul-http-mcp-server` | `subscriptions/listen` and POST response streams; server on `hyper_util::rt::TokioIo` | 2026 | `turul-http` native adapter and `turul-sse`; closing a stream closes the request scope | None |
| `turul-http-mcp-server` | `sse.rs`, `mcp_session.rs` broadcast types, `stream_manager::SessionConnections` (the 2025 stateful Streamable HTTP lane; the deprecated HTTP+SSE transport is not carried over) | 2025 | Behind `protocol-2025-11-25` (implies `rt-tokio`) | None for 2026 users |
| `turul-mcp-server` | `McpSession.event_sender`, `subscribe_events()`, `SessionManager::subscribe_all_session_events()`, `start_cleanup_task()` | 2025 | Behind `protocol-2025-11-25` | None for 2026 users |
| `turul-mcp-server` | `TokioTaskExecutor`, `CancellationHandle`, 2025 task runtime | 2025 | Behind `protocol-2025-11-25`; 2026 code uses `turul_rt::CancellationToken` | None for 2026 users |
| `turul-mcp-client` | `stream_handler() -> tokio::sync::MutexGuard`; `transport::EventReceiver`, `StreamHandler::set_receiver`, `set_response_sender` | Both | `turul_rt` mutex and mpsc types | Code that names the types |
| `turul-mcp-client` | Private `rt` module; `tokio::io` SSE line splitting | Both | `turul-rt-wasm` and `turul-sse` | None |
| `turul-mcp-aws-lambda` | `lambda_http` handler; Tasks on Lambda deferred (ADR-035 §5) | 2026 | `turul-lambda-runtime`; tasks via the durable profile and a Lambda `WorkQueue` | Lambda builders gain the tasks extension |

MCP ADR-017’s `TaskExecutor` trait stays: it governs task lifecycle and terminal status, a layer above `turul-rt`.

## Internal migration size

| Framework | Non-test tokio references (approximate) | Tests | Notes |
| --- | --- | --- | --- |
| turul-a2a | \~140 across `turul-a2a`, `turul-a2a-aws-lambda`, `turul-a2a-client`; includes `tokio::spawn` 21, `tokio::time::sleep` 39, `tokio::select!` 7, `tokio::time::Instant` 8 | 983 `#[tokio::test]`; 32 with `start_paused` in 3 files | `interval_at` with `MissedTickBehavior::{Skip, Delay}` in lease renewal needs conformance tests first |
| turul-mcp-framework | \~170 across 7 crates, of which `turul-mcp-task-storage` (\~54) is 2025-lane only and drops out of scope; the rest is server \~38, http server \~34, client \~32 plus `turul-mcp-ext-tasks` | 1,541 `#[tokio::test]`; 2 `multi_thread`; no paused time; 2025-lane tests stay on the tokio backend | Exact 2026-only count to be measured with the 2025 feature off |

Reference counts estimate size only. The M0 inventory classifies dependence by kind, because one public type that exposes a runtime networking type can cost more than dozens of `tokio::spawn` calls:

| Measurement | Tells us |
| --- | --- |
| Public-API tokio types, per crate and feature set | Breaking changes |
| Tokio paths in procedural-macro output | Hidden breaks in user code |
| References reachable in the stateless production builds (2025 feature off) | Real production migration scope |
| References in 2025-lane-only code | Removable from scope |
| Networking (`tokio::net`, `TcpStream`, `TokioIo`) | Transport replacement scope (`turul-http`) |
| Time (`sleep`, `interval`, `Instant`, `timeout`) | Runtime abstraction scope, conformance tests needed |
| Synchronisation (`sync::*`, `CancellationToken`) | Primitive replacement scope |
| Spawned background work and its lifetime | Scope and durable-execution design |
| Transitive features enabling tokio `rt`, `time`, `net`, `process`, `fs`, `io-util` | Runtime-independence blockers |
| Tests and examples | Test and documentation effort |

## Dependency audit

| Dependency (locked version) | Tokio coupling | Plan |
| --- | --- | --- |
| hyper 1.12.0 | Non-optional `tokio` with `sync` only; runtime via `hyper::rt` traits | Allowlisted; driven by `turul-rt` |
| hyper-util 0.1.21 | `tokio` feature optional | Runtime-free parts only, or none |
| axum 0.8.9 | `tokio` default feature adds `tokio/net`, `rt`, `macros` and hyper-util | `default-features = false` |
| reqwest 0.13.5 | Native targets always depend on tokio `net`; wasm backend only for `target_os = "unknown"` or `"none"` | Replaced on native and wasip2 by `turul-http`; usable on wasm32-unknown |
| lambda\_runtime 1.5.0, lambda\_http 1.3.2 | Require tokio `rt`; `run_concurrent` behind `concurrency-tokio` | Replaced by `turul-lambda-runtime` |
| aws-config 1.8.18, aws-smithy-runtime 1.11.3 | smithy-runtime: non-optional tokio, no features; `rt-tokio` and `default-https-client` optional; aws-config defaults pull hyper 0.14 | Features off; `turul-aws` adapter |
| aws-smithy-async 1.2.14 | `AsyncSleep` trait; `Sleep::new` takes any `Send + Sync` future | Implemented on `turul-rt` |
| sqlx 0.9.0 | `runtime-smol` uses `async-io` | `runtime-smol` with the reference backend |
| tonic 0.14 | tokio-bound transport | `rt-tokio` only |
| turul-jwt-validator 0.3.5 | Depends on tokio and reqwest | 0.4 on `turul-rt` and `turul-http` |
| wiremock 0.6.5 | Requires tokio `rt` | Dev-only; tests run on the tokio backend |
| tokio-util 0.7.20, tokio-stream | Wrappers, `StreamReader`, `CancellationToken` | Replaced by `turul-rt` and `turul-sse` |

## Migration items found by M0

These are today's tokio declarations in the pinned framework repositories (turul-a2a `83e9a6d`, turul-mcp-framework `dc8a74e`). They are migration work, not policy breaches: ADR-001's dependency policy describes the end state. Line numbers are as pinned. The first milestone column is the milestone that removes the declaration and the last is the milestone that moves the code behind it. Framework changes are no earlier than M3 (the native backend must work first); where this table says M1 for a framework change it means the framework port that follows the M1 contract, now delivered in M3.

| Crate | Manifest site | Today | Plan | Removed by | Code moves in |
| --- | --- | --- | --- | --- | --- |
| turul-a2a | `Cargo.toml` line 55, `[workspace.dependencies]`: `tokio = { version = "1", features = ["full"] }`; `crates/turul-a2a/Cargo.toml` line 46: `tokio = { workspace = true }` | Full tokio feature set for every member | Depend on `turul-rt`; tokio only through `rt-tokio` | M1 | M1 (A2A 0.3 on runtime handles) |
| turul-mcp-server | Root `Cargo.toml` line 237: tokio `full`; lines 242–243: tokio-stream and tokio-util `full`; `crates/turul-mcp-server/Cargo.toml` line 73: `tokio.workspace = true` in `[dependencies]` | Direct, full-feature tokio in the stateless build | Depend on `turul-rt`; tokio only through `rt-tokio` | M1 | M1 (MCP 0.5 on runtime handles) |
| turul-http-mcp-server | `crates/turul-http-mcp-server/Cargo.toml` line 37: `tokio.workspace = true`; line 40: `tokio-stream.workspace = true` | Direct tokio; server built on `hyper_util::rt::TokioIo` | Drop the direct dependency; transport on `turul-http` | M1 (dependency) | M2 (`turul-http`, `turul-sse`) |
| turul-mcp-session-storage | `crates/turul-mcp-session-storage/Cargo.toml` line 28: `tokio.workspace = true` | Direct tokio | Depend on `turul-rt` | M1 | M1 |

Dev-dependency item, not a migration row. It is reported with the dev-dependency audit:

| Crate | Manifest site | Today | Plan |
| --- | --- | --- | --- |
| turul-mcp-client | `crates/turul-mcp-client/Cargo.toml` line 134, in `[target.'cfg(not(target_arch = "wasm32"))'.dev-dependencies]`: `turul-mcp-server-legacy = { package = "turul-mcp-server", version = "=0.3.47" }` | A published 0.3.47 server is a dev-dependency for one legacy-server probe test | Not a runtime dependency. Recorded in the dev-dependency audit; the frozen crate is the test's oracle, so it stays unless the maintainer decides otherwise |
