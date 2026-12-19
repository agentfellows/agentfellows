//! OAuth 2's authorization code with PKCE (RFC 7636): the address a person
//! approves on, exchanging the code the service sends back for tokens,
//! refreshing them before they expire, and revoking them.
//!
//! The program that links this is the only one that sees the tokens; the
//! person's browser sees the service's page and a one-time code, which is
//! useless without the verifier this program keeps.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::manifest::OAuth2;

/// A connection's tokens, kept as one secret.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Tokens {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// When the access token stops working, in seconds since 1970.
    #[serde(default)]
    pub expires_at: Option<u64>,
    /// The scopes the service granted, which may be fewer than asked.
    #[serde(default)]
    pub scope: Option<String>,
    /// The registered app they were issued to, the only one that can
    /// refresh them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

// Written by hand so a token never prints when the struct is formatted.
impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("expires_at", &self.expires_at)
            .field("scope", &self.scope)
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

impl Tokens {
    /// Whether the access token runs out within `margin` seconds.
    pub fn expiring(&self, margin: u64) -> bool {
        self.expires_at.is_some_and(|at| now() + margin >= at)
    }
}

impl std::fmt::Debug for Started {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Started")
            .field("url", &self.url.as_str())
            .finish_non_exhaustive()
    }
}

/// A sign-in begun: the address to open, and what to keep until the
/// service sends the person back.
pub struct Started {
    pub url: Url,
    /// Matches the answer to this sign-in; it is in the address.
    pub state: String,
    /// Proves the code was asked for by this program; never leaves it.
    pub verifier: String,
}

/// The registered app the service knows: its id, and its secret when it
/// has one (a desktop client's is not a secret, but some services ask
/// for it).
#[derive(Clone, Copy)]
pub struct Client<'a> {
    pub id: &'a str,
    pub secret: Option<&'a str>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

/// 32 random bytes, base64url.
fn random() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("no randomness: {e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// The address a person approves on, asking for `scopes` and coming back
/// to `redirect`.
pub fn start(
    provider: &OAuth2,
    client: Client,
    scopes: &[String],
    redirect: &str,
) -> Result<Started, String> {
    start_with(provider, client, scopes, redirect, &BTreeMap::new())
}

/// The same, with `extra` parameters on the approval page, such as a
/// connector's pick asking the service to let the person choose a place.
pub fn start_with(
    provider: &OAuth2,
    client: Client,
    scopes: &[String],
    redirect: &str,
    extra: &BTreeMap<String, String>,
) -> Result<Started, String> {
    let verifier = random()?;
    let state = random()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = Url::parse(&provider.authorize).map_err(|_| {
        format!(
            "the approval page {:?} is not an address",
            provider.authorize
        )
    })?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("response_type", "code")
            .append_pair("client_id", client.id)
            .append_pair("redirect_uri", redirect)
            .append_pair("scope", &scopes.join(" "))
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        for (k, v) in &provider.extra_authorize {
            q.append_pair(k, v);
        }
        if let Some(r) = &provider.resource {
            q.append_pair("resource", r);
        }
        for (k, v) in extra {
            q.append_pair(k, v);
        }
    }
    Ok(Started {
        url,
        state,
        verifier,
    })
}

/// The tokens for the `code` the service sent back.
pub async fn exchange(
    http: &reqwest::Client,
    provider: &OAuth2,
    client: Client<'_>,
    code: &str,
    verifier: &str,
    redirect: &str,
) -> Result<Tokens, String> {
    let mut form = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("code_verifier", verifier),
        ("redirect_uri", redirect),
        ("client_id", client.id),
    ];
    if let Some(secret) = client.secret {
        form.push(("client_secret", secret));
    }
    if let Some(r) = &provider.resource {
        form.push(("resource", r));
    }
    tokens(http, &provider.token, &form, client.id, None).await
}

