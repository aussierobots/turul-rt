# Framework migration plan (draft)

**Integration approved by the maintainer on 2026-12-29, as development work.** `turul-a2a` 0.3.0, `turul-mcp-framework` 0.5.0 and `turul-rt`/`turul-http` 0.1.0 are internal milestones: nothing is published, and no production default changes until qualification. Integration starts once each framework's Tokio baselines are recorded. ARM64 validation and performance qualification are required before final adoption and do not block experimental integration. Since 2026-12-30 the framework sessions finish their current work and then wait; more starts when the maintainer says. Brief: [roadmap](roadmap.md#the-framework-migration-plan). Started 2026-12-29; both framework sessions have returned their assessments.

What ADR-001 already says changes in each framework is in [adr-001-impact.md](adr-001-impact.md), and where they use Tokio in [baseline-inventory.md](baseline-inventory.md). This plan does not repeat them.

## Ownership

| Item | Owner |
| --- | --- |
| Architecture, this plan, the runtime contract and backends | `turul-rt` |
| HTTP, SSE, TLS, client | `turul-http` |
| Assessment and, later, migration of `turul-a2a` | its session (returned 2026-12-29) |
| Assessment and, later, migration of `turul-mcp-framework` | its session (returned 2026-12-29) |

## Surveyed

At `turul-a2a` 83e9a6d (0.2.16) 25 source files name `tokio::`; at `turul-mcp-framework` dc8a74e, 84. Both serve on hyper directly or through axum, use `tokio` with every feature, and call out with `reqwest`.

## Blockers found (`turul-http`'s assessment, from manifests and searches, not a line-by-line audit)

| | Blocker | Proposed way |
| --- | --- | --- |
| B1 | Both frameworks serve Lambda through `lambda_http`, with response streaming and authoriser context. No Lambda adapter exists; ADR-001 gives it to `turul-lambda-runtime`, which is not built | Decide whether it is built first, or Lambda stays on its present path for the first migration |
| B2 | `turul-a2a`'s optional `grpc` feature is tonic over HTTP/2. ADR-001 D1a rules out hyper's HTTP/2, and the Tokio-free one (ADR-004) is Proposed and not built | Leave gRPC on tonic and Tokio beside `turul-http` for the first migration |
| B3 | A framework cannot build against unpublished crates by git: these repositories use SHA-256 objects, which Cargo cannot fetch (tried by `turul-a2a` with 1.103 nightly), so `git` with `rev` does not work | Path dependencies on private clones at revisions pinned in committed files; publishing removes it and has to happen before a framework release can be published |

## Gaps for `turul-http` or the frameworks

- **Routing, CORS, logging and metrics hooks:** `turul-http` has one handler and none of these. Proposed: the frameworks own routing and CORS; a tracing hook needs a decision.
- **Client against `reqwest`:** no redirects, no proxy (so `HTTP_PROXY` would silently stop being honoured), a deadline that covers connect and headers but not the body, no query, authorisation or default-header helpers, HTTP/1.1 only where `turul-mcp` asks for HTTP/2.
- **Behaviour that changes on migration:** a limit of 1024 connections and 30 s write and unread-body timeouts.
- **Before `0.1.0`:** `turul_http::hyper::Server` names its implementation in the path, and `turul-http` ADR-003 to ADR-005 are Proposed.
- **Runtime:** the frameworks' spawns and `broadcast` channels move to the runtime contract.
- **Servers with no listener:** migrated code keeps protocol dispatch, tool and agent execution and cancellation independent of listeners and sockets, so a server can later be invoked in memory, over browser messaging or as a standalone WASI component (ADR-001, Host capabilities). Nothing is built for this now.

## `turul-a2a` (its session's assessment, by reading; branch `feat/dependency-alignment-0.3.0`, unreleased)

Feasible. The client can go first; the server waits on the runtime gaps and on a storage decision.

**Public API that must change:** `ExecutionContext.cancellation` (every executor sees it), the routers that return `axum::Router` and tonic types, the public `server::in_flight` handle, `TaskEventBroker::subscribe`'s tokio receiver, `TokioDnsResolver`, the tower layers, and `reqwest`, tonic and Lambda types in errors.

