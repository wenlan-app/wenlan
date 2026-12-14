// SPDX-License-Identifier: Apache-2.0
//! The menu bar icon belongs to the daemon: it runs the separate
//! `wenlan-tray` helper as its own child, so the icon is there whenever Wenlan
//! is running and gone when it is not.
//!
//! Every [`POLL`] the supervisor asks the rules in `wenlan_core::menubar`
//! whether a helper should exist. The helper exits by itself when `icon.off`
//! or `tray.stop` appears, and is started again when the marker goes. A helper
//! that ends within 30 seconds of its start counts as a failure; after three
//! in a row the supervisor stays quiet until the `icon.off` marker changes or
//! the daemon restarts. At shutdown the child is killed and reaped.
//!
//! When the supervisor starts it also takes down the login item 0.23.x made
//! for the helper (see `wenlan_core::menubar`), and asks the helper that item
//! started to quit, so an upgrade needs no command from the person.
//!
//! `WENLAN_NO_AUTOSTART` (any non-empty value) turns the whole thing off, as
//! it does the CLI's own background starts, so tests and CI never open an icon.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use wenlan_core::menubar::{
    self, FailureTally, SpawnDecision, SpawnInputs, HELPER_LOCK, ICON_OFF_MARKER, TRAY_STOP_FILE,
};

use crate::lifecycle;

const POLL: Duration = Duration::from_secs(2);

/// The tray icon talks to the desktop over the user's D-Bus session bus.
const SESSION_BUS_VAR: &str = "DBUS_SESSION_BUS_ADDRESS";

type ChildSlot = Arc<Mutex<Option<Child>>>;

/// The daemon's one helper, kept where `exit_daemon` can reach it: the process
/// ends with `_exit`, which can come before this task finishes its own cleanup.
static RUNNING: OnceLock<ChildSlot> = OnceLock::new();

struct Config {
    root: PathBuf,
    host: String,
    poll: Duration,
    autostart_disabled: bool,
    /// The daemon's session bus address, handed on to the helper when present.
    session_bus: Option<OsString>,
    desktop_session: Arc<dyn Fn() -> bool + Send + Sync>,
    find_executable: Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>,
    /// Removes the login item 0.23.x made for this data root; true when one
    /// was there.
    legacy_cleanup: LegacyCleanup,
}

type LegacyCleanup = Arc<dyn Fn(&Path) -> anyhow::Result<bool> + Send + Sync>;

/// How long an old helper gets to quit once its login item is gone.
const OLD_HELPER_QUIT_WAIT: Duration = Duration::from_secs(10);

/// A `tray.stop` left by `wenlan stop` (for a helper of an older release)
/// must not keep this daemon's helper from starting.
fn clear_stale_stop(root: &Path) {
    if let Err(error) = std::fs::remove_file(root.join(TRAY_STOP_FILE)) {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!("could not clear {TRAY_STOP_FILE}: {error}");
        }
    }
}

pub fn start(
    data_root: &Path,
    daemon_origin_url: String,
    shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let root = std::path::absolute(data_root).unwrap_or_else(|_| data_root.to_path_buf());
    clear_stale_stop(&root);
    let slot = ChildSlot::default();
    if RUNNING.set(slot.clone()).is_err() {
        return;
    }
    let config = Config {
        root,
        host: daemon_origin_url,
        poll: POLL,
        autostart_disabled: menubar::autostart_disabled_from_env(),
        session_bus: std::env::var_os(SESSION_BUS_VAR),
        desktop_session: Arc::new(menubar::has_desktop_session),
        find_executable: Arc::new(menubar::find_helper_executable),
        legacy_cleanup: Arc::new(menubar::remove_legacy_login_item_here),
    };
    tokio::spawn(run(config, slot, shutdown));
}

/// Kill and reap the helper if one is running. Safe to call more than once.
pub fn stop_child() {
    if let Some(slot) = RUNNING.get() {
        stop(slot);
    }
}

