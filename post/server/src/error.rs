//! The one error type the server's core returns, and its codes on the wire
//! (RFC 0002, "Errors").

use std::fmt;

#[derive(Debug)]
pub enum Error {
    /// A field is missing, malformed, too long, or unknown.
    Invalid(String),
    /// No such message or address in this namespace.
    NotFound(String),
    /// A name an address or a channel already has.
    NameTaken(String),
    /// The sender, or a tagged address, is not a member of the room.
    NotAMember(String),
    UnknownRecipient(String),
    UnknownSender(String),
    UnknownReply(String),
    /// A key for one address asked for something outside it (RFC 0004).
    Forbidden(String),
    /// The application's hook refused the delivery, for this reason.
    RefusedByHook(String),
    /// The hook did not answer properly, so the send was refused.
    HookUnavailable(String),
    /// The message would be over the namespace's hop limit (RFC 0003).
    HopLimit(String),
    /// Over a rate limit; the caller may retry after this many seconds.
    RateLimited {
        message: String,
        retry_after: u64,
    },
    /// The store failed. The text goes to the log, never to a caller.
    Store(String),
}

impl Error {
    /// The code a program acts on.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Invalid(_) => "invalid",
            Error::NotFound(_) => "not_found",
            Error::NameTaken(_) => "name_taken",
            Error::NotAMember(_) => "not_a_member",
            Error::UnknownRecipient(_) => "unknown_recipient",
            Error::UnknownSender(_) => "unknown_sender",
            Error::UnknownReply(_) => "unknown_reply",
            Error::Forbidden(_) => "forbidden",
            Error::RefusedByHook(_) => "refused_by_hook",
            Error::HookUnavailable(_) => "hook_unavailable",
            Error::HopLimit(_) => "hop_limit_exceeded",
            Error::RateLimited { .. } => "rate_limited",
            Error::Store(_) => "internal",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(m)
            | Error::NotFound(m)
            | Error::NameTaken(m)
            | Error::NotAMember(m)
            | Error::UnknownRecipient(m)
            | Error::UnknownSender(m)
            | Error::UnknownReply(m)
            | Error::Forbidden(m)
            | Error::RefusedByHook(m)
            | Error::HookUnavailable(m)
            | Error::HopLimit(m)
            | Error::RateLimited { message: m, .. }
            | Error::Store(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

// `From` lets `?` turn a SQLite error into ours.
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Error {
        Error::Store(e.to_string())
    }
}