**Runtime primitives:** its session first listed `oneshot`, wake-ups, async locks, `interval`, an abort handle and draining as missing, then corrected this after reading the source: runtime-neutral crates cover the first three, a loop on `sleep_until` the interval, one `TaskScope` per executor the abort, and its own registry the draining. It asks for no new primitive. A portable virtual clock, or the Tokio backend, is still needed for 32 paused-clock tests.

**Push delivery's guard against server-side request forgery** (answered by `turul-http` from code, untested): connecting to exactly the checked address works today through the application's own connector, keeping `Host` and SNI and following no redirect, with a connect timeout over TCP and TLS. It needs a client per delivery or no idle connections, or a pooled connection goes to an earlier checked address; the application resolves the name itself. Missing: a public lookup, an idle read timeout, a deadline over the body, and a TLS failure told apart from a connect failure (an API addition). Push stays on `reqwest` until those are decided.

**Constraints to hold:** a client disconnect ends its stream and never the task, so executors are spawned on a service scope and not the request's; lease renewal is `Control` work, as cancel and status are, and the operation is known only after the body is parsed, so admission happens after dispatch (`try_reserve`) and not through `max_handlers`, which refuses cancel too; `turul-http` has no request timeout unless a server sets one (`f49254a`), and any bound a server sets, which covers the wait for the response head and not an open stream, must be longer than A2A's blocking send (30 s and then 5 s).

**Stays on Tokio for now:** gRPC (tonic), SQL (`sqlx` on Tokio), DynamoDB (AWS SDK), Lambda. A native task must not call into these: they need a Tokio runtime and fail without one.

**Proposed order:** runtime primitives; take Tokio types out of A2A's public API while still on Tokio (the one breaking step); client onto `turul-http`; server core on `RuntimeHandle` with the Tokio backend; serving, then push delivery; native for the in-memory store. Rollback is an earlier release, not a switch kept in the code.

**Tests and baselines:** 1376 workspace tests and suites for Postgres, DynamoDB, gRPC and WebAssembly. **No performance baseline exists**, so one on Tokio is taken before any change.

