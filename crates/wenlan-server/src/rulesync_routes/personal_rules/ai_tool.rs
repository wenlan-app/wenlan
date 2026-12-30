// SPDX-License-Identifier: Apache-2.0
//! The person's yes to a waiting rule change, given in their AI tool.
//!
//! Wenlan offers to send the rules from the person's pages to their tools
//! (the page move, [`PagePlan::Merge`]). `wenlan-mcp` can put that offer in
//! front of the person inside their AI tool, through the host's own prompt
//! or the card's button, and relay their yes here. Two routes serve it:
//!
//! - `GET /api/rules/personal/ai-tool/waiting` lists the offers the AI tool
//!   may ask about, each with a fingerprint of the plan as held.
//! - `POST /api/rules/personal/ai-tool/answer` applies one, named by id and
//!   fingerprint, through [`apply_waiting`], the same code the person's own
//!   apply uses, and records `answered_via: ai_tool` in history.
//!
//! A third, `POST /api/rules/personal/ai-tool/undo` ([`undo`]), takes back one
//! change an AI tool made, for the Undo on Wenlan's card in that tool.
//!
//! Why this is safe:
//!
//! - Two kinds of plan are relayed ([`relayable`]). Wenlan's own page-move
//!   offer, whose text is the person's own rules from their own pages; the
//!   AI tool cannot make one, only [`merge_preview`] does. And a change an
//!   AI tool proposed (`propose_personal_rules`), small enough for the person
//!   to read whole: `wenlan-mcp` asks about it only in the host's own
//!   question box on this computer, showing every change, never on the web
//!   card, and the answer is bound to that exact plan by its fingerprint.
//!   A restore, a change that would replace newer lines, and an edit to page
//!   rules answer "answer in Wenlan".
//! - The caller must be this computer: the daemon listens on loopback, the
//!   connection's peer address is loopback, and the request carries no
//!   browser (`Origin`, `Sec-Fetch-Site`), proxy or team-gate header.
//!   Remote AI tools reach this computer only through `wenlan-mcp`'s own
//!   `/mcp` endpoint (the relay, the tunnel and the reverse connection all
//!   forward that path alone); `wenlan-mcp` builds its daemon requests itself
//!   and passes no client header on. A member's call through the team gate
//!   is refused.
//! - The request must carry the AI-tool marker
//!   ([`wenlan_types::requests::MCP_CALLER_VALUE`]) exactly once. A request
//!   marked as the person is refused here: the person answers in Wenlan.
//! - The answer names the fingerprint of the plan it was shown, the plan
//!   must still be waiting and unexpired, and the apply consumes it, so a yes
//!   counts once and only for what the person saw.
//! - From the web, the card button's yes counts only through a ChatGPT
//!   connection. Any caller can write the button's `openai/action_name` tag,
//!   so the relay forwards `answer_rule_plan` only for a grant recorded at
//!   consent as ChatGPT (an exact allowlisted redirect host, so only OpenAI's
//!   servers hold its token) and refuses it for every other client
//!   (`relay/src/proxy.ts`, `CARD_BUTTON_TOOL`).
//!
//! What it does not stop, said plainly: a program on this computer that
//! writes the AI-tool marker itself can apply a waiting relayable plan,
//! including one it proposed, without the person. Such a program can already
//! confirm through the CLI, which holds the person's key on this computer, so
//! this adds no new way in; `wenlan-mcp` itself always asks the person before
//! it relays a yes (`wenlan_mcp::plan_answer::plan_answer_source`).

use std::net::SocketAddr;

use axum::extract::connect_info::ConnectInfo;
use axum::Extension;
use sha2::{Digest, Sha256};
use wenlan_core::rule_auto::{AutoState, AutoTarget};
use wenlan_types::personal_rules::{
    AiToolAnswerSource, AiToolUndoReply, AiToolUndoRequest, ShownRuleLine,
};

use super::*;

/// The refusal for a plan the AI tool may not answer, or that is gone.
pub(crate) const ANSWER_IN_WENLAN: &str =
    "This change is not waiting for an answer here. Please answer it in Wenlan.";
