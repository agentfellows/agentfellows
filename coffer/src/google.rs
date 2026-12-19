//! The Google Cloud Secret Manager store: secrets kept by Google, encrypted
//! at rest, with versions and an access log, read over HTTPS (ADR 0004).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;
use tokio::sync::Mutex;

use crate::{Error, Secret, Store, valid_name};

/// Who the store reads secrets as.
///
/// Both kinds give the store a short-lived access token, kept in memory
/// and fetched again before it expires. Neither is a long-lived key made
/// for this store: service account key files are refused (ADR 0004).
pub enum Credentials {
    /// A person's own Google sign-in, as `gcloud auth application-default
    /// login` saves it. For a developer's machine. The refresh token is a
    /// secret: it is held as one, and Google can revoke it.
    User {
        client_id: String,
        client_secret: Secret,
        refresh_token: Secret,
        /// The project billed for the calls, if the sign-in names one.
        quota_project: Option<String>,
    },
    /// The service account of the Google Cloud machine the program runs on,
    /// from its metadata server. Nothing is kept on disk.
    MetadataServer,
}

/// The JSON file `gcloud auth application-default login` writes.
#[derive(Deserialize)]
struct CredentialsFile {
    #[serde(rename = "type")]
    kind: String,
    client_id: Option<String>,
    client_secret: Option<String>,
    refresh_token: Option<String>,
    quota_project_id: Option<String>,
}

impl Credentials {
    /// Reads a credentials file. It must be a person's sign-in, and only
    /// its owner may be able to read it, as with [`crate::FileStore`].
    pub async fn from_file(path: impl AsRef<Path>) -> Result<Credentials, Error> {
        let path = path.as_ref();
        let shown = path.display();
        crate::file::check_private(path).await?;
        let text = Secret::new(
            tokio::fs::read_to_string(path)
                .await
                .map_err(|e| Error::Store(format!("{shown}: {e}")))?,
        );
        // serde's message could quote the text, so it is not passed on.
        let file: CredentialsFile = serde_json::from_str(text.expose())
            .map_err(|_| Error::Store(format!("{shown}: not a Google credentials file")))?;
        match file.kind.as_str() {
            "authorized_user" => match (file.client_id, file.client_secret, file.refresh_token) {
                (Some(client_id), Some(secret), Some(token)) => Ok(Credentials::User {
                    client_id,
                    client_secret: Secret::new(secret),
                    refresh_token: Secret::new(token),
                    quota_project: file.quota_project_id,
                }),
                _ => Err(Error::Store(format!(
                    "{shown}: a sign-in needs client_id, client_secret and refresh_token"
                ))),
            },
            "service_account" => Err(Error::Store(format!(
                "{shown}: service account key files are not supported; on Google Cloud use the machine's own service account, and on a workstation run: gcloud auth application-default login"
            ))),
            other => Err(Error::Store(format!(
                "{shown}: credentials of type {other:?} are not supported"
            ))),
        }
    }

    /// Finds credentials the way Google's own tools do: the file named by
    /// `GOOGLE_APPLICATION_CREDENTIALS`, then the one `gcloud auth
    /// application-default login` saves, and otherwise the metadata server
    /// of the Google Cloud machine it runs on.
    pub async fn find() -> Result<Credentials, Error> {
        if let Ok(path) = std::env::var("GOOGLE_APPLICATION_CREDENTIALS")
            && !path.is_empty()
        {
            return Credentials::from_file(path).await;
        }
        if let Some(path) = gcloud_file()
            && tokio::fs::try_exists(&path).await.unwrap_or(false)
        {
            return Credentials::from_file(path).await;
        }
        Ok(Credentials::MetadataServer)
    }

    fn quota_project(&self) -> Option<&str> {
        match self {
            Credentials::User { quota_project, .. } => quota_project.as_deref(),
            Credentials::MetadataServer => None,
        }
    }
}

/// Where gcloud saves a person's sign-in for programs to use.
fn gcloud_file() -> Option<PathBuf> {
    let dir = match std::env::var("CLOUDSDK_CONFIG") {
        Ok(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(std::env::var("HOME").ok()?).join(".config/gcloud"),
    };
    Some(dir.join("application_default_credentials.json"))
}

/// The addresses the store calls. Google's own by default; a test or an
/// emulator sets its own.
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub secret_manager: String,
    pub oauth_token: String,
    pub metadata_token: String,
}

impl Default for Endpoints {
    fn default() -> Endpoints {
        Endpoints {
            secret_manager: "https://secretmanager.googleapis.com".into(),
            oauth_token: "https://oauth2.googleapis.com/token".into(),
            metadata_token: "http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token".into(),
        }
    }
}

