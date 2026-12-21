//! How idle workers sleep and are woken for queued work.
//!
//! A worker that finds nothing to run records its waker here and returns `Pending`. A task queued afterwards wakes one of
//! them. The common case, where no worker sleeps or one has already been woken and has not yet looked for work, takes no lock:
//! a queued task finds the `woken` flag set and does nothing more.

use std::task::Waker;

use crate::sync::{AtomicBool, Mutex, MutexGuard, Ordering, fence, lock};

/// The workers that have nothing to run, each waiting to be woken by a task being queued.
#[derive(Default)]
struct Sleepers {
    /// How many workers sleep, woken or not.
    count: usize,
    /// The workers that sleep and have not been woken, by id. A sleeping worker that is not here has been woken.
    wakers: Vec<(usize, Waker)>,
    free_ids: Vec<usize>,
}

impl Sleepers {
    fn insert(&mut self, waker: &Waker) -> usize {
        let id = self.free_ids.pop().unwrap_or(self.count + 1);
        self.count += 1;
        self.wakers.push((id, waker.clone()));
        id
    }

    /// Records a new waker for a worker that sleeps. False if it was woken meanwhile, so it must look for work.
    fn update(&mut self, id: usize, waker: &Waker) -> bool {
        if let Some(entry) = self.wakers.iter_mut().find(|entry| entry.0 == id) {
            entry.1.clone_from(waker);
            return true;
        }
        self.wakers.push((id, waker.clone()));
        false
    }

    /// Removes a worker. True if it had been woken.
    fn remove(&mut self, id: usize) -> bool {
        self.count -= 1;
        self.free_ids.push(id);
        match self.wakers.iter().rposition(|entry| entry.0 == id) {
            Some(at) => {
                self.wakers.remove(at);
                false
            }
            None => true,
        }
    }

    /// True if no worker sleeps or one has been woken and not yet looked for work.
    fn is_woken(&self) -> bool {
        self.count == 0 || self.count > self.wakers.len()
    }

    /// Takes the waker of one sleeping worker, unless one has been woken and has not yet resumed.
    fn wake_one(&mut self) -> Option<Waker> {
        if self.wakers.len() == self.count {
            self.wakers.pop().map(|entry| entry.1)
        } else {
            None
        }
    }
}

/// The sleeping workers and the flag that lets a queued task skip the lock.
#[derive(Default)]
pub(crate) struct Idle {
    sleepers: Mutex<Sleepers>,
    /// True while a worker has been woken and has not yet looked for work, or no worker sleeps: a queued task then
    /// needs no wake-up and no lock is taken.
    woken: AtomicBool,
}

impl Idle {
    fn lock(&self) -> MutexGuard<'_, Sleepers> {
        lock(&self.sleepers)
    }

    /// Wakes one sleeping worker to take a task that was queued, if none has been woken already.
    ///
    /// The caller has just queued the task. A worker that is going to sleep writes `woken` and then looks at the queue; this
    /// reads `woken` after the queue write. A full fence on each side makes one of them see the other's write, so a task is
    /// never queued unseen while the only worker that could take it parks. The model in this file fails without the fence
    /// here; it cannot show that the one in `sleep` is needed, because loom does not move a load ahead of an earlier store.
    pub(crate) fn wake_one(&self) {
        fence(Ordering::SeqCst);
        if self
            .woken
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let waker = self.lock().wake_one();
            if let Some(waker) = waker {
                waker.wake();
            }
        }
    }

    /// Wakes every sleeping worker, for shutdown.
    pub(crate) fn wake_all(&self) {
        let sleeping: Vec<Waker> = self.lock().wakers.drain(..).map(|entry| entry.1).collect();
        for waker in sleeping {
            waker.wake();
        }
    }

    /// Records that a worker has nothing to run; `slot` is its id among the sleepers, or zero while it is awake. True if it
    /// must look for work again: it has only just registered, or it was woken since.
    pub(crate) fn sleep(&self, slot: &mut usize, waker: &Waker) -> bool {
        let mut sleepers = self.lock();
        let moved = if *slot == 0 {
            *slot = sleepers.insert(waker);
            true
        } else {
            !sleepers.update(*slot, waker)
        };
        self.woken.store(sleepers.is_woken(), Ordering::Release);
        // The caller looks at the queue next: see `wake_one`.
        fence(Ordering::SeqCst);
        moved
    }

    /// Records that a worker found work and is awake.
    pub(crate) fn wake_up(&self, slot: &mut usize) {
        if *slot != 0 {
            let mut sleepers = self.lock();
            sleepers.remove(*slot);
            self.woken.store(sleepers.is_woken(), Ordering::Release);
        }
        *slot = 0;
    }

    /// Removes a worker that goes away. One that was woken for a task hands the wake-up to another.
    pub(crate) fn leave(&self, slot: &mut usize) {
        if *slot != 0 {
            let mut sleepers = self.lock();
            let was_woken = sleepers.remove(*slot);
            self.woken.store(sleepers.is_woken(), Ordering::Release);
            drop(sleepers);
            if was_woken {
                self.wake_one();
            }
        }
        *slot = 0;
    }
}

