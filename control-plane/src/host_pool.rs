//! A pool of sandbox hosts started on demand on Hetzner Cloud (RFC 0062,
//! section 4a). A provider profile whose `service_url` is [`POOL_URL`]
//! takes its hosts from here. When its runs wait and every host is full,
//! the pool starts a server, up to its ceiling; when a host has been idle
//! into the last minutes of the hour Hetzner bills it for, it is deleted,
//! down to the floor. Never with a session on it.
//!
//! Each host serves agent-workspace over HTTPS with a certificate the
//! server's own authority signs for its address, reserved before the
//! server is made, and takes a key of its own, derived from a secret only
//! the server holds. The pool is the server's, one for every project.
//!
//! A host holds no model key (section 4b): its agent-workspace calls the
//! model through the server's relay, `/v1/model`, with a second key of the
//! host's own, which works only while the host is the pool's.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use deadpool_postgres::Pool;
use hmac::{Hmac, Mac};
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, KeyPair, SanType};
use sha2::Sha256;
use tokio_postgres::GenericClient;

use crate::error::Error;
use crate::hetzner::{Hetzner, NewServer};

/// The `service_url` of a profile whose hosts are the pool's.
pub const POOL_URL: &str = "pool:hetzner";

/// A run's reason while it waits for a pool host to start.
pub const WAITING: &str = "waiting for a sandbox host to start";

/// The label every pool server carries, its value the pool's name.
const LABEL: &str = "agentfellows-pool";

/// How long a new host has to answer before it is deleted and another made.
const START_WITHIN: chrono::Duration = chrono::Duration::minutes(10);

/// An idle host is deleted in the last minutes of each hour it is billed
/// for: sooner saves nothing, later starts another hour.
const DELETE_AFTER_MINUTE: i64 = 50;

/// The pool's settings, the operator's, read when the server starts.
#[derive(Clone, Debug)]
pub struct Config {
    pub token: String,
    /// Hetzner's API, or a stand-in in tests.
    pub api: String,
    pub server_type: String,
    pub location: String,
    pub image: String,
    /// The names of SSH keys in the Hetzner project put on each host, for
    /// an operator to look inside one that does not answer.
    pub ssh_keys: Vec<String>,
    pub min: usize,
    pub max: usize,
    /// The runs one host takes at once.
    pub runs_per_host: usize,
    /// The pool's name, the label its servers carry.
    pub name: String,
    /// Where the authority and the key secret are kept.
    pub dir: PathBuf,
    /// The port each host serves on, and how: `https`, or `http` for a
    /// test's stand-in host, which has no certificate.
    pub port: u16,
    pub scheme: String,
    /// The agent-workspace image each host runs, with its sandboxes' images
    /// under the same registry and version.
    pub registry: String,
    pub version: String,
    /// The user and read-only token each host signs in to the registry
    /// with, for private images; none for public ones.
    pub registry_login: Option<(String, String)>,
    /// Whether each host installs Claude Code from npm into its image. No
    /// image of ours holds it, since it is Anthropic's: off unless asked for.
    pub claude_code: bool,
    /// Where each host's agent-workspace calls the model: the server's
    /// relay, `/v1/model` beside `FELLA_TOOLS_URL`.
    pub relay_url: String,
}

