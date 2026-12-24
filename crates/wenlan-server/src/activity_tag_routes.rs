// SPDX-License-Identifier: Apache-2.0
use crate::error::ServerError;
use crate::route_registry::{delete, get, put, TrackedRouter};
use crate::state::{ServerState, SharedState};
use axum::{
    extract::{Path, RawQuery, State},
    response::Json,
};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/activities", get(handle_list_activities))
        .route("/api/tags", get(handle_list_tags))
        .route("/api/tags/{name}", delete(handle_delete_tag))
        .route("/api/suggest-tags", get(handle_suggest_tags))
        .route(
            "/api/documents/{source_id}/tags",
            put(handle_set_document_tags).post(handle_patch_document_tag),
        )
}

// =====================================================================
// Batch 5 — Activity and tags
// =====================================================================

/// GET /api/activities
pub async fn handle_list_activities(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
    RawQuery(raw_query): RawQuery,
) -> Result<Json<wenlan_types::responses::ActivityResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let requested_limit: usize = params
        .get("limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(50);
    let actions: Vec<String> = params
        .get("actions")
        .into_iter()
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .filter(|action| !action.is_empty())
        .map(str::to_owned)
        .collect();
    let filtered = !actions.is_empty();
    let limit = if filtered
        && actions
            .iter()
            .all(|action| matches!(action.as_str(), "forget" | "memory_restore"))
    {
        usize::MAX
    } else {
        requested_limit.clamp(1, 1000)
    };
    let agent_name = params.get("agent_name").cloned();
    let since: Option<i64> = params.get("since").and_then(|v| v.parse().ok());
    // Both asked for: changes win.
    let flag = |name: &str| params.get(name).is_some_and(|v| v == "true");
    let only = if flag("changes_only") {
        wenlan_core::db::ActivityOnly::Changes
    } else if flag("reads_only") {
        wenlan_core::db::ActivityOnly::Reads
    } else {
        wenlan_core::db::ActivityOnly::All
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let actions = filtered.then_some(actions.as_slice());
    // An encoded name (`%73paces`) is still the Spaces ask, never the whole
    // library; its commas may be encoded, so its value is one name.
    let asked = activity_spaces(raw_query.as_deref()).or_else(|| {
        params.get("spaces").map(|value| {
            Some(value.trim().to_string())
                .filter(|space| !space.is_empty())
                .into_iter()
                .collect()
        })
    });
    let scoped = asked.clone();
    let activities = match asked {
        None => db
            .list_agent_activity_filtered_scoped(
                limit,
                agent_name.as_deref(),
                since,
                &scope,
                actions,
                only,
            )
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?,
        Some(spaces) => {
            // A Space header never widens: only the listed Spaces equal to it stay.
            let header = header_space
                .as_deref()
                .map(str::trim)
                .filter(|h| !h.is_empty());
            let mut merged = Vec::new();
            for space in spaces
                .iter()
                .filter(|space| header.is_none_or(|h| h == space.as_str()))
            {
                // A team Space this library does not hold has nothing to list,
                // and only a named Space is one: never the unfiled pages.
                let scope =
                    match wenlan_core::read_scope::resolve_read_scope(&db, Some(space)).await {
                        Ok(wenlan_core::read_scope::ReadScope::Space(_)) => {
                            crate::read_scope::effective_read_scope(&db, Some(space), None).await?
                        }
                        Ok(_) | Err(wenlan_core::read_scope::ReadScopeResolveError::Unknown(_)) => {
                            continue
                        }
                        Err(_) => {
                            crate::read_scope::effective_read_scope(&db, Some(space), None).await?
                        }
                    };
                if !matches!(scope, wenlan_core::read_scope::ReadScope::Space(_)) {
                    continue;
                }
                merged.extend(
                    db.list_agent_activity_filtered_scoped(
                        limit,
                        agent_name.as_deref(),
                        since,
                        &scope,
                        actions,
                        only,
                    )
                    .await
                    .map_err(|e| ServerError::Internal(e.to_string()))?,
                );
            }
            merged.sort_by(|a, b| b.timestamp.cmp(&a.timestamp).then(b.id.cmp(&a.id)));
            merged.dedup_by_key(|activity| activity.id);
            merged.truncate(limit);
            merged
        }
    };
    let activities =
        wenlan_core::truth_adapter::redact_page_activity_detail(&db, &view.grant, activities)
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(wenlan_types::responses::ActivityResponse {
        activities,
        spaces: scoped,
    }))
}

