# Development roadmap

The milestones and their exit criteria are in [ADR-001](../adr/ADR-001-shared-runtime-transport-durable-execution.md), Implementation milestones. This file holds the order of what is ahead.

| Order | Stage | State |
| --- | --- | --- |
| 1 | Current research and development: the native backend and its candidate schedulers, HTTP and SSE. The work now is performance: the target is in ADR-001, Confirmation | in progress |
| 1a | WebAssembly for the browser and WASI, required before parking: the runtime backend (`turul-rt-wasm`) and HTTP on those hosts (`turul-http`) | built: backend, facade and startup here, HTTP adapters in `turul-http`; both check them in their gates |
| 1b | Performance on bare-metal Linux x86_64 (below) | started |
| 2 | Park Turul RT and Turul HTTP | not started; waits for 1a |
| 3 | Linux ARM64 validation (below) | recorded, deferred |
| 4 | Turul A2A, then Turul MCP Framework migration | not started; waits for 3 |

## Framework integration of task classes

For the A2A and MCP frameworks when their migration starts; neither repository changes before then. A framework spawns each operation on the request's scope with `task().class(..)`. The class comes from the most specific of the registration, the application's default and this table; protocol control operations are always `Control`.

| Operation | Class | Scope that owns it |
| --- | --- | --- |
| MCP tool, resource and prompt calls | `User`; a tool registered as computing is `Cpu` | request |
| MCP ping and cancellation | `Control` | request |
| A2A message send and streaming | `User`; a skill registered as computing is `Cpu` | agent task |
| A2A get, list and cancel | `Control` | request |
| Background and durable work | as registered | its own, never a request's |

What a framework knows about an operation is declarative metadata and optional: without it every operation is `User`. Execution providers for sandboxed WebAssembly tools, GPU work and remote execution are architecture only (ADR-001) and are not queued.

## Queued tasks

- **Workload-aware scheduling** (requested 2026-12-23): the Control, User, Cpu and Blocking classes with protected control, bounded compute capacity and lending of idle capacity, prototyped on the existing mechanisms. It follows the current comparisons with Tokio. Approved to build on 2026-12-26; the scope is row 4 of [park-review.md](park-review.md).
- **Native run queue**: on one worker its `push` and `pop` are the largest cost of a message ([performance-investigation.md](performance-investigation.md)).
- **Compile-time specialisation of the Tokio spawn path**: deferred 2026-12-26; assessed 2026-12-28 and not recommended ([`traces/spawn-paths`](../../benchmarks/runtime-contract/traces/spawn-paths/README.md)).
- **Adapting a worker's turn to the load** inside one configuration: to be investigated, not started (ADR-009 D7).
- **A lighter spawn wrapper on the Tokio backend.** A spawn and join inside a worker takes 322 ns through the contract and 207 ns on Tokio directly ([performance-investigation.md](performance-investigation.md), Compile-time specialisation). The indirect calls are a few nanoseconds of that; the rest is the wrapper's work and allocation. Measure where the time goes on the current code, then reduce it with no change to the public API and no specialised or generated design. It follows the current comparisons with Tokio.

## Bare-metal Linux performance validation

Requested 2026-12-24, ahead of parking: the performance work moves to a Linux x86_64 machine with an AMD 9900X, where processors can be chosen. No further speculative optimisation is done on macOS until its results are in. Configurations are unchanged, and the criteria are those of ADR-001 (Confirmation).

1. Record the processor topology, SMT siblings, cache domains, kernel, governor and boost.
2. Four server workers on separate physical cores of one core complex die; the load on the other die.
3. The same runs pinned and unpinned.
4. CPU migrations, context switches, cycles, instructions and cache misses from `perf`.

## Linux ARM64 validation

Runs after both repositories are parked and before either framework is migrated. Until then the VM is not provisioned. Hosted CI on Linux continues as it is.

**Machine.** A persistent Ubuntu 26.04 ARM64 virtual machine under Lima on the macOS host, with Apple's Virtualization framework (the `vz` driver), 8 CPUs, 16 GB of memory and a 100 GB disk. Both repositories are cloned onto the machine's own Linux filesystem, not a shared mount.

**Work.**

1. Every gate of both repositories, with the conformance, stress, soak and comparative performance suites.
2. The native scheduler candidates against Tokio, with attention to the `epoll` reactor, worker wake-ups, messaging, HTTP, SSE and cancellation.
3. A comparison with the macOS findings that separates behaviour of the platform from faults of the architecture.
4. A record of the configuration (VM definition, kernel, toolchain, commits), the results and their limits, enough to repeat the run.

**Reading the figures.** A virtual machine's timings are comparative evidence: they compare runtimes on the same machine and are not figures for Linux hardware.

**Exit.** Linux correctness faults are resolved. No framework is migrated while one is open.
