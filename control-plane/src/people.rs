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

use agent_herald::Severity;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::admins;
use crate::audit::{self, Actor, Entry};
use crate::keys::{hash, project, token};

/// How long an invite may be used.
pub const INVITE_HOURS: i64 = 24;

/// How long a passkey session lasts from when it was last used (RFC 0010).
pub const SESSION_HOURS: i64 = 12;

/// The longest a passkey session lasts from its ceremony, however used.
pub const SESSION_MAX_DAYS: i64 = 7;

/// How long a device session lasts from when it was last used.
pub const DEVICE_SESSION_DAYS: i64 = 30;

/// The longest a device session lasts from when it was issued.
pub const DEVICE_SESSION_MAX_DAYS: i64 = 90;

/// What an invite starts with.
const INVITE_START: &str = "fi_";

/// What a session starts with.
pub const SESSION_START: &str = "fs_";

/// What a person may do in the system (RFC 0061): the server checks it on
/// every request of theirs, as it checks a key's scopes.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Everything: people and their roles, API keys, setup.
    Admin,
    /// Runs the system day to day: reads everything; starts and stops runs,
    /// stops and resumes every agent, decides proposals, answers
    /// escalations, works with files and corrects memory.
    Operator,
    /// Reads how the system stands, without what customers may have
    /// written: no files, no memory, no runs' tasks or answers.
    Viewer,
}

/// What an operator may change besides reading.
const OPERATOR_WRITES: &[&str] = &[
    "runs:start",
    "runs:stop",
    "holds:write",
    "escalations:write",
    "files:write",
    "memory:write",
    "wakes:write",
    "signals:send",
    "briefs:write",
];

/// What a viewer may not read: what customers may have written.
const VIEWER_UNREAD: &[&str] = &["files:read", "memory:read"];

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Operator => "operator",
            Role::Viewer => "viewer",
        }
    }

    /// Whether the role may use `scope`.
    pub fn may(self, scope: &str) -> bool {
        match self {
            Role::Admin => true,
            Role::Operator => scope.ends_with(":read") || OPERATOR_WRITES.contains(&scope),
            Role::Viewer => scope.ends_with(":read") && !VIEWER_UNREAD.contains(&scope),
        }
    }

    /// The scopes the role may use, as `GET /v1/me` lists them.
    pub fn scopes(self) -> Vec<&'static str> {
        crate::keys::SCOPES
            .iter()
            .copied()
            .filter(|s| self.may(s))
            .collect()
    }
}

impl std::str::FromStr for Role {
    type Err = Error;

    fn from_str(s: &str) -> Result<Role, Error> {
        match s {
            "admin" => Ok(Role::Admin),
            "operator" => Ok(Role::Operator),
            "viewer" => Ok(Role::Viewer),
            _ => Err(Error::Invalid("a role is admin, operator or viewer".into())),
        }
    }
}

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
    /// What they may do (RFC 0061).
    pub role: Role,
    /// When they were removed from the project: they can no longer sign in.
    #[serde(
        serialize_with = "crate::time::serialize_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub removed_at: Option<DateTime<Utc>>,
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
     (SELECT count(*) FROM agent_runtime.passkeys k WHERE k.person_id = p.id AND k.credential <> '{}'),
     p.removed_at, p.role";

fn scan(row: &tokio_postgres::Row) -> Person {
    Person {
        id: row.get(0),
        project_id: row.get(1),
        name: row.get(2),
        created_at: row.get(3),
        passkeys: row.get(4),
        removed_at: row.get(5),
        // The column's check allows only these, so another word is not
        // read; were it, the least role is the safe one.
        role: row.get::<_, String>(6).parse().unwrap_or(Role::Viewer),
    }
}

/// Whether anyone in the project has a passkey.
async fn has_passkey<C: GenericClient>(c: &C, project_id: &str) -> Result<bool, Error> {
    let row = c
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM agent_runtime.passkeys k
             JOIN agent_runtime.people p ON p.id = k.person_id
             WHERE p.project_id::text = $1)",
            &[&project_id],
        )
        .await?;
    Ok(row.get(0))
}

