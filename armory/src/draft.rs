//! Drafting a connector from a service's API description (control-plane
//! RFC 0059 step 1): an OpenAPI 3 document in, a provider file and a
//! connector file with its recordings out, for a person to finish.
//!
//! The draft fills in what the description says and guesses only towards
//! caution: a `GET` reads, `POST`, `PUT` and `PATCH` write, `DELETE`
//! destroys, and an operation whose words say it sends or charges is marked
//! `public`. Each recording is the drafted action run through the engine
//! against the description's example answer, so a draft passes its own
//! recordings; one made from a schema, with no example, says `made_up`.
//! The files are checked as any manifest is before they are written.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};

use crate::engine::{Call, Engine, Reply, Transport};
use crate::manifest::{Level, Manifest, Method, Provider, valid_name};
use crate::recording;

/// A description with more operations than this drafts none until `only`
/// names the ones wanted: a connector is a choice of actions.
pub const MAX_OPERATIONS: usize = 40;

/// The most pages a drafted paged action reads.
const DRAFT_MAX_PAGES: u32 = 10;

/// How deep a schema is followed into nested objects and lists.
const SCHEMA_DEPTH: usize = 3;

/// Words in an operation's name or summary that mean it reaches people
/// outside the project (RFC 0057), for any action that is not a read.
const PUBLIC_WORDS: &[&str] = &["send", "publish", "post", "email", "charge"];

/// What the person running `fella connectors draft` chose.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The connector's name; from the description's title when absent.
    pub name: Option<String>,
    /// How an application groups it, such as `support` or `social`.
    pub category: Option<String>,
    /// Operation ids or tags to draft; every operation when empty.
    pub only: Vec<String>,
    /// The service's address, when the description's is missing or not
    /// https.
    pub base: Option<String>,
    /// Where the description came from, such as its address, named in the
    /// connector file's header.
    pub source: Option<String>,
}

/// A drafted pair of files, and what the person should look at.
#[derive(Debug)]
pub struct Draft {
    /// The connector's name, which both files are named after.
    pub name: String,
    pub provider_toml: String,
    pub connector_toml: String,
    /// Operations left out and guesses to check, one line each.
    pub notes: Vec<String>,
}

/// The most bytes of an API description read from an address.
pub const MAX_DESCRIPTION_BYTES: usize = 32 << 20;

/// Reads an API description from a file or an `https://` address, and
/// parses it as JSON. One in YAML is refused with how to convert it.
pub async fn read_description(source: &str) -> Result<Value, String> {
    if source.starts_with("https://") {
        return fetch_json(source).await;
    }
    let text = std::fs::read_to_string(source).map_err(|e| format!("{source}: {e}"))?;
    parse_json(source, &text)
}

/// How long an address may take to answer, body included.
pub(crate) const FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// The client that reads descriptions and directory listings: it gives
/// up after `timeout`, which covers the whole body, so a server that
/// stalls cannot hold the caller.
pub(crate) fn client(timeout: std::time::Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|e| format!("the description client: {e}"))
}

/// Fetches `url` and parses its answer as JSON, at most
/// `MAX_DESCRIPTION_BYTES`. Any scheme: the caller chooses the address.
pub(crate) async fn fetch_json(url: &str) -> Result<Value, String> {
    fetch_json_with(&client(FETCH_TIMEOUT)?, url).await
}

async fn fetch_json_with(client: &reqwest::Client, url: &str) -> Result<Value, String> {
    let reply = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("{url}: {e}"))?;
    if !reply.status().is_success() {
        return Err(format!("{url}: {}", reply.status()));
    }
    json_of(url, reply).await
}

/// A successful answer's body, as JSON, at most `MAX_DESCRIPTION_BYTES`.
/// It is read chunk by chunk and refused as soon as it passes the limit,
/// so an answer without a length cannot fill memory.
pub(crate) async fn json_of(url: &str, mut reply: reqwest::Response) -> Result<Value, String> {
    let too_big = || format!("{url}: more than {MAX_DESCRIPTION_BYTES} bytes");
    if reply
        .content_length()
        .is_some_and(|n| n > MAX_DESCRIPTION_BYTES as u64)
    {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = reply.chunk().await.map_err(|e| format!("{url}: {e}"))? {
        if bytes.len() + chunk.len() > MAX_DESCRIPTION_BYTES {
            return Err(too_big());
        }
        bytes.extend_from_slice(&chunk);
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("{url}: not text"))?;
    parse_json(url, &text)
}

fn parse_json(source: &str, text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|e| {
        format!(
            "{source} is not JSON ({e}); a description in YAML is converted first, \
             such as with `yq -o json`"
        )
    })
}

/// Drafts a connector from `description`, an OpenAPI 3 document.
pub async fn draft(description: &Value, options: &Options) -> Result<Draft, String> {
    let doc = Doc { root: description };
    let version = description
        .get("openapi")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !version.starts_with('3') {
        return Err(
            "only OpenAPI 3 descriptions are drafted; convert a Swagger 2 one first".into(),
        );
    }
    let info = description.get("info").unwrap_or(&Value::Null);
    let title = info
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("A service")
        .trim()
        .to_string();
    let name = match &options.name {
        Some(n) if valid_name(n) => n.clone(),
        Some(n) => {
            return Err(format!(
                "the name {n:?} is lower-case letters, digits and _"
            ));
        }
        None => snake(&title),
    };
    let base = base_of(description, options)?;
    let host = crate::manifest::base_host(&base)
        .ok_or_else(|| format!("the base {base:?} is not an https address"))?;

    let mut notes = Vec::new();
    let operations = chosen(&doc, &options.only)?;
    let scheme = sign_in_of(&doc, &operations)?;
    let (provider_toml, secret) = provider_file(&name, &title, &scheme)?;
    let scopes = scopes_of(&doc, &operations, &scheme, &mut notes);

    let mut actions = Vec::new();
    let mut used = BTreeSet::new();
    for op in &operations {
        match action_of(&doc, op, &mut used) {
            Ok(a) => actions.push(a),
            Err(why) => notes.push(format!("{} {}: left out, {why}", op.method_word(), op.path)),
        }
    }
    if actions.is_empty() {
        return Err(format!(
            "no operation could be drafted: {}",
            notes.join("; ")
        ));
    }
    let errors = error_pointer(&doc, &operations);
    let header = HeaderParts {
        name: name.clone(),
        title: title.clone(),
        category: options.category.clone(),
        secret,
        scopes,
        host,
        base,
        errors,
        about: info
            .get("version")
            .and_then(Value::as_str)
            .map(|v| format!("{title} {v}"))
            .unwrap_or_else(|| title.clone()),
        source: options.source.clone(),
        licence: licence_of(info),
    };

    // First without recordings, to run each action through the engine and
    // record what it sends and answers.
    let bare = connector_file(&header, &actions, &[]);
    let provider = Provider::parse(&provider_toml)?;
    let manifest = Manifest::parse(&bare)?;
    let mut tests = Vec::new();
    for a in &actions {
        match record(&manifest, &provider, a).await {
            Ok(t) => tests.push(t),
            Err(why) => notes.push(format!("{}: no recording, {why}", a.name)),
        }
    }
    for a in &actions {
        notes.extend(a.notes.iter().map(|n| format!("{}: {n}", a.name)));
    }
    let connector_toml = connector_file(&header, &actions, &tests);

    // The draft is a file like any other: it is checked, and its
    // recordings run, before anyone sees it.
    let manifest = Manifest::parse(&connector_toml)?;
    let problems = manifest.check(&provider);
    if !problems.is_empty() {
        return Err(format!("the draft does not check: {}", problems.join("; ")));
    }
    let failures = recording::run(&manifest, &provider).await;
    if !failures.is_empty() {
        return Err(format!(
            "the draft's recordings fail: {}",
            failures.join("; ")
        ));
    }
    Ok(Draft {
        name,
        provider_toml,
        connector_toml,
        notes,
    })
}

