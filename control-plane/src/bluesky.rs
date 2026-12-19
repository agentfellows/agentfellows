//! Bluesky, an outside service agents act on. A small
//! client for the three calls the tools need: sign in, search posts, and
//! create a post. It signs in for every call, so no session token outlives
//! the call that used it.
//!
//! The app password is a `Secret` and is used only to sign in. Errors are
//! reduced to the HTTP status and Bluesky's error code, and any text that
//! goes back has the password replaced by `[hidden]`.
//!
//! Signing in for every call spends Bluesky's strictest limit: an account
//! may sign in 30 times in five minutes and 300 times a day. A `Limiter`
//! keeps the project well below that and spaces calls apart. How often one
//! run may search is a guardrail, not this client's business.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_coffer::Secret;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The default server, Bluesky's own.
pub const DEFAULT_PDS: &str = "https://bsky.social";

/// Sign-ins allowed in five minutes, and in a day: below Bluesky's 30 and
/// 300, leaving room for the owner's own use of the account.
pub const SIGN_INS_PER_5_MIN: usize = 20;
pub const SIGN_INS_PER_DAY: usize = 200;

/// The least time between two calls to Bluesky.
pub const SPACING: Duration = Duration::from_secs(2);

const FIVE_MINUTES: Duration = Duration::from_secs(5 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The account the tools use: a handle and the server it lives on, and the
/// limiter every use of it goes through. The app password is not here: it
/// is read through agent-coffer at each use.
#[derive(Clone, Debug)]
pub struct Account {
    pub handle: String,
    pub pds: String,
    /// Shared by every clone, so the whole process counts as one.
    pub limiter: Arc<Limiter>,
}

/// Counts the project's sign-ins. It lives in the
/// control plane's memory: a restart forgets it, and then Bluesky's own
/// "too many requests" is the guard, reported as such.
#[derive(Debug, Default)]
pub struct Limiter {
    state: Mutex<Counts>,
}

#[derive(Debug, Default)]
struct Counts {
    /// When each sign-in of the last day was made, or is booked for.
    sign_ins: VecDeque<Instant>,
}

impl Limiter {
    /// Books a sign-in at `now`. Returns how long to wait before making it,
    /// to keep calls `SPACING` apart, or why it may not be made.
    pub fn book_sign_in(&self, now: Instant) -> Result<Duration, String> {
        let mut c = self.state.lock().unwrap();
        while c
            .sign_ins
            .front()
            .is_some_and(|t| now.duration_since(*t) >= DAY)
        {
            c.sign_ins.pop_front();
        }
        if c.sign_ins.len() >= SIGN_INS_PER_DAY {
            let free = c.sign_ins[0] + DAY;
            return Err(format!(
                "the project has used its {SIGN_INS_PER_DAY} Bluesky calls for today; try again in {}",
                minutes(free.saturating_duration_since(now))
            ));
        }
        let recent: Vec<Instant> = c
            .sign_ins
            .iter()
            .copied()
            .filter(|t| now.saturating_duration_since(*t) < FIVE_MINUTES)
            .collect();
        if recent.len() >= SIGN_INS_PER_5_MIN {
            let free = recent[recent.len() - SIGN_INS_PER_5_MIN] + FIVE_MINUTES;
            return Err(format!(
                "Bluesky is being called too often; try again in {}",
                minutes(free.saturating_duration_since(now))
            ));
        }
        // The next free slot: now, or SPACING after the last one booked.
        let at = match c.sign_ins.back() {
            Some(last) if *last + SPACING > now => *last + SPACING,
            _ => now,
        };
        c.sign_ins.push_back(at);
        Ok(at.saturating_duration_since(now))
    }
}

/// A wait in whole minutes, at least one.
fn minutes(d: Duration) -> String {
    let m = d.as_secs().div_ceil(60).max(1);
    if m == 1 {
        "1 minute".into()
    } else {
        format!("{m} minutes")
    }
}

/// One post a search found. `uri` and `cid` identify it to Bluesky, so a
/// post can quote it.
#[derive(Debug, Serialize, PartialEq)]
pub struct Found {
    pub author: String,
    pub text: String,
    pub created_at: String,
    pub likes: i64,
    pub url: String,
    pub uri: String,
    pub cid: String,
}

/// What a post shows under the project's text: another post, quoted, or
/// a card for a web page. It goes to the broker as JSON, tagged by kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Embed {
    Quote {
        uri: String,
        cid: String,
    },
    Link {
        url: String,
        title: String,
        description: String,
    },
}

