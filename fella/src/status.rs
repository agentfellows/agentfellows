//! The status file: what the supervisor last knew of each process, written
//! whole after every change, so `fella status` and anything else on the
//! machine (an app's settings page, a menu bar) can read it without asking
//! the supervisor. JSON, because every language reads it.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Where a process is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Not started: the processes before it are not ready yet.
    Waiting,
    /// Started; its readiness check has not answered yet.
    Starting,
    /// Started and answering its readiness check.
    Ready,
    /// Started, and it has no readiness check.
    Running,
    /// A process run once that ended well.
    Done,
    /// Ended badly; started again after a pause.
    Restarting,
    /// Ended badly too often; left stopped until fella starts again.
    Failed,
    /// Ended by itself, well; a service that chose to stop.
    Exited,
    /// Being stopped by fella.
    Stopping,
    /// Stopped by fella.
    Stopped,
}

impl State {
    /// Whether the processes after it may start.
    pub fn lets_others_start(self) -> bool {
        matches!(self, State::Ready | State::Running | State::Done)
    }

    pub fn word(self) -> &'static str {
        match self {
            State::Waiting => "waiting",
            State::Starting => "starting",
            State::Ready => "ready",
            State::Running => "running",
            State::Done => "done",
            State::Restarting => "restarting",
            State::Failed => "failed",
            State::Exited => "exited",
            State::Stopping => "stopping",
            State::Stopped => "stopped",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartStatus {
    pub name: String,
    pub state: State,
    pub pid: Option<u32>,
    /// When it entered this state, in seconds since 1970.
    pub since: u64,
    pub restarts: u32,
    /// How it last ended: `exit 1`, `signal 9`.
    pub last_exit: Option<String>,
    /// Its readiness check, as written.
    pub ready: Option<String>,
    pub optional: bool,
    /// Why it is in this state, when that is not plain.
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub name: String,
    pub config: String,
    pub supervisor_pid: u32,
    pub started: u64,
    /// The supervisor has finished; the processes are as it left them.
    pub ended: bool,
    pub processes: Vec<PartStatus>,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Writes the status whole: to a temporary file first, then renamed over
/// the old one, so a reader never sees half of it.
pub fn write(path: &Path, status: &Status) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(status).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn read(path: &Path) -> Result<Option<Status>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Whether a process with this id is alive, asked with `kill -0`, which
/// sends nothing.
pub fn alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// A span of seconds in a few characters: `42s`, `5m`, `3h 20m`, `2d`.
pub fn ago(seconds: u64) -> String {
    match seconds {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => {
            let m = (s % 3600) / 60;
            if m == 0 {
                format!("{}h", s / 3600)
            } else {
                format!("{}h {m}m", s / 3600)
            }
        }
        s => format!("{}d", s / 86_400),
    }
}

/// The status as a table, for `fella status`.
pub fn render(status: &Status, running: bool, now: u64) -> String {
    let mut out = String::new();
    let head = if running {
        format!(
            "{}: running for {} (supervisor {})\n\n",
            status.name,
            ago(now.saturating_sub(status.started)),
            status.supervisor_pid
        )
    } else {
        format!("{}: not running; as it was left:\n\n", status.name)
    };
    out.push_str(&head);
    let width = status
        .processes
        .iter()
        .map(|p| p.name.len())
        .max()
        .unwrap_or(0)
        // At least as wide as its heading, PROCESS.
        .max(7);
    out.push_str(&format!(
        "{:<width$}  {:<10}  {:>7}  {:>8}  {:>8}  {}\n",
        "PROCESS", "STATE", "PID", "FOR", "RESTARTS", "NOTE"
    ));
    for p in &status.processes {
        let mut note = p.note.clone().unwrap_or_default();
        if p.optional && note.is_empty() && !p.state.lets_others_start() {
            note = "optional".into();
        }
        if let Some(e) = &p.last_exit
            && matches!(p.state, State::Restarting | State::Failed | State::Exited)
        {
            note = if note.is_empty() {
                e.clone()
            } else {
                format!("{e}; {note}")
            };
        }
        out.push_str(&format!(
            "{:<width$}  {:<10}  {:>7}  {:>8}  {:>8}  {}\n",
            p.name,
            p.state.word(),
            p.pid.map(|n| n.to_string()).unwrap_or("-".into()),
            ago(now.saturating_sub(p.since)),
            p.restarts,
            note
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_read_at_a_glance() {
        assert_eq!(ago(5), "5s");
        assert_eq!(ago(125), "2m");
        assert_eq!(ago(3600), "1h");
        assert_eq!(ago(3600 * 3 + 60 * 20), "3h 20m");
        assert_eq!(ago(86_400 * 2 + 5), "2d");
    }

    #[test]
    fn the_table_says_why_a_process_is_down() {
        let process = |name: &str, state, last_exit: Option<&str>, optional| PartStatus {
            name: name.into(),
            state,
            pid: None,
            since: 100,
            restarts: 4,
            last_exit: last_exit.map(str::to_string),
            ready: None,
            optional,
            note: None,
        };
        let s = Status {
            name: "demo".into(),
            config: "/x/fella.toml".into(),
            supervisor_pid: 7,
            started: 40,
            ended: false,
            processes: vec![
                process("db", State::Ready, None, false),
                process("models", State::Failed, Some("exit 1"), true),
            ],
        };
        let t = render(&s, true, 160);
        assert!(t.starts_with("demo: running for 2m (supervisor 7)"), "{t}");
        assert!(t.contains("models   failed"), "{t}");
        assert!(t.contains("exit 1; optional"), "{t}");
        assert!(render(&s, false, 160).contains("not running"));
    }
}
