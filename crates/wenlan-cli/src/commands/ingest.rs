// SPDX-License-Identifier: Apache-2.0
//! `wenlan sources add <path> [--type directory|okf]` — register a source and
//! sync it now. `wenlan sources save --url <link> --title <title>` saves one
//! document read elsewhere (an email, a Notion page) under its link.
//!
//! Thin HTTP client: POST /api/sources to register the path as a Directory or
//! OKF bundle source (idempotent — an already-registered path is treated as
//! success), then POST /api/sources/{id}/sync, then render the returned stats
//! and, when the import left material no page uses yet (GET /api/steep/new),
//! one line naming the next step for the mode Wenlan is in.
//! The pages land in the Space sent by the client's Space header (`--space`).
//! Without one, an OKF bundle lands in the default Space and a folder's pages
//! stay unfiled. No DB access, no new endpoints (per AGENTS.md crate
//! boundaries).

use anyhow::{Context, Result};
use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use wenlan_core::folder_check::plain_path;

use crate::client::{SyncStats, WenlanClient};
use crate::output::{print_json, ResolvedFormat};
use wenlan_types::sources::{Source, PAGE_WAITS_FOR_MODEL};

#[derive(clap::Subcommand)]
pub enum SourcesCommand {
    /// Print the text of one saved file or webpage (the read_source tool). Needs --space.
    Read(super::page_tools::ReadSourceArgs),
    /// Add a folder or file source and sync it now. A ChatGPT or Claude export
    /// (.zip) brings in its chats instead; chats already
    /// in get only their new messages.
    Add {
        /// Path to a directory or file to add as a source, or to a chat export ZIP.
        path: PathBuf,
        /// Kind of source. `okf` imports an OKF bundle (for example an
        /// OpenWiki folder). Pass --space to put the pages in one Space.
        #[arg(long = "type", value_enum, default_value_t = SourceKind::Directory)]
        source_type: SourceKind,
    },
    /// The folders and files Wenlan reads, and what is wrong with one it cannot.
    List,
    /// Stop reading a folder or file source (what it already brought in stays),
    /// or delete Wenlan's saved copy of a link. Asks first.
    Remove {
        /// The source's folder or file path, or its name; or a saved link.
        source: String,
        /// Do not ask.
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Save one document read elsewhere (an email, a Notion or Drive page, a
    /// Slack thread, an article) with its link, so pages cite the original.
    /// Text comes from --file or stdin. Saving the same link again replaces
    /// the saved copy; Wenlan does not re-fetch the original.
    Save {
        /// Permanent http(s) link to the original.
        #[arg(long)]
        url: String,
        /// Title of the original.
        #[arg(long)]
        title: String,
        /// Where it came from, e.g. gmail, notion, drive, slack, github, web.
        #[arg(long)]
        label: Option<String>,
        /// Read the text from this file instead of stdin.
        #[arg(long)]
        file: Option<PathBuf>,
        /// Refuse if this link is already saved instead of replacing it.
        #[arg(long)]
        create_only: bool,
    },
    /// What your AI tools remember: what Claude Code and Codex keep on this
    /// computer, brought into Wenlan (start, stop, undo, follow). Without a
    /// command, says what came in.
    #[command(name = "ai-memory")]
    AiMemory {
        #[command(subcommand)]
        action: Option<super::ai_memory::AiMemoryAction>,
    },
}

/// The source kinds `sources add` registers.
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// A folder or single file of documents.
    Directory,
    /// An OKF knowledge bundle.
    Okf,
}

impl SourceKind {
    fn as_str(self) -> &'static str {
        match self {
            SourceKind::Directory => "directory",
            SourceKind::Okf => "okf",
        }
    }
}

