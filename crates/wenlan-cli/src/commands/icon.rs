// SPDX-License-Identifier: Apache-2.0
//! The menu bar icon from the command line. The daemon runs the icon helper
//! itself (`wenlan-server`'s `icon_supervisor`), so this file only holds what
//! `wenlan start` and `wenlan stop` do around it: the markers and locks in the
//! data root, and the cleanup of the login registration 0.23.x versions made.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use wenlan_core::menubar::{
    self, IconState, APP_LOCK, HELPER_LOCK, ICON_OFF_MARKER, TRAY_STOP_FILE, VISIBLE_LOCK,
};

/// Only the Windows uninstaller runs this (`wenlan icon cleanup <exe>`); it is
/// not part of the visible command line.
#[derive(clap::Subcommand)]
pub enum IconCommand {
    /// Remove this executable's Windows login task without changing icon preference.
    Cleanup { executable: PathBuf },
}

pub(super) fn wait_for_icon_exit(root: &Path, timeout: std::time::Duration) -> Result<()> {
    if !root.join(TRAY_STOP_FILE).exists() && !icon_off(root) {
        return Ok(());
    }
    use fs2::FileExt;
    std::fs::create_dir_all(root)?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(HELPER_LOCK))?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match lock.try_lock_exclusive() {
            Ok(()) => {
                FileExt::unlock(&lock)?;
                return Ok(());
            }
            Err(error) if lock_contended(&error) && std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(100))
            }
            Err(error) => return Err(error).context("wait for the icon to stop"),
        }
    }
}

pub(super) fn clear_tray_stop(root: &Path) -> Result<()> {
    match std::fs::remove_file(root.join(TRAY_STOP_FILE)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Ask a helper an older version left running to quit. The daemon's own
/// helper is stopped by the daemon.
pub(super) fn request_tray_stop(root: &Path) -> Result<()> {
    std::fs::create_dir_all(root)?;
    std::fs::write(root.join(TRAY_STOP_FILE), b"")?;
    Ok(())
}

pub(super) fn icon_off(root: &Path) -> bool {
    root.join(ICON_OFF_MARKER).exists()
}

pub(super) fn set_icon_enabled(root: &Path, enabled: bool) -> Result<()> {
    let marker = root.join(ICON_OFF_MARKER);
    if enabled {
        match std::fs::remove_file(&marker) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).with_context(|| format!("remove {}", marker.display())),
        }
    } else {
        std::fs::create_dir_all(root)?;
        std::fs::write(&marker, b"").with_context(|| format!("write {}", marker.display()))
    }
}

/// Remove the login registration 0.23.x made for the icon (only while it still
/// matches the receipt it wrote). True when one was removed. A registration
/// that cannot be removed is reported, and the caller goes on.
fn clear_old_login_item() -> bool {
    match unregister_icon() {
        Ok(removed) => removed,
        Err(error) => {
            eprintln!(
                "Wenlan could not remove the old {} login item: {error:#}",
                menubar::icon_noun(false)
            );
            false
        }
    }
}

/// Before a start: take down what 0.23.x left behind, its login registration
/// and a helper still running. From here on the daemon runs the icon itself,
/// so a running helper is only asked to quit when the daemon is off or an old
/// registration was just removed; while the daemon answers, the helper on
/// screen is its own and stays. A leftover that cannot be removed is
/// reported, and the start goes on.
pub(super) fn clear_leftover_icon(root: &Path, daemon_up: bool) {
    let removed = clear_old_login_item();
    if !menubar::should_stop_old_icon(daemon_up, removed) {
        return;
    }
    let stopped = request_tray_stop(root)
        .and_then(|()| wait_for_icon_exit(root, std::time::Duration::from_secs(15)));
    if let Err(error) = clear_tray_stop(root).and(stopped) {
        eprintln!(
            "Wenlan could not stop the old {}: {error:#}",
            menubar::icon_noun(false)
        );
    }
}

