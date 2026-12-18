//! The engine: runs any action a checked manifest describes.
//!
//! It fills the request from the input and the connection's settings,
//! sends it through a `Transport`, follows the cursor, and cuts the answer
//! to what the manifest keeps. The rules hold whatever a manifest says:
//! requests go only to its hosts over HTTPS (plain HTTP only to a private
//! address a person set), a key goes only where its provider says, and
//! every value filled into a path is one encoded segment.

use std::collections::BTreeMap;
use std::net::IpAddr;

use reqwest::Url;
use serde_json::{Map, Value, json};

use crate::input;
use crate::manifest::{
    Action, Check, FileAnswer, FileFrom, Manifest, Method, Provider, Request, SignIn,
};
use crate::template::{self, Context};

/// One request, ready but for the key.
#[derive(Clone, Debug, PartialEq)]
pub struct Call<'a> {
    pub method: Method,
    pub url: Url,
    pub headers: &'a BTreeMap<String, String>,
    pub json: Option<Value>,
    /// Where the transport puts the key, and the key.
    pub key: Key<'a>,
    /// Hosts a redirect may lead to.
    pub hosts: &'a [String],
    pub max_bytes: usize,
    /// A successful answer is kept as bytes, a file (RFC 0019).
    pub raw: bool,
    /// Longer than the transport's usual wait.
    pub timeout: Option<std::time::Duration>,
    /// A file sent after `json`, the two as `multipart/related` (RFC 0019
    /// step 2).
    pub media: Option<Media<'a>>,
}

/// A file's type and bytes, sent with a call.
#[derive(Clone, Copy, PartialEq)]
pub struct Media<'a> {
    pub content_type: &'a str,
    pub bytes: &'a [u8],
}

// By hand: a file's bytes are never printed.
impl std::fmt::Debug for Media<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Media({}, {} bytes)",
            self.content_type,
            self.bytes.len()
        )
    }
}

/// A key and where it goes, from the provider.
#[derive(Clone, Copy, PartialEq)]
pub enum Key<'a> {
    Bearer(&'a str),
    /// A header's name, a fixed prefix (often empty) and the key.
    Header(&'a str, &'a str, &'a str),
    Query(&'a str, &'a str),
}

impl std::fmt::Debug for Key<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Key::Bearer(_) => f.write_str("Bearer(…)"),
            Key::Header(h, prefix, _) => write!(f, "Header({h}, {prefix}…)"),
            Key::Query(q, _) => write!(f, "Query({q}, …)"),
        }
    }
}

/// What came back.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
    /// For a raw call that succeeded: the answer's bytes, `body` null.
    pub bytes: Option<Vec<u8>>,
}

/// A file an action answered (RFC 0019), for its caller to save.
#[derive(Clone, PartialEq)]
pub struct File {
    pub content_type: String,
    pub bytes: Vec<u8>,
}

// By hand: a file's bytes are never printed.
impl std::fmt::Debug for File {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "File({}, {} bytes)", self.content_type, self.bytes.len())
    }
}

/// What an action did: its answer, and the files it made, if it makes
/// any.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub answer: Value,
    pub files: Vec<File>,
}

/// Sends a call. The real one is `Http`; tests replay recordings.
pub trait Transport: Sync {
    fn send(&self, call: Call<'_>) -> impl Future<Output = Result<Reply, String>> + Send;
}

/// Runs actions through `T`.
pub struct Engine<T> {
    transport: T,
    /// Any base on this machine over plain HTTP: for tests, whose services
    /// are stand-ins on 127.0.0.1. Nothing else should.
    private: bool,
}

impl<T: Transport> Engine<T> {
    pub fn new(transport: T) -> Engine<T> {
        Engine {
            transport,
            private: false,
        }
    }

    /// The same, reaching services on this machine over plain HTTP, as a
    /// test's stand-ins are.
    pub fn reaching_this_machine(mut self) -> Engine<T> {
        self.private = true;
        self
    }

    /// Does `action` of `m` with `input`, the connection's `settings` and
    /// its `key`, borrowed for this call alone. Answers what the manifest
    /// keeps; neither the answer nor an error holds the key.
    pub async fn perform(
        &self,
        m: &Manifest,
        provider: &Provider,
        action: &str,
        input: &Value,
        settings: &Map<String, Value>,
        key: &str,
    ) -> Result<Value, String> {
        if m.action(action).is_some_and(|a| a.file.is_some()) {
            return Err(format!(
                "{}.{action} answers files, which need a place to be saved",
                m.connector.name
            ));
        }
        self.perform_with_files(m, provider, action, input, settings, key)
            .await
            .map(|done| done.answer)
    }

