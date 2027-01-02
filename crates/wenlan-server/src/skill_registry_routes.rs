// SPDX-License-Identifier: Apache-2.0
//! Finding, looking at and holding other people's skills over HTTP, so the
//! terminal and AI tools reach what the desktop app does. The core registry
//! validates and stores each skill. The opt-in rulesync applier handles
//! tool-file delivery for confirmed changes.
//!
//! Reading (search, preview, the list, the scan) is open to any local
//! caller. Installing, taking in and removing put files into every AI
//! tool's folder or take them away, so only the person may ask for them
//! (UX-SKILL-13): an AI tool is refused before anything is fetched or
//! written, and so is every caller while the daemon listens beyond this
//! computer, because the person header alone could then come from the
//! network.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::Query;
use axum::http::HeaderMap;
use axum::response::Json;
use serde::Deserialize;
use wenlan_core::rulesync_personal;
use wenlan_core::skill_registry::{
    self as registry, actions, Endpoints, Fetch, RegistryError, ReqwestFetch,
};
use wenlan_types::held_skills::HeldSkillsAutoShare;
use wenlan_types::skill_registry::{
    InstalledSkillsResponse, LocalSkill, LocalSkillsResponse, SkillImportRequest,
    SkillImportResult, SkillInstallRequest, SkillInstallResult, SkillPreview, SkillRemovePreview,
    SkillRemovePreviewRequest, SkillRemoveRequest, SkillRemoveResponse, SkillSearchResponse,
    SkillShareRequest, SkillShareResult, SkillShareUndoRequest, SkillShareUndoResult,
};

use crate::error::ServerError;
use crate::route_registry::{get, post, TrackedRouter};
use crate::rulesync_registry;
use crate::state::SharedState;

/// The refusal an AI tool gets when it tries to change which skills the
/// person's tools hold.
pub(crate) const SKILLS_NEED_THE_PERSON: &str =
    "skills_need_the_person: only the person can install, take in or remove a skill. Ask them \
     to do it in the Wenlan app, or with `wenlan skills` in their own terminal; you may still \
     search, preview and list skills";

/// The refusal every caller gets while the daemon is bound to an address
/// other computers can reach.
pub(crate) const SKILLS_NEED_THIS_COMPUTER: &str =
    "skills_need_this_computer: this Wenlan listens beyond this computer (WENLAN_BIND_ADDR), \
     so skills cannot be installed, taken in or removed over it. Use the Wenlan app";

/// More names than any tool folder holds; a longer list is a mistake.
const MAX_IMPORT_NAMES: usize = 200;

/// One change to the skills folders at a time, so two installs of the same
/// name cannot interleave their file swaps.
static SKILLS_CHANGE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// With rules sync on, the AI tools get the skills as they are now. A failure
/// is in the log, and the next sync tries again.
pub(crate) async fn bring_skills_to_tools() {
    let _one_at_a_time = SKILLS_CHANGE_LOCK.lock().await;
    let done = on_disk(|| {
        let on = wenlan_core::config::may_write_tool_files()
            && wenlan_core::rulesync_personal::enabled();
        on.then(rulesync_registry::invoke_delivery).transpose()
    });
    match done.await {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => tracing::warn!("[skills] not brought to the AI tools: {error:#}"),
        Err(error) => tracing::warn!("[skills] not brought to the AI tools: {error}"),
    }
}

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/skills/registry/search", get(handle_registry_search))
        .route("/api/skills/registry/preview", get(handle_registry_preview))
        .route(
            "/api/skills/registry/installed",
            get(handle_registry_installed),
        )
        .route(
            "/api/skills/registry/local",
            get(handle_registry_scan_local),
        )
        .route(
            "/api/skills/registry/import",
            post(handle_registry_import_local),
        )
        .route("/api/skills/registry/share", post(handle_registry_share))
        .route(
            "/api/skills/registry/share/undo",
            post(handle_registry_share_undo),
        )
        .route(
            "/api/skills/registry/share/dismiss",
            post(handle_registry_share_dismiss),
        )
        .route(
            "/api/skills/registry/install",
            post(handle_registry_install),
        )
        .route(
            "/api/skills/registry/remove/preview",
            post(handle_registry_remove_preview),
        )
        .route("/api/skills/registry/remove", post(handle_registry_remove))
}

/// Where skills are kept and fetched from. Tests build one over scratch
/// folders and a fake network.
#[derive(Clone)]
struct World {
    /// The Wenlan folder that holds `skills/`.
    root: PathBuf,
    delivery: Delivery,
    http: Arc<dyn Fetch>,
    endpoints: Endpoints,
    /// The daemon listens only on this computer, so a caller marked as the
    /// person is a program the person runs here.
    local_only: bool,
}

