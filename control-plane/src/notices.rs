//! Notices to a project's people (RFC 0004, Delivery), through
//! agent-herald, which the server runs. A notice is written in the
//! transaction of the change it tells of, so it exists if and only if that
//! change does; agent-herald then decides when each person hears of it, by
//! its rules and the person's quiet hours and digest, and puts it on the
//! person's feed, which the application reads and shows as it likes.
//!
//! agent-herald knows recipients by name. A person here is
//! `person:<their id>`, unique across the server's projects, and reached
//! through the feed. Rules are the server's: urgent at once, at night too;
//! action when the person's quiet hours end; information in the day's
//! digest.
//!
//! An application tells its people of its own things the same way
//! (RFC 0007): [`send`] writes one notice a person, [`acknowledge_key`]
//! clears them, and [`list`] and the settings are what a person reads and
//! sets. The application's keys live under `app:<project>:` in
//! agent-herald, so projects never clear each other's.

use std::time::Duration;

use agent_herald::{FEED, Mode, Notice, NoticeStatus, Quiet, Recipient, Rule, Severity};
use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use jiff::civil::Time;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::watch;
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::escalations;
use crate::people::Person;

/// The longest a feed request is held waiting for a notice.
pub const FEED_MAX_WAIT: Duration = Duration::from_secs(30);

/// The most feed messages one answer carries.
const FEED_PAGE: i64 = 50;

/// agent-herald's name for a person.
pub fn recipient(person_id: &str) -> String {
    format!("person:{person_id}")
}

/// The server's rules, in order; the first that matches a notice decides.
pub fn default_rules() -> Vec<Rule> {
    vec![
        Rule::new(Mode::Now).severity(Severity::Urgent),
        Rule::new(Mode::Held).severity(Severity::Action),
        Rule::new(Mode::Digest).severity(Severity::Info),
    ]
}

/// Sets the server's rules when none are set yet, as at the first start.
pub async fn ensure_rules<C: GenericClient>(c: &C) -> Result<(), Error> {
    if agent_herald::rules(c)
        .await
        .map_err(herald_error)?
        .is_empty()
    {
        agent_herald::set_rules(c, &default_rules())
            .await
            .map_err(herald_error)?;
    }
    Ok(())
}

/// Makes `person_id` a recipient reached through the feed, if they are
/// not one yet: in UTC, with no quiet hours, the digest at 08:00, until
/// the person sets their own.
async fn ensure_recipient<C: GenericClient>(c: &C, person_id: &str) -> Result<String, Error> {
    let name = recipient(person_id);
    if agent_herald::recipient(c, &name)
        .await
        .map_err(herald_error)?
        .is_none()
    {
        agent_herald::put_recipient(c, &Recipient::new(&name))
            .await
            .map_err(herald_error)?;
        agent_herald::set_channel(c, &name, FEED, "")
            .await
            .map_err(herald_error)?;
    }
    Ok(name)
}

/// Tells `people` of something, in the caller's transaction: one notice
/// each, all with the notice's key, so ending what they tell of
/// ([`acknowledge`]) clears every one. Answers the notices' ids.
pub async fn tell<C: GenericClient>(
    c: &C,
    people: &[String],
    notice: &Notice,
) -> Result<Vec<i64>, Error> {
    let mut ids = Vec::new();
    for person in people {
        let name = ensure_recipient(c, person).await?;
        let n = notice.clone().to(&name);
        ids.push(agent_herald::notify(c, &n).await.map_err(herald_error)?);
    }
    Ok(ids)
}

