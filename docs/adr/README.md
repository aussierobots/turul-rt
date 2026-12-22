# Architecture Decision Records

Files are `ADR-nnn-short-title.md`, numbered from ADR-001, the same convention as turul-a2a and turul-mcp-framework. Framework ADRs are cited as "A2A ADR-nnn" and "MCP ADR-nnn".

| ADR | Title | Status | Date |
| --- | --- | --- | --- |
| [001](./ADR-001-shared-runtime-transport-durable-execution.md) | Shared runtime, transport and durable-execution foundations | Proposed | 2026-12-19 |
| [002](./ADR-002-runtime-contract.md) | Runtime contract: handles, tasks, cancellation and the backend interface | Proposed | 2026-12-20 |
| [003](./ADR-003-http-streaming-contract.md) | HTTP and streaming contract (moved to the `turul-http` repository) | Proposed | 2026-12-20 |
| [006](./ADR-006-native-reference-backend.md) | Native reference backend on async-executor and async-io | Proposed | 2026-12-20 |
| [009](./ADR-009-executor-scheduling-policy.md) | A first-party executor for the native backend, with scheduling chosen at construction | Proposed | 2026-12-21 |
| [013](./ADR-013-runtime-facade-and-bootstrap.md) | `turul-rt` is the application facade over `turul-rt-core` | Proposed | 2026-12-22 |

Planned (see ADR-001, "Open questions and follow-on ADRs"):

| ADR | Decision |
| --- | --- |
| 004 | Host capabilities, execution profiles and start-up validation |
| 005 | Durable execution (`turul-task`) |
| 007 | Synchronisation semantics and correctness testing |
| 008 | Virtual clock and deterministic testing |
| 010 | Lambda Runtime API and AWS SDK integration |
| 011 | Workers, wasi:http and browser host adapters |
| 012 | Benchmarks and default-backend acceptance criteria |
