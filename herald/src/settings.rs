//! Recipients, their channels and the rules: the data that decides how and
//! when a notice is sent. The application edits them, from its own
//! settings page for example, and the worker reads them on every pass.

use std::fmt;
use std::str::FromStr;

use jiff::civil::Time;
use jiff::tz::TimeZone;
use tokio_postgres::GenericClient;

use crate::{Error, Severity};

/// How a rule sends the notices it matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// At once, also in the recipient's quiet hours.
    Now,
    /// At once, or when the recipient's quiet hours end.
    Held,
    /// Gathered into the recipient's next digest.
    Digest,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Now => "now",
            Mode::Held => "held",
            Mode::Digest => "digest",
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Mode {
    type Err = Error;

    fn from_str(s: &str) -> Result<Mode, Error> {
        match s {
            "now" => Ok(Mode::Now),
            "held" => Ok(Mode::Held),
            "digest" => Ok(Mode::Digest),
            other => Err(Error::Invalid(format!(
                "unknown mode {other:?}; one of now, held, digest"
            ))),
        }
    }
}

/// A recipient's quiet hours, from `from` to `to` in its time zone. They
/// may cross midnight, as 23:00 to 07:00 does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quiet {
    pub from: Time,
    pub to: Time,
}

/// A person told, by the name the application gives them.
#[derive(Clone, Debug, PartialEq)]
pub struct Recipient {
    pub name: String,
    /// An IANA time zone name, such as "Europe/London".
    pub time_zone: String,
    pub quiet: Option<Quiet>,
    /// When the day's digest is sent, in the recipient's time zone.
    pub digest_at: Time,
}

impl Recipient {
    /// A recipient in UTC, with no quiet hours and the digest at 08:00.
    pub fn new(name: &str) -> Recipient {
        Recipient {
            name: name.to_string(),
            time_zone: "UTC".to_string(),
            quiet: None,
            digest_at: Time::constant(8, 0, 0, 0),
        }
    }

    /// The recipient's time zone, looked up in the system's database.
    pub fn zone(&self) -> Result<TimeZone, Error> {
        TimeZone::get(&self.time_zone)
            .map_err(|e| Error::Invalid(format!("time zone {:?}: {e}", self.time_zone)))
    }
}

/// Where a recipient is reached: a channel the worker has registered, by
/// its name, and the address that channel needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecipientChannel {
    pub channel: String,
    pub address: String,
}

/// When notices are sent. The first rule, in the order given, that matches a
/// notice's kind and severity decides; `None` matches any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub kind: Option<String>,
    pub severity: Option<Severity>,
    pub mode: Mode,
    /// How long a key stays quiet once said, unless acknowledged.
    pub repeat_after_seconds: i32,
}

/// How long a key stays quiet by default: a new rule's, and the fallback's
/// when no rule matches a notice.
pub(crate) const DEFAULT_REPEAT_AFTER_SECONDS: i32 = 3600;

impl Rule {
    /// A rule matching any notice, sent with `mode`, a key quiet for an hour.
    pub fn new(mode: Mode) -> Rule {
        Rule {
            kind: None,
            severity: None,
            mode,
            repeat_after_seconds: DEFAULT_REPEAT_AFTER_SECONDS,
        }
    }

    pub fn kind(mut self, kind: &str) -> Rule {
        self.kind = Some(kind.to_string());
        self
    }

    pub fn severity(mut self, severity: Severity) -> Rule {
        self.severity = Some(severity);
        self
    }

    pub fn repeat_after_seconds(mut self, seconds: i32) -> Rule {
        self.repeat_after_seconds = seconds;
        self
    }

    pub(crate) fn matches(&self, kind: &str, severity: Severity) -> bool {
        self.kind.as_deref().is_none_or(|k| k == kind)
            && self.severity.is_none_or(|s| s == severity)
    }
}

/// Times are kept as "HH:MM" text, which any client can read.
fn hhmm(t: Time) -> String {
    format!("{:02}:{:02}", t.hour(), t.minute())
}

fn parse_time(s: &str) -> Result<Time, Error> {
    s.parse::<Time>()
        .map_err(|e| Error::Invalid(format!("time {s:?}: {e}")))
}