/// The project's people: whom a notice for "the project's person" goes to.
pub async fn people_of<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<String>, Error> {
    let rows = c
        .query(
            "SELECT id::text FROM agent_runtime.people WHERE project_id::text = $1 ORDER BY created_at",
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// Marks every notice with `key` seen: one not yet sent is not sent.
pub async fn acknowledge<C: GenericClient>(c: &C, key: &str) -> Result<u64, Error> {
    agent_herald::acknowledge(c, key)
        .await
        .map_err(herald_error)
}

/// A person marks one of their notices seen, and with it every other
/// notice of theirs with the same key. Answers whether it was new to them;
/// a notice that is someone else's is not found.
pub async fn seen<C: GenericClient>(c: &C, person_id: &str, notice_id: i64) -> Result<bool, Error> {
    let notice = agent_herald::notice(c, notice_id)
        .await
        .map_err(herald_error)?;
    let name = recipient(person_id);
    match notice {
        Some(n) if n.recipient.as_deref() == Some(name.as_str()) => {
            let new = agent_herald::acknowledge_notice(c, notice_id)
                .await
                .map_err(herald_error)?;
            if let Some(key) = &n.key {
                c.execute(
                    "UPDATE agent_herald.notices SET acknowledged_at = now()
                     WHERE recipient = $1 AND key = $2 AND acknowledged_at IS NULL",
                    &[&name, key],
                )
                .await?;
            }
            Ok(new)
        }
        _ => Err(Error::NotFound(format!("notice {notice_id}"))),
    }
}

/// As [`seen`], and when the notice is an escalation's, marks that
/// escalation seen as the person: it ends, as the escalations API does.
pub async fn mark_seen(
    tx: &Transaction<'_>,
    person: &Person,
    notice_id: i64,
) -> Result<bool, Error> {
    let new = seen(tx, &person.id, notice_id).await?;
    let notice = agent_herald::notice(tx, notice_id)
        .await
        .map_err(herald_error)?;
    let escalation = notice
        .and_then(|n| n.key)
        .and_then(|k| escalations::id_of_key(&k).map(str::to_string));
    if let Some(id) = escalation {
        let why = format!("marked seen by {}", person.name);
        match escalations::end(tx, &person.actor(), &person.project_id, &id, &why).await {
            // The escalation is another project's or gone: nothing to end.
            Ok(_) | Err(Error::NotFound(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(new)
}

/// What an application asks to tell its people (RFC 0007).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewNotice {
    /// Lowercase words with dots and underscores, such as `budget.near`.
    pub kind: String,
    /// `info`, `action` or `urgent`.
    pub severity: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub link: Option<String>,
    /// Ends all notices with it when acknowledged; the same key said again
    /// soon is not sent again.
    #[serde(default)]
    pub key: Option<String>,
    /// Whom to tell: some of the project's people, or all when left out.
    #[serde(default)]
    pub people: Option<Vec<String>>,
}

/// The kinds the server keeps for its own notices.
const SERVER_KIND: &str = "escalation";

fn application_key(project_id: &str, key: &str) -> String {
    format!("app:{project_id}:{key}")
}

/// Tells the project's people, or the listed ones, of something, in the
/// caller's transaction, recorded as `notification.sent` with its kind, severity
/// and how many people, never its words. Answers the notices' ids.
pub async fn send(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    n: &NewNotice,
) -> Result<Vec<i64>, Error> {
    let kind_ok = !n.kind.is_empty()
        && n.kind.len() <= 64
        && n.kind.starts_with(|c: char| c.is_ascii_lowercase())
        && n.kind
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_');
    if !kind_ok {
        return Err(Error::Invalid(
            "a notice's kind is lowercase words with dots or underscores, up to 64 characters"
                .into(),
        ));
    }
    if n.kind.starts_with(SERVER_KIND) {
        return Err(Error::Invalid(format!(
            "kinds starting with {SERVER_KIND} are the server's own"
        )));
    }
    if n.title.trim().is_empty() || n.title.len() > 300 {
        return Err(Error::Invalid(
            "a notice's title is 1 to 300 characters".into(),
        ));
    }
    if n.body.len() > 10_000 {
        return Err(Error::Invalid(
            "a notice's body is 10,000 characters at most".into(),
        ));
    }
    if n.link.as_deref().is_some_and(|l| l.len() > 2_000) {
        return Err(Error::Invalid(
            "a notice's link is 2,000 characters at most".into(),
        ));
    }
    if let Some(key) = &n.key
        && (key.is_empty() || key.len() > 200)
    {
        return Err(Error::Invalid(
            "a notice's key is 1 to 200 characters".into(),
        ));
    }
    let everyone = people_of(tx, project_id).await?;
    let people = match &n.people {
        None => everyone,
        Some(listed) if listed.is_empty() => {
            return Err(Error::Invalid(
                "people lists no one; leave it out to tell everyone".into(),
            ));
        }
        Some(listed) => {
            let mut chosen: Vec<String> = Vec::new();
            for id in listed {
                if !everyone.contains(id) {
                    return Err(Error::Invalid(format!(
                        "{id} is not a person of this project"
                    )));
                }
                if !chosen.contains(id) {
                    chosen.push(id.clone());
                }
            }
            chosen
        }
    };
    let severity: Severity = n
        .severity
        .parse()
        .map_err(|e: agent_herald::Error| Error::Invalid(e.to_string()))?;
    let mut notice = Notice::new(&n.kind, severity, n.title.trim()).body(&n.body);
    if let Some(link) = &n.link {
        notice = notice.link(link);
    }
    if let Some(key) = &n.key {
        notice = notice.key(&application_key(project_id, key));
    }
    let ids = tell(tx, &people, &notice).await?;
    record(
        tx,
        actor,
        project_id,
        "notification.sent",
        "notification",
        &n.kind,
        json!({ "kind": n.kind, "severity": severity.as_str(), "people": people.len() }),
    )
    .await?;
    Ok(ids)
}

/// Marks every notice of the project with the application's `key` seen,
/// recorded as `notification.acknowledged`. Answers how many.
pub async fn acknowledge_key(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    key: &str,
) -> Result<u64, Error> {
    let count = acknowledge(tx, &application_key(project_id, key)).await?;
    record(
        tx,
        actor,
        project_id,
        "notification.acknowledged",
        "notification",
        key,
        json!({ "key": key, "count": count }),
    )
    .await?;
    Ok(count)
}

async fn record(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    action: &str,
    target_kind: &str,
    target_id: &str,
    data: serde_json::Value,
) -> Result<(), Error> {
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: action.into(),
            target_kind: target_kind.into(),
            target_id: target_id.into(),
            data: audit::data(&data),
        },
    )
    .await?;
    Ok(())
}

/// One of a person's notices, as their list shows it.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NoticeItem {
    pub id: i64,
    pub kind: String,
    pub severity: &'static str,
    pub title: String,
    pub body: String,
    pub link: Option<String>,
    /// `new` (not yet routed), `routed` or `suppressed` (said again too soon).
    pub status: &'static str,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub acknowledged_at: Option<DateTime<Utc>>,
}

/// A page of a person's notices, and what is still unseen.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NoticeList {
    pub notifications: Vec<NoticeItem>,
    /// Not yet seen, and not suppressed.
    pub unacknowledged: i64,
    /// Of those, the urgent ones.
    pub urgent: i64,
}

/// The most notices a list carries, and how many it does unasked.
pub const LIST_MAX: i64 = 200;
pub const LIST_DEFAULT: i64 = 50;

/// A person's notices, newest first, before the notice `before`.
pub async fn list<C: GenericClient>(
    c: &C,
    person_id: &str,
    before: Option<i64>,
    limit: Option<i64>,
) -> Result<NoticeList, Error> {
    let name = recipient(person_id);
    let limit = limit.unwrap_or(LIST_DEFAULT).clamp(1, LIST_MAX);
    let records = agent_herald::notices(c, Some(&name), before, limit)
        .await
        .map_err(herald_error)?;
    let notices = records
        .into_iter()
        .map(|r| NoticeItem {
            id: r.id,
            kind: r.kind,
            severity: r.severity.as_str(),
            title: r.title,
            body: r.body,
            link: r.link,
            status: match r.status {
                NoticeStatus::New => "new",
                NoticeStatus::Routed => "routed",
                NoticeStatus::Suppressed => "suppressed",
            },
            created_at: r.created_at.into(),
            acknowledged_at: r.acknowledged_at.map(Into::into),
        })
        .collect();
    let row = c
        .query_one(
            "SELECT count(*), count(*) FILTER (WHERE severity = 'urgent')
             FROM agent_herald.notices
             WHERE recipient = $1 AND acknowledged_at IS NULL AND status <> 'suppressed'",
            &[&name],
        )
        .await?;
    Ok(NoticeList {
        notifications: notices,
        unacknowledged: row.get(0),
        urgent: row.get(1),
    })
}

/// A person's own times for being told, as the API shows and takes them.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// An IANA time zone, such as Europe/London.
    #[serde(default = "utc")]
    pub time_zone: String,
    /// Quiet hours as local `HH:MM` times: both or neither. Action notices
    /// wait for them to end; urgent ones do not.
    #[serde(default)]
    pub quiet_from: Option<String>,
    #[serde(default)]
    pub quiet_to: Option<String>,
    /// When the day's digest is sent, `HH:MM`.
    #[serde(default = "eight")]
    pub digest_at: String,
}

