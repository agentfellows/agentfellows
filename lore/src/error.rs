//! The one error type agent-lore returns.

use std::fmt;

/// Everything that can go wrong in agent-lore.
///
/// The `Display` text is written for the person reading a log: a `Schema`
/// error says what to run to fix it.
#[derive(Debug)]
pub enum Error {
    /// An argument was not valid, such as text longer than [`MAX_TEXT`](crate::MAX_TEXT).
    Invalid(String),
    /// No record with that id in the scopes given. A record in another
    /// scope is reported the same way, so a caller cannot learn it exists.
    NotFound,
    /// agent-lore's schema is missing, at the wrong version, or not granted
    /// to this role.
    Schema(String),
    /// Postgres refused or failed a query.
    #[cfg(feature = "postgres")]
    Postgres(tokio_postgres::Error),
    /// No connection could be had from the pool.
    #[cfg(feature = "postgres")]
    Pool(String),
    /// SQLite refused or failed a query.
    #[cfg(feature = "sqlite")]
    Sqlite(rusqlite::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(e) => write!(f, "agent-lore: {e}"),
            Error::NotFound => write!(f, "agent-lore: no such record in these scopes"),
            Error::Schema(e) => write!(f, "agent-lore: schema: {e}"),
            #[cfg(feature = "postgres")]
            Error::Postgres(e) => write!(f, "agent-lore: postgres: {e}"),
            #[cfg(feature = "postgres")]
            Error::Pool(e) => write!(f, "agent-lore: connection pool: {e}"),
            #[cfg(feature = "sqlite")]
            Error::Sqlite(e) => write!(f, "agent-lore: sqlite: {e}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            #[cfg(feature = "postgres")]
            Error::Postgres(e) => Some(e),
            #[cfg(feature = "sqlite")]
            Error::Sqlite(e) => Some(e),
            _ => None,
        }
    }
}

// `From` lets the `?` operator turn these errors into ours.
#[cfg(feature = "postgres")]
impl From<tokio_postgres::Error> for Error {
    fn from(e: tokio_postgres::Error) -> Error {
        Error::Postgres(e)
    }
}

#[cfg(feature = "postgres")]
impl From<deadpool_postgres::PoolError> for Error {
    fn from(e: deadpool_postgres::PoolError) -> Error {
        Error::Pool(e.to_string())
    }
}

#[cfg(feature = "sqlite")]
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Error {
        Error::Sqlite(e)
    }
}
