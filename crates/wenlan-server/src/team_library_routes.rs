// SPDX-License-Identifier: AGPL-3.0-only
//! The authenticated team library surface. It never routes a miss to the
//! host's personal retrieval or pages endpoints.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use wenlan_core::shared_space::version::{self, PageVersion};
use wenlan_core::team::{self, Member};
use wenlan_core::team_library::{
    LegacyFile, LegacyHead, LegacySpace, Library, LibraryError, Reader,
};
use wenlan_mcp::tools::team_library as tools;
use wenlan_types::team::{
    TeamAccess, TeamPerson, TeamRole, TeamRulesDecisionRequest, TeamRulesOffer, TeamRulesOfferCode,
    TeamRulesOfferReceipt,
};
use wenlan_types::team_library::{
    JoinedTeamLibrary, JoinedTeamLibraryState, JoinedTeamPage, TeamAuthorship, TeamDraft,
    TeamDraftOriginal, TeamGroup, TeamGroupCreate, TeamItem, TeamItemKind, TeamLibraryGrant,
    TeamOriginal, TeamPublication, TeamPublicationConfirm, TeamPublicationPreview,
    TeamPublicationReceipt, TeamSent, TeamSentPlace, TeamTerminalAction, TeamTerminalReply,
    TeamText, TeamToolKeyCreate, TeamToolKeyReceipt, TeamToolScope,
};

use super::TeamState;
use crate::member_view::{self, MemberBody, MemberResponse};

pub(super) const PREFIX: &str = "/team/v1/library";
type McpSessions = Arc<Mutex<HashMap<McpSessionKey, super::McpService>>>;

#[derive(Eq, Hash, PartialEq)]
struct McpSessionKey {
    member: String,
    pin: Option<String>,
    tool_key: Option<String>,
    rules: Option<(String, TeamAccess)>,
}

#[derive(Clone)]
pub(super) struct Host {
    pub(super) library: Library,
    previews: Arc<Mutex<HashMap<String, Pending>>>,
    migration: Arc<tokio::sync::Mutex<()>>,
    mcp: McpSessions,
}

struct Pending {
    member: String,
    session: String,
    preview: TeamPublicationPreview,
    originals: Vec<TeamOriginal>,
    created: Instant,
}

#[derive(Debug, Deserialize)]
pub(super) struct DraftQuery {
    kind: TeamItemKind,
    id: String,
}

const REVIEW_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_PENDING: usize = 32;

impl Host {
    pub(super) fn new(team_path: &Path, memories: bool) -> Self {
        Self {
            library: Library::new(team_path.to_owned(), memories),
            previews: Arc::default(),
            migration: Arc::default(),
            mcp: Arc::default(),
        }
    }

    pub(super) async fn migrate(&self, state: &TeamState) -> Result<(), LibraryError> {
        let _migration = self.migration.lock().await;
        let spaces = team::hosted_spaces(&state.settings_path)?;
        if spaces.is_empty() {
            return self.library.reconcile_legacy_spaces(Vec::new());
        }
        let db = state
            .db
            .as_ref()
            .ok_or(LibraryError::Invalid("The host database is unavailable."))?;
        // The start did this already, unless it failed there.
        self.library.follow_restore(db).await?;
        let file = team::read_team(&state.team_path)?;
        let info = file.info().ok_or(LibraryError::Absent)?;
        let mut migrated = Vec::new();
        for (name, folder) in spaces {
            let id = team::hosted_space_id(&folder)
                .ok_or(LibraryError::Invalid("Invalid hosted Space ID."))?;
            let group = TeamGroup {
                id,
                name,
                restricted: true,
            };
            let authorized = db.shared_folder_pages(&group.name).await?;
            let held =
                wenlan_core::shared_space::held_hosted_page_ids(db, &group.name, &folder).await?;
            let possible_copies = held
                .chain(authorized.known_page_ids().map(str::to_owned))
                .filter(|id| {
                    version::is_safe_id(id) && !wenlan_core::rulesync_team::is_master_page(id)
                })
                .collect();
            let heads = if self.library.needs_migration(&group)? {
                let scope = wenlan_core::read_scope::ReadScope::Space(group.name.clone());
                let pages = db
                    .list_shared_pages_scoped("active", i64::MAX, 0, &scope)
                    .await?;
                let mut versions = legacy_heads(&folder, &authorized);
                pages
                    .into_iter()
                    .filter(|page| {
                        authorized
                            .legacy_head(&page.id)
                            .is_some_and(|proof| proof.revision == page.version)
                            && !matches!(
                                page.stale_reason.as_deref(),
                                Some("source_updated" | "source_removed")
                            )
                    })
                    .map(|mut page| {
                        let private_source =
                            !page.citations.is_empty() || !page.source_memory_ids.is_empty();
                        page.content = wenlan_core::team_library::draft_page_body(&page.content);
                        let projected = wenlan_core::member_view::page(page);
                        let versions = versions.remove(&projected.id).unwrap_or_default();
                        let parsed: Vec<_> =
                            versions.iter().map(|(page, _)| page.clone()).collect();
                        let current = version::head(&parsed).map(|head| head.winner);
                        let matching = current.filter(|head| {
                            !head.meta.archived
                                && head.page.title == projected.title
                                && version::body_digest(&projected.content) == head.meta.body_digest
                        });
                        let editor = matching
                            .and_then(|head| {
                                file.members
                                    .iter()
                                    .find(|member| member.id == head.meta.author.member)
                            })
                            .map(|member| TeamPerson {
                                id: member.id.clone(),
                                name: member.name.clone(),
                                owner: member.role == TeamRole::Owner,
                            });
                        let authorship = matching.map(|head| match head.meta.author.kind {
                            version::AuthorKind::Person => TeamAuthorship::Human,
                            version::AuthorKind::Ai => TeamAuthorship::Ai,
                            version::AuthorKind::Unknown => TeamAuthorship::Unknown,
                        });
                        let legacy = matching
                            .filter(|head| {
                                head.page.citations.is_empty() && head.page.basis.is_empty()
                            })
                            .and_then(|head| {
                                versions.into_iter().find(|(page, _)| page.sha == head.sha)
                            })
                            .map(|(_, file)| file);
                        LegacyHead {
                            item: TeamItem {
                                team_id: info.id.clone(),
                                item_id: projected.id,
                                kind: TeamItemKind::Page,
                                revision: projected.version,
                                space_id: Some(group.id.clone()),
                                title: projected.title,
                                body: projected.content,
                                contributor: None,
                                authorship,
                                publisher: None,
                                last_editor: editor,
                                published_at: matching.map(|head| head.meta.ts.clone()),
                            },
                            private_source,
                            file: legacy,
                        }
                    })
                    .collect()
            } else {
                Vec::new()
            };
            migrated.push(LegacySpace {
                group,
                folder,
                authorized,
                heads,
                possible_copies,
            });
        }
        self.library.reconcile_legacy_spaces(migrated)
    }

    pub(super) async fn reader(
        &self,
        state: &TeamState,
        member: &Member,
    ) -> Result<Reader, LibraryError> {
        self.migrate(state).await?;
        self.library
            .reader(&member.id, None)?
            .for_tool(state.db.as_deref())
            .await
    }

    pub(super) fn preview(
        &self,
        member: &str,
        session: &str,
        draft: TeamPublication,
        originals: Vec<TeamOriginal>,
    ) -> Result<TeamPublicationPreview, LibraryError> {
        let preview = self.library.preview(member, draft)?;
        let mut pending = self
            .previews
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        pending.retain(|_, entry| entry.created.elapsed() < REVIEW_TTL);
        if pending.len() >= MAX_PENDING {
            if let Some(id) = pending
                .iter()
                .min_by_key(|(_, entry)| entry.created)
                .map(|(id, _)| id.clone())
            {
                pending.remove(&id);
            }
        }
        pending.insert(
            preview.id.clone(),
            Pending {
                member: member.into(),
                session: session.into(),
                preview: preview.clone(),
                originals,
                created: Instant::now(),
            },
        );
        Ok(preview)
    }

    pub(super) fn publish(
        &self,
        member: &str,
        session: &str,
        id: &str,
    ) -> Result<TeamPublicationReceipt, LibraryError> {
        let preview = {
            let mut pending = self
                .previews
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            pending.retain(|_, entry| entry.created.elapsed() < REVIEW_TTL);
            match pending.get(id) {
                Some(entry) if entry.member == member && entry.session == session => {
                    Some(entry.preview.clone())
                }
                Some(_) => return Err(LibraryError::Absent),
                None => None,
            }
        };
        let Some(preview) = preview else {
            return self
                .library
                .retry(member, id)?
                .ok_or(LibraryError::Conflict(
                    "Review a new preview before publishing.",
                ));
        };
        let receipt = self.library.publish(member, preview)?;
        self.previews
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(id);
        Ok(receipt)
    }
}

