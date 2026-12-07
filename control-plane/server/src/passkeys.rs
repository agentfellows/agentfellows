//! The passkey ceremonies: a person registers a passkey with their invite,
//! signs in with it, decides proposals with it, sets how a tool is
//! decided, and confirms what an application asks. Each ceremony has two steps: the server gives the
//! browser a challenge, and checks the browser's answer. Between them the
//! server keeps the ceremony's state in memory for five minutes, under a
//! random id the browser sends back. A server restarted between the steps
//! forgets it, and the person starts again.
//!
//! The cryptography is webauthn-rs's. What a ceremony produces is kept by
//! the library's `people` module.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use runtime::Error;
use runtime::people::Person;
use webauthn_rs::prelude::{
    CreationChallengeResponse, DiscoverableAuthentication, DiscoverableKey, Passkey,
    PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential, RegisterPublicKeyCredential,
    RequestChallengeResponse, Url, Uuid,
};
use webauthn_rs::{Webauthn, WebauthnBuilder};

/// How long a ceremony may take between its two steps.
const CEREMONY: Duration = Duration::from_secs(5 * 60);

/// What a passkey assertion is for. A ceremony started for one purpose is
/// refused for any other, so a person's assertion to approve one proposal
/// cannot sign anyone in, approve another, or decline instead.
#[derive(Clone, Debug, PartialEq)]
pub enum Purpose {
    SignIn,
    Decide {
        proposal_id: String,
        approve: bool,
    },
    /// Setting how a tool's proposals are decided (RFC 0011).
    DecideWith {
        tool: String,
        decide_with: String,
    },
    /// Confirming the application's own words (RFC 0011).
    Confirm {
        what: String,
    },
    /// Applying sections of a settings document (RFC 0024), by its digest.
    Settings {
        digest: String,
    },
}

/// A ceremony between its two steps.
enum Pending {
    Register {
        state: PasskeyRegistration,
        by: Registering,
        started: Instant,
    },
    SignIn {
        state: PasskeyAuthentication,
        purpose: Purpose,
        person: Person,
        /// The person's passkeys by credential id, to find the one used.
        passkeys: Vec<(String, Passkey)>,
        started: Instant,
    },
    /// A sign-in with no person named: the browser offers the passkeys it
    /// holds for this site, and the answer says whose it is (RFC 0060).
    Discover {
        state: DiscoverableAuthentication,
        started: Instant,
    },
}

impl Pending {
    fn started(&self) -> Instant {
        match self {
            Pending::Register { started, .. }
            | Pending::SignIn { started, .. }
            | Pending::Discover { started, .. } => *started,
        }
    }
}

/// Who a passkey is being registered for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Registering {
    /// The person an invite is for: their first passkey.
    Invite(String),
    /// A signed-in person adding another, by their id.
    Person(String),
}

/// What a finished registration gives: the passkey to keep, and whom it was
/// registered for.
pub struct Registered {
    pub by: Registering,
    pub passkey: Passkey,
}

/// What a finished sign-in gives: who, which of their passkeys, and that
/// passkey with its counter updated.
pub struct SignedIn {
    pub person: Person,
    pub passkey_id: String,
    pub passkey: Passkey,
}

/// The server's passkeys: the relying party, and ceremonies under way.
pub struct Passkeys {
    webauthn: Webauthn,
    pending: Mutex<HashMap<String, Pending>>,
}

impl Passkeys {
    /// Passkeys for pages served at `origin`, such as
    /// `http://localhost:7080`. A passkey belongs to the origin's host
    /// name; browsers refuse one on a bare IP address.
    pub fn new(origin: &str) -> Result<Passkeys, String> {
        Passkeys::with(origin, None, &[])
    }

    /// Passkeys for pages at `origin` and at each of `others`, such as the
    /// dashboard at the server's own address beside an application's pages
    /// (RFC 0060). They belong to `domain` when given, which must be the
    /// host name of every origin or a parent of each, such as `example.com`
    /// for `app.example.com` and `agents.example.com`; to `origin`'s host
    /// name otherwise.
    pub fn with(origin: &str, domain: Option<&str>, others: &[String]) -> Result<Passkeys, String> {
        let url = Url::parse(origin).map_err(|e| format!("origin {origin:?}: {e}"))?;
        let host = url.domain().ok_or_else(|| {
            format!("origin {url}: passkeys need a host name such as localhost, not an IP address")
        })?;
        let rp_id = domain.unwrap_or(host);
        let mut builder =
            WebauthnBuilder::new(rp_id, &url).map_err(|e| format!("origin {url}: {e}"))?;
        for other in others {
            let other_url = Url::parse(other).map_err(|e| format!("origin {other:?}: {e}"))?;
            let other_host = other_url.domain().ok_or_else(|| {
                format!("origin {other_url}: passkeys need a host name, not an IP address")
            })?;
            // A browser refuses a passkey whose domain is not the page's
            // host name or a parent of it: refused here, at start, instead.
            if other_host != rp_id && !other_host.ends_with(&format!(".{rp_id}")) {
                return Err(format!(
                    "origin {other_url}: its passkeys would belong to {rp_id}, which is not its host name or a parent of it; set FELLA_PASSKEY_DOMAIN"
                ));
            }
            builder = builder.append_allowed_origin(&other_url);
        }
        let webauthn = builder
            .rp_name("fella-server")
            .build()
            .map_err(|e| format!("origin {url}: {e}"))?;
        Ok(Passkeys {
            webauthn,
            pending: Mutex::new(HashMap::new()),
        })
    }

