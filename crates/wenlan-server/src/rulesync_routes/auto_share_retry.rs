// SPDX-License-Identifier: Apache-2.0
//! Pacing for Wenlan's own work after each background sync, which runs every
//! scheduler poll. Kept in memory only: a restart simply tries once more.
//!
//! - A one-tool skill whose automatic share failed for a passing cause (the
//!   renderer could not run, a write raced, a file was busy) waits before the
//!   next try, longer after each failure, until its files change.
//! - The check of kept Undo receipts renders every receipt, so it runs only
//!   when the receipts, the skills or their folders changed since the last
//!   check that finished.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The wait after the first failed try; each later failure doubles it.
const FIRST_WAIT: Duration = Duration::from_secs(60);
/// The longest wait between tries.
const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);
/// Failed tries after which a skill's tile stops promising the next sync.
pub(super) const STILL_TRYING_AFTER: u32 = 2;
/// The name the Undo receipt check is paced under; no skill has an empty name.
const RECEIPT_CHECK: &str = "";

struct Failing {
    version: String,
    failures: u32,
    retry_at: Instant,
}

struct Memory {
    failing: BTreeMap<(PathBuf, String), Failing>,
    checked: BTreeMap<PathBuf, String>,
}

static MEMORY: Mutex<Memory> = Mutex::new(Memory {
    failing: BTreeMap::new(),
    checked: BTreeMap::new(),
});

fn with<T>(f: impl FnOnce(&mut Memory) -> T) -> T {
    let mut memory = MEMORY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut memory)
}

fn key(data: &Path, name: &str) -> (PathBuf, String) {
    (data.to_owned(), name.to_owned())
}

/// Whether `name` at this files version failed lately and its wait is not over.
/// A different version forgets the failures.
pub(super) fn waiting(data: &Path, name: &str, version: &str) -> bool {
    with(|memory| {
        let key = key(data, name);
        match memory.failing.get(&key) {
            Some(failing) if failing.version != version => {
                memory.failing.remove(&key);
                false
            }
            Some(failing) => Instant::now() < failing.retry_at,
            None => false,
        }
    })
}

/// Record a failed try of `name` at this files version.
pub(super) fn failed(data: &Path, name: &str, version: &str) {
    with(|memory| {
        let failing = memory
            .failing
            .entry(key(data, name))
            .or_insert_with(|| Failing {
                version: version.to_owned(),
                failures: 0,
                retry_at: Instant::now(),
            });
        if failing.version != version {
            failing.version = version.to_owned();
            failing.failures = 0;
        }
        failing.failures = failing.failures.saturating_add(1);
        let doublings = failing.failures.saturating_sub(1).min(16);
        let wait = FIRST_WAIT.saturating_mul(1 << doublings).min(LONGEST_WAIT);
        failing.retry_at = Instant::now() + wait;
    });
}

/// Forget the failures of `name`: it was shared, or a lasting reason was saved.
pub(super) fn settled(data: &Path, name: &str) {
    with(|memory| {
        memory.failing.remove(&key(data, name));
    });
}

/// How many tries of `name` at this files version failed in a row.
pub(super) fn failures(data: &Path, name: &str, version: &str) -> u32 {
    with(|memory| {
        memory
            .failing
            .get(&key(data, name))
            .filter(|failing| failing.version == version)
            .map_or(0, |failing| failing.failures)
    })
}

/// Whether the Undo receipt check may be skipped: the last finished check saw
/// this same state, or the last one failed on it and its wait is not over.
pub(super) fn receipts_unchanged(data: &Path, state: &str) -> bool {
    with(|memory| memory.checked.get(data).is_some_and(|seen| seen == state))
        || waiting(data, RECEIPT_CHECK, state)
}

/// The receipt check finished and left this state.
pub(super) fn receipts_checked(data: &Path, state: String) {
    settled(data, RECEIPT_CHECK);
    with(|memory| {
        memory.checked.insert(data.to_owned(), state);
    });
}

/// The receipt check failed on this state.
pub(super) fn receipt_check_failed(data: &Path, state: &str) {
    with(|memory| {
        memory.checked.remove(data);
    });
    failed(data, RECEIPT_CHECK, state);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ux_skill_42_a_failed_auto_share_waits_longer_each_time_and_resets_on_change() {
        let data = tempfile::tempdir().unwrap();
        let data = data.path();
        assert!(!waiting(data, "solo", "v1"));
        failed(data, "solo", "v1");
        assert!(waiting(data, "solo", "v1"));
        assert_eq!(failures(data, "solo", "v1"), 1);
        let first = with(|memory| memory.failing[&key(data, "solo")].retry_at);
        failed(data, "solo", "v1");
        let second = with(|memory| memory.failing[&key(data, "solo")].retry_at);
        assert!(second > first + FIRST_WAIT / 2);
        for _ in 0..40 {
            failed(data, "solo", "v1");
        }
        let last = with(|memory| memory.failing[&key(data, "solo")].retry_at);
        assert!(last <= Instant::now() + LONGEST_WAIT);
        // Changed files try again at once.
        assert!(!waiting(data, "solo", "v2"));
        assert_eq!(failures(data, "solo", "v1"), 0);
        failed(data, "solo", "v2");
        settled(data, "solo");
        assert!(!waiting(data, "solo", "v2"));
    }
}