/// How long `wenlan start` waits for the icon to show.
const ICON_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Poll the icon locks every 100 ms until one says who shows the icon. An
/// icon that is not up by the deadline is still starting, never an error.
fn wait_for_icon_state(root: &Path, timeout: std::time::Duration) -> IconState {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let held = |name| menubar::lock_is_held(root, name).unwrap_or(false);
        if let Some(state) = menubar::icon_state(
            held(APP_LOCK),
            held(VISIBLE_LOCK),
            std::time::Instant::now() >= deadline,
        ) {
            return state;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// The line `wenlan start` ends with about the icon, or none where this
/// computer cannot show one. Call it once the daemon answers.
pub(super) async fn start_line(root: &Path) -> Option<String> {
    let noun = |sentence_start| menubar::icon_noun(sentence_start);
    match menubar::start_icon_plan(
        menubar::has_desktop_session(),
        menubar::autostart_disabled_from_env(),
        menubar::find_helper_executable().is_some(),
    ) {
        menubar::StartIconPlan::Skip => None,
        menubar::StartIconPlan::NoHelper => {
            Some(format!("This copy of Wenlan has no {}.", noun(false)))
        }
        menubar::StartIconPlan::Wait => {
            let root = root.to_path_buf();
            let state = tokio::task::spawn_blocking(move || wait_for_icon_state(&root, ICON_WAIT))
                .await
                .unwrap_or(IconState::Starting);
            Some(match state {
                IconState::Visible => format!("{} is on.", noun(true)),
                IconState::App => format!("The Wenlan app shows the {}.", noun(false)),
                IconState::Starting => format!("{} is starting.", noun(true)),
            })
        }
    }
}

/// What `wenlan status` says about the icon.
pub(super) fn status_line(root: &Path) -> String {
    let held = |name| menubar::lock_is_held(root, name).unwrap_or(false);
    let status = menubar::icon_status(
        held(VISIBLE_LOCK),
        held(APP_LOCK),
        icon_off(root),
        menubar::find_helper_executable().is_some(),
    );
    format!("{}: {}", menubar::icon_noun(true), status.word())
}

/// What `wenlan start --no-menubar` says once the helper's icon is gone. The
/// desktop app keeps its own icon for as long as it is open.
pub(super) fn hidden_line(root: &Path) -> String {
    let app_shows_one = menubar::lock_is_held(root, APP_LOCK).unwrap_or(false);
    hidden_sentence(menubar::icon_noun(true), app_shows_one)
}

/// What `wenlan stop` says about the icon, from what is true once the daemon
/// is down. An icon still on screen gets a moment to go before it is called
/// closing.
pub(super) fn stop_line(root: &Path) -> String {
    let held = |name| menubar::lock_is_held(root, name).unwrap_or(false);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while held(VISIBLE_LOCK) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    stop_sentence(
        menubar::icon_noun(true),
        menubar::stop_icon(
            menubar::has_desktop_session(),
            menubar::find_helper_executable().is_some(),
            held(APP_LOCK),
            held(VISIBLE_LOCK),
        ),
    )
}

fn stop_sentence(noun: &str, state: menubar::StopIcon) -> String {
    match state {
        menubar::StopIcon::Removed => format!("{noun} is off."),
        menubar::StopIcon::Closing => format!("{noun} is closing."),
        menubar::StopIcon::ShownByApp => {
            format!(
                "The Wenlan app still shows its own {} while it is open.",
                noun.to_lowercase()
            )
        }
        menubar::StopIcon::NoDesktopSession => {
            format!("There is no {} in this session.", noun.to_lowercase())
        }
        menubar::StopIcon::NotInstalled => {
            format!("This copy of Wenlan has no {}.", noun.to_lowercase())
        }
    }
}

fn hidden_sentence(noun: &str, app_shows_one: bool) -> String {
    if app_shows_one {
        format!("{noun} is hidden. The Wenlan app still shows its own while it is open.")
    } else {
        format!("{noun} is hidden. `wenlan start` shows it again.")
    }
}

fn icon_receipt(root: &Path) -> PathBuf {
    root.join("tray-registration.sha256")
}

fn lock_contended(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::WouldBlock
        || error.raw_os_error() == fs2::lock_contended_error().raw_os_error()
}

fn verify_icon_registration(receipt: &str, actual: &[u8]) -> Result<()> {
    anyhow::ensure!(
        menubar::legacy_receipt_matches(receipt, actual),
        "icon login registration changed; refusing to remove it"
    );
    Ok(())
}

fn verify_owned_icon(root: &Path, receipt: &str, actual: &[u8]) -> Result<()> {
    if verify_icon_registration(receipt, actual).is_ok() {
        remove_pending_icon_receipt(root)?;
        return Ok(());
    }
    if pending_icon_registration_matches(root, actual) {
        return Ok(());
    }
    anyhow::bail!("icon login registration changed; refusing to modify it")
}

fn pending_icon_registration_matches(root: &Path, actual: &[u8]) -> bool {
    #[cfg(windows)]
    {
        let Ok(pending) = std::fs::read_to_string(root.join("tray-registration.pending")) else {
            return false;
        };
        let Ok((_token, expected_xml)) = serde_json::from_str::<(String, String)>(&pending) else {
            return false;
        };
        return super::service::windows_task::pending_task_matches(actual, &expected_xml);
    }
    #[cfg(not(windows))]
    {
        std::fs::read_to_string(root.join("tray-registration.pending"))
            .ok()
            .and_then(|pending| pending.lines().next().map(str::to_owned))
            .is_some_and(|pending| pending == menubar::registration_digest(actual))
    }
}

#[cfg(not(windows))]
fn icon_registration_file(root: &Path) -> Result<PathBuf> {
    menubar::legacy_login_item_file(
        root,
        &dirs::home_dir().context("home unavailable")?,
        &dirs::config_dir().context("config directory unavailable")?,
    )
    .context("this platform keeps the icon registration in a scheduled task")
}

#[cfg(windows)]
fn icon_task_name(root: &Path) -> String {
    menubar::legacy_task_name(root)
}

#[cfg(windows)]
fn icon_registration_bytes(root: &Path) -> Result<Vec<u8>> {
    Ok(super::service::run_schtasks(
        &["/query", "/tn", &icon_task_name(root), "/xml"],
        "read icon task",
    )?
    .stdout)
}

fn icon_registration_exists(root: &Path) -> Result<bool> {
    #[cfg(windows)]
    {
        let output = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$ErrorActionPreference='Stop'; $s=New-Object -ComObject Schedule.Service; $s.Connect(); try { $s.GetFolder('\\').GetTask($env:WENLAN_TRAY_TASK_NAME) | Out-Null; exit 0 } catch { if ($_.Exception.HResult -eq -2147024894) { exit 2 }; throw }",
            ])
            .env("WENLAN_TRAY_TASK_NAME", icon_task_name(root))
            .output()
            .context("query icon task")?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(2) => Ok(false),
            _ => anyhow::bail!(
                "could not establish whether icon task exists: {}{}",
                String::from_utf8_lossy(&output.stderr),
                String::from_utf8_lossy(&output.stdout)
            ),
        }
    }
    #[cfg(not(windows))]
    {
        Ok(icon_registration_file(root)?.try_exists()?)
    }
}

