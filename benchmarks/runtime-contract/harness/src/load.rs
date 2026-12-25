//! The load for `serve`, on plain threads and blocking sockets, so that it is the same whatever serves it.
//!
//! `load/<port>/<requests a second>/<connections>/<seconds>[/<mix>]`. One thread sends every request: arrivals with
//! exponential gaps at the whole rate, each on a connection chosen at random, spinning until each is due so that it
//! leaves on time. It does not wait for answers, so a server that falls behind cannot slow the load down and hide its
//! own tail. A thread for each connection reads the answers, and a request's latency runs from when it was due.
//!
//! `<mix>` is `<heavy microseconds>,<heavy per thousand>,<cancellable per thousand>[,<computing per thousand>[,<stride>]]`,
//! `1000,50,0` if left out. A stride above nought loads the connections unevenly: of the requests that are not heavy,
//! 700 in a thousand are sent to every stride-th connection, in the order they were made, and the rest to any. With a stride equal to the
//! workers of a server that gives its connections out in turn, those are all one worker's. A computing request is work of a fixed size, all of which is waited for before the run
//! ends; a cancellable one computes until its cancel is served, so a slow server does more of it. 1% of
//! requests are control operations, which ask for one microsecond; the rest, short ones, ask for 20. A cancellable
//! request is followed on its connection by a cancel, whose latency is the cancellation's. Only `serve/mixed` cancels.
//! A server computes a heavy request on its connection's task, so heavy requests have a fifth of the connections to
//! themselves: what the others wait for is then the server, not the request ahead of them.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use crate::serve::{CANCEL, CANCELLABLE, COMPUTING, CONTROL, DRAIN, FRAME, HEAVY, SHORT};

pub const WARM_UP: Duration = Duration::from_secs(1);
/// What a cancellable computation asks for, and when after it its cancel is due.
const CANCELLABLE_MICROSECONDS: u32 = 50_000;
const CANCEL_AFTER: Duration = Duration::from_millis(5);
/// What a computation of fixed work asks for.
const COMPUTING_MICROSECONDS: u32 = 10_000;

#[derive(Clone, Copy)]
struct Mix {
    heavy_microseconds: u32,
    heavy: u64,
    cancellable: u64,
    computing: u64,
    stride: u64,
}

/// Of a thousand requests to unevenly loaded connections, how many are sent to the busy ones alone.
const BUSY_SHARE: u64 = 700;

impl Mix {
    fn parse(mix: &str) -> Option<Self> {
        let mut parts = mix.split(',');
        let mut next = || parts.next()?.parse::<u64>().ok();
        Some(Self {
            heavy_microseconds: u32::try_from(next()?).ok()?,
            heavy: next()?,
            cancellable: next()?,
            computing: mix
                .split(',')
                .nth(3)
                .map_or(Some(0), |text| text.parse().ok())?,
            stride: mix
                .split(',')
                .nth(4)
                .map_or(Some(0), |text| text.parse().ok())?,
        })
    }
}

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

/// Writes one request when it is due, and returns how long after that it left.
fn post(stream: &mut TcpStream, kind: u32, microseconds: u32, due: Instant, began: Instant) -> u64 {
    let mut frame = [0; FRAME];
    frame[..4].copy_from_slice(&microseconds.to_le_bytes());
    frame[4..8].copy_from_slice(&kind.to_le_bytes());
    frame[8..].copy_from_slice(&((due - began).as_nanos() as u64).to_le_bytes());
    while Instant::now() < due {
        std::hint::spin_loop();
    }
    stream.write_all(&frame).expect("the server reads");
    due.elapsed().as_nanos() as u64
}

