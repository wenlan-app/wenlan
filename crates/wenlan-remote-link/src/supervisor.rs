// SPDX-License-Identifier: Apache-2.0
//! Daemon-owned process and reverse-transport supervisor.

use crate::remote_relay::reverse_peer::WriteRoute;
use crate::remote_relay::reverse_runtime::{self, ActiveReverse};
use crate::remote_relay::runtime::{self, McpKind, RenewalError};
use crate::remote_relay::shutdown::{is_zombie, refresh_identity_process, ProcessIdentity};
use crate::remote_relay::store::{Profile, Store, StoreError};
use crate::remote_relay::{disconnect, orphan, startup, RelayClient, RelayError, RELAY_ORIGIN};
use fs2::FileExt;
#[cfg(feature = "review-fixtures")]
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, Mutex, RwLock};
use tokio::task::JoinHandle;

#[derive(Debug, Clone)]
pub struct RemoteLinkConfig {
    pub store_dir: PathBuf,
    pub mcp_binary: PathBuf,
    pub daemon_origin_url: String,
}

/// Kept wire-compatible with the former desktop status event.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RemoteLinkStatus {
    Off,
    Starting,
    Connected {
        tunnel_url: Option<String>,
        relay_url: Option<String>,
    },
    Error {
        error: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum SupervisorError {
    #[error("Remote link profile is unavailable")]
    Profile,
    #[error("Remote link sidecar is unavailable")]
    Sidecar,
    #[error("Remote link is already owned by another daemon")]
    AlreadyRunning,
    #[error("Remote link shutdown is not confirmed")]
    Shutdown,
}

struct Control {
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<Result<(), SupervisorError>>>,
}

struct Shared {
    config: RemoteLinkConfig,
    relay_origin: String,
    review_child: Option<ReviewChild>,
    unowned_child_unconfirmed: AtomicBool,
    status: RwLock<RemoteLinkStatus>,
    active: RwLock<Option<ActiveLink>>,
    notice: Mutex<Option<RemoteLinkNotice>>,
    control: Mutex<Control>,
}

#[cfg(feature = "review-fixtures")]
pub struct ReviewChildCommand {
    pub executable: PathBuf,
    pub prefix_args: Vec<OsString>,
    pub append_mcp_args: bool,
    pub environment: Vec<(OsString, OsString)>,
    pub port_environment: Option<OsString>,
}

#[cfg(feature = "review-fixtures")]
type ReviewChild = ReviewChildCommand;
#[cfg(not(feature = "review-fixtures"))]
type ReviewChild = ();

#[derive(Clone)]
struct ActiveLink {
    profile: Profile,
    connection_id: String,
    query_port: u16,
}

/// One-shot notice for a remote connection that stopped unexpectedly.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RemoteLinkNotice {
    Stopped,
    Expired,
}

/// Owns the local MCP sidecars and the authenticated reverse relay connection.
#[derive(Clone)]
pub struct RemoteLinkSupervisor {
    shared: Arc<Shared>,
}

struct Sidecar {
    child: Child,
    // Holding the only write end open keeps the child alive. EOF means this
    // supervisor exited; the write end is not inherited by the child.
    _parent_liveness: ChildStdin,
    identity: ProcessIdentity,
    owner_file: PathBuf,
    port: u16,
}

struct Session {
    query: Sidecar,
    write: Option<Sidecar>,
    write_route: WriteRoute,
    write_retry: RetryBackoff,
    write_retry_at: Instant,
    reverse: ActiveReverse,
}

enum SessionEnd {
    Stopped,
    Retry(RenewalError),
}

impl RemoteLinkSupervisor {
    pub fn new(config: RemoteLinkConfig) -> Self {
        Self::build(config, configured_relay_origin())
    }

    #[cfg(feature = "review-fixtures")]
    pub fn new_with_review_relay(
        config: RemoteLinkConfig,
        relay_origin: &str,
    ) -> Result<Self, SupervisorError> {
        if !valid_review_relay_origin(relay_origin) {
            return Err(SupervisorError::Profile);
        }
        Ok(Self::build(config, relay_origin.to_owned()))
    }

    #[cfg(feature = "review-fixtures")]
    pub fn new_with_review_child(
        config: RemoteLinkConfig,
        relay_origin: &str,
        review_child: ReviewChildCommand,
    ) -> Result<Self, SupervisorError> {
        if !review_child.executable.is_file() {
            return Err(SupervisorError::Profile);
        }
        let mut supervisor = Self::new_with_review_relay(config, relay_origin)?;
        Arc::get_mut(&mut supervisor.shared)
            .expect("new supervisor must be uniquely owned")
            .review_child = Some(review_child);
        Ok(supervisor)
    }

    fn build(config: RemoteLinkConfig, relay_origin: String) -> Self {
        Self {
            shared: Arc::new(Shared {
                config,
                relay_origin,
                review_child: None,
                unowned_child_unconfirmed: AtomicBool::new(false),
                status: RwLock::new(RemoteLinkStatus::Off),
                active: RwLock::new(None),
                notice: Mutex::new(None),
                control: Mutex::new(Control {
                    stop: None,
                    task: None,
                }),
            }),
        }
    }

    /// Start from saved consent. A missing sidecar binary leaves access off
    /// until the caller reloads after installing/updating it.
    pub async fn start_from_saved_profile(&self) -> Result<(), SupervisorError> {
        let mut control = self.shared.control.lock().await;
        if control
            .task
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return Ok(());
        }
        control.task = None;
        control.stop = None;

        let store = Store::in_directory(self.shared.config.store_dir.clone());
        let profile = load_profile(store.clone()).await;
        if matches!(profile, Ok(ref profile) if startup::action(profile.as_ref(), crate::remote_relay::now_ms()) == startup::StartupAction::StayOff)
            && !owner_receipts_present(&self.shared.config.store_dir)
        {
            *self.shared.status.write().await = RemoteLinkStatus::Off;
            return Ok(());
        }
        let (stop_tx, stop_rx) = oneshot::channel();
        let shared = self.shared.clone();
        let task = tokio::spawn(async move {
            let mut stop_rx = stop_rx;
            let lock = match acquire_owner_lock_until_stopped(
                shared.config.store_dir.clone(),
                &shared,
                &mut stop_rx,
            )
            .await
            {
                Ok(Some(lock)) => lock,
                Ok(None) => {
                    *shared.status.write().await = RemoteLinkStatus::Off;
                    return Ok(());
                }
                Err(_) => {
                    *shared.status.write().await = RemoteLinkStatus::Error {
                        error: "Remote link ownership could not be acquired".into(),
                    };
                    return Err(SupervisorError::AlreadyRunning);
                }
            };
            let _owner_lock = lock;
            run_supervisor(shared, store, stop_rx).await
        });
        control.stop = Some(stop_tx);
        control.task = Some(task);
        Ok(())
    }

    /// Re-read profile changes after the desktop app saved them.
    pub async fn reload(&self) -> Result<(), SupervisorError> {
        self.stop().await?;
        self.start_from_saved_profile().await
    }

    pub async fn stop(&self) -> Result<(), SupervisorError> {
        self.stop_with_timeout(Duration::from_secs(15)).await
    }

    async fn stop_with_timeout(&self, join_limit: Duration) -> Result<(), SupervisorError> {
        // Serialize stop/reload through the join: no caller may report Off
        // while another caller's task still owns sidecars or the owner lock.
        let mut control = self.shared.control.lock().await;
        let stop = control.stop.take();
        if let Some(stop) = stop {
            let _ = stop.send(());
        }
        if let Some(mut task) = control.task.take() {
            match tokio::time::timeout(join_limit, &mut task).await {
                Ok(Ok(Ok(()))) => {}
                Ok(Ok(Err(SupervisorError::Shutdown))) => return Err(SupervisorError::Shutdown),
                // A completed start/reconnect failure owns no children. Let a
                // user reload it from saved state rather than wedging the UI.
                Ok(Ok(Err(_))) => {}
                Ok(Err(_)) => {
                    *self.shared.status.write().await = RemoteLinkStatus::Error {
                        error: SHUTDOWN_UNCONFIRMED.into(),
                    };
                    return Err(SupervisorError::Shutdown);
                }
                Err(_) => {
                    // Keep the JoinHandle so a later stop can retry confirmation.
                    control.task = Some(task);
                    return Err(SupervisorError::Shutdown);
                }
            }
        }
        control.stop = None;
        if matches!(&*self.shared.status.read().await, RemoteLinkStatus::Error { error } if error == SHUTDOWN_UNCONFIRMED)
        {
            if self
                .shared
                .unowned_child_unconfirmed
                .load(Ordering::Acquire)
            {
                return Err(SupervisorError::Shutdown);
            }
            let config = self.shared.config.clone();
            for owner_file in ["query-owner.json", "write-owner.json"] {
                if cleanup_orphan(&config, owner_file).await.is_err() {
                    return Err(SupervisorError::Shutdown);
                }
            }
        }
        *self.shared.status.write().await = RemoteLinkStatus::Off;
        Ok(())
    }

    /// The saved settings this supervisor starts from.
    pub fn store(&self) -> Store {
        Store::in_directory(self.shared.config.store_dir.clone())
    }

    pub async fn status(&self) -> RemoteLinkStatus {
        self.shared.status.read().await.clone()
    }

    /// Report whether the configured MCP executable currently exists.
    pub fn has_mcp_binary(&self) -> bool {
        self.shared.config.mcp_binary.is_file()
    }

    /// Probe both the active relay connection and its protected local backend.
    pub async fn test_connection(&self) -> Result<(), String> {
        let active = self
            .shared
            .active
            .read()
            .await
            .clone()
            .ok_or_else(|| "Remote link is not connected".to_owned())?;
        let client = relay_client(&self.shared.relay_origin)
            .map_err(|_| "Remote link is unavailable".to_owned())?;
        reverse_runtime::check_at(
            Store::in_directory(self.shared.config.store_dir.clone()),
            client,
            &active.profile,
            &active.connection_id,
        )
        .await
        .map_err(|_| "Remote link is unavailable".to_owned())?;
        runtime::verify_backend(active.query_port, &active.profile)
            .await
            .map_err(|_| "Remote link is unavailable".to_owned())
    }

    /// Return and clear a pending stopped/expired notice.
    pub async fn take_notice(&self) -> Option<RemoteLinkNotice> {
        self.shared.notice.lock().await.take()
    }
}