/// A published post.
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Posted {
    pub uri: String,
    pub url: String,
}

/// What signing in returns, the parts used.
#[derive(Deserialize)]
struct Session {
    #[serde(rename = "accessJwt")]
    access_jwt: String,
    did: String,
    handle: String,
}

impl Account {
    pub fn new(handle: &str, pds: &str) -> Account {
        Account {
            handle: handle.to_string(),
            pds: pds.to_string(),
            limiter: Arc::new(Limiter::default()),
        }
    }

    /// Searches public posts, newest first.
    pub async fn search(
        &self,
        password: &Secret,
        query: &str,
        limit: u32,
    ) -> Result<Vec<Found>, String> {
        let http = reqwest::Client::new();
        let session = self.sign_in(&http, password).await?;
        let resp = http
            .get(format!("{}/xrpc/app.bsky.feed.searchPosts", self.pds))
            .query(&[
                ("q", query),
                ("limit", &limit.to_string()),
                ("sort", "latest"),
            ])
            .bearer_auth(&session.access_jwt)
            .send()
            .await
            .map_err(|e| hide(&format!("searching Bluesky: {e}"), password))?;
        let body = read(resp, "searching Bluesky", password).await?;
        let posts = body["posts"].as_array().cloned().unwrap_or_default();
        Ok(posts.iter().map(found).collect())
    }

    /// Publishes a post from the account, with `embed` under it when given.
    /// Web addresses in the text become links.
    pub async fn post(
        &self,
        password: &Secret,
        text: &str,
        embed: Option<&Embed>,
    ) -> Result<Posted, String> {
        let http = reqwest::Client::new();
        let session = self.sign_in(&http, password).await?;
        let record = json!({
            "repo": session.did,
            "collection": "app.bsky.feed.post",
            "record": post_record(text, embed, chrono::Utc::now()),
        });
        let resp = http
            .post(format!("{}/xrpc/com.atproto.repo.createRecord", self.pds))
            .bearer_auth(&session.access_jwt)
            .json(&record)
            .send()
            .await
            .map_err(|e| hide(&format!("posting to Bluesky: {e}"), password))?;
        let body = read(resp, "posting to Bluesky", password).await?;
        let uri = body["uri"].as_str().unwrap_or_default().to_string();
        if uri.is_empty() {
            return Err("posting to Bluesky: the answer had no post URI".into());
        }
        Ok(Posted {
            url: web_url(&session.handle, &uri),
            uri,
        })
    }

    /// Signs in once, to check the app password works: a connector's
    /// Check. It counts against the sign-in limits like
    /// any use. Answers the handle Bluesky signed in.
    pub async fn check(&self, password: &Secret) -> Result<String, String> {
        let session = self.sign_in(&reqwest::Client::new(), password).await?;
        Ok(session.handle)
    }

    async fn sign_in(&self, http: &reqwest::Client, password: &Secret) -> Result<Session, String> {
        let wait = self.limiter.book_sign_in(Instant::now())?;
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        let resp = http
            .post(format!(
                "{}/xrpc/com.atproto.server.createSession",
                self.pds
            ))
            .json(&json!({ "identifier": self.handle, "password": password.expose() }))
            .send()
            .await
            .map_err(|e| hide(&format!("signing in to Bluesky: {e}"), password))?;
        let body = read(resp, "signing in to Bluesky", password).await?;
        serde_json::from_value(body)
            .map_err(|_| "signing in to Bluesky: an answer without a session".to_string())
    }
}

