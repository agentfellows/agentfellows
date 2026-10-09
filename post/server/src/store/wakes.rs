//! Wakes (RFC 0003): each delivery joins its address's open wake or opens
//! one, due a window after its first delivery. The emitter marks due wakes
//! emitted, each once.

use super::Store;
use super::db::{Db, Row, params};
use crate::Error;
use crate::model::{Wake, now, time_from_now};

impl Store {
    /// Marks every wake that has come due as emitted, and returns them with
    /// their namespaces. One statement, so with several processes each wake
    /// goes to one of them.
    pub async fn emit_due_wakes(&self) -> Result<Vec<(String, Wake)>, Error> {
        self.with(|db| {
            let at = now();
            // A wake for a namespace with a wake URL is also queued to be
            // posted to it (RFC 0004).
            db.query(
                "UPDATE wakes SET emitted_at = ?1,
                     next_attempt_at = CASE WHEN EXISTS (SELECT 1 FROM hooks h
                         WHERE h.namespace = wakes.namespace AND h.wake_url IS NOT NULL) THEN ?1 END
                 WHERE emitted_at IS NULL AND due_at <= ?1
                 RETURNING id, address, deliveries, opened_at, emitted_at, namespace",
                params![at],
            )?
            .iter()
            .map(|r| Ok((r.text(5)?, wake(r)?)))
            .collect()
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
        self.with(move |db| {
            db.query(
                "SELECT id, address, deliveries, opened_at, emitted_at FROM wakes
                 WHERE namespace = ?1 AND emitted_at IS NOT NULL AND id > ?2
                   AND (CAST(?4 AS TEXT) IS NULL OR address = ?4)
                 ORDER BY id LIMIT ?3",
                params![ns, after, limit, address],
            )?
            .iter()
            .map(wake)
            .collect()
        })
        .await
    }
}

/// A wake from a row that starts `id, address, deliveries, opened_at,
/// emitted_at`.
pub(super) fn wake(r: &Row) -> Result<Wake, Error> {
    Ok(Wake {
        id: r.int(0)?,
        address: r.text(1)?,
        deliveries: r.int(2)?,
        opened_at: r.text(3)?,
        emitted_at: r.text(4)?,
    })
}

/// Counts a delivery into its address's open wake, or opens one due
/// `window_ms` from now: one upsert on the unique open wake, so two
/// processes cannot open two. Called in the transaction that writes the
/// delivery.
pub(super) fn join_wake(db: &mut Db, ns: &str, address: &str, window_ms: i64) -> Result<(), Error> {
    db.execute(
        "INSERT INTO wakes (namespace, address, opened_at, due_at, deliveries)
         VALUES (?1, ?2, ?3, ?4, 1)
         ON CONFLICT (namespace, address) WHERE emitted_at IS NULL
         DO UPDATE SET deliveries = wakes.deliveries + 1",
        params![ns, address, now(), time_from_now(window_ms)],
    )?;
    Ok(())
}