fn only_the_first() -> Error {
    Error::Forbidden(
        "an API key may invite only a project's first person: a signed-in person invites the others"
            .into(),
    )
}

/// Adds a person to a project with a role and makes the code that invites
/// them. A key may do so only until someone has a passkey: whoever holds
/// the code can become that person, and decide what a key never may.
pub async fn invite(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
    role: Role,
) -> Result<Invited, Error> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(Error::Invalid(
            "a person's name is 1 to 100 characters".into(),
        ));
    }
    project(tx, project_id).await?;
    if actor.kind == "key" && has_passkey(tx, project_id).await? {
        return Err(only_the_first());
    }
    let row = tx
        .query_one(
            "INSERT INTO agent_runtime.people (project_id, name, created_by_kind, created_by_id, role)
             VALUES ($1::text::uuid, $2, $3, $4, $5) RETURNING id::text",
            &[&project_id, &name, &actor.kind, &actor.id, &role.as_str()],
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
    let event = audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "person.invited".into(),
            target_kind: "person".into(),
            target_id: person.id.clone(),
            data: audit::data(&serde_json::json!({ "name": person.name, "role": role.as_str() })),
        },
    )
    .await?;
    // An invite from the server's shell passes every check a person's
    // would: the admins hear of it at once.
    if actor.kind == "system" {
        admins::tell(
            tx,
            project_id,
            &event,
            Severity::Urgent,
            &format!("{} was invited from the server's shell", person.name),
            &format!(
                "{} made an invite for {} as {}. If nobody here ran it, remove {} on the People page.",
                admins::name_of(tx, actor).await?,
                person.name,
                role.as_str(),
                person.name
            ),
        )
        .await?;
    }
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
             RETURNING person_id::text, sign_in_link",
            &[&hash(code)],
        )
        .await?
        .ok_or_else(|| Error::Invalid("this invite was used or has expired".into()))?;
    let person = get(tx, &used.get::<_, String>(0)).await?;
    let sign_in_link: bool = used.get(1);
    if person.removed_at.is_some() {
        return Err(Error::Invalid(format!("{} was removed", person.name)));
    }
    // A key may have made several invites before anyone registered: only
    // the first one used counts. The lock makes two used at once take turns.
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('first-person:' || $1::text))",
        &[&person.project_id],
    )
    .await?;
    let by_key: bool = tx
        .query_one(
            "SELECT created_by_kind = 'key' FROM agent_runtime.people WHERE id::text = $1",
            &[&person.id],
        )
        .await?
        .get(0);
    // A sign-in link was made by an admin or from the server's shell for
    // someone already in the project: the first person's rule is not its
    // business.
    if by_key && !sign_in_link && has_passkey(tx, &person.project_id).await? {
        return Err(only_the_first());
    }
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
             WHERE person_id::text = $1 AND credential <> '{}' ORDER BY created_at",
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
        "INSERT INTO agent_runtime.sessions (hash, person_id, passkey_id, expires_at, last_used_at)
         VALUES ($1, $2::text::uuid, $3::text::uuid, $4, now())",
        &[
            &hash(&session),
            &person.id,
            &passkey_id,
            &(Utc::now() + Duration::days(SESSION_MAX_DAYS)),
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
    let used = tx
        .execute(
            "UPDATE agent_runtime.passkeys SET credential = $2, last_used_at = now()
             WHERE id::text = $1 AND credential <> '{}'",
            &[&passkey_id, credential],
        )
        .await?;
    if used == 0 {
        return Err(Error::Forbidden(
            "this person was removed from the project".into(),
        ));
    }
    Ok(())
}