/// A post's record: its text, a link facet for each web address in it, and
/// its embed. Bluesky shows a web address as plain text unless a facet
/// marks it, by its byte range in the UTF-8 text.
fn post_record(text: &str, embed: Option<&Embed>, now: chrono::DateTime<chrono::Utc>) -> Value {
    let mut record = json!({
        "$type": "app.bsky.feed.post",
        "text": text,
        "createdAt": now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    });
    let facets: Vec<Value> = links(text)
        .into_iter()
        .map(|(start, end)| {
            json!({
                "index": { "byteStart": start, "byteEnd": end },
                "features": [{ "$type": "app.bsky.richtext.facet#link", "uri": &text[start..end] }],
            })
        })
        .collect();
    if !facets.is_empty() {
        record["facets"] = json!(facets);
    }
    match embed {
        Some(Embed::Quote { uri, cid }) => {
            record["embed"] = json!({
                "$type": "app.bsky.embed.record",
                "record": { "uri": uri, "cid": cid },
            });
        }
        // A link card. Bluesky draws it from these fields; it does not
        // fetch the page itself. No picture: that would be an upload.
        Some(Embed::Link {
            url,
            title,
            description,
        }) => {
            record["embed"] = json!({
                "$type": "app.bsky.embed.external",
                "external": { "uri": url, "title": title, "description": description },
            });
        }
        None => {}
    }
    record
}

/// The byte ranges of the web addresses in `text`: words starting with
/// http:// or https://, without trailing punctuation.
fn links(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut start = None;
    // `char_indices` gives each character with its byte offset, so the
    // ranges are byte ranges even when the text has accents or emoji.
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        match (start, c.is_whitespace()) {
            (None, false) => start = Some(i),
            (Some(s), true) => {
                let word = &text[s..i];
                if word.starts_with("https://") || word.starts_with("http://") {
                    let trimmed =
                        word.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '"', '\'']);
                    found.push((s, s + trimmed.len()));
                }
                start = None;
            }
            _ => {}
        }
    }
    found
}

/// Reads a JSON answer. An error answer becomes its status and Bluesky's
/// error code; its message is left out, as it is text the server chose.
async fn read(resp: reqwest::Response, doing: &str, password: &Secret) -> Result<Value, String> {
    let status = resp.status();
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        // Bluesky says when the limit resets, in seconds since 1970.
        let reset = resp
            .headers()
            .get("ratelimit-reset")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<i64>().ok())
            .map(|at| (at - chrono::Utc::now().timestamp()).max(0) as u64);
        return Err(match reset {
            Some(secs) => format!(
                "{doing}: Bluesky says too many requests; try again in {}",
                minutes(Duration::from_secs(secs))
            ),
            None => format!("{doing}: Bluesky says too many requests; try again later"),
        });
    }
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(body);
    }
    let code = body["error"].as_str().unwrap_or("no error code");
    Err(hide(&format!("{doing}: {status}, {code}"), password))
}

/// Replaces the password wherever it appears in `text`. A last guard: no
/// message here is built from the password, but a server's error code or a
/// URL is text from outside.
pub fn hide(text: &str, password: &Secret) -> String {
    if password.expose().is_empty() {
        return text.to_string();
    }
    text.replace(password.expose(), "[hidden]")
}

