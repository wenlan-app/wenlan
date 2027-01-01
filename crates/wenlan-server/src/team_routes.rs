// SPDX-License-Identifier: Apache-2.0
//! The team server (`wenlan_core::team`, `wenlan_types::team`).
//!
//! Two parts:
//!
//! - **On this computer only** (the daemon's own loopback router): the
//!   member list (`/api/team/*`), hosting a Space for the team, and, on a
//!   member's computer, reading a join code (`/api/team/join`).
//! - **The team listener** ([`serve_team_listener`]), only when
//!   `WENLAN_TEAM_ADDR` is set: a separate listener that serves nothing but
//!   `/health`, `/team/v1/*` (desktops sync a Space's page versions) and
//!   `/mcp` (AI tools), each request checked against a member's key first.
//!   None of the daemon's own routes are reachable through it; MCP reaches
//!   the daemon over loopback, pinned to the member's Space.
//!
//! The team listener speaks plain HTTP. Put it behind HTTPS (a reverse
//! proxy) or reach it over a private network such as Tailscale; a member's
//! Wenlan refuses plain `http://` to a public address.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use tower::ServiceExt;
use wenlan_core::rulesync_team;
use wenlan_core::shared_space::{self, remote, Scope};
use wenlan_core::team::{self, Member};
use wenlan_types::team::{
    TeamAccess, TeamAddMemberRequest, TeamAdminRequest, TeamHostSpaceRequest, TeamJoinRequest,
    TeamJoinResponse, TeamMember, TeamMemberKey, TeamMembershipRequest, TeamRenameRequest,
    TeamRole, TeamRulesDecisionRequest, TeamStartRequest, TeamStatus, TeamUpdateMemberRequest,
    DEFAULT_TEAM_PORT,
};

use crate::error::ServerError;
use crate::lifecycle::ShutdownHandle;
use crate::route_registry::{get, post, put, TrackedRouter};
use crate::state::SharedState;

/// The environment variable that turns the team listener on: the address
/// to listen on, such as `0.0.0.0:7879`.
pub const TEAM_ADDR_ENV: &str = "WENLAN_TEAM_ADDR";
/// The address put in invite links, for a server started with
/// `WENLAN_TEAM_ADDR` (Docker), such as `https://wenlan.example.com`.
pub const TEAM_URL_ENV: &str = "WENLAN_TEAM_URL";
/// Set (to anything) on a server started with `WENLAN_TEAM_ADDR`: the
/// owner's invite link is made again and logged; the old one stops.
pub const NEW_OWNER_LINK_ENV: &str = "WENLAN_TEAM_NEW_OWNER_LINK";
/// The SHA-256 of the owner's key, which the owner's own Wenlan made and
/// keeps (`wenlan-server team <address> --owner <sha256>`): the server takes
/// it as the owner's on its first start instead of printing a new link.
/// Only the hash is ever on this machine, never the key.
pub const OWNER_SHA256_ENV: &str = "WENLAN_TEAM_OWNER_SHA256";

/// The name a server nobody sits at gives its owner until the owner's own
/// Wenlan takes the owner link and says who they are.
const OWNER_STAND_IN: &str = "Owner";
const JOINED_ROUTE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(6);
const JOINED_PAGE_BATCH_LIMIT: usize = 200;
const JOINED_PAGE_HARD_LIMIT: usize = 10_000;

fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Where the owner turned the team listener on from the app (`team.json`
/// `listen`), as the running listener follows it. `WENLAN_TEAM_ADDR`, when
/// set, wins and cannot be turned off from the app.
static LISTEN: LazyLock<tokio::sync::watch::Sender<Option<String>>> =
    LazyLock::new(|| tokio::sync::watch::channel(None).0);

fn listening() -> Option<String> {
    env_value(TEAM_ADDR_ENV).or_else(|| LISTEN.borrow().clone())
}

/// This Wenlan is a team's server, or is set up to be one: it has the
/// team listener on, people or hosted Spaces.
fn hosts_a_team(file: &team::TeamFile, hosted: usize) -> bool {
    listening().is_some() || file.listen.is_some() || !file.members.is_empty() || hosted > 0
}

// ===== On this computer =====

mod ai_tool;
pub use ai_tool::TeamQuestions;

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/team", get(handle_team_status).put(handle_rename_team))
        .route("/api/team/ai-tool/question", post(ai_tool::question))
        .route("/api/team/ai-tool/answer", post(ai_tool::answer))
        .route("/api/team/members", post(handle_add_member))
        .route(
            "/api/team/members/{id}",
            put(handle_update_member).delete(handle_remove_member),
        )
        .route("/api/team/members/{id}/key", post(handle_new_member_key))
        .route("/api/team/invites", post(handle_create_invite))
        .route("/api/team/members/{id}/invite", post(handle_reissue_invite))
        .route(
            "/api/team/members/{id}/approve",
            post(handle_approve_member),
        )
        .route(
            "/api/team/members/{id}/compromised",
            post(handle_compromised),
        )
        .route("/api/team/members/{id}/admin", put(handle_set_admin))
        .route("/api/team/members/{id}/keys", get(handle_member_keys))
        .route("/api/team/my-tools", get(handle_my_tools))
        .route(
            "/api/team/my-tools/{id}",
            crate::route_registry::delete(handle_remove_my_tool),
        )
        .route(
            "/api/team/members/{id}/keys/{key}",
            crate::route_registry::delete(handle_revoke_member_key),
        )
        .route("/api/team/spaces", post(handle_host_space))
        .route("/api/team/library/draft", get(library::draft))
        .route("/api/team/library/spaces", get(library::spaces))
        .route("/api/team/library/reach", get(library::reach))
        .route("/api/team/library/sent", get(library::sent))
        .route("/api/team/library/terminal", post(library::terminal))
        .route("/api/team/rules/shared", get(rules::shared))
        .route("/api/team/rules/received", get(rules::received))
        .route("/api/team/rules/everywhere", put(rules::everywhere))
        .route("/api/team/rules/share", post(rules::share))
        .route("/api/team/rules/unshare", post(rules::unshare))
        .route("/api/team/skills/shared", get(skills::shared))
        .route("/api/team/skills/share", post(skills::share))
        .route("/api/team/skills/unshare", post(skills::unshare))
        .route("/api/team/skills/offer", post(skills::offer))
        .route(
            "/api/team/skills/offer/{id}/withdraw",
            post(skills::withdraw_offer),
        )
        .route(
            "/api/team/skills/offers/{id}/decision",
            post(skills::decide),
        )
        .route("/api/team/rules/offer", post(rules::offer))
        .route(
            "/api/team/rules/offer/{id}/withdraw",
            post(rules::withdraw_offer),
        )
        .route("/api/team/rules/locks", post(rules::lock))
        .route("/api/team/rules/unlock", post(rules::unlock))
        .route("/api/team/rules/proposals", post(rules::proposals))
        .route("/api/team/rules/propose", post(rules::propose))
        .route(
            "/api/team/rules/proposals/{id}/decision",
            post(rules::decide),
        )
        .route("/api/team/joined/library", get(handle_joined_library))
        .route(
            "/api/team/joined/{team_id}/pages/{page_id}",
            get(handle_joined_page),
        )
        .route("/api/team/join", post(handle_join))
        .route("/api/team/start", post(handle_start_team))
        .route("/api/team/stop", post(handle_stop_team))
        .route("/api/team/firewall", get(handle_firewall))
        .route(
            "/api/team/membership",
            get(handle_list_memberships)
                .post(handle_remember_membership)
                .delete(handle_forget_membership),
        )
}

/// GET /api/team/firewall — on Windows, whether other computers get
/// through Windows Firewall to this computer's team listener; `null`
/// elsewhere, when the rules cannot be read, or when the listener is on
/// this computer only (no other computer is meant to get through).
pub async fn handle_firewall() -> Json<Option<wenlan_types::team::TeamFirewall>> {
    let local_only = listening()
        .and_then(|addr| addr.parse::<std::net::SocketAddr>().ok())
        .is_some_and(|addr| addr.ip().is_loopback());
    if local_only {
        return Json(None);
    }
    Json(crate::team_firewall::check().await)
}

/// When this computer is no team's server but its person owns a team
/// whose server is elsewhere (Docker): that server's url and their key.
/// The `/api/team` routes then manage that team, on its server.
async fn managed_elsewhere() -> Result<Option<(String, String)>, ServerError> {
    blocking(|| {
        let file = team::read_team(&team::team_path())?;
        let settings = shared_space::settings_path();
        if hosts_a_team(&file, team::hosted_spaces(&settings)?.len()) {
            return Ok(None);
        }
        shared_space::owned_team(&settings)
    })
    .await
}

/// One management call on the owned team's server, its answer read as `T`.
async fn on_server<T: serde::de::DeserializeOwned>(
    (url, key): &(String, String),
    method: reqwest::Method,
    path: &str,
    body: Option<serde_json::Value>,
) -> Result<T, ServerError> {
    let value = remote::admin(url, key, method, path, body.as_ref())
        .await
        .map_err(ServerError::ValidationError)?;
    serde_json::from_value(value)
        .map_err(|_| ServerError::Internal(format!("{url} answered something unexpected")))
}

/// Renames the Space `name` here (or only changes its description), and
/// what it is shared through goes with it:
/// - a Space synced from the team this person owns on another server is
///   renamed there first, for the whole team;
/// - a Space shared through a folder or a team keeps its folder and member;
/// - a Space hosted here keeps its team access, and members' computers
///   follow it by its id.
pub(crate) async fn rename_space(
    state: &SharedState,
    name: &str,
    new_name: &str,
    description: Option<&str>,
) -> Result<wenlan_core::db::Space, ServerError> {
    let (db, page_root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    let new_name = new_name.trim();
    let settings = shared_space::settings_path();
    let share = shared_space::share_settings_at(&settings, &Scope::Space(name.to_string()))?;
    let renaming = new_name != name;
    // Refuse a name another Space already has (any letter case) before the
    // team server hears of the rename, so the two never disagree.
    if renaming {
        if let Some(existing) = db.brief_space_name(new_name).await? {
            if existing != name {
                return Err(wenlan_core::WenlanError::Conflict(format!(
                    "A Space named \"{existing}\" already exists."
                ))
                .into());
            }
        }
    }
    if renaming {
        // A paused team Space keeps its name until it is taken off the team.
        let (settings, wanted) = (settings.clone(), new_name.to_lowercase());
        let paused = blocking(move || team::paused_spaces(&settings)).await?;
        if let Some((kept, _)) = paused.iter().find(|(kept, _)| {
            let kept = kept.to_lowercase();
            kept == wanted || kept == name.to_lowercase()
        }) {
            return Err(wenlan_core::WenlanError::Conflict(format!(
                "A paused team Space uses the name \"{kept}\". Take it off the team first."
            ))
            .into());
        }
    }
    if renaming && share.as_ref().is_some_and(|share| share.hosted) {
        // Access is kept by name, so a name the team already uses would open
        // this Space to that one's members.
        let (from, to) = (name.to_string(), new_name.to_string());
        if blocking(move || team::space_name_in_use(&team::team_path(), &from, &to)).await? {
            return Err(wenlan_core::WenlanError::Conflict(format!(
                "The team already uses the name \"{new_name}\". Choose another name."
            ))
            .into());
        }
    }
    if renaming && share.is_some() {
        let owned = blocking({
            let settings = settings.clone();
            move || shared_space::owned_team(&settings)
        })
        .await?;
        let host = share.as_ref().and_then(|share| share.host.as_ref());
        if let (Some(owned), Some(host)) = (owned, host) {
            if owned.0 == host.url {
                let request = TeamHostSpaceRequest {
                    space: host.space.clone(),
                    everyone: None,
                    rename_to: Some(new_name.to_string()),
                };
                let _: wenlan_types::shared_space::SharedSyncCounts =
                    on_server(&owned, reqwest::Method::POST, "/spaces", json_of(&request)).await?;
            }
        }
    }
    if renaming {
        // No Space has this name, so a share under it belongs to one that is
        // gone, and this Space must not take it over.
        crate::spaces_routes::end_leftover_shares(&db, new_name).await?;
    }
    let folder = match page_root.as_deref().filter(|_| renaming) {
        Some(root) => wenlan_core::space_folders::space_folder(&db, root, name).await,
        None => None,
    };
    let root = page_root.clone();
    let space = db
        .update_space(name, new_name, description)
        .await
        .map_err(ServerError::from)?;
    if renaming {
        // The Space has its new name by now, so the share below follows it even
        // when this fails.
        if let Err(error) = wenlan_core::config::follow_renamed_space(name, &space.name) {
            tracing::warn!("[spaces] the sources, skills or folders of a renamed Space did not follow it: {error}");
        }
    }
    if let Some(root) = page_root.filter(|_| renaming) {
        // After the answer: a large Space has many files.
        let (db, space) = (db.clone(), space.name.clone());
        tokio::spawn(async move {
            let files = wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root, &db);
            if let Err(error) = files.rewrite_space_files(&db, &space).await {
                tracing::warn!("[spaces] files of a renamed Space not rewritten: {error}");
            }
        });
    }
    if renaming {
        if let Some(share) = share {
            let (from, to) = (name.to_string(), new_name.to_string());
            blocking(move || {
                shared_space::rename_share(&settings, &from, &to)?;
                if share.hosted {
                    team::rename_space_access(&team::team_path(), &from, &to)?;
                }
                // Renamed on the team server just now: this computer
                // follows it under its new name there.
                if let Some(host) = share.host.filter(|host| host.space == from) {
                    let owner = shared_space::owned_team(&settings)?
                        .is_some_and(|(url, _)| url == host.url);
                    if owner {
                        shared_space::update_share(
                            &settings,
                            &Scope::Space(to.clone()),
                            |share| {
                                if let Some(host) = share.host.as_mut() {
                                    host.space = to.clone();
                                }
                            },
                        )?;
                    }
                }
                Ok(())
            })
            .await?;
        }
        // After the answer: a rules sync can take a while.
        tokio::spawn(crate::skill_registry_routes::bring_skills_to_tools());
    }
    if let (Some(from), Some(root)) = (folder, root) {
        // The person's order of the folders inside goes with the Space's own.
        let to = wenlan_core::space_folders::space_folder(&db, &root, &space.name).await;
        if let Some(to) = to {
            if let Err(error) =
                wenlan_core::sidebar_order::follow_folder(&db, &from, Some(&to)).await
            {
                tracing::warn!("[spaces] the folders of a renamed Space lost their order: {error}");
            }
        }
    }
    Ok(space)
}

/// This computer's person's name, as their profile has it.
async fn own_name(state: &SharedState) -> Option<String> {
    let db = { state.read().await.db.clone() }?;
    let profile = db.get_profile().await.ok().flatten()?;
    let name = profile.display_name?.trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// Records the person here as the owner of a team this computer is the
/// server of when the team has none: one started from the app or
/// `wenlan team start` before the starter was recorded. A server nobody sits
/// at (`WENLAN_TEAM_ADDR`, the personal cloud) makes its own owner.
async fn own_started_team(state: &SharedState, path: &std::path::Path) -> Result<(), ServerError> {
    if env_value(TEAM_ADDR_ENV).is_some() || env_value(crate::cloud_pass::ACCOUNT_ENV).is_some() {
        return Ok(());
    }
    let unowned = {
        let path = path.to_path_buf();
        blocking(move || {
            let file = team::read_team(&path)?;
            let hosted = team::hosted_spaces(&shared_space::settings_path())?.len();
            Ok(hosts_a_team(&file, hosted) && !team::has_owner(&path)?)
        })
        .await?
    };
    if !unowned {
        return Ok(());
    }
    let name = own_name(state)
        .await
        .unwrap_or_else(|| OWNER_STAND_IN.to_string());
    let path = path.to_path_buf();
    blocking(move || team::ensure_owner(&path, &name).map(|_| ())).await
}

fn json_of<T: serde::Serialize>(value: &T) -> Option<serde_json::Value> {
    serde_json::to_value(value).ok()
}

/// Percent-encodes one path segment or query value.
fn encoded(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, wenlan_core::error::WenlanError> + Send + 'static,
) -> Result<T, ServerError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map_err(ServerError::from)
}

/// How long the owned team's server may take before this computer answers alone.
const STATUS_READ_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// GET /api/team — the member list (never a key) and the Spaces this
/// Wenlan hosts for the team.
pub async fn handle_team_status() -> Result<Json<TeamStatus>, ServerError> {
    if let Some(owned) = managed_elsewhere().await? {
        // Read for its owner. When the server cannot be reached, this
        // computer says it is on no team of its own. The window waits for this
        // answer before it shows any page, so an unreachable server gets 5 s.
        let read = on_server::<TeamStatus>(&owned, reqwest::Method::GET, "", None);
        match tokio::time::timeout(STATUS_READ_LIMIT, read).await {
            Ok(Ok(mut status)) => {
                status.remote = Some(owned.0);
                status.listening = None;
                status.suggested_urls = Vec::new();
                return Ok(Json(status));
            }
            Ok(Err(error)) => tracing::debug!("[team] the owned team was not read: {error}"),
            Err(_) => tracing::debug!("[team] the owned team did not answer in time"),
        }
    }
    let status = blocking(|| {
        let path = team::team_path();
        let file = team::read_team(&path)?;
        let spaces = team::hosted_spaces(&shared_space::settings_path())?;
        // A Wenlan that hosts nothing and has no members is on no team of
        // its own: no team.json is made for it.
        let info = if spaces.is_empty() && file.members.is_empty() && file.listen.is_none() {
            file.info()
        } else {
            Some(team::team_info(&path)?)
        };
        let port = listening()
            .and_then(|addr| addr.parse::<std::net::SocketAddr>().ok())
            .map(|addr| addr.port())
            .unwrap_or(DEFAULT_TEAM_PORT);
        Ok(TeamStatus {
            team: info,
            members: file.members.iter().map(Member::to_wire).collect(),
            everyone: file
                .everyone
                .iter()
                .map(|(space, access)| wenlan_types::team::TeamSpaceAccess {
                    space: space.clone(),
                    access: *access,
                    id: None,
                })
                .collect(),
            spaces: spaces.into_iter().map(|(name, _)| name).collect(),
            listening: listening(),
            url: env_value(TEAM_URL_ENV).or(file.url.clone()),
            suggested_urls: suggested_urls(port),
            remote: None,
            sign_in: Some(auth::configured(
                &path,
                env_value(TEAM_URL_ENV).or(file.url.clone()).as_deref(),
            )),
        })
    })
    .await?;
    Ok(Json(status))
}