fn legacy_heads(
    folder: &Path,
    authorized: &team::SharedFolderPages,
) -> BTreeMap<String, Vec<(PageVersion, LegacyFile)>> {
    let mut versions: BTreeMap<String, Vec<_>> = BTreeMap::new();
    for path in team::list_folder_files(folder, authorized) {
        let mut parts = path.split('/');
        let (Some(version::MEMBERS_DIR), Some(_), Some(version::PAGES_DIR), Some(id), Some(name)) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            continue;
        };
        let Some(file) = team::served_path(folder, &path) else {
            continue;
        };
        let Ok(bytes) = std::fs::read(file) else {
            continue;
        };
        if !team::can_serve_version(id, name, &bytes, authorized) {
            continue;
        }
        let Ok(parsed) = version::parse(name, &bytes) else {
            continue;
        };
        if let Ok(bytes) = String::from_utf8(bytes) {
            versions
                .entry(id.into())
                .or_default()
                .push((parsed, LegacyFile { path, bytes }));
        }
    }
    versions
}

pub(super) fn failure(error: LibraryError) -> MemberResponse {
    match error {
        LibraryError::Denied => MemberResponse::problem(
            StatusCode::FORBIDDEN,
            "Team Write and an active membership are required.",
        ),
        LibraryError::Absent => {
            MemberResponse::problem(StatusCode::NOT_FOUND, "Team item not found.")
        }
        LibraryError::Conflict(reason) => MemberResponse::problem(StatusCode::CONFLICT, reason),
        LibraryError::Invalid(reason) => {
            MemberResponse::problem(StatusCode::UNPROCESSABLE_ENTITY, reason)
        }
        LibraryError::MemoriesDisabled => MemberResponse::problem(
            StatusCode::FORBIDDEN,
            "Team memory publication is disabled on this host.",
        ),
        LibraryError::Storage(error) => {
            tracing::warn!(%error, "Team library storage unavailable");
            MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE)
        }
    }
}

fn reply<T: MemberBody>(result: Result<T, LibraryError>) -> MemberResponse {
    match result {
        Ok(value) => MemberResponse::json(StatusCode::OK, value),
        Err(error) => failure(error),
    }
}

fn host(state: &TeamState) -> Result<&Host, LibraryError> {
    state.library.as_ref().ok_or(LibraryError::Absent)
}

pub(super) fn routes() -> Router<TeamState> {
    use crate::member_view::{get, post, put};
    let router = Router::new();
    let router = get(info).install(router, "/team/v1/library");
    let router = get(pages).install(router, "/team/v1/library/pages");
    let router = get(page).install(router, "/team/v1/library/pages/{id}");
    let router = get(sources).install(router, "/team/v1/library/pages/{id}/sources");
    let router = get(history).install(router, "/team/v1/library/pages/{id}/history");
    let router = get(page_file).install(router, "/team/v1/library/pages/{id}/file");
    let router = get(memory).install(router, "/team/v1/library/memories/{id}");
    let router = get(recall).install(router, "/team/v1/library/recall");
    let router = get(brief).install(router, "/team/v1/library/brief");
    let router = get(rules).install(router, "/team/v1/library/rules");
    let router = post(offer_rules).install(router, "/team/v1/library/rules/offers");
    let router =
        post(withdraw_rules_offer).install(router, "/team/v1/library/rules/offers/{id}/withdraw");
    let router = post(offer_skill).install(router, "/team/v1/library/skills/offers");
    let router =
        post(withdraw_skill_offer).install(router, "/team/v1/library/skills/offers/{id}/withdraw");
    let router = get(rules_review).install(router, "/team/v1/library/rules/review");
    let router =
        post(decide_rules_offer).install(router, "/team/v1/library/rules/review/{id}/decision");
    let router = post(lock_rule).install(router, "/team/v1/library/rules/locks");
    let router = post(unlock_rule).install(router, "/team/v1/library/rules/unlock");
    let router = post(preview).install(router, "/team/v1/library/preview");
    let router = post(publish).install(router, "/team/v1/library/publish");
    let router = post(withdraw).install(router, "/team/v1/library/withdraw/{id}");
    let router = post(create_group).install(router, "/team/v1/library/spaces");
    let router = put(set_grant).install(router, "/team/v1/library/members/{id}/grant");
    let router = post(issue_key).install(router, "/team/v1/library/tool-keys");
    let router = post(revoke_key).install(router, "/team/v1/library/tool-keys/{id}/revoke");
    router.layer(axum::middleware::from_fn(no_store))
}

