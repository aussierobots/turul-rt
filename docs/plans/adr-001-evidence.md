# ADR-001 evidence

Supporting material for [ADR-001](../adr/ADR-001-shared-runtime-transport-durable-execution.md).

Baseline facts ADR-001 relies on, where each was checked, what is still unverified, and how the external review was handled. Checked against turul-a2a `83e9a6d` (2026-11-20, v0.2.16) and turul-mcp-framework `dc8a74e` (2026-11-29, turul-mcp-server 0.4.26), and against dependency sources at the versions locked in turul-a2a’s `Cargo.lock`.

## Baseline facts

| Fact | Where checked |
| --- | --- |
| A2A has 983 `#[tokio::test]` (944 under `crates/`); MCP has 1,541 (983 under `crates/`, rest in `tests/` and `tests-ext-tasks/`) | grep across each repository |
| 32 A2A tests use `start_paused = true`, all relying on auto-advance: `cancellation_tests.rs` 17, `send_mode_tests.rs` 9, `executor_liveness_tests.rs` 6; MCP uses no paused time; 2 MCP tests use `multi_thread` | grep |
| A2A public tokio types: `ExecutionContext.cancellation`; `server::in_flight::InFlightHandle`; `TaskEventBroker::subscribe` | `turul-a2a/src/executor.rs`, `server/in_flight.rs`, `streaming/mod.rs` |
| MCP public tokio types as listed in `adr-001-impact.md`, plus `pub use tokio` in the server prelude | `turul-mcp-server/src/prelude.rs` line 52, `session.rs` (`McpSession`, `SessionManager`), `task/tokio_executor.rs`, `cancellation.rs`; `turul-http-mcp-server/src/sse.rs`, `mcp_session.rs`, `stream_manager.rs`; `turul-mcp-client/src/client.rs`, `transport.rs` |
| MCP has no stdio transport (“Stdio transport not yet implemented”); `tokio::io` is used only to split SSE lines | `turul-mcp-client/src/transport.rs`, `transport/http.rs` |
| MCP client already has a private `rt` module mapping spawn, sleep, timeout and `Instant` to tokio or wasm, with a test that forbids `std::time::Instant` | `turul-mcp-client/src/rt.rs`, MCP ADR-040 |
| A2A client builds for wasm32 with no runtime and drops `Send` on wasm | A2A ADR-033 |
| A2A client SSE decoder is io-free over a byte stream and handles CRLF split across chunks | `turul-a2a-client/src/sse.rs` |
| All 9 Lambda examples use plain `#[tokio::main]` (multi-thread) | `examples/lambda-*` in both repositories |
| A2A’s Lambda builder clears lease TTL and stall timeout, keeps idle timeout | `turul-a2a-aws-lambda/src/builder_tests.rs` |
| Lease expiry uses wall-clock epoch microseconds (`chrono::Utc::now()`); renewal uses `interval_at` with `MissedTickBehavior::Skip` | `turul-a2a/src/server/liveness.rs` |
| A2A Lambda has an SQS durable executor | `turul-a2a-aws-lambda/src/durable.rs` |
| On the opt-in 2025-11-25 build only, MCP stores SSE events for `Last-Event-ID` resumption | `turul-mcp-session-storage/src/traits.rs`, `dynamodb.rs`; `turul-http-mcp-server/src/stream_manager.rs` |
| A2A serves through `axum::serve`; MCP through hyper 1 `http1::Builder` with `TokioIo` | `turul-a2a/src/server/mod.rs`; `turul-http-mcp-server/src/server.rs` |
| All 60 MCP examples declare their own `tokio` dependency | each example’s `Cargo.toml` |
| `turul-mcp-json-rpc-server` lists `tokio` but its source does not use it | its `Cargo.toml` and `src/` |
| Tokio sync primitives are documented runtime-agnostic except `*_timeout` methods; `tokio::select!` needs no runtime (thread-local RNG) | tokio 1.54.1 `src/sync/mod.rs`, `src/macros/support.rs`, `src/runtime/context.rs` |
| hyper 1.12 depends on tokio non-optionally with `sync` only; outside crates can implement `hyper::rt::Sleep` | hyper 1.12.0 `Cargo.toml`, `src/rt/`; hyper-util 0.1.21 `src/rt/tokio.rs` |
| axum 0.8.9’s default `tokio` feature enables `tokio/net`, `rt`, `macros` and hyper-util; `axum::serve` requires it | axum 0.8.9 `Cargo.toml`, `src/serve/` |
| reqwest 0.13.5 depends on tokio `net` on every target except wasm32 with `target_os` `unknown` or `none` | reqwest 0.13.5 `Cargo.toml` |
| aws-smithy-runtime 1.11.3 depends on tokio non-optionally with no features; `rt-tokio` optional; aws-config’s default client pulls hyper 0.14 | `Cargo.toml` files; `cargo tree -i hyper@0.14.32` |
| aws-smithy-async 1.2.14 `Sleep::new` accepts any `Future + Send + Sync + 'static` | `src/rt/sleep.rs` |
| lambda\_runtime 1.5.0 requires tokio and offers `run_concurrent` for `AWS_LAMBDA_MAX_CONCURRENCY` > 1 | `Cargo.toml`, `src/lib.rs` |
| sqlx 0.9.0 has `runtime-smol`, built on async-io | `Cargo.toml` of sqlx and sqlx-core |
| A2A declares Rust 1.94, edition 2024; MCP declares edition 2024 and no MSRV | workspace `Cargo.toml` files |

