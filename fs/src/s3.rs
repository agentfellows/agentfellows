//! A bucket as a place (RFC 0001, step 2): S3 and the stores that speak
//! its API, such as Cloudflare R2, Backblaze B2 and MinIO. The place is a
//! bucket and a prefix inside it; a path is a key under the prefix, so no
//! tool reaches another key of the bucket.
//!
//! A bucket has no folders, only keys. A folder here is every key that
//! begins with its path and a `/`; making an empty folder puts an empty
//! key ending in `/`, as the stores' own consoles do. Moving copies each
//! key and then deletes the old one, the only way a bucket moves.
//!
//! The key is given to [`S3::new`] and kept only to sign requests: it is
//! never sent, logged or shown, and requests go only to the endpoint, never
//! following a redirect elsewhere.

mod sign;
mod xml;

use std::fmt;
use std::time::Duration;

use reqwest::{Method, StatusCode, Url};

use crate::backend::{Backend, Entry, Error, Kind};
use crate::path::Rel;

/// The most bytes read of a list or an error.
const MAX_ANSWER: usize = 4 * 1024 * 1024;

/// The most pages of a folder read: 1,000 keys a page.
const MAX_PAGES: usize = 20;

/// The most files moved with one folder.
pub const MAX_MOVED: usize = 1000;

/// Where a bucket is and the key that reaches it.
pub struct Bucket {
    /// The store's address, such as `https://s3.eu-central-1.amazonaws.com`
    /// or `https://<account>.r2.cloudflarestorage.com`. Plain `http` only
    /// for this machine, as for a local MinIO.
    pub endpoint: String,
    pub bucket: String,
    /// The folder inside the bucket that is the place, such as `team/files`;
    /// empty for the whole bucket.
    pub prefix: String,
    /// The bucket's region; `auto` for R2.
    pub region: String,
    pub access_key_id: String,
    pub secret_access_key: String,
}

// Written by hand so the secret is never printed.
impl fmt::Debug for Bucket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bucket")
            .field("endpoint", &self.endpoint)
            .field("bucket", &self.bucket)
            .field("prefix", &self.prefix)
            .field("region", &self.region)
            .field("access_key_id", &self.access_key_id)
            .finish_non_exhaustive()
    }
}

/// A bucket, reached with its key.
pub struct S3 {
    http: reqwest::Client,
    /// `https://host[:port]`, with no path.
    origin: String,
    /// The `Host` header as signed.
    host: String,
    bucket: String,
    /// Empty, or the prefix's parts and a final `/`.
    prefix: String,
    region: String,
    id: String,
    secret: String,
}

impl fmt::Debug for S3 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3")
            .field("origin", &self.origin)
            .field("bucket", &self.bucket)
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

/// One page of a list.
struct Page {
    /// Each file's key, size and time.
    files: Vec<(String, u64, Option<u64>)>,
    /// Each folder's key, ending in `/`.
    folders: Vec<String>,
    next: Option<String>,
}

