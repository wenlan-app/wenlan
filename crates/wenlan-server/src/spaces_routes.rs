// SPDX-License-Identifier: Apache-2.0
use crate::error::ServerError;
use crate::route_registry::{get, post, put, TrackedRouter};
use crate::state::{ServerState, SharedState};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::Json,
};
use serde::Deserialize;
use std::sync::Arc;
use tokio::sync::RwLock;
use wenlan_types::requests::{CreateSpaceRequest, SetDefaultSpaceRequest};
use wenlan_types::responses::{CreatedSpace, DefaultSpaceResponse};

pub(crate) async fn registered_request_space(
    db: &wenlan_core::db::MemoryDB,
    requested: &Option<String>,
    context: &str,
) -> Result<Option<String>, ServerError> {
    let proposed = requested
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let registered = db
        .registered_space_or_none(requested.as_deref())
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    if registered.is_none() {
        if let Some(space) = proposed {
            tracing::warn!(
                "[memory] ignoring unregistered space {:?} for {}; using unscoped fallback",
                space,
                context
            );
        }
    }
    Ok(registered)
}

pub(crate) fn register_core(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route(
            "/api/spaces",
            crate::route_registry::member_get(handle_list_spaces).post(handle_create_space),
        )
        .route(
            "/api/spaces/default",
            get(handle_get_default_space)
                .put(handle_set_default_space)
                .delete(handle_clear_default_space),
        )
        .route(
            "/api/spaces/{name}",
            put(handle_update_space).delete(handle_delete_space),
        )
        .route("/api/spaces/{from}/move-to/{to}", post(handle_move_space))
}

// ===== Space CRUD Handlers =====

#[derive(Debug, Deserialize)]
pub struct UpdateSpaceRequest {
    pub new_name: Option<String>,
    pub description: Option<String>,
}

