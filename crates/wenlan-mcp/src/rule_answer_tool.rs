// SPDX-License-Identifier: Apache-2.0
//! The person's yes to a waiting rule change, asked inside their AI tool.
//!
//! `ask_to_sync_rules` puts Wenlan's waiting page-move offer in front of the
//! person: through the host's own prompt when the host offers one and runs on
//! this computer, otherwise on the card, whose "Turn on" button calls the
//! card-only `answer_rule_plan`, with the words to answer in Wenlan.
//! Which answers count is decided in one place,
//! [`crate::plan_answer::plan_answer_source`]; a plain call from the model
//! never turns anything on.

use std::collections::BTreeMap;
use std::time::Duration;

use rmcp::model::{
    CallToolResult, ContentBlock, ElicitRequestParams, ElicitationAction, ElicitationSchema, Meta,
};
use rmcp::service::{ElicitationMode, RoleServer};
use rmcp::{ErrorData as McpError, Peer};
use serde::Deserialize;
use wenlan_types::personal_rules::{
    AiToolAnswerReply, AiToolAnswerRequest, AiToolAnswerSource, AiToolPlanKind, AiToolUndoReply,
    AiToolUndoRequest, AiToolWaitingPlan,
};
use wenlan_types::rulesync::{
    AiToolRuleReview, AiToolRuleReviewAnswer, AiToolRuleReviews, PullbackAction, RulesSyncReport,
};
use wenlan_types::rulesync_skill::{
    AiToolSkillAnswerRequest, AiToolWaitingSkill, SaveSkillResult, SkillUndo,
};

use super::WenlanMcpServer;
use crate::client::WenlanError;
use crate::plan_answer::{
    plan_answer_source, AnswerSource, HostAnswer, AI_TOOL_MARKER, ASK_TOOL_NAME,
    CARD_ANSWER_TOOL_NAME,
};
use crate::updated::{display_client_name, WaitingPlanQuestion};

#[path = "rule_change_question.rs"]
mod rule_change_question;
pub(crate) use rule_change_question::change_question;
#[cfg(test)]
pub(crate) use rule_change_question::ChangeQuestion;

/// `with_skipped` asks for the tools a change leaves alone, `with_changes`
/// for changes an AI tool proposed, `with_also` for changes with steps under
/// "Also does". We can show unchanged blank lines between paragraphs too,
/// and `with_proposer` who proposed a change. A daemon from before these options ignores them.
const WAITING_PATH: &str = "/api/rules/personal/ai-tool/waiting?with_skipped=true&with_changes=true&with_also=true&with_kept_blanks=true&with_proposer=true";
const ANSWER_PATH: &str = "/api/rules/personal/ai-tool/answer";
const UNDO_PATH: &str = "/api/rules/personal/ai-tool/undo";
/// How long the host's prompt may wait for the person.
const HOST_PROMPT_TIMEOUT: Duration = Duration::from_secs(300);

pub(crate) const ONLY_YOU: &str = "Only you can answer this.";
/// The card says this itself; the tool says `NOT_ASKED_YET`. Kept so a test
/// holds the card to the same words.
#[cfg(test)]
pub(crate) const ANSWER_IN_WENLAN: &str = "Please answer it in Wenlan.";
/// Said over the web, where the card goes with the reply: some hosts show
/// it with buttons, others not at all.
pub(crate) const CARD_ASKS: &str = "The Wenlan card asks the person here if this AI tool shows \
     it; otherwise it waits for their yes on the Rules screen in the Wenlan app, or in a \
     terminal with `wenlan rules review`.";
/// Said to the AI tool when nothing was put in front of the person: it must
/// not tell them "it asked you in the app". The Rules screen and
/// `wenlan rules review` are where a waiting change shows.
pub(crate) const NOT_ASKED_YET: &str = "Nobody has been asked yet. It is waiting for the \
     person's yes on the Rules screen in the Wenlan app, or in a terminal with \
     `wenlan rules review`.";
/// The person closed the AI tool's own question without answering.
pub(crate) const LEFT_WAITING_HERE: &str =
    "Left waiting. Nothing changed. It is still waiting for \
     the person's yes on the Rules screen in the Wenlan app, or in a terminal with \
     `wenlan rules review`.";
