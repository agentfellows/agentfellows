//! MCP servers as connectors (RFC 0013 step 4): a server's own tools as a
//! connection's actions, reached over MCP's Streamable HTTP with the
//! access token of a person's sign-in, which only this program holds.
//!
//! A server is found and signed in to as MCP's authorization asks: its
//! answer to a request without a token names its protected resource's
//! metadata (RFC 9728), which names the authorization server, whose
//! metadata (RFC 8414) gives the approval page, the token address and a
//! registration address (RFC 7591). The program that links this registers
//! itself there once, as a public client, and signs in with PKCE and the
//! server as the token's resource (RFC 8707), with [`crate::oauth`].
//!
//! A tool's level comes from its annotations: `readOnlyHint` makes it a
//! read; otherwise it deletes unless `destructiveHint` says it does not,
//! as MCP's own default is. Every answer is a stranger's words.
//!
//! A tool the server keeps for its own screens is left out (RFC 0051):
//! MCP Apps lets a tool say who may call it, the model, a screen or
//! both, and one the model may not call is no agent's tool.

use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue, WWW_AUTHENTICATE};
use reqwest::{StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::manifest::{Level, OAuth2};
use crate::net;

/// The protocol version this client speaks.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// The most bytes read of any one answer.
pub const MAX_BYTES: usize = 1_048_576;

/// The most pages of a server's tools read.
pub(crate) const MAX_PAGES: usize = 20;

/// The most tools kept from one server.
pub const MAX_TOOLS: usize = 200;

/// One of a server's tools, as it describes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    /// The server's own name for it, such as `create_issue`.
    pub name: String,
    /// Words for people, when the server gives them.
    pub title: Option<String>,
    /// Words for the model.
    pub description: String,
    pub input_schema: Value,
    /// What it can do, from its annotations.
    pub level: Level,
}

/// How a server is signed in to, as its metadata says.
#[derive(Clone, Debug, PartialEq)]
pub struct Discovered {
    /// The approval page, the token address and the server as the token's
    /// resource.
    pub oauth: OAuth2,
    /// Where a client registers itself, when the server lets one.
    pub registration: Option<String>,
    /// The scopes the server asks for.
    pub scopes: Vec<String>,
}

/// A client registered with a server's authorization server.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Registered {
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
}

impl std::fmt::Debug for Registered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registered")
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

/// What each request to a server carries to sign in: an OAuth access
/// token, or headers a person gave, each value a key (RFC 0071).
#[derive(Clone)]
pub enum SignIn {
    Bearer(String),
    Headers(Vec<(String, String)>),
}

/// Header names HTTP and MCP use themselves, which no key may take.
const OWN_HEADERS: &[&str] = &[
    "host",
    "content-type",
    "content-length",
    "accept",
    "connection",
    "transfer-encoding",
    "cookie",
    "mcp-session-id",
    "mcp-protocol-version",
];

/// Whether `name` may carry a key to a server: letters, digits and `-`,
/// and none HTTP or MCP uses itself.
pub fn check_header_name(name: &str) -> Result<(), String> {
    let plain = !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !plain {
        return Err(format!(
            "{name:?} is not a header's name: letters, digits and -"
        ));
    }
    if OWN_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
        return Err(format!("{name} is a header HTTP or MCP sets itself"));
    }
    Ok(())
}

/// A client of MCP servers. It follows no redirect, reaches only HTTPS
/// (plain HTTP on this machine, for tests) and reads at most
/// [`MAX_BYTES`] of any answer.
#[derive(Clone)]
pub struct Mcp {
    http: reqwest::Client,
    this_machine: bool,
}

impl Mcp {
    pub fn new(agent: &str) -> Result<Mcp, String> {
        let http = reqwest::Client::builder()
            .user_agent(agent)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .map_err(|e| format!("the MCP client: {e}"))?;
        Ok(Mcp {
            http,
            this_machine: false,
        })
    }

    /// The same, reaching servers on this machine over plain HTTP, as a
    /// test's stand-ins are.
    pub fn reaching_this_machine(mut self) -> Mcp {
        self.this_machine = true;
        self
    }

    /// The client's HTTP, for signing in with [`crate::oauth`].
    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// An address this client may reach.
    pub fn address(&self, text: &str) -> Result<Url, String> {
        let url = Url::parse(text.trim()).map_err(|_| format!("{text:?} is not an address"))?;
        let host = url.host_str().unwrap_or_default().to_string();
        let fine = match url.scheme() {
            "https" => !host.is_empty(),
            "http" => self.this_machine && crate::engine::private(&host),
            _ => false,
        };
        if !fine || !url.username().is_empty() || url.password().is_some() {
            return Err(format!("{text:?} is not an https address"));
        }
        Ok(url)
    }

