//! The broker's proxy (control-plane RFC 0070, step 4): the only way out
//! of a sandbox whose code holds a stand-in token in place of a
//! connection's key, such as an Activepieces piece.
//!
//! The code in the sandbox is someone else's, so it is never given the
//! key. It is given [`Proxy::stand_in`], an address to send everything
//! through ([`Proxy::address`]) and an authority to trust
//! ([`Proxy::certificate`]). The proxy then holds the rules a manifest's
//! engine holds:
//!
//! - **Only the connector's hosts, only HTTPS.** A tunnel (`CONNECT`) is
//!   opened only to one of them on port 443, and a request sent to the
//!   proxy itself, as axios sends one, only when it names an `https://`
//!   address on one of them; anything else is refused.
//! - **The key only where the provider says.** Inside the tunnel the
//!   proxy ends TLS with a certificate for that host, signed by an
//!   authority made for this proxy alone, limited by name constraints to
//!   the connector's hosts, whose private key is dropped once the
//!   certificates are made. The stand-in is replaced by the key only in
//!   the provider's place (the bearer token, its header or its query
//!   parameter). Anywhere else it stays a stand-in, so a piece cannot have
//!   a service echo the key back by putting the stand-in in a body.
//! - **The key never comes back.** The service is asked for answers
//!   without compression, and every occurrence of the key in an answer's
//!   headers and body becomes the stand-in.
//! - **What it saw** is kept, without the key, for recordings and the
//!   audit ([`Proxy::seen`]).
//!
//! A proxy serves one call: it is started for it and dropped after, which
//! stops it and forgets the key.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{ACCEPT_ENCODING, HOST, HeaderMap, HeaderName, HeaderValue};
use hyper::upgrade::OnUpgrade;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, GeneralSubtree, IsCa,
    KeyPair, KeyUsagePurpose, NameConstraints,
};
use reqwest::Url;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio_rustls::TlsAcceptor;

use crate::manifest::{Provider, SignIn};

/// The most bytes of a request's or an answer's body.
pub const MAX_BODY: usize = 32 << 20;

/// Headers that belong to one connection, never passed on.
const HOP_BY_HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "host",
    "content-length",
];

/// One request the sandbox sent, as it sent it: with the stand-in, never
/// the key.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub method: String,
    pub url: String,
    /// The service's answer, or the proxy's own when it refused.
    pub status: u16,
}

/// A running proxy, stopped when dropped.
pub struct Proxy {
    address: SocketAddr,
    certificate: String,
    stand_in: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    task: JoinHandle<()>,
}

/// What every tunnel shares.
struct Inner {
    connector: String,
    sign_in: SignIn,
    key: String,
    stand_in: String,
    /// One TLS acceptor per host, each with that host's certificate.
    acceptors: BTreeMap<String, TlsAcceptor>,
    /// Where requests go instead of the hosts themselves: a stand-in on
    /// this machine, as a person may set a connection's base to one.
    instead: Option<Url>,
    client: reqwest::Client,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Proxy {
    /// Starts a proxy on 127.0.0.1 for one call of `connector`, whose
    /// requests may reach `hosts` and carry `key` where `provider` says.
    /// `instead` sends them to a private address in place of the hosts,
    /// for a stand-in on this machine.
    pub async fn start(
        connector: &str,
        provider: &Provider,
        hosts: &[String],
        key: &str,
        instead: Option<Url>,
    ) -> Result<Proxy, String> {
        if matches!(provider.sign_in, SignIn::Native) {
            return Err(format!("{connector} is native: its program signs in"));
        }
        // A manifest may describe a host in words ("the account's
        // server"); only real names can be tunnelled to.
        let hosts: Vec<String> = hosts
            .iter()
            .map(|h| h.to_ascii_lowercase())
            .filter(|h| is_host_name(h))
            .collect();
        if hosts.is_empty() {
            return Err(format!("{connector} names no host to reach"));
        }
        if let Some(u) = &instead
            && !u.host_str().is_some_and(crate::engine::private)
        {
            return Err(format!(
                "{connector}: {u} is not on this machine or a private network"
            ));
        }
        let (certificate, acceptors) = authority(connector, &hosts)?;
        let stand_in = stand_in()?;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let client = reqwest::Client::builder()
            .user_agent("fella-proxy")
            .timeout(Duration::from_secs(60))
            // A redirect goes back to the sandbox, whose next request comes
            // through here and is checked as any other.
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|e| format!("an HTTP client: {e}"))?;
        let inner = Arc::new(Inner {
            connector: connector.to_string(),
            sign_in: provider.sign_in.clone(),
            key: key.to_string(),
            stand_in: stand_in.clone(),
            acceptors,
            instead,
            client,
            seen: seen.clone(),
        });
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("the proxy's port: {e}"))?;
        let address = listener
            .local_addr()
            .map_err(|e| format!("the proxy's address: {e}"))?;
        let task = tokio::spawn(async move {
            // The tunnels live in a set this task owns, so stopping the
            // task stops every tunnel with it.
            let mut tunnels = JoinSet::new();
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                tunnels.spawn(connection(stream, inner.clone()));
                while tunnels.try_join_next().is_some() {}
            }
        });
        Ok(Proxy {
            address,
            certificate,
            stand_in,
            seen,
            task,
        })
    }

    /// The proxy's address, for `HTTPS_PROXY`.
    pub fn address(&self) -> String {
        format!("http://{}", self.address)
    }

    /// The authority's certificate (PEM) the sandbox trusts.
    pub fn certificate(&self) -> &str {
        &self.certificate
    }

    /// The token the sandbox is given in place of the key.
    pub fn stand_in(&self) -> &str {
        &self.stand_in
    }

    /// Every request so far, in order.
    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A DNS name: letters, digits, `-` and `.`, as a certificate can name.
