//! Connection events (RFC 0028): what happens on a connection, told to an
//! application so it can start its own work from it. A new email in an
//! inbox, a new row in a sheet, a new issue in a repository, or a post to
//! a webhook address.
//!
//! An application **subscribes** to a kind of event on a connection and
//! reads the connection's events with a cursor, as it reads the audit
//! chain. Nothing is pushed: the server fills the feed, and a reader that
//! stops comes back to where it stopped.
//!
//! - **Polling.** The worker asks the connector the way an application
//!   would, with `connectors::call`, so the same rules hold: a person must
//!   have allowed the reading actions for applications, the connection's
//!   limits count the polls, and the key is only ever the broker's. What
//!   each poll saw is remembered in the subscription's `state`; the first
//!   poll only notes what is there, so a subscription tells of what
//!   happens after it, never of the past.
//! - **Webhook.** A `webhook.received` subscription has an address,
//!   `/v1/hooks/<secret>`, whose secret is shown once and kept as a hash,
//!   as an API key is. What is posted there becomes an event.
//!
//! Events are kept for [`RETAIN`], then deleted. Their cursors rise in
//! the order they were stored (storing takes a lock per project, so a
//! reader never passes an event that is about to be stored).

use std::time::Duration;

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::Serialize;
use serde_json::{Map, Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::broker;
use crate::connectors::{self, CallError};

/// How long an event is kept.
pub const RETAIN: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The fewest seconds between two polls of one subscription.
pub const MIN_EVERY: i32 = 30;

/// How often a subscription is polled when it does not say.
pub const DEFAULT_EVERY: i32 = 60;

/// The most events one read answers.
pub const MAX_PAGE: i64 = 200;

/// The most a webhook may post, in bytes.
pub const MAX_HOOK_BODY: usize = 64 * 1024;

/// The most events kept for one subscription, so a webhook that is posted
/// to without end fills nothing.
const MAX_STORED: i64 = 10_000;

/// Subscriptions polled in one turn of the worker.
const BATCH: i64 = 8;

/// The longest wait before a failing poll is tried again.
const MAX_WAIT_SECONDS: i64 = 3600;

/// How many seen ids a subscription remembers.
const SEEN: usize = 200;

/// The most of a failure's text that is kept.
const ERROR_CHARS: usize = 300;

/// What a webhook address starts with.
const HOOK_START: &str = "afh_";

/// A kind of event a connector can give: the actions polling reads with
/// (a person must allow each for applications), or none for a webhook.
struct Spec {
    kind: &'static str,
    /// The connector it belongs to; none is any connection.
    connector: Option<&'static str>,
    actions: &'static [&'static str],
}

const SPECS: &[Spec] = &[
    Spec {
        kind: "email.received",
        connector: Some("gmail_inbox"),
        actions: &["gmail_inbox.recent", "gmail_inbox.message"],
    },
    Spec {
        kind: "sheet.row_added",
        connector: Some("google_sheets"),
        actions: &["google_sheets.read_rows"],
    },
    Spec {
        kind: "issue.opened",
        connector: Some("github"),
        actions: &["github.recent_issues"],
    },
    Spec {
        kind: "issue.opened",
        connector: Some("linear"),
        actions: &["linear.recent_issues"],
    },
    Spec {
        kind: "webhook.received",
        connector: None,
        actions: &[],
    },
];

fn spec(connector: &str, kind: &str) -> Option<&'static Spec> {
    SPECS
        .iter()
        .find(|s| s.kind == kind && s.connector.is_none_or(|c| c == connector))
}

/// The kinds a connector gives, for a refusal that says what to ask for.
fn kinds_of(connector: &str) -> Vec<&'static str> {
    SPECS
        .iter()
        .filter(|s| s.connector.is_none_or(|c| c == connector))
        .map(|s| s.kind)
        .collect()
}

/// An application's wish to hear of a kind of event on a connection.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Subscription {
    pub id: String,
    pub connection: String,
    pub kind: String,
    /// What narrows the kind, such as a sheet's id and range.
    pub config: Value,
    pub every_seconds: i32,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub last_polled_at: Option<DateTime<Utc>>,
    /// Polls that failed in a row.
    pub failures: i32,
    /// Why the last poll failed; empty after one works.
    pub last_error: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
}