pub(crate) const NOTHING_WAITING: &str = "No rule change is waiting for your answer.";
#[cfg(test)]
pub(crate) const LEFT_WAITING: &str =
    "Left waiting. Nothing changed, and you can turn it on in Wenlan whenever you like.";
pub(crate) const NO_ANSWER: &str =
    "No answer came, so nothing changed. It is still waiting for the person's yes on the Rules \
     screen in the Wenlan app, or in a terminal with `wenlan rules review`.";
pub(crate) const TURNED_ON: &str = "Turned on. Your rules now go to your tools and stay in sync.";
pub(crate) const ONLY_THE_PERSON: &str =
    "Only the person can turn this on. Ask them to answer it on the Rules screen in the Wenlan \
     app, or in a terminal with `wenlan rules review`.";
const GONE: &str =
    "This change is no longer waiting here. Check the Rules screen in the Wenlan app, or run \
     `wenlan rules review` in a terminal.";
const CHANGED: &str =
    "The change waiting is not the one that was shown. Ask again to see the current one.";
const NOT_TURNED_ON: &str =
    "Wenlan could not turn it on, so nothing changed. Answer it on the Rules screen in the \
     Wenlan app, or in a terminal with `wenlan rules review`.";
const NOT_REACHED: &str = "Wenlan could not be reached, so nothing changed.";
/// Without it an AI tool that never saw the box takes the change for one
/// nobody approved, and tells the person so.
pub(crate) const SAID_YES: &str =
    "The person said yes in the question box, which only they see, not you.";
pub(crate) const CHANGE_APPLIED: &str =
    "Changed: the person said yes in the question box, which only they see, not you. Your AI \
     tools get the new rules. The Rules page has no Undo for a change they said yes to; to take \
     it back they run `wenlan rules history list`, then `wenlan rules history restore` with the \
     version just before this change, which also takes back any later rule changes.";
/// [`CHANGE_APPLIED`] or [`TURNED_ON`] on a team's host when the
/// change rewrote a rule the team has a copy of: a yes in an AI tool never
/// changes the team's Rules (UX-RULE-SHARE-1), and the way to change it.
pub(crate) const CHANGE_APPLIED_TEAM_LEFT: &str =
    "Changed: the person said yes in the question box, which only they see, not you. Your AI \
     tools get the new rules. The Rules page has no Undo for a change they said yes to; to take \
     it back they run `wenlan rules history list`, then `wenlan rules history restore` with the \
     version just before this change, which also takes back any later rule changes. The team's copy of that rule was not changed: a \
     yes in an AI tool never changes the team's Rules. To change it too, share the rule again \
     in the Wenlan app, or in a terminal with `wenlan team rules share`.";
pub(crate) const TURNED_ON_TEAM_LEFT: &str =
    "Turned on. Your rules now go to your tools and stay in sync. The team's copy of that rule \
     was not changed: a yes in an AI tool never changes the team's Rules. To change it too, \
     share the rule again in the Wenlan app, or in a terminal with `wenlan team rules share`.";
pub(crate) const CHANGE_LEFT_WAITING: &str =
    "Left waiting. Nothing changed, and you can answer it on the Rules screen in the Wenlan \
     app, or in a terminal with `wenlan rules review`.";
const NOT_CHANGED: &str =
    "Wenlan could not make the change, so nothing changed. Answer it on the Rules screen in the \
     Wenlan app, or in a terminal with `wenlan rules review`.";
/// The proposed skills the question box can show; a daemon from before it
/// has no such route, and nothing is asked.
const SKILL_WAITING_PATH: &str = "/api/skills/registry/ai-tool/waiting";
const SKILL_ANSWER_PATH: &str = "/api/skills/registry/ai-tool/answer";
const REVIEW_WAITING_PATH: &str = "/api/rules/review/ai-tool/waiting";
const REVIEW_ANSWER_PATH: &str = "/api/rules/review/ai-tool/answer";
pub(crate) const SKILL_SAVED: &str =
    "Saved: the person said yes in the question box, which only they see, not you. Your AI \
     tools get the skill.";
const SKILL_NOT_SAVED: &str =
    "Wenlan could not save the skill, so nothing changed. Answer it on the Rules screen in the Wenlan app, or in a terminal with `wenlan rules review`.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AskToSyncRulesParams {}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnswerRulePlanParams {
    /// The waiting change, exactly as the card received it.
    pub plan_id: String,
    /// The change's fingerprint, exactly as the card received it.
    pub fingerprint: String,
}

