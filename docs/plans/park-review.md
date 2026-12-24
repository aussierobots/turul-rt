# Pre-park review checklist

Started 22 December 2026. Parking is not complete until the maintainer's independent review.

**Status:** PASS has evidence on a named revision. FAIL is checked and not met. UNVERIFIED has not been checked. DEFERRED is by decision to later. `rt` is this repository, `http` is `turul-http`.

turul-http owns the HTTP, SSE, overload, soak and transport-packaging items and keeps their statuses in its own `docs/plans/park-review.md`; they are not copied here. turul-rt owns the runtime causes. Neither reruns the other's recorded results; each runs its own gates against a new pin of the other.

**Parking is deferred.** From 2026-12-23 both repositories are in a performance phase: to beat an equally tuned Tokio on representative A2A and MCP workloads, by the fixed-rate criteria in ADR-001 (Confirmation). This checklist is kept for the later parking review; final soaks are deferred with it.

## Current work

| Task | Work | Owner | Stops when |
| --- | --- | --- | --- |
| 1 | Freeze the comparison: one revision pair, equal completed work, fixed computing, stream counts and cancellation; tuned Tokio given the same budget as native | rt, http | it is reproducible and the candidates' correctness checks pass |
| 2 | Show or disprove a mixed-workload advantage: HTTP, RPC and SSE, with runtime-only controls; 3 screening runs, then 7 to 10 paired runs of what is promising | http, rt | **not met** on the first agent-shaped validation (`turul-http` `ea24dac`): ahead of stable Tokio, behind its unstable hand-off with about one worker computing |
| 3 | Consolidate: this review, ADR-009 D7 and the READMEs; historical figures apart from current ones | rt, http | the outcome and any blocker are written down |

Since 2026-12-24 (maintainer): work goes to measured HTTP, streaming and cancellation bottlenecks on A2A and MCP workloads; no further runtime-only optimisation without evidence that it helps an application.

Performance is now measured on bare-metal Linux x86_64 (`roadmap.md`), by sessions on that machine. The first results, without HTTP (`benchmarks/runtime-contract/README.md`, Linux), have native's default well ahead of default Tokio and well behind `event_interval` 7 on p99 beside computing, whether the server is pinned or not. With 250 µs turns native is ahead of `event_interval` 7 in two of the three mixes and level at the median in the third; `turul-http` has since measured that setting over HTTP there; its figures are not recorded here. The open finding it starts from: under the `a2a` load at 100,000 requests a second on macOS, native is level with tuned Tokio on CPU and near it on p99, but its median control latency is 3.16 times Tokio's (254 µs against 81) and poll 1.61 times (`turul-http` `a584b2b`; wake and lock calls in `performance-investigation.md`). On Linux, over HTTP at `a2a-100k`, where native's default queues what its driver wakes looks to account for much of the gap on streaming and part of it on poll, and not for control p99 (`performance-investigation.md`, short runs).

Stopped: chasing saturated loopback throughput, full gates during experiments, new subsystems, and explaining superseded results. Scheduling by execution class waits for these three.

## Architecture and Rust practice

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | ADRs of both repositories consistent with each other | rt | reviewed 2026-12-24 against code; the stale statements found are corrected here (`ddc1cb1`) and in `turul-http` (`5142920`) |
| PASS | Facade and core dependency separation | rt | `check-independence.sh`, `6706ed0` |
| PASS | Public preludes backend-independent | both | rt `6706ed0`; http `703f5f7` |
| PASS | Builders, macros and selection follow one convention | both | ADR-013 confirmation rows and `check-independence.sh` here; `tests/two_runtimes.rs` in `turul-http` at `345a7cb` |
| PASS | No backend selection repeated in examples or consumers | both | rt `6706ed0`; http `703f5f7` |
| UNVERIFIED | No unnecessary crates, abstractions or dependencies | rt | crates and dependencies are checked (ADR-013 D12, `cargo deny`, `check-independence.sh`, `check-tokio.sh`); nothing establishes that there is no unnecessary abstraction |
| PASS | First-party safe Rust throughout | both | rt `6706ed0`; http `703f5f7` |
| UNVERIFIED | Tests derived from ADR requirements | both | traced clause by clause in `adr-traceability.md` in both repositories, which lists what is partial or unverified |

