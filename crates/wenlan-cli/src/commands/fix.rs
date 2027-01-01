// SPDX-License-Identifier: Apache-2.0
//! `wenlan fix`: Fix now from the terminal. The person names a page, the
//! exact words to change and what is wrong; their own Claude Code (or,
//! where Claude Code is not used, Codex) rewrites only those words, through the same `POST /api/pages/{id}/fix` the app's
//! Fix now box uses. It is the person's own act, so it is refused for an AI
//! tool or session and outside the person's own terminal, and every refusal
//! says what to do in the terminal.

use anyhow::{bail, Result};
use serde_json::{json, Value};
use wenlan_types::requests::{FixPageRangeRequest, FixSourceRequest};
use wenlan_types::responses::{FixSourceItem, FixSourceReport};

use crate::client::{FixRefusal, WenlanClient};
use crate::output::ResolvedFormat;

/// What `wenlan fix` says when it is not the person at their own terminal.
pub const NOT_THE_PERSON: &str = "Only you can ask for a fix, from your own terminal on this \
     computer. An AI tool can't run `wenlan fix`.";

/// What `wenlan fix` says when the person piped or redirected it.
pub const NOT_A_TERMINAL: &str = "`wenlan fix` works only when you run it in a terminal. Run it \
     again without a pipe or redirect.";

const ARCHIVED: &str = "This page is archived. Put it back with `wenlan undo`, which lists the \
     archived page, or from Archived pages in the Wenlan app, then run this again.";

/// Fix the words, and say what changed in `format`.
pub async fn run(
    client: &WenlanClient,
    page: &str,
    text: &str,
    note: &str,
    format: ResolvedFormat,
) -> Result<String> {
    let id = if super::page_tools::looks_like_page_id(page) {
        page.to_string()
    } else {
        find_page(client, page).await?
    };
    let current = client.page_as_person(&id).await?;
    if current.status == "archived" {
        bail!(ARCHIVED);
    }
    let start = only_place(&current.content, text, &id)?;
    let end = start + text.len();
    let req = FixPageRangeRequest {
        expected_version: current.version,
        start,
        end,
        text: text.to_string(),
        note: note.to_string(),
    };
    // Named before anything is sent, as the app's box does. A Wenlan that
    // doesn't say asks Claude Code alone.
    let (shown, held_back) = client.fix_tool().await;
    let (tool, sent) = match shown.as_deref() {
        Some("codex") => ("codex", Some("codex")),
        // No tool to ask: nothing is sent, and the reason is said here.
        Some("none") if held_back => bail!("Codex is installed, but Wenlan couldn't make sure it stays out of your files, so it isn't used. Install or sign in to Claude Code, then run this again."),
        Some("none") => bail!("Neither Claude Code nor Codex can be used here. Install or sign in to Claude Code, then run this again."),
        Some("claude-code") => ("claude-code", Some("claude-code")),
        _ => ("claude-code", None),
    };
    eprintln!("Asking {}…", tool_name(tool));
    let tool = Some(tool);
    let fixed = match client.fix_page_range_as_person(&id, &req, sent).await? {
        Ok(fixed) => fixed,
        Err(refusal) => bail!("{}", terminal_message(&refusal, &id, tool)),
    };
    let by = tool_name(fixed.tool.as_deref().or(tool).unwrap_or("claude-code"));
    // The page is right already; where the words came from follows. If that
    // fails, the fix stands and the reply says so.
    eprintln!("Checking where this came from…");
    let req = FixSourceRequest {
        version: fixed.version,
        start,
        was: text.to_string(),
        now: fixed.replacement.clone(),
        note: note.to_string(),
    };
    let source = client.fix_page_source_as_person(&id, &req, sent).await.ok();
    let source_lines = source_lines(source.as_ref());
    let (before, after) = lines_around(&current.content, start, end, &fixed.replacement);
    let undo = format!(
        "wenlan undo {}",
        wenlan_types::undo::undo_code("page", &id, fixed.version)
    );
    Ok(match format {
        ResolvedFormat::Json => serde_json::to_string_pretty(&json!({
            "page_id": id,
            "title": current.title,
            "version": fixed.version,
            "before": before,
            "after": after,
            "replacement": fixed.replacement,
            "tool": fixed.tool.as_deref().or(tool),
            "undo": undo,
            "source": source,
        }))?,
        ResolvedFormat::Table => format!(
            "Fixed \"{}\" with {by}.\nBefore: {before}\nAfter:  {after}\n{}Undo:   {undo}{}",
            super::skills::one_line(&current.title),
            source_lines,
            super::receipt::opener(client.base_url())
                .command_context()
                .unwrap_or_default()
        ),
    })
}

