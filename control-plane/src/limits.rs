//! How many runs at once (RFC 0036): the limits a project sets on its own
//! keys, and why a queued run waits.
//!
//! agent-shift holds the limits (its RFC 0003): a key and a number of
//! places, and every run that falls under the key takes one. Every run of
//! a project falls under `project:<id>` and `agent:<id>`, and under
//! `profile:<id>` when it reaches its model through a provider profile, so
//! a model that takes one request at a time, such as one on the machine
//! itself, can be held to one run while others run beside it.
//!
//! A project sees and sets only its own keys: its own, its agents' and its
//! profiles'. A limit set or removed is recorded in the audit chain.
//!
//! Every run also falls under [`MACHINE_KEY`], which only the server sets:
//! while the machine is short of memory ([`watch_memory`]), no new run
//! starts, and those waiting say so.

use std::collections::HashMap;

use serde::Serialize;
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::runs::Run;
use crate::scheduler::{KeyedLimit, LaneState};
use crate::wakes::{self, Runtime};

/// The most places one limit has.
pub const MAX_PLACES: i32 = 100;

/// What a queued run waits for while the run before it on its lane is
/// still going.
pub const WAITING_FOR_LANE: &str = "lane";

/// The key every run falls under, held to the runs going while the
/// machine is short of memory.
pub const MACHINE_KEY: &str = "machine";

/// The key every run through a provider profile falls under.
pub fn profile_key(profile_id: &str) -> String {
    format!("profile:{profile_id}")
}

/// A limit a project has set, with how many runs are going under it now.
/// agent-shift calls a limit's size its places; `/v1` calls it
/// `max_concurrent` (RFC 0065).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Limit {
    pub key: String,
    pub max_concurrent: i32,
    pub running: i64,
}

/// Which of the project's records a key names, if any: its own, one of
/// its agents or one of its profiles.
async fn owned<C: GenericClient>(c: &C, project_id: &str, key: &str) -> Result<bool, Error> {
    let Some((kind, id)) = key.split_once(':') else {
        return Ok(false);
    };
    let row = match kind {
        "project" => return Ok(id == project_id),
        "agent" => {
            c.query_opt(
                "SELECT 1 FROM agent_runtime.members
                 WHERE id::text = $1 AND project_id::text = $2 AND kind = 'agent'
                   AND deleted_at IS NULL",
                &[&id, &project_id],
            )
            .await?
        }
        "profile" => {
            c.query_opt(
                "SELECT 1 FROM provider_profiles WHERE id::text = $1 AND company_id::text = $2",
                &[&id, &project_id],
            )
            .await?
        }
        _ => return Ok(false),
    };
    Ok(row.is_some())
}

/// The project's limits, by key.
pub async fn list<C: GenericClient>(
    c: &C,
    runtime: &Runtime,
    project_id: &str,
) -> Result<Vec<Limit>, Error> {
    let all: Vec<KeyedLimit> = runtime.limits().await?;
    let mut out = Vec::new();
    for l in all {
        if owned(c, project_id, &l.key).await? {
            out.push(Limit {
                key: l.key,
                max_concurrent: l.places,
                running: l.running,
            });
        }
    }
    Ok(out)
}

/// Why a key cannot be set by this project.
const KEY_RULE: &str = "a limit's key is project:<this project>, agent:<one of its agents> or profile:<one of its profiles>";

