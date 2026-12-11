// SPDX-License-Identifier: Apache-2.0
//! The team owner shares their own skills with the team (UX-SKILL-SHARE-1).
//! These routes answer on the team host's loopback daemon only, to the
//! person using it, as the Rules share routes do: the team listener never
//! serves them, and no AI tool can share or stop sharing. What teammates'
//! computers receive goes with the team's Rules (`GET
//! /team/v1/library/rules`).

use std::path::Path as FilePath;

use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use std::collections::BTreeMap;
use wenlan_core::rulesync_team::skills::{self, SkillShareError};
use wenlan_core::rulesync_team::{self, ReviewError};
use wenlan_core::shared_space;

use axum::extract::Path;
use wenlan_core::error::WenlanError;
use wenlan_core::rulesync_team::skills::offers;
use wenlan_types::team::{
    team_choice, TeamRulesDecisionRequest, TeamRulesOfferWithdrawRequest, TeamSkillOfferAnswer,
    TeamSkillOfferCode, TeamSkillOfferDecision, TeamSkillOfferRequest, TeamSkillShareAnswer,
    TeamSkillShareRequest, TeamSkillsShared, TeamSkillsSharedRow,
};

use super::rules::coded;
use crate::error::ServerError;
use crate::rulesync_routes::TeamHeld;

/// The answer when this computer keeps no team to share with.
const NO_TEAM: &str = "This computer hosts no team, so there is nothing to share skills with.";

/// The refusal to an AI tool, or to any caller but the person.
pub(super) const ONLY_THE_PERSON: &str =
    "only the person using the daemon on this computer can share skills with the team";

/// The person on the team host's own daemon, as the Rules share routes
/// check it, with this route's own sentence for anyone else.
async fn share_person(headers: &HeaderMap) -> Result<(), ServerError> {
    super::rules::share_person(headers)
        .await
        .map_err(|error| match error {
            ServerError::Structured { status, body } if body["code"] == "only_person" => {
                coded(status, "only_person", ONLY_THE_PERSON)
            }
            error => error,
        })
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ServerError> + Send + 'static,
) -> Result<T, ServerError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
}

/// The person's own skills, read for a share.
fn held() -> Result<TeamHeld, ServerError> {
    crate::rulesync_routes::held_for_team()
        .map_err(|error| ServerError::Internal(format!("your skills could not be read: {error:#}")))
}

/// GET /api/team/skills/shared — each skill the owner shares, where, and
/// whether their own copy changed since (outside Wenlan).
pub(super) async fn shared(headers: HeaderMap) -> Result<Json<TeamSkillsShared>, ServerError> {
    share_person(&headers).await?;
    blocking(|| {
        let held = held()?;
        shared_at(&shared_space::settings_path(), &held)
    })
    .await
    .map(Json)
}

/// POST /api/team/skills/share — shares one of the person's skills with
/// the team in one place, or a new version of it there.
pub(super) async fn share(
    headers: HeaderMap,
    Json(request): Json<TeamSkillShareRequest>,
) -> Result<Json<TeamSkillShareAnswer>, ServerError> {
    share_person(&headers).await?;
    blocking(move || {
        let held = held()?;
        share_at(&shared_space::settings_path(), &held, &request)
    })
    .await
    .map(Json)
}

/// POST /api/team/skills/unshare — stops sharing one skill with the team.
pub(super) async fn unshare(
    headers: HeaderMap,
    Json(request): Json<TeamSkillShareRequest>,
) -> Result<Json<TeamSkillShareAnswer>, ServerError> {
    share_person(&headers).await?;
    blocking(move || unshare_at(&shared_space::settings_path(), &request))
        .await
        .map(Json)
}

