// SPDX-License-Identifier: AGPL-3.0-only
//! Tauri compatibility boundary for the daemon-owned Remote Link supervisor.
//!
//! Pairing, consent and saved settings stay in the app. Process ownership,
//! local MCP listeners and the reverse relay connection belong to the daemon.

use serde::Serialize;
use std::time::Duration;
use tauri::{Emitter, Manager};

/// Status shape retained for the existing Tauri and webview contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RemoteAccessStatus {
    Off {
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<wenlan_types::remote_link::RemoteLinkOffReason>,
    },
    Starting {
        #[serde(skip_serializing_if = "Option::is_none")]
        retry_reason: Option<wenlan_types::remote_link::RemoteLinkRetryReason>,
    },
    Connected {
        /// Legacy field retained for compatibility; the daemon has no tunnel URL.
        tunnel_url: Option<String>,
        relay_url: Option<String>,
    },
    Error {
        error: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pending_stop: Option<bool>,
    },
}

/// The daemon reports a credential-free status, never a user-facing notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RemoteAccessNotice {
    Stopped,
    Expired,
}

pub(crate) fn status_from_daemon(
    status: wenlan_types::remote_link::RemoteLinkStatus,
) -> RemoteAccessStatus {
    use wenlan_types::remote_link::RemoteLinkStatus as LinkStatus;
    match status {
        LinkStatus::Off { reason } => RemoteAccessStatus::Off { reason },
        LinkStatus::Starting => RemoteAccessStatus::Starting { retry_reason: None },
        LinkStatus::Retrying { retry_reason, .. } => RemoteAccessStatus::Starting { retry_reason },
        LinkStatus::Connected { relay_url } => RemoteAccessStatus::Connected {
            tunnel_url: None,
            relay_url,
        },
        LinkStatus::Error { error } => RemoteAccessStatus::Error {
            error: fixed_link_error(error).to_string(),
            pending_stop: None,
        },
    }
}

pub(crate) fn fixed_link_error(error: wenlan_types::remote_link::RemoteLinkError) -> &'static str {
    use wenlan_types::remote_link::RemoteLinkError;
    match error {
        RemoteLinkError::SupervisorUnavailable => "Remote access supervisor is unavailable.",
        RemoteLinkError::StartupFailed => "Remote access could not start. Retry the connection.",
        RemoteLinkError::ReloadFailed => "Remote access could not reload. Retry the connection.",
        RemoteLinkError::StopFailed => "Remote access could not stop. Retry Stop access.",
    }
}

pub(crate) fn approval_changes_saved_profile(
    access: wenlan_remote_link::remote_relay::GrantAccess,
) -> bool {
    access == wenlan_remote_link::remote_relay::GrantAccess::Write
}

pub(crate) fn status_error(
    status: &wenlan_types::remote_link::RemoteLinkStatus,
) -> Option<&'static str> {
    match status {
        wenlan_types::remote_link::RemoteLinkStatus::Error { error } => {
            Some(fixed_link_error(*error))
        }
        _ => None,
    }
}

fn notice_from_daemon(notice: wenlan_types::remote_link::RemoteLinkNotice) -> RemoteAccessNotice {
    match notice {
        wenlan_types::remote_link::RemoteLinkNotice::Stopped => RemoteAccessNotice::Stopped,
        wenlan_types::remote_link::RemoteLinkNotice::Expired => RemoteAccessNotice::Expired,
    }
}

pub(crate) async fn remote_link_status(
    client: &crate::api::WenlanClient,
) -> Result<RemoteAccessStatus, String> {
    client.remote_link_status().await.map(status_from_daemon)
}

pub(crate) async fn reload_remote_link(
    client: &crate::api::WenlanClient,
) -> Result<RemoteAccessStatus, String> {
    client.reload_remote_link().await.map(status_from_daemon)
}

pub(crate) async fn reload_after_profile_change(
    app_handle: &tauri::AppHandle,
    client: &crate::api::WenlanClient,
    warning: &'static str,
) -> RemoteAccessStatus {
    let (status, reload_error) = profile_reload_status(reload_remote_link(client).await, warning);
    if let Some(error) = reload_error {
        log::warn!("[remote-access] {warning}: {error}");
        let _ = app_handle.emit("remote-access-status", &status);
    }
    status
}

