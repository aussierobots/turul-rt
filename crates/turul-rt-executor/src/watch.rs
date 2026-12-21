//! The watch that lets a worker queue a task for itself without waking anyone. While one idle worker watches, waking
//! itself on a timer, a lone task waits for the worker that queued it; if that worker is held in one poll, the watcher
//! runs the task. The watcher stops its timer when nothing is queued and nothing has run since it last looked.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use crate::sync::{AtomicBool, Ordering, fence};

/// A future that completes after the time it was made with.
pub(crate) type Sleep = Pin<Box<dyn Future<Output = ()> + Send>>;

/// How many tasks a worker has taken, on cache lines of its own.
#[derive(Default)]
#[repr(align(128))]
struct Taken(std::sync::atomic::AtomicUsize);

pub(crate) struct Watch {
    period: Duration,
    timer: Box<dyn Fn(Duration) -> Sleep + Send + Sync>,
    /// True while a worker watches.
    watched: AtomicBool,
    taken: Box<[Taken]>,
}

/// What the watching worker holds: its timer, and how many tasks each worker had taken when it last looked.
pub(crate) struct Watcher {
    timer: Sleep,
    seen: Box<[usize]>,
}

/// What a watcher found when its time was up.
pub(crate) enum Look {
    /// The time is not up.
    NotYet,
    /// Workers are taking tasks: the watch goes on.
    Wait,
    /// This worker has a task waiting and has taken none since the last look.
    Held(usize),
    /// Nothing is queued and nothing was taken: there is nothing to watch.
    Quiet,
}

impl Watch {
    pub(crate) fn new(
        workers: usize,
        period: Duration,
        timer: impl Fn(Duration) -> Sleep + Send + Sync + 'static,
    ) -> Self {
        Self {
            period,
            timer: Box::new(timer),
            watched: AtomicBool::new(false),
            taken: (0..workers).map(|_| Taken::default()).collect(),
        }
    }

    /// Records that worker `worker`, the only one that calls this with its index, has taken a task.
    pub(crate) fn took(&self, worker: usize) {
        let taken = &self.taken[worker].0;
        taken.store(
            taken.load(Ordering::Relaxed).wrapping_add(1),
            Ordering::Relaxed,
        );
    }

    fn taken(&self, worker: usize) -> usize {
        self.taken[worker].0.load(Ordering::Relaxed)
    }

    pub(crate) fn is_watched(&self) -> bool {
        self.watched.load(Ordering::Acquire)
    }

    /// Whether nobody watches a task that the caller has just queued, so that a worker must be woken for it.
    pub(crate) fn unwatched_after_a_push(&self) -> bool {
        // The queue write, then this read; `release` writes and then reads the queues. A full fence on each side makes
        // one of them see the other's write.
        fence(Ordering::SeqCst);
        !self.is_watched()
    }

    /// Makes the calling worker the watcher, if no worker is. Its timer is polled, so that `cx` is woken in time.
    pub(crate) fn claim(&self, cx: &mut Context<'_>) -> Option<Watcher> {
        // A single worker has no other to watch over.
        if self.taken.len() < 2 {
            return None;
        }
        self.watched
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        let seen = (0..self.taken.len())
            .map(|worker| self.taken(worker))
            .collect();
        let mut watcher = Watcher {
            timer: (self.timer)(self.period),
            seen,
        };
        self.arm(&mut watcher, cx);
        Some(watcher)
    }

    /// Ends the watch. The caller looks at the queues next, and wakes a worker if anything waits in one.
    pub(crate) fn release(&self) {
        self.watched.store(false, Ordering::Release);
        fence(Ordering::SeqCst);
    }

    /// Polls a new timer, so that `cx` is woken when its time is up. One that is up already is replaced, and `cx` woken
    /// at once for the next look to poll the replacement.
    fn arm(&self, watcher: &mut Watcher, cx: &mut Context<'_>) {
        if watcher.timer.as_mut().poll(cx).is_ready() {
            watcher.timer = (self.timer)(self.period);
            cx.waker().wake_by_ref();
        }
    }

    /// Looks, if the watcher's time is up, for a worker held in one poll with a task waiting; `waiting` says whether a
    /// worker has one. `own` is the watcher's index.
    pub(crate) fn look(
        &self,
        watcher: &mut Watcher,
        own: usize,
        waiting: impl Fn(usize) -> bool,
        cx: &mut Context<'_>,
    ) -> Look {
        if watcher.timer.as_mut().poll(cx) == Poll::Pending {
            return Look::NotYet;
        }
        let mut held = None;
        let mut quiet = true;
        for worker in (0..self.taken.len()).filter(|worker| *worker != own) {
            let taken = self.taken(worker);
            let has_waiting = waiting(worker);
            if has_waiting && taken == watcher.seen[worker] {
                held = held.or(Some(worker));
            }
            quiet &= !has_waiting && taken == watcher.seen[worker];
            watcher.seen[worker] = taken;
        }
        if quiet {
            return Look::Quiet;
        }
        watcher.timer = (self.timer)(self.period);
        self.arm(watcher, cx);
        held.map_or(Look::Wait, Look::Held)
    }
}

#[cfg(all(test, loom))]
mod model {
    use concurrent_queue::ConcurrentQueue;
    use loom::sync::Arc;
    use loom::sync::atomic::{AtomicBool, Ordering};
    use loom::thread;

    use super::Watch;

    /// A worker queues a task while the watcher ends its watch: the one that queues sees that nobody watches, or the
    /// one that ends the watch sees the task, so somebody wakes a worker for it. The model covers these two ends only;
    /// taking up a watch, looking and the sleepers are covered by the fairness tests.
    #[test]
    fn a_task_queued_as_the_watch_ends_is_seen() {
        loom::model(|| {
            let watch = Arc::new(Watch::new(2, std::time::Duration::ZERO, |_| {
                Box::pin(std::future::pending())
            }));
            watch.watched.store(true, Ordering::Release);
            let queue = Arc::new(ConcurrentQueue::unbounded());
            let woken = Arc::new(AtomicBool::new(false));
            let pusher = {
                let (watch, queue, woken) = (watch.clone(), queue.clone(), woken.clone());
                thread::spawn(move || {
                    queue.push(()).expect("open");
                    if watch.unwatched_after_a_push() {
                        woken.store(true, Ordering::SeqCst);
                    }
                })
            };
            watch.release();
            if !queue.is_empty() {
                woken.store(true, Ordering::SeqCst);
            }
            pusher.join().expect("joined");
            assert!(woken.load(Ordering::SeqCst), "the task waits unseen");
        });
    }
}
