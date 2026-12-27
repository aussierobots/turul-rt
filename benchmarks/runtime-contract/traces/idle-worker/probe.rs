//! Measurement only: whether another worker was free while a queued task waited.

use std::io::Write;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed, Ordering::SeqCst, fence};
use std::sync::{Mutex, Once, OnceLock};
use std::time::{Duration, Instant};

const WORKERS: usize = 8;
pub(crate) const LOCAL: u32 = 0;
pub(crate) const SLOT: u32 = 1;
pub(crate) const YIELDED: u32 = 2;
pub(crate) const SHARED: u32 = 3;
const NOBODY: u32 = 15;
/// Waits of at least this many nanoseconds are summed apart, one group per value.
const FROM: [u64; 4] = [0, 100_000, 250_000, 500_000];
const FIELDS: usize = 17;
const NAMES: [&str; FIELDS] = [
    "n", "wait", "alone", "coming", "alone_half", "free_half", "free_none", "local", "slot", "yielded", "shared",
    "ahead", "elsewhere", "cpu_shared", "cpu_known", "free_tenth", "crowded",
];

/// What a queued task carries.
#[derive(Debug, Default)]
pub struct Stamp {
    at: AtomicU64,
    alone: AtomicU64,
    coming: AtomicU64,
    crowded: AtomicU64,
    /// Queue kind, the worker whose queue holds it, tasks ahead of it, and whether its CPU was shared.
    info: AtomicU64,
}

fn now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

#[derive(Default)]
struct Clock {
    asleep: u32,
    inflight: u32,
    last: u64,
    alone: u64,
    coming: u64,
    /// Of `coming`, the time with another worker still asleep.
    crowded: u64,
    woken_at: [u64; WORKERS],
    /// Whether the worker's last CPU had another awake worker on it when it was woken.
    onto_busy: [bool; WORKERS],
}

static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);
static SEQ: AtomicU64 = AtomicU64::new(0);
static ALONE: AtomicU64 = AtomicU64::new(0);
static COMING: AtomicU64 = AtomicU64::new(0);
static LAST: AtomicU64 = AtomicU64::new(0);
static CROWDED: AtomicU64 = AtomicU64::new(0);
/// Arrivals: late onto a busy CPU, late onto another, prompt onto a busy CPU, prompt onto another.
static LATE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static ASLEEP: AtomicU32 = AtomicU32::new(0);
static INFLIGHT: AtomicU32 = AtomicU32::new(0);
static CPUS: [AtomicU32; WORKERS] = [const { AtomicU32::new(u32::MAX) }; WORKERS];
static SUMS: [[[AtomicU64; FIELDS]; FROM.len()]; WORKERS] =
    [const { [const { [const { AtomicU64::new(0) }; FIELDS] }; FROM.len()] }; WORKERS];
/// Eight buckets to each power of two: a task's wait, and a woken worker's time to arrive.
static WAITS: [AtomicU64; 512] = [const { AtomicU64::new(0) }; 512];
static ARRIVALS: [AtomicU64; 512] = [const { AtomicU64::new(0) }; 512];

fn bucket(value: u64) -> usize {
    if value < 8 {
        return value as usize;
    }
    let shift = 63 - value.leading_zeros() - 3;
    ((shift + 1) * 8 + ((value >> shift) as u32 - 8)) as usize
}

/// The time so far with a worker asleep and none woken, and with a woken worker not yet running.
fn read() -> (u64, u64, u64) {
    loop {
        let before = SEQ.load(SeqCst);
        let (mut alone, mut coming) = (ALONE.load(Relaxed), COMING.load(Relaxed));
        let mut crowded = CROWDED.load(Relaxed);
        let since = now().saturating_sub(LAST.load(Relaxed));
        if INFLIGHT.load(Relaxed) != 0 {
            coming += since;
            if ASLEEP.load(Relaxed) != 0 {
                crowded += since;
            }
        } else if ASLEEP.load(Relaxed) != 0 {
            alone += since;
        }
        fence(SeqCst);
        if before % 2 == 0 && SEQ.load(SeqCst) == before {
            return (alone, coming, crowded);
        }
        std::hint::spin_loop();
    }
}

fn change(f: impl FnOnce(&mut Clock, u64)) {
    let mut clock = CLOCK.lock().expect("probe");
    let clock = clock.get_or_insert_with(Clock::default);
    let at = now();
    let since = at.saturating_sub(clock.last);
    if clock.inflight != 0 {
        clock.coming += since;
        if clock.asleep != 0 {
            clock.crowded += since;
        }
    } else if clock.asleep != 0 {
        clock.alone += since;
    }
    clock.last = at;
    f(clock, at);
    SEQ.fetch_add(1, SeqCst);
    fence(SeqCst);
    ALONE.store(clock.alone, Relaxed);
    COMING.store(clock.coming, Relaxed);
    CROWDED.store(clock.crowded, Relaxed);
    LAST.store(clock.last, Relaxed);
    ASLEEP.store(clock.asleep, Relaxed);
    INFLIGHT.store(clock.inflight, Relaxed);
    SEQ.fetch_add(1, SeqCst);
}

/// Worker `worker` is listed as having nothing to run.
pub(crate) fn sleeps(worker: usize) {
    change(|c, _| {
        c.asleep |= 1 << worker;
        c.inflight &= !(1 << worker);
    });
}

