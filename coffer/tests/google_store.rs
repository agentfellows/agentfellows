//! The Google Cloud Secret Manager store against a stand-in for Google:
//! signing in, reading, paging names, refusals, and errors that never show
//! a secret or a token.

#![cfg(feature = "google")]

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_coffer::{Credentials, Endpoints, Error, GoogleStore, Secret, Store};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use serde_json::{Value, json};

const TOKEN: &str = "ya29.stand-in-token";
const REFRESH: &str = "1//refresh-token-value";
const VALUE: &str = "s3cret value";

/// What the stand-in saw.
#[derive(Default)]
struct Seen {
    token_calls: AtomicU32,
    metadata_calls: AtomicU32,
    quota_project: std::sync::Mutex<Option<String>>,
}

async fn token(
    State(seen): State<Arc<Seen>>,
    Form(form): Form<Vec<(String, String)>>,
) -> Json<Value> {
    seen.token_calls.fetch_add(1, Ordering::Relaxed);
    let field = |k: &str| form.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    assert_eq!(field("grant_type"), Some("refresh_token"));
    assert_eq!(field("refresh_token"), Some(REFRESH));
    Json(json!({ "access_token": TOKEN, "expires_in": 3599, "token_type": "Bearer" }))
}

async fn metadata(State(seen): State<Arc<Seen>>, headers: HeaderMap) -> (StatusCode, Json<Value>) {
    seen.metadata_calls.fetch_add(1, Ordering::Relaxed);
    if headers.get("metadata-flavor").and_then(|v| v.to_str().ok()) != Some("Google") {
        return (StatusCode::FORBIDDEN, Json(json!({})));
    }
    (
        StatusCode::OK,
        Json(json!({ "access_token": TOKEN, "expires_in": 3599 })),
    )
}

fn signed_in(headers: &HeaderMap) -> bool {
    headers.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {TOKEN}"))
}

fn refusal(status: StatusCode, message: &str) -> (StatusCode, Json<Value>) {
    (
        status,
        Json(json!({ "error": { "code": status.as_u16(), "message": message } })),
    )
}

async fn access(
    State(seen): State<Arc<Seen>>,
    headers: HeaderMap,
    Path((project, name, version)): Path<(String, String, String)>,
) -> (StatusCode, Json<Value>) {
    if !signed_in(&headers) {
        return refusal(StatusCode::UNAUTHORIZED, "no credentials");
    }
    *seen.quota_project.lock().unwrap() = headers
        .get("x-goog-user-project")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    assert_eq!(
        (project.as_str(), version.as_str()),
        ("acme-support", "latest:access")
    );
    match name.as_str() {
        // "s3cret value\n", as `echo ... | gcloud secrets create` saves it.
        "support_mailbox" => (
            StatusCode::OK,
            Json(json!({ "payload": { "data": "czNjcmV0IHZhbHVlCg==" } })),
        ),
        "locked" => refusal(
            StatusCode::FORBIDDEN,
            "Permission 'secretmanager.versions.access' denied for resource 'projects/acme-support/secrets/locked/versions/latest'",
        ),
        _ => refusal(StatusCode::NOT_FOUND, "Secret not found"),
    }
}

async fn list(
    headers: HeaderMap,
    Query(q): Query<Vec<(String, String)>>,
) -> (StatusCode, Json<Value>) {
    if !signed_in(&headers) {
        return refusal(StatusCode::UNAUTHORIZED, "no credentials");
    }
    let page = q
        .iter()
        .find(|(k, _)| k == "pageToken")
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    // The token holds `+`, `/` and `=`, which a query must encode.
    let body = if page.is_empty() {
        json!({ "secrets": [{ "name": "projects/123/secrets/support_mailbox" }], "nextPageToken": "t+w/o=" })
    } else if page == "t+w/o=" {
        json!({ "secrets": [{ "name": "projects/123/secrets/search-api-key" }] })
    } else {
        return refusal(StatusCode::BAD_REQUEST, "bad page token");
    };
    (StatusCode::OK, Json(body))
}

/// Starts the stand-in and answers its addresses.
async fn stand_in() -> (Endpoints, Arc<Seen>) {
    let seen = Arc::new(Seen::default());
    let app = Router::new()
        .route("/token", post(token))
        .route("/metadata", get(metadata))
        .route(
            "/v1/projects/{project}/secrets/{name}/versions/{version}",
            get(access),
        )
        .route("/v1/projects/{project}/secrets", get(list))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let endpoints = Endpoints {
        secret_manager: base.clone(),
        oauth_token: format!("{base}/token"),
        metadata_token: format!("{base}/metadata"),
    };
    (endpoints, seen)
}

