//! fella: run an agent system's processes on one machine. The system file,
//! `fella.toml`, lists what to run; fella starts each process when the processes
//! before it are ready, keeps it running, starts the whole system at login,
//! and stops it cleanly (RFC 0001). Arguments are read by hand: there are
//! few, and the help text below is the reference for them.

mod agents;
mod args;
mod ask;
mod config;
mod connectors;
mod init;
mod launchd;
mod logs;
mod places;
mod plugins;
mod ready;
mod server;
mod skills;
mod status;
mod supervise;
mod update;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::status::State;

const HELP: &str = "fella: run an agent system's processes on one machine

usage: fella <command> [options]

commands:
  init DIR   make a new AgentFellows system in DIR; --model MODEL, --aw PATH
  up         start the system now and at every login (macOS); --foreground to run here
  down       stop the system; it stays stopped until `fella up`
  restart    down, then up
  status     each process's state; --json for the status file as it is
  logs       follow a process's log (fella's own when no process is named); -n LINES, --no-follow
  check      read the system file and show the order processes start in
  update DIR move the running system to the version in DIR (app/versions/<version>),
             and back if it does not come up
  supervise  run the supervisor in this terminal (what `up` asks the system to run)
  invite NAME
             invite a person to the console: prints the link they join with,
             good once within 24 hours; the system must be running
  connectors draft a connector from a service's API description, or answer like
             the service on this machine; and the project's own connectors:
             add, update, list, show; see fella connectors help

commands for what the system holds, through its server:
  agents     the project's agents: add one from its file; see fella agents help
  skills     the project's skill library: list, show, add, remove, move; see fella skills help
  plugins    the project's plugins from Tuff packs: add, list, show, update, scan, trust,
             remove; see fella plugins help

options:
  -c, --config FILE   the system file (default: ./fella.toml, or FELLA_CONFIG)

environment:
  FELLA_HOME   keep status and logs under this folder instead of the system's places
  FELLA_URL, FELLA_KEY
               the server for agents, skills and plugins, in place of the system's app.env
";

fn main() -> ExitCode {
    quiet_on_closed_pipe();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fella: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Ends fella quietly when what reads its output stops, as `fella skills
/// list | head -1` does. `println!` panics when stdout is a closed pipe,
/// and Rust ignores the signal that would end other programs there, so
/// this hook, which runs before any panic is reported, ends the process
/// as that signal would have, without the panic's message. Any other
/// panic is reported as usual.
fn quiet_on_closed_pipe() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // A panic's payload is the value it was raised with: `println!`
        // raises a `String` naming the stream and the error.
        let message = info.payload().downcast_ref::<String>();
        if message.is_some_and(|m| {
            m.starts_with("failed printing to stdout") && m.contains("Broken pipe")
        }) {
            // 141 is 128 and SIGPIPE's number, what a shell reports for a
            // program the signal ended.
            std::process::exit(141);
        }
        usual(info);
    }));
}

/// The options any command may take.
struct Options {
    config: PathBuf,
    foreground: bool,
    json: bool,
    follow: bool,
    lines: usize,
    process: Option<String>,
}

fn options(args: &[String]) -> Result<Options, String> {
    let mut o = Options {
        config: std::env::var_os("FELLA_CONFIG")
            .map(PathBuf::from)
            .unwrap_or(PathBuf::from("fella.toml")),
        foreground: false,
        json: false,
        follow: true,
        lines: 40,
        process: None,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-c" | "--config" => {
                o.config = PathBuf::from(it.next().ok_or("--config needs a file")?);
            }
            "--foreground" => o.foreground = true,
            "--json" => o.json = true,
            "--no-follow" => o.follow = false,
            "-n" => {
                o.lines = it
                    .next()
                    .and_then(|n| n.parse().ok())
                    .ok_or("-n needs a number of lines")?;
            }
            s if s.starts_with('-') => return Err(format!("unknown option {s}; see fella help")),
            s => {
                if o.process.is_some() {
                    return Err(format!("unexpected {s}; see fella help"));
                }
                o.process = Some(s.to_string());
            }
        }
    }
    Ok(o)
}