pub async fn handle_get_default_space(
    State(state): State<Arc<RwLock<ServerState>>>,
) -> Result<Json<DefaultSpaceResponse>, ServerError> {
    let db = {
        let state = state.read().await;
        state.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    Ok(Json(DefaultSpaceResponse {
        space: db.get_default_space().await?,
    }))
}

pub async fn handle_set_default_space(
    State(state): State<Arc<RwLock<ServerState>>>,
    Json(request): Json<SetDefaultSpaceRequest>,
) -> Result<Json<DefaultSpaceResponse>, ServerError> {
    let db = {
        let state = state.read().await;
        state.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    Ok(Json(DefaultSpaceResponse {
        space: Some(db.set_default_space(&request.space_id).await?),
    }))
}

pub async fn handle_clear_default_space(
    State(state): State<Arc<RwLock<ServerState>>>,
) -> Result<StatusCode, ServerError> {
    let db = {
        let state = state.read().await;
        state.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    db.clear_default_space().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn handle_list_spaces(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: axum::http::HeaderMap,
    crate::space_header::SpaceHeader(pinned): crate::space_header::SpaceHeader,
) -> Result<
    crate::page_routes::PageResponse<
        Vec<wenlan_core::db::Space>,
        Vec<wenlan_core::member_view::MemberSpace>,
    >,
    ServerError,
> {
    use crate::page_routes::PageResponse;
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    if !crate::team_actor::can_read_private_memories(&headers) {
        let space = crate::team_actor::required_space(pinned.as_deref())?;
        let space = db.get_space_without_private_counts(space).await?;
        return Ok(PageResponse::Member(
            space.into_iter().map(Into::into).collect(),
        ));
    }
    Ok(PageResponse::Local(db.list_spaces().await?))
}

pub async fn handle_create_space(
    headers: axum::http::HeaderMap,
    State(state): State<Arc<RwLock<ServerState>>>,
    Json(req): Json<CreateSpaceRequest>,
) -> Result<Json<CreatedSpace>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    // A share left behind by an earlier Space of this name is not this one's.
    let name = req.project.as_ref().map_or(req.name.trim(), |p| &p.name);
    end_leftover_shares(&db, name).await?;
    if let Some(project) = &req.project {
        let found = db.project_space(project).await?;
        wake_embedding_for_memories(found.joined.len() as u32);
        if found.made {
            let agent = crate::memory_routes::extract_agent_name(&headers, None);
            let detail = serde_json::json!({
                "space": found.space.name,
                "id": found.space.id,
                "joined": found.joined_visible,
            });
            if let Err(error) = db
                .log_agent_activity(&agent, "space_made", &[], None, &detail.to_string())
                .await
            {
                tracing::warn!("Failed to log the new Space: {error}");
            }
        }
        return Ok(Json(CreatedSpace {
            space: found.space,
            made: found.made,
            joined: found.joined_visible,
        }));
    }
    let space = db
        .create_space(&req.name, req.description.as_deref(), false)
        .await
        .map_err(ServerError::from)?;
    Ok(Json(CreatedSpace {
        space,
        made: true,
        joined: 0,
    }))
}

pub async fn handle_update_space(
    view: crate::truth_guard::TruthView,
    headers: axum::http::HeaderMap,
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(name): Path<String>,
    Json(req): Json<UpdateSpaceRequest>,
) -> Result<Json<wenlan_core::db::Space>, ServerError> {
    let new_name = req.new_name.as_deref().unwrap_or(&name);
    if new_name.trim() != name {
        crate::team_routes::team_space_person(&headers, &name, true).await?;
        // A new name rewrites every page and its file.
        let db = { state.read().await.db.clone() }.ok_or(ServerError::DbNotInitialized)?;
        db.require_space_pages(&view.grant, &name).await?;
    }
    let space =
        crate::team_routes::rename_space(&state, &name, new_name, req.description.as_deref())
            .await?;
    Ok(Json(space))
}

pub async fn handle_delete_space(
    view: crate::truth_guard::TruthView,
    headers: axum::http::HeaderMap,
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(name): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let (db, page_root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    crate::team_routes::team_space_person(&headers, &name, false).await?;
    // A paused team Space of this name is not the one being deleted.
    let scope = wenlan_core::shared_space::Scope::Space(name.clone());
    let settings = wenlan_core::shared_space::settings_path();
    let another = wenlan_core::shared_space::hosted_share_pause(&db, &settings, &scope)
        .await?
        .is_some();
    // Their files name the Space, so they are written again once it is gone.
    let pages = match &page_root {
        Some(_) => {
            db.list_pages_by_space("active", Some(&name), 1_000_000, 0)
                .await?
        }
        None => Vec::new(),
    };
    db.require_space_pages(&view.grant, &name).await?;
    let given_back = db.remove_space(&name).await?;
    if let Some(root) = page_root.filter(|_| given_back && !pages.is_empty()) {
        let db = db.clone();
        tokio::spawn(async move {
            let files = wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root, &db);
            if let Err(error) = files.rewrite_page_files(&db, &pages).await {
                tracing::warn!("[spaces] files of a removed Space not rewritten: {error}");
            }
        });
    }
    if !another {
        end_space_share(&name)?;
    }
    Ok(Json(serde_json::json!({"deleted": name})))
}

pub async fn handle_move_space(
    view: crate::truth_guard::TruthView,
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(limited): crate::space_header::SpaceHeader,
    Path((from, to)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    if limited.is_some() {
        return Err(ServerError::ValidationError(
            "this caller is limited to one Space, so it cannot move one Space into another".into(),
        ));
    }
    // `From<WenlanError>` keeps `Validation` (a refused merge) a 400, not a 500.
    db.require_space_pages(&view.grant, &from).await?;
    db.require_space_pages(&view.grant, &to).await?;
    let affected = db.reassign_memories_space(&from, &to).await?;
    Ok(Json(serde_json::json!({"affected": affected})))
}

pub(crate) fn register_extended(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/spaces/{name}/pin", post(handle_pin_space))
        .route("/api/spaces/{name}/confirm", post(handle_confirm_space))
        .route("/api/spaces/reorder", post(handle_reorder_space))
        .route(
            "/api/sidebar/order",
            get(handle_get_sidebar_order).put(handle_set_sidebar_order),
        )
        .route("/api/spaces/{name}/star", post(handle_toggle_space_starred))
        .route("/api/spaces/{name}/shared/sync", post(handle_shared_sync))
        .route(
            "/api/spaces/{name}/shared",
            get(handle_shared_status).delete(handle_shared_leave),
        )
        .route("/api/pages/{id}/shared/sync", post(handle_page_shared_sync))
        .route(
            "/api/pages/{id}/shared",
            get(handle_page_shared_status).delete(handle_page_shared_leave),
        )
        .route("/api/library/shared/sync", post(handle_library_shared_sync))
        .route("/api/library/shared/main", post(handle_library_shared_main))
        .route(
            "/api/library/shared",
            get(handle_library_shared_status).delete(handle_library_shared_leave),
        )
        .route("/api/shared", get(handle_shared_list))
        .route("/api/shared/folder", post(handle_shared_folder))
        .route(
            "/api/documents/{source_id}/space",
            post(handle_set_document_space),
        )
}

/// The name other members see for this person: the one asked for, else
/// the profile's.
pub(crate) async fn shared_member_name(
    db: &wenlan_core::db::MemoryDB,
    asked: Option<&str>,
) -> Result<String, ServerError> {
    if let Some(name) = asked.map(str::trim).filter(|name| !name.is_empty()) {
        return Ok(name.to_string());
    }
    if let Some(name) = wenlan_core::shared_space::person_name(db).await? {
        return Ok(name);
    }
    // No display name yet: the computer account's name becomes it, so the
    // person sees and changes it in Settings, where every share reads it.
    let Some(name) = computer_user_name() else {
        return Err(ServerError::ValidationError(
            "no name to show the others: set a display name in Settings".into(),
        ));
    };
    if let Some(profile) = db
        .get_profile()
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
    {
        db.update_profile(&profile.id, None, Some(&name), None, None, None)
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?;
    }
    Ok(name)
}

/// The full name of this computer's account, else the account name.
///
/// Each lookup simply fails where it does not apply, so one code path serves
/// every platform: `id -F` prints the full name on macOS (and errors on GNU
/// `id`), the passwd entry carries it on other Unix systems, and Windows has
/// neither, so it falls through to `USERNAME`.
fn computer_user_name() -> Option<String> {
    let clean = |name: String| {
        let name = name.trim().to_string();
        (!name.is_empty()).then_some(name)
    };
    if std::env::var_os("WENLAN_TEST_NO_COMPUTER_NAME").is_some() {
        return None;
    }
    if let Some(name) = std::process::Command::new("id")
        .arg("-F")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| clean(String::from_utf8_lossy(&out.stdout).into_owned()))
    {
        return Some(name);
    }
    let account = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .and_then(clean)?;
    std::fs::read_to_string("/etc/passwd")
        .ok()
        .and_then(|passwd| {
            passwd.lines().find_map(|line| {
                let fields: Vec<&str> = line.split(':').collect();
                (fields.first() == Some(&account.as_str()))
                    .then(|| fields.get(4).and_then(|gecos| gecos.split(',').next()))
                    .flatten()
                    .map(str::to_string)
            })
        })
        .and_then(clean)
        .or(Some(account))
}

fn shared_folder_path(folder: &str) -> Result<std::path::PathBuf, ServerError> {
    let path = std::path::PathBuf::from(folder.trim());
    if !path.is_absolute() {
        return Err(ServerError::ValidationError(format!(
            "folder must be an absolute path (got {folder:?})"
        )));
    }
    Ok(path)
}

/// The library in `folder` and the one here, when the person has to say yes
/// before they come together. Without that question, this computer belongs to
/// that library from now on.
pub(crate) async fn meet(
    state: &SharedState,
    folder: &std::path::Path,
) -> Result<Option<wenlan_types::shared_space::TwoLibraries>, ServerError> {
    let settings = wenlan_core::shared_space::settings_path();
    if !wenlan_core::shared_space::has_strangers(&settings, folder).await? {
        return Ok(None);
    }
    let db = state.read().await.db.clone();
    let db = db.ok_or(ServerError::DbNotInitialized)?;
    let rules = rules_and_skills_here().await?;
    Ok(wenlan_core::shared_space::meet(&db, &settings, folder, rules).await?)
}

/// Not counted is an error, never none: nobody would be asked.
async fn rules_and_skills_here() -> Result<wenlan_core::shared_space::RulesHere, ServerError> {
    let counted = crate::rulesync_routes::rules_and_skills_here().await;
    counted.map_err(|error| ServerError::Internal(format!("your rules: {error:#}")))
}

/// Before each pass: a computer with nothing of its own joins the library
/// its cloud drive brought late, without a question.
pub(crate) async fn meet_late(state: &SharedState) {
    let settings = wenlan_core::shared_space::settings_path();
    let scope = wenlan_core::shared_space::Scope::Library;
    let share = wenlan_core::shared_space::share_settings_at(&settings, &scope);
    let Ok(Some(share)) = share else {
        return;
    };
    if let Err(error) = meet(state, std::path::Path::new(&share.folder)).await {
        tracing::debug!("[shared_space] the library's folder is looked at next time: {error:?}");
    }
}

pub(crate) async fn shared_sync(
    state: &Arc<RwLock<ServerState>>,
    scope: wenlan_core::shared_space::Scope,
    req: wenlan_types::shared_space::SharedSyncRequest,
) -> Result<Json<wenlan_types::shared_space::SharedSyncCounts>, ServerError> {
    let (db, page_root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    let settings = wenlan_core::shared_space::settings_path();
    let whole = matches!(scope, wenlan_core::shared_space::Scope::Library);
    if req.bring_together.is_some() && !whole {
        return Err(ServerError::ValidationError(
            "only the whole library can be brought together with another one".into(),
        ));
    }
    if let Some(host) = req.host {
        return host_sync(&db, scope, host, &settings, page_root.as_deref()).await;
    }
    let folder = shared_folder_path(&req.folder)?;
    if let Some(library) = &req.bring_together {
        wenlan_core::shared_space::agree_to_library(&settings, &folder, library).await?;
    }
    if whole && meet(state, &folder).await?.is_some() {
        let asks = wenlan_core::shared_space::ASKS_FIRST;
        return Err(wenlan_core::error::WenlanError::Conflict(asks.into()).into());
    }
    let member_name = shared_member_name(&db, req.member_name.as_deref()).await?;
    let scope = match scope {
        wenlan_core::shared_space::Scope::Space(name) => wenlan_core::shared_space::Scope::Space(
            db.registered_space_or_none(Some(&name))
                .await
                .map_err(|e| ServerError::Internal(e.to_string()))?
                .ok_or_else(|| ServerError::NotFound(format!("no Space named {name:?}")))?,
        ),
        page => page,
    };
    // A hosted Space's identity on the team is its folder's: with another
    // folder the team library would answer nobody.
    if wenlan_core::shared_space::share_settings_at(&settings, &scope)?
        .is_some_and(|share| share.hosted && std::path::Path::new(&share.folder) != folder)
    {
        return Err(ServerError::ValidationError(
            "This Space is shared with your team from its own folder, so it cannot use another \
             one. Stop sharing it first."
                .into(),
        ));
    }
    let member_id = req
        .member_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    let counts = wenlan_core::shared_space::sync_space(
        &db,
        wenlan_core::shared_space::SyncTarget {
            scope: &scope,
            folder: &folder,
            member_name: &member_name,
            settings_path: &settings,
            knowledge_path: page_root.as_deref(),
            member_id,
            host: None,
            rules_edit_proposals: &[],
        },
    )
    .await?;
    wake_embedding_for_memories(counts.memories_applied);
    if wenlan_core::rulesync_personal::enabled() {
        crate::skill_grow::sync_rules_files_quietly(&db, page_root.as_deref()).await;
    }
    Ok(Json(counts))
}

/// Memories a library pass made here are stored without a vector: the
/// background embedding catch-up is asked to take them.
pub(crate) fn wake_embedding_for_memories(applied: u32) {
    if applied > 0 {
        crate::embedding_backfill::request();
    }
}

/// A Space synced through a team server: the server says who the key
/// belongs to (the member id and name) and whether they may use the Space;
/// this Wenlan keeps its copy of the server's folder under the data root.
/// The Space is made here when there is none with that name yet.
async fn host_sync(
    db: &wenlan_core::db::MemoryDB,
    scope: wenlan_core::shared_space::Scope,
    host: wenlan_types::shared_space::SharedHost,
    settings: &std::path::Path,
    page_root: Option<&std::path::Path>,
) -> Result<Json<wenlan_types::shared_space::SharedSyncCounts>, ServerError> {
    use wenlan_core::shared_space::{remote, HostLink, Scope};
    let Scope::Space(name) = scope else {
        return Err(ServerError::ValidationError(
            "a team server shares whole Spaces, not single pages".into(),
        ));
    };
    let (url, key) = crate::team_routes::join_parts(&host.code, host.key.as_deref())?;
    let remote_space = host
        .space
        .as_deref()
        .map(str::trim)
        .filter(|space| !space.is_empty())
        .unwrap_or(name.trim())
        .to_string();
    let rulesync = wenlan_core::rulesync_personal::enabled();
    let me = if rulesync {
        match wenlan_core::shared_space::team_space_grant_for_sync(
            settings,
            &url,
            &key,
            &remote_space,
        )
        .await
        {
            Ok(me) => me,
            Err(error) => {
                crate::skill_grow::sync_rules_files_quietly(db, page_root).await;
                return Err(error.into());
            }
        }
    } else {
        remote::me(&url, &key)
            .await
            .map_err(ServerError::ValidationError)?
    };
    let Some(remote_entry) = me.spaces.iter().find(|entry| entry.space == remote_space) else {
        if rulesync {
            crate::skill_grow::sync_rules_files_quietly(db, page_root).await;
        }
        return Err(ServerError::ValidationError(format!(
            "the team server does not let {} use {remote_space:?}",
            me.name
        )));
    };
    let space_id = remote_entry.id.clone();
    let space = match db
        .registered_space_or_none(Some(&name))
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
    {
        Some(space) => space,
        None => {
            db.create_space(name.trim(), None, false)
                .await
                .map_err(|e| ServerError::Internal(e.to_string()))?;
            db.registered_space_or_none(Some(&name))
                .await
                .map_err(|e| ServerError::Internal(e.to_string()))?
                .ok_or_else(|| ServerError::NotFound(format!("no Space named {name:?}")))?
        }
    };
    let folder = remote::mirror_folder(settings, &url, &remote_space);
    let rules_edit_proposals = if rulesync {
        crate::rulesync_routes::sent_edit_proposal_ids().unwrap_or_else(|error| {
            tracing::warn!(
                "[rulesync] could not inspect confirmed edits for manual Space sync: {error:#}"
            );
            Vec::new()
        })
    } else {
        Vec::new()
    };
    let scope = Scope::Space(space);
    let counts = wenlan_core::shared_space::sync_space(
        db,
        wenlan_core::shared_space::SyncTarget {
            scope: &scope,
            folder: &folder,
            member_name: &me.name,
            settings_path: settings,
            knowledge_path: page_root,
            member_id: Some(&me.member_id),
            host: Some(HostLink {
                url,
                key,
                space: remote_space.clone(),
                space_id,
            }),
            rules_edit_proposals: &rules_edit_proposals,
        },
    )
    .await;
    finish_host_rule_sync(
        &counts,
        rulesync,
        |proposal_ids| {
            crate::rulesync_routes::reopen_edits_after_old_host_refusal(proposal_ids)
                .map_err(|error| ServerError::Internal(error.to_string()))
        },
        || async {
            crate::skill_grow::sync_rules_files_quietly(db, page_root).await;
        },
    )
    .await?;
    Ok(Json(counts?))
}

pub(crate) async fn finish_host_rule_sync<R, S, F>(
    counts: &Result<wenlan_types::shared_space::SharedSyncCounts, wenlan_core::WenlanError>,
    rulesync: bool,
    reopen: R,
    sync_rules: S,
) -> Result<(), ServerError>
where
    R: FnOnce(&[String]) -> Result<(), ServerError>,
    S: FnOnce() -> F,
    F: std::future::Future<Output = ()>,
{
    if rulesync {
        if let Err(wenlan_core::WenlanError::TeamRulesProposalRefused { proposal_ids }) = counts {
            reopen(proposal_ids)?;
        }
        sync_rules().await;
    }
    Ok(())
}

async fn space_scope(
    state: &Arc<RwLock<ServerState>>,
    name: &str,
) -> Result<wenlan_core::shared_space::Scope, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let space = db
        .registered_space_or_none(Some(name))
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .ok_or_else(|| ServerError::NotFound(format!("no Space named {name:?}")))?;
    Ok(wenlan_core::shared_space::Scope::Space(space))
}

/// Off the async runtime: it reads the folder's `space.json`, which can take
/// up to the folder read wait on a cloud drive.
async fn shared_status(
    scope: wenlan_core::shared_space::Scope,
) -> Result<Json<wenlan_types::shared_space::SharedSyncStatus>, ServerError> {
    let settings = wenlan_core::shared_space::settings_path();
    tokio::task::spawn_blocking(move || {
        wenlan_core::shared_space::share_status_at(&settings, &scope)
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))??
    .map(Json)
    .ok_or_else(|| ServerError::NotFound("not shared from here".into()))
}

fn shared_leave(
    scope: &wenlan_core::shared_space::Scope,
) -> Result<Json<wenlan_types::responses::SuccessResponse>, ServerError> {
    let settings = wenlan_core::shared_space::settings_path();
    let hosted = wenlan_core::shared_space::share_settings_at(&settings, scope)?
        .filter(|share| share.hosted);
    if !wenlan_core::shared_space::leave_at(&settings, scope)? {
        return Err(ServerError::NotFound("not shared from here".into()));
    }
    if let Some(share) = hosted {
        forget_team_access(scope, &share.folder)?;
    }
    Ok(Json(wenlan_types::responses::SuccessResponse { ok: true }))
}

/// Ends the share of the Space `name`, which is gone, so a later Space of
/// the same name starts private. The shared folder keeps its files.
fn end_space_share(name: &str) -> Result<(), ServerError> {
    let scope = wenlan_core::shared_space::Scope::Space(name.to_string());
    let settings = wenlan_core::shared_space::settings_path();
    if let Some(share) = wenlan_core::shared_space::share_settings_at(&settings, &scope)? {
        wenlan_core::shared_space::leave_at(&settings, &scope)?;
        if share.hosted {
            forget_team_access(&scope, &share.folder)?;
        }
    }
    Ok(())
}

/// Ends any share left under `name`, in any letter case, by a Space that is
/// gone: the caller is about to give the name to another Space. The share of
/// a Space that is here is never touched, and one hosted for the team is
/// paused, not ended: only the person takes its pages from the team.
pub(crate) async fn end_leftover_shares(
    db: &wenlan_core::db::MemoryDB,
    name: &str,
) -> Result<(), ServerError> {
    let settings = wenlan_core::shared_space::settings_path();
    for (scope, share) in wenlan_core::shared_space::shares_at(&settings)? {
        let wenlan_core::shared_space::Scope::Space(shared) = &scope else {
            continue;
        };
        if shared.to_lowercase() != name.to_lowercase() || db.get_space(shared).await?.is_some() {
            continue;
        }
        if share.hosted {
            wenlan_core::shared_space::update_share(&settings, &scope, |share| {
                share.local_id.get_or_insert_default();
                share.paused = true;
            })?;
        } else {
            end_space_share(shared)?;
        }
    }
    Ok(())
}

/// A Space this server stops hosting for its team takes the team's access
/// to it and its pages in the team library along: a later Space of the same
/// name starts empty and open to nobody.
fn forget_team_access(
    scope: &wenlan_core::shared_space::Scope,
    folder: &str,
) -> Result<(), ServerError> {
    if let wenlan_core::shared_space::Scope::Space(name) = scope {
        wenlan_core::team::end_hosted_space(
            &wenlan_core::team::team_path(),
            name,
            std::path::Path::new(folder),
        )?;
    }
    Ok(())
}

/// POST /api/spaces/{name}/shared/sync — one sync pass of the Space's pages
/// with its shared folder (`wenlan_core::shared_space`). The first call
/// adds this person to the folder's `space.json` and remembers the folder.
/// Which pages are shared is decided by each page's own Space, never by a
/// request header. Returns counts only.
pub async fn handle_shared_sync(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(name): Path<String>,
    headers: axum::http::HeaderMap,
    Json(req): Json<wenlan_types::shared_space::SharedSyncRequest>,
) -> Result<Json<wenlan_types::shared_space::SharedSyncCounts>, ServerError> {
    if req.host.is_some() {
        crate::team_routes::joining_person(&headers)?;
    }
    shared_sync(&state, wenlan_core::shared_space::Scope::Space(name), req).await
}

/// GET /api/spaces/{name}/shared — how this Wenlan shares the Space (its
/// folder, member names) and the last sync pass since the daemon started:
/// when, the counts, and why it is paused if it is. 404 when the Space is
/// not shared from here.
pub async fn handle_shared_status(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(name): Path<String>,
) -> Result<Json<wenlan_types::shared_space::SharedSyncStatus>, ServerError> {
    shared_status(space_scope(&state, &name).await?).await
}

/// DELETE /api/spaces/{name}/shared — stops sharing the Space from here.
/// The pages here and everything in the folder stay as they are; a Space
/// hosted for the team takes the pages sent to it off the team.
pub async fn handle_shared_leave(
    headers: axum::http::HeaderMap,
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(name): Path<String>,
) -> Result<Json<wenlan_types::responses::SuccessResponse>, ServerError> {
    let name = name.trim().to_string();
    crate::team_routes::team_space_person(&headers, &name, false).await?;
    // A paused team Space may have no Space here any more.
    let scope = wenlan_core::shared_space::Scope::Space(name.clone());
    let settings = wenlan_core::shared_space::settings_path();
    if wenlan_core::shared_space::share_settings_at(&settings, &scope)?
        .is_some_and(|share| share.hosted)
    {
        return shared_leave(&scope);
    }
    shared_leave(&space_scope(&state, &name).await?)
}

/// POST /api/pages/{id}/shared/sync — one sync pass of one page shared
/// alone. The page is here, or it is the page the folder shares (joining
/// it: it is made here with no Space). Returns counts only.
pub async fn handle_page_shared_sync(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(id): Path<String>,
    Json(req): Json<wenlan_types::shared_space::SharedSyncRequest>,
) -> Result<Json<wenlan_types::shared_space::SharedSyncCounts>, ServerError> {
    shared_sync(&state, wenlan_core::shared_space::Scope::Page(id), req).await
}

/// GET /api/pages/{id}/shared — how this Wenlan shares one page alone.
pub async fn handle_page_shared_status(
    Path(id): Path<String>,
) -> Result<Json<wenlan_types::shared_space::SharedSyncStatus>, ServerError> {
    shared_status(wenlan_core::shared_space::Scope::Page(id)).await
}

/// DELETE /api/pages/{id}/shared — stops sharing one page from here.
pub async fn handle_page_shared_leave(
    Path(id): Path<String>,
) -> Result<Json<wenlan_types::responses::SuccessResponse>, ServerError> {
    shared_leave(&wenlan_core::shared_space::Scope::Page(id))
}

/// POST /api/library/shared/sync — one sync pass of the whole library with
/// its folder, between this person's own computers. The first call makes
/// the folder's `space.json` (or joins it as the member id in the request,
/// found in that file). Pages of a Space or a page that has its own share
/// stay in that share. Returns counts only.
pub async fn handle_library_shared_sync(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: axum::http::HeaderMap,
    Json(req): Json<wenlan_types::shared_space::SharedSyncRequest>,
) -> Result<Json<wenlan_types::shared_space::SharedSyncCounts>, ServerError> {
    crate::github_library_routes::not_a_way_in(req.folder.trim())?;
    if req.bring_together.is_some() {
        crate::github_folder_routes::only_the_person(&headers)?;
    }
    shared_sync(&state, wenlan_core::shared_space::Scope::Library, req).await
}

/// GET /api/library/shared — how this Wenlan shares the library.
pub async fn handle_library_shared_status(
) -> Result<Json<wenlan_types::shared_space::SharedSyncStatus>, ServerError> {
    shared_status(wenlan_core::shared_space::Scope::Library).await
}

/// POST /api/library/shared/main — makes one of the library's computers the
/// main one: it writes the phone read copy, takes the inbox and runs
/// background AI page writing. Returns the library's status.
pub async fn handle_library_shared_main(
    Json(req): Json<wenlan_types::shared_space::SetMainDeviceRequest>,
) -> Result<Json<wenlan_types::shared_space::SharedSyncStatus>, ServerError> {
    use wenlan_core::shared_space::{library, Scope};
    let settings = wenlan_core::shared_space::settings_path();
    let share = wenlan_core::shared_space::share_settings_at(&settings, &Scope::Library)?
        .ok_or_else(|| ServerError::NotFound("the library is not shared from here".into()))?;
    let device = req.device_id.trim().to_string();
    tokio::task::spawn_blocking(move || {
        library::set_main_device(std::path::Path::new(&share.folder), &device)
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))??;
    shared_status(Scope::Library).await
}

/// DELETE /api/library/shared — stops sharing the library from here; the
/// pages and the folder stay as they are. Only the person stops one that is
/// kept on GitHub.
pub async fn handle_library_shared_leave(
    headers: axum::http::HeaderMap,
) -> Result<Json<wenlan_types::responses::SuccessResponse>, ServerError> {
    if crate::github_library_routes::on_or_starting() {
        crate::github_folder_routes::only_the_person(&headers)?;
        crate::github_library_routes::stop()?;
        return Ok(Json(wenlan_types::responses::SuccessResponse { ok: true }));
    }
    // Whatever the person stops, signing in again does not bring it back.
    let was_to_come_back = crate::github_folder_routes::only_the_person(&headers).is_ok()
        && crate::github_library_routes::forget_before();
    match shared_leave(&wenlan_core::shared_space::Scope::Library) {
        Err(ServerError::NotFound(_)) if was_to_come_back => {
            Ok(Json(wenlan_types::responses::SuccessResponse { ok: true }))
        }
        left => left,
    }
}

/// GET /api/shared — every Space and page this Wenlan shares, with their
/// member names and last pass. No page text.
pub async fn handle_shared_list(
    State(state): State<SharedState>,
    view: crate::truth_guard::TruthView,
) -> Result<Json<wenlan_types::shared_space::SharedListResponse>, ServerError> {
    let settings = wenlan_core::shared_space::settings_path();
    // Off the async runtime: each share's `space.json` is read.
    let shares = tokio::task::spawn_blocking(move || {
        let mut shares = wenlan_core::shared_space::share_statuses_at(&settings)?;
        for share in &mut shares {
            if share.kind == wenlan_types::shared_space::SharedKind::Library {
                share.github = crate::github_library_routes::stands();
            }
        }
        Ok::<_, wenlan_core::error::WenlanError>(shares)
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))??;
    let mut shares = shares;
    if view.grant.is_tool() {
        let is_page = |share: &wenlan_types::shared_space::SharedSyncStatus| {
            share.kind == wenlan_types::shared_space::SharedKind::Page
        };
        let ids = shares
            .iter()
            .filter(|share| is_page(share))
            .map(|share| share.target.clone())
            .collect::<Vec<_>>();
        if !ids.is_empty() {
            let db = state
                .read()
                .await
                .db
                .clone()
                .ok_or(ServerError::DbNotInitialized)?;
            let stopped = db.stopped_pages(&view.grant, &ids).await?;
            shares.retain(|share| !is_page(share) || !stopped.contains(&share.target));
        }
    }
    Ok(Json(wenlan_types::shared_space::SharedListResponse {
        shares,
    }))
}

/// POST /api/shared/folder — what a folder shares (a Space or one page,
/// its name and member names), before joining it. `shared` is null when
/// the folder shares nothing yet.
pub async fn handle_shared_folder(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
    view: crate::truth_guard::TruthView,
    Json(req): Json<wenlan_types::shared_space::SharedFolderRequest>,
) -> Result<Json<wenlan_types::shared_space::SharedFolderResponse>, ServerError> {
    let folder = shared_folder_path(&req.folder)?;
    let chosen = folder.clone();
    let mut shared =
        tokio::task::spawn_blocking(move || wenlan_core::shared_space::peek_folder(&folder))
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))??;
    let library = shared
        .as_mut()
        .filter(|shared| shared.kind == wenlan_types::shared_space::SharedKind::Library);
    if let Some(library) = library.filter(|_| crate::memory_routes::caller_is_person(&headers)) {
        let db = state.read().await.db.clone();
        let db = db.ok_or(ServerError::DbNotInitialized)?;
        let settings = wenlan_core::shared_space::settings_path();
        if wenlan_core::shared_space::has_strangers(&settings, &chosen).await? {
            let rules = rules_and_skills_here().await?;
            library.two_libraries =
                wenlan_core::shared_space::two_libraries(&db, &settings, &chosen, rules).await?;
        }
    }
    if view.grant.is_tool() {
        if let Some(id) = shared.as_ref().and_then(|folder| folder.page_id.as_ref()) {
            let db = state
                .read()
                .await
                .db
                .clone()
                .ok_or(ServerError::DbNotInitialized)?;
            view.require_pages(&db, std::slice::from_ref(id)).await?;
        }
    }
    Ok(Json(wenlan_types::shared_space::SharedFolderResponse {
        shared,
    }))
}

// =====================================================================
// Batch 4 — Space CRUD
// =====================================================================

/// POST /api/spaces/{name}/pin — toggle space pinned (starred) state
pub async fn handle_pin_space(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(name): Path<String>,
) -> Result<Json<wenlan_types::responses::SuccessResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    // pin_space maps to toggle_space_starred in the DB
    db.toggle_space_starred(&name)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(wenlan_types::responses::SuccessResponse { ok: true }))
}

