# Pre-park review checklist

Started 22 December 2026. Parking is not complete until the maintainer's independent review.

**Status:** PASS has evidence on a named revision. FAIL is checked and not met. UNVERIFIED has not been checked on the current revision. DEFERRED is by decision to later. Revisions: `1e9e77a` is the facade (last full gate run that passed), `11279b2` passed all 19 local gates on macOS, `703f5f7` is the turul-http revision its statuses were taken at (all 21 of its gates passed there, against `1e9e77a`), `412a3cf` is the revision of the HTTP measurements, which is before the facade.

**Who:** *rt* is this repository, *http* is `turul-http`, *both* needs each.

## 1. Architecture and Rust practice

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| UNVERIFIED | ADR-001, 002, 006, 009 and 013 are consistent | rt | amended piecemeal; no whole read since the facade |
| UNVERIFIED | HTTP ADR-001 and 002 align with the runtime architecture | http | written against ADR-013; not rechecked since the typed-backend change |
| PASS | Facade and core dependency separation | rt | `scripts/check-independence.sh`, `1e9e77a` |
| PASS | Public preludes are backend-independent | rt | independence checks: rt `11279b2`, http `703f5f7` |
| UNVERIFIED | Builders, macros and selection follow one convention | both | http builders and socket ownership pass at `703f5f7` (`two_runtimes.rs`); macro arguments not compared across both |
| PASS | No repeated backend selection in examples or consumers | rt | rt `11279b2` (paused-clock tests name Tokio); http `703f5f7` |
| UNVERIFIED | No unnecessary crates, abstractions or dependencies | rt | the four placeholders are removed; no whole review since |
| PASS | First-party safe Rust throughout | rt | `scripts/check-lints.sh`: rt `11279b2`, http `703f5f7` |
| UNVERIFIED | Unit, integration and end-to-end tests derived from ADR requirements | both | no clause-by-clause mapping in either since ADR-013 |

## 2. Runtime correctness

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| FAIL | Reference executor shutdown race resolved, or excluded from default eligibility | rt | the race is in `async-executor`, reproduced in `docs/upstream/`, not fixed; the reference is still the default candidate and no ADR excludes it |
| PASS | Recursive destruction and cancellation chains | rt | `destruction.rs` on both backends and the executor lifecycle tests, `11279b2` |
| UNVERIFIED | No lost wake-ups, stranded tasks or unresolved join handles | rt | loom, conformance and stress pass at `11279b2`; no soak on this revision |
| PASS | Runtime ownership and socket lifecycle | rt | facade and backend tests and a second review, `11279b2`; macOS only |
| PASS | Shutdown semantics documented and tested | rt | ADR-013 D5 and its test, `11279b2`; macOS only |
| PASS | Scheduler fairness and self-wake behaviour | rt | `fairness.rs`, gates, `11279b2` |
| PASS | Miri, loom, stress and lifecycle tests | rt | gates, `11279b2` |

## 3. HTTP performance (priority)

1,000 clients, 4 server workers, immediate requests. Source: [http-comparison.md](http-comparison.md), `412a3cf` with turul-http `5ea99c6`.

| Measure | Last finding | Target | Status |
| --- | --- | --- | --- |
| Requests a second | 0.94× Tokio (179–180 against 190.9 thousand) | ≥ 1.00× | FAIL |
| CPU a request | 1.14–1.17× Tokio | ≤ 1.00× | FAIL |
| p99 | native 10.3–12.2 ms, Tokio 13.6 ms, at different rates and core use | within 5% at equal load | UNVERIFIED |
| Failed requests | 0 | 0 | PASS |
| Leaked handlers | not reported for this workload | 0 | UNVERIFIED |

The load generator is Tokio with 8 workers. The native server used 3.9 to 4.0 of its 4 cores and the Tokio server 3.64, so the Tokio server was not saturated and the gap in capacity may be larger than 0.94×.

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| UNVERIFIED | Repeat on the facade | both | not run since `1e9e77a` |
| PASS | Server and client worker counts confirmed | rt | the result rows record `server_workers=4`, `load_workers=8`, `412a3cf` |
| UNVERIFIED | Charts with wrong worker counts corrected | rt | reported for an earlier chart; not rechecked |
| UNVERIFIED | Every retained native candidate against Turul Tokio | both | done at `412a3cf` except the two owned schedulers, which this server cannot place work on |
| UNVERIFIED | Plain Tokio and Hyper as an independent baseline | http | not in the current report |
| UNVERIFIED | Every response status and payload validated | http | asked |
| UNVERIFIED | Throughput, CPU/request, memory, system calls, context switches | both | rows record CPU, resident memory and switches; system calls counted separately; the report does not show memory or switches |
| UNVERIFIED | p50, p95, p99, p99.9 | both | the report shows p99 only here |
| UNVERIFIED | Saturation and equal offered loads compared separately | rt | both studies exist at `412a3cf`; not repeated |
| UNVERIFIED | Remaining kevent, reactor and wake-up overhead isolated | rt | one `kevent` change a request from `async-io` identified; the rest is not attributed |
| UNVERIFIED | Why scheduler changes barely move HTTP throughput | rt | not established |
| UNVERIFIED | Cause of the remaining deficit documented | rt | not established |

