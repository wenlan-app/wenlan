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
    AiToolSkillAnswerRequest, AiToolWaitingSkill, SaveSkillResult, SkillPick, SkillUndo,
};

use super::change_card::CARD_READ_DEADLINE;
use super::{message_card, WenlanMcpServer};
use crate::client::{OpenItem, WenlanClient, WenlanError, TOOL_SYNC_OFF};
use crate::plan_answer::{
    plan_answer_source, AnswerSource, HostAnswer, AI_TOOL_MARKER, ASK_TOOL_NAME,
    CARD_ANSWER_TOOL_NAME,
};
use crate::updated::{display_client_name, WaitingPlanQuestion};
use wenlan_types::receipt::{UpdatedItem, UpdatedKind};

#[path = "rule_change_question.rs"]
mod rule_change_question;
#[path = "skill_wording_question.rs"]
pub(crate) mod skill_wording_question;
pub(crate) use rule_change_question::change_question;
#[cfg(test)]
pub(crate) use rule_change_question::ChangeQuestion;

/// `with_skipped` asks for the tools a change leaves alone, `with_changes`
/// for changes an AI tool proposed, `with_also` for changes with steps under
/// "Also does". We can show unchanged blank lines between paragraphs too,
/// `with_proposer` who proposed a change, and `with_unshown` changes to count
/// though the box can't show them (they come with no text). A daemon from before these options ignores them.
const WAITING_PATH: &str = "/api/rules/personal/ai-tool/waiting?with_skipped=true&with_changes=true&with_also=true&with_kept_blanks=true&with_proposer=true&with_unshown=true&with_long=true";
const ANSWER_PATH: &str = "/api/rules/personal/ai-tool/answer";
const UNDO_PATH: &str = "/api/rules/personal/ai-tool/undo";
/// How long the host's prompt may wait for the person.
const HOST_PROMPT_TIMEOUT: Duration = Duration::from_secs(300);
#[cfg(test)]
thread_local! {
    pub(super) static NEXT_PROMPT_TIMEOUT: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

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
const SKILLS_UNCHECKED: &str =
    "Wenlan could not check whether a skill is waiting here. Check the Skills screen in the \
     Wenlan app, or run `wenlan skills review` in a terminal.";
const REVIEWS_UNCHECKED: &str =
    "Wenlan could not check whether a rule review is waiting. Check the Rules screen in the \
     Wenlan app, or run `wenlan rules review` in a terminal.";
const OUT_OF_DATE: &str =
    "Your rules changed since this was proposed, so it no longer fits and nothing changed. It is \
     off the list. If it is still wanted, propose it again.";
const NOT_TURNED_ON: &str =
    "Wenlan could not turn it on, so nothing changed. Answer it on the Rules screen in the \
     Wenlan app, or in a terminal with `wenlan rules review`.";
const NOT_REACHED: &str = "Wenlan could not be reached, so nothing changed.";
/// The yes was sent, and nothing says whether it went through.
pub(crate) const MAY_HAVE_CHANGED: &str =
    "Wenlan stopped answering after the person said yes, so the change may or may not be in \
     place. Check with read_personal_rules or read_skill before you say which, and before you \
     propose it again.";
/// Without it an AI tool that never saw the box takes the change for one
/// nobody approved, and tells the person so.
pub(crate) const SAID_YES: &str =
    "The person said yes in the question box, which only they see, not you.";
pub(crate) const CHANGE_APPLIED: &str =
    "Changed: the person said yes in the question box, which only they see, not you. Your AI \
     tools get the new rules. The person can take it back with Undo, on Wenlan's card where one \
     shows it or on the Rules page, or with `wenlan undo` in a terminal.";
/// [`CHANGE_APPLIED`] or [`TURNED_ON`] on a team's host when the
/// change rewrote a rule the team has a copy of: a yes in an AI tool never
/// changes the team's Rules (UX-RULE-SHARE-1), and the way to change it.
pub(crate) const CHANGE_APPLIED_TEAM_LEFT: &str =
    "Changed: the person said yes in the question box, which only they see, not you. Your AI \
     tools get the new rules. The person can take it back with Undo, on Wenlan's card where one \
     shows it or on the Rules page, or with `wenlan undo` in a terminal. The team's copy of that rule was not changed: a \
     yes in an AI tool never changes the team's Rules. To change it too, share the rule again \
     in the Wenlan app, or in a terminal with `wenlan team rules share`.";
/// The two above for a change that keeps no Undo of its own.
pub(crate) const CHANGE_APPLIED_NO_UNDO: &str =
    "Changed: the person said yes in the question box, which only they see, not you. Your AI \
     tools get the new rules. Undo on Wenlan's card, where one shows it, takes back only this \
     change. The Rules page has no Undo for it; there they \
     run `wenlan rules history list`, then `wenlan rules history restore` with the version just \
     before it, which also takes back any later rule changes.";
pub(crate) const CHANGE_APPLIED_NO_UNDO_TEAM_LEFT: &str =
    "Changed: the person said yes in the question box, which only they see, not you. Your AI \
     tools get the new rules. Undo on Wenlan's card, where one shows it, takes back only this \
     change. The Rules page has no Undo for it; there they \
     run `wenlan rules history list`, then `wenlan rules history restore` with the version just \
     before it, which also takes back any later rule changes. The team's copy of that rule was not changed: a \
     yes in an AI tool never changes the team's Rules. To change it too, share the rule again \
     in the Wenlan app, or in a terminal with `wenlan team rules share`.";
/// Said after an answered rule review that rewrote a rule the team has a
/// copy of (UX-RULE-SHARE-1).
pub(crate) const REVIEW_TEAM_LEFT: &str =
    "The team's copy of that rule was not changed: a yes in an AI tool never changes the team's \
     Rules. To change it too, share the rule again in the Wenlan app, or in a terminal with \
     `wenlan team rules share`.";
/// Every reply that says the change went on.
pub(crate) const CHANGE_APPLIED_WORDS: [&str; 4] = [
    CHANGE_APPLIED,
    CHANGE_APPLIED_TEAM_LEFT,
    CHANGE_APPLIED_NO_UNDO,
    CHANGE_APPLIED_NO_UNDO_TEAM_LEFT,
];
pub(crate) const TURNED_ON_TEAM_LEFT: &str =
    "Turned on. Your rules now go to your tools and stay in sync. The team's copy of that rule \
     was not changed: a yes in an AI tool never changes the team's Rules. To change it too, \
     share the rule again in the Wenlan app, or in a terminal with `wenlan team rules share`.";
pub(crate) const CHANGE_LEFT_WAITING: &str =
    "Left waiting. Nothing changed. The person did not say yes, so tell them it was not done. They \
     can ask for it here again whenever they like, or answer it on the Rules or Skills screen in the Wenlan app, or in a terminal with `wenlan rules review`.";
const NOT_CHANGED: &str =
    "Wenlan could not make the change, so nothing changed. Answer it on the Rules screen in the \
     Wenlan app, or in a terminal with `wenlan rules review`.";
/// The proposed skills, those the question box can't show without files; a daemon from before it
/// has no such route, and nothing is asked.
const SKILL_WAITING_PATH: &str =
    "/api/skills/registry/ai-tool/waiting?with_unshown=true&with_wordings=true";
const SKILL_ANSWER_PATH: &str = "/api/skills/registry/ai-tool/answer";
const REVIEW_WAITING_PATH: &str = "/api/rules/review/ai-tool/waiting?tool_edits_only=true";
const REVIEW_ANSWER_PATH: &str = "/api/rules/review/ai-tool/answer";
pub(crate) const SKILL_SAVED: &str =
    "Saved: the person said yes in the question box, which only they see, not you. Your AI \
     tools get the skill.";
const WORDING_USED: &str =
    "Saved: the person picked this wording in the question box, which only they see, not you. \
     Every tool that has the skill now has it. Undo is on the Skills screen in Wenlan and in \
     `wenlan rules review`.";
const KEPT_OWN: &str =
    "Answered: the person chose to keep each tool's own wording. Nothing was written, and it is \
     asked again only when one of them changes.";
const SKILL_NOT_SAVED: &str =
    "Wenlan could not save the skill, so nothing changed. Answer it on the Rules screen in the Wenlan app, or in a terminal with `wenlan rules review`.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AskToSyncRulesParams {
    /// Ask about this one waiting rule change or skill only, by its id.
    /// Leave out to ask about each one waiting.
    #[serde(default)]
    pub id: Option<String>,
}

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

