//! What the application plugs in: the executor that runs agents, and the
//! shifts it is given.

use std::future::Future;

use serde_json::Value;

/// One run of one agent, as the executor sees it.
#[derive(Clone, Debug)]
pub struct Shift {
    /// The shift's key. It is stored before anything runs and is the same on
    /// every attempt, after any crash or restore, so the executor can use it
    /// to make a repeated run harmless.
    pub key: String,
    /// The agent the shift is for.
    pub agent: String,
    /// 1 on the first run; higher when another worker took the shift over.
    pub attempt: i32,
    /// The wakes this shift answers, oldest first.
    pub wakes: Vec<ReceivedWake>,
}

/// A wake as a shift receives it.
#[derive(Clone, Debug)]
pub struct ReceivedWake {
    pub source: String,
    pub reason: Value,
    pub key: Option<String>,
}

/// How a shift ended.
#[derive(Clone, Debug)]
pub enum Outcome {
    /// The shift finished its work. The value is kept on the record.
    Done(Value),
    /// The shift could not finish. Retrying is the application's choice: it
    /// wakes the agent again.
    Failed(String),
}

/// Runs agents. The application implements this.
///
/// `run` may be called again for the same shift after a crash, with the
/// same key, so a repeated call must be harmless. Its future may also be
/// dropped at any await point, which cancels it, when the shift is lost or
/// cancelled; `stop` is then called so the executor can stop anything it
/// started outside this process.
///
/// The methods return `impl Future + Send`, which means an implementation
/// can simply write `async fn run(...)`.
pub trait Executor: Send + Sync + 'static {
    fn run(&self, shift: Shift) -> impl Future<Output = Result<Outcome, String>> + Send;

    /// Stops a shift's run that was dropped. The default does nothing.
    fn stop(&self, key: &str) -> impl Future<Output = ()> + Send {
        let _ = key;
        async {}
    }
}
