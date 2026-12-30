//! `fella update`: moves a running system to a new version, and back again
//! if the new one does not come up (RFC 0002).
//!
//! Each version is a whole folder, with its own system file, under the
//! system's `versions` folder; a link beside it, `current`, names the one
//! that runs, and the system is started from `current/fella.toml`. An
//! update proves the new version runs, asks the running one to drain and
//! back up, stops the system, moves the link, and starts it again. When
//! the new version is not up and healthy in time, the link moves back and
//! the old version starts again. What drain, backup, check and resume
//! mean is the application's: fella only runs the commands its system file
//! names, at the right moment.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::json;

use crate::config::{self, Config};
use crate::{launchd, places, status};

/// Where one system's versions live: `<app>/versions/<version>/` and the
/// link `<app>/current`.
#[derive(Debug)]
struct Layout {
    versions: PathBuf,
    current: PathBuf,
}

impl Layout {
    /// The layout a new version's folder belongs to: its parent must be
    /// called `versions`.
    fn of(new_dir: &Path) -> Result<Layout, String> {
        let versions = new_dir
            .parent()
            .filter(|p| p.file_name().is_some_and(|n| n == "versions"))
            .ok_or_else(|| {
                format!(
                    "{}: a version's folder belongs in a folder called versions, as app/versions/1.2.0",
                    new_dir.display()
                )
            })?;
        let app = versions.parent().unwrap_or(Path::new("/"));
        Ok(Layout {
            versions: versions.to_path_buf(),
            current: app.join("current"),
        })
    }

    /// The folder `current` names, if there is one yet.
    fn current_dir(&self) -> Option<PathBuf> {
        let target = std::fs::read_link(&self.current).ok()?;
        Some(match target.is_absolute() {
            true => target,
            false => self.current.parent()?.join(target),
        })
    }

    /// The system file as the system is started from: through the link, so
    /// the operating system's login item never needs changing.
    fn current_config(&self) -> PathBuf {
        self.current.join("fella.toml")
    }

    /// Points `current` at `dir` in one step: a new link is made beside it
    /// and renamed over it, so there is no moment without one.
    fn switch(&self, dir: &Path) -> Result<(), String> {
        let name = dir.file_name().ok_or("a version needs a folder name")?;
        let target = Path::new("versions").join(name);
        let next = self.current.with_extension("next");
        let _ = std::fs::remove_file(&next);
        std::os::unix::fs::symlink(&target, &next)
            .map_err(|e| format!("{}: {e}", next.display()))?;
        std::fs::rename(&next, &self.current)
            .map_err(|e| format!("{}: {e}", self.current.display()))
    }
}

/// What a step's command is told: the versions involved and, for resume,
/// how the update ended.
#[derive(Clone)]
struct Context {
    from: String,
    to: String,
    outcome: Option<&'static str>,
    error: String,
}

fn name_of(dir: &Path) -> String {
    dir.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

pub fn run(new_dir: &Path) -> Result<(), String> {
    let new_dir = std::path::absolute(new_dir).map_err(|e| e.to_string())?;
    let layout = Layout::of(&new_dir)?;
    let new = config::load(&new_dir.join("fella.toml"))?;
    let old_dir = layout.current_dir();
    if old_dir.as_deref() == Some(new_dir.as_path()) {
        println!("{} already runs {}", new.name, name_of(&new_dir));
        return Ok(());
    }
    let old = match &old_dir {
        Some(_) => Some(config::load(&layout.current_config())?),
        None => None,
    };
    if let Some(old) = &old
        && old.name != new.name
    {
        return Err(format!(
            "the new version is called {}, the running one {}",
            new.name, old.name
        ));
    }
    let mut cx = Context {
        from: old_dir.as_deref().map(name_of).unwrap_or_default(),
        to: name_of(&new_dir),
        outcome: None,
        error: String::new(),
    };

    step("prepare", &new, &new.update.prepare, &cx)
        .map_err(|e| format!("{e}; nothing was changed"))?;

    // The running version drains and backs up before anything stops.
    let mut by_launchd = cfg!(target_os = "macos");
    if let Some(old) = &old {
        if crate::current(old)?.is_none() {
            return Err(format!(
                "{} is not running: start it with fella up -c {}, so it can drain and back up before the update",
                old.name,
                layout.current_config().display()
            ));
        }
        by_launchd = cfg!(target_os = "macos") && launchd::loaded(&old.name);
        for (what, command) in [("drain", &old.update.drain), ("backup", &old.update.backup)] {
            if let Err(e) = step(what, old, command, &cx) {
                cx.outcome = Some("abandoned");
                cx.error = e.clone();
                if let Err(e) = step("resume", old, &old.update.resume, &cx) {
                    eprintln!("fella: {e}");
                }
                record(old, &cx);
                return Err(format!(
                    "{e}; the update was abandoned, nothing was changed"
                ));
            }
        }
        crate::down(old)?;
    }

    layout.switch(&new_dir)?;
    match start_and_check(&layout, by_launchd) {
        Ok(started) => {
            cx.outcome = Some("updated");
            if let Err(e) = step("resume", &started, &started.update.resume, &cx) {
                eprintln!("fella: {e}");
            }
            record(&started, &cx);
            prune(&layout, &new_dir, started.update.keep);
            println!("{} now runs {}", started.name, cx.to);
            Ok(())
        }
        Err(e) => {
            let Some(old_dir) = old_dir else {
                return Err(format!("{e}; the first version did not come up"));
            };
            eprintln!("fella: {e}; going back to {}", cx.from);
            if let Ok(c) = config::load(&layout.current_config())
                && let Err(e) = crate::down(&c)
            {
                eprintln!("fella: {e}");
            }
            layout.switch(&old_dir)?;
            cx.outcome = Some("rolled_back");
            cx.error = e.clone();
            let back = start_and_check(&layout, by_launchd).map_err(|again| {
                format!(
                    "{e}; then {} did not come up either: {again}; see fella logs",
                    cx.from
                )
            })?;
            if let Err(e) = step("resume", &back, &back.update.resume, &cx) {
                eprintln!("fella: {e}");
            }
            record(&back, &cx);
            Err(format!("{e}; went back to {}, which runs again", cx.from))
        }
    }
}

/// Starts the system from the `current` link and waits until it is up,
/// then runs its check. Returns the system file it started.
fn start_and_check(layout: &Layout, by_launchd: bool) -> Result<Config, String> {
    let config = config::load(&layout.current_config())?;
    let began = status::now();
    start(&config, by_launchd)?;
    crate::begin::wait_until_up(&config, began, config.update.wait)?;
    let cx = Context {
        from: String::new(),
        to: String::new(),
        outcome: None,
        error: String::new(),
    };
    step("check", &config, &config.update.check, &cx)?;
    Ok(config)
}

/// Starts the supervisor the way the system was running: as the login
/// item on macOS, or otherwise in the background, its output in fella's
/// own log.
fn start(config: &Config, by_launchd: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if by_launchd {
        return launchd::install(config, &exe);
    }
    use std::os::unix::process::CommandExt;
    let dir = places::log_dir(&config.name);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("fella.log"))
        .map_err(|e| e.to_string())?;
    Command::new(exe)
        .args(["supervise", "--config"])
        .arg(&config.path)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        // A group of its own, so it outlives this command.
        .process_group(0)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("starting the supervisor: {e}"))
}