pub(super) fn join_names(names: &[String]) -> String {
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

/// Why the box did not come up. `scripts/product_check.py` looks for it.
const TOO_LONG_HERE: &str = "This question can't be shown whole here.";

/// A yes to a change that no longer fits what was shown: it stays on the list.
const STILL_WAITING: &str = "The rules or AI tools changed after this was suggested, so nothing was changed. It is still waiting, and you can propose it anew if the person wants.";

fn out_of_date_but_waiting(error: &WenlanError) -> bool {
    matches!(error, WenlanError::Api { status: 409, reason: Some(reason) }
        if reason == wenlan_types::personal_rules::refusal::WAITING_PLAN_OUT_OF_DATE)
}

#[test]
fn rule_answer_stale_waiting_plan_says_it_is_still_waiting() {
    let refused = |reason: &str| {
        out_of_date_but_waiting(&WenlanError::Api {
            status: 409,
            reason: Some(reason.into()),
        })
    };
    assert!(refused(
        wenlan_types::personal_rules::refusal::WAITING_PLAN_OUT_OF_DATE
    ));
    assert!(!refused("Something else."));
}

/// Why a yes did not go through: `refused` when Wenlan said no to it.
fn yes_failed(error: &WenlanError, refused: &'static str) -> &'static str {
    match error {
        WenlanError::Unreachable(_) => NOT_REACHED,
        WenlanError::NoAnswer | WenlanError::Deserialize | WenlanError::ResponseTooLarge => {
            MAY_HAVE_CHANGED
        }
        _ => refused,
    }
}

/// The AI tool never sees the box, so it is told what the question was and
/// that it is a choice, not a yes: else it makes one up for the person.
fn review_left_waiting(card: &AiToolRuleReview) -> String {
    let choices: Vec<String> = review_choices(card)
        .into_iter()
        .map(|(label, _)| format!("“{label}”"))
        .collect();
    let elsewhere = if card.only_changed_lines {
        format!(" {PUT_BACK_ELSEWHERE}")
    } else {
        String::new()
    };
    CHANGE_LEFT_WAITING.replacen(
        "Nothing changed.",
        &format!(
            "Nothing changed. The question: {} Only the person can \
             answer, and picks {}.{elsewhere}",
            card.reason,
            choices.join(" or ")
        ),
        1,
    )
}

/// Picked beforehand, so Enter alone changes nothing.
const LEAVE_IT: &str = "Leave it waiting";

async fn ask_review(peer: &Peer<RoleServer>, card: &AiToolRuleReview) -> Option<PullbackAction> {
    ask_choice(peer, review_question(card)?, review_choices(card))
        .await
        .ok()
}

/// Ask for one of `choices`. The error is how the box ended without a pick,
/// `None` when no answer came.
async fn ask_choice<Pick>(
    peer: &Peer<RoleServer>,
    message: String,
    choices: Vec<(String, Pick)>,
) -> Result<Pick, Option<HostAnswer>> {
    use rmcp::model::{EnumSchema, PrimitiveSchemaDefinition};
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
        message,
        requested_schema: schema,
    };
    let result = peer
        .create_elicitation_with_timeout(params, Some(HOST_PROMPT_TIMEOUT))
        .await
        .map_err(|error| {
            tracing::debug!(%error, "The host's prompt gave no answer");
            None
        })?;
    match result.action {
        ElicitationAction::Accept => {}
        ElicitationAction::Decline => return Err(Some(HostAnswer::Decline)),
        _ => return Err(Some(HostAnswer::Cancel)),
    }
    if plan_answer_source(ASK_TOOL_NAME, None, Some(HostAnswer::Accept)).is_err() {
        return Err(Some(HostAnswer::Decline));
    }
    let choice = result
        .content
        .as_ref()
        .and_then(|content| content.get("choice")?.as_str());
    choices
        .into_iter()
        .find_map(|(label, pick)| (Some(label.as_str()) == choice).then_some(pick))
        // "Leave it waiting", or nothing the box offered.
        .ok_or(Some(HostAnswer::Decline))
}

fn text(message: &str) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(message)])
}

