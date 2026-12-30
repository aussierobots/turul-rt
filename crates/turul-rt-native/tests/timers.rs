//! Timers that are all overdue when the runtime next gets to run.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use turul_rt_native::Runtime;

#[test]
fn overdue_timers_fire_once_in_deadline_order() {
    let runtime = Runtime::current_thread().expect("current-thread runtime builds");
    let handle = runtime.handle();
    let fired = Arc::new(Mutex::new(Vec::new()));
    runtime.block_on(async {
        let start = handle.now();
        let armed = Arc::new(AtomicUsize::new(0));
        let tasks: Vec<_> = [30u64, 10, 20]
            .into_iter()
            .map(|after| {
                let (handle, armed, fired) = (handle.clone(), armed.clone(), fired.clone());
                handle.clone().spawn(async move {
                    let sleep = handle.sleep_until(start + Duration::from_millis(after));
                    armed.fetch_add(1, Ordering::SeqCst);
                    sleep.await;
                    fired.lock().expect("not poisoned").push(after);
                })
            })
            .collect();
        while armed.load(Ordering::SeqCst) < tasks.len() {
            handle
                .sleep_until(handle.now() + Duration::from_millis(1))
                .await;
        }
        // The only worker is held past every deadline.
        std::thread::sleep(Duration::from_millis(60));
        for task in tasks {
            task.await.expect("the task finishes");
        }
    });
    assert_eq!(*fired.lock().expect("not poisoned"), [10, 20, 30]);
}
