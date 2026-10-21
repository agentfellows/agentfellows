//! Starting at login on macOS: a launchd agent in the person's own
//! session (ADR 0003). `fella up` writes its property list and loads it;
//! launchd then runs `fella supervise`, starts it again at every login,
//! and again if it crashes. `fella down` unloads it and removes the file,
//! so a stopped system stays stopped across restarts.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::config::Config;
use crate::places;

/// The agent's label: `dev.agentfellows.fella.<name>`.
pub fn label(name: &str) -> String {
    format!("dev.agentfellows.fella.{name}")
}

pub fn plist_path(name: &str) -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join("Library/LaunchAgents")
        .join(format!("{}.plist", label(name)))
}

/// The person's numeric user id, for launchd's `gui/<uid>` domain.
fn uid() -> Result<String, String> {
    let out = Command::new("id")
        .arg("-u")
        .output()
        .map_err(|e| format!("id -u: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Whether launchd has the agent loaded.
pub fn loaded(name: &str) -> bool {
    let Ok(uid) = uid() else { return false };
    Command::new("launchctl")
        .args(["print", &format!("gui/{uid}/{}", label(name))])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Writes the agent's property list and loads it, which starts it.
pub fn install(config: &Config, exe: &Path) -> Result<(), String> {
    let path = plist_path(&config.name);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let log_dir = places::log_dir(&config.name);
    std::fs::create_dir_all(&log_dir).map_err(|e| format!("{}: {e}", log_dir.display()))?;
    // launchd starts agents with a bare environment: the PATH of the
    // shell that ran `fella up` comes along, so parts find their programs.
    let mut env = vec![
        (
            "PATH".to_string(),
            std::env::var("PATH").unwrap_or_default(),
        ),
        (
            "HOME".to_string(),
            std::env::var("HOME").unwrap_or_default(),
        ),
    ];
    if let Ok(root) = std::env::var("FELLA_HOME") {
        env.push(("FELLA_HOME".into(), root));
    }
    // So does the language: with none, some programs fail at startup on
    // macOS (Postgres: "postmaster became multithreaded during startup").
    let mut locale = false;
    for name in ["LANG", "LC_ALL", "LC_CTYPE"] {
        if let Ok(value) = std::env::var(name)
            && !value.is_empty()
        {
            env.push((name.to_string(), value));
            locale = true;
        }
    }
    if !locale {
        env.push(("LANG".into(), "en_US.UTF-8".into()));
    }
    let text = plist(
        &label(&config.name),
        exe,
        &config.path,
        &log_dir.join("fella.log"),
        &env,
    );
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    let out = Command::new("launchctl")
        .args([
            "bootstrap",
            &format!("gui/{}", uid()?),
            &path.display().to_string(),
        ])
        .output()
        .map_err(|e| format!("launchctl: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "launchctl bootstrap: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

/// Unloads the agent, which stops the supervisor and so every part, and
/// removes its property list.
pub fn remove(name: &str) -> Result<(), String> {
    let out = Command::new("launchctl")
        .args(["bootout", &format!("gui/{}/{}", uid()?, label(name))])
        .output()
        .map_err(|e| format!("launchctl: {e}"))?;
    let path = plist_path(name);
    let _ = std::fs::remove_file(&path);
    if !out.status.success() && loaded(name) {
        return Err(format!(
            "launchctl bootout: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

/// The property list. `KeepAlive` with `SuccessfulExit` false starts the
/// supervisor again only when it ends badly: after `fella down` it ends
/// well and stays down.
fn plist(label: &str, exe: &Path, config: &Path, log: &Path, env: &[(String, String)]) -> String {
    let mut vars = String::new();
    for (k, v) in env {
        vars.push_str(&format!(
            "\t\t<key>{}</key>\n\t\t<string>{}</string>\n",
            xml(k),
            xml(v)
        ));
    }
    let dir = config.parent().unwrap_or(Path::new("/"));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{label}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{exe}</string>
		<string>supervise</string>
		<string>--config</string>
		<string>{config}</string>
	</array>
	<key>WorkingDirectory</key>
	<string>{dir}</string>
	<key>EnvironmentVariables</key>
	<dict>
{vars}	</dict>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<dict>
		<key>SuccessfulExit</key>
		<false/>
	</dict>
	<key>ExitTimeOut</key>
	<integer>90</integer>
	<key>StandardOutPath</key>
	<string>{log}</string>
	<key>StandardErrorPath</key>
	<string>{log}</string>
</dict>
</plist>
"#,
        label = xml(label),
        exe = xml(&exe.display().to_string()),
        config = xml(&config.display().to_string()),
        dir = xml(&dir.display().to_string()),
        log = xml(&log.display().to_string()),
    )
}

/// Text as XML needs it.
fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_property_list_runs_the_supervisor_and_escapes_text() {
        let p = plist(
            "dev.agentfellows.fella.demo",
            Path::new("/usr/local/bin/fella"),
            Path::new("/Users/a/R&D/fella.toml"),
            Path::new("/Users/a/Library/Logs/fella/demo/fella.log"),
            &[("PATH".into(), "/bin:/usr/bin".into())],
        );
        assert!(p.contains("<string>supervise</string>"));
        assert!(p.contains("<string>/Users/a/R&amp;D/fella.toml</string>"));
        assert!(
            p.contains("<string>/Users/a/R&amp;D</string>"),
            "the file's folder is the working directory"
        );
        assert!(p.contains("<key>SuccessfulExit</key>\n\t\t<false/>"));
        assert!(p.contains("<key>PATH</key>\n\t\t<string>/bin:/usr/bin</string>"));
        assert_eq!(label("demo"), "dev.agentfellows.fella.demo");
    }
}
