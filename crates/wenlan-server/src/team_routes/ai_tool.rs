// SPDX-License-Identifier: Apache-2.0
//! UX-TEAM-1. A question lives only in this daemon. A yes consumes it
//! before the write, even if the team has since changed.

use super::*;
use crate::rulesync_routes::personal_rules::ai_tool::{peer_address, require_ai_tool, Peer};
use std::time::{Duration, Instant};
use wenlan_types::personal_rules::AiToolAnswerSource;
use wenlan_types::team::{TeamAnswer, TeamChange, TeamQuestion};

struct Pending {
    plan: team::TeamChangePlan,
    caller: Option<String>,
    expires: Instant,
}

#[derive(Default)]
pub struct TeamQuestions(tokio::sync::Mutex<HashMap<String, Pending>>);

fn caller(peer: Peer, headers: &HeaderMap) -> Result<Option<String>, ServerError> {
    require_ai_tool(
        headers,
        peer_address(peer),
        crate::security::bind_scope_from_env(),
    )?;
    crate::space_header::refuse_space_limit(headers)?;
    let name = crate::agent_presence::calling_tool(headers, None);
    if headers.contains_key(crate::team_actor::MEMBER_HEADER)
        || name
            .as_deref()
            .and_then(wenlan_types::team::split_team_agent)
            .is_some()
        || env_value(TEAM_ADDR_ENV).is_some()
        || env_value(crate::cloud_pass::ACCOUNT_ENV).is_some()
    {
        return Err(ServerError::ValidationError(
            "Use Wenlan's People screen.".into(),
        ));
    }
    Ok(name)
}

pub(super) async fn question(
    State(state): State<SharedState>,
    peer: Peer,
    headers: HeaderMap,
    Json(change): Json<TeamChange>,
) -> Result<Json<TeamQuestion>, ServerError> {
    let caller = caller(peer, &headers)?;
    let address = if matches!(change, TeamChange::Invite { .. }) {
        match invite_address().await {
            Ok(address) => Some(address),
            Err(ServerError::Conflict(_)) => None,
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    let plan = match blocking(move || {
        team::TeamChangePlan::prepare(&team::team_path(), change, address)
    })
    .await
    {
        Ok(plan) => plan,
        Err(ServerError::ValidationError(message)) if message == team::NO_INVITE_ADDRESS => {
            // Set by hand, it wins over the team's own address.
            let fix = if env_value(TEAM_URL_ENV).is_some() {
                "Correct the WENLAN_TEAM_URL setting and restart Wenlan.".to_owned()
            } else {
                // Left out, a new address would move the team to the default port.
                let file = blocking(|| team::read_team(&team::team_path())).await?;
                let running = file
                    .listen
                    .as_deref()
                    .and_then(|at| at.rsplit_once(':')?.1.parse::<u16>().ok());
                let port = running
                    .or(file.last_port)
                    .map_or_else(String::new, |port| format!(" --port {port}"));
                format!("Restart the team in your own terminal with wenlan team start \"<current team name>\" --url \"<address members use>\"{port}")
            };
            return Ok(Json(TeamQuestion::Refused(format!("{message} {fix}"))));
        }
        Err(ServerError::ValidationError(message)) => {
            return Ok(Json(TeamQuestion::Refused(message)))
        }
        Err(error) => return Err(error),
    };
    let questions = state.read().await.team_questions.clone();
    let mut pending = questions.0.lock().await;
    let now = Instant::now();
    pending.retain(|_, q| q.expires > now);
    if pending.len() >= 64 {
        return Ok(Json(TeamQuestion::Refused(
            "Too many questions are open. Use Wenlan's People screen.".into(),
        )));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let question = TeamQuestion::Ask {
        id: id.clone(),
        version: plan.version.clone(),
        lines: plan.lines.clone(),
    };
    pending.insert(
        id,
        Pending {
            plan,
            caller,
            expires: now + Duration::from_secs(300),
        },
    );
    Ok(Json(question))
}

pub(super) async fn answer(
    State(state): State<SharedState>,
    peer: Peer,
    headers: HeaderMap,
    Json(answer): Json<TeamAnswer>,
) -> Result<impl IntoResponse, ServerError> {
    let caller = caller(peer, &headers)?;
    let questions = state.read().await.team_questions.clone();
    let pending = questions
        .0
        .lock()
        .await
        .remove(&answer.id)
        .filter(|q| {
            q.expires > Instant::now()
                && q.caller == caller
                && q.plan.version == answer.version
                && answer.source == AiToolAnswerSource::HostPrompt
        })
        .ok_or_else(|| {
            ServerError::Conflict("This question is no longer open. Ask again.".into())
        })?;
    let reply = blocking(move || {
        let (reply, removed) = pending.plan.apply(&team::team_path())?;
        if let Some(id) = removed {
            end_member_sessions(&id);
        }
        Ok(reply)
    })
    .await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(reply)))
}
