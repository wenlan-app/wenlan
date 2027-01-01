// SPDX-License-Identifier: Apache-2.0
//! The person's own way to a page they stopped AI tools from reading. The page
//! commands call the MCP tools, which such a page refuses; when the person
//! runs the command, the same request goes to the daemon as theirs.

use std::io::IsTerminal;

use anyhow::{anyhow, bail, Context, Result};
use reqwest::Method;
use serde_json::{json, Value};
use wenlan_types::folder_space::FolderSpaceHint;
use wenlan_types::page_files::{few_names, PageFile, PageFilesResponse};
use wenlan_types::requests::{
    MovePageRequest, RefreshPageRequest, RenameKnowledgeFolderRequest, RenamePageRequest,
    RestorePageVersionRequest,
};
use wenlan_types::responses::{
    CreatePageResponse, ListMemoryRevisionsResponse, ListPageRevisionsResponse,
    MemoryWholeResponse, PageReadResponse, PageWriteOutcome, PageWriteResponse, RenamePageResponse,
    RestorePageVersionResponse, ONLY_SUMMARY_SAVED, PAGE_STOPPED,
};
use wenlan_types::WriteOutcome;

use super::tool::Caller;
use crate::client::WenlanClient;

/// Not a tool: the pages a page follows or links to, stopped ones included.
pub(super) const RELATED_PAGES: &str = "related_pages";

/// The person typed this command in a terminal: no agent, session or AI
/// tool's shell.
pub(super) fn is_the_persons(caller: &Caller) -> bool {
    caller.agent_name.is_none()
        && caller.session.is_none()
        && !super::page_tools::in_an_ai_tools_shell()
        && in_a_terminal()
}

/// A pipe for the text or the answer leaves the others open.
pub(crate) fn in_a_terminal() -> bool {
    std::io::stdin().is_terminal()
        || std::io::stdout().is_terminal()
        || std::io::stderr().is_terminal()
}

/// Only the refusal of a stopped page is asked again, and only for the person.
pub(super) fn takes_over(person: bool, said: &str) -> bool {
    person && said == PAGE_STOPPED
}

/// Named, set with WENLAN_DEFAULT_SPACE, or this folder's, as the tool finds it.
async fn this_folders_space(
    client: &WenlanClient,
    named: Option<String>,
) -> Result<Option<String>> {
    let set = crate::space_context::resolve_cli_space_offline(
        named,
        false,
        None,
        crate::space_context::CliSpaceOperation::Read,
    )?;
    match set.space {
        Some(space) => Ok(Some(space)),
        None => registered_space(client, &folder_hint()?).await,
    }
}

fn folder_hint() -> Result<FolderSpaceHint> {
    let home = dirs::home_dir();
    Ok(wenlan_types::folder_space::folder_space_hint(
        &std::env::current_dir()?,
        home.as_ref()
            .map(|home| wenlan_types::places::Place::SpacesFile.under(home))
            .as_deref(),
        home.as_deref(),
    ))
}

/// The folder settings can name a Space that is gone.
async fn registered_space(client: &WenlanClient, hint: &FolderSpaceHint) -> Result<Option<String>> {
    let spaces = client.list_spaces().await?;
    Ok(hint
        .registered(|name| spaces.iter().any(|space| space.name == name))
        .map(str::to_string))
}

