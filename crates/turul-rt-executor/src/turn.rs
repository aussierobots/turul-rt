//! How long a worker runs tasks before it returns to its driver.

use std::time::{Duration, Instant};

/// The whole of a turn by default, and the most tasks of a timed one.
pub(crate) const TASKS_PER_TURN: u32 = 200;

/// The most tasks an adaptive budget runs between two readings of the clock.
const LONGEST_STRIDE: u32 = 16;

/// When a worker that still has tasks to run returns to its driver, which is when a driver that polls I/O does so. A
/// task is never interrupted: a turn ends between two of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Turn {
    /// After this many tasks, at least one.
    Tasks(u32),
    /// Once this much time has passed since the turn's first task, by the clock after each task, or after 200 tasks.
    Elapsed(Duration),
    /// As [`Turn::Elapsed`], reading the clock only every few tasks while they are short: the number is doubled while a
    /// stride takes under a quarter of the time and halved while it takes over half, up to 16. Long tasks that follow
    /// short ones run for up to that stride before the clock is read, however long they take.
    Adaptive(Duration),
}

impl Turn {
    /// Whether the turn allows no task or no time, and so would run nothing.
    #[must_use]
    pub fn allows_nothing(self) -> bool {
        match self {
            Self::Tasks(tasks) => tasks == 0,
            Self::Elapsed(time) | Self::Adaptive(time) => time.is_zero(),
        }
    }
}

impl Turn {
    /// The text [`Turn::parse`] reads as this turn.
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::Tasks(count) => format!("tasks:{count}"),
            Self::Elapsed(time) => format!("elapsed:{}", time.as_micros()),
            Self::Adaptive(time) => format!("adaptive:{}", time.as_micros()),
        }
    }

    /// The turn `text` names: `tasks:64`, `elapsed:1000` or `adaptive:1000`, the times in microseconds. A turn that
    /// allows nothing is none.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (kind, count) = text.split_once(':')?;
        let count: u32 = count.parse().ok().filter(|count| *count > 0)?;
        let time = Duration::from_micros(u64::from(count));
        match kind {
            "tasks" => Some(Self::Tasks(count)),
            "elapsed" => Some(Self::Elapsed(time)),
            "adaptive" => Some(Self::Adaptive(time)),
            _ => None,
        }
    }
}

/// The turn each worker takes, and the clock a timed one reads.
#[derive(Clone, Copy)]
pub(crate) struct Budget {
    pub(crate) turn: Turn,
    pub(crate) now: Option<fn() -> Instant>,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            turn: Turn::Tasks(TASKS_PER_TURN),
            now: None,
        }
    }
}

/// How far one worker's turn has got.
pub(crate) struct Pace {
    ran: u32,
    /// Tasks between two readings of an adaptive budget, kept from one turn to the next.
    stride: u32,
    /// Tasks left before the next reading.
    left: u32,
    /// When the turn's first task began, and when the clock was last read, under a timed budget.
    since: Option<(Instant, Instant)>,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            ran: 0,
            stride: 1,
            left: 1,
            since: None,
        }
    }
}

impl Pace {
    /// A turn starts: nothing has run in it.
    pub(crate) fn start(&mut self) {
        self.ran = 0;
        self.left = self.stride;
        self.since = None;
    }

    /// Called before each task runs.
    pub(crate) fn before(&mut self, budget: &Budget) {
        if self.since.is_none()
            && let Some(now) = budget.now
        {
            let at = now();
            self.since = Some((at, at));
        }
    }

    /// Counts a task that has run. True when the turn is over.
    pub(crate) fn after(&mut self, budget: &Budget) -> bool {
        self.ran += 1;
        let (limit, time) = match budget.turn {
            Turn::Tasks(tasks) => return self.ran >= tasks.max(1),
            Turn::Elapsed(time) => (time, time),
            Turn::Adaptive(time) => {
                // A task destroyed in place of being run is counted without the clock having been read.
                self.left = self.left.saturating_sub(1);
                if self.left > 0 {
                    return self.ran >= TASKS_PER_TURN;
                }
                (time, time)
            }
        };
        let (Some(now), Some((began, read))) = (budget.now, self.since) else {
            return self.ran >= TASKS_PER_TURN;
        };
        let at = now();
        if matches!(budget.turn, Turn::Adaptive(_)) {
            let took = at.saturating_duration_since(read);
            if took < time / 4 {
                self.stride = (self.stride * 2).min(LONGEST_STRIDE);
            } else if took > time / 2 {
                self.stride = (self.stride / 2).max(1);
            }
            self.left = self.stride;
            self.since = Some((began, at));
        }
        at.saturating_duration_since(began) >= limit || self.ran >= TASKS_PER_TURN
    }
}
