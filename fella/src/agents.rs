//! `fella agents`: the project's agents, through its server. `add` makes
//! an agent from an agent file, the way a person would write one down: its
//! settings between `---` lines at the top, its instructions below.
//!
//! ```text
//! ---
//! name: On-call
//! harness: claude-code
//! tools:
//!   - gh.issue_read
//!   - gh.create_pull_request
//! ---
//!
//! You are an on-call engineer ...
//! ```
//!
//! The settings are a small part of YAML, read by hand: `key: value`
//! lines, and lists written as `- item` lines under their key.

use agentfellows_client::{Agent, MemberKind, MemberStatus, NewMember, Settings};

use crate::args::Args;
use crate::server::{self, Server};

pub const HELP: &str = "fella agents: the project's agents, through its server

usage:
  fella agents add FILE [--profile NAME] [--update] [--json]
                                an agent made from its file: settings between
                                --- lines at the top, instructions below

The settings an agent file may have:
  name              its name (needed)
  about             one line of what it is for
  harness           talk, claude-code, opencode or pi; the server's default if none
  model             the model; the system's FELLA_MODEL if none
  profile           the provider profile's name; the project's only one if none
  daily_budget_usd  what it may spend a day; 2 if none
  run_minutes       a run's time limit; the server's default, 15, if none
  tools             the tools it may use, a `- name` line each, from the catalog
  hosts             the hosts a sandboxed agent may reach, a `- host` line each

Every tool must be in the project's catalog first: a person switches an MCP
server's tools on in the console, on the Tools page. An agent of the same name
is left as it is unless --update gives it these settings as a new revision.
";

/// What an agent file says.
#[derive(Debug, Default, PartialEq)]
struct AgentFile {
    name: String,
    about: Option<String>,
    harness: Option<String>,
    model: Option<String>,
    profile: Option<String>,
    daily_budget_usd: Option<f64>,
    run_minutes: Option<i64>,
    tools: Vec<String>,
    hosts: Vec<String>,
    instructions: String,
}

const KEYS: [&str; 9] = [
    "name",
    "about",
    "harness",
    "model",
    "profile",
    "daily_budget_usd",
    "run_minutes",
    "tools",
    "hosts",
];

pub fn run(args: &[String]) -> Result<(), String> {
    let a = Args::read(args, &["--profile"], &["--json", "--update"])?;
    let Some((command, rest)) = a.words.split_first() else {
        print!("{HELP}");
        return Ok(());
    };
    match (command.as_str(), rest) {
        ("help", _) => {
            print!("{HELP}");
            Ok(())
        }
        ("add", [file]) => {
            let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
            let agent = parse(&text).map_err(|e| format!("{file}: {e}"))?;
            let server = server::find(&a.config())?;
            add(
                &server,
                agent,
                a.value("--profile"),
                a.has("--update"),
                a.has("--json"),
            )
        }
        ("add", _) => Err("usage: fella agents add FILE".into()),
        (other, _) => Err(format!(
            "unknown command agents {other}; see fella agents help"
        )),
    }
}

/// Reads an agent file: its settings, then its instructions.
fn parse(text: &str) -> Result<AgentFile, String> {
    let text = text.replace("\r\n", "\n");
    let rest = text
        .strip_prefix("---\n")
        .ok_or("an agent file starts with a --- line, then its settings")?;
    // The settings end at the next line that is only `---`.
    let end = rest
        .find("\n---\n")
        .map(|i| (i, i + 5))
        .or_else(|| rest.strip_suffix("\n---").map(|r| (r.len(), rest.len())))
        .ok_or("the settings end with a --- line, and none was found")?;
    let (head, body) = (&rest[..end.0], &rest[end.1..]);

    let mut file = AgentFile {
        instructions: body.trim().to_string(),
        ..AgentFile::default()
    };
    // The list a `- item` line belongs to, set by the `key:` line above it.
    let mut list: Option<&str> = None;
    for (n, line) in head.lines().enumerate() {
        let at = || format!("line {}", n + 2);
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            let item = unquote(item.trim()).to_string();
            match list {
                Some("tools") => file.tools.push(item),
                Some("hosts") => file.hosts.push(item),
                _ => return Err(format!("{}: a - item belongs under tools: or hosts:", at())),
            }
            continue;
        }
        let (key, value) = trimmed
            .split_once(':')
            .ok_or_else(|| format!("{}: expected key: value, found {trimmed}", at()))?;
        let (key, value) = (key.trim(), unquote(value.trim()));
        if !KEYS.contains(&key) {
            return Err(format!(
                "{}: unknown setting {key}; an agent file may have {}",
                at(),
                KEYS.join(", ")
            ));
        }
        list = None;
        let text = || Some(value.to_string()).filter(|v| !v.is_empty());
        let number = |what: &str| -> Result<f64, String> {
            value
                .parse()
                .map_err(|_| format!("{}: {key} is {what}, found {value}", at()))
        };
        match key {
            "name" => file.name = value.to_string(),
            "about" => file.about = text(),
            "harness" => file.harness = text(),
            "model" => file.model = text(),
            "profile" => file.profile = text(),
            "daily_budget_usd" => file.daily_budget_usd = Some(number("dollars, such as 2")?),
            "run_minutes" => file.run_minutes = Some(number("minutes, such as 15")? as i64),
            // `tools:` alone starts a list; `tools: []` is none.
            "tools" | "hosts" if value.is_empty() || value == "[]" => list = Some(key),
            _ => {
                return Err(format!(
                    "{}: write {key} as a list, a `- name` line each",
                    at()
                ));
            }
        }
    }
    if file.name.is_empty() {
        return Err("the settings need a name, such as name: On-call".into());
    }
    if file.instructions.is_empty() {
        return Err("the instructions, below the settings, are empty".into());
    }
    Ok(file)
}

