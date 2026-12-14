//! The organisation, a framework and not a fixed shape (RFC 0001): grades
//! and roles are records the application defines with its own names;
//! groups hold members; a member is a person or an agent, with a group, a
//! role, a grade and the member it answers to. Nothing here names a level,
//! a role or a department.
//!
//! Every change is a function over the caller's transaction, takes the
//! project's organisation lock, and checks the rules over the whole tree
//! before it returns, so a change that breaks one is refused and, with the
//! caller's transaction, undone. Each is in the project's audit chain.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::keys::project;

/// A grade: an order of seniority and the limits that go with it. The
/// server reads its fields and never its name.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GradeInput {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// An order: higher is more senior.
    pub level: i32,
    /// The highest compute tier a member's runs may use; none caps nothing.
    #[serde(default)]
    pub max_tier: Option<i16>,
    /// The models allowed, each a name or a prefix ending in `*`; empty
    /// allows any.
    #[serde(default)]
    pub models: Vec<String>,
    /// What a new agent of this grade starts with.
    #[serde(default)]
    pub default_model: Option<String>,
    /// The most a member of this grade may hold a day, in US dollars.
    #[serde(default)]
    pub daily_budget_max: Option<f64>,
    /// The tools this grade may be given; none allows any.
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// The kinds of proposal this grade may decide.
    #[serde(default)]
    pub may_decide: Vec<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Grade {
    pub id: String,
    #[serde(flatten)]
    pub input: GradeInput,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl Grade {
    /// Whether a member of this grade may use `model`.
    pub fn allows_model(&self, model: &str) -> bool {
        self.input.models.is_empty()
            || self.input.models.iter().any(|m| match m.strip_suffix('*') {
                Some(prefix) => model.starts_with(prefix),
                None => m == model,
            })
    }

    /// Whether a member of this grade may be given `tool`.
    pub fn allows_tool(&self, tool: &str) -> bool {
        self.input
            .tools
            .as_ref()
            .is_none_or(|tools| tools.iter().any(|t| t == tool))
    }
}

/// A role: what a member does, and what an agent in it starts with.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RoleInput {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The tools an agent in this role starts with.
    #[serde(default)]
    pub tools: Vec<String>,
    /// Other settings an agent in this role starts with.
    #[serde(default)]
    pub settings: Value,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Role {
    pub id: String,
    #[serde(flatten)]
    pub input: RoleInput,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
}

/// A group: a team, a department, a desk.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GroupInput {
    pub name: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    /// A member of this group who leads it.
    #[serde(default)]
    pub lead_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Group {
    pub id: String,
    #[serde(flatten)]
    pub input: GroupInput,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
}

/// A member's place: the parts that may change.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub name: String,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub role_id: Option<String>,
    #[serde(default)]
    pub grade_id: Option<String>,
    /// The member this one answers to.
    #[serde(default)]
    pub manager_id: Option<String>,
}

/// A person or an agent in the project.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Member {
    pub id: String,
    /// `person` or `agent`.
    pub kind: String,
    /// The person, for a person.
    pub person_id: Option<String>,
    #[serde(flatten)]
    pub place: Place,
    /// `active`, `paused` (it starts no run until resumed) or `retired`
    /// (it starts no run until reinstated as active).
    pub status: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
}

/// A slug: lower-case letters, digits and `_`, starting with a letter.
fn slug_ok(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
        && s.len() <= 40
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn name_ok(name: &str, what: &str, max: usize) -> Result<String, Error> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > max {
        return Err(Error::Invalid(format!("{what} is 1 to {max} characters")));
    }
    Ok(name.to_string())
}

/// Takes the project's organisation lock until the transaction ends, so
/// two changes never check the tree against each other's half-made state.
async fn lock(tx: &Transaction<'_>, project_id: &str) -> Result<(), Error> {
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('org:' || $1::text))",
        &[&project_id],
    )
    .await?;
    Ok(())
}

async fn record(
    tx: &Transaction<'_>,
    project_id: &str,
    actor: &Actor,
    action: &str,
    kind: &str,
    id: &str,
    data: Value,
) -> Result<(), Error> {
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: action.into(),
            target_kind: kind.into(),
            target_id: id.into(),
            data: audit::data(&data),
        },
    )
    .await?;
    Ok(())
}

// Grades.

