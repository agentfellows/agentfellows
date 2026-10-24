//! People: the principals who decide what an API key alone may not, such
//! as an approval (RFC 0001, Projects, keys and people). A person is
//! invited with a one-time code, registers a passkey with it, and signs in
//! with that passkey to a session. Codes and sessions are kept only as
//! hashes; a passkey is kept as the WebAuthn library gives it, a public
//! key and a counter, so nothing here is secret.
//!
//! The passkey ceremonies themselves are the server's: this module keeps
//! what they produce. Each change is a function over the caller's
//! transaction, and each is in the project's audit chain.

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::Value;
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::keys::{hash, project, token};

/// How long an invite may be used.
pub const INVITE_HOURS: i64 = 24;

/// How long a session lasts.
pub const SESSION_HOURS: i64 = 12;

/// What an invite starts with.
const INVITE_START: &str = "fi_";

/// What a session starts with.
pub const SESSION_START: &str = "fs_";

/// A person in a project.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Person {
    pub id: String,
    pub project_id: String,
    pub name: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    /// How many passkeys the person has registered.
    pub passkeys: i64,
}

impl Person {
    /// Who did a change, in the audit chain: this person.
    pub fn actor(&self) -> Actor {
        Actor {
            kind: "person".into(),
            id: self.id.clone(),
        }
    }
}

/// A person just invited, with the code that lets them register a
/// passkey: shown once.
pub struct Invited {
    pub person: Person,
    pub code: String,
    pub expires_at: DateTime<Utc>,
}

// Written by hand so a debug print never shows the code.
impl std::fmt::Debug for Invited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invited")
            .field("person", &self.person)
            .field("code", &"[hidden]")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// A stored passkey: its id and the credential the WebAuthn library reads.
pub struct StoredPasskey {
    pub id: String,
    pub credential: Value,
}

const PERSON_COLUMNS: &str = "p.id::text, p.project_id::text, p.name, p.created_at,
     (SELECT count(*) FROM agent_runtime.passkeys k WHERE k.person_id = p.id)";

fn scan(row: &tokio_postgres::Row) -> Person {
    Person {
        id: row.get(0),
        project_id: row.get(1),
        name: row.get(2),
        created_at: row.get(3),
        passkeys: row.get(4),
    }
}

/// Adds a person to a project and makes the code that invites them.
pub async fn invite(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
) -> Result<Invited, Error> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(Error::Invalid(
            "a person's name is 1 to 100 characters".into(),
        ));
    }
    project(tx, project_id).await?;
    let row = tx
        .query_one(
            "INSERT INTO agent_runtime.people (project_id, name, created_by_kind, created_by_id)
             VALUES ($1::text::uuid, $2, $3, $4) RETURNING id::text",
            &[&project_id, &name, &actor.kind, &actor.id],
        )
        .await?;
    let id: String = row.get(0);
    let code = token(INVITE_START)?;
    let expires_at = Utc::now() + Duration::hours(INVITE_HOURS);
    tx.execute(
        "INSERT INTO agent_runtime.invites (hash, person_id, expires_at)
         VALUES ($1, $2::text::uuid, $3)",
        &[&hash(&code), &id, &expires_at],
    )
    .await?;
    let person = get(tx, &id).await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "person.invited".into(),
            target_kind: "person".into(),
            target_id: person.id.clone(),
            data: audit::data(&serde_json::json!({ "name": person.name })),
        },
    )
    .await?;
    Ok(Invited {
        person,
        code,
        expires_at,
    })
}

/// One person.
pub async fn get<C: GenericClient>(c: &C, id: &str) -> Result<Person, Error> {
    let row = c
        .query_opt(
            &format!("SELECT {PERSON_COLUMNS} FROM agent_runtime.people p WHERE p.id::text = $1"),
            &[&id],
        )
        .await?
        .ok_or_else(|| Error::NotFound("person".into()))?;
    Ok(scan(&row))
}

/// A project's people, oldest first.
pub async fn list<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Person>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {PERSON_COLUMNS} FROM agent_runtime.people p
                 WHERE p.project_id = $1::text::uuid ORDER BY p.created_at, p.id"
            ),
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(scan).collect())
}

/// The person an invite is for, when it is unused and has not expired.
pub async fn invited<C: GenericClient>(c: &C, code: &str) -> Result<Option<Person>, Error> {
    if !code.starts_with(INVITE_START) {
        return Ok(None);
    }
    let row = c
        .query_opt(
            "SELECT person_id::text FROM agent_runtime.invites
             WHERE hash = $1 AND used_at IS NULL AND expires_at > now()",
            &[&hash(code)],
        )
        .await?;
    match row {
        Some(r) => Ok(Some(get(c, &r.get::<_, String>(0)).await?)),
        None => Ok(None),
    }
}