fn profile_reload_status(
    result: Result<RemoteAccessStatus, String>,
    warning: &'static str,
) -> (RemoteAccessStatus, Option<String>) {
    match result {
        Ok(status) => (status, None),
        Err(error) => (
            RemoteAccessStatus::Error {
                error: warning.to_string(),
                pending_stop: None,
            },
            Some(error),
        ),
    }
}

const PENDING_STOP_WARNING: &str = "Access stopped, but its disabled setting could not be confirmed. It may reconnect if the daemon restarts; retry Stop access.";
const UNCONFIRMED_STOP_WARNING: &str = "The daemon has not confirmed that access stopped, and the disabled setting could not be confirmed. Retry Stop access.";

fn with_pending_stop_warning(
    status: RemoteAccessStatus,
    warning: Option<&str>,
) -> RemoteAccessStatus {
    match warning {
        Some(warning) => RemoteAccessStatus::Error {
            error: warning.to_string(),
            pending_stop: Some(true),
        },
        None => status,
    }
}

fn pending_stop_blocks_restart(warning: Option<&str>) -> bool {
    warning.is_some()
}

pub(crate) async fn ensure_remote_restart_allowed(
    state: &std::sync::Arc<tokio::sync::RwLock<crate::state::AppState>>,
) -> Result<(), String> {
    let slot = {
        state
            .read()
            .await
            .remote_access_pending_stop_warning
            .clone()
    };
    if pending_stop_blocks_restart(slot.lock().await.as_deref()) {
        Err("Remote access is pending stop. Retry Stop access before reconnecting.".into())
    } else {
        Ok(())
    }
}

async fn update_pending_stop_warning(app_handle: &tauri::AppHandle, warning: Option<&str>) {
    let Some(state) =
        app_handle.try_state::<std::sync::Arc<tokio::sync::RwLock<crate::state::AppState>>>()
    else {
        return;
    };
    let slot = {
        state
            .read()
            .await
            .remote_access_pending_stop_warning
            .clone()
    };
    *slot.lock().await = warning.map(str::to_string);
}

pub(crate) async fn status_with_pending_stop_warning(
    client: &crate::api::WenlanClient,
    state: &std::sync::Arc<tokio::sync::RwLock<crate::state::AppState>>,
) -> Result<RemoteAccessStatus, String> {
    let status = remote_link_status(client).await?;
    let slot = {
        state
            .read()
            .await
            .remote_access_pending_stop_warning
            .clone()
    };
    let warning = slot.lock().await.clone();
    Ok(with_pending_stop_warning(status, warning.as_deref()))
}

async fn overlay_pending_stop_warning(
    status: RemoteAccessStatus,
    state: &std::sync::Arc<tokio::sync::RwLock<crate::state::AppState>>,
) -> RemoteAccessStatus {
    let slot = {
        state
            .read()
            .await
            .remote_access_pending_stop_warning
            .clone()
    };
    let warning = slot.lock().await.clone();
    with_pending_stop_warning(status, warning.as_deref())
}

/// Check the selected Space before persisting app-owned sharing settings.
pub(crate) async fn confirm_saved_scope(
    client: &crate::api::WenlanClient,
    saved_space: &str,
) -> Result<(), String> {
    if saved_space == wenlan_remote_link::remote_relay::WHOLE_LIBRARY_SPACE {
        return Ok(());
    }
    let spaces: Vec<wenlan_types::Space> = client.get_json("/api/spaces").await?;
    if !spaces.iter().any(|space| space.name == saved_space) {
        return Err("The selected Space no longer exists".to_string());
    }
    Ok(())
}

