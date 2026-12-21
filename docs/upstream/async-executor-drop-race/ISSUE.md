# Proposed issue for smol-rs/async-executor (not filed)

**Title:** A task woken while its executor is being dropped is never destroyed, and its `Task` never finishes

---

If another thread wakes a task at the moment the `Executor` is dropped, the task can be left alive for ever: its future is
never dropped, its `Task` never finishes, so anything awaiting it waits for ever, and the executor's state leaks.

This is not the use-after-free that #163 reported and 1.14.1 fixed, which was a regression in 1.14.0. The race here is
older and separate: 1.13.3 has the same `schedule` and `Drop`, and reproduces it.

## Versions

- 1.14.1 (current release): reproduces. `master` at `e67211b` has the same `src/lib.rs`.
- 1.13.3: reproduces.

Seen on aarch64 macOS with rustc 1.100.1.

## Reproduction

`Cargo.toml` needs only `async-executor = "=1.14.1"`; `src/main.rs` is beside this file. Each round parks one task, wakes
it on a second thread and drops the executor, varying the delay before the drop.

```text
$ cargo run --release
round 17: the future outlived its executor; Task::is_finished() = false
```

A release build failed within 20 rounds in each of 8 runs, and a debug build within 4,000 rounds in each of 3.

## Cause

`schedule` publishes the runnable and `Drop` drains the queue once:

```rust
move |runnable| {
    let result = state.queue.push(runnable);
    ...
}

// Drop
let mut active = state.active();
for w in active.drain() {
    w.wake();
}
drop(active);
while state.queue.pop().is_ok() {}
```

`Waker::wake` marks the task scheduled and then calls `schedule`. If the other thread is between the two when `Drop` runs,
`Drop`'s own wake does nothing, because the task is already scheduled, and the drain finds the queue empty. The push then
succeeds into a queue nobody will read. The queue owns the runnable, the task owns the schedule closure, and the closure
owns the state that owns the queue.

Sleeping for 1 ms just before the push, as a way to confirm this, leaves the failure within 20 rounds.

## Suggested fix

`fix.patch`: leave the wakers registered, and have `Drop` keep draining, the global queue and the local queues, until
`active` is empty. Each future removes its own waker as it is dropped, so an empty `active` means every future is gone.

- Every future is still dropped on the thread that drops the executor.
- `Drop` waits, yielding, for a waker on another thread that is between scheduling and pushing.

Closing the queue and dropping the runnable in `schedule` when the push fails is shorter but **not sound**: it would drop
a `LocalExecutor`'s `!Send` future on the waking thread.

Checked with the patch applied: the reproduction completes 10,000,000 rounds (three runs), also 3,000 rounds with the
1 ms sleep, and a variant that asserts each future is dropped on the dropping thread; the crate's own tests pass.
