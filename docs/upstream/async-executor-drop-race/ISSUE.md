# Filed as https://github.com/smol-rs/async-executor/issues/167

Filed on 2026-12-23, without a pull request. The title and everything after the rule are the text as filed.

**Title:** A task woken while its executor is being dropped is never destroyed, and its `Task` never finishes

---

If another thread wakes a task while the `Executor` is being dropped, the task can be left queued for ever: its future is
never dropped, its `Task` never finishes, so anything awaiting it waits for ever, and the executor's state is never
freed.

This is not #163, the use-after-free that 1.14.0 introduced and 1.14.1 fixed. 1.13.3, from before that change, reproduces
this too.

**Versions:** 1.14.1 (current release) and `master` at `e67211b`, which has the same `src/lib.rs`; 1.13.3. Seen on
aarch64 macOS with rustc 1.100.1; not tried on other platforms.

### Reproduction

```toml
[package]
name = "async-executor-drop-race"
version = "0.0.0"
edition = "2024"

[dependencies]
async-executor = "=1.14.1"
```

<details><summary><code>src/main.rs</code></summary>

```rust
//! A task woken by another thread while its `Executor` is being dropped is never destroyed: its future is not dropped
//! and its `Task` never finishes.
//!
//! Each round parks one task, then wakes it on a second thread while this one drops the executor. The number of spins
//! before the drop varies from round to round so that the two meet at different points. The program fails at the first
//! round in which the future outlives its executor.

#![forbid(unsafe_code)]

use std::future::poll_fn;
use std::hint::spin_loop;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};
use std::thread;

use async_executor::Executor;

/// Rounds to try unless the first argument says otherwise.
const ROUNDS: usize = 10_000_000;

/// Records that the future holding it has been dropped.
struct Guard(Arc<AtomicBool>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.store(true, SeqCst);
    }
}

fn main() -> ExitCode {
    let rounds = std::env::args()
        .nth(1)
        .map_or(ROUNDS, |a| a.parse().expect("a number of rounds"));
    // The second thread wakes what it is handed, as a reactor or a blocking pool would.
    let handed: Arc<Mutex<Option<Waker>>> = Arc::default();
    let (asked, answered) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    {
        let (handed, asked, answered) = (handed.clone(), asked.clone(), answered.clone());
        thread::spawn(move || {
            for round in 1.. {
                while asked.load(SeqCst) < round {
                    spin_loop();
                }
                handed.lock().unwrap().take().expect("a waker").wake();
                answered.store(round, SeqCst);
            }
        });
    }

    for round in 1..=rounds {
        let executor = Executor::new();
        let dropped = Arc::new(AtomicBool::new(false));
        let guard = Guard(dropped.clone());
        let parked = handed.clone();
        let task = executor.spawn(poll_fn(move |cx| {
            let _held = &guard;
            *parked.lock().unwrap() = Some(cx.waker().clone());
            Poll::<()>::Pending
        }));
        assert!(executor.try_tick(), "the task is polled once");

        asked.store(round, SeqCst);
        for _ in 0..round % 64 {
            spin_loop();
        }
        drop(executor);
        while answered.load(SeqCst) < round {
            spin_loop();
        }

        if !dropped.load(SeqCst) {
            println!(
                "round {round}: the future outlived its executor; Task::is_finished() = {}",
                task.is_finished()
            );
            return ExitCode::FAILURE;
        }
    }
    println!("{rounds} rounds: every future was dropped with its executor");
    ExitCode::SUCCESS
}
```

</details>

```text
$ cargo run --release
round 16: the future outlived its executor; Task::is_finished() = false
```

A release build failed within 20 rounds in 15 of 16 runs (the other took 5,321). A debug build failed in all 6 runs, after
2 to 8,948 rounds.
1.13.3 failed after 45 rounds.

### Cause

`schedule` publishes the runnable, and `Drop` drains the queue once:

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

`Waker::wake` marks the task scheduled and then calls `schedule`. If the waking thread is between the two when `Drop`
runs, `Drop`'s own wake does nothing, because the task is already scheduled, and the drain finds the queue empty. The
push then succeeds into a queue that nothing will read. Cancelling or dropping the `Task` on another thread takes the
same two steps, so from reading the code it should race in the same way. The queue owns the runnable, the task owns its schedule closure,
and the closure owns the state that owns the queue, so none of it is freed. Sleeping for 1 ms just before the push makes
it fail the same way.

