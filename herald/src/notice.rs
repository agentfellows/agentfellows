//! Notices: what the application says happened, written into the outbox in
//! its own transaction, and acknowledged once a person has seen them.

use std::fmt;
use std::str::FromStr;
use std::time::SystemTime;

use tokio_postgres::GenericClient;
use tokio_postgres::Row;

use crate::Error;

/// How much a notice matters. Rules route on it, and a channel may show it,
/// as a push's priority, for example.
///
/// The variants are in rising order, so `Severity::Info < Severity::Urgent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Good to know; usually gathered into a digest.
    Info,
    /// Someone should do something, but it can wait for the morning.
    Action,
    /// Someone should look now, at night too.
    Urgent,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Action => "action",
            Severity::Urgent => "urgent",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// `FromStr` is what `"urgent".parse::<Severity>()` calls.
impl FromStr for Severity {
    type Err = Error;

    fn from_str(s: &str) -> Result<Severity, Error> {
        match s {
            "info" => Ok(Severity::Info),
            "action" => Ok(Severity::Action),
            "urgent" => Ok(Severity::Urgent),
            other => Err(Error::Invalid(format!(
                "unknown severity {other:?}; one of info, action, urgent"
            ))),
        }
    }
}

/// Something a person should hear about.
///
/// Build one with [`Notice::new`] and the methods after it:
///
/// ```
/// use agent_herald::{Notice, Severity};
/// let notice = Notice::new("ticket.escalated", Severity::Urgent, "Ticket 812 needs you")
///     .body("The support agent could not close it after three tries.")
///     .link("https://desk.example.com/tickets/812")
///     .key("ticket-812");
/// ```
#[derive(Clone, Debug)]
pub struct Notice {
    /// What happened, in the application's words, such as "ticket.escalated".
    /// Rules may match on it.
    pub kind: String,
    pub severity: Severity,
    pub title: String,
    pub body: String,
    /// Where the person goes to act on it.
    pub link: Option<String>,
    /// A recipient's name. `None`: the worker's default recipient.
    pub recipient: Option<String>,
    /// The thing the notice is about. A second notice with the same key and
    /// recipient, within its rule's interval and not yet acknowledged, is not
    /// sent.
    pub key: Option<String>,
}

impl Notice {
    pub fn new(kind: &str, severity: Severity, title: &str) -> Notice {
        Notice {
            kind: kind.to_string(),
            severity,
            title: title.to_string(),
            body: String::new(),
            link: None,
            recipient: None,
            key: None,
        }
    }

    /// Sets the body. Methods that take `self` and return it let a notice be
    /// built in one expression.
    pub fn body(mut self, body: &str) -> Notice {
        self.body = body.to_string();
        self
    }

    pub fn link(mut self, link: &str) -> Notice {
        self.link = Some(link.to_string());
        self
    }

    /// Sends the notice to this recipient instead of the default one.
    pub fn to(mut self, recipient: &str) -> Notice {
        self.recipient = Some(recipient.to_string());
        self
    }

    pub fn key(mut self, key: &str) -> Notice {
        self.key = Some(key.to_string());
        self
    }
}

/// Writes a notice into the outbox through `client`, which should be the
/// application's own transaction: the notice then exists if and only if
/// that transaction commits (ADR 0002). Returns the notice's id.
///
/// `client` is anything that can run a query: a connection or a transaction.
/// That is what the `GenericClient` bound says.
pub async fn notify<C: GenericClient>(client: &C, notice: &Notice) -> Result<i64, Error> {
    if notice.kind.trim().is_empty() {
        return Err(Error::Invalid("a notice needs a kind".into()));
    }
    if notice.title.trim().is_empty() {
        return Err(Error::Invalid("a notice needs a title".into()));
    }
    let row = client
        .query_one(
            "INSERT INTO agent_herald.notices (kind, severity, title, body, link, recipient, key)
             VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
            &[
                &notice.kind,
                &notice.severity.as_str(),
                &notice.title,
                &notice.body,
                &notice.link,
                &notice.recipient,
                &notice.key,
            ],
        )
        .await?;
    Ok(row.get(0))
}