fn stop(slot: &ChildSlot) {
    let child = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
        tracing::info!("stopped the menu bar icon helper");
    }
}

/// Once, before the first helper: take down the login item 0.23.x made, and
/// when there was one, ask the helper it started to quit so the daemon's own
/// can take its place. Nothing here can fail the daemon.
async fn retire_old_icon(config: &Config) {
    if config.autostart_disabled {
        return;
    }
    let root = config.root.clone();
    let cleanup = config.legacy_cleanup.clone();
    let _ = tokio::task::spawn_blocking(move || match cleanup(&root) {
        Ok(true) => {
            tracing::info!("removed the old menu bar icon login item");
            ask_old_helper_to_quit(&root);
        }
        Ok(false) => {}
        Err(error) => {
            tracing::warn!("could not remove the old menu bar icon login item: {error:#}")
        }
    })
    .await;
}

fn ask_old_helper_to_quit(root: &Path) {
    if !menubar::lock_is_held(root, HELPER_LOCK).unwrap_or(false) {
        return;
    }
    if let Err(error) = std::fs::write(root.join(TRAY_STOP_FILE), b"") {
        tracing::warn!("could not ask the old menu bar icon helper to quit: {error}");
        return;
    }
    let deadline = Instant::now() + OLD_HELPER_QUIT_WAIT;
    while menubar::lock_is_held(root, HELPER_LOCK).unwrap_or(false) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    clear_stale_stop(root);
}

async fn run(config: Config, slot: ChildSlot, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    retire_old_icon(&config).await;
    // Asked once: the session this daemon runs in cannot change, and on macOS
    // asking runs a program. Nothing is asked when autostart is off.
    let desktop_session = !config.autostart_disabled && {
        let ask = config.desktop_session.clone();
        tokio::task::spawn_blocking(move || ask())
            .await
            .unwrap_or(false)
    };
    let mut tally = FailureTally::default();
    let mut started: Option<Instant> = None;
    let mut gave_up = false;
    loop {
        tick(
            &config,
            desktop_session,
            &slot,
            &mut tally,
            &mut started,
            &mut gave_up,
        );
        if lifecycle::sleep_or_shutdown(&mut shutdown, config.poll).await {
            break;
        }
    }
    stop(&slot);
}

fn tick(
    config: &Config,
    desktop_session: bool,
    slot: &ChildSlot,
    tally: &mut FailureTally,
    started: &mut Option<Instant>,
    gave_up: &mut bool,
) {
    let icon_off = config.root.join(ICON_OFF_MARKER).exists();
    let stop_requested = config.root.join(TRAY_STOP_FILE).exists();
    tally.observe_icon_off(icon_off);

    let mut child = slot.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(running) = child.as_mut() {
        match running.try_wait() {
            // Still running. When a marker appears the helper ends by itself.
            Ok(None) => return,
            Ok(Some(status)) => {
                tracing::info!("the menu bar icon helper ended: {status}");
            }
            Err(error) => tracing::warn!("could not check the menu bar icon helper: {error}"),
        }
        *child = None;
        let ran_for = started.take().map(|at| at.elapsed()).unwrap_or_default();
        tally.helper_exited(ran_for, icon_off || stop_requested);
    }

    let executable = (config.find_executable)();
    let inputs = SpawnInputs {
        desktop_session,
        icon_off,
        stop_requested,
        helper_running: menubar::lock_is_held(&config.root, HELPER_LOCK).unwrap_or(true),
        binary_found: executable.is_some(),
        autostart_disabled: config.autostart_disabled,
    };
    match menubar::spawn_decision(&inputs, tally.failures()) {
        SpawnDecision::Spawn => {
            *gave_up = false;
            let Some(executable) = executable else { return };
            match spawn_helper(
                &executable,
                &config.root,
                &config.host,
                config.session_bus.as_deref(),
            ) {
                Ok(helper) => {
                    tracing::info!("started the menu bar icon helper");
                    *child = Some(helper);
                    *started = Some(Instant::now());
                }
                Err(error) => {
                    tracing::warn!("could not start {}: {error}", executable.display());
                    tally.helper_exited(Duration::ZERO, false);
                }
            }
        }
        SpawnDecision::Hold(_) => *gave_up = false,
        SpawnDecision::GiveUp => {
            if !std::mem::replace(gave_up, true) {
                tracing::warn!(
                    "the menu bar icon helper failed {} times in a row; not trying again \
                     until the icon setting changes or the daemon restarts",
                    menubar::GIVE_UP_AFTER
                );
            }
        }
    }
}

