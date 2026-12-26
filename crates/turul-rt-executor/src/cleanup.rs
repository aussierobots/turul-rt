//! Destroys the tasks that a schedule function finds the queues closed for. It may be running under a lock of whoever
//! woke the task, and destroying a task runs destructors that may take that lock, so it is done on another thread.
//!
//! No thread of an executor outlives its shutdown, so one is started when there is something to destroy and ends when
//! there is nothing left. There is at most one in the process at a time.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use async_task::Runnable;

use crate::Core;
use crate::sync::{Mutex, lock};

struct Orphans {
    waiting: VecDeque<(Arc<Core>, Runnable)>,
    /// A thread is destroying what waits, or is about to.
    running: bool,
}

impl Orphans {
    const fn none() -> Self {
        Self {
            waiting: VecDeque::new(),
            running: false,
        }
    }
}

#[cfg(not(loom))]
static ORPHANS: Mutex<Orphans> = Mutex::new(Orphans::none());
#[cfg(loom)]
loom::lazy_static! {
    static ref ORPHANS: Mutex<Orphans> = Mutex::new(Orphans::none());
    static ref STARTED: Mutex<Vec<loom::thread::JoinHandle<()>>> = Mutex::new(Vec::new());
}

/// Leaves `runnable` to be destroyed. If no thread can be started it waits for the next task left here.
pub(crate) fn leave(core: Arc<Core>, runnable: Runnable) {
    let mut orphans = lock(&ORPHANS);
    orphans.waiting.push_back((core, runnable));
    if !orphans.running {
        orphans.running = start();
    }
}

fn destroy_those_waiting() {
    loop {
        let next = {
            let mut orphans = lock(&ORPHANS);
            let next = orphans.waiting.pop_front();
            orphans.running = next.is_some();
            next
        };
        let Some((core, runnable)) = next else {
            return;
        };
        // A panic in the discard function that ended the thread would leave those behind it waiting.
        let _ = catch_unwind(AssertUnwindSafe(|| core.discard(runnable)));
    }
}

/// Starts the thread, and says whether it did.
#[cfg(not(loom))]
fn start() -> bool {
    #[cfg(test)]
    if tests::REFUSED.with(std::cell::Cell::get) {
        return false;
    }
    std::thread::Builder::new()
        .name("turul-rt-cleanup".into())
        .spawn(destroy_those_waiting)
        .is_ok()
}

#[cfg(loom)]
fn start() -> bool {
    lock(&STARTED).push(loom::thread::spawn(destroy_those_waiting));
    true
}

/// Waits for the threads started so far, which a model does before it ends.
#[cfg(all(test, loom))]
pub(crate) fn join() {
    loop {
        let started = lock(&STARTED).pop();
        let Some(thread) = started else { return };
        thread.join().expect("the cleanup panicked");
    }
}

#[cfg(all(test, not(loom)))]
pub(crate) mod tests {
    use std::cell::Cell;

    thread_local! {
        /// Set to have this thread find that no thread can be started.
        pub(crate) static REFUSED: Cell<bool> = const { Cell::new(false) };
    }
}
