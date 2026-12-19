//! How fella tells a process is ready: something accepts a connection on a
//! TCP port or a Unix socket, or answers an HTTP request with a 2xx. The
//! HTTP check is written by hand over a TCP connection: one GET is all it
//! needs, and it keeps fella free of an HTTP client.

use std::path::PathBuf;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UnixStream};
use tokio::time::timeout;

/// How long one check may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq)]
pub enum Ready {
    /// `tcp://127.0.0.1:5432`: a connection is accepted.
    Tcp(String),
    /// `http://127.0.0.1:8080/health`: a GET answers 2xx.
    Http {
        addr: String,
        host: String,
        path: String,
    },
    /// `unix:///path/to.sock`: a connection is accepted.
    Unix(PathBuf),
}

impl Ready {
    pub fn parse(s: &str) -> Result<Ready, String> {
        if let Some(addr) = s.strip_prefix("tcp://") {
            if !addr.contains(':') {
                return Err(format!("ready {s:?}: write tcp://host:port"));
            }
            return Ok(Ready::Tcp(addr.to_string()));
        }
        if let Some(rest) = s.strip_prefix("http://") {
            let (host, path) = match rest.split_once('/') {
                Some((h, p)) => (h, format!("/{p}")),
                None => (rest, "/".to_string()),
            };
            if host.is_empty() {
                return Err(format!("ready {s:?}: write http://host:port/path"));
            }
            let addr = if host.contains(':') {
                host.to_string()
            } else {
                format!("{host}:80")
            };
            return Ok(Ready::Http {
                addr,
                host: host.to_string(),
                path,
            });
        }
        if let Some(path) = s.strip_prefix("unix://") {
            return Ok(Ready::Unix(PathBuf::from(path)));
        }
        Err(format!(
            "ready {s:?}: use tcp://host:port, http://host:port/path or unix:///path"
        ))
    }

    /// Whether the process answers now.
    pub async fn check(&self) -> bool {
        match self {
            Ready::Tcp(addr) => matches!(
                timeout(CHECK_TIMEOUT, TcpStream::connect(addr)).await,
                Ok(Ok(_))
            ),
            Ready::Unix(path) => matches!(
                timeout(CHECK_TIMEOUT, UnixStream::connect(path)).await,
                Ok(Ok(_))
            ),
            Ready::Http { addr, host, path } => {
                matches!(
                    timeout(CHECK_TIMEOUT, http_ok(addr, host, path)).await,
                    Ok(true)
                )
            }
        }
    }
}

impl std::fmt::Display for Ready {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ready::Tcp(addr) => write!(f, "tcp://{addr}"),
            Ready::Http { host, path, .. } => write!(f, "http://{host}{path}"),
            Ready::Unix(path) => write!(f, "unix://{}", path.display()),
        }
    }
}

async fn http_ok(addr: &str, host: &str, path: &str) -> bool {
    let Ok(mut stream) = TcpStream::connect(addr).await else {
        return false;
    };
    let ask = format!("GET {path} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    if stream.write_all(ask.as_bytes()).await.is_err() {
        return false;
    }
    // The status line is enough: "HTTP/1.1 200 OK".
    let mut head = [0u8; 32];
    let n = stream.read(&mut head).await.unwrap_or(0);
    is_2xx(&String::from_utf8_lossy(&head[..n]))
}

fn is_2xx(status_line: &str) -> bool {
    status_line.starts_with("HTTP/")
        && status_line
            .split_whitespace()
            .nth(1)
            .is_some_and(|code| code.len() == 3 && code.starts_with('2'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_are_written_as_addresses() {
        assert_eq!(
            Ready::parse("tcp://127.0.0.1:5432"),
            Ok(Ready::Tcp("127.0.0.1:5432".into()))
        );
        assert_eq!(
            Ready::parse("http://localhost:7070/api/health"),
            Ok(Ready::Http {
                addr: "localhost:7070".into(),
                host: "localhost:7070".into(),
                path: "/api/health".into()
            })
        );
        assert_eq!(
            Ready::parse("http://example.test").unwrap().to_string(),
            "http://example.test/"
        );
        assert_eq!(
            Ready::parse("unix:///tmp/a.sock"),
            Ok(Ready::Unix("/tmp/a.sock".into()))
        );
        assert!(Ready::parse("tcp://nohost").is_err());
        assert!(
            Ready::parse("ftp://x")
                .unwrap_err()
                .contains("tcp://host:port")
        );
    }

    #[test]
    fn only_a_2xx_answer_is_ready() {
        assert!(is_2xx("HTTP/1.1 200 OK\r\n"));
        assert!(is_2xx("HTTP/1.0 204 No Content"));
        assert!(!is_2xx("HTTP/1.1 503 Service Unavailable"));
        assert!(!is_2xx("garbage"));
    }

    #[tokio::test]
    async fn a_listening_port_is_ready_and_a_closed_one_is_not() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        assert!(Ready::Tcp(addr.clone()).check().await);
        drop(listener);
        assert!(!Ready::Tcp(addr).check().await);
    }
}
