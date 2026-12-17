//! A stand-in for a service (control-plane RFC 0059, section 2): a local
//! server that answers each operation of the service's API description
//! with its example, or with an answer made from its schema. It accepts any
//! key and checks only the request's shape: the path, the method, the
//! required inputs and their types. A connection reaches it through its
//! connector's `base_setting`, which only a person sets, so a connector
//! can be tried end to end with no account at the service.
//!
//! It is for trying and for tests, on this machine. It is never a
//! connector and never runs in a project's broker.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::draft::{
    Doc, example_in, made_value, object_properties, operations, paging_of, schema_required,
    success_media, success_schema, success_status,
};

/// The most bytes of a request's line and headers, and of its body.
const MAX_HEAD_BYTES: usize = 64 << 10;
const MAX_BODY_BYTES: usize = 4 << 20;

/// The operations of one API description, ready to answer.
pub struct StandIn {
    routes: Vec<Route>,
}

/// One operation: where it is, what it needs, and what it answers.
struct Route {
    method: &'static str,
    path: String,
    segments: Vec<Segment>,
    /// The path's parameters, each with its type when the schema gives one.
    path_types: BTreeMap<String, Option<String>>,
    query: Vec<Parameter>,
    body: Option<Body>,
    status: u16,
    /// No answer for a success that has no JSON body, such as a 204.
    answer: Option<Value>,
}

/// A part of a path: a word that must match, or a parameter that takes any.
enum Segment {
    Word(String),
    Parameter(String),
}

struct Parameter {
    name: String,
    required: bool,
    kind: Option<String>,
}

/// A JSON body's first level: the fields it must have, and each field's type.
struct Body {
    required: bool,
    needed: BTreeSet<String>,
    kinds: BTreeMap<String, Option<String>>,
}

/// What the stand-in answers one request with.
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub body: Option<Value>,
}

impl StandIn {
    /// Reads every operation of `description`, an OpenAPI 3 description.
    pub fn new(description: &Value) -> Result<StandIn, String> {
        let doc = Doc { root: description };
        if description.get("openapi").is_none() {
            return Err("the description is not OpenAPI 3".into());
        }
        let mut routes = Vec::new();
        for o in operations(&doc)? {
            let params: Vec<&Value> = o
                .shared
                .iter()
                .copied()
                .chain(
                    o.op.get("parameters")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten(),
                )
                .map(|p| doc.resolve(p))
                .collect();
            let of = |place: &'static str| {
                params
                    .iter()
                    .copied()
                    .filter(move |p| field(p, "in") == place)
            };
            let path_types = of("path")
                .map(|p| (field(p, "name").to_string(), kind_of(&doc, p.get("schema"))))
                .collect();
            let query = of("query")
                .map(|p| Parameter {
                    name: field(p, "name").to_string(),
                    required: p.get("required") == Some(&Value::Bool(true)),
                    kind: kind_of(&doc, p.get("schema")),
                })
                .collect();
            let answer = success_media(&doc, o.op).map(|media| {
                let schema = success_schema(&doc, o.op).unwrap_or(&Value::Null);
                let mut answer =
                    example_in(media).unwrap_or_else(|| made_value(&doc, schema, 0, false));
                // One page: an answer that says there is more would have a
                // connector follow it to its last page, the same each time.
                if let Some(paging) = paging_of(&doc, schema, &params)
                    && let Some(more) = answer.pointer_mut(&paging.more)
                {
                    *more = json!(false);
                }
                answer
            });
            routes.push(Route {
                method: o.method.as_str(),
                segments: segments_of(&o.path),
                path: o.path.clone(),
                path_types,
                query,
                body: body_of(&doc, o.op),
                status: success_status(o.op),
                answer,
            });
        }
        if routes.is_empty() {
            return Err("the description has no operations".into());
        }
        Ok(StandIn { routes })
    }

    /// Each operation, as `GET /tickets/{ticketId}`.
    pub fn routes(&self) -> Vec<String> {
        self.routes
            .iter()
            .map(|r| format!("{} {}", r.method, r.path))
            .collect()
    }

    /// The answer to a request for `target` (its path and query) with
    /// `body`, the request's bytes.
    pub fn answer(&self, method: &str, target: &str, body: &[u8]) -> Answer {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let words: Vec<String> = path
            .split('/')
            .filter(|w| !w.is_empty())
            .map(decode)
            .collect();
        // Of the operations whose path fits, the one with the fewest
        // parameters: `/tickets/open` before `/tickets/{id}`.
        let mut fitting: Vec<&Route> = self.routes.iter().filter(|r| r.fits(&words)).collect();
        fitting.sort_by_key(|r| r.parameters());
        let Some(route) = fitting.iter().find(|r| r.method == method) else {
            return match fitting.first() {
                None => error(404, format!("no operation answers {path}")),
                Some(_) => {
                    let allowed: Vec<&str> = fitting.iter().map(|r| r.method).collect();
                    error(
                        405,
                        format!("{path} answers {}, not {method}", allowed.join(", ")),
                    )
                }
            };
        };
        match route.check(&words, query, body) {
            Ok(()) => Answer {
                status: route.status,
                body: route.answer.clone(),
            },
            Err(why) => error(400, why),
        }
    }
}

