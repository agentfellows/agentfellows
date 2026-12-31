//! The Postgres store: records on the application's own database, in its
//! own transactions when it wants (ADR 0003).
//!
//! Every operation runs in a transaction that first tells Postgres which
//! scopes it may touch, so row-level security hides every other scope even
//! from a query that forgot to name its scopes.

mod schema;

use std::time::SystemTime;

use deadpool_postgres::Pool;
use tokio_postgres::Row;
use tokio_postgres::Transaction;
use tokio_postgres::error::SqlState;

pub use schema::{
    MIGRATIONS, OLDEST_READER, SCHEMA_VERSION, grant_sql, migrate, migrate_in, migration_sql,
};

use crate::record::normalize;
use crate::{
    Error, Filter, Kind, NewPackLog, PackEntry, PackLog, Part, Record, Remembered, Revision, Scope,
    Store, Trust, Version, Write,
};

/// Records on Postgres, each call in a transaction of its own from `pool`.
/// The pool connects as the role [`grant_sql`] was given to.
#[derive(Clone)]
pub struct PgStore {
    pool: Pool,
}

impl PgStore {
    pub fn new(pool: Pool) -> PgStore {
        PgStore { pool }
    }
}

/// Records on Postgres, in a transaction the application already has open,
/// so a record is written if and only if the application's own change
/// commits: an episode with the end of its run, a lesson with the review
/// that taught it.
///
/// ```no_run
/// # async fn example(client: &mut tokio_postgres::Client) -> Result<(), agent_lore::Error> {
/// use agent_lore::{Kind, Lore, PgTx, Scope, Trust, Write};
///
/// let tx = client.transaction().await?;
/// // ... the application's own change: the run ends ...
/// let lore = Lore::new(PgTx::new(&tx));
/// let episode = Write {
///     thread: Some("ticket-42".to_string()),
///     trust: Trust::Trusted,
///     ..Write::new(Kind::Episode, "Asked for 5 leads; found 4.")
/// };
/// lore.remember(&Scope::new("agent:researcher")?, episode).await?;
/// tx.commit().await?;
/// # Ok(()) }
/// ```
///
/// If a call fails, Postgres aborts the whole transaction, the
/// application's change included.
pub struct PgTx<'a> {
    tx: &'a Transaction<'a>,
}

impl<'a> PgTx<'a> {
    pub fn new(tx: &'a Transaction<'a>) -> PgTx<'a> {
        PgTx { tx }
    }
}

// Each method of `PgStore` takes a connection, opens a transaction, does
// the operation and commits; `PgTx` does the operation in the transaction it
// was given. The operations themselves are the functions further down.
impl Store for PgStore {
    async fn remember(&self, scope: &Scope, write: Write) -> Result<Remembered, Error> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let done = remember(&tx, scope, write).await?;
        tx.commit().await?;
        Ok(done)
    }

    async fn search(
        &self,
        scopes: &[Scope],
        words: &[String],
        limit: usize,
    ) -> Result<Vec<Record>, Error> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let found = search(&tx, scopes, words, limit).await?;
        tx.commit().await?;
        Ok(found)
    }

    async fn touch(&self, scopes: &[Scope], ids: &[i64]) -> Result<(), Error> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        touch(&tx, scopes, ids).await?;
        tx.commit().await?;
        Ok(())
    }
    async fn list(&self, scopes: &[Scope], filter: &Filter) -> Result<Vec<Record>, Error> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let records = list(&tx, scopes, filter).await?;
        tx.commit().await?;
        Ok(records)
    }

    async fn get(&self, scopes: &[Scope], id: i64) -> Result<Option<Record>, Error> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let record = get(&tx, scopes, id).await?;
        tx.commit().await?;
        Ok(record)
    }

    async fn revise(&self, scope: &Scope, id: i64, revision: Revision) -> Result<Record, Error> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let record = revise(&tx, scope, id, revision).await?;
        tx.commit().await?;
        Ok(record)
    }

    async fn forget(&self, scope: &Scope, id: i64, by: Option<String>) -> Result<(), Error> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        forget(&tx, scope, id, by).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn forget_all(&self, scope: &Scope, by: Option<String>) -> Result<u64, Error> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let gone = forget_all(&tx, scope, by).await?;
        tx.commit().await?;
        Ok(gone)
    }

    async fn versions(&self, scope: &Scope, id: i64) -> Result<Vec<Version>, Error> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let versions = versions(&tx, scope, id).await?;
        tx.commit().await?;
        Ok(versions)
    }

    async fn log_pack(&self, scopes: &[Scope], log: NewPackLog) -> Result<i64, Error> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let id = log_pack(&tx, scopes, log).await?;
        tx.commit().await?;
        Ok(id)
    }

    async fn pack_of(&self, scopes: &[Scope], run: &str) -> Result<Vec<PackLog>, Error> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let logs = pack_of(&tx, scopes, run).await?;
        tx.commit().await?;
        Ok(logs)
    }

    async fn promote(
        &self,
        from: &Scope,
        id: i64,
        to: &Scope,
        by: Option<String>,
    ) -> Result<Remembered, Error> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let done = promote(&tx, from, id, to, by).await?;
        tx.commit().await?;
        Ok(done)
    }
}