/// PUT /api/team — names the team; members' Wenlans show the name on their
/// next sync pass.
pub async fn handle_rename_team(
    headers: HeaderMap,
    Json(req): Json<TeamRenameRequest>,
) -> Result<Json<wenlan_types::team::TeamInfo>, ServerError> {
    running_person(&headers)?;
    if let Some(owned) = managed_elsewhere().await? {
        let info: wenlan_types::team::TeamInfo =
            on_server(&owned, reqwest::Method::PUT, "", json_of(&req)).await?;
        // The new name shows here at once, not after the next sync pass.
        let (url, remembered) = (owned.0.clone(), info.clone());
        blocking(move || {
            shared_space::remember_team(&shared_space::settings_path(), &url, &remembered)
        })
        .await?;
        return Ok(Json(info));
    }
    let info = blocking(move || team::rename_team(&team::team_path(), &req.name)).await?;
    Ok(Json(info))
}

/// The link address when a link can be made with it, else none.
fn usable_link(url: Option<String>) -> Option<String> {
    url.filter(|url| check_link(Some(url)).is_ok())
}

/// A link address given or saved, checked before anything changes: a key
/// is never rotated for an answer that then cannot carry it.
fn check_link(url: Option<&str>) -> Result<(), ServerError> {
    match url.map(str::trim).filter(|url| !url.is_empty()) {
        Some(url) => remote::check_url(url)
            .map(|_| ())
            .map_err(ServerError::ValidationError),
        None => Ok(()),
    }
}

fn member_key(
    member: Member,
    key: String,
    url: Option<&str>,
) -> Result<TeamMemberKey, ServerError> {
    let join_code = match url.map(str::trim).filter(|url| !url.is_empty()) {
        Some(url) => {
            let url = remote::check_url(url).map_err(ServerError::ValidationError)?;
            Some(wenlan_types::team::invite_link(&url, &key))
        }
        None => None,
    };
    Ok(TeamMemberKey {
        member: member.to_wire(),
        key,
        join_code,
    })
}

/// The refusal of the owner's member management to anyone but the person
/// at this computer: an AI tool, an AI session, or a caller without the
/// person's key.
pub(crate) const ONLY_THE_PERSON_MANAGES: &str = "Only the person can change who is on the team \
     and what they can use. They do it in their own terminal (wenlan team invite, update, \
     remove or new-key) or on the Team page in Wenlan.";

/// What the team listener answers a management call it does not have.
const NO_SUCH_TEAM_CALL: &str = "no such team call";

/// Making someone an admin on a team server too old to have admins.
pub(crate) const SERVER_TOO_OLD_FOR_ADMINS: &str = "The team server is too old to have admins. \
     The team's owner updates Wenlan on the computer that hosts the team, then tries again.";

/// The refusal of making someone an admin, or an ordinary member again, to
/// anyone but the person.
pub(crate) const ONLY_THE_PERSON_GRANTS_ADMIN: &str = "Only the person can make someone an admin \
     of the team or take it back. They run: wenlan team role MEMBER admin (or member to take it \
     back)";

/// The refusal of the team's own switches to anyone but the person.
pub(crate) const ONLY_THE_PERSON_RUNS_THE_TEAM: &str = "Only the person can start, stop, rename \
     or leave a team, give it a Space, or remove one of their AI tools from it. They do it in \
     their own terminal (wenlan team) or on the Team page in Wenlan.";

/// Starting, stopping, renaming or leaving a team, hosting a Space for it and
/// removing one's own tool from it. Their key proves the person also on a
/// Wenlan that listens beyond this computer, where a server's owner uses the
/// command line on that server.
fn running_person(headers: &HeaderMap) -> Result<(), ServerError> {
    proven_person(headers, ONLY_THE_PERSON_RUNS_THE_TEAM)
}

fn proven_person(headers: &HeaderMap, refusal: &str) -> Result<(), ServerError> {
    if crate::memory_routes::caller_is_person(headers)
        && !headers.contains_key(wenlan_types::SESSION_HEADER)
    {
        return Ok(());
    }
    Err(ServerError::ValidationError(refusal.into()))
}

/// The refusal to change a Space the team uses for anyone but the person.
pub(crate) const ONLY_THE_PERSON_CHANGES_A_TEAM_SPACE: &str = "Only the person can rename, \
     delete or stop sharing a Space their team uses. They do it in Wenlan. In their own terminal \
     they can delete it with: wenlan spaces delete NAME";

/// Renaming, deleting or no longer sharing the Space `name` when this
/// computer hosts it for a team, or renaming it on the team server this
/// person runs. Any other Space is not the team's and passes.
pub(crate) async fn team_space_person(
    headers: &HeaderMap,
    name: &str,
    renaming: bool,
) -> Result<(), ServerError> {
    let scope = Scope::Space(name.to_string());
    let teams = blocking(move || {
        let settings = shared_space::settings_path();
        let Some(share) = shared_space::share_settings_at(&settings, &scope)? else {
            return Ok(false);
        };
        Ok(share.hosted
            || renaming
                && match share.host {
                    Some(host) => {
                        shared_space::owned_team(&settings)?.is_some_and(|(url, _)| url == host.url)
                    }
                    None => false,
                })
    })
    .await?;
    if !teams {
        return Ok(());
    }
    proven_person(headers, ONLY_THE_PERSON_CHANGES_A_TEAM_SPACE)
}

/// The owner's member management answers only the person using this
/// computer: checked before anything is read, changed or forwarded to a
/// team server this person manages from here.
fn manager_person(headers: &HeaderMap) -> Result<(), ServerError> {
    if listens_beyond_this_computer() {
        return Err(ServerError::ValidationError(
            MANAGED_ON_THIS_COMPUTER_ONLY.into(),
        ));
    }
    crate::rulesync_routes::require_local_person(headers)
        .map_err(|_| ServerError::ValidationError(ONLY_THE_PERSON_MANAGES.into()))
}

/// Joining a team brings its rules and skills into this person's AI tools,
/// so only the person joins one.
pub(crate) fn joining_person(headers: &HeaderMap) -> Result<(), ServerError> {
    if listens_beyond_this_computer() {
        return Err(ServerError::ValidationError(
            JOINED_ON_THIS_COMPUTER_ONLY.into(),
        ));
    }
    crate::rulesync_routes::require_local_person(headers)
        .map_err(|_| ServerError::ValidationError(ONLY_THE_PERSON_JOINS.into()))
}

fn listens_beyond_this_computer() -> bool {
    use crate::security::BindScope;
    !matches!(
        crate::security::bind_scope_from_env(),
        BindScope::Unset | BindScope::Loopback
    )
}

/// [`MANAGED_ON_THIS_COMPUTER_ONLY`] for joining.
const JOINED_ON_THIS_COMPUTER_ONLY: &str = "This Wenlan listens beyond this computer \
     (WENLAN_BIND_ADDR), so nobody can join a team through it. Join from a Wenlan that listens \
     on this computer only.";

/// The refusal of joining a team to anyone but the person.
pub(crate) const ONLY_THE_PERSON_JOINS: &str =
    "Only the person can join a team. They open the invite link, \
     or run: wenlan team join LINK";

/// The refusal on a Wenlan that listens beyond this computer
/// (`WENLAN_BIND_ADDR`): no caller there counts as the person.
const MANAGED_ON_THIS_COMPUTER_ONLY: &str = "This Wenlan listens beyond this computer \
     (WENLAN_BIND_ADDR), so nobody can change the team's people through it. The team's owner \
     changes them from a Wenlan that listens on this computer only, or from their own computer.";

/// POST /api/team/members: adds a member. Their key is in the answer this
/// once; only its hash is kept.
pub async fn handle_add_member(
    headers: HeaderMap,
    Json(mut req): Json<TeamAddMemberRequest>,
) -> Result<Json<TeamMemberKey>, ServerError> {
    manager_person(&headers)?;
    if let Some(owned) = managed_elsewhere().await? {
        return Ok(Json(
            on_server(&owned, reqwest::Method::POST, "/members", json_of(&req)).await?,
        ));
    }
    if req.url.as_deref().is_none_or(|url| url.trim().is_empty()) {
        req.url = link_address().await?;
    }
    if let Some(url) = req.url.as_deref().filter(|url| !url.trim().is_empty()) {
        remote::check_url(url).map_err(ServerError::ValidationError)?;
    }
    let (member, key) = {
        let spaces = req.spaces.clone();
        let name = req.name.clone();
        blocking(move || team::invite_with_key(&team::team_path(), &name, &spaces)).await?
    };
    Ok(Json(member_key(member, key, req.url.as_deref())?))
}

/// PUT /api/team/members/{id} — renames a member or changes their Spaces.
pub async fn handle_update_member(
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<TeamUpdateMemberRequest>,
) -> Result<Json<TeamMember>, ServerError> {
    manager_person(&headers)?;
    if let Some(owned) = managed_elsewhere().await? {
        let path = format!("/members/{}", encoded(&id));
        return Ok(Json(
            on_server(&owned, reqwest::Method::PUT, &path, json_of(&req)).await?,
        ));
    }
    let member = blocking(move || {
        team::update_member(
            &team::team_path(),
            &id,
            req.name.as_deref(),
            req.spaces.as_deref(),
            req.only_these,
        )
    })
    .await?;
    Ok(Json(member.to_wire()))
}

