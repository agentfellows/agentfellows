//! A project's files (RFC 0023): who may reach which folder of the store.
//!
//! The store is laid out as an organisation lays out its people's files:
//! `People/<person>/`, `Agents/<agent>/` each agent's own, and `Shared/`,
//! the project's. A share gives an agent, a group or everyone a role on a
//! folder, covering the folders inside it, unless one is restricted: a
//! restricted folder takes no shares from above, only its own. `People`,
//! `Agents` and every agent's own folder are restricted, so a share never
//! reaches into someone's own folder by accident; an agent holds `change`
//! on its own.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};

/// The folders of the layout that are always restricted.
pub const LAYOUT: [&str; 2] = ["People", "Agents"];

/// Where agents' own folders are, and where a leaving agent's goes.
pub const AGENTS: &str = "Agents";

/// What a member may do in a folder, each role holding the ones before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// List, search and read.
    Read,
    /// Read, and save new files; change only files it made.
    Add,
    /// Read, save, change, move and delete.
    Change,
    /// Change, and share the folder with agents.
    Manage,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Read => "read",
            Role::Add => "add",
            Role::Change => "change",
            Role::Manage => "manage",
        }
    }

    fn parse(s: &str) -> Result<Role, Error> {
        match s {
            "read" => Ok(Role::Read),
            "add" => Ok(Role::Add),
            "change" => Ok(Role::Change),
            "manage" => Ok(Role::Manage),
            other => Err(Error::Invalid(format!(
                "{other:?} is not a role: read, add, change or manage"
            ))),
        }
    }
}

/// Who a share is for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Member {
    Agent {
        id: String,
    },
    /// A group of the organisation: its members, and its groups' members.
    Group {
        id: String,
    },
    /// Every agent of the project.
    Everyone,
}

impl Member {
    fn columns(&self) -> (&'static str, &str) {
        match self {
            Member::Agent { id } => ("agent", id),
            Member::Group { id } => ("group", id),
            Member::Everyone => ("everyone", ""),
        }
    }

    fn from_columns(kind: &str, id: String) -> Member {
        match kind {
            "agent" => Member::Agent { id },
            "group" => Member::Group { id },
            _ => Member::Everyone,
        }
    }
}

/// A share: a member's role on a folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Share {
    pub folder: String,
    pub member: Member,
    pub role: Role,
}

/// A folder path, checked: plain names joined by `/`, or `""` for the
/// whole store. Names may hold letters, digits, spaces, `-`, `_`, `.`,
/// `(` and `)`, and never begin with a dot.
pub fn checked_folder(folder: &str) -> Result<String, Error> {
    let folder = folder.trim().trim_matches('/');
    if folder.is_empty() {
        return Ok(String::new());
    }
    let fine = folder.len() <= 300
        && folder.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part.trim() == part
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || " -_.()".contains(c))
        });
    if fine {
        Ok(folder.into())
    } else {
        Err(Error::Invalid(format!(
            "{folder:?} is not a folder: plain names joined by /, such as Shared/Finance"
        )))
    }
}

/// The folder holding `path`, `""` at the top.
pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

/// `path` itself and every folder holding it, deepest first, ending with
/// `""`, the whole store.
fn ancestors(path: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut p = path.trim_matches('/');
    loop {
        out.push(p);
        if p.is_empty() {
            return out;
        }
        p = parent(p);
    }
}

/// What one agent may reach: its own folder, the shares that name it, a
/// group it is in or everyone, and the restricted folders.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Access {
    pub own: String,
    /// Each folder shared with the agent, with its highest role there.
    pub shares: BTreeMap<String, Role>,
    pub restricted: Vec<String>,
}

impl Access {
    /// The agent's role on a file or folder: the highest a share gives,
    /// walking up from it and stopping after the first restricted folder.
    pub fn role(&self, path: &str) -> Option<Role> {
        let mut best: Option<Role> = None;
        for folder in ancestors(path) {
            let here = if folder == self.own {
                Some(Role::Change)
            } else {
                None
            };
            best = best.max(here).max(self.shares.get(folder).copied());
            if folder == self.own
                || LAYOUT.contains(&folder)
                || self.restricted.iter().any(|r| r == folder)
            {
                break;
            }
        }
        best
    }

