# turul-rt

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/turul/logo-dark.png">
  <img src="docs/assets/turul/logo-light.png" alt="Turul RT" width="600">
</picture>

[Project website](https://aussierobots.com.au/turul-rt.html) · [Turul family](https://aussierobots.com.au/turul.html)

[![CI](https://github.com/aussierobots/turul-rt/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/ci.yml?query=branch%3Amain)
[![Clippy](https://github.com/aussierobots/turul-rt/actions/workflows/clippy.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/clippy.yml?query=branch%3Amain)
[![Miri](https://github.com/aussierobots/turul-rt/actions/workflows/miri.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/miri.yml?query=branch%3Amain)
[![Loom](https://github.com/aussierobots/turul-rt/actions/workflows/loom.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/loom.yml?query=branch%3Amain)
[![Safe Rust](https://github.com/aussierobots/turul-rt/actions/workflows/safety.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/safety.yml?query=branch%3Amain)
[![Coverage](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fapi.github.com%2Frepos%2Faussierobots%2Fturul-rt%2Fcommits%2Fmain%2Fstatus&query=%24.statuses%5B0%5D.description&label=coverage)](https://github.com/aussierobots/turul-rt/actions/workflows/coverage.yml?query=branch%3Amain)
[![MSRV](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Faussierobots%2Fturul-rt%2Fmain%2FCargo.toml&query=%24.workspace.package.rust-version&label=MSRV)](Cargo.toml)
[![Licence](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Faussierobots%2Fturul-rt%2Fmain%2FCargo.toml&query=%24.workspace.package.license&label=licence)](#licence)
[![Development status: pre-release](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Faussierobots%2Fturul-rt%2Fmain%2FCargo.toml&query=%24.workspace.package.version&label=pre-release)](#status)

**A high-performance, safe Rust async runtime, purpose-built for MCP servers and A2A agents.**

An agent answers quick status and cancel requests while tool calls run long and streams stay open. turul-rt is made for that mix: work can belong to the request that asked for it and stop with it, heavy work can be kept away from the threads that answer the network, and a busy server can refuse work before taking it on. It starts with sensible defaults, tunes to your workload, and your task code also runs in a browser and on WASI.

*Pre-release 0.0.1, for research and development: not on crates.io and not yet ready for production.*

```mermaid
flowchart TB
    subgraph apps["Your application"]
        direction LR
        mcp(["MCP server"]) ~~~ a2a(["A2A agent"]) ~~~ services(["Services and tools"])
    end

    subgraph rt["turul-rt"]
        direction LR
        structure["Structured concurrency<br/>and cancellation"] ~~~ everyday["Tasks, timeouts<br/>and channels"] ~~~ resources["Resource limits"]
        isolation["Workload isolation ★"] ~~~ scheduling["Configurable scheduling ★"]
    end

    subgraph runs["Where it runs"]
        direction LR
        native["Turul Native<br/>Linux and macOS"] ~~~ browser["Browser<br/>WebAssembly"] ~~~ wasi["WASI preview 2<br/>WebAssembly"]
    end

    apps ==> rt ==> runs

    classDef app fill:#0969da,stroke:#0a3069,color:#ffffff
    classDef feature fill:#6639ba,stroke:#3e1f79,color:#ffffff
    classDef nativeOnly fill:#9a6700,stroke:#4d2d00,color:#ffffff
    classDef target fill:#1a7f37,stroke:#044f1e,color:#ffffff
    class mcp,a2a,services app
    class structure,everyday,resources feature
    class isolation,scheduling nativeOnly
    class native,browser,wasi target
    style apps fill:transparent,stroke:#8c959f
    style rt fill:transparent,stroke:#8c959f
    style runs fill:transparent,stroke:#8c959f
```

<sub>★ Turul Native only. In a browser and on WASI the host's event loop runs your tasks, with no TCP sockets or blocking threads.</sub>

## A first program

```rust
use turul_rt::prelude::*;

/// Stands for a tool that waits on something slow.
async fn forecast(city: &str) -> String {
    sleep(Duration::from_millis(100)).await;
    format!("{city}: sunny")
}

#[turul_rt::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Run calls side by side.
    let sydney = spawn(forecast("Sydney"));
    let perth = spawn(forecast("Perth"));
    println!("{} and {}", sydney.await?, perth.await?);

    // Give a call a time limit. When it passes, the call is dropped.
    let hobart = timeout(Duration::from_secs(5), forecast("Hobart")).await?;
    println!("{hobart}");

    // Let a request own its work. When the request ends, so do its tasks.
    let request = RuntimeHandle::current().scope();
    let darwin = request.spawn(forecast("Darwin"));
    drop(request);
    assert!(darwin.await.is_err(), "cancelled with its request");

    Ok(())
}
```

That is the whole setup: `#[turul_rt::main]` starts a worker for each processor.

## Why turul-rt

- **Familiar from the first line.** `spawn`, `sleep`, `timeout` and channels, from one `use`.
- **Cancellation follows the request.** Spawn on a scope; when the request ends or the client cancels, its tasks are cancelled at their next await.
- **Heavy work stays out of the way.** Give computing tool calls workers of their own, and blocking calls their own threads. ★
- **A full server says so.** Cap reserved work, and turn the next request away before accepting it.
- **Tune without rewriting.** Change workers and scheduling in code or with an environment variable. ★
- **Portable.** The same task, time and cancellation code builds for a browser and for WASI.
- **Safe Rust.** These crates forbid `unsafe`; dependencies that use it are [listed](docs/plans/unsafe-audit.tsv).

## Get started

You need Rust 1.94 or later.

```bash
git clone https://github.com/aussierobots/turul-rt
cd turul-rt
cargo run -p example-spawn-and-join
```

The panic it prints is part of the example. The crates are not published yet, so your own project depends on a clone by path:

```toml
[dependencies]
turul-rt = { path = "../turul-rt/crates/turul-rt" }
```

An MCP or A2A server also needs HTTP and server-sent events, from [turul-http](https://github.com/aussierobots/turul-http), and often JSON-RPC, from [turul-rpc](https://github.com/aussierobots/turul-rpc).

## Tune for your workload

Start with the defaults, and change them when your own measurements give a reason.

| Your server | Guide |
| --- | --- |
| Has tools or skills that compute, beside status and cancel requests | [Mixed compute](docs/workloads/mixed-compute.md) |
| Calls a database driver or SDK that blocks | [Calls that block](docs/workloads/mixed-compute.md#calls-that-block) |
| Sends progress or task updates on open streams | [Streaming](docs/workloads/streaming.md) |
| Answers many short requests | [I/O responsive](docs/workloads/io-responsive.md) |
| Can be offered more than it can carry | [Overload](docs/workloads/overload.md) |
| Stops work when a client cancels or a session ends | [Cancellation](docs/workloads/cancellation.md) |

Settings beyond the defaults are experimental, and the guides say what they cost. Today your application marks which work computes.

## Where it runs

Turul Native is the default on Linux and macOS. Tokio is available there as an opt-in backend; the default build does not contain it. For a browser or WASI, build for that target. [Choosing a backend](docs/backends.md) has the commands and the differences.

## Documentation

| To | Read |
| --- | --- |
| Tune for a workload | [Workload guides](docs/workloads/README.md) |
| See every setting, its variable and default | [Configuration reference](crates/turul-rt/README.md#configuration) |
| Choose a backend | [Backends](docs/backends.md) |
| Try more examples | [Examples](examples/README.md) |
| Write a library or a backend | [`turul-rt-core`](crates/turul-rt-core) |
| Understand how it fits together | [Architecture](docs/architecture.md) and [decision records](docs/adr/README.md) |
| See what was measured, planned and changed | [Performance](docs/performance.md), [documentation index](docs/README.md) and [changelog](CHANGELOG.md) |

## Status

Research and development. Performance research is parked, and [what has and has not been shown](docs/performance.md) is written down. Next comes integration with [turul-a2a](https://github.com/aussierobots/turul-a2a) and [turul-mcp-framework](https://github.com/aussierobots/turul-mcp-framework); no release of either uses turul-rt yet. CI tests Linux, and WebAssembly under Wasmtime and a headless browser. Windows is untested.

## Contributing

Read [CLAUDE.md](CLAUDE.md) and run `scripts/verify.sh` before you push.

## Brand artwork

[Turul logos and icons](docs/assets/turul/README.md) are © 2026 Toast Technology Pty Ltd.
All rights reserved. The software licences exclude the [brand artwork](docs/assets/turul/ARTWORK-NOTICE.md).

## Licence

MIT OR Apache-2.0
