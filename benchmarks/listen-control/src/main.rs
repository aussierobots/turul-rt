//! Connection bursts against a listener, with no Turul code and no async runtime: only the operating system's sockets
//! through `mio` and `socket2`. It tells what the platform does to a burst of simultaneous connects, and where in a
//! client's life (connect, option, write, read) an error appears.
//!
//! - `capacity BACKLOG` binds a listener with that backlog, never accepts, and connects one client at a time until a
//!   connect stalls or fails: how many connections the kernel holds for a listener nobody accepts from.
//! - `serve BACKLOG DELAY_MS PAUSE_US SECONDS` runs a server on one thread until SECONDS pass or its input has a line or
//!   ends: it prints `listening ADDR`, waits DELAY_MS
//!   before its first accept, then accepts every connection that is ready and sleeps PAUSE_US before it looks again,
//!   and answers each request (a short HTTP GET) with a short HTTP response. It prints what it accepted, in what
//!   batches.
//! - `clients ADDR N THREADS` starts N clients at once (THREADS threads released together), each of which connects,
//!   sets TCP_NODELAY, writes the request and reads the response, and prints the outcome by stage and error, with the
//!   time each stage took. It can load any HTTP server that answers `/immediate` with `ok`.
//! - `both N THREADS BACKLOG DELAY_MS PAUSE_US` is `serve` and `clients` in one process.
//!
//! `cargo run --release -- both 1000 4 128 0 0`

#![forbid(unsafe_code)]
// A control outside the runtime: it uses the operating system's threads and clock directly.
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::error::Error;
use std::io::{self, Read, Write};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use mio::net::{TcpListener, TcpStream};
use mio::{Events, Interest, Poll, Token};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};

type Failed = Box<dyn Error>;

/// What a client sends and what the control's server answers, so that either can talk to a Turul HTTP server or client.
const REQUEST: &[u8] = b"GET /immediate HTTP/1.1\r\nHost: control\r\n\r\n";
const REPLY: &[u8] = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok";

/// How long a client may take, from the start of the burst, before it counts as timed out.
const CLIENT_LIMIT: Duration = Duration::from_secs(10);

fn listen(backlog: i32) -> io::Result<(Socket, SocketAddr)> {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    socket.set_reuse_address(true)?;
    socket.bind(&SockAddr::from(SocketAddr::from(([127, 0, 0, 1], 0))))?;
    socket.listen(backlog)?;
    let addr = socket
        .local_addr()?
        .as_socket()
        .ok_or_else(|| io::Error::other("not an inet address"))?;
    Ok((socket, addr))
}

fn capacity(backlog: i32) -> Result<(), Failed> {
    let (socket, addr) = listen(backlog)?;
    let mut held = Vec::new();
    let mut failure = "none".to_owned();
    for _ in 0..8192 {
        let client = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
        match client.connect_timeout(&SockAddr::from(addr), Duration::from_millis(300)) {
            Ok(()) => held.push(client),
            Err(error) => {
                failure = format!("{:?} os={:?}", error.kind(), error.raw_os_error());
                break;
            }
        }
    }
    println!(
        "capacity\tbacklog={backlog}\testablished={}\tthen={failure}",
        held.len()
    );
    drop(socket);
    Ok(())
}

#[derive(Default)]
struct ServeStats {
    accepted: u64,
    replied: u64,
    first_accept_us: u64,
    last_accept_us: u64,
    largest_batch: u64,
    batches: u64,
    /// The longest time between two successive accepts, and how many were more than a millisecond apart.
    longest_gap_us: u64,
    gaps_over_1ms: u64,
    errors: BTreeMap<String, u64>,
}

/// One accepted connection: what has been read of the request and what is left to write of the reply.
struct Connection {
    stream: TcpStream,
    received: Vec<u8>,
    reply: Vec<u8>,
    written: usize,
    waiting_to_write: bool,
}

/// The most a connection may buffer before the server gives up on it.
const RECEIVE_LIMIT: usize = 64 * 1024;

