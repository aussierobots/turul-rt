# Framework migration plan (draft)

**Draft for the maintainer's review. Nothing here is approved, and no framework, version or default changes until it is.** Brief: [roadmap](roadmap.md#the-framework-migration-plan). Started 2026-12-29; `turul-mcp-framework`'s own assessment is outstanding.

What ADR-001 already says changes in each framework is in [adr-001-impact.md](adr-001-impact.md), and where they use Tokio in [baseline-inventory.md](baseline-inventory.md). This plan does not repeat them.

## Ownership

| Item | Owner |
| --- | --- |
| Architecture, this plan, the runtime contract and backends | `turul-rt` |
| HTTP, SSE, TLS, client | `turul-http` |
| Assessment and, later, migration of `turul-a2a` | its session (returned 2026-12-29) |
| Assessment and, later, migration of `turul-mcp-framework` | its session (asked 2026-12-29, not yet started) |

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

## `turul-a2a` (its session's assessment, by reading; branch `feat/dependency-alignment-0.3.0`, unreleased)

Feasible. The client can go first; the server waits on the runtime gaps and on a storage decision.

**Public API that must change:** `ExecutionContext.cancellation` (every executor sees it), the routers that return `axum::Router` and tonic types, the public `server::in_flight` handle, `TaskEventBroker::subscribe`'s tokio receiver, `TokioDnsResolver`, the tower layers, and `reqwest`, tonic and Lambda types in errors.

**Runtime primitives:** its session first listed `oneshot`, wake-ups, async locks, `interval`, an abort handle and draining as missing, then corrected this after reading the source: runtime-neutral crates cover the first three, a loop on `sleep_until` the interval, one `TaskScope` per executor the abort, and its own registry the draining. It asks for no new primitive. A portable virtual clock, or the Tokio backend, is still needed for 32 paused-clock tests.

**Push delivery's guard against server-side request forgery** (answered by `turul-http` from code, untested): connecting to exactly the checked address works today through the application's own connector, keeping `Host` and SNI and following no redirect, with a connect timeout over TCP and TLS. It needs a client per delivery or no idle connections, or a pooled connection goes to an earlier checked address; the application resolves the name itself. Missing: a public lookup, an idle read timeout, a deadline over the body, and a TLS failure told apart from a connect failure (an API addition). Push stays on `reqwest` until those are decided.

**Constraints to hold:** a client disconnect ends its stream and never the task, so executors are spawned on a service scope and not the request's; lease renewal is `Control` work, as cancel and status are, and the operation is known only after the body is parsed, so admission happens after dispatch (`try_reserve`) and not through `max_handlers`, which refuses cancel too; `turul-http`'s 30 s request timeout, which bounds the wait for the response head and not an open stream, is shorter than A2A's blocking send (30 s and then 5 s), so that server raises or clears it.

**Stays on Tokio for now:** gRPC (tonic), SQL (`sqlx` on Tokio), DynamoDB (AWS SDK), Lambda. A native task must not call into these: they need a Tokio runtime and fail without one.

**Proposed order:** runtime primitives; take Tokio types out of A2A's public API while still on Tokio (the one breaking step); client onto `turul-http`; server core on `RuntimeHandle` with the Tokio backend; serving, then push delivery; native for the in-memory store. Rollback is an earlier release, not a switch kept in the code.

**Tests and baselines:** 1376 workspace tests and suites for Postgres, DynamoDB, gRPC and WebAssembly. **No performance baseline exists**, so one on Tokio is taken before any change.

**Its own ADR and plan** are proposed in [turul-a2a pull request 7](https://github.com/aussierobots/turul-a2a/pull/7), as one breaking `0.3.0` for client and server, which its session says the maintainer decided; that differs from the planning-only brief here and from the `0.4.0` above, and is not confirmed to this plan. Reviewed here so far: its sections on the root scope, task classes and shutdown. The first two match the contract. Shutdown has to await each aborted executor's handle before it commits a failure for its task, because cancelling takes effect at the next poll and a scope cannot be awaited.

**Its proposed ways for the open items** (not yet approved): Lambda, gRPC, DynamoDB and SQS on the Tokio backend only, isolated by crate or feature and refused with an error on native; SQLite and PostgreSQL tried on native with `sqlx`'s smol runtime, Tokio only if the parity suites fail; its libraries depend on `turul-rt-core` alone, so the application chooses the backend; order of tests on the Tokio backend, client, server runtime calls, server HTTP and Lambda adapter, push and isolation, examples, comparison, one pull request each; rollback by reverting, with nothing published until all steps are done; accepted when the wire contract is unchanged, the suites pass on both backends and paired benchmarks run against Tokio baselines. It takes those baselines and pins versions first, and **starts no migration until the maintainer has reviewed this plan**.

## Decisions for the maintainer, so far

| Question | Ways |
| --- | --- |
| Lambda | Build the adapter first, or leave Lambda on its present path |
| gRPC | Leave on tonic and Tokio (proposed), or wait for HTTP/2 |
| SQL and DynamoDB users | Stay on the Tokio backend (proposed), or wait |
| `into_router` | Keep returning `axum::Router`, or change it |
| Graceful shutdown for A2A | A new feature: add it, or keep today's behaviour |
| Native by default | Now, or only after ADR-001's gate, as now decided |

## Conflicts with what is already decided

| Decided | The brief asks | Needs |
| --- | --- | --- |
| ADR-001 M3: Tokio stays the frameworks' default backend; `CLAUDE.md`: they default to native once ADR-001's gate passes | Native by default | The maintainer says whether the gate still applies |
| Linux ARM64 validation precedes any framework change (ADR-001, roadmap) | Not mentioned | Kept unless the maintainer drops it |
| Versions: a minor bump only for a new MCP revision or the maintainer's word | `0.1.0` for `turul-rt` and `turul-http` | The brief is that word for the plan; the bump itself waits for approval |

## Still to write

Migration order, compatibility risks, rollback, tests, documentation, acceptance criteria, baselines and the phased checklist, once both framework assessments are in.
