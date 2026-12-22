# Pre-park review checklist

Started 22 December 2026. Parking is not complete until the maintainer's independent review.

**Status:** PASS has evidence on a named revision. FAIL is checked and not met. UNVERIFIED has not been checked. DEFERRED is by decision to later. `rt` is this repository, `http` is `turul-http`.

turul-http owns the HTTP, SSE, overload, soak and transport-packaging items and keeps their statuses in its own `docs/plans/park-review.md`; they are not copied here. turul-rt owns the runtime causes. Neither reruns the other's recorded results; each runs its own gates against a new pin of the other.

## Plan

| Step | Work | Owner | Quiet machine |
| --- | --- | --- | --- |
| A | Reference executor shutdown defect: the proposed fix against the reproduction | rt | no |
| B | One HTTP session at 1,000 clients: saturation, 75,000 a second and overload, 5 repeats of 5 servers, other candidates once | http | yes |
| C | Explain B: memory, then tail latency, then throughput | rt | yes, same booking |
| D | Scheduler studies for the candidates that could be retained | rt | yes |
| E | Package the two transport crates | http | no |
| F | One final review: ADR consistency, tests against ADR requirements, documents, labels, decisions | rt, for both | no |
| G | Freeze, full gates once in each repository, hosted CI, pins | both | no |

## Architecture and Rust practice

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | ADRs of both repositories consistent with each other | rt | an Opus review of both repositories' ADRs against the code; its findings applied in `3c17549` here and by the `turul-http` session there. ADRs stay Proposed |
| PASS | Facade and core dependency separation | rt | `check-independence.sh`, `6706ed0` |
| PASS | Public preludes backend-independent | both | rt `6706ed0`; http `703f5f7` |
| UNVERIFIED | Builders, macros and selection follow one convention | both | step F |
| PASS | No backend selection repeated in examples or consumers | both | rt `6706ed0`; http `703f5f7` |
| PASS | No unnecessary crates, abstractions or dependencies | rt | six publishable crates, each justified in [publication-review.md](publication-review.md); placeholders removed (`6706ed0`); `cargo deny`, `check-independence.sh` and `check-tokio.sh` pass |
| PASS | First-party safe Rust throughout | both | rt `6706ed0`; http `703f5f7` |
| UNVERIFIED | Tests derived from ADR requirements | both | step F |

## Runtime correctness

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Reference executor excluded from default eligibility while it loses tasks | rt | ADR-009 D10(f) and C9 (Proposed) |
| FAIL | Reference executor drop race fixed | rt | the released `async-executor` 1.14.1 still loses the task, and it is the development default. A proposed fix, tried on a throwaway copy, passes the reproduction and the native test (not carried). Upstream issue ready, filing waits on the maintainer |
| PASS | Recursive destruction and cancellation chains | rt | `destruction.rs` and lifecycle tests, `897b9c1` |
| UNVERIFIED | No lost wake-ups, stranded tasks or unresolved join handles | rt | the first-party schedulers pass the foreign-wake-against-shutdown race in tests on every policy and in loom models of the shared, owned and lending queues; the released reference strands a task (row above) |
| PASS | Runtime ownership, socket lifecycle and shutdown semantics | rt | ADR-013 D5 and its tests, `897b9c1`, macOS and hosted Linux |
| PASS | Scheduler fairness and self-wake behaviour | rt | `fairness.rs`, `897b9c1` |
| PASS | Miri, loom, stress and lifecycle tests | rt | full gates `897b9c1`; no covered source has changed since |

## HTTP at 1,000 clients and 4 workers (priority)

turul-http's five-repetition measurement (`84cb32a`, pinning `897b9c1`), native default scheduler against Turul Tokio; not checked here. Rows in its `benchmarks/rpc/results/`.

| Status | Measure | Result | Target |
| --- | --- | --- | --- |
| FAIL | Requests a second and CPU a request | targets missed over five repetitions (its H1 to H3) | ≥ 1.00× and ≤ 1.00× |
| PASS | Overload and recovery | no failure and no leaked handler in 18 phases; median p99 recovers (its O1) | recovers |
| UNVERIFIED | p99 | bimodal between runs at saturation, plain hyper too (6 to 17 ms): no claim | within 5% |
| UNVERIFIED | Failed requests | resets seen in earlier runs behind a 128-entry accept queue, in hyper and Tokio too | 0 |