fn run(args: &[String]) -> Result<(), String> {
    let Some((command, rest)) = args.split_first() else {
        print!("{HELP}");
        return Ok(());
    };
    match command.as_str() {
        "help" | "-h" | "--help" => {
            print!("{HELP}");
            Ok(())
        }
        "version" | "--version" | "-V" => {
            println!("fella {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "init" => init::run(rest),
        "agents" => agents::run(rest),
        "connectors" => connectors::run(rest),
        "skills" => skills::run(rest),
        "plugins" => plugins::run(rest),
        "update" => {
            let [dir] = rest else {
                return Err("usage: fella update app/versions/<version>".into());
            };
            update::run(std::path::Path::new(dir))
        }
        command => {
            let o = options(rest)?;
            let config = config::load(&o.config)?;
            match command {
                "up" => up(&config, o.foreground),
                "down" => down(&config),
                "restart" => {
                    // Asked first, so a system that could not start again
                    // is not stopped.
                    can_start_at_login()?;
                    down(&config)?;
                    up(&config, false)
                }
                "status" => show_status(&config, o.json),
                "logs" => {
                    let process = o.process.unwrap_or("fella".into());
                    if process != "fella" && !config.processes.iter().any(|p| p.name == process) {
                        let names: Vec<&str> =
                            config.processes.iter().map(|p| p.name.as_str()).collect();
                        return Err(format!(
                            "no process {process}; processes: fella, {}",
                            names.join(", ")
                        ));
                    }
                    logs::tail(
                        &places::log_dir(&config.name).join(format!("{process}.log")),
                        o.lines,
                        o.follow,
                    )
                }
                "check" => {
                    if !config.before_start.is_empty() {
                        println!(
                            "{}: before start: {}",
                            config.name,
                            config.before_start.join(" ")
                        );
                    }
                    println!(
                        "{}: {} process(es), in starting order:",
                        config.name,
                        config.processes.len()
                    );
                    for p in &config.processes {
                        let after = if p.after.is_empty() {
                            String::new()
                        } else {
                            format!(" after {}", p.after.join(", "))
                        };
                        let how = match (&p.ready, p.once) {
                            (_, true) => " runs once".to_string(),
                            (Some(r), _) => format!(" ready at {r}"),
                            (None, _) => String::new(),
                        };
                        println!(
                            "  {}{after}{how}{}",
                            p.name,
                            if p.optional { " (optional)" } else { "" }
                        );
                    }
                    Ok(())
                }
                "supervise" => supervise_here(config),
                "invite" => {
                    let name = o.process.ok_or("usage: fella invite NAME [-c FILE]")?;
                    invite(&config, &name)
                }
                other => Err(format!("unknown command {other}; see fella help")),
            }
        }
    }
}

/// Invites a person to the console by running the system's server program
/// as `fella-server invite NAME`, with the settings `fella up` gives the
/// server. Those settings hold the console's address, so the link printed
/// is the one the person can open.
fn invite(config: &Config, name: &str) -> Result<(), String> {
    let server = config
        .processes
        .iter()
        // The one that serves: `migrate` runs fella-server too, with the
        // database owner's settings and not the server's.
        .find(|p| {
            std::path::Path::new(&p.program)
                .file_name()
                .is_some_and(|f| f == "fella-server")
                && p.args.first().is_some_and(|a| a == "serve")
        })
        .ok_or("no process runs fella-server serve in this system")?;
    let status = std::process::Command::new(&server.program)
        .args(["invite", name])
        .current_dir(&server.dir)
        .envs(server.env.iter().map(|(k, v)| (k, v)))
        .status()
        .map_err(|e| format!("{}: {e}", server.program))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("fella-server invite ended with {status}"))
    }
}

fn supervise_here(config: Config) -> Result<(), String> {
    let config = before_start(config);
    tokio::runtime::Runtime::new()
        .map_err(|e| e.to_string())?
        .block_on(supervise::run(config))
}