**Its own ADR and plan** are proposed in [turul-a2a pull request 7](https://github.com/aussierobots/turul-a2a/pull/7), as one breaking `0.3.0` for client and server, which its session says the maintainer decided; that differs from the planning-only brief here and from the `0.4.0` above, and is not confirmed to this plan. Reviewed here so far: its sections on the root scope, task classes and shutdown. The first two match the contract. Shutdown has to await each aborted executor's handle before it commits a failure for its task, because cancelling takes effect at the next poll and a scope cannot be awaited.

**Its proposed ways for the open items** (not yet approved): Lambda, gRPC, DynamoDB and SQS on the Tokio backend only, isolated by crate or feature and refused with an error on native; SQLite and PostgreSQL tried on native with `sqlx`'s smol runtime, Tokio only if the parity suites fail; its libraries depend on `turul-rt-core` alone, so the application chooses the backend; order of tests on the Tokio backend, client, server runtime calls, server HTTP and Lambda adapter, push and isolation, examples, comparison, one pull request each; rollback by reverting, with nothing published until all steps are done; accepted when the wire contract is unchanged, the suites pass on both backends and paired benchmarks run against Tokio baselines. It takes those baselines and pins versions first, and **starts no migration until the maintainer has reviewed this plan**.

## `turul-mcp-framework` (its session's assessment, by reading `main` at 85d21942)

The 2026-07-28 HTTP server and the client can move; 2025-11-25 stays on Tokio, as its own build. There is no stdio transport.

**Public API that must change:** `RouteHandler` (hyper types, implemented by applications), the prelude's re-export of `tokio` (and of `lambda_http` in the Lambda crate), `StreamManager`'s Tokio types, `StreamableHttpHandler` and its response helpers, and the client's Tokio channel and guard types.

**Runtime use:** request cancellation on a closed response stream fits the request scope; Tasks workers are spawned apart from the request and need a server-owned scope; `SessionContext::should_log_sync` blocks a worker with `block_on` and is removed first; there is no shutdown or drain today. From `turul-rt-core` it lacks `mpsc` `try_send` and `try_recv` (listen broadcast relies on `try_send` so one slow reader does not hold the rest), and uses an unbounded send better made bounded, `oneshot`, async locks, an interval and a stream over a receiver, the last four coverable by runtime-neutral crates.

**Dispatch and classes:** one method sees every request. `Control`: discover, the list methods, `tasks/get`, `update` and `cancel`, and setting up `subscriptions/listen`. `User`: tool calls, reads, prompts, completion, custom handlers and Tasks workers. `Cpu` only by an override on a tool's registration; a blocking tool calls `spawn_blocking` itself. Middleware, token validation and key fetches run before every method, so a `Control` request can wait on them.

**Stays on Tokio for now:** SQL and AWS storage, Lambda, and OAuth until `turul-jwt-validator` has a transport that does not need Tokio. Its minimum Rust version rises to 1.94.

**Tests and baselines:** 1545 `#[tokio::test]` across both lanes and wire-level suites that speak HTTP, which are the ones held constant. **No performance baseline exists.** **Version:** `0.5.0`, which needs the maintainer's word.

It also reports that `tasks/get`, `update` and `cancel` now carry the caller (the store is keyed by the token's `sub`), which `adr-001-impact.md` does not say; without OAuth the task id is still the only check.

## Order

Each step is its own pull request in the owning repository, and leaves the suites passing. Both backends are configurable from the start; production defaults stay as they are.

| Phase | Work | Owner | Starts when |
| --- | --- | --- | --- |
| 0 | Tokio baselines of both frameworks' servers and clients (method below) | a2a, mcp | a quiet measuring machine |
| 0 | A pinned pair of `turul-rt` and `turul-http`, consumed by path from private clones, and CI that builds the set from those pins | rt, http, a2a, mcp | now |
| 0 | `mpsc` `try_send` and `try_recv` | rt | done |
| 1 | Tokio types and re-exports out of public APIs, blocking calls removed; still on Tokio, behaviour unchanged except the types. Graceful shutdown and automatic classification | a2a, mcp | that framework's baselines |
| 2 | Clients onto `turul-http` (HTTP/1.1 first; HTTP/2 stays where it is required today) | a2a, mcp; http for gaps | 1 |
| 3 | Server cores onto `RuntimeHandle` and scopes; native and Tokio selectable | a2a, mcp | 1 |
| 4 | Serving onto `turul-http`'s handler; routing and CORS in the frameworks | a2a, mcp; http for gaps | 3 |
| 5 | The three comparisons on real framework loads | all | 4 |
| 6 | Before final adoption: performance qualification (ADR-001) and Linux ARM64 validation | all | 5 |

Lambda, gRPC and the storage that needs Tokio stay on their current implementations, isolated, at first. A Lambda adapter is later work.

`turul-a2a`'s client starts without waiting for its server's phase 1, on its maintainer's instruction to its session.

`turul-mcp-framework`'s session, in its own design (its ADR-042, proposed): classification arrives with the runtime handle in phase 3, not phase 1, since on plain Tokio types it would be a setting that does nothing; and the work goes to a `feat/0.5.0` branch, so that `main` stays releasable for 0.4.x fixes while the branch depends on these crates by path.

**`turul-a2a`'s server baselines are recorded** (2026-12-29, its pull request 8: 200 runs, none refused). As it reports: sends run at about 15 and 30 in a hundred of the four processors, since above that its in-memory store pauses the server; streams and cancellations are limited by 64 connections rather than CPU; and `a2a-load` and `oha` agree on rate but not on median latency (19 against 328 µs on one operation), so its latencies are not set beside `turul-mcp-framework`'s. Its client is measured later, the released client at the baseline revision paired with the new one.

**`turul-mcp-framework`'s server baseline is recorded** (2026-12-29, branch `feat/0.5.0-baselines`: 20 cases, 10 runs each, every rate held, as its session reports). Both frameworks' released servers leave `TCP_NODELAY` off; this one measured streamed replies at about 1,550 a second without it and 8,000 with it, and its baseline includes the correction. Both `turul-rt` backends set `TCP_NODELAY` on what they accept and connect, so a ported server has it, and the port is compared with the corrected baseline.

**First integration results, as the framework sessions report them** (2026-12-29, pinned pair below; not verified here): `turul-a2a`'s client is ported, its tests passing on native and Tokio and against a live server from WebAssembly under Node; `turul-mcp-framework`'s 2026-07-28 server runs on `turul-http`, its server suites passing on Tokio (460 tests) and a smaller set on native (JSON and streamed tool calls, background tasks, a shutdown that lets a request finish). Neither reports a gap in `turul-rt` or `turul-http`.

**The pair to pin** (2026-12-29, `mpsc` `try_send` and `try_recv` included): `turul-rt` `a1af56dfa5fbeff088981a8a9866a4d62096b399fb496494076c21ada3052b53` with `turul-http` `33d2d5f6dc30cbacd71a32a504deedc60e699ed9c70c99b3e1dc3aa5f0d70db8`. `turul-http`'s session reports its full local gates passing on the same code.

**Tasks workers before `turul-task` exists:** a scope the server owns. Shutdown drains first, awaiting each worker's handle up to the grace, then cancels the scope; a scope alone can only cancel.

## Baseline method

The same for both frameworks, so their figures compare: the Linux measuring machine with nothing else running; the server on Tokio's defaults with 4 worker threads, held to processors 0 to 3; the load generator (`oha`) on processors 6 to 11 and 18 to 23; an in-memory store. Each operation the framework serves is offered at a fixed rate on 64 connections, and beside them a status-type probe on 4 connections at 500 a second. Two rates, chosen so the server uses about 40 and about 70 in a hundred of its four processors. Each run is 2 s of warm-up and 8 s measured, 10 runs at each rate. Recorded: p50 and p99 of each operation, streaming ones to their last event with the events counted, cancellation, CPU a request, rate achieved, errors, and the revisions measured. A run below 99 in a hundred of its rate, or with an error, is not a baseline.

**Where `turul-a2a` differs**, as its session reports: its own load generator (`a2a-load`) in place of `oha`, which makes a fresh running task for each cancellation, checks every reply, counts stream events and times from the scheduled send; one plain operation is also run with `oha`, so the two generators can be compared. Its figures are set beside `turul-mcp-framework`'s only through that comparison. It measures its released server twice, with `TCP_NODELAY` off as released and on: the session reports that off, a 16-chunk stream takes about 41 ms against 0.2 ms on one connection, so that the port is not credited with that difference.

## Risks

| Risk | Held by |
| --- | --- |
| Native tasks call into libraries that need a Tokio runtime (SQL, AWS SDK, tonic) and fail at run time | Those parts are refused on native with an error at build or start, and tested |
| Cancellation or commit-after-cancel behaviour is lost | Existing cancellation suites run unchanged; a commit follows the awaited handle of what it commits for |
| Control work starved by other work, lease renewal above all | Classes set at dispatch; a test under computing load |
| The guard against server-side request forgery weakens | Push stays on `reqwest` until the client has what it needs |
| A client silently stops honouring proxies or redirects | Each difference from `reqwest` decided and written before phase 2 |
| An application's code names a type that changes | One breaking release a framework, with migration notes |

## Rollback

Revert the pull request while nothing is published; after publishing, the previous release, kept patchable until the port has run in production. No compatibility switch is kept in code. Choosing Tokio at startup stays available where a part misbehaves on native.

## Acceptance

- Wire behaviour unchanged: the protocol and wire-level suites pass as they are.
- All suites pass on the Tokio backend, and on native for every part claimed to support it.
- No library names a backend, and no public API names a Tokio type except in parts declared Tokio-only.
- Cancellation, deadlines, shutdown and admission have tests in each framework; a request body over its limit is refused while it is read, not after.
- The three comparisons of ADR-001 on real framework loads, against the baselines of phase 0, judged by ADR-001's thresholds.
- ADRs, READMEs, migration notes and changelogs say what changed; independent package checks pass where publication is possible.

## Decided by the maintainer (2026-12-29)

| Question | Decision |
| --- | --- |
| When integration starts | After the Tokio baselines; experimental, before ARM64 and qualification |
| Publishing | None; the versions above are internal milestones |
| Backends | Native and Tokio configurable; production defaults kept until qualification |
| Lambda, gRPC, storage on Tokio | Isolated on their current implementations at first |
| `try_send`, `try_recv` | Added |

## Still open

| Question | Ways |
| --- | --- |
| `into_router` in `turul-a2a` | Its plan removes `axum` from the public API with equivalent custom routes, as its session reports was decided |
| Client gaps against `reqwest` (redirects, proxies, whole-response deadline, TLS failure told apart) | Settled one by one before phase 2 |

## What this changed in earlier decisions

| Earlier | Now |
| --- | --- |
| No framework is ported until ADR-001's gate passes | Experimental integration after baselines; the gate and ARM64 validation precede final adoption and any change of production default |
| A minor bump only for a new MCP revision or the maintainer's word | The maintainer's word, given for the milestones above |
