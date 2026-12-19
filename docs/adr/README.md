# Architecture Decision Records

Files are `ADR-nnn-short-title.md`, numbered from ADR-001, the same convention as turul-a2a and turul-mcp-framework. Framework ADRs are cited as "A2A ADR-nnn" and "MCP ADR-nnn".

| ADR | Title | Status | Date |
| --- | --- | --- | --- |
| [001](./ADR-001-shared-runtime-transport-durable-execution.md) | Shared runtime, transport and durable-execution foundations | Proposed | 2026-12-19 |

Planned (see ADR-001, "Open questions and follow-on ADRs"):

| ADR | Decision |
| --- | --- |
| 002 | Runtime handle, task scopes and cancellation lifetimes |
| 003 | HTTP and streaming contract (`turul-http`, `turul-sse`) |
| 004 | Host capabilities, execution profiles and start-up validation |
| 005 | Durable execution (`turul-task`) |
| 006 | Native reference backend on async-executor and async-io |
| 007 | Synchronisation semantics and correctness testing |
| 008 | Virtual clock and deterministic testing |
| 009 | Turul native scheduler |
| 010 | Lambda Runtime API and AWS SDK integration |
| 011 | Workers, wasi:http and browser host adapters |
| 012 | Benchmarks and default-backend acceptance criteria |
