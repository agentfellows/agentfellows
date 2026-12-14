//! An application's event webhook: the project's audit chain, delivered as
//! it grows to an address the application sets, so it learns of what
//! changed on the server's side (a run ended, a proposal decided, a budget
//! spent) without asking again and again (RFC 0005).
//!
//! The chain is already the record of every change, written in the change's
//! own transaction, one event at a time per project, so delivering it needs
//! nothing new written per change: the endpoint keeps how far delivery has
//! gone, and the worker posts the events after that, oldest first, in
//! batches. A batch the application does not take with a 2xx is sent again
//! later, waiting longer each time, up to an hour; so an event may arrive
//! twice, never out of order, and the application keeps the highest `seq`
//! it has taken.
//!
//! Each batch is signed with the project's webhook secret, as webhook tools'
//! calls are (`gateway::sign`). Delivering writes nothing into the chain, or
//! every delivery would make an event to deliver.

use std::time::Duration;

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry, Event};
use crate::gateway::{self, SIGNATURE_HEADER};
use crate::outbound::Outbound;

/// The most events one batch carries.
pub const BATCH: i64 = 100;

/// How long the application has to answer a batch.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The longest wait before a batch is sent again.
const MAX_WAIT_SECONDS: i64 = 3600;

/// How long a server holds an endpoint while it delivers, so two servers
/// never deliver the same batch at once.
const LEASE_SECONDS: i64 = 30;

/// The most of a failure's text that is kept.
const ERROR_CHARS: usize = 300;

/// Where a project's events go, and how delivery stands.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Endpoint {
    pub url: String,
    /// Prefixes of the actions delivered, such as `run.`; none is every one.
    pub actions: Vec<String>,
    /// The last event delivered, or passed over by the prefixes.
    pub delivered_seq: i64,
    /// Batches refused in a row.
    pub failures: i32,
    #[serde(serialize_with = "crate::time::serialize")]
    pub next_attempt_at: DateTime<Utc>,
    /// Why the last batch was refused; empty after one is taken.
    pub last_error: String,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub last_delivered_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

/// Where delivery starts when an endpoint is set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Start {
    /// With the next event: what happened before is not sent.
    #[default]
    Now,
    /// With the project's first event: the whole chain is sent.
    Beginning,
}

/// An endpoint to set.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NewEndpoint {
    pub url: String,
    #[serde(default)]
    pub actions: Vec<String>,
    #[serde(default)]
    pub start: Start,
}

const COLUMNS: &str = "url, actions, delivered_seq, failures, next_attempt_at, last_error,
     last_delivered_at, updated_at";

fn scan(r: &tokio_postgres::Row) -> Endpoint {
    Endpoint {
        url: r.get(0),
        actions: r.get(1),
        delivered_seq: r.get(2),
        failures: r.get(3),
        next_attempt_at: r.get(4),
        last_error: r.get(5),
        last_delivered_at: r.get(6),
        updated_at: r.get(7),
    }
}

/// An event as the API shows it, in `/v1/audit` and in a delivered batch.
pub fn to_json(e: &Event) -> Value {
    json!({
        "seq": e.seq,
        "occurred_at": crate::gojson::time(&e.occurred_at),
        "actor": e.actor,
        "action": e.action,
        "target_kind": e.target_kind,
        "target_id": e.target_id,
        "data": serde_json::from_str::<Value>(&e.data).unwrap_or(Value::Null),
        "hash": e.hash_hex(),
    })
}

/// The project's endpoint, if it has set one.
pub async fn get<C: GenericClient>(c: &C, project_id: &str) -> Result<Option<Endpoint>, Error> {
    let row = c
        .query_opt(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.event_endpoints WHERE project_id::text = $1"
            ),
            &[&project_id],
        )
        .await?;
    Ok(row.as_ref().map(scan))
}

/// A prefix of actions: lower-case letters, digits, `_` and `.`, such as
/// `run.` or `run.done`.
fn prefix_ok(p: &str) -> bool {
    (1..=60).contains(&p.len())
        && p.starts_with(|c: char| c.is_ascii_lowercase())
        && p.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
}