fn is_host_name(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && h.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// A random token, so no two calls share one.
fn stand_in() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("a stand-in token: {e}"))?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("fella-stand-in-{hex}"))
}

/// An authority for these hosts alone, its certificate (PEM), and a TLS
/// acceptor per host with a certificate it signed. Its private key is
/// dropped when this returns: nothing can sign another certificate.
fn authority(
    connector: &str,
    hosts: &[String],
) -> Result<(String, BTreeMap<String, TlsAcceptor>), String> {
    let cert = |e: rcgen::Error| format!("the proxy's certificate: {e}");
    let ca_key = KeyPair::generate().map_err(cert)?;
    let mut ca = CertificateParams::new(Vec::<String>::new()).map_err(cert)?;
    ca.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    ca.distinguished_name
        .push(DnType::CommonName, format!("fella proxy for {connector}"));
    ca.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    // Even trusted, it vouches for these hosts and nothing else.
    ca.name_constraints = Some(NameConstraints {
        permitted_subtrees: hosts.iter().cloned().map(GeneralSubtree::DnsName).collect(),
        excluded_subtrees: Vec::new(),
    });
    let ca_cert = ca.self_signed(&ca_key).map_err(cert)?;
    let mut acceptors = BTreeMap::new();
    for host in hosts {
        let key = KeyPair::generate().map_err(cert)?;
        let mut params = CertificateParams::new(vec![host.clone()]).map_err(cert)?;
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let leaf = params.signed_by(&key, &ca_cert, &ca_key).map_err(cert)?;
        let der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
        // ring, as reqwest uses here. rustls marks it deprecated for want
        // of post-quantum key exchange, which this hop, from the sandbox
        // to this machine's loopback, does not need.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("TLS: {e}"))?
            .with_no_client_auth()
            .with_single_cert(vec![leaf.der().clone()], der)
            .map_err(|e| format!("TLS: {e}"))?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        acceptors.insert(host.clone(), TlsAcceptor::from(Arc::new(config)));
    }
    Ok((ca_cert.pem(), acceptors))
}

/// One connection from the sandbox, served as HTTP/1.1. A `CONNECT` to a
/// listed host on 443 opens a tunnel, served in this same task once the
/// connection is handed over. A request naming an `https://` address on a
/// listed host, as axios sends one through a proxy, is sent on as it is:
/// both hops are on this machine, and the service is reached over HTTPS.
async fn connection(stream: TcpStream, inner: Arc<Inner>) {
    // Where the service leaves a tunnel to open once its answer is sent.
    let tunnel: Arc<Mutex<Option<(OnUpgrade, String)>>> = Arc::default();
    let slot = tunnel.clone();
    let outer_inner = inner.clone();
    // `service_fn` turns a function of a request into hyper's service;
    // each request on the connection is one call of it.
    let service = hyper::service::service_fn(move |req| {
        let inner = outer_inner.clone();
        let slot = slot.clone();
        async move { Ok::<_, Infallible>(outer(req, &inner, &slot).await) }
    });
    let _ = hyper::server::conn::http1::Builder::new()
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades()
        .await;
    let opened = tunnel.lock().ok().and_then(|mut t| t.take());
    if let Some((upgrade, host)) = opened
        && let Ok(upgraded) = upgrade.await
    {
        inside(TokioIo::new(upgraded), host, inner).await;
    }
}

