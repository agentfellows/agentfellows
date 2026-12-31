//! The supervisor: `fella supervise`, what macOS starts at login (or a
//! person runs with `fella up --foreground`). It starts each process once
//! the processes it names in `after` are ready, keeps it running, and stops
//! everything in reverse order when asked (RFC 0001).
//!
//! Everything that happens arrives as an `Event` on one channel: a process's
//! process ended, its readiness check answered or gave up, its pause
//! before starting again is over. One loop handles them in turn, so the
//! state lives in one place and needs no locks. Each start of a process has a
//! number, `run`; an event for an older run is stale and ignored.

use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::process::Command;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;

use crate::config::{Config, Process};
use crate::keystore;
use crate::model::NO_KEY;
use crate::places;
use crate::status::{self, PartStatus, State, Status};

/// A process that fails this many times within `GIVE_UP_WINDOW` is left
/// stopped, so a broken process does not restart forever.
const GIVE_UP_AFTER: usize = 5;
const GIVE_UP_WINDOW: Duration = Duration::from_secs(10 * 60);

/// How often a readiness check is asked while a process starts.
const READY_EVERY: Duration = Duration::from_millis(250);

/// The pause before the `n`th restart in the window: 1s, 2s, 4s, … up to
/// a minute. `FELLA_TEST_FAST` makes each second a hundredth, for tests.
fn pause(n: usize) -> Duration {
    let unit = if std::env::var_os("FELLA_TEST_FAST").is_some() {
        Duration::from_millis(10)
    } else {
        Duration::from_secs(1)
    };
    let factor = 1u32 << n.min(6);
    (unit * factor).min(unit * 60)
}

/// Set while `fella up --foreground` shows a start in its own words, so the
/// supervisor's lines do not mix with them.
pub static QUIET: AtomicBool = AtomicBool::new(false);

/// Writes a line to the supervisor's log, its standard error.
fn log(line: String) {
    if !QUIET.load(Ordering::Relaxed) {
        eprintln!("fella: {line}");
    }
}

enum Event {
    Exited {
        process: usize,
        run: u64,
        how: String,
        ok: bool,
    },
    Answered {
        process: usize,
        run: u64,
    },
    TimedOut {
        process: usize,
        run: u64,
    },
    Again {
        process: usize,
        run: u64,
    },
}

struct Slot {
    process: Process,
    status: PartStatus,
    run: u64,
    /// When it failed, within the window.
    failures: VecDeque<Instant>,
    /// fella stopped this start for not being ready in time. Its end is a
    /// failure however it exits: a program that stops cleanly when asked
    /// exits 0, which would otherwise read as ending by itself.
    timed_out: bool,
}

struct Supervisor {
    name: String,
    config_path: String,
    started: u64,
    slots: Vec<Slot>,
    tx: mpsc::UnboundedSender<Event>,
    status_file: PathBuf,
    log_dir: PathBuf,
    stopping: bool,
}

/// Runs the processes of `config` until the supervisor is told to stop
/// (SIGTERM, or Ctrl-C), then stops them.
pub async fn run(config: Config) -> Result<(), String> {
    let status_file = places::status_file(&config.name);
    if let Some(old) = status::read(&status_file)?
        && !old.ended
        && old.supervisor_pid != std::process::id()
        && status::alive(old.supervisor_pid)
    {
        return Err(format!(
            "{} is already run by another supervisor (process {})",
            config.name, old.supervisor_pid
        ));
    }
    let log_dir = places::log_dir(&config.name);
    std::fs::create_dir_all(&log_dir).map_err(|e| format!("{}: {e}", log_dir.display()))?;

    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut sup = Supervisor {
        name: config.name.clone(),
        config_path: config.path.display().to_string(),
        started: status::now(),
        slots: config
            .processes
            .into_iter()
            .map(|process| Slot {
                status: PartStatus {
                    name: process.name.clone(),
                    state: State::Waiting,
                    pid: None,
                    since: status::now(),
                    restarts: 0,
                    last_exit: None,
                    ready: process.ready.as_ref().map(|r| r.to_string()),
                    optional: process.optional,
                    note: None,
                },
                process,
                run: 0,
                failures: VecDeque::new(),
                timed_out: false,
            })
            .collect(),
        tx,
        status_file,
        log_dir,
        stopping: false,
    };
    log(format!(
        "{}: supervisor {} starting {} process(es)",
        sup.name,
        std::process::id(),
        sup.slots.len()
    ));
    let mut term = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
    let mut int = signal(SignalKind::interrupt()).map_err(|e| e.to_string())?;
    sup.save();
    sup.start_waiting();
    loop {
        // `select!` waits on all three and runs the branch of whichever
        // comes first.
        tokio::select! {
            Some(event) = rx.recv() => {
                sup.handle(event);
                sup.start_waiting();
            }
            _ = term.recv() => break,
            _ = int.recv() => break,
        }
    }
    sup.stop_all(&mut rx).await;
    Ok(())
}

