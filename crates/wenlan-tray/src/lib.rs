// SPDX-License-Identifier: Apache-2.0
use fs2::FileExt;
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

pub fn data_root() -> PathBuf {
    std::env::var_os("WENLAN_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::data_local_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("wenlan")
        })
}

fn lock_contended(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::WouldBlock
        || fs2::lock_contended_error()
            .raw_os_error()
            .is_some_and(|raw| error.raw_os_error() == Some(raw))
}

pub fn try_lock(root: &Path, name: &str) -> io::Result<Option<File>> {
    fs::create_dir_all(root)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(name))?;
    match file.try_lock_exclusive() {
        Ok(()) => Ok(Some(file)),
        Err(e) if lock_contended(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn should_exit(root: &Path) -> bool {
    root.join("icon.off").exists() || root.join("tray.stop").exists()
}

pub fn app_running(root: &Path) -> io::Result<bool> {
    Ok(try_lock(root, "tray-app.lock")?.is_none())
}

pub fn host() -> String {
    std::env::var("WENLAN_HOST")
        .unwrap_or_else(|_| "http://127.0.0.1:7878".into())
        .trim_end_matches('/')
        .to_string()
}

/// Shown until the first health check answers.
pub const CHECKING_TEXT: &str = "Checking Wenlan…";

/// The daemon sets this (to `1`) when it runs the helper as its own child.
/// Same name as `wenlan_core::menubar::OWNED_BY_DAEMON_ENV`.
pub const OWNED_BY_DAEMON_ENV: &str = "WENLAN_TRAY_OWNED_BY_DAEMON";

/// Failed health checks in a row (one every two seconds) after which a helper
/// its daemon owns exits, so a daemon that crashed leaves no stale icon.
pub const MISSED_HEALTH_LIMIT: u32 = 15;

pub fn owned_by_daemon() -> bool {
    std::env::var_os(OWNED_BY_DAEMON_ENV).is_some_and(|value| !value.is_empty())
}

/// Counts health checks that failed in a row.
#[derive(Debug, Default)]
pub struct MissedHealth {
    in_a_row: u32,
}

impl MissedHealth {
    /// Record one check. True once a daemon-owned helper has missed
    /// [`MISSED_HEALTH_LIMIT`] in a row; a helper nobody owns never exits this
    /// way, and any answer starts the count over.
    pub fn observe(&mut self, healthy: bool, owned_by_daemon: bool) -> bool {
        self.in_a_row = if healthy {
            0
        } else {
            self.in_a_row.saturating_add(1)
        };
        owned_by_daemon && self.in_a_row >= MISSED_HEALTH_LIMIT
    }
}

pub fn status_text(healthy: bool) -> &'static str {
    if healthy {
        "Wenlan is running"
    } else {
        "Wenlan is not running"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_labels_match_health() {
        assert_eq!(status_text(true), "Wenlan is running");
        assert_eq!(status_text(false), "Wenlan is not running");
    }

    #[test]
    fn a_daemon_owned_helper_exits_after_enough_missed_health_checks_in_a_row() {
        let mut missed = MissedHealth::default();
        for _ in 1..MISSED_HEALTH_LIMIT {
            assert!(!missed.observe(false, true));
        }
        assert!(missed.observe(false, true), "the limit is reached");
        assert!(missed.observe(false, true), "and it stays reached");

        assert!(!missed.observe(true, true), "an answer starts over");
        for _ in 1..MISSED_HEALTH_LIMIT {
            assert!(!missed.observe(false, true));
        }
        assert!(!missed.observe(true, true));
        assert!(!missed.observe(false, true), "one miss after an answer");

        let mut free = MissedHealth::default();
        for _ in 0..(MISSED_HEALTH_LIMIT * 3) {
            assert!(!free.observe(false, false), "nobody owns this helper");
        }
    }

    #[test]
    fn the_owner_flag_is_the_name_the_daemon_sets() {
        assert_eq!(OWNED_BY_DAEMON_ENV, "WENLAN_TRAY_OWNED_BY_DAEMON");
    }

    #[test]
    fn only_lock_contention_is_reported_as_an_occupied_lock() {
        assert!(lock_contended(&io::Error::from(io::ErrorKind::WouldBlock)));
        assert!(!lock_contended(&io::Error::other("permission denied")));
    }

    #[test]
    fn locks_and_markers_control_lifetime() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let helper = try_lock(root, "tray-helper.lock").unwrap().unwrap();
        assert!(try_lock(root, "tray-helper.lock").unwrap().is_none());
        assert!(!app_running(root).unwrap());
        let app = try_lock(root, "tray-app.lock").unwrap().unwrap();
        assert!(app_running(root).unwrap());
        drop(app);
        assert!(!app_running(root).unwrap());
        fs::write(root.join("icon.off"), "").unwrap();
        assert!(should_exit(root));
        fs::remove_file(root.join("icon.off")).unwrap();
        assert!(!should_exit(root));
        // The app must wait for the helper to release its visibility guard.
        let visible = try_lock(root, "tray-visible.lock").unwrap().unwrap();
        let app = try_lock(root, "tray-app.lock").unwrap().unwrap();
        assert!(app_running(root).unwrap());
        assert!(try_lock(root, "tray-visible.lock").unwrap().is_none());
        drop(visible);
        let app_visible = try_lock(root, "tray-visible.lock").unwrap().unwrap();
        drop(app_visible);
        drop(app);
        assert!(!app_running(root).unwrap());
        drop(helper);
        assert!(try_lock(root, "tray-helper.lock").unwrap().is_some());
    }
}
