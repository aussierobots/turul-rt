# Decisions for the maintainer

Each item has the recommendation of the work so far. Every ADR is Proposed until you rule.

## ADR acceptance

| ADR | Recommendation | Amendments first |
| --- | --- | --- |
| ADR-001 (master) | Accept | P1, P2, P3, P4, P9 and P10 below |
| ADR-002 (runtime contract) | Accept | the cooperative budget (D10) decision below |
| ADR-003 (HTTP and streaming) | Accept | none; D1a keeps HTTP/2 as future work, TLS stays staged |
| ADR-006 (native backend) | Accept | none; the spawn-cost attribution (the executor's task registry) is recorded in it |
| ADR-009 (first-party executor, scheduling) | Your call: seven decisions in the ADR (the last two: a prototype of the runtime handle installed once for each worker, recommended; a stealable last-in-first-out slot, not recommended); `#[turul_rt::main]` is a proposal in `runtime-abstraction-review.md` | the amendments to ADR-001, ADR-002 and ADR-006 it names are applied in the code slice |

## Proposals

| | Proposal | Recommendation |
| --- | --- | --- |
| P1 | ADR-001 criterion 2: say tokio's empty `default` feature is allowed beside `sync` | Accept: the gate already encodes it |
| P2 | ADR-001 says a blocking pool; native resolves a name on a thread per lookup, which is unbounded | Amend ADR-001's native rows to say so until `spawn_blocking` lands (ADR-002 D9); bound concurrent lookups then. Decide whether a bound is wanted sooner: it is a new control, so it needs your yes |
| P3 | Owners for `Interval`, tracing, `RuntimeMetrics`, `Control`-panic logging | Assign `Interval` to the time ADR and the rest to ADR-012, or drop them from the 1.0 surface; none is built |
| P4 | Mark ADR-001's target state (rustls, `HostCapabilities`, classes, native as default) as not built | Accept |
| P5 | CLAUDE.md parser rule | Applied |
| P6 | ADR-002 D1 rule 2 generalised | Applied |
| P7 | A child shutdown token per request | Applied |
| P8 | A handler panic answers 500 | Applied |
| P9 | Backend defaults of examples, soak and harnesses | Accept: libraries stay backend-free; each example and harness states its backend |
| P10 | Duplicated normative text | Accept: one owner each (ADR-001 for the tokio rule, ADR-002 D3 for the task table, `CHECKS` for the check list), the rest link |
| P11 | ADR-001 amendment: a core performance milestone before the framework ports that requires a measured advantage over tokio on representative workloads (not parity alone), soak tiers instead of one 24-hour soak, an evidence-retention rule with checksummed manifests | Accept; the thresholds in `adr-001-amendment-proposal.md` are yours to set, and so is the durable home for raw archives |
| P12 | A first-party executor for the native backend, replacing `async-executor` (ADR-009, Proposed): local queues with stealing for `multi_thread`, a shared queue for `current_thread`, a registry sharded by worker, shutdown that drops every task, safe Rust | Prototype outside production (`benchmarks/executor`; the review approved it as an experiment). The executor alone at six workers: 608 to 122 ns outside, 581 to 93 on a worker and 584 to 83 with four producers; one allocation per spawn; memory does not grow over repeated create and drop; a loom model of its idle-worker protocol and a fairness test that caught a defect in the first wake rule. Connected to the native backend in an experiment that is not kept (`benchmarks/executor/native-backend.patch`), measured in one session with one process of each series in turn (9 processes each), a trivial task costs 194, 142 and 125 ns at six workers outside the runtime, on a worker and with four producers (native today 829, 814 and 898; Turul tokio backend 448, 315 and 189; plain tokio 209, 205 and 147), and yields and message pairs at twelve workers 381 and 868 (Turul tokio backend 386 and 490; plain tokio 259 and 382). The conformance, stress and allocation suites of the native backend and the HTTP transport, soak-harness and concurrency-harness tests pass on it. **Yours to decide:** the seven decisions in ADR-009 (bring the scheduler forward and remove `async-executor` from production; `Backend::executor` lends `Option<&Executor>`; a builder in each backend crate; `Scheduling` public now or with the second qualified policy; the order of the affinity and class-aware research; a scratch prototype of the runtime handle installed once for each worker, recommended, worth up to about a quarter of a spawn with four producers; a stealable last-in-first-out slot, not recommended). `#[turul_rt::main]` is a further proposal in `runtime-abstraction-review.md`, with the review of the abstraction and the evidence that static dispatch is not worth its type parameter on the executor path. Before promotion: the HTTP studies on the connected backend and the reactor wake-up question (ADR-009 D7), tail and fairness of each mode, soaks and a Linux host, and the tests of `turul-rt` that name the lent type migrated |
| P13 | Execution classes that keep heavy work off the workers that serve control and short requests, borrowing idle workers (ADR-002 D9) | Design investigation only (approved as such). Measured so far: at 0.7 of capacity lending idle workers keeps short p99 at 0.2 ms and control p99 at 0.2 ms (shared executor 0.9 and 1.1) and brings the heavy class's p50 from 312.2 ms under the fixed split to 1.5. The dispatcher knows each request's class in advance and the policy was not tuned; three runs a cell. A design that works without that knowledge is not built |

## Open

- **Cooperative budget (ADR-002 D10).** A task that never yields starves its worker on both backends. Recommendation: no budget in the first contract; document that a caller keeps long CPU work off the runtime, and decide with execution classes (ADR-002 D9) once a workload shows starvation.
- **TLS.** Staged until the A2A port needs direct TLS (decided).
- **Native default.** Keep ADR-001's qualification criteria, and add the advantage requirement of P11. Not met on spawn and join today (native against the Turul tokio backend at six workers: 829 against 448 ns with an outside spawner, 814 against 315 on a worker, 898 against 189 with four producers; one session, nine processes each). With P12 connected in the experiment above it is 194, 142 and 125 ns: ahead of the Turul tokio backend and of plain tokio at all three sites, level with the Turul tokio backend on yields at twelve workers (381 against 386) and behind it on message pairs (868 against 490). No HTTP workload yet shows native ahead of tokio except timers; the HTTP and soak gate workloads are not run on the connected backend.
- **Native cost of serving open streams.** Native uses 1.3× to 1.9× tokio's server CPU per event across one to eight workers (1,000 event streams, three runs a cell; 1.51× in the matrix); timers alone do not explain it. Next, with no yes needed: a profile that separates the reactor, the wake-up and writing. A fix inside the backend would come back to you first.
- **Native burst of new connections.** Not a native-specific defect on an idle server: native, tokio and an independent Rust server lose a similar small share of a 4,500-client burst in separate processes (nine runs each cannot rank them). Open: a native server that is already carrying 500 event streams lost a median of 438 against 17 for tokio (tokio's runs span 0 to 439); the shared reactor and the scheduling path are the suspects, timers alone are not. The kernel mechanism is inferred from source, not captured (`connection-burst-investigation.md`).
- **Benchmark data in git.** The four regenerated raw-sample sets are now ignored and untracked; the tracked samples that remain come to about 1.15 MB. The earlier blobs stay in history, and removing them would need a history rewrite, which the no-rebase rule excludes.
