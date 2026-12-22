//! A runtime dropped by one of its own tasks, or by code that a task runs: no worker panics or hangs, the tasks that are
//! left are cancelled with their runtime current, and the worker threads end. Compiled into each backend's tests, which
//! name their `Runtime` in the module above.

use std::cell::RefCell;
use std::collections::HashSet;
use std::future::{Future, pending, poll_fn};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Barrier, Mutex, Once, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use turul_rt_core::{JoinHandle, RuntimeHandle};

use super::Runtime;

/// Far longer than any step takes; a step that exceeds it is stuck.
const LIMIT: Duration = Duration::from_secs(20);

const WORKERS: [usize; 2] = [1, 4];

/// What has panicked on a thread of a runtime. A worker nobody joins panics where no test would otherwise see it.
static PANICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Records panics on runtime threads from now until the returned value is checked.
struct Panics;

impl Panics {
    fn watch() -> Self {
        static HOOK: Once = Once::new();
        HOOK.call_once(|| {
            let before = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |panic| {
                let current = thread::current();
                let name = current.name().unwrap_or_default();
                if name.starts_with("turul-rt-native-") || name.starts_with("tokio") {
                    PANICS
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(format!("{name}: {panic}"));
                }
                before(panic);
            }));
        });
        Self
    }

    fn expect_none(self) {
        let panics = PANICS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        assert!(panics.is_empty(), "a runtime thread panicked: {panics:?}");
    }
}

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Drives `future` on the calling thread, which belongs to no runtime, and fails rather than hang.
fn within<F: Future>(what: &str, future: F) -> F::Output {
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = pin!(future);
    let deadline = Instant::now() + LIMIT;
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
        let now = Instant::now();
        assert!(now < deadline, "{what} did not finish");
        thread::park_timeout(deadline - now);
    }
}

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + LIMIT;
    while !done() {
        assert!(Instant::now() < deadline, "{what}: not reached");
        thread::sleep(Duration::from_millis(1));
    }
}

/// Counts the drops of its guards, and those of them in which the runtime the guard belongs to was not current.
#[derive(Clone)]
struct Watch {
    owner: RuntimeHandle,
    drops: Arc<AtomicUsize>,
    elsewhere: Arc<AtomicUsize>,
}

struct Guard(Watch);

impl Drop for Guard {
    fn drop(&mut self) {
        if RuntimeHandle::try_current().as_ref() != Some(&self.0.owner) {
            self.0.elsewhere.fetch_add(1, Ordering::SeqCst);
        }
        self.0.drops.fetch_add(1, Ordering::SeqCst);
    }
}

impl Watch {
    fn new(owner: &RuntimeHandle) -> Self {
        Self {
            owner: owner.clone(),
            drops: Arc::default(),
            elsewhere: Arc::default(),
        }
    }

    fn guard(&self) -> Guard {
        Guard(self.clone())
    }

    /// Waits for `count` guards to have dropped, each with its runtime current.
    fn expect(&self, count: usize) {
        until("the futures are dropped", || {
            self.drops.load(Ordering::SeqCst) == count
        });
        assert_eq!(
            self.elsewhere.load(Ordering::SeqCst),
            0,
            "a future was dropped without its runtime current"
        );
    }
}

/// Tasks that wait for ever, each polled at least once before this returns.
fn waiting_tasks(handle: &RuntimeHandle, watch: &Watch, count: usize) -> Vec<JoinHandle<()>> {
    let started = Arc::new(AtomicUsize::new(0));
    let tasks = (0..count)
        .map(|_| {
            let (guard, started) = (watch.guard(), Arc::clone(&started));
            handle.spawn(async move {
                let _guard = guard;
                started.fetch_add(1, Ordering::SeqCst);
                pending::<()>().await;
            })
        })
        .collect();
    until("the waiting tasks have started", || {
        started.load(Ordering::SeqCst) == count
    });
    tasks
}

fn expect_cancelled<T>(what: &str, tasks: impl IntoIterator<Item = JoinHandle<T>>) {
    for task in tasks {
        match within(what, task) {
            Err(error) => assert!(error.is_cancelled(), "{what}: {error}"),
            Ok(_) => panic!("{what} ran to the end"),
        }
    }
}

