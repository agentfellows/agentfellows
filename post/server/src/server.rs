//! Running the server: the HTTP API, and beside it two tasks: the emitter,
//! which emits wakes as they come due (RFC 0003), and the sender, which
//! posts them to the application's wake URL (RFC 0004).

use std::future::Future;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::broadcast;

use crate::model::{Wake, now, time_from_now};
use crate::store::Store;
use crate::{api, hooks};

/// How often the emitter looks for wakes that have come due. The shortest
/// wake window is 100 milliseconds, so a wake is at most this late.
const EMIT_EVERY: Duration = Duration::from_millis(50);

/// How often the sender looks for wakes to post.
const SEND_EVERY: Duration = Duration::from_millis(200);

/// A wake is posted for at most a day, then given up.
const GIVE_UP_AFTER_MS: i64 = 24 * 3600 * 1000;

/// What the API's handlers share: the store, a client for calling the
/// application, and the emitted wakes, as they happen, for the stream.
#[derive(Clone)]
pub struct App {
    pub store: Store,
    pub http: reqwest::Client,
    /// Each emitted wake with its namespace. A `broadcast` channel gives
    /// every subscriber (every open stream) its own copy.
    pub wakes: broadcast::Sender<(String, Wake)>,
}

impl App {
    pub fn new(store: Store) -> App {
        App {
            store,
            http: reqwest::Client::new(),
            wakes: broadcast::channel(1024).0,
        }
    }
}

/// Serves the API on `listener` until `shutdown` completes, emitting and
/// posting wakes meanwhile.
pub async fn serve(
    store: Store,
    listener: TcpListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let app = App::new(store);
    let emitter = tokio::spawn(emit_wakes(app.clone()));
    let sender = tokio::spawn(post_wakes(app.clone()));
    let result = axum::serve(listener, api::router(app))
        .with_graceful_shutdown(shutdown)
        .await;
    emitter.abort();
    sender.abort();
    result
}

async fn emit_wakes(app: App) {
    loop {
        match app.store.emit_due_wakes().await {
            Ok(emitted) => {
                for wake in emitted {
                    // No open stream is no error: the wake is also stored.
                    let _ = app.wakes.send(wake);
                }
            }
            Err(e) => eprintln!("agent-post: emitting wakes: {e}"),
        }
        tokio::time::sleep(EMIT_EVERY).await;
    }
}

/// Posts queued wakes, one at a time. One that is not taken is tried again
/// after 1, 2, 4 ... seconds, at most 10 minutes apart, for a day.
async fn post_wakes(app: App) {
    loop {
        match app.store.wakes_to_send(&now(), 50).await {
            Ok(due) => {
                for out in due {
                    let sent = hooks::post_wake(&app.http, &out).await;
                    let retry_at = if sent {
                        None
                    } else {
                        let backoff_ms = 1000i64
                            .saturating_mul(1 << out.attempts.min(10))
                            .min(600_000);
                        let give_up =
                            crate::model::millis_until(&out.wake.emitted_at) < -GIVE_UP_AFTER_MS;
                        (!give_up).then(|| time_from_now(backoff_ms))
                    };
                    if let Err(e) = app.store.wake_posted(out.wake.id, sent, retry_at).await {
                        eprintln!("agent-post: recording a posted wake: {e}");
                    }
                }
            }
            Err(e) => eprintln!("agent-post: finding wakes to post: {e}"),
        }
        tokio::time::sleep(SEND_EVERY).await;
    }
}