/// Removes someone who has left: every way they had of signing in stops
/// working at once, and their history stays. Done by another person, so a
/// project always keeps someone who can sign in. Recorded as
/// `person.removed`.
pub async fn remove(tx: &Transaction<'_>, by: &Person, id: &str) -> Result<Person, Error> {
    // Two people removing each other take turns, and the second is refused.
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('remove-person:' || $1::text))",
        &[&by.project_id],
    )
    .await?;
    if get(tx, &by.id).await?.removed_at.is_some() {
        return Err(Error::Forbidden("you were removed from the project".into()));
    }
    let person = get(tx, id).await?;
    if person.project_id != by.project_id {
        return Err(Error::NotFound("person".into()));
    }
    if person.id == by.id {
        return Err(Error::Invalid(
            "you cannot remove yourself: ask another person".into(),
        ));
    }
    if person.removed_at.is_some() {
        return Err(Error::Invalid(format!(
            "{} was removed already",
            person.name
        )));
    }
    if person.role == Role::Admin {
        last_admin(tx, &person, "remove").await?;
    }
    // Sessions last, so one being opened meanwhile is ended too: each way in
    // is a row that the opening also changes, so this waits for it. A
    // passkey's credential is emptied, which an older release cannot use
    // either.
    for change in [
        "UPDATE agent_runtime.people SET removed_at = now() WHERE id::text = $1",
        "UPDATE agent_runtime.invites SET used_at = now() WHERE person_id::text = $1 AND used_at IS NULL",
        "UPDATE agent_runtime.recovery_codes SET used_at = now() WHERE person_id::text = $1 AND used_at IS NULL",
        "UPDATE agent_runtime.passkeys SET credential = '{}' WHERE person_id::text = $1",
        "UPDATE agent_runtime.sessions SET ended_at = now() WHERE person_id::text = $1 AND ended_at IS NULL",
    ] {
        tx.execute(change, &[&person.id]).await?;
    }
    let event = audit::append(
        tx,
        &by.project_id,
        Entry {
            actor: by.actor(),
            action: "person.removed".into(),
            target_kind: "person".into(),
            target_id: person.id.clone(),
            data: audit::data(&serde_json::json!({ "name": person.name })),
        },
    )
    .await?;
    admins::tell(
        tx,
        &by.project_id,
        &event,
        Severity::Action,
        &format!("{} was removed", person.name),
        &format!(
            "{} removed {}, who was {}. Their passkeys, recovery codes and sessions stopped working.",
            by.name,
            person.name,
            person.role.as_str()
        ),
    )
    .await?;
    get(tx, &person.id).await
}

/// Refuses to take away the project's last admin: someone must always be
/// able to change who may act. The caller holds the project's people lock.
async fn last_admin(tx: &Transaction<'_>, person: &Person, what: &str) -> Result<(), Error> {
    let row = tx
        .query_one(
            "SELECT count(*) FROM agent_runtime.people
             WHERE project_id::text = $1 AND role = 'admin' AND removed_at IS NULL AND id::text <> $2",
            &[&person.project_id, &person.id],
        )
        .await?;
    let others: i64 = row.get(0);
    if others == 0 {
        return Err(Error::Invalid(format!(
            "{} is the project's last admin: make someone else an admin before you {what} them",
            person.name
        )));
    }
    Ok(())
}

/// Gives a person another role, recorded as `person.role_changed` with
/// the role before and after. The project's last admin keeps theirs.
pub async fn set_role(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    role: Role,
) -> Result<Person, Error> {
    // The same lock as removing: two admins changing each other's roles
    // take turns, so one of them stays an admin.
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('remove-person:' || $1::text))",
        &[&project_id],
    )
    .await?;
    let person = get(tx, id).await?;
    if person.project_id != project_id {
        return Err(Error::NotFound("person".into()));
    }
    if person.removed_at.is_some() {
        return Err(Error::Invalid(format!("{} was removed", person.name)));
    }
    if person.role == role {
        return Ok(person);
    }
    if person.role == Role::Admin {
        last_admin(tx, &person, "change the role of").await?;
    }
    tx.execute(
        "UPDATE agent_runtime.people SET role = $2 WHERE id::text = $1",
        &[&person.id, &role.as_str()],
    )
    .await?;
    let event = audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "person.role_changed".into(),
            target_kind: "person".into(),
            target_id: person.id.clone(),
            data: audit::data(&serde_json::json!({
                "name": person.name,
                "from": person.role.as_str(),
                "to": role.as_str(),
            })),
        },
    )
    .await?;
    let by = admins::name_of(tx, actor).await?;
    admins::tell(
        tx,
        project_id,
        &event,
        Severity::Action,
        &format!("{} is now {}", person.name, role.as_str()),
        &format!(
            "{by} changed {}'s access from {} to {}.",
            person.name,
            person.role.as_str(),
            role.as_str()
        ),
    )
    .await?;
    get(tx, &person.id).await
}