    pub fn may_read(&self, path: &str) -> bool {
        self.role(path).is_some()
    }

    /// Whether it may write `path`: a new file needs `add`; a file that
    /// exists needs `change`, or `add` when the agent made it.
    pub fn may_write(&self, path: &str, exists: bool, made_it: bool) -> bool {
        match self.role(path) {
            Some(r) if r >= Role::Change => true,
            Some(Role::Add) => !exists || made_it,
            _ => false,
        }
    }
}

/// A name usable as one folder's name: what is not allowed becomes `-`.
fn folder_name(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_()".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    let cleaned = cleaned.trim_start_matches(['-', '.']).trim().to_string();
    if cleaned.is_empty() {
        "Agent".into()
    } else {
        cleaned.chars().take(60).collect()
    }
}

/// The agent's own folder, made and recorded the first time it is asked
/// for: `Agents/<its name>`, numbered when another agent has that name.
pub async fn own_folder<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent_id: &str,
) -> Result<String, Error> {
    if let Some(r) = c
        .query_opt(
            "SELECT folder FROM agent_runtime.file_owners
             WHERE project_id::text = $1 AND agent_id::text = $2",
            &[&project_id, &agent_id],
        )
        .await?
    {
        return Ok(r.get(0));
    }
    let name: String = c
        .query_opt(
            "SELECT name FROM agent_runtime.members
             WHERE project_id::text = $1 AND id::text = $2 AND kind = 'agent'
               AND deleted_at IS NULL",
            &[&project_id, &agent_id],
        )
        .await?
        .map(|r| r.get(0))
        .ok_or_else(|| Error::NotFound(format!("agent {agent_id}")))?;
    let base = format!("{AGENTS}/{}", folder_name(&name));
    for n in 1..1000 {
        let folder = if n == 1 {
            base.clone()
        } else {
            format!("{base} {n}")
        };
        let made = c
            .execute(
                "INSERT INTO agent_runtime.file_owners (project_id, agent_id, folder)
                 VALUES ($1::text::uuid, $2::text::uuid, $3)
                 ON CONFLICT DO NOTHING",
                &[&project_id, &agent_id, &folder],
            )
            .await?;
        if made == 1 {
            return Ok(folder);
        }
        // Another call may have recorded this agent's folder meanwhile.
        if let Some(r) = c
            .query_opt(
                "SELECT folder FROM agent_runtime.file_owners
                 WHERE project_id::text = $1 AND agent_id::text = $2",
                &[&project_id, &agent_id],
            )
            .await?
        {
            return Ok(r.get(0));
        }
    }
    Err(Error::Invalid(format!("no folder is free for {name}")))
}

/// Every restricted folder: those a person restricted and every agent's
/// own.
pub async fn restricted<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<String>, Error> {
    let rows = c
        .query(
            "SELECT folder FROM agent_runtime.file_restricted WHERE project_id::text = $1
             UNION SELECT folder FROM agent_runtime.file_owners WHERE project_id::text = $1",
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// The groups an agent is in: its own and every group holding it.
async fn groups_of<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent_id: &str,
) -> Result<Vec<String>, Error> {
    let rows = c
        .query(
            "WITH RECURSIVE up AS (
                 SELECT g.id, g.parent_id FROM agent_runtime.groups g
                 JOIN agent_runtime.members m ON m.group_id = g.id
                 WHERE m.project_id::text = $1 AND m.id::text = $2
               UNION
                 SELECT g.id, g.parent_id FROM agent_runtime.groups g JOIN up ON g.id = up.parent_id)
             SELECT id::text FROM up",
            &[&project_id, &agent_id],
        )
        .await?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// What an agent may reach.
pub async fn access<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent_id: &str,
) -> Result<Access, Error> {
    let own = own_folder(c, project_id, agent_id).await?;
    let groups = groups_of(c, project_id, agent_id).await?;
    let rows = c
        .query(
            "SELECT folder, role FROM agent_runtime.file_shares
             WHERE project_id::text = $1
               AND ((member_kind = 'agent' AND member_id = $2)
                 OR (member_kind = 'group' AND member_id = ANY($3))
                 OR member_kind = 'everyone')",
            &[&project_id, &agent_id, &groups],
        )
        .await?;
    let mut shares = BTreeMap::new();
    for r in &rows {
        let role = Role::parse(r.get(1))?;
        let e = shares.entry(r.get::<_, String>(0)).or_insert(role);
        *e = (*e).max(role);
    }
    Ok(Access {
        own,
        shares,
        restricted: restricted(c, project_id).await?,
    })
}

