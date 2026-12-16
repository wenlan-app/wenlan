// SPDX-License-Identifier: Apache-2.0
//! Sorting one project's memories into topics (UX-MEM-12). The person starts
//! it; memories that come later are filed into the topics already there.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::{extract::State, http::HeaderMap, Json};
use wenlan_core::db::ai_memory_import::{Decided, LedgerRow};
use wenlan_core::db::MemoryDB;
use wenlan_core::llm_provider::LlmProvider;
use wenlan_core::memory_topics::{self as topics, Homes, TopicMemory};
use wenlan_core::read_scope::ReadScope;
use wenlan_types::ai_memory_import::{
    MemoryTopicProblem, MemoryTopicSort, SortTopicsRequest, MIN_MEMORIES_TO_SORT,
};
use wenlan_types::requests::{MemoryProject, MemoryTopic};

use crate::error::ServerError;
use crate::memory_detail_routes::{is_old_recap, memory_projects};
use crate::state::SharedState;

/// How often memories that came after a sort are filed.
const FILE_EVERY: Duration = Duration::from_secs(60 * 60);

/// Sorts running now, or stopped with a problem, and when later memories
/// were last filed.
#[derive(Default)]
pub struct TopicSorts {
    sorts: Mutex<BTreeMap<MemoryProject, MemoryTopicSort>>,
    filed_at: Mutex<Option<Instant>>,
}

impl TopicSorts {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<MemoryProject, MemoryTopicSort>> {
        self.sorts.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn of(&self, project: &MemoryProject) -> Option<MemoryTopicSort> {
        self.lock().get(project).cloned()
    }

    fn running(&self, project: &MemoryProject) -> bool {
        self.of(project).is_some_and(|sort| sort.problem.is_none())
    }

    fn set(&self, project: &MemoryProject, sort: MemoryTopicSort) {
        self.lock().insert(project.clone(), sort);
    }

