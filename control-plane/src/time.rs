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

/// For `#[serde(deserialize_with = "crate::time::deserialize")]`: a time
/// written in RFC 3339, in any offset, read as UTC.
pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
    let text = <String as serde::Deserialize>::deserialize(d)?;
    DateTime::parse_from_rfc3339(&text)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|e| serde::de::Error::custom(format!("{text}: not an RFC 3339 time: {e}")))
}

/// The same, for an optional time.
pub fn deserialize_option<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<DateTime<Utc>>, D::Error> {
    let text = <Option<String> as serde::Deserialize>::deserialize(d)?;
    text.map(|text| {
        DateTime::parse_from_rfc3339(&text)
            .map(|t| t.with_timezone(&Utc))
            .map_err(|e| serde::de::Error::custom(format!("{text}: not an RFC 3339 time: {e}")))
    })
    .transpose()
}
