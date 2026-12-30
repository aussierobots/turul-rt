# Documents

A document changes in the same commit as what it describes. One document owns each subject and the others link to it. A finished or superseded document is deleted, not marked, with every reference to it (`git grep` its name).

| Subject | Owner |
| --- | --- |
| How the crates fit together | [architecture.md](architecture.md) |
| Configuring by workload, for developers | [workloads/](workloads/README.md) |
| Running on Tokio or WebAssembly | [backends.md](backends.md) |
| Where performance stands, in plain words | [performance.md](performance.md) |
| Every setting, its variable and default | [turul-rt's README](../crates/turul-rt/README.md#configuration) |
| Decisions, and the questions still open | [adr/](adr/README.md) |
| Status of each check before parking | [park-review.md](plans/park-review.md) |
| Scheduling policies and settings, their standing, what was measured and what tests them | [policy-inventory.md](plans/policy-inventory.md) |
| What comes next | [roadmap.md](plans/roadmap.md) |
| The plan for moving the frameworks onto these crates (draft) | [framework-migration.md](plans/framework-migration.md) |
| What has changed | [CHANGELOG.md](../CHANGELOG.md) |
| ADR requirements and the tests that check them | [adr-traceability.md](plans/adr-traceability.md) |
| The fault reported in `async-executor` | [ISSUE.md](upstream/async-executor-drop-race/ISSUE.md) |

## Measurements

Each report names the revision and machine it was measured on and describes only those. All are from one macOS host, except the Linux sections of `performance-investigation.md`.

| Report | Subject |
| --- | --- |
| [scheduler-results.md](plans/scheduler-results.md) | Every scheduler against plain Tokio and the Tokio backend: spawning, messages, tails, idle cost, compile times |
| [ADR-009](adr/ADR-009-executor-scheduling-policy.md), D7 | Reactors, and socket events beside busy tasks |
| [message-cost-and-load.md](plans/message-cost-and-load.md) | Cost of a message by channel and placement; latency at equal offered load |
| [rpc-integration.md](plans/rpc-integration.md) | JSON-RPC workloads without a transport |
| [performance-investigation.md](plans/performance-investigation.md) | Where the native backend's costs come from |
| [runtime-contract.md](plans/runtime-contract.md) | What the contract costs over plain Tokio |
| [baseline-benchmarks.md](plans/baseline-benchmarks.md) | Plain Tokio and the two frameworks before any change |

HTTP and event streams are measured in [turul-http](https://github.com/aussierobots/turul-http/blob/main/docs/plans/performance.md). How to run the harnesses is in [`benchmarks/runtime-contract`](../benchmarks/runtime-contract/README.md), [`benchmarks/baseline`](../benchmarks/baseline/README.md) and [`benchmarks/report`](../benchmarks/report/README.md).

## Plans and supporting evidence

| Document | Subject |
| --- | --- |
| [agent-workloads.md](plans/agent-workloads.md) | Design of the agent benchmarks |
| [architecture-review.md](plans/architecture-review.md) | An independent review of the architecture and the performance method, with the research it cites |
| [adr-001-evidence.md](plans/adr-001-evidence.md), [adr-001-impact.md](plans/adr-001-impact.md) | The facts behind ADR-001, and what it changes in each framework |
| [baseline-inventory.md](plans/baseline-inventory.md) | Where the two frameworks use Tokio |