/// An access token and when to stop using it.
struct Token {
    value: Secret,
    good_until: Instant,
}

/// Secrets in one Google Cloud project's Secret Manager. A read is the
/// latest version of the secret with the same name: `support_mailbox` is
/// `projects/<project>/secrets/support_mailbox/versions/latest`.
///
/// Values are not cached: every read asks Secret Manager, so a new version
/// is used from the next read on, and every read is in the project's
/// access log. Access tokens are cached until a minute before they expire.
///
/// The account it reads as needs the role Secret Manager Secret Accessor
/// (`roles/secretmanager.secretAccessor`), and Secret Manager Viewer as well
/// for [`GoogleStore::names`].
pub struct GoogleStore {
    project: String,
    credentials: Credentials,
    endpoints: Endpoints,
    http: reqwest::Client,
    // A tokio Mutex can be held across an `.await`, while the token is
    // fetched, so two reads at once fetch it only once.
    token: Mutex<Option<Token>>,
}

/// Secret Manager's answer to an access: the value, base64 encoded.
#[derive(Deserialize)]
struct Access {
    payload: Payload,
}

#[derive(Deserialize)]
struct Payload {
    data: String,
}

#[derive(Deserialize)]
struct SecretList {
    #[serde(default)]
    secrets: Vec<SecretName>,
    #[serde(rename = "nextPageToken", default)]
    next_page_token: String,
}

#[derive(Deserialize)]
struct SecretName {
    name: String,
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: String,
    expires_in: u64,
}

/// Google's error body: `{"error": {"message": ...}}`.
#[derive(Deserialize)]
struct GoogleError {
    error: GoogleErrorDetail,
}

#[derive(Deserialize)]
struct GoogleErrorDetail {
    message: String,
}

/// How many secret names to ask for in one page, the most Secret Manager
/// gives.
const PAGE_SIZE: &str = "250";