/// This folder's Space as the tool finds it: one Wenlan has by that name, or
/// the one of the person's own repository here, which may have a new name.
async fn folder_space() -> Result<Option<String>> {
    let hint = folder_hint()?;
    let client = WenlanClient::from_env_with_context(None, None)?;
    if let Some(name) = registered_space(&client, &hint).await? {
        return Ok(Some(name));
    }
    // The tool looks no further in a folder the person gave a Space.
    if hint.mapped.is_some() {
        return Ok(None);
    }
    let Some(project) = super::store::own_project().await else {
        return Ok(None);
    };
    match client.project_space(project).await {
        Ok(found) => Ok(Some(found.space.name)),
        // None may be made here: the save went to the default then too.
        Err(error)
            if crate::client::refusal_status(&error) == Some(reqwest::StatusCode::CONFLICT) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// The Space a request is about. Only a Space it names narrows it, except that
/// a write by title also looks where the person works, to find the same page.
/// WENLAN_SPACE wins over all of them, also over the one in the request.
async fn space_of(
    tool: &str,
    arguments: &mut Value,
    locked: Option<String>,
    default: Option<String>,
    folder: impl std::future::Future<Output = Result<Option<String>>>,
) -> Result<Option<String>> {
    let by_title = tool == "write_page" && arguments.get("page_id").is_none();
    if let Some(locked) = locked {
        if by_title {
            arguments["space"] = json!(locked);
        }
        return Ok(Some(locked));
    }
    let named = arguments
        .get("space")
        .and_then(Value::as_str)
        .map(str::to_string);
    match named.or(default.filter(|_| by_title)) {
        None if by_title => folder.await,
        found => Ok(found),
    }
}

/// Run one tool's request as the person. The page commands are not async, so
/// it gets its own thread.
pub(super) fn call(tool: &str, arguments: &Value) -> Result<String> {
    let set = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|space| space.trim().to_string())
            .filter(|space| !space.is_empty())
    };
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?
                    .block_on(async {
                        let mut arguments = arguments.clone();
                        let locked = set("WENLAN_SPACE");
                        let is_locked = locked.is_some();
                        let default = set("WENLAN_DEFAULT_SPACE");
                        let space =
                            space_of(tool, &mut arguments, locked, default, folder_space()).await?;
                        let client = WenlanClient::from_env_with_context(None, space.as_deref())?;
                        answer(&client, tool, &arguments, is_locked).await
                    })
            })
            .join()
            .map_err(|_| anyhow!("page request failed"))?
    })
}

fn text<'a>(arguments: &'a Value, name: &str) -> Result<&'a str> {
    arguments
        .get(name)
        .and_then(Value::as_str)
        .with_context(|| format!("{name} is missing"))
}

fn number(arguments: &Value, name: &str) -> Result<i64> {
    arguments
        .get(name)
        .and_then(Value::as_i64)
        .with_context(|| format!("{name} is missing"))
}

