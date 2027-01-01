// SPDX-License-Identifier: Apache-2.0
//! Knowledge directory inspection endpoints.

use crate::error::ServerError;
use crate::route_registry::{get, post, TrackedRouter};
use crate::state::SharedState;
use axum::response::Json;
use wenlan_types::responses::{KnowledgeCountResponse, KnowledgePathResponse};
use wenlan_types::responses::{LinkedVaultEntry, LinkedVaultsResponse};

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route(
            "/api/knowledge/path",
            get(handle_get_knowledge_path).post(handle_set_knowledge_path),
        )
        .route("/api/knowledge/count", get(handle_get_knowledge_count))
        .route(
            "/api/knowledge/folders",
            crate::route_registry::member_get(handle_list_knowledge_folders)
                .member_post(handle_create_knowledge_folder),
        )
        .route(
            "/api/knowledge/folders/rename",
            post(handle_rename_knowledge_folder),
        )
        .route(
            "/api/knowledge/folders/delete",
            post(handle_delete_knowledge_folder),
        )
        .route(
            "/api/linked-vaults",
            get(handle_list_linked_vaults)
                .post(handle_link_vault)
                .delete(handle_unlink_vault),
        )
        .route(
            "/api/linked-vaults/ai-edits",
            post(handle_linked_vault_ai_edits),
        )
        .route("/api/attachments", post(handle_attach_file))
        .route("/api/attachments/resolve", get(handle_resolve_embed))
}

/// POST /api/attachments
///
/// Copy an image, video or sound on this computer into the pages folder's
/// `_attachments/` and return the Markdown line that shows it. Reads only the
/// named file, and only when its bytes are real media.
pub async fn handle_attach_file(
    axum::extract::State(state): axum::extract::State<SharedState>,
    Json(req): Json<wenlan_types::requests::AttachFileRequest>,
) -> Result<Json<wenlan_types::responses::AttachFileResponse>, ServerError> {
    let source = std::path::PathBuf::from(req.source_path.trim());
    if !source.is_absolute() {
        return Err(ServerError::ValidationError(
            "attachment_path_not_absolute".into(),
        ));
    }
    let root = {
        let s = state.read().await;
        s.lint_config.page_root().map(std::path::Path::to_path_buf)
    }
    .unwrap_or_else(|| wenlan_core::config::load_config().knowledge_path_or_default());
    let stored = tokio::task::spawn_blocking(move || {
        wenlan_core::attachments::store_attachment(&root, &source)
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))??;
    Ok(Json(wenlan_types::responses::AttachFileResponse {
        markdown: stored.markdown(req.alt.as_deref()),
        path: stored.path,
        absolute_path: stored.absolute_path.to_string_lossy().to_string(),
        kind: stored.kind.as_str().to_string(),
        bytes: stored.bytes,
        created: stored.created,
    }))
}

#[derive(Debug, serde::Deserialize)]
pub struct ResolveEmbedQuery {
    /// What the page wrote inside `![[...]]`, such as `cat.png` or
    /// `trips/cat.png|300`.
    pub name: String,
    /// The page the embed is in, so a file in that page's own folder wins.
    #[serde(default)]
    pub page_id: Option<String>,
}

/// GET /api/attachments/resolve?name=[&page_id=]
///
/// The image, video or sound an `![[name]]` embed shows: an exact path from the
/// pages folder, else (with `page_id`) the same path from that page's folder,
/// else a file of that name, in the page's folder first, then the one with
/// the shortest path. Never a hidden folder, a symbolic link, or anything
/// outside the pages folder. 404 when nothing matches, when `page_id` names a
/// page the caller cannot see, or when the caller is limited to one Space.
pub async fn handle_resolve_embed(
    axum::extract::State(state): axum::extract::State<SharedState>,
    space: crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    axum::extract::Query(query): axum::extract::Query<ResolveEmbedQuery>,
) -> Result<Json<wenlan_types::responses::ResolveEmbedResponse>, ServerError> {
    let resolved = find_embed(&state, space, view, query).await?;
    Ok(Json(wenlan_types::responses::ResolveEmbedResponse {
        path: resolved.absolute.to_string_lossy().to_string(),
        relative: resolved.relative,
        kind: resolved.kind.as_str().to_string(),
    }))
}

