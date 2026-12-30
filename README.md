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

An async runtime for MCP servers and A2A agents written in Rust. It starts with defaults that need no configuration, and lets you tune for the way your server works: quick requests beside long tool calls, held event streams, work that must stop when its request does.

It runs on its own native backend, on Tokio, or as WebAssembly in a browser or on WASI, from the same source.

**Safe Rust:** every crate here forbids `unsafe`, and the build checks it. Some dependencies use `unsafe`; [the audit lists them](docs/plans/unsafe-audit.tsv).

> **Pre-release, for research and development.** Version 0.0.1, not on crates.io, not ready for production, and the API will change. [turul-a2a](https://github.com/aussierobots/turul-a2a) and [turul-mcp-framework](https://github.com/aussierobots/turul-mcp-framework) are being built to use it; no release of either does yet.

## What you get

- Everyday `spawn`, `sleep`, `timeout` and channels, with nothing to set up.
- Work that ends with its owner: cancel a request's scope and its tasks stop.
- Room for tool calls that compute or block, away from the workers that answer the network.
- Limits you can set, so that a full server refuses work before accepting it.
- Tokio only if you ask for it; the default build does not contain it.
- No runtime backend named in your code.

## Quick start

You need Rust 1.94 or later.

```bash
git clone https://github.com/aussierobots/turul-rt
cd turul-rt
cargo run -p example-spawn-and-join
```

The panic it prints is part of the example.

## In your own project

The crates are not published, so depend on them by path:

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

For HTTP and server-sent events, which an MCP or A2A server needs, add [turul-http](https://github.com/aussierobots/turul-http); for JSON-RPC, [turul-rpc](https://github.com/aussierobots/turul-rpc).

## Tune for your MCP or A2A workload

Start with the defaults. When you have measured a reason to change, these are the places to look.

| Your server | What to try | Guide |
| --- | --- | --- |
| MCP tools or A2A skills that compute for milliseconds, beside status and cancel requests | mark the computing as `Cpu`, give it compute workers, try the `mixed-compute` profile | [Mixed compute](docs/workloads/mixed-compute.md) |
| Tools that call a database driver or SDK that blocks | `spawn_blocking` | [Calls that block](docs/workloads/mixed-compute.md#calls-that-block) |
| Progress notifications or task updates on open streams | the defaults, then `io-responsive` | [Streaming](docs/workloads/streaming.md) |
| Short requests, many of them | the defaults, then `io-responsive` | [I/O responsive](docs/workloads/io-responsive.md) |
| More requests than it can carry | limits on reserved work | [Overload](docs/workloads/overload.md) |
| Calls a client can cancel, or that end with a session or agent | a task scope for each | [Cancellation](docs/workloads/cancellation.md) |

A setting can be written in code or given when the program starts:

```rust
#[turul_rt::main(profile = "mixed-compute", compute_workers = 2)]
async fn main() {
    // Your server.
}
```

```bash
TURUL_RT_NATIVE_PROFILE=mixed-compute TURUL_RT_NATIVE_COMPUTE_WORKERS=2 ./my-server
```

Code wins over the environment, and the environment over the defaults. What you set beyond the defaults is experimental, and each guide says what it costs and what has been measured. Today your application says which work computes; having the MCP and A2A frameworks do that for you is planned.

## Where it runs

| Backend | Platforms | How it is chosen |
| --- | --- | --- |
| Native | Linux, macOS | the default |
| Tokio | Linux, macOS | enable the `tokio` feature, then set `TURUL_BACKEND=tokio` |
| WebAssembly | browsers and WASI preview 2 | build for that target |

Sockets are on Native and Tokio. [Choosing a backend](docs/backends.md) has the commands and the differences.

## Documentation

| To | Read |
| --- | --- |
| Tune for a workload | [Workload guides](docs/workloads/README.md) |
| See every setting, its variable and default | [Configuration reference](crates/turul-rt/README.md#configuration) |
| Run on Tokio or WebAssembly | [Choosing a backend](docs/backends.md) |
| Try the examples | [Examples](examples/README.md) |
| Write a library or a backend | [`turul-rt-core`](crates/turul-rt-core) |
| Understand how it fits together | [Architecture](docs/architecture.md) and [decision records](docs/adr/README.md) |
| See what was measured, planned and changed | [Documentation index](docs/README.md) and [changelog](CHANGELOG.md) |

## Status

**Research is parked** (2026-12-31). On synthetic MCP and A2A loads the native backend is well ahead of Tokio's defaults where computing and quick requests share a server, ahead of a tuned Tokio only in part, and behind it on some A2A traffic. The goal of beating a tuned Tokio is not met. Past what the processors can carry, computing needs to be marked and given workers of its own, or quick requests wait. The next step is to try the runtime in the two frameworks. Tests run on Linux and, for WebAssembly, under Wasmtime and a headless browser; Windows is untested.

## Contributing

Read [CLAUDE.md](CLAUDE.md) and run `scripts/verify.sh` before you push.

## Licence

MIT OR Apache-2.0