    /// The same, for any action: an action that answers files (RFC 0019)
    /// gives them back beside its answer, for the caller to save.
    pub async fn perform_with_files(
        &self,
        m: &Manifest,
        provider: &Provider,
        action: &str,
        input: &Value,
        settings: &Map<String, Value>,
        key: &str,
    ) -> Result<Done, String> {
        let c = &m.connector;
        let a = m
            .action(action)
            .ok_or_else(|| format!("{} has no action {action}", c.name))?;
        let Some(request) = &a.request else {
            return Err(match c.kind {
                crate::manifest::Kind::Activepieces => {
                    format!("{}.{action} runs its piece: agent_armory::pieces", c.name)
                }
                _ => format!("{}.{action} is native: its program runs it", c.name),
            });
        };
        input::check(&a.input, input)?;
        let values = setting_values(m, settings)?;
        for n in &a.needs {
            if !values.contains_key(n) {
                return Err(format!(
                    "{}.{action} needs the connection's {n}, which is not set",
                    c.name
                ));
            }
        }
        let (connector_base, hosts) = base_of(m, &values, self.private)?;
        let key = key_of(m, provider, key)?;
        for check in &a.checks {
            self.check(m, &connector_base, &hosts, key, check, input, &values)
                .await?;
        }
        let base = own_base(m, action, request, connector_base)?;
        let pages = a.paging.as_ref().map_or(1, |p| p.max_pages);
        let mut cursor: Option<Value> = None;
        let mut items = Vec::new();
        let mut last = Value::Null;
        for page in 1..=pages {
            let cx = Context {
                input,
                settings: &values,
                cursor: cursor.as_ref(),
                answer: None,
            };
            let call = Call {
                method: request.method,
                url: url_of(&base, &a.name, request, &cx)?,
                headers: &c.headers,
                json: request
                    .json
                    .as_ref()
                    .map(|j| template::fill_json(j, &cx))
                    .transpose()?,
                key,
                hosts: &hosts,
                max_bytes: a.file.as_ref().map_or(a.answer.max_bytes, |f| f.max_bytes),
                raw: a.file.as_ref().is_some_and(|f| f.from == FileFrom::Body),
                timeout: a.timeout_secs.map(std::time::Duration::from_secs),
                media: None,
            };
            let reply = self.transport.send(call).await?;
            if let (Some(f), Some(bytes)) = (&a.file, &reply.bytes)
                && (200..300).contains(&reply.status)
            {
                let content_type = f.content_type.clone().unwrap_or_default();
                return Ok(Done {
                    answer: json!({}),
                    files: vec![File {
                        content_type,
                        bytes: bytes.clone(),
                    }],
                });
            }
            let body = understood(m, reply)?;
            if let Some(at) = &a.answer.items {
                let list = body
                    .pointer(at)
                    .and_then(Value::as_array)
                    .ok_or_else(|| format!("{}: the answer has no list at {at}", c.name))?;
                items.extend(list.iter().cloned());
            }
            let Some(p) = &a.paging else {
                last = body;
                break;
            };
            if body.pointer(&p.more) != Some(&Value::Bool(true)) {
                last = body;
                break;
            }
            if page == pages {
                return Err(format!(
                    "{}.{}: more than {pages} pages; ask for less",
                    c.name, a.name
                ));
            }
            cursor = body.pointer(&p.cursor).cloned();
        }
        let files = match &a.file {
            Some(f) if f.from == FileFrom::DataUri => take_data_uris(m, a, f, &mut last)?,
            Some(_) => return Err(format!("{}.{action}: the service answered no file", c.name)),
            None => Vec::new(),
        };
        let answer = answer_of(a, input, &values, items, &last)?;
        Ok(Done { answer, files })
    }
}

impl<T: Transport> Engine<T> {
    /// Passes one of an action's guardrails, or refuses with its words.
    /// What cannot be read refuses too.
    #[allow(clippy::too_many_arguments)]
    async fn check(
        &self,
        m: &Manifest,
        base: &Url,
        hosts: &[String],
        key: Key<'_>,
        check: &Check,
        input: &Value,
        values: &BTreeMap<String, String>,
    ) -> Result<(), String> {
        let cx = Context {
            input,
            settings: values,
            cursor: None,
            answer: None,
        };
        let refused = || format!("{}: {}", m.connector.name, check.refuse);
        let wanted = template::fill_str(&check.includes, &cx)
            .ok()
            .flatten()
            .ok_or_else(refused)?;
        let base = own_base(m, "a check", &check.request, base.clone())?;
        let call = Call {
            method: check.request.method,
            url: url_of(&base, "a check", &check.request, &cx)?,
            headers: &m.connector.headers,
            json: None,
            key,
            hosts,
            max_bytes: crate::manifest::default_max_bytes(),
            raw: false,
            timeout: None,
            media: None,
        };
        let body = self
            .transport
            .send(call)
            .await
            .and_then(|reply| understood(m, reply))
            .map_err(|_| refused())?;
        let fine = match body.pointer(&check.at) {
            Some(Value::Array(list)) => list.contains(&wanted),
            Some(v) => *v == wanted,
            None => false,
        };
        if fine { Ok(()) } else { Err(refused()) }
    }

