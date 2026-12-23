// SPDX-License-Identifier: Apache-2.0
//! Person-key lifecycle controls for the daemon-owned remote link.

use axum::{
    extract::{connect_info::ConnectInfo, Extension, State},
    http::HeaderMap,
    Json,
};
use std::net::SocketAddr;
use wenlan_remote_link::supervisor::RemoteLinkStatus as SupervisorStatus;
use wenlan_types::remote_link::{
    RemoteLinkError, RemoteLinkNotice, RemoteLinkOffReason, RemoteLinkRetryReason,
    RemoteLinkStatus, RemoteLinkTestResponse,
};

pub fn loopback_origin_for_listener(address: std::net::SocketAddr) -> String {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

    let host = match address.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    format!("http://{}", SocketAddr::new(host, address.port()))
}

fn origin_for_reload(daemon_origin_url: &str, bound_port: u16) -> String {
    if daemon_origin_url.is_empty() {
        format!("http://127.0.0.1:{bound_port}")
    } else {
        daemon_origin_url.to_owned()
    }
}

use crate::error::ServerError;
use crate::route_registry::{get, post, TrackedRouter};
use crate::state::SharedState;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RemoteLinkInitError {
    #[error("remote link executable path is unavailable")]
    ExecutablePath,
    #[error("wenlan-mcp sidecar is missing")]
    MissingSidecar,
    #[error("WENLAN_REMOTE_LINK_DIR is empty")]
    EmptyStoreOverride,
    #[error("WENLAN_REMOTE_LINK_DIR must be absolute")]
    RelativeStoreOverride,
    #[error("remote link profile directory is unavailable")]
    StoreDirectory,
}

/// Resolve the sidecar and private store without reading profiles from a
/// scratch daemon's data directory. An explicit remote-link directory opts in.
pub fn supervisor_config(
    daemon_origin_url: String,
    executable: &std::path::Path,
    scratch_data_dir: bool,
    store_override: Option<std::path::PathBuf>,
) -> Result<Option<wenlan_remote_link::supervisor::RemoteLinkConfig>, RemoteLinkInitError> {
    let store_dir = match store_override {
        Some(path) if path.as_os_str().is_empty() => {
            return Err(RemoteLinkInitError::EmptyStoreOverride)
        }
        Some(path) if !path.is_absolute() => {
            return Err(RemoteLinkInitError::RelativeStoreOverride)
        }
        Some(path) => path,
        None if scratch_data_dir => return Ok(None),
        None => wenlan_remote_link::remote_relay::store::Store::current_directory()
            .map_err(|_| RemoteLinkInitError::StoreDirectory)?,
    };

    let parent = executable
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or(RemoteLinkInitError::ExecutablePath)?;
    #[cfg(windows)]
    let sidecar_name = "wenlan-mcp.exe";
    #[cfg(not(windows))]
    let sidecar_name = "wenlan-mcp";
    let mcp_binary = parent.join(sidecar_name);
    if !mcp_binary.is_file() {
        return Err(RemoteLinkInitError::MissingSidecar);
    }
    Ok(Some(wenlan_remote_link::supervisor::RemoteLinkConfig {
        store_dir,
        mcp_binary,
        daemon_origin_url,
    }))
}

pub fn supervisor_config_from_environment(
    daemon_origin_url: String,
) -> Result<Option<wenlan_remote_link::supervisor::RemoteLinkConfig>, RemoteLinkInitError> {
    let executable = std::env::current_exe().map_err(|_| RemoteLinkInitError::ExecutablePath)?;
    let scratch_data_dir = wenlan_core::config::isolated_data_root().is_some();
    let store_override = std::env::var_os("WENLAN_REMOTE_LINK_DIR").map(Into::into);
    supervisor_config(
        daemon_origin_url,
        &executable,
        scratch_data_dir,
        store_override,
    )
}

/// Records which Space a one-Space web connection was allowed into, before the
/// connection starts. From then on a different Space with the same name is
/// refused (`space_header::guard_space_id`). A name no Space has now is
/// recorded as such, so a Space made later under it is not let in either.
pub async fn bind_web_access_space(
    supervisor: &wenlan_remote_link::supervisor::RemoteLinkSupervisor,
    db: Option<&wenlan_core::db::MemoryDB>,
) {
    let store = supervisor.store();
    let Ok(Some(profile)) = store.load() else {
        return;
    };
    if !profile.enabled() || profile.whole_library() || profile.space_id().is_some() {
        return;
    }
    let Some(db) = db else { return };
    let id = match db.get_space_without_private_counts(profile.space()).await {
        Ok(space) => space.map_or_else(|| "no-such-space".to_string(), |space| space.id),
        Err(error) => {
            tracing::warn!("web access could not look up its Space: {error}");
            return;
        }
    };
    if let Err(error) = store.bind_space_id(profile.revision(), &id) {
        tracing::warn!("web access could not record its Space: {error}");
    }
}

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/remote-link/status", get(status))
        .route("/api/remote-link/reload", post(reload))
        .route("/api/remote-link/stop", post(stop))
        .route("/api/remote-link/test", post(test_connection))
        .route("/api/remote-link/notice/take", post(take_notice))
}

