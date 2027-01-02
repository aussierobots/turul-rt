# Pre-park review checklist

Started 22 December 2026. **Parked 31 December 2026** on the maintainer's instruction, with performance qualification not met and production readiness not established.

**Status:** PASS has evidence on a named revision. FAIL is checked and not met. UNVERIFIED has not been checked. DEFERRED is by decision to later. PARTIAL is met in part, with the missing part named. INCONCLUSIVE was measured and shows neither pass nor fail. `rt` is this repository, `http` is `turul-http`.

turul-http owns the HTTP, SSE, overload, soak and transport-packaging items and keeps their statuses in its own `docs/plans/park-review.md`; they are not copied here. turul-rt owns the runtime causes. Neither reruns the other's recorded results; each runs its own gates against a new pin of the other.

The performance phase from 2026-12-23 reported three mandatory comparisons at fixed rates, always apart and none replacing another (ADR-001, Confirmation; maintainer, 2026-12-28): native default against Tokio default, a native profile against Tokio default, and tuned native against equally tuned stable Tokio, the engineering qualification. A profile is recommended only after the third passes with no worker pinned to a core. Experimental Tokio is a separate research control.

## Parking readiness (maintainer, 2026-12-30, after Codex's review)

The research programme stops here; no new scheduler designs, timer subsystems, speculative optimisations or framework work. Configurable policies and defaults stay. An honestly recorded performance gap does not by itself hold up parking. Nothing is published, no production default changes and parking is not declared without the maintainer's approval. In order:

| Step | Work | State |
| --- | --- | --- |
| 1 | Where an A2A status request waits, 60 minutes | done: `traces/status-latency/`, no change made |
| 2 | Every qualification script measures 8 s after 4 s of warm-up, held streams, cancellation and CPU included | done: the final campaign does, and the scorer refuses a shorter run |
| 3 | Correctness: shutdown, cancellation, lost wake-ups, admission, blocking execution, socket lifecycle | done |
| 4 | The three comparisons once, on frozen revisions, clean release builds | done: 330 rows, all validated. **Qualification not met** (`traces/three-comparisons/`) |
| 5 | This checklist against current evidence: stale conclusions out, failures apart from inconclusive, deferred work named | done |
| 6 | ADR traceability, configuration and documents, packaging, `cargo update`, fresh local gates, hosted CI | done |
| 6b | One bounded assessment of classification and isolation: best native, plus compute classes and workers, plus `Control` classes, against tuned Tokio with `block_in_place` and with an equal compute pool; A2A, MCP streaming, MCP long calls, combined and one overload case; a short screen, then ten paired rounds only for promising ones; one campaign, with `turul-http` for the harness; do recommended profiles reflect the result (maintainer, 2026-12-30) | done: no gain within capacity, profiles unchanged; past capacity classes and compute workers protect latency, equality with a Tokio pool not established ([classification](../../benchmarks/runtime-contract/traces/classification/README.md)) |
| 7 | One parking report for the maintainer's independent review | reviewed by Codex; research parking approved 2026-12-31 |

## Research parked (maintainer, 2026-12-31)

Approved on the maintainer's forwarding of Codex's read-only review of turul-rt `23d9ff8` and `turul-http` `510cfc8`. **Performance qualification is not met and production readiness is not established.** Nothing is published. The next phase is framework integration and validation. No further performance experiments, subsystems or scheduler changes; every configurable policy and default stays.

- **Built:** a native runtime independent of Tokio in safe Rust, configurable scheduling, Tokio optional, a contract that builds for the browser and WASI.
- **Beating equally tuned Tokio is not met** ([three comparisons](../../benchmarks/runtime-contract/traces/three-comparisons/README.md)): CPU a request level (0.99 to 1.02); p99 behind on `a2a-live` (up to 1.56 times, cancellation release 2.03) and on held-stream and progress delivery (1.17 to 1.24); `mcp-long` level or better but for one p50.
- **Isolation** ([classification](../../benchmarks/runtime-contract/traces/classification/README.md)): no gain within capacity; in an overload burst it protects latency, shown as diagnostic evidence.
- **What the review did not do:** rerun benchmarks, reproduce the correctness suites, or audit concurrency at source level.

