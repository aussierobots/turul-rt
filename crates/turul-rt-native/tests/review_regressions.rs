//! Compute lending when a serving task takes the wake-up, and asking for the runtime from a thread-local destructor.

// The threads here stand for code outside the runtime.
#![allow(clippy::disallowed_methods)]

use std::sync::mpsc;
use std::time::Duration;

use turul_rt_core::{RuntimeHandle, TaskClass};
use turul_rt_native::{Options, Runtime};

/// One compute worker is held and two serving workers sleep. A serving task that then holds its worker and a compute
/// task arrive together: the other serving worker is lent.
#[test]
fn a_serving_task_does_not_keep_the_compute_task_from_an_idle_worker() {
    for round in 0..100 {
        let options = Options::new().compute_workers(1).compute_lending(1);
        let runtime = match Runtime::multi_thread_with(options, 3) {
            Ok(runtime) => runtime,
            // A candidate named by the variable may have no compute workers.
            Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => return,
            Err(error) => panic!("round {round}: {error}"),
        };
        let handle = runtime.handle();
        let (up, is_up) = mpsc::channel();
        let (free_compute, compute_held) = mpsc::channel::<()>();
        drop(handle.task().class(TaskClass::Cpu).spawn(async move {
            up.send(()).expect("waited for");
            let _ = compute_held.recv();
        }));
        is_up.recv().expect("starts");
        std::thread::sleep(Duration::from_millis(2));
        let (free_serving, serving_held) = mpsc::channel::<()>();
        let (ran, has_run) = mpsc::channel();
        drop(handle.spawn(async move {
            let _ = serving_held.recv();
        }));
        drop(handle.task().class(TaskClass::Cpu).spawn(async move {
            let _ = ran.send(());
        }));
        let lent = has_run.recv_timeout(Duration::from_secs(2)).is_ok();
        drop((free_compute, free_serving));
        assert!(
            lent,
            "round {round}: the compute task waited with a serving worker asleep"
        );
    }
}

struct AsksAtThreadExit(Option<RuntimeHandle>);

impl Drop for AsksAtThreadExit {
    fn drop(&mut self) {
        if self.0.take().is_some() {
            let _ = RuntimeHandle::try_current();
        }
    }
}

thread_local!(static AT_EXIT: std::cell::RefCell<AsksAtThreadExit> =
    const { std::cell::RefCell::new(AsksAtThreadExit(None)) });

#[test]
fn a_thread_local_destructor_may_ask_for_the_runtime() {
    let runtime = Runtime::multi_thread(1).expect("builds");
    let handle = runtime.handle();
    std::thread::spawn(move || {
        AT_EXIT.with(|at_exit| at_exit.borrow_mut().0 = Some(handle.clone()));
        let _entered = handle.enter();
    })
    .join()
    .expect("the thread ends");
}