## Runtime correctness

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Reference executor excluded from default eligibility while it loses tasks | rt | ADR-009 D10(f) and C9 (Proposed) |
| DEFERRED | Reference executor drop race fixed | rt | the released `async-executor` 1.14.1 still loses the task. It is no longer the development default and is excluded from final default eligibility (ADR-009 D10). Filed upstream as [smol-rs/async-executor#167](https://github.com/smol-rs/async-executor/issues/167); the fix tried on a throwaway copy is not carried |
| PASS | Recursive destruction and cancellation chains | rt | `destruction.rs` and lifecycle tests; hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Bounded models and tests, not a proof of liveness |
| UNVERIFIED | No lost wake-ups, stranded tasks or unresolved join handles | rt | the first-party schedulers pass the foreign-wake-against-shutdown race in tests on every policy and in loom models of the shared, owned and lending queues; the released reference strands a task (row above) |
| PASS | Runtime ownership, socket lifecycle and shutdown semantics | rt | ADR-013 D5 and its tests; hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Bounded models and tests, not a proof of liveness |
| PASS | Scheduler fairness and self-wake behaviour | rt | `fairness.rs`; hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Bounded models and tests, not a proof of liveness |
| PASS | Miri, loom, stress and lifecycle tests | rt | hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Bounded models and tests, not a proof of liveness |

## HTTP at 1,000 clients and 4 workers (priority)

The figures in this section are earlier ones, from saturated and fixed-rate runs before the current criteria. The current comparison is in [ADR-009](../adr/ADR-009-executor-scheduling-policy.md) D7.

Figures are `turul-http`'s, from its `benchmarks/rpc/results/`. The throughput row is two three-run sessions on turul-rt `d2e7305` over every scheduler (in the second, one file of this tree was uncommitted: the `turul-http` pin). Other rows cite its earlier runs.

**Saturated requests a second do not rank servers on this host.** What caps them is the macOS loopback path (`turul-http` `3298b81`, `docs/plans/performance.md`, "What caps throughput"). The throughput target cannot be judged on one machine: servers are compared here by CPU a request at a fixed offered load, and capacity needs a load generator on a second machine. The saturated ratios below may be capped by that ceiling and do not measure capacity, so the throughput half of the first row is not judged.

| Status | Measure | Result | Target |
| --- | --- | --- | --- |
| FAIL | CPU a request (throughput waits for a second machine) | at 1,000 clients, against Turul on Tokio in the same session: throughput 0.90× to 0.97× across nine native schedulers (`owned` 0.67×), CPU a request at saturation 1.04× to 1.17× (`owned` 0.44×, about one core busy) (`turul-http` C2, C4). Those are on the `async-io` reactor, the default when measured. With `mio-few`, the default on Unix with workers since 2026-12-24, CPU a request at fixed offered rates was 0.93× to 0.97× of Tokio, 10 paired runs, `260a6f3` (`turul-http` `docs/plans/performance.md`). At fixed rates against `event_interval` 7, over HTTP with the default settings: 1.08 at 50,000 echo requests a second (interval includes 1) and 0.95 to 0.96 elsewhere below overload (`turul-http` `565701a`, `paired-*.tsv`); a later 3-run session gave 0.88 to 1.04 (`1ce4fb9`, `summon-*.tsv`), so the lead is not established. Echo without HTTP: 1.09 to 1.17 (`wake-one-echo.tsv`). Leaving out the second wake-up takes that to 0.96 there; over HTTP it showed no gain (runtime-contract README). Waking another worker for tasks queued between polls, which ends a stall, is 1.07× and 1.04× of the echo cost before it (`wake-fix-cpu.tsv`) | ≤ 1.03× equally tuned Tokio |
| UNVERIFIED | p99 | at 75,000 a second offered, native 143 µs against Tokio 128 (1.12×, `turul-http` H2); not comparable at saturation (H3) | within 5% |
| UNVERIFIED | Failed requests | none when connections open first; 15 resets in one of 15 native runs when 1,000 connect at once (`turul-http` H6) | 0 |

| Status | Runtime cause to find | Who | Lead, not yet a cause |
| --- | --- | --- | --- |
| PASS | Memory at saturation | rt | live memory is 27.9 MB in every sample; the higher peaks are freed pages the macOS allocator keeps (`turul-http` H5, M2 at `710dd7b`). Why only some runs keep them is unknown; Linux not measured, and bounded live memory across workloads is not established |
| UNVERIFIED | Tail latency of Turul on Tokio | rt | lock waits on one cancellation token's child list are a lead. Splitting the list moved context switches but no throughput, and was not adopted (`benchmarks/rpc/results/token-shards.tsv` in turul-http) |
| UNVERIFIED | CPU cost of open event streams | rt | 1.3× to 1.9× Tokio's an event on the reference, across one to eight workers ([performance-investigation.md](performance-investigation.md)); timers alone do not explain it. Next: a profile that separates the reactor, the wake-up and writing |
| UNVERIFIED | Burst of connections on a server already carrying 500 event streams | rt | at 4,500 clients native lost a median of 438 against 17 for Tokio, whose runs span 0 to 439; an idle server shows no native-specific loss. The shared reactor and the scheduling path are the suspects (`turul-http` `docs/plans/connection-burst-investigation.md`) |
| UNVERIFIED | Capacity | both | needs a second machine to generate load: the macOS loopback path caps saturated throughput |
| UNVERIFIED | Throughput and CPU deficit, and why scheduler choice barely moves it | rt | scheduler choice moves CPU: at saturation the first-party forms other than `owned` and `owned-lending` take 21.4 to 21.8 µs a request, the reference 22.3 to 24.1, Tokio 20.4 to 20.6 (`turul-http` C2, C4). Except for `owned`, it moves throughput little. Native re-arms its poller once a write (Y1) and costs about twice the CPU a fired timer ([scheduler-results.md](scheduler-results.md)); that these cause the remaining gap is not shown by experiment |

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| UNVERIFIED | Latest build, confirmed worker counts, corrected charts, every retained candidate, plain hyper baseline, validated responses, throughput, CPU, memory, system calls, context switches, p50 to p99.9, saturation and equal load | http | measured before the `mio` reactors and turn settings, so the current combinations are not all covered: all ten schedulers and Turul on Tokio at 1,000 clients (`turul-http` C2, C4, turul-rt `d2e7305`); plain hyper, burst and system calls at `d451e1e` |

## Scheduler and application performance

The passes in this section are measurements from before the `mio` reactors and turn settings, and candidate coverage varies between them.

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Spawn and join at 1, 2, 4 and 8 producers; messaging with one and several workers | rt | [scheduler-results.md](scheduler-results.md), `e4c493b`, macOS only. Spawn and the harness messaging cells cover all ten candidates, plain Tokio and the Tokio backend; the one-worker messaging study covers six candidates and plain Tokio |
| PASS | Selective wake-ups, watched scheduling, LIFO fairness, idle CPU | rt | [scheduler-results.md](scheduler-results.md) (six candidates); `turul-rt-executor/tests/fairness.rs`, which does not test starvation in the owned forms. Watched uses the most CPU on sparse work |
| PASS | Timer overhead | rt | lateness for every candidate and CPU for each fired timer for six: [scheduler-results.md](scheduler-results.md). Finding: native costs more CPU a timer than the Tokio backend, whatever the scheduling policy |
| PASS | JSON-RPC and SSE workloads, coalescing, first-event and inter-event latency, cancellation | http | batch, stream, mixed, cancel and disconnect at 64 clients (`turul-http` C3) and SSE with coalescing and event latency (S1). Cancel and disconnect were each the only load: see the next row |
| FAIL | Control and cancellation responsiveness while other load saturates the server | rt, http | On Linux x86_64, runtime-only, 5 paired runs in each of three placements (`linux-*-mixed.tsv`), p99 of short, control and cancel requests: 0.27 to 0.49 of default Tokio and 1.32 to 2.01 times `event_interval` 7, fixed computation included; with 250 µs turns (`linux-turn250-mixed.tsv`, one placement) 0.70 to 0.89 with about one worker computing and beside cancellable computing, and 1.02 to 1.03 beside about three of fixed computing, intervals reaching 1.14. On macOS, the development default, runtime-only, 5 paired runs (`default-screen-mixed.tsv`), p99 of short, control and cancel requests beside computing with cancellation: 0.31 to 0.36 of default Tokio, 0.55 to 0.61 of `event_interval` 31, and 1.8 to 2.0 times `event_interval` 7. Beside fixed computation native cannot be told apart from 31 or 7 (intervals cross 1). Over HTTP with the default settings against `event_interval` 7, `mcp-long` at 50,000 a second, 10 paired runs (`turul-http` `565701a`, `paired-expand.tsv`): beside handlers that do not yield, p99 of calls, lists and notifications 0.44 to 0.46 and control 0.73 (0.45 to 1.19); against its unstable hand-off, short requests 1.51 to 1.73 and control 1.25 (0.95 to 1.65). Without HTTP, 250 µs turns take the cancellation mix to 0.70 to 0.88 of `event_interval` 7 (`wake-one-mixed.tsv`); over HTTP they showed no clear gain (`turul-http` `1ce4fb9`). A 3-round screen on Linux (`linux-screen-*.tsv`, d53b29c): against default native, 250 µs turns give 0.38 to 0.73 p99 beside yielding computing at the same echo CPU, and control p99 1.29 beside about one worker of computing that never yields; `mio`, `reactor` and summon `any` take 1.22 to 1.29 times default native's echo CPU a request. In 10 paired runs (`linux-paired-*.tsv`), 250 µs turns against Tokio with `event_interval` 3 fail: control p99 1.20 [1.11, 1.30] beside cancellable computing, p50 4.0 to 5.2 times beside fixed computing, and latency ahead or level beside computing that never yields except cancel p99 with about three workers computing. Earlier settings: `worker-local-handoff`, echo, p99 of short and control requests. Computing that yields, fixed work: turns of 200 tasks 14 to 34 ms (`mio-few`, `async-io`), turns of 1 ms or shorter 1.2 to 1.6, Tokio 3.4, tuned Tokio 0.9 to 1.2 (`turn-tuned-mixed.tsv`, `turn-short-mixed.tsv`); cancellation was not measured on fixed work. Computing that never yields, 10 ms, short requests, 5 runs (`turn-short-repeat.tsv`): about 1 of 4 workers computing, short turns 2.9 ms against 13.8 to 14.5 for Tokio; about 3 computing, turns of 200 tasks 31.6 against 36.5 for default Tokio, and short turns are worse at 48. Against Tokio built with its unstable settings the light-load advantage is gone: 2.58 to 3.25 ms with eager I/O hand-off, against 2.96 for native, 3 runs (`turn-unstable-screen.tsv`), and with about 3 computing it is level, 31.0 against 31.3 (`turn-unstable-heavy.tsv`). Over HTTP, `worker-local-handoff` on `mio-few`, 10 paired runs (`turul-http` `ea24dac`): control p99 0.19 to 0.30 of stable Tokio, 1.77 [1.34, 2.34] of its unstable hand-off, with one run of 29 failed cancellations and 3 connection errors, kind unknown, not repeated in 15 further runs (stable Tokio had 27 resets and errors over three of its 15). With computing calls on a second runtime, no lead of native over stably tuned Tokio shows (`turul-http` `2ac1924`, a three-run screen) |
| PASS | Retained scheduling policies identified and justified | rt | shortlist decided by the maintainer: `worker-local-watched` and `worker-local-handoff` lead, `worker-local` is the baseline, no candidate deleted before Linux validation. Which policy to keep is open; figures in [scheduler-results.md](scheduler-results.md) and `turul-http` C2, C4 |

## Evidence and reliability

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| UNVERIFIED | Measurements name their code revisions | both | report headers name revisions; not every run came from a clean tree (the priority section notes one), and some earlier raw rows were not kept |
| UNVERIFIED | Matching CPU and count intervals, repeats with intervals, raw data kept, honest labels | both | CPU and operations are counted over one window and raw rows are kept; scheduler cells carry intervals, the HTTP cells have two to five runs and ranges only, and the system-call figures are one trace |
| DEFERRED | 30-minute comparative soaks | http | first runs use 2-minute soaks |
| PASS | Overload, recovery and bounded memory | http | `turul-http` O1 on its revision (no failure or leaked handler, median p99 recovers, one native p99 157 to 254 µs; about 105,000 a second served under 250,000 offered) and K1, 2-minute soaks |

## WebAssembly (required before parking, 2026-12-24)

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | A backend that runs tasks, timers and cancellation in a browser | rt | through `turul-rt` in headless Chrome, an aborted task's timer cleared (`scripts/check-wasm.sh`, in hosted CI at `f2e48d8`) |
| PASS | A backend that runs tasks, timers and cancellation on a WASI host | rt | through `turul-rt` under Wasmtime, an aborted task's timer released, three examples run as commands (`scripts/check-wasm.sh`, in hosted CI at `f2e48d8`) |
| UNVERIFIED | HTTP on those hosts: outgoing requests from the browser, and serving and calling over `wasi:http` | http | `turul-http` reports its `fetch` client passing in headless Chrome and a `wasi:http` adapter run under Wasmtime (2026-12-24); neither is shown through `turul-rt` or in hosted CI |

## Packaging and release readiness

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Four placeholder crates removed | rt | `6706ed0` |
| PASS | Six runtime packages: offline gate, extracted-package tests, downstream app, native, Tokio and both | rt | `scripts/check-package.sh`, `6706ed0` |
| PASS | Two transport packages and their downstream app | http | `turul-http` `check-package.sh` against turul-rt `6706ed0`, at `345a7cb` |
| PASS | Clean and incremental compile costs | rt | [scheduler-results.md](scheduler-results.md): clean, and after touching the consumer's own `main.rs`, for no, one and both backends; macOS only, other processes running. A change inside a dependency is not measured |
| PASS | Licences, metadata and README links | both | `check-package.sh` checks licences, the packaged tests and application, and that relative links resolve inside each package (`d57bf7a`); web links are not fetched. `turul-http` keeps its own status |
| PASS | Nothing published; versions 0.0.1 | rt | `publish = false` everywhere |

## Repository and CI

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| UNVERIFIED | All local gates pass on the final revisions, hosted CI green, pins resolve | both | crate sources have changed since the last full local run, all 20 gates fresh at `d2e7305`; six hosted workflows green at `b068138`, including `turul-http`'s gates against that tree; `turul-http` 24/24 gates and five workflows at `6f36f09`, pinning `d451e1e` |
| PASS | README badges reflect real verification, including coverage | rt | all read `main`; line coverage 61.4% at `94590cf` |
| UNVERIFIED | Documents aligned; final architecture and correctness review | both | Opus review of both repositories applied in `3c17549`; crate sources have changed since, so it is repeated at the freeze. The maintainer's own review is separate |
| UNVERIFIED | Main pushed and working trees clean | both | checked at the freeze |
| PASS | Outstanding decisions documented with owners | rt | each open question is the maintainer's and is in the ADR it belongs to ([index](../adr/README.md)); unfinished checks carry their owner in this file |

## After parking, before framework migration

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| DEFERRED | Ubuntu 26.04 ARM64 VM with Lima and VZ | maintainer | [roadmap.md](roadmap.md) |
| DEFERRED | Correctness and comparative performance on Linux, epoll and scheduling behaviour, correctness fixes | both | |
| DEFERRED | ADR-001's framework-default acceptance criteria | maintainer | |