/// The file [`handle_resolve_embed`] names; `NotFound` for every other case.
pub(crate) async fn find_embed(
    state: &SharedState,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    query: ResolveEmbedQuery,
) -> Result<wenlan_core::page_markdown::ResolvedEmbed, ServerError> {
    let (db, root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    let root =
        root.unwrap_or_else(|| wenlan_core::config::load_config().knowledge_path_or_default());
    let not_found = || ServerError::NotFound("embed not found".to_string());
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    // Files belong to no Space, and the search takes a same-named one from any
    // folder, so a caller limited to one Space gets none.
    if scope != wenlan_core::read_scope::ReadScope::Global {
        return Err(not_found());
    }
    if let Some(id) = query.page_id.as_deref() {
        let ids = [id.to_string()];
        let visible = crate::page_basis_routes::visible_ids(&db, &view.grant, &scope, &ids).await?;
        match db.get_page(id).await? {
            Some(page) if visible.contains(id) && page.kind != "entity" => {}
            _ => return Err(not_found()),
        }
    }
    tokio::task::spawn_blocking(move || {
        let page_file = query.page_id.as_deref().and_then(|id| {
            wenlan_core::export::knowledge::KnowledgeWriter::new(root.clone(), &db)
                .live_page_filenames(&[id])
                .remove(id)
        });
        // A note of a linked vault finds its pictures in the vault, the way
        // Obsidian does: only notes are copied into the pages folder.
        if let Some(file) = page_file.as_deref() {
            for link in wenlan_core::config::load_config().linked_vaults {
                if let Some(inner) = file.strip_prefix(&format!("{}/", link.folder)) {
                    return wenlan_core::page_markdown::resolve_embed(
                        &link.path,
                        Some(inner),
                        &query.name,
                    );
                }
            }
        }
        wenlan_core::page_markdown::resolve_embed(&root, page_file.as_deref(), &query.name)
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))?
    .ok_or_else(not_found)
}

fn knowledge_path_response(cfg: &wenlan_core::config::Config) -> KnowledgePathResponse {
    KnowledgePathResponse {
        path: cfg
            .knowledge_path_or_default()
            .to_string_lossy()
            .to_string(),
        pending_path: cfg
            .pending_knowledge_path
            .as_ref()
            .map(|path| path.to_string_lossy().to_string()),
        move_error: cfg.pages_folder_move_error.clone(),
    }
}

/// GET /api/knowledge/path
pub async fn handle_get_knowledge_path() -> Result<Json<KnowledgePathResponse>, ServerError> {
    Ok(Json(knowledge_path_response(
        &wenlan_core::config::load_config(),
    )))
}

/// POST /api/knowledge/path
///
/// Ask for the pages to move to an empty or new folder, such as one inside
/// the person's vault. The move happens when the background service next
/// starts, before anything opens a page; the caller restarts it.
pub async fn handle_set_knowledge_path(
    Json(req): Json<wenlan_types::requests::SetKnowledgePathRequest>,
) -> Result<Json<KnowledgePathResponse>, ServerError> {
    let target = std::path::PathBuf::from(req.path.trim());
    let response = tokio::task::spawn_blocking(move || {
        wenlan_core::config::update_config(|cfg| {
            let current = cfg.knowledge_path_or_default();
            let target = wenlan_core::pages_folder::check_target(&current, &target, &cfg.sources)?;
            wenlan_core::config::ensure_isolated_page_root(&target).map_err(|_| {
                wenlan_core::error::WenlanError::Validation("pages_folder_protected".into())
            })?;
            cfg.pending_knowledge_path = Some(target);
            cfg.pages_folder_move_error = None;
            Ok(knowledge_path_response(cfg))
        })
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))??;
    Ok(Json(response))
}

pub(crate) fn linked_vaults_response(
    cfg: &wenlan_core::config::Config,
    notes_added: Option<u64>,
) -> LinkedVaultsResponse {
    let pages = cfg.knowledge_path_or_default();
    LinkedVaultsResponse {
        vaults: cfg
            .linked_vaults
            .iter()
            .map(|link| {
                let held = wenlan_core::linked_vault::held_notes(
                    link,
                    &pages,
                    &wenlan_core::linked_vault::state_dir(),
                )
                .unwrap_or_default();
                LinkedVaultEntry {
                    path: link.path.to_string_lossy().into_owned(),
                    folder: link.folder.clone(),
                    ai_edits: link.ai_edits,
                    linked_at: link.linked_at,
                    kept_pages: held.kept_pages,
                    kept_notes: held.kept_notes,
                    conflicts: held.conflicts,
                    github: crate::github_folder_routes::status_of(link),
                }
            })
            .collect(),
        notes_added,
    }
}

/// GET /api/linked-vaults
pub async fn handle_list_linked_vaults() -> Result<Json<LinkedVaultsResponse>, ServerError> {
    let response = tokio::task::spawn_blocking(|| {
        linked_vaults_response(&wenlan_core::config::load_config(), None)
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(response))
}

/// POST /api/linked-vaults
///
/// Links an Obsidian vault into the Wiki: its notes get a folder of the
/// pages folder, and each becomes a page the person edits directly. Nothing
/// is added to the vault. The first copy runs now; the page watcher makes
/// the pages on its next pass.
pub async fn handle_link_vault(
    Json(req): Json<wenlan_types::requests::LinkVaultRequest>,
) -> Result<Json<LinkedVaultsResponse>, ServerError> {
    let vault = std::path::PathBuf::from(req.path.trim());
    let response = tokio::task::spawn_blocking(move || {
        let link = wenlan_core::config::update_config(|cfg| {
            let pages = cfg.knowledge_path_or_default();
            std::fs::create_dir_all(&pages)?;
            // A vault already read as a source would be in Wenlan twice.
            if cfg.sources.iter().any(|source| {
                std::fs::canonicalize(&source.path).ok() == std::fs::canonicalize(&vault).ok()
            }) {
                return Err(wenlan_core::error::WenlanError::Validation(
                    "linked_vault_is_a_source".into(),
                ));
            }
            let folder =
                wenlan_core::linked_vault::folder_name_for(&vault, &pages, &cfg.linked_vaults);
            wenlan_core::linked_vault::check_link(
                &vault,
                &pages,
                &wenlan_core::config::own_folders(),
                &folder,
                &cfg.linked_vaults,
            )?;
            let link = wenlan_core::linked_vault::LinkedVault {
                path: vault.clone(),
                folder,
                ai_edits: None,
                linked_at: Some(chrono::Utc::now().timestamp()),
                github: None,
            };
            cfg.linked_vaults.push(link.clone());
            Ok(link)
        })?;
        let cfg = wenlan_core::config::load_config();
        let stats = wenlan_core::linked_vault::bridge_pass(
            &link,
            &cfg.knowledge_path_or_default(),
            &wenlan_core::linked_vault::state_dir(),
        )?;
        Ok::<_, wenlan_core::error::WenlanError>(linked_vaults_response(
            &cfg,
            Some(stats.to_wiki as u64),
        ))
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))??;
    Ok(Json(response))
}

/// DELETE /api/linked-vaults
///
/// Stops linking a vault. Its pages stay in Wenlan and the vault is not
/// touched; they are no longer kept the same.
pub async fn handle_unlink_vault(
    Json(req): Json<wenlan_types::requests::LinkVaultRequest>,
) -> Result<Json<LinkedVaultsResponse>, ServerError> {
    let vault = std::path::PathBuf::from(req.path.trim());
    let response = tokio::task::spawn_blocking(move || {
        wenlan_core::config::update_config(|cfg| {
            let before = cfg.linked_vaults.len();
            cfg.linked_vaults.retain(|link| link.path != vault);
            if cfg.linked_vaults.len() == before {
                return Err(wenlan_core::error::WenlanError::NotFound(
                    "linked_vault_not_found".into(),
                ));
            }
            Ok(linked_vaults_response(cfg, None))
        })
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))??;
    Ok(Json(response))
}

/// POST /api/linked-vaults/ai-edits
///
/// The person's answer to "may the AI change this vault's notes directly?".
/// Yes unlocks every note's page, so an AI tool's change lands (recorded in
/// the page's history, undoable); no keeps them locked, so a change waits
/// for the person. Asked once: either answer is kept. Only the person's own
/// request from the app may answer; an AI tool cannot let itself in.
pub async fn handle_linked_vault_ai_edits(
    axum::extract::State(state): axum::extract::State<SharedState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<wenlan_types::requests::LinkedVaultAiEditsRequest>,
) -> Result<Json<LinkedVaultsResponse>, ServerError> {
    if !crate::memory_routes::caller_is_person(&headers) {
        return Err(ServerError::ValidationError(
            "linked_vault_needs_the_person".into(),
        ));
    }
    let db = state
        .read()
        .await
        .db
        .clone()
        .ok_or(ServerError::DbNotInitialized)?;
    let vault = std::path::PathBuf::from(req.path.trim());
    let allow = req.allow;
    let (response, pages) = tokio::task::spawn_blocking(move || {
        wenlan_core::config::update_config(|cfg| {
            let link = cfg
                .linked_vaults
                .iter_mut()
                .find(|link| link.path == vault)
                .ok_or_else(|| {
                    wenlan_core::error::WenlanError::NotFound("linked_vault_not_found".into())
                })?;
            link.ai_edits = Some(allow);
            let pages =
                wenlan_core::linked_vault::page_ids(link, &wenlan_core::linked_vault::state_dir())?;
            Ok((linked_vaults_response(cfg, None), pages))
        })
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))??;
    for page in pages {
        db.set_page_review_required(&page, !allow).await?;
    }
    Ok(Json(response))
}

/// GET /api/knowledge/count
pub async fn handle_get_knowledge_count() -> Result<Json<KnowledgeCountResponse>, ServerError> {
    let cfg = wenlan_core::config::load_config();
    let path = cfg.knowledge_path_or_default();
    if !path.exists() {
        return Ok(Json(KnowledgeCountResponse { count: 0 }));
    }
    let count = std::fs::read_dir(&path)
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .and_then(|s| s.to_str())
                .map(|ext| ext.eq_ignore_ascii_case("md"))
                .unwrap_or(false)
        })
        .count();
    Ok(Json(KnowledgeCountResponse {
        count: count as u64,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DataDirGuard(Option<std::ffi::OsString>);

    impl DataDirGuard {
        fn new(root: &std::path::Path) -> Self {
            let previous = std::env::var_os("WENLAN_DATA_DIR");
            std::env::set_var("WENLAN_DATA_DIR", root);
            Self(previous)
        }
    }

    impl Drop for DataDirGuard {
        fn drop(&mut self) {
            match &self.0 {
                Some(value) => std::env::set_var("WENLAN_DATA_DIR", value),
                None => std::env::remove_var("WENLAN_DATA_DIR"),
            }
        }
    }

    fn request(path: &std::path::Path) -> Json<wenlan_types::requests::SetKnowledgePathRequest> {
        Json(wenlan_types::requests::SetKnowledgePathRequest {
            path: path.to_string_lossy().to_string(),
        })
    }

    /// The vault flow end to end below the HTTP layer: ask, restart (the
    /// startup move), and the pages are in the vault.
    #[tokio::test(flavor = "current_thread")]
    async fn a_requested_move_happens_at_the_next_start() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let tmp = tempfile::tempdir().unwrap();
        let _env = DataDirGuard::new(tmp.path());
        let old = wenlan_core::config::load_config().knowledge_path_or_default();
        std::fs::create_dir_all(old.join(".wenlan")).unwrap();
        std::fs::write(old.join("alpha.md"), "---\norigin_id: p1\n---\nAlpha").unwrap();
        std::fs::write(old.join(".wenlan/state.json"), "{}").unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(vault.join(".obsidian")).unwrap();
        let target = vault.join("Wenlan");

        let Json(asked) = handle_set_knowledge_path(request(&target)).await.unwrap();
        assert_eq!(asked.path, old.to_string_lossy());
        assert_eq!(
            asked.pending_path.as_deref(),
            Some(&*target.to_string_lossy())
        );
        assert!(
            old.join("alpha.md").exists(),
            "nothing moves before the restart"
        );

        let outcome = wenlan_core::pages_folder::apply_pending_move();
        assert!(matches!(
            outcome,
            wenlan_core::pages_folder::MoveOutcome::Moved { entries: 2, .. }
        ));
        let Json(now) = handle_get_knowledge_path().await.unwrap();
        assert_eq!(now.path, target.to_string_lossy());
        assert_eq!(now.pending_path, None);
        assert_eq!(now.move_error, None);
        assert!(target.join("alpha.md").exists());
        assert!(target.join(".wenlan/state.json").exists());
        assert!(!old.join("alpha.md").exists());
        assert_eq!(
            wenlan_core::pages_folder::apply_pending_move(),
            wenlan_core::pages_folder::MoveOutcome::None
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_folder_with_the_persons_files_is_refused_and_nothing_is_pending() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let tmp = tempfile::tempdir().unwrap();
        let _env = DataDirGuard::new(tmp.path());
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(vault.join("note.md"), "mine").unwrap();

        let error = handle_set_knowledge_path(request(&vault))
            .await
            .unwrap_err();
        assert!(
            matches!(error, ServerError::ValidationError(ref code) if code == "pages_folder_not_empty")
        );
        assert_eq!(
            wenlan_core::config::load_config().pending_knowledge_path,
            None
        );
        assert_eq!(
            std::fs::read_to_string(vault.join("note.md")).unwrap(),
            "mine"
        );
    }

    #[tokio::test]
    async fn get_knowledge_count_returns_ok() {
        let result = handle_get_knowledge_count().await;
        assert!(result.is_ok());
    }

    #[test]
    fn count_md_files_in_dir() {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::write(dir.path().join("a.md"), "x").unwrap();
        std::fs::write(dir.path().join("b.md"), "y").unwrap();
        std::fs::write(dir.path().join("c.txt"), "z").unwrap();

        let count = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.path()
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("md"))
                    .unwrap_or(false)
            })
            .count();
        assert_eq!(count, 2);
    }
}