impl Connection {
    /// Reads what is there, answers each complete request head, and writes as much of the replies as the socket takes.
    /// Returns whether the connection should be kept.
    fn handle(
        &mut self,
        registry: &mio::Registry,
        token: Token,
        stats: &mut ServeStats,
    ) -> io::Result<bool> {
        let mut chunk = [0u8; 2048];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => return Ok(false),
                Ok(n) => {
                    self.received.extend_from_slice(&chunk[..n]);
                    if self.received.len() > RECEIVE_LIMIT {
                        return Ok(false);
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => {
                    *stats
                        .errors
                        .entry(format!("serve read {:?}", error.kind()))
                        .or_default() += 1;
                    return Ok(false);
                }
            }
        }
        while let Some(end) = self
            .received
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
        {
            self.received.drain(..end + 4);
            self.reply.extend_from_slice(REPLY);
            stats.replied += 1;
        }
        while self.written < self.reply.len() {
            match self.stream.write(&self.reply[self.written..]) {
                Ok(0) => return Ok(false),
                Ok(n) => self.written += n,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => {
                    *stats
                        .errors
                        .entry(format!("serve write {:?}", error.kind()))
                        .or_default() += 1;
                    return Ok(false);
                }
            }
        }
        let pending = self.written < self.reply.len();
        if !pending {
            self.reply.clear();
            self.written = 0;
        }
        if pending != self.waiting_to_write {
            let interest = if pending {
                Interest::READABLE | Interest::WRITABLE
            } else {
                Interest::READABLE
            };
            registry.reregister(&mut self.stream, token, interest)?;
            self.waiting_to_write = pending;
        }
        Ok(true)
    }
}

fn serve(
    socket: Socket,
    delay: Duration,
    pause: Duration,
    stop: &AtomicBool,
) -> Result<ServeStats, Failed> {
    socket.set_nonblocking(true)?;
    let mut listener = TcpListener::from_std(socket.into());
    let mut poll = Poll::new()?;
    poll.registry()
        .register(&mut listener, Token(0), Interest::READABLE)?;
    thread::sleep(delay);
    let began = Instant::now();
    let mut stats = ServeStats::default();
    let mut connections: Vec<Option<Connection>> = Vec::new();
    let mut events = Events::with_capacity(1024);
    while !stop.load(Ordering::Acquire) {
        poll.poll(&mut events, Some(Duration::from_millis(5)))?;
        for event in &events {
            if event.token() == Token(0) {
                let mut batch = 0u64;
                loop {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let at = began.elapsed().as_micros() as u64;
                            if stats.accepted == 0 {
                                stats.first_accept_us = at;
                            } else {
                                let gap = at - stats.last_accept_us;
                                stats.longest_gap_us = stats.longest_gap_us.max(gap);
                                stats.gaps_over_1ms += u64::from(gap > 1000);
                            }
                            stats.last_accept_us = at;
                            stats.accepted += 1;
                            batch += 1;
                            let token = Token(connections.len() + 1);
                            poll.registry()
                                .register(&mut stream, token, Interest::READABLE)?;
                            connections.push(Some(Connection {
                                stream,
                                received: Vec::new(),
                                reply: Vec::new(),
                                written: 0,
                                waiting_to_write: false,
                            }));
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                        Err(error) => {
                            *stats
                                .errors
                                .entry(format!("accept {:?}", error.kind()))
                                .or_default() += 1;
                            break;
                        }
                    }
                }
                if batch > 0 {
                    stats.batches += 1;
                    stats.largest_batch = stats.largest_batch.max(batch);
                }
                if !pause.is_zero() {
                    thread::sleep(pause);
                }
            } else {
                let slot = event.token().0 - 1;
                if let Some(Some(connection)) = connections.get_mut(slot)
                    && !connection.handle(poll.registry(), event.token(), &mut stats)?
                {
                    connections[slot] = None;
                }
            }
        }
    }
    Ok(stats)
}

/// Where in a client's life something went wrong.
#[derive(Clone, Copy, Debug)]
enum Stage {
    Connect,
    Nodelay,
    Write,
    Read,
    /// The server closed the connection without answering.
    Closed,
    /// A response that was not a 200 with `ok`.
    Status,
    Timeout,
}

enum State {
    Connecting,
    Reading,
    Done,
}

struct Client {
    stream: Option<TcpStream>,
    state: State,
    connected_us: u64,
    received: Vec<u8>,
}

#[derive(Default)]
struct Outcome {
    ok: u64,
    connect_us: Vec<u64>,
    total_us: Vec<u64>,
    failures: BTreeMap<String, u64>,
    first_failure_us: Option<u64>,
    last_failure_us: u64,
    details: Vec<String>,
}

impl Outcome {
    fn fail(&mut self, client: usize, stage: Stage, error: Option<&io::Error>, at_us: u64) {
        let what = error.map_or("-".to_owned(), |error| {
            format!("{:?}/os{:?}", error.kind(), error.raw_os_error())
        });
        *self
            .failures
            .entry(format!("{stage:?} {what}"))
            .or_default() += 1;
        self.first_failure_us = Some(
            self.first_failure_us
                .map_or(at_us, |first| first.min(at_us)),
        );
        self.last_failure_us = self.last_failure_us.max(at_us);
        if self.details.len() < 8 {
            self.details
                .push(format!("client={client} t={at_us}us {stage:?} {what}"));
        }
    }

    fn merge(&mut self, other: Outcome) {
        self.ok += other.ok;
        self.connect_us.extend(other.connect_us);
        self.total_us.extend(other.total_us);
        for (what, count) in other.failures {
            *self.failures.entry(what).or_default() += count;
        }
        self.first_failure_us = match (self.first_failure_us, other.first_failure_us) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.last_failure_us = self.last_failure_us.max(other.last_failure_us);
        self.details.extend(other.details);
    }
}