    /// Once a person signs in: makes what `after_sign_in` says while its
    /// setting is not set, answering the setting and its value to keep.
    pub async fn after_sign_in(
        &self,
        m: &Manifest,
        provider: &Provider,
        settings: &Map<String, Value>,
        key: &str,
    ) -> Result<Option<(String, String)>, String> {
        let Some(after) = &m.connector.after_sign_in else {
            return Ok(None);
        };
        let values = setting_values(m, settings)?;
        if values.contains_key(&after.setting) {
            return Ok(None);
        }
        let (base, hosts) = base_of(m, &values, self.private)?;
        let key = key_of(m, provider, key)?;
        let base = own_base(m, "after sign-in", &after.request, base)?;
        let none = Value::Null;
        let cx = Context {
            input: &none,
            settings: &values,
            cursor: None,
            answer: None,
        };
        let call = Call {
            method: after.request.method,
            url: url_of(&base, "after sign-in", &after.request, &cx)?,
            headers: &m.connector.headers,
            json: after
                .request
                .json
                .as_ref()
                .map(|j| template::fill_json(j, &cx))
                .transpose()?,
            key,
            hosts: &hosts,
            max_bytes: crate::manifest::default_max_bytes(),
            raw: false,
            timeout: None,
            media: None,
        };
        let body = understood(m, self.transport.send(call).await?)?;
        let value = body
            .pointer(&after.from)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                format!(
                    "{}: after sign-in, no {} in the answer",
                    m.connector.name, after.from
                )
            })?;
        Ok(Some((after.setting.clone(), value.to_string())))
    }

    /// Saves `file`, named `name`, into the connection as its `saves`
    /// says (RFC 0019 step 2). Answers what the manifest keeps of the
    /// saved file, such as its id and address.
    pub async fn save(
        &self,
        m: &Manifest,
        provider: &Provider,
        settings: &Map<String, Value>,
        key: &str,
        name: &str,
        file: &File,
    ) -> Result<Value, String> {
        let c = &m.connector;
        let saves = c
            .saves
            .as_ref()
            .ok_or_else(|| format!("{} does not take files", c.name))?;
        if file.bytes.len() > crate::manifest::MAX_FILE_BYTES {
            return Err(format!(
                "a file is at most {} bytes",
                crate::manifest::MAX_FILE_BYTES
            ));
        }
        let values = setting_values(m, settings)?;
        if let Some(n) = saves.needs.iter().find(|n| !values.contains_key(*n)) {
            return Err(format!(
                "{} saves files only with its {n} set, and it is not",
                c.name
            ));
        }
        let (base, hosts) = base_of(m, &values, self.private)?;
        let key = key_of(m, provider, key)?;
        let base = own_base(m, "saving a file", &saves.request, base)?;
        let input = json!({ "name": name, "type": file.content_type });
        let cx = Context {
            input: &input,
            settings: &values,
            cursor: None,
            answer: None,
        };
        let call = Call {
            method: saves.request.method,
            url: url_of(&base, "saving a file", &saves.request, &cx)?,
            headers: &c.headers,
            json: saves
                .request
                .json
                .as_ref()
                .map(|j| template::fill_json(j, &cx))
                .transpose()?,
            key,
            hosts: &hosts,
            max_bytes: crate::manifest::default_max_bytes(),
            raw: false,
            // An upload of many megabytes takes longer than a call.
            timeout: Some(std::time::Duration::from_secs(300)),
            media: Some(Media {
                content_type: &file.content_type,
                bytes: &file.bytes,
            }),
        };
        let body = understood(m, self.transport.send(call).await?)?;
        let mut kept = Map::new();
        for p in &saves.keep {
            let name = p.rsplit('/').next().unwrap_or(p);
            kept.insert(
                name.to_string(),
                body.pointer(p).cloned().unwrap_or(Value::Null),
            );
        }
        Ok(Value::Object(kept))
    }

    /// What changed at the service since `since` (RFC 0020): each change
    /// as the manifest keeps it, and the token to ask with next time.
    /// Without a token it only begins: no changes, and the first token.
    pub async fn changes(
        &self,
        m: &Manifest,
        provider: &Provider,
        settings: &Map<String, Value>,
        key: &str,
        since: Option<&str>,
    ) -> Result<Changed, String> {
        let c = &m.connector;
        let ch = c
            .changes
            .as_ref()
            .ok_or_else(|| format!("{} does not list its changes", c.name))?;
        let values = setting_values(m, settings)?;
        let (connector_base, hosts) = base_of(m, &values, self.private)?;
        let key = key_of(m, provider, key)?;
        let token_at = |body: &Value, at: &str| {
            body.pointer(at)
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(String::from)
        };
        let Some(since) = since else {
            let body = self
                .ask_changes(m, &connector_base, &hosts, key, &values, &ch.start, None)
                .await?;
            let token = token_at(&body, &ch.start_token)
                .ok_or_else(|| format!("{}: no token to begin from", c.name))?;
            return Ok(Changed {
                changes: Vec::new(),
                token,
            });
        };
        let mut token = since.to_string();
        let mut changes = Vec::new();
        for _ in 0..ch.max_pages {
            let body = self
                .ask_changes(
                    m,
                    &connector_base,
                    &hosts,
                    key,
                    &values,
                    &ch.list,
                    Some(&token),
                )
                .await?;
            let items = body
                .pointer(&ch.items)
                .and_then(Value::as_array)
                .ok_or_else(|| format!("{}: the changes are not a list", c.name))?;
            for item in items {
                let mut kept = Map::new();
                for (name, p) in &ch.keep {
                    kept.insert(
                        name.clone(),
                        item.pointer(p).cloned().unwrap_or(Value::Null),
                    );
                }
                changes.push(kept);
            }
            if let Some(next) = token_at(&body, &ch.next) {
                token = next;
                continue;
            }
            let kept = token_at(&body, &ch.done)
                .ok_or_else(|| format!("{}: the last page gives no token to keep", c.name))?;
            return Ok(Changed {
                changes,
                token: kept,
            });
        }
        Err(format!(
            "{}: more than {} pages of changes; begin again",
            c.name, ch.max_pages
        ))
    }

    /// One request of listing changes, with `token` as `{{input.token}}`.
    #[allow(clippy::too_many_arguments)]
    async fn ask_changes(
        &self,
        m: &Manifest,
        base: &Url,
        hosts: &[String],
        key: Key<'_>,
        values: &BTreeMap<String, String>,
        request: &Request,
        token: Option<&str>,
    ) -> Result<Value, String> {
        let input = match token {
            Some(t) => json!({ "token": t }),
            None => Value::Null,
        };
        let base = own_base(m, "listing changes", request, base.clone())?;
        let cx = Context {
            input: &input,
            settings: values,
            cursor: None,
            answer: None,
        };
        let call = Call {
            method: request.method,
            url: url_of(&base, "listing changes", request, &cx)?,
            headers: &m.connector.headers,
            json: None,
            key,
            hosts,
            max_bytes: crate::manifest::default_max_bytes(),
            raw: false,
            timeout: None,
            media: None,
        };
        understood(m, self.transport.send(call).await?)
    }
}

