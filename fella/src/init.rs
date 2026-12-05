//! `fella init`: a new AgentFellows system in a folder of its own (RFC
//! 0004). It only writes files: a parts file for `fella up`, the database's
//! compose file, and the settings and keys the parts read. Everything the
//! system keeps stays in that folder, on ports that are free when it is
//! made, so a second system on the machine is never touched.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// The model an application is told to use, unless another is named: a
/// small one that answers at once, rather than thinking first.
const MODEL: &str = "qwen2.5:7b";

/// The database role of the server and the broker.
const APP_ROLE: &str = "fella_app";

const USAGE: &str = "usage: fella init DIR [--model MODEL] [--aw PATH]";

/// The longest path macOS takes for a Unix socket, the shortest limit of
/// the systems fella runs on.
const MAX_SOCKET: usize = 103;

/// The programs the parts run, as absolute paths.
struct Programs {
    server: PathBuf,
    broker: PathBuf,
    aw: PathBuf,
}

/// The ports the parts answer on.
struct Ports {
    server: u16,
    postgres: u16,
    aw: u16,
}

/// Makes a new system in the folder the arguments name.
pub fn run(args: &[String]) -> Result<(), String> {
    let mut dir: Option<&str> = None;
    let mut model = MODEL;
    let mut aw: Option<&str> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--model" => model = it.next().ok_or("--model needs a name")?,
            "--aw" => aw = Some(it.next().ok_or("--aw needs a path")?),
            s if s.starts_with('-') || dir.is_some() => return Err(USAGE.into()),
            s => dir = Some(s),
        }
    }
    let dir = std::path::absolute(dir.ok_or(USAGE)?).map_err(|e| e.to_string())?;
    let programs = Programs {
        server: find("fella-server")?,
        broker: find("fella-broker")?,
        aw: match aw {
            Some(path) => fs::canonicalize(path).map_err(|e| format!("{path}: {e}"))?,
            None => find("aw")?,
        },
    };
    let ports = Ports {
        server: free_port(7080)?,
        postgres: free_port(5439)?,
        aw: free_port(7181)?,
    };
    write(&dir, model, &programs, &ports)?;
    let shown = dir.display();
    // As it was typed, so the line can be copied when fella is not on PATH.
    let fella = std::env::args().next().unwrap_or("fella".into());
    println!(
        "Made a new system in {shown}.

Start it, with Docker and Ollama running (ollama pull {model}):

  {fella} up --foreground -c {shown}/fella.toml

The server then answers at http://127.0.0.1:{}. An application reads
where it is, and its key, from {shown}/app.env.",
        ports.server
    );
    Ok(())
}

/// Writes the system's files. A folder that has a parts file is refused:
/// its keys open a database already made.
fn write(dir: &Path, model: &str, programs: &Programs, ports: &Ports) -> Result<(), String> {
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("the folder needs a name")?;
    crate::config::check_name("the folder's name", name)?;
    // Both are written into quoted TOML and env lines.
    if model.is_empty()
        || !model
            .chars()
            .all(|c| c.is_ascii_graphic() && c != '"' && c != '\\')
    {
        return Err(format!("{model:?} is not a model's name"));
    }
    if dir.join("fella.toml").exists() {
        return Err(format!("{} already has a system", dir.display()));
    }
    let socket = dir.join("broker/broker.sock");
    if socket.as_os_str().len() > MAX_SOCKET {
        return Err(format!(
            "{} is too long a path for the broker's socket; choose a shorter one",
            dir.display()
        ));
    }
    for folder in ["aw", "env"] {
        fs::create_dir_all(dir.join(folder)).map_err(|e| format!("{}: {e}", dir.display()))?;
    }

    let (password, app_password, aw_key) = (secret()?, secret()?, secret()?);
    let at = dir.display();
    let Ports {
        server,
        postgres,
        aw,
    } = ports;
    // Each part's own file, so none holds a key it does not need: the
    // program that runs agents has no way into the database, and only
    // `migrate` enters it as its owner.
    let database = format!(
        "FELLA_DATABASE_URL=postgres://{APP_ROLE}:{app_password}@127.0.0.1:{postgres}/fella"
    );
    for (part, lines) in [
        (
            "postgres",
            format!("POSTGRES_PASSWORD={password}\nFELLA_APP_PASSWORD={app_password}"),
        ),
        (
            "migrate",
            format!(
                "FELLA_OWNER_DATABASE_URL=postgres://postgres:{password}@127.0.0.1:{postgres}/fella
FELLA_APP_ROLE={APP_ROLE}"
            ),
        ),
        ("broker", database.clone()),
        (
            "agent-workspace",
            format!("AW_API_KEY={aw_key}\nAW_UPSTREAM_API_KEY=ollama"),
        ),
        (
            "server",
            format!(
                "{database}
FELLA_AW_KEY={aw_key}
FELLA_SERVICES=FELLA_AW_KEY=http://127.0.0.1:{aw}
# git fetches a plugin from the address that was checked, and no other.
# It gives up on a download slower than 1 kB a second for 30 seconds.
GIT_CONFIG_COUNT=3
GIT_CONFIG_KEY_0=http.followRedirects
GIT_CONFIG_VALUE_0=false
GIT_CONFIG_KEY_1=http.lowSpeedLimit
GIT_CONFIG_VALUE_1=1000
GIT_CONFIG_KEY_2=http.lowSpeedTime
GIT_CONFIG_VALUE_2=30"
            ),
        ),
    ] {
        private(
            &dir.join("env").join(part),
            &format!("# Keys for this part alone. Never commit this file.\n{lines}\n"),
        )?;
    }
    private(
        &dir.join("app.env"),
        &format!(
            "# What an application needs to use this system.
FELLA_URL=http://127.0.0.1:{server}
FELLA_KEY_FILE={at}/key
FELLA_AW_URL=http://127.0.0.1:{aw}
FELLA_MODEL={model}
"
        ),
    )?;
    plain(
        &dir.join("aw/prices.toml"),
        &format!(
            "# A local model costs nothing.
[[model]]
prefix = \"{}\"
input = 0
output = 0
cache_read = 0
cache_write_5m = 0
cache_write_1h = 0
",
            model.to_lowercase()
        ),
    )?;
    plain(&dir.join(".gitignore"), "*\n")?;
    plain(
        &dir.join("compose.yaml"),
        &format!(
            "# The system's Postgres, its data in a volume of its own.
name: fella-{name}
services:
  postgres:
    image: postgres:18-alpine
    env_file: env/postgres
    environment:
      POSTGRES_DB: fella
    ports:
      - \"127.0.0.1:{postgres}:5432\"
    volumes:
      - data:/var/lib/postgresql
volumes:
  data:
"
        ),
    )?;
    // Last, so a folder with a parts file is a whole system.
    plain(
        &dir.join("fella.toml"),
        &parts(name, &at.to_string(), programs, ports),
    )
}

