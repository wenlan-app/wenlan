// SPDX-License-Identifier: Apache-2.0
//! Credential-free status returned by the daemon's remote-link controls.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "snake_case")]
pub struct RemoteLinkReloadRequest {
    /// Clears the daemon's updater inhibit after a failed install recovery.
    pub update_recovery: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "snake_case")]
pub struct RemoteLinkStopRequest {
    /// Prevents concurrent profile reloads from restarting the sidecar during
    /// an app update handoff.
    pub update_install: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RemoteLinkTestResponse {
    pub connected: bool,
    pub error: Option<RemoteLinkError>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RemoteLinkNotice {
    Stopped,
    Expired,
}

/// Observable remote-link supervisor state.
///
/// This wire type deliberately excludes relay URLs, process output, profile
/// data, and credentials. A daemon can safely expose it to the local app.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RemoteLinkStatus {
    Off {
        reason: Option<RemoteLinkOffReason>,
    },
    Starting,
    Connected {
        relay_url: Option<String>,
    },
    Retrying {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        attempt: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next_retry_at: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_reason: Option<RemoteLinkRetryReason>,
    },
    Error {
        error: RemoteLinkError,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteLinkOffReason {
    SidecarMissing,
    ScratchDataDirectory,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteLinkRetryReason {
    AuthorizationRejected,
}

/// Fixed, non-sensitive remote-link error categories for the status wire type.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteLinkError {
    SupervisorUnavailable,
    StartupFailed,
    ReloadFailed,
    StopFailed,
}

#[cfg(test)]
mod tests {
    use super::RemoteLinkStatus;

    #[test]
    fn status_wire_shape_has_no_fields_that_can_carry_secrets() {
        let value = serde_json::to_value(RemoteLinkStatus::Retrying {
            attempt: Some(3),
            next_retry_at: Some(1_800_000_000),
            retry_reason: None,
        })
        .unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "status": "retrying",
                "attempt": 3,
                "next_retry_at": 1_800_000_000u64,
            })
        );
        let authorization_retry = serde_json::to_value(RemoteLinkStatus::Retrying {
            attempt: None,
            next_retry_at: None,
            retry_reason: Some(super::RemoteLinkRetryReason::AuthorizationRejected),
        })
        .unwrap();
        assert_eq!(
            authorization_retry,
            serde_json::json!({
                "status": "retrying",
                "retry_reason": "authorization_rejected",
            })
        );
        assert_eq!(
            serde_json::to_value(RemoteLinkStatus::Connected { relay_url: None }).unwrap(),
            serde_json::json!({ "status": "connected", "relay_url": null })
        );
        assert_eq!(
            serde_json::to_value(RemoteLinkStatus::Off {
                reason: Some(super::RemoteLinkOffReason::SidecarMissing),
            })
            .unwrap(),
            serde_json::json!({ "status": "off", "reason": "sidecar_missing" })
        );
    }
}