pub(crate) async fn disable_remote_access(
    app_handle: &tauri::AppHandle,
    client: &crate::api::WenlanClient,
) -> Result<RemoteAccessStatus, String> {
    let plan = wenlan_remote_link::remote_relay::runtime::prepare_disconnect(None).await;
    let stop = client.stop_remote_link().await;
    if let Err(stop_error) = stop {
        let saved_intent = plan.as_ref().is_ok_and(|plan| !plan.persistence_failed());
        let warning = if saved_intent {
            "The stop request was saved, but the daemon has not confirmed that access stopped. Retry Stop access."
        } else {
            UNCONFIRMED_STOP_WARNING
        };
        update_pending_stop_warning(app_handle, Some(warning)).await;
        log::warn!("[remote-access] stop was not confirmed; stop intent saved={saved_intent}; stop error: {stop_error}");
        let status = RemoteAccessStatus::Error {
            error: warning.to_string(),
            pending_stop: Some(true),
        };
        let _ = app_handle.emit("remote-access-status", &status);
        return Ok(status);
    }

    let plan = match plan {
        Ok(plan) => plan,
        Err(error) => {
            update_pending_stop_warning(app_handle, Some(PENDING_STOP_WARNING)).await;
            log::warn!("[remote-access] daemon stopped but local stop intent could not be checked: {error}");
            let status = RemoteAccessStatus::Error {
                error: PENDING_STOP_WARNING.to_string(),
                pending_stop: Some(true),
            };
            let _ = app_handle.emit("remote-access-status", &status);
            return Ok(status);
        }
    };
    let intent_saved = !plan.persistence_failed();
    if let Err(error) =
        wenlan_remote_link::remote_relay::runtime::finish_prepared_disconnect(plan).await
    {
        let warning = if intent_saved {
            "Access stopped locally, but remote revocation is still pending. Retry Stop access."
        } else {
            PENDING_STOP_WARNING
        };
        update_pending_stop_warning(app_handle, Some(warning)).await;
        log::warn!(
            "[remote-access] disconnect remains pending (intent saved={intent_saved}): {error}"
        );
        let status = RemoteAccessStatus::Error {
            error: warning.to_string(),
            pending_stop: Some(true),
        };
        let _ = app_handle.emit("remote-access-status", &status);
        return Ok(status);
    }
    update_pending_stop_warning(app_handle, None).await;
    let status = reload_after_profile_change(
        app_handle,
        client,
        "Access was stopped and saved, but daemon status could not be refreshed. Check the current status.",
    )
    .await;
    let _ = app_handle.emit("remote-access-status", &status);
    Ok(status)
}

pub(crate) async fn reconnect_remote_link(
    app_handle: &tauri::AppHandle,
    client: &crate::api::WenlanClient,
    expected_revision: String,
) -> Result<RemoteAccessStatus, String> {
    let profile =
        wenlan_remote_link::remote_relay::runtime::consent_profile(expected_revision).await?;
    confirm_saved_scope(client, profile.space()).await?;
    client.stop_remote_link().await?;
    let status = client.reload_remote_link().await.map(status_from_daemon)?;
    let _ = app_handle.emit("remote-access-status", &status);
    Ok(status)
}

pub(crate) async fn renew_remote_link(
    app_handle: &tauri::AppHandle,
    client: &crate::api::WenlanClient,
    expected_revision: String,
) -> Result<RemoteAccessStatus, String> {
    wenlan_remote_link::remote_relay::runtime::consent_profile(expected_revision.clone()).await?;
    client.stop_remote_link().await?;
    match wenlan_remote_link::remote_relay::runtime::rotate_device(expected_revision).await {
        Ok(_) => {
            let status = reload_after_profile_change(
                app_handle,
                client,
                "The device key was renewed, but the daemon did not reload. Reconnect to restore access.",
            )
            .await;
            let _ = app_handle.emit("remote-access-status", &status);
            Ok(status)
        }
        Err(renewal_error) => {
            if let Err(reload_error) = client.reload_remote_link().await {
                log::warn!("[remote-access] renewal failed and the old profile could not resume: {reload_error}");
                let status = RemoteAccessStatus::Error {
                    error: "Renewal failed and the previous connection could not resume. Check the connection status.".to_string(),
                    pending_stop: None,
                };
                let _ = app_handle.emit("remote-access-status", &status);
            }
            Err(renewal_error)
        }
    }
}

pub(crate) async fn lock_transition(
    state: &tauri::State<'_, std::sync::Arc<tokio::sync::RwLock<crate::state::AppState>>>,
) -> tokio::sync::OwnedMutexGuard<()> {
    let gate = { state.read().await.remote_link_transition.clone() };
    gate.lock_owned().await
}

pub(crate) struct RemoteLinkUpdateLease {
    _transition: tokio::sync::OwnedMutexGuard<()>,
    _install: crate::daemon_start::UpdateInstallLease,
}