/// Sets the project's endpoint, replacing the one before, recorded as
/// `events.endpoint_set`. The project needs a webhook secret first, to sign
/// the batches with.
pub async fn set(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    new: NewEndpoint,
) -> Result<Endpoint, Error> {
    let url = new.url.trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.len() > 2000 {
        return Err(Error::Invalid(
            "an endpoint's url is an http or https address of up to 2,000 characters".into(),
        ));
    }
    if new.actions.len() > 20 || !new.actions.iter().all(|p| prefix_ok(p)) {
        return Err(Error::Invalid(
            "at most 20 action prefixes, each lower-case letters, digits, _ and ., such as run."
                .into(),
        ));
    }
    let has_secret = tx
        .query_opt(
            "SELECT 1 FROM agent_runtime.webhook_secrets WHERE project_id::text = $1",
            &[&project_id],
        )
        .await?
        .is_some();
    if !has_secret {
        return Err(Error::Invalid(
            "the batches are signed with the project's webhook secret: make one first with POST /v1/webhook-secret".into(),
        ));
    }
    let from: i64 = match new.start {
        Start::Beginning => 0,
        Start::Now => tx
            .query_one(
                "SELECT coalesce(max(seq), 0) FROM agent_runtime.audit_events
                 WHERE company_id::text = $1",
                &[&project_id],
            )
            .await?
            .get(0),
    };
    let row = tx
        .query_one(
            &format!(
                "INSERT INTO agent_runtime.event_endpoints (project_id, url, actions, delivered_seq)
                 VALUES ($1::text::uuid, $2, $3, $4)
                 ON CONFLICT (project_id) DO UPDATE SET url = EXCLUDED.url,
                     actions = EXCLUDED.actions, delivered_seq = EXCLUDED.delivered_seq,
                     failures = 0, next_attempt_at = now(), last_error = '', updated_at = now()
                 RETURNING {COLUMNS}"
            ),
            &[&project_id, &url, &new.actions, &from],
        )
        .await?;
    record(
        tx,
        actor,
        project_id,
        "events.endpoint_set",
        json!({ "url": url, "actions": new.actions, "start": new.start }),
    )
    .await?;
    Ok(scan(&row))
}

/// Removes the project's endpoint, recorded as `events.endpoint_removed`.
pub async fn remove(tx: &Transaction<'_>, actor: &Actor, project_id: &str) -> Result<(), Error> {
    let n = tx
        .execute(
            "DELETE FROM agent_runtime.event_endpoints WHERE project_id::text = $1",
            &[&project_id],
        )
        .await?;
    if n == 0 {
        return Err(Error::NotFound("event endpoint".into()));
    }
    record(tx, actor, project_id, "events.endpoint_removed", json!({})).await
}

async fn record(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    action: &str,
    data: Value,
) -> Result<(), Error> {
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: action.into(),
            target_kind: "project".into(),
            target_id: project_id.into(),
            data: audit::data(&data),
        },
    )
    .await?;
    Ok(())
}

/// How long to wait after `failures` refusals in a row: 2, 4, 8 seconds
/// and so on, at most an hour.
fn wait_after(failures: i32) -> i64 {
    2_i64
        .saturating_pow(failures.clamp(0, 30) as u32)
        .min(MAX_WAIT_SECONDS)
}

/// What one attempt at an endpoint did.
#[derive(Debug, PartialEq)]
enum Attempt {
    /// Events were posted and taken, or passed over, up to this seq.
    MovedTo(i64),
    /// Nothing new.
    Nothing,
    /// The batch was refused, for this reason.
    Refused(String),
}

