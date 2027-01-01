// SPDX-License-Identifier: Apache-2.0
//! Preview and manage the personal tool setup on this computer.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use clap::{Subcommand, ValueEnum};
use serde::Serialize;
use wenlan_core::{rulesync_personal, skill_registry::printable};
use wenlan_types::rulesync::{
    AdoptPreviewRequest, AdoptRequest, AdoptionPlan, AdoptionSkillOutcome, AppliedChangeKind,
    AppliedChangeLine, PullbackAction, PullbackCard, PullbackDecision, PullbackKind,
    RulesReviewContent, RulesReviewItem, RulesReviewList, RulesSetupCode, RulesSetupStatus,
    RulesSetupTool, RulesSyncReport, RulesToolState, SharePreviewRequest, ShareRequest,
    SharingPlan, SkillUpdateStatus, SkillUpstream, UseSharedAgainPreviewRequest,
    UseSharedAgainRequest, TO_REVIEW_COMMAND,
};
use wenlan_types::rulesync_settings::{SettingsApplyRequest, SettingsPlan, SettingsPreviewRequest};
use wenlan_types::skills::{RulesDeliveryState, ToolRulesDelivery};

use super::page_tools::{in_an_ai_tools_shell, opened_by_an_ai_tool};
use super::skills::{
    one_line, person_says_yes, review_saved_skill, skill_proposal_line, SkillReviewChoice,
};
use crate::{client::WenlanClient, output::ResolvedFormat};
use wenlan_types::rulesync_skill::{SavedSkillScope, SkillProposalOrigin};

/// Read and propose edits to the one personal rules store. Each `--edit`
/// explicitly names its layer, so a proposal can span several layers without
/// the CLI guessing where any text belongs.
#[derive(Debug, Subcommand)]
pub enum PersonalRulesCmd {
    /// Preview moving page rules into shared rules and confirm at a terminal.
    MergePages,
    /// The shared personal rules that apply across tools.
    Shared {
        #[command(subcommand)]
        command: PersonalRulesAction,
    },
    /// Rules that belong to one named tool.
    Tool {
        /// Tool name, for example `claude` or `codex`.
        name: String,
        #[command(subcommand)]
        command: PersonalRulesAction,
    },
    /// Long rules the AI reads only when their `When:` applies.
    ReadWhenNeeded {
        #[command(subcommand)]
        command: ReadWhenNeededCmd,
    },
    /// Browse and restore confirmed personal rule versions.
    History {
        #[command(subcommand)]
        command: PersonalRulesHistoryAction,
    },
}

#[derive(Debug, Subcommand)]
pub enum ReadWhenNeededCmd {
    /// List the rules: name, when, tools and where the text is delivered.
    List,
    /// One rule by name.
    Item {
        /// Lowercase letters, digits and dashes, for example `pr-proof`.
        name: String,
        #[command(subcommand)]
        command: ReadWhenNeededAction,
    },
}

