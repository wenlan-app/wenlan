// SPDX-License-Identifier: Apache-2.0
//! One local queue for the existing personal setup reviews.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

use anyhow::{ensure, Context, Result};
use axum::{extract::State, http::HeaderMap, Json};
use tokio::sync::Mutex;
use wenlan_core::{
    rulesync_adopt::AdoptedSkill,
    rulesync_personal::{enabled, fingerprint},
    skill_registry::{self, Endpoints, ReqwestFetch},
};
use wenlan_types::{
    rulesync::{
        AdoptedSkillUpdate, DismissSkillUpdate, PullbackAction, PullbackKind, RulesReviewContent,
        RulesReviewItem, RulesReviewList, RulesSetupCode, SkillUpdateStatus, SkillUpstream,
    },
    rulesync_skill::{SavedSkillScope, SkillProposal, SkillProposalOrigin},
};

use super::{
    require_local_rules_access, require_personal_rules_writer, tool_label, Setup, PERSONAL_TARGETS,
};
#[cfg(test)]
use crate::rulesync_apply::FileRoot;
use crate::{error::ServerError, rulesync_registry, rulesync_settings_routes, state::SharedState};

/// One skill's row from a look, and whether its source could not be reached.
type Look = (AdoptedSkillUpdate, bool);

struct Checked {
    source: String,
    /// When the next look is due.
    until: Instant,
    rows: Vec<AdoptedSkillUpdate>,
    /// Looks in a row that could not reach some skill's source.
    unreached: u32,
}

impl Checked {
    /// A new version is not urgent, and each look costs requests that GitHub
    /// counts against the computer's hourly allowance.
    const EVERY: Duration = Duration::from_secs(60 * 60);
    /// After a look that could not reach a source: the first wait, doubled
    /// for each such look in a row, up to `EVERY`.
    const AGAIN: Duration = Duration::from_secs(5 * 60);

    fn lasts(unreached: u32) -> Duration {
        match unreached {
            0 => Self::EVERY,
            times => Self::AGAIN
                .saturating_mul(1 << (times - 1).min(8))
                .min(Self::EVERY),
        }
    }
}

/// What the looks for new skill versions found, and the one look in flight.
#[derive(Default)]
struct Checks {
    found: Mutex<Option<Checked>>,
    /// One look at the network at a time; readers of `found` never wait for it.
    looking: Mutex<()>,
    looked: tokio::sync::Notify,
}

static CHECKS: LazyLock<Arc<Checks>> = LazyLock::new(Arc::default);
/// How long the review list waits for a look when it has nothing to show yet.
const LIST_WAITS: Duration = Duration::from_secs(3);

/// A look that could not reach a skill's source says nothing about it, so
/// the offer the last look found for that skill stays. Rows of one setup are
/// in the same order in every look.
fn keeping_offers(
    previous: Option<Vec<AdoptedSkillUpdate>>,
    looks: Vec<Look>,
) -> Vec<AdoptedSkillUpdate> {
    let previous = previous.filter(|previous| previous.len() == looks.len());
    looks
        .into_iter()
        .enumerate()
        .map(|(index, (mut row, unreachable))| {
            if let Some(kept) = previous
                .as_ref()
                .map(|previous| &previous[index])
                .filter(|kept| {
                    unreachable
                        && kept.name == row.name
                        && kept.upstream == row.upstream
                        && matches!(kept.status, SkillUpdateStatus::Available { .. })
                })
            {
                row.status = kept.status.clone();
            }
            row
        })
        .collect()
}

impl Checks {
    async fn found(&self, source: &str, fresh: bool) -> Option<Vec<AdoptedSkillUpdate>> {
        self.found
            .lock()
            .await
            .as_ref()
            .filter(|found| found.source == source && (!fresh || Instant::now() < found.until))
            .map(|found| found.rows.clone())
    }

    /// Look once, unless another look for this setup just finished.
    async fn look<L>(&self, source: &str, look: impl FnOnce() -> L) -> Vec<AdoptedSkillUpdate>
    where
        L: std::future::Future<Output = Vec<Look>>,
    {
        let _one = self.looking.lock().await;
        if let Some(rows) = self.found(source, true).await {
            return rows;
        }
        let looks = look().await;
        let unreached = looks.iter().any(|(_, unreachable)| *unreachable);
        let mut found = self.found.lock().await;
        let previous = found.take().filter(|previous| previous.source == source);
        let unreached = match (&previous, unreached) {
            (_, false) => 0,
            (Some(previous), true) => previous.unreached.saturating_add(1),
            (None, true) => 1,
        };
        let rows = keeping_offers(previous.map(|previous| previous.rows), looks);
        *found = Some(Checked {
            source: source.to_owned(),
            until: Instant::now() + Checked::lasts(unreached),
            rows: rows.clone(),
            unreached,
        });
        drop(found);
        self.looked.notify_waiters();
        rows
    }