/// DELETE /api/team/members/{id} — removes a member: their key stops
/// working at once. What their computer already synced stays there.
pub async fn handle_remove_member(
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<TeamMember>, ServerError> {
    manager_person(&headers)?;
    if let Some(owned) = managed_elsewhere().await? {
        let path = format!("/members/{}", encoded(&id));
        return Ok(Json(
            on_server(&owned, reqwest::Method::DELETE, &path, None).await?,
        ));
    }
    let member = blocking(move || team::remove_member(&team::team_path(), &id)).await?;
    end_member_sessions(&member.id);
    Ok(Json(member.to_wire()))
}

fn end_member_sessions(id: &str) {
    LIVE_SESSIONS.delete_member(id);
    drop_member_mcp(&LIVE_MCP, id);
}

#[derive(Debug, Default, Deserialize)]
pub struct NewKeyQuery {
    #[serde(default)]
    pub url: Option<String>,
}

/// POST /api/team/members/{id}/key: a new key for a member; the old one
/// stops working. The key is in the answer this once.
pub async fn handle_new_member_key(
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<NewKeyQuery>,
) -> Result<Json<TeamMemberKey>, ServerError> {
    manager_person(&headers)?;
    if let Some(owned) = managed_elsewhere().await? {
        let mut path = format!("/members/{}/key", encoded(&id));
        if let Some(url) = query.url.as_deref().filter(|url| !url.trim().is_empty()) {
            path.push_str(&format!("?url={}", encoded(url)));
        }
        return Ok(Json(
            on_server(&owned, reqwest::Method::POST, &path, None).await?,
        ));
    }
    let url = match query.url.filter(|url| !url.trim().is_empty()) {
        Some(url) => Some(url),
        None => link_address().await?,
    };
    // The link is checked before the old key stops working.
    check_link(url.as_deref())?;
    let (member, key) = blocking(move || team::new_member_key(&team::team_path(), &id)).await?;
    Ok(Json(member_key(member, key, url.as_deref())?))
}

/// The address invite links use, checked, or the reason there is none.
async fn invite_address() -> Result<String, ServerError> {
    link_address()
        .await?
        .and_then(|url| remote::check_url(url.trim()).ok())
        .ok_or_else(|| {
            ServerError::Conflict(
                "set the address people reach this server at (WENLAN_TEAM_URL) first".into(),
            )
        })
}

fn invite_link_of(member: Member, token: &str, base: &str) -> wenlan_types::team::TeamInviteLink {
    wenlan_types::team::TeamInviteLink {
        member: member.to_wire(),
        link: wenlan_types::team::invite_link(base, token),
    }
}

/// POST /api/team/invites: a member with no key and a sign-in invite link,
/// for the owner to give them. The link is in the answer this once.
pub async fn handle_create_invite(
    headers: HeaderMap,
    Json(req): Json<wenlan_types::team::TeamInviteRequest>,
) -> Result<Json<wenlan_types::team::TeamInviteLink>, ServerError> {
    manager_person(&headers)?;
    if let Some(owned) = managed_elsewhere().await? {
        return Ok(Json(
            on_server(&owned, reqwest::Method::POST, "/invites", json_of(&req)).await?,
        ));
    }
    let base = invite_address().await?;
    let (member, token) = blocking(move || {
        team::create_invited_member(
            &team::team_path(),
            &req.name,
            req.email.as_deref(),
            &req.spaces,
        )
    })
    .await?;
    Ok(Json(invite_link_of(member, &token, &base)))
}

/// POST /api/team/members/{id}/invite: a new sign-in invite link for a
/// member; the old one stops working.
pub async fn handle_reissue_invite(
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<wenlan_types::team::TeamInviteLink>, ServerError> {
    manager_person(&headers)?;
    if let Some(owned) = managed_elsewhere().await? {
        let path = format!("/members/{}/invite", encoded(&id));
        return Ok(Json(
            on_server(&owned, reqwest::Method::POST, &path, None).await?,
        ));
    }
    let base = invite_address().await?;
    let (member, token) = blocking(move || team::reissue_invite(&team::team_path(), &id)).await?;
    Ok(Json(invite_link_of(member, &token, &base)))
}

/// POST /api/team/members/{id}/approve: lets in the account waiting on the
/// member's invite.
pub async fn handle_approve_member(
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<TeamMember>, ServerError> {
    manager_person(&headers)?;
    if let Some(owned) = managed_elsewhere().await? {
        let path = format!("/members/{}/approve", encoded(&id));
        return Ok(Json(
            on_server(&owned, reqwest::Method::POST, &path, None).await?,
        ));
    }
    let member = blocking(move || team::approve_pending(&team::team_path(), &id)).await?;
    Ok(Json(member.to_wire()))
}

/// POST /api/team/members/{id}/compromised: the member's account was taken
/// over: every sign-in, AI tool key and linked account ends, and a new key
/// is made (in the answer this once).
pub async fn handle_compromised(
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<NewKeyQuery>,
) -> Result<Json<TeamMemberKey>, ServerError> {
    manager_person(&headers)?;
    if let Some(owned) = managed_elsewhere().await? {
        let mut path = format!("/members/{}/compromised", encoded(&id));
        if let Some(url) = query.url.as_deref().filter(|url| !url.trim().is_empty()) {
            path.push_str(&format!("?url={}", encoded(url)));
        }
        return Ok(Json(
            on_server(&owned, reqwest::Method::POST, &path, None).await?,
        ));
    }
    let url = match query.url.filter(|url| !url.trim().is_empty()) {
        Some(url) => Some(url),
        None => link_address().await?,
    };
    // A stolen account's credentials end whatever the address: a link that
    // cannot be made is left out, and the key is shown on its own.
    let url = usable_link(url);
    let (member, key) = blocking(move || team::reset_compromised(&team::team_path(), &id)).await?;
    LIVE_SESSIONS.delete_member(&member.id);
    drop_member_mcp(&LIVE_MCP, &member.id);
    Ok(Json(member_key(member, key, url.as_deref())?))
}

/// GET /api/team/members/{id}/keys: a member's AI tools, for the owner.
pub async fn handle_member_keys(Path(id): Path<String>) -> Response {
    match managed_elsewhere().await {
        Ok(Some(owned)) => {
            let path = format!("/members/{}/keys", encoded(&id));
            match on_server::<Vec<wenlan_types::team::TeamToolKey>>(
                &owned,
                reqwest::Method::GET,
                &path,
                None,
            )
            .await
            {
                Ok(keys) => Json(keys).into_response(),
                Err(error) => error.into_response(),
            }
        }
        Ok(None) => member_tool_keys(&team::team_path(), &id).await,
        Err(error) => error.into_response(),
    }
}

/// DELETE /api/team/members/{id}/keys/{key}: the owner removes one of a
/// member's AI tools; it is refused at its next request.
pub async fn handle_revoke_member_key(
    headers: HeaderMap,
    Path((id, key)): Path<(String, String)>,
) -> Response {
    if let Err(refused) = manager_person(&headers) {
        return refused.into_response();
    }
    match managed_elsewhere().await {
        Ok(Some((url, owner_key))) => {
            let path = format!("/members/{}/keys/{}", encoded(&id), encoded(&key));
            match remote::admin(&url, &owner_key, reqwest::Method::DELETE, &path, None).await {
                Ok(left) => Json(left).into_response(),
                Err(error) => ServerError::ValidationError(error).into_response(),
            }
        }
        Ok(None) => revoke_member_tool_key(&team::team_path(), &LIVE_MCP, &id, &key).await,
        Err(error) => error.into_response(),
    }
}

/// PUT /api/team/members/{id}/admin `{admin}`: the owner makes a member an
/// admin of the team, or an ordinary member again. Only the person: an AI
/// tool is refused, and no MCP tool calls it. For a team this person owns
/// on another server, the server does it ([`team_admin`]).
pub async fn handle_set_admin(
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<TeamAdminRequest>,
) -> Result<Json<TeamMember>, ServerError> {
    if crate::rulesync_routes::require_local_person(&headers).is_err() {
        return Err(ServerError::ValidationError(
            ONLY_THE_PERSON_GRANTS_ADMIN.into(),
        ));
    }
    if let Some(owned) = managed_elsewhere().await? {
        let path = format!("/members/{}/admin", encoded(&id));
        return match on_server(&owned, reqwest::Method::PUT, &path, json_of(&req)).await {
            // An older team server has no such call.
            Err(ServerError::ValidationError(said)) if said == NO_SUCH_TEAM_CALL => Err(
                ServerError::ValidationError(SERVER_TOO_OLD_FOR_ADMINS.into()),
            ),
            answer => answer.map(Json),
        };
    }
    let member = blocking(move || team::set_admin(&team::team_path(), &id, req.admin)).await?;
    // Their AI tools' sessions start again with the new role.
    drop_member_mcp(&LIVE_MCP, &member.id);
    Ok(Json(member.to_wire()))
}

/// The address put in invite links when the caller gives none: the one
/// the owner set (or `WENLAN_TEAM_URL`).
async fn link_address() -> Result<Option<String>, ServerError> {
    if let Some(url) = env_value(TEAM_URL_ENV) {
        return Ok(Some(url));
    }
    blocking(|| Ok(team::read_team(&team::team_path())?.url)).await
}

/// POST /api/team/spaces: manages a legacy hosted Space's name or inherited
/// grant. New team groups and publications use the team library.
pub async fn handle_host_space(
    headers: HeaderMap,
    State(state): State<SharedState>,
    Json(req): Json<TeamHostSpaceRequest>,
) -> Result<Json<wenlan_types::shared_space::SharedSyncCounts>, ServerError> {
    running_person(&headers)?;
    if let Some(owned) = managed_elsewhere().await? {
        // The server makes the Space; this computer follows it at once.
        let counts = on_server(&owned, reqwest::Method::POST, "/spaces", json_of(&req)).await?;
        let db = { state.read().await.db.clone() };
        if let Some(db) = db {
            shared_space::follow_teams_now(&db, &shared_space::settings_path()).await;
        }
        return Ok(Json(counts));
    }
    let db = state
        .read()
        .await
        .db
        .clone()
        .ok_or(ServerError::DbNotInitialized)?;
    let space = db
        .registered_space_or_none(Some(req.space.trim()))
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .ok_or_else(|| ServerError::NotFound(format!("no Space named {:?}", req.space)))?;
    if let Some(new_name) = req.rename_to.as_deref() {
        let description = db
            .get_space(&space)
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?
            .and_then(|space| space.description);
        rename_space(&state, &space, new_name, description.as_deref()).await?;
        return Ok(Json(Default::default()));
    }
    let settings = shared_space::settings_path();
    let scope = Scope::Space(space.clone());
    if let Some(everyone) = req.everyone {
        if !shared_space::share_settings_at(&settings, &scope)?.is_some_and(|share| share.hosted) {
            return Err(ServerError::ValidationError(format!(
                "{space} is not hosted for the team"
            )));
        }
        let access = match everyone {
            wenlan_types::team::TeamEveryone::Nobody => None,
            wenlan_types::team::TeamEveryone::Read => Some(wenlan_types::team::TeamAccess::Read),
            wenlan_types::team::TeamEveryone::Write => Some(wenlan_types::team::TeamAccess::Write),
        };
        blocking(move || team::set_everyone(&team::team_path(), &space, access)).await?;
        return Ok(Json(Default::default()));
    }
    Err(ServerError::ValidationError(
        "Publishing an entire personal Space is unavailable. Create a team Space and review each item before publishing."
            .into(),
    ))
}

/// POST /api/team/join: on a member's computer: reads a join code, asks
/// the server who the key belongs to, and returns the Spaces they can use.
/// Nothing is joined yet.
pub async fn handle_join(
    State(state): State<SharedState>,
    Json(req): Json<TeamJoinRequest>,
) -> Result<Json<TeamJoinResponse>, ServerError> {
    let (url, key) = join_parts(&req.code, req.key.as_deref())?;
    let mut me = remote::me(&url, &key)
        .await
        .map_err(ServerError::ValidationError)?;
    // The name joining takes on (see handle_remember_membership), not the
    // stand-in a server nobody sits at starts its owner with.
    if me.role == TeamRole::Owner && me.name == OWNER_STAND_IN {
        if let Some(name) = own_name(&state).await {
            me.name = name;
        }
    }
    Ok(Json(TeamJoinResponse { url, me }))
}

/// POST /api/team/start: makes this computer a team's server: names the
/// team, names its owner (the person here, as the team sees what they
/// write), and turns the team listener on, now and after every restart.
pub async fn handle_start_team(
    headers: HeaderMap,
    State(state): State<SharedState>,
    Json(req): Json<TeamStartRequest>,
) -> Result<Json<TeamStatus>, ServerError> {
    running_person(&headers)?;
    // Left out (a terminal's `wenlan team start` without `--as`): the name
    // this person already has here.
    let person = match req.person.trim() {
        "" => own_name(&state).await.unwrap_or_default(),
        given => given.to_string(),
    };
    if person.is_empty() || person.chars().count() > 80 {
        return Err(ServerError::ValidationError(
            "your name needs 1 to 80 characters".into(),
        ));
    }
    // Left out, a team that ran before keeps its address and port: members
    // still reach it, and one kept to this computer stays that way.
    let saved = blocking(|| team::read_team(&team::team_path())).await?;
    let given_url = match req
        .url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
    {
        Some(url) => Some(remote::check_url(url).map_err(ServerError::ValidationError)?),
        None => None,
    };
    let same_address = given_url.is_none() || given_url == saved.url;
    // The port in the saved address, when it is the one the team listened on
    // (a proxy's address has none, or another).
    let mut saved_url = saved.url;
    let saved_address = saved_url
        .as_deref()
        .and_then(|url| reqwest::Url::parse(url).ok())
        .filter(|url| url.scheme() == "http" && url.port().is_some())
        .filter(|url| saved.last_port.is_none() || saved.last_port == url.port());
    let saved_port = saved
        .last_port
        .or(saved_address.as_ref().and_then(reqwest::Url::port));
    let port = req
        .port
        .or(saved_port.filter(|_| same_address))
        .unwrap_or(DEFAULT_TEAM_PORT);
    if let Some(mut address) = saved_address {
        if address.set_port(Some(port)).is_ok() {
            saved_url = Some(address.as_str().trim_end_matches('/').to_string());
        }
    }
    let url = given_url
        .or(saved_url)
        .or_else(|| suggested_urls(port).into_iter().next());
    let db = { state.read().await.db.clone() }.ok_or(ServerError::DbNotInitialized)?;
    if let Some(profile) = db
        .get_profile()
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
    {
        db.update_profile(&profile.id, None, Some(&person), None, None, None)
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?;
    }
    let listen = listen_addr(url.as_deref(), port);
    let name = req.name.clone();
    {
        let listen = listen.clone();
        blocking(move || {
            let path = team::team_path();
            team::rename_team(&path, &name)?;
            // The person starting the team here is its owner: publishing
            // from this computer acts as them.
            team::ensure_owner(&path, &person)?;
            team::set_listen(&path, Some(&listen), url.as_deref())
        })
        .await?;
    }
    if env_value(TEAM_ADDR_ENV).is_none() {
        LISTEN.send_replace(Some(listen));
    }
    handle_team_status().await
}

/// POST /api/team/stop: turns the team listener off: members' computers
/// stop syncing with this one until it is on again. The team, its people
/// and Spaces stay. (A listener set by `WENLAN_TEAM_ADDR` stays on.)
pub async fn handle_stop_team(headers: HeaderMap) -> Result<Json<TeamStatus>, ServerError> {
    running_person(&headers)?;
    blocking(|| team::set_listen(&team::team_path(), None, None)).await?;
    LISTEN.send_replace(None);
    handle_team_status().await
}

/// POST /api/team/membership: keeps that this computer is on the team an
/// invite link is for, even before any Space is open to this person; their
/// Spaces follow as the team opens them, and an owner manages it from here.
pub async fn handle_remember_membership(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<TeamMembershipRequest>,
) -> Result<Json<wenlan_types::team::TeamMe>, ServerError> {
    joining_person(&headers)?;
    let (url, key) = join_parts(&req.code, None)?;
    let mut me = remote::me(&url, &key)
        .await
        .map_err(ServerError::ValidationError)?;
    // The owner of a server nobody sits at starts with a stand-in name; the
    // team sees their own name from the moment they take it over.
    if me.role == TeamRole::Owner && me.name == OWNER_STAND_IN {
        if let Some(name) = own_name(&state).await {
            let path = format!("/members/{}", encoded(&me.member_id));
            let body = serde_json::json!({ "name": name });
            match remote::admin(&url, &key, reqwest::Method::PUT, &path, Some(&body)).await {
                Ok(_) => me.name = name,
                Err(error) => tracing::warn!("[team] the owner's name was not set: {error}"),
            }
        }
    }
    {
        let me = me.clone();
        blocking(move || {
            shared_space::remember_membership(&shared_space::settings_path(), &url, &key, &me)
        })
        .await?;
    }
    Ok(Json(me))
}

/// GET /api/team/membership — the teams this computer has joined: each
/// server's address, the team's name and whether this person owns it. Never
/// a key.
pub async fn handle_list_memberships(
) -> Result<Json<Vec<wenlan_types::team::TeamMembershipInfo>>, ServerError> {
    Ok(Json(
        blocking(|| shared_space::membership_infos_at(&shared_space::settings_path())).await?,
    ))
}

/// GET /api/team/joined/library — the member app's read-only view of every
/// joined team's team library, after the one this computer hosts. Each team is isolated: the member key stays in
/// the request to that team's own URL and never enters the returned payload.
pub(crate) async fn handle_joined_library(
    State(shared): State<crate::state::SharedState>,
    headers: HeaderMap,
) -> crate::member_view::MemberResponse {
    if crate::rulesync_routes::require_local_person(&headers).is_err() {
        return crate::member_view::MemberResponse::problem(
            StatusCode::FORBIDDEN,
            "Only the person can read joined team pages.",
        );
    }
    let teams = match joined(None).await {
        Ok(teams) => teams,
        Err(ServerError::ValidationError(_)) => Vec::new(),
        Err(error) => return crate::member_view::MemberResponse::from_error(error),
    };
    let (hosted, joined) = tokio::join!(
        library::hosted_library(&shared, &headers),
        futures::future::join_all(teams.into_iter().map(|(url, key, cached_team)| async move {
            joined_library_for_team(url, key, cached_team).await
        })),
    );
    // A computer that also joined its own team reads it once.
    let hosted_id = hosted
        .as_ref()
        .and_then(|hosted| hosted.team.as_ref())
        .map(|team| team.id.clone());
    let joined = joined.into_iter().filter(|joined| {
        hosted_id.is_none() || joined.team.as_ref().map(|team| &team.id) != hosted_id.as_ref()
    });
    let teams = hosted.into_iter().chain(joined).collect();
    crate::member_view::MemberResponse::json(
        StatusCode::OK,
        wenlan_types::team_library::JoinedTeamLibraries { teams },
    )
}

/// GET /api/team/joined/{team_id}/pages/{page_id} — one read-only team page
/// and the server-filtered citations that accompany it.
pub(crate) async fn handle_joined_page(
    State(shared): State<crate::state::SharedState>,
    headers: HeaderMap,
    Path((team_id, page_id)): Path<(String, String)>,
) -> crate::member_view::MemberResponse {
    if crate::rulesync_routes::require_local_person(&headers).is_err() {
        return crate::member_view::MemberResponse::problem(
            StatusCode::FORBIDDEN,
            "Only the person can read joined team pages.",
        );
    }
    if let Some(page) = library::hosted_page(&shared, &headers, &team_id, &page_id).await {
        return crate::member_view::MemberResponse::json(StatusCode::OK, page);
    }
    let teams = match joined(None).await {
        Ok(teams) => teams,
        Err(ServerError::ValidationError(_)) => Vec::new(),
        Err(error) => return crate::member_view::MemberResponse::from_error(error),
    };
    let cached_team_matches = teams
        .iter()
        .any(|(_, _, team)| team.as_ref().is_some_and(|team| team.id == team_id));
    let page = tokio::time::timeout(JOINED_ROUTE_DEADLINE, async {
        futures::future::join_all(teams.into_iter().map(|(url, key, cached_team)| {
            joined_page_for_team(url, key, cached_team, &team_id, &page_id)
        }))
        .await
        .into_iter()
        .flatten()
        .next()
    })
    .await;
    let page = match page {
        Ok(page) => page,
        Err(_) if cached_team_matches => {
            Some(wenlan_types::team_library::JoinedTeamPage::Unreachable {
                reason: unreachable_library_reason("the request deadline expired"),
            })
        }
        Err(_) => None,
    };
    match page {
        Some(page) => crate::member_view::MemberResponse::json(StatusCode::OK, page),
        None => crate::member_view::MemberResponse::problem(
            StatusCode::NOT_FOUND,
            "The team was not found.",
        ),
    }
}

async fn joined_library_for_team(
    url: String,
    key: String,
    cached_team: Option<wenlan_types::team::TeamInfo>,
) -> wenlan_types::team_library::JoinedTeamLibrary {
    let fallback_team = cached_team.clone();
    let state = tokio::time::timeout(JOINED_ROUTE_DEADLINE, async {
        let (info, pages) = tokio::join!(
            remote::library::<wenlan_types::team_library::TeamLibraryInfo>(&url, &key, ""),
            joined_team_pages(&url, &key),
        );
        match (info, pages) {
            (Ok(info), Ok((pages, truncated))) => (
                Some(info.team.clone()),
                team_joined_library_ready(&info, &pages, truncated),
            ),
            (Ok(info), Err(error)) => (
                Some(info.team),
                wenlan_types::team_library::JoinedTeamLibraryState::Unreachable {
                    reason: unreachable_library_reason(&error),
                },
            ),
            (Err(error), _) if error == remote::LINK_ENDED => (
                fallback_team.clone(),
                wenlan_types::team_library::JoinedTeamLibraryState::Unreachable {
                    reason: wenlan_types::team_library::LINK_ENDED.into(),
                },
            ),
            (Err(error), _) => (
                fallback_team.clone(),
                wenlan_types::team_library::JoinedTeamLibraryState::Unreachable {
                    reason: unreachable_library_reason(&error),
                },
            ),
        }
    })
    .await;
    let (team, library) = match state {
        Ok(result) => result,
        Err(_) => (
            fallback_team,
            wenlan_types::team_library::JoinedTeamLibraryState::Unreachable {
                reason: unreachable_library_reason("the request deadline expired"),
            },
        ),
    };
    wenlan_types::team_library::JoinedTeamLibrary { team, library }
}

async fn joined_team_pages(
    url: &str,
    key: &str,
) -> Result<(Vec<wenlan_types::team_library::TeamItem>, bool), String> {
    let mut pages = Vec::new();
    let mut offset = 0;
    loop {
        let batch = remote::library::<wenlan_types::team_library::TeamPages>(
            url,
            key,
            &format!("/pages?limit={JOINED_PAGE_BATCH_LIMIT}&offset={offset}"),
        )
        .await?;
        let count = batch.pages.len();
        let remaining = JOINED_PAGE_HARD_LIMIT.saturating_sub(pages.len());
        pages.extend(batch.pages.into_iter().take(remaining));
        if pages.len() >= JOINED_PAGE_HARD_LIMIT {
            return Ok((pages, count >= JOINED_PAGE_BATCH_LIMIT));
        }
        if count < JOINED_PAGE_BATCH_LIMIT {
            return Ok((pages, false));
        }
        offset += count;
    }
}

async fn joined_page_for_team(
    url: String,
    key: String,
    cached_team: Option<wenlan_types::team::TeamInfo>,
    team_id: &str,
    page_id: &str,
) -> Option<wenlan_types::team_library::JoinedTeamPage> {
    if cached_team.as_ref().is_some_and(|team| team.id != team_id) {
        return None;
    }
    let info = match remote::library_if_shared::<wenlan_types::team_library::TeamLibraryInfo>(
        &url, &key, "",
    )
    .await
    {
        Ok(Some(info)) if info.team.id == team_id => info,
        Ok(None) if cached_team.is_some() => {
            return Some(wenlan_types::team_library::JoinedTeamPage::NotShared)
        }
        Ok(_) => return None,
        Err(error) if cached_team.as_ref().is_some_and(|team| team.id == team_id) => {
            return Some(wenlan_types::team_library::JoinedTeamPage::Unreachable {
                reason: unreachable_library_reason(&error),
            });
        }
        Err(_) => return None,
    };
    let encoded_page = remote::urlencoding_component(page_id).ok()?;
    let page_path = format!("/pages/{encoded_page}");
    let sources_path = format!("/pages/{encoded_page}/sources");
    let (page, sources) = tokio::join!(
        remote::library_if_shared::<wenlan_types::team_library::TeamItem>(&url, &key, &page_path,),
        remote::library_if_shared::<wenlan_types::team_library::TeamPageSources>(
            &url,
            &key,
            &sources_path,
        ),
    );
    let page = match page {
        Ok(Some(page)) => page,
        Ok(None) => return Some(wenlan_types::team_library::JoinedTeamPage::NotShared),
        Err(error) => {
            return Some(wenlan_types::team_library::JoinedTeamPage::Unreachable {
                reason: unreachable_library_reason(&error),
            })
        }
    };
    let sources = match sources {
        Ok(Some(sources)) => sources,
        Ok(None) => return Some(wenlan_types::team_library::JoinedTeamPage::NotShared),
        Err(error) => {
            return Some(wenlan_types::team_library::JoinedTeamPage::Unreachable {
                reason: unreachable_library_reason(&error),
            })
        }
    };
    Some(team_joined_page_ready(&info, page, sources))
}

/// A page as the member app opens it. A private source keeps no words.
fn team_joined_page_ready(
    info: &wenlan_types::team_library::TeamLibraryInfo,
    page: wenlan_types::team_library::TeamItem,
    mut sources: wenlan_types::team_library::TeamPageSources,
) -> wenlan_types::team_library::JoinedTeamPage {
    sources.sources = sources
        .sources
        .into_iter()
        .map(|source| match source {
            wenlan_types::team_library::TeamCitation::PrivateSource { .. } => {
                wenlan_types::team_library::TeamCitation::PrivateSource {
                    label: "private source".into(),
                }
            }
            source => source,
        })
        .collect();
    wenlan_types::team_library::JoinedTeamPage::Ready {
        page: Box::new(team_joined_page_read(info, page)),
        sources,
    }
}

fn unreachable_library_reason(error: &str) -> String {
    format!("can't reach the team server: {error}")
}

fn team_joined_library_ready(
    info: &wenlan_types::team_library::TeamLibraryInfo,
    pages: &[wenlan_types::team_library::TeamItem],
    truncated: bool,
) -> wenlan_types::team_library::JoinedTeamLibraryState {
    let spaces = info
        .spaces
        .iter()
        .map(|space| wenlan_types::team_library::TeamLibrarySpace {
            space: space.clone(),
            pages: pages
                .iter()
                .filter(|page| page.space_id.as_ref() == Some(&space.id))
                .map(|page| team_page_summary(info, page))
                .collect(),
        })
        .collect();
    let team_pages = pages
        .iter()
        .filter(|page| page.space_id.is_none())
        .map(|page| team_page_summary(info, page))
        .collect();
    wenlan_types::team_library::JoinedTeamLibraryState::Ready {
        spaces,
        team_pages,
        truncated,
    }
}

fn team_page_summary(
    info: &wenlan_types::team_library::TeamLibraryInfo,
    page: &wenlan_types::team_library::TeamItem,
) -> wenlan_types::team_library::TeamPageSummary {
    wenlan_types::team_library::TeamPageSummary {
        id: page.item_id.clone(),
        title: page.title.clone(),
        space: page.space_id.as_ref().and_then(|id| {
            info.spaces
                .iter()
                .find(|space| &space.id == id)
                .map(|space| space.name.clone())
        }),
        published_by: page.publisher.clone(),
        published_at: page.published_at.clone(),
    }
}

fn team_joined_page_read(
    info: &wenlan_types::team_library::TeamLibraryInfo,
    page: wenlan_types::team_library::TeamItem,
) -> wenlan_types::team_library::TeamPageRead {
    wenlan_types::team_library::TeamPageRead {
        id: page.item_id,
        title: page.title,
        body: page.body,
        space: page.space_id.as_ref().and_then(|id| {
            info.spaces
                .iter()
                .find(|space| &space.id == id)
                .map(|space| space.name.clone())
        }),
        published_by: page.publisher,
        published_at: page.published_at,
        read_only: true,
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct MembershipQuery {
    pub url: String,
}

#[derive(Debug, Default, Deserialize)]
pub struct MyToolsQuery {
    /// One team's server; left out, every team joined here.
    #[serde(default)]
    pub url: Option<String>,
}

/// The teams joined here that `url` picks (all, without one), with the
/// member key this computer keeps for each.
async fn joined(
    url: Option<&str>,
) -> Result<Vec<(String, String, Option<wenlan_types::team::TeamInfo>)>, ServerError> {
    let wanted = match url.map(str::trim).filter(|url| !url.is_empty()) {
        Some(url) => Some(remote::check_url(url).map_err(ServerError::ValidationError)?),
        None => None,
    };
    let (memberships, infos) = blocking(|| {
        let settings = shared_space::settings_path();
        Ok((
            shared_space::memberships_at(&settings)?,
            shared_space::membership_infos_at(&settings)?,
        ))
    })
    .await?;
    let picked: Vec<_> = memberships
        .into_iter()
        .filter(|(url, _)| wanted.as_deref().is_none_or(|wanted| wanted == url))
        .map(|(url, membership)| {
            let team = infos
                .iter()
                .find(|info| info.url == url)
                .and_then(|info| info.team.clone());
            (url, membership.key, team)
        })
        .collect();
    if picked.is_empty() {
        return Err(ServerError::ValidationError(match wanted {
            Some(url) => format!("this computer has not joined the team at {url}"),
            None => "this computer has joined no team".into(),
        }));
    }
    Ok(picked)
}

/// GET /api/team/my-tools?url= — this person's AI tools on each team they
/// joined here, asked of each server with the member key kept here.
pub async fn handle_my_tools(
    Query(query): Query<MyToolsQuery>,
) -> Result<Json<Vec<wenlan_types::team::TeamToolsOnServer>>, ServerError> {
    let mut found = Vec::new();
    for (url, key, team) in joined(query.url.as_deref()).await? {
        let answer = remote::account(&url, &key, reqwest::Method::GET, "/keys").await;
        let (tools, error) = match answer.map(serde_json::from_value) {
            Ok(Ok(tools)) => (tools, None),
            Ok(Err(_)) => (
                Vec::new(),
                Some(format!("{url} answered something unexpected")),
            ),
            Err(error) => (Vec::new(), Some(error)),
        };
        found.push(wenlan_types::team::TeamToolsOnServer {
            url,
            team,
            tools,
            error,
        });
    }
    Ok(Json(found))
}

/// DELETE /api/team/my-tools/{id}?url= — removes one of this person's AI
/// tools on that team; it is refused at its next request.
pub async fn handle_remove_my_tool(
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<MyToolsQuery>,
) -> Result<Json<wenlan_types::team::TeamToolsOnServer>, ServerError> {
    running_person(&headers)?;
    let mut teams = joined(query.url.as_deref()).await?;
    if teams.len() != 1 {
        return Err(ServerError::ValidationError(
            "this computer has joined more than one team: say which with --server".into(),
        ));
    }
    let (url, key, team) = teams.remove(0);
    let path = format!("/keys/{}", encoded(&id));
    let left = remote::account(&url, &key, reqwest::Method::DELETE, &path)
        .await
        .map_err(ServerError::ValidationError)?;
    let tools = serde_json::from_value(left)
        .map_err(|_| ServerError::Internal(format!("{url} answered something unexpected")))?;
    Ok(Json(wenlan_types::team::TeamToolsOnServer {
        url,
        team,
        tools,
        error: None,
    }))
}

/// DELETE /api/team/membership?url= — this person left the team at `url`.
pub async fn handle_forget_membership(
    headers: HeaderMap,
    Query(query): Query<MembershipQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    running_person(&headers)?;
    let url = remote::check_url(&query.url).map_err(ServerError::ValidationError)?;
    blocking(move || shared_space::forget_membership(&shared_space::settings_path(), &url)).await?;
    Ok(Json(serde_json::json!({ "left": true })))
}

/// Where the team listener listens for a team started at `url`: only this
/// computer (loopback) when the invite address is this computer itself
/// (`127.0.0.1`, `localhost`, `::1`), so a local-only team is never open
/// to the network; otherwise every network, so teammates can reach it.
fn listen_addr(url: Option<&str>, port: u16) -> String {
    let host = url
        .and_then(|url| reqwest::Url::parse(url).ok())
        .and_then(|url| url.host().map(|host| host.to_owned()));
    match host {
        Some(url::Host::Ipv4(ip)) if ip.is_loopback() => format!("127.0.0.1:{port}"),
        Some(url::Host::Ipv6(ip)) if ip.is_loopback() => format!("[::1]:{port}"),
        Some(url::Host::Domain(name)) if name.eq_ignore_ascii_case("localhost") => {
            format!("127.0.0.1:{port}")
        }
        _ => format!("0.0.0.0:{port}"),
    }
}

/// Addresses others can likely reach this computer at on `port`: its
/// Tailscale address first, then its address on the local network. Read
/// from the routes the system would use (no packet is sent).
fn suggested_urls(port: u16) -> Vec<String> {
    fn local_ip(probe: &str) -> Option<std::net::IpAddr> {
        let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        socket.connect(probe).ok()?;
        Some(socket.local_addr().ok()?.ip())
    }
    let mut out = Vec::new();
    // Tailscale's own address; only a computer on a tailnet routes it.
    if let Some(std::net::IpAddr::V4(ip)) = local_ip("100.100.100.100:53") {
        let [a, b, ..] = ip.octets();
        if a == 100 && (64..128).contains(&b) {
            out.push(format!("http://{ip}:{port}"));
        }
    }
    if let Some(std::net::IpAddr::V4(ip)) = local_ip("192.0.2.1:80") {
        let url = format!("http://{ip}:{port}");
        if ip.is_private() && !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

/// The server's url and the key, from a join code or a url and a key.
pub(crate) fn join_parts(code: &str, key: Option<&str>) -> Result<(String, String), ServerError> {
    let (url, key) = match key.map(str::trim).filter(|key| !key.is_empty()) {
        Some(key) => (code.trim().to_string(), key.to_string()),
        None => wenlan_types::team::split_join_code(code).ok_or_else(|| {
            // A link that ends in what looks like a key, but not a real one.
            if code
                .trim()
                .split_once('#')
                .is_some_and(|(url, key)| !url.trim().is_empty() && key.trim().starts_with("wlt_"))
            {
                return ServerError::ValidationError(
                    "this invite key is not valid: ask whoever invited you for a new link".into(),
                );
            }
            ServerError::ValidationError(
                "this is not an invite link: it looks like https://…/join#wlt_…".into(),
            )
        })?,
    };
    if !wenlan_types::team::is_team_key(&key) {
        return Err(ServerError::ValidationError(
            "this is not a member key".into(),
        ));
    }
    let url = remote::check_url(&url).map_err(ServerError::ValidationError)?;
    Ok((url, key))
}

// ===== The team listener =====

pub(crate) type McpService = rmcp::transport::streamable_http_server::StreamableHttpService<
    wenlan_mcp::tools::WenlanMcpServer,
    rmcp::transport::streamable_http_server::session::local::LocalSessionManager,
>;

/// The browser sessions of the team listener. One for the whole process, so
/// the daemon's own `/api/team` calls (a member removed, an account taken
/// over) end a member's sessions as the listener's own calls do.
static LIVE_SESSIONS: LazyLock<Arc<crate::team_session::SessionStore>> =
    LazyLock::new(Arc::default);

#[derive(Clone)]
struct TeamState {
    team_path: PathBuf,
    settings_path: PathBuf,
    /// The listener needs the host's current shared-page IDs to suppress old
    /// snapshots whose citations predate the source filter.
    db: Option<Arc<wenlan_core::db::MemoryDB>>,
    library: Option<library::Host>,
    /// The daemon's own loopback address, which MCP reaches it at.
    daemon_url: String,
    /// Dispatch the forwarded browser request without a listening socket.
    #[cfg(test)]
    in_process_daemon: Option<crate::router::AppRouter>,
    /// One MCP service per member, Space and access, so a connection's
    /// session stays with the service that made it.
    mcp: McpCache,
    /// Browser sessions, in memory only.
    sessions: Arc<crate::team_session::SessionStore>,
    /// Sign-in with an identity provider.
    auth: Arc<auth::AuthState>,
    /// AI tools waiting for a member to type their short code.
    device: Arc<device::DeviceStore>,
    /// Set when this is one person's Wenlan in the personal cloud.
    cloud: Option<Arc<CloudTenant>>,
}

/// One person's Wenlan in the personal cloud: whose it is, and the key its
/// entrance's passes are checked with.
struct CloudTenant {
    account: crate::cloud_locator::AccountId,
    key: crate::cloud_pass::PassKey,
}

impl CloudTenant {
    /// From [`crate::cloud_pass::ACCOUNT_ENV`] and the key in the data
    /// folder. A tenant whose key cannot be read takes no pass at all.
    fn from_env(team_path: &std::path::Path) -> Option<Self> {
        let account = env_value(crate::cloud_pass::ACCOUNT_ENV)?;
        let Some(account) = crate::cloud_locator::AccountId::parse(&account) else {
            tracing::error!("[cloud] the account id is not one; every request is refused");
            return Some(Self {
                account: crate::cloud_locator::AccountId::new(),
                key: crate::cloud_pass::PassKey::random().ok()?,
            });
        };
        let key = match crate::cloud_pass::PassKey::read(
            &team_path.with_file_name(crate::cloud_pass::ACCOUNT_KEY_FILE),
        ) {
            Ok(key) => key,
            Err(error) => {
                tracing::error!(
                    "[cloud] the pass key cannot be read ({error}); every request is refused"
                );
                crate::cloud_pass::PassKey::random().ok()?
            }
        };
        Some(Self { account, key })
    }
}

/// MCP services by (member, Space, access).
type McpCache = Arc<std::sync::Mutex<HashMap<(String, String, TeamAccess), McpService>>>;

/// The team listener's MCP services. One for the whole process, so the
/// daemon's own `/api/team` calls drop a member's as the listener's do.
static LIVE_MCP: LazyLock<McpCache> = LazyLock::new(Arc::default);

/// Drops every MCP service of a member, after a member is removed, an
/// account taken over or an AI tool removed: the next request starts a new
/// session, and authenticates again on the way.
fn drop_member_mcp(cache: &McpCache, member_id: &str) {
    cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retain(|(member, _, _), _| member != member_id);
}

/// Runs the team listener while it is on: `WENLAN_TEAM_ADDR`, or the
/// address the owner turned it on at from the app (kept in `team.json`, so
/// it is on again after a restart). Turning it off or on from the app
/// stops or starts it without a restart. A listener that cannot start is
/// logged; the daemon goes on without it.
pub async fn serve_team_listener(shared: SharedState, shutdown: ShutdownHandle) {
    let (port, db) = {
        let shared = shared.read().await;
        (shared.bound_port, shared.db.clone())
    };
    let Some(db) = db else {
        tracing::warn!("[team] listener not started without the local database");
        return;
    };
    let state = TeamState {
        team_path: team::team_path(),
        settings_path: shared_space::settings_path(),
        db: Some(db),
        library: Some(library::Host::new(
            &team::team_path(),
            wenlan_core::team_library::memories_enabled(),
        )),
        daemon_url: format!("http://127.0.0.1:{port}"),
        #[cfg(test)]
        in_process_daemon: {
            // The live listener always uses its HTTP transport.
            None
        },
        mcp: LIVE_MCP.clone(),
        sessions: LIVE_SESSIONS.clone(),
        auth: Arc::new(auth::AuthState::from_config(&team::team_path())),
        device: Arc::default(),
        cloud: CloudTenant::from_env(&team::team_path()).map(Arc::new),
    };
    let kept = {
        let path = state.team_path.clone();
        tokio::task::spawn_blocking(move || team::read_team(&path).map(|file| file.listen))
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
    };
    LISTEN.send_replace(kept);
    if state.cloud.is_some() {
        cloud_owner(&state).await;
    } else if env_value(TEAM_ADDR_ENV).is_some() {
        owner_link_for_headless_server(&state).await;
    }
    auth::announce(&state).await;
    let mut changes = LISTEN.subscribe();
    let stop = shutdown.subscribe();
    loop {
        changes.borrow_and_update();
        if crate::lifecycle::shutdown_requested(&stop) {
            return;
        }
        let Some(addr) = listening() else {
            tokio::select! {
                _ = crate::lifecycle::wait_for_shutdown(stop.clone()) => return,
                changed = changes.changed() => if changed.is_err() { return },
            }
            continue;
        };
        if let Some(host) = &state.library {
            if let Err(error) = host.migrate(&state).await {
                tracing::warn!(%error, "Hosted Space migration will be retried on access");
            }
        }
        let listener = match crate::lifecycle::bind_listener(&addr).await {
            Ok(listener) => listener,
            Err(error) => {
                tracing::error!("[team] cannot listen on {addr}: {error}");
                tokio::select! {
                    _ = crate::lifecycle::wait_for_shutdown(stop.clone()) => return,
                    changed = changes.changed() => if changed.is_err() { return },
                }
                continue;
            }
        };
        tracing::info!(
            "[team] team listener on http://{addr}: only /health, /join, /team/v1 and /mcp, each checked against a member key. Serve it over HTTPS or a private network (Tailscale)."
        );
        let app = team_router(state.clone());
        let mut until = changes.clone();
        let stop_for = stop.clone();
        let ended = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = crate::lifecycle::wait_for_shutdown(stop_for) => {}
                _ = until.changed() => {}
            }
        })
        .await;
        if let Err(error) = ended {
            tracing::error!("[team] team listener stopped: {error}");
            return;
        }
        if crate::lifecycle::shutdown_requested(&stop) {
            return;
        }
        // Turned off, or moved: the loop listens again as it says now.
    }
}

/// A person's Wenlan in the personal cloud has one member, its owner, who
/// only ever comes in with the entrance's pass: made on the first start,
/// with a key nobody keeps.
async fn cloud_owner(state: &TeamState) {
    let path = state.team_path.clone();
    let made =
        tokio::task::spawn_blocking(move || -> Result<(), wenlan_core::error::WenlanError> {
            if !team::has_owner(&path)? {
                team::owner_key(&path, OWNER_STAND_IN)?;
            }
            Ok(())
        })
        .await;
    if !matches!(made, Ok(Ok(()))) {
        tracing::error!("[cloud] the owner could not be made");
    }
}

/// A server nobody sits at (started with `WENLAN_TEAM_ADDR`, as in
/// Docker): the first start makes the team's owner and logs their invite
/// link once. The owner opens it in their own Wenlan and manages the team
/// from there. `WENLAN_TEAM_NEW_OWNER_LINK` makes a new link (the old one
/// stops working).
async fn owner_link_for_headless_server(state: &TeamState) {
    let path = state.team_path.clone();
    let renew = env_value(NEW_OWNER_LINK_ENV).is_some();
    let given = env_value(OWNER_SHA256_ENV);
    let made =
        tokio::task::spawn_blocking(move || -> Result<_, wenlan_core::error::WenlanError> {
            if let Some(hash) = given {
                // The owner's Wenlan made this key and joins with it by
                // itself; a restart with the same command changes nothing.
                if team::is_owner_hash(&path, &hash)? {
                    return Ok(None);
                }
                if team::has_owner(&path)? && !renew {
                    tracing::warn!(
                        "[team] the team already has an owner, so the owner's key in the start command is not used. To make it the owner's, start the server once with {NEW_OWNER_LINK_ENV}=1."
                    );
                    return Ok(None);
                }
                team::set_owner_hash(&path, OWNER_STAND_IN, &hash)?;
                println!(
                    "\nWenlan team server is running. The Wenlan that made the start command joins it by itself as the team's owner.\n"
                );
                tracing::info!("[team] the owner's key (its SHA-256) from the start command was taken");
                return Ok(None);
            }
            if team::has_owner(&path)? && !renew {
                return Ok(None);
            }
            let file = team::read_team(&path)?;
            let (_, key) = team::owner_key(&path, OWNER_STAND_IN)?;
            Ok(Some((key, file.url)))
        })
        .await;
    let (key, kept_url) = match made {
        Ok(Ok(Some(made))) => made,
        Ok(Ok(None)) => return,
        Ok(Err(error)) => {
            tracing::error!("[team] the owner's invite link was not made: {error}");
            return;
        }
        Err(_) => return,
    };
    let port = listening()
        .and_then(|addr| addr.parse::<std::net::SocketAddr>().ok())
        .map(|addr| addr.port())
        .unwrap_or(DEFAULT_TEAM_PORT);
    let url = env_value(TEAM_URL_ENV)
        .or(kept_url)
        .or_else(|| suggested_urls(port).into_iter().next())
        .unwrap_or_else(|| format!("http://localhost:{port}"));
    if env_value(TEAM_URL_ENV).is_none() {
        tracing::warn!(
            "[team] {TEAM_URL_ENV} is not set: the invite links use {url}, a guess. Set it to the address people reach this server at."
        );
    }
    let link = wenlan_types::team::invite_link(url.trim_end_matches('/'), &key);
    // Shown once, on the server's own output: whoever reads it first is
    // the owner, so it is not written anywhere else.
    println!(
        "\nWenlan team server: the owner's invite link (open it in your own Wenlan: Settings › Team › Join with an invite link):\n\n  {link}\n\nIt is shown only now. To make a new one, start the server once with {NEW_OWNER_LINK_ENV}=1.\n"
    );
    tracing::info!("[team] the owner's invite link was printed to the server's output");
}

struct MemberDataRouteBinding {
    template: &'static str,
    route: crate::member_view::MemberMethod<TeamState>,
}

fn member_data_routes() -> [MemberDataRouteBinding; 6] {
    use crate::member_view::{get, post, put};
    [
        MemberDataRouteBinding {
            template: "/team/v1/me",
            route: get(team_me),
        },
        MemberDataRouteBinding {
            template: "/team/v1/spaces/{space}/files",
            route: get(team_files),
        },
        MemberDataRouteBinding {
            template: "/team/v1/spaces/{space}/file",
            route: get(team_file),
        },
        MemberDataRouteBinding {
            template: "/team/v1/spaces/{space}/rules/proposals",
            route: get(team_rule_proposals),
        },
        MemberDataRouteBinding {
            template: "/team/v1/spaces/{space}/rules/proposals/{proposal}/decision",
            route: post(team_rule_decision),
        },
        MemberDataRouteBinding {
            template: "/team/v1/spaces/{space}/versions/{page}/{name}",
            route: put(team_put_version),
        },
    ]
}

#[cfg(test)]
pub(crate) fn member_data_route_catalog() -> impl Iterator<Item = (&'static str, &'static str)> {
    member_data_routes()
        .into_iter()
        .map(|binding| (binding.route.method, binding.template))
}

#[derive(Clone, Copy)]
enum AuthRouteGroup {
    Session,
    SignIn,
    SignInWithMember,
    Providers,
}

struct AuthRouteBinding {
    template: &'static str,
    group: AuthRouteGroup,
    route: crate::member_view::MemberMethod<TeamState>,
}

/// The coverage catalog is projected from the same declarations that build
/// the auth router, so a new data route cannot be registered without a
/// method/template entry.
#[cfg(test)]
pub(crate) fn auth_route_catalog() -> impl Iterator<Item = (&'static str, &'static str)> {
    auth_route_bindings()
        .into_iter()
        .map(|binding| (binding.route.method, binding.template))
}

fn auth_route_bindings() -> [AuthRouteBinding; 8] {
    use crate::member_view::{get, post};
    [
        AuthRouteBinding {
            template: "/auth/logout",
            group: AuthRouteGroup::Session,
            route: post(auth_logout),
        },
        AuthRouteBinding {
            template: "/auth/logout-all",
            group: AuthRouteGroup::Session,
            route: post(auth_logout_all),
        },
        AuthRouteBinding {
            template: "/auth/link/{provider}",
            group: AuthRouteGroup::SignInWithMember,
            route: post(auth::link),
        },
        AuthRouteBinding {
            template: "/auth/reauth/{provider}",
            group: AuthRouteGroup::SignInWithMember,
            route: post(auth::reauth),
        },
        AuthRouteBinding {
            template: "/auth/start/{provider}",
            group: AuthRouteGroup::SignIn,
            route: get(auth::start),
        },
        AuthRouteBinding {
            template: "/auth/callback/{provider}",
            group: AuthRouteGroup::SignIn,
            route: get(auth::callback),
        },
        AuthRouteBinding {
            template: "/auth/invite/{provider}",
            group: AuthRouteGroup::SignIn,
            route: post(auth::invite).body_limit(1024),
        },
        AuthRouteBinding {
            template: "/auth/providers",
            group: AuthRouteGroup::Providers,
            route: get(auth::providers),
        },
    ]
}

fn team_router(state: TeamState) -> axum::Router {
    use axum::routing::{any, get, post};
    let data = member_data_routes()
        .into_iter()
        .fold(axum::Router::new(), |router, binding| {
            binding.route.install(router, binding.template)
        });
    let data = crate::member_view::any(app_gate::handle).install(data, "/team/v1/app/{*call}");
    let data = crate::member_view::any(team_mcp).install(data, "/mcp");
    let data = crate::member_view::any(team_mcp_in).install(data, "/mcp/{*space}");
    let checked = data
        .merge(library::routes())
        .route("/team/v1/admin", any(team_admin))
        .route("/team/v1/admin/{*rest}", any(team_admin))
        .route("/team/v1/account/keys", get(device::keys))
        .route(
            "/team/v1/account/keys/{id}",
            axum::routing::delete(device::revoke),
        )
        .route("/team/v1/account/desktop-link", post(device::desktop_link))
        .route(
            "/team/v1/account/accounts/{provider}",
            axum::routing::delete(device::unlink),
        )
        .layer(middleware::from_fn(wenlan_mcp::serve::guard_initialization))
        .layer(middleware::from_fn(capped_body))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            require_member,
        ));
    // The method/template catalog and live auth router share these binding
    // declarations. Middleware groups retain their original boundaries.
    let mut auth_session = axum::Router::new();
    let mut auth_sign_in = axum::Router::new();
    let mut auth_sign_in_member = axum::Router::new();
    let mut auth_providers = axum::Router::new();
    for binding in auth_route_bindings() {
        let router = match binding.group {
            AuthRouteGroup::Session => &mut auth_session,
            AuthRouteGroup::SignIn => &mut auth_sign_in,
            AuthRouteGroup::SignInWithMember => &mut auth_sign_in_member,
            AuthRouteGroup::Providers => &mut auth_providers,
        };
        *router = binding
            .route
            .install(std::mem::take(router), binding.template);
    }
    let auth_session = auth_session
        .layer(middleware::from_fn(wenlan_mcp::serve::guard_initialization))
        .layer(middleware::from_fn(capped_body))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            require_member,
        ));
    let auth_sign_in_member = auth_sign_in_member.layer(middleware::from_fn_with_state(
        state.clone(),
        require_member,
    ));
    let sign_in = auth_sign_in
        .merge(auth_sign_in_member)
        .layer(middleware::from_fn_with_state(state.clone(), auth::guard))
        .layer(middleware::from_fn(auth::headers));
    // Which providers sign-in offers, asked before anyone has signed in:
    // `[]` when it is off, never a 404, so a page can tell "off" from "gone".
    let providers = auth_providers.layer(middleware::from_fn(auth::headers));
    // Connecting an AI tool with a short code works with sign-in off too:
    // a member with a key allows it. Asking and polling need nobody; typing
    // the code needs the member. Small bodies only.
    let device_member = axum::Router::new()
        .route("/auth/device/lookup", post(device::lookup))
        .route("/auth/device/approve", post(device::approve))
        .route("/auth/device/deny", post(device::deny))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            require_member,
        ));
    let device = axum::Router::new()
        .route("/auth/device", post(device::start))
        .route("/auth/device/token", post(device::token))
        .merge(device_member)
        .layer(DefaultBodyLimit::max(1024))
        .layer(middleware::from_fn(auth::headers));
    axum::Router::new()
        .route("/health", get(team_health))
        .merge(sign_in)
        .merge(providers)
        .merge(device)
        .route(wenlan_types::team::JOIN_PATH, get(team_join_page))
        .route("/app", get(crate::web_static::team_app))
        .route("/app/", get(crate::web_static::team_app))
        .route("/app/{*rest}", get(crate::web_static::team_app))
        .merge(crate::web_static::team_asset_routes())
        .merge(checked)
        .merge(auth_session)
        .layer(DefaultBodyLimit::max(remote::MAX_VERSION_BYTES))
        .with_state(state)
}