/// The registered source `wanted` names: by its path, its folder name or its
/// id. A name two sources share is refused, never guessed.
fn find_source<'a>(sources: &'a [Source], wanted: &str) -> Result<&'a Source, String> {
    let wanted_path = wanted.trim_end_matches(['/', '\\']);
    let matches: Vec<&Source> = sources
        .iter()
        .filter(|s| {
            let path = s.path.to_string_lossy();
            let path = path.trim_end_matches(['/', '\\']);
            s.id == wanted
                || path == wanted_path
                || s.path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy() == wanted)
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => {
            let known: Vec<String> = sources
                .iter()
                .map(|s| s.path.display().to_string())
                .collect();
            Err(if known.is_empty() {
                format!("No source matches '{wanted}', and none is registered. `wenlan sources add <path>` adds one.")
            } else {
                format!(
                    "No source matches '{wanted}'. Name one of: {}.",
                    known.join(", ")
                )
            })
        }
        many => Err(format!(
            "'{wanted}' names {} sources. Give the full path of one of: {}.",
            many.len(),
            many.iter()
                .map(|s| s.path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// Why the folder or file cannot be read from here, when that is plain to see.
/// A Zotero collection has no folder here.
fn unreadable(source: &Source) -> Option<&'static str> {
    if source.source_type == wenlan_types::sources::SourceType::Zotero {
        return None;
    }
    let opened = if source.path.is_dir() {
        std::fs::read_dir(&source.path).map(drop)
    } else {
        std::fs::File::open(&source.path).map(drop)
    };
    match opened.err()?.kind() {
        std::io::ErrorKind::NotFound => Some("it is not there any more"),
        std::io::ErrorKind::PermissionDenied => {
            Some("this terminal may not open it. If Wenlan cannot either, give your user account read access to it")
        }
        _ => None,
    }
}

/// Each connected folder or file: where it is, how many files are in it, when
/// Wenlan last read it, and why it cannot read it now. `unreadable` says why
/// one cannot be read from here.
fn sources_as_text(
    sources: &[Source],
    unreadable: impl Fn(&Source) -> Option<&'static str>,
) -> String {
    use wenlan_types::sources::SyncStatus;
    if sources.is_empty() {
        return "Wenlan reads no folder yet. `wenlan sources add <folder>` connects one.\n".into();
    }
    let mut out = String::new();
    for source in sources {
        let mut said = vec![match source.file_count {
            1 => "1 file".to_string(),
            count => format!("{count} files"),
        }];
        if let Some(space) = &source.space {
            said.push(format!("Space: {space}"));
        }
        match source.queued_files + source.waiting_files {
            0 => {}
            left => said.push(format!("{left} still to read")),
        }
        if matches!(source.status, SyncStatus::Paused) {
            said.push("changes are not followed".into());
        }
        match (&source.status, source.last_sync, unreadable(source)) {
            (SyncStatus::Error(why) | SyncStatus::Unavailable(why), _, _) => {
                said.push(format!("cannot be read now: {why}"));
            }
            (_, _, Some(why)) => said.push(format!("cannot be read now: {why}")),
            (_, Some(at), None) => said.push(format!("last read {}", super::backup::day(at))),
            (_, None, None) => said.push("not read yet".into()),
        }
        match source.last_sync_errors {
            0 => {}
            1 => said.push("1 file had trouble".into()),
            many => said.push(format!("{many} files had trouble")),
        }
        out.push_str(&format!(
            "{}\n  {}\n",
            source
                .display_name
                .clone()
                .unwrap_or_else(|| source.path.display().to_string()),
            said.join(" · ")
        ));
    }
    out
}

/// The saved copy of a link: a saved link is a `webpage` keyed by its link.
async fn remove_saved_link(
    client: &WenlanClient,
    quiet: bool,
    wanted: &str,
    yes: bool,
) -> Result<()> {
    let files = client.list_indexed_files().await?;
    let same = |link: &str| link.trim_end_matches('/') == wanted.trim_end_matches('/');
    let Some(saved) = files.iter().find(|file| {
        file.source == "webpage" && (same(&file.source_id) || file.url.as_deref().is_some_and(same))
    }) else {
        anyhow::bail!(
            "No saved link matches '{wanted}'. Give the link as it was saved (`wenlan sources save` saves one)."
        );
    };
    let question = format!(
        "Delete Wenlan's saved copy of {wanted}? The link itself is not touched, and the copy cannot be brought back."
    );
    if !super::page_tools::confirm(&question, yes, "delete")? {
        if !quiet {
            println!("Nothing deleted.");
        }
        return Ok(());
    }
    client.delete_document("webpage", &saved.source_id).await?;
    if !quiet {
        println!("Deleted Wenlan's saved copy of {wanted}.");
    }
    Ok(())
}

async fn remove_source(client: &WenlanClient, quiet: bool, wanted: &str, yes: bool) -> Result<()> {
    if wanted.starts_with("http://") || wanted.starts_with("https://") {
        return remove_saved_link(client, quiet, wanted, yes).await;
    }
    let sources = client.list_sources().await?;
    let source = find_source(&sources, wanted).map_err(anyhow::Error::msg)?;
    let shown = source.path.display();
    let question = format!(
        "Stop reading {shown}? Files already taken in stay in Wenlan; this source stops syncing."
    );
    if !super::page_tools::confirm(&question, yes, "remove")? {
        if !quiet {
            println!("Nothing removed.");
        }
        return Ok(());
    }
    client.remove_source(&source.id).await?;
    if !quiet {
        println!("Stopped reading {shown}. Files already taken in stay in Wenlan.");
    }
    Ok(())
}

/// `registered` is the client without `--space`, for what is not filed by it:
/// finding and reading sources already added, and importing past chats.
pub async fn run_sources(
    client: &WenlanClient,
    registered: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    command: SourcesCommand,
    space: Option<&str>,
) -> Result<()> {
    match command {
        SourcesCommand::Read(_) => {
            unreachable!("sources read returns before a daemon client is made")
        }
        SourcesCommand::Add { path, source_type } if is_zip(&path) => {
            if source_type == SourceKind::Okf {
                anyhow::bail!(
                    "An OKF bundle is a folder. Unzip {} and add the folder.",
                    path.display()
                );
            }
            // Past chats go in no Space, so `--space` is not sent with them.
            import_chats(registered, format, quiet, &path, space).await
        }
        SourcesCommand::Add { path, source_type } => {
            run_in_space(client, registered, format, quiet, path, source_type, space).await
        }
        SourcesCommand::List => {
            let sources = client.list_sources().await?;
            if quiet {
                return Ok(());
            }
            match format {
                ResolvedFormat::Json => print_json(&sources),
                ResolvedFormat::Table => {
                    print!(
                        "{}",
                        sources_as_text(&sources, |source| {
                            client.is_local().then(|| unreadable(source)).flatten()
                        })
                    );
                    Ok(())
                }
            }
        }
        SourcesCommand::Remove { source, yes } => remove_source(client, quiet, &source, yes).await,
        SourcesCommand::AiMemory { action } => {
            super::ai_memory::run(client, format, quiet, action).await
        }
        SourcesCommand::Save {
            url,
            title,
            label,
            file,
            create_only,
        } => {
            let content = match file {
                Some(path) => std::fs::read_to_string(&path)
                    .with_context(|| format!("reading {}", path.display()))?,
                None => {
                    // An interactive TTY would block waiting for EOF.
                    if std::io::stdin().is_terminal() {
                        anyhow::bail!(
                            "No input. Provide --file <path> or pipe the text via stdin."
                        );
                    }
                    let mut text = String::new();
                    std::io::stdin()
                        .read_to_string(&mut text)
                        .context("reading stdin")?;
                    text
                }
            };
            let mut req = save_request(url, title, label, content, create_only)?;
            // Named in the request, not only in the header: the header alone
            // says this terminal is limited to that Space (`WENLAN_SPACE`).
            if let Some(space) = space {
                req.space = wenlan_types::WriteSpaceTarget::Named(space.to_string());
            }
            let resp = client.save_source(&req).await.map_err(|error| {
                if create_only && is_conflict(&error) {
                    anyhow::anyhow!(
                        "Already saved: {}. Nothing was changed; drop --create-only to replace it.",
                        req.url
                    )
                } else {
                    error
                }
            })?;
            if quiet {
                return Ok(());
            }
            match format {
                ResolvedFormat::Json => print_json(&resp)?,
                ResolvedFormat::Table => println!(
                    "Saved source {} (space: {})",
                    resp.document_id,
                    resp.space.as_deref().unwrap_or("uncategorized")
                ),
            }
            Ok(())
        }
    }
}

/// Validate `sources save` input. The link becomes the document's identity,
/// and only an http(s) link lets a page's citation open the original.
fn save_request(
    url: String,
    title: String,
    label: Option<String>,
    content: String,
    create_only: bool,
) -> Result<wenlan_types::requests::IngestWebpageRequest> {
    let url = url.trim().to_string();
    let scheme_ok = url
        .split_once("://")
        .map(|(scheme, rest)| {
            matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") && !rest.is_empty()
        })
        .unwrap_or(false);
    if !scheme_ok {
        anyhow::bail!("--url must be the original's http(s) link; got `{url}`");
    }
    let title = title.trim().to_string();
    if title.is_empty() {
        anyhow::bail!("--title is empty");
    }
    if content.trim().is_empty() {
        anyhow::bail!("Empty text. Provide --file or pipe the text via stdin.");
    }
    let metadata = label
        .map(|label| label.trim().to_ascii_lowercase())
        .filter(|label| !label.is_empty())
        .map(|label| std::collections::HashMap::from([("source_label".to_string(), label)]));
    Ok(wenlan_types::requests::IngestWebpageRequest {
        url,
        title,
        content,
        metadata,
        create_only,
        space: Default::default(),
    })
}

fn is_conflict(error: &anyhow::Error) -> bool {
    crate::client::refusal_status(error) == Some(reqwest::StatusCode::CONFLICT)
}

fn is_zip(path: &std::path::Path) -> bool {
    path.is_file()
        && path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
}

fn full_path(path: &std::path::Path) -> Result<PathBuf> {
    std::fs::canonicalize(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => {
            anyhow::anyhow!("There is no file or folder at {}.", path.display())
        }
        _ => anyhow::Error::new(error).context(format!("Could not open {}", path.display())),
    })
}

/// Bring in the chats of a ChatGPT or Claude export.
async fn import_chats(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    path: &std::path::Path,
    space: Option<&str>,
) -> Result<()> {
    let abs = full_path(path)?;
    let result = client
        .import_chat_export(&abs.to_string_lossy())
        .await
        .map_err(|error| {
            // Any other refusal already says what to do.
            if error.to_string().contains("No parser could handle") {
                anyhow::anyhow!("This ZIP is not a ChatGPT or Claude export. If it holds documents, unzip it and add the folder.")
            } else if is_conflict(&error) {
                anyhow::anyhow!("Wenlan is busy with a repair. Try again in a minute.")
            } else {
                error
            }
        })?;
    if space.is_some_and(|space| !space.trim().is_empty()) {
        eprintln!("wenlan: past chats are not filed in a Space, so --space was not used");
    }
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => print_json(&result)?,
        ResolvedFormat::Table => {
            println!("{}", chats_line(&result));
            if result.conversations_new + result.conversations_updated > 0 {
                print_next_step(client).await;
            }
        }
    }
    Ok(())
}

fn chats_line(result: &wenlan_types::import::ImportChatExportResponse) -> String {
    let chats = |count: usize| format!("{count} chat{}", if count == 1 { "" } else { "s" });
    let (new, updated) = (result.conversations_new, result.conversations_updated);
    let known = result.conversations_skipped_existing;
    let unreadable = match result.conversations_unreadable {
        0 => String::new(),
        n => format!("; {} left out because Wenlan could not read them", chats(n)),
    };
    let forgotten = match result.conversations_left_out {
        0 => String::new(),
        1 => " 1 chat you forgot was left out. To bring it in, restore it with `wenlan undo` and import again."
            .to_string(),
        n => format!(
            " {n} chats you forgot were left out. To bring them in, restore them with `wenlan undo` and import again."
        ),
    };
    let files_missing = match result.originals_failed {
        0 => String::new(),
        1 => " Not all files of 1 chat could be kept. Its text is in.".to_string(),
        n => format!(" Not all files of {n} chats could be kept. Their text is in."),
    };
    if new + updated == 0 && known > 0 {
        return format!(
            "Nothing new: {} already in Wenlan{unreadable}.{forgotten}",
            chats(known)
        );
    }
    if new + updated == 0 && unreadable.is_empty() && !forgotten.is_empty() {
        return forgotten.trim_start().to_string();
    }
    let mut line = format!("Imported {}", chats(new));
    if updated > 0 {
        line.push_str(&format!("; new messages added to {}", chats(updated)));
    }
    if known > 0 {
        line.push_str(&format!("; {} already in Wenlan", chats(known)));
    }
    line.push_str(&unreadable);
    line.push('.');
    line.push_str(&files_missing);
    line.push_str(&forgotten);
    line
}

/// Best effort: a failed count prints no hint, never an error.
async fn print_next_step(client: &WenlanClient) {
    let waiting = client.new_material_total().await.ok();
    // Allowed is not enough: with no model chosen nothing runs in the background.
    let background = super::setup::steep_is_set_up(&wenlan_core::config::load_config());
    if let Some(line) = next_step_line(background, waiting) {
        println!("{line}");
    }
}

/// The folder named during `wenlan setup`: one line when all of it was read,
/// the full counts otherwise.
pub(super) async fn bring_in_during_setup(client: &WenlanClient, folder: PathBuf) -> Result<()> {
    let name = folder.file_name().unwrap_or(folder.as_os_str());
    let name = name.to_string_lossy().into_owned();
    let source_type = SourceKind::Directory;
    let (id, stats) = register_and_sync(client, client, folder, source_type, None).await?;
    if stats.ingested > 0 && stats.ingested == stats.files_found && stats.left_out.unwrap_or(0) == 0
    {
        let s = if stats.ingested == 1 { "" } else { "s" };
        println!("Brought in {} file{s} from {name}.", stats.ingested);
    } else {
        print!("{}", format_stats(&id, &stats));
    }
    if stats.ingested > 0 || stats.queued_files.is_some_and(|queued| queued > 0) {
        print_next_step(client).await;
    }
    Ok(())
}

/// For a client that sends `space` as its Space header, so a
/// source added before under another Space gets one line saying where its
/// pages stay.
async fn run_in_space(
    client: &WenlanClient,
    registered: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    path: PathBuf,
    source_type: SourceKind,
    space: Option<&str>,
) -> Result<()> {
    let (id, stats) = register_and_sync(client, registered, path, source_type, space).await?;
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => print_json(&stats)?,
        ResolvedFormat::Table => {
            print!("{}", format_stats(&id, &stats));
            if stats.ingested > 0 || stats.queued_files.is_some_and(|queued| queued > 0) {
                print_next_step(client).await;
            }
        }
    }
    Ok(())
}