/// Worker `worker` has been woken and is not running yet.
pub(crate) fn woken(worker: usize) {
    let cpu = CPUS[worker].load(Relaxed);
    change(|c, at| {
        c.onto_busy[worker] = cpu != u32::MAX
            && (0..WORKERS).any(|other| {
                other != worker && c.asleep & (1 << other) == 0 && CPUS[other].load(Relaxed) == cpu
            });
        c.asleep &= !(1 << worker);
        c.inflight |= 1 << worker;
        c.woken_at[worker] = at;
    });
}

/// Worker `worker` is running its loop.
pub(crate) fn awake(worker: usize) {
    if (ASLEEP.load(SeqCst) | INFLIGHT.load(SeqCst)) & (1 << worker) == 0 {
        return;
    }
    change(|c, at| {
        if c.inflight & (1 << worker) != 0 {
            let took = at.saturating_sub(c.woken_at[worker]);
            ARRIVALS[bucket(took)].fetch_add(1, Relaxed);
            let group = usize::from(took < 100_000) * 2 + usize::from(!c.onto_busy[worker]);
            LATE[group].fetch_add(1, Relaxed);
        }
        c.asleep &= !(1 << worker);
        c.inflight &= !(1 << worker);
    });
}

/// A task is about to be queued, on `worker`'s queue of `kind` behind `ahead` others.
pub(crate) fn queued(stamp: &Stamp, kind: u32, worker: Option<usize>, ahead: usize) {
    let owner = worker.map_or(NOBODY, |w| w as u32);
    let (mut known, mut shared) = (0, 0);
    if let Some(owner) = worker {
        let cpu = CPUS[owner].load(Relaxed);
        if cpu != u32::MAX {
            known = 1;
            let asleep = ASLEEP.load(Relaxed);
            shared = u64::from((0..WORKERS).any(|other| {
                other != owner && asleep & (1 << other) == 0 && CPUS[other].load(Relaxed) == cpu
            }));
        }
    }
    let (alone, coming, crowded) = read();
    stamp.alone.store(alone, Relaxed);
    stamp.crowded.store(crowded, Relaxed);
    stamp.coming.store(coming, Relaxed);
    stamp.info.store(
        u64::from(kind) | u64::from(owner) << 4 | shared << 8 | known << 9 | (ahead as u64) << 16,
        Relaxed,
    );
    stamp.at.store(now(), SeqCst);
}

/// Worker `worker` is about to run a task.
pub(crate) fn runs(worker: usize, stamp: &Stamp) {
    static DUMP: Once = Once::new();
    DUMP.call_once(dump);
    #[cfg(target_os = "linux")]
    CPUS[worker].store(rustix::thread::sched_getcpu() as u32, Relaxed);
    let at = stamp.at.swap(0, SeqCst);
    if at == 0 {
        return;
    }
    let (alone, coming, crowded) = read();
    let wait = now().saturating_sub(at);
    let alone = alone.saturating_sub(stamp.alone.load(Relaxed)).min(wait);
    let coming = coming.saturating_sub(stamp.coming.load(Relaxed)).min(wait);
    let crowded = crowded.saturating_sub(stamp.crowded.load(Relaxed)).min(coming);
    let info = stamp.info.load(Relaxed);
    let (kind, owner) = ((info & 15) as usize, ((info >> 4) & 15) as u32);
    let free = alone + coming;
    let values: [u64; FIELDS] = [
        1,
        wait,
        alone,
        coming,
        u64::from(alone * 2 >= wait),
        u64::from(free * 2 >= wait),
        u64::from(free == 0),
        u64::from(kind == 0),
        u64::from(kind == 1),
        u64::from(kind == 2),
        u64::from(kind == 3),
        info >> 16,
        u64::from(owner != NOBODY && owner != worker as u32),
        (info >> 8) & 1,
        (info >> 9) & 1,
        u64::from(free * 10 >= wait),
        crowded,
    ];
    for (group, from) in FROM.iter().enumerate() {
        if wait >= *from {
            for (field, value) in values.iter().enumerate() {
                SUMS[worker][group][field].fetch_add(*value, Relaxed);
            }
        }
    }
    WAITS[bucket(wait)].fetch_add(1, Relaxed);
}

/// Every quarter of a second, the totals so far as one line, to the file `TURUL_PROBE` names with the process id.
fn dump() {
    let Ok(path) = std::env::var("TURUL_PROBE") else {
        return;
    };
    #[allow(clippy::disallowed_methods)]
    std::thread::spawn(move || {
        let mut file = std::fs::File::create(format!("{path}.{}", std::process::id())).expect("probe");
        loop {
            std::thread::sleep(Duration::from_millis(250));
            let (alone, coming, _) = read();
            let mut line = format!("at={} alone_total={alone} coming_total={coming}", now());
            for (group, from) in FROM.iter().enumerate() {
                for (field, name) in NAMES.iter().enumerate() {
                    let sum: u64 = SUMS.iter().map(|w| w[group][field].load(Relaxed)).sum();
                    line.push_str(&format!(" {name}@{}={sum}", from / 1000));
                }
            }
            for (name, count) in ["late_busy", "late_free", "prompt_busy", "prompt_free"].iter().zip(&LATE) {
                line.push_str(&format!(" {name}={}", count.load(Relaxed)));
            }
            for (label, hist) in [("waits", &WAITS), ("arrivals", &ARRIVALS)] {
                line.push_str(&format!(" {label}="));
                for (at, count) in hist.iter().enumerate() {
                    let count = count.load(Relaxed);
                    if count != 0 {
                        line.push_str(&format!("{at}:{count},"));
                    }
                }
            }
            writeln!(file, "{line}").expect("probe");
        }
    });
}