/// Global browsing lists real directories. Scoped browsing derives only authorized ancestors.
pub async fn handle_list_knowledge_folders(
    axum::extract::State(state): axum::extract::State<SharedState>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    headers: axum::http::HeaderMap,
    view: crate::truth_guard::TruthView,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<
    crate::member_view::PageResponse<
        wenlan_types::responses::KnowledgeFoldersResponse,
        crate::member_view::MemberFolders,
    >,
    ServerError,
> {
    use crate::member_view::{MemberFolderEntry, MemberFolders, PageResponse};
    use wenlan_types::responses::{KnowledgeFolderEntry, KnowledgeFoldersResponse};
    let (db, root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    // A team member: their Space's folders as they see them, empty ones
    // too (a folder a member made is the whole Space's); none while the
    // owner does not keep each Space in a folder of its own.
    if !crate::team_actor::can_read_private_memories(&headers) {
        let member_view = match root.as_deref() {
            Some(root) => {
                crate::member_folders::view(&db, root, true, header_space.as_deref()).await
            }
            None => None,
        };
        let (Some(member_view), Some(root)) = (member_view, root) else {
            return Ok(PageResponse::Member(MemberFolders {
                folders: vec![],
                truncated: false,
            }));
        };
        let all = tokio::task::spawn_blocking(move || {
            wenlan_core::export::knowledge::list_knowledge_folders(&root)
        })
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))??;
        let mut folders = vec![MemberFolderEntry {
            path: member_view.space.clone(),
            parent_path: String::new(),
            name: member_view.space.clone(),
        }];
        for folder in all {
            let Some(path) = member_view.shown(&folder.path) else {
                continue;
            };
            if path == member_view.space {
                continue;
            }
            let parent_path = member_view
                .shown(&folder.parent_path)
                .unwrap_or_else(|| member_view.space.clone());
            folders.push(MemberFolderEntry {
                path,
                parent_path,
                name: folder.name,
            });
        }
        return Ok(PageResponse::Member(MemberFolders {
            folders,
            truncated: false,
        }));
    }
    let scope = crate::read_scope::effective_read_scope(
        &db,
        params.get("space").map(String::as_str),
        header_space.as_deref(),
    )
    .await?;
    let Some(root) = root else {
        return Ok(PageResponse::Local(KnowledgeFoldersResponse {
            folders: vec![],
            truncated: false,
        }));
    };
    let folders = if scope == wenlan_core::read_scope::ReadScope::Global {
        let listed_root = root.clone();
        let listed = tokio::task::spawn_blocking(move || {
            wenlan_core::export::knowledge::list_knowledge_folders(&listed_root)
        })
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))??;
        let paths: Vec<&str> = listed.iter().map(|f| f.path.as_str()).collect();
        // Only a hint for the menu: a rename or delete checks again.
        let kept = wenlan_core::space_folders::folder_refusals(&db, &root, &paths)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!("listing folders without whose they are: {error}");
                paths.iter().map(|_| None).collect()
            });
        listed
            .into_iter()
            .zip(kept)
            .map(|(f, kept)| KnowledgeFolderEntry {
                path: f.path,
                parent_path: f.parent_path,
                name: f.name,
                kept_by: kept.as_ref().map(|kept| kept.kind().to_string()),
                kept_name: kept.map(|kept| kept.name().to_string()),
            })
            .collect()
    } else {
        let pages = db.list_pages_scoped("active", i64::MAX, 0, &scope).await?;
        let pages = wenlan_core::truth_adapter::filter_pages(&db, &view.grant, pages).await?;
        let ids: Vec<String> = pages
            .into_iter()
            .filter(wenlan_core::pages::is_active_file_page)
            .map(|p| p.id)
            .collect();
        let paths = tokio::task::spawn_blocking(move || {
            let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
            wenlan_core::export::knowledge::KnowledgeWriter::new(root, &db)
                .live_page_filenames(&ids)
        })
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
        let mut folders = std::collections::BTreeMap::new();
        for path in paths.values() {
            let components: Vec<&str> = path.split('/').collect();
            for depth in 1..components.len() {
                let path = components[..depth].join("/");
                folders.insert(
                    path.clone(),
                    KnowledgeFolderEntry {
                        path,
                        parent_path: components[..depth - 1].join("/"),
                        name: components[depth - 1].into(),
                        kept_by: None,
                        kept_name: None,
                    },
                );
            }
        }
        folders.into_values().collect()
    };
    Ok(PageResponse::Local(KnowledgeFoldersResponse {
        folders,
        truncated: false,
    }))
}

