//! What reaching the backend through the contract costs over calling it directly, one sleep at a time: a sleep that
//! never fires is made, polled once so that it is registered, and dropped. The generic and macro forms are what
//! compile-time specialisation would generate. Each is kept out of line, so that the disassembly shows what survives.

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Waker};
use std::time::{Duration, Instant};

use async_io::Timer;
use turul_rt_core::RuntimeHandle;

const SLEEPS: u32 = 1_000_000;
const ROUNDS: usize = 7;

#[inline(always)]
fn arm<S: Future>(sleep: S) {
    let sleep = pin!(sleep);
    assert!(
        sleep
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
}

#[inline(never)]
fn contract(handle: &RuntimeHandle, at: Instant) {
    arm(handle.sleep_until(at));
}

#[inline(never)]
fn direct(_: &RuntimeHandle, at: Instant) {
    arm(Timer::at(at));
}

trait Timers {
    type Sleep: Future;
    fn sleep_until(at: Instant) -> Self::Sleep;
}

struct Native;

impl Timers for Native {
    type Sleep = Timer;
    fn sleep_until(at: Instant) -> Timer {
        Timer::at(at)
    }
}

#[inline(never)]
fn generic<T: Timers>(_: &RuntimeHandle, at: Instant) {
    arm(T::sleep_until(at));
}

macro_rules! specialised {
    ($name:ident, $make:path) => {
        #[inline(never)]
        fn $name(_: &RuntimeHandle, at: Instant) {
            arm($make(at));
        }
    };
}
specialised!(by_macro, Timer::at);

type Form = fn(&RuntimeHandle, Instant);

/// Prints `cost <form> <unit> <value>`: the median nanoseconds a sleep, or with a block counter the blocks a sleep.
pub fn run(handle: &RuntimeHandle, blocks: Option<fn() -> u64>) {
    let at = handle.now() + Duration::from_secs(3600);
    let forms: [(&str, Form); 4] = [
        ("contract", contract),
        ("direct", direct),
        ("generic", generic::<Native>),
        ("macro", by_macro),
    ];
    let mut taken = [const { Vec::new() }; 4];
    for _ in 0..ROUNDS {
        for (taken, (_, form)) in taken.iter_mut().zip(forms) {
            let before = blocks.map(|count| count());
            let began = Instant::now();
            for _ in 0..SLEEPS {
                std::hint::black_box(form)(handle, at);
            }
            let each = began.elapsed().as_nanos() as f64;
            taken.push(match (blocks, before) {
                (Some(count), Some(before)) => (count() - before) as f64,
                _ => each,
            });
        }
    }
    let unit = if blocks.is_some() {
        "blocks_per_sleep"
    } else {
        "ns_per_sleep"
    };
    for (mut taken, (name, _)) in taken.into_iter().zip(forms) {
        taken.sort_by(f64::total_cmp);
        println!(
            "cost\t{name}\t{unit}\t{}",
            taken[ROUNDS / 2] / f64::from(SLEEPS)
        );
    }
}
