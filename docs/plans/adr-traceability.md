# ADR traceability and test audit

Date: 2026-12-20, against revision `225ce09` plus the commits that follow it in `git log`. Scope: ADR-001 (master), ADR-002 and ADR-003, read as the source of expected behaviour. ADR-006 is cited where it amends them. Every ADR is Proposed; nothing here treats an ADR as accepted.

## Method

1. Every requirement in the ADRs' decision, rule, table and Confirmation text was listed and traced to the tests that exercise it. A cited test name that does not exist in the tree was treated as a defect of the ADR, not of the tree: the `scripts` check that found them compared every identifier in the Confirmation sections with the sources.
2. Where code and ADR disagreed the code was read first (and, for hyper, its source at the locked version) before any test or ADR text changed. The discrepancies are in the second part, each with what was investigated and what changed.
3. Mutation: a fault was put into the adapter and the checks that should notice it were run (second part, D3).
4. No assertion was weakened, no scenario removed, and no delay added to make a test pass. Two earlier edits of mine failed that principle and are corrected (D1, D6).

Status words: **Verified** (a test fails if the behaviour breaks, on every backend that implements it), **Partial** (some of it is tested, or on one backend), **Unverified** (the ADR requires it, nothing checks it), **Deferred** (the ADR or the park defers it; nothing is claimed).

Backend columns: ✓ the test runs on that backend; `test backend` the test is backend-independent and runs on a hand-driven backend; `–` not applicable; `no` no test on that backend.

## Test inventory

| Suite | Tests | Backends |
| --- | --- | --- |
| `turul-rt/tests` (handle 8, scope 9, mpsc 9, default handle 1, token 9 + 2 + 1, markers 3, test macro 9, task record 25, executor form 7, executor allocations 1, compile-fail 1) | 85 | test backends (`Manual`, `Ticked`, `Idle`) |
| loom models (`loom_task`, `loom_cancellation`) | 9 + 4 | model checker, wrapped form and token |
| property tests (`token_properties`, `token_differential`, one in `format.rs`) | 1 + 1 + 1 | token: tokio differential; SSE: io-free |
| `turul_rt::conformance::CHECKS` (12) and `STRESS` (3) | run by `turul-rt-tokio/tests/{conformance,stress}.rs` and `turul-rt-native/tests/{conformance,stress}.rs` | tokio and native, each on both flavours |
| `turul-rt-native/tests/tasks.rs`, `allocations.rs` | 24, 1 | native |
| `turul-rt-tokio/tests` (runtime API 9, join handle 1, virtual time 10, workloads 5, differential 1, allocations 1, spawn phases 1) | 28 | tokio |
| `turul_http::conformance::CHECKS` | 25 | tokio and native, each on both flavours (`tokio_conformance.rs`, `native_conformance.rs`) |
| `turul-http/tests/{body,client}.rs`, `hyper/server.rs` | 14, 7, 1 | io-free; client pool on tokio only |
| `turul-sse/tests` (`format.rs`, `stream.rs`) | 23, 7 × 2 backends | format io-free; stream on tokio and native |
| Miri over the socket-free `turul-rt` tests | 70 | single-threaded |
| `benchmarks/soak` | 30 minutes, each backend | tokio and native |

Counts come from `cargo test … -- --list`; re-derive them with the gate commands in `scripts/ci-gates.sh`.

## Part 1. Matrix

### ADR-001