pub(crate) const NOT_SHOWN: &str =
    "The change waiting is not the one that was shown. Ask again to see the current one.";
const NOT_FROM_THE_AI_TOOL: &str =
    "Only the person's AI tool on this computer can relay an answer here.";

/// Headers a browser, a proxy or the team gate adds. A request with any of
/// them did not come straight from `wenlan-mcp`.
const FOREIGN_HEADERS: [&str; 8] = [
    "origin",
    "sec-fetch-site",
    "forwarded",
    "x-forwarded-for",
    "x-forwarded-host",
    "x-real-ip",
    "cf-connecting-ip",
    crate::team_actor::SECRET_HEADER,
];

pub(crate) type Peer = Option<Extension<ConnectInfo<SocketAddr>>>;

/// `?with_skipped=true` is sent by a `wenlan-mcp` that knows
/// `skipped_tools`. An older one refuses an unknown field, so it is left out
/// for it; its question then names only the tools that get the change.
///
/// `?with_changes=true` is sent by a `wenlan-mcp` that can ask about a change
/// an AI tool proposed. An older one would take any listed plan for the sync
/// offer, so changes are listed only to a caller that asks for them.
///
/// `?with_also=true` is sent by a `wenlan-mcp` that shows a plan's "Also
/// does" lines. An older one would ask without them, so a plan with steps
/// is not listed to it.
///
/// Older clients silently skip a layer they cannot render. Only send a
/// paragraph edit across a kept blank to a client that can show it.
#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct WaitingQuery {
    #[serde(default)]
    pub(super) with_skipped: bool,
    #[serde(default)]
    pub(super) with_changes: bool,
    #[serde(default)]
    pub(super) with_also: bool,
    #[serde(default)]
    pub(super) with_kept_blanks: bool,
    /// An older client refuses the unknown `proposed_by` field.
    #[serde(default)]
    pub(super) with_proposer: bool,
    /// Also list each waiting change the question can't show, with no text:
    /// the AI tool says it waits and the person answers it in Wenlan.
    #[serde(default)]
    pub(super) with_unshown: bool,
    /// Also send a change too long to read in one box, for a caller that asks
    /// about it as a summary (UX-CHAT-34).
    #[serde(default)]
    pub(super) with_long: bool,
}

