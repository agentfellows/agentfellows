//! The worker: routes new notices, composes what is due into messages, and
//! sends them through the channels, retrying and recording every attempt.
//!
//! Each step claims its rows with `FOR UPDATE SKIP LOCKED`: a row another
//! worker holds is skipped, not waited for, so several workers never route,
//! compose or send one thing twice.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, SystemTime};

use deadpool_postgres::Pool;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use tokio::sync::watch;

use crate::channel::{Channel, FEED, Feed, Message};
use crate::settings::{self, DEFAULT_REPEAT_AFTER_SECONDS, Mode, Recipient};
use crate::{Error, Severity, schema, when};

/// The most rows each step takes in one pass; the rest wait for the next.
const BATCH: i64 = 100;

/// The longest wait between two tries of a message.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(3600);

/// How the worker runs.
#[derive(Clone, Debug)]
pub struct Config {
    /// Who a notice with no recipient goes to.
    pub default_recipient: String,
    /// How long [`Worker::run`] waits between passes.
    pub interval: Duration,
    /// How many tries a message gets before it is left failed.
    pub max_attempts: i32,
    /// The wait after a first failed try; it doubles with each one after.
    pub retry_after: Duration,
    /// How long a channel may take to send one message.
    pub send_timeout: Duration,
}

impl Config {
    /// A pass a second, five tries starting ten seconds apart, and thirty
    /// seconds for a channel to answer.
    pub fn new(default_recipient: &str) -> Config {
        Config {
            default_recipient: default_recipient.to_string(),
            interval: Duration::from_secs(1),
            max_attempts: 5,
            retry_after: Duration::from_secs(10),
            send_timeout: Duration::from_secs(30),
        }
    }
}

/// What one pass did, for tests and logs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tick {
    pub routed: usize,
    pub suppressed: usize,
    pub composed: usize,
    pub sent: usize,
    pub retried: usize,
    pub failed: usize,
}

/// Delivers notices. Create one with [`Worker::new`], register the channels
/// the recipients use with [`Worker::channel`], and run it with
/// [`Worker::run`] on the application's runtime.
pub struct Worker {
    pool: Pool,
    config: Config,
    // `Box<dyn Channel>`: channels of different types behind the one trait.
    channels: HashMap<String, Box<dyn Channel>>,
    // A watch keeps only the latest value: the id of the last message sent.
    sent: watch::Sender<i64>,
}

impl Worker {
    /// A worker on `pool`, a pool of connections as the application's role,
    /// with the feed channel registered under [`FEED`].
    pub fn new(pool: Pool, config: Config) -> Worker {
        let mut channels: HashMap<String, Box<dyn Channel>> = HashMap::new();
        channels.insert(FEED.to_string(), Box::new(Feed));
        Worker {
            pool,
            config,
            channels,
            sent: watch::Sender::new(0),
        }
    }

    /// Registers a channel under `name`, the name recipients' channel rows
    /// use.
    pub fn channel(mut self, name: &str, channel: impl Channel + 'static) -> Worker {
        self.channels.insert(name.to_string(), Box::new(channel));
        self
    }

    /// Changes as each message is sent, to the message's id: a client
    /// waiting on the feed can be answered at once instead of on its next
    /// poll. It reports only what this worker sends.
    pub fn sent(&self) -> watch::Receiver<i64> {
        self.sent.subscribe()
    }

    /// Confirms the schema is installed, at this release's version, and
    /// readable by the pool's role.
    pub async fn check(&self) -> Result<(), Error> {
        let conn = self.pool.get().await?;
        schema::check(&conn).await
    }

    /// Checks the schema, then makes a pass every `interval` until the task
    /// running it is dropped. A failed pass is logged and the next one tries
    /// again.
    pub async fn run(&self) -> Result<(), Error> {
        self.check().await?;
        loop {
            if let Err(e) = self.tick().await {
                eprintln!("{e}");
            }
            tokio::time::sleep(self.config.interval).await;
        }
    }

