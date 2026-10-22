//! Keeping memory tidy (RFC 0001 step 4): old episodes fade, and a scope
//! keeps at most so many records. Which records go is decided here, in
//! plain Rust over the scope's active records, so both stores choose alike;
//! [`Lore::tidy`](crate::Lore::tidy) then forgets them.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime};

use crate::{Error, Kind, Record};

/// The limits [`Lore::tidy`](crate::Lore::tidy) keeps a scope to. The
/// application sets them; [`Policy::default`] is the RFC's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    /// An episode not used for this long fades: it is forgotten, unless it
    /// is among the newest [`keep_episodes`](Policy::keep_episodes) of its
    /// thread.
    pub episode_age: Duration,
    /// How many of each thread's newest episodes never fade, whatever their
    /// age, so a conversation keeps its recent past.
    pub keep_episodes: usize,
    /// The most active records a scope keeps. Past it, the least used go
    /// first, and among those equally used, the longest unused.
    pub max_records: usize,
}

impl Default for Policy {
    fn default() -> Policy {
        Policy {
            episode_age: Duration::from_secs(30 * 24 * 60 * 60),
            keep_episodes: 20,
            max_records: 1000,
        }
    }
}

/// Why tidying forgets a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// An episode not used for [`Policy::episode_age`], beyond the newest
    /// of its thread.
    Faded,
    /// The scope held more than [`Policy::max_records`].
    OverCeiling,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::Faded => "faded",
            Reason::OverCeiling => "over the ceiling",
        }
    }
}

/// A record tidying forgets, or would forget, and why. The record is as it
/// was before, text included, so a preview can show what would go.
#[derive(Debug, Clone, PartialEq)]
pub struct Tidied {
    pub record: Record,
    pub reason: Reason,
}

/// Checks a policy: a ceiling of none would forget every record.
pub(crate) fn check(policy: &Policy) -> Result<(), Error> {
    if policy.max_records == 0 {
        return Err(Error::Invalid(
            "a scope keeps at least one record; max_records is 0".to_string(),
        ));
    }
    Ok(())
}

/// The records of one scope that `policy` says go, as of `now`: faded
/// episodes first, then, if the rest is still over the ceiling, the least
/// used. `records` are the scope's active records, in any order.
pub(crate) fn choose(records: Vec<Record>, policy: &Policy, now: SystemTime) -> Vec<Tidied> {
    let cutoff = now.checked_sub(policy.episode_age).unwrap_or(now);

    // Each thread's episodes, newest first; an episode with no thread is in
    // a thread of its own kind, None.
    let mut threads: HashMap<Option<String>, Vec<i64>> = HashMap::new();
    for r in records.iter().filter(|r| r.kind == Kind::Episode) {
        threads.entry(r.thread.clone()).or_default().push(r.id);
    }
    let mut kept_young: HashSet<i64> = HashSet::new();
    for ids in threads.values_mut() {
        ids.sort_unstable_by(|a, b| b.cmp(a));
        kept_young.extend(ids.iter().take(policy.keep_episodes));
    }

    let (faded, rest): (Vec<Record>, Vec<Record>) = records.into_iter().partition(|r| {
        r.kind == Kind::Episode && !kept_young.contains(&r.id) && last_used(r) <= cutoff
    });
    let mut gone: Vec<Tidied> = faded
        .into_iter()
        .map(|record| Tidied {
            record,
            reason: Reason::Faded,
        })
        .collect();

    if rest.len() > policy.max_records {
        let over = rest.len() - policy.max_records;
        let mut rest = rest;
        // Least used first; then the longest unused; then the oldest.
        rest.sort_by(|a, b| {
            a.uses
                .cmp(&b.uses)
                .then(last_used(a).cmp(&last_used(b)))
                .then(a.id.cmp(&b.id))
        });
        gone.extend(rest.into_iter().take(over).map(|record| Tidied {
            record,
            reason: Reason::OverCeiling,
        }));
    }
    gone
}