/// What was fixed where the words came from, a line each; as the strip above
/// a fixed sentence says it in the app (`fixSource.ts`).
fn source_lines(report: Option<&FixSourceReport>) -> String {
    let Some(report) = report else {
        return "Couldn't check where this came from, so it may still say the old thing.\n".into();
    };
    let mut lines = String::new();
    if !report.corrected.is_empty() {
        lines += &format!(
            "Also fixed where it came from: {}\n",
            source_names(&report.corrected)
        );
    }
    match report.pages_to_check.len() {
        0 => {}
        1 => lines += "1 other page that may say the same is checked next.\n",
        n => lines += &format!("{n} other pages that may say the same are checked next.\n"),
    }
    let left: Vec<_> = report
        .left
        .iter()
        .filter(|source| source.why.as_deref() != Some("never_said_it"))
        .cloned()
        .collect();
    if !left.is_empty() {
        lines += &format!(
            "Left as is, so it still says the old thing: {}\n",
            source_names(&left)
        );
    }
    lines
}

pub(super) fn source_names(sources: &[FixSourceItem]) -> String {
    let mut names: Vec<String> = sources
        .iter()
        .filter(|source| !source.title.trim().is_empty())
        .map(|source| {
            // A memory's title is often a whole sentence: no second full stop.
            let title = super::skills::one_line(&source.title);
            format!("\"{}\"", title.trim_end_matches(['.', '。']))
        })
        .collect();
    // A source that is gone or can't be read has no title to show.
    match sources.len() - names.len() {
        0 => {}
        1 => names.push("1 source without a name".into()),
        n => names.push(format!("{n} sources without a name")),
    }
    names.join(", ")
}

/// The page with this title among the person's own pages, topic pages left
/// out. A title found only among archived pages says it is archived.
async fn find_page(client: &WenlanClient, wanted: &str) -> Result<String> {
    let rows = |pages: Vec<wenlan_types::pages::Page>| -> Vec<Value> {
        pages
            .into_iter()
            .map(|page| json!({ "page_id": page.id, "title": page.title }))
            .collect()
    };
    let active = rows(client.pages_as_person("active").await?);
    let needle = wanted.to_lowercase();
    let named = |row: &Value| {
        row["title"]
            .as_str()
            .is_some_and(|title| title.to_lowercase().contains(&needle))
    };
    if !active.iter().any(named) {
        let archived = rows(client.pages_as_person("archived").await?);
        if archived.iter().any(named) {
            bail!(ARCHIVED);
        }
    }
    super::page_tools::pick_page(&active, wanted)
}

/// Where `text` stands on the page, when it stands there exactly once.
/// Places that overlap count apart: "ana" is in "banana" twice.
fn only_place(content: &str, text: &str, id: &str) -> Result<usize> {
    if text.trim().is_empty() {
        bail!("Give the words to fix with --text.");
    }
    let places: Vec<usize> = content
        .char_indices()
        .map(|(at, _)| at)
        .filter(|&at| content[at..].starts_with(text))
        .collect();
    match places.as_slice() {
        [] => bail!("These words aren't on the page. Copy them exactly as they stand; `wenlan pages read {id}` shows the page."),
        [only] => Ok(*only),
        more => bail!(
            "These words are on the page {} times, so nothing was changed. Add a few words around them so they appear only once.",
            more.len()
        ),
    }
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

/// A tool's name in a sentence.
fn tool_name(tool: &str) -> &'static str {
    match tool {
        "codex" => "Codex",
        _ => "Claude Code",
    }
}