/// Reads a member's request body up to the size of the largest version,
/// whoever handles it next: MCP hands the raw request on, and nothing
/// after it would otherwise stop a body of any size.
async fn capped_body(req: Request, next: Next) -> Response {
    let (parts, body) = req.into_parts();
    match axum::body::to_bytes(body, remote::MAX_VERSION_BYTES).await {
        Ok(bytes) => {
            next.run(Request::from_parts(parts, Body::from(bytes)))
                .await
        }
        Err(_) => crate::member_view::MemberResponse::text(
            StatusCode::PAYLOAD_TOO_LARGE,
            "the request is too large",
        )
        .into_response(),
    }
}

async fn team_health() -> impl IntoResponse {
    Json(serde_json::json!({ "status": "ok", "server": "wenlan-team" }))
}

#[derive(Clone, Copy, Serialize)]
struct JoinPageStrings {
    lang: &'static str,
    heading: &'static str,
    unnamed_heading: &'static str,
    unnamed_team: &'static str,
    accept: &'static str,
    paste: &'static str,
    download_before: &'static str,
    download: &'static str,
    download_after: &'static str,
    connect: &'static str,
    space: &'static str,
    read_only: &'static str,
    tool_question: &'static str,
    claude_command: &'static str,
    codex_config: &'static str,
    cursor_config: &'static str,
    copy: &'static str,
    copied: &'static str,
    copy_failed: &'static str,
    private: &'static str,
    expired: &'static str,
    sign_in_google: &'static str,
    sign_in_github: &'static str,
    sign_in_off: &'static str,
}