/// "Send your 3 rules to Claude Code and Codex and keep them in sync?"
pub(crate) fn question(plan: &AiToolWaitingPlan, this_tool: &str) -> String {
    let (rules, them) = if plan.rule_count == 1 {
        ("1 rule".to_string(), "it")
    } else {
        (format!("{} rules", plan.rule_count), "them")
    };
    let mut tools: Vec<String> = Vec::new();
    for tool in &plan.tools {
        let name = display_client_name(tool, None);
        if !tools.contains(&name) {
            tools.push(name);
        }
    }
    let mut skipped: Vec<String> = Vec::new();
    for tool in &plan.skipped_tools {
        let name = display_client_name(tool, None);
        if !skipped.contains(&name) {
            skipped.push(name);
        }
    }
    tools.retain(|tool| !skipped.contains(tool));
    if tools.is_empty() {
        // Only a plan no tool is named for: one that skips every tool is
        // never asked about (`waiting_rule_plan`).
        tools.push(this_tool.to_string());
    }
    let ask = format!(
        "Send your {rules} to {} and keep {them} in sync?",
        join_names(&tools)
    );
    let asked = match skipped.as_slice() {
        [] => ask,
        [one] => format!(
            "{ask} {one} is not changed by this: it has something to review. {OTHERS_GET_IT}"
        ),
        _ => format!(
            "{ask} {} are not changed by this: they have something to review. {OTHERS_GET_IT}",
            join_names(&skipped)
        ),
    };
    let mut lines = vec![asked];
    push_also_does(&mut lines, plan);
    lines.join("\n")
}

/// What Apply also does, as the CLI card lists it.
fn push_also_does(lines: &mut Vec<String>, plan: &AiToolWaitingPlan) {
    if plan.also_does.is_empty() {
        return;
    }
    lines.push(String::new());
    lines.push("Also does:".to_string());
    lines.extend(plan.also_does.iter().map(|line| format!("  {line}")));
}

/// Said after the skipped tools, as the CLI and the app say it.
const OTHERS_GET_IT: &str = "Your other tools get the change.";

/// A plan whose every tool is skipped reaches no one, and Apply refuses it.
fn reaches_a_tool(plan: &AiToolWaitingPlan) -> bool {
    plan.tools
        .iter()
        .any(|tool| !plan.skipped_tools.contains(tool))
        || plan.skipped_tools.is_empty()
}

fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// "Add the skill run-tests to Claude Code and Codex?" with every line of
/// each file it adds or changes, in place. `None` when any file cannot be
/// shown whole: the person answers it in Wenlan.
pub(crate) fn skill_question(skill: &AiToolWaitingSkill) -> Option<String> {
    let tools = join_names(&skill.tools);
    let mut lines = vec![if skill.new_skill {
        format!("Add the skill {} to {tools}?", skill.name)
    } else {
        format!("Change the skill {} in {tools}?", skill.name)
    }];
    for file in &skill.files {
        lines.push(String::new());
        lines.push(file.title());
        lines.extend(file.shown_lines()?);
    }
    (!skill.tools.is_empty() && !skill.files.is_empty()).then(|| lines.join("\n"))
}

/// The card's choices in the order the Rules screen shows them (Use in all
/// tools first, UX-SKILL-20), each named for what it does.
fn review_choices(card: &AiToolRuleReview) -> Vec<(String, PullbackAction)> {
    let rank = |action: &PullbackAction| match action {
        PullbackAction::AllTools => 0,
        PullbackAction::ToolOnly => 1,
        PullbackAction::Revert => 2,
        PullbackAction::Dismiss => 3,
    };
    let mut answers = card.answers.clone();
    answers.sort_by_key(rank);
    answers
        .iter()
        .map(|action| {
            let label = match action {
                PullbackAction::AllTools => "Use in all tools".to_string(),
                PullbackAction::ToolOnly => format!("Keep in {} only", card.tool),
                PullbackAction::Revert if card.leaves_shared => {
                    "Put the shared rules back".to_string()
                }
                PullbackAction::Revert => format!("Put {}'s rules file back", card.tool),
                PullbackAction::Dismiss => "No".to_string(),
            };
            (label, *action)
        })
        .collect()
}