impl Config {
    /// The settings from `var`, the environment; none when there is no
    /// token, and an error for a setting that is wrong.
    pub fn from(var: impl Fn(&str) -> Option<String>) -> Result<Option<Config>, Error> {
        let Some(token) = var("FELLA_HETZNER_TOKEN").filter(|t| !t.trim().is_empty()) else {
            return Ok(None);
        };
        let number = |name: &str, default: usize| -> Result<usize, Error> {
            match var(name) {
                Some(v) => v
                    .trim()
                    .parse()
                    .map_err(|_| Error::Invalid(format!("{name} is a whole number, not {v:?}"))),
                None => Ok(default),
            }
        };
        let need = |name: &str| -> Result<String, Error> {
            var(name).filter(|v| !v.trim().is_empty()).ok_or_else(|| {
                Error::Invalid(format!("FELLA_HETZNER_TOKEN is set: set {name} too"))
            })
        };
        let (min, max) = (number("FELLA_HOSTS_MIN", 0)?, number("FELLA_HOSTS_MAX", 3)?);
        if max == 0 || min > max {
            return Err(Error::Invalid(format!(
                "FELLA_HOSTS_MIN ({min}) is at most FELLA_HOSTS_MAX ({max}), which is at least 1"
            )));
        }
        let home = var("HOME").unwrap_or_else(|| "/".into());
        Ok(Some(Config {
            token: token.trim().to_string(),
            api: var("FELLA_HETZNER_API").unwrap_or_else(|| crate::hetzner::API.into()),
            // Four cores and 8 GB, for four runs, and offered in Hetzner's
            // European locations: cpx31 is no longer, and cx33 is often
            // sold out.
            server_type: var("FELLA_HETZNER_TYPE").unwrap_or_else(|| "cpx32".into()),
            location: var("FELLA_HETZNER_LOCATION").unwrap_or_else(|| "fsn1".into()),
            image: var("FELLA_HETZNER_IMAGE").unwrap_or_else(|| "ubuntu-24.04".into()),
            ssh_keys: var("FELLA_HETZNER_SSH_KEYS")
                .unwrap_or_default()
                .split(',')
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
                .collect(),
            min,
            max,
            runs_per_host: number("FELLA_HOST_RUNS", 4)?.max(1),
            name: var("FELLA_POOL_NAME").unwrap_or_else(|| "agentfellows".into()),
            dir: var("FELLA_POOL_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| Path::new(&home).join(".fella/pool")),
            port: 7171,
            scheme: "https".into(),
            registry: var("FELLA_HOST_REGISTRY").unwrap_or_else(|| "ghcr.io/agentfellows".into()),
            version: need("FELLA_HOST_VERSION")?,
            registry_login: match (
                var("FELLA_HOST_REGISTRY_USER").filter(|v| !v.trim().is_empty()),
                var("FELLA_HOST_REGISTRY_TOKEN").filter(|v| !v.trim().is_empty()),
            ) {
                // Both go into the host's startup script: plain words only.
                (Some(user), Some(token)) if plain(&user) && plain(&token) => {
                    Some((user.trim().into(), token.trim().into()))
                }
                (Some(_), Some(_)) => {
                    return Err(Error::Invalid(
                        "FELLA_HOST_REGISTRY_USER and FELLA_HOST_REGISTRY_TOKEN are letters, digits, -, _ and . only".into(),
                    ));
                }
                (None, None) => None,
                _ => {
                    return Err(Error::Invalid(
                        "set FELLA_HOST_REGISTRY_USER and FELLA_HOST_REGISTRY_TOKEN together, or neither".into(),
                    ));
                }
            },
            claude_code: match var("FELLA_HOST_CLAUDE_CODE").as_deref().map(str::trim) {
                Some("on") => true,
                Some("off") | Some("") | None => false,
                Some(_) => {
                    return Err(Error::Invalid("FELLA_HOST_CLAUDE_CODE is on or off".into()));
                }
            },
            relay_url: relay_url(&need("FELLA_TOOLS_URL")?)?,
        }))
    }
}

/// Letters, digits, `-`, `_` and `.`, nothing else, and not empty.
fn plain(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// The relay's address from the tools' (`FELLA_TOOLS_URL`), which the
/// hosts reach already: an `https://` address ending `/v1/tools`, as the
/// hosts are on the internet.
fn relay_url(tools_url: &str) -> Result<String, Error> {
    let tools_url = tools_url.trim().trim_end_matches('/');
    match tools_url.strip_suffix("/v1/tools") {
        Some(base) if base.starts_with("https://") => Ok(format!("{base}/v1/model")),
        _ => Err(Error::Invalid(format!(
            "FELLA_HETZNER_TOKEN is set: FELLA_TOOLS_URL must be the server's https:// address the hosts reach, ending /v1/tools, not {tools_url:?}"
        ))),
    }
}

/// The pool, with its authority and the secret its hosts' keys come from.
pub struct HostPool {
    pub config: Config,
    hetzner: Hetzner,
    ca_pem: String,
    ca_key: KeyPair,
    secret: Vec<u8>,
    /// After a create Hetzner refused: no new one before this, and the
    /// refusals in a row, which double the wait.
    backoff: Mutex<(Option<Instant>, u32)>,
    /// What went wrong last, for the Health page; empty when nothing.
    last_problem: Mutex<String>,
    price: Mutex<Option<f64>>,
}

/// The pool, set once when the server starts; none without a token.
static POOL: OnceLock<HostPool> = OnceLock::new();

/// The server's pool, if it has one.
pub fn get() -> Option<&'static HostPool> {
    POOL.get()
}

/// Starts the server's pool: reads or makes its authority and secret.
pub fn start(config: Config) -> Result<&'static HostPool, Error> {
    let pool = HostPool::open(config)?;
    POOL.set(pool)
        .map_err(|_| Error::Invalid("the sandbox host pool is set up already".into()))?;
    Ok(POOL.get().expect("just set"))
}

