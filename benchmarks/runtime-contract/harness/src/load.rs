//! The load for `serve`, on plain threads and blocking sockets, so that it is the same whatever serves it.
//!
//! `load/<port>/<requests a second>/<connections>/<seconds>`. One thread sends every request: arrivals with exponential
//! gaps at the whole rate, each on a connection chosen at random, spinning until each is due so that it leaves on time.
//! It does not wait for answers, so a server that falls behind cannot slow the load down and hide its own tail. A thread
//! for each connection reads the answers, and a request's latency runs from when it was due. Of the requests 94% ask for
//! 20 microseconds of computing, 5% for a millisecond and 1% are control operations, which ask for one microsecond.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use crate::serve::FRAME;

const WARM_UP: Duration = Duration::from_secs(1);
const SHORT: u32 = 0;
const HEAVY: u32 = 1;
const CONTROL: u32 = 2;

/// A small seeded generator, so that every server is offered the same stream.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// In (0, 1].
    fn unit(&mut self) -> f64 {
        ((self.next() >> 11) + 1) as f64 / (1u64 << 53) as f64
    }
}

/// Sends the schedule, and returns how many requests it sent in all and how long after it was due each of those after
/// the warm-up had left. The kind and the time it was due, in
/// nanoseconds after `began`, travel in the frame and come back with the answer.
fn send(streams: &mut [TcpStream], rate: f64, began: Instant, run: Duration) -> (u64, Vec<u64>) {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let mut due = began;
    let mut late = Vec::new();
    let mut sent = 0;
    loop {
        due += Duration::from_secs_f64(-random.unit().ln() / rate);
        if due >= began + WARM_UP + run {
            break;
        }
        let (kind, microseconds) = match random.next() % 100 {
            0 => (CONTROL, 1u32),
            1..=5 => (HEAVY, 1_000),
            _ => (SHORT, 20),
        };
        let stream = (random.next() % streams.len() as u64) as usize;
        let mut frame = [0; FRAME];
        frame[..4].copy_from_slice(&microseconds.to_le_bytes());
        frame[4..8].copy_from_slice(&kind.to_le_bytes());
        frame[8..].copy_from_slice(&((due - began).as_nanos() as u64).to_le_bytes());
        while Instant::now() < due {
            std::hint::spin_loop();
        }
        streams[stream].write_all(&frame).expect("the server reads");
        sent += 1;
        if due >= began + WARM_UP {
            late.push(due.elapsed().as_nanos() as u64);
        }
    }
    for stream in streams {
        stream.shutdown(Shutdown::Write).expect("closes");
    }
    (sent, late)
}

/// The kind and latency of each answer to a request that was due after the warm-up, until the server closes.
fn receive(mut stream: TcpStream, began: Instant) -> Vec<(u32, u64)> {
    let mut answers = Vec::new();
    let mut frame = [0; FRAME];
    while stream.read_exact(&mut frame).is_ok() {
        let kind = u32::from_le_bytes(frame[4..8].try_into().expect("four bytes"));
        let due = Duration::from_nanos(u64::from_le_bytes(
            frame[8..].try_into().expect("eight bytes"),
        ));
        if due >= WARM_UP {
            answers.push((kind, (began.elapsed() - due).as_nanos() as u64));
        }
    }
    answers
}

/// Runs the workload named `spec` (the part after `load/`) and prints a `load<TAB>unit<TAB>value` line for each figure.
pub fn run(spec: &str) -> bool {
    let parts: Vec<&str> = spec.split('/').collect();
    let [port, rate, connections, seconds] = parts.as_slice() else {
        return false;
    };
    let (Ok(port), Ok(rate), Ok(connections), Ok(seconds)) = (
        port.parse::<u16>(),
        rate.parse::<f64>(),
        connections.parse::<u64>(),
        seconds.parse::<u64>(),
    ) else {
        return false;
    };
    let run = Duration::from_secs(seconds);
    let mut streams: Vec<TcpStream> = (0..connections)
        .map(|_| {
            let stream = TcpStream::connect(("127.0.0.1", port)).expect("the server accepts");
            stream.set_nodelay(true).expect("nodelay");
            stream
        })
        .collect();
    let began = Instant::now() + Duration::from_millis(200);
    let readers: Vec<_> = streams
        .iter()
        .map(|stream| {
            let stream = stream.try_clone().expect("a second handle");
            thread::spawn(move || receive(stream, began))
        })
        .collect();
    let (sent, late) = send(&mut streams, rate, began, run);
    let all: Vec<(u32, u64)> = readers
        .into_iter()
        .flat_map(|reader| reader.join().expect("a connection"))
        .collect();
    assert_eq!(all.len(), late.len(), "every request is answered");
    let emit = |unit: &str, value: f64| println!("load\t{unit}\t{value}");
    emit("sent", sent as f64);
    let percentiles = |name: &str, mut nanoseconds: Vec<u64>| {
        nanoseconds.sort_unstable();
        if nanoseconds.is_empty() {
            return;
        }
        for (percentile, label) in [(0.5, "p50"), (0.99, "p99"), (0.999, "p999")] {
            let at = ((nanoseconds.len() - 1) as f64 * percentile).round() as usize;
            emit(&format!("{name}_{label}_us"), nanoseconds[at] as f64 / 1e3);
        }
    };
    for (kind, name) in [(SHORT, "short"), (CONTROL, "control"), (HEAVY, "heavy")] {
        let kind = all.iter().filter(|answer| answer.0 == kind);
        percentiles(name, kind.map(|answer| answer.1).collect());
    }
    // How well the load kept to its schedule.
    percentiles("client_late", late);
    true
}