pub(crate) async fn acquire_update_install_lease(
    app_handle: &tauri::AppHandle,
) -> Result<RemoteLinkUpdateLease, String> {
    let state = app_handle
        .try_state::<std::sync::Arc<tokio::sync::RwLock<crate::state::AppState>>>()
        .ok_or_else(|| "Remote Link app state is unavailable".to_string())?;
    let transition = {
        let gate = { state.read().await.remote_link_transition.clone() };
        gate.lock_owned().await
    };
    let install = crate::daemon_start::acquire_update_install_lease()?;
    Ok(RemoteLinkUpdateLease {
        _transition: transition,
        _install: install,
    })
}

async fn retry_update_lease<T, F, Fut>(
    mut acquire: F,
    timeout: Duration,
    initial_delay: Duration,
    max_delay: Duration,
) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    let deadline = tokio::time::Instant::now() + timeout;
    let mut retry_delay = initial_delay;
    loop {
        match acquire().await {
            Err(error) if crate::daemon_start::is_update_install_busy(&error) => {
                let now = tokio::time::Instant::now();
                if now >= deadline {
                    return Err(error);
                }
                tokio::time::sleep(retry_delay.min(deadline - now)).await;
                retry_delay = (retry_delay * 2).min(max_delay);
            }
            result => return result,
        }
    }
}

/// Recover a daemon inhibit left behind by an updater process that exited
/// before its cleanup completed. The shared file lease prevents a second app
/// instance from clearing inhibition while an installer is still active.
pub(crate) fn recover_interrupted_update(app_handle: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        for attempt in 0..3 {
            let app_for_lease = app_handle.clone();
            let lease = match retry_update_lease(
                || {
                    let app = app_for_lease.clone();
                    async move { acquire_update_install_lease(&app).await }
                },
                Duration::from_secs(300),
                Duration::from_secs(1),
                Duration::from_secs(15),
            )
            .await
            {
                Ok(lease) => lease,
                Err(error) if crate::daemon_start::is_update_install_busy(&error) => {
                    log::warn!("[remote-access] startup recovery remained deferred because the update lease stayed busy; it will retry on the next app launch");
                    return;
                }
                Err(error) => {
                    log::warn!("[remote-access] startup recovery could not acquire the update lease: {error}");
                    return;
                }
            };
            let client = crate::api::WenlanClient::new();
            let recovered = match tokio::time::timeout(
                Duration::from_secs(20),
                client.reload_remote_link_after_update(),
            )
            .await
            {
                Ok(Ok(status)) => {
                    if let Some(error) = status_error(&status) {
                        log::warn!("[remote-access] startup recovery did not resume the saved profile: {error}");
                        false
                    } else {
                        true
                    }
                }
                Ok(Err(error)) => {
                    log::warn!("[remote-access] startup recovery could not clear a pending update inhibit: {error}");
                    false
                }
                Err(_) => {
                    log::warn!("[remote-access] startup recovery timed out; releasing the update lease before retrying");
                    false
                }
            };
            drop(lease);
            if recovered || attempt == 2 {
                if !recovered {
                    log::warn!("[remote-access] startup recovery exhausted its bounded retries; it will retry on the next app launch");
                }
                return;
            }
            tokio::time::sleep(Duration::from_secs(5 * (attempt + 1))).await;
        }
    });
}