impl Store for PgTx<'_> {
    async fn remember(&self, scope: &Scope, write: Write) -> Result<Remembered, Error> {
        remember(self.tx, scope, write).await
    }

    async fn search(
        &self,
        scopes: &[Scope],
        words: &[String],
        limit: usize,
    ) -> Result<Vec<Record>, Error> {
        search(self.tx, scopes, words, limit).await
    }

    async fn touch(&self, scopes: &[Scope], ids: &[i64]) -> Result<(), Error> {
        touch(self.tx, scopes, ids).await
    }
    async fn list(&self, scopes: &[Scope], filter: &Filter) -> Result<Vec<Record>, Error> {
        list(self.tx, scopes, filter).await
    }

    async fn get(&self, scopes: &[Scope], id: i64) -> Result<Option<Record>, Error> {
        get(self.tx, scopes, id).await
    }

    async fn revise(&self, scope: &Scope, id: i64, revision: Revision) -> Result<Record, Error> {
        revise(self.tx, scope, id, revision).await
    }

    async fn forget(&self, scope: &Scope, id: i64, by: Option<String>) -> Result<(), Error> {
        forget(self.tx, scope, id, by).await
    }

    async fn forget_all(&self, scope: &Scope, by: Option<String>) -> Result<u64, Error> {
        forget_all(self.tx, scope, by).await
    }

    async fn versions(&self, scope: &Scope, id: i64) -> Result<Vec<Version>, Error> {
        versions(self.tx, scope, id).await
    }

    async fn log_pack(&self, scopes: &[Scope], log: NewPackLog) -> Result<i64, Error> {
        log_pack(self.tx, scopes, log).await
    }

    async fn pack_of(&self, scopes: &[Scope], run: &str) -> Result<Vec<PackLog>, Error> {
        pack_of(self.tx, scopes, run).await
    }

    async fn promote(
        &self,
        from: &Scope,
        id: i64,
        to: &Scope,
        by: Option<String>,
    ) -> Result<Remembered, Error> {
        promote(self.tx, from, id, to, by).await
    }
}

/// The columns a [`Record`] is read from, in [`record`]'s order.
const COLUMNS: &str = "id, scope, kind, text, thread, trust, source, version, replaced_by, \
                       created_at, updated_at, last_used_at, uses, promoted_from, promoted_by";

/// The scopes' names, as the queries take them.
fn names(scopes: &[Scope]) -> Vec<&str> {
    scopes.iter().map(Scope::as_str).collect()
}

/// Lets this transaction see `scopes` and nothing else, until it ends.
/// Scopes hold no control characters, so a newline separates them.
async fn allow(tx: &Transaction<'_>, scopes: &[Scope]) -> Result<(), Error> {
    let joined = names(scopes).join("\n");
    tx.execute(
        "SELECT set_config('agent_lore.scopes', $1, true)",
        &[&joined],
    )
    .await?;
    Ok(())
}