#[derive(Debug, Subcommand)]
pub enum ReadWhenNeededAction {
    /// Show the rule as a `When:` line, optional `Only:` line and text.
    Show,
    /// Propose adding or replacing the rule from a UTF-8 file in that shape.
    Propose {
        #[arg(long, value_name = "FILE")]
        file: String,
    },
    /// Propose deleting the rule.
    Remove,
    /// Review a fresh copy of the full plan and apply it after typing `yes`.
    Apply {
        /// Plan ID printed by a propose command.
        plan_id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum PersonalRulesAction {
    /// Show the complete current text for this layer.
    Show,
    /// Propose one atomic plan. Repeat `--edit LAYER=FILE` for every layer;
    /// LAYER is `shared`, `tool:NAME` or `read-when-needed:NAME`. Every layer
    /// must be named explicitly.
    Propose {
        /// Explicit layer and UTF-8 text file, e.g. `shared=rules.md`,
        /// `tool:claude=claude.md` or `read-when-needed:pr-proof=pr-proof.md`. Repeat to make one multi-layer plan.
        #[arg(long = "edit", required = true, value_name = "LAYER=FILE")]
        edits: Vec<String>,
    },
    /// Review a fresh copy of the full plan and apply it after typing `yes`.
    Apply {
        /// Plan ID printed by a propose command.
        plan_id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum PersonalRulesHistoryAction {
    /// List confirmed personal rule versions.
    List,
    /// Show all rule text in a confirmed version.
    Show {
        /// Version ID from `wenlan rules history list`.
        version_id: String,
    },
    /// Propose restoring a version, then review and confirm the new plan.
    Restore {
        /// Version ID from `wenlan rules history list`.
        version_id: String,
    },
}

/// `json` is a typed `--format json`. A proposal piped without it stays the
/// plain text it always was.
pub async fn run_personal_rules(
    command: &PersonalRulesCmd,
    json: bool,
    agent_name: Option<&str>,
    explicit_session: Option<&str>,
) -> Result<()> {
    let session = wenlan_types::session_context::resolve_session_from_env(explicit_session);
    // Only the commands that take the person's yes read this.
    let has_ai_identity =
        agent_name.is_some() || session.session.is_some() || in_an_ai_tools_shell();
    let client = WenlanClient::for_local_rules_with_identity(agent_name, session.session.as_ref())?;
    match command {
        PersonalRulesCmd::MergePages => {
            let Some(plan) = client.preview_merge_page_rules().await? else {
                println!("There are no page rules waiting to move.");
                return Ok(());
            };
            print!("{}", personal_rule_plan(&plan, client.base_url()));
            require_personal_rule_confirmation(
                has_ai_identity,
                io::stdin().is_terminal(),
                io::stdout().is_terminal(),
            )?;
            confirm_and_apply_personal_plan(&client, &plan).await
        }
        PersonalRulesCmd::Shared { command } => {
            run_personal_layer(
                &client,
                command,
                wenlan_types::personal_rules::PersonalRuleLayer::Shared,
                has_ai_identity,
                json,
            )
            .await
        }
        PersonalRulesCmd::Tool { name, command } => {
            run_personal_layer(
                &client,
                command,
                wenlan_types::personal_rules::PersonalRuleLayer::Tool { tool: name.clone() },
                has_ai_identity,
                json,
            )
            .await
        }
        PersonalRulesCmd::ReadWhenNeeded { command } => {
            run_read_when_needed(&client, command, has_ai_identity, json).await
        }
        PersonalRulesCmd::History { command } => {
            run_personal_history(&client, command, has_ai_identity).await
        }
    }
}

async fn run_read_when_needed(
    client: &WenlanClient,
    command: &ReadWhenNeededCmd,
    has_ai_identity: bool,
    json: bool,
) -> Result<()> {
    use wenlan_types::personal_rules::{PersonalRuleEdit, PersonalRuleLayer};
    let ReadWhenNeededCmd::Item { name, command } = command else {
        let overview = client.personal_rules_overview().await?;
        print!("{}", read_when_needed_list(&overview.read_when_needed));
        return Ok(());
    };
    let layer = PersonalRuleLayer::ReadWhenNeeded { name: name.clone() };
    let action = match command {
        ReadWhenNeededAction::Show => PersonalRulesAction::Show,
        ReadWhenNeededAction::Apply { plan_id } => PersonalRulesAction::Apply {
            plan_id: plan_id.clone(),
        },
        ReadWhenNeededAction::Propose { .. } | ReadWhenNeededAction::Remove => {
            let edit = match command {
                ReadWhenNeededAction::Propose { file } => PersonalRuleEdit {
                    layer,
                    text: std::fs::read_to_string(file)
                        .with_context(|| format!("reading personal rule text from {file}"))?,
                    remove: false,
                },
                _ => PersonalRuleEdit {
                    layer,
                    text: String::new(),
                    remove: true,
                },
            };
            let plan = client
                .propose_personal_rules(&wenlan_types::personal_rules::PersonalRuleProposeRequest {
                    edits: vec![edit],
                    shared_read: None,
                    other_reads: Vec::new(),
                })
                .await?;
            show_proposed(&plan, json, client.base_url())?;
            return Ok(());
        }
    };
    run_personal_layer(client, &action, layer, has_ai_identity, json).await
}

/// Who set a rule, in the words every surface uses: "Set by you · Dec 9",
/// "Added by Claude Code · you said yes · Dec 9", "Added by Wenlan from your
/// pages · Dec 9", "Brought in from Codex · Dec 9", "Changed in Codex · Dec 9";
/// a day in another year says the year ("Dec 9, 2025"). None when that is not
/// known.
pub(crate) fn rule_set_by(
    origin: &wenlan_types::personal_rules::PersonalRuleOrigin,
) -> Option<String> {
    use wenlan_types::personal_rules::{
        tool_name_key, HAND_EDIT_SUFFIX, PAGES_PROPOSER, RULES_FILE_SEPARATOR, RULES_FILE_SUFFIX,
    };
    let proposer = origin.proposer.as_deref();
    let changed_in = proposer.and_then(|name| name.strip_suffix(HAND_EDIT_SUFFIX));
    let brought_from = proposer.and_then(|name| name.strip_suffix(RULES_FILE_SUFFIX));
    let tool = proposer
        .filter(|name| changed_in.is_none() && brought_from.is_none() && *name != PAGES_PROPOSER)
        .map(|name| {
            let key = tool_name_key(name);
            wenlan_core::rulesync_personal::PERSONAL_TARGETS
                .iter()
                .find(|target| {
                    [target.id, target.agent, target.tool.display_name()]
                        .iter()
                        .any(|known| tool_name_key(known) == key)
                })
                .map_or_else(
                    || one_line(name),
                    |target| target.tool.display_name().to_owned(),
                )
        });
    let who = match (origin.confirmer.as_deref(), tool) {
        (Some("wenlan"), _) if !origin.pages.is_empty() => {
            "Added by Wenlan from your pages".to_owned()
        }
        (Some("wenlan"), _) => "Added by Wenlan".to_owned(),
        (Some("person"), Some(tool)) => format!("Added by {tool} · you said yes"),
        _ if origin.author.as_deref() == Some("person") => "Set by you".to_owned(),
        _ => match (changed_in, brought_from) {
            (Some(tool), _) => format!("Changed in {}", one_line(tool)),
            (_, Some(files)) => {
                let names: Vec<_> = files.split(RULES_FILE_SEPARATOR).map(one_line).collect();
                format!("Brought in from {}", super::skills::and_list(&names))
            }
            _ => return None,
        },
    };
    let day = origin
        .time
        .and_then(|time| chrono::DateTime::from_timestamp(time, 0))
        .map(|time| {
            use chrono::Datelike;
            let time = time.with_timezone(&chrono::Local);
            let format = if time.year() == chrono::Local::now().year() {
                " · %b %-d"
            } else {
                " · %b %-d, %Y"
            };
            time.format(format).to_string()
        })
        .unwrap_or_default();
    Some(format!("{who}{day}"))
}

fn read_when_needed_list(
    items: &[wenlan_types::personal_rules::PersonalRuleReadWhenNeeded],
) -> String {
    if items.is_empty() {
        return "No read-when-needed rules yet.\n".into();
    }
    let mut output = String::new();
    for item in items {
        let tools = if item.only.is_empty() {
            "all tools".to_owned()
        } else {
            item.only.join(", ")
        };
        output.push_str(&format!(
            "{}: {} ({tools})\n  {}\n",
            printable(&item.name),
            printable(&item.when),
            printable(&item.path)
        ));
        if let Some(line) = item.origin.as_ref().and_then(rule_set_by) {
            output.push_str(&format!("  {line}\n"));
        }
    }
    output
}

fn show_proposed(
    plan: &wenlan_types::personal_rules::PersonalRulePlan,
    json: bool,
    base: &str,
) -> Result<()> {
    if json {
        return crate::output::print_json(plan);
    }
    println!("{}", personal_rule_plan(plan, base));
    Ok(())
}

async fn run_personal_layer(
    client: &WenlanClient,
    command: &PersonalRulesAction,
    layer: wenlan_types::personal_rules::PersonalRuleLayer,
    has_ai_identity: bool,
    json: bool,
) -> Result<()> {
    use wenlan_types::personal_rules::PersonalRuleShowRequest;
    match command {
        PersonalRulesAction::Show => {
            let shown = client
                .show_personal_rule(&PersonalRuleShowRequest { layer })
                .await?;
            println!("{}", personal_rule_show(&shown));
            Ok(())
        }
        PersonalRulesAction::Propose { edits } => {
            let edits = read_personal_rule_edits(edits)?;
            let plan = client
                .propose_personal_rules(&wenlan_types::personal_rules::PersonalRuleProposeRequest {
                    edits,
                    shared_read: None,
                    other_reads: Vec::new(),
                })
                .await?;
            show_proposed(&plan, json, client.base_url())?;
            Ok(())
        }
        PersonalRulesAction::Apply { plan_id } => {
            require_personal_rule_confirmation(
                has_ai_identity,
                io::stdin().is_terminal(),
                io::stdout().is_terminal(),
            )?;
            let plan = client.personal_rule_plan(plan_id).await?;
            print!("{}", personal_rule_plan(&plan, client.base_url()));
            confirm_and_apply_personal_plan(client, &plan).await
        }
    }
}

async fn run_personal_history(
    client: &WenlanClient,
    command: &PersonalRulesHistoryAction,
    has_ai_identity: bool,
) -> Result<()> {
    match command {
        PersonalRulesHistoryAction::List => {
            let history = client.personal_rule_history().await?;
            if history.is_empty() {
                println!("No confirmed personal rule versions yet.");
            } else {
                for item in history {
                    println!(
                        "{}  {}  {}{}  layers: {}",
                        item.id,
                        item.time
                            .map_or_else(|| "time unknown".into(), |t| format!("{t}")),
                        personal_history_cause(&item.cause),
                        item.answered_via
                            .map_or_else(String::new, |via| format!(" ({})", via.label())),
                        item.layers
                            .iter()
                            .map(personal_layer_label)
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
            }
            Ok(())
        }
        PersonalRulesHistoryAction::Show { version_id } => {
            let version = client.personal_rule_version(version_id).await?;
            println!("{}", personal_rule_version(&version));
            Ok(())
        }
        PersonalRulesHistoryAction::Restore { version_id } => {
            require_personal_rule_confirmation(
                has_ai_identity,
                io::stdin().is_terminal(),
                io::stdout().is_terminal(),
            )?;
            let proposed = client.propose_personal_rule_restore(version_id).await?;
            let plan = client.personal_rule_plan(&proposed.id).await?;
            print!("{}", personal_rule_plan(&plan, client.base_url()));
            confirm_and_apply_personal_plan(client, &plan).await
        }
    }
}

fn personal_history_cause(cause: &str) -> &str {
    match cause {
        "team-rules-moved" => "Team rules moved",
        other => other,
    }
}

async fn confirm_and_apply_personal_plan(
    client: &WenlanClient,
    plan: &wenlan_types::personal_rules::PersonalRulePlan,
) -> Result<()> {
    answer_personal_plan(client, plan).await.map(|_| ())
}

/// Shows a plan's question and takes the person's answer. True when they
/// answered it (yes or no), false when nothing was changed.
async fn answer_personal_plan(
    client: &WenlanClient,
    plan: &wenlan_types::personal_rules::PersonalRulePlan,
) -> Result<bool> {
    let mut request = wenlan_types::personal_rules::PersonalRuleApplyRequest {
        plan_id: plan.id.clone(),
        with_also: false,
        expected_plan: Some(plan.clone()),
    };
    let choice = plan_choice(plan);
    // "Apply without these" is offered only when it could apply.
    let also = !plan.also_does.is_empty() && !plan.needs_steps;
    let answer = person_rule_answer(
        &mut io::stdin().lock(),
        &mut io::stdout(),
        &plan.id,
        choice,
        also,
    )?;
    let accepted = {
        if answer == Some(PlanAnswer::No) {
            client.decline_merge_page_rules(&request).await?;
            println!(
                "{}",
                match choice {
                    PlanChoice::Confirm => "Turned down. Your rules are unchanged.",
                    PlanChoice::MovePages => "Kept the current page rules delivery.",
                    PlanChoice::DropHeading =>
                        "Kept the \u{201c}How I work\u{201d} heading. Your rules under it are unchanged.",
                }
            );
            return Ok(true);
        }
        answer.is_some()
    };
    if !accepted {
        println!("Nothing was changed.");
        return Ok(false);
    }
    // The card above listed the steps, so a yes takes them.
    request.with_also = answer == Some(PlanAnswer::Yes) && !plan.also_does.is_empty();
    let version = client.apply_personal_rule_plan(&request).await?;
    println!("Applied as personal rule version {}.", version.summary.id);
    for line in &version.team {
        println!("{}", one_line(line));
    }
    print!(
        "{}",
        skipped_tools_block(&plan.skipped_after(!request.with_also))
    );
    if !plan.unmanaged_tools.is_empty() {
        println!(
            "Not delivered to unmanaged tools: {}.",
            plan.unmanaged_tools.join(", ")
        );
    }
    Ok(true)
}

fn require_personal_rule_confirmation(
    has_ai_identity: bool,
    stdin_is_terminal: bool,
    stdout_is_terminal: bool,
) -> Result<()> {
    ensure!(
        !has_ai_identity,
        "Only you can confirm personal rule changes. Run this from your own terminal outside an AI session.{}",
        opened_by_an_ai_tool()
    );
    ensure!(
        stdin_is_terminal && stdout_is_terminal,
        "Only you can confirm personal rule changes: run this in a terminal and type yes yourself. There is no flag or piped approval."
    );
    Ok(())
}

fn after_shared_edit_gate<T>(
    has_ai_identity: bool,
    stdin_is_terminal: bool,
    stdout_is_terminal: bool,
    request: impl FnOnce() -> Result<T>,
) -> Result<T> {
    require_shared_edit_confirmation(has_ai_identity, stdin_is_terminal, stdout_is_terminal)?;
    request()
}

fn require_shared_edit_confirmation(
    has_ai_identity: bool,
    stdin_is_terminal: bool,
    stdout_is_terminal: bool,
) -> Result<()> {
    ensure!(
        !has_ai_identity,
        "Only you can confirm team or project rule edits. Run this from your own terminal outside an AI session.{}",
        opened_by_an_ai_tool()
    );
    ensure!(
        stdin_is_terminal && stdout_is_terminal,
        "Only you can confirm team or project rule edits: run this in a terminal and type yes yourself. There is no flag or piped approval."
    );
    Ok(())
}

/// What a person typed for a personal rule plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlanAnswer {
    Yes,
    /// Apply without the steps under "Also does".
    Without,
    /// Turn the change down, as No does on the Rules page (UX-CLI-11).
    No,
}

/// What a person can answer for a personal rule plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlanChoice {
    /// Yes applies the change; no turns it down.
    Confirm,
    /// Yes moves the page rules; no keeps the current delivery.
    MovePages,
    /// Yes takes out the older heading; no keeps it (UX-SKILL-31).
    DropHeading,
}

fn plan_choice(plan: &wenlan_types::personal_rules::PersonalRulePlan) -> PlanChoice {
    if plan.removes_heading {
        PlanChoice::DropHeading
    } else if plan.page_merge.is_some() {
        PlanChoice::MovePages
    } else {
        PlanChoice::Confirm
    }
}

fn person_rule_answer(
    input: &mut dyn io::BufRead,
    output: &mut dyn io::Write,
    plan_id: &str,
    choice: PlanChoice,
    also: bool,
) -> Result<Option<PlanAnswer>> {
    const WITHOUT: &str = "without the steps under \"Also does\"";
    match (choice, also) {
        (PlanChoice::Confirm, false) => {
            write!(output, "Apply plan {plan_id}? Type yes to apply it, no to turn it down, or press Enter to decide later: ")?
        }
        (PlanChoice::Confirm, true) => write!(
            output,
            "Apply plan {plan_id}? Type yes to apply with the steps under \"Also does\", without to apply without them, no to turn it down, or press Enter to decide later: "
        )?,
        (PlanChoice::MovePages, false) => write!(
            output,
            "Apply plan {plan_id}? Type yes to move the rules or no to keep the current delivery: "
        )?,
        (PlanChoice::MovePages, true) => write!(
            output,
            "Apply plan {plan_id}? Type yes to move the rules, without to move them {WITHOUT}, or no to keep the current delivery: "
        )?,
        (PlanChoice::DropHeading, false) => write!(
            output,
            "Take out the heading? Type yes to take it out or no to keep it: "
        )?,
        (PlanChoice::DropHeading, true) => write!(
            output,
            "Take out the heading? Type yes to take it out, without to take it out {WITHOUT}, or no to keep it: "
        )?,
    }
    output.flush()?;
    let mut answer = String::new();
    input.read_line(&mut answer)?;
    Ok(match answer.trim().to_ascii_lowercase().as_str() {
        "yes" => Some(PlanAnswer::Yes),
        "without" if also => Some(PlanAnswer::Without),
        "no" => Some(PlanAnswer::No),
        _ => None,
    })
}

fn shared_edit_answer(
    input: &mut dyn io::BufRead,
    output: &mut dyn io::Write,
    layer_name: &str,
) -> Result<Option<bool>> {
    write!(
        output,
        "Send this edit to {layer_name} for review? Type yes to send, no to discard it (the next sync puts the approved lines back), or press Enter to decide later: "
    )?;
    output.flush()?;
    let mut answer = String::new();
    input.read_line(&mut answer)?;
    Ok(match answer.trim().to_ascii_lowercase().as_str() {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    })
}

async fn run_shared_edits(client: &WenlanClient) -> Result<()> {
    let waiting = client.shared_rule_edits().await?;
    if waiting.is_empty() {
        println!("No team or project rule edits are waiting.");
        return Ok(());
    }
    for edit in waiting {
        println!("\n{}", edit.layer_name);
        for file in &edit.files {
            println!("  {file}");
        }
        println!("\n{}", edit.markdown);
        let Some(send) =
            shared_edit_answer(&mut io::stdin().lock(), &mut io::stdout(), &edit.layer_name)?
        else {
            continue;
        };
        let decision = client
            .decide_shared_rule_edit(&wenlan_types::rulesync::SharedEditDecisionRequest {
                id: edit.id,
                send,
            })
            .await;
        if shared_edit_decision_or_continue(decision)?.is_none() {
            continue;
        }
        println!(
            "{}",
            if send {
                "Sent for review."
            } else {
                "Declined. The next sync you start puts the approved lines back."
            }
        );
    }
    Ok(())
}

fn shared_edit_decision_or_continue<T>(decision: Result<T>) -> Result<Option<T>> {
    match decision {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.is::<crate::client::SharedEditStaleRevision>() => {
            println!(
                "{}",
                wenlan_types::rulesync::SHARED_EDIT_STALE_REVISION_MESSAGE
            );
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

fn read_personal_rule_edits(
    specs: &[String],
) -> Result<Vec<wenlan_types::personal_rules::PersonalRuleEdit>> {
    use wenlan_types::personal_rules::{PersonalRuleEdit, PersonalRuleLayer};
    ensure!(
        !specs.is_empty(),
        "name each edited layer with --edit LAYER=FILE"
    );
    specs
        .iter()
        .map(|spec| {
            let (layer_name, path) = spec.split_once('=')
                .ok_or_else(|| anyhow::anyhow!("each --edit must name a layer and file, such as `shared=rules.md` or `tool:claude=claude.md`"))?;
            ensure!(!path.is_empty(), "each --edit needs a text file path after `=`");
            let layer = if layer_name == "shared" {
                PersonalRuleLayer::Shared
            } else if let Some(tool) = layer_name.strip_prefix("tool:") {
                ensure!(!tool.trim().is_empty(), "name a tool after `tool:` in --edit");
                PersonalRuleLayer::Tool { tool: tool.to_owned() }
            } else if let Some(name) = layer_name.strip_prefix("read-when-needed:") {
                ensure!(!name.trim().is_empty(), "name the rule after `read-when-needed:` in --edit");
                PersonalRuleLayer::ReadWhenNeeded { name: name.to_owned() }
            } else {
                bail!("unknown rule layer `{layer_name}`; use `shared`, `tool:NAME` or `read-when-needed:NAME`");
            };
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("reading personal rule text from {path}"))?;
            Ok(PersonalRuleEdit { layer, text, remove: false, })
        })
        .collect()
}

fn personal_layer_label(layer: &wenlan_types::personal_rules::PersonalRuleLayer) -> String {
    match layer {
        wenlan_types::personal_rules::PersonalRuleLayer::Shared => "shared".into(),
        wenlan_types::personal_rules::PersonalRuleLayer::Tool { tool } => format!("tool:{tool}"),
        wenlan_types::personal_rules::PersonalRuleLayer::ReadWhenNeeded { name } => {
            format!("read-when-needed:{name}")
        }
    }
}

pub(crate) fn personal_rule_show(shown: &wenlan_types::personal_rules::PersonalRuleShow) -> String {
    let mut output = format!("Layer: {}\n", personal_layer_label(&shown.layer));
    // Who set it, as the Rules page says it: its newest known line.
    let newest = wenlan_types::personal_rules::newest_origin(shown.origins.iter().flatten());
    if let Some(line) = newest.as_ref().and_then(rule_set_by) {
        // The shared layer holds many groups; its newest line is only the last change.
        if matches!(
            shown.layer,
            wenlan_types::personal_rules::PersonalRuleLayer::Shared
        ) {
            output.push_str(&format!("Last change: {line}\n"));
        } else {
            output.push_str(&format!("{line}\n"));
        }
    }
    if shown.text.is_empty() {
        output.push_str("(no rules in this layer)\n");
    } else {
        output.push_str(&printable(&shown.text));
        if !shown.text.ends_with('\n') {
            output.push('\n');
        }
    }
    output.push_str(&format!(
        "Affected tools: {}\n",
        if shown.affected_tools.is_empty() {
            "none".into()
        } else {
            kept_tool_names(&shown.affected_tools)
        }
    ));
    // Lines brought in say so in words, one line for each run that says the
    // same; a blank line does not end a run.
    let in_words = |origin: &wenlan_types::personal_rules::PersonalRuleOrigin| {
        origin.rules_files().is_some() && origin.pages.is_empty()
    };
    let mut runs: Vec<(usize, usize, Option<String>)> = Vec::new();
    for (index, (origin, text)) in shown.origins.iter().zip(shown.text.lines()).enumerate() {
        if text.trim().is_empty() {
            continue;
        }
        let said = origin
            .as_ref()
            .filter(|origin| in_words(origin))
            .and_then(rule_set_by);
        match runs.last_mut() {
            Some((_, last, same)) if *same == said => *last = index + 1,
            _ => runs.push((index + 1, index + 1, said)),
        }
    }
    for (first, last, said) in runs {
        match said {
            Some(said) if first == last => output.push_str(&format!("Line {first}: {said}\n")),
            Some(said) => output.push_str(&format!("Lines {first}-{last}: {said}\n")),
            None => {}
        }
    }
    for (index, origin) in shown.origins.iter().enumerate() {
        if let Some(origin) = origin
            .as_ref()
            .filter(|origin| !origin.is_unknown() && !in_words(origin))
        {
            output.push_str(&format!(
                "Line {} origin: author {}; proposer {}; confirmer {}; time {}\n",
                index + 1,
                printable(origin.author.as_deref().unwrap_or("unknown")),
                printable(origin.proposer.as_deref().unwrap_or("none")),
                printable(origin.confirmer.as_deref().unwrap_or("unknown")),
                origin
                    .time
                    .map_or_else(|| "unknown".into(), |time| time.to_string())
            ));
            for page in &origin.pages {
                writeln!(
                    output,
                    "  From {}, line {} · author {} · proposer {} · confirmer {}",
                    page.location
                        .page_id
                        .as_deref()
                        .map_or_else(|| "conversation preferences".into(), one_line),
                    page.location.line,
                    page.author
                        .as_deref()
                        .map_or_else(|| "unknown".into(), one_line),
                    one_line(&page.proposer),
                    one_line(&page.confirmer)
                )
                .unwrap();
            }
        }
    }
    output
}

/// A unix time as the person's local clock time; the raw number when it cannot be shown.
fn local_time(unix: i64) -> String {
    chrono::DateTime::from_timestamp(unix, 0).map_or_else(
        || unix.to_string(),
        |at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        },
    )
}

/// A web app's plan waits for the person and never expires.
fn plan_expiry(unix: i64) -> String {
    if unix == wenlan_types::personal_rules::PLAN_NEVER_EXPIRES {
        "does not expire".to_string()
    } else {
        format!("expires {}", local_time(unix))
    }
}

fn personal_rule_plan(plan: &wenlan_types::personal_rules::PersonalRulePlan, base: &str) -> String {
    // A change that already went on has nothing to plan or apply: say what
    // happened and how to undo it.
    if let Some(told) = plan.told.as_deref().filter(|_| plan.applied) {
        let opener = super::receipt::opener(base);
        let undo = plan
            .undo_code
            .as_deref()
            .filter(|_| opener.can_undo())
            .map(|code| {
                let context = opener.command_context().unwrap_or_default();
                format!(" Or with `wenlan undo {code}`{context}.")
            })
            .unwrap_or_default();
        return format!("{told}{undo}\n");
    }
    let mut output = format!("Plan {} ({})\n", plan.id, plan_expiry(plan.expires_at));
    output.push_str(&format!(
        "Proposed by: {}\n",
        printable(plan.proposer.as_deref().unwrap_or("person or unknown")),
    ));
    if plan.removes_heading {
        output.push_str(
            "Take out the \u{201c}How I work\u{201d} heading Wenlan added. Every rule under it stays word for word.\n",
        );
    }
    if let Some(merge) = &plan.page_merge {
        writeln!(
            output,
            "Move {} rules from your pages into your rules.",
            merge.rule_count
        )
        .unwrap();
        if merge.excludes_space_only {
            writeln!(output, "Rules for one Space stay on their pages.").unwrap();
        }
        for excluded in &merge.excluded {
            writeln!(
                output,
                "Possible credential, skipped: {}, line {}",
                excluded
                    .page_id
                    .as_deref()
                    .map_or_else(|| "conversation preferences".into(), one_line),
                excluded.line
            )
            .unwrap();
        }
    } else {
        output.push_str("Author on confirmation: person\n");
    }
    for change in &plan.changes {
        output.push_str(&format!(
            "\n{}\nAffected tools: {}\n",
            personal_layer_label(&change.layer),
            if change.affected_tools.is_empty() {
                "none".into()
            } else {
                kept_tool_names(&change.affected_tools)
            }
        ));
        output.push_str(&printable(&change.diff));
        if !change.diff.ends_with('\n') {
            output.push('\n');
        }
    }
    if !plan.also_does.is_empty() {
        output.push_str("\nAlso does:\n");
        for step in &plan.also_does {
            writeln!(output, "  {}", printable(&step.line)).unwrap();
        }
    }
    if !plan.blocked_tools.is_empty() {
        output.push_str(&format!(
            "\nBlocked tools: {}\n",
            plan.blocked_tools.join(", ")
        ));
    }
    if !plan.skipped_tools.is_empty() {
        output.push('\n');
        output.push_str(&skipped_tools_block(&plan.skipped_tools));
    }
    if !plan.unmanaged_tools.is_empty() {
        output.push_str(&format!(
            "\nNot delivered to unmanaged tools: {}\n",
            plan.unmanaged_tools.join(", ")
        ));
    }
    if !plan.kept_tools.is_empty() {
        output.push_str(&format!(
            "\nKeeps its own version, not changed: {}\n",
            kept_tool_names(&plan.kept_tools)
        ));
    }
    if let Some(told) = &plan.told {
        output.push_str(&format!("\n{told}\n"));
    }
    output
}

/// The tools a plan leaves out: the sentence the app and AI tools say, then
/// each tool's reason and step on its own line (UX-SKILL-39).
fn skipped_tools_block(skipped: &[wenlan_types::personal_rules::SkippedTool]) -> String {
    let names: Vec<&str> = skipped
        .iter()
        .map(|skipped| {
            named_target(&skipped.tool)
                .map_or(skipped.tool.as_str(), |target| target.tool.display_name())
        })
        .collect();
    let Some(sentence) = rulesync_personal::skipped_tools_sentence(&names) else {
        return String::new();
    };
    let mut output = format!("{sentence}\n");
    for skipped in skipped {
        writeln!(output, "  {}", skipped_tool_line(skipped)).unwrap();
    }
    output
}

/// One skipped tool: its name and reason, or the reason alone when it already
/// starts with the tool's file, so the label is never said twice.
fn skipped_tool_line(skipped: &wenlan_types::personal_rules::SkippedTool) -> String {
    let reason = printable(&skipped.reason);
    // A reason that opens with the tool's rule file already names it. Paths
    // are compared as paths, so either separator matches.
    let names_its_file = reason.split_whitespace().next().is_some_and(|first| {
        let first = Path::new(first.trim_end_matches(':'));
        rulesync_personal::PERSONAL_TARGETS
            .iter()
            .any(|target| first == Path::new(target.rules.destination))
    });
    if names_its_file {
        reason
    } else {
        format!(
            "{}: {reason}",
            kept_tool_names(std::slice::from_ref(&skipped.tool))
        )
    }
}

fn kept_tool_names(tools: &[String]) -> String {
    tools
        .iter()
        .map(|tool| named_target(tool).map_or(tool.as_str(), |target| target.tool.display_name()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn personal_rule_version(version: &wenlan_types::personal_rules::PersonalRuleVersion) -> String {
    let mut output = format!("Version {}\n", version.summary.id);
    for rule in &version.rules {
        output.push('\n');
        output.push_str(&personal_rule_show(rule));
    }
    output
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum WeeklyState {
    On,
    Off,
}

#[derive(Debug, Subcommand)]
pub enum RulesSetupCmd {
    /// Confirm or decline edits to team and project rule sections.
    SharedEdits,
    /// Turn on personal tool sync for this data root.
    On,
    /// Turn off personal tool sync without restoring files.
    Off,
    /// Learn from the week: once a week, at night, what you told your tools
    /// more than once becomes a rule. Wenlan tells you after, with Undo.
    /// With no answer it says whether this is on.
    Weekly {
        #[arg(value_enum)]
        state: Option<WeeklyState>,
    },
    /// Bring in your personal AI-tool setup and preview the changes.
    Adopt {
        /// Preview the changes, or list the installed files while offline.
        #[arg(long)]
        dry_run: bool,
        /// Confirm the plan shown to the person.
        #[arg(long, conflicts_with = "dry_run")]
        confirm: Option<String>,
    },
    /// Undo the rules moved by Bring in, while that Undo is still available.
    UndoBringIn {
        /// The Undo id printed after Bring in.
        id: String,
    },
    /// Share your rule lines, skills, commands, subagents, MCP servers and
    /// hooks with every managed tool that supports them.
    Share {
        /// Preview what each tool would get.
        #[arg(long)]
        dry_run: bool,
        /// Show every item in the preview.
        #[arg(long)]
        details: bool,
        /// Keep numbered rule lines in their own tools.
        #[arg(long, value_delimiter = ',', value_name = "N[,N]")]
        keep_rule: Vec<usize>,
        /// Confirm the plan shown to the person.
        #[arg(long, conflicts_with = "dry_run")]
        confirm: Option<String>,
    },
    /// Status of the personal setup in each tool.
    Status {
        /// Check for edits and sync approved content now.
        #[arg(long)]
        sync: bool,
    },
    /// To review: list changes, or answer one item.
    ///
    /// Skill proposals and updates also accept `dismiss`. A plan that waits
    /// for your yes (such as taking out the heading) takes just its ID; you
    /// type yes or no when asked. The start of an ID is enough when no other
    /// item starts the same way. An ID alone, at your own terminal, shows
    /// that item whole.
    Review {
        /// The ID shown by `wenlan rules review`, or its start.
        id: Option<String>,
        #[arg(value_enum, requires = "id")]
        answer: Option<ReviewAction>,
        /// Choose the source file when a proposal contains competing edits.
        #[arg(long, value_name = "PATH", requires = "id")]
        file: Option<String>,
    },
    /// Use the shared rules again in one tool that keeps its own version.
    /// Only that tool's rule file changes; you type y when asked.
    UseSharedAgain {
        /// The tool, for example `claude-code` or `codex`.
        tool: String,
        /// Show what would be written, without changing anything.
        #[arg(long)]
        dry_run: bool,
    },
    /// Restore the original tool setup and keep rules you added.
    Restore,
    #[command(hide = true)]
    Sync,
    #[command(hide = true)]
    SkillUpdates,
    #[command(hide = true)]
    Settings {
        /// A local rulesync source folder.
        source: PathBuf,
        /// Show only the proposed settings changes.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ReviewAction {
    /// Keep the change in that tool only (`keep-removed` for a removed file,
    /// `keep-own-version` for a file that no longer holds the shared rules).
    #[value(aliases = ["keep-removed", "keep-own-version"])]
    ToolOnly,
    /// Use the change in all tools (`update` for an AI tool's change to a
    /// skill Wenlan holds).
    #[value(aliases = ["update", "newer"])]
    AllTools,
    /// Leave this out (`skip` for a skill's new version, `leave-out` for an
    /// AI tool's change to a skill Wenlan holds).
    #[value(hide = true, aliases = ["skip", "leave-out", "keep"])]
    Dismiss,
    /// Put the tool back to the earlier version (`put-back` for a removed
    /// file, or to put the shared rules back in a file).
    #[value(alias = "put-back")]
    Revert,
    /// Take back a change Wenlan made by itself (UX-SKILL-51).
    Undo,
    /// `spaces` only: say yes to the new rules of one Space.
    Accept,
    /// `spaces` only: say yes for the whole library.
    AcceptAll,
    /// `spaces` only: leave the new rules out.
    No,
}

impl ReviewAction {
    /// The answer for an item that waits for one, when this word is one.
    fn pullback(self) -> Option<PullbackAction> {
        match self {
            Self::ToolOnly => Some(PullbackAction::ToolOnly),
            Self::AllTools => Some(PullbackAction::AllTools),
            Self::Dismiss => Some(PullbackAction::Dismiss),
            Self::Revert => Some(PullbackAction::Revert),
            Self::Undo | Self::Accept | Self::AcceptAll | Self::No => None,
        }
    }
}

/// The word `spaces` stands for in `wenlan rules review spaces <answer>`.
const SPACES_ID: &str = "spaces";

pub async fn run(
    command: &RulesSetupCmd,
    format: ResolvedFormat,
    quiet: bool,
    agent_name: Option<&str>,
    explicit_session: Option<&str>,
) -> Result<()> {
    run_inner(command, format, quiet, agent_name, explicit_session)
        .await
        .map_err(terminal_error)
}

pub(super) fn terminal_error(error: anyhow::Error) -> anyhow::Error {
    if crate::client::recovery::is_connect_failure(&error) {
        error
    } else {
        anyhow::Error::msg(printable(&format!("{error:#}")))
    }
}

async fn run_inner(
    command: &RulesSetupCmd,
    format: ResolvedFormat,
    quiet: bool,
    agent_name: Option<&str>,
    explicit_session: Option<&str>,
) -> Result<()> {
    let session = wenlan_types::session_context::resolve_session_from_env(explicit_session);
    let named = agent_name.is_some() || session.session.is_some();
    // An AI tool can open a terminal of its own and type the yes, so a command
    // it runs is not the person's, also when it gave no name.
    let the_persons = !named && !in_an_ai_tools_shell();
    if let RulesSetupCmd::Weekly { state } = command {
        let client =
            WenlanClient::for_local_rules_with_identity(agent_name, session.session.as_ref())?;
        if let Some(state) = state {
            ensure!(
                the_persons,
                "Only you can change this. Run it from your own terminal outside an AI session.{}",
                opened_by_an_ai_tool()
            );
            client
                .set_weekly_rules(*state == WeeklyState::On)
                .await
                .map_err(terminal_error)?;
        }
        let on = client.weekly_rules().await.map_err(terminal_error)?;
        println!("{}", weekly_state_line(on));
        return Ok(());
    }
    if matches!(command, RulesSetupCmd::On | RulesSetupCmd::Off) {
        ensure!(
            the_persons,
            "Only you can change your personal tool setup. Run this from your own terminal outside an AI session.{}",
            opened_by_an_ai_tool()
        );
        let on = matches!(command, RulesSetupCmd::On);
        rulesync_personal::set_enabled(on)?;
        println!("Tool sync is {}.", if on { "on" } else { "off" });
        return Ok(());
    }
    if matches!(command, RulesSetupCmd::SharedEdits) {
        let client = after_shared_edit_gate(
            !the_persons,
            io::stdin().is_terminal(),
            io::stdout().is_terminal(),
            || WenlanClient::for_local_rules_with_identity(agent_name, session.session.as_ref()),
        )?;
        return run_shared_edits(&client).await;
    }
    if let RulesSetupCmd::UseSharedAgain { tool, dry_run } = command {
        ensure!(
            the_persons || (*dry_run && !named),
            "{}{}",
            use_shared_again_person_only(tool),
            opened_by_an_ai_tool()
        );
        ensure!(
            *dry_run || (io::stdin().is_terminal() && io::stdout().is_terminal()),
            "Run this command from your own terminal and type y when asked."
        );
        let client = WenlanClient::for_local_rules_with_identity(None, None)?;
        return use_shared_again(&client, format, quiet, tool, *dry_run).await;
    }
    if matches!(command, RulesSetupCmd::Adopt { dry_run: true, .. }) {
        if rulesync_personal::enabled() {
            if let Ok(client) =
                WenlanClient::for_local_rules_with_identity(agent_name, session.session.as_ref())
            {
                let request = AdoptPreviewRequest {
                    home: rulesync_personal::system_home()?.canonicalize()?,
                };
                match client.preview_adoption_as_person(&request).await {
                    Ok(plan) => return show(format, quiet, &plan, plan_for_a_person),
                    // Wenlan is running and refused: say why, not that it is offline.
                    Err(error) if client.health().await.is_ok() => return Err(error),
                    Err(error) => {
                        let mut plan = adoption_plan()?;
                        plan.notes.push(format!(
                            "Rendered preview unavailable ({}).",
                            crate::client::recovery::display_error(&error)
                        ));
                        return show(format, quiet, &plan, plan_for_a_person);
                    }
                }
            }
        }
        return show(format, quiet, &adoption_plan()?, plan_for_a_person);
    }
    if let RulesSetupCmd::Share {
        dry_run: true,
        details,
        keep_rule,
        ..
    } = command
    {
        let client =
            WenlanClient::for_local_rules_with_identity(agent_name, session.session.as_ref())?;
        let plan = client
            .preview_share_as_person(&share_request(keep_rule)?)
            .await?;
        return show(format, quiet, &plan, |plan| {
            sharing_for_a_person(plan, *details, false)
        });
    }
    let confirmed_adopt = matches!(
        command,
        RulesSetupCmd::Adopt {
            confirm: Some(_),
            ..
        } | RulesSetupCmd::Share {
            confirm: Some(_),
            ..
        }
    );
    if matches!(command, RulesSetupCmd::Adopt { confirm: None, .. }) && !the_persons {
        bail!(
            "Only you can change your personal tool setup. Run this from your own terminal outside an AI session. From an AI tool: show the person `wenlan rules adopt --dry-run`, and after they say yes run `wenlan rules adopt --confirm <plan id>`.{}",
            opened_by_an_ai_tool()
        );
    }
    if matches!(command, RulesSetupCmd::Share { confirm: None, .. }) && !the_persons {
        bail!(
            "Only you can change your personal tool setup. Run this from your own terminal outside an AI session. From an AI tool: show the person `wenlan rules share --dry-run`, and after they say yes run `wenlan rules share --confirm <plan id>`.{}",
            opened_by_an_ai_tool()
        );
    }
    ensure!(
        confirmed_adopt
            || matches!(
                command,
                RulesSetupCmd::Status { .. } | RulesSetupCmd::Review { id: None, .. }
            )
            || !named,
        "Only you can change your personal tool setup. Run this from your own terminal outside an AI session."
    );
    ensure!(
        confirmed_adopt
            || matches!(
                command,
                RulesSetupCmd::Sync
                    | RulesSetupCmd::Status { .. }
                    | RulesSetupCmd::Review { id: None, .. }
                    | RulesSetupCmd::SkillUpdates
                    | RulesSetupCmd::Settings { dry_run: true, .. }
            )
            || (the_persons && io::stdin().is_terminal() && io::stdout().is_terminal()),
        "Run this command from your own terminal and type yes when asked.{}",
        opened_by_an_ai_tool()
    );

    if let RulesSetupCmd::UndoBringIn { id } = command {
        let client =
            WenlanClient::for_local_rules_with_identity(agent_name, session.session.as_ref())?;
        let undone = client.undo_bring_in(id).await?;
        return show(format, quiet, &undone, |_| {
            "Put the rules back where they were before Bring in.\n".to_owned()
        });
    }

    let client = WenlanClient::for_local_rules_with_identity(agent_name, session.session.as_ref())?;
    let report = match command {
        RulesSetupCmd::SharedEdits => unreachable!(),
        RulesSetupCmd::On | RulesSetupCmd::Off => unreachable!(),
        RulesSetupCmd::Weekly { .. } => unreachable!(),
        RulesSetupCmd::UseSharedAgain { .. } => unreachable!(),
        RulesSetupCmd::Adopt {
            confirm: confirmed, ..
        } => {
            let expected = AdoptPreviewRequest {
                home: rulesync_personal::system_home()?.canonicalize()?,
            };
            let plan = client.preview_adoption_as_person(&expected).await?;
            if let Some(id) = confirmed {
                ensure!(
                    plan.plan_id == *id && !id.is_empty(),
                    "The setup changed since that preview. Run `wenlan rules adopt --dry-run` again and show the person the new list."
                );
            } else {
                // The person must see the same plan even with --quiet or --format json.
                println!("{}", plan_for_a_person(&plan));
                if !has_anything_to_adopt(&plan) {
                    if let Some(message) = nothing_to_adopt(&plan) {
                        println!("{message}");
                    }
                    return Ok(());
                }
                if !confirm(adopt_question(&plan))? {
                    return Ok(());
                }
            }
            client
                .adopt_rules_as_person(&AdoptRequest {
                    token: plan.token,
                    confirmed_plan_id: confirmed.clone(),
                    home: Some(expected.home),
                })
                .await?
        }
        RulesSetupCmd::UndoBringIn { .. } => unreachable!("handled above"),
        RulesSetupCmd::Share {
            confirm: confirmed,
            details,
            keep_rule,
            ..
        } => match share_with_person(&client, *details, keep_rule, confirmed.as_deref(), false)
            .await?
            .0
        {
            ShareResult::Applied(report) => *report,
            ShareResult::Cancelled | ShareResult::Nothing => return Ok(()),
        },
        RulesSetupCmd::Restore => {
            if !confirm("Restore the original tool setup and keep rules you added?")? {
                return Ok(());
            }
            client.restore_rules_as_person().await?
        }
        RulesSetupCmd::Status { sync } => {
            let sync_report = if *sync {
                Some(client.sync_rules_as_person().await?)
            } else {
                None
            };
            let status = client.rules_setup_status().await;
            if let Some(report) = sync_report.filter(|_| !quiet) {
                let shown_notes = status.as_ref().map_or(&[][..], |status| &status.notes);
                eprint!("{}", report_for_a_person(&report, false, shown_notes));
            }
            let status = status?;
            // Best effort: the delivery list only adds the tools that ask. It
            // answers only the person, so an AI session does not ask.
            let ai_identity = agent_name.is_some() || session.session.is_some();
            let delivery = if ai_identity {
                None
            } else {
                client.rules_delivery().await.ok()
            };
            let on_request = delivery.map_or_else(Vec::new, |delivery| {
                delivery
                    .tools
                    .into_iter()
                    .filter(|tool| tool.connected && tool.state == RulesDeliveryState::OnRequest)
                    .collect()
            });
            return show(format, quiet, &status, |status| {
                status_for_a_person(status, &on_request)
            });
        }
        RulesSetupCmd::Sync => client.sync_rules_as_person().await?,
        RulesSetupCmd::SkillUpdates => {
            let mut review = client.rules_setup_review().await?;
            review
                .items
                .retain(|item| matches!(item.content, RulesReviewContent::SkillUpdate { .. }));
            return show(format, quiet, &review, review_for_a_person);
        }
        RulesSetupCmd::Settings { source, dry_run } => {
            let source = std::path::absolute(source)?;
            let plan = client
                .preview_settings_as_person(&SettingsPreviewRequest {
                    source: source.clone(),
                })
                .await?;
            if *dry_run {
                return show(format, quiet, &plan, settings_plan_for_a_person);
            }
            println!("{}", settings_plan_for_a_person(&plan));
            if (plan.files.is_empty() && plan.notice.is_none())
                || !confirm("Apply these settings to your AI tools on this computer?")?
            {
                return Ok(());
            }
            client
                .apply_settings_as_person(&SettingsApplyRequest {
                    source: Some(source),
                    token: plan.token,
                })
                .await?
        }
        RulesSetupCmd::Review { id, answer, file } => {
            let review = client.rules_setup_review().await?;
            let Some(id) = id else {
                let size = review_list_size(!the_persons);
                // New rules from pages wait as one item, as in the web app.
                let spaces = client.space_rules_suggestions().await.unwrap_or_default();
                // The same Spaces item is in the JSON list, as one more item.
                let listed = review_json_with_spaces(&review, &spaces)?;
                return show(format, quiet, &listed, |_| {
                    with_spaces_item(
                        review_list_for_a_person(&review, size, client.base_url()),
                        &review,
                        &spaces,
                    )
                });
            };
            // `undo` after the ID asks the same as the ID alone (UX-SKILL-50).
            let undo_asked = asks_undo(answer.as_ref());
            if let Some(line) = updated_line(&review, id).filter(|_| undo_asked) {
                if !confirm(&updated_undo_question(line))? {
                    return Ok(());
                }
                let undone = client.undo_rules_skill_update(&line.id).await?;
                return show(format, quiet, &undone, updated_undone);
            }
            if undo_asked {
                refuse_mixed_id(&review, id)?;
            }
            if let Some(line) = shared_line(&review, id).filter(|_| answer.is_none()) {
                // Only the person undoes: one question, as for the other
                // lines Wenlan took without asking.
                if !confirm(&shared_undo_question(line))? {
                    return Ok(());
                }
                let undone = client.undo_rules_skill_update(&line.id).await?;
                return show(format, quiet, &undone, shared_undone);
            }
            if let Some(line) = sent_line(&review, id).filter(|_| undo_asked) {
                if !confirm(&sent_undo_question(line))? {
                    return Ok(());
                }
                let undone = client.undo_rules_skill_update(&line.id).await?;
                return show(format, quiet, &undone, |undone| sent_undone(line, undone));
            }
            if id == SPACES_ID && review.items.iter().all(|item| !item.id.starts_with(id)) {
                return answer_spaces(&client, format, quiet, *answer).await;
            }
            if let Some(line) = applied_line(&review, id) {
                ensure!(
                    matches!(answer, None | Some(ReviewAction::Undo)),
                    "That change is already done. Take it back with `{TO_REVIEW_COMMAND} {} undo`.",
                    one_line(&line.id)
                );
                if answer.is_none() {
                    return show(format, quiet, &review.applied, |_| {
                        format!(
                            "{}\nTake it back with `{TO_REVIEW_COMMAND} {} undo`.\n",
                            applied_result_line(line),
                            one_line(&line.id)
                        )
                    });
                }
                let undone = client.undo_rules_applied(&line.id).await?;
                return show(format, quiet, &undone, undone_message);
            }
            if let Some(line) = removed_line(&review, id).filter(|_| undo_asked) {
                if !confirm(&removed_undo_question(line))? {
                    return Ok(());
                }
                let undone = client.undo_rules_skill_update(&line.id).await?;
                return show(format, quiet, &undone, removed_undone);
            }
            if answer.is_none() && unlisted_shared_id(&review, id) {
                // Not on the list: the daemon knows whether the record is
                // gone (undone, kept, too old) or its line was changed, and
                // says so with the next step. Nothing is undone unasked.
                let undone = client.undo_rules_skill_update(id).await?;
                return show(format, quiet, &undone, shared_undone);
            }
            if answer.is_some() {
                refuse_answer_for_shared_lines(&review, id)?;
            }
            let tools = review.review_tools;
            let all_items = review.items.clone();
            let item = match review_item(review.items, id) {
                Ok(item) => item,
                Err(error) => {
                    let history = client.personal_rule_history().await.unwrap_or_default();
                    let Some(done) = already_applied(&history, id) else {
                        return Err(error);
                    };
                    // An answer was not taken: a script must not read it as done.
                    if answer.is_some() {
                        bail!("{}", done.trim_end());
                    }
                    if !quiet {
                        eprint!("{done}");
                    }
                    return Ok(());
                }
            };
            let twins = twin_plan_ids(&all_items, &item.id);
            if shows_item_without_answer(
                &item.content,
                !item_answers(&item).is_empty(),
                answer.is_some(),
                file.is_some(),
            ) {
                let selected = RulesReviewList {
                    items: vec![item],
                    ..RulesReviewList::default()
                };
                return show(format, quiet, &selected, |list| {
                    review_items_with_limit(list, None, client.base_url())
                });
            }
            let answer = match answer {
                None => None,
                Some(word) => Some(word.pullback().with_context(|| {
                    format!(
                        "That answer is not for this item. Answer it with `{TO_REVIEW_COMMAND} {} <answer>`: {}.",
                        one_line(&item.id),
                        item_answers(&item)
                    )
                })?),
            };
            return match review_step(item, answer, file.as_deref())? {
                ReviewStep::Plan(plan) => {
                    print!("{}", personal_rule_plan(&plan, client.base_url()));
                    if answer_personal_plan(&client, &plan).await? {
                        // The same suggestion made again is answered with it,
                        // as in the web app, so it does not come back (UX-SKILL-55).
                        for twin in twins {
                            let _ = client
                                .decline_merge_page_rules(
                                    &wenlan_types::personal_rules::PersonalRuleApplyRequest {
                                        plan_id: twin,
                                        with_also: false,
                                        expected_plan: None,
                                    },
                                )
                                .await;
                        }
                    }
                    Ok(())
                }
                ReviewStep::Update(id) => {
                    let plan = client.rules_skill_update_plan(&id).await?;
                    print!("{}", skill_update_changes(&plan));
                    if !confirm(&skill_update_question(&plan))? {
                        return Ok(());
                    }
                    let taken = client.take_rules_skill_update(&id, &plan.token).await?;
                    show(format, quiet, &taken, |taken| {
                        format!(
                            "Updated {} to {}.\n",
                            one_line(&taken.name),
                            one_line(&taken.to)
                        )
                    })
                }
                ReviewStep::Answer(item, action) => {
                    answer_item(&client, format, quiet, item, &tools, action, file.clone()).await
                }
            };
        }
    };
    let show_kept_in_place = matches!(
        command,
        RulesSetupCmd::Share { .. }
            | RulesSetupCmd::Sync
            | RulesSetupCmd::Adopt {
                confirm: Some(_),
                ..
            }
    );
    show(format, quiet, &report, |report| {
        report_for_a_person(report, show_kept_in_place, &[])
    })?;
    if matches!(command, RulesSetupCmd::Adopt { .. })
        && !quiet
        && matches!(format, ResolvedFormat::Table)
    {
        if let Some(line) = bring_in_undo_line(report.bring_in_undo_id.as_deref()) {
            println!("{line}");
        }
    }
    // After bringing tools in, say how to use the same rules in all of them.
    if matches!(command, RulesSetupCmd::Adopt { confirm: None, .. })
        && !quiet
        && matches!(format, ResolvedFormat::Table)
    {
        if let Ok(plan) = client.preview_share_as_person(&share_request(&[])?).await {
            if has_share(&plan) {
                println!("{SHARE_NEXT}");
            }
        }
    }
    Ok(())
}

/// The refusal names the command to type, with the tool's own id.
fn use_shared_again_person_only(tool: &str) -> String {
    let tool = named_target(tool).map_or(tool, |target| target.agent);
    format!(
        "Only you can use the shared rules again in a tool that keeps its own version. Run `wenlan rules use-shared-again {tool}` from your own terminal outside an AI session."
    )
}

/// The tool a person named by its agent id (`claude-code`) or tool id.
fn named_target(tool: &str) -> Option<&'static rulesync_personal::PersonalTarget> {
    rulesync_personal::PERSONAL_TARGETS
        .iter()
        .find(|target| target.agent == tool || target.id == tool)
}

/// `wenlan rules use-shared-again <tool>`: show the one file it writes, then
/// write it after the person's yes. Nothing else changes.
async fn use_shared_again(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    tool: &str,
    dry_run: bool,
) -> Result<()> {
    let name = named_target(tool).map_or(tool, |target| target.tool.display_name());
    let home = rulesync_personal::system_home()?.canonicalize()?;
    let plan = client
        .preview_use_shared_again_as_person(&UseSharedAgainPreviewRequest {
            home: home.clone(),
            tool: tool.to_owned(),
        })
        .await?;
    let shown = |plan: &AdoptionPlan| one_tool_plan_for_a_person(plan, name);
    if dry_run {
        return show(format, quiet, &plan, shown);
    }
    // The person must see the same plan even with --quiet or --format json.
    print!("{}", shown(&plan));
    if !confirm(&format!(
        "Use the shared rules again in {name}? Only this file changes."
    ))? {
        return Ok(());
    }
    let report = client
        .use_shared_again_as_person(&UseSharedAgainRequest {
            home,
            tool: tool.to_owned(),
            token: plan.token,
        })
        .await?;
    show(format, quiet, &report, |report| {
        report_for_a_person(report, false, &[])
    })
}

fn one_tool_plan_for_a_person(plan: &AdoptionPlan, name: &str) -> String {
    plan_for_a_person(plan).replacen(
        "Bring in\n",
        &format!("Use the shared rules again in {}\n", one_line(name)),
        1,
    )
}

const SHARE_NEXT: &str =
    "\nNext: run `wenlan rules share` to see which rules and skills can be used in all your tools.";

/// Whether the words after an ID ask to undo a skill change Wenlan made by
/// itself: the ID alone, as the list prints it, or `undo`, as the reply to an
/// AI tool's save prints it (UX-SKILL-50). Any other word answers a waiting item.
fn asks_undo(answer: Option<&ReviewAction>) -> bool {
    matches!(answer, None | Some(ReviewAction::Undo))
}

/// The item a person named by its ID or by the start of it. An ID that
/// matches nothing, or a start more than one item shares, says so.
fn review_item(mut items: Vec<RulesReviewItem>, id: &str) -> Result<RulesReviewItem> {
    if let Some(at) = items.iter().position(|item| item.id == id) {
        return Ok(items.swap_remove(at));
    }
    let mut found: Vec<RulesReviewItem> = items
        .into_iter()
        .filter(|item| !id.is_empty() && item.id.starts_with(id))
        .collect();
    match found.len() {
        0 => bail!(
            "Nothing waiting for review has the ID {}. Run `{TO_REVIEW_COMMAND}` to see what is waiting.",
            one_line(id)
        ),
        1 => Ok(found.remove(0)),
        _ => bail!(
            "More than one item starts with {}: {}. Type more of the ID.",
            one_line(id),
            found
                .iter()
                .map(|item| one_line(&item.id))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// The line a person named: the one with exactly this ID, else the only one
/// whose ID starts with it. A full ID always finds its own line, also when a
/// longer ID that starts the same (`eli5-zh` after `eli5`) is listed first.
fn named<'a, T>(lines: &'a [T], id: &str, line_id: impl Fn(&T) -> &str) -> Option<&'a T> {
    if let Some(exact) = lines.iter().find(|line| line_id(line) == id) {
        return Some(exact);
    }
    let mut found = lines.iter().filter(|line| line_id(line).starts_with(id));
    let line = found.next()?;
    found.next().is_none().then_some(line)
}

/// The update Wenlan took by itself that a person named by its ID or the
/// start of it, when nothing waiting for review is meant.
fn updated_line<'a>(
    review: &'a RulesReviewList,
    id: &str,
) -> Option<&'a wenlan_types::rulesync::SkillUpdatedLine> {
    if id.is_empty() || review.items.iter().any(|item| item.id.starts_with(id)) {
        return None;
    }
    named(&review.updated, id, |line| &line.id)
}

/// The change Wenlan made by itself that a person named, as [`updated_line`]
/// finds an update. A change shown in the list is found by the start of its ID.
fn applied_line<'a>(review: &'a RulesReviewList, id: &str) -> Option<&'a AppliedChangeLine> {
    if id.is_empty() || review.items.iter().any(|item| item.id.starts_with(id)) {
        return None;
    }
    named(&review.applied, id, |line| &line.id)
}

/// `3 rules added from your pages`, `Wenlan stopped sending 2 rules that weren't your own words`.
pub(super) fn applied_result_line(line: &AppliedChangeLine) -> String {
    // The weekly pass says what it did in plain words, with no number.
    if let (Some(words), false) = (line.from.weekly_line(), line.waiting) {
        return words.to_owned();
    }
    let rules = plural(line.count, "rule");
    match (line.kind, line.waiting) {
        (_, true) => format!(
            "{rules} {}: a tool's rule file needs your review first",
            if line.count == 1 { "waits" } else { "wait" }
        ),
        (AppliedChangeKind::Added, _) => format!("{rules} added from your pages"),
        (AppliedChangeKind::TakenOut, _) => {
            let were = if line.count == 1 {
                "that wasn't"
            } else {
                "that weren't"
            };
            format!("Wenlan stopped sending {rules} {were} your own words")
        }
        (AppliedChangeKind::Changed, _) => format!(
            "{} changed your rules",
            line.by.as_deref().unwrap_or("An AI tool")
        ),
    }
}

/// What `wenlan rules weekly` says, in the app's words.
fn weekly_state_line(on: bool) -> String {
    if on {
        "Learn from the week is on. Once a week, at night, what you told your tools more than once becomes a rule, and Wenlan tells you after, with Undo. Turn it off with `wenlan rules weekly off`.".to_owned()
    } else {
        "Learn from the week is off. Turn it on with `wenlan rules weekly on`.".to_owned()
    }
}

fn applied_for_a_person(applied: &[AppliedChangeLine]) -> String {
    let mut out = String::new();
    for line in applied {
        writeln!(
            out,
            "{}.  Undo: {TO_REVIEW_COMMAND} {} undo",
            applied_result_line(line),
            one_line(&line.id)
        )
        .unwrap();
        // The rules themselves, so the person sees which ones.
        for text in &line.texts {
            writeln!(out, "  - {}", one_line(text.trim())).unwrap();
        }
    }
    out
}

/// What an Undo of a change Wenlan made says, in the web app's words.
pub(super) fn undone_message(undone: &wenlan_types::rulesync::AppliedChangeUndone) -> String {
    let mut out = match undone.kind {
        // Nothing was written yet, so nothing was taken out or put back.
        AppliedChangeKind::TakenOut if undone.waiting && undone.count == 1 => {
            "Wenlan won't take this rule out.\n".to_string()
        }
        AppliedChangeKind::TakenOut if undone.waiting => {
            format!("Wenlan won't take these {} rules out.\n", undone.count)
        }
        _ if undone.waiting && undone.count == 1 => "Wenlan won't send this rule.\n".to_string(),
        _ if undone.waiting => format!("Wenlan won't send these {} rules.\n", undone.count),
        AppliedChangeKind::Changed => "Put your rules back as they were.\n".to_string(),
        // Every line stayed: nothing was taken out, so it says nothing was.
        AppliedChangeKind::Added if undone.count == 0 => String::new(),
        AppliedChangeKind::Added => format!(
            "Took {} out of your tools. Wenlan won't add {} again.\n",
            plural(undone.count, "rule"),
            if undone.count == 1 { "it" } else { "them" }
        ),
        AppliedChangeKind::TakenOut => format!(
            "Put {} back in your tools. Wenlan won't take {} out again.\n",
            plural(undone.count, "rule"),
            if undone.count == 1 { "it" } else { "them" }
        ),
    };
    if undone.kept > 0 {
        out.push_str(&format!(
            "{} stayed because {} yours now.\n",
            plural(undone.kept, "rule"),
            if undone.kept == 1 {
                "it is"
            } else {
                "they are"
            }
        ));
    }
    out
}

/// `wenlan rules review spaces [accept-all|no]`: the new rules of each Space
/// that waits, answered for the person at their own terminal.
async fn answer_spaces(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    answer: Option<ReviewAction>,
) -> Result<()> {
    let spaces = client.space_rules_suggestions().await?;
    let Some(answer) = answer else {
        return show(format, quiet, &spaces, |spaces| {
            if spaces.is_empty() {
                return "No new rules from your pages wait for you.\n".to_string();
            }
            let mut out = String::new();
            for space in spaces {
                writeln!(
                    out,
                    "{}: {}",
                    one_line(&space.space_name),
                    plural(space.lines.len(), "new rule")
                )
                .unwrap();
            }
            out.push_str(&format!(
                "Answer with `{TO_REVIEW_COMMAND} {SPACES_ID} accept-all` (all Spaces, now and later), `accept` (these, each Space on its own) or `no`.\n"
            ));
            out
        });
    };
    if spaces.is_empty() {
        // The library's one yes is recorded with the first Space it covers;
        // with none waiting there is nothing to answer and nothing recorded.
        return show(format, quiet, &0usize, |_| {
            "Nothing is waiting for an answer, so nothing was accepted or recorded.\n".to_string()
        });
    }
    let (accept, library) = match answer {
        ReviewAction::AcceptAll => (true, true),
        ReviewAction::Accept => (true, false),
        ReviewAction::No => (false, false),
        _ => bail!("Answer `{SPACES_ID}` with accept-all, accept or no."),
    };
    let mut done = 0;
    for (at, space) in spaces.iter().enumerate() {
        // Each Space is answered as itself; the library's yes comes with the
        // last one, so no Space the person was shown waits to be judged by
        // the evidence bar in between.
        client
            .answer_space_rules(&space.space_id, accept, library && at + 1 == spaces.len())
            .await?;
        done += 1;
    }
    show(format, quiet, &done, |done| {
        format!(
            "{} answered{}.\n",
            plural(*done, "Space"),
            if library {
                " for the whole library"
            } else {
                ""
            }
        )
    })
}

/// The tool edit Wenlan sent on by itself that a person named, as
/// [`updated_line`] finds an update.
fn sent_line<'a>(
    review: &'a RulesReviewList,
    id: &str,
) -> Option<&'a wenlan_types::rulesync::ToolChangeSentLine> {
    if id.is_empty() || review.items.iter().any(|item| item.id.starts_with(id)) {
        return None;
    }
    named(&review.sent, id, |line| &line.id)
}

/// The skill removal a person named, as [`updated_line`] finds an update.
fn removed_line<'a>(
    review: &'a RulesReviewList,
    id: &str,
) -> Option<&'a wenlan_types::rulesync::SkillRemovedLine> {
    if id.is_empty() || review.items.iter().any(|item| item.id.starts_with(id)) {
        return None;
    }
    named(&review.removed, id, |line| &line.id)
}

pub(super) fn updated_undo_question(line: &wenlan_types::rulesync::SkillUpdatedLine) -> String {
    format!(
        "Undo the update of {} to {}?",
        one_line(&line.name),
        one_line(&line.to)
    )
}

pub(super) fn updated_undone(undone: &wenlan_types::rulesync::SkillUpdateTaken) -> String {
    format!(
        "Put {} back to {}. This new version is skipped.\n",
        one_line(&undone.name),
        one_line(&undone.to)
    )
}

pub(super) fn sent_undo_question(line: &wenlan_types::rulesync::ToolChangeSentLine) -> String {
    let (name, tools) = (one_line(&line.name), tool_names(&line.tools));
    match line.answer.as_deref() {
        Some("dismissed") => return format!("Bring back the suggestion for {name}?"),
        Some("added") => {
            return format!("Remove {name} from {tools} and bring back the suggestion?")
        }
        // A tool that had no copy before the yes loses the one it got.
        Some("accepted") => {
            return format!(
                "Put {name} back as it was before your yes, in {tools}, \
                 and bring back the suggestion?"
            )
        }
        _ => {}
    }
    if line.from_ai_tool && line.added {
        let by = if line.from_library {
            "It came from your other computer and stays there."
        } else {
            "An AI tool added it."
        };
        format!("Remove {name} from {tools} and from Wenlan? {by} Wenlan will ask again if the same text is saved.")
    } else if line.from_ai_tool {
        let (by, also) = if line.from_library {
            (
                "your other computer",
                " Your other computers get that text too.",
            )
        } else {
            ("an AI tool", "")
        };
        format!("Put {name} back to the text from before {by} changed it, in {tools}?{also} Wenlan will ask again if the same text is saved.")
    } else {
        format!(
            "Give {tools} the earlier {name} back? Your change stays in {}.",
            one_line(&line.tool)
        )
    }
}

pub(super) fn sent_undone(
    line: &wenlan_types::rulesync::ToolChangeSentLine,
    undone: &wenlan_types::rulesync::SkillUpdateTaken,
) -> String {
    let (name, tools) = (one_line(&undone.name), tool_names(&undone.tools));
    match line.answer.as_deref() {
        Some("accepted") => {
            return format!(
                "{name} is back as it was before your yes in {tools}. {name} is waiting again.\n"
            )
        }
        Some(_) => return format!("{name} is waiting again.\n"),
        None => {}
    }
    if line.from_ai_tool && line.added {
        return format!("{name} is removed from {tools} and from Wenlan.\n");
    }
    if line.from_ai_tool {
        return format!("{name} is back to the earlier text in {tools}.\n");
    }
    format!(
        "{tools} now ha{} the earlier {name} again. Your change stays in {}.\n",
        if undone.tools.len() == 1 { "s" } else { "ve" },
        one_line(&undone.to)
    )
}

pub(super) fn removed_undo_question(line: &wenlan_types::rulesync::SkillRemovedLine) -> String {
    format!(
        "Put {} back in {}?",
        one_line(&line.name),
        removed_from(&line.tools)
    )
}

pub(super) fn removed_undone(undone: &wenlan_types::rulesync::SkillUpdateTaken) -> String {
    format!(
        "Put {} back in {}.\n",
        one_line(&undone.name),
        removed_from(&undone.tools)
    )
}

/// The one question before shared rule lines leave every tool.
pub(super) fn shared_undo_question(line: &wenlan_types::rulesync::RuleLinesSharedLine) -> String {
    let rule = line
        .lines
        .iter()
        .map(|line| one_line(line.trim().trim_start_matches(['-', '*', '+']).trim()))
        .collect::<Vec<_>>()
        .join("; ");
    if !line.waiting.is_empty() {
        return format!(
            "Take \u{201c}{rule}\u{201d} out of your tools, {} included? {} still keep{} it until the edit waiting for review there is answered.",
            one_line(&line.tool),
            tool_names(&line.waiting),
            if line.waiting.len() == 1 { "s" } else { "" }
        );
    }
    format!(
        "Take \u{201c}{rule}\u{201d} out of every tool, {} included?",
        one_line(&line.tool)
    )
}

/// What Undo of shared rule lines did. A tool whose rules file has an edit
/// waiting for review is never written, so it still has the line.
pub(super) fn shared_undone(undone: &wenlan_types::rulesync::SkillUpdateTaken) -> String {
    let rule = one_line(&undone.name);
    if undone.waiting.is_empty() {
        return format!(
            "Took \u{201c}{rule}\u{201d} out of the rules of every tool, {} included. Add it again in a tool to share it again.\n",
            one_line(&undone.to)
        );
    }
    let reached: Vec<String> = std::iter::once(&undone.to)
        .chain(&undone.tools)
        .filter(|tool| !undone.waiting.contains(tool))
        .cloned()
        .collect();
    let waiting = tool_names(&undone.waiting);
    let has = if undone.waiting.len() == 1 {
        "has"
    } else {
        "have"
    };
    let out_of = if reached.is_empty() {
        "the shared rules".to_owned()
    } else {
        tool_names(&reached)
    };
    format!(
        "Took \u{201c}{rule}\u{201d} out of {out_of}. {waiting} {has} an edit waiting for review, so the line is still there until that edit is answered. Run `{TO_REVIEW_COMMAND}` to see it.\n"
    )
}

/// Shared rule lines are undone without an answer word: an extra word says
/// the usage, never that a listed ID does not exist.
fn refuse_answer_for_shared_lines(review: &RulesReviewList, id: &str) -> Result<()> {
    let listed = shared_line(review, id).map(|line| line.id.as_str());
    if listed.is_none() && !unlisted_shared_id(review, id) {
        return Ok(());
    }
    bail!(
        "Shared lines are undone without an answer word. To undo, run: {TO_REVIEW_COMMAND} {}",
        one_line(listed.unwrap_or(id))
    )
}

/// A full shared-lines ID that the review list does not show: only the
/// daemon can say why (undone, kept, older than 14 days, or changed since).
fn unlisted_shared_id(review: &RulesReviewList, id: &str) -> bool {
    is_full_shared_id(id)
        && !review.items.iter().any(|item| item.id.starts_with(id))
        && !review.shared_lines.iter().any(|line| line.id == id)
}

/// The ID of shared rule lines in full, as the review list gives it.
fn is_full_shared_id(id: &str) -> bool {
    id.strip_prefix("sent:rule:")
        .is_some_and(|hex| hex.len() == 12 && hex.chars().all(|ch| ch.is_ascii_hexdigit()))
}

/// Refuses a start of an ID that names lines of more than one kind (an
/// update, a sent edit, shared rule lines), so a short ID never undoes the
/// wrong one.
fn refuse_mixed_id(review: &RulesReviewList, id: &str) -> Result<()> {
    if id.is_empty() || review.items.iter().any(|item| item.id.starts_with(id)) {
        return Ok(());
    }
    let ids: Vec<&str> = review
        .updated
        .iter()
        .map(|line| line.id.as_str())
        .chain(review.sent.iter().map(|line| line.id.as_str()))
        .chain(review.shared_lines.iter().map(|line| line.id.as_str()))
        .chain(review.removed.iter().map(|line| line.id.as_str()))
        .filter(|line| line.starts_with(id))
        .collect();
    if ids.len() > 1 && !ids.contains(&id) {
        bail!(
            "More than one item starts with {}: {}. Type more of the ID.",
            one_line(id),
            ids.iter()
                .map(|id| one_line(id))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    Ok(())
}

/// The rule lines Wenlan shared that a person named, as [`sent_line`] finds
/// a sent edit.
fn shared_line<'a>(
    review: &'a RulesReviewList,
    id: &str,
) -> Option<&'a wenlan_types::rulesync::RuleLinesSharedLine> {
    if id.is_empty() || review.items.iter().any(|item| item.id.starts_with(id)) {
        return None;
    }
    named(&review.shared_lines, id, |line| &line.id)
}

/// `Codex`, `Codex and Cursor`, `Codex, Cursor and OpenCode`.
pub(super) fn tool_names(tools: &[String]) -> String {
    match tools {
        [] => "no tool".into(),
        [only] => one_line(only),
        [first @ .., last] => format!(
            "{} and {}",
            first
                .iter()
                .map(|tool| one_line(tool))
                .collect::<Vec<_>>()
                .join(", "),
            one_line(last)
        ),
    }
}

/// What `wenlan rules review <id> [answer]` does with the item it found.
#[derive(Debug)]
enum ReviewStep {
    /// A waiting plan: show it and ask yes or no.
    Plan(wenlan_types::personal_rules::PersonalRulePlan),
    /// A skill's new version Wenlan can download, shown and then asked.
    Update(String),
    /// Any other item, answered with the person's answer.
    Answer(RulesReviewItem, PullbackAction),
}

/// Whether `wenlan rules review <id>` with nothing after it shows the item
/// whole. A plan asks its yes or no, an updatable skill asks to update, and
/// an item nobody can answer yet says so, as before.
fn shows_item_without_answer(
    content: &RulesReviewContent,
    can_be_answered: bool,
    has_answer: bool,
    has_file: bool,
) -> bool {
    can_be_answered
        && !has_answer
        && !has_file
        && !matches!(
            content,
            RulesReviewContent::PersonalPlan { .. }
                | RulesReviewContent::SkillUpdate {
                    can_update: true,
                    ..
                }
        )
}

fn review_step(
    item: RulesReviewItem,
    answer: Option<PullbackAction>,
    file: Option<&str>,
) -> Result<ReviewStep> {
    if let RulesReviewContent::PersonalPlan { plan } = item.content {
        ensure!(
            answer.is_none() && file.is_none(),
            "Run `{TO_REVIEW_COMMAND} {}` and type yes or no when asked.",
            one_line(&item.id)
        );
        return Ok(ReviewStep::Plan(plan));
    }
    if answer.is_none()
        && matches!(
            item.content,
            RulesReviewContent::SkillUpdate {
                can_update: true,
                ..
            }
        )
    {
        return Ok(ReviewStep::Update(item.id));
    }
    let answers = item_answers(&item);
    if answers.is_empty() {
        let mut message = format!("Nothing can be answered for {} yet.", one_line(&item.id));
        if let Some(notice) = item_notice(&item) {
            message.push(' ');
            message.push_str(&one_line(notice));
        }
        bail!(message);
    }
    let Some(answer) = answer else {
        bail!(
            "Answer it with `{TO_REVIEW_COMMAND} {} <answer>`: {answers}.",
            one_line(&item.id)
        );
    };
    Ok(ReviewStep::Answer(item, answer))
}

/// The note an item carries when it cannot be answered yet.
fn item_notice(item: &RulesReviewItem) -> Option<&str> {
    match &item.content {
        RulesReviewContent::Settings { plan } => plan.notice.as_deref(),
        _ => None,
    }
}

#[cfg(test)]
pub(super) fn review_answers_for_test(item: &RulesReviewItem) -> String {
    item_answers(item)
}

/// The answers a person can type for `item`, as the review list shows them.
fn item_answers(item: &RulesReviewItem) -> String {
    let tool_edit = matches!(item.content, RulesReviewContent::ToolEdit { .. });
    item.answers
        .iter()
        .filter(|&&answer| !tool_edit || answer != PullbackAction::Dismiss)
        .map(|&answer| answer_label(item, answer))
        .collect::<Vec<_>>()
        .join(", ")
}

async fn answer_item(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    item: RulesReviewItem,
    tools: &BTreeMap<String, RulesSetupTool>,
    action: PullbackAction,
    file: Option<String>,
) -> Result<()> {
    let action = match (&item.content, action) {
        (RulesReviewContent::ToolEdit { card }, PullbackAction::Dismiss) => match card.kind {
            PullbackKind::Scope => PullbackAction::ToolOnly,
            PullbackKind::Conflict => {
                bail!("This review puts the tool back to the earlier version. Use `revert`.");
            }
        },
        (_, action) => action,
    };
    if !item.answers.contains(&action) {
        bail!("Available answers: {}", item_answers(&item));
    }
    ensure!(
        file.is_none() || matches!(item.content, RulesReviewContent::ToolEdit { .. }),
        "--file only selects a tool edit."
    );
    let report = match item.content {
        RulesReviewContent::ToolEdit { card } => {
            let target = review_target(&card, file.as_deref(), tools);
            let decision = PullbackDecision {
                id: item.id,
                action,
                file,
            };
            let preview = client.preview_rules_review_as_person(&decision).await?;
            let mut text = printable(&preview.plan);
            text.push('\n');
            append_diff(&mut text, &preview.diff);
            if !review_confirmation(
                &mut io::stdin().lock(),
                &mut io::stdout(),
                &decision,
                &target,
                &text,
            )? {
                println!("Cancelled.");
                return Ok(());
            }
            client.review_rules_as_person(&decision).await?
        }
        RulesReviewContent::SkillProposal { proposal } => {
            let (choice, scope) = match action {
                // The newer copy goes to the tools that hold the skill.
                PullbackAction::AllTools if proposal.twin.is_some() => {
                    (SkillReviewChoice::Accept, Some(proposal.scope))
                }
                PullbackAction::AllTools => {
                    (SkillReviewChoice::Accept, Some(SavedSkillScope::Shared))
                }
                PullbackAction::ToolOnly => {
                    let scope = match proposal.origin {
                        SkillProposalOrigin::Agent { .. } => proposal.scope,
                        SkillProposalOrigin::Tool { tool }
                        | SkillProposalOrigin::Delivery { tool } => SavedSkillScope::Tool { tool },
                    };
                    (SkillReviewChoice::Accept, Some(scope))
                }
                PullbackAction::Dismiss => (SkillReviewChoice::Dismiss, None),
                PullbackAction::Revert => unreachable!("checked answers"),
            };
            return review_saved_skill(client, format, quiet, &proposal.id, choice, scope).await;
        }
        RulesReviewContent::SkillUpdate { update, .. } => {
            if confirm(&format!(
                "Skip this new version of {}?",
                one_line(&update.name)
            ))? {
                client.dismiss_rules_skill_update(&item.id).await?;
                return show(format, quiet, &item.id, |_| {
                    "Skipped this version.\n".into()
                });
            }
            return Ok(());
        }
        RulesReviewContent::Settings { plan } => {
            println!("{}", settings_plan_for_a_person(&plan));
            if !confirm("Apply these settings to your AI tools on this computer?")? {
                return Ok(());
            }
            client
                .apply_settings_as_person(&SettingsApplyRequest {
                    source: None,
                    token: plan.token,
                })
                .await?
        }
        RulesReviewContent::PersonalPlan { .. } => unreachable!("review_step shows plans"),
    };
    show(format, quiet, &report, |report| {
        report_for_a_person(report, false, &[])
    })
}

/// The word a person types for `answer` on this item. A removed file's card
/// says "Put it back" and "Keep it removed", and a file that no longer holds
/// the shared rules says "Keep <tool>'s own version" and "Put the shared rules
/// back", so their words match.
fn answer_label(item: &RulesReviewItem, answer: PullbackAction) -> &'static str {
    // An AI tool's change to a skill Wenlan holds is an update to leave out,
    // the words its card uses (UX-SKILL-50).
    if let RulesReviewContent::SkillProposal { proposal } = &item.content {
        if proposal.twin.is_some() {
            match answer {
                PullbackAction::AllTools => return "newer",
                PullbackAction::Dismiss => return "keep",
                _ => {}
            }
        }
        if super::skills::is_held_change(proposal) {
            match answer {
                PullbackAction::AllTools => return "update",
                PullbackAction::Dismiss => return "leave-out",
                _ => {}
            }
        }
    }
    let RulesReviewContent::ToolEdit { card } = &item.content else {
        return answer_word(answer);
    };
    let removed = card.reason_code == Some(RulesSetupCode::RuleFileRemoved);
    let leaves = !card.leaves_shared.is_empty();
    match answer {
        PullbackAction::ToolOnly if removed => "keep-removed",
        PullbackAction::Revert if removed => "put-back",
        PullbackAction::ToolOnly if leaves => "keep-own-version",
        PullbackAction::Revert if leaves => "put-back",
        answer => answer_word(answer),
    }
}

/// The file this answer is about, when keeping it in its tool would make it
/// leave the shared rules.
fn leaving_file<'a>(
    card: &'a wenlan_types::rulesync::PullbackCard,
    file: Option<&str>,
) -> Option<&'a str> {
    let file = match file {
        Some(file) => file,
        None => match card.files.as_slice() {
            [only] => only,
            _ => return None,
        },
    };
    card.leaves_shared
        .iter()
        .find(|leaving| leaving.as_str() == file)
        .map(String::as_str)
}

