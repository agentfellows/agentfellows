//! A plugin's libraries looked up for known vulnerabilities (RFC 0058):
//! the libraries its dependency lists name at an exact version, asked of
//! an OSV server (the open vulnerability database at `api.osv.dev`, or
//! one the server is given), so a scan says which have known problems.
//!
//! Only each library's ecosystem, name and version are sent; never a file,
//! a project or a person. A library given as a range, `^1.2` or `>=2`,
//! has no one version to ask about, and is counted as not looked up. Like
//! the rest of the scan, the answer is advice: OSV lists what has been
//! reported, and a library it does not know is not proof of safety.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::plugin_scan::{Finding, Level, Scan};

/// The OSV server asked when the server is given none.
pub const OSV: &str = "https://api.osv.dev";

/// At most this many libraries are asked about for one plugin.
pub const MAX_LIBRARIES: usize = 500;

/// How long OSV is waited for.
const WAIT: Duration = Duration::from_secs(15);

/// At most this many vulnerability ids are named in one finding.
const IDS_NAMED: usize = 5;

/// One library a dependency list names at an exact version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    /// OSV's name for where it comes from: `PyPI`, `npm`, `crates.io`, `Go`.
    pub ecosystem: String,
    pub name: String,
    pub version: String,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}

/// The libraries `text`, the file at `path`, names at an exact version,
/// and how many it names without one.
pub fn in_file(path: &str, text: &str) -> (Vec<Library>, usize) {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    let mut out = Vec::new();
    let mut loose = 0;
    let mut add = |ecosystem: &str, name: &str, version: &str, line: Option<usize>| {
        out.push(Library {
            ecosystem: ecosystem.into(),
            name: name.into(),
            version: version.into(),
            file: path.into(),
            line,
        })
    };
    match name.as_str() {
        "requirements.txt" => {
            for (n, line) in text.lines().enumerate() {
                match python_pin(line) {
                    Pin::Exact(name, version) => add("PyPI", &name, &version, Some(n + 1)),
                    Pin::Loose => loose += 1,
                    Pin::None => {}
                }
            }
        }
        "pyproject.toml" => {
            // Each quoted requirement, as `dependencies` lists them.
            for (n, line) in text.lines().enumerate() {
                for quoted in line.split('"').skip(1).step_by(2) {
                    if !quoted.contains(['=', '>', '<', '~']) {
                        continue;
                    }
                    match python_pin(quoted) {
                        Pin::Exact(name, version) => add("PyPI", &name, &version, Some(n + 1)),
                        Pin::Loose => loose += 1,
                        Pin::None => {}
                    }
                }
            }
        }
        "package.json" => {
            let Ok(json) = serde_json::from_str::<Value>(text) else {
                return (out, 0);
            };
            for list in ["dependencies", "devDependencies", "optionalDependencies"] {
                for (name, want) in json[list].as_object().into_iter().flatten() {
                    match want.as_str().map(str::trim) {
                        Some(v) if exact_version(v) => add("npm", name, v, None),
                        _ => loose += 1,
                    }
                }
            }
        }
        "package-lock.json" => {
            let Ok(json) = serde_json::from_str::<Value>(text) else {
                return (out, 0);
            };
            for (at, p) in json["packages"].as_object().into_iter().flatten() {
                let Some(name) = at.rsplit_once("node_modules/").map(|(_, n)| n) else {
                    continue;
                };
                if let Some(v) = p["version"].as_str().filter(|v| exact_version(v)) {
                    add("npm", name, v, None);
                }
            }
        }
        "cargo.lock" => {
            // Each [[package]] from a registry: a path or git one is not
            // the crates.io library of that name.
            let mut package: (Option<String>, Option<String>, bool, usize) = (None, None, false, 0);
            let mut finish = |p: &mut (Option<String>, Option<String>, bool, usize)| {
                if let (Some(n), Some(v), true) = (&p.0, &p.1, p.2) {
                    add("crates.io", n, v, Some(p.3));
                }
                *p = (None, None, false, 0);
            };
            for (n, line) in text.lines().enumerate() {
                let line = line.trim();
                if line == "[[package]]" {
                    finish(&mut package);
                    package.3 = n + 1;
                } else if let Some(v) = toml_string(line, "name") {
                    package.0 = Some(v);
                } else if let Some(v) = toml_string(line, "version") {
                    package.1 = Some(v);
                } else if let Some(v) = toml_string(line, "source") {
                    package.2 = v.starts_with("registry+");
                }
            }
            finish(&mut package);
        }
        "go.mod" => {
            let mut block = false;
            for (n, line) in text.lines().enumerate() {
                let line = line.split("//").next().unwrap_or("").trim();
                let entry = if block {
                    if line == ")" {
                        block = false;
                        continue;
                    }
                    line
                } else if line == "require (" {
                    block = true;
                    continue;
                } else if let Some(rest) = line.strip_prefix("require ") {
                    rest.trim()
                } else {
                    continue;
                };
                let mut parts = entry.split_whitespace();
                if let (Some(module), Some(v)) = (parts.next(), parts.next()) {
                    let v = v.trim_start_matches('v');
                    if exact_version(v) {
                        add("Go", module, v, Some(n + 1));
                    }
                }
            }
        }
        _ => {}
    }
    (out, loose)
}