/// A request to the proxy itself: a tunnel asked for, or a request to
/// send on.
async fn outer(
    mut req: Request<Incoming>,
    inner: &Arc<Inner>,
    tunnel: &Mutex<Option<(OnUpgrade, String)>>,
) -> Response<Full<Bytes>> {
    if req.method() == Method::CONNECT {
        let target = req
            .uri()
            .authority()
            .map(|a| a.as_str().to_string())
            .unwrap_or_default();
        let host = match connect_target(&target) {
            Ok(host) if inner.acceptors.contains_key(&host) => host,
            Ok(host) => {
                inner.saw("CONNECT", &format!("https://{host}"), 403);
                return refusal(
                    StatusCode::FORBIDDEN,
                    &format!("{host} is not one of {}'s hosts", inner.connector),
                );
            }
            Err(why) => {
                inner.saw("CONNECT", &format!("https://{target}"), 403);
                return refusal(StatusCode::FORBIDDEN, &why);
            }
        };
        if let Ok(mut t) = tunnel.lock() {
            *t = Some((hyper::upgrade::on(&mut req), host));
        }
        return Response::new(Full::new(Bytes::new()));
    }
    let uri = req.uri().clone();
    let host = uri.host().unwrap_or("").to_ascii_lowercase();
    let listed = uri.scheme_str() == Some("https")
        && uri.port_u16().is_none_or(|p| p == 443)
        && inner.acceptors.contains_key(&host);
    if !listed {
        inner.saw(req.method().as_str(), &uri.to_string(), 403);
        let why = if uri.scheme_str() == Some("https") {
            format!("{host} is not one of {}'s hosts", inner.connector)
        } else {
            "only HTTPS: a CONNECT tunnel, or a request for an https:// address".into()
        };
        return refusal(StatusCode::FORBIDDEN, &why);
    }
    forward(req, &host, inner).await
}

/// A tunnel to `host`: TLS ended with its certificate, then each request
/// inside sent on.
async fn inside(io: TokioIo<hyper::upgrade::Upgraded>, host: String, inner: Arc<Inner>) {
    let Some(acceptor) = inner.acceptors.get(&host) else {
        return;
    };
    let Ok(tls) = acceptor.accept(io).await else {
        return;
    };
    let service = hyper::service::service_fn(move |req| {
        let inner = inner.clone();
        let host = host.clone();
        async move { Ok::<_, Infallible>(forward(req, &host, &inner).await) }
    });
    let _ = hyper::server::conn::http1::Builder::new()
        .serve_connection(TokioIo::new(tls), service)
        .await;
}

/// The host a `CONNECT host:443` names, or why it is refused.
fn connect_target(target: &str) -> Result<String, String> {
    match target.rsplit_once(':') {
        Some((host, "443")) if !host.is_empty() => Ok(host.to_ascii_lowercase()),
        _ => Err(format!("{target} is not a host on port 443")),
    }
}

/// The proxy's own answer when it refuses.
fn refusal(status: StatusCode, why: &str) -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(Bytes::from(format!("fella's proxy: {why}"))));
    *r.status_mut() = status;
    r
}

impl Inner {
    fn saw(&self, method: &str, url: &str, status: u16) {
        if let Ok(mut seen) = self.seen.lock() {
            seen.push(Seen {
                method: method.to_string(),
                url: url.to_string(),
                status,
            });
        }
    }
}

/// A request inside a tunnel to `host`: sent on with the key in its
/// place, answered without it.
async fn forward(req: Request<Incoming>, host: &str, inner: &Inner) -> Response<Full<Bytes>> {
    let method = req.method().to_string();
    let path = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "/".into());
    let shown = format!("https://{host}{path}");
    let (status, answer) = match send(req, host, &path, inner).await {
        Ok(r) => (r.status().as_u16(), r),
        Err((status, why)) => (status.as_u16(), refusal(status, &why)),
    };
    inner.saw(&method, &shown, status);
    answer
}

type Refusal = (StatusCode, String);

