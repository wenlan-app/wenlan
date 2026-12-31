// SPDX-License-Identifier: Apache-2.0
//! Immutable files for a future online page snapshot. The library pass supplies
//! the synchronized versions; the page routes supply the visible page data.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};

#[derive(Clone, Default)]
pub struct SnapshotSetting(Arc<std::sync::atomic::AtomicBool>);

impl SnapshotSetting {
    fn enabled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn set_for_test(&self, enabled: bool) {
        self.0.store(enabled, Ordering::SeqCst);
    }
}

struct Job {
    event: wenlan_core::shared_space::LibraryPassEvent,
    revision: u64,
}

struct Worker {
    state: Weak<tokio::sync::RwLock<crate::state::ServerState>>,
    revision: Arc<AtomicU64>,
    sender: tokio::sync::mpsc::UnboundedSender<Job>,
}

static WORKERS: LazyLock<Mutex<HashMap<usize, Worker>>> = LazyLock::new(Default::default);

/// Install the pass observer for this daemon's database. No daemon or account
/// is opened by the observer: it uses the state already owned by the server.
pub(crate) fn register(state: &crate::state::SharedState) {
    let Ok(guard) = state.try_read() else { return };
    let Some(db) = guard.db.as_ref() else { return };
    let key = Arc::as_ptr(db) as usize;
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let mut workers = WORKERS.lock().unwrap_or_else(|e| e.into_inner());
    workers.retain(|_, worker| worker.state.strong_count() > 0);
    if workers
        .get(&key)
        .is_some_and(|worker| worker.state.ptr_eq(&Arc::downgrade(state)))
    {
        return;
    }
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let revision = Arc::new(AtomicU64::new(0));
    let weak = Arc::downgrade(state);
    runtime.spawn(run_jobs(weak.clone(), revision.clone(), receiver));
    workers.insert(
        key,
        Worker {
            state: weak,
            revision,
            sender,
        },
    );
    wenlan_core::shared_space::observe_library_passes(enqueue);
}

fn enqueue(event: wenlan_core::shared_space::LibraryPassEvent) {
    let workers = WORKERS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(worker) = workers.get(&event.database) else {
        return;
    };
    let revision = if event.synced.is_none() {
        worker.revision.fetch_add(1, Ordering::SeqCst) + 1
    } else {
        worker.revision.load(Ordering::SeqCst)
    };
    let _ = worker.sender.send(Job { event, revision });
}

async fn run_jobs(
    state: Weak<tokio::sync::RwLock<crate::state::ServerState>>,
    revision: Arc<AtomicU64>,
    mut receiver: tokio::sync::mpsc::UnboundedReceiver<Job>,
) {
    let mut warned = std::collections::HashSet::new();
    while let Some(job) = receiver.recv().await {
        let Some(state) = state.upgrade() else { break };
        let setting = state.read().await.online_snapshot_enabled.clone();
        let chosen = job.event.folder;
        let device = job.event.device_id;
        let outcome = if let Some(synced) = job.event.synced {
            if !setting.enabled() || revision.load(Ordering::SeqCst) != job.revision {
                continue;
            }
            let folder = chosen.clone();
            let id = device.clone();
            if !tokio::task::spawn_blocking(move || named_main(&folder, &id))
                .await
                .unwrap_or(false)
            {
                continue;
            }
            let entries = match page_entries(state, &synced).await {
                Ok(entries) => entries,
                Err(error) => {
                    if warned.insert(chosen.clone()) {
                        tracing::warn!("[online snapshot] page selection failed: {error}");
                    }
                    continue;
                }
            };
            let folder = chosen.clone();
            let current = revision.clone();
            let expected = job.revision;
            tokio::task::spawn_blocking(move || {
                if !setting.enabled() || current.load(Ordering::SeqCst) != expected {
                    return Ok(());
                }
                if named_main(&folder, &device) {
                    publish_selected(&folder, entries, || Ok(()))
                } else {
                    Ok(())
                }
            })
            .await
        } else {
            if setting.enabled() {
                continue;
            }
            let folder = chosen.clone();
            tokio::task::spawn_blocking(move || {
                if setting.enabled() {
                    return Ok(());
                }
                remove_if_main(&folder, &device)
            })
            .await
        };
        match outcome {
            Ok(Ok(())) => {
                warned.remove(&chosen);
            }
            Ok(Err(error)) => {
                if warned.insert(chosen) {
                    tracing::warn!("[online snapshot] file work failed: {error}");
                }
            }
            Err(error) => {
                if warned.insert(chosen) {
                    tracing::warn!("[online snapshot] file task failed: {error}");
                }
            }
        }
    }
}

// The relay's query connection sets remote-mcp in
// wenlan-remote-link/src/remote_relay/runtime.rs; the MCP client sends it
// as x-agent-name in wenlan-mcp/src/client.rs.
fn web_caller_headers() -> axum::http::HeaderMap {
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        "x-agent-name",
        axum::http::HeaderValue::from_static("remote-mcp"),
    );
    headers
}

struct SelectedPages {
    pages: Vec<Result<serde_json::Value, String>>,
    held_back: usize,
}

