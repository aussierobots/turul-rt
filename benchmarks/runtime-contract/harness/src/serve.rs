//! A server of fixed-size frames, for latency at a given offered load. Each connection has a task that reads and writes
//! and a helper task that does the request's work, with a channel each way between them, so that a request costs two
//! messages and, on a runtime whose tasks have owners, both tasks stay with the connection's worker.
//!
//! A frame is `FRAME` bytes: the microseconds of computing it asks for and its kind, both `u32`, and eight bytes the
//! client chooses. The answer is the frame itself.

use std::cell::Cell;
use std::future::Future;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::sites::Rt;

pub const FRAME: usize = 16;

pub trait Stream: Send + 'static {
    /// Fills `frame`; false once the peer has finished or gone.
    fn read_frame(&mut self, frame: &mut [u8; FRAME]) -> impl Future<Output = bool> + Send;
    /// Sends `frame`; false if the peer has gone.
    fn write_frame(&mut self, frame: &[u8; FRAME]) -> impl Future<Output = bool> + Send;
}

/// Computes, without yielding, for as long as the frame asks.
fn work(frame: &[u8; FRAME]) {
    let microseconds = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]);
    let until = Instant::now() + Duration::from_micros(u64::from(microseconds));
    while Instant::now() < until {
        std::hint::spin_loop();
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

/// `echo`, counting for each thread the requests it served and those whose connection last ran on another.
pub async fn echo_counted<S: Stream>(mut stream: S) {
    let mut frame = [0; FRAME];
    let mut last = usize::MAX;
    while stream.read_frame(&mut frame).await {
        let slot = placed();
        PLACED[slot].served.fetch_add(1, Ordering::Relaxed);
        if last != slot && last != usize::MAX {
            PLACED[slot].moved.fetch_add(1, Ordering::Relaxed);
        }
        last = slot;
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

/// Says where to connect, and ends the process when standard input closes.
pub fn announce(port: u16) {
    println!("{port}");
    std::thread::spawn(|| {
        let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut Vec::new());
        report_placement();
        std::process::exit(0);
    });
}