const JOIN_PAGE_EN: JoinPageStrings = JoinPageStrings {
    lang: "en",
    heading: "Join {team} on Wenlan",
    unnamed_heading: "Join {team} on Wenlan",
    unnamed_team: "a team",
    accept: "Accept",
    paste: "Copy this page's address. In Wenlan, open Settings, then Team, choose Join with an invite link, and paste it.",
    download_before: "Don't have Wenlan yet?",
    download: "Download it",
    download_after: ", then come back to this link.",
    connect: "Don't want to install? Connect your AI tool",
    space: "Space",
    read_only: "Your AI tool can search this Space, but it cannot change pages.",
    tool_question: "Which AI tool do you use?",
    claude_command: "Run this command:",
    codex_config: "Add to ~/.codex/config.toml:",
    cursor_config: "Add to ~/.cursor/mcp.json:",
    copy: "Copy",
    copied: "Copied",
    copy_failed: "Couldn't copy. Select the text above and copy it yourself.",
    private: "Keep this private. It lets an AI tool act as you.",
    expired: "This link no longer works. Ask whoever invited you for a new one.",
    sign_in_google: "Sign in with Google",
    sign_in_github: "Sign in with GitHub",
    sign_in_off: "Sign-in isn't on for this team yet. Ask for a desktop invite link.",
};

const JOIN_PAGE_ZH_HANS: JoinPageStrings = JoinPageStrings {
    lang: "zh-Hans",
    heading: "加入 {team}",
    unnamed_heading: "加入{team}",
    unnamed_team: "团队",
    accept: "接受",
    paste:
        "复制这个页面的地址。在文澜中打开“设置”，然后打开“团队”，选择“用邀请链接加入团队”并粘贴。",
    download_before: "还没安装文澜？",
    download: "下载文澜",
    download_after: "，然后再打开这个链接。",
    connect: "不想安装？直接连接你的 AI 工具",
    space: "Space",
    read_only: "你的 AI 工具可以搜索这个 Space，但不能更改页面。",
    tool_question: "你用哪个 AI 工具？",
    claude_command: "运行这条命令：",
    codex_config: "添加到 ~/.codex/config.toml：",
    cursor_config: "添加到 ~/.cursor/mcp.json：",
    copy: "复制",
    copied: "已复制",
    copy_failed: "未能复制。请选中上面的文字并手动复制。",
    private: "请妥善保管。AI 工具可以用它以你的身份操作。",
    expired: "这个链接已经失效。请让邀请你的人重新发一个。",
    sign_in_google: "用 Google 登录",
    sign_in_github: "用 GitHub 登录",
    sign_in_off: "这个团队还没开放登录，请向邀请你的人要桌面版邀请链接。",
};

const JOIN_PAGE_ZH_HANT: JoinPageStrings = JoinPageStrings {
    lang: "zh-Hant",
    heading: "加入 {team}",
    unnamed_heading: "加入{team}",
    unnamed_team: "團隊",
    accept: "接受",
    paste: "複製這個頁面的位址。在文瀾中打開「設定」，再打開「團隊」，選擇「用邀請連結加入團隊」並貼上。",
    download_before: "還沒安裝文瀾？",
    download: "下載文瀾",
    download_after: "，然後再打開這個連結。",
    connect: "不想安裝？直接連接你的 AI 工具",
    space: "Space",
    read_only: "你的 AI 工具可以搜尋這個 Space，但不能更改頁面。",
    tool_question: "你用哪個 AI 工具？",
    claude_command: "執行這行指令：",
    codex_config: "加入 ~/.codex/config.toml：",
    cursor_config: "加入 ~/.cursor/mcp.json：",
    copy: "複製",
    copied: "已複製",
    copy_failed: "未能複製。請選取上面的文字並手動複製。",
    private: "請妥善保管。AI 工具可以用它以你的身分操作。",
    expired: "這個連結已經失效。請讓邀請你的人重新傳一個。",
    sign_in_google: "用 Google 登入",
    sign_in_github: "用 GitHub 登入",
    sign_in_off: "這個團隊還沒開放登入，請向邀請你的人要桌面版邀請連結。",
};