/// One post from a search answer.
fn found(post: &Value) -> Found {
    let handle = post["author"]["handle"].as_str().unwrap_or_default();
    let uri = post["uri"].as_str().unwrap_or_default();
    Found {
        author: handle.to_string(),
        text: post["record"]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        created_at: post["record"]["createdAt"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        likes: post["likeCount"].as_i64().unwrap_or(0),
        url: web_url(handle, uri),
        uri: uri.to_string(),
        cid: post["cid"].as_str().unwrap_or_default().to_string(),
    }
}

/// The bsky.app address of a post: its URI is
/// at://<did>/app.bsky.feed.post/<key>.
fn web_url(handle: &str, uri: &str) -> String {
    match uri.rsplit_once('/') {
        Some((_, key)) if !key.is_empty() => {
            format!("https://bsky.app/profile/{handle}/post/{key}")
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_addresses_become_links_by_byte_range() {
        let text = "Café tool: https://example.com/a. See also http://b.dev";
        let ranges = links(text);
        let words: Vec<&str> = ranges.iter().map(|(s, e)| &text[*s..*e]).collect();
        assert_eq!(words, ["https://example.com/a", "http://b.dev"]);
        // "é" is two bytes, so the first link starts at byte 12, not 11.
        assert_eq!(ranges[0].0, 12);
    }

    #[test]
    fn a_quote_or_a_link_card_is_embedded() {
        let q = Embed::Quote {
            uri: "at://did:plc:a/app.bsky.feed.post/3aaa".into(),
            cid: "bafy".into(),
        };
        let r = post_record("A tool worth a look.", Some(&q), chrono::Utc::now());
        assert_eq!(r["embed"]["$type"], "app.bsky.embed.record");
        assert_eq!(r["embed"]["record"]["cid"], "bafy");
        assert!(r.get("facets").is_none(), "no links, no facets");
        let plain = post_record("See https://x.dev", None, chrono::Utc::now());
        assert!(plain.get("embed").is_none());
        assert_eq!(plain["facets"][0]["features"][0]["uri"], "https://x.dev");
        let card = Embed::Link {
            url: "https://x.dev/a".into(),
            title: "X".into(),
            description: "A page.".into(),
        };
        let r = post_record("Worth reading.", Some(&card), chrono::Utc::now());
        assert_eq!(r["embed"]["$type"], "app.bsky.embed.external");
        assert_eq!(r["embed"]["external"]["uri"], "https://x.dev/a");
        assert_eq!(r["embed"]["external"]["title"], "X");
    }

    #[test]
    fn sign_ins_are_spaced_and_capped() {
        let l = Limiter::default();
        let start = Instant::now();
        assert_eq!(l.book_sign_in(start), Ok(Duration::ZERO));
        // At once again: wait for the spacing.
        assert_eq!(l.book_sign_in(start), Ok(SPACING));
        // Later than the spacing: no wait.
        let later = start + Duration::from_secs(10);
        assert_eq!(l.book_sign_in(later), Ok(Duration::ZERO));
        // Fill the five minutes, then one more is refused.
        let mut t = later;
        for _ in 3..SIGN_INS_PER_5_MIN {
            t += SPACING;
            l.book_sign_in(t).unwrap();
        }
        let refused = l.book_sign_in(t + SPACING).unwrap_err();
        assert!(refused.contains("too often"), "{refused}");
        // Five minutes on, there is room again.
        assert!(
            l.book_sign_in(start + FIVE_MINUTES + Duration::from_secs(1))
                .is_ok()
        );
    }

    #[test]
    fn a_day_has_a_cap() {
        let l = Limiter::default();
        let start = Instant::now();
        // Spread out so the five-minute cap never bites.
        for i in 0..SIGN_INS_PER_DAY {
            l.book_sign_in(start + Duration::from_secs(60 * i as u64))
                .unwrap();
        }
        let at = start + Duration::from_secs(60 * SIGN_INS_PER_DAY as u64);
        let refused = l.book_sign_in(at).unwrap_err();
        assert!(refused.contains("for today"), "{refused}");
        assert!(refused.starts_with("the project has used"), "{refused}");
        assert!(l.book_sign_in(start + DAY + Duration::from_secs(1)).is_ok());
    }

    #[test]
    fn waits_read_in_minutes() {
        assert_eq!(minutes(Duration::from_secs(5)), "1 minute");
        assert_eq!(minutes(Duration::from_secs(61)), "2 minutes");
    }

    #[test]
    fn a_post_link_is_made_from_its_uri() {
        assert_eq!(
            web_url("co.bsky.social", "at://did:plc:abc/app.bsky.feed.post/3kq2"),
            "https://bsky.app/profile/co.bsky.social/post/3kq2"
        );
        assert_eq!(web_url("h", ""), "");
    }

    #[test]
    fn the_password_is_hidden() {
        let p = Secret::new("abcd-efgh-ijkl-mnop");
        assert_eq!(
            hide("bad password abcd-efgh-ijkl-mnop!", &p),
            "bad password [hidden]!"
        );
    }
}
