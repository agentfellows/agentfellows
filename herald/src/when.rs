//! When a delivery is due: at once, at the end of quiet hours, or at the
//! next digest, read in the recipient's time zone.

use jiff::civil::Time;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use crate::Error;
use crate::settings::Quiet;

/// Whether `t` falls in the quiet hours. They may cross midnight; from and
/// to the same time means no quiet hours at all.
fn in_quiet(t: Time, q: Quiet) -> bool {
    if q.from < q.to {
        q.from <= t && t < q.to
    } else if q.from > q.to {
        t >= q.from || t < q.to
    } else {
        false
    }
}

/// The first moment at or after `now` whose time of day in `tz` is `at`.
pub(crate) fn next_at(now: Timestamp, tz: &TimeZone, at: Time) -> Result<Timestamp, Error> {
    let local = now.to_zoned(tz.clone());
    let today = local
        .date()
        .to_datetime(at)
        .to_zoned(tz.clone())
        .map_err(time_error)?;
    if today.timestamp() >= now {
        return Ok(today.timestamp());
    }
    let tomorrow = local
        .date()
        .checked_add(1.day())
        .map_err(time_error)?
        .to_datetime(at)
        .to_zoned(tz.clone())
        .map_err(time_error)?;
    Ok(tomorrow.timestamp())
}

/// When a `held` delivery may go: `now`, or the end of the quiet hours
/// `now` falls in.
pub(crate) fn after_quiet(
    now: Timestamp,
    tz: &TimeZone,
    quiet: Option<Quiet>,
) -> Result<Timestamp, Error> {
    match quiet {
        Some(q) if in_quiet(now.to_zoned(tz.clone()).time(), q) => next_at(now, tz, q.to),
        _ => Ok(now),
    }
}

fn time_error(e: jiff::Error) -> Error {
    Error::Invalid(format!("time: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(h: i8, m: i8) -> Time {
        Time::constant(h, m, 0, 0)
    }

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    const NIGHT: Quiet = Quiet {
        from: Time::constant(23, 0, 0, 0),
        to: Time::constant(7, 0, 0, 0),
    };

    #[test]
    fn quiet_hours_cross_midnight() {
        assert!(in_quiet(t(23, 30), NIGHT));
        assert!(in_quiet(t(3, 0), NIGHT));
        assert!(!in_quiet(t(7, 0), NIGHT));
        assert!(!in_quiet(t(12, 0), NIGHT));
        let day = Quiet {
            from: t(12, 0),
            to: t(13, 0),
        };
        assert!(in_quiet(t(12, 30), day));
        assert!(!in_quiet(t(13, 0), day));
    }

    #[test]
    fn held_waits_for_the_morning_in_the_recipients_zone() {
        let london = TimeZone::get("Europe/London").unwrap();
        // 23:30 in London in summer time is 22:30 UTC.
        let now = at("2026-07-01T22:30:00Z");
        assert_eq!(
            after_quiet(now, &london, Some(NIGHT)).unwrap(),
            at("2026-07-02T06:00:00Z")
        );
        // 03:00 in London: the same morning.
        let now = at("2026-07-02T02:00:00Z");
        assert_eq!(
            after_quiet(now, &london, Some(NIGHT)).unwrap(),
            at("2026-07-02T06:00:00Z")
        );
        let noon = at("2026-07-02T11:00:00Z");
        assert_eq!(after_quiet(noon, &london, Some(NIGHT)).unwrap(), noon);
        assert_eq!(after_quiet(now, &london, None).unwrap(), now);
    }

    #[test]
    fn the_digest_is_today_or_tomorrow() {
        let utc = TimeZone::UTC;
        assert_eq!(
            next_at(at("2026-07-01T06:00:00Z"), &utc, t(8, 0)).unwrap(),
            at("2026-07-01T08:00:00Z")
        );
        assert_eq!(
            next_at(at("2026-07-01T08:00:00Z"), &utc, t(8, 0)).unwrap(),
            at("2026-07-01T08:00:00Z")
        );
        assert_eq!(
            next_at(at("2026-07-01T09:00:00Z"), &utc, t(8, 0)).unwrap(),
            at("2026-07-02T08:00:00Z")
        );
    }
}