/// Several tools changed the same thing differently. One same change in
/// several tools' rules files needs no choice.
fn must_choose_a_file(card: &PullbackCard) -> bool {
    card.files.len() > 1
        && !matches!(
            card.reason_code,
            Some(RulesSetupCode::UnverifiedRule | RulesSetupCode::ScopeEdit)
        )
}

/// The tool whose rule file is `file`, by its display name.
fn rule_file_tool(file: &str) -> Option<&'static str> {
    rulesync_personal::PERSONAL_TARGETS
        .iter()
        .find(|target| target.rules.destination == file)
        .map(|target| target.tool.display_name())
}

fn answer_word(answer: PullbackAction) -> &'static str {
    match answer {
        PullbackAction::AllTools => "all-tools",
        PullbackAction::ToolOnly => "tool-only",
        PullbackAction::Dismiss => "dismiss",
        PullbackAction::Revert => "revert",
    }
}

/// The file and the tool a tool-edit answer is about, as the confirm
/// question names them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReviewTarget {
    file: String,
    tool: String,
    removed: bool,
    /// The file that leaves the shared rules if its tool keeps this change.
    leaving: Option<String>,
}

fn review_target(
    card: &PullbackCard,
    chosen: Option<&str>,
    tools: &BTreeMap<String, RulesSetupTool>,
) -> ReviewTarget {
    let files: Vec<&str> = match chosen {
        Some(file) => vec![file],
        None => card.files.iter().map(String::as_str).collect(),
    };
    let mut names: Vec<&str> = files
        .iter()
        .filter_map(|file| tools.get(*file).map(|tool| tool.name.as_str()))
        .collect();
    names.sort_unstable();
    names.dedup();
    ReviewTarget {
        file: files
            .iter()
            .map(|file| file_label(file))
            .collect::<Vec<_>>()
            .join(", "),
        tool: if names.is_empty() {
            "this tool".into()
        } else {
            names
                .iter()
                .map(|name| one_line(name))
                .collect::<Vec<_>>()
                .join(", ")
        },
        removed: card.reason_code == Some(RulesSetupCode::RuleFileRemoved)
            || !card.files.is_empty() && card.files.iter().all(|file| card.removed.contains(file)),
        leaving: leaving_file(card, chosen).map(str::to_owned),
    }
}

fn review_confirmation(
    input: &mut dyn io::BufRead,
    output: &mut dyn io::Write,
    decision: &PullbackDecision,
    target: &ReviewTarget,
    preview: &str,
) -> Result<bool> {
    writeln!(output, "{}", preview.trim_end())?;
    let ReviewTarget {
        file,
        tool,
        removed,
        leaving,
    } = target;
    if let Some(leaving) = leaving {
        let tool = rule_file_tool(leaving).unwrap_or("this tool");
        let question = match decision.action {
            PullbackAction::ToolOnly | PullbackAction::Dismiss => Some(format!(
                "Keep {tool}'s own version of {}? Wenlan stops updating this file.",
                file_label(leaving)
            )),
            PullbackAction::Revert => Some(format!(
                "Put the shared rules back in {}?",
                file_label(leaving)
            )),
            PullbackAction::AllTools => None,
        };
        if let Some(question) = question {
            return person_says_yes(input, output, &question);
        }
    }
    let question = match decision.action {
        PullbackAction::ToolOnly | PullbackAction::Dismiss if *removed => {
            format!("Keep {file} removed for {tool} only?")
        }
        PullbackAction::ToolOnly | PullbackAction::Dismiss => {
            format!("Keep the change in {file} for {tool} only?")
        }
        PullbackAction::AllTools => {
            format!("Use the change in {file} from {tool} in all compatible tools?")
        }
        PullbackAction::Revert if *removed => format!("Put {file} back for {tool}?"),
        PullbackAction::Revert => {
            format!("Put {file} back to the earlier version for {tool}?")
        }
    };
    person_says_yes(input, output, &question)
}

fn adoption_plan() -> Result<AdoptionPlan> {
    rulesync_personal::plan_adoption_offline(&rulesync_personal::system_home()?)
}

/// What `wenlan setup` tells the person once their tool setup is in.
#[derive(Debug, Serialize)]
struct SetupSync {
    tools: Vec<String>,
    rules: Option<usize>,
    skills: usize,
    following: usize,
    copied: usize,
    left_alone: usize,
}

impl SetupSync {
    /// No rule and no skill was brought in, so there is nothing to undo and
    /// nothing worth a "set up" line.
    fn changed_nothing(&self) -> bool {
        self.rules.unwrap_or(0) == 0 && self.skills == 0
    }
}

fn share_request(keep_rule: &[usize]) -> Result<SharePreviewRequest> {
    Ok(SharePreviewRequest {
        home: rulesync_personal::system_home()?.canonicalize()?,
        keep_rule: Some(keep_rule.to_vec()),
    })
}

enum ShareResult {
    Applied(Box<RulesSyncReport>),
    Cancelled,
    Nothing,
}

