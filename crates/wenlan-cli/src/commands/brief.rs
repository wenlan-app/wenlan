// SPDX-License-Identifier: Apache-2.0
//! `wenlan brief [topic]`, typed handoff updates, and update history.

use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use std::path::{Path, PathBuf};
use wenlan_types::{
    Brief, BriefConflictReason, BriefHistoryResponse, BriefItem, BriefPlainView, BriefReadRequest,
    BriefReadResponse, BriefReadState, BriefUpdateReceipt, BriefUpdateRequest,
    BriefVersionResponse, OutboxEnvelope, OutboxPayload, OUTBOX_SCHEMA,
};

use crate::client::WenlanClient;
use crate::outbox;
use crate::output::{print_json, ResolvedFormat};

#[derive(Debug, Args)]
pub struct BriefArgs {
    /// Optional topic for a separately-labelled same-Space recall.
    #[arg(value_name = "TOPIC")]
    pub topic: Option<String>,

    /// Print every item instead of the newest few.
    #[arg(long)]
    pub all: bool,

    #[command(subcommand)]
    pub command: Option<BriefCommand>,
}

#[derive(Debug, Subcommand)]
pub enum BriefCommand {
    /// Apply a typed item-level handoff update from JSON.
    Update {
        /// JSON file containing a BriefUpdateRequest.
        #[arg(long, value_name = "JSON_FILE")]
        file: PathBuf,
    },
    /// List past Brief updates, newest first.
    History {
        /// Maximum number of updates to list.
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
    },
    /// Show the Brief as it stood after one past update.
    Show {
        /// Brief version to show (see `wenlan brief history`).
        #[arg(long)]
        version: i64,
    },
}

impl BriefArgs {
    /// True for the subcommands that write, which resolve their Space from the
    /// update file rather than the read-side project mapping.
    pub fn is_update(&self) -> bool {
        matches!(self.command, Some(BriefCommand::Update { .. }))
    }
}

pub async fn run(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    args: BriefArgs,
    effective_space: Option<String>,
    agent_name: Option<&str>,
) -> Result<()> {
    match args.command {
        Some(BriefCommand::History { limit }) => {
            let response = client.brief_history(limit).await?;
            if !quiet {
                match format {
                    ResolvedFormat::Json => print_json(&response)?,
                    ResolvedFormat::Table => print!("{}", format_history(&response)),
                }
            }
        }
        Some(BriefCommand::Show { version }) => {
            let response = client.brief_version(version).await?;
            if !quiet {
                match format {
                    ResolvedFormat::Json => print_json(&response)?,
                    ResolvedFormat::Table => print!("{}", format_version(&response)),
                }
            }
        }
        Some(BriefCommand::Update { file }) => {
            let request = load_update(&file)?;
            if let Some(space) = effective_space.as_deref() {
                if request.space.trim() != space {
                    bail!(
                        "Brief update Space '{}' conflicts with resolved Space '{}'",
                        request.space,
                        space
                    );
                }
            }
            let receipt = match client.update_brief(&request).await {
                Ok(receipt) => receipt,
                Err(error) if client.is_local() && outbox::is_daemon_unreachable(&error) => {
                    let envelope = OutboxEnvelope {
                        schema: OUTBOX_SCHEMA,
                        created_at: outbox::now_rfc3339(),
                        caller_id: request.caller_id.clone(),
                        operation_id: request.operation_id.clone(),
                        space: Some(request.space.clone()),
                        agent_name: agent_name.map(str::to_owned),
                        reconcile_summary_version: true,
                        session: client.session().map(ToString::to_string),
                        project: None,
                        space_guessed: false,
                        payload: OutboxPayload::BriefUpdate(request),
                    };
                    let path = outbox::enqueue(&envelope)?;
                    if !quiet {
                        print_queued(format, &path, &envelope.operation_id)?;
                    }
                    return Ok(());
                }
                Err(error) => return Err(error),
            };
            if !quiet {
                match format {
                    ResolvedFormat::Json => print_json(&receipt)?,
                    ResolvedFormat::Table => {
                        if receipt.unsaved_add_details(&request).is_empty() {
                            print!("{}", format_update_receipt(&receipt));
                        } else {
                            // The refusal below names only the first lines.
                            for warning in &receipt.warnings {
                                println!("Warning: {warning}");
                            }
                        }
                    }
                }
            }
            refuse_unsaved("Brief update", &request, &receipt)?;
        }
        None => {
            let response = client
                .brief(&BriefReadRequest {
                    topic: args.topic,
                    space: None,
                    item: None,
                    legacy_context_limit: None,
                })
                .await?;
            if !quiet {
                match format {
                    ResolvedFormat::Json => print_json(&response)?,
                    ResolvedFormat::Table => {
                        // The same lines the web shows (the night's plain lines,
                        // else the short cut). A daemon without the route, or a
                        // failed read, leaves the cleaned original words.
                        let plain = client
                            .brief_plain()
                            .await
                            .ok()
                            // A plain read that answered for another Space (the
                            // default changed between the two reads) is ignored.
                            .filter(|plain| plain.space == response.space)
                            .unwrap_or_default();
                        print!("{}", format_brief(&response, &plain, args.all))
                    }
                }
            }
        }
    }
    Ok(())
}

