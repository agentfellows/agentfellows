//! The one error type agent-shift returns.

use std::fmt;

use crate::Limit;

/// Everything that can go wrong in agent-shift.
///
/// The `Display` text is written for the person reading a log: a `Schema`
/// error says what to run to fix it.
#[derive(Debug)]
pub enum Error {
    /// The database refused or failed a query.
    Database(tokio_postgres::Error),
    /// No connection could be had from the pool.
    Pool(String),
    /// agent-shift's schema is missing, at the wrong version, or not
    /// granted to this role.
    Schema(String),
    /// An argument was not valid, such as a wake with no agent.
    Invalid(String),
    /// A timer or schedule an agent asked for itself was over a limit.
    Limit(Limit),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Database(e) => write!(f, "agent-shift: database: {e}"),
            Error::Pool(e) => write!(f, "agent-shift: connection pool: {e}"),
            Error::Schema(e) => write!(f, "agent-shift: schema: {e}"),
            Error::Invalid(e) => write!(f, "agent-shift: {e}"),
            Error::Limit(l) => write!(f, "agent-shift: refused: {l}"),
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
