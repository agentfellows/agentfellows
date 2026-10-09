//! Limits (RFC 0003): a namespace's settings, the hop count, and the rate
//! limits a send is checked against inside its transaction.

use super::Store;
use super::db::{Db, Param, params};
use crate::Error;
use crate::model::{Limits, LimitsUpdate, Usage, millis_until, time_from_now};

/// The window the rate limits count over.
const WINDOW_MS: i64 = 60_000;

impl Store {
    pub async fn limits(&self, ns: &str) -> Result<Limits, Error> {
        let ns = ns.to_string();
        self.with(move |db| load(db, &ns)).await
    }

    /// Changes some of a namespace's limits and returns all of them.
    pub async fn set_limits(&self, ns: &str, update: LimitsUpdate) -> Result<Limits, Error> {
        let ns = ns.to_string();
        self.with(move |db| {
            let limits = load(db, &ns)?.with(&update)?;
            db.execute(
                "INSERT INTO limits (namespace, hop_limit, sender_per_minute, pair_per_minute,
                     thread_per_minute, wake_window_ms, room_per_minute, mentions_per_post)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (namespace) DO UPDATE SET hop_limit = excluded.hop_limit,
                     sender_per_minute = excluded.sender_per_minute, pair_per_minute = excluded.pair_per_minute,
                     thread_per_minute = excluded.thread_per_minute, wake_window_ms = excluded.wake_window_ms,
                     room_per_minute = excluded.room_per_minute, mentions_per_post = excluded.mentions_per_post",
                params![
                    ns,
                    limits.hop_limit,
                    limits.sender_per_minute,
                    limits.pair_per_minute,
                    limits.thread_per_minute,
                    limits.wake_window_ms,
                    limits.room_per_minute,
                    limits.mentions_per_post
                ],
            )?;
            Ok(limits)
        })
        .await
    }
}

/// A namespace's limits: its own row, or the defaults if it has none.
pub(super) fn load(db: &mut Db, ns: &str) -> Result<Limits, Error> {
    let row = db.query_opt(
        "SELECT hop_limit, sender_per_minute, pair_per_minute, thread_per_minute, wake_window_ms,
             room_per_minute, mentions_per_post
         FROM limits WHERE namespace = ?1",
        params![ns],
    )?;
    let Some(r) = row else {
        return Ok(Limits::default());
    };
    Ok(Limits {
        hop_limit: r.int(0)?,
        sender_per_minute: r.int(1)?,
        pair_per_minute: r.int(2)?,
        thread_per_minute: r.int(3)?,
        wake_window_ms: r.int(4)?,
        room_per_minute: r.int(5)?,
        mentions_per_post: r.int(6)?,
    })
}

/// The highest hop count in a thread so far, if it has any messages.
pub(super) fn thread_hops(db: &mut Db, ns: &str, thread: &str) -> Result<Option<i64>, Error> {
    db.query_one(
        "SELECT max(hops) FROM messages WHERE namespace = ?1 AND thread = ?2",
        params![ns, thread],
    )?
    .opt_int(0)
}

/// Refuses a room post that would be over the room's rate (RFC 0008).
pub(super) fn check_room_rate(
    db: &mut Db,
    ns: &str,
    limits: &Limits,
    room: &str,
) -> Result<(), Error> {
    let since = time_from_now(-WINDOW_MS);
    let row = db.query_one(
        "SELECT count(*), min(accepted_at) FROM messages
         WHERE namespace = ?1 AND room = ?2 AND accepted_at > ?3",
        params![ns, room, since],
    )?;
    let (count, oldest) = (row.int(0)?, row.opt_text(1)?);
    if count >= limits.room_per_minute {
        let free_in_ms = oldest
            .map(|t| millis_until(&t) + WINDOW_MS)
            .unwrap_or(WINDOW_MS);
        return Err(Error::RateLimited {
            message: format!(
                "{} posts a minute in this room is the limit",
                limits.room_per_minute
            ),
            retry_after: (free_in_ms.max(0) as u64).div_ceil(1000).max(1),
        });
    }
    Ok(())
}

/// Refuses a send that would be over a rate limit (RFC 0003): sender, then
/// pair, then thread, each over the last 60 seconds.
pub(super) fn check_rates(
    db: &mut Db,
    ns: &str,
    limits: &Limits,
    sender: &str,
    recipient: &str,
    thread: &str,
) -> Result<(), Error> {
    let since = time_from_now(-WINDOW_MS);
    let checks = [
        (
            "this sender",
            "sender = ?2",
            vec![sender],
            limits.sender_per_minute,
        ),
        (
            "this sender to this recipient",
            "sender = ?2 AND recipient = ?3",
            vec![sender, recipient],
            limits.pair_per_minute,
        ),
        (
            "this thread",
            "thread = ?2",
            vec![thread],
            limits.thread_per_minute,
        ),
    ];
    for (what, filter, values, limit) in checks {
        // ?1 is the namespace and the last parameter the window's start; the
        // filter's own values sit between them.
        let since_param = values.len() + 2;
        let sql = format!(
            "SELECT count(*), min(accepted_at) FROM messages
             WHERE namespace = ?1 AND {filter} AND accepted_at > ?{since_param}"
        );
        let mut args: Vec<Param> = vec![ns.into()];
        args.extend(values.into_iter().map(Param::from));
        args.push(since.as_str().into());
        let row = db.query_one(&sql, &args)?;
        let (count, oldest) = (row.int(0)?, row.opt_text(1)?);
        if count >= limit {
            // A slot frees when the oldest counted message leaves the window.
            let free_in_ms = oldest
                .map(|t| millis_until(&t) + WINDOW_MS)
                .unwrap_or(WINDOW_MS);
            let retry_after = (free_in_ms.max(0) as u64).div_ceil(1000).max(1);
            return Err(Error::RateLimited {
                message: format!("{limit} messages a minute from {what} is the limit"),
                retry_after,
            });
        }
    }
    Ok(())
}

impl Store {
    /// What a namespace has used (ADR 0006): messages accepted, deliveries
    /// made, and wakes emitted, in all and since `since` (a time the API
    /// wrote), counted from the records themselves.
    pub async fn usage(&self, ns: &str, since: Option<&str>) -> Result<Usage, Error> {
        let (ns, since) = (ns.to_string(), since.unwrap_or("").to_string());
        self.with(move |db| {
            let row = db.query_one(
                "SELECT
                     (SELECT count(*) FROM messages WHERE namespace = ?1 AND accepted_at >= ?2),
                     (SELECT count(*) FROM deliveries WHERE namespace = ?1 AND delivered_at >= ?2),
                     (SELECT count(*) FROM wakes WHERE namespace = ?1 AND emitted_at IS NOT NULL AND emitted_at >= ?2)",
                params![ns, since],
            )?;
            Ok(Usage {
                messages: row.int(0)?,
                deliveries: row.int(1)?,
                wakes: row.int(2)?,
            })
        })
        .await
    }
}
