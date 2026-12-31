//! `Lore`, the API: it checks what it is given and hands it to a store.

use std::collections::HashSet;
use std::time::SystemTime;

use crate::pack::{CANDIDATES, Candidate, THREAD_EPISODES, hash, render, score};
use crate::record::{check_name, check_optional, check_text, search_words};
use crate::tidy;
use crate::{
    ApproxTokens, Error, Filter, Kind, MAX_LIMIT, NewPackLog, Pack, PackLog, PackRequest, Packed,
    Part, Policy, Record, Remembered, Revision, Scope, Store, Tidied, Tokens, Trust, Version,
    Write,
};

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
    tokens: Box<dyn Tokens>,
}

impl<S: Store> Lore<S> {
    /// Memory in `store`, counting a pack's tokens with [`ApproxTokens`].
    pub fn new(store: S) -> Lore<S> {
        Lore {
            store,
            tokens: Box::new(ApproxTokens),
        }
    }

    /// Counts a pack's tokens with `tokens`, such as the model's own
    /// tokenizer, instead of [`ApproxTokens`].
    pub fn with_tokens(self, tokens: impl Tokens + 'static) -> Lore<S> {
        Lore {
            tokens: Box::new(tokens),
            ..self
        }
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
        if write
            .written_at
            .is_some_and(|at| at > std::time::SystemTime::now())
        {
            return Err(Error::Invalid("a record is written before now".into()));
        }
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
        let mut found = self
            .store
            .search(scopes, &words, limit.min(MAX_LIMIT))
            .await?;
        self.used(scopes, &mut found.iter_mut().collect::<Vec<_>>())
            .await?;
        Ok(found)
    }

    /// Counts `records` as used, in the store and in the values returned.
    async fn used(&self, scopes: &[Scope], records: &mut [&mut Record]) -> Result<(), Error> {
        if records.is_empty() {
            return Ok(());
        }
        let ids: Vec<i64> = records.iter().map(|r| r.id).collect();
        self.store.touch(scopes, &ids).await?;
        let now = SystemTime::now();
        for r in records.iter_mut() {
            r.uses += 1;
            r.last_used_at = Some(now);
        }
        Ok(())
    }