/// The parts file.
fn parts(name: &str, at: &str, programs: &Programs, ports: &Ports) -> String {
    let (server_bin, broker_bin, aw_bin) = (
        programs.server.display(),
        programs.broker.display(),
        programs.aw.display(),
    );
    let Ports {
        server,
        postgres,
        aw,
    } = ports;
    format!(
        r#"# An AgentFellows system, made by `fella init`.
name = "{name}"

[env]
FELLA_LISTEN = "127.0.0.1:{server}"
# Where people's pages are served: their passkeys belong to it.
FELLA_ORIGIN = "http://localhost:{server}"
FELLA_BROKER_SOCKET = "{at}/broker/broker.sock"
FELLA_SECRETS_FILE = "{at}/broker/secrets.json"
FELLA_PLUGINS_DIR = "{at}/plugins"
# This system's keys and agents' sessions, which no MCP program may read,
# whatever folder it is given.
FELLA_PROGRAMS_NEVER = "{at}/env:{at}/key:{at}/aw"
AW_HOME = "{at}/aw"

[[part]]
name = "postgres"
run = ["docker", "compose", "up"]
ready = "tcp://127.0.0.1:{postgres}"
ready_timeout = 300

# Docker opens the port before Postgres takes connections. The first time,
# the server's and the broker's role is made, its password read inside the
# container.
[[part]]
name = "database"
run = ["docker", "compose", "exec", "-T", "postgres", "sh", "-ec", '''
until pg_isready -q -h 127.0.0.1 -U postgres; do sleep 1; done
psql -U postgres -d fella -tAc "SELECT 1 FROM pg_roles WHERE rolname = '{APP_ROLE}'" | grep -q 1 ||
  psql -q -U postgres -d fella -c "CREATE ROLE {APP_ROLE} LOGIN PASSWORD '$FELLA_APP_PASSWORD'"
''']
after = ["postgres"]
once = true

[[part]]
name = "migrate"
run = ["{server_bin}", "migrate"]
env_files = ["env/migrate"]
after = ["database"]
once = true

# The project and its first key, the first time only.
[[part]]
name = "project"
run = ["{server_bin}", "init", "{name}", "--key-file", "{at}/key"]
env_files = ["env/server"]
after = ["migrate"]
once = true

# The only program that reads keys to outside services.
[[part]]
name = "broker"
run = ["{broker_bin}", "serve"]
env_files = ["env/broker"]
after = ["migrate"]
ready = "unix://{at}/broker/broker.sock"

# Runs the agents, on the models Ollama serves.
[[part]]
name = "agent-workspace"
run = ["{aw_bin}", "serve", "--addr", "127.0.0.1:{aw}", "--upstream", "http://127.0.0.1:11434"]
env_files = ["env/agent-workspace"]
ready = "http://127.0.0.1:{aw}/v1/health"

[[part]]
name = "server"
run = ["{server_bin}", "serve"]
env_files = ["env/server"]
after = ["project", "broker", "agent-workspace"]
ready = "http://127.0.0.1:{server}/v1/health"
"#
    )
}

