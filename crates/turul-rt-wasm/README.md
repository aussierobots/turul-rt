# turul-rt-wasm

The WebAssembly backend for `turul-rt-core`: tasks, timers and cancellation in a browser and on WASI preview 2.

An application gets it through `turul-rt`, with nothing to configure. It is empty off `wasm32`. In a browser there is no `block_on`; on WASI tasks run inside `block_on` and are cancelled when its future completes. It provides no sockets.

Part of [turul-rt](https://github.com/aussierobots/turul-rt/blob/main/README.md). Design: [ADR-014](https://github.com/aussierobots/turul-rt/blob/main/docs/adr/ADR-014-webassembly-backend.md). Pre-release; not published (`publish = false`).