| Ref | Expected behaviour | Tests | Native | Tokio | Status | Gap |
| --- | --- | --- | --- | --- | --- | --- |
| Driver 1a | No turul public interface exposes a tokio type | none by tool; read by hand | – | – | **Unverified** | No public-API report (`cargo public-api`, rustdoc JSON) is run, though the Confirmation table lists one |
| Driver 1b | Without `rt-tokio`, no tokio `rt`, `time`, `net`, `process`, `fs`, `io-util` | `scripts/check-tokio.sh` (with self-test), `check-independence.sh` | ✓ (`turul-http` + `rt-native`: tokio `sync` and the empty `default` only) | ✓ (only `turul-rt-tokio` enables more) | **Verified** | The empty `default` feature is not in the criterion's text (P1) |
| Driver 1c | tokio only through allowlisted crates, `sync` only; `turul-rt`, `turul-rt-native` have none | `cargo deny`, `check-tokio.sh`, `check-independence.sh` (dependency trees, source scan) | ✓ | ✓ | **Verified** | |
| Driver 2 | Speed on A2A and MCP workloads; control stays responsive under load | `benchmarks/runtime-contract` (spawn, wake, channel, timer, cancel, idle memory) | measured (see status document) | measured | **Partial** | No A2A/MCP workload, no responsiveness-under-CPU-load gate; frameworks not ported |
| Driver 3 | wasm32 servers and clients | `cargo check` of `turul-rt`, `-fixtures`, `-sse`, `-http`, `-task` for both wasm32 targets | – | – | **Partial** | Compiles only; no test runs on wasm; `turul-rt-wasm` is a scaffold |
| Drivers 4, 5 | Stateless MCP; durable work survives its host | none | – | – | **Deferred** | `turul-task` is a scaffold (M5) |
| Driver 7 | User work cannot stall control work | `stress_spawn_storm` shows no loss; no latency check | no | no | **Deferred** | Needs classes (ADR-002 D9) and the M7 gate |
| Driver 8 | Small stable public surface | none | – | – | **Unverified** | No `cargo-semver-checks` (Versioning rule 4) |
| Driver 9 | Mature components for parsing, TLS, crypto | `deny.toml`; review | – | – | **Verified** | The SSE decoder is our own (HTTP rule 3); CLAUDE.md now says HTTP parsing, TLS and cryptography come from crates and SSE framing is ours (P5) |
| Decision 11 | `MaybeSend`, `MaybeSync` on user traits | `markers.rs`, trybuild `ui.rs`, `turul-rt-fixtures` on both wasm32 targets | test backend | – | **Verified** | |
| Handles | Cheap clone; several handles coexist; each test owns its runtime | `handle_api::{clones_are_equal_and_separate_handles_are_not,…}`, tokio `runtime_api` | ✓ (`block_on_makes_the_runtime_current`) | ✓ | **Verified** | |
| Task context | `current()` is the running task's handle, on any worker; outside a task, the default | conformance `check_task_context`; `task_record::{a_task_sees_the_handle…,current_panics_with_no_task_and_no_default}`; `default_handle.rs` | ✓ | ✓ | **Verified** | |
| Process default | Set once; a builder picks the backend its features select | `default_handle.rs` | – | – | Set once: **Verified**; builder selection: **Deferred** | Frameworks not ported |
| Task: drop handle | Detaches | `check_detach`; `task_record`, `executor_form`, native `tasks.rs` | ✓ | ✓ | **Verified** | |
| Task: abort | Future dropped by the owning worker; awaiting gives `Cancelled`; no-op on a finished task | `check_abort`, `check_abort_drops_the_future_first`; nine loom models; `tasks.rs` (concurrent aborts, abort racing completion); `executor_form` | ✓ | ✓ | **Verified** | The seven handle mutants cannot be repeated: they were hand edits (ADR-002 D4) |
| Task: panic | Caught as `Panicked`; `panic = "abort"` aborts | `check_panic`, `task_record` panic tests, `executor_form` | ✓ | ✓ | Caught: **Verified**; `panic = "abort"`: **Unverified** | A property of the compiler profile, untested |
| Task: `spawn_local`, `spawn_blocking`, `shutdown(grace)` | As the table | none | – | – | **Deferred** | ADR-002 D9. Shutdown today cancels pending tasks without a grace: tokio `a_task_pending_when_the_runtime_drops_is_cancelled`; native `shutdown_cancels_pending_tasks_and_refuses_new_ones_on_both_flavours`, `a_task_spawned_after_shutdown_is_cancelled`, `a_destructor_that_spawns_during_shutdown_does_not_deadlock` |
| Task: `spawn` may move between workers | Destructor runs on whichever worker drops it | `check_task_context` runs on a multi-thread runtime; nothing asserts a move | ✓ | ✓ | **Unverified** | Documented property, no test |
| Scopes | A scope cancels everything it owns on close or drop; scopes nest | `scope.rs` (9), `check_scope_cancels_on_drop`, `check_scope_nesting`, `stress_cancellation_storm` | ✓ | ✓ | **Verified** | The storm's nested scope was cancelled before use until review found it (D5) |
| Lifetimes | Request scope ends on client disconnect or deadline and cancels request work only; service `shutdown(grace)` drains requests | HTTP `disconnect_*`, `deadline_answers_503`, `graceful_shutdown_*`, `shutdown_*` | ✓ | ✓ | **Verified** for the transport | Subscription and durable lifetimes: **Deferred** (frameworks, M5) |
| Stream close vs durable task | Closing a response stream never cancels an accepted durable task | `disconnect_leaves_work_outside_the_request_running` | ✓ | ✓ | **Verified** at the transport | The protocol-level case needs `turul-task` |
| Execution classes | `Control`, `User`, `Blocking`, `Cpu`, weighted | none | – | – | **Deferred** | ADR-002 D9, ADR-009 |
| Time: clocks | Monotonic and wall through the handle; no direct `Instant::now` outside backends | `handle_api` clocks, `check_time`; `clippy.toml` (gate) | ✓ | ✓ | **Verified** | |
| Time rule 3 | After a gap all overdue timers fire once, in deadline order | tokio `timers_due_in_one_advance_fire_in_deadline_order` | no | ✓ (paused clock) | **Partial** | No gap test on native; `Interval` is not built |
| Time rule 4 | Signed or leased values re-validated after a gap | none | – | – | **Deferred** | Framework behaviour |
| Virtual time | Manual first; auto-advance later | tokio `virtual_time.rs` (10), `paused-clock-test` example | `Unsupported` by design (ADR-006) | ✓ | Manual on tokio: **Verified**; native and auto-advance: **Deferred** | ADR-008 |
| Sync: `mpsc` | Bounded back-pressure, close on last sender drop, FIFO | `mpsc.rs` (9), `check_mpsc` | ✓ | ✓ | **Verified** (bounded) | Unbounded `mpsc` not built |
| Sync: `oneshot`, locks, `Notify`, `watch`, `broadcast`, `local::*` | As the table | none | – | – | **Deferred** | ADR-007; not built |
| `CancellationToken` | Parent reaches children, never the reverse; eager; surviving descendants | four loom models, `token_properties`, `token_differential` (tokio token as oracle), `token_wakeups`, `token_api`, `check_token` | ✓ | ✓ | **Verified** | The differential test runs on tokio by construction |
| Own-primitive testing rule | Invariants, loom, property, cancellation, Miri, differential | token: all; `mpsc`: tests and conformance only | – | – | **Partial** | `mpsc` is a newtype over `async-channel`; no loom for it by design |
| Native: reference backend | `async-executor`, `async-io` timers and reactor | `turul-rt-native/tests` (conformance 3, tasks 24, allocations 1, stress 1) | ✓ | – | **Verified** | |
| Native: blocking pool | `blocking` crate | none | – | – | **Discrepancy** | Native resolves names on a thread per lookup (ADR-006); ADR-001 still says `blocking` and "on the blocking pool" (P2) |
| Native: default backend gate | Beats tokio by the stated margins | `benchmarks/runtime-contract` | measured | measured | **Partial** | The gate's p99, throughput, memory, 2× overload (10 min) and 24 h soak rows are not met by any measurement here: 30 minutes ran, overload never |
| Scheduler requirements 1–7 | M7 | none | – | – | **Deferred** | |
| Unsafe | Safe Rust only; exception by ADR | `check-lints.sh`, `audit-unsafe.sh`, the compiler (`forbid`) | ✓ | ✓ | **Verified** | Dependencies contain unsafe code; they are inventoried, not judged |
| HTTP contract | `Handler`, `HttpClient`, `Body` (http-body 1, demand-driven) | `body.rs`, conformance (`back_pressure_reaches_the_producer`, `streaming_echo_larger_than_the_channel`) | ✓ | ✓ | **Verified** | One host adapter exists |
| HTTP rule 1 | Parsing, TLS, crypto from maintained crates | dependency list | – | – | **Partial** | TLS: **Deferred** (ADR-003 D6) |
| HTTP rule 2 | Limits enforced in `turul-http`, the same on every host | `body_and_header_limits`; `format.rs` event limit | ✓ | ✓ | **Partial** | Head at its limit and `max_headers` untested; one host |
| HTTP rule 3 | The decoder reads the chunks of any response body, POST included; no `EventSource` | `format.rs` (property: any split decodes alike); `stream::a_post_request_is_answered_with_an_event_stream` | ✓ | ✓ | **Verified** | The POST test was missing until this audit (D9) |
| HTTP rule 4 | Bounded send buffer; a slow client is disconnected after a grace | `a_client_that_stops_reading_is_cut_off_and_sees_an_error_not_a_clean_end` | ✓ | ✓ | **Verified** | |
| HTTP rule 5 | Terminology and ownership | documentation; no protocol type in the library sources (`check-independence.sh`) | – | – | **Verified** (mechanical part) | |
| HTTP rule 6 | Host stream-duration cap; end before it | none | – | – | **Deferred** | `HostCapabilities` (ADR-004) |
| HTTP rule 7 | CORS and browser credentials | none | – | – | **Deferred** | |
| HTTP rule 8 | axum usable, never required | none | – | – | **Deferred** | |
| HTTP table | Native: hyper 1, HTTP/1.1, TLS; Lambda, Workers, wasi, browser adapters | HTTP/1.1 via conformance | ✓ | ✓ | HTTP/1.1: **Verified**; HTTP/2, TLS, other hosts: **Deferred** | ADR-001's table presents rustls and `HostCapabilities` without a staging mark (P4) |
| Host capabilities, profiles, durable execution, Lambda, AWS | M4 to M6 | none | – | – | **Deferred** | |
| Dependency criteria 1–5 | API report; runtime-free; restricted; feature isolation; behaviour | see Drivers 1a to 1c | | | 2, 3: **Verified**; 1: **Unverified**; 4: **Partial** (some combinations of `turul-http` and `turul-sse`); 5: **Deferred** | |
| Cross: shutdown order | Stop accepting, close request scopes, flush SSE, cancel after grace | `graceful_shutdown_completes_requests_in_flight`, `shutdown_grace_expiry_cancels_what_is_left`, `shutdown_ends_watching_streams`, `shutdown_closes_the_listener`, `stream::shutdown_ends_a_stream_cleanly` | ✓ | ✓ | **Verified** | |
| Cross: panics | Captured per task; a `Control` panic logged | capture as above | ✓ | ✓ | Capture: **Verified**; logging: **Deferred** | No log sink exists |
| Cross: memory bounds | Every queue, channel, buffer, map has a limit and a stated overflow | bounded: body and SSE channels, decoder (1 MiB by default), head and body, connections (1,024 by default); soak resident memory flat | ✓ | ✓ | **Partial** | One resolver thread per lookup; per-connection scratch buffer; executor queue unbounded; pool keys never removed |
| Cross: DNS | Never blocks a worker | `a_host_name_resolves_and_connects` | ✓ | no | **Partial** | tokio resolves through its own blocking pool, untested here |
| Cross: tracing, metrics, signals | `spawn` instruments; `RuntimeMetrics`; signals in the host adapter | none | – | – | **Deferred** | `Interval`, tracing, `RuntimeMetrics` have no follow-on ADR (P3) |
| Cross: platforms, MSRV | macOS aarch64; MSRV 1.94 | every gate runs on fig; `cargo +1.94 check --workspace --locked` | ✓ | ✓ | macOS, MSRV: **Verified**; Linux, x86_64, Lambda: **Deferred** | |
| Confirmation: cross-host streaming | Chunk splitting, slow consumer, disconnect, mid-stream cancel, event size, duration cap | `format.rs`, `stream.rs`, HTTP conformance | ✓ | ✓ | **Partial** | One adapter; no duration-cap test |
| Confirmation: backend conformance | All backends pass | conformance on both | ✓ | ✓ | **Verified** | |
| Confirmation: durable, framework, host e2e, start-up, AWS | | none | – | – | **Deferred** | |
| Versioning rules | `Backend` gains methods with defaults; `cargo-semver-checks` | `Backend::executor` has a default body | – | – | Default bodies: **Verified** by build; semver-checks: **Unverified** | |

