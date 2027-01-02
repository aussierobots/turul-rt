# Development roadmap

The milestones and their exit criteria are in [ADR-001](../adr/ADR-001-shared-runtime-transport-durable-execution.md), Implementation milestones. This file holds the order of what is ahead.

| Order | Stage | State |
| --- | --- | --- |
| 1 | Current research and development: the native backend and its candidate schedulers, HTTP and SSE. The performance target is in ADR-001, Confirmation | built; performance work stopped at parking |
| 1a | WebAssembly for the browser and WASI, required before parking: the runtime backend (`turul-rt-wasm`) and HTTP on those hosts (`turul-http`) | built: backend, facade and startup here, HTTP adapters in `turul-http`; both check them in their gates |
| 1b | Performance on bare-metal Linux x86_64 (below) | measured there; stopped at parking |
| 2 | Park Turul RT and Turul HTTP | research parked 2026-12-31 (maintainer); performance qualification not met, production readiness not established ([park-review.md](park-review.md)) |
| 3 | Linux ARM64 validation (below) | recorded, deferred |
| 4 | Turul A2A, then Turul MCP Framework migration | experimental integration begun 2026-12-29; since 2026-12-30 the frameworks finish their current work and then wait (maintainer), and more starts when the maintainer says. Qualification and 3 come before any production adoption |

## Framework integration of task classes

For the A2A and MCP frameworks when their migration starts; neither repository changes before then. A framework spawns each operation on the request's scope with `task().class(..)`. The class comes from the most specific of the registration, the application's default and this table; protocol control operations are always `Control`.

| Operation | Class | Scope that owns it |
| --- | --- | --- |
| MCP tool, resource and prompt calls | `User`; a tool registered as computing is `Cpu` | request |
| MCP `server/discover`; on stdio, `notifications/cancelled` | `Control` | request |
| A2A message send and streaming | `User`; a skill registered as computing is `Cpu` | agent task |
| A2A get, list and cancel | `Control` | request |
| Background and durable work | as registered | its own, never a request's |

What a framework knows about an operation is declarative metadata and optional: without it every operation is `User`. Execution providers for sandboxed WebAssembly tools, GPU work and remote execution are architecture only (ADR-001) and are not queued.

## After parking: what remains

Written 2026-12-31 from the parking checklist ([park-review.md](park-review.md)), the traceability table, and a source review of the executor, backends and resource limits made that day. Sizes: **S** one working session, **M** a few, **L** a design first and then several.

### Production blockers

| Gap | Evidence | Impact | Size | Needs | Done when |
| --- | --- | --- | --- | --- | --- |
| Performance qualification on real framework loads | [three comparisons](../../benchmarks/runtime-contract/traces/three-comparisons/README.md): tuned native does not beat tuned Tokio | native cannot become the frameworks' default | L | framework integration | the three comparisons pass on real A2A and MCP servers |
| Past capacity without compute workers, control requests take seconds | [classification](../../benchmarks/runtime-contract/traces/classification/README.md), diagnostic | a burst of computing stalls control and cancellation | M | classification by the frameworks; a decision on a default | control and cancellation p99 no worse than Tokio's in a validated overload run |
| ARM64 and Linux correctness on a second machine | not run | unknown faults on the deployment platform | M | the VM below | every gate of both repositories passes there |
| Ten minutes at twice the expected load, and long soaks | never run (ADR-001) | leaks or drift would be unseen | M | a second load machine | memory level, nothing stranded, over the ADR's durations |

### Before the public API is stable

| Gap | Evidence | Impact | Size | Done when |
| --- | --- | --- | --- | --- |
| A scope can be cancelled but not awaited | ADR-002 D3 and D9; [migration plan](framework-migration.md) | only a task's handle shows that it has ended and released what it held: a framework keeps every handle, and detached tasks cannot be waited for | M | integration shows the frameworks' own registries are enough, or ADR-002 is amended with a wait on a scope |
| The contract crate names concrete executors | ADR-013 D12; features add methods to `Backend` | harder third-party backends and separate versioning | S to measure, L to change | the cost of removing the executor form is measured on framework loads, and the maintainer keeps or removes it before `turul-rt-core` is published |
| That no public API names tokio or another backend type is checked by hand | [traceability](adr-traceability.md), ADR-001 drivers 1a and 8 | a type could leak with clean dependency graphs | S to M | a public-API report and a compatibility check fail a gate |
| Browser and WASI behaviour is shown in part | ADR-014; `turul-http` ADR-003 lists what its adapters do not show; stress on those hosts deferred | streaming or cancellation may differ by host | M | each supported host runs the streaming and cancellation checks, or its limit is written where users read it |

### Performance opportunities

| Gap | Evidence | Likely impact | Size | Needs | Done when |
| --- | --- | --- | --- | --- | --- |
| Timers on `async-io`'s helper thread | [held-stream cost](../../benchmarks/runtime-contract/traces/held-stream-cost/README.md): 58% of native's wake-ups; 1.66 times Tokio's processor time (0.028 against 0.017 of a core at 1,000 held streams) | CPU of held streams and timer-heavy servers; not shown | L | a timer queue in the runtime's reactor, with loom models | held-stream CPU within 1.03 times Tokio's, lateness no worse |
| `a2a-live` tail and cancellation release | [status latency](../../benchmarks/runtime-contract/traces/status-latency/README.md), three comparisons | release is 2.03 times tuned Tokio's at p99; cause not investigated | M | a trace on the real A2A server | cancellation release p99 within 1.05 times |
| Native run queue cost a message | [performance-investigation.md](performance-investigation.md) | messaging only; effect on servers not shown | M | | 10% fewer instructions a message with the loom models passing |
| Each accept makes three shutdown wakers | source review; not measured | connection churn only | M | a measurement first | accept allocations fall and shutdown tests pass |
| Lighter Tokio spawn wrapper | [spawn paths](../../benchmarks/runtime-contract/traces/spawn-paths/README.md), performance-investigation.md: 322 ns against 207 | the Tokio backend's spawn cost | M | | the difference halved with no API change |

