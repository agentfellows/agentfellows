//! Durable shifts for AI agents: the event-to-run layer for ambient agents.
//!
//! Events wake agents. agent-shift merges a burst of wakes for an agent into
//! one shift, runs at most one shift per lane at a time under a cap on all
//! shifts, and keeps everything through crashes and restarts. A lane is one
//! piece of an agent's work, such as one conversation ([`Wake::lane`]); a
//! wake that names none uses the agent's own lane, one shift per agent. It
//! runs inside the application, on the application's own Postgres, with no
//! extra server.
//!
//! **Not ready for use:** the API will change before v0.1.0.
//!
//! The design is in the repository's `docs/`: the model (RFC 0001), how
//! this crate builds it as a state machine on Postgres (RFC 0002), and lanes
//! (RFC 0003).
//!
//! # Using it
//!
//! 1. In the application's migration step, as the owning role, run
//!    [`migrate`] and the statements from [`grant_sql`].
//! 2. Implement [`Executor`] to run an agent for a [`Shift`], and [`Gate`]
//!    to decide whether each shift may run (or use [`AllowAll`]).
//! 3. Create a [`Runtime`], and run it with [`Runtime::run`].
//! 4. Wake agents with [`Runtime::wake`], or with [`wake`] inside the
//!    application's own transaction.
//! 5. For wakes from the clock, set timers and schedules
//!    ([`Runtime::set_timer`], [`Runtime::add_schedule`]); an agent can set
//!    its own, within limits, through a tool that calls [`Runtime::wake_at`]
//!    or [`Runtime::schedule_for`]. An executor ends a shift waiting with
//!    [`Outcome::WaitForSignal`] or [`Outcome::WaitUntil`], and
//!    [`Runtime::signal`] answers a wait.
//! 6. Pause and resume agents and cancel shifts with [`Runtime::pause`],
//!    [`Runtime::resume`] and [`Runtime::cancel`]; read the records back
//!    with [`Runtime::shift`], [`Runtime::shifts`] and [`Runtime::agent`].

// Each module is one part of the design; `pub use` below is the public API.
mod clock;
mod control;
mod cron;
mod error;
mod hooks;
mod limits;
mod runtime;
mod schedule;
mod schema;
mod shift;
mod wait;
mod wake;

pub use control::{
    AgentRecord, GateAnswer, LaneRecord, ShiftRecord, Status, WakeRecord, forget_agent,
};
pub use error::Error;
pub use limits::{KeyedLimit, agent_key};
pub use runtime::{Config, Runtime};
pub use schedule::{Backfill, Every, Limit, Planned, Schedule, SelfLimits, Timer};
pub use schema::{
    MIGRATIONS, OLDEST_READER, SCHEMA_VERSION, grant_sql, migrate, migrate_in, migration_sql,
};
pub use shift::{AllowAll, Decision, Executor, Gate, Outcome, ReceivedWake, Shift};
pub use wait::{Delivery, signal};
pub use wake::{Merge, Wake, wake};