async fn no_store(req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    space_id: Option<String>,
    topic: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

async fn info(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
) -> MemberResponse {
    reply(async { Ok(host(&state)?.reader(&state, &member).await?.info()) }.await)
}

async fn pages(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Query(q): Query<Selection>,
) -> MemberResponse {
    reply(
        async {
            Ok(host(&state)?.reader(&state, &member).await?.pages(
                q.space_id.as_deref(),
                q.limit.unwrap_or(50),
                q.offset.unwrap_or(0),
            ))
        }
        .await,
    )
}

async fn page(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    UrlPath(id): UrlPath<String>,
) -> MemberResponse {
    reply(async { host(&state)?.reader(&state, &member).await?.page(&id) }.await)
}

async fn memory(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    UrlPath(id): UrlPath<String>,
) -> MemberResponse {
    reply(async { host(&state)?.reader(&state, &member).await?.memory(&id) }.await)
}

async fn sources(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    UrlPath(id): UrlPath<String>,
) -> MemberResponse {
    reply(async { host(&state)?.reader(&state, &member).await?.sources(&id) }.await)
}

async fn history(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    UrlPath(id): UrlPath<String>,
) -> MemberResponse {
    reply(async { host(&state)?.reader(&state, &member).await?.history(&id) }.await)
}

async fn page_file(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    UrlPath(id): UrlPath<String>,
) -> MemberResponse {
    match async { host(&state)?.reader(&state, &member).await?.page(&id) }.await {
        Ok(page) => {
            let mut file = wenlan_core::store::format::page::PageFile::new(page.title, page.body);
            file.id = Some(page.item_id);
            member_view::team::markdown_download(
                wenlan_core::store::format::page::render(&file).into_bytes(),
            )
        }
        Err(error) => failure(error),
    }
}

async fn recall(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Query(q): Query<Selection>,
) -> MemberResponse {
    reply(
        async {
            Ok(host(&state)?.reader(&state, &member).await?.recall(
                q.space_id.as_deref(),
                q.topic.as_deref().unwrap_or(""),
                q.limit.unwrap_or(10),
            ))
        }
        .await,
    )
}

async fn brief(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Query(q): Query<Selection>,
) -> MemberResponse {
    reply(
        async {
            Ok(host(&state)?.reader(&state, &member).await?.brief(
                q.space_id.as_deref(),
                q.topic.as_deref(),
                q.limit.unwrap_or(10),
            ))
        }
        .await,
    )
}

/// The team's approved Rules pages this member may read (read access is
/// enough), with an `ETag`: an unchanged answer to `If-None-Match` is 304.
async fn rules(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    headers: HeaderMap,
) -> MemberResponse {
    let reader = match async { host(&state)?.reader(&state, &member).await }.await {
        Ok(reader) => reader,
        Err(error) => return failure(error),
    };
    let settings = state.settings_path.clone();
    let answer = tokio::task::spawn_blocking(move || {
        wenlan_core::rulesync_team::member_rules(&settings, &reader)
    })
    .await;
    let rules = match answer {
        Ok(Ok(rules)) => rules,
        Ok(Err(error)) => {
            tracing::warn!(%error, "Team Rules unavailable to members");
            return MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE);
        }
        Err(error) => {
            tracing::warn!(%error, "Team Rules read stopped");
            return MemberResponse::status(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let etag = rules.etag.clone();
    if names_tag(&headers, &etag) {
        return MemberResponse::status(StatusCode::NOT_MODIFIED).with_etag(&etag);
    }
    MemberResponse::json(StatusCode::OK, rules).with_etag(&etag)
}

/// A member offers new text for one of the team's Rules pages they may
/// read (read access is enough). It waits for the owner's decision. A
/// browser session offers as the person. A member key (a teammate's own
/// computer) offers as the person, or as their AI tool when the request
/// says so: this route and the withdraw route are the only library writes
/// `require_member` lets a member key make. The route table refuses tool
/// keys.
async fn offer_rules(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    Json(offer): Json<TeamRulesOffer>,
) -> MemberResponse {
    let kind = match credential.kind() {
        team::CredentialKind::BrowserSession => version::AuthorKind::Person,
        team::CredentialKind::LegacyKey if offer.by_ai_tool => version::AuthorKind::Ai,
        team::CredentialKind::LegacyKey => version::AuthorKind::Person,
        team::CredentialKind::ToolKey => return failure(LibraryError::Denied),
    };
    let reader = match async { host(&state)?.reader(&state, &member).await }.await {
        Ok(reader) => reader,
        Err(error) => return failure(error),
    };
    let settings = state.settings_path.clone();
    let answer = tokio::task::spawn_blocking(move || {
        wenlan_core::rulesync_team::member_offer(&settings, &reader, &offer, kind)
    })
    .await;
    offer_reply(answer)
}

/// A member takes back their own offer that still waits for a decision.
async fn withdraw_rules_offer(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    UrlPath(id): UrlPath<String>,
) -> MemberResponse {
    let reader = match async { host(&state)?.reader(&state, &member).await }.await {
        Ok(reader) => reader,
        Err(error) => return failure(error),
    };
    let settings = state.settings_path.clone();
    let answer = tokio::task::spawn_blocking(move || {
        wenlan_core::rulesync_team::member_withdraw_offer(&settings, &reader, &id)
    })
    .await;
    offer_reply(answer)
}

pub(crate) use wenlan_types::team::team_review::NOT_GOVERNOR;
use wenlan_types::team::team_review::{
    ALREADY_DECIDED, CHANGED_SINCE, LOOKS_LIKE_KEY, NOT_ACCEPTABLE, NO_SUCH_CHANGE, PAGE_UNREADABLE,
};
const NO_TEAM_LIBRARY: &str =
    "This team server keeps no team library, so no offered changes wait here.";
const SIGN_IN_TO_DECIDE: &str =
    "To decide a change to the team's rules, sign in again on this page, then choose again.";
const TOOL_KEY_CANNOT_DECIDE: &str = "An AI tool's own key cannot see or decide offered changes to the team's rules. The person decides them from their own computer.";

/// The refusal when `member` may not decide offered changes to the team's
/// Rules with `credential`; they may as the owner or an admin (the permission rules' `govern`),
/// never by an AI tool's own key. The page each change is on is checked
/// after this, against what the member may read.
fn not_governing(member: &Member, credential: &team::Credential) -> Option<MemberResponse> {
    if credential.kind() == team::CredentialKind::ToolKey {
        return Some(MemberResponse::problem(
            StatusCode::FORBIDDEN,
            TOOL_KEY_CANNOT_DECIDE,
        ));
    }
    if !crate::team_policy::allowed(member, crate::team_policy::Action::Govern, None, false) {
        return Some(MemberResponse::problem(StatusCode::FORBIDDEN, NOT_GOVERNOR));
    }
    None
}

/// `GET /team/v1/library/rules/review`: the changes waiting on the team's
/// Rules pages the owner or an admin may read, for them to decide from
/// their own computer (its daemon checked the person before sending the
/// member key) or a signed-in browser.
async fn rules_review(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
) -> MemberResponse {
    if let Some(refused) = not_governing(&member, &credential) {
        return refused;
    }
    let reader = match async { host(&state)?.reader(&state, &member).await }.await {
        Ok(reader) => reader,
        Err(error) => return reader_refusal(error),
    };
    let settings = state.settings_path.clone();
    let answer = tokio::task::spawn_blocking(move || {
        wenlan_core::rulesync_team::member_review(&settings, &reader)
    })
    .await;
    match answer {
        Ok(Ok(list)) => MemberResponse::json(StatusCode::OK, list),
        Ok(Err(error)) => review_refusal(error),
        Err(error) => {
            tracing::warn!(%error, "Team Rules review stopped");
            MemberResponse::status(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// `POST /team/v1/library/rules/review/{id}/decision`: the owner or an
/// admin accepts a waiting change, or sets it aside, recorded as theirs. A
/// member key (their own computer, which checked the person) or a browser
/// signed in within the last few minutes; never an AI tool's own key.
async fn decide_rules_offer(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
    Json(decision): Json<TeamRulesDecisionRequest>,
) -> MemberResponse {
    if let Some(refused) = not_governing(&member, &credential) {
        return refused;
    }
    if credential.kind() == team::CredentialKind::BrowserSession {
        // A decision needs a sign-in from the last few minutes.
        if human(&state, &credential, &headers).is_err() {
            return MemberResponse::problem(StatusCode::FORBIDDEN, SIGN_IN_TO_DECIDE);
        }
    }
    let reader = match async { host(&state)?.reader(&state, &member).await }.await {
        Ok(reader) => reader,
        Err(error) => return reader_refusal(error),
    };
    let settings = state.settings_path.clone();
    let answer = tokio::task::spawn_blocking(move || {
        wenlan_core::rulesync_team::member_decide(&settings, &reader, &id, decision.accept)
    })
    .await;
    match answer {
        Ok(Ok(decided)) => MemberResponse::json(StatusCode::OK, decided),
        Ok(Err(error)) => review_refusal(error),
        Err(error) => {
            tracing::warn!(%error, "Team Rules decision stopped");
            MemberResponse::status(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

use wenlan_types::team::team_lock;

/// The refusal when `member` may not lock or unlock a team rule with
/// `credential`: the owner or an admin may (the permission rules'
/// `govern`), never by an AI tool's own key, and a browser only within a
/// few minutes of signing in. The page is checked after this, against what
/// the member may read.
fn not_locking(
    state: &TeamState,
    member: &Member,
    credential: &team::Credential,
    headers: &HeaderMap,
) -> Option<MemberResponse> {
    if credential.kind() == team::CredentialKind::ToolKey {
        return Some(MemberResponse::problem(
            StatusCode::FORBIDDEN,
            team_lock::TOOL_KEY,
        ));
    }
    if !crate::team_policy::allowed(member, crate::team_policy::Action::Govern, None, false) {
        return Some(MemberResponse::problem(
            StatusCode::FORBIDDEN,
            team_lock::NOT_GOVERNOR,
        ));
    }
    if credential.kind() == team::CredentialKind::BrowserSession
        && human(state, credential, headers).is_err()
    {
        return Some(MemberResponse::problem(
            StatusCode::FORBIDDEN,
            team_lock::SIGN_IN_AGAIN,
        ));
    }
    None
}

/// `POST /team/v1/library/rules/locks`: the owner or an admin locks one
/// rule group on a team Rules page they may read, for safety or for
/// permissions, recorded as theirs. A member key (their own computer, which
/// checked the person) or a browser signed in within the last few minutes;
/// never an AI tool's own key.
async fn lock_rule(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    headers: HeaderMap,
    request: Result<Json<wenlan_types::team::TeamRuleLockRequest>, JsonRejection>,
) -> MemberResponse {
    if let Some(refused) = not_locking(&state, &member, &credential, &headers) {
        return refused;
    }
    // A request that does not say what lock was seen changes nothing.
    let Ok(Json(request)) = request else {
        return MemberResponse::problem(StatusCode::UNPROCESSABLE_ENTITY, team_lock::INCOMPLETE);
    };
    let reader = match async { host(&state)?.reader(&state, &member).await }.await {
        Ok(reader) => reader,
        Err(error) => return lock_reader_refusal(error),
    };
    let settings = state.settings_path.clone();
    let answer = tokio::task::spawn_blocking(move || {
        wenlan_core::rulesync_team::locks::member_lock(&settings, &reader, &request)
    })
    .await;
    lock_reply(answer)
}

/// `POST /team/v1/library/rules/unlock`: the owner or an admin who may read
/// the page takes a lock off, whoever set it. The same callers as
/// [`lock_rule`].
async fn unlock_rule(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    headers: HeaderMap,
    request: Result<Json<wenlan_types::team::TeamRuleUnlockRequest>, JsonRejection>,
) -> MemberResponse {
    if let Some(refused) = not_locking(&state, &member, &credential, &headers) {
        return refused;
    }
    // A request that does not say what lock was seen changes nothing.
    let Ok(Json(request)) = request else {
        return MemberResponse::problem(StatusCode::UNPROCESSABLE_ENTITY, team_lock::INCOMPLETE);
    };
    let reader = match async { host(&state)?.reader(&state, &member).await }.await {
        Ok(reader) => reader,
        Err(error) => return lock_reader_refusal(error),
    };
    let settings = state.settings_path.clone();
    let answer = tokio::task::spawn_blocking(move || {
        wenlan_core::rulesync_team::locks::member_unlock(&settings, &reader, &request)
    })
    .await;
    lock_reply(answer)
}

/// The team library could not be opened for a lock: a server with no team
/// library has no rules to lock there, and a member it no longer counts
/// may not lock.
fn lock_reader_refusal(error: LibraryError) -> MemberResponse {
    match error {
        LibraryError::Absent => {
            MemberResponse::problem(StatusCode::NOT_FOUND, team_lock::NO_RULES_THERE)
        }
        LibraryError::Denied => {
            MemberResponse::problem(StatusCode::FORBIDDEN, team_lock::NOT_GOVERNOR)
        }
        error => failure(error),
    }
}

/// The answer to a lock or an unlock, each refusal a plain sentence.
fn lock_reply(
    answer: Result<
        Result<
            wenlan_types::team::TeamRuleLockAnswer,
            wenlan_core::rulesync_team::locks::LockError,
        >,
        tokio::task::JoinError,
    >,
) -> MemberResponse {
    use wenlan_core::rulesync_team::locks::LockError;
    match answer {
        Ok(Ok(answer)) => MemberResponse::json(StatusCode::OK, answer),
        Ok(Err(LockError::Refused(refusal))) => {
            MemberResponse::problem(lock_status(refusal), refusal.sentence())
        }
        Ok(Err(LockError::Failed(error))) => {
            tracing::warn!(%error, "Team rule lock unavailable");
            MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE)
        }
        Err(error) => {
            tracing::warn!(%error, "Team rule lock stopped");
            MemberResponse::status(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// The status of a lock refusal: 403 for who asks, 404 for a page not
/// there, 409 for a page that moved on or a locks file that cannot be read,
/// 422 for the heading asked.
pub(crate) fn lock_status(refusal: wenlan_core::rulesync_team::locks::LockRefusal) -> StatusCode {
    use wenlan_core::rulesync_team::locks::LockRefusal;
    match refusal {
        LockRefusal::NotGovernor => StatusCode::FORBIDDEN,
        LockRefusal::NoRulesThere => StatusCode::NOT_FOUND,
        LockRefusal::Stale
        | LockRefusal::LocksUnreadable
        | LockRefusal::Repeated
        | LockRefusal::LockedTwice
        | LockRefusal::ChangedSince => StatusCode::CONFLICT,
        LockRefusal::NoHeading
        | LockRefusal::HeadingTooLong
        | LockRefusal::LooksLikeKey
        | LockRefusal::NotOnPage
        | LockRefusal::PageUnclear => StatusCode::UNPROCESSABLE_ENTITY,
    }
}

/// The team library could not be opened for a review: a server with no
/// team library has no offers (404, so the caller's own Wenlan lists none),
/// and a member it no longer counts is not an admin (403).
fn reader_refusal(error: LibraryError) -> MemberResponse {
    match error {
        LibraryError::Absent => MemberResponse::problem(StatusCode::NOT_FOUND, NO_TEAM_LIBRARY),
        LibraryError::Denied => MemberResponse::problem(StatusCode::FORBIDDEN, NOT_GOVERNOR),
        error => failure(error),
    }
}

/// A review or decision that did not happen, with a plain next step.
fn review_refusal(error: wenlan_core::rulesync_team::ReviewError) -> MemberResponse {
    use wenlan_core::error::WenlanError;
    use wenlan_core::rulesync_team::ReviewError;
    match error {
        ReviewError::Forbidden => MemberResponse::problem(StatusCode::FORBIDDEN, NOT_GOVERNOR),
        // The page holding the change has no approved version to change.
        ReviewError::NotConfigured => {
            MemberResponse::problem(StatusCode::CONFLICT, PAGE_UNREADABLE)
        }
        ReviewError::Failed(WenlanError::NotFound(_)) => {
            MemberResponse::problem(StatusCode::NOT_FOUND, NO_SUCH_CHANGE)
        }
        ReviewError::LockedRuleRemoved(_) => {
            MemberResponse::problem(StatusCode::CONFLICT, team_lock::LOCKED_RULE_REMOVED)
        }
        ReviewError::Failed(WenlanError::Conflict(reason)) => MemberResponse::problem(
            StatusCode::CONFLICT,
            if reason == team_lock::LOCKS_UNREADABLE {
                team_lock::LOCKS_UNREADABLE
            } else if reason.contains("already decided") {
                ALREADY_DECIDED
            } else {
                CHANGED_SINCE
            },
        ),
        ReviewError::Failed(WenlanError::Validation(reason)) => MemberResponse::problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            if reason.contains("password or key") || reason.contains("credential") {
                LOOKS_LIKE_KEY
            } else {
                NOT_ACCEPTABLE
            },
        ),
        ReviewError::Failed(error) => {
            tracing::warn!(%error, "Team Rules review unavailable");
            MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE)
        }
    }
}

/// 404 for a page (or offer) that is not there or may not be read, 409 when
/// the page's Rules changed since the member read them, 422 for a text that
/// cannot be offered; each with its code and a plain next step.
fn offer_reply(
    answer: Result<
        Result<TeamRulesOfferReceipt, wenlan_core::rulesync_team::OfferError>,
        tokio::task::JoinError,
    >,
) -> MemberResponse {
    use wenlan_core::rulesync_team::OfferError;
    match answer {
        Ok(Ok(receipt)) => MemberResponse::json(StatusCode::OK, receipt),
        Ok(Err(OfferError::Refused(refusal))) => {
            let status = match refusal.code {
                TeamRulesOfferCode::NotFound => StatusCode::NOT_FOUND,
                TeamRulesOfferCode::Stale => StatusCode::CONFLICT,
                TeamRulesOfferCode::SameText
                | TeamRulesOfferCode::LooksLikeKey
                | TeamRulesOfferCode::Unreadable
                | TeamRulesOfferCode::TooLarge => StatusCode::UNPROCESSABLE_ENTITY,
            };
            MemberResponse::json(status, refusal)
        }
        Ok(Err(OfferError::Failed(error))) => {
            tracing::warn!(%error, "Team Rules offer not recorded");
            MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE)
        }
        Err(error) => {
            tracing::warn!(%error, "Team Rules offer stopped");
            MemberResponse::status(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// A member offers a new copy of one of the skills the owner shares in a
/// place they may read (read access is enough), waiting for the owner's
/// decision (UX-SKILL-SHARE-4). As with Rules offers, a member key offers
/// as the person or, when the request says so, their AI tool; this route
/// and its withdraw route join the Rules offer routes as the only library
/// writes `require_member` lets a member key make. Tool keys are refused.
async fn offer_skill(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    Json(offer): Json<wenlan_types::team::TeamSkillOffer>,
) -> MemberResponse {
    let kind = match credential.kind() {
        team::CredentialKind::BrowserSession => version::AuthorKind::Person,
        team::CredentialKind::LegacyKey if offer.by_ai_tool => version::AuthorKind::Ai,
        team::CredentialKind::LegacyKey => version::AuthorKind::Person,
        team::CredentialKind::ToolKey => return failure(LibraryError::Denied),
    };
    let reader = match async { host(&state)?.reader(&state, &member).await }.await {
        Ok(reader) => reader,
        Err(error) => return failure(error),
    };
    let settings = state.settings_path.clone();
    let answer = tokio::task::spawn_blocking(move || {
        wenlan_core::rulesync_team::skills::offers::member_skill_offer(
            &settings, &reader, &offer, kind,
        )
    })
    .await;
    skill_offer_reply(answer)
}

/// A member takes back their own skill offer that still waits.
async fn withdraw_skill_offer(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    UrlPath(id): UrlPath<String>,
) -> MemberResponse {
    let reader = match async { host(&state)?.reader(&state, &member).await }.await {
        Ok(reader) => reader,
        Err(error) => return failure(error),
    };
    let settings = state.settings_path.clone();
    let answer = tokio::task::spawn_blocking(move || {
        wenlan_core::rulesync_team::skills::offers::member_withdraw_skill_offer(
            &settings, &reader, &id,
        )
    })
    .await;
    skill_offer_reply(answer)
}

/// 404 for a skill (or offer) that is not there or may not be read, 409
/// when the team's copy changed since the member received it, 422 for a
/// copy that cannot be offered; each with its code and a plain next step.
fn skill_offer_reply(
    answer: Result<
        Result<
            wenlan_types::team::TeamSkillOfferReceipt,
            wenlan_core::rulesync_team::skills::offers::SkillOfferError,
        >,
        tokio::task::JoinError,
    >,
) -> MemberResponse {
    use wenlan_core::rulesync_team::skills::offers::SkillOfferError;
    use wenlan_types::team::TeamSkillOfferCode;
    match answer {
        Ok(Ok(receipt)) => MemberResponse::json(StatusCode::OK, receipt),
        Ok(Err(SkillOfferError::Refused(refusal))) => {
            let status = match refusal.code {
                TeamSkillOfferCode::NotFound => StatusCode::NOT_FOUND,
                TeamSkillOfferCode::Stale => StatusCode::CONFLICT,
                _ => StatusCode::UNPROCESSABLE_ENTITY,
            };
            MemberResponse::json(status, refusal)
        }
        Ok(Err(SkillOfferError::Failed(error))) => {
            tracing::warn!(%error, "Team skill offer not recorded");
            MemberResponse::status(StatusCode::SERVICE_UNAVAILABLE)
        }
        Err(error) => {
            tracing::warn!(%error, "Team skill offer stopped");
            MemberResponse::status(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Whether `If-None-Match` names `tag` (or is `*`).
fn names_tag(headers: &HeaderMap, tag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(|named| named.trim().trim_start_matches("W/").trim_matches('"'))
        .any(|named| named == "*" || named == tag)
}

fn human(
    state: &TeamState,
    credential: &team::Credential,
    headers: &HeaderMap,
) -> Result<String, LibraryError> {
    if credential.kind() == team::CredentialKind::BrowserSession {
        if let Some(token) = crate::team_session::cookie_token(headers)
            .filter(|token| state.sessions.fresh(token, REVIEW_TTL))
        {
            return Ok(version::sha256_hex(token.as_bytes()));
        }
    }
    Err(LibraryError::Denied)
}

async fn preview(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    headers: HeaderMap,
    Json(draft): Json<TeamPublication>,
) -> MemberResponse {
    reply(
        async {
            let session = human(&state, &credential, &headers)?;
            let host = host(&state)?;
            host.migrate(&state).await?;
            host.preview(&member.id, &session, draft, Vec::new())
        }
        .await,
    )
}

async fn publish(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    headers: HeaderMap,
    Json(confirm): Json<TeamPublicationConfirm>,
) -> MemberResponse {
    reply(
        async {
            let session = human(&state, &credential, &headers)?;
            let host = host(&state)?;
            host.migrate(&state).await?;
            host.publish(&member.id, &session, &confirm.preview_id)
        }
        .await,
    )
}

async fn withdraw(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> MemberResponse {
    let result = async {
        human(&state, &credential, &headers)?;
        let host = host(&state)?;
        host.migrate(&state).await?;
        host.library.withdraw(&member.id, &id)
    }
    .await;
    match result {
        Ok(()) => MemberResponse::status(StatusCode::NO_CONTENT),
        Err(error) => failure(error),
    }
}

async fn create_group(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    headers: HeaderMap,
    Json(group): Json<TeamGroupCreate>,
) -> MemberResponse {
    reply(
        async {
            human(&state, &credential, &headers)?;
            let host = host(&state)?;
            host.migrate(&state).await?;
            host.library
                .create_group(&member.id, &group.name, group.restricted)
        }
        .await,
    )
}

async fn set_grant(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
    Json(grant): Json<TeamLibraryGrant>,
) -> MemberResponse {
    if human(&state, &credential, &headers).is_err() || member.role != TeamRole::Owner {
        return failure(LibraryError::Denied);
    }
    match team::set_library_access(&state.team_path, &member.id, &id, grant.access) {
        Ok(()) => MemberResponse::status(StatusCode::NO_CONTENT),
        Err(_) => MemberResponse::problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "The team member or grant is unavailable.",
        ),
    }
}

async fn issue_key(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    headers: HeaderMap,
    Json(key): Json<TeamToolKeyCreate>,
) -> MemberResponse {
    reply(
        async {
            human(&state, &credential, &headers)?;
            let host = host(&state)?;
            host.migrate(&state).await?;
            let library = host.library.reader(&member.id, key.space_id.as_deref())?;
            if key.space_id.is_none() && member.library_access().is_none() {
                return Err(LibraryError::Denied);
            }
            let scope = TeamToolScope {
                team_id: library.info().team.id,
                space_id: key.space_id,
            };
            let (id, secret) = team::issue_scoped_tool_key(
                &state.team_path,
                &member.id,
                &key.name,
                Some(scope.clone()),
            )?;
            Ok(TeamToolKeyReceipt {
                id,
                key: secret,
                scope,
            })
        }
        .await,
    )
}

async fn revoke_key(
    State(state): State<TeamState>,
    Extension(member): Extension<Member>,
    Extension(credential): Extension<team::Credential>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> MemberResponse {
    if let Err(error) = human(&state, &credential, &headers) {
        return failure(error);
    }
    match team::revoke_tool_key(&state.team_path, &member.id, &id) {
        Ok(()) => MemberResponse::status(StatusCode::NO_CONTENT),
        Err(_) => failure(LibraryError::Absent),
    }
}

pub(super) async fn serve_mcp(
    state: &TeamState,
    member: &Member,
    credential: &team::Credential,
    space: Option<&str>,
    req: Request,
) -> MemberResponse {
    let key_id = match credential {
        team::Credential::ToolKey { id } => Some(id),
        _ => None,
    };
    let bound = key_id
        .and_then(|id| member.keys.iter().find(|key| &key.id == id))
        .and_then(|key| key.scope.as_ref());
    let get_scope = async {
        let host = host(state)?;
        let reader = host.reader(state, member).await?;
        let pin = if let Some(pin) = bound.and_then(|binding| binding.space_id.as_deref()) {
            host.library.reader(&member.id, Some(pin))?;
            if space.is_some_and(|space| reader.space(space).as_deref() != Some(pin)) {
                return Err(LibraryError::Absent);
            }
            Some(pin.into())
        } else {
            match space {
                Some(space) => Some(reader.space(space).ok_or(LibraryError::Absent)?),
                None if member.library_access().is_some() => None,
                None => {
                    let info = reader.info();
                    let [group] = info.spaces.as_slice() else {
                        return Err(LibraryError::Denied);
                    };
                    Some(group.id.clone())
                }
            }
        };
        let rules = pin.as_deref().and_then(|pin| {
            let name = reader.migrated_space(pin)?;
            let (folder, access) = super::member_space_folder(state, member, name).ok()?;
            (team::hosted_space_id(&folder).as_deref() == Some(pin))
                .then(|| (name.to_owned(), access))
        });
        Ok::<_, LibraryError>((host, pin, rules))
    };
    let (host, pin, rules) = match get_scope.await {
        Ok(scope) => scope,
        Err(error) => return failure(error),
    };
    let service = {
        let mut services = host.mcp.lock().unwrap_or_else(|error| error.into_inner());
        let key = McpSessionKey {
            member: member.id.clone(),
            pin: pin.clone(),
            tool_key: key_id.cloned(),
            rules: rules.clone(),
        };
        match services.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.get().clone(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                use wenlan_mcp::serve::MigratedSpaceRules;
                use wenlan_mcp::tools::ToolProfile;
                let rules = if let Some((space, access)) = rules {
                    let daemon_client = match super::team_mcp_client(state) {
                        Ok(client) => client,
                        Err(_) => {
                            return crate::member_view::team::empty(
                                StatusCode::SERVICE_UNAVAILABLE,
                            );
                        }
                    };
                    Some(MigratedSpaceRules {
                        daemon_client,
                        space,
                        profile: match access {
                            TeamAccess::Read => ToolProfile::QueryOnly,
                            TeamAccess::Write => ToolProfile::WebWrite,
                        },
                    })
                } else {
                    None
                };
                let library = host.library.clone();
                let db = state.db.clone();
                let actor = member.id.clone();
                let scoped = pin.is_some();
                let lookup = Arc::new(move |call| {
                    let library = library.clone();
                    let db = db.clone();
                    let actor = actor.clone();
                    let pin = pin.clone();
                    Box::pin(async move {
                        let reader = tokio::task::spawn_blocking(move || {
                            library.reader(&actor, pin.as_deref())
                        })
                        .await
                        .map_err(|_| "The team library is unavailable.")?
                        .map_err(|_| "The team library is unavailable.")?;
                        let reader = reader
                            .for_tool(db.as_deref())
                            .await
                            .map_err(|_| "The team library is unavailable.")?;
                        read_tool(&reader, call)
                    }) as tools::ReadFuture
                });
                entry
                    .insert(wenlan_mcp::serve::team_library_service(
                        member.id.clone(),
                        scoped,
                        lookup,
                        rules,
                    ))
                    .clone()
            }
        }
    };
    crate::member_view::team::hosted_mcp(service, req).await
}

fn read_tool(reader: &Reader, call: tools::Read) -> Result<tools::Output, &'static str> {
    fn closed(error: LibraryError) -> &'static str {
        match error {
            LibraryError::Absent | LibraryError::Denied => "Team item not found.",
            _ => "The team library is unavailable.",
        }
    }

    let scope = |space: Option<String>| {
        if reader.is_pinned() {
            return Ok(None);
        }
        space
            .map(|space| reader.space(&space).ok_or("Team Space not found."))
            .transpose()
    };
    Ok(match call {
        tools::Read::Page(id) => tools::Output::Page(Box::new(reader.page(&id).map_err(closed)?)),
        tools::Read::Sources(id) => tools::Output::Sources(reader.sources(&id).map_err(closed)?),
        tools::Read::Pages {
            space,
            limit,
            offset,
        } => tools::Output::Pages(reader.pages(scope(space)?.as_deref(), limit, offset)),
        tools::Read::Recall {
            space,
            query,
            limit,
        } => tools::Output::Recall(reader.recall(scope(space)?.as_deref(), &query, limit)),
        tools::Read::Brief { space, topic } => tools::Output::Brief(Box::new(reader.brief(
            scope(space)?.as_deref(),
            topic.as_deref(),
            10,
        ))),
    })
}

pub(super) async fn legacy_inventory(
    host: &Host,
    state: &TeamState,
    member: &Member,
    space: &str,
    folder: &Path,
) -> MemberResponse {
    let result = async {
        let reader = host.reader(state, member).await?;
        let id = reader.space(space).ok_or(LibraryError::Absent)?;
        let mut list = wenlan_core::rulesync_team::hosted_file_list(
            &state.team_path,
            &state.settings_path,
            space,
            folder,
            wenlan_types::team::TeamAccess::Read,
            &team::SharedFolderPages::default(),
            &member.id,
        )?;
        list.files
            .extend(reader.legacy_paths(&id).map(str::to_owned));
        list.deleted_pages = reader.deleted_legacy_pages(&id);
        Ok(list)
    }
    .await;
    match result {
        Ok(list) => member_view::team::files(list),
        Err(error) => failure(error),
    }
}

pub(super) async fn legacy_download(
    host: &Host,
    state: &TeamState,
    member: &Member,
    space: &str,
    path: &str,
) -> MemberResponse {
    let result = async {
        let reader = host.reader(state, member).await?;
        let id = reader.space(space).ok_or(LibraryError::Absent)?;
        reader.legacy_file(&id, path).ok_or(LibraryError::Absent)
    }
    .await;
    match result {
        Ok(file) => member_view::team::markdown_download(file.into_bytes()),
        Err(error) => failure(error),
    }
}

/// The server-side counterpart of the owner's terminal approval. The same
/// person-key gate as other terminal writes authenticates this local path;
/// the public team listener never forwards it.
pub(super) async fn terminal(
    State(shared): State<crate::state::SharedState>,
    headers: HeaderMap,
    Json(action): Json<TeamTerminalAction>,
) -> Response {
    use std::sync::OnceLock;
    static HOST: OnceLock<Host> = OnceLock::new();

    if !matches!(
        crate::security::bind_scope_from_env(),
        crate::security::BindScope::Unset | crate::security::BindScope::Loopback
    ) || !crate::memory_routes::caller_is_person(&headers)
    {
        return MemberResponse::problem(
            StatusCode::FORBIDDEN,
            "Use the team host's own terminal to approve this publication.",
        )
        .into_response();
    }
    let team_path = team::team_path();
    // A team started on this computer before its starter was recorded as
    // owner (0.22.7 and earlier): the person at this terminal started it.
    if let Err(error) = super::own_started_team(&shared, &team_path).await {
        tracing::warn!(%error, "[team] the owner of the team started here was not recorded");
    }
    let host =
        HOST.get_or_init(|| Host::new(&team_path, wenlan_core::team_library::memories_enabled()));
    let db = shared.read().await.db.clone();
    let Some(db) = db else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let state = TeamState {
        team_path,
        db: Some(db.clone()),
        settings_path: wenlan_core::shared_space::settings_path(),
        library: None,
        daemon_url: String::new(),
        #[cfg(test)]
        in_process_daemon: { None },
        mcp: Arc::default(),
        sessions: Arc::default(),
        auth: Arc::default(),
        device: Arc::default(),
        cloud: None,
    };
    let result = terminal_action(host, &state, &db, action).await;
    let mut response = match result {
        Ok(result) => Json(result).into_response(),
        Err(error) => failure(error).into_response(),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Builds the personal publication draft used by both the CLI and the app.
/// The person gate is deliberately kept at the HTTP boundary: this helper
/// only reads the local database and has no publish capability.
pub(super) async fn draft(
    State(shared): State<crate::state::SharedState>,
    headers: HeaderMap,
    Query(query): Query<DraftQuery>,
) -> Response {
    let mut response = if !matches!(
        crate::security::bind_scope_from_env(),
        crate::security::BindScope::Unset | crate::security::BindScope::Loopback
    ) || !crate::memory_routes::caller_is_person(&headers)
    {
        MemberResponse::problem(
            StatusCode::FORBIDDEN,
            "Use the team host's own terminal to prepare this publication.",
        )
        .into_response()
    } else {
        let db = shared.read().await.db.clone();
        match db {
            Some(db) => match build_draft(&db, query.kind, &query.id).await {
                Ok(mut draft) => {
                    // The same switch the host's library publishes with, so
                    // the review never offers memories it would refuse.
                    draft.memories_shareable = wenlan_core::team_library::memories_enabled();
                    Json(draft).into_response()
                }
                Err(error) => draft_failure(query.kind, error).into_response(),
            },
            None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        }
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Lists the hosted library groups for the person who is choosing a team
/// destination. This is deliberately separate from `TeamStatus.everyone`,
/// whose legacy entries do not carry library-group IDs.
pub(super) async fn spaces(
    State(shared): State<crate::state::SharedState>,
    headers: HeaderMap,
) -> Response {
    person_read(
        &shared,
        &headers,
        "Use the team host's own terminal to read its Spaces.",
        |_, _, reader| Ok(Json(reader.info().spaces).into_response()),
    )
    .await
}

/// The Spaces kept only in this computer's team library and who can use
/// them, for `wenlan team status`. The person's own: `GET /api/team` answers
/// AI tools too and leaves these out.
pub(super) async fn reach(
    State(shared): State<crate::state::SharedState>,
    headers: HeaderMap,
) -> Response {
    person_read(
        &shared,
        &headers,
        "Use the team host's own terminal to read its Spaces.",
        |_, _, reader| Ok(Json(reader.reach()).into_response()),
    )
    .await
}

/// Where this computer's owner has sent one personal page or memory: each
/// live team copy with its destination and the time that version was sent.
pub(super) async fn sent(
    State(shared): State<crate::state::SharedState>,
    headers: HeaderMap,
    Query(query): Query<DraftQuery>,
) -> Response {
    if person_allowed(&headers) && !team::team_path().exists() {
        let mut response = Json(TeamSent::default()).into_response();
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return response;
    }
    person_read(
        &shared,
        &headers,
        "Use the team host's own computer to see what it sent.",
        move |host, state, reader| {
            let places = sent_places(host, &state.team_path, reader, query.kind, &query.id)?;
            Ok(Json(TeamSent { places }).into_response())
        },
    )
    .await
}

/// The live team copies of one personal original, newest send first.
pub(super) fn sent_places(
    host: &Host,
    team_path: &Path,
    reader: &Reader,
    kind: TeamItemKind,
    id: &str,
) -> Result<Vec<TeamSentPlace>, LibraryError> {
    let info = reader.info();
    let mut places: Vec<TeamSentPlace> = Vec::new();
    for (originals, receipt) in local_receipts(team_path)? {
        let same = originals
            .first()
            .is_some_and(|first| first.kind == kind && first.id == id);
        if !same || places.iter().any(|place| place.item_id == receipt.item_id) {
            continue;
        }
        let Some(item) = host.library.current(&receipt.item_id)? else {
            continue;
        };
        if item.team_id != info.team.id {
            continue;
        }
        // A copy in a Space this reader no longer sees is left out rather
        // than shown as sent to the whole team.
        let space = match item.space_id.as_ref() {
            None => None,
            Some(id) => match info.spaces.iter().find(|space| &space.id == id) {
                Some(space) => Some(space.clone()),
                None => continue,
            },
        };
        places.push(TeamSentPlace {
            item_id: item.item_id,
            team: info.team.clone(),
            space,
            published_at: item.published_at,
        });
    }
    places.sort_by(|a, b| b.published_at.cmp(&a.published_at));
    Ok(places)
}

fn person_allowed(headers: &HeaderMap) -> bool {
    matches!(
        crate::security::bind_scope_from_env(),
        crate::security::BindScope::Unset | crate::security::BindScope::Loopback
    ) && crate::memory_routes::caller_is_person(headers)
}

/// Runs a read for the person at this computer, as the team owner, on the
/// team this computer hosts. The caller has checked it is the person.
/// `None` without a database.
async fn owner_read<T>(
    shared: &crate::state::SharedState,
    read: impl FnOnce(&Host, &TeamState, &Reader) -> Result<T, LibraryError>,
) -> Option<Result<T, LibraryError>> {
    use std::sync::OnceLock;
    static HOST: OnceLock<Host> = OnceLock::new();

    let db = shared.read().await.db.clone()?;
    let team_path = team::team_path();
    let host =
        HOST.get_or_init(|| Host::new(&team_path, wenlan_core::team_library::memories_enabled()));
    let state = TeamState {
        team_path,
        db: Some(db),
        settings_path: wenlan_core::shared_space::settings_path(),
        library: None,
        daemon_url: String::new(),
        #[cfg(test)]
        in_process_daemon: { None },
        mcp: Arc::default(),
        sessions: Arc::default(),
        auth: Arc::default(),
        device: Arc::default(),
        cloud: None,
    };
    let result = async {
        let owner = host.library.owner()?;
        let file = team::read_team(&state.team_path)?;
        let member = file
            .members
            .iter()
            .find(|member| member.id == owner)
            .ok_or(LibraryError::Denied)?;
        host.migrate(&state).await?;
        let reader = host.library.reader(&member.id, None)?;
        read(host, &state, &reader)
    }
    .await;
    Some(result)
}

/// [`owner_read`] as a route's answer.
async fn person_read(
    shared: &crate::state::SharedState,
    headers: &HeaderMap,
    refusal: &'static str,
    read: impl FnOnce(&Host, &TeamState, &Reader) -> Result<Response, LibraryError>,
) -> Response {
    let mut response = if !person_allowed(headers) {
        MemberResponse::problem(StatusCode::FORBIDDEN, refusal).into_response()
    } else {
        match owner_read(shared, read).await {
            Some(Ok(response)) => response,
            Some(Err(error)) => failure(error).into_response(),
            None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        }
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The team this computer hosts, as its owner reads it: the Spaces and pages
/// that live only in the team library. Pages the host shares from its own
/// Spaces are left out, since its own lists already show them. `None` when
/// this computer hosts no team.
pub(super) async fn hosted_library(
    shared: &crate::state::SharedState,
    headers: &HeaderMap,
) -> Option<JoinedTeamLibrary> {
    if !person_allowed(headers) || !team::team_path().exists() {
        return None;
    }
    let read = owner_read(shared, |_, _, reader| {
        let info = reader.info();
        let pages: Vec<_> = reader
            .page_heads(None)
            .filter(|page| !reader.mirrors_host_page(&page.item_id))
            .cloned()
            .collect();
        let mut library = super::team_joined_library_ready(&info, &pages, false);
        if let JoinedTeamLibraryState::Ready { spaces, .. } = &mut library {
            spaces.retain(|space| {
                !space.pages.is_empty() || reader.migrated_space(&space.space.id).is_none()
            });
        }
        Ok(JoinedTeamLibrary {
            team: Some(info.team),
            library,
        })
    })
    .await?;
    match read {
        Ok(library) => Some(library),
        Err(LibraryError::Absent | LibraryError::Denied) => None,
        Err(error) => {
            tracing::warn!("the hosted team library could not be read: {error}");
            let team = team::read_team(&team::team_path())
                .ok()
                .and_then(|file| file.info())?;
            Some(JoinedTeamLibrary {
                team: Some(team),
                library: JoinedTeamLibraryState::Unreachable {
                    reason: "the hosted team library could not be read".into(),
                },
            })
        }
    }
}

/// One page of the team this computer hosts. `None` when `team_id` is another
/// team.
pub(super) async fn hosted_page(
    shared: &crate::state::SharedState,
    headers: &HeaderMap,
    team_id: &str,
    page_id: &str,
) -> Option<JoinedTeamPage> {
    if !person_allowed(headers) || !team::team_path().exists() {
        return None;
    }
    let read = owner_read(shared, |_, _, reader| {
        let info = reader.info();
        if info.team.id != team_id {
            return Ok(None);
        }
        let page = match reader.page(page_id) {
            Ok(page) => page,
            Err(LibraryError::Absent) => return Ok(Some(JoinedTeamPage::NotShared)),
            Err(error) => return Err(error),
        };
        let sources = reader.sources(page_id)?;
        Ok(Some(super::team_joined_page_ready(&info, page, sources)))
    })
    .await?;
    match read {
        Ok(page) => page,
        Err(error) => {
            tracing::warn!("a hosted team page could not be read: {error}");
            None
        }
    }
}

fn draft_failure(kind: TeamItemKind, error: LibraryError) -> MemberResponse {
    match error {
        LibraryError::Absent => {
            let message = match kind {
                TeamItemKind::Memory => "Personal memory not found.",
                TeamItemKind::Page => "page not found",
            };
            MemberResponse::problem(StatusCode::NOT_FOUND, message)
        }
        error => failure(error),
    }
}

pub(super) async fn build_draft(
    db: &wenlan_core::db::MemoryDB,
    kind: TeamItemKind,
    id: &str,
) -> Result<TeamDraft, LibraryError> {
    if !version::is_safe_id(id) {
        return Err(LibraryError::Invalid("Use a Wenlan item ID."));
    }
    match kind {
        TeamItemKind::Memory => {
            let memory = db
                .get_memory_detail(id)
                .await?
                .filter(|memory| memory.supersede_mode != "evicted" && !memory.pending_revision)
                .ok_or(LibraryError::Absent)?;
            Ok(TeamDraft {
                item: draft_memory(memory),
                sources: Vec::new(),
                omitted_sources: false,
                authorship: None,
                memories_shareable: false,
            })
        }
        TeamItemKind::Page => {
            let page = db.get_page(id).await?.ok_or(LibraryError::Absent)?;
            if page.status != "active" {
                return Err(LibraryError::Invalid("The personal page must be active."));
            }
            // The memories the page's Info lists: its live `cites` links.
            // The older `source_memory_ids` column can keep ids a rewrite
            // dropped, which made the review offer more memories than the
            // page says it is from.
            let mut source_ids: BTreeSet<String> = BTreeSet::new();
            let mut omitted_sources = false;
            for evidence in db.get_page_evidence(&page.id).await? {
                // A web page or file the page cites is not a personal memory:
                // it never counts toward the review or its cap.
                match evidence.locator {
                    Some(id) if evidence.source_kind == "memory" => {
                        source_ids.insert(id);
                    }
                    _ => omitted_sources = true,
                }
            }
            for citation in page
                .citations
                .iter()
                .filter(|citation| !citation.historical)
            {
                if citation.source_kind == "memory" {
                    let locator = citation
                        .locator
                        .strip_prefix("wenlan:")
                        .unwrap_or(&citation.locator);
                    let source_id = locator.split_once('@').map_or(locator, |(id, _)| id);
                    if !source_ids.contains(source_id) {
                        omitted_sources = true;
                    }
                } else {
                    omitted_sources = true;
                }
            }
            if source_ids.len() > 32 {
                return Err(LibraryError::Invalid(
                    "This page has more than 32 personal sources. Review a shorter draft.",
                ));
            }
            let mut sources = Vec::new();
            for source_id in source_ids {
                if version::is_safe_id(&source_id) {
                    if let Some(memory) = db.get_memory_detail(&source_id).await?.filter(|memory| {
                        memory.supersede_mode != "evicted" && !memory.pending_revision
                    }) {
                        sources.push(draft_memory(memory));
                        continue;
                    }
                }
                omitted_sources = true;
            }
            let authorship = match page.creation_kind.as_str() {
                "authored" if page.user_edited => Some(TeamAuthorship::Human),
                "distilled" => Some(TeamAuthorship::Ai),
                _ => None,
            };
            Ok(TeamDraft {
                item: TeamDraftOriginal {
                    original: TeamOriginal {
                        kind: TeamItemKind::Page,
                        id: page.id,
                        revision: page.version,
                    },
                    text: TeamText {
                        title: page.title,
                        body: wenlan_core::team_library::draft_page_body(&page.content),
                    },
                },
                sources,
                omitted_sources,
                authorship,
                memories_shareable: false,
            })
        }
    }
}

fn draft_memory(memory: wenlan_types::memory::MemoryItem) -> TeamDraftOriginal {
    TeamDraftOriginal {
        original: TeamOriginal {
            kind: TeamItemKind::Memory,
            id: memory.source_id,
            revision: memory.version,
        },
        text: TeamText {
            title: memory.title,
            body: memory.content,
        },
    }
}

/// The CreateSpace reply when the Space's Rules pages could not be made.
pub(super) const RULES_LATER: &str =
    "The Space was created. Its Rules page will be made when the first change to it is proposed.";

pub(super) async fn terminal_action(
    host: &Host,
    state: &TeamState,
    db: &wenlan_core::db::MemoryDB,
    action: TeamTerminalAction,
) -> Result<TeamTerminalReply, LibraryError> {
    const SESSION: &str = "local-terminal";
    let owner = host.library.owner()?;
    host.migrate(state).await?;
    match action {
        TeamTerminalAction::Preview { draft, originals } => {
            if originals.len() != draft.memories.len() + 1
                || originals
                    .first()
                    .is_none_or(|original| original.kind != draft.kind)
                || originals
                    .iter()
                    .skip(1)
                    .any(|source| source.kind != TeamItemKind::Memory)
            {
                return Err(LibraryError::Invalid(
                    "Review the original item and selected personal sources.",
                ));
            }
            check_originals(db, &originals).await?;
            let mut draft = draft;
            if draft.item_id.is_none() {
                // Sending the same personal page to the same destination
                // again revises the team copy; it never adds a second one.
                if let Some(item) =
                    earlier_publication(host, &state.team_path, &originals[0], &draft)?
                {
                    draft.item_id = Some(item.item_id);
                    draft.expected_revision = Some(item.revision);
                }
            }
            let preview = host.preview(&owner, SESSION, draft, originals)?;
            Ok(TeamTerminalReply::Preview {
                preview: Box::new(preview),
            })
        }
        TeamTerminalAction::Publish { preview_id } => {
            let originals = host
                .previews
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .get(&preview_id)
                .filter(|entry| entry.member == owner && entry.session == SESSION)
                .map(|entry| entry.originals.clone())
                .unwrap_or_default();
            check_originals(db, &originals).await?;
            let receipt = host.publish(&owner, SESSION, &preview_id)?;
            if !originals.is_empty() {
                if let Err(error) =
                    save_local_receipt(&state.team_path, &preview_id, &originals, &receipt)
                {
                    tracing::warn!(%error, "Publication succeeded but its personal link could not be saved");
                }
            }
            Ok(TeamTerminalReply::Published { receipt })
        }
        TeamTerminalAction::Withdraw { item_id } => {
            host.library.withdraw(&owner, &item_id)?;
            Ok(TeamTerminalReply::Done)
        }
        TeamTerminalAction::CreateSpace { name, restricted } => {
            let space = host.library.create_group(&owner, &name, restricted)?;
            // After create_group has released the team lock: seeding takes
            // the shared grant lock on the same file.
            let settings = state.settings_path.clone();
            let group = space.name.clone();
            let made = tokio::task::spawn_blocking(move || {
                wenlan_core::rulesync_team::ensure_library_masters(&settings, &group)
            })
            .await
            .map_err(|error| wenlan_core::error::WenlanError::Generic(error.to_string()))
            .and_then(|made| made);
            let rules_note = made.err().map(|error| {
                tracing::warn!(%error, "[team] the new Space's Rules pages were not made");
                RULES_LATER.to_string()
            });
            Ok(TeamTerminalReply::Space { space, rules_note })
        }
        TeamTerminalAction::SetGrant { member_id, access } => {
            team::set_library_access(&state.team_path, &owner, &member_id, access).map_err(
                |error| match error {
                    // The owner has fixed access: a refusal, not a storage fault.
                    wenlan_core::error::WenlanError::Validation(reason)
                        if reason.contains("fixed team access") =>
                    {
                        LibraryError::Invalid(
                            "The owner can use everything already, so grant cannot change it.",
                        )
                    }
                    error => error.into(),
                },
            )?;
            Ok(TeamTerminalReply::Done)
        }
    }
}

async fn check_originals(
    db: &wenlan_core::db::MemoryDB,
    originals: &[TeamOriginal],
) -> Result<(), LibraryError> {
    use std::collections::HashSet;
    let mut seen = HashSet::new();
    for original in originals {
        if !seen.insert(&original.id) {
            return Err(LibraryError::Invalid(
                "A personal source was selected more than once.",
            ));
        }
        let revision = match original.kind {
            TeamItemKind::Page => db
                .get_page(&original.id)
                .await?
                .filter(|page| page.status == "active")
                .map(|page| page.version),
            TeamItemKind::Memory => db
                .get_memory_detail(&original.id)
                .await?
                .filter(|memory| memory.supersede_mode != "evicted" && !memory.pending_revision)
                .map(|memory| memory.version),
        };
        if revision != Some(original.revision) {
            return Err(LibraryError::Conflict(
                "A personal original changed. Prepare and review a new publication.",
            ));
        }
    }
    Ok(())
}

/// The live team item this personal original was last published as, at the
/// draft's destination, read from the receipts `save_local_receipt` keeps.
fn earlier_publication(
    host: &Host,
    team_path: &Path,
    original: &TeamOriginal,
    draft: &TeamPublication,
) -> Result<Option<TeamItem>, LibraryError> {
    let mut found: Option<TeamItem> = None;
    for (originals, receipt) in local_receipts(team_path)? {
        let same_original = originals
            .first()
            .is_some_and(|first| first.kind == original.kind && first.id == original.id);
        if !same_original
            || found
                .as_ref()
                .is_some_and(|item| item.item_id == receipt.item_id)
        {
            continue;
        }
        let Some(item) = host.library.current(&receipt.item_id)? else {
            continue;
        };
        if item.team_id != receipt.team_id
            || item.kind != draft.kind
            || item.space_id != draft.space_id
        {
            continue;
        }
        // Two live copies can exist from before this fix; revise the newest.
        if found
            .as_ref()
            .is_none_or(|best| item.published_at > best.published_at)
        {
            found = Some(item);
        }
    }
    Ok(found)
}

/// The personal links `save_local_receipt` keeps: which personal originals
/// each publication was made from. Unreadable files are skipped.
fn local_receipts(
    team_path: &Path,
) -> Result<Vec<(Vec<TeamOriginal>, TeamPublicationReceipt)>, LibraryError> {
    let Some(root) = team_path
        .parent()
        .map(|dir| dir.join("personal-publications"))
    else {
        return Ok(Vec::new());
    };
    let entries = match std::fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    Ok(entries
        .flatten()
        .filter_map(|entry| std::fs::read(entry.path()).ok())
        .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
        .collect())
}

fn save_local_receipt(
    team_path: &Path,
    id: &str,
    originals: &[TeamOriginal],
    receipt: &TeamPublicationReceipt,
) -> Result<(), LibraryError> {
    let root = team_path
        .parent()
        .ok_or(LibraryError::Absent)?
        .join("personal-publications");
    std::fs::create_dir_all(&root)?;
    let file = tempfile::NamedTempFile::new_in(&root)?;
    serde_json::to_writer(file.as_file(), &(originals, receipt))
        .map_err(wenlan_core::error::WenlanError::from)?;
    file.as_file().sync_all()?;
    file.persist(root.join(format!("{id}.json")))
        .map_err(|error| error.error)?;
    Ok(())
}
