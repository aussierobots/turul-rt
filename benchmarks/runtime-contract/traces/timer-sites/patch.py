"""`patch.py DIR`: counts, in a scratch copy of this repository at DIR, every runtime timer by the code that made it."""
import pathlib, sys
root = pathlib.Path(sys.argv[1]) / "crates/turul-rt-native/src"
(root / "timer_sites.rs").write_text('''use std::backtrace::Backtrace;
use std::collections::BTreeMap;
use std::sync::Mutex;

static SITES: Mutex<BTreeMap<String, [u64; 3]>> = Mutex::new(BTreeMap::new());

pub(crate) fn site() -> String {
    let all = Backtrace::force_capture().to_string();
    let found: Vec<&str> = all
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("at ") && line.contains("/turul-http/"))
        .filter_map(|line| line.split_once("/turul-http/").map(|(_, rest)| rest))
        .take(3)
        .collect();
    found.join(" <- ")
}

pub(crate) struct Registered {
    site: String,
    pub(crate) expired: bool,
}

impl Registered {
    pub(crate) fn new(site: String) -> Self {
        SITES.lock().unwrap().entry(site.clone()).or_default()[0] += 1;
        Self { site, expired: false }
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        let at = if self.expired { 1 } else { 2 };
        SITES.lock().unwrap().entry(self.site.clone()).or_default()[at] += 1;
    }
}

pub(crate) fn print() {
    for (site, [registered, expired, dropped]) in SITES.lock().unwrap().iter() {
        eprintln!("timer\\t{registered}\\t{expired}\\t{dropped}\\t{site}");
    }
}
''')
lib = root / "lib.rs"
s = lib.read_text()
def edit(a, b):
    global s
    assert s.count(a) == 1, a
    s = s.replace(a, b)
edit("mod driving;", "mod driving;\nmod timer_sites;")
edit('''        #[cfg(feature = "counters")]
        let sockets = Arc::clone(&self.1);
        Box::pin(async move {''', '''        #[cfg(feature = "counters")]
        let sockets = Arc::clone(&self.1);
        let site = timer_sites::site();
        Box::pin(async move {''')
edit("            async_io::Timer::at(deadline).await;\n", "            let mut registered = timer_sites::Registered::new(site);\n            async_io::Timer::at(deadline).await;\n            registered.expired = true;\n")
edit("        counts.extend(self.sockets.counts());\n", "        counts.extend(self.sockets.counts());\n        timer_sites::print();\n")
lib.write_text(s)