MCP 2026-07-28 and the tasks extension:

| Fact | Where checked |
| --- | --- |
| `turul-mcp-server` default features are `http`, `sse`, `protocol-2026-07-28`; `protocol-2025-11-25` is opt-in and is the only path to `turul-mcp-task-storage` | `crates/turul-mcp-server/Cargo.toml` |
| The 2026-07-28 build removes protocol sessions, `Mcp-Session-Id`, GET streams, `DELETE` and `Last-Event-ID` resumption, keeps SSE responses to POST and `subscriptions/listen`, and closing a response stream cancels the request; it performs no session-storage operation | MCP ADR-041 |
| Tasks moved out of core into the `io.modelcontextprotocol/tasks` extension (SEP-2663): polling via `tasks/get`, new `tasks/update`, no `tasks/list`; `notifications/tasks` rides `subscriptions/listen` | `docs/plans/2026-07-28-spec-compliance.md`, MCP ADR-028 |
| The server’s tasks extension creates the task and spawns its worker with `tokio::spawn` | `crates/turul-mcp-server/src/ext_tasks.rs` (`create_and_spawn`) |
| `TaskStore` implementations: in-memory, DynamoDB, Postgres, SQLite, with a parity suite | `crates/turul-mcp-ext-tasks/src/v2026_07_28/` |
| Tasks on Lambda are deferred; option T1 persists the task and self-invokes the function asynchronously to run the worker | MCP ADR-035 §5 |
| Task handles are not bound to a principal: the handlers take no caller context and stores key on `task_id` alone (recorded gap) | `docs/plans/2026-07-28-spec-compliance.md`, state-handle rows |
| Multi-round-trip input before task creation is a missing capability; input during execution works via `tasks/get` and `tasks/update` | `docs/plans/2026-08-15-mrtr-task-composition.md` |

## Not verified

- Whether `axum::Router` (default features off), hyper 1 and rustls compile for wasm32-unknown-unknown and wasm32-wasip2.
- Whether AWS SDK credential providers, retries and refresh run without a tokio runtime once `rt-tokio` and `default-https-client` are off.
- Whether `CLOCK_MONOTONIC` advances across a Lambda freeze, and whether Managed Instances freeze.
- Whether Lambda’s Firecracker kernel permits io\_uring.
- Current wasi:http tooling and the `worker` crate’s support for streamed responses.
- Whether `turul-jwt-validator`’s `rust_crypto` feature builds for wasm32.
- That sqlx `runtime-smol` works when async-io is driven by a non-smol executor.
- Close and drop semantics of `async-channel` 2.5 against tokio’s mpsc.
- The memory size that gives one full vCPU on Lambda (1,769 MB is from memory).
- Reference counts are grep-based approximations; neither workspace was built for this ADR.

## External review disposition

A ChatGPT review on 2026-12-19 worked from the review brief only: it could not reach either repository, the crate sources or the ADR itself, so it marked all repository facts unverified. Those facts are verified above. Its design findings were handled as follows.