pub async fn handle_create_knowledge_folder(
    axum::extract::State(state): axum::extract::State<SharedState>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    headers: axum::http::HeaderMap,
    Json(req): Json<wenlan_types::requests::CreateKnowledgeFolderRequest>,
) -> Result<
    crate::member_view::PageResponse<
        wenlan_types::responses::CreateKnowledgeFolderResponse,
        crate::member_view::MemberFolder,
    >,
    ServerError,
> {
    let (db, root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    // A team member makes a folder inside their Space's own folder only:
    // it belongs to that Space, so everyone in it sees it.
    if !crate::team_actor::can_read_private_memories(&headers) {
        let root = root.ok_or_else(|| {
            ServerError::ValidationError("Wiki projection is not configured".into())
        })?;
        let member_write = db.lock_space_writes_owned().await;
        let member_view =
            crate::member_folders::required_view(&db, &root, header_space.as_deref()).await?;
        let parent = member_view.folder_path(&req.parent_path)?;
        let projection_write = db.begin_page_projection_write();
        let path = tokio::task::spawn_blocking(move || {
            let _projection_write = projection_write;
            let _member_write = member_write;
            wenlan_core::export::knowledge::create_knowledge_folder(&root, &parent, &req.name)
        })
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))??;
        let path = member_view
            .shown(&path)
            .ok_or_else(|| ServerError::Internal("folder made outside the Space".into()))?;
        return Ok(crate::member_view::PageResponse::Member(
            crate::member_view::MemberFolder { path },
        ));
    }
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    if scope != wenlan_core::read_scope::ReadScope::Global {
        return Err(folder_error(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "folder_space_limited",
            "A connection limited to one Space cannot make folders. Make it from a connection without that limit.".into(),
        ));
    }
    let root = root
        .ok_or_else(|| ServerError::ValidationError("Wiki projection is not configured".into()))?;
    let projection_write = db.begin_page_projection_write();
    let (path, existed) = tokio::task::spawn_blocking(move || {
        let _projection_write = projection_write;
        wenlan_core::export::knowledge::add_knowledge_folder(&root, &req.parent_path, &req.name)
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))??;
    Ok(crate::member_view::PageResponse::Local(
        wenlan_types::responses::CreateKnowledgeFolderResponse { path, existed },
    ))
}

