"""Scratch copy of turul-http only: a connection that wakes itself while being polled is polled once more at once."""
import pathlib
import sys

p = pathlib.Path(sys.argv[1]) / "crates/turul-http/src/hyper/server.rs"
s = p.read_text()


def sub(old, new):
    global s
    assert s.count(old) == 1, old[:60]
    s = s.replace(old, new)


sub("        let polled = connection.as_mut().poll(cx);\n",
    """        own.outer.lock().unwrap().clone_from(cx.waker());
        own.state.store(POLLING, Ordering::SeqCst);
        let mut inner = std::task::Context::from_waker(&wrapped);
        let mut polled = connection.as_mut().poll(&mut inner);
        if polled.is_pending() && own.state.swap(POLLING, Ordering::SeqCst) == WOKEN {
            polled = connection.as_mut().poll(&mut inner);
        }
        if own.state.swap(IDLE, Ordering::SeqCst) == WOKEN && polled.is_pending() {
            cx.waker().wake_by_ref();
        }
""")
sub("    // An error here is the client's (reset, malformed request) and has no one to report to.\n",
    """    let own = Arc::new(Own { state: AtomicU8::new(IDLE), outer: Mutex::new(std::task::Waker::noop().clone()) });
    let wrapped = std::task::Waker::from(Arc::clone(&own));
    // An error here is the client's (reset, malformed request) and has no one to report to.
""")
sub("async fn serve<I, H>(", """const IDLE: u8 = 0;
const POLLING: u8 = 1;
const WOKEN: u8 = 2;

struct Own {
    state: AtomicU8,
    outer: Mutex<std::task::Waker>,
}

impl std::task::Wake for Own {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        if self.state.compare_exchange(POLLING, WOKEN, Ordering::SeqCst, Ordering::SeqCst).is_err()
            && self.state.load(Ordering::SeqCst) != WOKEN
        {
            let outer = self.outer.lock().unwrap().clone();
            outer.wake();
        }
    }
}

async fn serve<I, H>(""")
s = s.replace("use std::sync::Arc;\n", "use std::sync::{Arc, Mutex};\n", 1)
sub("use std::sync::atomic::{AtomicU64, Ordering};\n", "use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};\n")
p.write_text(s)
