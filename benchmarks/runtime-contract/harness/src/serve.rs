//! A server of fixed-size frames, for latency at a given offered load. Each connection has a task that reads and writes
//! and a helper task that does the request's work, with a channel each way between them, so that a request costs two
//! messages and, on a runtime whose tasks have owners, both tasks stay with the connection's worker.
//!
//! A frame is `FRAME` bytes: the microseconds of computing it asks for and its kind, both `u32`, and eight bytes the
//! client chooses. The answer is the frame itself. Only `mixed` looks at the kind.

use std::cell::Cell;
use std::collections::VecDeque;
use std::future::Future;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use turul_rt_core::CancellationToken;

use crate::sites::{Rt, yield_now};

pub const FRAME: usize = 16;
pub const SHORT: u32 = 0;
pub const HEAVY: u32 = 1;
pub const CONTROL: u32 = 2;
/// Asks for computing on a task of its own, which the next `CANCEL` on the connection ends.
pub const CANCELLABLE: u32 = 3;
pub const CANCEL: u32 = 4;
/// Asks for a fixed amount of computing on a task of its own, a slice at a time, which nothing cancels.
pub const COMPUTING: u32 = 5;
/// Answered once every `COMPUTING` request before it on the connection has finished.
pub const DRAIN: u32 = 6;

/// How long a cancellable computation runs between two looks at its token.
const SLICE: Duration = Duration::from_micros(100);

pub trait Stream: Send + 'static {
    /// Fills `frame`; false once the peer has finished or gone.
    fn read_frame(&mut self, frame: &mut [u8; FRAME]) -> impl Future<Output = bool> + Send;
    /// Sends `frame`; false if the peer has gone.
    fn write_frame(&mut self, frame: &[u8; FRAME]) -> impl Future<Output = bool> + Send;
}

/// Computes, without yielding, for `time`.
fn spin(time: Duration) {
    let until = Instant::now() + time;
    while Instant::now() < until {
        std::hint::spin_loop();
    }
}

fn asked_for(frame: &[u8; FRAME]) -> Duration {
    let microseconds = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]);
    Duration::from_micros(u64::from(microseconds))
}

/// Computes, without yielding, for as long as the frame asks.
fn work(frame: &[u8; FRAME]) {
    spin(asked_for(frame));
}

/// Computes for `time` unless cancelled, a slice at a time, letting other tasks run between.
async fn cancellable(token: CancellationToken, time: Duration) {
    let until = Instant::now() + time;
    while !token.is_cancelled() && Instant::now() < until {
        spin(SLICE);
        yield_now().await;
    }
}

/// Computes a fixed number of slices, letting other tasks run between: waiting to run does not reduce them. A slice is
/// timed by the clock, so one whose thread loses its processor computes less.
async fn computing(time: Duration) {
    for _ in 0..time.as_micros() / SLICE.as_micros() {
        spin(SLICE);
        yield_now().await;
    }
}

/// `echo_work`, with cancellable requests: each computes on a task of its own. A cancel ends the oldest still running
/// on its connection, and is answered once that task has stopped.
pub async fn mixed<R: Rt, S: Stream>(rt: R, mut stream: S) {
    let mut frame = [0; FRAME];
    let mut running = VecDeque::new();
    let mut fixed = Vec::new();
    let mut last = None;
    while stream.read_frame(&mut frame).await {
        if cfg!(feature = "counters") {
            note_served(&mut last);
        }
        match u32::from_le_bytes([frame[4], frame[5], frame[6], frame[7]]) {
            CANCELLABLE => {
                let token = CancellationToken::new();
                let computing = cancellable(token.clone(), asked_for(&frame));
                running.push_back((token, rt.spawn(computing)));
            }
            CANCEL => {
                if let Some((token, computing)) = running.pop_front() {
                    token.cancel();
                    computing.await;
                }
            }
            COMPUTING => fixed.push(rt.spawn(computing(asked_for(&frame)))),
            DRAIN => {
                for task in fixed.drain(..) {
                    task.await;
                }
            }
            _ => work(&frame),
        }
        if !stream.write_frame(&frame).await {
            break;
        }
    }
}

