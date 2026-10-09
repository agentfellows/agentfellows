//! Durable state (ADR 0005). Every query is scoped to one namespace.
//!
//! M1 has the SQLite store only. SQLite's API blocks, so each call runs on
//! tokio's blocking threads (`spawn_blocking`), one at a time through a
//! mutex: SQLite has one writer anyway, and this keeps every send a single
//! serial transaction.
//!
//! The store is split by topic: `schema` (the tables and migrating them),
//! `addresses`, `channels`, `messages` (send, read, acknowledge), `limits`
//! (RFC 0003) and `wakes`. Each adds methods
//! to the one `Store` type.

mod addresses;
mod channels;
mod hooks;
mod limits;
mod messages;
mod schema;
mod wakes;

use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::Error;
use crate::model::{Caller, now};

/// The namespace `init` creates.
pub const DEFAULT_NAMESPACE: &str = "default";

pub use hooks::Outgoing;

/// The store. Cloning is cheap: clones share one connection.
#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

impl Store {
    /// Opens (or creates) the database file and brings its schema up to date.
    pub fn open(path: &Path) -> Result<Store, Error> {
        let mut conn = Connection::open(path)?;
        // WAL lets reads proceed beside a write. synchronous = FULL makes a
        // commit wait for the disk, so a send that returned survives even the
        // machine losing power, not only the process dying.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        schema::migrate(&mut conn)?;
        Ok(Store {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Runs `f` with the connection on a blocking thread.
    async fn with<T, F>(&self, f: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, Error> + Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            // A panic while holding the lock poisons it; the connection is
            // still sound, so carry on with it.
            let mut conn = conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            f(&mut conn)
        })
        .await
        .map_err(|e| Error::Store(format!("store task: {e}")))?
    }

    /// Creates a namespace if it does not exist.
    pub async fn create_namespace(&self, namespace: &str) -> Result<(), Error> {
        let namespace = namespace.to_string();
        self.with(move |c| {
            c.execute(
                "INSERT INTO namespaces (id, created_at) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
                params![namespace, now()],
            )?;
            Ok(())
        })
        .await
    }

    /// Makes a key for a namespace and returns it. Only its hash is kept, so
    /// this is the one time it can be seen.
    pub async fn create_key(&self, namespace: &str, name: &str) -> Result<String, Error> {
        let key = new_key()?;
        let (namespace, name, hash) = (namespace.to_string(), name.to_string(), hash(&key));
        self.with(move |c| {
            c.execute(
                "INSERT INTO api_keys (hash, namespace, name, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![hash, namespace, name, now()],
            )?;
            Ok(())
        })
        .await?;
        Ok(key)
    }

    /// Makes a key good for one address only (RFC 0004), and returns it.
    pub async fn create_address_key(
        &self,
        namespace: &str,
        address: &str,
        name: &str,
    ) -> Result<String, Error> {
        let key = new_key()?;
        let (namespace, address, name, hash) = (
            namespace.to_string(),
            address.to_string(),
            name.to_string(),
            hash(&key),
        );
        self.with(move |c| {
            addresses::known_address(c, &namespace, &address)?;
            c.execute(
                "INSERT INTO api_keys (hash, namespace, name, created_at, address) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![hash, namespace, name, now(), address],
            )?;
            Ok(())
        })
        .await?;
        Ok(key)
    }

    /// Who a key is, if it is a valid key: its namespace, and its address if
    /// it is good for one address only.
    pub async fn caller_for(&self, key: &str) -> Result<Option<Caller>, Error> {
        let hash = hash(key);
        self.with(move |c| {
            Ok(c.query_row(
                "SELECT namespace, address FROM api_keys WHERE hash = ?1 AND revoked_at IS NULL",
                params![hash],
                |r| {
                    Ok(Caller {
                        namespace: r.get(0)?,
                        address: r.get(1)?,
                    })
                },
            )
            .optional()?)
        })
        .await
    }
}

/// A new key: `ap_` and 32 random bytes in hex.
fn new_key() -> Result<String, Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::Store(format!("random: {e}")))?;
    Ok(format!("ap_{}", hex(&bytes)))
}

fn hash(key: &str) -> String {
    hex(&Sha256::digest(key.as_bytes()))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