/// Not yet connected, as the platform reports it for a connect still in progress (EINPROGRESS on macOS and Linux).
fn in_progress(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotConnected
        || error.kind() == io::ErrorKind::WouldBlock
        || matches!(error.raw_os_error(), Some(36 | 115))
}

fn client_thread(
    addr: SocketAddr,
    first: usize,
    count: usize,
    release: &Barrier,
) -> Result<Outcome, Failed> {
    let mut poll = Poll::new()?;
    let mut events = Events::with_capacity(2048);
    let mut outcome = Outcome::default();
    let mut clients: Vec<Client> = Vec::with_capacity(count);
    release.wait();
    let began = Instant::now();
    let us = |began: Instant| began.elapsed().as_micros() as u64;
    let mut pending = count;
    for index in 0..count {
        match TcpStream::connect(addr) {
            Ok(mut stream) => {
                poll.registry()
                    .register(&mut stream, Token(index), Interest::WRITABLE)?;
                clients.push(Client {
                    stream: Some(stream),
                    state: State::Connecting,
                    connected_us: 0,
                    received: Vec::new(),
                });
            }
            Err(error) => {
                outcome.fail(first + index, Stage::Connect, Some(&error), us(began));
                clients.push(Client {
                    stream: None,
                    state: State::Done,
                    connected_us: 0,
                    received: Vec::new(),
                });
                pending -= 1;
            }
        }
    }
    while pending > 0 && began.elapsed() < CLIENT_LIMIT {
        poll.poll(&mut events, Some(Duration::from_millis(20)))?;
        for event in &events {
            let index = event.token().0;
            let client = &mut clients[index];
            let Some(stream) = client.stream.as_mut() else {
                continue;
            };
            let mut finished = None;
            if matches!(client.state, State::Connecting) {
                let connected = match stream.take_error() {
                    Ok(Some(error)) | Err(error) => Err(error),
                    Ok(None) => match stream.peer_addr() {
                        Ok(_) => Ok(true),
                        Err(error) if in_progress(&error) => Ok(false),
                        Err(error) => Err(error),
                    },
                };
                match connected {
                    Err(error) => finished = Some((Stage::Connect, Some(error))),
                    Ok(false) => {}
                    Ok(true) => {
                        client.connected_us = us(began);
                        outcome.connect_us.push(client.connected_us);
                        if let Err(error) = stream.set_nodelay(true) {
                            finished = Some((Stage::Nodelay, Some(error)));
                        } else if let Err(error) = stream.write_all(REQUEST) {
                            finished = Some((Stage::Write, Some(error)));
                        } else {
                            client.state = State::Reading;
                            poll.registry()
                                .reregister(stream, Token(index), Interest::READABLE)?;
                        }
                    }
                }
            }
            if finished.is_none() && matches!(client.state, State::Reading) {
                let mut chunk = [0u8; 2048];
                loop {
                    match stream.read(&mut chunk) {
                        Ok(0) => {
                            finished = Some((Stage::Closed, None));
                            break;
                        }
                        Ok(n) => {
                            client.received.extend_from_slice(&chunk[..n]);
                            if client.received.ends_with(b"ok")
                                && client.received.windows(4).any(|w| w == b"\r\n\r\n")
                            {
                                if client.received.starts_with(b"HTTP/1.1 200") {
                                    outcome.ok += 1;
                                    outcome.total_us.push(us(began));
                                    client.state = State::Done;
                                    pending -= 1;
                                } else {
                                    finished = Some((Stage::Status, None));
                                }
                                break;
                            }
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                        Err(error) => {
                            finished = Some((Stage::Read, Some(error)));
                            break;
                        }
                    }
                }
            }
            if let Some((stage, error)) = finished {
                outcome.fail(first + index, stage, error.as_ref(), us(began));
                client.state = State::Done;
                client.stream = None;
                pending -= 1;
            }
        }
    }
    for (index, client) in clients.iter().enumerate() {
        if !matches!(client.state, State::Done) {
            let stage = if matches!(client.state, State::Connecting) {
                Stage::Timeout
            } else {
                Stage::Read
            };
            outcome.fail(first + index, stage, None, us(began));
        }
    }
    Ok(outcome)
}

fn clients(addr: SocketAddr, total: usize, threads: usize) -> Result<Outcome, Failed> {
    let release = Arc::new(Barrier::new(threads));
    let per = total.div_ceil(threads);
    let handles: Vec<_> = (0..threads)
        .map(|thread_index| {
            let release = Arc::clone(&release);
            let first = thread_index * per;
            let count = per.min(total.saturating_sub(first));
            thread::spawn(move || {
                client_thread(addr, first, count, &release).map_err(|error| error.to_string())
            })
        })
        .collect();
    let mut outcome = Outcome::default();
    for handle in handles {
        outcome.merge(handle.join().map_err(|_| "a client thread panicked")??);
    }
    Ok(outcome)
}

fn percentile(sorted: &[u64], fraction: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    sorted[((sorted.len() as f64 - 1.0) * fraction).round() as usize]
}

fn print_outcome(label: &str, total: usize, threads: usize, mut outcome: Outcome) {
    outcome.connect_us.sort_unstable();
    outcome.total_us.sort_unstable();
    let failures: Vec<String> = outcome
        .failures
        .iter()
        .map(|(what, count)| format!("{what}={count}"))
        .collect();
    println!(
        "{label}\tclients={total}\tthreads={threads}\tok={}\tfailed={}\tconnect_p50_us={}\tconnect_p99_us={}\ttotal_p50_us={}\ttotal_p99_us={}\ttotal_max_us={}\tfirst_failure_us={}\tlast_failure_us={}\t{}",
        outcome.ok,
        outcome.failures.values().sum::<u64>(),
        percentile(&outcome.connect_us, 0.5),
        percentile(&outcome.connect_us, 0.99),
        percentile(&outcome.total_us, 0.5),
        percentile(&outcome.total_us, 0.99),
        outcome.total_us.last().copied().unwrap_or(0),
        outcome
            .first_failure_us
            .map_or("-".to_owned(), |at| at.to_string()),
        outcome.last_failure_us,
        if failures.is_empty() {
            "-".to_owned()
        } else {
            failures.join(";")
        },
    );
    for detail in &outcome.details {
        eprintln!("failure: {detail}");
    }
}

fn print_server(stats: &ServeStats) {
    let errors: Vec<String> = stats
        .errors
        .iter()
        .map(|(what, count)| format!("{what}={count}"))
        .collect();
    println!(
        "server\taccepted={}\treplied={}\tbatches={}\tlargest_batch={}\tfirst_accept_us={}\tlast_accept_us={}\tlongest_gap_us={}\tgaps_over_1ms={}\t{}",
        stats.accepted,
        stats.replied,
        stats.batches,
        stats.largest_batch,
        stats.first_accept_us,
        stats.last_accept_us,
        stats.longest_gap_us,
        stats.gaps_over_1ms,
        if errors.is_empty() {
            "-".to_owned()
        } else {
            errors.join(";")
        },
    );
}

fn main() -> Result<(), Failed> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["capacity", backlog] => capacity(backlog.parse()?),
        ["serve", backlog, delay_ms, pause_us, seconds] => {
            let (socket, addr) = listen(backlog.parse()?)?;
            println!("listening {addr}");
            io::stdout().flush()?;
            let stop = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&stop);
            let seconds: u64 = seconds.parse()?;
            // The server ends after SECONDS or when its input ends or has a line, whichever is first, so that a script can
            // ask for its statistics.
            let timer_flag = Arc::clone(&flag);
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(seconds));
                timer_flag.store(true, Ordering::Release);
            });
            let timer = thread::spawn(move || {
                let mut line = String::new();
                let _ = io::stdin().read_line(&mut line);
                flag.store(true, Ordering::Release);
            });
            let stats = serve(
                socket,
                Duration::from_millis(delay_ms.parse()?),
                Duration::from_micros(pause_us.parse()?),
                &stop,
            )?;
            drop(timer);
            print_server(&stats);
            Ok(())
        }
        ["clients", addr, total, threads] => {
            let (total, threads): (usize, usize) = (total.parse()?, threads.parse()?);
            print_outcome("clients", total, threads, clients(addr.parse()?, total, threads)?);
            Ok(())
        }
        ["both", total, threads, backlog, delay_ms, pause_us] => {
            let (total, threads): (usize, usize) = (total.parse()?, threads.parse()?);
            let (socket, addr) = listen(backlog.parse()?)?;
            let stop = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&stop);
            let (delay, pause) = (
                Duration::from_millis(delay_ms.parse()?),
                Duration::from_micros(pause_us.parse()?),
            );
            let server = thread::spawn(move || serve(socket, delay, pause, &flag).map_err(|error| error.to_string()));
            let outcome = clients(addr, total, threads)?;
            thread::sleep(Duration::from_millis(200));
            stop.store(true, Ordering::Release);
            let stats = server.join().map_err(|_| "the server thread panicked")??;
            print_outcome("both", total, threads, outcome);
            print_server(&stats);
            Ok(())
        }
        _ => Err("usage: capacity BACKLOG | serve BACKLOG DELAY_MS PAUSE_US SECONDS | clients ADDR N THREADS | both N THREADS BACKLOG DELAY_MS PAUSE_US".into()),
    }
}
