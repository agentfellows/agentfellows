//! Switches the system tests use to simulate crashes. They exist only with
//! the `test-hooks` feature; in a normal build every function here does
//! nothing and compiles away.

/// Ends the process at a named point if `AGENT_SHIFT_KILL_AT` names it.
/// `abort()` runs no destructors, as a crash would.
#[cfg(feature = "test-hooks")]
pub(crate) fn kill_point(name: &str) {
    if std::env::var("AGENT_SHIFT_KILL_AT").as_deref() == Ok(name) {
        println!("kill point {name}");
        std::process::abort();
    }
}

#[cfg(not(feature = "test-hooks"))]
pub(crate) fn kill_point(_name: &str) {}

/// Whether to stop renewing leases, as a worker that is paused or cut off
/// from the database would.
#[cfg(feature = "test-hooks")]
pub(crate) fn no_heartbeat() -> bool {
    std::env::var("AGENT_SHIFT_TEST_NO_HEARTBEAT").is_ok()
}

#[cfg(not(feature = "test-hooks"))]
pub(crate) fn no_heartbeat() -> bool {
    false
}