// Read the web AI tool's browse and detail handlers at the versions the pass left in step.
async fn page_entries(
    state: crate::state::SharedState,
    synced: &HashMap<String, i64>,
) -> Result<SelectedPages, String> {
    use crate::member_view::PageResponse;
    use crate::page_routes::{handle_get_page, handle_list_pages, ToolReadQuery};
    use axum::extract::{Path as AxumPath, Query, State};

    let headers = web_caller_headers();
    let mut held_back = 0;
    let mut offset = 0;
    let mut ids = Vec::new();
    loop {
        let params = HashMap::from([
            ("status".to_string(), "active".to_string()),
            ("knowledge_only".to_string(), "true".to_string()),
            ("limit".to_string(), "200".to_string()),
            ("offset".to_string(), offset.to_string()),
        ]);
        let response = handle_list_pages(
            State(state.clone()),
            headers.clone(),
            crate::space_header::SpaceHeader(None),
            crate::truth_guard::TruthView::automatic(),
            Query(params),
        )
        .await
        .map_err(|e| e.to_string())?;
        let PageResponse::Local(response) = response else {
            return Err("page list returned a member view".into());
        };
        let count = response.pages.len();
        for entry in response.pages {
            if synced.get(&entry.page.id) == Some(&entry.page.version) {
                ids.push(entry.page.id);
            } else {
                held_back += 1;
            }
        }
        if count < 200 {
            break;
        }
        offset += count;
    }
    ids.sort();
    ids.dedup();
    let mut entries = Vec::with_capacity(ids.len());
    for id in ids {
        let response = handle_get_page(
            State(state.clone()),
            headers.clone(),
            crate::space_header::SpaceHeader(None),
            crate::truth_guard::TruthView::automatic(),
            AxumPath(id.clone()),
            Query(ToolReadQuery { read: false }),
        )
        .await;
        entries.push(match response {
            Ok(PageResponse::Local(page)) if synced.get(&id) == Some(&page.page.page.version) => {
                serde_json::to_value(page).map_err(|e| e.to_string())
            }
            Ok(_) => Err("page changed or became unavailable after the pass".into()),
            Err(error) => Err(error.to_string()),
        });
    }
    Ok(SelectedPages {
        pages: entries,
        held_back,
    })
}

const PART_LIMIT: usize = 1_000_000;

#[derive(Debug, Serialize, Deserialize)]
struct Pointer {
    format: u32,
    generation: String,
    manifest_sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    format: u32,
    made_at: String,
    pages: usize,
    left_out: usize,
    /// Pages this computer's list answers that the library copy does not hold
    /// at that version: still being typed, waiting for approval with an
    /// unfinished edit, or in a Space shared separately.
    #[serde(default)]
    not_in_copy: usize,
    parts: Vec<Part>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Part {
    name: String,
    bytes: usize,
    sha256: String,
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn generation_name(name: &str) -> bool {
    name.strip_prefix("gen-").is_some_and(|id| {
        !id.is_empty() && !name.contains('/') && !name.contains('\\') && !name.contains('\0')
    })
}

fn part_name(name: &str) -> bool {
    name.strip_prefix("part-")
        .and_then(|s| s.strip_suffix(".json"))
        .is_some_and(|n| n.len() >= 5 && n.bytes().all(|b| b.is_ascii_digit()))
}

fn plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

fn plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

// Unlike the existing reading-copy rule, an unnamed main does not authorize
// an online snapshot. Read the folder each time, including before cleanup.
fn named_main(chosen: &Path, device_id: &str) -> bool {
    if device_id.is_empty() {
        return false;
    }
    let engine = wenlan_core::shared_space::library::engine_folder(chosen);
    wenlan_core::shared_space::read_space_file(&engine)
        .ok()
        .flatten()
        .is_some_and(|file| {
            file.library && !file.main_device.is_empty() && file.main_device == device_id
        })
}

/// These two operations are blocking. Schedule them with `spawn_blocking`;
/// never let a snapshot failure become a library sync failure.
fn remove_if_main(chosen: &Path, device_id: &str) -> io::Result<()> {
    if named_main(chosen, device_id) {
        remove(chosen)
    } else {
        Ok(())
    }
}

#[cfg(test)]
fn publish_if_main(
    chosen: &Path,
    device_id: &str,
    entries: Vec<Result<serde_json::Value, String>>,
) -> io::Result<()> {
    if named_main(chosen, device_id) {
        publish(chosen, entries)
    } else {
        Ok(())
    }
}

fn parse<T: for<'a> Deserialize<'a>>(bytes: &[u8]) -> io::Result<T> {
    serde_json::from_slice(bytes).map_err(io::Error::other)
}

fn encode<T: Serialize>(value: &T) -> io::Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(io::Error::other)
}

// A pointerless root is ours only if every entry has our file or generation shape.
fn generation_shape(dir: &Path) -> io::Result<bool> {
    if !plain_dir(dir) {
        return Ok(false);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Ok(false);
        };
        if !(name == "manifest.json" || (name.starts_with("part-") && name.ends_with(".json")))
            || !plain_file(&entry.path())
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn pointer(root: &Path) -> io::Result<Option<Pointer>> {
    match fs::symlink_metadata(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
        Ok(m) if !m.file_type().is_dir() => {
            return Err(invalid("online folder is not a directory"))
        }
        Ok(_) => {}
    }
    let path = root.join("current.json");
    if !plain_file(&path) {
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            let name = entry.file_name();
            let ours = name == "current.json.tmp" && plain_file(&entry.path());
            if !ours
                && (!name.to_str().is_some_and(generation_name)
                    || !generation_shape(&entry.path())?)
            {
                return Err(invalid(
                    "online folder has no valid pointer and contains foreign files",
                ));
            }
        }
        return Ok(None);
    }
    let p: Pointer = parse(&fs::read(path)?)?;
    if p.format != 1 || !generation_name(&p.generation) {
        return Err(invalid("invalid online pointer"));
    }
    Ok(Some(p))
}

fn remove_pointer_temp(root: &Path) -> io::Result<()> {
    let path = root.join("current.json.tmp");
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) if m.file_type().is_file() => fs::remove_file(path),
        Ok(_) => Err(invalid("pointer temp is not a regular file")),
    }
}

