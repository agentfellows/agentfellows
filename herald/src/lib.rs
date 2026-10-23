//! agent-herald: notices from agent systems to the people they work for.
//!
//! The application says what happened, by writing a notice into an outbox
//! on its own Postgres in the same transaction as the change that caused
//! it. agent-herald decides how and when a person hears of it, by rules and
//! recipients held as data, and delivers it through channels behind one
//! trait, retrying and recording every attempt (ADR 0002, ADR 0003). The
//! first channel is a feed the application's own clients read (ADR 0004).
//!
//! **Not ready for use:** the API will change before v0.1.0.
//!
//! # Using it
//!
//! 1. In the application's migration step, as the owning role, run
//!    [`migrate`] and the statements from [`grant_sql`].
//! 2. Add recipients with [`put_recipient`], reach them through channels
//!    with [`set_channel`], and set the rules with [`set_rules`].
//! 3. Create a [`Worker`], register any channels besides the feed with
//!    [`Worker::channel`], and run it with [`Worker::run`].
//! 4. Write notices with [`notify`] inside the application's transactions.
//! 5. Let the application's clients read the [`feed`], and mark notices
//!    seen with [`acknowledge`] or [`acknowledge_notice`].

// Each module is one part of the design; `pub use` below is the public API.
mod channel;
mod error;
mod notice;
mod schema;
mod settings;
mod when;
mod worker;

pub use channel::{Channel, FEED, Feed, FeedMessage, Message, SendFuture, feed};
pub use error::Error;
pub use notice::{
    Notice, NoticeRecord, NoticeStatus, Severity, acknowledge, acknowledge_notice, notice, notices,
    notify,
};
pub use schema::{
    MIGRATIONS, OLDEST_READER, SCHEMA_VERSION, grant_sql, migrate, migrate_in, migration_sql,
};
pub use settings::{
    Mode, Quiet, Recipient, RecipientChannel, Rule, channels, put_recipient, recipient,
    remove_channel, rules, set_channel, set_rules,
};
pub use worker::{Config, Tick, Worker};
