//! A secret's value, kept out of logs and debug output.

use std::fmt;

/// The value of a secret, in memory only for as long as it is used.
///
/// It has no `Display`, no `Clone` and no serialisation, and its `Debug`
/// output hides the value, so it cannot slip into a log or a response by
/// accident. Reading the value takes an explicit [`Secret::expose`], which
/// is easy to search for in a review.
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Secret {
        Secret(value.into())
    }

    /// The value, to use right away: to sign a request or set a header.
    /// Do not store it, log it or return it to an agent.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(hidden)")
    }
}

// `Drop` runs when a value goes out of scope. Overwriting the bytes keeps the
// value from lingering in freed memory. It is best effort: copies made
// before the value became a `Secret`, such as an HTTP client's buffers,
// are not reached.
impl Drop for Secret {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        bytes.fill(0);
        // Without this, the compiler may drop the writes to memory that is
        // freed next.
        std::hint::black_box(&bytes);
    }
}
