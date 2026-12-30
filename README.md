# turul-rt

[![CI](https://github.com/aussierobots/turul-rt/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/ci.yml?query=branch%3Amain)
[![Clippy](https://github.com/aussierobots/turul-rt/actions/workflows/clippy.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/clippy.yml?query=branch%3Amain)
[![Miri](https://github.com/aussierobots/turul-rt/actions/workflows/miri.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/miri.yml?query=branch%3Amain)
[![Loom](https://github.com/aussierobots/turul-rt/actions/workflows/loom.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/loom.yml?query=branch%3Amain)
[![Safe Rust](https://github.com/aussierobots/turul-rt/actions/workflows/safety.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/safety.yml?query=branch%3Amain)
[![Coverage](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fapi.github.com%2Frepos%2Faussierobots%2Fturul-rt%2Fcommits%2Fmain%2Fstatus&query=%24.statuses%5B0%5D.description&label=coverage)](https://github.com/aussierobots/turul-rt/actions/workflows/coverage.yml?query=branch%3Amain)
[![MSRV](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Faussierobots%2Fturul-rt%2Fmain%2FCargo.toml&query=%24.workspace.package.rust-version&label=MSRV)](Cargo.toml)
[![Licence](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Faussierobots%2Fturul-rt%2Fmain%2FCargo.toml&query=%24.workspace.package.license&label=licence)](#licence)
[![Development status: pre-release](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Faussierobots%2Fturul-rt%2Fmain%2FCargo.toml&query=%24.workspace.package.version&label=pre-release)](#status)

An async runtime for Rust that lets you choose what runs underneath. Write your program once, then run it on Turul's own native backend, on Tokio, or as WebAssembly in a browser or on WASI.

- **One API, three backends.** Tasks, cancellation, time and channels work on all of them; TCP sockets on Native and Tokio.
- **Tasks have owners.** Dropping a scope cancels every task spawned in it.
- **Tokio is optional.** The default build does not contain it.
- **Safe Rust.** The crates here forbid `unsafe`; some dependencies use it.

> **Pre-release.** This is research and development at version 0.0.1. It is not on crates.io, the API will change, and it is not ready for production.

## Quick start

You need Rust 1.94 or later.

```bash
git clone https://github.com/aussierobots/turul-rt
cd turul-rt
cargo run -p example-spawn-and-join
```

The panic it prints is part of the example.

To use it in a program of your own, beside the clone:

```toml
[dependencies]
turul-rt = { path = "../turul-rt/crates/turul-rt" }
```

```rust
use turul_rt::prelude::*;

#[turul_rt::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Spawn a task and wait for its result.
    let task = spawn(async {
        sleep(Duration::from_millis(5)).await;
        6 * 7
    });
    let answer = timeout(Duration::from_secs(5), task).await??;
    println!("the answer is {answer}");

    // A time limit on a handle stops the waiting, not the task. Abort it to stop it.
    let mut slow = spawn(sleep(Duration::from_secs(60)));
    if timeout(Duration::from_millis(20), &mut slow).await.is_err() {
        slow.abort();
    }
    assert!(slow.await.is_err());

    // Work that belongs to a request goes on a scope. Dropping the scope cancels it.
    let scope = RuntimeHandle::current().scope();
    let task = scope.spawn(sleep(Duration::from_secs(60)));
    drop(scope);
    assert!(task.await.is_err());
    Ok(())
}
```

Nothing needs configuring.

## Configure for your workload

**[Workload guides](docs/workloads/README.md)**: which settings to try for your server, what each costs and what has been measured, with examples in code and from the environment. [General default](docs/workloads/balanced.md) · [I/O responsive](docs/workloads/io-responsive.md) · [Mixed compute](docs/workloads/mixed-compute.md) · [Streaming](docs/workloads/streaming.md) · [Overload](docs/workloads/overload.md) · [Cancellation](docs/workloads/cancellation.md)

Every setting is listed in the [facade's README](crates/turul-rt/README.md#configuration).

## Choose a backend

| Backend | Where it runs | How it is chosen |
| --- | --- | --- |
| Native | Linux, macOS | the default; nothing to set |
| Tokio | the same | build it in, then name it when the program starts |
| WebAssembly | the browser (`wasm32-unknown-unknown`) and WASI preview 2 (`wasm32-wasip2`) | build for that target; nothing to set |

For Tokio:

```bash
TURUL_BACKEND=tokio cargo run -p example-spawn-and-join --features turul-rt/tokio
```

In code, `Runtime::builder().backend("tokio")` does the same. A backend that is not in the build is an error; another is never used in its place.

For WebAssembly, the source and the manifest line do not change:

```bash
rustup target add wasm32-wasip2 wasm32-unknown-unknown
CARGO_TARGET_WASM32_WASIP2_RUNNER="wasmtime run" \
  cargo run -p example-scope-cancellation --target wasm32-wasip2   # needs Wasmtime
cargo build -p example-scope-cancellation --target wasm32-unknown-unknown
```

The host's event loop runs everything there, so there are no worker threads, schedulers or sockets ([what differs](crates/turul-rt/README.md#webassembly)).

## Which crate

| You are writing | Depend on |
| --- | --- |
| An application | [`turul-rt`](crates/turul-rt) |
| A library or a backend | [`turul-rt-core`](crates/turul-rt-core) |

The other crates support these two. For HTTP and server-sent events, see [turul-http](https://github.com/aussierobots/turul-http); for JSON-RPC, [turul-rpc](https://github.com/aussierobots/turul-rpc).

## Examples

| Example | Shows |
| --- | --- |
| [`spawn-and-join`](examples/spawn-and-join) | Results, panics and aborting a task |
| [`scope-cancellation`](examples/scope-cancellation) | Tasks that end with their owner |
| [`token-trees`](examples/token-trees) | Cancellation tokens and their children |
| [`timeouts-and-intervals`](examples/timeouts-and-intervals) | Deadlines and repeated work |
| [`mpsc-pipeline`](examples/mpsc-pipeline) | A bounded channel between tasks |
| [`paused-clock-test`](examples/paused-clock-test) | Testing time without waiting, on the Tokio backend |
| [`native-scheduling`](examples/native-scheduling) | Setting the native backend's workers and scheduling in code |
| [`workload-guides`](examples/workload-guides) | A program configured from the environment, and the guides' code |

## Status

- **Platforms:** CI tests on Linux, and both WebAssembly targets under Wasmtime and a headless browser; development is on macOS. Windows is untested.
- **Speed:** the native backend spawns tasks faster than the Tokio backend does (measured on one Mac). Serving requests, three comparisons are kept apart: native's defaults against Tokio's defaults, a native workload profile against Tokio's defaults, and tuned native against an equally tuned Tokio. No result of these on agent-shaped loads is established at present: the loads had a fault and the runs are to be repeated.
- **Known fault:** an optional scheduler, kept for comparison, can leave a task unfinished if another thread wakes it while the runtime shuts down ([details](docs/upstream/async-executor-drop-race/ISSUE.md)). The default does not use it.
- **Not built:** channels other than bounded `mpsc`, durable execution.

It is being built for [turul-a2a](https://github.com/aussierobots/turul-a2a) and [turul-mcp-framework](https://github.com/aussierobots/turul-mcp-framework), which do not use it yet.

## Learn more

- [Workload guides](docs/workloads/README.md)
- [Architecture](docs/architecture.md) and [design decisions](docs/adr/README.md)
- [Measurements, plans and status](docs/README.md)
- [Changelog](CHANGELOG.md)

To contribute, read [CLAUDE.md](CLAUDE.md) and run `scripts/verify.sh` before you push.

## Licence

MIT OR Apache-2.0