async fn register_and_sync(
    client: &WenlanClient,
    registered: &WenlanClient,
    path: PathBuf,
    source_type: SourceKind,
    space: Option<&str>,
) -> Result<(String, SyncStats)> {
    // Resolve to an absolute, canonical path so the daemon stores a stable key
    // and an idempotent re-run matches the existing registration.
    let abs = full_path(&path)?;
    let abs_str = plain_path(abs.to_string_lossy().into_owned());

    let source = register_source(client, registered, source_type, &abs_str).await?;
    if let Some(line) = earlier_space_line(space, source.space.as_deref()) {
        eprintln!("wenlan: {line}");
    }
    let id = source.id;
    let stats = registered.sync_source(&id).await?;
    Ok((id, stats))
}

/// The step after an import that left material no page uses yet, for the
/// mode Wenlan is in. `background` is whether Wenlan's own model does the
/// background work; `waiting` the material waiting for a page, when known.
fn next_step_line(background: bool, waiting: Option<u32>) -> Option<&'static str> {
    if waiting.unwrap_or(0) == 0 {
        return None;
    }
    Some(if background {
        "Wenlan is turning them into pages in the background."
    } else {
        "To turn them into pages, run /wenlan steep in Claude Code or $wenlan steep in Codex."
    })
}

/// One line when `--space` named a Space but the source was added before
/// with another one (or none): its pages stay where they are.
fn earlier_space_line(requested: Option<&str>, registered: Option<&str>) -> Option<String> {
    let requested = requested.map(str::trim).filter(|space| !space.is_empty())?;
    if registered == Some(requested) {
        return None;
    }
    Some(match registered {
        Some(earlier) => {
            format!("this source was added before to Space \"{earlier}\"; its pages stay there")
        }
        None => "this source was added before without a Space; its pages stay in Uncategorized"
            .to_string(),
    })
}

