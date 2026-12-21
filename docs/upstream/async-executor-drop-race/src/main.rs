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
