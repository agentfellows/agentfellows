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

#[test]
fn the_system_file_can_be_named_before_the_command() {
    let root = Scratch::new("before");
    fella(&root.0, &root.0, &["init"]);
    let (ok, said) = fella(&root.0, &root.0, &["-c", "my-desk", "status"]);
    assert!(ok, "{said}");
    // Nothing that is not a command sends it round in circles.
    let (ok, _) = fella(&root.0, &root.0, &["-c", "-c", "-c"]);
    assert!(!ok);
}

/// Programs that stand in for Docker and for the system's store of keys, on a
/// Mac and on Linux, so no test touches the person's own. A key is kept in the
/// file `store/SERVICE`.
fn stand_ins(root: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let store = root.join("store");
    std::fs::create_dir_all(&store).unwrap();
    let store = store.display();
    let security = format!(
        r#"#!/bin/sh
case $1 in
default-keychain) exit 0 ;;
-i) eval "set -- $(cat)"; printf %s "$8" >"{store}/$4" ;;
find-generic-password) cat "{store}/$3" ;;
delete-generic-password) rm "{store}/$3" ;;
esac
"#
    );
    let secret_tool = format!(
        r#"#!/bin/sh
case $1 in
store) cat >"{store}/$5" ;;
lookup) [ ! -f "{store}/$3" ] || cat "{store}/$3" ;;
clear) rm "{store}/$3" ;;
esac
"#
    );
    for (name, text) in [
        ("docker", "#!/bin/sh\n"),
        ("security", &security),
        ("secret-tool", &secret_tool),
        // The provider, which takes any key but one.
        (
            "curl",
            "#!/bin/sh\nif grep -q 'x-api-key: wrong'; then printf '{\"error\":{\"message\":\"invalid x-api-key\"}}\\n401'; else printf '{}\\n200'; fi\n",
        ),
    ] {
        let at = root.join("bin").join(name);
        std::fs::write(&at, text).unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// Runs `fella` in a terminal of its own, made by Python's `pty`, as the
/// standard library has none, and types `answers`, each once a question's
/// `›` shows. Whether it went well, and all it said.
fn typing(root: &Path, at: &Path, args: &[&str], answers: &[&str]) -> (bool, String) {
    let typist = r#"
import os, pty, sys, time
answers = sys.argv[1].split("|")
pid, fd = pty.fork()
if pid == 0:
    os.execv(sys.argv[2], sys.argv[2:])
said = asked = b""
while True:
    try:
        new = os.read(fd, 65536)
    except OSError:
        break
    if not new:
        break
    said += new
    asked += new
    if "›".encode() in asked and answers:
        asked = b""
        time.sleep(0.5)
        os.write(fd, answers.pop(0).encode() + b"\n")
os.write(1, said)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
"#;
    let out = Command::new("python3")
        .args([
            "-c",
            typist,
            &answers.join("|"),
            env!("CARGO_BIN_EXE_fella"),
        ])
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
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    (out.status.success(), said)
}

/// The one key in the stand-in store.
fn kept(root: &Path) -> String {
    let mut files = std::fs::read_dir(root.join("store")).unwrap();
    std::fs::read_to_string(files.next().unwrap().unwrap().path()).unwrap()
}

/// The questions, without starting the system: `scripts/test-first-start.sh`
/// does that, with the real programs.
const INIT: &[&str] = &["init", "--no-start"];

#[test]
fn a_wrong_key_or_a_folder_in_use_is_asked_again() {
    let root = Scratch::new("again");
    stand_ins(&root.0);
    std::fs::create_dir_all(root.0.join("used")).unwrap();
    std::fs::write(root.0.join("used/fella.toml"), "").unwrap();
    let answers = [
        "used",
        "Not A Name",
        "desk",
        "",
        "",
        "wrong",
        "sk-ant-right",
    ];
    let (ok, said) = typing(&root.0, &root.0, INIT, &answers);
    assert!(ok, "{said}");
    assert!(
        said.contains("Anthropic did not accept this key: invalid x-api-key"),
        "{said}"
    );
    assert_eq!(kept(&root.0), "sk-ant-right");
}

#[test]
fn init_asks_a_person_for_a_folder_a_model_and_a_key_and_no_more() {
    let root = Scratch::new("asks");
    stand_ins(&root.0);
    let (ok, said) = typing(&root.0, &root.0, INIT, &["desk", "", "", "sk-ant-secret1"]);
    assert!(ok, "{said}");
    assert_eq!(said.matches('◆').count(), 4, "{said}");
    assert!(!said.contains("sk-ant-secret1"), "the key shows: {said}");
    assert_eq!(kept(&root.0), "sk-ant-secret1");
    let desk = root.0.join("desk");
    for file in ["env/agent-workspace", "fella.toml", "app.env"] {
        let text = std::fs::read_to_string(desk.join(file)).unwrap();
        assert!(!text.contains("sk-ant-secret1"), "{file}");
    }

    // `fella key` changes it, and takes it away.
    let (ok, said) = typing(&root.0, &desk, &["key"], &["sk-ant-secret2"]);
    assert!(ok && !said.contains("sk-ant-secret2"), "{said}");
    assert_eq!(kept(&root.0), "sk-ant-secret2");
    let (ok, said) = fella(&root.0, &desk, &["key", "--forget"]);
    assert!(ok, "{said}");
    let left = std::fs::read_dir(root.0.join("store")).unwrap().count();
    assert_eq!(left, 0);
}

#[test]
fn a_key_from_any_other_provider_goes_to_the_address_given() {
    let root = Scratch::new("other");
    stand_ins(&root.0);
    let answers = [
        "desk",
        "another",
        "https://api.example.com/v1/",
        "model-x",
        "key-of-another",
    ];
    let (ok, said) = typing(&root.0, &root.0, INIT, &answers);
    assert!(ok, "{said}");
    let system = std::fs::read_to_string(root.0.join("desk/fella.toml")).unwrap();
    assert!(
        system.contains(r#""--upstream", "https://api.example.com""#),
        "{system}"
    );
    let app = std::fs::read_to_string(root.0.join("desk/app.env")).unwrap();
    assert!(app.contains("FELLA_MODEL=model-x\n"), "{app}");
}

#[test]
fn a_provider_and_its_model_are_chosen_from_a_list() {
    let root = Scratch::new("list");
    stand_ins(&root.0);
    // Down once from Anthropic, then a part of a model's name, then a key
    // that must not go to DeepSeek before one that may.
    let answers = ["desk", "\u{1b}[B", "pro", "sk-ant-other", "sk-right"];
    let (ok, said) = typing(&root.0, &root.0, INIT, &answers);
    assert!(ok, "{said}");
    assert!(said.contains("That key is Anthropic's"), "{said}");
    assert_eq!(kept(&root.0), "sk-right");
    let read = |file: &str| std::fs::read_to_string(root.0.join("desk").join(file)).unwrap();
    assert!(read("fella.toml").contains("https://api.deepseek.com/anthropic"));
    assert!(read("app.env").contains("FELLA_MODEL=deepseek-v4-pro\n"));
    let server = read("env/server");
    assert!(server.contains("FELLA_PROVIDER=DeepSeek\n"), "{server}");
    assert!(server.contains("FELLA_MODELS=deepseek-v4-pro,"), "{server}");
}

#[test]
fn a_key_in_an_older_systems_file_is_moved_to_the_store() {
    let root = Scratch::new("older");
    stand_ins(&root.0);
    fella(&root.0, &root.0, &["init", "desk"]);
    // As 0.6.2 wrote it: the key in the file, and nothing in the system file.
    let (system, keys) = (
        root.0.join("desk/fella.toml"),
        root.0.join("desk/env/agent-workspace"),
    );
    let text = std::fs::read_to_string(&system).unwrap();
    let old: Vec<&str> = text.lines().filter(|l| !l.starts_with("secrets")).collect();
    std::fs::write(&system, old.join("\n") + "\n").unwrap();
    let text = std::fs::read_to_string(&keys).unwrap();
    std::fs::write(&keys, format!("{text}AW_UPSTREAM_API_KEY=sk-old\n")).unwrap();

    let (ok, said) = typing(&root.0, &root.0.join("desk"), &["key"], &["sk-new"]);
    assert!(ok, "{said}");
    assert_eq!(kept(&root.0), "sk-new");
    let left = std::fs::read_to_string(&keys).unwrap();
    assert!(
        left.contains("AW_API_KEY=") && !left.contains("UPSTREAM"),
        "{left}"
    );
    let (ok, said) = fella(&root.0, &root.0.join("desk"), &["check"]);
    assert!(ok, "{said}");
}

#[test]
fn a_process_is_given_its_key_from_the_store() {
    let root = Scratch::new("given");
    stand_ins(&root.0);
    std::fs::write(root.0.join("store/fella-demo"), "sk-kept").unwrap();
    std::fs::write(
        root.0.join("fella.toml"),
        r#"name = "demo"
[[process]]
name = "says"
run = ["sh", "-c", "echo key=$KEY missing=$NONE; kill -TERM $PPID"]
secrets = { KEY = "fella-demo", NONE = "fella-none" }
"#,
    )
    .unwrap();
    fella(&root.0, &root.0, &["supervise"]);
    let log = std::fs::read_to_string(root.0.join("home/logs/demo/says.log")).unwrap();
    assert!(
        log.contains("key=sk-kept missing=put-your-api-key-here"),
        "{log}"
    );
}

/// On a Mac, a system in Documents whose supervisor macOS refuses. A stand-in
/// `launchctl` writes to the log what the refused supervisor does.
#[test]
#[cfg(target_os = "macos")]
fn a_folder_macos_refuses_is_said_at_once_with_the_way_out() {
    use std::os::unix::fs::PermissionsExt;
    let root = Scratch::new("tcc");
    let bin = root.0.join("bin");
    let launchctl = r#"#!/bin/sh
echo "$1" >>"$FELLA_HOME/launchctl"
case $1 in
print) exit 1 ;;
bootstrap) echo "fella: $HOME/Documents/desk/fella.toml: Operation not permitted (os error 1)" >>"$FELLA_HOME/logs/desk/fella.log" ;;
esac
"#;
    stand_ins(&root.0);
    std::fs::write(bin.join("launchctl"), launchctl).unwrap();
    let runs = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(bin.join("launchctl"), runs).unwrap();
    std::fs::create_dir_all(root.0.join("Documents")).unwrap();
    std::fs::create_dir_all(root.0.join("home")).unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_fella"))
            .args(args)
            .current_dir(root.0.join("Documents"))
            .env_remove("FELLA_CONFIG")
            .env("HOME", &root.0)
            .env("FELLA_HOME", root.0.join("home"))
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .output()
            .unwrap();
        String::from_utf8([out.stdout, out.stderr].concat()).unwrap()
    };
    run(&["init", "desk"]);
    let began = std::time::Instant::now();
    let said = run(&["up", "-c", "desk"]);
    assert!(
        said.contains("does not let fella use your Documents folder"),
        "{said}"
    );
    assert!(said.contains("Files & Folders"), "{said}");
    assert!(began.elapsed().as_secs() < 20, "it is said at once");
    // It is not left to be started again and again.
    let asked = std::fs::read_to_string(root.0.join("home/launchctl")).unwrap();
    assert!(asked.trim_end().ends_with("bootout"), "{asked}");
}
