//! `fella plugins`: a project's plugins through the server's `/v1`
//! (control-plane RFC 0064, section 2). A plugin is a Tuff pack of skills
//! and MCP servers. Every change is planned first: the plan is printed,
//! with what a scan of its files found, and applied only by its
//! fingerprint, after the person says yes or names that fingerprint.

use agentfellows_client::{
    Error, NewPluginPlan, Plugin, PluginApplied, PluginArchive, PluginOp, PluginPlan,
    PluginPlanned, PluginScan, PluginSource,
};

use crate::args::Args;
use crate::ask;
use crate::server::{self, Server};

pub const HELP: &str = "fella plugins: the project's plugins, Tuff packs of skills and MCP servers

usage:
  fella plugins add SOURCE [--path DIR | --paths a,b] [--trusted]
  fella plugins add --archive URL --archive-fingerprint sha256:... [--trusted]
  fella plugins list
  fella plugins show NAME
  fella plugins update NAME
  fella plugins scan NAME
  fella plugins trust NAME
  fella plugins remove NAME

A SOURCE is github.com/OWNER/REPO@TAG, or any Git URL with @TAG or @BRANCH;
with no @, the newest release tag. --path names the folder holding the
pack when it is not at the top. --paths picks folders of skills from a
repository that is no pack, which is then named with --name; an archive
picked with --paths is also given a --version of three numbers.

add, update, trust and remove print the plan, with what a scan of the
files found, and ask before applying it. With --yes they apply without
asking only with --fingerprint, the fingerprint of the plan printed
before, so a script applies only a plan someone read. With --json and
no --yes, they print the plan as JSON and apply nothing.

options:
  --json              print the server's answer as JSON
  -c, --config FILE   the system's fella.toml (default: ./fella.toml, or FELLA_CONFIG)
";

pub fn run(args: &[String]) -> Result<(), String> {
    let a = Args::read(
        args,
        &[
            "--path",
            "--paths",
            "--archive",
            "--archive-fingerprint",
            "--fingerprint",
            "--name",
            "--version",
            "--about",
        ],
        &["--json", "--yes", "--trusted"],
    )?;
    let Some((command, rest)) = a.words.split_first() else {
        print!("{HELP}");
        return Ok(());
    };
    if command == "help" {
        print!("{HELP}");
        return Ok(());
    }
    // Refused before anything is asked of the server: --yes alone would
    // apply a plan nobody read.
    if a.has("--yes") && a.value("--fingerprint").is_none() {
        return Err(
            "--yes applies only a plan someone read: add --fingerprint with the fingerprint printed with the plan, from the same command without --yes"
                .into(),
        );
    }
    let server = server::find(&a.config())?;
    let one = || -> Result<&str, String> {
        match rest {
            [name] => Ok(name.as_str()),
            _ => Err(format!("usage: fella plugins {command} NAME")),
        }
    };
    let json = a.has("--json");
    let go = Go {
        server: &server,
        json,
        fingerprint: a.value("--fingerprint"),
    };
    match command.as_str() {
        "list" => list(&server, json),
        "show" => show(&server, one()?, json),
        "scan" => scan(&server, one()?, json),
        "add" => {
            let source = source(&a, rest)?;
            go.change(NewPluginPlan {
                op: PluginOp::Install,
                source: Some(source),
                name: a.value("--name").map(String::from),
                trusted: a.has("--trusted"),
                take_over: false,
            })
        }
        "update" => {
            let name = one()?;
            let plugin = get(&server, name)?;
            if plugin.trusted && !json {
                println!(
                    "{name} is trusted at what is installed now; a new release is not, until you trust it again with fella plugins trust {name}."
                );
            }
            go.change(NewPluginPlan {
                op: PluginOp::Update,
                source: None,
                name: Some(name.to_string()),
                trusted: false,
                take_over: false,
            })
        }
        "trust" => {
            let name = one()?;
            let plugin = get(&server, name)?;
            if plugin.trusted {
                println!("{name} is trusted already.");
                return Ok(());
            }
            go.change(NewPluginPlan {
                op: PluginOp::Update,
                source: Some(as_checked(&plugin)?),
                name: Some(name.to_string()),
                trusted: true,
                take_over: false,
            })
        }
        "remove" => go.change(NewPluginPlan {
            op: PluginOp::Remove,
            source: None,
            name: Some(one()?.to_string()),
            trusted: false,
            take_over: false,
        }),
        other => Err(format!(
            "unknown command plugins {other}; see fella plugins help"
        )),
    }
}

