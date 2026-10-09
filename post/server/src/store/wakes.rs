//! Wakes (RFC 0003): each delivery joins its address's open wake or opens
//! one, due a window after its first delivery. The emitter marks due wakes
//! emitted, each once.

use rusqlite::{Connection, params};

use super::Store;
use crate::Error;
use crate::model::{Wake, now, time_from_now};

impl Store {
    /// Marks every wake that has come due as emitted, and returns them.
    pub async fn emit_due_wakes(&self) -> Result<Vec<(String, Wake)>, Error> {
        self.with(|c| {
            let at = now();
            let mut stmt = c.prepare(
                // A wake for a namespace with a wake URL is also queued to be
                // posted to it (RFC 0004).
                "UPDATE wakes SET emitted_at = ?1,
                     next_attempt_at = CASE WHEN EXISTS (SELECT 1 FROM hooks h
                         WHERE h.namespace = wakes.namespace AND h.wake_url IS NOT NULL) THEN ?1 END
                 WHERE emitted_at IS NULL AND due_at <= ?1
                 RETURNING id, namespace, address, deliveries, opened_at, emitted_at",
            )?;
            let rows = stmt.query_map(params![at], |r| {
                Ok((
                    r.get::<_, String>(1)?,
                    Wake {
                        id: r.get(0)?,
                        address: r.get(2)?,
                        deliveries: r.get(3)?,
                        opened_at: r.get(4)?,
                        emitted_at: r.get(5)?,
                    },
                ))
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await
    }

    /// Emitted wakes with an id above `after`, oldest first; only one
    /// address's, if `address` is given.
    pub async fn wakes(
        &self,
        ns: &str,
        address: Option<&str>,
        after: i64,
        limit: i64,
    ) -> Result<Vec<Wake>, Error> {
        let (ns, address) = (ns.to_string(), address.map(str::to_string));
        self.with(move |c| {
            let mut stmt = c.prepare(
                "SELECT id, address, deliveries, opened_at, emitted_at FROM wakes
                 WHERE namespace = ?1 AND emitted_at IS NOT NULL AND id > ?2
                   AND (?4 IS NULL OR address = ?4)
                 ORDER BY id LIMIT ?3",
            )?;
            let rows = stmt.query_map(params![ns, after, limit, address], |r| {
                Ok(Wake {
                    id: r.get(0)?,
                    address: r.get(1)?,
                    deliveries: r.get(2)?,
                    opened_at: r.get(3)?,
                    emitted_at: r.get(4)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await
    }
}

/// Counts a delivery into its address's open wake, or opens one due
/// `window_ms` from now. Called in the transaction that writes the delivery.
pub(super) fn join_wake(
    c: &Connection,
    ns: &str,
    address: &str,
    window_ms: i64,
) -> Result<(), Error> {
    let joined = c.execute(
        "UPDATE wakes SET deliveries = deliveries + 1
         WHERE namespace = ?1 AND address = ?2 AND emitted_at IS NULL",
        params![ns, address],
    )?;
    if joined == 0 {
        c.execute(
            "INSERT INTO wakes (namespace, address, opened_at, due_at, deliveries)
             VALUES (?1, ?2, ?3, ?4, 1)",
            params![ns, address, now(), time_from_now(window_ms)],
        )?;
    }
    Ok(())
}
