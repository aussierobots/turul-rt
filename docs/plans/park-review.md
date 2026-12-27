# Pre-park review checklist

Started 22 December 2026. Parking is not complete until the maintainer's independent review.

**Status:** PASS has evidence on a named revision. FAIL is checked and not met. UNVERIFIED has not been checked. DEFERRED is by decision to later. `rt` is this repository, `http` is `turul-http`.

turul-http owns the HTTP, SSE, overload, soak and transport-packaging items and keeps their statuses in its own `docs/plans/park-review.md`; they are not copied here. turul-rt owns the runtime causes. Neither reruns the other's recorded results; each runs its own gates against a new pin of the other.

**Parking is deferred.** From 2026-12-23 both repositories are in a performance phase. It reports three comparisons at fixed rates, always apart and none replacing another (ADR-001, Confirmation; maintainer, 2026-12-27). **Out of the box:** native's default against default Tokio on a combined A2A and MCP workload, with each single workload within limits too. **Competitive:** native's workload profiles against stable Tokio tuned equally for that workload. A profile is recommended only after it passes with no worker pinned to a core. **Research:** native against Tokio with settings only unstable builds offer; not part of the gate. Where computing runs is part of an arrangement and is stated with each result; `a2a-live` computes in slices that yield, `mcp-long` without yielding, the combined load both. This checklist is kept for the later parking review; final soaks are deferred with it.

## Current work

One order of priority (maintainer, 2026-12-26). The aim is native ahead on representative A2A and MCP workloads. Investigations are time-boxed, settings are not swept broadly, and configurable policies are kept.

| Priority | Work | Owner | Stops when |
| --- | --- | --- | --- |
| 1 | Wake placement: why native wakes workers whose previous CPU is busy ten times as often as Tokio. The time box is used and no mechanism is named: workers waking each other is ruled out, and no one route to sharing a CPU stands out ([`traces/sched-chain`](../../benchmarks/runtime-contract/traces/sched-chain)). No change made. Narrowed to wakes sent within 10 µs of waking, and CPUs held by threads other than workers | rt | maintainer to say whether it gets more time |
| 2 | Message passing with many pairs ([performance-investigation.md](performance-investigation.md), Message passing on Linux). Profiled: with 8 pairs hand-off keeps moving tasks between workers, and where tasks stay put native runs about 1.5 times the instructions of plain Tokio a message. No code changed. On one worker native takes 954 to 973 instructions a message against 620, the run queue the largest cost; unchanged | rt | path split: wrapper part reduced (row 3); what to do about native's run queue is open |
| 3 | Tokio spawn wrapper: kept as it is (maintainer, 2026-12-26). Compile-time specialisation deferred; native run-queue optimisation on [roadmap.md](roadmap.md) | rt | closed for now |
| 4 | Workload classes (ADR-002 D9, ADR-009), approved 2026-12-26: `TaskClass` (Control, User, Cpu, Blocking; unset is User) carried through the contract, saying which are implemented; bounded compute workers and protected control first, idle-worker lending after, with total workers comparable with Tokio's; policy set by builder, macro and variable, defaults unchanged; dispatch boundaries agreed with turul-http, frameworks and applications classify; ADRs updated. Built: `TaskClass` and separate compute workers, off by default. Control workers and lending were then built and measured, off by default. Not built: turul-http dispatch boundaries. From turul-http: a handler runs in its connection's task and can only move its computing work by spawning it; scopes spawn with a class (done 2026-12-26); turul-http's request context to follow. Measured 2026-12-27 against Tokio with a pool of its own, equal ticks and cancellations (five runs an arm, traces/compute-separation): in overload both keep short and control p99 under 0.5 ms against seconds, with no consistent leader; native's earlier lead did not repeat. Within capacity unseparated native is already best. CPU for equal work: native up to 6% more. Lending (`compute_lending`) stays off: under sustained overload a third compute worker computes as much as lending one, with lower p99. `control_workers` built; the study shows no benefit but cannot separate the worker from the extra spawn, so it stays off | rt | A2A, MCP and combined against equally tuned Tokio: CPU, latency, cancellation and starvation |

Also open, outside that order:

