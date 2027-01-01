// SPDX-License-Identifier: Apache-2.0
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

/// Server-specific errors
#[derive(Debug)]
pub enum ServerError {
    DbNotInitialized,
    BadRequest(String),
    SearchFailed(String),
    IngestFailed(String),
    Internal(String),
    /// The daemon reached an upstream service (an LLM endpoint) and that
    /// service failed or refused the request. Mapped to 502 so a client can
    /// tell "LM Studio answered 401" apart from a daemon fault.
    Upstream(String),
    Conflict(String),
    AgentDisabled(String),
    PageStopped,
    NotFound(String),
    ValidationError(String),
    QualityGateRejected {
        reason: String,
        detail: String,
        similar_to: Option<String>,
    },
    ChatImport(String),
    /// A route-owned wire contract: the exact status and JSON body pass
    /// through untouched. First consumer: the page-draft error codes the
    /// desktop editor parses (`app/ui/lib/tauri.ts` `parsePageDraftError`).
    Structured {
        status: StatusCode,
        body: serde_json::Value,
    },
    MemberProblem {
        status: StatusCode,
        body: crate::member_view::MemberProblem,
    },
}

impl std::fmt::Display for ServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServerError::DbNotInitialized => write!(f, "Database not initialized"),
            ServerError::BadRequest(msg) => write!(f, "Bad request: {}", msg),
            ServerError::SearchFailed(msg) => write!(f, "Search failed: {}", msg),
            ServerError::IngestFailed(msg) => write!(f, "Ingest failed: {}", msg),
            ServerError::Internal(msg) => write!(f, "Internal error: {}", msg),
            ServerError::Upstream(msg) => write!(f, "Upstream error: {}", msg),
            ServerError::Conflict(msg) => write!(f, "Conflict: {}", msg),
            ServerError::PageStopped => f.write_str(wenlan_types::responses::PAGE_STOPPED),
            ServerError::AgentDisabled(msg) => write!(f, "Agent disabled: {}", msg),
            ServerError::NotFound(msg) => write!(f, "Not found: {}", msg),
            ServerError::ValidationError(msg) => write!(f, "Validation error: {}", msg),
            ServerError::QualityGateRejected { detail, .. } => {
                write!(f, "Quality gate rejected: {}", detail)
            }
            ServerError::ChatImport(msg) => write!(f, "Chat import failed: {}", msg),
            ServerError::Structured { body, .. } => write!(f, "{}", body),
            ServerError::MemberProblem { body, .. } => f.write_str(body.message()),
        }
    }
}

impl std::error::Error for ServerError {}

impl IntoResponse for ServerError {
    fn into_response(self) -> Response {
        self.respond(|failure| {
            let pages = wenlan_core::config::load_config().knowledge_path_or_default();
            what_to_fix(failure, &pages)
        })
    }
}

/// What is wrong with this computer that explains `failure`, if anything.
fn what_to_fix(failure: &str, pages: &std::path::Path) -> Option<(StatusCode, &'static str)> {
    use wenlan_types::responses::{DISK_FULL, LIBRARY_LOCKED, PAGES_FOLDER_LOCKED};
    // The pages can be on another disk than the library.
    if wenlan_core::pages_folder::found_no_room(failure)
        || wenlan_core::disk::is_full(&wenlan_core::config::data_root())
    {
        return Some((StatusCode::INSUFFICIENT_STORAGE, DISK_FULL));
    }
    // A waiting note that meets this stays waiting: the note is fine.
    if wenlan_types::responses::library_is_locked(failure) {
        return Some((StatusCode::INTERNAL_SERVER_ERROR, LIBRARY_LOCKED));
    }
    // Any other failure has its own cause, whatever the pages folder takes.
    (wenlan_core::pages_folder::was_refused(failure)
        && wenlan_core::pages_folder::refuses_new_files(pages))
    .then_some((StatusCode::INTERNAL_SERVER_ERROR, PAGES_FOLDER_LOCKED))
}

