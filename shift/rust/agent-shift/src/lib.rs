//! Durable shifts for AI agents: the event-to-run layer for ambient agents.
//!
//! Events wake agents. agent-shift merges a burst of wakes for an agent into
//! one shift, runs at most one shift per agent at a time under a cap on all
//! shifts, and keeps everything through crashes and restarts. It runs inside
//! the application, on the application's own Postgres, with no extra server.
//!
//! **Not ready for use:** the API will change before v0.1.0.
//!
//! The design is in the repository's `docs/`: the model (RFC 0001), and how
//! this crate builds it as a state machine on Postgres (RFC 0002).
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

// Each module is one part of the design; `pub use` below is the public API.
mod error;
mod hooks;
mod runtime;
mod schema;
mod shift;
mod wake;

pub use error::Error;
pub use runtime::{Config, Runtime};
pub use schema::{MIGRATIONS, SCHEMA_VERSION, grant_sql, migrate, migration_sql};
pub use shift::{AllowAll, Decision, Executor, Gate, Outcome, ReceivedWake, Shift};
pub use wake::{Merge, Wake, wake};
