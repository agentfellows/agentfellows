//! What the application plugs in: the executor that runs agents, and the
//! shifts it is given.

use std::future::Future;
use std::time::{Duration, SystemTime};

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
    /// The lane the shift runs on: empty for the agent's own lane.
    pub lane: String,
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
    /// The agent is waiting for something, such as an approval, named by a
    /// key the executor chooses (`approval:post-42`). The shift ends, holding
    /// no slot. [`crate::Runtime::signal`] with the key wakes the agent with
    /// source `signal` and the reason `{"wait": key, "payload": payload}`. If
    /// no signal comes within `timeout`, the agent is woken with source
    /// `timeout` and the reason `{"wait": key}`. A signal sent before the
    /// wait began is kept, and taken at once.
    ///
    /// One wait per key is open at a time. An agent waiting again on a key
    /// it already waits on moves that wait to this shift; a key another
    /// agent waits on fails the shift.
    WaitForSignal {
        key: String,
        timeout: Option<Duration>,
    },
    /// The agent wants to run again at `at` ("wake me in two hours"). The
    /// shift ends, and the agent is woken then with source `timer` and this
    /// reason. A later `WaitUntil` from the same agent moves the time.
    WaitUntil { at: SystemTime, reason: Value },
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

/// The gate's answer.
#[derive(Clone, Debug)]
pub enum Decision {
    /// Let the shift run.
    Allow,
    /// Stop the shift. Its wakes count as answered, and the reason is recorded.
    Refuse { reason: String },
    /// Put the shift off until `at`, when the gate is asked again. The shift
    /// holds no running slot while it waits, and its wakes carry over to the
    /// agent's next shift, with any that arrive meanwhile. A wake that
    /// arrives meanwhile starts a shift of its own, which asks the gate
    /// again: a gate that means to keep the agent off until `at` says
    /// `RetryAt` again.
    RetryAt { at: SystemTime, reason: String },
}

/// Asked before every shift. The application implements this, or uses
/// [`AllowAll`].
///
/// An error fails the shift, with the error's text on the record. A shift
/// that a worker takes over after a crash is not asked again if the gate
/// had already allowed it.
pub trait Gate: Send + Sync + 'static {
    fn decide(&self, shift: &Shift) -> impl Future<Output = Result<Decision, String>> + Send;
}

/// A gate that lets every shift run. It makes agent-shift a scheduler with
/// no safeguard: use it only where nothing needs refusing.
#[derive(Clone, Copy, Debug, Default)]
pub struct AllowAll;

impl Gate for AllowAll {
    async fn decide(&self, _shift: &Shift) -> Result<Decision, String> {
        Ok(Decision::Allow)
    }
}
