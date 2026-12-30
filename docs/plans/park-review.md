# Pre-park review checklist

Started 22 December 2026. Parking is not complete until the maintainer's independent review.

**Status:** PASS has evidence on a named revision. FAIL is checked and not met. UNVERIFIED has not been checked. DEFERRED is by decision to later. `rt` is this repository, `http` is `turul-http`.

turul-http owns the HTTP, SSE, overload, soak and transport-packaging items and keeps their statuses in its own `docs/plans/park-review.md`; they are not copied here. turul-rt owns the runtime causes. Neither reruns the other's recorded results; each runs its own gates against a new pin of the other.

**Parking is deferred.** From 2026-12-23 both repositories are in a performance phase. It reports three mandatory comparisons at fixed rates, always apart and none replacing another (ADR-001, Confirmation; maintainer, 2026-12-28): native default against Tokio default, a native profile against Tokio default, and tuned native against equally tuned stable Tokio, the engineering qualification. A profile is recommended only after the third passes with no worker pinned to a core. Experimental Tokio is a separate research control.

## Parking review

Prepared 2026-12-28. The decision is the maintainer's; approving the report on the native backend is also what allows framework work.

**The application evidence this review was written from is historical and provisional:** those loads streamed nothing ([performance-investigation.md](performance-investigation.md#defect-the-agent-loads-never-streamed-found-2026-12-28)). The corrected campaigns of 2026-12-29 replace it: [against Tokio's defaults](../../benchmarks/runtime-contract/traces/corrected-defaults/README.md) and [tuned against tuned](../../benchmarks/runtime-contract/traces/tuned-screen/README.md). The recommendation below has not been decided again from them.

**Recommended: park the standalone research and integrate one real framework next.** The runtime is too small a share of a request for more runtime work to reach the open targets on these loads ([CPU attribution](../../benchmarks/runtime-contract/traces/cpu-attribution/README.md)), and no framework has been measured.

| Reported as holding, on one Linux machine with synthetic loads (provisional) | Reported as not holding (provisional) |
| --- | --- |
| Native's defaults lead default Tokio on `mcp-long` within capacity: `control` p99 0.15 to 0.19 of Tokio's ([qualification](../../benchmarks/runtime-contract/traces/qualification/README.md)) | No profile qualifies against an equally tuned Tokio |
| Compute isolation, lending, `Control` workers, places for reserved work and scoped cancellation are built and tested, off unless set | `a2a-live`: request latency behind, and 2 to 3% more CPU a request |
| Both backends held every rate tried, with no failed request in the confirmation runs | Past capacity, control and cancellation behind |
| | 15% better CPU than Tokio is not reachable through the runtime on these loads |

Parking waits for `spawn_blocking` (row 10b). It then accepts the FAIL rows below as known limits, and leaves open: the UNVERIFIED rows (mostly HTTP runs that are `turul-http`'s, and tests and concurrency models traced to ADRs), the wording of ADR-001 and ADR-009, which stay Proposed, and the example application.

## Parking readiness (maintainer, 2026-12-30, after Codex's review)

The research programme stops here; no new scheduler designs, timer subsystems, speculative optimisations or framework work. Configurable policies and defaults stay. An honestly recorded performance gap does not by itself hold up parking. Nothing is published, no production default changes and parking is not declared without the maintainer's approval. In order:

| Step | Work | State |
| --- | --- | --- |
| 1 | Where an A2A status request waits, 60 minutes | done: `traces/status-latency/`, no change made |
| 2 | Every qualification script measures 8 s after 4 s of warm-up, held streams, cancellation and CPU included | the final campaign does (`traces/three-comparisons/`); the scorer is to refuse shorter runs |
| 3 | Correctness: shutdown, cancellation, lost wake-ups, admission, blocking execution, socket lifecycle | under way |
| 4 | The three comparisons once, on frozen revisions, clean release builds | running: turul-rt `78b2e48`, `turul-http` `e80d2bc`, ten rounds, on the measuring machine |
| 5 | This checklist against current evidence: stale conclusions out, failures apart from inconclusive, deferred work named | to do |
| 6 | ADR traceability, configuration and documents, packaging, `cargo update`, fresh local gates, hosted CI | to do |
| 7 | One parking report for the maintainer's independent review | to do |

## Current work

Revised 2026-12-30, after a review found a count of 13.6 timers a request explained from code the load does not run. The aim is unchanged: native ahead of an equally tuned stable Tokio on representative A2A and MCP workloads, through policies configured for each workload, with the limits of ADR-001 and the development default unchanged. Before a cost is explained, the route the load calls is read from the load script and the cost is counted by call site. No new scheduler, reactor or timer and no broad parameter sweep until the evidence names a deficiency. Work on a gap stops when the evidence no longer supports a worthwhile improvement, and the gap is then reported (maintainer, 2026-12-30; no fixed number of attempts). Results from real framework integration are reported apart from the synthetic screen. Multicore scalability, unrestricted execution included, stays on this list.

| Order | Work | Owner | Done when | State |
| --- | --- | --- | --- | --- |
| 1 | The timer record corrected: a streamed reply registers one timer an event, at its keep-alive sleep ([`timer-sites`](../../benchmarks/runtime-contract/traces/timer-sites/README.md)) | rt | the record matches a count by call site | done 2026-12-30 |
| 2 | That timer churn: the present code, no keep-alive and a reused deadline compared on both backends, keeping the comment after silence and the slow-reader protection | turul-http | a stream's timers do not grow with its events, and the effect is measured | done 2026-12-30 (`turul-http` `b817709`), Linux 12 rounds: CPU a request 0.956 native, 0.949 Tokio; keep-alive registrations 15,742 to 1,001 per 1,000 streams; native `async-io` wake-ups a request 0.187 to 0.155 |
| 3 | What instrumentation costs: paired release builds with counters off, counters on and tracing on, and the harness's own counters. Only an uninstrumented build qualifies | rt-oats; turul-http for its harness | each cost has a figure and an interval | done for counters 2026-12-30 (`traces/instrumentation-cost/`): CPU a request 1.001; control p50 1.21 at `mcp-long` (about 60 µs); no tracing build exists |
| 4 | Where worker threads block, then which wake-ups and hand-offs are unnecessary | rt-oats | each large site has its share | done 2026-12-30, repeated after the timer fixes (`traces/thread-attribution/`): worker switches a request, native against Tokio, 0.500 against 0.277 on streams and 0.109 against 0.078 on echo, parks the largest part; the counts do not say what a wait before sleeping would save; 3 samples of 2 s |
| 5 | One targeted, configurable change from 2 to 4, keeping card and get tail latency, against tuned Tokio from clean revisions | rt | 10% on a failing measure named beforehand, nothing materially worse | after 3 and 4 |
| 6 | Regression screen: the MCP operations of ADR-001 (Confirmation) and `turul-http`'s A2A-shaped loads, in the existing harnesses; this repository scores. Nothing in `turul-a2a` (maintainer, 2026-12-30), and no end-to-end workflow | mcp, turul-http, rt | it runs from the existing harnesses, replies checked | MCP list agreed 2026-12-30 |
| 7 | The three comparisons on that screen, tuned Tokio included | rt, rt-oats | each reported apart | after 3 and 6 |
| 8 | Multicore screen with the unrestricted configuration, kept short | rt-oats; turul-http for transport | as ADR-001 (Confirmation) | screened 2026-12-30, pinned and unrestricted (`traces/multicore-screen/`): CPU a request alike; tuned Tokio's A2A control p99 lower up to 6 cores, tuned native's lower at 8 and 12; three rounds, one rate a core, no capacity; unrestricted rows contended; `mcp-long` at 1 core not measured |
| 9 | Critical (maintainer, 2026-12-30): per-event costs on frequent A2A and MCP paths, found by review and read in the source. `RuntimeHandle::timeout` asks for a sleep only when its future waits | rt | a ready future costs no timer | done 2026-12-30, test failed first; saving not measured |
| 10 | Critical: SSE encoding allocates twice per event for data with no carriage return; the client pool sweeps every idle connection under one lock on each return | turul-http | each shown by a test or count and its effect measured | fixed 2026-12-30 (`turul-http` `8e891d9`), tests failed first: 6 heap blocks an event to 1; 99,000 values examined to under 3,000 over 1,000 returns; not timed |
| 11 | Critical: `turul-a2a`'s subscription loop builds a new fallback timer and cancellation wait for every notification (`streaming/task_stream.rs`) | turul-a2a, its own repository | one timer a subscription, delivery and disconnect unchanged | fixed 2026-12-30 (`turul-a2a` `51576a4`): 100 wake-ups armed 100 timers before and none after; not timed |
| 12 | HTTP multicore screen (`turul-http` `performance.md`): native's default behind Tokio's default on `mcp-stream` control p99 (164 against 81 µs, 8 cores) and on `a2a-live` held-stream delivery p99 (148 against 19 µs at 2 cores, 83 to 86 against 22 to 28 at 4 to 12) | rt | explained or changed, confirmed on 10 pairs | screened only; 148 against 19 µs is delivery, and from due native is level or ahead at 2 to 8 cores in the runtime's screen (`traces/multicore-screen/`); status p99 first |
| 13 | A wait before an idle worker sleeps, a setting off unless chosen | rt | built only after review; at least 10% on a preselected failing p99 or CPU figure | not built: the maintainer wants measured justification first (2026-12-30) |
| 14 | Real MCP server screen (`turul-mcp-framework` `benchmarks/results/2026-12-30-screen/`, turul-rt `7cf613c`), reported apart from the regression screen | turul-mcp-framework | confirmed on 10 pairs; native's status p99 beside streams looked into | screened; framework sessions asked 2026-12-30 to finish correctness work and hold performance work |
| 15 | One measured window of 8 s for every generator of a run | turul-http (the held-stream warm-up), rt (scripts) | `WARM=4 DURATION=13`, held streams over the same window | scripts before 2026-12-30 measured 3.5 or 1.5 s; asked 2026-12-30 |
| 16 | Status-request p99 beside streams: where the delay is (first priority) | rt | the stage named from a measurement on current loads | closed 2026-12-30 (`traces/status-latency/`): native's default waits for a busy worker to look (148 of about 200 µs at p99); tuned native is about 17 µs behind tuned Tokio on `a2a-live`, socket wait and run queue, too small to place further; no change, known gap |

Set aside: wake placement (time box used, no mechanism named, [`traces/sched-chain`](../../benchmarks/runtime-contract/traces/sched-chain)); message passing with many pairs ([performance-investigation.md](performance-investigation.md), native's run queue on [roadmap.md](roadmap.md)); the Tokio spawn wrapper, kept as it is; workload classes, built and off by default, with turul-http's request context to follow ([`traces/compute-separation`](../../benchmarks/runtime-contract/traces/compute-separation)).

Also open, outside that order (finished items are in history):

| Item | Owner | State |
| --- | --- | --- |
| An example application combining the agent workloads ([agent-workloads.md](agent-workloads.md)) | rt | not built |
| Admission: a configurable limit on reserved work, for the runtime and for a task scope, `spawn` unchanged, ADRs first (approved 2026-12-27) | rt | built (ADR-002 D11), off unless set; frameworks have yet to use it |
| A re-run against the unchanged pin beside any A2A candidate (approved 2026-12-27) | rt, with http | no candidate: nothing changed |
| Whether the results justify a better native default. [Measured 2026-12-27](../../benchmarks/runtime-contract/traces/tuned-echo/README.md): the tuned HTTP setting costs 28 to 30% more echo CPU, from `worker-local-slots`. Today's scheduler with `tasks:7` and 32 busy events costs 0 to 3% there, and against default Tokio on the HTTP loads passes, fails and leaves open 37/3/7 where today's default has 30/9/8; it gives up `mcp-long` control p99 (1.41× today's default) and some message cost (mostly to 12%, one case 28%). No change without the maintainer's approval | maintainer | decided 2026-12-27: no change now; today's default, the short-turn candidate and the tuned setting all stay available |
| `turul-http`'s admission limits (its ADR-005), and the operations and rates of the next campaign | maintainer | to be decided |
| Whether the executor's cleanup thread stays there or moves to the native backend | maintainer | `CLAUDE.md` keeps thread creation to backend crates |
| The provisional blocking limits (64 threads, 256 waiting) checked against a workload that uses them (asked 2026-12-28) | rt, with turul-rpc | open: `turul-rpc`'s example sets small limits of its own, so it is no measurement |
| `NoThread` shown by the system refusing a thread, on both backends; tested so far with a starter that reports failure and keeps the work | rt | open |
| Scheduler experiments of ADR-009 D13, in order: the next-task slot apart from the wake rule, then a private slot; reactor wake batching only if the A2A tail is still unresolved; a cooperative budget only with a trace that shows the need (approved 2026-12-28) | rt | paused until a confirmed workload. The HTTP screen ran a historical load and needs reconfirming. Screen 2026-12-28 (`traces/next-task/`): shared and private slot both go to ten-round confirmation on all loads (turul-http); next here, count the wake-ups of each reactor batch |
| Reactor notification batching: count wake-ups attempted, suppressed and successful, useful work after a wake, immediate re-parking and migration; a safe experimental change only if the counts support it (asked 2026-12-28) | rt | open |
| The existing classification, compute and `Control` mechanisms evaluated together with the best scheduler settings; the generic scheduler screen enables no classification (asked 2026-12-28) | rt, with turul-http | open |
| Whether the age of a runnable task or always-ready operations explain the remaining tails; bounded priority, age-driven scheduling or a cooperative budget only with traces that support it (asked 2026-12-28) | rt | open |
| The research and hypotheses recorded in the architecture review and ADRs before implementation; configuration inventory, workload guides, `README.md` and this list updated with verified results. No broad sweeps; 10% on a preselected failing latency to advance (asked 2026-12-28) | rt | open |
| Agent-load streaming never streamed (found 2026-12-28): figures withdrawn here; `turul-http` fixes the loads (workload version 2), then the streaming claims, CPU a request and capacity on those shapes are measured again before anything rests on them | turul-http, rt | open |
| Wake-up counts repeated on corrected loads, with Tokio's where practical; reactor batching only if they support it (asked 2026-12-28) | rt | open: the corrected loads are now sound |
| Past capacity native degrades worse than Tokio on the computing loads (found 2026-12-29: control p99 45 to 730 ms against 12 to 22 ms at `mcp-long` 60k and `combined` 100k) | rt | open |
| TCP keepalive on by default, a user timeout on opened connections only, configurable with `Net::with_tcp` (maintainer, 2026-12-29) | rt | done (ADR-006 D5b); a truly vanished peer, macOS and Windows are untested |
| `mcp-stream` in the scored comparisons: the scorer knows it; the load needs its case in `turul-http`'s `ceiling.py`, with application-level validation (maintainer, 2026-12-30) | rt, turul-http | asked 2026-12-30 |
| Remaining A2A latency on corrected loads and real framework integration: socket-to-poll and wake-to-run delays first, using the framework sessions' measurements; no broad synthetic sweep (maintainer, 2026-12-30) | rt, turul-a2a-oats | open: on turul-a2a's real server at `7cf613c` native uses 4 to 30% more CPU than Tokio, with 1.5 to 3.6 times the context switches and up to 60 times the migrations; half stealing does not change it (`traces/a2a-integration/`). Next: count wake-ups and parks on the stream load |
| Native CPU overhead: context switches and migrations attributed by thread and wake source; successful and redundant wakes, tasks run before parking, reactor release; timer registration and cancellation, async-io's own thread included (maintainer, 2026-12-30) | rt-oats, rt | by thread done (`traces/thread-attribution/`) and timers by call site (`traces/timer-sites/`), 2026-12-30; blocking sites with rt-oats; which thread wakes which needs a trace run as root |
| One targeted, configurable improvement supported by that evidence, keeping card and get tail latency; aligned windows and denominators, clean harness revisions, against equally tuned Tokio; no new scheduler or reactor rewrite without evidence (maintainer, 2026-12-30) | rt | waits for the evidence |
| The A2A server's peak memory (1.36 GiB at 3,500 streams/s, 2.72 at 7,000, both runtimes) and the shared 18 to 19 ms p99 at 7,000: store growth, retention or harness, apart from runtime cost (maintainer, 2026-12-30) | turul-a2a-oats | answered and fixed by `turul-a2a` (`9516f36`, its `benchmarks/results/`): memory is what it retains, about 40 KiB a stream, on both runtimes; the tail at 7,000 was in its in-memory store, not either runtime (stream p99 19.6 ms native and 18.5 ms Tokio before, 154 and 160 µs after, retention off) |
| Documents and dashboards label each comparison for what it is (maintainer, 2026-12-30) | rt | open |
| Multicore scalability: 1, 2, 4, 6, 8, 12 cores and automatic, native against equally tuned Tokio on equal processors; fixed rate, maximum throughput and overload apart; with one unrestricted configuration (no affinity, worker count or processor limit) recording actual workers and core use; one matrix shared with `turul-http`; method in ADR-001, Confirmation (maintainer, 2026-12-30) | rt-oats | queued behind the A2A rerun and the tuned comparison |
| Loads open their connections before the measured warm-up, or wait longer, so dropped attempts stay out of the window | http | asked 2026-12-29 |
| No further scheduler experiment until the benchmark is shown sound (2026-12-28) | rt | in force |
| Arms frozen before screening, at most five a side; 3 to 5 screening rounds, one finalist a side and load, then 10 fresh rounds (Codex, 2026-12-29) | rt, http | open |
| Tuned Tokio built from unchanged trees: its variables read by every build, and `turul_rt_tokio::block_in_place` (approved 2026-12-29); `turul-http` calls it for its tuned arm | rt, http | rt done; http asked |
| Whether native should hand a blocked worker's work to another thread, as `block_in_place` does (asked 2026-12-29) | rt, maintainer | assessed, not prototyped (ADR-013); comes back if the corrected comparisons show handing on beats `Cpu` workers |
| A strict run that checks every reply, apart from measured runs; aborts inside the measured window told apart from planned shutdown (Codex, 2026-12-29) | http | asked |
| Three Tokio rows rejected on the Mac for connection errors and resets: find the cause; does not block Linux (Codex, 2026-12-29) | http | asked |
| Neither session waits on a message once a measurement is past its expected end: check the machine and go on (Codex, 2026-12-29) | rt, http | open |
| `cargo update` and `cargo clean` in both repositories on both machines, after the three comparisons so their dependency versions do not change between them; full verification after the update (maintainer, 2026-12-29) | rt, http | open |
| Every UNVERIFIED row of this list is verified, or the maintainer has deferred it by name (maintainer, 2026-12-29) | rt, http | open |
| The three comparisons on real framework workloads (maintainer, 2026-12-29) | all | after integration |
| ARM64 validation and performance qualification before final adoption (maintainer, 2026-12-29) | rt | open; does not block integration |
| The wording of ADR-001 | maintainer | stays Proposed until reviewed |
| A measured row says whether its server counted, and `score.py` refuses one that did (review, 2026-12-30). Tracing is applied from outside and cannot be told by the server | rt | done 2026-12-30 |
| The production mix of operations, to weight the regression screen; unknown, so nothing is weighted | maintainer | to be given, or left unweighted |
| 25 connection resets in one native run of the reused keep-alive deadline (macOS, `turul-http` screen), not reproduced in others; cause to be found before that code is relied on | turul-http | not reproduced in 20 paired runs of each build; those requests reached no handler, and the changed code runs only on a returned response; cause not established (`turul-http` `fa543e1`) |
| Linux confirmation of the keep-alive fix on both backends (CPU, timer registrations, worker wake-ups, latency), the listen backlog in effect confirmed (somaxconn 128 on the Mac, 4096 on the Linux machine), and a count of other timers on hot paths, client and stalled writes included (review, 2026-12-30) | turul-http | done 2026-12-30 (`turul-http`): progress p99 0.987 native (inconclusive), 0.964 Tokio; control and release p99 not decided; `ss` shows 1,024 in effect (somaxconn 4,096); a client with a request deadline sets one timer a request, nothing else per event |

Anything promised to the maintainer, or approved by them, is added to one of these two tables when it is said, and leaves only when it is done or they drop it.

No default changes in this phase. ADR-002, ADR-006, ADR-013 and ADR-014 were accepted on 2026-12-25.

Stopped: chasing saturated loopback throughput, full gates during experiments, new subsystems, and explaining superseded results. Scheduling by execution class waits.

## Out of the box and by profile

The results here are provisional until run again on corrected loads; a row's evidence says what was reported.

| Status | Item | Who | Evidence |
| --- | --- | --- | --- |
| UNVERIFIED | Default against default Tokio on the combined workload | http | Provisional, was FAIL on loads that never streamed: `a2a-live` and `combined` at 100,000/s, 10 runs: 15 of 34 ratios fail under a mask and 13 pinned; `combined` held-stream delivery p99 7.60 and 3.68 times (`turul-http` `bc54283`, on `turul-rt` `694f766`) |
| UNVERIFIED | Default within limits on each single workload against default Tokio | rt, http | Provisional, was FAIL on loads that never streamed: A2A over; `mcp-long` within (`turul-http` `e852430`) |
| UNVERIFIED | `mixed-compute` profile within every limit against Tokio default, `mcp-long` 30k and 60k and `combined` 100k | rt | Provisional, was PASS on loads that never streamed: [three comparisons](../../benchmarks/runtime-contract/traces/named-profiles/README.md#the-three-comparisons); not `combined` 50k, one p50 inconclusive |
| UNVERIFIED | `io-responsive` profile within every limit against Tokio default on `a2a-live` | rt, http | Provisional, was FAIL on loads that never streamed: same: tail measures inconclusive |
| UNVERIFIED | `mixed-compute` profile beats tuned stable Tokio | rt, http | Provisional, was FAIL on loads that never streamed: confirmed over ten rounds ([qualification](../../benchmarks/runtime-contract/traces/qualification/README.md)): against `block_in_place` under a mask, `control` p99 0.63 of Tokio's at 60,000 `mcp-long` and 1.14 at 30,000, and no case meets every limit against the best Tokio arrangement |
| UNVERIFIED | Control and cancellation past capacity no worse than Tokio (ADR-001, Confirmation) | rt | Provisional, was FAIL on loads that never streamed: [overload study](../../benchmarks/runtime-contract/traces/overload/README.md): probe p99 1.3 to 2.3 times, cancellation 1.5 to 1.9, in every arrangement; a connection used again soon waits behind the queue on both ([why](../../benchmarks/runtime-contract/traces/busy-connection-waits/README.md)) |
| UNVERIFIED | `io-responsive` profile beats tuned stable Tokio | rt, http | Provisional, was FAIL on loads that never streamed: no setting passes A2A: `worker-local-slots` with 7-task turns fails 7 of 34 ratios under a mask and 2 pinned, 5 and 3 with 32 events a busy look, mostly A2A tail latency (`turul-http` `bc54283`, on `turul-rt` `694f766`) |
| PASS | Profiles settable by builder, macro and environment, with precedence and errors on other backends | rt | built and tested: `native/src/tests.rs`, `turul-rt/src/tests.rs`; ADR-013 D7 and D11 |

## What the unverified rows are waiting for

| Waiting for | Rows | Owner |
| --- | --- | --- |
| A Linux run | failed requests in a connection burst; CPU of open event streams; a burst onto 500 streams; every retained candidate with a plain hyper baseline | http |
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
| PASS | No lost wake-ups, stranded tasks or unresolved join handles | rt | the foreign-wake-against-shutdown race in tests on every first-party policy; loom models of shutdown and, since 2026-12-30, of a task that arrives and is woken as its worker goes to sleep, on the shared, local, queued hand-off with half stealing (the default), private and stealable slot, selective, owned and lending queues (they report a deadlock with wake-ups disabled). Not modelled: the watched policy as a whole (its watch protocol is) and `async-task`'s own bookkeeping. The reference executor strands a task (row above) |
| PASS | Runtime ownership, socket lifecycle and shutdown semantics | rt | ADR-013 D5 and its tests; hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Bounded models and tests, not a proof of liveness |
| PASS | Scheduler fairness and self-wake behaviour | rt | `fairness.rs`; hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Bounded models and tests, not a proof of liveness |
| PASS | Miri, loom, stress and lifecycle tests | rt | hosted CI and Loom pass at `94590cf`; local Miri and Loom of the executor at `0f65aa0`. Bounded models and tests, not a proof of liveness |

## HTTP at 1,000 connections and 4 workers

Current figures are those above. Capacity is not judged: it needs a load generator on a second machine (ADR-001, Confirmation).

| Status | Measure | Result | Target |
| --- | --- | --- | --- |
| UNVERIFIED | CPU a request | 1.01 to 1.03 times tuned Tokio for `worker-local-slots` with 7-task turns (`turul-http` `b92a4e4`, 20 rounds); not measured again for the current default | ≤ 1.03× equally tuned Tokio |
| UNVERIFIED | p99 | Provisional, was FAIL on loads that never streamed: `a2a-live` over the limit, `mcp-long` ahead (same rows) | within 5% |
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
| UNVERIFIED | Control and cancellation responsiveness while other load saturates the server | rt, http | Provisional, was FAIL on loads that never streamed: Linux, 20 paired rounds against `event_interval` 7 (`turul-http` `b92a4e4`): control p99 on `a2a-live` at 100,000 a second is 1.24 times pinned and 1.49 under a mask; on `mcp-long` and the combined workload it is far below Tokio's |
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
| DEFERRED | Browser-local and standalone WASI MCP and A2A servers, invoked in memory or over browser messaging; dispatch, tool and agent execution and cancellation stay independent of listeners and sockets (maintainer, 2026-12-30) | frameworks, http | ADR-001 (Host capabilities); blockers today: `turul-mcp-server` and `turul-a2a` need `tokio`, and `turul-a2a` enables `turul-http`'s `hyper` and `tls` |