async fn send(
    req: Request<Incoming>,
    host: &str,
    path: &str,
    inner: &Inner,
) -> Result<Response<Full<Bytes>>, Refusal> {
    let (parts, body) = req.into_parts();
    let forbidden = |why: String| (StatusCode::FORBIDDEN, why);
    // The request names the host the tunnel was opened to, or none.
    if let Some(named) = parts.headers.get(HOST).and_then(|h| h.to_str().ok()) {
        let named = named.split(':').next().unwrap_or("").to_ascii_lowercase();
        if named != host {
            return Err(forbidden(format!("the tunnel is to {host}, not {named}")));
        }
    }
    if !path.starts_with('/') {
        return Err((StatusCode::BAD_REQUEST, "a path starts with /".into()));
    }
    let origin = match &inner.instead {
        Some(u) => u.origin().ascii_serialization(),
        None => format!("https://{host}"),
    };
    let mut url = Url::parse(&format!("{origin}{path}"))
        .map_err(|_| (StatusCode::BAD_REQUEST, "not an address".to_string()))?;
    let mut headers = HeaderMap::new();
    for (name, value) in &parts.headers {
        if !HOP_BY_HOP.contains(&name.as_str()) {
            headers.append(name.clone(), value.clone());
        }
    }
    match &inner.sign_in {
        SignIn::Bearer | SignIn::OAuth2(_) => swap(&mut headers, "authorization", "Bearer ", inner),
        SignIn::ApiKey { header, prefix } => swap(&mut headers, header, prefix, inner),
        SignIn::QueryKey { parameter } => swap_query(&mut url, parameter, inner),
        // Refused when the proxy starts.
        SignIn::Native => {}
    }
    // Asked plainly, so that the key is found in an answer that carries it.
    headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));
    let body = Limited::new(body, MAX_BODY)
        .collect()
        .await
        .map_err(|_| {
            (
                StatusCode::PAYLOAD_TOO_LARGE,
                "the request is too large".into(),
            )
        })?
        .to_bytes();
    let mut reply = inner
        .client
        .request(parts.method, url)
        .headers(headers)
        .body(body)
        .send()
        .await
        // Never with the address, which may hold a query's key.
        .map_err(|e| {
            (
                StatusCode::BAD_GATEWAY,
                format!("reaching {host}: {}", e.without_url()),
            )
        })?;
    let mut answer = Vec::new();
    while let Some(chunk) = reply.chunk().await.map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            format!("reading {host}: {}", e.without_url()),
        )
    })? {
        answer.extend_from_slice(&chunk);
        if answer.len() > MAX_BODY {
            return Err((
                StatusCode::BAD_GATEWAY,
                format!("{host}'s answer is too large"),
            ));
        }
    }
    let mut out = Response::new(Full::new(Bytes::from(scrub(
        &answer,
        inner.key.as_bytes(),
        inner.stand_in.as_bytes(),
    ))));
    *out.status_mut() = reply.status();
    for (name, value) in reply.headers() {
        if HOP_BY_HOP.contains(&name.as_str()) {
            continue;
        }
        let clean = scrub(
            value.as_bytes(),
            inner.key.as_bytes(),
            inner.stand_in.as_bytes(),
        );
        if let Ok(v) = HeaderValue::from_bytes(&clean) {
            out.headers_mut().append(name.clone(), v);
        }
    }
    Ok(out)
}

/// Puts the key in header `name` when it holds `prefix` and the stand-in.
fn swap(headers: &mut HeaderMap, name: &str, prefix: &str, inner: &Inner) {
    let Ok(name) = HeaderName::from_bytes(name.as_bytes()) else {
        return;
    };
    let wanted = format!("{prefix}{}", inner.stand_in);
    let holds = headers
        .get(&name)
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(wanted.as_bytes()));
    if holds && let Ok(v) = HeaderValue::from_str(&format!("{prefix}{}", inner.key)) {
        headers.insert(name, v);
    }
}

/// Puts the key in query parameter `name` when it holds the stand-in.
fn swap_query(url: &mut Url, name: &str, inner: &Inner) {
    if url.query().is_none() {
        return;
    }
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| {
            let v = if k == name && v == inner.stand_in.as_str() {
                inner.key.clone()
            } else {
                v.into_owned()
            };
            (k.into_owned(), v)
        })
        .collect();
    url.query_pairs_mut().clear().extend_pairs(pairs);
}

/// `bytes` with every occurrence of `key` made `stand_in`.
fn scrub(bytes: &[u8], key: &[u8], stand_in: &[u8]) -> Vec<u8> {
    if key.is_empty() {
        return bytes.to_vec();
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(key) {
            out.extend_from_slice(stand_in);
            i += key.len();
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_connect_to_port_443_opens_a_tunnel() {
        assert_eq!(
            connect_target("API.svc.example:443"),
            Ok("api.svc.example".to_string())
        );
        for target in ["api.svc.example:80", "api.svc.example", ":443"] {
            assert!(connect_target(target).is_err(), "{target}");
        }
    }

    #[test]
    fn the_key_in_an_answer_becomes_the_stand_in() {
        assert_eq!(
            scrub(b"a KEY and KEYKEY", b"KEY", b"stand-in"),
            b"a stand-in and stand-instand-in".to_vec()
        );
        assert_eq!(scrub(b"nothing", b"KEY", b"s"), b"nothing".to_vec());
    }

    #[test]
    fn only_host_names_are_tunnelled_to() {
        assert!(is_host_name("api.svc.example"));
        for h in ["the account's server", "", "a..b", "*.svc.example", "a b"] {
            assert!(!is_host_name(h), "{h}");
        }
    }
}