fn check_grade(g: &mut GradeInput) -> Result<(), Error> {
    g.slug = g.slug.trim().to_string();
    if !slug_ok(&g.slug) {
        return Err(Error::Invalid(
            "a slug is lower-case letters, digits and _, starting with a letter, up to 40".into(),
        ));
    }
    g.name = name_ok(&g.name, "a grade's name", 60)?;
    if !(0..=100).contains(&g.level) {
        return Err(Error::Invalid("a grade's level is 0 to 100".into()));
    }
    if let Some(t) = g.max_tier
        && !(0..=5).contains(&t)
    {
        return Err(Error::Invalid("a tier is T0 to T5".into()));
    }
    if let Some(b) = g.daily_budget_max
        && !(b > 0.0 && b <= 10_000.0)
    {
        return Err(Error::Invalid(
            "a daily budget limit is more than $0 and at most $10,000".into(),
        ));
    }
    if let Some(m) = &g.default_model {
        let probe = Grade {
            id: String::new(),
            input: g.clone(),
            created_at: Utc::now(),
        };
        if !probe.allows_model(m) {
            return Err(Error::Invalid(format!(
                "the default model {m:?} is not one this grade allows"
            )));
        }
    }
    Ok(())
}

const GRADE_COLUMNS: &str = "id::text, slug, name, description, level, max_tier, models,
     default_model, daily_budget_max, tools, may_decide, created_at";

fn scan_grade(r: &tokio_postgres::Row) -> Grade {
    Grade {
        id: r.get(0),
        input: GradeInput {
            slug: r.get(1),
            name: r.get(2),
            description: r.get(3),
            level: r.get(4),
            max_tier: r.get(5),
            models: r.get(6),
            default_model: r.get(7),
            daily_budget_max: r.get(8),
            tools: r.get(9),
            may_decide: r.get(10),
        },
        created_at: r.get(11),
    }
}

/// Defines a grade, or replaces one with `id`, and records it.
pub async fn put_grade(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: Option<&str>,
    mut g: GradeInput,
) -> Result<Grade, Error> {
    check_grade(&mut g)?;
    project(tx, project_id).await?;
    lock(tx, project_id).await?;
    let taken = tx
        .query_opt(
            "SELECT id::text FROM agent_runtime.grades WHERE project_id = $1::text::uuid AND slug = $2",
            &[&project_id, &g.slug],
        )
        .await?
        .map(|r| r.get::<_, String>(0));
    if taken.is_some() && taken.as_deref() != id {
        return Err(Error::Exists(format!("a grade {:?}", g.slug)));
    }
    let params: [&(dyn tokio_postgres::types::ToSql + Sync); 11] = [
        &project_id,
        &g.slug,
        &g.name,
        &g.description,
        &g.level,
        &g.max_tier,
        &g.models,
        &g.default_model,
        &g.daily_budget_max,
        &g.tools,
        &g.may_decide,
    ];
    let row = match id {
        None => tx.query_one(
            &format!(
                "INSERT INTO agent_runtime.grades (project_id, slug, name, description, level, max_tier,
                     models, default_model, daily_budget_max, tools, may_decide)
                 VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING {GRADE_COLUMNS}"
            ),
            &params,
        )
        .await?,
        Some(id) => {
            let mut with_id = params.to_vec();
            with_id.push(&id);
            tx.query_opt(
                &format!(
                    "UPDATE agent_runtime.grades SET slug = $2, name = $3, description = $4, level = $5,
                         max_tier = $6, models = $7, default_model = $8, daily_budget_max = $9,
                         tools = $10, may_decide = $11
                     WHERE project_id = $1::text::uuid AND id::text = $12 RETURNING {GRADE_COLUMNS}"
                ),
                &with_id,
            )
            .await?
            .ok_or_else(|| Error::NotFound("grade".into()))?
        }
    };
    let grade = scan_grade(&row);
    let action = if id.is_none() {
        "grade.created"
    } else {
        "grade.changed"
    };
    let data = serde_json::to_value(&grade.input).unwrap_or(Value::Null);
    record(tx, project_id, actor, action, "grade", &grade.id, data).await?;
    Ok(grade)
}

/// The project's grades, most senior first.
pub async fn grades<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Grade>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {GRADE_COLUMNS} FROM agent_runtime.grades WHERE project_id = $1::text::uuid
                 ORDER BY level DESC, slug"
            ),
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(scan_grade).collect())
}

