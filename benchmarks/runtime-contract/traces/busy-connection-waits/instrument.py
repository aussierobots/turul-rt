#!/usr/bin/env python3
"""Scratch tracing of the probe connections (peer ports 61000 to 61399), put into a copy of turul-rt. Not for commit."""
import pathlib
import sys

root = pathlib.Path(sys.argv[1]) / "crates"


def sub(file, old, new, count=1):
    path = root / file
    text = path.read_text()
    assert text.count(old) == count, (file, old[:60], text.count(old))
    path.write_text(text.replace(old, new))


(root / "turul-rt-executor/src/trace.rs").write_text('''
//! Scratch tracing.
use std::cell::Cell;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

const MOST: usize = 512;
static TASKS: [AtomicUsize; MOST] = [const { AtomicUsize::new(0) }; MOST];
static PORTS: [AtomicUsize; MOST] = [const { AtomicUsize::new(0) }; MOST];
static KNOWN: AtomicUsize = AtomicUsize::new(0);
static SHARDS: [Mutex<Vec<(u64, u8, u16, u32, u16)>>; 64] = [const { Mutex::new(Vec::new()) }; 64];
static THREADS: AtomicUsize = AtomicUsize::new(0);
thread_local! { static SHARD: Cell<usize> = const { Cell::new(usize::MAX) }; }

pub fn path() -> Option<&'static str> {
    static PATH: OnceLock<Option<String>> = OnceLock::new();
    PATH.get_or_init(|| std::env::var("TURUL_TRACE").ok()).as_deref()
}

pub fn traced_port(port: u16) -> bool {
    (61000..61400).contains(&port) && path().is_some()
}

pub fn bind(task: usize, port: u16) {
    for i in 0..KNOWN.load(Ordering::Acquire).min(MOST) {
        if TASKS[i].load(Ordering::Relaxed) == task {
            PORTS[i].store(usize::from(port), Ordering::Relaxed);
            return;
        }
    }
    let i = KNOWN.fetch_add(1, Ordering::AcqRel);
    if i < MOST {
        PORTS[i].store(usize::from(port), Ordering::Relaxed);
        TASKS[i].store(task, Ordering::Release);
    }
}

pub fn port_of(task: usize) -> Option<u16> {
    (0..KNOWN.load(Ordering::Acquire).min(MOST))
        .find(|i| TASKS[*i].load(Ordering::Acquire) == task)
        .map(|i| PORTS[i].load(Ordering::Relaxed) as u16)
}

#[allow(clippy::disallowed_methods)]
pub fn event(kind: u8, port: u16, aux: u32) {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64;
    let shard = SHARD.with(|s| {
        if s.get() == usize::MAX {
            s.set(THREADS.fetch_add(1, Ordering::Relaxed) % SHARDS.len());
        }
        s.get()
    });
    SHARDS[shard].lock().unwrap().push((at, kind, port, aux, shard as u16));
}

pub fn dump() {
    let Some(path) = path() else { return };
    let all: Vec<_> = SHARDS.iter().flat_map(|shard| shard.lock().unwrap().drain(..).collect::<Vec<_>>()).collect();
    if all.is_empty() {
        return;
    }
    let Ok(file) = std::fs::File::create(path) else { return };
    let mut out = std::io::BufWriter::new(file);
    for (at, kind, port, aux, thread) in all {
        let _ = writeln!(out, "{at} {} {port} {aux} {thread}", kind as char);
    }
}
''')
lib = "turul-rt-executor/src/lib.rs"
sub(lib, "mod turn;\nmod watch;", "pub mod trace;\nmod turn;\nmod watch;")
# Queued: where it went (1 slot, 2 local queue, 3 shared, 4 yielded), whether from between polls, and the queue length.
sub(lib, """        match own {
            Some(index) => match self.push_local_after_shared(index, runnable, yielded) {""",
    """        if trace::path().is_some()
            && let Some(port) = trace::port_of(runnable.waker().data() as usize)
        {
            let (to, length) = match own {
                Some(at) if yielded => (4, self.locals[at].len()),
                Some(at) if self.slots.get(at).is_some_and(ConcurrentQueue::is_empty) => (1, self.locals[at].len()),
                Some(at) => (2, self.locals[at].len()),
                None => (3, self.queue.len()),
            };
            let between = u32::from(BETWEEN_POLLS.with(Cell::get));
            trace::event(b'Q', port, (to << 28) | (between << 27) | (length.min(0xff_ffff) as u32));
        }
        match own {
            Some(index) => match self.push_local_after_shared(index, runnable, yielded) {""")
sub(lib, """                        runnable.run();
                        if counted {""",
    """                        let traced = trace::path().and_then(|_| trace::port_of(runnable.waker().data() as usize));
                        if let Some(port) = traced {
                            trace::event(b'P', port, this.index as u32);
                        }
                        runnable.run();
                        if let Some(port) = traced {
                            trace::event(b'D', port, this.index as u32);
                        }
                        if counted {""")
sub(lib, "    fn shutdown(&self) {\n        // A destructor that shuts", "    fn shutdown(&self) {\n        trace::dump();\n        // A destructor that shuts")
net = "turul-rt-native/src/net.rs"
sub(net, "        match self.read_socket(cx, buf) {\n            Poll::Pending => self.owner.wait(&self.reading, cx),\n            ready => ready,\n        }",
    """        match self.read_socket(cx, buf) {
            Poll::Pending => self.owner.wait(&self.reading, cx),
            ready => {
                if let Poll::Ready(Ok(count)) = &ready
                    && *count > 0
                    && turul_rt_executor::trace::path().is_some()
                {
                    let port = self.peer_addr().map_or(0, |peer| peer.port());
                    if turul_rt_executor::trace::traced_port(port) {
                        turul_rt_executor::trace::bind(cx.waker().data() as usize, port);
                        turul_rt_executor::trace::event(b'R', port, *count as u32);
                    }
                }
                ready
            }
        }""")
sub(net, "        match written {\n            Poll::Pending => self.owner.wait(&self.writing, cx),\n            ready => ready,\n        }",
    """        match written {
            Poll::Pending => self.owner.wait(&self.writing, cx),
            ready => {
                if let Poll::Ready(Ok(count)) = &ready
                    && turul_rt_executor::trace::path().is_some()
                {
                    let port = self.peer_addr().map_or(0, |peer| peer.port());
                    if turul_rt_executor::trace::traced_port(port) {
                        turul_rt_executor::trace::event(b'W', port, *count as u32);
                    }
                }
                ready
            }
        }""")
print("instrumented")