/// What a person confirmed with their passkey (RFC 0011): the words the
/// application showed them, which the passkey signed.
#[derive(Clone, Debug, Serialize)]
pub struct Confirmed {
    pub person_id: String,
    pub what: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub confirmed_at: DateTime<Utc>,
}

/// The longest `what` a person may be asked to confirm.
pub const CONFIRM_MAX_CHARS: usize = 200;

/// Checks the words a person is asked to confirm: 1 to
/// [`CONFIRM_MAX_CHARS`] characters, not only spaces.
pub fn check_confirm(what: &str) -> Result<(), Error> {
    let n = what.trim().chars().count();
    if n == 0 || what.chars().count() > CONFIRM_MAX_CHARS {
        return Err(Error::Invalid(format!(
            "what to confirm is 1 to {CONFIRM_MAX_CHARS} characters"
        )));
    }
    Ok(())
}

/// Records that `person`'s passkey has just confirmed `what`, as
/// `person.confirmed`. It changes nothing else: the application acts on
/// the answer.
pub async fn confirmed(
    tx: &Transaction<'_>,
    person: &Person,
    what: &str,
) -> Result<Confirmed, Error> {
    check_confirm(what)?;
    audit::append(
        tx,
        &person.project_id,
        Entry {
            actor: person.actor(),
            action: "person.confirmed".into(),
            target_kind: "person".into(),
            target_id: person.id.clone(),
            data: audit::data(&serde_json::json!({ "what": what })),
        },
    )
    .await?;
    Ok(Confirmed {
        person_id: person.id.clone(),
        what: what.to_string(),
        confirmed_at: Utc::now(),
    })
}

/// The session a request came with: which one, and whether it is a
/// device's, which may not do everything a passkey's may (RFC 0010).
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub id: String,
    pub device: bool,
    /// Whether the person signed in for it in the last [`FRESH_MINUTES`].
    pub fresh: bool,
}

/// How long after signing in a session may give someone a way in, or take
/// one away. A session found later, in a log or on an unlocked machine,
/// may not.
pub const FRESH_MINUTES: i64 = 10;

/// The person a session belongs to, and the session, while it has not
/// ended or expired. A session's `expires_at` is fixed when it opens: the
/// longest it may last, [`SESSION_MAX_DAYS`] for a passkey's and
/// [`DEVICE_SESSION_MAX_DAYS`] for a device's. Before that it lasts
/// [`SESSION_HOURS`], or [`DEVICE_SESSION_DAYS`], from its last use, so
/// using it renews it: only `last_used_at` moves, written at most once a
/// minute so a busy session is not a write per request, and the server's
/// role cannot move a session past its longest.
pub async fn session<C: GenericClient>(
    c: &C,
    token: &str,
) -> Result<Option<(Person, Session)>, Error> {
    if !token.starts_with(SESSION_START) {
        return Ok(None);
    }
    let row = c
        .query_opt(
            &format!(
                "SELECT person_id::text, id::text, name IS NOT NULL,
                     last_used_at IS NULL OR last_used_at < now() - interval '1 minute',
                     created_at > now() - make_interval(mins => $4::int)
                 FROM agent_runtime.sessions
                 WHERE hash = $1 AND ended_at IS NULL AND {ENDS} > now()
                   AND NOT EXISTS (SELECT 1 FROM agent_runtime.people p
                                   WHERE p.id = person_id AND p.removed_at IS NOT NULL)"
            ),
            &[
                &hash(token),
                &(SESSION_HOURS as i32),
                &(DEVICE_SESSION_DAYS as i32),
                &(FRESH_MINUTES as i32),
            ],
        )
        .await?;
    let Some(r) = row else {
        return Ok(None);
    };
    let (person_id, id, device, stale): (String, String, bool, bool) =
        (r.get(0), r.get(1), r.get(2), r.get(3));
    let fresh: bool = r.get(4);
    if stale {
        c.execute(
            "UPDATE agent_runtime.sessions SET last_used_at = now() WHERE id = $1::text::uuid",
            &[&id],
        )
        .await?;
    }
    let person = get(c, &person_id).await?;
    Ok(Some((person, Session { id, device, fresh })))
}

