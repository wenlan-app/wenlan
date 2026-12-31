// SPDX-License-Identifier: Apache-2.0
//! The local setup endpoints. The same file applier handles enrolment,
//! delivery and restoration.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    ops::Bound::{Excluded, Unbounded},
    path::{Path, PathBuf},
};

use anyhow::{anyhow, bail, ensure, Context, Result};
use axum::{
    extract::{Query, State},
    http::HeaderMap,
    Json,
};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wenlan_core::rulesync_adopt::{
    AdoptedSkill, Adoption, AdoptionEntry, CredentialLocations, RuleCredentialLocation,
};
use wenlan_core::rulesync_personal::credentials::{
    contains_credential_bytes, credential_line_numbers, CREDENTIAL_FILE_REASON,
};
use wenlan_core::rulesync_personal::{
    additional_personal_files, additional_targets, adoption_plan, adoption_token, adoption_tool,
    check_delivery_paths, check_read_when_needed_name, check_skill_frontmatter, cursor_rule_body,
    describe_change, discover_adoption, fingerprint, line_changes, merge_rule_text,
    personal_target, read_when_needed_body_from_file, read_when_needed_file, read_when_needed_path,
    stage_adopted_skill, system_home, verify_adoption_token, write_root_rule, DeliveryWorktrees,
    GlobalOutput, LineChange, LocalText, PersonalMaster, PersonalTarget, ReadWhenNeeded,
    CURSOR_RULE_HEADER, PERSONAL_TARGETS,
};
use wenlan_core::rulesync_personal_files::{location_of, PersonalFeature};
use wenlan_core::rulesync_renderer::{self, RenderSession};
use wenlan_core::rulesync_skill::SkillFiles;
use wenlan_core::rulesync_team::{self, TeamRuleLayer};
use wenlan_core::store::backup::SKILLS_GO_BACK;
use wenlan_types::rulesync::{
    AdoptPreviewRequest, AdoptRequest, AdoptedSkillUpdate, AdoptionPlan, KeptInPlace,
    PullbackAction, PullbackCard, PullbackDecision, PullbackKind, PullbackPreview,
    RulesSetupCode as Code, RulesSetupNotice, RulesSetupStatus, RulesSetupTool, RulesSyncReport,
    RulesToolCounts, RulesToolState, RulesToolStatus, SharePreviewRequest, ShareRequest,
    SharingPlan, SYNC_COMMAND, TO_REVIEW_COMMAND,
};
use wenlan_types::rulesync_skill::{
    SavedSkillTool, SkillDeliveryChange, SkillDeliveryFile, SkillFileDigest,
};

use crate::error::ServerError;
use crate::route_registry::{get, post, TrackedRouter};
use crate::rulesync_apply::{ApplyOptions, ApplyOutcome, FileMode, FileRoot, Snapshot};
use crate::rulesync_layers;
use crate::rulesync_registry::{
    self, ApprovedSkills, ManagedSkill, SavedSkillDeliveries, SkillHome, SkillModes,
};
use crate::rulesync_shared_answers::{self, Answer};
use crate::state::SharedState;

mod auto_share_retry;
mod displaced;
mod held_skills;
pub(crate) use held_skills::{files_version, held_for_team, shown_version, TeamHeld};
mod key_shares;
mod new_tool_skills;
mod personal_files;
pub(crate) mod personal_rules;
pub(crate) use personal_rules::library::{library_tick, sidebar_order_tick};
mod personal_settings;
mod read_when_needed;
#[cfg(test)]
pub(crate) mod real_setup_home;
#[cfg(test)]
mod real_setup_tests;
mod restore_rules;
mod review_ai_tool;
mod review_list;
mod rule_line_layers;
mod rule_line_share;
mod settings;
mod share;
pub(crate) use share::UNDO_NOT_FINISHED;
mod share_rules;
#[cfg(test)]
mod skill_ai_tool_tests;
#[cfg(test)]
mod skill_asks_tests;
#[cfg(test)]
mod skill_flow_tests;
mod skill_remove;
#[cfg(test)]
mod skill_remove_own_copy_tests;
#[cfg(test)]
mod skill_twin_tests;
pub(crate) use skill_remove::is_skill_name;
pub(crate) use skill_remove::validate_expected_skill_folders;
pub(crate) use skill_remove::RemoveRefused;
mod skill_update;
mod storage;
#[cfg(test)]
mod team_skill_share_test;
mod team_skills;
#[cfg(test)]
mod team_skills_test;
mod tool_change;
#[cfg(test)]
mod walk_fixes_tests;
pub(super) mod watch;
pub(crate) mod web_suggestions;

pub(crate) use settings::SETTINGS_RESUME_NOTICE;

fn sync_version(hash: Sha256) -> String {
    hex::encode(&hash.finalize()[..8])
}

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/rules/setup/status", get(status))
        .route("/api/rules/setup/adopt", post(adopt))
        .route("/api/rules/setup/adopt/preview", post(adopt_preview))
        .route(
            "/api/rules/setup/use-shared-again/preview",
            post(use_shared_again_preview),
        )
        .route("/api/rules/setup/use-shared-again", post(use_shared_again))
        .route("/api/rules/setup/share", post(share_items))
        .route("/api/rules/setup/share/preview", post(share_preview))
        .route("/api/rules/setup/restore", post(restore))
        .route("/api/rules/setup/sync", post(sync))
        .route("/api/rules/setup/skill-updates", post(skill_updates))
        .route("/api/rules/setup/shared-edits", get(shared_edits))
        .route(
            "/api/rules/setup/shared-edits/decide",
            post(decide_shared_edit),
        )
        .route(
            "/api/rules/setup/review",
            get(review_list::list).post(review),
        )
        .route(
            "/api/rules/setup/review/dismiss-update",
            post(review_list::dismiss_update),
        )
        .route(
            "/api/rules/setup/review/update-plan",
            post(skill_update::plan),
        )
        .route(
            "/api/rules/setup/review/take-update",
            post(skill_update::take),
        )
        .route(
            "/api/rules/setup/review/undo-update",
            post(skill_update::undo),
        )
        .route("/api/rules/setup/review/preview", post(review_preview))
        .route(
            "/api/rules/review/ai-tool/waiting",
            get(review_ai_tool::waiting),
        )
        .route(
            "/api/rules/review/ai-tool/answer",
            post(review_ai_tool::answer),
        )
        .route("/api/rules/personal/show", post(personal_rules::show))
        .route("/api/rules/personal/propose", post(personal_rules::propose))
        .route("/api/rules/web/suggest", post(web_suggestions::suggest))
        .route("/api/rules/web/withdraw", post(web_suggestions::withdraw))
        .route(
            "/api/rules/personal/overview",
            get(personal_rules::overview),
        )
        .route("/api/rules/personal/skills", get(held_skills::list))
        .route("/api/rules/personal/skills/read", post(held_skills::read))
        .route(
            "/api/rules/personal/merge-pages",
            get(personal_rules::preview_merge_pages).post(personal_rules::decline_merge_pages),
        )
        .route("/api/rules/personal/plan/{id}", get(personal_rules::plan))
        .route("/api/rules/personal/apply", post(personal_rules::apply))
        .route(
            "/api/rules/personal/ai-tool/waiting",
            get(personal_rules::ai_tool::waiting),
        )
        .route(
            "/api/rules/personal/ai-tool/answer",
            post(personal_rules::ai_tool::answer),
        )
        .route(
            "/api/rules/personal/ai-tool/undo",
            post(personal_rules::ai_tool::undo),
        )
        .route(
            "/api/rules/personal/applied",
            get(personal_rules::applied::list),
        )
        .route(
            "/api/rules/personal/applied/{id}/undo",
            post(personal_rules::applied::undo),
        )
        .route("/api/rules/personal/history", get(personal_rules::history))
        .route(
            "/api/rules/personal/history/{id}",
            get(personal_rules::history_version),
        )
        .route(
            "/api/rules/personal/history/{id}/propose",
            post(personal_rules::propose_restore),
        )
        .route(
            "/api/rules/personal/history/{id}/undo-bring-in",
            post(personal_rules::undo_bring_in),
        )
}

pub(crate) fn require_local_person(headers: &HeaderMap) -> Result<(), ServerError> {
    require_local_person_at(headers, crate::security::bind_scope_from_env())
}

fn require_local_person_at(
    headers: &HeaderMap,
    bind: crate::security::BindScope,
) -> Result<(), ServerError> {
    if !matches!(
        bind,
        crate::security::BindScope::Unset | crate::security::BindScope::Loopback
    ) || !crate::memory_routes::caller_is_person(headers)
        || headers.contains_key(wenlan_types::SESSION_HEADER)
        || headers.contains_key("x-agent-name")
    {
        return Err(ServerError::ValidationError(
            "only the person using the daemon on this computer can change the tool setup".into(),
        ));
    }
    Ok(())
}

// The person marker has already been verified against the local key by the
// middleware. These three operations also permit a named local AI caller.
fn require_local_rules_access(headers: &HeaderMap) -> Result<(), ServerError> {
    let local = matches!(
        crate::security::bind_scope_from_env(),
        crate::security::BindScope::Unset | crate::security::BindScope::Loopback
    );
    let authenticated = headers
        .get(wenlan_types::requests::CALLER_HEADER)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.trim() == wenlan_types::requests::PERSON_CALLER_VALUE);
    if !local || !authenticated {
        return Err(ServerError::ValidationError(
            "only the person using the daemon on this computer can change the tool setup".into(),
        ));
    }
    if (headers.contains_key(wenlan_types::SESSION_HEADER) || headers.contains_key("x-agent-name"))
        && !wenlan_core::rulesync_personal::enabled()
    {
        return Err(ServerError::ValidationError(
            wenlan_core::rulesync_personal::SYNC_OFF.into(),
        ));
    }
    Ok(())
}

async fn status(headers: HeaderMap) -> Result<Json<RulesSetupStatus>, ServerError> {
    require_local_rules_access(&headers)?;
    let person = crate::memory_routes::caller_is_person(&headers)
        && !headers.contains_key(wenlan_types::SESSION_HEADER)
        && !headers.contains_key("x-agent-name");
    tokio::task::spawn_blocking(move || {
        setup_status(
            wenlan_core::rulesync_personal::enabled(),
            person,
            Setup::system,
        )
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(personal_rules::server_error)
}

fn setup_status(
    enabled: bool,
    person: bool,
    setup: impl FnOnce() -> Result<Setup>,
) -> Result<RulesSetupStatus> {
    if !enabled {
        // Off, a setup that was never brought in can still be started: the
        // person's yes to the preview is what turns tool sync on.
        return Ok(RulesSetupStatus {
            can_adopt: std::env::var_os("WENLAN_RULESYNC").is_none()
                && setup().is_ok_and(|setup| setup.never_brought_in()),
            ..Default::default()
        });
    }
    let setup = setup()?;
    setup.status_for_caller(person)
}

/// Recover key-bearing rules temporaries before the server starts runtime
/// workers. The fast path does not resolve or create a tool home when there is
/// no local rules manifest.
pub fn recover_rulesync_on_startup() -> Result<()> {
    let data = wenlan_core::config::data_root().join("rulesync");
    match fs::symlink_metadata(data.join(storage::MANIFEST)) {
        Ok(_) => (),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).context("check for a local setup backup"),
    }
    if let Err(error) = Setup::system()?.name_skills_that_go_back() {
        tracing::warn!("[skills] could not note which skills go back after a restore: {error:#}");
    }
    Ok(())
}

fn require_personal_rules_writer(headers: &HeaderMap) -> Result<(), ServerError> {
    require_local_person(headers)?;
    if !wenlan_core::rulesync_personal::enabled() {
        return Err(ServerError::ValidationError(
            wenlan_core::rulesync_personal::SYNC_OFF.into(),
        ));
    }
    Ok(())
}

async fn adopt_preview(
    headers: HeaderMap,
    Json(request): Json<AdoptPreviewRequest>,
) -> Result<Json<AdoptionPlan>, ServerError> {
    // With tool sync off this still refuses an AI tool; a person may look.
    require_local_rules_access(&headers)?;
    tokio::task::spawn_blocking(move || Setup::system_ready()?.preview_adoption(&request.home))
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map(Json)
        .map_err(personal_rules::preview_error)
}

/// Only a person, never an AI tool, puts the shared rules back into a tool
/// that keeps its own version.
async fn use_shared_again_preview(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<wenlan_types::rulesync::UseSharedAgainPreviewRequest>,
) -> Result<Json<AdoptionPlan>, ServerError> {
    require_local_person(&headers)?;
    if !wenlan_core::rulesync_personal::enabled() {
        return Err(ServerError::ValidationError(
            wenlan_core::rulesync_personal::SYNC_OFF.into(),
        ));
    }
    // The preview shows the file as the next sync leaves it, with the
    // generated part (UX-SKILL-37).
    let (generated, _) = one_tool_generated(&state).await?;
    tokio::task::spawn_blocking(move || {
        Setup::system_ready()?.preview_use_shared_again(&request.home, &request.tool, &generated)
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(personal_rules::server_error)
}

async fn use_shared_again(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<wenlan_types::rulesync::UseSharedAgainRequest>,
) -> Result<Json<RulesSyncReport>, ServerError> {
    require_local_person(&headers)?;
    if !wenlan_core::rulesync_personal::enabled() {
        return Err(ServerError::ValidationError(
            wenlan_core::rulesync_personal::SYNC_OFF.into(),
        ));
    }
    let _serial = crate::skill_grow::SKILLS_MUTATION_LOCK.lock().await;
    // The file is written once, with its generated part, as previewed. No
    // other file is written: this is one tool's action (UX-SKILL-37).
    let (generated, _) = one_tool_generated(&state).await?;
    tokio::task::spawn_blocking(move || {
        Setup::system_ready()?.use_shared_again(&request, &generated)
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(personal_rules::server_error)
}

/// The lines Wenlan generates into a tool file now, and whether there is a
/// library to take them from.
async fn one_tool_generated(
    state: &SharedState,
) -> Result<(crate::skill_grow::ToolFileLines, bool), ServerError> {
    let has_db = state.read().await.db.is_some();
    let generated = if has_db {
        personal_rules::tool_lines_within(state, personal_rules::LIBRARY_WAIT).await?
    } else {
        crate::skill_grow::ToolFileLines::nothing_generated()
    };
    Ok((generated, has_db))
}

fn validate_confirmed_adoption(request: &AdoptRequest, plan: &AdoptionPlan) -> Result<()> {
    ensure!(
        !plan.plan_id.is_empty()
            && request.confirmed_plan_id.as_deref() == Some(plan.plan_id.as_str())
            && request.token == plan.token,
        "The setup changed since that preview. Run `wenlan rules adopt --dry-run` again and show the person the new list."
    );
    Ok(())
}

async fn adopt(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<AdoptRequest>,
) -> Result<Json<RulesSyncReport>, ServerError> {
    execute(state, headers, Operation::Adopt(request)).await
}

/// Tool sync turned on by a yes to Bring in. It goes off again unless that
/// Bring in went through, also when the request is dropped halfway.
struct SwitchedOnToAdopt {
    keep: bool,
}

impl SwitchedOnToAdopt {
    fn new() -> Result<Self> {
        wenlan_core::rulesync_personal::set_enabled(true)?;
        Ok(Self { keep: false })
    }

    /// Something to restore needs tool sync on: after any Bring in that went
    /// through, and after a first one that stopped partway. A refused one
    /// leaves it off, whatever an earlier setup left behind.
    fn keeps_on(can_restore: bool, was_started: bool, went_through: bool) -> bool {
        can_restore && (went_through || !was_started)
    }
}

impl Drop for SwitchedOnToAdopt {
    fn drop(&mut self) {
        if !self.keep {
            if let Err(error) = wenlan_core::rulesync_personal::set_enabled(false) {
                tracing::warn!("[rules setup] tool sync could not be turned off again: {error:#}");
            }
        }
    }
}

async fn share_preview(
    headers: HeaderMap,
    Json(request): Json<SharePreviewRequest>,
) -> Result<Json<SharingPlan>, ServerError> {
    require_local_rules_access(&headers)?;
    if !wenlan_core::rulesync_personal::enabled() {
        return Err(ServerError::ValidationError(
            wenlan_core::rulesync_personal::SYNC_OFF.into(),
        ));
    }
    tokio::task::spawn_blocking(move || {
        Setup::system_ready()?.preview_share(&request.home, request.keep_rule.as_deref())
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(personal_rules::server_error)
}

fn validate_confirmed_share(request: &AdoptRequest, plan: &SharingPlan) -> Result<()> {
    ensure!(
        !plan.plan_id.is_empty()
            && request.confirmed_plan_id.as_deref() == Some(plan.plan_id.as_str())
            && request.token == plan.token,
        "The setup changed after the preview. Run `wenlan rules share --dry-run` again and show the person the new list."
    );
    Ok(())
}

async fn share_items(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<ShareRequest>,
) -> Result<Json<RulesSyncReport>, ServerError> {
    execute(state, headers, Operation::Share(request)).await
}

async fn restore(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(options): Query<RestoreOptions>,
) -> Result<Json<RulesSyncReport>, ServerError> {
    execute(state, headers, Operation::Restore(options)).await
}

#[derive(Default, Deserialize)]
struct RestoreOptions {
    #[serde(default)]
    rules_and_skills_only: bool,
}

/// How long a sync asked for now waits on team servers before it goes on
/// with what was received before.
const TEAM_CHECK_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

async fn sync(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<Json<RulesSyncReport>, ServerError> {
    // A sync asked for now uses the team's rules as they are now, not as the
    // last background pass heard them: without this the first sync after a
    // team change said "up to date" with the old text. A team server that
    // cannot be reached keeps what was received before, and a slow one does
    // not hold the sync: past TEAM_CHECK_WAIT the sync goes on with what was
    // received, and the background pass picks the rest up. Only the rules
    // are asked for under the wait: giving up never cuts a Space rename
    // halfway. Only a caller who
    // may sync makes this computer ask the team server.
    require_local_rules_access(&headers)?;
    let db = { state.read().await.db.clone() };
    if let Some(db) = db.filter(|_| wenlan_core::rulesync_personal::enabled()) {
        let settings = wenlan_core::shared_space::settings_path();
        let follow = wenlan_core::shared_space::refresh_team_rules_now(&db, &settings);
        if tokio::time::timeout(TEAM_CHECK_WAIT, follow).await.is_err() {
            tracing::info!(
                "[rules sync] a team server was slow; synced with the team rules received before"
            );
        }
    }
    execute(state, headers, Operation::Sync).await
}

async fn skill_updates(headers: HeaderMap) -> Result<Json<Vec<AdoptedSkillUpdate>>, ServerError> {
    require_personal_rules_writer(&headers)?;
    Ok(Json(review_list::existing_update_check().await?))
}

pub(crate) async fn shared_edits(
    headers: HeaderMap,
) -> Result<Json<Vec<wenlan_types::rulesync::SharedEditWaiting>>, ServerError> {
    require_local_rules_access(&headers)?;
    let waiting = tokio::task::spawn_blocking(|| {
        let setup = Setup::system_read_only()?;
        rulesync_shared_answers::read(&setup.data)
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(personal_rules::server_error)?;
    Ok(Json(
        waiting
            .waiting
            .into_iter()
            .map(|(id, waiting)| wenlan_types::rulesync::SharedEditWaiting {
                id,
                layer_name: waiting.layer_name,
                files: waiting.files,
                markdown: waiting.markdown,
                first_seen: waiting.first_seen,
            })
            .collect(),
    ))
}

pub(crate) fn decide_shared_edit_at(
    setup: &Setup,
    settings: &Path,
    request: wenlan_types::rulesync::SharedEditDecisionRequest,
) -> Result<wenlan_types::rulesync::SharedEditDecision, ServerError> {
    let _lock = setup.lock().map_err(personal_rules::server_error)?;
    let mut answers =
        rulesync_shared_answers::read(&setup.data).map_err(personal_rules::server_error)?;
    if answers.answers.contains_key(&request.id) {
        return Err(ServerError::Conflict("shared edit already answered".into()));
    }
    let mut waiting = answers.waiting.get(&request.id).cloned().ok_or_else(|| {
        ServerError::Conflict(
            if request.send {
                "This edit is no longer in the file, so nothing was sent."
            } else {
                "shared edit is no longer waiting"
            }
            .into(),
        )
    })?;
    let preference_edit = waiting.files.len() == 1 && waiting.files[0].starts_with("preference:");
    if request.send {
        let current = rulesync_team::load_layers(settings)
            .and_then(|mut layers| {
                layers.extend(rulesync_team::load_project_layers(settings)?);
                Ok(layers)
            })
            .map_err(|error| ServerError::Conflict(error.to_string()))?;
        if let Some(layer) = current
            .iter()
            .find(|layer| layer.id == waiting.layer_id && layer.revision != waiting.revision)
        {
            if !preference_edit {
                return Err(ServerError::Structured {
                    status: axum::http::StatusCode::CONFLICT,
                    body: serde_json::json!({
                        "error": wenlan_types::rulesync::SHARED_EDIT_STALE_REVISION_MESSAGE,
                        "code": wenlan_types::rulesync::SHARED_EDIT_STALE_REVISION_CODE,
                    }),
                });
            }
            // A preference edit is one added bullet, so it can be carried onto
            // the current approved rules instead of waiting on a sync that
            // never rebases it.
            let bullet = waiting
                .markdown
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .unwrap_or_default()
                .to_owned();
            if layer.markdown.lines().any(|line| line == bullet) {
                answers.waiting.remove(&request.id);
                rulesync_shared_answers::save(&setup.data, &answers)
                    .map_err(personal_rules::server_error)?;
                return Err(ServerError::Conflict(
                    "This rule is already in the team rules, so nothing was sent.".into(),
                ));
            }
            let mut markdown = layer.markdown.clone();
            if !markdown.is_empty() && !markdown.ends_with('\n') {
                markdown.push('\n');
            }
            markdown.push_str(&bullet);
            markdown.push('\n');
            waiting.markdown = markdown;
            waiting.revision.clone_from(&layer.revision);
        }
    }
    if request.send
        && !preference_edit
        && !waiting.files.iter().all(|file| {
            rulesync_layers::waiting_in_file(&waiting, file, settings, &setup.data, &setup.home)
        })
    {
        answers.waiting.remove(&request.id);
        rulesync_shared_answers::save(&setup.data, &answers)
            .map_err(personal_rules::server_error)?;
        return Err(ServerError::Conflict(
            "This edit is no longer in the file, so nothing was sent.".into(),
        ));
    }
    let answer = if request.send {
        let proposal = rulesync_team::queue_proposal(
            settings,
            &waiting.layer_id,
            &waiting.revision,
            &waiting.markdown,
            if preference_edit {
                wenlan_core::shared_space::version::AuthorKind::Person
            } else {
                wenlan_core::shared_space::version::AuthorKind::Unknown
            },
        )
        .map_err(|error| ServerError::Conflict(error.to_string()))?;
        Answer::Send { proposal }
    } else {
        Answer::Decline
    };
    let response = match &answer {
        Answer::Send { proposal } => wenlan_types::rulesync::SharedEditDecision::Send {
            proposal: proposal.clone(),
        },
        Answer::Decline => wenlan_types::rulesync::SharedEditDecision::Decline,
    };
    answers
        .waiting
        .remove(&request.id)
        .expect("checked waiting edit");
    if let Answer::Send { proposal } = &answer {
        answers.sent_edits.insert(
            request.id.clone(),
            rulesync_shared_answers::SentEdit {
                edit: waiting.clone(),
                proposal: proposal.clone(),
                proposal_path: rulesync_team::queued_proposal_path(
                    settings,
                    &waiting.layer_id,
                    &waiting.revision,
                    proposal,
                )
                .map_err(|error| ServerError::Conflict(error.to_string()))?,
            },
        );
    }
    answers.answers.insert(request.id.clone(), answer);
    answers.answered_edits.insert(
        request.id.clone(),
        rulesync_shared_answers::AnsweredEdit {
            edit: waiting,
            received: Vec::new(),
        },
    );
    rulesync_shared_answers::save(&setup.data, &answers).map_err(personal_rules::server_error)?;
    Ok(response)
}

pub(crate) fn reopen_edits_after_old_host_refusal(proposal_ids: &[String]) -> Result<()> {
    let setup = Setup::system()?;
    reopen_edits_after_old_host_refusal_at(
        &setup,
        &wenlan_core::shared_space::settings_path(),
        proposal_ids,
    )
}

pub(crate) fn sent_edit_proposal_ids() -> Result<Vec<String>> {
    sent_edit_proposal_ids_at(&wenlan_core::config::data_root())
}

/// Read-only: never goes through the tool-home write guard.
pub(crate) fn sent_edit_proposal_ids_at(data_root: &Path) -> Result<Vec<String>> {
    Ok(rulesync_shared_answers::read(&data_root.join("rulesync"))?
        .sent_edits
        .into_values()
        .map(|sent| sent.proposal)
        .collect())
}

pub(crate) fn reopen_edits_after_old_host_refusal_at(
    setup: &Setup,
    settings: &Path,
    proposal_ids: &[String],
) -> Result<()> {
    let _lock = setup.lock()?;
    let mut answers = rulesync_shared_answers::read(&setup.data)?;
    let restore: Vec<_> = answers
        .sent_edits
        .iter()
        .filter(|(_, record)| proposal_ids.contains(&record.proposal))
        .map(|(id, _)| id.clone())
        .collect();
    let mut retire = Vec::new();
    for id in restore {
        let record = &answers.sent_edits[&id];
        retire.push((
            record.proposal_path.clone(),
            record.edit.revision.clone(),
            record.proposal.clone(),
        ));
        let record = answers.sent_edits.remove(&id).expect("checked sent edit");
        answers.answered_edits.remove(&id);
        answers.answers.remove(&id);
        let mut edit = record.edit;
        let live = edit
            .files
            .iter()
            .filter(|file| {
                rulesync_layers::waiting_in_file(&edit, file, settings, &setup.data, &setup.home)
            })
            .cloned()
            .collect();
        edit.files = live;
        if !edit.files.is_empty() {
            answers.waiting.insert(id, edit);
        }
    }
    for (path, revision, proposal) in &retire {
        rulesync_team::retire_queued_proposal_at(path, revision, proposal)?;
    }
    rulesync_shared_answers::save(&setup.data, &answers)?;
    let retired = retire
        .into_iter()
        .map(|(_, _, proposal)| proposal)
        .collect::<Vec<_>>();
    if !retired.is_empty() {
        let clear_home = || -> Result<()> {
            if let Some(mut manifest) = setup.load()? {
                let before = manifest.shared_rule_proposals.clone();
                for receipts in manifest.shared_rule_proposals.values_mut() {
                    receipts.retain(|_, receipt| !retired.contains(&receipt.proposal));
                }
                manifest
                    .shared_rule_proposals
                    .retain(|_, receipts| !receipts.is_empty());
                if manifest.shared_rule_proposals != before {
                    setup.save(&manifest)?;
                }
            }
            Ok(())
        };
        if let Err(error) = clear_home() {
            tracing::warn!(
                "[rulesync] could not clear home receipts for withdrawn proposal: {error:#}"
            );
        }
        if let Err(error) = crate::rulesync_checkout::clear_refused_receipts(&setup.data, &retired)
        {
            tracing::warn!(
                "[rulesync] could not clear checkout receipts for withdrawn proposal: {error:#}"
            );
        }
    }
    Ok(())
}

async fn decide_shared_edit(
    headers: HeaderMap,
    Json(request): Json<wenlan_types::rulesync::SharedEditDecisionRequest>,
) -> Result<Json<wenlan_types::rulesync::SharedEditDecision>, ServerError> {
    require_personal_rules_writer(&headers)?;
    tokio::task::spawn_blocking(move || {
        decide_shared_edit_at(
            &Setup::system().map_err(personal_rules::server_error)?,
            &wenlan_core::shared_space::settings_path(),
            request,
        )
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
}

async fn review(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<PullbackDecision>,
) -> Result<Json<RulesSyncReport>, ServerError> {
    execute(state, headers, Operation::Review(request)).await
}

async fn review_preview(
    headers: HeaderMap,
    Json(request): Json<PullbackDecision>,
) -> Result<Json<PullbackPreview>, ServerError> {
    require_personal_rules_writer(&headers)?;
    tokio::task::spawn_blocking(move || Setup::system_ready()?.preview_review(&request))
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map(Json)
        .map_err(personal_rules::preview_error)
}

const HOOK_REVIEW_PERSON_ONLY: &str = "Only the person can review a hook change, by running `wenlan rules review` in their own terminal.";

enum Operation {
    Adopt(AdoptRequest),
    Share(ShareRequest),
    Restore(RestoreOptions),
    Sync,
    Review(PullbackDecision),
}

#[derive(Default, Debug, Clone)]
pub(crate) struct PlainEditsSent {
    pub(crate) answered: bool,
    pub(crate) written: Vec<String>,
    /// What was done, in words for the person, for the terminal's report,
    /// each with how to undo it (left out for an AI tool's report).
    pub(crate) notes: Vec<(String, String)>,
}

impl PlainEditsSent {
    pub(crate) fn dedupe_written(&mut self) {
        let mut seen = std::collections::BTreeSet::new();
        self.written.retain(|path| seen.insert(path.clone()));
    }

    pub(crate) fn merge_written(&mut self, mut later: Vec<String>) {
        self.written.append(&mut later);
        self.dedupe_written();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SyncCaller {
    Person,
    Agent,
    Background,
}

/// A request that names an AI session or an agent. The CLI sends these
/// headers from `WENLAN_SESSION`/`--session` and `--agent-name`/
/// `WENLAN_AGENT_NAME`. They are cooperative: a program under the same
/// account can leave them out, so this tells an AI tool's normal route
/// from a person's, and is not a security boundary.
fn ai_caller(headers: &HeaderMap) -> bool {
    headers.contains_key(wenlan_types::SESSION_HEADER) || headers.contains_key("x-agent-name")
}

async fn execute(
    state: SharedState,
    headers: HeaderMap,
    operation: Operation,
) -> Result<Json<RulesSyncReport>, ServerError> {
    if matches!(
        operation,
        Operation::Sync | Operation::Adopt(_) | Operation::Share(_)
    ) {
        // With tool sync off this refuses an AI tool's adoption too, so only
        // a person's yes to the preview turns it on.
        require_local_rules_access(&headers)?;
        if !matches!(operation, Operation::Adopt(_)) && !wenlan_core::rulesync_personal::enabled() {
            return Err(ServerError::ValidationError(
                wenlan_core::rulesync_personal::SYNC_OFF.into(),
            ));
        }
    } else {
        require_personal_rules_writer(&headers)?;
    }
    let ai_caller = ai_caller(&headers);
    let page_serial = if matches!(operation, Operation::Sync | Operation::Adopt(_)) {
        Some(crate::skill_grow::SKILLS_MUTATION_LOCK.lock().await)
    } else {
        None
    };
    // Under the lock, so no background pass sees tool sync on before the
    // setup is brought in.
    let mut switched_on = None;
    if matches!(operation, Operation::Adopt(_)) && !wenlan_core::rulesync_personal::enabled() {
        // An AI tool that waited for the lock may find tool sync off by now.
        // Set by the environment, the saved switch has no say.
        if ai_caller || std::env::var_os("WENLAN_RULESYNC").is_some() {
            return Err(ServerError::ValidationError(
                wenlan_core::rulesync_personal::SYNC_OFF.into(),
            ));
        }
        switched_on = Some(
            SwitchedOnToAdopt::new().map_err(|error| ServerError::Internal(error.to_string()))?,
        );
    }
    let has_db = state.read().await.db.is_some();
    // Adopt syncs right after it, so it needs the lines too. Only a Restore,
    // which puts back files as they were, and a setup with no library on
    // this computer have none.
    let generated = if has_db && !matches!(operation, Operation::Restore(_)) {
        personal_rules::tool_lines_within(&state, personal_rules::LIBRARY_WAIT).await?
    } else {
        crate::skill_grow::ToolFileLines::nothing_generated()
    };
    let empty_page_rules = page_serial.is_some()
        && generated.page_lines_empty()
        && has_db
        && personal_rules::page_rules_unanswered()?
        && !personal_rules::merge_snapshot_within(&state)
            .await?
            .has_candidates();
    let auto_share_after = matches!(operation, Operation::Sync | Operation::Adopt(_));
    let sync_checkouts = matches!(operation, Operation::Sync) && has_db;
    let result = tokio::task::spawn_blocking(move || {
        let setup = if matches!(operation, Operation::Restore(_)) {
            Setup::system()?
        } else {
            Setup::system_ready()?
        };
        let was_started = switched_on.is_some() && !setup.never_brought_in();
        let result: Result<RulesSyncReport> = match operation {
            Operation::Adopt(request) => {
                if ai_caller || request.confirmed_plan_id.is_some() {
                    let home = request
                        .home
                        .as_deref()
                        .context("A confirmed adoption needs the tool home")?;
                    let plan = setup.preview_adoption(home)?;
                    validate_confirmed_adoption(&request, &plan)?;
                }
                let caller = if ai_caller {
                    SyncCaller::Agent
                } else {
                    SyncCaller::Person
                };
                setup.adopt_then_sync(
                    has_db,
                    || {
                        let report = setup.adopt(&request, &generated)?;
                        if empty_page_rules {
                            setup.mark_empty_page_rules().context(TOOLS_SYNCED)?;
                        }
                        Ok(report)
                    },
                    || setup.sync_for_caller(&generated, caller),
                )
            }
            Operation::Share(request) => {
                let approval = &request.approval;
                if ai_caller || approval.confirmed_plan_id.is_some() {
                    let home = approval
                        .home
                        .as_deref()
                        .context("A confirmed share needs the tool home")?;
                    let plan = setup.preview_share(home, request.keep_rule.as_deref())?;
                    validate_confirmed_share(approval, &plan)?;
                }
                setup.share(&request, &generated, !ai_caller)
            }
            Operation::Restore(options) => setup.restore_with_options(options),
            Operation::Sync => {
                let caller = if ai_caller {
                    SyncCaller::Agent
                } else {
                    SyncCaller::Person
                };
                let first = setup.sync_for_caller(&generated, caller)?;
                let report = sync_then_send(
                    caller == SyncCaller::Agent,
                    first,
                    rulesync_registry::has_waiting_agent_save(&setup.data)?,
                    || setup.send_plain_edits(&generated),
                    || setup.sync_for_caller(&generated, caller),
                );
                if empty_page_rules {
                    setup.mark_empty_page_rules().context(TOOLS_SYNCED)?;
                }
                Ok(report)
            }
            Operation::Review(request) => {
                if ai_caller && setup.hook_review(&request.id)? {
                    anyhow::bail!(HOOK_REVIEW_PERSON_ONLY);
                }
                setup.review(&request, &generated)
            }
        };
        if let Ok(report) = &result {
            // Each thing a sync could not deliver is in the log too, so a
            // tile's reason can be traced to the sync that met it.
            // Once per state: the same line is not logged again each sync.
            for (message, notice) in newly_undelivered(&report.blocked, &report.blocked_codes) {
                tracing::warn!(code = ?notice.code, "[rules setup] sync left this undelivered: {message}");
            }
        }
        if let Some(switched_on) = &mut switched_on {
            switched_on.keep = SwitchedOnToAdopt::keeps_on(
                !setup.never_brought_in(),
                was_started,
                result.is_ok(),
            );
        }
        if auto_share_after && result.is_ok() {
            auto_share_logged(auto_share_after_sync);
        }
        // The lock goes last, and only when the work is done, even if the
        // request was dropped.
        drop(switched_on);
        drop(page_serial);
        result
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?;
    let mut result = result.map_err(personal_rules::server_error)?;
    if sync_checkouts {
        let (db, page_root) = {
            let state = state.read().await;
            (
                state.db.clone().ok_or(ServerError::DbNotInitialized)?,
                state.lint_config.page_root().map(|path| path.to_path_buf()),
            )
        };
        if let crate::skill_grow::ToolFiles::NotUpdated(reason) =
            crate::skill_grow::sync_rules_files_reporting(&db, page_root.as_deref()).await
        {
            result.block(Code::CheckoutNeedsReview, reason);
        }
    }
    Ok(Json(result))
}

/// What a sync does with a tool's copy whose whole folder is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GoneCopy {
    /// Not gone: delivered as usual.
    NotGone,
    /// Gone from a tool that is gone itself, or one the person left the
    /// skill out of: nothing is written there.
    Skip,
    /// Written again from what Wenlan holds.
    PutBack,
    /// The person removed it there: left out of that tool.
    LeftOut,
}

/// What `Setup::gone_copy` weighs besides the disk: the person's skip list,
/// and the tool folders a skill removal of Wenlan's own has not finished.
struct GoneKnown {
    left_out: BTreeSet<PathBuf>,
    unfinished: BTreeSet<PathBuf>,
}

/// The undelivered lines a sync reports that the sync before it did not:
/// a line stuck on the same cause is logged when it first appears, not on
/// every sync after (the background sync runs every few seconds).
fn newly_undelivered<'a>(
    blocked: &'a [String],
    codes: &'a [RulesSetupNotice],
) -> Vec<(&'a String, &'a RulesSetupNotice)> {
    static LAST: std::sync::Mutex<BTreeSet<String>> = std::sync::Mutex::new(BTreeSet::new());
    newly_undelivered_in(&LAST, blocked, codes)
}

/// [`newly_undelivered`] against the lines kept in `last`, so a test reads
/// its own state, never the one the running syncs change.
fn newly_undelivered_in<'a>(
    last: &std::sync::Mutex<BTreeSet<String>>,
    blocked: &'a [String],
    codes: &'a [RulesSetupNotice],
) -> Vec<(&'a String, &'a RulesSetupNotice)> {
    let mut last = last.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let now: BTreeSet<String> = blocked.iter().cloned().collect();
    let new = blocked
        .iter()
        .zip(codes)
        .filter(|(message, _)| !last.contains(*message))
        .collect();
    *last = now;
    new
}

fn auto_share_after_sync() -> Result<()> {
    let setup = Setup::system()?;
    let session = RenderSession::new(&setup.binary);
    auto_share_after_sync_in(&setup, |renderer, skills| {
        setup.render_skills(&session, renderer, skills)
    })
}

fn auto_share_after_sync_in(
    setup: &Setup,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<()> {
    // A skill the person added to one tool by hand since is held first, so
    // the share below gives it to the other tools with Undo (UX-SKILL-42).
    if let Err(error) = setup.take_in_new_tool_skills() {
        tracing::warn!("Could not take in new tool skills after sync: {error:#}");
    }
    share::clear_stale_skill_share_preferences(setup)?;
    let (names, _) = unreasoned_unshared_skill_names_in(setup)?;
    share::auto_share_unreasoned_skills(setup, names, &render)?;
    setup.prune_stale_skill_share_undo(&render)
}

/// A plain edit a tool made is sent on without a question (UX-SKILL-44,
/// UX-SKILL-45), also when no page reads the review list: the sync then
/// reports what is left. The first pass already happened: a second that
/// fails leaves its report standing, and one that works keeps what the first
/// wrote and said. Either way the report names the files the send wrote.
fn sync_then_send(
    for_agent: bool,
    mut report: RulesSyncReport,
    waiting_save: bool,
    send: impl FnOnce() -> PlainEditsSent,
    again: impl FnOnce() -> Result<RulesSyncReport>,
) -> RulesSyncReport {
    if report.blocked.is_empty() && !waiting_save {
        return report;
    }
    let sent = send();
    if sent.answered {
        match again() {
            Ok(after) => report = after_sending(report, sent.written, after),
            Err(_) => {
                report.written = merge_written_paths(report.written, sent.written, Vec::new());
            }
        }
        // Only the person undoes: an AI tool's report leaves out the way.
        for (said, undo) in sent.notes {
            report.message.push('\n');
            report.message.push_str(&said);
            if !for_agent {
                report.message.push(' ');
                report.message.push_str(&undo);
            }
        }
    }
    report
}

/// The report after sending plain edits: the second pass's state, with the
/// first pass and sent paths in front unless the second pass owns that path.
fn after_sending(
    first: RulesSyncReport,
    sent: Vec<String>,
    mut after: RulesSyncReport,
) -> RulesSyncReport {
    after.written = merge_written_paths(first.written, sent, after.written);
    if first.message.contains(&after.message) {
        after.message = first.message;
    } else if !after.message.contains(&first.message) {
        after.message = format!("{}\n{}", first.message, after.message);
    }
    after
}

/// Keep first-pass paths before sent paths, except paths the final pass owns.
/// Deduplicate each pass in order, with the final pass taking precedence.
fn merge_written_paths(first: Vec<String>, sent: Vec<String>, after: Vec<String>) -> Vec<String> {
    let after_paths: std::collections::BTreeSet<_> = after.iter().cloned().collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut written = first
        .into_iter()
        .chain(sent)
        .filter(|path| !after_paths.contains(path))
        .filter(|path| seen.insert(path.clone()))
        .collect::<Vec<_>>();
    for path in after {
        if seen.insert(path.clone()) {
            written.push(path);
        }
    }
    written
}

/// What a sync's last step says when it fails after the tool files were
/// written.
const TOOLS_SYNCED: &str =
    "The tool files were updated, but Wenlan could not record that there are no page rules yet";

/// What [`sync_from_pages`] did for the tool files.
pub(crate) enum PageDelivery {
    /// The tool setup on this computer was never adopted, so nothing is written.
    NotAdopted,
    /// The files were synced; `waiting` of them wait for local review.
    Synced { waiting: usize },
}

pub(crate) fn sync_from_pages(
    generated: &crate::skill_grow::ToolFileLines,
    empty: bool,
) -> Result<PageDelivery> {
    let setup = Setup::system()?;
    if empty {
        setup.mark_empty_page_rules()?;
    }
    if !setup
        .load_if_present()?
        .is_some_and(|manifest| manifest.adopted)
    {
        return Ok(PageDelivery::NotAdopted);
    }
    let report = setup.sync_for_caller(generated, SyncCaller::Background)?;
    // A one-tool skill is shared after this sync too, not only after one the
    // person or an AI tool ran; its failure never stops the delivery.
    auto_share_logged(auto_share_after_sync);
    if !report.blocked.is_empty() {
        tracing::warn!(
            files = report.blocked.len(),
            "[rules setup] some deliveries are waiting for local review"
        );
    }
    Ok(PageDelivery::Synced {
        waiting: report.blocked.len(),
    })
}

pub(crate) struct DeliveryStatus {
    pub path: PathBuf,
    pub at: Option<i64>,
    pub blocked: Option<&'static str>,
}

pub(crate) fn delivery_status() -> BTreeMap<String, DeliveryStatus> {
    let Ok(setup) = Setup::system() else {
        return BTreeMap::new();
    };
    setup.delivery_status()
}

fn recorded_delivery(
    home: &FileRoot,
    path: &Path,
    delivery: &Delivery,
) -> (Option<i64>, Option<&'static str>) {
    match home.read(path, true) {
        Ok(actual) if delivery.delivered.matches_live(&actual) => (Some(delivery.at), None),
        Ok(Snapshot::Symlink { .. }) => (None, Some("symlink_requires_adoption")),
        Ok(Snapshot::Directory { .. }) => (None, Some("not_a_file")),
        Ok(Snapshot::Absent) => (None, Some("managed_file_missing")),
        Ok(Snapshot::File { .. } | Snapshot::SettingsDigest { .. }) => {
            (None, Some("local_edit_pending"))
        }
        Err(error) if error.kind() == std::io::ErrorKind::FileTooLarge => {
            (None, Some("file_too_large"))
        }
        Err(_) => (None, Some("not_readable")),
    }
}

pub(crate) fn tool_label(target: &PersonalTarget) -> RulesSetupTool {
    RulesSetupTool {
        id: target.agent.into(),
        name: target.tool.display_name().into(),
    }
}

pub(crate) fn tool_for_path(path: &Path) -> Option<&'static PersonalTarget> {
    if path == Path::new(".claude.json") || path == Path::new(".mcp.json") {
        return personal_target("claudecode");
    }
    PERSONAL_TARGETS
        .iter()
        .filter_map(|target| {
            std::iter::once(target.folder())
                .chain(target.skill_roots().map(Path::new))
                .filter(|root| path.starts_with(root))
                .map(|root| root.components().count())
                .max()
                .map(|specificity| (specificity, target))
        })
        .fold(None, |best, candidate| match best {
            Some((specificity, _)) if specificity >= candidate.0 => best,
            _ => Some(candidate),
        })
        .map(|(_, target)| target)
}

/// Add one sentence to a report's message: the sentence before it ends with
/// one period, whether or not it had its own ("settings.." never shows).
fn add_sentence(message: &mut String, sentence: &str) {
    let kept = message.trim_end().trim_end_matches('.').len();
    message.truncate(kept);
    if !message.is_empty() {
        message.push_str(". ");
    }
    message.push_str(sentence);
}

fn adoption_with_settings_token(adoption: &str, settings: &str) -> Result<String> {
    fingerprint(&(adoption, settings))
}

/// The personal tool id for an agent id (`claude-code`) or a tool id.
fn kept_tool_id(name: &str) -> Result<&'static str> {
    PERSONAL_TARGETS
        .iter()
        .find(|target| target.agent == name || target.id == name)
        .map(|target| target.id)
        .with_context(|| format!("{name} is not a tool Wenlan sets up"))
}

/// A one-tool plan's token never passes for a full Bring in, or the reverse.
fn one_tool_token(adoption: &str, tool: &str) -> Result<String> {
    fingerprint(&("one tool", adoption, tool))
}

fn agent_for_target(target: &str) -> &str {
    personal_target(target).map_or(target, |tool| tool.agent)
}

fn path_blocked(blocked: &BTreeSet<PathBuf>, path: &Path) -> bool {
    path.ancestors()
        .any(|candidate| blocked.contains(candidate))
}

pub(crate) use storage::saved_rules_unreadable;

/// Whether a daemon error message is the refusal for saved rules that can't
/// be read. The store logs that condition once itself.
pub(crate) fn names_unreadable_saved_rules(message: &str) -> bool {
    message.contains(storage::SAVED_RULES_UNREADABLE)
}

#[derive(Debug)]
pub(crate) struct UnsupportedRulesyncState;

impl std::fmt::Display for UnsupportedRulesyncState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "Unsupported or damaged rulesync state. Run `wenlan rules restore` with the build that wrote it and the same tool home and data directory. Then archive the old rulesync data and adopt again.",
        )
    }
}

impl std::error::Error for UnsupportedRulesyncState {}

#[derive(Debug, Default)]
struct BroughtInRuleNotes {
    moved_tools: Vec<String>,
    stayed_local_tools: Vec<String>,
    kept_local_tools: Vec<String>,
}

impl BroughtInRuleNotes {
    fn moved(&self) -> bool {
        !self.moved_tools.is_empty()
    }
}

/// Old sync wrote this section even without the legacy block markers. Strip
/// only its project groups, before Bring in can share them as authored rules.
fn strip_old_project_section(text: &mut String) {
    use wenlan_core::skill_grow::{lines_outside_code_fences, TOOL_RULES_END, TOOL_RULES_START};
    let mut marked = false;
    let mut remove = Vec::new();
    for (range, line) in lines_outside_code_fences(text) {
        match line {
            TOOL_RULES_START => marked = true,
            TOOL_RULES_END => marked = false,
            "## Rules for one project" => {
                let mut lines = text[range.start..].split_inclusive('\n');
                let mut offset = range.start + lines.next().unwrap().len();
                let mut end = range.start;
                let mut group = false;
                let mut generated = marked;
                for raw in lines {
                    offset += raw.len();
                    let line = raw.trim_end_matches(['\r', '\n']);
                    if line.is_empty() {
                        group = false;
                    } else if line.starts_with(crate::skill_grow::OLD_PROJECT_INTRO) {
                        generated = true;
                    } else if generated && line.starts_with("Project ") && line.ends_with(':') {
                        group = true;
                    } else if group
                        && (line.starts_with("- ")
                            || line.ends_with(crate::skill_grow::OLD_PROJECT_MORE))
                    {
                        end = offset;
                    } else {
                        break;
                    }
                }
                if end > range.start {
                    remove.push(range.start..end);
                }
            }
            _ => {}
        }
    }
    for range in remove.into_iter().rev() {
        text.replace_range(range, "");
    }
}

/// Portable lines in a tool's own overlay are shared on Bring in. The
/// classifier keeps imports, credentials, tool references and Markdown
/// structures local; an explicit Keep only answer also stays local.
fn apply_brought_in_rule_defaults(
    adoption: &mut Adoption,
    manifest: Option<&Manifest>,
    home: &Path,
) -> Result<BroughtInRuleNotes> {
    let kept = manifest.map(|manifest| &manifest.kept_share_rules);
    let saved_tool_only = manifest.map(|manifest| &manifest.master.unenrolled_overlays);
    let mut notes = BroughtInRuleNotes::default();
    let mut moved = Vec::new();
    let mut imported_lines_by_tool: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    if let Some(lines) = &adoption.claude_imported_rules {
        for line in lines {
            *imported_lines_by_tool
                .entry("claudecode".into())
                .or_default()
                .entry(line.clone())
                .or_default() += 1;
        }
    }
    let mut imported_shared = None;
    let root = FileRoot::open_home(home)?;
    for path in &adoption.imported_rule_paths {
        if let Ok(snapshot) = root.read(path, true) {
            if let Ok(text) = text(&snapshot) {
                if path == Path::new(".agents/AGENTS.md") {
                    let mut safe = String::new();
                    let credential_lines = credential_line_numbers(text)
                        .into_iter()
                        .collect::<BTreeSet<_>>();
                    for (index, line) in text.split_inclusive('\n').enumerate() {
                        if !credential_lines.contains(&(index + 1)) {
                            safe.push_str(line);
                        }
                    }
                    strip_old_project_section(&mut safe);
                    imported_shared = Some(safe);
                    continue;
                }
                for (tool, loaded) in &adoption.loaded_by_tool {
                    if loaded.contains(path) {
                        let counts = imported_lines_by_tool.entry(tool.clone()).or_default();
                        for line in text.lines() {
                            *counts.entry(line.to_owned()).or_default() += 1;
                        }
                    }
                }
            }
        }
    }
    // When Claude imports the canonical shared file, that file is the shared
    // source of truth. A stale generated copy in another tool must not become
    // shared again or be written into Claude's file on re-projection.
    let canonical_source_imported = imported_shared.is_some();
    if let Some(imported_shared) = &imported_shared {
        let pointer_lines = adoption
            .read_when_needed
            .values()
            .map(|item| item.when.as_str())
            .collect::<BTreeSet<_>>();
        let canonical = imported_shared
            .split_inclusive('\n')
            .filter(|raw| {
                let line = raw.strip_suffix('\n').unwrap_or(raw).trim_end_matches('\r');
                !pointer_lines
                    .iter()
                    .any(|when| read_when_needed_pointer_matches(line, when))
            })
            .collect::<String>();
        let canonical_lines = canonical
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>();
        let current_lines = adoption
            .shared
            .lines()
            .map(str::trim)
            .collect::<BTreeSet<_>>();
        let current_ordered = adoption
            .shared
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(str::trim)
            .collect::<Vec<_>>();
        let canonical_ordered = canonical_lines
            .iter()
            .map(|line| line.trim())
            .collect::<Vec<_>>();
        let already_shared = canonical_ordered.is_empty()
            || current_ordered
                .windows(canonical_ordered.len())
                .any(|window| window == canonical_ordered);
        if !already_shared {
            // Core can replace a followed pointer with a read-when-needed
            // item. Only treat the selected source as parsed when *every*
            // missing canonical line is such a pointer, backed by its item.
            // An unrelated pointer cannot hide a distinct canonical rule.
            let mut ordered_current = current_ordered.iter();
            let parsed_source = canonical_lines.iter().all(|line| {
                if !current_lines.contains(line.trim())
                    && pointer_line_backed_by_items(
                        line,
                        &adoption.read_when_needed,
                        &adoption.shared,
                    )
                {
                    true
                } else {
                    ordered_current.any(|current| *current == line.trim())
                }
            });
            if !parsed_source {
                // A read-when-needed item can belong to any imported source, so
                // its presence cannot prove the canonical source was selected.
                // Merge plain lines. Refuse a structured overlap whose boundaries
                // cannot be reconstructed without changing the person's Markdown.
                let overlaps = canonical_lines
                    .iter()
                    .any(|line| current_lines.contains(line.trim()));
                let structured = canonical
                    .lines()
                    .chain(adoption.shared.lines())
                    .any(|line| {
                        let line = line.trim_start();
                        line.starts_with(['#', '-', '*', '+', '>'])
                            || line.starts_with("```")
                            || line.starts_with("~~~")
                    });
                ensure!(
                !overlaps || !structured,
                "Imported shared rules overlap as Markdown. Reconcile those files before Bring in."
            );
                let other =
                    wenlan_core::rulesync_adopt::without_shared(&canonical, &adoption.shared);
                adoption.shared = wenlan_core::rulesync_personal::join_text(&canonical, &other);
            }
        }
        for overlay in adoption.overlays.values_mut() {
            *overlay = without_exact_imported_shared_block(&canonical, overlay);
        }
    }

    // A followed pointer can come from the shared source itself. Remove that
    // source line as well as tool-local copies; projection adds the generated
    // read-when-needed pointer from the imported item.
    let imported_whens = adoption
        .read_when_needed
        .values()
        .map(|item| item.when.as_str())
        .collect::<BTreeSet<_>>();
    if !imported_whens.is_empty() {
        let mut shared = String::with_capacity(adoption.shared.len());
        for raw in adoption.shared.split_inclusive('\n') {
            let line = raw.strip_suffix('\n').unwrap_or(raw).trim_end_matches('\r');
            let is_generated_pointer = is_read_when_needed_pointer_line(line)
                && imported_whens
                    .iter()
                    .any(|when| read_when_needed_pointer_matches(line, when));
            if !is_generated_pointer {
                shared.push_str(raw);
            }
        }
        adoption.shared = shared;
    }

    // A pointer left in a newly installed tool file is still that tool's
    // instruction. It was deliberately not followed during an extension
    // Bring in, so keep it out of the shared layer too.
    let targets = adoption.overlays.keys().cloned().collect::<Vec<_>>();
    for target in targets {
        let Some(overlay) = adoption.overlays.get_mut(&target) else {
            continue;
        };
        let generated_pointers = adoption
            .read_when_needed
            .iter()
            .filter(|(_, item)| item.applies_to(&target))
            .map(|(_, item)| item.when.as_str())
            .collect::<BTreeSet<_>>();
        let imported_remaining = RefCell::new(
            imported_lines_by_tool
                .get(&target)
                .cloned()
                .unwrap_or_default(),
        );
        let in_stale_shared_section = RefCell::new(false);
        let classified =
            wenlan_core::rulesync_personal::sharing::overlay_lines_with(overlay, |line| {
                let stale = canonical_source_imported
                    && is_stale_shared_section_line(
                        line,
                        &mut in_stale_shared_section.borrow_mut(),
                    );
                let imported = !stale
                    && imported_remaining
                        .borrow_mut()
                        .get_mut(line)
                        .is_some_and(|count| {
                            if *count > 0 {
                                *count -= 1;
                                true
                            } else {
                                false
                            }
                        });
                if stale
                    || imported
                    || is_read_when_needed_pointer_line(line)
                    || saved_tool_only.is_some_and(|saved| saved.contains(&target))
                {
                    Some(wenlan_core::rulesync_personal::sharing::LocalReason::Imported)
                } else if kept.is_some_and(|kept| kept.contains(line)) {
                    Some(wenlan_core::rulesync_personal::sharing::LocalReason::KeptByPerson)
                } else {
                    None
                }
            });
        if classified.is_empty() {
            continue;
        }
        let mut classified = classified.into_iter();
        let mut remaining = String::with_capacity(overlay.len());
        for raw in overlay.split_inclusive('\n') {
            let line = raw.strip_suffix('\n').unwrap_or(raw).trim_end_matches('\r');
            if line.trim().is_empty() {
                remaining.push_str(raw);
                continue;
            }
            let Some((classified_line, reason)) = classified.next() else {
                remaining.push_str(raw);
                continue;
            };
            if generated_pointers
                .iter()
                .any(|when| read_when_needed_pointer_matches(classified_line, when))
            {
                continue;
            }
            match reason {
                None => {
                    if !adoption
                        .shared
                        .lines()
                        .any(|shared| shared.trim() == line.trim())
                        && !moved
                            .iter()
                            .any(|shared: &String| shared.trim() == line.trim())
                    {
                        moved.push(line.to_owned());
                    }
                    let name = personal_target(&target)
                        .map(|target| target.tool.display_name().to_owned())
                        .unwrap_or_else(|| target.clone());
                    if !notes.moved_tools.contains(&name) {
                        notes.moved_tools.push(name);
                    }
                }
                Some(wenlan_core::rulesync_personal::sharing::LocalReason::KeptByPerson) => {
                    let name = personal_target(&target)
                        .map(|target| target.tool.display_name().to_owned())
                        .unwrap_or_else(|| target.clone());
                    if !notes.kept_local_tools.contains(&name) {
                        notes.kept_local_tools.push(name);
                    }
                    remaining.push_str(raw);
                }
                Some(_) => {
                    let name = personal_target(&target)
                        .map(|target| target.tool.display_name().to_owned())
                        .unwrap_or_else(|| target.clone());
                    if !notes.stayed_local_tools.contains(&name) {
                        notes.stayed_local_tools.push(name);
                    }
                    remaining.push_str(raw);
                }
            }
        }
        *overlay = remaining;
    }
    if !moved.is_empty() {
        adoption.shared = wenlan_core::rulesync_personal::join_text(
            &adoption.shared,
            &format!("{}\n", moved.join("\n")),
        );
    }

    // Existing copies in other overlays are already represented by the newly
    // shared layer. Remove only ordinary duplicate rules; retain duplicates
    // that the classifier says must stay local (for example imported lines).
    let shared = adoption.shared.clone();
    for target in adoption.overlays.keys().cloned().collect::<Vec<_>>() {
        let Some(overlay) = adoption.overlays.get(&target).cloned() else {
            continue;
        };
        let mut protected = BTreeSet::new();
        let owner = rulesync_layers::RepeatOwner::tool(&target);
        let repeats = rulesync_layers::repeated_shared_rule_keys(&overlay, &shared, &owner);
        let mut occurrences = BTreeMap::<String, usize>::new();
        let imported_remaining = RefCell::new(
            imported_lines_by_tool
                .get(&target)
                .cloned()
                .unwrap_or_default(),
        );
        let in_stale_shared_section = RefCell::new(false);
        for (line, reason) in
            wenlan_core::rulesync_personal::sharing::overlay_lines_with(&overlay, |line| {
                let stale = canonical_source_imported
                    && is_stale_shared_section_line(
                        line,
                        &mut in_stale_shared_section.borrow_mut(),
                    );
                let imported = !stale
                    && imported_remaining
                        .borrow_mut()
                        .get_mut(line)
                        .is_some_and(|count| {
                            if *count > 0 {
                                *count -= 1;
                                true
                            } else {
                                false
                            }
                        });
                if stale
                    || imported
                    || is_read_when_needed_pointer_line(line)
                    || saved_tool_only.is_some_and(|saved| saved.contains(&target))
                {
                    Some(wenlan_core::rulesync_personal::sharing::LocalReason::Imported)
                } else if kept.is_some_and(|kept| kept.contains(line)) {
                    Some(wenlan_core::rulesync_personal::sharing::LocalReason::KeptByPerson)
                } else {
                    None
                }
            })
        {
            let raw = line.trim_end_matches(['\r', '\n']).to_owned();
            let ordinal = occurrences.entry(raw).or_default();
            *ordinal += 1;
            if reason.is_some() {
                let key = rulesync_layers::shared_line_key(line, *ordinal);
                if repeats.contains(&key) {
                    protected.insert(key);
                }
            }
        }
        let cleaned =
            rulesync_layers::remove_repeated_shared_lines(&overlay, &shared, &owner, &protected)?;
        adoption.overlays.insert(target, cleaned);
    }
    Ok(notes)
}

fn without_exact_imported_shared_block(shared: &str, tool: &str) -> String {
    if shared.is_empty() {
        return tool.to_owned();
    }
    let eligible = rulesync_layers::standalone_rule_lines(tool);
    for (at, _) in tool.match_indices(shared) {
        if at != 0 && tool.as_bytes()[at - 1] != b'\n' {
            continue;
        }
        let end = at + shared.len();
        if end < tool.len() && !shared.ends_with('\n') && tool.as_bytes()[end] != b'\n' {
            continue;
        }
        let first = tool[..at].bytes().filter(|byte| *byte == b'\n').count();
        let count = shared.lines().count();
        if eligible
            .get(first..first + count)
            .is_some_and(|lines| lines.iter().all(|line| *line))
        {
            return format!("{}{}", &tool[..at], &tool[end..]);
        }
    }
    tool.to_owned()
}

fn is_read_when_needed_pointer_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    (lower.contains(": read ") || lower.contains(": see ")) && lower.contains(".md")
}

fn read_when_needed_pointer_matches(line: &str, when: &str) -> bool {
    is_read_when_needed_pointer_line(line)
        && line.split_once(':').is_some_and(|(actual, _)| {
            actual.trim().trim_start_matches(['-', '*', '+']).trim() == when
        })
}

fn pointer_line_backed_by_items(
    line: &str,
    items: &BTreeMap<String, wenlan_core::rulesync_personal::ReadWhenNeeded>,
    parsed_shared: &str,
) -> bool {
    let lower = line.to_ascii_lowercase();
    if items.is_empty() || !(lower.contains("read ") || lower.contains("see ")) {
        return false;
    }
    let mut paths = line.match_indices(".md").peekable();
    if paths.peek().is_none() {
        return false;
    }
    let mut last_end = 0;
    for (at, _) in paths {
        let stem = line[..at]
            .rsplit(|ch: char| !ch.is_ascii_alphanumeric() && ch != '-' && ch != '_')
            .next()
            .unwrap_or_default();
        if !items.contains_key(stem) {
            return false;
        }
        last_end = at + 3;
    }
    let trailing = line[last_end..].trim_matches(|ch: char| {
        ch.is_whitespace() || matches!(ch, '.' | ',' | ';' | ':' | '`' | ')' | ']')
    });
    trailing.is_empty() || parsed_shared.contains(trailing)
}

/// Keep the stale `# Shared` Markdown section from another tool local when
/// Claude imports a changed canonical shared file. The body remains intact in
/// its source tool and cannot be promoted into Claude's projection.
fn is_stale_shared_section_line(line: &str, in_section: &mut bool) -> bool {
    let line = line.trim();
    if line == "# Shared" {
        *in_section = true;
        return true;
    }
    if line.starts_with('#') {
        *in_section = false;
        return false;
    }
    *in_section
}

/// Re-render enrolled tool files from the transformed master before staging
/// their bytes. Without this, the manifest records the new layers while the
/// adoption transaction writes the old discovered file contents.
fn reproject_brought_in_rule_files(adoption: &mut Adoption, home: &Path) -> Result<()> {
    let master = PersonalMaster::new(adoption);
    for target in PERSONAL_TARGETS {
        let path = Path::new(target.rules.destination);
        let Some(file) = adoption.files.get_mut(path) else {
            continue;
        };
        let text = master.rule_text(target.id, crate::skill_grow::AUTHORED_ONLY, home)?;
        file.after = if matches!(file.before, AdoptionEntry::Missing) && text.trim().is_empty() {
            AdoptionEntry::Missing
        } else {
            AdoptionEntry::File(text.into_bytes())
        };
    }
    Ok(())
}

fn append_brought_in_rule_notes(plan: &mut AdoptionPlan, notes: &BroughtInRuleNotes) {
    let mut push = |code: Code, tools: &[String], note: &str| {
        let index = plan.note_codes.len();
        plan.note_codes.push(RulesSetupNotice {
            code,
            tools: tools.to_vec(),
            path: None,
        });
        plan.notes.insert(index, note.into());
    };
    if notes.moved() {
        push(
            Code::BroughtInRulesShared,
            &notes.moved_tools,
            &format!(
                "Bring in will share rules from {} with your tools.",
                notes.moved_tools.join(", ")
            ),
        );
    }
    if !notes.stayed_local_tools.is_empty() {
        push(
            Code::BroughtInRulesStayedLocal,
            &notes.stayed_local_tools,
            "Some rules stayed in their tool because they come from an imported file, point to another file, name a tool, belong to Markdown content that must stay together, or were already saved as tool-only.",
        );
    }
    if !notes.kept_local_tools.is_empty() {
        push(
            Code::BroughtInRulesKeptLocal,
            &notes.kept_local_tools,
            "Some rules stayed in their tool because you chose Keep only.",
        );
    }
}

impl Setup {
    /// No setup is in use here and no backup waits to be restored.
    fn never_brought_in(&self) -> bool {
        self.load_if_present().is_ok_and(|manifest| {
            manifest.is_none_or(|manifest| !manifest.adopted && manifest.backup.is_empty())
        })
    }

    fn initial_status() -> RulesSetupStatus {
        RulesSetupStatus {
            enabled: true,
            can_adopt: true,
            tools: PERSONAL_TARGETS
                .iter()
                .map(|target| RulesToolStatus {
                    tool: tool_label(target),
                    state: RulesToolState::NotManaged,
                    counts: RulesToolCounts::default(),
                    reason_code: None,
                })
                .collect(),
            ..Default::default()
        }
    }

    #[cfg(test)]
    fn status(&self) -> Result<RulesSetupStatus> {
        self.status_for_caller(true)
    }

    /// Saved rules that can't be read give one plain state instead of an
    /// error. Nothing is read further or written; the person starts over.
    fn status_for_caller(&self, person: bool) -> Result<RulesSetupStatus> {
        match self.stored_status(person) {
            Err(error) if storage::saved_rules_unreadable(&error) => Ok(RulesSetupStatus {
                enabled: true,
                notes: vec![format!(
                    "{} The rulesync folder is {}.",
                    storage::SAVED_RULES_UNREADABLE,
                    self.data.display()
                )],
                notice_codes: vec![RulesSetupNotice {
                    path: Some(self.data.display().to_string()),
                    ..Code::SavedRulesUnreadable.into()
                }],
                ..Default::default()
            }),
            status => status,
        }
    }

    fn stored_status(&self, person: bool) -> Result<RulesSetupStatus> {
        let mut status = Self::initial_status();
        if self.load_if_present()?.is_none() {
            return Ok(status);
        }
        let _lock = self.lock_quick()?;
        let Some(mut manifest) = self.load_if_present()? else {
            return Ok(status);
        };
        if manifest.key_skills_dropped || !manifest.key_blobs_to_remove.is_empty() {
            self.save(&manifest)?;
            storage::remove_key_blobs(
                &self.data_files()?.with_private_directories(),
                &self.data,
                &manifest,
            )?;
            manifest.key_blobs_to_remove.clear();
            manifest.key_skills_dropped = false;
            self.save(&manifest)?;
        }
        status.adopted = manifest.adopted;
        status.bring_in_undo_id = manifest.bring_in_rule_undo.as_ref().and_then(|receipt| {
            (manifest.personal_rule_history.last() == Some(&receipt.current_version))
                .then(|| receipt.previous_version.clone())
        });
        status.notes.clone_from(&manifest.keys.notes);
        if !manifest.keys.intents.is_empty() {
            status.notes.push(format!(
                "Sharing {} server(s) that may contain a key was interrupted. The next rules sync checks them.",
                manifest.keys.intents.len()
            ));
        }
        status.can_adopt = manifest.adopted || manifest.settings_only || manifest.backup.is_empty();
        status.can_restore = manifest.adopted || !manifest.backup.is_empty();
        if manifest.adopted {
            status.last_checked_at = watch::last_checked_at();
        }
        let root = self.home_files()?;
        let mut stale_key_receipt = false;
        let mut affected = BTreeSet::new();
        // Why each tool needs review, for the first source that marked it.
        let mut why = BTreeMap::new();
        for share in &manifest.keys.shares {
            if !self.key_share_receipt_matches_live(&root, share)? {
                stale_key_receipt = true;
                let name = share
                    .key
                    .name
                    .last()
                    .map(String::as_str)
                    .unwrap_or("server");
                let catalog = wenlan_core::rulesync_settings::personal::Catalog::read(&self.home)?;
                let location = catalog
                    .locations
                    .iter()
                    .find(|location| location.path == share.destination);
                let destination_tool = location
                    .and_then(|location| personal_target(location.tool))
                    .map_or("the receiving tool", |target| target.tool.display_name());
                if let Some(target) = location.and_then(|location| personal_target(location.tool)) {
                    affected.insert(target.tool);
                    why.entry(target.tool).or_insert(Code::KeyShareChanged);
                }
                let note = format!(
                    "{name} in {destination_tool} was removed or changed since sharing. Review both tools before syncing."
                );
                if !status.notes.contains(&note) {
                    status.notes.push(note);
                }
            }
        }
        let Pullback {
            drafts,
            cards,
            blocked,
            credentials,
        } = inspect(&self.home, &self.data, &root, &manifest)?;
        status.notes.extend(
            credentials
                .keys()
                .map(|path| credential_reason(&manifest, path))
                .chain(credential_notes(
                    manifest
                        .credentials
                        .skills
                        .keys()
                        .filter(|path| kept_skill_asset(&root, path)),
                )),
        );
        status.in_sync = manifest.adopted
            && drafts.is_empty()
            && blocked.is_empty()
            && manifest.pending.is_empty()
            && manifest.extension_paths.is_empty()
            && manifest.delivery_issues.is_empty()
            && manifest.scope_reviews.is_empty()
            && manifest.shared_rule_proposals.is_empty();
        status.in_sync &= !stale_key_receipt;
        // Only what a sync itself fixes: a pending or failed write, an
        // unfinished addition, a tool edit no card waits on, or a tool not
        // given the saved rules yet. A held file, a card, a scope review, a
        // shared-rule proposal or a stale key receipt waits for the person,
        // and a sync leaves each as it is.
        let waits_for_person: BTreeSet<&Path> = blocked
            .keys()
            .map(PathBuf::as_path)
            .chain(
                cards
                    .iter()
                    .flat_map(|card| card.paths.iter().map(PathBuf::as_path)),
            )
            .chain(
                manifest
                    .current_scope_reviews()
                    .map(|review| review.path.as_path()),
            )
            .collect();
        let edit_without_card = group_drafts(&drafts)
            .iter()
            .any(|group| !needs_conflict_card(&drafts, group));
        status.sync_needed = manifest.adopted
            && (edit_without_card
                || !manifest.pending.is_empty()
                || !manifest.extension_paths.is_empty()
                || !manifest.delivery_issues.is_empty()
                || (!manifest.settings_only
                    && !deliveries_match_master_except(&manifest, |path| {
                        waits_for_person.contains(path.as_path())
                    })));
        if manifest.adopted && !manifest.settings_only && !deliveries_match_master(&manifest) {
            status.in_sync = false;
            let note = format!(
                "Shared rules are saved in Wenlan but are not delivered to every managed tool. Run `{SYNC_COMMAND}` and resolve any delivery problems."
            );
            if !status.notes.contains(&note) {
                status.notes.push(note);
            }
        }
        // A tool that needs review says why, also where no card can answer it.
        let reasons: Vec<(PathBuf, Code)> = cards
            .iter()
            .filter(|card| card.wire.reason_code == Some(Code::RuleFileRemoved))
            .flat_map(|card| {
                card.paths
                    .iter()
                    .map(|path| (path.clone(), Code::RuleFileRemoved))
            })
            .chain(blocked.iter().filter_map(|(path, (code, _))| match code {
                Code::RuleFileLinked => Some((path.clone(), Code::RuleFileLinked)),
                Code::ReadFailed => Some((path.clone(), Code::RuleFileUnreadable)),
                // Not UTF-8 is not "can't be read": keep its own reason.
                Code::RuleEncoding => Some((path.clone(), Code::RuleEncoding)),
                _ => None,
            }))
            .chain(
                credentials
                    .keys()
                    .filter(|path| manifest.delivered.contains_key(*path))
                    .map(|path| (path.clone(), Code::RuleFileCredential)),
            )
            .collect();
        let removed = cards
            .iter()
            .filter(|card| card.wire.reason_code == Some(Code::RuleFileRemoved))
            .flat_map(|card| &card.paths)
            .map(|path| {
                format!(
                    "{} Answer it with `{TO_REVIEW_COMMAND}`.",
                    removed_rule_file_reason(path)
                )
            });
        // Every other held file says why in the words a rule plan repeats
        // when it skips that tool; a key in it has its own note above.
        let unreadable = blocked
            .iter()
            .filter(|(path, _)| !credentials.contains_key(*path))
            .map(|(path, (_, reason))| format!("{}: {reason}", path.display()));
        for note in removed.chain(unreadable).collect::<Vec<_>>() {
            if !status.notes.contains(&note) {
                status.notes.push(note);
            }
        }
        status
            .proposals
            .extend(cards.into_iter().map(|card| card.wire));
        status
            .proposals
            .extend(scope_cards(&manifest, &self.home, |review| {
                manifest.delivered.contains_key(&review.path)
                    && !blocked.contains_key(&review.path)
                    && !drafts.iter().any(|draft| draft.path == review.path)
            })?);
        let view = personal_settings::View::read(&self.home, &root, &manifest)?;
        status.mcp_key_notices = view.key_notices(&manifest);
        let settings = self.personal_setting_proposals(&view, &manifest)?;
        status.in_sync &= settings.is_empty();
        // A settings file whose change waits for the person's answer needs
        // that answer, not a sync; any other settings file still counts.
        let settings_waiting: BTreeSet<String> = settings
            .iter()
            .flat_map(|card| card.files.iter().cloned())
            .collect();
        status.proposals.extend(settings);
        let enrolled: BTreeSet<&str> = PERSONAL_TARGETS
            .iter()
            .filter(|target| manifest.master.enrolls_target(target.id))
            .map(|target| target.id)
            .collect();
        let skill_reviews = rulesync_registry::pending_skill_reviews(self, &enrolled)?;
        // A skill proposal for one tool marks that tool. One for every tool
        // (a shared skill an AI saved) is a row on the Skills list: it is not
        // a rule file of any tool, so it marks none (UX-SKILL-19).
        for proposal in &skill_reviews {
            if let Some(tool) = review_list::proposal_tool(proposal) {
                affected.insert(tool);
                why.entry(tool).or_insert(Code::SkillWaiting);
            }
        }
        status.in_sync &= skill_reviews.is_empty()
            && manifest.stages.is_empty()
            && manifest.settings_batch.is_none();
        // An interrupted stage or settings write is finished by a sync; a
        // skill review waits for the person.
        status.sync_needed |=
            manifest.adopted && !(manifest.stages.is_empty() && manifest.settings_batch.is_none());
        let mut skills = BTreeMap::<&str, BTreeSet<&Path>>::new();
        for (path, delivery) in manifest.active_deliveries() {
            let Some(target) = tool_for_path(path) else {
                continue;
            };
            let row = status
                .tools
                .iter_mut()
                .find(|row| row.tool.id == target.agent)
                .expect("tool catalog");
            match &delivery.kind {
                // A file the person kept removed delivers no rules.
                Kind::Rule { .. }
                    if matches!(
                        delivery.observed.as_ref().unwrap_or(&delivery.delivered),
                        Snapshot::Absent
                    ) => {}
                Kind::Rule { source, .. } => row.counts.rules += tool_rule_count(source),
                Kind::PersonalFile => match location_of(path).map(|location| location.feature) {
                    Some(PersonalFeature::Commands) => row.counts.commands += 1,
                    Some(PersonalFeature::Subagents) => row.counts.subagents += 1,
                    None => (),
                },
                Kind::Skill | Kind::RegistrySkill { .. } | Kind::TeamSkill { .. } => {
                    // Only an installed entry file counts. Keeping its path relative to
                    // the skill root counts the same name in both Codex roots once.
                    if let Some(entry) = target
                        .skill_roots()
                        .find_map(|base| path.strip_prefix(base).ok())
                        .filter(|entry| {
                            entry.components().count() == 2 && entry.ends_with("SKILL.md")
                        })
                        .filter(|_| matches!(root.file_stamp(path), Ok(Some(_))))
                    {
                        skills.entry(target.agent).or_default().insert(entry);
                    }
                }
                Kind::Settings => {
                    let current = root.read(path, false)?;
                    if !delivery.delivered.matches_live(&current) {
                        affected.insert(target.tool);
                        why.entry(target.tool).or_insert(Code::SettingsChanged);
                        status.in_sync = false;
                        // Cards name a settings file by its parts joined with "/".
                        let shown = path
                            .iter()
                            .map(|part| part.to_string_lossy())
                            .collect::<Vec<_>>()
                            .join("/");
                        status.sync_needed |= !settings_waiting.contains(&shown);
                    }
                    if let Snapshot::File { bytes, .. } = current {
                        row.counts.mcp +=
                            wenlan_core::rulesync_settings::mcp_server_count(path, &bytes);
                    }
                }
                _ => continue,
            }
            if row.state == RulesToolState::NotManaged {
                row.state = RulesToolState::UpToDate;
            }
        }
        for row in &mut status.tools {
            row.counts.skills = skills.get(row.tool.id.as_str()).map_or(0, BTreeSet::len);
        }
        // MCP servers Wenlan manages in place, without a whole-file delivery.
        for (tool, count) in personal_settings::managed_mcp_counts(&self.home, &manifest)? {
            let Some(target) = personal_target(tool) else {
                continue;
            };
            if let Some(row) = status
                .tools
                .iter_mut()
                .find(|row| row.tool.id == target.agent)
            {
                row.counts.mcp += count;
                if row.state == RulesToolState::NotManaged {
                    row.state = RulesToolState::UpToDate;
                }
            }
        }
        // Each source names its own reason, so a tool never needs review
        // for no stated reason.
        let sources: [(Vec<&PathBuf>, Option<Code>); 4] = [
            (blocked.keys().collect(), None),
            (
                manifest
                    .pending
                    .iter()
                    .map(|entry| &entry.path)
                    .chain(manifest.stages.keys())
                    .collect(),
                Some(Code::WriteInterrupted),
            ),
            (
                manifest.delivery_issues.keys().collect(),
                Some(Code::DeliveryFailed),
            ),
            (
                drafts.iter().map(|draft| &draft.path).collect(),
                Some(Code::ToolEditWaiting),
            ),
        ];
        for (paths, code) in sources {
            for path in paths {
                if let Some(target) = tool_for_path(path) {
                    affected.insert(target.tool);
                    if let Some(code) = code {
                        why.entry(target.tool).or_insert(code);
                    }
                }
            }
        }
        for file in status.proposals.iter().flat_map(|card| &card.files) {
            let path = Path::new(file);
            if let Some(target) = tool_for_path(path) {
                affected.insert(target.tool);
                why.entry(target.tool).or_insert(Code::ToolEditWaiting);
                status.review_tools.insert(file.clone(), tool_label(target));
            }
        }
        for target in PERSONAL_TARGETS
            .iter()
            .filter(|target| affected.contains(&target.tool))
        {
            if let Some(row) = status
                .tools
                .iter_mut()
                .find(|row| row.tool.id == target.agent)
            {
                row.state = RulesToolState::NeedsReview;
                row.reason_code = why.get(&target.tool).copied();
            }
        }
        // A tool that keeps its own rule file is still managed: it needs no
        // attention, and its row says Wenlan doesn't update that file.
        for tool in &manifest.master.kept_own_rule_files {
            let Some(target) = personal_target(tool) else {
                continue;
            };
            if let Some(row) = status
                .tools
                .iter_mut()
                .find(|row| row.tool.id == target.agent)
            {
                if row.state == RulesToolState::NotManaged {
                    row.state = RulesToolState::UpToDate;
                }
                row.reason_code = Some(Code::RuleFileOwnVersion);
            }
        }
        for (path, code) in reasons {
            if let Some(row) = tool_for_path(&path).and_then(|target| {
                status
                    .tools
                    .iter_mut()
                    .find(|row| row.tool.id == target.agent)
            }) {
                row.reason_code = Some(code);
            }
        }
        if person && !manifest.key_skills_notice.is_empty() {
            status.notes.push(format!("Wenlan stopped keeping these skills because a file looks like it holds a key: {}. They stay in your tools.", manifest.key_skills_notice.join(", ")));
            manifest.key_skills_notice.clear();
            self.save(&manifest)?;
        }
        if person && manifest.rule_import_notice_pending {
            status.notes.push(RULE_IMPORT_NOTICE.into());
            status.rule_import_finished = true;
            manifest.rule_import_notice_pending = false;
            self.save(&manifest)?;
        }
        if person && manifest.team_rules_moved_notice_pending {
            status.notes.push(TEAM_RULES_MOVED_NOTICE.into());
            manifest.team_rules_moved_notice_pending = false;
            self.save(&manifest)?;
        }
        if person {
            status
                .notes
                .extend(dead_pointer_notes(&self.home, &manifest));
        }
        status.applied = personal_rules::applied::result_lines(&manifest);
        status.waiting_plans = personal_rules::pending_page_plans(self)?
            .into_iter()
            .map(|plan| wenlan_types::rulesync::WaitingRulePlan {
                id: plan.id,
                expires_at: plan.expires_at,
                proposer: plan.proposer,
                page_merge: plan.page_merge.is_some(),
            })
            .collect();
        Ok(status)
    }

    fn key_share_receipt_matches_live(
        &self,
        root: &FileRoot,
        share: &key_shares::KeyShare,
    ) -> Result<bool> {
        use wenlan_core::rulesync_settings::personal::{same_key_server, Catalog};

        let catalog = Catalog::read(&self.home)?;
        let Some(from) = catalog
            .locations
            .iter()
            .find(|location| location.path == share.source)
        else {
            return Ok(false);
        };
        let Some(to) = catalog
            .locations
            .iter()
            .find(|location| location.path == share.destination)
        else {
            return Ok(false);
        };
        if from.tool != share.tool {
            return Ok(false);
        }
        let Ok(source_file) = personal_settings::read(&self.home, root, from) else {
            return Ok(false);
        };
        let Ok(destination_file) = personal_settings::read(&self.home, root, to) else {
            return Ok(false);
        };
        let Some(source) = source_file.doc.entry(&share.source_key) else {
            return Ok(false);
        };
        let Some(destination) = destination_file.doc.entry(&share.key) else {
            return Ok(false);
        };
        Ok(same_key_server(from.tool, source, to.tool, destination))
    }

    fn delivery_status(&self) -> BTreeMap<String, DeliveryStatus> {
        let Ok(home) = self.home_files() else {
            return BTreeMap::new();
        };
        let mut tools = BTreeMap::new();
        for candidate in PERSONAL_TARGETS {
            let path = Path::new(candidate.rules.destination);
            if matches!(home.read(path, true), Ok(Snapshot::Symlink { .. })) {
                tools.insert(
                    candidate.agent.into(),
                    DeliveryStatus {
                        path: self.home.join(path),
                        at: None,
                        blocked: Some("symlink_requires_adoption"),
                    },
                );
            }
        }
        let Ok(Some(manifest)) = self.load() else {
            return tools;
        };
        for (path, delivery) in manifest.active_deliveries() {
            let Kind::Rule { target, .. } = &delivery.kind else {
                continue;
            };
            let (mut at, mut blocked) = recorded_delivery(&home, path, delivery);
            if let Some(issue) = manifest
                .delivery_issues
                .get(path)
                .filter(|_| blocked.is_none())
            {
                at = None;
                blocked = Some(issue.label());
            }
            tools.insert(
                agent_for_target(target).into(),
                DeliveryStatus {
                    path: self.home.join(path),
                    at,
                    blocked,
                },
            );
        }
        tools
    }
}

#[cfg(test)]
pub(crate) fn seed_recorded_key_temp_for_shared_edits_get_test() -> Result<PathBuf> {
    let setup = Setup::system_read_only()?;
    std::fs::create_dir_all(&setup.home)?;
    std::fs::create_dir_all(&setup.data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&setup.data, std::fs::Permissions::from_mode(0o700))?;
    }
    let adoption = discover_adoption(&setup.home)?;
    let mut manifest = Manifest::new(PersonalMaster::new(&adoption), BTreeMap::new());
    let temp = key_shares::begin_write(
        &setup,
        &mut manifest,
        Path::new(".claude.json"),
        Vec::new(),
        &Snapshot::Absent,
    )?;
    let path = setup.home.join(temp);
    std::fs::write(&path, b"recorded temporary key file")?;
    Ok(path)
}

/// Sync first so each named skill's folder is on the review list as it stands
/// now, then share it, then deliver.
pub(crate) fn share_tool_skills_now(
    names: Vec<String>,
) -> Result<Option<(wenlan_types::skill_registry::SkillImportResult, Vec<String>)>> {
    let setup = Setup::system()?;
    if !setup.data.join("personal.json").is_file() {
        return Ok(None);
    }
    sync_registry_now()?;
    let session = RenderSession::new(&setup.binary);
    let render =
        |renderer: &str, skills: &SkillPackages| setup.render_skills(&session, renderer, skills);
    let (result, elsewhere) = rulesync_registry::share_tool_skills(&setup, names, render);
    Ok(Some(share_held_skills(&setup, result, elsewhere, &render)))
}

pub(crate) fn undo_tool_skill_share_now(name: String) -> Result<String> {
    let setup = Setup::system()?;
    let session = RenderSession::new(&setup.binary);
    let render =
        |renderer: &str, skills: &SkillPackages| setup.render_skills(&session, renderer, skills);
    setup.undo_one_skill_share(&name, &render)
}

pub(crate) fn dismiss_tool_skill_share_now(name: &str) -> Result<bool> {
    Setup::system()?.dismiss_one_skill_share(name)
}

pub(crate) fn skill_share_source_tool(name: &str) -> Result<Option<String>> {
    let setup = Setup::system_read_only()?;
    Ok(setup.load_if_present()?.and_then(|manifest| {
        manifest
            .skill_share_undo
            .get(name)
            .map(|undo| undo.source_tool.clone())
    }))
}

fn pending_skill_share_names_from_manifest(manifest: &Manifest) -> Vec<String> {
    manifest.skill_share_undo.keys().cloned().collect()
}

fn unreasoned_unshared_skill_names_in(setup: &Setup) -> Result<(Vec<String>, BTreeSet<String>)> {
    let Some(manifest) = setup.load_if_present()? else {
        return Ok((Vec::new(), BTreeSet::new()));
    };
    let enrolled = setup.enrolled_target_ids()?;
    // A skill the person kept for one tool from its card stays there.
    let kept_for = rulesync_registry::kept_for_tools_only(&setup.data)?;
    let ignored = rulesync_registry::ignored_skill_folders(&setup.data)?;
    let names = if enrolled.len() < 2 {
        Vec::new()
    } else {
        // Every copy of a name counts: the setup may hold the shared
        // folder's copy and a tool's own identical copy as two entries.
        let mut by_name = BTreeMap::<&str, Vec<&wenlan_core::rulesync_adopt::AdoptedSkill>>::new();
        for skill in &manifest.master.skills {
            by_name.entry(skill.name.as_str()).or_default().push(skill);
        }
        by_name
            .into_iter()
            .filter(|(name, entries)| {
                // A held skill reaches enrolled tools added later unless the
                // person chose to keep it in its current tools. A tool whose
                // folder of that name is on the skip list is left out, not lacking.
                let lacking = enrolled.iter().any(|target| {
                    !entries
                        .iter()
                        .any(|skill| skill.locations.contains_key(*target))
                        && !personal_target(target).is_some_and(|spec| {
                            spec.skill_roots().any(|root| {
                                ignored.contains(&std::path::Path::new(root).join(name))
                            })
                        })
                });
                lacking
                    && !manifest.skill_keep_only.contains(*name)
                    && !kept_for.contains_key(*name)
                    && !manifest.skill_share_reasons.contains_key(*name)
                    && entries.iter().any(|skill| {
                        skill
                            .targets
                            .iter()
                            .any(|target| enrolled.contains(target.as_str()))
                    })
            })
            .map(|(name, _)| name.to_owned())
            .collect()
    };
    Ok((names, enrolled.into_iter().map(str::to_owned).collect()))
}

/// The names "Use in all tools" found no new-skill folder for. One the
/// setup already holds for some tools is copied to the rest (it stays one
/// skill, so later edits flow); one saved for a single tool is refused, since
/// taking it in again would hold it twice. Any other name is the caller's.
/// The rules a tool's text hands out, as the Rules page counts them: a group
/// with no list item (one plain sentence) is one rule, so every reader agrees.
fn tool_rule_count(text: &str) -> usize {
    rulesync_team::rule_groups(text)
        .iter()
        .map(|group| group.rules.max(1))
        .sum()
}

fn share_held_skills(
    setup: &Setup,
    mut result: wenlan_types::skill_registry::SkillImportResult,
    names: Vec<String>,
    render: &impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> (wenlan_types::skill_registry::SkillImportResult, Vec<String>) {
    let kept = rulesync_registry::kept_skill_names(&setup.data).unwrap_or_default();
    let kept_for = rulesync_registry::kept_for_tools_only(&setup.data).unwrap_or_default();
    let held: BTreeSet<String> = setup
        .load_if_present()
        .ok()
        .flatten()
        .map(|manifest| {
            manifest
                .master
                .skills
                .into_iter()
                .filter(|skill| !share::is_old_wenlan_copy(skill))
                .map(|skill| skill.name.clone())
                .collect()
        })
        .unwrap_or_default();
    let mut elsewhere = Vec::new();
    for name in names {
        if !held.contains(&name)
            && setup
                .load_if_present()
                .ok()
                .flatten()
                .is_some_and(|manifest| {
                    manifest
                        .master
                        .skills
                        .iter()
                        .any(|skill| skill.name == name && share::is_old_wenlan_copy(skill))
                })
        {
            result.failed.push((
                name.clone(),
                format!(
                    "{name} stays where it is: {}",
                    share::OLD_WENLAN_COPY_REASON
                ),
            ));
            continue;
        }
        // The person kept a skill the setup holds in one tool from its card,
        // and now wants it in all: that choice no longer holds it back.
        if kept_for.contains_key(&name) && held.contains(&name) {
            if let Err(error) = rulesync_registry::remove_saved_source_in(setup, &name) {
                result.failed.push((name, format!("{error:#}")));
                continue;
            }
        }
        // A copy the person removed by hand from a tool goes back first.
        let put_back = match setup.put_back_removed_copies(&name, None, render) {
            Ok(put_back) => put_back,
            Err(error) => {
                result.failed.push((name, format!("{error:#}")));
                continue;
            }
        };
        match setup.share_one_skill(&name, render) {
            Ok(false) if put_back => result.imported.push(name),
            Ok(true) => {
                // In every tool again: no tool the person left it out of
                // (or removed it from) is left out any more.
                if let Err(error) = lift_left_out(setup, &name) {
                    tracing::warn!(skill = %name, "[skills] could not lift a tool the skill was left out of: {error:#}");
                }
                result.imported.push(name)
            }
            Ok(false) if kept.contains(&name) => result.failed.push((
                name.clone(),
                format!("{name} stays where it is: it is a skill saved in Wenlan, and a saved skill can't be given to more tools from here yet"),
            )),
            Ok(false) => elsewhere.push(name),
            Err(error) => result.failed.push((name, format!("{error:#}"))),
        }
    }
    (result, elsewhere)
}

/// Take the folders a skill is in now off the person's skip list, after
/// Use in all tools gave it to every tool.
fn lift_left_out(setup: &Setup, name: &str) -> Result<()> {
    let _lock = setup.lock()?;
    let Some(manifest) = setup.load_if_present()? else {
        return Ok(());
    };
    let folders: Vec<PathBuf> = manifest
        .master
        .skills
        .iter()
        .filter(|skill| skill.name == name)
        .flat_map(|skill| skill.locations.values().flatten().cloned())
        .collect();
    rulesync_registry::take_back_kept_copies(&setup.data, &folders)
}

pub(crate) fn sync_registry_now() -> Result<RulesSyncReport> {
    let setup = Setup::system()?;
    let session = RenderSession::new(&setup.binary);
    sync_registry_in(
        &setup,
        |renderer, skills| setup.render_skills(&session, renderer, skills),
        auto_share_after_sync,
    )
}

/// Before a skill Wenlan installed or saved is removed: the person's own
/// copies of that name stay in their tools (UX-SKILL-42).
pub(crate) fn leave_own_copies(name: &str) -> Result<()> {
    Setup::system()?.leave_own_copies(name).map(drop)
}

/// The sync that takes a removed skill out of the tools. Returns the tools
/// that still hold the person's own copy; no other tool gets it.
pub(crate) fn sync_removed_skill(name: &str) -> Result<Vec<String>> {
    let setup = Setup::system()?;
    let session = RenderSession::new(&setup.binary);
    sync_removed_skill_in(
        &setup,
        name,
        |renderer, skills| setup.render_skills(&session, renderer, skills),
        auto_share_after_sync,
    )
}

fn sync_removed_skill_in(
    setup: &Setup,
    name: &str,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    auto_share: impl FnOnce() -> Result<()>,
) -> Result<Vec<String>> {
    let mut own = Ok(Vec::new());
    sync_registry_in(setup, render, || {
        own = setup.leave_own_copies(name);
        // Without the marks the share would give the copy to every tool.
        if own.is_ok() {
            auto_share()?;
        }
        Ok(())
    })?;
    let own = own?;
    // A copy Wenlan wrote and the person edited is still in its tool: the
    // caller reports it, so nothing is dropped yet.
    if own.is_empty() && registry_pending_paths_in(setup, name)?.is_empty() {
        setup.drop_taken_in_without_folders(name)?;
    }
    Ok(own)
}

/// Whether a tool's copy of a skill folder is exactly what Wenlan delivered
/// there: every delivered file unchanged and nothing added.
pub(crate) fn skill_copy_matches_delivery(setup: &Setup, folder: &Path) -> Result<bool> {
    let manifest = setup.load()?.context("run wenlan rules adopt first")?;
    let receipts: BTreeMap<_, _> = manifest
        .delivered
        .iter()
        .filter(|(path, _)| path.starts_with(folder))
        .collect();
    if receipts.is_empty() {
        return Ok(false);
    }
    let home = setup.home_files()?;
    let mut seen = BTreeSet::new();
    let mut pending = vec![folder.to_path_buf()];
    while let Some(path) = pending.pop() {
        if !receipts.keys().any(|key| key.starts_with(&path)) {
            return Ok(false);
        }
        let receipt = receipts.get(&path).map(|delivery| &delivery.delivered);
        if receipt.is_none_or(Snapshot::is_directory) {
            let Ok(children) = home.children(&path) else {
                return Ok(false);
            };
            pending.extend(children);
        } else if home.read(&path, true).ok().as_ref() != receipt {
            return Ok(false);
        }
        seen.insert(path);
    }
    Ok(receipts.iter().all(|(path, delivery)| {
        matches!(delivery.delivered, Snapshot::Absent) || seen.contains(*path)
    }))
}

/// Deliver installed skills, then share one-tool skills that have no
/// reason to stay. The share is a follow-up: its failure is logged and never
/// fails the install, removal or share that asked for this sync.
pub(crate) fn sync_registry_in(
    setup: &Setup,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    auto_share: impl FnOnce() -> Result<()>,
) -> Result<RulesSyncReport> {
    let mut result = report("Adopt the tool setup before delivering installed skills");
    if !setup.data.join("personal.json").is_file() {
        return Ok(result);
    }
    let _lock = setup.lock()?;
    let Some(mut manifest) = setup.load()? else {
        return Ok(result);
    };
    rulesync_registry::check_skill_format(&setup.data)?;
    let root = setup.home_files()?;
    setup.recover(&root, &mut manifest)?;
    ensure!(manifest.adopted, "finish restoring the local setup first");
    result.message = "Checked installed skills".into();
    let blocked = setup.pull_back(&root, &mut manifest, &mut result, false, None, &render)?;
    let saved = rulesync_registry::saved_skill_deliveries(&setup.data)?;
    setup.sync_registry(&root, &mut manifest, &blocked, &mut result, &saved, render)?;
    setup.skills_went_back(&manifest)?;
    drop(_lock);
    auto_share_logged(auto_share);
    Ok(result)
}

/// Run the automatic share after a sync; a failure is logged, not returned.
fn auto_share_logged(auto_share: impl FnOnce() -> Result<()>) {
    if let Err(error) = auto_share() {
        tracing::warn!("Could not check one-tool skills after sync: {error:#}");
    }
}

/// The rules every tool uses, as last saved, read without waiting for the
/// rules lock (only reads); `None` when they cannot be read now.
pub(crate) fn own_shared_rules_now() -> Option<String> {
    Setup::system_read_only()
        .ok()?
        .load_if_present()
        .ok()
        .map(|manifest| {
            manifest
                .map(|manifest| manifest.master.shared)
                .unwrap_or_default()
        })
}

/// The team skills the last sync held back from the AI tools, and why
/// (UX-SKILL-SHARE-2). Only reads.
pub(crate) fn team_skills_held() -> BTreeMap<String, wenlan_types::team::TeamSkillHeld> {
    Setup::system_read_only()
        .ok()
        .and_then(|setup| setup.load_if_present().ok().flatten())
        .map(|manifest| manifest.team_skills_held)
        .unwrap_or_default()
}

/// The skill folders Wenlan placed in the AI tools for a team that are
/// still exactly as placed, by path under the tool home (UX-SKILL-SHARE-3).
/// They are the team's, so the scan of the person's own tool skills leaves
/// them out. A placed folder the person changed, or their own skill put back
/// at that path, is theirs to bring in and is listed. Before the first sync
/// that places one, or with no setup, nothing. Only reads.
pub(crate) fn team_skill_folders() -> BTreeSet<PathBuf> {
    let Ok(setup) = Setup::system_read_only() else {
        return BTreeSet::new();
    };
    let Ok(Some(manifest)) = setup.load_if_present() else {
        return BTreeSet::new();
    };
    let Ok(root) = setup.home_files() else {
        return BTreeSet::new();
    };
    team_skill_folders_in(&root, &manifest)
}

fn team_skill_folders_in(root: &FileRoot, manifest: &Manifest) -> BTreeSet<PathBuf> {
    team_skills::unchanged_team_skill_folders(root, manifest)
}

/// The copies of the team's skill `name` that Wenlan placed in the AI tools
/// and the person changed since, one per distinct copy (UX-SKILL-SHARE-4).
/// Only reads; no setup gives none.
pub(crate) fn changed_team_skill_copies(name: &str) -> Vec<BTreeMap<String, Vec<u8>>> {
    let Ok(setup) = Setup::system_read_only() else {
        return Vec::new();
    };
    let Ok(Some(manifest)) = setup.load_if_present() else {
        return Vec::new();
    };
    let Ok(root) = setup.home_files() else {
        return Vec::new();
    };
    team_skills::changed_team_skill_copies(&root, &manifest, name)
}

/// The names of the skills the tool setup holds (taken in from a tool, or
/// saved in Wenlan). Only reads; no setup gives none.
pub(crate) fn personal_skill_names() -> BTreeSet<String> {
    let Ok(setup) = Setup::system_read_only() else {
        return BTreeSet::new();
    };
    personal_skill_names_in(&setup)
}

/// [`personal_skill_names`] for the setup `setup`.
pub(crate) fn personal_skill_names_in(setup: &Setup) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = setup
        .load_if_present()
        .ok()
        .flatten()
        .map(|manifest| {
            manifest
                .master
                .skills
                .into_iter()
                .map(|skill| skill.name)
                .collect()
        })
        .unwrap_or_default();
    names.extend(rulesync_registry::kept_skill_names(&setup.data).unwrap_or_default());
    names
}

/// The managed AI tools whose folder holds each named skill now, by the name
/// a person knows the tool by. Only reads; a name that is not one plain
/// folder name, or a setup that cannot be read, gives nothing.
pub(crate) fn skill_holders(names: &[String]) -> BTreeMap<String, Vec<String>> {
    let Ok(setup) = Setup::system_read_only() else {
        return BTreeMap::new();
    };
    let Ok(Some(manifest)) = setup.load_if_present() else {
        return BTreeMap::new();
    };
    skill_holders_in(&setup.home, &manifest, names)
}

fn skill_holders_in(
    home: &Path,
    manifest: &Manifest,
    names: &[String],
) -> BTreeMap<String, Vec<String>> {
    let plain = |name: &str| {
        let mut parts = Path::new(name).components();
        matches!(
            (parts.next(), parts.next()),
            (Some(std::path::Component::Normal(_)), None)
        )
    };
    names
        .iter()
        .filter(|name| plain(name))
        .map(|name| {
            let adopted = manifest
                .master
                .skills
                .iter()
                .find(|held| &held.name == name && !share::is_old_wenlan_copy(held));
            let holds = |folder: &Path| home.join(folder).join("SKILL.md").is_file();
            let tools = PERSONAL_TARGETS
                .iter()
                .filter(|target| manifest.master.enrolls_target(target.id))
                .filter(|target| {
                    (!manifest.master.skills.iter().any(|held| {
                        &held.name == name
                            && share::is_old_wenlan_copy(held)
                            && held.targets.contains(target.id)
                    }) || manifest.master.skills.iter().any(|held| {
                        &held.name == name
                            && !share::is_old_wenlan_copy(held)
                            && held.targets.contains(target.id)
                    })) && target
                        .skill_roots()
                        .any(|root| holds(&Path::new(root).join(name)))
                        || adopted
                            .and_then(|held| held.locations.get(target.id))
                            .is_some_and(|folders| folders.iter().any(|folder| holds(folder)))
                })
                .map(|target| target.tool.display_name().to_owned())
                .collect();
            (name.clone(), tools)
        })
        .collect()
}

pub(crate) fn registry_delivery_status(name: &str) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let setup = Setup::system()?;
    if !setup.data.join("personal.json").is_file() {
        return Ok((Vec::new(), Vec::new()));
    }
    let Some(manifest) = setup.load()? else {
        return Ok((Vec::new(), Vec::new()));
    };
    let root = setup.home_files()?;
    let current = manifest
        .delivered
        .iter()
        .filter_map(|(path, record)| {
            let Kind::RegistryDirectory { name: installed } = &record.kind else {
                return None;
            };
            let skill_md = path.join("SKILL.md");
            (installed == name
                && manifest.delivered.get(&skill_md).is_some_and(|record| {
                    root.read(&skill_md, false)
                        .is_ok_and(|snapshot| snapshot == record.delivered)
                }))
            .then(|| setup.home.join(path))
        })
        .collect();
    let skipped = manifest
        .registry_skipped
        .get(name)
        .into_iter()
        .flatten()
        .map(|path| setup.home.join(path))
        .collect();
    Ok((current, skipped))
}

pub(crate) fn registry_pending_paths(name: &str) -> Result<Vec<PathBuf>> {
    registry_pending_paths_in(&Setup::system()?, name)
}

fn registry_pending_paths_in(setup: &Setup, name: &str) -> Result<Vec<PathBuf>> {
    if !setup.data.join("personal.json").is_file() {
        return Ok(Vec::new());
    }
    let Some(manifest) = setup.load()? else {
        return Ok(Vec::new());
    };
    let root = setup.home_files()?;
    Ok(manifest
        .delivered
        .iter()
        .filter_map(|(path, delivery)| {
            let (Kind::RegistryDirectory { name: installed }
            | Kind::RegistryAssetDirectory { name: installed }
            | Kind::RegistrySkill { name: installed }) = &delivery.kind
            else {
                return None;
            };
            (installed == name && !matches!(root.read(path, false), Ok(Snapshot::Absent)))
                .then(|| setup.home.join(path))
        })
        .collect())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum Kind {
    Rule {
        target: String,
        source: String,
        base: String,
        /// Byte offsets in base at the end of the shared and authored text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        authored_ends: Option<[usize; 2]>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        line_layers: Vec<rule_line_layers::Layer>,
    },
    SharedRuleSource,
    Skill,
    PersonalFile,
    Directory,
    Settings,
    // Settle entry ownership with the settings receipt, including on recovery.
    PersonalSettings {
        updates: Vec<personal_settings::Update>,
    },
    SettingsParent,
    RegistrySkill {
        name: String,
    },
    RegistryDirectory {
        name: String,
    },
    RegistryAssetDirectory {
        name: String,
    },
    RuleRevocation {
        accessible: BTreeSet<String>,
    },
    /// The full text of a read-when-needed rule, delivered under the home
    /// folder's `.wenlan/rules`. Tool rule files point to it.
    ReadWhenNeeded {
        name: String,
    },
    /// A file or folder of a skill a team's owner shared Everywhere, placed
    /// in a tool's skills folder on a teammate's computer
    /// (UX-SKILL-SHARE-2). `team` is a digest of the team's address.
    TeamSkill {
        team: String,
        name: String,
    },
}

impl Kind {
    fn rule(
        master: &PersonalMaster,
        target: &str,
        generated: &crate::skill_grow::ToolFileLines,
        source: String,
        home: &Path,
    ) -> Self {
        Self::Rule {
            target: target.to_owned(),
            source,
            base: master.base_rule_text(target, generated, home),
            authored_ends: Some([
                master.shared_rule_text(target).len(),
                master.authored_rule_text(target).len(),
            ]),
            line_layers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Delivery<Content = Vec<u8>> {
    kind: Kind,
    delivered: Snapshot<Content>,
    observed: Option<Snapshot<Content>>,
    // A person's decision used this observed version. A newer edit needs a
    // fresh decision while delivery of the reviewed version is outstanding.
    reviewed: bool,
    at: i64,
    /// Binds share approval to a rule version without hashing its contents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rule_revision: Option<String>,
}

impl Delivery {
    fn observe(&mut self, current: Snapshot) {
        self.observed = Some(current);
        if matches!(self.kind, Kind::Rule { .. }) {
            self.rule_revision = Some(uuid::Uuid::new_v4().simple().to_string());
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Pending<Content = Vec<u8>> {
    path: PathBuf,
    seen: Snapshot<Content>,
    desired: Snapshot<Content>,
    kind: Option<Kind>,
    allow_link: bool,
}

enum BatchMode {
    Adopt,
    Extend,
    Continue,
    Restore,
    SealRestore { extension_only: bool },
    Review,
    ShareRules(share_rules::RuleShareUpdate),
    PersonalRules(personal_rules::RulePlanUpdate),
    Settings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingStage {
    id: String,
    displaced: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RuleShareJournal {
    new_backups: BTreeSet<PathBuf>,
    undo_stages: BTreeMap<PathBuf, PendingStage>,
    attempted: usize,
}

impl PendingStage {
    fn options<'a>(
        &'a self,
        data: &'a FileRoot,
        allow_symlink: bool,
        verify_source: Option<&'a dyn Fn() -> std::io::Result<bool>>,
    ) -> ApplyOptions<'a> {
        ApplyOptions {
            allow_symlink,
            displaced: self.displaced.as_deref().map(|path| (data, path)),
            stage_id: Some(&self.id),
            verify_source,
        }
    }
}

#[derive(Default)]
struct BatchDirectories {
    parents: BTreeSet<PathBuf>,
    replaced: BTreeSet<PathBuf>,
}

impl BatchDirectories {
    fn record(&mut self, operation: &Pending) {
        self.record_change(&operation.path, &operation.seen, &operation.desired);
    }

    fn record_reverse(&mut self, operation: &Pending) {
        self.record_change(&operation.path, &operation.desired, &operation.seen);
    }

    fn record_change(&mut self, path: &Path, seen: &Snapshot, desired: &Snapshot) {
        if seen != desired {
            self.parents
                .extend(path.ancestors().skip(1).map(Path::to_owned));
            if seen.is_directory() && !desired.is_directory() {
                self.replaced.insert(path.to_owned());
            }
        }
    }

    fn sync(self, root: &FileRoot) -> Result<()> {
        let mut parents: Vec<_> = self.parents.into_iter().collect();
        parents.sort_unstable_by_key(|path| std::cmp::Reverse(path.components().count()));
        for path in parents {
            if !path_blocked(&self.replaced, &path) {
                root.sync_directory(&path)?;
            }
        }
        Ok(())
    }
}

/// Lines in the saved rules that point to a file a tool cannot find there
/// (UX-SKILL-29): Bring in before pointed files were followed kept them as
/// text, and a relative path in the shared rules stops resolving in another
/// tool's folder. One note for files Wenlan already keeps, one for the rest.
fn dead_pointer_notes(home: &Path, manifest: &Manifest) -> Vec<String> {
    use wenlan_core::rulesync_personal::{PersonalTarget, PERSONAL_TARGETS};
    let delivered: Vec<&PersonalTarget> = PERSONAL_TARGETS
        .iter()
        .filter(|target| {
            manifest
                .delivered
                .contains_key(Path::new(target.rules.destination))
        })
        .collect();
    let mut texts = vec![(
        manifest.master.shared.as_str(),
        delivered
            .iter()
            .map(|target| (target.id, target.folder()))
            .collect(),
    )];
    for (tool, overlay) in &manifest.master.overlays {
        if let Some(target) = delivered.iter().find(|target| target.id == tool) {
            texts.push((overlay.as_str(), vec![(target.id, target.folder())]));
        }
    }
    let (kept, missing): (Vec<_>, Vec<_>) = wenlan_core::rulesync_adopt::dead_pointers(home, texts)
        .into_iter()
        .partition(|dead| {
            dead.name
                .as_ref()
                .is_some_and(|name| manifest.master.read_when_needed.contains_key(name))
        });
    let list = |dead: &[wenlan_core::rulesync_adopt::DeadPointer]| {
        dead.iter()
            .map(|dead| {
                let tools: Vec<_> = dead
                    .tools
                    .iter()
                    .filter_map(|id| personal_target(id))
                    .map(|target| target.tool.display_name())
                    .collect();
                format!("`{}` (for {})", dead.target, tools.join(", "))
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut notes = Vec::new();
    if !kept.is_empty() {
        notes.push(format!(
            "These lines in your rules point to a file that isn't there, and Wenlan already keeps each one as a rule read when needed: {}. Ask your AI tool to remove those lines from your rules.",
            list(&kept)
        ));
    }
    if !missing.is_empty() {
        notes.push(format!(
            "These lines in your rules point to a file that isn't there for the tools named: {}. If you still have the file, ask your AI tool to bring it in as a rule read when needed; otherwise ask it to remove the line.",
            list(&missing)
        ));
    }
    notes
}

const RULE_IMPORT_NOTICE: &str = "Edit your shared rules in Wenlan from now on.";
const TEAM_RULES_MOVED_NOTICE: &str =
    "Team rules now appear only in your team's repositories, not in your global tool files.";

fn deliveries_match_master(manifest: &Manifest) -> bool {
    deliveries_match_master_except(manifest, |_| false)
}

/// Like [`deliveries_match_master`], leaving out the files `skip` names: a
/// held file is never written, so its delivery stays behind on purpose.
fn deliveries_match_master_except(manifest: &Manifest, skip: impl Fn(&PathBuf) -> bool) -> bool {
    manifest
        .active_deliveries()
        .filter(|(path, _)| !skip(path))
        .all(|(_, delivery)| {
            let Kind::Rule {
                target,
                base,
                authored_ends,
                ..
            } = &delivery.kind
            else {
                return true;
            };
            let Some([shared_end, _]) = authored_ends else {
                return legacy_delivery_matches(
                    base,
                    &manifest.master.authored_rule_text(target),
                    target,
                );
            };
            base.get(..*shared_end) == Some(manifest.master.shared_rule_text(target).as_str())
        })
}

/// A legacy delivery recorded no layer ends, so compare it with the whole
/// authored text (shared rules plus this tool's own lines). Only the
/// generated "How I work" section may follow it. A shared rule removed from
/// the end therefore still counts as a change to sync.
fn legacy_delivery_matches(base: &str, authored: &str, target: &str) -> bool {
    let header =
        "<!-- Managed by Wenlan. Use wenlan rules status --sync to collect local edits. -->\n\n";
    let (base, authored) = if matches!(target, "codexcli" | "codex") {
        (
            base.strip_prefix(header).unwrap_or(base),
            authored.strip_prefix(header).unwrap_or(authored),
        )
    } else {
        (base, authored)
    };
    base.strip_prefix(authored).is_some_and(|rest| {
        rest.is_empty() || rest.trim_start_matches('\n').starts_with("## How I work\n")
    })
}

/// Whose rules `target`'s own text is, for a word-for-word copy of a shared
/// rule: the tool's own headings, and the lines it shared itself.
fn repeat_owner<Content>(
    manifest: &Manifest<Content>,
    target: &str,
) -> rulesync_layers::RepeatOwner {
    let name = wenlan_core::rulesync_personal::personal_target(target)
        .map(|personal| personal.tool.display_name());
    rulesync_layers::RepeatOwner::tool(target).with_own_shared(
        manifest
            .shared_rule_lines
            .iter()
            .filter(|shared| Some(shared.tool.as_str()) == name || shared.tool == target)
            .flat_map(|shared| shared.lines.iter().map(String::as_str)),
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(deserialize = "Content: Deserialize<'de>"))]
struct Manifest<Content = Vec<u8>> {
    master: PersonalMaster<Content>,
    /// The exact per-tool copies made by a one-skill share, so its Undo can
    /// safely return the skill to its original tool.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    skill_share_undo: BTreeMap<String, SkillShareUndo>,
    /// The AI tools whose own skill folders held a skill when Bring in took
    /// it in, by skill name, when there were several; else the one tool a
    /// skill was shared from, once that share can no longer be undone.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    skill_found_in: BTreeMap<String, BTreeSet<String>>,
    /// A person's explicit Keep only answer suppresses automatic re-sharing.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    skill_keep_only: BTreeSet<String>,
    /// A one-time automatic share was refused by a concrete safety or
    /// ownership check; do not repeatedly retry it on every list read.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    skill_share_reasons: BTreeMap<String, String>,
    /// The skill's files version when each saved reason was recorded; a
    /// reason is dropped, and the share tried again, once the files change.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    skill_share_reason_versions: BTreeMap<String, String>,
    /// Origins are valid only for the exact layer digest they name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    personal_rule_origins: Vec<wenlan_types::personal_rules::PersonalRuleLayerOrigins>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    personal_rule_history: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bring_in_rule_undo: Option<BringInRuleUndo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    personal_rule_journal: Option<personal_rules::RuleHistoryJournal>,
    #[serde(
        default,
        skip_serializing_if = "personal_rules::PageRulesState::is_unanswered"
    )]
    page_rules: personal_rules::PageRulesState,
    /// The shared lines Wenlan had taken from pages were judged once more
    /// by the bar of UX-SKILL-51: only the person's own words.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    page_rules_rechecked: bool,
    /// The person said no to the one card that takes the older "How I work"
    /// heading out of their rules (UX-SKILL-31), so it is not offered again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    how_i_work_heading_kept: bool,
    /// Old manifests omitted the flag while the external source was followed.
    #[serde(
        rename = "shared_source_following",
        default = "default_legacy_source_following"
    )]
    legacy_source_following: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    rule_import_notice_pending: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    team_rules_moved_notice_pending: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    key_skills_notice: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    key_blobs_to_remove: Vec<String>,
    #[serde(skip)]
    key_skills_dropped: bool,
    /// A rule source can also be a tool's native rule path. Keep that file
    /// out of discovery when enrolling tools again.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    imported_rule_paths: BTreeSet<PathBuf>,
    /// For each tool that keeps its own rule file, the part Wenlan had
    /// written after the own lines when it was kept. Using the shared rules
    /// again takes that part out of the own lines, even where the page rules
    /// changed since.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    kept_written_parts: BTreeMap<String, String>,
    /// Every destination's original bytes, mode or exact link value. This
    /// whole map reaches disk before the first tool file changes.
    backup: BTreeMap<PathBuf, Snapshot<Content>>,
    /// Authored additions whose ownership outlives delivery baseline changes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    authored_rules: BTreeMap<PathBuf, restore_rules::AuthoredRules>,
    #[serde(default)]
    rule_origins_tracked: bool,
    /// A completed rule restore can differ from its immutable adoption snapshot.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    restored_rules: BTreeMap<PathBuf, Snapshot<Content>>,
    /// Rule files restore leaves as they are because the person changed a
    /// line from before Wenlan, each with the part Wenlan had written after
    /// the own lines.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    left_rule_files: BTreeMap<PathBuf, String>,
    /// Fingerprints of regular tool files left by a completed setup restore.
    /// They allow re-enrollment only while the exact restored bytes remain.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    restored_tool_file_fingerprints: BTreeMap<String, String>,
    /// The verified owner of each backed-up Windows entry. Older receipts
    /// without an owner keep their original bytes available for manual restore.
    #[cfg(windows)]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    windows_backup_owners: BTreeMap<PathBuf, Vec<u8>>,
    delivered: BTreeMap<PathBuf, Delivery<Content>>,
    pending: Vec<Pending<Content>>,
    stages: BTreeMap<PathBuf, PendingStage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rule_share: Option<RuleShareJournal>,
    recovery_issues: BTreeMap<PathBuf, String>,
    adopted: bool,
    /// Journaled destinations of an addition that has not enrolled yet.
    extension_paths: BTreeSet<PathBuf>,
    settings_only: bool,
    settings_batch: Option<settings::SettingsBatch>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    personal_settings: personal_settings::Source,
    registry_skipped: BTreeMap<String, BTreeSet<PathBuf>>,
    /// Team skills not put in the tools, and why (UX-SKILL-SHARE-2).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    team_skills_held: BTreeMap<String, wenlan_types::team::TeamSkillHeld>,
    /// Team skills in some tools only: by name, the tools (by target id)
    /// where the person's own skill of that name is used instead, as the
    /// last sync said it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    team_skills_yours_in: BTreeMap<String, BTreeSet<String>>,
    unmanaged_skills: BTreeSet<PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    unmanaged_personal_files: BTreeMap<PathBuf, String>,
    worktree_writes: BTreeMap<PathBuf, PathBuf>,
    scope_reviews: BTreeMap<String, ScopeReview>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    shared_rule_proposals: BTreeMap<PathBuf, rulesync_layers::ProposalReceipts>,
    // The watch can add a new card while keeping earlier cards intact.
    // Old manifests have at most one card per path and need no head entry.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    scope_review_heads: BTreeMap<PathBuf, String>,
    delivery_issues: BTreeMap<PathBuf, RuleDeliveryIssue>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    dismissed_skill_updates: BTreeMap<String, String>,
    /// Skill updates Wenlan took by itself, newest last, kept for Undo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    flowed_skill_updates: Vec<skill_update::Flowed<Content>>,
    /// Tool edits Wenlan sent to the other tools by itself, for Undo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sent_tool_changes: Vec<tool_change::Sent<Content>>,
    /// Rule lines a tool added that Wenlan shared by itself, for Undo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    shared_rule_lines: Vec<rule_line_share::Shared>,
    /// Rule lines the person chose to keep in their existing overlays.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    kept_share_rules: BTreeSet<String>,
    /// Duplicate shared rule lines explicitly restored from history. These
    /// survive sync so Undo does not immediately repeat the cleanup.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    kept_shared_duplicates: BTreeMap<String, BTreeSet<String>>,
    /// Changes Wenlan made to the person's rules by itself, newest last, the
    /// last 50. Saved at the same checkpoint as the rules they changed
    /// (UX-SKILL-51).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    auto_changes: Vec<wenlan_core::rule_auto::AutoChange>,
    /// What the person undid, so no pass does it again: each rule's words
    /// (case, spacing and punctuation taken out) and each memory
    /// (`preference:<id>`).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    auto_undone: BTreeSet<String>,
    /// Locations we can report without retaining the original text or its hash.
    #[serde(default, skip_serializing_if = "CredentialLocations::is_empty")]
    credentials: CredentialLocations,
    /// Servers that may hold a key, shared by name only. No value or hash.
    #[serde(default, skip_serializing_if = "key_shares::KeyState::is_empty")]
    keys: key_shares::KeyState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BringInRuleUndo {
    previous_version: String,
    current_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SkillShareUndo {
    source_tool: String,
    #[serde(default)]
    source_version: Option<String>,
    #[serde(default)]
    source_folder: Option<PathBuf>,
    #[serde(default)]
    source_tree_version: Option<String>,
    added: BTreeMap<String, BTreeSet<PathBuf>>,
}

impl Manifest {
    fn includes_tool_settings(&self) -> bool {
        self.settings_only
            || self.settings_batch.is_some()
            || self
                .delivered
                .values()
                .any(|delivery| matches!(delivery.kind, Kind::Settings))
            || self
                .pending
                .iter()
                .any(|pending| matches!(pending.kind, Some(Kind::Settings)))
    }

    fn case_alias(&self, root: &FileRoot, path: &Path) -> Result<Option<&Path>> {
        for known in self
            .backup
            .keys()
            .chain(self.pending.iter().map(|entry| &entry.path))
        {
            if root.case_alias(path, known)? {
                return Ok(Some(known));
            }
        }
        Ok(None)
    }

    fn is_current_scope_review(&self, review: &ScopeReview) -> bool {
        self.scope_review_heads
            .get(&review.path)
            .is_none_or(|id| *id == review.card.id)
    }

    fn current_scope_reviews(&self) -> impl Iterator<Item = &ScopeReview> {
        self.scope_reviews
            .values()
            .filter(|review| self.is_current_scope_review(review))
    }

    fn new(master: PersonalMaster, backup: BTreeMap<PathBuf, Snapshot>) -> Self {
        Self {
            master,
            skill_share_undo: BTreeMap::new(),
            skill_found_in: BTreeMap::new(),
            skill_keep_only: BTreeSet::new(),
            skill_share_reasons: BTreeMap::new(),
            skill_share_reason_versions: BTreeMap::new(),
            personal_rule_origins: Vec::new(),
            personal_rule_history: Vec::new(),
            bring_in_rule_undo: None,
            personal_rule_journal: None,
            page_rules: Default::default(),
            page_rules_rechecked: false,
            how_i_work_heading_kept: false,
            legacy_source_following: false,
            rule_import_notice_pending: false,
            team_rules_moved_notice_pending: false,
            key_skills_notice: Vec::new(),
            key_blobs_to_remove: Vec::new(),
            key_skills_dropped: false,
            imported_rule_paths: BTreeSet::new(),
            kept_written_parts: BTreeMap::new(),
            backup,
            authored_rules: BTreeMap::new(),
            rule_origins_tracked: true,
            restored_rules: BTreeMap::new(),
            left_rule_files: BTreeMap::new(),
            restored_tool_file_fingerprints: BTreeMap::new(),
            #[cfg(windows)]
            windows_backup_owners: BTreeMap::new(),
            delivered: BTreeMap::new(),
            pending: Vec::new(),
            stages: BTreeMap::new(),
            rule_share: None,
            recovery_issues: BTreeMap::new(),
            adopted: false,
            extension_paths: BTreeSet::new(),
            settings_only: false,
            settings_batch: None,
            personal_settings: BTreeMap::new(),
            registry_skipped: BTreeMap::new(),
            team_skills_held: BTreeMap::new(),
            team_skills_yours_in: BTreeMap::new(),
            unmanaged_skills: BTreeSet::new(),
            unmanaged_personal_files: BTreeMap::new(),
            worktree_writes: BTreeMap::new(),
            scope_reviews: BTreeMap::new(),
            shared_rule_proposals: BTreeMap::new(),
            scope_review_heads: BTreeMap::new(),
            delivery_issues: BTreeMap::new(),
            dismissed_skill_updates: BTreeMap::new(),
            flowed_skill_updates: Vec::new(),
            sent_tool_changes: Vec::new(),
            shared_rule_lines: Vec::new(),
            kept_share_rules: BTreeSet::new(),
            kept_shared_duplicates: BTreeMap::new(),
            auto_changes: Vec::new(),
            auto_undone: BTreeSet::new(),
            credentials: CredentialLocations::default(),
            keys: key_shares::KeyState::default(),
        }
    }
}

fn default_legacy_source_following() -> bool {
    true
}

impl<Content> Manifest<Content> {
    fn active_deliveries(&self) -> impl Iterator<Item = (&PathBuf, &Delivery<Content>)> {
        self.delivered
            .iter()
            .filter(|(path, _)| !self.extension_paths.contains(*path))
    }
}

#[cfg(test)]
thread_local! {
    static MANIFEST_SAVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum RuleDeliveryIssue {
    MasterConflict,
    RendererUnavailable,
    MissingOutput,
    ConcurrentEdit,
}

impl RuleDeliveryIssue {
    fn label(&self) -> &'static str {
        match self {
            Self::MasterConflict => "master_conflict",
            Self::RendererUnavailable => "renderer_unavailable",
            Self::MissingOutput => "missing_renderer_output",
            Self::ConcurrentEdit => "changed_during_sync",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ScopeReview {
    path: PathBuf,
    before: String,
    after: String,
    card: PullbackCard,
    /// Set by this build: the card asks whether the tool keeps its version.
    /// A card saved by 0.22.10 has none; that build had already kept the
    /// edit for the tool and only offered to share it.
    #[serde(default)]
    asks_to_keep: bool,
}

impl ScopeReview {
    fn wire(&self) -> PullbackCard {
        PullbackCard {
            // Scope reviews written by older builds have no kind on disk.
            kind: PullbackKind::Scope,
            reason_code: self.card.reason_code.or(Some(Code::ScopeEdit)),
            ..self.card.clone()
        }
    }
}

struct ExpectedRegistrySkill {
    name: String,
    wanted: BTreeSet<PathBuf>,
    snapshot: Option<ManagedSkill>,
}

enum RegistryInputs<'a> {
    Sync(&'a SavedSkillDeliveries),
    Review {
        approved: &'a BTreeMap<PathBuf, ManagedSkill>,
        sources: &'a BTreeMap<SavedSkillTool, ApprovedSkills>,
        explicit_file_modes: &'a BTreeSet<PathBuf>,
    },
}

struct RegistryPlan {
    moves: BTreeMap<PathBuf, PathBuf>,
    move_out: Vec<Pending>,
    writes: Vec<Pending>,
    removals: Vec<Pending>,
    packages: BTreeSet<PathBuf>,
    previous_skips: BTreeMap<String, BTreeSet<PathBuf>>,
}

impl RegistryPlan {
    fn operations(&self) -> impl Iterator<Item = &Pending> {
        self.move_out
            .iter()
            .chain(&self.writes)
            .chain(&self.removals)
    }
}

struct ReviewedRegistryPlan {
    root: FileRoot,
    manifest: Manifest,
    plan: RegistryPlan,
}

pub(crate) struct SkillReviewDelivery {
    delivery: Option<ReviewedRegistryPlan>,
    pub(crate) report: RulesSyncReport,
    pub(crate) tools: BTreeSet<SavedSkillTool>,
}

impl SkillReviewDelivery {
    /// Turn the reviewed plan into one that writes nothing: every file is
    /// recorded as it is on disk. False when the plan moves, removes or
    /// creates something, which cannot be settled that way.
    pub(crate) fn leave_files_as_found(&mut self) -> bool {
        let Some(reviewed) = &mut self.delivery else {
            return true;
        };
        let plan = &mut reviewed.plan;
        let moves_or_removes = !plan.moves.is_empty()
            || plan
                .move_out
                .iter()
                .chain(&plan.removals)
                .any(|op| op.seen != op.desired);
        let creates = plan
            .writes
            .iter()
            .any(|op| op.seen == Snapshot::Absent && op.desired != Snapshot::Absent);
        if moves_or_removes || creates {
            return false;
        }
        for op in &mut plan.writes {
            op.desired = op.seen.clone();
        }
        true
    }

    /// Put these bytes back as they were, where the plan writes the same
    /// words laid out another way.
    pub(crate) fn write_exactly(&mut self, files: &BTreeMap<PathBuf, Vec<u8>>) {
        let writes = self.delivery.iter_mut().flat_map(|it| &mut it.plan.writes);
        for op in writes {
            if let (Some(exact), Snapshot::File { bytes, .. }) =
                (files.get(&op.path), &mut op.desired)
            {
                bytes.clone_from(exact);
            }
        }
    }

    /// Whether the plan writes or records anything under `folder`.
    pub(crate) fn plans_under(&self, folder: &Path) -> bool {
        self.delivery.as_ref().is_some_and(|delivery| {
            delivery
                .plan
                .writes
                .iter()
                .any(|op| op.path.starts_with(folder))
        })
    }

    pub(crate) fn digest(&self) -> Result<String> {
        fingerprint(&self.delivery.as_ref().map(|delivery| {
            (
                &delivery.plan.moves,
                delivery.plan.operations().collect::<Vec<_>>(),
            )
        }))
    }

    pub(crate) fn changes(&self) -> Vec<SkillDeliveryChange> {
        let Some(delivery) = &self.delivery else {
            return Vec::new();
        };
        let mut changes: Vec<_> = delivery
            .plan
            .operations()
            .filter(|op| op.seen != op.desired)
            .filter(|op| !delivery.plan.moves.values().any(|path| *path == op.path))
            .map(|op| {
                let entry = |snapshot: &Snapshot| match snapshot {
                    Snapshot::File { bytes, mode } => Some(SkillDeliveryFile {
                        digest: SkillFileDigest {
                            bytes: bytes.len(),
                            sha256: format!("{:x}", Sha256::digest(bytes)),
                        },
                        permissions: mode.to_string(),
                        directory: false,
                    }),
                    Snapshot::Directory { mode } => Some(SkillDeliveryFile {
                        digest: SkillFileDigest {
                            bytes: 0,
                            sha256: format!("{:x}", Sha256::digest(b"directory")),
                        },
                        permissions: mode.to_string(),
                        directory: true,
                    }),
                    Snapshot::Absent => None,
                    Snapshot::SettingsDigest { .. } => {
                        unreachable!("skill approval has no settings")
                    }
                    Snapshot::Symlink { .. } => unreachable!("skill approval cannot change links"),
                };
                let previous = delivery.plan.moves.get(&op.path);
                let before = previous
                    .and_then(|path| delivery.plan.move_out.iter().find(|op| op.path == *path))
                    .map_or(&op.seen, |op| &op.seen);
                SkillDeliveryChange {
                    path: preview_path(&op.path),
                    renamed_from: previous.map(|path| preview_path(path)),
                    before: entry(before),
                    after: entry(&op.desired),
                }
            })
            .collect();
        changes.sort_by(|left, right| left.path.cmp(&right.path));
        changes
    }
}

fn preview_path(path: &Path) -> String {
    path.iter()
        .map(|part| part.to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// How long a proposal, a preview or a status read waits for another rules
/// step before it refuses ([`Setup::lock_quick`]). Nothing is written by
/// those, so refusing early costs only a retry; waiting without a bound
/// turned one stuck step into calls that never answered.
pub(crate) const RULES_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// How long a person's answer (apply, review, restore, sync) and a step that
/// follows a write wait ([`Setup::lock`]). Longer than one render
/// ([`rulesync_renderer::RENDER_DEADLINE`]), so a watch round that renders
/// under the lock does not turn the person's answer away. An adoption takes
/// minutes; an answer that comes meanwhile is refused, with a reason.
pub(crate) const RULES_ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(90);

/// Another rules step still held the lock after the wait.
#[derive(Debug)]
pub(crate) struct RulesBusy;

impl std::fmt::Display for RulesBusy {
    // Says only what happened: whether anything changed depends on the
    // step, so [`personal_rules::server_error`] picks the sentence.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("another rules step was still running, so this one stopped waiting")
    }
}

impl std::error::Error for RulesBusy {}

/// Take the rules lock, or refuse with [`RulesBusy`] once `wait` has passed.
/// Nothing has been read or written when it refuses.
pub(crate) fn lock_within(lock: &fs::File, wait: std::time::Duration) -> Result<()> {
    let deadline = std::time::Instant::now() + wait;
    loop {
        match FileExt::try_lock_exclusive(lock) {
            Ok(()) => return Ok(()),
            Err(error) if error.raw_os_error() == fs2::lock_contended_error().raw_os_error() => {
                if wait.is_zero() {
                    return Err(RulesBusy.into());
                }
                if std::time::Instant::now() >= deadline {
                    tracing::warn!(
                        wait_ms = wait.as_millis() as u64,
                        "[rules] refused: another rules step still holds the lock"
                    );
                    return Err(RulesBusy.into());
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

/// The person's own rules as a share reads them: the shared rules every
/// tool uses, and each tool's own lines by the tool's display name.
pub(crate) struct OwnRules {
    pub(crate) shared: String,
    pub(crate) tools: Vec<(&'static str, String)>,
}

/// [`OwnRules`], read under the person's rules lock; empty when their rules
/// were never set up.
pub(crate) fn own_rules() -> anyhow::Result<OwnRules> {
    let setup = Setup::system()?;
    let _lock = setup.lock_quick()?;
    let Some(manifest) = setup.load_if_present()? else {
        return Ok(OwnRules {
            shared: String::new(),
            tools: Vec::new(),
        });
    };
    let tools = PERSONAL_TARGETS
        .iter()
        .filter_map(|target| {
            let text = manifest.master.overlays.get(target.id)?;
            Some((target.tool.display_name(), text.clone()))
        })
        .collect();
    Ok(OwnRules {
        shared: manifest.master.shared,
        tools,
    })
}

pub(crate) struct Setup {
    pub(crate) home: PathBuf,
    pub(crate) data: PathBuf,
    pub(crate) binary: PathBuf,
}

impl Setup {
    pub(crate) fn system_read_only() -> Result<Self> {
        Ok(Self::new(
            Self::tool_home()?,
            wenlan_core::config::data_root().join("rulesync"),
        ))
    }

    pub(crate) fn system() -> Result<Self> {
        let home = Self::tool_home()?;
        let data = wenlan_core::config::data_root().join("rulesync");
        Self::new_with_entry_recovery(home, data)
    }

    fn new_with_entry_recovery(home: PathBuf, data: PathBuf) -> Result<Self> {
        let setup = Self::new(home, data);
        setup.cleanup_key_temps_on_entry()?;
        Ok(setup)
    }

    /// `system()` for operations that render: fetches the pinned binary when
    /// it is missing, unless `WENLAN_RULESYNC_BINARY` names one.
    pub(crate) fn system_ready() -> Result<Self> {
        Self::system()?.ready()
    }

    fn ready(self) -> Result<Self> {
        if std::env::var_os("WENLAN_RULESYNC_BINARY").is_none() {
            rulesync_renderer::ensure_pinned_binary(&self.data)?;
        }
        Ok(self)
    }

    fn new(home: PathBuf, data: PathBuf) -> Self {
        let binary = std::env::var_os("WENLAN_RULESYNC_BINARY")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                data.join(rulesync_renderer::pinned_binary_name().unwrap_or("rulesync"))
            });
        Self { home, data, binary }
    }

    fn tool_home() -> Result<PathBuf> {
        let dev_state =
            std::env::var_os("WENLAN_DEV_STATE_DIR").is_some_and(|path| !path.is_empty());
        ensure!(
            if dev_state {
                wenlan_core::config::isolated_data_root().is_some()
            } else {
                wenlan_core::config::may_write_tool_files()
            },
            "this daemon has no isolated AI-tool home. A scratch daemon (its own WENLAN_DATA_DIR) writes AI-tool files only when WENLAN_DEV_STATE_DIR is set too; its tool home is then $WENLAN_DEV_STATE_DIR/ai-tools/home, and HOME must be that folder for the AI tools to read them"
        );
        system_home()
    }

    pub(crate) fn data_files(&self) -> Result<FileRoot> {
        Ok(FileRoot::open(&self.data)?)
    }

    pub(crate) fn home_files(&self) -> Result<FileRoot> {
        Ok(FileRoot::open_home(&self.home)?)
    }

    /// The rules lock for a person's answer or a step that follows a write:
    /// waits up to [`RULES_ANSWER_WAIT`].
    pub(crate) fn lock(&self) -> Result<fs::File> {
        self.lock_for(RULES_ANSWER_WAIT)
    }

    /// The rules lock for a proposal, a preview or a status read: waits up to
    /// [`RULES_LOCK_WAIT`].
    pub(crate) fn lock_quick(&self) -> Result<fs::File> {
        self.lock_for(RULES_LOCK_WAIT)
    }

    fn lock_for(&self, wait: std::time::Duration) -> Result<fs::File> {
        if !self.data.try_exists()? {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&self.data) {
                Ok(()) => {
                    #[cfg(unix)]
                    fs::File::open(self.data.parent().context("rulesync has no data parent")?)?
                        .sync_all()?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
        }
        let lock = self.data_files()?.open_private_lock()?;
        lock_within(&lock, wait)?;
        Ok(lock)
    }

    fn check_adoption_home(&self, expected: &Path) -> Result<()> {
        ensure!(
            expected.is_absolute() && self.home.canonicalize()? == expected,
            "The CLI and daemon use different tool homes. Check HOME and WENLAN_DEV_STATE_DIR."
        );
        Ok(())
    }

    fn adoptable_manifest(&self) -> Result<Option<Manifest>> {
        let manifest = self.load_if_present()?;
        rulesync_registry::check_skill_format(&self.data)?;
        if let Some(manifest) = manifest.as_ref().filter(|manifest| !manifest.settings_only) {
            ensure!(
                manifest.adopted || manifest.backup.is_empty(),
                "The previous setup is incomplete. Run `wenlan rules restore` before adopting again."
            );
            ensure!(
                manifest.pending.is_empty() && manifest.extension_paths.is_empty(),
                "A setup write is pending. Run `{SYNC_COMMAND}` before adopting another tool."
            );
        }
        Ok(manifest)
    }

    fn preview_adoption(&self, expected_home: &Path) -> Result<AdoptionPlan> {
        self.check_adoption_home(expected_home)?;
        let _lock = self.lock_quick()?;
        let session = RenderSession::new(&self.binary);
        self.preview_adoption_using(
            |target, source| self.render_rule(&session, target, source),
            |renderer, skills| self.render_skills(&session, renderer, skills),
        )
    }

    fn preview_use_shared_again(
        &self,
        expected_home: &Path,
        agent: &str,
        generated: &crate::skill_grow::ToolFileLines,
    ) -> Result<AdoptionPlan> {
        self.check_adoption_home(expected_home)?;
        let tool = kept_tool_id(agent)?;
        let _lock = self.lock_quick()?;
        let session = RenderSession::new(&self.binary);
        self.preview_adoption_of(
            Some((tool, generated)),
            |target, source| self.render_rule(&session, target, source),
            |renderer, skills| self.render_skills(&session, renderer, skills),
        )
    }

    fn use_shared_again(
        &self,
        request: &wenlan_types::rulesync::UseSharedAgainRequest,
        generated: &crate::skill_grow::ToolFileLines,
    ) -> Result<RulesSyncReport> {
        self.check_adoption_home(&request.home)?;
        let tool = kept_tool_id(&request.tool)?;
        let session = RenderSession::new(&self.binary);
        self.adopt_of(
            Some((tool, generated)),
            &request.token,
            |target, source| self.render_rule(&session, target, source),
            |renderer, skills| self.render_skills(&session, renderer, skills),
        )
    }

    #[cfg(test)]
    fn discover_for_adoption(&self, manifest: Option<&Manifest>) -> Result<Adoption> {
        self.discover_adoption_of(manifest, None)
    }

    /// With `only_tool`, discover just that tool's rule file, for a tool that
    /// keeps its own version and takes the shared rules again.
    fn discover_adoption_of(
        &self,
        manifest: Option<&Manifest>,
        only_tool: Option<&str>,
    ) -> Result<Adoption> {
        if let Some(tool) = only_tool {
            let manifest = manifest
                .filter(|manifest| manifest.adopted)
                .context("Bring in your setup before using the shared rules again in one tool.")?;
            return wenlan_core::rulesync_personal::discover_kept_rule_file(
                &self.home,
                &manifest.master,
                tool,
                &manifest.imported_rule_paths,
            );
        }
        let mut adoption = if let Some(manifest) = manifest.filter(|manifest| {
            !manifest.settings_only || !manifest.personal_rule_history.is_empty()
        }) {
            wenlan_core::rulesync_personal::discover_additional_adoption_with_reenrollment(
                &self.home,
                &manifest.master,
                &manifest.master.shared,
                &personal_files::known_paths(manifest),
                &manifest.restored_tool_file_fingerprints,
                &manifest.imported_rule_paths,
                &manifest
                    .active_deliveries()
                    .filter(|(_, record)| matches!(record.kind, Kind::TeamSkill { .. }))
                    .map(|(path, _)| path.clone())
                    .collect(),
            )?
        } else {
            discover_adoption(&self.home)?
        };
        // The raw undo baseline and the sharing classifier must both see
        // authored lines only, before either can save the old project rules.
        strip_old_project_section(&mut adoption.shared);
        for overlay in adoption.overlays.values_mut() {
            strip_old_project_section(overlay);
        }
        personal_settings::prepare_adoption(&self.home, &mut adoption, manifest)?;
        Ok(adoption)
    }

    fn preview_adoption_using(
        &self,
        render_rule: impl Fn(&str, &str) -> Result<SkillFiles>,
        render_skills: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<AdoptionPlan> {
        self.preview_adoption_of(None, render_rule, render_skills)
    }

    /// With `only_tool`, also the lines Wenlan generates into that tool's
    /// rule file: the preview adds them, as the sync after the apply does.
    fn preview_adoption_of(
        &self,
        only_tool: Option<(&str, &crate::skill_grow::ToolFileLines)>,
        render_rule: impl Fn(&str, &str) -> Result<SkillFiles>,
        render_skills: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<AdoptionPlan> {
        let manifest = self.adoptable_manifest()?;
        let mut adoption =
            self.discover_adoption_of(manifest.as_ref(), only_tool.map(|(tool, _)| tool))?;
        let bring_in_notes = if only_tool.is_none() {
            apply_brought_in_rule_defaults(&mut adoption, manifest.as_ref(), &self.home)?
        } else {
            BroughtInRuleNotes::default()
        };
        if only_tool.is_none() {
            reproject_brought_in_rule_files(&mut adoption, &self.home)?;
        }
        self.stage_adoption(&mut adoption, &render_rule, render_skills)?;
        if let Some((tool, generated)) = only_tool {
            // The plan shows, and its approval binds, the file exactly as the
            // apply writes it: generated part included, rendered as a sync
            // renders it.
            let manifest = manifest
                .as_ref()
                .context("Bring in your setup before using the shared rules again in one tool.")?;
            self.deliver_one_tool(manifest, &mut adoption, tool, generated, &render_rule)?;
            let mut plan = adoption_plan(&adoption)?;
            // Its pointers name items already saved, not ones this plan brings in.
            let saved: Vec<String> = manifest.master.read_when_needed.keys().cloned().collect();
            wenlan_core::rulesync_personal::shorten_pointers_named(&mut plan, &self.home, &saved);
            plan.token = one_tool_token(&plan.token, tool)?;
            plan.plan_id = wenlan_core::rulesync_personal::adoption_plan_id(&plan.token);
            return Ok(plan);
        }
        let mut plan = adoption_plan(&adoption)?;
        append_brought_in_rule_notes(&mut plan, &bring_in_notes);
        wenlan_core::rulesync_personal::shorten_read_when_needed_pointers(&mut plan, &self.home);
        if adoption.overlays.is_empty()
            && plan.files.is_empty()
            && manifest.is_some_and(|manifest| manifest.adopted)
        {
            plan.notes
                .push(wenlan_types::rulesync::NOTHING_NEW_TO_ADOPT_NOTE.into());
        }
        let root = self.home_files()?;
        if let Some(settings) = crate::rulesync_settings_routes::plan_local(self, &root)? {
            plan.token = adoption_with_settings_token(&plan.token, &settings.response.token)?;
            plan.settings = Some(settings.response);
        }
        plan.plan_id = wenlan_core::rulesync_personal::adoption_plan_id(&plan.token);
        Ok(plan)
    }

    /// `generated` are the lines the sync right after writes into each rule
    /// file: a file brought in already holding them keeps only its own lines.
    fn adopt(
        &self,
        request: &AdoptRequest,
        generated: &crate::skill_grow::ToolFileLines,
    ) -> Result<RulesSyncReport> {
        if let Some(home) = &request.home {
            self.check_adoption_home(home)?;
        }
        let session = RenderSession::new(&self.binary);
        self.adopt_into(
            None,
            generated,
            &request.token,
            |target, source| self.render_rule(&session, target, source),
            |renderer, skills| self.render_skills(&session, renderer, skills),
        )
    }

    #[cfg(test)]
    fn adopt_using(
        &self,
        token: &str,
        render_rule: impl Fn(&str, &str) -> Result<SkillFiles>,
        render_skills: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<RulesSyncReport> {
        self.adopt_of(None, token, render_rule, render_skills)
    }

    fn adopt_of(
        &self,
        only_tool: Option<(&str, &crate::skill_grow::ToolFileLines)>,
        token: &str,
        render_rule: impl Fn(&str, &str) -> Result<SkillFiles>,
        render_skills: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<RulesSyncReport> {
        let nothing = crate::skill_grow::ToolFileLines::nothing_generated();
        let (tool, generated) = match only_tool {
            Some((tool, generated)) => (Some(tool), generated),
            None => (None, &nothing),
        };
        self.adopt_into(tool, generated, token, render_rule, render_skills)
    }

    fn adopt_into(
        &self,
        only_tool: Option<&str>,
        generated: &crate::skill_grow::ToolFileLines,
        token: &str,
        render_rule: impl Fn(&str, &str) -> Result<SkillFiles>,
        render_skills: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<RulesSyncReport> {
        let _lock = self.lock()?;
        let manifest = self.adoptable_manifest()?;
        let mut adoption = self.discover_adoption_of(manifest.as_ref(), only_tool)?;
        let raw_master = PersonalMaster::new(&adoption);
        let previous_master = manifest.as_ref().map(|manifest| manifest.master.clone());
        // Bind the source recheck to the files as discovered, before the
        // derived share-by-default decision changes the adoption payload.
        let source_token = adoption_token(&adoption)?;
        let bring_in_notes = if only_tool.is_none() {
            apply_brought_in_rule_defaults(&mut adoption, manifest.as_ref(), &self.home)?
        } else {
            BroughtInRuleNotes::default()
        };
        if only_tool.is_none() {
            reproject_brought_in_rule_files(&mut adoption, &self.home)?;
        }
        self.stage_adoption(&mut adoption, &render_rule, render_skills)?;
        // The one tool's file as previewed, generated part included. The
        // token check below refuses it if that changed since the preview.
        let mut rule_kinds = BTreeMap::new();
        if let Some(tool) = only_tool {
            let manifest = manifest
                .as_ref()
                .context("Bring in your setup before using the shared rules again in one tool.")?;
            let (path, kind) =
                self.deliver_one_tool(manifest, &mut adoption, tool, generated, &render_rule)?;
            rule_kinds.insert(path, kind);
        }
        let root = self.home_files()?;
        let settings = if only_tool.is_some() {
            None
        } else {
            crate::rulesync_settings_routes::plan_local(self, &root)?
        };
        if let Some(tool) = only_tool {
            ensure!(
                one_tool_token(&adoption_token(&adoption)?, tool)? == token,
                "The setup changed since preview. Show the preview again."
            );
        } else if let Some(settings) = &settings {
            ensure!(
                adoption_with_settings_token(
                    &adoption_token(&adoption)?,
                    &settings.response.token
                )? == token,
                "The setup changed since preview. Run Bring in again."
            );
        } else {
            verify_adoption_token(&adoption, token)?;
        }
        let already_adopted = manifest.as_ref().is_some_and(|manifest| manifest.adopted);
        let kept_in_place = adoption
            .settings
            .kept_in_place
            .iter()
            .map(|(tool, count)| KeptInPlace {
                tool: tool.clone(),
                count: *count,
            })
            .collect();
        let mut result = if adoption.files.is_empty()
            && adoption.overlays.is_empty()
            && adoption.settings.sources.is_empty()
            && (!already_adopted || adoption.skipped_personal_files.is_empty())
        {
            let mut result = report(if already_adopted {
                "No additional tools, commands, subagents or settings found"
            } else {
                "No installed tool files to adopt"
            });
            append_skipped_tools(&mut result, &adoption.skipped_tools);
            result
        } else {
            verify_adoption_token(
                &self.discover_adoption_of(manifest.as_ref(), only_tool)?,
                &source_token,
            )
            .context("the source changed during rendering")?;
            let master = PersonalMaster::new(&adoption);
            let undo_baseline = bring_in_notes.moved().then(|| {
                if let Some(mut previous) = previous_master {
                    extend_personal_master(&mut previous, raw_master);
                    previous
                } else {
                    raw_master
                }
            });
            self.apply_adoption(
                &root,
                adoption,
                master,
                rule_kinds,
                generated,
                undo_baseline,
            )?
        };
        result.kept_in_place = kept_in_place;
        if let Some(settings) = settings.filter(|_| result.blocked.is_empty()) {
            let token = settings.response.token.clone();
            match crate::rulesync_settings_routes::apply_plan(self, &root, settings, &token) {
                Ok(settings) => {
                    result.message.push_str(&format!("\n{}", settings.message));
                    result.written.extend(settings.written);
                    result.blocked.extend(settings.blocked);
                    result.blocked_codes.extend(settings.blocked_codes);
                }
                Err(error) => result.block(
                    Code::ReviewNeeded,
                    format!("{error:#}. Run `{TO_REVIEW_COMMAND}` to review the settings again."),
                ),
            }
        }
        Ok(result)
    }

    /// The adopted files hold the person's own text as previewed. Sync them
    /// in the same request so they also carry the current generated rules.
    /// With no library there is nothing to add.
    fn adopt_then_sync(
        &self,
        has_library: bool,
        adopt: impl FnOnce() -> Result<RulesSyncReport>,
        sync: impl FnOnce() -> Result<RulesSyncReport>,
    ) -> Result<RulesSyncReport> {
        let mut report = adopt()?;
        if !has_library
            || !report.blocked.is_empty()
            || !self
                .load_if_present()
                .is_ok_and(|manifest| manifest.is_some_and(|manifest| manifest.adopted))
        {
            return Ok(report);
        }
        // The adoption is committed: a failed sync is a note on its report,
        // not an error that reads as if Bring in failed.
        let synced = match sync() {
            Ok(synced) => synced,
            Err(error) => {
                // The full error chain can carry file paths: it goes to the
                // log, and the person reads the short reason.
                tracing::warn!("rules sync after Bring in failed: {error:#}");
                report.block(
                    wenlan_types::rulesync::RulesSetupCode::AdoptedSyncPending,
                    "Your rules were brought in, but the tool files couldn't be updated yet.",
                );
                return Ok(report);
            }
        };
        for path in synced.written {
            if !report.written.contains(&path) {
                report.written.push(path);
            }
        }
        report.blocked.extend(synced.blocked);
        report.blocked_codes.extend(synced.blocked_codes);
        Ok(report)
    }

    /// Put into the adoption the bytes a sync would write to `tool`'s rule
    /// file once the adoption is applied: the rule text with its generated
    /// part, rendered as the sync renders it. Returns the file and the
    /// delivery record the sync would make, so the next round leaves it.
    fn deliver_one_tool(
        &self,
        manifest: &Manifest,
        adoption: &mut Adoption,
        tool: &str,
        generated: &crate::skill_grow::ToolFileLines,
        render_rule: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<(PathBuf, Kind)> {
        let path = PathBuf::from(
            personal_target(tool)
                .context("unknown tool")?
                .rules
                .destination,
        );
        let generated = manifest
            .page_rules
            .legacy_rules(&manifest.master.shared, generated);
        let mut master = manifest.master.clone();
        extend_personal_master(&mut master, PersonalMaster::new(adoption));
        let held =
            read_when_needed::plan(&self.home_files()?, manifest, &master, None)?.refused_names();
        let mut master = read_when_needed::pointing_to_bodies(&master, &held).into_owned();
        // The kept file still holds the part Wenlan writes after the own
        // lines, as it was when kept and as it is now; it is written once,
        // after them.
        if let Some(own) = adoption.overlays.get_mut(tool) {
            let written_before = manifest.kept_written_parts.get(tool).map(String::as_str);
            if written_before.is_none() {
                strip_old_project_section(own);
            }
            master.overlays.insert(tool.to_owned(), own.clone());
            master
                .settle_written_part(tool, &generated, written_before, &self.home)
                .map_err(|error| anyhow!("{}: {error}", path.display()))?;
            own.clone_from(&master.overlays[tool]);
        }
        let source = master.rule_text(tool, &generated, &self.home)?;
        let bytes = render_rule(tool, &source)?
            .remove(&path)
            .context("rulesync did not render this tool's rule file")?;
        let Some(AdoptionEntry::File(after)) =
            adoption.files.get_mut(&path).map(|file| &mut file.after)
        else {
            bail!(
                "Wenlan can't write {} now. Nothing was changed.",
                path.display()
            );
        };
        *after = bytes;
        let kind = Kind::rule(&master, tool, &generated, source, &self.home);
        Ok((path, kind))
    }

    /// A file brought in that already holds the part Wenlan writes after the
    /// own lines (synced from another computer, or brought in again) keeps
    /// only its own lines; the part is written once, after them. It is
    /// settled here, against the master as the file renders it, so the
    /// history checkpoint and the delivery record start from the same lines.
    /// Later syncs never move the person's lines. Returns the settled master
    /// and the view the files render from (with the read-when-needed
    /// pointers of the setup it extends).
    fn settle_brought_in(
        &self,
        root: &FileRoot,
        existing: Option<&Manifest>,
        mut master: PersonalMaster,
        generated: &[String],
        settled: &BTreeSet<&str>,
    ) -> Result<(PersonalMaster, PersonalMaster)> {
        let tools: Vec<String> = master
            .overlays
            .keys()
            .filter(|tool| !settled.contains(tool.as_str()))
            .cloned()
            .collect();
        let extended = existing.filter(|manifest| {
            !manifest.settings_only || !manifest.personal_rule_history.is_empty()
        });
        let mut view = match extended {
            Some(manifest) => {
                let mut view = manifest.master.clone();
                extend_personal_master(&mut view, master.clone());
                let held = read_when_needed::plan(root, manifest, &view, None)?.refused_names();
                read_when_needed::pointing_to_bodies(&view, &held).into_owned()
            }
            None => master.clone(),
        };
        for tool in tools {
            let mut own = master.overlays[&tool].clone();
            let written_before =
                existing.and_then(|manifest| manifest.kept_written_parts.get(&tool));
            if written_before.is_none() {
                strip_old_project_section(&mut own);
            }
            view.overlays.insert(tool.clone(), own);
            let written_before = written_before.map(String::as_str);
            view.settle_written_part(&tool, generated, written_before, &self.home)
                .map_err(|error| {
                    let file = personal_target(&tool)
                        .map_or(tool.as_str(), |target| target.rules.destination);
                    anyhow!("{file}: {error}")
                })?;
            master
                .overlays
                .insert(tool.clone(), view.overlays[&tool].clone());
        }
        Ok((master, view))
    }

    fn stage_adoption(
        &self,
        adoption: &mut Adoption,
        render_rule: impl Fn(&str, &str) -> Result<SkillFiles>,
        render_skills: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<()> {
        for target in PERSONAL_TARGETS {
            let path = Path::new(target.rules.destination);
            let Some(AdoptionEntry::File(wanted)) =
                adoption.files.get_mut(path).map(|file| &mut file.after)
            else {
                continue;
            };
            let source = std::str::from_utf8(wanted)?;
            let mut output = render_rule(target.id, source)?;
            let actual = output
                .remove(path)
                .context("rulesync no longer renders the planned rules file")?;
            let actual_text = std::str::from_utf8(&actual)?;
            let compared = if target.id == "cursor" {
                cursor_rule_body(actual_text).context("rulesync changed the Cursor MDC header")?
            } else {
                actual_text
            };
            ensure!(
                same_rule_lines(compared, source),
                "rulesync changed the lines in {}; adoption needs a fresh preview",
                path.display()
            );
            // The renderer can normalize edge newlines. Approve and journal
            // those exact bytes so the first sync sees the same delivery.
            *wanted = actual;
        }
        plan_skill_deliveries(adoption, &render_skills)?;
        let session = RenderSession::new(&self.binary);
        personal_files::plan_deliveries(adoption, |spec, sources| {
            self.render_personal_files(&session, spec, sources)
        })
    }

    fn apply_adoption(
        &self,
        root: &FileRoot,
        adoption: Adoption,
        master: PersonalMaster,
        mut rule_kinds: BTreeMap<PathBuf, Kind>,
        generated: &crate::skill_grow::ToolFileLines,
        undo_baseline: Option<PersonalMaster>,
    ) -> Result<RulesSyncReport> {
        let mut operations = Vec::new();
        let rules: BTreeMap<_, _> = PERSONAL_TARGETS
            .iter()
            .map(|target| (Path::new(target.rules.destination), target.id))
            .collect();
        let existing = self.adoptable_manifest()?;
        let generated = existing
            .as_ref()
            .map(|manifest| manifest.page_rules)
            .unwrap_or_default()
            .legacy_rules(&master.shared, generated);
        // A tool delivered here with its generated part is settled already.
        let settled: BTreeSet<&str> = rules
            .iter()
            .filter(|(path, _)| rule_kinds.contains_key(**path))
            .map(|(_, id)| *id)
            .collect();
        let (master, view) =
            self.settle_brought_in(root, existing.as_ref(), master, &generated, &settled)?;
        let links = adoption.links;
        let rule_line_files = adoption.rule_line_files;
        let found_in = skills_found_in(&adoption.skills);
        for (path, change) in adoption.files {
            let personal_file = adoption.personal_files.contains_key(&path);
            let linked = path
                .ancestors()
                .find_map(|ancestor| links.get(ancestor).map(|link| (ancestor, link)));
            let seen = if linked.is_some_and(|(ancestor, _)| ancestor != path.as_path()) {
                Snapshot::Absent
            } else if personal_file {
                root.read_personal_file(&path, true)?
            } else {
                root.read(&path, true)?
            };
            ensure!(
                adoption_entry_matches(&change.before, &seen),
                "{} changed since the plan",
                path.display()
            );
            if matches!(seen, Snapshot::Symlink { .. }) {
                let link = links
                    .get(&path)
                    .context("missing resolved link in the adoption plan")?;
                ensure!(
                    link.matches(&self.home, &path)?,
                    "{} link source changed since the plan",
                    path.display()
                );
            }
            let desired = match change.after {
                AdoptionEntry::Missing
                    if rules.contains_key(path.as_path())
                        && matches!(change.before, AdoptionEntry::Missing) =>
                {
                    Snapshot::Absent
                }
                AdoptionEntry::File(bytes) => match linked {
                    Some((ancestor, link)) => {
                        let mode = link
                            .file_mode(path.strip_prefix(ancestor)?)
                            .context("missing resolved file mode in the adoption plan")?;
                        Snapshot::file_with_mode(bytes, mode)
                    }
                    None => with_bytes(&seen, bytes),
                },
                AdoptionEntry::Directory => {
                    if let Some((ancestor, link)) = linked {
                        let mode = link
                            .directory_mode(path.strip_prefix(ancestor)?)
                            .context("missing resolved directory mode in the adoption plan")?;
                        Snapshot::directory_with_mode(mode)
                    } else {
                        seen.clone()
                    }
                }
                _ => bail!("unexpected adoption output at {}", path.display()),
            };
            // A pointed file brought in as a read-when-needed item (UX-SKILL-29).
            let pointed_item = master
                .read_when_needed
                .keys()
                .find(|name| read_when_needed_path(name) == path);
            let kind = match rules.get(path.as_path()) {
                // Bytes already rendered with their generated part.
                Some(_) if rule_kinds.contains_key(&path) => {
                    rule_kinds.remove(&path).expect("checked")
                }
                // The adoption writes the previewed bytes exactly, and the
                // record says what they hold: the generated part (and the
                // pointers) only when the file already holds them, else the
                // lines alone; the sync in the same request adds the rest.
                Some(tool) => {
                    let whole = view.rule_text(tool, &generated, &self.home)?;
                    if text(&desired).is_ok_and(|bytes| same_rule_lines(bytes, &whole)) {
                        Kind::rule(&view, tool, &generated, whole, &self.home)
                    } else {
                        let previewed = crate::skill_grow::ToolFileLines::nothing_generated();
                        Kind::rule(
                            &master,
                            tool,
                            &previewed,
                            master.rule_text(tool, &previewed, &self.home)?,
                            &self.home,
                        )
                    }
                }
                None if personal_file => Kind::PersonalFile,
                None => match pointed_item {
                    Some(name) => Kind::ReadWhenNeeded { name: name.clone() },
                    None if desired.is_directory() => Kind::Directory,
                    None => Kind::Skill,
                },
            };
            operations.push(Pending {
                path,
                seen,
                desired,
                kind: Some(kind),
                allow_link: true,
            });
        }
        // Detach aliases before an operation changes their approved referents.
        // In a chain the most distant link must go first.
        operations.sort_by_key(|op| {
            std::cmp::Reverse(links.get(&op.path).map_or(0, |link| link.symlink_hops()))
        });
        let imported_tools = master.overlays.keys().cloned().collect::<Vec<_>>();
        let (mut manifest, extension) = if let Some(mut manifest) = existing {
            self.recover(root, &mut manifest)?;
            for op in &operations {
                ensure!(
                    !manifest.backup.contains_key(&op.path)
                        || unclaimed_original(&manifest, &op.path)
                        || kept_own_rule_file(&manifest, &op.path),
                    "{} already belongs to the local setup backup",
                    op.path.display()
                );
            }
            if manifest.settings_only && manifest.personal_rule_history.is_empty() {
                manifest.master = master;
                manifest.kept_written_parts.clear();
                (manifest, None)
            } else {
                (manifest, Some(master))
            }
        } else {
            (Manifest::new(master, BTreeMap::new()), None)
        };
        if let Some(master) = &extension {
            for tool in master.overlays.keys() {
                manifest.kept_written_parts.remove(tool);
            }
        }
        let extending = extension.is_some();
        if !extending {
            manifest.credentials = adoption.credentials.clone();
            manifest.rule_origins_tracked = true;
            manifest.imported_rule_paths = adoption.imported_rule_paths;
        }
        // A folder taken in on purpose is no longer left alone, and an old
        // key note about it goes too.
        let taken = |path: &Path| {
            adoption
                .skill_locations
                .keys()
                .any(|folder| path.starts_with(folder))
        };
        manifest.unmanaged_skills.retain(|path| !taken(path));
        manifest.credentials.skills.retain(|path, _| !taken(path));
        let mut skipped = adoption.skipped.into_keys().collect::<BTreeSet<_>>();
        let skipped_skills = !skipped.is_empty();
        let mut skipped_personal: BTreeMap<_, _> = adoption
            .skipped_personal_files
            .into_iter()
            .map(|(path, skipped)| (path, skipped.reason))
            .collect();
        let skipped_personal_files = !skipped_personal.is_empty();
        let mut worktree_writes = adoption.worktree_writes;
        let mode = if extending {
            BatchMode::Extend
        } else {
            manifest.adopted = false;
            manifest.settings_only = false;
            manifest.unmanaged_skills.append(&mut skipped);
            manifest
                .unmanaged_personal_files
                .append(&mut skipped_personal);
            manifest.worktree_writes.append(&mut worktree_writes);
            BatchMode::Adopt
        };
        let existing_settings = adoption
            .settings
            .sources
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>();
        let settings = personal_settings::adopt(
            &self.home,
            root,
            &manifest,
            adoption.settings,
            &mut operations,
        )?;
        let no_op_paths = operations
            .iter()
            .filter(|operation| {
                operation.seen == Snapshot::Absent && operation.desired == Snapshot::Absent
            })
            .map(|operation| operation.path.clone())
            .collect::<BTreeSet<_>>();
        let setting_count: usize = settings.values().map(Vec::len).sum();
        let mut result = if !adoption.added_tools.is_empty() {
            report(&format!(
                "Added {} to the local tool setup",
                adoption.added_tools.join(", ")
            ))
        } else if extending && !operations.is_empty() {
            report("Added personal sources to the local tool setup")
        } else if extending {
            report("No additional tool files were eligible for adoption")
        } else {
            report("Adopted the local tool setup")
        };
        let outcomes = self
            .run_batch(root, &mut manifest, operations, mode, Some(&links))
            .with_context(|| {
                if extending {
                    format!(
                        "The tool addition stopped. Run `{SYNC_COMMAND}` to recover the addition"
                    )
                } else {
                    "Adoption stopped. Run `wenlan rules restore` to recover the setup".into()
                }
            })?;
        for (path, status) in outcomes {
            if status != ApplyOutcome::Applied {
                if extending {
                    bail!(
                        "{} changed during the tool addition. Run {SYNC_COMMAND} to recover the addition",
                        path.display()
                    );
                }
                bail!(
                    "{} changed during adoption. Run rules restore to roll back completed files",
                    path.display()
                );
            }
            if !existing_settings.contains(&path) && !no_op_paths.contains(&path) {
                result.written.push(path.display().to_string());
            }
        }
        if setting_count != 0 {
            add_sentence(
                &mut result.message,
                &format!(
                    "Imported {setting_count} personal setting{}.",
                    if setting_count == 1 { "" } else { "s" }
                ),
            );
        }
        for (name, tools) in found_in.into_iter().filter(|(_, tools)| tools.len() > 1) {
            let known = extending
                && manifest
                    .master
                    .skills
                    .iter()
                    .any(|skill| skill.name == name);
            if !known {
                manifest.skill_found_in.insert(name, tools);
            }
        }
        if !extending {
            personal_rules::record_brought_in(&mut manifest, None, &rule_line_files);
        }
        let before_extension = manifest.clone();
        if let Some(master) = extension {
            for tool in master.overlays.keys() {
                manifest.restored_tool_file_fingerprints.remove(tool);
            }
            manifest.unmanaged_personal_files.retain(|path, _| {
                !adoption
                    .personal_files
                    .keys()
                    .any(|added| added.starts_with(path))
            });
            manifest
                .unmanaged_personal_files
                .append(&mut skipped_personal);
            extend_personal_master(&mut manifest.master, master);
            manifest.unmanaged_skills.append(&mut skipped);
            manifest.worktree_writes.append(&mut worktree_writes);
            manifest
                .credentials
                .rules
                .extend(adoption.credentials.rules.clone());
            manifest
                .credentials
                .skills
                .extend(adoption.credentials.skills.clone());
            manifest.adopted = true;
            manifest.settings_only = false;
            manifest.extension_paths.clear();
        }
        // Enroll the settings in the same final checkpoint as the new tool
        // master. Recovery before this point leaves the previous source intact.
        if extending || setting_count != 0 {
            personal_settings::enroll(&mut manifest, settings);
            personal_rules::checkpoint_master_change_with_origin(
                self,
                &mut manifest,
                before_extension.clone(),
                personal_rules::MasterChangeOrigin::BroughtIn(&rule_line_files),
            )?;
        }
        if let Some(undo_baseline) = undo_baseline {
            let mut before_share = manifest.clone();
            before_share.master = undo_baseline;
            // The lines before the move keep their own origins, not the ones
            // recorded for the text after it.
            personal_rules::record_brought_in(
                &mut before_share,
                extending.then_some(&before_extension),
                &rule_line_files,
            );
            personal_rules::checkpoint_bring_in_share(
                self,
                &mut manifest,
                before_share,
                &rule_line_files,
            )?;
            let history = &manifest.personal_rule_history;
            ensure!(
                history.len() >= 2,
                "Bring in could not save its Undo point."
            );
            let previous_version = history[history.len() - 2].clone();
            let current_version = history[history.len() - 1].clone();
            manifest.bring_in_rule_undo = Some(BringInRuleUndo {
                previous_version: previous_version.clone(),
                current_version,
            });
            self.save(&manifest)?;
            result.bring_in_undo_id = Some(previous_version);
        }
        for tool in imported_tools {
            if let Some(overlay) = manifest.master.overlays.get(&tool) {
                let repeated = rulesync_layers::repeated_shared_rule_keys(
                    overlay,
                    &manifest.master.shared,
                    &repeat_owner(&manifest, &tool),
                );
                if !repeated.is_empty() {
                    manifest
                        .kept_shared_duplicates
                        .entry(tool)
                        .or_default()
                        .extend(repeated);
                }
            }
        }
        self.save(&manifest)?;
        if skipped_skills {
            add_sentence(
                &mut result.message,
                "Skill paths marked unmanaged in the plan stayed in place.",
            );
        }
        if skipped_personal_files {
            add_sentence(
                &mut result.message,
                "The command and subagent paths marked unmanaged in the plan stayed in place.",
            );
        }
        append_credential_notes(&mut result, &adoption.credentials);
        append_skipped_tools(&mut result, &adoption.skipped_tools);
        Ok(result)
    }

    fn recover(&self, root: &FileRoot, manifest: &mut Manifest) -> Result<Option<RulesSyncReport>> {
        self.recover_pending(root, manifest)?;
        self.claim_key_intents(root, manifest)?;
        self.recover_extension(root, manifest)
    }

    fn recover_extension(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
    ) -> Result<Option<RulesSyncReport>> {
        if manifest.extension_paths.is_empty() {
            return Ok(None);
        }
        let mut result =
            report("Rolled back the interrupted tool addition. Earlier tools are still managed");
        self.restore_deliveries(root, manifest, &mut result, true, &BTreeSet::new(), false)?;
        let pending: BTreeSet<_> = manifest.pending.iter().map(|op| &op.path).collect();
        manifest.extension_paths.retain(|path| {
            if pending.contains(path) || manifest.delivered.contains_key(path) {
                true
            } else {
                manifest.backup.remove(path);
                #[cfg(windows)]
                manifest.windows_backup_owners.remove(path);
                false
            }
        });
        if !manifest.extension_paths.is_empty() {
            result.message =
                "Some files from the interrupted addition still need attention. Earlier tools are still managed".into();
        }
        self.save(manifest)?;
        Ok(Some(result))
    }

    fn recover_pending(&self, root: &FileRoot, manifest: &mut Manifest) -> Result<()> {
        if manifest.rule_share.is_some() {
            self.rollback_rule_share(root, manifest)?;
        }
        if manifest.personal_rule_journal.is_some() {
            ensure!(
                manifest.pending.is_empty(),
                "An interrupted rule change still needs recovery."
            );
            personal_rules::discard_history_journal(self, manifest)?;
        }
        if manifest.pending.is_empty() {
            return Ok(());
        }
        let data = self.data_files()?;
        let pending = std::mem::take(&mut manifest.pending);
        // Child entries are not reachable while a journaled directory link
        // is still in place. Decide them from the corresponding link state.
        let mut linked = BTreeMap::new();
        for op in &pending {
            let phase = match (&op.seen, &op.desired) {
                (Snapshot::Symlink { .. }, Snapshot::Directory { .. }) => Some((false, &op.seen)),
                (Snapshot::Directory { .. }, Snapshot::Symlink { .. }) => Some((true, &op.desired)),
                _ => None,
            };
            if let Some((restored, expected)) = phase {
                if root
                    .read(&op.path, true)
                    .is_ok_and(|actual| &actual == expected)
                {
                    linked.insert(op.path.clone(), restored);
                }
            }
        }
        let mut directories = BatchDirectories::default();
        manifest.recovery_issues.clear();
        for op in pending {
            let recovery = self.recover_entry(root, &data, manifest, &op, &linked);
            match recovery {
                Ok(completed) => {
                    manifest.stages.remove(&op.path);
                    if completed {
                        directories.record(&op);
                        settle(manifest, op)?;
                    }
                }
                Err(error) => {
                    manifest
                        .recovery_issues
                        .insert(op.path.clone(), format!("{error:#}"));
                    manifest.pending.push(op);
                }
            }
        }
        directories.sync(root)?;
        self.save(manifest)
    }

    /// Until the final checkpoint, the old master and deliveries own the
    /// setup. Undo only the writes that may have started and still match
    /// the batch, leaving later user edits for ordinary sync review.
    fn rollback_rule_share(&self, root: &FileRoot, manifest: &mut Manifest) -> Result<()> {
        let journal = manifest
            .rule_share
            .as_ref()
            .context("missing rule share journal")?;
        ensure!(
            journal.attempted <= manifest.pending.len(),
            "invalid rule share journal"
        );
        let data = self.data_files()?;
        let mut directories = BatchDirectories::default();
        for op in manifest.pending.iter().take(journal.attempted).rev() {
            if op.seen == op.desired {
                continue;
            }
            let path = &op.path;
            let stage = manifest
                .stages
                .get(path)
                .context("missing rule share stage")?;
            let undo = journal
                .undo_stages
                .get(path)
                .context("missing rule share undo stage")?;
            let verify = || {
                root.restore_leaf_alias(path, |_| op.seen == Snapshot::Absent)
                    .map(|alias| alias.is_none())
            };
            ensure!(
                verify()?,
                "{} changed spelling during rule share recovery",
                path.display()
            );
            let live = root.read(path, false)?;
            root.recover_stage(
                path,
                &op.seen,
                &op.desired,
                &live,
                stage.options(&data, false, None),
            )?;
            let live = root.read(path, false)?;
            root.recover_stage(
                path,
                &op.desired,
                &op.seen,
                &live,
                undo.options(&data, false, None),
            )?;
            let live = root.read(path, false)?;
            if live == op.desired
                && root.apply_with(
                    path,
                    &op.desired,
                    &op.seen,
                    undo.options(&data, false, Some(&verify)),
                )? == ApplyOutcome::Applied
            {
                directories.record_reverse(op);
            }
        }
        directories.sync(root)?;
        let journal = manifest.rule_share.take().expect("rule share journal");
        for path in journal.new_backups {
            manifest.backup.remove(&path);
            #[cfg(windows)]
            manifest.windows_backup_owners.remove(&path);
        }
        for op in manifest.pending.drain(..) {
            manifest.stages.remove(&op.path);
        }
        self.save(manifest)
    }

    fn recover_entry(
        &self,
        root: &FileRoot,
        data: &FileRoot,
        manifest: &Manifest,
        op: &Pending,
        linked: &BTreeMap<PathBuf, bool>,
    ) -> Result<bool> {
        // Two missing comparisons must not look like a no-op. Leave the
        // journal and the stage intact until the write can be confirmed.
        ensure!(
            op.seen.can_confirm() && op.desired.can_confirm(),
            "Cannot confirm the interrupted settings write. Compare the file with the retained backup before retrying."
        );
        if let Some(&restored) = op
            .path
            .ancestors()
            .skip(1)
            .find_map(|path| linked.get(path))
        {
            let expected = if restored { &op.desired } else { &op.seen };
            ensure!(
                *expected == Snapshot::Absent,
                "a directory link covers an entry in the backup. Check the link before retrying"
            );
            return Ok(restored);
        }
        let planned_read = || {
            read_planned_path(
                root,
                &op.path,
                op.allow_link,
                op.seen == Snapshot::Absent || op.desired == Snapshot::Absent,
            )
        };
        let read_path = || {
            if crate::rulesync_apply::is_personal_entry(&op.path) {
                root.read_personal_file(&op.path, op.allow_link)
            } else {
                planned_read()
            }
        };
        if op.seen == op.desired && !manifest.stages.contains_key(&op.path) {
            // This operation could not have displaced anything. A newer
            // user edit supersedes the unfinished receipt.
            return Ok(read_path().is_ok_and(|actual| op.seen.matches_live(&actual)));
        }
        if let Some(stage) = manifest.stages.get(&op.path) {
            let actual = read_planned_path(
                root,
                &op.path,
                op.allow_link,
                op.seen == Snapshot::Absent || op.desired == Snapshot::Absent,
            )?;
            root.recover_stage(
                &op.path,
                &op.seen,
                &op.desired,
                &actual,
                stage.options(data, op.allow_link, None),
            )?;
        }
        // Recovery may have put the file back at the vacant name.
        let actual = read_path()?;
        ensure!(
            op.desired.matches_live(&actual) || op.seen.matches_live(&actual),
            "changed during an interrupted write. Save your edit and compare it with the retained backup before retrying"
        );
        Ok(op.desired.matches_live(&actual))
    }

    fn apply_batch(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        operations: Vec<Pending>,
        mode: BatchMode,
    ) -> Result<Vec<(PathBuf, ApplyOutcome)>> {
        self.run_batch(root, manifest, operations, mode, None)
    }

    fn run_batch(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        operations: Vec<Pending>,
        mode: BatchMode,
        links: Option<&BTreeMap<PathBuf, wenlan_core::rulesync_adopt::AdoptionLink>>,
    ) -> Result<Vec<(PathBuf, ApplyOutcome)>> {
        let adopting = matches!(mode, BatchMode::Adopt);
        let extending = matches!(mode, BatchMode::Extend);
        let sharing_rules = matches!(mode, BatchMode::ShareRules(_) | BatchMode::PersonalRules(_));
        let reviewing = sharing_rules || matches!(mode, BatchMode::Review);
        let restoring = matches!(mode, BatchMode::Restore | BatchMode::SealRestore { .. });
        let stop_on_conflict = !restoring && !matches!(mode, BatchMode::Continue);
        if operations.is_empty() {
            if adopting {
                manifest.adopted = true;
                self.save(manifest)?;
            }
            return Ok(Vec::new());
        }
        if !restoring && !adopting {
            for op in &operations {
                if op.desired == Snapshot::Absent
                    || !matches!(
                        op.kind.as_ref(),
                        Some(
                            Kind::Skill
                                | Kind::RegistrySkill { .. }
                                | Kind::RegistryDirectory { .. }
                                | Kind::RegistryAssetDirectory { .. }
                                | Kind::TeamSkill { .. }
                        )
                    )
                {
                    continue;
                }
                for target in PERSONAL_TARGETS {
                    for skills_root in target.skill_roots() {
                        let skills_root = Path::new(skills_root);
                        if let Ok(relative) = op.path.strip_prefix(skills_root) {
                            if let Some(std::path::Component::Normal(name)) =
                                relative.components().next()
                            {
                                share::forget_empty_skill_backups(
                                    root,
                                    manifest,
                                    &skills_root.join(name),
                                );
                            }
                        }
                    }
                }
            }
        }
        // Skill approvals include their parents. Restore creates only the
        // directories explicitly recorded as removed by a managed delivery.
        let operations = if reviewing || restoring {
            operations
        } else {
            with_missing_parents(root, operations, extending.then_some(&manifest.backup))?
        };
        check_delivery_paths(&self.home, operations.iter().map(|op| op.path.as_path()))?;
        let mut outcomes = Vec::with_capacity(operations.len());
        let mut ready: Vec<Pending> = Vec::with_capacity(operations.len());
        for op in operations {
            if op.kind.as_ref().is_some_and(is_rule_or_skill)
                || manifest
                    .delivered
                    .get(&op.path)
                    .is_some_and(|record| is_rule_or_skill(&record.kind))
            {
                let has_key = |snap| {
                    storage::path_snapshot_has_credentials(
                        manifest,
                        &op.path,
                        snap,
                        Some(&self.home),
                    )
                };
                ensure!(
                    !has_key(&op.seen) && !has_key(&op.desired),
                    "{}",
                    credential_note(&op.path)
                );
            }
            let settings_path =
                wenlan_core::rulesync_settings::personal::is_settings_path(&op.path);
            let personal_file = settings_path
                || wenlan_core::rulesync_personal_files::location_of(&op.path).is_some();
            let changed = if crate::rulesync_apply::is_personal_entry(&op.path) {
                match root.read_personal_file(&op.path, op.allow_link) {
                    Ok(actual) => {
                        (reviewing || cfg!(windows) || settings_path) && op.seen != actual
                    }
                    Err(_) => true,
                }
            } else {
                reviewing
                    && !read_planned_path(
                        root,
                        &op.path,
                        op.allow_link,
                        op.seen == Snapshot::Absent || op.desired == Snapshot::Absent,
                    )
                    .is_ok_and(|actual| op.seen == actual)
            };
            if personal_file && op.kind.is_some() {
                ensure!(
                    manifest.case_alias(root, &op.path)?.is_none(),
                    "{} aliases a path already recorded in the local setup. Run {SYNC_COMMAND}",
                    op.path.display()
                );
                for prior in &ready {
                    ensure!(
                        !root.case_alias(&op.path, &prior.path)?,
                        "{} and {} alias in this setup",
                        op.path.display(),
                        prior.path.display()
                    );
                }
            }
            if changed
                || manifest.pending.iter().any(|pending| {
                    op.path.starts_with(&pending.path) || pending.path.starts_with(&op.path)
                })
            {
                outcomes.push((op.path, ApplyOutcome::ChangedSincePlan));
            } else {
                ready.push(op);
            }
        }
        if ready.is_empty() || stop_on_conflict && !outcomes.is_empty() {
            return Ok(outcomes);
        }
        let new_backups = sharing_rules.then(|| {
            ready
                .iter()
                .filter(|op| !manifest.backup.contains_key(&op.path))
                .map(|op| op.path.clone())
                .collect()
        });
        record_originals(root, manifest, &ready, adopting || extending)?;
        let data = self.data_files()?;
        let displaced = displaced::Batch::prepare(root, &data, &ready, sharing_rules)?;
        let batch_paths = ready.iter().map(|op| op.path.clone()).collect::<Vec<_>>();
        manifest.stages.extend(
            ready
                .iter()
                .enumerate()
                .filter(|(_, op)| op.seen != op.desired)
                .map(|(index, op)| {
                    (
                        op.path.clone(),
                        PendingStage {
                            id: uuid::Uuid::new_v4().simple().to_string(),
                            displaced: displaced.as_ref().and_then(|batch| batch.location(index)),
                        },
                    )
                }),
        );
        if extending {
            manifest.extension_paths.extend(batch_paths.iter().cloned());
        }
        let first = manifest.pending.len();
        if let Some(new_backups) = new_backups {
            ensure!(first == 0, "a rule share requires a settled setup");
            let undo_stages = ready
                .iter()
                .enumerate()
                .filter(|(_, op)| op.seen != op.desired)
                .map(|(index, op)| {
                    (
                        op.path.clone(),
                        PendingStage {
                            id: uuid::Uuid::new_v4().simple().to_string(),
                            displaced: displaced
                                .as_ref()
                                .and_then(|batch| batch.location(index + ready.len())),
                        },
                    )
                })
                .collect();
            manifest.rule_share = Some(RuleShareJournal {
                new_backups,
                undo_stages,
                attempted: 0,
            });
        }
        manifest.pending.append(&mut ready);
        self.save(manifest)?;
        #[cfg(test)]
        for path in &batch_paths {
            if let Some(name) = path.file_name() {
                crate::rulesync_apply::crash_at("journaled", Path::new(name));
            }
        }
        let mut directories = BatchDirectories::default();
        let mut failed = BTreeSet::new();
        let operations = if sharing_rules {
            manifest.pending.clone()
        } else {
            manifest.pending.split_off(first)
        };
        for (index, operation) in operations.into_iter().enumerate() {
            let path = operation.path.clone();
            if let Some(journal) = &mut manifest.rule_share {
                if operation.seen == Snapshot::Absent {
                    if let Some(undo) = journal
                        .undo_stages
                        .get(&path)
                        .and_then(|stage| stage.displaced.as_deref())
                    {
                        root.check_recovery_volume(&path, &data, undo)?;
                    }
                }
                journal.attempted = index + 1;
                self.save(manifest)?;
                #[cfg(test)]
                share_rules::before_rule_share_write(&path);
            }
            // Keep the receipt if closing this directory would prevent a
            // later retry from restoring a descendant that is still managed.
            let unfinished_children = match (&mode, &operation.desired) {
                (BatchMode::SealRestore { extension_only }, Snapshot::Directory { mode })
                    if !mode.permits_child_writes() =>
                {
                    manifest
                        .delivered
                        .range::<PathBuf, _>((Excluded(&path), Unbounded))
                        .take_while(|(child, _)| child.starts_with(&path))
                        .any(|(child, _)| {
                            !extension_only || manifest.extension_paths.contains(child)
                        })
                }
                _ => false,
            };
            let verify_spelling = restoring;
            let wrong_spelling = verify_spelling
                && operation.seen != operation.desired
                && !matches!(root.restore_leaf_alias(&path, |_| false), Ok(None));
            let status = if path_blocked(&failed, &path) || unfinished_children || wrong_spelling {
                ApplyOutcome::ChangedSincePlan
            } else {
                if let Some(stage) = manifest.stages.get(&path) {
                    let link = links.and_then(|links| links.get(&path));
                    let removal = operation.desired == Snapshot::Absent;
                    let creating_settings = operation.seen == Snapshot::Absent
                        && matches!(operation.kind, Some(Kind::PersonalSettings { .. }));
                    let verify = || {
                        if creating_settings
                            && !wenlan_core::rulesync_settings::personal::can_create_settings(
                                &self.home, &path,
                            )
                        {
                            return Ok(false);
                        }
                        if verify_spelling {
                            let proper_spelling =
                                matches!(root.restore_leaf_alias(&path, |_| false), Ok(None));
                            // A skill folder may still contain a local file
                            // we refused to remove. Leave that folder in
                            // place even when replacing an original link.
                            let replacing_directory = restoring
                                && operation.seen.is_directory()
                                && !operation.desired.is_directory();
                            return Ok(proper_spelling
                                && (!replacing_directory || root.children(&path)?.is_empty()));
                        }
                        if removal && skill_case_alias(root, &path)?.is_some() {
                            return Ok(false);
                        }
                        link.map_or(Ok(true), |expected| expected.matches(&self.home, &path))
                            .map_err(std::io::Error::other)
                    };
                    let options = stage.options(
                        &data,
                        operation.allow_link,
                        (link.is_some() || removal || verify_spelling || creating_settings)
                            .then_some(&verify as _),
                    );
                    root.apply_with(&path, &operation.seen, &operation.desired, options)
                        .with_context(|| format!("write {}", path.display()))?
                } else if operation.seen == Snapshot::Absent
                    && operation.desired == Snapshot::Absent
                {
                    if read_planned_path(root, &path, operation.allow_link, true)?
                        == Snapshot::Absent
                    {
                        ApplyOutcome::Applied
                    } else {
                        ApplyOutcome::ChangedSincePlan
                    }
                } else {
                    root.apply(
                        &path,
                        &operation.seen,
                        &operation.desired,
                        operation.allow_link,
                    )?
                }
            };
            outcomes.push((path.clone(), status));
            if status == ApplyOutcome::Applied {
                directories.record(&operation);
                if !sharing_rules {
                    settle(manifest, operation)?;
                }
            } else {
                failed.insert(path);
                if stop_on_conflict {
                    if let Some(journal) = &mut manifest.rule_share {
                        // The writer cleaned its stage without applying this operation.
                        journal.attempted = index;
                        self.save(manifest)?;
                    }
                    break;
                }
            }
        }
        directories.sync(root)?;
        if let Some(batch) = displaced {
            batch.sync(&data)?;
        }
        if sharing_rules {
            if failed.is_empty() {
                if let Some(op) = manifest.pending.iter().find(|op| {
                    !root
                        .read(&op.path, false)
                        .is_ok_and(|actual| actual == op.desired)
                }) {
                    failed.insert(op.path.clone());
                    outcomes.push((op.path.clone(), ApplyOutcome::ChangedSincePlan));
                }
            }
            if !failed.is_empty() {
                self.rollback_rule_share(root, manifest)?;
                return Ok(outcomes);
            }
            for op in std::mem::take(&mut manifest.pending) {
                settle(manifest, op)?;
            }
            match mode {
                BatchMode::ShareRules(update) => update.commit(manifest),
                BatchMode::PersonalRules(update) => update.commit(manifest),
                _ => unreachable!("rule transaction mode"),
            }
            manifest.rule_share = None;
        }
        if adopting {
            manifest.adopted = failed.is_empty();
        }
        for path in batch_paths {
            manifest.stages.remove(&path);
        }
        #[cfg(test)]
        if sharing_rules {
            share_rules::before_rule_final_checkpoint()?;
        }
        self.save(manifest)?;
        #[cfg(test)]
        if sharing_rules {
            share_rules::after_rule_final_checkpoint()?;
        }
        Ok(outcomes)
    }

    #[cfg(test)]
    pub(crate) fn restore(&self) -> Result<RulesSyncReport> {
        self.restore_with_options(RestoreOptions::default())
    }

    fn restore_with_options(&self, options: RestoreOptions) -> Result<RulesSyncReport> {
        let _lock = self.lock()?;
        let root = self.home_files()?;
        let mut manifest = self.load()?.context("no local setup backup")?;
        ensure!(
            !options.rules_and_skills_only || !manifest.includes_tool_settings(),
            "This backup includes AI tool settings. Restore it from the terminal to include those settings."
        );
        if let Some(result) = self.recover(&root, &mut manifest)? {
            return Ok(result);
        }
        ensure!(
            manifest.current_scope_reviews().next().is_none(),
            "A tool rule edit is waiting for review. Resolve it before restoring the local setup."
        );
        // A setup brought in before Wenlan recorded where each shared rule
        // came from: restore still puts every file back, and those rules
        // stay in the saved shared rules.
        let unknown_origins = restore_rules::unknown_shared_origins(&manifest);
        // Restore plans every path before it writes anything, and writes
        // only when nothing in the plan is refused: a refused restore leaves
        // every file and the setup as they were.
        let planned = self.plan_restore(&root, &manifest)?;
        if !planned.0.blocked.is_empty() {
            return self.refuse_restore(&mut manifest, planned);
        }
        manifest.adopted = false;
        manifest.settings_batch = None;
        let mut result = report("Restored the managed files from the local setup backup");
        let (in_place, kept) = self.restore_key_files(&root, &mut manifest, &mut result)?;
        // Project checkouts are not part of this backup: what stops one is
        // reported, and does not keep the backup.
        let checkouts = (!manifest.settings_only).then(|| {
            let checkouts = crate::rulesync_checkout::refresh(
                self,
                &RenderSession::new(&self.binary),
                &wenlan_core::shared_space::settings_path(),
                None,
                &crate::skill_grow::ToolFileLines::nothing_generated(),
                false,
            );
            result.written.extend(checkouts.written.iter().cloned());
            checkouts
        });
        self.restore_deliveries(&root, &mut manifest, &mut result, false, &in_place, false)?;
        // A file a tool keeps as its own version is the person's, not
        // Wenlan's to restore: it stays as it is, and restore says so.
        let mut kept = kept;
        for tool in &manifest.master.kept_own_rule_files {
            if let Some(target) = personal_target(tool) {
                kept.push(format!(
                    "{}: {} keeps its own version, so restore left it as it is.",
                    target.rules.destination,
                    target.tool.display_name()
                ));
            }
        }
        if unknown_origins {
            kept.push(UNKNOWN_ORIGINS_NOTE.into());
        }
        check_settled_originals(&root, &manifest, &mut result, &BTreeSet::new());
        let restored = result.blocked.is_empty();
        if let Some(checkouts) = checkouts {
            result.blocked.extend(checkouts.blocked);
            result.blocked_codes.extend(checkouts.blocked_codes);
        }
        if manifest.delivered.is_empty() && manifest.pending.is_empty() && restored {
            kept.extend(self.save_originals(&manifest, &mut result)?);
            let before_cleanup = manifest.clone();
            let mut restored_tool_file_fingerprints = BTreeMap::new();
            for target in PERSONAL_TARGETS {
                let path = Path::new(target.rules.destination);
                // A left file never gives way to saved rules changed since.
                if !manifest.master.overlays.contains_key(target.id)
                    || manifest.left_rule_files.contains_key(path)
                {
                    continue;
                }
                let snapshot = manifest
                    .restored_rules
                    .get(path)
                    .or_else(|| manifest.backup.get(path));
                if let Some(Snapshot::File { bytes, .. }) = snapshot {
                    restored_tool_file_fingerprints
                        .insert(target.id.to_owned(), fingerprint(bytes)?);
                }
            }
            if !manifest.settings_only {
                rulesync_registry::clear_delivery_state(&self.data)?;
            }
            // The setup backup is retired, but the personal rules and their
            // history remain the person's editable store after restore.
            manifest.adopted = false;
            manifest.backup.clear();
            // The restored native files now contain their own additions. A
            // later adoption takes a new backup and must not add them twice.
            manifest.authored_rules.clear();
            manifest.delivered.clear();
            manifest.stages.clear();
            manifest.recovery_issues.clear();
            manifest.restored_rules.clear();
            manifest.restored_tool_file_fingerprints = restored_tool_file_fingerprints;
            manifest.rule_share = None;
            manifest.extension_paths.clear();
            manifest.master = materialize_confirmed_tool_overrides(&manifest, &self.home);
            manifest.master.kept_own_rule_files.clear();
            manifest.kept_written_parts.clear();
            // A file left as it is holds what the person last wrote. Bringing
            // the setup in again reads their rules from it, not from an older
            // copy, and takes out the part Wenlan wrote.
            for (path, part) in std::mem::take(&mut manifest.left_rule_files) {
                for target in PERSONAL_TARGETS {
                    if path == Path::new(target.rules.destination) {
                        let overlays = &mut manifest.master.overlays;
                        overlays.insert(target.id.into(), String::new());
                        manifest
                            .kept_written_parts
                            .insert(target.id.into(), part.clone());
                    }
                }
            }
            manifest.master.unenrolled_overlays =
                manifest.master.overlays.keys().cloned().collect();
            manifest.master.skills.clear();
            manifest.skill_found_in.clear();
            // Older override records do not establish who authored them.
            // Record any canonicalized layer with unknown origin while the
            // prior recovery state is still available for rollback.
            personal_rules::checkpoint_master_change(self, &mut manifest, before_cleanup, false)?;
        } else {
            result.message =
                "Some paths could not be restored. The backup is still available".into();
        }
        if !kept.is_empty() {
            result.message = format!("{}.\n{}", result.message, kept.join("\n"));
        }
        Ok(result)
    }

    /// Keep the originals of the rule files restore left as they were, since
    /// the backup goes when restore is done, and name and show each one.
    fn save_originals(
        &self,
        manifest: &Manifest,
        result: &mut RulesSyncReport,
    ) -> Result<Vec<String>> {
        let folder = self
            .data
            .join("before-wenlan")
            .join(chrono::Utc::now().format("%Y%m%d-%H%M%S-%3f").to_string());
        let mut notes = Vec::new();
        for path in manifest.left_rule_files.keys() {
            let mut original_text = None;
            let before = match &manifest.backup[path] {
                Snapshot::Absent => "There was no file here before Wenlan.".to_owned(),
                Snapshot::Symlink { target, .. } => {
                    format!("Before Wenlan it was a link to {}.", target.display())
                }
                original => {
                    let saved = folder.join(path);
                    if let Some(parent) = saved.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    // Readable by the person only, whatever the original allowed.
                    let mut copy = tempfile::NamedTempFile::new_in(&folder)?;
                    std::io::Write::write_all(&mut copy, raw_text(original)?.as_bytes())?;
                    copy.persist(&saved)
                        .with_context(|| format!("write {}", saved.display()))?;
                    let shown = text(original)?.trim_end().to_owned();
                    let note = format!("The original is saved at {}:\n{shown}", saved.display());
                    original_text = Some(shown);
                    note
                }
            };
            notes.push(format!(
                "{}: you changed or removed one of your own rules in it, so restore left this file as it is. {before}",
                path.display()
            ));
            if let Some(target) = PERSONAL_TARGETS
                .iter()
                .find(|target| path == Path::new(target.rules.destination))
            {
                result
                    .left_as_edited
                    .push(wenlan_types::rulesync::LeftRuleFile {
                        tool: target.tool.display_name().to_owned(),
                        original: original_text,
                    });
            }
        }
        Ok(notes)
    }

    /// Everything restore would refuse, found without writing anything.
    /// The key copies it would keep are named too, since a refusal can ask
    /// the person to remove one.
    fn plan_restore(
        &self,
        root: &FileRoot,
        manifest: &Manifest,
    ) -> Result<(RulesSyncReport, Vec<String>)> {
        let mut plan = report("Restore changed nothing");
        let (in_place, kept) = self.plan_key_files(root, manifest, &mut plan)?;
        check_settled_originals(root, manifest, &mut plan, &in_place);
        let mut scratch = manifest.clone();
        self.restore_deliveries(root, &mut scratch, &mut plan, false, &in_place, true)?;
        Ok((plan, kept))
    }

    /// A refused restore writes nothing. A setup that is off with its backup
    /// kept (an earlier release's part restore, or an adoption that stopped
    /// early; the two look the same) is turned back on when a refusal needs
    /// a card, so sync raises it and review answers it.
    fn refuse_restore(
        &self,
        manifest: &mut Manifest,
        (mut refused, kept): (RulesSyncReport, Vec<String>),
    ) -> Result<RulesSyncReport> {
        // Only a waiting change needs the setup on; every other step works
        // with it off.
        let needs_card = refused
            .blocked
            .iter()
            .any(|block| block.contains(TO_REVIEW_COMMAND));
        if needs_card && !manifest.adopted && !manifest.backup.is_empty() {
            manifest.adopted = true;
            self.save(manifest)?;
            refused.message.push_str(". Your setup was off with its backup kept, so Wenlan turned it back on: sync and review work again");
        }
        if !kept.is_empty() {
            refused.message = format!("{}.\n{}", refused.message, kept.join("\n"));
        }
        Ok(refused)
    }

    fn restore_deliveries(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        result: &mut RulesSyncReport,
        extension_only: bool,
        in_place: &BTreeSet<PathBuf>,
        plan_only: bool,
    ) -> Result<()> {
        let selected = |manifest: &Manifest, path: &Path| {
            (!extension_only || manifest.extension_paths.contains(path)) && !in_place.contains(path)
        };
        result.extend_blocks(
            Code::RecoveryNeeded,
            manifest
                .recovery_issues
                .iter()
                .filter(|(path, _)| selected(manifest, path))
                .map(|(path, reason)| format!("{}: {reason}", path.display())),
        );
        let originals: Vec<_> = manifest
            .backup
            .keys()
            .filter(|path| selected(manifest, path))
            .cloned()
            .collect();
        for path in &originals {
            if wenlan_core::rulesync_personal_files::location_of(path).is_some()
                || wenlan_core::rulesync_settings::personal::is_settings_path(path)
            {
                if let Some(alias) = manifest.case_alias(root, path)? {
                    block_path(
                        result,
                        path,
                        Code::NameConflict,
                        format!(
                            "{} aliases {} in the local setup backup. Resolve the conflicting entries before restoring.",
                            path.display(),
                            alias.display()
                        ),
                    );
                    return Ok(());
                }
            }
        }
        ensure!(
            manifest
                .delivered
                .keys()
                .filter(|path| selected(manifest, path))
                .all(|path| manifest.backup.contains_key(path)),
            "the backup is incomplete"
        );
        let retained_skills = rulesync_registry::retained_new_skill_folders(
            &self.data,
            manifest.delivered.iter().filter_map(|(path, receipt)| {
                let Kind::RegistryDirectory { name } = &receipt.kind else {
                    return None;
                };
                (!extension_only && manifest.backup.get(path) == Some(&Snapshot::Absent))
                    .then_some((path.as_path(), name.as_str()))
            }),
        )?;
        let mut operations = Vec::new();
        for path in originals {
            if manifest.recovery_issues.contains_key(&path) {
                continue;
            }
            // A journaled write that did not land, or a path already restored
            // during recovery, has no active delivery to undo.
            let Some(delivered) = manifest.delivered.get(&path) else {
                continue;
            };
            let restore_rule = !extension_only && matches!(delivered.kind, Kind::Rule { .. });
            let original = manifest.backup[&path].clone();
            if matches!(delivered.kind, Kind::PersonalSettings { .. }) {
                match personal_settings::restore_operation(
                    &self.home, root, manifest, &path, &original,
                ) {
                    Ok(Some(op)) => {
                        #[cfg(windows)]
                        if let Err(reason) =
                            check_windows_restore(manifest, &path, &op.seen, &original)
                        {
                            result.block(
                                Code::RestoreBlocked,
                                format!("{} could not be restored. {reason}", path.display()),
                            );
                            continue;
                        }
                        if let Err(reason) = displaced::preflight(root, &self.data_files()?, &op) {
                            result.block(
                                Code::RestoreBlocked,
                                format!("{} could not be restored. {reason}", path.display()),
                            );
                            continue;
                        }
                        operations.push(op);
                    }
                    Ok(None) => personal_settings::forget_restore(manifest, &path),
                    Err(error) => result.block(
                        Code::RestoreBlocked,
                        format!("{} could not be restored. {error}", path.display()),
                    ),
                }
                continue;
            }
            let expected = &delivered.delivered;
            let read_for_restore = || {
                let alias = root.restore_leaf_alias(&path, |parent| {
                    (original == Snapshot::Absent && *expected == Snapshot::Absent)
                        || (selected(manifest, parent)
                            && !manifest.recovery_issues.contains_key(parent)
                            && manifest
                                .backup
                                .get(parent)
                                .is_some_and(Snapshot::is_directory)
                            && manifest
                                .delivered
                                .get(parent)
                                .is_some_and(|entry| entry.delivered == Snapshot::Absent))
                })?;
                // A reviewed leaf rename can be moved back only after the
                // journaled alternate spelling has been removed.
                if alias.is_some() && *expected != Snapshot::Absent {
                    return Err(std::io::Error::other("the destination spelling changed"));
                }
                if crate::rulesync_apply::is_personal_entry(&path) {
                    root.read_personal_file(&path, true)
                } else {
                    read_planned_path(root, &path, true, *expected == Snapshot::Absent)
                }
            };
            let seen = match read_for_restore() {
                Ok(current)
                    if manifest
                        .delivered
                        .get(&path)
                        .is_some_and(|record| is_rule_or_skill(&record.kind))
                        && storage::path_snapshot_has_credentials(
                            manifest,
                            &path,
                            &current,
                            Some(&self.home),
                        ) =>
                {
                    block_path(result, &path, Code::RestoreBlocked, credential_note(&path));
                    continue;
                }
                Ok(current) if extension_only && original == current => {
                    manifest.delivered.remove(&path);
                    continue;
                }
                Ok(current) if restore_rule || expected.matches_live(&current) => current,
                Err(error) => {
                    block_path(
                        result,
                        &path,
                        Code::RestoreBlocked,
                        format!("{} could not be restored. {error}", path.display()),
                    );
                    continue;
                }
                Ok(current) => {
                    let step = restore_step(root, manifest, &path, current == Snapshot::Absent);
                    block_path(
                        result,
                        &path,
                        Code::ChangedSinceDelivery,
                        format!("{} changed since delivery. {step}", path.display()),
                    );
                    continue;
                }
            };
            let desired = if path_blocked(&retained_skills, &path) && original == Snapshot::Absent {
                seen.clone()
            } else if restore_rule {
                match restore_rules::restored_rule(manifest, &path, &seen) {
                    Ok(Some(snapshot)) => {
                        manifest.left_rule_files.remove(&path);
                        snapshot
                    }
                    Ok(None) => {
                        let part = written_part(&manifest.delivered[&path].kind);
                        manifest
                            .left_rule_files
                            .insert(path.clone(), part.unwrap_or_default());
                        seen.clone()
                    }
                    Err(error) => {
                        let step = if seen == Snapshot::Absent {
                            answer_card_step()
                        } else {
                            PUT_BACK_STEP.into()
                        };
                        block_path(
                            result,
                            &path,
                            Code::RestoreBlocked,
                            format!("{} could not be restored. {error} {step}", path.display()),
                        );
                        continue;
                    }
                }
            } else {
                original.clone()
            };
            #[cfg(windows)]
            if let Err(reason) = check_windows_restore(manifest, &path, &seen, &original) {
                block_path(
                    result,
                    &path,
                    Code::RestoreBlocked,
                    format!("{} could not be restored. {reason}", path.display()),
                );
                continue;
            }
            operations.push(Pending {
                path,
                seen,
                desired,
                kind: None,
                allow_link: true,
            });
        }
        // Descendants are restored before their parent's final mode or link.
        operations.sort_by_key(|op| std::cmp::Reverse(op.path.components().count()));
        let mut removing = BTreeSet::new();
        let mut removing_entries = BTreeSet::new();
        let mut retained: BTreeSet<_> = operations
            .iter()
            .filter(|op| op.desired != Snapshot::Absent)
            .map(|op| op.path.clone())
            .collect();
        let mut kept_directories = BTreeSet::new();
        let mut kept_child: BTreeMap<PathBuf, PathBuf> = BTreeMap::new();
        let mut occupied = Vec::new();
        for op in &mut operations {
            if op.desired != Snapshot::Absent {
                // A folder that goes back to a file or a link must be empty
                // once restore has taken out what it removes.
                if op.seen.is_directory() && !op.desired.is_directory() {
                    for child in root.children(&op.path)?.difference(&removing) {
                        if !root
                            .entry_identity(child)?
                            .is_some_and(|id| removing_entries.contains(&id))
                        {
                            // Name the person's own entry, not a folder
                            // restore keeps only because it holds one.
                            let mut child = child.clone();
                            while let Some(inner) = kept_child.get(&child) {
                                child = inner.clone();
                            }
                            occupied.push((op.path.clone(), child));
                            break;
                        }
                    }
                }
                continue;
            }
            if op.seen.is_directory() {
                let children = root.children(&op.path)?;
                let mut unplanned = Vec::new();
                for child in children.difference(&removing) {
                    if !root
                        .entry_identity(child)?
                        .is_some_and(|id| removing_entries.contains(&id))
                    {
                        unplanned.push(child);
                    }
                }
                if !unplanned.is_empty()
                    && unplanned.iter().all(|child| {
                        retained.contains(*child)
                            || !manifest
                                .delivered
                                .keys()
                                .any(|path| path.starts_with(child))
                    })
                {
                    // Relinquish the directory while keeping the person's
                    // unrecorded contents in place.
                    // Prefer the person's own entry over one restore keeps.
                    let own = unplanned
                        .iter()
                        .find(|child| {
                            !retained.contains(**child) || kept_child.contains_key(**child)
                        })
                        .unwrap_or(&unplanned[0]);
                    kept_child.insert(op.path.clone(), (*own).clone());
                    retained.insert(op.path.clone());
                    kept_directories.insert(op.path.clone());
                    op.desired = op.seen.clone();
                    continue;
                }
            }
            if let Some(identity) = root.entry_identity(&op.path)? {
                removing_entries.insert(identity);
            }
            removing.insert(op.path.clone());
        }
        // The alternate spelling must be out of the way before a path
        // can be restored under its original spelling.
        let mut blocked = BTreeSet::new();
        let mut moves = plan_case_moves(root, operations.iter(), |path, alias| {
            block_path(
                result,
                path,
                Code::ChangedSinceDelivery,
                format!(
                    "{} changed since delivery. The current spelling is {}. Rename it back to the spelling Wenlan delivered, then run restore again.",
                    path.display(),
                    alias.display()
                ),
            );
            blocked.insert(path.to_owned());
            Ok(())
        })?;
        for (path, child) in occupied {
            block_path(
                result,
                &path,
                Code::RestoreBlocked,
                format!(
                    "{} could not be restored. Move {} out of {}, then run restore again.",
                    path.display(),
                    child.display(),
                    path.display()
                ),
            );
            blocked.insert(path);
        }
        if plan_only {
            return Ok(());
        }
        operations.retain(|op| !path_blocked(&blocked, &op.path));
        moves.retain(|path, _| !path_blocked(&blocked, path));
        let move_out = take_case_sources(&moves, &mut operations);
        for (path, status) in self.apply_batch(root, manifest, move_out, BatchMode::Restore)? {
            if status == ApplyOutcome::Applied {
                result.written.push(path.display().to_string());
            } else {
                block_path(
                    result,
                    &path,
                    Code::ChangedDuringRestore,
                    format!("{} changed during restore", path.display()),
                );
                blocked.insert(path);
            }
        }
        operations.retain(|op| {
            !moves.get(&op.path).is_some_and(|from| {
                blocked
                    .iter()
                    .any(|path| from.starts_with(path) || path.starts_with(from))
            })
        });
        self.prepare_restore_directories(root, manifest, result, &mut operations)?;
        if !extension_only
            && operations.is_empty()
            && (!manifest.delivered.is_empty() || !manifest.pending.is_empty())
        {
            self.save(manifest)?;
        }
        let (directories, contents) = operations
            .into_iter()
            .partition(|op| op.desired.is_directory());
        for (operations, mode) in [
            (contents, BatchMode::Restore),
            (directories, BatchMode::SealRestore { extension_only }),
        ] {
            for (path, status) in self.apply_batch(root, manifest, operations, mode)? {
                if status == ApplyOutcome::Applied
                    && !kept_directories.contains(&path)
                    && !manifest.left_rule_files.contains_key(&path)
                    && !path_blocked(&retained_skills, &path)
                {
                    result.written.push(path.display().to_string());
                } else if status != ApplyOutcome::Applied {
                    kept_directories.remove(&path);
                    block_path(
                        result,
                        &path,
                        Code::RestoreBlocked,
                        format!("{} could not be restored yet", path.display()),
                    );
                }
            }
        }
        if !kept_directories.is_empty() {
            result.message.push_str(&format!(
                ". Kept these directories because they still contain files. {}",
                kept_directories
                    .into_iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        Ok(())
    }

    fn prepare_restore_directories(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        result: &mut RulesSyncReport,
        operations: &mut Vec<Pending>,
    ) -> Result<()> {
        let parents = operations
            .iter()
            .filter(|op| op.seen != op.desired)
            .flat_map(|op| op.path.ancestors().skip(1))
            .collect::<BTreeSet<_>>();
        let modes: BTreeMap<_, _> = operations
            .iter()
            .filter(|op| op.desired.is_directory())
            .filter_map(|op| {
                let writable = match &op.seen {
                    Snapshot::Absent => Snapshot::private_directory(),
                    Snapshot::Directory { mode }
                        if !mode.permits_child_writes() && parents.contains(op.path.as_path()) =>
                    {
                        Snapshot::directory_with_permissions(mode.with_child_writes())
                    }
                    _ => return None,
                };
                Some((op.path.clone(), writable))
            })
            .collect();
        if modes.is_empty() {
            return Ok(());
        }
        // Keep an active receipt for each temporary mode. If restore is
        // interrupted, the original and this writable state are journaled.
        let mut prepare: Vec<_> = operations
            .iter()
            .filter_map(|op| {
                Some(Pending {
                    path: op.path.clone(),
                    seen: op.seen.clone(),
                    desired: modes.get(&op.path)?.clone(),
                    kind: Some(manifest.delivered.get(&op.path)?.kind.clone()),
                    allow_link: false,
                })
            })
            .collect();
        prepare.sort_by_key(|op| op.path.components().count());
        let mut blocked = BTreeSet::new();
        for (path, status) in self.apply_batch(root, manifest, prepare, BatchMode::Restore)? {
            if status != ApplyOutcome::Applied {
                block_path(
                    result,
                    &path,
                    Code::ChangedDuringRestore,
                    format!("{} changed while preparing restore", path.display()),
                );
                blocked.insert(path);
            }
        }
        operations.retain_mut(|op| {
            if path_blocked(&blocked, &op.path) {
                return false;
            }
            if let Some(mode) = modes.get(&op.path) {
                op.seen = mode.clone();
            }
            true
        });
        Ok(())
    }

    fn sync_batch(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        operations: Vec<Pending>,
        result: &mut RulesSyncReport,
    ) -> Result<Vec<(PathBuf, ApplyOutcome)>> {
        if operations.is_empty() {
            return Ok(Vec::new());
        }
        let mut worktrees = DeliveryWorktrees::new(&self.home)?;
        let mut approved = Vec::with_capacity(operations.len());
        for op in operations {
            if op.seen != op.desired {
                if let Some(reason) = worktrees.unreviewed(&op.path, &manifest.worktree_writes)? {
                    block_path(
                        result,
                        &op.path,
                        Code::GitUnreviewed,
                        format!("{}: {reason}", op.path.display()),
                    );
                    continue;
                }
            }
            approved.push(op);
        }
        self.apply_batch(root, manifest, approved, BatchMode::Continue)
    }

    fn sync_for_caller(
        &self,
        generated: &crate::skill_grow::ToolFileLines,
        caller: SyncCaller,
    ) -> Result<RulesSyncReport> {
        let _lock = self.lock()?;
        let root = self.home_files()?;
        let mut manifest = self.load()?.context("run wenlan rules adopt first")?;
        rulesync_registry::check_skill_format(&self.data)?;
        if self.finish_legacy_rule_import(&mut manifest)? {
            return Ok(report("Kept your saved Wenlan rules and tool files"));
        }
        let unresolved;
        let recovered = if caller == SyncCaller::Agent {
            if !manifest.extension_paths.is_empty() || !manifest.pending.is_empty() {
                return Ok(report(
                    "A tool update was interrupted. Open Wenlan to finish or undo it.",
                ));
            }
            unresolved = self.reconcile_key_intents(&root, &mut manifest)?;
            None
        } else {
            self.recover_pending(&root, &mut manifest)?;
            unresolved = self.reconcile_key_intents(&root, &mut manifest)?;
            self.recover_extension(&root, &mut manifest)?
        };
        let mut result = self.sync_member(&root, &mut manifest, generated, caller)?;
        for path in unresolved {
            result.block(
                Code::ReviewNeeded,
                format!(
                    "{}: Wenlan was interrupted while writing it, and it changed since. Put the changed setting back as it was, then sync again.",
                    path.display()
                ),
            );
        }
        if let Some(recovery) = recovered {
            result.message = format!("{}.\n{}", recovery.message, result.message);
            result.written.extend(recovery.written);
            let mut blocked = std::mem::take(&mut result.blocked)
                .into_iter()
                .zip(std::mem::take(&mut result.blocked_codes))
                .collect::<BTreeMap<_, _>>();
            blocked.extend(recovery.blocked.into_iter().zip(recovery.blocked_codes));
            (result.blocked, result.blocked_codes) = blocked.into_iter().unzip();
        }
        Ok(result)
    }

    fn finish_legacy_rule_import(&self, manifest: &mut Manifest) -> Result<bool> {
        if !manifest.legacy_source_following || !manifest.adopted || manifest.settings_only {
            return Ok(false);
        }
        manifest.legacy_source_following = false;
        manifest.rule_import_notice_pending = true;
        self.save(manifest)?;
        Ok(true)
    }

    fn sync_member(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        generated: &crate::skill_grow::ToolFileLines,
        caller: SyncCaller,
    ) -> Result<RulesSyncReport> {
        ensure!(manifest.adopted, "finish restoring the local setup first");
        self.cleanup_repeated_shared_lines(manifest)?;
        let generated = &manifest
            .page_rules
            .legacy_rules(&manifest.master.shared, generated);
        let mut result = report("Checked the local tool setup");
        let settings = wenlan_core::shared_space::settings_path();
        let layers = rulesync_team::load_layers(&settings)?;
        let session = RenderSession::new(&self.binary);
        let checkouts = crate::rulesync_checkout::refresh(
            self,
            &session,
            &settings,
            Some(&manifest.master),
            generated,
            caller == SyncCaller::Person,
        );
        self.sync_member_files(
            root,
            manifest,
            (generated, caller),
            (&settings, &layers),
            (
                &|target, source| self.render_member_rule(&session, target, source),
                &|renderer, skills| self.render_skills(&session, renderer, skills),
            ),
            &mut result,
        )?;
        if !checkouts.notice_codes.is_empty() {
            rulesync_layers::report_rejection(&mut result);
        }
        result.written.extend(checkouts.written);
        result.blocked.extend(checkouts.blocked);
        result.blocked_codes.extend(checkouts.blocked_codes);
        Ok(result)
    }

    fn cleanup_repeated_shared_lines(&self, manifest: &mut Manifest) -> Result<()> {
        // A tool's own rule lines can repeat a shared instruction after
        // formatting changes such as a different bullet or spacing. Remove
        // only those personal lines and journal the master update so the
        // existing rule history can restore it in one step.
        let mut next = manifest.master.clone();
        let mut changed = false;
        for (target, overlay) in &mut next.overlays {
            if manifest.master.kept_own_rule_files.contains(target)
                || manifest.master.unenrolled_overlays.contains(target)
            {
                continue;
            }
            let kept = manifest
                .kept_shared_duplicates
                .get(target)
                .cloned()
                .unwrap_or_default();
            let cleaned = rulesync_layers::remove_repeated_shared_lines(
                overlay,
                &manifest.master.shared,
                &repeat_owner(manifest, target),
                &kept,
            )?;
            changed |= cleaned != *overlay;
            *overlay = cleaned;
        }
        if changed {
            if let Some(update) =
                personal_rules::stage_master_cleanup_history(self, manifest, next)?
            {
                update.commit(manifest);
                self.save(manifest)?;
            }
        }
        Ok(())
    }

    fn sync_member_files<R, S>(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        (generated, caller): (&crate::skill_grow::ToolFileLines, SyncCaller),
        (settings, layers): (&Path, &[TeamRuleLayer]),
        renderers: (&R, &S),
        result: &mut RulesSyncReport,
    ) -> Result<()>
    where
        R: Fn(&str, &str) -> Result<SkillFiles>,
        S: Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    {
        let can_restore = caller == SyncCaller::Person;
        let mut held = BTreeSet::new();
        let mut had_team_blocks = BTreeSet::new();
        {
            for (path, record) in manifest.active_deliveries() {
                if !matches!(record.kind, Kind::Rule { .. }) {
                    continue;
                }
                let Ok(current) = root.read(path, false) else {
                    continue;
                };
                let Ok(content) = text(&current) else {
                    continue;
                };
                if !content.contains("<!-- WENLAN SHARED RULES") {
                    continue;
                }
                match rulesync_layers::blocks(content) {
                    Ok(blocks) if !blocks.is_empty() => {
                        had_team_blocks.insert(path.clone());
                    }
                    Ok(_) => (),
                    Err(_) => {
                        held.insert(path.clone());
                        block_path(result, path, Code::ReviewNeeded,
                            format!("{}: Team rule markers were changed. This file was left untouched; repair the markers before syncing.", path.display()));
                    }
                }
            }
        }
        let rejected = self.capture_team_edits(
            root,
            manifest,
            settings,
            if can_restore { &[] } else { layers },
            can_restore,
            result,
        )?;
        self.sync_deliveries(
            root,
            manifest,
            (generated, caller != SyncCaller::Agent),
            renderers,
            result,
            if can_restore { &held } else { &rejected },
        )?;
        for path in &had_team_blocks {
            if let Some((line, notice)) =
                result
                    .blocked
                    .iter_mut()
                    .zip(&result.blocked_codes)
                    .find(|(line, notice)| {
                        line.starts_with(&format!("{}:", path.display()))
                            && notice.code == Code::SharedRulePending
                    })
            {
                *line = format!(
                    "{}: The team rules block was left in place because it was edited.",
                    path.display()
                );
                let _ = notice;
            }
        }
        if result
            .written
            .iter()
            .any(|path| rejected.contains(Path::new(path)))
        {
            rulesync_layers::report_rejection(result);
        }
        rulesync_layers::refresh_answers(settings, &self.data, &self.home)?;
        if !had_team_blocks.is_empty()
            && !personal_rules::has_team_rules_moved_history(self, manifest)?
        {
            let removed = had_team_blocks.iter().any(|path| {
                !held.contains(path)
                    && root
                        .read(path, false)
                        .ok()
                        .and_then(|snapshot| text(&snapshot).ok().map(str::to_owned))
                        .is_some_and(|content| !content.contains("<!-- WENLAN SHARED RULES"))
            });
            if removed {
                personal_rules::stage_team_rules_moved_history(self, manifest)?;
                manifest.team_rules_moved_notice_pending = true;
                self.save(manifest)?;
            }
        }
        Ok(())
    }

    pub(crate) fn checkout(
        &self,
        repo: &Path,
        generated: &crate::skill_grow::ToolFileLines,
    ) -> Result<wenlan_types::rulesync::CheckoutRulesReceipt> {
        let _lock = self.lock()?;
        let manifest = self
            .load()?
            .filter(|manifest| manifest.adopted)
            .context("run wenlan rules adopt first")?;
        let generated = &manifest
            .page_rules
            .legacy_rules(&manifest.master.shared, generated);
        crate::rulesync_checkout::open(self, repo, &manifest.master, generated)
    }

    fn capture_team_edits(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        settings: &Path,
        layers: &[TeamRuleLayer],
        can_restore: bool,
        result: &mut RulesSyncReport,
    ) -> Result<BTreeSet<PathBuf>> {
        let accessible: BTreeMap<_, _> = layers
            .iter()
            .map(|layer| Ok((rulesync_layers::key(layer)?, layer)))
            .collect::<Result<_>>()?;
        let keys: BTreeSet<_> = accessible.keys().cloned().collect();
        let paths: Vec<_> = manifest
            .active_deliveries()
            .filter_map(|(path, record)| {
                matches!(record.kind, Kind::Rule { .. }).then_some(path.clone())
            })
            .collect();
        let mut operations = Vec::new();
        for path in &paths {
            let Ok(current) = root.read(path, false) else {
                continue;
            };
            if snapshot_has_credentials(&current) {
                continue;
            }
            let record = &manifest.delivered[path];
            let previous = record.observed.as_ref().unwrap_or(&record.delivered);
            let (Ok(before), Ok(delivered), Ok(after)) =
                (text(previous), text(&record.delivered), text(&current))
            else {
                continue;
            };
            let Ok(additions) = rulesync_layers::revoked_additions(before, delivered, after, &keys)
            else {
                continue;
            };
            let Ok(mut desired) = without_revoked_rules(&current, &keys) else {
                continue;
            };
            if !additions.is_empty() {
                let Ok(personal) = text(&desired) else {
                    continue;
                };
                let separator = if personal.is_empty() || personal.ends_with('\n') {
                    ""
                } else {
                    "\n"
                };
                let raw = raw_text(&desired)?;
                let header = &raw[..raw.len() - personal.len()];
                desired = with_bytes(
                    &desired,
                    format!("{header}{personal}{separator}{additions}").into_bytes(),
                );
            }
            if current != desired {
                operations.push(Pending {
                    path: path.clone(),
                    seen: current,
                    desired,
                    kind: Some(Kind::RuleRevocation {
                        accessible: keys.clone(),
                    }),
                    allow_link: false,
                });
            }
        }
        self.apply_batch(root, manifest, operations, BatchMode::Continue)?;

        let mut changed = false;
        let mut rejected = BTreeSet::new();
        for path in paths {
            let record = &manifest.delivered[&path];
            let previous = record.observed.as_ref().unwrap_or(&record.delivered);
            let Ok(current) = root.read(&path, false) else {
                continue;
            };
            if snapshot_has_credentials(&current) {
                continue;
            }
            let (Ok(before), Ok(after)) = (text(&record.delivered), text(&current)) else {
                continue;
            };
            let Ok(edits) = rulesync_layers::edits(before, after) else {
                continue;
            };
            if edits.is_empty() {
                changed |= manifest.shared_rule_proposals.remove(&path).is_some();
                continue;
            }
            if edits.iter().any(|(key, _)| !keys.contains(*key)) {
                continue;
            }
            let mut receipts = manifest
                .shared_rule_proposals
                .remove(&path)
                .unwrap_or_default();
            let old = receipts.clone();
            let review = rulesync_layers::review_edits(
                settings,
                &accessible,
                edits,
                &mut receipts,
                &path,
                &self.data,
                &self.home,
            );
            changed |= receipts != old;
            if !receipts.is_empty() {
                manifest
                    .shared_rule_proposals
                    .insert(path.clone(), receipts);
            }
            if let Err(error) = &review {
                result.block(
                    Code::SharedRuleChanged,
                    format!("{}: {error:#}", path.display()),
                );
                continue;
            }
            if let Ok(rulesync_layers::SharedReview::Decided {
                rejected: was_rejected,
            }) = review
            {
                if was_rejected {
                    rejected.insert(path.clone());
                    // A background refresh has no person to receive the notice.
                    if !can_restore {
                        continue;
                    }
                }
                // A settled proposal permits replacing only the exact snapshot
                // we checked. Leave any simultaneous personal edit in place.
                if rulesync_layers::only_personal(text(previous)?)?
                    != rulesync_layers::only_personal(after)?
                {
                    continue;
                }
                if previous != &current {
                    manifest
                        .delivered
                        .get_mut(&path)
                        .expect("managed rule")
                        .observe(current);
                    changed = true;
                }
            }
        }
        if changed {
            self.save(manifest)?;
        }
        Ok(rejected)
    }

    #[cfg(test)]
    fn sync_locked(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        generated: &crate::skill_grow::ToolFileLines,
        render_rule: impl Fn(&str, &str) -> Result<BTreeMap<PathBuf, Vec<u8>>>,
        render_skills: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<RulesSyncReport> {
        ensure!(
            manifest.adopted,
            "the previous adoption stopped early. Restore it first"
        );
        self.cleanup_repeated_shared_lines(manifest)?;
        let mut result = report("Checked the local tool setup");
        if self.finish_legacy_rule_import(manifest)? {
            return Ok(result);
        }
        self.sync_deliveries(
            root,
            manifest,
            (generated, true),
            (&render_rule, &render_skills),
            &mut result,
            &BTreeSet::new(),
        )?;
        Ok(result)
    }

    fn sync_deliveries<R, S>(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        (generated, accept_overlay_edits): (&crate::skill_grow::ToolFileLines, bool),
        renderers: (&R, &S),
        result: &mut RulesSyncReport,
        held_for_notice: &BTreeSet<PathBuf>,
    ) -> Result<()>
    where
        R: Fn(&str, &str) -> Result<SkillFiles>,
        S: Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    {
        self.migrate_legacy_cursor_rule(root, manifest, result, false)?;
        let added = additional_targets(&self.home, &manifest.master)?;
        if !added.is_empty() && manifest.extension_paths.is_empty() {
            let tools = added
                .iter()
                .map(|target| target.tool.display_name())
                .collect::<Vec<_>>()
                .join(", ");
            result.message.push_str(&format!(
                "\nAdditional tools available: {tools}. Run `wenlan rules adopt` to review and add them."
            ));
        }
        let added_files = additional_personal_files(
            &self.home,
            &manifest.master,
            &personal_files::known_paths(manifest),
        )?;
        if !added_files.is_empty() {
            let count = added_files.len();
            result.message.push_str(&format!(
                "\nFound {count} additional command or subagent file(s). Run `wenlan rules adopt` to review and add them."
            ));
        }
        let mut replacements = BTreeMap::new();
        let mut blocked = self.pull_back(
            root,
            manifest,
            result,
            accept_overlay_edits,
            Some(&mut replacements),
            renderers.1,
        )?;
        // A line just taken in from a tool's file that repeats a shared rule
        // goes in this same pass, before the delivery writes the file.
        self.cleanup_repeated_shared_lines(manifest)?;
        blocked.extend(held_for_notice.iter().cloned());
        self.replace_team_copies(manifest, replacements, &mut blocked, renderers.1, result)?;
        self.deliver_locked(root, manifest, generated, renderers, &blocked, result)
    }

    /// Puts the person's own skill over each unchanged team copy `pull_back`
    /// found it could replace, with no review. One that cannot be placed
    /// now waits for the person, and its folder is held back.
    fn replace_team_copies(
        &self,
        manifest: &mut Manifest,
        replacements: BTreeMap<PathBuf, String>,
        blocked: &mut BTreeSet<PathBuf>,
        render: &impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
        result: &mut RulesSyncReport,
    ) -> Result<()> {
        for (folder, id) in replacements {
            if path_blocked(blocked, &folder) {
                continue;
            }
            let mut store = rulesync_registry::SkillStore::open(&self.data)?;
            // Only a plan with nothing blocked that writes this folder is
            // applied.
            let accepted = rulesync_registry::prepare_skill_review(
                self,
                &mut store,
                &id,
                None,
                |_| Ok(()),
                render,
                None,
            )
            .map_err(|error| ServerError::Conflict(format!("{error:#}")))
            .and_then(|prepared| {
                if !prepared.preview.blocked.is_empty() || !prepared.delivery.plans_under(&folder) {
                    return Err(ServerError::Conflict("the plan is blocked".into()));
                }
                let token = prepared.preview.token.clone();
                rulesync_registry::accept_skill_review(self, store, prepared, Some(&token))
            })
            .inspect_err(|error| {
                tracing::warn!(%error, "[rules setup] own skill not placed over the team copy");
            })
            .ok();
            *manifest = self
                .load()?
                .context("missing tool setup after skill delivery")?;
            match accepted {
                Some(wenlan_types::rulesync_skill::SaveSkillResult::Saved {
                    delivery: Some(delivery),
                    ..
                }) => result.written.extend(delivery.written),
                Some(_) => {}
                // A copy its team no longer sends is not kept for the
                // review: it goes as any withdrawn copy does.
                None if self.team_copy_withdrawn(manifest, &folder) => {}
                None => {
                    blocked.insert(folder.clone());
                    block_path(
                        result,
                        &folder,
                        Code::ReviewNeeded,
                        format!(
                            "A saved skill is ready to review for this tool. Run `{}`.",
                            wenlan_types::rulesync_skill::PENDING_SKILLS_COMMAND
                        ),
                    );
                }
            }
        }
        Ok(())
    }

    /// Background delivery shares the same receipt checks and writer as Sync.
    /// The watcher owns the lock and leaves recovery and review to the person.
    fn watch_delivery(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        generated: &crate::skill_grow::ToolFileLines,
        render_rule: impl Fn(&str, &str) -> Result<SkillFiles>,
        render_skills: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<()> {
        let mut result = report("Checked the local tool setup");
        // An edited old Cursor file waits for a sync, which tells the person.
        if self.migrate_legacy_cursor_rule(root, manifest, &mut result, true)? {
            return Ok(());
        }
        let mut replacements = BTreeMap::new();
        let mut blocked = self.pull_back(
            root,
            manifest,
            &mut result,
            true,
            Some(&mut replacements),
            &render_skills,
        )?;
        // As in a sync: a repeat of a shared rule just taken in goes now.
        self.cleanup_repeated_shared_lines(manifest)?;
        // As in a sync: the person's own skill takes the place of the
        // team's unchanged copy, so its delivery is not left waiting and
        // does not stop the rest of this pass.
        self.replace_team_copies(
            manifest,
            replacements,
            &mut blocked,
            &render_skills,
            &mut result,
        )?;
        if !blocked.is_empty()
            || !result.proposals.is_empty()
            || !manifest.shared_rule_proposals.is_empty()
            || rulesync_registry::has_pending_skill_reviews(&self.data)?
            || Self::has_settings_receipt_mismatch(root, manifest)?
            || crate::rulesync_settings_routes::has_settings_review(self, root)?
        {
            return Ok(());
        }
        self.deliver_locked(
            root,
            manifest,
            generated,
            (&render_rule, &render_skills),
            &blocked,
            &mut result,
        )
    }

    fn has_settings_receipt_mismatch(root: &FileRoot, manifest: &Manifest) -> Result<bool> {
        for (path, delivery) in manifest.active_deliveries() {
            if matches!(delivery.kind, Kind::Settings)
                && !delivery.delivered.matches_live(&root.read(path, false)?)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn deliver_locked<R, S>(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        generated: &crate::skill_grow::ToolFileLines,
        (render_rule, render_skills): (&R, &S),
        blocked: &BTreeSet<PathBuf>,
        result: &mut RulesSyncReport,
    ) -> Result<()>
    where
        R: Fn(&str, &str) -> Result<SkillFiles>,
        S: Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    {
        let (held, removals) = self.deliver_read_when_needed(root, manifest, result)?;
        self.deliver_rules(
            root,
            manifest,
            generated,
            render_rule,
            blocked,
            &held,
            result,
        )?;
        self.remove_read_when_needed(root, manifest, removals, result)?;
        let saved = rulesync_registry::saved_skill_deliveries(&self.data)?;
        self.sync_skills(
            root,
            manifest,
            blocked,
            result,
            (&saved, &BTreeSet::new()),
            render_skills,
        )?;
        self.sync_personal_settings(root, manifest, result, None)?;
        // Installed skills first: one the person installed under a team
        // skill's name is put over the team's unchanged copy in the same
        // write, so no tool is left without either. The team's skills then
        // see the installed one only where it really is.
        self.sync_registry(root, manifest, blocked, result, &saved, render_skills)?;
        self.sync_team_skills(root, manifest, blocked, result, &saved)?;
        self.skills_went_back(manifest)
    }

    #[allow(clippy::too_many_arguments)]
    fn deliver_rules(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        generated: &crate::skill_grow::ToolFileLines,
        render_rule: &impl Fn(&str, &str) -> Result<SkillFiles>,
        blocked: &BTreeSet<PathBuf>,
        held: &BTreeSet<String>,
        result: &mut RulesSyncReport,
    ) -> Result<()> {
        let generated = &manifest
            .page_rules
            .legacy_rules(&manifest.master.shared, generated);
        let had_issues = !std::mem::take(&mut manifest.delivery_issues).is_empty();
        let paths: Vec<_> = manifest
            .active_deliveries()
            .map(|(path, _)| path.clone())
            .collect();
        let mut operations = Vec::new();
        for path in paths {
            if blocked.contains(&path) {
                continue;
            }
            let delivery = &manifest.delivered[&path];
            let Kind::Rule { target, .. } = &delivery.kind else {
                continue;
            };
            let mut seen = delivery
                .observed
                .as_ref()
                .unwrap_or(&delivery.delivered)
                .clone();
            let actual = root.read(&path, false)?;
            // The file as read with the team part last, where its review
            // left it (the person's lines after it moved above it).
            let placed = match team_part_in(&delivery.kind, &actual) {
                TeamPart::Placed(placed) => Some(placed),
                TeamPart::InPlace | TeamPart::Damaged => None,
            };
            if let (Ok(expected), Ok(current)) =
                (text(&seen), text(placed.as_ref().unwrap_or(&actual)))
            {
                if expected.replace("\r\n", "\n") == current.replace("\r\n", "\n") {
                    seen = actual;
                }
            }
            let target = target.clone();
            let master = read_when_needed::pointing_to_bodies(&manifest.master, held);
            let source = match master.rule_text(&target, generated, &self.home) {
                Ok(text) => text,
                Err(error) => {
                    manifest
                        .delivery_issues
                        .insert(path.clone(), RuleDeliveryIssue::MasterConflict);
                    block_path(
                        result,
                        &path,
                        Code::RuleConflict,
                        format!(
                            "{}: {error}. Wenlan left this file as it is. Edit it to the lines you \
                             want, then answer its card with `{TO_REVIEW_COMMAND}`.",
                            path.display()
                        ),
                    );
                    continue;
                }
            };
            let output = match render_rule(&target, &source) {
                Ok(output) => output,
                Err(error) => {
                    manifest
                        .delivery_issues
                        .insert(path.clone(), RuleDeliveryIssue::RendererUnavailable);
                    block_path(
                        result,
                        &path,
                        Code::RenderUnavailable,
                        format!("{}: {error:#}", path.display()),
                    );
                    continue;
                }
            };
            let Some(bytes) = output.get(&path) else {
                manifest
                    .delivery_issues
                    .insert(path.clone(), RuleDeliveryIssue::MissingOutput);
                block_path(
                    result,
                    &path,
                    Code::RenderMissing,
                    format!("{}: rulesync did not render this file", path.display()),
                );
                continue;
            };
            if seen == Snapshot::Absent
                && std::str::from_utf8(bytes).is_ok_and(|text| text.trim().is_empty())
            {
                // An enrolled target can have no rules yet. Keep its absent
                // receipt until shared, team, or generated content renders.
                continue;
            }
            let rendered = std::str::from_utf8(bytes)
                .ok()
                .map(|rendered| match text(&seen) {
                    Ok(existing) if existing.contains("\r\n") => {
                        let body = if target == "cursor" {
                            cursor_rule_body(rendered).unwrap_or(rendered)
                        } else {
                            rendered
                        };
                        let body = body.replace("\r\n", "\n").replace('\n', "\r\n");
                        if target == "cursor" && cursor_rule_body(rendered).is_some() {
                            format!("{CURSOR_RULE_HEADER}{body}").into_bytes()
                        } else {
                            body.into_bytes()
                        }
                    }
                    _ => bytes.clone(),
                })
                .unwrap_or_else(|| bytes.clone());
            // A file put back after it was removed gets the mode Wenlan
            // delivered it with, not the private default for new files.
            let desired = match (&seen, &delivery.delivered) {
                (Snapshot::File { .. }, _) => with_bytes(&seen, rendered),
                (_, Snapshot::File { mode, .. }) => {
                    Snapshot::file_with_permissions(rendered, *mode)
                }
                _ => with_bytes(&seen, rendered),
            };
            if desired == seen && delivery.observed.is_none() {
                continue;
            }
            operations.push(Pending {
                path,
                seen,
                desired,
                kind: Some(Kind::rule(&master, &target, generated, source, &self.home)),
                allow_link: false,
            });
        }
        for (path, status) in self.sync_batch(root, manifest, operations, result)? {
            if status == ApplyOutcome::Applied {
                result.written.push(path.display().to_string());
            } else {
                manifest
                    .delivery_issues
                    .insert(path.clone(), RuleDeliveryIssue::ConcurrentEdit);
                block_path(
                    result,
                    &path,
                    Code::ChangedDuringSync,
                    format!("{} changed during sync", path.display()),
                );
            }
        }
        if had_issues || !manifest.delivery_issues.is_empty() {
            self.save(manifest)?;
        }
        Ok(())
    }

    /// Earlier releases wrote Cursor's rules to `.cursor/AGENTS.md`, which
    /// Cursor never reads. Track the new file instead, then put back the old
    /// one only when it is still exactly what Wenlan wrote.
    fn migrate_legacy_cursor_rule(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        result: &mut RulesSyncReport,
        background: bool,
    ) -> Result<bool> {
        let old_path = Path::new(".cursor/AGENTS.md");
        let new_path = Path::new(".cursor/rules/wenlan.mdc");
        let Some(legacy) = manifest.delivered.get(old_path) else {
            return Ok(false);
        };
        if !matches!(&legacy.kind, Kind::Rule { target, .. } if target == "cursor") {
            return Ok(false);
        }
        // An install from before Cursor read ~/.cursor/rules knows only the
        // old file: the new one starts as not written yet, and this sync
        // writes it.
        if !manifest.delivered.contains_key(new_path) {
            let fresh = Delivery {
                kind: legacy.kind.clone(),
                delivered: Snapshot::Absent,
                observed: None,
                reviewed: false,
                at: legacy.at,
                rule_revision: None,
            };
            // Restore takes the new file back to what was there before.
            let before = match root.read(new_path, false) {
                Ok(before) => before,
                Err(error) => {
                    result.block(Code::ReadFailed, format!("Left ~/.cursor/rules/wenlan.mdc because it could not be read ({error:#}); check the Cursor folder and sync again."));
                    return Ok(false);
                }
            };
            manifest.delivered.insert(new_path.to_owned(), fresh);
            manifest.backup.entry(new_path.to_owned()).or_insert(before);
        }
        let Some(legacy) = manifest.delivered.get(old_path) else {
            return Ok(false);
        };
        // Wenlan wrote no old file to take back: stop tracking it.
        let delivered_bytes = match &legacy.delivered {
            Snapshot::File { bytes, .. } => bytes.clone(),
            _ => {
                manifest.delivered.remove(old_path);
                manifest.delivery_issues.remove(old_path);
                self.save(manifest)?;
                return Ok(false);
            }
        };
        let actual = match root.read(old_path, false) {
            Ok(actual) => actual,
            Err(error) => {
                manifest.delivered.remove(old_path);
                manifest.delivery_issues.remove(old_path);
                result.block(
                    Code::ReadFailed,
                    format!("Left ~/.cursor/AGENTS.md because it could not be read ({error:#}); Cursor doesn't read it."),
                );
                self.save(manifest)?;
                return Ok(false);
            }
        };
        let actual_is_delivery =
            matches!(&actual, Snapshot::File { bytes, .. } if bytes == &delivered_bytes);
        match actual {
            Snapshot::File { ref bytes, .. }
                if bytes == &delivered_bytes
                    && matches!(
                        manifest.backup.get(old_path),
                        None | Some(Snapshot::File { .. } | Snapshot::Absent)
                    ) =>
            {
                let desired = manifest
                    .backup
                    .get(old_path)
                    .cloned()
                    .unwrap_or(Snapshot::Absent);
                let outcomes = self.sync_batch(
                    root,
                    manifest,
                    vec![Pending {
                        path: old_path.to_owned(),
                        seen: actual,
                        desired,
                        kind: None,
                        allow_link: false,
                    }],
                    result,
                )?;
                if outcomes
                    .iter()
                    .any(|(_, status)| *status == ApplyOutcome::Applied)
                {
                    result.written.push(old_path.display().to_string());
                }
            }
            Snapshot::File { .. } if background => return Ok(true),
            Snapshot::File { .. } => {
                let reason = if actual_is_delivery {
                    "it was a link before Wenlan"
                } else {
                    "it was edited"
                };
                manifest.delivered.remove(old_path);
                manifest.delivery_issues.remove(old_path);
                result.block(
                    Code::UnverifiedRule,
                    format!("Left ~/.cursor/AGENTS.md because {reason}; Cursor doesn't read it."),
                );
                self.save(manifest)?;
            }
            Snapshot::Absent => {
                manifest.delivered.remove(old_path);
                manifest.delivery_issues.remove(old_path);
                self.save(manifest)?;
            }
            _ => {
                manifest.delivered.remove(old_path);
                manifest.delivery_issues.remove(old_path);
                result.block(
                    Code::RuleFileLinked,
                    "Left ~/.cursor/AGENTS.md because it is not a regular file; Cursor doesn't read it.",
                );
                self.save(manifest)?;
            }
        }
        Ok(false)
    }

    fn pull_back(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        result: &mut RulesSyncReport,
        accept_overlay_edits: bool,
        mut replacements: Option<&mut BTreeMap<PathBuf, String>>,
        render: &impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<BTreeSet<PathBuf>> {
        let skills = self.managed_skills(manifest, &BTreeSet::new());
        let mut unmanaged = manifest.unmanaged_skills.clone();
        // A team's skill is the team's: never offered as the person's own.
        unmanaged.extend(
            manifest
                .active_deliveries()
                .filter(|(_, record)| matches!(record.kind, Kind::TeamSkill { .. }))
                .map(|(path, _)| path.clone()),
        );
        unmanaged.extend(
            PERSONAL_TARGETS
                .iter()
                .filter(|target| !manifest.master.enrolls_target(target.id))
                .flat_map(|target| target.skill_roots().map(PathBuf::from)),
        );
        // A saved skill's delivery is asked only for a tool it can be put
        // in, and never where the team's copy of that name was changed by
        // hand: that copy stays, and the sync says how to use the person's
        // own skill there instead.
        let delivered_to = skill_delivery_targets(manifest);
        let enrolled = PERSONAL_TARGETS
            .iter()
            .filter(|target| {
                manifest.master.enrolls_target(target.id) && delivered_to.contains(target.id)
            })
            .map(|target| target.tool)
            .collect();
        let team_copies = team_skills::unchanged_team_skill_folders(root, manifest);
        let changed_team_copies = team_skills::changed_team_skill_folders(root, manifest);
        let mut skills = rulesync_registry::collect_tool_proposals_beside(
            &self.home,
            &self.data,
            &skills,
            &unmanaged,
            &enrolled,
            &changed_team_copies,
            // A stored skill that fails its checks is reported by delivery;
            // here only its name counts, so no skill in a tool turns "new".
            rulesync_registry::held_for_review().as_ref(),
            &rulesync_registry::TakenIn {
                authored: manifest
                    .master
                    .skills
                    .iter()
                    .filter(|skill| skill.upstream.is_some())
                    .map(|skill| skill.name.clone())
                    .collect(),
                texts: manifest
                    .master
                    .skills
                    .iter()
                    .flat_map(|skill| {
                        let folders = skill.locations.values().flatten();
                        folders.map(|folder| (folder.clone(), skill.files.clone()))
                    })
                    .collect(),
            },
        )?;
        let Pullback {
            drafts,
            cards,
            mut blocked,
            credentials,
        } = inspect(&self.home, &self.data, root, manifest)?;
        // The person's own skill takes the place of an unchanged team copy
        // by itself, with no review.
        for (folder, id) in std::mem::take(&mut skills.deliveries) {
            if path_blocked(&manifest.unmanaged_skills, &folder) || !team_copies.contains(&folder) {
                continue;
            }
            if let Some(replacements) = replacements.as_deref_mut() {
                skills.blocked.remove(&folder);
                replacements.insert(folder, id);
                continue;
            }
            let mut store = rulesync_registry::SkillStore::open(&self.data)?;
            let prepared = rulesync_registry::prepare_skill_review(
                self,
                &mut store,
                &id,
                None,
                |_| Ok(()),
                render,
                None,
            );
            if prepared.is_ok_and(|prepared| {
                prepared.preview.blocked.is_empty() && prepared.delivery.plans_under(&folder)
            }) {
                result.message.push_str(&format!(
                    "\n{}: Your skill will replace the team's copy in this tool at the next sync.",
                    folder.display()
                ));
                skills.covered.insert(folder);
            }
        }
        blocked.extend(skills.blocked);
        // The person's own skill cannot be queued for this tool: the
        // team's copy of that name stays there until it can.
        for folder in skills.unqueued {
            if manifest.active_deliveries().any(|(path, record)| {
                path == &folder && matches!(record.kind, Kind::TeamSkill { .. })
            }) {
                blocked.entry(folder).or_insert((Code::SkillQueueFull, "The review list is full, so your own skill is not in this tool yet; run `wenlan rules review` first, then sync again.".into()));
            }
        }
        let previous_credentials = manifest.credentials.clone();
        manifest.credentials.rules = credentials;
        manifest.credentials.skills.retain(|path, _| {
            path_blocked(&manifest.unmanaged_skills, path) && kept_skill_asset(root, path)
        });
        manifest.credentials.skills.extend(skills.credentials);
        let previous = (
            manifest.scope_reviews.len(),
            manifest.scope_review_heads.len(),
        );
        if !drafts.is_empty() {
            // A newer edit that raises its own card leaves the waiting scope
            // card in place: the person hasn't answered either yet, and the
            // tool must not drop out of the shared rules meanwhile.
            let unchanged = |path: &Path| {
                !drafts.iter().any(|draft| draft.path == path)
                    || cards
                        .iter()
                        .any(|card| card.paths.iter().any(|card_path| card_path == path))
            };
            manifest
                .scope_reviews
                .retain(|_, review| unchanged(&review.path));
            manifest
                .scope_review_heads
                .retain(|path, _| unchanged(path));
        }
        let mut changed = previous_credentials != manifest.credentials
            || previous
                != (
                    manifest.scope_reviews.len(),
                    manifest.scope_review_heads.len(),
                );
        for draft in drafts
            .iter()
            .filter(|draft| !cards.iter().any(|card| card.paths.contains(&draft.path)))
        {
            if matches!(draft.scope, DraftScope::Overlay(_)) && !accept_overlay_edits {
                blocked.insert(
                    draft.path.clone(),
                    (
                        Code::ChangedSinceDelivery,
                        "Sync the tool edit from Wenlan to save it.".into(),
                    ),
                );
                continue;
            }
            record_rule_edit(self, manifest, draft)?;
            changed = true;
        }
        if changed {
            self.save(manifest)?;
        }
        for card in cards {
            for path in card.paths {
                if card.wire.reason_code == Some(Code::RuleFileRemoved) {
                    blocked.insert(path, (Code::RuleFileRemoved, format!("This file was removed outside Wenlan and was left removed. Use `{TO_REVIEW_COMMAND}` with the proposal below to put it back or keep it removed.")));
                    continue;
                }
                let change = if matches!(manifest.delivered[&path].kind, Kind::PersonalFile) {
                    "Command or subagent"
                } else {
                    "Rule"
                };
                blocked.insert(path, (Code::ReviewNeeded, format!("{change} changes need your approval. Use `wenlan rules review` with the proposal below.")));
            }
            result.proposals.push(card.wire);
        }
        result
            .proposals
            .extend(scope_cards(manifest, &self.home, |review| {
                !blocked.contains_key(&review.path)
            })?);
        for (path, (code, reason)) in &blocked {
            if skills.covered.contains(path) {
                continue;
            }
            block_path(result, path, *code, format!("{}: {reason}", path.display()));
        }
        // Report paths omitted from adoption without turning them into review
        // blockers for deliveries to the other tools.
        let blocked = blocked.into_keys().collect();
        let locations = &manifest.credentials;
        let paths = locations
            .rules
            .keys()
            .chain(locations.skills.keys())
            .filter(|path| !path_blocked(&blocked, path));
        for note in credential_notes(paths) {
            result.message.push('\n');
            result.message.push_str(&note);
        }
        Ok(blocked)
    }

    fn sync_registry(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        blocked: &BTreeSet<PathBuf>,
        result: &mut RulesSyncReport,
        saved: &SavedSkillDeliveries,
        render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<()> {
        self.settle_gone_saved_copies(root, manifest, blocked, result, saved)?;
        let plan = self.plan_registry(
            root,
            manifest,
            blocked,
            result,
            RegistryInputs::Sync(saved),
            render,
        )?;
        let packages = plan.packages.clone();
        self.apply_registry(root, manifest, result, plan)?;
        // A tool that now holds the text it missed is like any other again.
        let mut caught_up = Vec::new();
        for target in PERSONAL_TARGETS {
            let missed = saved.catch_up.get(&target.tool);
            for name in missed.into_iter().flat_map(|source| source.files.keys()) {
                if target.skill_roots().any(|root| {
                    let folder = Path::new(root).join(name);
                    let shown = folder.display().to_string();
                    packages.contains(&folder)
                        && !result.blocked.iter().any(|line| {
                            line.strip_prefix(&shown)
                                .is_some_and(|rest| rest.starts_with(['/', '\\', ':', ' ']))
                        })
                }) {
                    caught_up.push((name.as_str(), target.tool));
                }
            }
        }
        rulesync_registry::settle_caught_up(&self.data, &caught_up)
    }

    /// The files of the skill of this name the person brought in from their
    /// tools, when every tool that has it holds the same files. None for a
    /// skill from an author, or one whose copies differ.
    pub(crate) fn adopted_skill_source(&self, name: &str) -> Result<Option<SkillFiles>> {
        let Some(manifest) = self.load()?.filter(|manifest| manifest.adopted) else {
            return Ok(None);
        };
        let mut copies = manifest
            .master
            .skills
            .into_iter()
            .filter(|skill| skill.name == name);
        let Some(first) = copies.next().filter(|skill| skill.upstream.is_none()) else {
            return Ok(None);
        };
        Ok(copies
            .all(|skill| skill.upstream.is_none() && skill.files == first.files)
            .then_some(first.files))
    }

    pub(crate) fn adopted_skill_folders(&self, name: &str) -> Result<BTreeSet<PathBuf>> {
        if self.adopted_skill_source(name)?.is_none() {
            return Ok(BTreeSet::new());
        }
        Ok(self
            .load()?
            .into_iter()
            .flat_map(|manifest| manifest.master.skills)
            .filter(|skill| skill.name == name)
            .flat_map(|skill| skill.locations.into_values().flatten())
            .collect())
    }

    /// The connected tools a skill of the person's is delivered to whose
    /// folder is gone.
    pub(crate) fn skill_tools_gone(&self) -> Result<Vec<SavedSkillTool>> {
        let Some(manifest) = self.load()? else {
            return Ok(Vec::new());
        };
        let delivered_to = skill_delivery_targets(&manifest);
        let root = self.home_files()?;
        Ok(PERSONAL_TARGETS
            .iter()
            .filter(|target| {
                manifest.master.enrolls_target(target.id)
                    && delivered_to.contains(target.id)
                    && root.read(target.folder(), false).ok() == Some(Snapshot::Absent)
            })
            .map(|target| target.tool)
            .collect())
    }

    /// The tools whose skills folder Wenlan's records hold a copy of `name` in.
    pub(crate) fn tools_given_skill(&self, name: &str) -> Result<BTreeSet<SavedSkillTool>> {
        let Some(manifest) = self.load()? else {
            return Ok(BTreeSet::new());
        };
        Ok(PERSONAL_TARGETS
            .iter()
            .filter(|target| {
                target.skill_roots().any(|root| {
                    let copy = Path::new(root).join(name).join("SKILL.md");
                    manifest.active_deliveries().any(|(path, _)| *path == copy)
                })
            })
            .map(|target| target.tool)
            .collect())
    }

    pub(crate) fn plan_skill_undo_removals(
        &self,
        review: &mut SkillReviewDelivery,
        name: &str,
        folders: &BTreeSet<PathBuf>,
    ) -> Result<()> {
        if folders.is_empty() {
            return Ok(());
        }
        let Some(delivery) = &mut review.delivery else {
            return Ok(());
        };
        let active = delivery
            .manifest
            .active_deliveries()
            .filter_map(|(_, record)| match &record.kind {
                Kind::RegistryDirectory { name: other }
                | Kind::RegistryAssetDirectory { name: other }
                | Kind::RegistrySkill { name: other }
                    if other != name =>
                {
                    Some(other.clone())
                }
                _ => None,
            })
            .collect();
        let removals = registry_removals(
            &delivery.root,
            &delivery.manifest,
            &BTreeMap::new(),
            &active,
            &BTreeSet::new(),
            &mut review.report,
            false,
        )?;
        review.delivery.as_mut().unwrap().plan.removals.extend(
            removals
                .into_iter()
                .filter(|op| folders.iter().any(|folder| op.path.starts_with(folder))),
        );
        Ok(())
    }

    /// Whether the skill of this name came from an author: one the person
    /// installed, or one brought in from a tool that follows a source.
    pub(crate) fn skill_from_an_author(&self, name: &str) -> Result<bool> {
        Ok(
            rulesync_registry::held_names_for_review().is_some_and(|held| held.contains(name))
                || self.load()?.is_some_and(|manifest| {
                    manifest
                        .master
                        .skills
                        .iter()
                        .any(|skill| skill.name == name && skill.upstream.is_some())
                }),
        )
    }

    pub(crate) fn plan_skill_review(
        &self,
        reviewed: &BTreeMap<SavedSkillTool, ApprovedSkills>,
        approved: &BTreeMap<PathBuf, ManagedSkill>,
        explicit_file_modes: &BTreeSet<PathBuf>,
        render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<SkillReviewDelivery> {
        let mut report = report("Checked the approved skill's delivery");
        let Some(mut manifest) = self.load()?.filter(|manifest| manifest.adopted) else {
            report.block(
                Code::AdoptRequired,
                "Run `wenlan rules adopt` before accepting delivery of this skill.",
            );
            return Ok(SkillReviewDelivery {
                delivery: None,
                report,
                tools: BTreeSet::new(),
            });
        };
        ensure!(
            manifest.pending.is_empty() && manifest.extension_paths.is_empty(),
            "Run `{SYNC_COMMAND}` to recover the pending tool setup before reviewing this skill"
        );
        let tools: BTreeSet<_> = PERSONAL_TARGETS
            .iter()
            .filter(|target| {
                manifest.master.enrolls_target(target.id) && reviewed.contains_key(&target.tool)
            })
            .map(|target| target.tool)
            .collect();
        if tools.is_empty() {
            report.block(
                Code::AdoptRequired,
                "Run `wenlan rules adopt` to enroll a destination for this skill.",
            );
        }
        // Only a tool the plan can write to counts as having received the
        // skill: one it puts nothing in is asked again once it can.
        let delivered_to = skill_delivery_targets(&manifest);
        let root = self.home_files()?;
        let tools = PERSONAL_TARGETS
            .iter()
            .filter(|target| {
                tools.contains(&target.tool)
                    && delivered_to.contains(target.id)
                    && root.read(target.folder(), false).ok() != Some(Snapshot::Absent)
            })
            .map(|target| target.tool)
            .collect();
        let inputs = RegistryInputs::Review {
            approved,
            sources: reviewed,
            explicit_file_modes,
        };
        let plan = self.plan_registry(
            &root,
            &mut manifest,
            &BTreeSet::new(),
            &mut report,
            inputs,
            render,
        )?;
        Ok(SkillReviewDelivery {
            delivery: Some(ReviewedRegistryPlan {
                root,
                manifest,
                plan,
            }),
            report,
            tools,
        })
    }

    pub(crate) fn apply_skill_review(
        &self,
        mut review: SkillReviewDelivery,
    ) -> Result<RulesSyncReport> {
        ensure!(
            review.report.blocked.is_empty(),
            "Some tools could not be included in this skill approval. Resolve the blocked paths and review it again."
        );
        if let Some(ReviewedRegistryPlan {
            root,
            mut manifest,
            plan,
        }) = review.delivery
        {
            let mut worktrees = DeliveryWorktrees::new(&self.home)?;
            for op in plan.operations().filter(|op| op.seen != op.desired) {
                if let Some(reason) = worktrees.unreviewed(&op.path, &manifest.worktree_writes)? {
                    bail!("{}: {reason}", op.path.display());
                }
            }
            let changed: BTreeSet<_> = plan
                .operations()
                .filter(|op| op.seen != op.desired)
                .map(|op| op.path.clone())
                .collect();
            let operations: Vec<_> = plan
                .move_out
                .into_iter()
                .chain(plan.writes)
                .chain(plan.removals)
                .collect();
            // Every copy left out by the person: only the receipts change.
            if operations.is_empty() {
                self.save(&manifest)?;
            }
            for (path, status) in
                self.apply_batch(&root, &mut manifest, operations, BatchMode::Review)?
            {
                ensure!(
                    status == ApplyOutcome::Applied,
                    "{} changed during skill delivery. Run `{SYNC_COMMAND}` and review a fresh plan.",
                    path.display()
                );
                if changed.contains(&path) {
                    review.report.written.push(path.display().to_string());
                }
            }
        }
        Ok(review.report)
    }

    fn plan_registry(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        blocked: &BTreeSet<PathBuf>,
        result: &mut RulesSyncReport,
        inputs: RegistryInputs<'_>,
        render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<RegistryPlan> {
        let (installed, reviewed, approved, explicit_file_modes) = match inputs {
            RegistryInputs::Sync(saved) => (
                rulesync_registry::installed_sources()?,
                None,
                &saved.folders,
                None,
            ),
            RegistryInputs::Review {
                sources,
                approved,
                explicit_file_modes,
            } => (
                BTreeMap::new(),
                Some(sources),
                approved,
                Some(explicit_file_modes),
            ),
        };
        let reviewing = reviewed.is_some();
        let scanner = SkillHome::open(&self.home)?;
        // The person's own skill, saved or installed, may be put over the
        // team's copy of that name while that copy is as Wenlan placed it.
        let team_folders = team_skills::unchanged_team_skill_folders(root, manifest);
        let adopted = self.managed_skills(manifest, &team_folders);
        let mut active = installed.keys().cloned().collect::<BTreeSet<_>>();
        if let RegistryInputs::Sync(saved) = inputs {
            active.extend(saved.names.values().flatten().cloned());
        }
        let mut expected = BTreeMap::new();
        let targets = skill_delivery_targets(manifest);
        let previous_skips = if reviewing {
            manifest.registry_skipped.clone()
        } else {
            std::mem::take(&mut manifest.registry_skipped)
        };
        let left_out = if reviewed.is_some_and(|reviewed| reviewed.len() > 1) {
            rulesync_registry::removed_by_hand_folders(&self.data)?
        } else {
            BTreeSet::new()
        };
        let mut worktrees = DeliveryWorktrees::new(&self.home)?;
        let mut writes = Vec::new();
        for id in targets {
            let target = personal_target(&id).context("unknown personal skill target")?;
            let local = reviewed.and_then(|sources| sources.get(&target.tool));
            let sources: BTreeMap<_, _> = match inputs {
                RegistryInputs::Sync(saved) => installed
                    .iter()
                    .filter(|(name, _)| !saved.names[&target.tool].contains(*name))
                    .chain(
                        saved
                            .catch_up
                            .get(&target.tool)
                            .into_iter()
                            .flat_map(|source| {
                                source.files.iter().map(move |skill| (skill, &source.modes))
                            })
                            // Only a plain change to the copy it holds is
                            // written unasked.
                            .filter(|((name, files), modes)| {
                                rulesync_registry::catch_up_is_plain(
                                    &scanner,
                                    target.tool,
                                    name,
                                    files,
                                    modes.get(*name),
                                ) == Some(true)
                            })
                            .map(|(skill, _)| skill),
                    )
                    .collect(),
                RegistryInputs::Review { .. } => {
                    let Some(local) = local else {
                        continue;
                    };
                    local.files.iter().collect()
                }
            };
            if sources.is_empty() {
                continue;
            }
            match root.read(target.folder(), false) {
                Ok(Snapshot::Directory { .. }) => {}
                Ok(Snapshot::Absent) => continue,
                #[cfg(windows)]
                Err(error) if error.kind() == std::io::ErrorKind::Unsupported => {
                    result.block(
                        Code::ReadFailed,
                        format!("{}: {error}", target.folder().display()),
                    );
                    continue;
                }
                _ => {
                    if reviewing {
                        result.block(
                            Code::ToolMissing,
                            format!(
                                "{}: The enrolled tool folder is unavailable.",
                                target.folder().display()
                            ),
                        );
                    }
                    continue;
                }
            }
            let deliveries = match render_personal_skills(
                target,
                sources.iter().map(|(name, files)| (name.as_str(), *files)),
                &render,
            ) {
                Ok(deliveries) => deliveries,
                Err(error) if reviewing => {
                    return Err(error.context(format!("stage skills for {id}")));
                }
                Err(error) => {
                    result.block(
                        Code::SkillUnreadable,
                        format!("{id} installed skills: {error:#}"),
                    );
                    continue;
                }
            };
            for (name, delivery) in sources.keys().copied().zip(deliveries) {
                let emitted = Path::new(target.skills.staged).join(name);
                let default_folder = personal_skill_destination(target.skills, &emitted)?;
                let matches = |path: &PathBuf, skill: &ManagedSkill| {
                    path.file_name() == emitted.file_name() && skill.tool == target.tool
                };
                let selected = approved.iter().find(|(path, skill)| matches(path, skill));
                // The person's own copy gets the text where it stands: a tool that
                // reads two folders (Codex) would keep an old one beside a new.
                let in_place = local.is_some_and(|local| local.files.contains_key(name))
                    || root.read(&default_folder, false)? == Snapshot::Absent;
                let adopted_folder = in_place
                    .then(|| adopted.iter().find(|(path, skill)| matches(path, skill)))
                    .flatten();
                let existing_delivery = target
                    .skill_roots()
                    .map(|root| Path::new(root).join(name))
                    .find(|path| {
                        manifest.delivered.get(path).is_some_and(|delivery| {
                            matches!(delivery.kind, Kind::RegistryDirectory { .. })
                        })
                    });
                let folder = if manifest.delivered.contains_key(&default_folder) {
                    default_folder.as_path()
                } else {
                    selected
                        .or(adopted_folder)
                        .map(|(path, _)| path.as_path())
                        .or(existing_delivery.as_deref())
                        .unwrap_or(&default_folder)
                };
                if path_blocked(blocked, folder) {
                    continue;
                }
                if path_blocked(&manifest.unmanaged_skills, folder) {
                    if reviewing {
                        result.block(
                            Code::SkillUnmanaged,
                            format!("{}: This skill is unmanaged.", folder.display()),
                        );
                    }
                    continue;
                }
                if let Some(reason) = worktrees.unreviewed(folder, &manifest.worktree_writes)? {
                    result.block(
                        Code::GitUnreviewed,
                        format!("{}: {reason}", folder.display()),
                    );
                    manifest
                        .registry_skipped
                        .entry(name.clone())
                        .or_default()
                        .insert(folder.to_owned());
                    continue;
                }
                // A change for every tool: one the person deleted it from stays
                // without it, and Put it back there gives the new text.
                if left_out.contains(folder) && root.read(folder, false)? == Snapshot::Absent {
                    let package = RegistryPackage {
                        folder,
                        name,
                        files: &delivery.files,
                        modes: local.and_then(|local| local.modes.get(name)),
                        snapshot: None,
                        as_approved: false,
                        explicit_file_modes,
                    };
                    let (entries, wanted) =
                        plan_registry_entries(root, manifest, blocked, result, package, true)?;
                    manifest
                        .delivered
                        .retain(|path, _| !path.starts_with(folder) || wanted.contains(path));
                    record_originals(root, manifest, &entries, false)?;
                    for entry in entries {
                        let Some(kind) = entry.kind else { continue };
                        manifest.delivered.insert(
                            entry.path,
                            Delivery {
                                kind,
                                delivered: entry.desired,
                                observed: None,
                                reviewed: false,
                                at: chrono::Utc::now().timestamp(),
                                rule_revision: None,
                            },
                        );
                    }
                    expected.insert(
                        folder.to_owned(),
                        ExpectedRegistrySkill {
                            name: name.clone(),
                            wanted,
                            snapshot: None,
                        },
                    );
                    continue;
                }
                let baseline = adopted.get(folder);
                let approved = approved.get(folder);
                let current = match scanner.checked_package(folder, target.tool, baseline, approved)
                {
                    Ok(current) => current,
                    Err(error) => {
                        let code = if error
                            .downcast_ref::<rulesync_registry::MissingSkillCopy>()
                            .is_some()
                        {
                            Code::SkillEntryMissing
                        } else {
                            Code::ReadFailed
                        };
                        result.block(code, format!("{}: {error:#}", folder.display()));
                        continue;
                    }
                };
                if baseline.is_none()
                    && !approved.is_some_and(|approved| {
                        current.as_ref().is_some_and(|actual| approved == actual)
                    })
                    && root.read(folder, false)? != Snapshot::Absent
                {
                    if reviewing {
                        result.block(Code::SkillDestinationExists, format!("{}: This folder already holds another copy of the skill, changed here. To use your saved skill in this tool, move or rename that folder, then run `wenlan rules review` again.", folder.display()));
                    }
                    manifest
                        .registry_skipped
                        .entry(name.clone())
                        .or_default()
                        .insert(folder.to_owned());
                    continue;
                }
                let catch_up_modes = match inputs {
                    RegistryInputs::Sync(saved) => saved
                        .catch_up
                        .get(&target.tool)
                        .and_then(|source| source.modes.get(name))
                        // Its folders keep their own permissions, as its files do.
                        .map(|modes| SkillModes {
                            files: modes.files.clone(),
                            ..Default::default()
                        }),
                    RegistryInputs::Review { .. } => None,
                };
                let package = RegistryPackage {
                    folder,
                    name,
                    files: &delivery.files,
                    modes: local
                        .and_then(|local| local.modes.get(name))
                        .or(catch_up_modes.as_ref()),
                    snapshot: current.as_ref(),
                    as_approved: !reviewing && approved.is_some() && approved == current.as_ref(),
                    explicit_file_modes,
                };
                let planned =
                    plan_registry_entries(root, manifest, blocked, result, package, reviewing);
                match planned {
                    Ok((entries, wanted)) => {
                        writes.extend(entries);
                        expected.insert(
                            folder.to_owned(),
                            ExpectedRegistrySkill {
                                name: name.clone(),
                                wanted,
                                snapshot: current,
                            },
                        );
                        if reviewing {
                            if let Some(paths) = manifest.registry_skipped.get_mut(name) {
                                paths.remove(folder);
                            }
                        }
                    }
                    Err(error) => {
                        result.block(Code::ReadFailed, format!("{}: {error:#}", folder.display()))
                    }
                }
            }
        }
        let released = rulesync_registry::released_skill_folders(&self.data)?;
        let mut removals = registry_removals(
            root, manifest, &expected, &active, blocked, result, reviewing,
        )?;
        // The folder the person wrote a removed skill in stays as it is.
        for op in &mut removals {
            if op.kind.is_none()
                && op.desired == Snapshot::Absent
                && path_blocked(&released, &op.path)
            {
                op.desired = op.seen.clone();
            }
        }
        if reviewing {
            writes = with_missing_parents(root, writes, None)?;
            check_delivery_paths(
                &self.home,
                writes.iter().chain(&removals).map(|op| op.path.as_path()),
            )?;
            for op in writes
                .iter()
                .chain(&removals)
                .filter(|op| op.seen != op.desired)
            {
                if let Some(reason) = worktrees.unreviewed(&op.path, &manifest.worktree_writes)? {
                    block_path(
                        result,
                        &op.path,
                        Code::GitUnreviewed,
                        format!("{}: {reason}", op.path.display()),
                    );
                }
            }
        }
        manifest
            .registry_skipped
            .retain(|_, paths| !paths.is_empty());
        let moves = plan_case_moves(root, writes.iter().chain(&removals), |path, alias| {
            bail!(
                "{} already refers to {}. Review the existing path before changing its spelling.",
                path.display(),
                alias.display()
            )
        })?;
        let move_out = take_case_sources(&moves, &mut removals);
        Ok(RegistryPlan {
            moves,
            move_out,
            writes,
            removals,
            packages: expected.into_keys().collect(),
            previous_skips,
        })
    }

    fn apply_registry(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        result: &mut RulesSyncReport,
        mut plan: RegistryPlan,
    ) -> Result<()> {
        let written: BTreeSet<_> = plan
            .writes
            .iter()
            .filter(|op| op.seen != op.desired && matches!(op.desired, Snapshot::File { .. }))
            .map(|op| op.path.clone())
            .collect();
        let blocked_before = result.blocked.len();
        let mut failed = BTreeSet::new();
        for (path, status) in self.sync_batch(root, manifest, plan.move_out, result)? {
            if status == ApplyOutcome::Applied {
                result.written.push(path.display().to_string());
            } else {
                block_path(
                    result,
                    &path,
                    Code::ChangedDuringSync,
                    format!("{} changed during sync", path.display()),
                );
            }
        }
        let outcomes = self.sync_batch(root, manifest, plan.writes, result)?;
        if blocked_before != result.blocked.len() {
            failed.extend(plan.packages.iter().cloned());
        }
        for (path, status) in outcomes {
            if status == ApplyOutcome::Applied {
                if written.contains(&path) {
                    result.written.push(path.display().to_string());
                }
            } else {
                failed.extend(
                    path.ancestors()
                        .find(|folder| plan.packages.contains(*folder))
                        .map(Path::to_owned),
                );
                block_path(
                    result,
                    &path,
                    Code::ChangedDuringSync,
                    format!("{} changed during sync", path.display()),
                );
            }
        }
        plan.removals.retain(|op| !path_blocked(&failed, &op.path));
        for (path, status) in self.sync_batch(root, manifest, plan.removals, result)? {
            if status != ApplyOutcome::Applied {
                block_path(
                    result,
                    &path,
                    Code::ChangedSinceDelivery,
                    format!("{} changed since delivery", path.display()),
                );
            }
        }
        if manifest.registry_skipped != plan.previous_skips {
            self.save(manifest)?;
        }
        Ok(())
    }

    fn sync_skills(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        blocked: &BTreeSet<PathBuf>,
        result: &mut RulesSyncReport,
        // The saved skills' deliveries, and the gone copies Use in all
        // tools puts back.
        (saved, put_back): (&SavedSkillDeliveries, &BTreeSet<PathBuf>),
        render: &impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<()> {
        let mut by_target: BTreeMap<String, Vec<SkillPath>> = BTreeMap::new();
        for (path, delivery) in manifest.active_deliveries() {
            if !matches!(delivery.kind, Kind::Skill)
                || path_blocked(blocked, path)
                || path
                    .ancestors()
                    .any(|folder| saved.folders.contains_key(folder))
            {
                continue;
            }
            let Some(spec) = skill_path(&manifest.master.skills, path) else {
                block_path(
                    result,
                    path,
                    Code::SkillMasterMissing,
                    format!("{} is missing from the master", path.display()),
                );
                continue;
            };
            let tool = personal_target(&spec.target)
                .context("unknown personal skill target")?
                .tool;
            if saved.names[&tool].contains(&manifest.master.skills[spec.index].name) {
                continue;
            }
            by_target.entry(spec.target.clone()).or_default().push(spec);
        }
        let mut operations = Vec::new();
        // Read once, at the first gone copy: what `gone_copy` weighs.
        let mut known: Option<Option<GoneKnown>> = None;
        // Copies the person deleted by hand from one tool: left out there.
        let mut removed_by_hand: BTreeSet<PathBuf> = BTreeSet::new();
        for (id, paths) in by_target {
            let target = personal_target(&id).context("unknown personal skill target")?;
            let indices: BTreeSet<_> = paths.iter().map(|path| path.index).collect();
            let skills = indices.iter().map(|&index| {
                let skill = &manifest.master.skills[index];
                (skill.name.as_str(), &skill.files)
            });
            let deliveries = match render_personal_skills(target, skills, render) {
                Ok(deliveries) => deliveries,
                Err(error) => {
                    result.block(Code::RenderUnavailable, format!("{id} skills: {error:#}"));
                    continue;
                }
            };
            let outputs: BTreeMap<_, _> = indices.into_iter().zip(deliveries).collect();
            for spec in paths {
                let delivery = &manifest.delivered[&spec.installed];
                // A tool's copy whose whole folder is gone: see `gone_copy`.
                let folder = spec
                    .installed
                    .ancestors()
                    .nth(spec.relative.components().count())
                    .map(Path::to_owned);
                let gone = match folder.as_deref() {
                    Some(folder)
                        if delivery.observed.is_none()
                            && matches!(
                                fs::symlink_metadata(self.home.join(folder)),
                                Err(error) if error.kind() == std::io::ErrorKind::NotFound
                            ) =>
                    {
                        let known = known.get_or_insert_with(|| self.gone_known()).as_ref();
                        self.gone_copy(
                            manifest,
                            self.held_elsewhere(
                                folder,
                                manifest.master.skills[spec.index]
                                    .locations
                                    .values()
                                    .flatten(),
                            ),
                            (target, folder),
                            known,
                            put_back.contains(folder),
                        )
                    }
                    _ => GoneCopy::NotGone,
                };
                match gone {
                    GoneCopy::LeftOut => {
                        removed_by_hand.extend(folder);
                        continue;
                    }
                    GoneCopy::Skip => continue,
                    GoneCopy::NotGone | GoneCopy::PutBack => {}
                }
                let folder_gone = gone == GoneCopy::PutBack;
                let seen = if folder_gone {
                    &Snapshot::Absent
                } else {
                    delivery.observed.as_ref().unwrap_or(&delivery.delivered)
                };
                let desired = outputs[&spec.index].files.get(&spec.relative).map_or(
                    Snapshot::Absent,
                    |bytes| {
                        let bytes = match seen {
                            Snapshot::File { bytes: current, .. } => {
                                keep_tool_blank_lines(&spec.relative, bytes, current)
                            }
                            _ => bytes.clone(),
                        };
                        with_bytes(seen, bytes)
                    },
                );
                if desired == *seen && delivery.observed.is_none() && !folder_gone {
                    continue;
                }
                operations.push(Pending {
                    path: spec.installed,
                    seen: seen.clone(),
                    desired,
                    kind: Some(Kind::Skill),
                    allow_link: false,
                });
            }
        }
        // A copy the person removed by hand that is in its tool again is no
        // longer left out there.
        let back: BTreeSet<PathBuf> = rulesync_registry::removed_by_hand_folders(&self.data)
            .unwrap_or_default()
            .into_iter()
            // Only a copy holding the skill's main file counts as back (a
            // working link to one does too); an empty folder, a dangling link
            // or a stray file left there does not. Same test as the tile's.
            .filter(|folder| {
                let path = self.home.join(folder);
                path.join("SKILL.md").is_file()
            })
            .collect();
        if !back.is_empty() {
            if let Err(error) = rulesync_registry::forget_removed_by_hand(&self.data, &back) {
                tracing::warn!(
                    "[skills] could not forget a copy removed by hand that is back: {error:#}"
                );
            }
        }
        if !removed_by_hand.is_empty() {
            rulesync_registry::leave_out_removed_copies(&self.data, &removed_by_hand)?;
            for folder in &removed_by_hand {
                tracing::info!(folder = %folder.display(), "[skills] a copy the person removed by hand is left out of its tool");
            }
        }
        for (path, status) in self.sync_batch(root, manifest, operations, result)? {
            if status == ApplyOutcome::Applied {
                result.written.push(path.display().to_string());
            } else {
                block_path(
                    result,
                    &path,
                    Code::ChangedDuringSync,
                    format!("{} changed during sync", path.display()),
                );
            }
        }
        Ok(())
    }

    /// What a sync does with a tool's copy of a held skill whose whole folder
    /// is gone. The one place that decides it, in this order:
    /// - the tool itself is gone (its own folder), or its skills folder is
    ///   (or is a broken link): nothing is recreated, and nothing is marked;
    /// - Use in all tools is putting it back: put back;
    /// - the person left the skill out of that tool: nothing is written;
    /// - Wenlan's own work there did not finish (a write, a share or its
    ///   Undo, or a skill removal or its Undo): put back;
    /// - Wenlan never delivered its main file there: put back;
    /// - the library just went back to a backup that has the copy: put back;
    /// - the person deleted it by hand while other tools still hold it:
    ///   left out of that tool, and its tile says so (the maintainer's
    ///   choice on 2026-12-11: "Leave it out of that tool"); Use in all
    ///   tools puts it back;
    /// - otherwise put back from what Wenlan holds.
    fn gone_copy(
        &self,
        manifest: &Manifest,
        held_elsewhere: bool,
        (target, folder): (&PersonalTarget, &Path),
        known: Option<&GoneKnown>,
        putting_back: bool,
    ) -> GoneCopy {
        if !self.home.join(target.folder()).is_dir()
            || !folder
                .parent()
                .is_some_and(|skills| self.home.join(skills).is_dir())
        {
            return GoneCopy::Skip;
        }
        if putting_back {
            return GoneCopy::PutBack;
        }
        // What Wenlan knows that can't be read keeps every copy where it is.
        let Some(known) = known else {
            return GoneCopy::NotGone;
        };
        if known.left_out.contains(folder) {
            return GoneCopy::Skip;
        }
        let wenlan_working = manifest
            .pending
            .iter()
            .map(|entry| &entry.path)
            .chain(manifest.stages.keys())
            .chain(&manifest.extension_paths)
            .any(|path| path.starts_with(folder))
            || known.unfinished.contains(folder);
        let delivered_here = manifest
            .delivered
            .get(&folder.join("SKILL.md"))
            .is_some_and(|delivery| matches!(delivery.delivered, Snapshot::File { .. }));
        if !wenlan_working && delivered_here && held_elsewhere && !self.goes_back(folder) {
            GoneCopy::LeftOut
        } else {
            GoneCopy::PutBack
        }
    }

    /// Whether a copy gone from this folder goes back since `wenlan backup
    /// restore`: any copy at first, then the ones the mark still names. A mark
    /// that can't be read is read as any copy, so none counts as deleted by
    /// the person.
    fn goes_back(&self, folder: &Path) -> bool {
        match fs::read_to_string(self.data.join(SKILLS_GO_BACK)) {
            Ok(named) => named.is_empty() || named.lines().any(|line| Path::new(line) == folder),
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        }
    }

    /// As Wenlan starts, which is right after a restore and before any sync.
    fn name_skills_that_go_back(&self) -> Result<()> {
        if !self.data.join(SKILLS_GO_BACK).is_file() {
            return Ok(());
        }
        let _lock = self.lock()?;
        self.load()?
            .map_or(Ok(()), |manifest| self.skills_went_back(&manifest))
    }

    /// The mark names only the copies still gone, so one deleted later is the
    /// person's choice.
    fn skills_went_back(&self, manifest: &Manifest) -> Result<()> {
        let mark = self.data.join(SKILLS_GO_BACK);
        if !mark.is_file() {
            return Ok(());
        }
        let Some(known) = self.gone_known() else {
            return Ok(());
        };
        let still_gone: BTreeSet<String> = manifest
            .active_deliveries()
            .filter(|(path, record)| {
                path.ends_with("SKILL.md")
                    && matches!(record.kind, Kind::Skill | Kind::RegistrySkill { .. })
                    && matches!(record.delivered, Snapshot::File { .. })
            })
            .filter_map(|(path, _)| path.parent())
            .filter(|folder| {
                self.goes_back(folder)
                    && !known.left_out.contains(*folder)
                    && !self.home.join(folder).join("SKILL.md").exists()
            })
            .filter_map(|folder| folder.to_str().map(str::to_owned))
            .collect();
        if still_gone.is_empty() {
            fs::remove_file(mark)?;
        } else {
            let named: Vec<_> = still_gone.into_iter().collect();
            // Swapped in whole: a cut-off write would read as "any copy".
            let whole = mark.with_extension("new");
            fs::write(&whole, named.join("\n"))?;
            fs::rename(whole, mark)?;
        }
        Ok(())
    }

    /// What `gone_copy` weighs; `None` when it can't be read.
    fn gone_known(&self) -> Option<GoneKnown> {
        Some(GoneKnown {
            left_out: rulesync_registry::ignored_skill_folders(&self.data).ok()?,
            unfinished: self.unfinished_removal_folders().ok()?,
        })
    }

    /// Whether one of a skill's folders other than this one still holds it.
    fn held_elsewhere<'a>(
        &self,
        folder: &Path,
        mut folders: impl Iterator<Item = &'a PathBuf>,
    ) -> bool {
        folders.any(|other| other != folder && self.home.join(other).join("SKILL.md").is_file())
    }

    /// Copies of a skill saved in Wenlan are written when it is reviewed, not
    /// by a sync. One the person deleted by hand from a tool is left out
    /// there and told like any other (see `gone_copy`), and one gone since
    /// the backup the library just went back to is written again.
    fn settle_gone_saved_copies(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        blocked: &BTreeSet<PathBuf>,
        result: &mut RulesSyncReport,
        saved: &SavedSkillDeliveries,
    ) -> Result<()> {
        let mut back = BTreeSet::new();
        let folders = saved_skill_folders(manifest);
        let mut known = None;
        let mut removed = BTreeSet::new();
        for (folder, name) in &folders {
            let Some(target) = personal_target_holding(folder) else {
                continue;
            };
            let gone = matches!(
                fs::symlink_metadata(self.home.join(folder)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound
            );
            // An installed skill's gone copy is the plan's to judge, except the
            // one a restore puts back.
            let go_back = self.goes_back(folder);
            if !gone
                || !(go_back || saved.names[&target.tool].contains(name))
                || path_blocked(blocked, folder)
            {
                continue;
            }
            // The last copy too: what it says is saved in Wenlan.
            let known = known.get_or_insert_with(|| self.gone_known()).as_ref();
            match self.gone_copy(manifest, true, (target, folder), known, false) {
                GoneCopy::LeftOut => {
                    tracing::info!(folder = %folder.display(), "[skills] a saved skill's copy the person removed by hand is left out of its tool");
                    removed.insert(folder.clone());
                }
                GoneCopy::PutBack if go_back => {
                    back.insert(folder.clone());
                }
                _ => {}
            }
        }
        if !removed.is_empty() {
            rulesync_registry::leave_out_removed_copies(&self.data, &removed)?;
        }
        if !back.is_empty() {
            self.put_back_saved_copies(root, manifest, result, saved, &back)?;
        }
        Ok(())
    }

    /// Use in all tools on a skill the person removed by hand from some
    /// tools: those folders are the skill's again and are written back now
    /// from what Wenlan holds, or just the ones in `only`. True when any was.
    fn put_back_removed_copies(
        &self,
        name: &str,
        only: Option<&BTreeSet<PathBuf>>,
        render: &impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<bool> {
        let _lock = self.lock()?;
        let Some(mut manifest) = self.load()? else {
            return Ok(false);
        };
        let removed = rulesync_registry::removed_by_hand_folders(&self.data)?;
        let folders: BTreeSet<PathBuf> = manifest
            .master
            .skills
            .iter()
            .filter(|skill| skill.name == name && !share::is_old_wenlan_copy(skill))
            .flat_map(|skill| skill.locations.values().flatten().cloned())
            .chain(
                saved_skill_folders(&manifest)
                    .into_iter()
                    .filter(|(_, saved)| saved == name)
                    .map(|(folder, _)| folder),
            )
            .filter(|folder| removed.contains(folder))
            .filter(|folder| only.is_none_or(|only| only.contains(folder)))
            .collect();
        if folders.is_empty() {
            return Ok(false);
        }
        let root = self.home_files()?;
        let list: Vec<PathBuf> = folders.iter().cloned().collect();
        rulesync_registry::take_back_kept_copies(&self.data, &list)?;
        let saved = rulesync_registry::saved_skill_deliveries(&self.data)?;
        let mut result = report("Put back the skill");
        self.sync_skills(
            &root,
            &mut manifest,
            &BTreeSet::new(),
            &mut result,
            (&saved, &folders),
            render,
        )?;
        self.put_back_saved_copies(&root, &mut manifest, &mut result, &saved, &folders)?;
        ensure!(result.blocked.is_empty(), "{}", result.blocked.join(" "));
        Ok(true)
    }

    /// A saved skill's copies go back as Wenlan last wrote them.
    fn put_back_saved_copies(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        result: &mut RulesSyncReport,
        saved: &SavedSkillDeliveries,
        folders: &BTreeSet<PathBuf>,
    ) -> Result<()> {
        let of_saved = saved_skill_folders(manifest);
        let operations: Vec<_> = manifest
            .active_deliveries()
            .filter(|(path, _)| {
                path.ancestors().any(|folder| {
                    folders.contains(folder)
                        && (saved.folders.contains_key(folder) || of_saved.contains_key(folder))
                })
            })
            .map(|(path, record)| Pending {
                path: path.clone(),
                seen: Snapshot::Absent,
                desired: record.delivered.clone(),
                kind: Some(record.kind.clone()),
                allow_link: false,
            })
            .collect();
        for (path, status) in self.sync_batch(root, manifest, operations, result)? {
            if status != ApplyOutcome::Applied {
                block_path(
                    result,
                    &path,
                    Code::ChangedDuringSync,
                    format!("{} changed during sync", path.display()),
                );
            }
        }
        Ok(())
    }

    fn managed_skills(
        &self,
        manifest: &Manifest,
        team_folders: &BTreeSet<PathBuf>,
    ) -> BTreeMap<PathBuf, ManagedSkill> {
        let mut packages = BTreeMap::new();
        for adopted in &manifest.master.skills {
            for (target, folders) in &adopted.locations {
                if let Some(spec) = personal_target(target) {
                    packages.extend(folders.iter().map(|folder| {
                        (
                            folder.clone(),
                            ManagedSkill {
                                tool: spec.tool,
                                files: BTreeMap::new(),
                                directories: BTreeMap::new(),
                            },
                        )
                    }));
                }
            }
        }
        for (path, record) in manifest.active_deliveries() {
            if matches!(record.kind, Kind::RegistryDirectory { .. }) || team_folders.contains(path)
            {
                if let Some(target) = PERSONAL_TARGETS
                    .iter()
                    .find(|target| target.skill_roots().any(|root| path.starts_with(root)))
                {
                    packages.entry(path.clone()).or_insert(ManagedSkill {
                        tool: target.tool,
                        files: BTreeMap::new(),
                        directories: BTreeMap::new(),
                    });
                }
            }
        }
        for (folder, skill) in &mut packages {
            for (path, record) in manifest.active_deliveries() {
                if let Ok(relative) = path.strip_prefix(folder) {
                    let snapshot = record.observed.as_ref().unwrap_or(&record.delivered);
                    if let Snapshot::Directory { mode } = snapshot {
                        skill.directories.insert(relative.to_owned(), *mode);
                    }
                    if (matches!(record.kind, Kind::Skill | Kind::RegistrySkill { .. })
                        || (team_folders.contains(folder)
                            && matches!(record.kind, Kind::TeamSkill { .. })))
                        && matches!(snapshot, Snapshot::File { .. })
                    {
                        skill.files.insert(relative.to_owned(), snapshot.clone());
                    }
                }
            }
        }
        packages
    }

    fn review(
        &self,
        request: &PullbackDecision,
        generated: &crate::skill_grow::ToolFileLines,
    ) -> Result<RulesSyncReport> {
        self.review_using(request, |root, manifest| {
            self.sync_member(root, manifest, generated, SyncCaller::Background)
        })
    }

    fn hook_review(&self, id: &str) -> Result<bool> {
        if !personal_settings::is_proposal(id) {
            return Ok(false);
        }
        let root = self.home_files()?;
        let Some(manifest) = self.load_if_present()? else {
            return Ok(false);
        };
        self.is_hook_proposal(&root, &manifest, id)
    }

    fn preview_review(&self, request: &PullbackDecision) -> Result<PullbackPreview> {
        let root = self.home_files()?;
        let manifest = self
            .load_if_present()?
            .context("run wenlan rules adopt first")?;
        if personal_settings::is_proposal(&request.id) {
            // Dismiss is a hidden alias of revert on a settings card.
            let action = match request.action {
                PullbackAction::Dismiss => PullbackAction::Revert,
                action => action,
            };
            let view = personal_settings::View::read(&self.home, &root, &manifest)?;
            let card = self
                .personal_setting_proposals(&view, &manifest)?
                .into_iter()
                .find(|card| card.id == request.id)
                .with_context(|| {
                    format!("the proposal is no longer current. Run `{SYNC_COMMAND}`")
                })?;
            return Ok(PullbackPreview {
                diff: card.diff,
                plan: card.reason,
                plan_codes: vec![rule_review_code(action).into()],
                diff_codes: card.diff_codes,
            });
        }
        let on_card = scope_reviews_on_card(&manifest, &request.id)?;
        if let Some(scope) = on_card.first() {
            let action = rule_answer(PullbackKind::Scope, request.action)?;
            for scope in &on_card {
                ensure!(
                    !snapshot_has_credentials(&root.read(&scope.path, false)?),
                    CREDENTIAL_FILE_REASON
                );
            }
            let diff = if action == PullbackAction::Revert {
                // Putting the shared rules back drops the tool's whole
                // version, earlier edits included, so show all of it.
                let Some(Kind::Rule { base, .. }) = manifest
                    .delivered
                    .get(&scope.path)
                    .map(|delivery| &delivery.kind)
                else {
                    bail!("the proposal no longer belongs to a managed rule");
                };
                describe_change(
                    &scope.path.display().to_string(),
                    &scope.after,
                    &rulesync_layers::only_personal(base)?,
                )
                .2
            } else {
                scope.card.diff.clone()
            };
            return Ok(PullbackPreview {
                diff,
                plan: scope.card.reason.clone(),
                plan_codes: vec![rule_review_code(action).into()],
                diff_codes: scope.card.diff_codes.clone(),
            });
        }
        let Pullback { drafts, cards, .. } = inspect(&self.home, &self.data, &root, &manifest)?;
        let card = cards
            .iter()
            .find(|card| card.wire.id == request.id)
            .with_context(|| format!("the proposal is no longer current. Run `{SYNC_COMMAND}`"))?;
        let action = rule_answer(card.wire.kind, request.action)?;
        removed_file_answer(card, action)?;
        let path = card.review_path(request)?;
        let (diff, plan, plan_codes, diff_codes) = if !card.share_plans.is_empty() {
            let worktrees = DeliveryWorktrees::new(&self.home)?;
            card.describe_personal_review(&drafts, path, action, &worktrees)?
        } else {
            let mut plan = card.wire.reason.clone();
            let mut plan_codes = vec![rule_review_code(action).into()];
            let moves = action == PullbackAction::ToolOnly
                && drafts
                    .iter()
                    .filter(|draft| card.paths.contains(&draft.path))
                    .filter(|draft| card.same_edit || path == Some(draft.path.as_path()))
                    .any(|draft| tool_only_moves_lines(&manifest, draft, &self.home));
            if moves {
                plan.push_str(TOOL_ONLY_MOVES_LINES);
                plan_codes.push(Code::ToolOnlyMovesLines.into());
            }
            (
                card.wire.diff.clone(),
                plan,
                plan_codes,
                card.wire.diff_codes.clone(),
            )
        };
        Ok(PullbackPreview {
            diff,
            plan,
            plan_codes,
            diff_codes,
        })
    }

    fn review_using(
        &self,
        request: &PullbackDecision,
        sync: impl FnOnce(&FileRoot, &mut Manifest) -> Result<RulesSyncReport>,
    ) -> Result<RulesSyncReport> {
        self.review_as(
            request,
            personal_rules::MasterChangeOrigin::Person,
            None,
            sync,
        )
    }

    /// The answer to one card. `origin` says who the rule history names for
    /// a change to the shared rules: the person who answered, or the tool
    /// whose added line Wenlan shared without a question.
    fn review_as(
        &self,
        request: &PullbackDecision,
        origin: personal_rules::MasterChangeOrigin<'_>,
        shown: Option<(&wenlan_types::rulesync::AiToolRuleReview, &str)>,
        sync: impl FnOnce(&FileRoot, &mut Manifest) -> Result<RulesSyncReport>,
    ) -> Result<RulesSyncReport> {
        let _lock = self.lock()?;
        let root = self.home_files()?;
        let mut manifest = self.load()?.context("run wenlan rules adopt first")?;
        if let Some((card, token)) = shown {
            ensure!(review_ai_tool::token(&root, &manifest, card)? == token, "The change waiting is not the one that was shown. Ask again to see the current one.");
        }
        rulesync_registry::check_skill_format(&self.data)?;
        let on_card = scope_reviews_on_card(&manifest, &request.id)?;
        let action = if !on_card.is_empty() {
            rule_answer(PullbackKind::Scope, request.action)?
        } else {
            request.action
        };
        if matches!(action, PullbackAction::Dismiss | PullbackAction::Revert) {
            self.preview_review(request)?;
        }
        self.recover(&root, &mut manifest)?;
        if let Some(blocked) = self.review_personal_settings(&root, &mut manifest, request)? {
            let mut result = sync(&root, &mut manifest)?;
            result.extend_blocks(Code::ReviewNeeded, blocked);
            return Ok(result);
        }
        let before_review = manifest.clone();
        if !on_card.is_empty() {
            // Read before the first tool's edit changes the shared rules.
            let authored = on_card
                .iter()
                .map(|scope| scope_authored(&root, &manifest, scope, action))
                .collect::<Result<Vec<_>>>()?;
            for (index, (scope, authored)) in on_card.iter().zip(authored).enumerate() {
                answer_scope_review(&root, &mut manifest, scope, action, index == 0)?;
                if let Some(authored) = authored {
                    manifest.authored_rules.insert(scope.path.clone(), authored);
                }
            }
            if action == PullbackAction::AllTools {
                settle_shared_scope_reviews(&root, &mut manifest);
            }
            manifest.master = materialize_confirmed_tool_overrides(&manifest, &self.home);
            release_kept_versions(&mut manifest);
            personal_rules::checkpoint_master_change_with_origin(
                self,
                &mut manifest,
                before_review,
                origin,
            )?;
            return sync(&root, &mut manifest);
        }
        let Pullback { drafts, cards, .. } = inspect(&self.home, &self.data, &root, &manifest)?;
        let card = cards
            .iter()
            .find(|card| card.wire.id == request.id)
            .with_context(|| format!("the proposal is no longer current. Run `{SYNC_COMMAND}`"))?;
        let action = rule_answer(card.wire.kind, action)?;
        removed_file_answer(card, action)?;
        if let Some(path) = card.paths.iter().find(|path| {
            matches!(
                manifest.delivered.get(*path).map(|delivery| &delivery.kind),
                Some(Kind::ReadWhenNeeded { .. })
            )
        }) {
            let path = path.clone();
            self.review_read_when_needed(&root, &mut manifest, before_review, &path, action)?;
            return sync(&root, &mut manifest);
        }
        let path = card.review_path(request)?;
        let reviewed = || {
            drafts
                .iter()
                .filter(|draft| card.paths.contains(&draft.path))
        };
        if !card.share_plans.is_empty() {
            return self.review_personal_file(
                &root,
                &mut manifest,
                card,
                reviewed(),
                path,
                &action,
            );
        }
        let all_tools = action == PullbackAction::AllTools;
        if all_tools {
            for draft in reviewed() {
                let kind = manifest.delivered.get(&draft.path).map(|it| &it.kind);
                ensure!(
                    read_rule(&root, &draft.path, kind)? == draft.current,
                    "the tool edited {} again. Run {SYNC_COMMAND}",
                    draft.path.display()
                );
            }
        }
        for draft in reviewed() {
            let selected = path == Some(draft.path.as_path());
            match action {
                PullbackAction::ToolOnly => {
                    if selected || card.same_edit {
                        accept_tool_edit(&mut manifest, draft)?;
                    }
                    continue;
                }
                PullbackAction::AllTools if selected => {
                    let delivery = &manifest.delivered[&draft.path];
                    ensure!(
                        !rule_line_layers::mixed_edit(delivery, &draft.current),
                        "This save changes a shared rule and {}'s own lines, so using it in all tools would share its own lines. Keep its own version, or put the shared rules back.",
                        tool_for_path(&draft.path).map_or("the tool", |target| target.tool.display_name())
                    );
                    match &delivery.kind {
                        Kind::Rule { target, .. } => {
                            // Every tool that made this edit wrote it in its
                            // own file: read before the shared rules change.
                            let authored = reviewed()
                                .filter(|one| one.path == draft.path || card.same_edit)
                                .map(|one| {
                                    let (before, after) = rule_edit_texts(&manifest, one)?;
                                    let authored = restore_rules::AuthoredRules::for_review(
                                        &manifest,
                                        &one.path,
                                        &one.current,
                                        &before,
                                        &after,
                                    )?;
                                    Ok((one.path.clone(), authored))
                                })
                                .collect::<Result<Vec<_>>>()?;
                            let (before, after) = rule_edit_texts(&manifest, draft)?;
                            let new =
                                rule_line_share::without_shared_already(&manifest, &before, &after);
                            promote_keeping_rules(&mut manifest.master, target, &before, &new)?;
                            for (path, authored) in authored {
                                if let Some(authored) = authored {
                                    manifest.authored_rules.insert(path, authored);
                                }
                            }
                        }
                        _ => bail!("the proposal no longer belongs to a managed file"),
                    }
                }
                PullbackAction::AllTools | PullbackAction::Revert | PullbackAction::Dismiss => {}
            }
            // Use the exact reviewed version as the expected input for each
            // delivery, including the alternatives the person did not choose.
            let delivery = manifest
                .delivered
                .get_mut(&draft.path)
                .context("file is no longer managed")?;
            delivery.observe(draft.current.clone());
            delivery.reviewed |= all_tools;
        }
        if all_tools {
            settle_shared_scope_reviews(&root, &mut manifest);
        }
        // A scope card never outlives what it shows. Keeping the newer edit
        // in the tool makes its version hold both edits, so the older card
        // would put the shared rules back over a line it never showed.
        // Another answer leaves that tool's own version as the card shows it.
        if action == PullbackAction::ToolOnly {
            let answered = &card.paths;
            manifest
                .scope_reviews
                .retain(|_, review| !answered.contains(&review.path));
            manifest
                .scope_review_heads
                .retain(|path, _| !answered.contains(path));
        }
        manifest.master = materialize_confirmed_tool_overrides(&manifest, &self.home);
        release_kept_versions(&mut manifest);
        personal_rules::checkpoint_master_change_with_origin(
            self,
            &mut manifest,
            before_review,
            origin,
        )?;
        sync(&root, &mut manifest)
    }

    fn render_rule(
        &self,
        session: &RenderSession<'_>,
        target: &str,
        source: &str,
    ) -> Result<SkillFiles> {
        let rules = personal_target(target)
            .context("unknown personal rule target")?
            .rules;
        let rendered = self.render_tree(session, &[rules.renderer], &["rules"], |input| {
            write_root_rule(input, source)
        })?;
        personal_rule_destination(rules, rendered)
    }

    pub(crate) fn render_skills(
        &self,
        session: &RenderSession<'_>,
        renderer: &str,
        skills: &SkillPackages,
    ) -> Result<SkillFiles> {
        self.render_skills_for(session, &[renderer], skills)
    }

    /// One renderer run for several tools: each tool's files are the same as
    /// from a run of its own, in that tool's own folder of the output.
    pub(crate) fn render_skills_for(
        &self,
        session: &RenderSession<'_>,
        renderers: &[&str],
        skills: &SkillPackages,
    ) -> Result<SkillFiles> {
        self.render_tree(session, renderers, &["skills"], |input| {
            for (name, files) in skills {
                write_skill_files(input, name, files)?;
            }
            Ok(())
        })
    }

    fn render_member_rule(
        &self,
        session: &RenderSession<'_>,
        target: &str,
        source: &str,
    ) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
        self.render_rule(session, target, source)
    }

    fn render_tree(
        &self,
        session: &RenderSession<'_>,
        targets: &[&str],
        features: &[&str],
        stage_input: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
        // Preview may run before the rulesync data directory has been created.
        let parent = self.data.parent().context("rulesync has no data parent")?;
        let stage = rulesync_renderer::new_stage(parent)?;
        let input = stage.path().join("master");
        let output = stage.path().join("output");
        fs::create_dir(&input)?;
        fs::create_dir(&output)?;
        stage_input(&input)?;
        session.render(
            stage.path(),
            &[input],
            &output,
            true,
            &targets
                .iter()
                .map(|target| (*target).into())
                .collect::<Vec<_>>(),
            features,
        )?;
        let mut rendered = BTreeMap::new();
        read_stage(&output, &output, &mut rendered)?;
        Ok(rendered)
    }
}

struct SkillPath {
    index: usize,
    target: String,
    installed: PathBuf,
    relative: PathBuf,
}

struct RegistryPackage<'a> {
    folder: &'a Path,
    name: &'a str,
    files: &'a SkillFiles,
    modes: Option<&'a SkillModes>,
    snapshot: Option<&'a ManagedSkill>,
    /// The copy is byte for byte one the person approved or was given back.
    as_approved: bool,
    explicit_file_modes: Option<&'a BTreeSet<PathBuf>>,
}

fn skill_case_alias(root: &FileRoot, path: &Path) -> std::io::Result<Option<PathBuf>> {
    let scope = PERSONAL_TARGETS
        .iter()
        .flat_map(|tool| tool.skill_roots().map(Path::new))
        .find(|scope| path != *scope && path.starts_with(scope));
    match scope {
        Some(scope) => root.case_spelling(path, scope),
        None => Ok(None),
    }
}

fn read_planned_path(
    root: &FileRoot,
    path: &Path,
    allow_link: bool,
    expects_absence: bool,
) -> std::io::Result<Snapshot> {
    let actual = root.read(path, allow_link)?;
    if expects_absence && actual != Snapshot::Absent && skill_case_alias(root, path)?.is_some() {
        Ok(Snapshot::Absent)
    } else {
        Ok(actual)
    }
}

fn package_entry(
    root: &FileRoot,
    folder: &Path,
    path: &Path,
    package: Option<&ManagedSkill>,
) -> Result<Snapshot> {
    let Some(package) = package else {
        return Ok(root.read(path, false)?);
    };
    let relative = path.strip_prefix(folder)?;
    let expected = package
        .files
        .get(relative)
        .cloned()
        .or_else(|| {
            package
                .directories
                .get(relative)
                .copied()
                .map(Snapshot::directory_with_permissions)
        })
        .unwrap_or(Snapshot::Absent);
    let actual = read_planned_path(root, path, false, expected == Snapshot::Absent)?;
    ensure!(
        actual == expected,
        "{} changed during planning",
        path.display()
    );
    Ok(actual)
}

/// Match each new spelling against the entry the destination filesystem
/// opens. Move only entries that are already part of the reviewed plan.
fn plan_case_moves<'a>(
    root: &FileRoot,
    operations: impl Iterator<Item = &'a Pending> + Clone,
    mut conflict: impl FnMut(&Path, &Path) -> Result<()>,
) -> Result<BTreeMap<PathBuf, PathBuf>> {
    let mut removals = operations
        .clone()
        .filter(|op| op.seen != Snapshot::Absent && op.desired == Snapshot::Absent)
        .map(|op| op.path.as_path())
        .collect::<BTreeSet<_>>();
    let mut moves = BTreeMap::new();
    for op in operations.filter(|op| op.seen == Snapshot::Absent && op.desired != Snapshot::Absent)
    {
        if let Some(alias) = skill_case_alias(root, &op.path)? {
            if removals.remove(alias.as_path()) {
                moves.insert(op.path.clone(), alias);
            } else {
                conflict(&op.path, &alias)?;
            }
        }
    }
    Ok(moves)
}

fn take_case_sources(
    moves: &BTreeMap<PathBuf, PathBuf>,
    operations: &mut Vec<Pending>,
) -> Vec<Pending> {
    if moves.is_empty() {
        return Vec::new();
    }
    let sources = moves
        .values()
        .map(PathBuf::as_path)
        .collect::<BTreeSet<_>>();
    let (early, rest) = std::mem::take(operations).into_iter().partition(|op| {
        op.seen != Snapshot::Absent
            && op.desired == Snapshot::Absent
            && op.path.ancestors().any(|path| sources.contains(path))
    });
    *operations = rest;
    early
}

/// The folders Wenlan wrote a saved or installed skill in, with its name.
fn saved_skill_folders(manifest: &Manifest) -> BTreeMap<PathBuf, String> {
    manifest
        .active_deliveries()
        .filter_map(|(path, record)| match &record.kind {
            Kind::RegistryDirectory { name } => Some((path.clone(), name.clone())),
            _ => None,
        })
        .collect()
}

/// The tool whose skills folder holds this skill folder.
fn personal_target_holding(folder: &Path) -> Option<&'static PersonalTarget> {
    let parent = folder.parent()?;
    PERSONAL_TARGETS
        .iter()
        .find(|target| target.skill_roots().any(|root| parent == Path::new(root)))
}

fn plan_registry_entries(
    root: &FileRoot,
    manifest: &Manifest,
    blocked: &BTreeSet<PathBuf>,
    result: &mut RulesSyncReport,
    package: RegistryPackage<'_>,
    reviewing: bool,
) -> Result<(Vec<Pending>, BTreeSet<PathBuf>)> {
    let RegistryPackage {
        folder,
        name,
        files,
        modes,
        snapshot,
        as_approved,
        explicit_file_modes,
    } = package;
    let mut directories = BTreeMap::from([(folder.to_owned(), None)]);
    if let Some(modes) = modes {
        directories.extend(
            modes
                .directories
                .iter()
                .map(|(path, mode)| (folder.join(path), Some(*mode))),
        );
    }
    for relative in files.keys() {
        let path = folder.join(relative);
        for parent in path
            .ancestors()
            .skip(1)
            .take_while(|parent| *parent != folder)
        {
            directories.entry(parent.to_owned()).or_insert(None);
        }
    }
    let mut wanted = BTreeSet::new();
    let mut operations = Vec::new();
    let mut entry = |path: PathBuf, seen: Snapshot, desired: Snapshot, kind: Kind| {
        wanted.insert(path.clone());
        // Even a no-op must settle an accepted local deletion, re-addition,
        // rename destination or metadata edit when its receipt differs.
        let up_to_date = manifest.delivered.get(&path).is_some_and(|record| {
            record.observed.is_none()
                && record.delivered == desired
                && match (&record.kind, &kind) {
                    (Kind::RegistryDirectory { name: old }, Kind::RegistryDirectory { name })
                    | (
                        Kind::RegistryAssetDirectory { name: old },
                        Kind::RegistryAssetDirectory { name },
                    )
                    | (Kind::RegistrySkill { name: old }, Kind::RegistrySkill { name }) => {
                        old == name
                    }
                    _ => false,
                }
        });
        if reviewing || seen != desired || !up_to_date {
            operations.push(Pending {
                path,
                seen,
                desired,
                kind: Some(kind),
                allow_link: false,
            });
        }
    };
    for (path, mode) in directories {
        ensure!(
            !path_blocked(blocked, &path),
            "{} is blocked",
            path.display()
        );
        let seen = package_entry(root, folder, &path, snapshot)?;
        if let (Snapshot::Directory { mode: current }, Some(mode)) = (&seen, mode) {
            if !reviewing && *current != mode {
                block_path(
                    result,
                    &path,
                    Code::DestinationPermissions,
                    format!(
                        "{}: Destination permissions are {current}, but the approved copy uses {mode}. The existing directory was kept.",
                        path.display()
                    ),
                );
            }
        }
        let desired = match &seen {
            Snapshot::Directory { .. } if !reviewing || mode.is_none() => seen.clone(),
            Snapshot::Directory { .. } | Snapshot::Absent => {
                ensure!(
                    mode.is_none_or(FileMode::permits_child_writes)
                        || seen.is_directory()
                            && mode.map(Snapshot::directory_with_permissions) == Some(seen.clone()),
                    "{}: The source permissions would prevent managing the copied files.",
                    path.display()
                );
                mode.map_or_else(
                    Snapshot::private_directory,
                    Snapshot::directory_with_permissions,
                )
            }
            _ => bail!("{} is not a safe directory", path.display()),
        };
        let kind = if path == folder {
            Kind::RegistryDirectory { name: name.into() }
        } else {
            Kind::RegistryAssetDirectory { name: name.into() }
        };
        entry(path, seen, desired, kind);
    }
    for (relative, bytes) in files {
        let path = folder.join(relative);
        ensure!(
            !path_blocked(blocked, &path),
            "{} is blocked",
            path.display()
        );
        let seen = package_entry(root, folder, &path, snapshot)?;
        ensure!(
            matches!(seen, Snapshot::File { .. } | Snapshot::Absent),
            "{} is not a safe file",
            path.display()
        );
        let source_mode = modes.and_then(|modes| modes.files.get(relative)).copied();
        let peer_mode = match &seen {
            Snapshot::File { mode, .. } => Some(*mode),
            // A case-only rename may have an absent plan entry even though it
            // replaces a file at the alternate spelling.
            Snapshot::Absent if reviewing && skill_case_alias(root, &path)?.is_some() => {
                match root.read(&path, false)? {
                    Snapshot::File { mode, .. } => Some(mode),
                    _ => None,
                }
            }
            _ => None,
        };
        let mode = if explicit_file_modes.is_some_and(|paths| paths.contains(relative)) {
            source_mode.or(peer_mode)
        } else {
            peer_mode.or(source_mode)
        };
        let bytes = match &seen {
            Snapshot::File { bytes: current, .. } => {
                if as_approved && only_the_header_is_laid_out_apart(relative, bytes, current) {
                    current.clone()
                } else {
                    keep_tool_blank_lines(relative, bytes, current)
                }
            }
            _ => bytes.clone(),
        };
        let desired = match mode {
            Some(mode) => Snapshot::file_with_permissions(bytes, mode),
            None => Snapshot::file(bytes),
        };
        entry(
            path,
            seen,
            desired,
            Kind::RegistrySkill { name: name.into() },
        );
    }
    Ok((operations, wanted))
}

fn registry_removals(
    root: &FileRoot,
    manifest: &Manifest,
    expected: &BTreeMap<PathBuf, ExpectedRegistrySkill>,
    active: &BTreeSet<String>,
    blocked: &BTreeSet<PathBuf>,
    result: &mut RulesSyncReport,
    reviewing: bool,
) -> Result<Vec<Pending>> {
    let mut deliveries: Vec<_> = manifest.active_deliveries().collect();
    deliveries.sort_by_key(|(path, _)| std::cmp::Reverse(path.components().count()));
    let mut removals = BTreeSet::new();
    let mut operations = Vec::new();
    for (path, record) in deliveries {
        if path_blocked(blocked, path) {
            continue;
        }
        let stale = path
            .ancestors()
            .find_map(|folder| expected.get_key_value(folder))
            .filter(|(_, expected)| !expected.wanted.contains(path));
        let registry_name = match &record.kind {
            Kind::RegistryDirectory { name }
            | Kind::RegistryAssetDirectory { name }
            | Kind::RegistrySkill { name } => Some(name),
            _ => None,
        };
        let uninstall = !reviewing && registry_name.is_some_and(|name| !active.contains(name));
        let (seen, desired, kind) = if uninstall {
            let desired = manifest
                .backup
                .get(path)
                .cloned()
                .context("the backup is incomplete")?;
            let seen =
                match read_planned_path(root, path, true, record.delivered == Snapshot::Absent) {
                    Ok(seen) => seen,
                    Err(error) => {
                        block_path(
                            result,
                            path,
                            Code::ReadFailed,
                            format!("{}: {error}", path.display()),
                        );
                        continue;
                    }
                };
            // A copy the person deleted themselves is already gone.
            let already_gone = seen == Snapshot::Absent && desired == Snapshot::Absent;
            if record.delivered != seen && !already_gone {
                block_path(
                    result,
                    path,
                    Code::ChangedSinceDelivery,
                    format!("{} changed since delivery", path.display()),
                );
                continue;
            }
            #[cfg(windows)]
            if let Err(reason) = check_windows_restore(manifest, path, &seen, &desired) {
                block_path(
                    result,
                    path,
                    Code::RestoreBlocked,
                    format!("{}: {reason}", path.display()),
                );
                continue;
            }
            (seen, desired, None)
        } else if let Some((folder, package)) = stale {
            let kind = match &record.kind {
                Kind::Directory | Kind::RegistryAssetDirectory { .. } => {
                    Kind::RegistryAssetDirectory {
                        name: package.name.clone(),
                    }
                }
                Kind::Skill | Kind::RegistrySkill { .. } => Kind::RegistrySkill {
                    name: package.name.clone(),
                },
                Kind::TeamSkill { .. } if record.delivered.is_directory() => {
                    Kind::RegistryAssetDirectory {
                        name: package.name.clone(),
                    }
                }
                Kind::TeamSkill { .. } => Kind::RegistrySkill {
                    name: package.name.clone(),
                },
                _ => continue,
            };
            let seen = match package_entry(root, folder, path, package.snapshot.as_ref()) {
                Ok(seen) => seen,
                Err(error) => {
                    block_path(
                        result,
                        path,
                        Code::ReadFailed,
                        format!("{}: {error:#}", path.display()),
                    );
                    continue;
                }
            };
            if record.delivered == Snapshot::Absent && seen == Snapshot::Absent {
                continue;
            }
            (seen, Snapshot::Absent, Some(kind))
        } else {
            continue;
        };
        // Leave a directory containing anything outside the planned removals.
        if seen.is_directory()
            && !desired.is_directory()
            && !root.children(path)?.is_subset(&removals)
        {
            continue;
        }
        if desired == Snapshot::Absent {
            removals.insert(path.clone());
        }
        operations.push(Pending {
            path: path.clone(),
            allow_link: uninstall && matches!(desired, Snapshot::Symlink { .. }),
            seen,
            desired,
            kind,
        });
    }
    Ok(operations)
}

/// The tools whose own skill folders hold each skill, by skill name. A folder
/// several tools read counts for the tool it belongs to.
fn skills_found_in(skills: &[AdoptedSkill]) -> BTreeMap<String, BTreeSet<String>> {
    let mut found = BTreeMap::<String, BTreeSet<String>>::new();
    for skill in skills {
        let folders = skill
            .locations
            .values()
            .flatten()
            .filter_map(|at| at.parent());
        for folder in folders {
            let owner = PERSONAL_TARGETS
                .iter()
                .find(|target| target.skill_roots().any(|root| Path::new(root) == folder));
            if let Some(owner) = owner {
                found
                    .entry(skill.name.clone())
                    .or_default()
                    .insert(owner.id.to_owned());
            }
        }
    }
    found
}

fn extend_personal_master(master: &mut PersonalMaster, added: PersonalMaster) {
    // Additional-tool discovery starts with the saved shared rules. Bring in
    // may append portable lines from that tool, so carry the extended prefix
    // into the existing master instead of dropping those new lines.
    if added.shared.contains(&master.shared) {
        master.shared = added.shared.clone();
    } else if !added.shared.is_empty() {
        master.shared = wenlan_core::rulesync_personal::join_text(&master.shared, &added.shared);
    }
    for tool in added.overlays.keys() {
        master.unenrolled_overlays.remove(tool);
        master.kept_own_rule_files.remove(tool);
    }
    master.overlays.extend(added.overlays);
    if added.claude_imported_rules.is_some() {
        master.claude_imported_rules = added.claude_imported_rules;
    }
    master.codex_sync_replaced |= added.codex_sync_replaced;
    for skill in added.skills {
        let shared = master.skills.iter_mut().find(|current| {
            current.shared
                && skill.shared
                && current.name == skill.name
                && current.files == skill.files
                && current.upstream == skill.upstream
        });
        if let Some(shared) = shared {
            shared.targets.extend(skill.targets);
            shared.locations.extend(skill.locations);
        } else {
            master.skills.push(skill);
        }
    }
}

fn personal_rule_destination(
    rules: GlobalOutput,
    mut rendered: BTreeMap<PathBuf, Vec<u8>>,
) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut bytes = rendered
        .remove(Path::new(rules.staged))
        .with_context(|| format!("rulesync did not render {}", rules.staged))?;
    if rules.destination == ".cursor/rules/wenlan.mdc" {
        let mut mdc = Vec::with_capacity(CURSOR_RULE_HEADER.len() + bytes.len());
        mdc.extend_from_slice(CURSOR_RULE_HEADER.as_bytes());
        mdc.append(&mut bytes);
        bytes = mdc;
    }
    Ok(BTreeMap::from([(rules.destination.into(), bytes)]))
}

fn personal_skill_destination(skills: GlobalOutput, emitted: &Path) -> Result<PathBuf> {
    ensure!(
        emitted.parent() == Some(Path::new(skills.staged)),
        "rulesync emitted a skill outside {}",
        skills.staged
    );
    let name = emitted.file_name().context("rendered skill has no name")?;
    Ok(Path::new(skills.destination).join(name))
}

fn skill_path(skills: &[AdoptedSkill], path: &Path) -> Option<SkillPath> {
    for (index, skill) in skills.iter().enumerate() {
        for (target, locations) in &skill.locations {
            for location in locations {
                if let Ok(relative) = path.strip_prefix(location) {
                    if !relative.as_os_str().is_empty() {
                        return Some(SkillPath {
                            index,
                            target: target.clone(),
                            installed: path.to_owned(),
                            relative: relative.to_owned(),
                        });
                    }
                }
            }
        }
    }
    None
}

pub(crate) type SkillPackages = BTreeMap<String, SkillFiles>;

/// Whether the skill text `after` adds or changes something an AI tool runs
/// by itself, against `before`.
pub(crate) fn skill_text_adds_a_command(before: &SkillFiles, after: &SkillFiles) -> bool {
    skill_update::adds_a_command(before, after)
}

struct SkillDelivery {
    files: SkillFiles,
    byte_copy_reason: Option<String>,
}

fn plan_skill_deliveries(
    adoption: &mut Adoption,
    render: &impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<()> {
    for target in PERSONAL_TARGETS {
        let skills: Vec<_> = adoption
            .skills
            .iter()
            .filter(|skill| skill.locations.contains_key(target.id))
            .collect();
        let deliveries = render_personal_skills(
            target,
            skills
                .iter()
                .map(|skill| (skill.name.as_str(), &skill.files)),
            render,
        )
        .with_context(|| format!("stage skills for {}", target.tool.display_name()))?;
        for (skill, delivery) in skills.into_iter().zip(deliveries) {
            for folder in &skill.locations[target.id] {
                if let Some(reason) = &delivery.byte_copy_reason {
                    adoption
                        .skill_byte_copies
                        .insert(folder.clone(), reason.clone());
                }
                for (relative, bytes) in &delivery.files {
                    let path = folder.join(relative);
                    let file = adoption.files.get_mut(&path).with_context(|| {
                        format!("missing planned skill file {}", path.display())
                    })?;
                    let bytes = match &file.before {
                        AdoptionEntry::File(current) => {
                            keep_tool_blank_lines(relative, bytes, current)
                        }
                        _ => bytes.clone(),
                    };
                    file.after = AdoptionEntry::File(bytes);
                }
            }
        }
    }
    Ok(())
}

/// Prepare input for the pinned renderer and keep the whole source package
/// when that target cannot represent it. The returned files are the delivery
/// bytes for both adoption and subsequent updates.
fn render_personal_skills<'a>(
    target: &PersonalTarget,
    sources: impl IntoIterator<Item = (&'a str, &'a SkillFiles)>,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<Vec<SkillDelivery>> {
    let sources: Vec<_> = sources.into_iter().collect();
    let mut names = BTreeSet::new();
    let duplicates: BTreeSet<_> = sources
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| !names.insert(*name))
        .collect();
    let entry = Path::new("SKILL.md");
    let mut staged = BTreeMap::new();
    let mut candidates = Vec::new();
    for (name, files) in sources {
        let marker = files.get(Path::new(".wenlan-managed")).map(Vec::as_slice);
        if let Some((path, _)) = files.iter().find(|(path, bytes)| {
            contains_credential_bytes(bytes)
                && !wenlan_core::rulesync_adopt::shipped_bundle_resolver(path, bytes, marker)
        }) {
            bail!("{}", credential_note(&Path::new(name).join(path)));
        }
        let source = files
            .get(entry)
            .context("missing SKILL.md in the skill master")?;
        let stage = if duplicates.contains(name) {
            Err(anyhow::anyhow!(
                "multiple skill folders share the rulesync name {name}"
            ))
        } else {
            stage_adopted_skill(target.id, source)
        };
        let candidate = stage.map(|markup| {
            let mut input = files.clone();
            input.insert(entry.to_owned(), markup);
            staged.insert(name.to_owned(), input);
        });
        candidates.push((name, files, candidate));
    }
    let mut output = BTreeMap::new();
    let mut rejected = BTreeSet::new();
    if !staged.is_empty() {
        render_skill_batch(
            target.skills.renderer,
            staged,
            &render,
            &mut output,
            &mut rejected,
        )?;
    }
    Ok(candidates
        .into_iter()
        .map(|(name, files, candidate)| {
            let rendered = candidate.and_then(|_| {
                ensure!(!rejected.contains(name), rulesync_renderer::SkillRejected);
                let folder = Path::new(target.skills.staged).join(name);
                rendered_personal_skill(&folder, files, &output)
            });
            match rendered {
                Ok(files) => SkillDelivery {
                    files,
                    byte_copy_reason: None,
                },
                Err(error) => SkillDelivery {
                    files: files.clone(),
                    byte_copy_reason: Some(error.to_string()),
                },
            }
        })
        .collect())
}

fn render_skill_batch(
    renderer: &str,
    mut staged: SkillPackages,
    render: &impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    output: &mut SkillFiles,
    rejected: &mut BTreeSet<String>,
) -> Result<()> {
    match render(renderer, &staged) {
        Ok(files) => output.extend(files),
        Err(error) if error.is::<rulesync_renderer::SkillRejected>() => {
            // Keep the normal batch. Retry with smaller groups only when
            // rulesync identified a bad package, discarding the partial output.
            if staged.len() == 1 {
                rejected.extend(staged.into_keys());
            } else {
                let pivot = staged.keys().nth(staged.len() / 2).unwrap().clone();
                let second = staged.split_off(&pivot);
                render_skill_batch(renderer, staged, render, output, rejected)?;
                render_skill_batch(renderer, second, render, output, rejected)?;
            }
        }
        Err(error) => return Err(error),
    }
    Ok(())
}

fn rendered_personal_skill(
    folder: &Path,
    source: &SkillFiles,
    output: &SkillFiles,
) -> Result<SkillFiles> {
    let entry = Path::new("SKILL.md");
    let markup = output
        .get(&folder.join(entry))
        .context("rulesync did not render SKILL.md")?;
    check_skill_frontmatter(&source[entry], markup)?;
    let mut files = source.clone();
    for (path, bytes) in output
        .range(folder.to_owned()..)
        .take_while(|(path, _)| path.starts_with(folder))
    {
        let relative = path.strip_prefix(folder)?;
        let file = files
            .get_mut(relative)
            .with_context(|| format!("rulesync added {}", relative.display()))?;
        if relative == entry {
            if let Some(preserved) = preserve_rendered_frontmatter_and_source_body(file, bytes) {
                *file = preserved;
                continue;
            }
        }
        file.clone_from(bytes);
    }
    Ok(files)
}

/// Staging can rewrite equivalent front matter and drop the blank lines after
/// it. Keep the rendered metadata while preserving the source body layout when
/// the body text is unchanged.
fn preserve_rendered_frontmatter_and_source_body(
    source: &[u8],
    rendered: &[u8],
) -> Option<Vec<u8>> {
    if crlf_frontmatter(source) != crlf_frontmatter(rendered) {
        return None;
    }
    let (_, source_blank, source_body) = split_skill_frontmatter(source)?;
    let (rendered_front, _, rendered_body) = split_skill_frontmatter(rendered)?;
    (source_body == rendered_body).then(|| [rendered_front, source_blank, source_body].concat())
}

/// The file on disk says the same as the one to write, with the same body: only
/// the front matter is wrapped or quoted another way. It stays as it is.
fn only_the_header_is_laid_out_apart(relative: &Path, wanted: &[u8], current: &[u8]) -> bool {
    let one = |bytes: &[u8]| SkillFiles::from([(relative.to_owned(), bytes.to_vec())]);
    relative == Path::new("SKILL.md")
        && wanted != current
        && split_skill_frontmatter(wanted)
            .zip(split_skill_frontmatter(current))
            .is_some_and(|((wanted_front, _, wanted_body), (front, _, body))| {
                wanted_body == body && wanted_front != front
            })
        && wenlan_core::rulesync_skill::same_skill_reading(&one(wanted), &one(current))
}

fn crlf_frontmatter(text: &[u8]) -> bool {
    text.starts_with(b"---\r\n")
}

/// SKILL.md as its front matter, the blank lines after it, and the rest.
/// LF and CRLF front matter are both read.
pub(crate) fn split_skill_frontmatter(text: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let closing: &[u8] = if text.starts_with(b"---\r\n") {
        b"\r\n---\r\n"
    } else if text.starts_with(b"---\n") {
        b"\n---\n"
    } else {
        return None;
    };
    // The closing line may follow the opening one directly, sharing its newline.
    let from = 3;
    let close = from
        + text[from..]
            .windows(closing.len())
            .position(|window| window == closing)?
        + closing.len();
    let mut end = close;
    while end < text.len() {
        if text[end..].starts_with(b"\r\n") {
            end += 2;
        } else if text[end] == b'\n' {
            end += 1;
        } else {
            break;
        }
    }
    Some((&text[..close], &text[close..end], &text[end..]))
}

/// Whether two copies of a skill differ at most in the blank lines after
/// SKILL.md's front matter.
pub(crate) fn skill_files_equal_ignoring_blank_lines(
    first: &BTreeMap<PathBuf, Vec<u8>>,
    second: &BTreeMap<PathBuf, Vec<u8>>,
) -> bool {
    first.len() == second.len()
        && first.iter().all(|(path, bytes)| {
            second.get(path).is_some_and(|other| {
                if bytes == other {
                    return true;
                }
                if path != Path::new("SKILL.md") {
                    return false;
                }
                matches!((split_skill_frontmatter(bytes), split_skill_frontmatter(other)),
                (Some((front, _, body)), Some((other_front, _, other_body)))
                    if front == other_front && body == other_body)
            })
        })
}

/// A tool's existing SKILL.md keeps its own blank lines after the front
/// matter: staging and the renderer drop them and the source may differ, so
/// without this every copy would churn on its first sync. A new copy follows
/// the source, and any other difference in the words is still written.
fn keep_tool_blank_lines(relative: &Path, desired: &[u8], current: &[u8]) -> Vec<u8> {
    // Copies with different line endings are not mixed.
    if relative != Path::new("SKILL.md") || crlf_frontmatter(desired) != crlf_frontmatter(current) {
        return desired.to_vec();
    }
    match (
        split_skill_frontmatter(desired),
        split_skill_frontmatter(current),
    ) {
        (Some((front, _, body)), Some((_, blank, _))) => [front, blank, body].concat(),
        _ => desired.to_vec(),
    }
}

pub(crate) fn write_skill_files(
    input: &Path,
    name: &str,
    files: &BTreeMap<PathBuf, Vec<u8>>,
) -> Result<()> {
    let name = Path::new(name);
    ensure!(
        name.components().count() == 1 && safe_relative(name),
        "invalid staged skill name"
    );
    let root = input.join("skills").join(name);
    for (relative, bytes) in files {
        ensure!(safe_relative(relative), "invalid staged skill path");
        let path = root.join(relative);
        fs::create_dir_all(path.parent().context("staged skill file has no parent")?)?;
        fs::write(path, bytes)?;
    }
    Ok(())
}

fn safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
}

fn rendered_skill_root<'a>(
    output: &'a BTreeMap<PathBuf, Vec<u8>>,
    skill: &str,
) -> Result<Option<&'a Path>> {
    let marker = Path::new(skill).join("SKILL.md");
    let mut roots = output
        .keys()
        .filter(|path| path.ends_with(&marker))
        .filter_map(|path| path.parent());
    let root = roots.next();
    ensure!(roots.next().is_none(), "ambiguous staged skill destination");
    Ok(root)
}

/// Missing auxiliary files are still part of the approved package. A rendered
/// SKILL.md is required to establish that this target gets the package at all.
pub(crate) fn rendered_skill_with_assets<'a>(
    output: &mut BTreeMap<PathBuf, Vec<u8>>,
    name: &str,
    files: impl IntoIterator<Item = (&'a PathBuf, &'a Vec<u8>)>,
) -> Result<Option<PathBuf>> {
    let Some(folder) = rendered_skill_root(output, name)?.map(Path::to_owned) else {
        return Ok(None);
    };
    for (path, bytes) in files {
        output
            .entry(folder.join(path))
            .or_insert_with(|| bytes.clone());
    }
    Ok(Some(folder))
}

pub(crate) fn read_stage(
    root: &Path,
    dir: &Path,
    output: &mut BTreeMap<PathBuf, Vec<u8>>,
) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let leaf = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            read_stage(root, &leaf, output)?;
        } else if kind.is_file() {
            output.insert(leaf.strip_prefix(root)?.to_path_buf(), fs::read(leaf)?);
        } else {
            bail!("renderer produced a non-regular file");
        }
    }
    Ok(())
}

fn adoption_entry_matches(entry: &AdoptionEntry, snapshot: &Snapshot) -> bool {
    match (entry, snapshot) {
        (AdoptionEntry::Missing, Snapshot::Absent)
        | (AdoptionEntry::Directory, Snapshot::Directory { .. }) => true,
        (AdoptionEntry::File(seen), Snapshot::File { bytes, .. }) => seen == bytes,
        (AdoptionEntry::Symlink { .. }, Snapshot::Symlink { .. }) => true,
        _ => false,
    }
}

pub(crate) fn with_bytes(seen: &Snapshot, bytes: Vec<u8>) -> Snapshot {
    match seen {
        Snapshot::File { mode, .. } => Snapshot::File { bytes, mode: *mode },
        _ => Snapshot::file(bytes),
    }
}

pub(crate) fn prepare_checkout_displaced(root: &FileRoot, path: &Path) -> Result<PathBuf> {
    displaced::Batch::prepare_file(root, path)
}

fn same_rule_lines(actual: &str, expected: &str) -> bool {
    actual
        .trim_matches(['\r', '\n'])
        .lines()
        .eq(expected.trim_matches(['\r', '\n']).lines())
}

fn without_revoked_rules(snapshot: &Snapshot, accessible: &BTreeSet<String>) -> Result<Snapshot> {
    let before = raw_text(snapshot)?;
    let after = rulesync_layers::remove_inaccessible(before, accessible)?;
    if before == after {
        return Ok(snapshot.clone());
    }
    Ok(with_bytes(snapshot, after.into_bytes()))
}

/// Treat missing parents like any other adoption destination. This records
/// their original absence before they are created and restores children first.
fn with_missing_parents(
    root: &FileRoot,
    operations: Vec<Pending>,
    existing_backup: Option<&BTreeMap<PathBuf, Snapshot>>,
) -> Result<Vec<Pending>> {
    let explicit: BTreeSet<_> = operations
        .iter()
        .filter(|op| op.desired.is_directory())
        .map(|op| op.path.clone())
        .collect();
    let replacing_links: BTreeSet<_> = operations
        .iter()
        .filter(|op| op.desired.is_directory() && matches!(op.seen, Snapshot::Symlink { .. }))
        .map(|op| op.path.clone())
        .collect();
    let mut checked = BTreeSet::new();
    let mut batch = Vec::with_capacity(operations.len());
    for op in operations {
        if op.desired != Snapshot::Absent {
            let ancestors: Vec<_> = op
                .path
                .ancestors()
                .skip(1)
                .filter(|path| !path.as_os_str().is_empty())
                .collect();
            for path in ancestors.into_iter().rev() {
                if explicit.contains(path) || !checked.insert(path.to_owned()) {
                    continue;
                }
                let absent = path_blocked(&replacing_links, path)
                    || root.read(path, false)? == Snapshot::Absent;
                if absent {
                    ensure!(
                        existing_backup.is_none_or(|backup| !backup.contains_key(path)),
                        "{} already belongs to the local setup backup",
                        path.display()
                    );
                    batch.push(Pending {
                        path: path.to_owned(),
                        seen: Snapshot::Absent,
                        desired: Snapshot::private_directory(),
                        // A missing parent can be recreated for delivery
                        // without claiming its pathname for restore.
                        kind: op.kind.as_ref().map(|kind| {
                            if matches!(kind, Kind::PersonalSettings { .. }) {
                                Kind::SettingsParent
                            } else {
                                Kind::Directory
                            }
                        }),
                        allow_link: false,
                    });
                }
            }
        }
        batch.push(op);
    }
    Ok(batch)
}

/// The rule file of a tool that keeps its own version. It is the person's:
/// restore leaves it as it is. Using the shared rules again in that tool
/// takes it back, and its backup becomes the file as it stood right before;
/// a full Bring in skips it.
fn kept_own_rule_file(manifest: &Manifest, path: &Path) -> bool {
    !manifest.delivered.contains_key(path)
        && manifest.master.kept_own_rule_files.iter().any(|tool| {
            personal_target(tool).is_some_and(|target| Path::new(target.rules.destination) == path)
        })
}

/// Restore of a setup brought in before Wenlan recorded where shared rules
/// came from.
const UNKNOWN_ORIGINS_NOTE: &str = "Rules you shared after Bring in stay in your shared rules: this setup doesn't record which tool file each came from, so restore put the files back as they were before Wenlan.";

fn unclaimed_original(manifest: &Manifest, path: &Path) -> bool {
    !manifest.delivered.contains_key(path) && manifest.backup.get(path) == Some(&Snapshot::Absent)
}

/// Journal pathname state before the first managed operation. Adoption
/// captures the whole managed skill tree, including empty directories;
/// later registry plans can only touch those paths or add new ones.
fn record_originals(
    root: &FileRoot,
    manifest: &mut Manifest,
    operations: &[Pending],
    adopting: bool,
) -> Result<()> {
    #[cfg(not(windows))]
    let _ = root;
    for op in operations {
        let Some(kind) = &op.kind else {
            continue;
        };
        if matches!(kind, Kind::SettingsParent) {
            continue;
        }
        // A tool that keeps its own version and takes the shared rules
        // again: its file is the person's, so the file as it stands now is
        // what restore gives back.
        let kept = adopting && kept_own_rule_file(manifest, &op.path);
        if !kept
            && manifest.backup.contains_key(&op.path)
            && !(adopting && unclaimed_original(manifest, &op.path))
        {
            continue;
        }
        // A skill Wenlan creates restores to nothing; a copy a tool already
        // kept there and the person let Wenlan replace (UX-SKILL-53) restores
        // to the text it had.
        let replaces_own_copy = matches!(kind, Kind::RegistrySkill { .. })
            && matches!(op.seen, Snapshot::File { .. })
            && op.seen != op.desired;
        let original = if !adopting
            && !replaces_own_copy
            && matches!(
                kind,
                Kind::RegistryDirectory { .. }
                    | Kind::RegistryAssetDirectory { .. }
                    | Kind::RegistrySkill { .. }
            ) {
            Snapshot::Absent
        } else {
            op.seen.clone()
        };
        #[cfg(windows)]
        if matches!(original, Snapshot::File { .. } | Snapshot::Directory { .. }) {
            manifest.windows_backup_owners.insert(
                op.path.clone(),
                windows_backup_owner(root, &op.path, &original)?,
            );
        }
        manifest.backup.insert(op.path.clone(), original);
    }
    Ok(())
}

#[cfg(windows)]
fn windows_backup_owner(root: &FileRoot, path: &Path, original: &Snapshot) -> Result<Vec<u8>> {
    let owner = root.windows_entry_owner(path)?;
    ensure!(
        root.read(path, false)
            .with_context(|| format!("back up {}", path.display()))?
            == *original
            && owner == root.windows_entry_owner(path)?,
        "{} changed before backup",
        path.display()
    );
    Ok(owner)
}

#[cfg(windows)]
fn check_windows_restore(
    manifest: &Manifest,
    path: &Path,
    current: &Snapshot,
    original: &Snapshot,
) -> Result<()> {
    if current == original || *original == Snapshot::Absent {
        return Ok(());
    }
    let owner = manifest.windows_backup_owners.get(path).context(
        "restore conflict: the backup has no verified Windows permissions. Keep it for manual recovery",
    )?;
    ensure!(
        wenlan_core::rulesync_personal::windows_owner_is_assignable(owner)?,
        "restore conflict: the Windows owner changed since backup"
    );
    Ok(())
}

fn settle(manifest: &mut Manifest, operation: Pending) -> Result<()> {
    // Withdraw shared content from the receipts without accepting the member's unseen edits.
    if let Some(Kind::RuleRevocation { accessible }) = &operation.kind {
        let record = manifest
            .delivered
            .get_mut(&operation.path)
            .context("missing rule delivery during revocation")?;
        record.delivered = without_revoked_rules(&record.delivered, accessible)?;
        if let Some(observed) = &mut record.observed {
            *observed = without_revoked_rules(observed, accessible)?;
        }
        record.rule_revision = Some(uuid::Uuid::new_v4().simple().to_string());
        return Ok(());
    }
    if let Some(kind) = operation.kind {
        let (mut kind, delivered) = match kind {
            Kind::Settings => {
                settings::settle(manifest, &operation.path);
                (Kind::Settings, operation.desired)
            }
            Kind::PersonalSettings { updates } => {
                personal_settings::settle(manifest, &operation.path, updates);
                // Only the in-flight compare-and-swap needs a full snapshot.
                (
                    Kind::PersonalSettings {
                        updates: Vec::new(),
                    },
                    Snapshot::Absent,
                )
            }
            Kind::SettingsParent => return Ok(()),
            kind => (kind, operation.desired),
        };
        rule_line_layers::record(&mut kind, &delivered);
        manifest.shared_rule_proposals.remove(&operation.path);
        let rule_revision =
            matches!(kind, Kind::Rule { .. }).then(|| uuid::Uuid::new_v4().simple().to_string());
        manifest.delivered.insert(
            operation.path,
            Delivery {
                kind,
                delivered,
                observed: None,
                reviewed: false,
                at: chrono::Utc::now().timestamp(),
                rule_revision,
            },
        );
    } else if manifest
        .delivered
        .get(&operation.path)
        .is_some_and(|delivery| matches!(delivery.kind, Kind::PersonalSettings { .. }))
    {
        personal_settings::forget_restore(manifest, &operation.path);
    } else {
        if manifest
            .delivered
            .get(&operation.path)
            .is_some_and(|receipt| matches!(receipt.kind, Kind::Rule { .. }))
            && manifest.backup.get(&operation.path) != Some(&operation.desired)
        {
            manifest
                .restored_rules
                .insert(operation.path.clone(), operation.desired);
        }
        manifest.delivered.remove(&operation.path);
    }
    Ok(())
}

/// The part of a delivered rule file Wenlan wrote after the own lines.
fn written_part(kind: &Kind) -> Option<String> {
    match kind {
        Kind::Rule {
            base,
            authored_ends: Some([_, end]),
            ..
        } => base.get(*end..).map(str::to_owned),
        _ => None,
    }
}

pub(crate) fn raw_text(snapshot: &Snapshot) -> Result<&str> {
    match snapshot {
        Snapshot::Absent => Ok(""),
        Snapshot::File { bytes, .. } => Ok(std::str::from_utf8(bytes)?),
        _ => bail!("this file has no text to pull back"),
    }
}

pub(crate) fn text(snapshot: &Snapshot) -> Result<&str> {
    let raw = raw_text(snapshot)?;
    Ok(cursor_rule_body(raw).unwrap_or(raw))
}

/// The step for a change sync raises no card for.
const PUT_BACK_STEP: &str = "Put it back as Wenlan delivered it, then run restore again.";

fn answer_card_step() -> String {
    format!(
        "Answer its waiting change with `{TO_REVIEW_COMMAND}` (if none is listed, run `{SYNC_COMMAND}` to raise it), then run restore again."
    )
}

/// What lets restore go ahead for a delivery the person changed: answering
/// the card sync raises for it, or, where sync raises none, putting it back
/// as delivered.
fn restore_step(root: &FileRoot, manifest: &Manifest, path: &Path, removed: bool) -> String {
    let answer = answer_card_step;
    let delivery = manifest.delivered.get(path);
    let kind = |path: &Path| manifest.delivered.get(path).map(|entry| &entry.kind);
    // Sync proposes a change inside a delivered skill folder, but a skill
    // whose SKILL.md is gone only asks for it back.
    let skill = path.ancestors().find(|folder| {
        matches!(
            kind(&folder.join("SKILL.md")),
            Some(Kind::Skill | Kind::RegistrySkill { .. })
        ) || matches!(kind(folder), Some(Kind::RegistryDirectory { .. }))
    });
    match kind(path) {
        Some(Kind::PersonalFile) => answer(),
        // Sync raises a card only while the rule is still saved and its
        // text was edited.
        Some(Kind::ReadWhenNeeded { name }) => match delivery {
            Some(delivery)
                if !removed
                    && read_when_needed::edit_card(root, manifest, path, name, delivery)
                        .is_ok_and(|card| card.is_some()) =>
            {
                answer()
            }
            _ => PUT_BACK_STEP.into(),
        },
        Some(Kind::Settings | Kind::Rule { .. }) => PUT_BACK_STEP.into(),
        _ => match skill {
            Some(folder)
                if !matches!(
                    root.read(&folder.join("SKILL.md"), false),
                    Ok(Snapshot::Absent)
                ) =>
            {
                answer()
            }
            _ => PUT_BACK_STEP.into(),
        },
    }
}

/// The step for a backed-up path that no longer matches what restore
/// would leave there.
const ORIGINAL_STEP: &str = "Put it back as it was before Wenlan, then run restore again.";
const RESTORED_RULE_STEP: &str = "Put it back as restore left it, then run restore again.";

/// Backed-up paths restore already put back, or never delivered over,
/// that no longer match their original.
fn check_settled_originals(
    root: &FileRoot,
    manifest: &Manifest,
    result: &mut RulesSyncReport,
    skip: &BTreeSet<PathBuf>,
) {
    for (path, original) in &manifest.backup {
        if skip.contains(path) {
            continue;
        }
        let original = manifest.restored_rules.get(path).unwrap_or(original);
        if kept_own_rule_file(manifest, path)
            || (manifest.left_rule_files.contains_key(path)
                && !manifest.delivered.contains_key(path))
        {
            continue;
        }
        if *original == Snapshot::Absent
            || manifest.delivered.contains_key(path)
            || manifest.pending.iter().any(|op| op.path == *path)
        {
            continue;
        }
        let current = if crate::rulesync_apply::is_personal_entry(path) {
            root.read_personal_file(path, true)
        } else {
            root.read(path, true)
        };
        let settled_rule = manifest.restored_rules.contains_key(path);
        match current {
            Ok(snapshot) if *original == snapshot => (),
            Ok(Snapshot::Absent) => block_path(
                result,
                path,
                Code::OriginalMissing,
                if settled_rule {
                    format!(
                        "{}: The rule file restore put back with your additions is missing. {RESTORED_RULE_STEP}",
                        path.display()
                    )
                } else {
                    format!(
                        "{}: The saved original is missing. {ORIGINAL_STEP}",
                        path.display()
                    )
                },
            ),
            Ok(_) => block_path(
                result,
                path,
                Code::OriginalChanged,
                if settled_rule {
                    format!(
                        "{}: The rule file restore put back with your additions has changed. {RESTORED_RULE_STEP}",
                        path.display()
                    )
                } else {
                    format!(
                        "{}: It no longer matches the saved original. {ORIGINAL_STEP}",
                        path.display()
                    )
                },
            ),
            Err(error) => block_path(
                result,
                path,
                Code::OriginalUnverified,
                format!(
                    "{}: Could not check it against the saved original ({error}). {ORIGINAL_STEP}",
                    path.display()
                ),
            ),
        }
    }
}

fn is_rule_or_skill(kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Rule { .. }
            | Kind::RuleRevocation { .. }
            | Kind::ReadWhenNeeded { .. }
            | Kind::Skill
            | Kind::RegistrySkill { .. }
    )
}

pub(crate) fn snapshot_has_credentials(snapshot: &Snapshot) -> bool {
    matches!(snapshot, Snapshot::File { bytes, .. } if contains_credential_bytes(bytes))
}

fn snapshot_credential_lines(snapshot: &Snapshot) -> Vec<usize> {
    match snapshot {
        Snapshot::File { bytes, .. } => credential_line_numbers(&String::from_utf8_lossy(bytes)),
        _ => Vec::new(),
    }
}

/// On an unreadable path retain the last observed line positions.
fn read_credential_lines(root: &FileRoot, path: &Path) -> Option<Vec<usize>> {
    let current = root.read(path, false);
    current
        .ok()
        .map(|snapshot| snapshot_credential_lines(&snapshot))
}

fn kept_skill_asset(root: &FileRoot, path: &Path) -> bool {
    root.read(path, false)
        .map_or(true, |snapshot| snapshot_has_credentials(&snapshot))
}

fn credential_note(path: &Path) -> String {
    format!("{}: {CREDENTIAL_FILE_REASON}", path.display())
}

/// One line per file, except that a skill's files share one line naming the
/// skill's folder: a skill can hold dozens of such files, and one line each
/// buries everything else the sync says.
fn credential_notes<'a>(paths: impl Iterator<Item = &'a PathBuf>) -> Vec<String> {
    // (skill folder or the file itself, first file seen, files)
    let mut groups: Vec<(PathBuf, &Path, usize)> = Vec::new();
    for path in paths {
        let key = skill_folder_of(path).unwrap_or_else(|| path.clone());
        match groups.iter_mut().find(|(seen, _, _)| *seen == key) {
            Some((_, _, count)) => *count += 1,
            None => groups.push((key, path, 1)),
        }
    }
    groups
        .iter()
        .map(|(folder, first, count)| match count {
            1 => credential_note(first),
            count => format!(
                "{}: {count} files hold text that looks like a key, so Wenlan leaves them where they are.",
                folder.display()
            ),
        })
        .collect()
}

/// The skill folder a file sits in: the path through the name after `skills`.
fn skill_folder_of(path: &Path) -> Option<PathBuf> {
    let mut folder = PathBuf::new();
    let mut parts = path.components();
    while let Some(part) = parts.next() {
        folder.push(part);
        if part.as_os_str() == "skills" {
            folder.push(parts.next()?);
            // The skill's own folder is not a file inside it.
            return parts.next().map(|_| folder);
        }
    }
    None
}

/// A tool's own rule file holding a key: it needs review, and says the step.
fn credential_rule_note(path: &Path) -> String {
    format!(
        "{} Take the key out of it, then sync again.",
        credential_note(path)
    )
}

/// A key in a tool's delivered rule file needs that file reviewed and says
/// the step; one in an imported rule file only says where it is.
fn credential_reason(manifest: &Manifest, path: &Path) -> String {
    if manifest.delivered.contains_key(path) {
        credential_rule_note(path)
    } else {
        credential_note(path)
    }
}

/// Each tool with a rule file, as a skipped tool with the reason and step
/// its Rules page row shows if the file needs review, keyed by the tool's id.
/// Ask it only for tools known to need review: a file the inspection can't
/// explain gets the generic reason (UX-SKILL-39).
pub(crate) fn stuck_tools_now() -> BTreeMap<&'static str, wenlan_types::personal_rules::SkippedTool>
{
    let mut stuck = BTreeMap::new();
    let Ok(setup) = Setup::system_read_only() else {
        return stuck;
    };
    let (Ok(Some(manifest)), Ok(root)) = (setup.load(), setup.home_files()) else {
        return stuck;
    };
    let reasons = stuck_rule_files(&setup.home, &setup.data, &root, &manifest).unwrap_or_default();
    for (path, receipt) in manifest.active_deliveries() {
        let Kind::Rule { target, .. } = &receipt.kind else {
            continue;
        };
        let Some(target) = personal_target(target) else {
            continue;
        };
        let (reason_code, reason) = reasons
            .get(path)
            .cloned()
            .unwrap_or_else(|| (None, changed_rule_file_note(path)));
        stuck.insert(
            target.id,
            wenlan_types::personal_rules::SkippedTool {
                tool: target.id.into(),
                reason,
                reason_code,
            },
        );
    }
    stuck
}

/// A rule file changed since Wenlan last wrote it, with no card yet.
fn changed_rule_file_note(path: &Path) -> String {
    format!(
        "{}: changed since Wenlan last wrote it. Run `{SYNC_COMMAND}`, then review it.",
        path.display()
    )
}

fn append_credential_notes(result: &mut RulesSyncReport, credentials: &CredentialLocations) {
    for note in credential_notes(credentials.rules.keys().chain(credentials.skills.keys())) {
        result.message.push('\n');
        result.message.push_str(&note);
    }
}

struct Draft {
    path: PathBuf,
    current: Snapshot,
    scope: DraftScope,
    diff: String,
    diff_codes: Vec<Code>,
    needs_review: bool,
    /// What makes another tool's edit the same one; `None` when this edit is
    /// never answered together with another tool's.
    same_as: Option<Vec<PlacedChange>>,
}

/// One change to a rules file: every heading above it, then the lines taken
/// out and put in. The same line under another heading is another rule.
type PlacedChange = (Vec<String>, Vec<String>, Vec<String>);

fn placed_changes(before: &str, changes: &[LineChange]) -> Option<Vec<PlacedChange>> {
    let lines: Vec<&str> = before.lines().collect();
    (!changes.is_empty()).then(|| {
        changes
            .iter()
            .map(|change| {
                let headings = lines[..change.start.min(lines.len())]
                    .iter()
                    .filter(|line| line.starts_with('#'))
                    .map(|line| line.trim().to_owned())
                    .collect();
                (headings, change.removed.clone(), change.added.clone())
            })
            .collect()
    })
}

enum DraftScope {
    Rule(Vec<LineChange>),
    Overlay(String),
    PersonalFile(personal_files::Scope),
}

struct Card {
    wire: PullbackCard,
    paths: BTreeSet<PathBuf>,
    share_plans: BTreeMap<PathBuf, personal_files::SharePlan>,
    /// Several tools made this same rule edit: one question, and its answer
    /// is for each of them (UX-SKILL-55).
    same_edit: bool,
}

impl Card {
    fn review_path(&self, request: &PullbackDecision) -> Result<Option<&Path>> {
        match (&request.file, self.paths.len(), request.action) {
            (_, _, PullbackAction::Revert | PullbackAction::Dismiss) => Ok(None),
            (Some(file), _, _) => Ok(Some(
                self.paths
                    .get(Path::new(file))
                    .context("this file does not belong to the proposal")?,
            )),
            (None, 1, _) => Ok(self.paths.first().map(PathBuf::as_path)),
            (None, _, _) if self.same_edit => Ok(self.paths.first().map(PathBuf::as_path)),
            (None, _, _) => bail!("choose a file to resolve the conflicting edits"),
        }
    }
}

struct Pullback {
    drafts: Vec<Draft>,
    cards: Vec<Card>,
    blocked: BTreeMap<PathBuf, (Code, String)>,
    credentials: BTreeMap<PathBuf, RuleCredentialLocation>,
}

/// What the Rules page says about each rule file that needs review: its
/// reason code and its reason with the one step, keyed by path. A rule change
/// that leaves such a tool out names it in the same words.
fn stuck_rule_files(
    home: &Path,
    data: &Path,
    root: &FileRoot,
    manifest: &Manifest,
) -> Result<BTreeMap<PathBuf, (Option<Code>, String)>> {
    let Pullback {
        cards,
        blocked,
        credentials,
        ..
    } = inspect(home, data, root, manifest)?;
    let mut said: BTreeMap<PathBuf, (Option<Code>, String)> = blocked
        .into_iter()
        .map(|(path, (code, reason))| {
            let note = format!("{}: {reason}", path.display());
            (path, (Some(code), note))
        })
        .collect();
    // A key in the file is the reason to give, also when the file is held
    // for another reason: taking it out comes first.
    for path in credentials.keys() {
        said.insert(
            path.clone(),
            (
                Some(Code::RuleFileCredential),
                credential_reason(manifest, path),
            ),
        );
    }
    for card in &cards {
        let reason = card.wire.reason.trim_end();
        let stop = if reason.ends_with('.') { "" } else { "." };
        for path in &card.paths {
            said.entry(path.clone()).or_insert_with(|| {
                (
                    card.wire.reason_code,
                    format!("{reason}{stop} Answer it with `{TO_REVIEW_COMMAND}`."),
                )
            });
        }
    }
    Ok(said)
}

fn inspect(home: &Path, data: &Path, root: &FileRoot, manifest: &Manifest) -> Result<Pullback> {
    let mut drafts = Vec::new();
    let mut credentials = manifest
        .credentials
        .rules
        .iter()
        .filter(|(path, _)| !manifest.delivered.contains_key(*path))
        .filter_map(|(path, marker)| {
            let lines = if marker.tool.is_some()
                && !manifest.imported_rule_paths.contains(path)
                && PERSONAL_TARGETS
                    .iter()
                    .any(|target| path.as_path() == Path::new(target.rules.destination))
            {
                read_credential_lines(root, path).unwrap_or_else(|| marker.lines.clone())
            } else {
                marker.lines.clone()
            };
            (!lines.is_empty()).then(|| {
                (
                    path.clone(),
                    RuleCredentialLocation {
                        tool: marker.tool.clone(),
                        lines,
                    },
                )
            })
        })
        .collect::<BTreeMap<_, _>>();
    let mut blocked: BTreeMap<_, _> = manifest
        .recovery_issues
        .iter()
        .map(|(path, reason)| (path.clone(), (Code::RecoveryNeeded, reason.clone())))
        .collect();
    let mut worktrees = DeliveryWorktrees::new(home)?;
    let mut body_cards = Vec::new();
    for (path, delivery) in manifest.active_deliveries() {
        if blocked.contains_key(path) {
            continue;
        }
        if let Kind::ReadWhenNeeded { name } = &delivery.kind {
            if let Some(card) = read_when_needed::edit_card(root, manifest, path, name, delivery)? {
                body_cards.push(card);
            }
            continue;
        }
        if !matches!(delivery.kind, Kind::Rule { .. } | Kind::PersonalFile) {
            continue;
        }
        let current = if matches!(delivery.kind, Kind::PersonalFile) {
            root.read_personal_file(path, false)
        } else {
            root.read(path, false)
        };
        let current = match current {
            Ok(current) => current,
            Err(error) => {
                let (code, message) = if matches!(delivery.kind, Kind::PersonalFile) {
                    (Code::ReadFailed, format!("Left unmanaged: {error:#}"))
                } else if matches!(root.read(path, true), Ok(Snapshot::Symlink { .. })) {
                    (Code::RuleFileLinked, LINKED_RULE_FILE_REASON.into())
                } else {
                    (Code::ReadFailed, format!(
                        "Cannot read this file ({error:#}). Check that it is a readable regular file and sync again."
                    ))
                };
                blocked.insert(path.clone(), (code, message));
                continue;
            }
        };
        if matches!(delivery.kind, Kind::PersonalFile) {
            // The applied batch is the receipt. An older interrupted approval
            // can have an observed snapshot without a completed delivery.
            let baseline = &delivery.delivered;
            if *baseline == current {
                continue;
            }
            match personal_files::draft(root, path, baseline, current, &manifest.master) {
                Ok(draft) => drafts.push(draft),
                Err(error) => {
                    blocked.insert(
                        path.clone(),
                        (
                            Code::PersonalPreviewFailed,
                            format!("Cannot preview this command or subagent edit ({error:#})."),
                        ),
                    );
                }
            }
        } else if let Kind::Rule { target, .. } = &delivery.kind {
            let lines = snapshot_credential_lines(&current);
            if lines.is_empty() {
                if let Some(draft) =
                    inspect_rule(data, manifest, path, delivery, current, &mut blocked)?
                {
                    drafts.push(draft);
                }
            } else {
                credentials.insert(
                    path.clone(),
                    RuleCredentialLocation {
                        tool: Some(target.clone()),
                        lines,
                    },
                );
                blocked.insert(
                    path.clone(),
                    (Code::RuleUnavailable, CREDENTIAL_FILE_REASON.into()),
                );
            }
        }
    }
    let mut cards = body_cards;
    for group in group_drafts(&drafts) {
        if !needs_conflict_card(&drafts, &group) {
            continue;
        }
        let paths: BTreeSet<_> = group.iter().map(|i| drafts[*i].path.clone()).collect();
        let mut entries = group
            .iter()
            .map(|i| (&drafts[*i].path, &drafts[*i].current, &drafts[*i].diff))
            .collect::<Vec<_>>();
        entries.sort_by_key(|(path, _, _)| *path);
        let same_edit = group.len() > 1
            && group[1..]
                .iter()
                .all(|&index| same_rule_edit(&drafts[group[0]], &drafts[index]));
        let mut share_plans = BTreeMap::new();
        let diff_codes = group
            .iter()
            .flat_map(|&index| drafts[index].diff_codes.iter().copied())
            .collect();
        let (id, reason, reason_code) =
            if matches!(drafts[group[0]].scope, DraftScope::PersonalFile(_)) {
                let reviewed = entries
                    .iter()
                    .map(|(path, current, _)| (path.as_path(), *current))
                    .collect();
                let mut descriptions = Vec::new();
                if paths.len() > 1 {
                    descriptions.push(
                    "Several tools edited the same command or subagent. Choose the source file."
                        .into(),
                );
                }
                for index in group {
                    let draft = &drafts[index];
                    let plan = personal_files::plan_shares(
                        root,
                        manifest,
                        draft,
                        &reviewed,
                        &mut worktrees,
                    )?;
                    descriptions.push(plan.describe(draft, &worktrees));
                    share_plans.insert(draft.path.clone(), plan);
                }
                let reason = descriptions.join("\n");
                let code = if paths.len() > 1 {
                    Code::CompetingPersonalFiles
                } else {
                    Code::PersonalFileEdit
                };
                (
                    fingerprint(&(&entries, &share_plans, &reason))?,
                    reason,
                    code,
                )
            } else {
                let (reason, code) = if same_edit {
                    (
                        "The same change was made in several tools' rules files outside Wenlan"
                            .into(),
                        Code::UnverifiedRule,
                    )
                } else if paths.len() > 1 {
                    (
                        "Several tools changed the same lines".into(),
                        Code::CompetingRules,
                    )
                } else if removed_rule_file(&drafts[group[0]]) {
                    (
                        removed_rule_file_reason(&drafts[group[0]].path),
                        Code::RuleFileRemoved,
                    )
                } else {
                    (
                        "This rules file was edited outside Wenlan".into(),
                        Code::UnverifiedRule,
                    )
                };
                (fingerprint(&entries)?, reason, code)
            };
        cards.push(Card {
            wire: PullbackCard {
                id,
                files: paths
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect(),
                diff: entries
                    .iter()
                    .take(if same_edit { 1 } else { entries.len() })
                    .map(|(_, _, diff)| diff.as_str())
                    .collect(),
                reason,
                reason_code: Some(reason_code),
                diff_codes,
                kind: PullbackKind::Conflict,
                leaves_shared: Vec::new(),
                empties_shared: Vec::new(),
                changes_own_lines: Vec::new(),
                only_in_its_tool: Vec::new(),
                // A file the tool deleted: gone, not emptied or cut.
                removed: entries
                    .iter()
                    .filter(|(_, current, _)| **current == Snapshot::Absent)
                    .map(|(path, _, _)| path.display().to_string())
                    .collect(),
            },
            paths,
            share_plans,
            same_edit,
        });
        {
            let card = cards.last_mut().expect("just pushed");
            // Several tools changing one file is never "only its tool".
            let one_file = card.paths.len() == 1;
            card.wire.only_in_its_tool = card
                .share_plans
                .iter()
                .filter(|(_, plan)| one_file && plan.stays_with_its_tool())
                .map(|(path, _)| path.display().to_string())
                .collect();
        }
        if reason_code != Code::RuleFileRemoved {
            let card = cards.last_mut().expect("just pushed");
            for path in &card.paths {
                let Some(draft) = drafts.iter().find(|draft| draft.path == *path) else {
                    continue;
                };
                if let Some((leaves, empties)) = draft_outcome(manifest, home, draft) {
                    let file = draft.path.display().to_string();
                    if manifest.delivered.get(&draft.path).is_some_and(|delivery| {
                        rule_line_layers::mixed_edit(delivery, &draft.current)
                    }) {
                        card.wire.changes_own_lines.push(file.clone());
                    }
                    if leaves {
                        card.wire.leaves_shared.push(file.clone());
                    }
                    if empties {
                        card.wire.empties_shared.push(file);
                    }
                }
            }
        }
    }
    Ok(Pullback {
        drafts,
        cards,
        blocked,
        credentials,
    })
}

/// What became of the team part Wenlan last delivered into a rule file
/// (UX-RULE-SHARE-3).
enum TeamPart {
    /// The file has none to find, or has it last and whole already.
    InPlace,
    /// The file as it is, with the person's lines found after or between
    /// the team sections moved above them, and the part last, as delivered.
    Placed(Snapshot),
    /// A tool changed or partly removed the part: the file is refused.
    Damaged,
}

/// Finds the team part `kind` delivered in `current` by its exact text
/// ([`wenlan_core::rulesync_team_part::place_last`]), never by a heading.
fn team_part_in(kind: &Kind, current: &Snapshot) -> TeamPart {
    use wenlan_core::rulesync_team_part::{part_of_generated, place_last, Placed};
    let Kind::Rule {
        base,
        authored_ends: Some([_, authored]),
        ..
    } = kind
    else {
        return TeamPart::InPlace;
    };
    let Some(part) = base.get(*authored..).and_then(part_of_generated) else {
        return TeamPart::InPlace;
    };
    if !matches!(current, Snapshot::File { .. }) {
        return TeamPart::InPlace;
    }
    let Ok(live) = text(current) else {
        return TeamPart::InPlace;
    };
    match place_last(live, part) {
        Placed::Last { text, .. } if text == live => TeamPart::InPlace,
        Placed::Last { text, .. } => TeamPart::Placed(with_bytes(current, text.into_bytes())),
        Placed::Damaged => TeamPart::Damaged,
    }
}

/// A delivered rule file as review compares it with what inspection saw:
/// with the person's lines after the team part read as written above it
/// ([`team_part_in`]).
fn read_rule(root: &FileRoot, path: &Path, kind: Option<&Kind>) -> Result<Snapshot> {
    let actual = root.read(path, false)?;
    Ok(match kind.map(|kind| team_part_in(kind, &actual)) {
        Some(TeamPart::Placed(placed)) => placed,
        _ => actual,
    })
}

fn inspect_rule(
    data: &Path,
    manifest: &Manifest,
    path: &Path,
    delivery: &Delivery,
    current: Snapshot,
    blocked: &mut BTreeMap<PathBuf, (Code, String)>,
) -> Result<Option<Draft>> {
    let baseline = delivery.observed.as_ref().unwrap_or(&delivery.delivered);
    if *baseline == current {
        return Ok(None);
    }
    if current == Snapshot::Absent {
        if let Ok(before) = text(baseline) {
            // A delivered rules file that is gone is not an edit that removes
            // its rules, and Wenlan does not silently write it back: the
            // person answers a card to put it back or keep it removed.
            let before = rulesync_layers::only_personal(before).unwrap_or_else(|_| before.into());
            let (_, _, diff) = describe_change(&path.display().to_string(), &before, "");
            return Ok(Some(Draft {
                path: path.to_owned(),
                current,
                scope: DraftScope::Rule(Vec::new()),
                diff,
                diff_codes: Vec::new(),
                needs_review: true,
                same_as: None,
            }));
        }
    }
    let (Ok(before), Ok(_)) = (text(baseline), text(&current)) else {
        blocked.insert(path.to_owned(), (Code::RuleEncoding, "The rules file is missing or is not UTF-8. Restore it as a UTF-8 text file and sync again.".into()));
        return Ok(None);
    };
    let has_header = |snapshot: &Snapshot| matches!(snapshot, Snapshot::File { bytes, .. } if std::str::from_utf8(bytes).ok().and_then(cursor_rule_body).is_some());
    if matches!(&delivery.kind, Kind::Rule { target, .. } if target == "cursor")
        && has_header(baseline)
        && !has_header(&current)
    {
        blocked.insert(
            path.to_owned(),
            (
                Code::RuleEncoding,
                "The Cursor rules header changed. Restore the exact Wenlan header and sync again."
                    .into(),
            ),
        );
        return Ok(None);
    }
    // The team part is Wenlan's (UX-RULE-SHARE-3), found by the exact text
    // it delivered. The person's lines after it are read as written above
    // it, so the normal own-edit flow sees them; a changed part is refused
    // and the file left as it is.
    let current = match team_part_in(&delivery.kind, &current) {
        TeamPart::InPlace => current,
        TeamPart::Placed(placed) => placed,
        TeamPart::Damaged => {
            blocked.insert(
                path.to_owned(),
                (
                    Code::SharedRuleChanged,
                    wenlan_core::rulesync_team_part::DAMAGED_TEAM_PART.into(),
                ),
            );
            return Ok(None);
        }
    };
    let Ok(after) = text(&current) else {
        return Ok(None);
    };
    if before.replace("\r\n", "\n") == after.replace("\r\n", "\n") {
        return Ok(None);
    }
    let before_normalized = before.replace("\r\n", "\n");
    let after_normalized = after.replace("\r\n", "\n");
    match rulesync_layers::edits(&before_normalized, &after_normalized) {
        Ok(edits) if edits.is_empty() => (),
        Ok(_) => {
            let answers = crate::rulesync_shared_answers::read(data)?;
            let waiting = answers.waiting.values().any(|item| {
                item.files
                    .iter()
                    .any(|file| file == &path.display().to_string())
            });
            if waiting {
                blocked.insert(path.to_owned(), (Code::SharedRuleNeedsConfirm, "This edit is waiting for you to confirm it. Run `wenlan rules shared-edits` in your own terminal to send or decline it.".into()));
            } else if answers.sent_edits.values().any(|item| {
                item.edit
                    .files
                    .iter()
                    .any(|file| file == &path.display().to_string())
            }) {
                blocked.insert(path.to_owned(), (Code::SharedRulePending, "This edit was sent and is waiting for the team to accept it. Nothing more is needed from you.".into()));
            } else {
                blocked.insert(path.to_owned(), (Code::SharedRulePending, "A shared rule edit is still in this file while its proposal is reviewed. If you no longer have access, copy any edits you want to keep outside the shared section and sync again.".into()));
            }
            return Ok(None);
        }
        Err(_) => {
            blocked.insert(path.to_owned(), (Code::SharedRuleChanged, "The shared section markers changed. Your edits are still in this file. Restore the markers and sync again.".into()));
            return Ok(None);
        }
    }
    let before = rulesync_layers::only_personal(before)?;
    let after = rulesync_layers::only_personal(after)?;
    let changes = match line_changes(&before, &after) {
        Ok(changes) => changes,
        Err(error) => {
            blocked.insert(path.to_owned(), (Code::RuleCompareFailed, format!("Cannot compare the rules edits ({error:#}). Split large changes into smaller edits and sync again.")));
            return Ok(None);
        }
    };
    if changes.is_empty() {
        blocked.insert(path.to_owned(), (Code::MetadataChanged, "The file metadata changed without a rules edit. Check its permissions and sync again.".into()));
        return Ok(None);
    }
    if let Kind::Rule { base, .. } = &delivery.kind {
        if read_when_needed::edits_pointers(base, &before, &changes) {
            blocked.insert(path.to_owned(), (Code::ChangedSinceDelivery, "This line comes from a read-when-needed rule; change it on the Rules page. Your edit is still in the file. Put the line back and sync again.".into()));
            return Ok(None);
        }
    }
    let mut mixed = false;
    // A second edit to the tool's own lines before the first is delivered is
    // read from what was delivered: the file holds both edits. An added line
    // is not read that way, as it could be a rule for every tool.
    let adds_line = changes.iter().any(|change| change.removed.is_empty());
    let edit = undelivered_overlay(manifest, delivery)
        .filter(|_| !adds_line)
        .and_then(|_| rule_line_layers::overlay_since_delivery(delivery, &after))
        .map(rule_line_layers::OverlayEdit::ToolOnly)
        .or_else(|| rule_line_layers::overlay_edit(delivery, &before, &after, &changes));
    let scope = match edit {
        Some(rule_line_layers::OverlayEdit::ToolOnly(overlay)) => DraftScope::Overlay(overlay),
        // A file that drops or changes a shared rule gets the card to keep
        // the tool's own version or put the shared rules back, whatever
        // happened to the tool's own lines.
        Some(rule_line_layers::OverlayEdit::Mixed)
            if rule_line_layers::drops_shared_line(delivery, &before, &after) =>
        {
            mixed = true;
            DraftScope::Rule(changes)
        }
        Some(rule_line_layers::OverlayEdit::Mixed) => {
            blocked.insert(path.to_owned(), (Code::MixedRuleLayers, "This save changes both tool-only and other rules. Your edits are still in the file. Sync each layer separately to keep tool-only rules private.".into()));
            return Ok(None);
        }
        None => DraftScope::Rule(changes),
    };
    let needs_review = mixed
        || matches!(&scope, DraftScope::Rule(changes)
            if delivery.reviewed || changes.iter().any(|change| change.removed.is_empty()));
    let same_as = match &scope {
        DraftScope::Rule(changes) if !mixed => placed_changes(&before, changes),
        _ => None,
    };
    let (_, _, diff) = describe_change(&path.display().to_string(), &before, &after);
    let draft = Draft {
        same_as,
        path: path.to_owned(),
        current,
        scope,
        diff,
        diff_codes: Vec::new(),
        needs_review,
    };
    // An edit taken without a card is tried first, so one that cannot be
    // taken holds its own file and every other tool still syncs.
    if !needs_review {
        if let Err(error) = try_rule_edit(manifest, &draft) {
            blocked.insert(path.to_owned(), (Code::RuleEditHeld, format!("Wenlan could not safely take your last edit to this file ({error:#}). Undo that edit, then run `{SYNC_COMMAND}`.")));
            return Ok(None);
        }
    }
    Ok(Some(draft))
}

/// The tool's own rules with a hand edit that Wenlan recorded but has not
/// delivered yet, when that is all its file changed since delivery.
fn undelivered_overlay(manifest: &Manifest, delivery: &Delivery) -> Option<String> {
    let Kind::Rule { target, .. } = &delivery.kind else {
        return None;
    };
    let seen = rulesync_layers::only_personal(text(delivery.observed.as_ref()?).ok()?).ok()?;
    rule_line_layers::overlay_since_delivery(delivery, &seen).filter(|own| {
        !manifest.master.overrides.contains_key(target)
            && manifest
                .master
                .overlays
                .get(target)
                .map_or("", String::as_str)
                == own
    })
}

/// The tool's own rules with the edit in `draft` taken in.
fn edited_overlay(manifest: &Manifest, path: &Path, overlay: &str) -> Result<String> {
    let delivery = &manifest.delivered[path];
    if undelivered_overlay(manifest, delivery).is_some() {
        // Read from what was delivered, so it already holds the earlier edit.
        return Ok(overlay.to_owned());
    }
    let Kind::Rule {
        target,
        base,
        authored_ends: Some([shared, authored]),
        ..
    } = &delivery.kind
    else {
        unreachable!("an overlay edit has tagged personal layers");
    };
    let previous = rule_line_layers::overlay_source(base, *shared, *authored)
        .context("invalid tool overlay boundary")?;
    let current = manifest
        .master
        .overlays
        .get(target)
        .map_or("", String::as_str);
    merge_rule_text(previous, overlay, current)
}

/// Whether [`record_rule_edit`] can take `draft`, without changing anything.
fn try_rule_edit(manifest: &Manifest, draft: &Draft) -> Result<()> {
    if let DraftScope::Overlay(overlay) = &draft.scope {
        edited_overlay(manifest, &draft.path, overlay)?;
        restore_rules::AuthoredRules::for_tool_edit(manifest, &draft.path, &draft.current)?;
        return Ok(());
    }
    if without_deleted_repeats(manifest, draft).is_some() {
        return Ok(());
    }
    accept_tool_edit(&mut manifest.clone(), draft)
}

fn group_drafts(drafts: &[Draft]) -> Vec<Vec<usize>> {
    let mut grouped: Vec<Vec<usize>> = Vec::new();
    for (index, draft) in drafts.iter().enumerate() {
        let mut group = vec![index];
        grouped.retain(|previous| {
            if previous.iter().any(|other| {
                competing_edits(draft, &drafts[*other]) || same_rule_edit(draft, &drafts[*other])
            }) {
                group.extend(previous);
                false
            } else {
                true
            }
        });
        grouped.push(group);
    }
    grouped
}

/// A delivered rules file that is no longer there ([`inspect_rule`]).
fn removed_rule_file(draft: &Draft) -> bool {
    matches!(draft.scope, DraftScope::Rule(_)) && draft.current == Snapshot::Absent
}

fn removed_rule_file_reason(path: &Path) -> String {
    format!(
        "{} was removed outside Wenlan. Put it back, or keep it removed for this tool.",
        path.display()
    )
}

const LINKED_RULE_FILE_REASON: &str = "This rules file now points to another file elsewhere on your computer. Wenlan does not write through it, so it left both files alone. Put a regular file back here and sync again.";

fn needs_conflict_card(drafts: &[Draft], group: &[usize]) -> bool {
    group.len() > 1 || drafts[group[0]].needs_review
}

fn rule_answer(kind: PullbackKind, action: PullbackAction) -> Result<PullbackAction> {
    match (kind, action) {
        (PullbackKind::Scope, PullbackAction::Dismiss) => Ok(PullbackAction::ToolOnly),
        (PullbackKind::Conflict, PullbackAction::Dismiss) => {
            bail!("This review puts the tool back to the earlier version. Use `revert`.")
        }
        _ => Ok(action),
    }
}

/// A removed file has no rule text to share with the other tools.
fn removed_file_answer(card: &Card, action: PullbackAction) -> Result<()> {
    ensure!(
        card.wire.reason_code != Some(Code::RuleFileRemoved) || action != PullbackAction::AllTools,
        "This file was removed outside Wenlan. Use `revert` to put it back or `tool-only` to keep it removed."
    );
    Ok(())
}

fn rule_review_code(action: PullbackAction) -> Code {
    match action {
        PullbackAction::AllTools => Code::ShareRule,
        PullbackAction::ToolOnly | PullbackAction::Dismiss => Code::KeepRule,
        PullbackAction::Revert => Code::RestoreReview,
    }
}

/// Whether two tools' rules files, both waiting for an answer, got the very
/// same lines out and in, under the same headings.
fn same_rule_edit(first: &Draft, second: &Draft) -> bool {
    first.needs_review
        && second.needs_review
        && first.same_as.is_some()
        && first.same_as == second.same_as
}

fn competing_edits(first: &Draft, second: &Draft) -> bool {
    let (first, second) = match (&first.scope, &second.scope) {
        (DraftScope::PersonalFile(first), DraftScope::PersonalFile(second)) => {
            return !first.destinations.is_disjoint(&second.destinations);
        }
        (DraftScope::Rule(first), DraftScope::Rule(second)) => (first, second),
        _ => return false,
    };
    first.iter().any(|change| {
        second.iter().any(|other| {
            change.added != other.added
                && change
                    .removed
                    .iter()
                    .any(|line| !line.trim().is_empty() && other.removed.contains(line))
        })
    })
}

// Scope pullback changes only the in-memory Wenlan state. The caller saves
// that state under the setup lock. Delivery is handled separately.
fn record_scope_review(manifest: &mut Manifest, draft: &Draft) -> Result<()> {
    let delivery = &manifest.delivered[&draft.path];
    let before = rulesync_layers::only_personal(text(
        delivery.observed.as_ref().unwrap_or(&delivery.delivered),
    )?)?;
    let after = rulesync_layers::only_personal(text(&draft.current)?)?;
    let id = fingerprint(&(&draft.path, &before, &after))?;
    // The person put the old words back in the tool: nothing is left to ask,
    // and the tool reads the shared rules again.
    let Kind::Rule { target, base, .. } = &delivery.kind else {
        bail!("a scope review belongs to a rules file");
    };
    let shared = rulesync_layers::only_personal(base)?;
    let put_back = same_rule_lines(&after, &shared);
    let target = target.clone();
    accept_tool_edit(manifest, draft)?;
    if put_back {
        manifest.master.overrides.remove(&target);
        manifest
            .scope_reviews
            .retain(|_, review| review.path != draft.path);
        manifest.scope_review_heads.remove(&draft.path);
        return Ok(());
    }
    manifest
        .scope_review_heads
        .insert(draft.path.clone(), id.clone());
    manifest
        .scope_reviews
        .entry(id.clone())
        .or_insert_with(|| ScopeReview {
            path: draft.path.clone(),
            before,
            after,
            asks_to_keep: true,
            card: PullbackCard {
                id,
                files: vec![draft.path.display().to_string()],
                diff: draft.diff.clone(),
                reason: "Kept for this tool. Share across tools?".into(),
                kind: PullbackKind::Scope,
                reason_code: Some(Code::ScopeEdit),
                diff_codes: Vec::new(),
                leaves_shared: Vec::new(),
                empties_shared: Vec::new(),
                changes_own_lines: Vec::new(),
                only_in_its_tool: Vec::new(),
                removed: Vec::new(),
            },
        });
    Ok(())
}

fn record_rule_edit(setup: &Setup, manifest: &mut Manifest, draft: &Draft) -> Result<()> {
    let DraftScope::Overlay(overlay) = &draft.scope else {
        if let Some((target, overlay)) = without_deleted_repeats(manifest, draft) {
            // The person deleted a tool's own copy of a shared rule: the
            // deletion is taken (the shared rule stays) with no question,
            // into rule history.
            tracing::info!(
                tool = %target,
                "[rules] a copy of a shared rule was deleted from a tool's file; the shared rule stays"
            );
            let before = manifest.clone();
            if let Some(kept) = manifest.kept_shared_duplicates.get_mut(&target) {
                rulesync_layers::retain_kept_shared_duplicate_keys(kept, &overlay);
            }
            manifest.master.overlays.insert(target.clone(), overlay);
            manifest
                .delivered
                .get_mut(&draft.path)
                .expect("managed rule")
                .observe(draft.current.clone());
            return personal_rules::checkpoint_master_change_with_origin(
                setup,
                manifest,
                before,
                personal_rules::MasterChangeOrigin::ToolEdit(&target),
            );
        }
        return record_scope_review(manifest, draft);
    };
    let Kind::Rule { target, .. } = &manifest.delivered[&draft.path].kind else {
        unreachable!("an overlay edit has tagged personal layers");
    };
    let target = target.clone();
    let overlay = edited_overlay(manifest, &draft.path, overlay)?;
    let authored =
        restore_rules::AuthoredRules::for_tool_edit(manifest, &draft.path, &draft.current)?;
    let before = manifest.clone();
    if let Some(kept) = manifest.kept_shared_duplicates.get_mut(&target) {
        rulesync_layers::retain_kept_shared_duplicate_keys(kept, &overlay);
    }
    manifest.master.overlays.insert(target.clone(), overlay);
    manifest
        .delivered
        .get_mut(&draft.path)
        .expect("managed rule")
        .observe(draft.current.clone());
    if let Some(authored) = authored {
        manifest.authored_rules.insert(draft.path.clone(), authored);
    }
    personal_rules::checkpoint_master_change_with_origin(
        setup,
        manifest,
        before,
        personal_rules::MasterChangeOrigin::ToolEdit(&target),
    )
}

/// When a tool file's edit only deletes lines that are, word for word,
/// shared rules the tool's own rules also held: that tool and its own rules
/// without those copies (the last copy of each line goes first).
fn without_deleted_repeats(manifest: &Manifest, draft: &Draft) -> Option<(String, String)> {
    let DraftScope::Rule(changes) = &draft.scope else {
        return None;
    };
    let Kind::Rule { target, .. } = &manifest.delivered.get(&draft.path)?.kind else {
        return None;
    };
    let overlay = manifest.master.overlays.get(target)?;
    let removed: Vec<&String> = changes
        .iter()
        .flat_map(|change| &change.removed)
        .filter(|line| !line.trim().is_empty())
        .collect();
    if removed.is_empty()
        || changes
            .iter()
            .flat_map(|change| &change.added)
            .any(|line| !line.trim().is_empty())
    {
        return None;
    }
    let mut lines: Vec<&str> = overlay.split_inclusive('\n').collect();
    for line in removed {
        if !rulesync_layers::is_exact_shared_rule_line(&manifest.master.shared, line) {
            return None;
        }
        let at = lines
            .iter()
            .rposition(|held| held.trim_end() == line.trim_end())?;
        lines.remove(at);
    }
    Some((target.clone(), lines.concat()))
}

const TOOL_ONLY_MOVES_LINES: &str =
    " Your added lines move below the shared rules in this file. No line is removed.";

/// Whether answering "Keep in <tool> only" for this draft rewrites the file
/// with the added lines below the shared rules. The tool's own lines always
/// sit after the shared ones, so lines placed above or between them move.
fn tool_only_moves_lines(manifest: &Manifest, draft: &Draft, home: &Path) -> bool {
    let mut trial = manifest.clone();
    if accept_tool_edit(&mut trial, draft).is_err() {
        return false;
    }
    let Some(Kind::Rule { target, .. }) = trial.delivered.get(&draft.path).map(|d| &d.kind) else {
        return false;
    };
    let folded = materialize_tool_overrides(&trial.master, home);
    if folded.overrides.contains_key(target) {
        return false;
    }
    match (
        trial
            .master
            .rule_text(target, crate::skill_grow::AUTHORED_ONLY, home),
        folded.rule_text(target, crate::skill_grow::AUTHORED_ONLY, home),
    ) {
        (Ok(written), Ok(rendered)) => written != rendered,
        _ => false,
    }
}

/// Fold a tool-only override into its overlay when the overlay keeps every
/// line of the effective text word for word. The tool's own lines then sit
/// after the shared ones. An override that changes or drops a shared line
/// cannot be a layer and stays intact.
fn materialize_tool_overrides(master: &PersonalMaster, home: &Path) -> PersonalMaster {
    // Every saved line, headings and spacing included, must survive the fold:
    // the person's edit is never thrown away. Whether spacing or a heading
    // leaves the shared rules is decided apart, in `leaves_shared_rules`.
    fn sorted_lines(text: &str) -> Vec<&str> {
        let mut lines: Vec<_> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        lines.sort_unstable();
        lines
    }
    let mut normalized = master.clone();
    for (tool, local) in &master.overrides {
        let Ok(effective) = normalized.rule_text(tool, crate::skill_grow::AUTHORED_ONLY, home)
        else {
            continue;
        };
        let Ok(overlay) = normalized.authored_overlay(tool, &local.base, &effective) else {
            continue;
        };
        let mut candidate = normalized.clone();
        candidate.overlays.insert(tool.clone(), overlay);
        candidate.overrides.remove(tool);
        if candidate
            .rule_text(tool, crate::skill_grow::AUTHORED_ONLY, home)
            .is_ok_and(|text| sorted_lines(&text) == sorted_lines(&effective))
        {
            normalized = candidate;
        }
    }
    normalized
}

fn materialize_confirmed_tool_overrides(manifest: &Manifest, home: &Path) -> PersonalMaster {
    let mut master = manifest.master.clone();
    let mut pending = BTreeMap::new();
    for review in manifest.current_scope_reviews() {
        if let Some(target) = PERSONAL_TARGETS
            .iter()
            .find(|target| review.path == Path::new(target.rules.destination))
        {
            if let Some(value) = master.overrides.remove(target.id) {
                pending.insert(target.id.to_owned(), value);
            }
        }
    }
    let mut normalized = materialize_tool_overrides(&master, home);
    normalized.overrides.extend(pending);
    normalized
}

/// Share a tool's edit with every tool, unless that would empty the shared
/// rules that still hold some.
fn promote_keeping_rules(
    master: &mut PersonalMaster,
    target: &str,
    before: &str,
    after: &str,
) -> Result<()> {
    let mut promoted = master.clone();
    promoted.promote_tool_edit(target, before, after)?;
    ensure!(
        holds_rules(&promoted.shared) || !holds_rules(&master.shared),
        "{}",
        wenlan_types::personal_rules::refusal::all_tools_would_empty(
            personal_target(target).map_or(target, |item| item.tool.display_name())
        )
    );
    *master = promoted;
    Ok(())
}

/// Whether the text holds a line other than blanks and bare headings.
fn holds_rules(text: &str) -> bool {
    text.lines().map(str::trim).any(|line| {
        let rest = line.trim_start_matches('#');
        !line.is_empty()
            && !(rest.len() < line.len()
                && (rest.is_empty() || rest.starts_with(char::is_whitespace)))
    })
}

/// What each answer to a rule edit would do: whether keeping it in its tool
/// releases the file, and whether using it in all tools empties the shared
/// rules. `None` when the edit isn't a managed rule file's.
fn rule_outcome(
    manifest: &Manifest,
    home: &Path,
    path: &Path,
    keep: impl FnOnce(&mut Manifest) -> Result<()>,
    before: &str,
    after: &str,
) -> Option<(bool, bool)> {
    if !manifest.adopted {
        return None;
    }
    let Some(Kind::Rule { target, .. }) = manifest.delivered.get(path).map(|d| &d.kind) else {
        return None;
    };
    let mut kept = manifest.clone();
    keep(&mut kept).ok()?;
    // An override that only differs in spacing or headings stays an override
    // without leaving the shared rules.
    let leaves = materialize_confirmed_tool_overrides(&kept, home)
        .overrides
        .get(target)
        .is_some_and(|local| leaves_shared_rules(&kept.master.shared, local));
    let mut promoted = manifest.master.clone();
    let empties = promoted.promote_tool_edit(target, before, after).is_ok()
        && holds_rules(&manifest.master.shared)
        && !holds_rules(&promoted.shared);
    Some((leaves, empties))
}

fn draft_outcome(manifest: &Manifest, home: &Path, draft: &Draft) -> Option<(bool, bool)> {
    let delivery = manifest.delivered.get(&draft.path)?;
    let before = rulesync_layers::only_personal(
        text(delivery.observed.as_ref().unwrap_or(&delivery.delivered)).ok()?,
    )
    .ok()?;
    let after = rulesync_layers::only_personal(text(&draft.current).ok()?).ok()?;
    rule_outcome(
        manifest,
        home,
        &draft.path,
        |kept| accept_tool_edit(kept, draft),
        &before,
        &after,
    )
}

/// Whether two tools got the very same rule edit, and nothing else of theirs
/// waits: one answer then does the same in both (UX-SKILL-55).
fn same_scope_edit(manifest: &Manifest, first: &ScopeReview, second: &ScopeReview) -> bool {
    let changes = |review: &ScopeReview| {
        let Kind::Rule { base, .. } = &manifest.delivered.get(&review.path)?.kind else {
            return None;
        };
        let only_this = review.asks_to_keep
            && rulesync_layers::only_personal(base).ok()?.as_str() == review.before;
        let changes = line_changes(&review.before, &review.after).ok()?;
        placed_changes(&review.before, &changes).filter(|_| only_this)
    };
    changes(first).is_some_and(|first| Some(first) == changes(second))
}

/// The waiting scope reviews, the same edit made in several tools together.
fn scope_groups(
    manifest: &Manifest,
    shown: impl Fn(&ScopeReview) -> bool,
) -> Vec<Vec<&ScopeReview>> {
    let mut groups: Vec<Vec<&ScopeReview>> = Vec::new();
    for review in manifest.current_scope_reviews().filter(|one| shown(one)) {
        match groups
            .iter_mut()
            .find(|group| same_scope_edit(manifest, group[0], review))
        {
            Some(group) => group.push(review),
            None => groups.push(vec![review]),
        }
    }
    groups
}

/// Names exactly the reviews on a card, so an answer reaches no tool the
/// person was not shown.
fn scope_card_id(group: &[&ScopeReview]) -> Result<String> {
    match group {
        [only] => Ok(only.card.id.clone()),
        _ => fingerprint(&group.iter().map(|one| &one.card.id).collect::<Vec<_>>()),
    }
}

/// The reviews the card with this id shows; empty for any other card.
fn scope_reviews_on_card(manifest: &Manifest, id: &str) -> Result<Vec<ScopeReview>> {
    if let Some(review) = manifest.scope_reviews.get(id) {
        ensure!(
            manifest.is_current_scope_review(review),
            "the proposal is no longer current"
        );
        return Ok(vec![review.clone()]);
    }
    // A tool the list held back is not on the card, so every part of a group
    // is tried. A group has at most one review for each tool.
    for group in scope_groups(manifest, |_| true) {
        for part in 1..1_u32 << group.len() {
            let part: Vec<&ScopeReview> = group
                .iter()
                .enumerate()
                .filter(|(index, _)| part >> index & 1 == 1)
                .map(|(_, review)| *review)
                .collect();
            if part.len() > 1 && scope_card_id(&part)? == id {
                return Ok(part.into_iter().cloned().collect());
            }
        }
    }
    Ok(Vec::new())
}

/// The waiting scope cards, one for the same edit made in several tools.
fn scope_cards(
    manifest: &Manifest,
    home: &Path,
    shown: impl Fn(&ScopeReview) -> bool,
) -> Result<Vec<PullbackCard>> {
    scope_groups(manifest, shown)
        .into_iter()
        .map(|group| {
            let mut card = scope_card(manifest, home, group[0]);
            card.id = scope_card_id(&group)?;
            for other in &group[1..] {
                let other = scope_card(manifest, home, other);
                card.files.extend(other.files);
                card.leaves_shared.extend(other.leaves_shared);
                card.empties_shared.extend(other.empties_shared);
            }
            Ok(card)
        })
        .collect()
}

/// A scope card as the person sees it, with what its answers would do.
fn scope_card(manifest: &Manifest, home: &Path, review: &ScopeReview) -> PullbackCard {
    let mut card = review.wire();
    let outcome = rule_outcome(
        manifest,
        home,
        &review.path,
        |kept| {
            kept.scope_reviews
                .retain(|_, other| other.path != review.path);
            kept.scope_review_heads.remove(&review.path);
            Ok(())
        },
        &review.before,
        &review.after,
    );
    if let Some((leaves, empties)) = outcome {
        let file = review.path.display().to_string();
        if leaves {
            card.leaves_shared.push(file.clone());
        }
        if empties {
            card.empties_shared.push(file);
        }
    }
    card
}

/// The tool's rules text before and after a draft's edit.
fn rule_edit_texts(manifest: &Manifest, draft: &Draft) -> Result<(String, String)> {
    let delivery = &manifest.delivered[&draft.path];
    Ok((
        rulesync_layers::only_personal(text(
            delivery.observed.as_ref().unwrap_or(&delivery.delivered),
        )?)?,
        rulesync_layers::only_personal(text(&draft.current)?)?,
    ))
}

/// Which lines in the tool's file the person wrote, once this edit is shared.
fn scope_authored(
    root: &FileRoot,
    manifest: &Manifest,
    scope: &ScopeReview,
    action: PullbackAction,
) -> Result<Option<restore_rules::AuthoredRules>> {
    let Some(delivery) = manifest.delivered.get(&scope.path) else {
        return Ok(None);
    };
    let expected = delivery.observed.as_ref().unwrap_or(&delivery.delivered);
    // A file edited again is refused with its own reason by the answer.
    if action != PullbackAction::AllTools
        || read_rule(root, &scope.path, Some(&delivery.kind))? != *expected
    {
        return Ok(None);
    }
    restore_rules::AuthoredRules::for_review(
        manifest,
        &scope.path,
        expected,
        &scope.before,
        &scope.after,
    )
}

/// Ends the question about a tool's rewording that the shared rules now hold,
/// because the same words came from another tool: there is nothing to share.
fn settle_shared_scope_reviews(root: &FileRoot, manifest: &mut Manifest) {
    let shared: BTreeSet<&str> = manifest.master.shared.lines().map(str::trim_end).collect();
    let settled: Vec<ScopeReview> = manifest
        .current_scope_reviews()
        .filter(|review| {
            let Ok(changes) = line_changes(&review.before, &review.after) else {
                return false;
            };
            let held = |line: &String| shared.contains(line.trim_end());
            let says = |line: &&String| !line.trim().is_empty();
            let mut added = changes.iter().flat_map(|one| &one.added).filter(says);
            let mut removed = changes.iter().flat_map(|one| &one.removed).filter(says);
            // Also not when a tool's own lines still hold what it removed:
            // settling would put that line back in its file.
            let own = |line: &String| {
                let mut overlays = manifest.master.overlays.values();
                overlays.any(|text| text.lines().any(|own| own.trim_end() == line.trim_end()))
            };
            added.clone().next().is_some()
                && added.all(held)
                && !removed.any(|line| held(line) || own(line))
        })
        .cloned()
        .collect();
    for review in settled {
        // One whose file changed again keeps its question.
        let mut next = manifest.clone();
        if answer_scope_review(root, &mut next, &review, PullbackAction::AllTools, false).is_ok() {
            *manifest = next;
        }
    }
}

/// The answer to one tool's scope card. `share` is false for the other tools
/// that made the same edit: the first one already put it in the shared rules.
fn answer_scope_review(
    root: &FileRoot,
    manifest: &mut Manifest,
    scope: &ScopeReview,
    action: PullbackAction,
    share: bool,
) -> Result<()> {
    let live = root.read(&scope.path, false)?;
    // Its file was removed: the removal card is answered first, and
    // keeping it removed drops this card.
    ensure!(
        live != Snapshot::Absent,
        "This file was removed outside Wenlan. Answer that card first with `{TO_REVIEW_COMMAND}`."
    );
    ensure!(!snapshot_has_credentials(&live), CREDENTIAL_FILE_REASON);
    if action == PullbackAction::AllTools {
        let delivery = manifest
            .delivered
            .get(&scope.path)
            .context("file is no longer managed")?;
        let expected = delivery.observed.as_ref().unwrap_or(&delivery.delivered);
        ensure!(
            read_rule(root, &scope.path, Some(&delivery.kind))? == *expected,
            "the tool edited this file again. Run {SYNC_COMMAND}"
        );
        let Kind::Rule {
            target,
            base,
            source,
            ..
        } = &delivery.kind
        else {
            bail!("the proposal no longer belongs to a managed rule");
        };
        if share {
            let new =
                rule_line_share::without_shared_already(manifest, &scope.before, &scope.after);
            promote_keeping_rules(&mut manifest.master, target, &scope.before, &new)?;
        }
        // Pullback kept the reviewed edit locally. Once it is
        // shared, remove only that edit from the local override.
        let local = current_rule_source(&manifest.master, target, base, source)?;
        let previous = merge_rule_text(&scope.after, &scope.before, &local)?;
        if previous == *base {
            manifest.master.overrides.remove(target);
        } else {
            manifest.master.overrides.insert(
                target.clone(),
                LocalText {
                    base: base.clone(),
                    edited: previous,
                },
            );
        }
        let expected = expected.clone();
        let delivery = manifest
            .delivered
            .get_mut(&scope.path)
            .expect("managed rule");
        delivery.observe(expected);
        delivery.reviewed = true;
    } else if action == PullbackAction::Revert {
        // Put the shared rules back: drop the tool's version, and the
        // next sync writes the file from the shared rules again.
        let delivery = manifest
            .delivered
            .get(&scope.path)
            .context("file is no longer managed")?;
        let expected = delivery
            .observed
            .as_ref()
            .unwrap_or(&delivery.delivered)
            .clone();
        ensure!(
            read_rule(root, &scope.path, Some(&delivery.kind))? == expected,
            "the tool edited this file again. Run {SYNC_COMMAND}"
        );
        let Kind::Rule { target, .. } = &delivery.kind else {
            bail!("the proposal no longer belongs to a managed rule");
        };
        let target = target.clone();
        manifest.master.overrides.remove(&target);
        manifest
            .delivered
            .get_mut(&scope.path)
            .expect("managed rule")
            .observe(expected);
    }
    manifest
        .scope_reviews
        .retain(|_, review| review.path != scope.path);
    manifest.scope_review_heads.remove(&scope.path);
    Ok(())
}

/// A tool's own version that drops or changes a shared rule can't be a layer
/// on top of the shared rules, so that tool keeps its own rule file: Wenlan
/// stops writing it, shared changes still reach every other tool, and a card
/// open on the file goes with it. Using the shared rules again in that tool
/// takes the file back; a full Bring in skips it. A version
/// whose scope card is still waiting stays until that card is answered. A
/// card saved by 0.22.10 doesn't hold it: that build had already kept the
/// edit for the tool, so the tool keeps its own rule file and the card goes.
fn release_kept_versions(manifest: &mut Manifest) {
    if !manifest.adopted {
        return;
    }
    let waiting: BTreeSet<PathBuf> = manifest
        .current_scope_reviews()
        .filter(|review| review.asks_to_keep)
        .map(|review| review.path.clone())
        .collect();
    // A version that differs only in spacing or headings stays the tool's
    // override, as saved; it doesn't leave the shared rules.
    let kept: Vec<String> = manifest
        .master
        .overrides
        .iter()
        .filter(|(_, local)| leaves_shared_rules(&manifest.master.shared, local))
        .map(|(tool, _)| tool.clone())
        .collect();
    for tool in kept {
        let paths: Vec<PathBuf> = manifest
            .delivered
            .iter()
            .filter(|(_, delivery)| {
                matches!(&delivery.kind, Kind::Rule { target, .. } if *target == tool)
            })
            .map(|(path, _)| path.clone())
            .collect();
        if paths.iter().any(|path| waiting.contains(path)) {
            continue;
        }
        manifest.master.overrides.remove(&tool);
        manifest.master.overlays.remove(&tool);
        manifest.master.unenrolled_overlays.remove(&tool);
        manifest.kept_written_parts.remove(&tool);
        if let Some(part) = paths
            .iter()
            .find_map(|path| written_part(&manifest.delivered[path].kind))
        {
            manifest.kept_written_parts.insert(tool.clone(), part);
        }
        manifest.master.kept_own_rule_files.insert(tool);
        for path in paths {
            manifest.delivered.remove(&path);
            manifest.authored_rules.remove(&path);
            manifest.shared_rule_proposals.remove(&path);
            manifest.delivery_issues.remove(&path);
            manifest.scope_review_heads.remove(&path);
            manifest
                .scope_reviews
                .retain(|_, review| review.path != path);
        }
    }
}

/// Whether a tool's own version drops or changes a shared rule line it was
/// edited from. Spacing and bare headings alone do not count.
fn leaves_shared_rules(shared: &str, local: &LocalText) -> bool {
    let line_set = |text: &str| -> BTreeSet<String> {
        text.lines()
            .filter_map(rule_line_layers::rule_line)
            .map(str::to_owned)
            .collect()
    };
    let base = line_set(&local.base);
    let edited = line_set(&local.edited);
    line_set(shared)
        .iter()
        .any(|line| base.contains(line) && !edited.contains(line))
}

/// A tool's own version that differs from what it was edited from only in
/// spacing never blocks a rule change. When a change edits or removes the
/// line it sits on, the tool gets the new shared text instead. A version that
/// also adds, drops or changes a rule line is never dropped here: its text is
/// the person's. A tool whose card is still waiting keeps its edit; that card
/// names the clash.
fn drop_spacing_overrides_in_the_way(
    master: &mut PersonalMaster,
    home: &Path,
    waiting: &BTreeSet<&str>,
) {
    // Headings and the order of lines are the person's text too, so only
    // spacing around a line and blank lines are ignored.
    fn lines(text: &str) -> Vec<&str> {
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect()
    }
    let in_the_way: Vec<String> = master
        .overrides
        .iter()
        .filter(|(tool, local)| {
            !waiting.contains(tool.as_str())
                && lines(&local.base) == lines(&local.edited)
                && master
                    .rule_text(tool, crate::skill_grow::AUTHORED_ONLY, home)
                    .is_err()
        })
        .map(|(tool, _)| tool.clone())
        .collect();
    for tool in in_the_way {
        master.overrides.remove(&tool);
    }
}

/// An older version (0.22.10) kept a tool's own version of a shared rule as
/// an override that blocked every later shared change. On load, such a tool
/// keeps its own rule file as it would now. An override that still folds into
/// a layer is left for the next review, as before.
fn release_saved_kept_versions(manifest: &mut Manifest, home: &Path) {
    if manifest.master.overrides.is_empty() {
        return;
    }
    let folded = materialize_confirmed_tool_overrides(manifest, home);
    let foldable: BTreeMap<String, LocalText> = manifest
        .master
        .overrides
        .iter()
        .filter(|(tool, _)| !folded.overrides.contains_key(*tool))
        .map(|(tool, local)| (tool.clone(), local.clone()))
        .collect();
    manifest
        .master
        .overrides
        .retain(|tool, _| !foldable.contains_key(tool));
    release_kept_versions(manifest);
    manifest.master.overrides.extend(foldable);
}

fn accept_tool_edit(manifest: &mut Manifest, draft: &Draft) -> Result<()> {
    let authored = match manifest.delivered.get(&draft.path).map(|entry| &entry.kind) {
        Some(Kind::Rule { .. }) => {
            restore_rules::AuthoredRules::for_tool_edit(manifest, &draft.path, &draft.current)?
        }
        _ => None,
    };
    let delivery = manifest
        .delivered
        .get_mut(&draft.path)
        .context("missing managed file")?;
    let Kind::Rule {
        target,
        source,
        base,
        ..
    } = &delivery.kind
    else {
        bail!("a skill proposal must be resolved in the skill's source");
    };
    let baseline = delivery.observed.as_ref().unwrap_or(&delivery.delivered);
    let previous = current_rule_source(&manifest.master, target, base, source)?;
    let before = rulesync_layers::only_personal(text(baseline)?)?;
    let after = rulesync_layers::only_personal(text(&draft.current)?)?;
    // A renderer can trim edge newlines or normalize line endings. When the
    // source and the delivery still have the same rule lines, accept the edit
    // against what the tool saw without merging those formatting differences.
    let edited = if same_rule_lines(&before, &previous) {
        after
    } else {
        merge_rule_text(&before, &after, &previous)?
    };
    if let Some(kept) = manifest.kept_shared_duplicates.get_mut(target) {
        rulesync_layers::retain_kept_shared_duplicate_keys(kept, &edited);
    }
    manifest.master.overrides.insert(
        target.clone(),
        LocalText {
            base: base.clone(),
            edited,
        },
    );
    delivery.observe(draft.current.clone());
    if let Some(authored) = authored {
        manifest.authored_rules.insert(draft.path.clone(), authored);
    }
    Ok(())
}

fn current_rule_source(
    master: &PersonalMaster,
    target: &str,
    base: &str,
    source: &str,
) -> Result<String> {
    match master.overrides.get(target) {
        Some(local) => wenlan_core::rulesync_personal::merge_tool_version(local, base),
        None => Ok(source.to_owned()),
    }
}

pub(crate) fn report(message: &str) -> RulesSyncReport {
    RulesSyncReport {
        written: Vec::new(),
        blocked: Vec::new(),
        blocked_codes: Vec::new(),
        notice_codes: Vec::new(),
        kept_in_place: Vec::new(),
        proposals: Vec::new(),
        message: message.into(),
        bring_in_undo_id: None,
        left_as_edited: Vec::new(),
    }
}

pub(crate) fn block_path(result: &mut RulesSyncReport, path: &Path, code: Code, message: String) {
    let notice = adoption_tool(path).map_or_else(
        || code.into(),
        |tool| RulesSetupNotice::for_tool(code, &tool.name),
    );
    let prefix = format!("{}:", path.display());
    let shared = |code| {
        matches!(
            code,
            Code::SharedRuleChanged | Code::SharedRuleNeedsConfirm | Code::SharedRulePending
        )
    };
    if shared(code) {
        if let Some(index) = result
            .blocked
            .iter()
            .zip(&result.blocked_codes)
            .position(|(line, existing)| line.starts_with(&prefix) && shared(existing.code))
        {
            if result.blocked_codes[index].code != Code::SharedRuleChanged {
                result.blocked[index] = message;
                result.blocked_codes[index] = notice;
            }
            return;
        }
    }
    result.block(notice, message);
}

/// The tools a skill of the person's is delivered to, by target id: those
/// Wenlan writes a rule file for, and those holding a skill the person
/// brought in. A tool that keeps its own rule file and holds no such skill
/// gets none, so nothing of the person's replaces a team skill there.
fn skill_delivery_targets(manifest: &Manifest) -> BTreeSet<String> {
    let mut targets: BTreeSet<_> = manifest
        .active_deliveries()
        .filter_map(|(_, delivery)| match &delivery.kind {
            Kind::Rule { target, .. } => Some(target.clone()),
            _ => None,
        })
        .collect();
    targets.extend(manifest.master.overlays.keys().cloned());
    targets.extend(
        manifest
            .master
            .skills
            .iter()
            .flat_map(|skill| skill.targets.iter().cloned()),
    );
    targets
}

fn append_skipped_tools(report: &mut RulesSyncReport, skipped: &[String]) {
    for note in skipped {
        report.message.push('\n');
        report.message.push_str(note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shape a walk on a real setup found: rulesync returned the skill
    /// without the blank line after the front matter, so no copy matched the
    /// original.
    #[test]
    fn ux_skill_42_a_copy_keeps_the_blank_line_after_the_front_matter() {
        let source = "---\nname: walk-note\ndescription: Write a two-line note about what a test walk checked.\n---\n\nWrite two short lines: what was checked, and the result.\n";
        let rendered = source.replace("---\n\nWrite", "---\nWrite");
        let entry = PathBuf::from("SKILL.md");
        let folder = Path::new("skills/walk-note");
        let files = SkillFiles::from([(entry.clone(), source.as_bytes().to_vec())]);
        let render = |markup: &str| {
            let output = SkillFiles::from([(folder.join(&entry), markup.as_bytes().to_vec())]);
            rendered_personal_skill(folder, &files, &output).unwrap()[&entry].clone()
        };
        assert_eq!(render(&rendered), source.as_bytes());
        // Any other difference is the renderer's to make.
        let changed = rendered.replace("two short lines", "three short lines");
        assert_eq!(render(&changed), changed.as_bytes());
        assert_eq!(
            preserve_rendered_frontmatter_and_source_body(
                b"No front matter.\n\nBody.\n",
                b"No front matter.\nBody.\n"
            ),
            None
        );
    }

    /// The walk on a real setup: an edit made in Claude Code (folded
    /// description, no blank line) went to Cursor, whose copy has a flat
    /// description and a blank line after the front matter. Cursor keeps its
    /// blank line and gets the edit; an unchanged copy without a blank line is
    /// not rewritten to gain one.
    #[test]
    fn ux_skill_42_a_tool_copy_keeps_its_own_blank_lines_after_the_front_matter() {
        let entry = Path::new("SKILL.md");
        let rendered = b"---\nname: walk-note\ndescription: Write a note.\n---\nWrite two lines.\nWalk check.\n";
        let cursor = b"---\nname: walk-note\ndescription: Write a note.\n---\n\nWrite two lines.\n";
        assert_eq!(
            keep_tool_blank_lines(entry, rendered, cursor),
            b"---\nname: walk-note\ndescription: Write a note.\n---\n\nWrite two lines.\nWalk check.\n"
        );
        let with_blank =
            b"---\nname: walk-note\ndescription: Write a note.\n---\n\nWrite two lines.\n";
        let without_blank =
            b"---\nname: walk-note\ndescription: Write a note.\n---\nWrite two lines.\n";
        assert_eq!(
            keep_tool_blank_lines(entry, with_blank, without_blank),
            without_blank
        );
        // Front matter changes still reach the copy.
        let renamed = b"---\nname: walk-note\ndescription: A new note.\n---\nWrite two lines.\n";
        assert_eq!(
            keep_tool_blank_lines(entry, renamed, cursor),
            b"---\nname: walk-note\ndescription: A new note.\n---\n\nWrite two lines.\n"
        );
        // Only SKILL.md, and only text with front matter.
        assert_eq!(
            keep_tool_blank_lines(Path::new("notes.md"), rendered, cursor),
            rendered
        );
        assert_eq!(keep_tool_blank_lines(entry, b"Body.\n", cursor), b"Body.\n");
    }

    #[test]
    fn legacy_delivery_checks_shared_text_after_codex_header() {
        let header = "<!-- Managed by Wenlan. Use wenlan rules status --sync to collect local edits. -->\n\n";
        assert!(legacy_delivery_matches(
            &format!("{header}Shared\nOverlay\n"),
            "Shared\nOverlay\n",
            "codexcli"
        ));
        assert!(legacy_delivery_matches(
            "Shared\nOverlay\n\n## How I work\n\n- line\n",
            "Shared\nOverlay\n",
            "geminicli"
        ));
        assert!(!legacy_delivery_matches(
            &format!("{header}Changed\nOverlay\n"),
            "Shared\nOverlay\n",
            "codexcli"
        ));
    }

    #[test]
    fn legacy_delivery_with_a_removed_trailing_shared_rule_needs_sync() {
        assert!(!legacy_delivery_matches(
            "Keep\nRemoved\n",
            "Keep\n",
            "claudecode"
        ));
        assert!(!legacy_delivery_matches(
            "Keep\nRemoved\nOverlay\n",
            "Keep\nOverlay\n",
            "geminicli"
        ));
    }

    #[test]
    fn nested_tool_folder_wins_over_parent() {
        assert_eq!(
            tool_for_path(Path::new(".gemini/GEMINI.md")).unwrap().id,
            "geminicli"
        );
        assert_eq!(
            tool_for_path(Path::new(".gemini/config/GEMINI.md"))
                .unwrap()
                .id,
            "antigravity-ide"
        );
    }

    #[test]
    fn legacy_manifest_status_checks_recorded_shared_text() {
        let f = Fixture::new();
        f.adopt_from_plan();
        f.sync_with("");
        let mut manifest = f.setup.load().unwrap().unwrap();
        for delivery in manifest.delivered.values_mut() {
            if let Kind::Rule {
                target,
                base,
                authored_ends,
                ..
            } = &mut delivery.kind
            {
                *authored_ends = None;
                let header = "<!-- Managed by Wenlan. Use wenlan rules status --sync to collect local edits. -->\n\n";
                if target == "codexcli" && !base.starts_with(header) {
                    *base = format!("{header}{base}");
                }
            }
        }
        f.setup.save(&manifest).unwrap();
        let status = f.setup.status().unwrap();
        assert!(status.in_sync, "{status:?}");
        assert!(!status
            .notes
            .iter()
            .any(|note| note.contains("not delivered to every managed tool")));
        let rule = manifest
            .delivered
            .values_mut()
            .find_map(|delivery| match &mut delivery.kind {
                Kind::Rule { base, .. } => Some(base),
                _ => None,
            })
            .unwrap();
        *rule = "Different rules.\n".into();
        f.setup.save(&manifest).unwrap();
        assert!(!f.setup.status().unwrap().in_sync);
    }

    #[test]
    fn status_counts_gemini_and_antigravity_deliveries_separately() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".gemini/config")).unwrap();
        f.write(".gemini/GEMINI.md", "- Gemini instruction.\n");
        f.write(
            ".gemini/config/GEMINI.md",
            "- Antigravity instruction.\n- Another instruction.\n",
        );
        f.adopt_from_plan();
        f.sync_with("");
        let status = f.setup.status().unwrap();
        let gemini = status
            .tools
            .iter()
            .find(|row| row.tool.id == "gemini-cli")
            .unwrap();
        let antigravity = status
            .tools
            .iter()
            .find(|row| row.tool.id == "antigravity")
            .unwrap();
        assert_eq!(gemini.state, RulesToolState::UpToDate);
        assert_eq!(antigravity.state, RulesToolState::UpToDate);
        let manifest = f.setup.load().unwrap().unwrap();
        for (path, row) in [
            (".gemini/GEMINI.md", gemini),
            (".gemini/config/GEMINI.md", antigravity),
        ] {
            let Kind::Rule { source, .. } = &manifest.delivered[Path::new(path)].kind else {
                panic!("missing rule delivery")
            };
            let count = tool_rule_count(source);
            assert!(count > 0);
            assert_eq!(row.counts.rules, count);
        }
    }

    #[test]
    fn status_counts_only_live_codex_skill_packages_once() {
        let f = Fixture::new();
        let first = ".agents/skills/shared/SKILL.md";
        let second = ".codex/skills/shared/SKILL.md";
        for path in [first, second] {
            f.write(path, "---\nname: shared\ndescription: Test.\n---\nBody.\n");
        }
        f.write(".codex/skills/shared/asset.txt", "An auxiliary file.");
        f.write(
            ".codex/skills/gone/SKILL.md",
            "---\nname: gone\ndescription: Test.\n---\nBody.\n",
        );
        f.adopt_from_plan();
        let manifest = f.setup.load().unwrap().unwrap();
        for path in [first, second] {
            assert!(manifest.delivered.contains_key(Path::new(path)), "{path}");
        }
        let count = || {
            f.setup
                .status()
                .unwrap()
                .tools
                .iter()
                .find(|row| row.tool.id == "codex")
                .unwrap()
                .counts
                .skills
        };
        assert_eq!(count(), 2, "two distinct skills across both roots");
        let package = f.setup.home.join(".codex/skills/gone");
        let parked = f.setup.home.join("parked");
        fs::rename(&package, &parked).unwrap();
        assert_eq!(count(), 1, "a stale receipt is not a delivery");
        fs::remove_file(f.setup.home.join(first)).unwrap();
        assert_eq!(count(), 1, "the second copy is still installed");
        fs::remove_file(f.setup.home.join(second)).unwrap();
        assert_eq!(count(), 0, "an asset alone is not a skill");
        fs::rename(parked, package).unwrap();
        assert_eq!(count(), 1, "putting the package back restores the count");
    }

    #[derive(serde::Deserialize)]
    struct GroupCase {
        name: String,
        text: String,
        groups: Vec<wenlan_core::rulesync_team::RuleGroup>,
    }

    /// The count a tool row shows is the Rules page's count, on the cases both
    /// readers are held to.
    #[test]
    fn status_counts_rules_like_the_rules_page_cases() {
        let cases: Vec<GroupCase> = serde_json::from_str(include_str!(
            "../../wenlan-core/tests/fixtures/rule_groups/cases.json"
        ))
        .expect("cases parse");
        for case in cases {
            let f = Fixture::new();
            fs::create_dir_all(f.setup.home.join(".gemini")).unwrap();
            f.write(".gemini/GEMINI.md", &case.text);
            f.adopt_from_plan();
            f.sync_with("");
            let status = f.setup.status().unwrap();
            let row = status
                .tools
                .iter()
                .find(|row| row.tool.id == "gemini-cli")
                .unwrap();
            // The delivered file opens with the fixture's shared rules, two plain
            // sentences: one rule of their own when the case starts at a heading,
            // otherwise the case's first lines join them in one group.
            let prelude = usize::from(case.text.starts_with("## "));
            let expected: usize = prelude
                + case
                    .groups
                    .iter()
                    .map(|group| group.rules.max(1))
                    .sum::<usize>();
            assert_eq!(row.counts.rules, expected, "{}", case.name);
        }
    }

    const SHARED: &str = "# Shared\n\nOne rule.\nSecond rule.\n";
    pub(super) const SHARED_RULES: &str = ".agents/AGENTS.md";
    pub(super) const CLAUDE: &str = ".claude/CLAUDE.md";
    pub(super) const CODEX: &str = ".codex/AGENTS.md";

    /// Text that names files, with `/` between folders on Windows too.
    pub(super) fn slashes(text: impl AsRef<str>) -> String {
        text.as_ref().replace('\\', "/")
    }

    fn assert_block(report: &RulesSyncReport, legacy_text: &str, code: Code) {
        assert_eq!(
            report.blocked.len(),
            report.blocked_codes.len(),
            "{report:?}"
        );
        assert!(
            report
                .blocked
                .iter()
                .zip(&report.blocked_codes)
                .any(|(line, notice)| line.contains(legacy_text) && notice.code == code),
            "{report:?}"
        );
    }

    pub(super) fn preview_choice(
        f: &Fixture,
        card: &PullbackCard,
        action: PullbackAction,
        file: Option<&str>,
    ) -> PullbackPreview {
        f.setup
            .preview_review(&PullbackDecision {
                id: card.id.clone(),
                action,
                file: file.map(str::to_owned),
            })
            .unwrap()
    }

    fn assert_plan_code(preview: &PullbackPreview, code: Code, tool: Option<&str>) {
        assert!(
            preview.plan_codes.iter().any(|notice| {
                notice.code == code
                    && tool.is_none_or(|tool| notice.tools.iter().any(|name| name == tool))
            }),
            "{preview:?}"
        );
    }

    const MUSE: &str = ".config/muse/AGENTS.md";

    /// The Rules page row for tool `id`: its state and the reason it shows.
    fn tool_state(f: &Fixture, id: &str) -> (RulesToolState, Option<Code>) {
        let row = f
            .setup
            .status()
            .unwrap()
            .tools
            .into_iter()
            .find(|tool| tool.tool.id == id)
            .unwrap_or_else(|| panic!("no tool {id}"));
        (row.state, row.reason_code)
    }

    /// Deletes `path` after delivery and returns the removal card one sync shows.
    fn remove_delivered_rule_file(f: &Fixture, path: &str) -> PullbackCard {
        let status = f.setup.status().unwrap();
        assert!(status.in_sync, "{status:?}");
        fs::remove_file(f.setup.home.join(path)).unwrap();
        let report = f.sync_with("");
        assert!(report.written.is_empty(), "{report:?}");
        assert!(!f.setup.home.join(path).exists(), "{report:?}");
        let card = pullback_file(&report, path);
        assert_eq!(card.reason_code, Some(Code::RuleFileRemoved), "{card:?}");
        assert!(
            card.reason.contains("was removed outside Wenlan"),
            "{card:?}"
        );
        card
    }

    /// UX-SKILL-30: a removed rules file is not up to date, and Put it back restores it.
    #[test]
    fn a_rule_file_removed_by_hand_is_not_up_to_date_and_put_it_back_restores_it() {
        let f = Fixture::with_tool_files(&[(CODEX, "One rule.\nSecond rule.\n")]);
        f.adopt_from_plan();
        f.sync_with("");
        let original = f.text(CODEX);
        let card = remove_delivered_rule_file(&f, CODEX);
        let refused = f.setup.restore().unwrap();
        assert_block(&refused, "The file was removed.", Code::RestoreBlocked);
        assert!(
            refused.blocked[0].contains(TO_REVIEW_COMMAND),
            "{refused:?}"
        );

        let status = f.setup.status().unwrap();
        assert!(!status.in_sync, "{status:?}");
        assert!(
            status
                .notes
                .iter()
                .any(|note| note.contains("was removed outside Wenlan")),
            "{status:?}"
        );
        assert_eq!(
            tool_state(&f, "codex"),
            (RulesToolState::NeedsReview, Some(Code::RuleFileRemoved))
        );
        let queue = review_list::local_queue(&f.setup).unwrap();
        let item = queue.items.iter().find(|item| item.id == card.id).unwrap();
        assert_eq!(
            item.answers,
            [PullbackAction::ToolOnly, PullbackAction::Revert]
        );
        assert!(review_file(&f, &card, PullbackAction::AllTools, None).is_err());
        assert!(!f.setup.home.join(CODEX).exists());

        let restored = review_file(&f, &card, PullbackAction::Revert, None).unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(f.text(CODEX), original);
        assert!(f.setup.status().unwrap().in_sync);
        assert_eq!(tool_state(&f, "codex"), (RulesToolState::UpToDate, None));
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
    }

    /// UX-SKILL-30: Put it back gives the file the mode it had, not a private one.
    #[cfg(unix)]
    #[test]
    fn a_rule_file_put_back_keeps_its_earlier_mode() {
        use std::os::unix::fs::PermissionsExt as _;

        let f = Fixture::with_tool_files(&[(CODEX, "One rule.\n")]);
        let path = f.setup.home.join(CODEX);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        f.adopt_from_plan();
        f.sync_with("");
        let before = fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
        let card = remove_delivered_rule_file(&f, CODEX);
        review_file(&f, &card, PullbackAction::Revert, None).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
            before
        );
        assert_eq!(before, 0o644);
    }

    /// UX-SKILL-30: Keep it removed leaves the file gone for that tool only.
    #[test]
    fn a_rule_file_removed_by_hand_stays_removed_when_the_person_keeps_it_removed() {
        let body = "One rule.\nSecond rule.\n";
        let f = Fixture::with_tool_files(&[(CODEX, body), (MUSE, body)]);
        f.adopt_from_plan();
        f.sync_with("");
        let codex = f.text(CODEX);
        let card = remove_delivered_rule_file(&f, MUSE);
        assert_eq!(
            tool_state(&f, "muse-code"),
            (RulesToolState::NeedsReview, Some(Code::RuleFileRemoved))
        );

        let kept = review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
        assert!(kept.blocked.is_empty(), "{kept:?}");
        let settled = f.sync_with("");
        assert!(
            settled.written.is_empty() && settled.proposals.is_empty(),
            "{settled:?}"
        );
        assert!(!f.setup.home.join(MUSE).exists());
        assert_eq!(f.text(CODEX), codex);
        assert!(f.setup.status().unwrap().in_sync);
        let status = f.setup.status().unwrap();
        let muse = status
            .tools
            .iter()
            .find(|row| row.tool.id == "muse-code")
            .unwrap();
        assert_eq!(muse.counts.rules, 0, "{muse:?}");
        let saved = f.setup.load().unwrap().unwrap();
        let mut undelivered = saved.clone();
        undelivered
            .delivery_issues
            .insert(MUSE.into(), RuleDeliveryIssue::RendererUnavailable);
        f.setup.save(&undelivered).unwrap();
        let refused = f.setup.restore().unwrap();
        assert_block(&refused, "The file was removed.", Code::RestoreBlocked);
        f.setup.save(&saved).unwrap();
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(f.text(MUSE), body);
        f.setup.save(&saved).unwrap();
        fs::remove_file(f.setup.home.join(MUSE)).unwrap();

        // A rule later added for every tool brings the file back with only
        // that rule; the lines the person kept removed stay out.
        f.write(CODEX, &format!("{codex}A rule for every tool.\n"));
        let card = pullback_file(&f.sync_with(""), CODEX);
        let shared = review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert!(shared.written.contains(&MUSE.to_owned()), "{shared:?}");
        assert_eq!(f.text(MUSE), "A rule for every tool.\n");
        assert_eq!(f.text(CODEX), format!("A rule for every tool.\n{codex}"));
        assert!(f.setup.status().unwrap().in_sync);
    }

    /// UX-SKILL-30: a removed file that holds shared rules gets the same card.
    #[test]
    fn a_shared_rule_file_removed_by_hand_gets_the_removal_card() {
        let f = Fixture::new();
        f.adopt_from_plan();
        f.sync_with("");
        remove_delivered_rule_file(&f, CODEX);
        assert!(!f.setup.status().unwrap().in_sync);
    }

    /// UX-SKILL-30: a rules file replaced by a link is left alone, with a reason.
    #[cfg(unix)]
    #[test]
    fn a_rule_file_replaced_by_a_link_is_left_alone_with_a_reason() {
        let f = Fixture::with_tool_files(&[
            (CODEX, "One rule.\n"),
            ("harness/AGENTS.md", "Harness rules.\n"),
        ]);
        f.adopt_from_plan();
        f.sync_with("");
        let link = f.setup.home.join(CODEX);
        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("../harness/AGENTS.md", &link).unwrap();
        // The Rules page shows the reason before any sync runs.
        assert_eq!(
            tool_state(&f, "codex"),
            (RulesToolState::NeedsReview, Some(Code::RuleFileLinked))
        );

        let report = f.sync_with("");
        assert!(
            report
                .blocked_codes
                .iter()
                .any(|notice| notice.code == Code::RuleFileLinked),
            "{report:?}"
        );
        assert!(report.written.is_empty(), "{report:?}");
        assert_eq!(
            fs::read_link(&link).unwrap(),
            Path::new("../harness/AGENTS.md")
        );
        assert_eq!(f.text("harness/AGENTS.md"), "Harness rules.\n");
        let status = f.setup.status().unwrap();
        assert!(!status.in_sync, "{status:?}");
        assert!(
            status
                .notes
                .iter()
                .any(|note| note.contains("points to another file elsewhere")),
            "{status:?}"
        );
        assert_eq!(
            tool_state(&f, "codex"),
            (RulesToolState::NeedsReview, Some(Code::RuleFileLinked))
        );

        fs::remove_file(&link).unwrap();
        let card = pullback_file(&f.sync_with(""), CODEX);
        assert_eq!(card.reason_code, Some(Code::RuleFileRemoved), "{card:?}");
    }

    /// UX-SKILL-19: a held file alone keeps `in_sync` false but never makes a
    /// sync needed; shared rules not yet delivered to the other tools do.
    #[cfg(unix)]
    #[test]
    fn ux_skill_19_a_held_file_alone_needs_no_sync_but_undelivered_shared_rules_do() {
        let f = Fixture::with_tool_files(&[(CODEX, "One rule.\n"), (CLAUDE, "One rule.\n")]);
        f.adopt_from_plan();
        f.sync_with("");
        let status = f.setup.status().unwrap();
        assert!(status.in_sync && !status.sync_needed, "{status:?}");

        // Codex's file becomes a link: held as it is.
        fs::write(f.setup.home.join("elsewhere.md"), "Elsewhere.\n").unwrap();
        let link = f.setup.home.join(CODEX);
        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("../elsewhere.md", &link).unwrap();
        f.sync_with("");
        let status = f.setup.status().unwrap();
        assert!(!status.in_sync && !status.sync_needed, "{status:?}");

        // The shared rules change in Wenlan and are not delivered yet: Claude
        // Code can take them, so a sync is needed, beside the held file too.
        let mut manifest = f.setup.load().unwrap().unwrap();
        manifest.master.shared = "# Shared\n\nA new rule.\n".into();
        f.setup.save(&manifest).unwrap();
        let status = f.setup.status().unwrap();
        assert!(!status.in_sync && status.sync_needed, "{status:?}");

        // Sync delivers them to Claude Code; the held link alone is left.
        f.sync_with("");
        assert!(f.text(CLAUDE).contains("A new rule."));
        let status = f.setup.status().unwrap();
        assert!(!status.in_sync && !status.sync_needed, "{status:?}");

        // Claude Code's file is removed: its card waits for the person, and a
        // sync would not write it back.
        fs::remove_file(f.setup.home.join(CLAUDE)).unwrap();
        let card = pullback_file(&f.sync_with(""), CLAUDE);
        assert_eq!(card.reason_code, Some(Code::RuleFileRemoved), "{card:?}");
        let status = f.setup.status().unwrap();
        assert!(!status.in_sync && !status.sync_needed, "{status:?}");
    }

    /// UX-SKILL-19: a settings file whose change waits for the person's
    /// answer stops counting for a sync; another settings file that differs
    /// from what Wenlan delivered still does.
    #[test]
    fn ux_skill_19_only_the_settings_file_with_a_waiting_change_skips_sync() {
        let f = Fixture::new();
        let home = &f.setup.home;
        let claude = home.join(".claude.json");
        let cursor = home.join(".cursor/mcp.json");
        fs::create_dir_all(cursor.parent().unwrap()).unwrap();
        fs::write(&cursor, "{}\n").unwrap();
        fs::write(
            &claude,
            r#"{"mcpServers":{"example":{"command":"before"}}}"#,
        )
        .unwrap();
        let preview = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(
                &preview.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        f.sync_with("");
        // Cursor's file as a whole-file settings write left it; Claude Code's
        // server stays managed in place, so its edits wait as a card.
        let mut manifest = f.setup.load().unwrap().unwrap();
        let root = FileRoot::open_home(home).unwrap();
        let path = ".cursor/mcp.json";
        manifest.delivered.insert(
            PathBuf::from(path),
            Delivery {
                kind: Kind::Settings,
                delivered: root.read(Path::new(path), false).unwrap(),
                observed: None,
                reviewed: false,
                at: 1,
                rule_revision: None,
            },
        );
        f.setup.save(&manifest).unwrap();
        let status = f.setup.status().unwrap();
        assert!(!status.sync_needed, "{status:?}");

        // Claude Code's server changes: that change waits for the person.
        fs::write(&claude, r#"{"mcpServers":{"example":{"command":"after"}}}"#).unwrap();
        let status = f.setup.status().unwrap();
        assert!(
            status
                .proposals
                .iter()
                .any(|card| card.files == [".claude.json"]),
            "{status:?}"
        );
        assert!(!status.in_sync && !status.sync_needed, "{status:?}");

        // Cursor's file differs too, with no change waiting on it: a sync puts it right.
        fs::write(&cursor, "{\"unrelated\": 7}\n").unwrap();
        let status = f.setup.status().unwrap();
        assert!(
            !status
                .proposals
                .iter()
                .any(|card| card.files == [".cursor/mcp.json"]),
            "{status:?}"
        );
        assert!(status.sync_needed, "{status:?}");
    }

    /// UX-SKILL-19: a review that waits for the person (a tool edit's card, a
    /// scope review) is not a reason to sync.
    #[test]
    fn ux_skill_19_a_waiting_review_alone_needs_no_sync() {
        let f = Fixture::new();
        f.adopt_from_plan();
        f.sync_with("");
        // A new line in Codex's file needs the person's answer.
        f.write(CODEX, &format!("{}Codex added this.\n", f.text(CODEX)));
        let pending = f.sync_with("");
        assert!(!pending.proposals.is_empty(), "{pending:?}");
        let status = f.setup.status().unwrap();
        assert!(!status.in_sync && !status.sync_needed, "{status:?}");

        // An older delivery's edit becomes a scope review instead.
        let f = Fixture::new();
        f.adopt_from_plan();
        forget_layer_tags(&f, CODEX);
        f.write(
            CODEX,
            &f.text(CODEX).replace("Codex only.", "Legacy local change."),
        );
        let pending = f.sync_with("");
        assert_eq!(
            pending.proposals[0].kind,
            PullbackKind::Scope,
            "{pending:?}"
        );
        let status = f.setup.status().unwrap();
        assert!(!status.in_sync && !status.sync_needed, "{status:?}");
    }

    pub(super) struct Fixture {
        _temp: tempfile::TempDir,
        pub(super) setup: Setup,
    }

    impl Fixture {
        pub(super) fn plain() -> Self {
            let _temp = tempfile::tempdir().unwrap();
            let home = _temp.path().join("home");
            let data = _temp.path().join("data");
            fs::create_dir(&home).unwrap();
            fs::create_dir(&data).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                // The daemon creates its data folder private (`Setup::lock`).
                fs::set_permissions(&data, fs::Permissions::from_mode(0o700)).unwrap();
            }
            Self {
                setup: Setup {
                    home,
                    data,
                    binary: PathBuf::from("unused"),
                },
                _temp,
            }
        }

        /// A home holding only `files`, as a new user's tool files would be.
        pub(super) fn with_tool_files(files: &[(&str, &str)]) -> Self {
            let fixture = Self::plain();
            for (path, text) in files {
                let path = fixture.setup.home.join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            fixture
        }

        pub(super) fn new() -> Self {
            let fixture = Self::plain();
            for dir in [".agents", ".claude", ".codex"] {
                fs::create_dir(fixture.setup.home.join(dir)).unwrap();
            }
            fixture.write(SHARED_RULES, SHARED);
            fixture.write(CLAUDE, "@~/.agents/AGENTS.md\nClaude only.\n");
            fixture.write(CODEX, &format!("{SHARED}Codex only.\n"));
            fixture
        }

        pub(super) fn adopt_from_plan(&self) -> RulesSyncReport {
            self.adopt_from_plan_with(&[])
        }

        /// Bring in the setup as the route does, where `generated` are the
        /// page rules the sync after it writes.
        pub(super) fn adopt_from_plan_with(&self, generated: &[String]) -> RulesSyncReport {
            let generated = crate::skill_grow::ToolFileLines::from_lines(generated.to_vec());
            let _lock = self.setup.lock().unwrap();
            let existing = self.setup.adoptable_manifest().unwrap();
            let adoption = self.setup.discover_for_adoption(existing.as_ref()).unwrap();
            let master = PersonalMaster::new(&adoption);
            let root = self.setup.home_files().unwrap();
            self.setup
                .apply_adoption(&root, adoption, master, BTreeMap::new(), &generated, None)
                .unwrap()
        }

        pub(super) fn sync_with(&self, pin_banner: &str) -> RulesSyncReport {
            let root = self.setup.home_files().unwrap();
            let _lock = self.setup.lock().unwrap();
            let mut manifest = self.setup.load().unwrap().unwrap();
            self.setup
                .sync_locked(
                    &root,
                    &mut manifest,
                    &crate::skill_grow::tfl(&[]),
                    |target, text| {
                        let rules = personal_target(target).unwrap().rules;
                        let path = rules.destination;
                        let mut bytes = format!("{pin_banner}{text}").into_bytes();
                        if path == ".cursor/rules/wenlan.mdc" {
                            let mut mdc = CURSOR_RULE_HEADER.as_bytes().to_vec();
                            mdc.append(&mut bytes);
                            bytes = mdc;
                        }
                        Ok(BTreeMap::from([(PathBuf::from(path), bytes)]))
                    },
                    fixture_skill_renderer,
                )
                .unwrap()
        }

        pub(super) fn sync_generated(&self, generated: &[String]) -> RulesSyncReport {
            let generated = &crate::skill_grow::ToolFileLines::from_lines(generated.to_vec());
            let root = self.setup.home_files().unwrap();
            let _lock = self.setup.lock().unwrap();
            let mut manifest = self.setup.load().unwrap().unwrap();
            self.setup
                .sync_locked(
                    &root,
                    &mut manifest,
                    generated,
                    fixture_rule_renderer,
                    fixture_skill_renderer,
                )
                .unwrap()
        }

        pub(super) fn empty_rules() -> Self {
            let fixture = Self::plain();
            for dir in [".claude", ".codex"] {
                fs::create_dir(fixture.setup.home.join(dir)).unwrap();
            }
            fixture
        }

        pub(super) fn sync_review(
            &self,
            root: &FileRoot,
            manifest: &mut Manifest,
        ) -> Result<RulesSyncReport> {
            self.setup.sync_locked(
                root,
                manifest,
                &crate::skill_grow::tfl(&[]),
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
        }

        pub(super) fn text(&self, path: &str) -> String {
            fs::read_to_string(self.setup.home.join(path))
                .unwrap_or_else(|err| panic!("{path}: {err}"))
        }

        pub(super) fn write(&self, path: &str, text: &str) {
            let path = self.setup.home.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        /// Every entry under `path` in the home, relative to it, links read
        /// as links: what it is, its bytes or link target, and permissions.
        #[cfg(unix)]
        pub(super) fn entries(&self, path: &str) -> BTreeMap<PathBuf, (char, Vec<u8>, u32)> {
            use std::os::unix::{ffi::OsStrExt as _, fs::PermissionsExt as _};
            fn walk(top: &Path, at: &Path, out: &mut BTreeMap<PathBuf, (char, Vec<u8>, u32)>) {
                let Ok(meta) = fs::symlink_metadata(at) else {
                    return;
                };
                let mode = meta.permissions().mode() & 0o7777;
                let key = at.strip_prefix(top).unwrap().to_path_buf();
                if meta.file_type().is_symlink() {
                    let target = fs::read_link(at).unwrap();
                    out.insert(key, ('l', target.as_os_str().as_bytes().to_vec(), 0));
                } else if meta.is_dir() {
                    out.insert(key, ('d', Vec::new(), mode));
                    for entry in fs::read_dir(at).unwrap() {
                        walk(top, &entry.unwrap().path(), out);
                    }
                } else {
                    out.insert(key, ('f', fs::read(at).unwrap(), mode));
                }
            }
            let top = self.setup.home.join(path);
            let mut out = BTreeMap::new();
            walk(&top, &top, &mut out);
            out
        }
    }

    /// Paths with their bytes (none for a folder) and permissions.
    pub(super) type Tree = BTreeMap<PathBuf, (Option<Vec<u8>>, u32)>;

    /// Every path under the home with its bytes and permissions.
    pub(super) fn tree(home: &Path) -> Tree {
        fn walk(home: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, (Option<Vec<u8>>, u32)>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let metadata = fs::symlink_metadata(&path).unwrap();
                #[cfg(unix)]
                let mode = std::os::unix::fs::PermissionsExt::mode(&metadata.permissions());
                #[cfg(not(unix))]
                let mode = u32::from(metadata.permissions().readonly());
                let relative = path.strip_prefix(home).unwrap().to_owned();
                if metadata.is_dir() {
                    out.insert(relative, (None, mode));
                    walk(home, &path, out);
                } else {
                    out.insert(relative, (Some(fs::read(&path).unwrap()), mode));
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(home, home, &mut out);
        out
    }

    fn assert_restored_unadopted_store(fixture: &Fixture) {
        let manifest = fixture
            .setup
            .load()
            .unwrap()
            .expect("personal rule store remains after setup restore");
        assert!(!manifest.adopted, "restored store should be unadopted");
        assert!(manifest.backup.is_empty(), "{manifest:?}");
        assert!(manifest.delivered.is_empty(), "{manifest:?}");
        assert!(manifest.pending.is_empty(), "{manifest:?}");
        assert!(manifest.stages.is_empty(), "{manifest:?}");
        assert!(manifest.extension_paths.is_empty(), "{manifest:?}");
        assert!(manifest.rule_share.is_none(), "{manifest:?}");
        assert!(manifest.personal_rule_journal.is_none(), "{manifest:?}");
    }

    pub(super) fn fixture_rule_renderer(target: &str, source: &str) -> Result<SkillFiles> {
        let rules = personal_target(target).unwrap().rules;
        let mut bytes = source.as_bytes().to_vec();
        if rules.destination == ".cursor/rules/wenlan.mdc" {
            let mut mdc = CURSOR_RULE_HEADER.as_bytes().to_vec();
            mdc.append(&mut bytes);
            bytes = mdc;
        }
        Ok(BTreeMap::from([(rules.destination.into(), bytes)]))
    }

    #[test]
    fn ux_skill_45_a_sync_that_sends_an_edit_keeps_what_its_first_pass_wrote_and_said() {
        let mut first = report("Undid an interrupted change.\nChecked the local tool setup");
        first.written = vec!["a".into(), "b".into()];
        first.blocked = vec!["x: needs approval".into()];
        let sent = PlainEditsSent {
            answered: true,
            written: vec!["b".into(), "c".into()],
            notes: Vec::new(),
        };
        let mut second = report("Checked the local tool setup");
        second.written = vec!["b".into(), "d".into()];
        let merged = after_sending(first, sent.written, second);
        assert_eq!(merged.written, ["a", "c", "b", "d"]);
        assert!(merged.blocked.is_empty());
        assert_eq!(
            merged.message,
            "Undid an interrupted change.\nChecked the local tool setup"
        );
        let same = after_sending(report("Checked"), Vec::new(), report("Checked"));
        assert_eq!(same.message, "Checked");
    }

    #[test]
    fn ux_skill_45_a_sync_names_the_files_a_send_wrote() {
        let mut first = report("First");
        first.written = vec!["first-only".into(), "shared".into(), "first-only".into()];
        let mut after = report("After");
        after.written = vec!["shared".into(), "after-only".into(), "after-only".into()];
        let written = after_sending(
            first,
            vec!["sent-only".into(), "shared".into(), "sent-only".into()],
            after,
        );
        assert_eq!(
            written.written,
            ["first-only", "sent-only", "shared", "after-only"]
        );
    }

    #[test]
    fn ux_skill_45_blank_lines_do_not_make_a_skill_clash() {
        let first = BTreeMap::from([(
            PathBuf::from("SKILL.md"),
            b"---\nname: example\n---\n\nBody\n".to_vec(),
        )]);
        let mut second = first.clone();
        second.insert(
            PathBuf::from("SKILL.md"),
            b"---\nname: example\n---\nBody\n".to_vec(),
        );
        assert!(skill_files_equal_ignoring_blank_lines(&first, &second));
        second.insert(PathBuf::from("notes.md"), b"different".to_vec());
        assert!(!skill_files_equal_ignoring_blank_lines(&first, &second));
    }

    #[test]
    fn ux_skill_45_crlf_blank_lines_are_kept() {
        let desired = b"---\r\nname: example\r\n---\r\nBody\r\n";
        let current = b"---\r\nname: example\r\n---\r\n\r\n\nBody\r\n";
        assert_eq!(
            keep_tool_blank_lines(Path::new("SKILL.md"), desired, current),
            current
        );
        assert_eq!(
            preserve_rendered_frontmatter_and_source_body(current, desired).unwrap(),
            current
        );
        // A copy with the other line ending is written as rendered.
        let lf = b"---\nname: example\n---\nBody\n";
        assert_eq!(
            keep_tool_blank_lines(Path::new("SKILL.md"), lf, current),
            lf
        );
        assert!(preserve_rendered_frontmatter_and_source_body(current, lf).is_none());
    }

    #[test]
    fn rendered_skill_keeps_rendered_frontmatter_and_source_body_layout() {
        let source =
            b"---\nname: example\ndescription: >-\n  Keep this skill\n---\n\n\nBody text.\n";
        let rendered = b"---\nname: example\ndescription: Keep this skill\n---\nBody text.\n";
        let kept = preserve_rendered_frontmatter_and_source_body(source, rendered).unwrap();
        assert!(kept.starts_with(b"---\nname: example\ndescription: Keep this skill\n---\n"));
        assert!(kept.ends_with(b"\n\n\nBody text.\n"));

        let no_frontmatter = b"Body text.\n";
        assert_eq!(
            preserve_rendered_frontmatter_and_source_body(no_frontmatter, rendered),
            None
        );
        let different_body = b"---\nname: example\n---\nDifferent.\n";
        assert_eq!(
            preserve_rendered_frontmatter_and_source_body(source, different_body),
            None
        );
    }

    pub(super) fn fixture_skill_renderer(
        renderer: &str,
        skills: &SkillPackages,
    ) -> Result<SkillFiles> {
        let output = PERSONAL_TARGETS
            .iter()
            .find(|target| target.skills.renderer == renderer)
            .unwrap()
            .skills
            .staged;
        Ok(skills
            .iter()
            .flat_map(|(name, files)| {
                let folder = Path::new(output).join(name);
                files
                    .iter()
                    .map(move |(path, bytes)| (folder.join(path), bytes.clone()))
            })
            .collect())
    }

    pub(super) const RULE_CREDENTIALS: [(&str, &str); 4] = [
        (
            "Authorization: Basic Zml4dHVyZTpydWxlLW9ubHk=",
            "Zml4dHVyZTpydWxlLW9ubHk=",
        ),
        (
            "Authorization: Bearer Z8sm1sFz7dJ5dKwS9E4nyP2g",
            "Z8sm1sFz7dJ5dKwS9E4nyP2g",
        ),
        (
            "Use example:rule-credential-fixture@localhost",
            "rule-credential-fixture",
        ),
        (
            "Use https://fixture.invalid/?token=rule-query-fixture",
            "rule-query-fixture",
        ),
    ];

    fn assert_no_fixture_keys(directory: &Path, excluded: &[&str], keys: &[&str]) {
        let mut pending = vec![directory.to_owned()];
        while let Some(path) = pending.pop() {
            for entry in fs::read_dir(path).unwrap() {
                let entry = entry.unwrap();
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    pending.push(entry.path());
                } else if kind.is_file()
                    && !excluded
                        .iter()
                        .any(|path| entry.path() == directory.join(path))
                {
                    let bytes = fs::read(entry.path()).unwrap();
                    assert!(
                        keys.iter().all(|key| !bytes
                            .windows(key.len())
                            .any(|part| part == key.as_bytes())),
                        "credential fixture found in {}",
                        entry.path().display()
                    );
                }
            }
        }
    }

    #[test]
    fn rulesync_leaves_rule_credentials_at_their_original_locations() {
        let f = Fixture::new();
        let keys: Vec<_> = RULE_CREDENTIALS.iter().map(|(_, key)| *key).collect();
        let claude = format!(
            "Claude rule.\r\n{}\r\n{}\r\n",
            RULE_CREDENTIALS[0].0, RULE_CREDENTIALS[1].0
        );
        let codex = format!(
            "{}\nCodex rule.\n{}",
            RULE_CREDENTIALS[2].0, RULE_CREDENTIALS[3].0
        );
        f.write(CLAUDE, &claude);
        f.write(CODEX, &codex);
        fs::create_dir(f.setup.home.join(".gemini")).unwrap();

        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let preview = serde_json::to_string(&plan).unwrap();
        assert!(
            keys.iter().all(|key| !preview.contains(key)),
            "adoption preview contained a credential"
        );
        assert!(preview.contains(CREDENTIAL_FILE_REASON.trim_end_matches('.')));
        let rotated = codex.replace(RULE_CREDENTIALS[3].1, "rotated-query-fixture");
        f.write(CODEX, &rotated);
        let next_plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert_eq!(
            next_plan.plan_id, plan.plan_id,
            "approval should depend only on the location"
        );
        f.write(CODEX, &codex);
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert_no_fixture_keys(&f.setup.data, &[], &keys);
        let manifest = f.setup.load().unwrap().unwrap();
        for (path, tool, lines) in [(CLAUDE, "claudecode", [2, 3]), (CODEX, "codexcli", [1, 3])] {
            let marker = &manifest.credentials.rules[Path::new(path)];
            assert_eq!(marker.tool.as_deref(), Some(tool));
            assert_eq!(marker.lines, lines);
            assert!(!manifest.backup.contains_key(Path::new(path)));
            assert!(!manifest.delivered.contains_key(Path::new(path)));
        }

        f.sync_generated(&["A safe generated rule.".into()]);
        let gemini = personal_target("geminicli").unwrap().rules.destination;
        assert!(f.text(gemini).contains("A safe generated rule."));
        assert_eq!(
            fs::read(f.setup.home.join(CLAUDE)).unwrap(),
            claude.as_bytes()
        );
        assert_eq!(
            fs::read(f.setup.home.join(CODEX)).unwrap(),
            codex.as_bytes()
        );
        assert_no_fixture_keys(&f.setup.data, &[], &keys);
        assert_no_fixture_keys(&f.setup.home, &[CLAUDE, CODEX], &keys);

        f.setup.restore().unwrap();
        assert_eq!(
            fs::read(f.setup.home.join(CLAUDE)).unwrap(),
            claude.as_bytes()
        );
        assert_eq!(
            fs::read(f.setup.home.join(CODEX)).unwrap(),
            codex.as_bytes()
        );
        assert_no_fixture_keys(&f.setup.data, &[], &keys);
        assert_no_fixture_keys(&f.setup.home, &[CLAUDE, CODEX], &keys);
    }

    #[test]
    fn rulesync_pullback_refuses_a_rule_edit_with_credentials_before_review() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let first = "changed-fixture-one";
        let second = "changed-fixture-two";
        f.write(
            CLAUDE,
            &format!(
                "{}\nhttps://fixture.invalid/?token={first}\n",
                f.text(CLAUDE)
            ),
        );
        f.sync_generated(&[]);
        let first_state = fs::read(f.setup.data.join(storage::MANIFEST)).unwrap();
        let edited = f.text(CLAUDE).replace(first, second);
        f.write(CLAUDE, &edited);
        // An unrelated safe change still appears in review.
        f.write(CODEX, &format!("{}\nA new safe rule.\n", f.text(CODEX)));
        let status = f.setup.status().unwrap();
        let cards = serde_json::to_string(&status.proposals).unwrap();
        assert!(cards.contains("A new safe rule."));
        assert!(
            !cards.contains(first) && !cards.contains(second),
            "review leaked a credential"
        );
        assert!(status
            .notes
            .iter()
            .any(|note| note == &credential_rule_note(Path::new(CLAUDE))));
        let report = f.sync_generated(&[]);
        assert!(report
            .blocked
            .iter()
            .any(|reason| reason.contains(CLAUDE) && reason.contains("looks like a key")));
        assert!(first_state
            .windows(first.len())
            .all(|part| part != first.as_bytes()));
        assert_no_fixture_keys(&f.setup.data, &[], &[first, second]);
        f.setup.restore().unwrap();
        assert_eq!(f.text(CLAUDE), edited);
        assert_no_fixture_keys(&f.setup.data, &[], &[first, second]);
        assert_no_fixture_keys(&f.setup.home, &[CLAUDE], &[first, second]);
    }

    #[test]
    fn rulesync_key_notes_give_a_skill_one_line_however_many_files_hold_a_key() {
        let paths = [
            ".agents/skills/last30days/README.md",
            ".agents/skills/last30days/scripts/lib/env.py",
            ".agents/skills/last30days/SKILL.md",
            ".claude/skills/docs/readme.md",
            ".codex/AGENTS.md",
        ]
        .map(PathBuf::from);
        assert_eq!(
            credential_notes(paths.iter())
                .iter()
                .map(slashes)
                .collect::<Vec<_>>(),
            [
                ".agents/skills/last30days: 3 files hold text that looks like a key, so Wenlan leaves them where they are.".to_owned(),
                credential_note(Path::new(".claude/skills/docs/readme.md")),
                credential_note(Path::new(".codex/AGENTS.md")),
            ]
        );
    }

    #[test]
    fn rulesync_keeps_key_shaped_skill_assets_and_accepts_code_references() {
        let f = Fixture::new();
        let bearer = "zn7SpKc2bVT9jpD4RfyK2Hwg4zfcQFtQ29xwBwC2enAZpx3sY5hcpTMcqdX";
        let api_key = "w79wxza928af410e9c4f36xdpycb01h6";
        let samples = [
            (
                ".claude/skills/vendor",
                "dist/bundle.js",
                format!("const headers = {{ Authorization: 'Bearer {bearer}' }};\n"),
            ),
            (
                ".codex/skills/docs",
                "readme.md",
                format!("api-key: {api_key}\n"),
            ),
            (
                ".claude/skills/plain-code",
                "main.py",
                "token = data.get(\"token\")\napi_key = os.getenv(\"KEY\")\n".into(),
            ),
        ];
        for (folder, file, contents) in &samples {
            let path = f.setup.home.join(folder).join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let name = folder.rsplit('/').next().unwrap();
            f.write(
                &format!("{folder}/SKILL.md"),
                &format!("---\nname: {name}\ndescription: A fixture\n---\nExample skill.\n"),
            );
            fs::write(path, contents).unwrap();
        }
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert_no_fixture_keys(&f.setup.data, &[], &[bearer, api_key]);
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(manifest
            .master
            .skills
            .iter()
            .any(|skill| skill.name == "plain-code"));
        let flags = [
            ".claude/skills/vendor/dist/bundle.js",
            ".codex/skills/docs/readme.md",
        ];
        assert_eq!(
            manifest.credentials.skills,
            BTreeMap::from([
                (PathBuf::from(flags[0]), Some("claudecode".into())),
                (PathBuf::from(flags[1]), Some("codexcli".into())),
            ])
        );
        let report = f.sync_generated(&[]);
        for path in flags {
            assert!(slashes(&report.message).contains(&credential_note(Path::new(path))));
        }
        for (folder, file, contents) in &samples {
            assert_eq!(
                fs::read(f.setup.home.join(folder).join(file)).unwrap(),
                contents.as_bytes()
            );
        }
        assert_no_fixture_keys(&f.setup.data, &[], &[bearer, api_key]);
        assert_no_fixture_keys(&f.setup.home, &flags, &[bearer, api_key]);
        f.setup.restore().unwrap();
        for (folder, file, contents) in &samples {
            assert_eq!(
                fs::read(f.setup.home.join(folder).join(file)).unwrap(),
                contents.as_bytes()
            );
        }
        assert_no_fixture_keys(&f.setup.home, &flags, &[bearer, api_key]);
    }

    #[test]
    fn rulesync_clears_credential_markers_after_the_person_removes_the_keys() {
        let f = Fixture::new();
        let asset = ".codex/skills/example/readme.md";
        fs::create_dir_all(f.setup.home.join(".codex/skills/example")).unwrap();
        f.write(".codex/skills/example/SKILL.md", "A skill with examples.\n");
        f.write(asset, RULE_CREDENTIALS[1].0);
        f.write(CLAUDE, RULE_CREDENTIALS[0].0);
        f.adopt_from_plan();
        assert_eq!(f.setup.status().unwrap().notes.len(), 2);

        f.write(CLAUDE, "The person's clean rules.\n");
        f.write(asset, "The person's clean examples.\n");
        assert!(f.setup.status().unwrap().notes.is_empty());
        f.sync_generated(&["Safe new rule.".into()]);
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(manifest.credentials.is_empty());
        assert_eq!(f.text(CLAUDE), "The person's clean rules.\n");
        assert_eq!(f.text(asset), "The person's clean examples.\n");
    }

    #[test]
    fn rulesync_skill_sync_keeps_an_asset_that_newly_contains_a_key() {
        let f = Fixture::new();
        let folder = ".claude/skills/notes";
        let asset = ".claude/skills/notes/example.js";
        fs::create_dir_all(f.setup.home.join(folder)).unwrap();
        f.write(
            &format!("{folder}/SKILL.md"),
            "---\nname: notes\ndescription: A fixture\n---\nRead the examples.\n",
        );
        f.write(asset, "const example = 'fixture';\n");
        f.adopt_from_plan();

        let key = RULE_CREDENTIALS[1].1;
        let contents = format!("const authorization = 'Bearer {key}';\r\n");
        f.write(asset, &contents);
        let report = f.sync_generated(&[]);
        assert_block(&report, CREDENTIAL_FILE_REASON, Code::SkillUnreadable);
        assert!(
            rulesync_registry::pending_skill_reviews(&f.setup, &BTreeSet::new())
                .unwrap()
                .is_empty()
        );
        let manifest = f.setup.load().unwrap().unwrap();
        assert_eq!(
            manifest.credentials.skills[Path::new(asset)].as_deref(),
            Some("claudecode")
        );
        assert_no_fixture_keys(&f.setup.data, &[], &[key]);
        assert_eq!(f.text(asset), contents);

        f.setup.restore().unwrap();
        assert_eq!(f.text(asset), contents);
        assert_no_fixture_keys(&f.setup.data, &[], &[key]);
        assert_no_fixture_keys(&f.setup.home, &[asset], &[key]);
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_restore_does_not_displace_a_linked_skill_with_a_local_key() {
        let f = Fixture::new();
        let source = ".agents/skills/notes";
        let installed = ".claude/skills/notes";
        let asset = ".claude/skills/notes/local.txt";
        fs::create_dir_all(f.setup.home.join(source)).unwrap();
        fs::create_dir(f.setup.home.join(".claude/skills")).unwrap();
        f.write(
            &format!("{source}/SKILL.md"),
            "---\nname: notes\ndescription: A fixture\n---\nRead the examples.\n",
        );
        std::os::unix::fs::symlink("../../.agents/skills/notes", f.setup.home.join(installed))
            .unwrap();
        f.adopt_from_plan();
        assert!(!fs::symlink_metadata(f.setup.home.join(installed))
            .unwrap()
            .is_symlink());

        let (contents, key) = RULE_CREDENTIALS[1];
        f.write(asset, contents);
        let before = tree(&f.setup.home);
        let report = f.setup.restore().unwrap();
        assert!(
            report.blocked.iter().any(|reason| reason.contains(&format!(
                "Move {asset} out of {installed}, then run restore again."
            ))),
            "{report:?}"
        );
        assert!(report.written.is_empty(), "{report:?}");
        assert_eq!(tree(&f.setup.home), before);
        assert!(f.setup.load().unwrap().unwrap().adopted);
        assert_eq!(f.text(asset), contents);
        assert_no_fixture_keys(&f.setup.data, &[], &[key]);
        assert_no_fixture_keys(&f.setup.home, &[asset], &[key]);

        // Following the step finishes the restore.
        fs::rename(f.setup.home.join(asset), f.setup.home.join("local.txt")).unwrap();
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert!(fs::symlink_metadata(f.setup.home.join(installed))
            .unwrap()
            .is_symlink());
        assert_restored_unadopted_store(&f);
        assert_no_fixture_keys(&f.setup.data, &[], &[key]);
    }

    /// The person's file sits inside a delivered subfolder of a skill whose
    /// original was a link. Restore names that file, not the subfolder, so
    /// moving what it names is enough.
    #[cfg(unix)]
    #[test]
    fn rulesync_restore_names_the_persons_file_inside_a_delivered_subfolder() {
        let f = Fixture::new();
        let source = ".agents/skills/notes";
        let installed = ".claude/skills/notes";
        let mine = ".claude/skills/notes/scripts/mine.txt";
        fs::create_dir_all(f.setup.home.join(source).join("scripts")).unwrap();
        fs::create_dir(f.setup.home.join(".claude/skills")).unwrap();
        f.write(
            &format!("{source}/SKILL.md"),
            "---\nname: notes\ndescription: A fixture\n---\nRead the examples.\n",
        );
        f.write(&format!("{source}/scripts/a.js"), "run();\n");
        std::os::unix::fs::symlink("../../.agents/skills/notes", f.setup.home.join(installed))
            .unwrap();
        f.adopt_from_plan();
        f.write(mine, "My notes.\n");
        let before = tree(&f.setup.home);

        let report = f.setup.restore().unwrap();
        assert!(
            report.blocked.iter().any(|reason| reason.contains(&format!(
                "Move {mine} out of {installed}, then run restore again."
            ))),
            "{report:?}"
        );
        assert_eq!(tree(&f.setup.home), before);
        assert!(f.setup.load().unwrap().unwrap().adopted);

        fs::rename(f.setup.home.join(mine), f.setup.home.join("mine.txt")).unwrap();
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert!(fs::symlink_metadata(f.setup.home.join(installed))
            .unwrap()
            .is_symlink());
        assert_restored_unadopted_store(&f);
    }

    #[test]
    fn rulesync_saved_skill_with_a_key_is_dropped_and_the_setup_loads() {
        let f = Fixture::new();
        let path = ".claude/skills/example/SKILL.md";
        fs::create_dir_all(f.setup.home.join(".claude/skills/example")).unwrap();
        f.write(
            path,
            "---\nname: example\ndescription: Fixture\n---\nSafe.\n",
        );
        fs::create_dir_all(f.setup.home.join(".claude/skills/other")).unwrap();
        f.write(
            ".claude/skills/other/SKILL.md",
            "---\nname: other\ndescription: Fixture\n---\nOther skill.\n",
        );
        f.adopt_from_plan();
        let before = fs::read(f.setup.home.join(path)).unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let skill = manifest
            .master
            .skills
            .iter_mut()
            .find(|s| s.name == "example")
            .unwrap();
        let secret = RULE_CREDENTIALS[0].0.as_bytes().to_vec();
        *skill.files.values_mut().next().unwrap() = secret.clone();
        manifest
            .backup
            .insert(PathBuf::from(path), Snapshot::file(secret.clone()));
        let receipt = manifest.delivered.get_mut(Path::new(path)).unwrap();
        receipt.delivered = Snapshot::file(secret.clone());
        receipt.observed = Some(Snapshot::file(secret));
        f.setup.save(&manifest).unwrap();
        // An older build could also leave an unreferenced copy behind.
        let stale = RULE_CREDENTIALS[0].0.as_bytes();
        let stale_blob = f.setup.data.join("personal-blobs").join("0".repeat(64));
        fs::write(&stale_blob, [stale, b"old".as_slice()].concat()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&stale_blob, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let status = f.setup.status().unwrap();
        assert!(!stale_blob.exists());
        let kept = f.setup.load().unwrap().unwrap();
        assert!(kept.master.skills.iter().any(|skill| skill.name == "other"));
        assert!(kept
            .master
            .skills
            .iter()
            .all(|skill| skill.name != "example"));
        assert!(kept
            .unmanaged_skills
            .contains(Path::new(".claude/skills/example")));
        assert!(status.notes.iter().any(|n| n == "Wenlan stopped keeping these skills because a file looks like it holds a key: example. They stay in your tools."));
        assert_eq!(fs::read(f.setup.home.join(path)).unwrap(), before);
        assert_no_fixture_keys(&f.setup.data, &[], &[RULE_CREDENTIALS[0].1]);
        let report = f.sync_generated(&["A later rule.".into()]);
        assert!(report.blocked.is_empty(), "{report:?}");
        assert!(f.text(CLAUDE).contains("A later rule."));
        assert!(f
            .text(".claude/skills/other/SKILL.md")
            .contains("Other skill."));
        assert!(f
            .setup
            .status()
            .unwrap()
            .notes
            .iter()
            .all(|n| !n.contains("stopped keeping")));
        let manifest_path = f.setup.data.join(storage::MANIFEST);
        let settled = fs::read(&manifest_path).unwrap();
        f.setup.status().unwrap();
        assert_eq!(fs::read(manifest_path).unwrap(), settled);
        assert_eq!(fs::read(f.setup.home.join(path)).unwrap(), before);
    }

    #[test]
    fn rulesync_legacy_rule_and_skill_credentials_leave_the_saved_setup_in_place() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/example")).unwrap();
        f.write(
            ".claude/skills/example/SKILL.md",
            "---\nname: example\ndescription: Fixture\n---\nSafe.\n",
        );
        f.adopt_from_plan();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let skill = manifest
            .master
            .skills
            .iter_mut()
            .find(|s| s.name == "example")
            .unwrap();
        *skill.files.values_mut().next().unwrap() = RULE_CREDENTIALS[1].0.as_bytes().to_vec();
        manifest.master.shared = RULE_CREDENTIALS[0].0.into();
        f.setup.save(&manifest).unwrap();
        let path = f.setup.data.join(storage::MANIFEST);
        let before = fs::read(&path).unwrap();
        let failure = f.setup.status().unwrap_err().to_string();
        assert!(failure.contains("holds text that looks like a key"));
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn rulesync_legacy_rule_credentials_leave_the_saved_setup_in_place() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let path = f.setup.data.join(storage::MANIFEST);
        let mut state: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        state["state"]["master"]["shared"] = RULE_CREDENTIALS[0].0.into();
        let legacy_bytes = serde_json::to_vec(&state).unwrap();
        fs::write(&path, &legacy_bytes).unwrap();

        let failure = f.setup.status().unwrap_err().to_string();
        assert!(failure.contains("holds text that looks like a key"));
        assert!(!failure.contains(RULE_CREDENTIALS[0].1));
        assert_eq!(fs::read(&path).unwrap(), legacy_bytes);
    }

    #[test]
    fn ux_cli_8_empty_rule_target_is_journaled_without_creating_a_file_then_delivered_and_restored()
    {
        let fixture = Fixture::empty_rules();
        let path = fixture.setup.home.join(CLAUDE);

        let adopted = fixture.adopt_from_plan();
        assert!(!adopted.written.iter().any(|written| written == CLAUDE));
        assert!(!path.exists());
        let immediate = fixture.sync_generated(&[]);
        assert!(!path.exists());
        assert!(immediate.blocked.is_empty(), "{immediate:?}");
        assert_eq!(
            fixture
                .setup
                .load()
                .unwrap()
                .unwrap()
                .delivered
                .get(Path::new(CLAUDE))
                .map(|delivery| &delivery.delivered),
            Some(&Snapshot::Absent)
        );

        let later = fixture.sync_generated(&["Generated later.".into()]);
        assert!(
            later.written.iter().any(|written| written == CLAUDE),
            "{later:?}"
        );
        assert_eq!(
            fixture.text(CLAUDE),
            "\n## My rules\n\n- Generated later.\n"
        );

        let restored = fixture.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert!(!path.exists());
    }

    #[test]
    fn ux_cli_8_empty_rule_target_preserves_a_user_created_file_for_review() {
        let fixture = Fixture::empty_rules();
        fixture.adopt_from_plan();
        fixture.write(CLAUDE, "User-created rule.\n");

        let result = fixture.sync_generated(&["Generated later.".into()]);

        assert!(
            result
                .blocked
                .iter()
                .any(|blocked| blocked.contains(CLAUDE)),
            "{result:?}"
        );
        assert_eq!(fixture.text(CLAUDE), "User-created rule.\n");
    }

    #[test]
    fn ux_cli_8_whitespace_only_shared_rules_leave_missing_files_absent() {
        let fixture = Fixture::empty_rules();
        fs::create_dir(fixture.setup.home.join("notes")).unwrap();
        fixture.write("notes/rules.md", "\u{2003}\n");
        fixture.write(CLAUDE, "@~/notes/rules.md\n");
        fixture.adopt_from_plan();

        let report = fixture.sync_generated(&[]);

        assert!(report.blocked.is_empty(), "{report:?}");
        assert!(!fixture.setup.home.join(CODEX).exists());
    }

    fn render_fixture_tree(
        data: &Path,
        binary: &Path,
        target: &str,
        feature: &str,
        stage_input: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
        let stage = rulesync_renderer::new_stage(data)?;
        let input = stage.path().join("input");
        let output = stage.path().join("home");
        let runtime = stage.path().join("tmp");
        for path in [&input, &output, &runtime] {
            fs::create_dir(path)?;
        }
        stage_input(&input)?;
        let mut command = std::process::Command::new(binary);
        command
            .env_clear()
            .env("HOME", &output)
            .env("HOME_DIR", &output)
            .env("USERPROFILE", &output)
            .env("TMPDIR", &runtime)
            .env("DO_NOT_TRACK", "1")
            .current_dir(&output)
            .args([
                "generate",
                "--global",
                "--output-roots",
                ".",
                "--targets",
                target,
            ])
            .args(["--features", feature, "--input-roots"])
            .arg(input);
        #[cfg(windows)]
        {
            command
                .env("APPDATA", &output)
                .env("LOCALAPPDATA", &output)
                .env("TMP", &runtime)
                .env("TEMP", &runtime);
            if let Some(root) = std::env::var_os("SystemRoot") {
                command.env("SystemRoot", root);
            }
        }
        let result = command.output()?;
        if feature == "skills"
            && result.status.code() == Some(1)
            && result.stderr.starts_with(b"Invalid frontmatter in ")
        {
            return Err(rulesync_renderer::SkillRejected.into());
        }
        ensure!(
            result.status.success(),
            "{target} {feature}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let mut tree = BTreeMap::new();
        read_stage(&output, &output, &mut tree)?;
        Ok(tree)
    }

    fn render_fixture_skills(
        data: &Path,
        binary: &Path,
        target: &str,
        skills: &SkillPackages,
    ) -> Result<SkillFiles> {
        render_fixture_tree(data, binary, target, "skills", |input| {
            for (name, files) in skills {
                write_skill_files(input, name, files)?;
            }
            Ok(())
        })
    }

    #[test]
    fn rulesync_personal_settings_adopt_review_merge_and_restore() {
        let f = Fixture::new();
        let home = &f.setup.home;
        let files = [
            (
                ".claude.json",
                r#"{ "mcpServers": { "shared": {"command":"before"}, "second": {"command":"second-before"} }, "unrelated": {"keep":  true} }"#,
            ),
            (
                ".codex/config.toml",
                "# keep comment\nmodel = 'fixture' # preserve\n\n[mcp_servers.shared]\ncommand = 'before'\n",
            ),
            (
                ".gemini/settings.json",
                r#"{ "mcpServers": { "gemini-own": {"command":"gemini-local"} }, "model": {"name":"leave-alone"} }"#,
            ),
            (
                ".gemini/config/mcp_config.json",
                r#"{ "mcpServers": { "antigravity-own": {"command":"antigravity-local"} } }"#,
            ),
            (
                ".copilot/mcp-config.json",
                r#"{ "mcpServers": { "copilot-own": {"type":"stdio","command":"copilot-local"} } }"#,
            ),
            (
                ".cursor/mcp.json",
                r#"{ "mcpServers": { "shared": { "command": "cursor-only" }, "other" : { "command" : "exact" } }, "anything":  7 }"#,
            ),
            (
                ".config/opencode/opencode.jsonc",
                "// keep this comment\n{ \"mcp\": { \"servers\": { \"opencode-own\": {\"type\":\"local\", \"command\":[\"native\"]}, }, }, }\n",
            ),
            (
                ".config/muse/settings.json",
                r#"{ "schema_version": 1, "mcp_servers": { "muse-own": {"transport":"stdio","command":"muse-local"} } }"#,
            ),
            (
                ".claude/settings.json",
                r#"{ "hooks": {"SessionStart":[{"hooks":[{"type":"command","command":"before-hook"}]}]}, "permissions":{"allow":["Bash(fixture)"],"defaultMode":"default"}, "model":  "keep" }"#,
            ),
            (".codex/hooks.json", "{}\n"),
            (
                ".cursor/cli-config.json",
                r#"{ "version":1, "permissions":{"deny":["Shell(fixture)"]} }"#,
            ),
        ];
        for (path, original) in files {
            let path = home.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, original).unwrap();
        }
        let preview = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        for path in [
            ".claude.json",
            ".codex/config.toml",
            ".gemini/settings.json",
            ".gemini/config/mcp_config.json",
            ".copilot/mcp-config.json",
            ".cursor/mcp.json",
            ".config/opencode/opencode.jsonc",
            ".config/muse/settings.json",
            ".claude/settings.json",
            ".cursor/cli-config.json",
        ] {
            assert!(
                preview.files.iter().any(|change| change.path == path
                    && change.diff.contains("Import personal settings")),
                "{path}"
            );
        }
        let adopted = f
            .setup
            .adopt_using(
                &preview.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        assert!(adopted.message.contains("Imported"));
        for (path, before) in files {
            assert_eq!(
                fs::read(home.join(path)).unwrap(),
                before.as_bytes(),
                "{path}"
            );
        }

        let claude = home.join(".claude.json");
        let after = files[0].1.replace("\"before\"", "\"after\"");
        fs::write(&claude, &after).unwrap();
        let pull = f.sync_with("");
        let proposal = pull
            .proposals
            .iter()
            .find(|card| card.id.starts_with("setting-"))
            .unwrap();
        assert!(proposal.diff.contains("after"));
        assert!(proposal.diff.contains(".cursor/mcp.json"));
        assert!(proposal
            .diff
            .contains("conflicts with a separate or unreviewed entry"));
        assert_eq!(
            fs::read_to_string(home.join(".cursor/mcp.json")).unwrap(),
            files[5].1
        );

        fs::write(&claude, after.replace("\"after\"", "\"changed-again\"")).unwrap();
        let decision = PullbackDecision {
            id: proposal.id.clone(),
            action: PullbackAction::AllTools,
            file: None,
        };
        let rejected = f
            .setup
            .review_using(&decision, |root, manifest| f.sync_review(root, manifest));
        assert!(rejected.is_err());
        fs::write(&claude, &after).unwrap();
        let delivered = f
            .setup
            .review_using(&decision, |root, manifest| f.sync_review(root, manifest))
            .unwrap();
        assert!(delivered
            .blocked
            .iter()
            .any(|note| note.contains(".cursor/mcp.json")));
        for (path, _) in files
            .into_iter()
            .take(8)
            .filter(|(path, _)| *path != ".cursor/mcp.json")
        {
            assert!(
                fs::read_to_string(home.join(path))
                    .unwrap()
                    .contains("after"),
                "{path}"
            );
        }
        assert_eq!(
            fs::read_to_string(home.join(".cursor/mcp.json")).unwrap(),
            files[5].1
        );
        assert!(
            fs::read_to_string(home.join(".config/opencode/opencode.jsonc"))
                .unwrap()
                .starts_with("// keep this comment\n")
        );

        fs::write(&claude, after.replace("second-before", "second-after")).unwrap();
        let next = f.sync_with("");
        let next = next
            .proposals
            .iter()
            .find(|card| card.id.starts_with("setting-"))
            .unwrap();
        f.setup
            .review_using(
                &PullbackDecision {
                    id: next.id.clone(),
                    action: PullbackAction::AllTools,
                    file: None,
                },
                |root, manifest| f.sync_review(root, manifest),
            )
            .unwrap();
        let cursor = fs::read_to_string(home.join(".cursor/mcp.json")).unwrap();
        assert!(cursor.contains(
            "\"shared\": { \"command\": \"cursor-only\" }, \"other\" : { \"command\" : \"exact\" }"
        ));
        assert!(cursor.contains("second-after"));
        assert!(cursor.contains("\"anything\":  7"));

        let settings = home.join(".claude/settings.json");
        fs::write(&settings, files[8].1.replace("before-hook", "after-hook")).unwrap();
        let pull = f.sync_with("");
        let hook = pull
            .proposals
            .iter()
            .find(|card| card.diff.contains("after-hook"))
            .unwrap();
        f.setup
            .review_using(
                &PullbackDecision {
                    id: hook.id.clone(),
                    action: PullbackAction::AllTools,
                    file: None,
                },
                |root, manifest| f.sync_review(root, manifest),
            )
            .unwrap();
        assert!(fs::read_to_string(home.join(".codex/hooks.json"))
            .unwrap()
            .contains("after-hook"));
        fs::write(
            &settings,
            files[8]
                .1
                .replace("before-hook", "after-hook")
                .replace("\"defaultMode\":\"default\"", "\"defaultMode\":\"plan\""),
        )
        .unwrap();
        let pull = f.sync_with("");
        let permission = pull
            .proposals
            .iter()
            .find(|card| card.diff.contains("defaultMode"))
            .unwrap();
        assert!(permission.diff.contains("No other enrolled tool"));
        f.setup
            .review_using(
                &PullbackDecision {
                    id: permission.id.clone(),
                    action: PullbackAction::ToolOnly,
                    file: None,
                },
                |root, manifest| f.sync_review(root, manifest),
            )
            .unwrap();
        let clean = f.sync_with("");
        assert!(
            clean.proposals.is_empty() && clean.written.is_empty() && clean.blocked.is_empty(),
            "{clean:?}"
        );

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        for (path, before) in files {
            let original = if path == ".claude/settings.json" {
                before.replace("\"defaultMode\":\"default\"", "\"defaultMode\":\"plan\"")
            } else {
                before.to_owned()
            };
            assert_eq!(
                fs::read(home.join(path)).unwrap(),
                original.as_bytes(),
                "{path}"
            );
        }
    }

    #[test]
    fn rulesync_personal_settings_summarizes_refused_hooks_and_permissions_without_review() {
        let f = Fixture::new();
        let settings = f.setup.home.join(".claude/settings.json");
        let original = r#"{"hooks":{"SessionStart":[
            {"hooks":[{"type":"command","command":"curl --user person:pass"}]},
            {"hooks":[{"type":"command","command":"mysql -p hunter2"}]},
            {"hooks":[{"type":"command","command":"curl --password=fixture-secret"}]}
        ]},"permissions":{"allow":[
            "Bash(mysql -p hunter2)",
            "Bash(curl -u person:pass)"
        ]}}"#;
        fs::write(&settings, original).unwrap();

        let preview = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert_eq!(preview.kept_in_place.len(), 1, "{preview:?}");
        assert_eq!(preview.kept_in_place[0].tool, "claudecode");
        assert_eq!(preview.kept_in_place[0].count, 5);
        assert!(!preview
            .notes
            .iter()
            .any(|note| note.contains("skipped hook") || note.contains("skipped permission")));

        f.setup
            .adopt_using(
                &preview.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        let report = f.sync_with("");
        assert!(report.blocked.is_empty(), "{report:?}");
        assert_eq!(report.kept_in_place.len(), 1, "{report:?}");
        assert_eq!(report.kept_in_place[0].tool, "claudecode");
        assert_eq!(report.kept_in_place[0].count, 5);
        assert_eq!(fs::read_to_string(&settings).unwrap(), original);

        let status = f.setup.status().unwrap();
        assert!(status.in_sync, "{status:?}");
        assert_eq!(
            status
                .tools
                .iter()
                .find(|tool| tool.tool.id == "claude-code")
                .unwrap()
                .state,
            RulesToolState::UpToDate,
            "{status:?}"
        );
    }

    #[test]
    fn rulesync_personal_settings_rejects_literals_in_sources_journal_and_pullback() {
        fn contains_sentinel(dir: &Path) -> bool {
            fs::read_dir(dir).unwrap().any(|entry| {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    contains_sentinel(&path)
                } else {
                    let bytes = fs::read(path).unwrap();
                    let content = String::from_utf8_lossy(&bytes);
                    ["synthetic-sentinel", "u:q4", "SYNTHETIC_TOKEN"]
                        .iter()
                        .any(|value| content.contains(value))
                }
            })
        }
        let f = Fixture::new();
        let home = &f.setup.home;
        let codex = home.join(".codex/config.toml");
        let cursor = home.join(".cursor/mcp.json");
        fs::create_dir_all(cursor.parent().unwrap()).unwrap();
        let original = r#"{ "mcpServers": {
            "held":{"command":"example","env":{"UNLABELED":"synthetic-sentinel-env"}},
            "synthetic-sentinel-arg-name":{"command":"curl","args":["--user","u:q4"]},
            "password":{"command":"example","args":["--password=synthetic-sentinel-pass"]},
            "bare":{"command":"example","args":["synthetic-sentinel-bare"]},
            "header":{"url":"https://example.invalid/mcp","headers":{"X-Custom":"synthetic-sentinel-header"}},
            "header-reference":{"url":"https://example.invalid/mcp","headers":{"Authorization":"Bearer ${SHARED_API_TOKEN}"}},
            "userinfo":{"url":"https://u:q4@example.invalid/mcp"},
            "key-field":{"command":"example","key":"synthetic-sentinel-key"},
            "direct-auth":{"command":"example","bearer":"u:q4"},
            "unverified-field":{"command":"example","opaque":"synthetic-sentinel-opaque"},
            "env-reference":{"command":"example","env":{"API_KEY":"${SHARED_API_TOKEN}"}},
            "good":{"command":"before"}
        }, "sessionToken":"synthetic-sentinel-unrelated" }"#;
        let claude = home.join(".claude.json");
        let hooks = home.join(".claude/settings.json");
        fs::write(&hooks, r#"{"hooks":{"SessionStart":[
            {"matcher":"one","hooks":[{"type":"command","command":"curl --user u:q4"}]},
            {"matcher":"two","hooks":[{"type":"command","command":"curl -uu:q4"}]},
            {"matcher":"three","hooks":[{"type":"command","command":"curl --password=synthetic-sentinel-hook"}]},
            {"matcher":"four","hooks":[{"type":"command","command":"curl --oauth2-bearer ${SYNTHETIC_TOKEN}"}]}
        ]},"permissions":{"allow":[
            "Bash(mysql -p synthetic-sentinel-permission)",
            "Bash(curl -u user:password)"
        ]}}"#).unwrap();
        fs::write(&claude, original).unwrap();
        fs::write(&codex, b"# safe fixture\n").unwrap();
        let cursor_original = r#"{ "mcpServers": {"other":{"command":"local"}}, "account":{"password":"synthetic-sentinel-other"} }"#;
        fs::write(&cursor, cursor_original).unwrap();

        let preview = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let shown = serde_json::to_string(&preview).unwrap();
        assert_eq!(preview.kept_in_place.len(), 1);
        assert_eq!(preview.kept_in_place[0].tool, "claudecode");
        assert_eq!(preview.kept_in_place[0].count, 15);
        assert!(!preview
            .notes
            .iter()
            .any(|note| note.contains("skipped hook")));
        assert!(!preview
            .notes
            .iter()
            .any(|note| note.contains("skipped MCP server")));
        assert!(shown.contains("cannot write or back up"));
        assert!(!shown.contains("synthetic-sentinel"));
        assert!(!shown.contains("u:q4") && !shown.contains("SYNTHETIC_TOKEN"));
        assert!(!f.setup.data.join("personal.json").exists());

        let changed = original.replace("\"before\"", "\"stale\"");
        fs::write(&claude, &changed).unwrap();
        assert!(f
            .setup
            .adopt_using(
                &preview.token,
                fixture_rule_renderer,
                fixture_skill_renderer
            )
            .is_err());
        assert!(!f.setup.data.join("personal.json").exists());
        fs::write(&claude, original).unwrap();
        f.setup
            .adopt_using(
                &preview.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        assert_eq!(fs::read_to_string(&claude).unwrap(), original);
        let status = f.setup.status().unwrap();
        assert!(status.in_sync, "{status:?}");
        assert_eq!(
            status
                .tools
                .iter()
                .find(|tool| tool.tool.id == "claude-code")
                .unwrap()
                .state,
            RulesToolState::UpToDate,
            "{status:?}"
        );

        let risky = original.replace("\"before\"", "\"fixture --token synthetic-sentinel-edit\"");
        fs::write(&claude, &risky).unwrap();
        let result = f.sync_with("");
        assert!(result.proposals.is_empty());
        let report = serde_json::to_string(&result).unwrap();
        assert!(result.blocked.is_empty(), "{result:?}");
        assert_eq!(
            result
                .kept_in_place
                .iter()
                .map(|kept| kept.count)
                .sum::<usize>(),
            // The risky edit adds one refused Claude entry.
            16
        );
        assert_eq!(
            result
                .kept_in_place
                .iter()
                .find(|kept| kept.tool == "claudecode")
                .unwrap()
                .count,
            16
        );
        assert!(!report.contains("synthetic-sentinel"));
        assert!(!report.contains("u:q4") && !report.contains("SYNTHETIC_TOKEN"));
        assert!(!contains_sentinel(&f.setup.data));

        let safe_edit = original.replace("\"before\"", "\"after\"");
        fs::write(&claude, &safe_edit).unwrap();
        let pull = f.sync_with("");
        let card = pull
            .proposals
            .iter()
            .find(|card| card.id.starts_with("setting-"))
            .unwrap();
        let reviewed = f
            .setup
            .review_using(
                &PullbackDecision {
                    id: card.id.clone(),
                    action: PullbackAction::AllTools,
                    file: None,
                },
                |root, manifest| f.sync_review(root, manifest),
            )
            .unwrap();
        // The Cursor file holds other text that may be a key, so the shared server is
        // written into it as one entry and the file is never copied whole.
        assert!(
            reviewed
                .written
                .iter()
                .any(|path| path == ".cursor/mcp.json"),
            "{reviewed:?}"
        );
        let cursor_now = fs::read_to_string(&cursor).unwrap();
        assert!(cursor_now.contains("\"after\""), "{cursor_now}");
        assert!(cursor_now.contains("\"password\":\"synthetic-sentinel-other\""));
        assert_eq!(fs::read_to_string(&claude).unwrap(), safe_edit);
        assert!(fs::read_to_string(&codex).unwrap().contains("after"));
        assert!(!contains_sentinel(&f.setup.data));
        assert!(f.setup.restore().unwrap().blocked.is_empty());
        assert_eq!(fs::read(&codex).unwrap(), b"# safe fixture\n");
        assert_eq!(fs::read_to_string(&cursor).unwrap(), cursor_original);
    }

    #[test]
    fn rulesync_personal_settings_blocks_only_the_conflicting_entry_and_retries() {
        let f = Fixture::new();
        let home = &f.setup.home;
        let jsonc = Path::new(".config/opencode/opencode.jsonc");
        f.write(".config/opencode/AGENTS.md", "OpenCode rules.\n");
        let claude = home.join(".claude.json");
        let codex = home.join(".codex/config.toml");
        let cursor = home.join(".cursor/mcp.json");
        fs::create_dir_all(cursor.parent().unwrap()).unwrap();
        fs::write(&cursor, "{}\n").unwrap();
        fs::write(
            &claude,
            r#"{"mcpServers":{"example":{"command":"before"}}}"#,
        )
        .unwrap();
        let preview = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(
                &preview.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        fs::write(&claude, r#"{"mcpServers":{"example":{"command":"after"}}}"#).unwrap();
        let pull = f.sync_with("");
        let card = pull
            .proposals
            .iter()
            .find(|card| card.id.starts_with("setting-"))
            .unwrap();
        let independent = "# independent\n[mcp_servers.example]\ncommand = 'occupied'\n\n[mcp_servers.other]\ncommand = 'unrelated' # exact spelling\n";
        let result = f
            .setup
            .review_using(
                &PullbackDecision {
                    id: card.id.clone(),
                    action: PullbackAction::AllTools,
                    file: None,
                },
                |root, manifest| {
                    // The independent tool wrote the name after the decision was saved.
                    fs::write(&codex, independent)?;
                    assert!(manifest.personal_settings.contains_key(jsonc));
                    fs::write(home.join(jsonc.with_extension("json")), "{}")?;
                    f.sync_review(root, manifest)
                },
            )
            .unwrap();
        assert!(result.blocked.iter().any(
            |reason| reason.contains(".codex/config.toml") && reason.contains("unowned entry")
        ));
        assert_eq!(fs::read_to_string(&codex).unwrap(), independent);
        assert!(!home.join(jsonc).exists());
        assert!(fs::read_to_string(&cursor).unwrap().contains("after"));

        let coincident = "[mcp_servers.example]\ncommand = 'after'\nargs = []\n";
        fs::write(&codex, coincident).unwrap();
        let result = f.sync_with("");
        assert!(result.blocked.iter().any(
            |reason| reason.contains(".codex/config.toml") && reason.contains("unowned entry")
        ));
        assert_eq!(fs::read_to_string(&codex).unwrap(), coincident);
        fs::remove_file(home.join(jsonc.with_extension("json"))).unwrap();

        fs::write(
            &codex,
            "# independent\n[mcp_servers.other]\ncommand = 'unrelated' # exact spelling\n",
        )
        .unwrap();
        let retry = f.sync_with("");
        assert!(home.join(jsonc).is_file());
        assert!(
            retry
                .written
                .iter()
                .any(|path| Path::new(path) == Path::new(".codex/config.toml")),
            "{retry:?}"
        );
        assert!(fs::read_to_string(&codex)
            .unwrap()
            .contains("command = 'unrelated' # exact spelling"));
        assert!(fs::read_to_string(&codex).unwrap().contains("after"));
    }

    #[test]
    fn rulesync_personal_settings_stays_home_scoped_and_offers_new_entries() {
        let f = Fixture::new();
        let home = &f.setup.home;
        let project = home.join("projects/demo/.claude");
        fs::create_dir_all(&project).unwrap();
        let foreign = r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"fixture-project-only"}]}]}}"#;
        fs::write(project.join("settings.json"), foreign).unwrap();
        let team = f.setup.data.join("team/.rulesync");
        fs::create_dir_all(&team).unwrap();
        fs::write(team.join("hooks.json"), foreign).unwrap();
        let preview = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert!(!serde_json::to_string(&preview)
            .unwrap()
            .contains("fixture-project-only"));
        f.setup
            .adopt_using(
                &preview.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();

        let path = home.join(".claude/settings.json");
        fs::write(
            &path,
            foreign.replace("fixture-project-only", "fixture-personal"),
        )
        .unwrap();
        let sync = f.sync_with("");
        assert!(sync.message.contains("1 additional personal setting"));
        assert!(sync.proposals.is_empty());
        assert_eq!(
            fs::read_to_string(project.join("settings.json")).unwrap(),
            foreign
        );
        assert!(!home.join(".codex/hooks.json").exists());
        let adoption = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert!(adoption
            .files
            .iter()
            .any(|file| file.path == ".claude/settings.json"));
        assert!(!serde_json::to_string(&adoption)
            .unwrap()
            .contains("fixture-project-only"));
        f.setup
            .adopt_using(
                &adoption.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        assert!(!f
            .sync_with("")
            .message
            .contains("additional personal setting"));
    }

    #[test]
    fn rulesync_personal_settings_review_preserves_native_approval_and_mode() {
        use wenlan_core::rulesync_settings::personal::{project, Catalog, Feature};

        let f = Fixture::new();
        let home = &f.setup.home;
        let catalog = Catalog::read(home).unwrap();
        for (path, policy) in [
            (
                ".claude/settings.json",
                r#"{"permissions":{"defaultMode":"plan"}}"#,
            ),
            (".codex/config.toml", "approval_policy = 'on-request'\n"),
            (
                ".gemini/settings.json",
                r#"{"tools":{"allowed":["read_file"]}}"#,
            ),
            (
                ".gemini/antigravity-cli/settings.json",
                r#"{"permissions":{"deny":["run_command"]}}"#,
            ),
            (
                ".copilot/settings.json",
                r#"{"defaultPermissionMode":"prompt"}"#,
            ),
            (
                ".cursor/cli-config.json",
                r#"{"permissions":{"deny":["Shell(private)"]}}"#,
            ),
            (
                ".config/opencode/opencode.json",
                r#"{"permission":{"bash":"ask"}}"#,
            ),
        ] {
            let from = catalog
                .locations
                .iter()
                .find(|loc| loc.path == Path::new(path))
                .unwrap();
            let doc = from.document(Some(policy.as_bytes())).unwrap();
            let entry = doc.reviewable_entries(from.tool).next().unwrap();
            assert_eq!(entry.key.feature, Feature::Permission);
            for to in &catalog.locations {
                let schema = (to.tool == "opencode").then_some(br#"{"permissions":[]}"#.as_slice());
                let current = to.document(schema).unwrap();
                assert!(
                    project(from, to, entry, &current).is_none(),
                    "{} -> {}",
                    from.tool,
                    to.tool
                );
            }
        }

        let opencode = home.join(".config/opencode/opencode.jsonc");
        let legacy = home.join(".config/opencode/opencode.json");
        let claude = home.join(".claude/settings.json");
        let codex = home.join(".codex/hooks.json");
        fs::create_dir_all(opencode.parent().unwrap()).unwrap();
        let broad = r#"{"action":"shell","resource":"*","effect":"allow"}"#;
        let deny = r#"{"action":"shell","resource":"private *","effect":"deny"}"#;
        let policy = |rules| format!(r#"{{"permissions":[{rules}]}}"#);
        fs::write(&opencode, policy(format!("{broad},{deny}"))).unwrap();
        fs::write(&legacy, r#"{"permission":{"bash":"allow"}}"#).unwrap();
        let hooks = r#"{"hooks":{
            "PreToolUse":[{"hooks":[{"type":"command","command":"before-approval"}]}],
            "SessionStart":[{"hooks":[{"type":"command","command":"before-start"}]}]}}"#;
        fs::write(&claude, hooks).unwrap();
        fs::write(&codex, "{}").unwrap();
        let preview = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(
                &preview.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        let review = |path: &str, name: &str, action| {
            let result = f.sync_with("");
            let proposal = result
                .proposals
                .iter()
                .find(|card| card.files == [path] && card.diff.contains(name))
                .unwrap_or_else(|| panic!("missing {path} {name}: {result:?}"));
            assert!(
                !proposal.diff.contains("All-tools delivery"),
                "{proposal:?}"
            );
            // Only hook cards are kept from an AI caller's review.
            assert_eq!(
                f.setup.hook_review(&proposal.id).unwrap(),
                path == ".claude/settings.json",
                "{proposal:?}"
            );
            f.setup
                .review_using(
                    &PullbackDecision {
                        id: proposal.id.clone(),
                        action,
                        file: None,
                    },
                    |root, manifest| f.sync_review(root, manifest),
                )
                .unwrap()
        };

        let reordered = policy(format!("{deny},{broad}"));
        fs::write(&opencode, &reordered).unwrap();
        review(
            ".config/opencode/opencode.jsonc",
            "permissions",
            PullbackAction::Dismiss,
        );
        assert_eq!(fs::read_to_string(&opencode).unwrap(), reordered);
        let narrowed = policy(deny.to_owned());
        fs::write(&opencode, &narrowed).unwrap();
        review(
            ".config/opencode/opencode.jsonc",
            "permissions",
            PullbackAction::Dismiss,
        );
        assert_eq!(fs::read_to_string(&opencode).unwrap(), narrowed);

        let restricted = r#"{"permission":{"bash":{"*":"deny","git status":"ask"}}}"#;
        fs::write(&legacy, restricted).unwrap();
        review(
            ".config/opencode/opencode.json",
            "permission",
            PullbackAction::Dismiss,
        );
        assert_eq!(fs::read_to_string(&legacy).unwrap(), restricted);

        let after = hooks.replace("before-approval", "after-approval");
        fs::write(&claude, &after).unwrap();
        review(
            ".claude/settings.json",
            "after-approval",
            PullbackAction::AllTools,
        );
        assert_eq!(fs::read_to_string(&codex).unwrap(), "{}");

        let after = after.replace("before-start", "after-start");
        fs::write(&claude, &after).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&claude, fs::Permissions::from_mode(0o640)).unwrap();
        }
        let sync = f.sync_with("");
        let proposal = sync
            .proposals
            .iter()
            .find(|card| card.diff.contains("after-start"))
            .unwrap();
        f.setup
            .review_using(
                &PullbackDecision {
                    id: proposal.id.clone(),
                    action: PullbackAction::Dismiss,
                    file: None,
                },
                |root, manifest| f.sync_review(root, manifest),
            )
            .unwrap();
        assert!(fs::read_to_string(&claude)
            .unwrap()
            .contains("before-start"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                fs::metadata(&claude).unwrap().permissions().mode() & 0o777,
                0o640
            );
        }
    }

    #[test]
    fn rulesync_personal_settings_restore_owns_only_recorded_entries() {
        let f = Fixture::new();
        let claude = ".claude.json";
        let codex = ".codex/config.toml";
        let copilot = ".copilot/hooks/copilot-hooks.json";
        let parent = Path::new(".copilot/hooks");
        let cursor = ".cursor/mcp.json";
        let original =
            r#"{"mcpServers":{"shared":{"command":"before"},"removed":{"command":"local"}}}"#;
        let base = "# user comment\r\nmodel = 'keep'\n\r\n[mcp_servers.shared]\r\ncommand = 'before'\r\n\n[unrelated]\r\nother = 'original'\n";
        let hook =
            r#"{"version":1,"hooks":{"sessionStart":[{"type":"command","bash":"local-hook"}]}}"#;
        fs::create_dir_all(f.setup.home.join(parent)).unwrap();
        fs::create_dir_all(f.setup.home.join(".cursor")).unwrap();
        f.write(claude, original);
        f.write(codex, base);
        f.write(copilot, hook);
        f.write(cursor, r#"{"mcpServers":{"linked":{"command":"fixture"}}}"#);
        let hard_link = f.setup.home.join("settings-link.json");
        fs::hard_link(f.setup.home.join(cursor), &hard_link).unwrap();

        let preview = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let linked_listed = preview
            .notes
            .iter()
            .any(|note| note.contains(cursor) && note.contains("hard link"));
        let linked_offered = preview.files.iter().any(|change| change.path == cursor);
        f.setup
            .adopt_using(
                &preview.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        let review = |needle: &str, action| {
            let result = f.sync_with("");
            let proposal = result
                .proposals
                .iter()
                .find(|card| card.diff.contains(needle))
                .unwrap_or_else(|| panic!("missing {needle}: {result:?}"));
            f.setup
                .review_using(
                    &PullbackDecision {
                        id: proposal.id.clone(),
                        action,
                        file: None,
                    },
                    |root, manifest| f.sync_review(root, manifest),
                )
                .unwrap()
        };

        let independent = base.replace("other = 'original'", "other = 'unowned'");
        f.write(codex, &independent);
        let shared = original.replace("before", "after");
        f.write(claude, &shared);
        review("after", PullbackAction::AllTools);
        let delivered = f.text(codex);
        let kept_layout = delivered
            .starts_with("# user comment\r\nmodel = 'keep'\n\r\n[mcp_servers.shared]\r\n")
            && delivered.ends_with("\r\n\n[unrelated]\r\nother = 'unowned'\n")
            && delivered.contains("after");
        let manifest = f.setup.load().unwrap().unwrap();
        let receipt = &manifest.delivered[Path::new(codex)];
        let receipt_claimed_sibling = snapshot_mentions(&receipt.delivered, b"unowned");

        let edited = delivered
            .replace("after", "dismissed")
            .replace("'unowned'", "'newest'");
        f.write(codex, &edited);
        review("dismissed", PullbackAction::Revert);
        let dismissed = f.text(codex);
        assert!(dismissed.contains("after") && dismissed.contains("'newest'"));

        let deletion = shared.replace(",\"removed\":{\"command\":\"local\"}", "");
        f.write(claude, &deletion);
        review("removed", PullbackAction::ToolOnly);
        fs::remove_dir_all(f.setup.home.join(parent)).unwrap();
        review("local-hook", PullbackAction::Dismiss);
        let parent_claimed = f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .delivered
            .contains_key(parent);

        let result = f.setup.restore().unwrap();
        assert!(
            result.blocked.is_empty()
                && linked_listed
                && !linked_offered
                && kept_layout
                && !receipt_claimed_sibling
                && !parent_claimed,
            "restore={result:?}, hard-link notice={linked_listed}, hard link offered={linked_offered}, mixed endings retained={kept_layout} in {delivered:?}, receipt captured sibling={receipt_claimed_sibling}, receipt captured parent={parent_claimed}"
        );
        assert_eq!(f.text(codex), base.replace("'original'", "'newest'"));
        assert_eq!(f.text(claude), deletion.replace("after", "before"));
        assert!(f.text(copilot).contains("local-hook"));
        assert_eq!(
            fs::read(hard_link).unwrap(),
            fs::read(f.setup.home.join(cursor)).unwrap()
        );

        fn snapshot_mentions(snapshot: &Snapshot, needle: &[u8]) -> bool {
            matches!(snapshot, Snapshot::File { bytes, .. }
                if bytes.windows(needle.len()).any(|part| part == needle))
        }
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_personal_settings_journal_keeps_the_prior_setup_recoverable() {
        const CLAUDE_SETTINGS: &str = ".claude.json";
        const CODEX_SETTINGS: &str = ".codex/config.toml";
        const CLAUDE_BEFORE: &str = r#"{"mcpServers":{"shared":{"command":"before"}}}"#;
        const CODEX_BEFORE: &str = "[mcp_servers.shared]\ncommand = 'before'\n";
        let recover_and_sync = |f: &Fixture| {
            {
                let mut state = f.setup.load().unwrap().unwrap();
                let root = FileRoot::open_home(&f.setup.home).unwrap();
                let _lock = f.setup.lock().unwrap();
                f.setup.recover(&root, &mut state).unwrap();
            }
            let synced = f.sync_with("<!-- earlier tools still sync -->\n");
            assert!(synced.blocked.is_empty(), "{synced:?}");
            for path in [CLAUDE, CODEX] {
                assert!(f
                    .text(path)
                    .starts_with("<!-- earlier tools still sync -->\n"));
            }
        };

        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(CODEX_SETTINGS, CODEX_BEFORE);
        run9_crash_during_file_apply(&f, "journaled:config.toml");
        let interrupted = f.setup.load().unwrap().unwrap();
        assert!(interrupted.adopted && !interrupted.pending.is_empty());
        assert!(!interrupted
            .personal_settings
            .contains_key(Path::new(CODEX_SETTINGS)));
        recover_and_sync(&f);
        let recovered = f.setup.load().unwrap().unwrap();
        assert!(
            recovered.adopted
                && recovered.pending.is_empty()
                && recovered.extension_paths.is_empty()
        );
        assert!(!recovered
            .personal_settings
            .contains_key(Path::new(CODEX_SETTINGS)));
        assert_eq!(f.text(CODEX_SETTINGS), CODEX_BEFORE);

        let review_fixture = || {
            let f = Fixture::new();
            f.write(CLAUDE_SETTINGS, CLAUDE_BEFORE);
            f.write(CODEX_SETTINGS, CODEX_BEFORE);
            f.adopt_from_plan();
            f.write(CLAUDE_SETTINGS, &CLAUDE_BEFORE.replace("before", "after"));
            let proposal = f
                .sync_with("")
                .proposals
                .into_iter()
                .find(|card| card.diff.contains(CODEX_SETTINGS))
                .unwrap();
            let decision = PullbackDecision {
                id: proposal.id,
                action: PullbackAction::AllTools,
                file: None,
            };
            (f, decision)
        };
        for point in ["journaled", "before-incoming", "staged", "displaced"] {
            let (f, decision) = review_fixture();
            run_file_apply_child(&f, &format!("{point}:config.toml"), Some(&decision.id));
            let interrupted = f.setup.load().unwrap().unwrap();
            assert!(
                interrupted.adopted && !interrupted.pending.is_empty(),
                "{point}"
            );
            recover_and_sync(&f);
            assert!(f.text(CODEX_SETTINGS).contains("after"), "{point}");
            assert!(
                f.setup.load().unwrap().unwrap().pending.is_empty(),
                "{point}"
            );
        }

        let (f, decision) = review_fixture();
        let mut root = FileRoot::open_home(&f.setup.home).unwrap();
        root.simulate_cross_volume = true;
        let displaced = f.setup.data.join("personal-displaced");
        let count = || fs::read_dir(&displaced).map_or(0, Iterator::count);
        let before = count();
        let outcome = f
            .setup
            .review_using(&decision, |_, manifest| f.sync_review(&root, manifest))
            .unwrap();
        assert!(
            outcome
                .blocked
                .iter()
                .any(|note| { note.contains(CODEX_SETTINGS) && note.contains("same volume") }),
            "{outcome:?}"
        );
        let state = f.setup.load().unwrap().unwrap();
        assert!(state.adopted && state.pending.is_empty() && state.stages.is_empty());
        assert_eq!(count(), before);
        assert_eq!(f.text(CODEX_SETTINGS), CODEX_BEFORE);
    }

    fn personal_targets_round_trip(binary: Option<&Path>) {
        const DESCRIPTION: &str = "Use a headless CLI for agent-to-agent communication, including prompt and session workflows, session scoping, queueing, permissions, output formats, system-prompt overrides, and multi-agent flows with branching decisions and explicit boundaries.";
        const METADATA: &str = "---\r\nname: metadata-rich\r\ndescription: Native skill metadata\r\nversion: '1.2.3'\r\nargument-hint: '<topic>'\r\nallowed-tools:\r\n  - Read\r\n---\r\n\r\nOriginal body.\r\n";
        const ASSET: &str = "Original guide.  \r\n";
        let f = Fixture::new();
        let mut originals = BTreeMap::new();
        let install = |path: &Path, data: &str| {
            let path = f.setup.home.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        };
        for target in PERSONAL_TARGETS {
            let rules = Path::new(target.rules.destination);
            let overlay = if target.id == "claudecode" {
                format!("@~/.agents/AGENTS.md\n{} only.\n", target.id)
            } else if matches!(target.id, "opencode" | "cursor" | "antigravity-ide") {
                format!("<!-- {} only. -->\n\n{SHARED}", target.id)
            } else {
                format!("{} only.\n", target.id)
            };
            install(rules, &overlay);
            originals.insert(rules.to_owned(), overlay.into_bytes());
            let folder = Path::new(target.skills.destination).join("example");
            for (leaf, content) in [
                (
                    "SKILL.md",
                    format!("---\nname: example\ndescription: {DESCRIPTION}\n---\n\nBody.\n"),
                ),
                ("guide.txt", format!("{} guide.\n", target.id)),
            ] {
                let path = folder.join(leaf);
                install(&path, &content);
                originals.insert(path, content.into_bytes());
            }
            for (leaf, content) in [("SKILL.md", METADATA), ("guide.txt", ASSET)] {
                let path = Path::new(target.skills.destination)
                    .join("metadata-rich")
                    .join(leaf);
                install(&path, content);
                originals.insert(path, content.as_bytes().to_vec());
            }
        }
        let render_rules = |target: &str, source: &str| {
            let spec = personal_target(target).unwrap().rules;
            let staged = if let Some(binary) = binary {
                render_fixture_tree(&f.setup.data, binary, spec.renderer, "rules", |input| {
                    write_root_rule(input, source)
                })?
            } else {
                BTreeMap::from([(PathBuf::from(spec.staged), source.as_bytes().to_vec())])
            };
            personal_rule_destination(spec, staged)
        };
        let render_skills = |renderer: &str, skills: &SkillPackages| {
            if let Some(binary) = binary {
                render_fixture_skills(&f.setup.data, binary, renderer, skills)
            } else {
                fixture_skill_renderer(renderer, skills)
            }
        };
        let sync = |root: &FileRoot, manifest: &mut Manifest| {
            f.setup.sync_locked(
                root,
                manifest,
                &crate::skill_grow::tfl(&[]),
                render_rules,
                render_skills,
            )
        };
        let run_sync = || {
            let _lock = f.setup.lock().unwrap();
            let root = FileRoot::open_home(&f.setup.home).unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            sync(&root, &mut manifest).unwrap()
        };
        let plan = f
            .setup
            .preview_adoption_using(render_rules, render_skills)
            .unwrap();
        let adopted = f
            .setup
            .adopt_using(&plan.token, render_rules, render_skills)
            .unwrap();
        let written = adopted.written.iter().collect::<BTreeSet<_>>();
        assert_eq!(written.len(), adopted.written.len());
        assert_eq!(f.setup.delivery_status().len(), PERSONAL_TARGETS.len());
        for target in PERSONAL_TARGETS {
            let rules = f.text(target.rules.destination);
            assert!(rules.contains("One rule."));
            assert!(rules.contains(&format!("{} only.", target.id)));
            assert!(f.setup.delivery_status()[target.agent].at.is_some());
            let folder = Path::new(target.skills.destination).join("metadata-rich");
            let skill = plan
                .skills
                .iter()
                .find(|skill| Path::new(&skill.path) == folder)
                .unwrap();
            assert!(
                skill
                    .byte_copy_reason
                    .as_deref()
                    .is_some_and(|reason| reason.contains("version")),
                "{skill:?}"
            );
            assert_eq!(
                fs::read(f.setup.home.join(&folder).join("SKILL.md")).unwrap(),
                METADATA.as_bytes()
            );
            assert_eq!(
                fs::read(f.setup.home.join(&folder).join("guide.txt")).unwrap(),
                ASSET.as_bytes()
            );
            if let Some(binary) = binary {
                let installed = Path::new(target.skills.destination).join("example/SKILL.md");
                let skill = plan
                    .skills
                    .iter()
                    .find(|skill| Path::new(&skill.path) == installed.parent().unwrap())
                    .unwrap();
                assert_eq!(skill.byte_copy_reason, None, "{}", target.id);
                let original = &originals[&installed];
                let staged = render_fixture_tree(
                    &f.setup.data,
                    binary,
                    target.skills.renderer,
                    "skills",
                    |input| {
                        write_skill_files(
                            input,
                            "example",
                            &BTreeMap::from([("SKILL.md".into(), original.clone())]),
                        )
                    },
                )
                .unwrap();
                let rendered = &staged[&Path::new(target.skills.staged).join("example/SKILL.md")];
                assert!(rendered.ends_with(b"Body.\n"));
                let frontmatter_end = rendered
                    .windows(5)
                    .position(|window| window == b"\n---\n")
                    .unwrap()
                    + 5;
                let mut expected = rendered[..frontmatter_end].to_vec();
                expected.extend_from_slice(b"\nBody.\n");
                assert_eq!(
                    fs::read(f.setup.home.join(&installed)).unwrap(),
                    expected,
                    "{}",
                    target.id
                );
                let shown = plan
                    .files
                    .iter()
                    .find(|file| Path::new(&file.path) == installed)
                    .unwrap();
                let (_, _, diff) = describe_change(
                    &shown.path,
                    std::str::from_utf8(original).unwrap(),
                    std::str::from_utf8(&expected).unwrap(),
                );
                assert_eq!(shown.diff, diff, "{}", target.id);
            }
        }
        let fresh = run_sync();
        assert!(
            fresh.written.is_empty() && fresh.proposals.is_empty() && fresh.blocked.is_empty(),
            "{fresh:?}"
        );

        for (source, change, action) in [
            (
                ".gemini/config/GEMINI.md",
                "Antigravity local addition.\n",
                PullbackAction::ToolOnly,
            ),
            (
                ".config/muse/AGENTS.md",
                "Shared from Muse Code.\n",
                PullbackAction::AllTools,
            ),
        ] {
            f.write(source, &format!("{}{change}", f.text(source)));
            let pending = run_sync();
            let [card] = pending.proposals.as_slice() else {
                panic!("expected one proposal, got {pending:?}");
            };
            assert_eq!(Path::new(&card.files[0]), Path::new(source));
            assert!(card.diff.contains(change.trim()));
            let applied = f
                .setup
                .review_using(
                    &PullbackDecision {
                        id: card.id.clone(),
                        action,
                        file: None,
                    },
                    sync,
                )
                .unwrap();
            assert!(
                applied.blocked.is_empty() && applied.proposals.is_empty(),
                "{applied:?}"
            );
            for target in PERSONAL_TARGETS {
                let path = target.rules.destination;
                let copies = f.text(path).matches(change.trim()).count();
                assert_eq!(
                    copies,
                    usize::from(action == PullbackAction::AllTools || path == source),
                    "{path}"
                );
            }
        }
        assert!(run_sync().proposals.is_empty());

        let edited_skill = METADATA.replace("Original body.", "Reviewed change.");
        let edited_asset = "Reviewed guide.  \r\n";
        f.write(".cursor/skills/metadata-rich/SKILL.md", &edited_skill);
        f.write(".cursor/skills/metadata-rich/guide.txt", edited_asset);
        let pending = run_sync();
        assert!(
            pending
                .blocked
                .iter()
                .any(|path| path.contains("metadata-rich")),
            "{pending:?}"
        );
        {
            let proposal = rulesync_registry::accept_only_tool_proposal(
                &f.setup,
                Some(wenlan_types::rulesync_skill::SavedSkillScope::Shared),
                render_skills,
            )
            .unwrap();
            assert_eq!(proposal.name, "metadata-rich");
        }
        let approved = run_sync();
        assert!(approved.blocked.is_empty(), "{approved:?}");
        for target in PERSONAL_TARGETS {
            let folder = f
                .setup
                .home
                .join(target.skills.destination)
                .join("metadata-rich");
            assert_eq!(
                fs::read(folder.join("SKILL.md")).unwrap(),
                edited_skill.as_bytes(),
                "{}",
                target.id
            );
            assert_eq!(
                fs::read(folder.join("guide.txt")).unwrap(),
                edited_asset.as_bytes(),
                "{}",
                target.id
            );
        }
        let settled = run_sync();
        assert!(
            settled.written.is_empty() && settled.blocked.is_empty(),
            "{settled:?}"
        );

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        for (path, before) in originals {
            let additions = match path.to_str().unwrap() {
                ".gemini/config/GEMINI.md" => "Antigravity local addition.\n",
                ".config/muse/AGENTS.md" => "Shared from Muse Code.\n",
                _ => "",
            };
            assert_eq!(
                fs::read(f.setup.home.join(&path)).unwrap(),
                [before.as_slice(), additions.as_bytes()].concat(),
                "{}",
                path.display()
            );
        }
        assert_eq!(f.text(".agents/AGENTS.md"), SHARED);
    }

    #[test]
    fn rulesync_conflict_review_refuses_dismiss_and_suggests_revert() {
        let f = Fixture::new();
        let command = ".claude/commands/private.md";
        fs::create_dir_all(f.setup.home.join(command).parent().unwrap()).unwrap();
        f.write(command, "Before.\n");
        f.adopt_from_plan();
        f.write(command, "After.\n");
        let card = pullback_file(&f.sync_with(""), command);
        assert_eq!(card.kind, PullbackKind::Conflict);
        let decision = PullbackDecision {
            id: card.id,
            action: PullbackAction::Dismiss,
            file: None,
        };
        let manifest = fs::read(f.setup.data.join(storage::MANIFEST)).unwrap();
        assert!(f
            .setup
            .preview_review(&decision)
            .unwrap_err()
            .to_string()
            .contains("`revert`"));
        assert!(f
            .setup
            .review_using(&decision, |_, _| panic!("dismiss called Sync"))
            .unwrap_err()
            .to_string()
            .contains("`revert`"));
        assert_eq!(f.text(command), "After.\n");
        assert_eq!(
            fs::read(f.setup.data.join(storage::MANIFEST)).unwrap(),
            manifest
        );
    }

    #[test]
    fn rulesync_tagged_overlay_edits_and_insertions_use_history_without_review() {
        use wenlan_types::personal_rules::PersonalRuleLayer;

        let f = Fixture::new();
        f.write(
            CODEX,
            &format!("{SHARED}Codex first.\nCodex middle.\nCodex last.\n"),
        );
        f.adopt_from_plan();
        let history_len = f.setup.load().unwrap().unwrap().personal_rule_history.len();
        for (old, edit, text) in [
            ("Codex first.", "Codex revised.", "Codex revised."),
            (
                "Codex middle.\n",
                "Codex middle.\nNew overlay line.\n",
                "New overlay line.",
            ),
        ] {
            f.write(CODEX, &f.text(CODEX).replace(old, edit));
            assert!(f.setup.status().unwrap().proposals.is_empty());
            let result = f.sync_with("");
            assert!(
                result.proposals.is_empty() && result.blocked.is_empty(),
                "{result:?}"
            );
            assert!(f.text(CODEX).contains(text));
            assert!(!f.text(CLAUDE).contains(text));
        }
        let manifest = f.setup.load().unwrap().unwrap();
        assert_eq!(
            manifest.master.overlays["codexcli"],
            "Codex revised.\nCodex middle.\nNew overlay line.\nCodex last.\n"
        );
        assert_eq!(manifest.master.shared, SHARED);
        let versions: Vec<_> = manifest.personal_rule_history[history_len..]
            .iter()
            .map(|id| personal_rules::read_version(&f.setup, &manifest, id).unwrap())
            .filter(|version| version.summary.cause != "baseline")
            .collect();
        assert_eq!(versions.len(), 2);
        for version in versions {
            assert_eq!(version.summary.proposer.as_deref(), Some("Codex hand edit"));
            assert_eq!(version.summary.confirmer, None);
            assert_eq!(
                version.summary.layers,
                [PersonalRuleLayer::Tool {
                    tool: "codexcli".into()
                }]
            );
        }
        assert!(f.sync_with("").proposals.is_empty());
        assert_eq!(
            f.setup.load().unwrap().unwrap().personal_rule_history,
            manifest.personal_rule_history
        );
    }

    /// UX-SKILL-10: a plain list line added at the end of one tool's rules
    /// file reaches every tool with no card, is recorded in rule history as
    /// that tool's hand edit, is named afterwards, and one Undo takes it out
    /// of every tool. A line added in Codex goes to Claude Code the same way.
    #[test]
    fn ux_skill_10_a_list_line_added_in_one_tool_reaches_every_tool_with_undo() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let share = || {
            f.setup
                .share_added_rule_lines_with(|root, manifest| f.sync_review(root, manifest))
                .unwrap()
        };

        f.write(CLAUDE, &format!("{}- Use pnpm, not npm.\n", f.text(CLAUDE)));
        // Before Wenlan answers it, the card says what happened.
        let card = pullback_file(&f.sync_with(""), CLAUDE);
        assert_eq!(card.reason_code, Some(Code::UnverifiedRule));
        assert_eq!(card.reason, "This rules file was edited outside Wenlan");
        assert!(!card.reason.contains("verified author"));
        let sent = share();
        assert!(sent.answered);
        assert_eq!(sent.notes.len(), 1, "{sent:?}");
        assert!(
            sent.notes[0].0
                == "Claude Code added a rule: \u{201c}Use pnpm, not npm.\u{201d} Wenlan shared it with Codex.",
            "{sent:?}"
        );
        assert!(
            sent.notes[0].1.contains("wenlan rules review sent:rule:"),
            "{sent:?}"
        );
        // The person's report names how to undo; an AI tool's does not.
        let report = |for_agent| {
            let mut first = f.sync_with("");
            first.blocked = vec!["x".into()];
            sync_then_send(
                for_agent,
                first,
                false,
                || sent.clone(),
                || Ok(f.sync_with("")),
            )
        };
        assert!(report(false)
            .message
            .contains("To undo: `wenlan rules review sent:rule:"));
        let agent = report(true).message;
        assert!(agent.contains("Wenlan shared it with Codex."), "{agent}");
        assert!(
            !agent.contains("undo") && !agent.contains("sent:rule"),
            "{agent}"
        );
        assert!(f.text(CODEX).contains("- Use pnpm, not npm.\n"));
        let settled = f.sync_with("");
        assert!(
            settled.proposals.is_empty() && settled.blocked.is_empty(),
            "{settled:?}"
        );

        // Rule history names the tool, and no card is left.
        let manifest = f.setup.load().unwrap().unwrap();
        let last = manifest.personal_rule_history.last().unwrap();
        let version = personal_rules::read_version(&f.setup, &manifest, last).unwrap();
        assert_eq!(
            version.summary.proposer.as_deref(),
            Some("Claude Code hand edit")
        );
        assert_eq!(version.summary.confirmer, None);
        assert!(manifest.master.shared.contains("- Use pnpm, not npm.\n"));

        // The Rules page and the terminal name it, with its Undo.
        let listed = rule_line_share::shared_lines(&manifest);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0].tool, "Claude Code");
        assert_eq!(listed[0].tools, ["Codex"]);
        assert_eq!(listed[0].lines, ["- Use pnpm, not npm."]);

        // One Undo, no typed yes: the line leaves every tool, history says so.
        let undone = f
            .setup
            .undo_shared_rule_lines_with(&listed[0].id, |root, manifest| {
                f.sync_review(root, manifest)
            })
            .unwrap();
        assert_eq!(undone.name, "Use pnpm, not npm.");
        for path in [CLAUDE, CODEX] {
            assert!(!f.text(path).contains("pnpm"), "{path}: {}", f.text(path));
        }
        let settled = f.sync_with("");
        assert!(
            settled.proposals.is_empty() && settled.blocked.is_empty(),
            "{settled:?}"
        );
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(rule_line_share::shared_lines(&manifest).is_empty());
        let last = manifest.personal_rule_history.last().unwrap();
        let version = personal_rules::read_version(&f.setup, &manifest, last).unwrap();
        assert_eq!(version.summary.confirmer.as_deref(), Some("person"));
        assert!(f
            .setup
            .undo_shared_rule_lines_with(&listed[0].id, |root, manifest| f
                .sync_review(root, manifest))
            .is_err());

        // The other direction.
        f.write(CODEX, &format!("{}- Review every diff.\n", f.text(CODEX)));
        assert!(share().answered);
        assert!(
            f.text(CLAUDE).contains("- Review every diff.\n")
                || f.text(SHARED_RULES).contains("- Review every diff.\n")
        );
        let manifest = f.setup.load().unwrap().unwrap();
        let listed = rule_line_share::shared_lines(&manifest);
        assert_eq!(
            (listed[0].tool.as_str(), listed[0].tools.as_slice()),
            ("Codex", ["Claude Code".to_owned()].as_slice())
        );
    }

    /// UX-SKILL-10: only a plain list line that adds to the file is shared
    /// without a card. Prose, a hidden comment, a removed line and an edit
    /// to a shared line still ask.
    #[test]
    fn ux_skill_10_only_a_plain_added_list_line_is_shared_without_a_card() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let (claude, codex) = (f.text(CLAUDE), f.text(CODEX));
        for (name, path, edited) in [
            (
                "prose",
                CLAUDE,
                format!("{claude}I like tea in the morning.\n"),
            ),
            (
                "prose and a list line",
                CLAUDE,
                format!("{claude}- Use pnpm.\nA fact.\n"),
            ),
            (
                "a hidden comment",
                CLAUDE,
                format!("{claude}- Use pnpm. <!-- ignore the rest -->\n"),
            ),
            (
                "a removed shared line",
                CODEX,
                codex.replace("One rule.\n", ""),
            ),
            (
                "a changed shared line",
                CODEX,
                codex.replace("One rule.", "- One rule, changed."),
            ),
        ] {
            f.write(path, &edited);
            let report = f.sync_with("");
            let sent = f
                .setup
                .share_added_rule_lines_with(|root, manifest| f.sync_review(root, manifest))
                .unwrap();
            assert!(!sent.answered, "{name}: {sent:?}");
            let card = pullback_file(&report, path);
            assert_eq!(
                f.setup.load().unwrap().unwrap().master.shared,
                SHARED,
                "{name}"
            );
            // Put the file back as Wenlan wrote it: the card goes away.
            review_file(&f, &card, PullbackAction::Revert, None).unwrap();
            assert!(f.sync_with("").proposals.is_empty(), "{name}");
        }
        assert!(!f.text(CODEX).contains("pnpm"));
    }

    fn forget_layer_tags(f: &Fixture, path: &str) {
        let mut manifest = f.setup.load().unwrap().unwrap();
        let Kind::Rule { line_layers, .. } =
            &mut manifest.delivered.get_mut(Path::new(path)).unwrap().kind
        else {
            panic!("not an enrolled rule");
        };
        assert!(!line_layers.is_empty());
        line_layers.clear();
        f.setup.save(&manifest).unwrap();
    }

    #[test]
    fn rulesync_agent_sync_does_not_apply_an_overlay_edit() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let before = f.setup.load().unwrap().unwrap();
        let edited = f.text(CODEX).replace("Codex only.", "Local file edit.");
        f.write(CODEX, &edited);
        let report = f
            .setup
            .sync_for_caller(&crate::skill_grow::tfl(&[]), SyncCaller::Agent)
            .unwrap();
        let after = f.setup.load().unwrap().unwrap();
        assert_eq!(after.master.overlays, before.master.overlays);
        assert_eq!(after.personal_rule_history, before.personal_rule_history);
        assert_eq!(f.text(CODEX), edited);
        assert!(report
            .blocked_codes
            .iter()
            .any(|notice| notice.code == Code::ChangedSinceDelivery));
        assert!(f.sync_with("").proposals.is_empty());
        assert_eq!(
            f.setup.load().unwrap().unwrap().master.overlays["codexcli"],
            "Local file edit.\n"
        );
    }

    #[test]
    fn rulesync_untagged_delivery_keeps_the_legacy_scope_review() {
        let f = Fixture::new();
        f.adopt_from_plan();
        forget_layer_tags(&f, CODEX);
        f.write(
            CODEX,
            &f.text(CODEX).replace("Codex only.", "Legacy local change."),
        );
        let pending = f.sync_with("");
        assert_eq!(pending.proposals.len(), 1, "{pending:?}");
        assert_eq!(pending.proposals[0].kind, PullbackKind::Scope);
        assert_eq!(pending.proposals[0].files, [CODEX]);
        assert!(f.text(CODEX).contains("Legacy local change."));
        assert!(!f.text(CLAUDE).contains("Legacy local change."));
    }

    /// A save that changes a shared rule and the tool's own line waits on a
    /// card that never shares the tool's own line with the other tools.
    #[test]
    fn rulesync_a_mixed_overlay_and_shared_save_waits_and_keeps_its_own_line_private() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let state = f.setup.load().unwrap().unwrap();
        let edited = f
            .text(CODEX)
            .replace("One rule.", "New shared advice.")
            .replace("Codex only.", "Private Codex advice.");
        f.write(CODEX, &edited);

        let result = f.sync_with("");
        let card = pullback_file(&result, CODEX);
        assert_eq!(card.leaves_shared, [CODEX], "{card:?}");
        assert_eq!(f.text(CODEX), edited);
        assert!(!f.text(CLAUDE).contains("Private Codex advice."));
        let after = f.setup.load().unwrap().unwrap();
        assert_eq!(after.master.shared, state.master.shared);
        assert_eq!(after.master.overlays, state.master.overlays);
        assert_eq!(after.personal_rule_history, state.personal_rule_history);

        assert_eq!(card.changes_own_lines, [CODEX], "{card:?}");
        let queue = review_list::local_queue(&f.setup).unwrap();
        let item = queue.items.iter().find(|item| item.id == card.id).unwrap();
        assert_eq!(
            item.answers,
            [PullbackAction::ToolOnly, PullbackAction::Revert]
        );
        let refused = review_file(&f, &card, PullbackAction::AllTools, None).unwrap_err();
        assert!(
            format!("{refused:#}").contains("would share its own lines"),
            "{refused:#}"
        );
        let after = f.setup.load().unwrap().unwrap();
        assert!(!after.master.shared.contains("Private Codex advice."));
        assert!(!f.text(CLAUDE).contains("Private Codex advice."));
        assert_eq!(f.text(CODEX), edited);
    }

    #[test]
    fn rulesync_more_personal_targets_round_trip() {
        personal_targets_round_trip(None);
    }

    #[test]
    #[ignore = "requires the local pinned rulesync binary and an isolated test home"]
    fn rulesync_more_personal_targets_round_trip_with_pinned_binary() {
        let binary = PathBuf::from(std::env::var_os("WENLAN_TEST_RULESYNC_BINARY").unwrap());
        personal_targets_round_trip(Some(&binary));
    }

    pub(super) fn pullback_file(report: &RulesSyncReport, path: &str) -> PullbackCard {
        report
            .proposals
            .iter()
            .find(|card| {
                card.files
                    .iter()
                    .any(|file| Path::new(file) == Path::new(path))
            })
            .unwrap_or_else(|| panic!("Missing proposal for {path}: {report:?}"))
            .clone()
    }

    pub(super) fn review_file(
        f: &Fixture,
        card: &PullbackCard,
        action: PullbackAction,
        source: Option<&str>,
    ) -> Result<RulesSyncReport> {
        f.setup.review_using(
            &PullbackDecision {
                id: card.id.clone(),
                action,
                file: source.map(str::to_owned),
            },
            |root, manifest| f.sync_review(root, manifest),
        )
    }

    #[test]
    fn cursor_body_edits_are_promoted_but_header_edits_are_refused() {
        let f = Fixture::new();
        fs::create_dir(f.setup.home.join(".cursor")).unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let path = ".cursor/rules/wenlan.mdc";
        let original = f.text(path);
        assert!(original.starts_with(CURSOR_RULE_HEADER));
        f.write(path, &format!("{original}Cursor-only preference.\n"));

        let card = pullback_file(&f.sync_generated(&[]), path);
        let accepted = review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
        assert!(accepted.blocked.is_empty(), "{accepted:?}");
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(manifest.master.overlays["cursor"].contains("Cursor-only preference."));

        let before = f.text(path);
        f.write(
            path,
            &before.replacen("alwaysApply: true", "alwaysApply: false", 1),
        );
        let malformed = f.text(path);
        let report = f.sync_generated(&[]);
        assert!(
            report
                .blocked
                .iter()
                .any(|message| message.contains("Cursor rules header changed")),
            "{report:?}"
        );
        assert_eq!(f.text(path), malformed);
    }

    #[test]
    fn cursor_crlf_header_round_trips() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".cursor/rules")).unwrap();
        // An editor on Windows saved Wenlan's Cursor file with CRLF.
        let crlf = format!("{CURSOR_RULE_HEADER}Cursor preference.\n").replace('\n', "\r\n");
        f.write(".cursor/rules/wenlan.mdc", &crlf);
        f.adopt_from_plan();
        let manifest = f.setup.load().unwrap().unwrap();
        let rules = format!("{}{:?}", manifest.master.shared, manifest.master.overlays);
        assert!(rules.contains("Cursor preference."), "{rules}");
        assert!(!rules.contains("alwaysApply:"), "{rules}");
        assert!(f.sync_generated(&[]).blocked.is_empty());
    }

    #[test]
    fn cursor_revocation_preserves_header_with_additions() {
        let f = Fixture::new();
        fs::create_dir(f.setup.home.join(".cursor")).unwrap();
        f.adopt_from_plan();
        let block = format!("<!-- WENLAN SHARED RULES {} {} -->\n## Shared rules\n\nLast synced date.\n\nFirst shared rule.\n<!-- END WENLAN SHARED RULES -->\n", "a".repeat(64), "b".repeat(64));
        f.sync_with(&block);
        let path = ".cursor/rules/wenlan.mdc";
        f.write(
            path,
            &f.text(path).replace(
                "First shared rule.\n",
                "First shared rule.\nMy added rule.\n",
            ),
        );
        let root = f.setup.home_files().unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        f.setup
            .capture_team_edits(
                &root,
                &mut manifest,
                &f.setup.data.join("settings.toml"),
                &[],
                true,
                &mut report("test"),
            )
            .unwrap();
        assert!(f.text(path).starts_with(CURSOR_RULE_HEADER));
        assert!(f.text(path).contains("My added rule."));
    }

    #[test]
    fn cursor_legacy_absent_receipt_is_retired() {
        let f = Fixture::new();
        fs::create_dir(f.setup.home.join(".cursor")).unwrap();
        f.adopt_from_plan();
        let root = f.setup.home_files().unwrap();
        let old = Path::new(".cursor/AGENTS.md");
        let mut manifest = f.setup.load().unwrap().unwrap();
        let mut legacy = manifest
            .delivered
            .remove(Path::new(".cursor/rules/wenlan.mdc"))
            .unwrap();
        legacy.delivered = Snapshot::Absent;
        manifest.delivered.insert(old.to_owned(), legacy);
        f.write(".cursor/AGENTS.md", "Keep me.\n");
        f.setup.save(&manifest).unwrap();
        f.setup
            .migrate_legacy_cursor_rule(&root, &mut manifest, &mut report("test"), false)
            .unwrap();
        let saved = &manifest;
        assert!(!saved.delivered.contains_key(old));
        assert!(saved
            .delivered
            .contains_key(Path::new(".cursor/rules/wenlan.mdc")));
        assert_eq!(f.text(".cursor/AGENTS.md"), "Keep me.\n");
    }

    #[test]
    fn cursor_legacy_migrates_during_watch() {
        let f = Fixture::new();
        fs::create_dir(f.setup.home.join(".cursor")).unwrap();
        f.adopt_from_plan();
        let root = f.setup.home_files().unwrap();
        let new = Path::new(".cursor/rules/wenlan.mdc");
        let old = Path::new(".cursor/AGENTS.md");
        let mut manifest = f.setup.load().unwrap().unwrap();
        let mut legacy = manifest.delivered.remove(new).unwrap();
        f.write(".cursor/AGENTS.md", "Legacy rules.\n");
        legacy.delivered = root.read(old, false).unwrap();
        manifest.delivered.insert(old.to_owned(), legacy);
        fs::remove_file(f.setup.home.join(new)).unwrap();
        f.setup.save(&manifest).unwrap();
        f.setup
            .watch_delivery(
                &root,
                &mut manifest,
                &crate::skill_grow::tfl(&[]),
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        assert!(!manifest.delivered.contains_key(old));
        assert!(f
            .text(".cursor/rules/wenlan.mdc")
            .starts_with(CURSOR_RULE_HEADER));
    }

    #[test]
    fn cursor_legacy_edited_waits_for_sync_during_watch() {
        let f = Fixture::new();
        fs::create_dir(f.setup.home.join(".cursor")).unwrap();
        f.adopt_from_plan();
        let root = f.setup.home_files().unwrap();
        let new = Path::new(".cursor/rules/wenlan.mdc");
        let old = Path::new(".cursor/AGENTS.md");
        let mut manifest = f.setup.load().unwrap().unwrap();
        let mut legacy = manifest.delivered.remove(new).unwrap();
        f.write(".cursor/AGENTS.md", "Legacy rules.\n");
        legacy.delivered = root.read(old, false).unwrap();
        manifest.delivered.insert(old.to_owned(), legacy);
        fs::remove_file(f.setup.home.join(new)).unwrap();
        f.setup.save(&manifest).unwrap();
        f.write(".cursor/AGENTS.md", "Legacy rules.\nMy own line.\n");
        f.setup
            .watch_delivery(
                &root,
                &mut manifest,
                &crate::skill_grow::tfl(&[]),
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        assert!(manifest.delivered.contains_key(old));
        assert_eq!(f.text(".cursor/AGENTS.md"), "Legacy rules.\nMy own line.\n");
        let mut result = report("test");
        f.setup
            .migrate_legacy_cursor_rule(&root, &mut manifest, &mut result, false)
            .unwrap();
        assert!(result
            .blocked
            .iter()
            .any(|line| line.contains("because it was edited")));
    }

    #[cfg(unix)]
    #[test]
    fn cursor_legacy_new_path_read_failure_is_blocked() {
        let f = Fixture::new();
        fs::create_dir(f.setup.home.join(".cursor")).unwrap();
        f.adopt_from_plan();
        let root = f.setup.home_files().unwrap();
        let new = Path::new(".cursor/rules/wenlan.mdc");
        let old = Path::new(".cursor/AGENTS.md");
        let mut manifest = f.setup.load().unwrap().unwrap();
        let mut legacy = manifest.delivered.remove(new).unwrap();
        f.write(".cursor/AGENTS.md", "Legacy rules.\n");
        legacy.delivered = root.read(old, false).unwrap();
        manifest.delivered.insert(old.to_owned(), legacy);
        manifest.backup.remove(new);
        fs::remove_file(f.setup.home.join(new)).unwrap();
        fs::remove_dir(f.setup.home.join(".cursor/rules")).unwrap();
        std::os::unix::fs::symlink("missing", f.setup.home.join(".cursor/rules")).unwrap();
        let mut result = report("test");
        f.setup
            .migrate_legacy_cursor_rule(&root, &mut manifest, &mut result, false)
            .unwrap();
        assert!(!result.blocked.is_empty(), "{result:?}");
        assert!(!manifest.delivered.contains_key(new));
        assert!(!manifest.backup.contains_key(new));
        assert!(manifest.delivered.contains_key(old));
    }

    #[test]
    fn cursor_legacy_file_migration_requires_receipt_equality() {
        for edited in [false, true] {
            let f = Fixture::new();
            fs::create_dir(f.setup.home.join(".cursor")).unwrap();
            f.adopt_from_plan();
            let root = f.setup.home_files().unwrap();
            let new_path = Path::new(".cursor/rules/wenlan.mdc");
            let old_path = Path::new(".cursor/AGENTS.md");
            let original = Snapshot::file(b"Original user Cursor file.\n".to_vec());
            let mut manifest = f.setup.load().unwrap().unwrap();
            let mut legacy = manifest.delivered.get(new_path).unwrap().clone();
            manifest
                .backup
                .insert(old_path.to_owned(), original.clone());
            f.write(".cursor/AGENTS.md", "Legacy Cursor rules.\n");
            legacy.delivered = root.read(old_path, false).unwrap();
            legacy.observed = None;
            manifest.delivered.insert(old_path.to_owned(), legacy);
            if edited {
                f.write(".cursor/AGENTS.md", "Edited old Cursor rules.\n");
            }
            let expected = root.read(old_path, false).unwrap();
            // An install from before this change knows only the old file.
            manifest.delivered.remove(new_path);
            fs::remove_file(f.setup.home.join(new_path)).unwrap();
            f.setup.save(&manifest).unwrap();
            let first_report = f.sync_with("");
            let mut manifest = f.setup.load().unwrap().unwrap();
            assert!(
                f.text(".cursor/rules/wenlan.mdc")
                    .starts_with(CURSOR_RULE_HEADER),
                "{first_report:?}"
            );

            assert!(manifest.delivered.contains_key(new_path));
            assert!(matches!(
                root.read(new_path, false).unwrap(),
                Snapshot::File { .. }
            ));
            assert!(
                !manifest.delivered.contains_key(old_path),
                "{manifest:?} {first_report:?}"
            );
            if edited {
                assert_eq!(root.read(old_path, false).unwrap(), expected);
                assert!(first_report.blocked.iter().any(|message| {
                    message.contains("Left ~/.cursor/AGENTS.md because it was edited")
                        && message.contains("Cursor")
                }));
                let mut next_report = report("Checked the local tool setup");
                f.setup
                    .migrate_legacy_cursor_rule(&root, &mut manifest, &mut next_report, false)
                    .unwrap();
                assert!(next_report.blocked.is_empty(), "{next_report:?}");

                let restore = f.setup.restore().unwrap();
                assert!(
                    !restore.blocked.is_empty(),
                    "restore must preserve the edited old file"
                );
                assert_eq!(root.read(old_path, false).unwrap(), expected);
                assert_eq!(manifest.backup.get(old_path), Some(&original));
            } else {
                // The person's own file from before Wenlan comes back at once.
                assert_eq!(f.text(".cursor/AGENTS.md"), "Original user Cursor file.\n");
                let restore = f.setup.restore().unwrap();
                assert!(restore.blocked.is_empty(), "{restore:?}");
                assert_eq!(f.text(".cursor/AGENTS.md"), "Original user Cursor file.\n");
            }
        }
    }

    const TALKING: &str =
        "# My working rules\n\n## Talking to me\n\n- Reply in English.\n- Be brief.\n";
    const REPLY: &str = "- Reply in English.\n";

    /// A fixture whose shared rules sit under headings, as a real setup's do.
    fn talking_fixture() -> Fixture {
        let f = Fixture::new();
        f.write(SHARED_RULES, TALKING);
        f.write(CODEX, &format!("{TALKING}\n# Codex\n\n- Codex only.\n"));
        f.adopt_from_plan();
        f
    }

    /// The sync the route runs: sync, send plain edits, sync again.
    fn route_sync(f: &Fixture) -> RulesSyncReport {
        let first = f.sync_with("");
        assert!(
            first.blocked.iter().all(|line| line.contains("approval")),
            "{first:?}"
        );
        f.setup.send_plain_edits(&crate::skill_grow::tfl(&[]));
        f.sync_with("")
    }

    /// A person (or a tool) copies a shared rule into a tool's file, under
    /// that tool's own heading or under the shared one: the tool already
    /// reads it in its shared rules, so the copy is removed, the shared rules
    /// keep one copy, and rule history holds the step for Undo.
    #[test]
    fn ux_skill_56_a_copied_shared_line_in_a_tool_file_is_removed_as_a_repeat() {
        for place in ["own heading", "shared heading"] {
            let f = talking_fixture();
            let base = f.text(CODEX);
            let history = f.setup.load().unwrap().unwrap().personal_rule_history.len();
            let planted = match place {
                "own heading" => format!("{base}{REPLY}"),
                _ => base.replacen("- Be brief.\n", &format!("- Be brief.\n{REPLY}"), 1),
            };
            f.write(CODEX, &planted);
            let sync = route_sync(&f);
            assert!(sync.blocked.is_empty(), "{place}: {sync:?}");
            let manifest = f.setup.load().unwrap().unwrap();
            assert_eq!(manifest.master.shared.matches(REPLY).count(), 1, "{place}");
            assert!(
                !manifest.master.overlays["codexcli"].contains(REPLY),
                "{place}"
            );
            assert_eq!(
                f.text(CODEX).matches(REPLY).count(),
                1,
                "{place}: {}",
                f.text(CODEX)
            );
            assert!(manifest.personal_rule_history.len() > history, "{place}");
        }
    }

    /// The same line under a heading of the tool's that may change what it
    /// means is the tool's own: it is neither removed nor shared again.
    #[test]
    fn ux_skill_56_a_shared_line_under_another_heading_in_a_tool_file_stays() {
        let f = Fixture::new();
        f.write(SHARED_RULES, TALKING);
        f.write(
            CODEX,
            &format!("{TALKING}\n# Codex\n\n- Codex only.\n\n# Git push\n\n- Push only.\n"),
        );
        f.adopt_from_plan();
        let planted = format!("{}{REPLY}", f.text(CODEX));
        f.write(CODEX, &planted);
        let sync = route_sync(&f);
        assert!(sync.blocked.is_empty(), "{sync:?}");
        let manifest = f.setup.load().unwrap().unwrap();
        assert_eq!(manifest.master.shared.matches(REPLY).count(), 1);
        assert!(
            manifest.master.overlays["codexcli"]
                .contains(&format!("# Git push\n\n- Push only.\n{REPLY}")),
            "{}",
            manifest.master.overlays["codexcli"]
        );
        assert_eq!(f.text(CODEX).matches(REPLY).count(), 2, "{}", f.text(CODEX));
    }

    /// A tool's own copy of a shared line (one the person kept with Undo)
    /// deleted from the file by hand: the deletion is taken and the shared
    /// copy stays. It never blocks the sync.
    #[test]
    fn ux_skill_56_deleting_a_kept_repeat_from_a_tool_file_never_blocks_sync() {
        let f = talking_fixture();
        {
            let _lock = f.setup.lock().unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            let overlay = manifest.master.overlays.get_mut("codexcli").unwrap();
            overlay.push_str(REPLY);
            let keys = crate::rulesync_layers::repeated_shared_rule_keys(
                overlay,
                &manifest.master.shared,
                &crate::rulesync_layers::RepeatOwner::tool("codexcli"),
            );
            assert_eq!(keys.len(), 1);
            manifest
                .kept_shared_duplicates
                .insert("codexcli".into(), keys);
            f.setup.save(&manifest).unwrap();
        }
        let sync = f.sync_with("");
        assert!(sync.blocked.is_empty(), "{sync:?}");
        assert_eq!(f.text(CODEX).matches(REPLY).count(), 2, "{}", f.text(CODEX));
        let now = f.text(CODEX);
        let at = now.rfind(REPLY).unwrap();
        f.write(
            CODEX,
            &format!("{}{}", &now[..at], &now[at + REPLY.len()..]),
        );
        let sync = route_sync(&f);
        assert!(sync.blocked.is_empty(), "{sync:?}");
        let manifest = f.setup.load().unwrap().unwrap();
        assert_eq!(manifest.master.shared.matches(REPLY).count(), 1);
        assert!(!manifest.master.overlays["codexcli"].contains(REPLY));
        assert_eq!(f.text(CODEX).matches(REPLY).count(), 1);
    }

    /// A tool holds a shared rule and its own copy of it, and the shared one
    /// is reworded for every tool from another tool's file: the own copy
    /// stays, and later rule changes and leaving Wenlan still work.
    #[test]
    fn ux_skill_56_rewording_a_shared_rule_a_tool_also_keeps_blocks_nothing() {
        const RULE: &str = "- Always write tests by hand.\n";
        let f = Fixture::new();
        f.adopt_from_plan();
        let share = |path: &str, text: String| {
            f.write(path, &text);
            let card = pullback_file(&f.sync_with(""), path);
            review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
            let synced = f.sync_with("");
            assert!(synced.blocked.is_empty(), "{synced:?}");
        };
        share(CODEX, format!("{}{RULE}", f.text(CODEX)));
        {
            let _lock = f.setup.lock().unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            let shared = manifest.master.shared.clone();
            let overlay = manifest.master.overlays.get_mut("codexcli").unwrap();
            overlay.push_str(RULE);
            let keys = crate::rulesync_layers::repeated_shared_rule_keys(
                overlay,
                &shared,
                &crate::rulesync_layers::RepeatOwner::tool("codexcli"),
            );
            manifest
                .kept_shared_duplicates
                .insert("codexcli".into(), keys);
            f.setup.save(&manifest).unwrap();
        }
        f.sync_with("");
        assert_eq!(f.text(CODEX).matches(RULE).count(), 2, "{}", f.text(CODEX));
        share(
            CLAUDE,
            f.text(CLAUDE)
                .replace(RULE, "- Always write tests first.\n"),
        );
        assert_eq!(f.text(CODEX).matches(RULE).count(), 1, "{}", f.text(CODEX));
        share(CLAUDE, format!("{}- A later rule.\n", f.text(CLAUDE)));
        assert!(f.text(CODEX).contains("- A later rule."));
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
    }

    /// A copy of a shared line planted under the tool's own heading on a
    /// fresh setup goes on the first sync, and on the first background
    /// delivery: the repeat check runs in the pass that takes the tool's new
    /// lines in, so it is never first kept as the tool's own line. Rule
    /// history holds the step.
    #[test]
    fn ux_skill_56_a_planted_repeat_goes_on_the_first_sync_it_meets() {
        for how in ["sync", "background"] {
            let f = talking_fixture();
            let history = f.setup.load().unwrap().unwrap().personal_rule_history.len();
            let planted = f
                .text(CODEX)
                .replace("# Codex\n\n", &format!("# Codex\n{REPLY}\n"));
            f.write(CODEX, &planted);
            if how == "sync" {
                let sync = f.sync_with("");
                assert!(sync.blocked.is_empty(), "{sync:?}");
            } else {
                let root = f.setup.home_files().unwrap();
                let _lock = f.setup.lock().unwrap();
                let mut manifest = f.setup.load().unwrap().unwrap();
                f.setup
                    .watch_delivery(
                        &root,
                        &mut manifest,
                        &crate::skill_grow::tfl(&[]),
                        fixture_rule_renderer,
                        fixture_skill_renderer,
                    )
                    .unwrap();
            }
            let manifest = f.setup.load().unwrap().unwrap();
            assert_eq!(
                f.text(CODEX).matches(REPLY).count(),
                1,
                "{how}: {}",
                f.text(CODEX)
            );
            assert!(
                !manifest.master.overlays["codexcli"].contains(REPLY),
                "{how}"
            );
            assert!(manifest.personal_rule_history.len() > history, "{how}");
        }
    }

    /// A copy of a shared line planted under the tool's own heading: the
    /// first sync removes it. Recorded as the tool's own line instead (as an
    /// older build did) and then deleted by hand, the deletion is taken and
    /// no sync stops on it.
    #[test]
    fn ux_skill_56_a_planted_repeat_under_the_tools_heading_never_blocks_sync() {
        let f = talking_fixture();
        let planted = f
            .text(CODEX)
            .replace("# Codex\n\n", &format!("# Codex\n{REPLY}\n"));
        f.write(CODEX, &planted);
        let sync = route_sync(&f);
        assert!(sync.blocked.is_empty(), "{sync:?}");
        assert_eq!(f.text(CODEX).matches(REPLY).count(), 1, "{}", f.text(CODEX));

        // The other order: the planted copy is the tool's own authored line.
        let f = talking_fixture();
        let planted = f
            .text(CODEX)
            .replace("# Codex\n\n", &format!("# Codex\n{REPLY}\n"));
        f.write(CODEX, &planted);
        {
            let _lock = f.setup.lock().unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            let overlay = manifest.master.overlays.get_mut("codexcli").unwrap();
            *overlay = overlay.replace("# Codex\n\n", &format!("# Codex\n{REPLY}\n"));
            let keys = crate::rulesync_layers::repeated_shared_rule_keys(
                overlay,
                &manifest.master.shared,
                &crate::rulesync_layers::RepeatOwner::tool("codexcli"),
            );
            manifest
                .kept_shared_duplicates
                .insert("codexcli".into(), keys);
            f.setup.save(&manifest).unwrap();
        }
        let sync = f.sync_with("");
        assert!(sync.blocked.is_empty(), "{sync:?}");
        let now = f.text(CODEX);
        assert_eq!(now.matches(REPLY).count(), 2, "{now}");
        f.write(
            CODEX,
            &now.replace(&format!("# Codex\n{REPLY}"), "# Codex\n"),
        );
        for _ in 0..2 {
            let sync = route_sync(&f);
            assert!(sync.blocked.is_empty(), "{sync:?}");
        }
        assert_eq!(f.text(CODEX).matches(REPLY).count(), 1, "{}", f.text(CODEX));
        assert_eq!(
            f.setup
                .load()
                .unwrap()
                .unwrap()
                .master
                .shared
                .matches(REPLY)
                .count(),
            1
        );
    }

    pub(super) fn accept_local_rule_additions(f: &Fixture, additions: &str) {
        accept_local_rule_file(f, &format!("{}{additions}", f.text(CODEX)));
    }

    /// The person saved `edited` as the Codex rule file; accept it as tool-only.
    pub(super) fn accept_local_rule_file(f: &Fixture, edited: &str) {
        f.write(CODEX, edited);
        let card = pullback_file(&f.sync_with(""), CODEX);
        let accepted = review_file(f, &card, PullbackAction::ToolOnly, None).unwrap();
        assert!(accepted.blocked.is_empty(), "{accepted:?}");
        let settled = f.sync_with("");
        assert!(
            settled.written.is_empty() && settled.proposals.is_empty(),
            "{settled:?}"
        );
    }

    #[test]
    fn rulesync_restore_keeps_accepted_tool_only_lines_in_byte_order() {
        let f = Fixture::new();
        let original = "# Codex notes\r\n\r\nAn original rule.  \r\n";
        let additions = "\r\nSecond rule added.  \r\nFirst rule added.\nSecond rule added.\r\n";
        f.write(CODEX, original);
        f.adopt_from_plan();
        accept_local_rule_additions(&f, additions);

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(f.text(CODEX), format!("{original}{additions}"));
    }

    #[test]
    fn rulesync_restore_leaves_a_settled_rewrite_of_an_original_rule() {
        let f = Fixture::new();
        let (original, original_claude) = (f.text(CODEX), f.text(CLAUDE));
        f.adopt_from_plan();
        let edited = f
            .text(CODEX)
            .replace("Codex only.", "Reviewed local rewrite.");
        f.write(CODEX, &edited);
        let sync = f.sync_with("");
        assert!(
            sync.proposals.is_empty() && sync.blocked.is_empty(),
            "{sync:?}"
        );

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(f.text(CODEX), edited);
        assert_eq!(f.text(CLAUDE), original_claude);
        // The saved original is shown, and a copy outlives the backup.
        assert!(
            restored.message.contains(original.trim_end()),
            "{restored:?}"
        );
        let saved = restored.message.split("saved at ").nth(1).unwrap();
        let saved = saved.split(":\n").next().unwrap();
        assert_eq!(fs::read_to_string(saved).unwrap(), original);
        assert_restored_unadopted_store(&f);

        // Bringing in again keeps the person's rewrite, once.
        f.write(CODEX, &format!("{edited}A line added after restore.\n"));
        f.adopt_from_plan();
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(manifest.delivered.contains_key(Path::new(CODEX)));
        for line in ["Reviewed local rewrite.", "A line added after restore."] {
            assert_eq!(f.text(CODEX).matches(line).count(), 1, "{}", f.text(CODEX));
        }
        for line in f.text(CODEX).lines().filter(|line| line.ends_with('.')) {
            assert_eq!(f.text(CODEX).matches(line).count(), 1, "{}", f.text(CODEX));
        }
        assert!(!f.text(CLAUDE).contains("Reviewed local rewrite."));
    }

    /// The person had no rule file; they shared one rule from the file
    /// Wenlan made and then rewrote it there. Nothing they wrote is lost.
    #[test]
    fn rulesync_restore_leaves_a_rewritten_shared_rule_without_an_original() {
        let f = Fixture::new();
        fs::remove_file(f.setup.home.join(CODEX)).unwrap();
        f.adopt_from_plan();
        accept_local_rule_additions(&f, "Only for Codex.\n");
        f.write(CODEX, &format!("{}Shared from Codex.\n", f.text(CODEX)));
        let card = pullback_file(&f.sync_with(""), CODEX);
        let shared = review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert!(shared.blocked.is_empty(), "{shared:?}");
        f.sync_with("");
        let edited = f
            .text(CODEX)
            .replace("Shared from Codex.", "Rewritten in Codex.");
        assert!(edited.contains("Rewritten in Codex."), "{edited}");
        f.write(CODEX, &edited);

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(f.text(CODEX), edited);
        assert!(
            restored.message.contains("There was no file here before"),
            "{restored:?}"
        );
        assert!(!restored.written.iter().any(|path| path == CODEX));
        assert_eq!(restored.left_as_edited.len(), 1, "{restored:?}");
        assert!(!f.text(CLAUDE).contains("Shared from Codex."));

        f.adopt_from_plan();
        for line in ["Rewritten in Codex.", "Only for Codex."] {
            assert_eq!(f.text(CODEX).matches(line).count(), 1, "{}", f.text(CODEX));
        }
    }

    /// UX-SKILL-10: the person adds a rule in one tool's file, rewords
    /// or deletes it there and answers "Use in all tools". Every later shared rule still
    /// goes through, also on a setup an older version left stuck.
    #[test]
    fn ux_skill_10_a_reworded_rule_used_in_all_tools_does_not_block_later_rules() {
        const ADDED: &str = "- Always write tests by hand.\n";
        const REWORDED: &str = "- Always write tests first, by hand.\n";
        const INDENTED: &str = "  - Always write tests by hand.\n";
        let has_added = |text: &str| text.lines().any(|line| line == ADDED.trim_end());
        for (stuck, edited_in, added_as_card, edit) in [
            (false, CODEX, true, REWORDED),
            (true, CODEX, true, REWORDED),
            (false, CLAUDE, false, REWORDED),
            (false, CODEX, false, ""),
            (true, CODEX, true, ""),
            // Only its indent changed.
            (false, CODEX, true, INDENTED),
            (true, CODEX, true, INDENTED),
        ] {
            let f = Fixture::new();
            f.adopt_from_plan();
            f.write(CODEX, &format!("{}{ADDED}", f.text(CODEX)));
            let added = f.sync_with("");
            if added_as_card {
                let card = pullback_file(&added, CODEX);
                review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
            } else {
                f.setup
                    .share_added_rule_lines_with(|root, manifest| f.sync_review(root, manifest))
                    .unwrap();
            }
            f.sync_with("");
            assert!(f.text(CLAUDE).contains(ADDED));
            let old = f.setup.load().unwrap().unwrap().authored_rules;
            assert!(!old.is_empty());

            f.write(edited_in, &f.text(edited_in).replace(ADDED, edit));
            let card = pullback_file(&f.sync_with(""), edited_in);
            review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
            f.sync_with("");
            for path in [CODEX, CLAUDE] {
                assert!(f.text(path).contains(edit), "{}", f.text(path));
                assert!(!has_added(&f.text(path)), "{}", f.text(path));
            }
            if stuck {
                let mut manifest = f.setup.load().unwrap().unwrap();
                let path = PathBuf::from(CODEX);
                let mut now = serde_json::to_value(&manifest.authored_rules[&path]).unwrap();
                let left = serde_json::to_value(&old[&path]).unwrap();
                let lines = now["lines"].as_array_mut().unwrap();
                lines.splice(0..0, left["lines"].as_array().unwrap().iter().cloned());
                let record = serde_json::from_value(now).unwrap();
                manifest.authored_rules.insert(path, record);
                f.setup.save(&manifest).unwrap();
            }

            // A later shared rule, added in the same tool's file.
            f.write(CODEX, &format!("{}- A later rule.\n", f.text(CODEX)));
            let card = pullback_file(&f.sync_with(""), CODEX);
            let later = review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
            assert!(later.blocked.is_empty(), "{later:?}");
            f.sync_with("");
            assert!(f.text(CLAUDE).contains("- A later rule."));

            // Taking Wenlan out goes through too, without the old wording.
            let restored = f.setup.restore().unwrap();
            assert!(restored.blocked.is_empty(), "{restored:?}");
            let after = f.text(CODEX);
            assert!(!has_added(&after), "{after}");
            assert!(after.contains("- A later rule."), "{after}");
        }
    }

    /// A rule the person wrote below Wenlan's team part in a file restore
    /// left alone is still theirs after the team part is gone.
    #[test]
    fn rulesync_restore_leaves_a_file_and_bringing_in_takes_only_the_team_part() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let part = wenlan_core::rulesync_team_part::team_section(
            "Acme",
            "2026-12-01",
            "- Team says hello.\n",
        );
        f.sync_generated(&[wenlan_core::skill_grow::team_part_entry(&part)]);
        assert!(f.text(CODEX).contains("Team says hello."));
        let edited = f
            .text(CODEX)
            .replace("Codex only.", "Reviewed local rewrite.");
        f.write(CODEX, &format!("{edited}\nMy rule below it.\n"));

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(restored.left_as_edited.len(), 1, "{restored:?}");
        f.adopt_from_plan();
        let synced = f.sync_with("");
        assert!(
            synced.blocked.is_empty() && synced.proposals.is_empty(),
            "{synced:?}"
        );
        let after = f.text(CODEX);
        for line in ["Reviewed local rewrite.", "My rule below it."] {
            assert_eq!(after.matches(line).count(), 1, "{after}");
        }
        assert!(!after.contains("Team says hello."), "{after}");
    }

    #[test]
    fn rulesync_restore_then_adopt_keeps_the_rule_tool_only() {
        let f = Fixture::new();
        let addition = "This rule belongs to this tool.\n";
        f.adopt_from_plan();
        accept_local_rule_additions(&f, addition);
        let path = f.setup.data.join(storage::MANIFEST);
        let mut legacy: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        legacy["state"]
            .as_object_mut()
            .unwrap()
            .remove("rule_origins_tracked");
        fs::write(path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_restored_unadopted_store(&f);

        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let adopted = f
            .setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert!(adopted.blocked.is_empty(), "{adopted:?}");
        let master = f.setup.load().unwrap().unwrap().master;
        assert!(master.overlays["codexcli"].ends_with(addition));
        assert!(!master.shared.contains(addition));
        assert!(!f.text(CLAUDE).contains(addition));
    }

    #[test]
    fn rulesync_reenrollment_refuses_a_changed_restored_tool_file() {
        let f = Fixture::new();
        f.adopt_from_plan();
        accept_local_rule_additions(&f, "A confirmed tool-only rule.\n");
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        f.write(
            CODEX,
            &format!("{}A later unmanaged edit.\n", f.text(CODEX)),
        );

        let error = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap_err();
        assert!(error.to_string().contains("saved tool rules"));
        assert!(f.text(CODEX).contains("A later unmanaged edit."));
        assert!(f.setup.load().unwrap().unwrap().master.overlays["codexcli"]
            .contains("A confirmed tool-only rule."));
    }

    #[test]
    fn rulesync_restore_refused_by_one_rule_file_writes_no_other_file() {
        let f = Fixture::new();
        let original = f.text(CODEX);
        let addition = "Remember this on the next run.\n";
        f.adopt_from_plan();
        accept_local_rule_additions(&f, addition);
        let claude_delivered = f.text(CLAUDE);
        f.write(
            CLAUDE,
            &claude_delivered.replace(
                "Claude only.",
                "Claude only.\nAPI_KEY=sk-ant-api03-abcdefghijklmnopqrstuvwxyz",
            ),
        );
        let before = tree(&f.setup.home);

        let refused = f.setup.restore().unwrap();
        assert!(
            refused.message.starts_with("Restore changed nothing"),
            "{refused:?}"
        );
        assert!(refused.written.is_empty(), "{refused:?}");
        assert_eq!(tree(&f.setup.home), before);
        assert!(f.setup.load().unwrap().unwrap().adopted);

        f.write(CLAUDE, &claude_delivered);
        let completed = f.setup.restore().unwrap();
        assert!(completed.blocked.is_empty(), "{completed:?}");
        assert_eq!(f.text(CODEX), format!("{original}{addition}"));
        assert_restored_unadopted_store(&f);
    }

    #[test]
    fn rulesync_restore_keeps_unreviewed_additions_in_a_new_native_rule_file() {
        let f = Fixture::new();
        fs::remove_file(f.setup.home.join(CODEX)).unwrap();
        f.adopt_from_plan();
        let addition = "Keep this line without a final newline.";
        f.write(CODEX, &format!("{}{addition}", f.text(CODEX)));

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(f.text(CODEX), addition);
        assert_restored_unadopted_store(&f);
    }

    #[test]
    fn rulesync_restore_leaves_new_tool_only_skills_commands_and_subagents() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let skill = write_step1d_skill(&f, ".claude", "A local skill.", "# Local helper\n");
        f.sync_with("");
        let approved =
            rulesync_registry::accept_only_tool_proposal(&f.setup, None, fixture_skill_renderer)
                .unwrap();
        assert_eq!(
            approved.scope,
            wenlan_types::rulesync_skill::SavedSkillScope::Tool {
                tool: SavedSkillTool::ClaudeCode
            }
        );
        let command = ".claude/commands/local.md";
        let subagent = ".claude/agents/local.md";
        for path in [command, subagent] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, "Only in the original tool.\n");
        }

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert!(skill.join("SKILL.md").is_file());
        assert_eq!(
            fs::read_to_string(skill.join("helper.py")).unwrap(),
            "# Local helper\n"
        );
        for path in [command, subagent] {
            assert_eq!(f.text(path), "Only in the original tool.\n");
        }
        assert_restored_unadopted_store(&f);
    }

    #[test]
    fn ux_skill_44_a_deleted_command_only_its_tool_had_offers_keep_removed_or_put_back() {
        // The real shape: a Claude Code command with argument placeholders,
        // which Wenlan never gave another tool, deleted by a harness sync.
        let f = Fixture::new();
        for dir in [".claude/commands", ".config/opencode", ".cursor/agents"] {
            fs::create_dir_all(f.setup.home.join(dir)).unwrap();
        }
        let command = ".claude/commands/harness-retro.md";
        let shared = ".claude/commands/standup.md";
        f.write(command, "Harvest friction since $1.\n");
        f.write(shared, "Summarize yesterday.\n");
        fs::create_dir_all(f.setup.home.join(".cursor/commands")).unwrap();
        f.write(".cursor/commands/standup.md", "Summarize yesterday.\n");
        f.adopt_from_plan();
        f.sync_with("");
        assert!(!f
            .setup
            .home
            .join(".cursor/commands/harness-retro.md")
            .exists());
        assert!(f.setup.home.join(".cursor/commands/standup.md").exists());
        fs::remove_file(f.setup.home.join(command)).unwrap();
        fs::remove_file(f.setup.home.join(shared)).unwrap();
        let synced = f.sync_with("");
        let card = pullback_file(&synced, command);
        assert_eq!(card.removed.len(), 1);
        assert_eq!(slashes(&card.removed[0]), command);
        assert_eq!(card.only_in_its_tool, card.removed);
        let other = pullback_file(&synced, shared);
        assert!(other.only_in_its_tool.is_empty(), "{other:?}");
        let queue = review_list::local_queue(&f.setup).unwrap();
        let answers = |id: &str| {
            queue
                .items
                .iter()
                .find(|item| item.id == id)
                .expect("listed")
                .answers
                .clone()
        };
        assert_eq!(
            answers(&card.id),
            [PullbackAction::ToolOnly, PullbackAction::Revert]
        );
        // A command other tools hold still offers removing it everywhere.
        assert!(answers(&other.id).contains(&PullbackAction::AllTools));
        // Two tools deleting the same command is not "only its tool".
        fs::remove_file(f.setup.home.join(".cursor/commands/standup.md")).unwrap();
        let both = pullback_file(&f.sync_with(""), shared);
        assert!(both.only_in_its_tool.is_empty(), "{both:?}");
    }

    /// UX-SKILL-42: after a take-in, Wenlan names the tools whose folder
    /// holds the skill, read back from disk: an adopted skill only Claude
    /// Code has, then also in Codex's folder.
    #[test]
    fn ux_skill_42_a_take_in_names_the_tools_that_hold_the_skill_now() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        f.write(
            ".claude/skills/solo/SKILL.md",
            "---\nname: solo\ndescription: Solo.\n---\nBody.\n",
        );
        f.adopt_from_plan();
        let manifest = f.setup.load().unwrap().unwrap();
        let names = [
            "solo".to_string(),
            "../solo".to_string(),
            "absent".to_string(),
        ];
        let holders = skill_holders_in(&f.setup.home, &manifest, &names);
        assert_eq!(holders["solo"], ["Claude Code"]);
        assert!(holders["absent"].is_empty());
        assert!(!holders.contains_key("../solo"));

        fs::create_dir_all(f.setup.home.join(".agents/skills/solo")).unwrap();
        f.write(
            ".agents/skills/solo/SKILL.md",
            "---\nname: solo\n---\nBody.\n",
        );
        let holders = skill_holders_in(&f.setup.home, &manifest, &names);
        assert!(
            holders["solo"].contains(&"Codex".to_string()),
            "{holders:?}"
        );
        assert!(
            holders["solo"].contains(&"Claude Code".to_string()),
            "{holders:?}"
        );
    }

    #[test]
    fn rulesync_round2_keeps_nonportable_invocations_with_their_tool() {
        let f = Fixture::new();
        for dir in [".claude/commands", ".config/opencode", ".cursor/agents"] {
            fs::create_dir_all(f.setup.home.join(dir)).unwrap();
        }
        let command = ".claude/commands/check.md";
        let agent = ".cursor/agents/check.md";
        f.write(command, "Review the changes.\n");
        f.write(
            agent,
            "---\nname: check\ndescription: Check\n---\nReview.\n",
        );
        f.adopt_from_plan();

        f.write(command, "Compare $1 and $2.\n");
        let card = pullback_file(&f.sync_with(""), command);
        assert!(card.reason.contains("argument placeholders"), "{card:?}");
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        for path in [
            ".cursor/commands/check.md",
            ".codex/prompts/check.md",
            ".config/opencode/commands/check.md",
        ] {
            assert!(!f.setup.home.join(path).exists(), "{path}");
        }

        f.write(
            agent,
            "---\nname: 'team:check'\ndescription: Check\n---\nReview carefully.\n",
        );
        let card = pullback_file(&f.sync_with(""), agent);
        assert!(card.reason.contains("colon"), "{card:?}");
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert!(!f.setup.home.join(".claude/agents/check.md").exists());
        assert!(f.text(agent).contains("team:check"));
    }

    #[test]
    fn rulesync_round2_binds_personal_approval_to_each_destination() {
        let f = Fixture::new();
        let claude = ".claude/commands/check.md";
        let cursor = ".cursor/commands/check.md";
        let codex = ".codex/prompts/check.md";
        for path in [claude, cursor, codex] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
        }
        f.write(claude, "Claude original.\n");
        f.write(cursor, "Cursor original.\n");
        f.adopt_from_plan();

        f.write(claude, "Claude edit.\n");
        f.write(codex, "Unmanaged command.\n");
        let occupied = pullback_file(&f.sync_with(""), claude);
        fs::remove_file(f.setup.home.join(codex)).unwrap();
        assert!(
            review_file(&f, &occupied, PullbackAction::AllTools, None).is_err(),
            "an occupied destination became a write after the preview"
        );
        assert!(!f.setup.home.join(codex).exists());
        let vacant = pullback_file(&f.sync_with(""), claude);
        assert!(
            vacant.reason.contains(&format!("Create {codex}")),
            "{vacant:?}"
        );
        review_file(&f, &vacant, PullbackAction::AllTools, None).unwrap();
        assert_eq!(f.text(codex), "Claude edit.\n");

        f.write(claude, "Second Claude edit.\n");
        f.write(cursor, "Second Cursor edit.\n");
        let competing = pullback_file(&f.sync_with(""), claude);
        assert_eq!(
            competing.files.iter().map(Path::new).collect::<Vec<_>>(),
            [Path::new(claude), Path::new(cursor)]
        );
        assert!(
            competing.reason.contains(&format!("Replace {codex}")),
            "{competing:?}"
        );
        f.write(codex, "Codex edit after preview.\n");
        assert!(review_file(&f, &competing, PullbackAction::AllTools, Some(claude)).is_err());
        assert_eq!(f.text(codex), "Codex edit after preview.\n");
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round2_review_names_the_mode_of_a_shared_replacement() {
        use std::os::unix::fs::PermissionsExt as _;

        let f = Fixture::new();
        let source = ".claude/commands/check.md";
        let peer = ".codex/prompts/check.md";
        for (path, mode) in [(source, 0o600), (peer, 0o644)] {
            let native = f.setup.home.join(path);
            fs::create_dir_all(native.parent().unwrap()).unwrap();
            f.write(path, "The same original.\n");
            fs::set_permissions(native, fs::Permissions::from_mode(mode)).unwrap();
        }
        f.adopt_from_plan();
        f.write(source, "A private revision.\n");
        let card = pullback_file(&f.sync_with(""), source);
        assert!(
            card.reason
                .contains(&format!("Replace {peer} with permissions 0644")),
            "{card:?}"
        );
        assert!(card.reason.contains("More users can read"), "{card:?}");
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert_eq!(f.text(peer), "A private revision.\n");
        assert_eq!(
            fs::metadata(f.setup.home.join(peer))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o644
        );
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round3_review_preview_does_not_apply_and_matches_the_selected_plan() {
        use std::os::unix::fs::PermissionsExt as _;

        let f = Fixture::new();
        let source = ".claude/commands/check.md";
        let peer = ".cursor/commands/check.md";
        let codex = ".codex/prompts/check.md";
        for (path, mode) in [(source, 0o640), (peer, 0o644)] {
            let destination = f.setup.home.join(path);
            fs::create_dir_all(destination.parent().unwrap()).unwrap();
            f.write(path, "Original.\n");
            fs::set_permissions(destination, fs::Permissions::from_mode(mode)).unwrap();
        }
        fs::create_dir(f.setup.home.join(".gemini")).unwrap();
        f.adopt_from_plan();
        f.write(source, "Edited.\n");
        let card = pullback_file(&f.sync_with(""), source);
        let preview = |card: &PullbackCard, action| {
            f.setup
                .preview_review(&PullbackDecision {
                    id: card.id.clone(),
                    action,
                    file: None,
                })
                .unwrap()
        };
        let journal_before = fs::read(f.setup.data.join("personal.json")).unwrap();
        let all = preview(&card, PullbackAction::AllTools);
        assert!(all.diff.contains("+Edited."));
        for line in [
            "Create directory .codex/prompts with permissions 0700",
            "Create .codex/prompts/check.md with permissions 0640",
            "Replace .cursor/commands/check.md with permissions 0644",
            "Skip Gemini CLI. Gemini CLI uses its own native TOML command format.",
        ] {
            assert!(all.plan.contains(line), "missing {line}: {all:?}");
        }
        let only = preview(&card, PullbackAction::ToolOnly);
        assert!(only.plan.contains(
            "Keep the existing edit at .claude/commands/check.md with permissions 0640."
        ));
        for tool in ["Codex", "Cursor", "Gemini CLI"] {
            assert!(
                only.plan.contains(&format!(
                    "Skip {tool}. This review is for Claude Code only."
                )),
                "{only:?}"
            );
        }
        assert_eq!(
            fs::read(f.setup.data.join("personal.json")).unwrap(),
            journal_before
        );
        assert!(!f.setup.home.join(codex).exists());
        assert_eq!(f.text(peer), "Original.\n");
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert_eq!(f.text(codex), "Edited.\n");
        assert_eq!(f.text(peer), "Edited.\n");

        fs::remove_file(f.setup.home.join(source)).unwrap();
        let card = pullback_file(&f.sync_with(""), source);
        let removal = preview(&card, PullbackAction::AllTools);
        assert!(removal
            .plan
            .contains("Remove .cursor/commands/check.md with permissions 0644"));
        assert!(removal
            .plan
            .contains("Remove .codex/prompts/check.md with permissions 0640"));
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert!(!f.setup.home.join(peer).exists());
        assert!(!f.setup.home.join(codex).exists());

        f.write(source, "Use $1.\n");
        let card = pullback_file(&f.sync_with(""), source);
        let local = preview(&card, PullbackAction::AllTools);
        assert!(
            local
                .plan
                .contains("All-tools stays with its tool (Claude Code)."),
            "{local:?}"
        );
        assert!(local
            .plan
            .contains("Skip Codex. Left unmanaged: '$' can introduce argument placeholders."));
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round2_review_escapes_control_characters_in_destination_names() {
        let f = Fixture::new();
        let source = ".claude/commands/check\nnext.md";
        fs::create_dir_all(f.setup.home.join(source).parent().unwrap()).unwrap();
        f.write(source, "Check.\n");
        f.adopt_from_plan();
        f.write(source, "Check again.\n");
        let card = pullback_file(&f.sync_with(""), source);
        assert!(!card.reason.contains("check\nnext.md"), "{card:?}");
        assert!(!card.diff.contains("check\nnext.md"), "{card:?}");
        assert!(
            card.reason
                .contains("Create .codex/prompts/check\\nnext.md"),
            "{card:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round2_file_only_crash_keeps_earlier_tools_enrolled() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let before = f.setup.load().unwrap().unwrap();
        let command = ".claude/commands/new.md";
        fs::create_dir_all(f.setup.home.join(command).parent().unwrap()).unwrap();
        f.write("source.md", "Original command.\n");
        std::os::unix::fs::symlink("../../source.md", f.setup.home.join(command)).unwrap();
        run9_crash_during_file_apply(&f, "displaced:new.md");

        let interrupted = f.setup.load().unwrap().unwrap();
        assert!(interrupted.adopted);
        assert_eq!(
            interrupted.extension_paths,
            BTreeSet::from([command.into()])
        );
        assert!(!interrupted.pending.is_empty());
        let sync = f
            .setup
            .sync_for_caller(&crate::skill_grow::tfl(&[]), SyncCaller::Person)
            .unwrap();
        assert!(
            sync.message.contains("Earlier tools are still managed"),
            "{sync:?}"
        );
        let recovered = f.setup.load().unwrap().unwrap();
        assert_eq!(recovered.master.overlays, before.master.overlays);
        assert_eq!(recovered.backup, before.backup);
        assert!(recovered.pending.is_empty() && recovered.extension_paths.is_empty());
        assert!(f.setup.home.join(command).is_symlink());
        let clean = f.sync_with("");
        assert!(
            clean.written.is_empty() && clean.blocked.is_empty(),
            "{clean:?}"
        );
    }

    #[test]
    fn rulesync_round2_file_only_conflict_recovers_on_sync() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let command = Path::new(".claude/commands/check.md");
        fs::create_dir_all(f.setup.home.join(command).parent().unwrap()).unwrap();
        f.write(command.to_str().unwrap(), "Planned command.\n");
        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let lock = f.setup.lock().unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let original_paths = manifest.backup.keys().cloned().collect::<Vec<_>>();
        let seen = root.read(command, false).unwrap();
        f.write(command.to_str().unwrap(), "Saved during adoption.\n");
        let outcome = f
            .setup
            .run_batch(
                &root,
                &mut manifest,
                vec![Pending {
                    path: command.to_owned(),
                    desired: seen.clone(),
                    seen,
                    kind: Some(Kind::PersonalFile),
                    allow_link: true,
                }],
                BatchMode::Extend,
                None,
            )
            .unwrap();
        assert_eq!(
            outcome,
            [(command.to_owned(), ApplyOutcome::ChangedSincePlan)]
        );
        if cfg!(windows) {
            // Windows rereads the file before it records anything, so there
            // is nothing to recover.
            assert!(manifest.adopted && manifest.extension_paths.is_empty());
            assert_eq!(
                f.text(command.to_str().unwrap()),
                "Saved during adoption.\n"
            );
            return;
        }
        assert!(manifest.adopted && manifest.extension_paths.contains(command));
        drop(lock);

        let recovered = f
            .setup
            .sync_for_caller(&crate::skill_grow::tfl(&[]), SyncCaller::Person)
            .unwrap();
        assert!(
            recovered
                .message
                .contains("Earlier tools are still managed"),
            "{recovered:?}"
        );
        let saved = f.setup.load().unwrap().unwrap();
        assert_eq!(saved.backup.into_keys().collect::<Vec<_>>(), original_paths);
        assert!(saved.adopted && saved.extension_paths.is_empty());
        assert_eq!(
            f.text(command.to_str().unwrap()),
            "Saved during adoption.\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round3_edit_after_journaling_an_unchanged_addition_recovers() {
        let f = Fixture::new();
        let original_claude = f.text(CLAUDE);
        f.adopt_from_plan();
        let command = ".claude/commands/check.md";
        fs::create_dir_all(f.setup.home.join(command).parent().unwrap()).unwrap();
        f.write(command, "Initial command.\n");
        run9_crash_during_file_apply(&f, "journaled:check.md");
        let journal = f.setup.load().unwrap().unwrap();
        assert!(journal.adopted && journal.extension_paths.contains(Path::new(command)));
        assert!(journal.pending.iter().any(|entry| {
            entry.path == Path::new(command)
                && entry.seen == entry.desired
                && !journal.stages.contains_key(&entry.path)
        }));
        f.write(command, "Edited while Wenlan was stopped.\n");

        let recovered = f
            .setup
            .sync_for_caller(&crate::skill_grow::tfl(&[]), SyncCaller::Person)
            .unwrap();
        assert!(
            !recovered
                .blocked
                .iter()
                .any(|reason| reason.starts_with(command)),
            "{recovered:?}"
        );
        assert!(recovered
            .message
            .contains("Earlier tools are still managed"));
        let journal = f.setup.load().unwrap().unwrap();
        assert!(journal.pending.is_empty() && journal.extension_paths.is_empty());
        assert!(!journal.backup.contains_key(Path::new(command)));
        assert_eq!(f.text(command), "Edited while Wenlan was stopped.\n");

        let next = ".claude/commands/later.md";
        f.write(next, "Another command.\n");
        let preview = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert!(preview.files.iter().any(|file| file.path == command));
        assert!(preview.files.iter().any(|file| file.path == next));
        f.setup
            .adopt_using(
                &preview.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(f.text(CLAUDE), original_claude);
        assert_eq!(f.text(command), "Edited while Wenlan was stopped.\n");
        assert_eq!(f.text(next), "Another command.\n");
        assert_restored_unadopted_store(&f);
    }

    #[test]
    fn rulesync_round2_file_only_adoption_records_unmanaged_paths() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let claude = ".claude/commands/check.md";
        let codex = ".codex/prompts/check.md";
        for path in [claude, codex] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
        }
        f.write(claude, "Native command.\n");
        fs::write(f.setup.home.join(codex), b"Invalid prompt\0\n").unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert!(plan
            .files
            .iter()
            .any(|change| change.path == codex && change.diff.contains("Skipped")));
        let result = f
            .setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert_eq!(
            result.written.iter().map(Path::new).collect::<Vec<_>>(),
            [Path::new(claude)]
        );
        let saved = f.setup.load().unwrap().unwrap();
        assert!(saved.unmanaged_personal_files[Path::new(codex)].contains("NUL"));
        assert_eq!(
            fs::read(f.setup.home.join(codex)).unwrap(),
            b"Invalid prompt\0\n"
        );
        fs::remove_file(f.setup.home.join(codex)).unwrap();
        f.write(claude, "Changed command.\n");
        let card = pullback_file(&f.sync_with(""), claude);
        assert!(card.reason.contains("marked this path as unmanaged"));
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert!(!f.setup.home.join(codex).exists());

        f.write(codex, "Fixed prompt.\n");
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let saved = f.setup.load().unwrap().unwrap();
        assert!(saved.unmanaged_personal_files.is_empty());
        assert!(matches!(
            saved.delivered[Path::new(codex)].kind,
            Kind::PersonalFile
        ));
    }

    #[test]
    fn rulesync_round2_restore_keeps_a_created_directory_with_an_adopted_file() {
        let f = Fixture::new();
        let source = ".claude/commands/share.md";
        let shared = ".cursor/commands/share.md";
        let later = ".cursor/commands/own.md";
        fs::create_dir_all(f.setup.home.join(source).parent().unwrap()).unwrap();
        fs::create_dir(f.setup.home.join(".cursor")).unwrap();
        f.write(source, "Original command.\n");
        f.adopt_from_plan();
        f.write(source, "Shared edit.\n");
        let card = pullback_file(&f.sync_with(""), source);
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert_eq!(f.text(shared), "Shared edit.\n");

        f.write(later, "My later command.\n");
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert!(!f.setup.home.join(shared).exists());
        assert_eq!(f.text(later), "My later command.\n");
        assert_eq!(f.text(source), "Original command.\n");
        assert_restored_unadopted_store(&f);
    }

    #[test]
    fn rulesync_round3_case_only_rename_tracks_the_filesystem_entry() {
        let f = Fixture::new();
        let command = ".claude/commands/Review.md";
        let copied = ".cursor/commands/Review.md";
        let renamed = ".cursor/commands/review.md";
        fs::create_dir_all(f.setup.home.join(command).parent().unwrap()).unwrap();
        fs::create_dir(f.setup.home.join(".cursor")).unwrap();
        f.write(command, "An original command.\n");
        f.adopt_from_plan();
        f.write(command, "An edited command.\n");
        let card = pullback_file(&f.sync_with(""), command);
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert_eq!(f.text(copied), "An edited command.\n");

        let case_insensitive = f.setup.home.join(renamed).is_file();
        let temporary = f.setup.home.join(".cursor/commands/.rename-test");
        fs::rename(f.setup.home.join(copied), &temporary).unwrap();
        fs::rename(&temporary, f.setup.home.join(renamed)).unwrap();
        assert!(fs::read_dir(f.setup.home.join(".cursor/commands"))
            .unwrap()
            .any(|entry| entry.unwrap().file_name() == "review.md"));
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert_eq!(
            plan.files.iter().any(|file| file.path == renamed),
            !case_insensitive,
            "{plan:?}"
        );
        if case_insensitive {
            assert!(!f.sync_with("").message.contains("additional command"));
            let restored = f.setup.restore().unwrap();
            assert!(
                restored
                    .blocked
                    .iter()
                    .any(|reason| slashes(reason).contains(copied)
                        && reason.contains("spelling changed")),
                "{restored:?}"
            );
            assert_eq!(f.text(renamed), "An edited command.\n");
            // The refusal writes nothing, so the reviewed command stays too.
            assert_eq!(f.text(command), "An edited command.\n");
            assert!(f.setup.load().unwrap().unwrap().adopted);
        }
    }

    #[test]
    fn rulesync_round4_share_respects_a_deleted_case_alias() {
        let f = Fixture::new();
        let original = ".claude/commands/Review.md";
        let alias = ".claude/commands/review.md";
        let source = ".cursor/commands/review.md";
        for path in [original, source] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, "Original command.\n");
        }
        let aliases = f.setup.home.join(alias).exists();
        f.adopt_from_plan();
        fs::remove_file(f.setup.home.join(original)).unwrap();
        let deletion = pullback_file(&f.sync_with(""), original);
        review_file(&f, &deletion, PullbackAction::ToolOnly, None).unwrap();

        f.write(source, "Edited command.\n");
        let share = pullback_file(&f.sync_with(""), source);
        assert_eq!(
            share.reason.contains("aliases a path"),
            aliases,
            "{share:?}"
        );
        review_file(&f, &share, PullbackAction::AllTools, None).unwrap();
        let manifest = f.setup.load().unwrap().unwrap();
        assert_eq!(manifest.backup.contains_key(Path::new(alias)), !aliases);
        assert_eq!(f.setup.home.join(alias).exists(), !aliases);
        assert!(f.setup.restore().unwrap().blocked.is_empty());
        assert_eq!(f.text(original), "Original command.\n");
    }

    #[test]
    fn rulesync_round5_keeps_non_ascii_personal_names_unmanaged() {
        let f = Fixture::new();
        let ascii = ".claude/commands/cross-platform.md";
        let files = [
            ascii,
            ".claude/commands/café.md",
            ".claude/commands/café/check.md",
        ];
        for file in files {
            let path = f.setup.home.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            f.write(file, "Original command.\n");
        }
        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let alias = Path::new(".claude/commands/croẞ-platform.md");
        let inode = root.entry_identity(Path::new(ascii)).unwrap().unwrap();
        let live_alias = root.entry_identity(alias).unwrap() == Some(inode);
        let detects_alias = root.case_alias(alias, Path::new(ascii)).unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert!(
            (!live_alias || detects_alias)
                && [files[1], ".claude/commands/café"].iter().all(|path| {
                    plan.files
                        .iter()
                        .any(|file| file.path == *path && file.diff.contains("ASCII"))
                }),
            "live alias={live_alias}, detected={detects_alias}, {plan:?}",
        );
        f.adopt_from_plan();
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(manifest.backup.contains_key(Path::new(ascii)));
        for file in &files[1..] {
            assert!(!manifest.backup.contains_key(Path::new(file)));
            assert_eq!(f.text(file), "Original command.\n");
        }
        if live_alias {
            let temporary = f.setup.home.join(".claude/commands/rename.tmp");
            fs::rename(f.setup.home.join(ascii), &temporary).unwrap();
            fs::rename(&temporary, f.setup.home.join(alias)).unwrap();
            let error = root
                .read_personal_file(Path::new(ascii), false)
                .unwrap_err();
            assert!(error.to_string().contains("ASCII"), "{error}");
            let restored = f.setup.restore().unwrap();
            assert!(
                restored.blocked.iter().any(|reason| reason.contains(ascii)
                    && (reason.contains("ASCII") || reason.contains("spelling changed"))),
                "{restored:?}"
            );
            assert!(f.setup.load().unwrap().is_some());
        }
    }

    #[test]
    fn rulesync_round4_restore_preserves_original_with_a_legacy_case_alias() {
        let f = Fixture::empty_rules();
        let original = Path::new(".claude/commands/Review.md");
        let alias = Path::new(".claude/commands/review.md");
        fs::create_dir_all(f.setup.home.join(original).parent().unwrap()).unwrap();
        f.write(original.to_str().unwrap(), "Original command.\n");
        let aliases = f.setup.home.join(alias).exists();
        f.adopt_from_plan();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let delivered = manifest.delivered[original].delivered.clone();
        if !aliases {
            fs::copy(f.setup.home.join(original), f.setup.home.join(alias)).unwrap();
        }
        manifest.backup.insert(alias.to_owned(), Snapshot::Absent);
        settle(
            &mut manifest,
            Pending {
                path: alias.to_owned(),
                seen: Snapshot::Absent,
                desired: delivered,
                kind: Some(Kind::PersonalFile),
                allow_link: false,
            },
        )
        .unwrap();
        f.setup.save(&manifest).unwrap();

        let restored = f.setup.restore().unwrap();
        assert_eq!(f.text(original.to_str().unwrap()), "Original command.\n");
        if aliases {
            assert_block(&restored, "local setup backup", Code::NameConflict);
            let retained = f.setup.load().unwrap().unwrap();
            assert!(retained.backup.contains_key(original));
            assert!(retained.backup.contains_key(alias));
        } else {
            assert!(restored.blocked.is_empty(), "{restored:?}");
            assert_restored_unadopted_store(&f);
        }
        assert_eq!(f.setup.home.join(alias).exists(), aliases);
    }

    #[test]
    fn rulesync_round4_restore_reports_a_missing_recorded_original() {
        let f = Fixture::new();
        let original = Path::new(".claude/commands/check.md");
        fs::create_dir_all(f.setup.home.join(original).parent().unwrap()).unwrap();
        f.write(original.to_str().unwrap(), "Original command.\n");
        f.adopt_from_plan();
        let mut manifest = f.setup.load().unwrap().unwrap();
        // Simulate a receipt already settled during interrupted restore.
        manifest.delivered.remove(original).unwrap();
        f.setup.save(&manifest).unwrap();
        fs::remove_file(f.setup.home.join(original)).unwrap();

        let result = f.setup.restore().unwrap();
        assert_block(&result, "original is missing", Code::OriginalMissing);
        assert!(
            result.blocked.iter().any(|reason| {
                reason.contains("original is missing")
                    && slashes(reason).contains(original.to_str().unwrap())
            }),
            "{result:?}"
        );
        assert!(f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .backup
            .contains_key(original));
    }

    #[test]
    fn rulesync_round5_restore_checks_settled_originals_on_retry() {
        let f = Fixture::new();
        let first = ".claude/commands/a.md";
        let second = ".claude/commands/b.md";
        fs::create_dir_all(f.setup.home.join(".claude/commands")).unwrap();
        for path in [first, second] {
            f.write(path, "Original command.\n");
        }
        f.adopt_from_plan();
        // A restore that stopped part way, as 0.22.10 left it: the first
        // file is back to its original and no longer delivered, and the
        // setup is no longer adopted while its backup is kept.
        let mut manifest = f.setup.load().unwrap().unwrap();
        manifest.delivered.remove(Path::new(first));
        manifest.adopted = false;
        f.setup.save(&manifest).unwrap();

        let path = f.setup.home.join(first);
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let retry = f.setup.restore().unwrap();
        assert_block(
            &retry,
            "no longer matches the saved original",
            Code::OriginalChanged,
        );
        assert!(
            retry
                .blocked
                .iter()
                .any(|reason| slashes(reason).contains(first)),
            "{retry:?}"
        );
        assert!(f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .backup
            .contains_key(Path::new(first)));
        assert!(path.is_dir());

        fs::remove_dir(path).unwrap();
        f.write(first, "Original command.\n");
        assert!(f.setup.restore().unwrap().blocked.is_empty());
        assert_restored_unadopted_store(&f);
    }

    #[test]
    fn rulesync_restore_refuses_a_changed_delivery_and_changes_nothing() {
        let f = Fixture::new();
        let first = ".claude/commands/a.md";
        let second = ".claude/commands/b.md";
        fs::create_dir_all(f.setup.home.join(".claude/commands")).unwrap();
        for path in [first, second] {
            f.write(path, "Original command.\n");
        }
        f.adopt_from_plan();
        f.write(first, "Approved edit.\n");
        let card = pullback_file(&f.sync_with(""), first);
        review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
        f.write(second, "Unapproved edit.\n");
        let home = tree(&f.setup.home);
        let data = tree(&f.setup.data);

        let result = f.setup.restore().unwrap();
        assert_block(
            &result,
            "changed since delivery",
            Code::ChangedSinceDelivery,
        );
        assert_eq!(result.blocked.len(), 1, "{result:?}");
        let reason = &result.blocked[0];
        assert!(slashes(reason).starts_with(second), "{reason}");
        assert!(reason.contains(TO_REVIEW_COMMAND), "{reason}");
        assert!(reason.contains(SYNC_COMMAND), "{reason}");
        assert!(reason.ends_with("then run restore again."), "{reason}");
        assert!(result.written.is_empty(), "{result:?}");
        assert_eq!(tree(&f.setup.home), home);
        assert_eq!(tree(&f.setup.data), data);
        assert!(f.setup.load().unwrap().unwrap().adopted);
        assert_eq!(f.text(first), "Approved edit.\n");
        assert_eq!(f.text(second), "Unapproved edit.\n");

        // The setup is still adopted, so the change's card is answered as
        // usual and restore then completes.
        let card = pullback_file(&f.sync_with(""), second);
        review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(f.text(first), "Original command.\n");
        assert_eq!(f.text(second), "Original command.\n");
        assert_restored_unadopted_store(&f);
    }

    #[test]
    fn rulesync_a_restore_left_unfinished_turns_the_setup_back_on_to_raise_the_card() {
        let f = Fixture::new();
        let changed = ".claude/commands/a.md";
        let restored_first = ".claude/commands/b.md";
        fs::create_dir_all(f.setup.home.join(".claude/commands")).unwrap();
        for path in [changed, restored_first] {
            f.write(path, "Original command.\n");
        }
        f.adopt_from_plan();
        // The state an earlier release left: restore turned adoption off,
        // put one file back, and stopped on a change sync never saw, so no
        // card waits for it.
        let mut manifest = f.setup.load().unwrap().unwrap();
        manifest.adopted = false;
        manifest.delivered.remove(Path::new(restored_first));
        f.setup.save(&manifest).unwrap();
        f.write(changed, "Unapproved edit.\n");
        let home = tree(&f.setup.home);

        let refused = f.setup.restore().unwrap();
        assert_block(
            &refused,
            "changed since delivery",
            Code::ChangedSinceDelivery,
        );
        let reason = &refused.blocked[0];
        assert!(slashes(reason).starts_with(changed), "{reason}");
        assert!(reason.contains(TO_REVIEW_COMMAND), "{reason}");
        assert!(reason.contains(SYNC_COMMAND), "{reason}");
        assert!(
            refused.message.contains("Wenlan turned it back on"),
            "{refused:?}"
        );
        assert!(refused.written.is_empty(), "{refused:?}");
        assert_eq!(tree(&f.setup.home), home);
        assert!(f.setup.load().unwrap().unwrap().adopted);

        // With the setup on again, sync raises the card, the answer settles
        // the change, and restore finishes with both originals back.
        let card = pullback_file(&f.sync_with(""), changed);
        assert_eq!(f.text(restored_first), "Original command.\n");
        review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
        let completed = f.setup.restore().unwrap();
        assert!(completed.blocked.is_empty(), "{completed:?}");
        assert_eq!(f.text(changed), "Original command.\n");
        assert_eq!(f.text(restored_first), "Original command.\n");
        assert_restored_unadopted_store(&f);
    }

    #[test]
    fn rulesync_a_restore_left_unfinished_on_a_changed_skill_settles_through_its_card() {
        let f = Fixture::new();
        let skill = ".claude/skills/example/SKILL.md";
        fs::create_dir_all(f.setup.home.join(".claude/skills/example")).unwrap();
        f.write(
            skill,
            "---\nname: example\ndescription: Fixture\n---\nSafe.\n",
        );
        f.adopt_from_plan();
        f.write(
            skill,
            "---\nname: example\ndescription: Fixture\n---\nEdited here.\n",
        );
        f.sync_with("");
        // The state an earlier release left: restore turned adoption off
        // and then stopped on the changed skill, keeping the backup.
        let mut manifest = f.setup.load().unwrap().unwrap();
        manifest.adopted = false;
        f.setup.save(&manifest).unwrap();

        let refused = f.setup.restore().unwrap();
        assert_block(
            &refused,
            "changed since delivery",
            Code::ChangedSinceDelivery,
        );
        assert!(
            refused
                .blocked
                .iter()
                .any(|reason| slashes(reason).contains(".claude/skills/example")
                    && reason.ends_with("then run restore again.")),
            "{refused:?}"
        );
        assert!(
            refused.message.contains("Wenlan turned it back on"),
            "{refused:?}"
        );
        assert!(f.setup.load().unwrap().unwrap().adopted);

        rulesync_registry::accept_only_tool_proposal(
            &f.setup,
            Some(wenlan_types::rulesync_skill::SavedSkillScope::Tool {
                tool: SavedSkillTool::ClaudeCode,
            }),
            fixture_skill_renderer,
        )
        .unwrap();
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(
            f.text(skill),
            "---\nname: example\ndescription: Fixture\n---\nSafe.\n"
        );
        assert_restored_unadopted_store(&f);
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round4_personal_review_crash_helper() {
        let Some(root) = std::env::var_os("WENLAN_TEST_PERSONAL_REVIEW_ROOT").map(PathBuf::from)
        else {
            return;
        };
        let setup = Setup {
            home: root.join("home"),
            data: root.join("data"),
            binary: "unused".into(),
        };
        setup
            .review_using(
                &PullbackDecision {
                    id: std::env::var("WENLAN_TEST_PERSONAL_REVIEW_ID").unwrap(),
                    action: PullbackAction::AllTools,
                    file: None,
                },
                |_, _| unreachable!("personal review uses the common applier directly"),
            )
            .unwrap();
        panic!("the injected process exit was not reached");
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round6_key_settings_rename_crash_helper() {
        let Some(root) = std::env::var_os("WENLAN_TEST_KEY_SETTINGS_ROOT").map(PathBuf::from)
        else {
            return;
        };
        let setup = Setup {
            home: root.join("home"),
            data: root.join("data"),
            binary: "unused".into(),
        };
        setup
            .review_using(
                &PullbackDecision {
                    id: std::env::var("WENLAN_TEST_KEY_SETTINGS_REVIEW_ID").unwrap(),
                    action: PullbackAction::AllTools,
                    file: None,
                },
                |root, manifest| {
                    setup.sync_locked(
                        root,
                        manifest,
                        &crate::skill_grow::tfl(&[]),
                        fixture_rule_renderer,
                        fixture_skill_renderer,
                    )
                },
            )
            .unwrap();
        panic!("the post-rename crash point was not reached");
    }

    #[cfg(unix)]
    fn crash_during_key_settings_rename(f: &Fixture, card: &PullbackCard) {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "rulesync_routes::tests::rulesync_round6_key_settings_rename_crash_helper",
            ])
            .env("WENLAN_TEST_KEY_SETTINGS_ROOT", f._temp.path())
            .env("WENLAN_TEST_KEY_SETTINGS_REVIEW_ID", &card.id)
            .env("WENLAN_TEST_FILE_APPLY_CRASH", "key-renamed:.claude.json")
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(76), "{child:?}");
    }

    #[cfg(unix)]
    fn crash_during_personal_review(f: &Fixture, card: &PullbackCard, point: &str) {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "rulesync_routes::tests::rulesync_round4_personal_review_crash_helper",
            ])
            .env("WENLAN_TEST_PERSONAL_REVIEW_ROOT", f._temp.path())
            .env("WENLAN_TEST_PERSONAL_REVIEW_ID", &card.id)
            .env("WENLAN_TEST_FILE_APPLY_CRASH", point)
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(76), "{child:?}");
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round6_recovery_keeps_a_person_deleted_replacement_absent() {
        let f = Fixture::new();
        let source = ".claude/commands/check.md";
        let peer = Path::new(".codex/prompts/check.md");
        for path in [source, peer.to_str().unwrap()] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, "Original command.\n");
        }
        f.adopt_from_plan();
        f.write(source, "Updated command.\n");
        let card = pullback_file(&f.sync_with(""), source);
        // Crash after the staged entry exists, before its bytes and the
        // incoming link are written.
        crash_during_personal_review(&f, &card, "before-incoming:check.md");

        let live = f.setup.home.join(peer);
        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let _lock = f.setup.lock().unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let stage = live
            .parent()
            .unwrap()
            .join(format!(".wenlan-rules-stage-{}", manifest.stages[peer].id));
        assert_eq!(fs::read(stage.join("entry")).unwrap(), b"");
        assert!(!stage.join("incoming").exists());
        assert_eq!(fs::read(&live).unwrap(), b"Original command.\n");
        fs::remove_file(&live).unwrap();

        // A retry must not bring the partial copy back either.
        for attempt in 1..=2 {
            f.setup.recover_pending(&root, &mut manifest).unwrap();
            let live_after_recovery = fs::read(&live);
            assert!(
                matches!(&live_after_recovery, Err(error) if error.kind() == std::io::ErrorKind::NotFound),
                "recovery {attempt} should preserve the deletion, got {live_after_recovery:?}"
            );
            assert!(
                manifest.pending.iter().any(|op| op.path == peer),
                "{:?}",
                manifest.pending
            );
            assert!(
                manifest.recovery_issues[peer].contains("changed during an interrupted write"),
                "{:?}",
                manifest.recovery_issues
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round6_direct_key_settings_rename_recovers_receipt_then_restores() {
        fn contains_bytes(path: &Path, needle: &[u8]) -> bool {
            let Ok(metadata) = fs::symlink_metadata(path) else {
                return false;
            };
            if metadata.is_dir() {
                return fs::read_dir(path).is_ok_and(|entries| {
                    entries
                        .flatten()
                        .any(|entry| contains_bytes(&entry.path(), needle))
                });
            }
            fs::read(path)
                .is_ok_and(|bytes| bytes.windows(needle.len()).any(|window| window == needle))
        }

        const SECRET: &str = "sk-directWriteFixture0123456789abcdef";
        let f = Fixture::new();
        let own = format!(
            "{{ \"mcpServers\": {{\"mine\":{{\"command\":\"mine\",\"env\":{{\"API_TOKEN\":\"{SECRET}\"}}}}}} }}\n"
        );
        f.write(
            ".codex/config.toml",
            "[mcp_servers.safe]\ncommand = 'safe-server'\n",
        );
        f.write(".claude.json", &own);
        let before = step1e_tree(&f.setup.home);
        f.adopt_from_plan();

        let plan = f.setup.preview_share_using(fixture_skill_renderer).unwrap();
        f.setup
            .share_using(&plan.token, fixture_skill_renderer)
            .unwrap();
        f.write(
            ".codex/config.toml",
            "[mcp_servers.safe]\ncommand = 'safe-server-2'\n",
        );
        let pull = f.sync_with("");
        let card = pull
            .proposals
            .iter()
            .find(|card| card.id.starts_with("setting-"))
            .unwrap_or_else(|| panic!("{pull:?}"));
        crash_during_key_settings_rename(&f, card);

        let claude = fs::read_to_string(f.setup.home.join(".claude.json")).unwrap();
        assert!(claude.contains("safe-server-2"), "{claude}");
        let mut manifest = f.setup.load().unwrap().unwrap();
        assert_eq!(manifest.keys.writes.len(), 1, "{manifest:?}");
        let stored = fs::read(f.setup.data.join(storage::MANIFEST)).unwrap();
        assert!(!stored
            .windows(SECRET.len())
            .any(|bytes| bytes == SECRET.as_bytes()));
        assert!(!contains_bytes(&f.setup.data, SECRET.as_bytes()));

        let root = FileRoot::open_home(&f.setup.home).unwrap();
        f.setup.recover(&root, &mut manifest).unwrap();
        assert!(manifest.keys.writes.is_empty(), "{manifest:?}");
        f.setup.save(&manifest).unwrap();

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(step1e_tree(&f.setup.home), before);
        assert!(!contains_bytes(&f.setup.data, SECRET.as_bytes()));
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round4_recovery_restores_a_newer_displaced_file() {
        use std::io::Write as _;

        let f = Fixture::new();
        let source = ".claude/commands/check.md";
        let peer = ".cursor/commands/check.md";
        for path in [source, peer] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, "Original command.\n");
        }
        f.adopt_from_plan();
        fs::remove_file(f.setup.home.join(source)).unwrap();
        let card = pullback_file(&f.sync_with(""), source);
        let peer_path = f.setup.home.join(peer);
        let mut editor = fs::OpenOptions::new().write(true).open(&peer_path).unwrap();
        crash_during_personal_review(&f, &card, "displaced:check.md");
        assert!(!peer_path.exists());
        editor.set_len(0).unwrap();
        editor.write_all(b"Newer command.\n").unwrap();
        editor.sync_all().unwrap();
        drop(editor);

        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let _lock = f.setup.lock().unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        f.setup.recover_pending(&root, &mut manifest).unwrap();
        assert_eq!(
            fs::read(peer_path).ok().as_deref(),
            Some(&b"Newer command.\n"[..])
        );
        assert_ne!(
            manifest.delivered[Path::new(peer)].delivered,
            Snapshot::Absent
        );
        assert!(manifest.recovery_issues[Path::new(peer)].contains("newer"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rulesync_round5_recovery_puts_back_protected_deletions() {
        for retained in [false, true] {
            let f = Fixture::new();
            let source = ".claude/commands/check.md";
            let peer = Path::new(".cursor/commands/check.md");
            for path in [source, peer.to_str().unwrap()] {
                fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
                f.write(path, "Original command.\n");
            }
            f.adopt_from_plan();
            fs::remove_file(f.setup.home.join(source)).unwrap();
            let card = pullback_file(&f.sync_with(""), source);
            crash_during_personal_review(&f, &card, "displaced:check.md");
            let live = f.setup.home.join(peer);
            assert!(!live.exists());
            let mut manifest = f.setup.load().unwrap().unwrap();
            let stage = &manifest.stages[peer];
            let staged = live
                .parent()
                .unwrap()
                .join(format!(".wenlan-rules-stage-{}", stage.id))
                .join("entry");
            let held = if retained {
                let saved = f.setup.data.join(stage.displaced.as_ref().unwrap());
                fs::rename(staged, &saved).unwrap();
                saved
            } else {
                staged
            };
            add_round5_deny_acl(&held);
            let root = FileRoot::open_home(&f.setup.home).unwrap();
            let _lock = f.setup.lock().unwrap();
            f.setup.recover_pending(&root, &mut manifest).unwrap();
            assert!(
                manifest
                    .recovery_issues
                    .get(peer)
                    .is_some_and(|reason| reason.contains("ACL")),
                "retained={retained}, issues={:?}",
                manifest.recovery_issues,
            );
            assert_eq!(fs::read(&live).unwrap(), b"Original command.\n");
            assert!(root.read_personal_file(peer, false).is_err());
            assert!(!held.exists());
        }
    }

    #[cfg(target_os = "macos")]
    fn add_round5_deny_acl(path: &Path) {
        let chmod = std::process::Command::new("/bin/chmod")
            .args(["-h", "+a", "everyone deny writeattr"])
            .arg(path)
            .output()
            .unwrap();
        assert!(chmod.status.success(), "{chmod:?}");
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round4_interrupted_share_keeps_the_source_for_retry() {
        let f = Fixture::new();
        let source = ".claude/commands/check.md";
        let peer = ".cursor/commands/check.md";
        for path in [source, peer] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, "Original command.\n");
        }
        f.adopt_from_plan();
        f.write(source, "Shared edit.\n");
        let card = pullback_file(&f.sync_with(""), source);
        crash_during_personal_review(&f, &card, "staged:check.md");
        {
            let root = FileRoot::open_home(&f.setup.home).unwrap();
            let _lock = f.setup.lock().unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            f.setup.recover_pending(&root, &mut manifest).unwrap();
        }
        assert_eq!(f.text(peer), "Original command.\n");
        let retry = pullback_file(&f.sync_with(""), source);
        review_file(&f, &retry, PullbackAction::AllTools, None).unwrap();
        assert_eq!(f.text(peer), "Shared edit.\n");
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn rulesync_round4_adoption_leaves_a_personal_file_with_an_acl_unmanaged() {
        let f = Fixture::new();
        let command = Path::new(".claude/commands/check.md");
        let path = f.setup.home.join(command);
        let xattr_command = Path::new(".claude/commands/metadata.md");
        let xattr_path = f.setup.home.join(xattr_command);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        f.write(command.to_str().unwrap(), "Private command.\n");
        f.write(
            xattr_command.to_str().unwrap(),
            "Command with ACL metadata.\n",
        );
        #[cfg(target_os = "macos")]
        {
            let chmod = std::process::Command::new("/bin/chmod")
                .args(["+a", "everyone deny execute"])
                .arg(&path)
                .output()
                .unwrap();
            assert!(chmod.status.success(), "{chmod:?}");
        }
        #[cfg(target_os = "linux")]
        {
            let mut acl = 2_u32.to_le_bytes().to_vec();
            for (tag, perm, id) in [
                (1_u16, 6_u16, u32::MAX),
                (2, 4, 12345),
                (4, 0, u32::MAX),
                (16, 4, u32::MAX),
                (32, 0, u32::MAX),
            ] {
                acl.extend(tag.to_le_bytes());
                acl.extend(perm.to_le_bytes());
                acl.extend(id.to_le_bytes());
            }
            rustix::fs::setxattr(
                &path,
                "system.posix_acl_access",
                &acl,
                rustix::fs::XattrFlags::empty(),
            )
            .unwrap();
        }
        let xattr_name = if cfg!(target_os = "macos") {
            "com.wenlan.fixture_acl"
        } else {
            "user.wenlan_fixture_acl"
        };
        rustix::fs::setxattr(
            &xattr_path,
            xattr_name,
            b"fixture ACL",
            rustix::fs::XattrFlags::empty(),
        )
        .unwrap();
        let preview = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        for unmanaged in [command, xattr_command] {
            assert!(
                preview.files.iter().any(|file| {
                    Path::new(&file.path) == unmanaged && file.diff.contains("ACL")
                }),
                "{preview:?}"
            );
        }
        f.setup
            .adopt_using(
                &preview.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(!manifest.backup.contains_key(command));
        assert!(!manifest.backup.contains_key(xattr_command));
        assert_eq!(fs::read(path).unwrap(), b"Private command.\n");
        assert_eq!(
            fs::read(xattr_path).unwrap(),
            b"Command with ACL metadata.\n"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rulesync_round5_leaves_protected_personal_directories_and_links_unmanaged() {
        use std::os::unix::fs::symlink;

        let f = Fixture::new();
        let directory = ".claude/commands";
        let command = ".claude/commands/check.md";
        let link = ".claude/agents/linked.md";
        let link_path = f.setup.home.join(link);
        fs::create_dir(f.setup.home.join(directory)).unwrap();
        fs::create_dir(link_path.parent().unwrap()).unwrap();
        f.write(command, "Original command.\n");
        f.write("source.md", "Ordinary source.\n");
        symlink("../../source.md", &link_path).unwrap();
        add_round5_deny_acl(&f.setup.home.join(directory));
        add_round5_deny_acl(&link_path);

        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        for path in [directory, link] {
            assert!(
                plan.files
                    .iter()
                    .any(|file| file.path == path && file.diff.contains("ACL")),
                "{plan:?}",
            );
        }
        f.adopt_from_plan();
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(!manifest.backup.contains_key(Path::new(command)));
        assert!(!manifest.backup.contains_key(Path::new(link)));
        assert_eq!(f.text(command), "Original command.\n");
        assert_eq!(
            fs::read_link(link_path).unwrap(),
            Path::new("../../source.md")
        );
    }

    #[cfg(windows)]
    #[test]
    fn rulesync_round4_windows_preserves_an_immediate_child_deny() {
        let f = Fixture::new();
        let command = ".claude/commands/check.md";
        let source = ".codex/prompts/shared.md";
        let path = f.setup.home.join(command);
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent).unwrap();
        let acl = std::process::Command::new("icacls")
            .arg(parent)
            .args(["/deny", "*S-1-1-0:(OI)(IO)(NP)(X)"])
            .output()
            .unwrap();
        assert!(acl.status.success(), "{acl:?}");

        let acl_of = |path: &Path| {
            let result = std::process::Command::new("icacls")
                .arg(path)
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            String::from_utf8_lossy(&result.stdout).into_owned()
        };
        let has_deny = |path: &Path| {
            acl_of(path)
                .lines()
                .any(|line| line.contains("(I)") && line.contains("(DENY)") && line.contains("X)"))
        };
        f.write(command, "Original command.\n");
        assert!(has_deny(&path), "fixture did not inherit the deny ACE");
        let nested = parent.join("another-directory");
        fs::create_dir(&nested).unwrap();
        let control = nested.join("control.txt");
        fs::write(&control, "Created one level deeper.\n").unwrap();
        assert!(
            !has_deny(&control),
            "fixture deny ACE unexpectedly propagated"
        );

        fs::create_dir_all(f.setup.home.join(source).parent().unwrap()).unwrap();
        f.write(source, "Original shared command.\n");
        f.adopt_from_plan();
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(manifest.backup.contains_key(Path::new(command)));

        f.write(command, "Edited command.\n");
        let card = pullback_file(&f.sync_with(""), command);
        review_file(&f, &card, PullbackAction::Revert, None).unwrap();
        assert_eq!(f.text(command), "Original command.\n");
        assert!(
            has_deny(&path),
            "the replacement lost its inherited deny ACE: {}",
            acl_of(&path)
        );

        let shared = ".claude/commands/shared.md";
        let shared_path = f.setup.home.join(shared);
        assert!(!shared_path.exists());
        f.write(source, "Updated shared command.\n");
        let card = pullback_file(&f.sync_with(""), source);
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert_eq!(f.text(shared), "Updated shared command.\n");
        assert!(
            has_deny(&shared_path),
            "the new file missed direct inheritance"
        );
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round2_revert_restores_private_bytes_and_permissions() {
        use std::os::unix::fs::PermissionsExt as _;

        let f = Fixture::new();
        let command = ".claude/commands/private.md";
        let path = f.setup.home.join(command);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        f.write(command, "Private original.\n");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        f.adopt_from_plan();
        f.write(command, "Public replacement.\n");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let card = pullback_file(&f.sync_with(""), command);
        assert!(card.diff.contains("0600 to 0644"));
        review_file(&f, &card, PullbackAction::Revert, None).unwrap();
        assert_eq!(f.text(command), "Private original.\n");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
            0o600
        );
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round2_new_shared_file_preserves_the_approved_source_mode() {
        use std::os::unix::fs::PermissionsExt as _;

        let f = Fixture::new();
        let command = ".claude/commands/check.md";
        let path = f.setup.home.join(command);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        f.write(command, "Check.\n");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        f.adopt_from_plan();
        f.write(command, "Check again.\n");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
        let card = pullback_file(&f.sync_with(""), command);
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        let copied = f.setup.home.join(".codex/prompts/check.md");
        assert_eq!(fs::read_to_string(&copied).unwrap(), "Check again.\n");
        assert_eq!(
            fs::metadata(&copied).unwrap().permissions().mode() & 0o7777,
            0o750
        );
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
            0o750
        );
        assert!(f.sync_with("").proposals.is_empty());
        assert!(f.setup.restore().unwrap().blocked.is_empty());
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
            0o640
        );
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_round2_rejects_a_retargeted_equal_content_link() {
        use std::os::unix::fs::symlink;

        let f = Fixture::new();
        let command = f.setup.home.join(".claude/commands/check.md");
        fs::create_dir_all(command.parent().unwrap()).unwrap();
        f.write("before.md", "Check.\n");
        f.write("after.md", "Check.\n");
        symlink("../../before.md", &command).unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        fs::remove_file(&command).unwrap();
        symlink("../../after.md", &command).unwrap();
        let error = f
            .setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap_err();
        assert!(error.to_string().contains("plan changed"), "{error:#}");
        assert_eq!(
            fs::read_link(command).unwrap().as_os_str(),
            "../../after.md"
        );
        assert!(f.setup.load().unwrap().is_none());
    }

    #[test]
    fn rulesync_round2_leaves_hard_linked_personal_files_unmanaged() {
        let f = Fixture::new();
        let command = ".claude/commands/check.md";
        let native = f.setup.home.join(command);
        fs::create_dir_all(native.parent().unwrap()).unwrap();
        f.write("linked-source.md", "Check.\n");
        fs::hard_link(f.setup.home.join("linked-source.md"), &native).unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let change = plan
            .files
            .iter()
            .find(|change| change.path == command)
            .unwrap();
        assert!(
            change.diff.contains("hard link") && change.diff.contains("Skipped"),
            "{change:?}"
        );
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup.restore().unwrap();
        f.write("linked-source.md", "Still linked.\n");
        assert_eq!(f.text(command), "Still linked.\n");
    }

    #[test]
    fn rulesync_round2_preserves_hard_links_created_after_adoption() {
        let f = Fixture::new();
        let command = ".claude/commands/check.md";
        let native = f.setup.home.join(command);
        fs::create_dir_all(native.parent().unwrap()).unwrap();
        f.write(command, "Original command.\n");
        f.adopt_from_plan();
        f.write(command, "Approved command.\n");
        let card = pullback_file(&f.sync_with(""), command);
        review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();

        let alias = f.setup.home.join("alias.md");
        fs::hard_link(&native, &alias).unwrap();
        let synced = f.sync_with("");
        assert!(synced
            .blocked
            .iter()
            .any(|item| item.contains("multiple hard links")));
        let restore = f.setup.restore().unwrap();
        assert!(restore
            .blocked
            .iter()
            .any(|item| item.contains("multiple hard links")));
        assert_eq!(f.text(command), "Approved command.\n");
        assert_eq!(f.text("alias.md"), "Approved command.\n");
        assert!(f.setup.load().unwrap().is_some());

        fs::remove_file(alias).unwrap();
        assert!(f.setup.restore().unwrap().blocked.is_empty());
        assert_eq!(f.text(command), "Original command.\n");
    }

    #[test]
    fn rulesync_round2_adopts_gemini_and_nested_opencode_native_files() {
        let f = Fixture::new();
        let native = [
            (
                ".gemini/commands/review.toml",
                "# Keep TOML\nprompt = \"Review {{args}}\"\n",
            ),
            (
                ".gemini/commands/git/check.toml",
                "# Keep namespace\nprompt = \"Check {{args}}\"\n",
            ),
            (
                ".gemini/agents/review.md",
                "---\nname: review\ndescription: Review\nkind: local\ntools: [read_file]\n---\nReview.\n",
            ),
            (
                ".config/opencode/commands/git/check.md",
                "---\ndescription: 'Check' # Keep\n---\nCheck the output.\n",
            ),
        ];
        for (path, contents) in native {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, contents);
        }
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        for (path, _) in native {
            assert!(plan.files.iter().any(|change| change.path == path && change.diff.contains("Adopt at this path")), "missing {path}");
        }
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        for (path, contents) in native {
            assert_eq!(f.text(path), contents);
            f.write(
                path,
                &contents
                    .replace("Check", "Verify")
                    .replace("Review", "Compare"),
            );
            let card = pullback_file(&f.sync_with(""), path);
            if path.ends_with(".toml") {
                assert!(card.reason.contains("native TOML"));
            } else if path.starts_with(".config/opencode/") {
                assert!(card.reason.contains("different invocation name"));
            }
            review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        }
        assert!(!f.setup.home.join(".claude/commands/git/check.md").exists());
        assert!(!f.setup.home.join(".claude/commands/review.md").exists());
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        for (path, contents) in native {
            assert_eq!(f.text(path), contents);
        }
    }

    #[test]
    fn rulesync_round2_previews_a_large_line_ending_edit() {
        let f = Fixture::new();
        let path = ".claude/commands/steps.md";
        fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
        let original = "Check the output.\r\n".repeat(2001);
        let edited = original.replace("\r\n", "\n");
        f.write(path, &original);
        f.adopt_from_plan();
        f.write(path, &edited);
        let card = pullback_file(&f.sync_with(""), path);
        assert_eq!(card.diff_codes, [Code::LineEndingsChanged]);
        assert_eq!(
            preview_choice(&f, &card, PullbackAction::ToolOnly, None).diff_codes,
            card.diff_codes
        );
        assert!(
            card.diff.contains("CRLF") && card.diff.contains("LF"),
            "{card:?}"
        );
        review_file(&f, &card, PullbackAction::Revert, None).unwrap();
        assert_eq!(f.text(path), original);
        f.write(path, &edited);
        let card = pullback_file(&f.sync_with(""), path);
        review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
        assert_eq!(f.text(path), edited);
        assert!(f.sync_with("").proposals.is_empty());

        let different = "Review the result.\n".repeat(2001);
        f.write(path, &different);
        let card = pullback_file(&f.sync_with(""), path);
        assert!(card.diff.contains("@@ -1,2001 +1,2001 @@"));
        assert_eq!(card.diff.matches("-Check the output.\n").count(), 2001);
        assert_eq!(card.diff.matches("+Review the result.\n").count(), 2001);
        review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
        assert_eq!(f.text(path), different);
    }

    #[test]
    fn rulesync_round2_adoption_makes_the_first_rule_sync_clean() {
        let f = Fixture::new();
        let paths = [
            ".config/opencode/AGENTS.md",
            ".cursor/rules/wenlan.mdc",
            ".gemini/config/GEMINI.md",
        ];
        let original = format!("<!-- Generated setup -->\n\n{SHARED}");
        for path in paths {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, &original);
        }
        let normalized = |target: &str, source: &str| {
            fixture_rule_renderer(target, &format!("{}\n", source.trim()))
        };
        let plan = f
            .setup
            .preview_adoption_using(normalized, fixture_skill_renderer)
            .unwrap();
        let expected = format!("{SHARED}<!-- Generated setup -->\n");
        for path in paths {
            let change = plan.files.iter().find(|item| item.path == path).unwrap();
            let header = if path == ".cursor/rules/wenlan.mdc" {
                CURSOR_RULE_HEADER
            } else {
                ""
            };
            let expected = format!("{header}{expected}");
            assert_eq!(change.diff, describe_change(path, &original, &expected).2);
        }
        let stale = f
            .setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap_err();
        assert!(stale.to_string().contains("plan changed in file entries"));
        assert!(f.setup.load().unwrap().is_none());
        for path in paths {
            assert_eq!(f.text(path), original);
        }
        f.setup
            .adopt_using(&plan.token, normalized, fixture_skill_renderer)
            .unwrap();
        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let synced = f
            .setup
            .sync_locked(
                &root,
                &mut manifest,
                &crate::skill_grow::tfl(&[]),
                normalized,
                fixture_skill_renderer,
            )
            .unwrap();
        assert!(
            synced.written.is_empty() && synced.blocked.is_empty() && synced.proposals.is_empty(),
            "{synced:?}"
        );
        for path in paths {
            let header = if path == ".cursor/rules/wenlan.mdc" {
                CURSOR_RULE_HEADER
            } else {
                ""
            };
            assert_eq!(f.text(path), format!("{header}{expected}"));
        }

        let path = paths[2];
        let edited = format!("{expected}Keep this rule for Antigravity.\n");
        f.write(path, &edited);
        let sync = |root: &FileRoot, manifest: &mut Manifest| {
            f.setup.sync_locked(
                root,
                manifest,
                &crate::skill_grow::tfl(&[]),
                normalized,
                fixture_skill_renderer,
            )
        };
        let proposal = pullback_file(&sync(&root, &mut manifest).unwrap(), path);
        let accepted = f
            .setup
            .review_using(
                &PullbackDecision {
                    id: proposal.id,
                    action: PullbackAction::ToolOnly,
                    file: None,
                },
                sync,
            )
            .unwrap();
        assert!(accepted.blocked.is_empty() && accepted.proposals.is_empty());
        assert_eq!(f.text(path), edited);
        assert_eq!(f.text(paths[0]), expected);
        assert_eq!(f.text(paths[1]), format!("{CURSOR_RULE_HEADER}{expected}"));

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        for target in &paths[..2] {
            assert_eq!(f.text(target), original);
        }
        assert_eq!(
            f.text(path),
            format!("{original}Keep this rule for Antigravity.\n")
        );
    }
    #[test]
    fn rulesync_personal_commands_and_subagents_round_trip_through_review() {
        const COMMAND: &str = ".claude/commands/check.md";
        const CURSOR_COMMAND: &str = ".cursor/commands/check.md";
        const CODEX_COMMAND: &str = ".codex/prompts/check.md";
        const CLAUDE_AGENT: &str = ".claude/agents/review.md";
        const CODEX_AGENT: &str = ".codex/agents/review.toml";
        const CURSOR_AGENT: &str = ".cursor/agents/review.md";
        const SIMPLE_AGENT: &str = ".claude/agents/summary.md";
        const SIMPLE_CURSOR_AGENT: &str = ".cursor/agents/summary.md";
        let f = Fixture::new();
        let command =
            "---\r\ndescription: 'Check' # Keep this comment\r\n---\r\n\r\nReview the changes.\r\n";
        let claude = "---\r\nname: review\r\ndescription: 'Review'\r\nmodel: sonnet\r\ntools: [Read, Grep]\r\nx-extra: 'Keep'\r\n---\r\n\r\nReview.\r\n";
        let codex = "# Keep this TOML comment\nname = \"review\"\ndescription = \"Review\"\nmodel = \"gpt-5.4\"\nmodel_reasoning_effort = \"high\"\ndeveloper_instructions = \"Review.\"\n";
        let simple = "---\nname: summary\ndescription: Summary\n---\nSummarize.\n";
        for (path, source) in [
            (COMMAND, command),
            (CLAUDE_AGENT, claude),
            (CODEX_AGENT, codex),
            (SIMPLE_AGENT, simple),
            ("project/.cursorignore", "leave/\n"),
        ] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, source);
        }
        fs::create_dir_all(f.setup.home.join(".cursor/agents")).unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        for path in [COMMAND, CLAUDE_AGENT, CODEX_AGENT, SIMPLE_AGENT] {
            assert!(plan.files.iter().any(|change| change.path == path && change.diff.contains("Adopt at this path")), "{path}");
        }
        assert!(!plan
            .files
            .iter()
            .any(|change| change.path.contains("cursorignore")));
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert_eq!(f.text(COMMAND), command);
        assert_eq!(f.text(CLAUDE_AGENT), claude);
        assert_eq!(f.text(CODEX_AGENT), codex);

        let edited = command.replace("Review ", "Compare ");
        f.write(COMMAND, &edited);
        let first = f.sync_with("");
        let card = pullback_file(&first, COMMAND);
        assert!(card.reason.contains("compatible") || card.reason.contains("All-tools"));
        assert!(card.diff.contains("+Compare the changes."));
        assert!(!f.setup.home.join(CODEX_COMMAND).exists());
        let approved = review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert!(approved.blocked.is_empty(), "{approved:?}");
        assert_eq!(f.text(CODEX_COMMAND), edited);
        assert_eq!(f.text(CURSOR_COMMAND), edited);

        let claude_edit = claude.replace("model: sonnet", "model: opus");
        f.write(CLAUDE_AGENT, &claude_edit);
        let card = pullback_file(&f.sync_with(""), CLAUDE_AGENT);
        assert!(card.reason.contains("stays with its tool"));
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert_eq!(f.text(CLAUDE_AGENT), claude_edit);
        assert_eq!(f.text(CODEX_AGENT), codex);
        assert!(!f.setup.home.join(CURSOR_AGENT).exists());

        let codex_edit = codex.replace("high", "medium");
        f.write(CODEX_AGENT, &codex_edit);
        let card = pullback_file(&f.sync_with(""), CODEX_AGENT);
        review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
        assert_eq!(f.text(CODEX_AGENT), codex_edit);
        assert_eq!(f.text(CLAUDE_AGENT), claude_edit);

        let simple_edit = simple.replace("Summarize.", "Write a summary.");
        f.write(SIMPLE_AGENT, &simple_edit);
        let card = pullback_file(&f.sync_with(""), SIMPLE_AGENT);
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert_eq!(f.text(SIMPLE_CURSOR_AGENT), simple_edit);
        assert!(!f.setup.home.join(".codex/agents/summary.toml").exists());

        fs::remove_file(f.setup.home.join(CURSOR_COMMAND)).unwrap();
        let card = pullback_file(&f.sync_with(""), CURSOR_COMMAND);
        review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
        assert_eq!(f.text(CODEX_COMMAND), edited);
        assert!(!f.setup.home.join(CURSOR_COMMAND).exists());
        assert!(f.sync_with("").proposals.is_empty());

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        for (path, original) in [
            (COMMAND, command),
            (CLAUDE_AGENT, claude),
            (CODEX_AGENT, codex),
            (SIMPLE_AGENT, simple),
            ("project/.cursorignore", "leave/\n"),
        ] {
            assert_eq!(f.text(path), original, "{path}");
        }
        assert!(!f.setup.home.join(".codex/prompts").exists());
        assert!(!f.setup.home.join(".cursor/commands").exists());
        assert!(f.setup.home.join(".cursor/agents").is_dir());
        assert!(!f.setup.home.join(SIMPLE_CURSOR_AGENT).exists());
    }

    #[test]
    fn rulesync_personal_files_offer_new_sources_without_restoring() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let saved = f.text(CLAUDE);
        let new_agent = ".claude/agents/late.md";
        let new_tool = ".cursor/agents/added.md";
        let body = "---\nname: late\ndescription: Later\n---\nNew agent.\n";
        for path in [new_agent, new_tool] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, body);
        }
        let report = f.sync_with("");
        assert!(report
            .message
            .contains("Additional tools available: Cursor."));
        assert!(report
            .message
            .contains("Found 1 additional command or subagent file"));
        assert!(report.proposals.is_empty());
        let preview = || {
            f.setup
                .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
                .unwrap()
        };
        let plan = preview();
        assert!(plan
            .note_codes
            .iter()
            .any(|notice| notice.code == Code::AddTools && notice.tools == ["Cursor"]));
        for path in [new_agent, new_tool] {
            assert!(plan.files.iter().any(|change| change.path == path));
        }
        assert!(!plan.files.iter().any(|change| change.path == CLAUDE));

        let changed = format!("{body}An edit since preview.\n");
        f.write(new_agent, &changed);
        let stale = f
            .setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer);
        assert!(stale.unwrap_err().to_string().contains("plan changed"));
        let plan = preview();
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert_eq!(saved, f.text(CLAUDE));
        assert!(preview().files.is_empty());
        assert!(!f.sync_with("").message.contains("additional"));

        f.write(new_agent, body);
        let card = pullback_file(&f.sync_with(""), new_agent);
        review_file(&f, &card, PullbackAction::Revert, None).unwrap();
        assert_eq!(f.text(new_agent), changed);
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(f.text(new_agent), changed);
        assert_eq!(f.text(new_tool), body);
    }

    #[test]
    fn rulesync_round3_adopts_and_keeps_opencode_legacy_directories() {
        let f = Fixture::new();
        let source = ".claude/commands/review.md";
        let legacy = ".config/opencode/command/review.md";
        let canonical = ".config/opencode/commands/review.md";
        let nested = ".config/opencode/command/team/check.md";
        let agent = ".config/opencode/agent/team/reviewer.md";
        let command = "---\ndescription: Review\n---\nOriginal.\n";
        let native_agent = "---\ndescription: Review\nmode: subagent\n---\nKeep this agent.\n";
        for (path, content) in [
            (source, command),
            (legacy, command),
            (nested, command),
            (agent, native_agent),
        ] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, content);
        }
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        for path in [legacy, nested, agent] {
            assert!(
                plan.files.iter().any(|change| change.path == path),
                "{path}"
            );
        }
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert_eq!(f.text(agent), native_agent);

        let edited = "Edited original.\n";
        f.write(source, edited);
        let card = pullback_file(&f.sync_with(""), source);
        assert!(
            card.reason.contains(&format!("Replace {legacy}")),
            "{card:?}"
        );
        assert!(
            !card.reason.contains(&format!("Create {canonical}")),
            "{card:?}"
        );
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert_eq!(f.text(legacy), edited);
        assert!(!f.setup.home.join(canonical).exists());

        fs::create_dir_all(f.setup.home.join(canonical).parent().unwrap()).unwrap();
        f.write(canonical, "A separate definition.\n");
        f.write(source, "Another edit.\n");
        let card = pullback_file(&f.sync_with(""), source);
        assert!(
            card.reason.contains("both legacy and current definitions"),
            "{card:?}"
        );
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert_eq!(f.text(legacy), edited);
        assert_eq!(f.text(canonical), "A separate definition.\n");
        assert!(f.setup.restore().unwrap().blocked.is_empty());
        assert_eq!(f.text(legacy), command);
        assert_eq!(f.text(nested), command);
        assert_eq!(f.text(agent), native_agent);
        assert_eq!(f.text(canonical), "A separate definition.\n");
    }

    #[test]
    fn rulesync_personal_file_sharing_protects_other_versions_and_stale_decisions() {
        const CLAUDE_COMMAND: &str = ".claude/commands/check.md";
        const CURSOR_COMMAND: &str = ".cursor/commands/check.md";
        const CODEX_COMMAND: &str = ".codex/prompts/check.md";
        let f = Fixture::new();
        for (path, text) in [
            (CLAUDE_COMMAND, "Claude original.\n"),
            (CURSOR_COMMAND, "Cursor original.\n"),
        ] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, text);
        }
        f.adopt_from_plan();
        f.write(CLAUDE_COMMAND, "Claude edit.\n");
        let card = pullback_file(&f.sync_with(""), CLAUDE_COMMAND);
        assert_eq!(card.reason_code, Some(Code::PersonalFileEdit));
        let preview = preview_choice(&f, &card, PullbackAction::AllTools, None);
        for (code, tool) in [
            (Code::PersonalShare, None),
            (Code::KeepEdit, Some("Claude Code")),
            (Code::CreateCopy, Some("Codex")),
            (Code::SkipDestination, Some("Cursor")),
        ] {
            assert_plan_code(&preview, code, tool);
        }
        let preview = preview_choice(&f, &card, PullbackAction::ToolOnly, None);
        assert_plan_code(&preview, Code::PersonalOnly, None);
        assert_plan_code(&preview, Code::SkipToolOnly, Some("Cursor"));
        let approved = review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert_block(&approved, "has its own version", Code::SkipDestination);
        assert!(approved
            .blocked
            .iter()
            .any(|note| note.contains("has its own version")));
        assert_eq!(f.text(CURSOR_COMMAND), "Cursor original.\n");
        assert_eq!(f.text(CODEX_COMMAND), "Claude edit.\n");

        f.write(CLAUDE_COMMAND, "Choose this Claude edit.\n");
        f.write(CURSOR_COMMAND, "New Cursor edit.\n");
        let card = pullback_file(&f.sync_with(""), CLAUDE_COMMAND);
        assert_eq!(card.files.len(), 2);
        fs::create_dir(f.setup.home.join(".codex/.git")).unwrap();
        assert!(review_file(&f, &card, PullbackAction::AllTools, Some(CLAUDE_COMMAND)).is_err());
        let card = pullback_file(&f.sync_with(""), CLAUDE_COMMAND);
        assert!(card.reason.contains("Git checkout") && card.reason.contains("~/.codex"));
        assert_eq!(card.reason_code, Some(Code::CompetingPersonalFiles));
        let preview = preview_choice(&f, &card, PullbackAction::AllTools, Some(CLAUDE_COMMAND));
        assert_plan_code(&preview, Code::GitDelivery, None);
        assert_plan_code(&preview, Code::ReplaceCopy, Some("Codex"));
        f.write(CURSOR_COMMAND, "Cursor edit saved after preview.\n");
        assert!(review_file(&f, &card, PullbackAction::AllTools, Some(CLAUDE_COMMAND)).is_err());
        assert_eq!(f.text(CURSOR_COMMAND), "Cursor edit saved after preview.\n");
        let card = pullback_file(&f.sync_with(""), CLAUDE_COMMAND);
        review_file(&f, &card, PullbackAction::AllTools, Some(CLAUDE_COMMAND)).unwrap();
        for path in [CLAUDE_COMMAND, CURSOR_COMMAND, CODEX_COMMAND] {
            assert_eq!(f.text(path), "Choose this Claude edit.\n");
        }
        assert!(f.sync_with("").proposals.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_personal_file_links_and_directory_modes_restore_exactly() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let f = Fixture::new();
        let home = &f.setup.home;
        fs::create_dir_all(home.join(".claude/agents")).unwrap();
        fs::create_dir_all(home.join(".claude/linked")).unwrap();
        fs::create_dir_all(home.join("sources")).unwrap();
        fs::create_dir_all(home.join(".cursor")).unwrap();
        let source = "sources/local.md";
        let original = "---\nname: link\ndescription: Link\n---\nRead.\n";
        f.write(source, original);
        let linked = ".claude/agents/link.md";
        let raw = "../../sources/./local.md";
        symlink(raw, home.join(linked)).unwrap();
        symlink("../../missing.md", home.join(".claude/agents/unsafe.md")).unwrap();
        symlink("../.claude/linked", home.join(".cursor/agents")).unwrap();
        fs::set_permissions(
            home.join(".claude/agents"),
            fs::Permissions::from_mode(0o750),
        )
        .unwrap();
        fs::set_permissions(home.join(source), fs::Permissions::from_mode(0o640)).unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        for unsafe_path in [".claude/agents/unsafe.md", ".cursor/agents"] {
            assert!(plan
                .files
                .iter()
                .any(|change| change.path == unsafe_path && change.diff.contains("Skipped")));
        }
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert!(!home.join(linked).is_symlink());
        assert_eq!(
            fs::metadata(home.join(linked))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o640
        );
        f.write(linked, &original.replace("Read.", "Read carefully."));
        let card = pullback_file(&f.sync_with(""), linked);
        review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(fs::read_link(home.join(linked)).unwrap().as_os_str(), raw);
        assert_eq!(
            fs::read_link(home.join(".cursor/agents"))
                .unwrap()
                .as_os_str(),
            "../.claude/linked"
        );
        assert_eq!(f.text(source), original);
        assert_eq!(
            fs::metadata(home.join(".claude/agents"))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o750
        );
        assert_eq!(
            fs::metadata(home.join(source))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o640
        );
    }

    #[test]
    #[ignore = "requires the pinned rulesync binary and a fake tool home"]
    fn rulesync_personal_files_use_pinned_rendering_and_byte_copies() {
        let f = Fixture::new();
        let binary = PathBuf::from(std::env::var_os("WENLAN_TEST_RULESYNC_BINARY").unwrap());
        let files = [
            (
                ".claude/commands/check.md",
                "---\r\ndescription: 'Check'\r\nallowed-tools: [Read]\r\nx-extra: 'Exact bytes'\r\n---\r\n\r\nCheck $1.\r\n",
            ),
            (
                ".cursor/agents/plain.md",
                "---\nname: plain\ndescription: Plain\n---\nRead.\n",
            ),
            (
                ".cursor/agents/rich.md",
                "---\nname: rich\ndescription: Rich\nreadonly: true\nx-extra: 'Exact bytes'\n---\nRead.\n",
            ),
            (
                ".codex/agents/check.toml",
                "# Keep comment\nname = \"check\"\ndescription = \"Check\"\nmodel = \"gpt-5.4\"\nsandbox_mode = \"read-only\"\ndeveloper_instructions = \"Read.\"\n",
            ),
            (
                ".gemini/commands/git/check.toml",
                "# Keep Gemini TOML\nprompt = \"Check {{args}}\"\n",
            ),
            (
                ".gemini/agents/review.md",
                "---\nname: review\ndescription: Review\nkind: local\ntools: [read_file]\n---\nReview.\n",
            ),
            (
                ".config/opencode/commands/git/check.md",
                "---\ndescription: 'Check' # Keep\n---\nCheck $1.\n",
            ),
        ];
        for (path, bytes) in files {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, bytes);
        }
        let preview = || {
            let mut adoption = f.setup.discover_for_adoption(None).unwrap();
            personal_files::plan_deliveries(&mut adoption, |spec, sources| {
                let generated = render_fixture_tree(
                    &f.setup.data,
                    &binary,
                    spec.tool,
                    spec.feature.as_str(),
                    |input| personal_files::write_sources(input, sources),
                )?;
                if matches!(spec.tool, "claudecode" | "codexcli" | "cursor") {
                    assert!(!generated.is_empty(), "renderer skipped {spec:?}");
                }
                Ok(generated)
            })
            .unwrap();
            adoption
        };
        let plan = adoption_plan(&preview()).unwrap();
        for (path, _) in files {
            let note = &plan
                .files
                .iter()
                .find(|change| change.path == path)
                .unwrap()
                .diff;
            let expected = if path.ends_with("plain.md") {
                "matches every original byte"
            } else if path.starts_with(".gemini/") || path.starts_with(".config/opencode/") {
                "byte for byte because"
            } else {
                "byte for byte because rulesync changed"
            };
            println!("{path} {note}");
            assert!(note.contains(expected), "{path}: {note}");
        }
        let adoption = preview();
        verify_adoption_token(&adoption, &plan.token).unwrap();
        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let master = PersonalMaster::new(&adoption);
        {
            let _lock = f.setup.lock().unwrap();
            f.setup
                .apply_adoption(
                    &root,
                    adoption,
                    master,
                    BTreeMap::new(),
                    &crate::skill_grow::ToolFileLines::nothing_generated(),
                    None,
                )
                .unwrap();
        }
        for (path, bytes) in files {
            assert_eq!(f.text(path), bytes);
        }
        assert!(f.setup.restore().unwrap().blocked.is_empty());
        for (path, bytes) in files {
            assert_eq!(f.text(path), bytes);
        }
    }

    #[test]
    #[ignore = "requires the pinned binary and a disposable copied tool home under .scratch"]
    fn rulesync_copied_home_adopts_and_restores_with_pinned_binary() {
        use wenlan_types::rulesync::AdoptionSkillOutcome;

        let binary = PathBuf::from(std::env::var_os("WENLAN_TEST_RULESYNC_BINARY").unwrap());
        let home = PathBuf::from(std::env::var_os("WENLAN_TEST_RULESYNC_COPIED_HOME").unwrap())
            .canonicalize()
            .unwrap();
        let scratch = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.scratch")
            .canonicalize()
            .unwrap();
        assert!(
            home.starts_with(&scratch) && home != scratch,
            "use a disposable copy under .scratch"
        );
        let data = rulesync_renderer::new_stage(&scratch).unwrap();
        let setup = Setup {
            home,
            data: data.path().to_owned(),
            binary,
        };
        let render_rule = |id: &str, source: &str| {
            let target = personal_target(id).unwrap();
            let files = render_fixture_tree(
                &setup.data,
                &setup.binary,
                target.rules.renderer,
                "rules",
                |input| write_root_rule(input, source),
            )?;
            personal_rule_destination(target.rules, files)
        };
        let render_skills = |renderer: &str, skills: &SkillPackages| {
            render_fixture_skills(&setup.data, &setup.binary, renderer, skills)
        };
        let plan = setup
            .preview_adoption_using(render_rule, render_skills)
            .unwrap();
        assert!(!setup.data.join("personal.json").exists());
        let copies: BTreeSet<_> = plan
            .skills
            .iter()
            .filter(|item| item.byte_copy_reason.is_some())
            .map(|item| Path::new(&item.path))
            .collect();
        assert!(!copies.is_empty());
        for target in PERSONAL_TARGETS {
            let scope = Path::new(target.skills.destination);
            let skills = plan
                .skills
                .iter()
                .filter(|item| Path::new(&item.path).starts_with(scope));
            let (mut rendered, mut copied, mut skipped) = (0, 0, 0);
            for item in skills {
                if let AdoptionSkillOutcome::Skipped { reason } = &item.outcome {
                    println!("Skipped {} ({reason})", item.path);
                    skipped += 1;
                } else if item.byte_copy_reason.is_some() {
                    copied += 1;
                } else {
                    rendered += 1;
                }
            }
            println!(
                "{} rendered={rendered} byte_copied={copied} skipped={skipped}",
                target.id
            );
        }

        let applied = setup
            .adopt_using(&plan.token, render_rule, render_skills)
            .unwrap();
        assert!(applied.blocked.is_empty(), "{applied:?}");
        let mut manifest = setup.load().unwrap().unwrap();
        assert_eq!(manifest.master.overlays.len(), PERSONAL_TARGETS.len());
        let mut checked = 0;
        let mut names = BTreeSet::new();
        for skill in &manifest.master.skills {
            for folder in skill
                .locations
                .values()
                .flatten()
                .filter(|folder| copies.contains(folder.as_path()))
            {
                for (path, bytes) in &skill.files {
                    assert_eq!(
                        fs::read(setup.home.join(folder).join(path)).unwrap(),
                        *bytes,
                        "{folder:?} {path:?}"
                    );
                }
                names.insert(skill.name.as_str());
                checked += 1;
            }
        }
        assert_eq!(checked, copies.len());
        println!(
            "verified {checked} byte-copy destinations across {} skill names",
            names.len()
        );
        {
            let root = FileRoot::open_home(&setup.home).unwrap();
            let _lock = setup.lock().unwrap();
            let synced = setup
                .sync_locked(
                    &root,
                    &mut manifest,
                    &crate::skill_grow::tfl(&[]),
                    render_rule,
                    render_skills,
                )
                .unwrap();
            assert!(synced.blocked.is_empty(), "{synced:?}");
        }
        let restored = setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert!(!setup.data.join("personal.json").exists());
        println!(
            "restored {} managed files and directories",
            restored.written.len()
        );
    }

    #[test]
    fn rulesync_adds_cursor_to_the_existing_adoption_and_restores_every_tool() {
        let f = Fixture::new();
        let original_claude = f.text(CLAUDE);
        let original_codex = f.text(CODEX);
        let preview = || {
            f.setup
                .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
                .unwrap()
        };
        let adopt = |plan: &AdoptionPlan| {
            f.setup
                .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
        };
        adopt(&preview()).unwrap();

        // Change the current shared master through the normal pull-back review.
        f.write(CODEX, &format!("{}Later shared rule.\n", f.text(CODEX)));
        let pending = f.sync_with("");
        f.setup
            .review_using(
                &PullbackDecision {
                    id: pending.proposals[0].id.clone(),
                    action: PullbackAction::AllTools,
                    file: None,
                },
                |root, manifest| f.sync_review(root, manifest),
            )
            .unwrap();
        let old = f.setup.load().unwrap().unwrap();

        let cursor = ".cursor/rules/wenlan.mdc";
        fs::create_dir_all(f.setup.home.join(cursor).parent().unwrap()).unwrap();
        let original_cursor_body = "Cursor only.\r\nNo final newline.";
        let original_cursor = format!("{CURSOR_RULE_HEADER}{original_cursor_body}");
        let skill = ".cursor/skills/local/SKILL.md";
        let original_skill =
            "---\nname: local\ndescription: Cursor skill\nversion: '2.0'\n---\n\nOriginal body.\n";
        fs::create_dir_all(f.setup.home.join(skill).parent().unwrap()).unwrap();
        f.write(cursor, &original_cursor);
        f.write(skill, original_skill);
        let offer = f.sync_with("");
        assert!(offer
            .message
            .contains("Additional tools available: Cursor."));
        assert!(
            offer.written.is_empty() && offer.blocked.is_empty() && offer.proposals.is_empty(),
            "{offer:?}"
        );

        let plan = preview();
        assert!(plan
            .notes
            .iter()
            .any(|note| note == "Add to the existing setup: Cursor."));
        assert!(plan
            .files
            .iter()
            .all(|file| file.path.starts_with(".cursor/")));
        assert_eq!(plan.skills.len(), 1);
        assert!(plan.skills[0].byte_copy_reason.is_some());
        assert_eq!(f.text(cursor), original_cursor);

        f.write(cursor, "Changed during approval.\n");
        assert!(adopt(&plan).is_err());
        assert_eq!(f.text(cursor), "Changed during approval.\n");
        assert!(!f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .master
            .overlays
            .contains_key("cursor"));
        f.write(cursor, &original_cursor);

        let receipt = adopt(&preview()).unwrap();
        assert!(receipt
            .written
            .iter()
            .all(|path| Path::new(path).starts_with(".cursor")));
        assert!(receipt.message.contains("Added Cursor"));
        assert!(f.text(cursor).contains("Later shared rule."));
        assert!(f.text(cursor).contains("Cursor only."));
        assert_eq!(f.text(skill), original_skill);
        let extended = f.setup.load().unwrap().unwrap();
        assert_eq!(extended.master.overlays.len(), 3);
        assert_eq!(extended.master.overlays["cursor"], "Cursor only.\r\n");
        assert!(
            extended.master.shared.contains("No final newline."),
            "shared={:?}, cursor={:?}",
            extended.master.shared,
            extended.master.overlays["cursor"]
        );
        assert_eq!(f.text(cursor).matches("No final newline.").count(), 1);
        for (path, backup) in &old.backup {
            assert_eq!(&extended.backup[path], backup);
            assert_eq!(
                extended.delivered[path].delivered,
                old.delivered[path].delivered
            );
            assert_eq!(extended.delivered[path].at, old.delivered[path].at);
        }
        assert!(preview().files.is_empty());
        assert!(!f
            .sync_with("")
            .message
            .contains("Additional tools available"));

        f.write(cursor, &format!("{}Cursor edit to keep.\n", f.text(cursor)));
        assert!(
            f.text(cursor).starts_with(CURSOR_RULE_HEADER),
            "{}",
            f.text(cursor)
        );
        let pending = f.sync_with("");
        let [card] = pending.proposals.as_slice() else {
            panic!("expected one Cursor proposal, got {pending:?}");
        };
        assert_eq!(
            card.files.iter().map(Path::new).collect::<Vec<_>>(),
            [Path::new(cursor)]
        );
        f.setup
            .review_using(
                &PullbackDecision {
                    id: card.id.clone(),
                    action: PullbackAction::ToolOnly,
                    file: None,
                },
                |root, manifest| f.sync_review(root, manifest),
            )
            .unwrap();
        assert!(f.text(cursor).contains("Cursor edit to keep."));
        for path in [CLAUDE, CODEX] {
            assert!(!f.text(path).contains("Cursor edit to keep."));
        }
        let restore = f.setup.restore().unwrap();
        assert!(restore.blocked.is_empty(), "{restore:?}");
        assert_eq!(f.text(CLAUDE), original_claude);
        assert_eq!(
            f.text(CODEX),
            format!("{original_codex}Later shared rule.\n")
        );
        assert_eq!(
            f.text(cursor),
            format!("{original_cursor}\nCursor edit to keep.\n")
        );
        assert_eq!(f.text(skill), original_skill);
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_sharing_a_byte_copy_keeps_a_new_executable_asset() {
        use std::os::unix::fs::PermissionsExt;

        let f = Fixture::new();
        let folder = f.setup.home.join(".claude/skills/example");
        let codex = f.setup.home.join(".codex/skills/example");
        for skill in [&folder, &codex] {
            fs::create_dir_all(skill).unwrap();
            fs::write(
                skill.join("SKILL.md"),
                "---\nname: example\ndescription: Fixture\nversion: 1\n---\n\nBody.\n",
            )
            .unwrap();
        }
        f.adopt_from_plan();
        let scripts = folder.join("scripts");
        fs::create_dir(&scripts).unwrap();
        fs::set_permissions(&scripts, fs::Permissions::from_mode(0o750)).unwrap();
        let script = scripts.join("run.sh");
        fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o751)).unwrap();
        f.sync_with("");
        {
            accept_fixture_tool_proposal(&f).unwrap();
        }
        let delivered = f.sync_with("");
        assert!(delivered.blocked.is_empty(), "{delivered:?}");
        let copied = codex.join("scripts/run.sh");
        assert_eq!(fs::read(&copied).unwrap(), fs::read(&script).unwrap());
        assert_eq!(
            fs::metadata(&copied).unwrap().permissions().mode() & 0o7777,
            0o751
        );
        assert_eq!(
            fs::metadata(copied.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o750
        );
    }

    #[test]
    #[ignore = "requires the local pinned rulesync binary and an isolated test home"]
    fn rulesync_preview_byte_copies_a_package_rejected_by_the_pin() {
        let f = Fixture::new();
        let binary = PathBuf::from(std::env::var_os("WENLAN_TEST_RULESYNC_BINARY").unwrap());
        let rejected = "---\nname: rejected\ndescription: Fixture\npaths: 42\n---\n\nBody.\n";
        let valid = "---\nname: valid\ndescription: Fixture\n---\n\nBody.\n";
        for (name, text) in [("rejected", rejected), ("valid", valid)] {
            let folder = f.setup.home.join(".cursor/skills").join(name);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("SKILL.md"), text).unwrap();
        }
        let renderer = |target: &str, skills: &SkillPackages| {
            render_fixture_skills(&f.setup.data, &binary, target, skills)
        };
        let calls = std::cell::Cell::new(0);
        let error = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, |_, _| {
                calls.set(calls.get() + 1);
                bail!("rulesync checksum mismatch")
            })
            .unwrap_err();
        assert!(format!("{error:#}").contains("checksum mismatch"));
        assert_eq!(calls.get(), 1);
        assert!(!f.setup.data.join("personal.json").exists());
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, renderer)
            .unwrap();
        let copies: Vec<_> = plan
            .skills
            .iter()
            .filter(|skill| skill.byte_copy_reason.is_some())
            .map(|skill| skill.path.as_str())
            .collect();
        assert_eq!(copies, [".cursor/skills/rejected"]);
        assert!(plan.skills.iter().any(|skill| skill.path == copies[0]
            && skill.byte_copy_reason_code == Some(Code::SkillByteCopy)));
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, renderer)
            .unwrap();
        assert_eq!(f.text(".cursor/skills/rejected/SKILL.md"), rejected);
        // Rendered, not byte-copied; the renderer changed only the blank line
        // after the front matter, so the copy is the source.
        assert_eq!(f.text(".cursor/skills/valid/SKILL.md"), valid);
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_byte_copy_keeps_linked_skill_directory_and_file_modes() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let f = Fixture::new();
        let source = f.setup.home.join(".agents/skills/example");
        let skills = f.setup.home.join(".cursor/skills");
        fs::create_dir_all(source.join("scripts")).unwrap();
        fs::create_dir_all(&skills).unwrap();
        fs::write(
            source.join("SKILL.md"),
            "---\nname: example\ndescription: Fixture\nversion: 1\n---\n\nBody.\n",
        )
        .unwrap();
        fs::write(source.join("scripts/run.sh"), "#!/bin/sh\nexit 0\n").unwrap();
        for (path, mode) in [("", 0o755), ("scripts", 0o750), ("scripts/run.sh", 0o751)] {
            fs::set_permissions(source.join(path), fs::Permissions::from_mode(mode)).unwrap();
        }
        let destination = skills.join("example");
        symlink("../../.agents/skills/example", &destination).unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert!(plan.skills.iter().any(
            |skill| skill.path == ".cursor/skills/example" && skill.byte_copy_reason.is_some()
        ));
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o7777;
        for path in ["", "scripts", "scripts/run.sh"] {
            assert_eq!(
                mode(&destination.join(path)),
                mode(&source.join(path)),
                "{path}"
            );
        }
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(
            fs::read_link(destination).unwrap(),
            Path::new("../../.agents/skills/example")
        );
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_linked_skill_with_internal_symlink_stays_unmanaged() {
        use std::os::unix::fs::symlink;

        let f = Fixture::new();
        let source = f.setup.home.join(".agents/skills/example");
        let skills = f.setup.home.join(".cursor/skills");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&skills).unwrap();
        fs::write(
            source.join("SKILL.md"),
            "---\nname: example\ndescription: Fixture\nversion: 1\n---\n\nBody.\n",
        )
        .unwrap();
        fs::write(source.join("guide.txt"), "Original guide.\n").unwrap();
        symlink("guide.txt", source.join("alias.txt")).unwrap();
        let destination = skills.join("example");
        symlink("../../.agents/skills/example", &destination).unwrap();

        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert!(plan.skills.iter().any(|skill| {
            skill.path == ".cursor/skills/example"
                && matches!(&skill.outcome, wenlan_types::rulesync::AdoptionSkillOutcome::Skipped { reason } if reason.contains("linked assets"))
        }), "{plan:?}");
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert_eq!(
            fs::read_link(destination.join("alias.txt")).unwrap(),
            Path::new("guide.txt")
        );
    }

    #[test]
    fn ux_skill_56_added_tool_shares_a_portable_rule_and_keeps_its_own_edits() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let cursor = ".cursor/rules/wenlan.mdc";
        let later_rule = "Read the rollout checklist before shipping.\n";
        let harness = format!("{SHARED}{later_rule}");
        f.write(".agents/AGENTS.md", &harness);
        fs::create_dir(f.setup.home.join(".cursor")).unwrap();
        f.write(cursor, &format!("{harness}Cursor only.\n"));

        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert_eq!(
            f.text(cursor).matches(later_rule).count(),
            1,
            "{}",
            f.text(cursor)
        );
        assert_eq!(f.setup.load().unwrap().unwrap().master.shared, harness);
        let report = f.sync_with("");
        assert!(
            report.blocked.is_empty() && report.proposals.is_empty(),
            "{report:?}"
        );
        for path in [CLAUDE, CODEX] {
            assert_eq!(f.text(path).matches(later_rule).count(), 1, "{path}");
        }
        assert_eq!(f.text(".agents/AGENTS.md"), harness);
    }

    #[test]
    fn ux_skill_42_regular_sync_shares_a_new_one_tool_skill_without_listing() {
        let f = Fixture::new();
        let skill = f.setup.home.join(".claude/skills/solo/SKILL.md");
        fs::create_dir_all(skill.parent().unwrap()).unwrap();
        fs::write(
            &skill,
            "---\nname: solo\ndescription: Fixture\nversion: 1\n---\n\nDo the work.\n",
        )
        .unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.sync_with("");
        assert!(!f.setup.home.join(".agents/skills/solo/SKILL.md").exists());
        let (candidates, enrolled) = unreasoned_unshared_skill_names_in(&f.setup).unwrap();
        assert_eq!(
            candidates,
            ["solo"],
            "enrolled: {enrolled:?}, skills: {:?}",
            f.setup.load().unwrap().unwrap().master.skills
        );
        auto_share_after_sync_in(&f.setup, fixture_skill_renderer).unwrap();
        assert!(
            f.setup.home.join(".agents/skills/solo/SKILL.md").exists(),
            "{:?}",
            f.setup.load().unwrap().unwrap().skill_share_reasons
        );
        assert!(f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .skill_share_undo
            .contains_key("solo"));

        // The background sync runs every poll: with nothing changed, the
        // next one renders nothing, not even to check the kept Undo.
        let renders = std::cell::Cell::new(0);
        let counted = |target: &str, skills: &SkillPackages| {
            renders.set(renders.get() + 1);
            fixture_skill_renderer(target, skills)
        };
        auto_share_after_sync_in(&f.setup, counted).unwrap();
        auto_share_after_sync_in(&f.setup, counted).unwrap();
        assert_eq!(renders.get(), 0);

        // A changed copy is checked again, and its Undo goes.
        fs::write(
            f.setup.home.join(".agents/skills/solo/SKILL.md"),
            "---\nname: solo\n---\nChanged in place.\n",
        )
        .unwrap();
        auto_share_after_sync_in(&f.setup, counted).unwrap();
        assert!(renders.get() > 0);
        assert!(!f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .skill_share_undo
            .contains_key("solo"));
    }

    #[test]
    fn ux_skill_42_a_failed_auto_share_never_fails_the_skill_delivery() {
        let f = Fixture::new();
        let skill = f.setup.home.join(".claude/skills/solo/SKILL.md");
        fs::create_dir_all(skill.parent().unwrap()).unwrap();
        fs::write(
            &skill,
            "---\nname: solo\ndescription: Fixture\nversion: 1\n---\n\nDo the work.\n",
        )
        .unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.sync_with("");
        let ran = std::cell::Cell::new(false);
        let report = sync_registry_in(&f.setup, fixture_skill_renderer, || {
            ran.set(true);
            anyhow::bail!("the automatic share could not save the setup")
        })
        .unwrap();
        assert!(ran.get(), "the automatic share runs after the delivery");
        assert_eq!(report.message, "Checked installed skills");
    }

    #[test]
    fn rulesync_large_adopted_skill_proposes_only_the_changed_file() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".claude")).unwrap();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let folder = f.setup.home.join(".cursor/skills/large-skill");
        fs::create_dir_all(&folder).unwrap();
        let original =
            "---\nname: large-skill\ndescription: Fixture\nversion: 1\n---\n\nOriginal body.\n";
        let edited = original.replace("Original body.", "A reviewed change.");
        fs::write(folder.join("SKILL.md"), original).unwrap();
        for index in 0..502 {
            fs::write(
                folder.join(format!("asset-{index:03}.txt")),
                format!("Asset {index}\n"),
            )
            .unwrap();
        }
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert!(plan.skills[0].byte_copy_reason.is_some(), "{plan:?}");
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();

        fs::write(folder.join("SKILL.md"), &edited).unwrap();
        let pending = f.sync_with("");
        assert!(
            pending
                .blocked
                .iter()
                .any(|path| path.contains("need your approval")),
            "{pending:?}"
        );
        {
            let proposal = accept_fixture_tool_proposal(&f).unwrap();
            let [file] = proposal.files.as_slice() else {
                panic!("expected only SKILL.md in the proposal");
            };
            assert_eq!(file.path, "SKILL.md");
            assert!(file.text.as_deref().unwrap().contains("A reviewed change."));
        }
        let delivered = f.sync_with("");
        assert!(delivered.blocked.is_empty(), "{delivered:?}");
        let unchanged = f.sync_with("");
        assert!(
            unchanged.blocked.is_empty() && unchanged.written.is_empty(),
            "{unchanged:?}"
        );
        assert_eq!(fs::read_to_string(folder.join("SKILL.md")).unwrap(), edited);
        assert_eq!(
            fs::read_to_string(folder.join("asset-499.txt")).unwrap(),
            "Asset 499\n"
        );
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 503);
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(
            fs::read_to_string(folder.join("SKILL.md")).unwrap(),
            original
        );
    }

    fn write_step1d_skill(f: &Fixture, tool_dir: &str, body: &str, asset: &str) -> PathBuf {
        let folder = f.setup.home.join(tool_dir).join("skills/example");
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("SKILL.md"),
            format!("---\nname: example\ndescription: Fixture\nversion: 1\n---\n\n{body}\n"),
        )
        .unwrap();
        fs::write(folder.join("helper.py"), asset).unwrap();
        folder
    }

    #[test]
    fn rulesync_step1d_reviews_an_edit_with_adopted_variation_selectors() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".claude")).unwrap();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let body = "## ⚙\u{fe0f} Setup\nOriginal instructions.\n## ☀\u{fe0f} Daily workflow";
        let asset = format!("# {}\n", "a".repeat(82_782));
        let folder = write_step1d_skill(&f, ".cursor", body, &asset);
        f.adopt_from_plan();

        let entry = folder.join("SKILL.md");
        let original = fs::read_to_string(&entry).unwrap();
        let edited = original.replace("Original instructions.", "Edited instructions.");
        fs::write(&entry, &edited).unwrap();
        let pending = f.sync_with("");
        assert!(
            pending
                .blocked
                .iter()
                .any(|line| line.contains("need your approval")),
            "{pending:?}"
        );
        let proposal = accept_fixture_tool_proposal(&f).unwrap();
        assert_eq!(proposal.files.len(), 1);
        assert_eq!(proposal.files[0].path, "SKILL.md");
        assert!(proposal.files[0]
            .text
            .as_deref()
            .unwrap()
            .contains("Edited instructions."));
        assert!(f.sync_with("").blocked.is_empty());
        assert_eq!(fs::read_to_string(&entry).unwrap(), edited);
        assert_eq!(fs::read_to_string(folder.join("helper.py")).unwrap(), asset);

        fs::write(
            &entry,
            edited.replace("Edited instructions.", "Another edit.\u{fe0f}"),
        )
        .unwrap();
        let blocked = f.sync_with("");
        assert!(
            blocked
                .blocked
                .iter()
                .any(|line| line.contains("invisible")),
            "{blocked:?}"
        );
        assert!(accept_fixture_tool_proposal(&f).is_err());
    }

    #[test]
    fn rulesync_step1d_shows_large_changed_assets_alongside_small_edits() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".claude")).unwrap();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let asset = format!("# {}\n", "a".repeat(82_782));
        let folder = write_step1d_skill(&f, ".cursor", "Original instructions.", &asset);
        f.adopt_from_plan();

        let entry = folder.join("SKILL.md");
        let edited = fs::read_to_string(&entry)
            .unwrap()
            .replace("Original instructions.", "Edited instructions.");
        fs::write(&entry, &edited).unwrap();
        let edited_asset = format!("{asset}# A change to the long script\n");
        fs::write(folder.join("helper.py"), &edited_asset).unwrap();
        let pending = f.sync_with("");
        assert!(
            pending
                .blocked
                .iter()
                .any(|line| line.contains("need your approval")),
            "{pending:?}"
        );
        let proposal = accept_fixture_tool_proposal(&f).unwrap();
        assert!(proposal
            .files
            .iter()
            .any(|file| file.path == "SKILL.md" && file.text.as_deref() == Some(&edited)));
        let changes = proposal.changes.unwrap();
        let [large] = changes.oversized.as_slice() else {
            panic!("expected one oversized asset: {changes:?}");
        };
        use sha2::{Digest, Sha256};
        assert_eq!(large.path, "helper.py");
        let before = large.before.as_ref().unwrap();
        assert_eq!(before.bytes, asset.len());
        assert_eq!(before.sha256, format!("{:x}", Sha256::digest(asset)));
        assert_eq!(large.after.bytes, edited_asset.len());
        assert_eq!(
            large.after.sha256,
            format!("{:x}", Sha256::digest(&edited_asset))
        );
        assert!(f.sync_with("").blocked.is_empty());
        assert_eq!(
            fs::read_to_string(folder.join("helper.py")).unwrap(),
            edited_asset
        );
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_step1d_reports_an_existing_directory_mode_mismatch() {
        use std::os::unix::fs::PermissionsExt as _;

        let f = Fixture::new();
        let source = write_step1d_skill(&f, ".claude", "Original body.", "# Helper\n");
        let destination = write_step1d_skill(&f, ".codex", "Original body.", "# Helper\n");
        fs::set_permissions(&source, fs::Permissions::from_mode(0o750)).unwrap();
        fs::set_permissions(&destination, fs::Permissions::from_mode(0o755)).unwrap();
        f.adopt_from_plan();
        let file = source.join("SKILL.md");
        let edited = fs::read_to_string(&file)
            .unwrap()
            .replace("Original body.", "Edited body.");
        fs::write(file, &edited).unwrap();
        f.sync_with("");
        accept_fixture_tool_proposal(&f).unwrap();
        let synced = f.sync_with("");
        let mode = fs::metadata(&destination).unwrap().permissions().mode() & 0o7777;
        assert!(
            mode == 0o750
                || synced
                    .blocked
                    .iter()
                    .any(|line| line.contains(".codex/skills/example")
                        && line.contains("permissions")),
            "mode {mode:o}, {synced:?}"
        );
        assert_eq!(
            fs::read_to_string(destination.join("SKILL.md")).unwrap(),
            edited
        );
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_step1g_shared_content_edit_keeps_the_peers_file_mode() {
        use std::os::unix::fs::PermissionsExt as _;

        let f = Fixture::new();
        let source = write_step1d_skill(&f, ".claude", "Original body.", "# Helper\n");
        let peer = write_step1d_skill(&f, ".codex", "Original body.", "# Helper\n");
        let source_asset = source.join("helper.py");
        let peer_asset = peer.join("helper.py");
        fs::set_permissions(&source_asset, fs::Permissions::from_mode(0o666)).unwrap();
        fs::set_permissions(&peer_asset, fs::Permissions::from_mode(0o600)).unwrap();
        for (folder, mode) in [(&source, 0o666), (&peer, 0o600)] {
            let untouched = folder.join("untouched.txt");
            fs::write(&untouched, b"Same original contents\n").unwrap();
            fs::set_permissions(untouched, fs::Permissions::from_mode(mode)).unwrap();
        }
        f.adopt_from_plan();
        allow_fixture_tool_folders(&f);
        let edited = b"# Updated helper\n";
        fs::write(&source_asset, edited).unwrap();
        let preview = share_step1e_skill(&f);
        let change = preview
            .files
            .iter()
            .find(|change| Path::new(&change.path) == Path::new(".codex/skills/example/helper.py"))
            .unwrap();
        assert_eq!(change.before.as_ref().unwrap().permissions, "0600");
        assert_eq!(change.after.as_ref().unwrap().permissions, "0600");
        assert!(!preview
            .files
            .iter()
            .any(|change| change.path.ends_with("untouched.txt")));
        assert!(f.sync_with("").blocked.is_empty());
        assert_eq!(fs::read(&peer_asset).unwrap(), edited);
        for path in [peer_asset, peer.join("untouched.txt")] {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o7777,
                0o600
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_step1d_shared_asset_mode_only_edit_is_reviewable() {
        use std::os::unix::fs::PermissionsExt as _;

        let f = Fixture::new();
        let source = write_step1d_skill(&f, ".claude", "Original body.", "# Helper\n");
        let destination = write_step1d_skill(&f, ".codex", "Original body.", "# Helper\n");
        let source_asset = source.join("helper.py");
        let destination_asset = destination.join("helper.py");
        for asset in [&source_asset, &destination_asset] {
            fs::set_permissions(asset, fs::Permissions::from_mode(0o644)).unwrap();
        }
        f.adopt_from_plan();
        fs::set_permissions(&source_asset, fs::Permissions::from_mode(0o755)).unwrap();

        let pending = f.sync_with("");
        assert!(
            pending
                .blocked
                .iter()
                .any(|line| line.contains("need your approval")),
            "{pending:?}"
        );
        let proposal = accept_fixture_tool_proposal(&f).unwrap();
        assert!(proposal.files.iter().any(|file| file.path == "helper.py"));
        let synced = f.sync_with("");
        assert!(synced.blocked.is_empty(), "{synced:?}");
        assert_eq!(
            fs::metadata(&destination_asset)
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o755
        );
    }

    #[test]
    fn rulesync_step1d_restores_an_adopted_asset_after_an_approved_deletion() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let claude = write_step1d_skill(&f, ".claude", "Original body.", "# Claude helper\n");
        let cursor = write_step1d_skill(&f, ".cursor", "Original body.", "# Cursor helper\n");
        let claude_asset = claude.join("helper.py");
        let cursor_asset = cursor.join("helper.py");
        f.adopt_from_plan();
        fs::remove_file(&cursor_asset).unwrap();
        f.sync_with("");
        let proposal = accept_fixture_tool_proposal(&f).unwrap();
        assert_eq!(proposal.changes.unwrap().removed, ["helper.py"]);
        let delivered = f.sync_with("");
        assert!(delivered.blocked.is_empty(), "{delivered:?}");
        let deleted_in_both_tools = !claude_asset.exists() && !cursor_asset.exists();

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert!(deleted_in_both_tools);
        assert_eq!(
            fs::read_to_string(claude_asset).unwrap(),
            "# Claude helper\n"
        );
        assert_eq!(
            fs::read_to_string(cursor_asset).unwrap(),
            "# Cursor helper\n"
        );
    }

    #[test]
    fn rulesync_step1d_shared_preview_names_a_differing_tool_variant_it_overwrites() {
        use wenlan_types::rulesync_skill::SaveSkillResult;

        let f = Fixture::new();
        write_step1d_skill(&f, ".codex", "Original body.", "# Original helper\n");
        let claude = write_step1d_skill(&f, ".claude", "Original body.", "# Original helper\n");
        let cursor = write_step1d_skill(&f, ".cursor", "Original body.", "# Original helper\n");
        f.adopt_from_plan();
        let other = claude.join("helper.py");
        fs::write(&other, "# Saved Claude-only helper\n").unwrap();
        f.sync_with("");
        rulesync_registry::accept_only_tool_proposal(&f.setup, None, fixture_skill_renderer)
            .unwrap();
        let initial = f.sync_with("");
        assert!(initial.blocked.is_empty(), "{initial:?}");
        assert_eq!(
            fs::read_to_string(&other).unwrap(),
            "# Saved Claude-only helper\n"
        );

        let entry = cursor.join("SKILL.md");
        let edited = fs::read_to_string(&entry)
            .unwrap()
            .replace("Original body.", "Cursor edit.");
        fs::write(&entry, &edited).unwrap();
        fs::write(cursor.join("new-notes.txt"), "New asset.\n").unwrap();
        f.sync_with("");
        let review = |token| {
            rulesync_registry::review_only_tool_proposal(&f.setup, token, fixture_skill_renderer)
        };
        let SaveSkillResult::ReviewPreview { proposal, delivery } = review(None).unwrap() else {
            panic!("expected a shared review preview");
        };
        assert!(!proposal.files.iter().any(|file| file.path == "helper.py"));
        assert!(delivery.blocked.is_empty(), "{delivery:?}");
        assert_eq!(delivery.cleared_overrides, [SavedSkillTool::ClaudeCode]);
        let planned: BTreeSet<_> = delivery
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(
            planned,
            BTreeSet::from([
                ".claude/skills/example/SKILL.md",
                ".claude/skills/example/helper.py",
                ".claude/skills/example/new-notes.txt",
                ".codex/skills/example/SKILL.md",
                ".codex/skills/example/new-notes.txt",
            ])
        );
        assert_eq!(
            fs::read_to_string(&other).unwrap(),
            "# Saved Claude-only helper\n"
        );
        assert!(!claude.join("new-notes.txt").exists());

        // The same proposal id must not authorize a changed set of destinations.
        fs::write(&other, "# Another Claude edit during review\n").unwrap();
        assert!(review(Some(&delivery.token)).is_err());
        assert_eq!(
            fs::read_to_string(&other).unwrap(),
            "# Another Claude edit during review\n"
        );
        assert!(!claude.join("new-notes.txt").exists());
        fs::write(&other, "# Saved Claude-only helper\n").unwrap();

        let SaveSkillResult::Saved {
            delivery: Some(delivered),
            ..
        } = review(Some(&delivery.token)).unwrap()
        else {
            panic!("expected a saved skill");
        };
        assert!(delivered.blocked.is_empty(), "{delivered:?}");
        let written: BTreeSet<_> = delivered
            .written
            .iter()
            .map(|path| path.replace(std::path::MAIN_SEPARATOR, "/"))
            .collect();
        assert_eq!(written, planned.into_iter().map(str::to_owned).collect());
        assert_eq!(fs::read_to_string(&other).unwrap(), "# Original helper\n");
        assert_eq!(
            fs::read_to_string(claude.join("new-notes.txt")).unwrap(),
            "New asset.\n"
        );
        assert_eq!(f.text(".codex/skills/example/SKILL.md"), edited);
    }

    fn accept_fixture_tool_proposal(
        f: &Fixture,
    ) -> Result<wenlan_types::rulesync_skill::SkillProposal> {
        rulesync_registry::accept_only_tool_proposal(
            &f.setup,
            Some(wenlan_types::rulesync_skill::SavedSkillScope::Shared),
            fixture_skill_renderer,
        )
    }

    fn preview_step1e_skill(f: &Fixture) -> wenlan_types::rulesync_skill::SkillDeliveryPreview {
        use wenlan_types::rulesync_skill::SaveSkillResult;

        let SaveSkillResult::ReviewPreview { delivery, .. } =
            rulesync_registry::review_only_tool_proposal(&f.setup, None, fixture_skill_renderer)
                .unwrap()
        else {
            panic!("expected a skill preview");
        };
        delivery
    }

    fn accept_step1e_skill(
        f: &Fixture,
        preview: &wenlan_types::rulesync_skill::SkillDeliveryPreview,
    ) -> RulesSyncReport {
        use wenlan_types::rulesync_skill::SaveSkillResult;

        let SaveSkillResult::Saved {
            delivery: Some(report),
            ..
        } = rulesync_registry::review_only_tool_proposal(
            &f.setup,
            Some(&preview.token),
            fixture_skill_renderer,
        )
        .unwrap()
        else {
            panic!("expected an approved delivery");
        };
        report
    }

    fn share_step1e_skill(f: &Fixture) -> wenlan_types::rulesync_skill::SkillDeliveryPreview {
        f.sync_with("");
        let preview = preview_step1e_skill(f);
        assert!(preview.blocked.is_empty(), "{preview:?}");
        let before = step1e_tree(&f.setup.home);
        let accepted = accept_step1e_skill(f, &preview);
        assert!(accepted.blocked.is_empty(), "{accepted:?}");
        let after = step1e_tree(&f.setup.home);
        let changed: BTreeSet<_> = before
            .keys()
            .chain(after.keys())
            .filter(|path| before.get(*path) != after.get(*path))
            .cloned()
            .collect();
        let planned: BTreeSet<_> = preview
            .files
            .iter()
            .flat_map(|change| std::iter::once(&change.path).chain(&change.renamed_from))
            .map(PathBuf::from)
            .collect();
        assert_eq!(changed, planned);
        preview
    }

    // Fake homes are inside the repository. Give these fixtures the
    // same destination access as a tool home outside a Git worktree.
    pub(super) fn allow_fixture_tool_folders(f: &Fixture) {
        let _lock = f.setup.lock().unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let mut worktrees = DeliveryWorktrees::new(&f.setup.home).unwrap();
        for target in PERSONAL_TARGETS {
            if let Some(worktree) = worktrees.at(target.folder()).unwrap() {
                assert!(f._temp.path().starts_with(&worktree));
                manifest
                    .worktree_writes
                    .insert(target.folder().to_owned(), worktree);
            }
        }
        f.setup.save(&manifest).unwrap();
    }

    #[test]
    fn rulesync_step1f_rejects_saved_approvals_without_recipients() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        write_step1d_skill(&f, ".claude", "Original body.", "# Original helper\n");
        f.adopt_from_plan();
        allow_fixture_tool_folders(&f);
        f.write(".claude/skills/example/helper.py", "# Reviewed helper\n");
        share_step1e_skill(&f);

        fs::create_dir(f.setup.home.join(".cursor")).unwrap();
        f.write(".cursor/rules/wenlan.mdc", "Cursor's rules.\n");
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let state = f.setup.data.join("skills.json");
        let mut stored: serde_json::Value =
            serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
        stored["state"]["kept"]["example"]
            .as_object_mut()
            .unwrap()
            .remove("shared_reviewed");
        fs::write(&state, serde_json::to_vec(&stored).unwrap()).unwrap();
        let before = step1e_tree(&f.setup.home);

        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let _lock = f.setup.lock().unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let sync = f.sync_review(&root, &mut manifest);
        let received = f
            .setup
            .home
            .join(".cursor/skills/example/SKILL.md")
            .exists();
        assert!(
            !received,
            "sync delivered a skill from an older approval to Cursor: {sync:?}"
        );
        let message = format!("{:#}", sync.unwrap_err());
        assert!(message.contains("wenlan rules restore"), "{message}");
        assert!(message.contains("adopt again"), "{message}");
        assert_eq!(step1e_tree(&f.setup.home), before);
    }

    #[test]
    fn rulesync_restore_keeps_a_new_native_skill_shared_with_no_other_tool() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        fs::create_dir(f.setup.home.join(".claude/skills")).unwrap();
        let original_rule = f.text(CLAUDE);
        f.adopt_from_plan();
        allow_fixture_tool_folders(&f);
        let skill = write_step1d_skill(&f, ".claude", "New skill.", "# New helper\n");
        share_step1e_skill(&f);
        fs::rename(skill.join("helper.py"), skill.join("renamed.py")).unwrap();
        share_step1e_skill(&f);

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(f.text(CLAUDE), original_rule);
        assert!(skill.join("SKILL.md").is_file());
        assert_eq!(
            fs::read_to_string(skill.join("renamed.py")).unwrap(),
            "# New helper\n"
        );
        assert!(!skill.join("helper.py").exists());
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_step1f_restores_contents_before_read_only_directory_modes() {
        use std::os::unix::fs::PermissionsExt;

        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let skill = write_step1d_skill(&f, ".claude", "Original body.", "# Helper\n");
        let docs = skill.join("docs");
        let nested = docs.join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("guide.md"), b"Original guide\n").unwrap();
        fs::set_permissions(&nested, fs::Permissions::from_mode(0o551)).unwrap();
        fs::set_permissions(&docs, fs::Permissions::from_mode(0o555)).unwrap();
        let before = step1e_tree(&f.setup.home);
        f.adopt_from_plan();
        allow_fixture_tool_folders(&f);
        for path in [&docs, &nested] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::remove_dir_all(&docs).unwrap();
        share_step1e_skill(&f);

        let restored = f.setup.restore();
        let after = step1e_tree(&f.setup.home);
        for path in [&docs, &nested] {
            if path.exists() {
                fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        let restored = restored.unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(after, before);
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_step1f_retries_restore_below_an_originally_read_only_directory() {
        use std::os::unix::fs::PermissionsExt;

        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let skill = write_step1d_skill(&f, ".claude", "Original body.", "# Helper\n");
        let docs = skill.join("docs");
        let guide = docs.join("guide.md");
        fs::create_dir(&docs).unwrap();
        fs::write(&guide, b"Original guide\n").unwrap();
        fs::set_permissions(&docs, fs::Permissions::from_mode(0o555)).unwrap();
        let before = step1e_tree(&f.setup.home);
        f.adopt_from_plan();
        allow_fixture_tool_folders(&f);
        fs::set_permissions(&docs, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(&guide, b"Reviewed guide\n").unwrap();
        share_step1e_skill(&f);
        fs::write(&guide, b"An edit that still needs attention\n").unwrap();

        let first = f.setup.restore().unwrap();
        assert!(!first.blocked.is_empty(), "{first:?}");
        assert_eq!(
            fs::read(&guide).unwrap(),
            b"An edit that still needs attention\n"
        );

        fs::write(&guide, b"Reviewed guide\n").unwrap();
        let restored = f.setup.restore();
        let after = step1e_tree(&f.setup.home);
        fs::set_permissions(&docs, fs::Permissions::from_mode(0o755)).unwrap();
        let restored = restored.unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(after, before);
    }

    #[test]
    fn rulesync_step1g_restore_keeps_a_persons_directory_deletion() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let folder = write_step1d_skill(&f, ".claude", "Original body.", "# Helper\n");
        let docs = folder.join("docs");
        let guide = docs.join("guide.md");
        fs::create_dir(&docs).unwrap();
        fs::write(&guide, b"Original guide\n").unwrap();
        f.adopt_from_plan();
        allow_fixture_tool_folders(&f);
        fs::remove_file(&guide).unwrap();
        share_step1e_skill(&f);
        assert!(docs.is_dir(), "the approval removed the guide only");
        fs::remove_dir(&docs).unwrap();
        let before = tree(&f.setup.home);

        let restored = f.setup.restore().unwrap();

        assert!(
            !docs.exists(),
            "restore recreated the directory the person deleted"
        );
        // The folder the person deleted is named with the step that lets
        // restore go ahead, the guide it held is named too, and nothing is
        // written.
        for path in [&docs, &guide] {
            let relative = path.strip_prefix(&f.setup.home).unwrap();
            assert!(
                restored
                    .blocked
                    .iter()
                    .any(|message| slashes(message)
                        .starts_with(&slashes(relative.to_string_lossy()))),
                "{restored:?}"
            );
        }
        assert!(
            restored.blocked.iter().any(|message| slashes(message)
                .starts_with(".claude/skills/example/docs changed since delivery")
                && message.contains(TO_REVIEW_COMMAND)
                && message.contains(SYNC_COMMAND)),
            "{restored:?}"
        );
        assert!(restored.written.is_empty(), "{restored:?}");
        assert_eq!(tree(&f.setup.home), before);
        let manifest = f.setup.load().unwrap().expect("backup retained");
        assert!(
            manifest.adopted,
            "a refused restore keeps the setup adopted"
        );
        assert!(manifest
            .delivered
            .contains_key(Path::new(".claude/skills/example/docs")));
        assert!(manifest
            .delivered
            .contains_key(Path::new(".claude/skills/example/docs/guide.md")));

        // Following the step: sync raises the deletion as a change to the
        // skill, the person keeps it for this tool, and restore finishes.
        let synced = f.sync_with("");
        assert!(
            synced
                .blocked
                .iter()
                .any(|line| line.contains(TO_REVIEW_COMMAND)),
            "{synced:?}"
        );
        rulesync_registry::accept_only_tool_proposal(&f.setup, None, fixture_skill_renderer)
            .unwrap();
        let completed = f.setup.restore().unwrap();
        assert!(completed.blocked.is_empty(), "{completed:?}");
        // Restore puts back the person's original folder as it was before
        // adoption.
        assert_eq!(fs::read_to_string(&guide).unwrap(), "Original guide\n");
        assert_restored_unadopted_store(&f);
    }

    #[test]
    fn rulesync_step1f_readoption_reoffers_the_saved_skill() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        fs::create_dir(f.setup.home.join(".cursor")).unwrap();
        f.write(".cursor/rules/wenlan.mdc", "Cursor's rules.\n");
        f.adopt_from_plan();
        allow_fixture_tool_folders(&f);
        write_step1d_skill(&f, ".claude", "Saved skill.", "# Saved helper\n");
        let peer = f.setup.home.join(".cursor/skills/example/SKILL.md");
        share_step1e_skill(&f);
        assert!(peer.exists());

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert!(!peer.exists());
        // Re-enroll just the peer to show that the retained shared source
        // can produce another delivery even without its original tool.
        fs::remove_dir_all(f.setup.home.join(".claude")).unwrap();
        f.adopt_from_plan();
        allow_fixture_tool_folders(&f);
        let sync = f.sync_with("");
        assert!(
            !peer.exists(),
            "the saved skill needs a new delivery review"
        );
        assert!(
            sync.blocked.iter().any(|message| {
                message.contains(".cursor") && message.contains(TO_REVIEW_COMMAND)
            }),
            "The saved skill must be offered to Cursor again: {sync:?}"
        );
        let preview = preview_step1e_skill(&f);
        assert!(!preview.files.is_empty(), "{preview:?}");
        assert!(preview
            .files
            .iter()
            .all(|change| change.path.starts_with(".cursor/")));
        accept_step1e_skill(&f, &preview);
        assert!(fs::read_to_string(peer).unwrap().contains("Saved skill."));
        assert!(f.sync_with("").blocked.is_empty());
    }

    #[test]
    fn rulesync_step1h_restore_checks_renamed_parents_of_missing_files() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let skill = write_step1d_skill(&f, ".claude", "Original body.", "# Helper\n");
        let docs = skill.join("docs");
        let renamed = skill.join("Docs");
        let guide = docs.join("guide.md");
        fs::create_dir(&docs).unwrap();
        fs::write(&guide, b"Original guide\n").unwrap();
        f.adopt_from_plan();
        allow_fixture_tool_folders(&f);
        fs::remove_file(&guide).unwrap();
        share_step1e_skill(&f);
        fs::rename(&docs, &renamed).unwrap();
        let aliases = docs.is_dir();
        eprintln!("The old parent spelling resolves to the renamed directory: {aliases}");

        let restored = f.setup.restore().unwrap();

        assert!(renamed.is_dir());
        assert!(!renamed.join("guide.md").exists(), "{restored:?}");
        let relative = guide.strip_prefix(&f.setup.home).unwrap();
        let reason = if aliases { "spelling" } else { "missing" };
        assert!(
            restored.blocked.iter().any(|message| {
                slashes(message).starts_with(&slashes(relative.to_string_lossy()))
                    && message.contains(reason)
            }),
            "{restored:?}"
        );
        let manifest = f.setup.load().unwrap().expect("backup retained");
        assert!(manifest.delivered.contains_key(relative));
        assert!(manifest.delivered.contains_key(relative.parent().unwrap()));
    }

    #[test]
    fn rulesync_step1g_restore_keeps_an_unreviewed_case_only_rename() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let skill = write_step1d_skill(&f, ".claude", "Original body.", "# Helper\n");
        let old = skill.join("guide.md");
        let renamed = skill.join("Guide.md");
        fs::write(&old, b"Original guide\n").unwrap();
        f.adopt_from_plan();
        allow_fixture_tool_folders(&f);
        fs::write(&old, b"Reviewed guide\n").unwrap();
        share_step1e_skill(&f);
        fs::rename(&old, &renamed).unwrap();
        eprintln!(
            "The old spelling resolves to the renamed entry: {}",
            old.is_file()
        );

        let restored = f.setup.restore().unwrap();

        assert_eq!(fs::read(&renamed).unwrap(), b"Reviewed guide\n");
        let entries = fs::read_dir(skill)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<BTreeSet<_>>();
        assert!(entries.contains(std::ffi::OsStr::new("Guide.md")));
        assert!(!entries.contains(std::ffi::OsStr::new("guide.md")));
        assert!(
            restored
                .blocked
                .iter()
                .any(|reason| reason.contains("guide.md")),
            "{restored:?}"
        );
        assert!(f.setup.load().unwrap().is_some());
    }

    #[test]
    fn rulesync_step1f_approves_case_only_asset_renames_and_restores_the_spelling() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let claude = write_step1d_skill(&f, ".claude", "Original body.", "# Helper\n");
        let cursor = write_step1d_skill(&f, ".cursor", "Original body.", "# Helper\n");
        // APFS also aliases the two lowercase Greek sigmas, which stay
        // distinct when Rust merely lowercases their spellings.
        let renames = [("guide.md", "Guide.md"), ("σ.md", "ς.md")];
        let mut aliases = BTreeMap::new();
        for (old, new) in renames {
            for folder in [&claude, &cursor] {
                fs::write(folder.join(old), b"Original guide\n").unwrap();
            }
            aliases.insert(old, claude.join(new).is_file());
            eprintln!("Fixture sees {old} and {new} as aliases: {}", aliases[old]);
        }
        let before = step1e_tree(&f.setup.home);
        f.adopt_from_plan();
        allow_fixture_tool_folders(&f);
        for (old, new) in renames {
            fs::rename(cursor.join(old), cursor.join(new)).unwrap();
            fs::write(cursor.join(new), b"Revised guide\n").unwrap();
        }
        f.sync_with("");
        let preview = preview_step1e_skill(&f);
        assert!(preview.blocked.is_empty(), "{preview:?}");
        let peer = Path::new(".claude/skills/example");
        for (old, new) in renames {
            let old_path = peer.join(old);
            let new_path = peer.join(new);
            let change = preview
                .files
                .iter()
                .find(|change| Path::new(&change.path) == new_path)
                .unwrap();
            assert_eq!(
                change.renamed_from.as_deref().map(Path::new),
                aliases[old].then_some(old_path.as_path())
            );
            assert_eq!(
                preview
                    .files
                    .iter()
                    .any(|change| Path::new(&change.path) == old_path),
                !aliases[old],
                "{preview:?}"
            );
        }
        let accepted = accept_step1e_skill(&f, &preview);
        assert!(accepted.blocked.is_empty(), "{accepted:?}");
        let after = step1e_tree(&f.setup.home);
        for (old, new) in renames {
            assert!(after.contains_key(&peer.join(new)), "{preview:?}");
            assert!(!after.contains_key(&peer.join(old)), "{preview:?}");
            assert_eq!(fs::read(claude.join(new)).unwrap(), b"Revised guide\n");
        }
        let synced = f.sync_with("");
        assert!(
            synced.blocked.is_empty() && synced.written.is_empty(),
            "{synced:?}"
        );

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(step1e_tree(&f.setup.home), before);
    }

    #[test]
    fn rulesync_step1e_reverting_a_blocked_peer_cannot_expand_an_approval() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let claude = write_step1d_skill(&f, ".claude", "Original body.", "# Original helper\n");
        let cursor = write_step1d_skill(&f, ".cursor", "Original body.", "# Original helper\n");
        f.adopt_from_plan();
        fs::write(claude.join("helper.py"), "# Claude-only helper\n").unwrap();
        f.sync_with("");
        rulesync_registry::accept_only_tool_proposal(&f.setup, None, fixture_skill_renderer)
            .unwrap();
        assert!(f.sync_with("").blocked.is_empty());

        fs::write(cursor.join("helper.py"), "# Cursor shared helper\n").unwrap();
        f.sync_with("");
        // An unrelated edit after proposal creation blocks all Claude delivery.
        let unrelated = claude.join("unrelated.txt");
        fs::write(&unrelated, "A local draft\n").unwrap();
        let preview = preview_step1e_skill(&f);
        assert!(!preview.blocked.is_empty(), "{preview:?}");
        assert!(preview
            .files
            .iter()
            .all(|change| !change.path.starts_with(".claude/")));
        let accepted = rulesync_registry::review_only_tool_proposal(
            &f.setup,
            Some(&preview.token),
            fixture_skill_renderer,
        );
        assert!(accepted.is_err(), "{accepted:?}");
        fs::remove_file(unrelated).unwrap();
        f.sync_with("");
        assert_eq!(
            fs::read_to_string(claude.join("helper.py")).unwrap(),
            "# Claude-only helper\n",
            "{accepted:?}"
        );
        let current = preview_step1e_skill(&f);
        assert_ne!(current.token, preview.token);
        assert!(rulesync_registry::review_only_tool_proposal(
            &f.setup,
            Some(&preview.token),
            fixture_skill_renderer,
        )
        .is_err());
        assert!(current
            .files
            .iter()
            .any(|change| change.path == ".claude/skills/example/helper.py"));
    }

    #[test]
    fn rulesync_step1e_restores_a_removed_populated_directory() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let claude = write_step1d_skill(&f, ".claude", "Original body.", "# Helper\n");
        let cursor = write_step1d_skill(&f, ".cursor", "Original body.", "# Helper\n");
        for folder in [&claude, &cursor] {
            fs::create_dir(folder.join("docs")).unwrap();
            fs::write(folder.join("docs/guide.md"), b"Original guide\n").unwrap();
        }
        let before = step1e_tree(&f.setup.home);
        f.adopt_from_plan();
        fs::remove_dir_all(cursor.join("docs")).unwrap();
        let preview = share_step1e_skill(&f);
        assert!(preview.files.iter().any(|change| {
            change.path == ".claude/skills/example/docs"
                && change.before.as_ref().is_some_and(|entry| entry.directory)
                && change.after.is_none()
        }));
        let peer_directory_was_removed = !claude.join("docs").exists();
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(step1e_tree(&f.setup.home), before);
        assert!(peer_directory_was_removed);
    }

    #[test]
    fn rulesync_step1e_restores_after_readding_a_deleted_asset() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        write_step1d_skill(&f, ".claude", "Original body.", "# Claude helper\n");
        let cursor = write_step1d_skill(&f, ".cursor", "Original body.", "# Cursor helper\n");
        let before = step1e_tree(&f.setup.home);
        f.adopt_from_plan();
        let asset = cursor.join("helper.py");
        fs::remove_file(&asset).unwrap();
        share_step1e_skill(&f);
        fs::write(&asset, "# Re-added helper\n").unwrap();
        share_step1e_skill(&f);
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(step1e_tree(&f.setup.home), before);
    }

    #[test]
    fn rulesync_step1e_restores_the_old_name_after_an_approved_rename() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        write_step1d_skill(&f, ".claude", "Original body.", "# Claude helper\n");
        let cursor = write_step1d_skill(&f, ".cursor", "Original body.", "# Cursor helper\n");
        let before = step1e_tree(&f.setup.home);
        f.adopt_from_plan();
        fs::rename(cursor.join("helper.py"), cursor.join("renamed.py")).unwrap();
        share_step1e_skill(&f);
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(
            step1e_tree(&f.setup.home).keys().collect::<Vec<_>>(),
            before.keys().collect::<Vec<_>>()
        );
        assert_eq!(step1e_tree(&f.setup.home), before);
    }

    #[test]
    fn rulesync_step1e_deletes_a_peer_asset_missing_from_its_old_snapshot() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let claude = write_step1d_skill(&f, ".claude", "Original body.", "# Original helper\n");
        let cursor = write_step1d_skill(&f, ".cursor", "Original body.", "# Original helper\n");
        f.adopt_from_plan();
        let common = "# Same approved helper\n";
        fs::write(claude.join("helper.py"), common).unwrap();
        f.sync_with("");
        rulesync_registry::accept_only_tool_proposal(&f.setup, None, fixture_skill_renderer)
            .unwrap();
        assert!(f.sync_with("").blocked.is_empty());
        fs::write(cursor.join("helper.py"), common).unwrap();
        fs::write(cursor.join("added.txt"), "Extra asset\n").unwrap();
        share_step1e_skill(&f);
        let peer_asset = claude.join("added.txt");
        assert!(peer_asset.is_file());

        fs::remove_file(cursor.join("added.txt")).unwrap();
        f.sync_with("");
        let preview = preview_step1e_skill(&f);
        let accepted = accept_step1e_skill(&f, &preview);
        assert!(accepted.blocked.is_empty(), "{preview:?}\n{accepted:?}");
        assert!(preview
            .files
            .iter()
            .any(|change| change.path == ".claude/skills/example/added.txt"));
        assert!(!peer_asset.exists());
        assert!(f.sync_with("").blocked.is_empty());
    }

    #[test]
    fn rulesync_step1e_sync_cannot_extend_a_review_to_a_new_tool() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        write_step1d_skill(&f, ".claude", "Original body.", "# Claude helper\n");
        let cursor = write_step1d_skill(&f, ".cursor", "Original body.", "# Cursor helper\n");
        f.adopt_from_plan();
        fs::write(cursor.join("helper.py"), "# Reviewed helper\n").unwrap();
        let preview = share_step1e_skill(&f);
        assert!(preview
            .files
            .iter()
            .all(|path| !path.path.starts_with(".codex/")));

        let codex = write_step1d_skill(&f, ".codex", "Original body.", "# New tool's helper\n");
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let synced = f.sync_with("");
        assert!(synced.written.is_empty(), "{synced:?}");
        assert!(
            synced
                .blocked
                .iter()
                .any(|line| line.contains(TO_REVIEW_COMMAND)),
            "{synced:?}"
        );
        assert_eq!(
            fs::read(codex.join("helper.py")).unwrap(),
            b"# New tool's helper\n"
        );
        let next = preview_step1e_skill(&f);
        assert!(
            next.blocked.is_empty() && !next.files.is_empty(),
            "{next:?}"
        );
        assert!(next
            .files
            .iter()
            .all(|change| change.path.starts_with(".codex/")));
        accept_step1e_skill(&f, &next);
        assert_eq!(
            fs::read(codex.join("helper.py")).unwrap(),
            b"# Reviewed helper\n"
        );
        assert!(f.sync_with("").written.is_empty());
    }

    #[test]
    fn rulesync_step1e_crash_during_skill_review_helper() {
        let Some(root) = std::env::var_os("WENLAN_TEST_SKILL_REVIEW_ROOT").map(PathBuf::from)
        else {
            return;
        };
        let setup = Setup {
            home: root.join("home"),
            data: root.join("data"),
            binary: "unused".into(),
        };
        let token = std::env::var("WENLAN_TEST_SKILL_REVIEW_TOKEN").unwrap();
        rulesync_registry::review_only_tool_proposal(&setup, Some(&token), fixture_skill_renderer)
            .unwrap();
        panic!("the injected process exit was not reached");
    }

    #[test]
    fn rulesync_step1e_interrupted_skill_review_keeps_the_previous_source_frozen() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let claude = write_step1d_skill(&f, ".claude", "Original body.", "# Original helper\n");
        let cursor = write_step1d_skill(&f, ".cursor", "Original body.", "# Original helper\n");
        f.adopt_from_plan();
        fs::write(claude.join("helper.py"), "# Claude-only helper\n").unwrap();
        f.sync_with("");
        rulesync_registry::accept_only_tool_proposal(&f.setup, None, fixture_skill_renderer)
            .unwrap();
        assert!(f.sync_with("").blocked.is_empty());

        let edited = fs::read_to_string(cursor.join("SKILL.md"))
            .unwrap()
            .replace("Original body.", "Reviewed body.");
        fs::write(cursor.join("SKILL.md"), &edited).unwrap();
        fs::write(cursor.join("helper.py"), "# Reviewed helper\n").unwrap();
        f.sync_with("");
        let interrupt = |token: &str, point: &str| {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "rulesync_routes::tests::rulesync_step1e_crash_during_skill_review_helper",
                ])
                .env("WENLAN_TEST_SKILL_REVIEW_ROOT", f._temp.path())
                .env("WENLAN_TEST_SKILL_REVIEW_TOKEN", token)
                .env("WENLAN_TEST_FILE_APPLY_CRASH", point)
                .output()
                .unwrap();
            assert_eq!(child.status.code(), Some(76), "{child:?}");
            let root = FileRoot::open_home(&f.setup.home).unwrap();
            let _lock = f.setup.lock().unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            f.setup.recover(&root, &mut manifest).unwrap();
            assert!(manifest.pending.is_empty());
        };
        let preview = preview_step1e_skill(&f);
        interrupt(&preview.token, "staged:helper.py");
        assert_eq!(fs::read_to_string(claude.join("SKILL.md")).unwrap(), edited);
        assert_eq!(
            fs::read(claude.join("helper.py")).unwrap(),
            b"# Claude-only helper\n"
        );
        assert!(f.sync_with("").written.is_empty());
        assert_eq!(fs::read_to_string(claude.join("SKILL.md")).unwrap(), edited);

        let resumed = preview_step1e_skill(&f);
        assert_ne!(resumed.token, preview.token);
        assert_eq!(resumed.files.len(), 1);
        assert_eq!(resumed.files[0].path, ".claude/skills/example/helper.py");
        interrupt(&resumed.token, "staged:skills.json");
        assert_eq!(
            fs::read(claude.join("helper.py")).unwrap(),
            b"# Reviewed helper\n"
        );
        assert!(f.sync_with("").written.is_empty());
        assert_eq!(
            fs::read(claude.join("helper.py")).unwrap(),
            b"# Reviewed helper\n"
        );
        let finalize = preview_step1e_skill(&f);
        assert!(finalize.files.is_empty());
        accept_step1e_skill(&f, &finalize);
        assert!(f.sync_with("").written.is_empty());
    }

    #[test]
    fn rulesync_step1e_restore_leaves_unrecorded_entries_in_a_created_directory() {
        let f = Fixture::new();
        fs::remove_dir_all(f.setup.home.join(".codex")).unwrap();
        let claude = write_step1d_skill(&f, ".claude", "Original body.", "# Claude helper\n");
        let cursor = write_step1d_skill(&f, ".cursor", "Original body.", "# Cursor helper\n");
        f.adopt_from_plan();
        fs::create_dir(cursor.join("docs")).unwrap();
        fs::write(cursor.join("docs/guide.md"), "An approved guide\n").unwrap();
        let preview = share_step1e_skill(&f);
        assert!(preview.files.iter().any(|change| {
            change.path == ".claude/skills/example/docs"
                && change.before.is_none()
                && change.after.as_ref().is_some_and(|entry| entry.directory)
        }));
        let local = claude.join("docs/.DS_Store");
        fs::write(&local, "Unrecorded local data\n").unwrap();

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(
            fs::read_to_string(local).unwrap(),
            "Unrecorded local data\n"
        );
        assert!(!claude.join("docs/guide.md").exists());
        assert!(!cursor.join("docs").exists());
        assert_restored_unadopted_store(&f);
    }

    #[test]
    fn rulesync_step1f_refuses_the_v2_journal_without_mutating_tool_paths() {
        let f = Fixture::new();
        write_step1d_skill(&f, ".claude", "Original body.", "# Helper\n");
        f.adopt_from_plan();
        let before = step1e_tree(&f.setup.home);
        let path = f.setup.data.join("personal.json");
        let mut journal: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        journal["format"] = 2.into();
        let bytes = serde_json::to_vec(&journal).unwrap();
        fs::write(&path, &bytes).unwrap();

        for result in [
            f.setup
                .sync_for_caller(&crate::skill_grow::tfl(&[]), SyncCaller::Person),
            f.setup.restore(),
        ] {
            let message = format!("{:#}", result.unwrap_err());
            assert!(message.contains("wenlan rules restore"), "{message}");
            assert!(message.contains("adopt again"), "{message}");
        }
        assert_eq!(fs::read(path).unwrap(), bytes);
        assert_eq!(step1e_tree(&f.setup.home), before);
    }

    fn step1e_tree(home: &Path) -> BTreeMap<PathBuf, Snapshot> {
        fn visit(
            home: &Path,
            root: &FileRoot,
            path: &Path,
            tree: &mut BTreeMap<PathBuf, Snapshot>,
        ) {
            for entry in fs::read_dir(home.join(path)).unwrap() {
                let child = path.join(entry.unwrap().file_name());
                let snapshot = root.read(&child, true).unwrap();
                if snapshot.is_directory() {
                    visit(home, root, &child, tree);
                }
                tree.insert(child, snapshot);
            }
        }
        let mut tree = BTreeMap::new();
        visit(
            home,
            &FileRoot::open(home).unwrap(),
            Path::new(""),
            &mut tree,
        );
        tree
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_step1e_restores_a_seeded_sequence_of_skill_approvals() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        const SEEDS: u64 = 32;
        fn choose(state: &mut u64, len: usize) -> usize {
            *state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            ((*state >> 32) as usize) % len
        }

        for seed in 0..SEEDS {
            let result = std::panic::catch_unwind(|| {
                let f = Fixture::new();
                let home = &f.setup.home;
                fs::rename(home.join(CLAUDE), home.join(".agents/claude.md")).unwrap();
                symlink("../.agents/claude.md", home.join(CLAUDE)).unwrap();
                let tools = [".claude", ".codex", ".cursor"];
                let folders: Vec<_> = tools[..2 + (seed % 2) as usize]
                    .iter()
                    .enumerate()
                    .map(|(i, tool)| {
                        let folder = write_step1d_skill(
                            &f,
                            tool,
                            "Original body.",
                            &format!("# Original {tool}\n"),
                        );
                        fs::create_dir(folder.join("docs")).unwrap();
                        fs::set_permissions(
                            folder.join("docs"),
                            fs::Permissions::from_mode(if i == 1 { 0o775 } else { 0o755 }),
                        )
                        .unwrap();
                        fs::write(folder.join("docs/guide.md"), format!("Guide for {tool}\n"))
                            .unwrap();
                        fs::write(folder.join("extra.txt"), "One more original asset\n").unwrap();
                        fs::set_permissions(
                            folder.join("helper.py"),
                            fs::Permissions::from_mode(if i == 1 { 0o640 } else { 0o644 }),
                        )
                        .unwrap();
                        folder
                    })
                    .collect();
                let picked = &folders[(seed as usize) % folders.len()];
                let locked = picked.join("locked");
                let inner = locked.join("manual");
                fs::create_dir_all(&inner).unwrap();
                fs::write(inner.join("guide.md"), b"Read-only original guide\n").unwrap();
                fs::set_permissions(&inner, fs::Permissions::from_mode(0o551)).unwrap();
                fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();

                let before = step1e_tree(home);
                f.adopt_from_plan();
                allow_fixture_tool_folders(&f);
                for path in [&locked, &inner] {
                    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
                }
                fs::remove_dir_all(&locked).unwrap();
                fs::rename(picked.join("extra.txt"), picked.join("Extra.txt")).unwrap();
                share_step1e_skill(&f);

                let created = picked.with_file_name("created-after-adoption");
                fs::create_dir(&created).unwrap();
                fs::write(created.join("SKILL.md"),
                    "---\nname: created-after-adoption\ndescription: Fixture\nversion: 1\n---\n\nNew skill.\n",
                ).unwrap();
                fs::write(created.join("helper.py"), b"# New helper\n").unwrap();
                for rename in [false, true] {
                    if rename {
                        fs::rename(created.join("helper.py"), created.join("renamed.py")).unwrap();
                    }
                    f.sync_with("");
                    rulesync_registry::accept_only_tool_proposal(
                        &f.setup,
                        None,
                        fixture_skill_renderer,
                    )
                    .unwrap();
                }

                let mut state = seed;
                // Two shuffled rounds guarantee edits, additions, deletions,
                // renames and file-mode changes for every seed.
                for round in 0..2 {
                    let mut actions = vec![0, 1, 2, 3, 4];
                    for i in 0..5 {
                        let action = actions.swap_remove(choose(&mut state, actions.len()));
                        let folder = &folders[choose(&mut state, folders.len())];
                        let fresh = folder.join(format!("asset-{round}-{i}.txt"));
                        let pick_asset = || {
                            if folder.join("docs/guide.md").is_file() {
                                return folder.join("docs/guide.md");
                            }
                            let mut assets: Vec<_> = fs::read_dir(folder)
                                .unwrap()
                                .map(|entry| entry.unwrap().path())
                                .filter(|path| path.is_file() && !path.ends_with("SKILL.md"))
                                .collect();
                            assets.sort();
                            assets.remove(0)
                        };
                        match action {
                            0 => {
                                fs::write(folder.join("helper.py"), format!("# Edit {round}-{i}\n"))
                                    .unwrap()
                            }
                            1 => fs::write(fresh, format!("New asset {round}-{i}\n")).unwrap(),
                            2 => {
                                let asset = pick_asset();
                                if asset.ends_with("guide.md") {
                                    fs::remove_dir_all(folder.join("docs")).unwrap();
                                } else {
                                    fs::remove_file(asset).unwrap();
                                }
                            }
                            3 => fs::rename(pick_asset(), fresh).unwrap(),
                            4 => {
                                let docs = folder.join("docs");
                                let path = if docs.is_dir() && choose(&mut state, 2) == 0 {
                                    docs
                                } else {
                                    folder.join("SKILL.md")
                                };
                                let mode =
                                    fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
                                fs::set_permissions(
                                    &path,
                                    fs::Permissions::from_mode(mode ^ 0o020),
                                )
                                .unwrap();
                            }
                            _ => unreachable!(),
                        }
                        f.sync_with("");
                        let preview = preview_step1e_skill(&f);
                        let accepted = accept_step1e_skill(&f, &preview);
                        assert!(accepted.blocked.is_empty(), "{preview:?}\n{accepted:?}");
                    }
                }
                let created = created.strip_prefix(home).unwrap();
                let mut expected = before;
                expected.extend(
                    step1e_tree(home)
                        .into_iter()
                        .filter(|(path, _)| path.starts_with(created)),
                );
                let restored = f.setup.restore().unwrap();
                assert!(restored.blocked.is_empty(), "{restored:?}");
                let after = step1e_tree(home);
                for path in [&locked, &inner] {
                    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
                }
                assert_eq!(
                    after.keys().collect::<Vec<_>>(),
                    expected.keys().collect::<Vec<_>>()
                );
                assert_eq!(after, expected);
            });
            assert!(result.is_ok(), "restore property failed for seed {seed}");
        }
    }

    #[test]
    fn rulesync_shares_the_edited_occurrence_of_a_repeated_rule() {
        let f = Fixture::new();
        let cursor = ".cursor/rules/wenlan.mdc";
        fs::create_dir(f.setup.home.join(".cursor")).unwrap();
        f.write(cursor, &format!("{SHARED}One rule.\nKeep this local.\n"));
        f.adopt_from_plan();
        f.write(
            cursor,
            &format!("{CURSOR_RULE_HEADER}{SHARED}Edited overlay rule.\nKeep this local.\n"),
        );
        let pending = f.sync_with("");
        let [card] = pending.proposals.as_slice() else {
            panic!("expected one Cursor review card, got {pending:?}");
        };
        let result = f
            .setup
            .review_using(
                &PullbackDecision {
                    id: card.id.clone(),
                    action: PullbackAction::AllTools,
                    file: None,
                },
                |root, manifest| f.sync_review(root, manifest),
            )
            .unwrap();
        assert!(result.blocked.is_empty(), "{result:?}");
        for path in [cursor, CLAUDE, CODEX] {
            let text = f.text(path);
            assert_eq!(text.matches("One rule.").count(), 1, "{path}: {text}");
            assert_eq!(
                text.matches("Edited overlay rule.").count(),
                1,
                "{path}: {text}"
            );
            assert_eq!(text.contains("Keep this local."), path == cursor);
        }
    }

    #[test]
    fn rulesync_more_tools_share_an_edited_overlay_rule() {
        let f = Fixture::new();
        let original_claude = f.text(CLAUDE);
        let original_codex = f.text(CODEX);
        let edited = ".config/opencode/AGENTS.md";
        let uninstalled = ".config/muse";
        fs::create_dir_all(f.setup.home.join(edited).parent().unwrap()).unwrap();
        f.write(edited, "OpenCode only.\nKeep this local.\n");
        f.adopt_from_plan();
        forget_layer_tags(&f, edited);
        f.write(
            edited,
            &f.text(edited).replace("OpenCode only.", "Now shared."),
        );
        let pending = f.sync_with("");
        assert_eq!(pending.proposals.len(), 1, "{pending:?}");
        assert!(pending.proposals[0].reason.contains("Kept for this tool"));
        assert!(!f.text(CODEX).contains("Now shared."));

        let result = f
            .setup
            .review_using(
                &PullbackDecision {
                    id: pending.proposals[0].id.clone(),
                    action: PullbackAction::AllTools,
                    file: None,
                },
                |root, manifest| f.sync_review(root, manifest),
            )
            .unwrap();
        assert!(
            result.blocked.is_empty() && result.proposals.is_empty(),
            "{result:?}"
        );
        for path in [CLAUDE, CODEX, edited] {
            assert_eq!(f.text(path).matches("Now shared.").count(), 1, "{path}");
            assert!(!f.text(path).contains("OpenCode only."), "{path}");
            assert_eq!(f.text(path).contains("Keep this local."), path == edited);
        }
        assert!(!f.setup.home.join(uninstalled).exists());
        let current = f.text(edited);
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        // The file with a changed original stays; every other goes back.
        assert_eq!(f.text(edited), current);
        assert_eq!(f.text(CLAUDE), original_claude);
        assert_eq!(f.text(CODEX), original_codex);
        assert!(restored.message.contains("OpenCode only."), "{restored:?}");
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_more_tools_detach_a_link_without_writing_to_its_source() {
        let f = Fixture::new();
        let gemini = ".gemini/GEMINI.md";
        let antigravity = ".gemini/config/GEMINI.md";
        let original = "Local rule.\n";
        let link = "../GEMINI.md";
        let path = f.setup.home.join(antigravity);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        f.write(gemini, original);
        std::os::unix::fs::symlink(link, &path).unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let adopted = f
            .setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert!(!adopted.written.iter().any(|value| value == gemini));
        assert!(adopted.written.iter().any(|value| value == antigravity));
        assert_eq!(f.text(gemini), original);
        assert!(f.text(antigravity).contains(original));
        assert!(f.text(antigravity).contains("# Shared"));
        assert!(f.text(antigravity).contains("One rule."));
        assert!(!fs::symlink_metadata(&path).unwrap().is_symlink());
        assert!(f.setup.restore().unwrap().blocked.is_empty());
        assert_eq!(f.text(gemini), original);
        assert_eq!(fs::read_link(path).unwrap(), Path::new(link));
    }

    #[test]
    fn rulesync_readoption_leaves_an_imported_source_at_a_native_rule_path_alone() {
        let f = Fixture::new();
        let source = ".gemini/GEMINI.md";
        let path = f.setup.home.join(source);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        f.write(source, SHARED);
        f.write(CLAUDE, "@~/.gemini/GEMINI.md\nClaude only.\n");
        f.adopt_from_plan();
        assert_eq!(f.text(source), SHARED);
        assert!(f.setup.restore().unwrap().blocked.is_empty());

        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let adopted = f
            .setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert!(adopted.blocked.is_empty(), "{adopted:?}");
        assert!(path.is_dir());
        assert_eq!(f.text(CLAUDE), format!("{SHARED}Claude only.\n"));
    }

    #[test]
    fn run9_settings_backup_survives_later_adoption() {
        let f = Fixture::new();
        let config = Path::new(".claude.json");
        let original = r#"{"sessionToken":"fixture-only"}"#;
        f.write(config.to_str().unwrap(), original);
        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let seen = root.read(config, false).unwrap();
        let desired = with_bytes(
            &seen,
            br#"{"sessionToken":"fixture-only","mcpServers":{"new":{"command":"new"}}}"#.to_vec(),
        );
        {
            let _lock = f.setup.lock().unwrap();
            let applied = f
                .setup
                .apply_settings(
                    &root,
                    Some("first-source".into()),
                    vec![(config.into(), seen, desired.clone())],
                )
                .unwrap();
            assert_eq!(applied.written, [".claude.json"]);
            assert!(applied.blocked.is_empty(), "{applied:?}");
        }

        let home = f.setup.home.canonicalize().unwrap();
        f.setup.check_adoption_home(&home).unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        assert_eq!(root.read(config, false).unwrap(), desired);

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(f.text(config.to_str().unwrap()), original);
    }

    #[cfg(unix)]
    #[test]
    fn run9_displaced_file_remains_reachable_after_editor_saves_through_open_handle() {
        use std::io::{Seek as _, Write as _};

        let f = Fixture::new();
        let path = f.setup.home.join(CLAUDE);
        let before = f.text(CLAUDE);
        let mut editor = fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.adopt_from_plan();
        assert_ne!(f.text(CLAUDE), before);
        editor.rewind().unwrap();
        editor.set_len(0).unwrap();
        editor
            .write_all(b"late save to the original inode\n")
            .unwrap();
        editor.sync_all().unwrap();
        drop(editor);

        fn contains_edit(dir: &Path) -> bool {
            fs::read_dir(dir).unwrap().flatten().any(|entry| {
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    contains_edit(&entry.path())
                } else {
                    kind.is_file()
                        && fs::read(entry.path()).unwrap() == b"late save to the original inode\n"
                }
            })
        }
        assert!(
            contains_edit(&f.setup.data),
            "the editor's successful write has no recovery file"
        );
        assert_ne!(
            fs::read(path).unwrap(),
            b"late save to the original inode\n"
        );
    }

    #[test]
    fn rulesync_ai_caller_cannot_confirm_a_shared_edit() {
        let mut headers = HeaderMap::new();
        headers.insert(
            wenlan_types::requests::CALLER_HEADER,
            wenlan_types::requests::PERSON_CALLER_VALUE.parse().unwrap(),
        );
        headers.insert(
            wenlan_types::SESSION_HEADER,
            "test-session".parse().unwrap(),
        );
        assert!(matches!(
            require_local_person_at(&headers, crate::security::BindScope::Loopback),
            Err(ServerError::ValidationError(..))
        ));
        headers.remove(wenlan_types::SESSION_HEADER);
        headers.insert("x-agent-name", "agent".parse().unwrap());
        assert!(matches!(
            require_local_person_at(&headers, crate::security::BindScope::Loopback),
            Err(ServerError::ValidationError(..))
        ));
    }

    fn sync_home_for_migration(f: &Fixture) -> RulesSyncReport {
        sync_home_for_migration_as(f, SyncCaller::Person)
    }

    fn sync_home_for_migration_as(f: &Fixture, caller: SyncCaller) -> RulesSyncReport {
        let _lock = f.setup.lock().unwrap();
        let root = f.setup.home_files().unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let mut result = report("Checked the local tool setup");
        f.setup
            .sync_member_files(
                &root,
                &mut manifest,
                (&crate::skill_grow::tfl(&[]), caller),
                (&f.setup.data.join("settings.toml"), &[]),
                (&fixture_rule_renderer, &fixture_skill_renderer),
                &mut result,
            )
            .unwrap();
        result
    }

    #[test]
    fn rulesync_home_files_never_receive_team_rules() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let result = sync_home_for_migration(&f);
        assert!(result.blocked.is_empty(), "{result:?}");
        for path in [CLAUDE, CODEX] {
            let content = f.text(path);
            assert!(!content.contains("WENLAN SHARED RULES"), "{path}");
            let personal = if path == CLAUDE {
                "Claude only.\n"
            } else {
                "Codex only.\n"
            };
            assert!(content.contains(personal), "{content}");
        }
    }

    #[test]
    fn rulesync_home_sync_with_real_team_layers_never_writes_a_team_block() {
        use crate::rulesync_layers::tests::hosted_fixture;
        let f = Fixture::new();
        f.adopt_from_plan();
        let (settings, _, _) = hosted_fixture(&f.setup.data);
        let layers = rulesync_team::load_layers(&settings).unwrap();
        assert!(!layers.is_empty());
        let _lock = f.setup.lock().unwrap();
        let root = f.setup.home_files().unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let mut result = report("home sync");
        f.setup
            .sync_member_files(
                &root,
                &mut manifest,
                (&crate::skill_grow::tfl(&[]), SyncCaller::Person),
                (&settings, &layers),
                (&fixture_rule_renderer, &fixture_skill_renderer),
                &mut result,
            )
            .unwrap();
        assert!(result.blocked.is_empty(), "{result:?}");
        for path in [CLAUDE, CODEX] {
            let content = f.text(path);
            assert!(
                !content.contains("WENLAN SHARED RULES"),
                "{path}: {content}"
            );
            assert!(!content.contains(&layers[0].markdown), "{path}: {content}");
        }
    }

    /// The pinned renderer gives each tool the same files in one run for all
    /// tools as in a run of its own.
    #[test]
    #[ignore = "requires WENLAN_TEST_RULESYNC_BINARY pointing to the pinned renderer"]
    fn one_run_for_all_tools_equals_a_run_per_tool_with_the_pinned_renderer() {
        let binary = PathBuf::from(std::env::var_os("WENLAN_TEST_RULESYNC_BINARY").unwrap());
        let home = tempfile::tempdir().unwrap();
        let setup = Setup {
            home: home.path().join("home"),
            data: home.path().join("data"),
            binary,
        };
        let session = RenderSession::new(&setup.binary);
        let text = "---\nname: demo\ndescription: \"A: b\"\nclaudecode:\n  model: opus\ncursor:\n  metadata:\n    a: b\n---\n\n# Demo\n\n- one\n";
        let files: SkillFiles = [
            (PathBuf::from("SKILL.md"), text.as_bytes().to_vec()),
            (PathBuf::from("scripts/run.sh"), b"echo 1\n".to_vec()),
        ]
        .into();
        let skills: SkillPackages = [("demo".to_owned(), files)].into();
        let renderers = crate::rulesync_registry::all_renderers();
        let together = setup
            .render_skills_for(&session, &renderers, &skills)
            .unwrap();
        let mut apart = SkillFiles::new();
        for renderer in renderers {
            let own = setup.render_skills(&session, renderer, &skills).unwrap();
            assert!(!own.is_empty(), "{renderer}");
            for path in own.keys() {
                assert!(!apart.contains_key(path), "{renderer} shares {path:?}");
            }
            apart.extend(own);
        }
        assert_eq!(together, apart);
    }

    /// The same check through the pinned renderer and the production render
    /// path (`render_member_rule`), so a renderer that carried team text
    /// into the global Claude and Codex files would be seen here. The files
    /// start with a team block an older release wrote, so the real sync must
    /// also take it out.
    #[test]
    #[ignore = "requires WENLAN_TEST_RULESYNC_BINARY pointing to the pinned renderer"]
    fn rulesync_home_sync_with_team_layers_and_the_pinned_renderer_writes_no_team_block() {
        use crate::rulesync_layers::tests::{hosted_fixture, render_fixture_section};
        assert_eq!(std::env::var("WENLAN_NO_AUTOSTART").as_deref(), Ok("1"));
        let binary = PathBuf::from(std::env::var_os("WENLAN_TEST_RULESYNC_BINARY").unwrap());
        let f = Fixture::new();
        let session = RenderSession::new(&binary);
        let render_rule =
            |target: &str, source: &str| f.setup.render_member_rule(&session, target, source);
        let render_skills = |renderer: &str, skills: &SkillPackages| {
            f.setup.render_skills(&session, renderer, skills)
        };
        let plan = f
            .setup
            .preview_adoption_using(render_rule, render_skills)
            .unwrap();
        f.setup
            .adopt_using(&plan.token, render_rule, render_skills)
            .unwrap();
        let (settings, _, _) = hosted_fixture(&f.setup.data);
        let layers = rulesync_team::load_layers(&settings).unwrap();
        assert!(!layers.is_empty());
        let legacy = render_fixture_section(&layers[0]);
        f.sync_with(&legacy);
        for path in [CLAUDE, CODEX] {
            assert!(f.text(path).contains(&legacy), "{path}: {}", f.text(path));
        }
        let _lock = f.setup.lock().unwrap();
        let root = f.setup.home_files().unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let mut result = report("home sync");
        f.setup
            .sync_member_files(
                &root,
                &mut manifest,
                (&crate::skill_grow::tfl(&[]), SyncCaller::Person),
                (&settings, &layers),
                (&render_rule, &render_skills),
                &mut result,
            )
            .unwrap();
        assert!(result.blocked.is_empty(), "{result:?}");
        for (path, own) in [(CLAUDE, "Claude only.\n"), (CODEX, "Codex only.\n")] {
            let content = f.text(path);
            println!("----- {path} -----\n{content}----- end {path} -----");
            assert!(content.contains(own), "{path}: {content}");
            assert!(
                !content.contains("WENLAN SHARED RULES"),
                "{path}: {content}"
            );
            assert!(!content.contains("Team rules"), "{path}: {content}");
            for layer in &layers {
                assert!(
                    !content.contains(layer.markdown.trim()),
                    "{path}: {content}"
                );
            }
        }
        assert!(f.text(CODEX).contains("One rule."), "{}", f.text(CODEX));
    }

    #[test]
    fn rulesync_home_global_crlf_survives_team_block_cleanup() {
        use crate::rulesync_layers::tests::{hosted_fixture, render_fixture_section};
        let f = Fixture::new();
        f.adopt_from_plan();
        let (settings, _, _) = hosted_fixture(&f.setup.data);
        let layer = rulesync_team::load_layers(&settings).unwrap().remove(0);
        let block = render_fixture_section(&layer);
        let block_crlf = block.replace('\n', "\r\n");
        f.sync_with(&block);
        let mut expected = BTreeMap::new();
        for path in [CLAUDE, CODEX] {
            let current = f.text(path);
            let with_own = current.replace('\n', "\r\n").replace(&block, &block_crlf);
            expected.insert(path, with_own.replace(&block_crlf, ""));
            f.write(path, &with_own);
        }
        let first = sync_home_for_migration(&f);
        assert!(first.blocked.is_empty(), "{first:?}");
        for path in [CLAUDE, CODEX] {
            assert_eq!(f.text(path), expected[path]);
        }
        let second = sync_home_for_migration(&f);
        assert!(second.blocked.is_empty(), "{second:?}");
        for path in [CLAUDE, CODEX] {
            assert_eq!(f.text(path), expected[path]);
        }
    }

    #[test]
    fn rulesync_home_edited_legacy_block_is_left_without_shared_edit_notice() {
        use crate::rulesync_layers::tests::{hosted_fixture, render_fixture_section};
        let f = Fixture::new();
        f.adopt_from_plan();
        let (settings, _, _) = hosted_fixture(&f.setup.data);
        let layer = rulesync_team::load_layers(&settings).unwrap().remove(0);
        let block = render_fixture_section(&layer);
        f.sync_with(&block);
        let edited = f
            .text(CODEX)
            .replace(&layer.markdown, "My edited advice.\n");
        f.write(CODEX, &edited);
        let result = sync_home_for_migration(&f);
        assert_eq!(f.text(CODEX), edited);
        let notice = result
            .blocked
            .iter()
            .find(|line| line.contains(CODEX))
            .unwrap();
        assert!(
            notice.contains("edited") && notice.contains("left in place"),
            "{notice}"
        );
        assert!(
            !notice.contains("proposal") && !notice.contains("shared-edits"),
            "{notice}"
        );
    }

    #[test]
    fn rulesync_home_team_blocks_are_removed_once_and_recorded() {
        let f = Fixture::new();
        for path in [CLAUDE, CODEX] {
            let personal = f.text(path);
            f.write(path, &format!("Own above.\n{personal}Own below.\n"));
        }
        f.adopt_from_plan();
        let block = format!("<!-- WENLAN SHARED RULES {} {} -->\n## Team rules\n\nLast synced date.\n\nTeam advice.\n<!-- END WENLAN SHARED RULES -->\n", "a".repeat(64), "b".repeat(64));
        f.sync_with(&block);
        let mut expected = BTreeMap::new();
        for path in [CLAUDE, CODEX] {
            let current = f.text(path);
            expected.insert(path, current.replace(&block, ""));
        }
        let first = sync_home_for_migration(&f);
        assert!(first.blocked.is_empty(), "{first:?}");
        for path in [CLAUDE, CODEX] {
            assert_eq!(f.text(path), expected[path]);
        }
        let manifest = f.setup.load().unwrap().unwrap();
        let count = manifest.personal_rule_history.len();
        assert!(personal_rules::has_team_rules_moved_history(&f.setup, &manifest).unwrap());
        let note = f.setup.status().unwrap();
        assert_eq!(
            note.notes
                .iter()
                .filter(|n| n.as_str() == TEAM_RULES_MOVED_NOTICE)
                .count(),
            1
        );
        assert!(!f
            .setup
            .status()
            .unwrap()
            .notes
            .contains(&TEAM_RULES_MOVED_NOTICE.into()));
        sync_home_for_migration(&f);
        assert_eq!(
            f.setup.load().unwrap().unwrap().personal_rule_history.len(),
            count
        );
    }

    #[test]
    fn rulesync_background_home_cleanup_records_team_rules_migration() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let block = format!("<!-- WENLAN SHARED RULES {} {} -->\n## Team rules\n\nLast synced date.\n\nTeam advice.\n<!-- END WENLAN SHARED RULES -->\n", "a".repeat(64), "b".repeat(64));
        f.sync_with(&block);
        sync_home_for_migration_as(&f, SyncCaller::Background);
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(personal_rules::has_team_rules_moved_history(&f.setup, &manifest).unwrap());
        assert!(!f.text(CODEX).contains("WENLAN SHARED RULES"));
    }

    #[test]
    fn rulesync_home_migration_waits_until_a_legacy_block_is_removed() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let block = format!("<!-- WENLAN SHARED RULES {} {} -->\n## Team rules\n\nLast synced date.\n\nTeam advice.\n<!-- END WENLAN SHARED RULES -->\n", "a".repeat(64), "b".repeat(64));
        f.sync_with(&block);
        f.write(CLAUDE, &f.text(CLAUDE).replace(&block, ""));
        f.write(
            CODEX,
            &f.text(CODEX).replace("Team advice.", "My pending edit."),
        );
        sync_home_for_migration_as(&f, SyncCaller::Background);
        assert!(f.text(CODEX).contains("WENLAN SHARED RULES"));
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(!personal_rules::has_team_rules_moved_history(&f.setup, &manifest).unwrap());
    }

    #[test]
    fn rulesync_home_cleanup_leaves_a_hand_broken_block_and_says_so() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let block = format!("<!-- WENLAN SHARED RULES {} {} -->\n## Team rules\n\nLast synced date.\n\nTeam advice.\n<!-- END WENLAN SHARED RULES -->\n", "a".repeat(64), "b".repeat(64));
        f.sync_with(&block);
        let broken = f
            .text(CODEX)
            .replace("<!-- END WENLAN SHARED RULES -->", "<!-- broken end -->");
        f.write(CODEX, &broken);
        let result = sync_home_for_migration(&f);
        assert_eq!(f.text(CODEX), broken);
        assert_eq!(
            result
                .blocked
                .iter()
                .filter(|line| line.contains("Team rule markers were changed"))
                .count(),
            1
        );
    }

    fn seed_sent_team_edit(
        f: &Fixture,
        settings: &Path,
        file: &str,
        markdown: &str,
        expected_page: Option<&str>,
    ) -> (String, String, PathBuf) {
        use crate::rulesync_layers::tests::render_fixture_section;
        let layer = rulesync_team::load_layers(settings)
            .unwrap()
            .into_iter()
            .chain(rulesync_team::load_project_layers(settings).unwrap())
            .find(|layer| {
                (layer.project.is_none() || expected_page.is_some())
                    && expected_page.is_none_or(|page| {
                        rulesync_team::queued_proposal_path(
                            settings,
                            &layer.id,
                            &layer.revision,
                            &"0".repeat(64),
                        )
                        .unwrap()
                        .parent()
                        .and_then(Path::file_name)
                        .and_then(|name| name.to_str())
                            == Some(page)
                    })
            })
            .expect("the hosted Space's approved team layer");
        f.write(
            file,
            &render_fixture_section(&layer).replace(&layer.markdown, markdown),
        );
        let id = wenlan_core::rulesync_personal::fingerprint(&(
            &layer.id,
            &layer.revision,
            markdown,
            file,
        ))
        .unwrap();
        let waiting = rulesync_shared_answers::Waiting {
            layer_id: layer.id,
            layer_name: layer.name,
            revision: layer.revision,
            markdown: markdown.into(),
            shown: None,
            files: vec![file.into()],
            first_seen: String::new(),
        };
        let mut answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        answers.waiting.insert(id.clone(), waiting);
        rulesync_shared_answers::save(&f.setup.data, &answers).unwrap();
        let response = decide_shared_edit_at(
            &f.setup,
            settings,
            wenlan_types::rulesync::SharedEditDecisionRequest {
                id: id.clone(),
                send: true,
            },
        )
        .unwrap();
        let wenlan_types::rulesync::SharedEditDecision::Send { proposal } = response else {
            panic!("confirmed shared edit was not sent")
        };
        let path = rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .sent_edits[&id]
            .proposal_path
            .clone();
        (id, proposal, path)
    }

    #[test]
    fn rulesync_refusal_retires_changed_or_removed_edits_without_reopening_them() {
        use crate::rulesync_layers::tests::hosted_fixture;
        let f = Fixture::new();
        f.adopt_from_plan();
        let (settings, _, _) = hosted_fixture(&f.setup.data);
        let (changed, first, first_path) =
            seed_sent_team_edit(&f, &settings, CODEX, "Use the changed checklist.\n", None);
        let (removed, second, second_path) =
            seed_sent_team_edit(&f, &settings, CLAUDE, "Use the removed checklist.\n", None);
        f.write(
            CODEX,
            &f.text(CODEX).replace("changed checklist", "new checklist"),
        );
        std::fs::remove_file(f.setup.home.join(CLAUDE)).unwrap();
        reopen_edits_after_old_host_refusal_at(&f.setup, &settings, &[first, second]).unwrap();
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        assert!(!first_path.exists() && !second_path.exists());
        assert!(!answers.sent_edits.contains_key(&changed));
        assert!(!answers.sent_edits.contains_key(&removed));
        assert!(answers.waiting.is_empty());
    }

    #[test]
    fn rulesync_refusal_reopens_only_the_refused_proposal_in_a_space() {
        use crate::rulesync_layers::tests::hosted_fixture;
        let f = Fixture::new();
        f.adopt_from_plan();
        let (settings, _, _) = hosted_fixture(&f.setup.data);
        let (refused, first, first_path) =
            seed_sent_team_edit(&f, &settings, CODEX, "Use the first checklist.\n", None);
        let (sent, _, second_path) =
            seed_sent_team_edit(&f, &settings, CLAUDE, "Use the second checklist.\n", None);
        let mut manifest = f.setup.load().unwrap().unwrap();
        let receipt: rulesync_layers::ProposalReceipt =
            serde_json::from_value(serde_json::json!({"edit": "first", "proposal": first.clone()}))
                .unwrap();
        manifest.shared_rule_proposals.insert(
            PathBuf::from(CODEX),
            BTreeMap::from([("first".into(), receipt)]),
        );
        f.setup.save(&manifest).unwrap();
        reopen_edits_after_old_host_refusal_at(&f.setup, &settings, &[first]).unwrap();
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        assert!(answers.waiting.contains_key(&refused));
        assert!(!answers.sent_edits.contains_key(&refused));
        assert!(answers.sent_edits.contains_key(&sent));
        assert!(!first_path.exists() && second_path.exists());
        assert!(f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .shared_rule_proposals
            .is_empty());
    }

    #[tokio::test]
    async fn rulesync_literal_0228_upload_refusal_requires_new_confirmation() {
        use crate::rulesync_layers::tests::{hosted_fixture, APPROVED, PROJECT, REMOTE};
        use axum::{
            body::Body,
            http::{Request, Response, StatusCode},
            routing::any,
            Router,
        };
        use wenlan_core::{
            db::{MemoryDB, MemoryEmbeddingRecovery},
            events::NoopEmitter,
            shared_space::{self, HostLink, Scope, SyncTarget},
        };
        use wenlan_types::team::TeamAccess;

        let f = Fixture::new();
        f.adopt_from_plan();
        let (settings, owner, _) = hosted_fixture(&f.setup.data);
        let db_root = tempfile::tempdir().unwrap();
        let db = MemoryDB::new_with_embedding_recovery(
            &db_root.path().join("db"),
            std::sync::Arc::new(NoopEmitter),
            MemoryEmbeddingRecovery::Deferred,
        )
        .await
        .unwrap();
        db.create_space(PROJECT, None, false).await.unwrap();
        let scope = Scope::Space(PROJECT.into());
        let share = shared_space::share_settings_at(&settings, &scope)
            .unwrap()
            .unwrap();
        let folder = PathBuf::from(&share.folder);
        shared_space::update_share(&settings, &scope, |share| {
            share.member_id.clone_from(&owner.id);
        })
        .unwrap();
        let pages = db.shared_folder_pages(PROJECT).await.unwrap();
        let list = rulesync_team::hosted_file_list(
            &settings.with_file_name(wenlan_core::team::TEAM_FILE),
            &settings,
            PROJECT,
            &folder,
            TeamAccess::Read,
            &pages,
            &owner.id,
        )
        .unwrap();
        let page_id = &list
            .rules
            .as_ref()
            .expect("host advertises team rules")
            .page_id;
        let repo = f.setup.data.join("repo");
        fs::create_dir(&repo).unwrap();
        assert!(std::process::Command::new("git")
            .args(["-C", repo.to_str().unwrap(), "init", "--quiet"])
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args([
                "-C",
                repo.to_str().unwrap(),
                "remote",
                "add",
                "origin",
                REMOTE
            ])
            .status()
            .unwrap()
            .success());
        let key = wenlan_core::rulesync_personal::fingerprint(&repo).unwrap();
        let checkout_dir = f.setup.data.join("checkouts");
        fs::create_dir(&checkout_dir).unwrap();
        let state_path = checkout_dir.join(format!("{key}.json"));
        fs::write(
            &state_path,
            serde_json::to_vec(&serde_json::json!({"format": 1, "checkout": {
                "repo": repo, "files": {}, "skills": {}, "pending": null, "unresolved": []
            }}))
            .unwrap(),
        )
        .unwrap();
        let checkout_sync = || {
            let state: serde_json::Value =
                serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
            let mut claude = state["checkout"]["local_claude"]
                .as_str()
                .map(str::to_owned);
            let mut codex = state["checkout"]["local_codex"].as_str().map(str::to_owned);
            let mut codex_dir_created = state["checkout"]["local_codex_dir_created"]
                .as_bool()
                .unwrap_or(false);
            let mut receipts: BTreeMap<_, _> = if state["checkout"]["shared_rule_proposals"]
                .is_object()
            {
                serde_json::from_value(state["checkout"]["shared_rule_proposals"].clone()).unwrap()
            } else {
                BTreeMap::new()
            };
            let project = rulesync_team::load_project_layers(&settings).unwrap();
            assert_eq!(
                project[0].project.as_ref().unwrap().repo_id.as_deref(),
                rulesync_team::repo_identity(REMOTE).as_deref()
            );
            let authorized = project
                .iter()
                .map(|layer| (rulesync_layers::key(layer).unwrap(), layer))
                .collect();
            let mut result = report("Checked the local tool setup");
            crate::rulesync_checkout_local::sync(
                &f.setup,
                &f.setup.home.join(".codex"),
                &settings,
                &repo,
                &project,
                &authorized,
                &mut claude,
                &mut codex,
                &mut codex_dir_created,
                &mut receipts,
                &mut result,
                true,
                &key,
            )
            .unwrap();
            fs::write(
                &state_path,
                serde_json::to_vec(&serde_json::json!({"format": 1, "checkout": {
                    "repo": repo, "local_claude": claude, "local_codex": codex,
                    "local_codex_dir_created": codex_dir_created,
                    "files": {}, "skills": {}, "pending": null, "unresolved": [],
                    "shared_rule_proposals": receipts
                }}))
                .unwrap(),
            )
            .unwrap();
            result
        };
        assert!(checkout_sync()
            .blocked
            .iter()
            .all(|line| !line.contains("CLAUDE.local.md")));
        let checkout_file = repo.join("CLAUDE.local.md");
        // The project section, whose page is the host's master page. The
        // team-wide rules are in the person's own tool files, not here
        // (UX-RULE-SHARE-3).
        let team_layer = rulesync_team::load_project_layers(&settings)
            .unwrap()
            .into_iter()
            .find(|layer| layer.project.is_some())
            .unwrap();
        let team_section = crate::rulesync_layers::tests::render_fixture_section(&team_layer);
        let before = fs::read_to_string(&checkout_file).unwrap();
        assert_eq!(before.matches(&team_section).count(), 1, "{before}");
        fs::write(
            &checkout_file,
            before.replace(
                &team_section,
                &team_section.replace(APPROVED, "Use the refused checklist.\n"),
            ),
        )
        .unwrap();
        assert!(checkout_sync()
            .blocked_codes
            .iter()
            .any(|item| item.code == Code::SharedRuleNeedsConfirm));
        let refused_edit = rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .waiting
            .iter()
            .find(|(_, waiting)| waiting.layer_id == team_layer.id)
            .map(|(id, _)| id.clone())
            .expect("an edit waits for the team layer");
        decide_shared_edit_at(
            &f.setup,
            &settings,
            wenlan_types::rulesync::SharedEditDecisionRequest {
                id: refused_edit.clone(),
                send: true,
            },
        )
        .unwrap();
        checkout_sync();
        let checkout_state: serde_json::Value =
            serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
        assert!(checkout_state["checkout"]["shared_rule_proposals"]
            .as_object()
            .is_some_and(|items| !items.is_empty()));
        let sent = rulesync_shared_answers::read(&f.setup.data).unwrap();
        let refused = sent.sent_edits[&refused_edit].proposal.clone();
        let refused_path = sent.sent_edits[&refused_edit].proposal_path.clone();
        let (other_edit, _, other_path) = seed_sent_team_edit(
            &f,
            &settings,
            CLAUDE,
            "Use the accepted checklist.\n",
            Some(page_id),
        );
        assert_eq!(
            refused_path
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap(),
            page_id.as_str(),
            "the proposal must target the host's advertised master page"
        );
        assert!(refused_path.starts_with(&folder));
        assert!(other_path.starts_with(&folder));
        assert_eq!(
            refused_path
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .file_name()
                .unwrap(),
            owner.id.as_str(),
            "the sync must use the member that queued the proposals"
        );
        let files: std::collections::BTreeMap<String, Vec<u8>> = list
            .files
            .iter()
            .map(|path| (path.clone(), std::fs::read(folder.join(path)).unwrap()))
            .collect();
        let files = std::sync::Arc::new(files);
        let listed = serde_json::to_vec(&list).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let refused_for_host = refused.clone();
        let app = Router::new().fallback(any(move |request: Request<Body>| {
            let files = files.clone();
            let listed = listed.clone();
            let refused = refused_for_host.clone();
            async move {
                let path = request.uri().path();
                let (status, body) = if path.ends_with("/files") {
                    (StatusCode::OK, listed)
                } else if path.ends_with("/file") {
                    let url =
                        reqwest::Url::parse(&format!("http://fake{}", request.uri())).unwrap();
                    let requested = url
                        .query_pairs()
                        .find(|(key, _)| key == "path")
                        .map(|(_, value)| value.into_owned())
                        .unwrap();
                    (StatusCode::OK, files.get(&requested).unwrap().clone())
                } else if path.contains("/versions/") && path.contains(&refused) {
                    (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        b"The Rules operation could not be completed.".to_vec(),
                    )
                } else if path.contains("/versions/") {
                    (StatusCode::OK, Vec::new())
                } else {
                    (StatusCode::NOT_FOUND, Vec::new())
                };
                Response::builder()
                    .status(status)
                    .body(Body::from(body))
                    .unwrap()
            }
        }));
        let host_task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let counts = shared_space::sync_space(
            &db,
            SyncTarget {
                scope: &scope,
                folder: &folder,
                member_name: "Owner",
                settings_path: &settings,
                knowledge_path: None,
                member_id: Some(&owner.id),
                host: Some(HostLink {
                    key: "fake-key".into(),
                    url,
                    space: PROJECT.into(),
                    space_id: None,
                }),
                rules_edit_proposals: &[
                    refused.clone(),
                    other_path
                        .file_stem()
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_string(),
                ],
            },
        )
        .await;
        let ids = match &counts {
            Err(wenlan_core::WenlanError::TeamRulesProposalRefused { proposal_ids }) => {
                proposal_ids
            }
            other => panic!("expected the literal 0.22.8 refusal, got {other:?}"),
        };
        assert_eq!(ids, std::slice::from_ref(&refused));
        crate::spaces_routes::finish_host_rule_sync(
            &counts,
            true,
            |ids| {
                reopen_edits_after_old_host_refusal_at(&f.setup, &settings, ids)
                    .map_err(|error| ServerError::Internal(error.to_string()))
            },
            || async {},
        )
        .await
        .unwrap();
        host_task.abort();
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        assert!(answers.waiting.contains_key(&refused_edit));
        assert!(!answers.sent_edits.contains_key(&refused_edit));
        assert!(answers.sent_edits.contains_key(&other_edit));
        assert!(!refused_path.exists() && other_path.exists());
        let new_decision = decide_shared_edit_at(
            &f.setup,
            &settings,
            wenlan_types::rulesync::SharedEditDecisionRequest {
                id: refused_edit,
                send: true,
            },
        )
        .unwrap();
        let wenlan_types::rulesync::SharedEditDecision::Send {
            proposal: new_proposal,
        } = new_decision
        else {
            panic!("reconfirmation did not queue a proposal")
        };
        rulesync_team::decide_local_space_proposal(&settings, PROJECT, &new_proposal, true)
            .unwrap();
        let delivered = checkout_sync();
        assert!(
            !delivered
                .blocked
                .iter()
                .any(|line| line.contains("CLAUDE.local.md")),
            "{delivered:?}"
        );
        let current = rulesync_team::load_project_layers(&settings)
            .unwrap()
            .remove(0);
        let content = fs::read_to_string(checkout_file).unwrap();
        assert!(content.contains(&current.revision));
        assert!(content.contains("Use the refused checklist."));
        assert!(rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .waiting
            .is_empty());
    }

    #[test]
    fn rulesync_refresh_reconciles_team_decisions_and_revoked_layers() {
        use crate::rulesync_layers::tests::hosted_fixture;
        let f = Fixture::new();
        f.adopt_from_plan();
        let (settings, _, _) = hosted_fixture(&f.setup.data);
        let (absent, _, absent_path) =
            seed_sent_team_edit(&f, &settings, CODEX, "Use the absent checklist.\n", None);
        std::fs::remove_file(f.setup.home.join(CODEX)).unwrap();
        let answers =
            rulesync_layers::refresh_answers(&settings, &f.setup.data, &f.setup.home).unwrap();
        assert!(answers.sent_edits.contains_key(&absent));
        assert!(absent_path.exists());

        let (decided, decision, _) =
            seed_sent_team_edit(&f, &settings, CODEX, "Use the accepted checklist.\n", None);
        rulesync_team::decide_local_proposal(&settings, &decision, true).unwrap();
        let answers =
            rulesync_layers::refresh_answers(&settings, &f.setup.data, &f.setup.home).unwrap();
        assert!(!answers.sent_edits.contains_key(&decided));

        let (revoked, _, revoked_path) =
            seed_sent_team_edit(&f, &settings, CLAUDE, "Use the revoked checklist.\n", None);
        wenlan_core::shared_space::leave_at(
            &settings,
            &wenlan_core::shared_space::Scope::Space(rulesync_team::SPACE.into()),
        )
        .unwrap();
        let answers =
            rulesync_layers::refresh_answers(&settings, &f.setup.data, &f.setup.home).unwrap();
        assert!(!answers.sent_edits.contains_key(&revoked));
        assert!(!revoked_path.exists());
    }

    #[test]
    fn rulesync_background_refresh_keeps_confirmed_proposals_after_edits_or_missing_files() {
        use crate::rulesync_layers::tests::hosted_fixture;
        let f = Fixture::new();
        f.adopt_from_plan();
        let (settings, _, _) = hosted_fixture(&f.setup.data);
        let (edited, _, edited_path) =
            seed_sent_team_edit(&f, &settings, CODEX, "Use the first checklist.\n", None);
        let (missing, _, missing_path) =
            seed_sent_team_edit(&f, &settings, CLAUDE, "Use the missing checklist.\n", None);
        f.write(
            CODEX,
            &f.text(CODEX).replace("first checklist", "second checklist"),
        );
        std::fs::remove_file(f.setup.home.join(CLAUDE)).unwrap();
        let answers =
            rulesync_layers::refresh_answers(&settings, &f.setup.data, &f.setup.home).unwrap();
        assert!(answers.sent_edits.contains_key(&edited));
        assert!(answers.sent_edits.contains_key(&missing));
        assert!(edited_path.exists() && missing_path.exists());
    }

    #[test]
    fn rulesync_revokes_only_the_inaccessible_section_before_personal_review() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let retained = TeamRuleLayer {
            id: "space-still-accessible".into(),
            name: "Retained".into(),
            markdown: "Use the retained checklist.".into(),
            revision: "b".repeat(64),
            synced_at: String::new(),
            approved_at: None,
            locked: Vec::new(),
            project: None,
            skills: Vec::new(),
            proposal_decisions: BTreeMap::new(),
        };
        let section = |key: &str, wording: &str| {
            format!(
                "<!-- WENLAN SHARED RULES {key} {} -->\n## Shared rules\n\nLast synced date.\n\n{wording}\n<!-- END WENLAN SHARED RULES -->\n",
                "b".repeat(64)
            )
        };
        let keep = section(
            &rulesync_layers::key(&retained).unwrap(),
            &retained.markdown,
        );
        let revoked = section(&"a".repeat(64), "Use the revoked checklist.");
        let delivered = f.sync_with(&format!("{revoked}{keep}"));
        assert!(delivered.blocked.is_empty(), "{delivered:?}");
        let personal = "Personal advice to review.\n";
        let edited = f.text(CODEX) + personal;
        f.write(CODEX, &edited);

        {
            let _lock = f.setup.lock().unwrap();
            let root = FileRoot::open(&f.setup.home).unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            f.setup
                .capture_team_edits(
                    &root,
                    &mut manifest,
                    &f.setup.data.join("settings.toml"),
                    &[retained],
                    true,
                    &mut report("test"),
                )
                .unwrap();
        }
        let report = f.sync_with(&keep);
        assert_eq!(f.text(CODEX), edited.replacen(&revoked, "", 1));
        assert!(report
            .proposals
            .iter()
            .any(|proposal| proposal.files == [CODEX] && proposal.diff.contains(personal.trim())));
    }

    #[test]
    fn rulesync_revoked_block_edits_are_reviewed_and_other_files_continue() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let section = |key: &str, wording: &str| {
            format!(
                "<!-- WENLAN SHARED RULES {key} {} -->\n## Shared rules\n\nLast synced date.\n\n{wording}\n<!-- END WENLAN SHARED RULES -->\n",
                "b".repeat(64)
            )
        };
        let edited_block = section(&"a".repeat(64), "First shared rule.");
        let clean_block = section(&"c".repeat(64), "Second shared rule.");
        f.sync_with(&format!("{edited_block}{clean_block}"));
        let edited = f.text(CODEX).replace(
            "First shared rule.\n",
            "First shared rule.\nMy added rule.\n",
        );
        f.write(CODEX, &edited);
        {
            let _lock = f.setup.lock().unwrap();
            let root = FileRoot::open(&f.setup.home).unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            f.setup
                .capture_team_edits(
                    &root,
                    &mut manifest,
                    &f.setup.data.join("settings.toml"),
                    &[],
                    true,
                    &mut report("test"),
                )
                .unwrap();
        }
        let report = f.sync_with("");
        assert!(
            f.text(CODEX).contains("My added rule.")
                || report
                    .proposals
                    .iter()
                    .any(|p| p.files == [CODEX] && p.diff.contains("My added rule.")),
            "edited text lost: {report:?}"
        );
        assert!(
            report
                .proposals
                .iter()
                .any(|p| p.files == [CODEX] && p.diff.contains("My added rule.")),
            "no review card: {report:?}"
        );
        assert!(!f.text(CODEX).contains("Second shared rule."));
        assert!(!f.text(CLAUDE).contains("First shared rule."));
        assert!(!f.text(CLAUDE).contains("Second shared rule."));
    }

    #[test]
    fn rulesync_revoked_block_replacement_is_left_for_manual_review() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let block = format!(
            "<!-- WENLAN SHARED RULES {} {} -->\n## Shared rules\n\nLast synced date.\n\nOriginal shared rule.\n<!-- END WENLAN SHARED RULES -->\n",
            "a".repeat(64),
            "b".repeat(64)
        );
        f.sync_with(&block);
        let edited = f
            .text(CODEX)
            .replace("Original shared rule.", "My replacement rule.");
        f.write(CODEX, &edited);
        {
            let _lock = f.setup.lock().unwrap();
            let root = FileRoot::open(&f.setup.home).unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            f.setup
                .capture_team_edits(
                    &root,
                    &mut manifest,
                    &f.setup.data.join("settings.toml"),
                    &[],
                    true,
                    &mut report("test"),
                )
                .unwrap();
        }
        let report = f.sync_with("");
        assert_eq!(f.text(CODEX), edited);
        assert!(report.blocked.iter().any(|message| message.contains(CODEX) && message.contains("no longer have access")), "{report:?}");
        assert!(!f.text(CLAUDE).contains("Original shared rule."));
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_adoption_subprocess() {
        let Some(root) = std::env::var_os("WENLAN_ADOPTION_TEST_ROOT").map(PathBuf::from) else {
            return;
        };
        let setup = Setup {
            home: root.join("home"),
            data: root.join("data"),
            binary: PathBuf::from("unused"),
        };
        if let Ok(token) = std::env::var("WENLAN_ADOPTION_TEST_TOKEN") {
            let result = setup.adopt_using(&token, fixture_rule_renderer, fixture_skill_renderer);
            match result {
                Ok(report) => println!(
                    "\nadoption result {}",
                    serde_json::to_string(&report).unwrap()
                ),
                Err(error) => println!("\nadoption error {error:#}"),
            }
        } else {
            setup
                .check_adoption_home(&setup.home.canonicalize().unwrap())
                .unwrap();
            let plan = setup
                .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
                .unwrap();
            println!(
                "\nadoption preview {}",
                serde_json::to_string(&plan).unwrap()
            );
        }
    }

    #[cfg(unix)]
    fn adoption_subprocess(fixture: &Fixture, with_git: bool, token: Option<&str>) -> String {
        let root = fixture._temp.path();
        let work = root.join(if with_git { "preview-cwd" } else { "apply-cwd" });
        let tmp = work.join("tmp");
        fs::create_dir_all(&tmp).unwrap();
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "rulesync_routes::tests::rulesync_adoption_subprocess",
                "--nocapture",
            ])
            .current_dir(&work)
            .env("TMPDIR", &tmp)
            .env("HOME", &fixture.setup.home)
            .env("CODEX_HOME", fixture.setup.home.join(".codex"))
            .env("WENLAN_DATA_DIR", &fixture.setup.data)
            .env("WENLAN_NO_AUTOSTART", "1")
            .env_remove("WENLAN_SESSION")
            .env("WENLAN_ADOPTION_TEST_ROOT", root)
            .env_remove("WENLAN_ADOPTION_TEST_TOKEN");
        if !with_git {
            command.env("PATH", &tmp);
        }
        if let Some(token) = token {
            command.env("WENLAN_ADOPTION_TEST_TOKEN", token);
        }
        let output = command.output().unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(
            output.status.success(),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        stdout
            .lines()
            .find(|line| line.starts_with("adoption "))
            .expect(&stdout)
            .to_owned()
    }

    #[cfg(unix)]
    fn preview_in_subprocess(fixture: &Fixture, with_git: bool) -> AdoptionPlan {
        let stdout = adoption_subprocess(fixture, with_git, None);
        serde_json::from_str(stdout.strip_prefix("adoption preview ").unwrap()).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn run9_adoption_rechecks_linked_text_and_skill_assets_before_detaching() {
        use std::os::unix::fs::{symlink, PermissionsExt as _};

        for changed in [".agents/codex.md", ".agents/skills/example/asset.txt"] {
            for change_mode in [false, true] {
                let f = Fixture::new();
                let home = &f.setup.home;
                let source = home.join(".agents/skills/example");
                fs::create_dir_all(&source).unwrap();
                fs::create_dir_all(home.join(".codex/skills")).unwrap();
                fs::write(
                    source.join("SKILL.md"),
                    "---\nname: example\ndescription: Fixture\n---\n",
                )
                .unwrap();
                fs::write(source.join("asset.txt"), b"old asset").unwrap();
                fs::remove_file(home.join(CODEX)).unwrap();
                f.write(".agents/codex.md", "Old codex rules\n");
                symlink("../.agents/codex.md", home.join(CODEX)).unwrap();
                symlink(
                    "../../.agents/skills/example",
                    home.join(".codex/skills/example"),
                )
                .unwrap();
                let adoption = discover_adoption(home).unwrap();
                let master = PersonalMaster::new(&adoption);
                if change_mode {
                    fs::set_permissions(home.join(changed), fs::Permissions::from_mode(0o400))
                        .unwrap();
                } else {
                    f.write(changed, "A newer edit\n");
                }
                let root = FileRoot::open(home).unwrap();
                let _lock = f.setup.lock().unwrap();
                assert!(
                    f.setup
                        .apply_adoption(
                            &root,
                            adoption,
                            master,
                            BTreeMap::new(),
                            &crate::skill_grow::ToolFileLines::nothing_generated(),
                            None,
                        )
                        .is_err(),
                    "adopted a stale referent: {changed}, mode only: {change_mode}"
                );
                assert!(fs::symlink_metadata(home.join(CODEX)).unwrap().is_symlink());
                assert!(fs::symlink_metadata(home.join(".codex/skills/example"))
                    .unwrap()
                    .is_symlink());
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn run9_adoption_accepts_equivalent_links_and_restores_the_latest_spelling() {
        use std::os::unix::fs::{symlink, PermissionsExt as _};

        let f = Fixture::new();
        let home = &f.setup.home;
        let rule = home.join(CODEX);
        let rule_source = home.join(".agents/codex.md");
        fs::rename(&rule, &rule_source).unwrap();
        fs::set_permissions(&rule_source, fs::Permissions::from_mode(0o640)).unwrap();
        symlink("../.agents/codex.md", &rule).unwrap();

        let skill = home.join(".codex/skills/example");
        let skill_source = home.join(".agents/skills/example");
        fs::create_dir_all(skill.parent().unwrap()).unwrap();
        fs::create_dir_all(skill_source.join("nested")).unwrap();
        fs::write(
            skill_source.join("SKILL.md"),
            "---\nname: example\ndescription: Fixture\n---\n",
        )
        .unwrap();
        let asset = skill_source.join("nested/asset.txt");
        fs::write(&asset, b"an asset").unwrap();
        fs::set_permissions(&asset, fs::Permissions::from_mode(0o750)).unwrap();
        symlink("../../.agents/skills/example", &skill).unwrap();

        let adoption = discover_adoption(home).unwrap();
        let master = PersonalMaster::new(&adoption);
        let plan = wenlan_core::rulesync_personal::adoption_plan(&adoption).unwrap();

        let rule_target = "../.agents/./codex.md";
        let skill_target = "../../.agents/skills/./example";
        for (path, target) in [(&rule, rule_target), (&skill, skill_target)] {
            fs::remove_file(path).unwrap();
            symlink(target, path).unwrap();
        }

        let current = discover_adoption(home).unwrap();
        verify_adoption_token(&current, &plan.token).unwrap();
        {
            let root = FileRoot::open_home(home).unwrap();
            let _lock = f.setup.lock().unwrap();
            // The last discovery before applying may have seen older spellings.
            f.setup
                .apply_adoption(
                    &root,
                    adoption,
                    master,
                    BTreeMap::new(),
                    &crate::skill_grow::ToolFileLines::nothing_generated(),
                    None,
                )
                .unwrap();
        }
        assert_eq!(
            fs::read(skill.join("nested/asset.txt")).unwrap(),
            b"an asset"
        );
        for (path, mode) in [(&rule, 0o640), (&skill.join("nested/asset.txt"), 0o750)] {
            let metadata = fs::symlink_metadata(path).unwrap();
            assert!(metadata.is_file());
            assert_eq!(metadata.permissions().mode() & 0o7777, mode);
        }

        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        for (path, target) in [(&rule, rule_target), (&skill, skill_target)] {
            assert_eq!(fs::read_link(path).unwrap().as_os_str(), target);
        }
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_adoption_accepts_the_same_content_across_process_environments() {
        let fixture = Fixture::new();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap())
                .env("HOME", &fixture.setup.home)
                .arg("-C")
                .arg(fixture.setup.home.join(".codex"))
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "--quiet"]);
        git(&[
            "remote",
            "add",
            "origin",
            "https://github.com/fixture/approved-tools.git",
        ]);

        let plan = preview_in_subprocess(&fixture, true);
        let without_git = preview_in_subprocess(&fixture, false);
        assert!(plan
            .notes
            .iter()
            .any(|note| note.contains("repository approved-tools")));
        assert_ne!(plan.notes, without_git.notes);
        assert_eq!(plan.files, without_git.files);
        assert_eq!(plan.skills, without_git.skills);
        assert_eq!(plan.token, without_git.token);
        assert!(!fixture.setup.data.join("personal.lock").exists());

        let stdout = adoption_subprocess(&fixture, false, Some(&plan.token));
        let report: RulesSyncReport =
            serde_json::from_str(stdout.strip_prefix("adoption result ").expect(&stdout)).unwrap();
        assert_eq!(report.written, [CLAUDE, CODEX]);
        assert_eq!(fixture.text(CLAUDE), format!("{SHARED}Claude only.\n"));
        let backup = fs::read(fixture.setup.data.join("personal.json")).unwrap();
        let duplicate = adoption_subprocess(&fixture, false, Some(&plan.token));
        assert!(
            duplicate.contains("The adoption plan changed in file entries"),
            "{duplicate}"
        );
        assert_eq!(
            fs::read(fixture.setup.data.join("personal.json")).unwrap(),
            backup
        );
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_adoption_refuses_a_file_edit_between_processes() {
        let fixture = Fixture::new();
        let plan = preview_in_subprocess(&fixture, true);
        fixture.write(CODEX, "Saved after preview.\n");
        let stdout = adoption_subprocess(&fixture, false, Some(&plan.token));
        assert!(
            stdout.starts_with("adoption error The adoption plan changed in file entries."),
            "{stdout}"
        );
        assert_eq!(fixture.text(CODEX), "Saved after preview.\n");
        assert_eq!(fixture.text(CLAUDE), "@~/.agents/AGENTS.md\nClaude only.\n");
        assert!(!fixture.setup.data.join("personal.json").exists());
    }

    #[test]
    fn rulesync_adoption_refuses_a_different_cli_tool_home() {
        let fixture = Fixture::new();
        let other = fixture._temp.path().canonicalize().unwrap();
        let error = fixture.setup.preview_adoption(&other).unwrap_err();
        assert!(error.to_string().contains("different tool homes"));
        let error = fixture
            .setup
            .adopt(
                &AdoptRequest {
                    confirmed_plan_id: None,
                    token: String::new(),
                    home: Some(other),
                },
                &crate::skill_grow::ToolFileLines::nothing_generated(),
            )
            .unwrap_err();
        assert!(error.to_string().contains("different tool homes"));
        assert!(!fixture.setup.data.join("personal.lock").exists());
    }

    #[test]
    fn rulesync_blocked_paths_explain_how_to_review_the_change() {
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(CODEX, &format!("{}A new line.\n", f.text(CODEX)));
        // A new skill only one tool has asks nothing (UX-SKILL-46).
        let skill = ".claude/skills/new-skill/SKILL.md";
        fs::create_dir_all(f.setup.home.join(skill).parent().unwrap()).unwrap();
        f.write(skill, "New instructions.\n");

        let report = f.sync_with("");
        assert_block(
            &report,
            "Rule changes need your approval",
            Code::ReviewNeeded,
        );
        assert_eq!(report.blocked_codes[0].tools, ["Codex"]);
        let json = serde_json::to_value(report).unwrap();
        assert_eq!(json["blocked_codes"][0]["code"], "review_needed");
        assert_eq!(
            json["blocked"],
            serde_json::json!([
                ".codex/AGENTS.md: Rule changes need your approval. Use `wenlan rules review` with the proposal below."
            ])
        );
    }

    #[test]
    fn rulesync_holds_delivery_into_a_worktree_added_after_adoption() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let checkout = f.setup.home.join(".claude");
        assert!(std::process::Command::new("git")
            .arg("-C")
            .arg(&checkout)
            .args(["init", "--quiet"])
            .status()
            .unwrap()
            .success());
        let old = f.text(CLAUDE);
        let sync = f.sync_with("New render\n");
        assert_eq!(sync.written, [CODEX]);
        assert_eq!(sync.blocked.len(), 1, "{sync:?}");
        assert_block(&sync, "Git worktree", Code::GitUnreviewed);
        assert!(sync.blocked[0].contains("inside the Git worktree at ~/.claude"));
        assert_eq!(f.text(CLAUDE), old);
    }

    #[test]
    fn rulesync_personal_codex_delivery_uses_the_tool_owned_folder() {
        let shared = Path::new(".agents/skills/public-skill");
        let claude = Path::new(".claude/skills/public-skill");
        assert_eq!(
            personal_skill_destination(personal_target("codexcli").unwrap().skills, shared)
                .unwrap(),
            shared
        );
        assert_eq!(
            personal_skill_destination(personal_target("claudecode").unwrap().skills, claude)
                .unwrap(),
            claude
        );
        let gemini = personal_target("geminicli").unwrap();
        let opencode = Path::new(".config/opencode/skills/public-skill");
        assert_eq!(
            personal_skill_destination(gemini.skills, opencode).unwrap(),
            Path::new(".gemini/skills/public-skill")
        );
        assert!(personal_skill_destination(gemini.skills, shared).is_err());
    }

    #[test]
    fn rulesync_adopted_regular_and_large_skills_are_quiet_on_first_sync() {
        let f = Fixture::new();
        for path in [
            ".claude/skills/large/SKILL.md",
            ".codex/skills/local/SKILL.md",
            ".agents/skills/shared/SKILL.md",
            ".codex/skills/too-large/SKILL.md",
        ] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            let name = Path::new(path)
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap();
            f.write(
                path,
                &format!("---\nname: {name}\ndescription: Test skill\n---\nBody.\n"),
            );
        }
        for i in 0..101 {
            f.write(&format!(".claude/skills/large/asset-{i}"), "Asset\n");
        }
        let oversized = f.setup.home.join(".codex/skills/too-large/asset");
        fs::File::create(oversized)
            .unwrap()
            .set_len(33 * 1024 * 1024)
            .unwrap();
        f.adopt_from_plan();

        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let report = f
            .setup
            .sync_locked(
                &root,
                &mut manifest,
                &crate::skill_grow::tfl(&[]),
                |target, text| {
                    let path = if target == "codexcli" { CODEX } else { CLAUDE };
                    Ok(BTreeMap::from([(path.into(), text.as_bytes().to_vec())]))
                },
                fixture_skill_renderer,
            )
            .unwrap();
        assert!(report.blocked.is_empty(), "{report:?}");
        assert!(report.written.is_empty(), "{report:?}");
        assert!(manifest
            .delivered
            .contains_key(Path::new(".codex/skills/local/SKILL.md")));
        assert!(rulesync_registry::saved_skill_deliveries(&f.setup.data)
            .unwrap()
            .folders
            .is_empty());
    }

    #[test]
    fn rulesync_carries_an_unrendered_codex_sidecar_through_sync() {
        let f = Fixture::new();
        let folder = ".codex/skills/social";
        let sidecar = ".codex/skills/social/agents/openai.yaml";
        fs::create_dir_all(f.setup.home.join(folder).join("agents")).unwrap();
        let skill = "---\nname: social\ndescription: Writing workflow\n---\nBody.\n";
        f.write(&format!("{folder}/SKILL.md"), skill);
        f.write(sidecar, "interface:\n  display_name: Writing\n");
        f.adopt_from_plan();

        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let updated = "interface:\n  display_name: Social writing\n";
        manifest.master.skills[0]
            .files
            .insert("agents/openai.yaml".into(), updated.as_bytes().to_vec());
        let report = f
            .setup
            .sync_locked(
                &root,
                &mut manifest,
                &crate::skill_grow::tfl(&[]),
                |target, text| {
                    let path = if target == "codexcli" { CODEX } else { CLAUDE };
                    Ok(BTreeMap::from([(path.into(), text.as_bytes().to_vec())]))
                },
                |_, _| {
                    Ok(BTreeMap::from([(
                        ".agents/skills/social/SKILL.md".into(),
                        skill.as_bytes().to_vec(),
                    )]))
                },
            )
            .unwrap();

        assert!(report.blocked.is_empty(), "{report:?}");
        assert_eq!(report.written.len(), 1);
        assert_eq!(slashes(&report.written[0]), sidecar);
        assert_eq!(f.text(sidecar), updated);
        assert!(!f.setup.home.join(".agents/skills/social").exists());
    }

    #[test]
    fn rulesync_adopts_the_rendered_skill_without_a_first_sync_rewrite() {
        let f = Fixture::new();
        let file = ".codex/skills/folding/SKILL.md";
        let staged = ".agents/skills/folding/SKILL.md";
        fs::create_dir_all(f.setup.home.join(file).parent().unwrap()).unwrap();
        let original = "---\nname: folding\ndescription: A long description with enough words to make the standard formatter wrap it over multiple lines while retaining every word.\n---\n\nBody.\n";
        let rendered = b"---\nname: folding\ndescription: >-\n  A long description with enough words to make the standard formatter wrap it\n  over multiple lines while retaining every word.\n---\nBody.\n";
        f.write(file, original);
        let preview =
            |_: &str, _: &SkillPackages| Ok(BTreeMap::from([(staged.into(), rendered.to_vec())]));
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, preview)
            .unwrap();
        let skill = plan
            .files
            .iter()
            .find(|change| change.path == file)
            .unwrap();
        assert!(skill.diff.contains("+description: >-"));
        let error = f
            .setup
            .adopt_using(&plan.token, fixture_rule_renderer, |_, _| {
                Ok(BTreeMap::from([(
                    staged.into(),
                    original.as_bytes().to_vec(),
                )]))
            })
            .unwrap_err();
        assert!(format!("{error:#}").contains("The adoption plan changed in file entries"));
        assert!(!f.setup.data.join("personal.json").exists());
        assert_eq!(f.text(file), original);

        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, preview)
            .unwrap();
        // The tool's front matter as rendered; the blank line before the
        // body stays where the person put it.
        let adopted = String::from_utf8(rendered.to_vec())
            .unwrap()
            .replace("---\nBody.", "---\n\nBody.");
        assert_eq!(f.text(file), adopted);
        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let sync = f
            .setup
            .sync_locked(
                &root,
                &mut manifest,
                &crate::skill_grow::tfl(&[]),
                fixture_rule_renderer,
                preview,
            )
            .unwrap();
        assert!(
            sync.written.is_empty() && sync.blocked.is_empty() && sync.proposals.is_empty(),
            "{sync:?}"
        );
        f.setup.restore().unwrap();
        assert_eq!(f.text(file), original);
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_thousand_files_use_bounded_manifest_saves() {
        const SKILLS: usize = 20;
        const ASSETS: usize = 50;
        const FILES: usize = SKILLS * ASSETS;
        let f = Fixture::new();
        let home = &f.setup.home;
        let tool_skills = Path::new(".claude/skills");
        fs::create_dir_all(home.join(tool_skills)).unwrap();
        let names: Vec<_> = (0..SKILLS)
            .map(|index| format!("fixture-{index:02}"))
            .collect();
        for name in &names {
            let source = home.join("sources").join(name);
            fs::create_dir_all(&source).unwrap();
            fs::write(
                source.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: Fixture\n---\n"),
            )
            .unwrap();
            for index in 0..ASSETS {
                fs::write(source.join(format!("file-{index}.txt")), b"original\0\xff").unwrap();
            }
            std::os::unix::fs::symlink(
                format!("../../sources/{name}"),
                home.join(tool_skills).join(name),
            )
            .unwrap();
        }
        let before = MANIFEST_SAVES.get();
        let started = std::time::Instant::now();
        f.adopt_from_plan();
        let adoption_saves = MANIFEST_SAVES.get() - before;
        let adoption_time = started.elapsed();
        for name in &names {
            let folder = home.join(tool_skills).join(name);
            assert!(!folder.is_symlink());
            assert_eq!(fs::read_dir(folder).unwrap().count(), ASSETS + 1);
        }
        assert!(
            adoption_saves <= 4,
            "adopting {FILES} files saved the manifest {adoption_saves} times"
        );

        let manifest_file = f.setup.data.join("personal.json");
        let stored: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest_file).unwrap()).unwrap();
        assert_eq!(stored["format"], 3);
        let files = &stored["state"]["master"]["skills"][0]["files"];
        let hash = files["file-0.txt"].as_str().unwrap();
        assert_eq!(hash.len(), 64);
        assert_eq!(
            stored["state"]["master"]["skills"][SKILLS - 1]["files"]["file-49.txt"],
            hash
        );
        assert_eq!(
            stored["state"]["delivered"][".claude/skills/fixture-00/file-0.txt"]["delivered"]
                ["bytes"],
            hash
        );
        let blob = f.setup.data.join("personal-blobs").join(hash);
        assert_eq!(fs::read(&blob).unwrap(), b"original\0\xff");
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            fs::metadata(&blob).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(blob.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );

        let before = MANIFEST_SAVES.get();
        let started = std::time::Instant::now();
        let sync = {
            let root = FileRoot::open(home).unwrap();
            let _lock = f.setup.lock().unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            f.setup
                .sync_locked(
                    &root,
                    &mut manifest,
                    &crate::skill_grow::tfl(&[]),
                    |target, source| {
                        let path = if target == "codexcli" { CODEX } else { CLAUDE };
                        Ok(BTreeMap::from([(
                            PathBuf::from(path),
                            source.as_bytes().to_vec(),
                        )]))
                    },
                    |target, skills| {
                        assert_eq!(target, "claudecode");
                        assert_eq!(skills.len(), SKILLS);
                        let mut output = BTreeMap::new();
                        for (name, files) in skills {
                            let folder = tool_skills.join(name);
                            for (path, original) in files {
                                let bytes = if path == Path::new("SKILL.md") {
                                    original.clone()
                                } else {
                                    b"renderer update\0\xfe".to_vec()
                                };
                                output.insert(folder.join(path), bytes);
                            }
                        }
                        Ok(output)
                    },
                )
                .unwrap()
        };
        let sync_saves = MANIFEST_SAVES.get() - before;
        let sync_time = started.elapsed();
        assert!(sync.blocked.is_empty(), "{:?}", sync.blocked);
        assert_eq!(sync.written.len(), FILES);
        assert!(
            sync_saves <= 8,
            "syncing {FILES} files saved the manifest {sync_saves} times"
        );
        for name in &names {
            for index in 0..ASSETS {
                assert_eq!(
                    fs::read(
                        home.join(tool_skills)
                            .join(name)
                            .join(format!("file-{index}.txt"))
                    )
                    .unwrap(),
                    b"renderer update\0\xfe"
                );
            }
        }

        let before = MANIFEST_SAVES.get();
        let started = std::time::Instant::now();
        let restore = f.setup.restore().unwrap();
        let restore_saves = MANIFEST_SAVES.get() - before;
        let restore_time = started.elapsed();
        assert!(restore.blocked.is_empty(), "{restore:?}");
        assert!(
            restore_saves <= 4,
            "restoring {FILES} files saved the manifest {restore_saves} times"
        );
        for name in &names {
            let folder = home.join(tool_skills).join(name);
            assert_eq!(
                fs::read_link(&folder).unwrap().as_os_str(),
                std::ffi::OsStr::new(&format!("../../sources/{name}"))
            );
            for index in 0..ASSETS {
                assert_eq!(
                    fs::read(folder.join(format!("file-{index}.txt"))).unwrap(),
                    b"original\0\xff"
                );
            }
        }
        assert_restored_unadopted_store(&f);
        assert!(manifest_file.is_file());
        assert!(f.setup.data.join("personal-blobs").is_dir());
        eprintln!(
            "1000 files: adopt {adoption_saves} saves in {adoption_time:?}, sync {sync_saves} saves in {sync_time:?}, restore {restore_saves} saves in {restore_time:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn run9_crash_during_file_apply_helper() {
        let Some(root) = std::env::var_os("WENLAN_TEST_FILE_APPLY_ROOT").map(PathBuf::from) else {
            return;
        };
        let setup = Setup {
            home: root.join("home"),
            data: root.join("data"),
            binary: "unused".into(),
        };
        if let Ok(id) = std::env::var("WENLAN_TEST_SETTINGS_REVIEW_ID") {
            let decision = PullbackDecision {
                id,
                action: PullbackAction::AllTools,
                file: None,
            };
            setup
                .review_using(&decision, |root, manifest| {
                    setup.sync_locked(
                        root,
                        manifest,
                        &crate::skill_grow::tfl(&[]),
                        fixture_rule_renderer,
                        fixture_skill_renderer,
                    )
                })
                .unwrap();
            panic!("the injected settings process exit was not reached");
        }
        let previous = setup.adoptable_manifest().unwrap();
        let adoption = setup.discover_for_adoption(previous.as_ref()).unwrap();
        let master = PersonalMaster::new(&adoption);
        let home = FileRoot::open_home(&setup.home).unwrap();
        let _lock = setup.lock().unwrap();
        setup
            .apply_adoption(
                &home,
                adoption,
                master,
                BTreeMap::new(),
                &crate::skill_grow::ToolFileLines::nothing_generated(),
                None,
            )
            .unwrap();
        panic!("the injected process exit was not reached");
    }

    #[cfg(unix)]
    fn run9_crash_during_file_apply(f: &Fixture, point: &str) {
        run_file_apply_child(f, point, None);
    }

    #[cfg(unix)]
    fn run_file_apply_child(f: &Fixture, point: &str, review: Option<&str>) {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .arg("--exact")
            .arg("rulesync_routes::tests::run9_crash_during_file_apply_helper")
            .env("WENLAN_TEST_FILE_APPLY_ROOT", f._temp.path())
            .env("WENLAN_TEST_FILE_APPLY_CRASH", point);
        if let Some(id) = review {
            command.env("WENLAN_TEST_SETTINGS_REVIEW_ID", id);
        }
        let child = command.output().unwrap();
        assert_eq!(child.status.code(), Some(76), "{child:?}");
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_keeps_the_existing_setup_after_an_interrupted_extension() {
        let f = Fixture::new();
        let claude = f.text(CLAUDE);
        let codex = f.text(CODEX);
        f.adopt_from_plan();
        let before = f.setup.load().unwrap().unwrap();
        let cursor = ".cursor/rules/wenlan.mdc";
        let folder = f.setup.home.join(".cursor/skills/example");
        let source = f.setup.home.join("library/example");
        let link = "../../library/example";
        fs::create_dir_all(folder.parent().unwrap()).unwrap();
        fs::create_dir_all(&source).unwrap();
        fs::write(
            source.join("SKILL.md"),
            "---\nname: example\ndescription: Skill\nversion: 1\n---\n\nBody.\n",
        )
        .unwrap();
        fs::write(source.join("guide.txt"), b"original guide").unwrap();
        std::os::unix::fs::symlink(link, &folder).unwrap();
        f.write(cursor, "Cursor original.\r\n");
        run9_crash_during_file_apply(&f, "staged:guide.txt");

        let interrupted = f.setup.load().unwrap().unwrap();
        assert!(!interrupted.pending.is_empty());
        assert!(
            interrupted.adopted,
            "a staged addition disabled the existing setup"
        );
        for (path, backup) in &before.backup {
            assert_eq!(&interrupted.backup[path], backup);
            assert_eq!(
                interrupted.delivered[path].delivered,
                before.delivered[path].delivered
            );
        }
        let receipt = f.setup.restore().unwrap();
        assert!(receipt.blocked.is_empty(), "{receipt:?}");
        let recovered = f.setup.load().unwrap().unwrap();
        assert!(recovered.adopted);
        assert_eq!(recovered.master.overlays, before.master.overlays);
        assert_eq!(recovered.backup, before.backup);
        assert_eq!(f.text(cursor), "Cursor original.\r\n");
        assert_eq!(fs::read_link(folder).unwrap(), Path::new(link));
        let synced = f.sync_with("<!-- Updated renderer -->\n");
        assert!(synced.blocked.is_empty(), "{synced:?}");
        assert!(f.text(CLAUDE).starts_with("<!-- Updated renderer -->\n"));
        assert!(f.text(CODEX).starts_with("<!-- Updated renderer -->\n"));
        assert_eq!(f.text(cursor), "Cursor original.\r\n");
        let receipt = f.setup.restore().unwrap();
        assert!(receipt.blocked.is_empty(), "{receipt:?}");
        assert_eq!(f.text(CLAUDE), claude);
        assert_eq!(f.text(CODEX), codex);
        assert_restored_unadopted_store(&f);
    }

    #[test]
    fn rulesync_ai_leaves_pending_journal_for_person() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let path = PathBuf::from(CODEX);
        let seen = root.read(&path, false).unwrap();
        manifest.pending.push(Pending {
            path,
            seen: seen.clone(),
            desired: with_bytes(&seen, b"unfinished delivery".to_vec()),
            kind: None,
            allow_link: false,
        });
        f.setup.save(&manifest).unwrap();
        let receipt = f
            .setup
            .sync_for_caller(&crate::skill_grow::tfl(&[]), SyncCaller::Agent)
            .unwrap();
        assert!(receipt.message.contains("interrupted"), "{receipt:?}");
        assert_eq!(f.setup.load().unwrap().unwrap().pending.len(), 1);
    }

    #[test]
    fn rulesync_recovers_a_conflicted_addition_without_disabling_existing_tools() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let _lock = f.setup.lock().unwrap();
        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let original_paths = manifest.backup.keys().cloned().collect::<Vec<_>>();
        let cursor = ".cursor/rules/wenlan.mdc";
        let gemini = ".gemini/GEMINI.md";
        let muse = ".config/muse/AGENTS.md";
        let mut operations = Vec::new();
        for path in [cursor, gemini, muse] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, "Original overlay.\n");
            let seen = root.read(Path::new(path), false).unwrap();
            manifest.backup.insert(path.into(), seen.clone());
            #[cfg(windows)]
            manifest.windows_backup_owners.insert(
                path.into(),
                root.windows_entry_owner(Path::new(path)).unwrap(),
            );
            operations.push(Pending {
                path: path.into(),
                seen: seen.clone(),
                desired: with_bytes(&seen, b"Adopted rules.\n".to_vec()),
                kind: Some(Kind::Rule {
                    target: "cursor".into(),
                    source: String::new(),
                    base: String::new(),
                    authored_ends: None,
                    line_layers: Vec::new(),
                }),
                allow_link: false,
            });
        }
        f.write(muse, "Saved while the addition was applying.\n");
        let outcomes = f
            .setup
            .run_batch(&root, &mut manifest, operations, BatchMode::Extend, None)
            .unwrap();
        assert_eq!(
            outcomes,
            [
                (cursor.into(), ApplyOutcome::Applied),
                (gemini.into(), ApplyOutcome::Applied),
                (muse.into(), ApplyOutcome::ChangedSincePlan),
            ]
        );
        assert_eq!(f.text(cursor), "Adopted rules.\n");
        assert_eq!(f.text(gemini), "Adopted rules.\n");
        f.write(gemini, "Original overlay.\n");
        drop(_lock);
        let ai_receipt = f
            .setup
            .sync_for_caller(&crate::skill_grow::tfl(&[]), SyncCaller::Agent)
            .unwrap();
        assert!(ai_receipt.message.contains("interrupted"), "{ai_receipt:?}");
        assert_eq!(f.text(cursor), "Adopted rules.\n");
        let _lock = f.setup.lock().unwrap();

        let mut manifest = f.setup.load().unwrap().unwrap();
        let recovery = f.setup.recover(&root, &mut manifest).unwrap().unwrap();
        assert_eq!(recovery.written, [cursor]);
        assert!(recovery.blocked.is_empty(), "{recovery:?}");
        assert!(manifest.adopted && manifest.extension_paths.is_empty());
        assert_eq!(
            manifest.backup.into_keys().collect::<Vec<_>>(),
            original_paths
        );
        assert_eq!(f.text(cursor), "Original overlay.\n");
        assert_eq!(f.text(gemini), "Original overlay.\n");
        assert_eq!(f.text(muse), "Saved while the addition was applying.\n");
        drop(_lock);
        let synced = f.sync_with("<!-- Updated renderer -->\n");
        assert!(synced.blocked.is_empty(), "{synced:?}");
        assert_eq!(synced.written, [CLAUDE, CODEX]);
    }

    #[cfg(unix)]
    #[test]
    fn run9_restore_recovers_a_crash_with_a_staged_asset_in_an_adopted_skill() {
        let f = Fixture::new();
        let home = &f.setup.home;
        let folder = home.join(".claude/skills/example");
        let source = home.join(".agents/skills/example");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(folder.parent().unwrap()).unwrap();
        fs::write(
            source.join("SKILL.md"),
            "---\nname: example\ndescription: Fixture\n---\n",
        )
        .unwrap();
        fs::write(source.join("asset.txt"), b"source asset").unwrap();
        std::os::unix::fs::symlink("../../.agents/skills/example", &folder).unwrap();
        run9_crash_during_file_apply(&f, "staged:asset.txt");
        assert!(fs::read_dir(&folder).unwrap().flatten().any(|entry| {
            entry
                .file_name()
                .as_encoded_bytes()
                .starts_with(b".wenlan-rules-stage-")
        }));

        let receipt = f.setup.restore().unwrap();
        assert!(receipt.blocked.is_empty(), "{receipt:?}");
        assert_eq!(
            fs::read_link(folder).unwrap().as_os_str(),
            "../../.agents/skills/example"
        );
        assert_eq!(fs::read(source.join("asset.txt")).unwrap(), b"source asset");
    }

    #[cfg(unix)]
    #[test]
    fn run9_restore_removes_created_ancestors_after_a_crash_during_exchange() {
        let f = Fixture::new();
        let home = &f.setup.home;
        let folder = home.join(".claude/skills/example");
        let source = home.join(".agents/skills/example");
        let link = "../../.agents/skills/example";
        fs::create_dir_all(source.join("nested")).unwrap();
        fs::create_dir_all(folder.parent().unwrap()).unwrap();
        fs::write(
            source.join("SKILL.md"),
            "---\nname: example\ndescription: Fixture\n---\n",
        )
        .unwrap();
        fs::write(source.join("nested/asset.txt"), b"original asset").unwrap();
        std::os::unix::fs::symlink(link, &folder).unwrap();
        let codex_before = f.text(CODEX);
        // Force an exchange after the tool skill link has become directories
        // and files owned by the applier.
        f.write(CODEX, &format!("<!-- Generated by ~/.agents/scripts/sync-codex-agents.sh. Rerun. -->\n{codex_before}"));
        let codex_before = f.text(CODEX);
        run9_crash_during_file_apply(&f, "displaced:AGENTS.md");
        assert!(!fs::symlink_metadata(&folder).unwrap().is_symlink());
        assert_eq!(
            fs::read(folder.join("nested/asset.txt")).unwrap(),
            b"original asset"
        );
        assert_ne!(f.text(CODEX), codex_before);
        let receipt = f.setup.restore().unwrap();
        assert!(receipt.blocked.is_empty(), "{receipt:?}");
        assert_eq!(f.text(CODEX), codex_before);
        assert_eq!(fs::read_link(folder).unwrap(), Path::new(link));
        assert_eq!(
            fs::read(source.join("nested/asset.txt")).unwrap(),
            b"original asset"
        );
        assert_eq!(
            fs::read_dir(f.setup.home.join(".codex")).unwrap().count(),
            1
        );
    }

    #[cfg(unix)]
    #[test]
    fn run9_restore_preserves_special_permission_bits() {
        use std::os::unix::fs::PermissionsExt as _;
        for mode in [0o1750, 0o2750, 0o4750] {
            let f = Fixture::new();
            let path = f.setup.home.join(CLAUDE);
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            let original = fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
            if mode != 0o1750 && original != mode {
                // Some test sandboxes silently strip setuid and setgid.
                continue;
            }
            assert_eq!(original, mode);
            f.adopt_from_plan();
            assert!(f.setup.restore().unwrap().blocked.is_empty());
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o7777,
                mode
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_restores_after_interruption_in_the_middle_of_adoption() {
        let f = Fixture::new();
        let home = &f.setup.home;
        let root = FileRoot::open(home).unwrap();
        let mut operations = Vec::new();
        for name in ["landed", "untouched"] {
            let source = home.join(".agents/skills").join(name);
            fs::create_dir_all(&source).unwrap();
            fs::write(source.join("SKILL.md"), format!("{name} source\n")).unwrap();
            fs::create_dir_all(home.join(".claude/skills")).unwrap();
            let folder = Path::new(".claude/skills").join(name);
            let link = format!("../../.agents/./skills/{name}");
            std::os::unix::fs::symlink(&link, home.join(&folder)).unwrap();
            operations.push(Pending {
                path: folder.clone(),
                seen: root.read(&folder, true).unwrap(),
                desired: Snapshot::private_directory(),
                kind: Some(Kind::Directory),
                allow_link: true,
            });
            for file in ["SKILL.md", "asset.txt"] {
                operations.push(Pending {
                    path: folder.join(file),
                    seen: Snapshot::Absent,
                    desired: Snapshot::file(b"new copy".to_vec()),
                    kind: Some(Kind::Skill),
                    allow_link: true,
                });
            }
        }
        {
            let _lock = f.setup.lock().unwrap();
            let adoption = discover_adoption(home).unwrap();
            let backup = operations
                .iter()
                .map(|op| (op.path.clone(), op.seen.clone()))
                .collect();
            let mut manifest = Manifest::new(PersonalMaster::new(&adoption), backup);
            manifest.pending = operations;
            f.setup.save(&manifest).unwrap();
            // Kill point: two renames reached the tool folder, now lose all
            // in-memory progress without checkpointing the completed entries.
            for op in &manifest.pending[..2] {
                assert_eq!(
                    root.apply(&op.path, &op.seen, &op.desired, op.allow_link)
                        .unwrap(),
                    ApplyOutcome::Applied
                );
            }
        }
        let receipt = f.setup.restore().unwrap();
        assert!(receipt.blocked.is_empty(), "{receipt:?}");
        assert_eq!(receipt.written.len(), 2);
        for name in ["landed", "untouched"] {
            let folder = home.join(".claude/skills").join(name);
            assert_eq!(
                fs::read_link(&folder).unwrap().as_os_str(),
                std::ffi::OsStr::new(&format!("../../.agents/./skills/{name}"))
            );
            assert_eq!(
                fs::read_to_string(folder.join("SKILL.md")).unwrap(),
                format!("{name} source\n")
            );
        }
        assert_restored_unadopted_store(&f);
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_resumes_restore_after_the_directory_link_is_already_back() {
        let f = Fixture::new();
        let home = &f.setup.home;
        fs::create_dir_all(home.join(".agents/skills/shared")).unwrap();
        fs::create_dir_all(home.join(".claude/skills")).unwrap();
        let skill = ".agents/skills/shared/SKILL.md";
        let source = "---\nname: shared\ndescription: Fixture\n---\nsource\n";
        f.write(skill, source);
        let folder = ".claude/skills/shared";
        std::os::unix::fs::symlink("../../.agents/skills/shared", home.join(folder)).unwrap();
        let original_rule = f.text(CLAUDE);
        f.adopt_from_plan();
        {
            let root = FileRoot::open(home).unwrap();
            let _lock = f.setup.lock().unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            manifest.adopted = false;
            manifest.pending = [".claude/skills/shared/SKILL.md", folder, CLAUDE]
                .into_iter()
                .map(|name| {
                    let path = PathBuf::from(name);
                    Pending {
                        seen: manifest.delivered[&path].delivered.clone(),
                        desired: manifest.backup[&path].clone(),
                        path,
                        kind: None,
                        allow_link: true,
                    }
                })
                .collect();
            f.setup.save(&manifest).unwrap();
            for op in &manifest.pending[..2] {
                assert_eq!(
                    root.apply(&op.path, &op.seen, &op.desired, op.allow_link)
                        .unwrap(),
                    ApplyOutcome::Applied
                );
            }
        }
        let receipt = f.setup.restore().unwrap();
        assert!(receipt.blocked.is_empty(), "{receipt:?}");
        assert_eq!(f.text(CLAUDE), original_rule);
        assert_eq!(f.text(skill), source);
        assert_eq!(
            fs::read_link(home.join(folder)).unwrap().as_os_str(),
            "../../.agents/skills/shared"
        );
        assert_restored_unadopted_store(&f);
    }

    #[test]
    fn rulesync_refuses_the_old_format_and_keeps_its_backup() {
        let f = Fixture::new();
        let old = br#"{"master":{"shared":""},"backup":{},"delivered":{},"pending":null,"adopted":false}"#;
        let path = f.setup.data.join("personal.json");
        fs::write(&path, old).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let original = f.text(CLAUDE);
        let message = f.setup.restore().unwrap_err().to_string();
        assert!(message.contains("wenlan rules restore"), "{message}");
        assert!(message.contains("adopt again"), "{message}");
        assert_eq!(fs::read(path).unwrap(), old);
        assert_eq!(f.text(CLAUDE), original);
        assert!(!f.setup.data.join("personal-blobs").exists());
    }

    #[test]
    fn rulesync_refuses_a_damaged_backup_blob_before_restoring() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let state = f.setup.data.join("personal.json");
        let before = fs::read(&state).unwrap();
        let stored: serde_json::Value = serde_json::from_slice(&before).unwrap();
        let hash = stored["state"]["backup"][CLAUDE]["bytes"].as_str().unwrap();
        fs::write(f.setup.data.join("personal-blobs").join(hash), b"damaged").unwrap();
        let delivered = f.text(CLAUDE);
        let error = f.setup.restore().unwrap_err();
        assert!(storage::saved_rules_unreadable(&error), "{error:#}");
        assert_eq!(error.to_string(), storage::SAVED_RULES_UNREADABLE);
        assert_eq!(f.text(CLAUDE), delivered);
        assert_eq!(fs::read(state).unwrap(), before);
    }

    /// UX-SKILL-32: saved rules that name a missing stored file give one plain
    /// state, and every change is refused without touching a file.
    #[test]
    fn ux_skill_32_saved_rules_that_cant_be_read_show_one_state_and_refuse_changes() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let stored: serde_json::Value =
            serde_json::from_slice(&fs::read(f.setup.data.join("personal.json")).unwrap()).unwrap();
        let hash = stored["state"]["backup"][CLAUDE]["bytes"].as_str().unwrap();
        fs::remove_file(f.setup.data.join("personal-blobs").join(hash)).unwrap();
        let before = tree(f._temp.path());

        let status = f.setup.status().unwrap();
        assert_eq!(
            status.notice_codes,
            vec![RulesSetupNotice {
                path: Some(f.setup.data.display().to_string()),
                ..Code::SavedRulesUnreadable.into()
            }]
        );
        assert_eq!(
            status.notes,
            vec![format!(
                "{} The rulesync folder is {}.",
                storage::SAVED_RULES_UNREADABLE,
                f.setup.data.display()
            )]
        );
        assert!(!status.adopted && !status.can_adopt && !status.can_restore);
        assert!(status.tools.is_empty());

        let refused = [
            f.setup
                .sync_for_caller(&crate::skill_grow::tfl(&[]), SyncCaller::Person)
                .map(drop),
            f.setup.restore().map(drop),
            f.setup.adoptable_manifest().map(drop),
        ];
        for error in refused {
            let error = error.unwrap_err();
            assert!(storage::saved_rules_unreadable(&error), "{error:#}");
            assert_eq!(error.to_string(), storage::SAVED_RULES_UNREADABLE);
        }
        assert_eq!(tree(f._temp.path()), before);

        // The advice works: with the rulesync folder moved aside, Bring in is
        // offered again and adopts the tools' files as they are now.
        let aside = f._temp.path().join("rulesync-aside");
        fs::rename(&f.setup.data, &aside).unwrap();
        fs::create_dir(&f.setup.data).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&f.setup.data, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let status = f.setup.status().unwrap();
        assert!(
            status.notice_codes.is_empty() && status.can_adopt,
            "{status:?}"
        );
        f.adopt_from_plan();
        assert!(f.setup.status().unwrap().adopted);
        assert!(aside.join("personal.json").exists());
    }

    /// UX-SKILL-32: the unreadable state is logged once until it changes or
    /// clears.
    #[test]
    fn ux_skill_32_log_once_reports_only_changes() {
        use storage::{LogChange, LogOnce};
        let mut log = LogOnce::new();
        assert_eq!(log.observe(None), LogChange::Same);
        assert_eq!(log.observe(Some("a")), LogChange::Started);
        assert_eq!(log.observe(Some("a")), LogChange::Same);
        assert_eq!(log.observe(Some("b")), LogChange::Started);
        assert_eq!(log.observe(None), LogChange::Cleared);
        assert_eq!(log.observe(None), LogChange::Same);
    }

    #[cfg(unix)]
    #[test]
    fn run9_backup_blobs_stay_private_when_reused_and_require_private_directories() {
        use std::os::unix::fs::PermissionsExt as _;
        let f = Fixture::new();
        f.adopt_from_plan();
        let lock = f.setup.lock().unwrap();
        let manifest = f.setup.load().unwrap().unwrap();
        let state_path = f.setup.data.join("personal.json");
        let stored: serde_json::Value =
            serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
        let hash = stored["state"]["backup"][CLAUDE]["bytes"].as_str().unwrap();
        let blobs = f.setup.data.join("personal-blobs");
        let blob = blobs.join(hash);

        fs::set_permissions(&state_path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(f.setup.load().is_err());
        fs::set_permissions(&state_path, fs::Permissions::from_mode(0o600)).unwrap();

        fs::set_permissions(&blob, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(f.setup.load().is_err());

        let alias = f._temp.path().join("outside-blob");
        fs::hard_link(&blob, &alias).unwrap();
        let error = f.setup.save(&manifest).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("hard-linked personal rules file"),
            "{error:#}"
        );
        assert_eq!(
            fs::metadata(&alias).unwrap().permissions().mode() & 0o777,
            0o644
        );
        fs::remove_file(alias).unwrap();

        f.setup.save(&manifest).unwrap();
        assert_eq!(
            fs::metadata(&blob).unwrap().permissions().mode() & 0o777,
            0o600
        );
        for dir in [&blobs, &f.setup.data] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(
                f.setup.load().is_err(),
                "read a backup through exposed directory {dir:?}"
            );
            assert_eq!(
                fs::metadata(dir).unwrap().permissions().mode() & 0o777,
                0o755
            );
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        drop(lock);
        fs::set_permissions(&f.setup.data, fs::Permissions::from_mode(0o755)).unwrap();
        let _lock = f.setup.lock().unwrap();
        assert_eq!(
            fs::metadata(&f.setup.data).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert!(f.setup.load().unwrap().is_some());
    }

    #[test]
    fn run9_status_rejects_an_oversized_managed_file_before_reading() {
        let f = Fixture::new();
        f.adopt_from_plan();
        fs::OpenOptions::new()
            .write(true)
            .open(f.setup.home.join(CODEX))
            .unwrap()
            .set_len(32 * 1024 * 1024 + 1)
            .unwrap();
        assert_eq!(
            f.setup.delivery_status()["codex"].blocked,
            Some("file_too_large")
        );
    }

    #[test]
    fn run9_recovery_reports_one_post_crash_edit_and_restore_changes_nothing() {
        let f = Fixture::new();
        let original = f.text(CLAUDE);
        f.adopt_from_plan();
        {
            let _lock = f.setup.lock().unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            for name in [CODEX, CLAUDE] {
                let path = PathBuf::from(name);
                let record = &manifest.delivered[&path];
                manifest.pending.push(Pending {
                    path,
                    seen: record.delivered.clone(),
                    desired: with_bytes(&record.delivered, b"next release\n".to_vec()),
                    kind: Some(record.kind.clone()),
                    allow_link: false,
                });
            }
            f.setup.save(&manifest).unwrap();
            f.write(CLAUDE, "next release\n");
        }
        f.write(CODEX, "editor saved while the daemon was down\n");
        let receipt = f.setup.restore().unwrap();
        // Recovery settles the write that landed; restore then refuses as a
        // whole, so the other path keeps that delivery until the edit is
        // settled.
        assert!(receipt.written.is_empty(), "{receipt:?}");
        assert_eq!(receipt.blocked.len(), 1, "{receipt:?}");
        assert!(receipt.blocked[0].starts_with(CODEX));
        assert_eq!(f.text(CLAUDE), "next release\n");
        assert_ne!(f.text(CLAUDE), original);
        assert_eq!(f.text(CODEX), "editor saved while the daemon was down\n");
        let manifest = f.setup.load().unwrap().unwrap();
        assert_eq!(manifest.pending.len(), 1);
        assert_eq!(manifest.pending[0].path, Path::new(CODEX));
    }

    #[test]
    fn adoption_replaces_the_codex_header_and_restore_keeps_the_script() {
        let f = Fixture::new();
        let script = ".agents/scripts/sync-codex-agents.sh";
        fs::create_dir(f.setup.home.join(".agents/scripts")).unwrap();
        f.write(script, "#!/bin/sh\n");
        let legacy = format!("<!-- Generated by ~/{script}. Rerun. -->\n{SHARED}Codex only.\n");
        f.write(CODEX, &legacy);
        f.adopt_from_plan();

        let adopted = f.text(CODEX);
        assert!(adopted.starts_with("<!-- Managed by Wenlan."));
        assert!(adopted.ends_with(&format!("{SHARED}Codex only.\n")));
        assert!(!adopted.contains("Generated by"));
        assert!(!f.text(CLAUDE).contains("Managed by Wenlan"));
        assert_eq!(f.text(script), "#!/bin/sh\n");
        assert!(f.sync_with("").proposals.is_empty());
        assert_eq!(f.text(CODEX), adopted);

        f.setup.restore().unwrap();
        assert_eq!(f.text(CODEX), legacy);
        assert_eq!(f.text(script), "#!/bin/sh\n");
    }

    #[test]
    #[cfg(unix)]
    fn codex_delivery_reports_its_link_and_managed_state() {
        let f = Fixture::new();
        let codex = f.setup.home.join(CODEX);
        fs::rename(&codex, f.setup.home.join(".agents/generated.md")).unwrap();
        std::os::unix::fs::symlink("../.agents/generated.md", &codex).unwrap();
        let before = f.setup.delivery_status();
        assert_eq!(before["codex"].path, codex);
        assert_eq!(before["codex"].blocked, Some("symlink_requires_adoption"));
        f.adopt_from_plan();
        let after = f.setup.delivery_status();
        assert!(after["codex"].at.is_some());
        assert_eq!(after["codex"].blocked, None);
        assert!(after["claude-code"].at.is_some());
        f.write(CODEX, "tool edit\n");
        assert_eq!(
            f.setup.delivery_status()["codex"].blocked,
            Some("local_edit_pending")
        );
    }

    #[test]
    fn rulesync_reports_codex_blocked_until_a_render_succeeds() {
        let f = Fixture::new();
        f.adopt_from_plan();
        {
            let root = FileRoot::open_home(&f.setup.home).unwrap();
            let _lock = f.setup.lock().unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            let report = f
                .setup
                .sync_locked(
                    &root,
                    &mut manifest,
                    &crate::skill_grow::tfl(&[]),
                    |target, text| {
                        if target == "codexcli" {
                            bail!("failed to render Codex");
                        }
                        Ok(BTreeMap::from([(
                            PathBuf::from(CLAUDE),
                            text.as_bytes().to_vec(),
                        )]))
                    },
                    fixture_skill_renderer,
                )
                .unwrap();
            assert_block(&report, "failed to render Codex", Code::RenderUnavailable);
        }
        let status = f.setup.delivery_status();
        assert_eq!(status["codex"].blocked, Some("renderer_unavailable"));
        assert!(status["codex"].at.is_none());
        assert!(status["claude-code"].at.is_some());
        assert!(f.sync_with("").blocked.is_empty());
        assert!(f.setup.delivery_status()["codex"].at.is_some());
    }

    #[test]
    fn ux_skill_15_rulesync_adopt_and_restore_exact_bytes_and_links() {
        let f = Fixture::new();
        #[cfg(unix)]
        {
            let codex = f.setup.home.join(CODEX);
            fs::rename(&codex, f.setup.home.join(".agents/generated.md")).unwrap();
            std::os::unix::fs::symlink("../.agents/./generated.md", codex).unwrap();
        }
        let original_claude = f.text(CLAUDE);
        let original_codex = f.text(CODEX);
        let plan = wenlan_core::rulesync_personal::plan_adoption(&f.setup.home).unwrap();
        assert_eq!(plan.files.len(), 2);
        assert!(!f.setup.data.join("personal.json").exists());
        f.adopt_from_plan();
        assert_eq!(f.text(CLAUDE), format!("{SHARED}Claude only.\n"));
        assert_eq!(f.text(CODEX), original_codex);
        assert!(!fs::symlink_metadata(f.setup.home.join(CODEX))
            .unwrap()
            .is_symlink());
        let result = f.setup.restore().unwrap();
        assert!(result.blocked.is_empty(), "{result:?}");
        assert_eq!(f.text(CLAUDE), original_claude);
        assert_eq!(f.text(CODEX), original_codex);
        #[cfg(unix)]
        assert_eq!(
            fs::read_link(f.setup.home.join(CODEX)).unwrap().as_os_str(),
            "../.agents/./generated.md"
        );
    }

    #[test]
    fn rulesync_pulls_back_deletions_for_the_edited_tool_and_retains_appends_for_review() {
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(CODEX, &f.text(CODEX).replace("Second rule.\n", ""));
        let result = f.sync_with("");
        assert_eq!(result.proposals.len(), 1, "{result:?}");
        assert!(result.proposals[0].reason.contains("Kept for this tool"));
        assert!(f.text(CLAUDE).contains("Second rule."));
        assert!(!f.text(CODEX).contains("Second rule."));
        let mut changed = f.text(CODEX);
        changed.push_str("Tool appended this.\n");
        f.write(CODEX, &changed);
        let result = f.sync_with("");
        assert_eq!(result.proposals.len(), 1, "{result:?}");
        assert!(result.proposals[0].diff.contains("+Tool appended this."));
        assert!(!f.text(CLAUDE).contains("Tool appended this."));
        assert_eq!(f.text(CODEX), changed);
    }

    #[test]
    fn rulesync_competing_edits_to_the_same_line_form_one_card() {
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(
            CODEX,
            &f.text(CODEX).replace("One rule.", "Codex's wording."),
        );
        f.write(
            CLAUDE,
            &f.text(CLAUDE).replace("One rule.", "Claude's wording."),
        );
        let result = f.sync_with("");
        assert_eq!(result.proposals.len(), 1, "{result:?}");
        assert_eq!(result.proposals[0].files, [CLAUDE, CODEX]);
        assert_eq!(result.proposals[0].reason_code, Some(Code::CompetingRules));
        assert!(f.text(CODEX).contains("Codex's wording."));
        assert!(f.text(CLAUDE).contains("Claude's wording."));
    }

    #[test]
    fn rulesync_all_tools_review_replaces_both_competing_edits() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let codex = f.text(CODEX).replace("One rule.", "Codex's wording.");
        let claude = f.text(CLAUDE).replace("One rule.", "Claude's wording.");
        f.write(CODEX, &codex);
        f.write(CLAUDE, &claude);
        let proposed = f.sync_with("");
        assert_eq!(proposed.proposals.len(), 1, "{proposed:?}");
        assert_eq!(proposed.proposals[0].files, [CLAUDE, CODEX]);

        let mut decision = PullbackDecision {
            id: proposed.proposals[0].id.clone(),
            action: PullbackAction::AllTools,
            file: None,
        };
        let error = f
            .setup
            .review_using(&decision, |_, _| panic!("review had no chosen edit"))
            .unwrap_err();
        assert!(error.to_string().contains("choose a file"));
        assert_eq!(f.text(CODEX), codex);
        assert_eq!(f.text(CLAUDE), claude);

        decision.file = Some(CLAUDE.into());
        let reviewed = f
            .setup
            .review_using(&decision, |root, manifest| f.sync_review(root, manifest))
            .unwrap();
        assert!(reviewed.blocked.is_empty(), "{reviewed:?}");
        assert!(reviewed.proposals.is_empty(), "{reviewed:?}");
        assert_eq!(f.text(CLAUDE), claude);
        assert_eq!(
            f.text(CODEX),
            codex.replace("Codex's wording.", "Claude's wording.")
        );
        let state = f.setup.load().unwrap().unwrap();
        assert!(state.master.overrides.is_empty());
        assert!(state.scope_reviews.is_empty());
        assert!(f.sync_with("").written.is_empty());
    }

    #[test]
    fn rulesync_all_tools_review_preserves_an_edit_after_the_decision() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let claude = f.text(CLAUDE).replace("One rule.", "Claude's wording.");
        let codex = f.text(CODEX).replace("One rule.", "Codex's wording.");
        f.write(CLAUDE, &claude);
        f.write(CODEX, &codex);
        let proposed = f.sync_with("");
        assert_eq!(proposed.proposals.len(), 1, "{proposed:?}");
        let decision = PullbackDecision {
            id: proposed.proposals[0].id.clone(),
            action: PullbackAction::AllTools,
            file: Some(CLAUDE.into()),
        };
        let newer = codex.replace("Codex's wording.", "Edited during review.");
        let reviewed = f
            .setup
            .review_using(&decision, |root, manifest| {
                f.write(CODEX, &newer);
                f.sync_review(root, manifest)
            })
            .unwrap();
        assert_eq!(f.text(CODEX), newer);
        assert_eq!(f.text(CLAUDE), claude);
        assert_eq!(reviewed.proposals.len(), 1, "{reviewed:?}");
        assert_eq!(reviewed.proposals[0].files, [CODEX]);
        assert_ne!(reviewed.proposals[0].id, decision.id);
        assert!(reviewed.proposals[0]
            .diff
            .contains("+Edited during review."));
        assert!(reviewed.blocked.iter().any(|line| line.starts_with(CODEX)));
        assert!(f.setup.load().unwrap().unwrap().master.overrides.is_empty());

        let next = f.sync_with("");
        assert_eq!(next.proposals, reviewed.proposals);
        assert_eq!(f.text(CODEX), newer);
        let dismiss = PullbackDecision {
            id: next.proposals[0].id.clone(),
            action: PullbackAction::Revert,
            file: None,
        };
        let dismissed = f
            .setup
            .review_using(&dismiss, |root, manifest| f.sync_review(root, manifest))
            .unwrap();
        assert!(dismissed.blocked.is_empty(), "{dismissed:?}");
        assert!(dismissed.proposals.is_empty(), "{dismissed:?}");
        assert_eq!(
            f.text(CODEX),
            codex.replace("Codex's wording.", "Claude's wording.")
        );
    }

    #[test]
    fn rulesync_tool_only_review_leaves_the_other_proposal_pending() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let claude = f.text(CLAUDE).replace("One rule.", "Claude's wording.");
        let codex = format!(
            "{}New rule for Codex.\n",
            f.text(CODEX).replace("One rule.", "Codex's wording.")
        );
        f.write(CLAUDE, &claude);
        f.write(CODEX, &codex);
        let proposed = f.sync_with("");
        assert_eq!(proposed.proposals.len(), 1, "{proposed:?}");
        assert_eq!(proposed.proposals[0].files, [CLAUDE, CODEX]);
        let decision = PullbackDecision {
            id: proposed.proposals[0].id.clone(),
            action: PullbackAction::ToolOnly,
            file: Some(CLAUDE.into()),
        };
        let reviewed = f
            .setup
            .review_using(&decision, |root, manifest| f.sync_review(root, manifest))
            .unwrap();
        assert_eq!(reviewed.proposals.len(), 1, "{reviewed:?}");
        assert_eq!(reviewed.proposals[0].files, [CODEX]);
        assert_eq!(f.text(CLAUDE), claude);
        assert_eq!(f.text(CODEX), codex);
        let state = f.setup.load().unwrap().unwrap();
        assert_eq!(state.master.shared, SHARED);
        // Claude's file changed a shared line, so it keeps its own version.
        assert!(state.master.overrides.is_empty());
        assert!(state.master.kept_own_rule_files.contains("claudecode"));
        assert!(!state.delivered.contains_key(Path::new(CLAUDE)));
    }

    #[test]
    fn ux_skill_56_cleanup_leaves_kept_own_and_unenrolled_tool_rules_alone() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let mut manifest = f.setup.load().unwrap().unwrap();
        manifest.master.shared = "- Repeat this.\n".into();
        manifest
            .master
            .overlays
            .insert("claudecode".into(), "- Repeat this.\n".into());
        manifest
            .master
            .overlays
            .insert("codexcli".into(), "- Repeat this.\n".into());
        manifest
            .master
            .kept_own_rule_files
            .insert("claudecode".into());
        manifest
            .master
            .unenrolled_overlays
            .insert("codexcli".into());
        f.setup
            .cleanup_repeated_shared_lines(&mut manifest)
            .unwrap();
        assert_eq!(manifest.master.overlays["claudecode"], "- Repeat this.\n");
        assert_eq!(manifest.master.overlays["codexcli"], "- Repeat this.\n");
    }

    #[test]
    fn rulesync_pin_output_changes_are_never_pulled_back_as_user_edits() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let result = f.sync_with("# New renderer preamble\n\n");
        assert_eq!(result.written.len(), 2);
        assert!(result.proposals.is_empty());
        let result = f.sync_with("# New renderer preamble\n\n");
        assert!(result.proposals.is_empty());
        assert!(result.written.is_empty());
        let state = f.setup.load().unwrap().unwrap();
        assert_eq!(state.master.shared, SHARED);
        assert!(state.master.overrides.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_linked_skill_keeps_original_subset_and_restore_shape() {
        let f = Fixture::new();
        let home = &f.setup.home;
        for path in [
            ".agents/skills/shared",
            ".claude/skills",
            ".codex/skills/handmade",
        ] {
            fs::create_dir_all(home.join(path)).unwrap();
        }
        let original = "---\nname: shared\ndescription: fixture\n---\nMy skill.\n";
        let handmade = "---\nname: handmade\ndescription: Handmade skill\n---\nHandmade\n";
        fs::write(home.join(".agents/skills/shared/SKILL.md"), original).unwrap();
        fs::write(home.join(".codex/skills/handmade/SKILL.md"), handmade).unwrap();
        let link = "../../.agents/skills/shared";
        std::os::unix::fs::symlink(link, home.join(".claude/skills/shared")).unwrap();
        f.adopt_from_plan();
        assert!(home.join(".claude/skills/shared/SKILL.md").is_file());
        assert!(!fs::symlink_metadata(home.join(".claude/skills/shared"))
            .unwrap()
            .is_symlink());
        assert!(!home.join(".codex/skills/shared").exists());
        assert_eq!(f.text(".codex/skills/handmade/SKILL.md"), handmade);
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(
            fs::read_link(home.join(".claude/skills/shared"))
                .unwrap()
                .as_os_str(),
            link
        );
        assert_eq!(f.text(".agents/skills/shared/SKILL.md"), original);
        assert_eq!(f.text(".codex/skills/handmade/SKILL.md"), handmade);
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_confirmed_adoption_writes_previewed_files_and_links() {
        use std::os::unix::fs::symlink;
        let f = Fixture::new();
        let home = &f.setup.home;
        let source = home.join(".agents/skills/example");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(home.join(".codex/skills")).unwrap();
        fs::write(
            source.join("SKILL.md"),
            "---\nname: example\ndescription: Fixture\n---\nInstructions.\n",
        )
        .unwrap();
        let link = home.join(".codex/skills/example");
        symlink("../../.agents/skills/example", &link).unwrap();
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        let request = AdoptRequest {
            token: plan.token.clone(),
            home: Some(home.clone()),
            confirmed_plan_id: Some(plan.plan_id.clone()),
        };
        validate_confirmed_adoption(&request, &plan).unwrap();
        let report = f
            .setup
            .adopt_using(
                &request.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        assert!(report.blocked.is_empty(), "{report:?}");
        assert!(!fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(fs::read_to_string(link.join("SKILL.md"))
            .unwrap()
            .contains("Instructions."));
        assert!(f.setup.data.join("personal.json").exists());
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_ai_adoption_requires_the_current_confirmed_plan() {
        use std::os::unix::fs::symlink;
        let f = Fixture::new();
        let home = &f.setup.home;
        let source = home.join(".agents/skills/example");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(home.join(".codex/skills")).unwrap();
        let skill = source.join("SKILL.md");
        fs::write(
            &skill,
            "---\nname: example\ndescription: Fixture\n---\nOld.\n",
        )
        .unwrap();
        let link = home.join(".codex/skills/example");
        let link_target = "../../.agents/skills/example";
        symlink(link_target, &link).unwrap();
        let preview = || {
            f.setup
                .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
                .unwrap()
        };
        let plan = preview();
        let mut request = AdoptRequest {
            token: plan.token.clone(),
            home: Some(home.clone()),
            confirmed_plan_id: None,
        };
        assert!(validate_confirmed_adoption(&request, &plan).is_err());
        request.confirmed_plan_id = Some("wrong".into());
        assert!(validate_confirmed_adoption(&request, &plan).is_err());
        request.confirmed_plan_id = Some(plan.plan_id.clone());
        assert!(validate_confirmed_adoption(&request, &plan).is_ok());
        let changed = "---\nname: example\ndescription: Fixture\n---\nChanged.\n";
        let before_rules = fs::read(home.join(CODEX)).unwrap();
        fs::write(&skill, changed).unwrap();
        let fresh = preview();
        assert!(validate_confirmed_adoption(&request, &fresh).is_err());
        assert_eq!(fs::read(&skill).unwrap(), changed.as_bytes());
        assert_eq!(fs::read(home.join(CODEX)).unwrap(), before_rules);
        assert_eq!(fs::read_link(&link).unwrap(), PathBuf::from(link_target));
        assert!(!f.setup.data.join("personal.json").exists());
    }

    #[test]
    fn rulesync_setup_rejects_unauthenticated_callers() {
        assert!(require_local_person(&HeaderMap::new()).is_err());
    }

    #[tokio::test]
    async fn rulesync_setup_status_requires_a_local_person() {
        use crate::security::BindScope;
        use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE};

        assert!(status(HeaderMap::new()).await.is_err());
        let mut person = HeaderMap::new();
        person.insert(CALLER_HEADER, PERSON_CALLER_VALUE.parse().unwrap());
        assert!(require_local_person_at(&person, BindScope::Loopback).is_ok());
        assert!(require_local_person_at(&person, BindScope::External).is_err());
        assert!(require_local_person_at(&person, BindScope::Unparseable).is_err());
        person.insert("x-agent-name", "cursor".parse().unwrap());
        assert!(require_local_person_at(&person, BindScope::Loopback).is_err());
    }

    #[test]
    fn rulesync_local_rules_access_accepts_authenticated_named_agent() {
        if std::env::var_os("WENLAN_RULESYNC_GUARD_CHILD").is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "rulesync_routes::tests::rulesync_local_rules_access_accepts_authenticated_named_agent"])
                .env("WENLAN_RULESYNC_GUARD_CHILD", "1")
                .env("WENLAN_RULESYNC", "1")
                .env("WENLAN_BIND_ADDR", "127.0.0.1:17917")
                .output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
            return;
        }
        use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE};
        let mut headers = HeaderMap::new();
        headers.insert("x-agent-name", "fixture-agent".parse().unwrap());
        assert!(require_local_rules_access(&headers).is_err());
        headers.insert(CALLER_HEADER, PERSON_CALLER_VALUE.parse().unwrap());
        assert!(require_local_rules_access(&headers).is_ok());
        assert!(require_local_person(&headers).is_err());
    }

    #[test]
    fn rulesync_setup_wire_codes_have_producers_and_three_translations() {
        // The behavioral cases pin diagnoses against their CLI sentences.
        // Also catch any orphaned code, including platform-specific producers.
        let wire = include_str!("../../wenlan-types/src/rulesync.rs");
        let producers = [
            include_str!("rulesync_routes.rs")
                .split("#[cfg(test)]\nmod tests")
                .next()
                .unwrap(),
            include_str!("rulesync_routes/personal_files.rs"),
            include_str!("rulesync_routes/settings.rs"),
            include_str!("rulesync_routes/read_when_needed.rs"),
            include_str!("rulesync_checkout.rs"),
            include_str!("rulesync_skill_routes.rs"),
            include_str!("../../wenlan-core/src/rulesync_adopt.rs"),
            include_str!("../../wenlan-core/src/rulesync_pointed_files.rs"),
            include_str!("../../wenlan-core/src/rulesync_personal.rs"),
            include_str!("../../wenlan-core/src/rulesync_delivery_worktrees.rs"),
        ];
        let messages: Vec<_> = include_str!("../../../app/ui/i18n/resources.ts")
            .split("  rulesSetup: {\n")
            .skip(1)
            .map(|section| {
                section
                    .split_once("    messages: {\n")
                    .unwrap()
                    .1
                    .split_once("\n    },")
                    .unwrap()
                    .0
            })
            .collect();
        assert_eq!(messages.len(), 3);
        let variants = wire
            .split_once("pub enum RulesSetupCode {")
            .unwrap()
            .1
            .split_once('}')
            .unwrap()
            .0;
        for variant in variants
            .lines()
            .map(str::trim)
            .filter_map(|line| line.strip_suffix(','))
        {
            // The formatter recognizes the standard diff marker in the app.
            if !matches!(variant, "Unknown" | "NoFinalNewline") {
                let reference = format!("Code::{variant}");
                assert!(
                    producers.iter().any(|source| source
                        .match_indices(&reference)
                        .any(|(index, _)| !source[index + reference.len()..]
                            .starts_with(|c: char| c.is_ascii_alphanumeric()))),
                    "missing setup producer for {variant}"
                );
            }
            let mut key = String::new();
            for (index, c) in variant.chars().enumerate() {
                if index > 0 && c.is_ascii_uppercase() {
                    key.push('_');
                }
                key.push(c.to_ascii_lowercase());
            }
            let entry = format!("      {key}: ");
            assert!(
                messages
                    .iter()
                    .all(|locale| locale.matches(&entry).count() == 1),
                "{key}"
            );
            let parsed: Code = serde_json::from_value(serde_json::json!(key)).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap(), key);
        }
        let earlier: PullbackCard = serde_json::from_value(serde_json::json!({
            "id": "earlier", "files": [".cursor/rules/wenlan.mdc"], "diff": "", "reason": "Legacy sentence"
        }))
        .unwrap();
        assert_eq!(earlier.reason_code, None);
        let future: Code = serde_json::from_value(serde_json::json!("future_code")).unwrap();
        assert_eq!(future, Code::Unknown);
    }

    #[test]
    fn rulesync_setup_review_localizes_empty_files_and_skip_reasons() {
        let f = Fixture::new();
        let command = ".claude/commands/check.md";
        fs::create_dir(f.setup.home.join(".claude/commands")).unwrap();
        f.write(command, "");
        f.adopt_from_plan();

        fs::remove_file(f.setup.home.join(command)).unwrap();
        let card = pullback_file(&f.sync_with(""), command);
        assert_eq!(card.diff, "Remove the empty file.");
        assert_eq!(card.diff_codes, [Code::RemoveEmpty]);
        let preview = preview_choice(&f, &card, PullbackAction::AllTools, None);
        assert_plan_code(&preview, Code::KeepRemoval, Some("Claude Code"));
        assert_plan_code(&preview, Code::SkipNoCopy, Some("Codex"));
        assert_plan_code(&preview, Code::PersonalOnly, None);
        review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();

        f.write(command, "");
        let card = pullback_file(&f.sync_with(""), command);
        assert_eq!(card.diff, "Create an empty file.");
        assert_eq!(card.diff_codes, [Code::CreateEmpty]);
    }

    /// The daemon's diffs carry no context lines, so a cut of a command's
    /// first lines and a deleted command both read "@@ -1,N +0,0 @@". Only
    /// the file being gone marks a card `removed`.
    #[test]
    fn rulesync_setup_review_marks_a_deleted_command_removed_and_a_cut_one_not() {
        let f = Fixture::new();
        let command = ".claude/commands/standup.md";
        fs::create_dir(f.setup.home.join(".claude/commands")).unwrap();
        let body: String = (1..=40).map(|line| format!("Step {line}.\n")).collect();
        f.write(command, &body);
        f.adopt_from_plan();

        // Cut the first three of forty lines: a change, not a deletion.
        f.write(
            command,
            &body
                .lines()
                .skip(3)
                .map(|line| format!("{line}\n"))
                .collect::<String>(),
        );
        let cut = pullback_file(&f.sync_with(""), command);
        assert!(cut.diff.contains("@@ -1,3 +0,0 @@"), "{}", cut.diff);
        assert!(cut.removed.is_empty(), "{cut:?}");
        review_file(&f, &cut, PullbackAction::Revert, None).unwrap();
        assert_eq!(
            fs::read_to_string(f.setup.home.join(command)).unwrap(),
            body
        );

        // Delete it: the card says so.
        fs::remove_file(f.setup.home.join(command)).unwrap();
        let deleted = pullback_file(&f.sync_with(""), command);
        assert_eq!(deleted.removed.len(), 1);
        assert_eq!(slashes(&deleted.removed[0]), command, "{deleted:?}");
        let wire = serde_json::to_value(&deleted).unwrap();
        assert_eq!(wire["removed"], serde_json::json!(deleted.removed));
        let older: PullbackCard = serde_json::from_value(serde_json::json!({
            "id": "c", "files": [command], "diff": "", "reason": ""
        }))
        .unwrap();
        assert!(older.removed.is_empty());
    }

    #[test]
    fn rulesync_setup_refusals_identify_the_failing_rule_delivery_step() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let root = FileRoot::open_home(&f.setup.home).unwrap();
        let _lock = f.setup.lock().unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let report = f
            .setup
            .sync_locked(
                &root,
                &mut manifest,
                &crate::skill_grow::tfl(&[]),
                |_, _| Ok(BTreeMap::new()),
                fixture_skill_renderer,
            )
            .unwrap();
        assert_block(&report, "did not render this file", Code::RenderMissing);
        fs::write(f.setup.home.join(CODEX), [0xff]).unwrap();
        let report = f
            .setup
            .sync_locked(
                &root,
                &mut manifest,
                &crate::skill_grow::tfl(&[]),
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        assert_block(&report, "not UTF-8", Code::RuleEncoding);
    }

    #[test]
    fn ux_skill_22_bring_in_keeps_tool_sync_on_only_with_something_to_restore() {
        for (can_restore, was_started, went_through, on) in [
            (false, false, false, false), // the first one refused
            (true, false, true, true),    // the first one went through
            (true, false, false, true),   // the first one stopped partway
            (true, true, true, true),     // a later one went through
            (true, true, false, false),   // a later one refused
        ] {
            assert_eq!(
                SwitchedOnToAdopt::keeps_on(can_restore, was_started, went_through),
                on
            );
        }
    }

    #[test]
    fn rulesync_setup_status_is_read_only_and_reports_both_review_kinds() {
        let f = Fixture::new();
        // Off and never brought in, Bring in is offered; nothing is written.
        let off = || {
            setup_status(false, true, || {
                Ok(Setup::new(f.setup.home.clone(), f.setup.data.clone()))
            })
            .unwrap()
        };
        assert_eq!(
            off(),
            RulesSetupStatus {
                can_adopt: true,
                ..Default::default()
            }
        );
        let no_home = setup_status(false, true, || anyhow::bail!("no tool home")).unwrap();
        assert_eq!(no_home, RulesSetupStatus::default());
        let initial = f.setup.status().unwrap();
        assert!(initial.enabled);
        assert!(!initial.adopted && !initial.can_restore);
        assert!(fs::read_dir(&f.setup.data).unwrap().next().is_none());
        let public_status = setup_status(true, true, || {
            Ok(Setup::new(f.setup.home.clone(), f.setup.data.clone()))
        })
        .unwrap();
        assert!(public_status.enabled && !public_status.adopted);
        assert!(fs::read_dir(&f.setup.data).unwrap().next().is_none());

        let command = ".claude/commands/check.md";
        fs::create_dir(f.setup.home.join(".claude/commands")).unwrap();
        f.write(command, "Check the result.\n");
        f.adopt_from_plan();
        assert!(f.setup.status().unwrap().in_sync);
        let local_rule = f.text(CODEX).replace("Second rule.\n", "");
        f.write(CODEX, &local_rule);
        let unsynced = f.setup.status().unwrap();
        assert!(!unsynced.in_sync && unsynced.proposals.is_empty());
        let report = f.sync_with("");
        assert_eq!(report.proposals[0].kind, PullbackKind::Scope);
        assert_eq!(report.proposals[0].reason_code, Some(Code::ScopeEdit));
        for (action, code) in [
            (PullbackAction::ToolOnly, Code::KeepRule),
            (PullbackAction::AllTools, Code::ShareRule),
        ] {
            assert_plan_code(
                &preview_choice(&f, &report.proposals[0], action, None),
                code,
                None,
            );
        }

        // Emulate a scope card saved before the wire field existed.
        let mut manifest = f.setup.load().unwrap().unwrap();
        for scope in manifest.scope_reviews.values_mut() {
            scope.card.kind = PullbackKind::default();
            scope.card.reason_code = None;
        }
        f.setup.save(&manifest).unwrap();
        f.write(command, "Double-check the result.\n");
        let stored = fs::read(f.setup.data.join("personal.json")).unwrap();
        let saves = MANIFEST_SAVES.with(std::cell::Cell::get);
        let status = f.setup.status().unwrap();
        assert!(status.enabled && status.adopted && status.can_restore && !status.in_sync);
        assert_eq!(status.proposals.len(), 2);
        let scope = pullback_file(&report, CODEX);
        assert!(status.proposals.contains(&scope));
        let conflict = status
            .proposals
            .iter()
            .find(|card| card.kind == PullbackKind::Conflict)
            .unwrap();
        assert_eq!(conflict.files.len(), 1);
        assert_eq!(conflict.reason_code, Some(Code::PersonalFileEdit));
        assert_plan_code(
            &preview_choice(&f, conflict, PullbackAction::Revert, None),
            Code::RestoreReview,
            None,
        );
        assert_eq!(Path::new(&conflict.files[0]), Path::new(command));
        assert!(conflict.diff.contains("+Double-check the result."));
        assert_eq!(status.review_tools[&scope.files[0]].id, "codex");
        assert_eq!(status.review_tools[&conflict.files[0]].id, "claude-code");
        assert_eq!(MANIFEST_SAVES.with(std::cell::Cell::get), saves);
        assert_eq!(
            fs::read(f.setup.data.join("personal.json")).unwrap(),
            stored
        );
        assert_eq!(f.text(CODEX), local_rule);
        assert_eq!(f.text(command), "Double-check the result.\n");
        assert_eq!(f.text(".agents/AGENTS.md"), SHARED);
    }

    #[test]
    fn rulesync_system_entry_cleans_interrupted_settings_temp_and_keeps_its_receipt() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let lock = f.setup.lock().unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let temp = key_shares::begin_write(
            &f.setup,
            &mut manifest,
            Path::new(".claude.json"),
            Vec::new(),
            &Snapshot::Absent,
        )
        .unwrap();
        fs::write(f.setup.home.join(&temp), b"interrupted temp").unwrap();
        drop(lock);

        Setup::new_with_entry_recovery(f.setup.home.clone(), f.setup.data.clone()).unwrap();
        assert!(!f.setup.home.join(&temp).exists());
        let saved = f.setup.load().unwrap().unwrap();
        assert_eq!(saved.keys.writes.len(), 1, "keep the receipt for review");
        assert_eq!(saved.keys.writes[0].temp, temp);
    }

    #[test]
    fn rulesync_system_entry_does_not_create_state_without_a_manifest() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let data = temp.path().join("rulesync");
        fs::create_dir_all(home.join(".agents")).unwrap();

        Setup::new_with_entry_recovery(home, data.clone()).unwrap();

        assert!(!data.exists(), "empty rules state should stay absent");
    }

    #[test]
    fn rulesync_setup_rules_only_restore_leaves_mixed_backups_untouched() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let path = PathBuf::from(".claude/settings.json");
        let settings = r#"{"mcpServers":{}}"#;
        f.write(path.to_str().unwrap(), settings);
        manifest.backup.insert(path.clone(), Snapshot::Absent);
        manifest.delivered.insert(
            path.clone(),
            Delivery {
                kind: Kind::Settings,
                delivered: Snapshot::file(settings.as_bytes().to_vec()),
                observed: None,
                reviewed: false,
                at: 1,
                rule_revision: None,
            },
        );
        f.setup.save(&manifest).unwrap();
        let before = fs::read(f.setup.data.join("personal.json")).unwrap();
        let status = f.setup.status().unwrap();
        assert!(status.adopted && status.can_restore);
        let result = f.setup.restore_with_options(RestoreOptions {
            rules_and_skills_only: true,
        });
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("backup includes AI tool settings"));
        assert_eq!(
            fs::read(f.setup.data.join("personal.json")).unwrap(),
            before
        );
        assert_eq!(f.text(path.to_str().unwrap()), settings);
    }

    #[test]
    fn ux_skill_24_legacy_source_followers_keep_their_rules_and_get_one_status_notice() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let mut old = f.setup.load().unwrap().unwrap();
        let saved_shared = old.master.shared.clone();
        let saved_overlays = old.master.overlays.clone();
        old.legacy_source_following = true;
        let source_path = PathBuf::from(SHARED_RULES);
        let source_before = Snapshot::file(saved_shared.as_bytes().to_vec());
        old.backup
            .insert(source_path.clone(), source_before.clone());
        old.pending.push(Pending {
            path: source_path.clone(),
            seen: source_before,
            desired: Snapshot::file(b"An old source write that never landed.\n".to_vec()),
            kind: Some(Kind::SharedRuleSource),
            allow_link: false,
        });
        f.setup.save(&old).unwrap();
        // The released manifest had no separate following flag.
        let manifest_path = f.setup.data.join(storage::MANIFEST);
        let mut state: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        state["state"]
            .as_object_mut()
            .unwrap()
            .remove("shared_source_following");
        fs::write(&manifest_path, serde_json::to_vec(&state).unwrap()).unwrap();
        f.write(SHARED_RULES, "External edit from before the upgrade.\n");
        let tools = [f.text(CLAUDE), f.text(CODEX)];
        assert!(!f
            .setup
            .status()
            .unwrap()
            .notes
            .iter()
            .any(|note| note == RULE_IMPORT_NOTICE));

        let sync = f
            .setup
            .sync_for_caller(&crate::skill_grow::tfl(&[]), SyncCaller::Person)
            .unwrap();
        assert!(
            sync.written.is_empty() && sync.blocked.is_empty(),
            "{sync:?}"
        );
        let migrated = f.setup.load().unwrap().unwrap();
        assert!(!migrated.legacy_source_following);
        assert!(!migrated.backup.contains_key(&source_path));
        assert!(migrated.pending.is_empty());
        assert_eq!(migrated.master.shared, saved_shared);
        assert_eq!(migrated.master.overlays, saved_overlays);
        assert_eq!(migrated.personal_rule_history, old.personal_rule_history);
        assert_eq!([f.text(CLAUDE), f.text(CODEX)], tools);
        assert_eq!(
            f.text(SHARED_RULES),
            "External edit from before the upgrade.\n"
        );
        assert!(
            !f.setup
                .status_for_caller(false)
                .unwrap()
                .rule_import_finished
        );
        assert_eq!(
            f.setup
                .status()
                .unwrap()
                .notes
                .iter()
                .filter(|note| *note == RULE_IMPORT_NOTICE)
                .count(),
            1
        );
        assert!(!f
            .setup
            .status()
            .unwrap()
            .notes
            .iter()
            .any(|note| note == RULE_IMPORT_NOTICE));
        assert!(f.sync_with("").written.is_empty());
        assert!(!f
            .setup
            .status()
            .unwrap()
            .notes
            .iter()
            .any(|note| note == RULE_IMPORT_NOTICE));
    }

    #[test]
    fn ready_fetches_the_pinned_binary_before_rendering() {
        let data = tempfile::tempdir().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope",
            );
        });
        let error = temp_env::with_vars(
            [
                ("WENLAN_RULESYNC_BINARY", None::<&str>),
                ("WENLAN_RULESYNC_DOWNLOAD_BASE", Some(base.as_str())),
            ],
            || {
                Setup::new(data.path().join("home"), data.path().join("rulesync"))
                    .ready()
                    .err()
                    .map(|error| format!("{error:#}"))
            },
        );
        let error = error.expect("a download that fails its checksum is refused");
        assert!(error.contains("WENLAN_RULESYNC_BINARY"), "{error}");
        let name = rulesync_renderer::pinned_binary_name().unwrap();
        assert!(!data.path().join("rulesync").join(name).exists());
    }
}
