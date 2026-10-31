//! The web, for agents that curate: searching it, and reading a page a
//! search found. Both run here, in the application, never in the agent's
//! sandbox, and what they return is text from strangers: the tools say so,
//! and the guardrails decide what an agent may do with it.
//!
//! Search goes to one of three engines: DeepSeek's or Anthropic's own web
//! search, each run by its API in a short model turn and paid for in
//! tokens and searches, so a project searches with the model provider it
//! already has a key for; or the Brave Search API. Either way the agent
//! calls the same tool and gets the same results, so the guardrails see
//! every result.
//!
//! The engine's key is a `Secret`, read through agent-coffer at each use,
//! and errors are reduced to the HTTP status so no key or page text leaks
//! through them.
//!
//! Reading a page refuses any address inside the machine or the local
//! network: an agent told by a page to read `http://127.0.0.1:8080/...`
//! gets nothing. The address checked is the address connected to, so a
//! name that resolves differently the second time cannot slip past. A
//! site's `robots.txt` is respected too: a page it keeps robots
//! out of is not read.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_coffer::Secret;
use reqwest::Url;
use serde::Serialize;
use serde_json::{Value, json};

/// The model DeepSeek's search runs in. It only relays the query: the
/// results come back as data, and its own words are thrown away.
pub const DEEPSEEK_MODEL: &str = "deepseek-v4-flash";

/// The model Anthropic's search runs in, the same way: its smallest.
pub const ANTHROPIC_MODEL: &str = "claude-haiku-5-5";

/// The least time between two searches, which also suits Brave's free plan
/// of one a second.
pub const SEARCH_SPACING: Duration = Duration::from_millis(1100);

/// How recent results may be asked to be.
pub const FRESHNESS: &[&str] = &["day", "week", "month", "year"];

/// The most of a page that is read, and the most of its text kept. A long
/// page is cut, not refused: what matters is near the top.
const MAX_PAGE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_TEXT_CHARS: usize = 12_000;

/// How long one search or page may take, and how many redirects are
/// followed.
const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 5;

/// How pages are asked for, and the name a site's robots.txt may address
/// the reader by, until the application gives its own with
/// [`Web::with_identity`].
pub const USER_AGENT: &str =
    "Mozilla/5.0 (compatible; agentfellows/0.1; reading a page an agent found)";
pub const ROBOTS_AGENT: &str = "agentfellows";

/// How long a site's robots.txt is kept before it is read again.
const ROBOTS_TTL: Duration = Duration::from_secs(60 * 60);

/// Where searches go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Engine {
    DeepSeek,
    Anthropic,
    Brave,
}

impl Engine {
    pub fn from_name(name: &str) -> Option<Engine> {
        match name {
            "deepseek" => Some(Engine::DeepSeek),
            "anthropic" => Some(Engine::Anthropic),
            "brave" => Some(Engine::Brave),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Engine::DeepSeek => "deepseek",
            Engine::Anthropic => "anthropic",
            Engine::Brave => "brave",
        }
    }

    /// The secret holding the engine's API key.
    pub fn secret(self) -> &'static str {
        match self {
            Engine::DeepSeek => "deepseek_api_key",
            Engine::Anthropic => "anthropic_api_key",
            Engine::Brave => "brave_search_api_key",
        }
    }

    pub fn default_url(self) -> &'static str {
        match self {
            Engine::DeepSeek => "https://api.deepseek.com/anthropic/v1/messages",
            Engine::Anthropic => "https://api.anthropic.com/v1/messages",
            Engine::Brave => "https://api.search.brave.com/res/v1/web/search",
        }
    }
}

/// A site's robots.txt: when it was read, and the file, or `None` for a
/// site without one.
type RobotsFile = (Instant, Option<String>);

/// One group of a robots.txt: the agents it names, and its rules, each
/// an Allow (true) or Disallow (false) and its path pattern.
type RobotsGroup = (Vec<String>, Vec<(bool, String)>);

/// The web as the tools reach it. Cloning shares the search spacing.
#[derive(Clone, Debug)]
pub struct Web {
    pub engine: Engine,
    pub search_url: String,
    /// Tests serve pages on 127.0.0.1; nothing else sets this.
    pub allow_private: bool,
    user_agent: String,
    robots_agent: String,
    next_search: Arc<Mutex<Option<Instant>>>,
    /// Each site's robots.txt, by origin.
    robots: Arc<Mutex<HashMap<String, RobotsFile>>>,
}

