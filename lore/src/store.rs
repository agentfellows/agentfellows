//! Where records are kept: one trait, with a store for Postgres and one for
//! SQLite (ADR 0003).

use std::future::Future;

use crate::{
    Error, Filter, NewPackLog, PackLog, Record, Remembered, Revision, Scope, Version, Write,
};

/// A place records are kept. [`Lore`](crate::Lore) checks every argument
/// before it calls a store, so a store may trust what it is given; use the
/// stores through `Lore`, not directly.
///
/// Every method names its scopes, and a store returns nothing outside them:
/// a record in another scope is [`Error::NotFound`], as if it did not exist.
///
/// The methods return `impl Future + Send` rather than being `async fn`, so
/// a caller can hold the future across threads, as a web server does.
pub trait Store {
    /// Writes a record into `scope`, or returns the one already there that
    /// says the same thing, ignoring case and spacing.
    fn remember(
        &self,
        scope: &Scope,
        write: Write,
    ) -> impl Future<Output = Result<Remembered, Error>> + Send;

    /// The records in `scopes` that match any of `words`, best first, at
    /// most `limit`, replaced and forgotten ones left out. Nothing is
    /// counted as used: the caller decides what it used, with [`Store::touch`].
    fn search(
        &self,
        scopes: &[Scope],
        words: &[String],
        limit: usize,
    ) -> impl Future<Output = Result<Vec<Record>, Error>> + Send;

    /// Counts each of `ids` in `scopes` as used once, now.
    fn touch(
        &self,
        scopes: &[Scope],
        ids: &[i64],
    ) -> impl Future<Output = Result<(), Error>> + Send;

    /// The records in `scopes` that `filter` selects, newest first. Replaced
    /// and forgotten records are left out.
    fn list(
        &self,
        scopes: &[Scope],
        filter: &Filter,
    ) -> impl Future<Output = Result<Vec<Record>, Error>> + Send;

    /// One record, replaced or not, if it is in `scopes` and not forgotten.
    fn get(
        &self,
        scopes: &[Scope],
        id: i64,
    ) -> impl Future<Output = Result<Option<Record>, Error>> + Send;

    /// Writes a new version of a record that is not replaced.
    fn revise(
        &self,
        scope: &Scope,
        id: i64,
        revision: Revision,
    ) -> impl Future<Output = Result<Record, Error>> + Send;

    /// Removes a record's text, and every version's, keeping that it existed
    /// and who forgot it.
    fn forget(
        &self,
        scope: &Scope,
        id: i64,
        by: Option<String>,
    ) -> impl Future<Output = Result<(), Error>> + Send;

    /// Removes the text of everything a scope holds, replaced records and
    /// every version included, and answers how many records that was.
    fn forget_all(
        &self,
        scope: &Scope,
        by: Option<String>,
    ) -> impl Future<Output = Result<u64, Error>> + Send;

    /// A record's versions, oldest first.
    fn versions(
        &self,
        scope: &Scope,
        id: i64,
    ) -> impl Future<Output = Result<Vec<Version>, Error>> + Send;

    /// Logs what a run was given, for packs drawn from `scopes`; returns the
    /// log's id.
    fn log_pack(
        &self,
        scopes: &[Scope],
        log: NewPackLog,
    ) -> impl Future<Output = Result<i64, Error>> + Send;

    /// The packs logged for `run`, oldest first, among those drawn only from
    /// scopes within `scopes`.
    fn pack_of(
        &self,
        scopes: &[Scope],
        run: &str,
    ) -> impl Future<Output = Result<Vec<PackLog>, Error>> + Send;

    /// Copies an active, trusted record from `from` into `to` as a new
    /// trusted record that links back to it and names `by`, or returns the
    /// record in `to` that already says the same thing.
    /// [`Error::NotFound`] if there is no such record, or it is untrusted.
    fn promote(
        &self,
        from: &Scope,
        id: i64,
        to: &Scope,
        by: Option<String>,
    ) -> impl Future<Output = Result<Remembered, Error>> + Send;
}