    /// For a step that acts on an offer: it waits for the look.
    async fn waited<L>(&self, source: &str, look: impl FnOnce() -> L) -> Vec<AdoptedSkillUpdate>
    where
        L: std::future::Future<Output = Vec<Look>>,
    {
        match self.found(source, true).await {
            Some(rows) => rows,
            None => self.look(source, look).await,
        }
    }

    /// For the review list. A slow or hanging network must not hold the
    /// list: it answers at once with what an earlier look found, and only
    /// when there is nothing yet does it wait, up to `limit`, for the look
    /// it started. The look goes on for the next read.
    async fn for_list<L>(
        self: &Arc<Self>,
        source: &str,
        limit: Duration,
        look: impl FnOnce() -> L + Send + 'static,
    ) -> Vec<AdoptedSkillUpdate>
    where
        L: std::future::Future<Output = Vec<Look>> + Send + 'static,
    {
        if let Some(rows) = self.found(source, true).await {
            return rows;
        }
        let looked = self.looked.notified();
        tokio::pin!(looked);
        looked.as_mut().enable();
        // A look already in flight is not started a second time.
        if self.looking.try_lock().is_ok() {
            let (checks, source) = (Arc::clone(self), source.to_owned());
            tokio::spawn(async move { checks.look(&source, look).await });
        }
        if let Some(rows) = self.found(source, false).await {
            return rows;
        }
        let _ = tokio::time::timeout(limit, looked).await;
        self.found(source, false).await.unwrap_or_default()
    }
}

fn network_look(
    home: &Path,
    skills: &[AdoptedSkill],
) -> impl FnOnce() -> futures::future::BoxFuture<'static, Vec<Look>> + Send + 'static {
    let (home, skills) = (home.to_owned(), skills.to_vec());
    move || {
        Box::pin(async move {
            match ReqwestFetch::new() {
                Ok(http) => {
                    skill_registry::adopted_update_looks(
                        &http,
                        &Endpoints::default(),
                        &home,
                        &skills,
                    )
                    .await
                }
                Err(error) => {
                    // Nothing was asked, so nothing is known: every skill
                    // keeps its offer and the look is tried again soon.
                    tracing::warn!(%error, "The check for new skill versions could not start");
                    skills
                        .iter()
                        .filter_map(|skill| {
                            Some((
                                AdoptedSkillUpdate {
                                    name: skill.name.clone(),
                                    upstream: skill.upstream.clone()?,
                                    status: SkillUpdateStatus::Unavailable {
                                        reason: "The check could not start".into(),
                                    },
                                },
                                true,
                            ))
                        })
                        .collect()
                }
            }
        })
    }
}

/// The update check for a step that acts on an offer.
async fn updates(home: &Path, skills: &[AdoptedSkill]) -> Result<Vec<AdoptedSkillUpdate>> {
    if skills.iter().all(|skill| skill.upstream.is_none()) {
        return Ok(Vec::new());
    }
    let source = fingerprint(&(home, skills))?;
    Ok(CHECKS.waited(&source, network_look(home, skills)).await)
}

/// The update check for the review list.
async fn updates_for_list(home: &Path, skills: &[AdoptedSkill]) -> Result<Vec<AdoptedSkillUpdate>> {
    if skills.iter().all(|skill| skill.upstream.is_none()) {
        return Ok(Vec::new());
    }
    let source = fingerprint(&(home, skills))?;
    Ok(CHECKS
        .for_list(&source, LIST_WAITS, network_look(home, skills))
        .await)
}

pub(super) async fn existing_update_check() -> Result<Vec<AdoptedSkillUpdate>, ServerError> {
    let (home, skills, dismissed) = on_disk(|| {
        let setup = Setup::system()?;
        let manifest = setup
            .load_if_present()?
            .filter(|manifest| manifest.adopted)
            .context("Run wenlan rules adopt first")?;
        Ok((
            setup.home,
            manifest.master.skills,
            manifest.dismissed_skill_updates,
        ))
    })
    .await?;
    visible_updates(updates(&home, &skills).await.map_err(conflict)?, &dismissed).map_err(conflict)
}

