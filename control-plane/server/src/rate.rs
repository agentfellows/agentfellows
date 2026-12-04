//! How often one caller may ask, so that one with a loop gone wrong, or
//! guessing, does not take the server from the others.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Each caller's requests are counted over this long.
const WINDOW: Duration = Duration::from_secs(10);
/// The most one caller may make in a window: 300 a second.
const MOST: u32 = 3_000;
/// The most callers counted at once. Past it, new ones go uncounted until
/// the next window: refusing them would let one caller shut out the rest.
const CALLERS: usize = 10_000;

/// The requests of this window, by caller.
pub struct Rate {
    counts: Mutex<(Instant, HashMap<u64, u32>)>,
}

impl Default for Rate {
    fn default() -> Rate {
        Rate {
            counts: Mutex::new((Instant::now(), HashMap::new())),
        }
    }
}

impl Rate {
    /// Counts a request by `caller` and says whether it may go on.
    pub fn allows(&self, caller: u64) -> bool {
        self.allows_at(caller, Instant::now())
    }

    fn allows_at(&self, caller: u64, now: Instant) -> bool {
        // Nothing panics while holding the lock.
        let mut counts = self.counts.lock().expect("the counts");
        if now.duration_since(counts.0) >= WINDOW {
            *counts = (now, HashMap::new());
        }
        let full = counts.1.len() >= CALLERS;
        match counts.1.get_mut(&caller) {
            Some(n) => {
                *n = n.saturating_add(1);
                *n <= MOST
            }
            None => {
                if !full {
                    counts.1.insert(caller, 1);
                }
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_caller_is_held_back_and_others_are_not() {
        let rate = Rate::default();
        let now = Instant::now();
        assert!((0..MOST).all(|_| rate.allows_at(1, now)));
        assert!(!rate.allows_at(1, now));
        assert!(rate.allows_at(2, now));
        assert!(rate.allows_at(1, now + WINDOW), "a new window");
    }

    #[test]
    fn many_callers_shut_no_one_out() {
        let rate = Rate::default();
        let now = Instant::now();
        for caller in 0..CALLERS as u64 + 10 {
            assert!(rate.allows_at(caller, now));
        }
        assert_eq!(rate.counts.lock().unwrap().1.len(), CALLERS);
    }
}