/// The `spaces` query value, split on its literal commas before each name is
/// decoded, so a Space named with a comma stays one name. `None` when absent;
/// present but empty is no Spaces at all.
fn activity_spaces(raw_query: Option<&str>) -> Option<Vec<String>> {
    let raw = raw_query?.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (key == "spaces").then_some(value)
    })?;
    Some(
        raw.split(',')
            .filter_map(|piece| {
                url::form_urlencoded::parse(format!("v={piece}").as_bytes())
                    .next()
                    .map(|(_, value)| value.trim().to_string())
            })
            .filter(|space| !space.is_empty())
            .collect(),
    )
}

/// GET /api/tags
pub async fn handle_list_tags(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
) -> Result<Json<wenlan_types::responses::TagsResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let projection = db
        .list_tags_scoped(&scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(wenlan_types::responses::TagsResponse {
        tags: projection.tags,
        document_tags: projection.document_tags,
    }))
}

/// DELETE /api/tags/{name}
pub async fn handle_delete_tag(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(name): Path<String>,
) -> Result<Json<wenlan_types::responses::SuccessResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    db.delete_tag(&name)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(wenlan_types::responses::SuccessResponse { ok: true }))
}

/// PUT /api/documents/{source_id}/tags
pub async fn handle_set_document_tags(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(source_id): Path<String>,
    Json(req): Json<wenlan_types::requests::SetDocumentTagsRequest>,
) -> Result<Json<wenlan_types::responses::TagsResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let source = document_tag_source(&req).to_string();
    let tags = db
        .set_document_tags(&source, &source_id, req.tags)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(wenlan_types::responses::TagsResponse {
        tags,
        document_tags: HashMap::new(),
    }))
}

/// POST /api/documents/{source_id}/tags
pub async fn handle_patch_document_tag(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(source_id): Path<String>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Json(req): Json<wenlan_types::requests::PatchDocumentTagRequest>,
) -> Result<Json<wenlan_types::responses::SuccessResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let action = match req.action {
        wenlan_types::requests::DocumentTagAction::Add => "add",
        wenlan_types::requests::DocumentTagAction::Remove => "remove",
    };
    db.patch_document_tag(&req.source, &source_id, &req.tag, action, &scope)
        .await?;
    Ok(Json(wenlan_types::responses::SuccessResponse { ok: true }))
}

fn document_tag_source(req: &wenlan_types::requests::SetDocumentTagsRequest) -> &str {
    req.source
        .as_deref()
        .map(str::trim)
        .filter(|source| !source.is_empty())
        .unwrap_or("memory")
}

#[derive(Debug, Deserialize)]
pub struct SuggestTagsQuery {
    pub source: String,
    pub source_id: String,
    /// Optional caller-side hint — the Tauri app passes the name of the
    /// active application at the document's timestamp (activities are
    /// tracked in-process there, not in the DB).
    #[serde(default)]
    pub activity_app: Option<String>,
}