/// What changed since a token, and the token for next time.
#[derive(Clone, Debug, PartialEq)]
pub struct Changed {
    pub changes: Vec<Map<String, Value>>,
    pub token: String,
}

/// Where the provider puts the key.
fn key_of<'a>(m: &Manifest, provider: &'a Provider, key: &'a str) -> Result<Key<'a>, String> {
    Ok(match &provider.sign_in {
        // The access token, which the program holding it keeps fresh.
        SignIn::Bearer | SignIn::OAuth2(_) => Key::Bearer(key),
        SignIn::ApiKey { header, prefix } => Key::Header(header, prefix, key),
        SignIn::QueryKey { parameter } => Key::Query(parameter, key),
        SignIn::Native => {
            return Err(format!(
                "{} is native: its program signs in",
                m.connector.name
            ));
        }
    })
}

/// A request on another of the service's hosts has its own base.
fn own_base(m: &Manifest, what: &str, request: &Request, base: Url) -> Result<Url, String> {
    match &request.base {
        Some(own) => Url::parse(own.trim_end_matches('/'))
            .map_err(|_| format!("{}: {what}'s base is not an address", m.connector.name)),
        None => Ok(base),
    }
}

/// The connection's settings as text, each part under `name.part`, with
/// defaults, required ones present and parts well formed.
pub(crate) fn setting_values(
    m: &Manifest,
    given: &Map<String, Value>,
) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for s in &m.settings {
        let value = given
            .get(&s.name)
            .and_then(Value::as_str)
            .map(String::from)
            .or_else(|| s.default.clone());
        let Some(value) = value else {
            if s.required {
                return Err(format!(
                    "{}'s {} is not set: a person sets it in the connection's settings",
                    m.connector.name, s.name
                ));
            }
            continue;
        };
        if !s.parts.is_empty() {
            let pieces: Vec<&str> = value.split('/').collect();
            let fine = pieces.len() == s.parts.len()
                && pieces.iter().all(|p| {
                    !p.is_empty()
                        && p.chars()
                            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
                });
            if !fine {
                return Err(format!("{} is {}", s.name, s.parts.join("/")));
            }
            for (name, piece) in s.parts.iter().zip(pieces) {
                out.insert(format!("{}.{name}", s.name), piece.to_string());
            }
        }
        out.insert(s.name.clone(), value);
    }
    Ok(out)
}

