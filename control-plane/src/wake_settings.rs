//! A project's wake settings (RFC 0006): whether woken work starts at all,
//! the hours it may start in, in the project's time zone, and what it may
//! spend in a UTC day and week. The wakes' gate asks [`hold`] before the
//! agent's own pre-flight: off refuses a shift, while outside the hours or
//! past a cap the shift waits for the next time it may start, its wakes
//! kept.
//!
//! Woken runs carry the label [`WOKEN`], which is what the caps count.

use std::time::SystemTime;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::ledger;

/// The label every run a shift asks for carries.
pub const WOKEN: &str = "woken";

/// A project's wake settings, as the API shows and takes them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WakeSettings {
    /// Off, every shift is refused.
    #[serde(default = "yes")]
    pub on: bool,
    /// An IANA time zone, such as Europe/London.
    #[serde(default = "utc")]
    pub time_zone: String,
    /// The hours woken work may start in, as local times such as 09:00:
    /// both or neither, neither being every hour. Hours that end before
    /// they start cross midnight.
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    /// The days it may start on, 1 Monday to 7 Sunday.
    #[serde(default = "every_day")]
    pub days: Vec<i16>,
    /// The most woken runs may spend in a UTC day, and week; none is no cap.
    #[serde(default)]
    pub daily_cap_usd: Option<f64>,
    #[serde(default)]
    pub weekly_cap_usd: Option<f64>,
}

fn yes() -> bool {
    true
}

fn utc() -> String {
    "UTC".into()
}

fn every_day() -> Vec<i16> {
    (1..=7).collect()
}

impl Default for WakeSettings {
    fn default() -> WakeSettings {
        WakeSettings {
            on: true,
            time_zone: utc(),
            from: None,
            to: None,
            days: every_day(),
            daily_cap_usd: None,
            weekly_cap_usd: None,
        }
    }
}

impl WakeSettings {
    /// The hours they set, checked.
    pub fn hours(&self) -> Result<Hours, Error> {
        Hours::new(
            &self.time_zone,
            self.from.as_deref(),
            self.to.as_deref(),
            &self.days,
        )
    }

    fn check(&self) -> Result<(), Error> {
        self.hours()?;
        for cap in [self.daily_cap_usd, self.weekly_cap_usd]
            .into_iter()
            .flatten()
        {
            if !cap.is_finite() || cap < 0.0 {
                return Err(Error::Invalid("a cap is a number, 0 or more".into()));
            }
        }
        Ok(())
    }
}

/// The hours woken work may start in: a start and an end on days of the
/// week, in a time zone, or every hour.
#[derive(Clone, Debug)]
pub struct Hours {
    tz: jiff::tz::TimeZone,
    /// None is every hour of the days.
    span: Option<(jiff::civil::Time, jiff::civil::Time)>,
    /// Monday 1 to Sunday 7, sorted.
    days: Vec<i8>,
}

fn parse_time(s: &str) -> Result<jiff::civil::Time, Error> {
    let bad = || Error::Invalid(format!("{s:?} is not a time like 09:30"));
    let (h, m) = s.trim().split_once(':').ok_or_else(bad)?;
    let (h, m): (i8, i8) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    jiff::civil::Time::new(h, m, 0, 0).map_err(|_| bad())
}

impl Hours {
    pub fn new(
        time_zone: &str,
        from: Option<&str>,
        to: Option<&str>,
        days: &[i16],
    ) -> Result<Hours, Error> {
        let tz = jiff::tz::TimeZone::get(time_zone.trim()).map_err(|_| {
            Error::Invalid(format!(
                "{time_zone:?} is not a time zone; one such as Europe/London or Asia/Kolkata"
            ))
        })?;
        let span = match (from, to) {
            (None, None) => None,
            (Some(f), Some(t)) => {
                let (f, t) = (parse_time(f)?, parse_time(t)?);
                if f == t {
                    return Err(Error::Invalid(
                        "the hours start and end at the same time".into(),
                    ));
                }
                Some((f, t))
            }
            _ => return Err(Error::Invalid("give both from and to, or neither".into())),
        };
        let mut sorted: Vec<i8> = Vec::new();
        for &d in days {
            if !(1..=7).contains(&d) {
                return Err(Error::Invalid("days are 1 (Monday) to 7 (Sunday)".into()));
            }
            sorted.push(d as i8);
        }
        sorted.sort_unstable();
        sorted.dedup();
        Ok(Hours {
            tz,
            span,
            days: sorted,
        })
    }