| Item | Owner | State on 2026-12-26 |
| --- | --- | --- |
| Tokio tuning set alike by builder, attribute and variable, backend-specific settings explicit (maintainer, 2026-12-26) | rt | done: code, builder, attribute and variable |
| An example application combining the agent workloads ([agent-workloads.md](agent-workloads.md)) | rt | not built |
| Admission: a configurable limit on reserved work, for the runtime and for a task scope, `spawn` unchanged, ADRs first (approved 2026-12-27) | rt | built (ADR-002 D11), off unless set; frameworks have yet to use it |
| Lending lifecycle tests: cancellation while a borrowed task runs, and a destructor that panics in one (approved 2026-12-27) | rt | done; they found a panicking destructor reported as `Panicked` after a scope's cancel, fixed |
| Where slow A2A requests spend their time, stage by stage for the same request, capped and uncapped kept apart (approved 2026-12-27) | rt, with http | done for sampled polls ([`traces/a2a-stages`](../../benchmarks/runtime-contract/traces/a2a-stages/README.md)): the wait is before the server reads, not on the response side |
| Whether another worker was idle while a woken connection task waited; it decides whether a change to stealing or waking could help | rt | to do |
| A re-run against the unchanged pin beside any A2A candidate (approved 2026-12-27) | rt, with http | waits for a candidate |
| Fairness runs: the loads with computing on the serving workers and on workers of its own, both sides, Tokio also with its busy-event cap, `a2a-live` also without its computing calls, default against default beside them (maintainer, 2026-12-27) | rt | done: [fairness runs](../../benchmarks/runtime-contract/traces/fairness/README.md). Native's tuned setting is ahead of the best stable Tokio arrangement measured on `mcp-long` and the combined load, behind on `a2a-live` |
| Whether the results justify a better native default. [Measured 2026-12-27](../../benchmarks/runtime-contract/traces/tuned-echo/README.md): the tuned HTTP setting costs 28 to 30% more echo CPU, from `worker-local-slots`. Today's scheduler with `tasks:7` and 32 busy events costs 0 to 3% there, and against default Tokio on the HTTP loads passes, fails and leaves open 37/3/7 where today's default has 30/9/8; it gives up `mcp-long` control p99 (1.41× today's default) and some message cost (mostly to 12%, one case 28%). No change without the maintainer's approval | rt, then maintainer | candidate found; awaiting the maintainer |
| A report on readiness for framework migration, after the two targeted A2A changes allowed by the plan below (maintainer, 2026-12-27) | rt | after those |
| `turul-http`'s admission limits (its ADR-005), and the operations and rates of the next campaign | maintainer | to be decided |
| Whether the executor's cleanup thread stays there or moves to the native backend | maintainer | `CLAUDE.md` keeps thread creation to backend crates |
| The wording of ADR-001 | maintainer | stays Proposed until reviewed |

Anything promised to the maintainer, or approved by them, is added to one of these two tables when it is said, and leaves only when it is done or they drop it.

No default changes in this phase. ADR-002, ADR-006, ADR-013 and ADR-014 were accepted on 2026-12-25.

Stopped: chasing saturated loopback throughput, full gates during experiments, new subsystems, and explaining superseded results. Scheduling by execution class waits.

## Plan for the failing rows

The FAIL rows share one main gap, A2A latency against Tokio, but not only tails: the default settings also fail on medians (`a2a-live` stream p50 2.26× under a mask and 2.59× pinned; combined control p50 2.04× and 2.34×) and on delivery timed from the send. `a2a-live` does compute: 500 tool calls a second of about 1.5 ms, in slices, on the workers that serve. Whether they cause part of the gap has not been measured; a run with them removed or on workers of their own would say, and comes before a scheduler change. The steps run in order, each with a stop condition; the limits of ADR-001 are not changed to pass them.

Two limits on the MCP lead (`turul-http` `docs/plans/performance.md`). It is over stable Tokio: with the unstable `eager_driver_handoff`, reported apart and not in the gate, Tokio's `mcp-long` control p99 was 0.03× to 0.07× of stable Tokio's and native's profile 1.39× to 1.48× of it (screen). With computing on separate workers for Tokio, an older three-run screen showed no lead; the eight-round [fairness runs](../../benchmarks/runtime-contract/traces/fairness/README.md) on current code supersede it: native, computing on its serving workers, has p99 ratios of 0.34 to 0.60 against Tokio with four computing workers on `mcp-long` and the combined load, one measure failing (`mcp-long` `notify` p50, 1.17×).

| Step | What | Stop when |
| --- | --- | --- |
| 1 | Measure the failing rows again on the current revision with the equal-work harness (`turul-http` `073eac0` or later), judged pass, fail or inconclusive; add paired rounds only where inconclusive. The figures behind the rows predate these changes | every row has a current verdict |
| 2 | Trace `a2a-live` wake to run, split by who woke: the timer thread, the reactor, a worker. Ticking streams make timers a suspect that has not been measured | the slow wakes are attributed, or the trace cannot tell and the one capture that would is named |
| 3 | One change for the largest cause. If timers: timers driven by the workers (ADR-009 D7 allows building alternatives a measurement justifies). If wake placement: change which sleeping worker is woken. Off by default | A2A p99 improves by 10% or more without loss elsewhere, or the change is recorded as not helping |
| 4 | If A2A still fails after two such changes, report the gap and ask the maintainer whether to park with it as a known limit | the maintainer decides |

State on 2026-12-27. Step 1: measured again (`turul-http` `bc54283`, on `turul-rt` `694f766`, 10 rounds, `a2a-live` and combined together; pass / fail / inconclusive, under the four-CPU set then pinned): default against default Tokio 14/15/5 and 17/13/4; the slots setting against Tokio looking every seven tasks 24/7/3 and 23/2/9; with at most 32 events a busy look 20/5/9 and 21/3/10. Those counts time held-stream delivery from the send. ADR-001 judges an event a timer schedules from when it was due, and the same rows counted so give 17/12/5 and 19/12/3 for the default, 26/6/2 and 25/1/8 for the slots setting and 22/4/8 and 23/2/9 with the 32 events, where every remaining failure is on `a2a-live`. The A2A gap remains. Step 2: done ([`traces/a2a-waits`](../../benchmarks/runtime-contract/traces/a2a-waits/README.md)). Thread wake-ups are not where requests wait. Default native waits longer in the socket, which the existing settings for short turns cut without changing a default. For those settings the trace does not show why native is still behind Tokio, so step 3 has no chosen change and none of the two has been used. The helper threads' wait for a CPU is an untested lead. A stage trace of sampled polls ([`traces/a2a-stages`](../../benchmarks/runtime-contract/traces/a2a-stages/README.md), `turul-rt` `4c65f51`) then found the response side costing native nothing extra: its slow requests wait for the socket to be seen ready and then for the task to be polled. In that set the plain server's poll p99 was 1.68 times Tokio's without the event cap and 1.10 with it, control 1.65 and 1.47. Next: whether another worker was idle during the task wait.

## Out of the box and by profile

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| FAIL | Default against default Tokio on the combined workload | http | `a2a-live` and `combined` at 100,000/s, 10 runs: 15 of 34 ratios fail under a mask and 13 pinned; `combined` held-stream delivery p99 7.60 and 3.68 times (`turul-http` `bc54283`, on `turul-rt` `694f766`) |
| FAIL | Default within limits on each single workload against default Tokio | rt, http | A2A over; `mcp-long` within (`turul-http` `e852430`) |
| UNVERIFIED | `mixed-compute` profile beats tuned stable Tokio | rt, http | the preset (`summon` `any`) is screened only, 3 runs, against `worker-local-slots` with `adaptive:50`, which passed pinned and unpinned: control p50 3.8 times as high unpinned (`turul-http` `1c0eff6`) |
| FAIL | `io-responsive` profile beats tuned stable Tokio | rt, http | no setting passes A2A: `worker-local-slots` with 7-task turns fails 7 of 34 ratios under a mask and 2 pinned, 5 and 3 with 32 events a busy look, mostly A2A tail latency (`turul-http` `bc54283`, on `turul-rt` `694f766`) |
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
| PASS | Name lookup threads bounded on native | rt | at most 64 at once, configurable, and optionally how many wait; tested in `turul-rt-native` |
| PASS | A wake from another thread during shutdown cannot deadlock that thread | rt | the task goes to a cleanup thread, one at a time in a process (ADR-002 D2); a unit test and the loom wake models fail without it |
| UNVERIFIED | No lost wake-ups, stranded tasks or unresolved join handles | rt | the first-party schedulers pass the foreign-wake-against-shutdown race in tests on every policy and in loom models of the shared, owned and lending queues; the released reference strands a task (row above) |
| PASS | Runtime ownership, socket lifecycle and shutdown semantics | rt | ADR-013 D5 and its tests; hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Bounded models and tests, not a proof of liveness |
| PASS | Scheduler fairness and self-wake behaviour | rt | `fairness.rs`; hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Bounded models and tests, not a proof of liveness |
| PASS | Miri, loom, stress and lifecycle tests | rt | hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Bounded models and tests, not a proof of liveness |

## HTTP at 1,000 connections and 4 workers

Current figures are those above. Capacity is not judged: it needs a load generator on a second machine (ADR-001, Confirmation).

| Status | Measure | Result | Target |
| --- | --- | --- | --- |
| UNVERIFIED | CPU a request | 1.01 to 1.03 times tuned Tokio for `worker-local-slots` with 7-task turns (`turul-http` `b92a4e4`, 20 rounds); not measured again for the current default | ≤ 1.03× equally tuned Tokio |
| FAIL | p99 | `a2a-live` over the limit, `mcp-long` ahead (same rows) | within 5% |
| UNVERIFIED | Failed requests | none in the Linux fixed-rate runs; resets when 1,000 connect at once, seen on macOS (`turul-http` H6), not rechecked on Linux | 0 |

| Status | Runtime cause to find | Who | Lead, not yet a cause |
| --- | --- | --- | --- |
| PASS | Memory at saturation | rt | live memory is level in every sample; the higher peaks are freed pages the macOS allocator keeps (`turul-http` H5, M2). Linux not measured |
| UNVERIFIED | CPU cost of open event streams | rt | above Tokio's when measured on the reference executor before the `mio` reactors; not measured since |
| UNVERIFIED | Burst of connections on a server already carrying 500 event streams | rt | native lost more than Tokio on macOS before the `mio` reactors (`turul-http` `docs/plans/connection-burst-investigation.md`); not measured since |
| DEFERRED | Capacity | both | needs a second machine to generate load |

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| UNVERIFIED | Confirmed worker counts, every retained candidate with a plain hyper baseline, system calls, context switches, p99.9 and saturation on the current build | http | not measured on the current settings |

## Scheduler and application performance

The passes in this section are measurements from before the `mio` reactors and turn settings, and candidate coverage varies between them.

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Spawn and join at 1, 2, 4 and 8 producers; messaging with one and several workers | rt | [scheduler-results.md](scheduler-results.md), `e4c493b`, macOS only. Spawn and the harness messaging cells cover all ten candidates, plain Tokio and the Tokio backend; the one-worker messaging study covers six candidates and plain Tokio |
| PASS | Selective wake-ups, watched scheduling, LIFO fairness, idle CPU | rt | [scheduler-results.md](scheduler-results.md) (six candidates); `turul-rt-executor/tests/fairness.rs`, which does not test starvation in the owned forms. Watched uses the most CPU on sparse work |
| PASS | Timer overhead | rt | lateness for every candidate and CPU for each fired timer for six: [scheduler-results.md](scheduler-results.md). Finding: native costs more CPU a timer than the Tokio backend, whatever the scheduling policy |
| PASS | JSON-RPC and SSE workloads, coalescing, first-event and inter-event latency, cancellation | http | batch, stream, mixed, cancel and disconnect at 64 clients (`turul-http` C3) and SSE with coalescing and event latency (S1). Cancel and disconnect were each the only load: see the next row |
| FAIL | Control and cancellation responsiveness while other load saturates the server | rt, http | Linux, 20 paired rounds against `event_interval` 7 (`turul-http` `b92a4e4`): control p99 on `a2a-live` at 100,000 a second is 1.24 times pinned and 1.49 under a mask; on `mcp-long` and the combined workload it is far below Tokio's |
| UNVERIFIED | Why native workers are moved between CPUs far more often than Tokio's under a CPU mask | rt | scheduler trace in `performance-investigation.md`: given the conditions at a wake the kernel moves both alike; native wakes workers whose previous CPU is busy ten times as often. Why it does is not known |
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
