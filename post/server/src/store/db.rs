//! The database under the store (RFC 0006): SQLite or Postgres, behind one
//! small type, so the store writes each query once.
//!
//! Queries use numbered parameters, `?1`, which Postgres reads as `$1`.
//! Parameters are [`Param`]s and rows come back as [`Row`]s of [`Cell`]s,
//! read by position, so neither driver's types reach the store.

use rusqlite::types::{Value as SqliteValue, ValueRef};
use tokio::runtime::Handle;
use tokio_postgres::types::{IsNull, ToSql, Type, to_sql_checked};

use crate::Error;

/// A connection to one of the two databases.
pub(crate) enum Db {
    Sqlite(rusqlite::Connection),
    /// The asynchronous client, driven from the store's blocking thread
    /// with the runtime's handle.
    Postgres(tokio_postgres::Client, Handle),
}

/// A query parameter.
#[derive(Clone, Debug)]
pub(crate) enum Param {
    Null,
    Int(i64),
    Text(String),
}

// `From` lets a query take `&str`, `String`, `i64`, `bool` and their
// optional forms with `.into()`, through the `params!` macro below.
impl From<&str> for Param {
    fn from(s: &str) -> Param {
        Param::Text(s.to_string())
    }
}
impl From<&String> for Param {
    fn from(s: &String) -> Param {
        Param::Text(s.clone())
    }
}
impl From<String> for Param {
    fn from(s: String) -> Param {
        Param::Text(s)
    }
}
impl From<i64> for Param {
    fn from(n: i64) -> Param {
        Param::Int(n)
    }
}
impl From<bool> for Param {
    fn from(b: bool) -> Param {
        Param::Int(b as i64)
    }
}
impl<T: Into<Param>> From<Option<T>> for Param {
    fn from(o: Option<T>) -> Param {
        o.map(Into::into).unwrap_or(Param::Null)
    }
}

/// Builds a `&[Param]` from values of mixed types. Each is cloned, so a
/// value can be passed to more than one query.
macro_rules! params {
    ($($p:expr),* $(,)?) => {
        &[$($crate::store::db::Param::from(($p).clone())),*][..]
    };
}
pub(crate) use params;

/// One value of a row.
#[derive(Clone, Debug)]
pub(crate) enum Cell {
    Null,
    Int(i64),
    Text(String),
    Bool(bool),
}

/// A row, read by column position.
#[derive(Clone, Debug)]
pub(crate) struct Row(Vec<Cell>);

impl Row {
    fn cell(&self, i: usize) -> Result<&Cell, Error> {
        self.0
            .get(i)
            .ok_or_else(|| Error::Store(format!("no column {i}")))
    }

    pub fn text(&self, i: usize) -> Result<String, Error> {
        self.opt_text(i)?
            .ok_or_else(|| Error::Store(format!("column {i} is null")))
    }

    pub fn opt_text(&self, i: usize) -> Result<Option<String>, Error> {
        match self.cell(i)? {
            Cell::Null => Ok(None),
            Cell::Text(s) => Ok(Some(s.clone())),
            other => Err(Error::Store(format!("column {i} is {other:?}, not text"))),
        }
    }

    pub fn int(&self, i: usize) -> Result<i64, Error> {
        self.opt_int(i)?
            .ok_or_else(|| Error::Store(format!("column {i} is null")))
    }

    pub fn opt_int(&self, i: usize) -> Result<Option<i64>, Error> {
        match self.cell(i)? {
            Cell::Null => Ok(None),
            Cell::Int(n) => Ok(Some(*n)),
            Cell::Bool(b) => Ok(Some(*b as i64)),
            other => Err(Error::Store(format!(
                "column {i} is {other:?}, not a number"
            ))),
        }
    }

    /// A flag: Postgres's booleans, or SQLite's 0 and 1.
    pub fn bool(&self, i: usize) -> Result<bool, Error> {
        match self.cell(i)? {
            Cell::Bool(b) => Ok(*b),
            Cell::Int(n) => Ok(*n != 0),
            other => Err(Error::Store(format!("column {i} is {other:?}, not a flag"))),
        }
    }
}