pub(crate) async fn waiting(
    State(state): State<SharedState>,
    peer: Peer,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<WaitingQuery>,
) -> Result<Json<Vec<AiToolWaitingPlan>>, ServerError> {
    require_ai_tool(
        &headers,
        peer_address(peer),
        crate::security::bind_scope_from_env(),
    )?;
    // Wenlan makes its page-move offer when it is read, as the review list
    // does; without one there is nothing to ask.
    if let Err(error) = merge_preview(&state).await {
        tracing::debug!(%error, "Page-rule move preview is unavailable");
    }
    tokio::task::spawn_blocking(move || {
        let setup = pages_setup()?;
        let mut listed = for_caller(relayable_plans(&setup, query.with_long)?, &query);
        if query.with_unshown {
            listed.extend(unshown_plans(&setup, query.with_long)?);
        }
        anyhow::Ok(Json(listed))
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(server_error)
}

pub(crate) async fn answer(
    State(state): State<SharedState>,
    peer: Peer,
    headers: HeaderMap,
    Json(request): Json<AiToolAnswerRequest>,
) -> Result<Json<wenlan_types::personal_rules::AiToolAnswerReply>, ServerError> {
    require_ai_tool(
        &headers,
        peer_address(peer),
        crate::security::bind_scope_from_env(),
    )?;
    let (shown, mcp_key_notices) = tokio::task::spawn_blocking(move || {
        let setup = pages_setup().map_err(server_error)?;
        let shown = shown_plan(&setup, &request)?;
        let mut notices = Vec::new();
        if shown.page_merge.is_some() {
            if let Some(manifest) = setup.load_if_present().map_err(server_error)? {
                let root = setup.home_files().map_err(server_error)?;
                let view =
                    super::super::personal_settings::View::read(&setup.home, &root, &manifest)
                        .map_err(server_error)?;
                notices = view.key_notices(&manifest);
            }
        }
        Ok::<_, ServerError>((shown, notices))
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))??;
    let id = shown.id.clone();
    // The person's yes in their AI tool is Apply, with the steps it showed.
    let answer = Answer {
        with_also: true,
        via: Some(AnsweredVia::AiTool),
    };
    // The team's copies stay as they are (UX-RULE-SHARE-1); the reply says
    // so, and the AI tool tells the person how to update them.
    let version = apply_waiting(&state, id.clone(), Some(shown), answer).await?;
    // Not read: no Undo is promised.
    let has_undo = tokio::task::spawn_blocking(move || {
        pages_setup().and_then(|setup| super::applied::has_undo(&setup, &id))
    })
    .await
    .is_ok_and(|read| read.unwrap_or(false));
    Ok(Json(wenlan_types::personal_rules::AiToolAnswerReply {
        team_copy_left: !version.team.is_empty(),
        has_undo,
        mcp_key_notices,
        summary: version.summary,
    }))
}

/// Undo on Wenlan's card in the AI tool. `wenlan-mcp` calls this only with a
/// key it put on the card, spent by the person's press. It takes back only
/// what an AI tool changed or Wenlan sent on by itself, and only while nothing changed it since. As for a
/// relayed yes, a program that writes the AI-tool marker itself could call it.
pub(crate) async fn undo(
    State(state): State<SharedState>,
    peer: Peer,
    headers: HeaderMap,
    Json(request): Json<AiToolUndoRequest>,
) -> Result<Json<AiToolUndoReply>, ServerError> {
    require_ai_tool(
        &headers,
        peer_address(peer),
        crate::security::bind_scope_from_env(),
    )?;
    let _serial = crate::skill_grow::SKILLS_MUTATION_LOCK.lock().await;
    let generated = tool_lines_within(&state, LIBRARY_WAIT).await?;
    tokio::task::spawn_blocking(move || {
        let setup = rendering_setup().map_err(server_error)?;
        let session = RenderSession::new(&setup.binary);
        setup.undo_from_card(
            &request,
            &generated,
            &|tool, text| setup.render_member_rule(&session, tool, text),
            &|target, skills| setup.render_skills(&session, target, skills),
        )
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))??;
    Ok(Json(AiToolUndoReply { undone: true }))
}

const CHANGED_SINCE: &str = "This changed again since, so it was left as it is.";

impl Setup {
    pub(in crate::rulesync_routes) fn undo_from_card(
        &self,
        request: &AiToolUndoRequest,
        generated: &crate::skill_grow::ToolFileLines,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
        render_skills: &impl Fn(&str, &crate::rulesync_routes::SkillPackages) -> Result<SkillFiles>,
    ) -> Result<(), ServerError> {
        let undone = match request {
            AiToolUndoRequest::RuleChange { code } => {
                self.change_by_code(code).and_then(|change| match change {
                    Some(Undoable::Made(id)) => self
                        .undo_applied_blocking(&id, generated, render)
                        .map(|_| Some(())),
                    Some(Undoable::Shared(id)) => self
                        .undo_shared_rule_lines(&id, generated)
                        .map(|_| Some(())),
                    None => Ok(None),
                })
            }
            AiToolUndoRequest::RuleVersion { id } => {
                // The Rules page lists the same change: one Undo settles both.
                self.answered_change(id)
                    .and_then(|listed| match listed {
                        Some(id) => self
                            .undo_applied_blocking(&id, generated, render)
                            .map(|_| ()),
                        None => self.undo_answered_blocking(id, generated, render),
                    })
                    .map(Some)
            }
            AiToolUndoRequest::Skill { code } => {
                crate::rulesync_registry::undo_saved_skill(self, code, render_skills)
            }
        };
        match undone {
            Ok(Some(())) => Ok(()),
            Ok(None) => Err(ServerError::Conflict(CHANGED_SINCE.into())),
            // The undos behind the Rules and Skills pages say it in words.
            Err(error)
                if [" changed again after this", " since, so "]
                    .iter()
                    .any(|words| format!("{error:#}").contains(words)) =>
            {
                Err(ServerError::Conflict(CHANGED_SINCE.into()))
            }
            Err(error) => Err(server_error(error)),
        }
    }

    /// The Rules page's record of the change that made the version `id`, or
    /// `None` when the page keeps none. Refused once that change was undone or
    /// the person said yes to the same one again: the later yes has its own Undo.
    fn answered_change(&self, id: &str) -> Result<Option<String>> {
        let manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        let version = read_version(self, &manifest, id)?;
        let made = &version.summary;
        if made.answered_via != Some(AnsweredVia::AiTool) {
            return Ok(None);
        }
        let text = |of: &PersonalRuleVersion, layer| {
            let rule = of.rules.iter().find(|rule| &rule.layer == layer);
            rule.map(|rule| rule.text.clone())
        };
        let history = &manifest.personal_rule_history;
        let later = history.iter().skip_while(|known| *known != id).skip(1);
        let undone = |plan: &Option<String>| {
            manifest.auto_changes.iter().any(|change| {
                change.state == AutoState::Undone
                    && matches!(&change.target, AutoTarget::AiRules { card, .. }
                        if plan.as_ref() == Some(card))
            })
        };
        for known in later {
            let known = read_version(self, &manifest, known)?;
            let again = known.summary.answered_via == Some(AnsweredVia::AiTool)
                && !undone(&known.summary.plan_id)
                && made.layers.iter().any(|layer| {
                    known.summary.layers.contains(layer)
                        && text(&known, layer) == text(&version, layer)
                });
            ensure!(!again, CHANGED_SINCE);
        }
        let mut records = manifest.auto_changes.iter().filter(|change| {
            matches!(&change.target, AutoTarget::AiRules { card, .. }
                if made.plan_id.as_ref() == Some(card))
        });
        let Some(record) = records.next_back() else {
            return Ok(None);
        };
        ensure!(record.state == AutoState::Applied, CHANGED_SINCE);
        Ok(Some(record.id.clone()))
    }

    /// The change Wenlan or an AI tool made by itself that still stands under
    /// `code`. None when it was changed since, or when the short code also
    /// fits another change, undone or not.
    fn change_by_code(&self, code: &str) -> Result<Option<Undoable>> {
        let manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        let made = manifest
            .auto_changes
            .iter()
            .filter(|change| super::untold::made_code(change) == code)
            .map(|change| {
                let stands = change.state == AutoState::Applied
                    && !super::untold::moved_on(&manifest, change);
                stands.then(|| Undoable::Made(change.id.clone()))
            });
        let shared = manifest
            .shared_rule_lines
            .iter()
            .filter(|shared| super::untold::code_of(&shared.id) == code)
            .map(|shared| {
                let out = super::untold::taken_out_since(&manifest, shared.at, &shared.lines);
                (!out).then(|| Undoable::Shared(shared.id.clone()))
            });
        let mut fits = made.chain(shared);
        Ok(match (fits.next(), fits.next()) {
            (Some(only), None) => only,
            _ => None,
        })
    }
}

/// A change to the rules, by its id.
enum Undoable {
    Made(String),
    /// A line added in one tool that went to the others.
    Shared(String),
}

pub(crate) fn peer_address(peer: Peer) -> Option<SocketAddr> {
    peer.map(|Extension(ConnectInfo(address))| address)
}

/// Refuse anything but `wenlan-mcp` on this computer. See the module doc.
pub(crate) fn require_ai_tool(
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
    bind: crate::security::BindScope,
) -> Result<(), ServerError> {
    use wenlan_types::requests::{CALLER_HEADER, MCP_CALLER_VALUE};

    let local = matches!(
        bind,
        crate::security::BindScope::Unset | crate::security::BindScope::Loopback
    ) && peer.is_some_and(|peer| peer.ip().is_loopback());
    let direct = FOREIGN_HEADERS
        .iter()
        .all(|header| !headers.contains_key(*header));
    let marked = headers.get_all(CALLER_HEADER).iter().count() == 1
        && headers
            .get(CALLER_HEADER)
            .is_some_and(|value| value.as_bytes() == MCP_CALLER_VALUE.as_bytes());
    if local && direct && marked {
        Ok(())
    } else {
        Err(ServerError::ValidationError(NOT_FROM_THE_AI_TOOL.into()))
    }
}

/// sha256 hex of the plan exactly as the daemon holds it.
pub(super) fn fingerprint(plan: &PersonalRulePlan) -> Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(plan)?)))
}