/// Runs one step's command, if the system file names one, with the processes'
/// shared environment and what the update is.
fn step(what: &str, config: &Config, command: &[String], cx: &Context) -> Result<(), String> {
    let Some((program, args)) = command.split_first() else {
        return Ok(());
    };
    println!("{}: {what}", config.name);
    let dir = config.path.parent().unwrap_or(Path::new("/"));
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        .envs(config.env.iter().cloned())
        .env("FELLA_UPDATE_FROM", &cx.from)
        .env("FELLA_UPDATE_TO", &cx.to);
    if let Some(outcome) = cx.outcome {
        cmd.env("FELLA_UPDATE_OUTCOME", outcome)
            .env("FELLA_UPDATE_ERROR", &cx.error);
    }
    let status = cmd
        .status()
        .map_err(|e| format!("{what}: {program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{what} failed ({status})"))
    }
}

/// Adds the update to the system's history, `updates.jsonl` beside its
/// status file: one JSON object a line, for people and other programs.
fn record(config: &Config, cx: &Context) {
    let line = json!({
        "at": status::now(),
        "from": cx.from,
        "to": cx.to,
        "outcome": cx.outcome,
        "error": cx.error,
    });
    let dir = places::state_dir(&config.name);
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("updates.jsonl"))
    {
        use std::io::Write;
        let _ = writeln!(f, "{line}");
    }
}

/// Removes old versions past the newest `keep`, never the current one.
/// A version's age is when its system file was written.
fn prune(layout: &Layout, current: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(&layout.versions) else {
        return;
    };
    let mut old: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p != current)
        .map(|p| {
            let made = std::fs::metadata(p.join("fella.toml"))
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            (made, p)
        })
        .collect();
    // Newest first; everything after the first `keep` goes.
    old.sort_by_key(|(made, _)| std::cmp::Reverse(*made));
    for (_, dir) in old.into_iter().skip(keep) {
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => println!("removed the old version {}", name_of(&dir)),
            Err(e) => eprintln!("fella: removing {}: {e}", dir.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_lives_in_a_versions_folder() {
        let l = Layout::of(Path::new("/apps/desk/versions/1.2.0")).unwrap();
        assert_eq!(l.current, PathBuf::from("/apps/desk/current"));
        assert_eq!(
            l.current_config(),
            PathBuf::from("/apps/desk/current/fella.toml")
        );
        assert!(
            Layout::of(Path::new("/apps/desk/1.2.0"))
                .unwrap_err()
                .contains("folder called versions")
        );
    }

    #[test]
    fn the_link_moves_in_one_step_and_old_versions_are_pruned() {
        let root = std::env::temp_dir().join(format!("fella-update-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let versions = root.join("versions");
        for (i, v) in ["a", "b", "c", "d", "e"].iter().enumerate() {
            std::fs::create_dir_all(versions.join(v)).unwrap();
            let file = versions.join(v).join("fella.toml");
            std::fs::write(&file, "").unwrap();
            // Written a second apart, oldest first.
            let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000 + i as u64);
            std::fs::File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
        let l = Layout::of(&versions.join("e")).unwrap();
        l.switch(&versions.join("d")).unwrap();
        assert_eq!(l.current_dir(), Some(versions.join("d")));
        l.switch(&versions.join("e")).unwrap();
        assert_eq!(l.current_dir(), Some(versions.join("e")));
        prune(&l, &versions.join("e"), 2);
        let mut left: Vec<String> = std::fs::read_dir(&versions)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["c", "d", "e"],
            "the current one and the two newest before it"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
