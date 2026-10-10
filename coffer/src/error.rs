//! The one error type agent-coffer returns.

use std::fmt;

/// Everything that can go wrong in agent-coffer.
///
/// No error ever carries a secret's value: messages name secrets, holders,
/// tools, files and line numbers, never what a secret is.
#[derive(Debug)]
pub enum Error {
    /// The database refused or failed a query.
    Database(tokio_postgres::Error),
    /// No connection could be had from the pool.
    Pool(String),
    /// agent-coffer's schema is missing or at the wrong version.
    Schema(String),
    /// An argument was not valid, such as a grant with no purpose.
    Invalid(String),
    /// There is no live grant for this holder, tool and secret: none was
    /// made, it expired or it was revoked.
    NoGrant {
        holder: String,
        tool: String,
        secret: String,
    },
    /// The store has no secret by this name.
    NotFound(String),
    /// The store could not be read, or is not safe to read, such as a file
    /// other users can read.
    Store(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Database(e) => write!(f, "agent-coffer: database: {e}"),
            Error::Pool(e) => write!(f, "agent-coffer: connection pool: {e}"),
            Error::Schema(e) => write!(f, "agent-coffer: schema: {e}"),
            Error::Invalid(e) => write!(f, "agent-coffer: {e}"),
            Error::NoGrant {
                holder,
                tool,
                secret,
            } => write!(
                f,
                "agent-coffer: no live grant lets {holder} use {secret} through {tool}"
            ),
            Error::NotFound(name) => write!(f, "agent-coffer: the store has no secret {name}"),
            Error::Store(e) => write!(f, "agent-coffer: store: {e}"),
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

// `From` lets the `?` operator turn these errors into ours.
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