/// A program beside fella itself, as a build or a release puts them, or on
/// the `PATH`.
fn find(program: &str) -> Result<PathBuf, String> {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let on_path = || std::env::split_paths(&path).map(|dir| dir.join(program));
    beside
        .map(|dir| dir.join(program))
        .into_iter()
        .chain(on_path())
        .find(|p| p.is_file())
        .map(|found| lasting(found, on_path()))
        .ok_or_else(|| match program {
            "aw" => "aw, agent-workspace's program, is not on the PATH: build it, then name it with --aw PATH".into(),
            _ => format!("{program} is neither beside fella nor on the PATH: cargo build -p agentfellows-server"),
        })
}

/// The same program by its name on the `PATH`, if it has one. Homebrew keeps
/// programs in a folder named after their version, gone after an upgrade, and
/// links to them from a folder on the `PATH`.
fn lasting(found: PathBuf, mut on_path: impl Iterator<Item = PathBuf>) -> PathBuf {
    let Ok(real) = fs::canonicalize(&found) else {
        return found;
    };
    on_path
        .find(|p| fs::canonicalize(p).is_ok_and(|p| p == real))
        .unwrap_or(found)
}

/// The first port from `from` that nothing listens on.
fn free_port(from: u16) -> Result<u16, String> {
    (from..from + 100)
        .find(|p| TcpListener::bind(("127.0.0.1", *p)).is_ok())
        .ok_or_else(|| format!("no free port from {from} to {}", from + 99))
}

/// 32 random hexadecimal characters.
fn secret() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| format!("/dev/urandom: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Writes a new file only its owner can read.
fn private(path: &Path, text: &str) -> Result<(), String> {
    create(path, text, 0o600)
}

fn plain(path: &Path, text: &str) -> Result<(), String> {
    create(path, text, 0o644)
}

/// `create_new` refuses a file that exists, so nothing is overwritten.
fn create(path: &Path, text: &str, mode: u32) -> Result<(), String> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_program_is_named_by_its_link_on_the_path() {
        let dir = std::env::temp_dir().join(format!("fella-lasting-{}", std::process::id()));
        fs::create_dir_all(dir.join("0.1.0")).unwrap();
        let (program, link) = (dir.join("0.1.0/aw"), dir.join("aw"));
        fs::write(&program, "").unwrap();
        std::os::unix::fs::symlink(&program, &link).unwrap();

        let other = dir.join("elsewhere/aw");
        assert_eq!(
            lasting(program.clone(), [other.clone(), link.clone()].into_iter()),
            link
        );
        assert_eq!(lasting(program.clone(), [other].into_iter()), program);
        fs::remove_dir_all(&dir).unwrap();
    }

    fn programs() -> Programs {
        Programs {
            server: "/opt/fella-server".into(),
            broker: "/opt/fella-broker".into(),
            aw: "/opt/aw".into(),
        }
    }

    const PORTS: Ports = Ports {
        server: 7080,
        postgres: 5439,
        aw: 7181,
    };

    /// A short folder: the broker's socket is inside it.
    fn folder(name: &str) -> PathBuf {
        let dir = PathBuf::from(format!("/tmp/fi-{}", std::process::id())).join(name);
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_new_system_reads_as_a_parts_file_and_keeps_its_keys_private() {
        let dir = folder("desk");
        write(&dir, MODEL, &programs(), &PORTS).unwrap();
        let config = crate::config::load(&dir.join("fella.toml")).unwrap();
        assert_eq!(config.name, "desk");
        assert_eq!(config.parts.last().unwrap().name, "server");
        for file in ["env/migrate", "env/server", "app.env"] {
            let mode = fs::metadata(dir.join(file)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{file}");
        }
        let app = fs::read_to_string(dir.join("app.env")).unwrap();
        assert!(!app.contains("postgres"), "an application gets no database");

        // Only the parts that need a key have it.
        let holds = |name: &str| -> Vec<&str> {
            let has = |p: &&crate::config::Part| p.env.iter().any(|(k, _)| k == name);
            config
                .parts
                .iter()
                .filter(has)
                .map(|p| p.name.as_str())
                .collect()
        };
        assert_eq!(holds("FELLA_OWNER_DATABASE_URL"), ["migrate"]);
        assert_eq!(holds("AW_API_KEY"), ["agent-workspace"]);
        assert!(!holds("FELLA_DATABASE_URL").contains(&"agent-workspace"));
        assert!(holds("POSTGRES_PASSWORD").is_empty(), "only its container");

        // A second time changes nothing: its keys open the database.
        let before = fs::read_to_string(dir.join("env/server")).unwrap();
        assert!(write(&dir, MODEL, &programs(), &PORTS).is_err());
        assert_eq!(fs::read_to_string(dir.join("env/server")).unwrap(), before);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_name_or_path_that_cannot_work_is_refused_before_anything_is_written() {
        for (dir, model) in [
            (folder("My Desk"), MODEL),
            (folder(&"long".repeat(30)), MODEL),
            (folder("desk-two"), "a\"b"),
        ] {
            assert!(write(&dir, model, &programs(), &PORTS).is_err());
            assert!(!dir.exists());
        }
    }
}