/// New tokens from the refresh token; the refresh token is kept when the
/// service sends no new one.
pub async fn refresh(
    http: &reqwest::Client,
    provider: &OAuth2,
    client: Client<'_>,
    old: &Tokens,
) -> Result<Tokens, String> {
    let refresh = old
        .refresh_token
        .as_deref()
        .ok_or("no refresh token: sign in again")?;
    let mut form = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("client_id", client.id),
    ];
    if let Some(secret) = client.secret {
        form.push(("client_secret", secret));
    }
    if let Some(r) = &provider.resource {
        form.push(("resource", r));
    }
    tokens(http, &provider.token, &form, client.id, Some(old)).await
}

/// Asks the service to forget the tokens, where it has a way to.
pub async fn revoke(http: &reqwest::Client, provider: &OAuth2, t: &Tokens) -> Result<(), String> {
    let Some(at) = &provider.revoke else {
        return Ok(());
    };
    let token = t.refresh_token.as_deref().unwrap_or(&t.access_token);
    let resp = http
        .post(at)
        .form(&[("token", token)])
        .send()
        .await
        .map_err(|e| format!("revoking: {}", e.without_url()))?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(format!("revoking: the service answered {}", resp.status()))
    }
}

async fn tokens(
    http: &reqwest::Client,
    url: &str,
    form: &[(&str, &str)],
    client_id: &str,
    old: Option<&Tokens>,
) -> Result<Tokens, String> {
    let resp = http
        .post(url)
        .header("Accept", "application/json")
        .form(form)
        .send()
        .await
        .map_err(|e| format!("signing in: {}", e.without_url()))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        // `invalid_grant`: the refresh token was revoked or expired.
        let why = body["error_description"]
            .as_str()
            .or(body["error"].as_str())
            .unwrap_or("no reason given");
        return Err(format!("signing in: {status}: {why}"));
    }
    let access_token = body["access_token"]
        .as_str()
        .ok_or("signing in: no access token in the answer")?
        .to_string();
    Ok(Tokens {
        access_token,
        refresh_token: body["refresh_token"]
            .as_str()
            .map(String::from)
            .or_else(|| old.and_then(|o| o.refresh_token.clone())),
        expires_at: body["expires_in"].as_u64().map(|s| now() + s),
        scope: body["scope"].as_str().map(String::from),
        client_id: Some(client_id.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_tokens_never_shows_a_token() {
        let t = Tokens {
            access_token: "access-secret".into(),
            refresh_token: Some("refresh-secret".into()),
            expires_at: Some(1),
            scope: Some("files".into()),
            client_id: Some("app-1".into()),
        };
        let shown = format!("{t:?} {t:#?}");
        assert!(!shown.contains("access-secret") && !shown.contains("refresh-secret"));
        assert!(shown.contains("app-1"));
    }

    #[test]
    fn the_address_carries_a_challenge_never_the_verifier() {
        let p = OAuth2 {
            authorize: "https://accounts.example/auth".into(),
            token: "https://accounts.example/token".into(),
            revoke: None,
            extra_authorize: [("access_type".to_string(), "offline".to_string())].into(),
            resource: Some("https://mcp.example/mcp".into()),
        };
        let s = start(
            &p,
            Client {
                id: "app-1",
                secret: None,
            },
            &["files".into(), "docs".into()],
            "http://127.0.0.1:7080/v1/oauth/callback",
        )
        .unwrap();
        let q: std::collections::HashMap<_, _> = s.url.query_pairs().into_owned().collect();
        assert_eq!(q["client_id"], "app-1");
        assert_eq!(q["scope"], "files docs");
        assert_eq!(q["state"], s.state);
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["access_type"], "offline");
        assert_eq!(q["resource"], "https://mcp.example/mcp");
        assert_eq!(
            q["code_challenge"],
            URL_SAFE_NO_PAD.encode(Sha256::digest(s.verifier.as_bytes()))
        );
        assert!(!s.url.as_str().contains(&s.verifier));
        assert_ne!(
            start(
                &p,
                Client {
                    id: "app-1",
                    secret: None
                },
                &[],
                "x"
            )
            .unwrap()
            .state,
            s.state
        );
    }
}