fn remove_pending_icon_receipt(root: &Path) -> Result<()> {
    match std::fs::remove_file(root.join("tray-registration.pending")) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn recover_pending_icon_receipt(root: &Path) -> Result<()> {
    if icon_receipt(root).exists() || !icon_registration_exists(root)? {
        return Ok(());
    }
    let actual = icon_registration_bytes(root)?;
    anyhow::ensure!(
        pending_icon_registration_matches(root, &actual),
        "icon registration has no ownership receipt; refusing to remove it"
    );
    std::fs::write(
        icon_receipt(root),
        format!(
            "{}\nrecovered pending registration\n",
            menubar::registration_digest(&actual)
        ),
    )?;
    remove_pending_icon_receipt(root)
}

fn clear_stale_icon_receipts(root: &Path) -> Result<()> {
    match std::fs::remove_file(icon_receipt(root)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    remove_pending_icon_receipt(root)
}

#[cfg(not(windows))]
fn icon_registration_bytes(root: &Path) -> Result<Vec<u8>> {
    Ok(std::fs::read(icon_registration_file(root)?)?)
}

/// True when a registration was removed.
fn unregister_icon() -> Result<bool> {
    let root = std::path::absolute(wenlan_core::config::data_root())?;
    recover_pending_icon_receipt(&root)?;
    let receipt_path = icon_receipt(&root);
    let receipt = match std::fs::read_to_string(&receipt_path) {
        Ok(receipt) => receipt,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            anyhow::ensure!(
                !icon_registration_exists(&root)?,
                "icon registration has no ownership receipt; refusing to remove it"
            );
            return Ok(false);
        }
        Err(error) => return Err(error.into()),
    };
    if !icon_registration_exists(&root)? {
        clear_stale_icon_receipts(&root)?;
        return Ok(false);
    }
    let actual =
        icon_registration_bytes(&root).context("read icon login registration before removal")?;
    verify_owned_icon(&root, &receipt, &actual)?;
    #[cfg(target_os = "macos")]
    let launchd_target = {
        let label = menubar::legacy_launchd_label(&root);
        let uid = std::process::Command::new("id")
            .arg("-u")
            .output()
            .context("read current user id before unloading icon helper")?;
        anyhow::ensure!(
            uid.status.success(),
            "id -u failed before unloading icon helper"
        );
        let uid = String::from_utf8_lossy(&uid.stdout).trim().to_owned();
        let target = format!("gui/{uid}/{label}");
        let loaded = std::process::Command::new("launchctl")
            .args(["print", &target])
            .status()
            .context("check whether icon helper is loaded")?
            .success();
        loaded.then_some(target)
    };
    #[cfg(windows)]
    super::service::run_schtasks(
        &["/delete", "/tn", &icon_task_name(&root), "/f"],
        "remove icon task",
    )?;
    #[cfg(not(windows))]
    std::fs::remove_file(icon_registration_file(&root)?)?;
    std::fs::remove_file(receipt_path)?;
    #[cfg(not(windows))]
    match std::fs::remove_file(root.join("tray-registration.pending")) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    #[cfg(target_os = "macos")]
    if let Some(target) = launchd_target {
        // Unload the icon helper by its own per-root label, not the daemon label.
        let status = std::process::Command::new("launchctl")
            .args(["bootout", &target])
            .status()
            .context("unload icon helper after durable registration cleanup")?;
        anyhow::ensure!(status.success(), "launchctl bootout failed for {target}");
    }
    Ok(true)
}

fn cleanup_icon_executable(executable: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let root = std::path::absolute(wenlan_core::config::data_root())?;
        if !icon_registration_exists(&root)? {
            return Ok(());
        }
        let actual = icon_registration_bytes(&root)?;
        if !super::service::windows_task::task_xml_uses_executable(&actual, executable) {
            return Ok(());
        }
        let receipt_path = icon_receipt(&root);
        let receipt = match std::fs::read_to_string(&receipt_path) {
            Ok(receipt) => receipt,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                anyhow::bail!("icon registration has no ownership receipt; refusing to remove it")
            }
            Err(error) => return Err(error.into()),
        };
        verify_owned_icon(&root, &receipt, &actual)?;
        std::fs::write(root.join("tray.stop"), b"")?;
        let wait_result = wait_for_icon_exit(&root, std::time::Duration::from_secs(15));
        let clear_result = clear_tray_stop(&root);
        wait_result?;
        clear_result?;
        super::service::run_schtasks(
            &["/delete", "/tn", &icon_task_name(&root), "/f"],
            "remove icon task for uninstalled executable",
        )?;
        std::fs::remove_file(receipt_path)?;
        remove_pending_icon_receipt(&root)?;
    }
    #[cfg(not(windows))]
    let _ = executable;
    Ok(())
}

