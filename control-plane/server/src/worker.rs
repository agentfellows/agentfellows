//! The worker that runs runs: it takes queued runs, starts each one's
//! session, and follows it until it ends, every `every`. On start it picks
//! up the runs that were running, so a restarted server carries on where it
//! stopped; copying events is safe to repeat. It also runs the library's
//! periodic jobs, each at its own pace (the constants below set it):
//!
//! - ends proposals past their time and does approved ones a stopped
//!   server left undone;
//! - revokes the key grants of runs that have ended, however they ended;
//! - ends warm sandboxes whose time is up (RFC 0069);
//! - runs the sandbox host pool and checks the hosts, ending the runs of
//!   a host silent too long (RFC 0062);
//! - runs escalations' timed checks;
//! - delivers the application's events, polls connections' events and
//!   deletes the old ones;
//! - moves agents' notes into files, makes each agent's daily pass over
//!   its memory and tidies it once a day, and summarises quiet rooms;
//! - tells admins of keys about to expire.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use runtime::{connection_events, connectors, escalations, events, memory, proposals, sessions};

use crate::{Api, Counters};

/// Runs taken at once.
const BATCH: i64 = 8;

/// How many cycles between escalations' timed checks.
const ESCALATION_CYCLES: u64 = 30;

/// How often agents' memory is tidied.
const TIDY_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// How often rooms quiet long enough for a summary are looked for.
const ROOMS_EVERY: Duration = Duration::from_secs(10 * 60);
/// How often keys about to expire are looked for, to tell admins
/// (RFC 0061).
const KEYS_EVERY: Duration = Duration::from_secs(60 * 60);

/// How often agents due a daily pass over their memory are looked for.
const PASSES_EVERY: Duration = Duration::from_secs(10 * 60);

/// How many cycles between asking the sandbox hosts how they are
/// (RFC 0062): about every 15 seconds at the server's second a cycle.
const HOST_CYCLES: u64 = 15;
/// How many cycles a host may be silent before its runs end `lost`:
/// about five minutes.
const HOST_LOST_CYCLES: u32 = 300;

/// How often agents' notes waiting to become files are looked for.
const MOVE_NOTES_EVERY: Duration = Duration::from_secs(5);