async fn remember(tx: &Transaction<'_>, scope: &Scope, write: Write) -> Result<Remembered, Error> {
    allow(tx, std::slice::from_ref(scope)).await?;
    if let Some(old) = write.replaces {
        let found = tx
            .query_opt(
                "SELECT 1 FROM agent_lore.records WHERE id = $1 AND scope = $2 AND status = 'active'",
                &[&old, &scope.as_str()],
            )
            .await?;
        if found.is_none() {
            return Err(Error::NotFound);
        }
    }
    let norm = normalize(&write.text);
    // ON CONFLICT ... DO NOTHING: when the scope already has this text, no
    // row comes back, and the existing record is read instead.
    let inserted = tx
        .query_opt(
            &format!(
                "INSERT INTO agent_lore.records (scope, kind, thread, trust, source, text, norm,
                     created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, coalesce($8, now()), coalesce($8, now()))
                 ON CONFLICT (scope, norm) WHERE status = 'active' DO NOTHING
                 RETURNING {COLUMNS}"
            ),
            &[
                &scope.as_str(),
                &write.kind.as_str(),
                &write.thread,
                &write.trust.as_str(),
                &write.source,
                &write.text,
                &norm,
                &write.written_at,
            ],
        )
        .await?;
    let (record, created) = match inserted {
        Some(row) => {
            let record = record(&row)?;
            tx.execute(
                "INSERT INTO agent_lore.versions (record_id, version, scope, text, trust, written_by,
                     written_at)
                 VALUES ($1, 1, $2, $3, $4, $5, coalesce($6, now()))",
                &[
                    &record.id,
                    &scope.as_str(),
                    &record.text,
                    &write.trust.as_str(),
                    &write.source,
                    &write.written_at,
                ],
            )
            .await?;
            (record, true)
        }
        None => {
            let row = tx
                .query_one(
                    &format!(
                        "SELECT {COLUMNS} FROM agent_lore.records
                         WHERE scope = $1 AND norm = $2 AND status = 'active'"
                    ),
                    &[&scope.as_str(), &norm],
                )
                .await?;
            (record(&row)?, false)
        }
    };
    if let Some(old) = write.replaces
        && old != record.id
    {
        tx.execute(
            "UPDATE agent_lore.records SET status = 'replaced', replaced_by = $1, updated_at = now()
             WHERE id = $2 AND scope = $3",
            &[&record.id, &old, &scope.as_str()],
        )
        .await?;
    }
    Ok(Remembered { record, created })
}

async fn search(
    tx: &Transaction<'_>,
    scopes: &[Scope],
    words: &[String],
    limit: usize,
) -> Result<Vec<Record>, Error> {
    allow(tx, scopes).await?;
    // Web search syntax with "or" between the words: any word may match,
    // and ts_rank ranks records matching more, or rarer, words higher.
    let query = words.join(" or ");
    let rows = tx
        .query(
            &format!(
                "SELECT {COLUMNS}
                 FROM agent_lore.records, websearch_to_tsquery('english', $2) AS q
                 WHERE scope = ANY($1) AND status = 'active' AND search @@ q
                 ORDER BY ts_rank(search, q) DESC, id DESC
                 LIMIT $3"
            ),
            &[&names(scopes), &query, &(limit as i64)],
        )
        .await?;
    rows.iter().map(record).collect()
}

async fn touch(tx: &Transaction<'_>, scopes: &[Scope], ids: &[i64]) -> Result<(), Error> {
    allow(tx, scopes).await?;
    tx.execute(
        "UPDATE agent_lore.records SET uses = uses + 1, last_used_at = now()
         WHERE id = ANY($1) AND scope = ANY($2)",
        &[&ids, &names(scopes)],
    )
    .await?;
    Ok(())
}