pub(super) fn shared_at(
    settings: &FilePath,
    held: &TeamHeld,
) -> Result<TeamSkillsShared, ServerError> {
    let (team, shared) = skills::host_shared_skills(settings).map_err(review_error)?;
    Ok(TeamSkillsShared {
        team,
        skills: shared
            .into_iter()
            .map(|skill| {
                let own = held.skills.get(&skill.name);
                TeamSkillsSharedRow {
                    changed_since_shared: own.is_some_and(|own| {
                        skill.person_digest.as_deref() != Some(own.digest().as_str())
                    }),
                    not_held: own.is_none(),
                    name: skill.name,
                    space: skill.space,
                    revision: skill.revision,
                    approved_at: skill.approved_at,
                    teammate_change: skill.teammate_change,
                }
            })
            .collect(),
        offers: offers::host_skill_offers(settings).map_err(review_error)?,
    })
}

pub(super) fn share_at(
    settings: &FilePath,
    held: &TeamHeld,
    request: &TeamSkillShareRequest,
) -> Result<TeamSkillShareAnswer, ServerError> {
    let space = request.space.as_deref().unwrap_or(rulesync_team::SPACE);
    // A skill the person holds that is kept out of their list for a
    // key-like file is refused as such, not as "not one of your skills".
    if !held.skills.contains_key(&request.name) && held.key_like.contains(&request.name) {
        return Err(share_error(skills::key_like_refusal(&request.name, space)));
    }
    skills::share_skill_replacing(
        settings,
        space,
        &request.name,
        held.skills.get(&request.name),
        request.replace,
    )
    .map(answer)
    .map_err(share_error)
}

pub(super) fn unshare_at(
    settings: &FilePath,
    request: &TeamSkillShareRequest,
) -> Result<TeamSkillShareAnswer, ServerError> {
    skills::unshare_skill(settings, &request.name)
        .map(answer)
        .map_err(share_error)
}

/// After the person changed their own skill `name` through Wenlan: the
/// team's copy follows when it is shared. A refusal leaves the team's copy
/// as it was and is logged; `wenlan team skills shared` says it changed.
pub(crate) fn follow_person_edit(name: &str) {
    let settings = shared_space::settings_path();
    if !rulesync_team::skills::is_shared_here(&settings, name) {
        return;
    }
    let held = match held() {
        Ok(held) => held,
        Err(error) => {
            tracing::warn!(%error, "[team skills] your skills were not read after an edit");
            return;
        }
    };
    if let Err(error) = skills::follow_person_edit(&settings, name, held.skills.get(name)) {
        tracing::warn!(%error, "[team skills] the team's copy of an edited skill was not updated");
    }
}

/// POST /api/team/skills/offers/{id}/decision — on the computer that hosts
/// the team: the person accepts a teammate's offered copy of a shared skill
/// (it becomes the team's copy) or sets it aside (UX-SKILL-SHARE-4). No AI
/// tool can decide.
pub(super) async fn decide(
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(request): Json<TeamRulesDecisionRequest>,
) -> Result<Json<TeamSkillOfferDecision>, ServerError> {
    share_person(&headers).await?;
    blocking(move || {
        offers::host_decide_skill_offer(&shared_space::settings_path(), &id, request.accept)
            .map_err(share_error)
    })
    .await
    .map(Json)
}

/// The copy of skill `name` on this computer a teammate offers when they
/// name no files: their own skill of that name, else the team's copy they
/// changed in an AI tool's skills folder (one, or several alike).
fn own_copy(
    name: &str,
) -> Result<Result<BTreeMap<String, Vec<u8>>, TeamSkillOfferCode>, ServerError> {
    let held = held()?;
    if let Some(own) = held.skills.get(name) {
        return Ok(Ok(own.files.clone()));
    }
    if held.key_like.contains(name) {
        return Ok(Err(TeamSkillOfferCode::LooksLikeKey));
    }
    let mut copies = crate::rulesync_routes::changed_team_skill_copies(name);
    Ok(match copies.len() {
        0 => Err(TeamSkillOfferCode::NoCopy),
        1 => Ok(copies.remove(0)),
        _ => Err(TeamSkillOfferCode::CopiesDiffer),
    })
}