/// When a session ends if not used again: its longest, or the window from
/// its last use, whichever is sooner. `$2` is a passkey session's window in
/// hours, `$3` a device session's in days.
const ENDS: &str = "least(expires_at, coalesce(last_used_at, created_at) + CASE WHEN name IS NULL
         THEN make_interval(hours => $2::int) ELSE make_interval(days => $3::int) END)";

/// One of a person's open sessions, as they list them.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct SessionRecord {
    pub id: String,
    /// `passkey` for one opened by a passkey's ceremony, `device` for one
    /// issued to a device.
    pub kind: &'static str,
    /// A device session's name; none for a passkey's.
    pub name: Option<String>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub last_used_at: Option<DateTime<Utc>>,
    /// When it ends if not used again.
    #[serde(serialize_with = "crate::time::serialize")]
    pub expires_at: DateTime<Utc>,
    /// Whether it is the session that asked.
    pub current: bool,
}

/// A device session just issued, its token shown once.
pub struct Issued {
    pub session: SessionRecord,
    pub token: String,
}

/// Issues a session to one of `person`'s devices, by the passkey session
/// `by` (RFC 0010). Recorded as `session.issued` with its name.
pub async fn issue_device(
    tx: &Transaction<'_>,
    person: &Person,
    by: &Session,
    name: &str,
) -> Result<Issued, Error> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(Error::Invalid(
            "a device session's name is 1 to 60 characters".into(),
        ));
    }
    if by.device {
        return Err(Error::Forbidden(
            "a device session cannot issue another".into(),
        ));
    }
    let token = token(SESSION_START)?;
    let row = tx
        .query_one(
            "INSERT INTO agent_runtime.sessions
                 (hash, person_id, name, issued_by, expires_at, last_used_at)
             VALUES ($1, $2::text::uuid, $3, $4::text::uuid,
                     now() + make_interval(days => $5::int), now())
             RETURNING id::text, created_at, last_used_at,
                 least(expires_at, now() + make_interval(days => $6::int))",
            &[
                &hash(&token),
                &person.id,
                &name,
                &by.id,
                &(DEVICE_SESSION_MAX_DAYS as i32),
                &(DEVICE_SESSION_DAYS as i32),
            ],
        )
        .await?;
    let session = SessionRecord {
        id: row.get(0),
        kind: "device",
        name: Some(name.to_string()),
        created_at: row.get(1),
        last_used_at: row.get(2),
        expires_at: row.get(3),
        current: false,
    };
    audit::append(
        tx,
        &person.project_id,
        Entry {
            actor: person.actor(),
            action: "session.issued".into(),
            target_kind: "session".into(),
            target_id: session.id.clone(),
            data: audit::data(&serde_json::json!({ "name": name })),
        },
    )
    .await?;
    Ok(Issued { session, token })
}

/// A person's open sessions, newest first; `current` is the asking one.
pub async fn sessions<C: GenericClient>(
    c: &C,
    person_id: &str,
    current: &str,
) -> Result<Vec<SessionRecord>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT id::text, name, created_at, last_used_at, {ENDS}
                 FROM agent_runtime.sessions
                 WHERE person_id = $1::text::uuid AND ended_at IS NULL AND {ENDS} > now()
                 ORDER BY created_at DESC"
            ),
            &[
                &person_id,
                &(SESSION_HOURS as i32),
                &(DEVICE_SESSION_DAYS as i32),
            ],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let id: String = r.get(0);
            let name: Option<String> = r.get(1);
            SessionRecord {
                current: id == current,
                kind: if name.is_some() { "device" } else { "passkey" },
                id,
                name,
                created_at: r.get(2),
                last_used_at: r.get(3),
                expires_at: r.get(4),
            }
        })
        .collect())
}