async fn list(
    tx: &Transaction<'_>,
    scopes: &[Scope],
    filter: &Filter,
) -> Result<Vec<Record>, Error> {
    allow(tx, scopes).await?;
    let kinds: Vec<&str> = filter.kinds.iter().map(|k| k.as_str()).collect();
    let rows = tx
        .query(
            &format!(
                "SELECT {COLUMNS} FROM agent_lore.records
                 WHERE scope = ANY($1) AND status = 'active'
                   AND (cardinality($2::text[]) = 0 OR kind = ANY($2))
                   AND ($3::text IS NULL OR thread = $3)
                   AND ($4::bigint IS NULL OR id < $4)
                 ORDER BY id DESC
                 LIMIT $5"
            ),
            &[
                &names(scopes),
                &kinds,
                &filter.thread,
                &filter.before,
                &(filter.limit as i64),
            ],
        )
        .await?;
    rows.iter().map(record).collect()
}

async fn get(tx: &Transaction<'_>, scopes: &[Scope], id: i64) -> Result<Option<Record>, Error> {
    allow(tx, scopes).await?;
    let row = tx
        .query_opt(
            &format!(
                "SELECT {COLUMNS} FROM agent_lore.records
                 WHERE id = $1 AND scope = ANY($2) AND status <> 'forgotten'"
            ),
            &[&id, &names(scopes)],
        )
        .await?;
    row.as_ref().map(record).transpose()
}

async fn revise(
    tx: &Transaction<'_>,
    scope: &Scope,
    id: i64,
    revision: Revision,
) -> Result<Record, Error> {
    allow(tx, std::slice::from_ref(scope)).await?;
    let norm = normalize(&revision.text);
    let same = tx
        .query_opt(
            "SELECT id FROM agent_lore.records
             WHERE scope = $1 AND norm = $2 AND status = 'active' AND id <> $3",
            &[&scope.as_str(), &norm, &id],
        )
        .await?;
    if let Some(row) = same {
        let other: i64 = row.get(0);
        return Err(Error::Invalid(format!("record {other} already says this")));
    }
    let row = tx
        .query_opt(
            &format!(
                "UPDATE agent_lore.records
                 SET text = $3, norm = $4, trust = $5, version = version + 1, updated_at = now()
                 WHERE id = $1 AND scope = $2 AND status = 'active'
                 RETURNING {COLUMNS}"
            ),
            &[
                &id,
                &scope.as_str(),
                &revision.text,
                &norm,
                &revision.trust.as_str(),
            ],
        )
        .await
        .map_err(|e| match e.code() {
            // Another transaction wrote the same text since the check above.
            Some(code) if *code == SqlState::UNIQUE_VIOLATION => {
                Error::Invalid("another record in this scope already says this".to_string())
            }
            _ => Error::Postgres(e),
        })?;
    let record = match row {
        Some(row) => record(&row)?,
        None => return Err(Error::NotFound),
    };
    tx.execute(
        "INSERT INTO agent_lore.versions (record_id, version, scope, text, trust, written_by)
         VALUES ($1, $2, $3, $4, $5, $6)",
        &[
            &record.id,
            &record.version,
            &scope.as_str(),
            &record.text,
            &revision.trust.as_str(),
            &revision.by,
        ],
    )
    .await?;
    Ok(record)
}

async fn forget(
    tx: &Transaction<'_>,
    scope: &Scope,
    id: i64,
    by: Option<String>,
) -> Result<(), Error> {
    allow(tx, std::slice::from_ref(scope)).await?;
    let changed = tx
        .execute(
            "UPDATE agent_lore.records
             SET text = NULL, norm = NULL, status = 'forgotten', forgotten_at = now(),
                 forgotten_by = $3, updated_at = now()
             WHERE id = $1 AND scope = $2 AND status <> 'forgotten'",
            &[&id, &scope.as_str(), &by],
        )
        .await?;
    if changed == 0 {
        return Err(Error::NotFound);
    }
    tx.execute(
        "UPDATE agent_lore.versions SET text = NULL WHERE record_id = $1 AND scope = $2",
        &[&id, &scope.as_str()],
    )
    .await?;
    Ok(())
}