### ADR-002

| Ref | Expected behaviour | Tests | Native | Tokio | Status | Gap |
| --- | --- | --- | --- | --- | --- | --- |
| D1 | Two forms; the executor form spawns the `Body` on the lent executor; a backend that stopped returns `None`, so wrapped tasks are dropped | native `tasks.rs`, `a_task_spawned_after_shutdown_is_cancelled`; `executor_form.rs`; wrapped form by conformance on tokio and `task_record` | ✓ | wrapped form ✓ | **Verified** | |
| D1 allocations | Executor form in [1.0, 1.1) blocks per spawn; wrapped form in [2.0, 2.1) | `turul-rt/tests/executor_allocations.rs`; `turul-rt-native/tests/allocations.rs` (1.0334); tokio `allocations.rs` | ✓ | ✓ (three per spawn, accepted) | **Verified** | Measured on an undriven current-thread runtime, so spawns under running workers are unmeasured |
| D1 rule 2 | A backend must be able to drop its executor with tasks pending | `executor_form::dropping_the_executor_cancels_pending_tasks_and_drops_their_futures`; native deadlock test | ✓ | – | **Verified** | The rule now covers any backend that stores tasks (P6), not only the executor form |
| D1 features | `executor` is off for tokio users and absent on wasm32 | wasm32 gates build without it; `check-independence.sh` tree of `turul-rt` | ✓ | ✓ | **Partial** | No gate builds `turul-rt` alone with and without the feature on the host |
| D2 | `Body`: handle installed on every poll, panic caught, future dropped with the handle installed, panic in a destructor discarded | `a_future_dropped_by_an_abort_sees_its_runtime_handle`, `shutdown_cancels_…`, `an_aborted_task_is_dropped_with_its_handle_current`, `a_task_dropped_by_its_backend_is_dropped_with_its_handle_current`, `a_destructor_that_panics_on_abort_does_not_escape_the_backend` | ✓ | ✓ | **Verified** | |
| D3 | `JoinHandle` table: await, abort, finished, racing, twice, drop, `is_finished`, panic, waker, auto traits | `task_record` (25), `tasks.rs` (24), `executor_form` (7), nine loom models (wrapped form), `markers.rs` | ✓ | ✓ (wrapped form) | **Verified** | The executor form has no loom model: loom cannot model `async-task` |
| D4 | The five states and their invariants | `tasks.rs`, `executor_form`; Miri on the single-threaded part | ✓ | – | **Partial** | The seven mutants are hand edits, not kept; concurrency of the states is checked by native tests only, not by Miri or loom |
| D5 | `JoinError`, `PanicPayload` | `task_record` (display, panic message, resume, `Send + Sync`) | test backend | test backend | **Verified** | |
| D6 | Token semantics | as ADR-001 | ✓ | ✓ | **Verified** | Deep nesting recurses; `child_token` prunes on every push, O(live children) (recorded in the review) |
| D7 | `MaybeSend`, `MaybeSync`, `BoxFuture` | `markers.rs`, trybuild, wasm32 fixtures | – | – | **Verified** | |
| D8 | One conformance table, every backend runs all of it | `CHECKS` (12) | ✓ | ✓ | **Verified** | |
| D9 | Classes, `spawn_local`, `spawn_blocking`, `capabilities`, `shutdown(grace)` staged | none (not built) | – | – | **Deferred** | Stated as deferred in the ADR |
| D10 | Cooperative budget: open | none | – | – | **Deferred** | A task that never yields starves its worker on both backends; no test shows it. Open for Nick |
| Dependencies | `async-executor`, `parking_lot` gated by target and feature | `cargo deny`, gates | ✓ | ✓ | **Verified** | |
| Exit | All gates pass | `scripts/ci-gates.sh` | | | see status document | |