## Post-park close-out (maintainer, 2026-12-31)

Done 2026-12-31: a source review by two independent reviewers, its faults fixed or recorded, two deferred burst rows closed on Linux, the cost of held streams measured, and what remains ordered in [roadmap.md](roadmap.md#after-parking-what-remains). Research stays parked; no default changed.

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | A human-friendly public API (maintainer, 2026-12-31): review the public API, examples and READMEs for calls that read badly, as `handle.timeout(.., pending::<()>())` and a sleep written as `sleep_until(now() + ..)` do, and address them. `RuntimeHandle::sleep(duration)` is approved; other new public methods are proposed first | rt | reviewed 2026-12-31: `sleep(duration)` added and used; the README, guides and examples no longer use `pending`. Proposed, not added: `turul_rt::spawn`, `sleep` and `timeout` without fetching a handle, and `handle.interval(period)` in place of the hand-written deadline sum |
| PASS | Approved 2026-12-31: `turul_rt::spawn`, `sleep`, `sleep_until`, `timeout`, `spawn_blocking` in the facade and its prelude; the reference scheduler behind an opt-in experimental feature; the private-slot `block_on` hang fixed or its configuration refused; the native shutdown restriction documented, contract unchanged. Interval deferred; held-stream CPU stays post-park | rt | done 2026-12-31: facade functions in `current.rs` with `tests/current_runtime.rs` (both backends, several runtimes, no runtime, cancellation after a time limit, prelude beside std); feature `experimental-reference-scheduler`, refused without it; slot hang fixed, failing test first; restriction written in the cancellation guide and native README |
| PASS | README for a first-time user, led by MCP and A2A strengths: diagram, one program, benefits, then configuration; Tokio only under backends; performance detail in [performance.md](../performance.md) (maintainer, 2026-12-31) | rt | its program run natively and under Wasmtime and built for the browser; links and anchors checked |
| PARTIAL | Engineering rules and open requirements after an external review (maintainer, 2027-01-02): short rules file, levels S1 to S5, stale statements removed, settled and open parts of ADR-001 and ADR-009, gaps on the [roadmap](roadmap.md#before-the-public-api-is-stable). `turul-http` recorded its gaps; its rules file is not yet changed | rt, http | links checked; `scripts/verify.sh` passes except the browser tests, which need a ChromeDriver |

## Open before parking

Anything promised to the maintainer, or approved by them, is added here or below when it is said, and leaves only when it is done or they drop it.

| Item | Owner | State |
| --- | --- | --- |
| Documents label each comparison for what it is (maintainer, 2026-12-30) | rt | done |
| `cargo update` and `cargo clean` in both repositories on both machines, after the three comparisons; full verification after the update (maintainer, 2026-12-29) | rt, http | done in `turul-rt`; `turul-http`'s is recorded in its repository |
| Every UNVERIFIED row of this list is verified, or the maintainer has deferred it by name (maintainer, 2026-12-29) | rt, http | done but one: the final architecture and correctness review has no source-level concurrency audit |
| `turul-http`'s own items: loads open connections before the warm-up, a strict run of every reply, the cause of three rejected Tokio rows on macOS | http | its `park-review.md` |
| The wording of ADR-001, which stays Proposed until reviewed | maintainer | stays Proposed until the maintainer reviews it |

Decisions for the maintainer, none blocking the work above: whether the executor's cleanup thread stays there or moves to the native backend (`CLAUDE.md` keeps thread creation to backend crates); `turul-http`'s admission limits (its ADR-005); the production mix of operations, without which the screen stays unweighted; the provisional blocking limits (64 threads, 256 waiting), which no measured workload uses.

## Known gaps, recorded and not chased

- **For production readiness:** the reference `async-executor` scheduler keeps its shutdown race and stays ineligible as a default; where the executor's cleanup thread cannot be started, its tasks wait for the next one, and a destructor that blocks there holds up the rest (ADR-002); ADR-001's ten-minute overload requirement is untested.

From the [three comparisons](../../benchmarks/runtime-contract/traces/three-comparisons/README.md) (2026-12-30, `78b2e48`):

- **Cancellation on `a2a-live`, one of the project's own aims:** against tuned Tokio a cancelled request's release is 2.03 times as long at p99 and 1.20 at p50 at 50,000 a second, and 1.20 at p50 at 100,000. Cause not investigated.
- `a2a-live` 50k: tuned native's p99 for send, poll, control and stream is 27 to 56 in a hundred above tuned Tokio's; `a2a-live` 100k and `mcp-stream` fail fewer measures. A status request waits in the socket and the run queue ([status latency](../../benchmarks/runtime-contract/traces/status-latency/README.md)); the short turns that close most of the default's gap raise stream p99.
- Computing loads within capacity: native's defaults and profile are far ahead of Tokio's defaults; against tuned Tokio the lead is small or not settled, with one failing measure each at `mcp-long` 40k (control p50), `combined` 50k and 75k (held-stream p99 from due).
- Past capacity, native's `mixed-compute` profile (no compute workers) takes seconds on the computing loads: control p99 3.1 s against 57 ms for Tokio with `block_in_place` (diagnostic: 13 of 50 rows did not validate; the default and other profiles were not measured). With computing classed and two compute workers it is 234 µs, against 201 µs for Tokio with a pool of the same size, both computing about half as much, equal latency not established (2026-12-30, [classification](../../benchmarks/runtime-contract/traces/classification/README.md)).
- Where the system refuses every new thread, `spawn_blocking` answers `NoThread` on both backends (probed 2026-12-30 on Linux, `41cd739`, by lowering the process's thread limit), but `async-io`, which the native backend uses, panics if it cannot start its own helper thread on first use.
- On `turul-a2a`'s real server native uses 4 to 30% more CPU than Tokio, with 1.5 to 3.6 times the context switches and far more migrations ([integration](../../benchmarks/runtime-contract/traces/a2a-integration/)). Which thread wakes which is not established; it needs a trace run as root.
- `turul-http`'s multicore screen has native's default behind on `mcp-stream` control p99 at 8 cores; screened only (its `performance.md`).

## Deferred with the research programme (maintainer, 2026-12-30)

Kept on the list, not worked before parking:

- **Scheduling:** the experiments of ADR-009 D13, reactor wake batching, wake-up counts on corrected loads, a wait before an idle worker sleeps, bounded priority or a cooperative budget, the age of runnable tasks, wake placement, message passing with many pairs ([roadmap.md](roadmap.md)).
- **Measurement:** multicore capacity beyond the screen already run (1 to 12 cores, pinned and unrestricted), a better native default (decided 2026-12-27: no change now), an example application of the combined workloads.
- **Frameworks:** the three comparisons on real framework workloads, after integration; reservations and request contexts used by the frameworks; whether native hands a blocked worker's work to another thread (ADR-013).
- **Before final adoption:** ARM64 validation and performance qualification.

No default changes in this phase. ADR-002, ADR-006, ADR-013 and ADR-014 were accepted on 2026-12-25.

## Out of the box and by profile

The results here are provisional until run again on corrected loads; a row's evidence says what was reported.

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| FAIL | Default against default Tokio on the combined workload | rt, http | [three comparisons](../../benchmarks/runtime-contract/traces/three-comparisons/README.md) (2026-12-30, `78b2e48`): 50k 19/0/4, 75k 12/5/6 (pass/fail/inconclusive; p50 of send, poll, control, release and tool) |
| FAIL | Default within limits on each single workload against default Tokio | rt, http | same: `mcp-long` within; `a2a-live` 7/5/3 and 6/4/5 and `mcp-stream` 2/4/1 are not |
| FAIL | `mixed-compute` profile within every limit against Tokio default, `mcp-long` and `combined` | rt | same: `mcp-long` 30k and 40k 13/0/0, `combined` 50k 23/0/0; 75k 21/1/1 (tool p50 1.12) |
| FAIL | `io-responsive` profile within every limit against Tokio default on `a2a-live` | rt, http | same: 50k 7/6/2, 100k 7/3/5 |
| FAIL | `mixed-compute` profile beats tuned stable Tokio | rt, http | same, against `event_interval` 7 with `block_in_place`: `mcp-long` 30k 10/0/3, 40k 11/1/1 |
| FAIL | Control and cancellation past capacity no worse than Tokio (ADR-001, Confirmation) | rt | `mixed-compute`: control p99 during a burst 3.1 s against 57 ms (`block_in_place`); the default and other profiles not measured in this case. With classes and two compute workers, not defaults: 234 µs against 201 µs (Tokio pool, 1.19, interval 1.00 to 1.42) and release 0.93 (0.77 to 1.12), both inconclusive. Diagnostic: 13 of 50 rows did not validate. [classification](../../benchmarks/runtime-contract/traces/classification/README.md) |
| FAIL | Tuned native beats tuned stable Tokio on `a2a-live` | rt, http | same, short turns with a shared slot (`io-responsive` was not the screened arm): 50k 7/6/2, 100k 9/2/4 |
| PASS | Profiles settable by builder, macro and environment, with precedence and errors on other backends | rt | built and tested: `native/src/tests.rs`, `turul-rt/src/tests.rs`; ADR-013 D7 and D11 |

## Architecture and Rust practice

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | ADRs of both repositories consistent with each other | rt | reviewed 2026-12-24 against code; the stale statements found are corrected here (`ddc1cb1`) and in `turul-http` (`5142920`) |
| PASS | Facade and core dependency separation | rt | `check-independence.sh`, `6706ed0` |
| PASS | Public preludes backend-independent | both | rt `6706ed0`; http `703f5f7` |
| PASS | Builders, macros and selection follow one convention | both | ADR-013 confirmation rows and `check-independence.sh` here; `tests/two_runtimes.rs` in `turul-http` at `345a7cb` |
| PASS | No backend selection repeated in examples or consumers | both | rt `6706ed0`; http `703f5f7` |
| DEFERRED | No unnecessary crates, abstractions or dependencies | rt | crates and dependencies are checked (ADR-013 D12, `cargo deny`, `check-independence.sh`, `check-tokio.sh`); nothing establishes that there is no unnecessary abstraction. Deferred for research parking (maintainer, 2026-12-31) |
| PASS | First-party safe Rust throughout | both | rt `6706ed0`; http `703f5f7` |
| DEFERRED | Tests derived from ADR requirements | both | traced clause by clause in `adr-traceability.md` in both repositories, which lists what is partial or unverified. Deferred for research parking (maintainer, 2026-12-31) |

## Runtime correctness

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Reference executor excluded from default eligibility while it loses tasks | rt | ADR-009 D10(f) and C9 (Proposed) |
| DEFERRED | Reference executor drop race fixed | rt | the released `async-executor` 1.14.1 still loses the task. It is no longer the development default and is excluded from final default eligibility (ADR-009 D10). Filed upstream as [smol-rs/async-executor#167](https://github.com/smol-rs/async-executor/issues/167); the fix tried on a throwaway copy is not carried |
| PASS | Recursive destruction and cancellation chains | rt | `destruction.rs` and lifecycle tests; hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Chains of cancellation tokens recursed until 2026-12-26 and are covered by `token_api.rs`. Bounded models and tests, not a proof of liveness |
| PASS | Name lookup threads bounded on native | rt | at most 64 at once, configurable, and optionally how many wait; tested in `turul-rt-native` |
| PASS | A wake from another thread during shutdown cannot deadlock that thread | rt | the task goes to a cleanup thread, one at a time in a process (ADR-002 D2); a unit test and the loom wake models fail without it |
| PASS | No lost wake-ups, stranded tasks or unresolved join handles | rt | the foreign-wake-against-shutdown race in tests on every first-party policy; loom models of shutdown and, since 2026-12-30, of a task that arrives and is woken as its worker goes to sleep, on the shared, local, queued hand-off with half stealing (the default), private and stealable slot, selective, owned and lending queues (they report a deadlock with wake-ups disabled). Not modelled: the watched policy as a whole (its watch protocol is) and `async-task`'s own bookkeeping. The reference executor strands a task (row above) |
| PASS | Runtime ownership, socket lifecycle and shutdown semantics | rt | ADR-013 D5 and its tests; hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Bounded models and tests, not a proof of liveness |
| PASS | Scheduler fairness and self-wake behaviour | rt | `fairness.rs`; hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Bounded models and tests, not a proof of liveness |
| PASS | Miri, loom, stress and lifecycle tests | rt | hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Bounded models and tests, not a proof of liveness |

## HTTP at 1,000 connections and 4 workers

Current figures are those above. Capacity is not judged: it needs a load generator on a second machine (ADR-001, Confirmation).

| Status | Measure | Result | Target |
| --- | --- | --- | --- |
| PASS | CPU a request | 1.01 to 1.03 times tuned Tokio for `worker-local-slots` with 7-task turns (`turul-http` `b92a4e4`, 20 rounds); not measured again for the current default | 0.99 to 1.02 times tuned Tokio on all seven loads of the [three comparisons](../../benchmarks/runtime-contract/traces/three-comparisons/README.md) (2026-12-30), each within the limit |
| FAIL | p99 | Provisional, was FAIL on loads that never streamed: `a2a-live` over the limit, `mcp-long` ahead (same rows) | same: over 5% on `a2a-live` (up to 2.03 times on cancellation release), held-stream delivery on `combined` (1.17, 1.24) and `mcp-stream` progress (1.19); `mcp-long` within or inconclusive |
| PASS | Failed requests | none in the Linux fixed-rate runs, and none when 1,000 connect at once, three times on each backend, [connection-burst](../../benchmarks/runtime-contract/traces/connection-burst/README.md); the resets seen on macOS (`turul-http` H6) are not explained | 0 |

| Status | Runtime cause to find | Who | Lead, not yet a cause |
| --- | --- | --- | --- |
| PASS | Memory at saturation | rt | live memory is level in every sample; the higher peaks are freed pages the macOS allocator keeps (`turul-http` H5, M2). Linux not measured |
| FAIL | CPU cost of open event streams | rt | 1.66 times Tokio's processor time holding 1,000 streams on Linux (1.57 to 1.95, five rounds), 4.3 times its thread wake-ups, the same memory. Lead: `async-io`'s timer thread makes 58% of native's wake-ups. Not chased: see the roadmap. [held-stream-cost](../../benchmarks/runtime-contract/traces/held-stream-cost/README.md) |
| PASS | Burst of connections on a server already carrying 500 event streams | rt | no connection lost on either backend when 500 arrive beside 500 held streams, three times each, on Linux, [connection-burst](../../benchmarks/runtime-contract/traces/connection-burst/README.md); how long they took is not measured |
| DEFERRED | Capacity | both | needs a second machine to generate load |

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| DEFERRED | Confirmed worker counts, every retained candidate with a plain hyper baseline, system calls, context switches, p99.9 and saturation on the current build | http | not measured on the current settings. Deferred for research parking (maintainer, 2026-12-31) |

## Scheduler and application performance

The passes in this section are measurements from before the `mio` reactors and turn settings, and candidate coverage varies between them.

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| PASS | Spawn and join at 1, 2, 4 and 8 producers; messaging with one and several workers | rt | [scheduler-results.md](scheduler-results.md), `e4c493b`, macOS only. Spawn and the harness messaging cells cover all ten candidates, plain Tokio and the Tokio backend; the one-worker messaging study covers six candidates and plain Tokio |
| PASS | Selective wake-ups, watched scheduling, LIFO fairness, idle CPU | rt | [scheduler-results.md](scheduler-results.md) (six candidates); `turul-rt-executor/tests/fairness.rs`, which does not test starvation in the owned forms. Watched uses the most CPU on sparse work |
| PASS | Timer overhead | rt | lateness for every candidate and CPU for each fired timer for six: [scheduler-results.md](scheduler-results.md). Finding: native costs more CPU a timer than the Tokio backend, whatever the scheduling policy |
| PASS | JSON-RPC and SSE workloads, coalescing, first-event and inter-event latency, cancellation | http | batch, stream, mixed, cancel and disconnect at 64 clients (`turul-http` C3) and SSE with coalescing and event latency (S1). Cancel and disconnect were each the only load: see the next row |
| FAIL | Control and cancellation responsiveness while other load saturates the server | rt, http | As the row above for computing loads ([classification](../../benchmarks/runtime-contract/traces/classification/README.md)); under a CPU mask on `a2a-live` at 100,000 a second control p99 was 1.49 times Tokio's on loads that never streamed (`turul-http` `b92a4e4`) |
| DEFERRED | Why native workers are moved between CPUs far more often than Tokio's under a CPU mask | rt | scheduler trace in `performance-investigation.md`: given the conditions at a wake the kernel moves both alike; native wakes workers whose previous CPU is busy ten times as often. Why it does is not known. Deferred for research parking (maintainer, 2026-12-31) |
| PASS | Retained scheduling policies identified and justified | rt | shortlist decided by the maintainer: `worker-local-watched` and `worker-local-handoff` lead, `worker-local` is the baseline, no candidate deleted before Linux validation. Which policy to keep is open; figures in [scheduler-results.md](scheduler-results.md) and `turul-http` C2, C4 |

## Evidence and reliability

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| DEFERRED | Measurements name their code revisions | both | report headers name revisions; not every run came from a clean tree (the priority section notes one), and some earlier raw rows were not kept. Deferred for research parking (maintainer, 2026-12-31) |
| DEFERRED | Matching CPU and count intervals, repeats with intervals, raw data kept, honest labels | both | CPU and operations are counted over one window and raw rows are kept; scheduler cells carry intervals, the HTTP cells have two to five runs and ranges only, and the system-call figures are one trace. Deferred for research parking (maintainer, 2026-12-31) |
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
| PASS | All local gates pass on the final revisions, hosted CI green, pins resolve | both | `FRESH=1 scripts/ci-gates.sh` 2026-12-30: all pass but the browser WebAssembly check, which needs ChromeDriver and passes in hosted CI; hosted CI green on `turul-rt` `23d9ff8` and `turul-http` `510cfc8`, which pins `e0eab67` (no runtime source change since) |
| PASS | README badges reflect real verification, including coverage | rt | all read `main`; line coverage 61.4% at `94590cf` |
| PASS | Documents aligned; final architecture and correctness review | both | source review of the executor and task contract, and of the backends, blocking and limits (2026-12-31): no blocker; the faults found are fixed with tests that failed first, or are on the [roadmap](roadmap.md#after-parking-what-remains). Documents checked for settings, variables, links and stale statements |
| PASS | Main pushed and working trees clean | both | both clean and pushed at the review (2026-12-31) |
| PASS | Outstanding decisions documented with owners | rt | each open question is the maintainer's and is in the ADR it belongs to ([index](../adr/README.md)); unfinished checks carry their owner in this file |

## After parking, before framework migration

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| DEFERRED | Ubuntu 26.04 ARM64 VM with Lima and VZ | maintainer | [roadmap.md](roadmap.md) |
| DEFERRED | Correctness and comparative performance on Linux, epoll and scheduling behaviour, correctness fixes | both | |
| DEFERRED | ADR-001's framework-default acceptance criteria | maintainer | |
| DEFERRED | Browser-local and standalone WASI MCP and A2A servers, invoked in memory or over browser messaging; dispatch, tool and agent execution and cancellation stay independent of listeners and sockets (maintainer, 2026-12-30) | frameworks, http | ADR-001 (Host capabilities); blockers today: `turul-mcp-server` and `turul-a2a` need `tokio`, and `turul-a2a` enables `turul-http`'s `hyper` and `tls` |
| DEFERRED | Research before a separate browser-server architecture: whether one `wasi:http` component runs standalone and in a browser (`jco`), then Service Worker dispatch, then a SharedWorker transport; WebMCP and WebRTC later (maintainer, 2026-12-30) | rt, http | ADR-014 (Deferred research); `jco`'s in-memory adapter unverified |
