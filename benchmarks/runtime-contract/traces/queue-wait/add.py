p='turul-rt/crates/turul-rt-core/src/probe.rs'
s=open(p).read()
def sub(a,b):
    global s
    assert s.count(a)==1,(a[:60],s.count(a)); s=s.replace(a,b)
sub("    requests: Vec<Row>,\n}","""    requests: Vec<Row>,
    /// wake, waking thread, poll, polling thread, polls started on the polling thread since the wake, whether a
    /// polling thread woke it, task kind: every poll that followed a wake from outside its own poll.
    polls: Vec<[u64; 7]>,
}

static NAMES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

fn kind(name: &'static str) -> u64 {
    let mut names = NAMES.lock().expect("probe");
    let at = names.iter().position(|n| *n == name).unwrap_or_else(|| {
        names.push(name);
        names.len() - 1
    });
    at as u64
}""")
sub("            let data = Arc::new(Mutex::new(Data::default()));","""            let data = Arc::new(Mutex::new(Data::default()));
            data.lock().expect("probe").polls.reserve(4_000_000);""")
sub("    name: &'static str,\n    spawned: u64,","    name: &'static str,\n    kind: u64,\n    spawned: u64,")
sub("            name,\n            spawned: now(),","            name,\n            kind: kind(name),\n            spawned: now(),")
sub("        let (name, spawned) = (self.name, std::mem::take(&mut self.spawned));","""        let (name, spawned) = (self.name, std::mem::take(&mut self.spawned));
        let kind = self.kind;""")
sub("""        with(|data| {
            if spawned != 0 {""","""        with(|data| {
            if let Some(w) = woken.filter(|w| !w.during_poll) {
                data.polls
                    .push([w.at, w.by, began, here, own_ahead, u64::from(w.by_worker), kind]);
            }
            if spawned != 0 {""")
sub("""    for data in ALL.lock().expect("probe").iter() {
        let data = data.lock().expect("probe");""","""    let mut polls = std::io::BufWriter::new(std::fs::File::create(format!("{prefix}.polls.bin"))?);
    for data in ALL.lock().expect("probe").iter() {
        let data = data.lock().expect("probe");
        for row in &data.polls {
            for value in row {
                polls.write_all(&value.to_le_bytes())?;
            }
        }""")
sub("""    let mut out = std::io::BufWriter::new(std::fs::File::create(format!("{prefix}.hist.tsv"))?);""","""    std::fs::write(format!("{prefix}.names"), NAMES.lock().expect("probe").join("\\n"))?;
    let mut out = std::io::BufWriter::new(std::fs::File::create(format!("{prefix}.hist.tsv"))?);""")
open(p,'w').write(s)
