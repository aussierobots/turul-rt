# Decisions for the maintainer

Each item has the recommendation of the work so far. Every ADR is Proposed until you rule.

## ADR acceptance

| ADR | Recommendation | Amendments first |
| --- | --- | --- |
| ADR-001 (master) | Accept | P1, P2, P3, P4, P9 and P10 below |
| ADR-002 (runtime contract) | Accept | the cooperative budget (D10) decision below |
| ADR-013 (facade, core, bootstrap, publication) | Accept | none |
| ADR-006 (native backend) | Accept | none; the spawn-cost attribution (the executor's task registry) is recorded in it |
| ADR-009 (first-party executor, scheduling) | Your call: the decisions listed in the ADR | the amendments to ADR-001, ADR-002 and ADR-006 it names are applied in the code slice |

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
| P9 | Backend defaults of examples, soak and harnesses | Closed by ADR-013 D8: examples name no backend |
| P10 | Duplicated normative text | Accept: one owner each (ADR-001 for the tokio rule, ADR-002 D3 for the task table, `CHECKS` for the check list), the rest link |
| P11 | ADR-001 amendment: a core performance milestone before the framework ports that requires a measured advantage over tokio on representative workloads (not parity alone), soak tiers instead of one 24-hour soak, an evidence-retention rule with checksummed manifests | Accept; the thresholds in `adr-001-amendment-proposal.md` are yours to set, and so is the durable home for raw archives |
| P12 | A first-party executor for the native backend (ADR-009, Proposed), offered beside the reference on `async-executor` as selectable candidates (`borrowed`, `worker-local`, and each with stealable slots) until a comparison selects the defaults (ADR-009 D10); safe Rust | Built as candidates behind the `candidates` feature of `turul-rt-native` (`crates/turul-rt-executor`); the reference stays the default. One conformance, HTTP, SSE and stress run covers every candidate, with loom models of the idle-worker protocol and of shutdown and spawning races, a discard function so a future dropped on a foreign thread sees its own runtime, and tests that failed first (`runtime_context.rs`, `executor_form.rs`, the lifecycle suite). The comparison with plain Tokio and the Turul tokio backend (spawn, yield and message-pair cost, producers, workers, burst size, timers, cancellation, memory, HTTP, open event streams, tail latency under skew) is [`candidate-matrix.md`](candidate-matrix.md), generated from the TSVs. **Yours to decide:** the six decisions in ADR-009, first the selection rule (D10) that picks a default for each flavour and says which other policy, if any, is kept beside it, then whether the builder and `#[turul_rt::main]` are built (`runtime-configuration-design.md`), whether `Scheduling` is public now or with the second qualified policy, whether worker affinity or adaptive placement and class-aware scheduling are built (neither exists), and whether the reactor wake-up experiment goes ahead. Before a default flips: ADR-001 requirements 2, 4 and 5, soaks of the candidate, a Linux host |
| P13 | Execution classes that keep heavy work off the workers that serve control and short requests, borrowing idle workers (ADR-002 D9) | Design investigation only (approved as such). Measured so far: at 0.7 of capacity lending idle workers keeps short p99 at 0.2 ms and control p99 at 0.2 ms (shared executor 0.9 and 1.1) and brings the heavy class's p50 from 312.2 ms under the fixed split to 1.5. The dispatcher knows each request's class in advance and the policy was not tuned; three runs a cell. A design that works without that knowledge is not built |

## Schedulers and reactors (23 December 2026)

Figures: ADR-009, "Reactor of the runtime's own". Nothing here changes a default.

| | Recommendation | Evidence |
| --- | --- | --- |
| R1 | First-party schedulers deliver socket events late beside tasks that yield. Two delays are established and each has a setting (ADR-009 D7); the settings mend the latency under mixed load at no measured cost, but on work that yields give no advantage over Tokio with `event_interval` 7 (ADR-009 D7); next, an equal sweep of shorter native turns, before any default choice | `worker-local-handoff`, seven runs: p99 10 to 31 ms against Tokio's 0.1 ms. One run each: other first-party schedulers 15 to 18 ms, `reference` 0.1 ms on `mio` and 1.6 ms on `async-io`; compute slices run before a read: medians of 76 to 320 under the defaults, 7 to 17 with turns of a millisecond and admission (`socket-delay.tsv`) |
| R2 | Keep `reactor` (`async-io`) and `mio-few` | `mio-few` against Tokio on echo CPU 1.07 to 1.12, `async-io` 1.31 to 1.49; over HTTP 0.93 to 0.97 (intervals include 1 at 50,000 and 75,000 a second) |
| R3 | Keep every driver, `mio-per-worker` and `reactor-home` included, and every scheduler, until the Linux validation and a review of what each target host offers (decided 23 December; this replaces the proposal to remove two) | `mio-per-worker`: CPU worse than `mio` at four and eight workers (1.53 and 1.82 against 1.34), though better at two and when saturated; three-run screens that predate the current hand-over. A long task also delays its worker's sockets. `reactor-home` gained nothing under work (1.055 against 1.054, harness README) |
| R4 | Keep `mio` as the control | more CPU than `mio-few` (1.20 to 1.45 of Tokio on echo), but the lowest short-request p99 with every worker busy (2.1 s against 3.5 s) |
| R5 | Schedulers: keep the decision already taken (`worker-local-handoff` and `worker-local-watched` lead, `worker-local` baseline, nothing deleted before Linux) | the one-run probes show the R1 delay in each, so it does not separate them |
| R6 | Capacity stays unverified unless a second machine can generate load | macOS loopback caps saturated throughput (`turul-http`) |

`park` was not measured in this phase.

## Open

- **Cooperative budget (ADR-002 D10).** A task that never yields starves its worker on both backends. Recommendation: no budget in the first contract; document that a caller keeps long CPU work off the runtime, and decide with execution classes (ADR-002 D9) once a workload shows starvation.
- **TLS.** Staged until the A2A port needs direct TLS (decided).
- **Native default.** Keep ADR-001's qualification criteria, and add the advantage requirement of P11. Not met on spawn and join today (native against the Turul tokio backend at six workers: 829 against 448 ns with an outside spawner, 814 against 315 on a worker, 898 against 189 with four producers; one session, nine processes each). With P12 connected in the experiment above it is 194, 142 and 125 ns: ahead of the Turul tokio backend and of plain tokio at all three sites, level with the Turul tokio backend on yields at twelve workers (381 against 386) and behind it on message pairs (868 against 490). No HTTP workload yet shows native ahead of tokio except timers; the HTTP and soak gate workloads are not run on the connected backend.
- **Native cost of serving open streams.** Native uses 1.3× to 1.9× tokio's server CPU per event across one to eight workers (1,000 event streams, three runs a cell; 1.51× in the matrix); timers alone do not explain it. Next, with no yes needed: a profile that separates the reactor, the wake-up and writing. A fix inside the backend would come back to you first.
- **Native burst of new connections.** Not a native-specific defect on an idle server: native, tokio and an independent Rust server lose a similar small share of a 4,500-client burst in separate processes (nine runs each cannot rank them). Open: a native server that is already carrying 500 event streams lost a median of 438 against 17 for tokio (tokio's runs span 0 to 439); the shared reactor and the scheduling path are the suspects, timers alone are not. The kernel mechanism is inferred from source, not captured (`connection-burst-investigation.md`).
- **Benchmark data in git.** The four regenerated raw-sample sets are now ignored and untracked; the tracked samples that remain come to about 1.15 MB. The earlier blobs stay in history, and removing them would need a history rewrite, which the no-rebase rule excludes.

## Raised 2026-12-22

- **Framework default backend: decided.** Turul Native is the intended default of the application-facing A2A and MCP crates, subject to ADR-001's gate; shared and protocol libraries enable no backend; nothing switches yet (ADR-001, Runtime defaults).
- **Cross-repository pins.** Proposed: at the first published 0.1.0, replace `ci/turul-http.rev` and `ci/turul-rt.rev` with published version requirements, and keep a separate CI job that builds both repositories' latest `main` together. The pins stay until then.

## Decided 2026-12-23

- **Upstream `async-executor` issue.** Filed, without a pull request: [smol-rs/async-executor#167](https://github.com/smol-rs/async-executor/issues/167).
- **Scheduling policies.** `worker-local-watched` and `worker-local-handoff` lead; `worker-local` is the baseline; no candidate is deleted before the Linux validation. Figures: [`scheduler-results.md`](scheduler-results.md).
- **The reference executor** is excluded from final default eligibility while it loses tasks (ADR-009 D10).