#[derive(Clone)]
enum Delivery {
    Legacy(Vec<PathBuf>),
    /// A selected home for reading import sources. Only the personal setup
    /// applier decides where to deliver copies.
    Rulesync(Option<PathBuf>),
}

impl World {
    async fn system() -> Result<Self, ServerError> {
        let delivery = on_disk(system_delivery).await??;
        Ok(Self {
            root: registry::default_wenlan_root(),
            delivery,
            http: system_http()?,
            endpoints: system_endpoints(),
            local_only: matches!(
                crate::security::bind_scope_from_env(),
                crate::security::BindScope::Unset | crate::security::BindScope::Loopback
            ),
        })
    }
}

fn system_delivery() -> Result<Delivery, ServerError> {
    let dev_state = std::env::var_os("WENLAN_DEV_STATE_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let installed_app_data = wenlan_core::config::may_write_tool_files();
    if rulesync_personal::enabled() {
        let home = if dev_state.is_some() || installed_app_data {
            Some(rulesync_personal::system_home().map_err(internal)?)
        } else {
            None
        };
        return Ok(Delivery::Rulesync(home));
    }
    Ok(Delivery::Legacy(tool_dirs_for(
        dev_state,
        installed_app_data,
        dirs::home_dir(),
        dirs::config_dir(),
    )))
}

/// One HTTP client for the life of the daemon.
fn system_http() -> Result<Arc<dyn Fetch>, ServerError> {
    static HTTP: std::sync::OnceLock<Arc<ReqwestFetch>> = std::sync::OnceLock::new();
    if let Some(http) = HTTP.get() {
        return Ok(http.clone());
    }
    let http = Arc::new(ReqwestFetch::new().map_err(ServerError::Internal)?);
    Ok(HTTP.get_or_init(|| http).clone())
}

/// The legacy tool folders this daemon may read and write. A dev run
/// with its own state folder gets that folder's stand-in tools, as the app
/// does. Any other run on data that is not the installed app's (a test or a
/// trial daemon) gets none: it never reads or writes the person's real tool
/// folders.
fn tool_dirs_for(
    dev_state: Option<PathBuf>,
    installed_app_data: bool,
    home: Option<PathBuf>,
    config: Option<PathBuf>,
) -> Vec<PathBuf> {
    if let Some(state) = dev_state {
        let tools = state.join("ai-tools");
        return actions::tool_skill_dirs(Some(&tools.join("home")), Some(&tools.join("config")));
    }
    if !installed_app_data {
        return Vec::new();
    }
    actions::tool_skill_dirs(home.as_deref(), config.as_deref())
}

/// skills.sh, wenlan.app and GitHub. A run on data that is not the
/// installed app's (a test or a trial daemon) may point all four at one
/// local stand-in, so it can be driven without the network. The installed
/// app's own run never reads the variable.
fn system_endpoints() -> Endpoints {
    endpoints_for(
        std::env::var("WENLAN_DEV_SKILLS_ENDPOINTS").ok(),
        wenlan_core::config::isolated_data_root().is_some(),
    )
}

fn endpoints_for(stand_in: Option<String>, isolated_data: bool) -> Endpoints {
    let Some(base) = stand_in.filter(|value| isolated_data && !value.is_empty()) else {
        return Endpoints::default();
    };
    let base = base.trim_end_matches('/');
    Endpoints {
        skills_sh: format!("{base}/skills-sh"),
        wenlan_site: format!("{base}/wenlan-site"),
        github_api: format!("{base}/github-api"),
        github_raw: format!("{base}/github-raw"),
    }
}

fn refusal(error: RegistryError) -> ServerError {
    match error {
        RegistryError::SearchUnavailable | RegistryError::Network(_) => {
            ServerError::Upstream(error.to_string())
        }
        RegistryError::NotFound => ServerError::NotFound(error.to_string()),
        RegistryError::FailedSafetyCheck
        | RegistryError::Ambiguous(_)
        | RegistryError::Refused(_) => ServerError::ValidationError(error.to_string()),
        RegistryError::Io { .. } => ServerError::Internal(error.to_string()),
    }
}

fn internal(error: anyhow::Error) -> ServerError {
    ServerError::Internal(format!("{error:#}"))
}

fn remove_error(error: RegistryError) -> ServerError {
    match error {
        RegistryError::NotFound => ServerError::NotFound("no skill by that name".into()),
        other => refusal(other),
    }
}

fn require_person(world: &World, headers: &HeaderMap) -> Result<(), ServerError> {
    if !world.local_only {
        return Err(ServerError::ValidationError(
            SKILLS_NEED_THIS_COMPUTER.into(),
        ));
    }
    if !crate::memory_routes::caller_is_person(headers) {
        return Err(ServerError::ValidationError(SKILLS_NEED_THE_PERSON.into()));
    }
    Ok(())
}

async fn on_disk<T, F>(work: F) -> Result<T, ServerError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    q: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewQuery {
    source: String,
    #[serde(alias = "skill_id")]
    skill_id: String,
}

async fn search_in(world: &World, query: &str) -> Result<SkillSearchResponse, ServerError> {
    actions::search_checked(world.http.as_ref(), &world.endpoints, query)
        .await
        .map_err(refusal)
}

async fn preview_in(world: &World, query: &PreviewQuery) -> Result<SkillPreview, ServerError> {
    let (mut preview, folder) = actions::preview_from_network(
        world.http.as_ref(),
        &world.endpoints,
        &query.source,
        &query.skill_id,
    )
    .await
    .map_err(refusal)?;
    let (root, source, skill_id) = (
        world.root.clone(),
        preview.source.clone(),
        preview.skill_id.clone(),
    );
    preview.installed_as =
        on_disk(move || actions::installed_as(&root, folder, &source, &skill_id)).await?;
    Ok(preview)
}

async fn installed_in(world: &World) -> Result<InstalledSkillsResponse, ServerError> {
    let root = world.root.clone();
    let include_authored = matches!(&world.delivery, Delivery::Rulesync(Some(_)));
    let skills = on_disk(move || {
        let installed = actions::installed_rows(&root);
        if !include_authored {
            return Ok(installed);
        }
        let mut by_name: BTreeMap<_, _> = installed
            .into_iter()
            .map(|row| (row.skill.name.clone(), row))
            .collect();
        for row in rulesync_registry::authored_rows().map_err(internal)? {
            by_name.insert(row.skill.name.clone(), row);
        }
        Ok::<_, ServerError>(by_name.into_values().collect())
    })
    .await??;
    Ok(InstalledSkillsResponse { skills })
}

/// The skills found in the AI tools' folders, as the Skills page scans them.
pub(crate) async fn local_skills_now(
    keep_tool_copies: bool,
) -> Result<Vec<LocalSkill>, ServerError> {
    Ok(scan_local_in(&World::system().await?, keep_tool_copies)
        .await?
        .skills)
}

async fn scan_local_in(
    world: &World,
    keep_tool_copies: bool,
) -> Result<LocalSkillsResponse, ServerError> {
    let (root, delivery) = (world.root.clone(), world.delivery.clone());
    let skills = on_disk(move || match delivery {
        Delivery::Legacy(tools) => registry::scan_local(&root, &tools),
        Delivery::Rulesync(home) => {
            // A skill the tool setup holds is Wenlan's already, also where
            // each tool has its own folder of it: the scan leaves it out.
            let held = crate::rulesync_routes::personal_skill_names();
            let mut skills = scan_rulesync_sources(&root, home.as_deref(), keep_tool_copies);
            skills.retain(|skill| !held.contains(&skill.name));
            skills
        }
    })
    .await?;
    Ok(LocalSkillsResponse { skills })
}

fn scan_rulesync_sources(
    root: &Path,
    home: Option<&Path>,
    keep_tool_copies: bool,
) -> Vec<LocalSkill> {
    home.map_or_else(Vec::new, |home| {
        rulesync_registry::scan_sources(
            root,
            home,
            &crate::rulesync_routes::team_skill_folders(),
            keep_tool_copies,
        )
    })
}

async fn import_local_in(
    world: &World,
    headers: &HeaderMap,
    request: SkillImportRequest,
) -> Result<SkillImportResult, ServerError> {
    require_person(world, headers)?;
    if request.names.len() > MAX_IMPORT_NAMES {
        return Err(ServerError::ValidationError(format!(
            "at most {MAX_IMPORT_NAMES} skills can be taken in at once"
        )));
    }
    let (root, delivery) = (world.root.clone(), world.delivery.clone());
    let now = chrono::Utc::now().timestamp();
    let _one_at_a_time = SKILLS_CHANGE_LOCK.lock().await;
    on_disk(move || match delivery {
        Delivery::Legacy(tools) => Ok(actions::import_named(&root, &tools, request.names, now)),
        Delivery::Rulesync(home) => {
            // With the tool setup brought in, the skill is shared the way its
            // card would share it, so later edits flow between the tools.
            let (mut shared, names) = match home.is_some() {
                true => {
                    rulesync_registry::use_in_all_tools(request.names.clone()).map_err(internal)?
                }
                false => None,
            }
            .unwrap_or_else(|| {
                let none = SkillImportResult {
                    imported: Vec::new(),
                    failed: Vec::new(),
                    now_in: Default::default(),
                };
                (none, request.names)
            });
            // Say which tools hold each skill now, read back from their folders.
            let named = |mut result: SkillImportResult| {
                if home.is_some() {
                    result.now_in = crate::rulesync_routes::skill_holders(&result.imported);
                }
                result
            };
            if names.is_empty() {
                return Ok(named(shared));
            }
            let mut result = rulesync_registry::with_sources_lock(|| {
                let found = scan_rulesync_sources(&root, home.as_deref(), false);
                actions::store_local_named(&root, &found, names, now)
            })
            .map_err(internal)?;
            shared.imported.append(&mut result.imported);
            shared.failed.append(&mut result.failed);
            let result = shared;
            if home.is_some() && !result.imported.is_empty() {
                match rulesync_registry::invoke_delivery() {
                    Ok(report) if !report.blocked.is_empty() => {
                        tracing::warn!(
                            files = report.blocked.len(),
                            "[skills] tool delivery needs attention"
                        );
                    }
                    Err(error) => {
                        tracing::warn!(%error, "[skills] imported skills could not be delivered")
                    }
                    _ => {}
                }
            }
            Ok(named(result))
        }
    })
    .await?
}

async fn share_in(
    world: &World,
    headers: &HeaderMap,
    request: SkillShareRequest,
) -> Result<SkillShareResult, ServerError> {
    require_person(world, headers)?;
    let name = request.name;
    let delivery = world.delivery.clone();
    let _one_at_a_time = SKILLS_CHANGE_LOCK.lock().await;
    on_disk(move || match delivery {
        Delivery::Rulesync(Some(_)) => {
            let Some((result, _elsewhere)) =
                rulesync_registry::use_in_all_tools(vec![name.clone()]).map_err(internal)?
            else {
                return Err(ServerError::Conflict(
                    "Bring in the tool setup before sharing this skill.".into(),
                ));
            };
            if !result.imported.iter().any(|imported| imported == &name) {
                let reason = result
                    .failed
                    .iter()
                    .find(|(failed, _)| failed == &name)
                    .map(|(_, reason)| reason.clone())
                    .unwrap_or_else(|| {
                        tracing::warn!(skill = %name, "[skills] share found no held skill");
                        format!("Wenlan does not hold {name} yet. Sync your tools, then try again.")
                    });
                return Err(ServerError::Conflict(reason));
            }
            // The tools it reached, read back from their folders: the share
            // itself does not fill `now_in`.
            let tools = share_reached(&result, &name, crate::rulesync_routes::skill_holders);
            Ok(SkillShareResult { name, tools })
        }
        Delivery::Rulesync(None) => Err(ServerError::Conflict(
            "Bring in the tool setup before sharing this skill.".into(),
        )),
        Delivery::Legacy(_) => Err(ServerError::Conflict(
            "Bring in the tool setup before sharing this skill.".into(),
        )),
    })
    .await?
}

/// The tools a share reached: what the result names, else what `holders`
/// reads back from the tools' folders.
fn share_reached(
    result: &SkillImportResult,
    name: &str,
    holders: impl FnOnce(&[String]) -> BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    match result.now_in.get(name) {
        Some(tools) if !tools.is_empty() => tools.clone(),
        _ => holders(&[name.to_owned()]).remove(name).unwrap_or_default(),
    }
}

async fn undo_share_in(
    world: &World,
    headers: &HeaderMap,
    request: SkillShareUndoRequest,
) -> Result<SkillShareUndoResult, ServerError> {
    require_person(world, headers)?;
    let name = request.name;
    let delivery = world.delivery.clone();
    let _one_at_a_time = SKILLS_CHANGE_LOCK.lock().await;
    on_disk(move || match delivery {
        Delivery::Rulesync(Some(_)) => {
            let has_share_receipt = crate::rulesync_routes::skill_share_source_tool(&name)
                .map_err(internal)?
                .is_some();
            let target_id = crate::rulesync_routes::undo_tool_skill_share_now(name.clone())
                .map_err(|error| {
                    let message = error.to_string();
                    if has_share_receipt
                        && !message.starts_with("This share can no longer be undone:")
                        && !message.starts_with(crate::rulesync_routes::UNDO_NOT_FINISHED)
                    {
                        internal(error)
                    } else {
                        ServerError::Conflict(format!("{error:#}"))
                    }
                })?;
            let target = rulesync_personal::PERSONAL_TARGETS
                .iter()
                .find(|target| target.id == target_id)
                .ok_or_else(|| ServerError::Internal("unknown personal tool".into()))?;
            Ok(SkillShareUndoResult {
                name,
                kept_only_tool_id: target.id.to_owned(),
                kept_only_tool: target.tool.display_name().to_owned(),
            })
        }
        Delivery::Rulesync(None) | Delivery::Legacy(_) => Err(ServerError::Conflict(
            "Bring in the tool setup before undoing this share.".into(),
        )),
    })
    .await?
}

pub(crate) fn auto_share_receipt(
    name: String,
    tools: Vec<String>,
    source: String,
    enabled_tool_count: usize,
    reason: Option<String>,
) -> Result<HeldSkillsAutoShare, ServerError> {
    let target = rulesync_personal::PERSONAL_TARGETS
        .iter()
        .find(|target| target.id == source)
        .ok_or_else(|| ServerError::Internal("unknown original skill tool".into()))?;
    let complete = tools.len() == enabled_tool_count;
    let reason = (!complete).then(|| {
        reason.unwrap_or_else(|| {
            format!(
                "Wenlan can read this skill in {} of {} enabled tools.",
                tools.len(),
                enabled_tool_count
            )
        })
    });
    Ok(HeldSkillsAutoShare {
        name,
        tools,
        only_tool_id: source,
        only_tool: target.tool.display_name().to_owned(),
        complete,
        reason,
    })
}

async fn install_in(
    world: &World,
    headers: &HeaderMap,
    request: SkillInstallRequest,
) -> Result<SkillInstallResult, ServerError> {
    require_person(world, headers)?;
    let (fetched, verdict) =
        actions::fetch_for_install(world.http.as_ref(), &world.endpoints, &request)
            .await
            .map_err(refusal)?;
    let (root, delivery) = (world.root.clone(), world.delivery.clone());
    let now = chrono::Utc::now().timestamp();
    let _one_at_a_time = SKILLS_CHANGE_LOCK.lock().await;
    on_disk(move || match delivery {
        Delivery::Legacy(tools) => {
            actions::store_and_deliver(&root, &tools, &fetched, verdict, &request, now)
                .map_err(refusal)
        }
        Delivery::Rulesync(home) => {
            let skill = rulesync_registry::with_sources_lock(|| {
                actions::store_checked(&root, &fetched, verdict, &request, now)
            })
            .map_err(internal)?
            .map_err(refusal)?;
            let mut result = SkillInstallResult {
                skill,
                tools: Vec::new(),
                skipped: Vec::new(),
            };
            if home.is_some() {
                rulesync_registry::invoke_delivery().map_err(kept_skill_error)?;
                let (tools, skipped) =
                    crate::rulesync_routes::registry_delivery_status(&result.skill.name)
                        .map_err(kept_skill_error)?;
                result.tools = tools
                    .into_iter()
                    .map(|path| path.display().to_string())
                    .collect();
                result.skipped = skipped
                    .into_iter()
                    .map(|path| path.display().to_string())
                    .collect();
            }
            Ok(result)
        }
    })
    .await?
}

fn kept_skill_error(error: anyhow::Error) -> ServerError {
    ServerError::Conflict(format!(
        "The skill is kept in Wenlan. Tool delivery needs attention. {error:#}"
    ))
}

/// Where a removed skill was, as the person is told it: each folder of its
/// name, and a tool's single-file copy that is in none of them.
fn removed_places(delivered: Vec<PathBuf>, name: &str) -> Vec<PathBuf> {
    let (folders, rest): (Vec<_>, Vec<_>) =
        delivered.into_iter().partition(|path| path.ends_with(name));
    let single: Vec<_> = rest
        .into_iter()
        .filter(|path| path.is_file() && !folders.iter().any(|folder| path.starts_with(folder)))
        .collect();
    folders.into_iter().chain(single).collect()
}

async fn remove_in(
    world: &World,
    headers: &HeaderMap,
    request: SkillRemoveRequest,
) -> Result<SkillRemoveResponse, ServerError> {
    require_person(world, headers)?;
    let (root, delivery) = (world.root.clone(), world.delivery.clone());
    let (name, tool, shared, expected_folders) = (
        request.name,
        request.tool,
        request.shared,
        request.expected_folders,
    );
    let obsolete_copy_version = request.obsolete_copy_version;
    if !crate::rulesync_routes::is_skill_name(&name) {
        return Err(remove_error(RegistryError::NotFound));
    }
    let _one_at_a_time = SKILLS_CHANGE_LOCK.lock().await;
    on_disk(move || {
        if let Some(version) = obsolete_copy_version {
            if tool.is_some() || shared || expected_folders.as_ref().is_none_or(|folders| !folders.is_empty()) {
                return Err(ServerError::Conflict("Refresh the skill preview before removing it.".into()));
            }
            if !matches!(delivery, Delivery::Rulesync(Some(_))) {
                return Err(ServerError::Conflict("This Wenlan cannot remove that old copy.".into()));
            }
            let setup = crate::rulesync_routes::Setup::system_read_only().map_err(internal)?;
            return setup.remove_obsolete_builtin(&root, &name, &version)
                .map_err(removal_error)?
                .ok_or_else(|| remove_error(RegistryError::NotFound));
        }
        let mut kept = Vec::new();
        let folders = match delivery {
            Delivery::Legacy(_) if tool.is_some() => {
                return Err(ServerError::Conflict(
                    "Removing a skill from one tool needs Wenlan's personal rules.".into(),
                ));
            }
            Delivery::Legacy(tools) => {
                let folders = legacy_skill_folders(&root, &tools, &name);
                registry::remove(&root, &name, &tools).map_err(remove_error)?;
                return Ok(SkillRemoveResponse {
                    removed: name,
                    undo_id: None,
                    kept: Vec::new(),
                    folders: folders
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect(),
                });
            }
            // One tool's copy: only a skill that tool alone has.
            Delivery::Rulesync(Some(_)) if tool.is_some() => {
                let setup = crate::rulesync_routes::Setup::system().map_err(internal)?;
                return setup
                    .remove_local_skill(
                        &root,
                        &name,
                        tool.as_deref(),
                        shared,
                        expected_folders.as_deref(),
                    )
                    .map_err(removal_error)?
                    .ok_or_else(|| remove_error(RegistryError::NotFound));
            }
            Delivery::Rulesync(None) if tool.is_some() => {
                return Err(remove_error(RegistryError::NotFound));
            }
            Delivery::Rulesync(home) => {
                if tool.is_none() && expected_folders.is_some() && home.is_some() {
                    let setup = crate::rulesync_routes::Setup::system().map_err(internal)?;
                    let managed = registry::list_installed(&root)
                        .iter()
                        .any(|skill| skill.name == name)
                        || registry::personal_sources(&root)
                            .map_err(internal)?
                            .contains_key(&name)
                        || rulesync_registry::kept_skill_names(&setup.data)
                        .map_err(internal)?
                        .contains(&name);
                    if managed {
                        return Err(ServerError::Conflict(format!(
                            "{name} is managed in Wenlan. Refresh the skill list, then remove the managed skill there."
                        )));
                    }
                }
                if home.is_some() && tool.is_none() {
                    let setup = crate::rulesync_routes::Setup::system().map_err(internal)?;
                    let managed_registry = registry::list_installed(&root)
                        .iter()
                        .any(|skill| skill.name == name);
                    let managed_saved = rulesync_registry::kept_skill_names(&setup.data)
                        .map_err(internal)?
                        .contains(&name);
                    if managed_registry || managed_saved {
                        crate::rulesync_routes::leave_own_copies(&name).map_err(removal_error)?;
                    } else {
                        let folders = setup
                            .preview_remove_skill(&root, &name, None)
                            .map_err(removal_error)?
                            .unwrap_or_default();
                        let paths: Vec<_> = folders.into_iter().map(PathBuf::from).collect();
                        crate::rulesync_routes::validate_expected_skill_folders(
                            expected_folders.as_deref(),
                            &paths,
                            shared,
                        )
                        .map_err(removal_error)?;
                    }
                }
                // The copies Wenlan put in the tools: the delivery below takes
                // them out, and the answer names them.
                let delivered = if home.is_some() {
                    crate::rulesync_routes::registry_pending_paths(&name).map_err(internal)?
                } else {
                    Vec::new()
                };
                let delivered = removed_places(delivered, &name);
                let legacy_removed = match rulesync_registry::with_sources_lock(|| {
                    registry::remove(&root, &name, &[])
                })
                .map_err(internal)?
                {
                    Ok(()) => true,
                    Err(RegistryError::NotFound) => false,
                    Err(error) => return Err(remove_error(error)),
                };
                let authored_removed = home.is_some()
                    && rulesync_registry::remove_saved_source(&name).map_err(|error| {
                        if legacy_removed {
                            ServerError::Conflict(format!(
                                "Removed the older copy of {name}, but its saved source \
                                 is still there: {error:#}"
                            ))
                        } else if error.chain().count() == 1
                            && error
                                .downcast_ref::<crate::rulesync_routes::RulesBusy>()
                                .is_some()
                        {
                            ServerError::Conflict(
                                wenlan_types::personal_rules::refusal::RULES_BUSY.to_owned(),
                            )
                        } else {
                            internal(error)
                        }
                    })?;
                if !legacy_removed && !authored_removed {
                    // Then a skill Wenlan took in, then one only the
                    // person's tools have (UX-SKILL-42).
                    if home.is_some() {
                        let setup = crate::rulesync_routes::Setup::system().map_err(internal)?;
                        if let Some(removed) = setup
                            .remove_adopted_skill(&name, shared, expected_folders.as_deref())
                            .map_err(removal_error)?
                        {
                            return Ok(removed);
                        }
                        if let Some(removed) = setup
                            .remove_local_skill(
                                &root,
                                &name,
                                None,
                                shared,
                                expected_folders.as_deref(),
                            )
                            .map_err(removal_error)?
                        {
                            return Ok(removed);
                        }
                    }
                    return Err(remove_error(RegistryError::NotFound));
                }
                if home.is_some() {
                    kept = crate::rulesync_routes::sync_removed_skill(&name)
                        .map_err(|error| removed_skill_error(&name, &format!("{error:#}")))?;
                    let remaining = crate::rulesync_routes::registry_pending_paths(&name)
                        .map_err(|error| removed_skill_error(&name, &format!("{error:#}")))?;
                    if !remaining.is_empty() {
                        return Err(removed_skill_error(
                            &name,
                            "Run `wenlan rules status --sync` to review the remaining copies.",
                        ));
                    }
                }
                delivered
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect()
            }
        };
        Ok(SkillRemoveResponse {
            removed: name,
            undo_id: None,
            kept,
            folders,
        })
    })
    .await?
}

async fn preview_remove_in(
    world: &World,
    headers: &HeaderMap,
    request: SkillRemovePreviewRequest,
) -> Result<SkillRemovePreview, ServerError> {
    require_person(world, headers)?;
    if !crate::rulesync_routes::is_skill_name(&request.name) {
        return Err(remove_error(RegistryError::NotFound));
    }
    let (root, delivery) = (world.root.clone(), world.delivery.clone());
    let (name, tool) = (request.name, request.tool);
    let (folders, obsolete_copy_version) = on_disk(move || match delivery {
        Delivery::Rulesync(Some(_)) => {
            let setup = crate::rulesync_routes::Setup::system_read_only().map_err(internal)?;
            let obsolete = if tool.is_none() {
                // A failed eligibility check never authorizes the special removal.
                setup.preview_obsolete_builtin(&root, &name).ok().flatten()
            } else {
                None
            };
            if obsolete.is_some() {
                return Ok((Vec::new(), obsolete));
            }
            Ok::<_, ServerError>((
                setup
                    .preview_remove_skill(&root, &name, tool.as_deref())
                    .map_err(removal_error)?
                    .unwrap_or_default(),
                obsolete,
            ))
        }
        Delivery::Legacy(tools) => {
            if tool.is_some() {
                return Err(ServerError::Conflict(
                    "Removing a skill from one tool needs Wenlan's personal rules.".into(),
                ));
            }
            Ok((
                legacy_skill_folders(&root, &tools, &name)
                    .into_iter()
                    .map(|path| path.display().to_string())
                    .collect(),
                None,
            ))
        }
        Delivery::Rulesync(None) => Ok((Vec::new(), None)),
    })
    .await??;
    let shared = folders.iter().any(|folder| {
        Path::new(folder).parent().is_some_and(|parent| {
            parent.ends_with(Path::new(wenlan_core::skill_locations::AGENT_SKILLS_DIR))
        })
    });
    Ok(SkillRemovePreview {
        folders,
        shared,
        obsolete_copy_version,
    })
}

fn legacy_skill_folders(root: &Path, tools: &[PathBuf], name: &str) -> Vec<PathBuf> {
    if rulesync_personal::enabled()
        || !registry::list_installed(root)
            .iter()
            .any(|skill| skill.name == name)
    {
        return Vec::new();
    }
    tools
        .iter()
        .map(|tool| tool.join(name))
        .filter(|folder| folder.join(registry::MANAGED_MARKER).is_file())
        .collect()
}

/// A refusal or a busy setup is the person's to read; anything else failed.
fn removal_error(error: anyhow::Error) -> ServerError {
    if let Some(refused) = error.downcast_ref::<crate::rulesync_routes::RemoveRefused>() {
        return ServerError::Conflict(refused.to_string());
    }
    if error.chain().count() == 1
        && error
            .downcast_ref::<crate::rulesync_routes::RulesBusy>()
            .is_some()
    {
        return ServerError::Conflict(wenlan_types::personal_rules::refusal::RULES_BUSY.to_owned());
    }
    internal(error)
}

fn removed_skill_error(name: &str, detail: &str) -> ServerError {
    ServerError::Conflict(format!(
        "Removed {name} from Wenlan. Tool-copy removal needs attention. {detail}"
    ))
}

/// Search skills.sh. Results that fail a safety check are left out.
pub async fn handle_registry_search(
    Query(query): Query<SearchQuery>,
) -> Result<Json<SkillSearchResponse>, ServerError> {
    Ok(Json(search_in(&World::system().await?, &query.q).await?))
}

/// Every file of one skill and its safety checks, before anything is kept.
pub async fn handle_registry_preview(
    Query(query): Query<PreviewQuery>,
) -> Result<Json<SkillPreview>, ServerError> {
    Ok(Json(preview_in(&World::system().await?, &query).await?))
}

/// The skills Wenlan holds, each with its scope and the person's additions.
pub async fn handle_registry_installed() -> Result<Json<InstalledSkillsResponse>, ServerError> {
    Ok(Json(installed_in(&World::system().await?).await?))
}

/// Skills in this computer's AI tool folders that Wenlan does not hold yet.
pub async fn handle_registry_scan_local() -> Result<Json<LocalSkillsResponse>, ServerError> {
    Ok(Json(scan_local_in(&World::system().await?, false).await?))
}

/// Take in skills the scan found, by name. Only the person may ask.
pub async fn handle_registry_import_local(
    headers: HeaderMap,
    Json(request): Json<SkillImportRequest>,
) -> Result<Json<SkillImportResult>, ServerError> {
    Ok(Json(
        import_local_in(&World::system().await?, &headers, request).await?,
    ))
}

/// Share one held skill across the enabled personal tools. Only the person may ask.
pub async fn handle_registry_share(
    headers: HeaderMap,
    Json(request): Json<SkillShareRequest>,
) -> Result<Json<SkillShareResult>, ServerError> {
    Ok(Json(
        share_in(&World::system().await?, &headers, request).await?,
    ))
}

/// Undo a one-skill share and remember its tool-only preference.
pub async fn handle_registry_share_undo(
    headers: HeaderMap,
    Json(request): Json<SkillShareUndoRequest>,
) -> Result<Json<SkillShareUndoResult>, ServerError> {
    Ok(Json(
        undo_share_in(&World::system().await?, &headers, request).await?,
    ))
}

/// Dismiss the automatic-share receipt without changing the shared skill.
pub async fn handle_registry_share_dismiss(
    headers: HeaderMap,
    Json(request): Json<SkillShareUndoRequest>,
) -> Result<Json<()>, ServerError> {
    let world = World::system().await?;
    require_person(&world, &headers)?;
    if !matches!(world.delivery, Delivery::Rulesync(Some(_))) {
        return Err(ServerError::Conflict(
            "Bring in the tool setup before dismissing this notice.".into(),
        ));
    }
    on_disk(move || {
        let _one_at_a_time = SKILLS_CHANGE_LOCK.blocking_lock();
        crate::rulesync_routes::dismiss_tool_skill_share_now(&request.name).map_err(internal)?;
        Ok(Json(()))
    })
    .await?
}

/// Install exactly the commit a preview showed. Only the person may ask.
pub async fn handle_registry_install(
    headers: HeaderMap,
    Json(request): Json<SkillInstallRequest>,
) -> Result<Json<SkillInstallResult>, ServerError> {
    Ok(Json(
        install_in(&World::system().await?, &headers, request).await?,
    ))
}

/// Remove a held skill and the copies Wenlan wrote. Only the person may ask.
pub async fn handle_registry_remove(
    headers: HeaderMap,
    Json(request): Json<SkillRemoveRequest>,
) -> Result<Json<SkillRemoveResponse>, ServerError> {
    Ok(Json(
        remove_in(&World::system().await?, &headers, request).await?,
    ))
}

/// Return the exact tool folders a removal would take before confirmation.
pub async fn handle_registry_remove_preview(
    headers: HeaderMap,
    Json(request): Json<SkillRemovePreviewRequest>,
) -> Result<Json<SkillRemovePreview>, ServerError> {
    Ok(Json(
        preview_remove_in(&World::system().await?, &headers, request).await?,
    ))
}

#[cfg(test)]
#[path = "skill_registry_routes_test.rs"]
mod tests;