#[test]
fn a_task_that_drops_its_runtime_completes() {
    let panics = Panics::watch();
    for workers in WORKERS.repeat(50) {
        let runtime = Runtime::multi_thread(workers).unwrap();
        let handle = runtime.handle();
        let task = handle.spawn(async move {
            drop(runtime);
            7
        });
        assert_eq!(
            within("the task", task).expect("the task finishes"),
            7,
            "{workers} workers"
        );
    }
    // A worker that had not started when the runtime went has had time to.
    thread::sleep(Duration::from_millis(100));
    panics.expect_none();
}

#[test]
fn a_task_that_drops_its_runtime_cancels_the_tasks_that_are_waiting() {
    for workers in WORKERS {
        let runtime = Runtime::multi_thread(workers).unwrap();
        let handle = runtime.handle();
        let watch = Watch::new(&handle);
        let waiting = waiting_tasks(&handle, &watch, 8);
        let dropper = handle.spawn(async move { drop(runtime) });
        within("the dropping task", dropper).expect("the task finishes");
        expect_cancelled("a waiting task", waiting);
        watch.expect(8);
    }
}

#[test]
fn a_task_that_waits_after_dropping_its_runtime_is_cancelled() {
    for workers in WORKERS {
        let runtime = Runtime::multi_thread(workers).unwrap();
        let handle = runtime.handle();
        let watch = Watch::new(&handle);
        let guard = watch.guard();
        let task = handle.spawn(async move {
            let _guard = guard;
            drop(runtime);
            pending::<()>().await;
        });
        expect_cancelled("the dropping task", [task]);
        watch.expect(1);
    }
}

#[test]
fn a_task_spawned_after_a_task_dropped_the_runtime_is_cancelled() {
    for workers in WORKERS {
        let runtime = Runtime::multi_thread(workers).unwrap();
        let handle = runtime.handle();
        let inner = handle.clone();
        let (send, receive) = mpsc::channel();
        let dropper = handle.spawn(async move {
            drop(runtime);
            send.send(inner.spawn(pending::<()>()))
                .expect("the test is waiting");
        });
        within("the dropping task", dropper).expect("the task finishes");
        let late = receive.recv_timeout(LIMIT).expect("the late task");
        expect_cancelled("the late task", [late]);
    }
}

/// Counts the thread it is on as ended when that thread's locals are destroyed.
struct Exit(Arc<AtomicUsize>);

impl Drop for Exit {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

thread_local! {
    static EXIT: RefCell<Option<Exit>> = const { RefCell::new(None) };
}

#[test]
fn the_workers_end_after_a_task_drops_the_runtime() {
    const WORKERS: usize = 4;
    let runtime = Runtime::multi_thread(WORKERS).unwrap();
    let handle = runtime.handle();
    let ended = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(HashSet::new()));
    // Each task holds its worker until all have arrived, so each worker takes exactly one.
    let all = Arc::new(Barrier::new(WORKERS));
    let tasks: Vec<_> = (0..WORKERS)
        .map(|_| {
            let (ended, seen, all) = (Arc::clone(&ended), Arc::clone(&seen), Arc::clone(&all));
            handle.spawn(async move {
                EXIT.with(|slot| *slot.borrow_mut() = Some(Exit(ended)));
                seen.lock().unwrap().insert(thread::current().id());
                all.wait();
            })
        })
        .collect();
    for task in tasks {
        within("a marking task", task).expect("the task finishes");
    }
    assert_eq!(seen.lock().unwrap().len(), WORKERS);
    let dropper = handle.spawn(async move { drop(runtime) });
    within("the dropping task", dropper).expect("the task finishes");
    until("every worker has ended", || {
        ended.load(Ordering::SeqCst) == WORKERS
    });
}

#[test]
fn a_task_of_another_runtime_can_drop_a_runtime() {
    let outer = Runtime::multi_thread(2).unwrap();
    let inner = Runtime::multi_thread(2).unwrap();
    let watch = Watch::new(&inner.handle());
    let waiting = waiting_tasks(&inner.handle(), &watch, 4);
    let task = outer.handle().spawn(async move { drop(inner) });
    within("the dropping task", task).expect("the task finishes");
    expect_cancelled("a task of the dropped runtime", waiting);
    watch.expect(4);
}

#[test]
fn a_runtime_can_be_dropped_inside_another_runtimes_block_on() {
    let outer = Runtime::current_thread().unwrap();
    let inner = Runtime::multi_thread(2).unwrap();
    let watch = Watch::new(&inner.handle());
    let waiting = waiting_tasks(&inner.handle(), &watch, 4);
    outer.block_on(async move { drop(inner) });
    expect_cancelled("a task of the dropped runtime", waiting);
    watch.expect(4);
}

