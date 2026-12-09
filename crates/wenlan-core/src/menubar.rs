// SPDX-License-Identifier: Apache-2.0
//! The menu bar icon (a tray icon elsewhere).
//!
//! The daemon runs the separate `wenlan-tray` helper as its child, and
//! `wenlan start` waits to see it come up. Both read the rules here, so the
//! daemon and the command agree on when an icon should exist. Nothing in this
//! module starts or stops a process; the daemon owns that.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// Present in the data root: the person asked for no icon.
pub const ICON_OFF_MARKER: &str = "icon.off";
/// Present in the data root: a helper that is running should exit.
pub const TRAY_STOP_FILE: &str = "tray.stop";
/// Held by the helper for as long as it runs.
pub const HELPER_LOCK: &str = "tray-helper.lock";
/// Held by the helper while its icon is on screen.
pub const VISIBLE_LOCK: &str = "tray-visible.lock";
/// Held by the desktop app while it shows the icon itself.
pub const APP_LOCK: &str = "tray-app.lock";

/// A helper that ends sooner than this after its start did not work.
pub const QUICK_EXIT: Duration = Duration::from_secs(30);
/// After this many failures in a row the daemon stops trying.
pub const GIVE_UP_AFTER: u32 = 3;

/// The name people see for the icon: "menu bar icon" on macOS, "tray icon"
/// elsewhere. `sentence_start` capitalises it.
pub fn icon_noun(sentence_start: bool) -> &'static str {
    match (cfg!(target_os = "macos"), sentence_start) {
        (true, true) => "Menu bar icon",
        (true, false) => "menu bar icon",
        (false, true) => "Tray icon",
        (false, false) => "tray icon",
    }
}

/// `WENLAN_NO_AUTOSTART` set to anything but empty: tests and CI must never
/// start a helper (or a daemon) of their own accord.
pub fn autostart_disabled(env_value: Option<&std::ffi::OsStr>) -> bool {
    env_value.is_some_and(|value| !value.is_empty())
}

pub fn autostart_disabled_from_env() -> bool {
    autostart_disabled(std::env::var_os("WENLAN_NO_AUTOSTART").as_deref())
}

/// macOS: `launchctl managername` prints `Aqua` inside a logged-in desktop
/// session (and `Background` or `System` in a daemon or SSH session).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn managername_is_desktop(output: &str) -> bool {
    output.trim() == "Aqua"
}

/// Linux: a display server is named by `DISPLAY` or `WAYLAND_DISPLAY`.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
fn display_is_set(display: Option<&str>, wayland_display: Option<&str>) -> bool {
    [display, wayland_display]
        .into_iter()
        .flatten()
        .any(|value| !value.is_empty())
}

/// Whether this process runs inside a desktop session that can show an icon.
/// Windows assumes yes; that path is untested.
pub fn has_desktop_session() -> bool {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("launchctl")
            .arg("managername")
            .output()
            .is_ok_and(|output| {
                output.status.success()
                    && managername_is_desktop(&String::from_utf8_lossy(&output.stdout))
            })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        display_is_set(
            std::env::var("DISPLAY").ok().as_deref(),
            std::env::var("WAYLAND_DISPLAY").ok().as_deref(),
        )
    }
    #[cfg(windows)]
    {
        true
    }
}

pub fn helper_executable_name() -> &'static str {
    if cfg!(windows) {
        "wenlan-tray.exe"
    } else {
        "wenlan-tray"
    }
}