/// The shares made on one folder.
pub async fn shares_on<C: GenericClient>(
    c: &C,
    project_id: &str,
    folder: &str,
) -> Result<Vec<Share>, Error> {
    let rows = c
        .query(
            "SELECT member_kind, member_id, role FROM agent_runtime.file_shares
             WHERE project_id::text = $1 AND folder = $2
             ORDER BY member_kind, member_id",
            &[&project_id, &folder],
        )
        .await?;
    rows.iter()
        .map(|r| {
            Ok(Share {
                folder: folder.into(),
                member: Member::from_columns(r.get(0), r.get(1)),
                role: Role::parse(r.get(2))?,
            })
        })
        .collect()
}

/// A folder's sharing: its own shares, whether it is restricted, and the
/// shares it takes from the folders above it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sharing {
    pub folder: String,
    pub restricted: bool,
    /// An agent's own folder: whose.
    pub owner: Option<String>,
    pub shares: Vec<Share>,
    pub inherited: Vec<Share>,
}

pub async fn sharing<C: GenericClient>(
    c: &C,
    project_id: &str,
    folder: &str,
) -> Result<Sharing, Error> {
    let folder = checked_folder(folder)?;
    let restricted = restricted(c, project_id).await?;
    let is_restricted = |f: &str| LAYOUT.contains(&f) || restricted.iter().any(|r| r == f);
    let owner: Option<String> = c
        .query_opt(
            "SELECT agent_id::text FROM agent_runtime.file_owners
             WHERE project_id::text = $1 AND folder = $2",
            &[&project_id, &folder],
        )
        .await?
        .map(|r| r.get(0));
    let mut inherited = Vec::new();
    if !is_restricted(&folder) && !folder.is_empty() {
        for above in ancestors(&folder).into_iter().skip(1) {
            inherited.extend(shares_on(c, project_id, above).await?);
            if is_restricted(above) {
                break;
            }
        }
    }
    Ok(Sharing {
        restricted: is_restricted(&folder),
        owner,
        shares: shares_on(c, project_id, &folder).await?,
        inherited,
        folder,
    })
}

/// Gives `member` `role` on `folder`, or takes its share away with none.
/// Recorded as `files.shared` or `files.unshared`, with the role before.
pub async fn share(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    folder: &str,
    member: &Member,
    role: Option<Role>,
) -> Result<Sharing, Error> {
    let folder = checked_folder(folder)?;
    if let Member::Agent { id } = member {
        crate::agents::get(tx, project_id, id).await?;
    }
    if let Member::Group { id } = member {
        let found = tx
            .query_opt(
                "SELECT 1 FROM agent_runtime.groups WHERE project_id::text = $1 AND id::text = $2",
                &[&project_id, id],
            )
            .await?;
        if found.is_none() {
            return Err(Error::NotFound(format!("group {id}")));
        }
    }
    let (kind, id) = member.columns();
    let before: Option<String> = tx
        .query_opt(
            "SELECT role FROM agent_runtime.file_shares
             WHERE project_id::text = $1 AND folder = $2 AND member_kind = $3 AND member_id = $4",
            &[&project_id, &folder, &kind, &id],
        )
        .await?
        .map(|r| r.get(0));
    match role {
        Some(role) => {
            tx.execute(
                "INSERT INTO agent_runtime.file_shares (project_id, folder, member_kind, member_id, role)
                 VALUES ($1::text::uuid, $2, $3, $4, $5)
                 ON CONFLICT (project_id, folder, member_kind, member_id)
                 DO UPDATE SET role = EXCLUDED.role, shared_at = now()",
                &[&project_id, &folder, &kind, &id, &role.as_str()],
            )
            .await?;
        }
        None => {
            tx.execute(
                "DELETE FROM agent_runtime.file_shares
                 WHERE project_id::text = $1 AND folder = $2 AND member_kind = $3 AND member_id = $4",
                &[&project_id, &folder, &kind, &id],
            )
            .await?;
        }
    }
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: if role.is_some() {
                "files.shared"
            } else {
                "files.unshared"
            }
            .into(),
            target_kind: "folder".into(),
            target_id: folder.clone(),
            data: audit::data(&json!({
                "member": member,
                "before": before,
                "after": role.map(Role::as_str),
            })),
        },
    )
    .await?;
    sharing(tx, project_id, &folder).await
}

