# Examples

Each is a short program: `cargo run -p example-<name>` from the repository.

| Example | Shows |
| --- | --- |
| [`spawn-and-join`](spawn-and-join) | Results, panics and aborting a task |
| [`scope-cancellation`](scope-cancellation) | Tasks that end with their owner |
| [`token-trees`](token-trees) | Cancellation tokens and their children |
| [`timeouts-and-intervals`](timeouts-and-intervals) | Deadlines and repeated work |
| [`mpsc-pipeline`](mpsc-pipeline) | A bounded channel between tasks |
| [`paused-clock-test`](paused-clock-test) | Testing time without waiting, on the Tokio backend |
| [`native-scheduling`](native-scheduling) | Setting the native backend's workers and scheduling in code |
| [`workload-guides`](workload-guides) | A program configured from the environment, and the guides' code |
