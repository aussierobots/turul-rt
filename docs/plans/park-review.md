# Pre-park review checklist

Started 22 December 2026. Parking is not complete until the maintainer's independent review.

**Status:** PASS has evidence on a named revision. FAIL is checked and not met. UNVERIFIED has not been checked. DEFERRED is by decision to later. `rt` is this repository, `http` is `turul-http`.

turul-http owns the HTTP, SSE, overload, soak and transport-packaging items and keeps their statuses in its own `docs/plans/park-review.md`; they are not copied here. turul-rt owns the runtime causes. Neither reruns the other's recorded results; each runs its own gates against a new pin of the other.

**Parking is deferred.** From 2026-12-23 both repositories are in a performance phase. Since 2026-12-25 (maintainer) it has two tests at fixed rates. **Out of the box:** native's default against default Tokio on a combined A2A and MCP workload, with each single workload within limits too. **Competitive:** native's workload profiles against stable Tokio tuned equally for that workload. A profile is recommended only after it passes with no worker pinned to a core. This checklist is kept for the later parking review; final soaks are deferred with it.

## Current work

| Task | Work | Owner | Stops when |
| --- | --- | --- | --- |
| 1 | From the recorded scheduler trace, what differs when a native worker is woken and moved (previous CPU, sleep, idle CPUs, waker) | rt, on `oats` | the conditions explain more than half of the gap to Tokio, or do not, or the trace cannot decide |
| 2 | Screen Tokio's bound on a busy worker's events (8 and 32) in the tuned Tokio arm | http | screened before any further comparison |
| 3 | A write timeout, and a shutdown that a silent TLS peer cannot hold | http | both reproduced; each fix waits for the maintainer |
| 4 | Admission limits (ADR-001, `turul-http`'s ADR-005), the metrics that decide a comparison, the timing of held streams | maintainer | decided |

No default changes in this phase. ADR-002, ADR-006, ADR-013 and ADR-014 were accepted on 2026-12-25.

Where it stands on 2026-12-25, over HTTP on Linux (`turul-http` `e852430`, `docs/plans/performance.md`, "Linux, default and profiles", measured at `turul-rt` `be68808`, 10 paired runs, 4 server workers on 4 chosen processors, pinned a core each and unpinned). `mcp-long` is tool calls that compute for 10 ms without yielding.

- **Default against default Tokio:** fails on the combined workload (p50 of short requests to 1.48 times, control p50 1.85 times and held-stream delivery p99 3.4 to 4.8 times at 100,000 a second) and on A2A; it passes `mcp-long`. Its request p99s on the combined workload are far below Tokio's (control p99 0.08 times at 50,000, unpinned).
- **MCP against tuned stable Tokio:** passes, unpinned too, with `worker-local-slots` and `adaptive:50` turns: control p99 0.092 times at 60,000 a second unpinned, at 1.01 times the CPU. Behind Tokio's unstable eager hand-off in the screen. The `mixed-compute` preset is another setting: in a 3-run screen (`turul-http` `1c0eff6`) its control p50 on `mcp-long` at 60,000 a second unpinned was 3.8 times this one's, with no difference shown in control p99.
- **Newer settings against default Tokio** (`turul-http` `1c0eff6`, "Linux, newer turul-rt settings", crates as at `11c7e17`, 10 paired runs): `SUMMON=any`, `TURN=adaptive:250` and `FRESH_FIRST` 1 and 8 leave fewer ratios over than the default, and none passes the combined workload.
- **A2A against tuned stable Tokio:** fails. The screen's choice is worse unpinned than the native default (stream p99 2.35 times at 100,000). No setting passes.
- **Without HTTP** (`benchmarks/runtime-contract/README.md`): 250 µs turns do not win against `event_interval` 3, and p50 is 4 to 5 times beside fixed computing, where woken requests wait behind computations that have yielded (`performance-investigation.md`). A screen of `fresh_first`, without HTTP, narrows that wait and does not close it: with the default 1 ms turn, a bound of 8 takes short and control p50 there from 7.2 and 9.6 times Tokio's to 4.6 and 6.1; it was not run with 250 µs turns. The wait does not explain the A2A gap. A screen of worker-owned connections found `owned-lending` behind shared `mio-few`.

Stopped: chasing saturated loopback throughput, full gates during experiments, new subsystems, and explaining superseded results. Scheduling by execution class waits.

## Out of the box and by profile

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| FAIL | Default against default Tokio on the combined workload | http | 15 ratios over unpinned and 14 pinned, 10 of each with the interval above 1 (`turul-http` `e852430`) |
| FAIL | Default within limits on each single workload against default Tokio | rt, http | A2A over; `mcp-long` within (`turul-http` `e852430`) |
| UNVERIFIED | `mixed-compute` profile beats tuned stable Tokio | rt, http | the preset (`summon` `any`) is screened only, 3 runs, against `worker-local-slots` with `adaptive:50`, which passed pinned and unpinned: control p50 3.8 times as high unpinned (`turul-http` `1c0eff6`) |
| FAIL | `io-responsive` profile beats tuned stable Tokio | rt, http | no existing setting passes A2A; owned connections with lending have long held-stream tails over HTTP (`turul-http` `482e6f7`); a bound on what a busy look takes, off by default, lowers A2A `poll` p99 under a processor mask and does not pass (`performance-investigation.md`) |
| PASS | Profiles settable by builder, macro and environment, with precedence and errors on other backends | rt | built and tested: `native/src/tests.rs`, `turul-rt/src/tests.rs`; ADR-013 D7 and D11 |

## What the unverified rows are waiting for

| Waiting for | Rows | Owner |
| --- | --- | --- |
| A Linux run | `mixed-compute`; failed requests in a connection burst; CPU of open event streams; a burst onto 500 streams; every retained candidate with a plain hyper baseline | http, with rt for the profile |
| Work at the desk, possible now | gaps in the tests traced to ADRs; lost wake-ups, where some policies have no concurrency model; revisions and intervals in the reports | rt, with http for its own |
| The freeze | unnecessary abstractions (a review's judgement); documents aligned and final review; main pushed and trees clean | rt, http |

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
| PASS | Recursive destruction and cancellation chains | rt | `destruction.rs` and lifecycle tests; hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Chains of cancellation tokens recursed until 2026-12-26 and are covered by `token_api.rs`. Bounded models and tests, not a proof of liveness |
| PASS | Name lookup threads bounded on native | rt | at most 64 at once, configurable, tested in `turul-rt-native`. Lookups waiting for a place are not bounded (ADR-001, open) |
| FAIL | A wake from another thread during shutdown cannot deadlock that thread | rt | a task found after the queues closed is destroyed inside the schedule function, under whatever lock the waker holds; reproduced with `async-channel` wakes, older than the lookup bound |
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
| FAIL | p99 | on Linux against tuned stable Tokio, `a2a` p99 is 1.31 to 1.44 times at 50,000 requests a second and `mcp-long` is ahead, 10 paired runs (`turul-http` `30269dd`); the earlier macOS figure is superseded | within 5% |
| UNVERIFIED | Failed requests | none in the Linux fixed-rate runs; 15 resets in one of 15 native runs when 1,000 connect at once on macOS (`turul-http` H6), not rechecked on Linux | 0 |

| Status | Runtime cause to find | Who | Lead, not yet a cause |
| --- | --- | --- | --- |
| PASS | Memory at saturation | rt | live memory is 27.9 MB in every sample; the higher peaks are freed pages the macOS allocator keeps (`turul-http` H5, M2 at `710dd7b`). Why only some runs keep them is unknown; Linux not measured, and bounded live memory across workloads is not established |
| DEFERRED | Tail latency of Turul on Tokio | rt | explaining superseded results is stopped (maintainer, 2026-12-23). Lead recorded: `token-shards.tsv` in `turul-http` |
| UNVERIFIED | CPU cost of open event streams | rt | 1.3× to 1.9× Tokio's an event on the reference, across one to eight workers ([performance-investigation.md](performance-investigation.md)); timers alone do not explain it. Next: a profile that separates the reactor, the wake-up and writing |
| UNVERIFIED | Burst of connections on a server already carrying 500 event streams | rt | at 4,500 clients native lost a median of 438 against 17 for Tokio, whose runs span 0 to 439; an idle server shows no native-specific loss. The shared reactor and the scheduling path are the suspects (`turul-http` `docs/plans/connection-burst-investigation.md`) |
| DEFERRED | Capacity | both | needs a second machine to generate load (ADR-001, Confirmation) |
| DEFERRED | Throughput and CPU deficit, and why scheduler choice barely moves it | rt | explaining superseded results is stopped (maintainer, 2026-12-23); the current comparison is the Linux one above |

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
| FAIL | Control and cancellation responsiveness while other load saturates the server | rt, http | Linux x86_64, 10 paired runs against the best stable Tokio setting of each study, 2026-12-25: over HTTP the default's `a2a` control p99 is 1.44 times at 50,000 requests a second and its `mcp-long` control p99 0.16 times; against default Tokio its `a2a` control p99 is 1.37 to 1.46 times at 100,000 and 165,000 (`turul-http` `30269dd`); without HTTP, 250 µs turns give control p99 1.20 times beside cancellable computing (`linux-paired-summary.tsv`) |
| UNVERIFIED | Why native workers are moved between CPUs far more often than Tokio's under a CPU mask | rt | scheduler trace in `performance-investigation.md`: most moves follow another worker's wake; the cause is not known |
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
| PASS | HTTP on those hosts: outgoing requests from the browser, and serving and calling over `wasi:http` | http | `turul-http`: the `fetch` and `wasi:http` adapters pass `check-wasm.sh`, among its 31 gates passing on Linux at `b5f036d`. Not run: a body limit on `fetch`, a worker scope, a body failing after the head |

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
| UNVERIFIED | All local gates pass on the final revisions, hosted CI green, pins resolve | both | `turul-rt` `11c7e17`: hosted CI, Clippy, Loom, Safe Rust and Coverage green. Final revisions and pins are checked at the freeze |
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