enum Pin {
    Exact(String, String),
    Loose,
    None,
}

/// A Python requirement: `name==1.2.3` is exact; `name>=1` is not.
fn python_pin(line: &str) -> Pin {
    let line = line
        .split('#')
        .next()
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("");
    let line = line.trim();
    if line.is_empty() || line.starts_with('-') {
        return Pin::None;
    }
    let name_end = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .unwrap_or(line.len());
    let name = &line[..name_end];
    if name.is_empty() {
        return Pin::None;
    }
    let rest = line[name_end..].trim();
    // Extras, `requests[socks]==2.31.0`, are the same library.
    let rest = match rest.strip_prefix('[') {
        Some(r) => r.split_once(']').map(|(_, r)| r.trim()).unwrap_or(""),
        None => rest,
    };
    match rest.strip_prefix("==") {
        Some(v) if exact_version(v.trim()) && !rest.contains(',') => {
            Pin::Exact(name.to_string(), v.trim().to_string())
        }
        _ => Pin::Loose,
    }
}

/// A version with no range in it: digits and dots, then any pre-release.
fn exact_version(v: &str) -> bool {
    let mut parts = v.splitn(2, ['-', '+']);
    let core = parts.next().unwrap_or("");
    !core.is_empty()
        && core
            .split('.')
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

/// `key = "value"` on one line of TOML.
fn toml_string(line: &str, key: &str) -> Option<String> {
    let rest = line
        .strip_prefix(key)?
        .trim_start()
        .strip_prefix('=')?
        .trim();
    Some(rest.strip_prefix('"')?.strip_suffix('"')?.to_string())
}

#[derive(Deserialize)]
struct Batch {
    #[serde(default)]
    results: Vec<Answer>,
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    vulns: Vec<Vuln>,
}

#[derive(Deserialize)]
struct Vuln {
    id: String,
}

/// The vulnerability ids OSV knows for each library, in order.
async fn ask(
    http: &reqwest::Client,
    osv: &str,
    libraries: &[Library],
) -> Result<Vec<Vec<String>>, String> {
    let queries: Vec<Value> = libraries
        .iter()
        .map(|l| {
            json!({
                "package": { "ecosystem": l.ecosystem, "name": l.name },
                "version": l.version,
            })
        })
        .collect();
    let url = format!("{}/v1/querybatch", osv.trim_end_matches('/'));
    let answer = http
        .post(&url)
        .timeout(WAIT)
        .json(&json!({ "queries": queries }))
        .send()
        .await
        .map_err(|e| format!("reaching {osv}: {e}"))?;
    if !answer.status().is_success() {
        return Err(format!("{osv} answered {}", answer.status()));
    }
    let batch: Batch = answer
        .json()
        .await
        .map_err(|e| format!("reading {osv}'s answer: {e}"))?;
    if batch.results.len() != libraries.len() {
        return Err(format!(
            "{osv} answered for a different number of libraries"
        ));
    }
    Ok(batch
        .results
        .into_iter()
        .map(|a| a.vulns.into_iter().map(|v| v.id).collect())
        .collect())
}

/// Looks `scan`'s libraries up at `osv`, when the server asks one: each
/// library with a known vulnerability becomes a check, and each list's
/// note says what was looked up. Without `osv`, or when it cannot be
/// reached, the notes say so and nothing else changes.
pub async fn look_up(http: &reqwest::Client, osv: Option<&str>, scan: &mut Scan) {
    if scan.libraries.is_empty() {
        return;
    }
    let asked: Vec<Library> = scan.libraries.iter().take(MAX_LIBRARIES).cloned().collect();
    let found = match osv {
        None => Err("this server does not look libraries up".to_string()),
        Some(osv) => ask(http, osv, &asked).await,
    };
    let files: Vec<String> = {
        let mut f: Vec<String> = asked.iter().map(|l| l.file.clone()).collect();
        f.dedup();
        f
    };
    for file in &files {
        let here = asked.iter().filter(|l| &l.file == file).count();
        let what = match &found {
            Ok(_) => format!(
                "A list of libraries it depends on: {here} at an exact version looked up in OSV for known vulnerabilities."
            ),
            Err(why) => format!(
                "A list of libraries it depends on. They were not looked up for known vulnerabilities: {why}."
            ),
        };
        if let Some(note) = scan
            .findings
            .iter_mut()
            .find(|f| f.kind == "libraries" && &f.file == file)
        {
            note.what = what;
        }
    }
    let Ok(ids) = found else {
        return;
    };
    let mut checks: Vec<Finding> = Vec::new();
    for (lib, ids) in asked.iter().zip(ids) {
        if ids.is_empty() {
            continue;
        }
        let named = ids
            .iter()
            .take(IDS_NAMED)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let more = if ids.len() > IDS_NAMED {
            format!(" and {} more", ids.len() - IDS_NAMED)
        } else {
            String::new()
        };
        let many = if ids.len() == 1 {
            "a known vulnerability"
        } else {
            "known vulnerabilities"
        };
        checks.push(Finding {
            level: Level::Check,
            kind: "vulnerable_library".into(),
            file: lib.file.clone(),
            line: lib.line,
            what: format!(
                "{} {} ({}) has {many} listed in OSV: {named}{more}. A newer version may fix it.",
                lib.name, lib.version, lib.ecosystem
            ),
        });
    }
    scan.checks += checks.len();
    let listed = checks.len().min(crate::plugin_scan::PER_KIND);
    scan.more += checks.len() - listed;
    // Checks come first, as the scan lists them.
    let at = scan
        .findings
        .iter()
        .position(|f| f.level != Level::Check)
        .unwrap_or(scan.findings.len());
    scan.findings
        .splice(at..at, checks.into_iter().take(listed));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(libs: &[Library]) -> Vec<(&str, &str, &str)> {
        libs.iter()
            .map(|l| (l.ecosystem.as_str(), l.name.as_str(), l.version.as_str()))
            .collect()
    }

    #[test]
    fn exact_versions_are_read_and_ranges_counted() {
        let (libs, loose) = in_file(
            "scripts/requirements.txt",
            "# tools\nrequests==2.19.0\nflask>=2\nurllib3[socks] == 1.26.4 ; python_version > '3'\n-r other.txt\n",
        );
        assert_eq!(
            names(&libs),
            [
                ("PyPI", "requests", "2.19.0"),
                ("PyPI", "urllib3", "1.26.4")
            ]
        );
        assert_eq!((libs[0].line, loose), (Some(2), 1));

        let (libs, loose) = in_file(
            "package.json",
            r#"{"dependencies":{"lodash":"4.17.20","left-pad":"^1.3.0"},"devDependencies":{"tape":"5.0.0"}}"#,
        );
        assert_eq!(
            names(&libs),
            [("npm", "lodash", "4.17.20"), ("npm", "tape", "5.0.0")]
        );
        assert_eq!(loose, 1);

        let (libs, _) = in_file(
            "Cargo.lock",
            "[[package]]\nname = \"mine\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"time\"\nversion = \"0.1.43\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
        );
        assert_eq!(names(&libs), [("crates.io", "time", "0.1.43")]);

        let (libs, _) = in_file(
            "go.mod",
            "module x\n\nrequire (\n\tgolang.org/x/net v0.7.0 // indirect\n)\nrequire github.com/a/b v1.2.3\n",
        );
        assert_eq!(
            names(&libs),
            [
                ("Go", "golang.org/x/net", "0.7.0"),
                ("Go", "github.com/a/b", "1.2.3")
            ]
        );

        let (libs, loose) = in_file(
            "pyproject.toml",
            "[project]\ndependencies = [\"jinja2==2.10\", \"click>=8\"]\n",
        );
        assert_eq!((names(&libs), loose), (vec![("PyPI", "jinja2", "2.10")], 1));
    }

    /// An OSV server on this machine answering `body` once.
    async fn osv_answering(body: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            // The request's head, then as many body bytes as it says.
            loop {
                let n = s.read(&mut buf).await.unwrap();
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got);
                if let Some(end) = text.find("\r\n\r\n") {
                    let length = text[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if got.len() >= end + 4 + length {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            s.write_all(reply.as_bytes()).await.unwrap();
        });
        format!("http://{at}")
    }

    #[tokio::test]
    async fn a_library_osv_knows_becomes_a_check() {
        let mut scan = crate::plugin_scan::scan(&[(
            "tool/requirements.txt".into(),
            b"requests==2.19.0\nidna==3.7\n".to_vec(),
        )]);
        assert_eq!(scan.libraries.len(), 2);
        let osv = osv_answering(
            r#"{"results":[{"vulns":[{"id":"GHSA-x84v-xcm2-53pg"},{"id":"PYSEC-2018-28"}]},{}]}"#,
        )
        .await;
        look_up(&reqwest::Client::new(), Some(&osv), &mut scan).await;
        assert_eq!(scan.checks, 1, "{scan:?}");
        let first = &scan.findings[0];
        assert_eq!(
            (first.kind.as_str(), first.line),
            ("vulnerable_library", Some(1))
        );
        assert!(
            first.what.contains("requests 2.19.0 (PyPI)"),
            "{}",
            first.what
        );
        assert!(first.what.contains("GHSA-x84v-xcm2-53pg, PYSEC-2018-28"));
        let note = scan
            .findings
            .iter()
            .find(|f| f.kind == "libraries")
            .unwrap();
        assert!(
            note.what.contains("2 at an exact version looked up in OSV"),
            "{}",
            note.what
        );
    }

    #[tokio::test]
    async fn without_osv_the_note_says_so() {
        let mut scan = crate::plugin_scan::scan(&[(
            "requirements.txt".into(),
            b"requests==2.19.0\n".to_vec(),
        )]);
        look_up(&reqwest::Client::new(), None, &mut scan).await;
        assert_eq!(scan.checks, 0);
        let note = scan
            .findings
            .iter()
            .find(|f| f.kind == "libraries")
            .unwrap();
        assert!(
            note.what.contains("does not look libraries up"),
            "{}",
            note.what
        );
    }
}
