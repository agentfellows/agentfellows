//! `Lore`, the API: it checks what it is given and hands it to a store.

use crate::record::{check_name, check_optional, check_text, search_words};
use crate::{Error, Filter, MAX_LIMIT, Record, Remembered, Revision, Scope, Store, Version, Write};

/// Memory for agents, kept in a [`Store`].
///
/// The application decides which scopes each call reads or writes, and how
/// a record is labelled; an agent only ever proposes text and a kind
/// (ADR 0002).
///
/// ```no_run
/// # async fn example() -> Result<(), agent_lore::Error> {
/// use agent_lore::{Kind, Lore, Scope, SqliteStore, Trust, Write};
///
/// let lore = Lore::new(SqliteStore::open("memory.db")?);
/// let me = Scope::new("agent:researcher")?;
/// lore.remember(&me, Write {
///     trust: Trust::Trusted,
///     ..Write::new(Kind::Lesson, "Cite the company's own page, not an aggregator.")
/// }).await?;
/// let found = lore.recall(&[me], "which page to cite", 5).await?;
/// # Ok(()) }
/// ```
pub struct Lore<S> {
    store: S,
}

impl<S: Store> Lore<S> {
    pub fn new(store: S) -> Lore<S> {
        Lore { store }
    }

    /// The store, for what only it offers, such as Postgres's transactions.
    pub fn store(&self) -> &S {
        &self.store
    }

    /// Writes a record into `scope`. If the scope already has a record that
    /// says the same thing, ignoring case and spacing, that record is
    /// returned with `created: false` and nothing is written.
    pub async fn remember(&self, scope: &Scope, write: Write) -> Result<Remembered, Error> {
        let text = check_text(&write.text)?;
        check_optional("a thread", &write.thread)?;
        check_optional("a source", &write.source)?;
        self.store.remember(scope, Write { text, ..write }).await
    }

    /// The records in `scopes` that best match `query`, at most `limit`.
    /// Any word may match; records matching more of them, or rarer ones,
    /// come first. Each record returned is counted as used.
    pub async fn recall(
        &self,
        scopes: &[Scope],
        query: &str,
        limit: usize,
    ) -> Result<Vec<Record>, Error> {
        let words = search_words(query);
        if scopes.is_empty() || words.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        self.store
            .recall(scopes, &words, limit.min(MAX_LIMIT))
            .await
    }

    /// The records in `scopes` that `filter` selects, newest first, leaving
    /// out replaced and forgotten ones.
    pub async fn list(&self, scopes: &[Scope], filter: &Filter) -> Result<Vec<Record>, Error> {
        check_optional("a thread", &filter.thread)?;
        if scopes.is_empty() || filter.limit == 0 {
            return Ok(Vec::new());
        }
        let filter = Filter {
            limit: filter.limit.min(MAX_LIMIT),
            ..filter.clone()
        };
        self.store.list(scopes, &filter).await
    }

    /// One record in `scopes`, replaced or not; `None` if there is none, it
    /// is in another scope, or it was forgotten.
    pub async fn get(&self, scopes: &[Scope], id: i64) -> Result<Option<Record>, Error> {
        if scopes.is_empty() {
            return Ok(None);
        }
        self.store.get(scopes, id).await
    }

    /// Changes a record's text, keeping the old text as an earlier version.
    /// A replaced record cannot be revised, and a revision cannot say what
    /// another record in the scope already says.
    pub async fn revise(
        &self,
        scope: &Scope,
        id: i64,
        revision: Revision,
    ) -> Result<Record, Error> {
        let text = check_text(&revision.text)?;
        check_optional("who revised it", &revision.by)?;
        self.store
            .revise(scope, id, Revision { text, ..revision })
            .await
    }

    /// Forgets a record: its text and every earlier version's are removed,
    /// and only that it existed, when and by whom it was forgotten remain.
    pub async fn forget(&self, scope: &Scope, id: i64, by: Option<&str>) -> Result<(), Error> {
        if let Some(by) = by {
            check_name("who forgot it", by)?;
        }
        self.store.forget(scope, id, by.map(str::to_string)).await
    }

    /// A record's versions, oldest first.
    pub async fn versions(&self, scope: &Scope, id: i64) -> Result<Vec<Version>, Error> {
        self.store.versions(scope, id).await
    }
}
