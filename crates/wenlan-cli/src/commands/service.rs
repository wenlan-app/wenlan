// SPDX-License-Identifier: Apache-2.0
//! Cross-platform service registration for the Wenlan daemon.
//!
//! - macOS: launchd LaunchAgent via the `service-manager` crate.
//! - Linux: systemd --user unit via the `service-manager` crate.
//! - Windows: per-user ONLOGON Task Scheduler entry via `schtasks.exe`.
//!   We bypass `service-manager`'s `ScServiceManager` because wenlan-server
//!   is a plain console app and does not implement the Windows Service
//!   Control Protocol (`sc start` would time out at 30s with error 1053).

use anyhow::{Context, Result};
use service_manager::ServiceLabel;
#[cfg(not(target_os = "macos"))]
use service_manager::{ServiceInstallCtx, ServiceLevel, ServiceManager, ServiceStartCtx};
use std::path::{Path, PathBuf};

#[cfg(windows)]
#[path = "windows_task.rs"]
pub(super) mod windows_task;

#[path = "service_binding.rs"]
mod service_binding;
#[cfg(target_os = "linux")]
use service_binding::NothingChanged;
use service_binding::OwnershipRefusal;

use super::icon;
use crate::client::origin_host_from_env;
use crate::client::recovery::{is_local_daemon_url, poll_health};

pub const SERVICE_LABEL: &str = "com.wenlan.server";
const DEFAULT_LOCAL_BIND_ADDR: &str = "127.0.0.1:7878";
const SHUTDOWN_PROBE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);
const SHUTDOWN_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(250);
const SHUTDOWN_STABILITY_WINDOW: std::time::Duration = std::time::Duration::from_secs(1);
const SHUTDOWN_VERIFY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);
const DAEMON_PROCESS_ID_HEADER: &str = "x-wenlan-process-id";
const AUTOSTART_OFF_MARKER: &str = "autostart.off";
// Windows loopback refusal can take over two seconds to reach WSAECONNREFUSED.
// A shorter deadline hides measured absence behind an inconclusive timeout.
const OWNERSHIP_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// How long `background on` waits for `/api/health` before reporting.
const FIRST_HEALTH_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Clone, Copy, Debug)]
struct DaemonProcessIdentity {
    pid: sysinfo::Pid,
    started_at: Option<u64>,
}

impl DaemonProcessIdentity {
    fn capture(raw_pid: u32) -> Self {
        let pid = sysinfo::Pid::from_u32(raw_pid);
        let mut system = sysinfo::System::new();
        system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        Self {
            pid,
            started_at: system.process(pid).map(sysinfo::Process::start_time),
        }
    }

    fn is_running(self, system: &mut sysinfo::System) -> bool {
        system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[self.pid]), true);
        match (self.started_at, system.process(self.pid)) {
            (Some(started_at), Some(process)) => process.start_time() == started_at,
            // The process had already exited by the time the CLI captured its
            // identity. Do not let PID reuse turn that completed exit back
            // into a live match.
            (None, _) | (_, None) => false,
        }
    }
}

enum DaemonShutdownRequest {
    NotRunning,
    Requested(Option<DaemonProcessIdentity>),
}

/// Windows Task Scheduler does not love dots in task names. The macOS launchd
/// and systemd-user paths still use the canonical reverse-DNS `SERVICE_LABEL`.
#[cfg(target_os = "windows")]
pub const WINDOWS_TASK_NAME: &str = "WenlanServer";

#[cfg(windows)]
fn windows_task_name() -> String {
    let root = explicit_data_root();
    if root.as_deref().is_some_and(|root| {
        dirs::data_local_dir()
            .is_some_and(|base| windows_task::same_root(root, &base.join("wenlan")))
    }) {
        return WINDOWS_TASK_NAME.into();
    }
    windows_task::task_name(root.as_deref())
}

#[derive(clap::Subcommand)]
pub enum BackgroundCommand {
    /// Start Wenlan now and keep it running in the background after login.
    On,
    /// Stop Wenlan now while keeping its background registration.
    Off,
}

pub async fn run_background(command: BackgroundCommand, quiet: bool) -> Result<()> {
    match command {
        BackgroundCommand::On => start(false, quiet).await,
        BackgroundCommand::Off => stop().await,
    }
}

/// What a start found once it had waited for the daemon.
pub(crate) enum Started {
    /// The daemon answered at this address.
    Running { base_url: String },
    /// Registered and started; a routable `WENLAN_BIND_ADDR` has no local
    /// address to check.
    Registered,
    /// No answer yet, and no failure either. Carries the hint to read.
    Pending { note: String },
}

/// `wenlan start`: keep Wenlan running, and show the menu bar icon unless
/// `--no-menubar` hides it until the next plain start.
pub async fn start(no_menubar: bool, quiet: bool) -> Result<()> {
    let root = wenlan_core::config::data_root();
    // The choice is saved first so the icon the daemon starts follows it.
    // A start refused before it touched the service changes nothing, so the
    // earlier choice is put back; after a later failure the daemon may
    // already have read it, so it stays.
    let was_enabled = !icon::icon_off(&root);
    // One that cannot be saved does not keep Wenlan off.
    if let Err(error) = icon::set_icon_enabled(&root, !no_menubar) {
        if no_menubar {
            return Err(error);
        }
        eprintln!(
            "Could not bring the {} back: {}",
            wenlan_core::menubar::icon_noun(false),
            crate::client::recovery::display_error(&error)
        );
    }
    let started = match start_background().await {
        Ok(started) => started,
        Err(error) => {
            #[cfg(target_os = "linux")]
            let untouched = error.is::<OwnershipRefusal>() || error.is::<NothingChanged>();
            #[cfg(not(target_os = "linux"))]
            let untouched = error.is::<OwnershipRefusal>();
            if untouched {
                if let Err(restore) = icon::set_icon_enabled(&root, was_enabled) {
                    eprintln!("Could not put the menu bar icon choice back: {restore:#}");
                }
            }
            return Err(error);
        }
    };
    if quiet && !no_menubar && matches!(started, Started::Running { .. } | Started::Registered) {
        return Ok(());
    }
    match &started {
        Started::Running { base_url } => println!("Wenlan is running at {base_url}"),
        Started::Registered => println!("Wenlan was started."),
        Started::Pending { note } => {
            println!("Wenlan is still starting.");
            println!("{note}");
        }
    }
    if no_menubar {
        // The icon helper quits by itself once `icon.off` is there; the start
        // above is not undone because it was slow to go.
        match icon::wait_for_icon_exit(&root, std::time::Duration::from_secs(10)) {
            Ok(()) => println!("{}", icon::hidden_line(&root)),
            Err(error) => eprintln!(
                "Wenlan could not confirm the {} closed: {error:#}",
                wenlan_core::menubar::icon_noun(false)
            ),
        }
    } else if matches!(started, Started::Running { .. }) {
        if let Some(line) = icon::start_line(&root).await {
            println!("{line}");
        }
    }
    Ok(())
}

/// The start every caller shares (`start`, `background on`, `open`), which
/// only report. The daemon runs the icon itself, so beyond the daemon this
/// only takes down what older versions left behind. A registered daemon that
/// already answers for this data root is left as it is: nothing is restarted,
/// and the icon the daemon shows is not touched.
pub(crate) async fn start_background() -> Result<Started> {
    let started = start_or_find_running().await;
    if matches!(started, Err(_) | Ok(Started::Pending { .. }))
        && wenlan_core::disk::is_full(&wenlan_core::config::data_root())
    {
        anyhow::bail!(
            "This computer's disk is full, so Wenlan could not start. Free some space, then run `wenlan start`."
        );
    }
    let root = wenlan_core::config::data_root();
    if matches!(started, Err(_) | Ok(Started::Pending { .. }))
        && wenlan_core::pages_folder::library_refuses(&root)
    {
        anyhow::bail!(wenlan_core::pages_folder::locked_line(&root));
    }
    started
}

async fn start_or_find_running() -> Result<Started> {
    #[cfg(target_os = "linux")]
    if no_service_manager()? {
        return start_for_this_session().await;
    }
    let answering = if is_installed() {
        answering_daemon().await?
    } else {
        None
    };
    icon::clear_leftover_icon(&wenlan_core::config::data_root(), answering.is_some());
    if let Some(base_url) = answering {
        remove_autostart_off_marker()?;
        return Ok(Started::Running { base_url });
    }
    // `stop` leaves the macOS job loaded and not running, and `install` refuses
    // to replace a loaded job. That registration is started as it is.
    #[cfg(target_os = "macos")]
    if is_installed() && loaded_launchd_job()?.is_some() {
        return start_loaded_job().await;
    }
    install().await
}

