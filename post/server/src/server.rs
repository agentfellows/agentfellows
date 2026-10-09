//! Running the server: the HTTP API, and beside it the task that emits
//! wakes as they come due (RFC 0003).

use std::future::Future;
use std::time::Duration;

use tokio::net::TcpListener;

use crate::api;
use crate::store::Store;

/// How often the emitter looks for wakes that have come due. The shortest
/// wake window is 100 milliseconds, so a wake is at most this late.
const EMIT_EVERY: Duration = Duration::from_millis(50);

/// Serves the API on `listener` until `shutdown` completes, emitting wakes
/// meanwhile.
pub async fn serve(
    store: Store,
    listener: TcpListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let emitter = tokio::spawn(emit_wakes(store.clone()));
    let result = axum::serve(listener, api::router(store))
        .with_graceful_shutdown(shutdown)
        .await;
    emitter.abort();
    result
}

async fn emit_wakes(store: Store) {
    loop {
        if let Err(e) = store.emit_due_wakes().await {
            eprintln!("agent-post: emitting wakes: {e}");
        }
        tokio::time::sleep(EMIT_EVERY).await;
    }
}