    /// An address `server` names. A public server may name only public
    /// ones, so none leads this client into its own network; one on a
    /// private network may name its neighbours.
    async fn named(&self, server: &Url, text: &str) -> Result<Url, String> {
        let url = self.address(text)?;
        if !net::leads_out(&url).await && net::leads_out(server).await {
            return Err(format!(
                "{server} names {url}, which is not a public address"
            ));
        }
        Ok(url)
    }

    /// How `server` is signed in to: asked once without a token, its
    /// answer names its resource's metadata, which names its
    /// authorization server.
    pub async fn discover(&self, server: &str) -> Result<Discovered, String> {
        let url = self.address(server)?;
        let resp = self
            .http
            .post(url.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .json(&initialize(0))
            .send()
            .await
            .map_err(|e| format!("reaching {url}: {}", e.without_url()))?;
        if resp.status() != StatusCode::UNAUTHORIZED {
            return Err(format!(
                "{url} answered {} without a sign-in: a server that needs none is not supported yet",
                resp.status()
            ));
        }
        let named = resource_metadata(resp.headers());
        let metadata_url = match named {
            Some(u) => self.named(&url, &u).await?,
            None => well_known(&url, "oauth-protected-resource")?,
        };
        let resource: Value = self.get_json(&metadata_url).await?;
        // The token would be for what the answer names, so it must be this
        // server (RFC 9728, section 3.3).
        let named = resource["resource"].as_str();
        if let Some(named) = named
            && self.address(named)?.origin() != url.origin()
        {
            return Err(format!(
                "{url} asks for a sign-in to {named}, another server"
            ));
        }
        let issuer = resource["authorization_servers"]
            .get(0)
            .and_then(Value::as_str)
            .ok_or("the server names no authorization server")?;
        let issuer = self.named(&url, issuer).await?;
        let auth: Value = self
            .get_json(&well_known(&issuer, "oauth-authorization-server")?)
            .await?;
        let field = async |name: &str| -> Result<String, String> {
            let text = auth[name]
                .as_str()
                .ok_or_else(|| format!("the authorization server names no {name}"))?;
            Ok(self.named(&url, text).await?.to_string())
        };
        let revoke = match auth["revocation_endpoint"].as_str() {
            Some(r) => self.named(&url, r).await.ok().map(String::from),
            None => None,
        };
        let registration = match auth["registration_endpoint"].as_str() {
            Some(r) => Some(self.named(&url, r).await?.to_string()),
            None => None,
        };
        if !auth["code_challenge_methods_supported"]
            .as_array()
            .is_some_and(|m| m.iter().any(|x| x == "S256"))
        {
            return Err("the authorization server does not take PKCE's S256".into());
        }
        let scopes = resource["scopes_supported"]
            .as_array()
            .map(|s| {
                s.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        Ok(Discovered {
            oauth: OAuth2 {
                authorize: field("authorization_endpoint").await?,
                token: field("token_endpoint").await?,
                revoke,
                extra_authorize: Default::default(),
                resource: Some(
                    resource["resource"]
                        .as_str()
                        .map(String::from)
                        .unwrap_or_else(|| url.to_string()),
                ),
            },
            registration,
            scopes,
        })
    }

    /// Registers a public client named `name` that comes back to
    /// `redirect` (RFC 7591).
    pub async fn register(
        &self,
        registration: &str,
        name: &str,
        redirect: &str,
    ) -> Result<Registered, String> {
        let url = self.address(registration)?;
        let resp = self
            .http
            .post(url)
            .json(&json!({
                "client_name": name,
                "redirect_uris": [redirect],
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
                "token_endpoint_auth_method": "none",
            }))
            .send()
            .await
            .map_err(|e| format!("registering: {}", e.without_url()))?;
        let status = resp.status();
        let body: Value = read_json(resp).await?;
        if !status.is_success() {
            let why = body["error_description"]
                .as_str()
                .or(body["error"].as_str())
                .unwrap_or("no reason given");
            return Err(format!("registering: {status}: {why}"));
        }
        serde_json::from_value(body).map_err(|_| "registering: no client_id in the answer".into())
    }

    /// The server's tools, every page of them, at most [`MAX_TOOLS`].
    pub async fn tools(&self, server: &str, sign_in: &SignIn) -> Result<Vec<Tool>, String> {
        let mut s = self.session(server, sign_in).await?;
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let page = s.call("tools/list", params).await?;
            for t in page["tools"].as_array().into_iter().flatten() {
                if !for_model(t) {
                    continue;
                }
                if out.len() == MAX_TOOLS {
                    return Ok(out);
                }
                out.push(tool_of(t)?);
            }
            cursor = page["nextCursor"].as_str().map(String::from);
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }

    /// Calls the server's tool `name` with `arguments`: its structured
    /// answer, or its text as `{ "text": ... }`. A tool's error is an
    /// error.
    pub async fn call(
        &self,
        server: &str,
        sign_in: &SignIn,
        name: &str,
        arguments: &Value,
    ) -> Result<Value, String> {
        let mut s = self.session(server, sign_in).await?;
        let result = s
            .call(
                "tools/call",
                json!({ "name": name, "arguments": arguments }),
            )
            .await?;
        answer_of(name, &result)
    }

    /// A session with `server`: initialized, its id kept for the requests
    /// that follow.
    async fn session(&self, server: &str, sign_in: &SignIn) -> Result<Session, String> {
        if let SignIn::Headers(headers) = sign_in {
            for (name, value) in headers {
                check_header_name(name)?;
                // A value is a key: its error never quotes it.
                if HeaderValue::from_str(value).is_err() {
                    return Err(format!("the value of {name} is not one a header can carry"));
                }
            }
        }
        let mut s = Session {
            mcp: self.clone(),
            url: self.address(server)?,
            sign_in: sign_in.clone(),
            id: None,
            next: 1,
        };
        s.call("initialize", initialize(0)["params"].clone())
            .await?;
        s.notify("notifications/initialized").await?;
        Ok(s)
    }

    async fn get_json(&self, url: &Url) -> Result<Value, String> {
        let resp = self
            .http
            .get(url.clone())
            .header(ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| format!("reaching {url}: {}", e.without_url()))?;
        if !resp.status().is_success() {
            return Err(format!("{url} answered {}", resp.status()));
        }
        read_json(resp).await
    }
}

struct Session {
    mcp: Mcp,
    url: Url,
    sign_in: SignIn,
    /// `Mcp-Session-Id`, when the server gave one.
    id: Option<String>,
    next: u64,
}

impl Session {
    fn request(&self, body: &Value) -> reqwest::RequestBuilder {
        let mut r = self.mcp.http.post(self.url.clone());
        r = match &self.sign_in {
            SignIn::Bearer(token) => r.bearer_auth(token),
            SignIn::Headers(headers) => headers.iter().fold(r, |r, (name, value)| {
                r.header(name.as_str(), value.as_str())
            }),
        };
        r = r
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .header("MCP-Protocol-Version", PROTOCOL_VERSION)
            .json(body);
        if let Some(id) = &self.id {
            r = r.header("Mcp-Session-Id", id);
        }
        r
    }

    /// One request and its answer's result.
    async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let resp = self
            .request(&body)
            .send()
            .await
            .map_err(|e| format!("{method}: {}", e.without_url()))?;
        // A key a person gave that is refused, as 401 or 403, needs them to
        // give it again; OAuth's 403 may be a scope, so only its 401 does.
        let refused = resp.status() == StatusCode::UNAUTHORIZED
            || (resp.status() == StatusCode::FORBIDDEN
                && matches!(self.sign_in, SignIn::Headers(_)));
        if refused {
            return Err("the server refused the sign-in: sign in again".into());
        }
        if !resp.status().is_success() {
            return Err(format!("{method}: the server answered {}", resp.status()));
        }
        if let Some(sid) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
        {
            self.id = Some(sid.to_string());
        }
        let streamed = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|t| t.starts_with("text/event-stream"));
        let text = read_text(resp).await?;
        let answer = if streamed {
            events(&text)
                .into_iter()
                .find(|m| m["id"] == id)
                .ok_or_else(|| format!("{method}: no answer in the server's stream"))?
        } else {
            serde_json::from_str(&text).map_err(|_| format!("{method}: the answer is not JSON"))?
        };
        if let Some(e) = answer.get("error") {
            let why = e["message"].as_str().unwrap_or("no reason given");
            return Err(format!("{method}: {why}"));
        }
        Ok(answer["result"].clone())
    }

    async fn notify(&mut self, method: &str) -> Result<(), String> {
        let body = json!({ "jsonrpc": "2.0", "method": method });
        let resp = self
            .request(&body)
            .send()
            .await
            .map_err(|e| format!("{method}: {}", e.without_url()))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(format!("{method}: the server answered {}", resp.status()))
        }
    }
}