/// A value without the quotes around it, if it has them.
fn unquote(value: &str) -> &str {
    for q in ['"', '\''] {
        if let Some(inner) = value.strip_prefix(q).and_then(|v| v.strip_suffix(q)) {
            return inner;
        }
    }
    value
}

/// The settings the server keeps, from the file and the choices made for
/// what it leaves out.
fn settings(file: &AgentFile, profile_id: &str, model: &str) -> Settings {
    Settings {
        instructions: file.instructions.clone(),
        profile_id: Some(profile_id.to_string()),
        model: Some(model.to_string()),
        harness: file.harness.clone().unwrap_or_default(),
        daily_budget_usd: file.daily_budget_usd.unwrap_or(2.0),
        run_minutes: file.run_minutes.unwrap_or(0),
        // Always a list, so the agent has these tools and no others.
        tools: Some(file.tools.clone()),
        hosts: file.hosts.clone(),
        about: file.about.clone(),
        ..Settings::default()
    }
}

fn add(
    server: &Server,
    file: AgentFile,
    profile: Option<&str>,
    update: bool,
    json: bool,
) -> Result<(), String> {
    let explain = |e| server.explain(e);
    let client = &server.client;

    // Every tool in the catalog first: a missing one is a person's to
    // switch on, and saying which is more use than the server's refusal.
    let catalog = server::block_on(client.tools())?.map_err(explain)?;
    let missing: Vec<&str> = file
        .tools
        .iter()
        .filter(|t| !catalog.iter().any(|c| &c.name == *t))
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "not in the project's catalog: {}. A person switches them on in the console, on the Tools page: {}",
            missing.join(", "),
            console(server, "/tools")
        ));
    }

    let profile_id = find_profile(server, profile.or(file.profile.as_deref()))?;
    let model =
        file.model.clone().or_else(|| server.model.clone()).ok_or(
            "the file names no model, and app.env has no FELLA_MODEL: add model: to the file",
        )?;
    let settings = settings(&file, &profile_id, &model);

    let members = server::block_on(client.members())?.map_err(explain)?;
    let same = members
        .iter()
        .find(|m| m.kind == MemberKind::Agent && m.place.name == file.name);
    let (id, made) = match same {
        Some(m) if m.status == MemberStatus::Retired => {
            return Err(format!(
                "a retired agent is named {}, and names are kept: choose another name",
                file.name
            ));
        }
        Some(m) if !update => {
            return Err(format!(
                "an agent named {} exists ({}); add --update to give it these settings as a new revision",
                file.name, m.id
            ));
        }
        Some(m) => (m.id.clone(), false),
        None => {
            let m = server::block_on(client.add_member(&NewMember::agent(&file.name)))?
                .map_err(explain)?;
            (m.id, true)
        }
    };
    let agent: Agent = server::block_on(client.revise_agent(&id, &settings))?.map_err(|e| {
        if made {
            format!(
                "made {} ({id}), but its settings were refused: {}. Fix the file, then run this again with --update",
                file.name,
                server.explain(e)
            )
        } else {
            server.explain(e)
        }
    })?;

    if json {
        return server::print_json(&serde_json::json!({
            "id": agent.member.id,
            "name": agent.member.place.name,
            "revision": agent.revision,
            "settings": agent.settings,
        }));
    }
    let s = &agent.settings;
    println!(
        "{} {} ({}), revision {}: {}, {}, {} {}, ${:.2} a day.",
        if made { "Made" } else { "Updated" },
        agent.member.place.name,
        agent.member.id,
        agent.revision,
        if s.harness.is_empty() {
            "the server's harness"
        } else {
            &s.harness
        },
        s.model.as_deref().unwrap_or(""),
        file.tools.len(),
        if file.tools.len() == 1 {
            "tool"
        } else {
            "tools"
        },
        s.daily_budget_usd,
    );
    println!(
        "Its page, to change it or give it a task: {}",
        console(server, &format!("/agents/{}", agent.member.id))
    );
    Ok(())
}

