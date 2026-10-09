//! Rooms (RFC 0008): a team's notice board. A post is a message kept once,
//! in the room's timeline, for members to read when they choose; only the
//! members it tags get a delivery and a wake. Only members can read it.

use super::Store;
use super::addresses::known_address;
use super::db::{Db, params};
use super::limits;
use super::messages::{MESSAGE_COLUMNS, Sent, Target, accept, message, message_where};
use crate::Error;
use crate::model::{Message, NewMessage, NewPost, RoomInfo, address, now};

/// A page of a room's timeline.
#[derive(Clone, Debug, Default)]
pub struct PostQuery {
    /// Posts after this one (a message id), oldest first.
    pub after: Option<String>,
    /// The latest posts before this one, oldest first: for paging back.
    pub before: Option<String>,
    /// Only this thread.
    pub thread: Option<String>,
    pub limit: i64,
}

impl Store {
    /// Creates a room, or changes its topic if it exists and a topic is
    /// given. Returns whether it was new.
    pub async fn put_room(
        &self,
        ns: &str,
        name: &str,
        topic: Option<String>,
    ) -> Result<bool, Error> {
        address(name)?;
        if topic.as_ref().is_some_and(|t| t.chars().count() > 500) {
            return Err(Error::Invalid("a topic is at most 500 characters".into()));
        }
        let (ns, name) = (ns.to_string(), name.to_string());
        self.with(move |db| {
            let created = db.execute(
                "INSERT INTO rooms (namespace, name, topic, created_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT DO NOTHING",
                params![ns, name, topic.clone().unwrap_or_default(), now()],
            )? == 1;
            if !created && let Some(topic) = topic {
                db.execute(
                    "UPDATE rooms SET topic = ?3 WHERE namespace = ?1 AND name = ?2",
                    params![ns, name, topic],
                )?;
            }
            Ok(created)
        })
        .await
    }

    /// The rooms `member` belongs to, or all of them when `member` is
    /// `None`; with `reader`, each says how many posts that reader has not read.
    pub async fn rooms(
        &self,
        ns: &str,
        member: Option<&str>,
        reader: Option<&str>,
    ) -> Result<Vec<RoomInfo>, Error> {
        let (ns, member, reader) = (
            ns.to_string(),
            member.map(str::to_string),
            reader.map(str::to_string),
        );
        self.with(move |db| {
            let names = db.query(
                "SELECT r.name FROM rooms r WHERE r.namespace = ?1
                   AND (CAST(?2 AS TEXT) IS NULL OR EXISTS (SELECT 1 FROM room_members m
                        WHERE m.namespace = r.namespace AND m.room = r.name AND m.address = ?2))
                 ORDER BY r.name",
                params![ns, member],
            )?;
            names
                .iter()
                .map(|r| info(db, &ns, &r.text(0)?, reader.as_deref()))
                .collect()
        })
        .await
    }

    /// One room, if `viewer` (a key's address) may see it.
    pub async fn room(
        &self,
        ns: &str,
        name: &str,
        viewer: Option<&str>,
        reader: Option<&str>,
    ) -> Result<RoomInfo, Error> {
        let (ns, name) = (ns.to_string(), name.to_string());
        let (viewer, reader) = (viewer.map(str::to_string), reader.map(str::to_string));
        self.with(move |db| {
            visible(db, &ns, &name, viewer.as_deref())?;
            info(db, &ns, &name, reader.as_deref())
        })
        .await
    }

    /// Adds a member, who can then read the room's whole history. Returns
    /// whether it was not a member already.
    pub async fn add_room_member(&self, ns: &str, room: &str, member: &str) -> Result<bool, Error> {
        let (ns, room, member) = (ns.to_string(), room.to_string(), member.to_string());
        self.with(move |db| {
            visible(db, &ns, &room, None)?;
            known_address(db, &ns, &member)?;
            Ok(db.execute(
                "INSERT INTO room_members (namespace, room, address, joined_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT DO NOTHING",
                params![ns, room, member, now()],
            )? == 1)
        })
        .await
    }

    /// Removes a member, who can no longer read the room. Posts it was
    /// tagged in stay in its inbox. Returns whether it was a member.
    pub async fn remove_room_member(
        &self,
        ns: &str,
        room: &str,
        member: &str,
    ) -> Result<bool, Error> {
        let (ns, room, member) = (ns.to_string(), room.to_string(), member.to_string());
        self.with(move |db| {
            visible(db, &ns, &room, None)?;
            Ok(db.execute(
                "DELETE FROM room_members WHERE namespace = ?1 AND room = ?2 AND address = ?3",
                params![ns, room, member],
            )? == 1)
        })
        .await
    }

    /// Posts to a room, in one transaction: kept in the timeline, with a
    /// delivery to each tagged member. A repeated key returns the first post.
    pub async fn post(&self, ns: &str, room: &str, p: NewPost) -> Result<(Message, bool), Error> {
        let (ns, room) = (ns.to_string(), room.to_string());
        let (message, duplicate, _) = self
            .with(move |db| db.transaction(|db| post(db, &ns, &room, p)))
            .await?;
        Ok((message, duplicate))
    }

