//! Channels: how a message reaches a person (ADR 0003), and the first one,
//! the feed the application's own clients read (ADR 0004).

use std::future::Future;
use std::pin::Pin;
use std::time::SystemTime;

use tokio_postgres::GenericClient;

use crate::{Error, Severity};

/// The name the feed channel is registered under, and the one a recipient's
/// channel row names to be told through it.
pub const FEED: &str = "feed";

/// What one channel is given to send: one notice, or a digest of several.
#[derive(Clone, Debug)]
pub struct Message {
    pub id: i64,
    pub recipient: String,
    pub channel: String,
    /// The recipient's address on this channel, such as a topic or a device.
    pub address: String,
    pub digest: bool,
    /// The notice's severity, or for a digest the highest of its notices.
    pub severity: Severity,
    pub title: String,
    pub body: String,
    pub link: Option<String>,
    /// The notices the message carries: one, or a digest's.
    pub notices: Vec<i64>,
}

/// The future a channel's `send` returns: boxed, so the worker can hold
/// channels of different types in one map, and `Send`, so it can run on
/// any of the runtime's threads. The `'a` says it borrows the channel and
/// the message only while it runs.
pub type SendFuture<'a> = Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;

/// One way of reaching people, such as a push service or email.
///
/// `send` returns `Ok` when the service accepted the message, and an error
/// to be recorded and retried otherwise. It may be called again for a
/// message it already sent, after a crash between sending and recording;
/// a service that takes an identifier should be given `message.id`.
///
/// An adapter implements it by boxing an `async` block:
///
/// ```
/// use agent_herald::{Channel, Message, SendFuture};
///
/// struct Log;
///
/// impl Channel for Log {
///     fn send<'a>(&'a self, message: &'a Message) -> SendFuture<'a> {
///         Box::pin(async move {
///             println!("{}: {}", message.recipient, message.title);
///             Ok(())
///         })
///     }
/// }
/// ```
pub trait Channel: Send + Sync {
    fn send<'a>(&'a self, message: &'a Message) -> SendFuture<'a>;
}

/// The feed: sending only records the message as sent, and the
/// application's clients read it with [`feed`]. The worker registers it
/// under [`FEED`] by itself.
pub struct Feed;

impl Channel for Feed {
    fn send<'a>(&'a self, _message: &'a Message) -> SendFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}

/// A message on the feed, as a client reads it.
#[derive(Clone, Debug)]
pub struct FeedMessage {
    /// The cursor: pass the last one read as `after` to read only newer ones.
    pub id: i64,
    pub digest: bool,
    pub severity: Severity,
    pub title: String,
    pub body: String,
    pub link: Option<String>,
    pub notices: Vec<i64>,
    pub sent_at: SystemTime,
}

/// The feed messages sent to `recipient` after the message `after` (0 for
/// all), oldest first, at most `limit`.
pub async fn feed<C: GenericClient>(
    client: &C,
    recipient: &str,
    after: i64,
    limit: i64,
) -> Result<Vec<FeedMessage>, Error> {
    let rows = client
        .query(
            "SELECT m.id, m.digest, m.severity, m.title, m.body, m.link, m.sent_at,
                    coalesce(array_agg(d.notice_id ORDER BY d.notice_id)
                             FILTER (WHERE d.notice_id IS NOT NULL), '{}')
             FROM agent_herald.messages m
             LEFT JOIN agent_herald.deliveries d ON d.message_id = m.id
             WHERE m.recipient = $1 AND m.channel = $2 AND m.status = 'sent' AND m.id > $3
             GROUP BY m.id ORDER BY m.id LIMIT $4",
            &[&recipient, &FEED, &after, &limit],
        )
        .await?;
    rows.iter()
        .map(|r| {
            Ok(FeedMessage {
                id: r.get(0),
                digest: r.get(1),
                severity: r.get::<_, &str>(2).parse()?,
                title: r.get(3),
                body: r.get(4),
                link: r.get(5),
                sent_at: r.get(6),
                notices: r.get(7),
            })
        })
        .collect()
}