/// Both setup and `rules share` use the same preview, approval and write path.
/// Setup asks only about hooks, which run commands: for the rest, running it is
/// the person's yes, and `wenlan rules restore` takes it all back.
async fn share_with_person(
    client: &WenlanClient,
    details: bool,
    keep_rule: &[usize],
    confirmed: Option<&str>,
    setup: bool,
) -> Result<(ShareResult, SharingPlan)> {
    let expected = share_request(keep_rule)?;
    let plan = client.preview_share_as_person(&expected).await?;
    let ask = !setup || plan.tools.iter().any(|tool| !tool.hooks.is_empty());
    if let Some(id) = confirmed {
        ensure!(
            plan.plan_id == id && !id.is_empty(),
            "The setup changed after the preview. Run `wenlan rules share --dry-run` again and show the person the new list."
        );
    } else {
        // The person must see the plan even with --quiet or --format json.
        let preview = sharing_for_a_person(&plan, details, setup);
        if !setup {
            print!("{preview}");
        } else if details || (ask && has_share(&plan)) {
            print!("{}", wrap_setup_text(&preview)?);
        }
        if !has_share(&plan) {
            return Ok((ShareResult::Nothing, plan));
        }
        if ask && !share_confirmation(&plan, &mut io::stdin().lock(), &mut io::stdout())? {
            if !setup {
                println!("Cancelled.");
            }
            return Ok((ShareResult::Cancelled, plan));
        }
    }
    let mut report = client
        .share_rules_as_person(&ShareRequest {
            approval: AdoptRequest {
                token: plan.token.clone(),
                confirmed_plan_id: confirmed.map(str::to_owned),
                home: Some(expected.home),
            },
            keep_rule: expected.keep_rule,
        })
        .await?;
    if confirmed.is_none() {
        // The interactive preview already showed these lines. A --confirm
        // result stands alone and keeps them.
        report.message = report
            .message
            .lines()
            .filter(|line| {
                !plan
                    .stays
                    .iter()
                    .any(|stay| stay.is_key_refusal() && stay.reason == *line)
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    Ok((ShareResult::Applied(Box::new(report)), plan))
}

fn has_share(plan: &SharingPlan) -> bool {
    !plan.tools.is_empty() || !plan.rules.is_empty()
}

fn share_confirmation(
    plan: &SharingPlan,
    input: &mut dyn io::BufRead,
    output: &mut dyn io::Write,
) -> Result<bool> {
    let question = if plan.tools.is_empty() && !plan.rules.is_empty() {
        "Apply these rule choices?"
    } else {
        "Copy these items to the tools above?"
    };
    person_says_yes(input, output, question)
}

/// Wrap at spaces without cutting words. Refuse an unshowable preview rather
/// than asking someone to approve a shortened or misleading item name.
pub(super) fn wrap_setup_text(text: &str) -> Result<String> {
    let mut out = String::new();
    for line in text.lines() {
        let indent: String = line.chars().take_while(|ch| *ch == ' ').collect();
        let mut current = indent.clone();
        for word in line.split_whitespace() {
            let width = console::measure_text_width(word);
            ensure!(
                width + indent.len() < 80,
                "A name is too long to show here. Run `wenlan rules share --details`."
            );
            let spacer = usize::from(current.len() > indent.len());
            if console::measure_text_width(&current) + spacer + width >= 80 {
                out.push_str(&current);
                out.push('\n');
                current.clone_from(&indent);
            }
            if current.len() > indent.len() {
                current.push(' ');
            }
            current.push_str(word);
        }
        out.push_str(&current);
        out.push('\n');
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum StayReason {
    Credentials,
    Placeholders,
    Directives,
    Format,
    Conflict,
    Other,
}

impl StayReason {
    fn from_reason(reason: &str) -> Self {
        let reason = reason.to_ascii_lowercase();
        if reason.contains("credential") || reason.contains("may contain a key") {
            Self::Credentials
        } else if reason.contains("'$'") || reason.contains("$ placeholder") {
            Self::Placeholders
        } else if reason.contains("'!'") {
            Self::Directives
        } else if reason.contains("format")
            || reason.contains("frontmatter")
            || reason.contains("cannot read")
            || reason.contains("cannot represent")
            || reason.contains("could not be converted")
            || reason.contains("do not interpret")
        {
            Self::Format
        } else if reason.contains("same name")
            || reason.contains("different file")
            || reason.contains("conflict")
            || (reason.contains("different") && reason.contains("name"))
            || reason.contains("own version")
        {
            Self::Conflict
        } else {
            Self::Other
        }
    }

    fn summary(self, count: usize) -> String {
        let plural = count != 1;
        let words = match self {
            Self::Credentials => "may hold credentials",
            Self::Placeholders if plural => "use $ placeholders",
            Self::Placeholders => "uses $ placeholders",
            Self::Directives if plural => "use ! directives",
            Self::Directives => "uses ! directives",
            Self::Format if plural => "use a format other tools can't read",
            Self::Format => "uses a format other tools can't read",
            Self::Conflict if plural => "have a conflicting item in another tool",
            Self::Conflict => "has a conflicting item in another tool",
            Self::Other => "can't be copied for other reasons",
        };
        format!("{count} {words}")
    }
}

fn sharing_for_a_person(plan: &SharingPlan, details: bool, setup: bool) -> String {
    let mut out = String::new();
    if !has_share(plan) {
        // Setup has said what it did; "Nothing to share" there is noise.
        if !setup {
            out.push_str("Nothing to share.\n");
        }
    } else {
        out.push_str("Share with your other tools\n");
    }
    for tool in &plan.tools {
        let groups = [
            ("skill", &tool.skills),
            ("command", &tool.commands),
            ("subagent", &tool.subagents),
            ("MCP server", &tool.mcp_servers),
            ("hook", &tool.hooks),
        ];
        let counts = (tool.rules > 0)
            .then(|| plural(tool.rules, "rule"))
            .into_iter()
            .chain(
                groups
                    .iter()
                    .filter(|(_, names)| !names.is_empty())
                    .map(|(word, names)| plural(names.len(), word)),
            )
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(&mut out, "\n{}: {counts}", one_line(&tool.tool)).unwrap();
        if details {
            for (word, names) in groups {
                for name in names {
                    writeln!(&mut out, "  + {word} {}", one_line(name)).unwrap();
                }
            }
        }
    }
    append_rule_preview(&mut out, plan, details, if setup { 79 } else { 100 });
    if plan.already_there > 0 {
        writeln!(
            &mut out,
            "\n{} already in every tool that supports {}.",
            plural(plan.already_there, "item"),
            if plan.already_there == 1 {
                "it"
            } else {
                "them"
            }
        )
        .unwrap();
    }
    if plan.tools.iter().any(|tool| !tool.hooks.is_empty()) {
        out.push_str("\nHooks run commands on your computer. Only you can copy them, here in your own terminal.\n");
    }
    let (keys, stays): (Vec<_>, Vec<_>) = plan.stays.iter().partition(|stay| stay.is_key_refusal());
    for stay in keys {
        writeln!(&mut out, "{}", one_line(&stay.reason)).unwrap();
    }
    if !stays.is_empty() {
        out.push('\n');
        if details {
            let mut seen = BTreeSet::new();
            for stay in &stays {
                if !stay.item.starts_with("subagent ") {
                    writeln!(
                        &mut out,
                        "Stays in {}: {}: {}",
                        one_line(&stay.tool),
                        one_line(&stay.item),
                        one_line(&stay.reason)
                    )
                    .unwrap();
                    continue;
                }
                if !seen.insert((&stay.tool, &stay.item)) {
                    continue;
                }
                let mut reasons = BTreeSet::new();
                let mut tools = BTreeSet::new();
                for same in plan
                    .stays
                    .iter()
                    .filter(|other| other.tool == stay.tool && other.item == stay.item)
                {
                    let (reason, destinations) = same
                        .reason
                        .rsplit_once(" Not copied to ")
                        .unwrap_or((&same.reason, ""));
                    reasons.insert(one_line(reason.trim_end_matches('.')).replace(". ", "; "));
                    tools.extend(
                        destinations
                            .trim_end_matches('.')
                            .split(", ")
                            .filter(|tool| !tool.is_empty())
                            .map(one_line),
                    );
                }
                let mut reason = reasons.into_iter().collect::<Vec<_>>().join("; ");
                if !tools.is_empty() {
                    write!(
                        &mut reason,
                        "; not copied to {}",
                        tools.into_iter().collect::<Vec<_>>().join(", ")
                    )
                    .unwrap();
                }
                writeln!(
                    &mut out,
                    "Stays in {}: {}: {reason}.",
                    one_line(&stay.tool),
                    one_line(&stay.item)
                )
                .unwrap();
            }
        } else {
            let mut items = BTreeMap::new();
            for stay in &stays {
                let reason = StayReason::from_reason(&stay.reason);
                items
                    .entry((&stay.tool, &stay.item))
                    .and_modify(|old: &mut StayReason| *old = (*old).min(reason))
                    .or_insert(reason);
            }
            let mut counts = BTreeMap::new();
            for reason in items.values() {
                *counts.entry(*reason).or_insert(0) += 1;
            }
            let count = items.len();
            writeln!(
                &mut out,
                "{} {} in {} own tool: {}.",
                plural(count, "item"),
                if count == 1 { "stays" } else { "stay" },
                if count == 1 { "its" } else { "their" },
                counts
                    .into_iter()
                    .map(|(reason, count)| reason.summary(count))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
            .unwrap();
        }
    }
    if !details && (has_share(plan) || !stays.is_empty() || !plan.rule_stays.is_empty()) {
        out.push_str("\nAdd --details to see every item.\n");
    }
    if has_share(plan) && !plan.plan_id.is_empty() {
        writeln!(
            &mut out,
            "\nPlan id: {}\nFrom an AI tool: wenlan rules share --confirm {}{}",
            plan.plan_id,
            plan.plan_id,
            kept_rule_args(plan)
        )
        .unwrap();
    }
    out
}

fn append_rule_preview(out: &mut String, plan: &SharingPlan, details: bool, width: usize) {
    let kept = plan.rules.iter().filter(|rule| rule.kept).count();
    if kept > 0 {
        writeln!(
            out,
            "\nKeep {} in {} own {}.",
            plural(kept, "rule line"),
            if kept == 1 { "its" } else { "their" },
            if kept == 1 { "tool" } else { "tools" }
        )
        .unwrap();
    }
    if plan.tools.iter().all(|tool| tool.rules == 0) {
        let moving = plan.rules.len() - kept;
        if moving > 0 {
            writeln!(
                out,
                "\nMove {} into the shared rules.",
                plural(moving, "rule line")
            )
            .unwrap();
        }
    }
    for note in &plan.rule_notes {
        writeln!(out, "\n{}", one_line(note)).unwrap();
    }
    if details {
        if !plan.rules.is_empty() {
            out.push_str("\nNumbered rule lines\n");
            for rule in &plan.rules {
                writeln!(
                    out,
                    "  {}. {} [{}{}]",
                    rule.number,
                    one_line(&rule.line),
                    rule.tools
                        .iter()
                        .map(|tool| one_line(tool))
                        .collect::<Vec<_>>()
                        .join(", "),
                    if rule.kept { ", keep here" } else { "" }
                )
                .unwrap();
            }
            out.push_str("Use --keep-rule N[,N] to keep rule lines where they are.\n");
        }
        for stay in &plan.rule_stays {
            let description = stay
                .line
                .as_deref()
                .map_or_else(|| "a line that may hold a credential".into(), one_line);
            if stay.line.is_some() {
                writeln!(
                    out,
                    "Stays in {}: {description} ({})",
                    one_line(&stay.tool),
                    one_line(&stay.reason)
                )
                .unwrap();
            } else {
                let location = stay
                    .line_number
                    .map(|number| format!(" (line {number})"))
                    .unwrap_or_default();
                writeln!(
                    out,
                    "Stays in {}{location}: {description}.",
                    one_line(&stay.tool)
                )
                .unwrap();
            }
        }
    } else {
        if kept < plan.rules.len() {
            out.push_str("\nRule lines to share\n");
            for rule in plan.rules.iter().filter(|rule| !rule.kept) {
                let line = format!("  {}. {}", rule.number, one_line(&rule.line));
                writeln!(out, "{}", console::truncate_str(&line, width, "…")).unwrap();
            }
        }
        if !plan.rule_stays.is_empty() {
            let credentials = plan
                .rule_stays
                .iter()
                .filter(|stay| stay.line.is_none())
                .count();
            let local = plan.rule_stays.len() - credentials;
            let mut reasons = Vec::new();
            if local > 0 {
                reasons.push(format!("{local} tool-only"));
            }
            if credentials > 0 {
                reasons.push(format!("{credentials} with possible credentials"));
            }
            let place = if plan.rule_stays.len() == 1 {
                "stays in its own tool"
            } else {
                "stay in their own tools"
            };
            writeln!(
                out,
                "{} {place} ({}).",
                plural(plan.rule_stays.len(), "rule line"),
                reasons.join(", "),
            )
            .unwrap();
        }
    }
}

fn kept_rule_args(plan: &SharingPlan) -> String {
    let numbers = plan
        .rules
        .iter()
        .filter(|rule| rule.kept)
        .map(|rule| rule.number.to_string())
        .collect::<Vec<_>>();
    if numbers.is_empty() {
        String::new()
    } else {
        format!(" --keep-rule {}", numbers.join(","))
    }
}

pub(super) fn plural(count: usize, word: &str) -> String {
    format!("{count} {word}{}", if count == 1 { "" } else { "s" })
}

/// The one line setup prints when bringing the tool setup in failed.
fn setup_adopt_error_text(error: &anyhow::Error, base_url: &str) -> String {
    if format!("{error:#}").contains(wenlan_core::rulesync_renderer::FETCH_FAILED) {
        return "Your rules and skills are not shared between your AI tools yet: a helper \
                could not be downloaded. Check the network, then run `wenlan setup` again.\n"
            .to_string();
    }
    let detail = one_line(&printable(&crate::client::recovery::display_error_at(
        error, base_url,
    )));
    format!(
        "Your tool setup could not be fully set up: {}.\nSee `wenlan rules adopt --dry-run`.\n",
        detail.trim_end_matches('.')
    )
}

/// The one line setup prints when sharing failed.
fn setup_share_error_text(error: &anyhow::Error, base_url: &str) -> String {
    let detail = one_line(&printable(&crate::client::recovery::display_error_at(
        error, base_url,
    )));
    format!(
        "\nCould not share: {}.\nRun `wenlan rules share` to try again.\n",
        detail.trim_end_matches('.')
    )
}

/// What bringing the tool setup in did during `wenlan setup`.
#[derive(Default)]
pub(super) struct SetupAdoption {
    /// Tool sync has a setup to work with: brought in now or before.
    pub(super) adopted: bool,
    /// Something was brought in now, so there is something to undo.
    pub(super) changed: bool,
    /// What was brought in now, as the JSON report counts it.
    pub(super) rules: usize,
    pub(super) skills: usize,
    /// Items left as they were.
    pub(super) left_alone: usize,
}

/// Running setup is the person's consent: turn tool sync on, bring the setup
/// in and sync once, with no question and no terminal needed. A plan that
/// cannot be adopted safely is left alone with one line saying so; setup
/// itself still succeeds.
pub(super) async fn adopt_during_setup(format: ResolvedFormat) -> SetupAdoption {
    match try_adopt_during_setup(format).await {
        Ok(adoption) => adoption,
        Err(error) => {
            print_setup_adopt_error(&error);
            SetupAdoption::default()
        }
    }
}

fn print_setup_adopt_error(error: &anyhow::Error) {
    let message = setup_adopt_error_text(error, &crate::client::origin_host_from_env());
    print!(
        "{}",
        wrap_setup_text(&message).unwrap_or_else(|_| {
            "Your tool setup could not be fully set up.\nSee `wenlan rules adopt --dry-run`.\n"
                .to_string()
        })
    );
}

/// What sharing did during `wenlan setup`.
#[derive(Default)]
pub(super) struct SetupShare {
    /// What each tool got.
    pub(super) tools: Vec<wenlan_types::rulesync::SharingTool>,
    pub(super) changed: bool,
    /// What the person should still know, in full lines.
    pub(super) notes: String,
}

pub(super) async fn share_during_setup(details: bool, keep_rule: &[usize]) -> SetupShare {
    let client = WenlanClient::for_local_rules_with_identity(None, None);
    let result = match &client {
        Ok(client) => share_with_person(client, details, keep_rule, None, true).await,
        Err(error) => Err(anyhow::anyhow!("{error:#}")),
    };
    let (result, plan) = match result {
        Ok(result) => result,
        Err(error) => {
            return SetupShare {
                notes: setup_share_error_text(&error, &crate::client::origin_host_from_env()),
                ..SetupShare::default()
            };
        }
    };
    let mut share = SetupShare::default();
    // One line for each server that keeps its key (UX-SKILL-27).
    for stay in plan.stays.iter().filter(|stay| stay.is_key_refusal()) {
        writeln!(&mut share.notes, "{}", one_line(&stay.reason)).unwrap();
    }
    for note in &plan.rule_notes {
        writeln!(&mut share.notes, "{}", one_line(note)).unwrap();
    }
    match result {
        ShareResult::Nothing => {}
        ShareResult::Cancelled => share
            .notes
            .push_str("`wenlan rules share` copies the rest to your other tools.\n"),
        ShareResult::Applied(report) => {
            share.changed = true;
            share.tools = plan.tools;
            if !report.blocked.is_empty() {
                writeln!(
                    &mut share.notes,
                    "{} could not be copied.",
                    plural(report.blocked.len(), "item")
                )
                .unwrap();
            }
            // The count is what `wenlan rules review` lists, which also holds
            // skills, settings and page rules, not only the edits in this report.
            // If the list cannot be read, no number is better than another one.
            let waiting = match &client {
                Ok(client) => client
                    .rules_setup_review()
                    .await
                    .ok()
                    .map(|list| distinct_review_items(&list.items).len()),
                Err(_) => None,
            };
            if let Some(count) = waiting.filter(|count| *count > 0) {
                writeln!(
                    &mut share.notes,
                    "{} {} review. Run `wenlan rules review`.",
                    plural(count, "item"),
                    if count == 1 { "needs" } else { "need" }
                )
                .unwrap();
            }
        }
    }
    share
}

async fn try_adopt_during_setup(format: ResolvedFormat) -> Result<SetupAdoption> {
    rulesync_personal::set_enabled(true)?;
    // An AI tool running setup says who it is; the daemon then adopts only
    // the plan it just previewed (the same check as `rules adopt --confirm`).
    let session = wenlan_types::session_context::resolve_session_from_env(None);
    let client = WenlanClient::for_local_rules_with_identity(None, session.session.as_ref())?;
    if client.rules_setup_status().await?.adopted {
        return Ok(SetupAdoption {
            adopted: true,
            ..SetupAdoption::default()
        });
    }
    let home = rulesync_personal::system_home()?.canonicalize()?;
    let plan = client
        .preview_adoption_as_person(&AdoptPreviewRequest { home: home.clone() })
        .await?;
    if plan.files.is_empty()
        && plan.settings.is_none()
        && plan.skills.is_empty()
        && plan.tools.is_empty()
    {
        return Ok(SetupAdoption::default());
    }
    ensure!(
        !plan.note_codes.iter().any(|note| matches!(
            note.code,
            RulesSetupCode::OfflineInventory | RulesSetupCode::SkillPreviewFailed
        )),
        "Wenlan could not preview it completely"
    );
    let report = client
        .adopt_rules_as_person(&AdoptRequest {
            token: plan.token.clone(),
            confirmed_plan_id: Some(plan.plan_id.clone()).filter(|id| !id.is_empty()),
            home: Some(home),
        })
        .await?;
    // A committed Bring in whose follow-up sync failed is a success with a
    // note: the background check updates the tool files later.
    let pending = report.adopted_sync_pending().map(str::to_owned);
    let review = report.blocked.len() - usize::from(pending.is_some());
    let problem = if review > 0 {
        Some(anyhow::anyhow!(
            "{} need your review",
            plural(review, "item")
        ))
    } else if pending.is_some() {
        None
    } else {
        match client.sync_rules_as_person().await {
            Ok(synced) if synced.blocked.is_empty() => None,
            Ok(synced) => Some(anyhow::anyhow!(
                "{} could not be synced",
                plural(synced.blocked.len(), "item")
            )),
            Err(error) => Some(error),
        }
    };
    if let Some(problem) = problem {
        // The setup is in Wenlan by now, so its undo is still named.
        print_setup_adopt_error(&problem);
        return Ok(SetupAdoption {
            changed: true,
            ..SetupAdoption::default()
        });
    }
    // Name only the tools that ended up managed, not everything the plan listed.
    let managed = client.rules_setup_status().await.ok().map(|status| {
        status
            .tools
            .into_iter()
            .filter(|tool| tool.state != RulesToolState::NotManaged)
            .map(|tool| tool.tool.name)
            .collect::<std::collections::BTreeSet<_>>()
    });
    let count = |wanted: fn(&AdoptionSkillOutcome) -> bool| {
        plan.skills
            .iter()
            .filter(|skill| wanted(&skill.outcome))
            .count()
    };
    let following =
        count(|outcome| matches!(outcome, AdoptionSkillOutcome::TrackedUpstream { .. }));
    let copied = count(|outcome| matches!(outcome, AdoptionSkillOutcome::PlainCopy));
    let sync = SetupSync {
        tools: plan
            .tools
            .iter()
            .filter(|tool| {
                managed
                    .as_ref()
                    .is_none_or(|managed| managed.contains(&tool.name))
            })
            .map(|tool| tool.name.clone())
            .collect(),
        rules: plan.rule_lines,
        skills: following + copied,
        following,
        copied,
        left_alone: count(|outcome| matches!(outcome, AdoptionSkillOutcome::Skipped { .. })),
    };
    if matches!(format, ResolvedFormat::Json) {
        println!("{}", terminal_json(&sync)?);
    }
    if let Some(note) = pending {
        eprint!("{}", adopt_note_text(&note));
    }
    Ok(SetupAdoption {
        adopted: true,
        changed: !sync.changed_nothing(),
        rules: sync.rules.unwrap_or(0),
        skills: sync.skills,
        left_alone: sync.left_alone,
    })
}

fn bring_in_undo_line(id: Option<&str>) -> Option<String> {
    id.map(|id| format!("To undo Bring in: wenlan rules undo-bring-in {id}"))
}

#[cfg(test)]
mod bring_in_undo_tests {
    use super::{bring_in_undo_line, RulesSetupCmd};
    use clap::Parser;

    #[derive(Parser)]
    struct Input {
        #[command(subcommand)]
        command: RulesSetupCmd,
    }

    #[test]
    fn ux_skill_56_bring_in_prints_and_accepts_its_one_step_undo() {
        assert_eq!(
            bring_in_undo_line(Some("v-123")),
            Some("To undo Bring in: wenlan rules undo-bring-in v-123".into())
        );
        assert_eq!(bring_in_undo_line(None), None);
        assert!(matches!(
            Input::try_parse_from(["rules", "undo-bring-in", "v-123"])
                .unwrap()
                .command,
            RulesSetupCmd::UndoBringIn { id } if id == "v-123"
        ));
    }
}

pub(super) fn confirm(question: &str) -> Result<bool> {
    let answered = person_says_yes(&mut io::stdin().lock(), &mut io::stdout(), question)?;
    if !answered {
        println!("Cancelled.");
    }
    Ok(answered)
}

fn show<T: Serialize>(
    format: ResolvedFormat,
    quiet: bool,
    value: &T,
    for_a_person: impl FnOnce(&T) -> String,
) -> Result<()> {
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => println!("{}", terminal_json(value)?),
        ResolvedFormat::Table => print!("{}", for_a_person(value)),
    }
    Ok(())
}

pub(super) fn terminal_json(value: &impl Serialize) -> Result<String> {
    let json = serde_json::to_string_pretty(value)?;
    if printable(&json) == json {
        return Ok(json);
    }
    // Escape Unicode when the serialized JSON contains terminal controls, so
    // parsing the CLI output still recovers the exact file names and diffs.
    let mut safe = String::with_capacity(json.len());
    for c in json.chars() {
        if c.is_ascii() && c != '\u{007f}' {
            safe.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                write!(&mut safe, "\\u{unit:04X}")?;
            }
        }
    }
    Ok(safe)
}

const NOTHING_TO_ADOPT: &str = "Nothing to bring in: none of your AI tools has rules or skills on this computer yet. Save a rule with `wenlan rules add`.";

fn adopt_question(plan: &AdoptionPlan) -> &'static str {
    if plan.settings.is_some() {
        "Back up this setup, let Wenlan manage it and apply the shown settings?"
    } else if plan.files.is_empty() {
        "Let Wenlan manage the rules for these tools?"
    } else {
        "Back up these files and links and let Wenlan manage them?"
    }
}

/// Whether adopting would change anything; a plan with nothing in it has no
/// id worth showing.
/// What to say when the plan brings in nothing. A setup that is already
/// adopted gets the server's own "nothing new" note in the plan, so the
/// first-run hint would contradict it.
fn nothing_to_adopt(plan: &AdoptionPlan) -> Option<&'static str> {
    let adopted = plan
        .notes
        .iter()
        .any(|note| note == wenlan_types::rulesync::NOTHING_NEW_TO_ADOPT_NOTE);
    (!adopted).then_some(NOTHING_TO_ADOPT)
}

fn has_anything_to_adopt(plan: &AdoptionPlan) -> bool {
    !plan.files.is_empty()
        || plan.settings.is_some()
        || !plan.skills.is_empty()
        || !plan.tools.is_empty()
        || !plan.new_files.is_empty()
}

fn plan_for_a_person(plan: &AdoptionPlan) -> String {
    let mut out = String::from("Bring in\n");
    for path in &plan.rule_sources {
        writeln!(
            &mut out,
            "\nWenlan imports {} once and leaves the file in place.",
            one_line(path)
        )
        .unwrap();
    }
    for note in &plan.notes {
        writeln!(&mut out, "\n{}", one_line(note)).unwrap();
    }
    if !plan.read_when_needed.is_empty() {
        out.push_str("\nBrought in as rules read when needed\n");
        for item in &plan.read_when_needed {
            writeln!(
                &mut out,
                "  {} · {}",
                one_line(&item.name),
                one_line(&item.when)
            )
            .unwrap();
        }
    }
    if !plan.skills.is_empty() {
        out.push_str("\nSkill folders\n");
        for skill in &plan.skills {
            let mut status = match &skill.outcome {
                AdoptionSkillOutcome::TrackedUpstream { upstream } => {
                    format!("tracked upstream from {}", upstream_label(upstream))
                }
                AdoptionSkillOutcome::PlainCopy => "plain copy in the personal master".into(),
                AdoptionSkillOutcome::Skipped { reason } => {
                    format!(
                        "skipped ({}) — stays where it is, not managed",
                        one_line(reason)
                    )
                }
            };
            if let Some(reason) = &skill.byte_copy_reason {
                write!(
                    &mut status,
                    ". Deliver byte-for-byte from the master ({})",
                    one_line(reason)
                )
                .unwrap();
            }
            writeln!(&mut out, "  {} — {status}", file_label(&skill.path)).unwrap();
        }
    }
    out.push_str(&render_plan(
        "File changes",
        "No existing files to adopt.",
        &plan.files,
    ));
    if !plan.new_files.is_empty() {
        let tools = plan
            .new_files
            .iter()
            .map(|new| one_line(&new.tool))
            .collect::<Vec<_>>()
            .join(", ");
        let files: usize = plan.new_files.iter().map(|new| new.files).sum();
        writeln!(&mut out, "\nWill also write to: {tools} ({files} files).").unwrap();
    }
    if let Some(settings) = &plan.settings {
        out.push('\n');
        out.push_str(&settings_plan_for_a_person(settings));
    }
    append_kept_in_place_summary(&mut out, &plan.kept_in_place);
    if !plan.plan_id.is_empty() && has_anything_to_adopt(plan) {
        writeln!(
            &mut out,
            "Plan id: {} — to go ahead from an AI tool: wenlan rules adopt --confirm {}",
            plan.plan_id, plan.plan_id
        )
        .unwrap();
    }
    out
}

fn upstream_label(upstream: &SkillUpstream) -> String {
    let (source, directory) = match upstream {
        SkillUpstream::GitHub {
            repository,
            directory,
            ..
        } => (format!("GitHub {repository}"), directory),
        SkillUpstream::Npm {
            package,
            version,
            directory,
        } => (format!("npm {package}@{version}"), directory),
    };
    if directory.is_empty() {
        one_line(&source)
    } else {
        one_line(&format!("{source} ({directory})"))
    }
}

/// The updates Wenlan took by itself: nothing to answer, each can be undone.
fn updated_for_a_person(review: &RulesReviewList) -> String {
    let mut out = String::new();
    if review.updated.is_empty() {
        return out;
    }
    out.push_str("\nUpdated by itself\n");
    for line in &review.updated {
        let tools = match line.tools.len() {
            1 => "1 tool".to_owned(),
            count => format!("{count} tools"),
        };
        let from = line
            .from
            .as_deref()
            .map(|from| format!(" from {}", one_line(from)))
            .unwrap_or_default();
        writeln!(
            out,
            "  {}{from} to {} in {tools}.  Undo: {TO_REVIEW_COMMAND} {}",
            one_line(&line.name),
            one_line(&line.to),
            one_line(&line.id)
        )
        .unwrap();
    }
    out
}

/// The edits made in one tool that Wenlan sent to the others: nothing to
/// answer, each can be undone.
fn sent_for_a_person(review: &RulesReviewList) -> String {
    let mut out = String::new();
    if review.sent.is_empty() {
        return out;
    }
    out.push_str("\nSent to your other tools\n");
    for line in &review.sent {
        if line.answer.as_deref() == Some("dismissed") {
            writeln!(
                out,
                "  {} left out.  Undo: {TO_REVIEW_COMMAND} {}",
                one_line(&line.name),
                one_line(&line.id)
            )
            .unwrap();
            continue;
        }
        if matches!(line.answer.as_deref(), Some("accepted" | "added")) {
            let verb = if line.answer.as_deref() == Some("added") {
                "added to"
            } else {
                "updated in"
            };
            writeln!(
                out,
                "  {} {} {}.  Undo: {TO_REVIEW_COMMAND} {}",
                one_line(&line.name),
                verb,
                tool_names(&line.tools),
                one_line(&line.id)
            )
            .unwrap();
            continue;
        }
        if line.from_ai_tool {
            writeln!(
                out,
                "  {}, {} {}, now in {}.  Undo: {TO_REVIEW_COMMAND} {}",
                one_line(&line.name),
                if line.added { "added" } else { "changed" },
                if line.from_library {
                    "on your other computer"
                } else {
                    "by an AI tool"
                },
                tool_names(&line.tools),
                one_line(&line.id)
            )
            .unwrap();
            out.push_str(&sent_words(line));
            continue;
        }
        let (made, reached) = if line.earlier {
            ("an earlier change from", "still in")
        } else {
            ("changed in", "now also in")
        };
        writeln!(
            out,
            "  {}, {made} {}, {reached} {}.  Undo: {TO_REVIEW_COMMAND} {}",
            one_line(&line.name),
            one_line(&line.tool),
            tool_names(&line.tools),
            one_line(&line.id)
        )
        .unwrap();
        out.push_str(&sent_words(line));
    }
    out
}

/// The old and the new words of a sent skill edit (UX-ASK-5), and the tools
/// that keep their own version of it.
fn sent_words(line: &wenlan_types::rulesync::ToolChangeSentLine) -> String {
    use wenlan_types::rulesync::LeftOutReason;
    let mut out = String::new();
    if let Some(changes) = &line.changes {
        // Every old wording is named here: the terminal has no See what changed.
        let whole = !line.all_changes.is_empty();
        let shown = if whole {
            &line.all_changes
        } else {
            &changes.shown
        };
        for change in shown {
            for (sign, words) in [("-", &change.old), ("+", &change.new)] {
                if let Some(words) = words {
                    writeln!(out, "    {sign} {}", one_line(words)).unwrap();
                }
            }
        }
        if let Some(counts) = changes.counts.as_ref().filter(|_| !whole) {
            writeln!(out, "    {}", one_line(counts)).unwrap();
        } else {
            match changes.count.saturating_sub(shown.len()) {
                0 => {}
                1 => out.push_str("    and 1 more change\n"),
                more => writeln!(out, "    and {more} more changes").unwrap(),
            }
        }
    }
    if !line.other_files.is_empty() {
        writeln!(
            out,
            "    Also changed: {}",
            one_line(&line.other_files.join(", "))
        )
        .unwrap();
    }
    let own: Vec<String> = line
        .left_out
        .iter()
        .flatten()
        .filter(|left| left.why == LeftOutReason::OwnVersion)
        .map(|left| left.tool.clone())
        .collect();
    if !own.is_empty() {
        let keeps = if own.len() == 1 {
            "keeps its own version"
        } else {
            "keep their own versions"
        };
        writeln!(out, "    {} {keeps}.", tool_names(&own)).unwrap();
    }
    for left in line
        .left_out
        .iter()
        .flatten()
        .filter(|left| left.why == LeftOutReason::FolderGone)
    {
        writeln!(
            out,
            "    {} was left out, its folder is gone.",
            one_line(&left.tool)
        )
        .unwrap();
    }
    out
}

fn set_aside_for_a_person(review: &RulesReviewList) -> String {
    let mut out = String::new();
    for line in &review.set_aside {
        if out.is_empty() {
            out.push('\n');
        }
        if line.count == 1 {
            writeln!(
                out,
                "  Wenlan set aside an outdated suggestion for {}.",
                one_line(&line.name)
            )
            .unwrap();
        } else {
            writeln!(
                out,
                "  Wenlan set aside {} outdated suggestions for {}.",
                line.count,
                one_line(&line.name)
            )
            .unwrap();
        }
    }
    out
}

/// The Spaces card's line, in the web app's words: who has how many new rules,
/// and where they apply. Up to three Spaces are named, then "and N more".
fn spaces_card_line(spaces: &[wenlan_types::skills::SpaceRulesSuggestion]) -> String {
    let names: Vec<String> = spaces
        .iter()
        .map(|space| one_line(&space.space_name))
        .collect();
    let named = match names.as_slice() {
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b} and {c}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
        [] => String::new(),
    };
    let rules: usize = spaces.iter().map(|space| space.lines.len()).sum();
    let every = spaces
        .iter()
        .any(|space| space.lines.iter().any(|line| line.general));
    format!(
        "{named} {} {}. {}",
        if names.len() == 1 { "has" } else { "have" },
        plural(rules, "new rule"),
        if every {
            "Rules apply only in their own Space unless tagged Every Space."
        } else {
            "Rules apply only in their own Space."
        }
    )
}

/// The Spaces whose new rules wait, as one review item with the answers; they
/// count as one item, like the Spaces row in the web app.
fn with_spaces_item(
    list: String,
    review: &RulesReviewList,
    spaces: &[wenlan_types::skills::SpaceRulesSuggestion],
) -> String {
    if spaces.is_empty() {
        return list;
    }
    let item = format!(
        "\n{SPACES_ID}  New rules from your pages\n  {}\n  `{TO_REVIEW_COMMAND} {SPACES_ID} accept-all` | `{TO_REVIEW_COMMAND} {SPACES_ID} no`\n",
        spaces_card_line(spaces)
    );
    if review.items.is_empty() {
        let rest = list.strip_prefix("Nothing to review.\n").unwrap_or(&list);
        format!("To review\n{item}{rest}")
    } else {
        // Before the sections that follow the items ("Updated by itself"...).
        let at = list
            .find("\nUpdated by itself")
            .or_else(|| list.find("\nSent to your other tools"))
            .or_else(|| list.find("\nDone by Wenlan"))
            .unwrap_or(list.len());
        format!("{}{item}{}", &list[..at], &list[at..])
    }
}

/// A waiting rule change says what it changes in `diff`. The whole rules
/// before and after it, once per change, only bury the IDs in the list.
fn drop_whole_rule_texts(review: &mut serde_json::Value) {
    let items = review
        .get_mut("items")
        .and_then(serde_json::Value::as_array_mut);
    for item in items.into_iter().flatten() {
        let changes = item
            .pointer_mut("/plan/changes")
            .and_then(serde_json::Value::as_array_mut);
        for change in changes.into_iter().flatten() {
            if let Some(change) = change.as_object_mut() {
                change.remove("before");
                change.remove("after");
            }
        }
    }
}

/// What to say of an ID that is no longer waiting because its change was
/// applied. `None` when it never was, or is the start of more than one.
fn already_applied(
    history: &[wenlan_types::personal_rules::PersonalRuleVersionSummary],
    id: &str,
) -> Option<String> {
    let mut found = history.iter().filter(|version| {
        let plan = version.plan_id.as_deref();
        !id.is_empty() && plan.is_some_and(|plan| plan.starts_with(id))
    });
    let (version, None) = (found.next()?, found.next()) else {
        return None;
    };
    let on = version
        .time
        .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
        .map_or_else(String::new, |at| {
            let at = at.with_timezone(&chrono::Local);
            format!(" on {}", at.format("%b %-d at %H:%M"))
        });
    Some(format!("Already applied{on}. Nothing is left to answer.\n"))
}

/// The review list as JSON, with the Spaces whose new rules wait as one more
/// item (id `spaces`), as the terminal list and the web app show them.
fn review_json_with_spaces(
    review: &RulesReviewList,
    spaces: &[wenlan_types::skills::SpaceRulesSuggestion],
) -> Result<serde_json::Value> {
    let mut value = serde_json::to_value(review)?;
    drop_whole_rule_texts(&mut value);
    if !spaces.is_empty() {
        if let Some(items) = value
            .get_mut("items")
            .and_then(|items| items.as_array_mut())
        {
            items.push(serde_json::json!({
                "id": SPACES_ID,
                "answers": ["accept_all", "accept", "no"],
                "kind": "spaces",
                "spaces": spaces,
            }));
        }
    }
    Ok(value)
}

/// The skills the person removed lately: nothing to answer, each can be
/// undone.
fn removed_skills_for_a_person(review: &RulesReviewList) -> String {
    let mut out = String::new();
    if review.removed.is_empty() {
        return out;
    }
    out.push_str("\nRemoved by you\n");
    for line in &review.removed {
        if line.recovery_pending {
            writeln!(
                out,
                "  {} removal needs recovery; your files are preserved.  Retry Undo: {TO_REVIEW_COMMAND} {}",
                one_line(&line.name),
                one_line(&line.id)
            )
            .unwrap();
        } else if line.by_hand {
            writeln!(
                out,
                "  {} deleted in {}, so Wenlan leaves it out there.  Put it back: {TO_REVIEW_COMMAND} {}",
                one_line(&line.name),
                removed_from(&line.tools),
                one_line(&line.id)
            )
            .unwrap();
        } else {
            writeln!(
                out,
                "  {} removed from {}.  Undo: {TO_REVIEW_COMMAND} {}",
                one_line(&line.name),
                removed_from(&line.tools),
                one_line(&line.id)
            )
            .unwrap();
        }
        for folder in &line.folders {
            writeln!(out, "    {}", one_line(folder)).unwrap();
        }
    }
    out
}

/// The rule lines a tool added that Wenlan shared by itself: nothing to
/// answer, each can be undone.
fn shared_for_a_person(review: &RulesReviewList) -> String {
    let mut out = String::new();
    if review.shared_lines.is_empty() {
        return out;
    }
    out.push_str("\nShared with all your tools\n");
    for line in &review.shared_lines {
        let lines = line
            .lines
            .iter()
            .map(|line| {
                let text = line.trim().trim_start_matches(['-', '*', '+']).trim();
                format!("\u{201c}{}\u{201d}", one_line(text))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let reached = if line.tools.is_empty() {
            String::new()
        } else {
            format!(", now also in {}", tool_names(&line.tools))
        };
        let waiting = if line.waiting.is_empty() {
            String::new()
        } else {
            format!(". Waiting for review in {}", tool_names(&line.waiting))
        };
        writeln!(
            out,
            "  {lines}, added in {}{reached}{waiting}.  Undo: {TO_REVIEW_COMMAND} {}",
            one_line(&line.tool),
            one_line(&line.id)
        )
        .unwrap();
    }
    out
}

/// The tools a removal took a copy from; a skill with no tool copy left
/// only Wenlan.
fn removed_from(tools: &[String]) -> String {
    if tools.is_empty() {
        "Wenlan".into()
    } else {
        tool_names(tools)
    }
}

fn review_for_a_person(review: &RulesReviewList) -> String {
    review_list_for_a_person(review, None, crate::client::DEFAULT_HOST)
}

fn review_list_for_a_person(
    review: &RulesReviewList,
    size: Option<ReviewListSize>,
    base: &str,
) -> String {
    let mut out = review_items_with_limit(review, size, base);
    out.push_str(&updated_for_a_person(review));
    out.push_str(&sent_for_a_person(review));
    out.push_str(&set_aside_for_a_person(review));
    out.push_str(&applied_section(&review.applied));
    out.push_str(&removed_skills_for_a_person(review));
    out.push_str(&shared_for_a_person(review));
    out
}

fn applied_section(applied: &[AppliedChangeLine]) -> String {
    if applied.is_empty() {
        String::new()
    } else {
        format!("\nDone by Wenlan\n{}", applied_for_a_person(applied))
    }
}

// Keep review lists readable while the individual view remains complete.
#[derive(Clone, Copy, Debug)]
struct ReviewListSize {
    columns: usize,
    rows: usize,
}

/// The terminal size the review list is cut to, read when the command runs.
fn review_list_size(ai_identity: bool) -> Option<ReviewListSize> {
    review_list_cut_size(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        ai_identity,
        console::Term::stdout().size_checked(),
    )
}

/// Cut only for a person at a terminal (both ends, as the command that shows
/// an item whole requires) whose size is known: that command is theirs alone
/// to run.
fn review_list_cut_size(
    at_terminal: bool,
    ai_identity: bool,
    rows_and_columns: Option<(u16, u16)>,
) -> Option<ReviewListSize> {
    if !at_terminal || ai_identity {
        return None;
    }
    let (rows, columns) = rows_and_columns?;
    if rows == 0 || columns == 0 {
        return None;
    }
    Some(ReviewListSize {
        columns: usize::from(columns),
        rows: usize::from(rows),
    })
}

/// The first line cut to two rows of the terminal, counted in display
/// columns (a CJK character takes two).
fn bounded_review_line(line: &str, size: ReviewListSize) -> String {
    let max = size.columns.saturating_mul(2).max(1);
    if console::measure_text_width(line) <= max {
        return line.to_string();
    }
    console::truncate_str(line, max, "…").into_owned()
}

/// Rows a line takes once the terminal wraps it.
fn wrapped_rows(line: &str, columns: usize) -> usize {
    console::measure_text_width(line)
        .max(1)
        .div_ceil(columns.max(1))
}

/// How many of `lines` to show within `budget` rows. All of them when they
/// fit, or when hiding them would save no more than the note costs.
fn lines_within(lines: &[&str], budget: usize, columns: usize) -> usize {
    let total: usize = lines.iter().map(|line| wrapped_rows(line, columns)).sum();
    if total <= budget || lines.len() <= 1 {
        return lines.len();
    }
    let mut used = 0;
    let mut shown = 0;
    for line in lines {
        let rows = wrapped_rows(line, columns);
        if used + rows > budget {
            break;
        }
        used += rows;
        shown += 1;
    }
    // Hiding a single line that takes one row only swaps it for the note.
    if lines.len() - shown == 1 && wrapped_rows(lines[shown], columns) <= 1 {
        lines.len()
    } else {
        shown
    }
}

/// How many lines of one item's change fit one screen: the terminal's rows
/// minus the rows its heading, its answers line and the "more lines" note
/// take, never below one.
fn change_budget(
    size: ReviewListSize,
    heading: &str,
    answers: &str,
    id: &str,
    total: usize,
) -> usize {
    let rows = |line: &str| wrapped_rows(line, size.columns);
    let note = more_lines_note(total, id);
    let own = rows(&bounded_review_line(heading, size)) + rows(answers) + rows(&note);
    size.rows.saturating_sub(own).max(1)
}

fn more_lines_note(hidden: usize, id: &str) -> String {
    let lines = if hidden == 1 { "line" } else { "lines" };
    format!("  … {hidden} more {lines}. `{TO_REVIEW_COMMAND} {id}` shows all of it.")
}

/// The items the person answers: a rule suggestion that two tools made with
/// the same text is one item, as it is one row in the web app (UX-SKILL-55).
fn distinct_review_items(items: &[RulesReviewItem]) -> Vec<&RulesReviewItem> {
    let mut seen = std::collections::HashSet::new();
    items
        .iter()
        .filter(|item| plan_signature(item).is_none_or(|signature| seen.insert(signature)))
        .collect()
}

/// What a rule suggestion changes; two with the same signature say the same
/// thing. A page merge is its own question and has none.
fn plan_signature(item: &RulesReviewItem) -> Option<(Vec<(String, String)>, String)> {
    match &item.content {
        // Steps it also takes count too, so a twin never takes a step nobody saw.
        RulesReviewContent::PersonalPlan { plan } if plan.page_merge.is_none() => Some((
            plan.changes
                .iter()
                .map(|change| (format!("{:?}", change.layer), change.diff.clone()))
                .collect(),
            format!("{:?}", plan.also_does),
        )),
        _ => None,
    }
}

/// The other suggestions with the same text as the one named `id`.
fn twin_plan_ids(items: &[RulesReviewItem], id: &str) -> Vec<String> {
    let Some(signature) = items
        .iter()
        .find(|item| item.id == id)
        .and_then(plan_signature)
    else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|item| item.id != id && plan_signature(item).as_ref() == Some(&signature))
        .filter_map(|item| match &item.content {
            RulesReviewContent::PersonalPlan { plan } => Some(plan.id.clone()),
            _ => None,
        })
        .collect()
}

fn review_items_with_limit(
    review: &RulesReviewList,
    limited: Option<ReviewListSize>,
    base: &str,
) -> String {
    let items = distinct_review_items(&review.items);
    if items.is_empty() {
        return "Nothing to review.\n".into();
    }
    let mut out = String::from("To review\n");
    for item in items {
        let answers = item
            .answers
            .iter()
            .map(|&answer| answer_label(item, answer))
            .collect::<Vec<_>>()
            .join(" | ");
        match &item.content {
            RulesReviewContent::ToolEdit { card } => {
                let id = one_line(&item.id);
                let line = format!("{}  {}", id, one_line(&card.reason));
                writeln!(
                    out,
                    "\n{}",
                    if let Some(size) = limited {
                        bounded_review_line(&line, size)
                    } else {
                        line.clone()
                    }
                )
                .unwrap();
                if let Some(size) = limited {
                    let diff = printable(&card.diff);
                    let lines: Vec<_> = diff.lines().collect();
                    let budget = change_budget(size, &line, &answers, &id, lines.len());
                    let max = lines_within(&lines, budget, size.columns);
                    if lines.len() > max {
                        for line in &lines[..max] {
                            writeln!(out, "{line}").unwrap();
                        }
                        writeln!(out, "{}", more_lines_note(lines.len() - max, &id)).unwrap();
                    } else {
                        append_diff(&mut out, &card.diff);
                    }
                } else {
                    append_diff(&mut out, &card.diff);
                }
            }
            RulesReviewContent::SkillProposal { proposal } => {
                let line = skill_proposal_line(proposal);
                if let Some(size) = limited {
                    let (first, rest) = line.split_once('\n').unwrap_or((&line, ""));
                    out.push_str(&format!("\n{}", bounded_review_line(first, size)));
                    if !rest.is_empty() {
                        out.push_str(&format!("\n{rest}"));
                    }
                } else {
                    out.push_str(&format!("\n{line}"));
                }
            }
            RulesReviewContent::SkillUpdate { update, can_update } => {
                if let SkillUpdateStatus::Available { revision, .. } = &update.status {
                    let line = format!(
                        "{}  New version of {} ({})",
                        one_line(&item.id),
                        one_line(&update.name),
                        one_line(&short_version(revision))
                    );
                    writeln!(
                        out,
                        "\n{}",
                        if let Some(size) = limited {
                            bounded_review_line(&line, size)
                        } else {
                            line
                        }
                    )
                    .unwrap();
                    if *can_update {
                        writeln!(
                            out,
                            "  To update: {TO_REVIEW_COMMAND} {}",
                            one_line(&item.id)
                        )
                        .unwrap();
                    }
                }
                writeln!(out, "  skip").unwrap();
                continue;
            }
            RulesReviewContent::Settings { plan } => {
                writeln!(
                    out,
                    "\n{}  MCP servers, hooks and permissions",
                    one_line(&item.id)
                )
                .unwrap();
                if let Some(notice) = &plan.notice {
                    writeln!(out, "  {}", one_line(notice)).unwrap();
                }
            }
            RulesReviewContent::PersonalPlan { plan } => {
                out.push('\n');
                if let Some(size) = limited {
                    let mut shortened = plan.clone();
                    let rendered = personal_rule_plan(plan, base);
                    let first = rendered.lines().next().unwrap_or("");
                    let total = plan
                        .changes
                        .iter()
                        .map(|change| printable(&change.diff).lines().count())
                        .sum();
                    let command = format!("  {TO_REVIEW_COMMAND} {}", one_line(&item.id));
                    // The plan's own lines (who proposed it, each change's
                    // heading and tools) take rows before any change does.
                    let fixed: usize = rendered
                        .lines()
                        .skip(1)
                        .map(|line| wrapped_rows(line, size.columns))
                        .sum::<usize>()
                        .saturating_sub(
                            plan.changes
                                .iter()
                                .flat_map(|change| {
                                    printable(&change.diff)
                                        .lines()
                                        .map(|line| wrapped_rows(line, size.columns))
                                        .collect::<Vec<_>>()
                                })
                                .sum(),
                        );
                    let mut remaining =
                        change_budget(size, first, &command, &one_line(&item.id), total)
                            .saturating_sub(fixed)
                            .max(1);
                    for change in &mut shortened.changes {
                        let diff = printable(&change.diff);
                        let lines: Vec<_> = diff.lines().collect();
                        let shown = lines_within(&lines, remaining, size.columns);
                        let used: usize = lines[..shown]
                            .iter()
                            .map(|line| wrapped_rows(line, size.columns))
                            .sum();
                        remaining = remaining.saturating_sub(used);
                        if shown < lines.len() {
                            // Each cut change adds its own note row.
                            remaining = remaining.saturating_sub(1);
                        }
                        if shown < lines.len() {
                            change.diff = lines[..shown].join("\n");
                            if shown > 0 {
                                change.diff.push('\n');
                            }
                            change.diff.push_str(&more_lines_note(
                                lines.len() - shown,
                                &one_line(&item.id),
                            ));
                            change.diff.push('\n');
                        }
                    }
                    let rendered = personal_rule_plan(&shortened, base);
                    let (first, rest) = rendered.split_once('\n').unwrap_or((&rendered, ""));
                    writeln!(out, "{}", bounded_review_line(first, size)).unwrap();
                    out.push_str(rest);
                } else {
                    out.push_str(&personal_rule_plan(plan, base));
                }
                writeln!(out, "  {TO_REVIEW_COMMAND} {}", one_line(&item.id)).unwrap();
            }
        }
        if item.answers.is_empty() {
            continue;
        }
        writeln!(
            out,
            "  {}",
            item.answers
                .iter()
                .map(|&answer| answer_label(item, answer))
                .collect::<Vec<_>>()
                .join(" | ")
        )
        .unwrap();
    }
    writeln!(out, "\nAnswer with `{TO_REVIEW_COMMAND} <id> <answer>`.").unwrap();
    out
}

/// A commit id cut to the length people read; a version number as it is.
fn short_version(revision: &str) -> String {
    if revision.len() == 40 && revision.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        revision[..7].to_owned()
    } else {
        revision.to_owned()
    }
}

/// The one question a skill update asks.
fn skill_update_question(plan: &wenlan_types::rulesync::SkillUpdatePlan) -> String {
    let from = plan
        .from
        .as_ref()
        .map(|from| format!(" from {}", one_line(from)))
        .unwrap_or_default();
    let tools = match plan.tools.as_slice() {
        [only] => one_line(only),
        tools => format!("{} tools", tools.len()),
    };
    format!(
        "Update {}{from} to {} in {tools}?",
        one_line(&plan.name),
        one_line(&plan.to)
    )
}

/// The files a skill update changes, one per line, and which can run.
fn skill_update_changes(plan: &wenlan_types::rulesync::SkillUpdatePlan) -> String {
    use wenlan_types::rulesync::SkillUpdateChange;
    const MOST_LISTED: usize = 12;
    let mut out = String::new();
    if plan.files.len() > MOST_LISTED {
        writeln!(out, "{} files change.", plan.files.len()).unwrap();
    }
    let listed = if plan.files.len() > MOST_LISTED {
        // A long list keeps the files that can run in view.
        plan.files
            .iter()
            .filter(|file| file.runs)
            .collect::<Vec<_>>()
    } else {
        plan.files.iter().collect()
    };
    for file in listed {
        let mark = match file.change {
            SkillUpdateChange::Added => "+",
            SkillUpdateChange::Changed => "~",
            SkillUpdateChange::Removed => "-",
        };
        let runs = if file.runs { "  (can run)" } else { "" };
        writeln!(out, "{mark} {}{runs}", one_line(&file.path)).unwrap();
    }
    if plan.tools.len() > 1 {
        writeln!(out, "Tools: {}", one_line(&plan.tools.join(", "))).unwrap();
    }
    out
}

/// Why a tool needs review, in the web app's words (`rulesSetup.messages` in
/// `app/ui/i18n/resources.ts`; a test keeps the two in step).
fn tool_reason_text(code: RulesSetupCode) -> Option<&'static str> {
    use RulesSetupCode as C;
    Some(match code {
        C::KeyShareChanged => "A key Wenlan shared between your tools was removed or changed since.",
        C::WriteInterrupted => "A write to this tool’s files was interrupted. A sync finishes it.",
        C::DeliveryFailed => "Wenlan couldn’t finish writing to this tool’s files. A sync tries again.",
        C::ToolEditWaiting => "An edit you made in this tool waits for your answer.",
        C::SettingsChanged => "This tool’s settings file changed since Wenlan wrote it.",
        C::SkillWaiting => "A skill’s change for this tool waits for your answer.",
        C::RuleFileUnreadable => "This rules file can’t be read, so Wenlan doesn’t change it. Make it a regular file you can open, then sync again.",
        C::RuleFileCredential => "This rules file holds text that looks like a key, so Wenlan doesn’t change it. Take the key out, then sync again.",
        C::RuleFileLinked => "This file now points to another file elsewhere on your computer, so Wenlan doesn’t change it. To have Wenlan update it again, put a regular file back in its place.",
        C::RuleEncoding => "Wenlan can’t read this rule, so it stays as is.",
        C::ReadFailed => "A file couldn’t be read safely.",
        C::ReviewNeeded => "Changes need your approval.",
        _ => return None,
    })
}

