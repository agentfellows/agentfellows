//! `fella init`: a new AgentFellows system in a folder of its own (RFC
//! 0004). It only writes files: a system file for `fella up`, the database's
//! compose file, and the settings and keys the processes read. Everything the
//! system keeps stays in that folder, on ports that are free when it is
//! made, so a second system on the machine is never touched.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::ask;
use crate::docker::{self, Database};
use crate::keystore;
use crate::model::{self, Model};
use crate::paint::{self, BOLD, GREY, RESET};

/// The database role of the server and the broker.
const APP_ROLE: &str = "fella_app";

const USAGE: &str =
    "usage: fella init [DIR] [--model MODEL] [--local] [--no-start] [--foreground] [--aw PATH]";

/// The folder a new system goes in, inside the current one, unless another
/// is named.
const FOLDER: &str = "my-desk";

/// The longest path macOS takes for a Unix socket, the shortest limit of
/// the systems fella runs on.
const MAX_SOCKET: usize = 103;

/// The programs the processes run, as absolute paths, and where the
/// database runs.
struct Programs {
    database: Database,
    server: PathBuf,
    broker: PathBuf,
    aw: PathBuf,
}

/// The ports the processes answer on.
struct Ports {
    server: u16,
    postgres: u16,
    aw: u16,
}

/// A new system that a person at a terminal wants started.
pub struct Made {
    pub file: PathBuf,
    pub foreground: bool,
    /// A provider's key that could not be saved, for this start alone.
    pub key: Option<String>,
}

/// Makes a new system in the folder the arguments name. For a person at a
/// terminal, `main` then starts it, unless they said not to.
pub fn run(args: &[String]) -> Result<Option<Made>, String> {
    let mut dir: Option<&str> = None;
    let mut named_model: Option<&str> = None;
    let mut aw: Option<&str> = None;
    let mut local = false;
    let mut start = ask::in_terminal();
    let mut foreground = !cfg!(target_os = "macos");
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--model" => named_model = Some(it.next().ok_or("--model needs a name")?),
            "--aw" => aw = Some(it.next().ok_or("--aw needs a path")?),
            "--local" => local = true,
            "--no-start" => start = false,
            "--foreground" => foreground = true,
            s if s.starts_with('-') || dir.is_some() => return Err(USAGE.into()),
            s => dir = Some(s),
        }
    }
    if start {
        println!(
            "\n{}\nA few questions, and your system is running.",
            paint::paint(BOLD, "Welcome to AgentFellows")
        );
        ask::step(1, "Folder");
    }
    let dir = match dir {
        Some(named) => PathBuf::from(named),
        None => ask_folder()?,
    };
    let dir = std::path::absolute(dir).map_err(|e| e.to_string())?;
    if dir.join("fella.toml").exists() {
        return Err(format!(
            "{} already has a system. Start it with  fella up -c {}  or name another folder",
            dir.display(),
            crate::begin::typed(&dir)
        ));
    }
    // Checked before the other questions, so nobody answers them in vain.
    system_name(&dir)?;
    if start {
        println!("  {} {}", paint::good(), crate::begin::typed(&dir));
        ask::step(2, "Model");
    }
    let mut model = model::choose(named_model)?;
    if start {
        ask::step(3, "Start");
    }
    let programs = Programs {
        database: if local {
            docker::local()?
        } else {
            docker::choose()?
        },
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
    // Last, so nothing is left in the store by a system that was not made.
    if !model.is_local() {
        model.kept = Some(service(system_name(&dir)?)?);
    }
    let saved = keep_key(&model);
    if let Err(e) = write(&dir, &model, &programs, &ports) {
        if let Some(service) = &model.kept {
            keystore::forget(service, model::KEY);
        }
        return Err(e);
    }
    if start {
        return Ok(Some(Made {
            file: dir.join("fella.toml"),
            foreground,
            key: (!saved && !model.is_local() && model.key != model::NO_KEY).then_some(model.key),
        }));
    }
    // As it was typed, so the lines can be copied when fella is not on
    // PATH; a path to it is made whole, as the first line changes folder.
    let mut fella = std::env::args().next().unwrap_or("fella".into());
    if fella.contains('/')
        && let Ok(whole) = std::path::absolute(&fella)
    {
        fella = whole.display().to_string();
    }
    let here = std::env::current_dir().unwrap_or_default();
    let folder = match dir.strip_prefix(&here) {
        Ok(inside) => crate::begin::typed(inside),
        Err(_) => crate::begin::typed(&dir),
    };
    let welcome = Welcome {
        dir: &crate::begin::typed(&dir),
        folder: &folder,
        fella: &fella,
        model: &model,
        local: matches!(programs.database, Database::Local(_)),
        port: ports.server,
        foreground,
    };
    print!("{}", welcome.text(paint::on()));
    Ok(None)
}