/// A folder change the person can act on: a stable `code` for the app to word
/// in their language, and a sentence with the next step for the CLI and tools.
fn folder_error(status: axum::http::StatusCode, code: &str, error: String) -> ServerError {
    ServerError::Structured {
        status,
        body: serde_json::json!({ "error": error, "code": code }),
    }
}

/// Why this folder keeps its own name, and where it is changed instead.
fn folder_kept(refusal: wenlan_core::space_folders::FolderRefusal) -> ServerError {
    use wenlan_core::space_folders::FolderRefusal;
    let (code, error) = match refusal {
        FolderRefusal::Space(name) => (
            "folder_is_space",
            format!("This folder belongs to the Space “{name}”. Change the Space instead; its folder follows."),
        ),
        FolderRefusal::Team(name) => (
            "folder_is_team",
            format!("This folder belongs to the team “{name}”. Change the team instead; its folder follows."),
        ),
        FolderRefusal::Vault(name) => (
            "folder_is_vault",
            format!("This folder is part of the linked vault “{name}”. Change it in that vault."),
        ),
        FolderRefusal::Section(name) => (
            "folder_is_section",
            format!("Wenlan reads the pages in “{name}” as rules or skills, so this folder stays. Move or delete its pages instead."),
        ),
    };
    folder_error(axum::http::StatusCode::CONFLICT, code, error)
}