/// The most characters the question about a proposed change may show:
/// the person must be able to read all of it in one question box.
pub(crate) const MOST_ASKED_TEXT: usize = 4_000;
/// Room for the words a rule change's question puts around each line
/// ("Remove 1 of 2:"), counted toward [`MOST_ASKED_TEXT`].
const SHOWN_RULE_WORDS: usize = 48;
/// The same for the plain line lists of a skill or a tool's edit
/// ("  remove: "), and room for each rules' title, counted toward [`MOST_ASKED_TEXT`].
pub(crate) const SHOWN_LINE_WORDS: usize = 12;
pub(crate) const SHOWN_LAYER_WORDS: usize = 40;

/// What the AI tool may ask about a plan, or `None` when the person must
/// answer it in Wenlan: Wenlan's sync offer with how many rules it sends, or
/// a proposed change, small enough to read whole unless `with_long`. A restore, a change that
/// would replace newer lines, one that cannot be shown whole and safely in a
/// plain question ([`PersonalRulePlanChange::shown_lines`]), and an edit to
/// page rules are answered in Wenlan only.
fn relayable(held: &HeldPlan, with_long: bool) -> Option<(AiToolPlanKind, usize)> {
    if let Some(merge) = held.response.page_merge.as_ref() {
        return held
            .pages
            .as_ref()
            .is_some_and(PagePlan::is_merge)
            .then_some((AiToolPlanKind::SyncOffer, merge.rule_count));
    }
    let plan = &held.response;
    // What the person is shown, change by change: each must be shown whole
    // and show at least one line, and all of it, with the words around each
    // line, must fit in one question box.
    let mut text = 0;
    for change in &plan.changes {
        // Alone in a plan, this has its own two-line question; its rule's
        // lines all stay and are not in it.
        if plan.changes.len() == 1 && change.only_reaches_more_tools() {
            continue;
        }
        let lines = change.shown_lines()?;
        if !lines.iter().any(ShownRuleLine::is_change) {
            return None;
        }
        text += SHOWN_LAYER_WORDS;
        // The question names the place again with each rule it holds.
        let mut place = 0;
        for line in &lines {
            let long = line.text().chars().count();
            if matches!(line, ShownRuleLine::Under(_)) {
                place = long;
            }
            let named = if line.is_change() { place } else { 0 };
            text += SHOWN_RULE_WORDS + long + named;
        }
    }
    (held.pages.is_none()
        && held.restore.is_none()
        && !plan.base_conflict
        && !plan.removes_heading
        && !plan.changes.is_empty()
        && (with_long || text <= MOST_ASKED_TEXT))
        .then_some((AiToolPlanKind::Change, plan.changes.len()))
}

