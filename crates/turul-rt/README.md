# turul-rt

The runtime an application starts and uses. It re-exports the contract (`turul-rt-core`), and adds `Runtime::builder()`, `#[turul_rt::main]`, sockets and the choice among backends.

```rust
use turul_rt::net::TcpListener;
use turul_rt::prelude::*;

#[turul_rt::main(worker_threads = 4)]
async fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await?;
    println!("listening on {}", listener.local_addr()?);
    RuntimeHandle::current().spawn(async {}).await.ok();
    Ok(())
}
```

Features make backends available (`native`, on by default, and `tokio`); they add to one another and choose nothing. A runtime runs on the backend the builder or the attribute names, else the one `TURUL_BACKEND` names, else Turul Native; a backend that is not in the build is an error, and none stands in for it.

Libraries and backends depend on `turul-rt-core`, not on this crate.

Part of [turul-rt](https://github.com/aussierobots/turul-rt/blob/main/README.md). Design: [ADR-013](https://github.com/aussierobots/turul-rt/blob/main/docs/adr/ADR-013-runtime-facade-and-bootstrap.md). Pre-release; not published (`publish = false`).