/// The description, with its `$ref`s followed.
pub(crate) struct Doc<'a> {
    pub(crate) root: &'a Value,
}

impl<'a> Doc<'a> {
    /// `v`, or what its `$ref` points to, followed a few times at most.
    pub(crate) fn resolve(&self, v: &'a Value) -> &'a Value {
        let mut v = v;
        for _ in 0..10 {
            let Some(r) = v.get("$ref").and_then(Value::as_str) else {
                return v;
            };
            // Only references inside the document: `#/components/...`.
            match r.strip_prefix('#').and_then(|p| self.root.pointer(p)) {
                Some(found) => v = found,
                None => return &Value::Null,
            }
        }
        v
    }
}

/// One operation of the description.
pub(crate) struct Operation<'a> {
    pub(crate) method: Method,
    pub(crate) path: String,
    pub(crate) op: &'a Value,
    /// Parameters the path item gives every operation under it.
    pub(crate) shared: Vec<&'a Value>,
}

impl Operation<'_> {
    fn method_word(&self) -> &'static str {
        self.method.as_str()
    }

    fn id(&self) -> Option<&str> {
        self.op.get("operationId").and_then(Value::as_str)
    }
}

fn base_of(description: &Value, options: &Options) -> Result<String, String> {
    if let Some(b) = &options.base {
        return Ok(b.trim_end_matches('/').to_string());
    }
    let server = description
        .pointer("/servers/0")
        .ok_or("the description names no server: give its address with --base")?;
    let mut url = server
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    // A server's variables, such as `{region}`, take their defaults.
    if let Some(vars) = server.get("variables").and_then(Value::as_object) {
        for (k, v) in vars {
            if let Some(d) = v.get("default").and_then(Value::as_str) {
                url = url.replace(&format!("{{{k}}}"), d);
            }
        }
    }
    if !url.starts_with("https://") {
        return Err(format!(
            "the description's server {url:?} is not an https address: give it with --base"
        ));
    }
    Ok(url.trim_end_matches('/').to_string())
}

/// Every operation of the description, in its order.
pub(crate) fn operations<'a>(doc: &Doc<'a>) -> Result<Vec<Operation<'a>>, String> {
    let mut all = Vec::new();
    let paths = doc
        .root
        .get("paths")
        .and_then(Value::as_object)
        .ok_or("the description has no paths")?;
    for (path, item) in paths {
        let item = doc.resolve(item);
        let shared: Vec<&Value> = item
            .get("parameters")
            .and_then(Value::as_array)
            .map(|a| a.iter().collect())
            .unwrap_or_default();
        for (word, method) in [
            ("get", Method::Get),
            ("post", Method::Post),
            ("put", Method::Put),
            ("patch", Method::Patch),
            ("delete", Method::Delete),
        ] {
            if let Some(op) = item.get(word) {
                all.push(Operation {
                    method,
                    path: path.clone(),
                    op,
                    shared: shared.clone(),
                });
            }
        }
    }
    Ok(all)
}

/// The operations to draft: those `only` names by id or tag, or all of
/// them when there are few enough.
fn chosen<'a>(doc: &Doc<'a>, only: &[String]) -> Result<Vec<Operation<'a>>, String> {
    let all = operations(doc)?;
    if only.is_empty() {
        if all.len() > MAX_OPERATIONS {
            let mut tags: BTreeMap<String, usize> = BTreeMap::new();
            for o in &all {
                for t in
                    o.op.get("tags")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                {
                    if let Some(t) = t.as_str() {
                        *tags.entry(t.to_string()).or_default() += 1;
                    }
                }
            }
            let listed: Vec<String> = tags.iter().map(|(t, n)| format!("{t} ({n})")).collect();
            return Err(format!(
                "the description has {} operations, more than {MAX_OPERATIONS}: name the ones \
                 wanted with --only, by operation id or tag. Its tags: {}",
                all.len(),
                if listed.is_empty() {
                    "none".into()
                } else {
                    listed.join(", ")
                }
            ));
        }
        return Ok(all);
    }
    let wanted: BTreeSet<String> = only.iter().map(|s| s.to_lowercase()).collect();
    let picked: Vec<Operation> = all
        .into_iter()
        .filter(|o| {
            let by_id = o.id().is_some_and(|id| wanted.contains(&id.to_lowercase()));
            let by_tag =
                o.op.get("tags")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .any(|t| wanted.contains(&t.to_lowercase()));
            by_id || by_tag
        })
        .collect();
    if picked.is_empty() {
        return Err("no operation has an id or tag --only names".into());
    }
    if picked.len() > MAX_OPERATIONS {
        return Err(format!(
            "--only names {} operations, more than {MAX_OPERATIONS}",
            picked.len()
        ));
    }
    Ok(picked)
}

/// How the service is signed in to, as the description's security says.
#[derive(Debug)]
enum Scheme {
    Header {
        header: String,
        prefix: String,
    },
    Query {
        parameter: String,
    },
    Bearer,
    OAuth2 {
        name: String,
        authorize: String,
        token: String,
        scopes: Vec<String>,
    },
}

/// The sign-in the chosen operations use: the first scheme they, or the
/// whole description, ask for that armory sends. A description may offer
/// several, such as a basic sign-in or a bearer token.
fn sign_in_of(doc: &Doc, operations: &[Operation]) -> Result<Scheme, String> {
    let global = doc.root.get("security");
    let mut names: Vec<&String> = operations
        .iter()
        .filter_map(|o| o.op.get("security").or(global))
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(Value::as_object)
        .flat_map(|req| req.keys())
        .collect();
    if let Some(all) = doc
        .root
        .pointer("/components/securitySchemes")
        .and_then(Value::as_object)
    {
        names.extend(all.keys());
    }
    if names.is_empty() {
        return Err("the description names no sign-in; a connector takes one key".into());
    }
    let mut refused = Vec::new();
    for name in names {
        match scheme_of(doc, name) {
            Ok(s) => return Ok(s),
            Err(why) => refused.push(why),
        }
    }
    refused.dedup();
    Err(refused.join("; "))
}