/// Ends one of `person`'s own sessions, recorded as `session.ended`. Ending
/// a passkey session leaves the device sessions it issued.
pub async fn end_session(tx: &Transaction<'_>, person: &Person, id: &str) -> Result<(), Error> {
    let ended = tx
        .execute(
            "UPDATE agent_runtime.sessions SET ended_at = now()
             WHERE id::text = $1 AND person_id = $2::text::uuid AND ended_at IS NULL",
            &[&id, &person.id],
        )
        .await?;
    if ended == 0 {
        return Err(Error::NotFound(format!("session {id}")));
    }
    audit::append(
        tx,
        &person.project_id,
        Entry {
            actor: person.actor(),
            action: "session.ended".into(),
            target_kind: "session".into(),
            target_id: id.to_string(),
            data: String::new(),
        },
    )
    .await?;
    Ok(())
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

/// One of a person's passkeys, as a list shows it: never its key.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PasskeyInfo {
    pub id: String,
    pub name: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub last_used_at: Option<DateTime<Utc>>,
}

/// A person's passkeys, oldest first, without their keys.
pub async fn passkey_list<C: GenericClient>(
    c: &C,
    person_id: &str,
) -> Result<Vec<PasskeyInfo>, Error> {
    let rows = c
        .query(
            "SELECT id::text, name, created_at, last_used_at FROM agent_runtime.passkeys
             WHERE person_id::text = $1 AND credential <> '{}' ORDER BY created_at, id",
            &[&person_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| PasskeyInfo {
            id: r.get(0),
            name: r.get(1),
            created_at: r.get(2),
            last_used_at: r.get(3),
        })
        .collect())
}

/// How many recovery codes a person is given at a time.
pub const RECOVERY_CODES: usize = 10;

/// The letters a recovery code is made of: no 0, O, 1 or I, which are read
/// one for another.
const CODE_LETTERS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// A recovery code: 16 letters in four groups, such as `QX7M-...`, 80 bits.
fn recovery_code() -> Result<String, Error> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| Error::Invalid(format!("no randomness: {e}")))?;
    let letters: Vec<char> = bytes
        .iter()
        .map(|b| CODE_LETTERS[(*b as usize) % CODE_LETTERS.len()] as char)
        .collect();
    Ok(letters
        .chunks(4)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("-"))
}