impl Default for Web {
    fn default() -> Web {
        Web::new(Engine::DeepSeek, Engine::DeepSeek.default_url())
    }
}

/// One search result. DeepSeek gives no description or age; they are empty.
#[derive(Debug, Serialize, PartialEq)]
pub struct Hit {
    pub url: String,
    pub title: String,
    pub description: String,
    /// How old the page is, as the engine says it ("2 days ago"), or empty.
    pub age: String,
}

/// A page, read. `url` is the address asked for, even after a redirect,
/// so it matches the search result it came from.
#[derive(Debug, Serialize, PartialEq)]
pub struct Page {
    pub url: String,
    pub title: String,
    pub description: String,
    pub text: String,
}

impl Web {
    pub fn new(engine: Engine, search_url: &str) -> Web {
        Web {
            engine,
            search_url: search_url.to_string(),
            allow_private: false,
            user_agent: USER_AGENT.to_string(),
            robots_agent: ROBOTS_AGENT.to_string(),
            next_search: Arc::new(Mutex::new(None)),
            robots: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Who reads pages: the `User-Agent` sent, and the name a site's
    /// robots.txt may address the reader by, case ignored. Sites see the
    /// application, so it should name itself.
    pub fn with_identity(mut self, user_agent: &str, robots_agent: &str) -> Web {
        self.user_agent = user_agent.to_string();
        self.robots_agent = robots_agent.to_string();
        self
    }

    /// Searches the web for at most `count` results. `freshness` is one of
    /// `FRESHNESS`.
    pub async fn search(
        &self,
        key: &Secret,
        query: &str,
        count: u32,
        freshness: Option<&str>,
    ) -> Result<Vec<Hit>, String> {
        let wait = self.book_search(Instant::now());
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        let http = reqwest::Client::new();
        let request = match self.engine {
            // DeepSeek's API takes Anthropic's Messages format and its web
            // search tool, so the two are asked the same way, each in its
            // own model.
            Engine::DeepSeek | Engine::Anthropic => {
                // Neither search has a date filter; the query says it.
                let query = match freshness {
                    Some(f) => format!("{query} (from the past {f})"),
                    None => query.to_string(),
                };
                let model = match self.engine {
                    Engine::Anthropic => ANTHROPIC_MODEL,
                    _ => DEEPSEEK_MODEL,
                };
                http.post(&self.search_url)
                    .header("x-api-key", key.expose())
                    .header("anthropic-version", "2023-06-01")
                    .json(&relay_request(model, &query))
            }
            Engine::Brave => {
                let mut params = vec![("q", query.to_string()), ("count", count.to_string())];
                if let Some(f) = freshness {
                    // Brave's codes: pd, pw, pm, py.
                    params.push(("freshness", format!("p{}", &f[..1])));
                }
                http.get(&self.search_url)
                    .query(&params)
                    .header("Accept", "application/json")
                    .header("X-Subscription-Token", key.expose())
            }
        };
        let resp = request
            .timeout(TIMEOUT)
            .send()
            .await
            // Only the kind of failure: the error's text holds the URL.
            .map_err(|e| format!("searching the web: {}", failure(&e)))?;
        let status = resp.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err("searching the web: too many searches; try again in a minute".into());
        }
        if !status.is_success() {
            return Err(format!("searching the web: {status}"));
        }
        let body: Value = resp
            .json()
            .await
            .map_err(|_| "searching the web: an answer that is not JSON".to_string())?;
        let mut found = match self.engine {
            Engine::DeepSeek | Engine::Anthropic => relay_hits(&body)?,
            Engine::Brave => brave_hits(&body),
        };
        found.truncate(count as usize);
        Ok(found)
    }

    /// Keeps searches `SEARCH_SPACING` apart: returns how long to wait.
    fn book_search(&self, now: Instant) -> Duration {
        let mut next = self.next_search.lock().unwrap();
        let at = match *next {
            Some(t) if t > now => t,
            _ => now,
        };
        *next = Some(at + SEARCH_SPACING);
        at - now
    }

    /// Reads a page: its title, its description, and its text without
    /// markup, cut at `MAX_TEXT_CHARS`.
    pub async fn fetch(&self, url: &str) -> Result<Page, String> {
        let asked = url.trim();
        let mut here = Url::parse(asked).map_err(|_| format!("{asked:?} is not a web address"))?;
        for _ in 0..=MAX_REDIRECTS {
            if !self.robots_allow(&here).await {
                return Err(format!(
                    "reading the page: {} asks robots not to read it (robots.txt)",
                    here.host_str().unwrap_or_default()
                ));
            }
            let resp = self.get_once(&here).await?;
            if resp.status().is_redirection() {
                let next = resp
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|loc| here.join(loc).ok())
                    .ok_or("reading the page: a redirect to nowhere")?;
                here = next;
                continue;
            }
            if !resp.status().is_success() {
                return Err(format!("reading the page: {}", resp.status()));
            }
            let kind = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_ascii_lowercase();
            let html = kind.contains("html");
            if !html && !kind.starts_with("text/plain") {
                return Err(format!(
                    "reading the page: it is {kind:?}, not a web page or text"
                ));
            }
            let body = read_capped(resp).await?;
            return Ok(if html {
                Page {
                    url: asked.to_string(),
                    title: cut(&title(&body), 300),
                    description: cut(&description(&body), 500),
                    text: cut(&text(&body), MAX_TEXT_CHARS),
                }
            } else {
                Page {
                    url: asked.to_string(),
                    title: String::new(),
                    description: String::new(),
                    text: cut(&body, MAX_TEXT_CHARS),
                }
            });
        }
        Err(format!(
            "reading the page: more than {MAX_REDIRECTS} redirects"
        ))
    }