/// POST /api/team/skills/offer — on a teammate's computer: offers the team's
/// owner a new copy of a skill the team shares, with this computer's member
/// key (UX-SKILL-SHARE-4). The person or their AI tool may send it: it
/// changes nothing until the owner accepts, and the owner sees who sent it.
/// On the computer that hosts the team its skills change there instead.
pub(super) async fn offer(
    headers: HeaderMap,
    Json(request): Json<TeamSkillOfferRequest>,
) -> Result<Json<TeamSkillOfferAnswer>, ServerError> {
    let by_ai_tool = crate::rulesync_routes::require_local_person(&headers).is_err();
    let settings = shared_space::settings_path();
    // On no team (or only its host) the team's refusal comes first, before
    // this computer's skills are read for a copy to offer.
    let team = request.team.clone();
    let check = settings.clone();
    if let Err(error) =
        blocking(move || Ok(shared_space::team_skill_offer_team(&check, team.as_deref()))).await?
    {
        return offer_answer(settings, Err(error)).await;
    }
    let copy = match request.files {
        Some(files) => Ok(offers::offered_files(&files)),
        None => {
            let name = request.name.clone();
            blocking(move || own_copy(&name)).await?
        }
    };
    let answer = shared_space::offer_team_skill(
        &settings,
        request.team.as_deref(),
        &request.name,
        copy,
        by_ai_tool,
    )
    .await;
    offer_answer(settings, answer).await
}

/// POST /api/team/skills/offer/{id}/withdraw — on a teammate's computer:
/// takes back the member's own skill offer that still waits.
pub(super) async fn withdraw_offer(
    headers: HeaderMap,
    Path(id): Path<String>,
    request: Option<Json<TeamRulesOfferWithdrawRequest>>,
) -> Result<Json<TeamSkillOfferAnswer>, ServerError> {
    let by_ai_tool = crate::rulesync_routes::require_local_person(&headers).is_err();
    let team = request.and_then(|Json(request)| request.team);
    let settings = shared_space::settings_path();
    let answer =
        shared_space::withdraw_team_skill_offer(&settings, team.as_deref(), &id, by_ai_tool).await;
    offer_answer(settings, answer).await
}

/// A skill offer's answer; a host on no other team is told its skills
/// change here.
async fn offer_answer(
    settings: std::path::PathBuf,
    answer: Result<TeamSkillOfferAnswer, WenlanError>,
) -> Result<Json<TeamSkillOfferAnswer>, ServerError> {
    let error = match answer {
        Ok(answer) => return Ok(Json(answer)),
        Err(error) => error,
    };
    let on_no_team = matches!(
        &error,
        WenlanError::Validation(reason) if reason == team_choice::ON_NO_TEAM
    );
    if on_no_team
        && tokio::task::spawn_blocking(move || super::rules::hosts_here(&settings))
            .await
            .map_err(|error| ServerError::Internal(error.to_string()))?
    {
        return Err(ServerError::ValidationError(
            team_choice::SKILL_OFFER_ON_THE_HOST.into(),
        ));
    }
    Err(ServerError::from(error))
}

fn answer(shared: skills::SkillShared) -> TeamSkillShareAnswer {
    TeamSkillShareAnswer {
        name: shared.name,
        space: shared.space,
        outcome: shared.outcome.to_string(),
    }
}

fn review_error(error: ReviewError) -> ServerError {
    match error {
        ReviewError::NotConfigured => coded(StatusCode::NOT_FOUND, "no_team", NO_TEAM),
        error => crate::repo_wiki_routes::team_rule_error(error).into(),
    }
}

fn share_error(error: SkillShareError) -> ServerError {
    match error {
        SkillShareError::Refused { refusal, message } => {
            let status = if refusal.is_conflict() {
                StatusCode::CONFLICT
            } else if matches!(refusal, skills::SkillRefusal::NotTeamSpace) {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::UNPROCESSABLE_ENTITY
            };
            coded(status, refusal.code(), message)
        }
        SkillShareError::Review(error) => review_error(error),
    }
}
