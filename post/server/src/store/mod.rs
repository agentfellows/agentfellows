//! Durable state (ADR 0005). Every query is scoped to one namespace.
//!
//! The database is SQLite or Postgres (RFC 0006), behind `db::Db`, so each
//! query is written once. Each call runs on tokio's blocking threads
//! (`spawn_blocking`), one at a time per process through a mutex: SQLite has
//! one writer anyway, and this keeps every send a single serial
//! transaction. Several processes can share one Postgres database.
//!
//! The store is split by topic: `schema` (the tables and migrating them),
//! `addresses`, `channels`, `messages` (send, read, acknowledge), `limits`
//! (RFC 0003), `wakes`, `rooms` (RFC 0008) and `hooks` (RFC 0004). Each adds methods to the one `Store` type.

mod addresses;
mod channels;
pub(crate) mod db;
mod hooks;
mod limits;
mod messages;
mod rooms;
pub(crate) mod schema;
mod wakes;

use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};

use db::{Db, params};

use crate::Error;
use crate::model::{Caller, KeyInfo, now};

/// The namespace `init` creates.
pub const DEFAULT_NAMESPACE: &str = "default";

pub use hooks::Outgoing;
pub use rooms::PostQuery;

pub use schema::{OLDEST_READER, SCHEMA, SCHEMA_VERSION, grant_sql, migrate_in};

/// A Postgres URL whose connection uses agent-post's schema, for opening
/// the store inside an application's database after its migration has run
/// [`migrate_in`]: `postgres://.../app` becomes one whose search path is
/// `agent_post`, so the store's queries reach its tables alone.
pub fn in_schema(url: &str) -> String {
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}options=-c%20search_path%3D{SCHEMA}")
}

/// The store. Cloning is cheap: clones share one connection.
#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Db>>,
}

impl Store {
    /// Opens the database, a SQLite file's path or a `postgres://` URL, and
    /// brings its schema up to date.
    pub async fn open(location: &str) -> Result<Store, Error> {
        let location = location.to_string();
        let db = tokio::task::spawn_blocking(move || {
            let mut db = Db::open(&location)?;
            // In an application's database, in agent-post's own schema
            // (`in_schema`), the application migrates it (ADR 0001); this
            // only checks it may use it. Otherwise agent-post migrates its
            // own database, as a server on its own does.
            if db.is_postgres()
                && db
                    .query_one("SELECT current_schema()", &[])?
                    .opt_text(0)?
                    .as_deref()
                    == Some(schema::SCHEMA)
            {
                schema::check_library(&mut db)?;
            } else {
                schema::migrate(&mut db)?;
            }
            Ok::<Db, Error>(db)
        })
        .await
        .map_err(|e| Error::Store(format!("store task: {e}")))??;
        Ok(Store {
            conn: Arc::new(Mutex::new(db)),
        })
    }

    /// Runs `f` with the database on a blocking thread.
    async fn with<T, F>(&self, f: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce(&mut Db) -> Result<T, Error> + Send + 'static,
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
        self.with(move |db| {
            db.execute(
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
        self.with(move |db| {
            db.execute(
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
        self.with(move |db| {
            addresses::known_address(db, &namespace, &address)?;
            db.execute(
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
        self.with(move |db| {
            let row = db.query_opt(
                "SELECT namespace, address FROM api_keys WHERE hash = ?1 AND revoked_at IS NULL",
                params![hash],
            )?;
            row.map(|r| {
                Ok(Caller {
                    namespace: r.text(0)?,
                    address: r.opt_text(1)?,
                })
            })
            .transpose()
        })
        .await
    }
}

impl Store {
    /// Whether a namespace exists.
    pub async fn namespace_exists(&self, namespace: &str) -> Result<bool, Error> {
        let namespace = namespace.to_string();
        self.with(move |db| {
            db.query_one(
                "SELECT EXISTS (SELECT 1 FROM namespaces WHERE id = ?1)",
                params![namespace],
            )?
            .bool(0)
        })
        .await
    }

    /// Every namespace, by name.
    pub async fn namespaces(&self) -> Result<Vec<String>, Error> {
        self.with(|db| {
            db.query("SELECT id FROM namespaces ORDER BY id", &[])?
                .iter()
                .map(|r| r.text(0))
                .collect()
        })
        .await
    }

    /// A namespace's keys, oldest first, revoked ones included.
    pub async fn keys(&self, namespace: &str) -> Result<Vec<KeyInfo>, Error> {
        let namespace = namespace.to_string();
        self.with(move |db| {
            db.query(
                "SELECT substr(hash, 1, 16), name, address, created_at, revoked_at
                 FROM api_keys WHERE namespace = ?1 ORDER BY created_at, hash",
                params![namespace],
            )?
            .iter()
            .map(|r| {
                Ok(KeyInfo {
                    id: r.text(0)?,
                    name: r.text(1)?,
                    address: r.opt_text(2)?,
                    created_at: r.text(3)?,
                    revoked_at: r.opt_text(4)?,
                })
            })
            .collect()
        })
        .await
    }

    /// Revokes a key by its id: from now on it is refused. Returns whether
    /// a key that was still good was revoked.
    pub async fn revoke_key(&self, namespace: &str, id: &str) -> Result<bool, Error> {
        if id.len() != 16 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(Error::Invalid(format!(
                "{id:?} is not a key id: 16 hex characters"
            )));
        }
        let (namespace, id) = (namespace.to_string(), id.to_lowercase());
        self.with(move |db| {
            Ok(db.execute(
                "UPDATE api_keys SET revoked_at = ?3
                 WHERE namespace = ?1 AND substr(hash, 1, 16) = ?2 AND revoked_at IS NULL",
                params![namespace, id, now()],
            )? > 0)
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