    /// Every check a post makes, storing nothing: for the hook to be asked
    /// about it first (RFC 0004).
    pub async fn try_post(&self, ns: &str, room: &str, p: NewPost) -> Result<Sent, Error> {
        let (ns, room) = (ns.to_string(), room.to_string());
        self.with(move |db| db.trial(|db| post(db, &ns, &room, p)))
            .await
    }

    /// A page of the room's timeline, oldest first, if `viewer` may see it.
    pub async fn posts(
        &self,
        ns: &str,
        room: &str,
        viewer: Option<&str>,
        q: PostQuery,
    ) -> Result<Vec<Message>, Error> {
        let (ns, room, viewer) = (ns.to_string(), room.to_string(), viewer.map(str::to_string));
        self.with(move |db| {
            visible(db, &ns, &room, viewer.as_deref())?;
            let after = seq_of(db, &ns, &room, q.after.as_deref())?.unwrap_or(0);
            let before = seq_of(db, &ns, &room, q.before.as_deref())?.unwrap_or(i64::MAX);
            // Paging back takes the newest posts before the mark, then turns
            // them oldest first.
            let order = if q.before.is_some() { "DESC" } else { "ASC" };
            let sql = format!(
                "SELECT {MESSAGE_COLUMNS} FROM messages m
                 WHERE m.namespace = ?1 AND m.room = ?2 AND m.seq > ?3 AND m.seq < ?4
                   AND (CAST(?5 AS TEXT) IS NULL OR m.thread = ?5)
                 ORDER BY m.seq {order} LIMIT ?6"
            );
            let mut posts = db
                .query(
                    &sql,
                    params![ns, room, after, before, q.thread.clone(), q.limit],
                )?
                .iter()
                .map(|r| message(r, 0))
                .collect::<Result<Vec<_>, Error>>()?;
            if q.before.is_some() {
                posts.reverse();
            }
            Ok(posts)
        })
        .await
    }

    /// Marks a room read up to a post, for one member. The mark only moves
    /// forward. Returns how many posts it has still not read.
    pub async fn mark_read(
        &self,
        ns: &str,
        room: &str,
        reader: &str,
        up_to: &str,
    ) -> Result<i64, Error> {
        let (ns, room, reader, up_to) = (
            ns.to_string(),
            room.to_string(),
            reader.to_string(),
            up_to.to_string(),
        );
        self.with(move |db| {
            visible(db, &ns, &room, Some(&reader))?;
            let seq = seq_of(db, &ns, &room, Some(&up_to))?.unwrap_or(0);
            move_mark(db, &ns, &room, &reader, seq)?;
            unread(db, &ns, &room, &reader)
        })
        .await
    }

    /// The posts since `reader`'s mark, oldest first, at most `limit`, and
    /// moves the mark past them: what an agent's `room_read` returns. Its
    /// own posts move the mark but are not returned.
    pub async fn read_new(
        &self,
        ns: &str,
        room: &str,
        reader: &str,
        limit: i64,
    ) -> Result<Vec<Message>, Error> {
        let (ns, room, reader) = (ns.to_string(), room.to_string(), reader.to_string());
        self.with(move |db| {
            db.transaction(|db| {
                visible(db, &ns, &room, Some(&reader))?;
                let mark = mark_of(db, &ns, &room, &reader)?;
                let sql = format!(
                    "SELECT {MESSAGE_COLUMNS}, m.seq FROM messages m
                     WHERE m.namespace = ?1 AND m.room = ?2 AND m.seq > ?3 ORDER BY m.seq LIMIT ?4"
                );
                let rows = db.query(&sql, params![ns, room, mark, limit])?;
                let Some(last) = rows.last() else {
                    return Ok(Vec::new());
                };
                move_mark(db, &ns, &room, &reader, last.int(13)?)?;
                rows.iter()
                    .map(|r| message(r, 0))
                    .filter(|m| m.as_ref().map_or(true, |m| m.sender != reader))
                    .collect()
            })
        })
        .await
    }
}