/// The base every path joins, and the hosts a request may reach. A base a
/// person set may be any host, and plain HTTP only on a private address.
fn base_of(
    m: &Manifest,
    values: &BTreeMap<String, String>,
    this_machine: bool,
) -> Result<(Url, Vec<String>), String> {
    let c = &m.connector;
    let (text, by_person) = match c.base_setting.as_ref().and_then(|n| values.get(n)) {
        Some(v) => (v.as_str(), true),
        None => (c.base.as_str(), false),
    };
    let url = Url::parse(text.trim_end_matches('/'))
        .map_err(|_| format!("{}'s address {text:?} is not an address", c.name))?;
    let host = url
        .host_str()
        .ok_or_else(|| format!("{}'s address has no host", c.name))?
        .to_string();
    let scheme_fine = match url.scheme() {
        "https" => true,
        "http" => (by_person || this_machine) && private(&host),
        _ => false,
    };
    if !scheme_fine {
        return Err(format!(
            "{}'s address {text:?} is not https (plain http only for a private address a person sets)",
            c.name
        ));
    }
    if !by_person && !this_machine && !c.hosts.contains(&host) {
        return Err(format!("{}: {host} is not one of its hosts", c.name));
    }
    let mut hosts = c.hosts.clone();
    if !hosts.contains(&host) {
        hosts.push(host);
    }
    Ok((url, hosts))
}

/// This machine or a private network's address.
pub(crate) fn private(host: &str) -> bool {
    if host == "localhost" {
        return true;
    }
    match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00,
        Err(_) => false,
    }
}

/// The request's address: the base, each path segment filled and encoded
/// on its own, then the query.
fn url_of(base: &Url, action: &str, request: &Request, cx: &Context) -> Result<Url, String> {
    let mut url = base.clone();
    {
        let mut segments = url
            .path_segments_mut()
            .map_err(|_| "the base cannot take a path".to_string())?;
        segments.pop_if_empty();
        // A path the manifest ends with `/`, as some services' paths do,
        // keeps it. That last empty segment is the manifest's own: a
        // filled value is still never empty.
        let path = request.path.trim_start_matches('/');
        let (path, slash) = match path.strip_suffix('/') {
            Some(p) => (p, true),
            None => (path, false),
        };
        for raw in path.split('/') {
            let filled = template::fill_text(&template::parse(raw)?, cx)?;
            if filled.is_empty() || filled == "." || filled == ".." {
                return Err(format!("a path segment of {action} is empty or relative"));
            }
            segments.push(&filled);
        }
        if slash {
            segments.push("");
        }
    }
    let mut query = Vec::new();
    for (name, t) in &request.query {
        if let Some(v) = template::fill_str(t, cx)? {
            let text = match v {
                Value::String(s) => s,
                other => other.to_string(),
            };
            query.push((name.clone(), text));
        }
    }
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query);
    }
    Ok(url)
}