// Roles.

const ROLE_COLUMNS: &str = "id::text, slug, name, description, tools, settings, created_at";

fn scan_role(r: &tokio_postgres::Row) -> Role {
    Role {
        id: r.get(0),
        input: RoleInput {
            slug: r.get(1),
            name: r.get(2),
            description: r.get(3),
            tools: r.get(4),
            settings: r.get(5),
        },
        created_at: r.get(6),
    }
}

/// Defines a role, or replaces one with `id`, and records it.
pub async fn put_role(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: Option<&str>,
    mut r: RoleInput,
) -> Result<Role, Error> {
    r.slug = r.slug.trim().to_string();
    if !slug_ok(&r.slug) {
        return Err(Error::Invalid(
            "a slug is lower-case letters, digits and _, starting with a letter, up to 40".into(),
        ));
    }
    r.name = name_ok(&r.name, "a role's name", 60)?;
    if r.settings.is_null() {
        r.settings = Value::Object(Default::default());
    }
    if !r.settings.is_object() {
        return Err(Error::Invalid("a role's settings are an object".into()));
    }
    project(tx, project_id).await?;
    lock(tx, project_id).await?;
    let taken = tx
        .query_opt(
            "SELECT id::text FROM agent_runtime.roles WHERE project_id = $1::text::uuid AND slug = $2",
            &[&project_id, &r.slug],
        )
        .await?
        .map(|row| row.get::<_, String>(0));
    if taken.is_some() && taken.as_deref() != id {
        return Err(Error::Exists(format!("a role {:?}", r.slug)));
    }
    let row = match id {
        None => tx
            .query_one(
                &format!(
                    "INSERT INTO agent_runtime.roles (project_id, slug, name, description, tools, settings)
                     VALUES ($1::text::uuid, $2, $3, $4, $5, $6) RETURNING {ROLE_COLUMNS}"
                ),
                &[&project_id, &r.slug, &r.name, &r.description, &r.tools, &r.settings],
            )
            .await?,
        Some(id) => tx
            .query_opt(
                &format!(
                    "UPDATE agent_runtime.roles SET slug = $2, name = $3, description = $4, tools = $5,
                         settings = $6
                     WHERE project_id = $1::text::uuid AND id::text = $7 RETURNING {ROLE_COLUMNS}"
                ),
                &[&project_id, &r.slug, &r.name, &r.description, &r.tools, &r.settings, &id],
            )
            .await?
            .ok_or_else(|| Error::NotFound("role".into()))?,
    };
    let role = scan_role(&row);
    let action = if id.is_none() {
        "role.created"
    } else {
        "role.changed"
    };
    let data = serde_json::json!({ "slug": role.input.slug, "name": role.input.name });
    record(tx, project_id, actor, action, "role", &role.id, data).await?;
    Ok(role)
}

/// The project's roles, by slug.
pub async fn roles<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Role>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {ROLE_COLUMNS} FROM agent_runtime.roles WHERE project_id = $1::text::uuid ORDER BY slug"
            ),
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(scan_role).collect())
}

// Groups.

const GROUP_COLUMNS: &str = "id::text, name, parent_id::text, lead_id::text, created_at";

fn scan_group(r: &tokio_postgres::Row) -> Group {
    Group {
        id: r.get(0),
        input: GroupInput {
            name: r.get(1),
            parent_id: r.get(2),
            lead_id: r.get(3),
        },
        created_at: r.get(4),
    }
}

/// Makes a group, or replaces one with `id`, checks the tree, and records it.
pub async fn put_group(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: Option<&str>,
    g: GroupInput,
) -> Result<Group, Error> {
    match id {
        Some(id) => write_group(tx, actor, project_id, Target::Existing(id), g).await,
        None => write_group(tx, actor, project_id, Target::New(None), g).await,
    }
}

/// Creates a group, with the id the caller chose when it gives one: an
/// application keeping its own copy of the organisation makes the group
/// in its own transaction with the same id first, so the two cannot fall
/// out of step (`client_id`).
pub async fn create_group(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: Option<&str>,
    g: GroupInput,
) -> Result<Group, Error> {
    let id = id.map(client_id).transpose()?;
    write_group(tx, actor, project_id, Target::New(id.as_deref()), g).await
}

