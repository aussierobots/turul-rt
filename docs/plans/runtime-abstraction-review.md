# Runtime abstraction review

Status: **A review and proposals for the maintainer; no ADR accepted and no production change.** Date: 2026-12-21. It reviews ADR-001, ADR-002 and ADR-006 against the code and against the measurements in [`performance-investigation.md`](performance-investigation.md), which holds the tables; the figures here are computed from the same result files by `benchmarks/report/build_review.py`. Host fig (Apple M5 Max, macOS aarch64); Linux unmeasured.

## What already exists

| Question | Today | Where |
| --- | --- | --- |
| Backend chosen at compile time | By dependency: `turul-rt` has no backend feature, and an application depends on `turul-rt-tokio` or `turul-rt-native`. The transport crates offer additive `rt-tokio` and `rt-native` features that may both be on. The examples pick a backend with a Cargo feature. | `crates/turul-http/Cargo.toml`, `examples/*/src/main.rs` |
| Crate independence | tokio is absent from `turul-rt`, `turul-rt-native` and `turul-rt-wasm`, and reaches a build only through `turul-rt-tokio` (or hyper's `sync` on the native build); checked from the resolved dependency trees. | `scripts/check-tokio.sh`, `scripts/check-independence.sh` |
| Dispatch | `RuntimeHandle` holds an `Arc<dyn Backend>`: one virtual call per spawn (`Backend::executor`, or `Backend::spawn` for a backend without the executor form) and a boxed future per sleep. The executor form allocates once per spawn. ADR-001 rejected a generic `R: Runtime` (option 5) for the type parameter it puts on every public type. | `crates/turul-rt/src/handle.rs`, ADR-001 |
| Two backends in one process | Intended (ADR-001: handles, no process-wide runtime) and exercised incidentally: `turul-sse/tests/stream.rs` and the transport conformance run the same tests on both backends in one binary, on concurrent test threads. No test has one runtime's handle used from the other's tasks. | `crates/turul-sse/tests/stream.rs`, `crates/turul-http/src/conformance.rs` |
| Macros | `#[turul_rt::test]` with `runtime`, `start_paused` and `worker_threads`. `#[turul_rt::main]` does not exist. | `crates/turul-rt-macros` |
| Configuration | `Runtime::multi_thread(workers)` and `Runtime::current_thread()` on both backends, and `TestOptions` for tests. No builder, no scheduling choice, unbounded run queues, and the cooperative budget is open (ADR-002 D10). | `crates/turul-rt-native/src/lib.rs`, `crates/turul-rt-tokio/src/lib.rs` |
| Concurrency checks | Loom models of the cancellation token, the task record and (in the executor prototype) the idle-worker protocol. | `scripts/check-loom.sh` |

## What is missing

- `#[turul_rt::main]`, so that application code names no backend.
- A builder and a scheduling choice (ADR-009 D4 proposes both; nothing is built).
- Queue capacities. The queues are unbounded; a bounded queue needs a spawn that can fail, which is a contract change, and no measurement or failure asks for it.
- The cooperative budget (ADR-002 D10), proposal pending.
- Evidence that two backends coexist beyond the dependency checks and the incidental test above: no test builds a consumer with both and exchanges work between them.

## What was measured

Figures are nanoseconds for a trivial task at six workers unless said otherwise, medians of independent processes with one process of each series in turn in one session (7 processes of 1.0 seconds for the layer, 5 of 0.8 for the burst sizes, 7 of 1.0 for the variants, 3 runs for event streams). The tables and intervals are in the investigation document.

- **The layer was its mutex.** With four producers the Turul layer on the first-party executor cost 226 ns more than the executor alone (85) with the first connection and 41 ns with the executor borrowed (126). The mutex was 170 ns, the shared count 15, the runtime handle cloned into each task 26, its installation around each poll 4 and the panic catch 0 ns, which the intervals do not separate from zero.
- **Dynamic dispatch on the native executor path costs nothing that could be measured.** Eight more virtual calls on every spawn cost 2 ns, which the intervals do not separate from zero with four producers (a disassembly of the spawn function shows the eight calls are there); the interval bounds them at 6 ns, 0.8 ns a call, against 126 ns for the spawn. That is a warm, monomorphic call, the best case for dispatch.
- **Tokio's 256-task local queue does not explain native's lead.** With four producers no series steps between 256 and 257 tasks a producer (at most 1.4%) and native on the first-party executor is ahead of plain tokio at all 7 burst sizes; with two producers plain tokio does step up, 5.9% (255 to 270 ns), and native is still ahead of it from 128 tasks each.
- **Native against the tokio paths.** Native on the first-party executor costs 194, 142 and 125 ns outside, on a worker and with four producers, against 448, 315 and 189 on the Turul tokio backend, 209, 205 and 147 on plain tokio and 829, 814 and 898 on the native backend today. Yields and message pairs at twelve workers cost 381 and 868, against 386 and 490, 259 and 382, and 1093 and 1716: native is level with the Turul tokio backend on yields and behind both tokio paths on message pairs.
- **Open event streams** cost native on the first-party executor 1.30× tokio's CPU for each event with four workers and 1.31× with eight, ranges that do not overlap tokio's; native today read 1.46× and 1.56×, and the executor's runs overlap those, so the study does not show that the executor lowers the cost.

## Does compile-time specialisation help?

Not on the native executor's spawn path. A generic runtime type would remove one virtual call a spawn, which the measurement puts at no more than 0.8 ns of 126; ADR-001's own estimate, one virtual call per spawn or sleep, holds there. The costs that remain in the layer are not dispatch: the handle each task carries (26 ns), its installation around each poll (4) and the join handle and cancellation state (11). Cargo features do what they are for, which is deciding what compiles and keeping tokio out of the native build, and they are additive, so one application can link both backends and A2A and MCP can differ. What generics would add is a type parameter on every public server, context, storage and macro type, for a saving the measurement cannot see. ADR-001 option 5 stays rejected, now with a measurement.

What erasure does cost is allocations, which a generic type would not pay: on the tokio backend `Backend::spawn` takes a boxed future, so every spawn allocates (ADR-001 accepts two extra allocations a spawn there), and `Backend::sleep_until` returns a boxed future, one allocation each sleep. The Turul tokio backend costs 192 ns against plain tokio's 147 with four producers; how much of that is the box was not separated, and the sleep allocation was not timed.

## Trade-offs

| Choice | Gain | Cost |
| --- | --- | --- |
| Keep `Arc<dyn Backend>` (today) | One handle type everywhere; two backends in one process; no type parameter on the public surface | A virtual call a spawn (no measured cost); a boxed future a sleep |
| A generic `R: Runtime` (ADR-001 option 5) | Static dispatch | A type parameter on every public type; no measured gain |
| A handle installed once for each worker (proposal 1 below) | About 30 ns (24%) with four producers (up to 33 by the intervals), 33 ns (23%) with one | A change to ADR-002's rule for `RuntimeHandle::current()` inside a task; the tokio backend would need a thread-start hook; an upper bound only |
| A stealable last-in-first-out slot (proposal 2) | Yields 18% and message pairs 8% fewer ns | Spawning on the executor alone 16% and 22% slower with four and eight producers (not separated on the connected design); a loom model; HTTP and event streams unmeasured |
| `#[turul_rt::main]` (proposal 3) | Application code names no backend | One more macro to maintain and test |

## Proposals

Each is one sentence for the maintainer to answer. Nothing below is built in production.

1. **Install the runtime handle once for each worker thread**, not in every task's body and around every poll, which would save up to about 30 ns of a 126 ns spawn with four producers. Nothing breaks today without it; it is a saving. The next step is a scratch prototype that keeps `RuntimeHandle::current()` correct, and the production change waits for a yes.
2. **Add a stealable last-in-first-out slot to the local-queue mode**, which lowers yields and message pairs and slows the executor's spawning; not recommended on these figures. Nothing breaks without it; native trails plain tokio on message pairs (868 against 382 ns) and this narrows that gap (799). It is only worth a loom model and an HTTP and event-stream measurement if message passing is the workload that matters.
3. **Add `#[turul_rt::main]`**, an attribute that builds the runtime for the backend the application's Cargo feature selects (`worker_threads` an argument), so application code names no backend. Nothing breaks without it: applications build the runtime in `main` by hand, as the examples do, and name the backend there.
4. **ADR-009 as already proposed**: the first-party executor, the builder in each backend crate and the executor lent by reference.

Not proposed, with the reason: a generic runtime type (no measured gain), cache-line padding (6% faster with four producers, 20% slower for a task spawned on a worker) and batched stealing (3% faster on message pairs, 21% slower on yields), bounded queues (a contract change nothing asks for), sharded timer wheels (timers were measured and are not a cause), and worker-owned placement of connections in the style of Gióng, which stays a separate experiment.

## ADR amendments this implies

Applied only in the slice that lands each; no amendment to ADR-001, ADR-002 or ADR-006 is applied now.

- ADR-002: `Backend::executor` lends a borrow and returns `None` no longer after shutdown (already ADR-009 D5); if proposal 1 is accepted, the rule for what `RuntimeHandle::current()` returns inside a task polled by a worker.
- ADR-006: the native backend runs the first-party executor in place of `async-executor`.
- ADR-001: none for dispatch; option 5's rejection is recorded with the measurement above.
- ADR-009 (itself Proposed) carries decisions 6 and 7, which are proposals 1 and 2 here; proposal 3 is not an executor matter and is not in it.

## Not verified

- Linux, and any host but fig.
- A stealable slot on HTTP and event streams; the worker-scoped handle as a working change (only upper bounds from variants that break `RuntimeHandle::current()`).
- Tokio's overflow and steal counters (they need `tokio_unstable`); the timing shows no step at 256.
- Dispatch with two backends in one process, where the call site is no longer monomorphic in practice; how much of the tokio backend's layer is the per-spawn box.
- The event-stream study has three runs a cell: native on the executor and native today are not separated, and the executor's server label was renamed after the run (recorded in the `.env` file).
- The `turul-rt` tests that name the lent type are not migrated; the full gate run was not repeated.
- Context7 has no entries for `async-task`, `event-listener` or `concurrent-queue`; their locked sources were read instead.
