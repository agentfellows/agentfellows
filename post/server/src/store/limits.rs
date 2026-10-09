//! Limits (RFC 0003): a namespace's settings, the hop count, and the rate
//! limits a send is checked against inside its transaction.

use rusqlite::{Connection, OptionalExtension, params};

use super::Store;
use crate::Error;
use crate::model::{Limits, LimitsUpdate, millis_until, time_from_now};

/// The window the rate limits count over.
const WINDOW_MS: i64 = 60_000;

impl Store {
    pub async fn limits(&self, ns: &str) -> Result<Limits, Error> {
        let ns = ns.to_string();
        self.with(move |c| load(c, &ns)).await
    }

    /// Changes some of a namespace's limits and returns all of them.
    pub async fn set_limits(&self, ns: &str, update: LimitsUpdate) -> Result<Limits, Error> {
        let ns = ns.to_string();
        self.with(move |c| {
            let limits = load(c, &ns)?.with(&update)?;
            c.execute(
                "INSERT INTO limits (namespace, hop_limit, sender_per_minute, pair_per_minute,
                     thread_per_minute, wake_window_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (namespace) DO UPDATE SET hop_limit = excluded.hop_limit,
                     sender_per_minute = excluded.sender_per_minute, pair_per_minute = excluded.pair_per_minute,
                     thread_per_minute = excluded.thread_per_minute, wake_window_ms = excluded.wake_window_ms",
                params![
                    ns,
                    limits.hop_limit,
                    limits.sender_per_minute,
                    limits.pair_per_minute,
                    limits.thread_per_minute,
                    limits.wake_window_ms
                ],
            )?;
            Ok(limits)
        })
        .await
    }
}

/// A namespace's limits: its own row, or the defaults if it has none.
pub(super) fn load(c: &Connection, ns: &str) -> Result<Limits, Error> {
    let row = c
        .query_row(
            "SELECT hop_limit, sender_per_minute, pair_per_minute, thread_per_minute, wake_window_ms
             FROM limits WHERE namespace = ?1",
            params![ns],
            |r| {
                Ok(Limits {
                    hop_limit: r.get(0)?,
                    sender_per_minute: r.get(1)?,
                    pair_per_minute: r.get(2)?,
                    thread_per_minute: r.get(3)?,
                    wake_window_ms: r.get(4)?,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_default())
}

/// The highest hop count in a thread so far, if it has any messages.
pub(super) fn thread_hops(c: &Connection, ns: &str, thread: &str) -> Result<Option<i64>, Error> {
    Ok(c.query_row(
        "SELECT max(hops) FROM messages WHERE namespace = ?1 AND thread = ?2",
        params![ns, thread],
        |r| r.get(0),
    )?)
}

/// Refuses a send that would be over a rate limit (RFC 0003): sender, then
/// pair, then thread, each over the last 60 seconds.
pub(super) fn check_rates(
    c: &Connection,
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
        let mut args: Vec<&dyn rusqlite::ToSql> = vec![&ns];
        for v in &values {
            args.push(v);
        }
        args.push(&since);
        let (count, oldest): (i64, Option<String>) =
            c.query_row(&sql, args.as_slice(), |r| Ok((r.get(0)?, r.get(1)?)))?;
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