/// Serves one connection until its peer finishes.
pub async fn connection<R: Rt, S: Stream>(rt: R, mut stream: S) {
    let (ask, asked) = async_channel::bounded::<[u8; FRAME]>(1);
    let (answer, answered) = async_channel::bounded::<[u8; FRAME]>(1);
    let helper = rt.spawn(async move {
        while let Ok(frame) = asked.recv().await {
            work(&frame);
            if answer.send(frame).await.is_err() {
                break;
            }
        }
    });
    let mut frame = [0; FRAME];
    while stream.read_frame(&mut frame).await {
        if ask.send(frame).await.is_err() {
            break;
        }
        let Ok(reply) = answered.recv().await else {
            break;
        };
        if !stream.write_frame(&reply).await {
            break;
        }
    }
    drop(ask);
    helper.await;
}

/// Sends each frame straight back, so that what is measured is the runtime's socket and wake-up path alone.
pub async fn echo<S: Stream>(mut stream: S) {
    let mut frame = [0; FRAME];
    while stream.read_frame(&mut frame).await {
        if !stream.write_frame(&frame).await {
            break;
        }
    }
}

/// `echo`, after computing for as long as each frame asks, so that the server's own workers can be what is saturated.
pub async fn echo_work<S: Stream>(mut stream: S) {
    let mut frame = [0; FRAME];
    while stream.read_frame(&mut frame).await {
        work(&frame);
        if !stream.write_frame(&frame).await {
            break;
        }
    }
}

/// What one thread served, apart from the others' so that counting costs them nothing.
#[repr(align(128))]
struct Placed {
    served: AtomicU64,
    moved: AtomicU64,
}

static PLACED: [Placed; 32] = [const {
    Placed {
        served: AtomicU64::new(0),
        moved: AtomicU64::new(0),
    }
}; 32];

/// The threads that have served a request, in the order of their slots.
static SERVERS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn placed() -> usize {
    thread_local!(static SLOT: Cell<usize> = const { Cell::new(usize::MAX) });
    let mut slot = SLOT.get();
    if slot == usize::MAX {
        let mut servers = SERVERS.lock().expect("not poisoned");
        slot = servers.len();
        servers.push(std::thread::current().name().unwrap_or("-").to_owned());
        SLOT.set(slot);
    }
    slot
}

/// Counts a request against this thread, and a move if its connection was last served by `last`, another one.
fn note_served(last: &mut Option<usize>) {
    let slot = placed();
    PLACED[slot].served.fetch_add(1, Ordering::Relaxed);
    if last.replace(slot).is_some_and(|before| before != slot) {
        PLACED[slot].moved.fetch_add(1, Ordering::Relaxed);
    }
}

/// `echo`, counting for each thread the requests it served and those whose connection last ran on another.
pub async fn echo_counted<S: Stream>(mut stream: S) {
    let mut frame = [0; FRAME];
    let mut last = None;
    while stream.read_frame(&mut frame).await {
        note_served(&mut last);
        if !stream.write_frame(&frame).await {
            break;
        }
    }
}

/// Writes `placement <thread> <served> <moved>` to standard error for each thread that served a request.
fn report_placement() {
    for (slot, name) in SERVERS.lock().expect("not poisoned").iter().enumerate() {
        let served = PLACED[slot].served.load(Ordering::Relaxed);
        let moved = PLACED[slot].moved.load(Ordering::Relaxed);
        eprintln!("placement\t{name}\t{served}\t{moved}");
    }
}

/// Says where to connect, and ends the process when standard input closes, after writing `count <name> <total>` to
/// standard error for each thing `counted` then returns.
pub fn announce(port: u16, counted: impl FnOnce() -> Vec<(&'static str, u64)> + Send + 'static) {
    println!("{port}");
    std::thread::spawn(|| {
        let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut Vec::new());
        report_placement();
        for (name, total) in counted() {
            eprintln!("count\t{name}\t{total}");
        }
        std::process::exit(0);
    });
}
