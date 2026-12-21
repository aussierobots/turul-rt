//! Dispatch policies compared over real executors, under skewed load with open-loop arrivals.
//!
//! One thread offers requests at a fixed average rate (exponential gaps), each stamped with the time it should have
//! arrived, so a slow server cannot slow the offered load and hide its own tail. Of the requests 5% are heavy (about 1 ms
//! of computing), 1% are control operations (a status or a cancel: almost nothing to do) and the rest are short (about
//! 20 microseconds). Latency is the time from the intended arrival to completion. The same stream is offered under:
//!
//! - `shared`: one executor with all the workers, which balances by itself;
//! - `local`: one executor for each worker, each request going to a random worker, as a connection pinned by the kernel
//!   would, and never moving;
//! - `p2c`: as `local`, but each request goes to the less loaded, by tasks outstanding, of two random workers;
//! - `hybrid`: as `p2c`, but load is the estimated work outstanding (a heavy request counts 50, a short one 1) and a
//!   control operation goes to the least loaded worker of all;
//! - `classes`: as `local`, with the workers split in two halves, heavy requests only on one half and the rest on the
//!   other;
//! - `borrow`: as `classes`, with the first worker kept for control operations and short requests only, and a heavy
//!   request that finds its workers busy with heavy requests borrowing an idle worker of the short half (never the kept
//!   one); a short request avoids a worker that is running a borrowed heavy request;
//! - `jiq`: a request goes to a worker with nothing outstanding if there is one (found from a random start), else to a
//!   random worker, as when idle workers advertise themselves;
//! - `spill`: as `hybrid`, but a request that would go to a worker with `SPILL_WEIGHT` or more outstanding goes to one
//!   shared executor that every worker also runs, so that it can be taken by whichever worker is free.
//!
//! `skew/<series>/<policy>/<load>` with load the fraction of the workers' capacity offered (0.4, 0.7).

use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const HEAVY_WEIGHT: usize = 50;
const SPILL_WEIGHT: usize = 100;
const HEAVY_FRACTION: f64 = 0.05;
const CONTROL_FRACTION: f64 = 0.01;
const SHORT_MICROS: f64 = 20.0;
const HEAVY_MICROS: f64 = 1000.0;
const CONTROL_MICROS: f64 = 1.0;
const SECONDS: u64 = 10;

/// What a policy can dispatch onto.
pub trait Spawn: Clone + Send + Sync + 'static {
    fn spawn(&self, future: impl Future<Output = ()> + Send + 'static);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    Shared,
    Local,
    P2c,
    Hybrid,
    Classes,
    Borrow,
    Jiq,
    Spill,
}

impl Policy {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "shared" => Self::Shared,
            "local" => Self::Local,
            "p2c" => Self::P2c,
            "hybrid" => Self::Hybrid,
            "classes" => Self::Classes,
            "borrow" => Self::Borrow,
            "jiq" => Self::Jiq,
            "spill" => Self::Spill,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Short,
    Heavy,
    Control,
}

struct Worker<S> {
    spawner: S,
    tasks: AtomicUsize,
    weight: AtomicUsize,
}

#[derive(Default)]
struct Latencies {
    short: Mutex<Vec<u32>>,
    heavy: Mutex<Vec<u32>>,
    control: Mutex<Vec<u32>>,
}

pub fn work(seed: u64, rounds: u64) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325 ^ seed;
    for index in 0..rounds {
        hash ^= index & 0xff;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    std::hint::black_box(hash)
}

/// Rounds of `work` that take one microsecond on this machine.
fn rounds_per_micro() -> f64 {
    const ROUNDS: u64 = 5_000_000;
    let began = Instant::now();
    work(1, ROUNDS);
    ROUNDS as f64 / (began.elapsed().as_secs_f64() * 1e6)
}