fn manifest(root: &Path, generation: &str) -> io::Result<(Manifest, Vec<u8>)> {
    if !generation_name(generation) {
        return Err(invalid("invalid generation name"));
    }
    let dir = root.join(generation);
    let path = dir.join("manifest.json");
    if !plain_dir(&dir) || !plain_file(&path) {
        return Err(invalid("manifest is not a regular file"));
    }
    let bytes = fs::read(path)?;
    let m: Manifest = parse(&bytes)?;
    if m.format != 1 || m.parts.iter().any(|part| !part_name(&part.name)) {
        return Err(invalid("invalid manifest"));
    }
    Ok((m, bytes))
}

fn current_matches(
    root: &Path,
    p: &Pointer,
    parts: &[Vec<u8>],
    pages: usize,
    left_out: usize,
    not_in_copy: usize,
) -> bool {
    let Ok((m, bytes)) = manifest(root, &p.generation) else {
        return false;
    };
    if digest(&bytes) != p.manifest_sha256
        || m.parts.len() != parts.len()
        || m.pages != pages
        || m.left_out != left_out
        || m.not_in_copy != not_in_copy
        || !serde_json::from_slice::<serde_json::Value>(&bytes)
            .is_ok_and(|value| value.get("not_in_copy").is_some())
    {
        return false;
    }
    m.parts.iter().zip(parts).all(|(part, bytes)| {
        let path = root.join(&p.generation).join(&part.name);
        part.bytes == bytes.len()
            && part.sha256 == digest(bytes)
            && plain_file(&path)
            && fs::read(path).is_ok_and(|found| digest(&found) == part.sha256)
    })
}

// A generation with only our file shapes can be removed in full. Otherwise
// a valid manifest authorizes only its listed files, leaving unknown files.
fn clean_generations(root: &Path, keep: Option<&str>) -> io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !generation_name(name) || Some(name) == keep || !plain_dir(&entry.path()) {
            continue;
        }
        let dir = entry.path();
        if generation_shape(&dir)? {
            for file in fs::read_dir(&dir)? {
                fs::remove_file(file?.path())?;
            }
        } else if let Ok((m, _)) = manifest(root, name) {
            for part in m.parts {
                let path = dir.join(part.name);
                if plain_file(&path) {
                    fs::remove_file(path)?;
                }
            }
            fs::remove_file(dir.join("manifest.json"))?;
        } else {
            continue;
        }
        match fs::remove_dir(dir) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => (),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Remove only listed snapshot files. Caller must establish that this computer
/// is the named main computer and run this blocking work off the async runtime.
fn remove(chosen: &Path) -> io::Result<()> {
    let root = chosen.join("wenlan-online");
    let old = pointer(&root)?;
    if !plain_dir(&root) {
        return Ok(());
    }
    remove_pointer_temp(&root)?;
    // Already switched off beside someone else's file: other generations
    // still go (one may hold pages from a write that was cut off), and the
    // empty one stays as it is, so the folder does not change every pass.
    if let Some(p) = old.as_ref().filter(|p| {
        manifest(&root, &p.generation)
            .is_ok_and(|(m, bytes)| digest(&bytes) == p.manifest_sha256 && m.parts.is_empty())
    }) {
        clean_generations(&root, Some(&p.generation))?;
        let mut others = false;
        for entry in fs::read_dir(&root)? {
            let name = entry?.file_name();
            others |= name != "current.json" && name.to_str() != Some(p.generation.as_str());
        }
        if others {
            return Ok(());
        }
    }
    clean_generations(&root, None)?;
    // If foreign files remain, publish an empty generation and pointer to keep
    // ownership recognizable while exposing none of the removed page data.
    let has_other = fs::read_dir(&root)?
        .any(|entry| entry.map_or(true, |entry| entry.file_name() != "current.json"));
    if has_other && old.is_some() {
        return publish_selected(
            chosen,
            SelectedPages {
                pages: Vec::new(),
                held_back: 0,
            },
            || Ok(()),
        );
    }
    if !has_other {
        if old.is_some() {
            fs::remove_file(root.join("current.json"))?;
        }
        fs::remove_dir(root)?;
    }
    Ok(())
}