impl Route {
    fn fits(&self, words: &[String]) -> bool {
        self.segments.len() == words.len()
            && self.segments.iter().zip(words).all(|(s, w)| match s {
                Segment::Word(word) => word == w,
                Segment::Parameter(_) => true,
            })
    }

    fn parameters(&self) -> usize {
        self.segments
            .iter()
            .filter(|s| matches!(s, Segment::Parameter(_)))
            .count()
    }

    /// The request's shape: path and query values of the right type, the
    /// required ones there, and a JSON body with its required fields.
    fn check(&self, words: &[String], query: &str, body: &[u8]) -> Result<(), String> {
        for (segment, word) in self.segments.iter().zip(words) {
            if let Segment::Parameter(name) = segment {
                let kind = self.path_types.get(name).cloned().flatten();
                text_fits(name, word, kind.as_deref())?;
            }
        }
        let given: BTreeMap<String, String> = query
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                (decode(&k.replace('+', " ")), decode(&v.replace('+', " ")))
            })
            .collect();
        for p in &self.query {
            match given.get(&p.name) {
                Some(v) => text_fits(&p.name, v, p.kind.as_deref())?,
                None if p.required => {
                    return Err(format!("the query parameter {} is required", p.name));
                }
                None => {}
            }
        }
        let Some(shape) = &self.body else {
            return Ok(());
        };
        if body.iter().all(u8::is_ascii_whitespace) {
            return match shape.required {
                true => Err("a JSON body is required".into()),
                false => Ok(()),
            };
        }
        let value: Value =
            serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
        let Some(fields) = value.as_object() else {
            return match shape.kinds.is_empty() {
                true => Ok(()),
                false => Err("the body is not a JSON object".into()),
            };
        };
        for name in &shape.needed {
            if !fields.contains_key(name) {
                return Err(format!("the body's field {name} is required"));
            }
        }
        for (name, v) in fields {
            if let Some(Some(kind)) = shape.kinds.get(name) {
                json_fits(name, v, kind)?;
            }
        }
        Ok(())
    }
}

fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

/// A schema's type, its one type when OpenAPI 3.1 lists it with `null`.
fn kind_of(doc: &Doc, schema: Option<&Value>) -> Option<String> {
    let schema = doc.resolve(schema?);
    match schema.get("type")? {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) => a
            .iter()
            .filter_map(Value::as_str)
            .find(|t| *t != "null")
            .map(String::from),
        _ => None,
    }
}

fn segments_of(path: &str) -> Vec<Segment> {
    path.split('/')
        .filter(|w| !w.is_empty())
        .map(
            |w| match w.strip_prefix('{').and_then(|w| w.strip_suffix('}')) {
                Some(name) => Segment::Parameter(name.to_string()),
                None => Segment::Word(w.to_string()),
            },
        )
        .collect()
}

fn body_of(doc: &Doc, op: &Value) -> Option<Body> {
    let body = doc.resolve(op.get("requestBody")?);
    let content = body.get("content")?.as_object()?;
    let (_, media) = content
        .iter()
        .find(|(k, _)| k.starts_with("application/json") || k.ends_with("+json"))?;
    let schema = doc.resolve(media.get("schema").unwrap_or(&Value::Null));
    Some(Body {
        required: body.get("required") == Some(&Value::Bool(true)),
        needed: schema_required(doc, schema),
        kinds: object_properties(doc, schema)
            .into_iter()
            .map(|(k, s)| (k, kind_of(doc, Some(s))))
            .collect(),
    })
}