    /// Keeps a ceremony's state under a new id, forgetting stale ones.
    fn keep(&self, ceremony: Pending) -> Result<String, Error> {
        let id = random_id()?;
        let mut pending = self.pending.lock().expect("the ceremonies' lock");
        pending.retain(|_, p| p.started().elapsed() < CEREMONY);
        pending.insert(id.clone(), ceremony);
        Ok(id)
    }

    /// Whether a ceremony under way is a sign-in with no person named.
    pub fn is_discovery(&self, id: &str) -> bool {
        let pending = self.pending.lock().expect("the ceremonies' lock");
        matches!(pending.get(id), Some(Pending::Discover { .. }))
    }

    /// Takes a ceremony's state, once: a second answer to it is refused.
    fn take(&self, id: &str) -> Result<Pending, Error> {
        let mut pending = self.pending.lock().expect("the ceremonies' lock");
        match pending.remove(id) {
            Some(p) if p.started().elapsed() < CEREMONY => Ok(p),
            _ => Err(Error::Invalid(
                "this passkey ceremony expired or was used; start again".into(),
            )),
        }
    }

    /// Starts registering a passkey for the person an invite is for.
    pub fn start_registration(
        &self,
        person: &Person,
        invite: &str,
    ) -> Result<(String, CreationChallengeResponse), Error> {
        let user =
            Uuid::parse_str(&person.id).map_err(|e| Error::Invalid(format!("person id: {e}")))?;
        let (options, state) = self
            .webauthn
            .start_passkey_registration(user, &person.name, &person.name, None)
            .map_err(|e| Error::Invalid(format!("passkey: {e}")))?;
        let options = discoverable(options)?;
        let id = self.keep(Pending::Register {
            state,
            by: Registering::Invite(invite.to_string()),
            started: Instant::now(),
        })?;
        Ok((id, options))
    }

    /// Starts registering another passkey for a signed-in person; the
    /// browser is told the ones they have, so the same one is not added
    /// twice.
    pub fn start_adding(
        &self,
        person: &Person,
        existing: &[Passkey],
    ) -> Result<(String, CreationChallengeResponse), Error> {
        let user =
            Uuid::parse_str(&person.id).map_err(|e| Error::Invalid(format!("person id: {e}")))?;
        let exclude = existing.iter().map(|p| p.cred_id().clone()).collect();
        let (options, state) = self
            .webauthn
            .start_passkey_registration(user, &person.name, &person.name, Some(exclude))
            .map_err(|e| Error::Invalid(format!("passkey: {e}")))?;
        let options = discoverable(options)?;
        let id = self.keep(Pending::Register {
            state,
            by: Registering::Person(person.id.clone()),
            started: Instant::now(),
        })?;
        Ok((id, options))
    }

    /// Checks the browser's answer to a registration.
    pub fn finish_registration(
        &self,
        ceremony: &str,
        answer: &RegisterPublicKeyCredential,
    ) -> Result<Registered, Error> {
        match self.take(ceremony)? {
            Pending::Register { state, by, .. } => {
                let passkey = self
                    .webauthn
                    .finish_passkey_registration(answer, &state)
                    .map_err(|e| Error::Invalid(format!("the passkey was refused: {e}")))?;
                Ok(Registered { by, passkey })
            }
            Pending::SignIn { .. } | Pending::Discover { .. } => {
                Err(Error::Invalid("not a registration".into()))
            }
        }
    }

    /// Starts an assertion with one of a person's passkeys, for `purpose`.
    pub fn start_sign_in(
        &self,
        person: Person,
        passkeys: Vec<(String, Passkey)>,
        purpose: Purpose,
    ) -> Result<(String, RequestChallengeResponse), Error> {
        if passkeys.is_empty() {
            return Err(Error::Invalid("this person has no passkey yet".into()));
        }
        let keys: Vec<Passkey> = passkeys.iter().map(|(_, p)| p.clone()).collect();
        let (options, state) = self
            .webauthn
            .start_passkey_authentication(&keys)
            .map_err(|e| Error::Invalid(format!("passkey: {e}")))?;
        let id = self.keep(Pending::SignIn {
            state,
            purpose,
            person,
            passkeys,
            started: Instant::now(),
        })?;
        Ok((id, options))
    }

