//! What tokio's own builder can be told, set in code or by variable.

use std::ffi::OsString;
use std::io;

use turul_rt_core::BlockingLimits;

const EVENT_INTERVAL: &str = "TURUL_RT_TOKIO_EVENT_INTERVAL";
const GLOBAL_QUEUE_INTERVAL: &str = "TURUL_RT_TOKIO_GLOBAL_QUEUE_INTERVAL";
const BUSY_EVENTS: &str = "TURUL_RT_TOKIO_BUSY_EVENTS";
const EAGER_DRIVER_HANDOFF: &str = "TURUL_RT_TOKIO_EAGER_DRIVER_HANDOFF";
const DISABLE_LIFO_SLOT: &str = "TURUL_RT_TOKIO_DISABLE_LIFO_SLOT";

/// Settings of the tokio runtime. A setting left unset is tokio's own default.
///
/// Code decides. What code leaves unset is read from `TURUL_RT_TOKIO_EVENT_INTERVAL`,
/// `TURUL_RT_TOKIO_GLOBAL_QUEUE_INTERVAL`, `TURUL_RT_TOKIO_BUSY_EVENTS`, `TURUL_RT_TOKIO_EAGER_DRIVER_HANDOFF` (1) and
/// `TURUL_RT_TOKIO_DISABLE_LIFO_SLOT` (1). The last two settings need a build with `--cfg tokio_unstable`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct Options {
    event_interval: Option<u32>,
    global_queue_interval: Option<u32>,
    busy_events: Option<usize>,
    eager_driver_handoff: Option<bool>,
    lifo_slot: Option<bool>,
    pub(crate) blocking: Option<BlockingLimits>,
}

impl Options {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many tasks a worker runs before it looks for I/O and timers (`Builder::event_interval`).
    pub fn event_interval(mut self, ticks: u32) -> Self {
        self.event_interval = Some(ticks);
        self
    }

    /// How many tasks a worker runs before it takes one from the shared queue (`Builder::global_queue_interval`).
    pub fn global_queue_interval(mut self, ticks: u32) -> Self {
        self.global_queue_interval = Some(ticks);
        self
    }

    /// The most events a busy worker takes in one look (`Builder::max_io_events_per_busy_tick`).
    pub fn busy_events(mut self, most: usize) -> Self {
        self.busy_events = Some(most);
        self
    }

    /// Whether the I/O and timer drivers are handed on eagerly. Multi-thread runtimes and `tokio_unstable` only.
    pub fn eager_driver_handoff(mut self, eager: bool) -> Self {
        self.eager_driver_handoff = Some(eager);
        self
    }

    /// Whether a worker keeps its slot for the task woken last. Turning it off needs a multi-thread runtime and
    /// `tokio_unstable`.
    pub fn lifo_slot(mut self, kept: bool) -> Self {
        self.lifo_slot = Some(kept);
        self
    }

    /// The limits of `RuntimeHandle::spawn_blocking`: the jobs that run at once, those that may wait, how long an idle
    /// thread is kept and how long shutdown waits. [`BlockingLimits::default`] unless set. The jobs run on tokio's
    /// blocking pool, which is made large enough for them beyond tokio's own 512 threads.
    pub fn blocking(mut self, limits: BlockingLimits) -> Self {
        self.blocking = Some(limits);
        self
    }

    /// The settings to build with: what code set, and for the rest what `variable` says. A variable for worker
    /// threads is passed over by a runtime that has none; the same made in code is refused.
    fn resolve(
        mut self,
        variable: impl Fn(&str) -> Option<OsString>,
        workers: bool,
    ) -> io::Result<Self> {
        if self.event_interval == Some(0) || self.global_queue_interval == Some(0) {
            return Err(invalid("a tokio interval is above nought".to_owned()));
        }
        if self.busy_events == Some(0) {
            return Err(invalid(
                "a busy tokio worker takes at least one event".to_owned(),
            ));
        }
        let eager = self.eager_driver_handoff == Some(true);
        let no_slot = self.lifo_slot == Some(false);
        if (eager || no_slot) && !cfg!(tokio_unstable) {
            return Err(invalid(
                "eager driver hand-off and a runtime without the LIFO slot need a build with `--cfg tokio_unstable`"
                    .to_owned(),
            ));
        }
        if (eager || no_slot) && !workers {
            return Err(invalid(
                "eager driver hand-off and the LIFO slot are settings of worker threads".to_owned(),
            ));
        }
        let above_nought = |name| interval(name, variable(name));
        if self.event_interval.is_none() {
            self.event_interval = above_nought(EVENT_INTERVAL)?;
        }
        if self.global_queue_interval.is_none() {
            self.global_queue_interval = above_nought(GLOBAL_QUEUE_INTERVAL)?;
        }
        if self.busy_events.is_none() {
            self.busy_events = above_nought(BUSY_EVENTS)?.map(|events| events as usize);
        }
        if self.eager_driver_handoff.is_none()
            && switch(EAGER_DRIVER_HANDOFF, &variable)?
            && workers
        {
            self.eager_driver_handoff = Some(true);
        }
        if self.lifo_slot.is_none() && switch(DISABLE_LIFO_SLOT, &variable)? && workers {
            self.lifo_slot = Some(false);
        }
        Ok(self)
    }

