//! `fella invite NAME` runs the system's `fella-server` with the settings
//! `fella up` gives it, so the invite link uses the console's address from
//! the system file. A stand-in `fella-server`, a shell script, prints what
//! it was given.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

/// A folder of its own, removed when the test ends.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn invite_runs_the_server_with_the_systems_settings() {
    let dir =
        Scratch(std::env::temp_dir().join(format!("fella-test-invite-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir_all(dir.0.join("env")).unwrap();

    let server = dir.0.join("fella-server");
    std::fs::write(
        &server,
        "#!/bin/sh\necho \"$1|$2|$FELLA_ORIGIN|$FELLA_DATABASE_URL\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        dir.0.join("env/server"),
        "FELLA_DATABASE_URL=postgres://from-the-env-file\n",
    )
    .unwrap();
    std::fs::write(
        dir.0.join("fella.toml"),
        format!(
            r#"name = "desk"

[env]
FELLA_ORIGIN = "http://localhost:7081"

[[process]]
name = "migrate"
run = ["{}", "migrate"]
once = true

[[process]]
name = "server"
run = ["{}", "serve"]
env_files = ["env/server"]
"#,
            server.display(),
            server.display()
        ),
    )
    .unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_fella"))
        .args(["invite", "Sam Rivera", "-c"])
        .arg(dir.0.join("fella.toml"))
        .env_remove("FELLA_ORIGIN")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        stdout.trim(),
        "invite|Sam Rivera|http://localhost:7081|postgres://from-the-env-file"
    );
}
