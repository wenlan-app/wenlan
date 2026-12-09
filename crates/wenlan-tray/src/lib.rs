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
