use std::fmt;

/// Why a policy could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The policy's text is not a valid policy: unreadable, an unknown rule
    /// kind or field, a bad pattern, or rules that do not fit together.
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(why) => write!(f, "invalid policy: {why}"),
        }
    }
}

impl std::error::Error for Error {}