/// The source `add` names: a Git repository from its one word, or an
/// archive from `--archive`.
fn source(a: &Args, rest: &[String]) -> Result<PluginSource, String> {
    let paths: Vec<String> = a
        .value("--paths")
        .map(|p| {
            p.split(',')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    match (a.value("--archive"), rest) {
        (Some(url), []) => {
            let fingerprint = a.value("--archive-fingerprint").ok_or(
                "an archive is installed only with its fingerprint: --archive-fingerprint sha256:...",
            )?;
            Ok(PluginSource::Archive(PluginArchive {
                url: url.to_string(),
                fingerprint: fingerprint.to_string(),
                paths,
                version: a.value("--version").map(String::from),
                about: a.value("--about").map(String::from),
            }))
        }
        (None, [word]) => Ok(git_source(word, a.value("--path"), paths)),
        _ => Err("usage: fella plugins add SOURCE, or fella plugins add --archive URL --archive-fingerprint sha256:...".into()),
    }
}

/// A Git repository named as `github.com/OWNER/REPO@REF` or any Git URL
/// with `@REF`. A Git ref never holds a `:`, so in
/// `git@github.com:owner/repo` the `@` starts no ref.
fn git_source(word: &str, path: Option<&str>, paths: Vec<String>) -> PluginSource {
    let (url, git_ref) = match word.rsplit_once('@') {
        Some((url, r)) if !r.contains(':') && !url.is_empty() => (url, Some(r.to_string())),
        _ => (word, None),
    };
    // A bare host and path, as people copy it, is reached over HTTPS.
    let url = if url.contains("://") || url.contains('@') {
        url.to_string()
    } else {
        format!("https://{url}")
    };
    PluginSource::Git {
        url,
        git_ref,
        path: path.map(String::from),
        paths,
    }
}

/// The source to name to trust `plugin`: what a person can have checked.
/// A repository is named at the very commit installed, in full; an
/// archive by the fingerprint it was installed with (RFC 0055).
fn as_checked(plugin: &Plugin) -> Result<PluginSource, String> {
    match &plugin.source {
        PluginSource::Git {
            url, path, paths, ..
        } => {
            let commit = plugin.fingerprint.strip_prefix("git:").ok_or(format!(
                "{} has no commit on record to trust it at",
                plugin.name
            ))?;
            Ok(PluginSource::Git {
                url: url.clone(),
                git_ref: Some(commit.to_string()),
                path: path.clone(),
                paths: paths.clone(),
            })
        }
        archive => Ok(archive.clone()),
    }
}

fn get(server: &Server, name: &str) -> Result<Plugin, String> {
    server::block_on(server.client.plugin(name))?.map_err(|e| {
        if e.code() == Some("not_found") {
            format!("no plugin {name} is installed; see fella plugins list")
        } else {
            server.explain(e)
        }
    })
}

/// A source as people write it.
fn source_text(s: &PluginSource) -> String {
    match s {
        PluginSource::Git {
            url, git_ref, path, ..
        } => {
            let mut out = url.trim_start_matches("https://").to_string();
            if let Some(r) = git_ref {
                out.push_str(&format!("@{r}"));
            }
            if let Some(p) = path {
                out.push_str(&format!(", folder {p}"));
            }
            out
        }
        PluginSource::Archive(a) => a.url.clone(),
    }
}

/// The MCP servers a plugin brought that no person has added yet.
fn waiting(p: &Plugin) -> Vec<String> {
    p.servers
        .iter()
        .filter(|s| s.added.is_none())
        .map(|s| s.name.clone())
        .collect()
}

fn list(server: &Server, json: bool) -> Result<(), String> {
    let plugins = server::block_on(server.client.plugins())?.map_err(|e| server.explain(e))?;
    if json {
        return server::print_json(&plugins);
    }
    if plugins.is_empty() {
        println!("No plugins are installed. Add one with fella plugins add SOURCE.");
        return Ok(());
    }
    let mut rows = vec![
        ["NAME", "VERSION", "TRUSTED", "SKILLS", "WAITING", "SOURCE"]
            .map(String::from)
            .to_vec(),
    ];
    for p in &plugins {
        rows.push(vec![
            p.name.clone(),
            p.version.clone(),
            if p.trusted { "yes" } else { "no" }.to_string(),
            p.skills.len().to_string(),
            waiting(p).len().to_string(),
            source_text(&p.source),
        ]);
    }
    print!("{}", ask::table(&rows));
    Ok(())
}

fn show(server: &Server, name: &str, json: bool) -> Result<(), String> {
    let p = get(server, name)?;
    if json {
        return server::print_json(&p);
    }
    println!("{}, version {} of the pack {}", p.name, p.version, p.pack);
    println!("  source     {}", source_text(&p.source));
    println!("  installed  {}", p.fingerprint);
    println!(
        "  trusted    {}",
        if p.trusted {
            "yes".to_string()
        } else {
            format!("no: its skills are outside content (fella plugins trust {name})")
        }
    );
    println!("  skills     {}", ask::names(&p.skills));
    println!(
        "  since      {}, changed {}",
        p.installed_at.format("%Y-%m-%d %H:%M UTC"),
        p.updated_at.format("%Y-%m-%d %H:%M UTC")
    );
    print_waiting(server, &p);
    Ok(())
}

/// The plugin's MCP servers waiting for a person, with where to add them:
/// a connection's secrets and sign-in are entered in the console.
fn print_waiting(server: &Server, p: &Plugin) {
    let waiting = waiting(p);
    if waiting.is_empty() {
        return;
    }
    println!(
        "\nMCP servers waiting for a person to add them, at {}:",
        server.page("/tools")
    );
    for s in p.servers.iter().filter(|s| s.added.is_none()) {
        let at = match (&s.url, s.command.is_empty()) {
            (Some(url), _) => url.clone(),
            (None, false) => s.command.join(" "),
            (None, true) => String::new(),
        };
        let secrets: Vec<String> = s.env.iter().chain(&s.headers).cloned().collect();
        let needs = if secrets.is_empty() {
            String::new()
        } else {
            format!(", needs {}", secrets.join(", "))
        };
        println!("  {} ({} {at}{needs})", s.name, s.transport);
    }
    println!("Until then, an agent given its skills runs without their tools.");
}

fn scan(server: &Server, name: &str, json: bool) -> Result<(), String> {
    let scan = server::block_on(server.client.plugin_scan(name))?.map_err(|e| {
        if e.code() == Some("not_found") {
            format!("no plugin {name} is installed; see fella plugins list")
        } else {
            server.explain(e)
        }
    })?;
    if json {
        return server::print_json(&scan);
    }
    print_scan(&scan);
    Ok(())
}

fn print_scan(scan: &PluginScan) {
    println!(
        "Scan ({}, {} files): {} {}, {} {}",
        scan.scanner,
        scan.files,
        scan.checks,
        if scan.checks == 1 { "check" } else { "checks" },
        scan.notes,
        if scan.notes == 1 { "note" } else { "notes" },
    );
    // Checks first, then notes, as they are worth reading in that order.
    for level in ["check", "note"] {
        for f in scan.findings.iter().filter(|f| f.level == level) {
            let at = match f.line {
                Some(l) => format!("{}:{l}", f.file),
                None => f.file.clone(),
            };
            println!("  {level:<5}  {:<18}  {at}  {}", f.kind, f.what);
        }
    }
    if scan.more > 0 {
        println!("  and {} more", scan.more);
    }
    if !scan.libraries.is_empty() {
        println!(
            "  {} libraries at exact versions were looked up for known vulnerabilities",
            scan.libraries.len()
        );
    }
    println!("A scan is advice: it can miss real problems and flag harmless things.");
}

/// How a change is carried out: the server, how to print, and the
/// fingerprint `--yes` was given, if it was.
struct Go<'a> {
    server: &'a Server,
    json: bool,
    fingerprint: Option<&'a str>,
}

impl Go<'_> {
    /// Plans `request`, shows the plan, and applies it when the person
    /// says yes, or when it is the plan `--fingerprint` names.
    fn change(&self, request: NewPluginPlan) -> Result<(), String> {
        let planned = server::block_on(self.server.client.plan_plugin(&request))?
            .map_err(|e| self.refused(e))?;
        let mut plan = match planned {
            PluginPlanned::Plan(plan) => plan,
            PluginPlanned::Unchanged(plugin) => {
                if self.json {
                    return server::print_json(&serde_json::json!({
                        "unchanged": true,
                        "plugin": plugin,
                    }));
                }
                println!(
                    "{} is unchanged: version {} is the release its source names now.",
                    plugin.name, plugin.version
                );
                return Ok(());
            }
        };
        loop {
            if self.json {
                // With --json and no fingerprint, the plan is the answer: a
                // script reads it, and applies it by its fingerprint later.
                if self.fingerprint.is_none() {
                    return server::print_json(&plan);
                }
            } else {
                print_plan(&plan);
            }
            match self.fingerprint {
                Some(f) if f == plan.fingerprint => {}
                Some(f) => {
                    return Err(format!(
                        "this plan's fingerprint is {}, not {f}: read the plan, then run again with --fingerprint {}",
                        plan.fingerprint, plan.fingerprint
                    ));
                }
                None if !ask::can_ask() => {
                    return Err(format!(
                        "not applied: no one to ask. To apply this plan, run the same command with --yes --fingerprint {}",
                        plan.fingerprint
                    ));
                }
                None => {
                    if !ask::yes("Apply?")? {
                        eprintln!("Nothing changed.");
                        return Ok(());
                    }
                }
            }
            let applied =
                server::block_on(self.server.client.apply_plugin(&plan.id, &plan.fingerprint))?
                    .map_err(|e| self.refused(e))?;
            match applied {
                PluginApplied::Done(plugin) => return self.done(&plan, plugin),
                PluginApplied::Changed(newer) => {
                    eprintln!(
                        "\nThe source changed since this plan was made. Here is the plan it makes now."
                    );
                    plan = newer;
                }
            }
        }
    }

    fn done(&self, plan: &PluginPlan, plugin: Option<Plugin>) -> Result<(), String> {
        let Some(plugin) = plugin else {
            if self.json {
                return server::print_json(&serde_json::json!({ "removed": plan.name }));
            }
            println!("{}: removed", plan.name);
            return Ok(());
        };
        if self.json {
            return server::print_json(&plugin);
        }
        let did = match plan.op {
            PluginOp::Install => "installed",
            PluginOp::Update if plan.from_version.as_deref() == Some(&plan.version) => {
                if plugin.trusted { "trusted" } else { "applied" }
            }
            PluginOp::Update => "updated",
            PluginOp::Remove => "removed",
        };
        println!(
            "{}: {did}, version {}, skills {}",
            plugin.name,
            plugin.version,
            ask::names(&plugin.skills)
        );
        print_waiting(self.server, &plugin);
        Ok(())
    }

    /// A refused plan or apply, said with what to do.
    fn refused(&self, e: Error) -> String {
        match e.code() {
            Some("gone") => format!(
                "{e}. The plan expired or was replaced: run the command again for a new one"
            ),
            Some("git_missing") => {
                format!("{e}. Install git on the server's machine, or install from an archive")
            }
            Some("sign_in_again") => format!("{e}. Sign in again, or use the system's key"),
            _ => self.server.explain(e),
        }
    }
}

