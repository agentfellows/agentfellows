//! Requests to addresses a project names: its webhook tools, shift hook and
//! event endpoint, and the archives its plugins come from.
//!
//! The server stands where its database and agent-workspace are, so an
//! address may lead to them. It reaches public addresses, and of the
//! private ones only those its operator lists. Redirects are not followed
//! by these clients: each place is checked before it is asked.

use std::net::SocketAddr;

use agent_armory::net::{is_public, leads_out};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, Url, redirect::Policy};

/// The clients such requests are sent with. Cloning shares them.
#[derive(Clone, Debug)]
pub struct Outbound {
    /// Connects only to public addresses.
    public: Client,
    /// Connects anywhere: for the addresses in `private`, and the
    /// operator's own settings.
    trusted: Client,
    /// The private addresses a project may name, as [`place`] writes them.
    private: Vec<String>,
    /// Tests serve on 127.0.0.1; nothing else sets this.
    everywhere: bool,
}

/// Finds names as the system does, keeping only public addresses: the
/// client connects to what was checked, so a name that changes between the
/// check and the request leads nowhere.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|a| is_public(a.ip()))
                .collect();
            if found.is_empty() {
                return Err("it has no public address".into());
            }
            let found: Addrs = Box::new(found.into_iter());
            Ok(found)
        })
    }
}

impl Outbound {
    /// Reaches public addresses and the private ones in `private`, such as
    /// `http://localhost:7090`, separated by commas.
    pub fn new(private: &str) -> Result<Outbound, String> {
        let private = private
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(|p| {
                Url::parse(p)
                    .ok()
                    .and_then(|u| place(&u))
                    .ok_or_else(|| format!("{p:?} is not an address such as http://localhost:7090"))
            })
            .collect::<Result<Vec<String>, String>>()?;
        let client = || Client::builder().redirect(Policy::none());
        let built = |b: reqwest::ClientBuilder| b.build().map_err(|e| format!("HTTP client: {e}"));
        Ok(Outbound {
            public: built(client().dns_resolver(std::sync::Arc::new(PublicOnly)))?,
            trusted: built(client())?,
            private,
            everywhere: false,
        })
    }

    /// The same, reaching every address: for tests, which serve on
    /// 127.0.0.1. Nothing else should.
    pub fn everywhere(mut self) -> Outbound {
        self.everywhere = true;
        self
    }

    /// The client for an address the operator set, not a project.
    pub fn trusted(&self) -> &Client {
        &self.trusted
    }

    /// The client for `url`, or why it is not reached.
    pub async fn to(&self, url: &str) -> Result<&Client, String> {
        let url = Url::parse(url).map_err(|_| format!("{url:?} is not an address"))?;
        let place = place(&url).ok_or("only http and https addresses are reached")?;
        if self.everywhere || self.private.contains(&place) {
            return Ok(&self.trusted);
        }
        // An IP address is not looked up, so the client's own check would
        // not see it; and a refusal here says what to do.
        if !leads_out(&url).await {
            return Err(format!(
                "{place} could not be found, or is a private address: the server's operator lists those in FELLA_PRIVATE_ADDRESSES"
            ));
        }
        Ok(&self.public)
    }
}

/// An answer's text, refused when it is over `max` bytes.
pub async fn text(mut answer: reqwest::Response, max: usize) -> Result<String, String> {
    let mut body = Vec::new();
    while let Some(chunk) = answer
        .chunk()
        .await
        .map_err(|e| format!("its answer broke off: {e}"))?
    {
        if body.len() + chunk.len() > max {
            return Err(format!("its answer is over {} MB", max >> 20));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// A URL's host and port, this machine's names written as one.
fn place(url: &Url) -> Option<String> {
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = match url.host_str()? {
        "127.0.0.1" | "[::1]" => "localhost",
        other => other,
    };
    Some(format!("{host}:{}", url.port_or_known_default()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn private_addresses_are_reached_only_when_listed() {
        let o = Outbound::new("http://localhost:7090, http://10.0.0.5").unwrap();
        assert!(o.to("http://127.0.0.1:7090/tools").await.is_ok());
        assert!(o.to("http://10.0.0.5/x").await.is_ok());
        for refused in [
            "http://127.0.0.1:7171/v1/sessions",
            "http://localhost:5432/",
            "http://10.0.0.6/",
            "http://169.254.169.254/latest",
            "http://[::1]:7171/",
            "file:///etc/passwd",
        ] {
            assert!(o.to(refused).await.is_err(), "{refused}");
        }
        assert!(o.to("https://1.1.1.1/").await.is_ok());
        assert!(Outbound::new("localhost").is_err());
    }

    #[tokio::test]
    async fn the_public_client_connects_to_no_private_name() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let o = Outbound::new("").unwrap();
        let sent = o.public.get(format!("http://localhost:{port}/")).send();
        assert!(sent.await.unwrap_err().is_connect());
    }
}