/// The body of a reply the service says went well.
fn understood(m: &Manifest, reply: Reply) -> Result<Value, String> {
    let c = &m.connector;
    let message = |at: &Option<String>| {
        at.as_ref()
            .and_then(|p| reply.body.pointer(p))
            .and_then(Value::as_str)
            .map(String::from)
    };
    if !(200..300).contains(&reply.status) {
        let why = message(&c.errors.message).unwrap_or_else(|| "no message".into());
        return Err(format!("{}: {}: {why}", c.name, reply.status));
    }
    if let Some(why) = message(&c.errors.in_body) {
        return Err(format!("{}: {why}", c.name));
    }
    Ok(reply.body)
}

/// Takes the files out of an answer whose items hold data URIs, leaving
/// the rest of each item (RFC 0019).
fn take_data_uris(
    m: &Manifest,
    a: &Action,
    f: &FileAnswer,
    last: &mut Value,
) -> Result<Vec<File>, String> {
    let name = || format!("{}.{}", m.connector.name, a.name);
    let at = f.at.as_deref().unwrap_or_default();
    let field = f.field.as_deref().unwrap_or_default();
    let place = last
        .pointer_mut(at)
        .ok_or_else(|| format!("{}: the answer has no files at {at}", name()))?;
    let items: Vec<&mut Value> = match place {
        Value::Array(list) => list.iter_mut().collect(),
        one => vec![one],
    };
    let mut files = Vec::new();
    for item in items {
        let Some(uri) = item.as_object_mut().and_then(|o| o.remove(field)) else {
            continue;
        };
        let uri = uri.as_str().unwrap_or_default();
        files.push(
            data_uri(uri, f.max_bytes)
                .ok_or_else(|| format!("{}: a file is not a data URI", name()))?,
        );
    }
    if files.is_empty() {
        return Err(format!("{}: the service answered no file", name()));
    }
    Ok(files)
}

/// `data:<type>;base64,<bytes>`, as a file at most `max` bytes.
fn data_uri(uri: &str, max: usize) -> Option<File> {
    use base64::Engine as _;
    let (head, data) = uri.strip_prefix("data:")?.split_once(',')?;
    let content_type = head.strip_suffix(";base64")?;
    if !content_type.contains('/') || data.len() / 4 * 3 > max + 3 {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    (bytes.len() <= max).then(|| File {
        content_type: content_type.to_string(),
        bytes,
    })
}

pub(crate) fn answer_of(
    a: &Action,
    input: &Value,
    values: &BTreeMap<String, String>,
    items: Vec<Value>,
    last: &Value,
) -> Result<Value, String> {
    let cut = |v: &Value| -> Value {
        if a.answer.keep.is_empty() {
            return v.clone();
        }
        let mut out = Map::new();
        for p in &a.answer.keep {
            if let Some(found) = v.pointer(p) {
                let name = p.rsplit('/').next().unwrap_or(p);
                out.insert(name.to_string(), found.clone());
            }
        }
        Value::Object(out)
    };
    if let Some(name) = &a.answer.list_as {
        let list: Vec<Value> = items.iter().map(cut).collect();
        return Ok(json!({ name: list }));
    }
    if let Some(j) = &a.answer.json {
        let cx = Context {
            input,
            settings: values,
            cursor: None,
            answer: Some(last),
        };
        return template::fill_json(j, &cx);
    }
    Ok(cut(last))
}

/// A file's metadata and its bytes as one `multipart/related` body, with a
/// boundary found in neither.
pub fn multipart_related(meta: &Value, media: Media<'_>) -> (String, Vec<u8>) {
    let meta = meta.to_string();
    let mut n: u64 = 0;
    let boundary = loop {
        let b = format!("agentfellows-part-{n:016x}");
        let found = |hay: &[u8]| hay.windows(b.len()).any(|w| w == b.as_bytes());
        if !found(meta.as_bytes()) && !found(media.bytes) {
            break b;
        }
        n += 1;
    };
    let mut body = Vec::with_capacity(media.bytes.len() + meta.len() + 256);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta}\r\n--{boundary}\r\nContent-Type: {}\r\n\r\n",
            media.content_type
        )
        .as_bytes(),
    );
    body.extend_from_slice(media.bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (boundary, body)
}