/// The provider profile's id: the one named, or the project's only one.
fn find_profile(server: &Server, name: Option<&str>) -> Result<String, String> {
    let profiles = server::block_on(server.client.profiles())?.map_err(|e| server.explain(e))?;
    let names = || {
        profiles
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match (name, profiles.as_slice()) {
        (Some(n), _) => profiles
            .iter()
            .find(|p| p.name == n)
            .map(|p| p.id.clone())
            .ok_or_else(|| {
                format!(
                    "no provider profile named {n}; the project has: {}",
                    names()
                )
            }),
        (None, [only]) => Ok(only.id.clone()),
        (None, []) => {
            Err("the project has no provider profile; add one on the console's Models page".into())
        }
        (None, _) => Err(format!(
            "the project has several provider profiles: name one with --profile or profile: ({})",
            names()
        )),
    }
}

/// A console page's address, at `localhost`: passkeys are made for the
/// name the console was opened at, and `fella invite` links to localhost.
fn console(server: &Server, path: &str) -> String {
    server.page(path).replace("://127.0.0.1", "://localhost")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON_CALL: &str = "---\nname: On-call\nabout: \"Fixes bugs: one at a time.\"\nharness: claude-code\nmodel: claude-sonnet-5-5\ndaily_budget_usd: 2\nrun_minutes: 15\ntools:\n  - gh.issue_read\n  - 'gh.push_files'\n---\n\nYou are an on-call engineer.\n\nChange only what the fix needs.\n";

    #[test]
    fn reads_the_settings_and_the_instructions() {
        let f = parse(ON_CALL).unwrap();
        assert_eq!(f.name, "On-call");
        assert_eq!(f.about.as_deref(), Some("Fixes bugs: one at a time."));
        assert_eq!(f.harness.as_deref(), Some("claude-code"));
        assert_eq!(f.daily_budget_usd, Some(2.0));
        assert_eq!(f.run_minutes, Some(15));
        assert_eq!(f.tools, ["gh.issue_read", "gh.push_files"]);
        assert_eq!(
            f.instructions,
            "You are an on-call engineer.\n\nChange only what the fix needs."
        );
    }

    #[test]
    fn fills_in_what_the_file_leaves_out() {
        let f = parse("---\nname: Pixel\n---\nSay hello.").unwrap();
        let s = settings(&f, "p1", "qwen2.5:7b");
        assert_eq!(s.daily_budget_usd, 2.0);
        assert_eq!(s.model.as_deref(), Some("qwen2.5:7b"));
        assert_eq!(s.profile_id.as_deref(), Some("p1"));
        assert_eq!(s.harness, "");
        // No tools is an empty list, not the role's tools.
        assert_eq!(s.tools, Some(vec![]));
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        let cases = [
            ("name: Pixel\n", "starts with a --- line"),
            ("---\nname: Pixel\n", "end with a --- line"),
            (
                "---\nname: Pixel\nmodle: x\n---\nHi",
                "unknown setting modle",
            ),
            (
                "---\nname: Pixel\ntools: gh.issue_read\n---\nHi",
                "as a list",
            ),
            (
                "---\nname: Pixel\n- gh.issue_read\n---\nHi",
                "belongs under tools",
            ),
            (
                "---\nname: Pixel\ndaily_budget_usd: lots\n---\nHi",
                "dollars",
            ),
            ("---\nabout: x\n---\nHi", "need a name"),
            ("---\nname: Pixel\n---\n\n", "instructions"),
        ];
        for (text, why) in cases {
            let e = parse(text).unwrap_err();
            assert!(e.contains(why), "{text:?}: {e}");
        }
    }

    #[test]
    fn reads_windows_line_ends_and_a_last_line_of_dashes() {
        let f = parse("---\r\nname: Pixel\r\n---\r\nHi\r\n").unwrap();
        assert_eq!(f.instructions, "Hi");
        assert!(parse("---\nname: Pixel\n---").is_err());
    }
}
