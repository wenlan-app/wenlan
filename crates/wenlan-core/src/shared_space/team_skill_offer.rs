// SPDX-License-Identifier: Apache-2.0
//! A teammate's computer offers a change to one of the skills a team's
//! owner shares (UX-SKILL-SHARE-4): the whole new copy goes to the team
//! server with the member key and waits there for the owner's decision.
//! The copy is checked here first, as the team server checks it (text
//! skills only), so a refusal costs no trip. The offer names the team's
//! version this computer last received; when it moved on since, the server
//! refuses it as out of date, and the refusal carries the team's copy now.

use std::collections::BTreeMap;
use std::path::Path;

use wenlan_types::team::{
    team_choice, TeamSkillOffer, TeamSkillOfferAnswer, TeamSkillOfferCode, TeamSkillOfferOutcome,
};

use super::received_rules::{self, load};
use super::remote::{self, OfferReply, SyncError};
use super::team_offer::{choose, Chosen};
use crate::error::WenlanError;
use crate::rulesync_team::skills::offers;

/// The team membership, with the skill refusal for the team's own host.
fn chosen(
    settings_path: &Path,
    team: Option<&str>,
    offer_id: Option<&str>,
) -> Result<Chosen, WenlanError> {
    choose(settings_path, team, offer_id).map_err(|error| match error {
        WenlanError::Validation(reason) if reason == team_choice::OFFER_ON_THE_HOST => {
            WenlanError::Validation(team_choice::SKILL_OFFER_ON_THE_HOST.into())
        }
        error => error,
    })
}

/// Whether this computer can offer a skill change to the team `team` names
/// at all (it is on that team, and not only its host): checked before the
/// skill's copy is looked for, so a computer on no team gets the team
/// refusal rather than an error from reading its skills.
pub fn team_skill_offer_team(settings_path: &Path, team: Option<&str>) -> Result<(), WenlanError> {
    chosen(settings_path, team, None).map(|_| ())
}

/// A send the team server did not take, as one fixed sentence.
fn failed(error: SyncError) -> WenlanError {
    log::warn!("[shared_space] team skill offer not sent: {error}");
    WenlanError::Validation(
        match error {
            SyncError::Revoked(_) => team_choice::MEMBER_KEY_REVOKED,
            SyncError::Refused(_) => team_choice::SKILL_TEAM_SERVER_TOO_OLD,
            SyncError::Unavailable(_) | SyncError::OutdatedHost(_) => {
                team_choice::TEAM_SERVER_UNREACHABLE
            }
        }
        .into(),
    )
}

fn refused(
    chosen: &Chosen,
    by_ai_tool: bool,
    code: TeamSkillOfferCode,
    name: &str,
) -> TeamSkillOfferAnswer {
    TeamSkillOfferAnswer {
        team: chosen.name.clone(),
        url: chosen.url.clone(),
        by_ai_tool,
        outcome: TeamSkillOfferOutcome::Refused {
            code,
            error: offers::offer_sentence(code, name),
            current_files: None,
        },
    }
}

/// Offers `copy` (the new copy's files by path, or why this computer has
/// none to offer) as the new copy of skill `name` that the team `team`
/// names shares. The team's version it changes is the one this computer
/// last received. `by_ai_tool` says the person's AI tool sends it.
pub async fn offer_team_skill(
    settings_path: &Path,
    team: Option<&str>,
    name: &str,
    copy: Result<BTreeMap<String, Vec<u8>>, TeamSkillOfferCode>,
    by_ai_tool: bool,
) -> Result<TeamSkillOfferAnswer, WenlanError> {
    let chosen = chosen(settings_path, team, None)?;
    let files = match copy {
        Ok(files) => files,
        Err(code) => return Ok(refused(&chosen, by_ai_tool, code, name)),
    };
    let skill = match offers::screen(name, &files) {
        Ok(skill) => skill,
        Err(code) => return Ok(refused(&chosen, by_ai_tool, code, name)),
    };
    let received = |settings_path: &Path| {
        load(settings_path, &chosen.url)
            .ok()
            .flatten()
            .filter(|kept| kept.member_id() == chosen.member_id)
            .and_then(|kept| kept.skill(name).cloned())
    };
    let mut base = received(settings_path);
    if base.is_none() {
        // A skill shared since the last read: read the team's Rules once.
        received_rules::refresh(settings_path, &chosen.url, &chosen.key, &chosen.member_id).await;
        base = received(settings_path);
    }
    let Some(base) = base else {
        return Ok(refused(
            &chosen,
            by_ai_tool,
            TeamSkillOfferCode::NotFound,
            name,
        ));
    };
    if base.files == skill.files {
        return Ok(refused(
            &chosen,
            by_ai_tool,
            TeamSkillOfferCode::SameText,
            name,
        ));
    }
    let offer = TeamSkillOffer {
        name: name.to_string(),
        base: Some(base.revision.clone()),
        files: skill.files,
        by_ai_tool,
    };
    let reply = remote::offer_skill(&chosen.url, &chosen.key, &offer)
        .await
        .map_err(failed)?;
    received_rules::refresh(settings_path, &chosen.url, &chosen.key, &chosen.member_id).await;
    let outcome = match reply {
        OfferReply::Done(receipt) => TeamSkillOfferOutcome::Sent {
            id: receipt.id,
            name: receipt.name,
            space: receipt.space,
        },
        OfferReply::Refused(refusal) => TeamSkillOfferOutcome::Refused {
            current_files: (refusal.code == TeamSkillOfferCode::Stale)
                .then(|| received(settings_path).map(|skill| skill.files))
                .flatten(),
            code: refusal.code,
            error: refusal.error,
        },
    };
    Ok(TeamSkillOfferAnswer {
        team: chosen.name,
        url: chosen.url,
        by_ai_tool,
        outcome,
    })
}

/// Takes back the member's own skill offer `id` that still waits for the
/// owner. `team` may be left out when this computer is on one team, or
/// when the offer is in the list this computer last received.
pub async fn withdraw_team_skill_offer(
    settings_path: &Path,
    team: Option<&str>,
    id: &str,
    by_ai_tool: bool,
) -> Result<TeamSkillOfferAnswer, WenlanError> {
    let chosen = chosen(settings_path, team, Some(id))?;
    let reply = remote::withdraw_skill_offer(&chosen.url, &chosen.key, id)
        .await
        .map_err(failed)?;
    received_rules::refresh(settings_path, &chosen.url, &chosen.key, &chosen.member_id).await;
    let outcome = match reply {
        OfferReply::Done(receipt) => TeamSkillOfferOutcome::Withdrawn {
            id: receipt.id,
            name: receipt.name,
            space: receipt.space,
        },
        OfferReply::Refused(refusal) => TeamSkillOfferOutcome::Refused {
            code: refusal.code,
            error: refusal.error,
            current_files: None,
        },
    };
    Ok(TeamSkillOfferAnswer {
        team: chosen.name,
        url: chosen.url,
        by_ai_tool,
        outcome,
    })
}