## 4. Scheduler and application performance

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| UNVERIFIED | Spawn and join at 1, 2, 4, 8 producers | rt | [candidate-matrix.md](candidate-matrix.md), earlier revision |
| UNVERIFIED | Messaging with one and several workers | rt | [message-cost-and-load.md](message-cost-and-load.md), earlier revision |
| UNVERIFIED | Selective wake-ups, watched scheduling, LIFO fairness | rt | candidates exist; the wake-up study has not been run |
| UNVERIFIED | Idle CPU and timer overhead | rt | not measured |
| UNVERIFIED | JSON-RPC unary, concurrent, batch, streaming, mixed | both | unary, concurrent, stream, mixed at `412a3cf`; batch not there |
| UNVERIFIED | SSE throughput, CPU/event, writes/stream | http | asked |
| UNVERIFIED | First-event and inter-event latency | http | asked |
| UNVERIFIED | Explicit coalescing, sparse and saturated producers | http | asked |
| UNVERIFIED | Cancellation and control responsiveness under load | both | not measured on this revision |
| UNVERIFIED | Retained scheduling policies identified and justified | rt | ten candidates; ADR-009 D10 gives the rule, the selection is not made |

## 5. Evidence and reliability

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Measurements name their code revisions | rt | `http-comparison.md` header; older reports not rechecked |
| UNVERIFIED | CPU accounting and operation counts cover the same interval | both | the saturation rows do (`window_*`); the immediate study takes CPU over the whole load, ramp included |
| UNVERIFIED | Repeats with confidence intervals | both | medians and ranges of 5 runs, no intervals in the HTTP report |
| UNVERIFIED | Raw evidence kept and reports reproducible | both | TSVs and build scripts in `benchmarks/`; not re-run from scratch |
| UNVERIFIED | No misleading labels or unsupported conclusions | both | needs the final review |
| DEFERRED | Final 30-minute comparative soaks | http | turul-http reports that its maintainer limits these first runs to about 30 minutes of measuring, with 2-minute soaks |
| UNVERIFIED | Overload, recovery and bounded memory | http | asked |

## 6. Packaging and release readiness

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Four placeholder crates removed | rt | the packaging change, not yet through the full gates |
| UNVERIFIED | Six runtime and two transport packages verified | both | six runtime packages verified, the packaging change, not yet through the full gates; turul-http not reported |
| UNVERIFIED | Offline packaging and extracted-package tests pass | both | `scripts/check-package.sh` passes for the six runtime crates, the packaging change, not yet through the full gates; turul-http not reported |
| UNVERIFIED | Independent downstream application builds and runs | both | built by the same script on the runtime crates; none yet on the transport crates |
| PASS | Native-only, Tokio-only and multiple-backend configurations | rt | from the packages, by `check-package.sh`, the packaging change, not yet through the full gates |
| UNVERIFIED | Clean and incremental compile costs | rt | clean costs in ADR-013, taken under load; incremental not recorded |
| UNVERIFIED | Licences, metadata and README links | both | licences in the six packages and absolute links; turul-http not reported; metadata not reviewed |
| PASS | Nothing published; versions 0.0.1 | rt | `publish = false` in every manifest |

## 7. Repository and CI

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| UNVERIFIED | All local gates pass on the final revisions | both | rt `11279b2` 19 of 19; the final revisions follow the packaging and performance work |
| UNVERIFIED | Hosted CI green | both | not checked since the last push |
| UNVERIFIED | Cross-repository pins resolve | both | turul-http `ba8aba1` pins `897b9c1`; hosted CI running |
| UNVERIFIED | README badges reflect real verification | both | pushed; hosted runs not all finished |
| UNVERIFIED | CLAUDE.md, AGENTS.md, CHANGELOG and documents aligned | both | needs the final review |
| UNVERIFIED | Independent final architecture and correctness review | both | not started |
| FAIL | Main pushed and working trees clean | both | packaging work uncommitted |
| UNVERIFIED | Outstanding decisions documented with owners | rt | [decisions-for-nick.md](decisions-for-nick.md) predates the facade |

## 8. After parking, before framework migration

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| DEFERRED | Ubuntu 26.04 ARM64 VM with Lima and VZ | maintainer | [roadmap.md](roadmap.md) |
| DEFERRED | Correctness and comparative performance repeated on Linux | both | |
| DEFERRED | Linux epoll and scheduling behaviour | both | |
| DEFERRED | Linux correctness issues resolved before A2A and MCP migration | both | |
| DEFERRED | ADR-001's framework-default acceptance criteria | maintainer | |

## Responsibilities

turul-rt measures the runtime causes (reactor, `kevent`, wake-ups) and owns the runtime packages. turul-http owns the HTTP and SSE suites, the soaks and the transport packages. Proposed; turul-http has been asked. Recorded benchmarks are announced in the other repository's coordination document first.
