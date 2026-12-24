// SPDX-License-Identifier: Apache-2.0
//! Sorting each project's memories into topics (UX-MEM-12). It starts by
//! itself, or by hand; memories that come later are filed into the topics
//! already there.

use std::collections::{BTreeMap, BTreeSet};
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

/// How often the background pass runs.
const PASS_EVERY: Duration = Duration::from_secs(60 * 60);

/// Sorts running now, or stopped with a problem, when the background pass
/// last ran, and its failed first sorts: how many, and when the last was.
#[derive(Default)]
pub struct TopicSorts {
    sorts: Mutex<BTreeMap<MemoryProject, MemoryTopicSort>>,
    passed_at: tokio::sync::Mutex<Option<Instant>>,
    failed: Mutex<BTreeMap<MemoryProject, (u32, Instant)>>,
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

    /// Take the project for a sort. The sort already running, if there is one.
    fn claim(&self, project: &MemoryProject, sort: &MemoryTopicSort) -> Option<MemoryTopicSort> {
        let mut all = self.lock();
        if let Some(running) = all.get(project).filter(|sort| sort.problem.is_none()) {
            return Some(running.clone());
        }
        all.insert(project.clone(), sort.clone());
        None
    }

    /// How many first sorts of this project failed, or `None` while it waits:
    /// the next pass tries again, then every wait doubles, up to a day, so a
    /// project that keeps failing does not spend the person's AI every hour.
    fn failures(&self, project: &MemoryProject) -> Option<u32> {
        let failed = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        let Some((times, at)) = failed.get(project) else {
            return Some(0);
        };
        let passes = (1u32 << (times - 1).min(5)).min(24) - 1;
        (at.elapsed() >= PASS_EVERY * passes).then_some(*times)
    }

