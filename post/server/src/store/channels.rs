//! Channels: a named list of member addresses. A message sent to a channel
//! is one message with one delivery per member (RFC 0001).

use super::Store;
use super::addresses::{known_address, name_free};
use super::db::{Db, params};
use crate::Error;
use crate::model::{ChannelInfo, address, now};

impl Store {
    /// Creates a channel. Returns whether it was new. A channel cannot take
    /// the name of an address.
    pub async fn put_channel(&self, ns: &str, name: &str) -> Result<bool, Error> {
        address(name)?;
        let (ns, name) = (ns.to_string(), name.to_string());
        self.with(move |db| {
            name_free(db, &ns, &name, "address")?;
            let n = db.execute(
                "INSERT INTO channels (namespace, name, created_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT DO NOTHING",
                params![ns, name, now()],
            )?;
            Ok(n == 1)
        })
        .await
    }

    pub async fn channels(&self, ns: &str) -> Result<Vec<ChannelInfo>, Error> {
        let ns = ns.to_string();
        self.with(move |db| {
            let rows = db.query(
                "SELECT name, created_at FROM channels WHERE namespace = ?1 ORDER BY name",
                params![ns],
            )?;
            rows.iter()
                .map(|r| {
                    let name = r.text(0)?;
                    Ok(ChannelInfo {
                        members: members(db, &ns, &name)?,
                        name,
                        created_at: r.text(1)?,
                    })
                })
                .collect()
        })
        .await
    }

    pub async fn channel(&self, ns: &str, name: &str) -> Result<ChannelInfo, Error> {
        let (ns, name) = (ns.to_string(), name.to_string());
        self.with(move |db| {
            let created_at = known_channel(db, &ns, &name)?;
            Ok(ChannelInfo {
                members: members(db, &ns, &name)?,
                name,
                created_at,
            })
        })
        .await
    }

    /// Adds an address to a channel. It receives only what is sent from now
    /// on. Returns whether it was not a member already.
    pub async fn add_member(&self, ns: &str, channel: &str, member: &str) -> Result<bool, Error> {
        let (ns, channel, member) = (ns.to_string(), channel.to_string(), member.to_string());
        self.with(move |db| {
            known_channel(db, &ns, &channel)?;
            known_address(db, &ns, &member)?;
            let n = db.execute(
                "INSERT INTO channel_members (namespace, channel, address, added_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT DO NOTHING",
                params![ns, channel, member, now()],
            )?;
            Ok(n == 1)
        })
        .await
    }

    /// Removes an address from a channel. Mail already delivered stays in
    /// its inbox. Returns whether it was a member.
    pub async fn remove_member(
        &self,
        ns: &str,
        channel: &str,
        member: &str,
    ) -> Result<bool, Error> {
        let (ns, channel, member) = (ns.to_string(), channel.to_string(), member.to_string());
        self.with(move |db| {
            known_channel(db, &ns, &channel)?;
            let n = db.execute(
                "DELETE FROM channel_members WHERE namespace = ?1 AND channel = ?2 AND address = ?3",
                params![ns, channel, member],
            )?;
            Ok(n == 1)
        })
        .await
    }
}

/// The channel's members, by name.
pub(super) fn members(db: &mut Db, ns: &str, channel: &str) -> Result<Vec<String>, Error> {
    db.query(
        "SELECT address FROM channel_members WHERE namespace = ?1 AND channel = ?2 ORDER BY address",
        params![ns, channel],
    )?
    .iter()
    .map(|r| r.text(0))
    .collect()
}

/// Whether a channel of this name exists.
pub(super) fn is_channel(db: &mut Db, ns: &str, name: &str) -> Result<bool, Error> {
    db.query_one(
        "SELECT EXISTS (SELECT 1 FROM channels WHERE namespace = ?1 AND name = ?2)",
        params![ns, name],
    )?
    .bool(0)
}

/// The channel's creation time, or `not_found`.
fn known_channel(db: &mut Db, ns: &str, name: &str) -> Result<String, Error> {
    db.query_opt(
        "SELECT created_at FROM channels WHERE namespace = ?1 AND name = ?2",
        params![ns, name],
    )?
    .ok_or_else(|| Error::NotFound(format!("no channel {name:?} in this namespace")))?
    .text(0)
}
