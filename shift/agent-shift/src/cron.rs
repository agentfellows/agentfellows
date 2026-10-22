//! Cron expressions: five fields, read in a time zone.
//!
//! `minute hour day-of-month month day-of-week`, each a `*`, a number, a
//! range `a-b`, a step `*/n` or `a-b/n`, or a comma-separated list of these.
//! Days of the week run 0 to 7, where both 0 and 7 are Sunday. As in the
//! classic cron, when both the day of the month and the day of the week are
//! restricted, a day matching either one matches.
//!
//! Ticks are found in the schedule's time zone, so `0 9 * * *` is nine in
//! the morning there all year. When the clocks go forward, a time that does
//! not exist that day fires late by the length of the jump (02:30 fires at
//! 03:30 when an hour is skipped); when they go back, a time that happens
//! twice fires once, the first time.

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;

/// A parsed cron expression. Each field is the set of values it matches,
/// as a bit per value.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cron {
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    weekdays: u64,
    /// Whether the day-of-month and day-of-week fields were each `*`.
    any_day: bool,
    any_weekday: bool,
}

/// How far ahead to look for a matching day, in days. An expression such as
/// `0 0 31 2 *` (31 February) never matches, and must not loop for ever.
const SEARCH_DAYS: i32 = 366 * 5;

impl Cron {
    pub(crate) fn parse(expr: &str) -> Result<Cron, String> {
        let fields: Vec<&str> = expr.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = fields[..] else {
            return Err(format!(
                "cron expression {expr:?} has {} fields; it needs five: minute hour day month weekday",
                fields.len()
            ));
        };
        let mut weekdays = field(weekday, 0, 7, "weekday")?;
        // 7 is another name for Sunday.
        if weekdays & (1 << 7) != 0 {
            weekdays = (weekdays | 1) & !(1 << 7);
        }
        Ok(Cron {
            minutes: field(minute, 0, 59, "minute")?,
            hours: field(hour, 0, 23, "hour")?,
            days: field(day, 1, 31, "day")?,
            months: field(month, 1, 12, "month")?,
            weekdays,
            any_day: day == "*",
            any_weekday: weekday == "*",
        })
    }

    /// The first tick strictly after `after`, read in `tz`, or `None` if
    /// none comes within five years.
    pub(crate) fn next(&self, after: Timestamp, tz: &TimeZone) -> Option<Timestamp> {
        let start = tz.to_datetime(after);
        let first_day = start.date();
        for offset in 0..SEARCH_DAYS {
            let date = first_day.checked_add(jiff::Span::new().days(offset)).ok()?;
            if !self.matches_day(date) {
                continue;
            }
            for hour in 0..24i8 {
                if self.hours & (1 << hour) == 0 {
                    continue;
                }
                for minute in 0..60i8 {
                    if self.minutes & (1 << minute) == 0 {
                        continue;
                    }
                    let civil =
                        DateTime::new(date.year(), date.month(), date.day(), hour, minute, 0, 0)
                            .ok()?;
                    if offset == 0 && civil <= start {
                        continue;
                    }
                    // `to_timestamp` resolves a time the clocks skipped or
                    // repeated ("compatible": the later side of a gap, the
                    // earlier of a fold). The check below then drops a
                    // repeated time that has already fired.
                    let at = tz.to_timestamp(civil).ok()?;
                    if at > after {
                        return Some(at);
                    }
                }
            }
        }
        None
    }

    fn matches_day(&self, date: Date) -> bool {
        if self.months & (1 << date.month()) == 0 {
            return false;
        }
        let day = self.days & (1 << date.day()) != 0;
        let weekday = self.weekdays & (1 << date.weekday().to_sunday_zero_offset()) != 0;
        match (self.any_day, self.any_weekday) {
            (true, true) => true,
            (false, true) => day,
            (true, false) => weekday,
            (false, false) => day || weekday,
        }
    }
}