pub fn run_icon(command: IconCommand) -> Result<()> {
    match command {
        IconCommand::Cleanup { executable } => cleanup_icon_executable(&executable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    struct EnvRestore(Vec<(&'static str, Option<std::ffi::OsString>)>);

    #[cfg(not(windows))]
    impl Drop for EnvRestore {
        fn drop(&mut self) {
            for (key, value) in self.0.drain(..) {
                if let Some(value) = value {
                    std::env::set_var(key, value);
                } else {
                    std::env::remove_var(key);
                }
            }
        }
    }

    #[cfg(not(windows))]
    fn set_test_env(values: &[(&'static str, &std::ffi::OsStr)]) -> EnvRestore {
        let previous = values
            .iter()
            .map(|(key, _)| (*key, std::env::var_os(key)))
            .collect();
        for (key, value) in values {
            std::env::set_var(key, value);
        }
        EnvRestore(previous)
    }

    /// Stands in for a helper an older version left running: it holds the
    /// helper and visible locks until a marker asks it to go.
    #[cfg(not(windows))]
    #[test]
    fn fake_tray_child_process_entry() {
        if std::env::var_os("WENLAN_TEST_TRAY_CHILD").is_none() {
            return;
        }
        use fs2::FileExt;
        let root = wenlan_core::config::data_root();
        std::fs::create_dir_all(&root).unwrap();
        let helper = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("tray-helper.lock"))
            .unwrap();
        helper.lock_exclusive().unwrap();
        let visible = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("tray-visible.lock"))
            .unwrap();
        visible.lock_exclusive().unwrap();
        while !root.join("icon.off").exists() && !root.join("tray.stop").exists() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// `wenlan start` first takes down what 0.23.x left: its login
    /// registration (checked against the receipt it wrote) and a running
    /// helper. Runs in a child process because it points HOME and the data
    /// root at scratch folders.
    #[cfg(not(windows))]
    #[test]
    fn start_removes_a_leftover_registration_and_stops_a_leftover_helper() {
        if std::env::var_os("WENLAN_ICON_REGISTRATION_TEST_CHILD").is_none() {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "commands::icon::tests::start_removes_a_leftover_registration_and_stops_a_leftover_helper", "--nocapture"])
                .env("WENLAN_ICON_REGISTRATION_TEST_CHILD", "1")
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("new-data-root");
        let home = scratch.path().join("home");
        let config = scratch.path().join("config");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let mut values: Vec<(&'static str, std::ffi::OsString)> =
            vec![("WENLAN_DATA_DIR", root.clone().into_os_string())];
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::fs::PermissionsExt;
            values.push(("HOME", home.clone().into_os_string()));
            // `launchctl print` answers "not loaded" without asking launchd.
            let bin = scratch.path().join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            let launchctl = bin.join("launchctl");
            std::fs::write(&launchctl, "#!/bin/sh\nexit 1\n").unwrap();
            std::fs::set_permissions(&launchctl, std::fs::Permissions::from_mode(0o755)).unwrap();
            let mut path = std::ffi::OsString::from(&bin);
            path.push(":");
            path.push(std::env::var_os("PATH").unwrap_or_default());
            values.push(("PATH", path));
        }
        #[cfg(target_os = "linux")]
        values.push(("XDG_CONFIG_HOME", config.clone().into_os_string()));
        let values: Vec<(&'static str, &std::ffi::OsStr)> = values
            .iter()
            .map(|(key, value)| (*key, value.as_os_str()))
            .collect();
        let _restore = set_test_env(&values);

        std::fs::create_dir_all(&root).unwrap();
        let mut helper = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "commands::icon::tests::fake_tray_child_process_entry",
                "--nocapture",
            ])
            .env("WENLAN_TEST_TRAY_CHILD", "1")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !menubar::lock_is_held(&root, VISIBLE_LOCK).unwrap() {
            assert!(
                std::time::Instant::now() < deadline,
                "the leftover helper never showed its icon"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        // The daemon answers and no old login item is there: the helper on
        // screen is the daemon's own, so nothing asks it to quit.
        clear_leftover_icon(&root, true);
        assert!(menubar::lock_is_held(&root, VISIBLE_LOCK).unwrap());
        assert!(!root.join(TRAY_STOP_FILE).exists());

        // The registration and receipt exactly as 0.23.x left them.
        let registration = icon_registration_file(&root).unwrap();
        std::fs::create_dir_all(registration.parent().unwrap()).unwrap();
        let bytes = b"legacy login item";
        std::fs::write(&registration, bytes).unwrap();
        std::fs::write(
            icon_receipt(&root),
            format!("{}\nlegacy\n", menubar::registration_digest(bytes)),
        )
        .unwrap();

        // Removing it means the helper is an old one, daemon up or not.
        clear_leftover_icon(&root, true);

        assert!(!registration.exists(), "the login registration is removed");
        assert!(!icon_receipt(&root).exists(), "and so is its receipt");
        assert!(!menubar::lock_is_held(&root, VISIBLE_LOCK).unwrap());
        assert!(!menubar::lock_is_held(&root, HELPER_LOCK).unwrap());
        assert!(
            !root.join(TRAY_STOP_FILE).exists(),
            "the stop request is cleared once the helper is gone"
        );
        assert!(helper.wait().unwrap().success());

        // A receipt whose registration is gone is a stale one.
        std::fs::write(icon_receipt(&root), b"stale receipt").unwrap();
        clear_leftover_icon(&root, false);
        assert!(!icon_receipt(&root).exists());
    }

    #[test]
    fn icon_preference_and_stop_are_independent() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        assert!(!icon_off(root));
        set_icon_enabled(root, false).unwrap();
        std::fs::write(root.join("tray.stop"), b"").unwrap();
        wait_for_icon_exit(root, std::time::Duration::from_secs(1)).unwrap();
        clear_tray_stop(root).unwrap();
        assert!(icon_off(root));
        set_icon_enabled(root, true).unwrap();
        assert!(!icon_off(root));
    }

    #[test]
    fn a_stop_request_works_in_a_data_root_that_does_not_exist_yet() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("fresh");
        request_tray_stop(&root).unwrap();
        assert!(root.join("tray.stop").is_file());
    }

    #[test]
    fn the_icon_wait_reports_what_the_locks_say_and_starting_at_the_deadline() {
        use fs2::FileExt;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let short = std::time::Duration::from_millis(150);
        assert_eq!(wait_for_icon_state(root, short), IconState::Starting);

        let hold = |name: &str| {
            let file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(root.join(name))
                .unwrap();
            file.lock_exclusive().unwrap();
            file
        };
        let _visible = hold(VISIBLE_LOCK);
        assert_eq!(wait_for_icon_state(root, short), IconState::Visible);
        let _app = hold(APP_LOCK);
        assert_eq!(wait_for_icon_state(root, short), IconState::App);
    }

    #[test]
    fn hiding_the_icon_says_when_the_app_still_shows_its_own() {
        assert_eq!(
            hidden_sentence("Menu bar icon", false),
            "Menu bar icon is hidden. `wenlan start` shows it again."
        );
        assert_eq!(
            hidden_sentence("Tray icon", true),
            "Tray icon is hidden. The Wenlan app still shows its own while it is open."
        );

        use fs2::FileExt;
        let temp = tempfile::tempdir().unwrap();
        let noun = menubar::icon_noun(true);
        assert_eq!(
            hidden_line(temp.path()),
            format!("{noun} is hidden. `wenlan start` shows it again.")
        );
        let app = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(temp.path().join(APP_LOCK))
            .unwrap();
        app.lock_exclusive().unwrap();
        assert_eq!(
            hidden_line(temp.path()),
            format!("{noun} is hidden. The Wenlan app still shows its own while it is open.")
        );
    }

    #[test]
    fn stopping_says_what_is_true_of_the_icon() {
        use menubar::StopIcon::*;
        let noun = "Menu bar icon";
        assert_eq!(stop_sentence(noun, Removed), "Menu bar icon is off.");
        assert_eq!(stop_sentence(noun, Closing), "Menu bar icon is closing.");
        assert_eq!(
            stop_sentence(noun, ShownByApp),
            "The Wenlan app still shows its own menu bar icon while it is open."
        );
        assert_eq!(
            stop_sentence(noun, NoDesktopSession),
            "There is no menu bar icon in this session."
        );
        assert_eq!(
            stop_sentence(noun, NotInstalled),
            "This copy of Wenlan has no menu bar icon."
        );
    }

    #[test]
    fn icon_registration_receipt_rejects_modified_registration() {
        let receipt = menubar::registration_digest(b"owned registration");
        assert!(verify_icon_registration(&receipt, b"owned registration").is_ok());
        assert!(verify_icon_registration(&receipt, b"modified registration").is_err());
    }

    #[test]
    fn receipt_match_clears_leftover_transition_marker() {
        let root = tempfile::tempdir().unwrap();
        let actual = b"registered bytes";
        let receipt = menubar::registration_digest(actual);
        let pending = root.path().join("tray-registration.pending");
        std::fs::write(&pending, b"leftover marker").unwrap();

        verify_owned_icon(root.path(), &receipt, actual).unwrap();

        assert!(!pending.exists());
    }

    #[test]
    fn missing_icon_registration_clears_only_its_stale_receipts() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(icon_receipt(root.path()), b"stale receipt").unwrap();
        std::fs::write(
            root.path().join("tray-registration.pending"),
            b"partial write",
        )
        .unwrap();
        std::fs::write(root.path().join("unrelated"), b"keep").unwrap();

        clear_stale_icon_receipts(root.path()).unwrap();

        assert!(!icon_receipt(root.path()).exists());
        assert!(!root.path().join("tray-registration.pending").exists());
        assert_eq!(
            std::fs::read(root.path().join("unrelated")).unwrap(),
            b"keep"
        );
    }
}