/// A path or query value, which is text, read as its schema's type.
fn text_fits(name: &str, text: &str, kind: Option<&str>) -> Result<(), String> {
    let fits = match kind {
        Some("integer") => text.parse::<i64>().is_ok(),
        Some("number") => text.parse::<f64>().is_ok(),
        Some("boolean") => text == "true" || text == "false",
        _ => true,
    };
    match fits {
        true => Ok(()),
        false => Err(format!(
            "{name} is {text:?}, which is not {}",
            a_kind(kind.unwrap_or("value"))
        )),
    }
}

/// A body field's JSON value against its schema's type. `null` is let
/// through: many descriptions leave out that a field may be null.
fn json_fits(name: &str, v: &Value, kind: &str) -> Result<(), String> {
    let fits = match kind {
        "string" => v.is_string(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        _ => true,
    };
    match fits || v.is_null() {
        true => Ok(()),
        false => Err(format!("the body's field {name} is not {}", a_kind(kind))),
    }
}

/// A type's name with its article: `an integer`, `a string`.
fn a_kind(kind: &str) -> String {
    match kind.starts_with(['a', 'e', 'i', 'o', 'u']) {
        true => format!("an {kind}"),
        false => format!("a {kind}"),
    }
}

/// An error answer, with its words where services most often put them:
/// `message` and `error.message`.
fn error(status: u16, message: String) -> Answer {
    Answer {
        status,
        body: Some(json!({ "message": message, "error": { "message": message } })),
    }
}

/// Text with its `%XX` escapes read back to bytes, as a path or query
/// value arrives encoded.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Answers every request `listener` accepts, until the task is dropped.
/// Each connection carries one request, then closes.
pub async fn serve(stand_in: Arc<StandIn>, listener: TcpListener) -> std::io::Result<()> {
    loop {
        let (stream, _) = listener.accept().await?;
        let stand_in = Arc::clone(&stand_in);
        // Each connection on a task of its own, so a slow one holds up no
        // other. A connection that fails is dropped; the next is served.
        tokio::spawn(async move {
            let _ = one_request(&stand_in, stream).await;
        });
    }
}

/// Reads one HTTP/1.1 request and writes its answer. Only what a
/// connector's requests use is read: the request line, `Content-Length`
/// and the body.
async fn one_request(stand_in: &StandIn, mut stream: TcpStream) -> std::io::Result<()> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if buffer.len() > MAX_HEAD_BYTES {
            return write_answer(&mut stream, &error(431, "the headers are too long".into())).await;
        }
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, target) = (
        first.next().unwrap_or_default(),
        first.next().unwrap_or("/"),
    );
    let mut length = 0;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        match name.trim().to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().unwrap_or(0),
            "transfer-encoding" => {
                let answer = error(411, "send the body with a Content-Length".into());
                return write_answer(&mut stream, &answer).await;
            }
            _ => {}
        }
    }
    if length > MAX_BODY_BYTES {
        return write_answer(&mut stream, &error(413, "the body is too long".into())).await;
    }
    let mut body = buffer[head_end..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(length);
    let answer = stand_in.answer(method, target, &body);
    write_answer(&mut stream, &answer).await
}

async fn write_answer(stream: &mut TcpStream, answer: &Answer) -> std::io::Result<()> {
    let body = answer
        .body
        .as_ref()
        .map(|b| b.to_string())
        .unwrap_or_default();
    let kind = match answer.body {
        Some(_) => "Content-Type: application/json\r\n",
        None => "",
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\n{kind}Content-Length: {}\r\nConnection: close\r\n\r\n",
        answer.status,
        reason(answer.status),
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.shutdown().await
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Content Too Large",
        431 => "Request Header Fields Too Large",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_are_read() {
        assert_eq!(decode("a%20b%2Fc"), "a b/c");
        assert_eq!(decode("100%"), "100%");
    }

    #[test]
    fn a_word_is_matched_before_a_parameter() {
        let d = json!({
            "openapi": "3.0.0",
            "paths": {
                "/tickets/{id}": { "get": { "responses": { "200": { "description": "one",
                    "content": { "application/json": { "example": { "id": "t1" } } } } } } },
                "/tickets/open": { "get": { "responses": { "200": { "description": "open",
                    "content": { "application/json": { "example": [] } } } } } }
            }
        });
        let s = StandIn::new(&d).expect("a stand-in");
        assert_eq!(s.answer("GET", "/tickets/open", b"").body, Some(json!([])));
        assert_eq!(
            s.answer("GET", "/tickets/t9", b"").body,
            Some(json!({ "id": "t1" }))
        );
    }
}