impl Db {
    /// Opens the database: a `postgres://` URL, or a SQLite file's path.
    /// Called on a blocking thread inside the runtime.
    pub fn open(location: &str) -> Result<Db, Error> {
        if location.starts_with("postgres://") || location.starts_with("postgresql://") {
            let handle = Handle::current();
            let (client, connection) = handle
                .block_on(tokio_postgres::connect(location, tokio_postgres::NoTls))
                .map_err(|e| Error::Store(format!("connect to Postgres: {e}")))?;
            // The connection does the talking to the server; it runs as a
            // task of its own for as long as the client lives.
            handle.spawn(async move {
                if let Err(e) = connection.await {
                    eprintln!("agent-post: Postgres connection: {e}");
                }
            });
            return Ok(Db::Postgres(client, handle));
        }
        let conn = rusqlite::Connection::open(location)?;
        // WAL lets reads proceed beside a write. synchronous = FULL makes a
        // commit wait for the disk, so a send that returned survives even the
        // machine losing power, not only the process dying.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(Db::Sqlite(conn))
    }

    pub fn is_postgres(&self) -> bool {
        matches!(self, Db::Postgres(..))
    }

    /// Runs statements with no parameters, such as a schema change.
    pub fn batch(&mut self, sql: &str) -> Result<(), Error> {
        match self {
            Db::Sqlite(c) => Ok(c.execute_batch(sql)?),
            Db::Postgres(c, h) => h.block_on(c.batch_execute(sql)).map_err(pg),
        }
    }

    /// Runs a statement; returns how many rows it changed.
    pub fn execute(&mut self, sql: &str, params: &[Param]) -> Result<u64, Error> {
        match self {
            Db::Sqlite(c) => {
                Ok(c.execute(sql, rusqlite::params_from_iter(params.iter().map(sqlite)))? as u64)
            }
            Db::Postgres(c, h) => {
                let sql = numbered(sql);
                let values: Vec<PgParam> = params.iter().map(|p| PgParam(p.clone())).collect();
                let refs: Vec<&(dyn ToSql + Sync)> =
                    values.iter().map(|v| v as &(dyn ToSql + Sync)).collect();
                h.block_on(c.execute(&sql, &refs)).map_err(pg)
            }
        }
    }

    pub fn query(&mut self, sql: &str, params: &[Param]) -> Result<Vec<Row>, Error> {
        match self {
            Db::Sqlite(c) => {
                let mut stmt = c.prepare(sql)?;
                let width = stmt.column_count();
                let rows =
                    stmt.query_map(rusqlite::params_from_iter(params.iter().map(sqlite)), |r| {
                        let mut cells = Vec::with_capacity(width);
                        for i in 0..width {
                            cells.push(match r.get_ref(i)? {
                                ValueRef::Null => Cell::Null,
                                ValueRef::Integer(n) => Cell::Int(n),
                                ValueRef::Text(t) => {
                                    Cell::Text(String::from_utf8_lossy(t).into_owned())
                                }
                                ValueRef::Real(f) => Cell::Text(f.to_string()),
                                ValueRef::Blob(b) => {
                                    Cell::Text(String::from_utf8_lossy(b).into_owned())
                                }
                            });
                        }
                        Ok(Row(cells))
                    })?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            }
            Db::Postgres(c, h) => {
                let sql = numbered(sql);
                let values: Vec<PgParam> = params.iter().map(|p| PgParam(p.clone())).collect();
                let refs: Vec<&(dyn ToSql + Sync)> =
                    values.iter().map(|v| v as &(dyn ToSql + Sync)).collect();
                let rows = h.block_on(c.query(&sql, &refs)).map_err(pg)?;
                rows.iter().map(pg_row).collect()
            }
        }
    }

    pub fn query_opt(&mut self, sql: &str, params: &[Param]) -> Result<Option<Row>, Error> {
        Ok(self.query(sql, params)?.into_iter().next())
    }

    pub fn query_one(&mut self, sql: &str, params: &[Param]) -> Result<Row, Error> {
        self.query_opt(sql, params)?
            .ok_or_else(|| Error::Store("a query expected one row found none".into()))
    }