    /// Whether the site's robots.txt lets this reader read `url`. The file is
    /// read once an hour per site; a site without one, or whose file cannot
    /// be read, lets everything through.
    async fn robots_allow(&self, url: &Url) -> bool {
        let origin = url.origin().ascii_serialization();
        // The lock is held only to look, never across the read below.
        let cached = {
            let cache = self.robots.lock().unwrap();
            cache
                .get(&origin)
                .filter(|(at, _)| at.elapsed() < ROBOTS_TTL)
                .map(|(_, file)| file.clone())
        };
        let file = match cached {
            Some(file) => file,
            None => {
                let file = self.read_robots(url).await;
                self.robots
                    .lock()
                    .unwrap()
                    .insert(origin, (Instant::now(), file.clone()));
                file
            }
        };
        let path = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_string(),
        };
        file.is_none_or(|f| robots_allows(&f, &self.robots_agent, &path))
    }

    /// The site's robots.txt, when it has one that answers.
    async fn read_robots(&self, url: &Url) -> Option<String> {
        let mut at = url.clone();
        at.set_path("/robots.txt");
        at.set_query(None);
        at.set_fragment(None);
        let resp = self.get_once(&at).await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        read_capped(resp).await.ok()
    }

    /// One request, without following redirects, to an address checked to
    /// be public. The client is told to use that address, so the name is
    /// not looked up again behind the check's back.
    async fn get_once(&self, url: &Url) -> Result<reqwest::Response, String> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err("reading the page: only http and https addresses".into());
        }
        let host = url
            .host_str()
            .ok_or("reading the page: an address without a host")?;
        let port = url.port_or_known_default().unwrap_or(443);
        // `lookup_host` resolves a name, and passes an IP address through.
        let host_for_lookup = host.trim_start_matches('[').trim_end_matches(']');
        let addr: SocketAddr = tokio::net::lookup_host((host_for_lookup, port))
            .await
            .map_err(|_| format!("reading the page: {host} could not be found"))?
            .next()
            .ok_or_else(|| format!("reading the page: {host} could not be found"))?;
        if !self.allow_private && !is_public(addr.ip()) {
            return Err(format!(
                "reading the page: {host} is a private address; only public pages can be read"
            ));
        }
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .resolve(host_for_lookup, addr)
            .timeout(TIMEOUT)
            .user_agent(&self.user_agent)
            .build()
            .map_err(|e| format!("reading the page: {}", failure(&e)))?;
        http.get(url.clone())
            .header("Accept", "text/html, text/plain;q=0.9")
            .send()
            .await
            .map_err(|e| format!("reading the page: {}", failure(&e)))
    }
}