/// Sends the schedule, and returns how many requests it sent in all and how long after it was due each of those after
/// the warm-up had left. The kind and the time it was due, in nanoseconds after `began`, travel in the frame and come
/// back with the answer.
fn send(
    streams: &mut [TcpStream],
    rate: f64,
    mix: Mix,
    began: Instant,
    run: Duration,
) -> (u64, Vec<u64>) {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let mut due = began;
    let mut late = Vec::new();
    let mut sent = 0;
    let mut cancels = VecDeque::<(Instant, usize)>::new();
    let mut note = |due: Instant, lateness: u64| {
        sent += 1;
        if due >= began + WARM_UP {
            late.push(lateness);
        }
    };
    loop {
        due += Duration::from_secs_f64(-random.unit().ln() / rate);
        // Cancels that are due before the next arrival leave first.
        while let Some(&(cancel_due, stream)) = cancels.front()
            && cancel_due <= due
        {
            cancels.pop_front();
            let lateness = post(&mut streams[stream], CANCEL, 0, cancel_due, began);
            note(cancel_due, lateness);
        }
        if due >= began + WARM_UP + run {
            break;
        }
        let roll = random.next() % 1000;
        let (kind, microseconds) = if roll < 10 {
            (CONTROL, 1)
        } else if roll < 10 + mix.heavy {
            (HEAVY, mix.heavy_microseconds)
        } else if roll < 10 + mix.heavy + mix.cancellable {
            (CANCELLABLE, CANCELLABLE_MICROSECONDS)
        } else if roll < 10 + mix.heavy + mix.cancellable + mix.computing {
            (COMPUTING, COMPUTING_MICROSECONDS)
        } else {
            (SHORT, 20)
        };
        let heavy = streams.len() / 5;
        let stream = if kind == HEAVY && heavy > 0 {
            (random.next() % heavy as u64) as usize
        } else if mix.stride > 0 && random.next() % 1000 < BUSY_SHARE {
            // The first multiple of the stride that is not among the heavy connections, and those after it.
            let first = (heavy as u64).next_multiple_of(mix.stride);
            let busy = (streams.len() as u64 - first).div_ceil(mix.stride);
            (first + random.next() % busy * mix.stride) as usize
        } else {
            heavy + (random.next() % (streams.len() - heavy) as u64) as usize
        };
        if kind == CANCELLABLE {
            cancels.push_back((due + CANCEL_AFTER, stream));
        }
        let lateness = post(&mut streams[stream], kind, microseconds, due, began);
        note(due, lateness);
    }
    // The rest, so that no computation is left to run out.
    for (cancel_due, stream) in cancels {
        let lateness = post(&mut streams[stream], CANCEL, 0, cancel_due, began);
        note(cancel_due, lateness);
    }
    for stream in streams {
        // Its answer says that the connection's computing is done.
        if mix.computing > 0 {
            let lateness = post(stream, DRAIN, 0, due, began);
            note(due, lateness);
        }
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

/// Prints a `load` line for each of the percentiles of `nanoseconds`, if there are any.
pub fn percentiles(name: &str, mut nanoseconds: Vec<u64>) {
    nanoseconds.sort_unstable();
    if nanoseconds.is_empty() {
        return;
    }
    for (percentile, label) in [(0.5, "p50"), (0.99, "p99"), (0.999, "p999")] {
        let at = ((nanoseconds.len() - 1) as f64 * percentile).round() as usize;
        println!("load\t{name}_{label}_us\t{}", nanoseconds[at] as f64 / 1e3);
    }
}

/// Sends one request that asks for no work and waits for its answer, so that the server has taken the connection before
/// the next is made and before anything is timed. A thousand connections made at once can lose one, which is not what
/// this load measures.
fn confirm(mut stream: TcpStream) -> TcpStream {
    let mut frame = [0; FRAME];
    frame[4..8].copy_from_slice(&SHORT.to_le_bytes());
    stream
        .write_all(&frame)
        .expect("the server takes the connection");
    stream
        .read_exact(&mut frame)
        .expect("the server answers on a new connection");
    stream
}

/// Runs the workload named `spec` (the part after `load/`) and prints a `load<TAB>unit<TAB>value` line for each figure.
pub fn run(spec: &str) -> bool {
    let parts: Vec<&str> = spec.split('/').collect();
    let (port, rate, connections, seconds, mix) = match parts.as_slice() {
        [port, rate, connections, seconds] => (port, rate, connections, seconds, "1000,50,0"),
        [port, rate, connections, seconds, mix] => (port, rate, connections, seconds, *mix),
        _ => return false,
    };
    let Some(mix) = Mix::parse(mix) else {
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
            confirm(stream)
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
    let (sent, late) = send(&mut streams, rate, mix, began, run);
    let all: Vec<(u32, u64)> = readers
        .into_iter()
        .flat_map(|reader| reader.join().expect("a connection"))
        .collect();
    assert_eq!(all.len(), late.len(), "every request is answered");
    println!("load\tsent\t{sent}");
    for (kind, name) in [
        (SHORT, "short"),
        (CONTROL, "control"),
        (HEAVY, "heavy"),
        (CANCEL, "cancel"),
    ] {
        let kind = all.iter().filter(|answer| answer.0 == kind);
        percentiles(name, kind.map(|answer| answer.1).collect());
    }
    // How well the load kept to its schedule.
    percentiles("client_late", late);
    true
}