#[derive(serde::Serialize)]
struct QueuedOutput<'a> {
    status: &'static str,
    path: String,
    operation_id: &'a str,
}

fn print_queued(format: ResolvedFormat, path: &Path, operation_id: &str) -> Result<()> {
    match format {
        ResolvedFormat::Json => print_json(&QueuedOutput {
            status: "queued",
            path: path.display().to_string(),
            operation_id,
        }),
        ResolvedFormat::Table => {
            println!(
                "saved locally, syncs when Wenlan starts: {}",
                path.display()
            );
            Ok(())
        }
    }
}

pub fn load_update(path: &Path) -> Result<BriefUpdateRequest> {
    let body = std::fs::read_to_string(path)
        .with_context(|| format!("reading Brief update {}", path.display()))?;
    serde_json::from_str(&body)
        .with_context(|| format!("invalid Brief update JSON in {}", path.display()))
}

/// The human text reads like the page: ids and paths taken out by the shared
/// cleaner (`wenlan_core::brief_text`). `--json` and the MCP tool keep the
/// raw words, because an AI tool can use the ids. Item lines are the ones the
/// web shows (`plain`, from GET /api/brief/plain); the cleaned original is the
/// last resort for an item with no plain line.
fn format_brief(response: &BriefReadResponse, plain: &BriefPlainView, all: bool) -> String {
    match response.state {
        BriefReadState::SpaceNotResolved => {
            "No Space for this folder yet. The first save from a repository of yours makes one. \
             Elsewhere, `wenlan spaces list` shows yours and `wenlan --space <NAME> brief` reads one.\n"
                .into()
        }
        BriefReadState::BriefNotCreated => {
            let mut output = format!(
                "No Brief exists for Space '{}' yet. When you finish a piece of work, ask your AI \
                 tool to hand off (/handoff in Claude Code, $wenlan handoff in Codex); that creates it.\n",
                response.space.as_deref().unwrap_or("unknown")
            );
            format_related_context(&mut output, response.scoped_context());
            output
        },
        BriefReadState::Ready => response
            .brief
            .as_ref()
            .map(|brief| format_ready_brief(brief, response, plain, all))
            .unwrap_or_else(|| "Brief response was marked ready without Brief data.\n".into()),
    }
}

fn format_history(response: &BriefHistoryResponse) -> String {
    let space = response.space.as_deref().unwrap_or("(none)");
    if response.entries.is_empty() {
        return format!("No Brief updates recorded for Space '{space}'.\n");
    }
    let mut output = format!("Space: {space}\n\n");
    output.push_str(&format!(
        "{:<8} {:<17} {:<20} {:<7} {}\n",
        "VERSION", "TIME", "CALLER", "CHANGES", "SUMMARY"
    ));
    for entry in &response.entries {
        output.push_str(&format!(
            "{:<8} {:<17} {:<20} {:<7} {}\n",
            entry.version,
            local_time(entry.created_at),
            truncate(&entry.caller_id, 20),
            entry.mutation_count,
            truncate(entry.summary.lines().next().unwrap_or("").trim(), 60),
        ));
    }
    output
}