/// The scheme named `name`, when it is one armory sends.
fn scheme_of(doc: &Doc, name: &str) -> Result<Scheme, String> {
    let scheme = doc.resolve(
        doc.root
            .pointer(&format!(
                "/components/securitySchemes/{}",
                pointer_word(name)
            ))
            .ok_or_else(|| format!("the sign-in {name} is not described"))?,
    );
    let field = |k: &str| scheme.get(k).and_then(Value::as_str).unwrap_or_default();
    match (
        field("type"),
        field("in"),
        field("scheme").to_lowercase().as_str(),
    ) {
        ("apiKey", "header", _) => Ok(Scheme::Header {
            header: field("name").to_string(),
            prefix: String::new(),
        }),
        ("apiKey", "query", _) => Ok(Scheme::Query {
            parameter: field("name").to_string(),
        }),
        ("http", _, "bearer") => Ok(Scheme::Bearer),
        ("oauth2", _, _) => {
            let flow = scheme
                .pointer("/flows/authorizationCode")
                .ok_or("its OAuth 2 sign-in has no authorization code flow, the one armory runs")?;
            let f = |k: &str| flow.get(k).and_then(Value::as_str).unwrap_or_default();
            Ok(Scheme::OAuth2 {
                name: name.to_string(),
                authorize: f("authorizationUrl").to_string(),
                token: f("tokenUrl").to_string(),
                scopes: flow
                    .get("scopes")
                    .and_then(Value::as_object)
                    .map(|s| s.keys().cloned().collect())
                    .unwrap_or_default(),
            })
        }
        (t, i, s) => Err(format!(
            "its sign-in ({}) is not one armory sends: a bearer token, a key in a header or \
             the query, or OAuth 2",
            [t, i, s]
                .iter()
                .filter(|w| !w.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" ")
        )),
    }
}

/// The provider file, and the name the connection's key is stored under.
fn provider_file(name: &str, title: &str, scheme: &Scheme) -> Result<(String, String), String> {
    let mut out = format!(
        "# {title}: drafted by `fella connectors draft` from its API description. Check how the\n\
         # key is sent against the service's own pages.\n[provider]\nname = {}\ntitle = {}\n",
        toml_string(name),
        toml_string(title)
    );
    let secret = match scheme {
        Scheme::Header { header, prefix } => {
            out.push_str(&format!(
                "kind = \"api_key\"\nheader = {}\n",
                toml_string(header)
            ));
            if !prefix.is_empty() {
                out.push_str(&format!("prefix = {}\n", toml_string(prefix)));
            }
            format!("{name}_api_key")
        }
        Scheme::Query { parameter } => {
            out.push_str(&format!(
                "kind = \"query_key\"\nparameter = {}\n",
                toml_string(parameter)
            ));
            format!("{name}_api_key")
        }
        Scheme::Bearer => {
            out.push_str("kind = \"bearer\"\n");
            format!("{name}_token")
        }
        Scheme::OAuth2 {
            authorize, token, ..
        } => {
            out.push_str(&format!(
                "kind = \"oauth2\"\nauthorize = {}\ntoken = {}\n",
                toml_string(authorize),
                toml_string(token)
            ));
            format!("{name}_tokens")
        }
    };
    Provider::parse(&out)?;
    Ok((out, secret))
}

/// The scopes the chosen operations ask for: the least their actions need.
fn scopes_of(
    doc: &Doc,
    operations: &[Operation],
    scheme: &Scheme,
    notes: &mut Vec<String>,
) -> Vec<String> {
    let Scheme::OAuth2 { name, scopes, .. } = scheme else {
        return Vec::new();
    };
    let global = doc.root.get("security");
    let mut wanted = BTreeSet::new();
    for o in operations {
        for req in
            o.op.get("security")
                .or(global)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        {
            for s in req
                .get(name)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(s) = s.as_str() {
                    wanted.insert(s.to_string());
                }
            }
        }
    }
    if wanted.is_empty() {
        notes.push(
            "the operations name no scopes, so the draft asks for every scope of the sign-in: \
             keep only those its actions need"
                .into(),
        );
        return scopes.clone();
    }
    wanted.into_iter().collect()
}

/// A drafted action, kept as the values its TOML is written from.
struct DraftAction {
    name: String,
    about: String,
    description: String,
    level: Level,
    public: bool,
    input: Value,
    method: Method,
    path: String,
    query: BTreeMap<String, String>,
    json: Option<Value>,
    paging: Option<(String, String)>,
    items: Option<(String, String)>,
    keep: Vec<String>,
    /// The answer built in place of the service's, for one with no body.
    built: Option<Value>,
    /// An input to record it with, and whether it was made from schemas.
    example_input: Value,
    example_answer: Value,
    /// The status its recording answers with.
    status: u16,
    made_up: bool,
    notes: Vec<String>,
}