/// Adds a recipient, or replaces its time zone, quiet hours and digest time.
pub async fn put_recipient<C: GenericClient>(client: &C, r: &Recipient) -> Result<(), Error> {
    if r.name.trim().is_empty() {
        return Err(Error::Invalid("a recipient needs a name".into()));
    }
    r.zone()?;
    let (from, to) = match r.quiet {
        Some(q) => (Some(hhmm(q.from)), Some(hhmm(q.to))),
        None => (None, None),
    };
    client
        .execute(
            "INSERT INTO agent_herald.recipients (name, time_zone, quiet_from, quiet_to, digest_at)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (name) DO UPDATE SET time_zone = excluded.time_zone,
                 quiet_from = excluded.quiet_from, quiet_to = excluded.quiet_to,
                 digest_at = excluded.digest_at",
            &[&r.name, &r.time_zone, &from, &to, &hhmm(r.digest_at)],
        )
        .await?;
    Ok(())
}

/// A recipient by name, if there is one.
pub async fn recipient<C: GenericClient>(
    client: &C,
    name: &str,
) -> Result<Option<Recipient>, Error> {
    let row = client
        .query_opt(
            "SELECT name, time_zone, quiet_from, quiet_to, digest_at
             FROM agent_herald.recipients WHERE name = $1",
            &[&name],
        )
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let quiet = match (row.get::<_, Option<&str>>(2), row.get::<_, Option<&str>>(3)) {
        (Some(from), Some(to)) => Some(Quiet {
            from: parse_time(from)?,
            to: parse_time(to)?,
        }),
        _ => None,
    };
    Ok(Some(Recipient {
        name: row.get(0),
        time_zone: row.get(1),
        quiet,
        digest_at: parse_time(row.get(4))?,
    }))
}

/// Reaches `recipient` through `channel` at `address`, replacing the
/// address it had there.
pub async fn set_channel<C: GenericClient>(
    client: &C,
    recipient: &str,
    channel: &str,
    address: &str,
) -> Result<(), Error> {
    client
        .execute(
            "INSERT INTO agent_herald.recipient_channels (recipient, channel, address)
             VALUES ($1, $2, $3)
             ON CONFLICT (recipient, channel) DO UPDATE SET address = excluded.address",
            &[&recipient, &channel, &address],
        )
        .await?;
    Ok(())
}

/// Stops reaching `recipient` through `channel`. Returns whether it was.
pub async fn remove_channel<C: GenericClient>(
    client: &C,
    recipient: &str,
    channel: &str,
) -> Result<bool, Error> {
    let n = client
        .execute(
            "DELETE FROM agent_herald.recipient_channels WHERE recipient = $1 AND channel = $2",
            &[&recipient, &channel],
        )
        .await?;
    Ok(n == 1)
}

/// The channels `recipient` is reached through.
pub async fn channels<C: GenericClient>(
    client: &C,
    recipient: &str,
) -> Result<Vec<RecipientChannel>, Error> {
    let rows = client
        .query(
            "SELECT channel, address FROM agent_herald.recipient_channels
             WHERE recipient = $1 ORDER BY channel",
            &[&recipient],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| RecipientChannel {
            channel: r.get(0),
            address: r.get(1),
        })
        .collect())
}

/// Replaces all the rules with `rules`, in that order. Pass a transaction
/// to replace them in one step, so no pass of the worker sees none.
pub async fn set_rules<C: GenericClient>(client: &C, rules: &[Rule]) -> Result<(), Error> {
    for r in rules {
        if r.repeat_after_seconds < 0 {
            return Err(Error::Invalid(
                "a rule's repeat interval cannot be negative".into(),
            ));
        }
    }
    client
        .execute("DELETE FROM agent_herald.rules", &[])
        .await?;
    for (position, r) in rules.iter().enumerate() {
        client
            .execute(
                "INSERT INTO agent_herald.rules (position, kind, severity, mode, repeat_after_seconds)
                 VALUES ($1, $2, $3, $4, $5)",
                &[
                    &(position as i32),
                    &r.kind,
                    &r.severity.map(Severity::as_str),
                    &r.mode.as_str(),
                    &r.repeat_after_seconds,
                ],
            )
            .await?;
    }
    Ok(())
}

/// The rules, in order.
pub async fn rules<C: GenericClient>(client: &C) -> Result<Vec<Rule>, Error> {
    let rows = client
        .query(
            "SELECT kind, severity, mode, repeat_after_seconds
             FROM agent_herald.rules ORDER BY position",
            &[],
        )
        .await?;
    rows.iter()
        .map(|r| {
            Ok(Rule {
                kind: r.get(0),
                severity: r.get::<_, Option<&str>>(1).map(str::parse).transpose()?,
                mode: r.get::<_, &str>(2).parse()?,
                repeat_after_seconds: r.get(3),
            })
        })
        .collect()
}