/// POST /api/spaces/{name}/confirm
pub async fn handle_confirm_space(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(name): Path<String>,
) -> Result<Json<wenlan_types::responses::SuccessResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    db.confirm_space(&name)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(wenlan_types::responses::SuccessResponse { ok: true }))
}

/// POST /api/spaces/reorder
pub async fn handle_reorder_space(
    State(state): State<Arc<RwLock<ServerState>>>,
    Json(req): Json<wenlan_types::requests::ReorderSpaceRequest>,
) -> Result<Json<wenlan_types::responses::SuccessResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    db.reorder_space(&req.name, req.new_order)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(wenlan_types::responses::SuccessResponse { ok: true }))
}

/// GET /api/sidebar/order
///
/// The person's own order for the app's list of Spaces and folders. A caller
/// limited to one Space gets none: the order names the other folders.
pub async fn handle_get_sidebar_order(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(limited): crate::space_header::SpaceHeader,
) -> Result<Json<wenlan_types::sidebar_order::SidebarOrder>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    if limited.is_some() {
        return Ok(Json(Default::default()));
    }
    Ok(Json(wenlan_core::sidebar_order::load(&db).await?))
}

/// PUT /api/sidebar/order
pub async fn handle_set_sidebar_order(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(limited): crate::space_header::SpaceHeader,
    Json(order): Json<wenlan_types::sidebar_order::SidebarOrder>,
) -> Result<Json<wenlan_types::sidebar_order::SidebarOrder>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    if limited.is_some() {
        return Err(ServerError::ValidationError(
            "this caller is limited to one Space, so it cannot arrange the whole list".into(),
        ));
    }
    wenlan_core::sidebar_order::save(&db, &order).await?;
    Ok(Json(order))
}