impl GoogleStore {
    pub fn new(project: impl Into<String>, credentials: Credentials) -> GoogleStore {
        GoogleStore {
            project: project.into(),
            credentials,
            endpoints: Endpoints::default(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .build()
                .unwrap_or_default(),
            token: Mutex::new(None),
        }
    }

    /// The same, calling other addresses: a test's stand-in or an emulator.
    pub fn with_endpoints(mut self, endpoints: Endpoints) -> GoogleStore {
        self.endpoints = endpoints;
        self
    }

    pub fn project(&self) -> &str {
        &self.project
    }

    /// The names of the project's secrets, never their values. Use it at
    /// start, to check the store can be reached and what it holds.
    pub async fn names(&self) -> Result<Vec<String>, Error> {
        let mut names = Vec::new();
        let mut page = String::new();
        loop {
            // The page token is Google's and opaque; the query encodes it.
            let url = reqwest::Url::parse_with_params(
                &format!(
                    "{}/v1/projects/{}/secrets",
                    self.endpoints.secret_manager, self.project
                ),
                [("pageSize", PAGE_SIZE), ("pageToken", page.as_str())],
            )
            .map_err(|e| Error::Store(format!("Secret Manager: {e}")))?;
            let answer = self.get(url.as_str()).await?;
            if !answer.status().is_success() {
                return Err(google_error(answer).await);
            }
            let list: SecretList = answer
                .json()
                .await
                .map_err(|e| Error::Store(format!("Secret Manager: {e}")))?;
            // A secret's name is "projects/<number>/secrets/<id>".
            names.extend(
                list.secrets
                    .into_iter()
                    .filter_map(|s| s.name.rsplit('/').next().map(str::to_string)),
            );
            if list.next_page_token.is_empty() {
                return Ok(names);
            }
            page = list.next_page_token;
        }
    }

    /// A GET to Secret Manager, as the store's account. The caller reads
    /// the status: what a refusal means depends on what was asked.
    async fn get(&self, url: &str) -> Result<reqwest::Response, Error> {
        let token = self.access_token().await?;
        let mut request = self.http.get(url).bearer_auth(token.expose());
        // A person's sign-in is billed to a project, and Google asks which.
        if let Credentials::User { .. } = self.credentials {
            let quota = self.credentials.quota_project().unwrap_or(&self.project);
            request = request.header("x-goog-user-project", quota);
        }
        request
            .send()
            .await
            .map_err(|e| Error::Store(format!("Secret Manager: {}", e.without_url())))
    }

    /// A token for the next call: the cached one while it has a minute
    /// left, or a new one.
    async fn access_token(&self) -> Result<Secret, Error> {
        let mut cached = self.token.lock().await;
        if let Some(t) = cached.as_ref()
            && Instant::now() < t.good_until
        {
            return Ok(Secret::new(t.value.expose()));
        }
        let answer = match &self.credentials {
            Credentials::User {
                client_id,
                client_secret,
                refresh_token,
                ..
            } => {
                self.http
                    .post(&self.endpoints.oauth_token)
                    .form(&[
                        ("grant_type", "refresh_token"),
                        ("client_id", client_id.as_str()),
                        ("client_secret", client_secret.expose()),
                        ("refresh_token", refresh_token.expose()),
                    ])
                    .send()
                    .await
            }
            Credentials::MetadataServer => {
                self.http
                    .get(&self.endpoints.metadata_token)
                    .header("Metadata-Flavor", "Google")
                    .send()
                    .await
            }
        }
        .map_err(|e| Error::Store(format!("Google sign-in: {}", e.without_url())))?;
        if !answer.status().is_success() {
            return Err(match google_error(answer).await {
                Error::Store(e) => Error::Store(format!(
                    "Google sign-in: {e}; on a workstation run: gcloud auth application-default login"
                )),
                other => other,
            });
        }
        // Held as a Secret from the start: the body is the token.
        let body = Secret::new(
            answer
                .text()
                .await
                .map_err(|e| Error::Store(format!("Google sign-in: {e}")))?,
        );
        let t: TokenAnswer = serde_json::from_str(body.expose())
            .map_err(|_| Error::Store("Google sign-in: an answer with no token".into()))?;
        let lasts = Duration::from_secs(t.expires_in.saturating_sub(60));
        let value = Secret::new(t.access_token);
        let out = Secret::new(value.expose());
        *cached = Some(Token {
            value,
            good_until: Instant::now() + lasts,
        });
        Ok(out)
    }
}

/// An unsuccessful answer as an error: its status and Google's message,
/// which names the resource or permission, never a value.
async fn google_error(answer: reqwest::Response) -> Error {
    let status = answer.status();
    let message = answer
        .json::<GoogleError>()
        .await
        .map(|e| e.error.message)
        .unwrap_or_default();
    Error::Store(format!("Google answered {status}: {message}"))
}

impl Store for GoogleStore {
    async fn read(&self, name: &str) -> Result<Secret, Error> {
        // Checked first, so a name never changes the path it is put in.
        if !valid_name(name) {
            return Err(Error::Invalid(format!("{name:?} is not a secret name")));
        }
        let url = format!(
            "{}/v1/projects/{}/secrets/{name}/versions/latest:access",
            self.endpoints.secret_manager, self.project
        );
        let answer = self.get(&url).await?;
        if answer.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(Error::NotFound(name.to_string()));
        }
        if !answer.status().is_success() {
            return Err(google_error(answer).await);
        }
        let body = Secret::new(
            answer
                .text()
                .await
                .map_err(|e| Error::Store(format!("Secret Manager: {e}")))?,
        );
        let access: Access = serde_json::from_str(body.expose())
            .map_err(|_| Error::Store(format!("Secret Manager: no value for {name}")))?;
        let bytes = Secret::new(access.payload.data);
        let value = decode_base64(bytes.expose())
            .ok_or_else(|| Error::Store(format!("Secret Manager: {name}'s value is not base64")))?;
        let value =
            String::from_utf8(value).map_err(|_| Error::Store(format!("{name} is not text")))?;
        // A value saved with `echo ... | gcloud secrets create` ends with a
        // newline nobody meant as part of it.
        Ok(Secret::new(value.trim_end_matches(['\n', '\r'])))
    }
}

/// Standard base64, with or without padding, as Google sends a value.
/// Written here rather than taken from a crate: it is twenty lines, and a
/// value passes through as few hands as possible.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let digit = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let text = text.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    // Every four characters are 24 bits, three bytes; a shorter last group
    // gives one or two.
    for chunk in text.chunks(4) {
        if chunk.len() == 1 {
            return None;
        }
        let mut bits: u32 = 0;
        for (i, &c) in chunk.iter().enumerate() {
            bits |= digit(c)? << (18 - 6 * i);
        }
        let bytes = bits.to_be_bytes();
        out.extend_from_slice(&bytes[1..chunk.len()]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::decode_base64;

    #[test]
    fn decodes_base64() {
        let cases: [(&str, &str); 6] = [
            ("", ""),
            ("Zg==", "f"),
            ("Zm8=", "fo"),
            ("Zm9v", "foo"),
            ("c2stMTIzLz8+", "sk-123/?>"),
            ("aGVsbG8gd29ybGQ", "hello world"),
        ];
        for (encoded, plain) in cases {
            assert_eq!(
                decode_base64(encoded).unwrap(),
                plain.as_bytes(),
                "{encoded}"
            );
        }
        assert_eq!(decode_base64("Z"), None);
        assert_eq!(decode_base64("Zm9v!"), None);
    }
}
