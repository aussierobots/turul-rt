# Pre-park review checklist

Started 22 December 2026. Parking is not complete until the maintainer's independent review.

**Status:** PASS has evidence on a named revision. FAIL is checked and not met. UNVERIFIED has not been checked. DEFERRED is by decision to later. `rt` is this repository, `http` is `turul-http`.

turul-http owns the HTTP, SSE, overload, soak and transport-packaging items and keeps their statuses in its own `docs/plans/park-review.md`; they are not copied here. turul-rt owns the runtime causes. Neither reruns the other's recorded results; each runs its own gates against a new pin of the other.

**Parking is deferred.** From 2026-12-23 both repositories are in a performance phase: HTTP at 1,000 clients and 4 server workers is to reach at least Turul on Tokio's throughput, with no more CPU a request and p99 within 5%, and no loss of correctness. This checklist is kept for the later parking review; final soaks are deferred with it.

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
| PASS | Builders, macros and selection follow one convention | both | ADR-013 confirmation rows and `check-independence.sh` here; `tests/two_runtimes.rs` in `turul-http` at `345a7cb` |
| PASS | No backend selection repeated in examples or consumers | both | rt `6706ed0`; http `703f5f7` |
| PASS | No unnecessary crates, abstractions or dependencies | rt | six publishable crates (ADR-013 D12); placeholders removed (`6706ed0`); `cargo deny`, `check-independence.sh` and `check-tokio.sh` pass |
| PASS | First-party safe Rust throughout | both | rt `6706ed0`; http `703f5f7` |
| PASS | Tests derived from ADR requirements | both | clause by clause in `adr-traceability.md` in both repositories, which lists what is partial or unverified |