#[cfg(all(test, loom))]
mod model {
    use std::sync::Arc as StdArc;
    use std::task::{Wake, Waker};

    use concurrent_queue::{ConcurrentQueue, PopError};
    use loom::sync::Arc;
    use loom::sync::atomic::{AtomicUsize, Ordering};
    use loom::thread::{self, Thread};

    use super::Idle;

    struct Unpark(Thread);

    impl Wake for Unpark {
        fn wake(self: StdArc<Self>) {
            self.0.unpark();
        }
    }

    struct World {
        queue: ConcurrentQueue<u32>,
        idle: Idle,
        done: AtomicUsize,
        total: usize,
    }

    /// A worker as `Run::poll` drives one: take a task, or record that it sleeps and park until woken. Registering counts
    /// as not yet asleep, so the queue is looked at again first.
    fn worker(world: &World) {
        let mut slot = 0;
        let waker = Waker::from(StdArc::new(Unpark(thread::current())));
        loop {
            match world.queue.pop() {
                Ok(_) => {
                    world.idle.wake_up(&mut slot);
                    world.idle.wake_one();
                    if world.done.fetch_add(1, Ordering::SeqCst) + 1 == world.total {
                        world.queue.close();
                        world.idle.wake_all();
                    }
                }
                Err(PopError::Closed) => {
                    world.idle.leave(&mut slot);
                    return;
                }
                Err(PopError::Empty) => {
                    if !world.idle.sleep(&mut slot, &waker) {
                        thread::park();
                    }
                }
            }
        }
    }

    /// Whatever the interleaving, a queued task reaches a worker: no worker parks for good while one is queued. Loom reports
    /// a lost wake-up as a deadlock, because the joined worker never returns.
    #[test]
    fn a_queued_task_wakes_a_sleeping_worker() {
        loom::model(|| {
            let world = Arc::new(World {
                queue: ConcurrentQueue::unbounded(),
                idle: Idle::default(),
                done: AtomicUsize::new(0),
                total: 2,
            });
            let workers: Vec<_> = (0..2)
                .map(|_| {
                    let world = Arc::clone(&world);
                    thread::spawn(move || worker(&world))
                })
                .collect();
            for item in 0..world.total {
                world.queue.push(item as u32).expect("the queue is open");
                world.idle.wake_one();
            }
            for worker in workers {
                worker.join().expect("a worker panicked");
            }
            assert_eq!(world.done.load(Ordering::SeqCst), world.total);
        });
    }

    /// A worker that is woken for a task and goes away without taking it hands the wake-up to another.
    #[test]
    fn a_worker_that_leaves_when_woken_hands_on_the_wake_up() {
        loom::model(|| {
            let world = Arc::new(World {
                queue: ConcurrentQueue::unbounded(),
                idle: Idle::default(),
                done: AtomicUsize::new(0),
                total: 1,
            });
            let leaver = {
                let world = Arc::clone(&world);
                thread::spawn(move || {
                    let mut slot = 0;
                    let waker = Waker::from(StdArc::new(Unpark(thread::current())));
                    // Registers as asleep, waits to be woken, then goes away without running anything. Shutdown wakes it if
                    // no task did.
                    world.idle.sleep(&mut slot, &waker);
                    if !world.queue.is_closed() {
                        thread::park();
                    }
                    world.idle.leave(&mut slot);
                })
            };
            let taker = {
                let world = Arc::clone(&world);
                thread::spawn(move || worker(&world))
            };
            world.queue.push(0).expect("the queue is open");
            world.idle.wake_one();
            leaver.join().expect("the leaving worker panicked");
            taker.join().expect("a worker panicked");
            assert_eq!(world.done.load(Ordering::SeqCst), 1);
        });
    }
}