async fn forget_all(tx: &Transaction<'_>, scope: &Scope, by: Option<String>) -> Result<u64, Error> {
    allow(tx, std::slice::from_ref(scope)).await?;
    let gone = tx
        .execute(
            "UPDATE agent_lore.records
             SET text = NULL, norm = NULL, thread = NULL, status = 'forgotten',
                 forgotten_at = now(), forgotten_by = $2, updated_at = now()
             WHERE scope = $1 AND status <> 'forgotten'",
            &[&scope.as_str(), &by],
        )
        .await?;
    tx.execute(
        "UPDATE agent_lore.versions SET text = NULL WHERE scope = $1 AND text IS NOT NULL",
        &[&scope.as_str()],
    )
    .await?;
    Ok(gone)
}

async fn versions(tx: &Transaction<'_>, scope: &Scope, id: i64) -> Result<Vec<Version>, Error> {
    allow(tx, std::slice::from_ref(scope)).await?;
    let rows = tx
        .query(
            "SELECT record_id, version, text, trust, written_at, written_by
             FROM agent_lore.versions WHERE record_id = $1 AND scope = $2
             ORDER BY version",
            &[&id, &scope.as_str()],
        )
        .await?;
    if rows.is_empty() {
        return Err(Error::NotFound);
    }
    rows.iter()
        .map(|row| {
            Ok(Version {
                record_id: row.get("record_id"),
                version: row.get("version"),
                text: row.get("text"),
                trust: trust(row.get("trust"))?,
                written_at: row.get::<_, SystemTime>("written_at"),
                written_by: row.get("written_by"),
            })
        })
        .collect()
}

async fn promote(
    tx: &Transaction<'_>,
    from: &Scope,
    id: i64,
    to: &Scope,
    by: Option<String>,
) -> Result<Remembered, Error> {
    // Both scopes: the original is read in one, the copy written in the other.
    allow(tx, &[from.clone(), to.clone()]).await?;
    // Only an active, trusted record is copied; checked again here, in the
    // transaction, whatever the caller saw before.
    let original = tx
        .query_opt(
            &format!(
                "SELECT {COLUMNS} FROM agent_lore.records
                 WHERE id = $1 AND scope = $2 AND status = 'active' AND trust = 'trusted'"
            ),
            &[&id, &from.as_str()],
        )
        .await?
        .ok_or(Error::NotFound)?;
    let original = record(&original)?;
    let norm = normalize(&original.text);
    let inserted = tx
        .query_opt(
            &format!(
                "INSERT INTO agent_lore.records
                     (scope, kind, trust, source, text, norm, promoted_from, promoted_by)
                 VALUES ($1, $2, 'trusted', $3, $4, $5, $6, $7)
                 ON CONFLICT (scope, norm) WHERE status = 'active' DO NOTHING
                 RETURNING {COLUMNS}"
            ),
            &[
                &to.as_str(),
                &original.kind.as_str(),
                &original.source,
                &original.text,
                &norm,
                &id,
                &by,
            ],
        )
        .await?;
    match inserted {
        Some(row) => {
            let record = record(&row)?;
            tx.execute(
                "INSERT INTO agent_lore.versions (record_id, version, scope, text, trust, written_by)
                 VALUES ($1, 1, $2, $3, 'trusted', $4)",
                &[&record.id, &to.as_str(), &record.text, &by],
            )
            .await?;
            Ok(Remembered {
                record,
                created: true,
            })
        }
        // The wider scope already says this: that record is the answer.
        None => {
            let row = tx
                .query_one(
                    &format!(
                        "SELECT {COLUMNS} FROM agent_lore.records
                         WHERE scope = $1 AND norm = $2 AND status = 'active'"
                    ),
                    &[&to.as_str(), &norm],
                )
                .await?;
            Ok(Remembered {
                record: record(&row)?,
                created: false,
            })
        }
    }
}