    fn zoned(&self, at: SystemTime) -> jiff::Zoned {
        jiff::Timestamp::try_from(at)
            .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
            .to_zoned(self.tz.clone())
    }

    fn on_day(&self, d: jiff::civil::Date) -> bool {
        self.days.contains(&d.weekday().to_monday_one_offset())
    }

    /// Whether woken work may start at `at`.
    pub fn open_at(&self, at: SystemTime) -> bool {
        let z = self.zoned(at);
        let (d, t) = (z.date(), z.time());
        match self.span {
            None => self.on_day(d),
            Some((from, to)) if from < to => self.on_day(d) && t >= from && t < to,
            // Across midnight: the evening of a day, or the small hours
            // after one.
            Some((from, to)) => {
                (self.on_day(d) && t >= from)
                    || (d.yesterday().is_ok_and(|y| self.on_day(y)) && t < to)
            }
        }
    }

    /// The next time the hours open after `at`; none with no days set.
    pub fn next_opening(&self, at: SystemTime) -> Option<SystemTime> {
        let now = self.zoned(at);
        let start = self
            .span
            .map(|(from, _)| from)
            .unwrap_or(jiff::civil::Time::midnight());
        let mut d = now.date();
        for _ in 0..8 {
            if self.on_day(d)
                && let Ok(open) = d
                    .at(start.hour(), start.minute(), 0, 0)
                    .to_zoned(self.tz.clone())
                && open.timestamp() > now.timestamp()
            {
                return Some(open.timestamp().into());
            }
            d = d.tomorrow().ok()?;
        }
        None
    }

    /// `at` itself if open then, or else the next opening.
    pub fn opening_from(&self, at: SystemTime) -> Option<SystemTime> {
        if self.open_at(at) {
            Some(at)
        } else {
            self.next_opening(at)
        }
    }

    /// A time as a person reads it, in the hours' time zone.
    pub fn show(&self, at: SystemTime) -> String {
        self.zoned(at).strftime("%a %d %b %H:%M %Z").to_string()
    }
}

/// A project's settings, its defaults when it has set none.
pub async fn get<C: GenericClient>(c: &C, project_id: &str) -> Result<WakeSettings, Error> {
    let row = c
        .query_opt(
            "SELECT wakes_on, time_zone, hours_from, hours_to, days, daily_cap_usd, weekly_cap_usd
             FROM agent_runtime.wake_settings WHERE project_id = $1::text::uuid",
            &[&project_id],
        )
        .await?;
    Ok(match row {
        None => WakeSettings::default(),
        Some(r) => WakeSettings {
            on: r.get(0),
            time_zone: r.get(1),
            from: r.get(2),
            to: r.get(3),
            days: r.get(4),
            daily_cap_usd: r.get(5),
            weekly_cap_usd: r.get(6),
        },
    })
}

/// Sets a project's settings, recorded as `wake_settings.set`.
pub async fn set(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    s: &WakeSettings,
) -> Result<WakeSettings, Error> {
    s.check()?;
    tx.execute(
        "INSERT INTO agent_runtime.wake_settings
             (project_id, wakes_on, time_zone, hours_from, hours_to, days, daily_cap_usd,
              weekly_cap_usd, updated_at)
         VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8, now())
         ON CONFLICT (project_id) DO UPDATE SET wakes_on = $2, time_zone = $3,
             hours_from = $4, hours_to = $5, days = $6, daily_cap_usd = $7,
             weekly_cap_usd = $8, updated_at = now()",
        &[
            &project_id,
            &s.on,
            &s.time_zone.trim(),
            &s.from,
            &s.to,
            &s.days,
            &s.daily_cap_usd,
            &s.weekly_cap_usd,
        ],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "wake_settings.set".into(),
            target_kind: "project".into(),
            target_id: project_id.into(),
            data: audit::data(s),
        },
    )
    .await?;
    get(tx, project_id).await
}

/// What the settings say of a shift now.
#[derive(Clone, Debug, PartialEq)]
pub enum Held {
    /// Woken work is off: the shift is refused.
    Off,
    /// Not now: the shift waits until `until`, for `reason`.
    Until { until: SystemTime, reason: String },
    /// Not now, and with no day set, never.
    Never(String),
}