/// Preserve the existing Tauri event for open settings surfaces while the
/// daemon monitors the connection. The app only reads status; it owns no socket.
pub(crate) fn watch_status(app_handle: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let client = crate::api::WenlanClient::new();
        let mut previous: Option<RemoteAccessStatus> = None;
        loop {
            match remote_link_status(&client).await {
                Ok(status) => {
                    let state = app_handle
                        .state::<std::sync::Arc<tokio::sync::RwLock<crate::state::AppState>>>();
                    let status = overlay_pending_stop_warning(status, &state).await;
                    if previous.as_ref() != Some(&status) {
                        let _ = app_handle.emit("remote-access-status", &status);
                        previous = Some(status);
                    }
                }
                Err(error) => log::debug!("[remote-access] daemon status unavailable: {error}"),
            }
            match client.take_remote_link_notice().await {
                Ok(Some(notice)) => {
                    let state = app_handle
                        .state::<std::sync::Arc<tokio::sync::RwLock<crate::state::AppState>>>();
                    let slot = { state.read().await.remote_access_notice.clone() };
                    *slot.lock().await = Some(notice_from_daemon(notice));
                    let _ = app_handle.emit("remote-access-notice", ());
                }
                Ok(None) => {}
                Err(error) => log::debug!("[remote-access] daemon notice unavailable: {error}"),
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

/// App exit leaves Remote Link alive. The updater uses the explicit daemon
/// stop route before replacing the daemon binary.
#[allow(dead_code)]
pub(crate) async fn shutdown_for_exit<R: tauri::Runtime>(
    _app_handle: &tauri::AppHandle<R>,
) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        approval_changes_saved_profile, pending_stop_blocks_restart, profile_reload_status,
        status_from_daemon, with_pending_stop_warning, RemoteAccessStatus, PENDING_STOP_WARNING,
    };
    use wenlan_remote_link::remote_relay::GrantAccess;

    #[test]
    fn query_only_approval_does_not_restart_remote_link() {
        assert!(!approval_changes_saved_profile(GrantAccess::Query));
        assert!(approval_changes_saved_profile(GrantAccess::Write));
    }

    #[test]
    fn saved_profile_change_is_not_reported_as_rejected_when_reload_fails() {
        let warning = "Settings were saved, but the daemon did not reload.";
        let (status, error) = profile_reload_status(Err("daemon unavailable".into()), warning);

        assert_eq!(error.as_deref(), Some("daemon unavailable"));
        assert!(matches!(
            status,
            RemoteAccessStatus::Error { error, .. } if error == warning
        ));
    }

    #[test]
    fn off_refresh_keeps_failed_stop_warning_visible() {
        let warning = "Access stopped, but its disabled setting could not be confirmed.";
        assert_eq!(
            with_pending_stop_warning(RemoteAccessStatus::Off { reason: None }, Some(warning)),
            RemoteAccessStatus::Error {
                error: warning.to_string(),
                pending_stop: Some(true),
            }
        );
        assert_eq!(
            with_pending_stop_warning(RemoteAccessStatus::Off { reason: None }, None),
            RemoteAccessStatus::Off { reason: None }
        );
    }

    #[test]
    fn off_reason_is_added_without_changing_legacy_status_tag() {
        let status = status_from_daemon(wenlan_types::remote_link::RemoteLinkStatus::Off {
            reason: Some(wenlan_types::remote_link::RemoteLinkOffReason::SidecarMissing),
        });
        assert_eq!(
            serde_json::to_value(status).unwrap(),
            serde_json::json!({"status":"off", "reason":"sidecar_missing"})
        );
        assert_eq!(
            serde_json::to_value(RemoteAccessStatus::Off { reason: None }).unwrap(),
            serde_json::json!({"status":"off"})
        );
    }

    #[test]
    fn authorization_rejection_is_preserved_as_a_retry_reason() {
        let status = status_from_daemon(wenlan_types::remote_link::RemoteLinkStatus::Retrying {
            attempt: None,
            next_retry_at: None,
            retry_reason: Some(
                wenlan_types::remote_link::RemoteLinkRetryReason::AuthorizationRejected,
            ),
        });
        assert_eq!(
            serde_json::to_value(status).unwrap(),
            serde_json::json!({"status":"starting", "retry_reason":"authorization_rejected"})
        );
        assert_eq!(
            serde_json::to_value(RemoteAccessStatus::Starting { retry_reason: None }).unwrap(),
            serde_json::json!({"status":"starting"})
        );
    }

    #[test]
    fn pending_stop_blocks_reconnect_but_leaves_retry_stop_available() {
        assert!(pending_stop_blocks_restart(Some(PENDING_STOP_WARNING)));
        assert!(!pending_stop_blocks_restart(None));
    }

    #[tokio::test]
    async fn startup_recovery_retries_busy_update_lease_until_available() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_for_acquire = attempts.clone();
        let acquired = super::retry_update_lease(
            move || {
                let attempts = attempts_for_acquire.clone();
                async move {
                    if attempts.fetch_add(1, Ordering::SeqCst) < 2 {
                        Err("Wenlan is installing an update; try again after it finishes.".into())
                    } else {
                        Ok(())
                    }
                }
            },
            std::time::Duration::from_secs(1),
            std::time::Duration::from_millis(1),
            std::time::Duration::from_millis(4),
        )
        .await;

        assert!(acquired.is_ok());
        assert_eq!(attempts.load(Ordering::SeqCst), 3);
    }
}