/// Restricts a folder, so it takes no shares from above, or opens it
/// again. The layout's folders and agents' own folders stay restricted.
/// Recorded as `files.restricted` or `files.opened`.
pub async fn restrict(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    folder: &str,
    restrict: bool,
) -> Result<Sharing, Error> {
    let folder = checked_folder(folder)?;
    if folder.is_empty() || LAYOUT.contains(&folder.as_str()) {
        return Err(Error::Invalid(format!(
            "{} is always as it is",
            if folder.is_empty() {
                "the whole store"
            } else {
                &folder
            }
        )));
    }
    let owned = tx
        .query_opt(
            "SELECT 1 FROM agent_runtime.file_owners WHERE project_id::text = $1 AND folder = $2",
            &[&project_id, &folder],
        )
        .await?
        .is_some();
    if owned {
        return Err(Error::Invalid(format!(
            "{folder} is an agent's own folder, which is always restricted"
        )));
    }
    let changed = if restrict {
        tx.execute(
            "INSERT INTO agent_runtime.file_restricted (project_id, folder)
             VALUES ($1::text::uuid, $2) ON CONFLICT DO NOTHING",
            &[&project_id, &folder],
        )
        .await?
    } else {
        tx.execute(
            "DELETE FROM agent_runtime.file_restricted WHERE project_id::text = $1 AND folder = $2",
            &[&project_id, &folder],
        )
        .await?
    };
    if changed > 0 {
        audit::append(
            tx,
            project_id,
            Entry {
                actor: actor.clone(),
                action: if restrict {
                    "files.restricted"
                } else {
                    "files.opened"
                }
                .into(),
                target_kind: "folder".into(),
                target_id: folder.clone(),
                data: audit::data(&json!({})),
            },
        )
        .await?;
    }
    sharing(tx, project_id, &folder).await
}

/// Records a folder a person made, so it is listed before it holds a
/// file. Recorded as `files.folder_made`.
pub async fn make_folder(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    folder: &str,
) -> Result<String, Error> {
    let folder = checked_folder(folder)?;
    if folder.is_empty() {
        return Err(Error::Invalid("a new folder needs a name".into()));
    }
    let made = tx
        .execute(
            "INSERT INTO agent_runtime.file_folders (project_id, folder)
             VALUES ($1::text::uuid, $2) ON CONFLICT DO NOTHING",
            &[&project_id, &folder],
        )
        .await?;
    if made == 1 {
        audit::append(
            tx,
            project_id,
            Entry {
                actor: actor.clone(),
                action: "files.folder_made".into(),
                target_kind: "folder".into(),
                target_id: folder.clone(),
                data: audit::data(&json!({})),
            },
        )
        .await?;
    }
    Ok(folder)
}

/// A folder inside the one listed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Folder {
    pub path: String,
    pub name: String,
    pub restricted: bool,
    /// An agent's own folder: whose.
    pub owner: Option<String>,
    /// How many shares are made on it.
    pub shares: i64,
}

/// A file in the folder listed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct File {
    pub path: String,
    pub name: String,
    pub bytes: i64,
    /// Seconds since 1970, as the place reported.
    pub modified: i64,
    /// The agent that saved it, when an agent did.
    pub made_by: Option<String>,
    pub trust: String,
}