/// Whether a robots.txt lets `agent` read `path`, as the standard (RFC 9309)
/// says: the rules of the group that names the agent, or else of the group
/// for everyone (`*`); the longest matching rule decides, and at equal
/// length Allow wins. No group for the agent, or no matching rule, means
/// the page may be read.
fn robots_allows(robots: &str, agent: &str, path: &str) -> bool {
    // A group is the agents named, then the rules that follow them.
    let mut groups: Vec<RobotsGroup> = Vec::new();
    let mut in_rules = false;
    for line in robots.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        match key.as_str() {
            "user-agent" => {
                if in_rules || groups.is_empty() {
                    groups.push((Vec::new(), Vec::new()));
                    in_rules = false;
                }
                groups
                    .last_mut()
                    .unwrap()
                    .0
                    .push(value.to_ascii_lowercase());
            }
            "allow" | "disallow" if !groups.is_empty() => {
                in_rules = true;
                groups
                    .last_mut()
                    .unwrap()
                    .1
                    .push((key == "allow", value.to_string()));
            }
            _ => {}
        }
    }
    let agent = agent.to_ascii_lowercase();
    let group = groups
        .iter()
        .find(|(names, _)| names.iter().any(|n| n.contains(&agent)))
        .or_else(|| {
            groups
                .iter()
                .find(|(names, _)| names.iter().any(|n| n == "*"))
        });
    let Some((_, rules)) = group else {
        return true;
    };
    let mut best: Option<(usize, bool)> = None;
    for (allow, pattern) in rules {
        // "Disallow:" with nothing after it keeps nothing out.
        if pattern.is_empty() || !robots_match(pattern, path) {
            continue;
        }
        let len = pattern.len();
        if best.is_none_or(|(l, a)| len > l || (len == l && *allow && !a)) {
            best = Some((len, *allow));
        }
    }
    best.is_none_or(|(_, allow)| allow)
}

/// Whether `path` matches a robots.txt pattern: a prefix, where `*` stands
/// for any run of characters and a final `$` means the path's end.
fn robots_match(pattern: &str, path: &str) -> bool {
    let (pattern, at_end) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = path.strip_prefix(first) else {
        return false;
    };
    let mut last = first;
    for part in parts {
        let Some(i) = rest.find(part) else {
            return false;
        };
        rest = &rest[i + part.len()..];
        last = part;
    }
    if !at_end {
        return true;
    }
    if pattern.contains('*') {
        path.ends_with(last)
    } else {
        rest.is_empty()
    }
}

/// What kind of failure a request had, without its URL.
fn failure(e: &reqwest::Error) -> &'static str {
    if e.is_timeout() {
        "it took too long"
    } else if e.is_connect() {
        "could not connect"
    } else {
        "the request failed"
    }
}

/// Reads a body up to `MAX_PAGE_BYTES`, as text. A page in another
/// encoding than UTF-8 loses only its unusual characters.
async fn read_capped(mut resp: reqwest::Response) -> Result<String, String> {
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("reading the page: {}", failure(&e)))?
    {
        bytes.extend_from_slice(&chunk);
        if bytes.len() >= MAX_PAGE_BYTES {
            bytes.truncate(MAX_PAGE_BYTES);
            break;
        }
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Whether an address is on the public internet: not this machine, not a
/// private or shared network, not link-local, multicast or reserved.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_public_v4(v4),
            None => is_public_v6(v6),
        },
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        // 100.64.0.0/10, shared by carriers and tailnets.
        || (a == 100 && (64..128).contains(&b))
        // 198.18.0.0/15, for benchmarks; 240.0.0.0/4, reserved.
        || (a == 198 && (b == 18 || b == 19))
        || a >= 240)
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        // fc00::/7, unique local; fe80::/10, link-local.
        || (first & 0xfe00) == 0xfc00
        || (first & 0xffc0) == 0xfe80)
}

/// The request for one search of a model provider's (DeepSeek's or
/// Anthropic's): a short turn in which `model` may search once, with the
/// query as given, and need say nothing more. Its thinking is off and its
/// reply capped, as only the results are used; the cap leaves room for a
/// long query in the tool call.
fn relay_request(model: &str, query: &str) -> Value {
    json!({
        "model": model,
        "max_tokens": 256,
        "thinking": { "type": "disabled" },
        "system": "You are a search relay. Call web_search exactly once with the user message as the query, unchanged. Then reply with the single word: done.",
        "tools": [{ "type": "web_search_20250305", "name": "web_search", "max_uses": 1 }],
        "messages": [{ "role": "user", "content": query }],
    })
}

