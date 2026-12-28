# Framework migration plan (draft)

**Draft for the maintainer's review. Nothing here is approved, and no framework, version or default changes until it is.** Brief: [roadmap](roadmap.md#the-framework-migration-plan). Started 2026-12-29; the framework sessions' own assessments are outstanding.

What ADR-001 already says changes in each framework is in [adr-001-impact.md](adr-001-impact.md), and where they use Tokio in [baseline-inventory.md](baseline-inventory.md). This plan does not repeat them.

## Ownership

| Item | Owner |
| --- | --- |
| Architecture, this plan, the runtime contract and backends | `turul-rt` |
| HTTP, SSE, TLS, client | `turul-http` |
| Assessment and, later, migration of `turul-a2a` | its session (asked 2026-12-29, not yet returned) |
| Assessment and, later, migration of `turul-mcp-framework` | its session (asked 2026-12-29, not yet started) |

## Surveyed

At `turul-a2a` 83e9a6d (0.2.16) 25 source files name `tokio::`; at `turul-mcp-framework` dc8a74e, 84. Both serve on hyper directly or through axum, use `tokio` with every feature, and call out with `reqwest`.

## Blockers found (`turul-http`'s assessment, from manifests and searches, not a line-by-line audit)

| | Blocker | Proposed way |
| --- | --- | --- |
| B1 | Both frameworks serve Lambda through `lambda_http`, with response streaming and authoriser context. No Lambda adapter exists; ADR-001 gives it to `turul-lambda-runtime`, which is not built | Decide whether it is built first, or Lambda stays on its present path for the first migration |
| B2 | `turul-a2a`'s optional `grpc` feature is tonic over HTTP/2. ADR-001 D1a rules out hyper's HTTP/2, and the Tokio-free one (ADR-004) is Proposed and not built | Leave gRPC on tonic and Tokio beside `turul-http` for the first migration |
| B3 | A framework cannot build against unpublished crates without both sibling checkouts, or git dependencies with `[patch]` | Decide before `0.1.0`; pinned git revisions suit reproducible CI |

## Gaps for `turul-http` or the frameworks

- **Routing, CORS, logging and metrics hooks:** `turul-http` has one handler and none of these. Proposed: the frameworks own routing and CORS; a tracing hook needs a decision.
- **Client against `reqwest`:** no redirects, no proxy (so `HTTP_PROXY` would silently stop being honoured), a deadline that covers connect and headers but not the body, no query, authorisation or default-header helpers, HTTP/1.1 only where `turul-mcp` asks for HTTP/2.
- **Behaviour that changes on migration:** a limit of 1024 connections and 30 s write and unread-body timeouts.
- **Before `0.1.0`:** `turul_http::hyper::Server` names its implementation in the path, and `turul-http` ADR-003 to ADR-005 are Proposed.
- **Runtime:** the frameworks' spawns and `broadcast` channels move to the runtime contract.

## Conflicts with what is already decided

| Decided | The brief asks | Needs |
| --- | --- | --- |
| ADR-001 M3: Tokio stays the frameworks' default backend; `CLAUDE.md`: they default to native once ADR-001's gate passes | Native by default | The maintainer says whether the gate still applies |
| Linux ARM64 validation precedes any framework change (ADR-001, roadmap) | Not mentioned | Kept unless the maintainer drops it |
| Versions: a minor bump only for a new MCP revision or the maintainer's word | `0.1.0` for `turul-rt` and `turul-http` | The brief is that word for the plan; the bump itself waits for approval |

## Still to write

Migration order, compatibility risks, rollback, tests, documentation, acceptance criteria, baselines and the phased checklist, once both framework assessments are in.
