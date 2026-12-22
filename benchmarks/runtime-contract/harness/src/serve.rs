//! A server of fixed-size frames, for latency at a given offered load. Each connection has a task that reads and writes
//! and a helper task that does the request's work, with a channel each way between them, so that a request costs two
//! messages and, on a runtime whose tasks have owners, both tasks stay with the connection's worker.
//!
//! A frame is `FRAME` bytes: the microseconds of computing it asks for and its kind, both `u32`, and eight bytes the
//! client chooses. The answer is the frame itself.

use std::future::Future;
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

/// Says where to connect, and ends the process when standard input closes.
pub fn announce(port: u16) {
    println!("{port}");
    std::thread::spawn(|| {
        let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut Vec::new());
        std::process::exit(0);
    });
}