async fn run_supervisor(
    shared: Arc<Shared>,
    store: Store,
    mut stop: oneshot::Receiver<()>,
) -> Result<(), SupervisorError> {
    for owner_file in ["query-owner.json", "write-owner.json"] {
        if cleanup_orphan(&shared.config, owner_file).await.is_err() {
            *shared.status.write().await = RemoteLinkStatus::Error {
                error: SHUTDOWN_UNCONFIRMED.into(),
            };
            queue_notice(&shared, RemoteLinkNotice::Stopped).await;
            return Err(SupervisorError::Shutdown);
        }
    }
    if stop_requested(&mut stop) {
        *shared.status.write().await = RemoteLinkStatus::Off;
        return Ok(());
    }
    let mut read_attempt = 0u32;
    let profile = loop {
        tracing::info!("remote link profile read attempt starting");
        match load_profile(store.clone()).await {
            Ok(profile) => break profile,
            Err(_) => {
                *shared.status.write().await = RemoteLinkStatus::Error {
                    error: "Remote link settings could not be read".into(),
                };
                let delay = retry_delay(
                    read_attempt,
                    &RenewalError::Profile("profile read failed".into()),
                );
                read_attempt = read_attempt.saturating_add(1);
                tracing::warn!(
                    delay_ms = delay.as_millis() as u64,
                    "remote link profile read failed; retry scheduled"
                );
                tokio::select! { _ = tokio::time::sleep(delay) => {}, _ = &mut stop => return Ok(()) }
            }
        }
    };
    match startup::action(profile.as_ref(), crate::remote_relay::now_ms()) {
        startup::StartupAction::StayOff => {
            *shared.status.write().await = RemoteLinkStatus::Off;
            return Ok(());
        }
        startup::StartupAction::Disconnect => {
            let expired = profile
                .as_ref()
                .and_then(Profile::device)
                .is_some_and(|device| device.expires_at <= crate::remote_relay::now_ms());
            let revision = profile
                .as_ref()
                .map(|profile| profile.revision().to_owned());
            let store_for_prepare = store.clone();
            let plan = tokio::task::spawn_blocking(move || {
                disconnect::prepare(&store_for_prepare, revision.as_deref())
            })
            .await
            .map_err(|_| SupervisorError::Profile)?;
            let client =
                relay_client(&shared.relay_origin).map_err(|_| SupervisorError::Profile)?;
            if disconnect::finish(store, client, plan).await.is_err() {
                *shared.status.write().await = RemoteLinkStatus::Error {
                    error: "Remote link disconnect could not be confirmed".into(),
                };
                return Err(SupervisorError::Profile);
            }
            if expired {
                queue_notice(&shared, RemoteLinkNotice::Expired).await;
            }
            *shared.status.write().await = RemoteLinkStatus::Off;
            return Ok(());
        }
        startup::StartupAction::Resume => {}
    }
    if legacy_cleanup_permitted(&shared.config.store_dir) {
        let origin = shared.config.daemon_origin_url.clone();
        let legacy_cleanup =
            tokio::task::spawn_blocking(move || cleanup_legacy_sidecars(&origin)).await;
        if !matches!(legacy_cleanup, Ok(Ok(()))) {
            *shared.status.write().await = RemoteLinkStatus::Error {
                error: "An older remote MCP sidecar could not be stopped safely".into(),
            };
            queue_notice(&shared, RemoteLinkNotice::Stopped).await;
            return Err(SupervisorError::Shutdown);
        }
    }
    if !shared.config.mcp_binary.is_file() {
        *shared.status.write().await = RemoteLinkStatus::Off;
        return Ok(());
    }
    let mut retry = RetryBackoff::default();
    let mut terminal_error = None;
    loop {
        if stop_requested(&mut stop) {
            break;
        }
        *shared.status.write().await = RemoteLinkStatus::Starting;
        tracing::info!(
            attempt = u64::from(retry.attempt) + 1,
            "remote link connection attempt starting"
        );
        let startup_result = start_session(
            &shared.config,
            &shared.relay_origin,
            store.clone(),
            shared.review_child.as_ref(),
            &shared.unowned_child_unconfirmed,
            &mut stop,
        )
        .await;
        match startup_result {
            Ok(mut session) => {
                retry.connected();
                tracing::info!("remote link connection established");
                publish_active(&shared, &session).await;
                *shared.status.write().await = RemoteLinkStatus::Connected {
                    tunnel_url: None,
                    // The fixture transport stays invisible to user-facing status.
                    relay_url: Some(format!("{RELAY_ORIGIN}/mcp")),
                };
                let ended = monitor_session(&shared, &mut session, &mut stop).await;
                let failed_profile = session.reverse.profile.clone();
                *shared.active.write().await = None;
                let cleanup = cleanup_session(session).await;
                if cleanup.is_err() {
                    *shared.status.write().await = RemoteLinkStatus::Error {
                        error: SHUTDOWN_UNCONFIRMED.into(),
                    };
                    queue_notice(&shared, RemoteLinkNotice::Stopped).await;
                    terminal_error = Some(SupervisorError::Shutdown);
                    break;
                }
                match ended {
                    SessionEnd::Stopped => break,
                    SessionEnd::Retry(error) => {
                        if is_shutdown_error(&error) {
                            *shared.status.write().await = RemoteLinkStatus::Error {
                                error: SHUTDOWN_UNCONFIRMED.into(),
                            };
                            queue_notice(&shared, RemoteLinkNotice::Stopped).await;
                            terminal_error = Some(SupervisorError::Shutdown);
                            break;
                        }
                        if let Some(notice) = notice_for(&error, Some(&failed_profile)) {
                            queue_notice(&shared, notice).await;
                        }
                        let delay = retry.next(&error);
                        tracing::warn!(reason = %safe_error(&error), delay_ms = delay.as_millis() as u64, "remote link session failed; retry scheduled");
                        *shared.status.write().await = RemoteLinkStatus::Error {
                            error: safe_error(&error),
                        };
                        tokio::select! { _ = tokio::time::sleep(delay) => {}, _ = &mut stop => break }
                    }
                }
            }
            Err(error) => {
                if is_shutdown_error(&error) {
                    *shared.status.write().await = RemoteLinkStatus::Error {
                        error: SHUTDOWN_UNCONFIRMED.into(),
                    };
                    queue_notice(&shared, RemoteLinkNotice::Stopped).await;
                    terminal_error = Some(SupervisorError::Shutdown);
                    break;
                }
                if stop_requested(&mut stop) {
                    break;
                }
                if let Some(notice) = notice_for(&error, profile.as_ref()) {
                    queue_notice(&shared, notice).await;
                }
                if matches!(&error, RenewalError::Profile(message) if message == "MCP sidecar is unavailable")
                {
                    *shared.status.write().await = RemoteLinkStatus::Off;
                    break;
                }
                if matches!(error, RenewalError::Profile(ref message) if message.as_str() == StoreError::NotConfigured.to_string())
                {
                    *shared.status.write().await = RemoteLinkStatus::Off;
                    break;
                }
                *shared.status.write().await = RemoteLinkStatus::Error {
                    error: safe_error(&error),
                };
                let delay = retry.next(&error);
                tracing::warn!(reason = %safe_error(&error), delay_ms = delay.as_millis() as u64, "remote link connection attempt failed; retry scheduled");
                tokio::select! { _ = tokio::time::sleep(delay) => {}, _ = &mut stop => break }
            }
        }
    }
    if terminal_error.is_none() {
        *shared.status.write().await = RemoteLinkStatus::Off;
    }
    terminal_error.map_or(Ok(()), Err)
}

fn stop_requested(stop: &mut oneshot::Receiver<()>) -> bool {
    matches!(
        stop.try_recv(),
        Ok(()) | Err(oneshot::error::TryRecvError::Closed)
    )
}

async fn await_or_stop<F: std::future::Future>(
    stop: &mut oneshot::Receiver<()>,
    future: F,
) -> Option<F::Output> {
    tokio::select! {
        result = future => Some(result),
        _ = &mut *stop => None,
    }
}