/// The app's Fix now sentence for the daemon's code, said for the terminal:
/// what to do here, with the command where there is one (UX-CLI-4). It
/// names the tool the daemon asked, else the one the terminal named
/// (`shown`); with neither, neutral words.
fn terminal_message(refusal: &FixRefusal, id: &str, shown: Option<&str>) -> String {
    let (name, tool) = match refusal.tool.as_deref().or(shown) {
        Some("codex") => ("Codex", "codex"),
        Some(_) => ("Claude Code", "claude-code"),
        None => ("Your AI tool", "claude-code"),
    };
    let line = match refusal.code.as_deref() {
        Some("fix_not_the_person") => NOT_THE_PERSON.to_string(),
        Some("fix_page_changed") => format!("The page changed while {name} worked, so nothing was fixed. Run the same command again."),
        Some("fix_page_archived") => ARCHIVED.to_string(),
        Some("fix_shared_page") => "Fix now works on your own pages, not shared ones.".to_string(),
        Some("fix_page_locked") => format!("This page is locked. Unlock it with `wenlan pages unlock {id}`, then run this again."),
        Some("fix_markers_changed") => "This change would move a source number, so nothing was changed. Leave the number out of --text and run it again.".to_string(),
        Some("fix_sources_dont_match") => format!("This page's source numbers don't match its sources, so Fix now can't change it safely. Edit the line yourself, or ask {} to update the page.", if refusal.tool.is_some() || shown.is_some() { name } else { "your AI tool" }),
        Some("fix_selection_invalid") => "Those words are too long. Give at most 2,000 characters in --text.".to_string(),
        Some("fix_note_invalid") => "Say what should change in --note, in at most 500 characters.".to_string(),
        Some("fix_tool_turned_off") => format!("{name} is turned off in Wenlan. Turn it on with `wenlan agents edit {tool} --enabled true`, then run this again."),
        // The daemon says which tool was looked for, and why an installed
        // Codex is not used.
        Some("fix_tool_missing") if !refusal.error.is_empty() => refusal.error.clone(),
        Some("fix_tool_missing") if refusal.tool.as_deref() == Some("codex") => "Codex is installed, but Wenlan couldn't make sure it stays out of your files, so it isn't used. Install or sign in to Claude Code, then run this again.".to_string(),
        Some("fix_tool_missing") => "Neither Claude Code nor Codex can be used here. Install or sign in to Claude Code, then run this again.".to_string(),
        Some("fix_tool_changed") => format!("Wenlan would now ask {name}, so nothing was sent. Run this again to ask {name}."),
        Some("fix_tool_signed_out") if tool == "codex" => "Codex isn't signed in or didn't answer. Open Codex and check, then run this again.".to_string(),
        Some("fix_tool_signed_out") => format!("{name} is signed out. Sign in to it and run this again."),
        Some("fix_tool_timed_out") => format!("{name} took too long, so nothing was changed. Run this again."),
        Some("fix_no_answer" | "fix_answer_empty") => format!("{name} didn't answer, so nothing was changed. Run this again."),
        // Said by a Wenlan that lets the tool answer that the note is not enough.
        Some("fix_note_unclear") => format!("{name} needs to know what should change, so nothing was changed. Say it in --note in a few words, like \"it moved to Tuesday\"."),
        Some("fix_answer_unchanged") => format!("{name} left this as it was, so nothing was changed. Say in --note what should change."),
        Some("fix_answer_too_long") => format!("{name}'s answer didn't fit the words you gave, so nothing was changed. Give the whole sentence in --text and run it again."),
        Some("fix_not_saved") => "The fix couldn't be saved, so nothing was changed. Run this again.".to_string(),
        Some(_) => format!("{name} couldn't fix this, so nothing was changed. Run this again."),
        // No code: not the fix route's own refusal (a missing page, say).
        None => refusal.error.clone(),
    };
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::page_tools::tests::daemon_answering;

    const CONTENT: &str = "# Atlas\n\nAtlas ships in Marhc, after the beta.\nThe team is small.";

    fn page(status: &str) -> Value {
        json!({
            "id": "page_atlas", "title": "Project Atlas", "summary": null,
            "content": CONTENT, "entity_id": null, "source_memory_ids": [],
            "version": 4, "status": status,
            "created_at": "2026-01-01T00:00:00Z", "last_compiled": "2026-01-01T00:00:00Z",
            "last_modified": "2026-01-01T00:00:00Z", "sources_updated_count": 0,
            "stale_reason": null, "user_edited": false
        })
    }

    fn read(status: &str) -> String {
        json!({ "page": page(status) }).to_string()
    }

    fn list(pages: Vec<Value>) -> String {
        json!({ "pages": pages }).to_string()
    }

    fn status(tool: &str) -> String {
        json!({ "is_running": true, "fix_tool": tool }).to_string()
    }

    /// `wenlan fix <page> --text <text>` against a daemon giving `answers`
    /// in turn: what it said, and the requests it sent.
    async fn fix(
        answers: Vec<String>,
        page_arg: &str,
        text: &str,
        format: ResolvedFormat,
    ) -> (Result<String>, Vec<String>) {
        let keys = tempfile::tempdir().unwrap();
        std::fs::write(
            wenlan_types::person_key::path_in(keys.path()),
            "5e".repeat(32),
        )
        .unwrap();
        let (base, served) = daemon_answering(answers);
        let client = WenlanClient::for_test(&base).with_person_key_root(keys.path());
        let said = run(&client, page_arg, text, "Fix the spelling.", format).await;
        let context = super::super::receipt::opener(&base)
            .command_context()
            .unwrap();
        drop(client);
        let mut seen = served.join().unwrap();
        seen.push(context);
        (said, seen)
    }

    #[tokio::test]
    async fn a_fix_sends_the_exact_place_as_the_person_and_says_both_lines_and_the_undo() {
        let answers = vec![
            list(vec![page("active")]),
            read("active"),
            status("codex"),
            json!({"version": 5, "replacement": "March", "tool": "codex"}).to_string(),
            json!({"corrected": [], "left": [], "pages_to_check": []}).to_string(),
        ];
        let (said, seen) = fix(answers, "Atlas", "Marhc", ResolvedFormat::Table).await;
        let code = wenlan_types::undo::undo_code("page", "page_atlas", 5);
        // The source is asked about after the page, as the person too.
        assert!(
            seen[4].starts_with("post /api/pages/page_atlas/fix/source"),
            "{}",
            seen[4]
        );
        assert!(
            seen[4].contains("x-wenlan-caller: person\r\n"),
            "{}",
            seen[4]
        );
        let context = &seen[5];
        assert!(context.contains("WENLAN_HOST"), "{context}");
        assert_eq!(
            said.unwrap(),
            format!(
                "Fixed \"Project Atlas\" with Codex.\nBefore: Atlas ships in Marhc, after the beta.\nAfter:  Atlas ships in March, after the beta.\nUndo:   wenlan undo {code}{context}"
            )
        );
        assert!(
            seen[0].starts_with("get /api/pages?status=active&knowledge_only=true&"),
            "{}",
            seen[0]
        );
        assert!(seen[2].starts_with("get /api/status "), "{}", seen[2]);
        let sent = &seen[3];
        // The tool named before sending is the one sent.
        assert!(
            sent.starts_with("post /api/pages/page_atlas/fix?tool=codex "),
            "{sent}"
        );
        assert!(sent.contains("x-wenlan-caller: person\r\n"), "{sent}");
        assert!(sent.contains(&format!("x-wenlan-person-key: {}\r\n", "5e".repeat(32))));
        let start = CONTENT.find("Marhc").unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(sent.rsplit('\n').next().unwrap()).unwrap(),
            json!({"expected_version": 4, "start": start, "end": start + 5, "text": "Marhc", "note": "Fix the spelling."})
        );
    }

    #[tokio::test]
    async fn json_gives_both_lines_and_the_undo() {
        let answers = vec![
            read("active"),
            status("claude-code"),
            json!({"version": 5, "replacement": "March"}).to_string(),
        ];
        let (said, _) = fix(answers, "page_atlas", "Marhc", ResolvedFormat::Json).await;
        let said: Value = serde_json::from_str(&said.unwrap()).unwrap();
        assert_eq!(said["after"], "Atlas ships in March, after the beta.");
        let code = wenlan_types::undo::undo_code("page", "page_atlas", 5);
        assert_eq!(said["undo"], format!("wenlan undo {code}"));
    }

    #[tokio::test]
    async fn words_not_there_or_there_twice_are_refused_before_claude_code_is_asked() {
        for (text, said) in [
            ("March", "These words aren't on the page."),
            ("Atlas", "These words are on the page 2 times,"),
        ] {
            let (refused, seen) = fix(
                vec![read("active")],
                "page_atlas",
                text,
                ResolvedFormat::Table,
            )
            .await;
            assert!(refused.unwrap_err().to_string().starts_with(said), "{text}");
            assert_eq!(seen.len(), 2, "{text}: only the read was sent");
        }
        let overlapping = only_place("a banana", "ana", "page_x").unwrap_err();
        assert!(
            overlapping.to_string().contains(" 2 times,"),
            "{overlapping}"
        );
    }

    #[tokio::test]
    async fn a_refusal_says_what_to_do_in_the_terminal() {
        let refusal =
            json!({"error": "daemon sentence", "code": "fix_page_locked", "current_version": 4});
        let (refused, _) = fix(
            vec![
                read("active"),
                status("claude-code"),
                format!("409:{refusal}"),
            ],
            "page_atlas",
            "Marhc",
            ResolvedFormat::Table,
        )
        .await;
        assert_eq!(
            refused.unwrap_err().to_string(),
            "This page is locked. Unlock it with `wenlan pages unlock page_atlas`, then run this again."
        );
        // The tool the daemon asked is named; a daemon that doesn't say
        // gets the tool the terminal named.
        for (tool, said) in [
            (json!("codex"), "Codex is turned off in Wenlan. Turn it on with `wenlan agents edit codex --enabled true`, then run this again."),
            (json!(null), "Claude Code is turned off in Wenlan. Turn it on with `wenlan agents edit claude-code --enabled true`, then run this again."),
        ] {
            let refusal = json!({"error": "daemon sentence", "code": "fix_tool_turned_off", "tool": tool});
            let (refused, _) = fix(
                vec![read("active"), status("claude-code"), format!("409:{refusal}")],
                "page_atlas",
                "Marhc",
                ResolvedFormat::Table,
            )
            .await;
            assert_eq!(refused.unwrap_err().to_string(), said);
        }
        // A Wenlan from before `wenlan fix` has no route for it.
        let (older, _) = fix(
            vec![
                read("active"),
                status("claude-code"),
                r#"404:{"error":"not found"}"#.to_string(),
            ],
            "page_atlas",
            "Marhc",
            ResolvedFormat::Table,
        )
        .await;
        assert!(older
            .unwrap_err()
            .to_string()
            .contains("Run `wenlan restart`"),);
    }

    /// No tool to ask, held back or none: the terminal says why and what to
    /// do, and sends nothing.
    #[tokio::test]
    async fn with_no_tool_to_ask_nothing_is_sent_and_the_reason_is_said() {
        for (status, said) in [
            (
                json!({"is_running": true, "fix_tool": "none", "fix_codex_held_back": true}),
                "Codex is installed, but Wenlan couldn't make sure it stays out of your files, so it isn't used. Install or sign in to Claude Code, then run this again.",
            ),
            (
                json!({"is_running": true, "fix_tool": "none"}),
                "Neither Claude Code nor Codex can be used here. Install or sign in to Claude Code, then run this again.",
            ),
        ] {
            let (refused, seen) = fix(
                vec![read("active"), status.to_string()],
                "page_atlas",
                "Marhc",
                ResolvedFormat::Table,
            )
            .await;
            assert_eq!(refused.unwrap_err().to_string(), said);
            assert!(!seen.iter().any(|line| line.starts_with("post ")), "{seen:?}");
        }
    }

    /// A Wenlan without `fix_tool` asks Claude Code alone: the terminal says
    /// so, sends no tool, and names Claude Code, never a placeholder.
    #[tokio::test]
    async fn an_older_wenlan_is_asked_for_claude_code_by_name() {
        let refusal = json!({"error": "daemon sentence", "code": "fix_tool_turned_off"});
        let (refused, seen) = fix(
            vec![
                read("active"),
                json!({"is_running": true}).to_string(),
                format!("409:{refusal}"),
            ],
            "page_atlas",
            "Marhc",
            ResolvedFormat::Table,
        )
        .await;
        assert_eq!(
            refused.unwrap_err().to_string(),
            "Claude Code is turned off in Wenlan. Turn it on with `wenlan agents edit claude-code --enabled true`, then run this again."
        );
        assert!(
            seen[2].starts_with("post /api/pages/page_atlas/fix "),
            "{}",
            seen[2]
        );
    }

    #[tokio::test]
    async fn an_archived_page_says_it_is_archived() {
        let (by_title, seen) = fix(
            vec![list(vec![]), list(vec![page("archived")])],
            "Atlas",
            "Marhc",
            ResolvedFormat::Table,
        )
        .await;
        assert_eq!(by_title.unwrap_err().to_string(), ARCHIVED);
        assert!(
            seen[1].starts_with("get /api/pages?status=archived&knowledge_only=true&"),
            "{}",
            seen[1]
        );
        let (by_id, _) = fix(
            vec![read("archived")],
            "page_atlas",
            "Marhc",
            ResolvedFormat::Table,
        )
        .await;
        assert_eq!(by_id.unwrap_err().to_string(), ARCHIVED);
    }
}