fn join_page_strings(headers: &HeaderMap) -> &'static JoinPageStrings {
    let languages = headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let mut preferred = None;
    let mut preferred_quality = -1.0_f32;
    for language in languages.split(',') {
        let mut parts = language.split(';');
        let tag = parts.next().unwrap_or_default().trim().to_ascii_lowercase();
        let quality = parts
            .find_map(|part| part.trim().strip_prefix("q="))
            .map(|quality| quality.parse::<f32>().unwrap_or(0.0))
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        if quality == 0.0 {
            continue;
        }
        let candidate = if matches!(tag.as_str(), "zh-hant" | "zh-tw" | "zh-hk" | "zh-mo")
            || tag.starts_with("zh-hant-")
        {
            Some(&JOIN_PAGE_ZH_HANT)
        } else if tag == "zh" || tag.starts_with("zh-") {
            Some(&JOIN_PAGE_ZH_HANS)
        } else if tag == "en" || tag.starts_with("en-") || tag == "*" {
            Some(&JOIN_PAGE_EN)
        } else {
            None
        };
        if candidate.is_some() && quality > preferred_quality {
            preferred = candidate;
            preferred_quality = quality;
        }
    }
    preferred.unwrap_or(&JOIN_PAGE_EN)
}

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn join_page_script_strings(strings: &JoinPageStrings) -> String {
    // JSON strings are valid JavaScript literals, but `<` must still be
    // escaped because the HTML parser, not JavaScript, recognizes `</script>`.
    serde_json::to_string(strings)
        .expect("join-page strings serialize")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

const JOIN_PAGE_TEMPLATE: &str = r#"<!doctype html>
<html lang="%%LANG%%">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>%%HEADING%%</title>
<style nonce="%%NONCE%%">
:root { color-scheme: light dark; }
* { box-sizing: border-box; }
body { margin:0; background:#f7f7f5; color:#202124; font:16px/1.55 system-ui,-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif; }
main { width:min(38rem,100%); margin:10vh auto; padding:0 20px 48px; }
h1 { margin:0 0 12px; font-size:clamp(1.7rem,7vw,2.3rem); line-height:1.15; letter-spacing:-.025em; }
p { margin:8px 0; }
a { color:#5146b8; }
button,select { font:inherit; }
button { border:0; border-radius:8px; cursor:pointer; }
#accept,#accept-github { margin:18px 8px 4px 0; padding:10px 22px; background:#5751c9; color:white; font-weight:600; }
#accept:disabled,#accept-github:disabled,#connect:disabled { opacity:.55; cursor:default; }
.more { margin-top:28px; color:#66676b; font-size:.9rem; }
#connect { margin-top:8px; padding:6px 10px; background:#e8e7e2; color:#202124; font-size:.9rem; }
[hidden] { display:none !important; }
#error { margin-top:18px; }
#setup { margin-top:24px; }
.chooser { display:flex; align-items:center; gap:10px; margin:12px 0; }
.chooser select { min-width:0; max-width:100%; padding:6px 8px; }
.readonly { color:#6a5a18; }
.tool-question { margin:20px 0 8px; font-weight:600; }
.tools { display:flex; max-width:100%; gap:8px; }
.tool { flex:1 1 0; min-width:0; padding:8px; border-radius:8px; overflow:hidden; background:#e8e7e2; color:#202124; font-size:.9rem; line-height:1.4; text-overflow:ellipsis; white-space:nowrap; }
.tool.is-selected { background:#5751c9; color:white; font-weight:600; }
.tool:focus-visible,.copy:focus-visible { outline:3px solid #5146b8; outline-offset:2px; }
.snippet { min-width:0; margin-top:16px; }
.snippet-head { display:flex; flex-wrap:wrap; align-items:center; justify-content:space-between; gap:8px 12px; }
.instruction { margin:0; color:#66676b; font-size:.88rem; }
.copy { padding:5px 10px; background:#e8e7e2; color:#202124; }
pre { max-width:100%; margin:0; padding:12px; overflow:auto; border-radius:8px; background:#ecece8; font:13px/1.45 ui-monospace,SFMono-Regular,Consolas,monospace; white-space:pre-wrap; overflow-wrap:anywhere; }
.copy-status { min-height:1.25em; margin:4px 0 0; color:#66676b; font-size:.82rem; }
.private { margin-top:20px; font-size:.9rem; font-weight:600; }
@media (prefers-color-scheme:dark) {
  body { background:#16171b; color:#ececf1; }
  a { color:#aaa5ff; }
  .instruction,.copy-status { color:#aaaab2; }
  .tool { background:#303137; color:#ececf1; }
  .copy,#connect { background:#303137; color:#ececf1; }
  .more { color:#aaaab2; }
  .tool.is-selected { background:#7770e7; color:white; }
  .tool:focus-visible,.copy:focus-visible { outline-color:#aaa5ff; }
  pre { background:#25262b; }
  .readonly { color:#e1c86b; }
}
@media (max-width:480px) {
  main { margin:7vh auto; padding-inline:16px; }
}
</style>
</head>
<body>
<main>
<h1>%%HEADING%%</h1>
<button id="accept" type="button">%%ACCEPT%%</button>
<button id="accept-github" type="button" hidden>%%ACCEPT%%</button>
<p id="error" hidden>%%EXPIRED%%</p>
<div class="more">
<p>%%PASTE%%</p>
<p>%%DOWNLOAD_BEFORE%% <a href="https://wenlan.app">%%DOWNLOAD%%</a>%%DOWNLOAD_AFTER%%</p>
<button id="connect" type="button">%%CONNECT%%</button>
</div>
<section id="setup" hidden>
  <label class="chooser" id="chooser" hidden><span>%%SPACE%%</span><select id="spaces"></select></label>
  <p class="tool-question" id="tool-question">%%TOOL_QUESTION%%</p>
  <div class="tools" role="group" aria-labelledby="tool-question">
    <button class="tool" id="tool-claude" type="button" data-tool="claude" aria-pressed="false">Claude Code</button>
    <button class="tool" id="tool-codex" type="button" data-tool="codex" aria-pressed="false">Codex</button>
    <button class="tool" id="tool-cursor" type="button" data-tool="cursor" aria-pressed="false">Cursor</button>
  </div>
  <section class="snippet" id="snippet" hidden>
    <div class="snippet-head">
      <p class="instruction" id="instruction"></p>
      <button class="copy" id="copy" type="button">%%COPY%%</button>
    </div>
    <pre tabindex="0"><code id="snippet-text"></code></pre>
    <p class="copy-status" id="copy-status" aria-live="polite"></p>
    <p class="readonly" id="readonly" hidden>%%READ_ONLY%%</p>
    <p class="private">%%PRIVATE%%</p>
  </section>
</section>
</main>
<script nonce="%%NONCE%%">
(() => {
  const text = %%SCRIPT_STRINGS%%;
  const connect = document.getElementById('connect');
  const accept = document.getElementById('accept');
  const acceptGithub = document.getElementById('accept-github');
  const providers = %%PROVIDERS%%;
  const error = document.getElementById('error');
  const setup = document.getElementById('setup');
  const chooser = document.getElementById('chooser');
  const spacesNode = document.getElementById('spaces');
  const readonlyNode = document.getElementById('readonly');
  const snippet = document.getElementById('snippet');
  const instruction = document.getElementById('instruction');
  const snippetText = document.getElementById('snippet-text');
  const copy = document.getElementById('copy');
  const copyStatus = document.getElementById('copy-status');
  const toolButtons = {
    claude: document.getElementById('tool-claude'),
    codex: document.getElementById('tool-codex'),
    cursor: document.getElementById('tool-cursor')
  };
  const instructions = {
    claude: text.claude_command,
    codex: text.codex_config,
    cursor: text.cursor_config
  };
  let selectedTool = null;
  let snippets = null;
  let readOnly = false;

  // An invite link (#inv_…) is read once and taken out of the address bar
  // and history at once; it is then sent in a request body, never a URL.
  let invite = null;
  if (window.location.hash.slice(1).startsWith('inv_')) {
    invite = window.location.hash.slice(1);
    window.history.replaceState(null, '', window.location.pathname + window.location.search);
    accept.textContent = text.sign_in_google;
    // Only the configured providers show. With none (sign-in off) the
    // invite cannot be used here, and the page says so instead.
    if (!providers.includes('google')) accept.hidden = true;
    if (providers.includes('github')) {
      acceptGithub.textContent = text.sign_in_github;
      acceptGithub.hidden = false;
    }
    connect.parentElement.hidden = true;
    if (!providers.length) {
      error.textContent = text.sign_in_off;
      error.hidden = false;
    }
  }

  const fail = () => {
    setup.hidden = true;
    error.hidden = false;
    connect.disabled = false;
    accept.disabled = false;
    acceptGithub.disabled = false;
  };

  // Start signing in with an invite: the token goes in a body, and the
  // answer is where to send the browser.
  const startInvite = async (provider) => {
    accept.disabled = true;
    acceptGithub.disabled = true;
    error.hidden = true;
    try {
      const response = await fetch('/auth/invite/' + provider, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ token: invite }),
        credentials: 'same-origin',
        cache: 'no-store',
        referrerPolicy: 'no-referrer'
      });
      if (!response.ok) throw new Error('invite refused');
      const started = await response.json();
      window.location.assign(started.url);
    } catch (_) {
      fail();
    }
  };
  acceptGithub.addEventListener('click', () => {
    if (invite) startInvite('github');
  });

  // Accept: open Wenlan here, in this browser. The key is checked first,
  // then kept for this address only, and the page moves to /app.
  accept.addEventListener('click', async () => {
    if (invite) {
      startInvite('google');
      return;
    }
    const key = window.location.hash.slice(1);
    if (!key) {
      fail();
      return;
    }
    accept.disabled = true;
    error.hidden = true;
    try {
      const response = await fetch('/team/v1/me', {
        method: 'GET',
        headers: { Authorization: 'Bearer ' + key },
        credentials: 'omit',
        cache: 'no-store',
        referrerPolicy: 'no-referrer'
      });
      if (!response.ok) throw new Error('join refused');
      window.localStorage.setItem('wenlan.team.key', key);
      window.location.assign('/app');
    } catch (_) {
      fail();
    }
  });

  const selectText = (node) => {
    const selection = window.getSelection();
    if (!selection) return;
    const range = document.createRange();
    range.selectNodeContents(node);
    selection.removeAllRanges();
    selection.addRange(range);
    node.parentElement.focus();
  };

  const renderTool = () => {
    Object.entries(toolButtons).forEach(([tool, button]) => {
      const selected = tool === selectedTool;
      button.setAttribute('aria-pressed', String(selected));
      button.classList.toggle('is-selected', selected);
    });
    if (!selectedTool || !snippets) {
      snippet.hidden = true;
      readonlyNode.hidden = true;
      return;
    }
    instruction.textContent = instructions[selectedTool];
    snippetText.textContent = snippets[selectedTool];
    copy.textContent = text.copy;
    copyStatus.textContent = '';
    readonlyNode.hidden = !readOnly;
    snippet.hidden = false;
  };

  Object.entries(toolButtons).forEach(([tool, button]) => {
    button.addEventListener('click', () => {
      selectedTool = tool;
      renderTool();
    });
  });

  copy.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(snippetText.textContent);
      copy.textContent = text.copied;
      copyStatus.textContent = '';
    } catch (_) {
      selectText(snippetText);
      copyStatus.textContent = text.copy_failed;
    }
  });

  connect.addEventListener('click', async () => {
    const key = window.location.hash.slice(1);
    if (!key) {
      fail();
      return;
    }
    connect.disabled = true;
    error.hidden = true;
    try {
      const response = await fetch('/team/v1/me', {
        method: 'GET',
        headers: { Authorization: 'Bearer ' + key },
        credentials: 'omit',
        cache: 'no-store',
        referrerPolicy: 'no-referrer'
      });
      if (!response.ok) throw new Error('join refused');
      const me = await response.json();
      // A team library lists its own Spaces apart (`library_spaces`); a
      // member of one has nothing in `spaces` and still has a Space.
      // An AI tool only reads a team library Space, whatever the grant.
      const library = (Array.isArray(me.library_spaces) ? me.library_spaces : [])
        .map((entry) => ({ space: entry.space, access: 'read' }));
      const spaces = (Array.isArray(me.spaces) ? me.spaces : [])
        .concat(library)
        .filter((entry, index, all) =>
          all.findIndex((other) => other.space === entry.space) === index);
      // A member of the whole team library connects to it even while it
      // lists no Space: the bare address opens the library for them.
      if (spaces.length === 0 && me.library_access) {
        spaces.push({ space: '', access: 'read' });
      }
      if (spaces.length === 0) throw new Error('no Space');

      spacesNode.replaceChildren();
      spaces.forEach((entry, index) => {
        const option = document.createElement('option');
        option.value = String(index);
        option.textContent = entry.space;
        spacesNode.append(option);
      });
      chooser.hidden = spaces.length === 1;

      const update = () => {
        const entry = spaces[Number(spacesNode.value || 0)];
        const address = spaces.length === 1
          ? window.location.origin + '/mcp'
          : window.location.origin + '/mcp/' + encodeURIComponent(entry.space);
        readOnly = entry.access === 'read';
        snippets = {
          claude: 'claude mcp add --transport http wenlan-team ' + address
            + ' --header "Authorization: Bearer ' + key + '"',
          codex: '[mcp_servers.wenlan-team]\nurl = "' + address
            + '"\nhttp_headers = { Authorization = "Bearer ' + key + '" }',
          cursor: JSON.stringify({
            mcpServers: { 'wenlan-team': { url: address, headers: { Authorization: 'Bearer ' + key } } }
          })
        };
        renderTool();
      };
      spacesNode.addEventListener('change', update, { once: false });
      update();
      setup.hidden = false;
      connect.hidden = true;
    } catch (_) {
      fail();
    }
  });
})();
</script>
</body>
</html>
"#;

fn render_join_page(
    name: Option<&str>,
    strings: &JoinPageStrings,
    nonce: &str,
    providers: &[String],
) -> String {
    let (heading, name) = match name {
        Some(name) => (strings.heading, name),
        None => (strings.unnamed_heading, strings.unnamed_team),
    };
    let heading = html_escape(&heading.replace("{team}", name));
    let mut page = JOIN_PAGE_TEMPLATE.to_string();
    let escaped = [
        ("%%LANG%%", html_escape(strings.lang)),
        ("%%HEADING%%", heading),
        ("%%NONCE%%", html_escape(nonce)),
        ("%%ACCEPT%%", html_escape(strings.accept)),
        ("%%PASTE%%", html_escape(strings.paste)),
        ("%%DOWNLOAD_BEFORE%%", html_escape(strings.download_before)),
        ("%%DOWNLOAD%%", html_escape(strings.download)),
        ("%%DOWNLOAD_AFTER%%", html_escape(strings.download_after)),
        ("%%CONNECT%%", html_escape(strings.connect)),
        ("%%SPACE%%", html_escape(strings.space)),
        ("%%READ_ONLY%%", html_escape(strings.read_only)),
        ("%%TOOL_QUESTION%%", html_escape(strings.tool_question)),
        ("%%COPY%%", html_escape(strings.copy)),
        ("%%PRIVATE%%", html_escape(strings.private)),
        ("%%EXPIRED%%", html_escape(strings.expired)),
    ];
    for (marker, value) in escaped {
        page = page.replace(marker, &value);
    }
    let providers = serde_json::to_string(providers)
        .expect("provider names serialize")
        .replace('<', "\\u003c");
    page.replace("%%PROVIDERS%%", &providers)
        .replace("%%SCRIPT_STRINGS%%", &join_page_script_strings(strings))
}

/// GET /join — where an invite link opens in a browser. The key after `#`
/// never reaches the server. The browser can use it only to read `/team/v1/me`
/// and build the member's AI-tool configuration locally.
async fn team_join_page(State(state): State<TeamState>, headers: HeaderMap) -> Response {
    let name = team::read_team(&state.team_path)
        .ok()
        .and_then(|file| file.name);
    let strings = join_page_strings(&headers);
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let providers = auth::offered(&state).await;
    let page = render_join_page(name.as_deref(), strings, &nonce, &providers);
    let csp = format!(
        "default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    );
    let mut response = page.into_response();
    let response_headers = response.headers_mut();
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response_headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response_headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_str(&csp).expect("join-page CSP is a valid header"),
    );
    response
}

#[path = "team_app_gate.rs"]
mod app_gate;
#[path = "team_library_routes.rs"]
mod library;
#[path = "team_rules_routes.rs"]
mod rules;
#[path = "team_skills_routes.rs"]
pub(crate) mod skills;

pub(crate) fn is_member_app_call(method: &Method, route: &str) -> bool {
    app_gate::CALLS
        .iter()
        .any(|call| call.method == method.as_str() && call.path == route)
}

pub(crate) fn member_app_calls() -> impl Iterator<Item = (&'static str, &'static str)> {
    app_gate::CALLS.iter().map(|call| (call.method, call.path))
}

#[path = "team_auth.rs"]
pub(crate) mod auth;

#[path = "team_device.rs"]
mod device;

/// Origins of web AI apps whose connectors may call `/mcp` from a browser.
const ALLOWED_ORIGINS: &[&str] = &["https://claude.ai", "https://chatgpt.com"];

/// Where a member offers a change to the team's Rules.
const RULES_OFFERS: &str = "/team/v1/library/rules/offers";

/// Said to a key that may not offer a change to the team's Rules (an AI
/// tool's own key): the cause and the person's next step.
pub(crate) const RULES_OFFER_NEEDS_THE_PERSON: &str = "An AI tool's own key cannot offer a change to the team's rules. Offer it yourself, in your terminal: wenlan team rules offer --space NAME FILE";

/// Every request but `/health`: the credential first (401), then a browser
/// origin (403). The member is handed to the handler.
///
/// With an `Authorization` header the request is a key's, and a bad key is
/// 401 whatever cookie comes with it. Only without one is the session
/// cookie read.
async fn require_member(State(state): State<TeamState>, mut req: Request, next: Next) -> Response {
    if let Some(cloud) = state.cloud.clone() {
        return require_pass(state, &cloud, req, next).await;
    }
    if !req.headers().contains_key(header::AUTHORIZATION)
        && crate::team_session::has_cookie(req.headers())
    {
        return require_session(state, req, next).await;
    }
    let key = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let path = state.team_path.clone();
    let member = tokio::task::spawn_blocking(move || team::authenticate(&path, &key)).await;
    let (member, credential) = match member {
        Ok(Ok(Some(found))) => (found.member, found.credential),
        Ok(Ok(None)) => {
            return crate::member_view::MemberResponse::text(
                StatusCode::UNAUTHORIZED,
                "member key required",
            )
            .into_response()
        }
        Ok(Err(error)) => {
            tracing::warn!("[team] member list cannot be read: {error}");
            return crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE)
                .into_response();
        }
        Err(_) => {
            return crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE)
                .into_response()
        }
    };
    if !credential_may_reach(credential.kind(), req.uri().path()) {
        // An offered change to the team's rules says who may send it and how.
        let why = if req.uri().path().starts_with(RULES_OFFERS) {
            RULES_OFFER_NEEDS_THE_PERSON
        } else {
            "this key does not open that"
        };
        return crate::member_view::MemberResponse::text(StatusCode::FORBIDDEN, why)
            .into_response();
    }
    if route_class(req.uri().path()) == RouteClass::Library
        && !matches!(*req.method(), Method::GET | Method::HEAD)
        && !member_key_may_write(credential.kind(), req.method(), req.uri().path())
    {
        return (
            StatusCode::FORBIDDEN,
            "team publication requires a person session",
        )
            .into_response();
    }
    if let Some(origin) = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    {
        // Wenlan on the web, served by this server, is the only page that
        // may call the app gate; the AI apps' connectors may call the rest.
        let on_gate = req.uri().path() == app_gate::PREFIX
            || req
                .uri()
                .path()
                .starts_with(&format!("{}/", app_gate::PREFIX))
            || matches!(
                route_class(req.uri().path()),
                RouteClass::AuthLink
                    | RouteClass::AuthReauth
                    | RouteClass::AuthDevice
                    | RouteClass::Account
            );
        let allowed = if on_gate {
            own_origin(&state).await.as_deref() == Some(origin)
                || same_site_as_host(origin, req.headers())
        } else {
            ALLOWED_ORIGINS.contains(&origin)
        };
        if !allowed {
            return crate::member_view::MemberResponse::text(
                StatusCode::FORBIDDEN,
                "origin not allowed",
            )
            .into_response();
        }
    }
    req.extensions_mut().insert(member);
    req.extensions_mut().insert(credential);
    next.run(req).await
}

/// A person's Wenlan in the personal cloud: the only way in is a pass the
/// entrance signed for this account; no key or cookie is taken. The pass
/// names the owner, the one person this Wenlan is for.
async fn require_pass(state: TeamState, cloud: &CloudTenant, req: Request, next: Next) -> Response {
    let refused = |status: StatusCode, text: &'static str| {
        let mut response = crate::member_view::MemberResponse::text(status, text).into_response();
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    };
    let passed = req
        .headers()
        .get(crate::cloud_pass::PASS_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(|pass| cloud.key.verify(pass));
    if passed.as_ref() != Some(&cloud.account) {
        return refused(StatusCode::UNAUTHORIZED, "sign in again");
    }
    let path = state.team_path.clone();
    let owner = tokio::task::spawn_blocking(move || {
        team::read_team(&path).map(|file| {
            file.members.into_iter().find(|member| {
                member.role == wenlan_types::team::TeamRole::Owner && member.is_active()
            })
        })
    })
    .await;
    let member = match owner {
        Ok(Ok(Some(member))) => member,
        Ok(Ok(None)) => return refused(StatusCode::SERVICE_UNAVAILABLE, "not ready"),
        _ => {
            return crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE)
                .into_response()
        }
    };
    admit_browser(&state, member, req, next).await
}

/// A browser's request, by its session cookie. Every answer, refusals
/// included, is `Cache-Control: no-store`.
async fn require_session(state: TeamState, req: Request, next: Next) -> Response {
    let no_store = |mut response: Response| {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    };
    let Some(token) = crate::team_session::cookie_token(req.headers()) else {
        return no_store(
            crate::member_view::MemberResponse::text(StatusCode::UNAUTHORIZED, "sign in again")
                .into_response(),
        );
    };
    let Some(member_id) = state.sessions.lookup(&token) else {
        return no_store(
            crate::member_view::MemberResponse::text(StatusCode::UNAUTHORIZED, "sign in again")
                .into_response(),
        );
    };
    // Every request rereads the team's file, so a removed member's session
    // stops at once even where nothing told this process.
    let path = state.team_path.clone();
    let lookup = {
        let id = member_id.clone();
        tokio::task::spawn_blocking(move || team::member_by_id(&path, &id)).await
    };
    let member = match lookup {
        Ok(Ok(Some(member))) if member.is_active() => member,
        Ok(Ok(_)) => {
            state.sessions.delete_member(&member_id);
            return no_store(
                crate::member_view::MemberResponse::text(StatusCode::UNAUTHORIZED, "sign in again")
                    .into_response(),
            );
        }
        Ok(Err(error)) => {
            tracing::warn!("[team] member list cannot be read: {error}");
            return no_store(
                crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE)
                    .into_response(),
            );
        }
        Err(_) => {
            return no_store(
                crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE)
                    .into_response(),
            )
        }
    };
    admit_browser(&state, member, req, next).await
}

/// The checks every browser request makes once its member is known (by a
/// session cookie, or by the personal cloud entrance's pass): what a
/// browser may reach, and a change only from this server's own page.
async fn admit_browser(
    state: &TeamState,
    member: team::Member,
    mut req: Request,
    next: Next,
) -> Response {
    let no_store = |mut response: Response| {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    };
    let credential = team::Credential::BrowserSession;
    if !credential_may_reach(credential.kind(), req.uri().path()) {
        return no_store(
            crate::member_view::MemberResponse::text(
                StatusCode::FORBIDDEN,
                "this sign-in does not open that",
            )
            .into_response(),
        );
    }
    // A cookie goes with whatever page asks, so a change must come from
    // this server's own page: its exact origin, never a Host-based guess.
    let safe_method = matches!(*req.method(), Method::GET | Method::HEAD);
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .map(|value| value.to_str().ok());
    let own = if origin.is_some() || !safe_method {
        own_origin(state).await
    } else {
        None
    };
    let origin_ok = match origin {
        None => safe_method,
        Some(Some(origin)) => own.as_deref() == Some(origin),
        Some(None) => false,
    };
    if !origin_ok {
        return no_store(
            crate::member_view::MemberResponse::text(StatusCode::FORBIDDEN, "origin not allowed")
                .into_response(),
        );
    }
    req.extensions_mut().insert(member);
    req.extensions_mut().insert(credential);
    no_store(next.run(req).await)
}

/// `POST /auth/logout`: ends this browser's session and clears its cookie.
async fn auth_logout(
    State(state): State<TeamState>,
    req: Request,
) -> crate::member_view::MemberResponse {
    if let Some(token) = crate::team_session::cookie_token(req.headers()) {
        state.sessions.delete(&token);
    }
    crate::member_view::team::logged_out(&crate::team_session::clear_cookie())
}

/// `POST /auth/logout-all`: ends every browser session of the member who
/// calls, this one included, and clears this browser's cookie. Their AI tool
/// keys are not touched. A cookie route, so [`require_session`] has already
/// held it to this server's exact origin.
async fn auth_logout_all(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
) -> crate::member_view::MemberResponse {
    state.sessions.delete_member(&member.id);
    crate::member_view::team::logged_out(&crate::team_session::clear_cookie())
}

/// The kinds of path the team listener serves behind a credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RouteClass {
    /// `/mcp` and `/mcp/<space>`: AI tools.
    Mcp,
    Library,
    /// A Write member decides on proposals for the team Rules page.
    RulesReview,
    /// `/team/v1/me`.
    Me,
    /// `/team/v1/app/*`: the web app's gate.
    App,
    /// `/auth/logout` and `/auth/logout-all`: end a browser session (or all
    /// of a member's), so only a browser has one.
    Logout,
    /// `/auth/start/*`, `/auth/callback/*`, `/auth/invite/*` and
    /// `/auth/providers`: sign-in, before anyone has a credential. They are
    /// not behind [`require_member`]; the row is here so every `/auth` path
    /// is in this table.
    AuthPublic,
    /// `/auth/link/*`: start linking a provider account to the caller.
    AuthLink,
    /// `/auth/reauth/*`: a browser session signs in again.
    AuthReauth,
    /// `/auth/device/lookup|approve|deny`: a member types an AI tool's short
    /// code. (`/auth/device` and `/auth/device/token`, which need nobody,
    /// are [`RouteClass::AuthPublic`].)
    AuthDevice,
    /// `/team/v1/account/*`: the caller's own AI tools, desktop link and
    /// linked Google or GitHub accounts.
    Account,
    /// Everything else: sync, owner admin.
    Other,
}

fn route_class(path: &str) -> RouteClass {
    let under = |prefix: &str| path == prefix || path.starts_with(&format!("{prefix}/"));
    if under("/mcp") {
        RouteClass::Mcp
    } else if under(library::PREFIX) {
        RouteClass::Library
    } else if path
        .strip_prefix("/team/v1/spaces/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(_, rest)| rest == "rules/proposals" || rest.starts_with("rules/proposals/"))
    {
        RouteClass::RulesReview
    } else if path == "/team/v1/me" {
        RouteClass::Me
    } else if under(app_gate::PREFIX) {
        RouteClass::App
    } else if path == "/auth/logout" || path == "/auth/logout-all" {
        RouteClass::Logout
    } else if under("/auth/start")
        || under("/auth/callback")
        || under("/auth/invite")
        || path == "/auth/providers"
        || path == "/auth/device"
        || path == "/auth/device/token"
    {
        RouteClass::AuthPublic
    } else if under("/auth/device") {
        RouteClass::AuthDevice
    } else if under("/team/v1/account") {
        RouteClass::Account
    } else if under("/auth/link") {
        RouteClass::AuthLink
    } else if under("/auth/reauth") {
        RouteClass::AuthReauth
    } else {
        RouteClass::Other
    }
}

/// The one table of which credential reaches which kind of path, checked in
/// [`require_member`] before any handler. Not Cedar's job: Cedar only says
/// which Spaces a member may read or write. A later credential kind adds a
/// column here. Columns: legacy key, tool key, browser session. (Owner
/// admin by browser session is a later change.)
const ROUTE_TABLE: &[(RouteClass, [bool; 3])] = &[
    (RouteClass::Mcp, [true, true, false]),
    (RouteClass::Library, [true, false, true]),
    (RouteClass::RulesReview, [false, false, true]),
    (RouteClass::Me, [true, false, true]),
    (RouteClass::App, [true, false, true]),
    (RouteClass::Logout, [false, false, true]),
    (RouteClass::AuthPublic, [true, true, true]),
    (RouteClass::AuthLink, [true, false, true]),
    (RouteClass::AuthReauth, [false, false, true]),
    (RouteClass::AuthDevice, [true, false, true]),
    (RouteClass::Account, [true, false, true]),
    (RouteClass::Other, [true, false, false]),
];

/// The library writes a member's own key may make: offering a change to
/// the team's Rules or to a skill the owner shares, taking back their own
/// offer, and, for the owner or an admin, deciding an offered rule change or
/// locking and unlocking a rule (the handler asks the permission rules, and
/// their own computer checked the person before it sent the key). An offer
/// changes nothing until the owner or an admin accepts it. Tool keys never
/// reach the library ([`ROUTE_TABLE`]); every other library write needs a
/// person session.
fn member_key_may_write(kind: team::CredentialKind, method: &Method, path: &str) -> bool {
    const OFFERS: [&str; 2] = [
        "/team/v1/library/rules/offers",
        "/team/v1/library/skills/offers",
    ];
    const REVIEW: &str = "/team/v1/library/rules/review";
    if kind != team::CredentialKind::LegacyKey || *method != Method::POST {
        return false;
    }
    let one_id = |rest: Option<&str>, suffix: &str| {
        rest.and_then(|rest| rest.strip_prefix('/'))
            .and_then(|rest| rest.strip_suffix(suffix))
            .is_some_and(|id| !id.is_empty() && !id.contains('/'))
    };
    // Locking and unlocking: the handler asks the permission rules too.
    if path == "/team/v1/library/rules/locks" || path == "/team/v1/library/rules/unlock" {
        return true;
    }
    OFFERS
        .iter()
        .any(|offers| path == *offers || one_id(path.strip_prefix(offers), "/withdraw"))
        || one_id(path.strip_prefix(REVIEW), "/decision")
}

fn credential_may_reach(kind: team::CredentialKind, path: &str) -> bool {
    let column = match kind {
        team::CredentialKind::LegacyKey => 0,
        team::CredentialKind::ToolKey => 1,
        team::CredentialKind::BrowserSession => 2,
    };
    let class = route_class(path);
    ROUTE_TABLE
        .iter()
        .find(|(row, _)| *row == class)
        .is_some_and(|(_, allowed)| allowed[column])
}

/// This server's own web origin (`https://team.example.com`), from the
/// address people reach it at: `WENLAN_TEAM_URL`, else the team's saved
/// address. None when neither is set.
async fn own_origin(state: &TeamState) -> Option<String> {
    let path = state.team_path.clone();
    let url = match env_value(TEAM_URL_ENV) {
        Some(url) => Some(url),
        None => tokio::task::spawn_blocking(move || team::read_team(&path).ok()?.url)
            .await
            .ok()
            .flatten(),
    }?;
    let origin = url::Url::parse(url.trim()).ok()?.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

/// Whether `origin` is the very address this request was sent to (its
/// `Host`): the page was served by this server, whatever name or address
/// the member reached it at (a LAN address, or a name the team has not
/// saved as its address). Another site's page always carries its own
/// origin against this server's Host, so it never matches.
fn same_site_as_host(origin: &str, headers: &HeaderMap) -> bool {
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|host| !host.is_empty())
    else {
        return false;
    };
    ["http://", "https://"]
        .iter()
        .filter_map(|scheme| origin.strip_prefix(scheme))
        .any(|authority| authority.eq_ignore_ascii_case(host))
}

async fn team_me(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
) -> crate::member_view::MemberResponse {
    let settings = state.settings_path.clone();
    let team_path = state.team_path.clone();
    let library = state.library.as_ref().map(|host| host.library.clone());
    let member_id = member.id.clone();
    let read = tokio::task::spawn_blocking(move || {
        let hosted = team::hosted_spaces(&settings)?;
        let file = team::read_team(&team_path)?;
        // Computers sync only hosted Spaces, so team-only library groups
        // are listed apart: a member granted one is not told nothing is
        // open to them.
        let (library_spaces, library_write_grant) =
            match library.map(|library| library.reader(&member_id, None)) {
                None => (Vec::new(), Some(false)),
                Some(Ok(reader)) => (reader.team_only_spaces(), Some(reader.has_write_grant())),
                Some(Err(error)) => {
                    tracing::warn!(%error, "[team] the team library cannot be read for /me");
                    (Vec::new(), None)
                }
            };
        Ok::<_, wenlan_core::error::WenlanError>((
            hosted,
            file,
            library_spaces,
            library_write_grant,
        ))
    })
    .await;
    match read {
        Ok(Ok((hosted, file, library_spaces, library_write_grant))) => {
            let mut me = wenlan_types::team::TeamMe {
                app_read_only: Some(state.library.is_some()),
                signed_in_with: Some(match credential {
                    team::Credential::BrowserSession => {
                        wenlan_types::team::TeamSignedInWith::Browser
                    }
                    _ => wenlan_types::team::TeamSignedInWith::Key,
                }),
                ..member.me(&hosted)
            };
            if state.library.is_some() {
                // Legacy sync only follows migrated hosted Spaces.
                me.spaces.retain(|space| space.id.is_some());
                me.library_spaces = library_spaces;
                me.library_access = member.library_access();
            }
            me.has_write_grant = library_write_grant.map(|library_write| {
                library_write
                    || member.library_access() == Some(TeamAccess::Write)
                    || me
                        .spaces
                        .iter()
                        .any(|space| space.access == TeamAccess::Write)
            });
            crate::member_view::team::me(me, team::people_sharing_with(&file, &member, &hosted))
        }
        _ => crate::member_view::MemberResponse::text(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the Spaces cannot be read",
        ),
    }
}

/// `/team/v1/admin…` — the team's owner manages it from their own
/// computer: the same calls as this Wenlan's own `/api/team…`, made here
/// over loopback for them. Anyone else is refused (403).
async fn team_admin(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    req: Request,
) -> Response {
    if !crate::team_policy::allowed(&member, crate::team_policy::Action::Manage, None, false) {
        return (StatusCode::FORBIDDEN, "only the team's owner").into_response();
    }
    let method = req.method().clone();
    let rest = req
        .uri()
        .path()
        .strip_prefix("/team/v1/admin")
        .unwrap_or("")
        .to_string();
    let query = req
        .uri()
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    // Only plain segments: no `.`, `\`, `%` or anything else a URL parser
    // further on could read as another path on the daemon's own API.
    let plain = rest
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-'));
    // Handled here, not passed on: the team's own file is this server's.
    if plain && method.as_str() == "POST" {
        match rest.split('/').collect::<Vec<_>>().as_slice() {
            ["", "members", id, "compromised"] => {
                let given = Query::<NewKeyQuery>::try_from_uri(req.uri())
                    .ok()
                    .and_then(|Query(query)| query.url)
                    .filter(|url| !url.trim().is_empty());
                return reset_compromised(&state, id, given).await;
            }
            ["", "members", id, "invite"] => return reissue_invite(&state, id).await,
            ["", "members", id, "approve"] => return approve_pending(&state, id).await,
            ["", "invites"] => return create_invite(&state, req).await,
            _ => {}
        }
    }
    // A member's AI tools, and the team's people, from this server's own
    // file too. This Wenlan's own `/api/team/members…` answer only the
    // person at this computer, and the owner's call from their computer is
    // not that person: their own Wenlan checked them before sending it.
    if plain {
        match (
            method.as_str(),
            rest.split('/').collect::<Vec<_>>().as_slice(),
        ) {
            ("GET", ["", "members", id, "keys"]) => {
                return member_tool_keys(&state.team_path, id).await
            }
            ("DELETE", ["", "members", id, "keys", key]) => {
                return revoke_member_tool_key(&state.team_path, &state.mcp, id, key).await
            }
            ("POST", ["", "members"]) => return add_member_here(&state, req).await,
            ("PUT", ["", "members", id]) => return update_member_here(&state, id, req).await,
            ("DELETE", ["", "members", id]) => return remove_member_here(&state, id).await,
            ("POST", ["", "members", id, "key"]) => return new_key_here(&state, id, req).await,
            ("PUT", ["", "members", id, "admin"]) => return set_admin_here(&state, id, req).await,
            _ => {}
        }
    }
    let allowed = plain
        && matches!(
            (
                method.as_str(),
                rest.split('/').collect::<Vec<_>>().as_slice(),
            ),
            ("GET" | "PUT", [""]) | ("POST", ["", "spaces"])
        );
    if !allowed {
        return (StatusCode::NOT_FOUND, NO_SUCH_TEAM_CALL).into_response();
    }
    let body = match axum::body::to_bytes(req.into_body(), remote::MAX_VERSION_BYTES).await {
        Ok(body) => body,
        Err(_) => return (StatusCode::BAD_REQUEST, "the request is too large").into_response(),
    };
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
    {
        Ok(client) => client,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    // A Space the owner makes from their computer is made here first: the
    // server has nobody at it to make one.
    if rest == "/spaces" {
        if let Ok(host) = serde_json::from_slice::<TeamHostSpaceRequest>(&body) {
            if host.everyone.is_none() && host.rename_to.is_none() {
                let made = client
                    .post(format!("{}/api/spaces", state.daemon_url))
                    .json(&serde_json::json!({ "name": host.space.trim() }))
                    .send()
                    .await;
                if let Err(error) = made {
                    tracing::warn!("[team] the owner's Space was not made: {error}");
                }
            }
        }
    }
    let method = match reqwest::Method::from_bytes(method.as_str().as_bytes()) {
        Ok(method) => method,
        Err(_) => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
    };
    let mut call = client.request(
        method,
        format!("{}/api/team{rest}{query}", state.daemon_url),
    );
    if !body.is_empty() {
        call = call
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.to_vec());
    }
    match call.send().await {
        Ok(answer) => {
            let status = StatusCode::from_u16(answer.status().as_u16())
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            let bytes = answer.bytes().await.unwrap_or_default();
            (
                status,
                [(header::CONTENT_TYPE, "application/json")],
                Body::from(bytes),
            )
                .into_response()
        }
        Err(_) => (StatusCode::BAD_GATEWAY, "the team server did not answer").into_response(),
    }
}

/// `POST /team/v1/admin/members/{id}/compromised`: the member's account was
/// stolen. Every tool key and linked account goes, and a new key is made
/// the way a new key is for a lost one; the answer carries it this once.
async fn reset_compromised(state: &TeamState, id: &str, given: Option<String>) -> Response {
    let path = state.team_path.clone();
    let id = id.to_string();
    let url = match given {
        Some(url) => Some(url),
        None => match saved_link_address(state).await {
            Ok(url) => url,
            Err(refused) => return refused,
        },
    };
    // The credentials end whatever the address: a link that cannot be made
    // is left out, and the key is shown on its own.
    let url = usable_link(url);
    match tokio::task::spawn_blocking(move || team::reset_compromised(&path, &id)).await {
        Ok(Ok((member, key))) => {
            state.sessions.delete_member(&member.id);
            drop_member_mcp(&state.mcp, &member.id);
            key_answer(member, key, url.as_deref())
        }
        Ok(Err(wenlan_core::error::WenlanError::NotFound(what))) => {
            (StatusCode::NOT_FOUND, what).into_response()
        }
        Ok(Err(wenlan_core::error::WenlanError::Validation(what))) => {
            (StatusCode::BAD_REQUEST, what).into_response()
        }
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// The JSON body of an owner's management call, or the refusal to send.
async fn json_body<T: serde::de::DeserializeOwned>(req: Request) -> Result<T, Response> {
    let Ok(body) = axum::body::to_bytes(req.into_body(), 64 * 1024).await else {
        return Err((StatusCode::BAD_REQUEST, "the request is too large").into_response());
    };
    serde_json::from_slice(&body)
        .map_err(|_| (StatusCode::BAD_REQUEST, "not a team request").into_response())
}

/// The address put in a new member's link when the owner gives none:
/// `WENLAN_TEAM_URL`, else the team's saved one.
async fn saved_link_address(state: &TeamState) -> Result<Option<String>, Response> {
    if let Some(url) = env_value(TEAM_URL_ENV) {
        return Ok(Some(url));
    }
    let path = state.team_path.clone();
    match tokio::task::spawn_blocking(move || team::read_team(&path)).await {
        Ok(Ok(file)) => Ok(file.url),
        _ => Err(StatusCode::SERVICE_UNAVAILABLE.into_response()),
    }
}

/// A member and their new key, with the link put together from `url`.
fn key_answer(member: Member, key: String, url: Option<&str>) -> Response {
    match member_key(member, key, url) {
        Ok(answer) => {
            let mut response = Json(answer).into_response();
            // A key is shown once and must never be cached.
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        Err(error) => error.into_response(),
    }
}

/// `POST /team/v1/admin/members`: the owner adds a member from their own
/// computer; their key is in this answer only.
async fn add_member_here(state: &TeamState, req: Request) -> Response {
    let request: TeamAddMemberRequest = match json_body(req).await {
        Ok(request) => request,
        Err(refused) => return refused,
    };
    let url = match request.url.as_deref().map(str::trim) {
        Some(url) if !url.is_empty() => Some(url.to_string()),
        _ => match saved_link_address(state).await {
            Ok(url) => url,
            Err(refused) => return refused,
        },
    };
    if let Err(error) = check_link(url.as_deref()) {
        return error.into_response();
    }
    let path = state.team_path.clone();
    let made = tokio::task::spawn_blocking(move || {
        team::invite_with_key(&path, &request.name, &request.spaces)
    })
    .await;
    match made {
        Ok(Ok((member, key))) => key_answer(member, key, url.as_deref()),
        Ok(Err(error)) => invite_failure(error),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// `PUT /team/v1/admin/members/{id}`: renames a member or changes their
/// Spaces.
async fn update_member_here(state: &TeamState, id: &str, req: Request) -> Response {
    let request: TeamUpdateMemberRequest = match json_body(req).await {
        Ok(request) => request,
        Err(refused) => return refused,
    };
    let path = state.team_path.clone();
    let id = id.to_string();
    let changed = tokio::task::spawn_blocking(move || {
        team::update_member(
            &path,
            &id,
            request.name.as_deref(),
            request.spaces.as_deref(),
            request.only_these,
        )
    })
    .await;
    match changed {
        Ok(Ok(member)) => Json(member.to_wire()).into_response(),
        Ok(Err(error)) => invite_failure(error),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// `DELETE /team/v1/admin/members/{id}`: removes a member. Their key,
/// AI tools and browsers stop working at once.
async fn remove_member_here(state: &TeamState, id: &str) -> Response {
    let path = state.team_path.clone();
    let id = id.to_string();
    match tokio::task::spawn_blocking(move || team::remove_member(&path, &id)).await {
        Ok(Ok(member)) => {
            state.sessions.delete_member(&member.id);
            drop_member_mcp(&state.mcp, &member.id);
            Json(member.to_wire()).into_response()
        }
        Ok(Err(error)) => invite_failure(error),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// `POST /team/v1/admin/members/{id}/key?url=`: a new key for a member;
/// the old one stops working. The key is in this answer only.
async fn new_key_here(state: &TeamState, id: &str, req: Request) -> Response {
    let given = Query::<NewKeyQuery>::try_from_uri(req.uri())
        .ok()
        .and_then(|Query(query)| query.url)
        .filter(|url| !url.trim().is_empty());
    let url = match given {
        Some(url) => Some(url),
        None => match saved_link_address(state).await {
            Ok(url) => url,
            Err(refused) => return refused,
        },
    };
    if let Err(error) = check_link(url.as_deref()) {
        return error.into_response();
    }
    let path = state.team_path.clone();
    let id = id.to_string();
    match tokio::task::spawn_blocking(move || team::new_member_key(&path, &id)).await {
        Ok(Ok((member, key))) => key_answer(member, key, url.as_deref()),
        Ok(Err(error)) => invite_failure(error),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// `PUT /team/v1/admin/members/{id}/admin` `{admin}`: the owner makes a
/// member an admin of the team, or an ordinary member again, from their
/// own computer, after their own Wenlan checked it is them. Only the owner
/// reaches it ([`team_admin`]); an admin cannot make anyone an admin.
async fn set_admin_here(state: &TeamState, id: &str, req: Request) -> Response {
    let request: TeamAdminRequest = match json_body(req).await {
        Ok(request) => request,
        Err(refused) => return refused,
    };
    let path = state.team_path.clone();
    let id = id.to_string();
    match tokio::task::spawn_blocking(move || team::set_admin(&path, &id, request.admin)).await {
        Ok(Ok(member)) => {
            // Their AI tools' sessions start again with the new role.
            drop_member_mcp(&state.mcp, &member.id);
            Json(member.to_wire()).into_response()
        }
        Ok(Err(error)) => invite_failure(error),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// A member's AI tools (their live tool keys), for the owner.
async fn member_tool_keys(team_path: &std::path::Path, id: &str) -> Response {
    let path = team_path.to_path_buf();
    let id = id.to_string();
    match tokio::task::spawn_blocking(move || team::member_by_id(&path, &id)).await {
        Ok(Ok(Some(member))) => Json(member.tool_keys()).into_response(),
        Ok(Ok(None)) => (StatusCode::NOT_FOUND, "no such member").into_response(),
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// The owner removes one of a member's AI tools. It is refused at its
/// next request.
async fn revoke_member_tool_key(
    team_path: &std::path::Path,
    mcp: &McpCache,
    id: &str,
    key: &str,
) -> Response {
    let path = team_path.to_path_buf();
    let (member_id, key_id) = (id.to_string(), key.to_string());
    match tokio::task::spawn_blocking(move || team::revoke_tool_key(&path, &member_id, &key_id))
        .await
    {
        Ok(Ok(())) => {
            drop_member_mcp(mcp, id);
            // The tools left, as JSON: what the owner's list shows next.
            member_tool_keys(team_path, id).await
        }
        Ok(Err(wenlan_core::error::WenlanError::NotFound(what))) => {
            (StatusCode::NOT_FOUND, what).into_response()
        }
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// The address invite links use: `WENLAN_TEAM_URL`, else the team's saved
/// one. `None` when there is none, or it cannot hold a link.
async fn invite_base_url(state: &TeamState) -> Option<String> {
    let path = state.team_path.clone();
    let saved = tokio::task::spawn_blocking(move || team::read_team(&path).ok()?.url)
        .await
        .ok()
        .flatten();
    let url = env_value(TEAM_URL_ENV).or(saved)?;
    remote::check_url(url.trim()).ok()
}

fn invite_answer(member: Member, token: &str, base: &str) -> Response {
    let link = wenlan_types::team::invite_link(base, token);
    // A link is shown once and must never be cached.
    let mut response = Json(wenlan_types::team::TeamInviteLink {
        member: member.to_wire(),
        link,
    })
    .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn invite_failure(error: wenlan_core::error::WenlanError) -> Response {
    use wenlan_core::error::WenlanError as E;
    match error {
        E::NotFound(what) => (StatusCode::NOT_FOUND, what).into_response(),
        E::Validation(what) => (StatusCode::BAD_REQUEST, what).into_response(),
        E::Conflict(what) => (StatusCode::CONFLICT, what).into_response(),
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// `POST /team/v1/admin/invites` `{name, email?, spaces}`: a member with no
/// key and a link, `<team address>/join#inv_<token>`, for the owner to give
/// them. The link is in this answer only. Nothing is sent to anyone.
async fn create_invite(state: &TeamState, req: Request) -> Response {
    let Ok(body) = axum::body::to_bytes(req.into_body(), 64 * 1024).await else {
        return (StatusCode::BAD_REQUEST, "the request is too large").into_response();
    };
    let Ok(invite) = serde_json::from_slice::<wenlan_types::team::TeamInviteRequest>(&body) else {
        return (StatusCode::BAD_REQUEST, "not an invite request").into_response();
    };
    // The member is made only when there is an address to put in the link.
    let Some(base) = invite_base_url(state).await else {
        return (
            StatusCode::CONFLICT,
            "set the address people reach this server at (WENLAN_TEAM_URL) first",
        )
            .into_response();
    };
    let path = state.team_path.clone();
    let made = tokio::task::spawn_blocking(move || {
        team::create_invited_member(&path, &invite.name, invite.email.as_deref(), &invite.spaces)
    })
    .await;
    match made {
        Ok(Ok((member, token))) => invite_answer(member, &token, &base),
        Ok(Err(error)) => invite_failure(error),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// `POST /team/v1/admin/members/{id}/invite`: a new link for a member; the
/// old one stops working.
async fn reissue_invite(state: &TeamState, id: &str) -> Response {
    let Some(base) = invite_base_url(state).await else {
        return (
            StatusCode::CONFLICT,
            "set the address people reach this server at (WENLAN_TEAM_URL) first",
        )
            .into_response();
    };
    let path = state.team_path.clone();
    let id = id.to_string();
    match tokio::task::spawn_blocking(move || team::reissue_invite(&path, &id)).await {
        Ok(Ok((member, token))) => invite_answer(member, &token, &base),
        Ok(Err(error)) => invite_failure(error),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// `POST /team/v1/admin/members/{id}/approve`: the owner lets in the account
/// that used this member's invite with an email the provider does not vouch
/// for.
async fn approve_pending(state: &TeamState, id: &str) -> Response {
    let path = state.team_path.clone();
    let id = id.to_string();
    match tokio::task::spawn_blocking(move || team::approve_pending(&path, &id)).await {
        Ok(Ok(member)) => Json(member.to_wire()).into_response(),
        Ok(Err(error)) => invite_failure(error),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// The hosted Space's folder, when `member` may use it, refused with one of
/// the member response shapes. The data routes and hosted MCP share it.
fn member_space_folder(
    state: &TeamState,
    member: &Member,
    space: &str,
) -> Result<(PathBuf, TeamAccess), Box<crate::member_view::MemberResponse>> {
    let Some(access) = crate::team_policy::access(member, space, true) else {
        return Err(Box::new(crate::member_view::MemberResponse::text(
            StatusCode::FORBIDDEN,
            concat!(
                "not a Space of this member. ",
                crate::team_policy::read_only_member_note!()
            ),
        )));
    };
    match team::hosted_folder(&state.settings_path, space) {
        Ok(Some(folder)) => Ok((folder, access)),
        Ok(None) => Err(Box::new(crate::member_view::MemberResponse::text(
            StatusCode::NOT_FOUND,
            "this server does not host that Space",
        ))),
        Err(error) => {
            tracing::warn!("[team] shared Spaces cannot be read: {error}");
            Err(Box::new(crate::member_view::MemberResponse::status(
                StatusCode::SERVICE_UNAVAILABLE,
            )))
        }
    }
}

async fn team_files(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Path(space): Path<String>,
) -> crate::member_view::MemberResponse {
    let (folder, access) = match member_space_folder(&state, &member, &space) {
        Ok(found) => found,
        Err(refused) => return *refused,
    };
    if let Some(library) = &state.library {
        return library::legacy_inventory(library, &state, &member, &space, &folder).await;
    }
    let shared_pages = match hosted_folder_pages(&state, &space).await {
        Ok(pages) => pages,
        Err(error) => {
            tracing::warn!("[team] cannot verify hosted page sources: {error}");
            return crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE);
        }
    };
    let refused_changes = match &state.db {
        Some(db) => match db.member_sync_refusals(&space, &member.id).await {
            Ok(refusals) => refusals,
            Err(error) => {
                tracing::warn!("[team] cannot read member sync refusals: {error}");
                return crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE);
            }
        },
        None => Vec::new(),
    };
    let listed = tokio::task::spawn_blocking(move || {
        rulesync_team::hosted_file_list(
            &state.team_path,
            &state.settings_path,
            &space,
            &folder,
            access,
            &shared_pages,
            &member.id,
        )
    })
    .await;
    match listed {
        Ok(Ok(mut list)) => {
            list.refused_changes = refused_changes;
            crate::member_view::team::files(list)
        }
        Ok(Err(error)) => {
            tracing::warn!("[team] shared Rules manifest cannot be read: {error}");
            crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE)
        }
        Err(_) => crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn team_rule_proposals(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    Path(space): Path<String>,
) -> crate::member_view::MemberResponse {
    if let Err(refused) = member_space_folder(&state, &member, &space) {
        return *refused;
    }
    let result = tokio::task::spawn_blocking(move || {
        rulesync_team::pending_proposals(
            &state.team_path,
            &state.settings_path,
            &space,
            &member.id,
            credential.kind(),
        )
    })
    .await;
    match result {
        Ok(Ok(proposals)) => crate::member_view::team::rules_proposals(proposals),
        Ok(Err(error)) => crate::member_view::team::rules_review_failure(error),
        Err(_) => crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn team_rule_decision(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    Path((space, proposal)): Path<(String, String)>,
    Json(decision): Json<TeamRulesDecisionRequest>,
) -> crate::member_view::MemberResponse {
    if let Err(refused) = member_space_folder(&state, &member, &space) {
        return *refused;
    }
    let result = tokio::task::spawn_blocking(move || {
        rulesync_team::decide_proposal(
            &state.team_path,
            &state.settings_path,
            &space,
            &member.id,
            credential.kind(),
            &proposal,
            decision.accept,
        )
    })
    .await;
    match result {
        Ok(Ok(())) => crate::member_view::team::empty(StatusCode::NO_CONTENT),
        Ok(Err(error)) => crate::member_view::team::rules_review_failure(error),
        Err(_) => crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn hosted_folder_pages(
    state: &TeamState,
    space: &str,
) -> Result<team::SharedFolderPages, ServerError> {
    let Some(db) = &state.db else {
        return Ok(team::SharedFolderPages::default());
    };
    Ok(db.shared_folder_pages(space).await?)
}

#[derive(Debug, Deserialize)]
struct FileQuery {
    path: String,
}

async fn team_file(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Path(space): Path<String>,
    Query(query): Query<FileQuery>,
) -> crate::member_view::MemberResponse {
    let (folder, _) = match member_space_folder(&state, &member, &space) {
        Ok(found) => found,
        Err(refused) => return *refused,
    };
    let Some(file) = team::served_path(&folder, &query.path) else {
        return crate::member_view::MemberResponse::text(
            StatusCode::BAD_REQUEST,
            "not a file of the Space",
        );
    };
    // The approved manifest authorizes the Rules download. The master lives
    // in the folder without a shared page row in the DB.
    if query
        .path
        .split('/')
        .nth(3)
        .is_some_and(rulesync_team::is_master_page)
    {
        let result = tokio::task::spawn_blocking(move || {
            wenlan_core::member_view::MemberVersionFile::approved_rules(
                &state.team_path,
                &state.settings_path,
                &space,
                &query.path,
            )
        })
        .await;
        return match result {
            Ok(Ok(Some(bytes))) => crate::member_view::team::validated_markdown_file(bytes),
            Ok(Ok(None)) => crate::member_view::MemberResponse::status(StatusCode::NOT_FOUND),
            Ok(Err(error)) => {
                tracing::warn!("[team] approved Rules version cannot be read: {error}");
                crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE)
            }
            Err(_) => crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE),
        };
    }
    if let Some(library) = &state.library {
        if query.path != shared_space::SPACE_FILE {
            return library::legacy_download(library, &state, &member, &space, &query.path).await;
        }
    }
    let shared_pages = match hosted_folder_pages(&state, &space).await {
        Ok(pages) => pages,
        Err(error) => {
            tracing::warn!("[team] cannot verify hosted page sources: {error}");
            return crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE);
        }
    };
    match tokio::fs::read(&file).await {
        Ok(bytes) if query.path == shared_space::SPACE_FILE => {
            match serde_json::from_slice::<shared_space::SpaceFile>(&bytes) {
                Ok(space) => {
                    let view = wenlan_core::member_view::MemberSpaceFile::from(space);
                    crate::member_view::team::space_file(view)
                }
                Err(_) => {
                    crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE)
                }
            }
        }
        Ok(bytes) => {
            let mut parts = query.path.rsplit('/');
            let file = match (parts.next(), parts.next()) {
                (Some(name), Some(page)) => wenlan_core::member_view::MemberVersionFile::shared(
                    page,
                    name,
                    bytes,
                    &shared_pages,
                ),
                _ => None,
            };
            match file {
                Some(file) => crate::member_view::team::validated_markdown_file(file),
                None => crate::member_view::MemberResponse::status(StatusCode::NOT_FOUND),
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            crate::member_view::MemberResponse::status(StatusCode::NOT_FOUND)
        }
        Err(_) => crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE),
    }
}

/// PUT one of the member's own page versions into the hosted folder. It
/// must be whole, written by them, and filed under its page; a member who
/// may only read sends none. The server's next pass takes it.
async fn team_put_version(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Path((space, page, name)): Path<(String, String, String)>,
    body: axum::body::Bytes,
) -> crate::member_view::MemberResponse {
    let (folder, access) = match member_space_folder(&state, &member, &space) {
        Ok(found) => found,
        Err(refused) => return *refused,
    };
    if rulesync_team::is_master_page(&page) {
        let stored = tokio::task::spawn_blocking(move || {
            rulesync_team::receive_proposal(
                &state.team_path,
                &state.settings_path,
                &member.id,
                &space,
                &page,
                &name,
                &body,
            )
        })
        .await;
        return match stored {
            Ok(Ok(created)) => crate::member_view::team::stored_version(created),
            Ok(Err(error)) => crate::member_view::team::rules_review_failure(error),
            Err(_) => crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE),
        };
    }
    if state.library.is_some() {
        return crate::member_view::MemberResponse::problem(
            StatusCode::FORBIDDEN,
            "Legacy Space page uploads are read-only. Use a reviewed team publication.",
        );
    }
    if access != TeamAccess::Write {
        return crate::member_view::MemberResponse::text(
            StatusCode::FORBIDDEN,
            concat!(
                "this member may only read this Space. ",
                crate::team_policy::read_only_member_note!()
            ),
        );
    }
    let Some(db) = &state.db else {
        return crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE);
    };
    let scope = wenlan_core::read_scope::ReadScope::Space(space);
    match db.member_may_upload_page_version(&page, &scope).await {
        Ok(true) => {}
        Ok(false) => return crate::member_view::MemberResponse::status(StatusCode::NOT_FOUND),
        Err(error) => {
            tracing::warn!("cannot authorize a shared version: {error}");
            return crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE);
        }
    }
    let id = member.id.clone();
    let stored = tokio::task::spawn_blocking(move || {
        let kind = team::check_member_version(&id, &page, &name, &body)?;
        let text = std::str::from_utf8(&body)
            .map_err(|_| wenlan_core::error::WenlanError::Validation("not text".into()))?;
        // A version, a proposal or a decision, each in its own folder.
        shared_space::version::write_file(&folder, &id, kind, &page, text)
    })
    .await;
    match stored {
        Ok(Ok((_, wrote))) => {
            if wrote {
                crate::member_view::team::stored_version(true)
            } else {
                crate::member_view::team::stored_version(false)
            }
        }
        Ok(Err(error)) => crate::member_view::team::version_validation_failure(error),
        Err(_) => crate::member_view::MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE),
    }
}

/// `/mcp`: the member's only Space. A member with more than one uses
/// `/mcp/<Space>`.
async fn team_mcp(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    req: Request,
) -> crate::member_view::MemberResponse {
    if state.library.is_some() {
        return library::serve_mcp(&state, &member, &credential, None, req).await;
    }
    // The same list `/team/v1/me` gives, so the address the invite page
    // shows for "one Space" always opens: a Space open to everyone counts
    // exactly like one given to this member by name.
    let settings = state.settings_path.clone();
    let hosted = match tokio::task::spawn_blocking(move || team::hosted_spaces(&settings)).await {
        Ok(Ok(hosted)) => hosted,
        _ => {
            return crate::member_view::MemberResponse::text(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the Spaces cannot be read",
            );
        }
    };
    let mut spaces: Vec<String> = member
        .me(&hosted)
        .spaces
        .into_iter()
        .map(|entry| entry.space)
        .filter(|space| crate::team_policy::access(&member, space, true).is_some())
        .collect();
    match spaces.len() {
        1 => {
            let space = spaces.remove(0);
            serve_mcp(state, member, space, req).await
        }
        0 => crate::member_view::MemberResponse::text(
            StatusCode::FORBIDDEN,
            "this member has no Space",
        ),
        _ => crate::member_view::MemberResponse::text(
            StatusCode::NOT_FOUND,
            "this member has more than one Space: connect to /mcp/<Space name>",
        ),
    }
}

async fn team_mcp_in(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    Path(space): Path<String>,
    req: Request,
) -> crate::member_view::MemberResponse {
    if state.library.is_some() {
        return library::serve_mcp(&state, &member, &credential, Some(&space), req).await;
    }
    serve_mcp(state, member, space, req).await
}

async fn serve_mcp(
    state: TeamState,
    member: Member,
    space: String,
    req: Request,
) -> crate::member_view::MemberResponse {
    let access = match member_space_folder(&state, &member, &space) {
        Ok((_, access)) => access,
        Err(refused) => return *refused,
    };
    let service = {
        let mut services = state
            .mcp
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key = (member.id.clone(), space.clone(), access);
        match services.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.get().clone(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let client = match team_mcp_client(&state) {
                    Ok(client) => client,
                    Err(_) => {
                        return crate::member_view::MemberResponse::status(
                            StatusCode::INTERNAL_SERVER_ERROR,
                        )
                    }
                };
                entry
                    .insert(wenlan_mcp::serve::team_member_service(
                        client,
                        member.id,
                        space,
                        match access {
                            TeamAccess::Write => wenlan_mcp::tools::ToolProfile::WebWrite,
                            TeamAccess::Read => wenlan_mcp::tools::ToolProfile::QueryOnly,
                        },
                    ))
                    .clone()
            }
        }
    };
    crate::member_view::team::hosted_mcp(service, req).await
}

fn team_mcp_client(state: &TeamState) -> reqwest::Result<wenlan_mcp::client::WenlanClient> {
    let client = wenlan_mcp::client::WenlanClient::with_http_client(
        state.daemon_url.clone(),
        crate::team_actor::mcp_client()?,
    );
    #[cfg(test)]
    let client = match state.in_process_daemon.clone() {
        Some(router) => client
            .with_in_process_transport(move |request| dispatch_mcp_daemon(router.clone(), request)),
        None => client,
    };
    Ok(client)
}

#[cfg(test)]
async fn dispatch_mcp_daemon(
    router: crate::router::AppRouter,
    request: reqwest::Request,
) -> Result<reqwest::Response, wenlan_mcp::client::WenlanError> {
    let path = &request.url()[url::Position::BeforePath..];
    let mut forwarded = Request::builder()
        .method(request.method().clone())
        .uri(path);
    *forwarded.headers_mut().unwrap() = request.headers().clone();
    forwarded = forwarded.header(
        crate::team_actor::SECRET_HEADER,
        crate::team_actor::secret(),
    );
    let bytes = request
        .body()
        .and_then(reqwest::Body::as_bytes)
        .unwrap_or_default()
        .to_vec();
    let response = router
        .oneshot(forwarded.body(Body::from(bytes)).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, remote::MAX_VERSION_BYTES)
        .await
        .unwrap();
    Ok(reqwest::Response::from(axum::http::Response::from_parts(
        parts, bytes,
    )))
}

#[cfg(test)]
#[path = "team_routes_test.rs"]
mod tests;