/// A subscription as it was just asked for. `hook_path` is a webhook's
/// address, shown only when it was made: the server keeps its hash.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Subscribed {
    #[serde(flatten)]
    pub subscription: Subscription,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hook_path: Option<String>,
    /// False when the same subscription already existed.
    #[serde(skip)]
    pub created: bool,
}

/// What an application asks for.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewSubscription {
    pub kind: String,
    #[serde(default)]
    pub config: Option<Value>,
    #[serde(default)]
    pub every_seconds: Option<i32>,
}

/// One thing that happened on a connection.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Event {
    /// Read from here to continue: `?after=<cursor>`.
    pub cursor: String,
    pub subscription: String,
    pub connection: String,
    pub kind: String,
    /// The thing's own id: a message's, an issue's, a row's number.
    pub key: String,
    /// When the server stored it.
    #[serde(serialize_with = "crate::time::serialize")]
    pub at: DateTime<Utc>,
    pub data: Value,
}

/// A page of events and where to read on from.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Page {
    pub events: Vec<Event>,
    /// The last event's cursor, or the `after` asked for when there is
    /// none: keep it and ask `after=<next>` again.
    pub next: String,
}

const SUB_COLUMNS: &str = "id::text, connection, kind, config, every_seconds, last_polled_at,
    failures, last_error, created_at";

fn scan_subscription(r: &tokio_postgres::Row) -> Subscription {
    Subscription {
        id: r.get(0),
        connection: r.get(1),
        kind: r.get(2),
        config: r.get(3),
        every_seconds: r.get(4),
        last_polled_at: r.get(5),
        failures: r.get(6),
        last_error: r.get(7),
        created_at: r.get(8),
    }
}

/// A kind's config, checked: a sheet needs its id and range, the rest
/// take none.
fn check_config(kind: &str, config: Option<Value>) -> Result<Value, Error> {
    let config = config.unwrap_or_else(|| json!({}));
    let Value::Object(map) = &config else {
        return Err(Error::Invalid("config is an object".into()));
    };
    let wanted: &[&str] = if kind == "sheet.row_added" {
        &["spreadsheet_id", "range"]
    } else {
        &[]
    };
    for name in wanted {
        let ok = map
            .get(*name)
            .and_then(Value::as_str)
            .is_some_and(|v| !v.is_empty() && v.len() <= 200);
        if !ok {
            return Err(Error::Invalid(format!(
                "{kind} needs {name} in its config, as text"
            )));
        }
    }
    if let Some(other) = map.keys().find(|k| !wanted.contains(&k.as_str())) {
        return Err(Error::Invalid(format!("{kind} has no config {other}")));
    }
    Ok(config)
}

/// Subscribes to `kind` on `connection`. The same subscription asked for
/// again is answered as it is. Polling reads through actions a person must
/// have allowed for applications on the connection; if they have not, it
/// is refused now and not left to fail every minute. Recorded as
/// `connection.events_subscribed`.
pub async fn subscribe(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    connection: &str,
    new: NewSubscription,
) -> Result<Subscribed, Error> {
    let (conn, connector) = connectors::connection(tx, project_id, connection).await?;
    let Some(spec) = spec(&connector.name, &new.kind) else {
        return Err(Error::Invalid(format!(
            "{} gives these kinds of event: {}",
            conn.name,
            kinds_of(&connector.name).join(", ")
        )));
    };
    let config = check_config(&new.kind, new.config)?;
    let every = new.every_seconds.unwrap_or(DEFAULT_EVERY);
    if every < MIN_EVERY {
        return Err(Error::Invalid(format!(
            "every_seconds is at least {MIN_EVERY}"
        )));
    }
    let allowed = connectors::application_actions(tx, project_id, &conn.name).await?;
    if let Some(missing) = spec
        .actions
        .iter()
        .find(|a| !allowed.iter().any(|b| b == *a))
    {
        return Err(Error::Forbidden(format!(
            "{} is read to find {} events, and it is not allowed for applications on {}; a signed-in person allows it",
            missing, new.kind, conn.name
        )));
    }
    let existing = tx
        .query_opt(
            &format!(
                "SELECT {SUB_COLUMNS} FROM agent_runtime.connection_event_subscriptions
                 WHERE project_id::text = $1 AND connection = $2 AND kind = $3 AND config = $4"
            ),
            &[&project_id, &conn.name, &new.kind, &config],
        )
        .await?;
    if let Some(row) = existing {
        return Ok(Subscribed {
            subscription: scan_subscription(&row),
            hook_path: None,
            created: false,
        });
    }
    let (secret, hash, prefix) = if spec.actions.is_empty() {
        let secret = crate::keys::token(HOOK_START)?;
        let hash = crate::keys::hash(&secret);
        let prefix = secret.chars().take(8).collect::<String>();
        (Some(secret), Some(hash), Some(prefix))
    } else {
        (None, None, None)
    };
    let row = tx
        .query_one(
            &format!(
                "INSERT INTO agent_runtime.connection_event_subscriptions
                   (project_id, connection, kind, config, every_seconds, hook_hash, hook_prefix,
                    created_by_kind, created_by_id)
                 VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8, $9)
                 RETURNING {SUB_COLUMNS}"
            ),
            &[
                &project_id,
                &conn.name,
                &new.kind,
                &config,
                &every,
                &hash,
                &prefix,
                &actor.kind,
                &actor.id,
            ],
        )
        .await?;
    let subscription = scan_subscription(&row);
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "connection.events_subscribed".into(),
            target_kind: "connection".into(),
            target_id: conn.name.clone(),
            data: audit::data(&json!({ "subscription": subscription.id, "kind": new.kind })),
        },
    )
    .await?;
    Ok(Subscribed {
        subscription,
        hook_path: secret.map(|s| format!("/v1/hooks/{s}")),
        created: true,
    })
}

