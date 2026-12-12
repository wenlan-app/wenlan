// SPDX-License-Identifier: Apache-2.0
//! The team host's own review of the Rules pages it keeps: the team-wide
//! page (`everyone`) and each Space's page. These routes answer on the
//! host's loopback daemon only, to the person using it; the team listener
//! never serves them, and no MCP tool calls them. The person may also share
//! one group of their own rules onto one of these pages, and take it back:
//! one yes proposes and accepts the change together.

use std::collections::BTreeMap;
use std::path::Path as FilePath;

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use wenlan_core::error::WenlanError;
use wenlan_core::rulesync_team;
use wenlan_core::shared_space;
use wenlan_types::team::{
    TeamRulesDecisionRequest, TeamRulesEverywhereAnswer, TeamRulesEverywhereRequest,
    TeamRulesHostDecision, TeamRulesHostProposal, TeamRulesHostProposeRequest,
    TeamRulesOfferAnswer, TeamRulesOfferRequest, TeamRulesOfferWithdrawRequest, TeamRulesPlace,
    TeamRulesReceived, TeamRulesShareRequest, TeamRulesShared, TeamRulesSharedScope, TeamSkillHeld,
};

use crate::error::ServerError;
use crate::state::SharedState;

pub(super) const ON_THE_HOST: &str =
    "This team's Rules are kept on the team host. Propose and decide on the team host.";

/// The refusal to an AI tool, or to any caller but the person.
const ONLY_THE_PERSON: &str =
    "only the person using the daemon on this computer can review the team's Rules";

async fn host_person(headers: &HeaderMap) -> Result<(), ServerError> {
    if crate::rulesync_routes::require_local_person(headers).is_err() {
        return Err(ServerError::ValidationError(ONLY_THE_PERSON.into()));
    }
    crate::repo_wiki_routes::require_project_review(headers)?;
    if super::managed_elsewhere().await?.is_some() {
        return Err(ServerError::ValidationError(ON_THE_HOST.into()));
    }
    Ok(())
}

/// A refusal with a stable `code` beside the sentence, so a screen can say
/// it in the person's language. The CLI and AI tools read `error` as usual.
pub(super) fn coded(status: StatusCode, code: &str, message: impl Into<String>) -> ServerError {
    ServerError::Structured {
        status,
        body: serde_json::json!({ "error": message.into(), "code": code }),
    }
}

/// [`host_person`], with its refusals coded for the share screens.
pub(super) async fn share_person(headers: &HeaderMap) -> Result<(), ServerError> {
    host_person(headers).await.map_err(|error| match error {
        ServerError::ValidationError(message) if message == ONLY_THE_PERSON => {
            coded(StatusCode::UNPROCESSABLE_ENTITY, "only_person", message)
        }
        ServerError::ValidationError(message) if message == ON_THE_HOST => {
            coded(StatusCode::UNPROCESSABLE_ENTITY, "on_the_host", message)
        }
        ServerError::Conflict(message) => coded(StatusCode::CONFLICT, "sync_off", message),
        error => error,
    })
}

