# turul-rt-native

Turul Native: a backend for `turul-rt-core` with no Tokio in its dependency tree, on `async-executor` and `async-io`.

An application gets it from `turul-rt`, where it is the default. How its tasks are scheduled can be configured (`turul_rt::native::Options`); every setting has a default and all are experimental.

Known fault: the `reference` scheduler, which runs only when it is named, can leave a task unfinished if another thread wakes it while the runtime shuts down ([smol-rs/async-executor#167](https://github.com/smol-rs/async-executor/issues/167)).

Part of [turul-rt](https://github.com/aussierobots/turul-rt/blob/main/README.md). Design: [ADR-006](https://github.com/aussierobots/turul-rt/blob/main/docs/adr/ADR-006-native-reference-backend.md). Pre-release; not published (`publish = false`).