/// The authority's fixed name: it is rebuilt from its key and this, so a
/// certificate signed later names the same issuer as the one kept.
fn ca_params() -> Result<CertificateParams, Error> {
    let mut params = CertificateParams::new(Vec::<String>::new()).map_err(cert_error)?;
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params
        .distinguished_name
        .push(DnType::CommonName, "AgentFellows sandbox hosts");
    Ok(params)
}

fn cert_error(e: rcgen::Error) -> Error {
    Error::Invalid(format!("a certificate: {e}"))
}

/// Writes a file only its owner may read.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut f = options
        .open(path)
        .map_err(|e| Error::Invalid(format!("{}: {e}", path.display())))?;
    f.write_all(bytes)
        .map_err(|e| Error::Invalid(format!("{}: {e}", path.display())))
}

impl HostPool {
    fn open(config: Config) -> Result<HostPool, Error> {
        let dir = &config.dir;
        std::fs::create_dir_all(dir)
            .map_err(|e| Error::Invalid(format!("{}: {e}", dir.display())))?;
        let (key_path, cert_path, secret_path) = (
            dir.join("ca.key"),
            dir.join("ca.pem"),
            dir.join("hosts.secret"),
        );
        if !key_path.exists() {
            let key = KeyPair::generate().map_err(cert_error)?;
            let cert = ca_params()?.self_signed(&key).map_err(cert_error)?;
            write_private(&key_path, key.serialize_pem().as_bytes())?;
            write_private(&cert_path, cert.pem().as_bytes())?;
        }
        if !secret_path.exists() {
            let mut secret = [0u8; 32];
            getrandom::fill(&mut secret).map_err(|e| Error::Invalid(format!("randomness: {e}")))?;
            write_private(&secret_path, &secret)?;
        }
        let read = |p: &Path| {
            std::fs::read(p).map_err(|e| Error::Invalid(format!("{}: {e}", p.display())))
        };
        let ca_key =
            KeyPair::from_pem(&String::from_utf8_lossy(&read(&key_path)?)).map_err(cert_error)?;
        Ok(HostPool {
            hetzner: Hetzner::new(&config.api, &config.token),
            ca_pem: String::from_utf8_lossy(&read(&cert_path)?).into_owned(),
            ca_key,
            secret: read(&secret_path)?,
            config,
            backoff: Mutex::new((None, 0)),
            last_problem: Mutex::new(String::new()),
            price: Mutex::new(None),
        })
    }

    /// The authority the server trusts for its pool hosts; none when they
    /// serve plain HTTP, a test's stand-in.
    pub fn ca_pem(&self) -> Option<&[u8]> {
        (self.config.scheme == "https").then_some(self.ca_pem.as_bytes())
    }

    /// The agent-workspace key of the host at `url`, derived from the
    /// secret, so one host's key reaches no other.
    pub fn key_for(&self, url: &str) -> String {
        hex(&self.mac(url).finalize().into_bytes())
    }

    /// The key the host at `url` calls the model relay with: another
    /// derived from the secret, so the key the server reaches the host
    /// with is never sent to the server.
    pub fn relay_key_for(&self, url: &str) -> String {
        hex(&self.mac(&format!("relay {url}")).finalize().into_bytes())
    }