/// Ask the daemon what `tool` asks it, and answer as the tool does. A delete
/// is not here: it has its own question for the person.
async fn answer(
    client: &WenlanClient,
    tool: &str,
    arguments: &Value,
    locked: bool,
) -> Result<String> {
    if tool == "doc_fix" {
        return doc_fix(client, arguments).await;
    }
    if tool == "list_pages" {
        let offset = number(arguments, "offset")?;
        let path = format!("/api/pages?knowledge_only=true&limit=200&offset={offset}");
        let mut pages: Value = client.page_json(Method::GET, &path, None::<&()>).await?;
        for row in pages["pages"].as_array_mut().into_iter().flatten() {
            row["page_id"] = row["id"].clone();
        }
        return Ok(pages.to_string());
    }
    if tool == "steep" && text(arguments, "action")? == "list" {
        let path = "/api/steep/worklist?limit=100";
        let list: Value = client.page_json(Method::GET, path, None::<&()>).await?;
        return Ok(list.to_string());
    }
    if tool == "rename_folder" {
        let body = RenameKnowledgeFolderRequest {
            path: text(arguments, "path")?.into(),
            name: text(arguments, "name")?.into(),
        };
        let path = "/api/knowledge/folders/rename";
        let done: Value = client.page_json(Method::POST, path, Some(&body)).await?;
        return Ok(done.to_string());
    }
    if tool == "write_page" && arguments.get("page_id").is_none() {
        let done = client
            .page_json(Method::POST, "/api/pages", Some(arguments))
            .await?;
        return Ok(created(&done));
    }
    if matches!(tool, "read_memory" | "get_memory_revisions") {
        return waiting_change(client, tool, text(arguments, "memory_id")?).await;
    }
    let Ok(id) = text(arguments, "page_id") else {
        bail!(PAGE_STOPPED);
    };
    let page = format!("/api/pages/{id}");
    match tool {
        "read_page" => read(client, &page, locked).await,
        RELATED_PAGES => {
            let found: PageReadResponse = client.page_json(Method::GET, &page, None::<&()>).await?;
            Ok(json!({ "basis": found.basis, "linked_changed": found.linked_changed }).to_string())
        }
        "get_page_links" => {
            let path = format!("{page}/links");
            let found: Value = client.page_json(Method::GET, &path, None::<&()>).await?;
            Ok(found.to_string())
        }
        "get_page_revisions" => {
            let path = format!("{page}/revisions");
            let mut found: ListPageRevisionsResponse =
                client.page_json(Method::GET, &path, None::<&()>).await?;
            found.history.retain(|item| item.is_listed());
            Ok(serde_json::to_string(&found)?)
        }
        "write_page" => {
            let body: RefreshPageRequest = serde_json::from_value(json!({
                "content": text(arguments, "content")?,
                "summary": arguments.get("summary"),
                "source_memory_ids": arguments.get("source_memory_ids").unwrap_or(&json!([])),
                "expected_version": number(arguments, "expected_version")?,
            }))?;
            let done = client.page_json(Method::PUT, &page, Some(&body)).await?;
            Ok(written(id, &done))
        }
        "rename_page" => {
            let body = RenamePageRequest {
                title: text(arguments, "title")?.into(),
                expected_version: number(arguments, "expected_version")?,
            };
            let path = format!("{page}/rename");
            let done = client.page_json(Method::POST, &path, Some(&body)).await?;
            Ok(renamed(&done))
        }
        "restore_page_version" => {
            let body = RestorePageVersionRequest {
                version: number(arguments, "version")?,
                expected_version: number(arguments, "expected_version")?,
                person_asked: None,
            };
            let path = format!("{page}/restore-version");
            let done: RestorePageVersionResponse =
                client.page_json(Method::POST, &path, Some(&body)).await?;
            let said = written(id, &done.write);
            Ok(match said.strip_prefix("Refreshed page ") {
                Some(rest) => format!("Restored version {} of page {rest}", done.restored_from),
                None => said,
            })
        }
        "move_page" => {
            let body = MovePageRequest {
                expected_storage_path: text(arguments, "expected_storage_path")?.into(),
                folder_path: text(arguments, "folder_path")?.into(),
                operation_id: text(arguments, "operation_id")?.into(),
            };
            let path = format!("{page}/move");
            let done: Value = client.page_json(Method::POST, &path, Some(&body)).await?;
            Ok(done.to_string())
        }
        "page_files" => files(client, &page, arguments).await,
        "page_basis" => {
            let mut path = format!("{page}/basis/{}", text(arguments, "basis_page_id")?);
            let (method, body) = match text(arguments, "action")? {
                "mark" => (Method::PUT, true),
                "confirm" => {
                    path.push_str("/confirm");
                    (Method::POST, true)
                }
                "diff" => {
                    path.push_str("/diff");
                    (Method::GET, false)
                }
                "remove" => (Method::DELETE, false),
                other => bail!("unknown page_basis action {other}"),
            };
            let version = match body {
                true => Some(json!({ "version": number(arguments, "version")? })),
                false => None,
            };
            let done: Value = client.page_json(method, &path, version.as_ref()).await?;
            Ok(done.to_string())
        }
        _ => bail!(PAGE_STOPPED),
    }
}

/// A page's waiting change is kept as a memory, and is read as one.
async fn waiting_change(client: &WenlanClient, tool: &str, id: &str) -> Result<String> {
    let path = |tail: &str| client.memory_path(id, tail);
    if tool == "get_memory_revisions" {
        let found: ListMemoryRevisionsResponse = client
            .page_json(Method::GET, &path("revisions")?, None::<&()>)
            .await?;
        return Ok(serde_json::to_string(&found)?);
    }
    let found: MemoryWholeResponse = client
        .page_json(Method::GET, &path("whole")?, None::<&()>)
        .await?;
    let memory = found
        .memory
        .context("No memory with that id. Search again to find it.")?;
    Ok(format!("{}\n\n{}", memory.title, memory.content))
}