fn print_plan(plan: &PluginPlan) {
    let what = match plan.op {
        PluginOp::Install => "Install",
        PluginOp::Update => "Update",
        PluginOp::Remove => "Remove",
    };
    let versions = match &plan.from_version {
        Some(from) if from != &plan.version => format!("{from} to {}", plan.version),
        _ => plan.version.clone(),
    };
    println!("{what} {} ({} {versions})", plan.name, plan.pack);
    if !plan.source_fingerprint.is_empty() {
        println!("  from {}", plan.source_fingerprint);
    }
    if !plan.skills.is_empty() {
        println!("\nSkills:");
        for s in &plan.skills {
            let files = match s.files {
                Some(1) => ", 1 file".to_string(),
                Some(n) => format!(", {n} files"),
                None => String::new(),
            };
            let about = if s.description.is_empty() {
                String::new()
            } else {
                format!(": {}", s.description)
            };
            println!(
                "  {} {} ({}{files}){about}",
                mark(&s.change),
                s.name,
                s.change
            );
        }
    }
    if !plan.mcp_servers.is_empty() {
        println!("\nMCP servers, each waiting for a person to add it:");
        for s in &plan.mcp_servers {
            let code = if s.runs_code {
                ", runs code on the machine"
            } else {
                ""
            };
            println!("  {} {} ({}{code})", mark(&s.change), s.name, s.change);
        }
    }
    if !plan.notes.is_empty() {
        println!("\nNotes:");
        for n in &plan.notes {
            println!("  {n}");
        }
    }
    if let Some(scan) = &plan.scan {
        println!();
        print_scan(scan);
    }
    if plan.op != PluginOp::Remove {
        println!(
            "\nTrusted: {}",
            if plan.trusted {
                "yes"
            } else {
                "no. Its skills are outside content: a run given one sends only through a person's approval"
            }
        );
    }
    let minutes = (plan.expires_at.timestamp() - now_seconds()).max(0) / 60;
    println!("Fingerprint: {}", plan.fingerprint);
    println!(
        "The plan expires at {} (in {minutes} minutes).\n",
        plan.expires_at.format("%H:%M UTC")
    );
}