fn action_of(doc: &Doc, o: &Operation, used: &mut BTreeSet<String>) -> Result<DraftAction, String> {
    let op = o.op;
    let words = |k: &str| {
        op.get(k)
            .and_then(Value::as_str)
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|s| !s.is_empty())
    };
    let base_name = o
        .id()
        .map(snake)
        .unwrap_or_else(|| snake(&format!("{} {}", o.method_word(), o.path)));
    let name = unique(&base_name, used);
    let summary = words("summary");
    let long = words("description");
    let about = summary
        .clone()
        .or_else(|| long.as_deref().map(first_sentence))
        .unwrap_or_else(|| format!("{} {}", o.method_word(), o.path));
    let description = long.or(summary).unwrap_or_else(|| about.clone());
    let level = match o.method {
        Method::Get => Level::Read,
        Method::Post | Method::Put | Method::Patch => Level::Write,
        Method::Delete => Level::Destructive,
    };
    // An id that starts with its method, as `post_comments` or
    // `PostCustomers`, says nothing by that word.
    let id_words = snake(o.id().unwrap_or_default());
    let id_words = ["get_", "post_", "put_", "patch_", "delete_"]
        .iter()
        .find_map(|m| id_words.strip_prefix(m))
        .unwrap_or(&id_words)
        .to_string();
    let said = format!("{id_words} {about}").to_lowercase();
    let public = level != Level::Read && words_in(&said).any(|w| PUBLIC_WORDS.contains(&w));

    let mut notes = Vec::new();
    let mut properties = Map::new();
    let mut required = Vec::new();
    let mut example_input = Map::new();
    let mut made_up = false;
    let mut query = BTreeMap::new();
    let mut path = o.path.clone();

    // Parameters: the path item's, then the operation's, which win.
    let mut params: Vec<&Value> = o.shared.iter().map(|p| doc.resolve(p)).collect();
    for p in op
        .get("parameters")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let p = doc.resolve(p);
        params.retain(|q| !(q.get("name") == p.get("name") && q.get("in") == p.get("in")));
        params.push(p);
    }
    let success = success_schema(doc, op);
    let paging = success.and_then(|s| paging_of(doc, s, &params));
    for p in &params {
        let pname = p.get("name").and_then(Value::as_str).unwrap_or_default();
        let place = p.get("in").and_then(Value::as_str).unwrap_or_default();
        if place == "header" || place == "cookie" {
            if p.get("required") == Some(&Value::Bool(true)) {
                return Err(format!(
                    "it needs the {place} {pname}, which a connector cannot send"
                ));
            }
            continue;
        }
        if place == "query" && paging.as_ref().is_some_and(|pg| pg.parameter == pname) {
            query.insert(pname.to_string(), "{{page.cursor}}".to_string());
            continue;
        }
        let key = unique(&snake(pname), &mut properties.keys().cloned().collect());
        let mut schema = clean_schema(doc, p.get("schema").unwrap_or(&Value::Null), 0);
        if let (Some(d), Value::Object(s)) =
            (p.get("description").and_then(Value::as_str), &mut schema)
        {
            s.insert("description".into(), json!(squash(d)));
        }
        let is_required = place == "path" || p.get("required") == Some(&Value::Bool(true));
        if is_required {
            required.push(json!(key));
            let (v, made) = example_of_parameter(doc, p);
            made_up |= made;
            example_input.insert(key.clone(), v);
        }
        properties.insert(key.clone(), schema);
        match place {
            "path" => path = path.replace(&format!("{{{pname}}}"), &format!("{{{{input.{key}}}}}")),
            _ => {
                query.insert(pname.to_string(), format!("{{{{input.{key}}}}}"));
            }
        }
    }

    // The JSON body, its first-level fields each an input of the action.
    let mut json_body = None;
    if let Some(body) = op.get("requestBody").map(|b| doc.resolve(b)) {
        let content = body.get("content").and_then(Value::as_object);
        let media = content.and_then(|c| {
            c.iter()
                .find(|(k, _)| k.starts_with("application/json") || k.ends_with("+json"))
                .map(|(_, v)| v)
        });
        let body_required = body.get("required") == Some(&Value::Bool(true));
        let media = match media {
            Some(m) => Some(m),
            // An optional body that is not JSON, as some descriptions list
            // on every operation, is left off a read or a delete: the
            // engine sends JSON alone. A write's body is what it sends, so
            // one that is not JSON leaves the write out.
            None if !body_required && matches!(o.method, Method::Get | Method::Delete) => {
                notes.push("its optional body, not JSON, is not sent".into());
                None
            }
            None => {
                let kinds: Vec<&String> = content.map(|c| c.keys().collect()).unwrap_or_default();
                return Err(format!("its body is not JSON ({kinds:?})"));
            }
        };
        if let Some(media) = media {
            let schema = doc.resolve(media.get("schema").unwrap_or(&Value::Null));
            let (example, made) = match example_in(media) {
                Some(e) => (e, false),
                None => (made_value(doc, schema, 0, true), true),
            };
            let fields = object_properties(doc, schema);
            if fields.is_empty() {
                // A body that is a list or a value is one input, `body`.
                let key = unique("body", &mut properties.keys().cloned().collect());
                properties.insert(key.clone(), clean_schema(doc, schema, 0));
                json_body = Some(json!(format!("{{{{input.{key}}}}}")));
                if body_required {
                    required.push(json!(key));
                    example_input.insert(key, example);
                    made_up |= made;
                }
            } else {
                let needed: BTreeSet<String> = schema_required(doc, schema);
                let mut body = Map::new();
                for (field, fschema) in fields {
                    let key = unique(&snake(&field), &mut properties.keys().cloned().collect());
                    properties.insert(key.clone(), clean_schema(doc, fschema, 0));
                    body.insert(field.clone(), json!(format!("{{{{input.{key}}}}}")));
                    if body_required && needed.contains(&field) {
                        required.push(json!(key));
                    }
                    if let Some(v) = example.get(&field).filter(|v| !v.is_null()) {
                        example_input.insert(key, v.clone());
                    } else if body_required && needed.contains(&field) {
                        example_input.insert(key, made_value(doc, fschema, 0, true));
                        made_up = true;
                    }
                }
                if body_required {
                    made_up |= made;
                }
                json_body = Some(Value::Object(body));
            }
        }
    }
    let mut input =
        json!({ "type": "object", "properties": properties, "additionalProperties": false });
    if !required.is_empty() {
        input["required"] = Value::Array(required);
    }

    // The answer: a list under a name, or the first level of an object.
    let (mut items, mut keep, mut built) = (None, Vec::new(), None);
    // (Each is set once below, by what the answer's schema shows.)
    let (answer, answer_made) = match success_media(doc, op) {
        Some(media) => match example_in(media) {
            Some(e) => (e, false),
            None => (
                made_value(doc, success.unwrap_or(&Value::Null), 0, false),
                true,
            ),
        },
        None => (Value::Null, false),
    };
    made_up |= answer_made && success.is_some();
    match success {
        None => {
            // No body comes back: the action says it was done.
            built = Some(json!({ "done": true }));
        }
        Some(schema) => {
            let schema = doc.resolve(schema);
            if let Some(item) = list_item(doc, schema) {
                items = Some((String::new(), list_name(&name)));
                keep = kept_fields(doc, item);
            } else if let Some((field, item)) = list_field(doc, schema) {
                items = Some((format!("/{}", pointer_word(&field)), snake(&field)));
                keep = kept_fields(doc, item);
            } else {
                keep = kept_fields(doc, schema);
            }
        }
    }
    let paging = match (paging, &items) {
        (Some(pg), Some(_)) => Some((pg.cursor, pg.more)),
        (Some(_), None) => {
            notes.push("it pages, but its answer has no list to gather: one page is read".into());
            None
        }
        (None, _) => None,
    };
    if params
        .iter()
        .any(|p| p.get("name").and_then(Value::as_str) == Some("page"))
    {
        notes.push("it pages by number, which the engine does not follow: one page is read".into());
    }
    if level == Level::Read {
        notes.push(
            "if its answers carry text written by others, such as messages or pages, mark it \
             outside = true"
                .into(),
        );
    }
    if public {
        notes.push("marked public from its words: check it reaches people".into());
    }
    if made_up {
        notes.push("its recording is made from schemas, with no example: it proves less".into());
    }
    Ok(DraftAction {
        name,
        about: truncate(&about, 80),
        description,
        level,
        public,
        input,
        method: o.method,
        path,
        query,
        json: json_body,
        paging,
        items,
        keep,
        built,
        example_input: Value::Object(example_input),
        example_answer: without_nulls(&answer),
        status: success_status(op),
        made_up,
        notes,
    })
}

