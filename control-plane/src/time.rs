//! Times in an HTTP API, written as Go writes them (see `gojson`), so a
//! client sees the same text a Go server would have sent.

use chrono::{DateTime, Utc};

/// For `#[serde(serialize_with = "crate::time::serialize")]`.
pub fn serialize<S: serde::Serializer>(t: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&crate::gojson::time(t))
}

/// The same, for an optional time.
pub fn serialize_option<S: serde::Serializer>(
    t: &Option<DateTime<Utc>>,
    s: S,
) -> Result<S::Ok, S::Error> {
    match t {
        Some(t) => s.serialize_str(&crate::gojson::time(t)),
        None => s.serialize_none(),
    }
}