fn tool_names(plan: &PersonalRulePlan) -> Vec<String> {
    let mut names = Vec::new();
    for tool in plan
        .changes
        .iter()
        .flat_map(|change| &change.affected_tools)
    {
        let name = personal_target(tool).map_or(tool.as_str(), |target| target.tool.display_name());
        if !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
    names
}

/// What the AI tool asking may be shown. A plan no tool would get is never
/// asked about (Apply refuses it). `skipped_tools` and proposed changes go
/// only to a caller that asked for them.
pub(super) fn for_caller(
    plans: Vec<AiToolWaitingPlan>,
    query: &WaitingQuery,
) -> Vec<AiToolWaitingPlan> {
    plans
        .into_iter()
        .filter(|plan| !plan.tools.is_empty() || plan.skipped_tools.is_empty())
        .filter(|plan| query.with_changes || plan.kind == AiToolPlanKind::SyncOffer)
        .filter(|plan| query.with_also || plan.also_does.is_empty())
        .filter(|plan| {
            query.with_kept_blanks
                || plan.changes.iter().all(|change| {
                    wenlan_types::personal_rules::shown_text_lines(&change.before, &change.after)
                        .is_some()
                })
        })
        .map(|mut plan| {
            if !query.with_skipped {
                plan.skipped_tools.clear();
            }
            if !query.with_proposer {
                plan.proposed_by = None;
            }
            plan
        })
        .collect()
}

/// The waiting changes the person answers in Wenlan only, as an id and an
/// expiry: no text, and no fingerprint an answer could name.
pub(super) fn unshown_plans(setup: &Setup, with_long: bool) -> Result<Vec<AiToolWaitingPlan>> {
    let _guard = PLANS_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let (plans, _) = load_plans(setup)?;
    Ok(plans
        .values()
        .filter(|held| relayable(held, with_long).is_none())
        .map(|held| AiToolWaitingPlan {
            id: held.response.id.clone(),
            expires_at: held.response.expires_at,
            rule_count: held.response.changes.len(),
            tools: Vec::new(),
            fingerprint: String::new(),
            kind: AiToolPlanKind::Change,
            changes: Vec::new(),
            skipped_tools: Vec::new(),
            left_out_tools: None,
            also_does: Vec::new(),
            proposed_by: None,
        })
        .collect())
}

pub(super) fn relayable_plans(setup: &Setup, with_long: bool) -> Result<Vec<AiToolWaitingPlan>> {
    let _guard = PLANS_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let (plans, _) = load_plans(setup)?;
    plans
        .values()
        .filter_map(|held| Some((held, relayable(held, with_long)?)))
        .map(|(held, (kind, rule_count))| {
            Ok(AiToolWaitingPlan {
                id: held.response.id.clone(),
                expires_at: held.response.expires_at,
                rule_count,
                tools: tool_names(&held.response),
                fingerprint: fingerprint(&held.response)?,
                kind,
                changes: match kind {
                    AiToolPlanKind::SyncOffer => Vec::new(),
                    AiToolPlanKind::Change => held.response.changes.clone(),
                },
                skipped_tools: held
                    .response
                    .skipped_tools
                    .iter()
                    .map(|skipped| {
                        personal_target(&skipped.tool).map_or_else(
                            || skipped.tool.clone(),
                            |target| target.tool.display_name().to_owned(),
                        )
                    })
                    .collect(),
                left_out_tools: with_long.then(|| {
                    let plan = &held.response;
                    let left_out = plan.kept_tools.iter().chain(&plan.unmanaged_tools);
                    left_out
                        .map(|tool| {
                            personal_target(tool)
                                .map_or(tool.as_str(), |target| target.tool.display_name())
                                .to_owned()
                        })
                        .collect()
                }),
                also_does: held
                    .response
                    .also_does
                    .iter()
                    .map(|step| step.line.clone())
                    .collect(),
                proposed_by: held
                    .response
                    .proposer
                    .clone()
                    .filter(|_| kind == AiToolPlanKind::Change),
            })
        })
        .collect()
}

/// The waiting plan the answer names, when the AI tool may relay a yes to it
/// and it is still the one that was shown.
pub(super) fn shown_plan(
    setup: &Setup,
    request: &AiToolAnswerRequest,
) -> Result<PersonalRulePlan, ServerError> {
    let held = find_plan(setup, &request.plan_id, false)
        .map_err(|_| ServerError::NotFound(ANSWER_IN_WENLAN.into()))?;
    // The card's button answers only Wenlan's own offer; a change an AI
    // tool proposed is answered only in the AI tool's own question box.
    // Which text the box showed is in the fingerprint, long or not.
    match relayable(&held, true) {
        Some((AiToolPlanKind::SyncOffer, _)) => {}
        Some((AiToolPlanKind::Change, _)) if request.source == AiToolAnswerSource::HostPrompt => {}
        _ => return Err(ServerError::ValidationError(ANSWER_IN_WENLAN.into())),
    }
    if fingerprint(&held.response).map_err(server_error)? != request.fingerprint {
        return Err(ServerError::Conflict(NOT_SHOWN.into()));
    }
    Ok(held.response)
}