/// Runs the file's `[start] before` command, if any, then reads the file
/// again, as the command may have rewritten it (RFC 0003). A command that
/// fails, or a file that no longer reads, is said and does not keep the
/// processes from starting: the file as it was read first is used.
fn before_start(config: Config) -> Config {
    let Some((program, args)) = config.before_start.split_first() else {
        return config;
    };
    let dir = config.path.parent().unwrap_or(std::path::Path::new("/"));
    let ran = std::process::Command::new(program)
        .args(args)
        .current_dir(dir)
        .envs(config.env.iter().cloned())
        .env("FELLA_CONFIG", &config.path)
        .status();
    match ran {
        Ok(s) if s.success() => {}
        Ok(s) => eprintln!("{}: before start: {program} failed ({s})", config.name),
        Err(e) => eprintln!("{}: before start: {program}: {e}", config.name),
    }
    match config::load(&config.path) {
        Ok(again) => again,
        Err(e) => {
            eprintln!(
                "{}: after before start, the file no longer reads ({e}); starting it as read first",
                config.name
            );
            config
        }
    }
}

/// The supervisor's status, if it is running now.
fn current(config: &Config) -> Result<Option<status::Status>, String> {
    Ok(status::read(&places::status_file(&config.name))?
        .filter(|s| !s.ended && status::alive(s.supervisor_pid)))
}

fn can_start_at_login() -> Result<(), String> {
    if cfg!(target_os = "macos") {
        return Ok(());
    }
    Err("starting at login is for macOS for now; run `fella up --foreground` under your own service manager".into())
}

fn up(config: &Config, foreground: bool) -> Result<(), String> {
    if foreground {
        return supervise_here(config.clone());
    }
    can_start_at_login()?;
    if launchd::loaded(&config.name) || current(config)?.is_some() {
        println!("{} is already running.", config.name);
        return show_status(config, false);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let began = status::now();
    launchd::install(config, &exe)?;
    println!("{}: starting, and at every login from now on", config.name);
    wait_until_up(config, began, Duration::from_secs(120))
}

/// Waits for every process that others need to be up, showing the status
/// when it is, when a process fails, or after `timeout`.
fn wait_until_up(config: &Config, began: u64, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    let file = places::status_file(&config.name);
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let Some(s) = status::read(&file)?.filter(|s| s.started >= began && !s.ended) else {
            if Instant::now() > deadline {
                return Err(format!(
                    "the supervisor did not start; see fella logs -c {}",
                    config.path.display()
                ));
            }
            continue;
        };
        let up = s
            .processes
            .iter()
            .all(|p| p.state.lets_others_start() || p.optional && p.state == State::Failed);
        let failed: Vec<&str> = s
            .processes
            .iter()
            .filter(|p| p.state == State::Failed && !p.optional)
            .map(|p| p.name.as_str())
            .collect();
        if up || !failed.is_empty() || Instant::now() > deadline {
            print!("\n{}", status::render(&s, true, status::now()));
            if !failed.is_empty() {
                return Err(format!(
                    "{} failed; see fella logs {}",
                    failed.join(", "),
                    failed[0]
                ));
            }
            if !up {
                return Err(format!(
                    "not every process is up after {} seconds; see fella status",
                    timeout.as_secs()
                ));
            }
            return Ok(());
        }
    }
}

fn down(config: &Config) -> Result<(), String> {
    let running = current(config)?;
    if cfg!(target_os = "macos") && launchd::loaded(&config.name) {
        launchd::remove(&config.name)?;
    } else if let Some(s) = &running {
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &s.supervisor_pid.to_string()])
            .status();
    } else {
        println!("{} is not running.", config.name);
        return Ok(());
    }
    println!("{}: stopping", config.name);
    // Wait for the supervisor to stop every process and finish.
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        if current(config)?.is_none() {
            println!("{}: stopped", config.name);
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    Err("the supervisor has not stopped after two minutes; see fella logs".into())
}

fn show_status(config: &Config, json: bool) -> Result<(), String> {
    let file = places::status_file(&config.name);
    let Some(s) = status::read(&file)? else {
        println!("{} has not been started with fella.", config.name);
        return Ok(());
    };
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&s).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let running = !s.ended && status::alive(s.supervisor_pid);
    print!("{}", status::render(&s, running, status::now()));
    Ok(())
}