/// The connection's subscriptions, oldest first.
pub async fn subscriptions<C: GenericClient>(
    c: &C,
    project_id: &str,
    connection: &str,
) -> Result<Vec<Subscription>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {SUB_COLUMNS} FROM agent_runtime.connection_event_subscriptions
                 WHERE project_id::text = $1 AND connection = $2 ORDER BY created_at, id"
            ),
            &[&project_id, &connection],
        )
        .await?;
    Ok(rows.iter().map(scan_subscription).collect())
}

/// Ends a subscription and deletes its events. Recorded as
/// `connection.events_unsubscribed`.
pub async fn unsubscribe(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    connection: &str,
    id: &str,
) -> Result<(), Error> {
    let done = tx
        .execute(
            "DELETE FROM agent_runtime.connection_event_subscriptions
             WHERE project_id::text = $1 AND connection = $2 AND id::text = $3",
            &[&project_id, &connection, &id],
        )
        .await?;
    if done == 0 {
        return Err(Error::NotFound("subscription".into()));
    }
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "connection.events_unsubscribed".into(),
            target_kind: "connection".into(),
            target_id: connection.into(),
            data: audit::data(&json!({ "subscription": id })),
        },
    )
    .await?;
    Ok(())
}

/// The connection's events after `after` (0 for the first), oldest first,
/// of `kind` when given, at most `limit` (and [`MAX_PAGE`]).
pub async fn events<C: GenericClient>(
    c: &C,
    project_id: &str,
    connection: &str,
    after: i64,
    kind: Option<&str>,
    limit: i64,
) -> Result<Page, Error> {
    let limit = limit.clamp(1, MAX_PAGE);
    let rows = c
        .query(
            "SELECT cursor, subscription_id::text, connection, kind, dedupe_key, created_at, data
             FROM agent_runtime.connection_events
             WHERE project_id::text = $1 AND connection = $2 AND cursor > $3
               AND ($4::text IS NULL OR kind = $4)
             ORDER BY cursor LIMIT $5",
            &[&project_id, &connection, &after, &kind, &limit],
        )
        .await?;
    let events: Vec<Event> = rows
        .iter()
        .map(|r| Event {
            cursor: r.get::<_, i64>(0).to_string(),
            subscription: r.get(1),
            connection: r.get(2),
            kind: r.get(3),
            key: r.get(4),
            at: r.get(5),
            data: r.get(6),
        })
        .collect();
    let next = events
        .last()
        .map_or_else(|| after.to_string(), |e| e.cursor.clone());
    Ok(Page { events, next })
}

