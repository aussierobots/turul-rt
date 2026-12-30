# Choosing a backend

The application chooses, once, when a runtime starts. Libraries depend on `turul-rt-core` and run on any of them.

| Backend | Where it runs | How it is chosen |
| --- | --- | --- |
| Native | Linux, macOS | the default; nothing to set |
| Tokio | the same | build it in, then name it when the program starts |
| WebAssembly | the browser (`wasm32-unknown-unknown`) and WASI preview 2 (`wasm32-wasip2`) | build for that target; nothing to set |

## Tokio

```bash
TURUL_BACKEND=tokio cargo run -p example-spawn-and-join --features turul-rt/tokio
```

In code, `Runtime::builder().backend("tokio")` does the same. A backend that is not in the build is an error; another is never used in its place. A setting only another backend takes is ignored, so a program tuned for native runs on Tokio too.

## WebAssembly

The source and the manifest line do not change:

```bash
rustup target add wasm32-wasip2 wasm32-unknown-unknown
CARGO_TARGET_WASM32_WASIP2_RUNNER="wasmtime run" \
  cargo run -p example-scope-cancellation --target wasm32-wasip2   # needs Wasmtime
cargo build -p example-scope-cancellation --target wasm32-unknown-unknown
```

The host's event loop runs everything there, so there are no worker threads, schedulers or sockets ([what differs](../crates/turul-rt/README.md#webassembly)).