/// POST /api/knowledge/folders/rename
///
/// Rename one folder where it is; every page, draft and file in it follows.
/// The owner only: a team member's call never reaches this route.
pub async fn handle_rename_knowledge_folder(
    view: crate::truth_guard::TruthView,
    axum::extract::State(state): axum::extract::State<SharedState>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Json(req): Json<wenlan_types::requests::RenameKnowledgeFolderRequest>,
) -> Result<Json<wenlan_types::responses::RenameKnowledgeFolderResponse>, ServerError> {
    use axum::http::StatusCode;
    use wenlan_core::{space_folders::folder_refusal, WenlanError};
    let (db, root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    if scope != wenlan_core::read_scope::ReadScope::Global {
        return Err(folder_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "folder_space_limited",
            "A connection limited to one Space cannot rename folders. Rename it from a connection without that limit.".into(),
        ));
    }
    let root = root
        .ok_or_else(|| ServerError::ValidationError("Wiki projection is not configured".into()))?;
    let folder = req.path.trim_matches('/').to_string();
    let name = req.name.trim().to_string();
    if let Some(refusal) = folder_refusal(&db, &root, &folder).await? {
        return Err(folder_kept(refusal));
    }
    let renamed = match folder.rsplit_once('/') {
        Some((parent, _)) => format!("{parent}/{name}"),
        None => name.clone(),
    };
    if folder_refusal(&db, &root, &renamed).await?.is_some() {
        return Err(folder_error(
            StatusCode::CONFLICT,
            "folder_name_reserved",
            format!("Wenlan uses the folder name “{name}” for something else. Pick another name."),
        ));
    }
    let refused = |error| match error {
        WenlanError::NotFound(_) => folder_error(
            StatusCode::NOT_FOUND,
            "folder_missing",
            format!("There is no folder “{folder}”. List the folders and use a path from there."),
        ),
        WenlanError::Conflict(code) if code == "knowledge_path_collision" => folder_error(
            StatusCode::CONFLICT,
            "folder_name_taken",
            format!("“{name}” is already there. Pick another name."),
        ),
        WenlanError::Conflict(code) if code == "knowledge_folder_busy" => folder_error(
            StatusCode::CONFLICT,
            "folder_busy",
            "Wenlan is still archiving a page. Try again in a moment.".into(),
        ),
        WenlanError::Validation(_) => folder_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "folder_name_invalid",
            format!(
                "“{name}” can't be a folder name here. Pick another, without \
                 / \\ : * ? \" < > | and without a dot at the start or end."
            ),
        ),
        error => error.into(),
    };
    if view.grant.is_tool() {
        let contents = wenlan_core::export::knowledge::knowledge_folder_contents(&root, &folder)
            .map_err(&refused)?;
        view.require_pages(&db, &contents.pages).await?;
        view.require_pages(&db, &db.draft_ids_in_folder(&folder).await?)
            .await?;
    }
    wenlan_core::export::knowledge::remember_rules_folder_pages(&db, &root).await?;
    let projection_write = db.begin_page_projection_write();
    let from = folder.clone();
    let wanted = name.clone();
    let path = tokio::task::spawn_blocking(move || {
        let _projection_write = projection_write;
        wenlan_core::export::knowledge::rename_knowledge_folder(&root, &from, &wanted)
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))?
    .map_err(refused)?;
    // The files have moved, so this never undoes the rename. A draft that
    // missed it says on publishing that its folder is gone.
    if let Err(error) = db.rename_initial_folder_paths(&folder, &path).await {
        tracing::warn!("renamed a folder but its drafts keep the old path: {error}");
    }
    if let Err(error) = wenlan_core::sidebar_order::follow_folder(&db, &folder, Some(&path)).await {
        tracing::warn!("renamed a folder but it lost its place in the list: {error}");
    }
    Ok(Json(
        wenlan_types::responses::RenameKnowledgeFolderResponse { path },
    ))
}

