//! The crate's error type. Its text is what an application may show a
//! person, so it is kept short and plain.

use std::fmt;

#[derive(Debug)]
pub enum Error {
    /// A request refused; the text says why.
    Invalid(String),
    /// Something with that name already exists.
    Exists(String),
    /// A request refused by how things stand now, such as a skill an
    /// agent still names; the text says why and what to change.
    Conflict(String),
    /// The thing asked for does not exist.
    NotFound(String),
    /// The thing existed and was deleted on purpose, such as a canvas kept
    /// for fewer days than it is old; the text says what is gone.
    Gone(String),
    /// The caller may not do this; the text says why.
    Forbidden(String),
    /// The database's schema is missing, or too new for this release.
    Schema(String),
    /// No connection could be had from the pool.
    Pool(String),
    /// The database failed.
    Database(tokio_postgres::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(why) => write!(f, "invalid: {why}"),
            Error::Exists(what) => write!(f, "already exists: {what}"),
            Error::Conflict(why) => write!(f, "conflict: {why}"),
            Error::NotFound(what) => write!(f, "not found: {what}"),
            Error::Gone(what) => write!(f, "gone: {what}"),
            Error::Forbidden(why) => write!(f, "forbidden: {why}"),
            Error::Schema(why) => write!(f, "schema: {why}"),
            Error::Pool(e) => write!(f, "connection pool: {e}"),
            // tokio-postgres shows a server's error as only "db error";
            // the server's own words say what went wrong.
            Error::Database(e) => match e.as_db_error() {
                Some(db) => write!(f, "database: {}", db.message()),
                None => write!(f, "database: {e}"),
            },
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Database(e) => Some(e),
            _ => None,
        }
    }
}

impl From<tokio_postgres::Error> for Error {
    fn from(e: tokio_postgres::Error) -> Error {
        Error::Database(e)
    }
}

impl From<deadpool_postgres::PoolError> for Error {
    fn from(e: deadpool_postgres::PoolError) -> Error {
        Error::Pool(e.to_string())
    }
}