/// Register `abs_path` as a source of `source_type`, idempotently, returning
/// it.
///
/// The happy path is a single POST /api/sources. If the path is already
/// registered the POST fails (the daemon rejects a duplicate), so we recover
/// the existing id from the source list instead of erroring. A genuine failure
/// (path missing, reserved root, daemon down) surfaces the original POST error
/// because the list will not contain the path.
async fn register_source(
    client: &WenlanClient,
    registered: &WenlanClient,
    source_type: SourceKind,
    abs_path: &str,
) -> Result<Source> {
    match client.add_source(source_type.as_str(), abs_path).await {
        Ok(source) => Ok(source),
        Err(add_err) => {
            let existing = registered.list_sources().await.ok().and_then(|sources| {
                sources
                    .into_iter()
                    .find(|s| plain_path(s.path.to_string_lossy().into_owned()) == abs_path)
            });
            match existing {
                Some(s) => Ok(s),
                None => Err(add_err),
            }
        }
    }
}

fn format_stats(id: &str, stats: &SyncStats) -> String {
    let mut out = format!(
        "Synced {}: {} file(s) found, {} {}, {} skipped, {} error(s)\n",
        id,
        stats.files_found,
        stats.ingested,
        // A bundle's files are only handed over here, and read later.
        if stats.waiting_files.is_some() {
            "new or changed"
        } else {
            "ingested"
        },
        stats.skipped,
        stats.errors,
    );
    if let Some(detail) = &stats.error_detail {
        out.push_str(&format!("  error detail: {}\n", detail));
    }
    if let Some(paused) = &stats.paused {
        out.push_str(&format!("  steep paused: {}\n", paused));
    }
    match (stats.queued_files, stats.waiting_files) {
        (Some(queued), Some(waiting)) => out.push_str(&format!(
            "  {} file(s) queued for preparation, {} waiting for the next batch\n",
            queued, waiting
        )),
        (Some(queued), None) => out.push_str(&format!(
            "  {queued} file(s) still to be read in the background\n"
        )),
        _ => {}
    }
    let is_left_out = |reason: &str| matches!(reason, "unsupported" | "too_large");
    if let Some(total) = stats.left_out.filter(|total| *total > 0) {
        let named: Vec<String> = stats
            .skipped_files
            .iter()
            .filter(|file| is_left_out(&file.reason))
            .map(|file| match file.reason.as_str() {
                "too_large" => format!("{} (too large)", file.path),
                _ => file.path.clone(),
            })
            .collect();
        out.push_str(&format!(
            "  {total} file(s) left out. Wenlan reads .md and .txt up to 1 MB, .pdf and .docx up to 10 MB: {}",
            named.join(", ")
        ));
        match total.saturating_sub(named.len() as u64) {
            0 => out.push('\n'),
            more => out.push_str(&format!(" and {more} more\n")),
        }
    }
    for file in &stats.skipped_files {
        if is_left_out(&file.reason) {
            continue;
        }
        out.push_str(&format!(
            "  {}: {}\n",
            file.path,
            skip_reason_text(&file.reason)
        ));
    }
    out
}