/// The post itself, inside the caller's transaction.
fn post(db: &mut Db, ns: &str, room: &str, p: NewPost) -> Result<Sent, Error> {
    let m = NewMessage {
        dedup_key: p.dedup_key,
        sender: p.sender,
        recipient: room.to_string(),
        kind: p.kind.unwrap_or("note".to_string()),
        body: p.body,
        thread: p.thread,
        in_reply_to: p.in_reply_to,
        labels: p.labels,
    };
    m.validate()?;
    if let Some(first) = message_where(db, ns, "dedup_key", &m.dedup_key)? {
        return Ok((first, true, Vec::new()));
    }
    visible(db, ns, room, None)?;
    if !is_member(db, ns, room, &m.sender)? {
        return Err(Error::NotAMember(format!(
            "{:?} is not a member of {room:?}",
            m.sender
        )));
    }
    // Tags: each named once, never the sender, members only, and no more
    // than the namespace allows. An explicit list, never names found in
    // the body, so untrusted text cannot wake anyone.
    let mut mentions: Vec<String> = Vec::new();
    for name in p.mentions.unwrap_or_default() {
        if name != m.sender && !mentions.contains(&name) {
            mentions.push(name);
        }
    }
    let limits = limits::load(db, ns)?;
    if mentions.len() as i64 > limits.mentions_per_post {
        return Err(Error::Invalid(format!(
            "a post may tag at most {} members",
            limits.mentions_per_post
        )));
    }
    for name in &mentions {
        if !is_member(db, ns, room, name)? {
            return Err(Error::NotAMember(format!(
                "{name:?} is not a member of {room:?}"
            )));
        }
    }
    let target = Target {
        to_channel: false,
        room: Some(room.to_string()),
        recipients: mentions.clone(),
        mentions,
    };
    accept(db, ns, m, target)
}

/// The room exists and, for a key for one address, that address is a
/// member; `not_found` otherwise, so a room's name does not leak.
fn visible(db: &mut Db, ns: &str, room: &str, viewer: Option<&str>) -> Result<(), Error> {
    let exists = db
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM rooms WHERE namespace = ?1 AND name = ?2)",
            params![ns, room],
        )?
        .bool(0)?;
    let allowed = match viewer {
        Some(address) => is_member(db, ns, room, address)?,
        None => true,
    };
    if exists && allowed {
        Ok(())
    } else {
        Err(Error::NotFound(format!(
            "no room {room:?} in this namespace"
        )))
    }
}

fn is_member(db: &mut Db, ns: &str, room: &str, address: &str) -> Result<bool, Error> {
    db.query_one(
        "SELECT EXISTS (SELECT 1 FROM room_members WHERE namespace = ?1 AND room = ?2 AND address = ?3)",
        params![ns, room, address],
    )?
    .bool(0)
}

fn info(db: &mut Db, ns: &str, room: &str, reader: Option<&str>) -> Result<RoomInfo, Error> {
    let r = db.query_one(
        "SELECT topic, created_at, (SELECT count(*) FROM messages WHERE namespace = ?1 AND room = ?2)
         FROM rooms WHERE namespace = ?1 AND name = ?2",
        params![ns, room],
    )?;
    let members = db
        .query(
            "SELECT address FROM room_members WHERE namespace = ?1 AND room = ?2 ORDER BY address",
            params![ns, room],
        )?
        .iter()
        .map(|m| m.text(0))
        .collect::<Result<Vec<_>, Error>>()?;
    let unread = match reader {
        Some(reader) if members.iter().any(|m| m == reader) => Some(unread(db, ns, room, reader)?),
        _ => None,
    };
    Ok(RoomInfo {
        name: room.to_string(),
        topic: r.text(0)?,
        created_at: r.text(1)?,
        members,
        posts: r.int(2)?,
        unread,
    })
}

/// Posts after the reader's mark, not counting its own.
fn unread(db: &mut Db, ns: &str, room: &str, reader: &str) -> Result<i64, Error> {
    let mark = mark_of(db, ns, room, reader)?;
    db.query_one(
        "SELECT count(*) FROM messages WHERE namespace = ?1 AND room = ?2 AND seq > ?3 AND sender <> ?4",
        params![ns, room, mark, reader],
    )?
    .int(0)
}

fn mark_of(db: &mut Db, ns: &str, room: &str, reader: &str) -> Result<i64, Error> {
    Ok(db
        .query_opt(
            "SELECT last_seq FROM room_reads WHERE namespace = ?1 AND room = ?2 AND address = ?3",
            params![ns, room, reader],
        )?
        .map(|r| r.int(0))
        .transpose()?
        .unwrap_or(0))
}

fn move_mark(db: &mut Db, ns: &str, room: &str, reader: &str, seq: i64) -> Result<(), Error> {
    db.execute(
        "INSERT INTO room_reads (namespace, room, address, last_seq) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (namespace, room, address)
         DO UPDATE SET last_seq = CASE WHEN excluded.last_seq > room_reads.last_seq
                                       THEN excluded.last_seq ELSE room_reads.last_seq END",
        params![ns, room, reader, seq],
    )?;
    Ok(())
}

/// The seq of a post in this room, by its id; `invalid` if it is not one.
fn seq_of(db: &mut Db, ns: &str, room: &str, id: Option<&str>) -> Result<Option<i64>, Error> {
    let Some(id) = id else {
        return Ok(None);
    };
    let row = db.query_opt(
        "SELECT seq FROM messages WHERE namespace = ?1 AND room = ?2 AND id = ?3",
        params![ns, room, id],
    )?;
    match row {
        Some(r) => Ok(Some(r.int(0)?)),
        None => Err(Error::Invalid(format!("{id:?} is not a post in {room:?}"))),
    }
}
