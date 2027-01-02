# Scheduling policies and settings

What there is to choose in a runtime, its standing, what was measured and what tests it. The direction is [ADR-009](../adr/ADR-009-executor-scheduling-policy.md) D10.

**Every HTTP figure below is provisional**: the application loads it came from did not stream their streamed requests ([what happened](performance-investigation.md#defect-the-agent-loads-never-streamed-found-2026-12-28)). `Runtime::settings()` gives what a runtime runs with, for the evidence of a new measurement; it is tested by `crates/turul-rt/tests/settings.rs`.

## Standing

| Standing | Meaning |
| --- | --- |
| Supported | meant to stay, and not marked experimental |
| Experimental | on `main`, selectable and covered by the suites; off unless chosen, or the development default; may change |
| Rejected | not offered, because it cannot be made correct or the maintainer removed it. A disappointing figure under one configuration is not grounds |

**Promotion.** An experimental scheduler, driver or setting becomes Supported, or a default, only with its correctness, lifecycle, conformance and fairness suites passing, a measured advantage on a named workload with nothing lost elsewhere (for a final default, [ADR-009](../adr/ADR-009-executor-scheduling-policy.md) D10) and the maintainer's approval.

**Supported**: the choice of backend, `worker_threads` and `current_thread` ([ADR-013](../adr/ADR-013-runtime-facade-and-bootstrap.md)).

**Rejected**: none. `reference` may not become the default, because it can lose a task; it stays for comparison, built only with the feature `experimental-reference-scheduler`.

Every setting below is **experimental** and native's alone. Unless a row says otherwise, each is set alike in [`native::Options`](../../crates/turul-rt-native/src/lib.rs), on the builder, on `#[turul_rt::main]` and by a `TURUL_RT_NATIVE_*` variable.

## How to read the figures

No figure here says a setting wins in general. Each names its conditions, and the reports hold the rest:

- **HTTP**: `turul-http`'s [`docs/plans/performance.md`](https://github.com/aussierobots/turul-http/blob/main/docs/plans/performance.md), Linux, 4 server workers. "Tuned Tokio" is `event_interval` 7. "Masked" holds the server to four CPUs, "pinned" puts one worker on each.
- **macOS**: [`scheduler-results.md`](scheduler-results.md), one host, no HTTP.
- **Messages**: [`performance-investigation.md`](performance-investigation.md), Message passing on Linux: one pair on 12 workers, through the harness's `reactor` driver and 200-task turns, not native's defaults. Given as the hand-written `slot` channel / `async-channel`; plain Tokio takes 101 / 236 ns.

## Tests

The executor's lifecycle suite runs on a shared queue, local queues, slots, hand-off (also with the yielded-task bound and with half stealing), owned, lending, watched and selective queues; `tests/fairness.rs` and loom models cover the wake-up rules. [`scripts/check-candidates.sh`](../../scripts/check-candidates.sh) runs the native suite under every scheduler, under the other drivers, and with half stealing and a bounded look. A row below names only what is tested beyond that. Neither half stealing nor `mio-few-share` has a loom model of its own.

## Schedulers (`scheduler`, `TURUL_RT_NATIVE_CANDIDATE`)

| Scheduler | What differs | Measured | Also tested by |
| --- | --- | --- | --- |
| `worker-local-handoff`, the development default | only a worker that had slept wakes another | HTTP, default against default Tokio: fails the combined and A2A loads, passes `mcp-long` (`turul-rt` `be68808`). Messages: 217 / 293 ns | a loom model |
| `worker-local-slots` | one next-task slot for each worker | HTTP, 7-task turns and 32 events a busy look against tuned Tokio, 20 rounds (`8ecbd84`): no MCP measure fails. A2A p99 fails by up to 1.24 times pinned (control) and 1.58 masked, and combined held-stream delivery p99 counted from the send by 1.26 and 2.15 times; counted from when an event was due it is ahead (0.25 and 0.30). Messages: 213 / 333 ns | a loom model |
| `worker-local-watched` | a lone task waits for its worker while an idle one watches | HTTP, 7-task turns, screen (`3758c88`): over 27 of 68 limits against 15 for slots, nearer tuned Tokio on some A2A tails under a mask. Messages: 104 / 202 ns; with 8 and 64 pairs slower than plain Tokio, like the rest. macOS: most processor time on sparse work, 2.13 times the Tokio backend | a loom model |
| `worker-local` | every queued task wakes a worker | macOS: cheaper than the Tokio backend in 18 of 24 scheduler cells, dearer in 4 | |
| `worker-local-selective` | wakes only for work that would otherwise wait | HTTP screen (`7a86038`, masked, 5 runs): 1.75 times the native default over CPU, p50 and p99 together. macOS: cheaper in 18 cells, dearer in 5 | two loom models |
| `borrowed`, `borrowed-slots` | as `worker-local` and `-slots`, each task holding its runtime's handle | macOS: cheaper in 19 and 18 cells, dearer in 5 and 6. No Linux figures | |
| `owned`, `owned-lending` | a task belongs to one worker | HTTP with `mio-per-worker` (`f1447db`): A2A stream p99 3 to 12 times Tokio's, combined held-stream delivery p99 47 to 135 times. macOS, `owned`: spawning from inside a worker takes 118 ns against plain Tokio's 207, a spawn and join 377 against 180, a message pair 1,274 against 388 | |
| `reference` | `async-executor`, not the first-party executor | comparison baseline; needs the feature `experimental-reference-scheduler`; not eligible as a default ([the fault](../upstream/async-executor-drop-race/ISSUE.md)) | |

## Drivers (`driver`, `TURUL_RT_NATIVE_DRIVER`)

| Driver | What differs | Measured |
| --- | --- | --- |
| `mio-few`, the default with workers on Unix | few workers drive one reactor; a watcher covers it | the driver of the HTTP rows above unless a row names another |
| `mio-few-share` | the driving worker keeps the first task a turn wakes and shares the rest | HTTP (`e5e66ee`, unpinned, 10 rounds), over the native default: A2A poll p99 8% to 9% lower and stream p99 14% to 19% lower; held-stream delivery p99 1.49 times at 100,000 a second. Against tuned Tokio it is over 36 limits, the default over 39, slots with 7-task turns over 16 |
| `mio`, `mio-per-worker` | one reactor driven by any worker, or one for each | HTTP (`7a86038`), `a2a` at 100,000 a second. `mio`, one worker a core: stream p99 0.73 times the native default's, and against tuned Tokio 0.87 stream, 1.17 poll and 1.64 control; under a mask its poll p99 was 1,167 µs against the default's 484. `mio-per-worker`, five short runs: p99s about 1.2 ms against the default's 340 to 460 µs. macOS: [ADR-009](../adr/ADR-009-executor-scheduling-policy.md) D7 |
| `reactor`, `park`, `reactor-home` | `async-io`'s reactor, and how an idle worker waits | HTTP (`7a86038`), `a2a` at 100,000 a second: `reactor` under a mask had poll p99 1,204 µs against the default's 484; `reactor-home` had stream p50 112 µs against `reactor`'s 54. No Linux figures for `park`. macOS: ADR-009 D7 |

## Other settings

| Setting | Default | Measured | Also tested by |
| --- | --- | --- | --- |
| `turn` | adaptive, 1,000 µs | HTTP (`e5e66ee`): `tasks:7` with slots brings combined control p50 to tuned Tokio's, at A2A request p99s 1.4 to 2.1 times the native default's on send, poll and stream | `tests/turns.rs` |
| `busy_events` | unbounded | HTTP, slots with 7-task turns, 20 rounds (`8ecbd84`): 32 takes masked A2A send, poll and stream p99 to 0.53 to 0.67 times unbounded; pinned it does little | reactor and option tests |
| `busy_wake` | on | HTTP, hand-off with 7-task turns (`8ecbd84`): without it, masked A2A poll p99 1.37 and control p99 1.68 times those with it; pinned, those two do not differ measurably from unbounded in either form. With it, combined stream p50 pinned was 1.15 times unbounded | a reactor test |
| `next_task_slot`, `next_task_newest` | the scheduler's own; off | [screen](../../benchmarks/runtime-contract/traces/next-task/README.md), five rounds: echo CPU 1.00 to 1.03 times the default; A2A at 100,000 a second with 7-task turns and a 32-event cap, newest in the slot, `control` p99 0.81 (private) and 0.80 (shared, interval includes 1) of the same without; 1.21 times tuned Tokio; cancellation p99 not decidable at five rounds. Not confirmed; not run beside computing that never yields | `tests/fairness.rs` and the lifecycle suite of the executor, loom models, option tests; `turul-rt-tokio/tests/next_task.rs` for what Tokio does |
| `steal_half` | half (one task in `mixed-compute` and `io-responsive`) | HTTP, 7-task turns, **no CPU mask, so not comparable with other rows** (`65353e8`, before a moved steal woke a worker): A2A p99 at 100,000 a second 0.91 to 0.98 times, within the spread; MCP p99 from 0.80 to 1.09 times and one p50 1.27. Not measured since Linux, ten paired rounds, version 4 (`08a1642`, `traces/work-distribution/`): against one task, 26 pass, 2 fail (`a2a-live` 100k stream p50 1.12, `mcp-long` list p99 1.14), 38 inconclusive; streamed MCP replies at 27,800 a second, served in full at p50 912 us where one task serves 27,422 at 53 ms. | unit tests for how many move and for the wake-up |
| `admit_shared` | on where it applies | macOS: ADR-009 D7 | `tests/fairness.rs` |
| `fresh_first` | none | HTTP (`f1447db`): at 100,000 a second unpinned, 8 halves combined held-stream delivery p99 and raises stream and progress p99 to 1.3 times | the lifecycle suite and unit tests of the executor |
| `summon` | `several` | HTTP (`f1447db`): `any` lowers combined p99s by up to about a third, not the p50s that fail. Under a mask, `never` took `a2a` poll p99 from 484 to 693 µs | option tests |
| `watch_period` | 1 ms | HTTP, `a2a` at 100,000 a second under a mask: 100 ms took poll p99 from 484 to 637 µs | option tests |
| `max_dns_lookups`, `max_waiting_dns_lookups` | 64, no limit | safety limits, not measured for speed | the lookup tests of `turul-rt-native` |
| `max_reserved_tasks` (every backend) | no limit | admission of work, not a scheduling policy; not measured for speed | `turul-rt-core/tests/reservations.rs`, its loom model, `check_reserved_places`, facade tests |
| `max_blocking_threads`, `max_waiting_blocking_jobs`, `blocking_idle_timeout`, `blocking_shutdown_grace` (every backend with threads) | 64, 256, 10 s, 30 s | provisional safety limits, not measured | `turul-rt-core/tests/blocking.rs`, its loom model, facade tests |
| `profile` | none | three experimental profiles, none qualified (below) | option tests |

## Profiles

Profiles are named for what an application is for ([ADR-009](../adr/ADR-009-executor-scheduling-policy.md) D12). **Supported** profiles: none. **Experimental**, selectable by name:

| Profile | Settings | Measured ([selected by name, 2026-12-28](../../benchmarks/runtime-contract/traces/named-profiles/README.md)) |
| --- | --- | --- |
| `balanced` | the default | against Tokio's defaults meets every limit on both `mcp-long` loads, behind on `a2a-live`; no load met against tuned Tokio |
| `mixed-compute` | `worker-local-slots`, `adaptive:50` | no load met in full against either tuned Tokio arrangement; ahead or level on most measures |
| `io-responsive` | `worker-local-slots`, `tasks:7`, 32 events | no `a2a-live` load met against tuned Tokio; narrows `balanced`'s gap |

`each_profile_holds_the_settings_listed_for_its_name` holds each name to these settings. Every other combination is a **benchmark candidate**: set by the individual settings and unnamed.

## Workload classes

`compute_workers` (native, experimental, off): workers of their own for `TaskClass::Cpu` tasks. Tested for isolation, inheritance, shutdown and refusal in `turul-rt-native`; measured in [`traces/compute-separation`](../../benchmarks/runtime-contract/traces/compute-separation/README.md): protects latency in overload at lower compute throughput, no gain within capacity. Past capacity ([overload study](../../benchmarks/runtime-contract/traces/overload/README.md)) they completed 14% less than a second Tokio runtime. With two, on four processors ([classification](../../benchmarks/runtime-contract/traces/classification/README.md), 2026-12-30): within capacity p50 and p99 1.06 to 1.49 times those without (screen); in a burst past it, control p99 234 µs against 3.1 s with `mixed-compute` alone, computing about halved (diagnostic: the baseline's rows did not validate).

`control_workers` (native, experimental, off): workers of their own for `TaskClass::Control` tasks. Tested for a control task running while every other worker is held, and for refusals; measured in [`traces/compute-separation`](../../benchmarks/runtime-contract/traces/compute-separation/README.md): no benefit shown, in a study that cannot separate the worker's cost from that of spawning the request. One worker, 2026-12-30 ([classification](../../benchmarks/runtime-contract/traces/classification/README.md)): control p99 several times higher within capacity, and nothing gained past it once computing is apart.

`compute_lending` (native, experimental, off): idle serving workers run waiting `Cpu` tasks while every compute worker is busy, fewer than all of them. Tested for the bound and refusals; measured in [`traces/compute-separation`](../../benchmarks/runtime-contract/traces/compute-separation/README.md): more compute throughput for latency; under sustained overload a third compute worker computes as much with lower latency; changing load not measured.

## The other backends

Tokio's tuning (`TURUL_RT_TOKIO_*`, in [`turul-rt-tokio`](../../crates/turul-rt-tokio/src/lib.rs)) is set by code, builder, attribute or variable, so that an application, and a comparison, can be tuned alike. WebAssembly has no scheduling settings.