pub async fn status(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Json<RemoteLinkStatus>, ServerError> {
    require_person(&headers, peer)?;
    let (supervisor, startup_status) = {
        let state = state.read().await;
        (
            state.remote_link.clone(),
            state.remote_link_startup_status.clone(),
        )
    };
    let Some(supervisor) = supervisor else {
        return Ok(Json(startup_status.unwrap_or(RemoteLinkStatus::Error {
            error: RemoteLinkError::SupervisorUnavailable,
        })));
    };
    Ok(Json(map_status(supervisor.status().await)))
}

pub async fn test_connection(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Json<RemoteLinkTestResponse>, ServerError> {
    require_person(&headers, peer)?;
    let supervisor = state.read().await.remote_link.clone();
    let Some(supervisor) = supervisor else {
        return Ok(Json(RemoteLinkTestResponse {
            connected: false,
            error: Some(RemoteLinkError::SupervisorUnavailable),
        }));
    };
    Ok(Json(match supervisor.test_connection().await {
        Ok(()) => RemoteLinkTestResponse {
            connected: true,
            error: None,
        },
        Err(_) => RemoteLinkTestResponse {
            connected: false,
            error: Some(RemoteLinkError::SupervisorUnavailable),
        },
    }))
}

pub async fn take_notice(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Json<Option<RemoteLinkNotice>>, ServerError> {
    require_person(&headers, peer)?;
    let supervisor = state.read().await.remote_link.clone();
    let notice = if let Some(supervisor) = supervisor {
        supervisor.take_notice().await
    } else {
        None
    };
    Ok(Json(notice.map(|notice| match notice {
        wenlan_remote_link::supervisor::RemoteLinkNotice::Stopped => RemoteLinkNotice::Stopped,
        wenlan_remote_link::supervisor::RemoteLinkNotice::Expired => RemoteLinkNotice::Expired,
    })))
}

pub async fn reload(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(request): Json<wenlan_types::remote_link::RemoteLinkReloadRequest>,
) -> Result<Json<RemoteLinkStatus>, ServerError> {
    require_person(&headers, peer)?;
    let remote_link_control = state.read().await.remote_link_control.clone();
    let mut control = remote_link_control.lock().await;
    // Reloads serialize with stop and each other. Read the supervisor only
    // after acquiring the control lock so a reload queued behind another
    // reload sees the supervisor that was just installed.
    let (supervisor, bound_port, db) = {
        let state = state.read().await;
        (
            state.remote_link.clone(),
            state.bound_port,
            state.db.clone(),
        )
    };
    if control.update_inhibited && !request.update_recovery {
        return Err(control_error(RemoteLinkError::ReloadFailed));
    }
    if let Some(supervisor) = supervisor {
        if request.update_recovery && !control.update_inhibited {
            return Ok(Json(map_status(supervisor.status().await)));
        }
        if !supervisor.has_mcp_binary() {
            supervisor
                .stop()
                .await
                .map_err(|_| control_error(RemoteLinkError::StopFailed))?;
            let status = RemoteLinkStatus::Off {
                reason: Some(RemoteLinkOffReason::SidecarMissing),
            };
            let mut server = state.write().await;
            if server
                .remote_link
                .as_ref()
                .is_some_and(|current| std::sync::Arc::ptr_eq(current, &supervisor))
            {
                server.remote_link = None;
            }
            server.remote_link_startup_status = Some(status.clone());
            control.update_inhibited = false;
            return Ok(Json(status));
        }
        bind_web_access_space(&supervisor, db.as_deref()).await;
        supervisor
            .reload()
            .await
            .map_err(|_| control_error(RemoteLinkError::ReloadFailed))?;
        control.update_inhibited = false;
        return Ok(Json(map_status(supervisor.status().await)));
    }

    let origin = origin_for_reload(&control.daemon_origin_url, bound_port);
    let config = match supervisor_config_from_environment(origin) {
        Ok(Some(config)) => config,
        Ok(None) => {
            let status = RemoteLinkStatus::Off {
                reason: Some(RemoteLinkOffReason::ScratchDataDirectory),
            };
            state.write().await.remote_link_startup_status = Some(status.clone());
            control.update_inhibited = false;
            return Ok(Json(status));
        }
        Err(RemoteLinkInitError::MissingSidecar) => {
            let status = RemoteLinkStatus::Off {
                reason: Some(RemoteLinkOffReason::SidecarMissing),
            };
            state.write().await.remote_link_startup_status = Some(status.clone());
            control.update_inhibited = false;
            return Ok(Json(status));
        }
        Err(_) => return Err(control_error(RemoteLinkError::SupervisorUnavailable)),
    };
    let supervisor = std::sync::Arc::new(
        wenlan_remote_link::supervisor::RemoteLinkSupervisor::new(config),
    );
    bind_web_access_space(&supervisor, db.as_deref()).await;
    supervisor
        .start_from_saved_profile()
        .await
        .map_err(|_| control_error(RemoteLinkError::ReloadFailed))?;
    let status = map_status(supervisor.status().await);
    {
        let mut server = state.write().await;
        server.remote_link = Some(supervisor);
        server.remote_link_startup_status = None;
    }
    control.update_inhibited = false;
    Ok(Json(status))
}

pub async fn stop(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(request): Json<wenlan_types::remote_link::RemoteLinkStopRequest>,
) -> Result<Json<RemoteLinkStatus>, ServerError> {
    require_person(&headers, peer)?;
    let remote_link_control = state.read().await.remote_link_control.clone();
    let mut control = remote_link_control.lock().await;
    // The supervisor may have been installed by a reload while this request
    // waited for the control lock. Snapshot it only after serializing.
    let (supervisor, startup_status) = {
        let state = state.read().await;
        (
            state.remote_link.clone(),
            state.remote_link_startup_status.clone(),
        )
    };
    let previous_inhibit = control.update_inhibited;
    if request.update_install {
        control.update_inhibited = true;
    }
    let Some(supervisor) = supervisor else {
        return Ok(Json(
            startup_status.unwrap_or(RemoteLinkStatus::Off { reason: None }),
        ));
    };
    match supervisor.stop().await {
        Ok(()) => Ok(Json(RemoteLinkStatus::Off { reason: None })),
        Err(_) => {
            control.update_inhibited = previous_inhibit;
            Err(control_error(RemoteLinkError::StopFailed))
        }
    }
}

fn control_error(error: RemoteLinkError) -> ServerError {
    ServerError::Structured {
        status: axum::http::StatusCode::SERVICE_UNAVAILABLE,
        body: serde_json::to_value(RemoteLinkStatus::Error { error })
            .expect("remote link status is serializable"),
    }
}

fn require_person(
    headers: &HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
) -> Result<(), ServerError> {
    let peer_is_loopback =
        peer.is_some_and(|Extension(ConnectInfo(address))| address.ip().is_loopback());
    if peer_is_loopback && crate::memory_routes::caller_is_person(headers) {
        Ok(())
    } else {
        Err(ServerError::ValidationError(
            "Only you can control the remote link.".into(),
        ))
    }
}

fn map_status(status: SupervisorStatus) -> RemoteLinkStatus {
    match status {
        SupervisorStatus::Off => RemoteLinkStatus::Off { reason: None },
        SupervisorStatus::Starting => RemoteLinkStatus::Starting,
        SupervisorStatus::Connected { relay_url, .. } => RemoteLinkStatus::Connected {
            relay_url: relay_url.and_then(safe_relay_url),
        },
        SupervisorStatus::Error { error } if error == "Remote link authorization expired" => {
            RemoteLinkStatus::Retrying {
                attempt: None,
                next_retry_at: None,
                retry_reason: Some(RemoteLinkRetryReason::AuthorizationRejected),
            }
        }
        SupervisorStatus::Error { error } if is_retrying_status(&error) => {
            RemoteLinkStatus::Retrying {
                attempt: None,
                next_retry_at: None,
                retry_reason: None,
            }
        }
        SupervisorStatus::Error { .. } => RemoteLinkStatus::Error {
            error: RemoteLinkError::SupervisorUnavailable,
        },
    }
}

fn is_retrying_status(error: &str) -> bool {
    matches!(
        error,
        "Remote link is reconnecting"
            | "Remote link authorization expired"
            | "Remote link configuration is invalid"
            | "Remote link settings could not be read"
    )
}

fn safe_relay_url(value: String) -> Option<String> {
    let url = url::Url::parse(&value).ok()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host_str()? != "relay.wenlan.app"
        || url.path() != "/mcp"
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port().is_some()
    {
        return None;
    }
    Some(format!("https://relay.wenlan.app{}", url.path()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Method, Request, StatusCode},
    };
    use std::fs;
    use tempfile::tempdir;
    use tower::ServiceExt;

    #[test]
    fn loopback_origin_preserves_listener_family_and_port() {
        assert_eq!(
            loopback_origin_for_listener("[::1]:7878".parse().unwrap()),
            "http://[::1]:7878"
        );
        assert_eq!(
            loopback_origin_for_listener("[::]:7878".parse().unwrap()),
            "http://[::1]:7878"
        );
        assert_eq!(
            loopback_origin_for_listener("0.0.0.0:7879".parse().unwrap()),
            "http://127.0.0.1:7879"
        );
    }

    #[test]
    fn reload_uses_the_saved_listener_origin() {
        assert_eq!(
            origin_for_reload("http://[::1]:7878", 7878),
            "http://[::1]:7878"
        );
    }

    #[test]
    fn explicit_scratch_data_root_disables_remote_link_without_override() {
        let temp = tempdir().unwrap();
        let executable = temp.path().join("wenlan-server");
        fs::write(&executable, b"").unwrap();
        fs::write(temp.path().join("wenlan-mcp"), b"").unwrap();
        assert!(
            supervisor_config("http://127.0.0.1:7878".into(), &executable, true, None,)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn explicit_remote_link_directory_allows_scratch_data_root() {
        let temp = tempdir().unwrap();
        let executable = temp.path().join("wenlan-server");
        fs::write(&executable, b"").unwrap();
        fs::write(temp.path().join("wenlan-mcp"), b"").unwrap();
        let store = temp.path().join("isolated-link");
        let config = supervisor_config(
            "http://127.0.0.1:7878".into(),
            &executable,
            true,
            Some(store.clone()),
        )
        .unwrap()
        .unwrap();
        assert_eq!(config.store_dir, store);
        assert_eq!(config.mcp_binary, temp.path().join("wenlan-mcp"));
    }

    #[test]
    fn missing_sidecar_is_reported_without_path_fallback() {
        let temp = tempdir().unwrap();
        let executable = temp.path().join("wenlan-server");
        fs::write(&executable, b"").unwrap();
        assert!(matches!(
            supervisor_config(
                "http://127.0.0.1:7878".into(),
                &executable,
                true,
                Some(temp.path().join("isolated-link"))
            ),
            Err(RemoteLinkInitError::MissingSidecar)
        ));
    }

    #[test]
    fn relay_status_only_exposes_the_allowlisted_https_endpoint() {
        assert_eq!(
            safe_relay_url("https://relay.wenlan.app/mcp".into()),
            Some("https://relay.wenlan.app/mcp".into())
        );
        assert_eq!(
            safe_relay_url("https://user:secret@relay.wenlan.app/mcp".into()),
            None
        );
        assert_eq!(
            safe_relay_url("https://relay.wenlan.app/mcp?token=secret".into()),
            None
        );
        assert_eq!(
            safe_relay_url("https://relay.wenlan.app/other".into()),
            None
        );
        assert_eq!(safe_relay_url("http://relay.wenlan.app/mcp".into()), None);
    }

    #[test]
    fn internal_errors_are_not_forwarded_to_the_status_wire() {
        for retrying in [
            "Remote link is reconnecting",
            "Remote link authorization expired",
            "Remote link configuration is invalid",
            "Remote link settings could not be read",
        ] {
            assert_eq!(
                map_status(SupervisorStatus::Error {
                    error: retrying.into(),
                }),
                RemoteLinkStatus::Retrying {
                    attempt: None,
                    next_retry_at: None,
                    retry_reason: if retrying == "Remote link authorization expired" {
                        Some(RemoteLinkRetryReason::AuthorizationRejected)
                    } else {
                        None
                    },
                },
                "known retry status should not claim supervisor unavailability"
            );
        }
        let status = map_status(SupervisorStatus::Error {
            error: "token=secret /private/path".into(),
        });
        assert_eq!(
            status,
            RemoteLinkStatus::Error {
                error: RemoteLinkError::SupervisorUnavailable,
            }
        );
    }

    #[tokio::test]
    async fn routes_require_the_person_key_and_return_typed_status() {
        let state = std::sync::Arc::new(tokio::sync::RwLock::new(crate::state::ServerState::new()));
        let denied = crate::router::build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/remote-link/status")
                    .header(
                        "x-wenlan-caller",
                        wenlan_types::requests::PERSON_CALLER_VALUE,
                    )
                    .extension(ConnectInfo::<SocketAddr>(
                        "127.0.0.1:50000".parse().unwrap(),
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let allowed = crate::router::build_router(state)
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/remote-link/status")
                    .header(
                        "x-wenlan-caller",
                        wenlan_types::requests::PERSON_CALLER_VALUE,
                    )
                    .header(
                        wenlan_types::requests::PERSON_KEY_HEADER,
                        crate::person_key::test_key(),
                    )
                    .extension(ConnectInfo::<SocketAddr>(
                        "127.0.0.1:50000".parse().unwrap(),
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(allowed.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(allowed.into_body(), 1024)
            .await
            .unwrap();
        let status: RemoteLinkStatus = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            status,
            RemoteLinkStatus::Error {
                error: RemoteLinkError::SupervisorUnavailable,
            }
        );

        let no_supervisor_stop = crate::router::build_router(std::sync::Arc::new(
            tokio::sync::RwLock::new(crate::state::ServerState::new()),
        ))
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/remote-link/stop")
                .header("content-type", "application/json")
                .header(
                    "x-wenlan-caller",
                    wenlan_types::requests::PERSON_CALLER_VALUE,
                )
                .header(
                    wenlan_types::requests::PERSON_KEY_HEADER,
                    crate::person_key::test_key(),
                )
                .extension(ConnectInfo::<SocketAddr>(
                    "127.0.0.1:50000".parse().unwrap(),
                ))
                .body(Body::from(r#"{"update_install":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(no_supervisor_stop.status(), StatusCode::OK);
        let body = axum::body::to_bytes(no_supervisor_stop.into_body(), 1024)
            .await
            .unwrap();
        let status: RemoteLinkStatus = serde_json::from_slice(&body).unwrap();
        assert_eq!(status, RemoteLinkStatus::Off { reason: None });

        let reload_without_binary = crate::router::build_router(std::sync::Arc::new(
            tokio::sync::RwLock::new(crate::state::ServerState::new()),
        ))
        .oneshot(person_request(
            Method::POST,
            "/api/remote-link/reload",
            "{}",
        ))
        .await
        .unwrap();
        assert_eq!(reload_without_binary.status(), StatusCode::OK);
        let body = axum::body::to_bytes(reload_without_binary.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<RemoteLinkStatus>(&body).unwrap(),
            RemoteLinkStatus::Off {
                reason: Some(RemoteLinkOffReason::SidecarMissing),
            }
        );
    }

    #[tokio::test]
    async fn reload_reports_missing_sidecar_after_supervisor_was_initialized() {
        let directory = tempdir().unwrap();
        let missing_binary = directory.path().join("wenlan-mcp");
        let supervisor = wenlan_remote_link::supervisor::RemoteLinkSupervisor::new(
            wenlan_remote_link::supervisor::RemoteLinkConfig {
                store_dir: directory.path().join("relay-v1"),
                mcp_binary: missing_binary,
                daemon_origin_url: "http://127.0.0.1:7878".into(),
            },
        );
        let state = std::sync::Arc::new(tokio::sync::RwLock::new(crate::state::ServerState::new()));
        state.write().await.remote_link = Some(std::sync::Arc::new(supervisor));

        let reload = crate::router::build_router(state.clone())
            .oneshot(person_request(
                Method::POST,
                "/api/remote-link/reload",
                "{}",
            ))
            .await
            .unwrap();
        assert_eq!(reload.status(), StatusCode::OK);
        let body = axum::body::to_bytes(reload.into_body(), 1024)
            .await
            .unwrap();
        let expected = RemoteLinkStatus::Off {
            reason: Some(RemoteLinkOffReason::SidecarMissing),
        };
        assert_eq!(
            serde_json::from_slice::<RemoteLinkStatus>(&body).unwrap(),
            expected
        );

        let status = crate::router::build_router(state)
            .oneshot(person_request(Method::GET, "/api/remote-link/status", ""))
            .await
            .unwrap();
        let body = axum::body::to_bytes(status.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<RemoteLinkStatus>(&body).unwrap(),
            expected
        );
    }

    #[test]
    fn production_data_directory_classification_keeps_profile_enabled() {
        let temp = tempdir().unwrap();
        let executable = temp.path().join("wenlan-server");
        fs::write(&executable, b"").unwrap();
        fs::write(temp.path().join("wenlan-mcp"), b"").unwrap();
        let config = supervisor_config(
            "http://127.0.0.1:7878".into(),
            &executable,
            false,
            Some(temp.path().join("separate-profile")),
        )
        .unwrap()
        .expect("installed data roots allow profile resume");
        assert_eq!(config.store_dir, temp.path().join("separate-profile"));
    }

    #[tokio::test]
    async fn web_access_is_bound_to_the_space_it_was_allowed_into() {
        let temp = tempdir().unwrap();
        let db = wenlan_core::db::MemoryDB::new(
            &temp.path().join("db"),
            std::sync::Arc::new(wenlan_core::events::NoopEmitter),
        )
        .await
        .unwrap();
        let supervisor = wenlan_remote_link::supervisor::RemoteLinkSupervisor::new(
            wenlan_remote_link::supervisor::RemoteLinkConfig {
                store_dir: temp.path().join("profile"),
                mcp_binary: temp.path().join("wenlan-mcp"),
                daemon_origin_url: "http://127.0.0.1:7878".into(),
            },
        );
        let store = supervisor.store();
        let off = store.configure(None, "Trip").unwrap();
        store.enable(off.revision()).unwrap();
        let bound = || {
            store
                .load()
                .unwrap()
                .unwrap()
                .space_id()
                .map(str::to_string)
        };

        let first = db.create_space("Trip", None, false).await.unwrap().id;
        bind_web_access_space(&supervisor, Some(&db)).await;
        assert_eq!(bound().as_deref(), Some(first.as_str()));
        // Another Space with the name does not take its place on a restart.
        db.delete_space("Trip", "delete").await.unwrap();
        let second = db.create_space("Trip", None, false).await.unwrap().id;
        assert_ne!(first, second);
        bind_web_access_space(&supervisor, Some(&db)).await;
        assert_eq!(bound().as_deref(), Some(first.as_str()));
    }

    #[test]
    fn relative_remote_link_directory_is_rejected() {
        let temp = tempdir().unwrap();
        let executable = temp.path().join("wenlan-server");
        fs::write(&executable, b"").unwrap();
        assert!(matches!(
            supervisor_config(
                "http://127.0.0.1:7878".into(),
                &executable,
                false,
                Some(std::path::PathBuf::from("relative-profile")),
            ),
            Err(RemoteLinkInitError::RelativeStoreOverride)
        ));
    }

    #[tokio::test]
    async fn updater_stop_holds_reload_until_explicit_recovery() {
        let directory = tempdir().unwrap();
        let store = wenlan_remote_link::remote_relay::store::Store::in_directory(
            directory.path().join("relay-v1"),
        );
        let profile = store.configure(None, "review").unwrap();
        let supervisor = wenlan_remote_link::supervisor::RemoteLinkSupervisor::new(
            wenlan_remote_link::supervisor::RemoteLinkConfig {
                store_dir: directory.path().join("relay-v1"),
                mcp_binary: directory.path().join("missing-wenlan-mcp"),
                daemon_origin_url: "http://127.0.0.1:7878".into(),
            },
        );
        assert!(!profile.enabled());
        let state = std::sync::Arc::new(tokio::sync::RwLock::new(crate::state::ServerState::new()));
        state.write().await.remote_link = Some(std::sync::Arc::new(supervisor));

        let stop = crate::router::build_router(state.clone())
            .oneshot(person_request(
                Method::POST,
                "/api/remote-link/stop",
                r#"{"update_install":true}"#,
            ))
            .await
            .unwrap();
        assert_eq!(stop.status(), StatusCode::OK);

        let router = crate::router::build_router(state.clone());
        let first_reload = router.clone().oneshot(person_request(
            Method::POST,
            "/api/remote-link/reload",
            "{}",
        ));
        let second_reload = router.oneshot(person_request(
            Method::POST,
            "/api/remote-link/reload",
            "{}",
        ));
        let (first, second) = tokio::join!(first_reload, second_reload);
        assert_eq!(first.unwrap().status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(second.unwrap().status(), StatusCode::SERVICE_UNAVAILABLE);

        let recovery = crate::router::build_router(state)
            .oneshot(person_request(
                Method::POST,
                "/api/remote-link/reload",
                r#"{"update_recovery":true}"#,
            ))
            .await
            .unwrap();
        assert_eq!(recovery.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn reload_reads_supervisor_after_waiting_for_control_lock() {
        let directory = tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "remote_link_routes::tests::reload_reads_supervisor_after_waiting_for_control_lock_child",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("WENLAN_REMOTE_LINK_RELOAD_RACE_CHILD", "1")
            .env("WENLAN_DATA_DIR", directory.path().join("scratch-data"))
            .env_remove("WENLAN_REMOTE_LINK_DIR")
            .env("WENLAN_NO_AUTOSTART", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "child test failed:\n{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[allow(clippy::await_holding_lock)]
    #[ignore = "run by reload_reads_supervisor_after_waiting_for_control_lock"]
    #[tokio::test]
    async fn reload_reads_supervisor_after_waiting_for_control_lock_child() {
        if std::env::var_os("WENLAN_REMOTE_LINK_RELOAD_RACE_CHILD").is_none() {
            return;
        }

        let state = std::sync::Arc::new(tokio::sync::RwLock::new(crate::state::ServerState::new()));
        let control = state.read().await.remote_link_control.clone();
        let control_guard = control.lock().await;
        let router = crate::router::build_router(state.clone());
        let mut reload = Box::pin(router.oneshot(person_request(
            Method::POST,
            "/api/remote-link/reload",
            "{}",
        )));
        // One explicit poll guarantees the handler has reached its wait on
        // the control lock before the supervisor slot changes.
        assert!(futures::poll!(reload.as_mut()).is_pending());

        let directory = tempdir().unwrap();
        let supervisor =
            std::sync::Arc::new(wenlan_remote_link::supervisor::RemoteLinkSupervisor::new(
                wenlan_remote_link::supervisor::RemoteLinkConfig {
                    store_dir: directory.path().join("installed-link"),
                    mcp_binary: directory.path().join("missing-wenlan-mcp"),
                    daemon_origin_url: "http://127.0.0.1:7878".into(),
                },
            ));
        state.write().await.remote_link = Some(supervisor);
        drop(control_guard);

        let response = reload.await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            state.read().await.remote_link.is_none(),
            "reload must reconcile the supervisor installed while it waited"
        );
    }

    #[cfg(unix)]
    #[cfg(unix)]
    #[tokio::test]
    async fn saved_profile_starts_sidecar_and_stop_terminates_it() {
        use axum::{extract::ws::WebSocketUpgrade, response::Response, Json, Router};
        use std::time::{SystemTime, UNIX_EPOCH};

        #[derive(Clone)]
        struct RelayFixture {
            expires_at: u64,
            pending_until: u64,
            events: std::sync::Arc<std::sync::Mutex<Vec<&'static str>>>,
        }

        async fn prepare_reverse(
            axum::extract::State(fixture): axum::extract::State<RelayFixture>,
        ) -> (StatusCode, Json<serde_json::Value>) {
            fixture.events.lock().unwrap().push("prepare");
            (
                StatusCode::CREATED,
                Json(serde_json::json!({
                    "id": "d".repeat(64),
                    "managementToken": "m".repeat(64),
                    "expiresAt": fixture.expires_at,
                    "pendingUntil": fixture.pending_until,
                })),
            )
        }

        async fn reverse_status(
            axum::extract::State(fixture): axum::extract::State<RelayFixture>,
        ) -> Json<serde_json::Value> {
            fixture.events.lock().unwrap().push("status");
            Json(serde_json::json!({ "connected": true, "generation": 1 }))
        }

        async fn reverse_connect(
            upgrade: WebSocketUpgrade,
            headers: HeaderMap,
            axum::extract::State(fixture): axum::extract::State<RelayFixture>,
        ) -> Response {
            fixture.events.lock().unwrap().push("connect");
            let authorization = format!("Bearer {}", "m".repeat(64));
            let device_id = "d".repeat(64);
            assert_eq!(
                headers
                    .get("authorization")
                    .and_then(|value| value.to_str().ok()),
                Some(authorization.as_str())
            );
            assert_eq!(
                headers
                    .get("x-wenlan-device-id")
                    .and_then(|value| value.to_str().ok()),
                Some(device_id.as_str())
            );
            let mut response =
                upgrade
                    .protocols(["wenlan.reverse.v1"])
                    .on_upgrade(|mut socket| async move {
                        while let Some(message) = socket.recv().await {
                            if matches!(message, Ok(axum::extract::ws::Message::Close(_))) {
                                break;
                            }
                        }
                    });
            response
                .headers_mut()
                .insert("x-wenlan-connection-id", "a".repeat(64).parse().unwrap());
            response
        }

        let temp = tempdir().unwrap();
        let store_dir = temp.path().join("relay-v1");
        let store = wenlan_remote_link::remote_relay::store::Store::in_directory(store_dir.clone());
        let profile = store.configure(None, "review").unwrap();
        let profile = store.enable(profile.revision()).unwrap();
        assert!(profile.enabled());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let relay = Router::new()
            .route("/devices/reverse", axum::routing::post(prepare_reverse))
            .route(
                "/devices/reverse/status",
                axum::routing::get(reverse_status),
            )
            .route(
                "/devices/reverse/connect",
                axum::routing::get(reverse_connect),
            )
            .with_state(RelayFixture {
                expires_at: now + 86_400_000,
                pending_until: now + 30_000,
                events: events.clone(),
            });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let relay_origin = format!("http://{}", listener.local_addr().unwrap());
        let relay_task = tokio::spawn(async move { axum::serve(listener, relay).await.unwrap() });

        let test_binary = std::env::current_exe().unwrap();
        let stub_log = temp.path().join("stub.log");
        let child_diagnostics = temp.path().join("child-diagnostics.log");
        let review_child = wenlan_remote_link::supervisor::ReviewChildCommand {
            executable: "/bin/sh".into(),
            prefix_args: vec![
                "-c".into(),
                "printf 'shell-start\\n' >> \"$WENLAN_REMOTE_LINK_TEST_DIAGNOSTICS\"; exec \"$WENLAN_REMOTE_LINK_TEST_STUB_BINARY\" --exact remote_link_routes::tests::stub_mcp_child_entry --nocapture 2>> \"$WENLAN_REMOTE_LINK_TEST_DIAGNOSTICS\"".into(),
                "remote-link-test-child".into(),
            ],
            append_mcp_args: false,
            environment: vec![
                ("WENLAN_REMOTE_LINK_TEST_STUB".into(), "1".into()),
                (
                    "WENLAN_REMOTE_LINK_TEST_STUB_BINARY".into(),
                    test_binary.as_os_str().to_owned(),
                ),
                (
                    "WENLAN_REMOTE_LINK_TEST_DIAGNOSTICS".into(),
                    child_diagnostics.as_os_str().to_owned(),
                ),
                (
                    "WENLAN_REMOTE_LINK_TEST_STUB_LOG".into(),
                    stub_log.as_os_str().to_owned(),
                ),
            ],
            port_environment: Some("WENLAN_REMOTE_LINK_TEST_STUB_PORT".into()),
        };

        let config = wenlan_remote_link::supervisor::RemoteLinkConfig {
            store_dir: store_dir.clone(),
            mcp_binary: test_binary.clone(),
            daemon_origin_url: "http://127.0.0.1:7878".into(),
        };
        let supervisor = std::sync::Arc::new(
            wenlan_remote_link::supervisor::RemoteLinkSupervisor::new_with_review_child(
                config,
                &relay_origin,
                review_child,
            )
            .unwrap(),
        );
        let state = std::sync::Arc::new(tokio::sync::RwLock::new(crate::state::ServerState::new()));
        state.write().await.remote_link = Some(supervisor.clone());
        supervisor.start_from_saved_profile().await.unwrap();
        let owner_path = store_dir.join("query-owner.json");
        let startup = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if matches!(
                    supervisor.status().await,
                    SupervisorStatus::Connected { .. }
                ) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(
            startup.is_ok(),
            "saved profile did not connect: {:?}, saved profile enabled: {:?}, child executable exists: {}, relay origin: {}, relay events: {:?}, owner receipt: {}, child log: {:?}, child diagnostics: {:?}",
            supervisor.status().await,
            store.load().ok().flatten().map(|profile| profile.enabled()),
            test_binary.is_file(),
            relay_origin,
            events.lock().unwrap(),
            owner_path.exists(),
            fs::read_to_string(&stub_log).ok(),
            fs::read_to_string(&child_diagnostics).ok()
        );

        assert!(store.load().unwrap().unwrap().device().is_some());
        assert_eq!(
            fs::read_to_string(&child_diagnostics)
                .unwrap()
                .matches("shell-start")
                .count(),
            1,
            "the supervisor must wait for the first slow helper instead of restarting it"
        );
        let owner: serde_json::Value =
            serde_json::from_slice(&fs::read(&owner_path).unwrap()).unwrap();
        let pid = owner["pid"].as_u64().expect("sidecar PID receipt") as u32;
        let status_response = crate::router::build_router(state.clone())
            .oneshot(person_request(Method::GET, "/api/remote-link/status", ""))
            .await
            .unwrap();
        assert_eq!(status_response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(status_response.into_body(), 1024)
            .await
            .unwrap();
        let status: RemoteLinkStatus = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            status,
            RemoteLinkStatus::Connected {
                relay_url: Some("https://relay.wenlan.app/mcp".into())
            }
        );

        let probe_response = crate::router::build_router(state.clone())
            .oneshot(person_request(Method::POST, "/api/remote-link/test", "{}"))
            .await
            .unwrap();
        assert_eq!(probe_response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(probe_response.into_body(), 1024)
            .await
            .unwrap();
        let probe: RemoteLinkTestResponse = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            probe,
            RemoteLinkTestResponse {
                connected: true,
                error: None
            }
        );

        let stop_response = crate::router::build_router(state)
            .oneshot(person_request(
                Method::POST,
                "/api/remote-link/stop",
                r#"{"update_install":true}"#,
            ))
            .await
            .unwrap();
        assert_eq!(stop_response.status(), StatusCode::OK);
        assert!(
            !owner_path.exists(),
            "stopped child ownership receipt is removed"
        );
        let mut system = sysinfo::System::new();
        system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        assert!(system.process(sysinfo::Pid::from_u32(pid)).is_none());
        relay_task.abort();
    }

    #[cfg(unix)]
    #[test]
    fn stub_mcp_child_entry() {
        if std::env::var("WENLAN_REMOTE_LINK_TEST_STUB").as_deref() != Ok("1") {
            return;
        }
        let log_path = std::env::var("WENLAN_REMOTE_LINK_TEST_STUB_LOG").unwrap();
        std::fs::write(&log_path, "entered").unwrap();
        use axum::{extract::State, response::IntoResponse, routing::get, Json, Router};
        #[derive(Clone)]
        struct ConnectorFixture {
            token: String,
            space: String,
        }
        let port = std::env::var("WENLAN_REMOTE_LINK_TEST_STUB_PORT")
            .unwrap()
            .parse::<u16>()
            .unwrap();
        std::fs::write(&log_path, "port").unwrap();
        let fixture = ConnectorFixture {
            token: std::env::var("WENLAN_REMOTE_MCP_TOKEN").unwrap(),
            space: std::env::var("WENLAN_SPACE").unwrap(),
        };
        std::fs::write(&log_path, "environment").unwrap();
        let app = Router::new()
            .route(
                "/connector-info",
                get(
                    |State(fixture): State<ConnectorFixture>, headers: HeaderMap| async move {
                        if headers
                            .get("authorization")
                            .and_then(|value| value.to_str().ok())
                            != Some(format!("Bearer {}", fixture.token).as_str())
                        {
                            return StatusCode::UNAUTHORIZED.into_response();
                        }
                        Json(serde_json::json!({
                            "contract_version": 1,
                            "server": "wenlan-mcp",
                            "tool_profile": "query-only",
                            "space": fixture.space,
                            "authentication": "bearer",
                        }))
                        .into_response()
                    },
                ),
            )
            .with_state(fixture);
        std::fs::write(&log_path, "runtime").unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            std::fs::write(&log_path, "binding").unwrap();
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
                .await
                .unwrap();
            std::fs::write(&log_path, "bound").unwrap();
            axum::serve(listener, app).await.unwrap();
        });
    }

    fn person_request(method: Method, path: &'static str, body: &'static str) -> Request<Body> {
        person_request_from(method, path, body, "127.0.0.1:50000")
    }

    fn person_request_from(
        method: Method,
        path: &'static str,
        body: &'static str,
        peer: &'static str,
    ) -> Request<Body> {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header(
                "x-wenlan-caller",
                wenlan_types::requests::PERSON_CALLER_VALUE,
            )
            .header(
                wenlan_types::requests::PERSON_KEY_HEADER,
                crate::person_key::test_key(),
            )
            .body(Body::from(body))
            .unwrap();
        request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
            peer.parse().expect("test peer is a socket address"),
        ));
        request
    }

    #[tokio::test]
    async fn remote_link_routes_reject_person_key_from_non_loopback_peer() {
        for (method, path, body) in [
            (Method::GET, "/api/remote-link/status", ""),
            (Method::POST, "/api/remote-link/test", "{}"),
            (Method::POST, "/api/remote-link/notice/take", "{}"),
            (Method::POST, "/api/remote-link/reload", "{}"),
            (Method::POST, "/api/remote-link/stop", "{}"),
        ] {
            let response = crate::router::build_router(std::sync::Arc::new(
                tokio::sync::RwLock::new(crate::state::ServerState::new()),
            ))
            .oneshot(person_request_from(method, path, body, "192.0.2.7:50000"))
            .await
            .unwrap();

            assert_eq!(
                response.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{path}"
            );
        }
    }

    #[tokio::test]
    async fn stop_uses_supervisor_installed_while_waiting_for_control_lock() {
        let state = std::sync::Arc::new(tokio::sync::RwLock::new(crate::state::ServerState::new()));
        state.write().await.remote_link_startup_status = Some(RemoteLinkStatus::Error {
            error: RemoteLinkError::SupervisorUnavailable,
        });
        let control = state.read().await.remote_link_control.clone();
        let control_guard = control.lock().await;
        let state_for_stop = state.clone();
        let stop_task = tokio::spawn(async move {
            stop(
                State(state_for_stop),
                person_headers_for_test(),
                Some(Extension(ConnectInfo::<SocketAddr>(
                    "127.0.0.1:50000".parse().unwrap(),
                ))),
                Json(wenlan_types::remote_link::RemoteLinkStopRequest::default()),
            )
            .await
        });
        tokio::task::yield_now().await;

        let directory = tempdir().unwrap();
        let supervisor =
            std::sync::Arc::new(wenlan_remote_link::supervisor::RemoteLinkSupervisor::new(
                wenlan_remote_link::supervisor::RemoteLinkConfig {
                    store_dir: directory.path().join("remote-link"),
                    mcp_binary: directory.path().join("wenlan-mcp"),
                    daemon_origin_url: "http://127.0.0.1:7878".into(),
                },
            ));
        state.write().await.remote_link = Some(supervisor);
        drop(control_guard);

        let status = stop_task.await.unwrap().unwrap().0;
        assert_eq!(status, RemoteLinkStatus::Off { reason: None });
    }

    fn person_headers_for_test() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-wenlan-caller",
            wenlan_types::requests::PERSON_CALLER_VALUE.parse().unwrap(),
        );
        headers.insert(
            wenlan_types::requests::PERSON_KEY_HEADER,
            crate::person_key::test_key().parse().unwrap(),
        );
        headers
    }
}