fn status_for_a_person(status: &RulesSetupStatus, on_request: &[ToolRulesDelivery]) -> String {
    if !status.enabled {
        return format!("{}\n", rulesync_personal::SYNC_OFF);
    }
    let mut out = String::from("Status\n");
    if status
        .notice_codes
        .iter()
        .any(|notice| notice.code == RulesSetupCode::SavedRulesUnreadable)
    {
        // Nothing else about the setup can be read; the note says what to do.
        for note in &status.notes {
            writeln!(out, "{}", one_line(note)).unwrap();
        }
        return out;
    }
    if let Some(at) = status
        .last_checked_at
        .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
    {
        writeln!(
            out,
            "Last background check {}",
            at.format("%Y-%m-%d %H:%M:%S UTC")
        )
        .unwrap();
    } else {
        out.push_str("No background check yet.\n");
    }
    for note in status.notes.iter().chain(&status.mcp_key_notices) {
        writeln!(out, "{}", one_line(note)).unwrap();
    }
    out.push_str(&applied_for_a_person(&status.applied));
    for plan in &status.waiting_plans {
        writeln!(
            out,
            "Waiting for your yes: plan {} ({}). Confirm it in the Wenlan app's Rules screen, or with `{TO_REVIEW_COMMAND} {}`.",
            one_line(&plan.id),
            plan_expiry(plan.expires_at),
            one_line(&plan.id)
        )
        .unwrap();
    }
    for row in &status.tools {
        if row.reason_code == Some(RulesSetupCode::RuleFileOwnVersion) {
            // The row names the tool by its agent id (`claude-code`).
            let file = named_target(&row.tool.id)
                .map_or("its rule file", |target| target.rules.destination);
            writeln!(
                out,
                "{} — keeps its own version — Wenlan doesn't update {}. Run `wenlan rules use-shared-again {}` to use the shared rules again.",
                one_line(&row.tool.name),
                file_label(file),
                one_line(&row.tool.id)
            )
            .unwrap();
            continue;
        }
        let state = match row.state {
            RulesToolState::UpToDate => "up to date",
            RulesToolState::NeedsReview => "needs review",
            RulesToolState::NotManaged => "not managed",
        };
        let counts = &row.counts;
        writeln!(
            out,
            "{} — {state} — {}, {}, {}, {}, {}",
            one_line(&row.tool.name),
            plural(counts.rules, "rule"),
            plural(counts.skills, "skill"),
            plural(counts.commands, "command"),
            plural(counts.subagents, "subagent"),
            plural(counts.mcp, "MCP server")
        )
        .unwrap();
        // The reason the web app shows for this tool, in the same words.
        if row.state == RulesToolState::NeedsReview {
            if let Some(reason) = row.reason_code.and_then(tool_reason_text) {
                writeln!(out, "  {reason}").unwrap();
            }
        }
    }
    // A tool with its own row above is not listed twice.
    for tool in on_request
        .iter()
        .filter(|tool| !status.tools.iter().any(|row| row.tool.id == tool.id))
    {
        writeln!(
            out,
            "{} — on request — no file is written; it gets your rules when it asks Wenlan",
            one_line(&tool.display_name)
        )
        .unwrap();
    }
    out
}

fn settings_plan_for_a_person(plan: &SettingsPlan) -> String {
    let mut output = render_plan(
        "MCP servers, hooks and permissions",
        "No settings changes.",
        &plan.files,
    );
    if let Some(notice) = &plan.notice {
        writeln!(output, "\n{}", printable(notice)).unwrap();
    }
    output
}

fn render_plan(
    title: &str,
    empty: &str,
    files: &[wenlan_types::rulesync::AdoptionChange],
) -> String {
    let mut out = format!("{title}\n");
    if files.is_empty() {
        out.push_str(empty);
        out.push('\n');
    }
    for file in files {
        out.push_str(&format!(
            "\n{} (+{} / -{})\n",
            file_label(&file.path),
            file.added,
            file.removed
        ));
        append_diff(&mut out, &file.diff);
    }
    out
}

/// The note, wrapped for the terminal when it can be. A word too long to
/// wrap is printed as it is: the Bring in already succeeded, so the note
/// must never turn into a setup failure.
fn adopt_note_text(note: &str) -> String {
    let line = adopt_note_line(note);
    wrap_setup_text(&line).unwrap_or(line)
}

/// The note a committed Bring in leaves when its follow-up sync failed.
fn adopt_note_line(note: &str) -> String {
    format!(
        "{}. The next background check tries again; `wenlan rules sync` tries now.\n",
        one_line(&printable(note)).trim_end().trim_end_matches('.')
    )
}

fn report_for_a_person(
    report: &RulesSyncReport,
    show_kept_in_place: bool,
    shown_notes: &[String],
) -> String {
    // The status under this report prints its notes; a line both hold is said once.
    let message = report
        .message
        .lines()
        .filter(|line| !shown_notes.iter().any(|note| note == line))
        .collect::<Vec<_>>()
        .join("\n");
    let mut out = format!("{}\n", printable(&message));
    let home = wenlan_core::rulesync_personal::system_home().ok();
    for path in &report.written {
        // The report lists what changed; a file it took away is not there now.
        let gone = home
            .as_deref()
            .and_then(|home| home.join(path).symlink_metadata().err())
            .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound);
        let done = if gone { "Removed" } else { "Wrote" };
        out.push_str(&format!("{done} {}\n", file_label(path)));
    }
    for line in &report.team {
        out.push_str(&format!("{}\n", one_line(line)));
    }
    let pending = report.adopted_sync_pending();
    for path in report
        .blocked
        .iter()
        .filter(|note| !shown_notes.contains(note))
    {
        if Some(path.as_str()) == pending {
            out.push_str(&adopt_note_line(path));
        } else {
            out.push_str(&format!("Blocked {}\n", file_label(path)));
        }
    }
    for card in &report.proposals {
        out.push_str(&format!(
            "\nProposal {}\n{}\n",
            one_line(&card.id),
            printable(&card.reason)
        ));
        for file in &card.files {
            out.push_str(&format!("  {}\n", file_label(file)));
        }
        append_diff(&mut out, &card.diff);
    }
    if !report.proposals.is_empty() {
        writeln!(out, "\nSee answers with `{TO_REVIEW_COMMAND}`.").unwrap();
    }
    if report.proposals.iter().any(must_choose_a_file) {
        out.push_str("Use `--file <path>` to choose a file when tools changed the same rule.\n");
    }
    if show_kept_in_place {
        append_kept_in_place_summary(&mut out, &report.kept_in_place);
    }
    out
}

fn append_kept_in_place_summary(
    out: &mut String,
    kept_in_place: &[wenlan_types::rulesync::KeptInPlace],
) {
    let count = kept_in_place
        .iter()
        .map(|entry| entry.count)
        .fold(0usize, usize::saturating_add);
    if count > 0 {
        if count == 1 {
            out.push_str(
                "Kept 1 setting in its own tool because it may hold a key or cannot be copied.\n",
            );
        } else {
            writeln!(
                out,
                "Kept {count} settings in place in their own tools because they may hold keys or cannot be copied."
            )
            .unwrap();
        }
    }
}

fn append_diff(out: &mut String, diff: &str) {
    if diff.is_empty() {
        return;
    }
    out.push_str(&printable(diff));
    if !diff.ends_with('\n') {
        out.push('\n');
    }
}

pub(super) fn file_label(path: &str) -> String {
    printable(path)
        .replace('\n', "<U+000A>")
        .replace('\t', "<U+0009>")
}

#[cfg(test)]
mod tests {
    fn bounded_review(reason: String, diff: String) -> super::RulesReviewList {
        use super::*;
        RulesReviewList {
            items: vec![RulesReviewItem {
                id: "c1".into(),
                answers: vec![PullbackAction::ToolOnly, PullbackAction::Revert],
                content: RulesReviewContent::ToolEdit {
                    card: wenlan_types::rulesync::PullbackCard {
                        id: "c1".into(),
                        files: vec![],
                        diff,
                        reason,
                        reason_code: Some(RulesSetupCode::RuleFileRemoved),
                        diff_codes: vec![],
                        kind: PullbackKind::Conflict,
                        leaves_shared: vec![],
                        empties_shared: vec![],
                        changes_own_lines: vec![],
                        only_in_its_tool: vec![],
                        removed: vec![],
                    },
                },
            }],
            ..RulesReviewList::default()
        }
    }

    /// UX-SKILL-51: `wenlan rules review <id> undo` takes back what Wenlan did
    /// by itself, `accept-all` records the library's yes, and neither word
    /// answers an item that waits for a tool-edit answer.
    #[test]
    fn ux_skill_51_review_answers_undo_and_accept_all_parse() {
        use super::*;
        use clap::ValueEnum;
        assert!(matches!(
            ReviewAction::from_str("undo", true),
            Ok(ReviewAction::Undo)
        ));
        assert!(matches!(
            ReviewAction::from_str("accept-all", true),
            Ok(ReviewAction::AcceptAll)
        ));
        assert!(ReviewAction::Undo.pullback().is_none());
        assert!(ReviewAction::AcceptAll.pullback().is_none());
        assert_eq!(
            ReviewAction::Revert.pullback(),
            Some(PullbackAction::Revert)
        );
    }

    /// UX-SKILL-51: the status and the review list print the result line with
    /// the way to undo it, in the same words as the app.
    #[test]
    fn ux_skill_51_result_lines_name_the_count_and_the_undo() {
        use super::*;
        let line = |kind, count, waiting| AppliedChangeLine {
            id: "abc123".into(),
            kind,
            from: Default::default(),
            by: None,
            count,
            at: 1,
            waiting,
            texts: vec![],
        };
        let out = applied_for_a_person(&[
            line(AppliedChangeKind::Added, 3, false),
            line(AppliedChangeKind::TakenOut, 1, false),
        ]);
        assert!(
            out.contains("3 rules added from your pages.  Undo:"),
            "{out}"
        );
        assert!(
            out.contains("Wenlan stopped sending 1 rule that wasn't your own words."),
            "{out}"
        );
        let with_texts = applied_for_a_person(&[AppliedChangeLine {
            texts: vec!["Cite the source.".into(), "Keep it short.".into()],
            ..line(AppliedChangeKind::TakenOut, 2, false)
        }]);
        assert!(
            with_texts.contains("  - Cite the source.\n  - Keep it short.\n"),
            "{with_texts}"
        );
        assert!(out.contains("rules review abc123 undo"), "{out}");
        // A change that waits for a tool's file review says what the web app says, with its Undo.
        let waiting = applied_for_a_person(&[line(AppliedChangeKind::Added, 3, true)]);
        assert!(
            waiting.contains("3 rules wait: a tool's rule file needs your review first.  Undo:"),
            "{waiting}"
        );
        let web = include_str!("../../../../app/ui/i18n/resources.ts");
        assert!(web.contains(
            "appliedWaiting_other: \"{{count}} rules wait: a tool's rule file needs your review first\""
        ));
        let review = RulesReviewList {
            applied: vec![line(AppliedChangeKind::Added, 2, false)],
            ..RulesReviewList::default()
        };
        assert!(applied_line(&review, "abc").is_some());
        assert!(applied_line(&review, "zzz").is_none());
        assert!(review_for_a_person(&review).contains("Done by Wenlan"));
    }