pub(super) async fn list(
    State(state): State<SharedState>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<super::personal_rules::AlsoQuery>,
) -> Result<Json<RulesReviewList>, ServerError> {
    require_local_rules_access(&headers)?;
    if !enabled() {
        return Ok(Json(RulesReviewList::default()));
    }
    // Wenlan's own offers are made first: a fresh one replaces an older one
    // of its kind, so the list read after it never shows both.
    let offers = match super::require_local_person(&headers) {
        Ok(_) => Some((
            super::personal_rules::merge_preview(&state).await,
            super::personal_rules::heading_drop_preview(&state).await,
        )),
        Err(_) => None,
    };
    // A plain list line a tool added to its own rules file goes to every
    // tool without a question (UX-SKILL-10); the list is read after it.
    if on_disk(|| {
        Ok(enabled()
            && Setup::system().is_ok_and(|setup| super::rule_line_share::may_share(&setup)))
    })
    .await?
    {
        if let Ok(generated) =
            super::personal_rules::tool_lines_within(&state, super::personal_rules::LIBRARY_WAIT)
                .await
        {
            let _ = on_disk(move || Setup::system()?.share_added_rule_lines(&generated)).await;
        }
    }
    let (mut queue, home, skills, dismissed) = on_disk(|| {
        let setup = Setup::system()?;
        let mut queue = local_queue(&setup)?;
        // A plain edit a tool made is sent on without a question
        // (UX-SKILL-44); the list is read again without it.
        if wenlan_core::rulesync_personal::enabled()
            && queue.items.iter().any(super::tool_change::may_send)
            && setup
                .send_tool_changes()
                .unwrap_or_else(|error| {
                    tracing::debug!(%error, "Tool edits stay questions");
                    super::PlainEditsSent::default()
                })
                .answered
        {
            queue = local_queue(&setup)?;
        }
        // So is a plain edit of a skill (UX-SKILL-45).
        if wenlan_core::rulesync_personal::enabled()
            && queue.items.iter().any(|item| {
                matches!(&item.content, RulesReviewContent::SkillProposal { proposal }
                    if rulesync_registry::may_send_edit(proposal))
            })
            && super::skill_update::send_skill_edits(&setup)
                .unwrap_or_else(|error| {
                    tracing::debug!(%error, "Skill edits stay questions");
                    super::PlainEditsSent::default()
                })
                .answered
        {
            queue = local_queue(&setup)?;
        }
        let (skills, dismissed) = setup
            .load_if_present()?
            .filter(|manifest| manifest.adopted)
            .map(|manifest| {
                queue.updated = super::skill_update::updated_lines(&manifest);
                queue.sent = super::tool_change::sent_lines(&manifest);
                queue.applied = super::personal_rules::applied::result_lines(&manifest);
                queue.shared_lines = super::rule_line_share::listed(&setup, &manifest);
                queue.own_permissions = super::personal_settings::own_permission_lines(&manifest);
                (manifest.master.skills, manifest.dismissed_skill_updates)
            })
            .unwrap_or_default();
        queue
            .sent
            .extend(rulesync_registry::sent_edit_lines(&setup.data)?);
        queue.set_aside = rulesync_registry::outdated_skill_lines(&setup.data)?;
        queue.sent.sort_by_key(|line| std::cmp::Reverse(line.at));
        // A skill the person removed, with Undo (UX-SKILL-42). A record
        // Wenlan cannot read hides the lines, not the list.
        queue.removed = setup.removed_lines().unwrap_or_else(|error| {
            tracing::warn!(error = %format!("{error:#}"), "Removed skills not listed");
            Vec::new()
        });
        // One the person deleted by hand in a tool is told once too (UX-SKILL-46).
        match setup.removed_by_hand_lines() {
            Ok(lines) => queue.removed.extend(lines),
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "Skills deleted by hand not listed")
            }
        }
        queue.removed.sort_by_key(|line| std::cmp::Reverse(line.at));
        Ok((queue, setup.home, skills, dismissed))
    })
    .await?;
    let rows = updates_for_list(&home, &skills).await.map_err(conflict)?;
    if super::require_local_person(&headers).is_err() {
        for_an_ai_tool(&mut queue);
    }
    if super::require_local_person(&headers).is_ok() {
        let (merge, heading) = offers.unzip();
        match merge {
            Some(Ok(Some(plan))) if !queue.items.iter().any(|item| item.id == plan.id) => {
                queue.items.insert(0, page_plan_item(plan))
            }
            Some(Err(error)) => tracing::debug!(%error, "Page-rule move preview is unavailable"),
            _ => (),
        }
        match heading {
            Some(Ok(Some(plan))) if !queue.items.iter().any(|item| item.id == plan.id) => {
                queue.items.insert(0, page_plan_item(plan))
            }
            Some(Err(error)) => tracing::debug!(%error, "Heading removal preview is unavailable"),
            _ => (),
        }
    }
    // A version Wenlan can take is taken without a question (UX-SKILL-43);
    // it is listed as a question only once that did not happen. One Wenlan
    // cannot download is updated where it came from, so it asks nothing.
    let mut flowing = Vec::new();
    for update in visible_updates(rows, &dismissed).map_err(conflict)? {
        if !can_update(&update) {
            continue;
        }
        if let Some((_, id)) = update_offer(&update).map_err(conflict)? {
            if !super::skill_update::asked(&id).await {
                flowing.push((id, update));
            } else {
                queue.items.push(skill_update_item(id, update));
            }
        }
    }
    super::skill_update::flow(flowing);
    if !query.with_also {
        without_unshown_steps(&mut queue);
    }
    Ok(Json(queue))
}

/// Undo is the person's: an AI tool is not shown what it cannot answer, nor
/// the notes about suggestions set aside.
pub(super) fn for_an_ai_tool(queue: &mut RulesReviewList) {
    queue.updated.clear();
    queue.sent.clear();
    queue.removed.clear();
    queue.shared_lines.clear();
    queue.set_aside.clear();
    queue.own_permissions.clear();
}