/// A code as it is kept: its letters alone, in capitals, so a code typed in
/// lower case or without its dashes is the same code.
fn normalised(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Gives a person a new set of recovery codes, answered once and kept only
/// as hashes; the codes they had and did not use stop working. Recorded as
/// `recovery_codes.made`.
pub async fn make_recovery_codes(
    tx: &Transaction<'_>,
    person: &Person,
) -> Result<Vec<String>, Error> {
    tx.execute(
        "UPDATE agent_runtime.recovery_codes SET used_at = now()
         WHERE person_id::text = $1 AND used_at IS NULL",
        &[&person.id],
    )
    .await?;
    let mut codes = Vec::with_capacity(RECOVERY_CODES);
    for _ in 0..RECOVERY_CODES {
        let code = recovery_code()?;
        tx.execute(
            "INSERT INTO agent_runtime.recovery_codes (hash, person_id) VALUES ($1, $2::text::uuid)",
            &[&hash(&normalised(&code)), &person.id],
        )
        .await?;
        codes.push(code);
    }
    audit::append(
        tx,
        &person.project_id,
        Entry {
            actor: person.actor(),
            action: "recovery_codes.made".into(),
            target_kind: "person".into(),
            target_id: person.id.clone(),
            data: audit::data(&serde_json::json!({ "count": RECOVERY_CODES })),
        },
    )
    .await?;
    Ok(codes)
}

/// What signing in with a recovery code gives: who, their session, and how
/// many codes they have left.
pub struct Recovered {
    pub person: Person,
    pub session: String,
    pub left: i64,
}

/// Signs a person in with one of their recovery codes, which then cannot be
/// used again. Recorded as `person.recovered`, with how many are left.
pub async fn recover(tx: &Transaction<'_>, code: &str) -> Result<Recovered, Error> {
    let row = tx
        .query_opt(
            "UPDATE agent_runtime.recovery_codes SET used_at = now()
             WHERE hash = $1 AND used_at IS NULL RETURNING person_id::text",
            &[&hash(&normalised(code))],
        )
        .await?
        .ok_or_else(|| {
            Error::Invalid("that recovery code is not right, or was used already".into())
        })?;
    let person = get(tx, &row.get::<_, String>(0)).await?;
    let left: i64 = tx
        .query_one(
            "SELECT count(*) FROM agent_runtime.recovery_codes
             WHERE person_id::text = $1 AND used_at IS NULL",
            &[&person.id],
        )
        .await?
        .get(0);
    let session = token(SESSION_START)?;
    tx.execute(
        "INSERT INTO agent_runtime.sessions (hash, person_id, expires_at, last_used_at)
         VALUES ($1, $2::text::uuid, $3, now())",
        &[
            &hash(&session),
            &person.id,
            &(Utc::now() + Duration::days(SESSION_MAX_DAYS)),
        ],
    )
    .await?;
    audit::append(
        tx,
        &person.project_id,
        Entry {
            actor: person.actor(),
            action: "person.recovered".into(),
            target_kind: "person".into(),
            target_id: person.id.clone(),
            data: audit::data(&serde_json::json!({ "left": left })),
        },
    )
    .await?;
    Ok(Recovered {
        person,
        session,
        left,
    })
}

/// How many recovery codes a person has left.
pub async fn recovery_codes_left<C: GenericClient>(c: &C, person_id: &str) -> Result<i64, Error> {
    let row = c
        .query_one(
            "SELECT count(*) FROM agent_runtime.recovery_codes
             WHERE person_id::text = $1 AND used_at IS NULL",
            &[&person_id],
        )
        .await?;
    Ok(row.get(0))
}

/// Removes one of a person's own passkeys (RFC 0061): its credential is
/// emptied, as a removed person's are, and the sessions it opened end. The
/// last one is refused, so nobody locks themselves out. Recorded as
/// `passkey.removed`.
pub async fn remove_passkey(tx: &Transaction<'_>, person: &Person, id: &str) -> Result<(), Error> {
    // The person's row, locked, so two removals at once take turns and the
    // count below stays true.
    tx.execute(
        "SELECT 1 FROM agent_runtime.people WHERE id::text = $1 FOR UPDATE",
        &[&person.id],
    )
    .await?;
    let mine = passkey_list(tx, &person.id).await?;
    let Some(passkey) = mine.iter().find(|p| p.id == id) else {
        return Err(Error::NotFound("passkey".into()));
    };
    if mine.len() == 1 {
        return Err(Error::Invalid(
            "this is your last passkey: add another before you remove it".into(),
        ));
    }
    tx.execute(
        "UPDATE agent_runtime.passkeys SET credential = '{}' WHERE id::text = $1",
        &[&id],
    )
    .await?;
    tx.execute(
        "UPDATE agent_runtime.sessions SET ended_at = now()
         WHERE passkey_id::text = $1 AND ended_at IS NULL",
        &[&id],
    )
    .await?;
    audit::append(
        tx,
        &person.project_id,
        Entry {
            actor: person.actor(),
            action: "passkey.removed".into(),
            target_kind: "passkey".into(),
            target_id: id.to_string(),
            data: audit::data(&serde_json::json!({ "name": passkey.name })),
        },
    )
    .await?;
    Ok(())
}

/// A link that lets someone already in the project make a passkey and stay
/// the same person, with their history, role and notices (RFC 0061): for a
/// lost device, or a server whose address moved to another domain. Good
/// once within [`INVITE_HOURS`]; earlier links stop working. With
/// `remove_old`, their passkeys, recovery codes and sessions stop working
/// at once. Recorded as `person.sign_in_link_made`.
pub async fn sign_in_link(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    remove_old: bool,
) -> Result<Invited, Error> {
    let person = get(tx, id).await?;
    if person.project_id != project_id {
        return Err(Error::NotFound("person".into()));
    }
    if person.removed_at.is_some() {
        return Err(Error::Invalid(format!(
            "{} was removed: invite them again instead",
            person.name
        )));
    }
    let mut changes = vec![
        "UPDATE agent_runtime.invites SET used_at = now() WHERE person_id::text = $1 AND used_at IS NULL",
    ];
    if remove_old {
        changes.extend([
            "UPDATE agent_runtime.recovery_codes SET used_at = now() WHERE person_id::text = $1 AND used_at IS NULL",
            "UPDATE agent_runtime.passkeys SET credential = '{}' WHERE person_id::text = $1",
            "UPDATE agent_runtime.sessions SET ended_at = now() WHERE person_id::text = $1 AND ended_at IS NULL",
        ]);
    }
    for change in changes {
        tx.execute(change, &[&person.id]).await?;
    }
    let code = token(INVITE_START)?;
    let expires_at = Utc::now() + Duration::hours(INVITE_HOURS);
    tx.execute(
        "INSERT INTO agent_runtime.invites (hash, person_id, expires_at, sign_in_link)
         VALUES ($1, $2::text::uuid, $3, true)",
        &[&hash(&code), &person.id, &expires_at],
    )
    .await?;
    let event = audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "person.sign_in_link_made".into(),
            target_kind: "person".into(),
            target_id: person.id.clone(),
            data: audit::data(&serde_json::json!({
                "name": person.name, "removed_old": remove_old,
            })),
        },
    )
    .await?;
    // A link lets whoever holds it in as this person: from the shell it is
    // urgent, since it passes every check a person's would.
    let by = admins::name_of(tx, actor).await?;
    let (severity, title) = if actor.kind == "system" {
        (
            Severity::Urgent,
            format!(
                "A sign-in link for {} was made from the server's shell",
                person.name
            ),
        )
    } else {
        (
            Severity::Action,
            format!("{by} made a sign-in link for {}", person.name),
        )
    };
    let old = if remove_old {
        "Their passkeys, recovery codes and sessions stopped working."
    } else {
        "Their passkeys still work."
    };
    admins::tell(
        tx,
        project_id,
        &event,
        severity,
        &title,
        &format!(
            "{by} made a link that lets whoever opens it sign in as {}, once within {INVITE_HOURS} hours. {old}",
            person.name
        ),
    )
    .await?;
    Ok(Invited {
        person: get(tx, &person.id).await?,
        code,
        expires_at,
    })
}