/// A cursor the description shows: a query parameter that takes it, and
/// where the answer gives the next one and says whether there is more.
pub(crate) struct Paging {
    pub(crate) parameter: String,
    pub(crate) cursor: String,
    pub(crate) more: String,
}

const CURSOR_PARAMETERS: &[&str] = &[
    "cursor",
    "page_token",
    "pageToken",
    "after",
    "next_cursor",
    "nextCursor",
    "start_cursor",
];
const CURSOR_FIELDS: &[&str] = &[
    "next_cursor",
    "nextCursor",
    "next_page_token",
    "nextPageToken",
    "endCursor",
    "cursor",
];
const MORE_FIELDS: &[&str] = &[
    "has_more",
    "hasMore",
    "has_next_page",
    "hasNextPage",
    "more",
];

pub(crate) fn paging_of(doc: &Doc, schema: &Value, params: &[&Value]) -> Option<Paging> {
    let parameter = params.iter().find_map(|p| {
        let n = p.get("name").and_then(Value::as_str)?;
        (p.get("in").and_then(Value::as_str) == Some("query") && CURSOR_PARAMETERS.contains(&n))
            .then(|| n.to_string())
    })?;
    // The cursor and the flag, at the top or one object down, as
    // GraphQL's `pageInfo` keeps them.
    let mut places = vec![(String::new(), doc.resolve(schema))];
    for (field, s) in object_properties(doc, doc.resolve(schema)) {
        places.push((format!("/{}", pointer_word(&field)), doc.resolve(s)));
    }
    for (at, s) in places {
        let fields = object_properties(doc, s);
        let find = |names: &[&str]| {
            names
                .iter()
                .find(|n| fields.iter().any(|(f, _)| f == *n))
                .map(|n| format!("{at}/{n}"))
        };
        if let (Some(cursor), Some(more)) = (find(CURSOR_FIELDS), find(MORE_FIELDS)) {
            return Some(Paging {
                parameter,
                cursor,
                more,
            });
        }
    }
    None
}

/// The schema of the first successful JSON answer.
pub(crate) fn success_schema<'a>(doc: &Doc<'a>, op: &'a Value) -> Option<&'a Value> {
    success_media(doc, op)
        .and_then(|m| m.get("schema"))
        .map(|s| doc.resolve(s))
}

/// The status the service answers a success with: the first 2xx the
/// description lists.
pub(crate) fn success_status(op: &Value) -> u16 {
    op.get("responses")
        .and_then(Value::as_object)
        .and_then(|r| {
            r.keys()
                .find_map(|k| k.parse::<u16>().ok().filter(|c| (200..300).contains(c)))
        })
        .unwrap_or(200)
}

pub(crate) fn success_media<'a>(doc: &Doc<'a>, op: &'a Value) -> Option<&'a Value> {
    let responses = op.get("responses")?.as_object()?;
    let response = ["200", "201", "202", "2XX", "2xx"]
        .iter()
        .find_map(|code| responses.get(*code))
        .map(|r| doc.resolve(r))?;
    let content = response.get("content")?.as_object()?;
    content
        .iter()
        .find(|(k, _)| k.starts_with("application/json") || k.ends_with("+json"))
        .map(|(_, v)| v)
}

/// Where the service says what went wrong, when its error answers show it.
fn error_pointer(doc: &Doc, operations: &[Operation]) -> Option<String> {
    for o in operations {
        let Some(responses) = o.op.get("responses").and_then(Value::as_object) else {
            continue;
        };
        for (code, r) in responses {
            if !(code.starts_with('4') || code.starts_with('5') || code == "default") {
                continue;
            }
            let r = doc.resolve(r);
            let Some(schema) = r
                .get("content")
                .and_then(Value::as_object)
                .and_then(|c| c.values().next())
                .and_then(|m| m.get("schema"))
            else {
                continue;
            };
            let fields = object_properties(doc, doc.resolve(schema));
            let has = |n: &str| {
                fields
                    .iter()
                    .find(|(f, _)| f == n)
                    .map(|(_, s)| doc.resolve(s))
            };
            if has("message").is_some() {
                return Some("/message".into());
            }
            if let Some(e) = has("error") {
                if object_properties(doc, e)
                    .iter()
                    .any(|(f, _)| f == "message")
                {
                    return Some("/error/message".into());
                }
                return Some("/error".into());
            }
            if has("detail").is_some() {
                return Some("/detail".into());
            }
        }
    }
    None
}

/// The item schema when `schema` is a list.
fn list_item<'a>(doc: &Doc<'a>, schema: &'a Value) -> Option<&'a Value> {
    (schema.get("type").and_then(Value::as_str) == Some("array"))
        .then(|| schema.get("items").map(|i| doc.resolve(i)))
        .flatten()
}

/// Names an answer's list goes under when the answer wraps it.
const LIST_FIELDS: &[&str] = &[
    "data", "items", "results", "records", "entries", "values", "list", "nodes",
];

/// Fields that only say where a list stands: its count, its paging.
const META_FIELDS: &[&str] = &[
    "has_more",
    "hasMore",
    "has_next_page",
    "hasNextPage",
    "more",
    "next_cursor",
    "nextCursor",
    "next_page_token",
    "nextPageToken",
    "cursor",
    "pageInfo",
    "page_info",
    "page",
    "per_page",
    "total",
    "total_count",
    "totalCount",
    "count",
    "meta",
    "links",
    "next",
    "previous",
    "object",
    "url",
];

/// The list an answer wraps, such as `data` or `results`, and its items:
/// an object whose one list is under a list's name, or whose other fields
/// only say where the list stands. A thing with a list among its fields,
/// such as a ticket's tags, is not a list.
fn list_field<'a>(doc: &Doc<'a>, schema: &'a Value) -> Option<(String, &'a Value)> {
    let fields = object_properties(doc, schema);
    let lists: Vec<(String, &Value)> = fields
        .iter()
        .filter_map(|(f, s)| list_item(doc, doc.resolve(s)).map(|i| (f.clone(), i)))
        .collect();
    let [(field, item)] = lists.as_slice() else {
        return None;
    };
    let wraps = LIST_FIELDS.contains(&field.as_str())
        || fields
            .iter()
            .all(|(f, _)| f == field || META_FIELDS.contains(&f.as_str()));
    wraps.then(|| (field.clone(), *item))
}