/// Which group a write is for.
enum Target<'a> {
    /// A new one, with the caller's id or a new one.
    New(Option<&'a str>),
    Existing(&'a str),
}

/// An id a caller chose for something it creates: a UUID, written in
/// lower case.
pub fn client_id(id: &str) -> Result<String, Error> {
    let id = id.trim().to_ascii_lowercase();
    let shape_ok = id.len() == 36
        && id.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        });
    if shape_ok {
        Ok(id)
    } else {
        Err(Error::Invalid(format!("{id:?} is not a UUID")))
    }
}

/// A row with that id exists already.
fn taken_id(e: Error) -> Error {
    match &e {
        Error::Database(db)
            if db.code() == Some(&tokio_postgres::error::SqlState::UNIQUE_VIOLATION) =>
        {
            Error::Exists("something with that id".into())
        }
        _ => e,
    }
}

async fn write_group(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    target: Target<'_>,
    mut g: GroupInput,
) -> Result<Group, Error> {
    let id = match target {
        Target::Existing(id) => Some(id),
        Target::New(_) => None,
    };
    g.name = name_ok(&g.name, "a group's name", 60)?;
    project(tx, project_id).await?;
    lock(tx, project_id).await?;
    let taken = tx
        .query_opt(
            "SELECT id::text FROM agent_runtime.groups WHERE project_id = $1::text::uuid AND lower(name) = lower($2)",
            &[&project_id, &g.name],
        )
        .await?
        .map(|row| row.get::<_, String>(0));
    if taken.is_some() && taken.as_deref() != id {
        return Err(Error::Exists(format!("a group named {:?}", g.name)));
    }
    let row = match target {
        Target::New(new_id) => tx
            .query_one(
                &format!(
                    "INSERT INTO agent_runtime.groups (id, project_id, name, parent_id, lead_id)
                     VALUES (coalesce($5::text::uuid, gen_random_uuid()), $1::text::uuid, $2,
                             $3::text::uuid, $4::text::uuid) RETURNING {GROUP_COLUMNS}"
                ),
                &[&project_id, &g.name, &g.parent_id, &g.lead_id, &new_id],
            )
            .await
            .map_err(refused_reference)
            .map_err(taken_id)?,
        Target::Existing(id) => tx
            .query_opt(
                &format!(
                    "UPDATE agent_runtime.groups SET name = $2, parent_id = $3::text::uuid, lead_id = $4::text::uuid
                     WHERE project_id = $1::text::uuid AND id::text = $5 RETURNING {GROUP_COLUMNS}"
                ),
                &[&project_id, &g.name, &g.parent_id, &g.lead_id, &id],
            )
            .await
            .map_err(refused_reference)?
            .ok_or_else(|| Error::NotFound("group".into()))?,
    };
    let group = scan_group(&row);
    check_tree(tx, project_id).await?;
    let action = if id.is_none() {
        "group.created"
    } else {
        "group.changed"
    };
    let data = serde_json::to_value(&group.input).unwrap_or(Value::Null);
    record(tx, project_id, actor, action, "group", &group.id, data).await?;
    Ok(group)
}

/// The project's groups, by name.
pub async fn groups<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Group>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {GROUP_COLUMNS} FROM agent_runtime.groups WHERE project_id = $1::text::uuid ORDER BY lower(name)"
            ),
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(scan_group).collect())
}

// Members.

const MEMBER_COLUMNS: &str = "id::text, kind, person_id::text, name, group_id::text, role_id::text,
     grade_id::text, manager_id::text, created_at, status";

fn scan_member(r: &tokio_postgres::Row) -> Member {
    Member {
        id: r.get(0),
        kind: r.get(1),
        person_id: r.get(2),
        place: Place {
            name: r.get(3),
            group_id: r.get(4),
            role_id: r.get(5),
            grade_id: r.get(6),
            manager_id: r.get(7),
        },
        created_at: r.get(8),
        status: r.get(9),
    }
}

/// Adds a member: a person of the project, or an agent. Checks the tree,
/// and records it.
pub async fn add_member(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    kind: &str,
    person_id: Option<&str>,
    place: Place,
) -> Result<Member, Error> {
    add_member_with_id(tx, actor, project_id, None, kind, person_id, place).await
}

