//! Where fella keeps a system's status and logs. On macOS, where the
//! system's own conventions put them; elsewhere, under the XDG state
//! folder. `FELLA_HOME` moves both, for tests and for anyone who wants
//! them in one place.

use std::path::PathBuf;

/// The home folder, or an empty path when `HOME` is not set.
pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// The status file and other state of the system called `name`.
pub fn state_dir(name: &str) -> PathBuf {
    if let Some(root) = std::env::var_os("FELLA_HOME") {
        return PathBuf::from(root).join("state").join(name);
    }
    if cfg!(target_os = "macos") {
        home().join("Library/Application Support/fella").join(name)
    } else {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .unwrap_or(home().join(".local/state"))
            .join("fella")
            .join(name)
    }
}

/// One log file a process, and `fella.log` for the supervisor itself.
pub fn log_dir(name: &str) -> PathBuf {
    if let Some(root) = std::env::var_os("FELLA_HOME") {
        return PathBuf::from(root).join("logs").join(name);
    }
    if cfg!(target_os = "macos") {
        home().join("Library/Logs/fella").join(name)
    } else {
        state_dir(name).join("logs")
    }
}

pub fn status_file(name: &str) -> PathBuf {
    state_dir(name).join("status.json")
}
