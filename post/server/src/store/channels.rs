//! Channels: a named list of member addresses. A message sent to a channel
//! is one message with one delivery per member (RFC 0001).

use rusqlite::{Connection, OptionalExtension, params};

use super::Store;
use super::addresses::{known_address, name_free};
use crate::Error;
use crate::model::{ChannelInfo, address, now};

impl Store {
    /// Creates a channel. Returns whether it was new. A channel cannot take
    /// the name of an address.
    pub async fn put_channel(&self, ns: &str, name: &str) -> Result<bool, Error> {
        address(name)?;
        let (ns, name) = (ns.to_string(), name.to_string());
        self.with(move |c| {
            name_free(c, &ns, &name, "address")?;
            let n = c.execute(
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
        self.with(move |c| {
            let names: Vec<(String, String)> = c
                .prepare(
                    "SELECT name, created_at FROM channels WHERE namespace = ?1 ORDER BY name",
                )?
                .query_map(params![ns], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            names
                .into_iter()
                .map(|(name, created_at)| {
                    Ok(ChannelInfo {
                        members: members(c, &ns, &name)?,
                        name,
                        created_at,
                    })
                })
                .collect()
        })
        .await
    }

    pub async fn channel(&self, ns: &str, name: &str) -> Result<ChannelInfo, Error> {
        let (ns, name) = (ns.to_string(), name.to_string());
        self.with(move |c| {
            let created_at = known_channel(c, &ns, &name)?;
            Ok(ChannelInfo {
                members: members(c, &ns, &name)?,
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
        self.with(move |c| {
            known_channel(c, &ns, &channel)?;
            known_address(c, &ns, &member)?;
            let n = c.execute(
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
        self.with(move |c| {
            known_channel(c, &ns, &channel)?;
            let n = c.execute(
                "DELETE FROM channel_members WHERE namespace = ?1 AND channel = ?2 AND address = ?3",
                params![ns, channel, member],
            )?;
            Ok(n == 1)
        })
        .await
    }
}

/// The channel's members, by name.
pub(super) fn members(c: &Connection, ns: &str, channel: &str) -> Result<Vec<String>, Error> {
    Ok(c
        .prepare(
            "SELECT address FROM channel_members WHERE namespace = ?1 AND channel = ?2 ORDER BY address",
        )?
        .query_map(params![ns, channel], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
}

/// Whether a channel of this name exists.
pub(super) fn is_channel(c: &Connection, ns: &str, name: &str) -> Result<bool, Error> {
    Ok(c.query_row(
        "SELECT EXISTS (SELECT 1 FROM channels WHERE namespace = ?1 AND name = ?2)",
        params![ns, name],
        |r| r.get(0),
    )?)
}

/// The channel's creation time, or `not_found`.
fn known_channel(c: &Connection, ns: &str, name: &str) -> Result<String, Error> {
    c.query_row(
        "SELECT created_at FROM channels WHERE namespace = ?1 AND name = ?2",
        params![ns, name],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| Error::NotFound(format!("no channel {name:?} in this namespace")))
}