fn format_version(response: &BriefVersionResponse) -> String {
    let mut output = format!(
        "Version {} ({} by {})\n\n",
        response.entry.version,
        local_time(response.entry.created_at),
        response.entry.caller_id
    );
    output.push_str(&format_ready_brief_body(
        &response.brief,
        None,
        &BriefPlainView::default(),
    ));
    output
}

fn local_time(unix_seconds: i64) -> String {
    chrono::DateTime::from_timestamp(unix_seconds, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| unix_seconds.to_string())
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max.saturating_sub(3)).collect();
    format!("{kept}...")
}

fn format_ready_brief(
    brief: &Brief,
    response: &BriefReadResponse,
    plain: &BriefPlainView,
    all: bool,
) -> String {
    let related = response.scoped_context();
    if all {
        let mut output = format_ready_brief_body(brief, related, plain);
        format_related_context(&mut output, related);
        return output;
    }
    // The newest few, as the web's "Working on" lists them; the rest is one flag away.
    let mut active: Vec<BriefItem> = brief.active.clone();
    active.sort_by_key(|item| std::cmp::Reverse(item.updated_at.max(item.added_at)));
    // Keep the one topic match even if it falls outside the short list.
    let mut index = 0;
    active.retain(|item| {
        index += 1;
        index <= SHORT_LISTED || item.details.is_some()
    });
    let backlog: Vec<_> = brief
        .backlog
        .iter()
        .filter(|item| item.details.is_some())
        .cloned()
        .collect();
    let hidden = brief.active.len() + brief.backlog.len() - active.len() - backlog.len();
    let short = Brief {
        active,
        backlog,
        ..brief.clone()
    };
    let mut output = format_ready_brief_body(&short, related, plain);
    if hidden > 0 {
        if let Some(body) = output.strip_suffix("\nBacklog\n  (none)\n") {
            output.truncate(body.len());
        }
        output.push_str(&format!(
            "\n{hidden} more: `wenlan brief --all` shows them all.\n"
        ));
    }
    format_related_context(&mut output, related);
    output
}

/// Items the short Brief lists: the number the web's "Working on" lists
/// (`WORKING_ON_LISTED` in `app/ui/components/memory/pages/WorkingOn.tsx`).
const SHORT_LISTED: usize = 6;

fn format_ready_brief_body(
    brief: &Brief,
    related_context: Option<&wenlan_types::BriefRelatedContext>,
    plain: &BriefPlainView,
) -> String {
    let mut output = format!("Space: {}\n\nLast session\n", brief.space);
    if brief.last_session_summary.trim().is_empty() {
        output.push_str("  (none)\n");
    } else if let Some(summary) = plain.summary.as_deref().filter(|s| !s.trim().is_empty()) {
        for line in summary.lines().map(str::trim).filter(|l| !l.is_empty()) {
            output.push_str("  ");
            output.push_str(line);
            output.push('\n');
        }
    } else {
        for line in brief.last_session_summary.lines() {
            let line = clean_or_raw(line.trim());
            if line.is_empty() {
                continue;
            }
            output.push_str("  ");
            output.push_str(&line);
            output.push('\n');
        }
    }
    format_items(
        &mut output,
        "Active",
        &brief.active,
        plain,
        related_context.is_some(),
    );
    format_items(
        &mut output,
        "Backlog",
        &brief.backlog,
        plain,
        related_context.is_some(),
    );

    output
}