    pub(crate) fn apply(
        self,
        builder: &mut tokio::runtime::Builder,
        workers: bool,
    ) -> io::Result<Self> {
        let settings = self.resolve(|name| std::env::var_os(name), workers)?;
        if let Some(ticks) = settings.event_interval {
            builder.event_interval(ticks);
        }
        if let Some(ticks) = settings.global_queue_interval {
            builder.global_queue_interval(ticks);
        }
        if let Some(events) = settings.busy_events {
            builder.max_io_events_per_busy_tick(events);
        }
        #[cfg(tokio_unstable)]
        {
            if settings.eager_driver_handoff == Some(true) {
                builder.enable_eager_driver_handoff();
            }
            if settings.lifo_slot == Some(false) {
                builder.disable_lifo_slot();
            }
        }
        Ok(settings)
    }

    /// These settings, as built with, on a runtime of `workers` threads, by name. `default` is one left to tokio, and
    /// `-` one that such a runtime has no use for.
    pub(crate) fn report(
        &self,
        workers: usize,
        blocking: BlockingLimits,
    ) -> Vec<(&'static str, String)> {
        let yes = |flag: bool| if flag { "yes" } else { "no" }.to_owned();
        let left = |set: Option<String>| set.unwrap_or("default".to_owned());
        let of_workers = |value: String| if workers > 0 { value } else { "-".to_owned() };
        vec![
            ("workers", workers.to_string()),
            (
                "event_interval",
                left(self.event_interval.map(|ticks| ticks.to_string())),
            ),
            (
                "global_queue_interval",
                left(self.global_queue_interval.map(|ticks| ticks.to_string())),
            ),
            (
                "busy_events",
                left(self.busy_events.map(|most| most.to_string())),
            ),
            (
                "eager_driver_handoff",
                of_workers(yes(self.eager_driver_handoff == Some(true))),
            ),
            ("lifo_slot", of_workers(yes(self.lifo_slot != Some(false)))),
            ("tokio_unstable", yes(cfg!(tokio_unstable))),
            ("blocking_threads", blocking.max_threads.to_string()),
            ("blocking_waiting", blocking.max_waiting_jobs.to_string()),
            (
                "blocking_idle_ms",
                blocking.idle_timeout.as_millis().to_string(),
            ),
            (
                "blocking_grace_ms",
                blocking.shutdown_grace.as_millis().to_string(),
            ),
        ]
    }
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// The number `name` asks for, from its value: `None` when it is not set.
fn interval(name: &str, value: Option<OsString>) -> io::Result<Option<u32>> {
    let Some(value) = value else {
        return Ok(None);
    };
    match value.to_str().and_then(|text| text.parse().ok()) {
        // Tokio panics on an interval of nought.
        Some(ticks) if ticks > 0 => Ok(Some(ticks)),
        _ => Err(invalid(format!(
            "{name} takes a whole number above nought, not {value:?}"
        ))),
    }
}

/// Whether `name` switches on a setting that tokio offers only to a build with `--cfg tokio_unstable`.
fn switch(name: &str, variable: &impl Fn(&str) -> Option<OsString>) -> io::Result<bool> {
    match variable(name) {
        None => Ok(false),
        Some(value) if value == "1" && cfg!(tokio_unstable) => Ok(true),
        Some(value) => Err(invalid(format!(
            "{name} takes 1, in a build with `--cfg tokio_unstable`, not {value:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::{
        BUSY_EVENTS, DISABLE_LIFO_SLOT, EAGER_DRIVER_HANDOFF, EVENT_INTERVAL,
        GLOBAL_QUEUE_INTERVAL, Options, interval,
    };

    #[test]
    fn an_interval_is_a_whole_number_above_nought() {
        let of = |text: &str| interval("NAME", Some(text.into()));
        assert_eq!(interval("NAME", None).ok(), Some(None));
        assert_eq!(of("31").ok(), Some(Some(31)));
        for wrong in ["0", "", "-1", "1.5", "often"] {
            assert!(of(wrong).is_err(), "{wrong:?} was taken");
        }
    }

    #[test]
    fn code_decides_and_a_variable_fills_what_it_leaves() {
        let variable = |name: &str| {
            [(EVENT_INTERVAL, "7"), (BUSY_EVENTS, "32")]
                .iter()
                .find(|(set, _)| *set == name)
                .map(|(_, value)| OsString::from(value))
        };
        let resolved = Options::new()
            .event_interval(13)
            .resolve(variable, true)
            .expect("applies");
        assert_eq!(resolved, Options::new().event_interval(13).busy_events(32));
    }

    #[test]
    fn every_setting_has_its_variable() {
        let only = |wanted: &'static str, value: &'static str| {
            move |name: &str| (name == wanted).then(|| OsString::from(value))
        };
        let resolved = Options::new().resolve(only(GLOBAL_QUEUE_INTERVAL, "31"), true);
        assert_eq!(
            resolved.expect("applies"),
            Options::new().global_queue_interval(31)
        );
        // These two need a build with `--cfg tokio_unstable`, and are refused, not dropped, without it.
        for name in [EAGER_DRIVER_HANDOFF, DISABLE_LIFO_SLOT] {
            let resolved = Options::new().resolve(only(name, "1"), true);
            assert_eq!(resolved.is_ok(), cfg!(tokio_unstable), "{name}");
        }
    }

    #[test]
    fn what_cannot_apply_is_refused_in_code() {
        let none = |_: &str| None;
        for wrong in [
            Options::new().event_interval(0),
            Options::new().global_queue_interval(0),
            Options::new().busy_events(0),
        ] {
            assert!(wrong.resolve(none, true).is_err(), "{wrong:?} was taken");
        }
        // Either the build or the runtime without workers cannot take it.
        assert!(
            Options::new()
                .lifo_slot(false)
                .resolve(none, false)
                .is_err()
        );
        assert!(
            Options::new()
                .lifo_slot(true)
                .eager_driver_handoff(false)
                .resolve(none, false)
                .is_ok()
        );
    }
}