/// The last owner of the runtime is a future that a worker drops because its task was aborted.
#[test]
fn an_aborted_task_that_owned_the_runtime_takes_it_down() {
    for workers in WORKERS {
        let runtime = Arc::new(Runtime::multi_thread(workers).unwrap());
        let handle = runtime.handle();
        let watch = Watch::new(&handle);
        let waiting = waiting_tasks(&handle, &watch, 4);
        let started = Arc::new(AtomicBool::new(false));
        let owner = handle.spawn({
            let (held, started) = (Arc::clone(&runtime), Arc::clone(&started));
            async move {
                let _held = held;
                started.store(true, Ordering::SeqCst);
                pending::<()>().await;
            }
        });
        until("the owner has started", || started.load(Ordering::SeqCst));
        drop(runtime);
        owner.abort();
        expect_cancelled("the owner", [owner]);
        expect_cancelled("a waiting task", waiting);
        watch.expect(4);
    }
}

/// Wakes itself once, so that the task goes round its queue.
async fn yield_once() {
    let mut yielded = false;
    poll_fn(|cx| {
        if yielded {
            return Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// The runtime goes while another thread spawns on it and its own tasks keep yielding.
#[test]
fn a_task_drops_its_runtime_while_tasks_are_spawned() {
    const ROUNDS: usize = 100;
    const EACH: usize = 8;
    for round in 0..ROUNDS {
        let runtime = Runtime::multi_thread(4).unwrap();
        let handle = runtime.handle();
        let watch = Watch::new(&handle);
        let yielding: Vec<_> = (0..EACH)
            .map(|_| {
                let guard = watch.guard();
                handle.spawn(async move {
                    let _guard = guard;
                    loop {
                        yield_once().await;
                    }
                })
            })
            .collect();
        let gone = AtomicBool::new(false);
        let late = thread::scope(|scope| {
            let spawner = scope.spawn(|| {
                let mut late = Vec::new();
                while !gone.load(Ordering::SeqCst) && late.len() < 200 {
                    late.push(handle.spawn(pending::<()>()));
                }
                late
            });
            let dropper = handle.spawn(async move { drop(runtime) });
            let finished = within("the dropping task", dropper);
            gone.store(true, Ordering::SeqCst);
            finished.unwrap_or_else(|error| panic!("round {round}: {error}"));
            spawner.join().expect("the spawner")
        });
        expect_cancelled("a yielding task", yielding);
        expect_cancelled("a task spawned meanwhile", late);
        watch.expect(EACH);
    }
}

/// A runtime from `make` goes while another thread wakes its waiting tasks: every one of them is cancelled. Tasks that
/// keep yielding hold the workers busy meanwhile. Each backend's tests call this for the schedulers that promise it.
pub fn woken_from_outside_while_dropped(make: impl Fn() -> Runtime, rounds: usize) {
    const EACH: usize = 8;
    for round in 0..rounds {
        let runtime = make();
        let handle = runtime.handle();
        let watch = Watch::new(&handle);
        let yielding: Vec<_> = (0..EACH)
            .map(|_| {
                handle.spawn(async move {
                    loop {
                        yield_once().await;
                    }
                })
            })
            .collect::<Vec<JoinHandle<()>>>();
        let wakers: Arc<Mutex<Vec<Waker>>> = Arc::default();
        let held: Vec<JoinHandle<()>> = (0..EACH)
            .map(|_| {
                let (guard, wakers) = (watch.guard(), Arc::clone(&wakers));
                handle.spawn(async move {
                    let _guard = guard;
                    poll_fn(|cx| {
                        wakers.lock().unwrap().push(cx.waker().clone());
                        Poll::<()>::Pending
                    })
                    .await;
                })
            })
            .collect();
        until("the wakers are held elsewhere", || {
            wakers.lock().unwrap().len() >= EACH
        });
        let gone = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| {
                while !gone.load(Ordering::SeqCst) {
                    let woken: Vec<Waker> = wakers.lock().unwrap().drain(..).collect();
                    woken.into_iter().for_each(Waker::wake);
                    thread::yield_now();
                }
            });
            let dropper = handle.spawn(async move { drop(runtime) });
            let finished = within("the dropping task", dropper);
            gone.store(true, Ordering::SeqCst);
            finished.unwrap_or_else(|error| panic!("round {round}: {error}"));
        });
        expect_cancelled("a yielding task", yielding);
        expect_cancelled("a task woken from outside", held);
        watch.expect(EACH);
    }
}