The safety comment in `spawn_inner` relies on every runnable being dropped with the executor, so that none outlives
`'a`. Here one is never dropped, so `spawn_unchecked`'s documented precondition, that borrowed variables outlive the
`Runnable`, is not met for a non-`'static` future. I have not observed a memory-safety violation and am not claiming one: as far as I can
see, the stranded runnable is never run or dropped afterwards, because it keeps its own queue alive.

### A possible fix (experimental)

A starting point for discussion, not a finished proposal. `Drop` leaves the wakers registered and drains the queues until
`active` is empty; each future removes its own waker as it is dropped. Only `Drop` behaves differently.

<details><summary>diff against <code>master</code></summary>

```diff
diff --git a/src/lib.rs b/src/lib.rs
index 3cf078f..973c72d 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -268,10 +268,10 @@ impl<'a> Executor<'a> {
         // dropped on the origin thread.
         //
         // `future` is not `'static`, but we make sure that the `Runnable` does
-        // not outlive `'a`. When the executor is dropped, the `active` field is
-        // drained and all of the `Waker`s are woken. Then, the queue inside of
-        // the `Executor` is drained of all of its runnables. This ensures that
-        // runnables are dropped and this precondition is satisfied.
+        // not outlive `'a`. When the executor is dropped, all of the `Waker`s in
+        // the `active` field are woken. Then the queues inside of the `Executor`
+        // are drained of their runnables until `active` is empty, which is once
+        // every future has been dropped. This satisfies the precondition.
         //
         // `self.schedule()` is `Send`, `Sync` and `'static`, as checked below.
         // Therefore we do not need to worry about what is done with the
@@ -420,13 +420,31 @@ impl Drop for Executor<'_> {
         // via Arc::into_raw in state_ptr.
         let state = unsafe { Arc::from_raw(ptr) };
 
-        let mut active = state.active();
-        for w in active.drain() {
-            w.wake();
+        // The wakers stay registered: each one is removed when its future is dropped.
+        for (_, w) in state.active().iter() {
+            w.wake_by_ref();
         }
-        drop(active);
 
-        while state.queue.pop().is_ok() {}
+        // A waker on another thread may have scheduled a task and not yet pushed it, so one pass over the queues can
+        // miss it. Drain until every future is gone. Futures are only ever dropped here, on this thread, which
+        // `LocalExecutor` relies on.
+        loop {
+            while state.queue.pop().is_ok() {}
+            // Only a `run` future that was leaked still has a local queue here. The list is copied so that no lock is
+            // held while a future is dropped.
+            let locals = state
+                .local_queues
+                .read()
+                .unwrap_or_else(PoisonError::into_inner)
+                .clone();
+            for local in locals {
+                while local.pop().is_ok() {}
+            }
+            if state.active().is_empty() {
+                break;
+            }
+            std::thread::yield_now();
+        }
     }
 }
 
```

</details>

What it has to get right, and what it costs:

- **Progress.** `Drop` now waits, yielding, for a thread that has marked a task scheduled and not yet pushed it. No user
  code runs between those two points, so the wait ends when that thread next runs. Under strict real-time priorities a
  yield loop can starve the very thread it waits for; a blocking handshake would avoid that, at the price of a check in
  `schedule`.
- A runnable the loop cannot reach would now hang `Drop` where today it leaks. Runnables are only ever in the global
  queue or a local queue, and the loop drains both. A local queue is still there at drop only if a `run` future was
  leaked, and without draining it such a program would never return from `Drop`.
- **Re-entrancy.** Futures are dropped by the loop, on the dropping thread, with no executor lock held. A destructor may
  wake or cancel other tasks of the same executor: the loop picks them up, and a destroyed task cannot be scheduled
  again, so it ends. A destructor that blocks until another task of the same executor has been destroyed deadlocks, as
  it does today. As today, `Drop` wakes the tasks while holding `active`.
- **`LocalExecutor` thread affinity.** Its futures are `!Send`, and so is the executor, so it is dropped on the thread
  that spawned them. Only `Drop` pops runnables; a waking thread only pushes.
- **Why not just close the queue?** Letting `schedule` drop the runnable when the push fails is shorter but not sound for
  either executor. The waking thread would drop the future, possibly after `Drop` has returned and `'a` has ended, so its
  borrows may dangle. With `LocalExecutor` the future may also be `!Send`.

### What was checked with the patch

On the same machine: the reproduction completes 10,000,000 rounds (three runs), and 3,000 rounds with the 1 ms sleep; a
`LocalExecutor` future woken from another thread as its executor drops is dropped on its own thread (100,000 rounds);
destructors that wake and cancel other tasks, and a leaked `run` future, do not stop `Drop` returning; the crate's own
tests pass. Not checked: loom, Miri, other platforms.