/// GET /api/team/rules/shared — the approved text of each Rules page this
/// host keeps, for the share picker and the team tiles.
pub(super) async fn shared(headers: HeaderMap) -> Result<Json<TeamRulesShared>, ServerError> {
    share_person(&headers).await?;
    tokio::task::spawn_blocking(|| {
        // The person's own rules say what a share again would replace,
        // read without waiting on an apply that holds them; when they cannot
        // be read, the team's Rules still show and a replace waits for a
        // read that has them.
        let own = crate::rulesync_routes::own_shared_rules_now().unwrap_or_default();
        shared_at(&shared_space::settings_path(), &own)
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
}

/// The refusal of the received Rules to an AI tool, or any caller but the
/// person.
const ONLY_THE_PERSON_RECEIVED: &str =
    "only the person using the daemon on this computer can see the team Rules it received";

/// GET /api/team/rules/received — on a teammate's computer: the team Rules
/// it last received from each team it is on, where each page applies,
/// whether each team's Everywhere rules are switched off here, and whether
/// tool sync is off (then nothing reaches the AI tools' files).
pub(super) async fn received(headers: HeaderMap) -> Result<Json<TeamRulesReceived>, ServerError> {
    if crate::rulesync_routes::require_local_person(&headers).is_err() {
        return Err(ServerError::ValidationError(
            ONLY_THE_PERSON_RECEIVED.into(),
        ));
    }
    tokio::task::spawn_blocking(|| {
        let settings = shared_space::settings_path();
        let mut received =
            shared_space::received_rules_at(&settings, &crate::rulesync_checkout::repos_here())?;
        received.hosts_team = hosts_here(&settings);
        received.tool_sync_off = !wenlan_core::rulesync_personal::enabled();
        mark_held(
            &mut received,
            &crate::rulesync_routes::team_skills_held(),
            &crate::rulesync_checkout::team_skills_held_here(),
        );
        Ok::<_, WenlanError>(received)
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(ServerError::from)
}

/// Marks each received skill with why it is not put where it applies, as
/// the last sync found: `everywhere` in the AI tools, `project` by the
/// repository a Space's skill goes to. A team whose Everywhere switch is
/// off here sent nothing to hold back.
pub(super) fn mark_held(
    received: &mut TeamRulesReceived,
    everywhere: &BTreeMap<String, TeamSkillHeld>,
    project: &BTreeMap<String, BTreeMap<String, TeamSkillHeld>>,
) {
    for team in &mut received.teams {
        let off = team.everywhere_off;
        for skill in &mut team.skills {
            skill.held = match skill.place {
                TeamRulesPlace::Everywhere if off => None,
                TeamRulesPlace::Everywhere => everywhere.get(&skill.name).copied(),
                TeamRulesPlace::Project { .. } => skill
                    .repo_id
                    .as_ref()
                    .and_then(|repo| project.get(repo))
                    .and_then(|held| held.get(&skill.name))
                    .copied(),
            };
        }
    }
}

/// The refusal of the Everywhere switch to an AI tool, or any caller but
/// the person.
const ONLY_THE_PERSON_EVERYWHERE: &str =
    "only the person using the daemon on this computer can switch a team's Everywhere rules";

/// PUT /api/team/rules/everywhere — on a teammate's computer: keeps one
/// team's Everywhere rules in this computer's AI tools' files, or out of
/// them (UX-RULE-SHARE-3). They stay received and listed either way; the
/// next delivery round adds or removes the team's part. The rules the team
/// locked stay in either way, and the answer says how many
/// (UX-RULE-SHARE-9). Tool sync is never
/// turned on here.
pub(super) async fn everywhere(
    headers: HeaderMap,
    Json(request): Json<TeamRulesEverywhereRequest>,
) -> Result<Json<TeamRulesEverywhereAnswer>, ServerError> {
    if crate::rulesync_routes::require_local_person(&headers).is_err() {
        return Err(ServerError::ValidationError(
            ONLY_THE_PERSON_EVERYWHERE.into(),
        ));
    }
    tokio::task::spawn_blocking(move || {
        everywhere_at(&shared_space::settings_path(), &request).map(|mut answer| {
            answer.tool_sync_off = !wenlan_core::rulesync_personal::enabled();
            answer
        })
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(ServerError::from)
}

pub(super) fn everywhere_at(
    settings: &FilePath,
    request: &TeamRulesEverywhereRequest,
) -> Result<TeamRulesEverywhereAnswer, WenlanError> {
    let switched = shared_space::set_everywhere(settings, request.team.as_deref(), request.on)?;
    // The switch is already saved: a count that cannot be read says none
    // rather than failing the change.
    let locked_stay = shared_space::locked_everywhere_count(settings, &switched.url)
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "[team rules] locked rules could not be counted");
            0
        });
    Ok(TeamRulesEverywhereAnswer {
        team: switched.team,
        url: switched.url,
        on: switched.on,
        tool_sync_off: false,
        locked_stay,
    })
}

/// POST /api/team/rules/offer — on a teammate's computer: offers the whole
/// new text of one of a team's Rules pages to the team's owner or an admin,
/// with this computer's member key. The person or their AI tool may send
/// it: it changes nothing until the owner or an admin accepts
/// (UX-RULE-SHARE-5). A request that is not the person's own goes as their
/// AI tool, and the owner or admin sees it so. Tool sync need not be on. On the computer that hosts the team the
/// Rules change there instead.
pub(super) async fn offer(
    headers: HeaderMap,
    Json(request): Json<TeamRulesOfferRequest>,
) -> Result<Json<TeamRulesOfferAnswer>, ServerError> {
    let by_ai_tool = crate::rulesync_routes::require_local_person(&headers).is_err();
    let settings = shared_space::settings_path();
    let answer = shared_space::offer_team_rules(
        &settings,
        request.team.as_deref(),
        &request.space,
        &request.markdown,
        by_ai_tool,
    )
    .await;
    offer_answer(settings, answer).await
}

/// POST /api/team/rules/offer/{id}/withdraw — on a teammate's computer:
/// takes back the member's own offer that still waits for the owner.
pub(super) async fn withdraw_offer(
    headers: HeaderMap,
    Path(id): Path<String>,
    request: Option<Json<TeamRulesOfferWithdrawRequest>>,
) -> Result<Json<TeamRulesOfferAnswer>, ServerError> {
    let by_ai_tool = crate::rulesync_routes::require_local_person(&headers).is_err();
    let team = request.and_then(|Json(request)| request.team);
    let settings = shared_space::settings_path();
    let answer =
        shared_space::withdraw_team_offer(&settings, team.as_deref(), &id, by_ai_tool).await;
    offer_answer(settings, answer).await
}

/// An offer's answer. The core refuses an offer to the team this computer
/// hosts; a host that is also on another team offers there. A host on no
/// other team is told its Rules change here (by `propose`), even when its
/// team list names no team yet.
async fn offer_answer(
    settings: std::path::PathBuf,
    answer: Result<TeamRulesOfferAnswer, WenlanError>,
) -> Result<Json<TeamRulesOfferAnswer>, ServerError> {
    let error = match answer {
        Ok(answer) => return Ok(Json(answer)),
        Err(error) => error,
    };
    let on_no_team = matches!(
        &error,
        WenlanError::Validation(reason) if reason == wenlan_types::team::team_choice::ON_NO_TEAM
    );
    if on_no_team
        && tokio::task::spawn_blocking(move || hosts_here(&settings))
            .await
            .map_err(|error| ServerError::Internal(error.to_string()))?
    {
        return Err(ServerError::ValidationError(
            shared_space::OFFER_ON_THE_HOST.into(),
        ));
    }
    Err(ServerError::from(error))
}

/// Whether this computer is a team's server: it then has no membership of
/// its own team to receive Rules through.
pub(super) fn hosts_here(settings: &FilePath) -> bool {
    let hosted = wenlan_core::team::hosted_spaces(settings).map(|spaces| spaces.len());
    match (
        wenlan_core::team::read_team(&wenlan_core::team::team_path()),
        hosted,
    ) {
        (Ok(file), Ok(hosted)) => super::hosts_a_team(&file, hosted),
        (Err(error), _) | (_, Err(error)) => {
            tracing::warn!(%error, "Cannot tell whether this computer hosts a team");
            false
        }
    }
}

/// POST /api/team/rules/share — shares one group of the person's own rules.
pub(super) async fn share(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<TeamRulesShareRequest>,
) -> Result<Json<TeamRulesHostDecision>, ServerError> {
    share_person(&headers).await?;
    let settings = shared_space::settings_path();
    let decision = tokio::task::spawn_blocking({
        let settings = settings.clone();
        move || {
            let own = crate::rulesync_routes::own_rules()
                .map_err(|error| ServerError::Internal(format!("{error:#}")))?;
            share_own_at(&settings, &own.shared, &own.tools, &request)
        }
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))??;
    let (db, root) = delivery_targets(&state).await;
    Ok(Json(
        deliver(decision, settings, db.as_deref(), root.as_deref()).await,
    ))
}

/// POST /api/team/rules/unshare — takes a shared group back off a page.
pub(super) async fn unshare(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<TeamRulesShareRequest>,
) -> Result<Json<TeamRulesHostDecision>, ServerError> {
    share_person(&headers).await?;
    let settings = shared_space::settings_path();
    let decision = tokio::task::spawn_blocking({
        let settings = settings.clone();
        move || unshare_at(&settings, &request)
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))??;
    let (db, root) = delivery_targets(&state).await;
    Ok(Json(
        deliver(decision, settings, db.as_deref(), root.as_deref()).await,
    ))
}

async fn delivery_targets(
    state: &SharedState,
) -> (
    Option<std::sync::Arc<wenlan_core::db::MemoryDB>>,
    Option<std::path::PathBuf>,
) {
    let db = state.read().await.db.clone();
    let root = crate::repo_wiki_routes::page_root_of(state).await;
    (db, root)
}

/// The team's Rules for the share picker, with what sharing each of the
/// person's own rules (`personal`) again would replace there.
pub(super) fn shared_at(
    settings: &FilePath,
    personal: &str,
) -> Result<TeamRulesShared, ServerError> {
    let rules = rulesync_team::host_shared_rules(settings)
        .map_err(crate::repo_wiki_routes::team_rule_error)?;
    Ok(TeamRulesShared {
        team: rules.team,
        locks_unreadable: rules.locks_unreadable,
        scopes: rules
            .scopes
            .into_iter()
            .map(|scope| TeamRulesSharedScope {
                replacing: rulesync_team::replace::replacing(&scope, personal),
                space: scope.space,
                markdown: scope.markdown,
                head: scope.head,
                unreadable: scope.unreadable,
                locked: scope.locked,
                inactive: scope.inactive,
            })
            .collect(),
    })
}

pub(super) fn share_at(
    settings: &FilePath,
    personal: &str,
    request: &TeamRulesShareRequest,
) -> Result<TeamRulesHostDecision, ServerError> {
    // The person's yes covers the text they saw; a share that names none
    // shares nothing.
    let Some(seen_text) = request.text.as_deref() else {
        return Err(coded(
            StatusCode::UNPROCESSABLE_ENTITY,
            "text_missing",
            "A share must name the rule's text as you saw it. Open your rules again, then share the rule from its tile.",
        ));
    };
    rulesync_team::share_rule_group(
        settings,
        &request.space,
        &request.heading,
        personal,
        request.head.as_deref(),
        seen_text,
    )
    .map_err(|error| share_error(settings, &request.space, error))
}

/// [`share_at`] for the person's own rules: a rule kept only in some tools'
/// own lines (`tools`, by display name) is refused with the step that makes
/// it a rule every tool uses, not as missing.
pub(super) fn share_own_at(
    settings: &FilePath,
    shared: &str,
    tools: &[(&str, String)],
    request: &TeamRulesShareRequest,
) -> Result<TeamRulesHostDecision, ServerError> {
    if !rulesync_team::has_rule_group(shared, &request.heading) {
        let only_in: Vec<&str> = tools
            .iter()
            .filter(|(_, text)| rulesync_team::has_rule_group(text, &request.heading))
            .map(|(tool, _)| *tool)
            .collect();
        if !only_in.is_empty() {
            return Err(coded(
                StatusCode::UNPROCESSABLE_ENTITY,
                "only_in_a_tool",
                rulesync_team::only_in_tools_sentence(&request.heading, &only_in),
            ));
        }
    }
    share_at(settings, shared, request)
}

pub(super) fn unshare_at(
    settings: &FilePath,
    request: &TeamRulesShareRequest,
) -> Result<TeamRulesHostDecision, ServerError> {
    rulesync_team::unshare_rule_group(
        settings,
        &request.space,
        &request.heading,
        request.head.as_deref(),
    )
    .map_err(|error| share_error(settings, &request.space, error))
}

fn share_error(settings: &FilePath, space: &str, error: rulesync_team::ShareError) -> ServerError {
    match error {
        rulesync_team::ShareError::Refused { refusal, message } => {
            let status = if refusal.is_conflict() {
                StatusCode::CONFLICT
            } else {
                StatusCode::UNPROCESSABLE_ENTITY
            };
            coded(status, refusal.code(), message)
        }
        rulesync_team::ShareError::Review(rulesync_team::ReviewError::NotConfigured) => {
            let waits = !rulesync_team::name_looks_secret(space)
                && wenlan_core::team::hosted_folder(settings, space)
                    .is_ok_and(|folder| folder.is_some());
            coded(
                StatusCode::NOT_FOUND,
                if waits {
                    "no_rules_yet"
                } else {
                    "not_team_space"
                },
                no_rules_for(settings, space),
            )
        }
        rulesync_team::ShareError::Review(error) => {
            crate::repo_wiki_routes::team_rule_error(error).into()
        }
    }
}

/// The person check before deciding offered changes, on the team host or
/// on a computer that decides for a team hosted elsewhere (its owner
/// manages it from here, or the owner made this person an admin). Only the
/// person's own request is taken: the member key then goes to the team
/// server for them, and the server asks again whether they may decide. The
/// host's own pages also need tool sync on, as [`host_person`] says.
fn decider_person(headers: &HeaderMap, hosting: bool) -> Result<(), ServerError> {
    use crate::security::BindScope;
    if !matches!(
        crate::security::bind_scope_from_env(),
        BindScope::Unset | BindScope::Loopback
    ) {
        return Err(ServerError::ValidationError(
            DECIDED_ON_THIS_COMPUTER_ONLY.into(),
        ));
    }
    if crate::rulesync_routes::require_local_person(headers).is_err() {
        return Err(ServerError::ValidationError(ONLY_THE_PERSON.into()));
    }
    if hosting {
        crate::repo_wiki_routes::require_project_review(headers)?;
    }
    Ok(())
}

/// The refusal on a Wenlan that listens beyond this computer
/// (`WENLAN_BIND_ADDR`): no caller there counts as the person.
const DECIDED_ON_THIS_COMPUTER_ONLY: &str = "This Wenlan listens beyond this computer \
     (WENLAN_BIND_ADDR), so nobody can decide offered changes to the team's rules through it. \
     The owner or an admin decides them from a Wenlan that listens on this computer only.";

/// Whether this computer is a team's server.
async fn hosting_here(settings: std::path::PathBuf) -> Result<bool, ServerError> {
    super::blocking(move || Ok(hosts_here(&settings))).await
}

/// Whether this computer decides for a team hosted elsewhere.
async fn decides_elsewhere(settings: std::path::PathBuf) -> Result<bool, ServerError> {
    super::blocking(move || shared_space::decides_elsewhere(&settings)).await
}

/// POST /api/team/rules/proposals — the changes waiting for the person to
/// decide: on the team host, its own pages; on a computer whose person owns
/// or is an admin of a team hosted elsewhere, that team's pages they may
/// read, from its server. A computer that is both shows both.
pub(super) async fn proposals(
    headers: HeaderMap,
) -> Result<Json<Vec<TeamRulesHostProposal>>, ServerError> {
    let settings = shared_space::settings_path();
    let hosting = hosting_here(settings.clone()).await?;
    decider_person(&headers, hosting)?;
    if !hosting && !decides_elsewhere(settings.clone()).await? {
        // Neither: the answer this computer always gave.
        host_person(&headers).await?;
        return super::blocking(move || proposals_at(&settings))
            .await
            .map(Json);
    }
    let mut all = if hosting {
        let settings = settings.clone();
        super::blocking(move || proposals_at(&settings)).await?
    } else {
        Vec::new()
    };
    let mut refused = None;
    let mut answered = hosting;
    for answer in shared_space::governed_proposals(&settings).await? {
        match answer {
            Ok(list) => {
                answered = true;
                all.extend(list);
            }
            Err(error) => {
                tracing::warn!(%error, "[team rules] a team's waiting changes were not read");
                refused.get_or_insert(error);
            }
        }
    }
    // Only when no list came back at all is the reason the answer; a team
    // that answered still shows its changes.
    if let (false, Some(error)) = (answered, refused) {
        return Err(error.into());
    }
    all.sort_by(|a, b| {
        (&a.proposal.proposed_at, &a.proposal.id).cmp(&(&b.proposal.proposed_at, &b.proposal.id))
    });
    Ok(Json(all))
}

/// POST /api/team/rules/propose
pub(super) async fn propose(
    headers: HeaderMap,
    Json(request): Json<TeamRulesHostProposeRequest>,
) -> Result<Json<String>, ServerError> {
    host_person(&headers).await?;
    super::blocking(move || propose_at(&shared_space::settings_path(), &request))
        .await
        .map(Json)
}

/// POST /api/team/rules/proposals/{id}/decision — the person accepts a
/// waiting change or sets it aside: on the team host's own pages, or, with
/// the member key, on a team hosted elsewhere whose owner or admin they
/// are, where it is recorded as theirs. Either way an accept then updates
/// this computer's tool files.
pub(super) async fn decide(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(request): Json<TeamRulesDecisionRequest>,
) -> Result<Json<TeamRulesHostDecision>, ServerError> {
    let settings = shared_space::settings_path();
    let hosting = hosting_here(settings.clone()).await?;
    decider_person(&headers, hosting)?;
    let elsewhere = decides_elsewhere(settings.clone()).await?;
    if !hosting && !elsewhere {
        host_person(&headers).await?;
    }
    let db = state.read().await.db.clone();
    let root = crate::repo_wiki_routes::page_root_of(&state).await;
    if hosting || !elsewhere {
        match decide_and_deliver(
            settings.clone(),
            id.clone(),
            request.accept,
            db.as_deref(),
            root.as_deref(),
        )
        .await
        {
            Err(ServerError::NotFound(_)) if elsewhere => {}
            decided => return decided.map(Json),
        }
    }
    let Some(mut decision) = shared_space::decide_governed(&settings, &id, request.accept).await?
    else {
        return Err(ServerError::NotFound(NO_WAITING_CHANGE.into()));
    };
    // The note was the team server's, about its own repositories; this
    // computer says only whether its own tool files were updated.
    decision.note = None;
    if !decision.accepted {
        return Ok(Json(decision));
    }
    let tool_files = match db.as_deref() {
        Some(db) => crate::skill_grow::sync_rules_files_reporting(db, root.as_deref()).await,
        None => crate::skill_grow::ToolFiles::NotUpdated(NO_DATABASE.into()),
    };
    decision.note = match tool_files {
        crate::skill_grow::ToolFiles::Updated => None,
        crate::skill_grow::ToolFiles::NeedsAttention => Some(NEEDS_ATTENTION.into()),
        crate::skill_grow::ToolFiles::NotUpdated(reason) => {
            Some(format!("{NOT_DELIVERED}{reason}"))
        }
    };
    Ok(Json(decision))
}

// ── Locking a team rule, for safety or permissions ─────────────────────

/// The person check before a lock or an unlock, on the team host or on a
/// computer whose person owns or is an admin of a team hosted elsewhere.
/// Only the person's own request is taken: no AI tool, and no Wenlan that
/// listens beyond this computer. The member key then goes to the team
/// server for them, and the server asks again whether they may lock.
fn locker_person(headers: &HeaderMap) -> Result<(), ServerError> {
    use crate::security::BindScope;
    use wenlan_types::team::team_lock::ONLY_THE_PERSON;
    if !matches!(
        crate::security::bind_scope_from_env(),
        BindScope::Unset | BindScope::Loopback
    ) {
        return Err(coded(
            StatusCode::UNPROCESSABLE_ENTITY,
            "beyond_this_computer",
            LOCKED_ON_THIS_COMPUTER_ONLY,
        ));
    }
    if crate::rulesync_routes::require_local_person(headers).is_err() {
        return Err(coded(
            StatusCode::UNPROCESSABLE_ENTITY,
            "only_person",
            ONLY_THE_PERSON,
        ));
    }
    Ok(())
}

/// The refusal on a Wenlan that listens beyond this computer
/// (`WENLAN_BIND_ADDR`): no caller there counts as the person.
const LOCKED_ON_THIS_COMPUTER_ONLY: &str = "This Wenlan listens beyond this computer \
     (WENLAN_BIND_ADDR), so nobody can lock or unlock a team rule through it. The owner or an \
     admin does it from a Wenlan that listens on this computer only.";

/// The request's body, after the person check: one that cannot be read, or
/// does not say what lock the person saw, changes nothing.
fn complete<T>(
    headers: &HeaderMap,
    request: Result<Json<T>, JsonRejection>,
) -> Result<T, ServerError> {
    use wenlan_types::team::team_lock::INCOMPLETE;
    locker_person(headers)?;
    request
        .map(|Json(request)| request)
        .map_err(|_| coded(StatusCode::UNPROCESSABLE_ENTITY, "incomplete", INCOMPLETE))
}

/// Where this lock or unlock goes, after the person check.
async fn lock_place(
    headers: &HeaderMap,
    team: Option<String>,
) -> Result<(std::path::PathBuf, shared_space::LockPlace), ServerError> {
    locker_person(headers)?;
    let settings = shared_space::settings_path();
    let hosting = hosting_here(settings.clone()).await?;
    let place = tokio::task::spawn_blocking({
        let settings = settings.clone();
        move || shared_space::lock_place(&settings, hosting, team.as_deref())
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(elsewhere_error)?;
    Ok((settings, place))
}

/// A lock refused on the team host, with its code beside the sentence.
fn lock_error(error: rulesync_team::locks::LockError) -> ServerError {
    match error {
        rulesync_team::locks::LockError::Refused(refusal) => coded(
            super::library::lock_status(refusal),
            refusal.code(),
            refusal.sentence(),
        ),
        rulesync_team::locks::LockError::Failed(error) => error.into(),
    }
}

/// A refusal choosing the team, or from a team hosted elsewhere, with the
/// same code as on the host when it is one of the lock refusals, and a
/// code of its own when it is about the team or its server.
fn elsewhere_error(error: WenlanError) -> ServerError {
    use wenlan_types::team::{team_choice, team_lock};
    let (status, sentence) = match &error {
        WenlanError::Validation(sentence) => (StatusCode::UNPROCESSABLE_ENTITY, sentence),
        WenlanError::Conflict(sentence) => (StatusCode::CONFLICT, sentence),
        WenlanError::NotFound(sentence) => (StatusCode::NOT_FOUND, sentence),
        _ => return error.into(),
    };
    if let Some(refusal) = rulesync_team::locks::LockRefusal::from_sentence(sentence) {
        return coded(
            super::library::lock_status(refusal),
            refusal.code(),
            refusal.sentence(),
        );
    }
    let code = match sentence.as_str() {
        team_choice::ON_NO_TEAM => "on_no_team",
        team_choice::SEVERAL_TEAMS => "several_teams",
        team_choice::NO_SUCH_TEAM => "no_such_team",
        team_choice::NAME_CLASH => "name_clash",
        team_choice::REVIEW_KEY_REVOKED => "key_revoked",
        team_choice::TEAM_SERVER_UNREACHABLE => "unreachable",
        team_lock::TEAM_SERVER_TOO_OLD => "too_old",
        _ => return error.into(),
    };
    coded(status, code, sentence.clone())
}

/// POST /api/team/rules/locks — the person locks one rule group on a team
/// Rules page, for safety or for permissions: on the team this computer
/// hosts, as its owner; or, with the member key, on a team hosted elsewhere
/// that they own or are an admin of, recorded as theirs. No AI tool may.
pub(super) async fn lock(
    headers: HeaderMap,
    request: Result<Json<wenlan_types::team::TeamRuleLockRequest>, JsonRejection>,
) -> Result<Json<wenlan_types::team::TeamRuleLockAnswer>, ServerError> {
    let request = complete(&headers, request)?;
    let (settings, place) = lock_place(&headers, request.team.clone()).await?;
    match place {
        shared_space::LockPlace::Here => tokio::task::spawn_blocking(move || {
            rulesync_team::locks::host_lock(&settings, &request).map_err(lock_error)
        })
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map(Json),
        shared_space::LockPlace::Elsewhere => {
            let team = request.team.clone();
            shared_space::lock_elsewhere(
                &settings,
                team.as_deref(),
                shared_space::LockChange::Lock(request),
            )
            .await
            .map(Json)
            .map_err(elsewhere_error)
        }
    }
}

/// POST /api/team/rules/unlock — the person takes the lock off one rule
/// group, in the same places as [`lock`].
pub(super) async fn unlock(
    headers: HeaderMap,
    request: Result<Json<wenlan_types::team::TeamRuleUnlockRequest>, JsonRejection>,
) -> Result<Json<wenlan_types::team::TeamRuleLockAnswer>, ServerError> {
    let request = complete(&headers, request)?;
    let (settings, place) = lock_place(&headers, request.team.clone()).await?;
    match place {
        shared_space::LockPlace::Here => tokio::task::spawn_blocking(move || {
            rulesync_team::locks::host_unlock(&settings, &request).map_err(lock_error)
        })
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map(Json),
        shared_space::LockPlace::Elsewhere => {
            let team = request.team.clone();
            shared_space::lock_elsewhere(
                &settings,
                team.as_deref(),
                shared_space::LockChange::Unlock(request),
            )
            .await
            .map(Json)
            .map_err(elsewhere_error)
        }
    }
}

/// No team this computer decides for holds a waiting change with that ID.
const NO_WAITING_CHANGE: &str = "No change to the team's Rules with that ID is waiting for review. See the waiting changes with: wenlan team rules proposals";

/// The start of a decision's note when the accepted text did not reach the
/// repositories' tool files; the reason follows.
const NOT_DELIVERED: &str = "accepted; the repositories' tool files were not updated: ";

/// The reason given when the daemon has no database to read the rules from.
const NO_DATABASE: &str = "Wenlan's database is not open";

/// The note when the tool files were written except some that need the
/// person, wherever they are.
const NEEDS_ATTENTION: &str =
    "accepted; some tool files were not updated and need your attention: see `wenlan rules status`";

/// The note when nothing on this computer receives the accepted text.
const NO_CHECKOUT: &str = "accepted; this computer has no checkout of that repository yet";

/// The reason given when the checkout receipts could not be read.
const RECEIPTS_UNREAD: &str = "the checkout records on this computer could not be read";

/// Decides, then after an accept updates the tool files right away. When
/// they were not updated, or no checkout here receives the text, the reply
/// says so, unless it already says the text reaches no repository.
pub(super) async fn decide_and_deliver(
    settings: std::path::PathBuf,
    id: String,
    accept: bool,
    db: Option<&wenlan_core::db::MemoryDB>,
    page_root: Option<&FilePath>,
) -> Result<TeamRulesHostDecision, ServerError> {
    let decision = super::blocking({
        let settings = settings.clone();
        move || decide_at(&settings, &id, accept)
    })
    .await?;
    if !decision.accepted {
        return Ok(decision);
    }
    Ok(deliver(decision, settings, db, page_root).await)
}

/// After an accept, updates the tool files right away; the note says when
/// they were not updated, or no checkout here receives the text, unless it
/// already says the text reaches no repository.
pub(super) async fn deliver(
    mut decision: TeamRulesHostDecision,
    settings: std::path::PathBuf,
    db: Option<&wenlan_core::db::MemoryDB>,
    page_root: Option<&FilePath>,
) -> TeamRulesHostDecision {
    let tool_files = match db {
        Some(db) => crate::skill_grow::sync_rules_files_reporting(db, page_root).await,
        None => crate::skill_grow::ToolFiles::NotUpdated(NO_DATABASE.into()),
    };
    if decision.note.is_none() {
        decision.note = delivery_note(tool_files, settings, decision.space.clone()).await;
    }
    decision
}

/// What an accept's reply says about the tool files: nothing when they were
/// updated and a checkout on this computer receives the Space's Rules.
pub(super) async fn delivery_note(
    tool_files: crate::skill_grow::ToolFiles,
    settings: std::path::PathBuf,
    space: String,
) -> Option<String> {
    use crate::skill_grow::ToolFiles;
    match tool_files {
        ToolFiles::Updated => reach_note(settings, space).await,
        ToolFiles::NeedsAttention => Some(NEEDS_ATTENTION.into()),
        ToolFiles::NotUpdated(reason) => Some(format!("{NOT_DELIVERED}{reason}")),
    }
}

/// `None` when a checkout on this computer receives the Space's Rules. The
/// team-wide Rules go to teammates' own tool files, not to checkouts, so
/// there is nothing to say about them here.
async fn reach_note(settings: std::path::PathBuf, space: String) -> Option<String> {
    if space == rulesync_team::SPACE {
        return None;
    }
    let reaches = tokio::task::spawn_blocking(move || {
        let setup = crate::rulesync_routes::Setup::system()?;
        crate::rulesync_checkout::space_reaches_a_checkout(&setup, &settings, &space)
    })
    .await;
    match reaches {
        Ok(Ok(true)) => None,
        Ok(Ok(false)) => Some(NO_CHECKOUT.into()),
        Ok(Err(error)) => {
            tracing::warn!(error = %format_args!("{error:#}"), "[team rules] checkout receipts not read");
            Some(format!("{NOT_DELIVERED}{RECEIPTS_UNREAD}"))
        }
        Err(error) => {
            tracing::warn!(%error, "[team rules] checkout receipt check failed");
            Some(format!("{NOT_DELIVERED}{RECEIPTS_UNREAD}"))
        }
    }
}

pub(super) fn proposals_at(settings: &FilePath) -> Result<Vec<TeamRulesHostProposal>, WenlanError> {
    rulesync_team::host_proposals(settings).map_err(crate::repo_wiki_routes::team_rule_error)
}

pub(super) fn propose_at(
    settings: &FilePath,
    request: &TeamRulesHostProposeRequest,
) -> Result<String, WenlanError> {
    rulesync_team::host_propose(settings, &request.space, &request.markdown).map_err(|error| {
        match error {
            rulesync_team::ReviewError::NotConfigured => {
                WenlanError::NotFound(no_rules_for(settings, &request.space))
            }
            error => crate::repo_wiki_routes::team_rule_error(error),
        }
    })
}

/// The answer for a Space name this host keeps no Rules for: a hosted
/// Space waits for a repository, any other name is not a team Space.
fn no_rules_for(settings: &FilePath, space: &str) -> String {
    if rulesync_team::name_looks_secret(space) {
        // A typed key stays out of the reply.
        "That name is not a team Space.".to_string()
    } else if wenlan_core::team::hosted_folder(settings, space).is_ok_and(|folder| folder.is_some())
    {
        format!("\"{space}\" has no Rules page yet: bind a repository to it first.")
    } else {
        format!("\"{space}\" is not a team Space.")
    }
}

pub(super) fn decide_at(
    settings: &FilePath,
    id: &str,
    accept: bool,
) -> Result<TeamRulesHostDecision, WenlanError> {
    rulesync_team::host_decide(settings, id, accept)
        .map_err(crate::repo_wiki_routes::team_rule_error)
}

#[cfg(test)]
mod held_tests {
    use super::*;
    use wenlan_types::team::{TeamRulesReceivedSkill, TeamRulesReceivedTeam, TeamRulesRepository};

    /// UX-SKILL-SHARE-2: a project skill held back in one repository is
    /// shown held only for that repository's Space, never for another
    /// Space whose skill has the same name.
    #[test]
    fn received_marks_a_held_project_skill_only_for_its_repository() {
        let skill = |name: &str, repo: Option<&str>| TeamRulesReceivedSkill {
            name: name.into(),
            place: match repo {
                None => TeamRulesPlace::Everywhere,
                Some(_) => TeamRulesPlace::Project {
                    space: "Roadmap".into(),
                    repository: TeamRulesRepository::Here,
                },
            },
            held: None,
            description: None,
            text: None,
            approved_at: None,
            repo_id: repo.map(str::to_string),
        };
        let mut received: TeamRulesReceived = serde_json::from_value(serde_json::json!({
            "teams": [{"url": "http://team.test:7879", "reachable": true, "scopes": []}]
        }))
        .unwrap();
        let team: &mut TeamRulesReceivedTeam = &mut received.teams[0];
        team.skills = vec![
            skill("review", None),
            skill("review", Some("repo-a")),
            skill("review", Some("repo-b")),
            skill("lint", None),
        ];
        mark_held(
            &mut received,
            &BTreeMap::from([("lint".to_string(), TeamSkillHeld::SameName)]),
            &BTreeMap::from([(
                "repo-a".to_string(),
                BTreeMap::from([("review".to_string(), TeamSkillHeld::YoursUsed)]),
            )]),
        );
        let held: Vec<_> = received.teams[0]
            .skills
            .iter()
            .map(|skill| skill.held)
            .collect();
        assert_eq!(
            held,
            [
                None,
                Some(TeamSkillHeld::YoursUsed),
                None,
                Some(TeamSkillHeld::SameName)
            ]
        );
        received.teams[0].everywhere_off = true;
        mark_held(
            &mut received,
            &BTreeMap::from([("lint".to_string(), TeamSkillHeld::SameName)]),
            &BTreeMap::new(),
        );
        assert_eq!(received.teams[0].skills[3].held, None);

        // UX-SKILL-SHARE-3: the web tile and tab read these from the wire;
        // the repository id never leaves the daemon.
        received.teams[0].skills[1].description = Some("A step".into());
        received.teams[0].skills[1].text = Some("---\nname: review\n---\nRead it.\n".into());
        received.teams[0].skills[1].approved_at = Some("2026-12-01T09:00:00Z".into());
        let wire = serde_json::to_value(&received).unwrap();
        let sent = &wire["teams"][0]["skills"][1];
        assert_eq!(sent["description"], "A step");
        assert_eq!(sent["text"], "---\nname: review\n---\nRead it.\n");
        assert_eq!(sent["approved_at"], "2026-12-01T09:00:00Z");
        assert!(sent.get("repo_id").is_none(), "{sent}");
        let bare = &wire["teams"][0]["skills"][0];
        assert!(
            ["description", "text", "approved_at"]
                .iter()
                .all(|field| bare.get(field).is_none()),
            "{bare}"
        );
    }
}
