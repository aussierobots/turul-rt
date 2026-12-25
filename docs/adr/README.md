# Architecture Decision Records

Files are `ADR-nnn-short-title.md`, numbered from ADR-001, the same convention as turul-a2a and turul-mcp-framework. Every ADR is Proposed until the maintainer accepts it, and an open question is kept in the ADR it belongs to. Framework ADRs are cited as "A2A ADR-nnn" and "MCP ADR-nnn".

| ADR | Title | Status | Date | Recommendation |
| --- | --- | --- | --- | --- |
| [001](./ADR-001-shared-runtime-transport-durable-execution.md) | Shared runtime, transport and durable-execution foundations | Proposed | 2026-12-19 | Accept, once its amended wording is reviewed |
| [002](./ADR-002-runtime-contract.md) | Runtime contract: handles, tasks, cancellation and the backend interface | Accepted | 2026-12-20 | Accepted 2026-12-25; D9 stays staged and D10 deferred |
| [003](./ADR-003-http-streaming-contract.md) | HTTP and streaming contract (moved to the `turul-http` repository) | Proposed | 2026-12-20 | Governed in `turul-http` |
| [006](./ADR-006-native-reference-backend.md) | Native reference backend on async-executor and async-io | Accepted | 2026-12-20 | Accepted 2026-12-25; it selects no scheduler (ADR-009 D10) |
| [009](./ADR-009-executor-scheduling-policy.md) | A first-party executor for the native backend, with scheduling chosen at construction | Proposed | 2026-12-21 | The maintainer's call: its "Decisions for the maintainer" |
| [013](./ADR-013-runtime-facade-and-bootstrap.md) | `turul-rt` is the application facade over `turul-rt-core` | Proposed | 2026-12-22 | Approved for acceptance once hosted CI passes |
| [014](./ADR-014-webassembly-backend.md) | WebAssembly backend for the browser and WASI | Proposed | 2026-12-24 | Accept: the checks of its Confirmation run, the HTTP ones in `turul-http` |

Planned (see ADR-001, "Open questions and follow-on ADRs"):

| ADR | Decision |
| --- | --- |
| 004 | Host capabilities, execution profiles and start-up validation |
| 005 | Durable execution (`turul-task`) |
| 007 | Synchronisation semantics and correctness testing |
| 008 | Virtual clock and deterministic testing |
| 010 | Lambda Runtime API and AWS SDK integration |
| 011 | Workers and browser-bridge adapters |
| 012 | Benchmarks and default-backend acceptance criteria |