fn refusal(message: &str) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message)])
}

/// How a yes-or-no question is asked in the host's box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoxForm {
    /// Nothing but the host's own two buttons, which the last line explains.
    TwoButtons,
    /// A choice that starts on "Not now".
    Choice,
}

/// The first Claude Code measured to start a box with two buttons on Decline.
/// 2.1.337 starts on Accept, and 2.1.338 was not tried.
const STARTS_ON_DECLINE: [u64; 3] = [2, 1, 339];

impl BoxForm {
    /// Two buttons only where a stray Enter was seen to mean no: Claude Code's
    /// terminal, which says so in `entrypoint`. Its desktop app gives the same
    /// name and was not tried, and Codex starts on yes.
    pub(crate) fn of(name: &str, version: &str, entrypoint: Option<&str>) -> Self {
        let version: Option<Vec<u64>> = version.split('.').map(|part| part.parse().ok()).collect();
        let new_enough = version
            .is_some_and(|version| version.len() == 3 && version[..] >= STARTS_ON_DECLINE[..]);
        if name == "claude-code" && entrypoint == Some("cli") && new_enough {
            Self::TwoButtons
        } else {
            Self::Choice
        }
    }

    /// The question a line each, else in one line, which the box wraps, with
    /// what the buttons do last. `None` when the box would cut both.
    pub(crate) fn lay_out(self, lines: &[&str], accept: &str) -> Option<String> {
        let last = match self {
            Self::TwoButtons => two_buttons(accept),
            Self::Choice => ONLY_YOU.to_string(),
        };
        let lines = [lines, &[last.as_str()]].concat();
        let wraps = !lines.iter().any(|line| line.contains('\n'));
        [Some(lines.join("\n")), wraps.then(|| lines.join(" "))]
            .into_iter()
            .flatten()
            .find(|question| shows_whole(question))
    }

    /// What a rule change's question ends with.
    pub(crate) fn ends_change(self) -> Option<String> {
        (self == Self::TwoButtons).then(|| two_buttons("makes this change"))
    }

    /// `None` when no answer came.
    pub(super) async fn ask(self, peer: &Peer<RoleServer>, question: String) -> Option<HostAnswer> {
        #[cfg(test)]
        let timeout = NEXT_PROMPT_TIMEOUT.take().unwrap_or(HOST_PROMPT_TIMEOUT);
        #[cfg(not(test))]
        let timeout = HOST_PROMPT_TIMEOUT;
        ask_form(peer, question, self, timeout).await
    }
}