/// The first-level fields kept of an answer, lists cut, so it stays small.
fn kept_fields(doc: &Doc, schema: &Value) -> Vec<String> {
    object_properties(doc, doc.resolve(schema))
        .into_iter()
        .filter(|(_, s)| doc.resolve(s).get("type").and_then(Value::as_str) != Some("array"))
        .map(|(f, _)| format!("/{}", pointer_word(&f)))
        .collect()
}

/// An object schema's properties, `allOf`'s merged, in order.
pub(crate) fn object_properties<'a>(doc: &Doc<'a>, schema: &'a Value) -> Vec<(String, &'a Value)> {
    let schema = doc.resolve(schema);
    let mut out: Vec<(String, &Value)> = Vec::new();
    if let Some(p) = schema.get("properties").and_then(Value::as_object) {
        out.extend(p.iter().map(|(k, v)| (k.clone(), v)));
    }
    for part in schema
        .get("allOf")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for (k, v) in object_properties(doc, part) {
            if !out.iter().any(|(f, _)| *f == k) {
                out.push((k, v));
            }
        }
    }
    out
}

pub(crate) fn schema_required(doc: &Doc, schema: &Value) -> BTreeSet<String> {
    let schema = doc.resolve(schema);
    let mut out: BTreeSet<String> = schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect();
    for part in schema
        .get("allOf")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        out.extend(schema_required(doc, part));
    }
    out
}

/// A schema for an action's input: the part manifests use (type, words,
/// choices, bounds), nested a few levels at most.
fn clean_schema(doc: &Doc, schema: &Value, depth: usize) -> Value {
    let schema = doc.resolve(schema);
    let schema = match schema
        .get("oneOf")
        .or(schema.get("anyOf"))
        .and_then(Value::as_array)
    {
        Some(choices) if schema.get("type").is_none() => {
            choices.first().map(|c| doc.resolve(c)).unwrap_or(schema)
        }
        _ => schema,
    };
    let mut out = Map::new();
    let kind = schema.get("type").and_then(|t| match t {
        // OpenAPI 3.1 writes a nullable type as a list.
        Value::Array(a) => a.iter().find(|t| t.as_str() != Some("null")).cloned(),
        other => Some(other.clone()),
    });
    if let Some(k) = kind {
        out.insert("type".into(), k);
    } else if !object_properties(doc, schema).is_empty() {
        out.insert("type".into(), json!("object"));
    }
    for k in [
        "enum",
        "minimum",
        "maximum",
        "minLength",
        "maxLength",
        "format",
        "default",
    ] {
        if let Some(v) = schema.get(k).filter(|v| !v.is_null()) {
            out.insert(k.into(), without_nulls(v));
        }
    }
    if let Some(d) = schema.get("description").and_then(Value::as_str) {
        out.insert("description".into(), json!(squash(d)));
    }
    if depth < SCHEMA_DEPTH {
        if let Some(items) = schema.get("items") {
            out.insert("items".into(), clean_schema(doc, items, depth + 1));
        }
        let props = object_properties(doc, schema);
        if !props.is_empty() {
            let inner: Map<String, Value> = props
                .into_iter()
                .map(|(k, v)| (k, clean_schema(doc, v, depth + 1)))
                .collect();
            out.insert("properties".into(), Value::Object(inner));
        }
    }
    Value::Object(out)
}

/// A media type's own example, or its first named one.
pub(crate) fn example_in(media: &Value) -> Option<Value> {
    if let Some(e) = media.get("example") {
        return Some(without_nulls(e));
    }
    if let Some(e) = media.pointer("/schema/example") {
        return Some(without_nulls(e));
    }
    media
        .get("examples")
        .and_then(Value::as_object)
        .and_then(|e| e.values().next())
        .and_then(|e| e.get("value"))
        .map(without_nulls)
}

/// A parameter's example, or one made from its schema.
fn example_of_parameter(doc: &Doc, p: &Value) -> (Value, bool) {
    if let Some(e) = p.get("example").filter(|e| !e.is_null()) {
        return (e.clone(), false);
    }
    let schema = doc.resolve(p.get("schema").unwrap_or(&Value::Null));
    if let Some(e) = schema.get("example").filter(|e| !e.is_null()) {
        return (e.clone(), false);
    }
    (made_value(doc, schema, 0, true), true)
}

/// A value made from a schema, for a recording with no example: the
/// schema's own example, default or first choice when it has one.
pub(crate) fn made_value(doc: &Doc, schema: &Value, depth: usize, only_required: bool) -> Value {
    let schema = doc.resolve(schema);
    for k in ["example", "default", "const"] {
        if let Some(v) = schema.get(k).filter(|v| !v.is_null()) {
            return without_nulls(v);
        }
    }
    if let Some(first) = schema
        .get("enum")
        .and_then(Value::as_array)
        .and_then(|e| e.first())
    {
        return first.clone();
    }
    if let Some(choice) = schema
        .get("oneOf")
        .or(schema.get("anyOf"))
        .and_then(Value::as_array)
        .and_then(|c| c.first())
    {
        return made_value(doc, choice, depth, only_required);
    }
    let kind = match schema.get("type") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .find(|t| *t != "null")
            .unwrap_or("string"),
        Some(Value::String(s)) => s.as_str(),
        _ if !object_properties(doc, schema).is_empty() => "object",
        _ => "string",
    };
    match kind {
        "integer" => json!(1),
        "number" => json!(1.5),
        "boolean" => json!(true),
        "array" if depth < SCHEMA_DEPTH => {
            let item = schema.get("items").unwrap_or(&Value::Null);
            json!([made_value(doc, item, depth + 1, only_required)])
        }
        "array" => json!([]),
        "object" => {
            let needed = schema_required(doc, schema);
            let mut out = Map::new();
            if depth < SCHEMA_DEPTH {
                for (k, v) in object_properties(doc, schema) {
                    if !only_required || needed.contains(&k) {
                        out.insert(k, made_value(doc, v, depth + 1, only_required));
                    }
                }
            }
            Value::Object(out)
        }
        _ => json!(match schema.get("format").and_then(Value::as_str) {
            Some("date-time") => "2026-01-01T09:00:00Z",
            Some("date") => "2026-01-01",
            Some("email") => "someone@example.com",
            Some("uri" | "url") => "https://example.com/",
            Some("uuid") => "00000000-0000-4000-8000-000000000001",
            _ => "text",
        }),
    }
}

/// A transport that records the one request it is sent and answers it with
/// the description's example, for every page.
struct Capture {
    answer: Value,
    status: u16,
    /// Shared with `record`, which reads it once the engine is done: the
    /// engine owns its transport.
    sent: Arc<Mutex<Option<Sent>>>,
}