async fn log_pack(tx: &Transaction<'_>, scopes: &[Scope], log: NewPackLog) -> Result<i64, Error> {
    allow(tx, scopes).await?;
    let id: i64 = tx
        .query_one(
            "INSERT INTO agent_lore.packs (run, scopes, tokens, hash, untrusted)
             VALUES ($1, $2, $3, $4, $5) RETURNING id",
            &[
                &log.run,
                &names(scopes),
                &(log.tokens as i32),
                &log.hash,
                &log.untrusted,
            ],
        )
        .await?
        .get(0);
    for (position, (part, record_id, version, scope)) in log.entries.iter().enumerate() {
        tx.execute(
            "INSERT INTO agent_lore.pack_records (pack_id, position, part, record_id, version, scope)
             VALUES ($1, $2, $3, $4, $5, $6)",
            &[
                &id,
                &(position as i32),
                &part.as_str(),
                record_id,
                version,
                &scope.as_str(),
            ],
        )
        .await?;
    }
    Ok(id)
}

async fn pack_of(tx: &Transaction<'_>, scopes: &[Scope], run: &str) -> Result<Vec<PackLog>, Error> {
    allow(tx, scopes).await?;
    let packs = tx
        .query(
            "SELECT id, run, scopes, tokens, hash, untrusted, created_at
             FROM agent_lore.packs WHERE run = $1 AND scopes <@ $2::text[]
             ORDER BY id",
            &[&run, &names(scopes)],
        )
        .await?;
    let mut logs = Vec::with_capacity(packs.len());
    for pack in &packs {
        let id: i64 = pack.get("id");
        let rows = tx
            .query(
                "SELECT p.part, p.record_id, p.version, r.kind, v.trust, v.text
                 FROM agent_lore.pack_records AS p
                 JOIN agent_lore.versions AS v USING (record_id, version)
                 JOIN agent_lore.records AS r ON r.id = p.record_id
                 WHERE p.pack_id = $1
                 ORDER BY p.position",
                &[&id],
            )
            .await?;
        let mut entries = Vec::with_capacity(rows.len());
        for row in &rows {
            let part: &str = row.get("part");
            let kind: &str = row.get("kind");
            entries.push(PackEntry {
                part: Part::parse(part)
                    .ok_or_else(|| Error::Schema(format!("a pack part {part:?}")))?,
                record_id: row.get("record_id"),
                version: row.get("version"),
                kind: Kind::parse(kind)
                    .ok_or_else(|| Error::Schema(format!("a record of unknown kind {kind:?}")))?,
                trust: trust(row.get("trust"))?,
                text: row.get("text"),
            });
        }
        let pack_scopes: Vec<String> = pack.get("scopes");
        logs.push(PackLog {
            id,
            run: pack.get("run"),
            scopes: pack_scopes
                .iter()
                .map(|s| Scope::new(s))
                .collect::<Result<_, _>>()?,
            tokens: pack.get("tokens"),
            hash: pack.get("hash"),
            untrusted: pack.get("untrusted"),
            created_at: pack.get("created_at"),
            entries,
        });
    }
    Ok(logs)
}

/// A record from a row with [`COLUMNS`].
fn record(row: &Row) -> Result<Record, Error> {
    let kind: &str = row.get("kind");
    Ok(Record {
        id: row.get("id"),
        scope: Scope::new(row.get("scope"))?,
        kind: Kind::parse(kind)
            .ok_or_else(|| Error::Schema(format!("a record of unknown kind {kind:?}")))?,
        text: row.get("text"),
        thread: row.get("thread"),
        trust: trust(row.get("trust"))?,
        source: row.get("source"),
        version: row.get("version"),
        replaced_by: row.get("replaced_by"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        last_used_at: row.get("last_used_at"),
        uses: row.get("uses"),
        promoted_from: row.get("promoted_from"),
        promoted_by: row.get("promoted_by"),
    })
}

fn trust(name: &str) -> Result<Trust, Error> {
    Trust::parse(name).ok_or_else(|| Error::Schema(format!("a record of unknown trust {name:?}")))
}
