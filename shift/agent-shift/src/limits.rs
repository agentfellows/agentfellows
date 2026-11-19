//! Keyed limits and admission (RFC 0003).
//!
//! A limit is a key and a number of places: at most that many shifts run
//! at once among those that fall under the key. Every shift falls under
//! its agent's key, `agent:<agent>`, and under the keys its lane was given
//! ([`crate::Wake::limits`]). A due lane starts only when each of its keys
//! has a free place; otherwise it waits, its record naming the limit, and
//! lanes after it that fit start instead.

use std::collections::HashMap;

use tokio_postgres::Transaction;

use crate::Error;
use crate::runtime::{Config, Runtime};
use crate::shift::{Executor, Gate};

/// The key every shift of an agent falls under.
pub fn agent_key(agent: &str) -> String {
    format!("agent:{agent}")
}

/// A limit, with how many shifts hold a place in it now.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyedLimit {
    pub key: String,
    pub places: i32,
    pub running: i64,
}

/// The lane admission chose, and the keys its shift holds a place in.
pub(crate) struct Admitted {
    pub agent: String,
    pub lane: String,
    pub limits: Vec<String>,
}

/// How many due lanes one claim looks at past those that do not fit. A
/// lane further down waits for the next claim.
const SCAN: i64 = 200;

/// Picks the lane to start, inside the claim's transaction and under its
/// lock: the most urgent due lane, then the one due longest, of an agent not
/// paused, with no shift on it, whose every limit has a free place. Lanes
/// passed over for a full limit are marked with it. Locks the chosen lane's
/// row; a lane a wake is still writing is skipped until it commits.
pub(crate) async fn admit(
    tx: &Transaction<'_>,
    config: &Config,
) -> Result<Option<Admitted>, Error> {
    let places: HashMap<String, i32> = tx
        .query("SELECT key, places FROM agent_shift.limits", &[])
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let running: HashMap<String, i64> = tx
        .query(
            "SELECT k, count(*) FROM agent_shift.shifts, unnest(limits) AS k
             WHERE status = 'running' GROUP BY k",
            &[],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let due = tx
        .query(
            "SELECT l.agent, l.lane, l.limits, l.waiting_for FROM agent_shift.lanes l
             JOIN agent_shift.agents a ON a.id = l.agent
             WHERE l.due_at <= clock_timestamp() AND NOT a.paused
               AND NOT EXISTS (SELECT 1 FROM agent_shift.shifts s
                               WHERE s.agent = l.agent AND s.lane = l.lane AND s.status = 'running')
             ORDER BY l.priority DESC, l.due_at LIMIT $1",
            &[&SCAN],
        )
        .await?;
    for row in &due {
        let (agent, lane): (String, String) = (row.get(0), row.get(1));
        let mut keys = vec![agent_key(&agent)];
        for k in row.get::<_, Vec<String>>(2) {
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
        let full = keys.iter().find_map(|k| {
            let allowed = places
                .get(k)
                .copied()
                .map(i64::from)
                .or_else(|| (k == &keys[0]).then_some(config.agent_places).flatten())?;
            let now = running.get(k).copied().unwrap_or(0);
            (now >= allowed).then(|| format!("{k} {now} of {allowed}"))
        });
        let was: Option<String> = row.get(3);
        if let Some(why) = full {
            if was.as_deref() != Some(why.as_str()) {
                mark(tx, &agent, &lane, Some(&why)).await?;
            }
            continue;
        }
        // Taken only if no wake holds the lane's row: a lane being woken is
        // left for the next claim, as before limits.
        let locked = tx
            .query_opt(
                "SELECT 1 FROM agent_shift.lanes WHERE agent = $1 AND lane = $2 AND due_at IS NOT NULL
                 FOR UPDATE SKIP LOCKED",
                &[&agent, &lane],
            )
            .await?;
        if locked.is_some() {
            return Ok(Some(Admitted {
                agent,
                lane,
                limits: keys,
            }));
        }
    }
    Ok(None)
}

/// Records why a due lane waits, unless a wake holds its row: the next claim
/// writes it then.
async fn mark(
    tx: &Transaction<'_>,
    agent: &str,
    lane: &str,
    why: Option<&str>,
) -> Result<(), Error> {
    tx.execute(
        "UPDATE agent_shift.lanes SET waiting_for = $3
         WHERE (agent, lane) IN (SELECT agent, lane FROM agent_shift.lanes
                                 WHERE agent = $1 AND lane = $2 FOR UPDATE SKIP LOCKED)",
        &[&agent, &lane, &why],
    )
    .await?;
    Ok(())
}

impl<G: Gate, E: Executor> Runtime<G, E> {
    /// Sets a limit: at most `places` shifts at once among those that fall
    /// under `key`. Takes effect at the next claim; shifts already running
    /// carry on. An agent's own key, `agent:<agent>`, overrides
    /// [`Config::agent_places`] for that agent.
    pub async fn set_limit(&self, key: &str, places: i32) -> Result<(), Error> {
        if key.is_empty() {
            return Err(Error::Invalid("a limit needs a key".into()));
        }
        if places < 1 {
            return Err(Error::Invalid("a limit has at least 1 place".into()));
        }
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        tx.execute(
            "INSERT INTO agent_shift.limits (key, places) VALUES ($1, $2)
             ON CONFLICT (key) DO UPDATE SET places = excluded.places, updated_at = now()",
            &[&key, &places],
        )
        .await?;
        // A limit raised may let a waiting lane start now.
        tx.execute("SELECT pg_notify('agent_shift', $1)", &[&key])
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Removes a limit; its key no longer holds anything back. Returns
    /// whether there was one.
    pub async fn remove_limit(&self, key: &str) -> Result<bool, Error> {
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        let n = tx
            .execute("DELETE FROM agent_shift.limits WHERE key = $1", &[&key])
            .await?;
        tx.execute("SELECT pg_notify('agent_shift', $1)", &[&key])
            .await?;
        tx.commit().await?;
        Ok(n == 1)
    }

    /// Every limit set, by key, with how many shifts hold a place in each.
    pub async fn limits(&self) -> Result<Vec<KeyedLimit>, Error> {
        let conn = self.inner.pool.get().await?;
        let rows = conn
            .query(
                "SELECT l.key, l.places,
                     (SELECT count(*) FROM agent_shift.shifts s
                      WHERE s.status = 'running' AND l.key = ANY(s.limits))
                 FROM agent_shift.limits l ORDER BY l.key",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| KeyedLimit {
                key: r.get(0),
                places: r.get(1),
                running: r.get(2),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::agent_key;

    #[test]
    fn an_agents_key_names_it() {
        assert_eq!(agent_key("support-1"), "agent:support-1");
    }
}