    fn first_sort_failed(&self, project: &MemoryProject) {
        let mut failed = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        let times = failed.get(project).map_or(0, |&(times, _)| times) + 1;
        failed.insert(project.clone(), (times, Instant::now()));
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
/// Sort a project's memories into topics now, in the background. Only the
/// person: it spends their AI use, also when background work is on demand.
/// The answer is the sort as it stands.
pub async fn handle_sort_topics(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<SortTopicsRequest>,
) -> Result<Json<MemoryTopicSort>, ServerError> {
    if !crate::memory_routes::caller_is_person(&headers) {
        return Err(ServerError::ValidationError(
            "Only the person sorts a project into topics, since it uses their AI; ask them to run `wenlan memories --project <name> --sort-topics`".into(),
        ));
    }
    let (db, sorts) = {
        let state = state.read().await;
        let db = state.db.clone().ok_or(ServerError::DbNotInitialized)?;
        (db, state.topic_sorts.clone())
    };
    let rows = db.ai_memory_ledger().await?;
    let (mut projects, unsure, held) = memories_by_project(&db, rows).await?;
    let memories = projects.remove(&req.project).unwrap_or_default();
    // Sorted without them, filed memories would lose their topics, also when
    // the guess is another name than the project they are filed in. One that
    // another folder puts in this project is sorted with it. One never filed
    // loses nothing: it waits, unless too few are left without it.
    let homes = db.memory_topic_homes().await?;
    let filed = homes.get(&req.project);
    let here: BTreeSet<_> = memories.iter().map(|found| &found.memory.id).collect();
    if unsure.iter().any(|(id, project)| {
        (*project == req.project && memories.len() < MIN_MEMORIES_TO_SORT)
            || (filed.is_some_and(|homes| homes.get(id).is_some_and(Option::is_some))
                && !here.contains(id))
    }) {
        // The web knows this refusal by its first words (`FOLDER_REFUSAL`).
        return Err(ServerError::Conflict(format!(
            "Wenlan got no answer from {}, so nothing was sorted. On a Mac, look for a window asking whether Wenlan may open that folder, and answer it",
            held.join(", ")
        )));
    }
    if memories.len() < MIN_MEMORIES_TO_SORT {
        return Err(ServerError::ValidationError(format!(
            "This project has {} memories; topics need at least {}",
            memories.len(),
            MIN_MEMORIES_TO_SORT
        )));
    }
    let model = crate::things_intake::asked_group_model(&state).await;
    let memories = readable(memories);
    // Memories on hold, or that look like a secret, are never sent to the AI.
    if memories.len() < MIN_MEMORIES_TO_SORT {
        return Err(ServerError::ValidationError(format!(
            "Only {} of this project's memories can be sorted, and topics need at least {}. Memories on hold are left out: decide them first",
            memories.len(),
            MIN_MEMORIES_TO_SORT
        )));
    }
    let mut sort = MemoryTopicSort {
        done: 0,
        total: memories.len(),
        problem: None,
    };
    let Some(model) = model else {
        sort.problem = Some(MemoryTopicProblem::NoModel);
        return Ok(Json(sort));
    };
    if let Some(running) = sorts.claim(&req.project, &sort) {
        return Ok(Json(running));
    }
    let project = req.project;
    tokio::spawn(async move {
        run(&db, model.as_ref(), &sorts, &project, &memories).await;
    });
    Ok(Json(sort))
}

/// Why no project is sorted by itself now, if none is.
pub(crate) async fn waits_for(state: &SharedState) -> Option<MemoryTopicProblem> {
    if !wenlan_core::config::load_config().background_ai_enabled() {
        return Some(MemoryTopicProblem::OnDemand);
    }
    let ready = crate::things_intake::group_model_ready(state).await;
    (!ready).then_some(MemoryTopicProblem::NoModel)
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

/// The hourly pass, first soon after the daemon starts: file memories that
/// came after their project was sorted, then sort the projects that never were, one after another.
/// One pass at a time. `allowed` is asked again before each step, since the
/// person can turn background work off meanwhile.
pub(crate) async fn sort_in_background(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    sorts: &TopicSorts,
    allowed: &(dyn Fn() -> bool + Sync),
) -> Result<(), ServerError> {
    let Ok(mut passed_at) = sorts.passed_at.try_lock() else {
        return Ok(());
    };
    if passed_at.is_some_and(|at| at.elapsed() < PASS_EVERY) || !allowed() {
        return Ok(());
    }
    *passed_at = Some(Instant::now());
    file_later_memories(db, model, sorts, allowed).await?;
    // One project after another until none is left unsorted. A failure ends
    // the pass, so a model that is down is not asked again for every project.
    while allowed() && sort_next_project(db, model, sorts).await? {}
    Ok(())
}

/// The first sort of one project: the one that failed least, then the
/// largest, so a project that keeps failing does not hold up the others.
/// `true` when one was sorted, so the pass can go on to the next.
async fn sort_next_project(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    sorts: &TopicSorts,
) -> Result<bool, ServerError> {
    let rows = db.ai_memory_ledger().await?;
    let (projects, ..) = memories_by_project(db, rows).await?;
    let sorted = db.memory_topic_homes().await?;
    let next = projects
        .into_iter()
        .filter(|(project, _)| !sorted.contains_key(project))
        // One the person is sorting right now is theirs; the others go on.
        .filter(|(project, _)| !sorts.running(project))
        .map(|(project, memories)| (project, readable(memories)))
        .filter(|(_, memories)| memories.len() >= MIN_MEMORIES_TO_SORT)
        .filter_map(|(project, memories)| Some((sorts.failures(&project)?, project, memories)))
        .min_by_key(|(failures, _, memories)| (*failures, std::cmp::Reverse(memories.len())));
    let Some((_, project, memories)) = next else {
        return Ok(false);
    };
    let sort = MemoryTopicSort {
        total: memories.len(),
        ..Default::default()
    };
    if sorts.claim(&project, &sort).is_some() {
        return Ok(false);
    }
    run(db, model, sorts, &project, &memories).await;
    let failed = sorts
        .of(&project)
        .is_some_and(|sort| sort.problem.is_some());
    if failed && !model.is_available() {
        // A background model reads as unavailable once background AI is
        // off: refused, so as if never asked.
        sorts.lock().remove(&project);
        return Ok(false);
    }
    if failed {
        sorts.first_sort_failed(&project);
    }
    Ok(!failed)
}

/// File memories that came after their project was sorted, one question a
/// project at a time. The topics themselves stay as they are.
async fn file_later_memories(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    sorts: &TopicSorts,
    allowed: &(dyn Fn() -> bool + Sync),
) -> Result<(), ServerError> {
    let sorted = db.memory_topic_homes().await?;
    let rows = db.ai_memory_ledger().await?;
    let (mut projects, ..) = memories_by_project(db, rows).await?;
    for (project, homes) in sorted {
        if !allowed() {
            return Ok(());
        }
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

type ByProject = BTreeMap<MemoryProject, Vec<Found>>;
type Guessed = BTreeSet<(String, MemoryProject)>;

/// The memories of each project, and those left out with the project guessed
/// for them, because their folder is held back, and those folders.
async fn memories_by_project(
    db: &MemoryDB,
    rows: Vec<LedgerRow>,
) -> Result<(ByProject, Guessed, Vec<String>), ServerError> {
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
    // Names read without a look at the work folders can differ from the real
    // ones: nothing is sorted or filed by them.
    if !of.looked {
        return Err(ServerError::Conflict(
            "Your work folders did not answer just now, so nothing was sorted; try again in a minute".into(),
        ));
    }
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
    let mut projects = ByProject::new();
    let mut unsure = BTreeSet::new();
    for item in list {
        if is_old_recap(&item.source_id) {
            continue;
        }
        for project in of.of(&item.source_id, item.space.as_deref()).into_keys() {
            // Its folder is held back, so this name is a guess: it is sorted
            // once the folder answers.
            if of.is_unsure(&item.source_id, &project) {
                unsure.insert((item.source_id.clone(), project));
                continue;
            }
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
    Ok((projects, unsure, of.held_folders().to_vec()))
}

#[cfg(test)]
#[path = "memory_topics_test.rs"]
mod tests;