fn format_related_context(
    output: &mut String,
    related_context: Option<&wenlan_types::BriefRelatedContext>,
) {
    if let Some(related) = related_context {
        output.push_str(&format!("\nRelated Context: {}\n", related.query));
        if related.results.is_empty() {
            output.push_str("  (no related memories)\n");
        } else {
            for result in related.results.iter().take(10) {
                let title = if result.title.is_empty() {
                    result.content.lines().next().unwrap_or("(no title)")
                } else {
                    &result.title
                };
                output.push_str(&format!(
                    "  [{:.3}] {title}{}\n",
                    result.score,
                    super::asked(result)
                ));
                if !result.content.trim().is_empty() && result.content.trim() != title {
                    output.push_str(&format!("    {}\n", truncate(result.content.trim(), 600)));
                }
            }
        }
        if related.words_only {
            output.push_str(&format!("\n{}\n", wenlan_types::responses::WORDS_ONLY_NOTE));
        }
    }
}

/// The cleaned text; the raw text when cleaning leaves nothing.
fn clean_or_raw(text: &str) -> String {
    let cleaned = wenlan_core::brief_text::clean(text);
    if cleaned.is_empty() {
        text.trim().to_string()
    } else {
        cleaned
    }
}

fn format_items(
    output: &mut String,
    heading: &str,
    items: &[BriefItem],
    plain: &BriefPlainView,
    show_details: bool,
) {
    output.push_str(&format!("\n{heading}\n"));
    if items.is_empty() {
        output.push_str("  (none)\n");
        return;
    }
    for item in items {
        output.push_str("  - ");
        match plain
            .lines
            .get(&item.id)
            .or_else(|| plain.fallback.get(&item.id))
        {
            Some(line) if !line.trim().is_empty() => output.push_str(line.trim()),
            _ => output.push_str(&clean_or_raw(&item.text)),
        }
        if let Some(gate) = item.gate.as_deref() {
            output.push_str(" [gate: ");
            output.push_str(gate);
            output.push(']');
        }
        if item.filled_by_wenlan {
            output.push_str(" [filled in by Wenlan, not confirmed]");
        }
        output.push('\n');
        if let Some(details) = item.details.as_deref().filter(|_| show_details) {
            output.push_str(&format!("    Details: {details}\n"));
        }
    }
}

/// UX-HAND-6: a write with refused changes ends as a failure that says so, and
/// what a script reads as success is a write that saved everything.
pub(super) fn refuse_unsaved(
    what: &str,
    request: &BriefUpdateRequest,
    receipt: &BriefUpdateReceipt,
) -> Result<()> {
    let details = receipt.unsaved_add_details(request);
    let refused = receipt.conflicts.len() + details.len();
    if refused == 0 {
        return Ok(());
    }
    let saved = match receipt.applied.len() {
        0 => format!("The {what} was not saved"),
        applied => format!("The {what} was saved only in part ({applied} saved, {refused} not)"),
    };
    let quoted = |text: &str| format!("'{}'", text.replace('\'', "'\\''"));
    let space = quoted(&receipt.space);
    let read_all = format!("`wenlan --space={space} --format json brief`");
    let read_one = |id: &str| {
        format!("`wenlan --space={space} tool call brief item={}` and put your change into the details it shows now", quoted(id))
    };
    let mut lines = String::new();
    if let Some(message) = receipt.unsaved_add_details_message(request) {
        lines.push_str(&format!(
            "\n  - {message}\n    Find the item id with {read_all}, then read {}.",
            read_one("ID")
        ));
    }
    for conflict in &receipt.conflicts {
        let change = conflict
            .mutation_index
            .map_or(String::new(), |index| format!("change {}, ", index + 1));
        let on = conflict.item_id.as_deref().unwrap_or("the summary");
        let why = match (&conflict.reason, conflict.current_version) {
            (BriefConflictReason::ItemNotFound, _) => "is not on this Brief".to_string(),
            (_, Some(version)) => format!("changed after it was read, now version {version}"),
            (_, None) => "changed after it was read".to_string(),
        };
        lines.push_str(&format!("\n  - {change}{on}: {why}"));
        if conflict.reason == BriefConflictReason::ItemNotFound {
            lines.push_str(&format!("\n    Find the current lines with {read_all}."));
        } else if let Some(id) = &conflict.item_id {
            lines.push_str(&format!("\n    Read {}.", read_one(id)));
        }
    }
    let next = if details.is_empty() {
        "Then send only what was not saved, with a new operation_id."
    } else {
        "Then send only what was not saved, with a new operation_id. Send left-out details as an edit, not as an add again."
    };
    bail!(
        "{saved} on the Brief for Space '{space}'. Not saved:{lines}\nFor a refused summary, read \
         {read_all}. {next}",
        space = receipt.space
    )
}

