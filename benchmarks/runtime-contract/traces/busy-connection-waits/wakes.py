import pathlib
import sys

p = pathlib.Path(sys.argv[1]) / "crates/turul-rt-executor/src/lib.rs"
s = p.read_text()
old = "        this.inner.poll(cx)\n    }\n}\n"
assert s.count(old) == 1
s = s.replace(old, """        if std::env::var_os("TURUL_WAKES").is_none() {
            return this.inner.poll(cx);
        }
        let noting = Arc::new(Noting(cx.waker().clone()));
        NOTING.with(|n| n.set(Arc::as_ptr(&noting) as usize));
        let waker = Waker::from(noting);
        let polled = this.inner.poll(&mut Context::from_waker(&waker));
        NOTING.with(|n| n.set(0));
        polled
    }
}

thread_local! { static NOTING: Cell<usize> = const { Cell::new(0) }; }
static SELF_WAKES: AtomicUsize = AtomicUsize::new(0);
struct Noting(Waker);
impl std::task::Wake for Noting {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        if NOTING.with(Cell::get) == Arc::as_ptr(self) as usize {
            let n = SELF_WAKES.fetch_add(1, Ordering::Relaxed);
            if (20..23).contains(&n) {
                eprintln!("SELF-WAKE {n}\\n{}", std::backtrace::Backtrace::force_capture());
            }
        }
        self.0.wake_by_ref();
    }
}
""")
p.write_text(s)