async fn start_session(
    config: &RemoteLinkConfig,
    relay_origin: &str,
    store: Store,
    review_child: Option<&ReviewChild>,
    unowned_child_unconfirmed: &AtomicBool,
    stop: &mut oneshot::Receiver<()>,
) -> Result<Session, RenewalError> {
    let profile = load_profile(store.clone())
        .await
        .map_err(|error| RenewalError::Profile(error.to_string()))?
        .filter(Profile::enabled)
        .ok_or_else(|| RenewalError::Profile(StoreError::NotConfigured.to_string()))?;
    if !config.mcp_binary.is_file() {
        return Err(RenewalError::Profile("MCP sidecar is unavailable".into()));
    }
    let client = relay_client(relay_origin)?;
    cleanup_orphan(config, "query-owner.json").await?;
    cleanup_orphan(config, "write-owner.json").await?;
    if stop_requested(stop) {
        return Err(RenewalError::Relay(RelayError::Unavailable));
    }
    let query = spawn_sidecar(
        config,
        McpKind::Query,
        &profile,
        review_child,
        unowned_child_unconfirmed,
    )
    .await
    .inspect_err(|_| {
        tracing::warn!("remote link could not start query helper");
    })?;
    if stop_requested(stop) {
        return if stop_sidecar(query).await {
            Err(RenewalError::Relay(RelayError::Unavailable))
        } else {
            Err(shutdown_error())
        };
    }
    let query_ready = await_or_stop(
        stop,
        wait_for_backend(|| runtime::verify_backend_as(McpKind::Query, query.port, &profile)),
    )
    .await;
    match query_ready {
        Some(Ok(())) => {}
        Some(Err(error)) => {
            tracing::warn!("remote link query helper did not become ready");
            if !stop_sidecar(query).await {
                return Err(shutdown_error());
            }
            return Err(RenewalError::Relay(error));
        }
        None => {
            return if stop_sidecar(query).await {
                Err(RenewalError::Relay(RelayError::Unavailable))
            } else {
                Err(shutdown_error())
            };
        }
    }
    let write_route = WriteRoute::default();
    let mut write_retry = RetryBackoff::default();
    let mut write_retry_at = Instant::now();
    let write = if profile.write_enabled() {
        match spawn_sidecar(
            config,
            McpKind::Write,
            &profile,
            review_child,
            unowned_child_unconfirmed,
        )
        .await
        {
            Ok(sidecar) => {
                if stop_requested(stop) {
                    let write_stopped = stop_sidecar(sidecar).await;
                    let query_stopped = stop_sidecar(query).await;
                    if !write_stopped || !query_stopped {
                        return Err(shutdown_error());
                    }
                    return Err(RenewalError::Relay(RelayError::Unavailable));
                }
                let write_ready = await_or_stop(
                    stop,
                    wait_for_backend(|| {
                        runtime::verify_backend_as(McpKind::Write, sidecar.port, &profile)
                    }),
                )
                .await;
                match write_ready {
                    Some(Ok(())) => {
                        write_route.set(Some(sidecar.port));
                        write_retry.connected();
                        Some(sidecar)
                    }
                    Some(Err(error)) => {
                        let write_stopped = stop_sidecar(sidecar).await;
                        if !write_stopped {
                            let _ = stop_sidecar(query).await;
                            return Err(shutdown_error());
                        }
                        let error = RenewalError::Relay(error);
                        if !schedule_write_retry(
                            &write_route,
                            &mut write_retry,
                            &mut write_retry_at,
                            &error,
                        ) {
                            return Err(shutdown_error());
                        }
                        None
                    }
                    None => {
                        let write_stopped = stop_sidecar(sidecar).await;
                        let query_stopped = stop_sidecar(query).await;
                        if !write_stopped || !query_stopped {
                            return Err(shutdown_error());
                        }
                        return Err(RenewalError::Relay(RelayError::Unavailable));
                    }
                }
            }
            Err(error) => {
                if !schedule_write_retry(
                    &write_route,
                    &mut write_retry,
                    &mut write_retry_at,
                    &error,
                ) {
                    if !stop_sidecar(query).await {
                        return Err(shutdown_error());
                    }
                    return Err(error);
                }
                None
            }
        }
    } else {
        None
    };
    if stop_requested(stop) {
        let write_stopped = if let Some(write) = write {
            stop_sidecar(write).await
        } else {
            true
        };
        let query_stopped = stop_sidecar(query).await;
        if !write_stopped || !query_stopped {
            return Err(shutdown_error());
        }
        return Err(RenewalError::Relay(RelayError::Unavailable));
    }
    let active = match reverse_runtime::connect_at_until_stopped(
        store,
        client,
        profile,
        query.port,
        write_route.clone(),
        stop,
    )
    .await
    {
        Ok(Some(active)) => active,
        Ok(None) => {
            let write_stopped = if let Some(write) = write {
                stop_sidecar(write).await
            } else {
                true
            };
            let query_stopped = stop_sidecar(query).await;
            if !write_stopped || !query_stopped {
                return Err(shutdown_error());
            }
            return Err(RenewalError::Relay(RelayError::Unavailable));
        }
        Err(error) => {
            tracing::warn!("remote link reverse connection setup failed");
            let write_stopped = if let Some(write) = write {
                stop_sidecar(write).await
            } else {
                true
            };
            let query_stopped = stop_sidecar(query).await;
            if !write_stopped || !query_stopped {
                return Err(shutdown_error());
            }
            return Err(error);
        }
    };
    Ok(Session {
        query,
        write,
        write_route,
        write_retry,
        write_retry_at,
        reverse: active,
    })
}

async fn wait_for_backend<F, Fut>(mut probe: F) -> Result<(), RelayError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<(), RelayError>>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let result = tokio::time::timeout_at(deadline, probe()).await;
        match result {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(error)) if tokio::time::Instant::now() >= deadline => return Err(error),
            Err(_) => return Err(RelayError::Unavailable),
            Ok(Err(_)) => {
                tokio::time::sleep_until(
                    (tokio::time::Instant::now() + Duration::from_millis(100)).min(deadline),
                )
                .await
            }
        }
    }
}

async fn monitor_session(
    shared: &Shared,
    session: &mut Session,
    stop: &mut oneshot::Receiver<()>,
) -> SessionEnd {
    let started = Instant::now();
    let mut last_check = Instant::now();
    let mut renewal =
        crate::remote_relay::renewal::RenewalSchedule::new(SystemTime::now(), Instant::now());
    loop {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(5)) => {},
            _ = &mut *stop => return SessionEnd::Stopped,
        }
        if child_exited(&mut session.query.child).await {
            return SessionEnd::Retry(RenewalError::Relay(RelayError::Unavailable));
        }
        if session
            .write
            .as_mut()
            .is_some_and(|sidecar| child_exited_blocking(&mut sidecar.child))
        {
            session.write_route.set(None);
            let write = session.write.take().expect("write helper was observed");
            if !stop_sidecar(write).await {
                return SessionEnd::Retry(shutdown_error());
            }
            let error = RenewalError::Relay(RelayError::Unavailable);
            let _ = schedule_write_retry(
                &session.write_route,
                &mut session.write_retry,
                &mut session.write_retry_at,
                &error,
            );
        }
        if session.reverse.connection.is_finished() {
            return SessionEnd::Retry(RenewalError::Relay(RelayError::Unavailable));
        }
        let profile = session.reverse.profile.clone();
        if profile.write_enabled()
            && session.write.is_none()
            && Instant::now() >= session.write_retry_at
        {
            match start_write_helper(shared, session, stop).await {
                Ok(()) => {}
                Err(error) if is_shutdown_error(&error) => return SessionEnd::Retry(error),
                Err(_error) if stop_requested(stop) => return SessionEnd::Stopped,
                Err(error) => return SessionEnd::Retry(error),
            }
        }
        if stop_requested(stop) {
            return SessionEnd::Stopped;
        }
        if renewal.due(SystemTime::now(), Instant::now()) {
            let client = match relay_client(&shared.relay_origin) {
                Ok(client) => client,
                Err(error) => return SessionEnd::Retry(error),
            };
            match reverse_runtime::connect_at_until_stopped(
                Store::in_directory(shared.config.store_dir.clone()),
                client,
                profile.clone(),
                session.query.port,
                session.write_route.clone(),
                stop,
            )
            .await
            {
                Ok(Some(next)) => {
                    let old = std::mem::replace(&mut session.reverse, next);
                    publish_active(shared, session).await;
                    let _ = old.connection.shutdown().await;
                    renewal.succeeded(SystemTime::now(), Instant::now());
                }
                Ok(None) => return SessionEnd::Stopped,
                Err(
                    error @ RenewalError::Relay(
                        RelayError::Unavailable | RelayError::RateLimited { .. },
                    ),
                ) => {
                    let retry_after = match &error {
                        RenewalError::Relay(RelayError::RateLimited {
                            retry_after_seconds,
                        }) => retry_after_seconds.map(Duration::from_secs),
                        _ => None,
                    };
                    renewal.failed(SystemTime::now(), Instant::now(), retry_after);
                }
                Err(error) => return SessionEnd::Retry(error),
            }
        }
        if last_check.elapsed() >= Duration::from_secs(30) {
            last_check = Instant::now();
            let client = match relay_client(&shared.relay_origin) {
                Ok(client) => client,
                Err(error) => return SessionEnd::Retry(error),
            };
            if let Err(error) = reverse_runtime::check_at(
                Store::in_directory(shared.config.store_dir.clone()),
                client,
                &profile,
                session.reverse.connection.connection_id(),
            )
            .await
            {
                return SessionEnd::Retry(error);
            }
            if let Err(error) = runtime::verify_backend(session.query.port, &profile).await {
                return SessionEnd::Retry(RenewalError::Relay(error));
            }
        }
        if started.elapsed() >= Duration::from_secs(300) {
            // Stability is accounted by the owner loop; this branch only keeps
            // the monitoring future's elapsed clock bounded by ordinary use.
        }
    }
}

async fn start_write_helper(
    shared: &Shared,
    session: &mut Session,
    stop: &mut oneshot::Receiver<()>,
) -> Result<(), RenewalError> {
    let profile = session.reverse.profile.clone();
    let attempt = spawn_sidecar(
        &shared.config,
        McpKind::Write,
        &profile,
        shared.review_child.as_ref(),
        &shared.unowned_child_unconfirmed,
    )
    .await;
    let sidecar = match attempt {
        Ok(sidecar) => sidecar,
        Err(error) => {
            if !schedule_write_retry(
                &session.write_route,
                &mut session.write_retry,
                &mut session.write_retry_at,
                &error,
            ) {
                return Err(error);
            }
            tracing::warn!(reason = %safe_error(&error), "remote link write helper start failed; retry scheduled");
            return Ok(());
        }
    };
    if stop_requested(stop) {
        return if stop_sidecar(sidecar).await {
            Ok(())
        } else {
            Err(shutdown_error())
        };
    }
    let readiness = await_or_stop(
        stop,
        wait_for_backend(|| runtime::verify_backend_as(McpKind::Write, sidecar.port, &profile)),
    )
    .await;
    match readiness {
        Some(Ok(())) => {
            session.write_route.set(Some(sidecar.port));
            session.write = Some(sidecar);
            session.write_retry.connected();
            session.write_retry_at = Instant::now();
            tracing::info!("remote link write helper connected");
            Ok(())
        }
        Some(Err(error)) => {
            if !stop_sidecar(sidecar).await {
                return Err(shutdown_error());
            }
            let error = RenewalError::Relay(error);
            let _ = schedule_write_retry(
                &session.write_route,
                &mut session.write_retry,
                &mut session.write_retry_at,
                &error,
            );
            tracing::warn!(reason = %safe_error(&error), "remote link write helper did not become ready; retry scheduled");
            Ok(())
        }
        None => {
            if !stop_sidecar(sidecar).await {
                return Err(shutdown_error());
            }
            Ok(())
        }
    }
}