/// Why a sync stored nothing from a file, in words. The daemon sends a code;
/// a reason it already wrote out is shown as it is.
fn skip_reason_text(code: &str) -> &str {
    match code {
        "unreadable" => "could not be opened, so nothing from it was changed; check its permissions and sync again",
        "too_large_kept" => "is now too large to read, so Wenlan keeps the text it read before; split the file to update it",
        "link_index" => "is a list of links; the notes it links to are read instead",
        PAGE_WAITS_FOR_MODEL => "was read and can be searched, but has no page until an AI model is ready to make one; see `wenlan steep status`",
        "wenlan_page" => "is one of Wenlan's own pages",
        "empty" => "has no text",
        "too_short" => "has too little text",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_an_import_the_next_step_follows_the_mode() {
        assert_eq!(
            next_step_line(false, Some(3)),
            Some("To turn them into pages, run /wenlan steep in Claude Code or $wenlan steep in Codex.")
        );
        assert_eq!(
            next_step_line(true, Some(3)),
            Some("Wenlan is turning them into pages in the background.")
        );
        // Nothing waiting for a page, or the count could not be read: no line.
        for background in [false, true] {
            assert_eq!(next_step_line(background, Some(0)), None);
            assert_eq!(next_step_line(background, None), None);
        }
    }

    #[test]
    fn ux_cli_4_connected_folders_are_listed_with_what_is_wrong() {
        use wenlan_types::sources::{SourceType, SyncStatus};
        assert_eq!(
            sources_as_text(&[], |_| None),
            "Wenlan reads no folder yet. `wenlan sources add <folder>` connects one.\n"
        );
        let notes = Source {
            display_name: None,
            id: "directory-notes".into(),
            source_type: SourceType::Directory,
            path: "/home/me/notes".into(),
            status: SyncStatus::Active,
            last_sync: None,
            file_count: 1,
            memory_count: 0,
            last_sync_errors: 2,
            last_sync_error_detail: None,
            space: Some("work".into()),
            queued_files: 0,
            waiting_files: 0,
            is_file: false,
        };
        let gone = Source {
            path: "/home/me/gone".into(),
            status: SyncStatus::Unavailable("the folder is not there".into()),
            file_count: 3,
            last_sync_errors: 0,
            space: None,
            ..notes.clone()
        };
        let once = Source {
            path: "/home/me/once".into(),
            status: SyncStatus::Paused,
            file_count: 5,
            waiting_files: 2,
            last_sync_errors: 0,
            space: None,
            ..notes.clone()
        };
        let deleted = Source {
            path: "/home/me/deleted".into(),
            waiting_files: 0,
            ..once.clone()
        };
        assert_eq!(
            sources_as_text(&[notes.clone(), gone, once, deleted], |source| source
                .path
                .ends_with("deleted")
                .then_some("it is not there any more")),
            "/home/me/notes\n  1 file · Space: work · not read yet · 2 files had trouble\n\
             /home/me/gone\n  3 files · cannot be read now: the folder is not there\n\
             /home/me/once\n  5 files · 2 still to read · changes are not followed · not read yet\n\
             /home/me/deleted\n  5 files · changes are not followed · cannot be read now: it is not there any more\n"
        );
        let mut collection = Source {
            display_name: Some("Thesis".into()),
            source_type: SourceType::Zotero,
            path: "zotero://collection/1".into(),
            ..notes
        };
        assert!(sources_as_text(&[collection.clone()], unreadable).starts_with("Thesis\n  1 file"));
        assert_eq!(unreadable(&collection), None);
        collection.source_type = SourceType::Directory;
        let dir = tempfile::tempdir().unwrap();
        collection.path = dir.path().join("gone");
        assert_eq!(unreadable(&collection), Some("it is not there any more"));
        collection.path = dir.path().to_path_buf();
        assert_eq!(unreadable(&collection), None);
    }

    #[test]
    fn a_chat_export_says_what_came_in() {
        let line = |new, updated, known, unreadable| {
            chats_line(&wenlan_types::import::ImportChatExportResponse {
                import_id: "i".into(),
                vendor: "claude".into(),
                conversations_total: new + updated + known + unreadable,
                conversations_new: new,
                conversations_updated: updated,
                conversations_skipped_existing: known,
                conversations_left_out: 0,
                conversations_unreadable: unreadable,
                memories_stored: new,
                originals_kept: 0,
                originals_failed: 0,
            })
        };
        assert_eq!(line(1, 0, 0, 0), "Imported 1 chat.");
        assert_eq!(
            line(2, 0, 3, 0),
            "Imported 2 chats; 3 chats already in Wenlan."
        );
        assert_eq!(
            line(0, 1, 3, 0),
            "Imported 0 chats; new messages added to 1 chat; 3 chats already in Wenlan."
        );
        assert_eq!(line(0, 0, 3, 0), "Nothing new: 3 chats already in Wenlan.");
        assert_eq!(
            line(1, 0, 0, 2),
            "Imported 1 chat; 2 chats left out because Wenlan could not read them."
        );
    }

    #[test]
    fn chats_line_reports_forgotten_chats() {
        let mut result = wenlan_types::import::ImportChatExportResponse {
            import_id: "i".into(),
            vendor: "claude".into(),
            conversations_total: 1,
            conversations_new: 0,
            conversations_updated: 0,
            conversations_skipped_existing: 0,
            conversations_left_out: 1,
            conversations_unreadable: 0,
            memories_stored: 0,
            originals_kept: 0,
            originals_failed: 0,
        };
        assert_eq!(
            chats_line(&result),
            "1 chat you forgot was left out. To bring it in, restore it with `wenlan undo` and import again."
        );
        result.conversations_new = 3;
        result.originals_failed = 1;
        assert!(chats_line(&result).starts_with(
            "Imported 3 chats. Not all files of 1 chat could be kept. Its text is in."
        ));
        result.conversations_left_out = 2;
        assert!(chats_line(&result).contains(
            "2 chats you forgot were left out. To bring them in, restore them with `wenlan undo` and import again."
        ));
    }

    fn stats(found: usize, ingested: usize, skipped: usize, errors: usize) -> SyncStats {
        SyncStats {
            files_found: found,
            ingested,
            skipped,
            errors,
            error_detail: None,
            paused: None,
            queued_files: None,
            waiting_files: None,
            skipped_files: Vec::new(),
            left_out: None,
        }
    }

    #[test]
    fn re_adding_under_another_space_says_where_the_pages_stay() {
        assert_eq!(earlier_space_line(None, Some("work")), None);
        assert_eq!(earlier_space_line(Some("work"), Some("work")), None);
        assert_eq!(
            earlier_space_line(Some("work"), Some("home")).as_deref(),
            Some("this source was added before to Space \"home\"; its pages stay there")
        );
        assert_eq!(
            earlier_space_line(Some("work"), None).as_deref(),
            Some("this source was added before without a Space; its pages stay in Uncategorized")
        );
    }

    #[test]
    fn save_request_keeps_link_label_and_text() {
        let req = save_request(
            " https://www.notion.so/team/Plan-abc ".into(),
            " Plan ".into(),
            Some(" Notion ".into()),
            "Body".into(),
            true,
        )
        .unwrap();
        assert_eq!(req.url, "https://www.notion.so/team/Plan-abc");
        assert_eq!(req.title, "Plan");
        assert_eq!(
            req.metadata
                .unwrap()
                .get("source_label")
                .map(String::as_str),
            Some("notion")
        );
        assert!(req.create_only);
        assert!(req.space.is_inherit());
    }

    #[test]
    fn save_request_refuses_non_http_links_and_empty_input() {
        for url in ["notion://abc", "example.com/a", "https://"] {
            assert!(save_request(url.into(), "T".into(), None, "Body".into(), false).is_err());
        }
        assert!(save_request(
            "https://a.b/c".into(),
            " ".into(),
            None,
            "Body".into(),
            false
        )
        .is_err());
        assert!(
            save_request("https://a.b/c".into(), "T".into(), None, "\n".into(), false).is_err()
        );
    }

    #[test]
    fn format_stats_renders_counts() {
        let out = format_stats("directory-notes", &stats(3, 2, 1, 0));
        assert!(out.contains("directory-notes"));
        assert!(out.contains("3 file(s) found"));
        assert!(out.contains("2 ingested"));
        assert!(out.contains("1 skipped"));
        assert!(out.contains("0 error(s)"));
    }

    #[test]
    fn format_stats_surfaces_error_detail_and_pause() {
        let s = SyncStats {
            error_detail: Some("file_read_errors".to_string()),
            paused: Some("llm backoff".to_string()),
            ..stats(4, 1, 0, 3)
        };
        let out = format_stats("directory-docs", &s);
        assert!(out.contains("file_read_errors"));
        assert!(out.contains("llm backoff"));
        assert!(!out.contains("queued"), "no batch line for a folder: {out}");
    }

    #[test]
    fn format_stats_says_why_a_file_was_not_read() {
        let s = SyncStats {
            skipped_files: [
                ("/notes/journal.md", "too_large_kept"),
                ("/notes/pic.png", "unsupported"),
            ]
            .map(
                |(path, reason)| wenlan_types::responses::SkippedSourceFile {
                    path: path.to_string(),
                    reason: reason.to_string(),
                },
            )
            .to_vec(),
            left_out: Some(3),
            ..stats(1, 0, 1, 0)
        };
        let out = format_stats("directory-notes", &s);
        assert!(
            out.contains("/notes/journal.md: is now too large to read"),
            "{out}"
        );
        assert!(out.contains("3 file(s) left out"), "{out}");
        assert!(out.contains("/notes/pic.png and 2 more"), "{out}");
    }

    #[test]
    fn format_stats_renders_okf_batch_position() {
        let s = SyncStats {
            queued_files: Some(1000),
            waiting_files: Some(200),
            ..stats(1200, 1000, 0, 0)
        };
        let out = format_stats("okf-wiki", &s);
        assert!(out.contains("1000 file(s) queued for preparation, 200 waiting"));
        assert!(out.contains("1000 new or changed"), "{out}");
        assert!(!out.contains("ingested"), "{out}");
    }
}