### Optional improvements

| Gap | Evidence | Impact | Size | Done when |
| --- | --- | --- | --- | --- |
| A native shutdown hangs when a task blocks its worker waiting on another task | ADR-006 D6, reproduced | misuse only; Tokio with several workers returns | S, plus a decision: destroying tasks before the join weakens what `drop` promises | the case returns, or the maintainer keeps the order |
| Ten schedulers, seven drivers, many settings; the rule for waking the next worker is repeated in each policy | source review | every change has many arms; one arm had missed a case | M, plus a decision on which policies to keep | one owner of the rule, or fewer policies |
| Loom models with two workers cover only the default | source review | a lost wake-up in another policy would not be modelled | S | a two-worker model for each retained policy |
| On Tokio an accepted blocking job can wait behind Tokio's own blocking calls | ADR-002 D12 | only above 512 such calls | M | threads of the pool's own, or left documented |
| What the traceability table lists as partial or unverified | [adr-traceability.md](adr-traceability.md) | unproven clauses, no known fault | M | each row verified or struck by its ADR |
| Workload-turn adaptation inside one configuration | ADR-009 D7 | unknown | L | a failing measure improves by 10% |
| Browser-local and WASI servers | ADR-014, deferred research | a future deployment model | L | decided after the framework migrations |

### Decisions waiting for the maintainer

- ADR-001 and ADR-009 remain Proposed.
- How many experimental policies to keep.
- An interval API, once what a late tick does is agreed, and whether `scope` should also be a function on the current runtime.
- Whether the executor's cleanup thread belongs in the executor or the native backend.
- The blocking limits (64 running, 256 waiting) are provisional.

## Bare-metal Linux performance validation

Requested 2026-12-24, ahead of parking: the performance work moves to a Linux x86_64 machine with an AMD 9900X, where processors can be chosen. No further speculative optimisation is done on macOS until its results are in. Configurations are unchanged, and the criteria are those of ADR-001 (Confirmation).

1. Record the processor topology, SMT siblings, cache domains, kernel, governor and boost.
2. Four server workers on separate physical cores of one core complex die; the load on the other die.
3. The same runs pinned and unpinned.
4. CPU migrations, context switches, cycles, instructions and cache misses from `perf`.

## Linux ARM64 validation

Runs before either framework adopts these crates in production; experimental integration does not wait for it (maintainer, 2026-12-29). Until then the VM is not provisioned. Hosted CI on Linux continues as it is.

**Machine.** A persistent Ubuntu 26.04 ARM64 virtual machine under Lima on the macOS host, with Apple's Virtualization framework (the `vz` driver), 8 CPUs, 16 GB of memory and a 100 GB disk. Both repositories are cloned onto the machine's own Linux filesystem, not a shared mount.

**Work.**

1. Every gate of both repositories, with the conformance, stress, soak and comparative performance suites.
2. The native scheduler candidates against Tokio, with attention to the `epoll` reactor, worker wake-ups, messaging, HTTP, SSE and cancellation.
3. A comparison with the macOS findings that separates behaviour of the platform from faults of the architecture.
4. A record of the configuration (VM definition, kernel, toolchain, commits), the results and their limits, enough to repeat the run.

**Reading the figures.** A virtual machine's timings are comparative evidence: they compare runtimes on the same machine and are not figures for Linux hardware.

**Exit.** Linux correctness faults are resolved. No framework adopts the crates in production while one is open.

## The framework migration plan

Asked by the maintainer on 2026-12-29, first behind every other open row and then, the same day, **started beside verification**; housekeeping does not delay it. It began as planning only; later the same day the maintainer approved **experimental integration once Tokio baselines are recorded**, with `try_send` and `try_recv`, nothing published and no production default moved before qualification and ARM64 validation.

**Scope.** Bringing `turul-rt` and `turul-http` into both the servers and the clients of `turul-a2a` and `turul-mcp-framework`. This repository's session owns the architecture and the migration plan; each framework session owns the assessment of its own repository, coordinated with `turul-a2a-oats`, `turul-mcp-oats` and `turul-http`.

- Review the existing architecture, ADRs, dependencies, public APIs and protocol requirements first.
- Turul as the standard runtime and HTTP/SSE abstraction: native by default, Tokio selectable, browser and WASI kept where they are supported now.
- Keep automatic classification at framework dispatch, safe configurable defaults, runtime profiles, cancellation, scoped execution, blocking work, admission limits, TLS and streaming.
- No backend-specific consumer code, no unnecessary feature flags, no duplicate abstractions, no additional crates.
- Plan `0.1.0` of `turul-rt` and `turul-http` as an unpublished integration milestone, and assess what version change A2A and MCP need from compatibility. Pinned development dependencies and reproducible cross-repository CI.
- Set performance and correctness baselines before any migration, and judge real framework loads under the three comparisons of ADR-001, the equally tuned one included.
- State prerequisites, migration order, compatibility risks, rollback, tests, documentation and acceptance criteria.
- Update the relevant ADRs first, then a shared, phased checklist that says which repository owns each item. The plan and the ADR updates are committed and pushed for review.

Performance work goes on beside it and no measurement window is disturbed.
