//! The SQLite store: records in one file, for one agent or one process on a
//! laptop, with nothing to install (ADR 0003).
//!
//! SQLite has no row-level security, so isolation rests on every query
//! naming its scopes, which the tests check.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};

use crate::record::normalize;
use crate::{
    Error, Filter, Kind, NewPackLog, PackEntry, PackLog, Part, Record, Remembered, Revision, Scope,
    Store, Trust, Version, Write,
};

/// The schema version this release of agent-lore expects, kept in SQLite's
/// `user_version`.
const SCHEMA_VERSION: i32 = 3;

/// Version 1: records, their versions, and a full-text index (RFC 0001).
/// Times are milliseconds since 1970 in UTC.
const V1: &str = r#"
CREATE TABLE records (
    id           INTEGER PRIMARY KEY,
    scope        TEXT NOT NULL,
    kind         TEXT NOT NULL CHECK (kind IN ('fact', 'lesson', 'preference', 'episode')),
    thread       TEXT,
    trust        TEXT NOT NULL CHECK (trust IN ('trusted', 'untrusted')),
    source       TEXT,
    text         TEXT,
    norm         TEXT,
    version      INTEGER NOT NULL DEFAULT 1,
    status       TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'replaced', 'forgotten')),
    replaced_by  INTEGER REFERENCES records (id),
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    last_used_at INTEGER,
    uses         INTEGER NOT NULL DEFAULT 0,
    forgotten_at INTEGER,
    forgotten_by TEXT,
    CHECK ((status = 'forgotten') = (text IS NULL))
) STRICT;
CREATE UNIQUE INDEX records_same_text ON records (scope, norm) WHERE status = 'active';
CREATE INDEX records_scope ON records (scope, id) WHERE status = 'active';
CREATE INDEX records_thread ON records (scope, thread, id) WHERE status = 'active';

CREATE TABLE versions (
    record_id  INTEGER NOT NULL REFERENCES records (id),
    version    INTEGER NOT NULL,
    scope      TEXT NOT NULL,
    text       TEXT,
    trust      TEXT NOT NULL CHECK (trust IN ('trusted', 'untrusted')),
    written_at INTEGER NOT NULL,
    written_by TEXT,
    PRIMARY KEY (record_id, version)
) STRICT;

-- The full-text index, in English ("citing" finds "cite"), kept from the
-- records table by triggers. It holds no copy of the text
-- (content='records').
CREATE VIRTUAL TABLE records_search USING fts5(
    text, content = 'records', content_rowid = 'id', tokenize = 'porter unicode61'
);
CREATE TRIGGER records_search_insert AFTER INSERT ON records BEGIN
    INSERT INTO records_search (rowid, text) VALUES (new.id, coalesce(new.text, ''));
END;
CREATE TRIGGER records_search_update AFTER UPDATE OF text ON records BEGIN
    INSERT INTO records_search (records_search, rowid, text) VALUES ('delete', old.id, coalesce(old.text, ''));
    INSERT INTO records_search (rowid, text) VALUES (new.id, coalesce(new.text, ''));
END;
"#;