fn next(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn unit(seed: &mut u64) -> f64 {
    (next(seed) >> 11) as f64 / (1u64 << 53) as f64
}

fn percentile(sorted: &[u32], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    f64::from(sorted[((sorted.len() as f64 - 1.0) * fraction).round() as usize])
}

/// The worker a request goes to, or `None` for the shared executor.
fn pick<S>(policy: Policy, class: Class, workers: &[Worker<S>], seed: &mut u64) -> Option<usize> {
    let count = workers.len();
    let random = |seed: &mut u64| (next(seed) % count as u64) as usize;
    let two = |seed: &mut u64| {
        let first = random(seed);
        let mut second = random(seed);
        while second == first {
            second = random(seed);
        }
        (first, second)
    };
    let by_weight = |seed: &mut u64| {
        if class == Class::Control {
            (0..count)
                .min_by_key(|&index| workers[index].weight.load(Ordering::Relaxed))
                .unwrap_or(0)
        } else {
            let (a, b) = two(seed);
            if workers[a].weight.load(Ordering::Relaxed)
                <= workers[b].weight.load(Ordering::Relaxed)
            {
                a
            } else {
                b
            }
        }
    };
    match policy {
        Policy::Shared | Policy::Local => Some(random(seed)),
        Policy::P2c => {
            let (a, b) = two(seed);
            Some(
                if workers[a].tasks.load(Ordering::Relaxed)
                    <= workers[b].tasks.load(Ordering::Relaxed)
                {
                    a
                } else {
                    b
                },
            )
        }
        Policy::Hybrid => Some(by_weight(seed)),
        Policy::Classes => {
            let half = count / 2;
            Some(if class == Class::Heavy {
                half + (next(seed) % (count - half) as u64) as usize
            } else {
                (next(seed) % half as u64) as usize
            })
        }
        Policy::Borrow => {
            let half = count / 2;
            let weight = |index: usize| workers[index].weight.load(Ordering::Relaxed);
            match class {
                Class::Control => Some(0),
                Class::Short => {
                    // The kept worker never runs a heavy request, so there is always a worker to choose.
                    let free: Vec<usize> = (0..half)
                        .filter(|&index| weight(index) < HEAVY_WEIGHT)
                        .collect();
                    Some(free[(next(seed) % free.len() as u64) as usize])
                }
                Class::Heavy => {
                    let start = (next(seed) % (count - half) as u64) as usize;
                    let own = (0..count - half)
                        .map(|offset| half + (start + offset) % (count - half))
                        .min_by_key(|&index| workers[index].tasks.load(Ordering::Relaxed))
                        .unwrap_or(half);
                    if weight(own) >= HEAVY_WEIGHT {
                        let idle = (1..half)
                            .find(|&index| workers[index].tasks.load(Ordering::Relaxed) == 0);
                        Some(idle.unwrap_or(own))
                    } else {
                        Some(own)
                    }
                }
            }
        }
        Policy::Jiq => {
            let start = random(seed);
            Some(
                (0..count)
                    .map(|offset| (start + offset) % count)
                    .find(|&index| workers[index].tasks.load(Ordering::Relaxed) == 0)
                    .unwrap_or(start),
            )
        }
        Policy::Spill => {
            let chosen = by_weight(seed);
            (workers[chosen].weight.load(Ordering::Relaxed) < SPILL_WEIGHT).then_some(chosen)
        }
    }
}

/// The body of a request that only computes.
pub async fn compute(seed: u64, rounds: u64) {
    work(seed, rounds);
}

/// Offers load for `SECONDS` and emits the latency of the short and control requests, `emit(unit, value)`. `request`
/// makes the body of one request from its number and the rounds of computing it asks for.
///
/// `shared` is the one executor of the `shared` policy; `locals` are the one-worker executors of the others.
pub fn run<S: Spawn, F: Future<Output = ()> + Send + 'static>(
    policy: Policy,
    load: f64,
    shared: Option<S>,
    locals: Vec<S>,
    workers: usize,
    emit: fn(&str, f64),
    request: impl Fn(u64, u64) -> F,
) {
    let overflow = shared.clone();
    let rate_per_micro = rounds_per_micro();
    let mean_micros = HEAVY_FRACTION * HEAVY_MICROS
        + CONTROL_FRACTION * CONTROL_MICROS
        + (1.0 - HEAVY_FRACTION - CONTROL_FRACTION) * SHORT_MICROS;
    let offered = load * workers as f64 / (mean_micros * 1e-6);
    let pool: Vec<Worker<S>> = if policy == Policy::Shared {
        vec![Worker {
            spawner: shared.expect("the shared policy has an executor"),
            tasks: AtomicUsize::new(0),
            weight: AtomicUsize::new(0),
        }]
    } else {
        locals
            .into_iter()
            .map(|spawner| Worker {
                spawner,
                tasks: AtomicUsize::new(0),
                weight: AtomicUsize::new(0),
            })
            .collect()
    };
    let pool = Arc::new(pool);
    let spilled = Arc::new(AtomicUsize::new(0));
    let mut spilled_total = 0u64;
    let latencies = Arc::new(Latencies::default());
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let began = Instant::now();
    let mut due = Duration::ZERO;
    let end = Duration::from_secs(SECONDS);
    let mut sent = 0u64;
    while due < end {
        due += Duration::from_secs_f64(-unit(&mut seed).max(1e-12).ln() / offered);
        while began.elapsed() < due {
            std::hint::spin_loop();
        }
        let roll = unit(&mut seed);
        let class = if roll < HEAVY_FRACTION {
            Class::Heavy
        } else if roll < HEAVY_FRACTION + CONTROL_FRACTION {
            Class::Control
        } else {
            Class::Short
        };
        let at = if policy == Policy::Shared {
            Some(0)
        } else {
            pick(policy, class, &pool, &mut seed)
        };
        let micros = match class {
            Class::Heavy => HEAVY_MICROS,
            Class::Short => SHORT_MICROS,
            Class::Control => CONTROL_MICROS,
        };
        let weight = match class {
            Class::Heavy => HEAVY_WEIGHT,
            Class::Short => 1,
            Class::Control => 0,
        };
        let rounds = (micros * rate_per_micro) as u64;
        let (pool_for_task, latencies_for_task) = (Arc::clone(&pool), Arc::clone(&latencies));
        if let Some(at) = at {
            pool[at].tasks.fetch_add(1, Ordering::Relaxed);
            pool[at].weight.fetch_add(weight, Ordering::Relaxed);
        } else {
            spilled.fetch_add(1, Ordering::Relaxed);
            spilled_total += 1;
        }
        let spawner = at.map_or_else(
            || {
                overflow
                    .clone()
                    .expect("the spill policy has a shared executor")
            },
            |at| pool[at].spawner.clone(),
        );
        let spilled_for_task = Arc::clone(&spilled);
        let spawned = began + due;
        let body = request(sent, rounds);
        spawner.spawn(async move {
            body.await;
            let latency = Instant::now()
                .saturating_duration_since(spawned)
                .as_micros()
                .min(u128::from(u32::MAX)) as u32;
            if let Some(at) = at {
                let slot = &pool_for_task[at];
                slot.tasks.fetch_sub(1, Ordering::Relaxed);
                slot.weight.fetch_sub(weight, Ordering::Relaxed);
            } else {
                spilled_for_task.fetch_sub(1, Ordering::Relaxed);
            }
            let list = match class {
                Class::Short => &latencies_for_task.short,
                Class::Heavy => &latencies_for_task.heavy,
                Class::Control => &latencies_for_task.control,
            };
            list.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(latency);
        });
        sent += 1;
    }
    // Let what was offered finish, for up to five seconds.
    let drain = Instant::now();
    while drain.elapsed() < Duration::from_secs(5)
        && (spilled.load(Ordering::Relaxed) != 0
            || pool
                .iter()
                .any(|worker| worker.tasks.load(Ordering::Relaxed) != 0))
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    let take = |list: &Mutex<Vec<u32>>| {
        let mut values = std::mem::take(&mut *list.lock().unwrap_or_else(PoisonError::into_inner));
        values.sort_unstable();
        values
    };
    let (short, heavy, control) = (
        take(&latencies.short),
        take(&latencies.heavy),
        take(&latencies.control),
    );
    emit("offered_per_s", offered);
    emit(
        "completed_per_s",
        (short.len() + heavy.len() + control.len()) as f64 / SECONDS as f64,
    );
    emit("short_p50_us", percentile(&short, 0.5));
    emit("short_p99_us", percentile(&short, 0.99));
    emit("short_p999_us", percentile(&short, 0.999));
    emit("control_p99_us", percentile(&control, 0.99));
    emit("control_p999_us", percentile(&control, 0.999));
    emit("heavy_p50_us", percentile(&heavy, 0.5));
    emit("spilled_share", spilled_total as f64 / sent.max(1) as f64);
    emit(
        "lost",
        (sent as usize - short.len() - heavy.len() - control.len()) as f64,
    );
}