impl S3 {
    pub fn new(b: Bucket) -> Result<S3, String> {
        let url = Url::parse(&b.endpoint).map_err(|e| format!("{}: {e}", b.endpoint))?;
        let host = url
            .host_str()
            .ok_or_else(|| format!("{} has no host", b.endpoint))?
            .to_string();
        let local = matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]");
        match url.scheme() {
            "https" => {}
            "http" if local => {}
            _ => return Err(format!("{} is not https", b.endpoint)),
        }
        if url.path() != "/" || url.query().is_some() || !url.username().is_empty() {
            return Err(format!(
                "{} must be the store's address alone, with no path: the bucket is given apart",
                b.endpoint
            ));
        }
        let host = match url.port() {
            Some(p) => format!("{host}:{p}"),
            None => host,
        };
        let name_ok = (3..=63).contains(&b.bucket.len())
            && b.bucket
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'.');
        if !name_ok {
            return Err(format!("{:?} is not a bucket's name", b.bucket));
        }
        let prefix = Rel::parse(&b.prefix)?;
        let prefix = if prefix.is_root() {
            String::new()
        } else {
            format!("{prefix}/")
        };
        if b.region.trim().is_empty() {
            return Err("a bucket needs its region, or auto".into());
        }
        if b.access_key_id.is_empty() || b.secret_access_key.is_empty() {
            return Err("a bucket needs its access key's id and secret".into());
        }
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(S3 {
            http,
            origin: format!("{}://{host}", url.scheme()),
            host,
            bucket: b.bucket,
            prefix,
            region: b.region.trim().to_string(),
            id: b.access_key_id,
            secret: b.secret_access_key,
        })
    }

    /// The key of `path`.
    fn key(&self, path: &Rel) -> String {
        format!("{}{}", self.prefix, path.parts().join("/"))
    }

    /// The prefix of every key inside the folder `path`.
    fn folder_key(&self, path: &Rel) -> String {
        if path.is_root() {
            self.prefix.clone()
        } else {
            format!("{}/", self.key(path))
        }
    }

    /// Sends one signed request for `key` (empty for the bucket itself).
    async fn send(
        &self,
        method: Method,
        key: &str,
        query: &[(String, String)],
        extra: &[(&str, String)],
        body: Vec<u8>,
    ) -> Result<reqwest::Response, Error> {
        let path = format!(
            "/{}/{}",
            sign::encode(&self.bucket, false),
            sign::encode(key, true)
        );
        let amz_date = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let payload = sign::hex_sha256(&body);
        let mut headers = vec![
            ("host".to_string(), self.host.clone()),
            ("x-amz-content-sha256".to_string(), payload.clone()),
            ("x-amz-date".to_string(), amz_date.clone()),
        ];
        headers.extend(extra.iter().map(|(n, v)| (n.to_string(), v.clone())));
        let authorization = sign::authorization(
            &sign::Key {
                id: &self.id,
                secret: &self.secret,
                region: &self.region,
            },
            &sign::Request {
                method: method.as_str(),
                path: &path,
                query,
                headers: &headers,
                payload: &payload,
                amz_date: &amz_date,
            },
        );
        let mut url = format!("{}{path}", self.origin);
        if !query.is_empty() {
            url.push('?');
            url.push_str(&sign::query_string(query));
        }
        // A PUT states its length even when it is empty, a folder's marker
        // or a copy: reqwest leaves Content-Length out of an empty body, and
        // Cloudflare R2 refuses a PUT without it (MissingContentLength).
        let length = (method == Method::PUT).then(|| body.len().to_string());
        let mut request = self.http.request(method, url).body(body);
        if let Some(length) = length {
            request = request.header(reqwest::header::CONTENT_LENGTH, length);
        }
        for (n, v) in &headers {
            // reqwest writes Host from the address, the same value.
            if n != "host" {
                request = request.header(n, v);
            }
        }
        request
            .header("authorization", authorization)
            .send()
            .await
            .map_err(|e| Error::Other(format!("reaching the bucket: {}", e.without_url())))
    }

    /// Reads at most `max` bytes of an answer's body, and whether there
    /// were more.
    async fn body(mut resp: reqwest::Response, max: usize) -> Result<(Vec<u8>, bool), Error> {
        let mut out = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| Error::Other(format!("reading the bucket's answer: {e}")))?
        {
            out.extend_from_slice(&chunk);
            if out.len() > max {
                out.truncate(max);
                return Ok((out, true));
            }
        }
        Ok((out, false))
    }

    /// The bucket's refusal, in words for the agent.
    async fn refusal(resp: reqwest::Response, what: &str) -> Error {
        let status = resp.status();
        let (body, _) = S3::body(resp, MAX_ANSWER).await.unwrap_or_default();
        let text = String::from_utf8_lossy(&body);
        let code = xml::first(&text, "Code").unwrap_or_else(|| status.to_string());
        if status == StatusCode::FORBIDDEN {
            Error::Refused(format!("the bucket refused {what}: {code}"))
        } else {
            Error::Other(format!("{what}: the bucket answered {code}"))
        }
    }

    /// The size and time of the file `key`, if there is one.
    async fn head(&self, key: &str) -> Result<Option<(u64, Option<u64>)>, Error> {
        let resp = self.send(Method::HEAD, key, &[], &[], Vec::new()).await?;
        match resp.status() {
            StatusCode::NOT_FOUND => Ok(None),
            s if s.is_success() => {
                let header = |n: &str| {
                    resp.headers()
                        .get(n)
                        .and_then(|v| v.to_str().ok())
                        .map(String::from)
                };
                let size = header("content-length")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let modified = header("last-modified")
                    .and_then(|v| chrono::DateTime::parse_from_rfc2822(&v).ok())
                    .and_then(|t| u64::try_from(t.timestamp()).ok());
                Ok(Some((size, modified)))
            }
            _ => Err(S3::refusal(resp, &format!("reading {key}")).await),
        }
    }

    /// One page of the keys beginning with `prefix`: with `delimiter`,
    /// only those directly inside, the deeper ones as folders.
    async fn page(
        &self,
        prefix: &str,
        delimiter: bool,
        max: usize,
        token: Option<&str>,
    ) -> Result<Page, Error> {
        let mut query = vec![
            ("list-type".to_string(), "2".to_string()),
            ("prefix".to_string(), prefix.to_string()),
            ("max-keys".to_string(), max.to_string()),
            ("encoding-type".to_string(), "url".to_string()),
        ];
        if delimiter {
            query.push(("delimiter".to_string(), "/".to_string()));
        }
        if let Some(t) = token {
            query.push(("continuation-token".to_string(), t.to_string()));
        }
        let resp = self.send(Method::GET, "", &query, &[], Vec::new()).await?;
        if !resp.status().is_success() {
            return Err(S3::refusal(resp, "listing").await);
        }
        let (body, more) = S3::body(resp, MAX_ANSWER).await?;
        if more {
            return Err(Error::Other(
                "the bucket's list was too long to read".into(),
            ));
        }
        let text = String::from_utf8_lossy(&body);
        let mut page = Page {
            files: Vec::new(),
            folders: Vec::new(),
            next: None,
        };
        for c in xml::all(&text, "Contents") {
            let Some(key) = xml::first(c, "Key") else {
                continue;
            };
            let key = xml::url_decoded(&key).map_err(Error::Other)?;
            let size = xml::first(c, "Size")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let modified = xml::first(c, "LastModified")
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
                .and_then(|t| u64::try_from(t.timestamp()).ok());
            page.files.push((key, size, modified));
        }
        for p in xml::all(&text, "CommonPrefixes") {
            if let Some(f) = xml::first(p, "Prefix") {
                page.folders
                    .push(xml::url_decoded(&f).map_err(Error::Other)?);
            }
        }
        if xml::first(&text, "IsTruncated").as_deref() == Some("true") {
            page.next = xml::first(&text, "NextContinuationToken");
        }
        Ok(page)
    }

    /// Whether any key begins with `prefix`, an empty folder's own key
    /// included.
    async fn any_under(&self, prefix: &str) -> Result<bool, Error> {
        let page = self.page(prefix, false, 1, None).await?;
        Ok(!page.files.is_empty() || !page.folders.is_empty())
    }

    /// Whether the folder `path` exists: the place itself always does.
    async fn is_folder(&self, path: &Rel) -> Result<bool, Error> {
        if path.is_root() {
            return Ok(true);
        }
        self.any_under(&self.folder_key(path)).await
    }

    /// Whether the folder `path` is among the folders of the one it is in.
    async fn listed_in_parent(&self, path: &Rel) -> Result<bool, Error> {
        let under = self.folder_key(&path.parent().unwrap_or_default());
        let wanted = self.folder_key(path);
        let mut token: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let page = self.page(&under, true, 1000, token.as_deref()).await?;
            if page.folders.contains(&wanted) {
                return Ok(true);
            }
            token = page.next;
            if token.is_none() {
                break;
            }
        }
        Ok(false)
    }

    /// Refuses when `path`'s folder does not exist.
    async fn parent_exists(&self, path: &Rel) -> Result<(), Error> {
        let parent = path.parent().unwrap_or_default();
        if self.is_folder(&parent).await? {
            Ok(())
        } else {
            Err(Error::NotFound(parent.to_string()))
        }
    }

    async fn put(&self, key: &str, bytes: &[u8], only_new: bool, path: &Rel) -> Result<(), Error> {
        let mut extra = Vec::new();
        if only_new {
            // The store refuses when the key was made since the check.
            extra.push(("if-none-match", "*".to_string()));
        }
        let resp = self
            .send(Method::PUT, key, &[], &extra, bytes.to_vec())
            .await?;
        match resp.status() {
            StatusCode::PRECONDITION_FAILED => Err(Error::Exists(path.to_string())),
            s if s.is_success() => Ok(()),
            _ => Err(S3::refusal(resp, &format!("writing {path}")).await),
        }
    }

    /// Copies `from` to `to`, then deletes `from`.
    async fn move_key(&self, from: &str, to: &str) -> Result<(), Error> {
        let source = format!(
            "/{}/{}",
            sign::encode(&self.bucket, false),
            sign::encode(from, true)
        );
        let resp = self
            .send(
                Method::PUT,
                to,
                &[],
                &[("x-amz-copy-source", source)],
                Vec::new(),
            )
            .await?;
        if !resp.status().is_success() {
            return Err(S3::refusal(resp, &format!("copying {from}")).await);
        }
        // A copy can fail after the store has answered 200: the error is
        // then in the body.
        let (body, _) = S3::body(resp, MAX_ANSWER).await?;
        if String::from_utf8_lossy(&body).contains("<Error>") {
            return Err(Error::Other(format!("copying {from}: the bucket failed")));
        }
        self.delete(from).await
    }

    /// Removes `key`.
    async fn delete(&self, key: &str) -> Result<(), Error> {
        let resp = self.send(Method::DELETE, key, &[], &[], Vec::new()).await?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(S3::refusal(resp, &format!("removing {key}")).await)
        }
    }

    /// `key` as a path inside the folder whose keys begin with `under`: one
    /// name, or none for a key that cannot be a path here.
    fn name_in<'a>(&self, under: &str, key: &'a str) -> Option<&'a str> {
        let rest = key.strip_prefix(under)?.trim_end_matches('/');
        (!rest.is_empty() && !rest.contains('/')).then_some(rest)
    }
}