/// Runs the worker until the program ends.
pub async fn run_worker(api: Api, every: Duration) {
    // The runs being followed, so each has one follower.
    let following: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    match sessions::running(&api.pool).await {
        Ok(runs) => {
            for run in runs {
                follow(&api, &following, run.id, run.project_id, every);
            }
        }
        Err(e) => eprintln!("fella-server: worker: reading runs: {e}"),
    }
    // Approved proposals left undone by a server that stopped between the
    // decision and its action.
    match proposals::unfinished(&api.pool).await {
        Ok(left) => {
            for (project, id) in left {
                let done =
                    proposals::carry_out(&api.pool, &api.http, &api.broker, &project, &id).await;
                if let Err(e) = done {
                    eprintln!("fella-server: worker: proposal {id}: {e}");
                }
            }
        }
        Err(e) => eprintln!("fella-server: worker: reading proposals: {e}"),
    }
    let mut cycle: u64 = 0;
    let mut tidied: Option<Instant> = None;
    let mut canvases_pruned: Option<Instant> = None;
    let mut moved: Option<Instant> = None;
    let mut passed: Option<Instant> = None;
    let mut summed: Option<Instant> = None;
    let mut keys_checked: Option<Instant> = None;
    // The sandbox hosts are asked with a client of the worker's own: they
    // are the operator's, named in FELLA_SERVICES, not an application's. It
    // trusts their authority, FELLA_SERVICES_CA, as sessions do.
    let hosts_http = runtime::profiles::services_http();
    loop {
        cycle += 1;
        // The pool of hosts on demand (RFC 0062, section 4a), when the
        // server has one, before the hosts are asked how they are.
        if cycle % HOST_CYCLES == 1
            && let Some(host_pool) = runtime::host_pool::get()
            && let Err(e) = host_pool.tick(&api.pool, &hosts_http).await
        {
            eprintln!("fella-server: worker: the sandbox host pool: {e}");
        }
        if cycle % HOST_CYCLES == 1 {
            if let Err(e) = runtime::sandbox_hosts::check_all(&api.pool, &hosts_http).await {
                eprintln!("fella-server: worker: asking the sandbox hosts: {e}");
            }
            match runtime::sandbox_hosts::lose_runs(&api.pool, every * HOST_LOST_CYCLES).await {
                Ok(0) => {}
                Ok(n) => {
                    eprintln!("fella-server: worker: runs lost with a silent sandbox host: {n}")
                }
                Err(e) => eprintln!("fella-server: worker: runs on silent sandbox hosts: {e}"),
            }
        }
        // Memory at start, then daily.
        if tidied.is_none_or(|t| t.elapsed() >= TIDY_EVERY) {
            tidied = Some(Instant::now());
            if let Err(e) = memory::tidy_all(&api.pool).await {
                eprintln!("fella-server: worker: tidying memory: {e}");
            }
        }
        // Notes into files, once for each agent of a project that keeps
        // files (RFC 0034 step 2): looked at every few seconds, so a store set
        // up now moves them soon.
        if moved.is_none_or(|t| t.elapsed() >= MOVE_NOTES_EVERY) {
            moved = Some(Instant::now());
            match runtime::notes::move_all(&api.pool, &api.broker).await {
                Ok((_, failed)) => {
                    for why in failed {
                        eprintln!("fella-server: worker: moving notes into files: {why}");
                    }
                }
                Err(e) => eprintln!("fella-server: worker: moving notes into files: {e}"),
            }
        }
        // Each agent's daily pass over its memory (RFC 0034 step 4).
        if passed.is_none_or(|t| t.elapsed() >= PASSES_EVERY) {
            passed = Some(Instant::now());
            match runtime::memory_pass::ask_all(&api.pool).await {
                Ok((_, failed)) => {
                    for why in failed {
                        eprintln!("fella-server: worker: a daily memory pass: {why}");
                    }
                }
                Err(e) => eprintln!("fella-server: worker: daily memory passes: {e}"),
            }
        }
        // Rooms quiet a while get a summary in the files (RFC 0034 step 5).
        if let Some(store) = api.post.as_ref()
            && summed.is_none_or(|t| t.elapsed() >= ROOMS_EVERY)
        {
            summed = Some(Instant::now());
            let quiet = chrono::Duration::hours(runtime::rooms::QUIET_HOURS);
            match runtime::rooms::summarise_quiet(store, &api.pool, &api.broker, quiet).await {
                Ok((_, failed)) => {
                    for why in failed {
                        eprintln!("fella-server: worker: a room's summary: {why}");
                    }
                }
                Err(e) => eprintln!("fella-server: worker: rooms' summaries: {e}"),
            }
        }
        // Admins told of keys expiring within 14 days, then 1.
        if keys_checked.is_none_or(|t| t.elapsed() >= KEYS_EVERY) {
            keys_checked = Some(Instant::now());
            if let Err(e) = runtime::admins::warn_of_expiring_keys(&api.pool).await {
                eprintln!("fella-server: worker: keys about to expire: {e}");
            }
        }
        match sessions::claim(&api.pool, BATCH).await {
            Ok(claimed) => {
                for run in claimed {
                    let started = sessions::start_with(
                        &api.pool,
                        &api.keys,
                        &api.tools_url,
                        &run,
                        api.post.as_ref(),
                        Some(&api.broker),
                    )
                    .await;
                    match started {
                        Ok(run) if run.status != "ended" => {
                            follow(&api, &following, run.id, run.project_id, every)
                        }
                        Ok(_) => {}
                        Err(e) => eprintln!("fella-server: worker: starting {}: {e}", run.id),
                    }
                }
            }
            Err(e) => eprintln!("fella-server: worker: {e}"),
        }
        if let Err(e) = proposals::expire(&api.pool).await {
            eprintln!("fella-server: worker: expiring proposals: {e}");
        }
        // The application's event webhook: one batch per due endpoint.
        if let Err(e) = events::deliver_due(&api.pool, &api.http).await {
            eprintln!("fella-server: worker: delivering events: {e}");
        } else {
            Counters::beat(&api.counters.events_beat);
        }
        // Connections' events (RFC 0028): the subscriptions that are due
        // are polled; old events are deleted now and then.
        if let Err(e) = connection_events::poll_due(&api.pool, &api.broker).await {
            eprintln!("fella-server: worker: polling connections: {e}");
        }
        if cycle.is_multiple_of(ESCALATION_CYCLES)
            && let Err(e) = connection_events::prune(&api.pool).await
        {
            eprintln!("fella-server: worker: deleting old connection events: {e}");
        }
        // Canvases older than a project's `canvas_days` (RFC 0074), with
        // the same daily rhythm as memory's tidying.
        if canvases_pruned.is_none_or(|t| t.elapsed() >= TIDY_EVERY) {
            canvases_pruned = Some(Instant::now());
            if let Err(e) = runtime::canvases::prune(&api.pool).await {
                eprintln!("fella-server: worker: deleting old canvases: {e}");
            }
        }
        // Warm sandboxes (RFC 0069): those whose time is up or whose
        // agent changed end, and agent-workspace is told of every one
        // that ended.
        if let Err(e) = runtime::warm::expire(&api.pool).await {
            eprintln!("fella-server: worker: ending warm sandboxes: {e}");
        }
        if let Err(e) = runtime::warm::tell_ended(&api.pool, &api.keys).await {
            eprintln!("fella-server: worker: telling agent-workspace of warm sandboxes: {e}");
        }
        if let Err(e) = connectors::revoke_ended(&api.pool).await {
            eprintln!("fella-server: worker: revoking ended runs' grants: {e}");
        }
        // Escalations' timers and proposals waiting too long, every 30
        // cycles: a target's time to act is counted in hours.
        if cycle.is_multiple_of(ESCALATION_CYCLES)
            && let Err(e) = escalations::check(&api.pool, chrono::Utc::now()).await
        {
            eprintln!("fella-server: worker: escalations: {e}");
        } else if cycle.is_multiple_of(ESCALATION_CYCLES) {
            Counters::beat(&api.counters.escalations_beat);
        }
        Counters::beat(&api.counters.run_worker_beat);
        tokio::time::sleep(every).await;
    }
}

/// Follows one run in a task of its own until it is finished with.
fn follow(
    api: &Api,
    following: &Arc<Mutex<HashSet<String>>>,
    run_id: String,
    project_id: String,
    every: Duration,
) {
    if !following
        .lock()
        .expect("the followers' lock")
        .insert(run_id.clone())
    {
        return;
    }
    let (api, following) = (api.clone(), following.clone());
    tokio::spawn(async move {
        let mut failures = 0;
        loop {
            match sessions::step(&api.pool, &api.keys, &api.tools_url, &run_id, &project_id).await {
                Ok(true) => break,
                Ok(false) => failures = 0,
                Err(e) => {
                    failures += 1;
                    eprintln!("fella-server: following {run_id}: {e}");
                    // Five failures in a row: the run is left running, and
                    // the next server start follows it again.
                    if failures >= 5 {
                        break;
                    }
                }
            }
            tokio::time::sleep(every).await;
        }
        following
            .lock()
            .expect("the followers' lock")
            .remove(&run_id);
    });
}