    /// UX-SKILL-54: the same switch as the app's "Learn from the week", from
    /// the terminal: `wenlan rules weekly [on|off]`, plain words, no ids.
    #[test]
    fn ux_skill_54_weekly_switch_parses_and_speaks_plainly() {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(subcommand)]
            command: RulesSetupCmd,
        }
        for (args, expected) in [
            (vec!["wenlan", "weekly"], None),
            (vec!["wenlan", "weekly", "on"], Some(WeeklyState::On)),
            (vec!["wenlan", "weekly", "off"], Some(WeeklyState::Off)),
        ] {
            let cli = Cli::try_parse_from(&args).expect("parses");
            let RulesSetupCmd::Weekly { state } = cli.command else {
                panic!("not the weekly switch: {args:?}");
            };
            assert_eq!(state, expected);
        }
        assert!(weekly_state_line(true).starts_with("Learn from the week is on."));
        assert!(weekly_state_line(false).contains("wenlan rules weekly on"));
    }

    /// UX-SKILL-54: the weekly pass is said in plain words with no number,
    /// in `wenlan rules` and in the review list, with the way to undo it.
    #[test]
    fn ux_skill_54_weekly_result_lines_have_no_number() {
        use super::*;
        use wenlan_types::rulesync::AppliedChangeFrom;
        for from in [
            AppliedChangeFrom::WeeklyPreferences,
            AppliedChangeFrom::WeeklyLessons,
        ] {
            let line = AppliedChangeLine {
                id: "abc123".into(),
                kind: AppliedChangeKind::Added,
                from,
                by: None,
                count: 7,
                at: 1,
                waiting: false,
                texts: vec![],
            };
            let out = applied_for_a_person(&[line]);
            let words = out.split("  Undo:").next().unwrap();
            assert!(!words.chars().any(|c| c.is_ascii_digit()), "{out}");
            assert!(words.contains("more than once"), "{out}");
            assert!(out.contains("rules review abc123 undo"), "{out}");
        }
    }

    #[test]
    fn ux_skill_52_status_names_why_a_tool_needs_review_in_the_web_apps_words() {
        let web = include_str!("../../../../app/ui/i18n/resources.ts");
        for (code, key) in [
            (RulesSetupCode::KeyShareChanged, "key_share_changed"),
            (RulesSetupCode::WriteInterrupted, "write_interrupted"),
            (RulesSetupCode::DeliveryFailed, "delivery_failed"),
            (RulesSetupCode::ToolEditWaiting, "tool_edit_waiting"),
            (RulesSetupCode::SettingsChanged, "settings_changed"),
            (RulesSetupCode::SkillWaiting, "skill_waiting"),
            (RulesSetupCode::RuleFileUnreadable, "rule_file_unreadable"),
            (RulesSetupCode::RuleFileCredential, "rule_file_credential"),
            (RulesSetupCode::RuleFileLinked, "rule_file_linked"),
            (RulesSetupCode::RuleEncoding, "rule_encoding"),
            (RulesSetupCode::ReadFailed, "read_failed"),
            (RulesSetupCode::ReviewNeeded, "review_needed"),
        ] {
            let text = tool_reason_text(code).expect(key);
            assert!(
                web.contains(&format!("      {key}: \"{text}\",")),
                "{key} differs from the web app"
            );
        }
    }

    fn space_suggestion(name: &str, lines: usize) -> wenlan_types::skills::SpaceRulesSuggestion {
        let line = serde_json::json!({"id": "l", "kind": "rule", "text": "t", "source_page_id": "p",
            "source_page_title": "P", "source_revision": 1, "source_revision_at": 1, "source_quote": "q"});
        serde_json::from_value(serde_json::json!({
            "space_id": name, "space_name": name, "lines": vec![line; lines]
        }))
        .unwrap()
    }

    #[test]
    fn ux_cli_11_the_json_list_shows_what_changes_not_the_whole_rules() {
        let rules = "- A rule the person already has.\n".repeat(200);
        let list: RulesReviewList = serde_json::from_value(serde_json::json!({
            "review_tools": {},
            "items": [{"id": "p1", "kind": "personal_plan", "answers": [], "plan": {
                "id": "p1", "expires_at": 1, "proposer": null, "blocked_tools": [],
                "changes": [{"layer": {"kind": "shared"}, "before": rules,
                    "after": format!("{rules}- New.\n"), "diff": "+- New.",
                    "affected_tools": ["codexcli"]}]
            }}]
        }))
        .unwrap();
        let json = review_json_with_spaces(&list, &[]).unwrap();
        assert_eq!(json["items"][0]["id"], "p1");
        assert_eq!(json["items"][0]["plan"]["changes"][0]["diff"], "+- New.");
        assert!(json.to_string().len() < 1000, "{json}");
    }

    #[test]
    fn ux_cli_11_an_applied_id_says_it_was_applied() {
        let version = |plan: Option<&str>| {
            serde_json::from_value::<wenlan_types::personal_rules::PersonalRuleVersionSummary>(
                serde_json::json!({"id": "v", "time": 1, "cause": "change", "author": null,
                    "proposer": null, "confirmer": null, "layers": [], "plan_id": plan}),
            )
            .unwrap()
        };
        let history = [
            version(None),
            version(Some("08e4aa")),
            version(Some("a7f2")),
        ];
        let said = already_applied(&history, "08e4").unwrap();
        assert!(said.starts_with("Already applied on "), "{said}");
        assert_eq!(already_applied(&history, "e92e"), None);
        assert_eq!(already_applied(&history, ""), None);
        let twice = [version(Some("a1")), version(Some("a2"))];
        assert_eq!(already_applied(&twice, "a"), None);
    }

    #[test]
    fn ux_skill_52_review_json_lists_the_waiting_spaces_item_too() {
        let empty = RulesReviewList::default();
        let none = review_json_with_spaces(&empty, &[]).unwrap();
        assert_eq!(none["items"], serde_json::json!([]));
        let spaces = vec![
            space_suggestion("Reading", 2),
            space_suggestion("Design", 1),
        ];
        let json = review_json_with_spaces(&empty, &spaces).unwrap();
        let items = json["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "the same one item the terminal shows");
        assert_eq!(items[0]["id"], "spaces");
        assert_eq!(items[0]["kind"], "spaces");
        assert_eq!(items[0]["spaces"][0]["space_name"], "Reading");
        // Everything else stays as it was.
        assert!(json.get("review_tools").is_some());
    }

    #[test]
    fn ux_skill_52_review_lists_waiting_space_rules_as_one_item() {
        let empty = RulesReviewList::default();
        let spaces = vec![
            space_suggestion("Reading", 2),
            space_suggestion("Design", 1),
        ];
        let text = with_spaces_item(review_for_a_person(&empty), &empty, &spaces);
        assert_eq!(
            text,
            "To review\n\nspaces  New rules from your pages\n  Reading and Design have 3 new rules. Rules apply only in their own Space.\n  `wenlan rules review spaces accept-all` | `wenlan rules review spaces no`\n"
        );
        // The same words as the web app's Spaces card.
        let web = include_str!("../../../../app/ui/i18n/resources.ts");
        for words in [
            "spacesCardTitle: \"New rules from your pages\"",
            "spacesLine_manySpaces_manyRules: \"{{names}} have {{rules}} new rules.\"",
            "spacesLine_oneSpace_oneRule: \"{{names}} has 1 new rule.\"",
            "whySpacesEvery: \"Rules apply only in their own Space unless tagged Every Space.\"",
            "spacesReviewLine: \"Rules apply only in their own Space.\"",
        ] {
            assert!(web.contains(words), "{words} differs from the web app");
        }
        assert_eq!(
            with_spaces_item(review_for_a_person(&empty), &empty, &[]),
            "Nothing to review.\n"
        );
    }

    #[test]
    fn ux_skill_51_undo_says_what_happened_in_the_web_apps_words() {
        use wenlan_types::rulesync::AppliedChangeUndone;
        let undone = |kind, count, kept| AppliedChangeUndone {
            id: "abc".into(),
            kind,
            count,
            kept,
            waiting: false,
        };
        assert_eq!(
            undone_message(&undone(AppliedChangeKind::Added, 2, 0)),
            "Took 2 rules out of your tools. Wenlan won't add them again.\n"
        );
        assert_eq!(
            undone_message(&undone(AppliedChangeKind::TakenOut, 1, 0)),
            "Put 1 rule back in your tools. Wenlan won't take it out again.\n"
        );
        // Every line stayed: nothing is said to be taken out.
        assert_eq!(
            undone_message(&undone(AppliedChangeKind::Added, 0, 1)),
            "1 rule stayed because it is yours now.\n"
        );
        // A change that was still waiting wrote nothing, so nothing is "taken out".
        let waiting = AppliedChangeUndone {
            waiting: true,
            ..undone(AppliedChangeKind::Added, 3, 0)
        };
        assert_eq!(
            undone_message(&waiting),
            "Wenlan won't send these 3 rules.\n"
        );
        assert_eq!(
            undone_message(&AppliedChangeUndone {
                count: 1,
                ..waiting
            }),
            "Wenlan won't send this rule.\n"
        );
        // A removal that was still waiting: the rule stays, it is not "sent".
        assert_eq!(
            undone_message(&AppliedChangeUndone {
                waiting: true,
                ..undone(AppliedChangeKind::TakenOut, 2, 0)
            }),
            "Wenlan won't take these 2 rules out.\n"
        );
        let web = include_str!("../../../../app/ui/i18n/resources.ts");
        assert!(web.contains(
            "appliedUndoneWaitingTakeOut_other: \"Wenlan won't take these {{count}} rules out.\""
        ));
        assert_eq!(
            undone_message(&undone(AppliedChangeKind::Added, 1, 2)),
            "Took 1 rule out of your tools. Wenlan won't add it again.\n2 rules stayed because they are yours now.\n"
        );
    }

    #[test]
    fn ux_cli_11_review_list_is_cut_only_for_a_person_at_a_sized_terminal() {
        let size = Some((24, 80));
        let cut = super::review_list_cut_size(true, false, size).unwrap();
        assert_eq!((cut.rows, cut.columns), (24, 80));
        assert!(super::review_list_cut_size(true, true, size).is_none());
        assert!(super::review_list_cut_size(false, false, size).is_none());
        assert!(super::review_list_cut_size(false, true, size).is_none());
        assert!(super::review_list_cut_size(true, false, None).is_none());
        assert!(super::review_list_cut_size(true, false, Some((0, 80))).is_none());
    }

    #[test]
    fn ux_cli_11_review_of_an_id_alone_shows_the_item_or_asks() {
        use super::*;
        use wenlan_types::rulesync::{AdoptedSkillUpdate, SkillUpstream};
        let tool_edit = bounded_review("example".into(), String::new())
            .items
            .remove(0)
            .content;
        let plan = RulesReviewContent::PersonalPlan {
            plan: wenlan_types::personal_rules::PersonalRulePlan {
                id: "p1".into(),
                expires_at: 0,
                proposer: None,
                changes: Vec::new(),
                blocked_tools: Vec::new(),
                skipped_tools: Vec::new(),
                unmanaged_tools: Vec::new(),
                also_does: Vec::new(),
                needs_steps: false,
                kept_tools: Vec::new(),
                page_merge: None,
                removes_heading: false,
                base_changed: false,
                base_conflict: false,
                told: None,
                applied: false,
                undo_code: None,
            },
        };
        let skill = |can_update| RulesReviewContent::SkillUpdate {
            update: AdoptedSkillUpdate {
                name: "notes".into(),
                upstream: SkillUpstream::GitHub {
                    repository: "someone/skills".into(),
                    directory: "notes".into(),
                    revision: None,
                    checkout: None,
                },
                status: SkillUpdateStatus::Available {
                    revision: "89abcdef0123456789abcdef0123456789abcdef".into(),
                    content: None,
                },
            },
            can_update,
        };
        // (content, shown whole when only the id is given)
        let kinds = [
            (tool_edit, true),
            (skill(false), true),
            (skill(true), false),
            (plan, false),
        ];
        for (content, shown) in &kinds {
            for answer in [false, true] {
                for file in [false, true] {
                    assert_eq!(
                        shows_item_without_answer(content, true, answer, file),
                        *shown && !answer && !file
                    );
                    // Nothing to answer yet: the old sentence, never the item.
                    assert!(!shows_item_without_answer(content, false, answer, file));
                }
            }
        }
    }

    #[test]
    fn ux_cli_11_review_list_uses_two_rows_and_one_screen() {
        for size in [
            super::ReviewListSize {
                columns: 80,
                rows: 24,
            },
            super::ReviewListSize {
                columns: 200,
                rows: 60,
            },
        ] {
            let reason = "long rule ".repeat(100);
            let diff = (0..160).map(|i| format!("change {i}\n")).collect();
            let text = super::review_items_with_limit(
                &bounded_review(reason, diff),
                Some(size),
                crate::client::DEFAULT_HOST,
            );
            let line = text.lines().find(|line| line.starts_with("c1  ")).unwrap();
            assert_eq!(console::measure_text_width(line), size.columns * 2);
            let shown = size.rows - 4;
            assert_eq!(
                text.lines()
                    .filter(|line| line.starts_with("change "))
                    .count(),
                shown
            );
            assert!(
                text.contains(&format!("… {} more lines.", 160 - shown)),
                "{text}"
            );
        }
    }

    #[test]
    fn ux_cli_11_review_list_counts_rows_the_terminal_shows() {
        let size = super::ReviewListSize {
            columns: 80,
            rows: 24,
        };
        // A CJK character takes two columns: two rows hold 80 of them.
        let text = super::review_items_with_limit(
            &bounded_review("規則".repeat(200), "change\n".into()),
            Some(size),
            crate::client::DEFAULT_HOST,
        );
        let line = text.lines().find(|line| line.starts_with("c1  ")).unwrap();
        assert!(console::measure_text_width(line) <= 160, "{line}");
        assert!(line.ends_with('…'), "{line}");
        // A line of 300 characters wraps to four rows of 80.
        let diff = (0..40)
            .map(|i| format!("change {i} {}\n", "x".repeat(290)))
            .collect();
        let text = super::review_items_with_limit(
            &bounded_review("short".into(), diff),
            Some(size),
            crate::client::DEFAULT_HOST,
        );
        let shown = text
            .lines()
            .filter(|line| line.starts_with("change "))
            .count();
        assert_eq!(shown, (24 - 3) / 4, "{text}");
        // Hiding one line would only swap it for the note: it is shown.
        let diff = (0..22).map(|i| format!("change {i}\n")).collect();
        let text = super::review_items_with_limit(
            &bounded_review("short".into(), diff),
            Some(size),
            crate::client::DEFAULT_HOST,
        );
        assert!(!text.contains("more line"), "{text}");
    }

    #[test]
    fn ux_cli_11_plan_cut_notes_follow_each_change() {
        use super::*;
        use wenlan_types::personal_rules::{
            PersonalRuleLayer, PersonalRulePlan, PersonalRulePlanChange,
        };
        let change = |diff: String| PersonalRulePlanChange {
            layer: PersonalRuleLayer::Shared,
            before: String::new(),
            after: String::new(),
            diff,
            affected_tools: vec![],
        };
        let plan = PersonalRulePlan {
            id: "p1".into(),
            expires_at: 0,
            proposer: None,
            changes: vec![
                change((0..60).map(|i| format!("first {i}\n")).collect()),
                change("second a\nsecond b\nsecond c\n".into()),
            ],
            blocked_tools: vec![],
            skipped_tools: vec![],
            unmanaged_tools: vec![],
            also_does: vec![],
            needs_steps: false,
            kept_tools: vec![],
            page_merge: None,
            removes_heading: false,
            base_changed: false,
            base_conflict: false,
            told: None,
            applied: false,
            undo_code: None,
        };
        let review = RulesReviewList {
            items: vec![RulesReviewItem {
                id: "p1".into(),
                answers: vec![],
                content: RulesReviewContent::PersonalPlan { plan },
            }],
            ..RulesReviewList::default()
        };
        let text = review_items_with_limit(
            &review,
            Some(ReviewListSize {
                columns: 80,
                rows: 24,
            }),
            crate::client::DEFAULT_HOST,
        );
        let notes: Vec<_> = text
            .match_indices("more lines.")
            .map(|(at, _)| at)
            .collect();
        assert_eq!(notes.len(), 2, "{text}");
        let second_header = text.match_indices("Affected tools:").nth(1).unwrap().0;
        assert!(
            notes[0] < second_header && second_header < notes[1],
            "{text}"
        );
        assert!(text.contains("… 3 more lines."), "{text}");
    }

    #[test]
    fn ux_skill_55_an_answer_in_the_terminal_covers_the_same_suggestion_made_twice() {
        use super::*;
        use wenlan_types::personal_rules::{
            PersonalRuleLayer, PersonalRulePlan, PersonalRulePlanChange,
        };
        let plan = |id: &str, diff: &str, merge: bool| RulesReviewItem {
            id: format!("item-{id}"),
            answers: vec![],
            content: RulesReviewContent::PersonalPlan {
                plan: PersonalRulePlan {
                    id: id.into(),
                    expires_at: 0,
                    proposer: None,
                    changes: vec![PersonalRulePlanChange {
                        layer: PersonalRuleLayer::Shared,
                        before: String::new(),
                        after: String::new(),
                        diff: diff.into(),
                        affected_tools: vec![],
                    }],
                    blocked_tools: vec![],
                    skipped_tools: vec![],
                    unmanaged_tools: vec![],
                    also_does: vec![],
                    needs_steps: false,
                    kept_tools: vec![],
                    page_merge: merge.then(|| wenlan_types::personal_rules::PageRuleMergePreview {
                        rule_count: 1,
                        excluded: vec![],
                        excludes_space_only: false,
                    }),
                    removes_heading: false,
                    base_changed: false,
                    base_conflict: false,
                    told: None,
                    applied: false,
                    undo_code: None,
                },
            },
        };
        let items = vec![
            plan("a", "+ use pnpm\n", false),
            plan("b", "+ use pnpm\n", false),
            plan("c", "+ other\n", false),
            plan("d", "+ use pnpm\n", true),
        ];
        // One row for the twins; a page merge is its own question.
        assert_eq!(distinct_review_items(&items).len(), 3);
        assert_eq!(twin_plan_ids(&items, "item-a"), vec!["b".to_string()]);
        assert!(twin_plan_ids(&items, "item-c").is_empty());
        assert!(twin_plan_ids(&items, "item-d").is_empty());
    }

    #[test]
    fn ux_cli_11_review_of_one_item_is_never_cut() {
        let reason = "規則很長 long rule ".repeat(50);
        let diff = (0..160).map(|i| format!("change {i}\n")).collect();
        let text = super::review_items_with_limit(
            &bounded_review(reason.clone(), diff),
            None,
            crate::client::DEFAULT_HOST,
        );
        assert!(text.contains(reason.trim_end()), "{text}");
        assert_eq!(
            text.lines()
                .filter(|line| line.starts_with("change "))
                .count(),
            160
        );
    }

    #[test]
    fn ux_cli_11_a_short_review_list_is_unchanged() {
        let text = super::review_for_a_person(&bounded_review("Removed".into(), "- old\n".into()));
        assert_eq!(
            text,
            "To review\n\nc1  Removed\n- old\n  keep-removed | put-back\n\nAnswer with `wenlan rules review <id> <answer>`.\n"
        );
    }

    /// UX-SKILL-39: a reason that opens with the tool's rule file is printed
    /// as it is; any other gets the tool's name, whatever the separator.
    #[test]
    fn ux_skill_39_skipped_tool_line_names_the_tool_once() {
        let line = |reason: &str| {
            super::skipped_tool_line(&wenlan_types::personal_rules::SkippedTool {
                tool: "codexcli".into(),
                reason: reason.into(),
                reason_code: None,
            })
        };
        let file = super::named_target("codexcli").unwrap().rules.destination;
        let with_file = format!("{file}: the rule file is a link.");
        assert_eq!(line(&with_file), with_file);
        let words = "Edited/removed outside Wenlan. Answer it with `wenlan rules review`.";
        assert_eq!(line(words), format!("Codex: {words}"));
    }

    use super::*;
    use wenlan_types::personal_rules::PersonalRuleLayer;
    use wenlan_types::rulesync::{
        AdoptionChange, SharingRule, SharingRuleStay, SharingStay, SharingTool,
    };

    #[test]
    fn history_list_uses_plain_label_for_team_rules_move() {
        assert_eq!(
            personal_history_cause("team-rules-moved"),
            "Team rules moved"
        );
        assert_eq!(personal_history_cause("sync"), "sync");
    }

    #[test]
    fn personal_rule_proposal_reads_multiple_explicit_layers_as_one_edit_set() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared.md");
        let tool = dir.path().join("claude.md");
        std::fs::write(&shared, "Shared line.\n").unwrap();
        std::fs::write(&tool, "Claude only.\n").unwrap();
        let specs = vec![
            format!("shared={}", shared.display()),
            format!("tool:claude={}", tool.display()),
        ];
        let edits = read_personal_rule_edits(&specs).unwrap();
        assert_eq!(edits.len(), 2);
        assert!(matches!(&edits[0].layer, PersonalRuleLayer::Shared));
        assert_eq!(edits[0].text, "Shared line.\n");
        assert!(matches!(
            &edits[1].layer,
            PersonalRuleLayer::Tool { tool } if tool == "claude"
        ));
        assert_eq!(edits[1].text, "Claude only.\n");
    }

    #[test]
    fn personal_rule_proposal_accepts_a_read_when_needed_layer_and_lists_items() {
        let dir = tempfile::tempdir().unwrap();
        let rule = dir.path().join("pr-proof.md");
        std::fs::write(&rule, "When: Before a PR\n\nShow it.\n").unwrap();
        let edits =
            read_personal_rule_edits(&[format!("read-when-needed:pr-proof={}", rule.display())])
                .unwrap();
        assert!(matches!(
            &edits[0].layer,
            PersonalRuleLayer::ReadWhenNeeded { name } if name == "pr-proof"
        ));
        assert!(!edits[0].remove);
        assert!(read_personal_rule_edits(&["read-when-needed:=x.md".into()]).is_err());
        let items = [wenlan_types::personal_rules::PersonalRuleReadWhenNeeded {
            name: "pr-proof".into(),
            when: "Before a PR".into(),
            only: vec!["codexcli".into()],
            path: "/h/.wenlan/rules/pr-proof.md".into(),
            body: String::new(),
            origin: None,
        }];
        let listed = read_when_needed_list(&items);
        assert!(
            listed.contains("pr-proof: Before a PR (codexcli)"),
            "{listed}"
        );
        assert!(listed.contains("/h/.wenlan/rules/pr-proof.md"));
        assert_eq!(
            read_when_needed_list(&[]),
            "No read-when-needed rules yet.\n"
        );
    }

    #[test]
    fn personal_rule_proposal_refuses_an_unspecified_or_unknown_layer() {
        assert!(read_personal_rule_edits(&["rules.md".into()]).is_err());
        assert!(read_personal_rule_edits(&["tool:=rules.md".into()]).is_err());
        assert!(read_personal_rule_edits(&["project=rules.md".into()]).is_err());
    }

    #[test]
    fn personal_rule_plan_shows_an_unmanaged_tool_is_not_delivered() {
        let plan: wenlan_types::personal_rules::PersonalRulePlan =
            serde_json::from_value(serde_json::json!({
                "id": "plan", "expires_at": 1, "proposer": null,
                "changes": [], "blocked_tools": [],
                "unmanaged_tools": ["geminicli"]
            }))
            .unwrap();
        assert!(personal_rule_plan(&plan, crate::client::DEFAULT_HOST)
            .contains("Not delivered to unmanaged tools: geminicli"));
    }

    #[test]
    fn personal_rule_plan_says_what_happened_to_a_change_an_ai_tool_proposed() {
        let plan = |applied: bool,
                    undo_code: Option<&str>|
         -> wenlan_types::personal_rules::PersonalRulePlan {
            serde_json::from_value(serde_json::json!({
                "id": "plan", "expires_at": 1, "proposer": "codex",
                "changes": [], "blocked_tools": [], "applied": applied,
                "told": "Changed your rules. The person can undo it on the Rules page.",
                "undo_code": undo_code
            }))
            .unwrap()
        };
        // Went on: the receipt supplies one CLI command, while the told text
        // stays free of a duplicate command.
        let applied = personal_rule_plan(&plan(true, Some("k7m2qx")), crate::client::DEFAULT_HOST);
        assert_eq!(applied.matches("wenlan undo").count(), 1, "{applied}");
        assert!(
            applied.contains("Rules page. Or with `wenlan undo k7m2qx`."),
            "{applied}"
        );
        let other = personal_rule_plan(&plan(true, Some("k7m2qx")), "http://127.0.0.1:8790");
        assert!(
            other.contains("`wenlan undo k7m2qx` (with WENLAN_HOST set to http://127.0.0.1:8790)"),
            "{other}"
        );
        // Without a receipt there is no command to append.
        let without_receipt = personal_rule_plan(&plan(true, None), crate::client::DEFAULT_HOST);
        assert!(
            !without_receipt.contains("wenlan undo"),
            "{without_receipt}"
        );
        // Waits: the plan, then why.
        let waits = personal_rule_plan(&plan(false, None), crate::client::DEFAULT_HOST);
        assert!(waits.starts_with("Plan plan"), "{waits}");
        assert!(
            waits.ends_with("\nChanged your rules. The person can undo it on the Rules page.\n"),
            "{waits}"
        );
    }

    #[test]
    fn personal_rule_plan_shows_the_expiry_as_a_clock_time() {
        let plan: wenlan_types::personal_rules::PersonalRulePlan =
            serde_json::from_value(serde_json::json!({
                "id": "plan", "expires_at": 1_795_728_968_i64, "proposer": null,
                "changes": [], "blocked_tools": []
            }))
            .unwrap();
        let first = personal_rule_plan(&plan, crate::client::DEFAULT_HOST)
            .lines()
            .next()
            .unwrap()
            .to_string();
        assert!(!first.contains("1795728968"), "{first}");
        assert!(first.starts_with("Plan plan (expires 2026-"), "{first}");
    }

    /// UX-SKILL-32: saved rules that can't be read print one plain line and
    /// no tool rows.
    #[test]
    fn ux_skill_32_rules_status_prints_the_unreadable_line_only() {
        let note = "Wenlan can't read your saved rules, so it is leaving them and your tools' files as they are. To start over, move the rulesync folder out of Wenlan's data folder, then run `wenlan rules adopt`.";
        let status = RulesSetupStatus {
            enabled: true,
            notes: vec![note.into()],
            notice_codes: vec![RulesSetupCode::SavedRulesUnreadable.into()],
            ..Default::default()
        };
        assert_eq!(
            status_for_a_person(&status, &[]),
            format!("Status\n{note}\n")
        );
    }

    #[test]
    fn ux_skill_36_a_web_plan_says_it_does_not_expire() {
        let plan: wenlan_types::personal_rules::PersonalRulePlan =
            serde_json::from_value(serde_json::json!({
                "id": "plan", "expires_at": wenlan_types::personal_rules::PLAN_NEVER_EXPIRES, "proposer": "Muse",
                "changes": [], "blocked_tools": []
            }))
            .unwrap();
        let first = personal_rule_plan(&plan, crate::client::DEFAULT_HOST)
            .lines()
            .next()
            .unwrap()
            .to_string();
        assert_eq!(first, "Plan plan (does not expire)");
    }

    #[test]
    fn rules_status_lists_a_plan_that_waits_for_the_person() {
        use wenlan_types::rulesync::WaitingRulePlan;
        let status = RulesSetupStatus {
            enabled: true,
            waiting_plans: vec![WaitingRulePlan {
                id: "ca16".into(),
                expires_at: 1_795_728_968,
                proposer: None,
                page_merge: false,
            }],
            ..Default::default()
        };
        let text = status_for_a_person(&status, &[]);
        assert!(text.contains("Waiting for your yes: plan ca16"), "{text}");
        assert!(text.contains("`wenlan rules review ca16`"), "{text}");
        assert!(!text.contains("1795728968"), "{text}");
        let quiet = status_for_a_person(
            &RulesSetupStatus {
                enabled: true,
                ..Default::default()
            },
            &[],
        );
        assert!(!quiet.contains("Waiting for your yes"), "{quiet}");
    }

    #[test]
    fn personal_rule_apply_refuses_ai_identity_and_piped_input_or_output() {
        assert_eq!(
            require_personal_rule_confirmation(true, true, true)
                .unwrap_err()
                .to_string(),
            "Only you can confirm personal rule changes. Run this from your own terminal outside an AI session."
        );
        assert_eq!(
            require_personal_rule_confirmation(false, false, true)
                .unwrap_err()
                .to_string(),
            "Only you can confirm personal rule changes: run this in a terminal and type yes yourself. There is no flag or piped approval."
        );
        assert!(require_personal_rule_confirmation(true, true, true).is_err());
        assert!(require_personal_rule_confirmation(false, false, true).is_err());
        assert!(require_personal_rule_confirmation(false, true, false).is_err());
        assert!(require_personal_rule_confirmation(false, true, true).is_ok());
    }

    /// UX-CLI-11: yes and no both answer a waiting rule change, and anything
    /// else leaves it waiting.
    #[test]
    fn ux_cli_11_no_turns_a_waiting_rule_change_down() {
        for (typed, expected) in [
            ("yes\n", Some(PlanAnswer::Yes)),
            ("no\n", Some(PlanAnswer::No)),
            ("y\n", None),
            ("without\n", None),
            ("\n", None),
            ("", None),
        ] {
            let mut output = Vec::new();
            let answer = person_rule_answer(
                &mut typed.as_bytes(),
                &mut output,
                "plan123",
                PlanChoice::Confirm,
                false,
            )
            .unwrap();
            assert_eq!(answer, expected, "{typed:?}");
            assert_eq!(
                String::from_utf8(output).unwrap(),
                "Apply plan plan123? Type yes to apply it, no to turn it down, or press Enter to decide later: "
            );
        }
    }

    #[test]
    fn personal_rules_page_move_requires_an_explicit_yes_or_no() {
        let mut output = Vec::new();
        for (typed, expected) in [
            ("yes\n", Some(PlanAnswer::Yes)),
            ("no\n", Some(PlanAnswer::No)),
            ("without\n", None),
            ("n\n", None),
            ("", None),
        ] {
            assert_eq!(
                person_rule_answer(
                    &mut typed.as_bytes(),
                    &mut output,
                    "fixture",
                    PlanChoice::MovePages,
                    false
                )
                .unwrap(),
                expected
            );
        }
    }

    /// UX-SKILL-53: tools that keep their own different copy of a skill are one
    /// item, answered `newer` or `keep`, and listed as one line.
    #[test]
    fn ux_skill_53_a_twin_skill_is_one_item_answered_newer_or_keep() {
        use wenlan_types::rulesync_skill::{
            SavedSkillScope, SavedSkillTool, SkillProposal, SkillProposalOrigin, SkillTwin,
        };
        let proposal = SkillProposal {
            id: "0123456789abcdef".repeat(4),
            name: "eli5".into(),
            origin: SkillProposalOrigin::Tool {
                tool: SavedSkillTool::ClaudeCode,
            },
            scope: SavedSkillScope::Tool {
                tool: SavedSkillTool::ClaudeCode,
            },
            files: Vec::new(),
            changes: None,
            base_changed: false,
            base_conflict: false,
            reaches_tools: Vec::new(),
            also_saved_by: Vec::new(),
            other_versions: Vec::new(),
            from_web: false,
            twin: Some(SkillTwin {
                newer: SavedSkillTool::ClaudeCode,
                older: vec![SavedSkillTool::Codex],
                wordings: Vec::new(),
                all_said: false,
            }),
            hold: None,
            same_in: Vec::new(),
        };
        let item = RulesReviewItem {
            id: proposal.id.clone(),
            answers: vec![PullbackAction::AllTools, PullbackAction::Dismiss],
            content: RulesReviewContent::SkillProposal { proposal },
        };
        assert_eq!(answer_label(&item, PullbackAction::AllTools), "newer");
        assert_eq!(answer_label(&item, PullbackAction::Dismiss), "keep");
        assert_eq!(review_answers_for_test(&item), "newer, keep");
        assert!(matches!(
            ReviewAction::from_str("newer", true),
            Ok(ReviewAction::AllTools)
        ));
        assert!(matches!(
            ReviewAction::from_str("keep", true),
            Ok(ReviewAction::Dismiss)
        ));
        let listed = review_for_a_person(&RulesReviewList {
            items: vec![item],
            ..Default::default()
        });
        assert!(
            listed.contains("Eli5 differs between Claude Code and Codex"),
            "{listed}"
        );
        assert!(listed.contains("Claude Code's copy is newer."), "{listed}");
        assert_eq!(listed.matches("Eli5").count(), 1, "{listed}");
    }

    #[test]
    fn removed_file_card_answers_match_its_buttons() {
        let item = RulesReviewItem {
            id: "c1".into(),
            answers: vec![PullbackAction::ToolOnly, PullbackAction::Revert],
            content: RulesReviewContent::ToolEdit {
                card: wenlan_types::rulesync::PullbackCard {
                    id: "c1".into(),
                    files: vec![".claude/CLAUDE.md".into()],
                    diff: String::new(),
                    reason: "Removed".into(),
                    reason_code: Some(RulesSetupCode::RuleFileRemoved),
                    diff_codes: Vec::new(),
                    kind: PullbackKind::Conflict,
                    leaves_shared: Vec::new(),
                    empties_shared: Vec::new(),
                    changes_own_lines: Vec::new(),
                    only_in_its_tool: Vec::new(),
                    removed: Vec::new(),
                },
            },
        };
        assert_eq!(answer_label(&item, PullbackAction::Revert), "put-back");
        assert_eq!(
            answer_label(&item, PullbackAction::ToolOnly),
            "keep-removed"
        );
        assert!(matches!(
            ReviewAction::from_str("put-back", true),
            Ok(ReviewAction::Revert)
        ));
        assert!(matches!(
            ReviewAction::from_str("keep-removed", true),
            Ok(ReviewAction::ToolOnly)
        ));
        let listed = review_for_a_person(&RulesReviewList {
            items: vec![item],
            review_tools: BTreeMap::new(),
            ..RulesReviewList::default()
        });
        assert!(listed.contains("keep-removed | put-back"), "{listed}");
    }

    #[test]
    fn a_file_that_leaves_the_shared_rules_says_so_in_its_answers_and_question() {
        let card = wenlan_types::rulesync::PullbackCard {
            id: "c2".into(),
            files: vec![".claude/CLAUDE.md".into()],
            diff: String::new(),
            reason: "Kept for this tool. Share across tools?".into(),
            reason_code: Some(RulesSetupCode::ScopeEdit),
            diff_codes: Vec::new(),
            kind: PullbackKind::Scope,
            leaves_shared: vec![".claude/CLAUDE.md".into()],
            empties_shared: Vec::new(),
            changes_own_lines: Vec::new(),
            only_in_its_tool: Vec::new(),
            removed: Vec::new(),
        };
        let item = RulesReviewItem {
            id: "c2".into(),
            answers: vec![
                PullbackAction::ToolOnly,
                PullbackAction::AllTools,
                PullbackAction::Revert,
            ],
            content: RulesReviewContent::ToolEdit { card: card.clone() },
        };
        assert_eq!(
            answer_label(&item, PullbackAction::ToolOnly),
            "keep-own-version"
        );
        assert_eq!(answer_label(&item, PullbackAction::Revert), "put-back");
        assert_eq!(answer_label(&item, PullbackAction::AllTools), "all-tools");
        for word in ["keep-own-version", "tool-only"] {
            assert!(matches!(
                ReviewAction::from_str(word, true),
                Ok(ReviewAction::ToolOnly)
            ));
        }
        for word in ["put-back", "revert"] {
            assert!(matches!(
                ReviewAction::from_str(word, true),
                Ok(ReviewAction::Revert)
            ));
        }
        let target = review_target(&card, None, &BTreeMap::new());
        assert_eq!(target.leaving.as_deref(), Some(".claude/CLAUDE.md"));
        for (action, question) in [
            (
                PullbackAction::ToolOnly,
                "Keep Claude Code's own version of .claude/CLAUDE.md? Wenlan stops updating this file. Type y to go on:",
            ),
            (
                PullbackAction::Revert,
                "Put the shared rules back in .claude/CLAUDE.md? Type y to go on:",
            ),
        ] {
            let decision = PullbackDecision {
                id: "c2".into(),
                action,
                file: None,
            };
            let mut output = Vec::new();
            assert!(
                review_confirmation(&mut &b"y\n"[..], &mut output, &decision, &target, "plan")
                    .unwrap()
            );
            let output = String::from_utf8(output).unwrap();
            assert!(output.contains(question), "{output}");
        }
        let listed = review_for_a_person(&RulesReviewList {
            items: vec![item],
            review_tools: BTreeMap::new(),
            ..RulesReviewList::default()
        });
        assert!(
            listed.contains("keep-own-version | all-tools | put-back"),
            "{listed}"
        );
    }

    #[test]
    fn ux_skill_37_a_rule_plan_names_a_tool_that_keeps_its_own_version() {
        let plan = wenlan_types::personal_rules::PersonalRulePlan {
            id: "p1".into(),
            expires_at: 0,
            proposer: None,
            changes: Vec::new(),
            blocked_tools: Vec::new(),
            skipped_tools: Vec::new(),
            unmanaged_tools: Vec::new(),
            also_does: Vec::new(),
            needs_steps: false,
            kept_tools: vec!["claudecode".into()],
            page_merge: None,
            removes_heading: false,
            base_changed: false,
            base_conflict: false,
            told: None,
            applied: false,
            undo_code: None,
        };
        let shown = personal_rule_plan(&plan, crate::client::DEFAULT_HOST);
        assert!(
            shown.contains("Keeps its own version, not changed: Claude Code"),
            "{shown}"
        );
    }

    #[test]
    fn a_rule_plan_names_a_stuck_tool_with_its_reason_and_step() {
        let plan = wenlan_types::personal_rules::PersonalRulePlan {
            id: "p1".into(),
            expires_at: 0,
            proposer: None,
            changes: Vec::new(),
            blocked_tools: Vec::new(),
            skipped_tools: vec![wenlan_types::personal_rules::SkippedTool {
                tool: "codexcli".into(),
                reason: ".codex/AGENTS.md was removed outside Wenlan. Answer it with `wenlan rules review`.".into(),
                reason_code: None,
            }],
            unmanaged_tools: Vec::new(),
            also_does: Vec::new(),
            needs_steps: false,
            kept_tools: Vec::new(),
            page_merge: None,
            removes_heading: false,
            base_changed: false,
            base_conflict: false,
            told: None,
            applied: false,
            undo_code: None,
        };
        let shown = personal_rule_plan(&plan, crate::client::DEFAULT_HOST);
        assert!(
            shown.contains("Codex is not changed by this: it has something to review. Your other tools get the change.\n  .codex/AGENTS.md was removed outside Wenlan. Answer it with `wenlan rules review`.\n"),
            "{shown}"
        );
        let mut card = plan.clone();
        card.skipped_tools[0].reason =
            "It has a change waiting for review. Answer it with `wenlan rules review`.".into();
        let shown = personal_rule_plan(&card, crate::client::DEFAULT_HOST);
        assert!(
            shown.contains(
                "Your other tools get the change.\n  Codex: It has a change waiting for review."
            ),
            "{shown}"
        );
    }

    /// UX-SKILL-40: the card lists what Apply also does, and the person
    /// answers with or without those steps.
    #[test]
    fn ux_skill_40_plan_card_lists_also_does_and_both_answers() {
        use wenlan_types::personal_rules::{AlsoStep, AlsoStepKind, PersonalRulePlanChange};
        let step = |tool: &str, path: &str, name: &str| AlsoStep {
            tool: tool.into(),
            kind: AlsoStepKind::PutBackRemovedFile,
            line: format!("{name}: puts back {path} (it was removed outside Wenlan)"),
            reason: format!(
                "{path} was removed outside Wenlan. Answer it with `wenlan rules review`."
            ),
            reason_code: Some(RulesSetupCode::RuleFileRemoved),
            skipped_before: 0,
        };
        let plan = wenlan_types::personal_rules::PersonalRulePlan {
            id: "p1".into(),
            expires_at: 0,
            proposer: None,
            changes: vec![PersonalRulePlanChange {
                layer: wenlan_types::personal_rules::PersonalRuleLayer::Shared,
                before: String::new(),
                after: "Always run tests before a PR.\n".into(),
                diff: "+ Always run tests before a PR.\n".into(),
                affected_tools: ["claudecode", "codexcli", "cursor", "geminicli", "musecode"]
                    .map(String::from)
                    .to_vec(),
            }],
            blocked_tools: Vec::new(),
            skipped_tools: Vec::new(),
            also_does: vec![
                step("codexcli", ".codex/AGENTS.md", "Codex"),
                step("musecode", ".config/muse/AGENTS.md", "Muse Code"),
            ],
            needs_steps: false,
            unmanaged_tools: Vec::new(),
            kept_tools: Vec::new(),
            page_merge: None,
            removes_heading: false,
            base_changed: false,
            base_conflict: false,
            told: None,
            applied: false,
            undo_code: None,
        };
        let shown = personal_rule_plan(&plan, crate::client::DEFAULT_HOST);
        assert!(
            shown.ends_with(
                "\nshared\nAffected tools: Claude Code, Codex, Cursor, Gemini CLI, Muse Code\n+ Always run tests before a PR.\n\nAlso does:\n  Codex: puts back .codex/AGENTS.md (it was removed outside Wenlan)\n  Muse Code: puts back .config/muse/AGENTS.md (it was removed outside Wenlan)\n"
            ),
            "{shown}"
        );
        for (typed, expected) in [
            ("yes\n", Some(PlanAnswer::Yes)),
            ("without\n", Some(PlanAnswer::Without)),
            ("no\n", Some(PlanAnswer::No)),
            ("", None),
        ] {
            let mut output = Vec::new();
            let answer = person_rule_answer(
                &mut typed.as_bytes(),
                &mut output,
                "p1",
                PlanChoice::Confirm,
                true,
            )
            .unwrap();
            assert_eq!(answer, expected, "{typed:?}");
            assert_eq!(
                String::from_utf8(output).unwrap(),
                "Apply plan p1? Type yes to apply with the steps under \"Also does\", without to apply without them, no to turn it down, or press Enter to decide later: "
            );
        }
        // "Apply without these" lists those tools as today's plan would.
        let shown = skipped_tools_block(&plan.skipped_after(true));
        assert!(
            shown.starts_with("Codex and Muse Code are not changed by this: they have something to review. Your other tools get the change.\n"),
            "{shown}"
        );
        assert!(plan.skipped_after(false).is_empty());
    }

    #[test]
    fn heading_card_can_be_kept_from_the_terminal() {
        let mut output = Vec::new();
        assert_eq!(
            person_rule_answer(
                &mut &b"no\n"[..],
                &mut output,
                "p1",
                PlanChoice::DropHeading,
                false
            )
            .unwrap(),
            Some(PlanAnswer::No)
        );
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "Take out the heading? Type yes to take it out or no to keep it: "
        );
        let plan = wenlan_types::personal_rules::PersonalRulePlan {
            id: "p1".into(),
            expires_at: 0,
            proposer: Some("Wenlan pages".into()),
            changes: Vec::new(),
            blocked_tools: Vec::new(),
            skipped_tools: Vec::new(),
            unmanaged_tools: Vec::new(),
            also_does: Vec::new(),
            needs_steps: false,
            kept_tools: Vec::new(),
            page_merge: None,
            removes_heading: true,
            base_changed: false,
            base_conflict: false,
            told: None,
            applied: false,
            undo_code: None,
        };
        assert_eq!(plan_choice(&plan), PlanChoice::DropHeading);
        let listed = review_for_a_person(&RulesReviewList {
            items: vec![RulesReviewItem {
                id: "p1".into(),
                answers: Vec::new(),
                content: RulesReviewContent::PersonalPlan { plan },
            }],
            review_tools: BTreeMap::new(),
            ..RulesReviewList::default()
        });
        assert!(listed.contains("heading Wenlan added"), "{listed}");
        assert!(
            listed.contains(&format!("  {TO_REVIEW_COMMAND} p1\n")),
            "{listed}"
        );
        assert!(
            !listed.contains("\n  \n"),
            "an empty answers line: {listed}"
        );
    }

    #[test]
    fn rulesync_shared_edits_answer_requires_yes_or_no() {
        for (typed, expected) in [
            ("yes\n", Some(true)),
            ("NO\n", Some(false)),
            ("\n", None),
            ("y\n", None),
        ] {
            let mut output = Vec::new();
            assert_eq!(
                shared_edit_answer(&mut typed.as_bytes(), &mut output, "Design").unwrap(),
                expected
            );
            assert_eq!(
                String::from_utf8(output).unwrap(),
                "Send this edit to Design for review? Type yes to send, no to discard it (the next sync puts the approved lines back), or press Enter to decide later: "
            );
        }
    }

    #[test]
    fn rulesync_shared_edits_refuses_ai_or_pipes_before_request() {
        assert_eq!(
            require_shared_edit_confirmation(true, true, true)
                .unwrap_err()
                .to_string(),
            "Only you can confirm team or project rule edits. Run this from your own terminal outside an AI session."
        );
        assert_eq!(
            require_shared_edit_confirmation(false, false, true)
                .unwrap_err()
                .to_string(),
            "Only you can confirm team or project rule edits: run this in a terminal and type yes yourself. There is no flag or piped approval."
        );
        for (ai, stdin, stdout) in [
            (true, true, true),
            (false, false, true),
            (false, true, false),
        ] {
            let mut requested = false;
            assert!(after_shared_edit_gate(ai, stdin, stdout, || {
                requested = true;
                Ok(())
            })
            .is_err());
            assert!(!requested);
        }
    }

    #[test]
    fn rulesync_shared_edits_continues_after_stale_revision() {
        let decisions = [Err(crate::client::SharedEditStaleRevision.into()), Ok(())];
        let mut completed = 0;
        for decision in decisions {
            if shared_edit_decision_or_continue(decision)
                .unwrap()
                .is_none()
            {
                continue;
            }
            completed += 1;
        }
        assert_eq!(completed, 1);
        assert!(crate::client::shared_edit_stale_revision(
            &serde_json::json!({
                "code": wenlan_types::rulesync::SHARED_EDIT_STALE_REVISION_CODE,
                "error": "wording may change"
            })
            .to_string()
        ));
        assert!(!crate::client::shared_edit_stale_revision(
            &serde_json::json!({
                "error": wenlan_types::rulesync::SHARED_EDIT_STALE_REVISION_MESSAGE
            })
            .to_string()
        ));
        assert!(shared_edit_decision_or_continue::<()>(Err(anyhow::anyhow!(
            wenlan_types::rulesync::SHARED_EDIT_STALE_REVISION_MESSAGE
        )))
        .is_err());
        assert!(
            shared_edit_decision_or_continue::<()>(Err(anyhow::anyhow!("different failure")))
                .is_err()
        );
    }

    #[test]
    fn ux_cli_8_setup_share_previews_numbered_rules_and_uses_one_yes() {
        let plan = SharingPlan {
            plan_id: "rule-plan".into(),
            tools: vec![SharingTool {
                tool: "Codex".into(),
                rules: 1,
                ..Default::default()
            }],
            rules: vec![
                SharingRule {
                    number: 1,
                    line: "Run the release checklist.".into(),
                    tools: vec!["Claude Code".into()],
                    kept: false,
                },
                SharingRule {
                    number: 2,
                    line: "Review the logs.".into(),
                    tools: vec!["Claude Code".into()],
                    kept: true,
                },
            ],
            rule_stays: vec![
                SharingRuleStay {
                    tool: "Claude Code".into(),
                    line: Some("@./local.md".into()),
                    line_number: None,
                    reason: "Only Claude Code reads this import.".into(),
                },
                SharingRuleStay {
                    tool: "Claude Code".into(),
                    line: Some("Use CLAUDE.md here.".into()),
                    line_number: None,
                    reason: "This line names a tool-specific file.".into(),
                },
                SharingRuleStay {
                    tool: "Claude Code".into(),
                    line: None,
                    line_number: Some(12),
                    reason: "This line may hold a credential.".into(),
                },
            ],
            rule_notes: vec!["Remove the possible credential to review the other rules.".into()],
            ..Default::default()
        };
        let short = sharing_for_a_person(&plan, false, false);
        for details in [false, true] {
            let preview = sharing_for_a_person(&plan, details, false);
            assert!(preview.contains(&plan.rule_notes[0]), "{preview}");
        }
        assert!(short.contains("Codex: 1 rule"), "{short}");
        assert!(
            short.contains(
                "3 rule lines stay in their own tools (2 tool-only, 1 with possible credentials)."
            ),
            "{short}"
        );
        assert!(short.contains("1. Run the release checklist."), "{short}");
        assert!(!short.contains("Review the logs."), "{short}");
        let details = sharing_for_a_person(&plan, true, true);
        assert!(
            details.contains("1. Run the release checklist."),
            "{details}"
        );
        assert!(
            details.contains("2. Review the logs. [Claude Code, keep here]"),
            "{details}"
        );
        assert!(
            details.contains("Stays in Claude Code (line 12): a line that may hold a credential."),
            "{details}"
        );
        assert!(
            details.contains("wenlan rules share --confirm rule-plan --keep-rule 2"),
            "{details}"
        );
        assert!(wrap_setup_text(&details)
            .unwrap()
            .lines()
            .all(|line| line.len() < 80));

        let mut output = Vec::new();
        assert!(share_confirmation(&plan, &mut &b"y\ny\n"[..], &mut output).unwrap());
        assert_eq!(
            String::from_utf8(output)
                .unwrap()
                .matches("Type y to go on:")
                .count(),
            1
        );
    }

    #[test]
    fn ux_cli_8_setup_text_wraps_without_splitting_words() {
        let line = "Codex follows your 2 Claude Code rules and has your release-notes skill, 2 of your commands and 1 of your MCP servers.";
        let shown = wrap_setup_text(line).unwrap();
        assert_eq!(shown.split_whitespace().collect::<Vec<_>>().join(" "), line);
        assert!(
            shown
                .lines()
                .all(|line| console::measure_text_width(line) < 80),
            "{shown}"
        );
        assert!(wrap_setup_text(&"x".repeat(80)).is_err());
    }

    #[test]
    fn ux_skill_26_rules_share_short_preview_summarizes_distinct_stays() {
        let plan = SharingPlan {
            plan_id: "plan-id".into(),
            tools: vec![SharingTool {
                tool: "Codex".into(),
                skills: vec!["one".into(), "two".into()],
                commands: vec!["hello".into()],
                ..Default::default()
            }],
            stays: vec![
                SharingStay { tool: "Claude Code".into(), item: "subagent review".into(), reason: "The tools use different subagent formats. Not copied to Codex.".into() },
                SharingStay { tool: "Claude Code".into(), item: "subagent review".into(), reason: "The subagent's frontmatter is specific to its tool. Not copied to Cursor.".into() },
                SharingStay { tool: "Claude Code".into(), item: "command args".into(), reason: "'$' can introduce argument placeholders. The command stays in its originating tool. Not copied to Codex.".into() },
                SharingStay { tool: "Codex".into(), item: "MCP server docs".into(), reason: ".claude.json: MCP server docs conflicts with a separate entry.".into() },
            ],
            ..Default::default()
        };
        let text = sharing_for_a_person(&plan, false, false);
        assert!(text.contains("Codex: 2 skills, 1 command"), "{text}");
        assert!(!text.contains("  + skill one"), "{text}");
        assert!(text.contains("3 items stay in their own tool"), "{text}");
        assert!(
            text.contains("1 uses a format other tools can't read"),
            "{text}"
        );
        assert!(text.contains("1 uses $ placeholders"), "{text}");
        assert!(
            text.contains("1 has a conflicting item in another tool"),
            "{text}"
        );
        assert!(text.contains("Add --details to see every item."), "{text}");
        assert!(text.contains("Plan id: plan-id"), "{text}");
        let details = sharing_for_a_person(&plan, true, false);
        assert!(details.contains("  + skill one"), "{details}");
        assert_eq!(
            details
                .matches("Stays in Claude Code: subagent review:")
                .count(),
            1,
            "{details}"
        );
        assert!(details.contains("not copied to Codex, Cursor"), "{details}");
        assert!(!details.contains("Add --details"), "{details}");
    }

    #[test]
    fn rules_status_uses_singular_and_plural_counts() {
        use wenlan_types::rulesync::{RulesSetupTool, RulesToolCounts, RulesToolStatus};
        let status = RulesSetupStatus {
            enabled: true,
            tools: vec![
                RulesToolStatus {
                    tool: RulesSetupTool {
                        id: "one".into(),
                        name: "One".into(),
                    },
                    state: RulesToolState::UpToDate,
                    counts: RulesToolCounts {
                        rules: 1,
                        skills: 1,
                        commands: 1,
                        subagents: 1,
                        mcp: 1,
                    },
                    reason_code: None,
                },
                RulesToolStatus {
                    tool: RulesSetupTool {
                        id: "two".into(),
                        name: "Two".into(),
                    },
                    state: RulesToolState::UpToDate,
                    counts: RulesToolCounts {
                        rules: 2,
                        skills: 2,
                        commands: 2,
                        subagents: 2,
                        mcp: 2,
                    },
                    reason_code: None,
                },
            ],
            ..Default::default()
        };
        let output = status_for_a_person(&status, &[]);
        assert!(
            output.contains("1 rule, 1 skill, 1 command, 1 subagent, 1 MCP server"),
            "{output}"
        );
        assert!(
            output.contains("2 rules, 2 skills, 2 commands, 2 subagents, 2 MCP servers"),
            "{output}"
        );
        // A tool that keeps its own version says so instead of its counts.
        let mut status = status;
        status.tools[1].tool = RulesSetupTool {
            id: "claude-code".into(),
            name: "Claude Code".into(),
        };
        status.tools[1].reason_code = Some(RulesSetupCode::RuleFileOwnVersion);
        let own = status_for_a_person(&status, &[]);
        assert!(
            own.contains("Claude Code — keeps its own version — Wenlan doesn't update .claude/CLAUDE.md. Run `wenlan rules use-shared-again claude-code` to use the shared rules again."),
            "{own}"
        );
        assert!(!own.contains("2 rules"), "{own}");
        // A tool that needs review says why, as the web app does.
        status.tools[1].state = RulesToolState::NeedsReview;
        status.tools[1].reason_code = Some(RulesSetupCode::ToolEditWaiting);
        let why = status_for_a_person(&status, &[]);
        assert!(
            why.contains("needs review — 2 rules")
                && why.contains("\n  An edit you made in this tool waits for your answer.\n"),
            "{why}"
        );
    }

    #[test]
    fn rulesync_review_displays_the_selected_plan_before_asking_for_yes() {
        let all_tools = "Create directory .codex/prompts with permissions 0700\n\
            Create .codex/prompts/check.md with permissions 0600\n\
            Replace .cursor/commands/check.md with permissions 0644\n\
            Remove .config/opencode/commands/check.md with permissions 0640\n\
            Skip Gemini CLI. Gemini CLI uses its own native TOML command format.\n";
        let tool_only = "Keep the existing edit in Claude Code.\n\
            Skip Codex CLI. This review is for Claude Code only.\n";
        let source_only = "All-tools stays with its tool (Claude Code).\n\
            Skip Codex CLI. Left unmanaged: '$' can introduce argument placeholders. The command stays in its originating tool.\n";
        for (action, preview) in [
            (PullbackAction::AllTools, all_tools),
            (PullbackAction::ToolOnly, tool_only),
            (PullbackAction::AllTools, source_only),
        ] {
            let decision = PullbackDecision {
                id: "proposal".into(),
                action,
                file: Some(".claude/commands/check.md".into()),
            };
            let target = ReviewTarget {
                file: ".claude/commands/check.md".into(),
                tool: "Claude Code".into(),
                removed: false,
                leaving: None,
            };
            let mut output = Vec::new();
            assert!(review_confirmation(
                &mut &b"yes\n"[..],
                &mut output,
                &decision,
                &target,
                preview
            )
            .unwrap());
            let output = String::from_utf8(output).unwrap();
            let (before, _) = output.split_once("Type y to go on:").unwrap();
            assert!(before.contains(preview), "{before}");
            let question = before.lines().last().unwrap();
            assert!(question.contains(".claude/commands/check.md"), "{question}");
            assert!(question.contains("Claude Code"), "{question}");
        }
    }

    #[test]
    fn a_committed_bring_in_with_a_failed_sync_reads_as_a_note_not_a_block() {
        let mut report = RulesSyncReport {
            written: Vec::new(),
            blocked: Vec::new(),
            blocked_codes: Vec::new(),
            notice_codes: Vec::new(),
            kept_in_place: Vec::new(),
            proposals: Vec::new(),
            message: "Brought in your rules".into(),
            bring_in_undo_id: None,
            left_as_edited: Vec::new(),
            team: Vec::new(),
        };
        report.block(
            RulesSetupCode::AdoptedSyncPending,
            "Your rules were brought in, but the tool files couldn't be updated yet.",
        );
        assert!(report.adopted_sync_pending().is_some());
        let text = report_for_a_person(&report, false, &[]);
        assert!(!text.contains("Blocked"), "{text}");
        assert!(
            text.contains(
                "Your rules were brought in, but the tool files couldn't be updated yet. The next background check tries again"
            ),
            "{text}"
        );
    }

    #[test]
    fn a_bring_in_note_with_a_word_too_long_to_wrap_still_prints() {
        let path = format!("/Users/someone/{}/AGENTS.md", "deep".repeat(30));
        let text = adopt_note_text(&format!("The tool files couldn't be updated: {path}"));
        assert!(text.contains(&path), "{text}");
        assert!(text.contains("`wenlan rules sync` tries now"), "{text}");
    }

    #[test]
    fn ux_cli_11_review_confirm_names_the_file_and_the_tool() {
        let mut tools = BTreeMap::new();
        tools.insert(
            ".claude/CLAUDE.md".to_string(),
            RulesSetupTool {
                id: "claude-code".into(),
                name: "Claude Code".into(),
            },
        );
        let card = PullbackCard {
            id: "c1".into(),
            files: vec![".claude/CLAUDE.md".into()],
            diff: String::new(),
            reason: String::new(),
            reason_code: None,
            diff_codes: Vec::new(),
            kind: PullbackKind::Scope,
            leaves_shared: Vec::new(),
            empties_shared: Vec::new(),
            changes_own_lines: Vec::new(),
            only_in_its_tool: Vec::new(),
            removed: Vec::new(),
        };
        let target = review_target(&card, None, &tools);
        let ask = |action, target: &ReviewTarget| {
            let decision = PullbackDecision {
                id: "c1".into(),
                action,
                file: None,
            };
            let mut output = Vec::new();
            review_confirmation(&mut &b"no\n"[..], &mut output, &decision, target, "").unwrap();
            String::from_utf8(output).unwrap()
        };
        assert!(ask(PullbackAction::ToolOnly, &target)
            .contains("Keep the change in .claude/CLAUDE.md for Claude Code only?"));
        assert!(ask(PullbackAction::AllTools, &target).contains(
            "Use the change in .claude/CLAUDE.md from Claude Code in all compatible tools?"
        ));
        let removed = review_target(
            &PullbackCard {
                reason_code: Some(RulesSetupCode::RuleFileRemoved),
                kind: PullbackKind::Conflict,
                ..card.clone()
            },
            None,
            &tools,
        );
        assert!(ask(PullbackAction::Revert, &removed)
            .contains("Put .claude/CLAUDE.md back for Claude Code?"));
        assert!(ask(PullbackAction::ToolOnly, &removed)
            .contains("Keep .claude/CLAUDE.md removed for Claude Code only?"));
        // A file the list names no tool for still gets a question.
        let unknown = review_target(&card, None, &BTreeMap::new());
        assert_eq!(unknown.tool, "this tool");
    }

    fn waiting(id: &str) -> RulesReviewItem {
        RulesReviewItem {
            id: id.into(),
            answers: Vec::new(),
            content: RulesReviewContent::ToolEdit {
                card: PullbackCard {
                    id: id.into(),
                    files: Vec::new(),
                    diff: String::new(),
                    reason: String::new(),
                    reason_code: None,
                    diff_codes: Vec::new(),
                    kind: PullbackKind::Scope,
                    leaves_shared: Vec::new(),
                    empties_shared: Vec::new(),
                    changes_own_lines: Vec::new(),
                    only_in_its_tool: Vec::new(),
                    removed: Vec::new(),
                },
            },
        }
    }

    #[test]
    fn ux_cli_11_review_takes_the_start_of_an_id() {
        let items = || vec![waiting("a1b2c3"), waiting("a1ff00"), waiting("d4e5")];
        assert_eq!(review_item(items(), "d4").unwrap().id, "d4e5");
        assert_eq!(review_item(items(), "a1b2c3").unwrap().id, "a1b2c3");
        assert_eq!(
            review_item(items(), "a1").unwrap_err().to_string(),
            "More than one item starts with a1: a1b2c3, a1ff00. Type more of the ID."
        );
        assert_eq!(
            review_item(items(), "zz").unwrap_err().to_string(),
            format!(
                "Nothing waiting for review has the ID zz. Run `{TO_REVIEW_COMMAND}` to see what is waiting."
            )
        );
        assert!(review_item(items(), "").is_err());
    }

    #[test]
    fn ux_cli_11_status_lists_the_tools_that_get_rules_on_request() {
        let status = RulesSetupStatus {
            enabled: true,
            ..Default::default()
        };
        let cursor = ToolRulesDelivery {
            id: "cursor".into(),
            display_name: "Cursor".into(),
            connected: true,
            method: wenlan_types::skills::RulesDeliveryMethod::Mcp,
            path: None,
            state: RulesDeliveryState::OnRequest,
            blocked_reason: None,
            delivered_at: None,
            rule_count: 0,
        };
        let text = status_for_a_person(&status, &[cursor]);
        assert!(
            text.contains(
                "Cursor — on request — no file is written; it gets your rules when it asks Wenlan\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn ux_cli_11_status_lists_a_tool_with_its_own_row_once() {
        let status = RulesSetupStatus {
            enabled: true,
            tools: vec![wenlan_types::rulesync::RulesToolStatus {
                tool: RulesSetupTool {
                    id: "cursor".into(),
                    name: "Cursor".into(),
                },
                state: RulesToolState::UpToDate,
                counts: Default::default(),
                reason_code: None,
            }],
            ..Default::default()
        };
        let cursor = ToolRulesDelivery {
            id: "cursor".into(),
            display_name: "Cursor".into(),
            connected: true,
            method: wenlan_types::skills::RulesDeliveryMethod::Mcp,
            path: None,
            state: RulesDeliveryState::OnRequest,
            blocked_reason: None,
            delivered_at: None,
            rule_count: 0,
        };
        let text = status_for_a_person(&status, &[cursor]);
        assert_eq!(text.matches("Cursor —").count(), 1, "{text}");
        assert!(text.contains("Cursor — up to date"), "{text}");
    }

    #[test]
    fn ux_cli_11_review_shows_a_waiting_plan_instead_of_answering_it() {
        let plan = wenlan_types::personal_rules::PersonalRulePlan {
            id: "p1".into(),
            expires_at: 0,
            proposer: None,
            changes: Vec::new(),
            blocked_tools: Vec::new(),
            skipped_tools: Vec::new(),
            unmanaged_tools: Vec::new(),
            also_does: Vec::new(),
            needs_steps: false,
            kept_tools: Vec::new(),
            page_merge: None,
            removes_heading: false,
            base_changed: false,
            base_conflict: false,
            told: None,
            applied: false,
            undo_code: None,
        };
        let item = || RulesReviewItem {
            id: "p1".into(),
            answers: Vec::new(),
            content: RulesReviewContent::PersonalPlan { plan: plan.clone() },
        };
        assert!(matches!(
            review_step(item(), None, None).unwrap(),
            ReviewStep::Plan(shown) if shown == plan
        ));
        assert_eq!(
            review_step(item(), Some(PullbackAction::AllTools), None)
                .unwrap_err()
                .to_string(),
            format!("Run `{TO_REVIEW_COMMAND} p1` and type yes or no when asked.")
        );
    }

    /// UX-SKILL-10: a rule line a tool added is shared with every tool by
    /// itself; the list names it with one-step Undo, and its ID finds it.
    #[test]
    fn ux_skill_10_a_rule_line_shared_by_itself_is_listed_with_its_undo() {
        let review = RulesReviewList {
            shared_lines: vec![wenlan_types::rulesync::RuleLinesSharedLine {
                id: "sent:rule:abc".into(),
                tool: "Claude Code".into(),
                tools: vec!["Codex".into(), "Cursor".into()],
                waiting: Vec::new(),
                lines: vec!["- Use pnpm, not npm.".into()],
                at: 0,
            }],
            ..RulesReviewList::default()
        };
        assert_eq!(
            review_for_a_person(&review),
            "Nothing to review.\n\nShared with all your tools\n  \u{201c}Use pnpm, not npm.\u{201d}, added in Claude Code, now also in Codex and Cursor.  Undo: wenlan rules review sent:rule:abc\n"
        );
        assert_eq!(
            shared_line(&review, "sent:rule:a").unwrap().tool,
            "Claude Code"
        );
        assert!(shared_line(&review, "").is_none());
        assert!(sent_line(&review, "sent:rule:a").is_none());
        // Only the person undoes: the CLI asks once before it does.
        assert_eq!(
            shared_undo_question(shared_line(&review, "sent:rule:a").unwrap()),
            "Take \u{201c}Use pnpm, not npm.\u{201d} out of every tool, Claude Code included?"
        );
    }

    fn shared_line_named(waiting: &str) -> wenlan_types::rulesync::RuleLinesSharedLine {
        wenlan_types::rulesync::RuleLinesSharedLine {
            id: "sent:rule:abc".into(),
            tool: "Claude Code".into(),
            tools: vec!["Codex".into()],
            waiting: vec![waiting.into()],
            lines: vec!["- Use pnpm.".into()],
            at: 0,
        }
    }

    /// UX-SKILL-10: a tool whose rules file has an edit waiting for review was
    /// not written, so the list and Undo name it instead of claiming it.
    #[test]
    fn ux_skill_10_shared_lines_name_the_tools_that_were_skipped() {
        let review = RulesReviewList {
            shared_lines: vec![wenlan_types::rulesync::RuleLinesSharedLine {
                id: "sent:rule:abc".into(),
                tool: "Claude Code".into(),
                tools: vec!["Codex".into()],
                waiting: vec!["Gemini CLI".into(), "OpenCode".into()],
                lines: vec!["- Use pnpm, not npm.".into()],
                at: 0,
            }],
            ..RulesReviewList::default()
        };
        assert_eq!(
            review_for_a_person(&review),
            "Nothing to review.\n\nShared with all your tools\n  \u{201c}Use pnpm, not npm.\u{201d}, added in Claude Code, now also in Codex. Waiting for review in Gemini CLI and OpenCode.  Undo: wenlan rules review sent:rule:abc\n"
        );
        let taken = |tools: &[&str], waiting: &[&str]| wenlan_types::rulesync::SkillUpdateTaken {
            name: "Use pnpm, not npm.".into(),
            to: "Codex".into(),
            tools: tools.iter().map(|tool| (*tool).to_owned()).collect(),
            waiting: waiting.iter().map(|tool| (*tool).to_owned()).collect(),
        };
        assert_eq!(
            shared_undone(&taken(&["Claude Code"], &[])),
            "Took \u{201c}Use pnpm, not npm.\u{201d} out of the rules of every tool, Codex included. Add it again in a tool to share it again.\n"
        );
        assert_eq!(
            shared_undone(&taken(&["Gemini CLI"], &["Claude Code", "OpenCode"])),
            format!("Took \u{201c}Use pnpm, not npm.\u{201d} out of Codex and Gemini CLI. Claude Code and OpenCode have an edit waiting for review, so the line is still there until that edit is answered. Run `{TO_REVIEW_COMMAND}` to see it.\n")
        );
        assert!(shared_undone(&taken(&[], &["Codex"])).starts_with(
            "Took \u{201c}Use pnpm, not npm.\u{201d} out of the shared rules. Codex has an edit waiting"
        ));
        let mut waiting = shared_line_named("Gemini CLI");
        assert_eq!(
            shared_undo_question(&waiting),
            "Take \u{201c}Use pnpm.\u{201d} out of your tools, Claude Code included? Gemini CLI still keeps it until the edit waiting for review there is answered."
        );
        waiting.waiting.clear();
        assert!(shared_undo_question(&waiting).contains("every tool, Claude Code included?"));
        assert!(is_full_shared_id("sent:rule:dbd32f235a31"));
        assert!(!is_full_shared_id("sent:rule:dbd"));
        assert!(!is_full_shared_id("sent:rule:zzzzzzzzzzzz"));
        let listed = RulesReviewList {
            shared_lines: vec![wenlan_types::rulesync::RuleLinesSharedLine {
                id: "sent:rule:dbd32f235a31".into(),
                tool: "Codex".into(),
                tools: vec![],
                waiting: vec![],
                lines: vec!["- x".into()],
                at: 0,
            }],
            ..RulesReviewList::default()
        };
        assert!(!unlisted_shared_id(&listed, "sent:rule:dbd32f235a31"));
        // Not listed: the daemon, not the terminal, says why.
        assert!(unlisted_shared_id(
            &RulesReviewList::default(),
            "sent:rule:dbd32f235a31"
        ));
        // A typo or a short start keeps the usual message.
        assert!(!unlisted_shared_id(
            &RulesReviewList::default(),
            "sent:rule:dbd"
        ));
    }

    /// An extra answer word after a shared-lines ID gets the usage, not "no such ID".
    #[test]
    fn ux_skill_10_an_answer_word_after_a_shared_lines_id_gets_the_usage() {
        let review = RulesReviewList {
            shared_lines: vec![wenlan_types::rulesync::RuleLinesSharedLine {
                id: "sent:rule:dbd32f235a31".into(),
                tool: "Claude Code".into(),
                tools: vec!["Codex".into()],
                waiting: Vec::new(),
                lines: vec!["- Use pnpm.".into()],
                at: 0,
            }],
            ..RulesReviewList::default()
        };
        for id in [
            "sent:rule:dbd32f235a31",
            "sent:rule:dbd",
            "sent:rule:ffffffffffff",
        ] {
            let result = refuse_answer_for_shared_lines(&review, id);
            if id == "sent:rule:dbd" {
                // A short start of a listed ID is found, as without a word.
                let error = result.unwrap_err().to_string();
                assert!(error.contains("sent:rule:dbd32f235a31"), "{error}");
                continue;
            }
            let error = result.unwrap_err().to_string();
            assert!(
                error.contains(&format!("To undo, run: {TO_REVIEW_COMMAND} {id}"))
                    && !error.contains("exist"),
                "{error}"
            );
        }
        assert!(refuse_answer_for_shared_lines(&review, "update:abc").is_ok());
    }

    /// A start of an ID that names a sent edit and shared lines is refused,
    /// not guessed.
    #[test]
    fn ux_skill_10_a_short_id_naming_two_kinds_of_line_is_ambiguous() {
        let review = RulesReviewList {
            shared_lines: vec![wenlan_types::rulesync::RuleLinesSharedLine {
                id: "sent:rule:abc".into(),
                tool: "Claude Code".into(),
                tools: vec!["Codex".into()],
                waiting: Vec::new(),
                lines: vec!["- Use pnpm.".into()],
                at: 0,
            }],
            sent: vec![wenlan_types::rulesync::ToolChangeSentLine {
                id: "sent:skill:xyz".into(),
                undo_code: None,
                name: "check".into(),
                tool: "Codex".into(),
                tools: vec!["Cursor".into()],
                from_ai_tool: false,
                from_library: false,
                added: false,
                answer: None,
                changes: None,
                all_changes: Vec::new(),
                earlier: false,
                other_files: Vec::new(),
                left_out: None,
                at: 0,
            }],
            ..RulesReviewList::default()
        };
        let error = refuse_mixed_id(&review, "sent:").unwrap_err().to_string();
        assert!(
            error.contains("More than one item starts with sent:")
                && error.contains("sent:rule:abc")
                && error.contains("sent:skill:xyz")
                && error.contains("Type more of the ID."),
            "{error}"
        );
        assert!(refuse_mixed_id(&review, "sent:rule:").is_ok());
        assert!(refuse_mixed_id(&review, "sent:rule:abc").is_ok());
    }

    /// UX-SKILL-43: an update Wenlan took is a line with its undo, not an
    /// item to review, and its ID finds it.
    #[test]
    fn ux_skill_43_an_update_taken_by_itself_is_listed_with_its_undo() {
        let review = RulesReviewList {
            updated: vec![wenlan_types::rulesync::SkillUpdatedLine {
                id: "update:abc".into(),
                name: "acpx".into(),
                from: Some("0.14.0".into()),
                to: "0.15.0".into(),
                tools: vec!["Claude Code".into(), "Codex".into()],
                at: 0,
            }],
            ..RulesReviewList::default()
        };
        assert_eq!(
            review_for_a_person(&review),
            "Nothing to review.\n\nUpdated by itself\n  acpx from 0.14.0 to 0.15.0 in 2 tools.  Undo: wenlan rules review update:abc\n"
        );
        assert_eq!(updated_line(&review, "update:a").unwrap().name, "acpx");
        assert!(updated_line(&review, "").is_none());
        assert!(updated_line(&review, "other").is_none());
    }

    /// UX-ASK-5: a sent skill edit shows its old and new words, and names a
    /// tool that keeps its own version.
    #[test]
    fn ux_ask_5_a_sent_skill_edit_shows_the_old_and_new_words() {
        use wenlan_types::rulesync::{LeftOutReason, ToolChangeSentLine, ToolLeftOut};
        let left = |tool: &str, why| ToolLeftOut {
            tool: tool.into(),
            why,
        };
        let line = ToolChangeSentLine {
            id: "sent:skill:abc".into(),
            undo_code: None,
            name: "eli5".into(),
            tool: "Claude Code".into(),
            tools: vec!["Codex".into()],
            from_ai_tool: false,
            from_library: false,
            added: false,
            answer: None,
            changes: wenlan_types::text_change::text_changes(
                "Use one drawing. Keep it short.",
                "Use two drawings. Keep it short.",
            ),
            all_changes: Vec::new(),
            earlier: false,
            other_files: vec!["notes.md".into()],
            left_out: Some(vec![
                left("Cursor", LeftOutReason::OwnVersion),
                left("Gemini CLI", LeftOutReason::NotThere),
            ]),
            at: 0,
        };
        assert_eq!(
            sent_words(&line),
            "    - Use one drawing.\n    + Use two drawings.\n    Also changed: notes.md\n    Cursor keeps its own version.\n"
        );
        // Three tools' old wordings of one line are all named.
        let befores = ["Say 80 words.", "Say 90 words.", "Say 100 words."].map(String::from);
        let (changes, all_changes) =
            wenlan_types::text_change::changes_from_each(&befores, "Say 120 words.", 30);
        let many = ToolChangeSentLine {
            changes,
            all_changes,
            other_files: Vec::new(),
            left_out: None,
            earlier: true,
            ..line
        };
        let said = sent_words(&many);
        for old in befores {
            assert!(said.contains(&format!("    - {old}\n")), "{said}");
        }
        assert_eq!(said.matches("+ Say 120 words.").count(), 1, "{said}");
        assert!(!said.contains("more change"), "{said}");
        let review = RulesReviewList {
            sent: vec![many],
            ..RulesReviewList::default()
        };
        assert!(review_for_a_person(&review)
            .contains("eli5, an earlier change from Claude Code, still in Codex.  Undo:"));
    }

    /// UX-SKILL-44: an edit Wenlan sent to the other tools is a line with
    /// its undo, and its ID finds it.
    #[test]
    fn ux_skill_44_an_edit_sent_to_the_other_tools_is_listed_with_its_undo() {
        let review = RulesReviewList {
            sent: vec![wenlan_types::rulesync::ToolChangeSentLine {
                id: "sent:abc".into(),
                undo_code: None,
                name: "standup".into(),
                tool: "Claude Code".into(),
                tools: vec!["Codex".into(), "Cursor".into(), "OpenCode".into()],
                from_ai_tool: false,
                from_library: false,
                added: false,
                answer: None,
                changes: None,
                all_changes: Vec::new(),
                earlier: false,
                other_files: Vec::new(),
                left_out: None,
                at: 0,
            }],
            ..RulesReviewList::default()
        };
        assert_eq!(
            review_for_a_person(&review),
            "Nothing to review.\n\nSent to your other tools\n  standup, changed in Claude Code, now also in Codex, Cursor and OpenCode.  Undo: wenlan rules review sent:abc\n"
        );
        assert_eq!(sent_line(&review, "sent:a").unwrap().name, "standup");
        assert!(sent_line(&review, "").is_none());
        // A full ID finds its own line when a longer one is listed first.
        let mut two = review.clone();
        two.sent.insert(
            0,
            wenlan_types::rulesync::ToolChangeSentLine {
                id: "sent:abc-zh".into(),
                undo_code: None,
                name: "standup-zh".into(),
                ..review.sent[0].clone()
            },
        );
        assert_eq!(sent_line(&two, "sent:abc").unwrap().name, "standup");
        assert!(sent_line(&two, "sent:a").is_none());
        assert!(updated_line(&review, "sent:a").is_none());
        let mut ai = review.clone();
        ai.sent[0].from_ai_tool = true;
        ai.sent[0].added = true;
        assert!(sent_for_a_person(&ai)
            .contains("standup, added by an AI tool, now in Codex, Cursor and OpenCode."));
        ai.sent[0].from_library = true;
        assert!(sent_for_a_person(&ai)
            .contains("standup, added on your other computer, now in Codex, Cursor and OpenCode."));
        ai.sent[0].added = false;
        assert_eq!(sent_undo_question(&ai.sent[0]), "Put standup back to the text from before your other computer changed it, in Codex, Cursor and OpenCode? Your other computers get that text too. Wenlan will ask again if the same text is saved.");
        (ai.sent[0].added, ai.sent[0].from_library) = (true, false);
        let line = &ai.sent[0];
        assert_eq!(sent_undo_question(line), "Remove standup from Codex, Cursor and OpenCode and from Wenlan? An AI tool added it. Wenlan will ask again if the same text is saved.");
        let undone = wenlan_types::rulesync::SkillUpdateTaken {
            name: "standup".into(),
            to: String::new(),
            tools: line.tools.clone(),
            waiting: vec![],
        };
        assert_eq!(
            sent_undone(line, &undone),
            "standup is removed from Codex, Cursor and OpenCode and from Wenlan.\n"
        );
        ai.sent[0].added = false;
        assert!(sent_for_a_person(&ai)
            .contains("standup, changed by an AI tool, now in Codex, Cursor and OpenCode."));
        assert!(sent_undo_question(&ai.sent[0])
            .starts_with("Put standup back to the text from before an AI tool changed it"));
        assert_eq!(
            sent_undone(&ai.sent[0], &undone),
            "standup is back to the earlier text in Codex, Cursor and OpenCode.\n"
        );
        // One the person accepted: the same words here and in `wenlan undo`.
        ai.sent[0].answer = Some("added".into());
        assert_eq!(
            sent_undo_question(&ai.sent[0]),
            "Remove standup from Codex, Cursor and OpenCode and bring back the suggestion?"
        );
        assert_eq!(
            sent_undone(&ai.sent[0], &undone),
            "standup is waiting again.\n"
        );
        assert_eq!(tool_names(&["Codex".into()]), "Codex");
        let mut dismissed = review.clone();
        dismissed.sent[0].answer = Some("dismissed".into());
        assert!(sent_for_a_person(&dismissed)
            .contains("standup left out.  Undo: wenlan rules review sent:abc"));
        for (answer, words) in [("accepted", "updated in"), ("added", "added to")] {
            dismissed.sent[0].answer = Some(answer.into());
            assert!(sent_for_a_person(&dismissed).contains(&format!(
                "standup {words} Codex, Cursor and OpenCode.  Undo: wenlan rules review sent:abc"
            )));
            assert!(
                sent_undo_question(&dismissed.sent[0]).ends_with("and bring back the suggestion?")
            );
        }
    }

    /// UX-SKILL-46: a skill deleted by hand in one tool is told once, with how
    /// to put it back.
    #[test]
    fn ux_skill_46_a_skill_deleted_by_hand_is_listed_with_how_to_put_it_back() {
        let review = RulesReviewList {
            removed: vec![wenlan_types::rulesync::SkillRemovedLine {
                id: "removed:by-hand:1".into(),
                name: "forget".into(),
                tools: vec!["Codex".into()],
                folders: Vec::new(),
                at: 0,
                recovery_pending: false,
                by_hand: true,
            }],
            ..RulesReviewList::default()
        };
        assert!(review_for_a_person(&review).contains(
            "  forget deleted in Codex, so Wenlan leaves it out there.  \
             Put it back: wenlan rules review removed:by-hand:1\n"
        ));
    }

    /// UX-SKILL-42: a skill the person removed is a line with its undo, and
    /// its ID finds it.
    #[test]
    fn ux_skill_42_a_removed_skill_is_listed_with_its_undo() {
        let line = |id: &str, tools: &[&str], recovery_pending: bool| {
            wenlan_types::rulesync::SkillRemovedLine {
                id: id.into(),
                name: "forget".into(),
                tools: tools.iter().map(|tool| tool.to_string()).collect(),
                folders: Vec::new(),
                at: 0,
                recovery_pending,
                by_hand: false,
            }
        };
        let mut first = line("removed:skill:2-b", &["Muse Code"], false);
        first.folders = vec![
            "/home/me/.agents/skills/forget".into(),
            "/home/me/.codex/skills/forget".into(),
        ];
        let mut recovery = line("removed:skill:3-c", &["Codex"], true);
        recovery.folders = vec!["/home/me/.agents/skills/forget".into()];
        let review = RulesReviewList {
            removed: vec![first, line("removed:skill:1-a", &[], false), recovery],
            ..RulesReviewList::default()
        };
        assert_eq!(
            review_for_a_person(&review),
            "Nothing to review.\n\nRemoved by you\n\
             \x20 forget removed from Muse Code.  Undo: wenlan rules review removed:skill:2-b\n\
             \x20\x20\x20\x20/home/me/.agents/skills/forget\n\
             \x20\x20\x20\x20/home/me/.codex/skills/forget\n\
             \x20 forget removed from Wenlan.  Undo: wenlan rules review removed:skill:1-a\n\
             \x20 forget removal needs recovery; your files are preserved.  Retry Undo: wenlan rules review removed:skill:3-c\n\
             \x20\x20\x20\x20/home/me/.agents/skills/forget\n"
        );
        assert_eq!(
            removed_line(&review, "removed:skill:2").unwrap().id,
            "removed:skill:2-b"
        );
        assert!(
            removed_line(&review, "removed:skill:").is_none(),
            "two share the start"
        );
        assert!(removed_line(&review, "").is_none());
        assert!(sent_line(&review, "removed:skill:2").is_none());
    }

    /// UX-SKILL-41: one question, and the files as a short list.
    #[test]
    fn ux_skill_41_a_skill_update_asks_one_question() {
        use wenlan_types::rulesync::{
            AdoptedSkillUpdate, SkillUpdateChange, SkillUpdateFile, SkillUpdatePlan, SkillUpstream,
        };
        let update = |can_update| RulesReviewItem {
            id: "update:1".into(),
            answers: vec![PullbackAction::Dismiss],
            content: RulesReviewContent::SkillUpdate {
                update: AdoptedSkillUpdate {
                    name: "notes".into(),
                    upstream: SkillUpstream::GitHub {
                        repository: "someone/skills".into(),
                        directory: "notes".into(),
                        revision: None,
                        checkout: None,
                    },
                    status: SkillUpdateStatus::Available {
                        revision: "89abcdef0123456789abcdef0123456789abcdef".into(),
                        content: None,
                    },
                },
                can_update,
            },
        };
        assert!(matches!(
            review_step(update(true), None, None).unwrap(),
            ReviewStep::Update(id) if id == "update:1"
        ));
        assert!(matches!(
            review_step(update(true), Some(PullbackAction::Dismiss), None).unwrap(),
            ReviewStep::Answer(_, PullbackAction::Dismiss)
        ));
        // A version Wenlan cannot download can only be skipped.
        assert!(review_step(update(false), None, None).is_err());
        let listed = review_for_a_person(&RulesReviewList {
            items: vec![update(true)],
            ..Default::default()
        });
        assert!(
            listed.contains("New version of notes (89abcde)\n  To update: wenlan rules review update:1\n  skip\n"),
            "{listed}"
        );

        let mut plan = SkillUpdatePlan {
            id: "update:1".into(),
            token: "t".into(),
            name: "acpx".into(),
            from: Some("0.22.0".into()),
            to: "0.23.0".into(),
            tools: vec!["Claude Code".into(), "Codex".into()],
            files: vec![
                SkillUpdateFile {
                    path: "SKILL.md".into(),
                    change: SkillUpdateChange::Changed,
                    runs: false,
                    diff: Some("-old\n+new\n".into()),
                },
                SkillUpdateFile {
                    path: "scripts/run.sh".into(),
                    change: SkillUpdateChange::Added,
                    runs: true,
                    diff: None,
                },
            ],
        };
        assert_eq!(
            skill_update_question(&plan),
            "Update acpx from 0.22.0 to 0.23.0 in 2 tools?"
        );
        assert_eq!(
            skill_update_changes(&plan),
            "~ SKILL.md\n+ scripts/run.sh  (can run)\nTools: Claude Code, Codex\n"
        );
        plan.from = None;
        plan.tools.truncate(1);
        assert_eq!(
            skill_update_question(&plan),
            "Update acpx to 0.23.0 in Claude Code?"
        );
    }

    #[test]
    fn ux_cli_11_review_without_an_answer_lists_the_answers() {
        let item = RulesReviewItem {
            answers: vec![PullbackAction::ToolOnly, PullbackAction::AllTools],
            ..waiting("c1")
        };
        let answers = item_answers(&item);
        assert!(!answers.is_empty());
        assert_eq!(
            review_step(item.clone(), None, None)
                .unwrap_err()
                .to_string(),
            format!("Answer it with `{TO_REVIEW_COMMAND} c1 <answer>`: {answers}.")
        );
        assert!(matches!(
            review_step(item, Some(PullbackAction::ToolOnly), None).unwrap(),
            ReviewStep::Answer(found, PullbackAction::ToolOnly) if found.id == "c1"
        ));
    }

    #[test]
    fn ux_cli_11_review_says_when_nothing_can_be_answered() {
        let blocked = RulesReviewItem {
            id: "settings:blocked".into(),
            answers: Vec::new(),
            content: RulesReviewContent::Settings {
                plan: wenlan_types::rulesync_settings::SettingsPlan {
                    token: String::new(),
                    files: Vec::new(),
                    notice: Some("The settings file could not be read.".into()),
                },
            },
        };
        assert_eq!(
            review_step(blocked, Some(PullbackAction::AllTools), None)
                .unwrap_err()
                .to_string(),
            "Nothing can be answered for settings:blocked yet. The settings file could not be read."
        );
        assert_eq!(
            review_step(waiting("c2"), None, None)
                .unwrap_err()
                .to_string(),
            "Nothing can be answered for c2 yet."
        );
    }

    #[test]
    fn ux_cli_11_review_names_each_tool_once() {
        let mut tools = BTreeMap::new();
        for (file, id, name) in [
            (".claude/CLAUDE.md", "claude-code", "Claude Code"),
            (".codex/AGENTS.md", "codex", "Codex"),
            (".claude/rules/extra.md", "claude-code", "Claude Code"),
        ] {
            tools.insert(
                file.to_string(),
                RulesSetupTool {
                    id: id.into(),
                    name: name.into(),
                },
            );
        }
        let card = PullbackCard {
            files: vec![
                ".claude/CLAUDE.md".into(),
                ".codex/AGENTS.md".into(),
                ".claude/rules/extra.md".into(),
            ],
            ..match waiting("c3").content {
                RulesReviewContent::ToolEdit { card } => card,
                _ => unreachable!(),
            }
        };
        let target = review_target(&card, None, &tools);
        assert_eq!(target.tool.matches("Claude Code").count(), 1, "{target:?}");
        assert!(target.tool.contains("Codex"), "{target:?}");
    }

    #[test]
    fn rules_status_sync_says_a_key_line_once() {
        let note = ".agents/skills/last30days: 22 files hold text that looks like a key, so Wenlan leaves them where they are.";
        let report = RulesSyncReport {
            written: Vec::new(),
            blocked: Vec::new(),
            blocked_codes: Vec::new(),
            notice_codes: Vec::new(),
            proposals: Vec::new(),
            message: format!("Checked the local tool setup\n{note}"),
            kept_in_place: Vec::new(),
            bring_in_undo_id: None,
            left_as_edited: Vec::new(),
            team: Vec::new(),
        };
        assert_eq!(
            report_for_a_person(&report, false, &[note.into()]),
            "Checked the local tool setup\n"
        );
        assert!(report_for_a_person(&report, false, &[]).contains(note));
    }

    /// UX-RULE-SHARE-1: an answered tool edit says what it did to the team's
    /// copy, as an applied change does.
    #[test]
    fn ux_rule_share_1_an_answered_tool_edit_says_what_it_did_to_the_team_copy() {
        let report = RulesSyncReport {
            written: Vec::new(),
            blocked: Vec::new(),
            blocked_codes: Vec::new(),
            notice_codes: Vec::new(),
            proposals: Vec::new(),
            message: "Checked the local tool setup".into(),
            kept_in_place: Vec::new(),
            bring_in_undo_id: None,
            left_as_edited: Vec::new(),
            team: vec!["Updated \"Writing\" for the team.".into()],
        };
        assert_eq!(
            report_for_a_person(&report, false, &[]),
            "Checked the local tool setup\nUpdated \"Writing\" for the team.\n"
        );
    }

    #[test]
    fn rules_sync_table_includes_the_block_reason() {
        let report = RulesSyncReport {
            written: Vec::new(),
            blocked: vec![".codex/AGENTS.md: Review your changes before syncing.".into()],
            blocked_codes: Vec::new(),
            notice_codes: Vec::new(),
            proposals: Vec::new(),
            message: "Checked the local tool setup".into(),
            kept_in_place: Vec::new(),
            bring_in_undo_id: None,
            left_as_edited: Vec::new(),
            team: Vec::new(),
        };
        assert!(report_for_a_person(&report, false, &[])
            .contains("Blocked .codex/AGENTS.md: Review your changes before syncing.\n"));
    }

    #[test]
    fn rulesync_report_summarizes_kept_in_place_entries_once_when_enabled() {
        let report = RulesSyncReport {
            written: Vec::new(),
            blocked: Vec::new(),
            blocked_codes: Vec::new(),
            notice_codes: Vec::new(),
            proposals: Vec::new(),
            message: "Synced settings".into(),
            kept_in_place: vec![
                wenlan_types::rulesync::KeptInPlace {
                    tool: "Claude Code".into(),
                    count: 2,
                },
                wenlan_types::rulesync::KeptInPlace {
                    tool: "Codex CLI".into(),
                    count: 3,
                },
            ],
            bring_in_undo_id: None,
            left_as_edited: Vec::new(),
            team: Vec::new(),
        };
        let summary = "Kept 5 settings in place in their own tools because they may hold keys or cannot be copied.\n";
        assert_eq!(
            report_for_a_person(&report, true, &[])
                .matches(summary)
                .count(),
            1
        );
        assert!(!report_for_a_person(&report, false, &[]).contains("Kept "));
    }

    #[test]
    fn setup_says_nothing_about_undo_or_sharing_when_nothing_changed() {
        let nothing = SetupSync {
            tools: vec!["Claude Code".into()],
            rules: Some(0),
            skills: 0,
            following: 0,
            copied: 0,
            left_alone: 1,
        };
        assert!(nothing.changed_nothing());
        let something = SetupSync {
            rules: Some(2),
            ..nothing
        };
        assert!(!something.changed_nothing());
        let plan: SharingPlan = serde_json::from_value(serde_json::json!({
            "plan_id": "", "token": "t"
        }))
        .unwrap();
        assert_eq!(sharing_for_a_person(&plan, false, true), "");
        assert_eq!(
            sharing_for_a_person(&plan, false, false),
            "Nothing to share.\n"
        );
    }

    #[test]
    fn an_empty_adoption_preview_shows_no_plan_id() {
        let mut plan = AdoptionPlan {
            plan_id: "abc123".into(),
            token: "t".into(),
            rule_lines: None,
            settings: None,
            files: Vec::new(),
            rule_sources: Vec::new(),
            skills: Vec::new(),
            notes: Vec::new(),
            tools: Vec::new(),
            skipped_files: Vec::new(),
            skipped_tools: Vec::new(),
            skipped_tool_codes: Vec::new(),
            note_codes: Vec::new(),
            new_files: Vec::new(),
            read_when_needed: Vec::new(),
            kept_in_place: Vec::new(),
        };
        assert!(!plan_for_a_person(&plan).contains("abc123"));
        plan.tools = vec![wenlan_types::rulesync::AdoptionTool {
            name: "Cursor".into(),
            rule_files: 1,
            skills: 0,
            other_files: 0,
        }];
        assert!(plan_for_a_person(&plan).contains("abc123"));
    }

    #[test]
    fn personal_preview_lists_tools_that_get_new_files() {
        let mut plan = AdoptionPlan {
            plan_id: String::new(),
            token: "t".into(),
            rule_lines: None,
            settings: None,
            files: Vec::new(),
            rule_sources: Vec::new(),
            skills: Vec::new(),
            notes: Vec::new(),
            tools: Vec::new(),
            skipped_files: Vec::new(),
            skipped_tools: Vec::new(),
            skipped_tool_codes: Vec::new(),
            note_codes: Vec::new(),
            new_files: Vec::new(),
            read_when_needed: Vec::new(),
            kept_in_place: Vec::new(),
        };
        assert!(!plan_for_a_person(&plan).contains("Will also write to"));
        assert!(!plan_for_a_person(&plan).contains("Kept "));
        assert!(!plan_for_a_person(&plan).contains("read when needed"));
        plan.read_when_needed = vec![wenlan_types::rulesync::AdoptionReadWhenNeeded {
            name: "pr-proof".into(),
            when: "Before opening a pull request".into(),
            text: "Show the test output.\n".into(),
            path: ".wenlan/rules/pr-proof.md".into(),
        }];
        assert!(plan_for_a_person(&plan).contains(
            "\nBrought in as rules read when needed\n  pr-proof · Before opening a pull request\n"
        ));
        plan.new_files = vec![
            wenlan_types::rulesync::AdoptionNewFiles {
                tool: "Cursor".into(),
                files: 1,
            },
            wenlan_types::rulesync::AdoptionNewFiles {
                tool: "Gemini CLI".into(),
                files: 2,
            },
        ];
        assert!(plan_for_a_person(&plan)
            .contains("Will also write to: Cursor, Gemini CLI (3 files).\n"));
        plan.kept_in_place = vec![wenlan_types::rulesync::KeptInPlace {
            tool: "Claude Code".into(),
            count: 4,
        }];
        assert_eq!(
            plan_for_a_person(&plan)
                .matches(
                    "Kept 4 settings in place in their own tools because they may hold keys or cannot be copied.\n"
                )
                .count(),
            1
        );
    }

    #[test]
    fn ux_cli_10_adopt_asks_when_it_only_writes_new_tool_files() {
        let mut plan = AdoptionPlan {
            plan_id: "p".into(),
            token: "t".into(),
            rule_lines: None,
            settings: None,
            files: Vec::new(),
            rule_sources: Vec::new(),
            skills: Vec::new(),
            notes: Vec::new(),
            tools: Vec::new(),
            skipped_files: Vec::new(),
            skipped_tools: Vec::new(),
            skipped_tool_codes: Vec::new(),
            note_codes: Vec::new(),
            new_files: Vec::new(),
            read_when_needed: Vec::new(),
            kept_in_place: Vec::new(),
        };
        assert!(!has_anything_to_adopt(&plan));
        assert_eq!(nothing_to_adopt(&plan), Some(NOTHING_TO_ADOPT));
        // Re-running adopt on an adopted setup: the plan already says nothing
        // new was found, so the first-run hint is not printed after it.
        plan.notes = vec![wenlan_types::rulesync::NOTHING_NEW_TO_ADOPT_NOTE.into()];
        assert_eq!(nothing_to_adopt(&plan), None);
        assert!(plan_for_a_person(&plan).contains("No additional tools"));
        plan.notes.clear();
        plan.new_files = vec![wenlan_types::rulesync::AdoptionNewFiles {
            tool: "Claude Code".into(),
            files: 1,
        }];
        assert!(has_anything_to_adopt(&plan));
        assert_eq!(
            adopt_question(&plan),
            "Let Wenlan manage the rules for these tools?"
        );
    }

    #[test]
    fn personal_preview_neutralizes_terminal_controls() {
        let plan = AdoptionPlan {
            plan_id: "test".into(),
            token: "test".into(),
            rule_lines: None,
            settings: None,
            files: vec![AdoptionChange {
                path: "tool\nsettings.md".into(),
                added: 2,
                removed: 1,
                diff: "-old\n+\u{1b}[2J\n+🐈\u{202e}\u{7f}".into(),
                tool: None,
                notice_codes: Vec::new(),
                text_diff: None,
            }],
            rule_sources: Vec::new(),
            skills: Vec::new(),
            notes: Vec::new(),
            tools: Vec::new(),
            skipped_files: Vec::new(),
            skipped_tools: Vec::new(),
            skipped_tool_codes: Vec::new(),
            note_codes: Vec::new(),
            new_files: Vec::new(),
            read_when_needed: Vec::new(),
            kept_in_place: Vec::new(),
        };
        let text = plan_for_a_person(&plan);
        assert!(text.contains("tool<U+000A>settings.md (+2 / -1)"));
        assert!(text.contains("-old\n+<U+001B>[2J\n+🐈<U+202E><U+007F>\n"));

        let json = terminal_json(&plan).unwrap();
        assert_eq!(json, printable(&json));
        assert_eq!(serde_json::from_str::<AdoptionPlan>(&json).unwrap(), plan);
    }
}

#[cfg(test)]
mod setup_error_line_tests {
    #[tokio::test]
    async fn setup_one_liners_say_wenlan_is_not_running_without_the_transport_error() {
        let error = anyhow::Error::new(reqwest::get("http://127.0.0.1:1").await.unwrap_err());
        let local = "http://127.0.0.1:1";
        for text in [
            super::setup_adopt_error_text(&error, local),
            super::setup_share_error_text(&error, local),
        ] {
            assert!(text.contains("Wenlan is not running"), "{text}");
            for forbidden in ["os error", "error sending request", "/api/"] {
                assert!(!text.contains(forbidden), "{text}");
            }
        }
        // Another host keeps its cause and is never called "not running".
        let remote = super::setup_adopt_error_text(&error, "https://example.invalid");
        assert!(!remote.contains("Wenlan is not running"), "{remote}");
    }
}