async fn publish_active(shared: &Shared, session: &Session) {
    *shared.active.write().await = Some(ActiveLink {
        profile: session.reverse.profile.clone(),
        connection_id: session.reverse.connection.connection_id().to_owned(),
        query_port: session.query.port,
    });
}

fn notice_for(error: &RenewalError, profile: Option<&Profile>) -> Option<RemoteLinkNotice> {
    match error {
        RenewalError::Relay(RelayError::Unauthorized)
            if profile
                .and_then(Profile::device)
                .is_some_and(|device| device.expires_at <= crate::remote_relay::now_ms()) =>
        {
            Some(RemoteLinkNotice::Expired)
        }
        _ => None,
    }
}

async fn queue_notice(shared: &Shared, notice: RemoteLinkNotice) {
    let mut pending = shared.notice.lock().await;
    if pending.is_none() {
        *pending = Some(notice);
    }
}

async fn child_exited(child: &mut Child) -> bool {
    child.try_wait().ok().flatten().is_some()
}

fn child_exited_blocking(child: &mut Child) -> bool {
    child.try_wait().ok().flatten().is_some()
}

async fn spawn_sidecar(
    config: &RemoteLinkConfig,
    kind: McpKind,
    profile: &Profile,
    review_child: Option<&ReviewChild>,
    unowned_child_unconfirmed: &AtomicBool,
) -> Result<Sidecar, RenewalError> {
    #[cfg(not(feature = "review-fixtures"))]
    let _ = review_child;
    if !valid_daemon_origin(&config.daemon_origin_url) {
        return Err(RenewalError::Profile("Daemon origin URL is invalid".into()));
    }
    let port = reserve_port().map_err(|_| RenewalError::Relay(RelayError::Unavailable))?;
    let args = if kind == McpKind::Query {
        runtime::mcp_args(&config.daemon_origin_url, port, profile)
    } else {
        runtime::write_mcp_args(&config.daemon_origin_url, port, profile)
    };
    #[cfg(feature = "review-fixtures")]
    let mut command = review_child.map_or_else(
        || Command::new(&config.mcp_binary),
        |review| Command::new(&review.executable),
    );
    #[cfg(not(feature = "review-fixtures"))]
    let mut command = Command::new(&config.mcp_binary);
    configure_mcp_environment(&mut command, config, profile).map_err(|_| {
        RenewalError::Profile("Remote MCP environment could not be isolated".into())
    })?;
    #[cfg(feature = "review-fixtures")]
    if let Some(review) = review_child {
        command.args(&review.prefix_args);
        for (key, value) in &review.environment {
            command.env(key, value);
        }
        if let Some(key) = &review.port_environment {
            command.env(key, port.to_string());
        }
    }
    #[cfg(feature = "review-fixtures")]
    if review_child.is_none_or(|review| review.append_mcp_args) {
        command.args(args);
    }
    #[cfg(not(feature = "review-fixtures"))]
    command.args(args);
    #[cfg(feature = "review-fixtures")]
    if review_child.is_none() {
        command.arg("--watch-parent-stdin");
    }
    #[cfg(not(feature = "review-fixtures"))]
    command.arg("--watch-parent-stdin");
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let child = command
        .spawn()
        .map_err(|_| RenewalError::Relay(RelayError::Unavailable))?;
    let mut child = child;
    let Some(parent_liveness) = child.stdin.take() else {
        return if discard_unowned_child(child).await {
            Err(RenewalError::Profile(
                "Remote sidecar parent pipe is unavailable".into(),
            ))
        } else {
            unowned_child_unconfirmed.store(true, Ordering::Release);
            Err(shutdown_error())
        };
    };
    let Some(pid) = child.id() else {
        return if discard_unowned_child(child).await {
            Err(RenewalError::Profile(
                "Remote sidecar process identity is unavailable".into(),
            ))
        } else {
            unowned_child_unconfirmed.store(true, Ordering::Release);
            Err(shutdown_error())
        };
    };
    let identity = capture_stable_identity(
        || ProcessIdentity::capture(pid),
        || child.try_wait().ok().flatten().is_some(),
    )
    .await;
    let Some(identity) = identity else {
        return if discard_unowned_child(child).await {
            Err(RenewalError::Profile(
                "Remote sidecar process identity is unavailable".into(),
            ))
        } else {
            unowned_child_unconfirmed.store(true, Ordering::Release);
            Err(shutdown_error())
        };
    };
    let owner_file = config.store_dir.join(if kind == McpKind::Query {
        "query-owner.json"
    } else {
        "write-owner.json"
    });
    if write_identity(&owner_file, &identity).is_err() {
        let sidecar = Sidecar {
            child,
            _parent_liveness: parent_liveness,
            identity,
            owner_file,
            port,
        };
        if stop_sidecar(sidecar).await {
            return Err(RenewalError::Profile(
                "Remote sidecar ownership could not be recorded".into(),
            ));
        }
        unowned_child_unconfirmed.store(true, Ordering::Release);
        return Err(shutdown_error());
    }
    Ok(Sidecar {
        child,
        _parent_liveness: parent_liveness,
        identity,
        owner_file,
        port,
    })
}

