//! A tamper-evident record of who did what. Each company has one
//! append-only hash chain: every event's hash covers the previous event's
//! hash and the event's own fields, so changing or removing a past event
//! breaks every hash after it.
//!
//! The events live in the application's table `audit_events`, whose
//! definition is in the README; the application's migrations create it.
//! The canonical encoding below is byte for byte the one an earlier Go
//! implementation wrote, so its chains verify here and continue here (see
//! `gojson`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_postgres::{GenericClient, Transaction};

use crate::{Error, gojson};

/// Who did something. `kind` is "human", "agent" or "system", or another
/// kind the application uses, such as "operator".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Actor {
    pub kind: String,
    pub id: String,
}

impl Actor {
    /// The application's human owner.
    pub fn owner() -> Actor {
        Actor {
            kind: "human".into(),
            id: "owner".into(),
        }
    }
}

/// What a caller records.
pub struct Entry {
    pub actor: Actor,
    /// noun.verb in the past tense, such as `agent.created`.
    pub action: String,
    pub target_kind: String,
    pub target_id: String,
    /// The entry's JSON text, from [`data`]. Empty records `{}`.
    pub data: String,
}

/// An entry's data as JSON text, written as Go's `json.Marshal` writes it:
/// a struct's fields in their declared order, a map's keys sorted, HTML
/// characters escaped, floats without a needless `.0`.
pub fn data<T: Serialize>(value: &T) -> String {
    let text = serde_json::to_string(value).expect("data that serialises");
    gojson::compact(&gojson::floats(&text))
}

/// A recorded entry with its place in the chain.
#[derive(Clone, Debug)]
pub struct Event {
    pub company_id: String,
    pub seq: i64,
    pub occurred_at: DateTime<Utc>,
    pub actor: Actor,
    pub action: String,
    pub target_kind: String,
    pub target_id: String,
    /// The stored JSON text, exactly as recorded.
    pub data: String,
    pub prev_hash: Vec<u8>,
    pub hash: Vec<u8>,
}

impl Event {
    /// The event's hash as hex, for display.
    pub fn hash_hex(&self) -> String {
        hex(&self.hash)
    }
}

/// What a company's first event chains from.
const GENESIS: [u8; 32] = [0; 32];

/// Part of every hashed encoding, so the encoding can change later without
/// old chains becoming unverifiable.
const CANONICAL_VERSION: i32 = 1;

/// The canonical encoding of an event: a JSON object with its fields in a
/// fixed order, written as Go writes it. `data` is the stored text, compacted.
pub fn canonical(e: &Event) -> String {
    format!(
        "{{\"v\":{CANONICAL_VERSION},\"company_id\":{},\"seq\":{},\"occurred_at\":{},\"actor_kind\":{},\"actor_id\":{},\"action\":{},\"target_kind\":{},\"target_id\":{},\"data\":{}}}",
        gojson::string(&e.company_id),
        e.seq,
        gojson::string(&gojson::time(&e.occurred_at)),
        gojson::string(&e.actor.kind),
        gojson::string(&e.actor.id),
        gojson::string(&e.action),
        gojson::string(&e.target_kind),
        gojson::string(&e.target_id),
        gojson::compact(&e.data),
    )
}

/// Records one entry in the chain through `tx`, for the many changes that
/// say who did what to which thing, with `data` as their detail.
pub async fn record(
    tx: &Transaction<'_>,
    project_id: &str,
    actor: &Actor,
    action: &str,
    kind: &str,
    id: &str,
    data: serde_json::Value,
) -> Result<(), Error> {
    append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: action.into(),
            target_kind: kind.into(),
            target_id: id.into(),
            data: self::data(&data),
        },
    )
    .await?;
    Ok(())
}

/// SHA-256 over the previous hash and the event's canonical encoding.
pub fn compute_hash(prev: &[u8], e: &Event) -> Vec<u8> {
    let mut h = Sha256::new();
    h.update(prev);
    h.update(canonical(e).as_bytes());
    h.finalize().to_vec()
}

/// Lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Records an entry in the company's chain through `tx`, so it commits or
/// rolls back with the change it describes. Appends for one company are
/// serialised by a transaction-level lock, which is why this takes a
/// `Transaction` and not any client: on a bare connection the lock would be
/// released after its own statement, and two appends could take one `seq`.
pub async fn append(tx: &Transaction<'_>, company_id: &str, entry: Entry) -> Result<Event, Error> {
    let data = if entry.data.is_empty() {
        "{}".to_string()
    } else {
        entry.data
    };
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('audit:' || $1::text))",
        &[&company_id],
    )
    .await?;
    let last = tx
        .query_opt(
            "SELECT seq, hash FROM audit_events WHERE company_id = $1::text::uuid ORDER BY seq DESC LIMIT 1",
            &[&company_id],
        )
        .await?;
    let (seq, prev_hash) = match last {
        Some(row) => (row.get::<_, i64>(0) + 1, row.get::<_, Vec<u8>>(1)),
        None => (1, GENESIS.to_vec()),
    };
    // Microseconds: what Postgres keeps, so the hash matches what is stored.
    let now = Utc::now();
    let occurred_at =
        DateTime::from_timestamp_micros(now.timestamp_micros()).expect("a time in range");
    let mut event = Event {
        company_id: company_id.to_string(),
        seq,
        occurred_at,
        actor: entry.actor,
        action: entry.action,
        target_kind: entry.target_kind,
        target_id: entry.target_id,
        data,
        prev_hash,
        hash: Vec::new(),
    };
    event.hash = compute_hash(&event.prev_hash, &event);
    tx.execute(
        "INSERT INTO audit_events
             (company_id, seq, occurred_at, actor_kind, actor_id, action, target_kind, target_id, data, prev_hash, hash)
         VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        &[
            &event.company_id,
            &event.seq,
            &event.occurred_at,
            &event.actor.kind,
            &event.actor.id,
            &event.action,
            &event.target_kind,
            &event.target_id,
            &event.data,
            &event.prev_hash,
            &event.hash,
        ],
    )
    .await?;
    Ok(event)
}

const COLUMNS: &str = "company_id::text, seq, occurred_at, actor_kind, actor_id, action, target_kind, target_id, data, prev_hash, hash";

fn scan(row: &tokio_postgres::Row) -> Event {
    Event {
        company_id: row.get(0),
        seq: row.get(1),
        occurred_at: row.get(2),
        actor: Actor {
            kind: row.get(3),
            id: row.get(4),
        },
        action: row.get(5),
        target_kind: row.get(6),
        target_id: row.get(7),
        data: row.get(8),
        prev_hash: row.get(9),
        hash: row.get(10),
    }
}

/// A company's events newest first: up to `limit` events with seq below
/// `before`, or the newest when `before` is 0.
pub async fn list<C: GenericClient>(
    c: &C,
    company_id: &str,
    before: i64,
    limit: i64,
) -> Result<Vec<Event>, Error> {
    let before = if before <= 0 { i64::MAX } else { before };
    let rows = c
        .query(
            &format!(
                "SELECT {COLUMNS} FROM audit_events WHERE company_id = $1::text::uuid AND seq < $2
                 ORDER BY seq DESC LIMIT $3"
            ),
            &[&company_id, &before, &limit],
        )
        .await?;
    Ok(rows.iter().map(scan).collect())
}

/// A company's events oldest first: up to `limit` events with seq above
/// `after`, for a reader that follows the log, such as an application's
/// event webhook.
pub async fn after<C: GenericClient>(
    c: &C,
    company_id: &str,
    after: i64,
    limit: i64,
) -> Result<Vec<Event>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {COLUMNS} FROM audit_events WHERE company_id = $1::text::uuid AND seq > $2
                 ORDER BY seq LIMIT $3"
            ),
            &[&company_id, &after, &limit],
        )
        .await?;
    Ok(rows.iter().map(scan).collect())
}

/// What a search narrows the log to. Every part is optional; all given
/// must hold.
#[derive(Clone, Debug, Default)]
pub struct Filter {
    /// Each group must match: any of its words, case ignored, in the
    /// action, who acted, what was acted on, or the event's data. A group
    /// holds a word and, say, the ids of the agents it names.
    pub words: Vec<Vec<String>>,
    /// The parts of the action before its dot, such as `work` or
    /// `memory`: an event in any of them. None given, any area.
    pub areas: Vec<String>,
    /// Who acted: an actor's `kind`.
    pub actor_kind: Option<String>,
    /// Only events at or after this moment.
    pub since: Option<DateTime<Utc>>,
    /// Only events before this moment: with `since`, one day or any span.
    pub until: Option<DateTime<Utc>>,
    /// Leaves out the routine: an application's own calls of a
    /// connection's actions and the key uses they cause (see [`ROUTINE`]).
    pub hide_routine: bool,
}

/// What makes an event routine, as SQL over `audit_events`: a call an
/// application makes with its API key (`connector.called` by a `key`) and
/// the broker's record of the key it used (`secret.used` whose holder is a
/// key). An application polling a connection writes these by the
/// thousand; what agents and people do is never among them.
pub const ROUTINE: &str = "((action = 'connector.called' AND actor_kind = 'key')
     OR (action = 'secret.used' AND (data::jsonb ->> 'holder') LIKE 'key:%'))";