/// Stores events for a subscription, each once (the same key is skipped),
/// and answers how many were new. A lock per project, held to the
/// transaction's end, makes cursors rise in the order they commit.
async fn store(
    tx: &Transaction<'_>,
    project_id: &str,
    connection: &str,
    subscription_id: &str,
    kind: &str,
    events: &[(String, Value)],
) -> Result<u64, Error> {
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('connection events ' || $1::text))",
        &[&project_id],
    )
    .await?;
    let mut stored = 0;
    for (key, data) in events {
        stored += tx
            .execute(
                "INSERT INTO agent_runtime.connection_events
                   (project_id, connection, subscription_id, kind, dedupe_key, data)
                 VALUES ($1::text::uuid, $2, $3::text::uuid, $4, $5, $6)
                 ON CONFLICT (subscription_id, dedupe_key) DO NOTHING",
                &[&project_id, &connection, &subscription_id, &kind, key, data],
            )
            .await?;
    }
    Ok(stored)
}

/// Deletes the events older than [`RETAIN`].
pub async fn prune(pool: &Pool) -> Result<u64, Error> {
    let conn = pool.get().await?;
    let seconds = RETAIN.as_secs() as f64;
    Ok(conn
        .execute(
            "DELETE FROM agent_runtime.connection_events
             WHERE created_at < now() - make_interval(secs => $1)",
            &[&seconds],
        )
        .await?)
}