/// Publish already-authorized page read responses. An error in one entry or an
/// entry larger than a part is counted, without stopping the other entries.
/// Caller must establish main-device ownership, pass eligibility and ordering.
#[cfg(test)]
fn publish(chosen: &Path, entries: Vec<Result<serde_json::Value, String>>) -> io::Result<()> {
    publish_with_checkpoint(chosen, entries, || Ok(()))
}

#[cfg(test)]
fn publish_with_checkpoint(
    chosen: &Path,
    entries: Vec<Result<serde_json::Value, String>>,
    before_pointer: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    publish_selected(
        chosen,
        SelectedPages {
            pages: entries,
            held_back: 0,
        },
        before_pointer,
    )
}

fn publish_selected(
    chosen: &Path,
    selected: SelectedPages,
    before_pointer: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let root = chosen.join("wenlan-online");
    let old = pointer(&root)?;
    if plain_dir(&root) {
        remove_pointer_temp(&root)?;
    }
    let not_in_copy = selected.held_back;
    let mut parts = Vec::<Vec<u8>>::new();
    let mut part = vec![b'['];
    let mut pages = 0;
    let mut left_out = 0;
    for entry in selected.pages {
        let bytes = match entry.and_then(|v| serde_json::to_vec(&v).map_err(|e| e.to_string())) {
            Ok(bytes) if bytes.len() + 2 <= PART_LIMIT => bytes,
            _ => {
                left_out += 1;
                continue;
            }
        };
        let extra = bytes.len() + usize::from(part.len() > 1) + 1;
        if part.len() + extra > PART_LIMIT {
            part.push(b']');
            parts.push(part);
            part = vec![b'['];
        }
        if part.len() > 1 {
            part.push(b',');
        }
        part.extend(bytes);
        pages += 1;
    }
    if part.len() > 1 {
        part.push(b']');
        parts.push(part);
    }
    if old
        .as_ref()
        .is_some_and(|p| current_matches(&root, p, &parts, pages, left_out, not_in_copy))
    {
        clean_generations(&root, old.as_ref().map(|p| p.generation.as_str()))?;
        return Ok(());
    }
    fs::create_dir_all(&root)?;
    let generation = format!("gen-{}", uuid::Uuid::new_v4().simple());
    let dir = root.join(&generation);
    fs::create_dir(&dir)?;
    let mut listed = Vec::new();
    for (i, bytes) in parts.iter().enumerate() {
        let name = format!("part-{:05}.json", i + 1);
        fs::write(dir.join(&name), bytes)?;
        listed.push(Part {
            name,
            bytes: bytes.len(),
            sha256: digest(bytes),
        });
    }
    let m = Manifest {
        format: 1,
        made_at: chrono::Utc::now().to_rfc3339(),
        pages,
        left_out,
        not_in_copy,
        parts: listed,
    };
    let bytes = encode(&m)?;
    fs::write(dir.join("manifest.json"), &bytes)?;
    let p = Pointer {
        format: 1,
        generation: generation.clone(),
        manifest_sha256: digest(&bytes),
    };
    let temp_path = root.join("current.json.tmp");
    let mut temp = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp_path)?;
    temp.write_all(&encode(&p)?)?;
    temp.flush()?;
    drop(temp);
    before_pointer()?;
    fs::rename(temp_path, root.join("current.json"))?;
    clean_generations(&root, Some(&generation))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn setting_is_off_until_the_test_setter_changes_it() {
        // Catches enabling snapshots by default.
        let setting = SnapshotSetting::default();
        assert!(!setting.enabled());
        setting.set_for_test(true);
        assert!(setting.enabled());
        setting.set_for_test(false);
        assert!(!setting.enabled());
    }

    fn entries() -> Vec<Result<serde_json::Value, String>> {
        vec![Ok(json!({"id": "page", "content": "a page"}))]
    }

    fn current(root: &Path) -> Pointer {
        pointer(&root.join("wenlan-online")).unwrap().unwrap()
    }

    #[tokio::test]
    async fn selection_uses_the_live_page_list_and_read_routes() {
        // Catches listing archived pages or publishing a version other than
        // the one the pass reported, even when that id is still in the DB.
        use std::sync::Arc;
        use tokio::sync::RwLock;
        use wenlan_core::db::MemoryDB;
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(
            MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        async fn make(db: &MemoryDB, id: &str, title: &str) -> wenlan_core::pages::Page {
            let draft = db
                .create_page_draft_with_id(id, title, "Body", None, None)
                .await
                .unwrap();
            match db.publish_page_draft(id, draft.version).await.unwrap() {
                wenlan_core::pages::PageDraftPublishOutcome::Published(page) => page,
                _ => panic!("expected published page"),
            }
        }
        let live = make(&db, "page_00000000-0000-4000-8000-000000000001", "Live").await;
        let archived = make(&db, "page_00000000-0000-4000-8000-000000000002", "Archived").await;
        let changed = make(&db, "page_00000000-0000-4000-8000-000000000003", "Changed").await;
        let pending = make(&db, "page_00000000-0000-4000-8000-000000000004", "Pending").await;
        let source_revision = db.get_page_source_revision(&pending.id).await.unwrap();
        let card = wenlan_core::post_write::stage_page_revision_card(
            &db,
            &pending,
            "A change waiting for the person's yes",
            &[],
            source_revision,
            "agent_refresh",
            None,
        )
        .await
        .unwrap()
        .revision_card_id
        .unwrap();
        assert!(db
            .list_pending_revisions(10)
            .await
            .unwrap()
            .iter()
            .any(|revision| revision.revision_source_id == card));
        db.archive_page(&archived.id).await.unwrap();
        wenlan_core::post_write::update_page_preserving_sources(
            &db,
            &changed.id,
            wenlan_types::requests::UpdatePageRequest {
                content: "A page still being typed".into(),
                source_memory_ids: Vec::new(),
                expected_version: Some(changed.version),
                caller_id: None,
                operation_id: None,
            },
            "manual_edit",
            None,
        )
        .await
        .unwrap();
        // A pass receipt can omit a page with a real pending revision.
        let receipt = HashMap::from([
            (live.id.clone(), live.version),
            (archived.id.clone(), archived.version),
            (changed.id.clone(), changed.version),
        ]);
        let state = Arc::new(RwLock::new(crate::state::ServerState {
            db: Some(db),
            ..crate::state::ServerState::default().with_page_root(tmp.path().to_path_buf())
        }));
        let result = page_entries(state, &receipt).await.unwrap();
        assert_eq!(result.held_back, 2);
        assert_eq!(result.pages.len(), 1);
        assert_eq!(result.pages[0].as_ref().unwrap()["page"]["id"], live.id);
        publish_selected(tmp.path(), result, || Ok(())).unwrap();
        let root = tmp.path().join("wenlan-online");
        let (m, raw) = manifest(&root, &current(tmp.path()).generation).unwrap();
        assert_eq!((m.pages, m.not_in_copy, m.left_out), (1, 2, 0));
        let serialized: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(serialized["not_in_copy"], 2);
        assert!(serialized.get("held_back").is_none());
    }

    #[tokio::test]
    async fn library_pass_publishes_only_listed_pages_it_left_in_step() {
        // Catches selecting directly from the DB, publishing an archived or
        // separately shared page, or leaking an edit the pass held back.
        use std::sync::Arc;
        use tokio::sync::RwLock;
        use wenlan_core::shared_space::{self, Scope, SyncTarget};
        use wenlan_types::requests::{CreateConceptRequest, UpdatePageRequest};
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("library");
        let separate = tmp.path().join("separate");
        let pages = tmp.path().join("pages");
        for dir in [&library, &separate, &pages] {
            fs::create_dir(dir).unwrap();
        }
        let settings = tmp.path().join("shares.json");
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(
                &tmp.path().join("db"),
                Arc::new(wenlan_core::events::NoopEmitter),
            )
            .await
            .unwrap(),
        );
        db.create_space("Separate", None, false).await.unwrap();
        async fn make(db: &wenlan_core::db::MemoryDB, title: &str, space: Option<&str>) -> String {
            wenlan_core::post_write::create_page(
                db,
                CreateConceptRequest {
                    title: title.into(),
                    content: "Body".into(),
                    summary: None,
                    entity_id: None,
                    space: space.map(str::to_string).into(),
                    source_memory_ids: Vec::new(),
                    creation_kind: Some("authored".into()),
                    workspace: None,
                },
                "test",
                None,
            )
            .await
            .unwrap()
            .id
        }
        let normal = make(&db, "Normal", None).await;
        let editing = make(&db, "Editing", None).await;
        let pending = make(&db, "Pending approval", None).await;
        let archived = make(&db, "Archived", None).await;
        let separately_shared = make(&db, "Separate page", Some("Separate")).await;
        db.archive_page(&archived).await.unwrap();
        let state = Arc::new(RwLock::new(crate::state::ServerState {
            db: Some(db.clone()),
            ..crate::state::ServerState::default().with_page_root(pages)
        }));
        state.read().await.set_online_snapshot_for_test(true);
        register(&state);
        async fn sync(
            db: &wenlan_core::db::MemoryDB,
            scope: &Scope,
            folder: &Path,
            settings: &Path,
        ) {
            shared_space::sync_space(
                db,
                SyncTarget {
                    scope,
                    folder,
                    settings_path: settings,
                    member_name: "Person",
                    knowledge_path: None,
                    member_id: None,
                    host: None,
                    rules_edit_proposals: &[],
                },
            )
            .await
            .unwrap();
        }
        sync(&db, &Scope::Space("Separate".into()), &separate, &settings).await;
        sync(&db, &Scope::Library, &library, &settings).await;
        async fn wait_for(root: &Path, previous: Option<&str>) -> Pointer {
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                loop {
                    if let Ok(Some(p)) = pointer(&root.join("wenlan-online")) {
                        if previous != Some(p.generation.as_str()) {
                            return p;
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("snapshot was not written")
        }
        let old = wait_for(&library, None).await;
        for id in [&editing, &pending] {
            let page = db.get_page(id).await.unwrap().unwrap();
            wenlan_core::post_write::update_page_preserving_sources(
                &db,
                id,
                UpdatePageRequest {
                    content: "A new edit still being typed".into(),
                    source_memory_ids: Vec::new(),
                    expected_version: Some(page.version),
                    caller_id: None,
                    operation_id: None,
                },
                "manual_edit",
                None,
            )
            .await
            .unwrap();
        }
        let page = db.get_page(&pending).await.unwrap().unwrap();
        let revision = db.get_page_source_revision(&pending).await.unwrap();
        let card = wenlan_core::post_write::stage_page_revision_card(
            &db,
            &page,
            "A proposed edit waiting for the person's yes",
            &[],
            revision,
            "agent_refresh",
            None,
        )
        .await
        .unwrap()
        .revision_card_id
        .unwrap();
        assert!(db
            .list_pending_revisions(10)
            .await
            .unwrap()
            .iter()
            .any(|item| item.revision_source_id == card));
        let runs = shared_space::sync_shared_spaces(&db, &settings, None, None, &[], None).await;
        assert!(runs
            .iter()
            .all(|(_, run)| run.error.is_none() && run.paused.is_none()));
        let now = wait_for(&library, Some(&old.generation)).await;
        let root = library.join("wenlan-online");
        let (m, _) = manifest(&root, &now.generation).unwrap();
        assert_eq!((m.pages, m.not_in_copy, m.left_out), (1, 3, 0));
        let mut ids = Vec::new();
        for part in m.parts {
            let values: Vec<serde_json::Value> =
                parse(&fs::read(root.join(&now.generation).join(part.name)).unwrap()).unwrap();
            ids.extend(
                values
                    .into_iter()
                    .map(|value| value["page"]["id"].as_str().unwrap().to_string()),
            );
        }
        assert_eq!(ids, vec![normal.clone()]);
        let listed = crate::page_routes::handle_list_pages(
            axum::extract::State(state.clone()),
            web_caller_headers(),
            crate::space_header::SpaceHeader(None),
            crate::truth_guard::TruthView::automatic(),
            axum::extract::Query(HashMap::from([("knowledge_only".into(), "true".into())])),
        )
        .await
        .unwrap();
        let crate::member_view::PageResponse::Local(listed) = listed else {
            panic!("local list")
        };
        let listed: std::collections::HashSet<_> =
            listed.pages.into_iter().map(|e| e.page.id).collect();
        assert!(
            listed.contains(&normal)
                && listed.contains(&editing)
                && listed.contains(&pending)
                && listed.contains(&separately_shared)
        );
        assert!(!listed.contains(&archived));
        // Catches leaving online files behind when the setting is off and
        // deleting a file that no manifest listed.
        fs::write(root.join("stray"), b"keep").unwrap();
        state.read().await.set_online_snapshot_for_test(false);
        sync(&db, &Scope::Library, &library, &settings).await;
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while root.join(&now.generation).exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("disabled snapshot was not removed");
        assert_eq!(fs::read(root.join("stray")).unwrap(), b"keep");
        let disabled = wait_for(&library, Some(&now.generation)).await;
        let (empty, _) = manifest(&root, &disabled.generation).unwrap();
        assert_eq!(empty.pages, 0);
        state.read().await.set_online_snapshot_for_test(true);
        sync(&db, &Scope::Library, &library, &settings).await;
        let resumed = wait_for(&library, Some(&disabled.generation)).await;
        assert!(root.join(resumed.generation).join("manifest.json").exists());
        assert_eq!(fs::read(root.join("stray")).unwrap(), b"keep");
    }

    #[test]
    fn foreign_folder_is_untouched() {
        // Catches claiming an existing folder that does not belong to us.
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("wenlan-online");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("other"), b"keep").unwrap();
        assert!(publish(tmp.path(), entries()).is_err());
        assert!(remove(tmp.path()).is_err());
        assert_eq!(fs::read(root.join("other")).unwrap(), b"keep");
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }

    #[test]
    fn other_computer_and_unnamed_main_do_nothing() {
        // Catches another computer publishing or removing the main's files,
        // and treating an unnamed main as permission to write.
        let tmp = tempfile::tempdir().unwrap();
        let engine = tmp
            .path()
            .join(wenlan_core::shared_space::library::ENGINE_DIR);
        fs::create_dir(&engine).unwrap();
        let space = |main: &str| {
            json!({
                "format": 1, "space": "Library", "library": true,
                "members": [{"id": "person", "name": "Person"}],
                "devices": [], "main_device": main
            })
        };
        fs::write(
            engine.join("space.json"),
            serde_json::to_vec(&space("main")).unwrap(),
        )
        .unwrap();
        publish_if_main(tmp.path(), "other", entries()).unwrap();
        assert!(!tmp.path().join("wenlan-online").exists());
        publish_if_main(tmp.path(), "main", entries()).unwrap();
        let old = current(tmp.path());
        remove_if_main(tmp.path(), "other").unwrap();
        assert_eq!(current(tmp.path()).generation, old.generation);
        fs::write(
            engine.join("space.json"),
            serde_json::to_vec(&space("")).unwrap(),
        )
        .unwrap();
        remove_if_main(tmp.path(), "main").unwrap();
        publish_if_main(tmp.path(), "main", vec![Ok(json!({"id": "other"}))]).unwrap();
        assert_eq!(current(tmp.path()).generation, old.generation);
    }

    #[tokio::test]
    async fn pass_jobs_on_another_computer_neither_publish_nor_remove() {
        // Catches bypassing the main-computer check in the pass worker itself.
        let tmp = tempfile::tempdir().unwrap();
        let engine = tmp
            .path()
            .join(wenlan_core::shared_space::library::ENGINE_DIR);
        fs::create_dir(&engine).unwrap();
        fs::write(
            engine.join("space.json"),
            serde_json::to_vec(&json!({
                "format": 1, "space": "Library", "library": true,
                "members": [{"id": "person", "name": "Person"}],
                "devices": [], "main_device": "main"
            }))
            .unwrap(),
        )
        .unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(
                &tmp.path().join("db"),
                Arc::new(wenlan_core::events::NoopEmitter),
            )
            .await
            .unwrap(),
        );
        let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
            db: Some(db),
            ..crate::state::ServerState::default().with_page_root(tmp.path().to_path_buf())
        }));
        let revision = Arc::new(AtomicU64::new(1));
        let event = |synced| wenlan_core::shared_space::LibraryPassEvent {
            database: 0,
            folder: tmp.path().to_path_buf(),
            device_id: "other".into(),
            synced,
        };
        state.read().await.set_online_snapshot_for_test(true);
        let (send, receive) = tokio::sync::mpsc::unbounded_channel();
        assert!(send
            .send(Job {
                event: event(Some(HashMap::new())),
                revision: 1
            })
            .is_ok());
        drop(send);
        run_jobs(Arc::downgrade(&state), revision.clone(), receive).await;
        assert!(!tmp.path().join("wenlan-online").exists());
        publish_if_main(tmp.path(), "main", entries()).unwrap();
        let old = current(tmp.path());
        state.read().await.set_online_snapshot_for_test(false);
        let (send, receive) = tokio::sync::mpsc::unbounded_channel();
        assert!(send
            .send(Job {
                event: event(None),
                revision: 1
            })
            .is_ok());
        drop(send);
        run_jobs(Arc::downgrade(&state), revision, receive).await;
        assert_eq!(current(tmp.path()).generation, old.generation);
    }

    #[test]
    fn off_keeps_unlisted_files() {
        // Catches recursive deletion of a person's unrelated file.
        let tmp = tempfile::tempdir().unwrap();
        publish(tmp.path(), entries()).unwrap();
        let root = tmp.path().join("wenlan-online");
        let old = current(tmp.path());
        fs::write(root.join("stray"), b"keep").unwrap();
        remove(tmp.path()).unwrap();
        assert_eq!(fs::read(root.join("stray")).unwrap(), b"keep");
        assert!(!root.join(old.generation).exists());
        let disabled = current(tmp.path());
        let (empty, _) = manifest(&root, &disabled.generation).unwrap();
        assert_eq!((empty.pages, empty.parts.len()), (0, 0));
        let pointer_bytes = fs::read(root.join("current.json")).unwrap();
        fs::write(root.join("current.json.tmp"), b"abandoned").unwrap();
        remove(tmp.path()).unwrap();
        assert_eq!(fs::read(root.join("current.json")).unwrap(), pointer_bytes);
        assert!(!root.join("current.json.tmp").exists());
        assert_eq!(fs::read(root.join("stray")).unwrap(), b"keep");
        // Catches pages left behind by a write that was cut off before
        // the setting went off.
        let cut_off = root.join("gen-0123456789abcdef");
        fs::create_dir(&cut_off).unwrap();
        fs::write(cut_off.join("part-00001.json"), b"[]").unwrap();
        remove(tmp.path()).unwrap();
        assert!(!cut_off.exists());
        assert_eq!(fs::read(root.join("current.json")).unwrap(), pointer_bytes);
        publish(tmp.path(), entries()).unwrap();
        assert!(root.join(current(tmp.path()).generation).exists());
        assert_eq!(fs::read(root.join("stray")).unwrap(), b"keep");
        // Catches an empty snapshot kept for good once the other file is gone.
        fs::remove_file(root.join("stray")).unwrap();
        remove(tmp.path()).unwrap();
        remove(tmp.path()).unwrap();
        assert!(!root.exists());
    }

    #[test]
    fn unchanged_keeps_generation_and_missing_part_is_repaired() {
        // Catches needless rewrites and trusting a manifest when a part vanished.
        let tmp = tempfile::tempdir().unwrap();
        publish(tmp.path(), entries()).unwrap();
        let old = current(tmp.path());
        let root = tmp.path().join("wenlan-online");
        fs::write(root.join("current.json.tmp"), b"abandoned").unwrap();
        publish(tmp.path(), entries()).unwrap();
        assert_eq!(current(tmp.path()).generation, old.generation);
        assert!(!root.join("current.json.tmp").exists());
        fs::remove_file(root.join(&old.generation).join("part-00001.json")).unwrap();
        publish(tmp.path(), entries()).unwrap();
        let new = current(tmp.path());
        assert_ne!(new.generation, old.generation);
        assert!(root.join(new.generation).join("part-00001.json").is_file());
    }

    #[test]
    fn first_write_crash_is_recovered() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(publish_with_checkpoint(tmp.path(), entries(), || {
            Err(io::Error::other("crash before first pointer"))
        })
        .is_err());
        let root = tmp.path().join("wenlan-online");
        assert!(!root.join("current.json").exists());
        assert!(root.join("current.json.tmp").is_file());
        publish(tmp.path(), entries()).unwrap();
        assert!(!root.join("current.json.tmp").exists());
        assert_eq!(
            fs::read_dir(&root)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| generation_name(&entry.file_name().to_string_lossy()))
                .count(),
            1
        );
    }

    #[test]
    fn unfinished_generations_without_manifest_are_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("wenlan-online");
        fs::create_dir_all(root.join("gen-empty")).unwrap();
        fs::create_dir(root.join("gen-parts")).unwrap();
        fs::write(root.join("gen-parts/part-draft.json"), b"[]").unwrap();
        publish(tmp.path(), entries()).unwrap();
        assert!(!root.join("gen-empty").exists());
        assert!(!root.join("gen-parts").exists());
        fs::create_dir(root.join("gen-empty")).unwrap();
        fs::create_dir(root.join("gen-parts")).unwrap();
        fs::write(root.join("gen-parts/part-00001.json"), b"[]").unwrap();
        remove(tmp.path()).unwrap();
        assert!(!root.exists());
    }

    #[test]
    fn abandoned_generation_does_not_change_pointer_and_is_cleaned() {
        // Catches replacing the pointer before all generation files exist and
        // failing to clean a generation left by a crash before the pointer.
        let tmp = tempfile::tempdir().unwrap();
        publish(tmp.path(), entries()).unwrap();
        let root = tmp.path().join("wenlan-online");
        let old = current(tmp.path());
        let changed = || vec![Ok(json!({"id": "new", "content": "changed"}))];
        let interrupted = publish_with_checkpoint(tmp.path(), changed(), || {
            Err(io::Error::other("simulated crash before pointer"))
        });
        assert!(interrupted.is_err());
        let generations = || {
            fs::read_dir(&root)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| generation_name(&entry.file_name().to_string_lossy()))
                .count()
        };
        assert_eq!(generations(), 2);
        assert_eq!(current(tmp.path()).generation, old.generation);
        let (_, raw) = manifest(&root, &current(tmp.path()).generation).unwrap();
        assert_eq!(digest(&raw), old.manifest_sha256);
        let (old_manifest, _) = manifest(&root, &old.generation).unwrap();
        for part in old_manifest.parts {
            let bytes = fs::read(root.join(&old.generation).join(part.name)).unwrap();
            assert_eq!(digest(&bytes), part.sha256);
        }
        publish(tmp.path(), changed()).unwrap();
        assert_ne!(current(tmp.path()).generation, old.generation);
        assert_eq!(generations(), 1);
    }

    #[test]
    fn cleanup_reads_other_generation_names_too() {
        // Catches leaving a listed generation just because its random id is
        // spelled differently from the ids this writer currently makes.
        let tmp = tempfile::tempdir().unwrap();
        publish(tmp.path(), entries()).unwrap();
        let root = tmp.path().join("wenlan-online");
        let old = current(tmp.path());
        let orphan = root.join("gen-another-id");
        fs::create_dir(&orphan).unwrap();
        for name in ["manifest.json", "part-00001.json"] {
            fs::copy(root.join(&old.generation).join(name), orphan.join(name)).unwrap();
        }
        publish(tmp.path(), entries()).unwrap();
        assert!(!orphan.exists());
    }

    #[test]
    fn bad_page_is_counted_without_stopping_other_pages() {
        // Catches aborting a whole snapshot for a failed or oversized page.
        let tmp = tempfile::tempdir().unwrap();
        publish(
            tmp.path(),
            vec![
                Ok(json!({"id": "good"})),
                Err("unreadable".into()),
                Ok(json!({"content": "x".repeat(PART_LIMIT)})),
            ],
        )
        .unwrap();
        let root = tmp.path().join("wenlan-online");
        let (m, _) = manifest(&root, &current(tmp.path()).generation).unwrap();
        assert_eq!(m.pages, 1);
        assert_eq!(m.left_out, 2);
        assert_eq!(m.parts.len(), 1);
        let old = current(tmp.path());
        publish_selected(
            tmp.path(),
            SelectedPages {
                pages: vec![
                    Ok(json!({"id": "good"})),
                    Err("unreadable".into()),
                    Ok(json!({"content": "x".repeat(PART_LIMIT)})),
                ],
                held_back: 1,
            },
            || Ok(()),
        )
        .unwrap();
        let new = current(tmp.path());
        assert_ne!(old.generation, new.generation);
        let (m, _) = manifest(&root, &new.generation).unwrap();
        assert_eq!(m.not_in_copy, 1);
    }
}