fn spawn_helper(
    executable: &Path,
    root: &Path,
    host: &str,
    session_bus: Option<&std::ffi::OsStr>,
) -> std::io::Result<Child> {
    let mut command = Command::new(executable);
    command
        .arg("--data-dir")
        .arg(root)
        .arg("--host")
        .arg(host)
        .env("WENLAN_DATA_DIR", root)
        .env(menubar::OWNED_BY_DAEMON_ENV, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(address) = session_bus {
        command.env(SESSION_BUS_VAR, address);
    }
    // The icon is the daemon's, not the terminal's: a hangup sent to the
    // process group that started the daemon must not reach it.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    command.spawn()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn script(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("fake-tray");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn config(root: &Path, executable: PathBuf) -> Config {
        Config {
            root: root.to_path_buf(),
            host: "http://127.0.0.1:1".into(),
            poll: Duration::from_millis(10),
            autostart_disabled: false,
            session_bus: None,
            desktop_session: Arc::new(|| true),
            find_executable: Arc::new(move || Some(executable.clone())),
            legacy_cleanup: Arc::new(|_| Ok(false)),
        }
    }

    struct Running {
        shutdown: lifecycle::ShutdownHandle,
        task: tokio::task::JoinHandle<()>,
        slot: ChildSlot,
    }

    impl Running {
        fn start(config: Config) -> Self {
            let shutdown = lifecycle::ShutdownHandle::default();
            let slot = ChildSlot::default();
            let task = tokio::spawn(run(config, slot.clone(), shutdown.subscribe()));
            Self {
                shutdown,
                task,
                slot,
            }
        }

        async fn stop(self) -> ChildSlot {
            self.shutdown.request();
            self.task.await.unwrap();
            self.slot
        }
    }

    async fn until(what: &str, mut done: impl FnMut() -> bool) {
        for _ in 0..300 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("timed out waiting for {what}");
    }

    fn lines(path: &Path) -> Vec<String> {
        std::fs::read_to_string(path)
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    fn alive(pid: &str) -> bool {
        Command::new("kill")
            .args(["-0", pid])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[tokio::test]
    async fn the_helper_starts_with_its_arguments_in_its_own_group_and_dies_at_shutdown() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let out = dir.path().join("out");
        let helper = script(
            dir.path(),
            &format!(
                "echo \"$$ $WENLAN_DATA_DIR $@\" > '{}'\nexec sleep 60",
                out.display()
            ),
        );
        let running = Running::start(config(&root, helper));
        until("the helper to start", || !lines(&out).is_empty()).await;

        let line = lines(&out).remove(0);
        let fields: Vec<&str> = line.split(' ').collect();
        let pid = fields[0];
        // A process group named after the helper's pid exists only if the
        // helper leads its own group.
        assert!(
            Command::new("kill")
                .args(["-0", "--", &format!("-{pid}")])
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success()),
            "the helper leads its own process group"
        );
        assert_eq!(
            fields[1..].join(" "),
            format!(
                "{root} --data-dir {root} --host http://127.0.0.1:1",
                root = root.display()
            )
        );
        assert!(alive(pid));

        running.stop().await;
        assert!(!alive(pid), "the helper is killed and reaped at shutdown");
    }

    #[tokio::test]
    async fn the_helper_is_told_its_daemon_owns_it_and_gets_the_session_bus_address() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let out = dir.path().join("out");
        let helper = script(
            dir.path(),
            &format!(
                "echo \"owned=$WENLAN_TRAY_OWNED_BY_DAEMON bus=$DBUS_SESSION_BUS_ADDRESS\" >> '{}'\nexec sleep 60",
                out.display()
            ),
        );
        let mut with_bus = config(&root, helper);
        with_bus.session_bus = Some("unix:path=/run/user/1000/bus".into());
        let running = Running::start(with_bus);
        until("the helper to start", || !lines(&out).is_empty()).await;
        running.stop().await;
        assert_eq!(lines(&out), ["owned=1 bus=unix:path=/run/user/1000/bus"]);
    }

    #[tokio::test]
    async fn the_helper_waits_for_the_marker_to_go_and_never_starts_over_a_held_lock() {
        use fs2::FileExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let out = dir.path().join("out");
        let helper = script(
            dir.path(),
            &format!("echo started >> '{}'\nexec sleep 60", out.display()),
        );
        std::fs::write(root.join(ICON_OFF_MARKER), b"").unwrap();
        let running = Running::start(config(&root, helper));
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(lines(&out).is_empty(), "icon.off keeps the helper away");

        std::fs::remove_file(root.join(ICON_OFF_MARKER)).unwrap();
        until("the helper after the marker went", || {
            !lines(&out).is_empty()
        })
        .await;
        running.stop().await;

        // Someone else holds the helper lock: do not start a second helper.
        std::fs::remove_file(&out).unwrap();
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join(HELPER_LOCK))
            .unwrap();
        lock.lock_exclusive().unwrap();
        let held = Running::start(config(&root, dir.path().join("fake-tray")));
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(lines(&out).is_empty(), "a held tray-helper.lock blocks it");
        held.stop().await;
    }

    #[tokio::test]
    async fn a_marker_added_while_the_helper_runs_ends_it_and_it_comes_back_when_removed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let out = dir.path().join("out");
        // Like the real helper: ends itself when icon.off appears.
        let helper = script(
            dir.path(),
            &format!(
                "echo started >> '{}'\nwhile [ ! -e '{}' ]; do sleep 0.01; done",
                out.display(),
                root.join(ICON_OFF_MARKER).display()
            ),
        );
        let running = Running::start(config(&root, helper));
        until("the first start", || lines(&out).len() == 1).await;

        std::fs::write(root.join(ICON_OFF_MARKER), b"").unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(lines(&out).len(), 1, "no respawn while the marker exists");

        std::fs::remove_file(root.join(ICON_OFF_MARKER)).unwrap();
        until("the start after the marker went", || lines(&out).len() == 2).await;
        running.stop().await;
    }

    #[tokio::test]
    async fn three_quick_failures_stop_the_trying_until_the_marker_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let out = dir.path().join("out");
        let helper = script(
            dir.path(),
            &format!("echo started >> '{}'\nexit 1", out.display()),
        );
        let running = Running::start(config(&root, helper));
        until("three attempts", || lines(&out).len() == 3).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(lines(&out).len(), 3, "it gave up");

        std::fs::write(root.join(ICON_OFF_MARKER), b"").unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        std::fs::remove_file(root.join(ICON_OFF_MARKER)).unwrap();
        until("three more attempts", || lines(&out).len() == 6).await;
        running.stop().await;
    }

    #[tokio::test]
    async fn no_desktop_session_and_no_autostart_start_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let out = dir.path().join("out");
        let helper = script(
            dir.path(),
            &format!("echo started >> '{}'\nexec sleep 60", out.display()),
        );
        let mut headless = config(&root, helper.clone());
        headless.desktop_session = Arc::new(|| false);
        let running = Running::start(headless);
        tokio::time::sleep(Duration::from_millis(150)).await;
        running.stop().await;

        let mut quiet = config(&root, helper);
        quiet.autostart_disabled = true;
        let running = Running::start(quiet);
        tokio::time::sleep(Duration::from_millis(150)).await;
        running.stop().await;
        assert!(lines(&out).is_empty());
    }

    #[tokio::test]
    async fn the_desktop_session_is_asked_once_not_at_every_check() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let helper = script(dir.path(), "exec sleep 60");
        let asked = Arc::new(AtomicUsize::new(0));
        let mut headless = config(&root, helper);
        let counter = asked.clone();
        headless.desktop_session = Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            false
        });
        let running = Running::start(headless);
        // Many checks at the 10 ms test interval.
        tokio::time::sleep(Duration::from_millis(250)).await;
        running.stop().await;
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_old_login_item_is_taken_down_once_before_the_first_helper() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let out = dir.path().join("out");
        let helper = script(
            dir.path(),
            &format!("echo started >> '{}'\nexec sleep 60", out.display()),
        );
        let calls = Arc::new(AtomicUsize::new(0));
        let mut upgraded = config(&root, helper);
        let counter = calls.clone();
        let seen_root = root.clone();
        let out_at_cleanup = out.clone();
        upgraded.legacy_cleanup = Arc::new(move |root| {
            assert_eq!(root, seen_root);
            assert!(
                lines(&out_at_cleanup).is_empty(),
                "the old login item goes before the daemon's helper starts"
            );
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(false)
        });
        let running = Running::start(upgraded);
        until("the helper to start", || !lines(&out).is_empty()).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        running.stop().await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_failed_cleanup_does_not_keep_the_helper_from_starting() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let out = dir.path().join("out");
        let helper = script(
            dir.path(),
            &format!("echo started >> '{}'\nexec sleep 60", out.display()),
        );
        let mut upgraded = config(&root, helper);
        upgraded.legacy_cleanup = Arc::new(|_| anyhow::bail!("changed by hand"));
        let running = Running::start(upgraded);
        until("the helper to start", || !lines(&out).is_empty()).await;
        running.stop().await;
    }

    #[tokio::test]
    async fn no_autostart_leaves_the_old_login_item_alone() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let mut quiet = config(&root, dir.path().join("fake-tray"));
        quiet.autostart_disabled = true;
        let counter = calls.clone();
        quiet.legacy_cleanup = Arc::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(true)
        });
        let running = Running::start(quiet);
        tokio::time::sleep(Duration::from_millis(100)).await;
        running.stop().await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_helper_the_old_login_item_started_is_asked_to_quit_before_the_daemons_starts() {
        use fs2::FileExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let out = dir.path().join("out");
        let helper = script(
            dir.path(),
            &format!("echo started >> '{}'\nexec sleep 60", out.display()),
        );
        // The old helper: holds the helper lock until tray.stop appears.
        let old = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join(HELPER_LOCK))
            .unwrap();
        old.lock_exclusive().unwrap();
        let watched = root.clone();
        let old_helper = std::thread::spawn(move || {
            while !watched.join(TRAY_STOP_FILE).exists() {
                std::thread::sleep(Duration::from_millis(10));
            }
            drop(old);
        });
        let mut upgraded = config(&root, helper);
        upgraded.legacy_cleanup = Arc::new(|_| Ok(true));
        let running = Running::start(upgraded);

        until("the daemon's own helper", || !lines(&out).is_empty()).await;
        old_helper.join().unwrap();
        assert!(
            !root.join(TRAY_STOP_FILE).exists(),
            "the stop request is cleared once the old helper is gone"
        );
        running.stop().await;
    }

    #[test]
    fn a_stale_stop_file_is_cleared_when_the_daemon_starts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(TRAY_STOP_FILE), b"").unwrap();
        clear_stale_stop(dir.path());
        assert!(!dir.path().join(TRAY_STOP_FILE).exists());
        clear_stale_stop(dir.path());
    }
}