    /// The records in `scopes` that best match `query`, as [`Lore::recall`]
    /// finds them, but counting none as used: for a person looking through
    /// an agent's memory, whose reading must not change what the agent is
    /// given or what tidying keeps.
    pub async fn find(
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
            .search(scopes, &words, limit.min(MAX_LIMIT))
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

    /// Changes only a record's trust label, as a new version with the same
    /// text: a person who has read an untrusted record and judged it sound
    /// marks it trusted, and its versions keep who did and when.
    pub async fn relabel(
        &self,
        scope: &Scope,
        id: i64,
        trust: Trust,
        by: Option<&str>,
    ) -> Result<Record, Error> {
        let record = self
            .store
            .get(std::slice::from_ref(scope), id)
            .await?
            .ok_or(Error::NotFound)?;
        self.revise(
            scope,
            id,
            Revision {
                text: record.text,
                trust,
                by: by.map(str::to_string),
            },
        )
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

    /// Forgets everything `scope` holds, as [`Lore::forget`] does with one
    /// record, records replaced by newer ones included, and the names of the
    /// threads they were from: for when whoever the scope belongs to is gone.
    /// What was shared from it into another scope stays there. Returns how
    /// many records were forgotten; doing it again forgets none.
    pub async fn forget_all(&self, scope: &Scope, by: Option<&str>) -> Result<u64, Error> {
        if let Some(by) = by {
            check_name("who forgot it", by)?;
        }
        self.store.forget_all(scope, by.map(str::to_string)).await
    }

    /// A record's versions, oldest first.
    pub async fn versions(&self, scope: &Scope, id: i64) -> Result<Vec<Version>, Error> {
        self.store.versions(scope, id).await
    }

    /// Shares a record: copies it from `from` into the wider scope `to`, as
    /// a trusted record that links back to it ([`Record::promoted_from`])
    /// and names `by` ([`Record::promoted_by`]). If `to` already says the
    /// same thing, that record is returned with `created: false`.
    ///
    /// Who may promote into which scope is the application's rule; agent-lore
    /// keeps two of its own (RFC 0001): an untrusted record is refused, since
    /// shared memory spreads and a planted instruction must stop at the agent
    /// that read it; and so is an episode, which is what happened in one run:
    /// promote the lesson learned from it instead.
    pub async fn promote(
        &self,
        from: &Scope,
        id: i64,
        to: &Scope,
        by: Option<&str>,
    ) -> Result<Remembered, Error> {
        if let Some(by) = by {
            check_name("who promoted it", by)?;
        }
        if from == to {
            return Err(Error::Invalid(
                "a record is promoted into another scope".to_string(),
            ));
        }
        let record = self
            .store
            .get(std::slice::from_ref(from), id)
            .await?
            .ok_or(Error::NotFound)?;
        if record.replaced_by.is_some() {
            return Err(Error::Invalid(format!(
                "record {id} was replaced; promote the one that replaced it"
            )));
        }
        if record.trust == Trust::Untrusted {
            return Err(Error::Invalid(format!(
                "record {id} is untrusted; a person must mark it trusted before it is shared"
            )));
        }
        if record.kind == Kind::Episode {
            return Err(Error::Invalid(format!(
                "record {id} is an episode, what happened in one run; promote what was learned from it"
            )));
        }
        self.store
            .promote(from, id, to, by.map(str::to_string))
            .await
    }

    /// Records in `others` that say nearly what record `id` in `scope` says,
    /// best first, at most `limit`: found by searching its words, so an
    /// application can suggest sharing what several agents learned apart.
    /// Nothing is counted as used.
    pub async fn similar(
        &self,
        scope: &Scope,
        id: i64,
        others: &[Scope],
        limit: usize,
    ) -> Result<Vec<Record>, Error> {
        let record = self
            .store
            .get(std::slice::from_ref(scope), id)
            .await?
            .ok_or(Error::NotFound)?;
        let others: Vec<Scope> = others.iter().filter(|s| *s != scope).cloned().collect();
        let words = search_words(&record.text);
        if others.is_empty() || words.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        self.store
            .search(&others, &words, limit.min(MAX_LIMIT))
            .await
    }

    /// Keeps `scope` within `policy`: forgets its episodes not used for
    /// [`Policy::episode_age`] beyond the newest of each thread, then, if it
    /// still holds more than [`Policy::max_records`], the least used. Each
    /// is forgotten as [`Lore::forget`] does, by `by`. Returns what went.
    /// Replaced records are not counted: they are kept as history.
    pub async fn tidy(
        &self,
        scope: &Scope,
        policy: &Policy,
        by: Option<&str>,
    ) -> Result<Vec<Tidied>, Error> {
        if let Some(by) = by {
            check_name("who tidied it", by)?;
        }
        let gone = self.tidy_preview(scope, policy).await?;
        let mut done = Vec::with_capacity(gone.len());
        for t in gone {
            match self
                .store
                .forget(scope, t.record.id, by.map(str::to_string))
                .await
            {
                Ok(()) => done.push(t),
                // Forgotten by someone else since it was chosen.
                Err(Error::NotFound) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(done)
    }

    /// What [`Lore::tidy`] would forget in `scope`, forgetting nothing.
    pub async fn tidy_preview(&self, scope: &Scope, policy: &Policy) -> Result<Vec<Tidied>, Error> {
        tidy::check(policy)?;
        let scopes = std::slice::from_ref(scope);
        let mut records = Vec::new();
        let mut before = None;
        // Every active record, a page at a time, newest first.
        loop {
            let filter = Filter {
                before,
                limit: MAX_LIMIT,
                ..Filter::default()
            };
            let page = self.store.list(scopes, &filter).await?;
            let full = page.len() == MAX_LIMIT;
            before = page.last().map(|r| r.id);
            records.extend(page);
            if !full {
                break;
            }
        }
        Ok(tidy::choose(records, policy, SystemTime::now()))
    }

    /// A memory pack for a run: records from `scopes` chosen for the task,
    /// within `request.budget` tokens (RFC 0001). Put the most specific
    /// scope first, such as the agent's own before its team's: at equal
    /// merit the earlier scope's record is chosen.
    ///
    /// Up to half the budget goes to the thread's newest episodes, newest
    /// first, stopping at the first that does not fit. The rest goes to the
    /// records that best fit the task: search matches, and lessons and
    /// preferences even when they do not match, ranked by how well they
    /// match, how recently and how often they were used, their kind and
    /// their scope. Each record packed is counted as used. When the request
    /// names a run, the pack is logged.
    pub async fn pack(&self, scopes: &[Scope], request: &PackRequest) -> Result<Pack, Error> {
        check_optional("a thread", &request.thread)?;
        check_optional("a run", &request.run)?;
        let mut chosen: Vec<Packed> = Vec::new();
        if !scopes.is_empty() && request.budget > 0 {
            if let Some(thread) = &request.thread {
                let episodes = self
                    .store
                    .list(
                        scopes,
                        &Filter {
                            kinds: vec![Kind::Episode],
                            thread: Some(thread.clone()),
                            before: None,
                            limit: THREAD_EPISODES,
                        },
                    )
                    .await?;
                for record in episodes {
                    chosen.push(Packed {
                        part: Part::Thread,
                        record,
                    });
                    if self.tokens.count(&render(&chosen)) > request.budget / 2 {
                        chosen.pop();
                        break;
                    }
                }
            }
            // Within the scopes asked for, never beyond them.
            let relevant: Vec<Scope> = match &request.relevant_from {
                Some(from) => scopes
                    .iter()
                    .filter(|s| from.contains(s))
                    .cloned()
                    .collect(),
                None => scopes.to_vec(),
            };
            let candidates = if relevant.is_empty() {
                Vec::new()
            } else {
                self.candidates(&relevant, request, &chosen).await?
            };
            for candidate in candidates {
                chosen.push(Packed {
                    part: Part::Relevant,
                    record: candidate,
                });
                if self.tokens.count(&render(&chosen)) > request.budget {
                    // Too long; a shorter one further down may still fit.
                    chosen.pop();
                }
            }
        }
        let mut records: Vec<&mut Record> = chosen.iter_mut().map(|p| &mut p.record).collect();
        self.used(scopes, &mut records).await?;

        let text = render(&chosen);
        let tokens = self.tokens.count(&text);
        let untrusted = chosen.iter().any(|p| p.record.trust == Trust::Untrusted);
        let log = match &request.run {
            Some(run) => {
                let entries = chosen
                    .iter()
                    .map(|p| {
                        (
                            p.part,
                            p.record.id,
                            p.record.version,
                            p.record.scope.clone(),
                        )
                    })
                    .collect();
                let new = NewPackLog {
                    run: run.clone(),
                    tokens,
                    hash: hash(&text),
                    untrusted,
                    entries,
                };
                Some(self.store.log_pack(scopes, new).await?)
            }
            None => None,
        };
        Ok(Pack {
            records: chosen,
            text,
            tokens,
            untrusted,
            log,
        })
    }

    /// The records that may fill a pack's second part, best first: search
    /// matches for the task, then lessons and preferences that did not
    /// match, leaving out what the thread's part already holds.
    async fn candidates(
        &self,
        scopes: &[Scope],
        request: &PackRequest,
        chosen: &[Packed],
    ) -> Result<Vec<Record>, Error> {
        let words = search_words(&request.task);
        let matches = if words.is_empty() {
            Vec::new()
        } else {
            self.store.search(scopes, &words, CANDIDATES).await?
        };
        let guidance = self
            .store
            .list(
                scopes,
                &Filter {
                    kinds: vec![Kind::Lesson, Kind::Preference],
                    thread: None,
                    before: None,
                    limit: CANDIDATES,
                },
            )
            .await?;
        let mut seen: HashSet<i64> = chosen.iter().map(|p| p.record.id).collect();
        let mut candidates = Vec::new();
        let count = matches.len().max(1) as f64;
        for (i, record) in matches.into_iter().enumerate() {
            if seen.insert(record.id) {
                let relevance = 1.0 - i as f64 / count;
                candidates.push(Candidate { record, relevance });
            }
        }
        for record in guidance {
            if seen.insert(record.id) {
                candidates.push(Candidate {
                    record,
                    relevance: 0.0,
                });
            }
        }
        let now = SystemTime::now();
        let mut scored: Vec<(f64, Record)> = candidates
            .into_iter()
            .map(|c| (score(&c, scopes, now), c.record))
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.id.cmp(&a.1.id)));
        Ok(scored.into_iter().map(|(_, r)| r).collect())
    }

    /// What `run` was given: every pack logged for it, oldest first, among
    /// those drawn only from scopes within `scopes`. Each entry carries the
    /// text of the version the run was shown, or none if it was forgotten
    /// since.
    pub async fn pack_of(&self, scopes: &[Scope], run: &str) -> Result<Vec<PackLog>, Error> {
        check_name("a run", run)?;
        if scopes.is_empty() {
            return Ok(Vec::new());
        }
        self.store.pack_of(scopes, run).await
    }
}