/// Said where the box has no choice that puts a hand edit back.
const PUT_BACK_ELSEWHERE: &str =
    "To put it back instead: `wenlan rules review`, or the Rules screen.";

/// The words to ask with, or `None` when the box would cut them: the change
/// line by line, or an edit of one rule in one line, which the box wraps.
fn review_question(card: &AiToolRuleReview) -> Option<String> {
    // Nothing in only the changed lines says where an added one sits.
    if card.only_changed_lines && card.before.trim().is_empty() {
        return None;
    }
    let listed = wenlan_types::personal_rules::review_question_lines(
        &card.before,
        &card.after,
        !card.only_changed_lines,
    )?;
    let one_line =
        rule_change_question::one_hand_edit(&card.before, &card.after, !card.only_changed_lines);
    // Without room for where else to put it back, the reply to "Leave it
    // waiting" still says it.
    [true, false].into_iter().find_map(|put_back| {
        let wrapped = one_line
            .clone()
            .map(|said| review_said(card, vec![said], put_back).replace('\n', " "));
        [Some(review_said(card, listed.clone(), put_back)), wrapped]
            .into_iter()
            .flatten()
            .find(|question| shows_whole(question))
    })
}

/// The box holds four rows, so the words around the change are few: only the
/// person sees it, and it need not say that only they can answer.
fn review_said(card: &AiToolRuleReview, change: Vec<String>, put_back: bool) -> String {
    let mut lines = vec![card.reason.clone()];
    lines.extend(change);
    if card.leaves_shared {
        lines.push(format!(
            "Kept in {} only: no more rule updates there.",
            card.tool
        ));
    }
    if card.only_changed_lines && put_back {
        lines.push(PUT_BACK_ELSEWHERE.to_string());
    }
    if card.tool_only_moves {
        lines.push(format!(
            "Keeping it in {} only moves your added lines below the shared rules. No line is removed.",
            card.tool
        ));
    }
    lines.join("\n")
}

fn review_not_asked(waiting: &AiToolRuleReviews) -> String {
    let noun = if waiting.count == 1 {
        "question waits"
    } else {
        "questions wait"
    };
    format!("{} rule {noun}. {} {ONLY_YOU} Answer on the Rules screen in Wenlan or run `wenlan rules review`.",
        waiting.count, waiting.first_reason.as_deref().unwrap_or("A rule change needs your review."))
}

/// Picked beforehand, so Enter alone changes nothing.
const LEAVE_IT: &str = "Leave it waiting";

async fn ask_review(peer: &Peer<RoleServer>, card: &AiToolRuleReview) -> Option<PullbackAction> {
    use rmcp::model::{EnumSchema, PrimitiveSchemaDefinition};
    let choices = review_choices(card);
    let mut labels: Vec<String> = choices.iter().map(|(label, _)| label.clone()).collect();
    labels.push(LEAVE_IT.into());
    let mut schema = ElicitationSchema::new(BTreeMap::new());
    schema.properties.insert(
        "choice".into(),
        PrimitiveSchemaDefinition::Enum(
            EnumSchema::builder(labels)
                .with_default(LEAVE_IT)
                .expect("one of the choices")
                .build(),
        ),
    );
    schema.required = Some(vec!["choice".into()]);
    let params = ElicitRequestParams::FormElicitationParams {
        meta: None,
        message: review_question(card)?,
        requested_schema: schema,
    };
    let result = peer
        .create_elicitation_with_timeout(params, Some(HOST_PROMPT_TIMEOUT))
        .await
        .ok()?;
    if result.action != ElicitationAction::Accept
        || plan_answer_source(ASK_TOOL_NAME, None, Some(HostAnswer::Accept)).is_err()
    {
        return None;
    }
    let choice = result.content.as_ref()?.get("choice")?.as_str()?;
    choices
        .into_iter()
        .find_map(|(label, action)| (label == choice).then_some(action))
}

fn text(message: &str) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(message)])
}

fn refusal(message: &str) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message)])
}

/// Ask through the host's own prompt. `None` when no answer came.
pub(super) async fn ask_host(peer: &Peer<RoleServer>, question: &str) -> Option<HostAnswer> {
    ask_form(peer, host_question(question)).await
}

