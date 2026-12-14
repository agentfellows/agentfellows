//! Sandbox hosts (RFC 0062, step 2): the machines running agent-workspace
//! that a profile's runs go to. A profile names one or more; each run is
//! placed on one, kept with the run, so its events, output and stop go to
//! the host that started it. The server asks each host how it is; a host
//! that does not answer gets no new runs, and once it has been silent for a
//! while its runs end `lost`, as a run whose session was lost does.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::Serialize;
use tokio_postgres::GenericClient;

use crate::error::Error;
use crate::runs::{self, Run};

/// How long a host is waited for when it is asked how it is.
const ASK_WITHIN: Duration = Duration::from_secs(5);

/// What the server last heard from one host.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct HostState {
    pub url: String,
    pub ok: bool,
    /// What it answered, or why it did not.
    pub detail: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub checked_at: DateTime<Utc>,
    /// Since when it has not answered; none while it answers.
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub down_since: Option<DateTime<Utc>>,
    /// The runs going on it now, across the server.
    pub runs: i64,
}

/// The host for a new run among `hosts`, a profile's: of those not known
/// to be down, the one with the fewest runs going, the first in the
/// profile's order among equals. When every one is down, the first: its
/// failure then ends the run as an error, which says why.
pub fn choose(hosts: &[String], down: &HashSet<String>, running: &HashMap<String, i64>) -> String {
    let up: Vec<&String> = hosts.iter().filter(|h| !down.contains(*h)).collect();
    if up.is_empty() {
        return hosts.first().cloned().unwrap_or_default();
    }
    // `min_by_key` keeps the first of equals, so the profile's order
    // breaks a tie.
    up.into_iter()
        .min_by_key(|h| running.get(*h).copied().unwrap_or(0))
        .cloned()
        .unwrap_or_default()
}

