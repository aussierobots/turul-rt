# Architecture

Two repositories. An arrow reads "depends on"; a dashed arrow is an optional dependency behind a feature.

```mermaid
flowchart TD
    app[Application] --> rt
    app --> http
    lib["Libraries: A2A, MCP<br/>(planned; on Tokio today)"] -.-> core
    lib -.-> http

    subgraph turul-rt
        rt["turul-rt<br/>facade: builder, selection, macros"]
        macros[turul-rt-macros]
        core["turul-rt-core<br/>contract: handles, tasks, scopes,<br/>cancellation, time, socket traits"]
        native["turul-rt-native<br/>workers, reactor, sockets"]
        tokio["turul-rt-tokio"]
        exec["turul-rt-executor<br/>first-party schedulers"]
        wasm["turul-rt-wasm<br/>browser and WASI"]
    end

    subgraph turul-http
        http["turul-http<br/>handler, client, hyper adapter"]
        sse[turul-sse]
    end

    rt --> core
    rt --> macros
    rt -. native .-> native
    rt -. tokio .-> tokio
    rt -- wasm32 --> wasm
    native --> core
    tokio --> core
    wasm --> core
    native --> exec
    core -. executor .-> exec
    native --> aio[(async-io)]
    native --> mio[(mio)]
    wasm --> host[(js-sys, wstd)]
    native --> ae[(async-executor)]
    core -. reference-executor .-> ae
    tokio --> tk[(tokio)]
    http --> core
    http -. hyper .-> hyper[(hyper)]
    sse -. stream .-> http
    sse -. stream .-> core
```

The two dashed arrows from `turul-rt-core` to scheduler crates let a backend's executor allocate the task record; they are debt to settle before 1.0 (ADR-002, ADR-009).

## One request on the native backend

```mermaid
sequenceDiagram
    participant K as Kernel
    participant R as Reactor (mio or async-io), driven by a worker
    participant S as Scheduler queues
    participant W as Worker
    participant H as Connection task (turul-http, hyper)
    K->>R: socket readable
    R->>S: wake the task
    Note over R,S: default: the driving worker's queue, and another worker woken for what waits beyond one<br/>reactor driver: shared queue, another worker woken
    S->>W: take the task
    W->>H: poll
    H->>K: read, handle, write
    H->>R: wait for the next request (async-io re-arms its poller; mio is edge-triggered)
```

With worker threads on Unix the development default, `mio-few`, uses a `mio` reactor that the workers drive themselves for sockets; timers stay on `async-io` (ADR-009 D7, D10).

The decisions behind the layout are [ADR-013](adr/ADR-013-runtime-facade-and-bootstrap.md) (facade and contract), [ADR-006](adr/ADR-006-native-reference-backend.md) (native backend) and [ADR-009](adr/ADR-009-executor-scheduling-policy.md) (scheduling).