/// [`add_member`], with the id the caller chose when it gives one, as for
/// [`create_group`].
pub async fn add_member_with_id(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: Option<&str>,
    kind: &str,
    person_id: Option<&str>,
    mut place: Place,
) -> Result<Member, Error> {
    let id = id.map(client_id).transpose()?;
    match (kind, person_id) {
        ("person", Some(pid)) => {
            let person = crate::people::get(tx, pid).await?;
            if person.project_id != project_id {
                return Err(Error::NotFound("person".into()));
            }
            if place.name.trim().is_empty() {
                place.name = person.name;
            }
        }
        ("person", None) => return Err(Error::Invalid("a person member names its person".into())),
        ("agent", None) => {}
        ("agent", Some(_)) => return Err(Error::Invalid("an agent member has no person".into())),
        _ => return Err(Error::Invalid("a member is a person or an agent".into())),
    }
    place.name = name_ok(&place.name, "a member's name", 100)?;
    project(tx, project_id).await?;
    lock(tx, project_id).await?;
    taken_name(tx, project_id, &place.name, None).await?;
    let row = tx
        .query_one(
            &format!(
                "INSERT INTO agent_runtime.members
                     (id, project_id, kind, person_id, name, group_id, role_id, grade_id, manager_id)
                 VALUES (coalesce($9::text::uuid, gen_random_uuid()), $1::text::uuid, $2,
                         $3::text::uuid, $4, $5::text::uuid, $6::text::uuid, $7::text::uuid,
                         $8::text::uuid)
                 RETURNING {MEMBER_COLUMNS}"
            ),
            &[
                &project_id,
                &kind,
                &person_id,
                &place.name,
                &place.group_id,
                &place.role_id,
                &place.grade_id,
                &place.manager_id,
                &id,
            ],
        )
        .await
        .map_err(refused_reference)
        .map_err(taken_id)?;
    let member = scan_member(&row);
    check_tree(tx, project_id).await?;
    let data = serde_json::to_value(&member).unwrap_or(Value::Null);
    record(
        tx,
        project_id,
        actor,
        "member.added",
        "member",
        &member.id,
        data,
    )
    .await?;
    Ok(member)
}

/// Moves a member: a new name, group, role, grade or manager. Checks the
/// tree, and records it.
pub async fn move_member(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    mut place: Place,
) -> Result<Member, Error> {
    place.name = name_ok(&place.name, "a member's name", 100)?;
    lock(tx, project_id).await?;
    taken_name(tx, project_id, &place.name, Some(id)).await?;
    let row = tx
        .query_opt(
            &format!(
                "UPDATE agent_runtime.members SET name = $3, group_id = $4::text::uuid,
                     role_id = $5::text::uuid, grade_id = $6::text::uuid, manager_id = $7::text::uuid
                 WHERE project_id = $1::text::uuid AND id::text = $2 RETURNING {MEMBER_COLUMNS}"
            ),
            &[
                &project_id,
                &id,
                &place.name,
                &place.group_id,
                &place.role_id,
                &place.grade_id,
                &place.manager_id,
            ],
        )
        .await
        .map_err(refused_reference)?
        .ok_or_else(|| Error::NotFound("member".into()))?;
    let member = scan_member(&row);
    check_tree(tx, project_id).await?;
    let data = serde_json::to_value(&member.place).unwrap_or(Value::Null);
    record(
        tx,
        project_id,
        actor,
        "member.moved",
        "member",
        &member.id,
        data,
    )
    .await?;
    Ok(member)
}

