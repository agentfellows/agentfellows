//! Addresses.

use super::Store;
use super::db::{Db, params};
use crate::Error;
use crate::model::{AddressInfo, now};

impl Store {
    /// Creates an address. Returns whether it was new.
    pub async fn put_address(&self, ns: &str, address: &str) -> Result<bool, Error> {
        crate::model::address(address)?;
        let (ns, address) = (ns.to_string(), address.to_string());
        self.with(move |db| {
            name_free(db, &ns, &address, "channel")?;
            let n = db.execute(
                "INSERT INTO addresses (namespace, address, created_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT DO NOTHING",
                params![ns, address, now()],
            )?;
            Ok(n == 1)
        })
        .await
    }

    pub async fn addresses(&self, ns: &str) -> Result<Vec<AddressInfo>, Error> {
        let ns = ns.to_string();
        self.with(move |db| {
            db.query(
                "SELECT a.address, a.created_at,
                     (SELECT count(*) FROM deliveries d
                      WHERE d.namespace = a.namespace AND d.address = a.address AND d.state = 'delivered'),
                     (SELECT count(*) FROM deliveries d
                      WHERE d.namespace = a.namespace AND d.address = a.address AND d.state <> 'acknowledged')
                 FROM addresses a WHERE a.namespace = ?1 ORDER BY a.address",
                params![ns],
            )?
            .iter()
            .map(|r| {
                Ok(AddressInfo {
                    address: r.text(0)?,
                    created_at: r.text(1)?,
                    unread: r.int(2)?,
                    unacknowledged: r.int(3)?,
                })
            })
            .collect()
        })
        .await
    }
}

pub(super) fn known_address(db: &mut Db, ns: &str, address: &str) -> Result<(), Error> {
    let exists = db
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM addresses WHERE namespace = ?1 AND address = ?2)",
            params![ns, address],
        )?
        .bool(0)?;
    if exists {
        Ok(())
    } else {
        Err(Error::NotFound(format!(
            "no address {address:?} in this namespace"
        )))
    }
}

/// Addresses and channels share names, so that a recipient is never
/// ambiguous. Refuses `name` if a row of `other` (`address` or `channel`)
/// has it.
pub(super) fn name_free(db: &mut Db, ns: &str, name: &str, other: &str) -> Result<(), Error> {
    let sql = match other {
        "channel" => "SELECT EXISTS (SELECT 1 FROM channels WHERE namespace = ?1 AND name = ?2)",
        _ => "SELECT EXISTS (SELECT 1 FROM addresses WHERE namespace = ?1 AND address = ?2)",
    };
    if db.query_one(sql, params![ns, name])?.bool(0)? {
        return Err(Error::NameTaken(format!(
            "{name:?} is already the name of a {other}"
        )));
    }
    Ok(())
}