## Runtime correctness

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Reference executor excluded from default eligibility while it loses tasks | rt | ADR-009 D10(f) and C9 (Proposed) |
| FAIL | Reference executor drop race fixed | rt | the released `async-executor` 1.14.1 still loses the task and is still the development default; it is excluded from final default eligibility (ADR-009 D10). Filed upstream as [smol-rs/async-executor#167](https://github.com/smol-rs/async-executor/issues/167); the fix tried on a throwaway copy is not carried |
| PASS | Recursive destruction and cancellation chains | rt | `destruction.rs` and lifecycle tests, `897b9c1` |
| UNVERIFIED | No lost wake-ups, stranded tasks or unresolved join handles | rt | the first-party schedulers pass the foreign-wake-against-shutdown race in tests on every policy and in loom models of the shared, owned and lending queues; the released reference strands a task (row above) |
| PASS | Runtime ownership, socket lifecycle and shutdown semantics | rt | ADR-013 D5 and its tests, `897b9c1`, macOS and hosted Linux |
| PASS | Scheduler fairness and self-wake behaviour | rt | `fairness.rs`, `897b9c1` |
| PASS | Miri, loom, stress and lifecycle tests | rt | full gates `897b9c1`; covered sources have changed since, and hosted Loom passes at `0f65aa0` |

## HTTP at 1,000 clients and 4 workers (priority)

Figures are `turul-http`'s, from its `benchmarks/rpc/results/`. The throughput row is two three-run sessions on turul-rt `d2e7305` over every scheduler (in the second, one file of this tree was uncommitted: the `turul-http` pin). Other rows cite its earlier runs.

**Saturated requests a second do not rank servers on this host.** What caps them is the macOS loopback path (`turul-http` `3298b81`, `docs/plans/performance.md`, "What caps throughput"). The throughput target cannot be judged on one machine: servers are compared here by CPU a request at a fixed offered load, and capacity needs a load generator on a second machine. The saturated ratios below may be capped by that ceiling and do not measure capacity, so the throughput half of the first row is not judged.

| Status | Measure | Result | Target |
| --- | --- | --- | --- |
| FAIL | Requests a second and CPU a request | at 1,000 clients, against Turul on Tokio in the same session: throughput 0.90× to 0.97× across nine native schedulers (`owned` 0.67×), CPU a request at saturation 1.04× to 1.17× (`owned` 0.44×, about one core busy) (`turul-http` C2, C4) | ≥ 1.00× and ≤ 1.00× |
| PASS | Overload and recovery | no failure and no leaked handler in 18 phases; median p99 recovers (its O1) | recovers |
| UNVERIFIED | p99 | at 75,000 a second offered, native 143 µs against Tokio 128 (1.12×, `turul-http` H2); not comparable at saturation (H3) | within 5% |
| UNVERIFIED | Failed requests | none when connections open first; 15 resets in one of 15 native runs when 1,000 connect at once (`turul-http` H6) | 0 |

| Status | Runtime cause to find | Who | Lead, not yet a cause |
| --- | --- | --- | --- |
| PASS | Memory at saturation | rt | live memory is 27.9 MB in every sample; the higher peaks are freed pages the macOS allocator keeps (`turul-http` H5, M2 at `710dd7b`). Why only some runs keep them is unknown; Linux not measured |
| UNVERIFIED | Tail latency of Turul on Tokio | rt | lock waits on one cancellation token's child list are a lead. Splitting the list moved context switches but no throughput, and was not adopted (`benchmarks/rpc/results/token-shards.tsv` in turul-http) |
| PASS | Overload recovery | http | its O1 |
| UNVERIFIED | CPU cost of open event streams | rt | 1.3× to 1.9× Tokio's an event on the reference, across one to eight workers ([performance-investigation.md](performance-investigation.md)); timers alone do not explain it. Next: a profile that separates the reactor, the wake-up and writing |
| UNVERIFIED | Burst of connections on a server already carrying 500 event streams | rt | at 4,500 clients native lost a median of 438 against 17 for Tokio, whose runs span 0 to 439; an idle server shows no native-specific loss. The shared reactor and the scheduling path are the suspects (`turul-http` `docs/plans/connection-burst-investigation.md`) |
| UNVERIFIED | Capacity | both | needs a second machine to generate load: the macOS loopback path caps saturated throughput |
| UNVERIFIED | Throughput and CPU deficit, and why scheduler choice barely moves it | rt | scheduler choice moves CPU: at saturation the first-party forms other than `owned` and `owned-lending` take 21.4 to 21.8 µs a request, the reference 22.3 to 24.1, Tokio 20.4 to 20.6 (`turul-http` C2, C4). Except for `owned`, it moves throughput little. Native re-arms its poller once a write (Y1) and costs about twice the CPU a fired timer ([scheduler-results.md](scheduler-results.md)); that these cause the remaining gap is not shown by experiment |

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Latest build, confirmed worker counts, corrected charts, every retained candidate, plain hyper baseline, validated responses, throughput, CPU, memory, system calls, context switches, p50 to p99.9, saturation and equal load | http | on current crate sources, 4 server workers, no failed request: all ten schedulers and Turul on Tokio at 1,000 clients (`turul-http` C2, C4, turul-rt `d2e7305`); plain hyper, burst and system calls with Turul Tokio and the reference (B1, `d451e1e`). The load client checks status, content type and body of every response. Three runs a cell, ranges and no confidence intervals; the overview chart states 4 workers |

## Scheduler and application performance

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Spawn and join at 1, 2, 4 and 8 producers; messaging with one and several workers | rt | [scheduler-results.md](scheduler-results.md), `e4c493b`, macOS only. Spawn and the harness messaging cells cover all ten candidates, plain Tokio and the Tokio backend; the one-worker messaging study covers six candidates and plain Tokio |
| PASS | Selective wake-ups, watched scheduling, LIFO fairness, idle CPU | rt | [scheduler-results.md](scheduler-results.md) (six candidates); `turul-rt-executor/tests/fairness.rs`, which does not test starvation in the owned forms. Watched uses the most CPU on sparse work |
| PASS | Timer overhead | rt | lateness for every candidate and CPU for each fired timer for six: [scheduler-results.md](scheduler-results.md). Finding: native costs more CPU a timer than the Tokio backend, whatever the scheduling policy |
| PASS | JSON-RPC and SSE workloads, coalescing, first-event and inter-event latency, cancellation | http | batch, stream, mixed, cancel and disconnect at 64 clients (`turul-http` C3) and SSE with coalescing and event latency (S1). Cancel and disconnect were each the only load: see the next row |
| FAIL | Control and cancellation responsiveness while other load saturates the server | rt, http | `worker-local-handoff` beside computing tasks that yield, p99. Fixed work: default settings 15 and 33 ms (`mio-few`, `async-io`), with the turn settings 1.5 to 1.6 ms, Turul on Tokio 3.4 ms, Tokio with `event_interval` 7 1.2 ms. Cancellable work (unequal between servers, so no exact ranking), cancel p99: defaults 22 to 49 ms, with settings 1.1 to 1.2, Tokio 3.8, Tokio tuned 0.68 ([ADR-009](../adr/ADR-009-executor-scheduling-policy.md) D7). The settings are not the default, and computing that never yields still delays every backend. `turul-http`'s handlers do not yield and it saw no such delay |
| PASS | Retained scheduling policies identified and justified | rt | decided by the maintainer: `worker-local-watched` and `worker-local-handoff` lead, `worker-local` is the baseline, no candidate deleted before Linux validation; figures in [scheduler-results.md](scheduler-results.md) and `turul-http` C2, C4 |

## Evidence and reliability

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Measurements name their code revisions | both | report headers; rt `412a3cf`, http `d689020` |
| UNVERIFIED | Matching CPU and count intervals, repeats with intervals, raw data kept, honest labels | both | CPU and operations are counted over one window and raw rows are kept; scheduler cells carry intervals, the HTTP cells have two to five runs and ranges only, and the system-call figures are one trace |
| DEFERRED | 30-minute comparative soaks | http | first runs use 2-minute soaks |
| PASS | Overload, recovery and bounded memory | http | `turul-http` O1 (no failure or leaked handler, p99 recovers, about 105,000 a second served under 250,000 offered) and K1, 2-minute soaks |

## Packaging and release readiness

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Four placeholder crates removed | rt | `6706ed0` |
| PASS | Six runtime packages: offline gate, extracted-package tests, downstream app, native, Tokio and both | rt | `scripts/check-package.sh`, `6706ed0` |
| PASS | Two transport packages and their downstream app | http | `turul-http` `check-package.sh` against turul-rt `6706ed0`, at `345a7cb` |
| PASS | Clean and incremental compile costs | rt | [scheduler-results.md](scheduler-results.md): clean, and after touching the consumer's own `main.rs`, for no, one and both backends; macOS only, other processes running. A change inside a dependency is not measured |
| PASS | Licences, metadata and README links | both | `check-package.sh` in both repositories checks licences, metadata and links in the packages |
| PASS | Nothing published; versions 0.0.1 | rt | `publish = false` everywhere |

## Repository and CI

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| UNVERIFIED | All local gates pass on the final revisions, hosted CI green, pins resolve | both | crate sources have changed since the last full local run, all 20 gates fresh at `d2e7305`; six hosted workflows green at `b068138`, including `turul-http`'s gates against that tree; `turul-http` 24/24 gates and five workflows at `6f36f09`, pinning `d451e1e` |
| PASS | README badges reflect real verification, including coverage | rt | all render from `main` and hosted results at `4240eef`; coverage 59.0% of lines |
| UNVERIFIED | Documents aligned; final architecture and correctness review | both | Opus review of both repositories applied in `3c17549`; crate sources have changed since, so it is repeated at the freeze. The maintainer's own review is separate |
| PASS | Main pushed and working trees clean | both | both mains pushed and clean on 2026-12-23 |
| PASS | Outstanding decisions documented with owners | rt | each open question is the maintainer's and is in the ADR it belongs to ([index](../adr/README.md)); unfinished checks carry their owner in this file |

## After parking, before framework migration

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| DEFERRED | Ubuntu 26.04 ARM64 VM with Lima and VZ | maintainer | [roadmap.md](roadmap.md) |
| DEFERRED | Correctness and comparative performance on Linux, epoll and scheduling behaviour, correctness fixes | both | |
| DEFERRED | ADR-001's framework-default acceptance criteria | maintainer | |