/// What Claude Code shows of a question in an 80-column window, measured in
/// 2.1.332. It cuts each line of a longer text at the window's edge, wraps a
/// text of one line, and past four rows folds all but three away with no key
/// to open them. Codex wraps, and shows more.
const BOX_ROWS: usize = 4;
const BOX_COLUMNS: usize = 72;

/// Whether the person sees all of `question` before they answer it. One the
/// box would cut is never asked there: it waits in Wenlan.
pub(crate) fn shows_whole(question: &str) -> bool {
    if question
        .chars()
        .any(|c| c != ' ' && c != '\n' && (c.is_control() || c.is_whitespace()))
    {
        return false;
    }
    let lines: Vec<&str> = question.lines().collect();
    match lines.as_slice() {
        // A run of spaces could push the words after it out of sight.
        [one] => !one.contains("  ") && wrapped_rows(one) <= BOX_ROWS,
        lines => lines.len() <= BOX_ROWS && lines.iter().all(|line| columns(line) <= BOX_COLUMNS),
    }
}

/// Chinese and other wide letters take two columns.
fn columns(text: &str) -> usize {
    text.chars().map(|c| 1 + usize::from(!c.is_ascii())).sum()
}

/// The rows one line takes when it wraps at words. A word longer than a row
/// starts on its own row and is broken.
fn wrapped_rows(line: &str) -> usize {
    let (mut rows, mut used) = (1, 0);
    for word in line.split(' ') {
        let width = columns(word);
        if used > 0 && used + 1 + width <= BOX_COLUMNS {
            used += 1 + width;
            continue;
        }
        rows += usize::from(used > 0) + width.saturating_sub(1) / BOX_COLUMNS;
        used = width - width.saturating_sub(1) / BOX_COLUMNS * BOX_COLUMNS;
    }
    rows
}

/// A question of one line stays one line, which the box wraps, not cuts.
fn host_question(question: &str) -> String {
    let gap = if question.contains('\n') { "\n" } else { " " };
    format!("{question}{gap}{ONLY_YOU}")
}

const CHOOSE_YES: &str = "Yes";
const CHOOSE_NO: &str = "Not now";

/// The person must pick "Yes" in the form: a box can come up while they type,
/// and a stray Enter must not approve it. Codex starts on the first choice
/// unless told another, so "Not now" is picked beforehand.
async fn ask_form(peer: &Peer<RoleServer>, message: String) -> Option<HostAnswer> {
    use rmcp::model::{EnumSchema, PrimitiveSchemaDefinition};
    let answers = vec![CHOOSE_YES.to_string(), CHOOSE_NO.to_string()];
    let mut schema = ElicitationSchema::new(BTreeMap::new());
    schema.properties.insert(
        "answer".into(),
        PrimitiveSchemaDefinition::Enum(
            EnumSchema::builder(answers)
                .title("Your answer")
                .with_default(CHOOSE_NO)
                .expect("one of the answers")
                .build(),
        ),
    );
    schema.required = Some(vec!["answer".into()]);
    let params = ElicitRequestParams::FormElicitationParams {
        meta: None,
        message,
        requested_schema: schema,
    };
    match peer
        .create_elicitation_with_timeout(params, Some(HOST_PROMPT_TIMEOUT))
        .await
    {
        Ok(result) => match result.action {
            ElicitationAction::Accept
                if result.content.as_ref().and_then(|v| v["answer"].as_str())
                    == Some(CHOOSE_YES) =>
            {
                Some(HostAnswer::Accept)
            }
            ElicitationAction::Accept | ElicitationAction::Decline => Some(HostAnswer::Decline),
            _ => Some(HostAnswer::Cancel),
        },
        Err(error) => {
            tracing::debug!(%error, "The host's prompt gave no answer");
            None
        }
    }
}

impl WenlanMcpServer {
    async fn waiting_plans(&self) -> Result<Vec<AiToolWaitingPlan>, WenlanError> {
        self.client
            .get_with_header(WAITING_PATH, AI_TOOL_MARKER.0, AI_TOOL_MARKER.1)
            .await
    }