/// POST /api/knowledge/folders/delete
///
/// Delete one folder and the folders in it. Pages in it go to Archived pages,
/// and those still being written to the top level, only when the caller says
/// so; a file that is not a page keeps the folder. Everything is checked
/// before the first page is archived.
pub async fn handle_delete_knowledge_folder(
    view: crate::truth_guard::TruthView,
    axum::extract::State(state): axum::extract::State<SharedState>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    peer: crate::rulesync_routes::personal_rules::ai_tool::Peer,
    headers: axum::http::HeaderMap,
    Json(req): Json<wenlan_types::requests::DeleteKnowledgeFolderRequest>,
) -> Result<Json<wenlan_types::responses::DeleteKnowledgeFolderResponse>, ServerError> {
    use axum::http::StatusCode;
    use std::collections::BTreeSet;
    use wenlan_core::{export::knowledge, space_folders, WenlanError};
    let (db, root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    if scope != wenlan_core::read_scope::ReadScope::Global {
        return Err(folder_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "folder_space_limited",
            "A connection limited to one Space cannot delete folders. Delete it from a connection without that limit.".into(),
        ));
    }
    let root = root
        .ok_or_else(|| ServerError::ValidationError("Wiki projection is not configured".into()))?;
    if let Some(yes) = &req.yes {
        crate::ai_memory_import::require_memory_answer(&headers, peer, yes.source)?;
    }
    let folder = req.path.trim_matches('/').to_string();
    let missing = || {
        folder_error(
            StatusCode::NOT_FOUND,
            "folder_missing",
            format!("There is no folder “{folder}”. List the folders and use a path from there."),
        )
    };
    let (contents, folders) = {
        let (root, folder) = (root.clone(), folder.clone());
        tokio::task::spawn_blocking(move || {
            let contents = knowledge::knowledge_folder_contents(&root, &folder)?;
            let under = format!("{folder}/");
            let folders: Vec<String> = knowledge::list_knowledge_folders(&root)?
                .into_iter()
                .map(|entry| entry.path)
                .filter(|path| *path == folder || path.starts_with(&under))
                .collect();
            Ok::<_, WenlanError>((contents, folders))
        })
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .map_err(|error| match error {
            WenlanError::NotFound(_) | WenlanError::Validation(_) => missing(),
            error => error.into(),
        })?
    };
    let paths: Vec<&str> = folders.iter().map(String::as_str).collect();
    if let Some(kept) = space_folders::folder_refusals(&db, &root, &paths)
        .await?
        .into_iter()
        .flatten()
        .next()
    {
        return Err(folder_kept(kept));
    }
    if let Some(first) = contents.others.first() {
        let count = contents.others.len();
        return Err(ServerError::Structured {
            status: StatusCode::CONFLICT,
            body: serde_json::json!({
                "error": format!("“{folder}” holds files that are not pages ({count}, such as {first}). Move them out first, then delete it."),
                "code": "folder_has_files",
                "files": count,
            }),
        });
    }
    let stays = || {
        folder_error(
            StatusCode::CONFLICT,
            "folder_page_stays",
            format!("A page in “{folder}” can't be archived, so the folder stays. Move that page out first, then delete it."),
        )
    };
    let drafts = db.draft_ids_in_folder(&folder).await?;
    view.require_pages(&db, &contents.pages).await?;
    view.require_pages(&db, &drafts).await?;
    let pages = contents.pages.len();
    let count = pages + drafts.len();
    let in_it = || contents.pages.iter().chain(&drafts);
    // The same number of pages is not enough: one may have left as another came.
    if (req.yes.is_some() || req.shown_pages.is_some())
        && req.shown_pages.iter().flatten().collect::<BTreeSet<_>>() != in_it().collect()
    {
        return Err(folder_error(
            StatusCode::CONFLICT,
            "folder_changed",
            format!(
                "The pages in “{folder}” changed after the question, so nothing was deleted. Try again."
            ),
        ));
    }
    let mut persons = 0;
    for id in in_it() {
        match crate::page_routes::folder_page_kept(&db, &headers, id).await? {
            Some(crate::page_routes::FolderPageKept::Stays) => return Err(stays()),
            Some(crate::page_routes::FolderPageKept::Persons) if req.yes.is_none() => persons += 1,
            Some(crate::page_routes::FolderPageKept::Persons) => {}
            None => {}
        }
    }
    // Who may not delete the person's pages is told so before they are asked.
    // An AI tool's question box may: its yes covers them.
    let in_a_box = || {
        let source = wenlan_types::personal_rules::AiToolAnswerSource::HostPrompt;
        crate::ai_memory_import::require_memory_answer(&headers, peer, source).is_ok()
    };
    if count > 0 && req.ask_first && (persons == 0 || in_a_box()) {
        return Ok(Json(
            wenlan_types::responses::DeleteKnowledgeFolderResponse {
                path: folder,
                archived_pages: 0,
                archived: Vec::new(),
                ask_about: in_it().cloned().collect(),
                drafts: drafts.len(),
            },
        ));
    }
    if persons > 0 {
        return Err(folder_error(
            StatusCode::CONFLICT,
            "folder_has_persons_pages",
            format!("“{folder}” holds pages with the person's own writing or locked for their review ({persons} of {count}), so only they can say yes to deleting it: in an AI tool whose Wenlan tool `delete_folder` can ask them, from the folder's menu in Wenlan, or by running `wenlan pages delete-folder` in their own terminal. Nothing was changed."),
        ));
    }
    if count > 0 && !req.archive_pages {
        let mut said = Vec::new();
        if pages > 0 {
            said.push(format!("“{folder}” holds pages ({pages}). Deleting it moves them to Archived pages, where each can be restored."));
        }
        if !drafts.is_empty() {
            let drafts = drafts.len();
            said.push(format!("“{folder}” holds pages still being written ({drafts}). Deleting it keeps them, outside the folder."));
        }
        said.push(
            "Ask the person, then send this again with archive_pages set to true.".to_string(),
        );
        return Err(ServerError::Structured {
            status: StatusCode::CONFLICT,
            body: serde_json::json!({
                "error": said.join(" "),
                "code": "folder_has_pages",
                "pages": pages,
                "drafts": drafts.len(),
            }),
        });
    }
    let busy = || {
        folder_error(
            StatusCode::CONFLICT,
            "folder_busy",
            format!("“{folder}” is still there: something in it changed or could not be moved yet. Pages already archived stay in Archived pages. Try again in a moment."),
        )
    };
    knowledge::remember_rules_folder_pages(&db, &root).await?;
    let under = format!("{folder}/");
    let mut archived_pages = 0;
    let mut archived = Vec::new();
    for id in &contents.pages {
        // A page moved out since the folder was read is not the folder's any more.
        let here = {
            let (root, id) = (root.clone(), id.clone());
            tokio::task::spawn_blocking(move || knowledge::recorded_page_file(&root, &id))
                .await
                .map_err(|e| ServerError::Internal(e.to_string()))??
        };
        if !here.is_some_and(|file| file.starts_with(&under)) {
            continue;
        }
        match crate::page_routes::archive_folder_page(
            &state,
            &db,
            &root,
            &headers,
            id,
            req.yes.is_some(),
        )
        .await
        {
            Ok((true, version)) => {
                archived_pages += 1;
                archived.extend(version.map(|version| (id.clone(), version)));
            }
            Ok((false, _)) => return Err(busy()),
            Err(error) => {
                tracing::warn!("folder delete stopped at page {id}: {error}");
                return Err(busy());
            }
        }
    }
    let projection_write = db.begin_page_projection_write();
    let gone = folder.clone();
    tokio::task::spawn_blocking(move || {
        let _projection_write = projection_write;
        knowledge::delete_empty_knowledge_folder(&root, &gone)
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))?
    .map_err(|error| {
        tracing::warn!("folder delete left the folder in place: {error}");
        busy()
    })?;
    if let Err(error) = db.clear_initial_folder_paths(&folder).await {
        tracing::warn!("deleted a folder but its drafts keep the old path: {error}");
    }
    if let Err(error) = wenlan_core::sidebar_order::follow_folder(&db, &folder, None).await {
        tracing::warn!("deleted a folder but the list's order still names it: {error}");
    }
    Ok(Json(
        wenlan_types::responses::DeleteKnowledgeFolderResponse {
            path: folder,
            archived_pages,
            archived,
            ask_about: Vec::new(),
            drafts: drafts.len(),
        },
    ))
}

#[cfg(test)]
#[path = "folder_routes_test.rs"]
mod folder_route_tests;