/// The name a new system's key is kept under in the store.
pub fn service(system: &str) -> Result<String, String> {
    Ok(format!("fella-{system}-{}", &secret()?[..6]))
}

/// Puts a provider's key in the system's own store. Whether it is there now:
/// not when there is no store, or it refuses, as a Mac's does over SSH.
fn keep_key(model: &Model) -> bool {
    let Some(service) = &model.kept else {
        return false;
    };
    if model.key == model::NO_KEY || !ask::in_terminal() || !keystore::available() {
        return false;
    }
    match keystore::save(service, model::KEY, &model.key) {
        Ok(()) => true,
        Err(why) => {
            println!(
                "  {} {why}. Add it again with  {} key",
                paint::note(),
                crate::begin::program()
            );
            false
        }
    }
}

/// Asks where the system goes. With no terminal to ask in, such as a
/// script's, it is the folder offered.
fn ask_folder() -> Result<PathBuf, String> {
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    if !ask::in_terminal() {
        return Ok(here.join(FOLDER));
    }
    // A name no other system has: two of one name cannot run together.
    let free = |name: &String| !here.join(name).exists() && !crate::begin::known(name);
    let offered = (2..100)
        .map(|n| format!("{FOLDER}-{n}"))
        .fold(None, |found: Option<String>, name| {
            found.or_else(|| free(&name).then_some(name))
        });
    let offered = match offered {
        Some(other) if !free(&FOLDER.to_string()) => other,
        _ => FOLDER.to_string(),
    };
    let enter = format!(
        "Press Enter for {}, or type another.",
        crate::begin::typed(&here.join(&offered))
    );
    let mut help = vec!["Everything it keeps stays in one folder.", &enter];
    let asks = crate::begin::guarded(&here).map(|folder| {
        format!("macOS will ask whether fella may use {folder}. A folder such as ~/my-desk needs no permission.")
    });
    help.extend(asks.as_deref());
    ask::heading("Where should your new system go?", &help);
    loop {
        let typed = ask::line("  ")?;
        let typed = if typed.is_empty() { &offered } else { &typed };
        let dir = chosen(typed, &here, &crate::places::home());
        // Asked again, rather than ending the setup.
        match system_name(&dir) {
            Err(why) => println!("  {why}"),
            Ok(_) if dir.join("fella.toml").exists() => {
                println!("  There is a system in that folder already. Type another.");
            }
            Ok(name) if crate::begin::known(name) => {
                println!("  Another system is called {name}. Type another folder.");
            }
            Ok(_) => return Ok(dir),
        }
    }
}

/// The folder a person typed: `~`, which no shell has read here, is the home
/// folder.
fn chosen(typed: &str, here: &Path, home: &Path) -> PathBuf {
    match typed.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => here.join(typed),
    }
}

/// What `fella init` prints when the system is made.
struct Welcome<'a> {
    dir: &'a str,
    /// The folder as `cd` takes it from here.
    folder: &'a str,
    /// It runs without Docker.
    local: bool,
    fella: &'a str,
    model: &'a Model,
    port: u16,
    /// Start in the foreground: starting at login needs launchd, macOS's.
    foreground: bool,
}

// ANSI escape codes: the terminal's own two colours swapped, and the mark's
// shadow, the same grey as the lesser text's, as a background: `48` sets the
// background where `38` sets the text.
const SWAPPED: &str = "\x1b[7m";
const ON_GREY: &str = "\x1b[48;2;128;128;128m";

/// The AgentFellows mark, one character a pixel: `#` its ink, `s` its
/// shadow, `.` nothing, as the eyes are. Two rows make one line of text.
const MARK: [&str; 16] = [
    "##########.",
    "#####.##.#s",
    "#####.##.#s",
    "#####.##.#s",
    "#####.##.#s",
    "##########s",
    ".ssssssssss",
    "..####.###.",
    "..####s###s",
    "..####s###s",
    "..####s.sss",
    "..####s....",
    "..####s....",
    "..####s....",
    "...ssss....",
    "...........",
];