    /// Runs `f` in a transaction: committed if it succeeds, rolled back if it
    /// fails. SQLite's is IMMEDIATE, taking the write lock at the start, so
    /// the checks and the writes inside see the same database.
    pub fn transaction<T>(
        &mut self,
        f: impl FnOnce(&mut Db) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.batch(self.begin())?;
        match f(self) {
            Ok(value) => {
                self.batch("COMMIT")?;
                Ok(value)
            }
            Err(e) => {
                let _ = self.batch("ROLLBACK");
                Err(e)
            }
        }
    }

    /// Runs `f` in a transaction that is always rolled back: to see what a
    /// change would do without making it.
    pub fn trial<T>(&mut self, f: impl FnOnce(&mut Db) -> Result<T, Error>) -> Result<T, Error> {
        self.batch(self.begin())?;
        let result = f(self);
        let _ = self.batch("ROLLBACK");
        result
    }

    fn begin(&self) -> &'static str {
        match self {
            Db::Sqlite(_) => "BEGIN IMMEDIATE",
            Db::Postgres(..) => "BEGIN",
        }
    }
}

fn sqlite(p: &Param) -> SqliteValue {
    match p {
        Param::Null => SqliteValue::Null,
        Param::Int(n) => SqliteValue::Integer(*n),
        Param::Text(s) => SqliteValue::Text(s.clone()),
    }
}

/// `?1` to `$1`, for Postgres. A `?` inside a quoted string is left alone.
fn numbered(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut quoted = false;
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            quoted = !quoted;
        }
        if c == '?' && !quoted && chars.peek().is_some_and(|n| n.is_ascii_digit()) {
            out.push('$');
        } else {
            out.push(c);
        }
    }
    out
}

/// A Postgres error, with the server's own message and code when it sent
/// one: the client's text alone says only "db error".
fn pg(e: tokio_postgres::Error) -> Error {
    match e.as_db_error() {
        Some(db) => Error::Store(format!("postgres: {} ({})", db.message(), db.code().code())),
        None => Error::Store(format!("postgres: {e}")),
    }
}

fn pg_row(r: &tokio_postgres::Row) -> Result<Row, Error> {
    let mut cells = Vec::with_capacity(r.len());
    for (i, column) in r.columns().iter().enumerate() {
        let t = column.type_();
        let cell = if *t == Type::INT8 {
            r.try_get::<_, Option<i64>>(i).map_err(pg)?.map(Cell::Int)
        } else if *t == Type::INT4 {
            r.try_get::<_, Option<i32>>(i)
                .map_err(pg)?
                .map(|n| Cell::Int(n as i64))
        } else if *t == Type::INT2 {
            r.try_get::<_, Option<i16>>(i)
                .map_err(pg)?
                .map(|n| Cell::Int(n as i64))
        } else if *t == Type::BOOL {
            r.try_get::<_, Option<bool>>(i).map_err(pg)?.map(Cell::Bool)
        } else {
            r.try_get::<_, Option<String>>(i)
                .map_err(pg)?
                .map(Cell::Text)
        };
        cells.push(cell.unwrap_or(Cell::Null));
    }
    Ok(Row(cells))
}

/// A parameter as Postgres takes it. A null is accepted for a column of any
/// type, which `Option<T>` would not be.
#[derive(Debug)]
struct PgParam(Param);

impl ToSql for PgParam {
    fn to_sql(
        &self,
        ty: &Type,
        out: &mut bytes::BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        match &self.0 {
            Param::Null => Ok(IsNull::Yes),
            Param::Int(n) if *ty == Type::INT4 => (*n as i32).to_sql(ty, out),
            Param::Int(n) => n.to_sql(ty, out),
            Param::Text(s) => s.to_sql(ty, out),
        }
    }

    fn accepts(_: &Type) -> bool {
        true
    }

    to_sql_checked!();
}

#[cfg(test)]
mod tests {
    use super::numbered;

    #[test]
    fn placeholders_are_numbered_for_postgres() {
        assert_eq!(
            numbered("SELECT ?1, ?12 WHERE a = '?3'"),
            "SELECT $1, $12 WHERE a = '?3'"
        );
        assert_eq!(numbered("a ? b"), "a ? b");
    }
}