/// The results of a provider's answer: its `web_search_tool_result` block.
/// The model's own text is ignored. A search the engine reports as failed
/// is an error; a search the model did not make is one too.
fn relay_hits(body: &Value) -> Result<Vec<Hit>, String> {
    let blocks = body["content"].as_array().cloned().unwrap_or_default();
    let Some(block) = blocks
        .iter()
        .find(|b| b["type"] == "web_search_tool_result")
    else {
        return Err("searching the web: the search was not made; try again".into());
    };
    let Some(results) = block["content"].as_array() else {
        let code = block["content"]["error_code"].as_str().unwrap_or("unknown");
        return Err(format!("searching the web: the search failed ({code})"));
    };
    Ok(results
        .iter()
        .filter(|r| r["type"] == "web_search_result")
        .filter_map(|r| {
            let url = r["url"].as_str()?;
            Some(Hit {
                url: without_result_mark(url).to_string(),
                title: r["title"].as_str().unwrap_or_default().to_string(),
                description: String::new(),
                age: r["page_age"].as_str().unwrap_or_default().to_string(),
            })
        })
        .collect())
}

/// DeepSeek marks some result urls with `#1`, `#2`: a fragment naming the
/// result, not part of the page's address.
fn without_result_mark(url: &str) -> &str {
    match url.rsplit_once('#') {
        Some((page, mark)) if !mark.is_empty() && mark.bytes().all(|b| b.is_ascii_digit()) => page,
        _ => url,
    }
}

/// The results of a Brave answer.
fn brave_hits(body: &Value) -> Vec<Hit> {
    let results = body["web"]["results"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    results
        .iter()
        .filter_map(|r| {
            let url = r["url"].as_str()?;
            Some(Hit {
                url: url.to_string(),
                // Brave marks the words that matched with <strong>.
                title: text(r["title"].as_str().unwrap_or_default()),
                description: text(r["description"].as_str().unwrap_or_default()),
                age: r["age"].as_str().unwrap_or_default().to_string(),
            })
        })
        .collect()
}

/// At most `max` characters of `s`.
fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((at, _)) => s[..at].to_string(),
        None => s.to_string(),
    }
}

/// Elements whose content is not text a reader sees.
const SKIPPED: &[&str] = &[
    "script", "style", "noscript", "svg", "template", "head", "nav", "footer", "form", "iframe",
];

/// Elements that start a new line.
const BLOCKS: &[&str] = &[
    "p",
    "div",
    "br",
    "li",
    "ul",
    "ol",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "tr",
    "td",
    "th",
    "table",
    "section",
    "article",
    "header",
    "main",
    "blockquote",
    "pre",
    "hr",
    "dt",
    "dd",
    "figcaption",
];