/// What a folder holds, as a person sees it: every folder and file, of
/// every kind, the index's files and the folders recorded with no file
/// yet.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Listing {
    pub folder: String,
    pub folders: Vec<Folder>,
    pub files: Vec<File>,
}

pub async fn listing<C: GenericClient>(
    c: &C,
    project_id: &str,
    folder: &str,
) -> Result<Listing, Error> {
    let folder = checked_folder(folder)?;
    let prefix = if folder.is_empty() {
        String::new()
    } else {
        format!("{folder}/")
    };
    let restricted = restricted(c, project_id).await?;
    // Every folder anything names: files' folders, recorded folders,
    // agents' own, shared and restricted ones, and the layout.
    let rows = c
        .query(
            "SELECT path FROM agent_runtime.knowledge_files WHERE project_id::text = $1
             UNION SELECT folder || '/x' FROM agent_runtime.file_folders WHERE project_id::text = $1
             UNION SELECT folder || '/x' FROM agent_runtime.file_owners WHERE project_id::text = $1
             UNION SELECT folder || '/x' FROM agent_runtime.file_shares
                   WHERE project_id::text = $1 AND folder <> ''
             UNION SELECT folder || '/x' FROM agent_runtime.file_restricted WHERE project_id::text = $1
             UNION SELECT unnest(ARRAY['People/x', 'Agents/x', 'Shared/x'])",
            &[&project_id],
        )
        .await?;
    let mut names: Vec<String> = Vec::new();
    for r in &rows {
        let path: String = r.get(0);
        let Some(rest) = path.strip_prefix(&prefix) else {
            continue;
        };
        if let Some((name, _)) = rest.split_once('/')
            && !name.is_empty()
            && !names.iter().any(|n| n == name)
        {
            names.push(name.to_string());
        }
    }
    names.sort_by_key(|n| n.to_lowercase());
    let owners: BTreeMap<String, String> = c
        .query(
            "SELECT folder, agent_id::text FROM agent_runtime.file_owners WHERE project_id::text = $1",
            &[&project_id],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let counts: BTreeMap<String, i64> = c
        .query(
            "SELECT folder, count(*) FROM agent_runtime.file_shares
             WHERE project_id::text = $1 GROUP BY folder",
            &[&project_id],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let folders = names
        .into_iter()
        .map(|name| {
            let path = format!("{prefix}{name}");
            Folder {
                restricted: LAYOUT.contains(&path.as_str()) || restricted.contains(&path),
                owner: owners.get(&path).cloned(),
                shares: counts.get(&path).copied().unwrap_or(0),
                name,
                path,
            }
        })
        .collect();
    let rows = c
        .query(
            "SELECT path, size, modified, made_by, trust FROM agent_runtime.knowledge_files
             WHERE project_id::text = $1 AND starts_with(path, $2)
               AND position('/' in substr(path, length($2) + 1)) = 0
             ORDER BY modified DESC, path",
            &[&project_id, &prefix],
        )
        .await?;
    let files = rows
        .iter()
        .map(|r| {
            let path: String = r.get(0);
            File {
                name: path.rsplit('/').next().unwrap_or(&path).to_string(),
                path,
                bytes: r.get(1),
                modified: r.get(2),
                made_by: r.get(3),
                trust: r.get(4),
            }
        })
        .collect();
    Ok(Listing {
        folder,
        folders,
        files,
    })
}

/// One folder an agent reaches, and how.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Reach {
    pub folder: String,
    pub role: Role,
    /// `own`, `agent` (shared with it by name), `group` or `everyone`.
    pub through: String,
    /// The group, when through a group.
    pub group: Option<String>,
}

/// Every folder an agent reaches, its own first.
pub async fn reach<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent_id: &str,
) -> Result<Vec<Reach>, Error> {
    let own = own_folder(c, project_id, agent_id).await?;
    let groups = groups_of(c, project_id, agent_id).await?;
    let rows = c
        .query(
            "SELECT folder, role, member_kind, member_id FROM agent_runtime.file_shares
             WHERE project_id::text = $1
               AND ((member_kind = 'agent' AND member_id = $2)
                 OR (member_kind = 'group' AND member_id = ANY($3))
                 OR member_kind = 'everyone')
             ORDER BY folder, member_kind",
            &[&project_id, &agent_id, &groups],
        )
        .await?;
    let mut out = vec![Reach {
        folder: own,
        role: Role::Change,
        through: "own".into(),
        group: None,
    }];
    for r in &rows {
        let kind: String = r.get(2);
        out.push(Reach {
            folder: r.get(0),
            role: Role::parse(r.get(1))?,
            group: (kind == "group").then(|| r.get(3)),
            through: kind,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access(own: &str, shares: &[(&str, Role)], restricted: &[&str]) -> Access {
        Access {
            own: own.into(),
            shares: shares.iter().map(|(f, r)| (f.to_string(), *r)).collect(),
            restricted: restricted.iter().map(|r| r.to_string()).collect(),
        }
    }

    #[test]
    fn a_share_covers_the_folders_inside_but_not_a_restricted_one() {
        let a = access(
            "Agents/Orin",
            &[("Shared/Finance", Role::Read)],
            &["Shared/Finance/Payroll", "Agents/Orin", "Agents/Bella"],
        );
        assert_eq!(a.role("Shared/Finance/Reports/q3.md"), Some(Role::Read));
        assert_eq!(a.role("Shared/Finance/Payroll/nov.md"), None);
        assert_eq!(a.role("Shared/Marketing/brief.md"), None);
        assert_eq!(a.role("Agents/Orin/notes.md"), Some(Role::Change));
        assert_eq!(a.role("Agents/Bella/draft.md"), None);
    }

    #[test]
    fn a_restricted_folder_takes_its_own_shares() {
        let a = access(
            "Agents/Orin",
            &[
                ("Shared/Finance", Role::Read),
                ("Shared/Finance/Payroll", Role::Change),
            ],
            &["Shared/Finance/Payroll", "Agents/Orin"],
        );
        assert_eq!(a.role("Shared/Finance/Payroll/nov.md"), Some(Role::Change));
        assert_eq!(a.role("Shared/Finance/x.md"), Some(Role::Read));
    }

    #[test]
    fn the_whole_store_never_reaches_own_folders() {
        let a = access(
            "Agents/Theo",
            &[("", Role::Change), ("Agents/Bella", Role::Read)],
            &["Agents/Theo", "Agents/Bella", "Agents/Iris"],
        );
        assert_eq!(a.role("research/acme.md"), Some(Role::Change));
        assert_eq!(a.role("Agents/Iris/x.md"), None);
        assert_eq!(a.role("People/owner/x.md"), None);
        assert_eq!(a.role("Agents/Bella/x.md"), Some(Role::Read));
    }

    #[test]
    fn add_writes_new_files_and_its_own() {
        let a = access("Agents/Orin", &[("Shared/Q4 Launch", Role::Add)], &[]);
        assert!(a.may_write("Shared/Q4 Launch/budget.xlsx", false, false));
        assert!(a.may_write("Shared/Q4 Launch/budget.xlsx", true, true));
        assert!(!a.may_write("Shared/Q4 Launch/thread.md", true, false));
        assert!(!a.may_write("Shared/Other/x.md", false, false));
        assert!(a.may_write("Agents/Orin/x.md", true, false));
    }

    #[test]
    fn folders_are_plain_names() {
        assert_eq!(
            checked_folder("/Shared/Q4 Launch/").unwrap(),
            "Shared/Q4 Launch"
        );
        assert_eq!(checked_folder("").unwrap(), "");
        for bad in ["../up", "a//b", "a/.b", "a/ b", "a\\b", "a:b"] {
            assert!(checked_folder(bad).is_err(), "{bad}");
        }
        assert_eq!(folder_name("Bella"), "Bella");
        assert_eq!(folder_name("../x/y"), "x-y");
        assert_eq!(parent("Shared/Finance/x.md"), "Shared/Finance");
        assert_eq!(ancestors("a/b"), ["a/b", "a", ""]);
    }
}
