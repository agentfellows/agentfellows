//! Timers and schedules: wakes that come from the clock.
//!
//! The application sets them for an agent ([`crate::Runtime::set_timer`],
//! [`crate::Runtime::add_schedule`]), and so can an agent for itself, through
//! a tool the application gives it ([`crate::Runtime::wake_at`],
//! [`crate::Runtime::schedule_for`]). An agent's own are held to
//! [`SelfLimits`], because a self-scheduling agent causes shifts with no
//! outside event.

use std::fmt;
use std::time::{Duration, SystemTime};

use serde_json::Value;

/// A one-off timer: wake `agent` at `at`. Setting a timer with the same agent
/// and key again moves it.
#[derive(Clone, Debug)]
pub struct Timer {
    pub agent: String,
    pub key: String,
    pub at: SystemTime,
    /// What the shift is told when the timer fires: for an agent's own
    /// timer, its note to itself.
    pub reason: Value,
    /// The lane its wake goes to. Empty, the default, is the agent's own.
    pub lane: String,
}

impl Timer {
    pub fn new(agent: &str, key: &str, at: SystemTime) -> Timer {
        Timer {
            agent: agent.to_string(),
            key: key.to_string(),
            at,
            reason: Value::Null,
            lane: String::new(),
        }
    }

    pub fn reason(mut self, reason: Value) -> Timer {
        self.reason = reason;
        self
    }

    /// Sets the lane its wake goes to.
    pub fn lane(mut self, lane: &str) -> Timer {
        self.lane = lane.to_string();
        self
    }
}

/// How often a schedule ticks.
#[derive(Clone, Debug, PartialEq)]
pub enum Every {
    /// A five-field cron expression, read in a time zone such as
    /// "Europe/London" or "UTC".
    Cron { expr: String, time_zone: String },
    /// A fixed interval, the first tick one interval after the schedule is set.
    Interval(Duration),
}

/// What a schedule does about ticks it missed while no worker was running.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Backfill {
    /// Drop them. A tick is missed when it is older than
    /// [`crate::Config::schedule_grace`] by the time a worker sees it.
    Skip,
    /// Wake the agent once for each missed tick. The wakes merge into its
    /// next shift like any others.
    All,
}

impl Backfill {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Backfill::Skip => "skip",
            Backfill::All => "all",
        }
    }

    /// Reads the text `as_str` wrote. The column only ever holds the two.
    pub(crate) fn from_stored(s: &str) -> Backfill {
        if s == "all" {
            Backfill::All
        } else {
            Backfill::Skip
        }
    }
}

/// A recurring schedule for an agent. Each tick is a wake with source
/// `schedule` (or `self`, for the agent's own), merged and gated like any
/// other. Adding a schedule with the same agent and key again replaces it.
///
/// ```
/// use std::time::Duration;
/// use agent_shift::Schedule;
/// let digest = Schedule::cron("reporter-1", "daily-digest", "0 9 * * 1-5", "Europe/London")
///     .reason(serde_json::json!({ "report": "digest" }));
/// let follow_up = Schedule::every("support-1", "check-pr-42", Duration::from_secs(3600)).count(5);
/// ```
#[derive(Clone, Debug)]
pub struct Schedule {
    pub agent: String,
    pub key: String,
    pub every: Every,
    pub backfill: Backfill,
    pub reason: Value,
    /// Tick this many times, then end.
    pub count: Option<u32>,
    /// Tick no later than this, then end.
    pub until: Option<SystemTime>,
    /// The lane its wakes go to, so that a tick still being answered holds
    /// back the next. Empty, the default, is the agent's own.
    pub lane: String,
}

impl Schedule {
    /// A schedule on a cron expression in a time zone.
    pub fn cron(agent: &str, key: &str, expr: &str, time_zone: &str) -> Schedule {
        Schedule::new(
            agent,
            key,
            Every::Cron {
                expr: expr.to_string(),
                time_zone: time_zone.to_string(),
            },
        )
    }