async fn read(client: &WenlanClient, page: &str, locked: bool) -> Result<String> {
    let mut found: PageReadResponse = client
        .page_json(Method::GET, &format!("{page}?read=true"), None::<&()>)
        .await?;
    let links = if locked { "" } else { "?links=true" };
    let mut sources: Vec<wenlan_types::PageSourceWithMemory> = client
        .page_json(Method::GET, &format!("{page}/sources{links}"), None::<&()>)
        .await?;
    if locked {
        found
            .page
            .page
            .retain_readable_source_refs(&sources, &found.page.detached_memory_ids);
        sources.retain(|source| source.memory.is_some());
    }
    let mut value = serde_json::to_value(&found)?;
    // As the tool says them, not as the daemon sends them.
    let day = |at| {
        chrono::DateTime::from_timestamp(at, 0)
            .filter(|_| at > 0)
            .map(|at| {
                at.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d")
                    .to_string()
            })
    };
    if let Some(value) = value.as_object_mut() {
        value.extend(found.waiting_notes(day));
    }
    value["page"]["review_required"] = found.page.page.review_required.into();
    value["page"]["source_count"] = found.page.page.source_memory_ids.len().into();
    value["page"]["basis_count"] = found.basis.len().into();
    value["sources"] = serde_json::to_value(sources)?;
    Ok(value.to_string())
}

async fn files(client: &WenlanClient, page: &str, arguments: &Value) -> Result<String> {
    let path = format!("{page}/files");
    let action = text(arguments, "action")?;
    let value = match action {
        "list" => {
            let mut found: PageFilesResponse =
                client.page_json(Method::GET, &path, None::<&()>).await?;
            for file in &mut found.files {
                file.new_files = few_names(&file.new_files);
            }
            serde_json::to_value(found)?
        }
        "find" => {
            let body = json!({ "path": text(arguments, "path")? });
            client
                .page_json(Method::POST, &format!("{path}/find"), Some(&body))
                .await?
        }
        _ => {
            let body = json!({ "path": text(arguments, "path")?, "action": action });
            let mut file: PageFile = client.page_json(Method::POST, &path, Some(&body)).await?;
            file.new_files = few_names(&file.new_files);
            serde_json::to_value(file)?
        }
    };
    Ok(value.to_string())
}

/// The Space is found as the tool finds it: named, set, or this folder's.
async fn doc_fix(client: &WenlanClient, arguments: &Value) -> Result<String> {
    let named = arguments
        .get("space")
        .and_then(Value::as_str)
        .map(str::to_string);
    let space = this_folders_space(client, named)
        .await?
        .context("Name the Space with --space.")?;
    if text(arguments, "action")? == "follows" {
        let binding = client.repo_wiki_binding(&space).await?;
        let follows = binding.map(|binding| binding.follows).unwrap_or_default();
        return Ok(json!({ "follows": follows }).to_string());
    }
    let mut body = arguments.clone();
    if let Some(body) = body.as_object_mut() {
        body.remove("space");
    }
    let request = serde_json::from_value(body)?;
    let reply = client.repo_wiki_docs(&space, &request).await?;
    Ok(serde_json::to_string(&reply)?)
}

/// A title that already has a page adds no second one.
fn created(done: &CreatePageResponse) -> String {
    let mut said = match (&done.attached_to, done.write_outcome) {
        (Some(id), _) => format!(
            "Attached to existing page {id}. Your sources now back that page, but your text was not saved."
        ),
        (None, Some(WriteOutcome::ResolvedExisting)) => {
            format!("Page {} already exists; no duplicate was created.", done.id)
        }
        _ => format!("Created page {}", done.id),
    };
    if let Some(space) = &done.space {
        said.push_str(&format!("\nspace: {space}"));
    }
    for warning in &done.warnings {
        said.push_str(&format!("\nwarning: {warning}"));
    }
    said
}