fn user() -> Credentials {
    Credentials::User {
        client_id: "client.apps.googleusercontent.com".into(),
        client_secret: Secret::new("client-secret-value"),
        refresh_token: Secret::new(REFRESH),
        quota_project: None,
    }
}

#[tokio::test]
async fn reads_the_latest_version_as_a_person() {
    let (endpoints, seen) = stand_in().await;
    let store = GoogleStore::new("acme-support", user()).with_endpoints(endpoints);
    for _ in 0..3 {
        let secret = store.read("support_mailbox").await.unwrap();
        assert_eq!(secret.expose(), VALUE, "the trailing newline is dropped");
    }
    assert_eq!(
        seen.token_calls.load(Ordering::Relaxed),
        1,
        "the token is reused"
    );
    assert_eq!(
        seen.quota_project.lock().unwrap().as_deref(),
        Some("acme-support"),
        "a person's calls are billed to the project"
    );
}

#[tokio::test]
async fn reads_as_the_machine_on_google_cloud() {
    let (endpoints, seen) = stand_in().await;
    let store =
        GoogleStore::new("acme-support", Credentials::MetadataServer).with_endpoints(endpoints);
    assert_eq!(store.read("support_mailbox").await.unwrap().expose(), VALUE);
    assert_eq!(seen.metadata_calls.load(Ordering::Relaxed), 1);
    assert_eq!(seen.token_calls.load(Ordering::Relaxed), 0);
    assert_eq!(*seen.quota_project.lock().unwrap(), None);
}

#[tokio::test]
async fn missing_refused_and_bad_names_are_told_apart() {
    let (endpoints, _) = stand_in().await;
    let store = GoogleStore::new("acme-support", user()).with_endpoints(endpoints);
    let err = store.read("absent").await.unwrap_err();
    assert!(
        matches!(err, Error::NotFound(ref n) if n == "absent"),
        "{err}"
    );

    let err = store.read("locked").await.unwrap_err();
    assert!(matches!(err, Error::Store(_)), "{err}");
    assert!(
        err.to_string().contains("403") && err.to_string().contains("versions.access"),
        "{err}"
    );

    // A name that could change the path is refused before any call.
    let err = store.read("../other").await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
}

#[tokio::test]
async fn lists_names_across_pages() {
    let (endpoints, _) = stand_in().await;
    let store = GoogleStore::new("acme-support", user()).with_endpoints(endpoints);
    assert_eq!(
        store.names().await.unwrap(),
        ["support_mailbox", "search-api-key"]
    );
}

#[tokio::test]
async fn a_refused_sign_in_says_how_to_sign_in_and_shows_no_secret() {
    let (mut endpoints, _) = stand_in().await;
    endpoints.oauth_token = format!("{}/nowhere", endpoints.secret_manager);
    let store = GoogleStore::new("acme-support", user()).with_endpoints(endpoints);
    let err = store.read("support_mailbox").await.unwrap_err();
    let shown = format!("{err} {err:?}");
    assert!(
        shown.contains("gcloud auth application-default login"),
        "{shown}"
    );
    for value in [REFRESH, "client-secret-value", TOKEN, VALUE] {
        assert!(!shown.contains(value), "{shown}");
    }
}

/// Writes `text` to a new file in the temporary directory with `mode`.
fn file(text: &str, mode: u32) -> std::path::PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("coffer-google-{}-{n}", std::process::id()));
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    path
}

#[tokio::test]
async fn reads_a_persons_credentials_file_and_refuses_key_files() {
    let signed_in = json!({
        "type": "authorized_user", "client_id": "c", "client_secret": "s",
        "refresh_token": REFRESH, "quota_project_id": "billing-project",
    })
    .to_string();
    let path = file(&signed_in, 0o600);
    let creds = Credentials::from_file(&path).await.unwrap();
    assert!(matches!(
        creds,
        Credentials::User { ref quota_project, .. } if quota_project.as_deref() == Some("billing-project")
    ));

    let open = file(&signed_in, 0o644);
    let err = Credentials::from_file(&open).await.err().unwrap();
    assert!(err.to_string().contains("chmod 600"), "{err}");

    let key = file(
        r#"{"type": "service_account", "private_key": "-----BEGIN"}"#,
        0o600,
    );
    let err = Credentials::from_file(&key).await.err().unwrap();
    assert!(err.to_string().contains("not supported"), "{err}");
    assert!(!err.to_string().contains("BEGIN"), "{err}");

    let junk = file("refresh_token = 1//not json", 0o600);
    let err = Credentials::from_file(&junk).await.err().unwrap();
    assert!(!err.to_string().contains("1//not"), "{err}");
    for p in [path, open, key, junk] {
        std::fs::remove_file(p).unwrap();
    }
}
