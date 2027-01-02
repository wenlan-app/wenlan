// SPDX-License-Identifier: Apache-2.0
use crate::error::ServerError;
use crate::route_registry::{get, post, TrackedRouter};
use crate::state::{ServerState, SharedState};
use axum::{
    extract::{Path, State},
    response::Json,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/capture-stats", get(handle_capture_stats))
        .route("/api/memory/{id}/detail", get(handle_get_memory_detail))
        .route("/api/memory/{id}/whole", get(handle_get_memory_whole))
        .route("/api/memory/{id}/notes", get(handle_get_memory_notes))
        .route("/api/memory/noted-by", get(handle_get_ai_memory_sources))
        .route(
            "/api/memory/sort-topics",
            post(crate::memory_topics::handle_sort_topics),
        )
        .route("/api/memory/by-ids", get(handle_get_memories_by_ids))
}

// =====================================================================
// Batch 5 — Capture stats and memory detail
// =====================================================================

/// GET /api/capture-stats
pub async fn handle_capture_stats(
    State(state): State<Arc<RwLock<ServerState>>>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let count = db.count().await.unwrap_or(0);
    Ok(Json(serde_json::json!({
        "total_chunks": count,
    })))
}

/// GET /api/memory/{id}/detail
pub async fn handle_get_memory_detail(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Path(id): Path<String>,
) -> Result<Json<wenlan_types::responses::MemoryDetailResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let memory = db
        .get_memory_detail_scoped(&id, &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .ok_or_else(|| ServerError::NotFound("memory not found".to_string()))?;
    let also_from = db
        .ai_memory_also_from(&id)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(wenlan_types::responses::MemoryDetailResponse {
        memory: Some(memory),
        also_from,
    }))
}

