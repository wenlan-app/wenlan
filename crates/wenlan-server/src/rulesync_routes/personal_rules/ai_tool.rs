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
//! Why this is safe:
//!
//! - Only Wenlan's own page-move offer is relayed. Its text is the person's
//!   own rules from their own pages, so an AI tool can never use this route
//!   to apply a change it wrote itself; every other plan answers "answer in
//!   Wenlan". The AI tool cannot make such an offer either: only
//!   [`merge_preview`] does, from the pages.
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
//! writes the AI-tool marker itself can turn on a waiting page-move offer
//! without the person. That offer only sends the person's own rules, and
//! `wenlan-mcp` asks the person before it relays a yes
//! (`wenlan_mcp::plan_answer::plan_answer_source`).

use std::net::SocketAddr;

use axum::extract::connect_info::ConnectInfo;
use axum::Extension;
use sha2::{Digest, Sha256};

use super::*;

/// The refusal for a plan the AI tool may not answer, or that is gone.
pub(crate) const ANSWER_IN_WENLAN: &str =
    "This change is not waiting for an answer here. Please answer it in Wenlan.";
const NOT_SHOWN: &str =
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

type Peer = Option<Extension<ConnectInfo<SocketAddr>>>;

/// `?with_skipped=true` is sent by a `wenlan-mcp` that knows
/// `skipped_tools`. An older one refuses an unknown field, so it is left out
/// for it; its question then names only the tools that get the change.
#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct WaitingQuery {
    #[serde(default)]
    with_skipped: bool,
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
    tokio::task::spawn_blocking(|| relayable_plans(&pages_setup()?))
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map(|plans| Json(for_caller(plans, query.with_skipped)))
        .map_err(server_error)
}

pub(crate) async fn answer(
    State(state): State<SharedState>,
    peer: Peer,
    headers: HeaderMap,
    Json(request): Json<AiToolAnswerRequest>,
) -> Result<Json<PersonalRuleVersionSummary>, ServerError> {
    require_ai_tool(
        &headers,
        peer_address(peer),
        crate::security::bind_scope_from_env(),
    )?;
    let shown = tokio::task::spawn_blocking(move || {
        let setup = pages_setup().map_err(server_error)?;
        shown_plan(&setup, &request)
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))??;
    let id = shown.id.clone();
    apply_waiting(&state, id, Some(shown), Some(AnsweredVia::AiTool))
        .await
        .map(|version| Json(version.summary))
}

fn peer_address(peer: Peer) -> Option<SocketAddr> {
    peer.map(|Extension(ConnectInfo(address))| address)
}

/// Refuse anything but `wenlan-mcp` on this computer. See the module doc.
pub(super) fn require_ai_tool(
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

/// How many rules a plan the AI tool may relay sends, or `None` when the
/// person must answer it in Wenlan.
fn relayable(held: &HeldPlan) -> Option<usize> {
    let merge = held.response.page_merge.as_ref()?;
    held.pages
        .as_ref()
        .is_some_and(PagePlan::is_merge)
        .then_some(merge.rule_count)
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
/// asked about (Apply refuses it). `skipped_tools` goes only to a caller that
/// asked for it.
pub(super) fn for_caller(
    plans: Vec<AiToolWaitingPlan>,
    with_skipped: bool,
) -> Vec<AiToolWaitingPlan> {
    plans
        .into_iter()
        .filter(|plan| !plan.tools.is_empty() || plan.skipped_tools.is_empty())
        .map(|mut plan| {
            if !with_skipped {
                plan.skipped_tools.clear();
            }
            plan
        })
        .collect()
}

pub(super) fn relayable_plans(setup: &Setup) -> Result<Vec<AiToolWaitingPlan>> {
    let _guard = PLANS_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let (plans, _) = load_plans(setup)?;
    plans
        .values()
        .filter_map(|held| Some((held, relayable(held)?)))
        .map(|(held, rule_count)| {
            Ok(AiToolWaitingPlan {
                id: held.response.id.clone(),
                expires_at: held.response.expires_at,
                rule_count,
                tools: tool_names(&held.response),
                fingerprint: fingerprint(&held.response)?,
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
    if relayable(&held).is_none() {
        return Err(ServerError::ValidationError(ANSWER_IN_WENLAN.into()));
    }
    if fingerprint(&held.response).map_err(server_error)? != request.fingerprint {
        return Err(ServerError::Conflict(NOT_SHOWN.into()));
    }
    Ok(held.response)
}