/// A request as sent: its method, address and JSON body.
type Sent = (Method, String, Option<Value>);

impl Transport for Capture {
    async fn send(&self, call: Call<'_>) -> Result<Reply, String> {
        let mut sent = self.sent.lock().expect("the capture's request");
        if sent.is_some() {
            return Err("a recording is one request".into());
        }
        *sent = Some((call.method, call.url.to_string(), call.json));
        Ok(Reply {
            status: self.status,
            body: self.answer.clone(),
            bytes: None,
        })
    }
}

/// A recorded test of `a`: what the engine sends for its example input,
/// and what it answers from the example answer.
async fn record(m: &Manifest, provider: &Provider, a: &DraftAction) -> Result<String, String> {
    let mut answer = a.example_answer.clone();
    // A recording is one page: the example says there are no more.
    if let Some((_, more)) = &a.paging
        && let Some(flag) = answer.pointer_mut(more)
    {
        *flag = Value::Bool(false);
    }
    let sent = Arc::new(Mutex::new(None));
    let engine = Engine::new(Capture {
        answer: answer.clone(),
        status: a.status,
        sent: Arc::clone(&sent),
    });
    let done = engine
        .perform(
            m,
            provider,
            &a.name,
            &a.example_input,
            &Map::new(),
            "recorded-key",
        )
        .await?;
    let (method, url, json) = sent
        .lock()
        .expect("the capture's request")
        .clone()
        .ok_or("nothing was sent")?;
    let mut t = format!("[[test]]\naction = {}\n", toml_string(&a.name));
    if a.made_up {
        t.push_str("made_up = true\n");
    }
    t.push_str(&format!("input = {}\n", toml_inline(&a.example_input)));
    t.push_str(&format!(
        "[[test.exchange]]\nmethod = \"{}\"\nurl = {}\n",
        method.as_str(),
        toml_string(&url)
    ));
    if let Some(j) = json {
        t.push_str(&format!("json = {}\n", toml_inline(&without_nulls(&j))));
    }
    t.push_str(&format!("status = {}\n", a.status));
    if !answer.is_null() {
        t.push_str(&format!("answer = {}\n", toml_inline(&answer)));
    }
    t.push_str(&format!(
        "[test.expect]\n{}",
        toml_table_body(&without_nulls(&done))?
    ));
    Ok(t)
}

/// What the connector file's `[connector]` table says.
struct HeaderParts {
    name: String,
    title: String,
    category: Option<String>,
    secret: String,
    scopes: Vec<String>,
    host: String,
    base: String,
    errors: Option<String>,
    about: String,
    /// Where the description came from.
    source: Option<String>,
    /// The description's licence, when it gives one: its name and address.
    licence: Option<String>,
}

/// `text` on one line, for a comment: a line break would end the comment.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The licence `info` gives the description, as one line: its name, then
/// its address when it has one.
fn licence_of(info: &Value) -> Option<String> {
    let licence = info.get("license")?;
    let name = licence.get("name").and_then(Value::as_str)?;
    Some(match licence.get("url").and_then(Value::as_str) {
        Some(url) => format!("{name}, {url}"),
        None => name.to_string(),
    })
}

fn connector_file(h: &HeaderParts, actions: &[DraftAction], tests: &[String]) -> String {
    let mut out = format!(
        "# {}: drafted by `fella connectors draft` from its API description ({}).\n\
         # Before it joins the catalogue, a person checks each action's level,\n\
         # marks reads of strangers' text `outside`, rewrites the words, keeps\n\
         # only the actions wanted, and sets the limits from the service's own.\n{}{}\n\
         [connector]\nname = {}\ntitle = {}\n",
        h.title,
        h.about,
        h.source
            .as_ref()
            .map(|s| format!("# The description: {}\n", one_line(s)))
            .unwrap_or_default(),
        h.licence
            .as_ref()
            .map(|l| format!("# Its licence: {}\n", one_line(l)))
            .unwrap_or_default(),
        toml_string(&h.name),
        toml_string(&h.title)
    );
    if let Some(c) = &h.category {
        out.push_str(&format!("category = {}\n", toml_string(c)));
    }
    out.push_str(&format!(
        "provider = {}\nsecrets = [{}]\n",
        toml_string(&h.name),
        toml_string(&h.secret)
    ));
    if !h.scopes.is_empty() {
        let s: Vec<String> = h.scopes.iter().map(|s| toml_string(s)).collect();
        out.push_str(&format!("scopes = [{}]\n", s.join(", ")));
    }
    out.push_str(&format!(
        "hosts = [{}]\nbase = {}\n\
         # Another address instead, such as a stand-in for tests; only a person\n\
         # may set it, as it receives the key.\nbase_setting = \"api\"\n\
         # A guess: set them from the service's documented limits.\n\
         limits = {{ per_minute = 60, per_day = 5000 }}\n",
        toml_string(&h.host),
        toml_string(&h.base)
    ));
    if let Some(p) = &h.errors {
        out.push_str(&format!(
            "\n[connector.errors]\nmessage = {}\n",
            toml_string(p)
        ));
    }
    out.push_str(&format!(
        "\n[[setting]]\nname = \"api\"\ndescription = \"The API's address: the service's, or a stand-in for tests.\"\n\
         default = {}\nsends_key = true\n",
        toml_string(&h.base)
    ));
    for a in actions {
        out.push('\n');
        out.push_str(&action_toml(a));
    }
    if !tests.is_empty() {
        out.push_str("\n# Recordings: what the engine must send, and what each action answers.\n");
        for t in tests {
            out.push('\n');
            out.push_str(t);
        }
    }
    out
}

fn action_toml(a: &DraftAction) -> String {
    let level = match a.level {
        Level::Read => "read",
        Level::Write => "write",
        Level::Destructive => "destructive",
    };
    let mut out = format!(
        "[[action]]\nname = {}\nabout = {}\ndescription = {}\nlevel = \"{level}\"\n",
        toml_string(&a.name),
        toml_string(&a.about),
        toml_string(&a.description)
    );
    if a.public {
        out.push_str("public = true\n");
    }
    out.push_str(&format!("input = {}\n", toml_inline(&a.input)));
    out.push_str(&format!(
        "\n[action.request]\nmethod = \"{}\"\npath = {}\n",
        a.method.as_str(),
        toml_string(&a.path)
    ));
    if !a.query.is_empty() {
        let q: Vec<String> = a
            .query
            .iter()
            .map(|(k, v)| format!("{} = {}", toml_key(k), toml_string(v)))
            .collect();
        out.push_str(&format!("query = {{ {} }}\n", q.join(", ")));
    }
    if let Some(j) = &a.json {
        out.push_str(&format!("json = {}\n", toml_inline(j)));
    }
    if let Some((cursor, more)) = &a.paging {
        out.push_str(&format!(
            "\n[action.paging]\ncursor = {}\nmore = {}\nmax_pages = {DRAFT_MAX_PAGES}\n",
            toml_string(cursor),
            toml_string(more)
        ));
    }
    let mut answer = String::new();
    if let Some((items, list_as)) = &a.items {
        answer.push_str(&format!(
            "items = {}\nas = {}\n",
            toml_string(items),
            toml_string(list_as)
        ));
    }
    if !a.keep.is_empty() {
        let k: Vec<String> = a.keep.iter().map(|p| toml_string(p)).collect();
        answer.push_str(&format!("keep = [{}]\n", k.join(", ")));
    }
    if let Some(b) = &a.built {
        answer.push_str(&format!("json = {}\n", toml_inline(b)));
    }
    if !answer.is_empty() {
        out.push_str("\n[action.answer]\n");
        out.push_str(&answer);
    }
    out
}