/// Places `run` on one of `hosts` and keeps it with the run.
pub async fn place<C: GenericClient>(c: &C, run: &Run, hosts: &[String]) -> Result<String, Error> {
    let down: HashSet<String> = c
        .query(
            "SELECT url FROM agent_runtime.sandbox_hosts WHERE url = ANY($1) AND NOT ok",
            &[&hosts],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let running: HashMap<String, i64> = c
        .query(
            "SELECT host, count(*) FROM agent_runtime.runs
             WHERE status = 'running' AND host = ANY($1) GROUP BY host",
            &[&hosts],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let host = choose(hosts, &down, &running);
    c.execute(
        "UPDATE agent_runtime.runs SET host = $2 WHERE id::text = $1",
        &[&run.id, &host],
    )
    .await?;
    Ok(host)
}

/// Every host the server's profiles name, each once.
async fn named<C: GenericClient>(c: &C) -> Result<Vec<String>, Error> {
    Ok(c.query(
        "SELECT h FROM agent_runtime.provider_profiles,
                    unnest(array_prepend(service_url, more_hosts)) AS h WHERE h ~ '^https?://'
         UNION
         SELECT url FROM agent_runtime.pool_hosts WHERE status = 'ready'
         ORDER BY 1",
        &[],
    )
    .await?
    .iter()
    .map(|r| r.get(0))
    .collect())
}

/// Asks one host how it is: its `/v1/health`, which needs no key.
async fn ask(http: &reqwest::Client, url: &str) -> Result<(), String> {
    let answer = http
        .get(format!("{}/v1/health", url.trim_end_matches('/')))
        .timeout(ASK_WITHIN)
        .send()
        .await
        .map_err(|e| format!("it did not answer: {e}"))?;
    if answer.status().is_success() {
        Ok(())
    } else {
        Err(format!("it answered {}", answer.status()))
    }
}

/// Asks every host the profiles name how it is, and keeps what each said.
pub async fn check_all(pool: &Pool, http: &reqwest::Client) -> Result<(), Error> {
    let hosts = {
        let conn = pool.get().await?;
        named(&**conn).await?
    };
    for url in hosts {
        let heard = ask(http, &url).await;
        let (ok, detail) = match &heard {
            Ok(()) => (true, "answering".to_string()),
            Err(why) => (false, why.clone()),
        };
        let conn = pool.get().await?;
        conn.execute(
            "INSERT INTO agent_runtime.sandbox_hosts (url, ok, detail, checked_at, last_ok_at, down_since)
             VALUES ($1, $2, $3, now(), CASE WHEN $2 THEN now() END, CASE WHEN $2 THEN NULL ELSE now() END)
             ON CONFLICT (url) DO UPDATE SET
                 ok = $2, detail = $3, checked_at = now(),
                 last_ok_at = CASE WHEN $2 THEN now() ELSE agent_runtime.sandbox_hosts.last_ok_at END,
                 down_since = CASE WHEN $2 THEN NULL
                                   ELSE coalesce(agent_runtime.sandbox_hosts.down_since, now()) END",
            &[&url, &ok, &detail],
        )
        .await?;
    }
    Ok(())
}

/// Ends as `lost` the runs going on a host that has not answered for
/// `after`: their sessions cannot be followed or stopped. Answers how many.
pub async fn lose_runs(pool: &Pool, after: Duration) -> Result<usize, Error> {
    let after = chrono::Duration::from_std(after).unwrap_or(chrono::Duration::MAX);
    let silent: Vec<(String, String, String)> = {
        let conn = pool.get().await?;
        conn.query(
            "SELECT r.id::text, r.project_id::text, h.url FROM agent_runtime.runs r
             JOIN agent_runtime.sandbox_hosts h ON h.url = r.host
             WHERE r.status = 'running' AND NOT h.ok
               AND h.down_since <= now() - $1::bigint * interval '1 millisecond'",
            &[&after.num_milliseconds()],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect()
    };
    let minutes = after.num_minutes().max(1);
    for (id, project, url) in &silent {
        let mut conn = pool.get().await?;
        let tx = conn.transaction().await?;
        runs::end(
            &tx,
            &crate::sessions::system(),
            project,
            id,
            runs::outcome::INTERRUPTED,
            &format!("its sandbox host, {url}, has not answered for {minutes} minutes or more"),
        )
        .await?;
        tx.commit().await?;
    }
    Ok(silent.len())
}

/// What the server last heard from each host its profiles name, with the
/// runs going on each.
pub async fn list<C: GenericClient>(c: &C) -> Result<Vec<HostState>, Error> {
    let hosts = named(c).await?;
    Ok(c
        .query(
            "SELECT u, coalesce(h.ok, true), coalesce(h.detail, 'not asked yet'),
                    coalesce(h.checked_at, now()), h.down_since,
                    (SELECT count(*) FROM agent_runtime.runs r WHERE r.status = 'running' AND r.host = u)
             FROM unnest($1::text[]) AS u LEFT JOIN agent_runtime.sandbox_hosts h ON h.url = u
             ORDER BY u",
            &[&hosts],
        )
        .await?
        .iter()
        .map(|r| HostState {
            url: r.get(0),
            ok: r.get(1),
            detail: r.get(2),
            checked_at: r.get(3),
            down_since: r.get(4),
            runs: r.get(5),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_goes_to_the_answering_host_with_the_fewest_runs() {
        let hosts: Vec<String> = ["http://a", "http://b", "http://c"]
            .map(String::from)
            .to_vec();
        let none = HashSet::new();
        let count = |pairs: &[(&str, i64)]| -> HashMap<String, i64> {
            pairs.iter().map(|(h, n)| (h.to_string(), *n)).collect()
        };
        // None going: the first.
        assert_eq!(choose(&hosts, &none, &HashMap::new()), "http://a");
        // The fewest going.
        assert_eq!(
            choose(&hosts, &none, &count(&[("http://a", 2), ("http://b", 1)])),
            "http://c"
        );
        assert_eq!(
            choose(
                &hosts,
                &none,
                &count(&[("http://a", 1), ("http://b", 0), ("http://c", 0)])
            ),
            "http://b"
        );
        // A host that is down gets none, however few it has.
        let down: HashSet<String> = ["http://b".to_string(), "http://c".to_string()].into();
        assert_eq!(
            choose(&hosts, &down, &count(&[("http://a", 9)])),
            "http://a"
        );
        // Every one down: the first, whose failure says why.
        let all: HashSet<String> = hosts.iter().cloned().collect();
        assert_eq!(choose(&hosts, &all, &count(&[("http://a", 5)])), "http://a");
    }
}
