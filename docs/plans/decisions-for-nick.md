# Decisions for the maintainer

Each item has the recommendation of the work so far. Every ADR is Proposed until you rule.

## ADR acceptance

| ADR | Recommendation | Amendments first |
| --- | --- | --- |
| ADR-001 (master) | Accept | P1, P2, P3, P4, P9 and P10 below |
| ADR-002 (runtime contract) | Accept | the cooperative budget (D10) decision below |
| ADR-003 (HTTP and streaming) | Accept | none; D1a keeps HTTP/2 as future work, TLS stays staged |
| ADR-006 (native backend) | Accept | none; the spawn-cost finding is recorded in it |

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

## Open

- **Cooperative budget (ADR-002 D10).** A task that never yields starves its worker on both backends. Recommendation: no budget in the first contract; document that a caller keeps long CPU work off the runtime, and decide with execution classes (ADR-002 D9) once a workload shows starvation.
- **TLS.** Staged until the A2A port needs direct TLS (decided).
- **Native default.** Keep ADR-001's qualification criteria; the gate workloads are not run yet, and native multi-thread spawn is slower than tokio's by the executor's own cost (the post-park investigation).
- **Native burst of new connections.** 1,000 simultaneous new connections lose 88 to 232 requests a run on native (about 0.006% to 0.016% of the roughly 1.49 million answered) and none on tokio in the table's runs (one control run on tokio at 500 active recorded 13 failures, unexplained); cause not isolated (`benchmarks/concurrency/README.md`). Decide whether to investigate before adoption.
- **Benchmark data in git.** The four regenerated raw-sample sets are now ignored and untracked; the tracked samples that remain come to about 1.15 MB. The earlier blobs stay in history, and removing them would need a history rewrite, which the no-rebase rule excludes.
