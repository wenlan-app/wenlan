// SPDX-License-Identifier: Apache-2.0
//! The person's yes to a skill an AI tool proposed, given in their AI tool.
//!
//! An AI tool's `save_skill` leaves a proposal waiting for the person, who
//! answers it in Wenlan (`/api/skills/registry/review`). `wenlan-mcp` can
//! also ask the person in the host's own question box on this computer, and
//! relay their yes here. Two routes serve it, beside the rule ones
//! (`rulesync_routes::personal_rules::ai_tool`), behind the same door
//! ([`require_ai_tool`]):
//!
//! - `GET /api/skills/registry/ai-tool/waiting?with_skills=true` lists the
//!   proposals the question box can show whole ([`waiting_skills`]), each
//!   with every file before and after and its delivery preview's token. A
//!   caller that does not ask for them gets none.
//! - `POST /api/skills/registry/ai-tool/answer` accepts one, named by id and
//!   token, exactly as the person's own review would ([`answer_shown`]).
//!
//! Only a proposal the question can show whole and honestly is listed or
//! answered; anything else is answered in Wenlan:
//!
//! - an AI tool's own proposal (not a tool's edit, a delivery or a web app's
//!   suggestion), against the saved skill it was made from, with no
//!   interrupted review for that name;
//! - every added or changed file a Markdown text file the question shows
//!   line by line ([`SkillTextChange::shown_lines`]), all of it within the
//!   rule question's length; no file taken out;
//! - a delivery that reaches a tool, writes no runnable file, changes no
//!   permission, removes or renames nothing, clears no tool's own version,
//!   and has no blocked path.
//!
//! A no, a closed box or no answer leaves the proposal waiting, as the rule
//! question does: the AI tool never dismisses it for the person.

use axum::extract::Query;
use axum::http::HeaderMap;
use wenlan_types::personal_rules::AiToolAnswerSource;
use wenlan_types::rulesync_skill::{AiToolSkillAnswerRequest, AiToolWaitingSkill, SkillTextChange};

use super::*;
use crate::rulesync_routes::personal_rules::ai_tool::{
    peer_address, require_ai_tool, Peer, ANSWER_IN_WENLAN, MOST_ASKED_TEXT, NOT_SHOWN,
    SHOWN_LAYER_WORDS, SHOWN_LINE_WORDS,
};

/// `?with_skills=true` is sent by a `wenlan-mcp` that can ask about a
/// proposed skill; any other caller is listed none.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct WaitingQuery {
    #[serde(default)]
    with_skills: bool,
}

pub(crate) async fn waiting(
    peer: Peer,
    headers: HeaderMap,
    Query(query): Query<WaitingQuery>,
) -> Result<Json<Vec<AiToolWaitingSkill>>, ServerError> {
    require_ai_tool(
        &headers,
        peer_address(peer),
        crate::security::bind_scope_from_env(),
    )?;
    if !query.with_skills {
        return Ok(Json(Vec::new()));
    }
    require_personal_scope(&headers)?;
    work_on_disk(move || {
        let setup = Setup::system().map_err(validation)?;
        let session = RenderSession::new(&setup.binary);
        waiting_skills(&setup, refuse_installed_name, |target, skills| {
            setup.render_skills(&session, target, skills)
        })
        .map_err(failed_store)
    })
    .await
}

pub(crate) async fn answer(
    peer: Peer,
    headers: HeaderMap,
    Json(request): Json<AiToolSkillAnswerRequest>,
) -> Result<Json<SaveSkillResult>, ServerError> {
    require_ai_tool(
        &headers,
        peer_address(peer),
        crate::security::bind_scope_from_env(),
    )?;
    require_personal_scope(&headers)?;
    work_on_disk(move || {
        let setup = Setup::system().map_err(validation)?;
        let session = RenderSession::new(&setup.binary);
        answer_shown(&setup, &request, refuse_installed_name, |target, skills| {
            setup.render_skills(&session, target, skills)
        })
    })
    .await
}