| Review finding | Disposition | Section of ADR-001 |
| --- | --- | --- |
| Global `OnceLock` makes runtime ownership process-wide | Adopted: instance `RuntimeHandle`, process default as facade | Runtime contract |
| Thread-local test override does not follow migrating tasks | Adopted: handle stored in task context | Runtime contract |
| Object safety of the backend trait | Already met; made explicit: erased `Backend`, generic API on the handle | Runtime contract |
| `MaybeSend` alone is incomplete | Adopted: per-target future aliases, trybuild fixtures | Runtime contract, Confirmation |
| Browser cannot listen for inbound HTTP | Adopted: three levels of server support | Decision drivers, Host capabilities |
| hyper and axum are not common across hosts | Agreed: hyper native only behind one `Handler` contract | HTTP and streaming contract |
| Stateless profile cannot preserve all semantics | Adopted: per-framework execution profiles, checked at build | Host capabilities |
| AWS SDK off tokio unproven | Adopted: provider matrix, fallback own clients | Dependency policy |
| Dependency-free and runtime-free are different | Adopted: two definitions with CI criteria | Decision drivers, Dependency policy |
| Lambda replacement needs more than a polling loop | Adopted: compatibility contract, RIE and real Lambda tests | Dependency policy, ADR-010 |
| Boxed future is not automatically the task allocation | Adopted: measured, not claimed | Runtime contract |
| Thread-per-core imbalance; local tasks cannot be stolen | Adopted: injection queue, stealing, local affinity | Native runtime |
| Shared reactor contention | Adopted: measured choice in ADR-009 | Native runtime |
| Cached clocks go stale | Adopted: precise `now()`, coarse clock internal only | Time model |
| Budget cannot pre-empt; no blocking facility | Adopted: execution classes, `spawn_blocking` | Runtime contract, Native runtime |
| Implementing all primitives at once | Adopted: mature crates first | Synchronisation and cancellation |
| Broadcast is not replay; bound memory | Adopted: bounded ring, lag resumes from durable cursor | Synchronisation, HTTP rule 4 |
| Tokio oracle insufficient | Adopted: invariants, loom, property, Miri, cancellation, soak | Synchronisation and cancellation |
| Auto-advance unsafe with real I/O | Adopted: manual first, auto only with no I/O source | Time model |
| WASI HTTP needs its own client | Adopted | HTTP and streaming contract |
| Browser CORS and credentials | Adopted | HTTP rule 7 |
| Invocation-scoped task groups | Adopted: `TaskScope` | Runtime contract |
| Separate tokio removal from the scheduler milestone | Adopted: M3 reference backend, M7 scheduler | Native runtime, Milestones |
| 1.0 only after all adopters exercise it | Adopted | Versioning rule 2 |
| Benchmarks need tail latency, overload, soak | Adopted | Confirmation |
| Tracing, shutdown, signals, DNS, memory bounds, MSRV, platforms, unsafe policy | Adopted | Cross-cutting concerns |
| Isolate user tools from protocol infrastructure | Adopted: driver 5, `Control` and `User` classes | Decision drivers, Runtime contract |
| Split `turul-http` into native, web and wasi crates | Deferred: modules first, crates when needed | Architecture overview |
| Questions for the author | Answered where the design could decide; the rest listed | Open questions |

## Tokio features enabled by allowlisted crates

Checked in each crate’s published manifest at the locked version, to test the review’s point that “`sync` only” is a stronger claim than “no runtime features”.

| Crate | Non-optional tokio dependency | Optional features that enable more of tokio |
| --- | --- | --- |
| hyper 1.12.0 | `sync` | none |
| aws-config 1.8.18 | `sync` | `rt-tokio` (`tokio/rt`, default), `credentials-process` (`tokio/process`, default) |
| aws-smithy-async 1.2.14 | `sync` | `rt-tokio` (`tokio/time`), `test-util` |
| aws-smithy-runtime-api 1.12.3 | `sync` | none found |
| aws-smithy-runtime 1.11.3 | no features | `rt-tokio` (`tokio/rt`) |
| aws-smithy-http-client 1.1.13 | no features | `test-util`, `wire-mock` |
| aws-smithy-types 1.5.0 | none (tokio optional) | `rt-tokio` (`rt`, `fs`, `io-util`) |
| aws-sdk-dynamodb 1.116.0, aws-sdk-sqs 1.102.0 | none | `rt-tokio` in their defaults |

Conclusion: with `default-features = false` on aws-config and every `aws-sdk-*` crate, and aws-config’s `credentials-process` off, these crates enable tokio’s `sync` feature only. The credential-process provider therefore needs `rt-tokio`. Not checked: `aws-sdk-sso`, `aws-sdk-ssooidc` and `aws-sdk-sts` (pulled by aws-config’s `sso` feature), which were not in the local crate cache; the CI feature check covers them.

## Second external review disposition

A second ChatGPT review on 2026-12-19 worked from a summary of the revised ADR, not the full text. Its findings were handled as follows.