async fn capture_stable_identity(
    mut capture: impl FnMut() -> Option<ProcessIdentity>,
    mut child_exited: impl FnMut() -> bool,
) -> Option<ProcessIdentity> {
    let mut previous = None;
    for _ in 0..6 {
        let observed = capture();
        if observed.is_some() && observed == previous {
            return observed;
        }
        previous = observed;
        if child_exited() {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    None
}

fn configure_mcp_environment(
    command: &mut Command,
    config: &RemoteLinkConfig,
    profile: &Profile,
) -> io::Result<()> {
    command.env_clear();
    for key in ["PATH", "SYSTEMROOT", "WINDIR", "TEMP", "TMP", "TMPDIR"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let cache_dir = isolated_mcp_cache(&config.store_dir)?;
    command
        .env("WENLAN_REMOTE_MCP_TOKEN", profile.backend_token())
        .env("WENLAN_MCP_CACHE_DIR", cache_dir)
        // `wenlan_types::sessions::DIRECTORY_SURFACE_ENV`: this daemon leaves
        // out what a directory connection may not read.
        .env("WENLAN_DIRECTORY_SURFACE", "1")
        .env("WENLAN_NO_AUTOSTART", "1");
    for (key, value) in runtime::mcp_scope_env(profile) {
        command.env(key, value);
    }
    Ok(())
}

fn isolated_mcp_cache(store_dir: &Path) -> io::Result<PathBuf> {
    let path = store_dir.join("mcp-cache");
    match std::fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
        Ok(_) => return Err(io::Error::other("unsafe MCP cache path")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir(&path)?;
        }
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(path)
}

async fn discard_unowned_child(mut child: Child) -> bool {
    let _ = child.start_kill();
    matches!(
        tokio::time::timeout(Duration::from_secs(2), child.wait()).await,
        Ok(Ok(_))
    )
}

fn reserve_port() -> std::io::Result<u16> {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    Ok(listener.local_addr()?.port())
}

async fn cleanup_orphan(config: &RemoteLinkConfig, name: &str) -> Result<(), RenewalError> {
    let path = config.store_dir.join(name);
    let identity = match std::fs::symlink_metadata(&path) {
        Ok(metadata)
            if metadata.is_file()
                && !metadata.file_type().is_symlink()
                && metadata.len() <= 1024 =>
        {
            let bytes = std::fs::read(&path).map_err(|_| {
                RenewalError::Profile("Remote sidecar ownership is unreadable".into())
            })?;
            let identity: ProcessIdentity = serde_json::from_slice(&bytes)
                .map_err(|_| RenewalError::Profile("Remote sidecar ownership is invalid".into()))?;
            if !identity.is_valid() {
                return Err(RenewalError::Profile(
                    "Remote sidecar ownership is invalid".into(),
                ));
            }
            Some(identity)
        }
        Ok(_) => {
            return Err(RenewalError::Profile(
                "Remote sidecar ownership is unsafe".into(),
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => {
            return Err(RenewalError::Profile(
                "Remote sidecar ownership is unreadable".into(),
            ));
        }
    };
    if let Some(identity) = identity {
        let expected = identity.identity_key();
        let policy_identity = identity.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            orphan::cleanup(
                true,
                &expected,
                || {
                    let pid = sysinfo::Pid::from_u32(policy_identity.pid);
                    let mut system = sysinfo::System::new();
                    refresh_identity_process(&mut system, pid);
                    match system.process(pid) {
                        None => orphan::Observation::Gone,
                        Some(process) if is_zombie(process) => orphan::Observation::Gone,
                        Some(process) => ProcessIdentity::from_process(pid.as_u32(), process)
                            .map(|observed| orphan::Observation::Identity(observed.identity_key()))
                            .unwrap_or(orphan::Observation::Unknown),
                    }
                },
                |_| policy_identity.kill_if_same_blocking(),
                || std::thread::sleep(Duration::from_millis(50)),
            )
        })
        .await
        .map_err(|_| {
            RenewalError::Profile("An earlier remote sidecar could not be confirmed stopped".into())
        })?;
        if !outcome.confirmed() {
            return Err(RenewalError::Profile(
                "An earlier remote sidecar is still running".into(),
            ));
        }
        remove_identity_if_matches(&path, &identity);
    }
    Ok(())
}

fn owner_receipts_present(store_dir: &Path) -> bool {
    ["query-owner.json", "write-owner.json"].iter().any(|name| {
        match std::fs::symlink_metadata(store_dir.join(name)) {
            Ok(_) => true,
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        }
    })
}

async fn cleanup_session(mut session: Session) -> Result<(), ()> {
    let reverse_stopped = session.reverse.connection.shutdown().await.is_ok();
    let write_stopped = if let Some(write) = session.write.take() {
        stop_sidecar(write).await
    } else {
        true
    };
    let query_stopped = stop_sidecar(session.query).await;
    if reverse_stopped && write_stopped && query_stopped {
        Ok(())
    } else {
        Err(())
    }
}

async fn stop_sidecar(mut sidecar: Sidecar) -> bool {
    let _ = sidecar.child.start_kill();
    let stopped = confirm_child_exit(&mut sidecar.child, Duration::from_secs(2)).await;
    if stopped {
        remove_identity_if_matches(&sidecar.owner_file, &sidecar.identity);
    }
    stopped
}

async fn confirm_child_exit(child: &mut Child, limit: Duration) -> bool {
    confirm_exit(async { child.wait().await.map(|_| ()) }, limit).await
}

async fn confirm_exit<T, E>(
    result: impl std::future::Future<Output = Result<T, E>>,
    limit: Duration,
) -> bool {
    matches!(tokio::time::timeout(limit, result).await, Ok(Ok(_)))
}

fn remove_identity_if_matches(path: &Path, identity: &ProcessIdentity) {
    let current = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ProcessIdentity>(&bytes).ok());
    if current.as_ref() == Some(identity) {
        let _ = std::fs::remove_file(path);
    }
}

fn write_identity(path: &Path, identity: &ProcessIdentity) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(identity).map_err(std::io::Error::other)?;
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {}
        Ok(_) => return Err(std::io::Error::other("unsafe ownership receipt")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("missing parent"))?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        staged
            .as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    staged.write_all(&bytes)?;
    staged.as_file().sync_all()?;
    staged.persist(path).map_err(|error| error.error)?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(())
}

fn acquire_owner_lock(directory: &Path) -> std::io::Result<File> {
    std::fs::create_dir_all(directory)?;
    let metadata = std::fs::symlink_metadata(directory)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(std::io::Error::other("unsafe profile directory"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))?;
    }
    let path = directory.join("daemon.lock");
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(std::io::Error::other("unsafe daemon lock"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.try_lock_exclusive()?;
    Ok(file)
}

async fn acquire_owner_lock_until_stopped(
    directory: PathBuf,
    shared: &Shared,
    stop: &mut oneshot::Receiver<()>,
) -> std::io::Result<Option<File>> {
    let mut delay = Duration::from_millis(100);
    loop {
        let directory_for_attempt = directory.clone();
        match tokio::task::spawn_blocking(move || acquire_owner_lock(&directory_for_attempt)).await
        {
            Ok(Ok(lock)) => return Ok(Some(lock)),
            Ok(Err(error)) if is_owner_lock_contention(&error) => {
                *shared.status.write().await = RemoteLinkStatus::Error {
                    error: "Remote link is already active in another daemon".into(),
                };
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {},
                    _ = &mut *stop => return Ok(None),
                }
                delay = (delay * 2).min(Duration::from_secs(1));
            }
            Ok(Err(error)) => return Err(error),
            Err(_) => return Err(io::Error::other("owner lock task failed")),
        }
    }
}

fn valid_daemon_origin(value: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(value) else {
        return false;
    };
    let loopback = url
        .host_str()
        .and_then(|host| {
            host.parse::<std::net::IpAddr>().ok().or_else(|| {
                host.strip_prefix('[')?
                    .strip_suffix(']')?
                    .parse::<std::net::IpAddr>()
                    .ok()
            })
        })
        .is_some_and(|ip| ip.is_loopback());
    url.scheme() == "http"
        && loopback
        && url.port().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && (url.path() == "/" || url.path().is_empty())
        && url.query().is_none()
        && url.fragment().is_none()
}

fn is_owner_lock_contention(error: &io::Error) -> bool {
    if error.kind() == io::ErrorKind::WouldBlock {
        return true;
    }
    #[cfg(windows)]
    {
        error.raw_os_error() == Some(33) // ERROR_LOCK_VIOLATION
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn relay_client(origin: &str) -> Result<RelayClient, RenewalError> {
    if origin == RELAY_ORIGIN {
        return RelayClient::new().map_err(Into::into);
    }
    #[cfg(any(debug_assertions, feature = "review-fixtures"))]
    if valid_review_relay_origin(origin) {
        let url = reqwest::Url::parse(origin).map_err(|_| RelayError::InvalidInput)?;
        return RelayClient::build(url, false).map_err(Into::into);
    }
    Err(RenewalError::Relay(RelayError::InvalidInput))
}

#[cfg(any(debug_assertions, feature = "review-fixtures"))]
fn valid_review_relay_origin(value: &str) -> bool {
    let Some(port) = value.strip_prefix("http://127.0.0.1:") else {
        return false;
    };
    if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(value) else {
        return false;
    };
    url.scheme() == "http"
        && url.host_str() == Some("127.0.0.1")
        && url.port().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && (url.path() == "/" || url.path().is_empty())
        && url.query().is_none()
        && url.fragment().is_none()
}

fn release_relay_origin() -> String {
    RELAY_ORIGIN.to_owned()
}

#[cfg(debug_assertions)]
fn configured_relay_origin() -> String {
    std::env::var("WENLAN_DEV_RELAY_ORIGIN")
        .ok()
        .filter(|value| valid_review_relay_origin(value))
        .unwrap_or_else(release_relay_origin)
}

#[cfg(not(debug_assertions))]
fn configured_relay_origin() -> String {
    release_relay_origin()
}

/// Remove processes left by the former desktop-owned supervisor. The old
/// supervisor used only ports 18080 through 18083; the daemon chooses ephemeral
/// ports, so this startup-only sweep cannot match a new daemon sidecar.
fn cleanup_legacy_sidecars(expected_origin: &str) -> std::io::Result<()> {
    let mut system = sysinfo::System::new();
    system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let targets: Vec<_> = system
        .processes()
        .iter()
        .filter_map(|(pid, process)| {
            legacy_sidecar_port(process, expected_origin).map(|port| {
                (
                    pid.as_u32(),
                    process.start_time(),
                    port,
                    process.exe().map(Path::to_path_buf),
                    process
                        .cmd()
                        .iter()
                        .map(|arg| arg.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                )
            })
        })
        .collect();
    for (pid, started_at, _, executable, args) in targets {
        if started_at == 0 {
            return Err(std::io::Error::other("unmeasured legacy process"));
        }
        let pid = sysinfo::Pid::from_u32(pid);
        system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        let Some(process) = system.process(pid) else {
            continue;
        };
        if process.start_time() != started_at
            || process.exe().map(Path::to_path_buf) != executable
            || process
                .cmd()
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                != args
        {
            continue;
        }
        if !process.kill() {
            return Err(std::io::Error::other("legacy sidecar stop unconfirmed"));
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
            if system
                .process(pid)
                .is_none_or(|current| current.start_time() != started_at || is_zombie(current))
            {
                break;
            }
            if Instant::now() >= deadline {
                return Err(std::io::Error::other("legacy sidecar stop unconfirmed"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    Ok(())
}

fn legacy_cleanup_permitted(store_dir: &Path) -> bool {
    let overridden = std::env::var_os("WENLAN_REMOTE_LINK_DIR").is_some()
        || std::env::var_os("WENLAN_REMOTE_STORE_DIR").is_some()
        || (cfg!(debug_assertions) && std::env::var_os("WENLAN_DEV_STATE_DIR").is_some());
    legacy_cleanup_permitted_with_overrides(store_dir, overridden)
}

fn legacy_cleanup_permitted_with_overrides(store_dir: &Path, overridden: bool) -> bool {
    if cfg!(feature = "review-fixtures") {
        return false;
    }
    if overridden {
        return false;
    }
    Store::current_directory().is_ok_and(|current| current == store_dir)
}

fn legacy_sidecar_port(process: &sysinfo::Process, expected_origin: &str) -> Option<u16> {
    let executable = process
        .exe()?
        .file_name()?
        .to_string_lossy()
        .to_ascii_lowercase();
    let args: Vec<String> = process
        .cmd()
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    legacy_sidecar_command(&executable, &args, expected_origin)
}

fn legacy_sidecar_command(executable: &str, args: &[String], expected_origin: &str) -> Option<u16> {
    if executable != "wenlan-mcp" && executable != "wenlan-mcp.exe" {
        return None;
    }
    if !args.iter().any(|arg| arg == "serve")
        || flag_value(args, "--host").is_none_or(|value| value != "127.0.0.1")
        || !matches!(
            flag_value(args, "--agent-name"),
            Some("remote-mcp" | "web-ai")
        )
    {
        return None;
    }
    let port = flag_value(args, "--port")?.parse::<u16>().ok()?;
    if !(18080..=18083).contains(&port) {
        return None;
    }
    let origin = flag_value(args, "--origin-url")?;
    (valid_daemon_origin(origin) && origin == expected_origin).then_some(port)
}

fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
}

async fn load_profile(store: Store) -> Result<Option<Profile>, StoreError> {
    tokio::task::spawn_blocking(move || store.load())
        .await
        .map_err(|_| StoreError::Storage)?
}

#[derive(Default)]
struct RetryBackoff {
    attempt: u32,
}

impl RetryBackoff {
    fn connected(&mut self) {
        self.attempt = 0;
    }

    fn next(&mut self, error: &RenewalError) -> Duration {
        let delay = retry_delay(self.attempt, error);
        self.attempt = self.attempt.saturating_add(1);
        delay
    }
}

fn schedule_write_retry(
    route: &WriteRoute,
    retry: &mut RetryBackoff,
    retry_at: &mut Instant,
    error: &RenewalError,
) -> bool {
    route.set(None);
    if is_shutdown_error(error) {
        return false;
    }
    *retry_at = Instant::now() + retry.next(error);
    true
}

fn retry_delay(attempt: u32, error: &RenewalError) -> Duration {
    let retry_after = match error {
        RenewalError::Relay(RelayError::RateLimited {
            retry_after_seconds,
        }) => Duration::from_secs(retry_after_seconds.unwrap_or(0)),
        _ => Duration::ZERO,
    };
    let base_ms = 1000_u64
        .saturating_mul(1_u64 << attempt.min(9))
        .min(300_000);
    let mut random = [0u8; 2];
    let _ = getrandom::getrandom(&mut random);
    let percent = 80 + u64::from(u16::from_le_bytes(random)) % 41;
    let backoff = Duration::from_millis((base_ms * percent / 100).min(300_000));
    backoff.max(retry_after)
}

fn safe_error(error: &RenewalError) -> String {
    match error {
        RenewalError::Profile(message) if message.contains("shutdown is not confirmed") => {
            SHUTDOWN_UNCONFIRMED.into()
        }
        RenewalError::Relay(RelayError::Unauthorized) => "Remote link authorization expired".into(),
        RenewalError::Relay(RelayError::InvalidInput | RelayError::InvalidResponse) => {
            "Remote link configuration is invalid".into()
        }
        RenewalError::Profile(_) => "Remote link settings could not be read".into(),
        _ => "Remote link is reconnecting".into(),
    }
}

const SHUTDOWN_UNCONFIRMED: &str = "Remote link shutdown is not confirmed";

fn shutdown_error() -> RenewalError {
    RenewalError::Profile("Remote link shutdown is not confirmed".into())
}

fn is_shutdown_error(error: &RenewalError) -> bool {
    matches!(error, RenewalError::Profile(message) if message.contains("shutdown is not confirmed"))
}

#[cfg(test)]
mod tests {
    use super::{
        legacy_sidecar_command, notice_for, retry_delay, valid_daemon_origin, RemoteLinkConfig,
        RemoteLinkNotice, RemoteLinkStatus, RemoteLinkSupervisor, SHUTDOWN_UNCONFIRMED,
    };
    use crate::remote_relay::runtime::RenewalError;
    use crate::remote_relay::store::Store;
    use crate::remote_relay::RelayError;
    use std::path::PathBuf;

    fn old_command(port: &str) -> Vec<String> {
        [
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            port,
            "--origin-url",
            "http://127.0.0.1:7878",
            "--agent-name",
            "remote-mcp",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    }

    #[test]
    fn daemon_origin_must_be_a_loopback_http_origin() {
        assert!(valid_daemon_origin("http://127.0.0.1:7878"));
        assert!(valid_daemon_origin("http://[::1]:7878"));
        assert!(!valid_daemon_origin("http://[2001:db8::1]:7878"));
        assert!(!valid_daemon_origin("http://localhost:7878/"));
        assert!(!valid_daemon_origin("http://0.0.0.0:7878"));
        assert!(!valid_daemon_origin("https://127.0.0.1:7878"));
        assert!(!valid_daemon_origin("http://example.com:7878"));
        assert!(!valid_daemon_origin("http://127.0.0.1:7878/path"));
    }

    #[test]
    fn owner_lock_contention_recognizes_would_block() {
        assert!(super::is_owner_lock_contention(&std::io::Error::from(
            std::io::ErrorKind::WouldBlock
        )));
    }

    #[cfg(windows)]
    #[test]
    fn owner_lock_contention_recognizes_windows_lock_violation() {
        assert!(super::is_owner_lock_contention(
            &std::io::Error::from_raw_os_error(33)
        ));
    }

    #[test]
    fn legacy_cleanup_only_accepts_old_exact_local_mcp_launches() {
        let args = old_command("18080");
        assert_eq!(
            legacy_sidecar_command("wenlan-mcp", &args, "http://127.0.0.1:7878"),
            Some(18080)
        );
        assert_eq!(
            legacy_sidecar_command("wenlan-mcp.exe", &args, "http://127.0.0.1:7878"),
            Some(18080)
        );
        assert_eq!(
            legacy_sidecar_command("other", &args, "http://127.0.0.1:7878"),
            None
        );
        assert_eq!(
            legacy_sidecar_command("wenlan-mcp", &old_command("18084"), "http://127.0.0.1:7878"),
            None
        );
        assert_eq!(
            legacy_sidecar_command("wenlan-mcp", &args, "http://127.0.0.1:17917"),
            None
        );
        let mut remote = args.clone();
        remote[6] = "http://192.168.1.3:7878".into();
        assert_eq!(
            legacy_sidecar_command("wenlan-mcp", &remote, "http://127.0.0.1:7878"),
            None
        );
        let mut not_local = args;
        not_local[2] = "0.0.0.0".into();
        assert_eq!(
            legacy_sidecar_command("wenlan-mcp", &not_local, "http://127.0.0.1:7878"),
            None
        );
    }

    #[test]
    fn legacy_sweep_is_disabled_for_explicit_scratch_store_paths() {
        let scratch = tempfile::tempdir().unwrap();
        assert!(!super::legacy_cleanup_permitted(scratch.path()));
    }

    #[test]
    fn legacy_sweep_stays_off_when_store_override_matches_default_directory() {
        let default = dirs::home_dir()
            .unwrap()
            .join(".config")
            .join("wenlan-mcp")
            .join("relay-v1");
        assert!(!super::legacy_cleanup_permitted_with_overrides(
            &default, true
        ));
    }

    #[test]
    fn reconnect_delay_grows_and_stays_at_five_minutes() {
        let error = RenewalError::Relay(RelayError::Unavailable);
        for (attempt, min, max) in [(0, 800, 1200), (1, 1600, 2400), (2, 3200, 4800)] {
            let delay = retry_delay(attempt, &error).as_millis();
            assert!((min..=max).contains(&delay), "attempt {attempt}: {delay}ms");
        }
        for attempt in [8, 9, u32::MAX] {
            let delay = retry_delay(attempt, &error);
            assert!(delay <= std::time::Duration::from_secs(300));
            assert!(delay >= std::time::Duration::from_millis(204_800));
        }
        let limited = RenewalError::Relay(RelayError::RateLimited {
            retry_after_seconds: Some(450),
        });
        assert!(retry_delay(0, &limited) >= std::time::Duration::from_secs(450));
    }

    #[test]
    fn a_connected_session_resets_prior_failures_before_a_socket_reset() {
        let error = RenewalError::Relay(RelayError::Unavailable);
        let mut retry = super::RetryBackoff::default();
        for _ in 0..8 {
            retry.next(&error);
        }
        assert!(retry.next(&error) >= std::time::Duration::from_secs(200));
        retry.connected();
        let delay = retry.next(&error);
        assert!(
            (std::time::Duration::from_millis(800)..=std::time::Duration::from_millis(1200))
                .contains(&delay)
        );
    }

    #[test]
    fn transient_write_helper_failures_are_retryable_but_unconfirmed_shutdown_is_terminal() {
        let route = super::WriteRoute::default();
        route.set(Some(18_080));
        let mut retry = super::RetryBackoff::default();
        let mut retry_at = std::time::Instant::now();
        let transient = RenewalError::Relay(RelayError::Unavailable);
        assert!(super::schedule_write_retry(
            &route,
            &mut retry,
            &mut retry_at,
            &transient,
        ));
        assert_eq!(route.get(), None);
        assert!(retry_at > std::time::Instant::now());
        route.set(Some(18_080));
        let shutdown = RenewalError::Profile("Remote link shutdown is not confirmed".into());
        assert!(!super::schedule_write_retry(
            &route,
            &mut retry,
            &mut retry_at,
            &shutdown,
        ));
        assert_eq!(route.get(), None);
    }

    #[test]
    fn release_relay_origin_ignores_dev_override() {
        if std::env::var_os("WENLAN_TEST_RELEASE_ORIGIN_CHILD").is_some() {
            assert_eq!(super::release_relay_origin(), super::RELAY_ORIGIN);
            #[cfg(not(debug_assertions))]
            assert_eq!(super::configured_relay_origin(), super::RELAY_ORIGIN);
            return;
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "supervisor::tests::release_relay_origin_ignores_dev_override",
            ])
            .env("WENLAN_TEST_RELEASE_ORIGIN_CHILD", "1")
            .env("WENLAN_DEV_RELAY_ORIGIN", "http://127.0.0.1:12345")
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    #[cfg(debug_assertions)]
    fn development_relay_override_is_strictly_loopback() {
        assert!(super::valid_review_relay_origin("http://127.0.0.1:12345"));
        for invalid in [
            "http://localhost:12345",
            "http://127.0.0.2:12345",
            "https://127.0.0.1:12345",
            "http://127.0.0.1:12345/path",
            "http://127.0.0.1:12345?x=1",
            "http://user@127.0.0.1:12345",
            "http://127.0.0.1",
            "http://127.1:12345",
        ] {
            assert!(!super::valid_review_relay_origin(invalid), "{invalid}");
        }
    }

    #[test]
    fn notices_are_only_created_for_terminal_connection_failures() {
        let transient = RenewalError::Relay(RelayError::Unavailable);
        assert_eq!(notice_for(&transient, None), None);
        let unauthorized = RenewalError::Relay(RelayError::Unauthorized);
        assert_eq!(notice_for(&unauthorized, None), None);
    }

    #[test]
    fn wire_status_keeps_the_existing_frontend_shape() {
        assert_eq!(
            serde_json::to_string(&RemoteLinkStatus::Off).unwrap(),
            r#"{"status":"off"}"#
        );
        assert_eq!(
            serde_json::to_string(&RemoteLinkStatus::Connected {
                tunnel_url: None,
                relay_url: None
            })
            .unwrap(),
            r#"{"status":"connected","tunnel_url":null,"relay_url":null}"#
        );
    }

    fn supervisor() -> RemoteLinkSupervisor {
        RemoteLinkSupervisor::new(RemoteLinkConfig {
            store_dir: std::env::temp_dir().join("wenlan-remote-link-supervisor-test"),
            mcp_binary: std::env::temp_dir().join("missing-wenlan-mcp"),
            daemon_origin_url: "http://127.0.0.1:17917".into(),
        })
    }

    #[tokio::test]
    async fn concurrent_stops_remain_serialized_until_the_owned_task_finishes() {
        let supervisor = supervisor();
        *supervisor.shared.status.write().await = RemoteLinkStatus::Connected {
            tunnel_url: None,
            relay_url: None,
        };
        let (stop_tx, _stop_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async {
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            Ok::<(), super::SupervisorError>(())
        });
        {
            let mut control = supervisor.shared.control.lock().await;
            control.stop = Some(stop_tx);
            control.task = Some(task);
        }
        let first = {
            let supervisor = supervisor.clone();
            tokio::spawn(async move {
                supervisor
                    .stop_with_timeout(std::time::Duration::from_secs(2))
                    .await
            })
        };
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        let second = {
            let supervisor = supervisor.clone();
            tokio::spawn(async move {
                supervisor
                    .stop_with_timeout(std::time::Duration::from_secs(2))
                    .await
            })
        };
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(matches!(
            supervisor.status().await,
            RemoteLinkStatus::Connected { .. }
        ));
        first.await.unwrap().unwrap();
        second.await.unwrap().unwrap();
        assert_eq!(supervisor.status().await, RemoteLinkStatus::Off);
    }

    #[tokio::test]
    async fn stop_timeout_retains_the_join_handle_for_a_later_confirmation() {
        let supervisor = supervisor();
        *supervisor.shared.status.write().await = RemoteLinkStatus::Connected {
            tunnel_url: None,
            relay_url: None,
        };
        let (stop_tx, _stop_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            Ok::<(), super::SupervisorError>(())
        });
        {
            let mut control = supervisor.shared.control.lock().await;
            control.stop = Some(stop_tx);
            control.task = Some(task);
        }
        assert!(matches!(
            supervisor
                .stop_with_timeout(std::time::Duration::from_millis(1))
                .await,
            Err(super::SupervisorError::Shutdown)
        ));
        assert!(supervisor.shared.control.lock().await.task.is_some());
        supervisor
            .stop_with_timeout(std::time::Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(supervisor.status().await, RemoteLinkStatus::Off);
        assert_ne!(SHUTDOWN_UNCONFIRMED, "");
    }

    #[tokio::test]
    async fn retry_stop_rechecks_owned_receipts_after_the_task_was_consumed() {
        let directory = tempfile::tempdir().unwrap();
        let store_dir = directory.path().join("profile");
        std::fs::create_dir(&store_dir).unwrap();
        let config = RemoteLinkConfig {
            store_dir: store_dir.clone(),
            mcp_binary: directory.path().join("missing-mcp"),
            daemon_origin_url: "http://127.0.0.1:17917".into(),
        };
        let receipt = store_dir.join("query-owner.json");
        super::write_identity(
            &receipt,
            &super::ProcessIdentity {
                pid: u32::MAX,
                started_at: 1,
                executable: "/nonexistent".into(),
                args_fingerprint: "a".repeat(64),
            },
        )
        .unwrap();
        let supervisor = RemoteLinkSupervisor::new(config);
        *supervisor.shared.status.write().await = RemoteLinkStatus::Error {
            error: SHUTDOWN_UNCONFIRMED.into(),
        };

        supervisor.stop().await.unwrap();

        assert_eq!(supervisor.status().await, RemoteLinkStatus::Off);
        assert!(!receipt.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn startup_reaps_matching_receipt_and_ignores_reused_identity() {
        for matches in [true, false] {
            let directory = tempfile::tempdir().unwrap();
            let store_dir = directory.path().join("profile");
            std::fs::create_dir(&store_dir).unwrap();
            let mut child = tokio::process::Command::new("/bin/sleep")
                .arg("60")
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            // A child just spawned may still be starting, so one read can miss it.
            let pid = child.id().unwrap();
            let mut identity = super::capture_stable_identity(
                || super::ProcessIdentity::capture(pid),
                || child.try_wait().ok().flatten().is_some(),
            )
            .await
            .unwrap();
            if !matches {
                identity.started_at += 1;
            }
            let receipt = store_dir.join("query-owner.json");
            super::write_identity(&receipt, &identity).unwrap();
            let supervisor = RemoteLinkSupervisor::new(RemoteLinkConfig {
                store_dir,
                mcp_binary: directory.path().join("missing"),
                daemon_origin_url: "http://127.0.0.1:17917".into(),
            });
            supervisor.start_from_saved_profile().await.unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                while receipt.exists() {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            })
            .await
            .unwrap();
            if matches {
                assert!(
                    tokio::time::timeout(std::time::Duration::from_secs(2), child.wait())
                        .await
                        .unwrap()
                        .is_ok()
                );
            } else {
                assert!(child.try_wait().unwrap().is_none());
                child.kill().await.unwrap();
            }
            supervisor.stop().await.unwrap();
        }
    }

    #[tokio::test]
    async fn stop_during_startup_reaps_both_receipts_before_reporting_off() {
        let directory = tempfile::tempdir().unwrap();
        let config = RemoteLinkConfig {
            store_dir: directory.path().to_owned(),
            mcp_binary: directory.path().join("missing"),
            daemon_origin_url: "http://127.0.0.1:17917".into(),
        };
        let receipts = ["query-owner.json", "write-owner.json"].map(|name| {
            let path = directory.path().join(name);
            super::write_identity(
                &path,
                &super::ProcessIdentity {
                    pid: u32::MAX,
                    started_at: 1,
                    executable: "/nonexistent".into(),
                    args_fingerprint: "a".repeat(64),
                },
            )
            .unwrap();
            path
        });
        let supervisor = RemoteLinkSupervisor::new(config.clone());
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        stop_tx.send(()).unwrap();

        super::run_supervisor(
            supervisor.shared.clone(),
            Store::in_directory(config.store_dir),
            stop_rx,
        )
        .await
        .unwrap();

        assert_eq!(supervisor.status().await, RemoteLinkStatus::Off);
        assert!(receipts.iter().all(|path| !path.exists()));
    }

    #[tokio::test]
    async fn unreadable_profile_keeps_a_retry_task_running() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("connection.dat"), b"invalid").unwrap();
        let supervisor = RemoteLinkSupervisor::new(RemoteLinkConfig {
            store_dir: directory.path().to_owned(),
            mcp_binary: directory.path().join("missing"),
            daemon_origin_url: "http://127.0.0.1:17917".into(),
        });
        supervisor.start_from_saved_profile().await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while !matches!(supervisor.status().await, RemoteLinkStatus::Error { .. }) {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(!supervisor
            .shared
            .control
            .lock()
            .await
            .task
            .as_ref()
            .unwrap()
            .is_finished());
        supervisor.stop().await.unwrap();
    }

    #[tokio::test]
    async fn owner_lock_retries_transient_contention_until_the_other_owner_releases() {
        use fs2::FileExt;
        use std::fs::OpenOptions;

        let directory = tempfile::tempdir().unwrap();
        let lock_path = directory.path().join("daemon.lock");
        let held = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)
            .unwrap();
        held.lock_exclusive().unwrap();
        let supervisor = RemoteLinkSupervisor::new(RemoteLinkConfig {
            store_dir: directory.path().to_owned(),
            mcp_binary: directory.path().join("missing"),
            daemon_origin_url: "http://127.0.0.1:17917".into(),
        });
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        let waiting = {
            let supervisor = supervisor.clone();
            tokio::spawn(async move {
                let mut stop_rx = stop_rx;
                super::acquire_owner_lock_until_stopped(
                    directory.path().to_owned(),
                    &supervisor.shared,
                    &mut stop_rx,
                )
                .await
            })
        };
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            while !matches!(supervisor.status().await, RemoteLinkStatus::Error { .. }) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        held.unlock().unwrap();
        let acquired = tokio::time::timeout(std::time::Duration::from_secs(2), waiting)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(acquired.is_some());
        drop(stop_tx);
    }

    #[tokio::test]
    async fn stop_cancels_startup_future_before_waiting_for_its_completion() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        struct Dropped(Arc<AtomicBool>);
        impl Drop for Dropped {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }

        let dropped = Arc::new(AtomicBool::new(false));
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let future = {
            let dropped = dropped.clone();
            async move {
                let _dropped = Dropped(dropped);
                let _ = started_tx.send(());
                std::future::pending::<()>().await;
            }
        };
        let waiting = tokio::spawn(async move { super::await_or_stop(&mut stop_rx, future).await });
        started_rx.await.unwrap();
        stop_tx.send(()).unwrap();
        assert_eq!(
            tokio::time::timeout(std::time::Duration::from_secs(1), waiting)
                .await
                .unwrap()
                .unwrap(),
            None
        );
        assert!(dropped.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn startup_probe_waits_for_helper_to_listen() {
        let mut attempts = 0;
        let result = super::wait_for_backend(|| {
            attempts += 1;
            let ready = attempts == 3;
            async move {
                if ready {
                    Ok(())
                } else {
                    Err(RelayError::Unavailable)
                }
            }
        })
        .await;
        assert!(result.is_ok());
        assert_eq!(attempts, 3);
    }

    #[tokio::test]
    async fn retry_stop_refuses_to_clear_unowned_child_uncertainty() {
        let directory = tempfile::tempdir().unwrap();
        let store_dir = directory.path().join("profile");
        std::fs::create_dir(&store_dir).unwrap();
        let supervisor = RemoteLinkSupervisor::new(RemoteLinkConfig {
            store_dir,
            mcp_binary: directory.path().join("missing-mcp"),
            daemon_origin_url: "http://127.0.0.1:17917".into(),
        });
        supervisor
            .shared
            .unowned_child_unconfirmed
            .store(true, std::sync::atomic::Ordering::Release);
        *supervisor.shared.status.write().await = RemoteLinkStatus::Error {
            error: SHUTDOWN_UNCONFIRMED.into(),
        };

        assert!(matches!(
            supervisor.stop().await,
            Err(super::SupervisorError::Shutdown)
        ));
        assert!(matches!(
            supervisor.status().await,
            RemoteLinkStatus::Error { error } if error == SHUTDOWN_UNCONFIRMED
        ));
    }

    #[tokio::test]
    async fn reload_recovers_after_a_completed_non_shutdown_failure() {
        let supervisor = supervisor();
        *supervisor.shared.status.write().await = RemoteLinkStatus::Error {
            error: "Remote link settings could not be read".into(),
        };
        let task = tokio::spawn(async { Err(super::SupervisorError::Profile) });
        {
            let mut control = supervisor.shared.control.lock().await;
            control.task = Some(task);
        }
        supervisor.reload().await.unwrap();
        assert_eq!(supervisor.status().await, RemoteLinkStatus::Off);
    }

    #[tokio::test]
    async fn notice_is_taken_once_and_connection_test_requires_a_live_session() {
        let supervisor = supervisor();
        *supervisor.shared.notice.lock().await = Some(RemoteLinkNotice::Stopped);
        assert_eq!(
            supervisor.take_notice().await,
            Some(RemoteLinkNotice::Stopped)
        );
        assert_eq!(supervisor.take_notice().await, None);
        assert_eq!(
            supervisor.test_connection().await.unwrap_err(),
            "Remote link is not connected"
        );
    }

    #[test]
    fn sidecar_presence_reports_the_configured_executable() {
        let directory = tempfile::tempdir().unwrap();
        let binary = directory.path().join("mcp-fixture");
        std::fs::write(&binary, b"fixture").unwrap();
        let supervisor = RemoteLinkSupervisor::new(RemoteLinkConfig {
            store_dir: directory.path().join("profile"),
            mcp_binary: binary.clone(),
            daemon_origin_url: "http://127.0.0.1:17917".into(),
        });
        assert!(supervisor.has_mcp_binary());
        std::fs::remove_file(binary).unwrap();
        assert!(!supervisor.has_mcp_binary());
    }

    #[tokio::test]
    async fn child_identity_capture_waits_for_a_stable_post_exec_identity() {
        let shell = super::ProcessIdentity {
            pid: 42,
            started_at: 1_800_000_000,
            executable: "/bin/sh".into(),
            args_fingerprint: "a".repeat(64),
        };
        let executable = super::ProcessIdentity {
            executable: "/review/stub".into(),
            args_fingerprint: "b".repeat(64),
            ..shell.clone()
        };
        let mut observations = [
            None,
            Some(shell),
            Some(executable.clone()),
            Some(executable.clone()),
        ]
        .into_iter();
        let mut attempts = 0;
        let observed = super::capture_stable_identity(
            || {
                attempts += 1;
                observations.next().flatten()
            },
            || false,
        )
        .await
        .unwrap();

        assert_eq!(observed, executable);
        assert_eq!(attempts, 4);
    }

    #[tokio::test]
    async fn child_identity_capture_stops_retrying_after_child_exit() {
        let mut attempts = 0;
        assert!(super::capture_stable_identity(
            || {
                attempts += 1;
                None
            },
            || true,
        )
        .await
        .is_none());
        assert_eq!(attempts, 1);
    }

    #[tokio::test]
    async fn shutdown_requires_a_successful_child_exit_receipt() {
        assert!(
            super::confirm_exit(
                async {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    Ok::<(), ()>(())
                },
                std::time::Duration::from_millis(100)
            )
            .await
        );
        assert!(
            !super::confirm_exit(
                async { Err::<(), _>(()) },
                std::time::Duration::from_millis(100)
            )
            .await
        );
        assert!(
            !super::confirm_exit(
                std::future::pending::<Result<(), ()>>(),
                std::time::Duration::from_millis(10)
            )
            .await
        );
    }

    #[cfg(unix)]
    #[test]
    fn mcp_cache_is_private_and_rejects_symlinks() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let cache = super::isolated_mcp_cache(directory.path()).unwrap();
        assert!(cache.starts_with(directory.path()));
        assert_eq!(
            std::fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
            0o700
        );

        let parent = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(target.path(), parent.path().join("mcp-cache")).unwrap();
        assert!(super::isolated_mcp_cache(parent.path()).is_err());
        assert_eq!(std::fs::read_dir(target.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn sidecar_environment_uses_scratch_cache_and_no_home_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::in_directory(directory.path().join("profile"));
        let configured = store.configure(None, "review").unwrap();
        let profile = store.enable(configured.revision()).unwrap();
        let config = RemoteLinkConfig {
            store_dir: directory.path().join("profile"),
            mcp_binary: directory.path().join("mcp"),
            daemon_origin_url: "http://127.0.0.1:17917".into(),
        };
        let mut command = tokio::process::Command::new("mcp-fixture");
        super::configure_mcp_environment(&mut command, &config, &profile).unwrap();
        let vars: Vec<_> = command
            .as_std()
            .get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.map(|v| v.to_os_string()),
                )
            })
            .collect();
        let cache = vars
            .iter()
            .find(|(key, _)| key == "WENLAN_MCP_CACHE_DIR")
            .and_then(|(_, value)| value.as_ref())
            .expect("isolated sidecar cache");
        assert!(PathBuf::from(cache).starts_with(&config.store_dir));
        assert!(vars.iter().any(|(key, _)| key == "WENLAN_NO_AUTOSTART"));
        assert!(vars
            .iter()
            .any(|(key, _)| key == "WENLAN_DIRECTORY_SURFACE"));
        assert!(!vars
            .iter()
            .any(|(key, _)| key == "HOME" || key == "OPENAI_API_KEY"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn invalid_relay_origin_fails_before_sidecar_setup() {
        let directory = tempfile::tempdir().unwrap();
        let store_dir = directory.path().join("profile");
        let store = Store::in_directory(store_dir.clone());
        let configured = store.configure(None, "review").unwrap();
        store.enable(configured.revision()).unwrap();
        let config = RemoteLinkConfig {
            store_dir: store_dir.clone(),
            mcp_binary: PathBuf::from("/bin/sh"),
            daemon_origin_url: "http://127.0.0.1:17917".into(),
        };

        let marker = std::sync::atomic::AtomicBool::new(false);
        let (_stop_tx, mut stop_rx) = tokio::sync::oneshot::channel();
        let error = match super::start_session(
            &config,
            "http://localhost:18787",
            store,
            None,
            &marker,
            &mut stop_rx,
        )
        .await
        {
            Err(error) => error,
            Ok(session) => {
                let _ = super::cleanup_session(session).await;
                panic!("an invalid relay origin must be rejected");
            }
        };

        assert!(matches!(
            error,
            RenewalError::Relay(RelayError::InvalidInput)
        ));
        assert!(!store_dir.join("mcp-cache").exists());
        assert!(!store_dir.join("query-owner.json").exists());
    }

    #[cfg(feature = "review-fixtures")]
    #[tokio::test]
    async fn startup_retries_pending_revoke_for_disabled_profile() {
        let directory = tempfile::tempdir().unwrap();
        let store_dir = directory.path().join("profile");
        let store = Store::in_directory(store_dir.clone());
        let configured = store.configure(None, "review").unwrap();
        let enabled = store.enable(configured.revision()).unwrap();
        let enrolled = store
            .attach_device(
                enabled.revision(),
                crate::remote_relay::DeviceCredential {
                    id: "d".repeat(64),
                    management_token: "m".repeat(64),
                    expires_at: crate::remote_relay::now_ms() + 60_000,
                },
            )
            .unwrap();
        store.disable(enrolled.revision()).unwrap();
        let owner_file = store_dir.join("query-owner.json");
        super::write_identity(
            &owner_file,
            &super::ProcessIdentity {
                pid: u32::MAX,
                started_at: 1,
                executable: "/synthetic/owned-sidecar".into(),
                args_fingerprint: "a".repeat(64),
            },
        )
        .unwrap();

        let config = RemoteLinkConfig {
            store_dir: store_dir.clone(),
            mcp_binary: directory.path().join("missing-mcp"),
            daemon_origin_url: "http://127.0.0.1:17917".into(),
        };
        let supervisor =
            RemoteLinkSupervisor::new_with_review_relay(config, "http://127.0.0.1:1").unwrap();

        supervisor.start_from_saved_profile().await.unwrap();
        let status = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                let status = supervisor.status().await;
                if matches!(status, RemoteLinkStatus::Error { .. }) {
                    return status;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("startup should process the retained device revoke");
        assert!(matches!(status, RemoteLinkStatus::Error { .. }));
        let saved = store.load().unwrap().unwrap();
        assert!(!saved.enabled());
        assert!(saved.device().is_some());
        assert!(!owner_file.exists());
        supervisor.stop().await.unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn daemon_lock_refuses_symlinks_without_changing_the_target() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("target");
        std::fs::write(&target, b"unchanged").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
        symlink(&target, directory.path().join("daemon.lock")).unwrap();
        assert!(super::acquire_owner_lock(directory.path()).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"unchanged");
        assert_eq!(
            std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o644
        );
    }

    #[cfg(feature = "review-fixtures")]
    #[test]
    fn review_relay_override_is_loopback_only() {
        let config = RemoteLinkConfig {
            store_dir: std::env::temp_dir().join("remote-link-fixture"),
            mcp_binary: std::env::temp_dir().join("wenlan-mcp"),
            daemon_origin_url: "http://127.0.0.1:17917".into(),
        };
        assert!(RemoteLinkSupervisor::new_with_review_relay(
            config.clone(),
            "http://127.0.0.1:18787"
        )
        .is_ok());
        assert!(RemoteLinkSupervisor::new_with_review_relay(
            config.clone(),
            "http://localhost:18787"
        )
        .is_err());
        assert!(
            RemoteLinkSupervisor::new_with_review_relay(config, "http://10.0.0.1:18787").is_err()
        );
    }
}