fn renamed(done: &RenamePageResponse) -> String {
    let mut said = format!(
        "Renamed page to \"{}\" (version {}).",
        done.title, done.version
    );
    let others: Vec<String> = [
        (
            done.links_updated,
            "had their [[links]] updated to the new title",
        ),
        (
            done.links_pending_review,
            "are locked for review; their link update waits as a revision card",
        ),
        (done.links_not_updated, "still link to the old title"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, what)| format!(" Other pages that {what}: {count}."))
    .collect();
    said.push_str(&others.concat());
    said
}

/// What a write did, in the lines `write_receipt` reads.
fn written(id: &str, done: &PageWriteResponse) -> String {
    let kept = done.edits_not_applied.len();
    let mut said = if done.gated {
        let mut said = format!(
            "Page {id} needs review before machine changes land; staged a revision card, prose left unchanged.\ngated: true"
        );
        if let Some(card) = &done.revision_card_id {
            said.push_str(&format!("\nrevision_card_id: {card}"));
        }
        said
    } else {
        match done.write_outcome {
            Some(PageWriteOutcome::Unchanged) if done.next_step == ONLY_SUMMARY_SAVED => {
                format!("Refreshed page {id}: only its summary changed")
            }
            Some(PageWriteOutcome::Unchanged) => format!("Page unchanged: {id}"),
            None | Some(PageWriteOutcome::Wrote) => format!("Refreshed page {id}"),
            _ => format!("Page not updated: {id}"),
        }
    };
    for warning in &done.warnings {
        said.push_str(&format!("\nwarning: {warning}"));
    }
    if !done.sentence_proposals.is_empty() {
        said.push_str(&format!(
            "\nsentence_proposals: {}",
            done.sentence_proposals.len()
        ));
    }
    if kept > 0 {
        said.push_str(&format!("\nedits_not_applied: {kept}"));
    }
    for edit in &done.edits_not_applied {
        let wanted = match edit.after.as_str() {
            "" => "delete it".to_string(),
            after => format!("\"{after}\""),
        };
        let state = match &edit.proposal_id {
            Some(id) => format!("waits for the person as proposal {id}"),
            None => "dropped: a rewording is never proposed".to_string(),
        };
        said.push_str(&format!(
            "\n- kept \"{}\"; you wanted {wanted}; {state}",
            edit.before
        ));
    }
    if !done.next_step.is_empty() {
        said.push_str(&format!("\nnext_step: {}", done.next_step));
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::page_tools::tests::daemon_answering;

    /// Run one tool as the person; what it said, and the requests it made.
    async fn asked(tool: &str, arguments: Value, answers: &[Value]) -> (String, Vec<String>) {
        let keys = tempfile::tempdir().unwrap();
        std::fs::write(
            wenlan_types::person_key::path_in(keys.path()),
            format!("{}\n", "5e".repeat(32)),
        )
        .unwrap();
        let (base, served) = daemon_answering(answers.iter().map(Value::to_string).collect());
        let client = WenlanClient::for_test(&base).with_person_key_root(keys.path());
        let said = answer(&client, tool, &arguments, false).await.unwrap();
        let seen = served.join().unwrap();
        for request in &seen {
            assert!(
                request.contains(wenlan_types::requests::PERSON_KEY_HEADER),
                "{tool} was not asked as the person: {request}"
            );
        }
        (said, seen)
    }

    fn a_page_read() -> Value {
        json!({ "page": {
            "id": "page_1", "title": "Plan", "content": "Text.", "source_memory_ids": [],
            "version": 3, "status": "active", "created_at": "2026-10-01T00:00:00Z",
            "last_compiled": "2026-10-01T00:00:00Z", "last_modified": "2026-10-01T00:00:00Z",
            "sources_updated_count": 0, "user_edited": true, "creation_kind": "authored",
        } })
    }

    #[test]
    fn only_a_stopped_page_is_asked_again_and_only_for_the_person() {
        assert!(takes_over(true, PAGE_STOPPED));
        assert!(!takes_over(false, PAGE_STOPPED));
        assert!(!takes_over(true, "Page not found."));
        let agent = Caller {
            agent_name: Some("codex".into()),
            ..Caller::default()
        };
        assert!(!is_the_persons(&agent));
    }

    #[tokio::test]
    async fn the_person_writes_a_stopped_page() {
        let (said, seen) = asked(
            "write_page",
            json!({ "page_id": "page_1", "content": "New.", "expected_version": 3,
                    "source_memory_ids": ["mem_1"] }),
            &[json!({ "ok": true, "write_outcome": "wrote", "warnings": ["w"] })],
        )
        .await;
        assert_eq!(said, "Refreshed page page_1\nwarning: w");
        assert!(seen[0].starts_with("put /api/pages/page_1 "), "{seen:?}");
        assert!(seen[0].contains("\"expected_version\":3"), "{seen:?}");
        assert!(seen[0].contains("mem_1"), "{seen:?}");
    }

    #[tokio::test]
    async fn the_person_writes_by_the_title_of_a_stopped_page() {
        let (said, seen) = asked(
            "write_page",
            json!({ "title": "Plan", "content": "New." }),
            &[json!({ "id": "page_1", "write_outcome": "resolved_existing" })],
        )
        .await;
        assert_eq!(
            said,
            "Page page_1 already exists; no duplicate was created."
        );
        assert!(seen[0].starts_with("post /api/pages "), "{seen:?}");
    }

    #[tokio::test]
    async fn a_write_by_title_looks_where_the_person_works() {
        let some = |name: &str| Some(name.to_string());
        let folder = || async { Ok(Some("Work".to_string())) };
        let mut by_title = json!({ "title": "Plan", "content": "New." });
        let found = space_of("write_page", &mut by_title, None, None, folder())
            .await
            .unwrap();
        assert_eq!(found, some("Work"));
        let found = space_of("write_page", &mut by_title, None, some("Set"), folder())
            .await
            .unwrap();
        assert_eq!(found, some("Set"));
        let mut by_id = json!({ "page_id": "page_1", "content": "New." });
        let found = space_of("write_page", &mut by_id, None, some("Set"), folder())
            .await
            .unwrap();
        assert_eq!(found, None);
        // A locked Space also replaces the one the command names.
        by_title["space"] = json!("Other");
        let found = space_of("write_page", &mut by_title, some("Locked"), None, folder())
            .await
            .unwrap();
        assert_eq!(found, some("Locked"));
        assert_eq!(by_title["space"], "Locked");
    }

    #[tokio::test]
    async fn the_person_reads_a_stopped_pages_waiting_change() {
        let asks = json!({ "memory_id": "mem_1" });
        let history = json!({ "current_source_id": "mem_1", "entries": [], "chain_depth": 0 });
        let (_, seen) = asked("get_memory_revisions", asks, &[history]).await;
        assert!(
            seen[0].starts_with("get /api/memory/mem_1/revisions "),
            "{seen:?}"
        );
    }

    #[tokio::test]
    async fn ux_hist_1_a_stopped_pages_history_leaves_out_a_rename_too() {
        let edit = |version: i64, by: &str| json!({ "kind": "ai_edit", "at": version, "version": version, "edited_by": by });
        let history = json!({
            "page_id": "page_1", "current_version": 3, "user_edited": false, "entries": [],
            "history": [edit(3, "title_rename"), edit(2, "agent_refresh")],
        });
        let asks = json!({ "page_id": "page_1" });
        let (said, _) = asked("get_page_revisions", asks, &[history]).await;
        let said: Value = serde_json::from_str(&said).unwrap();
        let listed = said["history"].as_array().unwrap();
        assert_eq!(listed.len(), 1, "{said}");
        assert_eq!(listed[0]["version"], 2);
    }

    #[tokio::test]
    async fn the_person_dismisses_a_change_and_removes_or_moves_a_space() {
        let keys = tempfile::tempdir().unwrap();
        std::fs::write(
            wenlan_types::person_key::path_in(keys.path()),
            format!("{}\n", "5e".repeat(32)),
        )
        .unwrap();
        let (base, served) = daemon_answering(vec![
            json!({ "target_source_id": "page_1", "wrote": false, "dismissed": true }).to_string(),
            json!({ "deleted": "My Atlas" }).to_string(),
            json!({ "affected": 2 }).to_string(),
        ]);
        let client = WenlanClient::for_test(&base).with_person_key_root(keys.path());
        assert!(client.dismiss_revision("mem_1").await.unwrap().dismissed);
        client.delete_space("My Atlas").await.unwrap();
        assert_eq!(client.move_space("Atlas", "Archive").await.unwrap(), 2);
        let seen = served.join().unwrap();
        for (request, start) in seen.iter().zip([
            "post /api/memory/revision/mem_1/dismiss ",
            "delete /api/spaces/my%20atlas ",
            "post /api/spaces/atlas/move-to/archive ",
        ]) {
            assert!(request.starts_with(start), "{request}");
            assert!(
                request.contains(wenlan_types::requests::PERSON_KEY_HEADER),
                "{request}"
            );
        }
    }

    #[tokio::test]
    async fn the_person_sees_the_stopped_pages_a_page_follows_or_links_to() {
        let page = json!({ "page_id": "page_1" });
        let mut read = a_page_read();
        read["linked_changed"] = json!([{ "page_id": "page_2", "title": "Plan", "version": 4 }]);
        let (said, seen) = asked(RELATED_PAGES, page, &[read]).await;
        assert!(seen[0].starts_with("get /api/pages/page_1 "), "{seen:?}");
        let said: Value = serde_json::from_str(&said).unwrap();
        assert_eq!(said["linked_changed"][0]["title"], "Plan");
    }

    #[tokio::test]
    async fn a_stopped_page_reads_in_the_shape_the_tool_gives() {
        let mut read = a_page_read();
        read["sentences_waiting"] = json!(["It ships in March."]);
        read["update_waiting"] = json!(true);
        let (said, _) = asked(
            "read_page",
            json!({ "page_id": "page_1" }),
            &[read, json!([])],
        )
        .await;
        let said: Value = serde_json::from_str(&said).unwrap();
        assert_eq!(
            said["sentences_waiting"]["sentences"][0],
            "It ships in March."
        );
        assert!(said["update_waiting"].is_string(), "{said}");
    }

    #[tokio::test]
    async fn the_person_renames_a_stopped_page() {
        let (said, seen) = asked(
            "rename_page",
            json!({ "page_id": "page_1", "title": "B", "expected_version": 3 }),
            &[json!({ "id": "page_1", "title": "B", "version": 4, "links_updated": 2 })],
        )
        .await;
        assert_eq!(
            said,
            "Renamed page to \"B\" (version 4). Other pages that had their [[links]] updated to the new title: 2."
        );
        assert!(
            seen[0].starts_with("post /api/pages/page_1/rename "),
            "{seen:?}"
        );
    }

    #[tokio::test]
    async fn the_person_moves_a_stopped_page() {
        let (said, seen) = asked(
            "move_page",
            json!({ "page_id": "page_1", "folder_path": "b", "expected_storage_path": "a/p.md",
                    "operation_id": "cli-1" }),
            &[json!({ "storage_path": "b/p.md" })],
        )
        .await;
        assert!(said.contains("b/p.md"), "{said}");
        assert!(
            seen[0].starts_with("post /api/pages/page_1/move "),
            "{seen:?}"
        );
    }

    #[tokio::test]
    async fn the_person_restores_a_stopped_page() {
        let (said, seen) = asked(
            "restore_page_version",
            json!({ "page_id": "page_1", "version": 2, "expected_version": 3 }),
            &[json!({ "restored_from": 2, "write": { "ok": true, "write_outcome": "wrote" } })],
        )
        .await;
        assert_eq!(said, "Restored version 2 of page page_1");
        assert!(
            seen[0].starts_with("post /api/pages/page_1/restore-version "),
            "{seen:?}"
        );
    }

    #[tokio::test]
    async fn the_person_sees_and_settles_a_stopped_pages_files() {
        let list = json!({ "page_id": "page_1", "action": "list" });
        let (said, seen) = asked("page_files", list, &[json!({ "files": [] })]).await;
        assert!(said.contains("\"files\":[]"), "{said}");
        assert!(
            seen[0].starts_with("get /api/pages/page_1/files "),
            "{seen:?}"
        );
        let find = json!({ "page_id": "page_1", "action": "find", "path": "/a.pdf" });
        let (_, seen) = asked("page_files", find, &[json!({ "found": [] })]).await;
        assert!(
            seen[0].starts_with("post /api/pages/page_1/files/find "),
            "{seen:?}"
        );
        let fine = json!({ "page_id": "page_1", "action": "fine", "path": "/a.pdf" });
        let file = json!({ "card": "A", "path": "/a.pdf", "kind": "other", "state": "ok" });
        let (said, seen) = asked("page_files", fine, &[file]).await;
        assert!(said.contains("\"state\":\"ok\""), "{said}");
        assert!(seen[0].contains("\"action\":\"fine\""), "{seen:?}");
    }

    #[tokio::test]
    async fn the_person_makes_a_page_follow_a_stopped_page_and_stops_it() {
        let both = |action: &str| json!({ "action": action, "page_id": "page_1", "basis_page_id": "page_2", "version": 3 });
        let (_, seen) = asked("page_basis", both("mark"), &[json!({})]).await;
        assert!(
            seen[0].starts_with("put /api/pages/page_1/basis/page_2 "),
            "{seen:?}"
        );
        assert!(seen[0].contains("{\"version\":3}"), "{seen:?}");
        let (_, seen) = asked("page_basis", both("remove"), &[json!({})]).await;
        assert!(
            seen[0].starts_with("delete /api/pages/page_1/basis/page_2 "),
            "{seen:?}"
        );
    }

    #[tokio::test]
    async fn the_person_makes_a_file_follow_a_stopped_page() {
        let (_, seen) = asked(
            "doc_fix",
            json!({ "action": "follow", "page_id": "page_1", "files": ["README.md"], "space": "demo" }),
            &[json!({ "open": 0 })],
        )
        .await;
        assert!(
            seen[0].starts_with("post /api/spaces/demo/wiki/docs "),
            "{seen:?}"
        );
        let (said, seen) = asked(
            "doc_fix",
            json!({ "action": "follows", "space": "demo" }),
            &[Value::Null],
        )
        .await;
        assert_eq!(said, "{\"follows\":[]}");
        assert!(
            seen[0].starts_with("get /api/spaces/demo/wiki/repo "),
            "{seen:?}"
        );
    }

    /// The folder settings name "Gone", which Wenlan no longer has.
    #[tokio::test]
    async fn a_folder_uses_its_repository_when_its_set_space_is_gone() {
        let space = json!({
            "id": "1", "name": "Atlas", "description": null, "suggested": false,
            "starred": false, "is_default": false, "sort_order": 0, "memory_count": 0,
            "entity_count": 0, "created_at": 0.0, "updated_at": 0.0,
        });
        let (base, served) = daemon_answering(vec![json!([space]).to_string()]);
        let hint = FolderSpaceHint {
            mapped: Some("Gone".into()),
            repository: Some("Atlas".into()),
        };
        let found = registered_space(&WenlanClient::for_test(&base), &hint).await;
        assert_eq!(found.unwrap().as_deref(), Some("Atlas"));
        served.join().unwrap();
    }

    #[tokio::test]
    async fn an_address_written_another_way_still_removes_a_space_and_lists_follows() {
        let keys = tempfile::tempdir().unwrap();
        std::fs::write(
            wenlan_types::person_key::path_in(keys.path()),
            format!("{}\n", "5e".repeat(32)),
        )
        .unwrap();
        let (base, served) = daemon_answering(vec![
            json!({ "deleted": "My Atlas" }).to_string(),
            Value::Null.to_string(),
        ]);
        let client = WenlanClient::for_test(&base.replace("http://", "HTTP://"))
            .with_person_key_root(keys.path());
        client.delete_space("My Atlas").await.unwrap();
        assert!(client.repo_wiki_binding("demo").await.unwrap().is_none());
        let seen = served.join().unwrap();
        assert!(seen[0].starts_with("delete /api/spaces/my%20atlas "));
        assert!(seen[1].starts_with("get /api/spaces/demo/wiki/repo "));
    }
}