### ADR-003

| Ref | Expected behaviour | Tests | Native | Tokio | Status | Gap |
| --- | --- | --- | --- | --- | --- | --- |
| D1 | `turul-http` has no hyper or socket by default; `hyper` adds the adapters; no `hyper-util`, no `h2`; safe Rust | `check-independence.sh` (no hyper without the feature), `check-tokio.sh`, `cargo deny`, wasm32 gates for the io-free parts | ✓ | ✓ | **Verified** | |
| D1a | HTTP/2 is future work | none | – | – | **Deferred** (decided) | |
| D2 | `http` types, re-exported | compile | – | – | **Verified** by build | |
| D3 | `Body`: three constructors; channel capacity counts frames; back-pressure; `closed()`; `collect(limit)`, `limited`; trailers; `BodyError` | `body.rs` (14); `back_pressure_reaches_the_producer`; `disconnect_*` | ✓ | ✓ | **Verified** | Trailers are tested on the body, not across an HTTP/1.1 connection |
| D4 | `RequestContext`: request id, spawn on the request scope, `cancelled()`, `shutdown()`, deadline, remote address | `a_request_context_spawns_on_its_scope_and_sees_cancellation`, `stream_producer_outlives_the_handler`, `disconnect_cancels_the_request`, `deadline_answers_503`, `shutdown_ends_watching_streams`, `a_handler_cannot_cancel_the_servers_shutdown`, the `peer` route of the conformance handler; ids: `a_server_answers_each_request_with_a_distinct_id` | ✓ | ✓ (ids: tokio only) | **Verified** | |
| D5 | The request scope is cancelled when the handler future and the body are both dropped, at the deadline, or when the grace expires; the half-close rule; what is not detected; a handler panic is answered `500` before the head and isolated after it | the named checks below | ✓ | ✓ | see rows below | |
| D5 before dispatch | No handler starts for a client that sends nothing or part of a head | `disconnect_before_dispatch` (asserts `started == 0`) | ✓ | ✓ | **Verified** | |
| D5 handler panic | `500` while the head is unsent (panic in the call, on first poll, after yielding); what the handler owned is dropped and its request scope cancelled; the server carries on | `handler_panic_answers_500_and_the_server_keeps_serving` | ✓ | ✓ | **Verified** | |
| D5 panic after the head | The head stays 200, the body does not end as a completed one, another client's connection and new connections are unaffected; a panicking producer task fails its body | `panic_after_the_head_is_sent_ends_only_that_connection` | ✓ | ✓ | **Verified** | The body-panic half passes with and without the adapter's own handling, because the task wrapper already contained it: a regression guard. The producer-panic half failed first (the body ended as complete) and now passes, with `a_sender_dropped_by_a_panic_fails_the_body_and_any_other_drop_ends_it` |
| D5 request and close together | Handler may or may not start; if it starts it is dropped | `request_and_close_arrive_together` | ✓ | ✓ | **Verified** | Both outcomes are legal by hyper's code; a test cannot force either (D1) |
| D5 during handler | Handler dropped; neighbours unaffected | `disconnect_during_handler` | ✓ | ✓ | **Partial** | "Neighbours unaffected" is checked only afterwards (`/hello` still answers), not by keeping half the wave connected |
| D5 during request body | Truncated body never read as complete | `disconnect_during_request_body` | ✓ | ✓ | **Verified** | |
| D5 during response stream | Producer ends, stream stops growing | `disconnect_during_response_stream` | ✓ | ✓ | **Verified** | The producer ends because `send` fails, not because the scope cancels (D3) |
| D5 scope tasks | Tasks on the request scope drop with the client | `disconnect_cancels_the_request` | ✓ | ✓ | **Verified** | Killed by the mutation of D3 |
| D5 outside the scope | Work started with `RuntimeHandle::spawn` is not cancelled | `disconnect_leaves_work_outside_the_request_running` (the work's tick count keeps advancing after the disconnect) | ✓ | ✓ | **Verified** | |
| D5 deadline | `503` and the handler dropped | `deadline_answers_503` | ✓ | ✓ | **Verified** | |
| D5 undetected cases | A pipelined buffered request, an unread request body past hyper's buffer: not detected until the handler or deadline ends the request | none | – | – | **Unverified** | Stated limitations, untested |
| D6 | `Listener`, `Connector` over `futures_io`; TLS staged | conformance on each backend's sockets | ✓ | ✓ | seam: **Verified**; TLS: **Deferred** | |
| D7 | One accept loop; per-request child scope; accept errors retried; `shutdown(grace)` | `graceful_shutdown_completes_requests_in_flight`, `shutdown_grace_expiry_cancels_what_is_left`, `shutdown_ends_watching_streams`, `shutdown_closes_the_listener`, `many_concurrent_connections`, `abrupt` storms; the cap: `connection_cap_rejects_the_excess_and_recovers`, `connection_cap_boundaries` (one, zero, none), `a_server_is_bounded_by_default` | ✓ | ✓ | Shutdown and cap: **Verified**; accept retry and zero grace: **Unverified** | `shutdown` returned with the listener open until the fix of D4 (part 2) |
| D8 | Limits | `body_and_header_limits`; `body.rs`; `format.rs` | ✓ | ✓ | **Partial** | Head at its limit, `max_headers`, `Body::limited` passing trailers |
| D9 | Client: pool keyed by authority; reuse only when open; retry only an unsent request; deadline and cancel; `HttpError` kinds | conformance `pool_reuses_connections`, `client_deadline_and_cancel`; `client.rs` (limit, idle timeout, return to pool, connect error, invalid request) | pool basics ✓ | ✓ | **Partial** | `client.rs` runs on tokio only; the stale-connection retry has no test; `Protocol` and `Body` errors untested |
| D10 | Encoder; decoder (splits, BOM, CR/LF/CRLF, limits); `EventStream` keep-alive, slow-client cut, shutdown end, `closed()` | `format.rs` (23, property tests, linear time on one-byte fragments, bounded default and limit under fragmentation), `stream.rs` (7 on each backend) | ✓ | ✓ | **Verified** | Keep-alive is timed on a real clock; the linear-time check is a wall-clock bound with a margin of more than ten times |
| D11 | One conformance table on every backend | `tokio_conformance.rs`, `native_conformance.rs` (20 checks, both flavours) | ✓ | ✓ | **Verified** | |

## Part 2. Discrepancies, and what was investigated

**D1. The abrupt-disconnect check (revisited as asked).** The original check opened 300 clients in four stages and asserted that every handler that started was dropped. When the stage-3 clients (a complete `GET /pending` and an immediate close) produced no started handlers, I added a 50 ms sleep before the close so the handler would start, and changed the claim to match. That was the failure the principle names: the scenario changed to make the assertion hold, and a delay stood in for synchronisation. What hyper does, from its source (1.13.1): in one pass of `poll_loop` the dispatcher reads the head (`poll_read`), then looks for the end of the stream (`mid_message_detect_eof`); if the client's close is already there it returns an error, and the connection ends before `poll_write` ever polls the handler's future. If the close arrives later, the handler starts and is dropped when the close is seen. Both outcomes are legal, and ADR-003 D5 already says a half-closing client is treated as gone. Resolution: the immediate scenario is its own check (`request_and_close_arrive_together`, no delay, asserts the real contract: whatever started was dropped and nothing is left); the deterministic scenarios are separate checks that hold the connection on a handler-start signal; the part-body scenario moved to its own check (D2).
**D2.** ADR-003's table said "part of a body: no handler starts". False: hyper dispatches on the head, and `/collect` (the route used) had no counter, so the assertion could not see it. Part of a body is now `disconnect_during_request_body`, which counts the handler, asserts it ends, and asserts it never reads a truncated body as complete. `disconnect_before_dispatch` now asserts `started == 0`, which it could not before. ADR-003's row is corrected.
**D3. Mutation.** Leaking the request scope (`mem::forget` of a clone) in the server fails `disconnect_cancels_the_request` and `disconnect_leaves_work_outside_the_request_running`, and passes `disconnect_during_handler` and `disconnect_during_response_stream`. The second pair do not depend on the scope: the handler future is dropped by hyper, and the producer ends because its `send` fails. The ADR's wording ("the producer on the request scope ends") overstated them; the row now says what they prove and points at the check that does cover the scope.
**D4. A bug.** `Server::shutdown` returned with the listener still open when no connection was in flight: the accept loop is cancelled, not awaited, so a connection made straight after was accepted into the backlog and the port could not be rebound. Found by review; `shutdown_closes_the_listener` (a blocking connect, so the runtime cannot close the listener first) failed on both current-thread runtimes before the fix, and passes on all four configurations after it. The conformance table is now 20 checks.
**D5. A test defect.** `stress_cancellation_storm` built `root.child().child()`, so the middle scope was a temporary, cancelled at the end of the statement; the grandchild's tasks were never run. The assertions held anyway. The middle scope is now bound.
**D6. Sleeps as synchronisation.** `graceful_shutdown_completes_requests_in_flight` slept 80 ms for its request to reach the handler, `shutdown_ends_watching_streams` slept 100 ms, `client_deadline_and_cancel` slept 50 ms before cancelling, and my response-stream check slept 100 ms to see a producer "keep sending" that had already ended. Each now waits on a handler-start counter or has no wait. Remaining sleeps are inherent: back-pressure and the stall tests assert that something does not progress, which needs time to pass; the idle-timeout and keep-alive tests measure time itself.
**D7. Stale evidence in ADR-002.** The Confirmation said Miri was planned; it runs (70 tests, `scripts/check-miri.sh`, which also found one test-only cycle). The D8 row said the executor-form tests would move when the native backend landed; they did, and two test-only executor backends remain in `turul-rt/tests`. "Seven mutants were killed" cannot be repeated from the tree. All corrected.
**D8. Overstated evidence in ADR-003.** The Confirmation cited a zero-grace test, an accept-retry test, a boundary test for every limit, and keep-alive on a paused clock; none exists. The known gaps called the SSE tests tokio-only; they run on both. Corrected.
**D9. A missing test.** The decoder is specified for the responses to POST requests (both protocols' streaming operations are POST), but every streaming test used GET. `a_post_request_is_answered_with_an_event_stream` now runs on both backends.
**D10. ADR-006 against ADR-001 and ADR-003.** ADR-006 called the tokio criterion for HTTP on native "open"; ADR-001 allowlists hyper's `sync` use and ADR-003 says so. ADR-006 now says the criteria hold.
**D11. The soak.** The first pair of 30-minute soaks ended in errors (580 and 894) after about 1,580 s. The cause is inferred, not read, because the harness did not classify errors: each harness closed about 265 connections a second, together over 530 a second, and a closed connection holds its port in TIME_WAIT for 30 seconds on this host (`net.inet.tcp.msl` 15,000 ms), so the 16,383-port ephemeral range, which absorbs about 540 a second, filled; 15,018 sockets were in TIME_WAIT when I measured during the failures, and the failures began while I was also running tests. The harness now counts failed connects apart from other failures, prints the TIME_WAIT count with each sample, and paces its disconnect loop; the soak was rerun. The first run's memory and handler figures are kept (growth 1.050× and 1.055×, no live handlers at the end) but its pass/fail is not claimed.

**D12. Review round 2: a panic, the shutdown token, a cap, the decoder.** Four checks were written first and each fails when its fix is reverted: `handler_panic_answers_500_and_the_server_keeps_serving` (panics left uncontained), `a_handler_cannot_cancel_the_servers_shutdown` (the handler given the server's token itself), `connection_cap_rejects_the_excess_and_recovers` (no cap), and for the decoder `a_large_event_fed_one_byte_at_a_time_decodes_in_linear_time` (11 s for the first 77,824 bytes of 524,296 before the fix; 0.11 s for the whole file after) and `the_default_decoder_is_bounded` (2 MiB buffered before). `panic_after_the_head_is_sent_ends_only_that_connection` was the exception: it passes before and after, because the task wrapper already contained a panic in the connection, so the adapter has no code for it and the check is a regression guard. Its first version failed for a reason worth keeping: hyper buffers the head with the first body frame and flushes only when the body next returns `Pending`, so a body that panics straight after its first frame sends no head at all; the test body yields once so the head is on the wire. The cap closes a connection at once rather than answering `503`, which is the least code and leaves the client with a close; the default, 1,024, is chosen, not measured.

**D13. Review round 3: limits against requirements, boundaries.** The decoder's limit was checked only after each push, so an event over the limit that arrived in one chunk was accepted while the same bytes in small chunks were refused, and ADR-003 says the limit bounds one event. `the_limit_applies_to_each_line_and_event_however_the_stream_is_chunked` was written first and failed (an event one byte over came back as `Ok`); the limit is now checked as each line and each event completes. It also pins the edges (a line or an event of exactly the limit is accepted, one more byte is refused) and that valid events totalling many times the limit pass. Counted as written, a line includes its field name, so an event carrying exactly `limit` bytes of data needs several lines. `connection_cap_boundaries` pins the cap's edges; reversing its comparison fails it and the recovery check. Boundaries still untested, recorded in Part 4: the head at its limit, `max_headers`, a grace of zero.

**D14. The producer panic (review round 3, blocker).** A producer task that panicked dropped its `BodySender`, which ended the body as a finished one. The producer half of `panic_after_the_head_is_sent_ends_only_that_connection` now asserts an error and failed first on both backends; `Drop for BodySender` fails the body when the thread is panicking (`BodyError::ProducerPanicked`), and a unit test fails when that line is disabled. Dropping a sender by returning or by cancellation still ends the body cleanly.

## Part 3. Proposed architectural changes (P5, P7 and P8 applied on the maintainer's instruction; the rest for Nick)

Each is identified before any alignment, per the principle.

- **P1. ADR-001 criterion 2 and tokio's `default` feature.** hyper enables tokio's empty `default` feature along with `sync`. The criterion's text ("`sync` only") is read here to allow it, because `default` is empty and the gate fails if it ever is not. Proposal: say so in the criterion. Justification: the gate already encodes it.
- **P2. ADR-001 blocking pool and DNS.** The reference backend resolves a name on a thread per lookup, an unbounded second mechanism (ADR-006). Proposal: ADR-001's native table and its DNS row say "until `spawn_blocking` lands (ADR-002 D9)".
- **P3. Owners for `Interval`, tracing, `RuntimeMetrics`, `Control`-panic logging.** ADR-001 requires them; none of ADR-002 to ADR-012 owns them. Proposal: assign each to an ADR (ADR-007 or ADR-008 for `Interval`, ADR-012 for metrics), or drop them from the 1.0 surface.
- **P4. Mark the target state.** ADR-001 shows `rustls`, `HostCapabilities` and execution classes in `turul-rt`, and native as the default, without saying they are not built. Proposal: a one-line staging mark beside each, pointing at ADR-002 D9 and ADR-003 D6.
- **P5. CLAUDE.md "never write parsers" against ADR-001 HTTP rule 3.** Applied: CLAUDE.md now says never write an HTTP parser, TLS or cryptography, and that SSE framing is ours.
- **P6. ADR-002 D1 rule 2** now applies to any backend that stores tasks, not only the executor form (applied: a clarification of the same rule).
- **P7. `RequestContext::shutdown()`.** Applied: each request gets a child of the server's token (ADR-003 D4). The cost is one more child per request on the server token, and `child_token` prunes dead children on every call, under one mutex: an open scalability concern. One 60-second run of each backend at 56 clients showed no regression; nothing was measured at high concurrency.
- **P8. A panic in a handler.** Applied: `500` while the head is unsent, isolation after it (ADR-003 D5).
- **P9. Backend defaults.** CLAUDE.md says a backend is never on by default; ADR-001 makes native the default; the ten examples, the soak and the benchmark harness default to tokio. Proposal: libraries stay backend-free; each example and harness states its backend in its manifest comment; ADR-001's "default" is read as the framework crates' default once they exist.
- **P10. Duplicated normative text.** The tokio rule is written five times, the task-semantics table twice, the transport check list twice. Proposal: one owner each (ADR-001 for the tokio rule, ADR-002 D3 for the task table, `CHECKS` for the list); the rest link.

## Part 4. What stays unverified or deferred at the park

Unverified: public-API independence by tool; `cargo-semver-checks`; `panic = "abort"`; a task moving between workers; accept-error retry; zero grace; the stale pooled connection retry; the head at its limit and `max_headers`; the undetected-disconnect cases; trailers across a connection; the pool tests on native; a long-gap timer test on native.
Deferred by decision: classes, `spawn_local`, `spawn_blocking`, `shutdown(grace)`, `HostCapabilities`, the cooperative budget (open), the other sync primitives, `Interval`, HTTP/2, TLS, CORS, other hosts, durable execution, Lambda and AWS, frameworks.
