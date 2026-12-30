# ADR-014: WebAssembly backend for the browser and WASI

## Status

Accepted (2026-12-25; proposed 2026-12-24). The backend crate and its place in the facade (D5 to D6a) are built and tested on both targets; the HTTP adapters and streaming bodies are built in `turul-http` and run there on the facade (its ADR-003, which lists what they have not yet shown). The stress set is not run on these targets; the maintainer deferred it. `wstd` 0.6 is the maintainer's provisional choice, held by Rust 1.94.

## Context

The maintainer requires WebAssembly support before parking: a runtime in the browser and on WASI, outgoing HTTP from the browser, and serving and calling over `wasi:http`. `turul-rt-core` compiles for `wasm32-unknown-unknown` and `wasm32-wasip2` and nothing has been run on either. The facade, `turul-rt`, does not compile there with a backend feature on (ADR-013).

The host owns the event loop on both targets. There are no worker threads, so there is no scheduler to choose, futures are not `Send`, and the executor form of a spawn is absent (ADR-002).

## Decision drivers

1. The contract and the public preludes do not change with the target.
2. First-party safe Rust.
3. Reuse maintained crates for host bindings and event loops.
4. One event loop for a runtime and the HTTP that runs on it.
5. The minimum supported Rust version stays 1.94.

## Considered options

For WASI:

| Option | For | Against |
| --- | --- | --- |
| A. Build on `wstd` 0.6 (Bytecode Alliance): `block_on`, `spawn`, a reactor over `wasi:io` pollables, `wasi:http` client and server | maintained; no tokio or other runtime; the HTTP adapter can share its reactor | its 0.7 release needs Rust 1.100, so 1.94 holds us on 0.6 (0.6.8 declares 1.91.1) |
| B. A first-party executor and reactor over `wasip2` | full control | an event loop and `wasi:http` bodies to write and keep, for no measured need |

For the browser: the futures support of `js-sys` to run tasks and `gloo-timers` for timers. The browser is the event loop.

## Decision outcome

Proposed:

- **D1. One crate, `turul-rt-wasm`**, published, after `turul-rt-core` and before `turul-rt`, which depends on it. It holds one module for the browser (`target_os = "unknown"`) and one for WASI preview 2 (`target_env = "p2"`). It is a crate of its own because it is a platform that other builds leave out.
- **D2. It implements `Backend` through the wrapped form**: spawn, sleep, monotonic and wall time. Dropping the runtime cancels its tasks, so the backend keeps the set of those that are running. It implements no socket traits: neither host gives this backend sockets here.
- **D3. The browser engine** is the futures support of `js-sys` (which `wasm-bindgen-futures` only re-exports, adding a Tokio entry to the dependency graph) and `gloo-timers`, with `web-time` for the clocks. A timer is cleared when its sleep is dropped. There is no `block_on`: a browser thread cannot block.
- **D4. The WASI engine** is `wstd` 0.6 (option A).
- **D5. The target selects the dependencies, and a consumer configures nothing.** In the facade, `turul-rt-native` and `turul-rt-tokio` stay optional dependencies under their features, declared for targets other than `wasm32`; `turul-rt-wasm` is a dependency of `wasm32` builds with no feature. A build script derives which backends the facade has from the feature and the target together. A Cargo default cannot vary with the target, and need not: `default = ["native"]` adds nothing on `wasm32`. The same manifest line and the same imports build everywhere, and on `wasm32` the default backend, and the only one, is `wasm`. This amends ADR-013, where a feature alone makes a backend available.
- **D6. Startup and ownership.** `#[turul_rt::main]` keeps its form.
  - *WASI command* (`wasi:cli/run`): the function runs under `block_on`.
  - *WASI HTTP handler*: there is no `main`. Each invocation builds a runtime and runs the handler under one `block_on`; the adapter does not also use a macro of `wstd` that starts its own loop, so no event loop is nested. Tasks still running when the invocation's `block_on` returns are cancelled.
  - *Browser*: `main`, which `wasm-bindgen` runs as a binary's start function, creates the runtime, spawns the function, keeps the runtime for the life of the page and returns. It may return `()` or a `Result<(), E>`, as anywhere: an `Err` from the body is reported as a rejected promise that nothing handles. `Runtime::block_on` does not exist there, which a build reports.