// TOML, written by hand so the file reads as the catalogue's do: tables
// in order, inline tables for schemas and recordings.

fn toml_string(s: &str) -> String {
    // A JSON string is a valid TOML basic string: the same quotes and
    // escapes, `\uXXXX` included.
    Value::String(s.to_string()).to_string()
}

fn toml_key(k: &str) -> String {
    let bare = !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare { k.to_string() } else { toml_string(k) }
}

/// A JSON value as an inline TOML value. TOML has no null, so nulls are
/// left out before this is called.
fn toml_inline(v: &Value) -> String {
    match v {
        Value::Null => "\"\"".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => toml_string(s),
        Value::Array(a) => {
            let parts: Vec<String> = a.iter().map(toml_inline).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Object(o) if o.is_empty() => "{}".into(),
        Value::Object(o) => {
            // `type` first, then the rest in order: a schema reads as what
            // it is, then its parts.
            let first = o.get_key_value("type").into_iter();
            let rest = o.iter().filter(|(k, _)| *k != "type");
            let parts: Vec<String> = first
                .chain(rest)
                .map(|(k, v)| format!("{} = {}", toml_key(k), toml_inline(v)))
                .collect();
            format!("{{ {} }}", parts.join(", "))
        }
    }
}

/// A JSON object as the body of a TOML table, one key a line.
fn toml_table_body(v: &Value) -> Result<String, String> {
    let Value::Object(o) = v else {
        return Err(format!("the answer {v} is not an object"));
    };
    Ok(o.iter()
        .map(|(k, v)| format!("{} = {}\n", toml_key(k), toml_inline(v)))
        .collect())
}

/// `v` with every null left out: TOML cannot write one, and an absent
/// field means the same to the engine.
pub(crate) fn without_nulls(v: &Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(
            a.iter()
                .filter(|x| !x.is_null())
                .map(without_nulls)
                .collect(),
        ),
        Value::Object(o) => Value::Object(
            o.iter()
                .filter(|(_, x)| !x.is_null())
                .map(|(k, x)| (k.clone(), without_nulls(x)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// A name in lower case with `_`: `createIssue` and `create-issue` are
/// `create_issue`.
pub fn snake(text: &str) -> String {
    let mut out = String::new();
    let mut last_lower = false;
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            if c.is_ascii_uppercase() && last_lower && !out.ends_with('_') {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
            last_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        } else {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            last_lower = false;
        }
    }
    let out = out.trim_matches('_').to_string();
    match out.chars().next() {
        Some(c) if c.is_ascii_lowercase() => out,
        Some(_) => format!("x_{out}"),
        None => "service".into(),
    }
}

/// `name`, or `name_2` and on when it is taken.
fn unique(name: &str, used: &mut BTreeSet<String>) -> String {
    let mut candidate = name.to_string();
    let mut n = 2;
    while used.contains(&candidate) {
        candidate = format!("{name}_{n}");
        n += 1;
    }
    used.insert(candidate.clone());
    candidate
}

/// A list's name from its action's: `list_tickets` answers `tickets`.
fn list_name(action: &str) -> String {
    action
        .rsplit('_')
        .next()
        .filter(|w| valid_name(w))
        .unwrap_or("items")
        .to_string()
}

fn words_in(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
}

fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn first_sentence(text: &str) -> String {
    text.split_once(". ")
        .map(|(s, _)| s.to_string())
        .unwrap_or_else(|| text.trim_end_matches('.').to_string())
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

/// A JSON pointer's word for a field: `~` and `/` escaped.
fn pointer_word(field: &str) -> String {
    field.replace('~', "~0").replace('/', "~1")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that answers every request with a chunked body (no
    /// length), sending it forever when `endless`, else stalling.
    async fn slow_server(endless: bool) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/d.json", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut request = [0u8; 1024];
                    let _ = socket.read(&mut request).await;
                    let head = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
                    if socket.write_all(head.as_bytes()).await.is_err() {
                        return;
                    }
                    let chunk = format!("100000\r\n{}\r\n", " ".repeat(0x100000));
                    while endless && socket.write_all(chunk.as_bytes()).await.is_ok() {}
                    // Otherwise hold the connection open and say nothing.
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                });
            }
        });
        url
    }

    #[tokio::test]
    async fn an_answer_without_a_length_is_cut_at_the_limit() {
        let url = slow_server(true).await;
        let client = client(std::time::Duration::from_secs(30)).unwrap();
        let e = fetch_json_with(&client, &url).await.unwrap_err();
        assert!(e.contains("more than"), "{e}");
    }

    #[tokio::test]
    async fn an_answer_that_stalls_is_given_up_on() {
        let url = slow_server(false).await;
        let client = client(std::time::Duration::from_millis(300)).unwrap();
        let e = fetch_json_with(&client, &url).await.unwrap_err();
        assert!(e.contains(&url), "{e}");
    }

    #[test]
    fn names_are_snake_case() {
        assert_eq!(snake("createIssue"), "create_issue");
        assert_eq!(snake("Create an issue!"), "create_an_issue");
        assert_eq!(snake("GET /tickets/{id}"), "get_tickets_id");
        assert_eq!(snake("Desk API"), "desk_api");
        assert_eq!(snake("3d"), "x_3d");
    }

    #[test]
    fn toml_values_parse_back() {
        let v = json!({ "a b": "x\"y\n", "n": 1, "list": [true, { "k": 1.5 }] });
        let text = format!("v = {}\n", toml_inline(&v));
        let back: toml::Value = toml::from_str(&text).expect("valid TOML");
        let back = serde_json::to_value(back).expect("as JSON");
        assert_eq!(back["v"], v);
    }

    #[test]
    fn nulls_are_left_out() {
        let v = json!({ "a": null, "b": [1, null], "c": { "d": null } });
        assert_eq!(without_nulls(&v), json!({ "b": [1], "c": {} }));
    }
}
