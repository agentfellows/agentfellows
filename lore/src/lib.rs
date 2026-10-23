//! agent-lore: memory for agents.
//!
//! An agent keeps short records between runs: facts, lessons, the
//! preferences of the people it serves, and what happened in each run. The
//! application, the trusted side, decides whose memory a record is in (its
//! scope) and whether it may be believed (its trust label); the agent only
//! proposes text (ADR 0002). Records are versioned, never edited in place,
//! and recalled by full-text search (ADR 0004). Before a run, a pack of the
//! few records that best fit its task, within a budget of tokens, is the
//! part of memory the run is given, and is logged.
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
//! 4. Before each run, ask [`Lore::pack`] for a memory pack and put its
//!    text in the run's task; name the run, and [`Lore::pack_of`] says later
//!    exactly what it was shown.
//! 5. On Postgres, write inside your own transaction with [`PgTx`], so a
//!    record is kept if and only if your change commits.
//! 6. To share what one agent learned, [`Lore::promote`] copies a trusted
//!    record into a wider scope, such as its team's; [`Lore::similar`]
//!    finds what other agents learned alike, to suggest it.
//! 7. Now and then, say daily, call [`Lore::tidy`] on each scope: old
//!    episodes fade and a scope keeps at most so many records, as the
//!    [`Policy`] you give says.

// Each module is one part of the design; `pub use` below is the public API.
mod error;
mod lore;
mod pack;
#[cfg(feature = "postgres")]
mod postgres;
mod record;
#[cfg(feature = "sqlite")]
mod sqlite;
mod store;
mod tidy;

pub use error::Error;
pub use lore::Lore;
pub use pack::{
    ApproxTokens, DEFAULT_BUDGET, NewPackLog, Pack, PackEntry, PackLog, PackRequest, Packed, Part,
    Tokens,
};
#[cfg(feature = "postgres")]
pub use postgres::{
    MIGRATIONS, OLDEST_READER, PgStore, PgTx, SCHEMA_VERSION, grant_sql, migrate, migrate_in,
    migration_sql,
};
pub use record::{
    Filter, Kind, MAX_LIMIT, MAX_NAME, MAX_TEXT, Record, Remembered, Revision, Scope, Trust,
    Version, Write,
};
#[cfg(feature = "sqlite")]
pub use sqlite::SqliteStore;
pub use store::Store;
pub use tidy::{Policy, Reason, Tidied};