impl Backend for S3 {
    async fn list(&self, path: &Rel, max: usize) -> Result<(Vec<Entry>, bool), Error> {
        let under = self.folder_key(path);
        let mut out = Vec::new();
        let mut seen = path.is_root();
        let mut token: Option<String> = None;
        let mut more = false;
        for _ in 0..MAX_PAGES {
            let page = self.page(&under, true, 1000, token.as_deref()).await?;
            seen |= !page.files.is_empty() || !page.folders.is_empty();
            for (key, size, modified) in page.files {
                // An empty folder's own key, `folder/`, is not a file in it.
                let Some(name) = self.name_in(&under, &key).filter(|_| !key.ends_with('/')) else {
                    continue;
                };
                let Ok(child) = path.child(name) else {
                    continue;
                };
                out.push(Entry {
                    path: child,
                    kind: Kind::File,
                    size: Some(size),
                    modified,
                });
            }
            for key in page.folders {
                let Some(child) = self.name_in(&under, &key).and_then(|n| path.child(n).ok())
                else {
                    continue;
                };
                out.push(Entry {
                    path: child,
                    kind: Kind::Folder,
                    size: None,
                    modified: None,
                });
            }
            token = page.next;
            if token.is_none() || out.len() > max {
                break;
            }
        }
        if !seen {
            if self.head(&self.key(path)).await?.is_some() {
                return Err(Error::Refused(format!("{path} is a file, not a folder")));
            }
            // Some stores, such as SeaweedFS, keep listing a folder after
            // its last key is gone: it is empty, not missing, when the
            // folder it is in lists it.
            if !self.listed_in_parent(path).await? {
                return Err(Error::NotFound(path.to_string()));
            }
        }
        if token.is_some() {
            more = true;
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        if out.len() > max {
            out.truncate(max);
            more = true;
        }
        Ok((out, more))
    }

    async fn info(&self, path: &Rel) -> Result<Entry, Error> {
        let folder = Entry {
            path: path.clone(),
            kind: Kind::Folder,
            size: None,
            modified: None,
        };
        if path.is_root() {
            return Ok(folder);
        }
        if let Some((size, modified)) = self.head(&self.key(path)).await? {
            return Ok(Entry {
                path: path.clone(),
                kind: Kind::File,
                size: Some(size),
                modified,
            });
        }
        if self.is_folder(path).await? {
            Ok(folder)
        } else {
            Err(Error::NotFound(path.to_string()))
        }
    }

    async fn read(&self, path: &Rel, max: usize) -> Result<(Vec<u8>, bool), Error> {
        if path.is_root() {
            return Err(Error::Refused(format!("{path} is a folder, not a file")));
        }
        // One byte past the most read says whether there was more.
        let range = [("range", format!("bytes=0-{max}"))];
        let resp = self
            .send(Method::GET, &self.key(path), &[], &range, Vec::new())
            .await?;
        match resp.status() {
            // Only an empty file has no first byte to give.
            StatusCode::RANGE_NOT_SATISFIABLE => Ok((Vec::new(), false)),
            StatusCode::NOT_FOUND => {
                if self.is_folder(path).await? {
                    Err(Error::Refused(format!("{path} is a folder, not a file")))
                } else {
                    Err(Error::NotFound(path.to_string()))
                }
            }
            s if s.is_success() => S3::body(resp, max).await,
            _ => Err(S3::refusal(resp, &format!("reading {path}")).await),
        }
    }

    async fn write(&self, path: &Rel, bytes: &[u8], replace: bool) -> Result<(), Error> {
        if path.is_root() {
            return Err(Error::Refused("the place itself is not a file".into()));
        }
        if self.is_folder(path).await? {
            return Err(Error::Refused(format!("{path} is a folder, not a file")));
        }
        self.parent_exists(path).await?;
        let key = self.key(path);
        if !replace && self.head(&key).await?.is_some() {
            return Err(Error::Exists(path.to_string()));
        }
        self.put(&key, bytes, !replace, path).await
    }

    async fn make_folder(&self, path: &Rel) -> Result<(), Error> {
        if path.is_root() || self.is_folder(path).await? {
            return Ok(());
        }
        // No folder may be made inside a file.
        let mut above = path.clone();
        while !above.is_root() {
            if self.head(&self.key(&above)).await?.is_some() {
                return Err(if &above == path {
                    Error::Exists(path.to_string())
                } else {
                    Error::Refused(format!("{above} is a file, not a folder"))
                });
            }
            above = above.parent().unwrap_or_default();
        }
        self.put(&self.folder_key(path), &[], false, path).await
    }

    async fn rename(&self, from: &Rel, to: &Rel) -> Result<(), Error> {
        if from.is_root() || to.is_root() {
            return Err(Error::Refused("the place itself cannot be moved".into()));
        }
        if to.parts().starts_with(from.parts()) {
            return Err(Error::Refused(format!("{from} cannot move inside itself")));
        }
        if self.head(&self.key(to)).await?.is_some() || self.is_folder(to).await? {
            return Err(Error::Exists(to.to_string()));
        }
        self.parent_exists(to).await?;
        if self.head(&self.key(from)).await?.is_some() {
            return self.move_key(&self.key(from), &self.key(to)).await;
        }
        // A folder: every key under it, at most MAX_MOVED, moved one by one.
        let under = self.folder_key(from);
        let mut keys = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let page = self.page(&under, false, 1000, token.as_deref()).await?;
            keys.extend(page.files.into_iter().map(|(k, _, _)| k));
            if keys.len() > MAX_MOVED {
                return Err(Error::Refused(format!(
                    "{from} holds more than {MAX_MOVED} files: move fewer at a time"
                )));
            }
            token = page.next;
            if token.is_none() {
                break;
            }
        }
        if keys.is_empty() {
            return Err(Error::NotFound(from.to_string()));
        }
        let target = self.folder_key(to);
        for key in keys {
            let moved = format!("{target}{}", &key[under.len()..]);
            if key.ends_with('/') {
                // An empty folder's own key: made anew, as some stores
                // refuse to copy a key ending in `/`.
                self.put(&moved, &[], false, to).await?;
                self.delete(&key).await?;
            } else {
                self.move_key(&key, &moved).await?;
            }
        }
        Ok(())
    }

    async fn remove(&self, path: &Rel) -> Result<(), Error> {
        if path.is_root() {
            return Err(Error::Refused("the place itself cannot be removed".into()));
        }
        let key = self.key(path);
        let mut found = self.head(&key).await?.is_some();
        if found {
            self.delete(&key).await?;
        }
        // A folder: its keys, a page at a time. Each page is asked for
        // afresh, since the keys of the one before are gone.
        let under = self.folder_key(path);
        let mut last = None;
        loop {
            let page = self.page(&under, false, 1000, None).await?;
            let Some((first, _, _)) = page.files.first() else {
                break;
            };
            if last.as_ref() == Some(first) {
                return Err(Error::Other(format!(
                    "removing {path}: the bucket still lists what was removed; try again"
                )));
            }
            last = Some(first.clone());
            found = true;
            for (key, _, _) in &page.files {
                self.delete(key).await?;
            }
        }
        if found {
            Ok(())
        } else {
            Err(Error::NotFound(path.to_string()))
        }
    }
}