pub(super) fn local_queue(setup: &Setup) -> Result<RulesReviewList> {
    let status = setup.status_for_caller(false)?;
    let mut items = status
        .proposals
        .into_iter()
        .map(|card| {
            // A read-when-needed rule has one text for every tool.
            let mut answers = if card.reason_code == Some(RulesSetupCode::ReadWhenNeededEdit) {
                vec![PullbackAction::AllTools]
            } else if card.reason_code == Some(RulesSetupCode::RuleFileRemoved)
                || !card.files.is_empty()
                    && card
                        .files
                        .iter()
                        .all(|file| card.only_in_its_tool.contains(file))
            {
                // Keep it removed for this tool; `revert` below puts it back.
                // A command, subagent or setting no other tool would get:
                // "all tools" would mean the same, so only that is offered.
                vec![PullbackAction::ToolOnly]
            } else if !card.changes_own_lines.is_empty()
                || !card.files.is_empty()
                    && card
                        .files
                        .iter()
                        .all(|file| card.empties_shared.contains(file))
            {
                // Using it in all tools would share a tool's own lines or
                // remove every shared rule.
                vec![PullbackAction::ToolOnly]
            } else {
                vec![PullbackAction::ToolOnly, PullbackAction::AllTools]
            };
            // A file that would leave Wenlan can also take the shared rules back.
            if !card.cannot_put_back
                && (card.kind == PullbackKind::Conflict || !card.leaves_shared.is_empty())
            {
                answers.push(PullbackAction::Revert);
            }
            RulesReviewItem {
                id: card.id.clone(),
                answers,
                content: RulesReviewContent::ToolEdit { card },
            }
        })
        .collect::<Vec<_>>();
    items.extend(
        super::personal_rules::pending_page_plans(setup)?
            .into_iter()
            .map(page_plan_item),
    );
    let mut tools = status.review_tools;
    let enrolled = setup.enrolled_target_ids()?;
    for proposal in rulesync_registry::pending_skill_reviews(setup, &enrolled)? {
        if let Some(target) = proposal_tool(&proposal)
            .and_then(|tool| PERSONAL_TARGETS.iter().find(|target| target.tool == tool))
        {
            tools.insert(proposal.id.clone(), tool_label(target));
        }
        items.push(skill_review_item(proposal));
    }
    if status.adopted || status.can_restore {
        let root = setup.home_files()?;
        match rulesync_settings_routes::plan_local(setup, &root) {
            Ok(Some(settings)) => {
                items.push(settings_item(settings.response));
            }
            Ok(None) => (),
            Err(error) => items.push(RulesReviewItem {
                id: "settings:blocked".into(),
                answers: Vec::new(),
                content: RulesReviewContent::Settings {
                    plan: wenlan_types::rulesync_settings::SettingsPlan {
                        token: String::new(),
                        files: Vec::new(),
                        notice: Some(format!("{error:#}")),
                    },
                },
            }),
        }
    }
    Ok(RulesReviewList {
        items,
        review_tools: tools,
        updated: Vec::new(),
        shared_lines: Vec::new(),
        sent: Vec::new(),
        set_aside: Vec::new(),
        applied: Vec::new(),
        removed: Vec::new(),
        own_permissions: Vec::new(),
    })
}

/// Wenlan takes a version it downloaded itself, from a GitHub repository or
/// an npm package. A skill inside the person's own Git checkout is updated
/// there, by them.
fn can_update(update: &AdoptedSkillUpdate) -> bool {
    matches!(
        (&update.upstream, &update.status),
        (
            SkillUpstream::GitHub { checkout: None, .. } | SkillUpstream::Npm { .. },
            SkillUpdateStatus::Available {
                content: Some(_),
                ..
            }
        )
    )
}

fn skill_update_item(id: String, update: AdoptedSkillUpdate) -> RulesReviewItem {
    RulesReviewItem {
        id,
        answers: vec![PullbackAction::Dismiss],
        content: RulesReviewContent::SkillUpdate {
            // Only a version Wenlan can take is listed.
            can_update: true,
            update,
        },
    }
}

fn settings_item(plan: wenlan_types::rulesync_settings::SettingsPlan) -> RulesReviewItem {
    RulesReviewItem {
        id: format!("settings:{}", plan.token),
        answers: vec![PullbackAction::AllTools],
        content: RulesReviewContent::Settings { plan },
    }
}

/// Each plan as a client that does not show "Also does" must see it: the
/// tools its steps would reach are skipped and listed, as before the steps.
/// A plan that cannot apply without its steps is not listed for it.
fn without_unshown_steps(queue: &mut RulesReviewList) {
    queue.items.retain(|item| {
        !matches!(&item.content, RulesReviewContent::PersonalPlan { plan } if plan.needs_steps)
    });
    for item in &mut queue.items {
        if let RulesReviewContent::PersonalPlan { plan } = &mut item.content {
            *plan = plan.without_steps();
        }
    }
}

fn page_plan_item(plan: wenlan_types::personal_rules::PersonalRulePlan) -> RulesReviewItem {
    RulesReviewItem {
        id: plan.id.clone(),
        answers: Vec::new(),
        content: RulesReviewContent::PersonalPlan { plan },
    }
}