    /// One pass, at the database's time.
    pub async fn tick(&self) -> Result<Tick, Error> {
        let now: SystemTime = {
            let conn = self.pool.get().await?;
            conn.query_one("SELECT clock_timestamp()", &[])
                .await?
                .get(0)
        };
        self.tick_at(now).await
    }

    /// One pass as if it were `now`. Tests use it to step through quiet
    /// hours and digests.
    pub async fn tick_at(&self, now: SystemTime) -> Result<Tick, Error> {
        let mut tick = Tick::default();
        self.route(now, &mut tick).await?;
        self.compose(now, &mut tick).await?;
        self.send(now, &mut tick).await?;
        Ok(tick)
    }

    /// New notices: the first matching rule says when, the recipient's
    /// channels say where. A key said recently, and not acknowledged, is
    /// suppressed.
    async fn route(&self, now: SystemTime, tick: &mut Tick) -> Result<(), Error> {
        let mut conn = self.pool.get().await?;
        let tx = conn.transaction().await?;
        let rules = settings::rules(&*tx).await?;
        let notices = tx
            .query(
                "SELECT id, kind, severity, recipient, key, acknowledged_at IS NOT NULL
                 FROM agent_herald.notices WHERE status = 'new'
                 ORDER BY id LIMIT $1 FOR UPDATE SKIP LOCKED",
                &[&BATCH],
            )
            .await?;
        let now_ts = timestamp(now)?;
        for n in &notices {
            let id: i64 = n.get(0);
            let kind: &str = n.get(1);
            let severity: Severity = n.get::<_, &str>(2).parse()?;
            let name: String = n
                .get::<_, Option<String>>(3)
                .unwrap_or_else(|| self.config.default_recipient.clone());
            let key: Option<&str> = n.get(4);
            let acknowledged: bool = n.get(5);

            // A notice no rule matches is held, with the default quiet time.
            let (mode, repeat_after) = match rules.iter().find(|r| r.matches(kind, severity)) {
                Some(r) => (r.mode, r.repeat_after_seconds),
                None => (Mode::Held, DEFAULT_REPEAT_AFTER_SECONDS),
            };
            let since = now - Duration::from_secs(repeat_after.max(0) as u64);
            let said_recently = match key {
                Some(key) if !acknowledged => tx
                    .query_opt(
                        "SELECT 1 FROM agent_herald.notices
                         WHERE recipient = $1 AND key = $2 AND status = 'routed'
                           AND acknowledged_at IS NULL AND routed_at > $3 LIMIT 1",
                        &[&name, &key, &since],
                    )
                    .await?
                    .is_some(),
                _ => false,
            };
            let status = if said_recently {
                "suppressed"
            } else {
                "routed"
            };
            tx.execute(
                "UPDATE agent_herald.notices SET status = $2, recipient = $3, mode = $4, routed_at = $5
                 WHERE id = $1",
                &[&id, &status, &name, &mode.as_str(), &now],
            )
            .await?;
            if said_recently {
                tick.suppressed += 1;
                continue;
            }
            tick.routed += 1;
            if acknowledged {
                continue;
            }

            let recipient = settings::recipient(&*tx, &name)
                .await?
                .unwrap_or_else(|| Recipient::new(&name));
            // A zone that no longer exists on this system is read as UTC
            // rather than holding every notice back.
            let tz = recipient.zone().unwrap_or(TimeZone::UTC);
            let due = match mode {
                Mode::Now => now_ts,
                Mode::Held => when::after_quiet(now_ts, &tz, recipient.quiet)?,
                Mode::Digest => when::next_at(now_ts, &tz, recipient.digest_at)?,
            };
            let due = SystemTime::from(due);
            for c in settings::channels(&*tx, &name).await? {
                tx.execute(
                    "INSERT INTO agent_herald.deliveries (notice_id, recipient, channel, address, mode, due_at)
                     VALUES ($1, $2, $3, $4, $5, $6)",
                    &[&id, &name, &c.channel, &c.address, &mode.as_str(), &due],
                )
                .await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Deliveries that are due become messages: one each, or one digest per
    /// recipient and channel. Those of acknowledged notices are cancelled.
    async fn compose(&self, now: SystemTime, tick: &mut Tick) -> Result<(), Error> {
        let mut conn = self.pool.get().await?;
        let tx = conn.transaction().await?;
        let due = tx
            .query(
                "SELECT d.id, d.recipient, d.channel, d.address, d.mode,
                        n.acknowledged_at IS NOT NULL, n.severity, n.title, n.body, n.link
                 FROM agent_herald.deliveries d
                 JOIN agent_herald.notices n ON n.id = d.notice_id
                 WHERE d.status = 'pending' AND d.due_at <= $1
                 ORDER BY d.id LIMIT $2 FOR UPDATE OF d SKIP LOCKED",
                &[&now, &BATCH],
            )
            .await?;

        // Digest deliveries, gathered by recipient, channel and address. A
        // BTreeMap keeps them in a stable order.
        let mut digests: BTreeMap<Destination, Vec<Gathered>> = BTreeMap::new();
        for d in &due {
            let id: i64 = d.get(0);
            let acknowledged: bool = d.get(5);
            if acknowledged {
                tx.execute(
                    "UPDATE agent_herald.deliveries SET status = 'cancelled' WHERE id = $1",
                    &[&id],
                )
                .await?;
                continue;
            }
            let (recipient, channel, address): (String, String, String) =
                (d.get(1), d.get(2), d.get(3));
            let mode: Mode = d.get::<_, &str>(4).parse()?;
            let severity: Severity = d.get::<_, &str>(6).parse()?;
            let title: String = d.get(7);
            if mode == Mode::Digest {
                digests
                    .entry((recipient, channel, address))
                    .or_default()
                    .push(Gathered {
                        delivery: id,
                        severity,
                        title,
                    });
                continue;
            }
            let body: String = d.get(8);
            let link: Option<String> = d.get(9);
            let message: i64 = tx
                .query_one(
                    "INSERT INTO agent_herald.messages
                         (recipient, channel, address, digest, severity, title, body, link, next_attempt_at)
                     VALUES ($1, $2, $3, false, $4, $5, $6, $7, $8) RETURNING id",
                    &[
                        &recipient,
                        &channel,
                        &address,
                        &severity.as_str(),
                        &title,
                        &body,
                        &link,
                        &now,
                    ],
                )
                .await?
                .get(0);
            composed(&tx, &[id], message).await?;
            tick.composed += 1;
        }

        for ((recipient, channel, address), items) in digests {
            let severity = items
                .iter()
                .map(|i| i.severity)
                .max()
                .unwrap_or(Severity::Info);
            let title = match items.len() {
                1 => "Digest: 1 notice".to_string(),
                n => format!("Digest: {n} notices"),
            };
            let body: Vec<String> = items.iter().map(|i| format!("- {}", i.title)).collect();
            let message: i64 = tx
                .query_one(
                    "INSERT INTO agent_herald.messages
                         (recipient, channel, address, digest, severity, title, body, next_attempt_at)
                     VALUES ($1, $2, $3, true, $4, $5, $6, $7) RETURNING id",
                    &[
                        &recipient,
                        &channel,
                        &address,
                        &severity.as_str(),
                        &title,
                        &body.join("\n"),
                        &now,
                    ],
                )
                .await?
                .get(0);
            let ids: Vec<i64> = items.iter().map(|i| i.delivery).collect();
            composed(&tx, &ids, message).await?;
            tick.composed += 1;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Messages that are due go to their channels, one transaction each, so
    /// a slow channel holds only its own message.
    async fn send(&self, now: SystemTime, tick: &mut Tick) -> Result<(), Error> {
        for _ in 0..BATCH {
            let mut conn = self.pool.get().await?;
            let tx = conn.transaction().await?;
            let Some(row) = tx
                .query_opt(
                    "SELECT id, recipient, channel, address, digest, severity, title, body, link, attempts
                     FROM agent_herald.messages
                     WHERE status = 'pending' AND next_attempt_at <= $1
                     ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED",
                    &[&now],
                )
                .await?
            else {
                break;
            };
            let id: i64 = row.get(0);
            let notices: Vec<i64> = tx
                .query(
                    "SELECT notice_id FROM agent_herald.deliveries WHERE message_id = $1 ORDER BY notice_id",
                    &[&id],
                )
                .await?
                .iter()
                .map(|r| r.get(0))
                .collect();
            let message = Message {
                id,
                recipient: row.get(1),
                channel: row.get(2),
                address: row.get(3),
                digest: row.get(4),
                severity: row.get::<_, &str>(5).parse()?,
                title: row.get(6),
                body: row.get(7),
                link: row.get(8),
                notices,
            };
            let attempts: i32 = row.get::<_, i32>(9) + 1;

            let result = match self.channels.get(&message.channel) {
                None => Err(format!(
                    "no channel named {:?} is registered",
                    message.channel
                )),
                Some(channel) => {
                    match tokio::time::timeout(self.config.send_timeout, channel.send(&message))
                        .await
                    {
                        Ok(result) => result,
                        Err(_) => Err(format!(
                            "no answer in {} seconds",
                            self.config.send_timeout.as_secs()
                        )),
                    }
                }
            };
            let error = result.as_ref().err();
            tx.execute(
                "INSERT INTO agent_herald.attempts (message_id, at, error) VALUES ($1, $2, $3)",
                &[&id, &now, &error],
            )
            .await?;
            match error {
                None => {
                    tx.execute(
                        "UPDATE agent_herald.messages
                         SET status = 'sent', attempts = $2, sent_at = $3, last_error = NULL
                         WHERE id = $1",
                        &[&id, &attempts, &now],
                    )
                    .await?;
                    tick.sent += 1;
                }
                Some(e) if attempts >= self.config.max_attempts => {
                    tx.execute(
                        "UPDATE agent_herald.messages
                         SET status = 'failed', attempts = $2, last_error = $3 WHERE id = $1",
                        &[&id, &attempts, &e],
                    )
                    .await?;
                    tick.failed += 1;
                }
                Some(e) => {
                    let next = now + self.retry_after(attempts);
                    tx.execute(
                        "UPDATE agent_herald.messages
                         SET attempts = $2, last_error = $3, next_attempt_at = $4 WHERE id = $1",
                        &[&id, &attempts, &e, &next],
                    )
                    .await?;
                    tick.retried += 1;
                }
            }
            tx.commit().await?;
            if error.is_none() {
                // Told only after the commit, so a client asking at once
                // finds it on the feed.
                self.sent.send_replace(id);
            }
        }
        Ok(())
    }

    /// `retry_after`, doubled for each try after the first, at most an hour.
    fn retry_after(&self, attempts: i32) -> Duration {
        let doublings = (attempts - 1).clamp(0, 16) as u32;
        self.config
            .retry_after
            .saturating_mul(2u32.pow(doublings))
            .min(MAX_RETRY_AFTER)
    }
}

/// Where a digest goes: a recipient, a channel and its address there.
type Destination = (String, String, String);

/// A delivery gathered into a digest, and what the digest says of it.
struct Gathered {
    delivery: i64,
    severity: Severity,
    title: String,
}

/// Marks deliveries as composed into `message`.
async fn composed(
    tx: &tokio_postgres::Transaction<'_>,
    deliveries: &[i64],
    message: i64,
) -> Result<(), Error> {
    tx.execute(
        "UPDATE agent_herald.deliveries SET status = 'composed', message_id = $2
         WHERE id = ANY($1)",
        &[&deliveries, &message],
    )
    .await?;
    Ok(())
}

fn timestamp(t: SystemTime) -> Result<Timestamp, Error> {
    Timestamp::try_from(t).map_err(|e| Error::Invalid(format!("time: {e}")))
}