/// One field, as a bit set of the values it matches between `min` and `max`.
fn field(text: &str, min: u32, max: u32, name: &str) -> Result<u64, String> {
    let mut bits = 0u64;
    for part in text.split(',') {
        let bad = || format!("cron {name} field {text:?}: cannot read {part:?}");
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (range, step.parse::<u32>().map_err(|_| bad())?),
            None => (part, 1),
        };
        if step == 0 {
            return Err(bad());
        }
        let (from, to) = if range == "*" {
            (min, max)
        } else if let Some((a, b)) = range.split_once('-') {
            (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?)
        } else {
            let n: u32 = range.parse().map_err(|_| bad())?;
            // `5/15` means from 5 to the end, every 15.
            (n, if part.contains('/') { max } else { n })
        };
        if from < min || to > max || from > to {
            return Err(format!(
                "cron {name} field {text:?}: {part:?} is outside {min}-{max}"
            ));
        }
        for value in (from..=to).step_by(step as usize) {
            bits |= 1 << value;
        }
    }
    Ok(bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn next(expr: &str, after: &str, tz: &str) -> String {
        let tz = TimeZone::get(tz).unwrap();
        Cron::parse(expr)
            .unwrap()
            .next(at(after), &tz)
            .unwrap()
            .to_string()
    }

    #[test]
    fn every_minute_is_the_next_whole_minute() {
        assert_eq!(
            next("* * * * *", "2026-03-01T10:00:30Z", "UTC"),
            "2026-03-01T10:01:00Z"
        );
        assert_eq!(
            next("* * * * *", "2026-03-01T10:01:00Z", "UTC"),
            "2026-03-01T10:02:00Z"
        );
    }

    #[test]
    fn steps_ranges_and_lists() {
        assert_eq!(
            next("*/15 * * * *", "2026-03-01T10:16:00Z", "UTC"),
            "2026-03-01T10:30:00Z"
        );
        assert_eq!(
            next("0 9-17/4 * * *", "2026-03-01T13:00:00Z", "UTC"),
            "2026-03-01T17:00:00Z"
        );
        assert_eq!(
            next("5,50 * * * *", "2026-03-01T10:06:00Z", "UTC"),
            "2026-03-01T10:50:00Z"
        );
        assert_eq!(
            next("10/20 * * * *", "2026-03-01T10:31:00Z", "UTC"),
            "2026-03-01T10:50:00Z"
        );
    }

    #[test]
    fn nine_in_the_morning_follows_the_time_zone_across_a_change_of_clocks() {
        // New York moved from UTC-5 to UTC-4 on 8 March 2026.
        assert_eq!(
            next("0 9 * * *", "2026-03-06T15:00:00Z", "America/New_York"),
            "2026-03-07T14:00:00Z"
        );
        assert_eq!(
            next("0 9 * * *", "2026-03-07T15:00:00Z", "America/New_York"),
            "2026-03-08T13:00:00Z"
        );
    }

    #[test]
    fn a_time_the_clocks_skip_fires_late_by_the_jump() {
        // 02:30 did not exist in New York on 8 March 2026: the clocks went
        // from 02:00 to 03:00. It fires an hour late, at 03:30 (07:30 UTC).
        assert_eq!(
            next("30 2 * * *", "2026-03-08T05:00:00Z", "America/New_York"),
            "2026-03-08T07:30:00Z"
        );
    }

    #[test]
    fn a_time_the_clocks_repeat_fires_once() {
        // 01:30 happened twice in New York on 1 November 2026: 05:30 and
        // 06:30 UTC. It fires at the first, then not again until the next day.
        let first = next("30 1 * * *", "2026-11-01T04:00:00Z", "America/New_York");
        assert_eq!(first, "2026-11-01T05:30:00Z");
        assert_eq!(
            next("30 1 * * *", &first, "America/New_York"),
            "2026-11-02T06:30:00Z"
        );
    }

    #[test]
    fn weekdays_with_seven_as_sunday_and_either_day_field_matching() {
        // 1 March 2026 is a Sunday.
        assert_eq!(
            next("0 0 * * 7", "2026-03-02T00:00:00Z", "UTC"),
            "2026-03-08T00:00:00Z"
        );
        assert_eq!(
            next("0 0 * * 1-5", "2026-03-06T12:00:00Z", "UTC"),
            "2026-03-09T00:00:00Z"
        );
        // The 15th, or any Monday: Monday 2 March comes first.
        assert_eq!(
            next("0 0 15 * 1", "2026-03-01T12:00:00Z", "UTC"),
            "2026-03-02T00:00:00Z"
        );
    }

    #[test]
    fn an_impossible_date_never_fires() {
        let tz = TimeZone::UTC;
        assert_eq!(
            Cron::parse("0 0 31 2 *")
                .unwrap()
                .next(at("2026-01-01T00:00:00Z"), &tz),
            None
        );
    }

    #[test]
    fn bad_expressions_are_refused() {
        for bad in [
            "* * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "*/0 * * * *",
            "a * * * *",
            "5-1 * * * *",
        ] {
            assert!(Cron::parse(bad).is_err(), "{bad} was accepted");
        }
    }
}