/// A Linux system with no systemd user session (a container, WSL without
/// systemd, some SSH logins) cannot keep a background service, and asking it
/// to leaves a half-registered unit behind. `npx wenlan setup` probes the
/// same way (`hasUserServiceManager` in `npm/run.js`).
#[cfg(target_os = "linux")]
fn has_user_service_manager() -> bool {
    std::process::Command::new("systemctl")
        .args(["--user", "show-environment"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Whether nobody here can keep a background service. When the person's own
/// systemd does run but this command cannot reach it (cron, some SSH logins),
/// a Wenlan installed as its service is refused: an ordinary process beside it
/// would leave the service stopped.
#[cfg(target_os = "linux")]
pub(crate) fn no_service_manager() -> Result<bool> {
    use std::os::unix::fs::MetadataExt as _;

    if has_user_service_manager() {
        return Ok(false);
    }
    let own_systemd = std::fs::metadata("/proc/self")
        .is_ok_and(|me| Path::new(&format!("/run/user/{}/systemd", me.uid())).is_dir());
    if is_installed() && own_systemd {
        return Err(NothingChanged(
            "Wenlan runs as a background service here, and this terminal cannot reach it (no systemd user session). Run this command again from a terminal where you are logged in as yourself.".into(),
        )
        .into());
    }
    Ok(true)
}

/// Start the daemon as an ordinary process that outlives this command, the
/// way `npx wenlan setup` does on such a system.
#[cfg(target_os = "linux")]
async fn start_for_this_session() -> Result<Started> {
    use std::os::unix::process::CommandExt as _;

    if let Some(base_url) = answering_daemon().await? {
        remove_autostart_off_marker()?;
        return Ok(Started::Running { base_url });
    }
    let bind = configured_bind_addr()?;
    // A first start can take minutes before it answers. Starting another one
    // meanwhile would only fail on the same address.
    if std::net::TcpStream::connect_timeout(&bind, std::time::Duration::from_secs(1)).is_ok() {
        return Err(NothingChanged(format!(
            "Something already uses {bind} and does not answer as Wenlan. If you just started Wenlan, it may still be getting ready: check `wenlan status` in a minute. Otherwise another program uses that address: stop it, then run `wenlan start` again."
        ))
        .into());
    }
    let program = current_server_path()?;
    let root = std::path::absolute(wenlan_core::config::data_root())?;
    let logs = root.join("logs");
    std::fs::create_dir_all(&logs)
        .with_context(|| format!("create the daemon log directory {}", logs.display()))?;
    let log_path = logs.join("wenlan-server.out.log");
    let log = std::fs::File::create(&log_path)
        .with_context(|| format!("create {}", log_path.display()))?;
    let log_marks = DaemonLogMarks::capture();
    let mut daemon = std::process::Command::new(&program)
        .env("RUST_LOG", "info")
        .env("WENLAN_DATA_DIR", &root)
        .env("WENLAN_BIND_ADDR", bind.to_string())
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        // Its own group, so Ctrl-C in this terminal does not reach it.
        .process_group(0)
        .spawn()
        .with_context(|| format!("start {}", program.display()))?;
    remove_autostart_off_marker()?;
    let exited = async {
        loop {
            if let Some(status) = daemon.try_wait()? {
                return anyhow::Ok(status);
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    };
    let started = tokio::select! {
        started = wait_for_first_health(SERVICE_LABEL, &log_marks) => started?,
        status = exited => {
            let status = status?;
            let log = std::fs::read_to_string(&log_path).unwrap_or_default();
            anyhow::bail!(
                "Wenlan stopped right after it started. {}. All its output is in {}.",
                last_words(&log).unwrap_or(&format!("It ended with {status}")),
                log_path.display()
            )
        }
    };
    eprintln!(
        "This system cannot keep Wenlan running in the background (no systemd user session). After this computer restarts, run `wenlan start` again."
    );
    Ok(match started {
        Started::Pending { .. } => Started::Pending {
            note: format!(
                "It has not answered yet; a first start downloads the 210 MB embedding model. Check `wenlan status` in a minute. Its output is in {}.",
                log_path.display()
            ),
        },
        started => started,
    })
}

/// Why the daemon ended, as it said last: `Error: <why>`.
#[cfg(any(target_os = "linux", test))]
fn last_words(log: &str) -> Option<&str> {
    log.lines()
        .rev()
        .find_map(|line| line.strip_prefix("Error: "))
        .map(|why| why.trim_end_matches('.'))
}

/// Whether this computer has a background service that can be asked about.
/// With no systemd user session a unit file left on disk registers nothing.
pub(crate) fn registered() -> bool {
    #[cfg(target_os = "linux")]
    if !has_user_service_manager() {
        return false;
    }
    is_installed()
}

/// The address of the daemon this machine's service runs, when it answers
/// for this data root. One that does not say which root it serves is not
/// taken for this one; one that answers for another root is refused here, the
/// same refusal installing would give. No answer at all is not an error.
async fn answering_daemon() -> Result<Option<String>> {
    let Ok(base_url) = local_daemon_base_url() else {
        return Ok(None);
    };
    let Ok(client) = lifecycle_http_client(std::time::Duration::from_secs(2)) else {
        return Ok(None);
    };
    match daemon_data_root_identity(&client, &base_url, &wenlan_core::config::data_root()).await {
        Ok(Some(_)) => Ok(Some(base_url.trim_end_matches('/').to_owned())),
        Ok(None) => Ok(None),
        Err(error) if error.downcast_ref::<OwnershipRefusal>().is_some() => Err(error),
        Err(_) => Ok(None),
    }
}

/// Start a registered macOS job that is loaded but not running, the way
/// `restart` does: never replaced, never forced.
#[cfg(target_os = "macos")]
async fn start_loaded_job() -> Result<Started> {
    verify_registered_root()?;
    wait_for_registered_stopped().await?;
    let log_marks = DaemonLogMarks::capture();
    start_registered(true)?;
    wait_for_first_health(SERVICE_LABEL, &log_marks).await
}

/// Whether `base_url` is the address of the daemon this machine's service
/// starts, as opposed to another daemon `WENLAN_HOST` points at.
pub(crate) fn is_service_url(base_url: &str) -> bool {
    local_daemon_base_url().is_ok_and(|service| same_origin(&service, base_url))
}

/// Same scheme and port, and the same host or two names for this computer
/// (`localhost` and `127.0.0.1` reach one service).
fn same_origin(a: &str, b: &str) -> bool {
    let (Ok(a), Ok(b)) = (reqwest::Url::parse(a), reqwest::Url::parse(b)) else {
        return false;
    };
    a.scheme() == b.scheme()
        && a.port_or_known_default() == b.port_or_known_default()
        && (a.host_str() == b.host_str()
            || (is_local_daemon_url(a.as_str()) && is_local_daemon_url(b.as_str())))
}

fn label() -> Result<ServiceLabel> {
    SERVICE_LABEL.parse().context("invalid service label")
}

#[cfg(target_os = "windows")]
pub(super) fn run_schtasks(args: &[&str], action: &str) -> Result<std::process::Output> {
    let output = std::process::Command::new("schtasks.exe")
        .args(args)
        .output()
        .with_context(|| format!("spawn schtasks.exe ({action})"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        anyhow::bail!(
            "schtasks.exe {} failed (exit {}): {}{}",
            action,
            output.status.code().unwrap_or(-1),
            stderr.trim(),
            if stdout.trim().is_empty() {
                String::new()
            } else {
                format!("\nstdout: {}", stdout.trim())
            }
        );
    }
    Ok(output)
}

#[cfg(not(target_os = "macos"))]
fn manager() -> Result<Box<dyn ServiceManager>> {
    // macOS + Linux only. Windows install/stop short-circuit before
    // calling this and drive schtasks.exe directly (see install/stop).
    let mut m = <dyn ServiceManager>::native().context("detect native service manager")?;
    let _ = m.set_level(ServiceLevel::User);
    Ok(m)
}

/// Configuration is not runtime evidence. No supervisor mutation is allowed
/// while its instance is active, queued, or unmeasurable.
fn verify_registered_stopped() -> Result<()> {
    verify_registered_root()?;
    #[cfg(windows)]
    {
        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference='Stop'; $service=New-Object -ComObject Schedule.Service; $service.Connect(); $task=$service.GetFolder('\\').GetTask($env:WENLAN_TASK_OWNERSHIP_NAME); @{state=[uint32]$task.State; instances=[uint32]$task.GetInstances(0).Count} | ConvertTo-Json -Compress"])
            .env("WENLAN_TASK_OWNERSHIP_NAME", windows_task_name())
            .output().context("read scheduled task runtime state")?;
        if !output.status.success() {
            return Err(
                OwnershipRefusal("scheduled task runtime could not be measured".into()).into(),
            );
        }
        #[derive(serde::Deserialize)]
        struct Runtime {
            state: u32,
            instances: u32,
        }
        let runtime: Runtime = serde_json::from_slice(&output.stdout)?;
        service_binding::verify_windows_stopped(runtime.state, runtime.instances)?;
    }
    #[cfg(target_os = "linux")]
    {
        let unit = format!("{}.service", label()?.to_script_name());
        let output = std::process::Command::new("systemctl")
            .args([
                "--user",
                "show",
                &unit,
                "--property=ActiveState",
                "--property=MainPID",
            ])
            .output()
            .context("read systemd runtime state")?;
        if !output.status.success() {
            return Err(OwnershipRefusal("systemd runtime could not be measured".into()).into());
        }
        service_binding::verify_systemd_stopped(&String::from_utf8(output.stdout)?)?;
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(output) = loaded_launchd_job()? {
            service_binding::verify_launchd_stopped(&output, &wenlan_core::config::data_root())?;
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn loaded_launchd_job() -> Result<Option<String>> {
    let target = format!("gui/{}/{}", current_user_id()?, SERVICE_LABEL);
    let output = std::process::Command::new("launchctl")
        .args(["print", &target])
        .output()?;
    if output.status.success() {
        return Ok(Some(String::from_utf8(output.stdout)?));
    }
    if output.status.code() == Some(113) {
        return Ok(None);
    }
    Err(OwnershipRefusal("loaded launchd job could not be measured".into()).into())
}

/// launchd reports a job as running for a moment after its process answered
/// a graceful shutdown. Give the supervisor that moment before treating the
/// registration as still active; the last refusal stands after the deadline.
async fn wait_for_registered_stopped() -> Result<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match verify_registered_stopped() {
            Ok(()) => return Ok(()),
            Err(error) if std::time::Instant::now() >= deadline => return Err(error),
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(200)).await,
        }
    }
}

#[cfg(target_os = "macos")]
fn require_unloaded_launchd_job() -> Result<()> {
    if loaded_launchd_job()?.is_some() {
        return Err(OwnershipRefusal("launchd job is still loaded; unload the verified old registration manually before replacing it".into()).into());
    }
    Ok(())
}

/// A reachable daemon and a globally named service can belong to different
/// stores. Prove the registration independently before any supervisor action.
fn verify_registered_root() -> Result<()> {
    #[cfg(windows)]
    {
        // A task name alone is not proof: an old or manually edited task may
        // point at another store. Inspect its actual action without changing it.
        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); $service=New-Object -ComObject Schedule.Service; $service.Connect(); $task=$service.GetFolder('\\').GetTask($env:WENLAN_TASK_OWNERSHIP_NAME); $actions=$task.Definition.Actions; if($actions.Count -ne 1 -or $actions.Item(1).Type -ne 0){throw 'unverified task actions'}; @{arguments=$actions.Item(1).Arguments} | ConvertTo-Json -Compress"])
            .env("WENLAN_TASK_OWNERSHIP_NAME", windows_task_name())
            .output().context("read scheduled task ownership")?;
        if !output.status.success() {
            return Err(
                OwnershipRefusal("scheduled task action could not be verified".into()).into(),
            );
        }
        #[derive(serde::Deserialize)]
        struct TaskAction {
            arguments: String,
        }
        let action: TaskAction = serde_json::from_slice(&output.stdout)
            .map_err(|_| OwnershipRefusal("scheduled task action is unreadable".into()))?;
        let arguments = windows_task::parse_arguments(&action.arguments)?;
        service_binding::verify_launch_root(&wenlan_core::config::data_root(), &arguments, &[])?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let value = plist::Value::from_file(service_unit_path()?)
            .context("read registered LaunchAgent ownership")?;
        let dict = value
            .as_dictionary()
            .context("LaunchAgent is not a dictionary")?;
        let args: Vec<String> = dict
            .get("ProgramArguments")
            .and_then(plist::Value::as_array)
            .context("LaunchAgent has no ProgramArguments")?
            .iter()
            .map(|value| {
                value
                    .as_string()
                    .map(str::to_owned)
                    .context("LaunchAgent argument is not a string")
            })
            .collect::<Result<_>>()?;
        let environment = dict
            .get("EnvironmentVariables")
            .and_then(plist::Value::as_dictionary)
            .map(|env| {
                env.iter()
                    .filter_map(|(key, value)| {
                        value
                            .as_string()
                            .map(|value| (key.clone(), value.to_owned()))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        service_binding::verify_launch_root(
            &wenlan_core::config::data_root(),
            &args,
            &environment,
        )?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let unit = format!("{}.service", label()?.to_script_name());
        let output = std::process::Command::new("systemctl")
            .args([
                "--user",
                "show",
                &unit,
                "--property=Environment",
                "--property=ExecStart",
                "--property=EnvironmentFiles",
            ])
            .output()
            .context("read effective systemd service ownership")?;
        if !output.status.success() {
            return Err(OwnershipRefusal(
                "systemd could not prove the registered data root".into(),
            )
            .into());
        }
        verify_systemd_root(
            &String::from_utf8(output.stdout)?,
            &wenlan_core::config::data_root(),
        )
    }
}

#[cfg(any(target_os = "linux", test))]
fn verify_systemd_root(properties: &str, selected: &Path) -> Result<()> {
    // EnvironmentFiles and command-line overrides need full systemd parsing;
    // refuse unknown registrations rather than guessing their effective root.
    let mut environment = Vec::new();
    for line in properties.lines() {
        if let Some(value) = line.strip_prefix("Environment=") {
            let tokens = shlex::split(value)
                .ok_or_else(|| OwnershipRefusal("systemd environment is ambiguous".into()))?;
            environment.extend(tokens.into_iter().filter_map(|token| {
                token
                    .split_once('=')
                    .map(|(key, value)| (key.to_owned(), value.to_owned()))
            }));
        } else if line
            .strip_prefix("EnvironmentFiles=")
            .is_some_and(|value| !value.trim().is_empty())
            || (line.starts_with("ExecStart=") && line.contains("--data-dir"))
        {
            return Err(OwnershipRefusal(
                "systemd registration has unverified root overrides".into(),
            )
            .into());
        }
    }
    service_binding::verify_launch_root(selected, &[], &environment)?;
    Ok(())
}

/// Resolves the platform-specific path to the Wenlan service unit file.
///
/// Mirrors the on-disk path that `service-manager` 0.11 actually writes:
/// - macOS (launchd): `~/Library/LaunchAgents/<qualified_name>.plist`
///   (`to_qualified_name()` keeps the qualifier, e.g. `com.wenlan.server.plist`).
/// - Linux (systemd-user): `<config_dir>/systemd/user/<script_name>.service`
///   (`ServiceLabel::to_script_name()` joins org+app with `-` and DROPS the
///   qualifier, so `com.wenlan.server` becomes `wenlan-server.service`).
/// - Windows: no on-disk unit file. The scheduled task lives in the Task
///   Scheduler database — see `is_installed()` for the schtasks-based probe.
#[cfg(not(target_os = "windows"))]
pub fn service_unit_path() -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        Ok(dirs::home_dir()
            .context("HOME not set")?
            .join("Library/LaunchAgents")
            .join(format!("{}.plist", SERVICE_LABEL)))
    }
    #[cfg(target_os = "linux")]
    {
        let label = label()?;
        Ok(dirs::config_dir()
            .context("XDG_CONFIG_HOME not set")?
            .join("systemd/user")
            .join(format!("{}.service", label.to_script_name())))
    }
}

fn current_server_path() -> Result<PathBuf> {
    let origin_exe = std::env::current_exe().context("cannot determine origin CLI path")?;
    let mut server = origin_exe
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("wenlan-server");
    if cfg!(target_os = "windows") {
        server.set_extension("exe");
    }
    if !server.exists() {
        anyhow::bail!(
            "wenlan-server not found next to wenlan at {}. If you installed with Homebrew, \
             run `brew upgrade 7xuanlu/tap/wenlan` (the current formula ships the daemon); \
             otherwise re-run the installer with `npx wenlan setup`.",
            server.display()
        );
    }
    Ok(server)
}

fn autostart_off_marker_path() -> PathBuf {
    wenlan_core::config::data_root().join(AUTOSTART_OFF_MARKER)
}

pub(crate) fn autostart_off_marker_exists() -> bool {
    autostart_off_marker_path().is_file()
}

fn write_autostart_off_marker() -> Result<PathBuf> {
    let path = autostart_off_marker_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create Wenlan data root for {}", parent.display()))?;
    }
    std::fs::write(&path, b"")
        .with_context(|| format!("write autostart marker {}", path.display()))?;
    Ok(path)
}

fn remove_autostart_off_marker() -> Result<()> {
    let path = autostart_off_marker_path();
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => {
            Err(error).with_context(|| format!("remove autostart marker {}", path.display()))
        }
    }
}

#[cfg(target_os = "macos")]
fn origin_data_root() -> PathBuf {
    wenlan_core::config::data_root()
}

/// Builds a launchd plist that mirrors `service-manager`'s default output for
/// `OnFailure` restart + user-level + autostart, with the extra keys the old
/// embedded `com.wenlan.server.plist` template carried: stdout/stderr routing,
/// `EnvironmentVariables.RUST_LOG`, and the canonical `WENLAN_DATA_DIR`
/// ownership marker consumed by the desktop app. The daemon owns bounded file
/// logging, so launchd's stdout goes to `/dev/null`; stderr goes to
/// `<data root>/logs/launchd-stderr.log` so a crash before file logging is up
/// (a missing library, an abort) is never silent. launchd does not rotate
/// that file: the daemon writes only bootstrap failures there (progress bars
/// are hidden off a terminal), so it grows a couple of lines per attempt only
/// while launchd keeps retrying a daemon that cannot start.
///
/// `LaunchdInstallConfig` in service-manager 0.11 only exposes `keep_alive`;
/// stdout/stderr paths must come through `ServiceInstallCtx.contents` as a
/// pre-rendered plist string. This function is the minimal stand-in for the
/// crate's internal `make_plist`.
#[cfg(target_os = "macos")]
fn build_launchd_plist(
    program: &Path,
    stdout_path: &Path,
    stderr_path: &Path,
    rust_log: &str,
    data_root: &Path,
) -> String {
    let mut buf = String::new();
    buf.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    buf.push_str(
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
    );
    buf.push_str("<plist version=\"1.0\">\n<dict>\n");
    buf.push_str("\t<key>Label</key>\n");
    buf.push_str(&format!("\t<string>{}</string>\n", SERVICE_LABEL));
    buf.push_str("\t<key>ProgramArguments</key>\n");
    buf.push_str("\t<array>\n");
    buf.push_str(&format!(
        "\t\t<string>{}</string>\n",
        program.to_string_lossy()
    ));
    buf.push_str("\t</array>\n");
    // Mirrors service-manager's RestartPolicy::OnFailure rendering: KeepAlive
    // dict with SuccessfulExit=false. The matching `Disabled` key keeps the
    // service from auto-loading until start() removes it (cross-platform parity).
    buf.push_str("\t<key>KeepAlive</key>\n");
    buf.push_str("\t<dict>\n");
    buf.push_str("\t\t<key>SuccessfulExit</key>\n");
    buf.push_str("\t\t<false/>\n");
    buf.push_str("\t</dict>\n");
    buf.push_str("\t<key>RunAtLoad</key>\n\t<true/>\n");
    buf.push_str("\t<key>Disabled</key>\n\t<true/>\n");
    buf.push_str("\t<key>StandardOutPath</key>\n");
    buf.push_str(&format!(
        "\t<string>{}</string>\n",
        stdout_path.to_string_lossy()
    ));
    buf.push_str("\t<key>StandardErrorPath</key>\n");
    buf.push_str(&format!(
        "\t<string>{}</string>\n",
        stderr_path.to_string_lossy()
    ));
    buf.push_str("\t<key>EnvironmentVariables</key>\n");
    buf.push_str("\t<dict>\n");
    buf.push_str("\t\t<key>RUST_LOG</key>\n");
    buf.push_str(&format!("\t\t<string>{}</string>\n", rust_log));
    buf.push_str("\t\t<key>WENLAN_DATA_DIR</key>\n");
    buf.push_str(&format!(
        "\t\t<string>{}</string>\n",
        data_root.to_string_lossy()
    ));
    buf.push_str("\t</dict>\n");
    buf.push_str("</dict>\n</plist>\n");
    buf
}

/// The data root this CLI run was told to use, if any: `WENLAN_DATA_DIR` (or
/// its legacy `ORIGIN_DATA_DIR` spelling) in the CLI's own environment, which
/// is also how the desktop app hands over its selected store.
#[cfg(any(target_os = "macos", windows))]
fn explicit_data_root() -> Option<PathBuf> {
    wenlan_core::env_compat::var_compat("WENLAN_DATA_DIR").map(PathBuf::from)
}

/// The plist `background on` registers: a fresh one when none exists, else
/// the existing file with the CLI-owned keys brought up to date.
///
/// Ownership rule for an existing `com.wenlan.server.plist` (re-registering
/// over one is the upgrade path, and the user or the desktop app may have
/// edited it since):
/// - The CLI owns the launch mechanics and rewrites them every time: `Label`,
///   `ProgramArguments`, `KeepAlive`, `RunAtLoad`, `Disabled`,
///   `StandardOutPath`, `StandardErrorPath`.
/// - Every other top-level key and every `EnvironmentVariables` entry belongs
///   to whoever put it there and is kept as is (a full rewrite on 2026-08-16
///   dropped the user's `WENLAN_ENABLE_EDGE_GROUNDING_PROMOTE=1`).
/// - `RUST_LOG` is seeded to `info` only when absent.
/// - `WENLAN_DATA_DIR` is written only when this run was given one explicitly
///   (see [`explicit_data_root`]); otherwise an existing value stays and a
///   missing one stays missing, so a plist that relies on the platform
///   default keeps doing so instead of gaining a pinned copy of it.
///
/// A file that does not parse as a plist dictionary carries nothing worth
/// keeping and is replaced by a fresh one; the CLI says so on stderr.
#[cfg(target_os = "macos")]
fn launchd_plist_contents(
    existing: Option<&str>,
    program: &Path,
    stderr_log: &Path,
    data_root: &Path,
    explicit_data_root: Option<&Path>,
) -> String {
    let stdout = Path::new("/dev/null");
    let fresh = || build_launchd_plist(program, stdout, stderr_log, "info", data_root);
    let Some(existing) = existing else {
        return fresh();
    };
    match merge_launchd_plist(existing, program, stdout, stderr_log, explicit_data_root) {
        Ok(merged) => merged,
        Err(error) => {
            eprintln!(
                "The existing {SERVICE_LABEL} plist could not be read ({error:#}); writing a fresh one."
            );
            fresh()
        }
    }
}

/// Applies the ownership rule in [`launchd_plist_contents`] to an existing
/// plist and renders the result.
#[cfg(target_os = "macos")]
fn merge_launchd_plist(
    existing: &str,
    program: &Path,
    stdout_path: &Path,
    stderr_path: &Path,
    explicit_data_root: Option<&Path>,
) -> Result<String> {
    use plist::{Dictionary, Value};

    let path_value = |path: &Path| Value::String(path.to_string_lossy().into_owned());
    let mut root = match Value::from_reader_xml(existing.as_bytes()).context("parse plist")? {
        Value::Dictionary(root) => root,
        _ => anyhow::bail!("plist root is not a dictionary"),
    };
    root.insert("Label".into(), Value::String(SERVICE_LABEL.into()));
    root.insert(
        "ProgramArguments".into(),
        Value::Array(vec![path_value(program)]),
    );
    let mut keep_alive = Dictionary::new();
    keep_alive.insert("SuccessfulExit".into(), Value::Boolean(false));
    root.insert("KeepAlive".into(), Value::Dictionary(keep_alive));
    root.insert("RunAtLoad".into(), Value::Boolean(true));
    root.insert("Disabled".into(), Value::Boolean(true));
    root.insert("StandardOutPath".into(), path_value(stdout_path));
    root.insert("StandardErrorPath".into(), path_value(stderr_path));

    if root
        .get("EnvironmentVariables")
        .and_then(Value::as_dictionary)
        .is_none()
    {
        root.insert(
            "EnvironmentVariables".into(),
            Value::Dictionary(Dictionary::new()),
        );
    }
    let env = root
        .get_mut("EnvironmentVariables")
        .and_then(Value::as_dictionary_mut)
        .context("EnvironmentVariables is not a dictionary")?;
    if !env.contains_key("RUST_LOG") {
        env.insert("RUST_LOG".into(), Value::String("info".into()));
    }
    if let Some(data_root) = explicit_data_root {
        env.insert("WENLAN_DATA_DIR".into(), path_value(data_root));
    }

    let mut rendered = Vec::new();
    Value::Dictionary(root)
        .to_writer_xml(&mut rendered)
        .context("render plist")?;
    String::from_utf8(rendered).context("rendered plist is not UTF-8")
}

async fn install() -> Result<Started> {
    if is_installed() {
        verify_registered_root()?;
    }
    #[cfg(target_os = "windows")]
    {
        // wenlan-server is a plain console app and does not speak the Windows
        // Service Control Protocol, so sc.exe install + start would time out
        // at 30s with error 1053. Use Task Scheduler instead: register a
        // per-user ONLOGON task and trigger it immediately. Matches the
        // user-scope semantics of launchd LaunchAgent (macOS) and
        // systemd --user (Linux), without needing a service dispatcher in
        // wenlan-server.
        let program = current_server_path()?;
        let program_str = program.to_str().context("server path is not Unicode")?;
        let bind = configured_bind_addr()?;
        match request_daemon_shutdown().await? {
            DaemonShutdownRequest::Requested(process) => {
                verify_local_daemon_shutdown(process).await?;
            }
            DaemonShutdownRequest::NotRunning => {}
        }
        let data_root = Some(std::path::absolute(wenlan_core::config::data_root())?);
        if let Some(root) = data_root.as_deref() {
            std::fs::create_dir_all(root).context(
                "create selected background data root before computing its task identity",
            )?;
        }
        let data_root = data_root
            .as_ref()
            .map(|path| path.to_str().context("data path is not Unicode"))
            .transpose()?;
        let xml = windows_task::task_xml(program_str, data_root, bind);
        let definition = windows_task::write_task_definition(&xml)?;
        let definition_path = definition
            .to_str()
            .context("task definition path is not Unicode")?;
        if is_installed() {
            verify_registered_stopped()?;
        }
        run_schtasks(
            &[
                "/create",
                "/tn",
                &windows_task_name(),
                "/xml",
                definition_path,
                "/f",
            ],
            "create scheduled task",
        )?;
        let log_marks = DaemonLogMarks::capture();
        run_schtasks(&["/run", "/tn", &windows_task_name()], "run scheduled task")?;
        remove_autostart_off_marker()?;
        return wait_for_first_health(
            &format!(
                "Windows scheduled task '{}' (wenlan-server)",
                windows_task_name()
            ),
            &log_marks,
        )
        .await;
    }

    #[cfg_attr(target_os = "windows", allow(unreachable_code))]
    let label_value = label()?;
    let program = current_server_path()?;
    #[cfg(not(target_os = "macos"))]
    let m = manager()?;

    // A loaded macOS job blocks the replacement below, and the CLI never
    // unloads one itself. Refuse before the shutdown, not after it: refusing
    // later would leave the daemon this command stopped down for good.
    #[cfg(target_os = "macos")]
    require_unloaded_launchd_job()?;

    // Gracefully stop any daemon that is currently answering, and wait for it
    // to fully exit, before reinstalling. Swapping the binary under a live
    // process would otherwise leave the OLD daemon running until something
    // else kills it (see restart()'s doc comment for the full story).
    match request_daemon_shutdown().await {
        Ok(DaemonShutdownRequest::Requested(process)) => {
            verify_local_daemon_shutdown(process)
                .await
                .context("graceful daemon shutdown before reinstall did not complete")?;
        }
        Ok(DaemonShutdownRequest::NotRunning) => {}
        Err(error) => {
            return Err(error).context("request graceful daemon shutdown before reinstall")
        }
    }

    if is_installed() {
        wait_for_registered_stopped().await?;
    }
    #[cfg(target_os = "macos")]
    require_unloaded_launchd_job()?;

    // Apply RUST_LOG=info to every platform. launchd consumes
    // `EnvironmentVariables`, systemd-user consumes `Environment=`. winsw +
    // sc.exe ignore the field (Windows daemons still rely on `RUST_LOG`
    // exported in the user environment).
    let environment = Some(vec![
        ("RUST_LOG".to_string(), "info".to_string()),
        (
            "WENLAN_DATA_DIR".to_string(),
            std::path::absolute(wenlan_core::config::data_root())?
                .to_string_lossy()
                .into_owned(),
        ),
        (
            "WENLAN_BIND_ADDR".to_string(),
            configured_bind_addr()?.to_string(),
        ),
    ]);

    // macOS: hand-roll the plist so launchd does not append an unbounded
    // duplicate of the daemon-owned rotating log. service-manager 0.11 has no
    // struct field for these keys, so the only honest knob is
    // `ServiceInstallCtx.contents`.
    let contents = {
        #[cfg(target_os = "macos")]
        {
            let data_root = origin_data_root();
            let stderr_log = launchd_stderr_log_path(&data_root);
            if let Some(log_dir) = stderr_log.parent() {
                std::fs::create_dir_all(log_dir).with_context(|| {
                    format!("create the daemon log directory {}", log_dir.display())
                })?;
            }
            let plist_path = service_unit_path()?;
            let existing = match std::fs::read_to_string(&plist_path) {
                Ok(existing) => Some(existing),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => {
                    return Err(error).with_context(|| format!("read {}", plist_path.display()))
                }
            };
            Some(launchd_plist_contents(
                existing.as_deref(),
                &program,
                &stderr_log,
                &data_root,
                explicit_data_root().as_deref(),
            ))
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    };

    let log_marks = DaemonLogMarks::capture();
    #[cfg(not(target_os = "macos"))]
    {
        m.install(ServiceInstallCtx {
            label: label_value.clone(),
            program,
            args: vec![],
            contents,
            username: None,
            working_directory: None,
            environment,
            autostart: true,
            restart_policy: service_manager::RestartPolicy::OnFailure {
                delay_secs: None,
                max_retries: None,
                reset_after_secs: None,
            },
        })
        .context("install service")?;

        m.start(ServiceStartCtx { label: label_value })
            .context("start service")?;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (label_value, environment);
        let mut value = plist::Value::from_reader_xml(
            contents
                .as_deref()
                .context("missing LaunchAgent contents")?
                .as_bytes(),
        )?;
        value
            .as_dictionary_mut()
            .context("invalid LaunchAgent")?
            .remove("Disabled");
        let path = service_unit_path()?;
        std::fs::create_dir_all(path.parent().context("missing LaunchAgent parent")?)?;
        value.to_file_xml(&path)?;
        bootstrap_launchd_job()?;
    }
    remove_autostart_off_marker()?;
    wait_for_first_health(SERVICE_LABEL, &log_marks).await
}

/// Where launchd writes the daemon's raw stderr (see `build_launchd_plist`).
#[cfg(target_os = "macos")]
pub(crate) fn launchd_stderr_log_path(data_root: &Path) -> PathBuf {
    data_root.join("logs/launchd-stderr.log")
}

/// Where the daemon's logs ended before this command started the daemon, so
/// an error reported afterwards is one this start produced and not a stale
/// line from an earlier run (the logs outlive the daemon).
struct DaemonLogMarks {
    #[cfg(target_os = "macos")]
    daemon_log: (PathBuf, u64),
    #[cfg(target_os = "macos")]
    stderr_log: (PathBuf, u64),
}

impl DaemonLogMarks {
    fn capture() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::at(
                crate::commands::setup::daemon_log_path(),
                launchd_stderr_log_path(&origin_data_root()),
            )
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self {}
        }
    }

    #[cfg(target_os = "macos")]
    fn at(daemon_log: PathBuf, stderr_log: PathBuf) -> Self {
        let len = |path: &Path| std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        Self {
            daemon_log: (daemon_log.clone(), len(&daemon_log)),
            stderr_log: (stderr_log.clone(), len(&stderr_log)),
        }
    }

    /// The error this start produced, if any: the daemon log's last `ERROR`
    /// line written after the mark, else the last line launchd captured on
    /// stderr since then (a crash before file logging is up, such as a
    /// missing library).
    #[cfg(target_os = "macos")]
    fn error_since(&self) -> Option<(PathBuf, String)> {
        let (daemon_log, daemon_mark) = &self.daemon_log;
        if let Some(line) =
            crate::commands::setup::last_daemon_error_since(daemon_log, *daemon_mark)
        {
            return Some((daemon_log.clone(), line));
        }
        let (stderr_log, stderr_mark) = &self.stderr_log;
        let bytes = std::fs::read(stderr_log).ok()?;
        let start = usize::try_from(*stderr_mark)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        let line = String::from_utf8_lossy(&bytes[start..])
            .lines()
            .map(str::trim)
            .rfind(|line| !line.is_empty())?
            .chars()
            .take(400)
            .collect();
        Some((stderr_log.clone(), line))
    }
}

/// `background on` used to return as soon as the service manager accepted the
/// job, so a daemon that crash-looped under launchd still printed "Installed
/// and started" (first-run gauntlet finding F4). Wait for the daemon to
/// answer before claiming it started; when it does not, tell a first start
/// that is still downloading the embedding model apart from a daemon that
/// failed during this start.
async fn wait_for_first_health(installed: &str, marks: &DaemonLogMarks) -> Result<Started> {
    // A routable `WENLAN_BIND_ADDR` has no local URL to poll; the install
    // itself succeeded, so there is nothing more to report.
    let Ok(base_url) = local_daemon_base_url() else {
        return Ok(Started::Registered);
    };
    let health_url = format!("{base_url}/api/health");
    if poll_health(&health_url, FIRST_HEALTH_WAIT).await.is_ok() {
        verify_daemon_data_root(
            &reqwest::Client::new(),
            &base_url,
            &wenlan_core::config::data_root(),
        )
        .await?;
        return Ok(Started::Running {
            base_url: base_url.trim_end_matches('/').to_owned(),
        });
    }
    #[cfg(target_os = "macos")]
    if let Some((log_path, line)) = marks.error_since() {
        anyhow::bail!(
            "installed {installed}, but the daemon stopped with an error ({}):\n  {line}\nFix the cause above, then run `wenlan start` again.",
            log_path.display()
        );
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (installed, marks);
    Ok(Started::Pending {
        note: first_health_pending_note(&health_url),
    })
}

/// The message for a daemon that has not answered yet but has not failed
/// either, as far as this command can see.
fn first_health_pending_note(health_url: &str) -> String {
    let mut note = format!(
        "Daemon not answering yet at {health_url} after {}s. A first start downloads the 210 MB embedding model; check `wenlan status` in a minute.",
        FIRST_HEALTH_WAIT.as_secs()
    );
    #[cfg(target_os = "macos")]
    note.push_str(&format!(
        "\nIf it stays down, `wenlan doctor` shows the daemon's last error (log: {}).",
        crate::commands::setup::daemon_log_path().display()
    ));
    #[cfg(target_os = "linux")]
    note.push_str("\nIf it stays down, `journalctl --user -u wenlan-server` says why.");
    #[cfg(target_os = "windows")]
    note.push_str("\nIf it stays down, run `wenlan doctor`.");
    note
}

#[cfg(target_os = "macos")]
fn current_user_id() -> Result<String> {
    let output = std::process::Command::new("id")
        .arg("-u")
        .output()
        .context("run id -u for launchd user domain")?;
    if !output.status.success() {
        anyhow::bail!("id -u failed (exit {})", output.status.code().unwrap_or(-1));
    }
    let uid = std::str::from_utf8(&output.stdout)
        .context("id -u returned non-UTF-8 output")?
        .trim();
    if uid.is_empty() || !uid.bytes().all(|byte| byte.is_ascii_digit()) {
        anyhow::bail!("id -u returned invalid user id: {uid:?}");
    }
    Ok(uid.to_owned())
}

#[cfg(target_os = "macos")]
fn bootstrap_launchd_job() -> Result<()> {
    require_unloaded_launchd_job()?;
    let domain = format!("gui/{}", current_user_id()?);
    let output = std::process::Command::new("launchctl")
        .arg("bootstrap")
        .arg(domain)
        .arg(service_unit_path()?)
        .output()?;
    if !output.status.success() {
        anyhow::bail!(
            "launchctl bootstrap failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn kickstart_registered_service() -> Result<()> {
    let uid = current_user_id()?;
    let target = format!("gui/{uid}/{SERVICE_LABEL}");
    let output = std::process::Command::new("launchctl")
        .args(["kickstart", &target])
        .output()
        .context("spawn launchctl kickstart")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let details = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        anyhow::bail!(
            "launchctl kickstart failed (exit {}): {}",
            output.status.code().unwrap_or(-1),
            details
        );
    }
    Ok(())
}

/// Best-effort `launchctl print` dump for the restart failure path, so a
/// timed-out health poll leaves the user something to look at besides the URL
/// that never answered.
#[cfg(target_os = "macos")]
fn print_service_diagnostics() {
    let Ok(uid) = current_user_id() else {
        return;
    };
    let target = format!("gui/{uid}/{SERVICE_LABEL}");
    if let Ok(output) = std::process::Command::new("launchctl")
        .args(["print", &target])
        .output()
    {
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !stdout.trim().is_empty() {
            eprintln!("{}", stdout.trim());
        }
    }
}

// Supervisors start proven inactive registrations; they never force-stop.
async fn start_after_graceful_stop() -> Result<()> {
    if is_installed() {
        wait_for_registered_stopped().await?;
    }
    start_registered(false)
}

async fn request_daemon_shutdown() -> Result<DaemonShutdownRequest> {
    let base_url = local_daemon_base_url()?;
    let root = wenlan_core::config::data_root();
    request_daemon_shutdown_at(&base_url, Some(&root), &prove_legacy_daemon_owner).await
}

/// Daemons before 0.20.4 never report a data-root identity, so the in-app
/// upgrade from one of them could not restart it. Prove ownership through the
/// supervisor instead: the loaded launchd job is running from the selected
/// root, and its PID is the process listening on the daemon port. Returns that
/// PID, which the daemon's own shutdown response must echo.
#[cfg(target_os = "macos")]
fn prove_legacy_daemon_owner() -> Result<u32> {
    let refuse = || -> anyhow::Error {
        OwnershipRefusal("legacy daemon does not report its data root and its launchd job could not prove it; stop the verified old instance manually before upgrading".into()).into()
    };
    let Some(job) = loaded_launchd_job()? else {
        return Err(refuse());
    };
    let pid =
        service_binding::verify_launchd_running_root(&job, &wenlan_core::config::data_root())?;
    let port = reqwest::Url::parse(&local_daemon_base_url()?)?
        .port_or_known_default()
        .context("local daemon URL has no port")?;
    let output = std::process::Command::new("lsof")
        .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-t"])
        .output()
        .context("read daemon port listener")?;
    let listeners: Vec<&str> = std::str::from_utf8(&output.stdout)
        .map_err(|_| refuse())?
        .split_whitespace()
        .collect();
    if listeners != [pid.to_string()] {
        return Err(refuse());
    }
    Ok(pid)
}

#[cfg(not(target_os = "macos"))]
fn prove_legacy_daemon_owner() -> Result<u32> {
    Err(OwnershipRefusal("legacy daemon does not report its data root; stop the verified old instance manually before upgrading".into()).into())
}

async fn request_daemon_shutdown_at(
    base_url: &str,
    selected_root: Option<&Path>,
    prove_legacy_owner: &dyn Fn() -> Result<u32>,
) -> Result<DaemonShutdownRequest> {
    let shutdown_url = format!("{base_url}/api/shutdown");
    let shutdown_client = lifecycle_http_client(OWNERSHIP_PROBE_TIMEOUT)?;

    let mut legacy_pid = None;
    let expected_root = if let Some(root) = selected_root {
        match daemon_data_root_identity(&shutdown_client, base_url, root).await {
            Ok(Some(identity)) => Some(identity),
            Ok(None) => {
                legacy_pid = Some(prove_legacy_owner()?);
                None
            }
            Err(error)
                if error
                    .downcast_ref::<reqwest::Error>()
                    .is_some_and(|error| error.is_connect()) =>
            {
                return Ok(DaemonShutdownRequest::NotRunning)
            }
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    let mut request = build_shutdown_request(&shutdown_client, &shutdown_url);
    if let Some(identity) = expected_root {
        request = request.header("x-wenlan-expected-root", identity);
    }

    let response = match request.send().await {
        Ok(response) => response,
        Err(error) if error.is_connect() => return Ok(DaemonShutdownRequest::NotRunning),
        Err(error) => {
            return Err(error).with_context(|| format!("POST {shutdown_url} failed"));
        }
    };
    let response = response
        .error_for_status()
        .with_context(|| format!("daemon returned an error for {shutdown_url}"))?;
    let process = response
        .headers()
        .get(DAEMON_PROCESS_ID_HEADER)
        .map(|value| {
            value
                .to_str()
                .context("daemon shutdown process id header is not UTF-8")?
                .parse::<u32>()
                .context("daemon shutdown process id header is not a valid PID")
        })
        .transpose()?;
    if legacy_pid.is_some() && process != legacy_pid {
        anyhow::bail!(
            "legacy daemon at {base_url} answered shutdown from process {process:?}, not the verified launchd job {legacy_pid:?}"
        );
    }
    let process = process.map(DaemonProcessIdentity::capture);
    response
        .bytes()
        .await
        .with_context(|| format!("read daemon shutdown response from {shutdown_url}"))?;
    drop(shutdown_client);
    Ok(DaemonShutdownRequest::Requested(process))
}

async fn verify_daemon_data_root(
    client: &reqwest::Client,
    base_url: &str,
    root: &Path,
) -> Result<String> {
    daemon_data_root_identity(client, base_url, root)
        .await?
        .ok_or_else(|| OwnershipRefusal(format!("legacy daemon at {base_url} does not report its data root; stop the verified old instance manually before upgrading")).into())
}

/// `None` is a legacy daemon that predates the identity field.
async fn daemon_data_root_identity(
    client: &reqwest::Client,
    base_url: &str,
    root: &Path,
) -> Result<Option<String>> {
    let health: wenlan_types::responses::HealthResponse = client
        .get(format!("{base_url}/api/health"))
        .timeout(OWNERSHIP_PROBE_TIMEOUT)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let expected = wenlan_core::config::data_root_identity(root)?;
    match health.data_root_identity.as_deref() {
        Some(identity) if identity == expected => Ok(Some(expected)),
        Some(_) => Err(OwnershipRefusal(format!("daemon at {base_url} does not prove the selected data root; check WENLAN_DATA_DIR and WENLAN_BIND_ADDR")).into()),
        None => Ok(None),
    }
}

fn build_shutdown_request(client: &reqwest::Client, shutdown_url: &str) -> reqwest::RequestBuilder {
    // This is a server-visible shutdown contract, not merely a client pool
    // preference. Hyper graceful shutdown waits for accepted HTTP/1.1
    // connections to close, so the shutdown request must not leave its
    // connection alive for the health verifier to reuse.
    client
        .post(shutdown_url)
        .header(reqwest::header::CONNECTION, "close")
}

fn local_daemon_base_url() -> Result<String> {
    // The tray watches an explicit URL, which can include a non-default
    // scheme or loopback alias. Keep that URL intact, but validate it at the
    // lifecycle boundary. WENLAN_HOST remains a client routing override and
    // must never redirect ordinary stop/restart operations.
    if let Some(watched_url) = std::env::var_os("WENLAN_TRAY_STOP_URL") {
        let watched_url = watched_url
            .into_string()
            .map_err(|_| anyhow::anyhow!("tray stop URL is not valid UTF-8"))?;
        return validate_local_daemon_url(&watched_url);
    }
    let mut address = configured_bind_addr()?;
    if address.ip().is_unspecified() {
        address.set_ip(if address.is_ipv4() {
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        } else {
            std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
        });
    }
    let configured = format!("http://{address}");
    validate_local_daemon_url(&configured)
}

fn validate_local_daemon_url(configured: &str) -> Result<String> {
    let url = reqwest::Url::parse(configured)
        .with_context(|| format!("invalid local daemon URL {configured}"))?;
    let loopback = url.host_str().is_some_and(|host| {
        let address = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host);
        address == "localhost"
            || address
                .parse::<std::net::IpAddr>()
                .is_ok_and(|address| address.is_loopback())
    });
    anyhow::ensure!(
        loopback,
        "refusing to stop a daemon outside the local machine at {configured}"
    );
    anyhow::ensure!(
        url.port_or_known_default().is_some(),
        "local daemon URL must include a port"
    );
    anyhow::ensure!(
        url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none(),
        "local daemon URL must be an origin without credentials or a path"
    );
    anyhow::ensure!(
        matches!(url.scheme(), "http" | "https"),
        "unsupported daemon URL scheme"
    );
    Ok(configured.to_owned())
}

fn lifecycle_http_client(timeout: std::time::Duration) -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(timeout)
        .pool_max_idle_per_host(0)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("build daemon lifecycle client")
}

pub(super) fn configured_bind_addr() -> Result<std::net::SocketAddr> {
    let raw = std::env::var("WENLAN_BIND_ADDR").unwrap_or_else(|_| {
        std::env::var("WENLAN_PORT")
            .map(|port| format!("127.0.0.1:{port}"))
            .unwrap_or_else(|_| DEFAULT_LOCAL_BIND_ADDR.to_string())
    });
    let address: std::net::SocketAddr = raw
        .parse()
        .with_context(|| format!("invalid local WENLAN_BIND_ADDR {raw:?}"))?;
    if !address.ip().is_unspecified() && !address.ip().is_loopback() {
        anyhow::bail!(
            "refusing background lifecycle control through non-loopback WENLAN_BIND_ADDR {raw:?}"
        );
    }
    Ok(address)
}

async fn verify_daemon_unreachable(
    client: &reqwest::Client,
    health_url: &str,
    expected_process: Option<DaemonProcessIdentity>,
) -> Result<()> {
    let deadline = std::time::Instant::now() + SHUTDOWN_VERIFY_TIMEOUT;
    let mut unreachable_since = None;
    let mut process_system = expected_process.map(|_| sysinfo::System::new());
    loop {
        tokio::time::sleep(SHUTDOWN_PROBE_INTERVAL).await;
        let expected_process_running = match (expected_process, process_system.as_mut()) {
            (Some(process), Some(system)) => process.is_running(system),
            _ => false,
        };
        match client
            .get(health_url)
            .timeout(SHUTDOWN_PROBE_TIMEOUT)
            .send()
            .await
        {
            // During cooperative shutdown the socket can still accept a
            // connection after the HTTP service has stopped answering. A
            // timeout is neither proof of exit nor a terminal verification
            // error: keep probing until the bounded overall deadline. Reset
            // the refusal window because a listening-but-hung socket is not
            // yet a confirmed stop.
            Err(error) if error.is_timeout() => {
                if expected_process.is_some() && !expected_process_running {
                    unreachable_since.get_or_insert_with(std::time::Instant::now);
                } else {
                    unreachable_since = None;
                }
            }
            Err(error) if is_shutdown_disconnect(&error) => {
                if expected_process.is_none() || !expected_process_running {
                    unreachable_since.get_or_insert_with(std::time::Instant::now);
                } else {
                    unreachable_since = None;
                }
            }
            Ok(_) => {
                if !expected_process_running {
                    if let Some(process) = expected_process {
                        anyhow::bail!(
                            "a different daemon remained reachable at {health_url} after process {} exited",
                            process.pid
                        );
                    }
                }
                if unreachable_since.is_some() {
                    anyhow::bail!("daemon remained reachable at {health_url} after disconnecting");
                }
            }
            Err(error) => {
                return Err(error).with_context(|| format!("verify shutdown via {health_url}"));
            }
        }
        if unreachable_since.is_some_and(|since| since.elapsed() >= SHUTDOWN_STABILITY_WINDOW) {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            if expected_process_running {
                if let Some(process) = expected_process {
                    anyhow::bail!("daemon process {} remained running", process.pid);
                }
            }
            anyhow::bail!("daemon remained reachable at {health_url}");
        }
    }
}

fn is_shutdown_disconnect(error: &reqwest::Error) -> bool {
    if error.is_connect() {
        return true;
    }
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = cause {
        if let Some(io_error) = current.downcast_ref::<std::io::Error>() {
            return matches!(
                io_error.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::NotConnected
            );
        }
        cause = current.source();
    }
    false
}

async fn verify_local_daemon_shutdown(
    expected_process: Option<DaemonProcessIdentity>,
) -> Result<()> {
    let client = lifecycle_http_client(std::time::Duration::from_secs(2))?;
    let health_url = format!("{}/api/health", local_daemon_base_url()?);
    verify_daemon_unreachable(&client, &health_url, expected_process).await
}

async fn stop() -> Result<()> {
    #[cfg(target_os = "linux")]
    no_service_manager()?;
    let registration_present = registered();
    if registration_present {
        verify_registered_root()?;
    }
    // Written before the shutdown is asked for. The icon's Quit item runs this
    // command, and on Linux that puts it in the daemon's own systemd group,
    // which systemd may end as soon as the daemon exits.
    let marker_was_there = autostart_off_marker_exists();
    write_autostart_off_marker()?;
    let shutdown_requested = match shut_down_daemon(registration_present).await {
        Ok(requested) => requested,
        Err(error) => {
            // A stop that was refused or not proven changed nothing.
            if !marker_was_there {
                let _ = remove_autostart_off_marker();
            }
            return Err(error);
        }
    };
    // The daemon's shutdown stopped its own icon; this asks a helper an older
    // version left running to quit. It does not wait for it: the icon's Quit
    // item runs this command and waits for it to finish.
    icon::request_tray_stop(&wenlan_core::config::data_root())?;
    let state = if shutdown_requested {
        "Wenlan is stopped."
    } else {
        "Wenlan was already stopped."
    };
    // Only a registered service comes back at login.
    let again = if registration_present {
        "It starts again with `wenlan open` or at your next login."
    } else {
        "It starts again with `wenlan open`."
    };
    println!("{state} {again}");
    println!("{}", icon::stop_line(&wenlan_core::config::data_root()));
    Ok(())
}

/// Asks the daemon that serves this data folder to stop, if one answers. One
/// that crashes at every start can't be asked, and its supervisor can't be
/// measured between two starts, so nothing here is proof: the caller takes
/// the data folder's lock, which no daemon can open the library without.
pub(crate) async fn ask_to_stop() -> bool {
    shut_down_daemon(false).await.unwrap_or(false)
}

/// Starts Wenlan again after [`ask_to_stop`], unless the person had it off.
/// False when it runs without a service of its own, so nothing here can.
pub(crate) async fn start_again() -> Result<bool> {
    // A run on its own data folder has no service of its own.
    if wenlan_core::config::isolated_data_root().is_some() || !registered() {
        return Ok(false);
    }
    if autostart_off_marker_exists() {
        return Ok(true);
    }
    // A supervisor that was retrying starts it by itself.
    for _ in 0..30 {
        if verify_registered_stopped().is_ok() {
            break;
        }
        if answering_daemon().await?.is_some() {
            return Ok(true);
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    start_background().await?;
    Ok(true)
}

/// Ask the daemon to shut down and prove it did. False when none was running.
async fn shut_down_daemon(registration_present: bool) -> Result<bool> {
    let requested = match request_daemon_shutdown().await? {
        DaemonShutdownRequest::Requested(process) => {
            verify_local_daemon_shutdown(process).await?;
            true
        }
        DaemonShutdownRequest::NotRunning => false,
    };
    if registration_present {
        verify_registered_stopped()?;
    }
    Ok(requested)
}

/// Restart the Wenlan daemon: gracefully stop the running process, wait for
/// it to fully exit, then start the freshly registered binary and verify
/// `/api/health` answers before returning. A bare stop-then-start with no
/// wait races the old process's exit: launchd's `KeepAlive
/// {SuccessfulExit=false}` never relaunches an exit-0 process, so `start`
/// issued while the old process is still alive is a silent no-op. Restarting
/// is also required after an upgrade — installing a new binary does not
/// replace an already-running daemon (the new process detects the healthy
/// incumbent on port 7878 and exits). See wenlan-server/src/main.rs:582-615.
pub async fn restart() -> Result<()> {
    #[cfg(target_os = "linux")]
    if no_service_manager()? {
        shut_down_daemon(false).await?;
        return start(icon::icon_off(&wenlan_core::config::data_root()), false).await;
    }
    let base_url = restart_service().await?;
    println!(
        "Restarted {}; daemon healthy at {}.",
        SERVICE_LABEL, base_url
    );
    Ok(())
}

/// [`restart`] without its report, for a command that says its own.
async fn restart_quietly() -> Result<()> {
    #[cfg(target_os = "linux")]
    if no_service_manager()? {
        shut_down_daemon(false).await?;
        start_background().await?;
        return Ok(());
    }
    restart_service().await?;
    Ok(())
}

/// Restart the registered service; the address it answers at.
async fn restart_service() -> Result<String> {
    if !is_installed() {
        anyhow::bail!("Wenlan background process is not set up. Run `wenlan start` first.");
    }
    verify_registered_root()?;

    match request_daemon_shutdown().await? {
        DaemonShutdownRequest::Requested(process) => verify_local_daemon_shutdown(process).await?,
        DaemonShutdownRequest::NotRunning => {}
    }
    start_after_graceful_stop().await?;

    let base_url = local_daemon_base_url()?;
    let health_url = format!("{base_url}/api/health");
    if let Err(error) = poll_health(&health_url, std::time::Duration::from_secs(30)).await {
        #[cfg(target_os = "macos")]
        print_service_diagnostics();
        anyhow::bail!(
            "daemon at {health_url} did not become healthy after restart ({error:#}); the daemon may still be starting; re-check with `wenlan status`"
        );
    }

    verify_daemon_data_root(
        &reqwest::Client::new(),
        &base_url,
        &wenlan_core::config::data_root(),
    )
    .await?;
    remove_autostart_off_marker()?;
    Ok(base_url)
}

/// What [`ready_after_setup`] found or did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AfterSetup {
    /// Wenlan runs and is not older than this command.
    Running,
    /// It was off; it runs now.
    Started,
    /// It still ran the version from before an update; it runs this one now.
    Updated,
    /// It still runs that older version, even after a restart.
    StillOlder(String),
    /// It is not running, and the reason with the next command, if there is
    /// one to say.
    NotRunning(Option<String>),
}

/// Setup is done only when the Wenlan it set up is the one running: a stopped
/// one is started, and one still running from before an update is restarted.
/// Turned off with `wenlan stop`, another host, or `WENLAN_NO_AUTOSTART`
/// leaves it as it is.
pub(crate) async fn ready_after_setup(base_url: &str) -> AfterSetup {
    let running = running_version(base_url).await;
    let ours = wenlan_core::home_bin::Version::parse(env!("CARGO_PKG_VERSION")).ok();
    let older = matches!((&running, &ours), (Some(Some(running)), Some(ours)) if running < ours);
    if running.is_some() && !older {
        return AfterSetup::Running;
    }
    if !is_service_url(base_url)
        || !crate::client::recovery::autostart_allowed_from_env(true)
        || wenlan_core::config::isolated_data_root().is_some()
    {
        return if running.is_some() {
            AfterSetup::Running
        } else {
            AfterSetup::NotRunning(None)
        };
    }
    if older {
        return replace_older(base_url, ours).await;
    }
    if autostart_off_marker_exists() {
        return AfterSetup::NotRunning(Some(
            "Wenlan is stopped (`wenlan stop`). `wenlan open` turns it back on.".into(),
        ));
    }
    if let Some(another) = crate::client::recovery::another_program_at(base_url).await {
        return AfterSetup::NotRunning(Some(another.to_string()));
    }
    println!("Starting Wenlan…");
    // One started a moment ago holds its address before it answers, and
    // starting it again would be refused.
    if super::web::listens(base_url).await {
        let health = format!("{base_url}/api/health");
        return match poll_health(&health, std::time::Duration::from_secs(30)).await {
            // Too busy to answer at first, it can be the one from before an update.
            Ok(()) => match (running_version(base_url).await, &ours) {
                (Some(Some(running)), Some(now)) if running < *now => {
                    replace_older(base_url, ours).await
                }
                _ => AfterSetup::Started,
            },
            Err(_) => still_starting(),
        };
    }
    match start_background().await {
        Ok(Started::Pending { .. }) => still_starting(),
        Ok(_) => AfterSetup::Started,
        Err(_) if super::web::listens(base_url).await => still_starting(),
        Err(error) => AfterSetup::NotRunning(Some(format!(
            "Wenlan did not start. {error:#} Run `wenlan start` to try again."
        ))),
    }
}

/// Restart a Wenlan that runs a version from before an update.
async fn replace_older(base_url: &str, ours: Option<wenlan_core::home_bin::Version>) -> AfterSetup {
    if let Err(error) = restart_quietly().await {
        eprintln!("wenlan: could not restart Wenlan: {error:#}");
    }
    // The service can run another copy, such as the desktop app's own.
    match running_version(base_url).await {
        Some(Some(running)) if Some(&running) < ours.as_ref() => {
            AfterSetup::StillOlder(running.to_string())
        }
        Some(_) => AfterSetup::Updated,
        None if super::web::listens(base_url).await => still_starting(),
        None => AfterSetup::NotRunning(Some(
            "Wenlan is not running after its update. Run `wenlan start`.".into(),
        )),
    }
}

fn still_starting() -> AfterSetup {
    AfterSetup::NotRunning(Some(
        "Wenlan is still starting; a first start downloads a 210 MB search model. `wenlan status` says when it is ready.".into(),
    ))
}

/// The version of the Wenlan answering at `base_url`: `None` when none
/// answers, `Some(None)` when it does not say one this command can read.
async fn running_version(base_url: &str) -> Option<Option<wenlan_core::home_bin::Version>> {
    let health = lifecycle_http_client(std::time::Duration::from_secs(5))
        .ok()?
        .get(format!("{base_url}/api/health"))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json::<wenlan_types::responses::HealthResponse>()
        .await
        .ok()?;
    Some(wenlan_core::home_bin::Version::parse(&health.version).ok())
}

/// Start the already-registered Wenlan service without stopping or replacing it.
pub fn start_registered(explicit_user_command: bool) -> Result<()> {
    if !is_installed() {
        anyhow::bail!("Wenlan background process is not set up. Run `wenlan start` first.");
    }
    verify_registered_stopped()?;
    #[cfg(windows)]
    run_schtasks(&["/run", "/tn", &windows_task_name()], "run scheduled task")?;
    #[cfg(target_os = "macos")]
    {
        if loaded_launchd_job()?.is_some() {
            kickstart_registered_service()?;
        } else {
            bootstrap_launchd_job()?;
        }
    }
    #[cfg(target_os = "linux")]
    manager()?
        .start(ServiceStartCtx { label: label()? })
        .context("start service")?;
    if explicit_user_command {
        remove_autostart_off_marker()?;
    }
    Ok(())
}

pub fn is_installed() -> bool {
    #[cfg(target_os = "windows")]
    {
        // `schtasks /query /tn <name>` exits 0 when the task exists, 1 when
        // it does not. No admin rights needed for the read-only query.
        std::process::Command::new("schtasks.exe")
            .args(["/query", "/tn", &windows_task_name()])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "windows"))]
    {
        service_unit_path().map(|p| p.exists()).unwrap_or(false)
    }
}

/// Whether Wenlan answers at `base_url`, and when it does not, why and the
/// next command.
async fn health_line(base_url: &str) -> String {
    let url = format!("{base_url}/api/health");
    let answer = reqwest::get(&url).await;
    let why = match answer {
        Ok(resp) if resp.status().is_success() => {
            match resp.json::<wenlan_types::responses::HealthResponse>().await {
                Ok(_) => return format!("Health: ok ({url})"),
                Err(error) => format!("unreadable answer ({error})"),
            }
        }
        Ok(resp) => format!("unhealthy (status {})", resp.status()),
        Err(error) if error.is_connect() && is_service_url(base_url) => {
            return if autostart_off_marker_exists() {
                "Health: stopped with `wenlan stop`. `wenlan open` turns it back on.".into()
            } else {
                format!("Health: not running ({url}). `wenlan open` starts it.")
            };
        }
        Err(error) => format!("not reachable ({error}). Next: `wenlan doctor`"),
    };
    match crate::client::recovery::another_program_at(base_url).await {
        Some(another) => format!("Health: {another}"),
        None => format!("Health: {why}"),
    }
}

/// What works less well than it should and would otherwise go unsaid: a
/// library this account may not write in, a damaged settings file, and search without its model.
pub(super) async fn print_what_is_missing() {
    let root = wenlan_core::config::data_root();
    if wenlan_core::pages_folder::library_refuses(&root) {
        println!("Library: {}", wenlan_core::pages_folder::locked_line(&root));
    }
    if let Some(problem) = wenlan_core::config::settings_problem() {
        println!("Settings: {problem}");
    }
    if let Some(line) = missing_search_model().await {
        println!("{line}");
    }
}

/// Why search finds exact words only, when it does.
pub(super) async fn missing_search_model() -> Option<String> {
    let client = lifecycle_http_client(std::time::Duration::from_secs(5)).ok()?;
    let url = format!("{}/api/status", origin_host_from_env());
    let status = client
        .get(url)
        .send()
        .await
        .ok()?
        .json::<wenlan_types::responses::StatusResponse>()
        .await
        .ok()?;
    search_line(&status.embedding_model)
}

/// Search without its model finds the words typed and nothing by meaning.
fn search_line(model: &wenlan_types::responses::EmbeddingModelStatus) -> Option<String> {
    use wenlan_types::responses::EmbeddingModelStatus::{Ready, Unavailable};
    match model {
        Ready => None,
        Unavailable { reason } if reason.is_empty() => {
            Some("Search: by exact words for now; the search model is still loading.".into())
        }
        // Core gives this advice only when the download is what failed.
        Unavailable { reason } if !reason.contains("The first start downloads it") => Some(
            format!("Search: by exact words only, because the search model could not be loaded. {reason}"),
        ),
        Unavailable { .. } => Some(
            "Search: by exact words only, because the 210 MB search model could not be downloaded from huggingface.co. Wenlan keeps trying; check that this computer can reach it.".into(),
        ),
    }
}

pub async fn print_status() -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        if is_installed() {
            println!(
                "Service: scheduled task '{}' (registered)",
                windows_task_name()
            );
        } else {
            println!(
                "Service: scheduled task '{}' (not installed)",
                windows_task_name()
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    match service_unit_path() {
        Ok(path) if path.exists() && !registered() => println!(
            "Service unit: {} (installed, but there is no systemd user session here to run it)",
            path.display()
        ),
        Ok(path) if path.exists() => println!("Service unit: {} (installed)", path.display()),
        Ok(path) => println!("Service unit: {} (not installed)", path.display()),
        Err(e) => println!("Service unit: unable to resolve ({})", e),
    }

    println!("{}", health_line(&origin_host_from_env()).await);
    print_what_is_missing().await;
    println!("{}", icon::status_line(&wenlan_core::config::data_root()));

    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_service_url_is_the_one_address_open_may_start() {
        use super::same_origin;
        let service = "http://127.0.0.1:7878";
        assert!(same_origin(service, "http://127.0.0.1:7878"));
        assert!(same_origin(service, "http://127.0.0.1:7878/"));
        assert!(same_origin(service, "http://localhost:7878"));
        assert!(same_origin(service, "http://[::1]:7878"));
        // Another port, another scheme or another computer is another daemon.
        assert!(!same_origin(service, "http://127.0.0.1:7979"));
        assert!(!same_origin(service, "https://127.0.0.1:7878"));
        assert!(!same_origin(service, "http://wenlan.example:7878"));
        assert!(!same_origin(
            "http://wenlan.example:7878",
            "http://other.example:7878"
        ));
        assert!(!same_origin(service, "not a url"));
    }

    use super::*;

    #[test]
    fn ux_cli_4_status_says_when_search_has_no_model() {
        use wenlan_types::responses::EmbeddingModelStatus::{Ready, Unavailable};
        assert_eq!(search_line(&Ready), None);
        let line = |reason: &str| {
            search_line(&Unavailable {
                reason: reason.into(),
            })
            .unwrap()
        };
        assert!(line("").contains("still loading"));
        assert!(
            line("could not load it. The first start downloads it from huggingface.co; check")
                .contains("could not be downloaded from huggingface.co")
        );
        let damaged = line("If the cached files are damaged, delete that cache directory");
        assert!(
            damaged.contains("delete that cache directory") && !damaged.contains("huggingface.co"),
            "{damaged}"
        );
    }

    #[test]
    fn local_daemon_url_keeps_validated_loopback_origin_exact() {
        assert_eq!(
            validate_local_daemon_url("https://localhost:17917").unwrap(),
            "https://localhost:17917"
        );
        assert_eq!(
            validate_local_daemon_url("http://127.0.0.2:17917").unwrap(),
            "http://127.0.0.2:17917"
        );
        assert_eq!(
            validate_local_daemon_url("http://[::1]:17917").unwrap(),
            "http://[::1]:17917"
        );
        assert!(validate_local_daemon_url("http://192.0.2.1:17917").is_err());
        assert!(validate_local_daemon_url("http://localhost:17917/path").is_err());
        assert_eq!(
            validate_local_daemon_url("http://localhost").unwrap(),
            "http://localhost"
        );
    }

    #[tokio::test]
    async fn lifecycle_http_client_does_not_follow_redirects() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_address = target.local_addr().unwrap();
        let redirect = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let redirect_address = redirect.local_addr().unwrap();
        let redirect_server = tokio::spawn(async move {
            let (mut stream, _) = redirect.accept().await.unwrap();
            let mut request = [0; 1024];
            let _ = stream.read(&mut request).await.unwrap();
            let response = format!(
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{target_address}/api/shutdown\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        });

        let client = lifecycle_http_client(std::time::Duration::from_secs(2)).unwrap();
        let response = client
            .post(format!("http://{redirect_address}/api/shutdown"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::TEMPORARY_REDIRECT);
        redirect_server.await.unwrap();
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), target.accept())
                .await
                .is_err()
        );
    }

    #[test]
    fn effective_systemd_registration_requires_an_explicit_matching_root() {
        let root = tempfile::tempdir().unwrap();
        let escaped = root.path().to_string_lossy().replace('\\', "\\\\");
        let properties = format!("Environment=\"WENLAN_DATA_DIR={escaped}\" RUST_LOG=info\nExecStart={{ path=/usr/bin/wenlan-server ; argv[]=/usr/bin/wenlan-server ; }}\nEnvironmentFiles=\n");
        assert!(verify_systemd_root(&properties, root.path()).is_ok());
        let other = tempfile::tempdir().unwrap();
        assert!(verify_systemd_root(&properties, other.path()).is_err());
        assert!(verify_systemd_root("Environment=RUST_LOG=info\n", root.path()).is_err());
        assert!(verify_systemd_root(
            &(properties.clone() + "EnvironmentFiles=/tmp/overrides\n"),
            root.path()
        )
        .is_err());
        assert!(verify_systemd_root(
            &(properties + "ExecStart=server --data-dir /other\n"),
            root.path()
        )
        .is_err());
    }

    #[tokio::test]
    async fn absent_daemon_is_measured_before_the_ownership_probe_deadline() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let root = tempfile::tempdir().unwrap();
        let result = request_daemon_shutdown_at(
            &format!("http://{address}"),
            Some(root.path()),
            &unproven_legacy,
        )
        .await
        .unwrap();
        assert!(matches!(result, DaemonShutdownRequest::NotRunning));
    }

    fn unproven_legacy() -> Result<u32> {
        Err(OwnershipRefusal("legacy daemon does not report its data root".into()).into())
    }

    /// Serves a legacy health body, then answers one shutdown POST with
    /// `answering_pid`. Returns whether the POST carried a root header.
    async fn legacy_daemon(listener: tokio::net::TcpListener, answering_pid: u32) -> bool {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let reply = |body: &str, extra: &str| {
            format!(
                "HTTP/1.1 200 OK\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        };
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 4096];
        let size = stream.read(&mut request).await.unwrap();
        assert!(String::from_utf8_lossy(&request[..size]).starts_with("GET /api/health "));
        let body = r#"{"status":"ok","db_initialized":true,"version":"0.20.3"}"#;
        stream.write_all(reply(body, "").as_bytes()).await.unwrap();
        drop(stream);
        let (mut stream, _) = listener.accept().await.unwrap();
        let size = stream.read(&mut request).await.unwrap();
        let post = String::from_utf8_lossy(&request[..size]).to_ascii_lowercase();
        assert!(post.starts_with("post /api/shutdown "));
        let header = format!("x-wenlan-process-id: {answering_pid}\r\n");
        stream
            .write_all(reply("shutting down", &header).as_bytes())
            .await
            .unwrap();
        post.contains("x-wenlan-expected-root")
    }

    #[tokio::test]
    async fn supervisor_proven_legacy_daemon_is_asked_to_shut_down() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(legacy_daemon(listener, 4242));
        let root = tempfile::tempdir().unwrap();
        let result =
            request_daemon_shutdown_at(&format!("http://{address}"), Some(root.path()), &|| {
                Ok(4242)
            })
            .await
            .unwrap();
        assert!(matches!(result, DaemonShutdownRequest::Requested(_)));
        assert!(
            !server.await.unwrap(),
            "a legacy daemon has no root to echo"
        );
    }

    #[tokio::test]
    async fn legacy_shutdown_from_another_process_is_an_error() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(legacy_daemon(listener, 7));
        let root = tempfile::tempdir().unwrap();
        let error =
            request_daemon_shutdown_at(&format!("http://{address}"), Some(root.path()), &|| {
                Ok(4242)
            })
            .await
            .err()
            .unwrap();
        assert!(error.to_string().contains("not the verified launchd job"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn legacy_health_refusal_gives_migration_guidance_without_posting() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            {
                let mut reader = tokio::io::BufReader::new(&mut stream);
                let mut request = String::new();
                assert!(reader.read_line(&mut request).await.unwrap() > 0);
                assert!(request.starts_with("GET /api/health "));
                loop {
                    let mut header = String::new();
                    assert!(reader.read_line(&mut header).await.unwrap() > 0);
                    if header == "\r\n" {
                        break;
                    }
                }
            }
            let body = r#"{"status":"ok","db_initialized":true,"version":"legacy"}"#;
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(200), listener.accept())
                    .await
                    .is_err()
            );
        });
        let root = tempfile::tempdir().unwrap();
        let error = request_daemon_shutdown_at(
            &format!("http://{address}"),
            Some(root.path()),
            &unproven_legacy,
        )
        .await
        .err()
        .unwrap();
        assert!(error.downcast_ref::<OwnershipRefusal>().is_some());
        assert!(error.to_string().contains("Legacy service upgrade"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn wrong_root_is_rejected_before_any_shutdown_request() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 4096];
            let size = stream.read(&mut request).await.unwrap();
            assert!(String::from_utf8_lossy(&request[..size]).starts_with("GET /api/health "));
            let body = r#"{"status":"ok","db_initialized":true,"version":"test","data_root_identity":"another-instance"}"#;
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(200), listener.accept())
                    .await
                    .is_err(),
                "wrong instance must never receive POST /api/shutdown"
            );
        });
        let root = tempfile::tempdir().unwrap();
        let result = request_daemon_shutdown_at(
            &format!("http://{address}"),
            Some(root.path()),
            &unproven_legacy,
        )
        .await;
        assert!(result.is_err());
        server.await.unwrap();
    }

    #[test]
    fn daemon_process_identity_observes_child_exit() {
        #[cfg(target_os = "windows")]
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/C", "ping -n 30 127.0.0.1 >NUL"])
            .spawn()
            .expect("spawn process identity test child");
        #[cfg(not(target_os = "windows"))]
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn process identity test child");

        let identity = DaemonProcessIdentity::capture(child.id());
        let mut system = sysinfo::System::new();
        assert!(identity.is_running(&mut system));

        child.kill().expect("kill process identity test child");
        child.wait().expect("reap process identity test child");
        // Windows can keep a terminated process visible in the enumeration
        // snapshot briefly after wait(); poll instead of racing one check.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while identity.is_running(&mut system) {
            assert!(
                std::time::Instant::now() < deadline,
                "child process still visible 10s after exit"
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn launchd_plist_keeps_stderr_in_the_data_root() {
        let data_root = Path::new("/tmp/wenlan-plist-test-root");
        let stderr_log = launchd_stderr_log_path(data_root);
        assert_eq!(
            stderr_log,
            Path::new("/tmp/wenlan-plist-test-root/logs/launchd-stderr.log")
        );
        let plist = build_launchd_plist(
            Path::new("/opt/wenlan/wenlan-server"),
            Path::new("/dev/null"),
            &stderr_log,
            "info",
            data_root,
        );
        assert!(plist.contains(
            "<key>StandardErrorPath</key>\n\t<string>/tmp/wenlan-plist-test-root/logs/launchd-stderr.log</string>"
        ));
        assert!(plist.contains("<key>StandardOutPath</key>\n\t<string>/dev/null</string>"));
        assert!(plist.contains(
            "<key>WENLAN_DATA_DIR</key>\n\t\t<string>/tmp/wenlan-plist-test-root</string>"
        ));
    }

    /// A plist as a user leaves it: an older binary path and stderr path, a
    /// tuning key the CLI knows nothing about, a `RUST_LOG` they changed, and
    /// an extra environment variable — with no `WENLAN_DATA_DIR`.
    #[cfg(target_os = "macos")]
    const USER_EDITED_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>com.wenlan.server</string>
	<key>ProgramArguments</key>
	<array>
		<string>/old/bin/wenlan-server</string>
	</array>
	<key>StandardErrorPath</key>
	<string>/old/root/logs/launchd-stderr.log</string>
	<key>ThrottleInterval</key>
	<integer>30</integer>
	<key>EnvironmentVariables</key>
	<dict>
		<key>RUST_LOG</key>
		<string>debug</string>
		<key>WENLAN_ENABLE_EDGE_GROUNDING_PROMOTE</key>
		<string>1</string>
	</dict>
</dict>
</plist>
"#;

    #[cfg(target_os = "macos")]
    fn plist_dict(rendered: &str) -> plist::Dictionary {
        match plist::Value::from_reader_xml(rendered.as_bytes()).expect("rendered plist parses") {
            plist::Value::Dictionary(root) => root,
            other => panic!("plist root is not a dictionary: {other:?}"),
        }
    }

    #[cfg(target_os = "macos")]
    fn plist_env(root: &plist::Dictionary) -> &plist::Dictionary {
        root.get("EnvironmentVariables")
            .and_then(plist::Value::as_dictionary)
            .expect("EnvironmentVariables dictionary")
    }

    #[cfg(target_os = "macos")]
    fn plist_string<'a>(dict: &'a plist::Dictionary, key: &str) -> Option<&'a str> {
        dict.get(key).and_then(plist::Value::as_string)
    }

    #[cfg(target_os = "macos")]
    fn merged_user_plist(explicit_data_root: Option<&Path>) -> plist::Dictionary {
        plist_dict(&launchd_plist_contents(
            Some(USER_EDITED_PLIST),
            Path::new("/new/bin/wenlan-server"),
            Path::new("/new/root/logs/launchd-stderr.log"),
            Path::new("/new/root"),
            explicit_data_root,
        ))
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn launchd_plist_without_an_existing_file_is_the_fresh_template() {
        let program = Path::new("/opt/wenlan/wenlan-server");
        let stderr_log = Path::new("/data/logs/launchd-stderr.log");
        let data_root = Path::new("/data");
        assert_eq!(
            launchd_plist_contents(None, program, stderr_log, data_root, Some(data_root)),
            build_launchd_plist(
                program,
                Path::new("/dev/null"),
                stderr_log,
                "info",
                data_root
            )
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn launchd_plist_merge_keeps_user_keys_and_updates_cli_owned_ones() {
        let root = merged_user_plist(None);
        let env = plist_env(&root);
        assert_eq!(
            plist_string(env, "WENLAN_ENABLE_EDGE_GROUNDING_PROMOTE"),
            Some("1"),
            "user environment variables survive re-registration"
        );
        assert_eq!(
            plist_string(env, "RUST_LOG"),
            Some("debug"),
            "a RUST_LOG the user changed is theirs"
        );
        assert_eq!(
            env.get("WENLAN_DATA_DIR"),
            None,
            "no default WENLAN_DATA_DIR is added when the CLI was not given one"
        );
        assert_eq!(
            root.get("ThrottleInterval")
                .and_then(plist::Value::as_signed_integer),
            Some(30),
            "unknown top-level keys survive"
        );
        assert_eq!(
            root.get("ProgramArguments")
                .and_then(plist::Value::as_array)
                .and_then(|args| args.first())
                .and_then(plist::Value::as_string),
            Some("/new/bin/wenlan-server"),
            "the program path is CLI-owned and moves with the binary"
        );
        assert_eq!(
            plist_string(&root, "StandardErrorPath"),
            Some("/new/root/logs/launchd-stderr.log")
        );
        assert_eq!(plist_string(&root, "StandardOutPath"), Some("/dev/null"));
        assert_eq!(plist_string(&root, "Label"), Some(SERVICE_LABEL));
        assert_eq!(
            root.get("KeepAlive")
                .and_then(plist::Value::as_dictionary)
                .and_then(|keep_alive| keep_alive.get("SuccessfulExit"))
                .and_then(plist::Value::as_boolean),
            Some(false)
        );
        assert_eq!(
            root.get("RunAtLoad").and_then(plist::Value::as_boolean),
            Some(true)
        );
        assert_eq!(
            root.get("Disabled").and_then(plist::Value::as_boolean),
            Some(true)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn launchd_plist_merge_writes_only_an_explicit_data_root() {
        let root = merged_user_plist(Some(Path::new("/explicit/root")));
        assert_eq!(
            plist_string(plist_env(&root), "WENLAN_DATA_DIR"),
            Some("/explicit/root")
        );
        assert_eq!(
            plist_string(plist_env(&root), "WENLAN_ENABLE_EDGE_GROUNDING_PROMOTE"),
            Some("1")
        );

        let pinned = USER_EDITED_PLIST.replace(
            "\t\t<key>RUST_LOG</key>",
            "\t\t<key>WENLAN_DATA_DIR</key>\n\t\t<string>/private/tmp/scratch</string>\n\t\t<key>RUST_LOG</key>",
        );
        let program = Path::new("/new/bin/wenlan-server");
        let stderr_log = Path::new("/new/root/logs/launchd-stderr.log");
        let data_root = Path::new("/new/root");
        let kept = plist_dict(&launchd_plist_contents(
            Some(&pinned),
            program,
            stderr_log,
            data_root,
            None,
        ));
        assert_eq!(
            plist_string(plist_env(&kept), "WENLAN_DATA_DIR"),
            Some("/private/tmp/scratch"),
            "an existing WENLAN_DATA_DIR is kept when the CLI was not given one"
        );
        let replaced = plist_dict(&launchd_plist_contents(
            Some(&pinned),
            program,
            stderr_log,
            data_root,
            Some(data_root),
        ));
        assert_eq!(
            plist_string(plist_env(&replaced), "WENLAN_DATA_DIR"),
            Some("/new/root"),
            "an explicit data root replaces the existing one"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn launchd_plist_merge_seeds_rust_log_and_replaces_an_unreadable_file() {
        let no_env = USER_EDITED_PLIST.replace(
            "\t<key>EnvironmentVariables</key>\n\t<dict>\n\t\t<key>RUST_LOG</key>\n\t\t<string>debug</string>\n\t\t<key>WENLAN_ENABLE_EDGE_GROUNDING_PROMOTE</key>\n\t\t<string>1</string>\n\t</dict>\n",
            "",
        );
        assert!(!no_env.contains("EnvironmentVariables"), "{no_env}");
        let program = Path::new("/new/bin/wenlan-server");
        let stderr_log = Path::new("/new/root/logs/launchd-stderr.log");
        let data_root = Path::new("/new/root");
        let seeded = plist_dict(&launchd_plist_contents(
            Some(&no_env),
            program,
            stderr_log,
            data_root,
            None,
        ));
        assert_eq!(plist_string(plist_env(&seeded), "RUST_LOG"), Some("info"));
        assert_eq!(plist_env(&seeded).get("WENLAN_DATA_DIR"), None);

        assert_eq!(
            launchd_plist_contents(
                Some("fake registered launch agent"),
                program,
                stderr_log,
                data_root,
                None
            ),
            build_launchd_plist(
                program,
                Path::new("/dev/null"),
                stderr_log,
                "info",
                data_root
            ),
            "a file that is not a plist has nothing to keep"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn install_reports_only_errors_written_after_it_started_the_daemon() {
        let dir = tempfile::tempdir().expect("tempdir");
        let daemon_log = dir.path().join("wenlan-server.log");
        let stderr_log = dir.path().join("launchd-stderr.log");
        std::fs::write(
            &daemon_log,
            "INFO wenlan-server v0.17.0\nERROR wenlan_server: stale failure\n",
        )
        .expect("write daemon log");
        let marks = DaemonLogMarks::at(daemon_log.clone(), stderr_log.clone());
        assert_eq!(
            marks.error_since(),
            None,
            "an error from an earlier run must not be blamed on this start"
        );
        std::fs::write(
            &stderr_log,
            "dyld[123]: Library not loaded: libonnxruntime.dylib\n",
        )
        .expect("write stderr log");
        assert_eq!(
            marks.error_since(),
            Some((
                stderr_log.clone(),
                "dyld[123]: Library not loaded: libonnxruntime.dylib".to_string()
            ))
        );
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&daemon_log)
            .expect("open daemon log");
        std::io::Write::write_all(
            &mut file,
            b"INFO wenlan-server v0.17.1\nERROR wenlan_server: fresh failure\n",
        )
        .expect("append");
        assert_eq!(
            marks.error_since(),
            Some((daemon_log, "ERROR wenlan_server: fresh failure".to_string())),
            "the daemon log's own error wins over launchd's stderr"
        );
    }

    #[test]
    fn first_health_note_says_how_long_it_waited_and_what_to_do() {
        let note = first_health_pending_note("http://127.0.0.1:7878/api/health");
        assert!(note.contains("after 10s"), "{note}");
        assert!(note.contains("210 MB embedding model"), "{note}");
        assert!(note.contains("`wenlan status`"), "{note}");
        assert!(note.contains("If it stays down"), "{note}");
    }

    #[test]
    fn a_start_that_fails_repeats_the_daemons_last_words() {
        let log = " INFO starting\nError: The library is newer. Upgrade Wenlan.\n";
        assert_eq!(
            last_words(log),
            Some("The library is newer. Upgrade Wenlan")
        );
        assert_eq!(last_words(" INFO starting\n"), None);
    }

    #[test]
    fn shutdown_request_declares_connection_close() {
        let client = reqwest::Client::builder()
            .build()
            .expect("build shutdown request test client");
        let request = build_shutdown_request(&client, "http://127.0.0.1:7878/api/shutdown")
            .build()
            .expect("build shutdown request");

        assert_eq!(
            request.headers().get(reqwest::header::CONNECTION),
            Some(&reqwest::header::HeaderValue::from_static("close"))
        );
    }
}
