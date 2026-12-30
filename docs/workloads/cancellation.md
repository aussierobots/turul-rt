# Cancellation

Work has an owner, and ends with it.

| Work that belongs to | Own it with | It ends when |
| --- | --- | --- |
| one request | the request's scope, from [turul-http](https://github.com/aussierobots/turul-http) | the request does |
| an agent or session | a `TaskScope` that the object holds | the scope is cancelled or dropped |
| nothing (background) | `RuntimeHandle::spawn` | it finishes, is aborted, or the runtime shuts down |
| a process that must survive restarts (durable) | **not built** | |

```rust
use turul_rt::prelude::*;

#[turul_rt::main]
async fn main() {
    let agent = RuntimeHandle::current().scope();
    let request = agent.child();
    // Two calls that outlast the example.
    let of_request = request.spawn(sleep(Duration::from_secs(60)));
    let of_agent = agent.spawn(sleep(Duration::from_secs(60)));

    // The request ends: its work ends, the agent's goes on.
    drop(request);
    assert!(matches!(of_request.await, Err(JoinError::Cancelled)));
    assert!(!of_agent.is_finished());

    agent.cancel();
    assert!(matches!(of_agent.await, Err(JoinError::Cancelled)));
}
```

`CancellationToken` does the same without owning tasks, with `child_token()`, `cancel()` and `cancelled().await`. `timeout(duration, future)` gives up on work that takes too long.

## Cancellation does not stop a computation

A cancelled task is stopped the next time it would run: at an await. One that computes without awaiting runs on, and one waiting for a compute worker is dropped when a worker reaches it. `TaskClass::Blocking` changes nothing here. The same holds for a [blocking job](mixed-compute.md#calls-that-block): one still waiting is discarded when it is aborted or its scope is cancelled, and one that has started runs to its end, its handle reporting what it did. A computation that must stop early has to look:

Do not block a worker waiting for another task, with `block_on` of your own or a blocking channel: the worker runs nothing else meanwhile, and on Turul Native dropping the runtime then never returns. Await the task.

```rust
use turul_rt::ScopeHandle;
use turul_rt::prelude::*;

/// Counts up to `most`, stopping early if the scope it works for is cancelled.
fn compute(owner: &ScopeHandle, most: u64) -> u64 {
    let mut done = 0;
    while done < most && !owner.is_cancelled() {
        done += 1;
    }
    done
}

#[turul_rt::main]
async fn main() {
    let scope = RuntimeHandle::current().scope();
    let owner = scope.handle();
    assert_eq!(compute(&owner, 1_000), 1_000);
    scope.cancel();
    assert_eq!(compute(&owner, 1_000), 0);
}
```

## Keeping cancellation quick

Cancelling is only as quick as the worker that has to run the cancelled task or the request that cancels it. With long computations on the shared workers, see [mixed compute](mixed-compute.md); past capacity, see [overload](overload.md), where native is behind Tokio.

```bash
TURUL_RT_NATIVE_PROFILE=mixed-compute cargo run -p example-workload-guides
```

The HTTP side of this guide: [turul-http, cancellation](https://github.com/aussierobots/turul-http/blob/main/docs/workloads/cancellation.md).