/// When a record was last of use: last recalled or packed, or written.
fn last_used(r: &Record) -> SystemTime {
    r.last_used_at.unwrap_or(r.created_at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Scope, Trust};

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    fn record(id: i64, kind: Kind, thread: Option<&str>, age_days: u32, uses: i32) -> Record {
        let at = SystemTime::UNIX_EPOCH + 100 * DAY - age_days * DAY;
        Record {
            id,
            scope: Scope::new("agent:researcher").unwrap(),
            kind,
            text: format!("record {id}"),
            thread: thread.map(str::to_string),
            trust: Trust::Trusted,
            source: None,
            version: 1,
            replaced_by: None,
            created_at: at,
            updated_at: at,
            last_used_at: None,
            uses,
            promoted_from: None,
            promoted_by: None,
        }
    }

    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + 100 * DAY
    }

    fn ids(gone: &[Tidied], reason: Reason) -> Vec<i64> {
        let mut ids: Vec<i64> = gone
            .iter()
            .filter(|t| t.reason == reason)
            .map(|t| t.record.id)
            .collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn old_episodes_fade_beyond_the_newest_of_their_thread() {
        let policy = Policy {
            keep_episodes: 2,
            ..Policy::default()
        };
        let records = vec![
            // Thread a: four old episodes; the two newest stay.
            record(1, Kind::Episode, Some("a"), 60, 0),
            record(2, Kind::Episode, Some("a"), 50, 0),
            record(3, Kind::Episode, Some("a"), 40, 0),
            record(4, Kind::Episode, Some("a"), 35, 0),
            // Thread b: one old episode, the newest of its thread.
            record(5, Kind::Episode, Some("b"), 90, 0),
            // A young episode, and an old lesson: neither fades.
            record(6, Kind::Episode, Some("a"), 1, 0),
            record(7, Kind::Lesson, None, 90, 0),
        ];
        let gone = choose(records, &policy, now());
        assert_eq!(ids(&gone, Reason::Faded), vec![1, 2, 3]);
        assert!(ids(&gone, Reason::OverCeiling).is_empty());
    }

    #[test]
    fn a_recent_use_keeps_an_old_episode() {
        let policy = Policy {
            keep_episodes: 0,
            ..Policy::default()
        };
        let mut used = record(1, Kind::Episode, Some("a"), 60, 3);
        used.last_used_at = Some(now() - DAY);
        let unused = record(2, Kind::Episode, Some("a"), 60, 0);
        let gone = choose(vec![used, unused], &policy, now());
        assert_eq!(ids(&gone, Reason::Faded), vec![2]);
    }

    #[test]
    fn past_the_ceiling_the_least_used_go_first() {
        let policy = Policy {
            max_records: 3,
            ..Policy::default()
        };
        let records = vec![
            record(1, Kind::Lesson, None, 10, 5),
            record(2, Kind::Fact, None, 10, 0),
            record(3, Kind::Fact, None, 20, 0),
            record(4, Kind::Preference, None, 5, 2),
            record(5, Kind::Fact, None, 1, 0),
        ];
        let gone = choose(records, &policy, now());
        // Three unused facts; the two longest unused go.
        assert_eq!(ids(&gone, Reason::OverCeiling), vec![2, 3]);
    }

    #[test]
    fn faded_episodes_count_towards_the_ceiling() {
        let policy = Policy {
            keep_episodes: 0,
            max_records: 2,
            ..Policy::default()
        };
        let records = vec![
            record(1, Kind::Episode, Some("a"), 60, 0),
            record(2, Kind::Lesson, None, 60, 1),
            record(3, Kind::Lesson, None, 60, 2),
        ];
        let gone = choose(records, &policy, now());
        assert_eq!(ids(&gone, Reason::Faded), vec![1]);
        assert!(ids(&gone, Reason::OverCeiling).is_empty());
    }

    #[test]
    fn a_ceiling_of_none_is_refused() {
        let policy = Policy {
            max_records: 0,
            ..Policy::default()
        };
        assert!(matches!(check(&policy), Err(Error::Invalid(_))));
    }
}