/// Like [`list`], narrowed by `filter`.
pub async fn search<C: GenericClient>(
    c: &C,
    company_id: &str,
    before: i64,
    limit: i64,
    filter: &Filter,
) -> Result<Vec<Event>, Error> {
    let before = if before <= 0 { i64::MAX } else { before };
    // Each group of words is one array: the event matches when its text is
    // like any pattern in each array. `unnest` over a two-level array is
    // awkward in Postgres, so the groups are joined as JSON and read back.
    let groups: Vec<Vec<String>> = filter
        .words
        .iter()
        .map(|g| g.iter().map(|w| format!("%{}%", like_escape(w))).collect())
        .collect();
    let groups = serde_json::to_string(&groups).unwrap_or_else(|_| "[]".into());
    let rows = c
        .query(
            &format!(
                "SELECT {COLUMNS} FROM audit_events e
                 WHERE company_id = $1::text::uuid AND seq < $2
                   AND (cardinality($4::text[]) = 0 OR split_part(action, '.', 1) = ANY($4))
                   AND ($5::text IS NULL OR actor_kind = $5)
                   AND ($6::timestamptz IS NULL OR occurred_at >= $6)
                   AND ($9::timestamptz IS NULL OR occurred_at < $9)
                   AND (NOT $8 OR NOT {ROUTINE})
                   AND NOT EXISTS (
                       SELECT 1 FROM jsonb_array_elements($7::text::jsonb) AS g(patterns)
                       WHERE NOT EXISTS (
                           SELECT 1 FROM jsonb_array_elements_text(g.patterns) AS p(pattern)
                           WHERE concat_ws(' ', e.action, e.actor_kind || ':' || e.actor_id,
                                           e.target_kind, e.target_id, e.data) ILIKE p.pattern))
                 ORDER BY seq DESC LIMIT $3"
            ),
            &[
                &company_id,
                &before,
                &limit,
                &filter.areas,
                &filter.actor_kind,
                &filter.since,
                &groups,
                &filter.hide_routine,
                &filter.until,
            ],
        )
        .await?;
    Ok(rows.iter().map(scan).collect())
}

/// `text` for a LIKE pattern: its own % and _ match only themselves.
pub(crate) fn like_escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// The areas of a company's actions, with how many events each has, for
/// a search's choice of area.
pub async fn areas<C: GenericClient>(c: &C, company_id: &str) -> Result<Vec<(String, i64)>, Error> {
    Ok(area_counts(c, company_id, None)
        .await?
        .into_iter()
        .map(|a| (a.area, a.events))
        .collect())
}

/// How many events one area has, and how many of them are routine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AreaCount {
    pub area: String,
    pub events: i64,
    pub routine: i64,
}

/// The areas of a company's actions since `since` (all time when none),
/// each with its events and how many are routine (see [`ROUTINE`]), the
/// busiest first.
pub async fn area_counts<C: GenericClient>(
    c: &C,
    company_id: &str,
    since: Option<DateTime<Utc>>,
) -> Result<Vec<AreaCount>, Error> {
    area_counts_between(c, company_id, since, None).await
}

/// The same, counting only events from `since` until before `until`.
pub async fn area_counts_between<C: GenericClient>(
    c: &C,
    company_id: &str,
    since: Option<DateTime<Utc>>,
    until: Option<DateTime<Utc>>,
) -> Result<Vec<AreaCount>, Error> {
    Ok(c.query(
        &format!(
            "SELECT split_part(action, '.', 1), count(*), count(*) FILTER (WHERE {ROUTINE})
             FROM audit_events
             WHERE company_id = $1::text::uuid
               AND ($2::timestamptz IS NULL OR occurred_at >= $2)
               AND ($3::timestamptz IS NULL OR occurred_at < $3)
             GROUP BY 1 ORDER BY 2 DESC, 1"
        ),
        &[&company_id, &since, &until],
    )
    .await?
    .iter()
    .map(|r| AreaCount {
        area: r.get(0),
        events: r.get(1),
        routine: r.get(2),
    })
    .collect())
}

/// The result of checking a company's chain.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Verification {
    pub ok: bool,
    pub events: i64,
    /// The last event's hash, hex.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub head: String,
    /// The first event whose hash does not match, when `ok` is false.
    #[serde(skip_serializing_if = "is_zero")]
    pub broken_at: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// Recomputes a company's chain from its first event.
pub async fn verify<C: GenericClient>(c: &C, company_id: &str) -> Result<Verification, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {COLUMNS} FROM audit_events WHERE company_id = $1::text::uuid ORDER BY seq"
            ),
            &[&company_id],
        )
        .await?;
    let mut v = Verification {
        ok: true,
        ..Default::default()
    };
    let mut prev: Vec<u8> = GENESIS.to_vec();
    for row in &rows {
        let e = scan(row);
        v.events += 1;
        let broken = if e.seq != v.events {
            Some(format!(
                "expected event {}, found {}: an event is missing",
                v.events, e.seq
            ))
        } else if e.prev_hash != prev {
            Some("its previous-hash does not match the event before it".to_string())
        } else if compute_hash(&prev, &e) != e.hash {
            Some("its contents do not match its hash".to_string())
        } else {
            None
        };
        if let Some(reason) = broken {
            v.ok = false;
            v.broken_at = e.seq;
            v.reason = reason;
            return Ok(v);
        }
        prev = e.hash;
    }
    if v.events > 0 {
        v.head = hex(&prev);
    }
    Ok(v)
}