    fn file_now(&self) -> bool {
        let mut last = self.filed_at.lock().unwrap_or_else(|e| e.into_inner());
        let due = last.is_none_or(|at| at.elapsed() >= FILE_EVERY);
        if due {
            *last = Some(Instant::now());
        }
        due
    }
}

/// Where a memory sits in a sorted project. One not read yet is not filed.
pub(crate) fn topic_of(homes: &Homes, id: &str) -> MemoryTopic {
    homes
        .get(id)
        .cloned()
        .flatten()
        .map_or(MemoryTopic::NotFiledYet, MemoryTopic::Named)
}

/// POST /api/memory/sort-topics
///
/// Sort a project's memories into topics, in the background. Only the
/// person: it spends their AI use. The answer is the sort as it stands.
pub async fn handle_sort_topics(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<SortTopicsRequest>,
) -> Result<Json<MemoryTopicSort>, ServerError> {
    if !crate::memory_routes::caller_is_person(&headers) {
        return Err(ServerError::ValidationError(
            "Only the person sorts a project into topics, since it uses their AI; ask them to open Wenlan with `wenlan open` and press Sort into topics under Settings, Memories, By project".into(),
        ));
    }
    let (db, sorts) = {
        let state = state.read().await;
        let db = state.db.clone().ok_or(ServerError::DbNotInitialized)?;
        (db, state.topic_sorts.clone())
    };
    let rows = db.ai_memory_ledger().await?;
    let mut projects = memories_by_project(&db, rows).await?;
    let memories = projects.remove(&req.project).unwrap_or_default();
    if memories.len() < MIN_MEMORIES_TO_SORT {
        return Err(ServerError::ValidationError(format!(
            "This project has {} memories; topics need at least {}",
            memories.len(),
            MIN_MEMORIES_TO_SORT
        )));
    }
    let model = crate::things_intake::group_model(&state).await;
    let memories = readable(memories);
    // Memories on hold, or that look like a secret, are never sent to the AI.
    if memories.len() < MIN_MEMORIES_TO_SORT {
        return Err(ServerError::ValidationError(format!(
            "Only {} of this project's memories can be sorted, and topics need at least {}. Memories on hold are left out: decide them first",
            memories.len(),
            MIN_MEMORIES_TO_SORT
        )));
    }
    let sort = MemoryTopicSort {
        done: 0,
        total: memories.len(),
        problem: model.is_none().then_some(MemoryTopicProblem::NoModel),
    };
    {
        let mut all = sorts.lock();
        if let Some(running) = all.get(&req.project).filter(|s| s.problem.is_none()) {
            return Ok(Json(running.clone()));
        }
        all.insert(req.project.clone(), sort.clone());
    }
    if let Some(model) = model {
        let project = req.project;
        tokio::spawn(async move {
            run(&db, model.as_ref(), &sorts, &project, &memories).await;
        });
    }
    Ok(Json(sort))
}

async fn run(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    sorts: &TopicSorts,
    project: &MemoryProject,
    memories: &[TopicMemory],
) {
    let at = |done| MemoryTopicSort {
        done,
        total: memories.len(),
        problem: None,
    };
    let sorted = topics::sort_project(model, memories, &|done| sorts.set(project, at(done))).await;
    let problem = match sorted {
        None => MemoryTopicProblem::NoAnswer,
        Some(homes) => match db.set_memory_topic_homes(project, &homes, true).await {
            Ok(()) => {
                sorts.lock().remove(project);
                return;
            }
            Err(error) => {
                tracing::warn!("[memory-topics] keeping the topics: {error}");
                MemoryTopicProblem::NotSaved
            }
        },
    };
    sorts.set(
        project,
        MemoryTopicSort {
            problem: Some(problem),
            ..at(0)
        },
    );
}

/// File memories that came after their project was sorted, one question a
/// project at a time. The topics themselves stay as they are.
pub(crate) async fn file_later_memories(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    sorts: &TopicSorts,
) -> Result<(), ServerError> {
    if !sorts.file_now() {
        return Ok(());
    }
    let sorted = db.memory_topic_homes().await?;
    if sorted.is_empty() {
        return Ok(());
    }
    let rows = db.ai_memory_ledger().await?;
    let mut projects = memories_by_project(db, rows).await?;
    for (project, homes) in sorted {
        let mut names: Vec<String> = homes.values().flatten().cloned().collect();
        names.sort();
        names.dedup();
        let mut later = readable(projects.remove(&project).unwrap_or_default());
        later.retain(|memory| !homes.contains_key(&memory.id));
        later.truncate(topics::BATCH);
        if names.is_empty() || later.is_empty() || sorts.running(&project) {
            continue;
        }
        let Some(filed) = topics::file_new(model, &names, &later).await else {
            return Ok(());
        };
        // A sort started meanwhile reads these memories too.
        if !sorts.running(&project) {
            db.set_memory_topic_homes(&project, &filed, false).await?;
        }
    }
    Ok(())
}

struct Found {
    memory: TopicMemory,
    on_hold: bool,
}

fn readable(memories: Vec<Found>) -> Vec<TopicMemory> {
    memories
        .into_iter()
        .filter(|found| topics::may_read(found.on_hold, &found.memory.text))
        .map(|found| found.memory)
        .collect()
}

async fn memories_by_project(
    db: &MemoryDB,
    rows: Vec<LedgerRow>,
) -> Result<BTreeMap<MemoryProject, Vec<Found>>, ServerError> {
    let mut files = BTreeMap::<String, String>::new();
    for row in &rows {
        if let Decided::Point { id, .. } | Decided::Same { id } = &row.decided {
            if let Some(name) = std::path::Path::new(&row.file).file_name() {
                files
                    .entry(id.clone())
                    .or_insert_with(|| name.to_string_lossy().into_owned());
            }
        }
    }
    let of = memory_projects(db, rows).await?;
    let list = db
        .list_filtered_held_scoped(
            Some("memory"),
            None,
            &ReadScope::Global,
            None,
            false,
            None,
            i64::MAX as usize,
        )
        .await?;
    let mut projects = BTreeMap::<MemoryProject, Vec<Found>>::new();
    for item in list {
        if is_old_recap(&item.source_id) {
            continue;
        }
        for project in of.of(&item.source_id, item.space.as_deref()).into_keys() {
            projects.entry(project).or_default().push(Found {
                memory: TopicMemory {
                    id: item.source_id.clone(),
                    text: item.content.clone(),
                    file: files.get(&item.source_id).cloned(),
                },
                on_hold: item.on_hold.is_some(),
            });
        }
    }
    Ok(projects)
}

#[cfg(test)]
#[path = "memory_topics_test.rs"]
mod tests;