/// A person of a project found by id, or by name when only one person who
/// was not removed has it: for the server's shell.
pub async fn find<C: GenericClient>(c: &C, project_id: &str, who: &str) -> Result<Person, Error> {
    let all = list(c, project_id).await?;
    if let Some(p) = all.iter().find(|p| p.id == who) {
        return Ok(p.clone());
    }
    let named: Vec<&Person> = all
        .iter()
        .filter(|p| p.removed_at.is_none() && p.name.eq_ignore_ascii_case(who.trim()))
        .collect();
    match named.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(Error::NotFound(format!("a person named {who:?}"))),
        _ => Err(Error::Invalid(format!(
            "more than one person is named {who:?}: give their id from the People page"
        ))),
    }
}

/// Keeps another passkey of a signed-in person, and records it as
/// `passkey.registered`. Answers its id.
pub async fn add_another_passkey(
    tx: &Transaction<'_>,
    person: &Person,
    name: &str,
    credential: &Value,
) -> Result<String, Error> {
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
    Ok(passkey_id)
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn a_code_reads_the_same_however_it_is_typed() {
        let code = recovery_code().unwrap();
        assert_eq!(code.len(), 19);
        assert_eq!(code.matches('-').count(), 3);
        assert_eq!(normalised(&code.to_lowercase()), normalised(&code));
        assert_eq!(normalised("ab cd-EF"), "ABCDEF");
    }
}