/// Sets one of the project's limits: at most `places` of its runs at once
/// under `key`. Runs already going carry on.
pub async fn set(
    tx: &Transaction<'_>,
    runtime: &Runtime,
    actor: &Actor,
    project_id: &str,
    key: &str,
    max_concurrent: i32,
) -> Result<Limit, Error> {
    if !(1..=MAX_PLACES).contains(&max_concurrent) {
        return Err(Error::Invalid(format!(
            "max_concurrent is 1 to {MAX_PLACES}"
        )));
    }
    if !owned(tx, project_id, key).await? {
        return Err(Error::Invalid(KEY_RULE.into()));
    }
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "limit.set".into(),
            target_kind: "limit".into(),
            target_id: key.to_string(),
            data: audit::data(&serde_json::json!({ "max_concurrent": max_concurrent })),
        },
    )
    .await?;
    runtime.set_limit(key, max_concurrent).await?;
    let running = runtime
        .limits()
        .await?
        .into_iter()
        .find(|l| l.key == key)
        .map_or(0, |l| l.running);
    Ok(Limit {
        key: key.to_string(),
        max_concurrent,
        running,
    })
}

/// Removes one of the project's limits. Not found when there was none.
pub async fn remove(
    tx: &Transaction<'_>,
    runtime: &Runtime,
    actor: &Actor,
    project_id: &str,
    key: &str,
) -> Result<(), Error> {
    if !owned(tx, project_id, key).await? {
        return Err(Error::Invalid(KEY_RULE.into()));
    }
    if !runtime.remove_limit(key).await? {
        return Err(Error::NotFound(format!("limit {key}")));
    }
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "limit.removed".into(),
            target_kind: "limit".into(),
            target_id: key.to_string(),
            data: String::new(),
        },
    )
    .await?;
    Ok(())
}

/// Fills in why each queued run not yet admitted waits: [`WAITING_FOR_LANE`]
/// while its lane runs the one before it, or the full limit agent-shift
/// names. A run that is due and fits waits for nothing.
pub async fn waiting(runtime: &Runtime, runs: &mut [Run]) -> Result<(), Error> {
    let mut lanes: HashMap<String, Vec<LaneState>> = HashMap::new();
    for run in runs.iter_mut() {
        // Started and waiting for a pool host (RFC 0062, section 4a).
        if run.status == "running"
            && run.session_id.is_none()
            && run.reason == crate::host_pool::WAITING
        {
            run.waiting_for = Some(run.reason.clone());
            continue;
        }
        let Some(lane) = run.lane.as_deref() else {
            continue;
        };
        if run.status != "queued" || run.admitted {
            continue;
        }
        if !lanes.contains_key(&run.agent_id) {
            let records = runtime.lanes(&run.agent_id).await?;
            lanes.insert(run.agent_id.clone(), records);
        }
        run.waiting_for = lanes[&run.agent_id]
            .iter()
            .find(|l| l.lane == lane)
            .and_then(|l| {
                if l.running {
                    Some(WAITING_FOR_LANE.to_string())
                } else {
                    l.waiting_for.clone()
                }
            });
    }
    Ok(())
}

/// The keys a run of this agent falls under beside its agent's own: its
/// project's, the machine's, and its profile's when it has one.
pub(crate) fn keys_of(project_id: &str, profile_id: Option<&str>) -> Vec<String> {
    let mut keys = vec![wakes::project_key(project_id), MACHINE_KEY.to_string()];
    if let Some(p) = profile_id {
        keys.push(profile_key(p));
    }
    keys
}

/// The share of memory, out of 100, below which no new run starts unless
/// the server is told another.
pub const MIN_FREE_MEMORY: u8 = 10;

/// How far above its floor free memory must climb before runs start again,
/// in points of a hundred, so that the hold does not flicker on and off.
const MEMORY_MARGIN: u8 = 5;

/// How often free memory is read.
const MEMORY_EVERY: std::time::Duration = std::time::Duration::from_secs(15);

/// The share of the machine's memory free now, out of 100: the kernel's
/// own measure on macOS, `MemAvailable` on Linux. `None` where it cannot
/// be read, and then nothing is held back.
pub async fn free_memory() -> Option<u8> {
    if cfg!(target_os = "macos") {
        let out = tokio::process::Command::new("sysctl")
            .args(["-n", "kern.memorystatus_level"])
            .output()
            .await
            .ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    } else {
        let text = tokio::fs::read_to_string("/proc/meminfo").await.ok()?;
        free_in_meminfo(&text)
    }
}