/// The real transport, over HTTPS with reqwest. It puts the key on the
/// request, follows a redirect only to the call's hosts, and reads at most
/// the call's bytes.
pub struct Http {
    client: reqwest::Client,
}

impl Http {
    pub fn new(user_agent: &str) -> Http {
        Http {
            client: builder(user_agent).build().expect("an HTTP client"),
        }
    }

    /// The same, sending every request through a proxy and trusting the
    /// authority whose certificate (PEM) it gives, as code behind the
    /// broker's proxy does ([`crate::proxy`]).
    pub fn through(user_agent: &str, proxy: &str, certificate: &str) -> Result<Http, String> {
        let proxy = reqwest::Proxy::all(proxy).map_err(|e| format!("the proxy: {e}"))?;
        let authority = reqwest::Certificate::from_pem(certificate.as_bytes())
            .map_err(|e| format!("the proxy's certificate: {e}"))?;
        let client = builder(user_agent)
            .proxy(proxy)
            .add_root_certificate(authority)
            .build()
            .map_err(|e| format!("an HTTP client: {e}"))?;
        Ok(Http { client })
    }
}

fn builder(user_agent: &str) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .user_agent(user_agent)
        .timeout(std::time::Duration::from_secs(20))
        // Redirects are followed by hand, each checked.
        .redirect(reqwest::redirect::Policy::none())
}

impl Transport for Http {
    async fn send(&self, call: Call<'_>) -> Result<Reply, String> {
        let mut url = call.url.clone();
        for _ in 0..5 {
            let mut target = url.clone();
            if let Key::Query(name, key) = call.key {
                target.query_pairs_mut().append_pair(name, key);
            }
            let method = reqwest::Method::from_bytes(call.method.as_str().as_bytes())
                .expect("a known method");
            let mut req = self.client.request(method, target);
            for (name, value) in call.headers {
                req = req.header(name, value);
            }
            req = match call.key {
                Key::Bearer(key) => req.bearer_auth(key),
                Key::Header(name, prefix, key) => req.header(name, format!("{prefix}{key}")),
                Key::Query(..) => req,
            };
            req = match (&call.json, call.media) {
                (Some(meta), Some(media)) => {
                    let (boundary, body) = multipart_related(meta, media);
                    req.header(
                        reqwest::header::CONTENT_TYPE,
                        format!("multipart/related; boundary={boundary}"),
                    )
                    .body(body)
                }
                (Some(body), None) => req.json(body),
                (None, Some(_)) => return Err("a file is sent with its metadata".into()),
                (None, None) => req,
            };
            if let Some(t) = call.timeout {
                req = req.timeout(t);
            }
            // Errors leave the address out: a query key would be in it.
            let mut resp = req.send().await.map_err(|e| e.without_url().to_string())?;
            let status = resp.status();
            if status.is_redirection() {
                let next = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|l| l.to_str().ok())
                    .and_then(|l| url.join(l).ok())
                    .ok_or("a redirect without a place")?;
                let host = next.host_str().unwrap_or_default().to_string();
                let same_scheme =
                    next.scheme() == "https" || (next.scheme() == url.scheme() && private(&host));
                if !call.hosts.contains(&host) || !same_scheme {
                    return Err(format!(
                        "redirected to {host}, which is not one of its hosts"
                    ));
                }
                url = next;
                continue;
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = resp
                .chunk()
                .await
                .map_err(|e| e.without_url().to_string())?
            {
                if bytes.len() + chunk.len() > call.max_bytes {
                    return Err(format!("the answer is over {} bytes", call.max_bytes));
                }
                bytes.extend_from_slice(&chunk);
            }
            if call.raw && status.is_success() {
                return Ok(Reply {
                    status: status.as_u16(),
                    body: Value::Null,
                    bytes: Some(bytes),
                });
            }
            // JSON when it is JSON; a document exported as text is text.
            let body = match serde_json::from_slice(&bytes) {
                Ok(json) => json,
                Err(_) if bytes.is_empty() => Value::Null,
                Err(_) => Value::String(String::from_utf8_lossy(&bytes).into_owned()),
            };
            return Ok(Reply {
                status: status.as_u16(),
                body,
                bytes: None,
            });
        }
        Err("too many redirects".into())
    }
}