impl Supervisor {
    /// Starts every waiting process whose `after` processes let it.
    fn start_waiting(&mut self) {
        if self.stopping {
            return;
        }
        for i in 0..self.slots.len() {
            if self.slots[i].status.state != State::Waiting {
                continue;
            }
            let clear = self.slots[i].process.after.iter().all(|name| {
                self.slots.iter().any(|s| {
                    &s.process.name == name
                        && (s.status.state.lets_others_start()
                            || (s.process.optional && s.status.state == State::Failed))
                })
            });
            if clear {
                self.start(i);
            }
        }
    }

    fn start(&mut self, i: usize) {
        let log_path = self
            .log_dir
            .join(format!("{}.log", self.slots[i].process.name));
        let slot = &mut self.slots[i];
        slot.run += 1;
        slot.timed_out = false;
        let run = slot.run;
        let process = slot.process.clone();
        // One that is missing does not keep the system from starting: a
        // person may add their key later, and `fella up` says it is missing.
        let secrets = process.secrets.iter().map(|(name, service)| {
            let kept = keystore::read(service, name);
            (name, kept.unwrap_or(NO_KEY.to_string()))
        });
        let secrets: Vec<(&String, String)> = secrets.collect();
        let log = OpenOptions::new().create(true).append(true).open(&log_path);
        let spawned = log
            .map_err(|e| format!("log {}: {e}", log_path.display()))
            .and_then(|mut log| {
                let _ = writeln!(
                    log,
                    "--- fella: starting {} (start {run}) ---",
                    process.name
                );
                let err = log.try_clone().map_err(|e| e.to_string())?;
                Command::new(&process.program)
                    .args(&process.args)
                    .current_dir(&process.dir)
                    .envs(process.env.iter().map(|(k, v)| (k, v)))
                    .envs(secrets)
                    .stdin(Stdio::null())
                    .stdout(log)
                    .stderr(err)
                    // Its own process group, so stopping it reaches the
                    // programs it starts too.
                    .process_group(0)
                    .spawn()
                    .map_err(|e| format!("could not start {}: {e}", process.program))
            });
        let mut child = match spawned {
            Ok(child) => child,
            Err(why) => {
                self.slots[i].status.note = Some(why.clone());
                self.ended(i, why, false);
                return;
            }
        };
        let pid = child.id();
        let state = if process.once || process.ready.is_some() {
            State::Starting
        } else {
            State::Running
        };
        self.set(i, state, pid, None);

        let tx = self.tx.clone();
        tokio::spawn(async move {
            let (how, ok) = match child.wait().await {
                Ok(s) => match (s.code(), s.signal()) {
                    (Some(code), _) => (format!("exit {code}"), code == 0),
                    (None, Some(sig)) => (format!("signal {sig}"), false),
                    _ => ("ended".to_string(), false),
                },
                Err(e) => (format!("lost: {e}"), false),
            };
            let _ = tx.send(Event::Exited {
                process: i,
                run,
                how,
                ok,
            });
        });
        if let Some(ready) = process.ready {
            let tx = self.tx.clone();
            let deadline = Instant::now() + process.ready_timeout;
            tokio::spawn(async move {
                while Instant::now() < deadline && !tx.is_closed() {
                    if ready.check().await {
                        let _ = tx.send(Event::Answered { process: i, run });
                        return;
                    }
                    tokio::time::sleep(READY_EVERY).await;
                }
                let _ = tx.send(Event::TimedOut { process: i, run });
            });
        }
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Exited {
                process,
                run,
                how,
                ok,
            } if run == self.slots[process].run => {
                self.slots[process].status.last_exit = Some(how.clone());
                self.ended(process, how, ok);
            }
            Event::Answered { process, run }
                if run == self.slots[process].run
                    && self.slots[process].status.state == State::Starting =>
            {
                let pid = self.slots[process].status.pid;
                self.set(process, State::Ready, pid, None);
            }
            Event::TimedOut { process, run }
                if run == self.slots[process].run
                    && self.slots[process].status.state == State::Starting =>
            {
                let secs = self.slots[process].process.ready_timeout.as_secs();
                self.slots[process].status.note = Some(format!("not ready after {secs}s"));
                self.slots[process].timed_out = true;
                // Its end arrives as an `Exited` event and counts as a failure.
                if let Some(pid) = self.slots[process].status.pid {
                    signal_group(pid, "-TERM");
                }
            }
            Event::Again { process, run }
                if run == self.slots[process].run
                    && self.slots[process].status.state == State::Restarting =>
            {
                self.start(process);
            }
            // An event for an older start of the process, or one that no
            // longer applies.
            _ => {}
        }
    }

    /// A process's program ended, well (`ok`) or not.
    fn ended(&mut self, i: usize, how: String, ok: bool) {
        if self.stopping {
            self.set(i, State::Stopped, None, None);
            return;
        }
        let ok = ok && !self.slots[i].timed_out;
        match (self.slots[i].process.once, ok) {
            (true, true) => self.set(i, State::Done, None, None),
            (false, true) => self.set(i, State::Exited, None, Some("ended by itself".into())),
            (_, false) => self.failed(i, how),
        }
    }

    fn failed(&mut self, i: usize, how: String) {
        let now = Instant::now();
        let slot = &mut self.slots[i];
        slot.failures.push_back(now);
        while slot
            .failures
            .front()
            .is_some_and(|t| now.duration_since(*t) > GIVE_UP_WINDOW)
        {
            slot.failures.pop_front();
        }
        let failures = slot.failures.len();
        // A reason set before the process ended (not ready in time, could
        // not start) says more than how it ended.
        let why = slot.status.note.take().unwrap_or(how);
        if failures >= GIVE_UP_AFTER {
            self.set(
                i,
                State::Failed,
                None,
                Some(format!(
                    "{why}; gave up after {GIVE_UP_AFTER} failures in 10 minutes"
                )),
            );
            return;
        }
        self.slots[i].status.restarts += 1;
        let wait = pause(failures - 1);
        let note = why;
        self.set(
            i,
            State::Restarting,
            None,
            Some(format!("{note}; again in {wait:?}")),
        );
        let tx = self.tx.clone();
        let run = self.slots[i].run;
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            let _ = tx.send(Event::Again { process: i, run });
        });
    }

    fn set(&mut self, i: usize, state: State, pid: Option<u32>, note: Option<String>) {
        let s = &mut self.slots[i].status;
        if s.state != state {
            s.since = status::now();
        }
        s.state = state;
        s.pid = pid;
        if note.is_some() || !matches!(state, State::Restarting | State::Failed) {
            s.note = note;
        }
        log(format!(
            "{}: {} {}{}",
            self.name,
            s.name,
            state.word(),
            s.note
                .as_deref()
                .map(|n| format!(" ({n})"))
                .unwrap_or_default()
        ));
        self.save();
    }

    /// Stops every running process, the last started first: TERM to its
    /// process group, then KILL if it is still there after its
    /// `stop_timeout`.
    async fn stop_all(&mut self, rx: &mut mpsc::UnboundedReceiver<Event>) {
        self.stopping = true;
        eprintln!("fella: {}: stopping", self.name);
        for i in (0..self.slots.len()).rev() {
            let Some(pid) = self.slots[i].status.pid else {
                if !matches!(
                    self.slots[i].status.state,
                    State::Done | State::Failed | State::Exited
                ) {
                    self.set(i, State::Stopped, None, None);
                }
                continue;
            };
            self.set(i, State::Stopping, Some(pid), None);
            signal_group(pid, "-TERM");
            let grace = self.slots[i].process.stop_timeout;
            if !self.wait_gone(i, rx, grace).await {
                signal_group(pid, "-KILL");
                self.wait_gone(i, rx, Duration::from_secs(3)).await;
            }
            if self.slots[i].status.state != State::Stopped {
                self.set(i, State::Stopped, None, Some("did not stop".into()));
            }
        }
        let mut status = self.snapshot();
        status.ended = true;
        if let Err(e) = status::write(&self.status_file, &status) {
            eprintln!("fella: {e}");
        }
        eprintln!("fella: {}: stopped", self.name);
    }

    /// Handles events until process `i` has ended, or `limit` passes.
    async fn wait_gone(
        &mut self,
        i: usize,
        rx: &mut mpsc::UnboundedReceiver<Event>,
        limit: Duration,
    ) -> bool {
        let deadline = tokio::time::Instant::now() + limit;
        while self.slots[i].status.pid.is_some() {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(event)) => self.handle(event),
                _ => return false,
            }
        }
        true
    }

    fn snapshot(&self) -> Status {
        Status {
            name: self.name.clone(),
            config: self.config_path.clone(),
            supervisor_pid: std::process::id(),
            started: self.started,
            ended: false,
            processes: self.slots.iter().map(|s| s.status.clone()).collect(),
        }
    }

    fn save(&self) {
        if let Err(e) = status::write(&self.status_file, &self.snapshot()) {
            eprintln!("fella: {e}");
        }
    }
}

/// Sends `sig` (`-TERM`, `-KILL`) to the process group led by `pid`,
/// through the `kill` program: a negative id names a group.
fn signal_group(pid: u32, sig: &str) {
    let _ = std::process::Command::new("kill")
        .args([sig, "--", &format!("-{pid}")])
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_double_up_to_a_minute() {
        let secs: Vec<u64> = (0..8).map(|n| pause(n).as_secs()).collect();
        assert_eq!(secs, [1, 2, 4, 8, 16, 32, 60, 60]);
    }
}