/// The helper next to the running executable, else the one in `~/.wenlan/bin`.
/// `WENLAN_TEST_TRAY_EXECUTABLE` names a stand-in for tests.
pub fn find_helper_executable() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("WENLAN_TEST_TRAY_EXECUTABLE") {
        return Some(PathBuf::from(path));
    }
    let name = helper_executable_name();
    if let Ok(current) = std::env::current_exe() {
        let sibling = current.with_file_name(name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    let installed = crate::home_bin::home_bin_dir(&dirs::home_dir()?).join(name);
    installed.is_file().then_some(installed)
}

/// Whether another process holds the lock `name` in `root`. A lock file that
/// does not exist is not held, and looking never creates one.
pub fn lock_is_held(root: &Path, name: &str) -> std::io::Result<bool> {
    use fs2::FileExt;
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(root.join(name))
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    match file.try_lock_exclusive() {
        Ok(()) => {
            FileExt::unlock(&file)?;
            Ok(false)
        }
        Err(error)
            if error.kind() == std::io::ErrorKind::WouldBlock
                || error.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
        {
            Ok(true)
        }
        Err(error) => Err(error),
    }
}

/// What the daemon sees each time it asks whether to start the helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpawnInputs {
    pub desktop_session: bool,
    pub icon_off: bool,
    pub stop_requested: bool,
    /// Another process holds `tray-helper.lock`.
    pub helper_running: bool,
    pub binary_found: bool,
    pub autostart_disabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    AutostartDisabled,
    NoDesktopSession,
    IconOff,
    StopRequested,
    HelperRunning,
    NoBinary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnDecision {
    Spawn,
    /// Not now; ask again later.
    Hold(Hold),
    /// Too many quick failures; stay quiet until the marker changes.
    GiveUp,
}

pub fn spawn_decision(inputs: &SpawnInputs, consecutive_failures: u32) -> SpawnDecision {
    if inputs.autostart_disabled {
        SpawnDecision::Hold(Hold::AutostartDisabled)
    } else if !inputs.desktop_session {
        SpawnDecision::Hold(Hold::NoDesktopSession)
    } else if inputs.icon_off {
        SpawnDecision::Hold(Hold::IconOff)
    } else if inputs.stop_requested {
        SpawnDecision::Hold(Hold::StopRequested)
    } else if inputs.helper_running {
        SpawnDecision::Hold(Hold::HelperRunning)
    } else if !inputs.binary_found {
        SpawnDecision::Hold(Hold::NoBinary)
    } else if consecutive_failures >= GIVE_UP_AFTER {
        SpawnDecision::GiveUp
    } else {
        SpawnDecision::Spawn
    }
}

/// Counts helpers that ended too soon. A deliberate stop (the marker or the
/// stop file was there when it ended) and a long run both clear the count; so
/// does a change of the `icon.off` marker.
#[derive(Debug, Default)]
pub struct FailureTally {
    failures: u32,
    icon_off: Option<bool>,
}

impl FailureTally {
    pub fn failures(&self) -> u32 {
        self.failures
    }

    pub fn observe_icon_off(&mut self, icon_off: bool) {
        if self.icon_off.is_some_and(|seen| seen != icon_off) {
            self.failures = 0;
        }
        self.icon_off = Some(icon_off);
    }

    pub fn helper_exited(&mut self, ran_for: Duration, stop_requested: bool) {
        if stop_requested || ran_for >= QUICK_EXIT {
            self.failures = 0;
        } else {
            self.failures += 1;
        }
    }
}

/// What `wenlan start` does about the icon once the daemon is healthy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartIconPlan {
    /// No line: nothing here can show an icon, or the daemon will not start one.
    Skip,
    NoHelper,
    Wait,
}

pub fn start_icon_plan(
    desktop_session: bool,
    autostart_disabled: bool,
    binary_found: bool,
) -> StartIconPlan {
    if !desktop_session || autostart_disabled {
        StartIconPlan::Skip
    } else if !binary_found {
        StartIconPlan::NoHelper
    } else {
        StartIconPlan::Wait
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconState {
    /// The helper shows the icon.
    Visible,
    /// The desktop app shows it.
    App,
    /// Not up yet; the daemon is still starting it. Never an error.
    Starting,
}

/// The state to report, or `None` to keep waiting. The app wins over the
/// helper; at the deadline an icon that is not up yet is still just starting.
pub fn icon_state(
    app_lock_held: bool,
    visible_lock_held: bool,
    deadline_passed: bool,
) -> Option<IconState> {
    if app_lock_held {
        Some(IconState::App)
    } else if visible_lock_held {
        Some(IconState::Visible)
    } else if deadline_passed {
        Some(IconState::Starting)
    } else {
        None
    }
}

/// What `wenlan status` says about the icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconStatus {
    /// The helper shows the icon.
    On,
    /// The desktop app shows it.
    ShownByApp,
    /// The person asked for no icon.
    Hidden,
    /// This copy of Wenlan has no helper to show one.
    NotInstalled,
    /// Nothing shows it right now, and nothing says why (Wenlan is stopped).
    Off,
}

impl IconStatus {
    pub fn word(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::ShownByApp => "shown by the Wenlan app",
            Self::Hidden => "hidden",
            Self::NotInstalled => "not installed",
            Self::Off => "off",
        }
    }
}