pub(crate) fn initialize(id: u64) -> Value {
    json!({
        "jsonrpc": "2.0", "id": id, "method": "initialize",
        "params": {
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "agent-armory", "version": env!("CARGO_PKG_VERSION") },
        },
    })
}

/// The `resource_metadata` a 401's `WWW-Authenticate` names.
fn resource_metadata(headers: &HeaderMap<HeaderValue>) -> Option<String> {
    let h = headers.get(WWW_AUTHENTICATE)?.to_str().ok()?;
    let at = h.find("resource_metadata=")? + "resource_metadata=".len();
    let rest = &h[at..];
    let value = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => rest.split([',', ' ']).next()?,
    };
    Some(value.to_string())
}

/// `/.well-known/<name>` on `url`'s origin, with its path after, as RFC
/// 8414 and RFC 9728 place it.
fn well_known(url: &Url, name: &str) -> Result<Url, String> {
    let path = url.path().trim_end_matches('/');
    let mut out = url.clone();
    out.set_query(None);
    out.set_path(&format!("/.well-known/{name}{path}"));
    Ok(out)
}

/// A `tools/call` result: its structured answer, or its text as
/// `{ "text": ... }`; a tool's error is an error.
pub(crate) fn answer_of(name: &str, result: &Value) -> Result<Value, String> {
    let text: Vec<String> = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(text_of)
        .collect();
    if result["isError"] == true {
        return Err(format!("{name}: {}", text.join("\n")));
    }
    match result.get("structuredContent") {
        Some(v) if !v.is_null() => Ok(v.clone()),
        _ => Ok(json!({ "text": text.join("\n") })),
    }
}