/// Every waiting proposal the AI tool may ask about.
pub(crate) fn waiting_skills(
    setup: &Setup,
    check_name: fn(&str) -> Result<()>,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<Vec<AiToolWaitingSkill>> {
    let _lock = setup.lock()?;
    let ids: Vec<String> = SkillStore::open(&setup.data)?
        .state
        .proposals
        .into_keys()
        .collect();
    let mut listed = Vec::new();
    for id in ids {
        // Each preview works on its own copy of the store, as a review does.
        let mut store = SkillStore::open(&setup.data)?;
        if let Some((skill, _)) = askable(setup, &mut store, &id, check_name, &render)? {
            listed.push(skill);
        }
    }
    Ok(listed)
}

/// Accept the proposal the answer names, as the person's own review would,
/// when the AI tool may relay a yes to it and its delivery is still the one
/// that was shown.
pub(crate) fn answer_shown(
    setup: &Setup,
    request: &AiToolSkillAnswerRequest,
    check_name: fn(&str) -> Result<()>,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<SaveSkillResult, ServerError> {
    let lock = setup.lock().map_err(failed_store)?;
    let mut store = SkillStore::open(&setup.data).map_err(failed_store)?;
    if !store.state.proposals.contains_key(&request.id) {
        return Err(ServerError::NotFound(ANSWER_IN_WENLAN.into()));
    }
    // Only the host's own question box answers a skill.
    if request.source != AiToolAnswerSource::HostPrompt {
        return Err(ServerError::ValidationError(ANSWER_IN_WENLAN.into()));
    }
    let Some((_, prepared)) =
        askable(setup, &mut store, &request.id, check_name, &render).map_err(failed_store)?
    else {
        return Err(ServerError::ValidationError(ANSWER_IN_WENLAN.into()));
    };
    if prepared.preview.token != request.token {
        return Err(ServerError::Conflict(NOT_SHOWN.into()));
    }
    let name = prepared.proposal.name.clone();
    let result = accept_skill_review(setup, store, prepared, Some(&request.token));
    drop(lock);
    if result.is_ok() {
        tracing::info!(skill = %name, "A proposed skill was answered in the AI tool");
    }
    result
}

/// The question about one waiting proposal and the review its yes would
/// accept, or `None` when the person answers it in Wenlan only.
fn askable(
    setup: &Setup,
    store: &mut SkillStore,
    id: &str,
    check_name: fn(&str) -> Result<()>,
    render: &impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<Option<(AiToolWaitingSkill, PreparedSkillReview)>> {
    let Some(draft) = store.state.proposals.get(id) else {
        return Ok(None);
    };
    let (Candidate::Agent { files, .. }, None) = (&draft.source, draft.web) else {
        return Ok(None);
    };
    if store.state.review_holds.contains_key(&draft.name)
        || draft.base != store.state.revision(&draft.name)?
    {
        return Ok(None);
    }
    let current = store
        .state
        .kept
        .get(&draft.name)
        .and_then(|variants| match draft.scope {
            SavedSkillScope::Shared => variants.shared.as_ref(),
            SavedSkillScope::Tool { tool } => variants.tools.get(&tool),
        });
    if current.is_some_and(|current| current.keys().any(|path| !files.contains_key(path))) {
        return Ok(None);
    }
    let mut changes = Vec::new();
    let mut text = 0;
    for (path, after) in files {
        let before = current.and_then(|current| current.get(path));
        if before == Some(after) {
            continue;
        }
        let (Some(path), Ok(after), Ok(before)) = (
            path.to_str(),
            String::from_utf8(after.clone()),
            String::from_utf8(before.cloned().unwrap_or_default()),
        ) else {
            return Ok(None);
        };
        let change = SkillTextChange {
            path: path.to_owned(),
            before,
            after,
        };
        let Some(lines) = change.shown_lines() else {
            return Ok(None);
        };
        text += SHOWN_LAYER_WORDS
            + change.title().chars().count()
            + lines
                .iter()
                .map(|line| SHOWN_LINE_WORDS + line.chars().count())
                .sum::<usize>();
        changes.push(change);
    }
    if changes.is_empty() || text > MOST_ASKED_TEXT {
        return Ok(None);
    }
    let new_skill = current.is_none();
    // The delivery the person's own review would preview and accept.
    let Ok(prepared) = prepare_skill_review(setup, store, id, None, check_name, render) else {
        return Ok(None);
    };
    let preview = &prepared.preview;
    let runnable = |file: &SkillDeliveryFile| {
        !file.directory
            && u32::from_str_radix(&file.permissions, 8).is_ok_and(|mode| mode & 0o111 != 0)
    };
    let plain = preview.files.iter().all(|change| {
        change.renamed_from.is_none()
            && change.after.as_ref().is_some_and(|after| {
                !runnable(after)
                    && change
                        .before
                        .as_ref()
                        .is_none_or(|before| before.permissions == after.permissions)
            })
    });
    if !plain
        || !preview.blocked.is_empty()
        || !preview.cleared_overrides.is_empty()
        || prepared.delivery.tools.is_empty()
    {
        return Ok(None);
    }
    let skill = AiToolWaitingSkill {
        id: id.to_owned(),
        name: prepared.proposal.name.clone(),
        new_skill,
        tools: prepared
            .delivery
            .tools
            .iter()
            .map(|tool| tool.display_name().to_owned())
            .collect(),
        token: preview.token.clone(),
        files: changes,
    };
    Ok(Some((skill, prepared)))
}
