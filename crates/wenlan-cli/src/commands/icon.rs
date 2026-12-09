// SPDX-License-Identifier: Apache-2.0
//! Icon helper registration and lifecycle commands.

use anyhow::{Context, Result};
use serde::Serialize;
#[cfg(target_os = "macos")]
use service_manager::ServiceLabel;
use std::path::{Path, PathBuf};

use crate::client::origin_host_from_env;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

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
    struct FakeTrayCleanup(PathBuf);

    #[cfg(not(windows))]
    impl FakeTrayCleanup {
        fn stop(&self) -> Result<()> {
            std::fs::write(self.0.join("tray.stop"), b"")?;
            let wait_result = wait_for_icon_exit(&self.0);
            let clear_result = clear_tray_stop(&self.0);
            wait_result?;
            clear_result
        }
    }

    #[cfg(not(windows))]
    impl Drop for FakeTrayCleanup {
        fn drop(&mut self) {
            let _ = self.stop();
        }
    }

    #[cfg(not(windows))]
    fn set_test_env(values: &[(&'static str, &std::path::Path)]) -> EnvRestore {
        let previous = values
            .iter()
            .map(|(key, _)| (*key, std::env::var_os(key)))
            .collect();
        for (key, value) in values {
            std::env::set_var(key, value);
        }
        EnvRestore(previous)
    }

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
    #[cfg(not(windows))]
    #[test]
    fn icon_on_registers_a_fresh_root_and_recovers_a_stale_receipt() {
        if std::env::var_os("WENLAN_ICON_REGISTRATION_TEST_CHILD").is_none() {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "commands::icon::tests::icon_on_registers_a_fresh_root_and_recovers_a_stale_receipt", "--nocapture"])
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
        let test_binary = std::env::current_exe().unwrap();
        let quote = |value: &std::path::Path| {
            format!("'{}'", value.to_string_lossy().replace('\'', "'\\''"))
        };
        let launcher = scratch.path().join("fake-tray-launcher");
        std::fs::write(
            &launcher,
            format!(
                "#!/bin/sh\nWENLAN_TEST_TRAY_CHILD=1 exec {} --exact commands::icon::tests::fake_tray_child_process_entry --nocapture\n",
                quote(&test_binary)
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut values = vec![
            ("WENLAN_DATA_DIR", root.as_path()),
            ("WENLAN_TEST_TRAY_EXECUTABLE", launcher.as_path()),
            ("WENLAN_HOST", std::path::Path::new("http://127.0.0.1:7878")),
        ];
        #[cfg(target_os = "macos")]
        values.push(("HOME", home.as_path()));
        #[cfg(target_os = "linux")]
        values.push(("XDG_CONFIG_HOME", config.as_path()));
        let _restore = set_test_env(&values);

        let cleanup = FakeTrayCleanup(root.clone());
        run_icon(IconCommand::On).unwrap();
        assert!(root.is_dir(), "fresh data root is created before receipts");
        assert!(icon_receipt(&root).is_file());
        let registration = icon_registration_file(&root).unwrap();
        assert!(registration.is_file());
        assert!(lock_is_held(&root, "tray-visible.lock").unwrap());
        cleanup.stop().unwrap();
        assert!(!lock_is_held(&root, "tray-visible.lock").unwrap());

        std::fs::remove_file(&registration).unwrap();
        assert!(
            icon_receipt(&root).is_file(),
            "reproduction retains the stale receipt"
        );
        run_icon(IconCommand::On).unwrap();
        assert!(
            registration.is_file(),
            "stale receipt is cleared and recreated"
        );
        assert!(icon_receipt(&root).is_file());
        assert!(lock_is_held(&root, "tray-visible.lock").unwrap());
        cleanup.stop().unwrap();
        assert!(!lock_is_held(&root, "tray-visible.lock").unwrap());
    }
    #[test]
    fn tray_endpoint_uses_configured_bind_port_and_loopback_for_wildcard_bind() {
        assert_eq!(
            tray_host_for_bind("0.0.0.0:17917".parse().unwrap()),
            "http://127.0.0.1:17917"
        );
        assert_eq!(
            tray_host_for_bind("[::]:17918".parse().unwrap()),
            "http://[::1]:17918"
        );
    }
    #[test]
    fn icon_preference_and_stop_are_independent() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        assert!(!icon_off(root));
        set_icon_enabled(root, false).unwrap();
        std::fs::write(root.join("tray.stop"), b"").unwrap();
        wait_for_icon_exit(root).unwrap();
        clear_tray_stop(root).unwrap();
        assert!(icon_off(root));
        set_icon_enabled(root, true).unwrap();
        assert!(!icon_off(root));
    }
    #[test]
    fn icon_registration_atomic_write_replaces_content() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("registration");
        std::fs::write(&path, b"old").unwrap();
        atomic_icon_write(&path, b"new").unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"new");
    }
    #[test]
    fn icon_registration_receipt_rejects_modified_registration() {
        let receipt = registration_digest(b"owned registration");
        assert!(verify_icon_registration(&receipt, b"owned registration").is_ok());
        assert!(verify_icon_registration(&receipt, b"modified registration").is_err());
    }
    #[test]
    fn receipt_match_clears_leftover_transition_marker() {
        let root = tempfile::tempdir().unwrap();
        let actual = b"registered bytes";
        let receipt = registration_digest(actual);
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
    #[test]
    fn icon_registration_names_separate_data_roots() {
        assert_ne!(
            icon_registration_name(Path::new("/one")),
            icon_registration_name(Path::new("/two"))
        );
    }
    #[test]
    fn changed_icon_registration_requires_refresh() {
        assert!(!registration_needs_refresh(
            "old-digest\npath-a\n",
            "path-a"
        ));
        assert!(registration_needs_refresh("old-digest\npath-a\n", "path-b"));
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn desktop_exec_serialization_escapes_backslashes_for_both_layers() {
        let bytes = icon_registration_contents(
            Path::new("/tmp/root"),
            Path::new("/tmp/dir\\with\\slashes"),
            "http://127.0.0.1:7878",
        )
        .unwrap();
        let content = String::from_utf8(bytes).unwrap();
        assert!(content.contains("Exec=\"/tmp/dir\\\\\\\\with\\\\\\\\slashes\" --data-dir"));
    }
    #[cfg(unix)]
    #[test]
    fn icon_helper_starts_outside_the_terminal_process_group() {
        let mut command = std::process::Command::new("sleep");
        command.arg("5");
        super::detach_from_terminal(&mut command);
        let mut child = command.spawn().unwrap();
        let pgid = |pid: u32| {
            let out = std::process::Command::new("ps")
                .args(["-o", "pgid=", "-p", &pid.to_string()])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let own = pgid(std::process::id());
        let helper = pgid(child.id());
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(helper, child.id().to_string());
        assert_ne!(helper, own);
    }

    #[test]
    fn readiness_prioritizes_visible_owner_before_child_exit() {
        assert_eq!(icon_readiness(true, false, true), IconReadiness::App);
        assert_eq!(icon_readiness(false, true, true), IconReadiness::Visible);
        assert_eq!(icon_readiness(false, false, true), IconReadiness::Exited);
        assert_eq!(icon_readiness(false, false, false), IconReadiness::Waiting);
    }
}
#[derive(clap::Subcommand)]
pub enum IconCommand {
    /// Choose where links from the icon open: the app, web, or the automatic default.
    OpenIn {
        /// Omit to show the current destination.
        #[arg(value_enum)]
        target: Option<OpenInTarget>,
    },
    /// Show the icon.
    On,
    /// Hide the icon.
    Off,
    /// Show whether the icon is enabled.
    Status,
    /// Remove this executable's Windows login task without changing icon preference.
    Cleanup { executable: PathBuf },
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenInTarget {
    App,
    Web,
    Auto,
}

/// Read or update where links opened from Wenlan's icon go.
pub async fn run_open_in(
    client: &crate::client::WenlanClient,
    target: Option<OpenInTarget>,
    format: crate::output::ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    use crate::client::{IconOpenInConfig, IconOpenInPreference, IconOpenInSelection};

    let config: IconOpenInConfig = match target {
        Some(target) => {
            let selection = match target {
                OpenInTarget::App => IconOpenInSelection::App,
                OpenInTarget::Web => IconOpenInSelection::Web,
                OpenInTarget::Auto => IconOpenInSelection::Auto,
            };
            client.set_icon_open_in(selection).await?
        }
        None => client.icon_open_in().await?,
    };
    let value = match config.open_in {
        Some(IconOpenInPreference::App) => OpenInTarget::App,
        Some(IconOpenInPreference::Web) => OpenInTarget::Web,
        None => OpenInTarget::Auto,
    };
    if quiet {
        return Ok(());
    }
    match format {
        crate::output::ResolvedFormat::Json => {
            crate::output::print_json(&OpenInOutput { open_in: value })
        }
        crate::output::ResolvedFormat::Table => {
            println!("Open in: {}", value.label());
            Ok(())
        }
    }
}

#[derive(Serialize)]
struct OpenInOutput {
    open_in: OpenInTarget,
}

impl OpenInTarget {
    fn label(self) -> &'static str {
        match self {
            Self::App => "App",
            Self::Web => "Web",
            Self::Auto => "Automatic (the app when installed, otherwise the web)",
        }
    }
}

pub(super) fn wait_for_icon_exit(root: &Path) -> Result<()> {
    if !root.join("tray.stop").exists() && !icon_off(root) {
        return Ok(());
    }
    use fs2::FileExt;
    std::fs::create_dir_all(root)?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("tray-helper.lock"))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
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
    match std::fs::remove_file(root.join("tray.stop")) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn request_tray_stop(root: &Path) -> Result<()> {
    std::fs::write(root.join("tray.stop"), b"")?;
    Ok(())
}

pub(super) fn icon_off(root: &Path) -> bool {
    root.join("icon.off").exists()
}

fn set_icon_enabled(root: &Path, enabled: bool) -> Result<()> {
    let marker = root.join("icon.off");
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

pub(super) fn find_icon_executable() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("WENLAN_TEST_TRAY_EXECUTABLE") {
        return Ok(PathBuf::from(path));
    }
    let name = if cfg!(windows) {
        "wenlan-tray.exe"
    } else {
        "wenlan-tray"
    };
    let sibling = std::env::current_exe()?.with_file_name(name);
    if sibling.is_file() {
        return Ok(sibling);
    }
    if let Some(home) = dirs::home_dir() {
        let installed = home.join(".wenlan/bin").join(name);
        if installed.is_file() {
            return Ok(installed);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "icon helper not found next to wenlan or in ~/.wenlan/bin",
    )
    .into())
}

// A root-specific name prevents separate Wenlan stores from replacing each
// other's login registration. Existing registrations are never overwritten.
fn icon_registration_name(root: &Path) -> String {
    use sha2::{Digest, Sha256};
    format!(
        "wenlan-tray-{:x}",
        Sha256::digest(root.to_string_lossy().as_bytes())
    )
}

fn icon_receipt(root: &Path) -> PathBuf {
    root.join("tray-registration.sha256")
}

fn registration_digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

fn registration_needs_refresh(receipt: &str, desired: &str) -> bool {
    receipt.lines().nth(1) != Some(desired)
}

#[cfg(target_os = "linux")]
fn desktop_exec_arg(value: &str) -> String {
    let shell_quoted = format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('`', "\\`")
            .replace('$', "\\$")
            .replace('%', "%%")
    );
    // Desktop Entry parsing adds another string-escape layer before Exec
    // parsing. Escape the command-line string for that outer layer as well.
    shell_quoted.replace('\\', "\\\\")
}

fn lock_contended(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::WouldBlock
        || error.raw_os_error() == fs2::lock_contended_error().raw_os_error()
}

fn verify_icon_registration(receipt: &str, actual: &[u8]) -> Result<()> {
    anyhow::ensure!(
        receipt.lines().next() == Some(registration_digest(actual).as_str()),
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
            .is_some_and(|pending| pending == registration_digest(actual))
    }
}

#[cfg(target_os = "macos")]
fn icon_registration_file(root: &Path) -> Result<PathBuf> {
    let label: ServiceLabel = format!("com.wenlan.{}", icon_registration_name(root)).parse()?;
    Ok(dirs::home_dir()
        .context("home unavailable")?
        .join("Library/LaunchAgents")
        .join(format!("{label}.plist")))
}

#[cfg(target_os = "linux")]
fn icon_registration_file(root: &Path) -> Result<PathBuf> {
    Ok(dirs::config_dir()
        .context("config directory unavailable")?
        .join("autostart")
        .join(format!("{}.desktop", icon_registration_name(root))))
}

#[cfg(windows)]
fn icon_task_name(root: &Path) -> String {
    format!(
        "WenlanTray-{}",
        icon_registration_name(root).trim_start_matches("wenlan-tray-")
    )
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
            registration_digest(&actual)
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

pub(super) fn tray_host_from_env() -> Result<String> {
    if std::env::var_os("WENLAN_HOST").is_some() {
        return Ok(origin_host_from_env());
    }
    Ok(tray_host_for_bind(super::service::configured_bind_addr()?))
}

fn tray_host_for_bind(mut address: std::net::SocketAddr) -> String {
    if address.ip().is_unspecified() {
        address.set_ip(if address.is_ipv4() {
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        } else {
            std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
        });
    }
    format!("http://{address}")
}

#[cfg(not(windows))]
fn icon_registration_bytes(root: &Path) -> Result<Vec<u8>> {
    Ok(std::fs::read(icon_registration_file(root)?)?)
}

pub(super) fn unregister_icon() -> Result<()> {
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
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    if !icon_registration_exists(&root)? {
        clear_stale_icon_receipts(&root)?;
        return Ok(());
    }
    let actual =
        icon_registration_bytes(&root).context("read icon login registration before removal")?;
    verify_owned_icon(&root, &receipt, &actual)?;
    #[cfg(target_os = "macos")]
    let launchd_target = {
        let label = format!("com.wenlan.{}", icon_registration_name(&root));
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
    Ok(())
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
        let wait_result = wait_for_icon_exit(&root);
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

#[cfg(not(windows))]
fn icon_registration_contents(root: &Path, executable: &Path, host: &str) -> Result<Vec<u8>> {
    #[cfg(target_os = "macos")]
    {
        let mut environment = plist::Dictionary::new();
        environment.insert(
            "WENLAN_DATA_DIR".into(),
            plist::Value::String(root.to_string_lossy().into_owned()),
        );
        environment.insert("WENLAN_HOST".into(), plist::Value::String(host.into()));
        let mut job = plist::Dictionary::new();
        job.insert(
            "Label".into(),
            plist::Value::String(format!("com.wenlan.{}", icon_registration_name(root))),
        );
        job.insert(
            "ProgramArguments".into(),
            plist::Value::Array(vec![plist::Value::String(
                executable.to_string_lossy().into_owned(),
            )]),
        );
        job.insert(
            "EnvironmentVariables".into(),
            plist::Value::Dictionary(environment),
        );
        job.insert("RunAtLoad".into(), plist::Value::Boolean(true));
        let mut output = Vec::new();
        plist::Value::Dictionary(job).to_writer_xml(&mut output)?;
        Ok(output)
    }
    #[cfg(target_os = "linux")]
    {
        Ok(format!(
            "[Desktop Entry]\nType=Application\nName=Wenlan\nExec={} --data-dir {} --host {}\n",
            desktop_exec_arg(&executable.to_string_lossy()),
            desktop_exec_arg(&root.to_string_lossy()),
            desktop_exec_arg(host)
        )
        .into_bytes())
    }
}

fn atomic_icon_write(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().context("missing parent directory")?)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn refresh_icon_registration(
    root: &Path,
    executable: &Path,
    host: &str,
    desired: &str,
    previous_receipt: &str,
) -> Result<()> {
    let old = icon_registration_bytes(root)?;
    verify_owned_icon(root, previous_receipt, &old)?;
    #[cfg(not(windows))]
    {
        let new = icon_registration_contents(root, executable, host)?;
        // A pending receipt lets the next run recognize either version if the
        // process ends between the two atomic renames.
        let pending = root.join("tray-registration.pending");
        atomic_icon_write(&pending, registration_digest(&new).as_bytes())?;
        atomic_icon_write(&icon_registration_file(root)?, &new)?;
        atomic_icon_write(
            &icon_receipt(root),
            format!("{}\n{}\n", registration_digest(&new), desired).as_bytes(),
        )?;
        std::fs::remove_file(pending)?;
    }
    #[cfg(windows)]
    {
        let token = uuid::Uuid::new_v4().to_string();
        let program = executable.to_str().context("icon path is not Unicode")?;
        let expected_root = root.to_str().context("data path is not Unicode")?;
        let xml = super::service::windows_task::tray_task_xml_with_token(
            program,
            expected_root,
            &host,
            &token,
        );
        atomic_icon_write(
            &root.join("tray-registration.pending"),
            serde_json::to_string(&(token.as_str(), xml.as_str()))?.as_bytes(),
        )?;
        let definition = super::service::windows_task::write_task_definition(&xml)?;
        let path = definition
            .to_str()
            .context("task definition path is not Unicode")?;
        let validation = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference='Stop'; $s=New-Object -ComObject Schedule.Service; $s.Connect(); $t=$s.NewTask(0); $t.XmlText=[IO.File]::ReadAllText($env:WENLAN_TRAY_TASK_DEFINITION)"])
            .env("WENLAN_TRAY_TASK_DEFINITION", path)
            .status()?;
        anyhow::ensure!(
            validation.success(),
            "icon task definition failed validation: {validation}"
        );
        super::service::run_schtasks(
            &["/create", "/tn", &icon_task_name(root), "/xml", path, "/f"],
            "update icon task",
        )?;
        let actual = icon_registration_bytes(root)?;
        atomic_icon_write(
            &icon_receipt(root),
            format!("{}\n{}\n", registration_digest(&actual), desired).as_bytes(),
        )?;
        remove_pending_icon_receipt(root)?;
        remove_pending_icon_receipt(root)?;
    }
    Ok(())
}

pub(super) fn register_icon(host: &str) -> Result<()> {
    let root = std::path::absolute(wenlan_core::config::data_root())?;
    std::fs::create_dir_all(&root)?;
    let executable = find_icon_executable()?;
    anyhow::ensure!(
        executable.is_file(),
        "icon helper not found at {}",
        executable.display()
    );
    #[cfg(any(windows, target_os = "linux"))]
    let name = icon_registration_name(&root);
    let desired = registration_digest(
        serde_json::to_string(&(executable.to_string_lossy(), root.to_string_lossy(), host))?
            .as_bytes(),
    );
    if icon_receipt(&root).exists() && !icon_registration_exists(&root)? {
        clear_stale_icon_receipts(&root)?;
    }
    if icon_receipt(&root).exists() {
        let receipt = std::fs::read_to_string(icon_receipt(&root))?;
        verify_owned_icon(&root, &receipt, &icon_registration_bytes(&root)?)?;
        if registration_needs_refresh(&receipt, &desired) {
            refresh_icon_registration(&root, &executable, host, &desired, &receipt)?;
        }
        return Ok(());
    }
    if icon_registration_exists(&root)? {
        let actual = icon_registration_bytes(&root)?;
        if pending_icon_registration_matches(&root, &actual) {
            std::fs::write(
                icon_receipt(&root),
                format!("{}\n{}\n", registration_digest(&actual), desired),
            )?;
            remove_pending_icon_receipt(&root)?;
            return Ok(());
        }
        anyhow::bail!("icon registration has no ownership receipt; refusing to replace it");
    }
    remove_pending_icon_receipt(&root)?;
    #[cfg(windows)]
    {
        let task = format!("WenlanTray-{}", name.trim_start_matches("wenlan-tray-"));
        let token = uuid::Uuid::new_v4().to_string();
        let program = executable.to_str().context("icon path is not Unicode")?;
        let expected_root = root.to_str().context("data path is not Unicode")?;
        std::fs::create_dir_all(&root)?;
        let xml = super::service::windows_task::tray_task_xml_with_token(
            program,
            expected_root,
            &host,
            &token,
        );
        atomic_icon_write(
            &root.join("tray-registration.pending"),
            serde_json::to_string(&(token.as_str(), xml.as_str()))?.as_bytes(),
        )?;
        let definition = super::service::windows_task::write_task_definition(&xml)?;
        super::service::run_schtasks(
            &[
                "/create",
                "/tn",
                &task,
                "/xml",
                definition
                    .to_str()
                    .context("task definition path is not Unicode")?,
            ],
            "create icon task",
        )?;
    }
    #[cfg(target_os = "macos")]
    {
        let path = icon_registration_file(&root)?;
        std::fs::create_dir_all(path.parent().context("missing LaunchAgents directory")?)?;
        let bytes = icon_registration_contents(&root, &executable, host)?;
        atomic_icon_write(
            &root.join("tray-registration.pending"),
            format!("{}\n{}\n", registration_digest(&bytes), desired).as_bytes(),
        )?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        use std::io::Write;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    #[cfg(target_os = "linux")]
    {
        let dir = dirs::config_dir()
            .context("config directory unavailable")?
            .join("autostart");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{name}.desktop"));
        {
            use std::io::Write;
            let content = icon_registration_contents(&root, &executable, host)?;
            atomic_icon_write(
                &root.join("tray-registration.pending"),
                format!("{}\n{}\n", registration_digest(&content), desired).as_bytes(),
            )?;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?;
            file.write_all(&content)?;
            file.sync_all()?;
        }
    }
    std::fs::create_dir_all(&root)?;
    std::fs::write(
        icon_receipt(&root),
        format!(
            "{}\n{}\n",
            registration_digest(&icon_registration_bytes(&root)?),
            desired
        ),
    )?;
    remove_pending_icon_receipt(&root)?;
    Ok(())
}

pub(super) fn start_icon(root: &Path, host: &str) -> Result<std::process::Child> {
    let executable = find_icon_executable()?;
    let root = std::path::absolute(root)?;
    let mut command = std::process::Command::new(&executable);
    command
        .arg("--data-dir")
        .arg(&root)
        .arg("--host")
        .arg(host)
        .env("WENLAN_DATA_DIR", &root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    detach_from_terminal(&mut command);
    command
        .spawn()
        .with_context(|| format!("start {}", executable.display()))
}

/// The icon outlives the terminal that turned it on: closing that window
/// hangs up its process groups, so the helper starts in a group of its own.
fn detach_from_terminal(command: &mut std::process::Command) {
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
}

#[derive(Debug, PartialEq, Eq)]
enum IconReadiness {
    App,
    Visible,
    Exited,
    Waiting,
}

fn icon_readiness(app: bool, visible: bool, exited: bool) -> IconReadiness {
    if app {
        IconReadiness::App
    } else if visible {
        IconReadiness::Visible
    } else if exited {
        IconReadiness::Exited
    } else {
        IconReadiness::Waiting
    }
}

fn lock_is_held(root: &Path, name: &str) -> Result<bool> {
    use fs2::FileExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(name))?;
    match file.try_lock_exclusive() {
        Ok(()) => {
            FileExt::unlock(&file)?;
            Ok(false)
        }
        Err(error) if lock_contended(&error) => Ok(true),
        Err(error) => Err(error.into()),
    }
}

pub fn run_icon(command: IconCommand) -> Result<()> {
    let root = wenlan_core::config::data_root();
    match command {
        IconCommand::OpenIn { .. } => {
            anyhow::bail!("open-in requires the daemon-backed icon preference command")
        }
        IconCommand::On => {
            let host = tray_host_from_env()?;
            register_icon(&host)?;
            std::fs::write(root.join("tray.stop"), b"")?;
            wait_for_icon_exit(&root)?;
            set_icon_enabled(&root, true)?;
            clear_tray_stop(&root)?;
            let mut child = start_icon(&root, &host)?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                let status = child.try_wait()?;
                match icon_readiness(
                    lock_is_held(&root, "tray-app.lock")?,
                    lock_is_held(&root, "tray-visible.lock")?,
                    status.is_some(),
                ) {
                    IconReadiness::App => {
                        println!("the app shows the icon");
                        break;
                    }
                    IconReadiness::Visible => {
                        println!("icon is showing");
                        break;
                    }
                    IconReadiness::Exited => {
                        anyhow::bail!("the icon could not start: {}", status.unwrap())
                    }
                    IconReadiness::Waiting if std::time::Instant::now() >= deadline => {
                        anyhow::bail!("the icon could not start: timed out after 5 seconds")
                    }
                    IconReadiness::Waiting => {
                        std::thread::sleep(std::time::Duration::from_millis(100))
                    }
                }
            }
        }
        IconCommand::Off => {
            set_icon_enabled(&root, false)?;
            wait_for_icon_exit(&root)?;
            unregister_icon()?;
            println!("Icon disabled.");
        }
        IconCommand::Status => println!("Icon: {}", if icon_off(&root) { "off" } else { "on" }),
        IconCommand::Cleanup { executable } => cleanup_icon_executable(&executable)?,
    }
    Ok(())
}