- **D6a. Settings that have no meaning are errors.** Worker threads or a backend name other than `wasm` fails at startup with a message naming the setting; another backend's settings, a scheduler's name included, are ignored, except that a native profile named in code fails at startup in the same way (ADR-013 D7). The preludes are the same on every target.
- **D7. HTTP is in `turul-http`**: `fetch` in the browser and `wasi:http` both ways, as its ADR-001 names them. The WASI adapter uses the same `wstd` version as the backend, whose reactor is the thread's, so there is one event loop and no new seam in `turul-rt-core`. Two `wstd` versions in one build would be two loops; both repositories pin one and a gate in each checks it. The adapter names no crate of this repository but core, and still works only under a runtime that drives `wstd`'s reactor, which is this backend. What it takes from the backend: spawn and sleep on a `RuntimeHandle` with futures that are not `Send`; inside an invocation, the handle of the runtime that `block_on` drives; and tasks that live until that `block_on` future returns, which a server's does only once the response body is written.

## Consequences

- A2A and MCP servers can run on a `wasi:http` host; in the browser only clients do.
- Another backend's settings (scheduler, reactor, turn and the like) have no meaning on `wasm32` and are ignored there, a profile named in code excepted (D6a), so that a tuned program runs unchanged; worker threads and sockets asked for are refused.
- Task destructors run on cancellation, but a panic ends the program on both targets, which are built to abort on one: no `JoinError::Panicked` is seen there (ADR-001, ADR-002).
- Nothing here says how fast either target is. No performance claim is made for them.

## Open before building, and settled

1. `wstd` 0.6 spawns, keeps timers and serves `wasi:http` inside an incoming-handler export, without a nested loop.
2. The `wasm-bindgen` start export compiles under `unsafe_code = "forbid"`, and the runtime and its tasks live on after it returns.
3. Both targets build with Rust 1.94; `scripts/check-wasm.sh` checks them with it.
4. All of the conformance suite's `CHECKS` but `check_panic` runs without threads. Its stress set is required of native's schedulers alone (ADR-002 D8).

**Shown so far** (2026-12-24, throwaway programs outside the workspace, `wstd` 0.6.8, `wasip2` 1.0.4, Rust 1.94.1, `unsafe_code = "forbid"`):

- A `wasi:http` handler exported by hand under one `wstd::runtime::block_on`, served by Wasmtime 52.0.1, ran a spawned task and a timer, did not run a dropped task, and answered in about 25 ms.
- In headless Chrome 159 a `wasm-bindgen` start export returned before its task ran, the task then ran, and an aborted one did not.

Not shown then: outgoing `wasi:http`, streaming bodies, a WASI command, that cancellation releases the host's timer or request, the conformance suite, and the facade itself.

**Shown through the facade** (2026-12-24, `scripts/check-wasm.sh`, Wasmtime 52.0.1, headless Chrome 159): a runtime built and settings without a meaning refused on both targets; `#[turul_rt::main]` running its body under `block_on` on WASI, and on the browser returning before the body runs, which then runs, with an `Err` reported; the examples that use no sockets and no Tokio building unchanged for both targets, and four of the five run as WASI commands. The other asks for worker threads, which is refused.

The timer of a task aborted while the host holds it is released: the browser is told to clear it, and on WASI `block_on` does not wait for it.

HTTP is shown in `turul-http`, which runs its `wasi:http` and `fetch` adapters on the facade (its ADR-003, where what they do not yet show is listed). The contract checks of the conformance suite run on both targets (`crates/turul-rt/tests/wasm.rs`), all but `check_panic`, since a panic aborts there. The stress set is not run there; the maintainer deferred it on 2026-12-25.

Read from `wstd` 0.6.8's source and not observed, both bearing on D6: its `block_on` returns only when no pollable is pending, so the backend has to cancel detached tasks itself once the root future completes; and it panics, where one would expect it to wait, if the root future is pending with nothing ready and no pollable outstanding.

## Confirmation