fn format_update_receipt(receipt: &BriefUpdateReceipt) -> String {
    let mut output = String::new();
    if receipt.conflicts.is_empty() {
        output.push_str(&format!(
            "Updated Brief for '{}': {} applied.\n",
            receipt.space,
            receipt.applied.len()
        ));
    }
    if let Some(path) = &receipt.projection_path {
        output.push_str(&format!("Receipt: {path}\n"));
    }
    for warning in &receipt.warnings {
        output.push_str(&format!("Warning: {warning}\n"));
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use wenlan_types::{BriefItemState, BriefRelatedContext, SearchResult};

    fn result() -> SearchResult {
        serde_json::from_value(serde_json::json!({
            "id": "memory-1",
            "content": "related memory",
            "source": "memory",
            "source_id": "memory-1",
            "title": "Related",
            "chunk_index": 0,
            "last_modified": 0,
            "score": 0.9
        }))
        .unwrap()
    }

    #[test]
    fn topic_context_and_details_are_visible_in_human_brief() {
        let related = BriefRelatedContext {
            query: "Harbour export".into(),
            results: vec![result()],
            words_only: false,
        };
        let mut response = BriefReadResponse {
            state: BriefReadState::BriefNotCreated,
            space: Some("work".into()),
            brief: None,
            related_context: Some(related),
            code_basis_pending: None,
            code_basis_pending_explained: false,
            getting_started: None,
        };
        let text = format_brief(&response, &BriefPlainView::default(), false);
        assert!(text.contains("related memory"), "{text}");
        response.state = BriefReadState::Ready;
        response.brief = Some(Brief {
            space_id: "s".into(),
            space: "work".into(),
            last_session_summary: String::new(),
            last_handoff_at: None,
            version: 1,
            active: vec![],
            backlog: vec![BriefItem {
                id: "old".into(),
                text: "Harbour export".into(),
                details: Some("UTF-16LE".into()),
                state: BriefItemState::Backlog,
                added_at: 1,
                updated_at: 0,
                gate: None,
                version: 1,
                confirmed: true,
                filled_by_wenlan: false,
            }],
        });
        let text = format_brief(&response, &BriefPlainView::default(), false);
        assert!(text.contains("UTF-16LE"), "{text}");
    }

    #[test]
    fn human_brief_omits_machine_ids_and_keeps_related_context_separate() {
        let response = BriefReadResponse {
            state: BriefReadState::Ready,
            space: Some("work".into()),
            brief: Some(Brief {
                space_id: "secret-space-id".into(),
                space: "work".into(),
                last_session_summary: "shipped storage".into(),
                last_handoff_at: Some(1),
                version: 3,
                active: vec![BriefItem {
                    id: "secret-item-id".into(),
                    text: "open PR".into(),
                    details: None,
                    state: BriefItemState::Active,
                    added_at: 1,
                    gate: Some("CI green".into()),
                    version: 2,
                    confirmed: true,
                    filled_by_wenlan: false,
                    updated_at: 0,
                }],
                backlog: Vec::new(),
            }),
            related_context: Some(BriefRelatedContext {
                query: "release".into(),
                results: vec![result()],
                words_only: true,
            }),
            code_basis_pending: None,
            code_basis_pending_explained: false,
            getting_started: None,
        };

        let output = format_brief(&response, &BriefPlainView::default(), true);

        assert!(output.contains("open PR"));
        assert!(output.contains("Related Context: release"));
        // UX-FIND-12: without the search model it says what it could not see.
        assert!(output.contains("only matched words, not meaning"));
        assert!(!output.contains("secret-space-id"));
        assert!(!output.contains("secret-item-id"));
    }

    #[test]
    fn human_brief_reads_without_commits_prs_or_branches() {
        let mut brief = Brief {
            space_id: "s".into(),
            space: "work".into(),
            last_session_summary: "Shipped in PRs #1507-#1511, all merged.".into(),
            last_handoff_at: Some(1),
            version: 1,
            active: Vec::new(),
            backlog: Vec::new(),
        };
        brief.active.push(BriefItem {
            id: "i".into(),
            text: "Tiles pushed at 6b7c8d9e on branch claude/tiles-1 (Release PR #1600)".into(),
            details: None,
            state: BriefItemState::Active,
            added_at: 1,
            gate: None,
            version: 1,
            confirmed: true,
            filled_by_wenlan: false,
            updated_at: 0,
        });
        let output = format_ready_brief_body(&brief, None, &BriefPlainView::default());
        assert!(output.contains("  Shipped, all merged.\n"), "{output}");
        assert!(output.contains("  - Tiles pushed\n"), "{output}");
        for id in ["1507", "6b7c8d9e", "claude/", "1600"] {
            assert!(!output.contains(id), "{id} in {output}");
        }
    }

    fn entry(version: i64, summary: &str) -> wenlan_types::BriefHistoryEntry {
        wenlan_types::BriefHistoryEntry {
            version,
            created_at: 1_700_000_000,
            caller_id: "handoff".into(),
            operation_id: format!("op-{version}"),
            summary: summary.into(),
            mutation_count: 2,
            mutations: Vec::new(),
            session_id: None,
        }
    }

    #[test]
    fn history_table_lists_version_caller_changes_and_short_summary() {
        let response = BriefHistoryResponse {
            space: Some("work".into()),
            entries: vec![
                entry(2, &format!("{}\nsecond line", "long summary ".repeat(20))),
                entry(1, "first"),
            ],
        };

        let output = format_history(&response);

        assert!(output.contains("VERSION"));
        assert!(output.contains("handoff"));
        assert!(output.contains("first"));
        assert!(output.contains("..."));
        assert!(!output.contains("second line"));
        assert!(!output.contains("op-2"));
        let first = output.lines().position(|l| l.starts_with("2 ")).unwrap();
        let second = output.lines().position(|l| l.starts_with("1 ")).unwrap();
        assert!(first < second, "newest first");
        assert!(format_history(&BriefHistoryResponse {
            space: Some("work".into()),
            entries: Vec::new()
        })
        .contains("No Brief updates recorded"));
    }

    #[test]
    fn show_renders_the_past_brief_in_the_same_layout_as_brief() {
        let brief = Brief {
            space_id: "secret-space-id".into(),
            space: "work".into(),
            last_session_summary: "old summary".into(),
            last_handoff_at: Some(1),
            version: 1,
            active: vec![BriefItem {
                id: "secret-item-id".into(),
                text: "old item".into(),
                details: None,
                state: wenlan_types::BriefItemState::Active,
                added_at: 1,
                gate: None,
                version: 1,
                confirmed: true,
                filled_by_wenlan: false,
                updated_at: 0,
            }],
            backlog: Vec::new(),
        };
        let output = format_version(&BriefVersionResponse {
            entry: entry(1, "old summary"),
            brief: brief.clone(),
        });
        let current = format_brief(
            &BriefReadResponse {
                state: BriefReadState::Ready,
                space: Some("work".into()),
                brief: Some(brief),
                related_context: None,
                code_basis_pending: None,
                code_basis_pending_explained: false,
                getting_started: None,
            },
            &BriefPlainView::default(),
            true,
        );

        assert!(output.starts_with("Version 1 ("));
        assert!(output.ends_with(&current));
        assert!(!output.contains("secret-"));
    }

    /// UX-CLI-4: a new install has no Space yet, and its first `wenlan brief`
    /// says so in plain words and names the command that makes one.
    #[test]
    fn ux_cli_4_a_brief_with_no_space_names_the_command_that_makes_one() {
        let output = format_brief(
            &BriefReadResponse {
                state: BriefReadState::SpaceNotResolved,
                space: None,
                brief: None,
                related_context: None,
                code_basis_pending: None,
                code_basis_pending_explained: false,
                getting_started: None,
            },
            &BriefPlainView::default(),
            true,
        );

        assert!(
            output.starts_with("No Space for this folder yet."),
            "{output}"
        );
        assert!(
            output.contains("The first save from a repository of yours makes one"),
            "{output}"
        );
        assert!(!output.contains("not resolved"), "{output}");
    }

    #[test]
    fn no_brief_hint_names_a_command_the_cli_actually_has() {
        let response = BriefReadResponse {
            state: BriefReadState::BriefNotCreated,
            space: Some("work".into()),
            brief: None,
            related_context: None,
            code_basis_pending: None,
            code_basis_pending_explained: false,
            getting_started: None,
        };

        let output = format_brief(&response, &BriefPlainView::default(), true);

        // The hint names the canonical write verb a CLI user can actually run.
        assert!(!output.contains("The first handoff"));
        assert!(output.contains("ask your AI tool to hand off"), "{output}");
        assert!(!output.contains("--file"), "{output}");
    }

    #[test]
    fn items_read_as_the_web_lines_with_the_cleaned_original_as_last_resort() {
        let item = |id: &str, text: &str| BriefItem {
            id: id.into(),
            text: text.into(),
            details: None,
            state: BriefItemState::Active,
            added_at: 1,
            gate: None,
            version: 1,
            confirmed: true,
            filled_by_wenlan: false,
            updated_at: 0,
        };
        let brief = Brief {
            space_id: "s".into(),
            space: "work".into(),
            last_session_summary: "raw summary".into(),
            last_handoff_at: Some(1),
            version: 1,
            active: vec![
                item("a", "CI speed-up: (split linux-integration, long original)"),
                item("b", "Weekly retro step 1 and more words in the original"),
            ],
            backlog: vec![item("c", "Later thing (PR #12)")],
        };
        let mut plain = BriefPlainView {
            summary: Some("Plain summary".into()),
            ..Default::default()
        };
        plain.lines.insert("a".into(), "Faster CI".into());
        plain
            .fallback
            .insert("b".into(), "Weekly retro step 1…".into());
        let output = format_ready_brief_body(&brief, None, &plain);
        assert!(output.contains("  Plain summary\n"), "{output}");
        assert!(output.contains("  - Faster CI\n"), "{output}");
        assert!(output.contains("  - Weekly retro step 1…\n"), "{output}");
        assert!(output.contains("  - Later thing\n"), "{output}");
        assert!(!output.contains("split linux"), "{output}");
    }

    #[test]
    fn the_brief_lists_the_newest_few_and_says_how_to_see_the_rest() {
        let item = |n: i64| BriefItem {
            id: format!("id-{n}"),
            text: format!("item number {n}"),
            details: None,
            state: BriefItemState::Active,
            added_at: n,
            gate: None,
            version: 1,
            confirmed: true,
            filled_by_wenlan: false,
            updated_at: 0,
        };
        let response = BriefReadResponse {
            state: BriefReadState::Ready,
            space: Some("work".into()),
            brief: Some(Brief {
                space_id: "s".into(),
                space: "work".into(),
                last_session_summary: "summary".into(),
                last_handoff_at: Some(1),
                version: 1,
                active: (1..=8).map(item).collect(),
                backlog: vec![item(0)],
            }),
            related_context: None,
            code_basis_pending: None,
            code_basis_pending_explained: false,
            getting_started: None,
        };
        let short = format_brief(&response, &BriefPlainView::default(), false);
        assert!(
            short.contains("item number 8") && short.contains("item number 3"),
            "{short}"
        );
        assert!(
            !short.contains("item number 2") && !short.contains("Backlog"),
            "{short}"
        );
        assert!(
            short.ends_with("\n3 more: `wenlan brief --all` shows them all.\n"),
            "{short}"
        );
        let all = format_brief(&response, &BriefPlainView::default(), true);
        assert!(
            all.contains("item number 1") && all.contains("item number 0"),
            "{all}"
        );
        assert!(!all.contains("more:"), "{all}");
    }
}