| Status | Runtime cause to find | Who | Lead, not yet a cause |
| --- | --- | --- | --- |
| UNVERIFIED | Memory at saturation | rt | peak is bimodal, 35 MB or 120 to 150 MB, for Tokio and native alike; hyper stays under 47 MB; cause unknown |
| UNVERIFIED | Tail latency of Turul on Tokio | rt | lock waits on one cancellation token's child list are a lead. Splitting the list moved context switches but no throughput, and was not adopted (`benchmarks/rpc/results/token-shards.tsv` in turul-http) |
| PASS | Overload recovery | http | its O1 |
| UNVERIFIED | Throughput and CPU deficit, and why scheduler choice barely moves it | rt | one `kevent` change a request from `async-io` |

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| UNVERIFIED | Latest build, confirmed worker counts, corrected charts, every retained candidate, plain hyper baseline, validated responses, throughput, CPU, memory, system calls, context switches, p50 to p99.9, saturation and equal load | http | its checklist; step B |

## Scheduler and application performance

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Spawn and join at 1, 2, 4 and 8 producers; messaging with one and several workers | rt | [scheduler-results.md](scheduler-results.md), `e4c493b`, macOS only. Spawn and the harness messaging cells cover all ten candidates, plain Tokio and the Tokio backend; the one-worker messaging study covers six candidates and plain Tokio |
| PASS | Selective wake-ups, watched scheduling, LIFO fairness, idle CPU | rt | [scheduler-results.md](scheduler-results.md) (six candidates); `turul-rt-executor/tests/fairness.rs`, which does not test starvation in the owned forms. Watched uses the most CPU on sparse work |
| PASS | Timer overhead | rt | lateness for every candidate and CPU for each fired timer for six: [scheduler-results.md](scheduler-results.md). Finding: native costs more CPU a timer than the Tokio backend, whatever the scheduling policy |
| UNVERIFIED | JSON-RPC and SSE workloads, coalescing, first-event and inter-event latency, cancellation under load | http | its checklist |
| UNVERIFIED | Retained scheduling policies identified and justified | rt | proposed in [decisions-for-nick.md](decisions-for-nick.md) from [scheduler-results.md](scheduler-results.md); the maintainer decides (ADR-009 D10) |

## Evidence and reliability

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Measurements name their code revisions | both | report headers; rt `412a3cf`, http `d689020` |
| UNVERIFIED | Matching CPU and count intervals, repeats with intervals, raw data kept, honest labels | both | steps B and F |
| DEFERRED | 30-minute comparative soaks | http | first runs use 2-minute soaks |
| UNVERIFIED | Overload, recovery and bounded memory | http | its checklist; step B |

## Packaging and release readiness

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Four placeholder crates removed | rt | `6706ed0` |
| PASS | Six runtime packages: offline gate, extracted-package tests, downstream app, native, Tokio and both | rt | `scripts/check-package.sh`, `6706ed0` |
| UNVERIFIED | Two transport packages and their downstream app | http | step E |
| PASS | Clean and incremental compile costs | rt | [scheduler-results.md](scheduler-results.md): clean, and after touching the consumer's own `main.rs`, for no, one and both backends; macOS only, other processes running. A change inside a dependency is not measured |
| UNVERIFIED | Licences, metadata and README links | both | runtime licences and links `6706ed0`; metadata and transport not reviewed |
| PASS | Nothing published; versions 0.0.1 | rt | `publish = false` everywhere |

## Repository and CI

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| UNVERIFIED | All local gates pass on the final revisions, hosted CI green, pins resolve | both | step G |
| PASS | README badges reflect real verification, including coverage | rt | all render from `main` and hosted results at `4240eef`; coverage 59.0% of lines |
| UNVERIFIED | Documents aligned; final architecture and correctness review | both | step F |
| UNVERIFIED | Main pushed and working trees clean | both | step G |
| PASS | Outstanding decisions documented with owners | rt | [decisions-for-nick.md](decisions-for-nick.md): every open item there is the maintainer's; unfinished checks carry their owner in this file |

## After parking, before framework migration

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| DEFERRED | Ubuntu 26.04 ARM64 VM with Lima and VZ | maintainer | [roadmap.md](roadmap.md) |
| DEFERRED | Correctness and comparative performance on Linux, epoll and scheduling behaviour, correctness fixes | both | |
| DEFERRED | ADR-001's framework-default acceptance criteria | maintainer | |