    /// Checks the browser's answer to an assertion started for `purpose`,
    /// and gives the passkey used with its counter updated, so a copied
    /// passkey is noticed.
    pub fn finish_sign_in(
        &self,
        ceremony: &str,
        answer: &PublicKeyCredential,
        purpose: &Purpose,
    ) -> Result<SignedIn, Error> {
        match self.take(ceremony)? {
            Pending::SignIn {
                state,
                purpose: started_for,
                person,
                passkeys,
                ..
            } => {
                if started_for != *purpose {
                    return Err(Error::Invalid(
                        "this passkey ceremony was started for something else".into(),
                    ));
                }
                let result = self
                    .webauthn
                    .finish_passkey_authentication(answer, &state)
                    .map_err(|e| Error::Invalid(format!("the passkey was refused: {e}")))?;
                let (passkey_id, mut passkey) = passkeys
                    .into_iter()
                    .find(|(_, p)| p.cred_id() == result.cred_id())
                    .ok_or_else(|| Error::Invalid("an unknown passkey".into()))?;
                passkey.update_credential(&result);
                Ok(SignedIn {
                    person,
                    passkey_id,
                    passkey,
                })
            }
            Pending::Register { .. } | Pending::Discover { .. } => {
                Err(Error::Invalid("not a sign-in".into()))
            }
        }
    }

    /// Starts a sign-in with no person named: the browser offers the
    /// passkeys it holds for this site (RFC 0060).
    pub fn start_discovery(&self) -> Result<(String, RequestChallengeResponse), Error> {
        let (options, state) = self
            .webauthn
            .start_discoverable_authentication()
            .map_err(|e| Error::Invalid(format!("passkey: {e}")))?;
        let id = self.keep(Pending::Discover {
            state,
            started: Instant::now(),
        })?;
        Ok((id, options))
    }

    /// Whose passkey answered a sign-in with no person named: the person's
    /// id, which the passkey holds as its user handle. Only a hint until
    /// [`Passkeys::finish_discovery`] checks the signature against that
    /// person's passkeys.
    pub fn discovered(&self, answer: &PublicKeyCredential) -> Result<String, Error> {
        let (person, _) = self
            .webauthn
            .identify_discoverable_authentication(answer)
            .map_err(|_| Error::Invalid("this passkey does not say whose it is".into()))?;
        Ok(person.to_string())
    }

    /// Checks the browser's answer to a sign-in with no person named,
    /// against the passkeys of the person it says it is.
    pub fn finish_discovery(
        &self,
        ceremony: &str,
        answer: &PublicKeyCredential,
        person: Person,
        passkeys: Vec<(String, Passkey)>,
    ) -> Result<SignedIn, Error> {
        match self.take(ceremony)? {
            Pending::Discover { state, .. } => {
                let keys: Vec<DiscoverableKey> = passkeys
                    .iter()
                    .map(|(_, p)| DiscoverableKey::from(p))
                    .collect();
                let result = self
                    .webauthn
                    .finish_discoverable_authentication(answer, state, &keys)
                    .map_err(|e| Error::Invalid(format!("the passkey was refused: {e}")))?;
                let (passkey_id, mut passkey) = passkeys
                    .into_iter()
                    .find(|(_, p)| p.cred_id() == result.cred_id())
                    .ok_or_else(|| Error::Invalid("an unknown passkey".into()))?;
                passkey.update_credential(&result);
                Ok(SignedIn {
                    person,
                    passkey_id,
                    passkey,
                })
            }
            Pending::Register { .. } | Pending::SignIn { .. } => {
                Err(Error::Invalid("not a sign-in with no person named".into()))
            }
        }
    }
}

/// Registration options that ask for a passkey the browser can find by
/// itself, so its person signs in on any device without naming who they
/// are first (RFC 0060). webauthn-rs asks for the opposite, and does not
/// check what it asked for, so the request alone is changed, through its
/// JSON form, as the browser receives it.
fn discoverable(options: CreationChallengeResponse) -> Result<CreationChallengeResponse, Error> {
    let mut json =
        serde_json::to_value(options).map_err(|e| Error::Invalid(format!("passkey: {e}")))?;
    if let Some(selection) = json
        .pointer_mut("/publicKey/authenticatorSelection")
        .and_then(|v| v.as_object_mut())
    {
        selection.insert("residentKey".into(), "preferred".into());
        selection.insert("requireResidentKey".into(), false.into());
    }
    serde_json::from_value(json).map_err(|e| Error::Invalid(format!("passkey: {e}")))
}

/// A ceremony's id: 16 random bytes as hex.
fn random_id() -> Result<String, Error> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| Error::Invalid(format!("no randomness: {e}")))?;
    Ok(runtime::audit::hex(&bytes))
}