/// What woken runs have spent since `since`.
async fn spent_since<C: GenericClient>(
    c: &C,
    project_id: &str,
    since: DateTime<Utc>,
) -> Result<f64, Error> {
    let row = c
        .query_one(
            "SELECT coalesce(sum(l.cost_usd), 0)::float8
             FROM agent_runtime.ledger_entries l JOIN agent_runtime.runs r ON r.id = l.run_id
             WHERE r.project_id = $1::text::uuid AND $2 = ANY(r.labels) AND l.occurred_at >= $3",
            &[&project_id, &WOKEN, &since],
        )
        .await?;
    Ok(row.get(0))
}

/// Whether a shift may start now: none when it may. Checked in a fixed
/// order: the switch, the hours, the week's cap, the day's. A shift a
/// person is waiting on (`present`, such as one answering what they said
/// in a room) is not held by the hours: they are for work the agents do
/// on their own. The switch and the caps still hold it.
pub async fn hold<C: GenericClient>(
    c: &C,
    project_id: &str,
    now: SystemTime,
    present: bool,
) -> Result<Option<Held>, Error> {
    let s = get(c, project_id).await?;
    if !s.on {
        return Ok(Some(Held::Off));
    }
    let hours = s.hours()?;
    let wait = |from: SystemTime, reason: String| match hours.opening_from(from) {
        Some(until) => Held::Until { until, reason },
        None => Held::Never(reason),
    };
    if !present && !hours.open_at(now) {
        let reason = match hours.next_opening(now) {
            Some(at) => format!(
                "outside the hours for woken work; next opening {}",
                hours.show(at)
            ),
            None => "no days are set for woken work".to_string(),
        };
        return Ok(Some(wait(now, reason)));
    }
    let now_utc: DateTime<Utc> = now.into();
    if let Some(cap) = s.weekly_cap_usd {
        let week = ledger::start_of_week(now_utc);
        let spent = spent_since(c, project_id, week).await?;
        if spent >= cap {
            let next: SystemTime = (week + chrono::Duration::days(7)).into();
            return Ok(Some(wait(
                next,
                format!("woken work's weekly cap is reached: ${spent:.2} of ${cap:.2}"),
            )));
        }
    }
    if let Some(cap) = s.daily_cap_usd {
        let day = ledger::start_of_day(now_utc);
        let spent = spent_since(c, project_id, day).await?;
        if spent >= cap {
            let next: SystemTime = (day + chrono::Duration::days(1)).into();
            return Ok(Some(wait(
                next,
                format!("woken work's daily cap is reached: ${spent:.2} of ${cap:.2}"),
            )));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> SystemTime {
        let t: jiff::Timestamp = text.parse().unwrap();
        t.into()
    }

    #[test]
    fn hours_open_on_their_days_and_cross_midnight() {
        let days = Hours::new(
            "Europe/London",
            Some("09:00"),
            Some("17:00"),
            &[1, 2, 3, 4, 5],
        )
        .unwrap();
        // Monday 2026-10-26, 10:00 in London (GMT).
        assert!(days.open_at(at("2026-10-26T10:00:00Z")));
        assert!(!days.open_at(at("2026-10-26T18:00:00Z")));
        // Saturday: closed, and opens Monday at 09:00.
        assert!(!days.open_at(at("2026-10-31T10:00:00Z")));
        assert_eq!(
            days.next_opening(at("2026-10-31T10:00:00Z")),
            Some(at("2026-11-02T09:00:00Z"))
        );
        let nights = Hours::new("UTC", Some("22:00"), Some("06:00"), &[1]).unwrap();
        assert!(nights.open_at(at("2026-10-26T23:00:00Z")));
        assert!(nights.open_at(at("2026-10-27T05:00:00Z")), "Monday's night");
        assert!(!nights.open_at(at("2026-10-27T23:00:00Z")));
        let always = Hours::new("UTC", None, None, &[1, 2, 3, 4, 5, 6, 7]).unwrap();
        assert!(always.open_at(at("2026-10-31T03:00:00Z")));
    }

    #[test]
    fn settings_are_checked() {
        let bad = |s: WakeSettings| s.check().is_err();
        assert!(WakeSettings::default().check().is_ok());
        assert!(bad(WakeSettings {
            time_zone: "Mars/Olympus".into(),
            ..Default::default()
        }));
        assert!(bad(WakeSettings {
            from: Some("09:00".into()),
            ..Default::default()
        }));
        assert!(bad(WakeSettings {
            days: vec![8],
            ..Default::default()
        }));
        assert!(bad(WakeSettings {
            daily_cap_usd: Some(-1.0),
            ..Default::default()
        }));
    }
}