/// POST /api/spaces/{name}/star — toggle starred state
pub async fn handle_toggle_space_starred(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(name): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let starred = db
        .toggle_space_starred(&name)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(serde_json::json!({ "starred": starred })))
}

/// POST /api/documents/{source_id}/space — assign a document to a space (domain)
pub async fn handle_set_document_space(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: axum::http::HeaderMap,
    Path(source_id): Path<String>,
    Json(req): Json<wenlan_types::requests::SetDocumentSpaceRequest>,
) -> Result<Json<wenlan_types::responses::SuccessResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    crate::memory_routes::refuse_memory_outside_space(&state, &headers, &source_id).await?;
    let requested_space = Some(req.space_name);
    let registered_space =
        registered_request_space(&db, &requested_space, "set_document_space").await?;
    db.update_memory_space_opt(&source_id, registered_space.as_deref())
        .await
        .map_err(ServerError::from)?;
    Ok(Json(wenlan_types::responses::SuccessResponse { ok: true }))
}

#[cfg(test)]
mod not_found_mapping_tests {
    #[tokio::test]
    async fn spaces_manual_sync_preflight_works_with_isolated_data_and_no_dev_state() {
        // No process-wide env change: other tests read WENLAN_DATA_DIR in parallel.
        let scratch = tempfile::tempdir().unwrap();
        let ids = |root: &std::path::Path| crate::rulesync_routes::sent_edit_proposal_ids_at(root);
        assert!(ids(scratch.path()).unwrap().is_empty());
        // A sent record saved where confirmation writes it must be found.
        let mut answers = crate::rulesync_shared_answers::Answers::default();
        answers.sent_edits.insert(
            "edit".into(),
            crate::rulesync_shared_answers::SentEdit {
                edit: crate::rulesync_shared_answers::Waiting {
                    layer_id: "layer".into(),
                    layer_name: "Team".into(),
                    revision: "rev".into(),
                    markdown: "rule".into(),
                    shown: None,
                    files: vec!["CLAUDE.md".into()],
                    first_seen: "2026-11-26T00:00:00Z".into(),
                },
                proposal: "proposal-1".into(),
                proposal_path: scratch.path().join("proposal-1"),
            },
        );
        std::fs::create_dir_all(scratch.path().join("rulesync")).unwrap();
        crate::rulesync_shared_answers::save(&scratch.path().join("rulesync"), &answers).unwrap();
        assert_eq!(ids(scratch.path()).unwrap(), vec!["proposal-1".to_owned()]);
        let counts = Ok(wenlan_types::shared_space::SharedSyncCounts::default());
        super::finish_host_rule_sync(&counts, true, |_| Ok(()), || async {})
            .await
            .unwrap();
    }
    #[tokio::test]
    async fn spaces_manual_old_host_reopens_before_rules_file_sync() {
        use std::{cell::RefCell, rc::Rc};
        let order = Rc::new(RefCell::new(Vec::new()));
        let reopened = order.clone();
        let synced = order.clone();
        let ids = vec!["a".repeat(64)];
        let counts = Err(wenlan_core::WenlanError::TeamRulesProposalRefused {
            proposal_ids: ids.clone(),
        });
        super::finish_host_rule_sync(
            &counts,
            true,
            move |proposal_ids| {
                assert_eq!(proposal_ids, ids);
                reopened.borrow_mut().push("reopen");
                Ok(())
            },
            move || async move { synced.borrow_mut().push("sync rules") },
        )
        .await
        .unwrap();
        assert_eq!(*order.borrow(), ["reopen", "sync rules"]);
    }
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    use crate::state::ServerState;