/// Version 2: the pack log (RFC 0001 step 2). A pack's scopes are kept one
/// per line. Its text is not kept, only its hash, so a forgotten record
/// leaves no copy here.
const V2: &str = r#"
CREATE TABLE packs (
    id         INTEGER PRIMARY KEY,
    run        TEXT NOT NULL,
    scopes     TEXT NOT NULL,
    tokens     INTEGER NOT NULL,
    hash       TEXT NOT NULL,
    untrusted  INTEGER NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX packs_run ON packs (run, id);

CREATE TABLE pack_records (
    pack_id   INTEGER NOT NULL REFERENCES packs (id),
    position  INTEGER NOT NULL,
    part      TEXT NOT NULL CHECK (part IN ('thread', 'relevant')),
    record_id INTEGER NOT NULL,
    version   INTEGER NOT NULL,
    scope     TEXT NOT NULL,
    PRIMARY KEY (pack_id, position),
    FOREIGN KEY (record_id, version) REFERENCES versions (record_id, version)
) STRICT;
"#;

/// Version 3: promotion (RFC 0001 step 5): a shared record links back to
/// the one it was promoted from, and keeps who promoted it.
const V3: &str = r#"
ALTER TABLE records ADD COLUMN promoted_from INTEGER REFERENCES records (id);
ALTER TABLE records ADD COLUMN promoted_by TEXT;
"#;

/// The columns a [`Record`] is read from, in [`record`]'s order.
const COLUMNS: &str = "id, scope, kind, text, thread, trust, source, version, replaced_by, \
                       created_at, updated_at, last_used_at, uses, promoted_from, promoted_by";

/// Records in a SQLite file. Cloning it shares the connection.
#[derive(Clone)]
pub struct SqliteStore {
    // SQLite's calls block, so they run on tokio's blocking threads, one at
    // a time behind the mutex; `Arc` lets each call take the connection
    // there.
    conn: Arc<Mutex<Connection>>,
}

impl SqliteStore {
    /// Opens the file at `path`, creating it if needed, and brings its
    /// schema up to date.
    pub fn open(path: impl AsRef<Path>) -> Result<SqliteStore, Error> {
        SqliteStore::from_connection(Connection::open(path)?)
    }

    /// A store in memory, gone when the last clone is dropped: for tests.
    pub fn in_memory() -> Result<SqliteStore, Error> {
        SqliteStore::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(mut conn: Connection) -> Result<SqliteStore, Error> {
        // WAL lets readers in other processes go on while one writes;
        // foreign keys are off in SQLite unless asked for.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        migrate(&mut conn)?;
        Ok(SqliteStore {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Runs `work` with the connection on a blocking thread.
    async fn run<T, F>(&self, work: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, Error> + Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            // A panic in another call poisons the mutex; the connection is
            // still sound, since every change is in a transaction.
            let mut conn = conn.lock().unwrap_or_else(PoisonError::into_inner);
            work(&mut conn)
        })
        .await
        .expect("a SQLite call panicked")
    }
}

fn migrate(conn: &mut Connection) -> Result<(), Error> {
    let current: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if current > SCHEMA_VERSION {
        return Err(Error::Schema(format!(
            "the file is at version {current}, newer than this release of agent-lore ({SCHEMA_VERSION}); upgrade agent-lore"
        )));
    }
    // Each missing version in its own transaction, with the version number.
    for (version, sql) in [(1, V1), (2, V2), (3, V3)] {
        if current < version {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", version)?;
            tx.commit()?;
        }
    }
    Ok(())
}

impl Store for SqliteStore {
    async fn remember(&self, scope: &Scope, write: Write) -> Result<Remembered, Error> {
        let scope = scope.clone();
        self.run(move |conn| remember(conn, &scope, write)).await
    }

    async fn search(
        &self,
        scopes: &[Scope],
        words: &[String],
        limit: usize,
    ) -> Result<Vec<Record>, Error> {
        let scopes = scopes.to_vec();
        let words = words.to_vec();
        self.run(move |conn| search(conn, &scopes, &words, limit))
            .await
    }

    async fn touch(&self, scopes: &[Scope], ids: &[i64]) -> Result<(), Error> {
        let scopes = scopes.to_vec();
        let ids = ids.to_vec();
        self.run(move |conn| touch(conn, &scopes, &ids)).await
    }

    async fn list(&self, scopes: &[Scope], filter: &Filter) -> Result<Vec<Record>, Error> {
        let scopes = scopes.to_vec();
        let filter = filter.clone();
        self.run(move |conn| list(conn, &scopes, &filter)).await
    }

    async fn get(&self, scopes: &[Scope], id: i64) -> Result<Option<Record>, Error> {
        let scopes = scopes.to_vec();
        self.run(move |conn| get(conn, &scopes, id)).await
    }

    async fn revise(&self, scope: &Scope, id: i64, revision: Revision) -> Result<Record, Error> {
        let scope = scope.clone();
        self.run(move |conn| revise(conn, &scope, id, revision))
            .await
    }

    async fn forget(&self, scope: &Scope, id: i64, by: Option<String>) -> Result<(), Error> {
        let scope = scope.clone();
        self.run(move |conn| forget(conn, &scope, id, by)).await
    }

    async fn forget_all(&self, scope: &Scope, by: Option<String>) -> Result<u64, Error> {
        let scope = scope.clone();
        self.run(move |conn| forget_all(conn, &scope, by)).await
    }

    async fn versions(&self, scope: &Scope, id: i64) -> Result<Vec<Version>, Error> {
        let scope = scope.clone();
        self.run(move |conn| versions(conn, &scope, id)).await
    }

    async fn log_pack(&self, scopes: &[Scope], log: NewPackLog) -> Result<i64, Error> {
        let scopes = scopes.to_vec();
        self.run(move |conn| log_pack(conn, &scopes, log)).await
    }

    async fn pack_of(&self, scopes: &[Scope], run: &str) -> Result<Vec<PackLog>, Error> {
        let scopes = scopes.to_vec();
        let run = run.to_string();
        self.run(move |conn| pack_of(conn, &scopes, &run)).await
    }

    async fn promote(
        &self,
        from: &Scope,
        id: i64,
        to: &Scope,
        by: Option<String>,
    ) -> Result<Remembered, Error> {
        let (from, to) = (from.clone(), to.clone());
        self.run(move |conn| promote(conn, &from, id, &to, by))
            .await
    }
}

fn remember(conn: &mut Connection, scope: &Scope, write: Write) -> Result<Remembered, Error> {
    let tx = conn.transaction()?;
    if let Some(old) = write.replaces {
        let found: Option<i64> = tx
            .query_row(
                "SELECT id FROM records WHERE id = ?1 AND scope = ?2 AND status = 'active'",
                params![old, scope.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        if found.is_none() {
            return Err(Error::NotFound);
        }
    }
    let norm = normalize(&write.text);
    let existing = tx
        .query_row(
            &format!(
                "SELECT {COLUMNS} FROM records WHERE scope = ?1 AND norm = ?2 AND status = 'active'"
            ),
            params![scope.as_str(), norm],
            record,
        )
        .optional()?;
    let (record, created) = match existing {
        Some(record) => (record, false),
        None => {
            let now = millis(write.written_at.unwrap_or_else(SystemTime::now));
            let record = tx.query_row(
                &format!(
                    "INSERT INTO records (scope, kind, thread, trust, source, text, norm, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
                     RETURNING {COLUMNS}"
                ),
                params![
                    scope.as_str(),
                    write.kind.as_str(),
                    write.thread,
                    write.trust.as_str(),
                    write.source,
                    write.text,
                    norm,
                    now
                ],
                record,
            )?;
            tx.execute(
                "INSERT INTO versions (record_id, version, scope, text, trust, written_at, written_by)
                 VALUES (?1, 1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    record.id,
                    scope.as_str(),
                    record.text,
                    write.trust.as_str(),
                    now,
                    write.source
                ],
            )?;
            (record, true)
        }
    };
    if let Some(old) = write.replaces
        && old != record.id
    {
        tx.execute(
            "UPDATE records SET status = 'replaced', replaced_by = ?1, updated_at = ?2
             WHERE id = ?3 AND scope = ?4",
            params![record.id, millis(SystemTime::now()), old, scope.as_str()],
        )?;
    }
    tx.commit()?;
    Ok(Remembered { record, created })
}

fn search(
    conn: &mut Connection,
    scopes: &[Scope],
    words: &[String],
    limit: usize,
) -> Result<Vec<Record>, Error> {
    // FTS5 syntax: each word quoted, OR between them. The words hold only
    // letters and digits, so quoting them is safe.
    let query = words
        .iter()
        .map(|w| format!("\"{w}\""))
        .collect::<Vec<_>>()
        .join(" OR ");
    // bm25 is FTS5's ranking: lower is better.
    let sql = format!(
        "SELECT {} FROM records_search JOIN records AS r ON r.id = records_search.rowid
         WHERE records_search MATCH ?1 AND r.status = 'active' AND r.scope IN ({})
         ORDER BY bm25(records_search), r.id DESC
         LIMIT ?2",
        prefixed("r"),
        placeholders(3, scopes.len())
    );
    let mut args: Vec<Value> = vec![Value::Text(query), Value::Integer(limit as i64)];
    args.extend(scopes.iter().map(|s| Value::Text(s.as_str().to_string())));
    let mut stmt = conn.prepare(&sql)?;
    let found = stmt
        .query_map(params_from_iter(args), record)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(found)
}

fn touch(conn: &mut Connection, scopes: &[Scope], ids: &[i64]) -> Result<(), Error> {
    let tx = conn.transaction()?;
    let now = millis(SystemTime::now());
    let sql = format!(
        "UPDATE records SET uses = uses + 1, last_used_at = ?1 WHERE id = ?2 AND scope IN ({})",
        placeholders(3, scopes.len())
    );
    for id in ids {
        let mut args = vec![Value::Integer(now), Value::Integer(*id)];
        args.extend(scopes.iter().map(|s| Value::Text(s.as_str().to_string())));
        tx.execute(&sql, params_from_iter(args))?;
    }
    tx.commit()?;
    Ok(())
}

fn list(conn: &mut Connection, scopes: &[Scope], filter: &Filter) -> Result<Vec<Record>, Error> {
    let mut sql = format!(
        "SELECT {COLUMNS} FROM records WHERE status = 'active' AND scope IN ({})",
        placeholders(1, scopes.len())
    );
    let mut args: Vec<Value> = scopes
        .iter()
        .map(|s| Value::Text(s.as_str().to_string()))
        .collect();
    if !filter.kinds.is_empty() {
        sql.push_str(&format!(
            " AND kind IN ({})",
            placeholders(args.len() + 1, filter.kinds.len())
        ));
        args.extend(
            filter
                .kinds
                .iter()
                .map(|k| Value::Text(k.as_str().to_string())),
        );
    }
    if let Some(thread) = &filter.thread {
        args.push(Value::Text(thread.clone()));
        sql.push_str(&format!(" AND thread = ?{}", args.len()));
    }
    if let Some(before) = filter.before {
        args.push(Value::Integer(before));
        sql.push_str(&format!(" AND id < ?{}", args.len()));
    }
    args.push(Value::Integer(filter.limit as i64));
    sql.push_str(&format!(" ORDER BY id DESC LIMIT ?{}", args.len()));
    let mut stmt = conn.prepare(&sql)?;
    let records = stmt
        .query_map(params_from_iter(args), record)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(records)
}

fn get(conn: &mut Connection, scopes: &[Scope], id: i64) -> Result<Option<Record>, Error> {
    let sql = format!(
        "SELECT {COLUMNS} FROM records WHERE id = ?1 AND status <> 'forgotten' AND scope IN ({})",
        placeholders(2, scopes.len())
    );
    let mut args = vec![Value::Integer(id)];
    args.extend(scopes.iter().map(|s| Value::Text(s.as_str().to_string())));
    let found = conn
        .query_row(&sql, params_from_iter(args), record)
        .optional()?;
    Ok(found)
}

fn revise(
    conn: &mut Connection,
    scope: &Scope,
    id: i64,
    revision: Revision,
) -> Result<Record, Error> {
    let tx = conn.transaction()?;
    let norm = normalize(&revision.text);
    let same: Option<i64> = tx
        .query_row(
            "SELECT id FROM records WHERE scope = ?1 AND norm = ?2 AND status = 'active' AND id <> ?3",
            params![scope.as_str(), norm, id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(other) = same {
        return Err(Error::Invalid(format!("record {other} already says this")));
    }
    let now = millis(SystemTime::now());
    let record = tx
        .query_row(
            &format!(
                "UPDATE records
                 SET text = ?1, norm = ?2, trust = ?3, version = version + 1, updated_at = ?4
                 WHERE id = ?5 AND scope = ?6 AND status = 'active'
                 RETURNING {COLUMNS}"
            ),
            params![
                revision.text,
                norm,
                revision.trust.as_str(),
                now,
                id,
                scope.as_str()
            ],
            record,
        )
        .optional()?
        .ok_or(Error::NotFound)?;
    tx.execute(
        "INSERT INTO versions (record_id, version, scope, text, trust, written_at, written_by)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            record.id,
            record.version,
            scope.as_str(),
            record.text,
            revision.trust.as_str(),
            now,
            revision.by
        ],
    )?;
    tx.commit()?;
    Ok(record)
}

fn forget(conn: &mut Connection, scope: &Scope, id: i64, by: Option<String>) -> Result<(), Error> {
    let tx = conn.transaction()?;
    let now = millis(SystemTime::now());
    let changed = tx.execute(
        "UPDATE records
         SET text = NULL, norm = NULL, status = 'forgotten', forgotten_at = ?1,
             forgotten_by = ?2, updated_at = ?1
         WHERE id = ?3 AND scope = ?4 AND status <> 'forgotten'",
        params![now, by, id, scope.as_str()],
    )?;
    if changed == 0 {
        return Err(Error::NotFound);
    }
    tx.execute(
        "UPDATE versions SET text = NULL WHERE record_id = ?1 AND scope = ?2",
        params![id, scope.as_str()],
    )?;
    tx.commit()?;
    Ok(())
}

fn forget_all(conn: &mut Connection, scope: &Scope, by: Option<String>) -> Result<u64, Error> {
    let tx = conn.transaction()?;
    let now = millis(SystemTime::now());
    let gone = tx.execute(
        "UPDATE records
         SET text = NULL, norm = NULL, thread = NULL, status = 'forgotten',
             forgotten_at = ?1, forgotten_by = ?2, updated_at = ?1
         WHERE scope = ?3 AND status <> 'forgotten'",
        params![now, by, scope.as_str()],
    )?;
    tx.execute(
        "UPDATE versions SET text = NULL WHERE scope = ?1 AND text IS NOT NULL",
        params![scope.as_str()],
    )?;
    tx.commit()?;
    Ok(gone as u64)
}

fn versions(conn: &mut Connection, scope: &Scope, id: i64) -> Result<Vec<Version>, Error> {
    let mut stmt = conn.prepare(
        "SELECT record_id, version, text, trust, written_at, written_by
         FROM versions WHERE record_id = ?1 AND scope = ?2 ORDER BY version",
    )?;
    let versions = stmt
        .query_map(params![id, scope.as_str()], |row| {
            Ok(Version {
                record_id: row.get(0)?,
                version: row.get(1)?,
                text: row.get(2)?,
                trust: trust(row, 3)?,
                written_at: at(row.get(4)?),
                written_by: row.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if versions.is_empty() {
        return Err(Error::NotFound);
    }
    Ok(versions)
}

fn promote(
    conn: &mut Connection,
    from: &Scope,
    id: i64,
    to: &Scope,
    by: Option<String>,
) -> Result<Remembered, Error> {
    let tx = conn.transaction()?;
    // Only an active, trusted record is copied; checked again here, in the
    // transaction, whatever the caller saw before.
    let original = tx
        .query_row(
            &format!(
                "SELECT {COLUMNS} FROM records
                 WHERE id = ?1 AND scope = ?2 AND status = 'active' AND trust = 'trusted'"
            ),
            params![id, from.as_str()],
            record,
        )
        .optional()?
        .ok_or(Error::NotFound)?;
    let norm = normalize(&original.text);
    let existing = tx
        .query_row(
            &format!(
                "SELECT {COLUMNS} FROM records WHERE scope = ?1 AND norm = ?2 AND status = 'active'"
            ),
            params![to.as_str(), norm],
            record,
        )
        .optional()?;
    if let Some(record) = existing {
        tx.commit()?;
        return Ok(Remembered {
            record,
            created: false,
        });
    }
    let now = millis(SystemTime::now());
    let record = tx.query_row(
        &format!(
            "INSERT INTO records (scope, kind, trust, source, text, norm, created_at, updated_at,
                                  promoted_from, promoted_by)
             VALUES (?1, ?2, 'trusted', ?3, ?4, ?5, ?6, ?6, ?7, ?8)
             RETURNING {COLUMNS}"
        ),
        params![
            to.as_str(),
            original.kind.as_str(),
            original.source,
            original.text,
            norm,
            now,
            id,
            by
        ],
        record,
    )?;
    tx.execute(
        "INSERT INTO versions (record_id, version, scope, text, trust, written_at, written_by)
         VALUES (?1, 1, ?2, ?3, 'trusted', ?4, ?5)",
        params![record.id, to.as_str(), record.text, now, by],
    )?;
    tx.commit()?;
    Ok(Remembered {
        record,
        created: true,
    })
}

fn log_pack(conn: &mut Connection, scopes: &[Scope], log: NewPackLog) -> Result<i64, Error> {
    let tx = conn.transaction()?;
    let joined = scopes
        .iter()
        .map(Scope::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    let id: i64 = tx.query_row(
        "INSERT INTO packs (run, scopes, tokens, hash, untrusted, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) RETURNING id",
        params![
            log.run,
            joined,
            log.tokens as i64,
            log.hash,
            log.untrusted,
            millis(SystemTime::now())
        ],
        |row| row.get(0),
    )?;
    for (position, (part, record_id, version, scope)) in log.entries.iter().enumerate() {
        tx.execute(
            "INSERT INTO pack_records (pack_id, position, part, record_id, version, scope)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                position as i64,
                part.as_str(),
                record_id,
                version,
                scope.as_str()
            ],
        )?;
    }
    tx.commit()?;
    Ok(id)
}

fn pack_of(conn: &mut Connection, scopes: &[Scope], run: &str) -> Result<Vec<PackLog>, Error> {
    // SQLite has no row-level security: a pack is returned only if every
    // scope it was drawn from is among `scopes`, checked here.
    let mut stmt = conn.prepare(
        "SELECT id, run, scopes, tokens, hash, untrusted, created_at
         FROM packs WHERE run = ?1 ORDER BY id",
    )?;
    let packs = stmt
        .query_map(params![run], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i32>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, bool>(5)?,
                row.get::<_, i64>(6)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut entries_stmt = conn.prepare(
        "SELECT p.part, p.record_id, p.version, r.kind, v.trust, v.text
         FROM pack_records AS p
         JOIN versions AS v ON v.record_id = p.record_id AND v.version = p.version
         JOIN records AS r ON r.id = p.record_id
         WHERE p.pack_id = ?1
         ORDER BY p.position",
    )?;
    let mut logs = Vec::new();
    for (id, run, joined, tokens, hash, untrusted, created_at) in packs {
        let pack_scopes = joined
            .split('\n')
            .map(Scope::new)
            .collect::<Result<Vec<_>, _>>()?;
        if !pack_scopes.iter().all(|s| scopes.contains(s)) {
            continue;
        }
        let entries = entries_stmt
            .query_map(params![id], |row| {
                let part: String = row.get(0)?;
                let kind: String = row.get(3)?;
                Ok(PackEntry {
                    part: Part::parse(&part)
                        .ok_or_else(|| invalid(0, format!("unknown part {part:?}")))?,
                    record_id: row.get(1)?,
                    version: row.get(2)?,
                    kind: Kind::parse(&kind)
                        .ok_or_else(|| invalid(3, format!("unknown kind {kind:?}")))?,
                    trust: trust(row, 4)?,
                    text: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        logs.push(PackLog {
            id,
            run,
            scopes: pack_scopes,
            tokens,
            hash,
            untrusted,
            created_at: at(created_at),
            entries,
        });
    }
    Ok(logs)
}

/// `count` numbered placeholders from `?first`: "?3, ?4, ?5".
fn placeholders(first: usize, count: usize) -> String {
    (first..first + count)
        .map(|n| format!("?{n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// [`COLUMNS`] with each name prefixed by a table alias.
fn prefixed(alias: &str) -> String {
    COLUMNS
        .split(", ")
        .map(|c| format!("{alias}.{}", c.trim()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A record from a row with [`COLUMNS`]. It returns rusqlite's own error so
/// it can be given straight to `query_row` and `query_map`.
fn record(row: &Row) -> rusqlite::Result<Record> {
    let scope: String = row.get(1)?;
    let kind: String = row.get(2)?;
    Ok(Record {
        id: row.get(0)?,
        scope: Scope::new(&scope).map_err(|e| invalid(1, e))?,
        kind: Kind::parse(&kind).ok_or_else(|| invalid(2, format!("unknown kind {kind:?}")))?,
        text: row.get(3)?,
        thread: row.get(4)?,
        trust: trust(row, 5)?,
        source: row.get(6)?,
        version: row.get(7)?,
        replaced_by: row.get(8)?,
        created_at: at(row.get(9)?),
        updated_at: at(row.get(10)?),
        last_used_at: row.get::<_, Option<i64>>(11)?.map(at),
        uses: row.get(12)?,
        promoted_from: row.get(13)?,
        promoted_by: row.get(14)?,
    })
}

fn trust(row: &Row, column: usize) -> rusqlite::Result<Trust> {
    let name: String = row.get(column)?;
    Trust::parse(&name).ok_or_else(|| invalid(column, format!("unknown trust {name:?}")))
}

/// A value in the file that agent-lore did not write.
fn invalid(column: usize, why: impl ToString) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        column,
        rusqlite::types::Type::Text,
        why.to_string().into(),
    )
}

fn millis(t: SystemTime) -> i64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn at(millis: i64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(millis.max(0) as u64)
}
