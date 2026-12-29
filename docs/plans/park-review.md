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

## Current work

One order of priority (maintainer, 2026-12-27). The aim is native ahead of an equally tuned stable Tokio on representative A2A and MCP workloads, through policies configured for each workload. The limits of ADR-001 are unchanged and so is the development default. Research qualification (CPU within 3%, latency within 5%, a preselected gain of 5%) and final framework qualification (15% better throughput or CPU per request) are judged apart.

| Priority | Work | Owner | Stops when |
| --- | --- | --- | --- |
| 1 | A2A: whether another worker is free while a woken task waits ([`traces/idle-worker`](../../benchmarks/runtime-contract/traces/idle-worker/README.md), done 2026-12-27: with a woken task waiting 100 µs or more, a worker was asleep or still coming for a median 9% of the waiting (7 to 12% by run), under the 10% line fixed beforehand. No change to waking or stealing is made and neither targeted change is used; the A2A gap stays | rt | closed, unless the maintainer wants the longest waits followed (late woken workers, a third of the waiting beyond 500 µs) |
| 2 | Qualify `io-responsive`, `mixed-compute` and the general default each on its own ([`traces/qualification`](../../benchmarks/runtime-contract/traces/qualification/README.md), done 2026-12-28): none qualifies as a whole; the default meets every limit on three of four `mcp-long` cases | rt | done |
| 3 | Confirmation campaign and bounded capacity ([`traces/qualification`](../../benchmarks/runtime-contract/traces/qualification/README.md), done 2026-12-28): both held the highest rates tried (bounds, not capacity), native 2 to 3% more CPU per request on `a2a-live`; past capacity native's control latency is the worse one; the compute-pool Tokio arm could not be measured pinned | rt | done |
| 4 | Profiles: what an application selects by name is what was measured (approved 2026-12-28). Then, the same day, three intentions with no numbered names: `balanced`, `mixed-compute` (now the confirmed `worker-local-slots`, `adaptive:50`) and `io-responsive` — done | rt | done |
| 5 | Builder, macro and environment parity, precedence and settings that cannot apply together (approved 2026-12-28) — done 2026-12-28: builder, attribute and `native::Options` match for every native setting; `worker_threads` has no variable | rt | done |
| 6 | `mcp-long` past capacity (approved 2026-12-28): admission reservations and compute isolation at equal resources, with work accepted and refused, cancellation, control latency, processor time and recovery; server latency told apart from queueing in the load generator. Refusing work must not be what improves the figure — done 2026-12-28 ([`traces/overload`](../../benchmarks/runtime-contract/traces/overload/README.md)): native behind Tokio past capacity in every arrangement; recovery holds; why some connections wait far longer is row 10 | rt, with turul-http | done |
| 7 | Tokio comparisons kept apart and each configuration stated exactly; rates held are bounds tested, not capacity (approved 2026-12-28) — done 2026-12-28 | rt | done |
| 8 | One bounded feasibility assessment of concrete generic spawn paths: allocations, binary size, compile time. Nothing built without a demonstrated gain (approved 2026-12-28) — done 2026-12-28 ([`traces/spawn-paths`](../../benchmarks/runtime-contract/traces/spawn-paths/README.md)): not recommended | rt | done |
| 9 | Documents reconciled, then the parking review — prepared 2026-12-28, above | rt | the maintainer decides |
| 10a | Workload guides under `docs/workloads/`, their code and commands run by the gates (maintainer, 2026-12-28) | rt | done at `98a0b2b`; links to `turul-http`'s guides once it has pushed them |
| 10b | `spawn_blocking` before parking (maintainer, 2026-12-28): amended ADRs, then built and verified (ADR-002 D12, ADR-006 D9). Reviewed and approved with the amendments in rows 10c to 10h | rt | done: built and verified locally; hosted CI on the pushed commit |
| 10c | A cancelled waiting job releases its place at once | rt | done: tested, with the only thread held |
| 10d | Configurable shutdown grace (30 s), idle retirement (10 s), 64 blocking threads and 256 waiting jobs, each by builder, attribute and variable; documented as provisional | rt | done; the defaults stay provisional (row below) |
| 10e | Limits bound Turul's running and waiting jobs on Tokio too; `NoThread` holds there and a refused job never runs | rt | done; thread failure tested with a starter that reports it and keeps the work, not by making the system refuse a thread |
| 10f | Tests: cancellation racing start, capacity recovery, shutdown past a stuck job, drop from inside a job, thread failure, nesting when full, retirement and re-creation, loom admission, WebAssembly `Unsupported`, DNS with every thread held | rt | done |
| 10g | ADR-002, ADR-006, ADR-013, guides, configuration reference, traceability, `TaskClass::Blocking` told apart from `spawn_blocking` | rt | done |
| 10h | Send the built commit to `turul-rpc` (its example) and `turul-http` | rt | sent with the built commit |
| 10 | Why some connections wait far longer past capacity (from 6) — answered: a connection used again soon waits behind the queue, on both backends; the one fix tried is a trade and is not recommended ([report](../../benchmarks/runtime-contract/traces/busy-connection-waits/README.md)) | rt | done |

Outside this order: wake placement (time box used, no mechanism named, [`traces/sched-chain`](../../benchmarks/runtime-contract/traces/sched-chain)); message passing with many pairs ([performance-investigation.md](performance-investigation.md), native's run queue on [roadmap.md](roadmap.md)); the Tokio spawn wrapper, kept as it is; workload classes, built and off by default, with turul-http's request context to follow ([`traces/compute-separation`](../../benchmarks/runtime-contract/traces/compute-separation)).

Also open, outside that order:

| Item | Owner | State |
| --- | --- | --- |
| Tokio tuning set alike by builder, attribute and variable, backend-specific settings explicit (maintainer, 2026-12-26) | rt | done: code, builder, attribute and variable |
| An example application combining the agent workloads ([agent-workloads.md](agent-workloads.md)) | rt | not built |
| Admission: a configurable limit on reserved work, for the runtime and for a task scope, `spawn` unchanged, ADRs first (approved 2026-12-27) | rt | built (ADR-002 D11), off unless set; frameworks have yet to use it |
| Lending lifecycle tests: cancellation while a borrowed task runs, and a destructor that panics in one (approved 2026-12-27) | rt | done; they found a panicking destructor reported as `Panicked` after a scope's cancel, fixed |
| Where slow A2A requests spend their time, stage by stage for the same request, capped and uncapped kept apart (approved 2026-12-27) | rt, with http | done for sampled polls ([`traces/a2a-stages`](../../benchmarks/runtime-contract/traces/a2a-stages/README.md)): the wait is before the server reads, not on the response side |
| Whether another worker was idle while a woken connection task waited; it decides whether a change to stealing or waking could help | rt | done: mostly not ([`traces/idle-worker`](../../benchmarks/runtime-contract/traces/idle-worker/README.md)) |
| A re-run against the unchanged pin beside any A2A candidate (approved 2026-12-27) | rt, with http | no candidate: nothing changed |
| Fairness runs: the loads with computing on the serving workers and on workers of its own, both sides, Tokio also with its busy-event cap, `a2a-live` also without its computing calls, default against default beside them (maintainer, 2026-12-27) | rt | done: [fairness runs](../../benchmarks/runtime-contract/traces/fairness/README.md). Native's tuned setting is ahead of the best stable Tokio arrangement measured on `mcp-long` and the combined load, behind on `a2a-live` |
| Whether the results justify a better native default. [Measured 2026-12-27](../../benchmarks/runtime-contract/traces/tuned-echo/README.md): the tuned HTTP setting costs 28 to 30% more echo CPU, from `worker-local-slots`. Today's scheduler with `tasks:7` and 32 busy events costs 0 to 3% there, and against default Tokio on the HTTP loads passes, fails and leaves open 37/3/7 where today's default has 30/9/8; it gives up `mcp-long` control p99 (1.41× today's default) and some message cost (mostly to 12%, one case 28%). No change without the maintainer's approval | maintainer | decided 2026-12-27: no change now; today's default, the short-turn candidate and the tuned setting all stay available |
| A report on readiness for framework migration, after the two targeted A2A changes allowed by the plan below (maintainer, 2026-12-27) | rt | done: the parking review above. Neither targeted change was used |
| One scoring of paired runs, with regression tests, refusing unequal work and failed requests; counts quoted in documents checked against the committed rows (maintainer, 2026-12-27) | rt | done: `benchmarks/runtime-contract/score.py`, `test_score.py` |
| `turul-http`'s admission limits (its ADR-005), and the operations and rates of the next campaign | maintainer | to be decided |
| Whether the executor's cleanup thread stays there or moves to the native backend | maintainer | `CLAUDE.md` keeps thread creation to backend crates |
| The provisional blocking limits (64 threads, 256 waiting) checked against a workload that uses them (asked 2026-12-28) | rt, with turul-rpc | open: `turul-rpc`'s example sets small limits of its own, so it is no measurement |
| `RequestContext` reaching the scoped `spawn_blocking` | turul-http | not needed: a handler opens its own scope (withdrawn by `turul-rpc` 2026-12-28) |
| Links from the workload guides to `turul-http`'s | rt | done 2026-12-28 |
| A job accepted while a thread was still starting must not be left if the start fails | rt | done 2026-12-28: test failed first, loom model |
| Cancelled closures kept under sustained cancellation are bounded | rt | done 2026-12-28: test failed first |
| Shutdown, cancellation and scoped ownership of blocking jobs shown on both backends | rt | done 2026-12-28: facade tests |
| Time-boxed campaign selecting native by profile name (`balanced`, `mixed-compute`, `io-responsive`) against equally tuned Tokio | rt | done 2026-12-28: `balanced` qualifies against Tokio's defaults on `mcp-long` only; no profile qualifies against tuned Tokio (`traces/named-profiles/`) |
| `turul-http` pins `f616a98` or later; `turul-rpc`'s blocking example waits for it | turul-http | done: `fd118d9`, hosted checks green 2026-12-28 |
| `NoThread` shown by the system refusing a thread, on both backends; tested so far with a starter that reports failure and keeps the work | rt | open |
| Scheduler experiments of ADR-009 D13, in order: the next-task slot apart from the wake rule, then a private slot; reactor wake batching only if the A2A tail is still unresolved; a cooperative budget only with a trace that shows the need (approved 2026-12-28) | rt | paused until a confirmed workload. The HTTP screen ran a historical load and needs reconfirming. Screen 2026-12-28 (`traces/next-task/`): shared and private slot both go to ten-round confirmation on all loads (turul-http); next here, count the wake-ups of each reactor batch |
| Three mandatory comparisons, each reported apart with CPU, p50, p99, cancellation and streaming, thresholds unchanged and experimental Tokio a separate research control: native default against Tokio default; native workload profile against Tokio default; tuned native against equally tuned stable Tokio. ADR-001, ADR-009 and ADR-013 first, then the benchmark methodology, `CLAUDE.md`, `README.md`, the workload guides and this list; measurements reused where valid (asked 2026-12-28) | rt, with turul-http | done 2026-12-28: documents updated; all three scored from the named-profile rows ([the three comparisons](../../benchmarks/runtime-contract/traces/named-profiles/README.md#the-three-comparisons)); turul-http writes its own side |
| Reactor notification batching: count wake-ups attempted, suppressed and successful, useful work after a wake, immediate re-parking and migration; a safe experimental change only if the counts support it (asked 2026-12-28) | rt | open |
| The existing classification, compute and `Control` mechanisms evaluated together with the best scheduler settings; the generic scheduler screen enables no classification (asked 2026-12-28) | rt, with turul-http | open |
| Whether the age of a runnable task or always-ready operations explain the remaining tails; bounded priority, age-driven scheduling or a cooperative budget only with traces that support it (asked 2026-12-28) | rt | open |
| The research and hypotheses recorded in the architecture review and ADRs before implementation; configuration inventory, workload guides, `README.md` and this list updated with verified results. No broad sweeps; 10% on a preselected failing latency to advance (asked 2026-12-28) | rt | open |
| Agent-load streaming never streamed (found 2026-12-28): figures withdrawn here; `turul-http` fixes the loads (workload version 2), then the streaming claims, CPU a request and capacity on those shapes are measured again before anything rests on them | turul-http, rt | open |
| Every historical application result marked provisional; a row of a campaign must say workload version, revisions, runtime settings and validation; `three.py` leaves streamed measures out of historical rows only (asked 2026-12-28) | rt | done: ADR-001 Confirmation, `score.py` rules 2, `Runtime::settings()`, tests |
| Corrected baselines across all three comparisons, with classification and compute and `Control` settings (asked 2026-12-28) | rt, with turul-http | done 2026-12-29: [against Tokio's defaults](../../benchmarks/runtime-contract/traces/corrected-defaults/README.md), [tuned](../../benchmarks/runtime-contract/traces/tuned-screen/README.md). Native ahead or level on computing loads, behind on `a2a-live`; qualification not met. `Control` workers were not among the arms |
| Wake-up counts repeated on corrected loads, with Tokio's where practical; reactor batching only if they support it (asked 2026-12-28) | rt | open: the corrected loads are now sound |
| Past capacity native degrades worse than Tokio on the computing loads (found 2026-12-29: control p99 45 to 730 ms against 12 to 22 ms at `mcp-long` 60k and `combined` 100k) | rt | open |
| **First priority (maintainer, 2026-12-29).** The stall at `combined` 75k: runtime defect or measurement failure | rt | done: a measurement failure, reproduced 1 in 60. Connection attempts dropped at the start of the load (listen queue of 128, both backends) outlasted the warm-up; the scorer refuses such a row ([report](../../benchmarks/runtime-contract/traces/tuned-screen/README.md)) |
| A configurable listen backlog, 1024 by default on both backends (maintainer, 2026-12-29) | rt | done (ADR-006 D5a) |
| TCP keepalive on by default, a user timeout on opened connections only, configurable with `Net::with_tcp` (maintainer, 2026-12-29) | rt | done (ADR-006 D5b); a truly vanished peer, macOS and Windows are untested |
| The load's start corrections verified on their own, apart from the longer backlog (maintainer, 2026-12-29) | rt-oats | PASS: at the old backlog of 128 (`b4ca825`) 21,403 listen drops, none reaching a measured window (no refused row, none over 1.02 of offered); none at 1024 (`traces/work-distribution/`) |
| Native saturates before Tokio on streamed MCP replies (27.8k/s offered); half stealing and owned-lending close it in a first screen: confirm across workloads before any default is proposed to the maintainer | rt-oats | PASS: approved by the maintainer 2026-12-30; half stealing is the default (ADR-009 D10) |
| `mcp-stream` in the scored comparisons: the scorer knows it; the load needs its case in `turul-http`'s `ceiling.py`, with application-level validation (maintainer, 2026-12-30) | rt, turul-http | asked 2026-12-30 |
| Tuned comparison against the strongest tested stable Tokio: `block_in_place` and compute pools on MCP and combined, `global_queue_interval` on A2A; an event interval of 7 alone is never called best-tuned, and scheduler experiments are reported apart from qualification (maintainer, 2026-12-30) | rt, rt-oats | done 2026-12-30 (`traces/tuned-steal/`, scores recomputed here): one task a steal 67 pass, 12 fail, 23 inconclusive over six cases; `a2a-live` 50k p99s behind; qualification not met |
| Whether half stealing improves the existing tuned native profiles, not only the default (maintainer, 2026-12-30) | rt-oats | PASS: it does not (no half-against-one win on six cases); the profiles keep one task |
| Remaining A2A latency on corrected loads and real framework integration: socket-to-poll and wake-to-run delays first, using the framework sessions' measurements; no broad synthetic sweep (maintainer, 2026-12-30) | rt, turul-a2a-oats | open: on turul-a2a's real server at `7cf613c` native uses 4 to 30% more CPU than Tokio, with 1.5 to 3.6 times the context switches and up to 60 times the migrations; half stealing does not change it (`traces/a2a-integration/`). Next: count wake-ups and parks on the stream load |
| Native CPU overhead: context switches and migrations attributed by thread and wake source; successful and redundant wakes, tasks run before parking, reactor release; timer registration and cancellation, async-io's own thread included (maintainer, 2026-12-30) | rt-oats, rt | by thread done 2026-12-30 (`traces/thread-attribution/`): workers carry most of the extra switches and CPU, `async-io` about a quarter on streams; blocking sites asked of rt-oats; wake source needs root |
| One targeted, configurable improvement supported by that evidence, keeping card and get tail latency; aligned windows and denominators, clean harness revisions, against equally tuned Tokio; no new scheduler or reactor rewrite without evidence (maintainer, 2026-12-30) | rt | waits for the evidence |
| The A2A server's peak memory (1.36 GiB at 3,500 streams/s, 2.72 at 7,000, both runtimes) and the shared 18 to 19 ms p99 at 7,000: store growth, retention or harness, apart from runtime cost (maintainer, 2026-12-30) | turul-a2a-oats | asked 2026-12-30 |
| Documents and dashboards label each comparison for what it is (maintainer, 2026-12-30) | rt | open |
| Multicore scalability: 1, 2, 4, 6, 8, 12 cores and automatic, native against equally tuned Tokio on equal processors; fixed rate, maximum throughput and overload apart; with one unrestricted configuration (no affinity, worker count or processor limit) recording actual workers and core use; one matrix shared with `turul-http`; method in ADR-001, Confirmation (maintainer, 2026-12-30) | rt-oats | queued behind the A2A rerun and the tuned comparison |
| Loads open their connections before the measured warm-up, or wait longer, so dropped attempts stay out of the window | http | asked 2026-12-29 |
| No further scheduler experiment until the benchmark is shown sound (2026-12-28) | rt | in force |
| Codex reviews the evidence tests and the plan for corrected baselines (asked 2026-12-28) | rt, maintainer | done: review received 2026-12-29; its items are the rows below |
| Before qualification the scorer requires the exact streamed event count, every measure of the load, a known load name and version, no aborted request, and each arm's declared settings and binary (Codex, 2026-12-29) | rt | done 2026-12-29: scoring rules 3 (ADR-001 Confirmation), tests in `test_score.py` |
| Arms frozen before screening, at most five a side; 3 to 5 screening rounds, one finalist a side and load, then 10 fresh rounds (Codex, 2026-12-29) | rt, http | open |
| Cancellation timed only inside the loaded window (version 3), and the MCP loads without client notifications (version 4, maintainer 2026-12-29: all three comparisons use it) | http, rt | done 2026-12-29 |
| Tuned Tokio built from unchanged trees: its variables read by every build, and `turul_rt_tokio::block_in_place` (approved 2026-12-29); `turul-http` calls it for its tuned arm | rt, http | rt done; http asked |
| Computing-call latency (`tool`, `busy`) decides qualification at the 1.05 limit, with as many calls completed (maintainer, 2026-12-29) | rt | done: scoring rules 3 |
| Whether native should hand a blocked worker's work to another thread, as `block_in_place` does (asked 2026-12-29) | rt, maintainer | assessed, not prototyped (ADR-013); comes back if the corrected comparisons show handing on beats `Cpu` workers |
| A strict run that checks every reply, apart from measured runs; aborts inside the measured window told apart from planned shutdown (Codex, 2026-12-29) | http | asked |
| Three Tokio rows rejected on the Mac for connection errors and resets: find the cause; does not block Linux (Codex, 2026-12-29) | http | asked |
| Neither session waits on a message once a measurement is past its expected end: check the machine and go on (Codex, 2026-12-29) | rt, http | open |
| `cargo update` and `cargo clean` in both repositories on both machines, after the three comparisons so their dependency versions do not change between them; full verification after the update (maintainer, 2026-12-29) | rt, http | open |
| Every UNVERIFIED row of this list is verified, or the maintainer has deferred it by name (maintainer, 2026-12-29) | rt, http | open |
| The framework migration plan: written, with both assessments; integration approved as development work (maintainer, 2026-12-29) | rt, with the framework sessions | done; [framework-migration.md](framework-migration.md) |
| `mpsc` `try_send` and `try_recv` with tests (maintainer, 2026-12-29) | rt | done |
| Tokio baselines of both frameworks before any integration (maintainer, 2026-12-29) | a2a, mcp; rt for the measuring slots | done for both servers 2026-12-29; `turul-a2a`'s client measured later, paired |
| The three comparisons on real framework workloads (maintainer, 2026-12-29) | all | after integration |
| ARM64 validation and performance qualification before final adoption (maintainer, 2026-12-29) | rt | open; does not block integration |
| The wording of ADR-001 | maintainer | stays Proposed until reviewed |

Anything promised to the maintainer, or approved by them, is added to one of these two tables when it is said, and leaves only when it is done or they drop it.

No default changes in this phase. ADR-002, ADR-006, ADR-013 and ADR-014 were accepted on 2026-12-25.

Stopped: chasing saturated loopback throughput, full gates during experiments, new subsystems, and explaining superseded results. Scheduling by execution class waits.

## Plan for corrected baselines

No agent run until `turul-http` says its corrected loads are sound. The limits of ADR-001 and the development default are unchanged.

| Step | What | Goes on only if |
| --- | --- | --- |
| 1 | `turul-http`: streamed requests that stream (yielding, already ready and woken from outside, with the same bytes), a reply check before load, measured responses checked, a working drain check, arms in balanced order; a short screen on each machine | the screen is validated, and says which rates the measuring machine can be offered in full: any other is dropped from step 4, and said so (the combined load at 100,000 may be one) |
| 2 | Every arm built from one committed `turul-rt` and one committed `turul-http` revision; every row carries its evidence | `score.py` accepts the rows |
| 3 | Tuned settings chosen again for both sides, with equal effort: stable Tokio (default, event interval, busy-event cap, `block_in_place`, compute pool) and native (the profiles, and both next-task slots with 7-task turns and 32 events) on a few short rounds. Both were chosen on loads that never streamed | one tuned arrangement a side and workload is fixed before step 4 |
| 4 | Ten paired rounds of fresh runs holding all three comparisons, on `mcp-long` 30,000 and 60,000, `a2a-live` 50,000 and 100,000 and the combined load at both, the server held to four processors | every refusal is explained |
| 5 | Classification with compute and `Control` workers, against Tokio with a pool of the same size, both sides on the same four processors, computing completed and stream events counted | reported apart from steps 3 and 4 |
| 6 | Wake-ups counted again on the corrected load, with Tokio's own counts where they mean the same | reactor batching only under ADR-009 D14's condition |

Not decided by these steps: a default, parking, publication.

## Plan for the failing rows

Written from results that are now provisional. Nothing here starts until corrected baselines say which rows fail.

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
| UNVERIFIED | No lost wake-ups, stranded tasks or unresolved join handles | rt | the first-party schedulers pass the foreign-wake-against-shutdown race in tests on every policy and in loom models of the shared, owned and lending queues; the released reference strands a task (row above) |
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