/// An icon on screen wins over every setting, so a stopped Wenlan never reads
/// "on": the visible lock is the helper's, held only while its icon is shown.
pub fn icon_status(
    visible_lock_held: bool,
    app_lock_held: bool,
    icon_off: bool,
    helper_found: bool,
) -> IconStatus {
    if visible_lock_held {
        IconStatus::On
    } else if app_lock_held {
        IconStatus::ShownByApp
    } else if icon_off {
        IconStatus::Hidden
    } else if !helper_found {
        IconStatus::NotInstalled
    } else {
        IconStatus::Off
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> SpawnInputs {
        SpawnInputs {
            desktop_session: true,
            icon_off: false,
            stop_requested: false,
            helper_running: false,
            binary_found: true,
            autostart_disabled: false,
        }
    }

    #[test]
    fn the_icon_is_named_for_the_platform() {
        let mac = cfg!(target_os = "macos");
        assert_eq!(icon_noun(true).starts_with("Menu bar"), mac);
        assert_eq!(icon_noun(false).starts_with("menu bar"), mac);
        assert_eq!(icon_noun(true).to_lowercase(), icon_noun(false));
    }

    #[test]
    fn a_desktop_session_is_told_by_the_platform_signal() {
        assert!(managername_is_desktop("Aqua\n"));
        assert!(!managername_is_desktop("Background\n"));
        assert!(!managername_is_desktop("System"));
        assert!(!managername_is_desktop(""));
        assert!(display_is_set(Some(":0"), None));
        assert!(display_is_set(None, Some("wayland-0")));
        assert!(!display_is_set(None, None));
        assert!(!display_is_set(Some(""), Some("")));
    }

    #[test]
    fn autostart_is_off_only_for_a_value() {
        use std::ffi::OsStr;
        assert!(!autostart_disabled(None));
        assert!(!autostart_disabled(Some(OsStr::new(""))));
        assert!(autostart_disabled(Some(OsStr::new("1"))));
    }

    #[test]
    fn a_ready_desktop_spawns_the_helper() {
        assert_eq!(spawn_decision(&ready(), 0), SpawnDecision::Spawn);
        assert_eq!(spawn_decision(&ready(), 2), SpawnDecision::Spawn);
    }

    #[test]
    fn each_blocker_holds_the_helper_back() {
        let cases = [
            (
                SpawnInputs {
                    autostart_disabled: true,
                    ..ready()
                },
                Hold::AutostartDisabled,
            ),
            (
                SpawnInputs {
                    desktop_session: false,
                    ..ready()
                },
                Hold::NoDesktopSession,
            ),
            (
                SpawnInputs {
                    icon_off: true,
                    ..ready()
                },
                Hold::IconOff,
            ),
            (
                SpawnInputs {
                    stop_requested: true,
                    ..ready()
                },
                Hold::StopRequested,
            ),
            (
                SpawnInputs {
                    helper_running: true,
                    ..ready()
                },
                Hold::HelperRunning,
            ),
            (
                SpawnInputs {
                    binary_found: false,
                    ..ready()
                },
                Hold::NoBinary,
            ),
        ];
        for (inputs, hold) in cases {
            assert_eq!(spawn_decision(&inputs, 0), SpawnDecision::Hold(hold));
        }
    }

    #[test]
    fn three_quick_failures_give_up_but_a_marker_still_holds_first() {
        assert_eq!(spawn_decision(&ready(), 3), SpawnDecision::GiveUp);
        let off = SpawnInputs {
            icon_off: true,
            ..ready()
        };
        assert_eq!(spawn_decision(&off, 3), SpawnDecision::Hold(Hold::IconOff));
    }

    #[test]
    fn only_quick_unrequested_exits_count_as_failures() {
        let mut tally = FailureTally::default();
        tally.helper_exited(Duration::from_secs(1), false);
        tally.helper_exited(Duration::from_secs(29), false);
        assert_eq!(tally.failures(), 2);
        tally.helper_exited(Duration::from_secs(30), false);
        assert_eq!(tally.failures(), 0, "a long run resets the count");
        tally.helper_exited(Duration::from_secs(1), false);
        tally.helper_exited(Duration::from_secs(1), true);
        assert_eq!(tally.failures(), 0, "a requested stop is not a failure");
    }

    #[test]
    fn a_changed_icon_marker_starts_the_count_over() {
        let mut tally = FailureTally::default();
        tally.observe_icon_off(false);
        for _ in 0..3 {
            tally.helper_exited(Duration::from_secs(1), false);
        }
        tally.observe_icon_off(false);
        assert_eq!(tally.failures(), 3, "an unchanged marker keeps the count");
        tally.observe_icon_off(true);
        assert_eq!(tally.failures(), 0);
        tally.helper_exited(Duration::from_secs(1), false);
        tally.observe_icon_off(false);
        assert_eq!(tally.failures(), 0);
    }

    #[test]
    fn start_plans_the_icon_line_from_what_can_show_one() {
        assert_eq!(start_icon_plan(false, false, true), StartIconPlan::Skip);
        assert_eq!(start_icon_plan(true, true, true), StartIconPlan::Skip);
        assert_eq!(start_icon_plan(true, false, false), StartIconPlan::NoHelper);
        assert_eq!(start_icon_plan(true, false, true), StartIconPlan::Wait);
    }

    #[test]
    fn readiness_names_the_owner_and_never_fails_at_the_deadline() {
        assert_eq!(icon_state(true, true, false), Some(IconState::App));
        assert_eq!(icon_state(false, true, false), Some(IconState::Visible));
        assert_eq!(icon_state(true, false, true), Some(IconState::App));
        assert_eq!(icon_state(false, false, false), None);
        assert_eq!(icon_state(false, false, true), Some(IconState::Starting));
    }

    #[test]
    fn a_lock_is_held_only_while_another_handle_keeps_it() {
        use fs2::FileExt;
        let root = tempfile::tempdir().unwrap();
        assert!(!lock_is_held(root.path(), HELPER_LOCK).unwrap());
        assert!(
            !root.path().join(HELPER_LOCK).exists(),
            "looking does not create the lock file"
        );
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.path().join(HELPER_LOCK))
            .unwrap();
        file.lock_exclusive().unwrap();
        assert!(lock_is_held(root.path(), HELPER_LOCK).unwrap());
        FileExt::unlock(&file).unwrap();
        assert!(!lock_is_held(root.path(), HELPER_LOCK).unwrap());
    }

    #[test]
    fn the_status_reads_the_locks_before_the_settings() {
        // (visible, app, icon.off, helper found)
        assert_eq!(icon_status(true, false, false, true), IconStatus::On);
        assert_eq!(icon_status(true, true, true, false), IconStatus::On);
        assert_eq!(
            icon_status(false, true, false, true),
            IconStatus::ShownByApp
        );
        assert_eq!(
            icon_status(false, true, true, false),
            IconStatus::ShownByApp
        );
        assert_eq!(icon_status(false, false, true, true), IconStatus::Hidden);
        assert_eq!(icon_status(false, false, true, false), IconStatus::Hidden);
        assert_eq!(
            icon_status(false, false, false, false),
            IconStatus::NotInstalled
        );
        // Enabled and installed but nothing on screen: Wenlan is stopped.
        assert_eq!(icon_status(false, false, false, true), IconStatus::Off);
    }

    #[test]
    fn each_status_has_its_own_word() {
        let words: Vec<_> = [
            IconStatus::On,
            IconStatus::ShownByApp,
            IconStatus::Hidden,
            IconStatus::NotInstalled,
            IconStatus::Off,
        ]
        .into_iter()
        .map(IconStatus::word)
        .collect();
        assert_eq!(
            words,
            [
                "on",
                "shown by the Wenlan app",
                "hidden",
                "not installed",
                "off"
            ]
        );
    }
}