| Review finding | Disposition | Section of ADR-001 |
| --- | --- | --- |
| Durable execution should sit outside the runtime | Adopted: `turul-task` as a fourth foundation | Decision outcome, Durable execution |
| Store and dispatch can fail independently (dual write) | Adopted: atomic accept with dispatch intent, relay, reconciliation, idempotent acceptance | Durable execution |
| No ownership: duplicate delivery, lost workers | Adopted: conditional claims, leases, generation fencing, recovery policy | Durable execution |
| Cancellation through the store does not stop a running worker | Adopted: requested, observed, completed; local token as the in-process end | Durable execution, Decision outcome 4 |
| Stream disconnect must not cancel accepted durable tasks | Adopted: five lifetimes; disconnect ends request or subscription only | Runtime contract (Lifetimes and scopes) |
| Identity is more than the caller | Adopted: principal, tenant, owner, delegated principal, worker; `TaskAuthorizer` | Durable execution |
| Fix the MCP task-authorisation gap independently | Adopted | Durable execution, Implementation milestones |
| Priority does not protect against futures that never yield; avoid starving user work | Adopted: five classes, weighted priority with a user minimum, reserved control worker (a setting since 2026-12-25), stuck-worker hand-off, responsiveness gate | Runtime contract, Native runtime, Confirmation |
| “`sync` only” is unverified | Verified at manifest level (table above), with the conditions it depends on; CI checks resolved features | Dependency policy |
| Three tokio guarantees; audit dev-dependencies separately; state whether `turul-rt-native` has zero tokio | Adopted: public API, runtime, dependency restriction; separate dev job; `turul-rt`, `turul-rt-native`, `turul-rt-wasm` have no tokio path | Decision drivers, Dependency policy |
| No durable dispatch for wasi hosts | Adopted: external dispatcher or durable profiles unavailable | Host capabilities |
| 2025 lane interoperability | Adopted: kept and maintained on `rt-tokio`; deprecation only after an interoperability review | Decision drivers, Risks, Open questions |
| SQS versus Lambda self-invocation | Adopted: SQS as reference, self-invocation as alternative profile | Durable execution, ADR-010 |
| Not every capability is checkable at compile time | Adopted: structural at compile time, environmental at start-up | Host capabilities |
| Count of references underestimates migration | Adopted: classified M0 inventory | `adr-001-impact.md` |
| Cross-host streaming conformance | Adopted | Confirmation |
| Stateless protocol is not stateless application | Adopted | Context |
| Milestones M0 to M8, M7 failure does not undo the rest | Adopted | Implementation milestones |
| Follow-on ADR list | Adopted as ADR-002 to ADR-012, numbered per the turul ADR convention | Open questions and follow-on ADRs |

## Crate name availability on crates.io

Checked 2026-12-19 with the read-only API (`GET https://crates.io/api/v1/crates/<name>`). A control name (`serde`) returned 200, so a 404 means the name is unclaimed at the time of the check. Not a reservation: names can be taken before publishing.

| Crate | HTTP status |
| --- | --- |
| turul-rt, turul-rt-macros, turul-rt-native, turul-rt-tokio, turul-rt-wasm | 404 (unclaimed) |
| turul-http, turul-sse, turul-task, turul-lambda-runtime, turul-aws | 404 (unclaimed) |

Crates are `publish = false` until release. Re-check immediately before the first publish.

## Workflow action references

Checked 2026-12-19 against the GitHub API (read-only). `.github/workflows/ci.yml` uses:

| Reference | Ref checked | Commit |
| --- | --- | --- |
| `actions/checkout@v5` | tag `v5` | fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09 |
| `dtolnay/rust-toolchain@stable` | branch `stable` | e3de266d830a87de7ef0d2a8fd0427848d6e58f1 |
| `taiki-e/install-action@v2` | tag `v2` | 17db32337b3715288dea8304bf85edea507ed2df |

## Streaming terminology, checked against the published specifications (2026-12-20)

| Claim | Source |
| --- | --- |
| Streamable HTTP of MCP 2026-07-28 is POST-only: every client JSON-RPC message "MUST be a new HTTP POST request"; the GET stream endpoint and protocol-level sessions are removed; a server that supports only this revision answers GET or DELETE with 405 | modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http, "Sending Messages", revision notes, "Earlier Streamable HTTP Revisions" |
| `Mcp-Method` (all requests) and `Mcp-Name` (`tools/call`, `resources/read`, `prompts/get`) are required on POST, "REQUIRED for compliance"; `MCP-Protocol-Version` is required on every POST | same page, "Request Metadata", "Standard Request Headers", "Protocol Version Header" |
| The HTTP+SSE transport of 2024-11-05 is deprecated since 2025-03-26; new implementations SHOULD NOT adopt it | same page, "HTTP+SSE Transport (2024-11-05)" |
| A2A HTTP+JSON binding streams with `POST /message:stream` and `POST /tasks/{id}:subscribe`, answered with `text/event-stream`; the JSON-RPC binding streams `SendStreamingMessage` and `SubscribeToTask` as SSE over the one JSON-RPC endpoint | a2a-protocol.org/latest/specification, sections 11.3.1, 11.3.2, 11.7, 6.2, 9.1, 9.4.2, 9.4.6 |
| Not verified: A2A section 5.3 (Method Mapping Reference) was not read; the paths above come from sections 11.3 and 11.7. | |
| Discrepancy for the turul-a2a owner: turul-a2a ADR-008 lists `GET /tasks/{id}:subscribe`, and the latest specification says `POST`. Which A2A version turul-a2a 0.3 targets decides; this repo does not touch turul-a2a. | turul-a2a `docs/adr/ADR-008-lambda-adapter-and-streaming-coordination.md`, line 44 |