pub(super) fn proposal_tool(
    proposal: &SkillProposal,
) -> Option<wenlan_types::rulesync_skill::SavedSkillTool> {
    match (&proposal.origin, proposal.scope) {
        (SkillProposalOrigin::Tool { tool } | SkillProposalOrigin::Delivery { tool }, _) => {
            Some(*tool)
        }
        (_, SavedSkillScope::Tool { tool }) => Some(tool),
        (_, SavedSkillScope::Shared) => None,
    }
}

fn skill_review_item(proposal: SkillProposal) -> RulesReviewItem {
    // Tools that keep their own copy: use the newer one, or keep each own
    // (UX-SKILL-53). Nothing else is offered.
    if proposal.twin.is_some() {
        return RulesReviewItem {
            id: proposal.id.clone(),
            answers: vec![PullbackAction::AllTools, PullbackAction::Dismiss],
            content: RulesReviewContent::SkillProposal { proposal },
        };
    }
    let mut answers = if matches!(proposal.origin, SkillProposalOrigin::Delivery { .. }) {
        Vec::new()
    } else {
        vec![PullbackAction::AllTools]
    };
    if proposal_tool(&proposal).is_some() {
        answers.insert(0, PullbackAction::ToolOnly);
    }
    answers.push(PullbackAction::Dismiss);
    RulesReviewItem {
        id: proposal.id.clone(),
        answers,
        content: RulesReviewContent::SkillProposal { proposal },
    }
}

#[cfg(test)]
pub(super) fn offer_id(update: &AdoptedSkillUpdate) -> Result<String> {
    Ok(update_offer(update)?.context("an offered update")?.1)
}

/// One adopted skill from one source, as a skipped or undone update names it.
pub(super) fn offer_source(name: &str, upstream: &SkillUpstream) -> Result<String> {
    fingerprint(&(name, upstream))
}

fn update_offer(update: &AdoptedSkillUpdate) -> Result<Option<(String, String)>> {
    let SkillUpdateStatus::Available { revision, content } = &update.status else {
        return Ok(None);
    };
    let source = offer_source(&update.name, &update.upstream)?;
    // The same new files are the same offer, whatever commit they are read at.
    let version = content.as_ref().unwrap_or(revision);
    let id = format!("update:{}", fingerprint(&(&source, version))?);
    Ok(Some((source, id)))
}

pub(super) fn visible_updates(
    rows: Vec<AdoptedSkillUpdate>,
    dismissed: &BTreeMap<String, String>,
) -> Result<Vec<AdoptedSkillUpdate>> {
    let mut seen = BTreeSet::new();
    let mut visible = Vec::new();
    for update in rows {
        let hidden = update_offer(&update)?
            .is_some_and(|(source, id)| dismissed.get(&source) == Some(&id) || !seen.insert(id));
        if !hidden {
            visible.push(update);
        }
    }
    Ok(visible)
}

/// The update a review item offers now.
pub(super) async fn offered_update(id: &str) -> Result<AdoptedSkillUpdate, ServerError> {
    existing_update_check()
        .await?
        .into_iter()
        .find(|update| {
            update_offer(update)
                .ok()
                .flatten()
                .is_some_and(|(_, offer)| offer == id)
        })
        .ok_or_else(|| ServerError::Conflict("This skill update is no longer available".into()))
}

/// Look for updates afresh on the next read: a skill just changed version.
pub(super) async fn forget_update_check() {
    *CHECKS.found.lock().await = None;
}

pub(super) async fn dismiss_update(
    headers: HeaderMap,
    Json(request): Json<DismissSkillUpdate>,
) -> Result<Json<()>, ServerError> {
    require_personal_rules_writer(&headers)?;
    if super::rule_line_share::is_shared(&request.id) {
        // Keep the rule, stop naming it: the notice goes, and with it Undo.
        let id = request.id;
        on_disk(move || Setup::system()?.dismiss_shared_rule_lines(&id)).await?;
        return Ok(Json(()));
    }
    let (offer, source) = existing_update_check()
        .await?
        .into_iter()
        .find_map(|update| {
            let (source, id) = update_offer(&update).ok().flatten()?;
            (id == request.id).then_some((update, source))
        })
        .ok_or_else(|| ServerError::Conflict("This skill update is no longer available".into()))?;
    on_disk(move || {
        let setup = Setup::system()?;
        let _lock = setup.lock()?;
        let mut manifest = setup
            .load()?
            .filter(|manifest| manifest.adopted)
            .context("Run wenlan rules adopt first")?;
        ensure!(
            manifest
                .master
                .skills
                .iter()
                .any(|skill| skill.name == offer.name
                    && skill.upstream.as_ref() == Some(&offer.upstream)),
            "The skill changed since review"
        );
        manifest.dismissed_skill_updates.insert(source, request.id);
        setup.save(&manifest)
    })
    .await?;
    Ok(Json(()))
}

