# ADR-014: WebAssembly backend for the browser and WASI

## Status

Proposed (2026-12-24). Nothing here is built.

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

For the browser: `wasm-bindgen-futures` to run tasks and `gloo-timers` for timers. The browser is the event loop.

## Decision outcome

Proposed:

- **D1. One crate, `turul-rt-wasm`**, published, after `turul-rt-core` and before `turul-rt`, which depends on it. It holds one module for the browser (`target_os = "unknown"`) and one for WASI preview 2 (`target_env = "p2"`). It is a crate of its own because it is a platform that other builds leave out.
- **D2. It implements `Backend` through the wrapped form**: spawn, sleep, monotonic and wall time. Dropping the runtime cancels its tasks, so the backend keeps the set of those that are running. It implements no socket traits: neither host gives this backend sockets here.
- **D3. The browser engine** is `wasm-bindgen-futures` and `gloo-timers`, with `web-time` for the clocks. A timer is cleared when its sleep is dropped. There is no `block_on`: a browser thread cannot block.
- **D4. The WASI engine** is `wstd` 0.6 (option A).
- **D5. The facade gates backends by target.** `turul-rt-native` and `turul-rt-tokio` are dependencies off `wasm32` only, `turul-rt-wasm` on `wasm32` only, under a `wasm` feature. The default backend is `wasm` there and `native` elsewhere. The preludes are the same.
- **D6. Startup.** `#[turul_rt::main]` keeps its form. On WASI it runs the function under `block_on`. In the browser it exports a start function that spawns it and returns. `Runtime::block_on` does not exist in the browser, which a build reports.
- **D7. HTTP is in `turul-http`**: `fetch` in the browser and `wasi:http` both ways, as its ADR-001 names them. The WASI adapter uses the same `wstd` version as the backend, whose reactor is the thread's, so there is one event loop and no new seam in `turul-rt-core`. Two `wstd` versions in one build would be two loops; a gate checks for one.

## Consequences

- A2A and MCP servers can run on a `wasi:http` host; in the browser only clients do.
- Scheduler, reactor and socket settings have no meaning on `wasm32` and are refused there.
- Task destructors run on cancellation, but a panic aborts on `wasm32-unknown-unknown` (ADR-001).
- Nothing here says how fast either target is. No performance claim is made for them.

## To settle before building

1. That `wstd` 0.6 supports spawning, timers and `wasi:http` inside an incoming-handler export on the toolchain used here. Read from its documentation only.
2. That the `wasm-bindgen` start export compiles in a crate with `unsafe_code = "forbid"`, as every member here has.
3. How much of the conformance suite of `turul-rt-core` runs without threads.

## Confirmation

On each target, run and not only compiled: spawn and join, sleep and timeout, cancellation and scopes, drop of the runtime; on WASI under `wasmtime`, including a `wasi:http` request served and one made; in the browser under `wasm-bindgen-test` in a headless browser, including a `fetch`. CI runs them. `scripts/check-independence.sh` shows neither target reaching tokio or a native crate.

## Revision log

| Date | Change |
| --- | --- |
| 2026-12-24 | Proposed, before implementation. |