impl ServerError {
    fn respond(self, what_to_fix: impl Fn(&str) -> Option<(StatusCode, &'static str)>) -> Response {
        if let ServerError::QualityGateRejected {
            reason,
            detail,
            similar_to,
        } = self
        {
            let body = Json(json!({
                "status": "rejected",
                "reason": reason,
                "detail": detail,
                "similar_to": similar_to,
            }));
            return (StatusCode::UNPROCESSABLE_ENTITY, body).into_response();
        }
        if let ServerError::Structured { status, body } = self {
            return (status, Json(body)).into_response();
        }
        if let ServerError::MemberProblem { status, body } = self {
            return crate::member_view::MemberResponse::json(status, body).into_response();
        }

        // `IngestFailed` answers 400 with the database's own words.
        let own_failure = matches!(
            self,
            ServerError::Internal(_) | ServerError::IngestFailed(_)
        );
        let (status, error_message) = match self {
            ServerError::DbNotInitialized => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Database not initialized".to_string(),
            ),
            ServerError::BadRequest(msg) => (StatusCode::BAD_REQUEST, msg),
            ServerError::SearchFailed(msg) => (StatusCode::BAD_REQUEST, msg),
            ServerError::IngestFailed(msg) => (StatusCode::BAD_REQUEST, msg),
            ServerError::Internal(msg) => (StatusCode::INTERNAL_SERVER_ERROR, msg),
            ServerError::Upstream(msg) => (StatusCode::BAD_GATEWAY, msg),
            ServerError::Conflict(msg) => (StatusCode::CONFLICT, msg),
            ServerError::PageStopped => {
                return (StatusCode::FORBIDDEN, wenlan_types::responses::PAGE_STOPPED)
                    .into_response()
            }
            ServerError::AgentDisabled(msg) => (StatusCode::FORBIDDEN, msg),
            ServerError::NotFound(msg) => (StatusCode::NOT_FOUND, msg),
            ServerError::ValidationError(msg) => (StatusCode::UNPROCESSABLE_ENTITY, msg),
            ServerError::ChatImport(msg) => (StatusCode::BAD_REQUEST, msg),
            ServerError::QualityGateRejected { .. }
            | ServerError::Structured { .. }
            | ServerError::MemberProblem { .. } => {
                unreachable!()
            }
        };

        // While the disk is full, or when a locked pages folder refused a file,
        // a failure of the daemon's own is about that: what the database or the system says
        // then ("constraint failed", say) helps nobody.
        let fix = if own_failure {
            what_to_fix(&error_message)
        } else {
            None
        };
        let (status, error_message) = match fix {
            Some((status, says)) => {
                tracing::warn!(error = %error_message, says, "request failed");
                (status, says.to_string())
            }
            None => (status, error_message),
        };

        // The caller may drop the message (the MCP passes on only known
        // reason codes), so a refused or failed request is logged here.
        // Without this a 422 from the repair plan left no trace anywhere.
        if status == StatusCode::UNPROCESSABLE_ENTITY || status.is_server_error() {
            tracing::warn!(status = status.as_u16(), error = %error_message, "request refused");
        }

        let body = Json(json!({
            "error": error_message,
        }));

        (status, body).into_response()
    }
}

impl From<wenlan_core::WenlanError> for ServerError {
    fn from(err: wenlan_core::WenlanError) -> Self {
        match err {
            wenlan_core::WenlanError::AgentDisabled(msg)
                if msg == wenlan_types::responses::PAGE_STOPPED =>
            {
                ServerError::PageStopped
            }
            wenlan_core::WenlanError::AgentDisabled(msg) => ServerError::AgentDisabled(msg),
            wenlan_core::WenlanError::Conflict(msg) => ServerError::Conflict(msg),
            wenlan_core::WenlanError::Validation(msg) => ServerError::ValidationError(msg),
            wenlan_core::WenlanError::TeamRulesProposalRefused { .. } => {
                ServerError::ValidationError(
                    wenlan_core::shared_space::OUTDATED_HOST_EDIT_MESSAGE.into(),
                )
            }
            wenlan_core::WenlanError::NotFound(msg) => ServerError::NotFound(msg),
            other => ServerError::Internal(other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ux_cli_4_only_the_daemons_own_failure_on_a_full_disk_is_about_the_disk() {
        let sqlite = || "SQLite failure: `constraint failed`".to_string();
        for (error, full, status) in [
            (ServerError::Internal(sqlite()), true, 507),
            (ServerError::IngestFailed(sqlite()), true, 507),
            (ServerError::Internal(sqlite()), false, 500),
            (ServerError::NotFound(sqlite()), true, 404),
        ] {
            let response = error.respond(|_| {
                full.then_some((
                    StatusCode::INSUFFICIENT_STORAGE,
                    wenlan_types::responses::DISK_FULL,
                ))
            });
            assert_eq!(response.status().as_u16(), status);
            let body = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let said = if status == 507 {
                wenlan_types::responses::DISK_FULL.to_string()
            } else {
                sqlite()
            };
            assert_eq!(body["error"], said);
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn ux_cli_4_only_a_refused_file_is_about_the_locked_pages_folder() {
        // A folder the system refuses even to an administrator.
        let locked = std::path::Path::new("/sys");
        let refused = "write_page: IO error: Permission denied (os error 13)";
        assert_eq!(
            what_to_fix(refused, locked).map(|(_, says)| says),
            Some(wenlan_types::responses::PAGES_FOLDER_LOCKED)
        );
        assert!(what_to_fix("LLM not available for correction", locked).is_none());
        let open = tempfile::tempdir().unwrap();
        // A note this meets is not at fault, so it is no refusal of it (4xx).
        let library = "SQLite failure: `attempt to write a readonly database`";
        assert_eq!(
            what_to_fix(library, open.path()),
            Some((
                StatusCode::INTERNAL_SERVER_ERROR,
                wenlan_types::responses::LIBRARY_LOCKED
            ))
        );
        assert!(what_to_fix(refused, open.path()).is_none());
        // Pages on a full disk of their own.
        let no_room = "write_page: IO error: No space left on device (os error 28)";
        assert_eq!(
            what_to_fix(no_room, open.path()).map(|(_, says)| says),
            Some(wenlan_types::responses::DISK_FULL)
        );
    }
}