    /// The secret's HMAC, fed `text`.
    fn mac(&self, text: &str) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.secret).expect("any length");
        mac.update(text.as_bytes());
        mac
    }

    /// The pool host, starting or ready, whose relay key `key` is; none
    /// for any other key, a gone host's included.
    pub async fn host_of_relay_key(&self, db: &Pool, key: &str) -> Result<Option<String>, Error> {
        let Some(key) = unhex(key) else {
            return Ok(None);
        };
        let conn = db.get().await?;
        let hosts: Vec<String> = conn
            .query(
                "SELECT url FROM agent_runtime.pool_hosts WHERE status IN ('starting', 'ready')",
                &[],
            )
            .await?
            .iter()
            .map(|r| r.get(0))
            .collect();
        // `verify_slice` compares in constant time, so a guess learns
        // nothing from how long the answer takes.
        Ok(hosts
            .into_iter()
            .find(|url| self.mac(&format!("relay {url}")).verify_slice(&key).is_ok()))
    }

    /// The address a host at `ip` serves on.
    pub fn url_of(&self, ip: &str) -> String {
        format!("{}://{ip}:{}", self.config.scheme, self.config.port)
    }

    /// A certificate for `ip` and its key, signed by the pool's authority.
    pub fn issue(&self, ip: &str) -> Result<(String, String), Error> {
        let addr: std::net::IpAddr = ip.parse().map_err(|_| {
            Error::Invalid(format!(
                "Hetzner answered an address that is not one: {ip:?}"
            ))
        })?;
        let mut params = CertificateParams::new(Vec::<String>::new()).map_err(cert_error)?;
        params.subject_alt_names = vec![SanType::IpAddress(addr)];
        params.distinguished_name.push(DnType::CommonName, ip);
        let key = KeyPair::generate().map_err(cert_error)?;
        let ca = ca_params()?.self_signed(&self.ca_key).map_err(cert_error)?;
        let cert = params
            .signed_by(&key, &ca, &self.ca_key)
            .map_err(cert_error)?;
        Ok((cert.pem(), key.serialize_pem()))
    }

    /// What a host runs, as cloud-init: Docker, gVisor, the agents' images,
    /// and agent-workspace over HTTPS under gVisor, with its certificate,
    /// the key the server reaches it with, and the key it calls the model
    /// relay with. No model key: that stays with the server's broker.
    /// For private images it signs in to the registry, pulls every image,
    /// then signs out and removes the token, before agent-workspace starts.
    /// No image of ours holds Claude Code, which is Anthropic's: when asked
    /// to, the host finishes that image itself, from npm, with the recipe
    /// its base carries.
    pub fn user_data(&self, cert: &str, key: &str, url: &str) -> String {
        let c = &self.config;
        let indent = |s: &str| {
            s.lines()
                .map(|l| format!("      {l}\n"))
                .collect::<String>()
        };
        // The registry's host, such as ghcr.io, is what Docker signs in to.
        let host = c.registry.split('/').next().unwrap_or_default();
        let (token_file, sign_in, sign_out) = match &c.registry_login {
            Some((user, token)) => (
                format!(
                    "  - path: /etc/agentfellows/registry-token\n    permissions: \"0600\"\n    content: {token}\n"
                ),
                format!(
                    "  - docker login {host} -u {user} --password-stdin < /etc/agentfellows/registry-token\n"
                ),
                format!("  - docker logout {host}; rm -f /etc/agentfellows/registry-token\n"),
            ),
            None => (String::new(), String::new(), String::new()),
        };
        // Claude Code's image: the base is pulled, then built on with the
        // recipe the aw image carries, which installs Claude Code from npm.
        let claude_code = if c.claude_code {
            let base = format!("{}/sandbox-base:{}", c.registry, c.version);
            let aw = format!("{}/aw:{}", c.registry, c.version);
            format!(
                "  - docker pull -q {base}\n  - docker run --rm --entrypoint cat {aw} /usr/share/agentfellows/claude-code.Dockerfile | docker build -q --build-arg BASE={base} -t agent-workspace/claude-code:latest -\n"
            )
        } else {
            String::new()
        };
        format!(
            r#"#cloud-config
# An AgentFellows sandbox host, started by its server (RFC 0062).
write_files:
  - path: /etc/agentfellows/tls.crt
    permissions: "0644"
    content: |
{cert}  - path: /etc/agentfellows/tls.key
    permissions: "0640"
    content: |
{key}  - path: /etc/agentfellows/aw.env
    permissions: "0600"
    content: |
      AW_API_KEY={aw_key}
      AW_UPSTREAM_API_KEY={relay_key}
      AW_EDGE_IMAGE={registry}/sandbox-edge:{version}
      HOME=/tmp
      AW_HOME=/var/lib/agentfellows/aw
{token_file}runcmd:
  - curl -fsSL https://get.docker.com | sh
  - curl -fsSL https://gvisor.dev/archive.key | gpg --dearmor -o /usr/share/keyrings/gvisor-archive-keyring.gpg
  - echo "deb [arch=$(dpkg --print-architecture) signed-by=/usr/share/keyrings/gvisor-archive-keyring.gpg] https://storage.googleapis.com/gvisor/releases release main" > /etc/apt/sources.list.d/gvisor.list
  - apt-get update -q && apt-get install -yq runsc
  - runsc install && systemctl restart docker
  - mkdir -p /var/lib/agentfellows/aw && chown 1000:1000 /var/lib/agentfellows/aw && chgrp 1000 /etc/agentfellows/tls.key
{sign_in}  - for name in opencode pi goose; do docker pull -q {registry}/sandbox-$name:{version} && docker tag {registry}/sandbox-$name:{version} agent-workspace/$name:latest; done
{claude_code}  - docker pull -q {registry}/sandbox-edge:{version}
  - docker pull -q {registry}/aw:{version}
{sign_out}  - docker run -d --restart unless-stopped --name agent-workspace --network host --user 1000:1000 --group-add $(stat -c %g /var/run/docker.sock) --env-file /etc/agentfellows/aw.env -v /var/run/docker.sock:/var/run/docker.sock -v /var/lib/agentfellows/aw:/var/lib/agentfellows/aw -v /etc/agentfellows:/etc/agentfellows:ro {registry}/aw:{version} serve --addr 0.0.0.0:{port} --docker-runtime runsc --tls-cert /etc/agentfellows/tls.crt --tls-key /etc/agentfellows/tls.key --upstream {relay_url}
"#,
            cert = indent(cert),
            key = indent(key),
            aw_key = self.key_for(url),
            relay_key = self.relay_key_for(url),
            registry = c.registry,
            version = c.version,
            claude_code = claude_code,
            port = c.port,
            relay_url = c.relay_url,
        )
    }

    /// Starts one host: reserves its address, signs its certificate, and
    /// makes the server. A refusal releases the address and waits longer
    /// before the next try.
    async fn start_one(&self, db: &Pool) -> Result<(), Error> {
        let name = format!("{}-host-{}", self.config.name, uuid_part());
        let label = (LABEL, self.config.name.as_str());
        let made = async {
            let address = self
                .hetzner
                .reserve_address(&name, &self.config.location, label)
                .await?;
            let url = self.url_of(&address.ip);
            let made = async {
                let (cert, key) = self.issue(&address.ip)?;
                let user_data = self.user_data(&cert, &key, &url);
                self.hetzner
                    .create_server(&NewServer {
                        name: &name,
                        server_type: &self.config.server_type,
                        image: &self.config.image,
                        location: &self.config.location,
                        address: address.id,
                        label,
                        user_data: &user_data,
                        ssh_keys: &self.config.ssh_keys,
                    })
                    .await
            }
            .await;
            match made {
                Ok(id) => Ok((id, address.id, url)),
                Err(e) => {
                    let _ = self.hetzner.release_address(address.id).await;
                    Err(e)
                }
            }
        }
        .await;
        match made {
            Ok((server_id, address_id, url)) => {
                *self.backoff.lock().unwrap() = (None, 0);
                self.last_problem.lock().unwrap().clear();
                let price = self.price().await;
                let conn = db.get().await?;
                conn.execute(
                    "INSERT INTO agent_runtime.pool_hosts (name, server_id, address_id, url, status, hourly_price)
                     VALUES ($1, $2, $3, $4, 'starting', $5)",
                    &[&name, &server_id, &address_id, &url, &price],
                )
                .await?;
                Ok(())
            }
            Err(e) => {
                let mut backoff = self.backoff.lock().unwrap();
                let refusals = backoff.1 + 1;
                let wait = Duration::from_secs(60 * 2u64.pow(refusals.min(5) - 1));
                *backoff = (Some(Instant::now() + wait), refusals);
                *self.last_problem.lock().unwrap() = format!(
                    "starting a host: {e}; trying again in {} minutes",
                    wait.as_secs() / 60
                );
                Err(e)
            }
        }
    }

    /// The server type's price an hour, asked once.
    async fn price(&self) -> Option<f64> {
        if let Some(p) = *self.price.lock().unwrap() {
            return Some(p);
        }
        let p = self
            .hetzner
            .hourly_price(&self.config.server_type, &self.config.location)
            .await
            .ok()
            .flatten();
        *self.price.lock().unwrap() = p;
        p
    }

    /// Deletes a host's server and marks it gone, with why.
    async fn delete(
        &self,
        db: &Pool,
        name: &str,
        server_id: Option<i64>,
        why: &str,
    ) -> Result<(), Error> {
        if let Some(id) = server_id {
            self.hetzner.delete_server(id).await?;
        }
        let conn = db.get().await?;
        conn.execute(
            "UPDATE agent_runtime.pool_hosts SET status = 'gone', ended_at = now(), reason = $2
             WHERE name = $1",
            &[&name, &why],
        )
        .await?;
        Ok(())
    }

    /// One pass of the pool, every few seconds from the server's worker:
    /// takes back servers it does not know, marks hosts that answer ready,
    /// replaces hosts that never did, starts one when runs wait for room,
    /// and deletes an idle host near the end of its billed hour.
    pub async fn tick(&self, db: &Pool, http: &reqwest::Client) -> Result<(), Error> {
        self.take_back(db).await?;
        self.ready_or_replace(db, http).await?;
        let (active, room_wanted) = self.demand(db).await?;
        let waiting_out = self
            .backoff
            .lock()
            .unwrap()
            .0
            .is_some_and(|t| Instant::now() < t);
        if (room_wanted || active < self.config.min) && active < self.config.max && !waiting_out {
            // One at a time: the next pass sees it starting.
            self.start_one(db).await?;
        }
        self.delete_idle(db, active).await
    }

    /// Servers labelled as the pool's that it does not know, after a
    /// restart, are taken back; hosts whose server is gone are marked so.
    async fn take_back(&self, db: &Pool) -> Result<(), Error> {
        let servers = self.hetzner.servers(LABEL, &self.config.name).await?;
        let conn = db.get().await?;
        for s in &servers {
            conn.execute(
                "INSERT INTO agent_runtime.pool_hosts (name, server_id, url, status)
                 VALUES ($1, $2, $3, 'starting') ON CONFLICT (name) DO NOTHING",
                &[&s.name, &s.id, &self.url_of(&s.ip)],
            )
            .await?;
        }
        let ids: Vec<i64> = servers.iter().map(|s| s.id).collect();
        conn.execute(
            "UPDATE agent_runtime.pool_hosts SET status = 'gone', ended_at = now(),
                    reason = 'its server is no longer at Hetzner'
             WHERE status <> 'gone' AND server_id IS NOT NULL AND NOT (server_id = ANY($1))
               AND created_at < now() - interval '2 minutes'",
            &[&ids],
        )
        .await?;
        Ok(())
    }

    /// A starting host that answers is ready; one that has not within
    /// [`START_WITHIN`] is deleted, and another is started by demand.
    async fn ready_or_replace(&self, db: &Pool, http: &reqwest::Client) -> Result<(), Error> {
        let starting: Vec<(String, Option<i64>, String, bool)> = {
            let conn = db.get().await?;
            conn.query(
                "SELECT name, server_id, url, created_at < now() - $1::bigint * interval '1 second'
                 FROM agent_runtime.pool_hosts WHERE status = 'starting'",
                &[&START_WITHIN.num_seconds()],
            )
            .await?
            .iter()
            .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)))
            .collect()
        };
        for (name, server_id, url, late) in starting {
            let answered = http
                .get(format!("{url}/v1/health"))
                .timeout(Duration::from_secs(5))
                .send()
                .await
                .is_ok_and(|a| a.status().is_success());
            if answered {
                let conn = db.get().await?;
                conn.execute(
                    "UPDATE agent_runtime.pool_hosts SET status = 'ready', ready_at = now() WHERE name = $1",
                    &[&name],
                )
                .await?;
            } else if late {
                self.delete(db, &name, server_id, "it did not answer within 10 minutes")
                    .await?;
            }
        }
        Ok(())
    }

    /// The hosts that exist or are starting, and whether the runs going
    /// and waiting on the pool want more room than they have.
    async fn demand(&self, db: &Pool) -> Result<(usize, bool), Error> {
        let conn = db.get().await?;
        let row = conn
            .query_one(
                "SELECT (SELECT count(*) FROM agent_runtime.pool_hosts WHERE status IN ('starting', 'ready')),
                        (SELECT count(*) FROM agent_runtime.runs WHERE status = 'running'
                           AND session_id IS NULL AND reason = $1),
                        (SELECT count(*) FROM agent_runtime.runs r JOIN agent_runtime.pool_hosts h ON h.url = r.host
                           WHERE r.status = 'running' AND h.status IN ('starting', 'ready'))",
                &[&WAITING],
            )
            .await?;
        let (active, waiting, going): (i64, i64, i64) = (row.get(0), row.get(1), row.get(2));
        let room = active as usize * self.config.runs_per_host;
        Ok((
            active as usize,
            waiting > 0 && (waiting + going) as usize > room,
        ))
    }

    /// Deletes ready hosts with no run going, above the floor, in the last
    /// minutes of the hour they are billed for.
    async fn delete_idle(&self, db: &Pool, mut active: usize) -> Result<(), Error> {
        let idle: Vec<(String, Option<i64>, String)> = {
            let conn = db.get().await?;
            conn.query(
                "SELECT h.name, h.server_id, h.url FROM agent_runtime.pool_hosts h
                 WHERE h.status = 'ready'
                   AND NOT EXISTS (SELECT 1 FROM agent_runtime.runs r WHERE r.host = h.url AND r.status = 'running')
                   AND (extract(epoch FROM now() - h.created_at)::bigint / 60) % 60 >= $1
                 ORDER BY h.created_at",
                &[&DELETE_AFTER_MINUTE],
            )
            .await?
            .iter()
            .map(|r| (r.get(0), r.get(1), r.get(2)))
            .collect()
        };
        for (name, server_id, url) in idle {
            if active <= self.config.min {
                break;
            }
            // A host with only warm sandboxes is idle: they end with it
            // (RFC 0069 section 6).
            {
                let mut conn = db.get().await?;
                let tx = conn.transaction().await?;
                crate::warm::end_on_host(&tx, &url).await?;
                tx.commit().await?;
            }
            self.delete(db, &name, server_id, "idle at the end of its billed hour")
                .await?;
            active -= 1;
        }
        Ok(())
    }

    /// What went wrong last, for the Health page.
    pub fn last_problem(&self) -> String {
        self.last_problem.lock().unwrap().clone()
    }
}