/// Sets a member's status, recorded as `member.paused`, `member.resumed`,
/// `member.retired` or `member.reinstated` with the reason. A paused
/// member starts no run until it is resumed; its runs already going carry
/// on. Retiring stops the member leading any group, stops its runs not yet
/// ended, and anyone who answers to it must answer to someone else first.
/// A retired member comes back only as active, reinstated (RFC 0049): it
/// leads no group again until given one, and the tree's rules are checked
/// as for any change, so one whose manager is retired is refused.
pub async fn set_status(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    status: &str,
    reason: &str,
) -> Result<Member, Error> {
    let mut action = match status {
        "active" => "member.resumed",
        "paused" => "member.paused",
        "retired" => "member.retired",
        _ => {
            return Err(Error::Invalid(
                "a status is active, paused or retired".into(),
            ));
        }
    };
    lock(tx, project_id).await?;
    // Its runs are locked before anything is written to the audit chain,
    // as a run ending meanwhile takes its row and then the chain's lock.
    let going = if status == "retired" {
        crate::runs::lock_going_of_member(tx, project_id, id).await?
    } else {
        Vec::new()
    };
    let before = member(tx, project_id, id).await?;
    if before.status == "retired" {
        if status == "paused" {
            return Err(Error::Invalid(format!(
                "{} is retired; a retired member comes back as active",
                before.place.name
            )));
        }
        if status == "active" {
            action = "member.reinstated";
        }
    }
    if before.status == status {
        return Ok(before);
    }
    if status == "retired" {
        tx.execute(
            "UPDATE agent_runtime.groups SET lead_id = NULL WHERE project_id = $1::text::uuid AND lead_id::text = $2",
            &[&project_id, &id],
        )
        .await?;
    }
    let row = tx
        .query_one(
            &format!(
                "UPDATE agent_runtime.members SET status = $3
                 WHERE project_id = $1::text::uuid AND id::text = $2 RETURNING {MEMBER_COLUMNS}"
            ),
            &[&project_id, &id, &status],
        )
        .await?;
    let member = scan_member(&row);
    check_tree(tx, project_id).await?;
    record(
        tx,
        project_id,
        actor,
        action,
        "member",
        &member.id,
        serde_json::json!({ "reason": reason.trim() }),
    )
    .await?;
    if status == "retired" {
        let why = format!("{} was retired", member.place.name);
        for run in going {
            crate::runs::end(
                tx,
                actor,
                project_id,
                &run,
                crate::runs::outcome::CANCELLED,
                &why,
            )
            .await?;
        }
    }
    Ok(member)
}

async fn taken_name(
    tx: &Transaction<'_>,
    project_id: &str,
    name: &str,
    except: Option<&str>,
) -> Result<(), Error> {
    let taken = tx
        .query_opt(
            "SELECT id::text FROM agent_runtime.members WHERE project_id = $1::text::uuid AND lower(name) = lower($2)",
            &[&project_id, &name],
        )
        .await?
        .map(|r| r.get::<_, String>(0));
    if taken.is_some() && taken.as_deref() != except {
        return Err(Error::Exists(format!("a member named {name:?}")));
    }
    Ok(())
}

/// One member.
pub async fn member<C: GenericClient>(c: &C, project_id: &str, id: &str) -> Result<Member, Error> {
    let row = c
        .query_opt(
            &format!(
                "SELECT {MEMBER_COLUMNS} FROM agent_runtime.members
                 WHERE project_id = $1::text::uuid AND id::text = $2"
            ),
            &[&project_id, &id],
        )
        .await?
        .ok_or_else(|| Error::NotFound("member".into()))?;
    Ok(scan_member(&row))
}

/// The project's members, by name.
pub async fn members<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Member>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {MEMBER_COLUMNS} FROM agent_runtime.members WHERE project_id = $1::text::uuid
                 ORDER BY lower(name)"
            ),
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(scan_member).collect())
}

/// One grade of the project.
pub async fn grade<C: GenericClient>(c: &C, project_id: &str, id: &str) -> Result<Grade, Error> {
    let row = c
        .query_opt(
            &format!(
                "SELECT {GRADE_COLUMNS} FROM agent_runtime.grades
                 WHERE project_id = $1::text::uuid AND id::text = $2"
            ),
            &[&project_id, &id],
        )
        .await?
        .ok_or_else(|| Error::NotFound("grade".into()))?;
    Ok(scan_grade(&row))
}

// The rules over the whole tree.