    /// A schedule that ticks every `interval`.
    pub fn every(agent: &str, key: &str, interval: Duration) -> Schedule {
        Schedule::new(agent, key, Every::Interval(interval))
    }

    fn new(agent: &str, key: &str, every: Every) -> Schedule {
        Schedule {
            agent: agent.to_string(),
            key: key.to_string(),
            every,
            backfill: Backfill::Skip,
            reason: Value::Null,
            count: None,
            until: None,
            lane: String::new(),
        }
    }

    pub fn reason(mut self, reason: Value) -> Schedule {
        self.reason = reason;
        self
    }

    /// Sets the lane its wakes go to.
    pub fn lane(mut self, lane: &str) -> Schedule {
        self.lane = lane.to_string();
        self
    }

    /// The default is [`Backfill::Skip`].
    pub fn backfill(mut self, backfill: Backfill) -> Schedule {
        self.backfill = backfill;
        self
    }

    pub fn count(mut self, count: u32) -> Schedule {
        self.count = Some(count);
        self
    }

    pub fn until(mut self, until: SystemTime) -> Schedule {
        self.until = Some(until);
        self
    }
}

/// One of an agent's own timers or schedules, as [`crate::Runtime::self_schedules`]
/// lists them, so the agent can see what it has set.
#[derive(Clone, Debug)]
pub struct Planned {
    pub key: String,
    /// When it next wakes the agent.
    pub next_at: SystemTime,
    /// `None` for a one-off timer.
    pub every: Option<Every>,
    /// Ticks left, for a schedule with a count.
    pub remaining: Option<u32>,
    pub until: Option<SystemTime>,
    pub reason: Value,
}

/// The limits on what an agent may set for itself. Timers and schedules
/// the application sets are not held to them.
#[derive(Clone, Copy, Debug)]
pub struct SelfLimits {
    /// The most timers and schedules an agent may have set at once. Default 10.
    pub max_active: u32,
    /// The shortest interval between two ticks of an agent's own schedule.
    /// Default 15 minutes.
    pub min_interval: Duration,
    /// How far ahead an agent's own schedule may end. A schedule with a
    /// count but no end ends this far ahead. Default 30 days.
    pub max_until: Duration,
    /// How far ahead an agent's own timer may be set. Default 90 days.
    pub max_ahead: Duration,
}

impl Default for SelfLimits {
    fn default() -> SelfLimits {
        SelfLimits {
            max_active: 10,
            min_interval: Duration::from_secs(15 * 60),
            max_until: Duration::from_secs(30 * 24 * 3600),
            max_ahead: Duration::from_secs(90 * 24 * 3600),
        }
    }
}

/// Why a timer or schedule an agent asked for was refused. The application
/// can pass [`Limit::code`] back to the agent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit {
    /// The agent already has [`SelfLimits::max_active`] set.
    TooMany,
    /// The schedule ticks more often than [`SelfLimits::min_interval`].
    IntervalTooShort,
    /// A recurring schedule has neither a count nor an end.
    NoEnd,
    /// The timer or the schedule's end is further ahead than allowed.
    TooFarAhead,
    /// The application already uses this key for one of its own.
    KeyInUse,
}

impl Limit {
    /// A short code for the agent: `self_schedule_limit`, `interval_too_short`,
    /// `no_end`, `too_far_ahead` or `key_in_use`.
    pub fn code(self) -> &'static str {
        match self {
            Limit::TooMany => "self_schedule_limit",
            Limit::IntervalTooShort => "interval_too_short",
            Limit::NoEnd => "no_end",
            Limit::TooFarAhead => "too_far_ahead",
            Limit::KeyInUse => "key_in_use",
        }
    }
}

impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Limit::TooMany => "the agent has as many timers and schedules as it may set",
            Limit::IntervalTooShort => "the schedule ticks more often than an agent's own may",
            Limit::NoEnd => "an agent's own recurring schedule needs a count or an end",
            Limit::TooFarAhead => "further ahead than an agent may set",
            Limit::KeyInUse => "the application uses this key for one of its own",
        };
        write!(f, "{} ({text})", self.code())
    }
}