/// The mark as lines of text. Each character is two pixels, one above the
/// other: `▀` is the upper half of a cell and `▄` the lower, and a whole cell
/// is a space with its background filled, so no gap shows between lines. The
/// ink is the terminal's own text colour, so the mark is light on a dark
/// terminal and dark on a light one.
fn mark_lines() -> Vec<String> {
    MARK.chunks(2)
        .map(|pair| {
            pair[0]
                .chars()
                .zip(pair[1].chars())
                .map(|cell| match cell {
                    ('#', '#') => format!("{SWAPPED} {RESET}"),
                    ('#', 's') => format!("{ON_GREY}▀{RESET}"),
                    ('#', _) => "▀".to_string(),
                    ('s', '#') => format!("{ON_GREY}▄{RESET}"),
                    ('s', 's') => format!("{ON_GREY} {RESET}"),
                    ('s', _) => format!("{GREY}▀{RESET}"),
                    (_, '#') => "▄".to_string(),
                    (_, 's') => format!("{GREY}▄{RESET}"),
                    _ => " ".to_string(),
                })
                .collect()
        })
        .collect()
}

impl Welcome<'_> {
    /// The welcome, in colour with the mark for a terminal, else plain.
    fn text(&self, color: bool) -> String {
        // A closure that wraps text in a colour, or leaves it as it is.
        let paint = |code: &str, text: &str| {
            if color {
                format!("{code}{text}{RESET}")
            } else {
                text.to_string()
            }
        };
        let version = env!("CARGO_PKG_VERSION");
        let title = paint(BOLD, &format!("AgentFellows {version}"));
        let ready = format!("Your system is ready in {}", self.dir);
        let mut out = String::from("\n");
        if color {
            // The title and where the system is, beside the mark's head.
            for (n, line) in mark_lines().iter().enumerate() {
                let beside = match n {
                    1 => title.as_str(),
                    2 => ready.as_str(),
                    _ => "",
                };
                out += &format!("  {line}    {beside}\n");
            }
            out += "\n";
        } else {
            out += &format!(" {title}\n {ready}\n\n");
        }
        let up = if self.foreground { " --foreground" } else { "" };
        let steps = [
            ("Go to its folder", format!("cd {}", self.folder)),
            ("Start it        ", format!("{} up{up}", self.fella)),
            (
                "Join the console",
                format!("{} invite \"Your name\"", self.fella),
            ),
        ];
        for (n, (what, how)) in steps.iter().enumerate() {
            out += &format!(
                "  {}  {what}  {how}\n",
                paint(SWAPPED, &format!(" {} ", n + 1))
            );
        }
        // The console at `localhost`, the address its passkeys belong to:
        // a passkey made there does not work at 127.0.0.1.
        let model = &self.model.name;
        let needs = if self.local {
            "Runs without Docker. Coding agents need Docker; the others work."
        } else {
            "Needs Docker running."
        };
        let model = if self.model.is_local() {
            format!("Needs Ollama running, with the model: ollama pull {model}.")
        } else if self.model.key == model::NO_KEY {
            format!(
                "Your provider's API key is still missing: add it with  {} key  in that folder.",
                self.fella
            )
        } else {
            format!("Agents use {model}, with your API key.")
        };
        out += &paint(
            GREY,
            &format!(
                "\n  The console: http://localhost:{} once you have joined.\n  Your app: app.env in that folder has the address and key.\n  {needs}\n  {model}\n  Docs: https://agentfellows.dev/docs, and to build with a coding agent,\n  https://agentfellows.dev/docs/coding-agents.html",
                self.port
            ),
        );
        out += "\n\n";
        out
    }
}

/// The system's name, which is its folder's.
fn system_name(dir: &Path) -> Result<&str, String> {
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("the folder needs a name")?;
    crate::config::check_name("the folder's name", name)?;
    Ok(name)
}