/// Checks every rule over the project's organisation, as it stands inside
/// the transaction: every reference is to the project's own records; no
/// member answers to themself through others; no group is inside itself;
/// a group's lead is a member of that group. Lists every problem at once.
pub async fn check_tree<C: GenericClient>(c: &C, project_id: &str) -> Result<(), Error> {
    let groups = groups(c, project_id).await?;
    let members = members(c, project_id).await?;
    let own = |table: &str, ids: Vec<&String>| {
        let table = table.to_string();
        let ids: Vec<String> = ids.into_iter().cloned().collect();
        async move {
            if ids.is_empty() {
                return Ok::<usize, Error>(0);
            }
            let row = c
                .query_one(
                    &format!(
                        "SELECT count(*) FROM agent_runtime.{table}
                         WHERE id::text = ANY($1) AND project_id <> $2::text::uuid"
                    ),
                    &[&ids, &project_id],
                )
                .await?;
            Ok(row.get::<_, i64>(0) as usize)
        }
    };
    let mut problems: Vec<String> = Vec::new();
    let group_ids: HashSet<&String> = groups.iter().map(|g| &g.id).collect();

    let roles: Vec<&String> = members
        .iter()
        .filter_map(|m| m.place.role_id.as_ref())
        .collect();
    let grades: Vec<&String> = members
        .iter()
        .filter_map(|m| m.place.grade_id.as_ref())
        .collect();
    if own("roles", roles).await? > 0 {
        problems.push("a member's role is another project's".into());
    }
    if own("grades", grades).await? > 0 {
        problems.push("a member's grade is another project's".into());
    }
    for m in &members {
        if let Some(g) = &m.place.group_id
            && !group_ids.contains(g)
        {
            problems.push(format!("{}'s group is not this project's", m.place.name));
        }
        if let Some(boss) = &m.place.manager_id {
            match members.iter().find(|b| &b.id == boss) {
                None => problems.push(format!("{}'s manager is not this project's", m.place.name)),
                Some(b) if b.status == "retired" && m.status != "retired" => {
                    problems.push(format!(
                        "{} answers to {}, who is retired",
                        m.place.name, b.place.name
                    ))
                }
                Some(_) => {}
            }
        }
    }
    for g in &groups {
        if let Some(p) = &g.input.parent_id
            && !group_ids.contains(p)
        {
            problems.push(format!(
                "{}'s parent group is not this project's",
                g.input.name
            ));
        }
        if let Some(lead) = &g.input.lead_id {
            match members.iter().find(|m| &m.id == lead) {
                Some(m) if m.status == "retired" => problems.push(format!(
                    "{} leads {} but is retired",
                    m.place.name, g.input.name
                )),
                Some(m) if m.place.group_id.as_ref() == Some(&g.id) => {}
                Some(m) => problems.push(format!(
                    "{} leads {} but is not a member of it",
                    m.place.name, g.input.name
                )),
                None => problems.push(format!("{}'s lead is not this project's", g.input.name)),
            }
        }
    }

    // Cycles: follow each chain up; one that comes back round is a cycle.
    let managers: HashMap<&String, &String> = members
        .iter()
        .filter_map(|m| m.place.manager_id.as_ref().map(|b| (&m.id, b)))
        .collect();
    for m in &members {
        if returns_to(&m.id, &managers) {
            problems.push(format!(
                "{} answers to themself through others",
                m.place.name
            ));
            break;
        }
    }
    let parents: HashMap<&String, &String> = groups
        .iter()
        .filter_map(|g| g.input.parent_id.as_ref().map(|p| (&g.id, p)))
        .collect();
    for g in &groups {
        if returns_to(&g.id, &parents) {
            problems.push(format!("{} is inside itself", g.input.name));
            break;
        }
    }

    if problems.is_empty() {
        Ok(())
    } else {
        Err(Error::Invalid(problems.join("; ")))
    }
}

/// Whether following `up` from `start` comes back to `start`.
fn returns_to<'a>(start: &'a String, up: &HashMap<&'a String, &'a String>) -> bool {
    let mut seen: HashSet<&String> = HashSet::new();
    let mut at = start;
    while let Some(next) = up.get(at) {
        if *next == start {
            return true;
        }
        if !seen.insert(next) {
            // A cycle above, not through `start`: found from its own members.
            return false;
        }
        at = next;
    }
    false
}

/// A reference to a record that does not exist, refused by the database,
/// as the sentence a person reads.
fn refused_reference(e: tokio_postgres::Error) -> Error {
    match e.code() {
        Some(c) if *c == tokio_postgres::error::SqlState::FOREIGN_KEY_VIOLATION => {
            Error::Invalid("a group, role, grade or member named here does not exist".into())
        }
        Some(c) if *c == tokio_postgres::error::SqlState::INVALID_TEXT_REPRESENTATION => {
            Error::Invalid("an id here is not a valid id".into())
        }
        _ => Error::Database(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_id_is_a_uuid() {
        assert_eq!(
            client_id("0196F6A2-0000-7000-8000-000000000001").unwrap(),
            "0196f6a2-0000-7000-8000-000000000001"
        );
        assert!(client_id("42").is_err());
        assert!(client_id("0196f6a2-0000-7000-8000-00000000000g").is_err());
    }
}