    async fn waiting_rule_plan(&self) -> Result<Option<AiToolWaitingPlan>, WenlanError> {
        Ok(self
            .waiting_plans()
            .await?
            .into_iter()
            .filter(|plan| plan.kind == AiToolPlanKind::SyncOffer)
            .filter(reaches_a_tool)
            .max_by_key(|plan| plan.expires_at))
    }

    /// Relay the person's yes. Only called once `plan_answer_source` said
    /// where it came from.
    async fn relay_answer(
        &self,
        source: AnswerSource,
        plan_id: String,
        fingerprint: String,
    ) -> Result<AiToolAnswerReply, &'static str> {
        tracing::debug!(
            ?source,
            "Relaying the person's answer to a waiting rule change"
        );
        let request = AiToolAnswerRequest {
            plan_id,
            fingerprint,
            source: match source {
                AnswerSource::HostPrompt => AiToolAnswerSource::HostPrompt,
                AnswerSource::CardButton => AiToolAnswerSource::CardButton,
            },
        };
        match self
            .client
            .post_with_header::<_, AiToolAnswerReply>(
                ANSWER_PATH,
                &request,
                AI_TOOL_MARKER.0,
                AI_TOOL_MARKER.1,
            )
            .await
        {
            Ok(reply) => Ok(reply),
            Err(WenlanError::Api {
                status: 404 | 422, ..
            }) => Err(GONE),
            Err(WenlanError::Api { status: 409, .. }) => Err(CHANGED),
            Err(_) => Err(NOT_TURNED_ON),
        }
    }

    /// Ask the person, in the host's own question box on this computer,
    /// about a change an AI tool just proposed, and apply it on their yes.
    /// The words to say, and the version an applied change made.
    /// `None` when the box does not reach the person or the change is not
    /// one to ask about here: it waits in Wenlan as before.
    pub(super) async fn ask_about_proposed_change(
        &self,
        peer: &Peer<RoleServer>,
        plan_id: &str,
    ) -> Option<Result<(&'static str, Option<String>), &'static str>> {
        if !self.host_prompt_reaches_the_person(peer) {
            return None;
        }
        let plan = self
            .waiting_plans()
            .await
            .ok()?
            .into_iter()
            .find(|plan| plan.id == plan_id && plan.kind == AiToolPlanKind::Change)?;
        let question = change_question(&plan)?.for_the_box()?;
        let answer = ask_form(peer, question).await;
        let Some(answer) = answer else {
            return Some(Ok((NO_ANSWER, None)));
        };
        Some(
            match plan_answer_source(ASK_TOOL_NAME, None, Some(answer)) {
                Ok(source) => self
                    .relay_answer(source, plan.id, plan.fingerprint)
                    .await
                    .map(|reply| {
                        let said = if reply.team_copy_left {
                            CHANGE_APPLIED_TEAM_LEFT
                        } else {
                            CHANGE_APPLIED
                        };
                        (said, Some(reply.summary.id))
                    })
                    .map_err(|refused| {
                        if refused == NOT_TURNED_ON {
                            NOT_CHANGED
                        } else {
                            refused
                        }
                    }),
                Err(_) => Ok((CHANGE_LEFT_WAITING, None)),
            },
        )
    }

    /// Ask the person, in the host's own question box on this computer,
    /// about a skill an AI tool just proposed, and accept it on their yes.
    /// `None` when the box does not reach the person or the skill is not one
    /// to ask about here: it waits in Wenlan as before. A no leaves it
    /// waiting; it is never dismissed for the person.
    pub(super) async fn ask_about_proposed_skill(
        &self,
        peer: &Peer<RoleServer>,
        id: &str,
    ) -> Option<Result<(&'static str, Option<SkillUndo>), &'static str>> {
        if !self.host_prompt_reaches_the_person(peer) {
            return None;
        }
        let skill = self
            .client
            .get_with_header::<Vec<AiToolWaitingSkill>>(
                SKILL_WAITING_PATH,
                AI_TOOL_MARKER.0,
                AI_TOOL_MARKER.1,
            )
            .await
            .ok()?
            .into_iter()
            .find(|skill| skill.id == id)?;
        let question =
            skill_question(&skill).filter(|question| shows_whole(&host_question(question)))?;
        let Some(answer) = ask_host(peer, &question).await else {
            return Some(Ok((NO_ANSWER, None)));
        };
        let Ok(AnswerSource::HostPrompt) = plan_answer_source(ASK_TOOL_NAME, None, Some(answer))
        else {
            return Some(Ok((CHANGE_LEFT_WAITING, None)));
        };
        tracing::debug!("Relaying the person's answer to a proposed skill");
        let request = AiToolSkillAnswerRequest {
            id: skill.id,
            token: skill.token,
            source: AiToolAnswerSource::HostPrompt,
        };
        Some(
            match self
                .client
                .post_with_header::<_, SaveSkillResult>(
                    SKILL_ANSWER_PATH,
                    &request,
                    AI_TOOL_MARKER.0,
                    AI_TOOL_MARKER.1,
                )
                .await
            {
                Ok(SaveSkillResult::Saved { undo, .. }) => Ok((SKILL_SAVED, undo)),
                Ok(_) => Err(SKILL_NOT_SAVED),
                Err(WenlanError::Api {
                    status: 404 | 422, ..
                }) => Err(GONE),
                Err(WenlanError::Api { status: 409, .. }) => Err(CHANGED),
                Err(_) => Err(SKILL_NOT_SAVED),
            },
        )
    }

    /// Take back one rule or skill change for the person's press on a card.
    pub(super) async fn relay_undo(
        &self,
        request: &AiToolUndoRequest,
    ) -> Result<bool, WenlanError> {
        self.client
            .post_with_header::<_, AiToolUndoReply>(
                UNDO_PATH,
                request,
                AI_TOOL_MARKER.0,
                AI_TOOL_MARKER.1,
            )
            .await
            .map(|reply| reply.undone)
    }

    fn this_tool_name(&self, peer: &Peer<RoleServer>) -> String {
        match peer.peer_info() {
            Some(info) => {
                display_client_name(&info.client_info.name, info.client_info.title.as_deref())
            }
            None => display_client_name(&self.agent_identity.current(), None),
        }
    }

    /// The host's own prompt is used only by a tool on this computer. A web
    /// connection reaches this server only through a connector profile, which
    /// Wenlan fixes when it starts that server (`--tool-profile web-write`) and
    /// no request can change. Over the web, the relay forwards no answer to a
    /// prompt anyway, so asking would only wait out the timeout; the card and
    /// "answer in Wenlan" are the answer there.
    pub(super) fn host_prompt_reaches_the_person(&self, peer: &Peer<RoleServer>) -> bool {
        !crate::serve::is_connector_profile(self.tool_profile)
            && peer
                .supported_elicitation_modes()
                .contains(&ElicitationMode::Form)
    }

    pub(super) async fn ask_to_sync_rules_impl(
        &self,
        peer: &Peer<RoleServer>,
    ) -> Result<CallToolResult, McpError> {
        let plan = match self.waiting_rule_plan().await {
            Ok(Some(plan)) => plan,
            Ok(None) => {
                let plans = match self.waiting_plans().await {
                    Ok(plans) => plans,
                    Err(_) => return Ok(refusal(NOT_REACHED)),
                };
                if let Some(plan) = plans
                    .iter()
                    .find(|plan| plan.kind == AiToolPlanKind::Change)
                {
                    if let Some(answer) = self.ask_about_proposed_change(peer, &plan.id).await {
                        return Ok(match answer {
                            Ok((message, _)) => text(message),
                            Err(message) => refusal(message),
                        });
                    }
                }
                let waiting = match self
                    .client
                    .get_with_header::<AiToolRuleReviews>(
                        REVIEW_WAITING_PATH,
                        AI_TOOL_MARKER.0,
                        AI_TOOL_MARKER.1,
                    )
                    .await
                {
                    Ok(waiting) => waiting,
                    Err(WenlanError::Api { status: 404, .. }) => AiToolRuleReviews {
                        count: 0,
                        first_reason: None,
                        first_askable: false,
                        cards: Vec::new(),
                    },
                    Err(_) => return Ok(refusal(NOT_REACHED)),
                };
                if waiting.count == 0 {
                    if plans.iter().any(|plan| plan.kind == AiToolPlanKind::Change) {
                        return Ok(text(&format!("1 rule question waits. A proposed rule change needs your review. {ONLY_YOU} Answer on the Rules screen in Wenlan or run `wenlan rules review`.")));
                    }
                    return Ok(text(NOTHING_WAITING));
                }
                if !self.host_prompt_reaches_the_person(peer)
                    || !waiting.first_askable
                    || waiting.cards.first().and_then(review_question).is_none()
                {
                    return Ok(text(&review_not_asked(&waiting)));
                }
                let card = &waiting.cards[0];
                let Some(choice) = ask_review(peer, card).await else {
                    return Ok(text(CHANGE_LEFT_WAITING));
                };
                let request = AiToolRuleReviewAnswer {
                    id: card.id.clone(),
                    token: card.token.clone(),
                    choice,
                    source: AiToolAnswerSource::HostPrompt,
                };
                return Ok(
                    match self
                        .client
                        .post_with_header::<_, RulesSyncReport>(
                            REVIEW_ANSWER_PATH,
                            &request,
                            AI_TOOL_MARKER.0,
                            AI_TOOL_MARKER.1,
                        )
                        .await
                    {
                    Ok(report) if !report.blocked.is_empty() => text(
                        "Answered, but some tools need attention. Check the Rules screen in Wenlan or run `wenlan rules review`.",
                    ),
                    Ok(_) => text("Answered. Your rule review was applied."),
                        Err(WenlanError::Api { status: 409, .. }) => refusal(CHANGED),
                        Err(_) => refusal(NOT_CHANGED),
                    },
                );
            }
            Err(_) => return Ok(refusal(NOT_REACHED)),
        };
        let question = question(&plan, &self.this_tool_name(peer));
        if !self.host_prompt_reaches_the_person(peer) || !shows_whole(&host_question(&question)) {
            // Over the web the in-tool card is shown and asks the person itself.
            let said = if crate::serve::is_connector_profile(self.tool_profile) {
                CARD_ASKS
            } else {
                NOT_ASKED_YET
            };
            let mut result = text(&format!("{question} {ONLY_YOU} {said}"));
            crate::updated::attach_waiting_plan(
                &mut result,
                WaitingPlanQuestion {
                    question,
                    plan_id: plan.id,
                    fingerprint: plan.fingerprint,
                    answer_tool: CARD_ANSWER_TOOL_NAME.to_string(),
                },
            )?;
            return Ok(result);
        }
        let Some(answer) = ask_host(peer, &question).await else {
            return Ok(text(NO_ANSWER));
        };
        match plan_answer_source(ASK_TOOL_NAME, None, Some(answer)) {
            Ok(source) => Ok(self.answered(source, plan.id, plan.fingerprint).await),
            Err(_) => Ok(text(LEFT_WAITING_HERE)),
        }
    }

    pub(super) async fn answer_rule_plan_impl(
        &self,
        meta: &Meta,
        params: AnswerRulePlanParams,
    ) -> Result<CallToolResult, McpError> {
        match plan_answer_source(CARD_ANSWER_TOOL_NAME, Some(meta), None) {
            Ok(source @ AnswerSource::CardButton) => {
                // The card's button answers Wenlan's sync offer only; a
                // change an AI tool proposed is asked in the host's own box.
                match self.waiting_plans().await {
                    Ok(plans)
                        if plans.iter().any(|plan| {
                            plan.id == params.plan_id && plan.kind == AiToolPlanKind::SyncOffer
                        }) =>
                    {
                        Ok(self
                            .answered(source, params.plan_id, params.fingerprint)
                            .await)
                    }
                    Ok(_) => Ok(refusal(GONE)),
                    Err(_) => Ok(refusal(NOT_REACHED)),
                }
            }
            _ => Ok(refusal(ONLY_THE_PERSON)),
        }
    }

    async fn answered(
        &self,
        source: AnswerSource,
        plan_id: String,
        fingerprint: String,
    ) -> CallToolResult {
        match self.relay_answer(source, plan_id, fingerprint).await {
            Ok(reply) => {
                let mut message = if reply.team_copy_left {
                    TURNED_ON_TEAM_LEFT
                } else {
                    TURNED_ON
                }
                .to_owned();
                // The card's button is not the box, and the card reads these words.
                if matches!(source, AnswerSource::HostPrompt) {
                    message = format!("{SAID_YES} {message}");
                }
                for notice in reply.mcp_key_notices {
                    message.push('\n');
                    message.push_str(&notice);
                }
                text(&message)
            }
            Err(refused) => refusal(refused),
        }
    }
}