fn conflict(error: anyhow::Error) -> ServerError {
    super::personal_rules::server_error(error)
}

async fn on_disk<T: Send + 'static>(
    read: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T, ServerError> {
    tokio::task::spawn_blocking(read)
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map_err(conflict)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rulesync_routes::tests::{Fixture, CODEX};
    use wenlan_types::rulesync::{PullbackDecision, SkillUpstream};

    /// UX-SKILL-40: a client that does not ask for "Also does" is listed the
    /// plan without its steps, with those tools skipped and not affected.
    #[test]
    fn ux_skill_40_review_list_hides_steps_from_a_client_that_does_not_show_them() {
        use wenlan_types::personal_rules::{
            AlsoStep, AlsoStepKind, PersonalRuleLayer, PersonalRulePlan, PersonalRulePlanChange,
        };
        let plan: PersonalRulePlan = serde_json::from_value(serde_json::json!({
            "id": "p1", "expires_at": 0, "proposer": null, "changes": [],
            "blocked_tools": [], "unmanaged_tools": []
        }))
        .unwrap();
        let plan = PersonalRulePlan {
            changes: vec![PersonalRulePlanChange {
                layer: PersonalRuleLayer::Shared,
                before: String::new(),
                after: "A rule.\n".into(),
                diff: "+ A rule.\n".into(),
                affected_tools: vec!["claudecode".into(), "codexcli".into()],
            }],
            also_does: vec![AlsoStep {
                tool: "codexcli".into(),
                kind: AlsoStepKind::PutBackRemovedFile,
                line: "Codex: puts back .codex/AGENTS.md (it was removed outside Wenlan)".into(),
                reason: ".codex/AGENTS.md was removed outside Wenlan.".into(),
                reason_code: None,
                skipped_before: 0,
            }],
            ..plan
        };
        let mut queue = RulesReviewList {
            items: vec![page_plan_item(plan.clone())],
            ..Default::default()
        };
        without_unshown_steps(&mut queue);
        let RulesReviewContent::PersonalPlan { plan: shown } = &queue.items[0].content else {
            panic!("a plan item");
        };
        assert_eq!(*shown, plan.without_steps());
        assert!(shown.also_does.is_empty());
        assert_eq!(shown.skipped_tools[0].tool, "codexcli");
        assert_eq!(shown.changes[0].affected_tools, ["claudecode"]);

        // A plan that cannot apply without its steps is not listed at all.
        let mut queue = RulesReviewList {
            items: vec![page_plan_item(PersonalRulePlan {
                needs_steps: true,
                ..plan
            })],
            ..Default::default()
        };
        without_unshown_steps(&mut queue);
        assert!(queue.items.is_empty(), "{queue:?}");
    }

    #[test]
    fn rulesync_review_lists_only_applicable_rule_answers() {
        let f = Fixture::new();
        let command = ".claude/commands/private.md";
        std::fs::create_dir_all(f.setup.home.join(command).parent().unwrap()).unwrap();
        f.write(command, "Before.\n");
        f.adopt_from_plan();
        f.write(command, "After.\n");
        f.write(
            CODEX,
            &f.text(CODEX).replace("Second rule.", "Edited in Codex."),
        );
        {
            let _lock = f.setup.lock().unwrap();
            let root = FileRoot::open_home(&f.setup.home).unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            f.sync_review(&root, &mut manifest).unwrap();
        }

        let queue = local_queue(&f.setup).unwrap();
        let [scope, conflict] = [PullbackKind::Scope, PullbackKind::Conflict].map(|kind| {
            queue.items.iter().find(|item| {
                matches!(&item.content, RulesReviewContent::ToolEdit { card } if card.kind == kind)
            }).unwrap()
        });
        // The Codex edit changed a shared line, so it can put them back.
        assert_eq!(
            scope.answers,
            [
                PullbackAction::ToolOnly,
                PullbackAction::AllTools,
                PullbackAction::Revert
            ]
        );
        assert_eq!(
            conflict.answers,
            [
                PullbackAction::ToolOnly,
                PullbackAction::AllTools,
                PullbackAction::Revert
            ]
        );
    }

    #[test]
    fn rulesync_settings_changes_wait_in_to_review_without_sync() {
        let f = Fixture::new();
        let before = r#"{"mcpServers":{"shared":{"command":"before"}}}"#;
        f.write(".claude.json", before);
        f.adopt_from_plan();
        f.write(".claude.json", &before.replace("\"before\"", "\"after\""));

        let queue = local_queue(&f.setup).unwrap();
        let item = queue
            .items
            .iter()
            .find(|item| item.id.starts_with("setting-"))
            .unwrap_or_else(|| panic!("settings change missing from To review: {queue:?}"));
        assert_eq!(
            item.answers,
            [
                PullbackAction::ToolOnly,
                PullbackAction::AllTools,
                PullbackAction::Revert
            ]
        );
        let RulesReviewContent::ToolEdit { card } = &item.content else {
            panic!("{item:?}");
        };
        assert!(card.diff.contains("after"), "{card:?}");
        assert_eq!(queue.review_tools[".claude.json"].id, "claude-code");
        assert!(!f.setup.status().unwrap().in_sync);

        let decision = PullbackDecision {
            id: item.id.clone(),
            action: PullbackAction::Revert,
            file: None,
        };
        let preview = f.setup.preview_review(&decision).unwrap();
        assert!(preview.diff.contains("after"), "{preview:?}");
        f.setup
            .review_using(&decision, |root, manifest| f.sync_review(root, manifest))
            .unwrap();
        assert!(f.text(".claude.json").contains("\"before\""));
        assert!(!local_queue(&f.setup)
            .unwrap()
            .items
            .iter()
            .any(|item| item.id.starts_with("setting-")));
    }

    /// `wenlan rules review <id> <answer>` refuses an item with no answers,
    /// so every kind a person can answer must list at least one.
    #[test]
    fn ux_cli_11_every_answerable_review_kind_lists_its_answers() {
        let proposal = |origin, scope| SkillProposal {
            id: "skill-1".into(),
            name: "notes".into(),
            origin,
            scope,
            files: Vec::new(),
            changes: None,
            reaches_tools: Vec::new(),
            also_saved_by: Vec::new(),
            other_versions: Vec::new(),
            from_web: false,
            twin: None,
            hold: None,
            same_in: Vec::new(),
            base_changed: false,
            base_conflict: false,
        };
        assert_eq!(
            skill_review_item(proposal(
                SkillProposalOrigin::Tool {
                    tool: wenlan_types::rulesync_skill::SavedSkillTool::Codex
                },
                SavedSkillScope::Shared
            ))
            .answers,
            [
                PullbackAction::ToolOnly,
                PullbackAction::AllTools,
                PullbackAction::Dismiss
            ]
        );
        assert_eq!(
            skill_review_item(proposal(
                SkillProposalOrigin::Agent {
                    agent: "fixture-agent".into()
                },
                SavedSkillScope::Shared
            ))
            .answers,
            [PullbackAction::AllTools, PullbackAction::Dismiss]
        );
        let update = AdoptedSkillUpdate {
            name: "notes".into(),
            upstream: SkillUpstream::Npm {
                package: "notes".into(),
                version: "1.0.0".into(),
                directory: String::new(),
            },
            status: SkillUpdateStatus::Available {
                revision: "2.0.0".into(),
                content: None,
            },
        };
        assert_eq!(
            skill_update_item("update-1".into(), update).answers,
            [PullbackAction::Dismiss]
        );
        let settings = settings_item(wenlan_types::rulesync_settings::SettingsPlan {
            token: "t1".into(),
            files: Vec::new(),
            notice: None,
        });
        assert_eq!(settings.id, "settings:t1");
        assert_eq!(settings.answers, [PullbackAction::AllTools]);
    }

    #[test]
    fn ux_skill_43_a_version_wenlan_cannot_download_asks_nothing() {
        // The real shape: a skill from the person's own private repository,
        // tracked through their checkout at ~/.agents.
        let checkout = AdoptedSkillUpdate {
            name: "verify-agent-harness".into(),
            upstream: SkillUpstream::GitHub {
                repository: "someone/agents-harness".into(),
                directory: "skills/verify-agent-harness".into(),
                revision: Some("45ba96f".into()),
                checkout: Some(".agents".into()),
            },
            status: SkillUpdateStatus::Available {
                revision: "a9407c2".into(),
                content: Some("files".into()),
            },
        };
        assert!(!can_update(&checkout));
        // A public package whose download did not come through yet.
        let not_downloaded = AdoptedSkillUpdate {
            name: "notes".into(),
            upstream: SkillUpstream::Npm {
                package: "notes".into(),
                version: "1.0.0".into(),
                directory: String::new(),
            },
            status: SkillUpdateStatus::Available {
                revision: "2.0.0".into(),
                content: None,
            },
        };
        assert!(!can_update(&not_downloaded));
        let mut downloaded = not_downloaded.clone();
        downloaded.status = SkillUpdateStatus::Available {
            revision: "2.0.0".into(),
            content: Some("files".into()),
        };
        assert!(can_update(&downloaded));
    }

    #[test]
    fn rulesync_review_updates_are_unique_and_dismiss_one_source_revision() {
        let update = |package: &str, revision: &str| AdoptedSkillUpdate {
            name: "notes".into(),
            upstream: SkillUpstream::Npm {
                package: package.into(),
                version: "1.0.0".into(),
                directory: String::new(),
            },
            status: SkillUpdateStatus::Available {
                revision: revision.into(),
                content: None,
            },
        };
        let first = update("first-notes", "2.0.0");
        let second = update("second-notes", "2.0.0");
        let newer = update("first-notes", "3.0.0");
        let rows = vec![first.clone(), first.clone(), second.clone(), newer.clone()];
        assert_eq!(
            visible_updates(rows.clone(), &BTreeMap::new()).unwrap(),
            [first.clone(), second.clone(), newer.clone()]
        );
        let (source, id) = update_offer(&first).unwrap().unwrap();
        assert_eq!(
            visible_updates(rows, &BTreeMap::from([(source, id)])).unwrap(),
            [second, newer]
        );

        // A skipped GitHub version stays skipped when the repository gets a
        // commit that leaves the skill's files as they were.
        let at = |revision: &str, content: &str| AdoptedSkillUpdate {
            name: "notes".into(),
            upstream: SkillUpstream::GitHub {
                repository: "someone/skills".into(),
                directory: "notes".into(),
                revision: None,
                checkout: None,
            },
            status: SkillUpdateStatus::Available {
                revision: revision.into(),
                content: Some(content.into()),
            },
        };
        let (source, id) = update_offer(&at("commit-1", "files-1")).unwrap().unwrap();
        let skipped = BTreeMap::from([(source, id)]);
        assert!(visible_updates(vec![at("commit-2", "files-1")], &skipped)
            .unwrap()
            .is_empty());
        assert_eq!(
            visible_updates(vec![at("commit-3", "files-2")], &skipped)
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn ux_skill_41_the_review_list_does_not_wait_for_a_slow_update_check() {
        let row = |name: &str, status| AdoptedSkillUpdate {
            name: name.into(),
            upstream: SkillUpstream::Npm {
                package: name.into(),
                version: "1.0.0".into(),
                directory: String::new(),
            },
            status,
        };
        let available = || SkillUpdateStatus::Available {
            revision: "2.0.0".into(),
            content: Some("files".into()),
        };
        let failed = |reason: &str| SkillUpdateStatus::Unavailable {
            reason: reason.into(),
        };
        let good = vec![
            (row("kept", available()), false),
            (row("gone", available()), false),
            (row("current", available()), false),
        ];
        let rows = |looks: &[Look]| looks.iter().map(|(row, _)| row.clone()).collect::<Vec<_>>();

        // A look that never answers: the list gives up at its limit with
        // nothing, the look is not started twice, and when it does answer
        // the next read has it without waiting.
        let checks = Arc::new(Checks::default());
        let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (answer, answered) = tokio::sync::oneshot::channel::<Vec<Look>>();
        let hanging = {
            let started = Arc::clone(&started);
            move || async move {
                started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                answered.await.unwrap()
            }
        };
        let never = || async { panic!("a second look was started") };
        assert!(checks
            .for_list("setup", Duration::from_millis(20), hanging)
            .await
            .is_empty());
        assert!(checks
            .for_list("setup", Duration::from_millis(20), never)
            .await
            .is_empty());
        assert_eq!(started.load(std::sync::atomic::Ordering::SeqCst), 1);
        let waiting = {
            let checks = Arc::clone(&checks);
            tokio::spawn(async move {
                checks
                    .for_list("setup", Duration::from_secs(30), never)
                    .await
            })
        };
        tokio::task::yield_now().await;
        answer.send(good.clone()).unwrap();
        assert_eq!(waiting.await.unwrap(), rows(&good));
        assert_eq!(
            checks.for_list("setup", Duration::ZERO, never).await,
            rows(&good)
        );
        // Another setup does not get these rows.
        assert_eq!(checks.found("another", false).await, None);

        // The good look is kept for an hour. When it is old, the list
        // answers at once with it while a new look runs.
        let until = checks.found.lock().await.as_ref().unwrap().until;
        assert!(until > Instant::now() + Checked::EVERY - Duration::from_secs(60));
        checks.found.lock().await.as_mut().unwrap().until = Instant::now();
        let (answer, answered) = tokio::sync::oneshot::channel::<Vec<Look>>();
        assert_eq!(
            checks
                .for_list("setup", Duration::from_secs(30), move || async move {
                    answered.await.unwrap()
                })
                .await,
            rows(&good)
        );
        // That look could not reach one source, was told another is gone,
        // and found the third current: only the unreached skill keeps its offer.
        let looked = checks.looked.notified();
        tokio::pin!(looked);
        looked.as_mut().enable();
        answer
            .send(vec![
                (row("kept", failed("GitHub answered 503")), true),
                (row("gone", failed("not found")), false),
                (row("current", SkillUpdateStatus::Current), false),
            ])
            .unwrap();
        looked.await;
        let after = vec![
            row("kept", available()),
            row("gone", failed("not found")),
            row("current", SkillUpdateStatus::Current),
        ];
        assert_eq!(
            checks
                .waited("setup", || async { panic!("looked again too soon") })
                .await,
            after
        );
        // It is tried again sooner, and later each time it fails again.
        let lasts = Checked::lasts;
        assert_eq!(checks.found.lock().await.as_ref().unwrap().unreached, 1);
        assert_eq!(lasts(1), Checked::AGAIN);
        assert_eq!(lasts(2), Checked::AGAIN * 2);
        assert_eq!(lasts(40), Checked::EVERY);
        // A source that answers "not found" is an answer: no early retry.
        assert_eq!(
            keeping_offers(None, vec![(row("gone", failed("not found")), false)]),
            [row("gone", failed("not found"))]
        );
    }
}