/// A page's text without its markup: one line per block, spaces
/// collapsed, entities decoded.
pub fn text(html: &str) -> String {
    // A lowercase copy to search in. `to_ascii_lowercase` keeps every byte
    // where it was, so positions found in it are positions in `html`.
    let lower = html.to_ascii_lowercase();
    let mut out = String::new();
    let mut i = 0;
    while let Some(lt) = html[i..].find('<').map(|n| i + n) {
        out.push_str(&decode(&html[i..lt]));
        if lower[lt..].starts_with("<!--") {
            i = lower[lt..].find("-->").map_or(html.len(), |n| lt + n + 3);
            continue;
        }
        let Some(gt) = html[lt..].find('>').map(|n| lt + n) else {
            i = html.len();
            break;
        };
        let name = tag_name(&lower[lt + 1..gt]);
        i = gt + 1;
        if SKIPPED.contains(&name) && !lower[lt + 1..].starts_with('/') {
            // Jump past the element's closing tag.
            let close = format!("</{name}");
            i = lower[i..].find(&close).map_or(html.len(), |n| {
                let at = i + n;
                lower[at..].find('>').map_or(html.len(), |m| at + m + 1)
            });
        } else if BLOCKS.contains(&name) {
            out.push('\n');
        }
    }
    if i < html.len() {
        out.push_str(&decode(&html[i..]));
    }
    out.lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The name of a tag, from what is between `<` and `>`: `a` for
/// `a href="..."`, `p` for `/p`.
fn tag_name(inside: &str) -> &str {
    let inside = inside.trim_start_matches('/');
    let end = inside
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(inside.len());
    &inside[..end]
}

/// The page's title.
pub fn title(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let Some(open) = lower.find("<title") else {
        return String::new();
    };
    let Some(start) = lower[open..].find('>').map(|n| open + n + 1) else {
        return String::new();
    };
    let end = lower[start..]
        .find("</title")
        .map_or(html.len(), |n| start + n);
    decode(&html[start..end])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The page's description, from `<meta name="description">` or its Open
/// Graph form.
pub fn description(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut i = 0;
    let mut og = String::new();
    while let Some(at) = lower[i..].find("<meta").map(|n| i + n) {
        let end = lower[at..].find('>').map_or(html.len(), |n| at + n);
        let tag = &html[at..end];
        let named = attribute(tag, "name").or_else(|| attribute(tag, "property"));
        let content = attribute(tag, "content").unwrap_or_default();
        match named.map(|n| n.to_ascii_lowercase()).as_deref() {
            Some("description") => return decode(&content),
            Some("og:description") => og = decode(&content),
            _ => {}
        }
        i = end;
    }
    og
}

/// An attribute's value in a tag, quoted with either quote or not at all.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find(name).map(|n| from + n) {
        from = at + name.len();
        // A whole attribute name: after a space, and followed by `=`.
        let before_ok = lower[..at].ends_with(|c: char| c.is_ascii_whitespace());
        let rest = lower[from..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let value_at = tag.len() - rest.len() + 1;
        let value = tag[value_at..].trim_start();
        return Some(match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split(q).next().unwrap_or("").to_string(),
            _ => value
                .split(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
                .next()
                .unwrap_or("")
                .to_string(),
        });
    }
    None
}

/// Decodes the HTML entities a page's text commonly has. One not known is
/// left as it is.
pub fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let end = rest.find(';').filter(|n| *n <= 10);
        let decoded = end.and_then(|n| entity(&rest[1..n]));
        match (end, decoded) {
            (Some(n), Some(c)) => {
                out.push(c);
                rest = &rest[n + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse().ok()?,
        };
        return char::from_u32(code);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "copy" => '©',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_page_becomes_its_text() {
        let html = r#"<!doctype html><html><head><title>A  tool &amp; more</title>
            <meta name="description" content="It does &quot;one&quot; thing.">
            <script>var x = "<p>not text</p>";</script></head>
            <body><nav>Home | About</nav><!-- a comment <p> -->
            <h1>Niye</h1><p>Built in   3 days for <b>$0</b>.</p>
            <ul><li>fast</li><li>small &#8212; 2&nbsp;MB</li></ul>
            <footer>© 2026</footer></body></html>"#;
        assert_eq!(title(html), "A tool & more");
        assert_eq!(description(html), "It does \"one\" thing.");
        assert_eq!(
            text(html),
            "Niye\nBuilt in 3 days for $0.\nfast\nsmall — 2 MB",
            "the head, scripts, comments, navigation and footer are not text"
        );
    }

    #[test]
    fn open_graph_describes_a_page_without_a_description() {
        let html =
            r#"<meta property='og:description' content='From OG'><meta name=viewport content=x>"#;
        assert_eq!(description(html), "From OG");
        assert_eq!(
            attribute(r#"<meta name=viewport content=x>"#, "content"),
            Some("x".into())
        );
        // "content" inside another attribute's value is not the attribute.
        assert_eq!(
            attribute(r#"<meta data-content="no" name="a">"#, "content"),
            None
        );
    }

    #[test]
    fn entities_decode_and_unknown_ones_stay() {
        assert_eq!(
            decode("a &lt;b&gt; &#x41;&#66; &bogus; & c"),
            "a <b> AB &bogus; & c"
        );
    }

    #[test]
    fn only_public_addresses_are_read() {
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.100.1.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!is_public(private.parse().unwrap()), "{private}");
        }
        for public in ["93.184.216.34", "1.1.1.1", "2606:4700::1111"] {
            assert!(is_public(public.parse().unwrap()), "{public}");
        }
    }

    #[tokio::test]
    async fn a_private_page_is_refused_before_connecting() {
        let web = Web::default();
        for url in [
            "http://127.0.0.1:8080/api/agents",
            "http://localhost:5173/",
            "http://[::1]/",
        ] {
            let err = web.fetch(url).await.unwrap_err();
            assert!(err.contains("private address"), "{url}: {err}");
        }
        let err = web.fetch("file:///etc/passwd").await.unwrap_err();
        assert!(err.contains("only http and https"), "{err}");
    }

    #[test]
    fn search_results_lose_their_markup() {
        let body = json!({ "web": { "results": [
            { "url": "https://a.dev/x", "title": "The <strong>agent</strong> tool",
              "description": "Fast &amp; small", "age": "2 days ago" },
            { "title": "no url, skipped" },
        ]}});
        assert_eq!(
            brave_hits(&body),
            [Hit {
                url: "https://a.dev/x".into(),
                title: "The agent tool".into(),
                description: "Fast & small".into(),
                age: "2 days ago".into(),
            }]
        );
        assert!(brave_hits(&json!({})).is_empty());
    }

    #[test]
    fn deepseek_results_are_its_search_block() {
        let body = json!({ "content": [
            { "type": "server_tool_use", "input": { "query": "q" } },
            { "type": "web_search_tool_result", "content": [
                { "type": "web_search_result", "url": "https://docs.rs/crate/x/latest#1",
                  "title": "x 2.0", "encrypted_content": "...", "page_age": null },
                { "type": "web_search_result", "url": "https://a.dev/page#intro", "title": "A" },
            ]},
            { "type": "text", "text": "done" },
        ]});
        let found = relay_hits(&body).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(
            found[0].url, "https://docs.rs/crate/x/latest",
            "the result mark goes"
        );
        assert_eq!(
            found[1].url, "https://a.dev/page#intro",
            "a real fragment stays"
        );
        assert_eq!(found[0].age, "");
        let failed = json!({ "content": [{ "type": "web_search_tool_result",
            "content": { "type": "web_search_tool_result_error", "error_code": "max_uses_exceeded" } }]});
        assert!(
            relay_hits(&failed)
                .unwrap_err()
                .contains("max_uses_exceeded")
        );
        let skipped = json!({ "content": [{ "type": "text", "text": "I know this one." }] });
        assert!(relay_hits(&skipped).unwrap_err().contains("not made"));
        assert_eq!(
            relay_request(DEEPSEEK_MODEL, "q")["tools"][0]["max_uses"],
            1
        );
        let asked = relay_request(ANTHROPIC_MODEL, "rust news");
        assert_eq!(asked["model"], ANTHROPIC_MODEL);
        assert_eq!(asked["tools"][0]["type"], "web_search_20250305");
        assert_eq!(asked["messages"][0]["content"], "rust news");
    }

    #[test]
    fn searches_are_spaced() {
        let web = Web::default();
        let now = Instant::now();
        assert_eq!(web.book_search(now), Duration::ZERO);
        assert_eq!(web.book_search(now), SEARCH_SPACING);
        assert_eq!(
            web.book_search(now + Duration::from_secs(10)),
            Duration::ZERO
        );
        assert_eq!(cut("héllo", 2), "hé");
    }

    #[test]
    fn the_application_names_its_reader() {
        let web = Web::default();
        assert_eq!(
            (web.user_agent.as_str(), web.robots_agent.as_str()),
            (USER_AGENT, ROBOTS_AGENT)
        );
        let web = web.with_identity("ResearchDesk/1.0", "research-desk");
        assert_eq!(web.user_agent, "ResearchDesk/1.0");
        assert_eq!(web.robots_agent, "research-desk");
    }

    #[test]
    fn robots_rules_are_read_as_the_standard_says() {
        let robots = "User-agent: *\nDisallow: /private/\nAllow: /private/open\n\n\
            User-agent: badbot\nDisallow: /\n\n\
            User-agent: Research-Desk\nDisallow: /nope$\nDisallow: /tmp/*.html\n";
        assert!(robots_allows(robots, "research-desk", "/pages/a"));
        assert!(!robots_allows(robots, "research-desk", "/nope"));
        assert!(
            robots_allows(robots, "research-desk", "/nope/more"),
            "$ ends it"
        );
        assert!(!robots_allows(robots, "research-desk", "/tmp/x/y.html"));
        assert!(
            robots_allows(robots, "research-desk", "/private/anything"),
            "its own group, not everyone's"
        );
        assert!(!robots_allows(robots, "other", "/private/anything"));
        assert!(
            robots_allows(robots, "other", "/private/open/1"),
            "the longer rule wins"
        );
        assert!(!robots_allows(robots, "badbot", "/"));
        assert!(robots_allows("", "research-desk", "/"), "no file, no rules");
        assert!(robots_allows(
            "User-agent: *\nDisallow:\n",
            "research-desk",
            "/x"
        ));
    }
}