/// One part of a tool's answer as text, or `None` for a part with none
/// to give (an image). MCP has a tool answer in text parts and in
/// resources: a server that sends a file, as GitHub's does for
/// `get_file_contents`, puts its text in an embedded resource and only a
/// line about it in a text part, so reading text parts alone lost the
/// file. A resource of bytes, or a link to one, is named, not read.
fn text_of(part: &Value) -> Option<String> {
    match part["type"].as_str()? {
        "text" => part["text"].as_str().map(str::to_string),
        "resource" => {
            let r = &part["resource"];
            let uri = r["uri"].as_str().unwrap_or("a resource");
            match r["text"].as_str() {
                Some(text) => Some(format!("{uri}:\n{text}")),
                None => Some(format!(
                    "{uri}: {} bytes, not shown",
                    r["mimeType"].as_str().unwrap_or("binary")
                )),
            }
        }
        "resource_link" => {
            let uri = part["uri"].as_str()?;
            Some(format!("a link to {uri}"))
        }
        _ => None,
    }
}

/// Whether the model may call the tool. MCP Apps puts who may call it in
/// `_meta.ui.visibility`, a list of `model` and `app` (a screen); with no
/// list, both may. A list without `model` keeps the tool for the server's
/// screens, so no agent is given it.
pub(crate) fn for_model(t: &Value) -> bool {
    match t["_meta"]["ui"]["visibility"].as_array() {
        Some(who) => who.iter().any(|w| w == "model"),
        None => true,
    }
}

/// A tool as the server lists it.
pub(crate) fn tool_of(t: &Value) -> Result<Tool, String> {
    let name = t["name"]
        .as_str()
        .filter(|n| !n.is_empty() && n.len() <= 128)
        .ok_or("a tool without a name")?;
    let a = &t["annotations"];
    let level = if a["readOnlyHint"] == true {
        Level::Read
    } else if a["destructiveHint"] == false {
        Level::Write
    } else {
        Level::Destructive
    };
    Ok(Tool {
        name: name.to_string(),
        title: t["title"]
            .as_str()
            .or(a["title"].as_str())
            .map(String::from),
        description: t["description"].as_str().unwrap_or_default().to_string(),
        input_schema: t
            .get("inputSchema")
            .cloned()
            .unwrap_or_else(|| json!({ "type": "object" })),
        level,
    })
}

/// The JSON-RPC messages in a stream of server-sent events.
fn events(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut data = String::new();
    for line in text.lines().chain(std::iter::once("")) {
        if let Some(d) = line.strip_prefix("data:") {
            data.push_str(d.trim_start());
        } else if line.is_empty() && !data.is_empty() {
            if let Ok(v) = serde_json::from_str(&data) {
                out.push(v);
            }
            data.clear();
        }
    }
    out
}