/// Bytes as lowercase hex.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Hex as bytes; none for anything else.
fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Eight characters of a fresh random id, for a server's name.
fn uuid_part() -> String {
    let mut b = [0u8; 4];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The ready hosts with room for another run, the emptiest first.
pub async fn with_room<C: GenericClient>(
    c: &C,
    runs_per_host: usize,
) -> Result<Vec<String>, Error> {
    Ok(c
        .query(
            "SELECT h.url FROM agent_runtime.pool_hosts h
             LEFT JOIN agent_runtime.runs r ON r.host = h.url AND r.status = 'running' AND r.session_id IS NOT NULL
             WHERE h.status = 'ready'
             GROUP BY h.url HAVING count(r.id) < $1 ORDER BY count(r.id), h.url",
            &[&(runs_per_host as i64)],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect())
}

/// The pool's hosts by state, and their hours billed so far, for the
/// Health page.
pub async fn summary<C: GenericClient>(c: &C) -> Result<(i64, i64, f64), Error> {
    let row = c
        .query_one(
            "SELECT count(*) FILTER (WHERE status = 'starting'), count(*) FILTER (WHERE status = 'ready'),
                    coalesce(sum(ceil(extract(epoch FROM coalesce(ended_at, now()) - created_at) / 3600)
                                 * coalesce(hourly_price, 0)), 0)::float8
             FROM agent_runtime.pool_hosts",
            &[],
        )
        .await?;
    Ok((row.get(0), row.get(1), row.get(2)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(dir: &Path) -> Config {
        let vars = [
            ("FELLA_HETZNER_TOKEN", "t"),
            ("FELLA_HOST_VERSION", "1.2.3"),
            ("FELLA_TOOLS_URL", "https://fella.example.com/v1/tools"),
        ];
        let dir = dir.to_string_lossy().into_owned();
        Config::from(|n| {
            if n == "FELLA_POOL_DIR" {
                return Some(dir.clone());
            }
            vars.iter()
                .find(|(k, _)| *k == n)
                .map(|(_, v)| v.to_string())
        })
        .unwrap()
        .unwrap()
    }

    #[test]
    fn settings_are_read_and_checked() {
        assert!(
            Config::from(|_| None).unwrap().is_none(),
            "no token, no pool"
        );
        let only_token = Config::from(|n| (n == "FELLA_HETZNER_TOKEN").then(|| "t".to_string()));
        assert!(
            only_token.is_err(),
            "the hosts' version and the server's address are needed"
        );
        let c = config(Path::new("/tmp"));
        assert_eq!(
            (c.min, c.max, c.runs_per_host, c.server_type.as_str()),
            (0, 3, 4, "cpx32")
        );
        assert_eq!(c.relay_url, "https://fella.example.com/v1/model");
        // The hosts are on the internet: plain HTTP, or another path, is
        // refused.
        for bad in [
            "http://fella.example.com/v1/tools",
            "https://fella.example.com/tools",
        ] {
            let plain = Config::from(|n| match n {
                "FELLA_TOOLS_URL" => Some(bad.into()),
                _ => config(Path::new("/tmp")).pick(n),
            });
            assert!(plain.is_err(), "{bad}");
        }
        let upside_down = Config::from(|n| match n {
            "FELLA_HOSTS_MIN" => Some("4".into()),
            "FELLA_HOSTS_MAX" => Some("2".into()),
            _ => config(Path::new("/tmp")).pick(n),
        });
        assert!(upside_down.is_err());
    }

    impl Config {
        /// The setting a test's environment holds, to build on.
        fn pick(&self, n: &str) -> Option<String> {
            match n {
                "FELLA_HETZNER_TOKEN" => Some(self.token.clone()),
                "FELLA_HOST_VERSION" => Some(self.version.clone()),
                "FELLA_TOOLS_URL" => Some("https://fella.example.com/v1/tools".into()),
                _ => None,
            }
        }
    }

    #[test]
    fn a_hosts_certificate_is_signed_by_the_kept_authority() {
        let dir = std::env::temp_dir().join(format!("pool-test-{}", uuid_part()));
        let pool = HostPool::open(config(&dir)).unwrap();
        let (cert, key) = pool.issue("203.0.113.7").unwrap();
        assert!(cert.starts_with("-----BEGIN CERTIFICATE-----") && key.contains("PRIVATE KEY"));
        // Opened again, the same authority and secret: keys stay the same.
        let again = HostPool::open(config(&dir)).unwrap();
        assert_eq!(pool.ca_pem, again.ca_pem);
        assert_eq!(
            pool.key_for("https://203.0.113.7:7171"),
            again.key_for("https://203.0.113.7:7171")
        );
        assert_ne!(
            pool.key_for("https://203.0.113.7:7171"),
            pool.key_for("https://203.0.113.8:7171")
        );
        // Kept for its owner alone.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("ca.key"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let url = "https://203.0.113.7:7171";
        assert_ne!(pool.key_for(url), pool.relay_key_for(url));
        let data = pool.user_data(&cert, &key, url);
        assert!(!data.contains("docker login"), "public images: no sign-in");
        assert!(data.starts_with("#cloud-config") && data.contains("--docker-runtime runsc"));
        // The host calls the model through the server's relay, with its
        // own relay key, and holds no model key.
        assert!(data.contains("--upstream https://fella.example.com/v1/model"));
        assert!(data.contains(&format!("AW_UPSTREAM_API_KEY={}", pool.relay_key_for(url))));
        assert!(data.contains(&format!("AW_API_KEY={}", pool.key_for(url))));
        assert!(data.len() < 32 * 1024, "Hetzner takes at most 32 KiB");
        // A command holding ": " is read by YAML as a mapping, and
        // cloud-init then runs none of them: found on Hetzner.
        let commands = &data[data.find("runcmd:").unwrap()..];
        for line in commands.lines().filter(|l| l.starts_with("  - ")) {
            assert!(!line.contains(": ") && !line.contains(" #"), "{line}");
        }
        // Claude Code is installed only when asked for: a host never asks
        // npm for anything otherwise.
        assert!(!data.contains("claude-code"), "{data}");
        // Private images: signed in for the pulls, then signed out, the
        // token removed, before agent-workspace starts.
        let mut private = config(&dir);
        private.registry_login = Some(("someone".into(), "ghp_pull".into()));
        private.claude_code = true;
        let private = HostPool::open(private).unwrap();
        let data = private.user_data(&cert, &key, url);
        let at = |s: &str| data.find(s).unwrap_or_else(|| panic!("{s}: {data}"));
        assert!(
            at("docker login ghcr.io -u someone") < at("docker pull -q ghcr.io/agentfellows/aw:")
        );
        assert!(at("docker pull -q ghcr.io/agentfellows/aw:") < at("docker logout ghcr.io"));
        // Claude Code's image is made on the host, on the base, with the
        // recipe from the aw image, while the host is still signed in.
        assert!(
            at("docker pull -q ghcr.io/agentfellows/sandbox-base:")
                < at("--entrypoint cat ghcr.io/agentfellows/aw:")
        );
        assert!(
            at("--entrypoint cat ghcr.io/agentfellows/aw:")
                < at("-t agent-workspace/claude-code:latest -")
        );
        assert!(at("-t agent-workspace/claude-code:latest -") < at("docker logout ghcr.io"));
        assert!(!data.contains("sandbox-claude-code:"), "{data}");
        // The commands with Claude Code are still ones YAML reads as text.
        let commands = &data[data.find("runcmd:").unwrap()..];
        for line in commands.lines().filter(|l| l.starts_with("  - ")) {
            assert!(!line.contains(": ") && !line.contains(" #"), "{line}");
        }
        let on = Config::from(|n| match n {
            "FELLA_HOST_CLAUDE_CODE" => Some("on".into()),
            _ => config(Path::new("/tmp")).pick(n),
        });
        assert!(on.unwrap().unwrap().claude_code);
        let unclear = Config::from(|n| match n {
            "FELLA_HOST_CLAUDE_CODE" => Some("yes".into()),
            _ => config(Path::new("/tmp")).pick(n),
        });
        assert!(unclear.is_err(), "neither on nor off");
        assert!(at("rm -f /etc/agentfellows/registry-token") < at("docker run -d"));
        assert!(data.contains("content: ghp_pull"));
        let half = Config::from(|n| match n {
            "FELLA_HOST_REGISTRY_USER" => Some("someone".into()),
            _ => config(Path::new("/tmp")).pick(n),
        });
        assert!(half.is_err(), "a user without a token");
        let odd = Config::from(|n| match n {
            "FELLA_HOST_REGISTRY_USER" => Some("someone".into()),
            "FELLA_HOST_REGISTRY_TOKEN" => Some("x; rm -rf /".into()),
            _ => config(Path::new("/tmp")).pick(n),
        });
        assert!(odd.is_err(), "a token that is not a plain word");
        let _ = std::fs::remove_dir_all(dir);
    }
}