/// Seconds since 1970, to compare with a record's time.
fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `+`, `~` or `-` for a process new, changed or removed.
fn mark(change: &str) -> &'static str {
    match change {
        "new" => "+",
        "removed" => "-",
        _ => "~",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(word: &str) -> (String, Option<String>) {
        match git_source(word, None, Vec::new()) {
            PluginSource::Git { url, git_ref, .. } => (url, git_ref),
            _ => unreachable!(),
        }
    }

    #[test]
    fn git_sources_read_as_people_write_them() {
        assert_eq!(
            git("github.com/acme/kit@v1.2.0"),
            ("https://github.com/acme/kit".into(), Some("v1.2.0".into()))
        );
        assert_eq!(
            git("github.com/acme/kit"),
            ("https://github.com/acme/kit".into(), None)
        );
        assert_eq!(
            git("https://git.example.com/kit.git@release/2"),
            (
                "https://git.example.com/kit.git".into(),
                Some("release/2".into())
            )
        );
        assert_eq!(
            git("git@github.com:acme/kit.git"),
            ("git@github.com:acme/kit.git".into(), None)
        );
        assert_eq!(
            git("git@github.com:acme/kit.git@main"),
            ("git@github.com:acme/kit.git".into(), Some("main".into()))
        );
    }

    #[test]
    fn yes_without_a_fingerprint_is_refused_before_asking_the_server() {
        // No system here: were it asked, the error would be about the server.
        let args: Vec<String> = [
            "add",
            "github.com/acme/kit@v1",
            "--yes",
            "-c",
            "/nowhere/fella.toml",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let e = run(&args).unwrap_err();
        assert!(e.contains("--fingerprint"), "{e}");
    }

    #[test]
    fn a_repository_is_trusted_at_its_commit() {
        let commit = "a".repeat(40);
        let p: Plugin = serde_json::from_value(serde_json::json!({
            "name": "kit", "pack": "acme/kit", "version": "1.2.0",
            "source": { "git": { "url": "https://github.com/acme/kit", "ref": "v1.2.0" } },
            "fingerprint": format!("git:{commit}"), "trusted": false, "skills": [],
            "installed_at": "2026-12-15T10:00:00Z", "updated_at": "2026-12-15T10:00:00Z"
        }))
        .unwrap();
        match as_checked(&p).unwrap() {
            PluginSource::Git { git_ref, .. } => assert_eq!(git_ref, Some(commit)),
            _ => unreachable!(),
        }
    }
}