async fn read_text(mut resp: reqwest::Response) -> Result<String, String> {
    let mut body = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("reading the answer: {}", e.without_url()))?
    {
        if body.len() + chunk.len() > MAX_BYTES {
            return Err(format!("the answer is larger than {MAX_BYTES} bytes"));
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).map_err(|_| "the answer is not text".into())
}

async fn read_json(resp: reqwest::Response) -> Result<Value, String> {
    let text = read_text(resp).await?;
    serde_json::from_str(&text).map_err(|_| "the answer is not JSON".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_answer_keeps_an_embedded_resources_text() {
        // As GitHub's server answers get_file_contents: a line in a text
        // part, and the file itself in an embedded resource.
        let result = json!({ "content": [
            { "type": "text", "text": "successfully downloaded text file (SHA: abc)" },
            { "type": "resource", "resource": {
                "uri": "repo://o/r/contents/a.py", "mimeType": "text/plain", "text": "print(1)\n" } },
            { "type": "resource", "resource": { "uri": "repo://o/r/contents/logo.png", "mimeType": "image/png", "blob": "iVBO" } },
            { "type": "resource_link", "uri": "repo://o/r/contents/b.py", "name": "b.py" },
            { "type": "image", "data": "iVBO", "mimeType": "image/png" },
        ] });
        let text = answer_of("gh.get_file_contents", &result).unwrap()["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(text.contains("successfully downloaded"), "{text}");
        assert!(
            text.contains("repo://o/r/contents/a.py:\nprint(1)"),
            "{text}"
        );
        assert!(
            text.contains("logo.png: image/png bytes, not shown"),
            "{text}"
        );
        assert!(
            text.contains("a link to repo://o/r/contents/b.py"),
            "{text}"
        );
    }

    use super::*;

    #[test]
    fn a_tool_kept_for_screens_is_not_the_models() {
        let with =
            |v: Value| for_model(&json!({ "name": "t", "_meta": { "ui": { "visibility": v } } }));
        assert!(
            for_model(&json!({ "name": "t" })),
            "no list: both may call it"
        );
        assert!(for_model(
            &json!({ "name": "t", "_meta": { "ui": { "resourceUri": "ui://t" } } })
        ));
        assert!(with(json!(["model", "app"])));
        assert!(with(json!(["model"])));
        assert!(!with(json!(["app"])), "for its screens only");
        assert!(!with(json!([])), "for no one");
    }

    #[test]
    fn a_tools_level_follows_its_annotations() {
        let level = |a: Value| {
            tool_of(&json!({ "name": "t", "annotations": a }))
                .unwrap()
                .level
        };
        assert_eq!(level(json!({ "readOnlyHint": true })), Level::Read);
        assert_eq!(level(json!({ "destructiveHint": false })), Level::Write);
        assert_eq!(level(json!({})), Level::Destructive, "MCP's default");
        assert_eq!(level(Value::Null), Level::Destructive);
    }

    #[test]
    fn the_metadata_is_found() {
        let mut h = HeaderMap::new();
        h.insert(
            WWW_AUTHENTICATE,
            HeaderValue::from_static(
                r#"Bearer realm="OAuth", resource_metadata="https://mcp.example/.well-known/oauth-protected-resource/mcp", scope="read write""#,
            ),
        );
        assert_eq!(
            resource_metadata(&h).as_deref(),
            Some("https://mcp.example/.well-known/oauth-protected-resource/mcp")
        );
        let url = Url::parse("https://mcp.example/mcp").unwrap();
        assert_eq!(
            well_known(&url, "oauth-protected-resource")
                .unwrap()
                .as_str(),
            "https://mcp.example/.well-known/oauth-protected-resource/mcp"
        );
    }

    #[test]
    fn a_stream_holds_its_answers() {
        let text = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{}}\n\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"x\"}\n";
        let found = events(text);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0]["id"], 2);
    }

    #[test]
    fn only_https_is_reached() {
        let m = Mcp::new("t").unwrap();
        assert!(m.address("https://mcp.example/mcp").is_ok());
        assert!(m.address("http://mcp.example/mcp").is_err());
        assert!(m.address("http://127.0.0.1:9/mcp").is_err());
        assert!(m.address("https://user:pw@mcp.example/").is_err());
        let local = Mcp::new("t").unwrap().reaching_this_machine();
        assert!(local.address("http://127.0.0.1:9/mcp").is_ok());
    }
}
