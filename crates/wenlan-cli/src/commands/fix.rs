// SPDX-License-Identifier: Apache-2.0
//! `wenlan fix`: Fix now from the terminal. The person names a page, the
//! exact words to change and what is wrong; their own Claude Code rewrites
//! only those words, through the same `POST /api/pages/{id}/fix` the app's
//! Fix now box uses. It is the person's own act, so it is refused for an AI
//! tool or session, and every refusal says what the screen says.

use anyhow::{bail, Result};
use serde_json::{json, Value};
use wenlan_types::requests::FixPageRangeRequest;

use crate::client::{FixRefusal, WenlanClient};
use crate::output::ResolvedFormat;

pub async fn run(
    client: &WenlanClient,
    page: &str,
    text: &str,
    note: &str,
    format: ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    let id = if super::page_tools::looks_like_page_id(page) {
        page.to_string()
    } else {
        let rows: Vec<Value> = client
            .pages_as_person()
            .await?
            .into_iter()
            .map(|page| json!({ "page_id": page.id, "title": page.title }))
            .collect();
        super::page_tools::pick_page(&rows, page)?
    };
    let current = client.page_as_person(&id).await?;
    let start = only_place(&current.content, text, &id)?;
    let end = start + text.len();
    let req = FixPageRangeRequest {
        expected_version: current.version,
        start,
        end,
        text: text.to_string(),
        note: note.to_string(),
    };
    let fixed = match client.fix_page_range_as_person(&id, &req).await? {
        Ok(fixed) => fixed,
        Err(refusal) => bail!("{}", screen_message(&refusal)),
    };
    let (before, after) = lines_around(&current.content, start, end, &fixed.replacement);
    let undo = format!(
        "wenlan undo {}",
        wenlan_types::undo::undo_code("page", &id, fixed.version)
    );
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "page_id": id,
                "title": current.title,
                "version": fixed.version,
                "before": before,
                "after": after,
                "replacement": fixed.replacement,
                "undo": undo,
            }))?
        ),
        ResolvedFormat::Table => println!(
            "Fixed \"{}\".\nBefore: {before}\nAfter:  {after}\nUndo:   {undo}",
            super::skills::one_line(&current.title)
        ),
    }
    Ok(())
}

/// Where `text` stands on the page, when it stands there exactly once.
fn only_place(content: &str, text: &str, id: &str) -> Result<usize> {
    if text.trim().is_empty() {
        bail!("Give the words to fix with --text.");
    }
    let mut places = content.match_indices(text).map(|(at, _)| at);
    let Some(first) = places.next() else {
        bail!("These words aren't on the page. Copy them exactly as they stand; `wenlan pages read {id}` shows the page.");
    };
    let more = places.count();
    if more > 0 {
        bail!(
            "These words are on the page {} times, so nothing was changed. Add a few words around them so they appear only once.",
            more + 1
        );
    }
    Ok(first)
}

/// The whole line or lines the selection sits in, before and after the fix.
fn lines_around(content: &str, start: usize, end: usize, replacement: &str) -> (String, String) {
    let line_start = content[..start].rfind('\n').map_or(0, |at| at + 1);
    let line_end = content[end..]
        .find('\n')
        .map_or(content.len(), |at| end + at);
    let before = content[line_start..line_end].to_string();
    let after = format!(
        "{}{replacement}{}",
        &content[line_start..start],
        &content[end..line_end]
    );
    (before, after)
}

/// What the app's Fix now box says for the daemon's code: the same lines as
/// `pageDetail.fixNow.errors` in `src/i18n/resources.ts`.
fn screen_message(refusal: &FixRefusal) -> String {
    let line = match refusal.code.as_deref() {
        Some("fix_not_the_person") => "Fix now works only in your own Wenlan app, or a tab opened from it.",
        Some("fix_page_changed") => "The page changed, so nothing was fixed. Select the text again.",
        Some("fix_page_archived") => "This page is archived. Restore it to fix it.",
        Some("fix_shared_page") => "Fix now works on your own pages, not shared ones.",
        Some("fix_page_locked") => "This page is locked. Unlock it to fix it.",
        Some("fix_markers_changed") => "This change would move a source number, so nothing was changed. Select text without the number and try again.",
        Some("fix_sources_dont_match") => "This page's source numbers don't match its sources, so Fix now can't change it safely. Edit the line yourself, or ask Claude Code to update the page.",
        Some("fix_selection_invalid") => "That selection is too long. Select at most 2,000 characters and try again.",
        Some("fix_note_invalid") => "Say what should change, in at most 500 characters.",
        Some("fix_tool_turned_off") => "Claude Code is turned off in Settings. Turn it on to use Fix now.",
        Some("fix_tool_missing") => "Claude Code isn't installed on this computer, or it is too old to use.",
        Some("fix_tool_signed_out") => "Claude Code is signed out. Sign in to it and try again.",
        Some("fix_tool_timed_out") => "Claude Code took too long, so nothing was changed. Try again.",
        Some("fix_no_answer" | "fix_answer_empty") => "Claude Code didn't answer, so nothing was changed. Try again.",
        Some("fix_answer_unchanged") => "Claude Code left this as it was, so nothing was changed. Say what should change.",
        Some("fix_answer_too_long") => "Claude Code's answer didn't fit the selected text, so nothing was changed. Select the whole sentence and try again.",
        Some("fix_not_saved") => "The fix couldn't be saved, so nothing was changed. Try again.",
        Some(_) => "Claude Code couldn't fix this, so nothing was changed. Try again.",
        // No code: not the fix route's own refusal (a missing page, say).
        None => return refusal.error.clone(),
    };
    line.to_string()
}