fn utc() -> String {
    "UTC".into()
}

fn eight() -> String {
    "08:00".into()
}

fn hhmm(t: Time) -> String {
    t.strftime("%H:%M").to_string()
}

/// A time written exactly `HH:MM`.
fn parse_hhmm(what: &str, s: &str) -> Result<Time, Error> {
    let t: Time = s
        .parse()
        .map_err(|_| Error::Invalid(format!("{what} {s:?} is not a time such as 22:00")))?;
    if hhmm(t) != s {
        return Err(Error::Invalid(format!(
            "{what} {s:?} is not a time such as 22:00"
        )));
    }
    Ok(t)
}

/// A person's settings; a person never set any has UTC, no quiet hours
/// and the digest at 08:00.
pub async fn settings<C: GenericClient>(c: &C, person_id: &str) -> Result<Settings, Error> {
    let name = recipient(person_id);
    let r = agent_herald::recipient(c, &name)
        .await
        .map_err(herald_error)?
        .unwrap_or_else(|| Recipient::new(&name));
    Ok(Settings {
        time_zone: r.time_zone,
        quiet_from: r.quiet.map(|q| hhmm(q.from)),
        quiet_to: r.quiet.map(|q| hhmm(q.to)),
        digest_at: hhmm(r.digest_at),
    })
}

