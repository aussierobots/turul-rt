//! What the executor did, counted for each worker when the `counters` feature is on, for measuring a policy. Without the
//! feature nothing is stored and counting is empty.

/// Something a worker, or a thread that is no worker, did.
#[derive(Clone, Copy)]
pub(crate) enum Event {
    /// Ran a task.
    Ran,
    /// Took a task from another worker's queue or slot.
    Stole,
    /// Queued a task in its own slot.
    QueuedInSlot,
    /// Queued a task on a worker's queue.
    QueuedLocally,
    /// Queued a task on the shared queue.
    QueuedShared,
    /// Asked for a sleeping worker to be woken, whether or not one was; a worker that is being dropped is not counted.
    AskedToWake,
    /// Found nothing to run and returned to its driver to wait.
    Slept,
    /// Was woken, looked and found nothing to run.
    WokenForNothing,
    /// Woke on its own timer, as the watcher, and looked at the other workers.
    Looked,
}

#[cfg(feature = "counters")]
pub(crate) const NAMES: [&str; 9] = [
    "ran",
    "stolen",
    "queued_in_slot",
    "queued_locally",
    "queued_shared",
    "wake_requests",
    "slept",
    "woken_for_nothing",
    "watcher_looks",
];

/// One worker's counts, on cache lines of its own so that counting adds no sharing between workers.
#[cfg(feature = "counters")]
#[derive(Default)]
#[repr(align(128))]
struct Row([std::sync::atomic::AtomicU64; NAMES.len()]);

pub(crate) struct Counts {
    /// One row for each worker and a last one for every thread that is not a worker.
    #[cfg(feature = "counters")]
    rows: Box<[Row]>,
}

impl Counts {
    pub(crate) fn new(workers: usize) -> Self {
        #[cfg(not(feature = "counters"))]
        let _ = workers;
        Self {
            #[cfg(feature = "counters")]
            rows: (0..=workers).map(|_| Row::default()).collect(),
        }
    }

    #[inline]
    #[cfg_attr(not(feature = "counters"), allow(clippy::unused_self))]
    pub(crate) fn note(&self, worker: Option<usize>, event: Event) {
        #[cfg(feature = "counters")]
        {
            let last = self.rows.len() - 1;
            let row = &self.rows[worker.map_or(last, |worker| worker.min(last))];
            row.0[event as usize].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        #[cfg(not(feature = "counters"))]
        let _ = (worker, event);
    }

    /// The name of each count with its total over the rows.
    #[cfg(feature = "counters")]
    pub(crate) fn totals(&self) -> impl Iterator<Item = (&'static str, u64)> {
        NAMES.iter().enumerate().map(|(at, name)| {
            let total = self
                .rows
                .iter()
                .map(|row| row.0[at].load(std::sync::atomic::Ordering::Relaxed))
                .sum();
            (*name, total)
        })
    }
}