/// GET /api/memory/{id}/whole
pub async fn handle_get_memory_whole(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<wenlan_types::responses::MemoryWholeResponse>, ServerError> {
    use wenlan_core::db::ai_memory_import::Decided;
    use wenlan_types::responses::MemoryWholeResponse;

    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let memory = db
        .get_memory_detail_scoped(&id, &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .ok_or_else(|| ServerError::NotFound("memory not found".to_string()))?;
    // A memory on hold is kept from AI callers; they are told it is on
    // hold and why (UX-MEM-7), and neither its words nor its note are read.
    if let Some(reason) = &memory.on_hold {
        if !crate::memory_routes::caller_is_person(&headers) {
            return Ok(Json(MemoryWholeResponse {
                memory: None,
                on_hold: Some(reason.clone()),
                open_question: false,
                note: None,
                also_from: Vec::new(),
            }));
        }
    }
    let row = db
        .ai_memory_ledger()
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .into_iter()
        .find(|row| matches!(&row.decided, Decided::Point { id: point_id, .. } if point_id == &id));
    let note = match row {
        Some(row) => tool_note(row).await?,
        None => None,
    };
    let open_question = !db
        .open_questions_among(std::slice::from_ref(&id))
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .is_empty();
    // Only once the caller may read the memory, and never on hold: the
    // person reading their own held memory names no tool either.
    let also_from = if memory.on_hold.is_none() {
        db.ai_memory_also_from(&id)
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?
    } else {
        Vec::new()
    };
    Ok(Json(MemoryWholeResponse {
        memory: Some(memory),
        on_hold: None,
        open_question,
        note,
        also_from,
    }))
}

pub(crate) fn require_person(headers: &axum::http::HeaderMap) -> Result<(), ServerError> {
    if !crate::memory_routes::caller_is_person(headers) {
        return Err(ServerError::ValidationError("Only you can view your tools' notes. Open Wenlan with `wenlan open` in your own terminal.".into()));
    }
    Ok(())
}

async fn tool_note(
    row: wenlan_core::db::ai_memory_import::LedgerRow,
) -> Result<Option<wenlan_types::responses::ToolNote>, ServerError> {
    use wenlan_core::ai_memory_import::{key_tool, original_note, OriginalNote};
    use wenlan_types::responses::{ToolNote, ToolNoteState};
    let Some(tool) = key_tool(&row.key) else {
        return Ok(None);
    };
    let file = row.file;
    let path = std::path::PathBuf::from(&file);
    let result = tokio::task::spawn_blocking(move || {
        let roots = wenlan_types::session_context::TranscriptRoots::from_env(dirs::home_dir());
        original_note(&roots, &row.key, &path)
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))?;
    let state = match result {
        OriginalNote::Whole(text) => ToolNoteState::Whole { text },
        OriginalNote::Changed => ToolNoteState::Changed,
        OriginalNote::Gone => ToolNoteState::Gone,
        OriginalNote::Refused => ToolNoteState::Refused,
    };
    Ok(Some(ToolNote {
        tool: tool.as_str().into(),
        tool_name: tool.display_name().into(),
        file,
        state,
    }))
}

pub async fn handle_get_memory_notes(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<wenlan_types::responses::MemoryNotesResponse>, ServerError> {
    use wenlan_core::db::ai_memory_import::Decided;
    use wenlan_types::responses::{MemoryNote, MemoryNotesResponse};
    require_person(&headers)?;
    let db = {
        state
            .read()
            .await
            .db
            .clone()
            .ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    db.get_memory_detail_scoped(&id, &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .ok_or_else(|| ServerError::NotFound("memory not found".into()))?;
    let rows = db
        .ai_memory_ledger()
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    let mut notes = Vec::new();
    for row in &rows {
        let copied = match &row.decided {
            Decided::Point { id: target, .. } if target == &id => true,
            Decided::Same { id: target } if target == &id => false,
            _ => continue,
        };
        if row.gone && rows.iter().any(|live| {
            !live.gone
                && live.file == row.file
                && wenlan_core::ai_memory_import::key_tool(&live.key)
                    == wenlan_core::ai_memory_import::key_tool(&row.key)
                && matches!(&live.decided, Decided::Point { id: target, .. } | Decided::Same { id: target } if target == &id)
        }) {
            continue;
        }
        if let Some(note) = tool_note(row.clone()).await? {
            notes.push(MemoryNote { note, copied });
        }
    }
    notes.sort_by(|a, b| {
        b.copied
            .cmp(&a.copied)
            .then(a.note.tool.cmp(&b.note.tool))
            .then(a.note.file.cmp(&b.note.file))
    });
    Ok(Json(MemoryNotesResponse { notes }))
}

/// The projects of every memory (UX-MEM-11).
pub(crate) async fn memory_projects(
    db: &wenlan_core::db::MemoryDB,
    rows: Vec<wenlan_core::db::ai_memory_import::LedgerRow>,
) -> Result<wenlan_core::memory_projects::MemoryProjects, ServerError> {
    let spaces: std::collections::BTreeSet<String> = db
        .list_spaces_without_private_counts()
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .into_iter()
        .map(|space| space.name)
        .collect();
    let spaces_kept = spaces.clone();
    let (rows, spaces) = (Arc::new(rows), Arc::new(spaces));
    let read = move |looked: bool| {
        let (rows, spaces) = (rows.clone(), spaces.clone());
        move || {
            let home = dirs::home_dir();
            let codex =
                wenlan_types::session_context::TranscriptRoots::from_env(home.clone()).codex_dir;
            let read = match looked {
                true => wenlan_core::memory_projects::memory_projects,
                false => wenlan_core::memory_projects::memory_projects_unlooked,
            };
            read(
                &rows,
                &wenlan_core::db::derived_space::SpaceFacts::here(),
                &spaces,
                home.as_deref(),
                codex.as_deref(),
            )
        }
    };
    // Names that differ only in capitals fold into the spelling a project
    // was sorted under, so its topics stay with it.
    let sorted: std::collections::BTreeSet<String> = db
        .memory_topic_homes()
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .into_keys()
        .filter_map(|project| match project {
            wenlan_types::requests::MemoryProject::Named(name) => Some(name),
            _ => None,
        })
        .collect();
    static WAITING: AtomicUsize = AtomicUsize::new(0);
    let mut found = answered_in_time(&WAITING, FOLDER_LOOKS_LIMIT, read(true), read(false))
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    found.keep_sorted_spellings(&spaces_kept, &sorted);
    Ok(found)
}

/// The folder looks of one read get this long. A cold read of a library of
/// 4,700 memories took 1.4 s.
const FOLDER_LOOKS_LIMIT: Duration = Duration::from_secs(5);

/// `full`, unless it gives no answer in time: then `plain`, which must not
/// wait on what held `full` up. While a `full` that ran out of time still
/// waits, later calls go straight to `plain` and start none of their own;
/// once every one of them is back, calls run `full` again. Both read folders
/// and files, so neither runs on the async thread. A caller that goes away
/// leaves the count right: the wait is its own task.
async fn answered_in_time<T: Send + 'static>(
    waiting: &'static AtomicUsize,
    limit: Duration,
    full: impl FnOnce() -> T + Send + 'static,
    plain: impl FnOnce() -> T + Send + 'static,
) -> Result<T, tokio::task::JoinError> {
    if waiting.load(Ordering::SeqCst) == 0 {
        let (answer, answered) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let mut full = tokio::task::spawn_blocking(full);
            match tokio::time::timeout(limit, &mut full).await {
                Ok(read) => {
                    let _ = answer.send(read.ok());
                }
                Err(_) => {
                    waiting.fetch_add(1, Ordering::SeqCst);
                    drop(answer);
                    tracing::warn!(
                        "[memories] work folders gave no answer in {limit:?}; answering from what is remembered"
                    );
                    let _ = full.await;
                    waiting.fetch_sub(1, Ordering::SeqCst);
                    tracing::warn!("[memories] the work folders answered again");
                }
            }
        });
        if let Ok(Some(read)) = answered.await {
            return Ok(read);
        }
    }
    tokio::task::spawn_blocking(plain).await
}

/// A retired recap row, by the id the app's memory list hides it by.
pub(crate) fn is_old_recap(source_id: &str) -> bool {
    source_id.starts_with("recap_")
}

/// Count one memory in a project or topic; they come newest first.
fn add_to_group(
    group: &mut wenlan_types::ai_memory_import::AiMemoryGroup,
    item: &wenlan_types::memory::IndexedFileInfo,
    sources: &std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
) {
    group.count += 1;
    group.held += usize::from(item.on_hold.is_some());
    // Two for each filter: what it can tell apart is the hold and which
    // tools noted it.
    let kind = |id: &str, held: bool| {
        let tools = sources.get(id).filter(|tools| !tools.is_empty());
        (
            held,
            tools.map(|tools| (tools.len() > 1, tools.first().filter(|_| tools.len() == 1))),
        )
    };
    let this = kind(&item.source_id, item.on_hold.is_some());
    let alike = group
        .newest
        .iter()
        .filter(|newest| kind(&newest.source_id, newest.held) == this);
    if alike.count() < 2 {
        let line = item.content.lines().find(|line| !line.trim().is_empty());
        group
            .newest
            .push(wenlan_types::ai_memory_import::AiMemoryNewest {
                source_id: item.source_id.clone(),
                line: line.unwrap_or(&item.title).chars().take(300).collect(),
                held: item.on_hold.is_some(),
            });
    }
    let noted_by = sources.get(&item.source_id);
    match noted_by.map_or(0, |all| all.len()) {
        0 => {}
        1 => {
            for tool in noted_by.into_iter().flatten() {
                *group.only.entry(tool.clone()).or_default() += 1;
            }
        }
        _ => group.both += 1,
    }
}

pub async fn handle_get_ai_memory_sources(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    headers: axum::http::HeaderMap,
) -> Result<Json<wenlan_types::ai_memory_import::AiMemorySources>, ServerError> {
    use std::collections::BTreeMap;
    use wenlan_core::db::ai_memory_import::{ai_memory_left_out, ai_memory_sources};
    use wenlan_types::ai_memory_import::{
        AiMemoryGroup, AiMemoryProject, AiMemorySourceTool, AiMemorySources, AiMemoryTopic,
        MemoryTopicProblem, MemoryTopicSort, MIN_MEMORIES_TO_SORT,
    };
    use wenlan_types::requests::{MemoryProject, MemoryTopic};
    require_person(&headers)?;
    let topics_wait = crate::memory_topics::waits_for(&state).await;
    let (db, sorts) = {
        let state = state.read().await;
        let db = state.db.clone().ok_or(ServerError::DbNotInitialized)?;
        (db, state.topic_sorts.clone())
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let rows = db
        .ai_memory_ledger()
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    let sources = ai_memory_sources(&rows);
    let mut list = db
        .list_filtered_held_scoped(
            Some("memory"),
            None,
            &scope,
            None,
            false,
            None,
            i64::MAX as usize,
        )
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    // The list never shows old recaps, so no count includes them.
    list.retain(|item| !is_old_recap(&item.source_id));
    // A hold can sit on a memory no tool's note points at, so it is counted
    // over every memory, as the On hold filter lists them.
    let held = list.iter().filter(|item| item.on_hold.is_some()).count();
    let total = list.len();
    let of = memory_projects(&db, rows.clone()).await?;
    let homes = db
        .memory_topic_homes()
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    let mut groups = BTreeMap::<MemoryProject, AiMemoryProject>::new();
    let mut topics = BTreeMap::<MemoryProject, BTreeMap<MemoryTopic, AiMemoryGroup>>::new();
    // What may be sent to the AI in a project not sorted yet, counted only
    // until it is enough.
    let mut readable = BTreeMap::<MemoryProject, usize>::new();
    // Newest first, as the list comes.
    for item in &list {
        for (project, tools) in of.of(&item.source_id, item.space.as_deref()) {
            if let Some(homes) = homes.get(&project) {
                let topic = crate::memory_topics::topic_of(homes, &item.source_id);
                let topics = topics.entry(project.clone()).or_default();
                add_to_group(topics.entry(topic).or_default(), item, &sources);
            } else {
                let readable = readable.entry(project.clone()).or_default();
                if *readable < MIN_MEMORIES_TO_SORT
                    && wenlan_core::memory_topics::may_read(item.on_hold.is_some(), &item.content)
                {
                    *readable += 1;
                }
            }
            let entry = groups
                .entry(project.clone())
                .or_insert_with(|| AiMemoryProject {
                    sort: sorts.of(&project),
                    project,
                    group: AiMemoryGroup::default(),
                    tools: Default::default(),
                    topics: Vec::new(),
                });
            add_to_group(&mut entry.group, item, &sources);
            entry.tools.extend(tools);
        }
    }
    let mut projects: Vec<_> = groups.into_values().collect();
    for project in &mut projects {
        if project.group.count >= MIN_MEMORIES_TO_SORT {
            if let Some(&total) = readable
                .get(&project.project)
                .filter(|total| **total < MIN_MEMORIES_TO_SORT)
            {
                project.sort = Some(MemoryTopicSort {
                    done: 0,
                    total,
                    problem: Some(MemoryTopicProblem::TooFew),
                });
            }
        }
        project.topics = topics
            .remove(&project.project)
            .unwrap_or_default()
            .into_iter()
            .map(|(topic, group)| AiMemoryTopic { topic, group })
            .collect();
        project.topics.sort_by_key(|topic| {
            (
                topic.topic == MemoryTopic::NotFiledYet,
                std::cmp::Reverse(topic.group.count),
            )
        });
    }
    projects.sort_by_key(|project| std::cmp::Reverse(project.group.count));
    let memories: BTreeMap<String, Vec<String>> = list
        .into_iter()
        .filter_map(|item| {
            sources
                .get(&item.source_id)
                .map(|tools| (item.source_id, tools.iter().cloned().collect()))
        })
        .collect();
    let both = memories.values().filter(|v| v.len() >= 2).count();
    let mut tools = BTreeMap::<String, (String, std::path::PathBuf)>::new();
    let scoped = !matches!(scope, wenlan_core::read_scope::ReadScope::Global);
    let left_out = if scoped {
        Vec::new()
    } else {
        ai_memory_left_out(&rows)
    };
    for row in rows.into_iter().filter(|row| {
        !scoped
            || match &row.decided {
                wenlan_core::db::ai_memory_import::Decided::Point { id, .. }
                | wenlan_core::db::ai_memory_import::Decided::Same { id } => {
                    memories.contains_key(id)
                }
                _ => false,
            }
    }) {
        if let Some(tool) = wenlan_core::ai_memory_import::key_tool(&row.key) {
            let folder = std::path::Path::new(&row.file)
                .parent()
                .unwrap_or_else(|| std::path::Path::new(""));
            let entry = tools
                .entry(tool.as_str().into())
                .or_insert_with(|| (tool.display_name().into(), folder.to_path_buf()));
            while !folder.starts_with(&entry.1) {
                if !entry.1.pop() {
                    break;
                }
            }
        }
    }
    let tools = tools
        .into_iter()
        .map(|(tool, (tool_name, folder))| {
            let only = memories
                .values()
                .filter(|v| v.len() == 1 && v[0] == tool)
                .count();
            AiMemorySourceTool {
                tool,
                tool_name,
                folder: folder.to_string_lossy().into_owned(),
                only,
            }
        })
        .collect();
    Ok(Json(AiMemorySources {
        tools,
        memories,
        both,
        held,
        left_out,
        total,
        projects,
        topics_wait,
        codex_refused: topics_wait == Some(MemoryTopicProblem::NoModel)
            && crate::things_intake::codex_refused(),
        folders_unread: !of.looked,
        held_folders: of.held_folders().to_vec(),
    }))
}

/// GET /api/memory/by-ids?ids=mem_a,mem_b,...
///
/// Batch-fetch multiple memories by source_id in a single round trip.
/// The response preserves input order; missing ids are silently omitted.
/// Used by ConceptDetail to load all source memories at once.
pub async fn handle_get_memories_by_ids(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<Json<wenlan_types::responses::PinnedMemoriesResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let ids: Vec<String> = params
        .get("ids")
        .map(|s| {
            s.split(',')
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let memories = db
        .get_memories_by_source_ids_scoped(&ids, &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(wenlan_types::responses::PinnedMemoriesResponse {
        memories,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;

    /// Lets the waiting read go when the test ends, also when it fails.
    struct Release(&'static AtomicBool);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn ux_mem_11_a_read_that_waits_on_a_folder_is_answered_without_looks() {
        static WAITING: AtomicUsize = AtomicUsize::new(0);
        static HELD: AtomicBool = AtomicBool::new(true);
        static BEGUN: AtomicUsize = AtomicUsize::new(0);
        let _release = Release(&HELD);
        let full = || {
            BEGUN.fetch_add(1, Ordering::SeqCst);
            while HELD.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            "looked"
        };
        let read = || answered_in_time(&WAITING, Duration::from_millis(300), full, || "plain");
        // A caller that goes away while its read waits leaves the count right.
        let gone = tokio::spawn(read());
        tokio::time::sleep(Duration::from_millis(50)).await;
        gone.abort();
        let until = Instant::now() + Duration::from_secs(5);
        while WAITING.load(Ordering::SeqCst) == 0 && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(WAITING.load(Ordering::SeqCst), 1);
        // While that one still waits, reads are answered plainly and start none.
        assert_eq!(read().await.unwrap(), "plain");
        assert_eq!(read().await.unwrap(), "plain");
        assert_eq!(BEGUN.load(Ordering::SeqCst), 1);
        // Once the folder answers, reads look again.
        HELD.store(false, Ordering::SeqCst);
        let until = Instant::now() + Duration::from_secs(5);
        while WAITING.load(Ordering::SeqCst) > 0 && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(read().await.unwrap(), "looked");
        assert_eq!(BEGUN.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn ux_mem_11_reads_at_the_same_time_all_look() {
        static WAITING: AtomicUsize = AtomicUsize::new(0);
        let slow = || {
            std::thread::sleep(Duration::from_millis(100));
            "looked"
        };
        let read = || answered_in_time(&WAITING, Duration::from_secs(5), slow, || "plain");
        let (one, two) = tokio::join!(read(), read());
        assert_eq!((one.unwrap(), two.unwrap()), ("looked", "looked"));
    }
}