/// A post to a webhook address: stored as an event of its subscription.
/// JSON is kept as JSON, any other text as text. Answers not found for a
/// secret that is no subscription's, with nothing to tell it apart from a
/// wrong one.
pub async fn receive(
    pool: &Pool,
    secret: &str,
    content_type: &str,
    body: &[u8],
) -> Result<(), Error> {
    if body.len() > MAX_HOOK_BODY {
        return Err(Error::Invalid(format!(
            "a post is at most {MAX_HOOK_BODY} bytes"
        )));
    }
    let hash = crate::keys::hash(secret);
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let row = tx
        .query_opt(
            "SELECT id::text, project_id::text, connection FROM agent_runtime.connection_event_subscriptions
             WHERE hook_hash = $1",
            &[&hash],
        )
        .await?
        .ok_or_else(|| Error::NotFound("webhook".into()))?;
    let (id, project_id, connection): (String, String, String) =
        (row.get(0), row.get(1), row.get(2));
    let text =
        std::str::from_utf8(body).map_err(|_| Error::Invalid("a post is text or JSON".into()))?;
    let parsed = if content_type.starts_with("application/json") {
        serde_json::from_str::<Value>(text)
            .map_err(|e| Error::Invalid(format!("the body is not JSON: {e}")))?
    } else {
        Value::String(text.to_string())
    };
    let data = json!({ "content_type": content_type, "body": parsed });
    // The count is checked before storing. The lock `store` takes for the
    // project orders the cursors but not this count, so two webhooks
    // arriving together may pass the cap by a few events: it is
    // approximate.
    let stored: i64 = tx
        .query_one(
            "SELECT count(*) FROM agent_runtime.connection_events WHERE subscription_id::text = $1",
            &[&id],
        )
        .await?
        .get(0);
    if stored >= MAX_STORED {
        return Err(Error::Invalid(
            "this webhook holds as many events as it may; read them, they are deleted in time"
                .into(),
        ));
    }
    let key: String = tx
        .query_one("SELECT gen_random_uuid()::text", &[])
        .await?
        .get(0);
    store(
        &tx,
        &project_id,
        &connection,
        &id,
        "webhook.received",
        &[(key, data)],
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

// ---- polling ----------------------------------------------------------

/// A subscription claimed for a poll, with what it remembers.
struct Due {
    id: String,
    project_id: String,
    connection: String,
    kind: String,
    config: Value,
    every_seconds: i32,
    failures: i32,
    state: Option<Value>,
    actor: Actor,
}

/// What a poll found: events to store, and what to remember.
struct Found {
    events: Vec<(String, Value)>,
    state: Value,
}

/// Polls the subscriptions that are due, a few at a time. A claimed
/// subscription is not due again for a minute, so two servers (or a slow
/// poll) never poll one twice at once.
pub async fn poll_due(pool: &Pool, broker: &broker::Client) -> Result<(), Error> {
    let due = {
        let conn = pool.get().await?;
        conn.query(
            "UPDATE agent_runtime.connection_event_subscriptions
             SET next_poll_at = now() + interval '60 seconds'
             WHERE id IN (
                 SELECT id FROM agent_runtime.connection_event_subscriptions
                 WHERE hook_hash IS NULL AND next_poll_at <= now()
                 ORDER BY next_poll_at LIMIT $1 FOR UPDATE SKIP LOCKED)
             RETURNING id::text, project_id::text, connection, kind, config, every_seconds,
                       failures, state, created_by_kind, created_by_id",
            &[&BATCH],
        )
        .await?
    };
    for r in due {
        let due = Due {
            id: r.get(0),
            project_id: r.get(1),
            connection: r.get(2),
            kind: r.get(3),
            config: r.get(4),
            every_seconds: r.get(5),
            failures: r.get(6),
            state: r.get(7),
            actor: Actor {
                kind: r.get(8),
                id: r.get(9),
            },
        };
        let polled = poll_one(pool, broker, &due).await;
        finish(pool, &due, polled).await?;
    }
    Ok(())
}

/// Records how a poll went: what it found stored with the new state, or
/// the failure and when to try again.
async fn finish(pool: &Pool, due: &Due, polled: Result<Found, CallError>) -> Result<(), Error> {
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    match polled {
        Ok(found) => {
            store(
                &tx,
                &due.project_id,
                &due.connection,
                &due.id,
                &due.kind,
                &found.events,
            )
            .await?;
            tx.execute(
                "UPDATE agent_runtime.connection_event_subscriptions
                 SET state = $2, last_polled_at = now(), failures = 0, last_error = '',
                     next_poll_at = now() + make_interval(secs => $3)
                 WHERE id::text = $1",
                &[&due.id, &found.state, &(due.every_seconds as f64)],
            )
            .await?;
        }
        // Past the connection's limits: not a failure, try again later.
        Err(CallError::OverLimit(why)) => {
            tx.execute(
                "UPDATE agent_runtime.connection_event_subscriptions
                 SET last_error = $2, next_poll_at = now() + make_interval(secs => $3)
                 WHERE id::text = $1",
                &[&due.id, &why, &(due.every_seconds as f64)],
            )
            .await?;
        }
        Err(e) => {
            let why = match e {
                CallError::Refused(e) => e.to_string(),
                CallError::Failed(why) => why,
                CallError::OverLimit(_) => unreachable!("handled above"),
            };
            let why: String = why.chars().take(ERROR_CHARS).collect();
            // Waiting longer each time, up to an hour.
            let wait = (i64::from(due.every_seconds) << due.failures.clamp(0, 10) as u32)
                .min(MAX_WAIT_SECONDS);
            tx.execute(
                "UPDATE agent_runtime.connection_event_subscriptions
                 SET failures = failures + 1, last_error = $2, last_polled_at = now(),
                     next_poll_at = now() + make_interval(secs => $3)
                 WHERE id::text = $1",
                &[&due.id, &why, &(wait as f64)],
            )
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// One poll: reads the connector as the subscribing key would.
async fn poll_one(pool: &Pool, broker: &broker::Client, due: &Due) -> Result<Found, CallError> {
    let call = |action: &'static str, input: Value| {
        connectors::call(
            pool,
            broker,
            &due.actor,
            &due.project_id,
            &due.connection,
            action,
            input,
        )
    };
    // The connector's own name tells which service's answer to read.
    let connector = {
        let conn = pool.get().await.map_err(Error::from)?;
        connectors::connection(&**conn, &due.project_id, &due.connection)
            .await?
            .1
            .name
    };
    match (due.kind.as_str(), connector) {
        ("email.received", _) => {
            let listed = call("gmail_inbox.recent", json!({})).await?;
            let ids: Vec<String> = listed["messages"]
                .as_array()
                .map(|m| {
                    m.iter()
                        .filter_map(|m| m["id"].as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let (fresh, state) = fresh(&due.state, &ids);
            let mut events = Vec::new();
            for i in fresh {
                let message = call("gmail_inbox.message", json!({ "id": ids[i] })).await?;
                events.push((ids[i].clone(), email_event(&message)));
            }
            Ok(Found { events, state })
        }
        ("sheet.row_added", _) => {
            let answer = call("google_sheets.read_rows", due.config.clone()).await?;
            let rows = answer["values"].as_array().cloned().unwrap_or_default();
            let (added, state) = new_rows(&due.state, &rows);
            Ok(Found {
                events: added
                    .into_iter()
                    .map(|(n, values)| (n.to_string(), json!({ "row": n, "values": values })))
                    .collect(),
                state,
            })
        }
        ("issue.opened", c) => {
            let action = if c == "linear" {
                "linear.recent_issues"
            } else {
                "github.recent_issues"
            };
            let answer = call(action, json!({})).await?;
            let issues: Vec<&Value> = answer["issues"]
                .as_array()
                .map(|a| a.iter().filter(|i| !is_pull_request(i)).collect())
                .unwrap_or_default();
            let keys: Vec<String> = issues.iter().map(|i| issue_key(i)).collect();
            let (fresh, state) = fresh(&due.state, &keys);
            Ok(Found {
                events: fresh
                    .into_iter()
                    .map(|i| (keys[i].clone(), issue_event(issues[i])))
                    .collect(),
                state,
            })
        }
        (kind, _) => Err(Error::Invalid(format!("{kind} is not polled")).into()),
    }
}

/// Which of `keys` (newest first) a subscription has not seen, as indexes,
/// oldest first, and the state to remember. With no state this is the
/// first poll: it notes what is there and tells of none.
fn fresh(state: &Option<Value>, keys: &[String]) -> (Vec<usize>, Value) {
    let seen: Vec<String> = state
        .as_ref()
        .and_then(|s| s["seen"].as_array())
        .map(|a| {
            a.iter()
                .filter_map(|k| k.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let new: Vec<usize> = if state.is_none() {
        Vec::new()
    } else {
        (0..keys.len())
            .rev()
            .filter(|&i| !seen.contains(&keys[i]))
            .collect()
    };
    // The newest ids first, then what was seen before that, bounded.
    let mut remembered: Vec<&String> = keys.iter().collect();
    remembered.extend(seen.iter().filter(|k| !keys.contains(k)));
    remembered.truncate(SEEN);
    (new, json!({ "seen": remembered }))
}

/// The rows of a sheet added since the last poll, as (row number from 1,
/// cells), and the state to remember: how many rows there were. Rows
/// counted are those of the range read, so a range starting at the top
/// gives the sheet's own row numbers. With no state it notes the rows
/// there and tells of none.
fn new_rows(state: &Option<Value>, rows: &[Value]) -> (Vec<(usize, Value)>, Value) {
    let before = state
        .as_ref()
        .and_then(|s| s["rows"].as_u64())
        .map(|n| n as usize);
    let added = match before {
        Some(n) if n < rows.len() => rows
            .iter()
            .enumerate()
            .skip(n)
            .map(|(i, r)| (i + 1, r.clone()))
            .collect(),
        _ => Vec::new(),
    };
    (added, json!({ "rows": rows.len() }))
}

/// An email as an event: who, what about, the first words, when.
fn email_event(message: &Value) -> Value {
    let header = |name: &str| {
        message["payload"]["headers"]
            .as_array()
            .and_then(|h| {
                h.iter().find(|h| {
                    h["name"]
                        .as_str()
                        .is_some_and(|n| n.eq_ignore_ascii_case(name))
                })
            })
            .and_then(|h| h["value"].as_str())
            .unwrap_or_default()
            .to_string()
    };
    let received = message["internalDate"]
        .as_str()
        .and_then(|ms| ms.parse::<i64>().ok())
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .map(|t| crate::gojson::time(&t));
    json!({
        "id": message["id"],
        "thread_id": message["threadId"],
        "from": header("From"),
        "to": header("To"),
        "subject": header("Subject"),
        "snippet": message["snippet"],
        "received_at": received,
    })
}

/// GitHub lists pull requests among issues; their address says so.
fn is_pull_request(issue: &Value) -> bool {
    issue["html_url"]
        .as_str()
        .is_some_and(|u| u.contains("/pull/"))
}

/// An issue's own id: GitHub's number, Linear's id.
fn issue_key(issue: &Value) -> String {
    match issue["number"].as_i64() {
        Some(n) => n.to_string(),
        None => issue["id"].as_str().unwrap_or_default().to_string(),
    }
}

/// An issue as an event, whichever service it came from.
fn issue_event(issue: &Value) -> Value {
    let mut out = Map::new();
    let mut put = |name: &str, v: &Value| {
        if !v.is_null() {
            out.insert(name.into(), v.clone());
        }
    };
    put("number", &issue["number"]);
    put("id", &issue["id"]);
    put("identifier", &issue["identifier"]);
    put("title", &issue["title"]);
    put(
        "url",
        if issue["html_url"].is_null() {
            &issue["url"]
        } else {
            &issue["html_url"]
        },
    );
    put(
        "state",
        if issue["state"].is_object() {
            &issue["state"]["name"]
        } else {
            &issue["state"]
        },
    );
    put(
        "author",
        if issue["login"].is_null() {
            &issue["creator"]["name"]
        } else {
            &issue["login"]
        },
    );
    put(
        "created_at",
        if issue["created_at"].is_null() {
            &issue["createdAt"]
        } else {
            &issue["created_at"]
        },
    );
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(k: &[&str]) -> Vec<String> {
        k.iter().map(|k| k.to_string()).collect()
    }

    #[test]
    fn the_first_poll_tells_of_nothing_and_the_next_of_what_is_new_oldest_first() {
        let (none, state) = fresh(&None, &keys(&["c", "b", "a"]));
        assert!(none.is_empty());
        let (new, state) = fresh(&Some(state), &keys(&["e", "d", "c", "b"]));
        assert_eq!(new, vec![1, 0], "d before e: oldest first");
        assert_eq!(state["seen"], json!(["e", "d", "c", "b", "a"]));
        let (again, _) = fresh(&Some(state), &keys(&["e", "d", "c", "b"]));
        assert!(again.is_empty());
    }

    #[test]
    fn rows_are_counted_from_the_range_and_a_shorter_sheet_is_not_new() {
        let rows: Vec<Value> = vec![json!(["a"]), json!(["b"])];
        let (none, state) = new_rows(&None, &rows);
        assert!(none.is_empty());
        let more: Vec<Value> = vec![json!(["a"]), json!(["b"]), json!(["c", 1])];
        let (added, state) = new_rows(&Some(state), &more);
        assert_eq!(added, vec![(3, json!(["c", 1]))]);
        let (after_delete, state) = new_rows(&Some(state), &rows);
        assert!(after_delete.is_empty());
        assert_eq!(state, json!({ "rows": 2 }));
    }

    #[test]
    fn an_email_event_has_who_what_and_when() {
        let message = json!({ "id": "m2", "threadId": "t2", "snippet": "Hi", "internalDate": "1794000000000",
            "payload": { "headers": [{ "name": "from", "value": "Ada <ada@example.com>" }, { "name": "Subject", "value": "Pickup" }] } });
        let e = email_event(&message);
        assert_eq!(e["from"], "Ada <ada@example.com>");
        assert_eq!(e["subject"], "Pickup");
        assert_eq!(e["to"], "");
        assert_eq!(e["received_at"], "2026-11-06T21:20:00Z");
    }

    #[test]
    fn issues_of_both_services_have_one_shape_and_pull_requests_are_skipped() {
        let github = json!({ "number": 9, "title": "T", "state": "open", "html_url": "https://github.com/o/r/issues/9", "created_at": "2026-11-12T08:00:00Z", "login": "ada" });
        assert_eq!(issue_key(&github), "9");
        assert_eq!(issue_event(&github)["author"], "ada");
        let linear = json!({ "id": "i9", "identifier": "OPS-9", "title": "T", "url": "https://linear.app/x", "createdAt": "2026-11-12T08:00:00.000Z", "state": { "name": "Todo" }, "creator": { "name": "Ada" } });
        assert_eq!(issue_key(&linear), "i9");
        let e = issue_event(&linear);
        assert_eq!((&e["state"], &e["author"]), (&json!("Todo"), &json!("Ada")));
        assert!(is_pull_request(
            &json!({ "html_url": "https://github.com/o/r/pull/8" })
        ));
        assert!(!is_pull_request(&github));
    }

    #[test]
    fn config_is_what_the_kind_needs_and_nothing_else() {
        assert!(
            check_config(
                "sheet.row_added",
                Some(json!({ "spreadsheet_id": "s", "range": "A:C" }))
            )
            .is_ok()
        );
        assert!(check_config("sheet.row_added", None).is_err());
        assert!(check_config("email.received", Some(json!({ "x": 1 }))).is_err());
        assert_eq!(check_config("email.received", None).unwrap(), json!({}));
    }
}
