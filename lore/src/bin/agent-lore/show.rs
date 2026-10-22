//! How records look on the command line and to an agent.

use std::time::SystemTime;

use agent_lore::{Record, Trust};
use serde_json::{Value, json};

/// One record per line, fields separated by tabs, so it reads in a
/// terminal and splits in a script: id, kind, trust, scope, version, text.
pub fn row(r: &Record) -> String {
    format!(
        "{}\t{}\t{}\t{}\tv{}\t{}",
        r.id,
        r.kind.as_str(),
        r.trust.as_str(),
        r.scope,
        r.version,
        one_line(&r.text)
    )
}

/// A record as an agent sees it in a recall: "- (lesson 4) Cite ...", with
/// untrusted ones marked, as in a pack.
pub fn note(r: &Record) -> String {
    match r.trust {
        Trust::Trusted => format!("- ({} {}) {}", r.kind.as_str(), r.id, one_line(&r.text)),
        Trust::Untrusted => format!(
            "- ({} {}, untrusted) {}",
            r.kind.as_str(),
            r.id,
            one_line(&r.text)
        ),
    }
}

/// Every field of a record, for `export`.
pub fn record_json(r: &Record) -> Value {
    json!({
        "id": r.id,
        "scope": r.scope.as_str(),
        "kind": r.kind.as_str(),
        "text": r.text,
        "thread": r.thread,
        "trust": r.trust.as_str(),
        "source": r.source,
        "version": r.version,
        "replaced_by": r.replaced_by,
        "created_at": utc(r.created_at),
        "updated_at": utc(r.updated_at),
        "last_used_at": r.last_used_at.map(utc),
        "uses": r.uses,
        "promoted_from": r.promoted_from,
        "promoted_by": r.promoted_by,
    })
}

/// Text on one line, whatever it holds.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A moment as RFC 3339 in UTC, to the second: "2026-10-20T09:30:00Z".
pub fn utc(t: SystemTime) -> String {
    let secs = match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    };
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = civil(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The calendar date `days` after 1970-01-01: Howard Hinnant's
/// `civil_from_days`, which counts in 400-year eras starting in March so
/// leap days fall at the end of each year.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn dates_are_calendar_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_000), (2024, 10, 4));
        assert_eq!(civil(-1), (1969, 12, 31));
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(20_000 * 86_400 + 3_723);
        assert_eq!(utc(t), "2024-10-04T01:02:03Z");
    }
}