/// Keeps a passkey the person registered with their invite, uses the
/// invite up, and records it. Answers the passkey's id. Refuses an invite
/// used or expired since the ceremony began.
pub async fn add_passkey(
    tx: &Transaction<'_>,
    code: &str,
    name: &str,
    credential: &Value,
) -> Result<(Person, String), Error> {
    let used = tx
        .query_opt(
            "UPDATE agent_runtime.invites SET used_at = now()
             WHERE hash = $1 AND used_at IS NULL AND expires_at > now()
             RETURNING person_id::text",
            &[&hash(code)],
        )
        .await?
        .ok_or_else(|| Error::Invalid("this invite was used or has expired".into()))?;
    let person = get(tx, &used.get::<_, String>(0)).await?;
    let name = if name.trim().is_empty() {
        "passkey"
    } else {
        name.trim()
    };
    let row = tx
        .query_one(
            "INSERT INTO agent_runtime.passkeys (person_id, name, credential)
             VALUES ($1::text::uuid, $2, $3) RETURNING id::text",
            &[&person.id, &name, credential],
        )
        .await?;
    let passkey_id: String = row.get(0);
    audit::append(
        tx,
        &person.project_id,
        Entry {
            actor: person.actor(),
            action: "passkey.registered".into(),
            target_kind: "passkey".into(),
            target_id: passkey_id.clone(),
            data: audit::data(&serde_json::json!({ "name": name })),
        },
    )
    .await?;
    Ok((get(tx, &person.id).await?, passkey_id))
}

/// A person's passkeys, as the WebAuthn library reads them.
pub async fn passkeys<C: GenericClient>(
    c: &C,
    person_id: &str,
) -> Result<Vec<StoredPasskey>, Error> {
    let rows = c
        .query(
            "SELECT id::text, credential FROM agent_runtime.passkeys
             WHERE person_id::text = $1 ORDER BY created_at",
            &[&person_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| StoredPasskey {
            id: r.get(0),
            credential: r.get(1),
        })
        .collect())
}

/// Opens a session for a person who just proved a passkey, keeping its
/// updated counter, and records the sign-in. The session's token is in the
/// answer only.
pub async fn sign_in(
    tx: &Transaction<'_>,
    person: &Person,
    passkey_id: &str,
    credential: &Value,
) -> Result<String, Error> {
    used_passkey(tx, passkey_id, credential).await?;
    let session = token(SESSION_START)?;
    tx.execute(
        "INSERT INTO agent_runtime.sessions (hash, person_id, passkey_id, expires_at)
         VALUES ($1, $2::text::uuid, $3::text::uuid, $4)",
        &[
            &hash(&session),
            &person.id,
            &passkey_id,
            &(Utc::now() + Duration::hours(SESSION_HOURS)),
        ],
    )
    .await?;
    audit::append(
        tx,
        &person.project_id,
        Entry {
            actor: person.actor(),
            action: "person.signed_in".into(),
            target_kind: "passkey".into(),
            target_id: passkey_id.to_string(),
            data: String::new(),
        },
    )
    .await?;
    Ok(session)
}

/// Keeps a passkey's credential after a use, with its counter moved on, so
/// a copied passkey is noticed.
pub async fn used_passkey(
    tx: &Transaction<'_>,
    passkey_id: &str,
    credential: &Value,
) -> Result<(), Error> {
    tx.execute(
        "UPDATE agent_runtime.passkeys SET credential = $2, last_used_at = now()
         WHERE id::text = $1",
        &[&passkey_id, credential],
    )
    .await?;
    Ok(())
}

/// The person a session belongs to, while it has not ended or expired.
pub async fn session<C: GenericClient>(c: &C, token: &str) -> Result<Option<Person>, Error> {
    if !token.starts_with(SESSION_START) {
        return Ok(None);
    }
    let row = c
        .query_opt(
            "SELECT person_id::text FROM agent_runtime.sessions
             WHERE hash = $1 AND ended_at IS NULL AND expires_at > now()",
            &[&hash(token)],
        )
        .await?;
    match row {
        Some(r) => Ok(Some(get(c, &r.get::<_, String>(0)).await?)),
        None => Ok(None),
    }
}

/// Ends a session at once.
pub async fn sign_out(tx: &Transaction<'_>, token: &str) -> Result<(), Error> {
    let row = tx
        .query_opt(
            "UPDATE agent_runtime.sessions SET ended_at = now()
             WHERE hash = $1 AND ended_at IS NULL RETURNING person_id::text",
            &[&hash(token)],
        )
        .await?;
    if let Some(r) = row {
        let person = get(tx, &r.get::<_, String>(0)).await?;
        audit::append(
            tx,
            &person.project_id,
            Entry {
                actor: person.actor(),
                action: "person.signed_out".into(),
                target_kind: "person".into(),
                target_id: person.id.clone(),
                data: String::new(),
            },
        )
        .await?;
    }
    Ok(())
}
