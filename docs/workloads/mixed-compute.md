# Mixed compute

**Experimental.** For a server whose quick requests (status, cancellation, listing) run beside handlers that compute for milliseconds, as tool calls often do.

There are two separate things to set, and they can be used together or alone.

| | What it does | Needs the work marked `Cpu` |
| --- | --- | --- |
| The `mixed-compute` profile | the shared workers look at their sockets every few tens of microseconds of work | no |
| Compute workers | computing runs on threads of its own | yes |

## The profile

```rust
#[turul_rt::main(profile = "mixed-compute")]
async fn main() {
    // Your server.
}
```

```bash
TURUL_RT_NATIVE_PROFILE=mixed-compute cargo run -p example-workload-guides
```

It does not interrupt a computation: a handler that computes for 10 ms without awaiting still holds its worker for 10 ms. It shortens how long *other* work then waits.

## Compute workers

Compute workers run only tasks spawned as `Cpu`. The handler spawns the computation and awaits it; spawned on the request's scope, it is cancelled with the request.

```rust
use turul_rt::TaskClass;
use turul_rt::prelude::*;

#[turul_rt::main(worker_threads = 4, profile = "mixed-compute", compute_workers = 2)]
async fn main() -> Result<(), JoinError> {
    let request = RuntimeHandle::current().scope();
    let answer = request
        .task()
        .class(TaskClass::Cpu)
        .spawn(async { (1..=1_000u64).sum::<u64>() });
    assert_eq!(answer.await?, 500_500);
    Ok(())
}
```

In an HTTP handler the scope is the request's: see [turul-http](https://github.com/aussierobots/turul-http).

```bash
TURUL_RT_NATIVE_PROFILE=mixed-compute TURUL_RT_NATIVE_COMPUTE_WORKERS=1 cargo run -p example-workload-guides
```

**The cost is computing capacity.** Computing then has only those threads. In one measurement held to four processors, with more computing offered than they could do, two compute workers about halved the computing completed while short and control requests stayed quick ([compute separation](../../benchmarks/runtime-contract/traces/compute-separation/README.md)). Within capacity they gained nothing on the MCP-shaped load ([overload](../../benchmarks/runtime-contract/traces/overload/README.md)).

## Lending and control workers

- `compute_lending(n)` lets up to `n` idle shared workers run waiting computations while every compute worker is busy. It must be fewer than the shared workers.
- `control_workers(n)` starts workers that run only `Control` tasks, so that one can run while every other worker is held.

```rust
use turul_rt::Runtime;

fn main() -> std::io::Result<()> {
    let runtime = Runtime::builder()
        .worker_threads(4)
        .compute_workers(1)
        .compute_lending(2)
        .control_workers(1)
        .build()?;
    runtime.block_on(async {});
    Ok(())
}
```

```bash
TURUL_RT_NATIVE_CONTROL_WORKERS=1 cargo run -p example-workload-guides
```

Both are built and tested; what they are worth has not been established.

## What was measured

The profile's setting was confirmed over ten rounds on an MCP-shaped load. Against the best Tokio arrangement measured, control latency was ahead at the higher load and behind at the lower one, and it **did not qualify**. Past the rate the server can carry it did markedly worse than Tokio on the control requests of a few busy connections ([qualification](../../benchmarks/runtime-contract/traces/qualification/README.md), [busy connections](../../benchmarks/runtime-contract/traces/busy-connection-waits/README.md)).