/// Marks every notice with `key` as seen: what of them is not yet sent is
/// not sent, and the key may be said again at once. Returns how many
/// notices it marked.
pub async fn acknowledge<C: GenericClient>(client: &C, key: &str) -> Result<u64, Error> {
    let n = client
        .execute(
            "UPDATE agent_herald.notices SET acknowledged_at = now()
             WHERE key = $1 AND acknowledged_at IS NULL",
            &[&key],
        )
        .await?;
    Ok(n)
}

/// Marks one notice as seen, as [`acknowledge`] does for a key. Returns
/// whether it was not seen before.
pub async fn acknowledge_notice<C: GenericClient>(client: &C, id: i64) -> Result<bool, Error> {
    let n = client
        .execute(
            "UPDATE agent_herald.notices SET acknowledged_at = now()
             WHERE id = $1 AND acknowledged_at IS NULL",
            &[&id],
        )
        .await?;
    Ok(n == 1)
}

/// Where a notice is: waiting to be routed, routed to its recipient's
/// channels, or not sent because its key was said recently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeStatus {
    New,
    Routed,
    Suppressed,
}

/// A notice as recorded, for an application's list of them.
#[derive(Clone, Debug)]
pub struct NoticeRecord {
    pub id: i64,
    pub kind: String,
    pub severity: Severity,
    pub title: String,
    pub body: String,
    pub link: Option<String>,
    /// The recipient named, or once routed, the one it went to.
    pub recipient: Option<String>,
    pub key: Option<String>,
    pub status: NoticeStatus,
    pub created_at: SystemTime,
    pub acknowledged_at: Option<SystemTime>,
}

const NOTICE_COLUMNS: &str =
    "id, kind, severity, title, body, link, recipient, key, status, created_at, acknowledged_at";

/// The latest notices, newest first, at most `limit` of them, before the
/// notice `before` if it is given. Only `recipient`'s if it is given.
pub async fn notices<C: GenericClient>(
    client: &C,
    recipient: Option<&str>,
    before: Option<i64>,
    limit: i64,
) -> Result<Vec<NoticeRecord>, Error> {
    let rows = client
        .query(
            &format!(
                "SELECT {NOTICE_COLUMNS} FROM agent_herald.notices
                 WHERE ($1::text IS NULL OR recipient = $1)
                   AND ($2::bigint IS NULL OR id < $2)
                 ORDER BY id DESC LIMIT $3"
            ),
            &[&recipient, &before, &limit],
        )
        .await?;
    rows.iter().map(notice_record).collect()
}

/// One notice by its id.
pub async fn notice<C: GenericClient>(client: &C, id: i64) -> Result<Option<NoticeRecord>, Error> {
    let row = client
        .query_opt(
            &format!("SELECT {NOTICE_COLUMNS} FROM agent_herald.notices WHERE id = $1"),
            &[&id],
        )
        .await?;
    row.as_ref().map(notice_record).transpose()
}

fn notice_record(row: &Row) -> Result<NoticeRecord, Error> {
    let status = match row.get::<_, &str>(8) {
        "new" => NoticeStatus::New,
        "routed" => NoticeStatus::Routed,
        "suppressed" => NoticeStatus::Suppressed,
        other => return Err(Error::Schema(format!("unknown notice status {other:?}"))),
    };
    Ok(NoticeRecord {
        id: row.get(0),
        kind: row.get(1),
        severity: row.get::<_, &str>(2).parse()?,
        title: row.get(3),
        body: row.get(4),
        link: row.get(5),
        recipient: row.get(6),
        key: row.get(7),
        status,
        created_at: row.get(9),
        acknowledged_at: row.get(10),
    })
}
