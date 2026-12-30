//! What a new person meets first: `fella init` with no folder named, and the
//! commands typed in the wrong folder. No Docker is needed: `init` only
//! writes files.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A folder of its own, removed when the test ends. In `/tmp`, as the
/// broker's socket needs a short path.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = PathBuf::from(format!("/tmp/ff-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        // `init` looks for the programs it names on the PATH.
        for program in ["fella-server", "fella-broker", "aw"] {
            std::fs::write(dir.join("bin").join(program), "").unwrap();
        }
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs `fella` in `at`; whether it went well, and all it said.
fn fella(root: &Path, at: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_fella"))
        .args(args)
        .current_dir(at)
        .env_remove("FELLA_CONFIG")
        .env("FELLA_HOME", root.join("home"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .output()
        .unwrap();
    let said = [out.stdout, out.stderr].concat();
    (out.status.success(), String::from_utf8(said).unwrap())
}

#[test]
fn a_new_system_goes_in_the_folder_the_person_is_in() {
    let root = Scratch::new("init");
    let (ok, said) = fella(&root.0, &root.0, &["init"]);
    assert!(ok, "{said}");
    assert!(root.0.join("my-desk/fella.toml").exists());
    assert!(said.contains("cd my-desk"), "{said}");
}

#[test]
fn a_command_in_the_wrong_folder_says_where_to_go() {
    let root = Scratch::new("wrong");
    let (ok, said) = fella(&root.0, &root.0, &["logs", "postgres"]);
    assert!(!ok);
    assert!(said.contains("no fella.toml in this folder"), "{said}");

    // Once a system has run, the whole command is given.
    fella(&root.0, &root.0, &["init"]);
    let toml = root.0.join("my-desk/fella.toml");
    let state = root.0.join("home/state/my-desk");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("status.json"),
        format!(
            r#"{{"name":"my-desk","config":"{}","supervisor_pid":1,"started":1,"ended":true,"processes":[]}}"#,
            toml.display()
        ),
    )
    .unwrap();
    let (_, said) = fella(&root.0, &root.0, &["logs", "postgres"]);
    let folder = root.0.join("my-desk");
    let whole = format!("fella logs postgres -c {}", folder.display());
    assert!(said.contains(&whole), "{said}");

    // And `-c` takes that folder.
    let (ok, said) = fella(
        &root.0,
        &root.0,
        &["status", "-c", folder.to_str().unwrap()],
    );
    assert!(ok, "{said}");
}