/// The buttons keep the host's own names, so the words say what each does.
fn two_buttons(accept: &str) -> String {
    format!("Accept {accept}. Decline changes nothing.")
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

/// Which of the waiting changes a question is about.
struct Turn {
    nth: usize,
    total: usize,
}

impl Turn {
    fn opens(&self) -> String {
        if self.total == 1 {
            return String::new();
        }
        format!("{} of {}. ", self.nth, self.total)
    }
}

/// How much of a waiting change's id its address in the box holds.
const SHORT_ID: usize = 12;
const CHOOSE_YES: &str = "Yes";
const CHOOSE_NO: &str = "Not now";

/// What waits for the person, as `ask_to_sync_rules` goes through it.
enum Waiting<'a> {
    Offer(&'a AiToolWaitingPlan),
    Change(&'a AiToolWaitingPlan),
    Skill(&'a AiToolWaitingSkill),
}

impl Waiting<'_> {
    fn id(&self) -> &str {
        match self {
            Waiting::Offer(plan) | Waiting::Change(plan) => &plan.id,
            Waiting::Skill(skill) => &skill.id,
        }
    }

    /// Whether the question box can show it whole, with its turn in front.
    fn fits_the_box(
        &self,
        this_tool: &str,
        alone: bool,
        client: &WenlanClient,
        form: BoxForm,
    ) -> bool {
        // As wide as a turn gets: how many are asked is not known yet. The
        // only one waiting is asked without a turn.
        let widest = if alone { 1 } else { 99 };
        let opens = Turn {
            nth: widest,
            total: widest,
        }
        .opens();
        match self {
            Waiting::Offer(plan) => offer_in_the_box(plan, this_tool, &opens, form).is_some(),
            Waiting::Change(plan) => asked_in_the_box(plan, &opens, client, form).is_some(),
            Waiting::Skill(skill) => skill_in_the_box(skill, &opens, form).is_some(),
        }
    }
}

fn offer_in_the_box(
    offer: &AiToolWaitingPlan,
    this_tool: &str,
    opens: &str,
    form: BoxForm,
) -> Option<String> {
    let asked = format!("{opens}{}", question(offer, this_tool));
    form.lay_out(&[&asked], "turns this on")
}

fn skill_in_the_box(skill: &AiToolWaitingSkill, opens: &str, form: BoxForm) -> Option<String> {
    if !skill.wordings.is_empty() {
        return skill_wording_question::question(skill, opens);
    }
    let asked = format!("{opens}{}", skill_question(skill)?);
    form.lay_out(&[&asked], "makes this change")
}

/// The box's words for a rule change: all of it, else its summary with where
/// to read all of it. `None` when the box would cut both.
fn asked_in_the_box(
    plan: &AiToolWaitingPlan,
    opens: &str,
    client: &WenlanClient,
    form: BoxForm,
) -> Option<String> {
    let asked = change_question(plan)?;
    let ends = form.ends_change();
    asked.for_the_box(opens, ends.as_deref()).or_else(|| {
        // The Rules page finds it by how its id starts: a whole one leaves no
        // room on the line.
        let id = plan.id.get(..SHORT_ID).unwrap_or(&plan.id);
        let address = client.open_parts(&OpenItem::RuleChange(id)).0?;
        asked.summed_up(opens, &address, ends.as_deref())
    })
}

/// What the AI tool is told about one answer.
struct Told {
    words: String,
    refused: bool,
    /// It stays waiting for the person.
    waits: bool,
    /// The person is not answering now, so no further box comes up.
    stops: bool,
    /// What a yes made.
    made: Option<Accepted>,
}

fn waits(count: usize) -> String {
    if count == 1 {
        "1 change still waits".to_string()
    } else {
        format!("{count} changes still wait")
    }
}

fn still_waiting(count: usize) -> String {
    format!(
        "{} for the person's yes. {ONLY_YOU} Ask again, or answer on the Rules or Skills \
         screen in the Wenlan app or in a terminal with `wenlan rules review`.",
        waits(count)
    )
}

/// `besides` the changes the reply already spoke of.
fn cannot_ask_here(count: usize, besides: bool) -> String {
    let waits = match (besides, count) {
        (false, _) => waits(count),
        (true, 1) => "1 more change still waits".to_string(),
        (true, _) => format!("{count} more changes still wait"),
    };
    format!(
        "{waits} that can't be shown whole here. {ONLY_YOU} Answer on the Rules or Skills \
         screen in the Wenlan app or in a terminal with `wenlan rules review`."
    )
}

/// For an AI tool with no question box: asking again would open none.
fn waits_in_wenlan(count: usize) -> String {
    format!(
        "{} for the person's yes. {ONLY_YOU} Answer on the Rules or Skills \
         screen in the Wenlan app or in a terminal with `wenlan rules review`.",
        waits(count)
    )
}

/// What a yes made, for the Undo on the card.
pub(super) enum Accepted {
    /// The version of the rules it wrote.
    Rules(String),
    Skill(SkillUndo, Option<String>),
    /// One of two wordings, or each tool's own.
    Wording(SkillPick, Option<SkillUndo>),
}

/// How the question box about one waiting change ended.
enum Asked {
    /// The words to say, and what a card's Undo needs to take it back.
    Done(&'static str, Option<Accepted>),
    Refused(&'static str),
    /// The person said no: it stays waiting.
    LeftWaiting,
    /// The person closed the box.
    Closed,
    NoAnswer,
    /// Wenlan did not answer, so the box never came up.
    NotReached,
}

impl Asked {
    fn said(self) -> Result<(&'static str, Option<Accepted>), &'static str> {
        match self {
            Asked::Done(words, undo) => Ok((words, undo)),
            Asked::Refused(words) => Err(words),
            Asked::LeftWaiting | Asked::Closed => Ok((CHANGE_LEFT_WAITING, None)),
            Asked::NoAnswer => Ok((NO_ANSWER, None)),
            Asked::NotReached => Err(NOT_REACHED),
        }
    }

    fn told(self) -> Told {
        let refused = matches!(self, Asked::Refused(_) | Asked::NotReached);
        let stops = matches!(self, Asked::Closed | Asked::NoAnswer);
        let waits = !matches!(
            self,
            Asked::Done(..) | Asked::Refused(GONE | OUT_OF_DATE | MAY_HAVE_CHANGED)
        );
        let (words, made) = match self.said() {
            Ok(said) => said,
            Err(words) => (words, None),
        };
        let mut words = words.to_string();
        if let Some(Accepted::Skill(_, Some(message))) = &made {
            words.push(' ');
            words.push_str(message);
        }
        Told {
            made,
            words,
            refused,
            waits,
            stops,
        }
    }

    fn unanswered(answer: Option<HostAnswer>) -> Self {
        match answer {
            None => Asked::NoAnswer,
            Some(HostAnswer::Cancel) => Asked::Closed,
            Some(_) => Asked::LeftWaiting,
        }
    }
}

/// The person must pick "Yes" in the form: a box can come up while they type,
/// and a stray Enter must not approve it. Codex starts on the first choice
/// unless told another, so "Not now" is picked beforehand.
///
/// With [`BoxForm::TwoButtons`] there is no form: the buttons are the answer.
async fn ask_form(
    peer: &Peer<RoleServer>,
    message: String,
    form: BoxForm,
    timeout: Duration,
) -> Option<HostAnswer> {
    use rmcp::model::{EnumSchema, PrimitiveSchemaDefinition};
    let answers = vec![CHOOSE_YES.to_string(), CHOOSE_NO.to_string()];
    let mut schema = ElicitationSchema::new(BTreeMap::new());
    if form == BoxForm::Choice {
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
    }
    let params = ElicitRequestParams::FormElicitationParams {
        meta: None,
        message,
        requested_schema: schema,
    };
    match peer
        .create_elicitation_with_timeout(params, Some(timeout))
        .await
    {
        Ok(result) => match result.action {
            ElicitationAction::Accept
                if form == BoxForm::TwoButtons
                    || result.content.as_ref().and_then(|v| v["answer"].as_str())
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
        let (shown_id, shown) = (plan_id.clone(), fingerprint.clone());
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
            Err(error) if out_of_date_but_waiting(&error) => Err(STILL_WAITING),
            // Wenlan says 409 to most failures, a passing one included, so
            // what waits now tells which it was.
            Err(WenlanError::Api { status: 409, .. }) => Err(match self.waiting_plans().await {
                Ok(plans) => match plans.iter().find(|plan| plan.id == shown_id) {
                    None => OUT_OF_DATE,
                    Some(plan) if plan.fingerprint != shown => CHANGED,
                    Some(_) => NOT_TURNED_ON,
                },
                Err(_) => NOT_TURNED_ON,
            }),
            Err(error) => Err(yes_failed(&error, NOT_TURNED_ON)),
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
    ) -> Option<Result<(&'static str, Option<Accepted>), &'static str>> {
        self.ask_change_in_box(peer, plan_id, None)
            .await
            .filter(|asked| !matches!(asked, Asked::NotReached))
            .map(Asked::said)
    }

    async fn ask_change_in_box(
        &self,
        peer: &Peer<RoleServer>,
        plan_id: &str,
        turn: Option<&Turn>,
    ) -> Option<Asked> {
        if !self.host_prompt_reaches_the_person(peer) {
            return None;
        }
        let Ok(plans) = self.waiting_plans().await else {
            return Some(Asked::NotReached);
        };
        let plan = plans
            .into_iter()
            .find(|plan| plan.id == plan_id && plan.kind == AiToolPlanKind::Change)?;
        let opens = turn.map(Turn::opens).unwrap_or_default();
        let form = self.box_form(peer);
        let question = asked_in_the_box(&plan, &opens, &self.client, form)?;
        let answer = form.ask(peer, question).await;
        let Ok(source) = plan_answer_source(ASK_TOOL_NAME, None, answer) else {
            return Some(Asked::unanswered(answer));
        };
        let answered = self.relay_answer(source, plan.id, plan.fingerprint).await;
        Some(match answered {
            Ok(reply) => Asked::Done(
                match (reply.has_undo, reply.team_copy_left) {
                    (true, false) => CHANGE_APPLIED,
                    (true, true) => CHANGE_APPLIED_TEAM_LEFT,
                    (false, false) => CHANGE_APPLIED_NO_UNDO,
                    (false, true) => CHANGE_APPLIED_NO_UNDO_TEAM_LEFT,
                },
                Some(Accepted::Rules(reply.summary.id)),
            ),
            Err(refused) if refused == NOT_TURNED_ON => Asked::Refused(NOT_CHANGED),
            Err(refused) => Asked::Refused(refused),
        })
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
    ) -> Option<Result<(&'static str, Option<Accepted>), &'static str>> {
        self.ask_skill_in_box(peer, id, None)
            .await
            .filter(|asked| !matches!(asked, Asked::NotReached))
            .map(Asked::said)
    }

    async fn listed_skills(&self) -> Result<Vec<AiToolWaitingSkill>, WenlanError> {
        self.client
            .get_with_header(SKILL_WAITING_PATH, AI_TOOL_MARKER.0, AI_TOOL_MARKER.1)
            .await
    }

    /// The waiting skills an AI tool proposed. None from a daemon from before
    /// this route, and none while tool sync is off.
    async fn waiting_skills(&self) -> Result<Vec<AiToolWaitingSkill>, WenlanError> {
        match self.listed_skills().await {
            Err(WenlanError::Api { status: 404, .. }) => Ok(Vec::new()),
            Err(WenlanError::Api {
                reason: Some(reason),
                ..
            }) if reason == TOOL_SYNC_OFF => Ok(Vec::new()),
            skills => skills,
        }
    }

    async fn ask_skill_in_box(
        &self,
        peer: &Peer<RoleServer>,
        id: &str,
        turn: Option<&Turn>,
    ) -> Option<Asked> {
        if !self.host_prompt_reaches_the_person(peer) {
            return None;
        }
        let Ok(skills) = self.waiting_skills().await else {
            return Some(Asked::NotReached);
        };
        let skill = skills.into_iter().find(|skill| skill.id == id)?;
        let opens = turn.map(Turn::opens).unwrap_or_default();
        let form = self.box_form(peer);
        let question = skill_in_the_box(&skill, &opens, form)?;
        let pick = if skill.wordings.is_empty() {
            let answer = form.ask(peer, question).await;
            let Ok(AnswerSource::HostPrompt) = plan_answer_source(ASK_TOOL_NAME, None, answer)
            else {
                return Some(Asked::unanswered(answer));
            };
            None
        } else {
            match ask_choice(peer, question, skill_wording_question::choices(&skill)).await {
                Ok(pick) => Some(pick),
                Err(answer) => return Some(Asked::unanswered(answer)),
            }
        };
        tracing::debug!("Relaying the person's answer to a proposed skill");
        let request = AiToolSkillAnswerRequest {
            id: skill.id,
            token: skill.token,
            source: AiToolAnswerSource::HostPrompt,
            pick,
        };
        let answered = self
            .client
            .post_with_header::<_, SaveSkillResult>(
                SKILL_ANSWER_PATH,
                &request,
                AI_TOOL_MARKER.0,
                AI_TOOL_MARKER.1,
            )
            .await;
        Some(match answered {
            Ok(SaveSkillResult::Saved { undo, delivery, .. }) => match pick {
                Some(pick) => Asked::Done(WORDING_USED, Some(Accepted::Wording(pick, undo))),
                None => {
                    let message = delivery
                        .map(|report| report.message)
                        .filter(|message| message.contains("was left out, its folder is gone."));
                    Asked::Done(SKILL_SAVED, undo.map(|undo| Accepted::Skill(undo, message)))
                }
            },
            Ok(SaveSkillResult::Dismissed { .. }) if pick == Some(SkillPick::KeepOwn) => {
                Asked::Done(KEPT_OWN, Some(Accepted::Wording(SkillPick::KeepOwn, None)))
            }
            Ok(_) => Asked::Refused(SKILL_NOT_SAVED),
            Err(WenlanError::Api {
                status: 404 | 422, ..
            }) => Asked::Refused(GONE),
            Err(WenlanError::Api { status: 409, .. }) => Asked::Refused(CHANGED),
            Err(error) => Asked::Refused(yes_failed(&error, SKILL_NOT_SAVED)),
        })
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

    /// Only a server the tool itself started learns from its surroundings
    /// which program that is.
    pub(super) fn box_form(&self, peer: &Peer<RoleServer>) -> BoxForm {
        let entrypoint = (self.transport == super::TransportMode::Stdio)
            .then(|| std::env::var("CLAUDE_CODE_ENTRYPOINT").ok())
            .flatten();
        peer.peer_info().map_or(BoxForm::Choice, |info| {
            let host = &info.client_info;
            BoxForm::of(&host.name, &host.version, entrypoint.as_deref())
        })
    }

    /// Put what waits for the person in front of them, one question at a
    /// time: Wenlan's sync offer, each rule change and skill an AI tool
    /// proposed, then the first rule review. With `id`, only that one.
    pub(super) async fn ask_to_sync_rules_impl(
        &self,
        peer: &Peer<RoleServer>,
        params: AskToSyncRulesParams,
    ) -> Result<CallToolResult, McpError> {
        let Ok(plans) = self.waiting_plans().await else {
            return Ok(refusal(NOT_REACHED));
        };
        let offer = plans
            .iter()
            .filter(|plan| plan.kind == AiToolPlanKind::SyncOffer && reaches_a_tool(plan))
            .max_by_key(|plan| plan.expires_at);
        let (skills, unchecked) = match self.waiting_skills().await {
            Ok(skills) => (skills, false),
            Err(_) => (Vec::new(), true),
        };
        let mut waiting: Vec<Waiting> = offer.into_iter().map(Waiting::Offer).collect();
        waiting.extend(
            plans
                .iter()
                .filter(|plan| plan.kind == AiToolPlanKind::Change)
                .map(Waiting::Change),
        );
        waiting.extend(skills.iter().map(Waiting::Skill));
        if let Some(id) = &params.id {
            waiting.retain(|one| one.id() == id);
            if waiting.is_empty() {
                return Ok(refusal(if unchecked { SKILLS_UNCHECKED } else { GONE }));
            }
        }
        let unchecked = unchecked && params.id.is_none();
        let with_reviews = params.id.is_none();
        if !self.host_prompt_reaches_the_person(peer) {
            return self
                .nobody_asked(peer, &waiting, unchecked, with_reviews)
                .await;
        }

        let this_tool = self.this_tool_name(peer);
        let form = self.box_form(peer);
        let alone = waiting.len() == 1;
        let (askable, unshown): (Vec<_>, Vec<_>) = waiting
            .into_iter()
            .partition(|one| one.fits_the_box(&this_tool, alone, &self.client, form));
        let total = askable.len();
        let mut open = total;
        let (mut said, mut any_done, mut any_refused) = (Vec::new(), false, false);
        let mut note = None;
        for (at, one) in askable.iter().enumerate() {
            let turn = Turn { nth: at + 1, total };
            let asked = match one {
                Waiting::Offer(offer) => self.ask_offer(peer, offer, &turn).await,
                Waiting::Change(plan) => self
                    .ask_change_in_box(peer, &plan.id, Some(&turn))
                    .await
                    .map(Asked::told),
                Waiting::Skill(skill) => self
                    .ask_skill_in_box(peer, &skill.id, Some(&turn))
                    .await
                    .map(Asked::told),
            };
            // Answered elsewhere, or expired, while an earlier box was open.
            let told = asked.unwrap_or_else(|| Asked::Refused(GONE).told());
            any_done |= !told.refused;
            any_refused |= told.refused;
            if !told.waits {
                open -= 1;
            }
            note = self.note_answer(peer, one, &told).or(note);
            said.push(if total == 1 {
                told.words
            } else {
                format!("{} of {total}: {}", at + 1, told.words)
            });
            if told.stops {
                if open > 1 {
                    said.push(still_waiting(open));
                }
                // Apart from those above: asking again would not show these.
                if !unshown.is_empty() {
                    said.push(cannot_ask_here(unshown.len(), true));
                    said.extend(self.open_lines(&unshown));
                }
                if unchecked {
                    said.push(SKILLS_UNCHECKED.to_string());
                }
                if with_reviews {
                    said.extend(self.reviews_left().await);
                }
                said.extend(note.map(str::to_string));
                return Ok(text(&said.join("\n")));
            }
        }
        if !unshown.is_empty() {
            said.push(cannot_ask_here(unshown.len(), !said.is_empty()));
            said.extend(self.open_lines(&unshown));
        }
        if unchecked {
            said.push(SKILLS_UNCHECKED.to_string());
        }
        if with_reviews {
            if let Some((words, refused)) = self.ask_first_review(peer).await {
                any_done |= !refused;
                any_refused |= refused;
                if words.starts_with("Answered") {
                    note = self.after_a_yes();
                }
                said.push(words);
            }
        }
        if said.is_empty() {
            return Ok(text(NOTHING_WAITING));
        }
        said.extend(note.map(str::to_string));
        let said = said.join("\n");
        Ok(if any_refused && !any_done {
            refusal(&said)
        } else {
            text(&said)
        })
    }

    /// Where one card tells all of a message, an answered change waits there no
    /// more, and what a yes made is told there. Says what the AI tool does next.
    fn note_answer(
        &self,
        peer: &Peer<RoleServer>,
        one: &Waiting<'_>,
        told: &Told,
    ) -> Option<&'static str> {
        let changes = self.message_changes.as_ref()?;
        if told.waits {
            return None;
        }
        let from = self.updated_from(peer);
        let made = match (one, &told.made) {
            (Waiting::Change(plan), Some(Accepted::Rules(id))) => self.rule_items(
                plan.changes.clone(),
                true,
                Some(AiToolUndoRequest::RuleVersion { id: id.clone() }),
                &from,
            ),
            // Nothing was written, so there is nothing to tell on the card.
            (_, Some(Accepted::Wording(SkillPick::KeepOwn, _))) => Vec::new(),
            (Waiting::Skill(skill), Some(Accepted::Wording(pick, undo))) => {
                let mut item = self.accepted_skill_item(skill, undo.clone(), &from);
                item.text = skill_wording_question::changed(skill, *pick);
                vec![item]
            }
            (Waiting::Skill(skill), made) if !told.refused => {
                let undo = match made {
                    Some(Accepted::Skill(undo, _)) => Some(undo.clone()),
                    _ => None,
                };
                vec![self.accepted_skill_item(skill, undo, &from)]
            }
            _ => Vec::new(),
        };
        let shown = !made.is_empty();
        changes.answered(one.id(), made);
        if shown || !told.refused {
            self.after_a_yes()
        } else {
            None
        }
    }

    /// What the AI tool does after a yes, where one card tells all of a message.
    fn after_a_yes(&self) -> Option<&'static str> {
        let changes = self.message_changes.as_ref()?;
        Some(if changes.is_empty() {
            message_card::TOLD_IN_THE_BOX
        } else {
            message_card::NOT_SEEN_YET
        })
    }

    /// `items` without the changes that waited when they were noted and wait
    /// no more: answered since, or replaced by a newer proposal. When Wenlan
    /// can't say, they stay.
    pub(crate) async fn still_true(&self, mut items: Vec<UpdatedItem>) -> Vec<UpdatedItem> {
        let waits = |kind| {
            items
                .iter()
                .any(|item| item.kind == kind && item.waits_as.is_some())
        };
        let (rules, skills) = (waits(UpdatedKind::Rule), waits(UpdatedKind::Skill));
        let read = async {
            let rules = match rules {
                true => self.waiting_plans().await.ok().map(|plans| {
                    let ids = plans.into_iter().map(|plan| plan.id);
                    ids.collect::<Vec<_>>()
                }),
                false => None,
            };
            let skills = match skills {
                true => self.listed_skills().await.ok().map(|skills| {
                    let ids = skills.into_iter().map(|skill| skill.id);
                    ids.collect::<Vec<_>>()
                }),
                false => None,
            };
            (rules, skills)
        };
        let Ok((rules, skills)) = tokio::time::timeout(CARD_READ_DEADLINE, read).await else {
            return items;
        };
        items.retain(|item| {
            let listed = match item.kind {
                UpdatedKind::Rule => &rules,
                _ => &skills,
            };
            match (&item.waits_as, listed) {
                (Some(id), Some(listed)) => listed.contains(id),
                _ => true,
            }
        });
        items
    }

    async fn ask_offer(
        &self,
        peer: &Peer<RoleServer>,
        offer: &AiToolWaitingPlan,
        turn: &Turn,
    ) -> Option<Told> {
        let form = self.box_form(peer);
        let question = offer_in_the_box(offer, &self.this_tool_name(peer), &turn.opens(), form)?;
        let answer = form.ask(peer, question).await;
        let (words, refused) = match plan_answer_source(ASK_TOOL_NAME, None, answer) {
            Ok(source) => {
                self.answered(source, offer.id.clone(), offer.fingerprint.clone())
                    .await
            }
            Err(_) if answer.is_none() => (NO_ANSWER.to_string(), false),
            Err(_) => (LEFT_WAITING_HERE.to_string(), false),
        };
        Some(Told {
            waits: words != GONE
                && words != MAY_HAVE_CHANGED
                && (refused || answer != Some(HostAnswer::Accept)),
            words,
            refused,
            stops: matches!(answer, None | Some(HostAnswer::Cancel)),
            made: None,
        })
    }

    /// The first rule-file review, asked in the box when it can show it whole
    /// and otherwise named. `None` when none waits; `true` when it failed.
    async fn ask_first_review(&self, peer: &Peer<RoleServer>) -> Option<(String, bool)> {
        let waiting = match self.waiting_reviews().await {
            Ok(waiting) if waiting.count == 0 => return None,
            Ok(waiting) => waiting,
            Err(_) => return Some((REVIEWS_UNCHECKED.to_string(), true)),
        };
        let card = match waiting.cards.first() {
            Some(card) if waiting.first_askable && review_question(card).is_some() => card,
            // There is a box, but it would cut this one.
            Some(_) if waiting.first_askable => {
                let waits = self.review_waits(&waiting);
                return Some((format!("{TOO_LONG_HERE} {waits}"), false));
            }
            _ => return Some((self.review_waits(&waiting), false)),
        };
        let Some(choice) = ask_review(peer, card).await else {
            let mut words = review_left_waiting(card);
            if waiting.count > 1 {
                words = format!("{words}\n{}", self.review_waits(&waiting));
            }
            return Some((words, false));
        };
        let (shown_id, shown) = (card.id.clone(), card.token.clone());
        let request = AiToolRuleReviewAnswer {
            id: shown_id.clone(),
            token: shown.clone(),
            choice,
            source: AiToolAnswerSource::HostPrompt,
        };
        let answered = self
            .client
            .post_with_header::<_, RulesSyncReport>(
                REVIEW_ANSWER_PATH,
                &request,
                AI_TOOL_MARKER.0,
                AI_TOOL_MARKER.1,
            )
            .await;
        let team_left = answered
            .as_ref()
            .is_ok_and(|report| !report.team.is_empty())
            .then(|| REVIEW_TEAM_LEFT.to_string());
        let (words, refused) = match answered {
            Ok(report) if !report.blocked.is_empty() => (
                "Answered, but some tools need attention. Check the Rules screen in Wenlan or run `wenlan rules review`.",
                false,
            ),
            Ok(_) => ("Answered. Your rule review was applied.", false),
            Err(error) => (yes_failed(&error, NOT_CHANGED), true),
        };
        let now = self.waiting_reviews().await;
        let words = match &now {
            // Wenlan refuses for a passing reason too; the list tells.
            Ok(now) if refused => match now.cards.iter().find(|one| one.id == shown_id) {
                None => GONE,
                Some(one) if one.token != shown => CHANGED,
                Some(_) => words,
            },
            _ => words,
        };
        let left = match &now {
            Ok(now) if now.count == 0 => None,
            Ok(now) => Some(self.review_waits(now)),
            Err(_) => Some(REVIEWS_UNCHECKED.to_string()),
        };
        let words = std::iter::once(words.to_string())
            .chain(team_left)
            .chain(left);
        Some((words.collect::<Vec<_>>().join("\n"), refused))
    }

    /// For each change nobody could be asked about here, what it does and the
    /// address that opens it whole. The address answers nothing.
    fn open_lines(&self, waiting: &[Waiting<'_>]) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        for one in waiting {
            let (what, item) = match one {
                Waiting::Offer(_) => continue,
                Waiting::Change(plan) => (
                    change_question(plan).map_or_else(
                        || "A rule change.".to_string(),
                        |asked| asked.ask.replace('\n', " "),
                    ),
                    OpenItem::RuleChange(&plan.id),
                ),
                Waiting::Skill(_) => ("Skills:".to_string(), OpenItem::Skills),
            };
            if let Some(open) = self.client.open_parts(&item).1 {
                let line = format!("- {what} {open}");
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
        lines
    }

    /// The rule-file reviews that wait, with a link to the first, the one the
    /// words name. Where Wenlan sends only a later one there is no link: it
    /// would open another review. The link answers nothing.
    fn review_waits(&self, waiting: &AiToolRuleReviews) -> String {
        let said = review_not_asked(waiting);
        let first = waiting
            .cards
            .first()
            .filter(|_| waiting.first_askable)
            .map(|card| OpenItem::RuleChange(&card.id));
        match first.and_then(|first| self.client.open_parts(&first).1) {
            Some(open) => format!("{said}\n- {open}"),
            None => said,
        }
    }

    /// The rule-file reviews nobody was asked about.
    async fn reviews_left(&self) -> Option<String> {
        match self.waiting_reviews().await {
            Ok(waiting) if waiting.count > 0 => Some(self.review_waits(&waiting)),
            Ok(_) => None,
            Err(_) => Some(REVIEWS_UNCHECKED.to_string()),
        }
    }

    async fn waiting_reviews(&self) -> Result<AiToolRuleReviews, WenlanError> {
        match self
            .client
            .get_with_header(REVIEW_WAITING_PATH, AI_TOOL_MARKER.0, AI_TOOL_MARKER.1)
            .await
        {
            Err(WenlanError::Api { status: 404, .. }) => Ok(AiToolRuleReviews {
                count: 0,
                first_reason: None,
                first_askable: false,
                cards: Vec::new(),
            }),
            reviews => reviews,
        }
    }

    /// Without the box, say what waits and where the person answers it.
    async fn nobody_asked(
        &self,
        peer: &Peer<RoleServer>,
        waiting: &[Waiting<'_>],
        unchecked: bool,
        with_reviews: bool,
    ) -> Result<CallToolResult, McpError> {
        let offer = waiting.iter().find_map(|one| match one {
            Waiting::Offer(offer) => Some(*offer),
            _ => None,
        });
        let mut said = Vec::new();
        let changes = waiting.len() - usize::from(offer.is_some());
        if changes > 0 {
            said.push(waits_in_wenlan(changes));
            said.extend(self.open_lines(waiting));
        }
        if unchecked {
            said.push(SKILLS_UNCHECKED.to_string());
        }
        if with_reviews {
            match self.waiting_reviews().await {
                Ok(reviews) if reviews.count > 0 => said.push(self.review_waits(&reviews)),
                Ok(_) => {}
                Err(_) if said.is_empty() && offer.is_none() => return Ok(refusal(NOT_REACHED)),
                Err(_) => said.push(REVIEWS_UNCHECKED.to_string()),
            }
        }
        if let Some(offer) = offer {
            return self.offer_not_asked(peer, offer, said);
        }
        if said.is_empty() {
            said.push(NOTHING_WAITING.to_string());
        }
        Ok(text(&said.join("\n")))
    }

    fn offer_not_asked(
        &self,
        peer: &Peer<RoleServer>,
        offer: &AiToolWaitingPlan,
        others: Vec<String>,
    ) -> Result<CallToolResult, McpError> {
        let question = question(offer, &self.this_tool_name(peer));
        // Over the web the in-tool card is shown and asks the person itself.
        let said = if crate::serve::is_connector_profile(self.tool_profile) {
            CARD_ASKS
        } else {
            NOT_ASKED_YET
        };
        let mut lines = vec![format!("{question} {ONLY_YOU} {said}")];
        lines.extend(others);
        let mut result = text(&lines.join("\n"));
        crate::updated::attach_waiting_plan(
            &mut result,
            WaitingPlanQuestion {
                question,
                plan_id: offer.id.clone(),
                fingerprint: offer.fingerprint.clone(),
                answer_tool: CARD_ANSWER_TOOL_NAME.to_string(),
            },
        )?;
        Ok(result)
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
                        let (words, refused) = self
                            .answered(source, params.plan_id, params.fingerprint)
                            .await;
                        Ok(if refused {
                            refusal(&words)
                        } else {
                            text(&words)
                        })
                    }
                    Ok(_) => Ok(refusal(GONE)),
                    Err(_) => Ok(refusal(NOT_REACHED)),
                }
            }
            _ => Ok(refusal(ONLY_THE_PERSON)),
        }
    }

    /// What the sync offer's yes did, and whether it was refused.
    async fn answered(
        &self,
        source: AnswerSource,
        plan_id: String,
        fingerprint: String,
    ) -> (String, bool) {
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
                (message, false)
            }
            // Nobody proposes the offer again: Wenlan does by itself.
            Err(refused) if refused == OUT_OF_DATE => (GONE.to_string(), true),
            Err(refused) => (refused.to_string(), true),
        }
    }
}
