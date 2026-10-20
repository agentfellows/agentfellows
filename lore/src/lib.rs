//! agent-lore: memory for agents.
//!
//! An agent keeps short records between runs: facts, lessons, the
//! preferences of the people it serves, and what happened in each run. The
//! application, the trusted side, decides whose memory a record is in (its
//! scope) and whether it may be believed (its trust label); the agent only
//! proposes text (ADR 0002). Records are versioned, never edited in place,
//! and recalled by full-text search (ADR 0004).
//!
//! **Not ready for use:** the API will change before v0.1.0.
//!
//! # Using it
//!
//! 1. Choose a store (ADR 0003): [`SqliteStore`] for one file and nothing to
//!    install, or [`PgStore`] on your own Postgres. For Postgres, in your
//!    migration step and as the owning role, run [`migrate`] and the
//!    statements from [`grant_sql`].
//! 2. Wrap it: `let lore = Lore::new(store);`.
//! 3. Write with [`Lore::remember`], find with [`Lore::recall`] and
//!    [`Lore::list`], change with [`Lore::revise`], and remove with
//!    [`Lore::forget`]. Every call names its scopes.
//! 4. On Postgres, write inside your own transaction with [`PgTx`], so a
//!    record is kept if and only if your change commits.

// Each module is one part of the design; `pub use` below is the public API.
mod error;
mod lore;
#[cfg(feature = "postgres")]
mod postgres;
mod record;
#[cfg(feature = "sqlite")]
mod sqlite;
mod store;

pub use error::Error;
pub use lore::Lore;
#[cfg(feature = "postgres")]
pub use postgres::{MIGRATIONS, PgStore, PgTx, SCHEMA_VERSION, grant_sql, migrate, migration_sql};
pub use record::{
    Filter, Kind, MAX_LIMIT, MAX_NAME, MAX_TEXT, Record, Remembered, Revision, Scope, Trust,
    Version, Write,
};
#[cfg(feature = "sqlite")]
pub use sqlite::SqliteStore;
pub use store::Store;
