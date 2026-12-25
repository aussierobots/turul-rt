def edit(p, pairs):
    s = open(p).read()
    for a, b in pairs:
        assert s.count(a) == 1, (p, a[:70], s.count(a))
        s = s.replace(a, b)
    open(p, 'w').write(s)
edit('turul-rt/crates/turul-rt-executor/src/lib.rs', [
 ("const STOLEN_AT_MOST: usize = 32;", """const STOLEN_AT_MOST: usize = 32;

/// Counts by value of: queue depth before a push to a worker's queue, workers asleep at that push, tasks moved by a
/// successful steal. Values above the last index count in it.
static SEEN: [[std::sync::atomic::AtomicU64; 513]; 3] =
    [const { [const { std::sync::atomic::AtomicU64::new(0) }; 513] }; 3];

fn seen(kind: usize, value: usize) {
    SEEN[kind][value.min(512)].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// The counts as `kind value count` lines.
pub fn seen_counts() -> String {
    let mut out = String::new();
    for (kind, name) in ["depth", "asleep", "moved"].iter().enumerate() {
        for (value, count) in SEEN[kind].iter().enumerate() {
            let count = count.load(std::sync::atomic::Ordering::Relaxed);
            if count > 0 {
                out.push_str(&format!("{name}\\t{value}\\t{count}\\n"));
            }
        }
    }
    out
}"""),
 ("""        let runnable = match self.slots.get(index).filter(|_| !yielded) {""",
  """        seen(0, self.locals[index].len() + self.slots.get(index).map_or(0, ConcurrentQueue::len));
        seen(1, self.idle.asleep_now());
        let runnable = match self.slots.get(index).filter(|_| !yielded) {"""),
 ("""                            if let Some(own) = own {
                                self.take_more(own, victim);
                            }""", """                            if let Some(own) = own {
                                let before = self.locals[own].len();
                                self.take_more(own, victim);
                                seen(2, 1 + self.locals[own].len().saturating_sub(before));
                            }"""),
])
edit('turul-rt/crates/turul-rt-executor/src/idle.rs', [
 ("    fn set_asleep(&self, worker: usize, asleep: bool) {", """    pub(crate) fn asleep_now(&self) -> usize {
        self.asleep.iter().filter(|flag| flag.load(Ordering::Relaxed)).count()
    }

    fn set_asleep(&self, worker: usize, asleep: bool) {"""),
])
edit('turul-rt/crates/turul-rt-core/src/probe.rs', [
 ('    std::fs::write(format!("{prefix}.names")', '    std::fs::write(format!("{prefix}.seen.tsv"), turul_rt_executor::seen_counts())?;\n    std::fs::write(format!("{prefix}.names")'),
])