    async fn build_state_with_db() -> (
        std::sync::Arc<tokio::sync::RwLock<ServerState>>,
        tempfile::TempDir,
    ) {
        let tmp = tempfile::tempdir().expect("failed to create tempdir");
        let emitter: std::sync::Arc<dyn wenlan_core::events::EventEmitter> =
            std::sync::Arc::new(wenlan_core::events::NoopEmitter);
        let db = wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .expect("MemoryDB::new should succeed");
        let server_state = ServerState {
            db: Some(std::sync::Arc::new(db)),
            ..Default::default()
        };
        (
            std::sync::Arc::new(tokio::sync::RwLock::new(server_state)),
            tmp,
        )
    }

    /// Same #586 pattern as the blocked-agent store handler: `delete_space`
    /// returns `WenlanError::NotFound`, which maps to `ServerError::NotFound`
    /// (404). Forcing it through `ServerError::Internal` would hide a normal
    /// "no such space" refusal behind a fake daemon fault (500).
    #[tokio::test]
    async fn delete_missing_space_is_not_found_not_internal_error() {
        let (state, _tmp) = build_state_with_db().await;
        let app = crate::router::build_router(state.clone());

        let resp = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/spaces/does-not-exist")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&bytes).expect("parse error body");
        let message = parsed
            .get("error")
            .and_then(|v| v.as_str())
            .expect("error body must carry a message");
        assert!(
            message.contains("not found"),
            "error message must say the space was not found, got: {message}"
        );
    }
}