/// Delivers what is due at every project's endpoint: one batch each.
/// Answers how many batches were taken. A refusal is kept on the endpoint,
/// never an error; only the database failing is.
pub async fn deliver_due(pool: &Pool, http: &Outbound) -> Result<usize, Error> {
    // Leased, so two servers never deliver the same batch at once; the
    // lease ends with the attempt.
    let due: Vec<(String, Endpoint)> = {
        let conn = pool.get().await?;
        conn.query(
            &format!(
                "UPDATE agent_runtime.event_endpoints
                 SET next_attempt_at = now() + make_interval(secs => $1)
                 WHERE next_attempt_at <= now()
                 RETURNING project_id::text, {COLUMNS}"
            ),
            &[&(LEASE_SECONDS as f64)],
        )
        .await?
        .iter()
        .map(|r| {
            let project: String = r.get(0);
            let e = Endpoint {
                url: r.get(1),
                actions: r.get(2),
                delivered_seq: r.get(3),
                failures: r.get(4),
                next_attempt_at: r.get(5),
                last_error: r.get(6),
                last_delivered_at: r.get(7),
                updated_at: r.get(8),
            };
            (project, e)
        })
        .collect()
    };
    let mut taken = 0;
    for (project, endpoint) in due {
        let attempt = attempt(pool, http, &project, &endpoint).await?;
        let conn = pool.get().await?;
        match attempt {
            Attempt::MovedTo(seq) => {
                taken += 1;
                // Ready again at once: more may be waiting.
                conn.execute(
                    "UPDATE agent_runtime.event_endpoints SET delivered_seq = $2, failures = 0,
                         last_error = '', last_delivered_at = now(), next_attempt_at = now()
                     WHERE project_id::text = $1 AND url = $3",
                    &[&project, &seq, &endpoint.url],
                )
                .await?;
            }
            Attempt::Nothing => {
                conn.execute(
                    "UPDATE agent_runtime.event_endpoints SET next_attempt_at = now()
                     WHERE project_id::text = $1 AND url = $2",
                    &[&project, &endpoint.url],
                )
                .await?;
            }
            Attempt::Refused(why) => {
                let failures = endpoint.failures + 1;
                let why: String = why.chars().take(ERROR_CHARS).collect();
                conn.execute(
                    "UPDATE agent_runtime.event_endpoints SET failures = $2, last_error = $3,
                         next_attempt_at = now() + make_interval(secs => $4)
                     WHERE project_id::text = $1 AND url = $5",
                    &[
                        &project,
                        &failures,
                        &why,
                        &(wait_after(failures) as f64),
                        &endpoint.url,
                    ],
                )
                .await?;
            }
        }
    }
    Ok(taken)
}

/// One batch for one endpoint: the events after where delivery stands,
/// those the prefixes pass, posted signed.
async fn attempt(
    pool: &Pool,
    http: &Outbound,
    project: &str,
    endpoint: &Endpoint,
) -> Result<Attempt, Error> {
    let (events, secret) = {
        let conn = pool.get().await?;
        let events = audit::after(&**conn, project, endpoint.delivered_seq, BATCH).await?;
        let secret: Option<String> = conn
            .query_opt(
                "SELECT secret FROM agent_runtime.webhook_secrets WHERE project_id::text = $1",
                &[&project],
            )
            .await?
            .map(|r| r.get(0));
        (events, secret)
    };
    let Some(last) = events.last().map(|e| e.seq) else {
        return Ok(Attempt::Nothing);
    };
    let wanted: Vec<Value> = events
        .iter()
        .filter(|e| {
            endpoint.actions.is_empty() || endpoint.actions.iter().any(|p| e.action.starts_with(p))
        })
        .map(to_json)
        .collect();
    if wanted.is_empty() {
        return Ok(Attempt::MovedTo(last));
    }
    let Some(secret) = secret else {
        return Ok(Attempt::Refused(
            "the project has no webhook secret to sign with".into(),
        ));
    };
    let body = serde_json::to_vec(&json!({ "events": wanted })).unwrap_or_default();
    let signature = gateway::sign(&secret, Utc::now().timestamp(), &body);
    let client = match http.to(&endpoint.url).await {
        Ok(client) => client,
        Err(why) => return Ok(Attempt::Refused(why)),
    };
    let sent = client
        .post(&endpoint.url)
        .header("Content-Type", "application/json")
        .header(SIGNATURE_HEADER, signature)
        .timeout(TIMEOUT)
        .body(body)
        .send()
        .await;
    Ok(match sent {
        Ok(r) if r.status().is_success() => Attempt::MovedTo(last),
        Ok(r) => Attempt::Refused(format!("the endpoint answered {}", r.status())),
        Err(e) => Attempt::Refused(format!("the endpoint could not be reached: {e}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_doubles_up_to_an_hour() {
        assert_eq!(wait_after(1), 2);
        assert_eq!(wait_after(2), 4);
        assert_eq!(wait_after(11), 2048);
        assert_eq!(wait_after(12), 3600);
        assert_eq!(wait_after(1000), 3600);
    }

    #[test]
    fn prefixes_are_plain_words() {
        assert!(prefix_ok("run."));
        assert!(prefix_ok("approval.decided"));
        assert!(!prefix_ok(""));
        assert!(!prefix_ok("Run."));
        assert!(!prefix_ok("run.*"));
    }
}