On each target, run and not only compiled: spawn and join, sleep and timeout, cancellation and scopes, drop of the runtime; cancellation releasing timers, tasks, HTTP requests and streaming bodies, observed and not assumed; unsupported settings refused; tasks alive after the browser start function returns. A WASI command and a `wasi:http` handler are shown separately. On WASI under `wasmtime`, including a `wasi:http` request served and one made; in the browser under `wasm-bindgen-test` in a headless browser, including a `fetch`. CI runs them, and checks both targets with Rust 1.94. `scripts/check-independence.sh` shows neither target reaching tokio or a native crate.

## Deferred research: browser-hosted servers

Recorded on 2026-12-30 and not started; nothing is implemented and parking does not wait for it. This section is the one shared assessment: `turul-http`'s adapter record refers to it rather than repeating it. Browser-local servers as a deployment model are in ADR-001 (Host capabilities).

The question to settle before any separate browser-server architecture: can the same server, compiled as a `wasi:http` WASI Preview 2 component, run both standalone and inside a browser? In this order:

1. **Existing `wasi:http` components through `jco`** (Bytecode Alliance) and its in-memory HTTP adapter for WASI Preview 2. That the adapter exists and does this is **unverified**; its availability is the first thing to check.
2. **Service Worker interception** of requests, dispatched to the existing transport-independent HTTP handlers.
3. **A SharedWorker with `MessageChannel`** as an in-memory transport for browser-local MCP and A2A servers.

Later opportunities: WebMCP tool registration, and WebRTC as a peer-to-peer transport.

Whatever the route, cancellation, streaming, backpressure and lifecycle behaviour are preserved. Existing standards and adapters come before new transports or dependencies.

## Revision log

| Date | Change |
| --- | --- |
| 2026-12-25 | Accepted: the WASI timer test is in, and `turul-http` at `03bca0f` pins `db4632a` with hosted CI green. |
| 2026-12-25 | Approved for acceptance once a WASI test aborts a task whose timer the host holds, and `turul-http` builds against the current revision here. The test is added. The stress set on these targets is deferred. The maintainer's decisions. |
| 2026-12-24 | HTTP adapters shown on the facade in `turul-http`. |
| 2026-12-24 | D5 to D6a built: the facade reaches the backend on `wasm32`; a browser's `main` may return a `Result`. |
| 2026-12-24 | D3: `js-sys` directly. `wstd` needs `anyhow` and a licence exception, both scoped to it in `deny.toml`; the browser test runner declares Tokio for Emscripten only, allowed for its parent alone. |
| 2026-12-24 | Proposed, before implementation. |
| 2026-12-24 | Other backends' settings are ignored on `wasm32` rather than refused. The maintainer's decision. |
| 2026-12-25 | D6a: a native profile named in code is an error on wasm. The maintainer's decision. |
| 2026-12-25 | The contract checks, all but the panic check, run on both targets. |
| 2026-12-25 | Reassessed against those checks: what was open before building is settled, and the checks of Confirmation run in CI, the HTTP ones in the `turul-http` repository's. Not run there: a body failing after the head on `wasi:http`, `fetch` in a worker scope or against a body limit, and a long streamed body through `WasiClient`. Still Proposed. |
| 2026-12-28 | `spawn_blocking` (ADR-002 D12) is `Unsupported` on both WebAssembly targets, which have no thread for it; `check_blocking` holds that there. |
| 2026-12-27 | Task classes (ADR-002 D9) are accepted on the WebAssembly backends and treated as `User`: the host loop is the only executor, and `schedules` answers no for each. |
| 2026-12-27 | Scope: this record hosts applications on WebAssembly. Running a single sandboxed WebAssembly tool inside a server is a future execution provider (ADR-001), neither designed nor enabled here. |
| 2026-12-30 | Browser-local and standalone WASI servers, with no listener, are future deployment models kept by ADR-001 (Host capabilities). Not designed or built, and no framework crate is shown to compile for these targets (maintainer). |
| 2026-12-30 | Research on browser-hosted servers recorded as deferred: `wasi:http` through `jco`, Service Worker dispatch, SharedWorker transport; WebMCP and WebRTC later (maintainer, on Codex's recommendation). |
