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

use std::time::Duration;

use agent_herald::{FEED, Mode, Notice, Recipient, Rule, Severity};
use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::Serialize;
use tokio::sync::watch;
use tokio_postgres::GenericClient;

use crate::Error;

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

/// A person marks one of their notices seen. Answers whether it was new
/// to them; a notice that is someone else's is not found.
pub async fn seen<C: GenericClient>(c: &C, person_id: &str, notice_id: i64) -> Result<bool, Error> {
    let notice = agent_herald::notice(c, notice_id)
        .await
        .map_err(herald_error)?;
    match notice {
        Some(n) if n.recipient.as_deref() == Some(recipient(person_id).as_str()) => {
            agent_herald::acknowledge_notice(c, notice_id)
                .await
                .map_err(herald_error)
        }
        _ => Err(Error::NotFound(format!("notice {notice_id}"))),
    }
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
    /// The notices it carries, to mark seen.
    pub notices: Vec<i64>,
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
                    notices: m.notices,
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
