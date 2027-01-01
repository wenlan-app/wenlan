// SPDX-License-Identifier: Apache-2.0
//! Page, memory and source commands that are the MCP tools under CLI names:
//! `write_page` is `wenlan pages write`, `forget` is `wenlan memories forget`.
//! Each one calls the tool itself (see `tool.rs`), so the rules a tool enforces
//! for an AI tool hold here too. What the CLI adds is what a person at a
//! terminal needs: a page named by its title, the current version looked up for
//! them, and a question before anything is deleted.

use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use clap::Subcommand;
use serde_json::{json, Value};

use wenlan_types::page_files::{FindPageFileResponse, PageFile, PageFileState, PageFilesResponse};

use super::tool::{Caller, Session};
use crate::output::ResolvedFormat;

#[derive(Subcommand, Debug)]
pub enum PageToolAction {
    /// Print a page: its title, text and sources (the read_page tool).
    Read {
        /// The page's title, part of it, or its id.
        page: String,
    },
    /// Create a page, or replace the text of an existing one (the write_page tool). Text comes from --file or stdin.
    Write {
        /// An existing page to replace: its title, part of it, or its id. Leave out to create a page.
        page: Option<String>,
        /// Title for a new page.
        #[arg(long)]
        title: Option<String>,
        /// Read the text from this file instead of stdin.
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,
        /// One-sentence summary.
        #[arg(long)]
        summary: Option<String>,
        /// Add a saved source an existing page relies on, by its id (a saved link's id is its address). Repeat for more.
        #[arg(long = "source", value_name = "ID", requires = "page")]
        sources: Vec<String>,
    },
    /// Change a page's title; links to it follow (the rename_page tool).
    Rename {
        /// The page's title, part of it, or its id.
        page: String,
        /// The new title.
        title: String,
    },
    /// Delete a page (the delete_page tool). Asks first.
    Delete {
        /// The page's title, part of it, or its id.
        page: String,
        /// Do not ask.
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Move a page into a folder; "" is the top level (the move_page tool).
    Move {
        /// The page's title, part of it, or its id.
        page: String,
        /// Destination folder path.
        folder: String,
    },
    /// Rename a folder; its pages, drafts and files follow (the rename_folder tool).
    RenameFolder {
        /// The folder's path, such as guides/mac.
        folder: String,
        /// The new name: one name, not a path.
        name: String,
    },
    /// Delete a folder; its pages move to Archived pages (the delete_folder tool). Asks first.
    DeleteFolder {
        /// The folder's path, such as guides/mac.
        folder: String,
        /// Do not ask. A folder with pages you wrote is then left alone.
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// List a page's versions, newest first (the get_page_revisions tool).
    History {
        /// The page's title, part of it, or its id.
        page: String,
    },
    /// Put an earlier version of a page back (the restore_page_version tool).
    Restore {
        /// The page's title, part of it, or its id.
        page: String,
        /// The version to put back, as `wenlan pages history` lists it.
        version: i64,
    },
    /// Show the pages this page links to and the pages linking to it (the get_page_links tool).
    Links {
        /// The page's title, part of it, or its id.
        page: String,
    },
    /// Check the original files a page names (the page_files tool).
    Files {
        /// The page's title, part of it, or its id.
        page: String,
        /// The card is still right for this changed file: its path or the card's title.
        #[arg(long, value_name = "FILE", conflicts_with_all = ["stop", "find"])]
        fine: Option<String>,
        /// Do not follow this file any more.
        #[arg(long, value_name = "FILE", conflicts_with = "find")]
        stop: Option<String>,
        /// Look for this missing file near where it was.
        #[arg(long, value_name = "FILE")]
        find: Option<String>,
    },
    /// Make a page follow another page, or check or stop it (the page_basis tool).
    /// `wenlan follow` is the short way.
    /// When the other page changes, steep brings this one in line; a locked
    /// page waits for your review.
    #[command(hide = true)]
    Basis {
        /// mark: follow it; diff: what it said then and says now; confirm: this
        /// page still holds; remove: stop following.
        #[arg(value_enum)]
        action: BasisAction,
        /// The page that follows: its title, part of it, or its id.
        page: String,
        /// The page it follows: its title, part of it, or its id.
        basis: String,
    },
}

/// `wenlan pages basis` actions, the page_basis tool's own.
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum BasisAction {
    Mark,
    Diff,
    Confirm,
    Remove,
}

#[derive(Subcommand, Debug)]
pub enum MemoryAction {
    /// Show a memory and its original note when available.
    Show {
        /// The memory's id.
        id: String,
    },
    /// Decide what to keep when AI tools disagree.
    Decide,
    /// List captures waiting for review (the list_pending tool).
    Pending {
        /// Max results.
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
    },
    /// Confirm a pending memory (the confirm_memory tool).
    Confirm {
        /// The memory's id, as `wenlan memories` prints it.
        id: String,
    },
    /// Delete a memory (the forget tool). Asks first.
    Forget {
        /// The memory's id, as `wenlan memories` prints it.
        id: String,
        /// Do not ask.
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Show how a memory changed over time (the get_memory_revisions tool).
    History {
        /// The memory's id.
        id: String,
    },
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadSourceKind {
    File,
    Webpage,
}

/// `wenlan sources read`: arguments of the read_source tool.
#[derive(clap::Args, Debug)]
pub struct ReadSourceArgs {
    /// The source's id.
    pub source_id: String,
    /// What the source is.
    #[arg(long, value_enum, default_value_t = ReadSourceKind::File)]
    pub kind: ReadSourceKind,
    /// Start at this character.
    #[arg(long, default_value_t = 0)]
    pub offset: usize,
    /// Max characters to print (1 to 16000).
    #[arg(long, default_value_t = 8000)]
    pub limit: usize,
}

pub(super) fn looks_like_page_id(text: &str) -> bool {
    (text.starts_with("page_") || text.starts_with("concept_"))
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Pick the one page `wanted` names out of `pages` (`list_pages` rows): an
/// exact title first, else the only title containing it. Never a silent pick
/// between two.
pub fn pick_page(pages: &[Value], wanted: &str) -> Result<String> {
    let title = |page: &Value| {
        page.get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let id = |page: &Value| {
        page.get("page_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let needle = wanted.to_lowercase();
    let exact: Vec<&Value> = pages
        .iter()
        .filter(|p| title(p).to_lowercase() == needle)
        .collect();
    let matches: Vec<&Value> = if exact.is_empty() {
        pages
            .iter()
            .filter(|p| title(p).to_lowercase().contains(&needle))
            .collect()
    } else {
        exact
    };
    match matches.as_slice() {
        [] => bail!("No page is titled '{wanted}'. List them with: wenlan pages"),
        [one] => Ok(id(one)),
        many => {
            let mut message = format!(
                "'{wanted}' matches {} pages. Use the full title or the id:\n",
                many.len()
            );
            for page in many.iter().take(10) {
                message.push_str(&format!("  {}  {}\n", id(page), title(page)));
            }
            bail!("{}", message.trim_end())
        }
    }
}

pub(super) fn resolve_page(session: &mut Session, caller: &Caller, wanted: &str) -> Result<String> {
    if looks_like_page_id(wanted) {
        return Ok(wanted.to_string());
    }
    let mut pages = Vec::new();
    let mut offset = 0;
    loop {
        let mut arguments = json!({ "limit": 200, "offset": offset });
        if let Some(space) = &caller.space {
            arguments["space"] = json!(space);
        }
        let batch = session.read_json("list_pages", arguments)?;
        let rows = batch
            .get("pages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let got = rows.len();
        pages.extend(rows);
        if got < 200 {
            break;
        }
        offset += got;
    }
    pick_page(&pages, wanted)
}

/// The folder paths `wanted` needs that `existing` lacks, outermost first.
pub fn missing_folders(existing: &[String], wanted: &str) -> Vec<(String, String)> {
    let mut missing = Vec::new();
    let mut parent = String::new();
    for name in wanted.split('/').filter(|part| !part.is_empty()) {
        let path = if parent.is_empty() {
            name.to_string()
        } else {
            format!("{parent}/{name}")
        };
        if !existing.iter().any(|have| have == &path) {
            missing.push((name.to_string(), parent.clone()));
        }
        parent = path;
    }
    missing
}

/// Make the destination folder when it is not there yet, as `mkdir -p` would.
fn ensure_folder(session: &mut Session, folder: &str) -> Result<()> {
    if folder.trim_matches('/').is_empty() {
        return Ok(());
    }
    let listed = session.call_json("list_folders", json!({}))?;
    let existing: Vec<String> = listed
        .get("folders")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row.get("path").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    for (name, parent_path) in missing_folders(&existing, folder) {
        session.call_text(
            "create_folder",
            json!({ "name": name, "parent_path": parent_path }),
        )?;
    }
    Ok(())
}

pub(super) fn read_page(session: &mut Session, page_id: &str) -> Result<Value> {
    let answer = session.call_json("read_page", json!({ "page_id": page_id }))?;
    answer
        .get("page")
        .cloned()
        .ok_or_else(|| anyhow!("read_page returned no page for {page_id}"))
}

pub(super) fn version_of(page: &Value) -> Result<i64> {
    page.get("version")
        .and_then(Value::as_i64)
        .ok_or_else(|| anyhow!("the page has no version"))
}

pub(super) fn title_of(page: &Value) -> &str {
    page.get("title").and_then(Value::as_str).unwrap_or("")
}

/// Ask before deleting or removing (`verb` is the word the command uses).
/// Without a terminal there is nobody to ask, so the command refuses and
/// names the flag.
pub(crate) fn confirm(question: &str, yes: bool, verb: &str) -> Result<bool> {
    if yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        bail!("{question} Pass --yes to {verb} without being asked.");
    }
    eprint!("{question} [y/N] ");
    std::io::stderr().flush().ok();
    let mut answer = String::new();
    std::io::stdin()
        .read_line(&mut answer)
        .context("read the answer")?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

fn text_input(file: Option<&PathBuf>) -> Result<String> {
    let text = match file {
        Some(path) => {
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?
        }
        None => {
            if std::io::stdin().is_terminal() {
                bail!("Give the page text with --file <PATH>, or pipe it in.");
            }
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .context("read stdin")?;
            text
        }
    };
    if text.trim().is_empty() {
        bail!("The page text is empty.");
    }
    Ok(text)
}

/// The page's sources with the new ones after them, so `[n]` numbers in its
/// text keep their meaning.
fn with_sources(current: Option<&Vec<Value>>, added: Vec<String>) -> Value {
    let mut sources = current.cloned().unwrap_or_default();
    for source in added.into_iter().map(Value::from) {
        if !sources.contains(&source) {
            sources.push(source);
        }
    }
    Value::Array(sources)
}

/// One line for a person from the write_page tool's reply, which is written
/// for an AI tool (an id and `key: value` lines). A reply in any other shape
/// is shown as it is.
fn written_line(text: &str) -> String {
    let field = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix(": "))
            .map(str::trim)
    };
    if text.starts_with("Page unchanged") {
        return "Nothing changed: the page already has this text.".to_owned();
    }
    let verb = if text.starts_with("Created page") {
        "Created"
    } else if text.starts_with("Refreshed page") || text.starts_with("Updated page") {
        "Updated"
    } else {
        return text.to_owned();
    };
    match field("space") {
        Some(space) if !space.is_empty() => format!("{verb} the page in {space}."),
        _ => format!("{verb} the page."),
    }
}

/// One line (or the two texts, for diff) for a person from the page_basis
/// tool's reply.
fn basis_as_text(action: BasisAction, page: &str, basis: &str, text: &str) -> String {
    let value = super::tool::json_in(text).ok();
    match action {
        BasisAction::Mark => format!(
            "\"{page}\" now follows \"{basis}\". When it changes, steep brings this page in line; \
             a locked page waits for your review.\n"
        ),
        BasisAction::Confirm => format!("\"{page}\" still holds after \"{basis}\" changed.\n"),
        BasisAction::Remove => format!("\"{page}\" no longer follows \"{basis}\".\n"),
        BasisAction::Diff => {
            let field = |key: &str| {
                value
                    .as_ref()
                    .and_then(|v| v.get(key))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            };
            match (field("from_content"), field("to_content")) {
                (Some(then), Some(now)) => format!(
                    "What \"{basis}\" said when \"{page}\" last agreed with it:\n\n{then}\n\n\
                     What it says now:\n\n{now}\n"
                ),
                _ => format!("{text}\n"),
            }
        }
    }
}

/// The path of the one file `wanted` names, by its path or its card's title.
fn pick_file(files: &[PageFile], wanted: &str) -> Result<String> {
    if let Some(file) = files.iter().find(|file| file.path == wanted) {
        return Ok(file.path.clone());
    }
    let needle = wanted.to_lowercase();
    let of_card: Vec<&PageFile> = files
        .iter()
        .filter(|file| file.card.to_lowercase() == needle)
        .collect();
    match of_card.as_slice() {
        [] => bail!(
            "This page names no original file '{wanted}'. See them with: wenlan pages files <page>"
        ),
        [one] => Ok(one.path.clone()),
        many => bail!(
            "'{wanted}' has {} files. Name one by its path:\n{}",
            many.len(),
            many.iter()
                .map(|file| format!("  {}", file.path))
                .collect::<Vec<_>>()
                .join("\n")
        ),
    }
}

/// Where a file that a page names is now.
fn found_as_text(path: &str, found: &FindPageFileResponse, home: Option<&Path>) -> String {
    if found.found.is_empty() {
        return "Not found near where it was. If you know where it is, replace the old path on the page."
            .into();
    }
    // With another place beside it, the person sees both and decides.
    if found.only_where_named(path, home) {
        return format!("Found where the page says:\n  {}", found.found[0]);
    }
    format!(
        "Found here. Replace the old path on the page with:\n  {}",
        found.found.join("\n  ")
    )
}

/// The files that need a look, and how many do not.
fn files_as_text(files: &[PageFile]) -> String {
    if files.is_empty() {
        return "This page names no original file.\n".into();
    }
    let mut out = String::new();
    let mut fine = 0;
    let (mut changed, mut missing, mut unseen) = (false, false, false);
    for file in files {
        let word = match file.state {
            PageFileState::Ok if file.not_checked == 0 => {
                let told =
                    file.dropped.is_some() || file.said.is_some() || !file.new_files.is_empty();
                fine += usize::from(!told);
                continue;
            }
            PageFileState::Ok => "Partly checked",
            PageFileState::Changed => "Changed",
            PageFileState::Missing => "Missing",
            PageFileState::NotHere => "Not on this computer",
            PageFileState::Unreadable => "Could not be checked",
            PageFileState::Stopped => "Not followed",
        };
        changed |= file.state == PageFileState::Changed;
        missing |= file.state == PageFileState::Missing;
        unseen |= matches!(
            file.state,
            PageFileState::NotHere | PageFileState::Unreadable
        );
        out.push_str(&format!("{word}: {}\n  {}\n", file.card, file.path));
        if !file.changed_files.is_empty() {
            out.push_str(&format!("  {}\n", file.changed_files.join(", ")));
        }
        if let Some(limit) = not_checked_text(file) {
            out.push_str(&format!("  {limit}\n"));
        }
    }
    for file in files {
        if !file.new_files.is_empty() {
            out.push_str(&format!(
                "{}: new since it was last fine: {}\n",
                file.card,
                file.new_files.join(", ")
            ));
        }
        // This page's own words, and another page's reason. Its own card's
        // `Dropped` line is both, so it is said once.
        let elsewhere = file.dropped_elsewhere();
        let here = match elsewhere {
            Some(_) => file.said.clone(),
            None => file.dropped_text().or_else(|| file.said.clone()),
        };
        let told: Vec<String> = here.into_iter().chain(elsewhere).collect();
        for why in &told {
            out.push_str(&format!("{}: {why}\n", file.card));
        }
        // Two cards can share a title, so the path stands with the reason.
        if !told.is_empty() {
            out.push_str(&format!("  {}\n", file.path));
        }
    }
    out.push_str(&match (fine, out.is_empty()) {
        (0, _) => String::new(),
        (1, true) => "The file is fine.\n".into(),
        (all, true) => format!("All {all} files are fine.\n"),
        (1, false) => "1 other is fine.\n".into(),
        (rest, false) => format!("{rest} others are fine.\n"),
    });
    for file in files.iter().filter(|file| !file.also_in.is_empty()) {
        let pages: Vec<String> = file
            .also_in
            .iter()
            .map(|page| match &page.said {
                Some(said) => format!("{} ({}: {said})", page.title, page.card),
                None => page.title.clone(),
            })
            .collect();
        out.push_str(&format!("{} is also in: {}\n", file.card, pages.join(", ")));
    }
    if changed {
        out.push_str("If the page is still right, say so with --fine <FILE>.\n");
    }
    if missing {
        out.push_str("Look for a missing file with --find <FILE>, or stop following it with --stop <FILE>.\n");
    }
    if unseen {
        out.push_str(
            "If a file should be here, connect its disk or correct its path on the card.\n",
        );
    }
    out
}

/// What a very big folder leaves unchecked.
fn not_checked_text(file: &PageFile) -> Option<String> {
    (file.not_checked > 0).then(|| {
        format!(
            "This folder is very big: changes to {} of its files are not noticed.",
            file.not_checked
        )
    })
}

/// What `--fine` did: a stopped file that is still gone is followed, but not fine.
fn followed_as_text(file: &PageFile) -> String {
    if file.state == PageFileState::Ok {
        let mut out = "Done. Wenlan follows the file as it is now.".to_owned();
        if !file.new_files.is_empty() {
            out.push_str(" It now also holds: ");
            out.push_str(&file.new_files.join(", "));
        }
        if let Some(limit) = not_checked_text(file) {
            out.push_str(&format!("\n{limit}"));
        }
        return out;
    }
    format!(
        "Wenlan follows this file again.\n{}",
        files_as_text(std::slice::from_ref(file)).trim_end()
    )
}

fn show(format: ResolvedFormat, quiet: bool, text: &str) -> Result<()> {
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => match super::tool::json_in(text) {
            Ok(value) => println!("{}", serde_json::to_string_pretty(&value)?),
            Err(_) => println!(
                "{}",
                serde_json::to_string_pretty(&json!({ "text": text }))?
            ),
        },
        ResolvedFormat::Table => println!("{text}"),
    }
    Ok(())
}

fn caller_host(caller: &Caller) -> &str {
    caller
        .host
        .as_deref()
        .unwrap_or(crate::client::DEFAULT_HOST)
}

/// The code in the Undo line a tool's reply ends with, if it has one.
fn undo_code_in(text: &str) -> Option<String> {
    let line = text.lines().rev().find(|line| line.starts_with("Undo "))?;
    line.rsplit_once(" undo ")
        .and_then(|(_, code)| code.split_whitespace().next().map(str::to_owned))
}

/// A tool's reply as `show` takes it for JSON: with an undo, the reply and the
/// command that undoes it.
fn reply_with_undo(caller: &Caller, text: String, undo: Option<String>) -> Result<String> {
    if undo.is_none() {
        return Ok(text);
    }
    let reply = json!({ "text": text });
    Ok(super::receipt::json(&reply, caller_host(caller), undo)?.to_string())
}

/// The warning lines of a page tool's reply, which a receipt has no place for.
pub(super) fn warnings_in(text: &str) -> String {
    text.lines()
        .filter(|line| line.starts_with("warning: "))
        .map(|line| format!("{line}\n"))
        .collect()
}

pub(super) fn page_receipt(
    caller: &Caller,
    id: &str,
    title: &str,
    action: &str,
    before: Option<&str>,
    scope: Option<String>,
) -> String {
    let mut item = wenlan_types::receipt::page_saved(
        id,
        title,
        Some(action),
        scope,
        false,
        "Terminal",
        &super::receipt::opener(caller_host(caller)),
    );
    item.before = before.map(str::to_owned);
    super::receipt::text(vec![item])
}

fn write_receipt(
    host: &str,
    text: &str,
    card: Option<wenlan_types::receipt::UpdatedCard>,
) -> String {
    let mut out = card
        .map(|mut card| {
            // The card comes from another program without which Wenlan it is for.
            for item in &mut card.items {
                item.undo_context = super::receipt::opener(host).command_context();
            }
            super::receipt::text(card.items)
        })
        .unwrap_or_else(|| written_line(text));
    if out == text {
        return out;
    }
    let count = |value: &str| value.split_whitespace().next()?.parse::<usize>().ok();
    let held = ["\nsentence_proposals: ", "\nedits_not_applied: "]
        .iter()
        .any(|field| text.contains(field));
    if held && text.starts_with("Page unchanged") {
        out = "Nothing changed yet.".into();
    }
    for line in text
        .lines()
        .take_while(|line| !line.starts_with("Wenlan · "))
    {
        if let Some(warning) = line.strip_prefix("warning: ") {
            // The edits themselves are listed below.
            if text.contains("\nedits_not_applied: ")
                && warning.contains("were not applied because they touch the person's sentences")
            {
                continue;
            }
            // Name the terminal's own way to add a source, not the AI tool's.
            let warning = match warning.split_once(" If the page relies on them, ") {
                Some((links, how)) => {
                    let when = if how.starts_with("wait until") {
                        "To add one once this text is accepted"
                    } else {
                        "To add one"
                    };
                    format!("{links} {when}, write this page again with --source and its id.")
                }
                None => warning.to_owned(),
            };
            out.push_str(&format!("\nWarning: {}", super::skills::one_line(&warning)));
        } else if let Some(n) = line.strip_prefix("sentence_proposals: ").and_then(count) {
            out.push_str(&format!("\nSentence changes waiting for your OK: {n}."));
        } else if let Some(n) = line.strip_prefix("edits_not_applied: ").and_then(count) {
            out.push_str(&format!(
                "\nChanges not applied: {n}. Your sentences were kept."
            ));
        } else if line.starts_with("- kept ") {
            let detail = line
                .rsplit_once("; waits for the person as proposal ")
                .map_or_else(
                    || {
                        line.replace(
                            &format!("; {}", wenlan_types::responses::EDIT_DROPPED),
                            ". Left out: its facts did not change, or the line is on the page more than once.",
                        )
                    },
                    |(edit, _)| format!("{edit}. Waiting for your OK."),
                );
            out.push('\n');
            out.push_str(&super::skills::one_line(&detail));
        }
    }
    out
}

pub fn run_pages(
    action: PageToolAction,
    caller: &Caller,
    format: ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    let mut session = Session::start_for_pages(caller)?;
    match action {
        PageToolAction::Read { page } => {
            let id = resolve_page(&mut session, caller, &page)?;
            let text = session.read_whole_page(&id)?;
            if quiet {
                return Ok(());
            }
            match format {
                ResolvedFormat::Json => show(format, quiet, &text)?,
                ResolvedFormat::Table => print!("{}", page_as_text(&super::tool::json_in(&text)?)),
            }
        }
        PageToolAction::Write {
            page,
            title,
            file,
            summary,
            sources,
        } => {
            let content = text_input(file.as_ref())?;
            let mut arguments = json!({ "content": content });
            if let Some(summary) = summary {
                arguments["summary"] = json!(summary);
            }
            match page {
                Some(page) => {
                    if title.is_some() {
                        bail!("--title names a new page. To change this page's title use: wenlan pages rename");
                    }
                    let id = resolve_page(&mut session, caller, &page).map_err(|error| {
                        if error.to_string().starts_with("No page is titled") {
                            error.context(format!(
                                "There is no page \"{page}\" to replace. For a new page: wenlan pages write --title \"{page}\""
                            ))
                        } else {
                            error
                        }
                    })?;
                    let current = read_page(&mut session, &id)?;
                    arguments["page_id"] = json!(id);
                    arguments["expected_version"] = json!(version_of(&current)?);
                    // A page built from sources refuses a write that drops them.
                    arguments["source_memory_ids"] = with_sources(
                        current.get("source_memory_ids").and_then(Value::as_array),
                        sources,
                    );
                }
                None => {
                    let title = title.ok_or_else(|| anyhow!("A new page needs --title."))?;
                    arguments["title"] = json!(title);
                    if let Some(space) = &caller.space {
                        arguments["space"] = json!(space);
                    }
                }
            }
            let (text, card) = session.call_text_and_card("write_page", arguments)?;
            match format {
                ResolvedFormat::Table => show(
                    format,
                    quiet,
                    &write_receipt(caller_host(caller), &text, card),
                )?,
                ResolvedFormat::Json => {
                    let undo = card
                        .and_then(|card| card.items.into_iter().find_map(|item| item.undo_code));
                    show(format, quiet, &reply_with_undo(caller, text, undo)?)?
                }
            }
        }
        PageToolAction::Files {
            page,
            fine,
            stop,
            find,
        } => {
            let id = resolve_page(&mut session, caller, &page)?;
            let listed =
                session.call_text("page_files", json!({ "page_id": id, "action": "list" }))?;
            let files: PageFilesResponse = serde_json::from_value(super::tool::json_in(&listed)?)?;
            let asked = [("fine", fine), ("stop", stop), ("find", find)]
                .into_iter()
                .find_map(|(action, file)| file.map(|file| (action, file)));
            let Some((action, wanted)) = asked else {
                return match format {
                    ResolvedFormat::Json => show(format, quiet, &listed),
                    ResolvedFormat::Table => {
                        show(format, quiet, files_as_text(&files.files).trim_end())
                    }
                };
            };
            let path = pick_file(&files.files, &wanted)?;
            let text = session.call_text(
                "page_files",
                json!({ "page_id": id, "action": action, "path": path }),
            )?;
            if format == ResolvedFormat::Json {
                return show(format, quiet, &text);
            }
            let line = match action {
                "fine" => {
                    let file: PageFile = serde_json::from_value(super::tool::json_in(&text)?)?;
                    followed_as_text(&file)
                }
                "stop" => {
                    "Wenlan no longer follows this file. To follow it again use --fine.".to_owned()
                }
                _ => {
                    let found: FindPageFileResponse =
                        serde_json::from_value(super::tool::json_in(&text)?)?;
                    found_as_text(&path, &found, dirs::home_dir().as_deref())
                }
            };
            show(format, quiet, &line)?;
        }
        PageToolAction::Rename { page, title } => {
            let id = resolve_page(&mut session, caller, &page)?;
            let current = read_page(&mut session, &id)?;
            let text = session.call_text(
                "rename_page",
                json!({ "page_id": id, "title": title, "expected_version": version_of(&current)? }),
            )?;
            if !quiet && format == ResolvedFormat::Table && title.trim() != title_of(&current) {
                println!(
                    "{}",
                    page_receipt(
                        caller,
                        &id,
                        title.trim(),
                        "renamed",
                        Some(title_of(&current)),
                        None
                    )
                );
                // Only the part after the title can contain link counts.
                if let Some((_, details)) = text.rsplit_once("\" (version ") {
                    if let Some((_, extra)) = details.rsplit_once("). Other pages ") {
                        println!("Other pages {}", extra.lines().next().unwrap_or_default());
                    }
                }
            } else {
                show(format, quiet, &text)?;
            }
        }
        PageToolAction::Delete { page, yes } => {
            let id = resolve_page(&mut session, caller, &page)?;
            let current = read_page(&mut session, &id)?;
            if !yes && !std::io::stdin().is_terminal() {
                bail!(
                    "Nobody can answer here, so \"{}\" was not deleted. `--yes` deletes a page an \
                     AI tool wrote. One you wrote needs your yes: run this in your own terminal.",
                    title_of(&current)
                );
            }
            if !confirm(
                &format!("Delete the page \"{}\"?", title_of(&current)),
                yes,
                "delete",
            )? {
                if !quiet {
                    println!("Nothing deleted.");
                }
                return Ok(());
            }
            let text = session
                .call_text("delete_page", json!({ "page_id": id }))
                .map_err(|refused| {
                    let said = refused.to_string();
                    let theirs = said.contains("so only they can remove it")
                        || (said == wenlan_types::responses::PAGE_STOPPED
                            && super::person_way::is_the_persons(caller));
                    let in_space = caller.space.is_some()
                        || std::env::var("WENLAN_SPACE").is_ok_and(|name| !name.trim().is_empty());
                    let without = match (yes, in_space) {
                        (true, true) => "`--yes` and without a Space (`--space` or WENLAN_SPACE)",
                        (true, false) => "`--yes`",
                        (false, true) => "a Space (`--space` or WENLAN_SPACE)",
                        (false, false) if theirs => {
                            return anyhow!("{refused:#}{}", opened_by_an_ai_tool())
                        }
                        (false, false) => return refused,
                    };
                    if !theirs {
                        return refused;
                    }
                    anyhow!(
                        "Only a person can delete a page that may hold their own writing. Run it again without {without}, in your own terminal. Nothing was changed."
                    )
                })?;
            // The reply starts with the page's title, so only its end tells.
            if text.ends_with(" is not active; nothing was archived.")
                || text.ends_with(" is already archived.")
            {
                if format == ResolvedFormat::Json {
                    show(format, quiet, &text)?;
                }
                bail!("{text}");
            }
            eprint!("{}", warnings_in(&text));
            let text: String = text
                .split_inclusive('\n')
                .filter(|line| !line.starts_with("warning: "))
                .collect();
            let code = undo_code_in(&text);
            if !quiet && format == ResolvedFormat::Table {
                let undoable = code.is_some();
                println!(
                    "{}",
                    removed_receipt(caller_host(caller), &id, title_of(&current), code)
                );
                if !undoable && text.contains("Its history is kept") {
                    println!("Its history is kept; you can restore it from the archive.");
                }
            } else {
                show(format, quiet, &reply_with_undo(caller, text, code)?)?;
            }
        }
        PageToolAction::RenameFolder { folder, name } => {
            let folder = folder.trim_matches('/');
            let text =
                session.call_text("rename_folder", json!({ "path": folder, "name": name }))?;
            let now = super::tool::json_in(&text)
                .ok()
                .and_then(|v| v.get("path").and_then(Value::as_str).map(str::to_string));
            match now {
                Some(now) if now == folder && format == ResolvedFormat::Table => show(
                    format,
                    quiet,
                    "The folder already has that name. Nothing changed.",
                )?,
                Some(now) if !quiet && format == ResolvedFormat::Table => {
                    println!("Renamed the folder {folder} to {now}.")
                }
                _ => show(format, quiet, &text)?,
            }
        }
        PageToolAction::DeleteFolder { folder, yes } => {
            let folder = folder.trim_matches('/');
            let mut delete = |archive_pages: bool| {
                session.call_text(
                    "delete_folder",
                    json!({ "path": folder, "archive_pages": archive_pages }),
                )
            };
            let text = match delete(yes) {
                Err(refused) => {
                    if !agreed_to_archive(folder, &refused, quiet)?.ok_or(refused)? {
                        return Ok(());
                    }
                    delete(true)?
                }
                Ok(text) => text,
            };
            let result = super::tool::json_in(&text).ok();
            match result {
                Some(result)
                    if format == ResolvedFormat::Table
                        && result
                            .get("archived_pages")
                            .and_then(Value::as_u64)
                            .is_some() =>
                {
                    let archived = result["archived_pages"].as_u64().unwrap();
                    let drafts = result.get("drafts").and_then(Value::as_u64).unwrap_or(0);
                    show(format, quiet, &folder_deleted(folder, archived, drafts))?
                }
                _ => show(format, quiet, &text)?,
            }
        }
        PageToolAction::Move { page, folder } => {
            let id = resolve_page(&mut session, caller, &page)?;
            let current = read_page(&mut session, &id)?;
            let storage_path = current
                .get("storage_path")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    anyhow!("This page is not a file page, so it cannot be moved into a folder.")
                })?;
            ensure_folder(&mut session, &folder)?;
            let operation_id = format!(
                "cli-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let text = session.call_text(
                "move_page",
                json!({
                    "page_id": id,
                    "folder_path": folder.trim_matches('/'),
                    "expected_storage_path": storage_path,
                    "operation_id": operation_id,
                }),
            )?;
            if !quiet && format == ResolvedFormat::Table {
                let now = super::tool::json_in(&text).ok().and_then(|v| {
                    v.get("storage_path")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
                match now {
                    Some(path) if path == storage_path => {
                        println!(
                            "\"{}\" is already there. Nothing changed.",
                            title_of(&current)
                        )
                    }
                    Some(path) => println!(
                        "{}",
                        page_receipt(
                            caller,
                            &id,
                            title_of(&current),
                            "moved",
                            None,
                            Some(format!("to {path}"))
                        )
                    ),
                    None => println!("{text}"),
                }
            } else {
                show(format, quiet, &text)?;
            }
        }
        PageToolAction::History { page } => {
            let id = resolve_page(&mut session, caller, &page)?;
            let text = session.call_text("get_page_revisions", json!({ "page_id": id }))?;
            if quiet {
                return Ok(());
            }
            match format {
                ResolvedFormat::Json => show(format, quiet, &text)?,
                ResolvedFormat::Table => {
                    print!("{}", history_as_text(&super::tool::json_in(&text)?))
                }
            }
        }
        PageToolAction::Restore { page, version } => {
            let id = resolve_page(&mut session, caller, &page)?;
            let current = read_page(&mut session, &id)?;
            let text = session.call_text(
                "restore_page_version",
                json!({ "page_id": id, "version": version, "expected_version": version_of(&current)? }),
            )?;
            if !quiet && format == ResolvedFormat::Table && text.starts_with("Restored version ") {
                let current = read_page(&mut session, &id)?;
                println!(
                    "{}",
                    page_receipt(
                        caller,
                        &id,
                        title_of(&current),
                        "restored",
                        None,
                        Some(format!("version {version}"))
                    )
                );
                print!("{}", warnings_in(&text));
            } else {
                show(format, quiet, &text)?;
            }
        }
        PageToolAction::Basis {
            action,
            page,
            basis,
        } => {
            let id = resolve_page(&mut session, caller, &page)?;
            let basis_id = resolve_page(&mut session, caller, &basis)?;
            let mut arguments = json!({
                "action": match action {
                    BasisAction::Mark => "mark",
                    BasisAction::Diff => "diff",
                    BasisAction::Confirm => "confirm",
                    BasisAction::Remove => "remove",
                },
                "page_id": id,
                "basis_page_id": basis_id,
            });
            // The version is the other page's as it reads now, looked up for
            // the person; an AI tool passes the one it read.
            if matches!(action, BasisAction::Mark | BasisAction::Confirm) {
                let current = read_page(&mut session, &basis_id)?;
                arguments["version"] = json!(version_of(&current)?);
            }
            let text = session.call_text("page_basis", arguments)?;
            if quiet {
                return Ok(());
            }
            match format {
                ResolvedFormat::Json => show(format, quiet, &text)?,
                ResolvedFormat::Table => {
                    print!("{}", basis_as_text(action, &page, &basis, &text))
                }
            }
        }
        PageToolAction::Links { page } => {
            let id = resolve_page(&mut session, caller, &page)?;
            let text = session.read_text("get_page_links", json!({ "page_id": id }))?;
            if quiet {
                return Ok(());
            }
            match format {
                ResolvedFormat::Json => show(format, quiet, &text)?,
                ResolvedFormat::Table => print!("{}", links_as_text(&super::tool::json_in(&text)?)),
            }
        }
    }
    Ok(())
}

/// `forgotten` is true when the memory can still come back.
fn memory_removed(base: &str, id: &str, content: &str, forgotten: bool) -> String {
    use wenlan_types::receipt::{memory_title, UpdatedItem, UpdatedKind};
    let mut item = UpdatedItem::new(UpdatedKind::Memory, memory_title(content), "Terminal");
    item.action = Some("removed".into());
    if forgotten {
        item.set_undo(
            &super::receipt::opener(base),
            wenlan_types::undo::undo_code("memory", id, 0),
        );
    }
    super::receipt::text(vec![item])
}

fn memory_receipt(base: &str, id: &str, content: &str, action: &str) -> String {
    use wenlan_types::receipt::{memory_title, OpenItem, UpdatedItem, UpdatedKind};
    let mut item = UpdatedItem::new(UpdatedKind::Memory, memory_title(content), "Terminal");
    item.action = Some(action.into());
    (item.open_url, item.open_line) =
        super::receipt::opener(base).open_parts(&OpenItem::Memory(id));
    super::receipt::text(vec![item])
}

pub fn run_memories(
    action: MemoryAction,
    caller: &Caller,
    format: ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    let mut session = Session::start_for_pages(caller)?;
    let text = match action {
        MemoryAction::Decide => unreachable!("handled before tool-backed commands"),
        MemoryAction::Show { id } => {
            session.call_text("read_memory", json!({ "memory_id": id }))?
        }
        MemoryAction::Pending { limit } => {
            let mut arguments = json!({ "limit": limit });
            if let Some(space) = &caller.space {
                arguments["space"] = json!(space);
            }
            let text = session.call_text("list_pending", arguments)?;
            if !quiet && format == ResolvedFormat::Table {
                print!("{}", pending_as_text(&super::tool::json_in(&text)?));
                return Ok(());
            }
            text
        }
        MemoryAction::Confirm { id } => {
            let title = if !quiet && format == ResolvedFormat::Table {
                session
                    .call_text("read_memory", json!({ "memory_id": id }))
                    .ok()
                    .and_then(|v| v.split_once("\n\n").map(|(title, _)| title.to_string()))
            } else {
                None
            };
            let text = session.call_text("confirm_memory", json!({ "memory_id": id }))?;
            if text == format!("Memory {id} not found.") {
                if format == ResolvedFormat::Json {
                    show(format, quiet, &text)?;
                }
                bail!("{text}");
            }
            if text == format!("Memory {id} confirmed.") {
                if let Some(title) = title {
                    return show(
                        format,
                        quiet,
                        &memory_receipt(caller_host(caller), &id, &title, "confirmed"),
                    );
                }
            }
            text
        }
        MemoryAction::Forget { id, yes } => {
            if !confirm(&format!("Delete the memory {id}?"), yes, "delete")? {
                if !quiet {
                    println!("Nothing deleted.");
                }
                return Ok(());
            }
            let title = if !quiet && format == ResolvedFormat::Table {
                session
                    .call_text("read_memory", json!({ "memory_id": id }))
                    .ok()
                    .and_then(|v| v.split_once("\n\n").map(|(title, _)| title.to_string()))
            } else {
                None
            };
            let text = session.call_text("forget", json!({ "memory_id": id }))?;
            let forgotten = text.starts_with("Memory forgotten:");
            if forgotten || text == "Memory deleted" {
                if let Some(title) = title {
                    let receipt = memory_removed(caller_host(caller), &id, &title, forgotten);
                    return show(format, quiet, &receipt);
                }
            }
            if format == ResolvedFormat::Json {
                let undo = undo_code_in(&text);
                reply_with_undo(caller, text, undo)?
            } else {
                text
            }
        }
        MemoryAction::History { id } => {
            let text = session.call_text("get_memory_revisions", json!({ "memory_id": id }))?;
            if !quiet && format == ResolvedFormat::Table {
                if let Ok(history) = serde_json::from_value(super::tool::json_in(&text)?) {
                    print!("{}", memory_history_as_text(&history));
                    return Ok(());
                }
            }
            text
        }
    };
    show(format, quiet, &text)
}

/// A memory's versions for a person, newest first.
fn memory_history_as_text(
    history: &wenlan_types::responses::ListMemoryRevisionsResponse,
) -> String {
    let mut out = String::new();
    for entry in &history.entries {
        let by = entry
            .source_agent
            .as_deref()
            .map(|agent| format!(" · {agent}"))
            .unwrap_or_default();
        let text = if entry.content_preview.trim().is_empty() {
            &entry.title
        } else {
            &entry.content_preview
        };
        out.push_str(&format!(
            "{}{by}\n  {}\n",
            super::backup::day(entry.last_modified),
            text.split_whitespace().collect::<Vec<_>>().join(" "),
        ));
    }
    if history.entries.len() < 2 {
        out.push_str("It has no earlier versions.\n");
    }
    out
}

/// Walk every held memory. Only a person at their own terminal can decide.
pub async fn decide_memories(
    client: &crate::client::WenlanClient,
    person: bool,
    input: &mut dyn std::io::BufRead,
    output: &mut dyn Write,
) -> Result<()> {
    let held = client
        .list(Some(i64::MAX as usize), None, None, true)
        .await?;
    if held.memories.is_empty() {
        writeln!(output, "No memories are on hold.")?;
        return Ok(());
    }
    let mut decided = 0;
    let mut left = 0;
    for item in held.memories {
        let Some(memory) = client.get_memory_detail(&item.source_id).await?.memory else {
            continue;
        };
        let Some(reason) = memory.on_hold.as_deref() else {
            continue;
        };
        let disagreement = wenlan_types::memory::tool_disagreement(reason);
        let tool = disagreement.map(|(tool, _)| tool).unwrap_or("An AI tool");
        let note = disagreement
            .and_then(|(_, note)| note)
            .filter(|note| !note.trim().is_empty());
        writeln!(
            output,
            "{} remembers it differently.",
            wenlan_core::skill_registry::printable(tool)
        )?;
        let had = wenlan_types::memory::shortened(&memory.content);
        let long = had.is_some()
            || note.is_some_and(|text| wenlan_types::memory::shortened(text).is_some());
        writeln!(
            output,
            "  Wenlan has: {}",
            wenlan_core::skill_registry::printable(
                had.as_ref()
                    .map_or(memory.content.as_str(), |(text, _)| text)
            )
        )?;
        if let Some((_, omitted)) = had.as_ref() {
            let hint = if person { " Press a to show all." } else { "" };
            writeln!(output, "  … {omitted} more characters.{hint}")?;
        }
        if let Some(note) = note {
            let preview = wenlan_types::memory::shortened(note);
            writeln!(
                output,
                "  {} now says: {}",
                wenlan_core::skill_registry::printable(tool),
                wenlan_core::skill_registry::printable(
                    preview.as_ref().map_or(note, |(text, _)| text)
                )
            )?;
            if let Some((_, omitted)) = preview {
                let hint = if person { " Press a to show all." } else { "" };
                writeln!(output, "  … {omitted} more characters.{hint}")?;
            }
        } else {
            let tool = wenlan_core::skill_registry::printable(tool);
            if reason.contains("remembers it differently: ") {
                writeln!(
                    output,
                    "  {tool}'s newer note is too long to offer here; open {tool} to read it."
                )?;
            } else {
                writeln!(
                    output,
                    "  {tool} has a different note; open {tool} to read it."
                )?;
            }
        }
        if !person {
            writeln!(
                output,
                "To decide, run `wenlan memories decide` in your own terminal."
            )?;
            continue;
        }
        let mut show_all = long;
        loop {
            if note.is_some() {
                write!(
                    output,
                    "1 {}'s newer note   ",
                    wenlan_core::skill_registry::printable(tool)
                )?;
            }
            if show_all {
                writeln!(
                    output,
                    "2 What Wenlan has   3 Forget it   a Show all   Enter: later"
                )?;
            } else {
                writeln!(output, "2 What Wenlan has   3 Forget it   Enter: later")?;
            }
            output.flush()?;
            let mut choice = String::new();
            if input.read_line(&mut choice)? == 0 {
                left += 1;
                break;
            }
            if matches!(choice.trim(), "2" | "3") || (choice.trim() == "1" && note.is_some()) {
                let current = client.get_memory_detail(&item.source_id).await?;
                if !current.memory.as_ref().is_some_and(|current| {
                    !current.is_archived
                        && current.supersede_mode != "evicted"
                        && current.content == memory.content
                        && current.on_hold == memory.on_hold
                }) {
                    anyhow::bail!("This memory changed while you were deciding. Run `wenlan memories decide` again.");
                }
            }
            match choice.trim() {
                "a" if show_all => {
                    show_all = false;
                    writeln!(
                        output,
                        "  Wenlan has:\n{}",
                        wenlan_core::skill_registry::printable(&memory.content)
                    )?;
                    if let Some(note) = note {
                        writeln!(
                            output,
                            "  {} now says:\n{}",
                            wenlan_core::skill_registry::printable(tool),
                            wenlan_core::skill_registry::printable(note)
                        )?;
                    }
                }
                "" => {
                    left += 1;
                    break;
                }
                "1" if note.is_some() => {
                    match client
                        .decide_newer_memory(&item.source_id, note.unwrap(), &memory.content)
                        .await
                    {
                        Ok(()) => {
                            decided += 1;
                            writeln!(
                                output,
                                "{}\n",
                                memory_receipt(
                                    client.base_url(),
                                    &item.source_id,
                                    note.unwrap(),
                                    "updated"
                                )
                            )?;
                        }
                        Err(error) => {
                            left += 1;
                            writeln!(output, "{error}")?;
                        }
                    }
                    break;
                }
                "2" => {
                    match client.confirm_memory_as_person(&item.source_id).await {
                        Ok(result) => {
                            if !result.confirmed || !result.updated || result.rule_plan.is_some() {
                                anyhow::bail!(
                                    "The memory was not confirmed. Run `wenlan memories decide` again."
                                );
                            }
                            decided += 1;
                            writeln!(
                                output,
                                "{}\n",
                                memory_receipt(
                                    client.base_url(),
                                    &item.source_id,
                                    &memory.content,
                                    "confirmed"
                                )
                            )?;
                        }
                        Err(error) => {
                            left += 1;
                            writeln!(output, "{error}")?;
                        }
                    }
                    break;
                }
                "3" => {
                    writeln!(output, "Forgetting…")?;
                    output.flush()?;
                    if let Err(error) = client.decide_forget_memory(&item.source_id).await {
                        left += 1;
                        writeln!(output, "{error}")?;
                        break;
                    }
                    writeln!(
                        output,
                        "{}\nPress u to undo, or Enter to go on.",
                        memory_removed(client.base_url(), &item.source_id, &memory.content, true)
                    )?;
                    output.flush()?;
                    let mut undo = String::new();
                    input.read_line(&mut undo)?;
                    if undo.trim() == "u" {
                        writeln!(output, "Bringing it back…")?;
                        output.flush()?;
                        if !client
                            .restore_memory(&item.source_id)
                            .await
                            .unwrap_or(false)
                        {
                            anyhow::bail!("Could not bring the memory back. Run `wenlan memories decide` to check it.");
                        }
                        writeln!(output, "Brought it back. It is on hold again.")?;
                        left += 1;
                    } else {
                        decided += 1;
                    }
                    break;
                }
                _ => writeln!(
                    output,
                    "Choose an available number, or press Enter for later."
                )?,
            }
        }
    }
    if person && decided + left > 0 {
        if left > 0 {
            writeln!(output, "Decided {decided}. {left} left for later.")?;
        } else {
            writeln!(output, "Decided {decided}.")?;
        }
    }
    Ok(())
}

/// Whether the daemon knows this memory. Only a plain "not found" answers
/// no; any other failure leaves the question to the command itself.
pub async fn memory_is_known(client: &crate::client::WenlanClient, id: &str) -> bool {
    let answer = client.get_memory_detail(id).await;
    let not_found = answer.is_err_and(|error| {
        crate::client::refusal_status(&error) == Some(reqwest::StatusCode::NOT_FOUND)
    });
    !not_found
}

/// After a refused folder delete: `None` when it was not refused for the
/// pages it holds, otherwise whether the person agrees that they go to
/// Archived pages. The count is in the daemon's sentence.
fn agreed_to_archive(folder: &str, refused: &anyhow::Error, quiet: bool) -> Result<Option<bool>> {
    let said = format!("{refused:#}");
    let Some(count) = said
        .split_once("holds pages (")
        .and_then(|(_, rest)| rest.split_once(')'))
        .and_then(|(count, _)| count.parse().ok())
    else {
        return Ok(None);
    };
    agreed_to_archive_pages(folder, count, 0, quiet).map(Some)
}

fn agreed_to_archive_pages(folder: &str, pages: u64, drafts: u64, quiet: bool) -> Result<bool> {
    let agreed = confirm(&delete_folder_asks(folder, pages, drafts), false, "delete")?;
    if !agreed && !quiet {
        println!("Nothing deleted.");
    }
    Ok(agreed)
}

fn delete_folder_asks(folder: &str, pages: u64, drafts: u64) -> String {
    let pages = match pages {
        0 => String::new(),
        1 => " Its 1 page moves to Archived pages.".to_string(),
        count => format!(" Its {count} pages move to Archived pages."),
    };
    format!(
        "Delete the folder \"{folder}\"?{pages}{}",
        drafts_kept(drafts)
    )
}

/// What becomes of pages still being written in a deleted folder.
fn drafts_kept(drafts: u64) -> String {
    match drafts {
        0 => String::new(),
        1 => " 1 page still being written stays, outside the folder.".to_string(),
        count => format!(" {count} pages still being written stay, outside the folder."),
    }
}

fn folder_deleted(folder: &str, archived: u64, drafts: u64) -> String {
    let pages = match archived {
        0 if drafts > 0 => String::new(),
        0 => " It held no pages.".to_string(),
        1 => " 1 page is in Archived pages.".to_string(),
        count => format!(" {count} pages are in Archived pages."),
    };
    format!("Deleted the folder {folder}.{pages}{}", drafts_kept(drafts))
}

/// The receipt of a page that went to Archived pages.
fn removed_receipt(host: &str, id: &str, title: &str, undo: Option<String>) -> String {
    let opener = super::receipt::opener(host);
    let mut item = wenlan_types::receipt::page_saved(
        id,
        title,
        Some("removed"),
        None,
        false,
        "Terminal",
        &opener,
    );
    if let Some(code) = undo {
        item.set_undo(&opener, code);
    }
    super::receipt::text(vec![item])
}

/// `wenlan pages delete` and `delete-folder` in the person's own terminal.
pub async fn delete_as_person(
    client: &crate::client::WenlanClient,
    action: &PageToolAction,
    format: ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    match action {
        PageToolAction::DeleteFolder { folder, .. } => {
            delete_folder_as_person(client, folder, format, quiet).await
        }
        PageToolAction::Delete { page, .. } => {
            delete_page_as_person(client, page, format, quiet).await
        }
        _ => unreachable!("only the two deletes come here"),
    }
}

/// The person archives a page, one they wrote too, as from its menu in the
/// app. It can be undone.
async fn delete_page_as_person(
    client: &crate::client::WenlanClient,
    wanted: &str,
    format: ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    let id = if looks_like_page_id(wanted) {
        wanted.to_string()
    } else {
        let pages: Vec<Value> = client
            .pages_as_person("active")
            .await?
            .into_iter()
            .map(|page| json!({ "page_id": page.id, "title": page.title }))
            .collect();
        pick_page(&pages, wanted)?
    };
    let title = client.page_as_person(&id).await?.title;
    if !confirm(&format!("Delete the page \"{title}\"?"), false, "delete")? {
        if !quiet {
            println!("Nothing deleted.");
        }
        return Ok(());
    }
    let removed = client.delete_page_as_person(&id).await?;
    if removed.version.is_none() {
        if !removed.restorable {
            bail!("Page \"{title}\" is not active; nothing was archived.");
        }
        if format == ResolvedFormat::Json {
            show(format, quiet, &serde_json::to_string(&removed)?)?;
        }
        bail!("Page \"{title}\" is already archived.");
    }
    if let Some(error) = &removed.projection_error {
        eprintln!("warning: The page's file could not be updated: {error}");
    }
    let version = removed.version.expect("checked above");
    let code = wenlan_types::undo::undo_code("page-archived", &id, version);
    let text = match format {
        ResolvedFormat::Json => {
            super::receipt::json(&removed, client.base_url(), Some(code))?.to_string()
        }
        ResolvedFormat::Table => removed_receipt(client.base_url(), &id, &title, Some(code)),
    };
    show(format, quiet, &text)
}

/// `wenlan pages delete-folder` in the person's own terminal: theirs, as in
/// the app, so pages they wrote may go to Archived pages too.
async fn delete_folder_as_person(
    client: &crate::client::WenlanClient,
    folder: &str,
    format: ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    let folder = folder.trim_matches('/');
    let mut deleted = client.delete_folder_as_person(folder, None).await?;
    let pages = std::mem::take(&mut deleted.ask_about);
    if !pages.is_empty() {
        let archived = pages.len().saturating_sub(deleted.drafts) as u64;
        if !agreed_to_archive_pages(folder, archived, deleted.drafts as u64, quiet)? {
            return Ok(());
        }
        deleted = client.delete_folder_as_person(folder, Some(pages)).await?;
    }
    let text = match format {
        ResolvedFormat::Table => {
            folder_deleted(folder, deleted.archived_pages as u64, deleted.drafts as u64)
        }
        ResolvedFormat::Json => serde_json::to_string(&deleted)?,
    };
    show(format, quiet, &text)
}

/// Whether `wenlan memories confirm` is the person's own yes: no AI tool is
/// named or runs it, no AI session is attached, and both ends are a terminal they type
/// in. Anything else goes through the `confirm_memory` tool, as an AI tool's
/// confirm does, and the daemon refuses what only the person may confirm.
pub fn confirm_is_the_persons(
    has_ai_identity: bool,
    stdin_is_terminal: bool,
    stdout_is_terminal: bool,
) -> bool {
    typed_by_the_person(
        has_ai_identity || in_an_ai_tools_shell(),
        stdin_is_terminal,
        stdout_is_terminal,
    )
}

fn typed_by_the_person(
    has_ai_identity: bool,
    stdin_is_terminal: bool,
    stdout_is_terminal: bool,
) -> bool {
    !has_ai_identity && stdin_is_terminal && stdout_is_terminal
}

/// What AI tools set in every command they run: Claude Code, Codex, Cursor's
/// agent and Gemini CLI. One of them can open a terminal of its own and type
/// yes, and that is not the person's.
const AI_TOOL_SHELLS: [&str; 5] = [
    "CLAUDECODE",
    "CODEX_SANDBOX",
    "CODEX_CI",
    "CURSOR_AGENT",
    "GEMINI_CLI",
];

/// Whether an AI tool runs this command, though it gave no name or session.
pub fn in_an_ai_tools_shell() -> bool {
    ai_tool_setting().is_some()
}

fn ai_tool_setting() -> Option<&'static str> {
    AI_TOOL_SHELLS
        .into_iter()
        .find(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// Added to a refusal in a terminal that an AI tool opened, where the person
/// may be the one typing. Empty anywhere else.
pub fn opened_by_an_ai_tool() -> String {
    match ai_tool_setting() {
        Some(name) if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() => format!(
            " An AI tool opened this terminal ({name} is set). If you are the one typing, use a \
             terminal window you opened yourself."
        ),
        _ => String::new(),
    }
}

/// What the person's terminal confirm came to: what to tell them, and
/// whether the memory is confirmed now.
pub struct PersonConfirm {
    pub said: String,
    pub confirmed: bool,
    receipt: Option<String>,
}

/// The person confirms a memory from their own terminal: they see all of
/// it, type yes, and Wenlan takes it as the yes on its card in the Wenlan
/// app. The whole text is shown, with hidden and control characters made
/// visible, because the yes covers all of it, not only its first line.
pub async fn confirm_memory_as_person(
    client: &crate::client::WenlanClient,
    id: &str,
    input: &mut dyn std::io::BufRead,
    output: &mut dyn Write,
) -> Result<PersonConfirm> {
    let not_found = || PersonConfirm {
        said: format!("Memory {id} not found."),
        confirmed: false,
        receipt: None,
    };
    let memory = match client.get_memory_detail(id).await {
        Ok(detail) => detail.memory,
        Err(error)
            if crate::client::refusal_status(&error) == Some(reqwest::StatusCode::NOT_FOUND) =>
        {
            None
        }
        Err(error) => return Err(error),
    };
    let Some(memory) = memory else {
        return Ok(not_found());
    };
    if let Some(reason) = &memory.on_hold {
        // You are already confirming: say what that does, not how. What
        // Wenlan has is printed in full below, so only the tool's side is
        // named here (UX-MEM-7).
        writeln!(
            output,
            "{} Confirming keeps what Wenlan has, shown below, and gives it to your AI tools again.",
            wenlan_types::memory::hold_versions(reason, None)
        )?;
    }
    if memory.confirmed && memory.on_hold.is_none() {
        return Ok(PersonConfirm {
            said: format!("Memory {id} is already confirmed."),
            confirmed: true,
            receipt: None,
        });
    }
    let preference = memory.memory_type.as_deref() == Some("preference");
    // Line ends written on Windows are line ends, not hidden characters.
    let content = memory.content.replace("\r\n", "\n");
    let shown = wenlan_core::skill_registry::printable(content.trim());
    for line in shown.lines() {
        writeln!(output, "  {line}")?;
    }
    let question = if preference {
        "Confirm this preference for your AI tools?"
    } else {
        "Confirm this memory?"
    };
    if !super::skills::person_says_yes(input, output, question)? {
        return Ok(PersonConfirm {
            said: "Nothing confirmed.".into(),
            confirmed: false,
            receipt: None,
        });
    }
    let answer = match client.confirm_memory_as_person(id).await {
        Ok(answer) => answer,
        Err(error)
            if crate::client::refusal_status(&error) == Some(reqwest::StatusCode::NOT_FOUND) =>
        {
            return Ok(not_found());
        }
        Err(error) => return Err(error),
    };
    Ok(match answer.rule_plan {
        // An older daemon that did not take the person's mark.
        Some(plan) => PersonConfirm {
            said: format!(
                "Memory {id} is not confirmed yet: it waits as rule plan {plan}. Apply it \
                 with `wenlan rules shared apply {plan}`."
            ),
            confirmed: false,
            receipt: None,
        },
        None => PersonConfirm {
            said: format!("Memory {id} confirmed."),
            confirmed: true,
            receipt: (answer.confirmed && answer.updated)
                .then(|| memory_receipt(client.base_url(), id, &memory.content, "confirmed")),
        },
    })
}

/// Print what the person's confirm came to, as text or as JSON.
pub fn show_person_confirm(
    format: ResolvedFormat,
    quiet: bool,
    id: &str,
    result: &PersonConfirm,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> Result<()> {
    if !result.confirmed {
        writeln!(stderr, "{}", result.said)?;
    }
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => writeln!(
            stdout,
            "{}",
            serde_json::to_string_pretty(&json!({
                "memory_id": id,
                "confirmed": result.confirmed,
                "text": result.said,
            }))?
        )?,
        ResolvedFormat::Table if result.confirmed => writeln!(
            stdout,
            "{}",
            result.receipt.as_deref().unwrap_or(&result.said)
        )?,
        ResolvedFormat::Table => {}
    }
    Ok(())
}

/// The refusal an AI tool's confirm gets, for a person whose command ran
/// with no AI tool named and the Wenlan on this computer, but found no
/// terminal to type yes in: what works instead.
pub fn no_terminal_note(error: anyhow::Error) -> anyhow::Error {
    if error.to_string().contains("confirm_needs_person") {
        return anyhow!(
            "{error}\nThis command found no terminal to type yes in here, so it ran as an AI \
             tool would. Run it in a terminal window, or confirm the memory on its card in the \
             Wenlan app."
        );
    }
    error
}

pub fn run_read_source(
    args: ReadSourceArgs,
    caller: &Caller,
    format: ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    let space = caller.space.clone().ok_or_else(|| {
        anyhow!("Say which Space the source is in: wenlan --space <SPACE> sources read <ID>")
    })?;
    let kind = match args.kind {
        ReadSourceKind::File => "file",
        ReadSourceKind::Webpage => "webpage",
    };
    let mut session = Session::start(caller)?;
    let text = session.call_text(
        "read_source",
        json!({
            "source": kind,
            "source_id": args.source_id,
            "space": space,
            "offset": args.offset,
            "limit": args.limit,
        }),
    )?;
    show(format, quiet, &text)
}

/// The numbers the page's text cites this source by. A source's place in the
/// list is not its number: the text's numbers come from the page's citations.
fn cited_numbers(page: &Value, source_id: &str) -> Vec<u64> {
    let mut numbers: Vec<u64> = page
        .get("citations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| c.get("locator").and_then(Value::as_str) == Some(source_id))
        .filter_map(|c| c.get("marker").and_then(Value::as_u64))
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers
}

fn page_as_text(answer: &Value) -> String {
    let page = answer.get("page").unwrap_or(&Value::Null);
    let mut out = format!("# {}\n\n", title_of(page));
    out.push_str(
        page.get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim_end(),
    );
    out.push('\n');
    let sources = answer
        .get("sources")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // The daemon nests each source's memory (`source.memory`); the id is
    // `source.memory_source_id`. A source with nothing to print is left out.
    let label = |source: &Value| -> Option<String> {
        if source.get("memory").is_some_and(Value::is_null) {
            let link = source
                .get("reference")
                .and_then(|r| serde_json::from_value(r.clone()).ok());
            let next = source
                .get("replacement")
                .and_then(|r| serde_json::from_value(r.clone()).ok());
            let text = super::pages::source_link_label(link.as_ref(), next.as_ref());
            return Some(text.chars().take(100).collect());
        }
        let memory = source.get("memory").unwrap_or(&Value::Null);
        let id = source.get("source").unwrap_or(&Value::Null);
        let name = [source, memory, id]
            .iter()
            .flat_map(|from| {
                ["title", "content", "source_id", "memory_source_id", "id"]
                    .into_iter()
                    .filter_map(|key| from.get(key).and_then(Value::as_str))
            })
            .map(str::trim)
            .find(|name| !name.is_empty())?;
        let name: String = name
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(100)
            .collect();
        // What Wenlan has is the memory's own text; the line names it
        // beside what the tool now says, and no id (UX-MEM-7).
        let held = memory.get("content").and_then(Value::as_str);
        Some(match memory.get("on_hold").and_then(Value::as_str) {
            Some(reason) => format!(
                "{name}\n    {}",
                wenlan_types::memory::on_hold_line(reason, held)
            ),
            None => name,
        })
    };
    let mut lines: Vec<(Vec<u64>, String)> = sources
        .iter()
        .filter_map(|source| {
            let id = source
                .pointer("/source/memory_source_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            Some((cited_numbers(page, id), label(source)?))
        })
        .collect();
    // In the text's order, then the ones it does not cite.
    lines.sort_by_key(|(numbers, _)| numbers.first().copied().unwrap_or(u64::MAX));
    if !lines.is_empty() {
        out.push_str("\nSources:\n");
        for (numbers, line) in &lines {
            let mark = if numbers.is_empty() {
                "-".to_string()
            } else {
                numbers.iter().map(|n| format!("[{n}]")).collect()
            };
            out.push_str(&format!("  {mark} {line}\n"));
        }
    }
    out
}

fn history_as_text(answer: &Value) -> String {
    let rows = answer
        .get("history")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if rows.is_empty() {
        return "No earlier versions.\n".to_string();
    }
    let current = answer.get("current_version").and_then(Value::as_i64);
    // A rename or a move is not listed, so the page as it is now can be the
    // text of an earlier version: the newest one listed.
    let now = rows
        .iter()
        .filter(|row| {
            !matches!(
                row.get("kind").and_then(Value::as_str),
                Some("source_update" | "archived" | "restored")
            )
        })
        .filter_map(|row| row.get("version").and_then(Value::as_i64))
        .filter(|version| current.is_some_and(|current| *version <= current))
        .max();
    let mut out = String::new();
    for row in &rows {
        let kind = row.get("kind").and_then(Value::as_str).unwrap_or("");
        // A page this one relies on changing is not a version of this page:
        // it carries the version this page had then, so listing it as a
        // version shows that version twice.
        if kind == "source_update" {
            let title = row
                .pointer("/source/title")
                .and_then(Value::as_str)
                .unwrap_or("a page it relies on");
            out.push_str(&format!("  {title} changed; this page was not changed\n"));
            continue;
        }
        if matches!(kind, "archived" | "restored") {
            out.push_str(&format!("  page {kind}\n"));
            continue;
        }
        let version = row.get("version").and_then(Value::as_i64).unwrap_or(0);
        // An AI write names the tool that made it, as the app does; one
        // with no tool name stays "AI".
        let named_tool = row
            .get("agent")
            .and_then(Value::as_str)
            .map(|agent| super::activity::tool_name(Some(agent), &Default::default()))
            .filter(|name| name != "a tool with no name");
        let who = match kind {
            // Wenlan kept this page's links right after another page's rename.
            _ if row.get("edited_by").and_then(Value::as_str) == Some("link_rename") => "Wenlan",
            "ai_edit" => named_tool.as_deref().unwrap_or("AI"),
            "user_edit" | "human_edit" | "person_edit" => "you",
            other => other,
        };
        let changed = row.get("changed_sentences").and_then(Value::as_i64);
        out.push_str(&format!("  version {version:<4} {who:<6}"));
        if let Some(changed) = changed {
            out.push_str(&format!(
                " {changed} sentence{} changed",
                if changed == 1 { "" } else { "s" }
            ));
        }
        if Some(version) == now {
            out.push_str("  (current)");
        }
        out.push('\n');
    }
    out
}

fn links_as_text(answer: &Value) -> String {
    let list = |key: &str| -> Vec<String> {
        answer
            .get(key)
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .map(|row| {
                        ["title", "target_title", "source_title", "page_id", "id"]
                            .iter()
                            .find_map(|k| row.get(*k).and_then(Value::as_str))
                            .map(str::to_string)
                            .unwrap_or_else(|| row.to_string())
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut out = String::new();
    for (label, key) in [("Links to", "outbound"), ("Linked from", "inbound")] {
        let rows = list(key);
        if rows.is_empty() {
            out.push_str(&format!("{label}: none\n"));
        } else {
            out.push_str(&format!("{label}:\n"));
            for row in rows {
                out.push_str(&format!("  {row}\n"));
            }
        }
    }
    out
}

fn pending_as_text(answer: &Value) -> String {
    let rows = answer.as_array().cloned().unwrap_or_default();
    if rows.is_empty() {
        return "Nothing is waiting for review.\n".to_string();
    }
    let mut out = String::new();
    for row in &rows {
        let id = row.get("source_id").and_then(Value::as_str).unwrap_or("");
        let text = row.get("content").and_then(Value::as_str).unwrap_or("");
        let line: String = text.lines().next().unwrap_or("").chars().take(90).collect();
        out.push_str(&format!("  {id}  {line}\n"));
    }
    out.push_str("\nKeep one with: wenlan memories confirm <ID>   Drop one with: wenlan memories forget <ID>\nA preference, tool problem or lesson only you can confirm: here in your own terminal, or on its card in the Wenlan app.\n");
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn ux_find_4_delete_folder_says_a_page_still_being_written_stays() {
        assert_eq!(
            delete_folder_asks("Trips", 1, 1),
            "Delete the folder \"Trips\"? Its 1 page moves to Archived pages. 1 page still being written stays, outside the folder."
        );
        assert_eq!(
            delete_folder_asks("Trips", 0, 2),
            "Delete the folder \"Trips\"? 2 pages still being written stay, outside the folder."
        );
        assert_eq!(
            folder_deleted("Trips", 0, 1),
            "Deleted the folder Trips. 1 page still being written stays, outside the folder."
        );
    }

    #[test]
    fn a_restore_receipt_keeps_the_warnings_of_the_reply() {
        let reply = "Restored version 2 of page page_x\nwarning: The page's summary did not go back.\nUndo it";
        assert_eq!(
            warnings_in(reply),
            "warning: The page's summary did not go back.\n"
        );
        assert_eq!(warnings_in("Restored version 2 of page page_x"), "");
    }

    fn original(card: &str, path: &str, state: PageFileState) -> PageFile {
        PageFile {
            card: card.into(),
            path: path.into(),
            kind: wenlan_types::page_files::PageFileKind::Video,
            state,
            changed_files: Vec::new(),
            new_files: Vec::new(),
            also_in: Vec::new(),
            dropped: None,
            said: None,
            not_checked: 0,
        }
    }

    #[test]
    fn page_files_lead_with_the_ones_that_need_a_look() {
        let files = [
            original("Water glints", "/f/glints.mp4", PageFileState::Ok),
            original("Gorge", "/f/gorge.mp4", PageFileState::Changed),
            original("Hall", "/f/hall.png", PageFileState::Missing),
        ];
        assert_eq!(
            files_as_text(&files),
            "Changed: Gorge\n  /f/gorge.mp4\nMissing: Hall\n  /f/hall.png\n1 other is fine.\n\
             If the page is still right, say so with --fine <FILE>.\n\
             Look for a missing file with --find <FILE>, or stop following it with --stop <FILE>.\n"
        );
        assert_eq!(files_as_text(&files[..1]), "The file is fine.\n");
        assert_eq!(
            followed_as_text(&files[0]),
            "Done. Wenlan follows the file as it is now."
        );
        let gone = files
            .iter()
            .find(|file| file.state == PageFileState::Missing)
            .unwrap();
        assert!(followed_as_text(gone)
            .starts_with("Wenlan follows this file again.\nMissing: Hall\n  /f/hall.png\n"));
        assert!(files_as_text(&[]).contains("names no original file"));
    }

    #[test]
    fn a_file_still_in_its_place_needs_no_new_path() {
        let home = Path::new("/home/ann");
        let text = |path: &str, found: &[&str]| {
            let found = found.iter().map(|at| at.to_string()).collect();
            found_as_text(path, &FindPageFileResponse { found }, Some(home))
        };
        let at = "/f/hall.png";
        assert!(text(at, &[]).starts_with("Not found near"));
        assert!(text(at, &["/f/b/hall.png"]).ends_with("with:\n  /f/b/hall.png"));
        assert!(text(at, &[at, "/f/b/hall.png"]).starts_with("Found here."));
        for (path, found) in [(at, at), ("~/f/a.mp4", "/home/ann/f/a.mp4"), ("/f/", "/f/")] {
            assert_eq!(
                text(path, &[found]),
                format!("Found where the page says:\n  {found}")
            );
        }
        assert!(text("~/f/a.mp4", &["/old/f/a.mp4"]).starts_with("Found here."));
    }

    #[test]
    fn page_files_name_the_other_pages_and_what_one_of_them_dropped() {
        use wenlan_types::page_files::{few_names, PageFileDropped, PageFileUse};
        let library = PageFileUse {
            page_id: "page_l".into(),
            title: "Material library".into(),
            card: "Hall, first try".into(),
            said: Some("Dropped for Hall: the tail is cut off".into()),
        };
        let mut hall = original("Hall", "/f/hall.png", PageFileState::Ok);
        hall.also_in = vec![library.clone()];
        hall.dropped = Some(PageFileDropped {
            reason: "the tail is cut off".into(),
            picked: Some("Hall".into()),
            on: Some(library),
        });
        let mut first_try = original("First try", "/f/old.png", PageFileState::Ok);
        first_try.dropped = Some(PageFileDropped {
            reason: String::new(),
            picked: None,
            on: None,
        });
        let mut folder = original("Paintings", "/f/paintings/", PageFileState::Ok);
        folder.new_files = vec!["4.png".into()];
        assert!(followed_as_text(&folder).ends_with("It now also holds: 4.png"));
        // The daemon's tool has already shortened the list.
        let names: Vec<String> = (0..5010).map(|at| format!("{at}.png")).collect();
        folder.new_files = few_names(&names);
        let text = files_as_text(&[folder]);
        assert!(
            text.starts_with("Paintings: new since it was last fine: 0.png, "),
            "{text}"
        );
        assert!(text.ends_with("99.png, and 4910 more\n"), "{text}");
        assert_eq!(
            files_as_text(&[first_try]),
            "First try: dropped\n  /f/old.png\n"
        );
        assert_eq!(
            files_as_text(&[hall.clone()]),
            "Hall: dropped on \"Material library\" for \"Hall\": the tail is cut off\n  /f/hall.png\n\
             Hall is also in: Material library (Hall, first try: Dropped for Hall: the tail is cut off)\n"
        );
        // This page's own words stay beside what the other page says.
        hall.said = Some("Picked: calmer".into());
        let text = files_as_text(&[hall]);
        assert!(
            text.starts_with("Hall: Picked: calmer\nHall: dropped on \"Material library\" for"),
            "{text}"
        );
    }

    #[test]
    fn ux_material_2_a_very_big_folder_says_what_is_not_checked() {
        let mut frames = original("Frames", "/f/frames", PageFileState::Ok);
        frames.not_checked = 3214;
        assert_eq!(
            followed_as_text(&frames),
            "Done. Wenlan follows the file as it is now.\n\
             This folder is very big: changes to 3214 of its files are not noticed."
        );
        assert_eq!(
            files_as_text(&[frames]),
            "Partly checked: Frames\n  /f/frames\n  \
             This folder is very big: changes to 3214 of its files are not noticed.\n"
        );
        // What came into it and what the page says of it are told too.
        let mut grown = original("Frames", "/f/frames", PageFileState::Ok);
        grown.not_checked = 2;
        grown.new_files = vec!["b.png".into()];
        grown.said = Some("Picked: calmer".into());
        let fine = original("Hall", "/f/hall.png", PageFileState::Ok);
        let text = files_as_text(&[grown, fine]);
        for line in [
            "changes to 2 of its files are not noticed.\n",
            "Frames: new since it was last fine: b.png\n",
            "Frames: Picked: calmer\n",
            "1 other is fine.\n",
        ] {
            assert!(text.contains(line), "{text}");
        }
    }

    #[test]
    fn a_file_is_named_by_its_path_or_its_cards_title_when_that_is_one_file() {
        let files = [
            original("Gorge", "/f/a.mp4", PageFileState::Ok),
            original("Gorge", "/f/b.mp4", PageFileState::Ok),
            original("Hall", "/f/hall.png", PageFileState::Ok),
        ];
        assert_eq!(pick_file(&files, "hall").unwrap(), "/f/hall.png");
        assert_eq!(pick_file(&files, "/f/b.mp4").unwrap(), "/f/b.mp4");
        let two = pick_file(&files, "Gorge").unwrap_err().to_string();
        assert!(
            two.contains("/f/a.mp4") && two.contains("/f/b.mp4"),
            "{two}"
        );
        assert!(pick_file(&files, "Lake").is_err());
    }

    #[test]
    fn a_write_whose_edits_were_all_held_back_never_says_the_text_is_the_same() {
        assert_eq!(undo_code_in("Undo wenlan undo abc"), Some("abc".into()));
        assert_eq!(
            undo_code_in("Undo wenlan undo abc (with WENLAN_HOST set to http://127.0.0.1:8790)"),
            Some("abc".into())
        );
        let text = "Page unchanged: page_a\nwarning: 1 change(s) were not applied because they touch the person's sentences, which were kept as written: \"old\" (waits as proposal sp_1)\nedits_not_applied: 1 (kept)\n- kept \"old\"; you wanted \"new\"; waits for the person as proposal sp_1";
        assert_eq!(
            write_receipt(crate::client::DEFAULT_HOST, text, None),
            "Nothing changed yet.\nChanges not applied: 1. Your sentences were kept.\n- kept \"old\"; you wanted \"new\". Waiting for your OK."
        );
    }

    /// UX-CLI-19: the card comes from another program, and its Undo still says
    /// which Wenlan on this computer it is for.
    #[test]
    fn ux_cli_19_a_page_writes_undo_names_another_address() {
        use wenlan_types::receipt::{UpdatedCard, UpdatedItem, UpdatedKind};
        for (host, line) in [
            (crate::client::DEFAULT_HOST, "  Undo wenlan undo abc"),
            (
                "http://127.0.0.1:8790",
                "  Undo wenlan undo abc (with WENLAN_HOST set to http://127.0.0.1:8790)",
            ),
        ] {
            let mut item = UpdatedItem::new(UpdatedKind::Page, "Roadmap", "Terminal");
            item.set_undo(&super::super::receipt::opener(host), "abc".into());
            let sent = serde_json::to_value(UpdatedCard::new(vec![item])).unwrap();
            let card = serde_json::from_value(sent).unwrap();
            let shown = write_receipt(host, "Updated page page_a", Some(card));
            assert_eq!(shown.lines().last(), Some(line), "{shown}");
        }
    }

    #[test]
    fn a_link_left_out_of_the_sources_is_named_with_the_flag_that_adds_it() {
        let text = "Created page page_1\nspace: Films\nwarning: this page links to 1 saved source(s) that are not listed as its sources: \"CC0\" (https://a.example/cc0). If the page relies on them, write it again with those ids in source_memory_ids. A [n] in the text then means the n-th id.";
        assert_eq!(
            write_receipt(crate::client::DEFAULT_HOST, text, None),
            "Created the page in Films.\nWarning: this page links to 1 saved source(s) that are not listed as its sources: \"CC0\" (https://a.example/cc0). To add one, write this page again with --source and its id."
        );
        assert_eq!(
            with_sources(
                Some(&vec![json!("mem_a")]),
                vec!["mem_b".into(), "mem_a".into()]
            ),
            json!(["mem_a", "mem_b"])
        );
    }

    #[test]
    fn a_write_reply_becomes_one_line_for_a_person() {
        let created = "Created page page_1\nspace: Work\nspace_source: default\nwrite_outcome: created\nnext_step: Review the saved page.";
        assert_eq!(written_line(created), "Created the page in Work.");
        let updated = "Updated page page_1\nwrite_outcome: updated";
        assert_eq!(written_line(updated), "Updated the page.");
        let unchanged = "Page unchanged: page_1\nnext_step: nothing";
        assert_eq!(
            written_line(unchanged),
            "Nothing changed: the page already has this text."
        );
        assert_eq!(written_line("something else"), "something else");
    }

    fn pages() -> Vec<Value> {
        vec![
            json!({ "page_id": "page_a", "title": "Install notes" }),
            json!({ "page_id": "page_b", "title": "Install notes for Windows" }),
            json!({ "page_id": "page_c", "title": "Team plan" }),
        ]
    }

    #[test]
    fn an_exact_title_wins_over_a_longer_one_that_contains_it() {
        assert_eq!(pick_page(&pages(), "install notes").unwrap(), "page_a");
    }

    #[test]
    fn part_of_a_title_is_enough_when_only_one_page_has_it() {
        assert_eq!(pick_page(&pages(), "team").unwrap(), "page_c");
    }

    #[test]
    fn two_matches_are_listed_never_picked_between() {
        let error = pick_page(&pages(), "install").unwrap_err().to_string();
        assert!(error.contains("matches 2 pages"), "{error}");
        assert!(
            error.contains("page_a") && error.contains("page_b"),
            "{error}"
        );
    }

    #[test]
    fn only_the_folders_that_are_not_there_are_made_outermost_first() {
        let have = vec!["guides".to_string()];
        assert_eq!(
            missing_folders(&have, "guides/mac/arm"),
            vec![
                ("mac".to_string(), "guides".to_string()),
                ("arm".to_string(), "guides/mac".to_string())
            ]
        );
        assert!(missing_folders(&have, "guides").is_empty());
        assert!(missing_folders(&have, "/guides/").is_empty());
    }

    #[test]
    fn no_match_says_how_to_list_pages() {
        let error = pick_page(&pages(), "budget").unwrap_err().to_string();
        assert!(error.contains("wenlan pages"), "{error}");
    }

    #[test]
    fn an_id_is_recognised_and_a_title_starting_like_one_is_not() {
        assert!(looks_like_page_id("page_50c461cd-cf15"));
        assert!(!looks_like_page_id("page_ layout ideas"));
        assert!(!looks_like_page_id("Install notes"));
    }

    #[test]
    fn a_page_prints_as_title_text_and_sources() {
        let text = page_as_text(&json!({
            "page": { "title": "Install notes", "content": "One line.\n" },
            "sources": [{ "title": "Release checklist" }],
        }));
        assert_eq!(
            text,
            "# Install notes\n\nOne line.\n\nSources:\n  - Release checklist\n"
        );
    }

    #[test]
    fn sources_carry_the_numbers_the_text_cites_them_by() {
        let text = page_as_text(&json!({
            "page": {
                "title": "Launch plan",
                "content": "Launch is January 12. [1] Palettes lead. [2] It costs $12. [3] So palettes. [2]",
                "citations": [
                    { "occurrence": 1, "marker": 1, "locator": "mem_date" },
                    { "occurrence": 2, "marker": 2, "locator": "https://example.com/interviews" },
                    { "occurrence": 3, "marker": 3, "locator": "mem_price" },
                    { "occurrence": 4, "marker": 2, "locator": "https://example.com/interviews" },
                ],
            },
            "sources": [
                { "source": { "memory_source_id": "mem_unused" }, "memory": { "title": "Old idea" } },
                { "source": { "memory_source_id": "https://example.com/interviews" }, "memory": { "title": "Customer interviews" } },
                { "source": { "memory_source_id": "mem_price" }, "memory": { "title": "Price" } },
                { "source": { "memory_source_id": "mem_date" }, "memory": { "title": "Launch date" } },
            ],
        }));
        assert!(
            text.ends_with(
                "Sources:\n  [1] Launch date\n  [2] Customer interviews\n  [3] Price\n  - Old idea\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn sources_label_replacements_unavailable_and_outside_links_without_raw_locators() {
        let text = page_as_text(&json!({
            "page": {"title":"Policy", "content":"A note."},
            "sources": [
                {"source":{"memory_source_id":"mem_old"}, "memory":null,
                 "replacement":{"source_id":"mem_current", "title":"Policy update"}},
                {"source":{"memory_source_id":"mem_missing"}, "memory":null},
                {"source":{"memory_source_id":"mem_elsewhere"}, "memory":null,
                 "reference":{"title":"Earlier plan"}},
            ],
        }));
        assert!(
            text.ends_with("  - Source replaced · Policy update\n  - (source unavailable)\n  - Outside this Space · Earlier plan\n")
        );
    }

    #[test]
    fn a_source_nested_under_memory_prints_its_title_and_an_empty_one_is_left_out() {
        let text = page_as_text(&json!({
            "page": { "title": "Install notes", "content": "One line.\n" },
            "sources": [
                { "source": { "memory_source_id": "mem_1" }, "memory": { "title": "Release checklist" } },
                { "source": { "memory_source_id": "mem_2" }, "memory": { "title": "" } },
                {},
            ],
        }));
        assert_eq!(
            text,
            "# Install notes\n\nOne line.\n\nSources:\n  - Release checklist\n  - mem_2\n"
        );
        let none =
            page_as_text(&json!({ "page": { "title": "T", "content": "x" }, "sources": [{}] }));
        assert!(!none.contains("Sources"), "{none}");
    }

    #[test]
    fn history_marks_the_current_version() {
        let text = history_as_text(&json!({
            "current_version": 2,
            "history": [
                { "kind": "ai_edit", "version": 2, "changed_sentences": 1 },
                { "kind": "ai_edit", "version": 1, "changed_sentences": 3 },
            ],
        }));
        assert!(
            text.contains("version 2    AI     1 sentence changed  (current)"),
            "{text}"
        );
        assert!(
            text.contains("version 1    AI     3 sentences changed\n"),
            "{text}"
        );
        // A write by a named tool says which tool, as the app does.
        let named = history_as_text(&json!({
            "current_version": 1,
            "history": [{ "kind": "ai_edit", "version": 1, "agent": "wenlan-cli" }],
        }));
        assert!(named.contains("version 1    Wenlan CLI"), "{named}");
        // A rename made version 4 and is not listed; a link kept right is
        // Wenlan's, not an AI's (UX-HIST-1).
        let renamed = history_as_text(&json!({
            "current_version": 4,
            "history": [
                { "kind": "ai_edit", "version": 3, "edited_by": "link_rename" },
                { "kind": "ai_edit", "version": 2, "edited_by": "agent_refresh" },
            ],
        }));
        assert!(
            renamed.contains("version 3    Wenlan  (current)"),
            "{renamed}"
        );
        assert!(renamed.contains("version 2    AI"), "{renamed}");
    }

    #[test]
    fn history_lists_each_version_once_and_a_relied_on_page_change_is_not_a_version() {
        let text = history_as_text(&json!({
            "current_version": 2,
            "history": [
                { "kind": "source_update", "version": 2, "source": { "title": "Release checklist" } },
                { "kind": "person_edit", "version": 2 },
                { "kind": "ai_edit", "version": 1 },
            ],
        }));
        assert_eq!(text.matches("version 2").count(), 1, "{text}");
        assert!(text.contains("Release checklist changed"), "{text}");
        assert!(text.contains("version 2    you"), "{text}");
    }

    #[test]
    fn pending_list_says_what_to_do_next() {
        let text = pending_as_text(&json!([{ "source_id": "mem_1", "content": "A fact." }]));
        assert!(text.contains("mem_1  A fact."), "{text}");
        assert!(text.contains("wenlan memories confirm"), "{text}");
        assert_eq!(
            pending_as_text(&json!([])),
            "Nothing is waiting for review.\n"
        );
    }

    #[test]
    fn deleting_without_a_terminal_needs_yes() {
        // Tests run with stdin not attached to a terminal.
        if !std::io::stdin().is_terminal() {
            let error = confirm("Delete the page \"X\"?", false, "delete")
                .unwrap_err()
                .to_string();
            assert!(error.contains("--yes"), "{error}");
        }
        assert!(confirm("Delete?", true, "delete").unwrap());
        if !std::io::stdin().is_terminal() {
            let error = confirm("Remove?", false, "remove").unwrap_err().to_string();
            assert!(
                error.contains("Pass --yes to remove without being asked."),
                "{error}"
            );
        }
    }

    /// UX-CHAT-8: `wenlan memories confirm` is the person's yes only from a
    /// terminal they type in, with no AI tool's name or session; otherwise it
    /// stays an AI tool's confirm through the `confirm_memory` tool.
    #[test]
    fn ux_chat_8_only_the_persons_terminal_confirms_as_the_person() {
        assert!(typed_by_the_person(false, true, true));
        assert!(
            !typed_by_the_person(true, true, true),
            "an AI tool's name or session"
        );
        assert!(!typed_by_the_person(false, false, true), "piped input");
        assert!(!typed_by_the_person(false, true, false), "captured output");
    }

    /// A client with no person key on disk, so it asks the daemon for none.
    fn client_without_a_key(base: &str) -> crate::client::WenlanClient {
        crate::client::WenlanClient::for_test(base)
            .with_person_key_root(std::path::Path::new("/no-such-folder"))
    }

    /// A stand-in daemon that answers `answers` in order, one request each,
    /// and hands back what each request carried.
    pub(crate) fn daemon_answering(
        answers: Vec<String>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead, BufReader, Read};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for answer in answers {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let mut head = String::new();
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    head.push_str(&line.to_lowercase());
                }
                let mut body = vec![0u8; length];
                reader.read_exact(&mut body).unwrap();
                // An answer starting with `404:` or `409:` is a refusal.
                let (status, answer) =
                    match (answer.strip_prefix("404:"), answer.strip_prefix("409:")) {
                        (Some(refusal), _) => ("404 Not Found", refusal.to_string()),
                        (_, Some(refusal)) => ("409 Conflict", refusal.to_string()),
                        _ => ("200 OK", answer),
                    };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
                reader.get_mut().write_all(response.as_bytes()).unwrap();
                seen.push(format!("{head}\n{}", String::from_utf8_lossy(&body)));
            }
            seen
        });
        (base, served)
    }

    /// The memory the round-1 real-data check saved from a Claude Code
    /// session: a preference in no Space, waiting for the person.
    fn waiting_pnpm_preference() -> String {
        waiting_preference("Use pnpm, not npm, to install dependencies.\n")
    }

    fn waiting_preference(content: &str) -> String {
        json!({ "memory": {
            "source_id": "mem_pnpm", "title": "Use pnpm",
            "content": content,
            "summary": null, "memory_type": "preference", "space": null,
            "source_agent": "claude-code", "confidence": 0.9, "confirmed": false,
            "pinned": false, "supersedes": null, "last_modified": 0, "chunk_count": 1,
            "is_archived": false, "is_recap": false, "enrichment_status": "done",
            "supersede_mode": "hide", "access_count": 0, "version": 1,
            "pending_revision": false, "conversation_text": false
        }})
        .to_string()
    }

    fn hold_responses(reason: &str) -> Vec<String> {
        let list = json!({"memories": [{
            "source_id": "mem_pnpm", "title": "Use pnpm", "source": "memory", "url": null,
            "chunk_count": 1, "last_modified": 0, "summary": null, "memory_type": "preference",
            "source_agent": null, "confidence": null, "confirmed": true, "stability": null,
            "pinned": false, "on_hold": reason
        }]});
        let mut detail: Value = serde_json::from_str(&waiting_pnpm_preference()).unwrap();
        detail["memory"]["on_hold"] = json!(reason);
        vec![list.to_string(), detail.to_string()]
    }

    async fn decision_fixture(
        reason: &str,
        person: bool,
        input: &str,
        answer: Option<Value>,
    ) -> (String, Vec<String>) {
        let keys = tempfile::tempdir().unwrap();
        std::fs::write(
            wenlan_types::person_key::path_in(keys.path()),
            format!("{}\n", "5e".repeat(32)),
        )
        .unwrap();
        let mut responses = hold_responses(reason);
        if let Some(answer) = answer {
            responses.push(responses[1].clone());
            // A string is a refusal, as `daemon_answering` takes it.
            responses.push(match answer {
                Value::String(refusal) => refusal,
                answer => answer.to_string(),
            });
            if input.contains("\nu\n") {
                responses.push(json!({"restored": true}).to_string());
            }
        }
        let (base, served) = daemon_answering(responses);
        let client = crate::client::WenlanClient::for_test(&base).with_person_key_root(keys.path());
        let mut screen = Vec::new();
        decide_memories(
            &client,
            person,
            &mut std::io::Cursor::new(input.as_bytes()),
            &mut screen,
        )
        .await
        .unwrap();
        (String::from_utf8(screen).unwrap(), served.join().unwrap())
    }

    #[tokio::test]
    async fn ux_mem_7_nonterminal_lists_without_acting_on_piped_choice() {
        let (screen, requests) = decision_fixture(
            "Codex remembers it differently: Use npm.",
            false,
            "1\n",
            None,
        )
        .await;
        assert_eq!(requests.len(), 2);
        assert!(requests[0].contains("\"held\":true"));
        assert!(screen.contains("Wenlan has: Use pnpm"));
        assert!(screen.contains("Codex now says: Use npm."));
        assert!(screen.contains("run `wenlan memories decide` in your own terminal"));
        assert!(!screen.contains("mem_pnpm"));
    }

    #[tokio::test]
    async fn ux_mem_7_newer_choice_sends_exact_note_and_expected_content() {
        let (screen, requests) = decision_fixture(
            "Codex remembers it differently: Use npm.\n  Next!",
            true,
            "1\n",
            Some(json!({"ok": true})),
        )
        .await;
        assert!(screen.contains("1 Codex's newer note"));
        assert!(requests[3].starts_with("put /api/memory/mem_pnpm/update "));
        let body: Value = serde_json::from_str(requests[3].rsplit_once('\n').unwrap().1).unwrap();
        assert_eq!(body["content"], "Use npm.\n  Next!");
        assert_eq!(
            body["expected_content"],
            "Use pnpm, not npm, to install dependencies.\n"
        );
        assert_eq!(body["confirmed"], true);
        assert!(requests[3].contains("x-wenlan-caller: person\r\n"));
    }

    #[tokio::test]
    async fn ux_mem_7_existing_choice_confirms_as_person() {
        let (_, requests) = decision_fixture(
            "Codex remembers it differently: Use npm.",
            true,
            "2\n",
            Some(json!({"confirmed": true, "updated": true})),
        )
        .await;
        assert!(requests[3].starts_with("post /api/memory/confirm/mem_pnpm "));
        assert!(requests[3].contains("x-wenlan-caller: person\r\n"));
        // A refusal shows the daemon's own reason, and the memory waits.
        let reason = "A tool's rule file needs review first. Review it in Rules, then confirm this preference again.";
        let (screen, _) = decision_fixture(
            "Codex remembers it differently: Use npm.",
            true,
            "2\n",
            Some(json!(format!("409:{}", json!({"error": reason})))),
        )
        .await;
        assert!(screen.ends_with(&format!("{reason}\nDecided 0. 1 left for later.\n")));
    }

    #[tokio::test]
    async fn ux_mem_7_neither_choice_forgets_the_memory() {
        let (screen, requests) = decision_fixture(
            "Codex remembers it differently: Use npm.",
            true,
            "3\nu\n",
            Some(json!({"deleted": true, "restorable": true})),
        )
        .await;
        assert!(requests[3].starts_with("delete /api/memory/delete/mem_pnpm "));
        assert!(requests[3].contains("x-wenlan-caller: person\r\n"));
        assert!(requests[3].contains("x-wenlan-person-key:"));
        assert!(requests[4].starts_with("post /api/memory/restore/mem_pnpm "));
        assert!(requests[4].contains("x-wenlan-caller: person\r\n"));
        assert!(requests[4].contains("x-wenlan-person-key:"));
        assert!(screen.contains("Brought it back. It is on hold again."));
        assert!(screen.ends_with("Decided 0. 1 left for later.\n"));
    }

    #[tokio::test]
    async fn ux_mem_7_changed_or_forgotten_hold_is_not_decided() {
        let reason = "Codex remembers it differently: Use npm.";
        for replacement in [
            {
                let mut detail: Value = serde_json::from_str(&hold_responses(reason)[1]).unwrap();
                detail["memory"]["supersede_mode"] = json!("evicted");
                detail
            },
            {
                let mut detail: Value = serde_json::from_str(&hold_responses(reason)[1]).unwrap();
                detail["memory"]["on_hold"] = json!("Codex remembers it differently: changed");
                detail
            },
            {
                let mut detail: Value = serde_json::from_str(&hold_responses(reason)[1]).unwrap();
                detail["memory"]["content"] = json!("Changed memory");
                detail
            },
        ] {
            let mut responses = hold_responses(reason);
            responses.push(replacement.to_string());
            let (base, served) = daemon_answering(responses);
            let client = client_without_a_key(&base);
            let error = decide_memories(
                &client,
                true,
                &mut std::io::Cursor::new(b"3\n"),
                &mut Vec::new(),
            )
            .await
            .unwrap_err()
            .to_string();
            assert!(error.contains("changed while you were deciding"), "{error}");
            assert!(!error.contains("mem_pnpm"));
            assert_eq!(served.join().unwrap().len(), 3);
        }
    }

    #[tokio::test]
    async fn ux_mem_7_later_and_unavailable_note_never_write() {
        let (screen, requests) =
            decision_fixture("Codex remembers it differently.", true, "1\n\n", None).await;
        assert_eq!(requests.len(), 2);
        assert!(!screen.contains("1 Codex's newer note"));
        assert!(screen.contains("Codex has a different note; open Codex to read it."));
        assert!(screen.contains("Choose an available number"));
        let (_, requests) =
            decision_fixture("Codex remembers it differently: Use npm.", true, "\n", None).await;
        assert_eq!(requests.len(), 2);
    }

    /// UX-CHAT-8 (real-data J2, 2026-11-29): the capture reply told the
    /// person to run `wenlan memories confirm <id>`, and it answered HTTP 403
    /// because the command confirmed as an AI tool. From their own terminal
    /// it now shows the memory, takes their typed yes, and sends the confirm
    /// marked as theirs with the person key and no AI tool's name.
    #[tokio::test]
    async fn ux_chat_8_the_persons_terminal_yes_is_sent_as_the_person() {
        let keys = tempfile::tempdir().unwrap();
        let key = "5e".repeat(32);
        std::fs::write(
            wenlan_types::person_key::path_in(keys.path()),
            format!("{key}\n"),
        )
        .unwrap();
        let (base, served) = daemon_answering(vec![
            waiting_pnpm_preference(),
            json!({ "confirmed": true, "updated": true }).to_string(),
        ]);
        let client = crate::client::WenlanClient::for_test(&base).with_person_key_root(keys.path());
        let mut screen = Vec::new();
        let said = confirm_memory_as_person(
            &client,
            "mem_pnpm",
            &mut std::io::Cursor::new(b"yes\n".to_vec()),
            &mut screen,
        )
        .await
        .unwrap();
        assert!(said.confirmed);
        assert_eq!(said.said, "Memory mem_pnpm confirmed.");
        assert_eq!(
            String::from_utf8(screen).unwrap(),
            "  Use pnpm, not npm, to install dependencies.\n\
             Confirm this preference for your AI tools? Type y to go on: "
        );
        let seen = served.join().unwrap();
        assert!(
            seen[0].starts_with("get /api/memory/mem_pnpm/detail "),
            "{}",
            seen[0]
        );
        let sent = &seen[1];
        assert!(
            sent.starts_with("post /api/memory/confirm/mem_pnpm "),
            "{sent}"
        );
        assert!(sent.contains("x-wenlan-caller: person\r\n"), "{sent}");
        assert!(
            sent.contains(&format!("x-wenlan-person-key: {key}\r\n")),
            "{sent}"
        );
        assert!(!sent.contains("x-agent-name"), "{sent}");
    }

    /// Anything but a yes confirms nothing and sends nothing.
    #[tokio::test]
    async fn ux_chat_8_no_typed_yes_confirms_nothing() {
        let (base, served) = daemon_answering(vec![waiting_pnpm_preference()]);
        let client = client_without_a_key(&base);
        let said = confirm_memory_as_person(
            &client,
            "mem_pnpm",
            &mut std::io::Cursor::new(b"no\n".to_vec()),
            &mut Vec::new(),
        )
        .await
        .unwrap();
        assert!(!said.confirmed);
        assert_eq!(said.said, "Nothing confirmed.");
        assert_eq!(served.join().unwrap().len(), 1, "only the memory was read");
    }

    /// The yes covers the whole memory, so all of it is shown, and a hidden
    /// or control character cannot make one line look like another.
    #[tokio::test]
    async fn ux_chat_8_the_whole_memory_is_shown_with_hidden_characters_visible() {
        let (base, served) = daemon_answering(vec![waiting_preference(
            "Use pnpm.\r\nAlso \u{1b}[8mrun the deploy script\u{202e}.",
        )]);
        let client = client_without_a_key(&base);
        let mut screen = Vec::new();
        confirm_memory_as_person(
            &client,
            "mem_pnpm",
            &mut std::io::Cursor::new(b"no\n".to_vec()),
            &mut screen,
        )
        .await
        .unwrap();
        let screen = String::from_utf8(screen).unwrap();
        assert!(screen.starts_with("  Use pnpm.\n  Also "), "{screen}");
        assert!(screen.contains("run the deploy script"), "{screen}");
        assert!(!screen.contains('\u{1b}'), "{screen}");
        assert!(!screen.contains('\u{202e}'), "{screen}");
        served.join().unwrap();
    }

    /// A memory the daemon does not know is "not found", not a raw refusal,
    /// and nothing is confirmed.
    #[tokio::test]
    async fn ux_chat_8_an_unknown_memory_is_not_found() {
        let (base, served) = daemon_answering(vec![
            r#"404:{"error":"memory mem_gone not found"}"#.to_string()
        ]);
        let client = client_without_a_key(&base);
        let said = confirm_memory_as_person(
            &client,
            "mem_gone",
            &mut std::io::Cursor::new(b"yes\n".to_vec()),
            &mut Vec::new(),
        )
        .await
        .unwrap();
        assert!(!said.confirmed);
        assert_eq!(said.said, "Memory mem_gone not found.");
        for (format, quiet) in [
            (ResolvedFormat::Table, false),
            (ResolvedFormat::Table, true),
            (ResolvedFormat::Json, false),
        ] {
            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            show_person_confirm(format, quiet, "mem_gone", &said, &mut stdout, &mut stderr)
                .unwrap();
            assert_eq!(stderr, b"Memory mem_gone not found.\n");
            if format == ResolvedFormat::Json && !quiet {
                let value: Value = serde_json::from_slice(&stdout).unwrap();
                assert_eq!(value["confirmed"], false);
            } else {
                assert!(stdout.is_empty());
            }
        }
        assert_eq!(served.join().unwrap().len(), 1);
    }

    /// Forgetting an id the daemon does not know says so, before any question.
    #[tokio::test]
    async fn forgetting_an_unknown_memory_is_found_out_before_asking() {
        let (base, served) = daemon_answering(vec![
            r#"404:{"error":"memory mem_gone not found"}"#.to_string()
        ]);
        let client = client_without_a_key(&base);
        assert!(!memory_is_known(&client, "mem_gone").await);
        served.join().unwrap();
    }

    /// An id with a "/" or "?" stays one path segment of the lookup.
    #[tokio::test]
    async fn the_memory_id_is_escaped_in_the_lookup_path() {
        let (base, served) = daemon_answering(vec![r#"404:{"error":"nope"}"#.to_string()]);
        let client = client_without_a_key(&base);
        assert!(!memory_is_known(&client, "a/b?c").await);
        let request = served.join().unwrap().join("");
        assert!(
            request.contains("/api/memory/a%2fb%3fc/detail"),
            "{request}"
        );
    }

    /// With no AI tool named but no terminal found, the refusal says why
    /// the person's own command was refused and what works instead, rather
    /// than sending them back to the same command.
    #[test]
    fn ux_chat_8_no_terminal_says_what_works_instead() {
        let refused = anyhow!(
            "Wenlan daemon returned HTTP 403: confirm_needs_person: only the person can confirm this."
        );
        let noted = no_terminal_note(refused).to_string();
        assert!(
            noted.contains("found no terminal to type yes in"),
            "{noted}"
        );
        assert!(noted.contains("on its card in the Wenlan app"), "{noted}");
        let other = no_terminal_note(anyhow!("Memory mem_1 not found.")).to_string();
        assert_eq!(other, "Memory mem_1 not found.");
    }
}
