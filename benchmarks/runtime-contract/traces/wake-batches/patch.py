"""Scratch counting of wake-ups and event batches, applied to a throwaway copy only."""
import pathlib
import sys

root = pathlib.Path(sys.argv[1]) / "crates/turul-rt-native"


def edit(name, old, new, count=1):
    path = root / name
    text = path.read_text()
    assert text.count(old) == count, (name, old, text.count(old))
    path.write_text(text.replace(old, new))


edit("Cargo.toml", "turul-rt-executor = { workspace = true }\nasync-executor",
     'turul-rt-executor = { workspace = true, features = ["counters"] }\nasync-executor')
edit("src/lib.rs", """        Self::Own {
            executor: Arc::new(turns.apply(executor)),""", """        let executor = Arc::new(turns.apply(executor));
        let seen = executor.clone();
        std::thread::spawn(move || {
            let file = format!("/u01/tmp/turul-count/counts.{}", std::process::id());
            let named = ["TURN", "BUSY_EVENTS", "NEXT_TASK_SLOT", "NEXT_TASK_NEWEST"]
                .map(|name| std::env::var(format!("TURUL_RT_NATIVE_{name}")).unwrap_or_default());
            loop {
                std::thread::sleep(std::time::Duration::from_millis(500));
                let line = format!("{named:?} {:?} {:?}", seen.counts(), crate::driving::batches());
                let _ = std::fs::write(&file, line);
            }
        });
        Self::Own {
            executor,""")
path = root / "src/driving.rs"
text = path.read_text()
parts = text.split("self.wake_woken(wake);")
assert len(parts) == 3, len(parts)
text = parts[0] + "count_batch(0, wake.len());\n        self.wake_woken(wake);" + parts[1] \
    + "count_batch(1, wake.len());\n            self.wake_woken(wake);" + parts[2]
text += """
// Looks by a busy worker, then waits by an idle one: batches, empty ones, wakers, and batches of two or more.
static BATCHES: [[std::sync::atomic::AtomicU64; 4]; 2] =
    [const { [const { std::sync::atomic::AtomicU64::new(0) }; 4] }; 2];

fn count_batch(kind: usize, wakers: usize) {
    let add = |at: usize, by: u64| BATCHES[kind][at].fetch_add(by, std::sync::atomic::Ordering::Relaxed);
    add(0, 1);
    add(1, u64::from(wakers == 0));
    add(2, wakers as u64);
    add(3, u64::from(wakers >= 2));
}

pub(crate) fn batches() -> [[u64; 4]; 2] {
    std::array::from_fn(|kind| {
        std::array::from_fn(|at| BATCHES[kind][at].load(std::sync::atomic::Ordering::Relaxed))
    })
}
"""
path.write_text(text)