/// Sets a person's settings, recorded as `notifications.settings_set` by them.
pub async fn set_settings(
    tx: &Transaction<'_>,
    person: &Person,
    s: &Settings,
) -> Result<Settings, Error> {
    let quiet = match (&s.quiet_from, &s.quiet_to) {
        (Some(from), Some(to)) => Some(Quiet {
            from: parse_hhmm("quiet_from", from)?,
            to: parse_hhmm("quiet_to", to)?,
        }),
        (None, None) => None,
        _ => {
            return Err(Error::Invalid(
                "quiet_from and quiet_to are both given or both left out".into(),
            ));
        }
    };
    let name = ensure_recipient(tx, &person.id).await?;
    let mut r = Recipient::new(&name);
    r.time_zone = s.time_zone.clone();
    r.quiet = quiet;
    r.digest_at = parse_hhmm("digest_at", &s.digest_at)?;
    agent_herald::put_recipient(tx, &r)
        .await
        .map_err(herald_error)?;
    let saved = settings(tx, &person.id).await?;
    record(
        tx,
        &person.actor(),
        &person.project_id,
        "notifications.settings_set",
        "person",
        &person.id,
        json!(saved),
    )
    .await?;
    Ok(saved)
}

/// One message on a person's feed: a notice, or a digest of several.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct FeedItem {
    /// The cursor: pass the last one read as `after`.
    pub id: i64,
    pub digest: bool,
    /// `info`, `action` or `urgent`.
    pub severity: &'static str,
    pub title: String,
    pub body: String,
    pub link: Option<String>,
    /// The notifications it carries, to mark seen.
    pub notifications: Vec<i64>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub sent_at: DateTime<Utc>,
}

/// A person's feed messages after `after`, waiting up to `wait` for one
/// when there are none yet: woken by `sent`, the server's worker telling
/// of each message it sends, or every second without one. With no `after`,
/// answers only the cursor, the latest message's, to read on from.
pub async fn feed(
    pool: &Pool,
    sent: Option<watch::Receiver<i64>>,
    person_id: &str,
    after: Option<i64>,
    wait: Duration,
) -> Result<(Vec<FeedItem>, i64), Error> {
    let name = recipient(person_id);
    let Some(after) = after else {
        let conn = pool.get().await?;
        let row = conn
            .query_one(
                "SELECT coalesce(max(id), 0) FROM agent_herald.messages
                 WHERE recipient = $1 AND channel = $2 AND status = 'sent'",
                &[&name, &FEED],
            )
            .await?;
        return Ok((Vec::new(), row.get(0)));
    };
    let deadline = tokio::time::Instant::now() + wait.min(FEED_MAX_WAIT);
    let mut sent = sent;
    loop {
        let messages = {
            let conn = pool.get().await?;
            agent_herald::feed(&**conn, &name, after, FEED_PAGE)
                .await
                .map_err(herald_error)?
        };
        if !messages.is_empty() || tokio::time::Instant::now() >= deadline {
            let cursor = messages.last().map_or(after, |m| m.id);
            let items = messages
                .into_iter()
                .map(|m| FeedItem {
                    id: m.id,
                    digest: m.digest,
                    severity: m.severity.as_str(),
                    title: m.title,
                    body: m.body,
                    link: m.link,
                    notifications: m.notices,
                    sent_at: m.sent_at.into(),
                })
                .collect();
            return Ok((items, cursor));
        }
        // Waits for the worker's next message, or a second, whichever is
        // first, and never past the deadline.
        let pause = deadline
            .saturating_duration_since(tokio::time::Instant::now())
            .min(Duration::from_secs(1));
        match sent.as_mut() {
            Some(rx) => {
                let _ = tokio::time::timeout(pause, rx.changed()).await;
            }
            None => tokio::time::sleep(pause).await,
        }
    }
}

/// agent-herald's error as the crate's.
pub(crate) fn herald_error(e: agent_herald::Error) -> Error {
    match e {
        agent_herald::Error::Database(e) => Error::Database(e),
        other => Error::Invalid(other.to_string()),
    }
}