/// GET /api/suggest-tags?source=...&source_id=...&activity_app=...
///
/// Returns candidate tag names derived from a document's chunked content
/// and title, optionally augmented with a caller-supplied activity app
/// name, and with already-assigned tags filtered out.
pub async fn handle_suggest_tags(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    axum::extract::Query(query): axum::extract::Query<SuggestTagsQuery>,
) -> Result<Json<wenlan_types::responses::TagsResponse>, ServerError> {
    // Read phase: clone db Arc, drop guard, then fetch existing tags from DB.
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let (existing, chunks) = db
        .get_tag_suggestion_inputs_scoped(&query.source, &query.source_id, &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .ok_or_else(|| ServerError::NotFound("memory not found".to_string()))?;

    let chunk_contents: Vec<String> = chunks.iter().map(|c| c.content.clone()).collect();
    let title = chunks.first().map(|c| c.title.clone()).unwrap_or_default();

    let mut tags = wenlan_core::tags::suggest_tags_for_document(&chunk_contents, &title, &existing);

    // Merge caller-side activity hint (app name), respecting dedup + the
    // "not already assigned" filter.
    if let Some(app) = query.activity_app {
        let normalized = app.trim().to_lowercase();
        if !normalized.is_empty()
            && !existing.iter().any(|t| t == &normalized)
            && !tags.iter().any(|t| t == &normalized)
        {
            tags.push(normalized);
            tags.sort();
        }
    }

    Ok(Json(wenlan_types::responses::TagsResponse {
        tags,
        document_tags: HashMap::new(),
    }))
}

#[cfg(test)]
mod tag_route_tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn activity_limit_is_clamped_for_zero_and_large_values() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(dir.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        for _ in 0..1001 {
            db.log_agent_activity("test", "search", &[], None, "")
                .await
                .unwrap();
        }
        let app = crate::router::build_router(Arc::new(RwLock::new(ServerState {
            db: Some(db),
            ..Default::default()
        })));

        for (limit, expected) in [("0", 1), ("5000", 1000)] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/activities?limit={limit}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = axum::body::to_bytes(response.into_body(), 1_048_576)
                .await
                .unwrap();
            let payload: wenlan_types::responses::ActivityResponse =
                serde_json::from_slice(&bytes).unwrap();
            assert_eq!(payload.activities.len(), expected);
        }
    }

    #[tokio::test]
    async fn activity_limit_only_lifts_for_memory_removal_filters() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(dir.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        for _ in 0..1001 {
            db.log_agent_activity("test", "forget", &[], None, "")
                .await
                .unwrap();
            db.log_agent_activity("test", "search", &[], None, "")
                .await
                .unwrap();
        }
        let app = crate::router::build_router(Arc::new(RwLock::new(ServerState {
            db: Some(db),
            ..Default::default()
        })));
        for (actions, expected) in [
            ("forget,memory_restore", 1001),
            ("forget,search", 1000),
            ("search", 1000),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/activities?limit=5000&actions={actions}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let bytes = axum::body::to_bytes(response.into_body(), 1_048_576)
                .await
                .unwrap();
            let payload: wenlan_types::responses::ActivityResponse =
                serde_json::from_slice(&bytes).unwrap();
            assert_eq!(payload.activities.len(), expected);
        }
    }

    #[tokio::test]
    async fn activity_changes_only_leaves_reads_out() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(dir.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        for action in ["store", "page_read", "skill_reported", "search", "read"] {
            db.log_agent_activity("test", action, &[], None, "")
                .await
                .unwrap();
        }
        let app = crate::router::build_router(Arc::new(RwLock::new(ServerState {
            db: Some(db),
            ..Default::default()
        })));
        for (query, expected) in [
            (
                "",
                vec!["page_read", "read", "search", "skill_reported", "store"],
            ),
            ("?changes_only=true", vec!["skill_reported", "store"]),
            ("?reads_only=true", vec!["page_read", "read", "search"]),
            (
                "?changes_only=true&reads_only=true",
                vec!["skill_reported", "store"],
            ),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/activities{query}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let bytes = axum::body::to_bytes(response.into_body(), 1_048_576)
                .await
                .unwrap();
            let payload: wenlan_types::responses::ActivityResponse =
                serde_json::from_slice(&bytes).unwrap();
            let mut actions: Vec<_> = payload.activities.into_iter().map(|a| a.action).collect();
            actions.sort();
            assert_eq!(actions, expected, "{query}");
        }
    }

    async fn patch_fixture() -> (
        tempfile::TempDir,
        Arc<wenlan_core::db::MemoryDB>,
        crate::router::AppRouter,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(dir.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        for space in ["Research", "Other"] {
            db.create_space(space, None, false).await.unwrap();
        }
        let fixture = libsql::Builder::new_local(dir.path().join("origin_memory.db"))
            .build()
            .await
            .unwrap();
        let conn = fixture.connect().unwrap();
        for source in ["file", "memory"] {
            conn.execute(
                "INSERT INTO memories (id,content,source,source_id,title,chunk_index,last_modified,chunk_type,space)
                 VALUES (?1,'Indexed source',?2,'shared','Document',0,1,'text','Research')",
                libsql::params![format!("{source}-row"), source],
            ).await.unwrap();
        }
        drop(conn);
        db.set_document_tags("file", "shared", vec!["keep".into()])
            .await
            .unwrap();
        let app = crate::router::build_router(Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..Default::default()
        })));
        (dir, db, app)
    }

    async fn patch_http(
        app: crate::router::AppRouter,
        space: &str,
        tag: &str,
        action: &str,
    ) -> StatusCode {
        app.oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/documents/shared/tags")
                .header("content-type", "application/json")
                .header("X-Origin-Space", space)
                .body(Body::from(
                    serde_json::json!({
                        "source":"file", "tag":tag, "action":action
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
    }

    #[tokio::test]
    async fn patch_document_tag_http_add_remove_preserves_concurrent_tags_and_source_kind() {
        let (_dir, db, app) = patch_fixture().await;
        let (left, right) = tokio::join!(
            patch_http(app.clone(), "Research", " Alpha ", "add"),
            patch_http(app.clone(), "Research", "beta", "add"),
        );
        assert_eq!((left, right), (StatusCode::OK, StatusCode::OK));
        assert_eq!(
            patch_http(app.clone(), "Research", "ALPHA", "add").await,
            StatusCode::OK
        );
        assert_eq!(
            db.get_document_tags("file", "shared").await.unwrap(),
            vec!["alpha", "beta", "keep"]
        );
        assert_eq!(
            patch_http(app, "Research", "alpha", "remove").await,
            StatusCode::OK
        );
        assert_eq!(
            db.get_document_tags("file", "shared").await.unwrap(),
            vec!["beta", "keep"]
        );
        assert!(db
            .get_document_tags("memory", "shared")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn patch_document_tag_http_refuses_wrong_space_without_mutation() {
        let (_dir, db, app) = patch_fixture().await;
        assert_eq!(
            patch_http(app, "Other", "keep", "remove").await,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            db.get_document_tags("file", "shared").await.unwrap(),
            vec!["keep"]
        );
    }

    #[tokio::test]
    async fn patch_document_tag_http_rejects_unknown_action_without_mutation() {
        let (_dir, db, app) = patch_fixture().await;
        assert_eq!(
            patch_http(app, "Research", "keep", "replace").await,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            db.get_document_tags("file", "shared").await.unwrap(),
            vec!["keep"]
        );
    }

    #[test]
    fn document_tag_source_prefers_request_source() {
        let req = wenlan_types::requests::SetDocumentTagsRequest {
            source: Some("manual".to_string()),
            tags: vec!["rust".to_string()],
        };

        assert_eq!(document_tag_source(&req), "manual");
    }

    #[test]
    fn document_tag_source_defaults_to_memory_for_old_payloads() {
        let req = wenlan_types::requests::SetDocumentTagsRequest {
            source: None,
            tags: vec!["rust".to_string()],
        };

        assert_eq!(document_tag_source(&req), "memory");
    }
}