/// Writes the system's files. A folder that has a system file is refused:
/// its keys open a database already made.
fn write(dir: &Path, model: &Model, programs: &Programs, ports: &Ports) -> Result<(), String> {
    let name = system_name(dir)?;
    // Both are written into quoted TOML and env lines.
    if !model::plain(&model.name) {
        return Err(format!("{:?} is not a model's name", model.name));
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
    // The database's volume is named after this too, and Docker keeps it
    // when the folder is deleted: a new system in a folder of the same name
    // must not find the old one, whose password it does not have.
    let own = &secret()?[..6];
    let at = dir.display();
    let Ports {
        server,
        postgres,
        aw,
    } = ports;
    // Each process's own file, so none holds a key it does not need: the
    // program that runs agents has no way into the database, and only
    // `migrate` enters it as its owner.
    let database = format!(
        "FELLA_DATABASE_URL=postgres://{APP_ROLE}:{app_password}@127.0.0.1:{postgres}/fella"
    );
    for (process, lines) in [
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
            match model.kept {
                Some(_) => format!("AW_API_KEY={aw_key}"),
                // Ollama reads no key, and agent-workspace wants one set.
                None => format!("AW_API_KEY={aw_key}\n{}={}", model::KEY, model.key),
            },
        ),
        (
            "server",
            format!(
                "{database}
FELLA_AW_KEY={aw_key}
FELLA_SERVICES=FELLA_AW_KEY=http://127.0.0.1:{aw}
# What the console offers a new agent, read when the project is made. Later
# changes are made on the console's Models page.
FELLA_PROVIDER={}
FELLA_MODELS={}
# git fetches a plugin from the address that was checked, and no other.
# It gives up on a download slower than 1 kB a second for 30 seconds.
GIT_CONFIG_COUNT=3
GIT_CONFIG_KEY_0=http.followRedirects
GIT_CONFIG_VALUE_0=false
GIT_CONFIG_KEY_1=http.lowSpeedLimit
GIT_CONFIG_VALUE_1=1000
GIT_CONFIG_KEY_2=http.lowSpeedTime
GIT_CONFIG_VALUE_2=30",
                model.provider,
                model.offered().join(",")
            ),
        ),
    ] {
        private(
            &dir.join("env").join(process),
            &format!("# Keys for this process alone. Never commit this file.\n{lines}\n"),
        )?;
    }
    private(
        &dir.join("app.env"),
        &format!(
            "# What an application needs to use this system.
FELLA_URL=http://127.0.0.1:{server}
FELLA_KEY_FILE={at}/key
FELLA_AW_URL=http://127.0.0.1:{aw}
FELLA_MODEL={}
",
            model.name
        ),
    )?;
    if !model.prices().is_empty() {
        plain(&dir.join("aw/prices.toml"), &prices(model.prices()))?;
    }
    if model.is_local() {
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
                model.name.to_lowercase()
            ),
        )?;
    }
    plain(&dir.join(".gitignore"), "*\n")?;
    if programs.database == Database::Docker {
        plain(
            &dir.join("compose.yaml"),
            &format!(
                "# The system's Postgres, its data in a volume of its own.
name: fella-{name}-{own}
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
    }
    // Last, so a folder with a system file is a whole system.
    plain(
        &dir.join("fella.toml"),
        &processes(name, &at.to_string(), model, programs, ports),
    )
}

/// What a provider's models cost, as agent-workspace reads it.
fn prices(models: &[model::Listed]) -> String {
    let mut text = String::from(
        "# What each model costs, in dollars for a million tokens, so that a budget
# counts it. From models.dev when this version of fella was made: change a
# price here when your provider does, then run `fella restart`.
",
    );
    for m in models {
        text += &format!(
            "[[model]]\nprefix = \"{}\"\ninput = {}\noutput = {}\ncache_read = {}\ncache_write_5m = {}\n",
            m.id.to_lowercase(),
            m.input,
            m.output,
            m.cache_read,
            m.cache_write
        );
    }
    text
}

/// The system file.
fn processes(name: &str, at: &str, model: &Model, programs: &Programs, ports: &Ports) -> String {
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
    let upstream = &model.url;
    let kept = match &model.kept {
        Some(service) => model::secrets_line(service),
        None => String::new(),
    };
    let database = match &programs.database {
        Database::Docker => in_docker(*postgres),
        Database::Local(bin) => on_this_machine(bin, *postgres),
    };
    format!(
        r#"# An AgentFellows system, made by `fella init`.
name = "{name}"

[env]
FELLA_LISTEN = "127.0.0.1:{server}"
# Where people's pages are served: their passkeys belong to it.
FELLA_ORIGIN = "http://localhost:{server}"
# Applications on this machine the server may call, for their webhook
# tools, separated by commas. The server calls only public addresses and
# the ones listed here. Uncomment for an app's server on port 3001:
# FELLA_PRIVATE_ADDRESSES = "http://localhost:3001"
FELLA_BROKER_SOCKET = "{at}/broker/broker.sock"
FELLA_SECRETS_FILE = "{at}/broker/secrets.json"
FELLA_PLUGINS_DIR = "{at}/plugins"
# This system's keys and agents' sessions, which no MCP program may read,
# whatever folder it is given.
FELLA_PROGRAMS_NEVER = "{at}/env:{at}/key:{at}/aw"
AW_HOME = "{at}/aw"

{database}[[process]]
name = "migrate"
run = ["{server_bin}", "migrate"]
env_files = ["env/migrate"]
after = ["database"]
once = true

# The project and its first key, the first time only.
[[process]]
name = "project"
run = ["{server_bin}", "init", "{name}", "--key-file", "{at}/key"]
env_files = ["env/server"]
after = ["migrate"]
once = true

# The only program that reads keys to outside services.
[[process]]
name = "broker"
run = ["{broker_bin}", "serve"]
env_files = ["env/broker"]
after = ["migrate"]
ready = "unix://{at}/broker/broker.sock"

# Runs the agents, on the models served at the address after --upstream. Its
# sandboxes need Docker, so it starts once Postgres shows that Docker is there.
[[process]]
name = "agent-workspace"
run = ["{aw_bin}", "serve", "--addr", "127.0.0.1:{aw}", "--upstream", "{upstream}"]
env_files = ["env/agent-workspace"]
{kept}after = ["postgres"]
ready = "http://127.0.0.1:{aw}/v1/health"

[[process]]
name = "server"
run = ["{server_bin}", "serve"]
env_files = ["env/server"]
after = ["project", "broker", "agent-workspace"]
ready = "http://127.0.0.1:{server}/v1/health"
"#
    )
}

/// The database in Docker: Postgres, then the role the server and the broker
/// enter it with.
fn in_docker(postgres: u16) -> String {
    format!(
        r#"# After a login, Docker may still be starting: this waits for it. The first
# time, it fetches Postgres, which can take minutes.
[[process]]
name = "postgres"
run = ["sh", "-c", "until docker info >/dev/null 2>&1; do sleep 2; done; exec docker compose up"]
ready = "tcp://127.0.0.1:{postgres}"
ready_timeout = 900

# Docker opens the port before Postgres takes connections. The first time,
# the server's and the broker's role is made, its password read inside the
# container.
[[process]]
name = "database"
run = ["docker", "compose", "exec", "-T", "postgres", "sh", "-ec", '''
until pg_isready -q -h 127.0.0.1 -U postgres; do sleep 1; done
psql -U postgres -d fella -tAc "SELECT 1 FROM pg_roles WHERE rolname = '{APP_ROLE}'" | grep -q 1 ||
  psql -q -U postgres -d fella -c "CREATE ROLE {APP_ROLE} LOGIN PASSWORD '$FELLA_APP_PASSWORD'"
''']
after = ["postgres"]
once = true

"#
    )
}

/// The same on this machine, with the programs in `bin`: its files are in the
/// system's folder, and only this machine can reach it. The files are made
/// under another name first, so one stopped halfway is made again.
fn on_this_machine(bin: &Path, postgres: u16) -> String {
    let bin = bin.display();
    format!(
        r#"# The system's Postgres, its data in the folder `database`.
[[process]]
name = "postgres"
run = ["sh", "-ec", '''
if [ ! -d database ]; then
  rm -rf database.new
  umask 077
  printf '%s' "$POSTGRES_PASSWORD" > env/database.new
  "{bin}/initdb" -D database.new -U postgres -A scram-sha-256 --pwfile=env/database.new -E UTF8 --locale=C
  rm env/database.new
  mv database.new database
fi
exec "{bin}/postgres" -D database -h 127.0.0.1 -p {postgres} -k ''
''']
env_files = ["env/postgres"]
ready = "tcp://127.0.0.1:{postgres}"
stop_timeout = 60

# The first time, the database and the server's and the broker's role are
# made.
[[process]]
name = "database"
run = ["sh", "-ec", '''
export PGHOST=127.0.0.1 PGPORT={postgres} PGUSER=postgres PGPASSWORD="$POSTGRES_PASSWORD"
until "{bin}/pg_isready" -q; do sleep 1; done
has() {{ "{bin}/psql" -d postgres -tAc "$1" | grep -q 1; }}
has "SELECT 1 FROM pg_database WHERE datname = 'fella'" ||
  "{bin}/psql" -q -d postgres -c "CREATE DATABASE fella"
has "SELECT 1 FROM pg_roles WHERE rolname = '{APP_ROLE}'" ||
  "{bin}/psql" -q -d postgres -c "CREATE ROLE {APP_ROLE} LOGIN PASSWORD '$FELLA_APP_PASSWORD'"
''']
env_files = ["env/postgres"]
after = ["postgres"]
once = true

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

    // Made once and kept for the whole test run, so a `Welcome` can borrow it.
    fn local_model() -> &'static Model {
        static MODEL: std::sync::LazyLock<Model> =
            std::sync::LazyLock::new(|| Model::ollama("qwen2.5:7b"));
        &MODEL
    }

    fn hosted(key: &str) -> Model {
        Model {
            name: "claude-sonnet-5-5".into(),
            provider: "Anthropic".into(),
            listed: Vec::new(),
            url: "https://api.anthropic.com".into(),
            key: key.into(),
            kept: None,
        }
    }

    fn welcome(foreground: bool) -> Welcome<'static> {
        Welcome {
            dir: "~/work/my-desk",
            folder: "my-desk",
            fella: "fella",
            model: local_model(),
            local: false,
            port: 7080,
            foreground,
        }
    }

    #[test]
    fn the_plain_welcome_has_the_steps_and_no_escape_codes() {
        let text = welcome(false).text(false);
        assert!(!text.contains('\x1b') && !text.contains('▀'), "{text}");
        assert!(text.contains(&format!("AgentFellows {}", env!("CARGO_PKG_VERSION"))));
        assert!(text.contains("Your system is ready in ~/work/my-desk"));
        assert!(text.contains("1   Go to its folder  cd my-desk"), "{text}");
        assert!(text.contains("2   Start it          fella up\n"), "{text}");
        assert!(
            text.contains("3   Join the console  fella invite \"Your name\"\n"),
            "{text}"
        );
        assert!(text.contains("http://localhost:7080 once you have joined"));
        assert!(text.contains("app.env in that folder has the address and key"));
        assert!(text.contains("ollama pull qwen2.5:7b"));
        assert!(text.contains("docs/coding-agents.html"));
    }

    #[test]
    fn a_providers_model_needs_a_key_and_no_download() {
        let text = |model: &Model| {
            Welcome {
                model,
                ..welcome(false)
            }
            .text(false)
        };
        let without = text(&hosted(model::NO_KEY));
        assert!(!without.contains("ollama"), "{without}");
        assert!(without.contains("fella key"), "{without}");
        let with = text(&hosted("sk-secret"));
        assert!(!with.contains("still missing"), "{with}");
        assert!(!with.contains("sk-secret"), "{with}");
    }

    #[test]
    fn a_key_in_the_systems_store_is_in_no_file() {
        let dir = folder("kept");
        let model = Model {
            kept: Some("fella-kept-a1b2c3".into()),
            ..hosted("sk-secret")
        };
        write(&dir, &model, &programs(), &PORTS).unwrap();
        for file in ["env/agent-workspace", "fella.toml", "app.env"] {
            let text = fs::read_to_string(dir.join(file)).unwrap();
            assert!(!text.contains("sk-secret"), "{file}: {text}");
        }
        assert!(!dir.join("aw/prices.toml").exists(), "it is not free");
        let config = crate::config::load(&dir.join("fella.toml")).unwrap();
        let secrets: Vec<_> = config.processes.iter().flat_map(|p| &p.secrets).collect();
        let kept = (model::KEY.to_string(), "fella-kept-a1b2c3".to_string());
        assert_eq!(secrets, [&kept]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_welcome_in_a_terminal_has_the_mark_in_its_own_text_colour() {
        let text = welcome(false).text(true);
        assert!(text.contains('▀') && text.contains(ON_GREY), "{text:?}");
        // Grey is the only colour named, so the mark shows on any terminal.
        let named = text.matches("8;2;").count();
        assert_eq!(named, text.matches("8;2;128;128;128m").count(), "{text:?}");
        // Every colour is reset, so the shell's prompt is left as it was.
        let last = text.rfind(RESET).unwrap();
        assert!(!text[last + RESET.len()..].contains('\x1b'), "{text:?}");
    }

    #[test]
    fn without_launchd_the_system_starts_in_the_foreground() {
        let text = welcome(true).text(false);
        assert!(
            text.contains("2   Start it          fella up --foreground\n"),
            "{text}"
        );
    }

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

    #[test]
    fn a_typed_folder_is_taken_from_here_or_home() {
        let (here, home) = (Path::new("/work"), Path::new("/home/ada"));
        assert_eq!(chosen("desk", here, home), Path::new("/work/desk"));
        assert_eq!(chosen("~/desk", here, home), Path::new("/home/ada/desk"));
        assert_eq!(chosen("/srv/desk", here, home), Path::new("/srv/desk"));
    }

    #[test]
    fn two_systems_of_one_name_have_databases_of_their_own() {
        let name = |parent: &str| {
            let dir = folder(parent).join("desk");
            write(&dir, local_model(), &programs(), &PORTS).unwrap();
            let text = fs::read_to_string(dir.join("compose.yaml")).unwrap();
            text.lines()
                .find(|l| l.starts_with("name: fella-desk-"))
                .unwrap()
                .to_string()
        };
        assert_ne!(name("one"), name("two"));
    }

    fn programs() -> Programs {
        Programs {
            database: Database::Docker,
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
    fn a_new_system_reads_as_a_system_file_and_keeps_its_keys_private() {
        let dir = folder("desk");
        write(&dir, local_model(), &programs(), &PORTS).unwrap();
        let config = crate::config::load(&dir.join("fella.toml")).unwrap();
        assert_eq!(config.name, "desk");
        assert_eq!(config.processes.last().unwrap().name, "server");
        for file in ["env/migrate", "env/server", "app.env"] {
            let mode = fs::metadata(dir.join(file)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{file}");
        }
        let app = fs::read_to_string(dir.join("app.env")).unwrap();
        assert!(!app.contains("postgres"), "an application gets no database");

        // Only the processes that need a key have it.
        let holds = |name: &str| -> Vec<&str> {
            let has = |p: &&crate::config::Process| p.env.iter().any(|(k, _)| k == name);
            config
                .processes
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
        assert!(write(&dir, local_model(), &programs(), &PORTS).is_err());
        assert_eq!(fs::read_to_string(dir.join("env/server")).unwrap(), before);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_system_without_docker_names_it_nowhere() {
        let dir = folder("local");
        let local = Programs {
            database: Database::Local("/opt/pg/bin".into()),
            ..programs()
        };
        write(&dir, local_model(), &local, &PORTS).unwrap();
        assert!(!dir.join("compose.yaml").exists());
        let config = crate::config::load(&dir.join("fella.toml")).unwrap();
        assert!(config.processes.iter().all(|p| p.program != "docker"));
        let text = fs::read_to_string(dir.join("fella.toml")).unwrap();
        // An agent that needs a sandbox must fail, and never run in the open.
        assert!(!text.contains("--sandbox"), "{text}");
        assert!(!text.contains(&secret_in(&dir)), "the password is in env/");
        fs::remove_dir_all(dir).unwrap();
    }

    fn secret_in(dir: &Path) -> String {
        let text = fs::read_to_string(dir.join("env/postgres")).unwrap();
        let line = text
            .lines()
            .find_map(|l| l.strip_prefix("POSTGRES_PASSWORD="));
        line.unwrap().to_string()
    }

    #[test]
    fn a_name_or_path_that_cannot_work_is_refused_before_anything_is_written() {
        for (dir, model) in [
            (folder("My Desk"), "qwen2.5:7b"),
            (folder(&"long".repeat(30)), "qwen2.5:7b"),
            (folder("desk-two"), "a\"b"),
        ] {
            assert!(write(&dir, &Model::ollama(model), &programs(), &PORTS).is_err());
            assert!(!dir.exists());
        }
    }
}