/// The share of memory available, from Linux's `/proc/meminfo`.
fn free_in_meminfo(text: &str) -> Option<u8> {
    let kb = |name: &str| -> Option<u64> {
        text.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    };
    let (total, available) = (kb("MemTotal")?, kb("MemAvailable")?);
    (total > 0).then(|| (available * 100 / total).min(100) as u8)
}

/// Whether new runs are held back, given free memory now and whether they
/// were: held below the floor, let go once free memory is back above it by
/// [`MEMORY_MARGIN`].
fn hold_for(free: Option<u8>, floor: u8, held: bool) -> bool {
    match free {
        None => false,
        Some(f) if held => f < floor.saturating_add(MEMORY_MARGIN),
        Some(f) => f < floor,
    }
}

/// Whether the memory watch holds new runs back now: warm sandboxes give
/// way first (RFC 0069 section 5).
static MEMORY_SHORT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the machine is short of memory, as the watch last saw it.
pub fn memory_short() -> bool {
    MEMORY_SHORT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Holds new runs back while the machine's free memory is below `floor`
/// out of 100 (RFC 0036): the machine's limit is set to the runs going
/// then, so those carry on and none starts, and removed when memory is
/// back. Runs for as long as the server does.
pub async fn watch_memory(runtime: Runtime, floor: u8) {
    let mut held = false;
    loop {
        let free = free_memory().await;
        let hold = hold_for(free, floor, held);
        let done = match (held, hold) {
            (false, true) => hold_machine(&runtime).await,
            (true, false) => runtime.remove_limit(MACHINE_KEY).await.map(|_| ()),
            _ => Ok(()),
        };
        match done {
            Ok(()) if held != hold => {
                held = hold;
                MEMORY_SHORT.store(hold, std::sync::atomic::Ordering::Relaxed);
                let free = free.unwrap_or(0);
                if hold {
                    println!(
                        "fella-server: memory {free}% free, below {floor}%: no new run starts"
                    );
                } else {
                    println!("fella-server: memory {free}% free: runs start again");
                }
            }
            Ok(()) => {}
            Err(e) => eprintln!("fella-server: memory watch: {e}"),
        }
        tokio::time::sleep(MEMORY_EVERY).await;
    }
}

/// Sets the machine's limit to the runs going now, at least one.
async fn hold_machine(runtime: &Runtime) -> Result<(), Error> {
    // Set first, so that none starts while the runs going are counted.
    runtime.set_limit(MACHINE_KEY, 1).await?;
    let going = runtime
        .limits()
        .await?
        .into_iter()
        .find(|l| l.key == MACHINE_KEY)
        .map_or(0, |l| l.running);
    if going > 1 {
        let places = i32::try_from(going).unwrap_or(i32::MAX);
        runtime.set_limit(MACHINE_KEY, places).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_run_falls_under_the_machine_and_its_profile_when_it_has_one() {
        assert_eq!(keys_of("p1", None), vec!["project:p1", "machine"]);
        assert_eq!(
            keys_of("p1", Some("f1")),
            vec!["project:p1", "machine", "profile:f1"]
        );
    }

    #[test]
    fn runs_are_held_below_the_floor_and_let_go_above_it_with_a_margin() {
        assert!(!hold_for(Some(30), 10, false));
        assert!(hold_for(Some(9), 10, false));
        assert!(hold_for(Some(12), 10, true), "not yet back by the margin");
        assert!(!hold_for(Some(15), 10, true));
        assert!(!hold_for(None, 10, true), "unread memory holds nothing");
    }

    #[test]
    fn linux_says_how_much_memory_is_available() {
        let text =
            "MemTotal:       16000000 kB\nMemFree:  1000000 kB\nMemAvailable:    4000000 kB\n";
        assert_eq!(free_in_meminfo(text), Some(25));
        assert_eq!(free_in_meminfo("MemTotal: 0 kB\n"), None);
    }
}
