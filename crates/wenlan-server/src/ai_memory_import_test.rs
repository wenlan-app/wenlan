// SPDX-License-Identifier: Apache-2.0

use super::*;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use wenlan_core::ai_memory_import::MemoryTool;
use wenlan_core::events::NoopEmitter;
use wenlan_core::llm_provider::{LlmBackend, LlmError, LlmRequest};

/// Answers each step from what its prompt shows, the way a careful model
/// would, and keeps every prompt.
struct Judge {
    prompts: Mutex<Vec<(String, String)>>,
    /// Fail the match step, as a model that is down would.
    match_down: bool,
    /// How many more match answers leave out one sentence of a conflict.
    unquoted: Mutex<usize>,
}

impl Judge {
    fn new(match_down: bool) -> Arc<Self> {
        Arc::new(Self {
            prompts: Mutex::new(Vec::new()),
            match_down,
            unquoted: Mutex::new(0),
        })
    }
}

fn lines_with_prefix<'a>(prompt: &'a str, prefix: &str) -> Vec<(String, &'a str)> {
    prompt
        .lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let (label, rest) = l.split_once(": ")?;
            let label = label.split_whitespace().next()?;
            (label.starts_with(prefix) && label[1..].chars().all(|c| c.is_ascii_digit()))
                .then(|| (label.to_string(), rest))
        })
        .collect()
}

/// The model's "conflict" on memory `m`, quoting its first line and the listed one.
fn conflict_answer(prompt: &str, m: &str, text: &str, with: &str) -> String {
    let listed = prompt
        .lines()
        .find_map(|l| l.trim_start().strip_prefix(with)?.split_once(") "))
        .map_or("", |(_, rest)| rest);
    serde_json::json!({
        "m": m, "verdict": "conflict", "with": with,
        "memory_says": text, "listed_says": listed,
    })
    .to_string()
}

#[async_trait]
impl LlmProvider for Judge {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        let label = request.label.clone().unwrap_or_default();
        let prompt = request.user_prompt.clone();
        self.prompts
            .lock()
            .unwrap()
            .push((label.clone(), prompt.clone()));
        match label.as_str() {
            "ai_memory_keep" => {
                let answers: Vec<String> = lines_with_prefix(&prompt, "M")
                    .into_iter()
                    .map(|(m, text)| {
                        let habit = text.contains("zsh");
                        let others = text.contains("Dana");
                        let personal = text.contains("dentist") || others;
                        format!(
                            r#"{{"m": "{m}", "useful": {}, "tool": {habit}, "expires": false, "others": {others}, "id": false, "alone": true, "personal": {personal}}}"#,
                            !habit
                        )
                    })
                    .collect();
                Ok(format!(r#"{{"answers": [{}]}}"#, answers.join(",")))
            }
            "ai_memory_match" if self.match_down => Err(LlmError::NotAvailable),
            "ai_memory_match" => {
                let mut answers = Vec::new();
                for (m, text) in lines_with_prefix(&prompt, "M") {
                    if text.contains("MCP server moved") {
                        answers.push(format!(r#"{{"m":"{m}","verdict":"new"}}"#));
                        continue;
                    }
                    if text.contains("measured +4 nDCG") || text.contains("full Tauri window") {
                        let target = if text.contains("measured +4 nDCG") {
                            "bge-reranker-v2-m3"
                        } else {
                            "tray-first"
                        };
                        if let Some(with) = prompt.lines().find_map(|line| {
                            let line = line.trim_start();
                            let (label, rest) = line.split_once(' ')?;
                            (label.starts_with(&format!("{m}K")) && rest.contains(target))
                                .then_some(label)
                        }) {
                            let verdict = if text.contains("measured +4 nDCG") {
                                "same"
                            } else {
                                "conflict"
                            };
                            answers.push(if verdict == "conflict" {
                                conflict_answer(&prompt, &m, text, with)
                            } else {
                                format!(r#"{{"m":"{m}","verdict":"same","with":"{with}"}}"#)
                            });
                            continue;
                        }
                    }
                    let same = text.contains("queue").then(|| {
                        prompt.lines().find_map(|l| {
                            let l = l.trim_start();
                            let (label, rest) = l.split_once(' ')?;
                            (label.starts_with(&format!("{m}K"))
                                && rest.contains("Releases go out only through the merge queue."))
                            .then(|| label.to_string())
                        })
                    });
                    if text.contains("manual release") {
                        let candidate = prompt.lines().find_map(|line| {
                            let label = line.split_whitespace().next()?;
                            label
                                .starts_with(&format!("{m}K"))
                                .then(|| label.to_string())
                        });
                        if let Some(with) = candidate {
                            let mut unquoted = self.unquoted.lock().unwrap();
                            let said = if *unquoted > 0 { "" } else { text };
                            *unquoted = unquoted.saturating_sub(1);
                            answers.push(conflict_answer(&prompt, &m, said, &with));
                            continue;
                        }
                    }
                    answers.push(match same.flatten() {
                        Some(with) => {
                            format!(r#"{{"m": "{m}", "verdict": "same", "with": "{with}"}}"#)
                        }
                        None if text.contains("Lore") || text.contains("dentist") => {
                            format!(r#"{{"m": "{m}", "verdict": "new"}}"#)
                        }
                        None => format!(r#"{{"m": "{m}", "verdict": "conflict"}}"#),
                    });
                }
                Ok(format!(r#"{{"answers": [{}]}}"#, answers.join(",")))
            }
            _ => Err(LlmError::NotAvailable),
        }
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "judge"
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
}

/// Writes points straight into the database, as the daemon's store would,
/// and keeps every request.
struct Keep<'a>(
    &'a MemoryDB,
    std::sync::atomic::AtomicUsize,
    Mutex<Vec<StoreMemoryRequest>>,
);

fn keep(db: &MemoryDB) -> Keep<'_> {
    Keep(db, Default::default(), Mutex::new(Vec::new()))
}

impl PointWriter for Keep<'_> {
    fn write(
        &self,
        request: StoreMemoryRequest,
        _is_open_question: bool,
    ) -> crate::things_intake::Written<'_> {
        Box::pin(async move {
            self.2.lock().unwrap().push(request.clone());
            let n = self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let id = format!("aimem_{n}");
            self.0
                .upsert_documents(vec![wenlan_core::sources::RawDocument {
                    source: "memory".into(),
                    source_id: id.clone(),
                    title: request.title.unwrap_or_default(),
                    content: request.content,
                    last_modified: chrono::Utc::now().timestamp(),
                    memory_type: request.memory_type,
                    space: request.space.named().map(str::to_string),
                    source_agent: request.source_agent,
                    supersedes: request.supersedes,
                    ..Default::default()
                }])
                .await
                .map_err(|e| e.to_string())?;
            Ok(id)
        })
    }
}

async fn follow(
    db: &MemoryDB,
    model: Option<&dyn LlmProvider>,
    writer: &dyn PointWriter,
    seen: Seen,
) -> Result<AiMemoryImport, String> {
    follow_with_facts(
        db,
        model,
        writer,
        seen,
        &wenlan_core::db::derived_space::SpaceFacts::nothing_shared(),
    )
    .await
}

/// A pass runs one at a time in a process; so do the tests that run it.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn memory_in(file: &str, text: &str) -> FoundMemory {
    FoundMemory {
        tool: MemoryTool::ClaudeCode,
        project_dir: None,
        cwd: None,
        cwd_unclear: false,
        path: format!("/nowhere/memory/{file}").into(),
        text: text.into(),
        whole: true,
        sensitive: false,
        modified: None,
    }
}

fn memory(text: &str) -> FoundMemory {
    memory_in("x.md", text)
}

fn seen(found: Vec<FoundMemory>) -> Seen {
    Seen {
        found,
        present: vec![MemoryTool::ClaudeCode, MemoryTool::Codex],
    }
}

fn found() -> Vec<FoundMemory> {
    vec![
        memory_in(
            "a.md",
            "CI publishes with token ghp_abcdefghijklmnopqrstuvwxyz0123456789 set.",
        ),
        memory_in(
            "b.md",
            "zsh quoting makes the check pass when it should fail.",
        ),
        memory_in(
            "c.md",
            "Lore must check the license before borrowing outside code.",
        ),
        memory_in(
            "d.md",
            "Releases only go out through the merge queue, never by hand.",
        ),
    ]
}

async fn db_with_a_point(dir: &std::path::Path) -> MemoryDB {
    let db = MemoryDB::new(dir, Arc::new(NoopEmitter)).await.unwrap();
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "mem_release".into(),
        title: "Releases".into(),
        content: "Releases go out only through the merge queue.".into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some("decision".into()),
        source_agent: Some("claude-code".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    db
}

async fn on(db: &MemoryDB) {
    start(db).await.unwrap();
}

/// The id of the point a memory became, if it became one.
async fn point_of(db: &MemoryDB, text: &str) -> Option<String> {
    let key = wenlan_core::ai_memory_import::memory_key(&memory(text));
    db.ai_memory_ledger()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.key == key)
        .find_map(|r| match r.decided {
            Decided::Point { id, .. } => Some(id),
            _ => None,
        })
}

/// A secret never reaches a model, tool habits are left out, new knowledge
/// is added as a point marked with its tool's memory, one Wenlan already
/// holds adds nothing, a second pass over the same files asks nothing again,
/// and turning it off forgets what it wrote and nothing else.
#[tokio::test]
async fn following_keeps_knowledge_only_asks_once_and_turns_off_in_one_step() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    let model = Judge::new(false);
    let keep = keep(&db);

    assert!(
        follow(&db, Some(model.as_ref()), &keep, seen(found()))
            .await
            .is_err(),
        "a pass reads nothing while following is not on"
    );
    on(&db).await;
    let pass = follow(&db, Some(model.as_ref()), &keep, seen(found()))
        .await
        .unwrap();
    let c = &pass.counts;
    assert_eq!(c.read, 4);
    assert_eq!(c.sensitive, 1, "{c:?}");
    assert_eq!(c.not_knowledge, 1, "{c:?}");
    assert_eq!(c.added, 1, "{c:?}");
    assert_eq!(c.added + c.already + c.conflicts, 2, "{c:?}");
    assert_eq!(pass.by_tool, vec![("claude-code".to_string(), 4)]);
    for (_, prompt) in model.prompts.lock().unwrap().iter() {
        assert!(!prompt.contains("ghp_"), "a secret reached a model");
    }
    let written = keep.2.lock().unwrap().clone();
    assert_eq!(written.len(), 1);
    assert_eq!(
        written[0].content,
        "Lore must check the license before borrowing outside code."
    );
    assert_eq!(
        written[0].source_agent.as_deref(),
        Some("claude-code-memory")
    );
    assert!(
        written[0].supersedes.is_none(),
        "a new memory replaces nothing"
    );

    let asked = model.prompts.lock().unwrap().len();
    let again = follow(&db, Some(model.as_ref()), &keep, seen(found()))
        .await
        .unwrap();
    assert_eq!(model.prompts.lock().unwrap().len(), asked, "decided once");
    assert_eq!(
        (
            again.counts.added,
            again.counts.removed,
            again.counts.updated
        ),
        (0, 0, 0)
    );

    let undone = db.undo_ai_memory_import().await.unwrap();
    assert!(undone.is_some());
    assert!(db.get_memory_detail("aimem_0").await.unwrap().is_none());
    assert!(db.get_memory_detail("mem_release").await.unwrap().is_some());
    assert!(db.ai_memory_import().await.unwrap().is_none());
    assert!(db.ai_memory_ledger().await.unwrap().is_empty());
}

/// A model that is down decides nothing and writes nothing; the next pass
/// asks again.
#[tokio::test]
async fn a_failed_model_call_keeps_nothing_on_a_guess_and_is_asked_again() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let down = Judge::new(true);
    let keep = keep(&db);
    let pass = follow(&db, Some(down.as_ref()), &keep, seen(found()))
        .await
        .unwrap();
    assert!(keep.2.lock().unwrap().is_empty());
    assert_eq!(pass.counts.undecided, 2, "{:?}", pass.counts);

    let up = Judge::new(false);
    let pass = follow(&db, Some(up.as_ref()), &keep, seen(found()))
        .await
        .unwrap();
    assert_eq!(pass.counts.added, 1, "{:?}", pass.counts);
}

/// A point's title is its first line in plain words: backticks, emphasis,
/// heading, quote and list markers go, the words stay; the content keeps
/// every marker.
#[test]
fn a_points_title_is_its_first_line_without_markdown_markers() {
    for (first, title) in [
        (
            "Run `cargo test` before **every** merge",
            "Run cargo test before every merge",
        ),
        (
            "__Releases__ go out through the *merge queue*",
            "Releases go out through the merge queue",
        ),
        ("# Release checklist", "Release checklist"),
        (
            "## `.cargo/config.toml` holds the linker",
            ".cargo/config.toml holds the linker",
        ),
        ("> Keep the queue green", "Keep the queue green"),
        ("- Ship small PRs", "Ship small PRs"),
        ("1. Read the spec first", "Read the spec first"),
        ("合併前先跑 `cargo test`", "合併前先跑 cargo test"),
        (
            "Plain words stay as they are",
            "Plain words stay as they are",
        ),
    ] {
        let text = format!("{first}\nMore about it.");
        let request = super::point_request(&memory(&text), WriteSpaceTarget::Uncategorized);
        assert_eq!(request.title.as_deref(), Some(title), "{first}");
        assert_eq!(request.content, text, "the content keeps its markers");
    }
}

/// With no model set up, nothing new is read: new memories wait.
#[tokio::test]
async fn without_a_model_new_memories_wait() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let keep = keep(&db);
    let mut items = found();
    items.push(FoundMemory {
        tool: MemoryTool::Codex,
        ..memory("Codex keeps one memory about the deploy checklist.")
    });
    let pass = follow(&db, None, &keep, seen(items)).await.unwrap();
    assert_eq!((pass.counts.sensitive, pass.counts.waiting), (1, 4));
    assert!(keep.2.lock().unwrap().is_empty());
    // Each tool says what of its own waits (UX-MEM-9): nothing it has is
    // read yet, so it must not look read.
    let summary = super::summary(&db.ai_memory_import().await.unwrap().unwrap());
    let waiting: Vec<(&str, usize)> = summary
        .waiting_by_tool
        .iter()
        .map(|w| (w.tool.as_str(), w.memories))
        .collect();
    assert_eq!(waiting, vec![("claude-code", 3), ("codex", 1)]);
    // A pass with a model reads them: nothing waits any more.
    let model = Judge::new(false);
    follow(&db, Some(model.as_ref()), &keep, seen(found()))
        .await
        .unwrap();
    let summary = super::summary(&db.ai_memory_import().await.unwrap().unwrap());
    assert!(summary.waiting_by_tool.is_empty(), "{summary:?}");
}

/// An edit in the tool never replaces Wenlan's point: the old point stays,
/// its copy is marked gone, and the new words are compared like any new
/// memory. Wenlan changes only on a source it can trace.
#[tokio::test]
async fn an_edited_memory_never_replaces_its_point() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    on(&db).await;
    let model = Judge::new(false);
    let keep = keep(&db);
    let old = "Lore must check the license before borrowing outside code.";
    follow(&db, Some(model.as_ref()), &keep, seen(vec![memory(old)]))
        .await
        .unwrap();
    let first = point_of(&db, old).await.unwrap();

    let new = "Lore must check the license and the notice file before borrowing outside code.";
    let pass = follow(&db, Some(model.as_ref()), &keep, seen(vec![memory(new)]))
        .await
        .unwrap();
    assert_eq!(pass.counts.updated, 0, "{:?}", pass.counts);
    let requests = keep.2.lock().unwrap().clone();
    assert!(
        requests.iter().all(|r| r.supersedes.is_none()),
        "a tool's edit is a new memory to compare, never a replacement"
    );
    assert!(
        db.get_memory_detail(&first).await.unwrap().is_some(),
        "the old point stays: Wenlan's memory is the record"
    );
    let ledger = db.ai_memory_ledger().await.unwrap();
    let old_key = wenlan_core::ai_memory_import::memory_key(&memory(old));
    assert!(
        ledger.iter().any(|r| r.key == old_key && r.gone),
        "the old copy is marked gone: {ledger:?}"
    );
    // The new text went through the same compare as any new memory.
    assert!(point_of(&db, new).await.is_some());
}

/// A memory gone from the tool keeps its point: Wenlan's memory is the
/// record and the tool's file a copy. A point the person edited stays theirs;
/// a point the person removed does not come back.
#[tokio::test]
async fn a_gone_memory_keeps_its_point() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    on(&db).await;
    let model = Judge::new(false);
    let keep = keep(&db);
    let a = memory_in(
        "a.md",
        "Lore must check the license before borrowing outside code.",
    );
    let b = memory_in(
        "b.md",
        "Lore keeps every borrowed file under its original license.",
    );
    let c = memory_in(
        "c.md",
        "Lore lists borrowed code in a notice file at the root.",
    );
    follow(
        &db,
        Some(model.as_ref()),
        &keep,
        seen(vec![a.clone(), b.clone(), c.clone()]),
    )
    .await
    .unwrap();
    let ids: Vec<String> = (0..keep.2.lock().unwrap().len())
        .map(|n| format!("aimem_{n}"))
        .collect();
    assert_eq!(ids.len(), 3);
    // The person edits b's point and removes c's.
    db.update_memory(
        &ids[1],
        "Lore keeps borrowed files under their own license, always.",
    )
    .await
    .unwrap();
    db.delete_by_source_id("memory", &ids[2]).await.unwrap();

    // The tool drops a and b; c is still there.
    let asked = model.prompts.lock().unwrap().len();
    let pass = follow(&db, Some(model.as_ref()), &keep, seen(vec![c.clone()]))
        .await
        .unwrap();
    assert_eq!(pass.counts.removed, 0, "{:?}", pass.counts);
    assert!(
        db.get_memory_detail(&ids[0]).await.unwrap().is_some(),
        "a copy dropping a line keeps the point"
    );
    assert!(
        db.get_memory_detail(&ids[1]).await.unwrap().is_some(),
        "an edited point is the person's"
    );
    assert!(db.get_memory_detail(&ids[2]).await.unwrap().is_none());
    assert_eq!(
        model.prompts.lock().unwrap().len(),
        asked,
        "a removed point is not brought back"
    );
}

/// A memory that leaves the tool's copy and comes back is the same memory:
/// nothing is asked again and no second point is written. Undo still finds
/// the point of a memory that was gone.
#[tokio::test]
async fn a_gone_memory_coming_back_is_known_and_undo_still_finds_it() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    on(&db).await;
    let model = Judge::new(false);
    let keep = keep(&db);
    let a = memory_in(
        "a.md",
        "Lore must check the license before borrowing outside code.",
    );
    let b = memory_in(
        "b.md",
        "Lore keeps every borrowed file under its original license.",
    );
    follow(
        &db,
        Some(model.as_ref()),
        &keep,
        seen(vec![a.clone(), b.clone()]),
    )
    .await
    .unwrap();
    assert_eq!(keep.2.lock().unwrap().len(), 2);

    // a leaves the copy: its point stays, its row says it is gone.
    follow(&db, Some(model.as_ref()), &keep, seen(vec![b.clone()]))
        .await
        .unwrap();
    assert!(db.get_memory_detail("aimem_0").await.unwrap().is_some());
    let ledger = db.ai_memory_ledger().await.unwrap();
    assert_eq!(ledger.iter().filter(|r| r.gone).count(), 1, "{ledger:?}");

    // a comes back: known, nothing asked, nothing written.
    let asked = model.prompts.lock().unwrap().len();
    let pass = follow(
        &db,
        Some(model.as_ref()),
        &keep,
        seen(vec![a.clone(), b.clone()]),
    )
    .await
    .unwrap();
    assert_eq!(
        model.prompts.lock().unwrap().len(),
        asked,
        "nothing asked again"
    );
    assert_eq!(pass.counts.added, 0, "{:?}", pass.counts);
    assert_eq!(keep.2.lock().unwrap().len(), 2, "no second point");
    assert!(db.ai_memory_ledger().await.unwrap().iter().all(|r| !r.gone));

    // a leaves again; Undo still takes its point back.
    follow(&db, Some(model.as_ref()), &keep, seen(vec![b.clone()]))
        .await
        .unwrap();
    db.undo_ai_memory_import().await.unwrap();
    assert!(
        db.get_memory_detail("aimem_0").await.unwrap().is_none(),
        "the point of a gone memory is still Undo's"
    );
}

/// A tool whose memory folder is missing is left as it was: its memories are
/// not read as deleted.
#[tokio::test]
async fn a_missing_memory_folder_removes_nothing() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    on(&db).await;
    let model = Judge::new(false);
    let keep = keep(&db);
    follow(
        &db,
        Some(model.as_ref()),
        &keep,
        seen(vec![memory(
            "Lore must check the license before borrowing outside code.",
        )]),
    )
    .await
    .unwrap();
    let pass = follow(
        &db,
        Some(model.as_ref()),
        &keep,
        Seen {
            found: Vec::new(),
            present: vec![MemoryTool::Codex],
        },
    )
    .await
    .unwrap();
    assert_eq!(pass.counts.removed, 0);
    assert!(db.get_memory_detail("aimem_0").await.unwrap().is_some());
}

/// A memory an existing page already says adds nothing and changes
/// nothing: the page keeps its sources as they were.
#[tokio::test]
async fn a_memory_a_page_already_says_adds_nothing() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "mem_first".into(),
        title: "Releases".into(),
        content: "We ship releases through the merge queue so checks always run.".into(),
        last_modified: chrono::Utc::now().timestamp(),
        source_agent: Some("claude-code".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    let page = wenlan_core::post_write::create_page(
        &db,
        wenlan_types::requests::CreateConceptRequest {
            title: "Releases".into(),
            content: "Releases go out only through the merge queue.".into(),
            summary: None,
            entity_id: None,
            space: WriteSpaceTarget::Uncategorized,
            source_memory_ids: vec!["mem_first".into()],
            creation_kind: None,
            workspace: None,
        },
        "wenlan",
        None,
    )
    .await
    .unwrap()
    .id;
    let before = db.get_page(&page).await.unwrap().unwrap().source_memory_ids;
    on(&db).await;
    let model = Judge::new(false);
    let keep = keep(&db);
    let pass = follow(
        &db,
        Some(model.as_ref()),
        &keep,
        seen(vec![memory(
            "Releases only go out through the merge queue, never by hand.",
        )]),
    )
    .await
    .unwrap();
    assert_eq!(pass.counts.already, 1, "{:?}", pass.counts);
    assert!(keep.2.lock().unwrap().is_empty());
    assert_eq!(
        db.get_page(&page).await.unwrap().unwrap().source_memory_ids,
        before
    );
}

/// The person's own life is kept and filed unsorted, never in the project's
/// Space; someone else's personal details are left out.
#[tokio::test]
async fn the_persons_own_life_is_kept_apart_and_other_peoples_is_left_out() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    on(&db).await;
    let model = Judge::new(false);
    let keep = keep(&db);
    let pass = follow(
        &db,
        Some(model.as_ref()),
        &keep,
        seen(vec![
            memory_in("a.md", "I see the dentist every March for a checkup."),
            memory_in("b.md", "Dana's divorce is why she moved teams last spring."),
        ]),
    )
    .await
    .unwrap();
    assert_eq!(
        (pass.counts.added, pass.counts.not_knowledge),
        (1, 1),
        "{:?}",
        pass.counts
    );
    let kept = db.get_memory_detail("aimem_0").await.unwrap().unwrap();
    assert_eq!(kept.content, "I see the dentist every March for a checkup.");
    assert_eq!(kept.space, None, "filed unsorted, not in a project's Space");
}

/// Reading is all the import does to the tools' own files.
#[test]
fn scanning_leaves_the_tools_files_as_they_were() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".claude/projects/p/memory/a.md");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "Releases only go out through the merge queue.\n").unwrap();
    let before = std::fs::metadata(&file).unwrap().modified().unwrap();
    let found = wenlan_core::ai_memory_import::scan(&TranscriptRoots {
        claude_dir: Some(dir.path().join(".claude")),
        codex_dir: None,
    });
    assert_eq!(found.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "Releases only go out through the merge queue.\n"
    );
    assert_eq!(
        std::fs::metadata(&file).unwrap().modified().unwrap(),
        before
    );
}

/// Stores each point the way a long one is stored, in parts: only the first
/// part's words are read back. Refuses one too short to be a memory, as the
/// store's quality checks do.
struct Parts<'a>(Keep<'a>);

struct DeduplicatingKeep<'a>(Keep<'a>);

impl PointWriter for DeduplicatingKeep<'_> {
    fn write(
        &self,
        request: StoreMemoryRequest,
        _is_open_question: bool,
    ) -> crate::things_intake::Written<'_> {
        Box::pin(async move {
            if !self.0 .2.lock().unwrap().is_empty() {
                return Err("Duplicate: a memory with this content already exists".into());
            }
            self.0.write(request, _is_open_question).await
        })
    }
}

#[tokio::test]
async fn same_pass_duplicate_from_another_tool_is_attributed_to_point() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    on(&db).await;
    let claude = memory("Lore must check the license before borrowing outside code.");
    let mut codex = claude.clone();
    codex.tool = MemoryTool::Codex;
    let key = gates::memory_key(&codex);
    let writer = DeduplicatingKeep(keep(&db));
    let result = follow(
        &db,
        Some(Judge::new(false).as_ref()),
        &writer,
        seen(vec![claude, codex]),
    )
    .await
    .unwrap();
    assert_eq!((result.counts.added, result.counts.already), (1, 1));
    assert!(db.ai_memory_ledger().await.unwrap().iter().any(
        |row| row.key == key && matches!(&row.decided, Decided::Same { id } if id == "aimem_0")
    ));
    assert_eq!(
        db.ai_memory_also_from("aimem_0").await.unwrap(),
        vec!["claude-code", "codex"]
    );
}

impl PointWriter for Parts<'_> {
    fn write(
        &self,
        mut request: StoreMemoryRequest,
        _is_open_question: bool,
    ) -> crate::things_intake::Written<'_> {
        Box::pin(async move {
            if request.content.contains("tiny") {
                return Err("Quality gate rejected: Only 4 meaningful words".into());
            }
            if request.content.contains("twin") {
                return Err("Duplicate: a memory with this content already exists".into());
            }
            request.content = request.content.chars().take(30).collect();
            self.0.write(request, _is_open_question).await
        })
    }
}

/// One memory the store refuses is left out and the pass goes on; a point
/// stored in parts is still Wenlan's own, so turning following off takes it
/// back.
#[tokio::test]
async fn a_refused_memory_does_not_stop_the_pass_and_a_long_point_is_taken_back() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    on(&db).await;
    let model = Judge::new(false);
    let parts = Parts(keep(&db));
    let pass = follow(
        &db,
        Some(model.as_ref()),
        &parts,
        seen(vec![
            memory_in("a.md", "Lore tiny note that the store refuses."),
            memory_in(
                "b.md",
                "Lore must check the license before borrowing outside code, every time.",
            ),
        ]),
    )
    .await
    .unwrap();
    assert_eq!(
        (pass.counts.added, pass.counts.not_knowledge),
        (1, 1),
        "{:?}",
        pass.counts
    );
    let id = point_of(
        &db,
        "Lore must check the license before borrowing outside code, every time.",
    )
    .await
    .unwrap();
    // Asked once: the refused one is not asked about again.
    let asked = model.prompts.lock().unwrap().len();
    follow(
        &db,
        Some(model.as_ref()),
        &parts,
        seen(vec![
            memory_in("a.md", "Lore tiny note that the store refuses."),
            memory_in(
                "b.md",
                "Lore must check the license before borrowing outside code, every time.",
            ),
        ]),
    )
    .await
    .unwrap();
    assert_eq!(model.prompts.lock().unwrap().len(), asked);

    db.undo_ai_memory_import().await.unwrap();
    assert!(
        db.get_memory_detail(&id).await.unwrap().is_none(),
        "a point in parts is taken back"
    );
}

/// A memory the store already holds is Wenlan's own already: it is counted
/// so, recorded, and the pass goes on to the rest.
#[tokio::test]
async fn a_duplicate_memory_is_already_held_and_does_not_stop_the_pass() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    on(&db).await;
    let model = Judge::new(false);
    let parts = Parts(keep(&db));
    let twin = "Lore twin note that the store already holds elsewhere.";
    let pass = follow(
        &db,
        Some(model.as_ref()),
        &parts,
        seen(vec![
            memory_in("a.md", twin),
            memory_in(
                "b.md",
                "Lore must check the license before borrowing outside code, every time.",
            ),
        ]),
    )
    .await
    .unwrap();
    assert_eq!(
        (
            pass.counts.added,
            pass.counts.already,
            pass.counts.not_knowledge
        ),
        (1, 1, 0),
        "{:?}",
        pass.counts
    );
    assert!(point_of(
        &db,
        "Lore must check the license before borrowing outside code, every time.",
    )
    .await
    .is_some());
    let key = wenlan_core::ai_memory_import::memory_key(&memory(twin));
    let rows = db.ai_memory_ledger().await.unwrap();
    assert!(
        rows.iter()
            .any(|r| r.key == key && r.decided == Decided::Already),
        "the duplicate's row is Already"
    );
}

#[tokio::test]
async fn old_nonempty_ledger_is_refused_without_changes() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    let old = AiMemoryImport {
        at: 42,
        ..Default::default()
    };
    db.record_ai_memory_import(&old).await.unwrap();
    db.set_ai_memory_decided("codex\t\told", "old.md", &Decided::Already)
        .await
        .unwrap();
    let before = db.ai_memory_ledger().await.unwrap();
    let error = start(&db).await.unwrap_err();
    assert!(error.contains("older Wenlan"));
    assert_eq!(db.ai_memory_import().await.unwrap(), Some(old.clone()));
    assert_eq!(db.ai_memory_ledger().await.unwrap(), before);
    let error = follow(&db, None, &keep(&db), seen(vec![]))
        .await
        .unwrap_err();
    assert!(error.contains("older Wenlan"));
    assert_eq!(db.ai_memory_import().await.unwrap(), Some(old));
    assert_eq!(db.ai_memory_ledger().await.unwrap(), before);
}

#[tokio::test]
async fn newer_ledger_is_refused_without_changes() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    let newer = AiMemoryImport {
        at: 42,
        version: 3,
        ..Default::default()
    };
    db.record_ai_memory_import(&newer).await.unwrap();
    assert!(start(&db).await.unwrap_err().contains("newer Wenlan"));
    let error = follow(&db, None, &keep(&db), seen(vec![]))
        .await
        .unwrap_err();
    assert!(error.contains("newer Wenlan"));
    assert_eq!(db.ai_memory_import().await.unwrap(), Some(newer));
    assert!(db.ai_memory_ledger().await.unwrap().is_empty());
}

#[tokio::test]
async fn undo_route_refuses_newer_ledger_without_changes() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(
        MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
            .await
            .unwrap(),
    );
    let record = AiMemoryImport {
        at: 42,
        version: 3,
        ..Default::default()
    };
    db.record_ai_memory_import(&record).await.unwrap();
    db.set_ai_memory_decided("codex\t\tnew", "new.md", &Decided::Already)
        .await
        .unwrap();
    let before = db.ai_memory_ledger().await.unwrap();
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }));
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        wenlan_types::requests::CALLER_HEADER,
        wenlan_types::requests::PERSON_CALLER_VALUE.parse().unwrap(),
    );
    let result = handle_undo(
        axum::extract::State(state),
        headers,
        None,
        axum::extract::Query(UndoQuery::default()),
    )
    .await;
    assert!(
        matches!(result, Err(crate::error::ServerError::ValidationError(message)) if message == NEWER_LEDGER)
    );
    assert_eq!(db.ai_memory_import().await.unwrap(), Some(record));
    assert_eq!(db.ai_memory_ledger().await.unwrap(), before);
}

#[tokio::test]
async fn uncut_sensitive_flag_is_recorded_as_sensitive() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    on(&db).await;
    let mut item = memory("A sufficiently long memory with a secret beyond the cut.");
    item.sensitive = true;
    let key = gates::memory_key(&item);
    follow(
        &db,
        Some(Judge::new(false).as_ref()),
        &keep(&db),
        seen(vec![item]),
    )
    .await
    .unwrap();
    assert!(db
        .ai_memory_ledger()
        .await
        .unwrap()
        .iter()
        .any(|row| row.key == key && matches!(&row.decided, Decided::Sensitive)));
}

#[tokio::test]
async fn also_from_includes_original_and_deduplicates_same_sources() {
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "shared".into(),
        content: "A sufficiently long stored memory about our project.".into(),
        source_agent: Some("person".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    for key in [
        "codex\tproject\tone",
        "codex\tproject\ttwo",
        "claude-code\tproject\tthree",
    ] {
        db.set_ai_memory_decided(
            key,
            "memory.md",
            &Decided::Same {
                id: "shared".into(),
            },
        )
        .await
        .unwrap();
    }
    assert_eq!(
        db.ai_memory_also_from("shared").await.unwrap(),
        vec!["claude-code", "codex", "person"]
    );
    // A point no other tool's note matched lists no sources at all.
    assert!(db.ai_memory_also_from("other").await.unwrap().is_empty());
    // A tool whose own note matches its own point is not a second source.
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "alone".into(),
        content: "Another sufficiently long stored memory about the project.".into(),
        source_agent: Some("codex-memory".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    db.set_ai_memory_decided(
        "codex\tproject\tfour",
        "memory.md",
        &Decided::Same { id: "alone".into() },
    )
    .await
    .unwrap();
    assert!(db.ai_memory_also_from("alone").await.unwrap().is_empty());
    // With no known author, the one tool whose note matched is still shown.
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "unsigned".into(),
        content: "A third sufficiently long stored memory about the project.".into(),
        ..Default::default()
    }])
    .await
    .unwrap();
    db.set_ai_memory_decided(
        "codex\tproject\tfive",
        "memory.md",
        &Decided::Same {
            id: "unsigned".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        db.ai_memory_also_from("unsigned").await.unwrap(),
        vec!["codex"]
    );
}

#[tokio::test]
async fn empty_old_ledger_upgrades_and_unknown_folder_is_uncategorized() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    db.record_ai_memory_import(&AiMemoryImport {
        at: 42,
        ..Default::default()
    })
    .await
    .unwrap();
    let writer = keep(&db);
    let mut item = memory("Lore has a durable lesson about checking licenses.");
    item.cwd = Some(dir.path().join("unknown"));
    let record = follow(
        &db,
        Some(Judge::new(false).as_ref()),
        &writer,
        seen(vec![item]),
    )
    .await
    .unwrap();
    assert_eq!(record.version, 2);
    assert!(matches!(
        writer.2.lock().unwrap()[0].space,
        WriteSpaceTarget::Uncategorized
    ));
}

#[tokio::test]
async fn mapped_folder_matches_only_in_its_space_and_detail_reports_sources() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(
        MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
            .await
            .unwrap(),
    );
    db.create_space("orchard", None, false).await.unwrap();
    let cwd = dir.path().join("project");
    std::fs::create_dir_all(cwd.join(".git")).unwrap();
    std::fs::write(cwd.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let mapping = dir.path().join("spaces.toml");
    std::fs::write(
        &mapping,
        format!(
            "[[mapping]]\nprefix = {:?}\nspace = \"orchard\"\n",
            cwd.to_string_lossy()
        ),
    )
    .unwrap();
    let facts = wenlan_core::db::derived_space::SpaceFacts::read(
        &dir.path().join("sharing.json"),
        &dir.path().join("bindings.json"),
        Some(&mapping),
        Some(dir.path()),
    );
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "existing".into(),
        title: "Releases".into(),
        content: "Releases go out only through the merge queue.".into(),
        source_agent: Some("person".into()),
        space: Some("orchard".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    on(&db).await;
    let mut item = memory("Releases only go out through the merge queue, never by hand.");
    item.tool = MemoryTool::Codex;
    item.cwd = Some(cwd.clone());
    let key = gates::memory_key(&item);
    let mut new_item = memory("Lore requires checking licenses before borrowing outside code.");
    new_item.cwd = Some(cwd);
    let writer = keep(&db);
    let model = Judge::new(false);
    let pass = follow_with_facts(
        &db,
        Some(model.as_ref()),
        &writer,
        seen(vec![item, new_item]),
        &facts,
    )
    .await
    .unwrap();
    assert_eq!(pass.counts.already, 1);
    assert_eq!(pass.counts.added, 1);
    assert_eq!(
        writer.2.lock().unwrap()[0].space,
        WriteSpaceTarget::Named("orchard".into())
    );
    assert!(db
        .ai_memory_ledger()
        .await
        .unwrap()
        .iter()
        .any(|row| row.key == key
            // Remembered for when the folder is gone (UX-MEM-11).
            && row.project.as_deref() == Some("project")
            && matches!(&row.decided, Decided::Same { id } if id == "existing")));

    let state = crate::state::ServerState {
        db: Some(db),
        ..Default::default()
    };
    let state = Arc::new(tokio::sync::RwLock::new(state));
    let axum::Json(response) = crate::memory_detail_routes::handle_get_memory_detail(
        axum::extract::State(state),
        crate::space_header::SpaceHeader(Some("orchard".into())),
        axum::extract::Path("existing".into()),
    )
    .await
    .unwrap();
    assert_eq!(response.also_from, vec!["codex", "person"]);
    let json = serde_json::to_value(response).unwrap();
    assert_eq!(json["also_from"], serde_json::json!(["codex", "person"]));
}

#[tokio::test]
async fn run_route_reports_old_ledger_before_starting_background_work() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(
        MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
            .await
            .unwrap(),
    );
    let old = AiMemoryImport {
        at: 42,
        ..Default::default()
    };
    db.record_ai_memory_import(&old).await.unwrap();
    db.set_ai_memory_decided("codex\t\told", "old.md", &Decided::Already)
        .await
        .unwrap();
    let before = db.ai_memory_ledger().await.unwrap();
    let state = crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    };
    let state = Arc::new(tokio::sync::RwLock::new(state));
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        wenlan_types::requests::CALLER_HEADER,
        wenlan_types::requests::PERSON_CALLER_VALUE.parse().unwrap(),
    );
    // The status says so too, since the hourly pass fails out of sight.
    let status = handle_status(axum::extract::State(state.clone()))
        .await
        .unwrap();
    assert!(status
        .problem
        .as_deref()
        .is_some_and(|p| p.contains("older Wenlan")));
    let result = handle_run(axum::extract::State(state), headers).await;
    assert!(
        matches!(result, Err(crate::error::ServerError::ValidationError(message)) if message.contains("older Wenlan"))
    );
    assert_eq!(db.ai_memory_import().await.unwrap(), Some(old));
    assert_eq!(db.ai_memory_ledger().await.unwrap(), before);
}

#[tokio::test]
async fn facts_split_from_one_list_with_a_long_intro_are_not_repeats_of_each_other() {
    let intro = "Before tagging any release of the desktop app and the background service, check each of these, in this order, because the signed build and the notes are both made from whatever is on main at that moment:";
    let raw = format!(
        "---\ndescription: Release checklist the team agreed on after the November rollback\n---\n{intro}\n- Run the whole release check on main first.\n- Write the notes from the merged changes only.\n- Wait for the signed build to finish before tagging.\n"
    );
    let facts = gates::topic_memories(&raw);
    assert_eq!(facts.len(), 3);
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    // Stored one by one, none reads to the store as one already held.
    for (n, fact) in facts.iter().enumerate() {
        assert!(!db.has_memory_content(fact).await.unwrap(), "fact {n}");
        db.upsert_documents(vec![wenlan_core::sources::RawDocument {
            source: "memory".into(),
            source_id: format!("aimem_{n}"),
            title: fact.lines().next().unwrap_or_default().into(),
            content: fact.clone(),
            last_modified: chrono::Utc::now().timestamp(),
            ..Default::default()
        }])
        .await
        .unwrap();
        assert!(
            db.has_memory_content(fact).await.unwrap(),
            "fact {n} stored"
        );
    }
    // Each title is the fact's own first line, never the shared intro.
    let titles: std::collections::HashSet<_> =
        facts.iter().map(|f| f.lines().next().unwrap()).collect();
    assert_eq!(titles.len(), 3);
}

#[tokio::test]
async fn a_note_from_a_folder_that_is_gone_goes_in_its_projects_space() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(
        MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
            .await
            .unwrap(),
    );
    db.create_space("orchard", None, false).await.unwrap();
    on(&db).await;
    let codex = |text: &str, folder: &str| {
        let mut memory = memory(text);
        memory.tool = MemoryTool::Codex;
        memory.cwd = Some(dir.path().join(folder));
        memory
    };
    // An earlier note, read while its folder was still there.
    let earlier = codex("The orchard gate opens at six.", "worktree-7");
    let key = gates::memory_key(&earlier);
    db.set_ai_memory_decided(&key, "MEMORY.md", &Decided::Already)
        .await
        .unwrap();
    db.set_ai_memory_projects(&[(key, "orchard".into())])
        .await
        .unwrap();
    let writer = keep(&db);
    let model = Judge::new(false);
    follow_with_facts(
        &db,
        Some(model.as_ref()),
        &writer,
        seen(vec![
            earlier,
            codex("Lore: the orchard build signs every release.", "worktree-7"),
            codex("Lore: the shed build signs nothing at all.", "other-9"),
        ]),
        &wenlan_core::db::derived_space::SpaceFacts::nothing_shared(),
    )
    .await
    .unwrap();
    let written = writer.2.lock().unwrap();
    let space_of = |words: &str| {
        let wrote = written.iter().find(|w| w.content.contains(words));
        wrote.expect("written").space.clone()
    };
    assert_eq!(
        space_of("orchard build"),
        WriteSpaceTarget::Named("orchard".into())
    );
    assert_eq!(space_of("shed build"), WriteSpaceTarget::Uncategorized);
}

#[tokio::test]
async fn a_project_whose_conversations_name_two_folders_is_never_guessed_into_a_space() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(
        MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
            .await
            .unwrap(),
    );
    db.create_space("orchard", None, false).await.unwrap();
    let cwd = dir.path().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    let mapping = dir.path().join("spaces.toml");
    std::fs::write(
        &mapping,
        format!(
            "[[mapping]]\nprefix = {:?}\nspace = \"orchard\"\n",
            cwd.to_string_lossy()
        ),
    )
    .unwrap();
    let facts = wenlan_core::db::derived_space::SpaceFacts::read(
        &dir.path().join("sharing.json"),
        &dir.path().join("bindings.json"),
        Some(&mapping),
        Some(dir.path()),
    );
    on(&db).await;
    let project: String = cwd
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let project = dir.path().join("claude-projects").join(project);
    // No conversation left: the one folder set up for it stands in.
    let mut known = memory("Lore: the orchard build runs its checks before every push.");
    known.project_dir = Some(project.clone());
    // Conversations name two folders: which one is unknown, so no Space.
    let mut unclear = memory("Lore: the scratch copy keeps its own key and never the real one.");
    unclear.project_dir = Some(project);
    unclear.cwd_unclear = true;
    let writer = keep(&db);
    let model = Judge::new(false);
    follow_with_facts(
        &db,
        Some(model.as_ref()),
        &writer,
        seen(vec![known, unclear]),
        &facts,
    )
    .await
    .unwrap();
    let written = writer.2.lock().unwrap();
    let space_of = |words: &str| {
        written
            .iter()
            .find(|r| r.content.contains(words))
            .map(|r| r.space.clone())
            .unwrap()
    };
    assert_eq!(
        space_of("orchard build"),
        WriteSpaceTarget::Named("orchard".into())
    );
    assert_eq!(space_of("scratch copy"), WriteSpaceTarget::Uncategorized);
}

#[tokio::test]
async fn served_before_note_is_echo_only_for_same_tool() {
    let _one = ONE_AT_A_TIME.lock().await;
    for (served_tool, at, echo) in [
        ("codex", 100, true), // served .100, saved .900 in the same second
        ("codex", 899, true),
        ("codex", 1100, false),
        ("claude-code", 100, false),
        ("unknown", 100, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let db = db_with_a_point(dir.path()).await;
        on(&db).await;
        db.record_served(&["mem_release".into()], served_tool, None, at)
            .await
            .unwrap();
        let mut item = memory("Releases only go out through the merge queue, never by hand.");
        item.tool = MemoryTool::Codex;
        item.modified = Some(900);
        let key = gates::memory_key(&item);
        follow(
            &db,
            Some(Judge::new(false).as_ref()),
            &keep(&db),
            seen(vec![item]),
        )
        .await
        .unwrap();
        let row = db
            .ai_memory_ledger()
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.key == key)
            .unwrap();
        assert_eq!(matches!(row.decided, Decided::Echo { .. }), echo);
        assert_eq!(
            db.ai_memory_also_from("mem_release")
                .await
                .unwrap()
                .iter()
                .any(|t| t == "codex"),
            !echo
        );
    }
}

#[tokio::test]
async fn held_point_is_hidden_but_detail_survives_and_undo_releases() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    db.hold_memory(
        "mem_release",
        "Codex remembers it differently: releases are manual",
        100,
    )
    .await
    .unwrap();
    db.set_ai_memory_decided(
        "codex\t\thold",
        "note.md",
        &Decided::Conflict {
            rule: 0,
            held: Some("mem_release".into()),
        },
    )
    .await
    .unwrap();
    let detail = db.get_memory_detail("mem_release").await.unwrap().unwrap();
    assert!(detail.on_hold.is_some());
    assert!(!db.memory_stands("mem_release").await.unwrap());
    let listed = db
        .list_filtered_confirmed_scoped(Some("memory"), None, &ReadScope::Global, None, 50)
        .await
        .unwrap();
    assert!(listed
        .iter()
        .any(|row| row.source_id == "mem_release" && row.on_hold.is_some()));
    assert!(db
        .list_memories_scoped(&ReadScope::Global, None, None, None, 50)
        .await
        .unwrap()
        .iter()
        .any(|row| row.source_id == "mem_release" && row.on_hold.is_some()));
    assert!(db
        .search_memory(
            "releases",
            50,
            None,
            &ReadScope::Global,
            None,
            None,
            None,
            None
        )
        .await
        .unwrap()
        .is_empty());
    db.undo_ai_memory_import().await.unwrap();
    assert!(db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_none());
}

#[tokio::test]
async fn conflict_holds_only_named_point_and_gone_does_not_release_it() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let item = memory("A manual release is the only way to ship updates.");
    let key = gates::memory_key(&item);
    let kept = Kept {
        fresh: Fresh {
            key: key.clone(),
            memory: item,
        },
        personal: true,
        space: None,
        in_scope: 1,
        candidates: vec![Candidate {
            kind: CandidateKind::Point,
            id: "mem_release".into(),
            title: "Releases".into(),
            text: "Releases go out only through the merge queue.".into(),
        }],
    };
    decide_and_write(
        &db,
        Judge::new(false).as_ref(),
        &keep(&db),
        vec![kept],
        &mut ImportCounts::default(),
        &mut HashMap::new(),
    )
    .await
    .unwrap();
    let row = db
        .ai_memory_ledger()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.key == key)
        .unwrap();
    assert!(matches!(
        &row.decided,
        Decided::Conflict { held: Some(_), .. }
    ));
    db.set_ai_memory_gone(&row, true).await.unwrap();
    assert!(db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_some());
}

#[tokio::test]
async fn recall_records_returned_points_for_session() {
    use tower::ServiceExt;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }));
    let app = crate::router::build_router(state);
    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/memory/search")
        .header("content-type", "application/json")
        .header("x-wenlan-session", "codex:abc")
        .body(axum::body::Body::from(
            r#"{"query":"releases merge queue"}"#,
        ))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(value["results"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["source_id"] == "mem_release"));
    assert!(db
        .served_before(
            "mem_release",
            "codex",
            chrono::Utc::now().timestamp_millis() + 1
        )
        .await
        .unwrap());
}

#[tokio::test]
async fn recall_probe_does_not_record_served_points() {
    use tower::ServiceExt;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }));
    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/memory/search")
        .header("content-type", "application/json")
        .header("x-wenlan-session", "codex:abc")
        .header("x-wenlan-recall-probe", "1")
        .body(axum::body::Body::from(
            r#"{"query":"releases merge queue"}"#,
        ))
        .unwrap();
    assert_eq!(
        crate::router::build_router(state)
            .oneshot(request)
            .await
            .unwrap()
            .status(),
        axum::http::StatusCode::OK
    );
    assert!(!db
        .served_before(
            "mem_release",
            "codex",
            chrono::Utc::now().timestamp_millis() + 1
        )
        .await
        .unwrap());
}

#[tokio::test]
async fn served_session_body_wins_over_header() {
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    let mut headers = axum::http::HeaderMap::new();
    headers.insert("x-wenlan-session", "codex:header".parse().unwrap());
    crate::memory_routes::record_served_points(
        &db,
        &headers,
        Some("claude-code:body"),
        &["mem_release".into()],
    )
    .await;
    let now = chrono::Utc::now().timestamp_millis() + 1;
    assert!(db
        .served_before("mem_release", "claude-code", now)
        .await
        .unwrap());
    assert!(!db.served_before("mem_release", "codex", now).await.unwrap());
}

#[tokio::test]
async fn confirm_and_supersede_clear_holds_and_a_restored_point_stays_held() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }));
    db.hold_memory("mem_release", "Codex remembers it differently: manual", 100)
        .await
        .unwrap();
    let refused = crate::memory_routes::confirm_memory(
        axum::extract::State(state.clone()),
        axum::http::HeaderMap::new(),
        axum::extract::Path("mem_release".into()),
        None,
    )
    .await;
    assert!(
        matches!(refused, Err(crate::error::ServerError::Structured { status, .. }) if status == axum::http::StatusCode::FORBIDDEN)
    );
    // Unconfirming is refused the same way.
    let refused = crate::memory_routes::confirm_memory(
        axum::extract::State(state.clone()),
        axum::http::HeaderMap::new(),
        axum::extract::Path("mem_release".into()),
        Some(axum::Json(wenlan_types::requests::ConfirmRequest {
            confirmed: false,
        })),
    )
    .await;
    assert!(
        matches!(refused, Err(crate::error::ServerError::Structured { status, .. }) if status == axum::http::StatusCode::FORBIDDEN)
    );
    assert!(db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_some());
    let mut person = axum::http::HeaderMap::new();
    person.insert(
        wenlan_types::requests::CALLER_HEADER,
        wenlan_types::requests::PERSON_CALLER_VALUE.parse().unwrap(),
    );
    let _ = crate::memory_routes::confirm_memory(
        axum::extract::State(state),
        person,
        axum::extract::Path("mem_release".into()),
        None,
    )
    .await
    .unwrap();
    assert!(db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_none());
    db.hold_memory("mem_release", "Codex remembers it differently: manual", 100)
        .await
        .unwrap();
    db.forget_memory("mem_release", "person", "test")
        .await
        .unwrap();
    db.restore_forgotten_memory("mem_release", "person")
        .await
        .unwrap();
    // Forgetting is not deciding: an Undo brings the point back still held.
    assert!(db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_some());
    db.hold_memory("mem_release", "Codex remembers it differently: manual", 100)
        .await
        .unwrap();
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "replacement".into(),
        title: "Release".into(),
        content: "Use the release queue for every shipment.".into(),
        supersedes: Some("mem_release".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    assert!(db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_none());
}

#[tokio::test]
async fn conflict_with_page_does_not_hold_point() {
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    let item = memory("A manual release is the only way to ship updates.");
    let kept = Kept {
        fresh: Fresh {
            key: gates::memory_key(&item),
            memory: item,
        },
        personal: true,
        space: None,
        in_scope: 1,
        candidates: vec![Candidate {
            kind: CandidateKind::Page,
            id: "page".into(),
            title: "Releases".into(),
            text: "Use a queue".into(),
        }],
    };
    decide_and_write(
        &db,
        Judge::new(false).as_ref(),
        &keep(&db),
        vec![kept],
        &mut ImportCounts::default(),
        &mut HashMap::new(),
    )
    .await
    .unwrap();
    assert!(db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_none());
    // A page or document is never held: the note comes in as its own memory.
    assert!(matches!(
        &db.ai_memory_ledger().await.unwrap()[0].decided,
        Decided::Point { .. }
    ));
}

#[tokio::test]
async fn ready_brief_records_returned_related_points_for_session() {
    use tower::ServiceExt;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    db.create_space("orchard", None, false).await.unwrap();
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "orchard_release".into(),
        title: "Releases".into(),
        content: "Releases go out only through the merge queue.".into(),
        space: Some("orchard".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    db.apply_brief_update(&wenlan_types::BriefUpdateRequest {
        space: "orchard".into(),
        caller_id: "test".into(),
        operation_id: "test".into(),
        summary: None,
        mutations: vec![wenlan_types::BriefMutation::Add {
            text: "Ship the next release".into(),
            details: None,
            state: wenlan_types::BriefItemState::Active,
            added_at: None,
            gate: None,
        }],
    })
    .await
    .unwrap();
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }));
    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/brief")
        .header("content-type", "application/json")
        .header("x-wenlan-session", "codex:abc")
        .body(axum::body::Body::from(
            r#"{"space":"orchard","topic":"releases merge queue"}"#,
        ))
        .unwrap();
    let response = crate::router::build_router(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(value["related_context"]["results"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["source_id"] == "orchard_release"));
    assert!(db
        .served_before(
            "orchard_release",
            "codex",
            chrono::Utc::now().timestamp_millis() + 1
        )
        .await
        .unwrap());
    db.hold_memory("orchard_release", "contradicted", 100)
        .await
        .unwrap();
    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/brief")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            r#"{"space":"orchard","topic":"releases merge queue"}"#,
        ))
        .unwrap();
    let response = crate::router::build_router(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(!value["related_context"]["results"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["source_id"] == "orchard_release"));
    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/search")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            r#"{"query":"releases merge queue","source_filter":"memory","space":"orchard"}"#,
        ))
        .unwrap();
    let response = crate::router::build_router(state)
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(!value["results"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["source_id"] == "orchard_release"));
}

#[tokio::test]
async fn conflict_with_document_finishes_and_records_no_hold() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "local_files".into(),
        source_id: "doc_release".into(),
        title: "Release".into(),
        content: "A manual release is the only way to ship updates.".into(),
        last_modified: chrono::Utc::now().timestamp(),
        ..Default::default()
    }])
    .await
    .unwrap();
    on(&db).await;
    let item = memory("A manual release is the only way to ship updates.");
    let key = gates::memory_key(&item);
    let judge = Judge::new(false);
    follow(&db, Some(judge.as_ref()), &keep(&db), seen(vec![item]))
        .await
        .unwrap();
    {
        let prompts = judge.prompts.lock().unwrap();
        let prompt = &prompts
            .iter()
            .find(|(label, _)| label == "ai_memory_match")
            .unwrap()
            .1;
        assert!(prompt.contains("M0K0 (document) Release:"), "{prompt}");
        assert_eq!(
            prompt
                .lines()
                .filter(|line| line.trim_start().starts_with("M0K"))
                .count(),
            1,
            "{prompt}"
        );
    }
    let row = db
        .ai_memory_ledger()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.key == key)
        .unwrap();
    assert!(matches!(row.decided, Decided::Point { .. }));
    assert!(db
        .get_memory_detail("doc_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_none());
}

#[tokio::test]
async fn conflict_with_gone_point_records_no_hold() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    let item = memory("A manual release is the only way to ship updates.");
    let key = gates::memory_key(&item);
    let kept = Kept {
        fresh: Fresh {
            key: key.clone(),
            memory: item,
        },
        personal: true,
        space: None,
        in_scope: 1,
        candidates: vec![Candidate {
            kind: CandidateKind::Point,
            id: "gone".into(),
            title: "Release".into(),
            text: "Release".into(),
        }],
    };
    decide_and_write(
        &db,
        Judge::new(false).as_ref(),
        &keep(&db),
        vec![kept],
        &mut ImportCounts::default(),
        &mut HashMap::new(),
    )
    .await
    .unwrap();
    let row = db
        .ai_memory_ledger()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.key == key)
        .unwrap();
    assert!(matches!(row.decided, Decided::Conflict { held: None, .. }));
}

#[tokio::test]
async fn conflict_with_forgotten_point_records_no_hold() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    db.forget_memory("mem_release", "person", "forgotten")
        .await
        .unwrap();
    let item = memory("A manual release is the only way to ship updates.");
    let key = gates::memory_key(&item);
    let kept = Kept {
        fresh: Fresh {
            key: key.clone(),
            memory: item,
        },
        personal: true,
        space: None,
        in_scope: 1,
        candidates: vec![Candidate {
            kind: CandidateKind::Point,
            id: "mem_release".into(),
            title: "Release".into(),
            text: "Release".into(),
        }],
    };
    decide_and_write(
        &db,
        Judge::new(false).as_ref(),
        &keep(&db),
        vec![kept],
        &mut ImportCounts::default(),
        &mut HashMap::new(),
    )
    .await
    .unwrap();
    let row = db
        .ai_memory_ledger()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.key == key)
        .unwrap();
    assert!(matches!(row.decided, Decided::Conflict { held: None, .. }));
    assert!(db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_none());
}

#[tokio::test]
async fn conflict_with_replaced_point_records_no_hold() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "replacement".into(),
        title: "New release".into(),
        content: "Releases are manual.".into(),
        last_modified: chrono::Utc::now().timestamp(),
        supersedes: Some("mem_release".into()),
        supersede_mode: "hide".into(),
        ..Default::default()
    }])
    .await
    .unwrap();
    let item = memory("A manual release is the only way to ship updates.");
    let key = gates::memory_key(&item);
    let kept = Kept {
        fresh: Fresh {
            key: key.clone(),
            memory: item,
        },
        personal: true,
        space: None,
        in_scope: 1,
        candidates: vec![Candidate {
            kind: CandidateKind::Point,
            id: "mem_release".into(),
            title: "Release".into(),
            text: "Release".into(),
        }],
    };
    decide_and_write(
        &db,
        Judge::new(false).as_ref(),
        &keep(&db),
        vec![kept],
        &mut ImportCounts::default(),
        &mut HashMap::new(),
    )
    .await
    .unwrap();
    let row = db
        .ai_memory_ledger()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.key == key)
        .unwrap();
    assert!(matches!(row.decided, Decided::Conflict { held: None, .. }));
    assert!(db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_none());
}

/// A conflict whose answer leaves out one of the two sentences is not saved as
/// news beside what it contradicts: it is asked once more, and only once.
#[tokio::test]
async fn ux_ask_4_a_conflict_with_a_sentence_left_out_is_asked_once_more() {
    let _one = ONE_AT_A_TIME.lock().await;
    for (left_out, holds) in [(1, true), (5, false)] {
        let dir = tempfile::tempdir().unwrap();
        let db = db_with_a_point(dir.path()).await;
        let item = memory("A manual release is the only way to ship updates.");
        let kept = Kept {
            fresh: Fresh {
                key: gates::memory_key(&item),
                memory: item,
            },
            personal: true,
            space: None,
            in_scope: 1,
            candidates: vec![Candidate {
                kind: CandidateKind::Point,
                id: "mem_release".into(),
                title: "Release".into(),
                text: "Release".into(),
            }],
        };
        let judge = Judge::new(false);
        *judge.unquoted.lock().unwrap() = left_out;
        let mut counts = ImportCounts::default();
        decide_and_write(
            &db,
            judge.as_ref(),
            &keep(&db),
            vec![kept],
            &mut counts,
            &mut HashMap::new(),
        )
        .await
        .unwrap();
        assert_eq!(judge.prompts.lock().unwrap().len(), 2);
        assert_eq!(
            (counts.conflicts, counts.added),
            (holds.into(), (!holds).into())
        );
        let held = db.get_memory_detail("mem_release").await.unwrap().unwrap();
        assert_eq!(held.on_hold.is_some(), holds);
    }
}

#[tokio::test]
async fn cross_space_replacement_does_not_block_conflict_hold() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "other_space_replacement".into(),
        title: "Other release".into(),
        content: "Releases are manual.".into(),
        last_modified: chrono::Utc::now().timestamp(),
        space: Some("other-space".into()),
        supersedes: Some("mem_release".into()),
        supersede_mode: "hide".into(),
        ..Default::default()
    }])
    .await
    .unwrap();
    let item = memory("A manual release is the only way to ship updates.");
    let key = gates::memory_key(&item);
    let kept = Kept {
        fresh: Fresh {
            key: key.clone(),
            memory: item,
        },
        personal: true,
        space: None,
        in_scope: 1,
        candidates: vec![Candidate {
            kind: CandidateKind::Point,
            id: "mem_release".into(),
            title: "Release".into(),
            text: "Release".into(),
        }],
    };
    decide_and_write(
        &db,
        Judge::new(false).as_ref(),
        &keep(&db),
        vec![kept],
        &mut ImportCounts::default(),
        &mut HashMap::new(),
    )
    .await
    .unwrap();
    let row = db
        .ai_memory_ledger()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.key == key)
        .unwrap();
    assert!(
        matches!(row.decided, Decided::Conflict { held: Some(ref id), .. } if id == "mem_release")
    );
    assert!(db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_some());
}

#[tokio::test]
async fn conflict_with_a_preference_the_person_confirmed_records_no_hold() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "mem_pref".into(),
        title: "Releases".into(),
        content: "I want releases to go out only through the merge queue.".into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some("preference".into()),
        source_agent: Some("person".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    db.set_stability("mem_pref", "confirmed").await.unwrap();
    let item = memory("A manual release is the only way to ship updates.");
    let key = gates::memory_key(&item);
    let kept = Kept {
        fresh: Fresh {
            key: key.clone(),
            memory: item,
        },
        personal: true,
        space: None,
        in_scope: 1,
        candidates: vec![Candidate {
            kind: CandidateKind::Point,
            id: "mem_pref".into(),
            title: "Release".into(),
            text: "Release".into(),
        }],
    };
    decide_and_write(
        &db,
        Judge::new(false).as_ref(),
        &keep(&db),
        vec![kept],
        &mut ImportCounts::default(),
        &mut HashMap::new(),
    )
    .await
    .unwrap();
    let row = db
        .ai_memory_ledger()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.key == key)
        .unwrap();
    // The person's own yes stands over a tool's note: only the conflict is kept.
    assert!(matches!(row.decided, Decided::Conflict { held: None, .. }));
    assert!(db
        .get_memory_detail("mem_pref")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_none());
}

#[tokio::test]
async fn undoing_following_keeps_a_forgotten_held_point_restorable() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    db.hold_memory("mem_release", "Codex remembers it differently", 100)
        .await
        .unwrap();
    db.set_ai_memory_decided(
        "codex\t\thold",
        "note.md",
        &Decided::Conflict {
            rule: 0,
            held: Some("mem_release".into()),
        },
    )
    .await
    .unwrap();
    db.forget_memory("mem_release", "person", "test")
        .await
        .unwrap();
    db.undo_ai_memory_import().await.unwrap();
    assert!(db
        .restore_forgotten_memory("mem_release", "person")
        .await
        .unwrap());
    assert!(db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_none());
}

#[tokio::test]
async fn a_non_person_cannot_forget_a_held_memory_in_the_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    db.hold_memory("mem_release", "Codex remembers it differently", 100)
        .await
        .unwrap();
    let error = db
        .forget_memory_by_caller("mem_release", "codex", "test", false)
        .await
        .unwrap_err();
    assert!(error
        .to_string()
        .contains("Only you can decide a held memory."));
    assert!(db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_some());
}

#[tokio::test]
async fn the_persons_own_correction_settles_a_hold_and_a_tools_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }));
    db.hold_memory("mem_release", "Codex remembers it differently", 100)
        .await
        .unwrap();
    let held = || async {
        db.get_memory_detail("mem_release")
            .await
            .unwrap()
            .unwrap()
            .on_hold
            .is_some()
    };
    let edit = |text: &str| wenlan_types::requests::UpdateMemoryRequest {
        content: Some(text.into()),
        expected_content: None,
        space: None,
        confirmed: None,
        memory_type: None,
    };
    let mut tool = axum::http::HeaderMap::new();
    tool.insert("x-agent-name", "codex".parse().unwrap());
    let refused = crate::memory_routes::handle_update_memory(
        axum::extract::State(state.clone()),
        tool.clone(),
        axum::extract::Path("mem_release".into()),
        axum::Json(edit("Releases are manual now.")),
    )
    .await;
    assert!(refused.is_err(), "a tool changes nothing on a held memory");
    assert!(held().await, "a tool's edit never settles a hold");
    let before = db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .content;
    let chunk = crate::indexed_files_routes::handle_update_chunk(
        axum::extract::State(state.clone()),
        tool.clone(),
        axum::extract::Path("mem_release".into()),
        axum::Json(wenlan_types::requests::UpdateChunkRequest {
            content: "not chosen".into(),
        }),
    )
    .await;
    let correction = crate::memory_routes::handle_correct_memory(
        axum::extract::State(state.clone()),
        tool,
        axum::extract::Path("mem_release".into()),
        axum::Json(wenlan_types::requests::CorrectMemoryRequest {
            correction_prompt: "not chosen".into(),
        }),
    )
    .await;
    for result in [chunk.map(|_| ()), correction.map(|_| ())] {
        assert!(
            matches!(result, Err(crate::error::ServerError::Structured { status, .. }) if status == axum::http::StatusCode::FORBIDDEN)
        );
    }
    assert!(held().await);
    assert_eq!(
        db.get_memory_detail("mem_release")
            .await
            .unwrap()
            .unwrap()
            .content,
        before
    );
    let mut person = axum::http::HeaderMap::new();
    person.insert(
        wenlan_types::requests::CALLER_HEADER,
        wenlan_types::requests::PERSON_CALLER_VALUE.parse().unwrap(),
    );
    let _ = crate::memory_routes::handle_update_memory(
        axum::extract::State(state),
        person,
        axum::extract::Path("mem_release".into()),
        axum::Json(edit(
            "Releases go out only through the merge queue.\nNever release by hand.",
        )),
    )
    .await
    .unwrap();
    assert!(!held().await);
    assert_eq!(
        db.get_memory_detail("mem_release")
            .await
            .unwrap()
            .unwrap()
            .title,
        "Releases go out only through the merge queue."
    );
}

#[tokio::test]
async fn a_confirmed_memory_with_no_type_can_still_be_held() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "mem_plain".into(),
        title: "Releases".into(),
        content: "Releases go out only through the merge queue.".into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: None,
        source_agent: Some("codex".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    db.set_stability("mem_plain", "confirmed").await.unwrap();
    db.hold_ai_memory_conflict(
        "codex\t\tplain",
        "note.md",
        "mem_plain",
        "Codex remembers it differently",
        100,
    )
    .await
    .unwrap();
    assert!(db
        .get_memory_detail("mem_plain")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_some());
}

// ---- UX-MEM-9: batches, Undo per tool or per memory, told after ---------

/// `n` distinct work notes the Judge keeps and calls new.
fn lore_notes(tool: MemoryTool, n: usize) -> Vec<FoundMemory> {
    (0..n)
        .map(|i| FoundMemory {
            tool,
            ..memory_in(
                &format!("lore-{i}.md"),
                &format!("Lore rule {i}: check the license of borrowed code number {i} first."),
            )
        })
        .collect()
}

/// Writes like [`Keep`] until `fail_at` writes are done, then fails as a
/// full disk would; with `turn_off_at`, the person turns following off
/// during that write, as they could while a pass runs.
struct Stopping<'a> {
    keep: Keep<'a>,
    fail_at: Option<usize>,
    turn_off_at: Option<usize>,
}

impl PointWriter for Stopping<'_> {
    fn write(
        &self,
        request: StoreMemoryRequest,
        _is_open_question: bool,
    ) -> crate::things_intake::Written<'_> {
        Box::pin(async move {
            let n = self.keep.1.load(std::sync::atomic::Ordering::SeqCst);
            if self.fail_at == Some(n) {
                return Err("disk full".to_string());
            }
            if self.turn_off_at == Some(n) {
                self.keep.0.undo_ai_memory_import().await.unwrap();
            }
            self.keep.write(request, _is_open_question).await
        })
    }
}

/// A [`Keep`] whose ids go on from `next`, so a second writer in one test
/// never reuses an id the first one gave.
fn keep_from(db: &MemoryDB, next: usize) -> Keep<'_> {
    Keep(
        db,
        std::sync::atomic::AtomicUsize::new(next),
        Mutex::new(Vec::new()),
    )
}

async fn is_held(db: &MemoryDB, id: &str) -> bool {
    db.get_memory_detail(id)
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_some()
}

fn keep_prompt_lines(judge: &Judge) -> usize {
    judge
        .prompts
        .lock()
        .unwrap()
        .iter()
        .filter(|(label, _)| label == "ai_memory_keep")
        .map(|(_, prompt)| lines_with_prefix(prompt, "M").len())
        .sum()
}

/// A pass's own progress write never turns following back on: once the
/// person turned it off, the write changes nothing.
#[tokio::test]
async fn ux_mem_9_a_pass_saving_progress_does_not_overrule_turn_off() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let record = db.ai_memory_import().await.unwrap().unwrap();
    assert!(db.save_ai_memory_progress(&record).await.unwrap());

    // Nor does it follow again a tool the person took back while it ran.
    db.undo_ai_memory_tool(MemoryTool::Codex).await.unwrap();
    assert!(db.save_ai_memory_progress(&record).await.unwrap());
    assert_eq!(
        db.ai_memory_import().await.unwrap().unwrap().stopped,
        vec!["codex".to_string()]
    );

    db.undo_ai_memory_import().await.unwrap();
    assert!(!db.save_ai_memory_progress(&record).await.unwrap());
    assert_eq!(
        db.ai_memory_following().await.unwrap(),
        wenlan_core::db::ai_memory_import::Following::Off
    );
}

/// A pass stopped partway keeps every finished batch, says what it brought
/// in so far, and the next pass reads only what was left.
#[tokio::test]
async fn ux_mem_9_a_stopped_pass_keeps_finished_batches_and_the_next_carries_on() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let notes = lore_notes(MemoryTool::ClaudeCode, 2 * gates::KEEP_BATCH + 3);
    let total = notes.len();
    let first = Judge::new(false);
    let stopping = Stopping {
        keep: keep(&db),
        fail_at: Some(gates::MATCH_BATCH + 3),
        turn_off_at: None,
    };
    let failed = follow(&db, Some(first.as_ref()), &stopping, seen(notes.clone())).await;
    assert_eq!(failed.unwrap_err(), "disk full");
    let written = stopping.keep.1.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(written, gates::MATCH_BATCH + 3);
    let record = db.ai_memory_import().await.unwrap().unwrap();
    assert_eq!(
        record.counts.added,
        gates::MATCH_BATCH,
        "told what the finished batch brought in: {:?}",
        record.counts
    );
    assert_eq!(
        record.last_at, 0,
        "an unfinished pass is picked up again soon"
    );
    assert_eq!(
        db.ai_memory_brought_in().await.unwrap(),
        vec![("claude-code".to_string(), written)]
    );

    let second = Judge::new(false);
    let keep = keep_from(&db, written);
    let pass = follow(&db, Some(second.as_ref()), &keep, seen(notes))
        .await
        .unwrap();
    assert_eq!(
        keep_prompt_lines(&second),
        total - written,
        "only what was left is read again"
    );
    assert_eq!(pass.counts.added, total - written, "{:?}", pass.counts);
    assert_eq!(
        db.ai_memory_brought_in().await.unwrap(),
        vec![("claude-code".to_string(), total)]
    );
    assert!(pass.last_at > 0);
}

/// Following turned off while a pass runs stops it at the next batch, and
/// what it brought in after that is taken back too.
#[tokio::test]
async fn ux_mem_9_turning_following_off_during_a_pass_stops_it_and_leaves_nothing() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let judge = Judge::new(false);
    let stopping = Stopping {
        keep: keep(&db),
        fail_at: None,
        turn_off_at: Some(2),
    };
    let notes = lore_notes(MemoryTool::ClaudeCode, 2 * gates::KEEP_BATCH + 3);
    follow(&db, Some(judge.as_ref()), &stopping, seen(notes))
        .await
        .unwrap();
    let written = stopping.keep.1.load(std::sync::atomic::Ordering::SeqCst);
    assert!(written < 2 * gates::KEEP_BATCH, "stopped at the next batch");
    assert!(db.ai_memory_import().await.unwrap().is_none());
    assert!(db.ai_memory_ledger().await.unwrap().is_empty());
    for n in 0..written {
        assert!(
            db.get_memory_detail(&format!("aimem_{n}"))
                .await
                .unwrap()
                .is_none(),
            "aimem_{n} stayed after following was turned off"
        );
    }
    assert!(db.get_memory_detail("mem_release").await.unwrap().is_some());
}

/// Undo for one tool takes back only what came in from it (not what the
/// person edited), releases a hold only its notes made, stops following that
/// tool and keeps following the others; following it again starts it over.
#[tokio::test]
async fn ux_mem_9_undo_for_one_tool_leaves_the_others_followed() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let mut found = lore_notes(MemoryTool::ClaudeCode, 1);
    found.extend(lore_notes(MemoryTool::Codex, 2).into_iter().map(|mut m| {
        m.text = m.text.replace("Lore rule", "Lore codex rule");
        m
    }));
    let judge = Judge::new(false);
    let keep = keep(&db);
    follow(&db, Some(judge.as_ref()), &keep, seen(found.clone()))
        .await
        .unwrap();
    assert_eq!(
        db.ai_memory_brought_in().await.unwrap(),
        vec![("claude-code".to_string(), 1), ("codex".to_string(), 2)]
    );
    // Both tools' notes disagree with the same point; the person edits one
    // of Codex's points.
    for key in ["claude-code\t\tconflict", "codex\t\tconflict"] {
        db.hold_ai_memory_conflict(key, "note.md", "mem_release", "differs", 100)
            .await
            .unwrap();
    }
    let codex_points: Vec<String> = db
        .ai_memory_ledger()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.key.starts_with("codex\t"))
        .filter_map(|r| match r.decided {
            Decided::Point { id, .. } => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(codex_points.len(), 2);
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: codex_points[0].clone(),
        title: "Lore".into(),
        content: "Lore checks licenses of borrowed code, as the person put it.".into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some("fact".into()),
        source_agent: Some("codex-memory".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    // Claude Code has its own notes on them: one says the same as each of
    // Codex's points, one disagrees with the point that is taken back.
    let shared = memory_in("shared.md", "Lore shares this rule about borrowed code.");
    let differs = memory_in("differs.md", "Lore has another rule about borrowed code.");
    let key = wenlan_core::ai_memory_import::memory_key;
    for (key, id) in [
        (key(&shared).as_str(), &codex_points[1]),
        ("claude-code\tunrelated", &codex_points[0]),
    ] {
        let same = serde_json::json!({"f": "shared.md", "o": "same", "id": id});
        db.upsert_sync_state("ai-memory", key, 0, &same.to_string())
            .await
            .unwrap();
    }
    db.hold_ai_memory_conflict(
        &key(&differs),
        "differs.md",
        &codex_points[1],
        "differs",
        100,
    )
    .await
    .unwrap();

    assert_eq!(
        db.undo_ai_memory_tool(MemoryTool::Codex).await.unwrap(),
        Some(1)
    );
    assert!(
        db.get_memory_detail(&codex_points[0])
            .await
            .unwrap()
            .is_some(),
        "the person's edit stays"
    );
    assert!(db
        .get_memory_detail(&codex_points[1])
        .await
        .unwrap()
        .is_none());
    let ledger = db.ai_memory_ledger().await.unwrap();
    assert!(ledger
        .iter()
        .all(|row| row.key != key(&shared) && row.key != key(&differs)));
    assert!(ledger.iter().any(|row| row.key == "claude-code\tunrelated"));
    let claude = point_of(&db, &found[0].text).await.unwrap();
    assert!(db.get_memory_detail(&claude).await.unwrap().is_some());
    assert!(
        is_held(&db, "mem_release").await,
        "Claude Code's note still holds it"
    );
    let record = db.ai_memory_import().await.unwrap().unwrap();
    assert_eq!(record.stopped, vec!["codex".to_string()]);
    let codex_rows: Vec<Decided> = db
        .ai_memory_ledger()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.key.starts_with("codex\t"))
        .map(|r| r.decided)
        .collect();
    assert!(
        matches!(&codex_rows[..], [Decided::Point { id, .. }] if id == &codex_points[0]),
        "only the row of the point the person edited stays: {codex_rows:?}"
    );
    assert_eq!(
        db.ai_memory_brought_in().await.unwrap(),
        vec![("claude-code".to_string(), 1)]
    );

    // Following goes on for Claude Code only, and its own notes on the
    // point taken back come in.
    found.extend([shared.clone(), differs.clone()]);
    let judge = Judge::new(false);
    let keep = keep_from(&db, 100);
    let pass = follow(&db, Some(judge.as_ref()), &keep, seen(found.clone()))
        .await
        .unwrap();
    for note in [&shared, &differs] {
        let id = point_for(&db, note).await;
        assert!(db.get_memory_detail(&id).await.unwrap().is_some());
    }
    assert_eq!(keep.2.lock().unwrap().len(), 2, "Codex is not read again");
    assert!(
        pass.by_tool.iter().all(|(tool, _)| tool != "codex"),
        "a stopped tool does not look read: {:?}",
        pass.by_tool
    );
    assert_eq!(keep_prompt_lines(&judge), 2);

    // Followed again, Codex starts over, except for the memory the person
    // edited: it is theirs and is not read as new.
    db.follow_ai_memory_tool_again(MemoryTool::Codex)
        .await
        .unwrap()
        .unwrap();
    let judge = Judge::new(false);
    follow(&db, Some(judge.as_ref()), &keep, seen(found))
        .await
        .unwrap();
    assert_eq!(keep_prompt_lines(&judge), 1);
    assert!(db
        .ai_memory_import()
        .await
        .unwrap()
        .unwrap()
        .stopped
        .is_empty());

    db.undo_ai_memory_tool(MemoryTool::ClaudeCode)
        .await
        .unwrap();
    assert!(
        !is_held(&db, "mem_release").await,
        "no note holds it any more"
    );
}

/// The point a tool's note became, by the note.
async fn point_for(db: &MemoryDB, note: &FoundMemory) -> String {
    let key = wenlan_core::ai_memory_import::memory_key(note);
    db.ai_memory_ledger()
        .await
        .unwrap()
        .into_iter()
        .find_map(|r| match r.decided {
            Decided::Point { id, .. } if r.key == key => Some(id),
            _ => None,
        })
        .unwrap()
}

/// Codex's three notes come in; the person forgets the first point and
/// edits the second; then Undo (for Codex, or for everything) and following
/// again. Neither memory is read again: the forgotten one is not written
/// again and the edited one is not put on hold by its old note; only the
/// third, which Undo took back, comes in again.
async fn undo_then_follow_again_keeps_the_persons_changes(undo_all: bool) {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let notes = lore_notes(MemoryTool::Codex, 3);
    let keep = keep(&db);
    follow(
        &db,
        Some(Judge::new(false).as_ref()),
        &keep,
        seen(notes.clone()),
    )
    .await
    .unwrap();
    let forgotten = point_for(&db, &notes[0]).await;
    let edited = point_for(&db, &notes[1]).await;
    let taken = point_for(&db, &notes[2]).await;
    db.forget_memory(&forgotten, "person", "not true")
        .await
        .unwrap();
    let edit = "Lore checks licenses of borrowed code, as the person put it.";
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: edited.clone(),
        title: "Lore".into(),
        content: edit.into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some("fact".into()),
        source_agent: Some("codex-memory".into()),
        ..Default::default()
    }])
    .await
    .unwrap();

    if undo_all {
        db.undo_ai_memory_import().await.unwrap().unwrap();
        assert!(db.ai_memory_import().await.unwrap().is_none());
        on(&db).await;
    } else {
        assert_eq!(
            db.undo_ai_memory_tool(MemoryTool::Codex).await.unwrap(),
            Some(1)
        );
        db.follow_ai_memory_tool_again(MemoryTool::Codex)
            .await
            .unwrap()
            .unwrap();
    }
    assert!(db.get_memory_detail(&taken).await.unwrap().is_none());

    let judge = Judge::new(false);
    let again = keep_from(&db, 100);
    let pass = follow(&db, Some(judge.as_ref()), &again, seen(notes.clone()))
        .await
        .unwrap();
    assert_eq!(
        keep_prompt_lines(&judge),
        1,
        "only the taken-back note is read"
    );
    let written: Vec<String> = again
        .2
        .lock()
        .unwrap()
        .iter()
        .map(|w| w.content.clone())
        .collect();
    assert_eq!(written, vec![notes[2].text.clone()], "{:?}", pass.counts);
    assert_eq!(pass.counts.conflicts, 0);
    let mine = db.get_memory_detail(&edited).await.unwrap().unwrap();
    assert_eq!(mine.content, edit);
    assert!(mine.on_hold.is_none(), "the person's edit is not held");
    assert!(
        db.restore_forgotten_memory(&forgotten, "person")
            .await
            .unwrap(),
        "the forgotten memory is still the person's to restore, not written again"
    );
    assert_eq!(
        db.ai_memory_brought_in().await.unwrap(),
        vec![("codex".to_string(), 2)],
        "the new point and the restored one, never the edit"
    );
}

#[tokio::test]
async fn ux_mem_9_undo_for_a_tool_then_following_again_keeps_what_the_person_forgot_or_edited() {
    undo_then_follow_again_keeps_the_persons_changes(false).await;
}

#[tokio::test]
async fn ux_mem_9_undo_all_then_turning_on_again_keeps_what_the_person_forgot_or_edited() {
    undo_then_follow_again_keeps_the_persons_changes(true).await;
}

async fn hold_reason(db: &MemoryDB, id: &str) -> Option<String> {
    db.get_memory_detail(id).await.unwrap().unwrap().on_hold
}

/// When both tools' notes hold one memory and Codex is undone, the hold
/// stays for Claude Code's note and its reason names Claude Code, not the
/// tool taken back.
#[tokio::test]
async fn ux_mem_9_a_hold_left_by_undo_names_the_tool_that_still_holds_it() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    for (key, tool) in [
        ("claude-code\t\tconflict", MemoryTool::ClaudeCode),
        ("codex\t\tconflict", MemoryTool::Codex),
    ] {
        let reason = tool.conflict_reason(Some("releases are made by hand"));
        db.hold_ai_memory_conflict(key, "note.md", "mem_release", &reason, 100)
            .await
            .unwrap();
    }
    assert_eq!(
        hold_reason(&db, "mem_release").await.as_deref(),
        Some("Codex remembers it differently: releases are made by hand")
    );
    db.undo_ai_memory_tool(MemoryTool::Codex).await.unwrap();
    assert_eq!(
        hold_reason(&db, "mem_release").await.as_deref(),
        Some("Claude Code remembers it differently.")
    );

    // A reason that names the tool still holding it is left as it is.
    db.follow_ai_memory_tool_again(MemoryTool::Codex)
        .await
        .unwrap();
    db.hold_ai_memory_conflict(
        "codex\t\tconflict",
        "note.md",
        "mem_release",
        &MemoryTool::ClaudeCode.conflict_reason(Some("by hand")),
        200,
    )
    .await
    .unwrap();
    db.undo_ai_memory_tool(MemoryTool::Codex).await.unwrap();
    assert_eq!(
        hold_reason(&db, "mem_release").await.as_deref(),
        Some("Claude Code remembers it differently: by hand")
    );
}

/// A tool followed again while a pass runs is read right after that pass,
/// which read the tools as they were when it began: the new pass waits for
/// it rather than being refused.
#[tokio::test]
async fn ux_mem_9_a_pass_asked_for_while_one_runs_waits_for_it() {
    let _one = ONE_AT_A_TIME.lock().await;
    super::RUNNING.store(true, std::sync::atomic::Ordering::SeqCst);
    let waiting = tokio::spawn(super::after_the_running_pass());
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    assert!(!waiting.is_finished(), "it waits while a pass runs");
    super::RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
        .await
        .expect("it goes on once the pass ends")
        .unwrap();
}

/// Two passes asked for at once both wait, and one loses the race to start:
/// the winner reads the tools for both, so the loser is quiet, not a warning.
#[tokio::test]
async fn ux_mem_9_a_pass_that_loses_the_race_to_start_is_quiet() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    super::RUNNING.store(true, std::sync::atomic::Ordering::SeqCst);
    let judge = Judge::new(false);
    let lost = follow(&db, Some(judge.as_ref()), &keep(&db), seen(Vec::new())).await;
    super::RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    let error = lost.expect_err("only one pass runs at a time");
    assert_eq!(super::pass_error_level(&error), tracing::Level::DEBUG);
    assert_eq!(
        super::pass_error_level("following AI tools' memory is off"),
        tracing::Level::WARN
    );
}

/// A tool followed again reads as being read until its read is done, also
/// while that read waits for a pass already running, so the app keeps the
/// tool's row ("Codex: reading…") instead of showing nothing (UX-MEM-9).
#[tokio::test]
async fn ux_mem_9_a_tool_followed_again_reads_as_reading_until_its_read_ends() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }));
    on(&db).await;
    db.undo_ai_memory_tool(MemoryTool::Codex).await.unwrap();
    assert!(!super::reading_now());
    let mut person = axum::http::HeaderMap::new();
    person.insert(
        wenlan_types::requests::CALLER_HEADER,
        wenlan_types::requests::PERSON_CALLER_VALUE.parse().unwrap(),
    );
    super::RUNNING.store(true, std::sync::atomic::Ordering::SeqCst);
    let followed = handle_follow_tool(
        axum::extract::State(state.clone()),
        person,
        axum::Json(wenlan_types::ai_memory_import::AiMemoryToolRequest {
            tool: "codex".into(),
        }),
    )
    .await
    .unwrap()
    .0;
    assert!(followed.stopped.is_empty());
    super::RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(
        super::reading_now(),
        "the read asked for still waits for the pass that was running"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while super::reading_now() {
        assert!(
            std::time::Instant::now() < deadline,
            "the read asked for ends"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// The read after Follow again counts what it brings back as added, so its
/// counts agree with what the status says came in from that tool. A later
/// read with nothing new says so on its own (the CLI status tells the last
/// read apart from what came in).
#[tokio::test]
async fn ux_mem_9_the_read_after_follow_again_counts_what_it_brings_back() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let notes = lore_notes(MemoryTool::Codex, 2);
    let keep = keep(&db);
    follow(
        &db,
        Some(Judge::new(false).as_ref()),
        &keep,
        seen(notes.clone()),
    )
    .await
    .unwrap();
    assert_eq!(
        db.undo_ai_memory_tool(MemoryTool::Codex).await.unwrap(),
        Some(2)
    );
    db.follow_ai_memory_tool_again(MemoryTool::Codex)
        .await
        .unwrap()
        .unwrap();
    let back = follow(
        &db,
        Some(Judge::new(false).as_ref()),
        &keep,
        seen(notes.clone()),
    )
    .await
    .unwrap();
    let came_in = db.ai_memory_brought_in().await.unwrap();
    assert_eq!(came_in, vec![("codex".to_string(), 2)]);
    assert_eq!(back.counts.added, 2, "{:?}", back.counts);
    assert_eq!(
        db.ai_memory_import().await.unwrap().unwrap().counts.added,
        2,
        "the status shows the same count"
    );
    let next = follow(&db, Some(Judge::new(false).as_ref()), &keep, seen(notes))
        .await
        .unwrap();
    assert_eq!(next.counts.added, 0, "a read with nothing new adds nothing");
    assert_eq!(db.ai_memory_brought_in().await.unwrap(), came_in);
}

/// Undo per memory is the person forgetting it: the next pass does not
/// bring it back, it no longer counts as brought in, and turning following
/// off leaves it for the person to restore.
#[tokio::test]
async fn ux_mem_9_a_memory_the_person_forgot_is_not_brought_back() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let notes = lore_notes(MemoryTool::Codex, 2);
    let judge = Judge::new(false);
    let keep = keep(&db);
    follow(&db, Some(judge.as_ref()), &keep, seen(notes.clone()))
        .await
        .unwrap();
    db.forget_memory("aimem_0", "person", "not true")
        .await
        .unwrap();
    assert_eq!(
        db.ai_memory_brought_in().await.unwrap(),
        vec![("codex".to_string(), 1)]
    );
    let again = Judge::new(false);
    let pass = follow(&db, Some(again.as_ref()), &keep, seen(notes))
        .await
        .unwrap();
    assert_eq!(pass.counts.added, 0);
    assert_eq!(keep.2.lock().unwrap().len(), 2, "nothing written again");

    db.hold_memory("mem_release", "Codex remembers it differently: x", 100)
        .await
        .unwrap();
    db.undo_ai_memory_import().await.unwrap();
    assert!(db
        .get_memory_detail("mem_release")
        .await
        .unwrap()
        .unwrap()
        .on_hold
        .is_none());
    assert!(db.get_memory_detail("aimem_1").await.unwrap().is_none());
    assert!(db
        .restore_forgotten_memory("aimem_0", "person")
        .await
        .unwrap());
}

/// Undo for one tool and following it again are the person's: an AI tool
/// is refused, a tool Wenlan does not follow is named back, and with
/// following off the answer says how to turn it on. The person's answer
/// says what came in from the tools still followed.
#[tokio::test]
async fn ux_mem_9_undo_tool_route_is_the_persons_and_says_what_is_left() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }));
    let person = || {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            wenlan_types::requests::CALLER_HEADER,
            wenlan_types::requests::PERSON_CALLER_VALUE.parse().unwrap(),
        );
        headers
    };
    let ask = |tool: &str| {
        axum::Json(wenlan_types::ai_memory_import::AiMemoryToolRequest { tool: tool.into() })
    };
    // Before it started there is nothing to take back, and it says so.
    let early = handle_undo_tool(
        axum::extract::State(state.clone()),
        person(),
        None,
        axum::extract::Query(UndoQuery::default()),
        ask("codex"),
    )
    .await;
    assert!(
        matches!(&early, Err(crate::error::ServerError::ValidationError(m)) if m.contains("has not read anything yet")),
        "{early:?}"
    );
    db.undo_ai_memory_import().await.unwrap();
    let off = handle_undo_tool(
        axum::extract::State(state.clone()),
        person(),
        None,
        axum::extract::Query(UndoQuery::default()),
        ask("codex"),
    )
    .await;
    assert!(
        matches!(&off, Err(crate::error::ServerError::ValidationError(m)) if m.contains("wenlan sources ai-memory start")),
        "{off:?}"
    );

    on(&db).await;
    let mut found = lore_notes(MemoryTool::ClaudeCode, 1);
    found.extend(lore_notes(MemoryTool::Codex, 1).into_iter().map(|mut m| {
        m.text = m.text.replace("Lore rule", "Lore codex rule");
        m
    }));
    follow(
        &db,
        Some(Judge::new(false).as_ref()),
        &keep(&db),
        seen(found),
    )
    .await
    .unwrap();

    let mut tool = axum::http::HeaderMap::new();
    tool.insert("x-agent-name", "codex".parse().unwrap());
    let refused = handle_undo_tool(
        axum::extract::State(state.clone()),
        tool,
        None,
        axum::extract::Query(UndoQuery::default()),
        ask("codex"),
    )
    .await;
    assert!(
        matches!(&refused, Err(crate::error::ServerError::ValidationError(m)) if m.starts_with("Only the person turns following AI tools' memory on or off")),
        "{refused:?}"
    );
    let unknown = handle_undo_tool(
        axum::extract::State(state.clone()),
        person(),
        None,
        axum::extract::Query(UndoQuery::default()),
        ask("cursor"),
    )
    .await;
    assert!(
        matches!(&unknown, Err(crate::error::ServerError::ValidationError(m)) if m.contains("claude-code and codex")),
        "{unknown:?}"
    );
    assert_eq!(
        db.ai_memory_brought_in().await.unwrap().len(),
        2,
        "nothing changed"
    );

    let undone = handle_undo_tool(
        axum::extract::State(state.clone()),
        person(),
        None,
        axum::extract::Query(UndoQuery::default()),
        ask("codex"),
    )
    .await
    .unwrap()
    .0;
    assert_eq!((undone.tool.as_str(), undone.taken_back), ("codex", 1));
    // The other tool's notes are read again at once.
    assert!(super::reading_now());
    let import = undone.import.unwrap();
    assert_eq!(import.stopped, vec!["codex".to_string()]);
    assert_eq!(
        import.brought_in,
        vec![wenlan_types::ai_memory_import::AiMemoryToolCount {
            tool: "claude-code".into(),
            memories: 1
        }]
    );
}

// ---- UX-MEM-9: on by itself, told once, off is remembered ---------------

fn state_with(db: &Arc<MemoryDB>) -> crate::state::SharedState {
    Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }))
}

fn as_person() -> axum::http::HeaderMap {
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        wenlan_types::requests::CALLER_HEADER,
        wenlan_types::requests::PERSON_CALLER_VALUE.parse().unwrap(),
    );
    headers
}

fn as_ai_tool() -> axum::http::HeaderMap {
    let mut headers = axum::http::HeaderMap::new();
    headers.insert("x-agent-name", "codex".parse().unwrap());
    headers
}

fn local_prompt() -> (Peer, axum::http::HeaderMap) {
    let mut headers = as_ai_tool();
    headers.insert(
        wenlan_types::requests::CALLER_HEADER,
        axum::http::HeaderValue::from_static(wenlan_types::requests::MCP_CALLER_VALUE),
    );
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 12345));
    (
        Some(axum::Extension(axum::extract::ConnectInfo(addr))),
        headers,
    )
}

#[tokio::test]
async fn ux_mem_9_only_a_proven_prompt_can_stop_or_take_back() {
    use axum::extract::{Query, State};
    use wenlan_types::ai_memory_import::AiMemoryToolRequest;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    on(&db).await;
    let state = State(state_with(&db));
    let ask = || {
        axum::Json(AiMemoryToolRequest {
            tool: "codex".into(),
        })
    };
    let proven = || {
        Query(UndoQuery {
            source: Some(AiToolAnswerSource::HostPrompt),
        })
    };
    let (peer, headers) = local_prompt();

    assert!(handle_undo_tool(
        state.clone(),
        headers.clone(),
        peer,
        Query(UndoQuery::default()),
        ask()
    )
    .await
    .is_err());
    assert!(handle_undo(state.clone(), headers.clone(), None, proven())
        .await
        .is_err());
    assert!(db
        .ai_memory_import()
        .await
        .unwrap()
        .unwrap()
        .stopped
        .is_empty());
    let stopped = handle_undo_tool(state.clone(), headers.clone(), peer, proven(), ask())
        .await
        .unwrap();
    assert_eq!(stopped.import.as_ref().unwrap().stopped, ["codex"]);
    let _ = handle_undo(state, headers, peer, proven()).await.unwrap();
    assert_eq!(
        following(&db).await,
        wenlan_core::db::ai_memory_import::Following::Off
    );
}

#[tokio::test]
async fn ux_mem_7_prompt_decides_only_the_hold_it_showed() {
    use crate::memory_routes::{handle_confirm_memory, ConfirmBody};
    use axum::extract::{Path, State};
    use wenlan_types::requests::{HeldMemoryAnswer, HeldMemoryChoice};
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let state = State(state_with(&db));
    let id = "mem_release";
    let reason = "Codex remembers it differently: Ship on Fridays.";
    db.hold_memory(id, reason, 100).await.unwrap();
    let before = db.get_memory_detail(id).await.unwrap().unwrap();
    let answer = |shown_reason: &str, choice| {
        Some(axum::Json(ConfirmBody::Held(HeldMemoryAnswer {
            source: AiToolAnswerSource::HostPrompt,
            choice,
            shown_content: before.content.clone(),
            shown_reason: shown_reason.into(),
        })))
    };
    let (peer, headers) = local_prompt();
    let path = || Path(id.to_owned());
    assert!(handle_confirm_memory(
        state.clone(),
        as_ai_tool(),
        peer,
        path(),
        answer(reason, HeldMemoryChoice::Neither)
    )
    .await
    .is_err());
    assert!(handle_confirm_memory(
        state.clone(),
        headers.clone(),
        peer,
        path(),
        answer("older question", HeldMemoryChoice::Keep)
    )
    .await
    .is_err());
    // An ordinary forget cannot be used as a shortcut to a decision.
    let refused = crate::memory_routes::handle_delete_memory(
        state.clone(),
        headers.clone(),
        path(),
        axum::extract::Query(Default::default()),
    )
    .await;
    assert!(matches!(
        refused,
        Err(crate::error::ServerError::Structured { status, .. })
            if status == axum::http::StatusCode::FORBIDDEN
    ));
    assert_eq!(db.held_memory_count().await.unwrap(), 1);
    let reply = handle_confirm_memory(
        state,
        headers,
        peer,
        path(),
        answer(reason, HeldMemoryChoice::Newer),
    )
    .await
    .unwrap();
    assert!(reply.confirmed && reply.updated);
    let after = db.get_memory_detail(id).await.unwrap().unwrap();
    assert_eq!(after.content, "Ship on Fridays.");
    assert!(after.confirmed && after.on_hold.is_none());
    assert_eq!(db.held_memory_count().await.unwrap(), 0);
}

#[tokio::test]
async fn ux_chat_33_a_yes_in_the_box_confirms_only_the_memory_it_showed() {
    use crate::memory_routes::{handle_confirm_memory, ConfirmBody};
    use axum::extract::{Path, State};
    use wenlan_types::requests::WaitingMemoryYes;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let state = State(state_with(&db));
    let id = "mem_release";
    let memory = db.get_memory_detail(id).await.unwrap().unwrap();
    let shown = memory.content.clone();
    let yes = |content: &str| {
        Some(axum::Json(ConfirmBody::Waiting(WaitingMemoryYes {
            source: AiToolAnswerSource::HostPrompt,
            shown_content: content.into(),
            shown_space: memory.space.clone(),
            shown_type: memory.memory_type.clone(),
        })))
    };
    let (peer, headers) = local_prompt();
    let confirm = |headers, body| {
        handle_confirm_memory(state.clone(), headers, peer, Path(id.to_owned()), body)
    };
    // Without the box's own marker, or for other words, nothing is confirmed.
    assert!(confirm(as_ai_tool(), yes(&shown)).await.is_err());
    assert!(confirm(headers.clone(), yes("Other words.")).await.is_err());
    // Moved to a Space or made another kind since, it would do something else.
    for (space, kind) in [
        (Some("Design".to_string()), memory.memory_type.clone()),
        (memory.space.clone(), Some("lesson".to_string())),
    ] {
        let Some(axum::Json(ConfirmBody::Waiting(mut other))) = yes(&shown) else {
            unreachable!()
        };
        (other.shown_space, other.shown_type) = (space, kind);
        let other = Some(axum::Json(ConfirmBody::Waiting(other)));
        assert!(confirm(headers.clone(), other).await.is_err());
    }
    // One on hold is decided with both versions shown.
    db.hold_memory(id, "Codex remembers it differently: Friday.", 100)
        .await
        .unwrap();
    assert!(confirm(headers.clone(), yes(&shown)).await.is_err());
    db.release_hold(id).await.unwrap();
    assert!(!db.get_memory_detail(id).await.unwrap().unwrap().confirmed);
    let reply = confirm(headers.clone(), yes(&shown)).await.unwrap();
    assert!(reply.confirmed && reply.updated);
    assert!(db.get_memory_detail(id).await.unwrap().unwrap().confirmed);
    assert!(confirm(headers, yes(&shown)).await.is_err());
}

/// A newer memory that took its place while the box was open: the yes was
/// said to words that no longer stand, so nothing is confirmed.
#[tokio::test]
async fn ux_chat_33_a_yes_to_a_memory_replaced_meanwhile_confirms_nothing() {
    use crate::memory_routes::{handle_confirm_memory, ConfirmBody};
    use axum::extract::{Path, State};
    use wenlan_types::requests::{HeldMemoryAnswer, HeldMemoryChoice, WaitingMemoryYes};
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let state = State(state_with(&db));
    let save = |id: &str, content: &str, supersedes: Option<&str>| {
        db.upsert_documents(vec![wenlan_core::sources::RawDocument {
            source: "memory".into(),
            source_id: id.into(),
            title: "Answers".into(),
            content: content.into(),
            last_modified: chrono::Utc::now().timestamp(),
            memory_type: Some("preference".into()),
            source_agent: Some("claude-code".into()),
            supersedes: supersedes.map(Into::into),
            ..Default::default()
        }])
    };
    save("p_old", "Answer in one line.", None).await.unwrap();
    save("p_held", "Answer in English.", None).await.unwrap();
    let why = "Codex remembers it differently: Friday.";
    db.hold_memory("p_held", why, 100).await.unwrap();
    let old = db.get_memory_detail("p_old").await.unwrap().unwrap();
    save("p_new", "Answer in three lines.", Some("p_old"))
        .await
        .unwrap();
    save("p_new_2", "Answer in French.", Some("p_held"))
        .await
        .unwrap();

    let (peer, headers) = local_prompt();
    let yes = ConfirmBody::Waiting(WaitingMemoryYes {
        source: AiToolAnswerSource::HostPrompt,
        shown_content: old.content,
        shown_space: old.space,
        shown_type: old.memory_type,
    });
    let keep = ConfirmBody::Held(HeldMemoryAnswer {
        source: AiToolAnswerSource::HostPrompt,
        choice: HeldMemoryChoice::Keep,
        shown_content: "Answer in English.".into(),
        shown_reason: why.into(),
    });
    // Asked again it would show the same words, so the reply says what happened.
    let replaced = wenlan_types::requests::WAITING_MEMORY_REPLACED;
    for (id, body, said) in [("p_old", yes, replaced), ("p_held", keep, "")] {
        let refused = handle_confirm_memory(
            state.clone(),
            headers.clone(),
            peer,
            Path(id.to_owned()),
            Some(axum::Json(body)),
        )
        .await;
        assert!(
            matches!(&refused, Err(crate::error::ServerError::Conflict(why)) if why.contains(said)),
            "{id}: {refused:?}"
        );
        let now = db.get_memory_detail(id).await.unwrap().unwrap();
        assert!(!now.confirmed, "{id}");
    }
}

async fn following(db: &MemoryDB) -> wenlan_core::db::ai_memory_import::Following {
    db.ai_memory_following().await.unwrap()
}

async fn told(
    state: &crate::state::SharedState,
) -> Option<wenlan_types::ai_memory_import::AiMemoryNotice> {
    handle_told(axum::extract::State(state.clone()))
        .await
        .unwrap()
        .0
        .notice
}

/// Two notes from Claude Code and one from Codex that the Judge keeps.
fn notes_from_both_tools() -> Vec<FoundMemory> {
    let mut found = lore_notes(MemoryTool::ClaudeCode, 2);
    found.extend(lore_notes(MemoryTool::Codex, 1).into_iter().map(|mut m| {
        m.text = m.text.replace("Lore rule", "Lore codex rule");
        m
    }));
    found
}

/// Nobody decided, background AI has a model and a tool keeps notes here:
/// following starts by itself, with no Start step. With no notes nothing
/// starts. After the first read brings something in the person is told
/// once: the first surface that asks gets the notice, every later one gets
/// none.
#[tokio::test]
async fn ux_mem_9_following_starts_by_itself_and_the_person_is_told_once_across_surfaces() {
    use wenlan_core::db::ai_memory_import::Following;
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let state = state_with(&db);
    assert_eq!(following(&db).await, Following::Undecided);

    assert!(
        !start_by_itself(&db, &seen(Vec::new())).await.unwrap(),
        "no tool keeps notes here: nothing starts"
    );
    assert_eq!(following(&db).await, Following::Undecided);

    assert!(start_by_itself(&db, &seen(notes_from_both_tools()))
        .await
        .unwrap());
    let record = db.ai_memory_import().await.unwrap().expect("on by itself");
    assert_eq!(record.version, LEDGER_VERSION);
    assert!(
        !start_by_itself(&db, &seen(notes_from_both_tools()))
            .await
            .unwrap(),
        "already on: nothing to start"
    );
    assert_eq!(
        told(&state).await,
        None,
        "nothing came in yet: nothing is told"
    );

    follow(
        &db,
        Some(Judge::new(false).as_ref()),
        &keep(&db),
        seen(notes_from_both_tools()),
    )
    .await
    .unwrap();

    // The status shows what is still to tell, without marking it told.
    let status = handle_status(axum::extract::State(state.clone()))
        .await
        .unwrap()
        .0;
    let waiting = status
        .notice
        .expect("something came in and nobody was told");
    assert_eq!(waiting.memories, 3);
    assert_eq!(waiting.tools, vec!["Claude Code", "Codex"]);
    assert!(
        waiting.text.starts_with(
            "Wenlan now shares what your AI tools remember. 3 memories came in from Claude Code and Codex"
        ),
        "{}",
        waiting.text
    );
    assert!(
        waiting
            .text
            .ends_with("Every AI tool you use can now use them. Passwords stay out. Nothing is shared with a team."),
        "{}",
        waiting.text
    );
    assert_eq!(
        waiting.how,
        "To take them back or turn this off, run `wenlan sources ai-memory`."
    );

    // The first surface that asks tells; the second stays silent.
    let first = told(&state).await.expect("the first surface tells");
    assert_eq!(first.memories, 3);
    assert_eq!(told(&state).await, None, "the second surface is silent");
    let status = handle_status(axum::extract::State(state.clone()))
        .await
        .unwrap()
        .0;
    assert_eq!(status.notice, None);
    assert!(status.import.is_some());
    assert!(!status.off);
}

/// A first read that kept nothing tells nothing and marks nothing, so the
/// person is still told when something does come in.
#[tokio::test]
async fn ux_mem_9_nothing_is_told_when_nothing_came_in() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let state = state_with(&db);
    let habit = vec![memory_in(
        "b.md",
        "zsh quoting makes the check pass when it should fail.",
    )];
    assert!(start_by_itself(&db, &seen(habit.clone())).await.unwrap());
    let pass = follow(
        &db,
        Some(Judge::new(false).as_ref()),
        &keep(&db),
        seen(habit),
    )
    .await
    .unwrap();
    assert_eq!(pass.counts.added, 0);
    let status = handle_status(axum::extract::State(state.clone()))
        .await
        .unwrap()
        .0;
    assert_eq!(status.notice, None);
    assert_eq!(told(&state).await, None);
    assert!(
        !db.ai_memory_told().await.unwrap(),
        "nothing was marked told"
    );

    follow(
        &db,
        Some(Judge::new(false).as_ref()),
        &keep(&db),
        seen(lore_notes(MemoryTool::Codex, 1)),
    )
    .await
    .unwrap();
    let notice = told(&state).await.expect("told once something came in");
    assert!(
        notice
            .text
            .contains("1 memory came in from Codex. Every AI tool you use can now use them."),
        "{}",
        notice.text
    );
}

/// The person turning it off is remembered: it never restarts by itself,
/// an AI tool can neither turn it back on nor turn it off, and the person
/// turning it on works again. Off before it ever started is remembered too.
#[tokio::test]
async fn ux_mem_9_turned_off_never_restarts_by_itself_and_only_the_person_turns_it_on_again() {
    use wenlan_core::db::ai_memory_import::Following;
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let state = state_with(&db);
    let model = Judge::new(false);
    assert!(start_by_itself(&db, &seen(notes_from_both_tools()))
        .await
        .unwrap());
    follow(
        &db,
        Some(model.as_ref()),
        &keep(&db),
        seen(notes_from_both_tools()),
    )
    .await
    .unwrap();

    // An AI tool cannot turn it off or take things back.
    let refused = handle_undo(
        axum::extract::State(state.clone()),
        as_ai_tool(),
        None,
        axum::extract::Query(UndoQuery::default()),
    )
    .await;
    assert!(
        matches!(&refused, Err(crate::error::ServerError::ValidationError(m)) if m.starts_with("Only the person turns following AI tools' memory on or off")),
        "{refused:?}"
    );
    assert!(matches!(following(&db).await, Following::On(_)));

    let undone = handle_undo(
        axum::extract::State(state.clone()),
        as_person(),
        None,
        axum::extract::Query(UndoQuery::default()),
    )
    .await
    .unwrap()
    .0;
    assert!(undone.undone.is_some());
    assert_eq!(following(&db).await, Following::Off);
    assert!(db.ai_memory_brought_in().await.unwrap().is_empty());
    let status = handle_status(axum::extract::State(state.clone()))
        .await
        .unwrap()
        .0;
    assert!(status.off && status.import.is_none() && status.notice.is_none());

    // Never by itself again: not at the next background look, not later.
    assert!(!start_by_itself(&db, &seen(notes_from_both_tools()))
        .await
        .unwrap());
    let pass = follow_in_background(&db, model.as_ref(), &keep(&db))
        .await
        .unwrap();
    assert_eq!(pass, None);
    assert_eq!(following(&db).await, Following::Off);
    assert_eq!(told(&state).await, None, "off: nothing to tell");

    // An AI tool cannot turn it back on.
    let refused = handle_run(axum::extract::State(state.clone()), as_ai_tool()).await;
    assert!(
        matches!(&refused, Err(crate::error::ServerError::ValidationError(m)) if m.starts_with("Only the person turns following AI tools' memory on or off")),
        "{refused:?}"
    );
    assert_eq!(following(&db).await, Following::Off);

    // The person's Turn on (what `handle_run` runs after its check).
    start(&db).await.unwrap();
    assert!(matches!(following(&db).await, Following::On(_)));
    follow(
        &db,
        Some(model.as_ref()),
        &keep_from(&db, 10),
        seen(notes_from_both_tools()),
    )
    .await
    .unwrap();
    assert_eq!(db.ai_memory_brought_in().await.unwrap().len(), 2);

    // Turned off before it ever started: remembered just the same.
    let other = tempfile::tempdir().unwrap();
    let fresh = Arc::new(db_with_a_point(other.path()).await);
    let undone = handle_undo(
        axum::extract::State(state_with(&fresh)),
        as_person(),
        None,
        axum::extract::Query(UndoQuery::default()),
    )
    .await
    .unwrap()
    .0;
    assert!(undone.undone.is_none());
    assert_eq!(following(&fresh).await, Following::Off);
    assert!(!start_by_itself(&fresh, &seen(notes_from_both_tools()))
        .await
        .unwrap());
}

/// With no background AI ready nothing starts and nothing is said: the
/// scheduler has no model to call the pass with, the status says it is not
/// ready and holds no notice, and nobody's decision is recorded.
#[tokio::test]
async fn ux_mem_9_without_background_ai_nothing_starts_and_nothing_is_said() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    use wenlan_core::db::ai_memory_import::Following;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let state = state_with(&db);
    assert!(
        crate::things_intake::models(&state).await.is_none(),
        "no model: the background look never reaches the pass"
    );
    assert!(!wenlan_core::ai_memory_import::starts_by_itself(
        true, false, 3
    ));
    let status = handle_status(axum::extract::State(state.clone()))
        .await
        .unwrap()
        .0;
    assert!(!status.ready && !status.off);
    assert!(status.import.is_none() && status.notice.is_none());
    assert_eq!(told(&state).await, None);
    assert_eq!(following(&db).await, Following::Undecided);
}

#[tokio::test]
async fn ux_mem_9_grouping_model_alone_is_ready() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let scratch = crate::skill_grow::tests::Scratch::new(true).await;
    wenlan_core::config::save_config_with_background_ai(
        &wenlan_core::config::Config {
            synthesis_source: Some("anthropic".into()),
            everyday_source: Some("on_device".into()),
            ..Default::default()
        },
        true,
    )
    .unwrap();
    {
        let mut state = scratch.shared.write().await;
        state.api_llm = Some(Judge::new(false));
        state.llm = None;
    }
    assert!(crate::things_intake::models(&scratch.shared)
        .await
        .is_none());
    assert!(crate::things_intake::group_model(&scratch.shared)
        .await
        .is_some());
    let status = handle_status(axum::extract::State(scratch.shared.clone()))
        .await
        .unwrap()
        .0;
    assert!(status.ready);
    assert!(wenlan_core::ai_memory_import::starts_by_itself(
        true, true, 3
    ));
}

// ---- UX-MEM-7: the person's own search finds held memories --------------

async fn search_as(
    state: crate::state::SharedState,
    body: &str,
    person: bool,
    agent: Option<&str>,
) -> serde_json::Value {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/search")
        .header("content-type", "application/json");
    if person {
        request = request
            .header(
                wenlan_types::requests::CALLER_HEADER,
                wenlan_types::requests::PERSON_CALLER_VALUE,
            )
            .header(
                wenlan_types::requests::PERSON_KEY_HEADER,
                crate::person_key::test_key(),
            );
    }
    if let Some(agent) = agent {
        request = request.header("x-agent-name", agent);
    }
    use tower::ServiceExt;
    let response = crate::router::build_router(state)
        .oneshot(
            request
                .body(axum::body::Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn hit<'a>(answer: &'a serde_json::Value, id: &str) -> Option<&'a serde_json::Value> {
    answer["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["source_id"] == id)
}

/// The person's own search finds a held memory and says why it is held;
/// an AI tool's search, recall and the held-only list keep to their sides.
#[tokio::test]
async fn ux_mem_7_the_persons_search_finds_held_memories_and_ai_tools_never_do() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "mem_queue_note".into(),
        title: "Queue".into(),
        content: "The merge queue runs the full checks before releases land.".into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some("fact".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    db.hold_memory(
        "mem_release",
        "Codex remembers it differently: manual releases",
        100,
    )
    .await
    .unwrap();
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }));
    for body in [
        r#"{"query":"merge queue releases"}"#,
        r#"{"query":"merge queue releases","source_filter":"memory"}"#,
    ] {
        let mine = search_as(state.clone(), body, true, None).await;
        let held = hit(&mine, "mem_release").expect("the person finds the held memory");
        assert_eq!(
            held["on_hold"],
            "Codex remembers it differently: manual releases"
        );
        assert!(hit(&mine, "mem_queue_note")
            .unwrap()
            .get("on_hold")
            .is_none());

        let tools = search_as(state.clone(), body, false, Some("codex")).await;
        assert!(
            hit(&tools, "mem_release").is_none(),
            "an AI tool never gets it"
        );
        assert!(hit(&tools, "mem_queue_note").is_some());
        let unnamed = search_as(state.clone(), body, false, None).await;
        assert!(hit(&unnamed, "mem_release").is_none());
        // Naming an AI tool outweighs the person's mark.
        let both = search_as(state.clone(), body, true, Some("codex")).await;
        assert!(hit(&both, "mem_release").is_none());
    }

    // A full page of normal matches (more than `limit`, the default 10)
    // still shows the held memory, after the page and below every normal
    // result; no AI tool and no unnamed caller gets it.
    db.upsert_documents(
        (0..12)
            .map(|i| wenlan_core::sources::RawDocument {
                source: "memory".into(),
                source_id: format!("mem_queue_{i}"),
                title: format!("Queue {i}"),
                content: format!("Merge queue releases note {i}: the queue batches releases."),
                last_modified: chrono::Utc::now().timestamp(),
                memory_type: Some("fact".into()),
                ..Default::default()
            })
            .collect(),
    )
    .await
    .unwrap();
    for body in [
        r#"{"query":"merge queue releases"}"#,
        r#"{"query":"merge queue releases","source_filter":"memory"}"#,
        r#"{"query":"merge queue releases","limit":1}"#,
    ] {
        let limit = if body.contains("\"limit\":1") { 1 } else { 10 };
        let mine = search_as(state.clone(), body, true, None).await;
        let all = mine["results"].as_array().unwrap();
        let normal = all.iter().filter(|r| r.get("on_hold").is_none()).count();
        assert_eq!(normal, limit, "a full page of normal results: {all:?}");
        assert_eq!(all.len(), limit + 1, "the held one comes in addition");
        let held_at = all
            .iter()
            .position(|r| r["source_id"] == "mem_release")
            .expect("the person sees the held memory with a full page");
        assert_eq!(
            all[held_at]["on_hold"],
            "Codex remembers it differently: manual releases"
        );
        let held_score = all[held_at]["score"].as_f64().unwrap();
        for (i, normal) in all
            .iter()
            .enumerate()
            .filter(|(_, r)| r.get("on_hold").is_none())
        {
            assert!(i < held_at, "held after every normal result: {all:?}");
            assert!(
                normal["score"].as_f64().unwrap() > held_score,
                "held scores below every normal result: {all:?}"
            );
        }
        for (person, agent) in [(false, Some("codex")), (false, None), (true, Some("codex"))] {
            let other = search_as(state.clone(), body, person, agent).await;
            let other = other["results"].as_array().unwrap();
            assert!(
                other
                    .iter()
                    .all(|r| r["source_id"] != "mem_release" && r.get("on_hold").is_none()),
                "{agent:?} never gets a held memory: {other:?}"
            );
            assert_eq!(other.len(), limit);
        }
    }

    let recall = db
        .search_memory(
            "merge queue releases",
            10,
            None,
            &ReadScope::Global,
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap();
    assert!(!recall.iter().any(|r| r.source_id == "mem_release"));

    let held_only = crate::memory_routes::handle_list_memories(
        axum::extract::State(state),
        crate::space_header::SpaceHeader(None),
        axum::http::HeaderMap::new(),
        axum::Json(wenlan_types::requests::ListMemoriesRequest {
            memory_type: None,
            space: None,
            limit: 20,
            confirmed: None,
            held: true,
            noted_by: None,
            project: None,
            topic: None,
        }),
    )
    .await
    .unwrap()
    .0
    .memories;
    assert_eq!(
        held_only
            .iter()
            .map(|m| m.source_id.as_str())
            .collect::<Vec<_>>(),
        vec!["mem_release"]
    );
}

/// A held memory's own text, as its detail searches for related ones, and
/// any query with FTS5 syntax in it: the person's search answers, and a
/// held memory is still found by its words (backticks, quotes, `*`, `-`,
/// `:`, parentheses and CJK).
#[tokio::test]
async fn ux_mem_7_a_query_with_search_syntax_still_finds_held_memories() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    let code = "Run `cargo test -p wenlan` (all of it) before the merge queue: \"no\" skips*.";
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "mem_code".into(),
        title: "Checks".into(),
        content: code.into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some("fact".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    for id in ["mem_release", "mem_code"] {
        db.hold_memory(id, "Codex remembers it differently", 100)
            .await
            .unwrap();
    }
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }));
    let ask = |query: &str| serde_json::json!({ "query": query }).to_string();
    let mine = search_as(state.clone(), &ask(code), true, None).await;
    assert!(
        hit(&mine, "mem_code").is_some(),
        "its own text finds it: {mine}"
    );
    for query in [
        "`merge` queue",
        "\"merge queue\"",
        "merge* queue",
        "-merge queue",
        "merge: queue",
        "(merge) queue",
        "merge queue's `releases`",
    ] {
        let mine = search_as(state.clone(), &ask(query), true, None).await;
        assert!(hit(&mine, "mem_release").is_some(), "{query}: {mine}");
    }
    for query in ["合併 佇列", "`", "\"", "( )", "合併 `佇列`"] {
        search_as(state.clone(), &ask(query), true, None).await;
    }
}

/// Held matches are bounded by the same `limit` as the page: with two held
/// matches and `limit` 1 the person gets one normal and one held result, and
/// with room for both they get both.
#[tokio::test]
async fn ux_mem_7_held_matches_are_at_most_limit() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(db_with_a_point(dir.path()).await);
    db.upsert_documents(
        [
            (
                "mem_release_two",
                "Releases go out through the merge queue on Fridays.",
            ),
            (
                "mem_queue_note",
                "The merge queue runs the full checks before releases land.",
            ),
            (
                "mem_queue_more",
                "Merge queue releases batch several pull requests.",
            ),
        ]
        .into_iter()
        .map(|(id, content)| wenlan_core::sources::RawDocument {
            source: "memory".into(),
            source_id: id.into(),
            title: "Releases".into(),
            content: content.into(),
            last_modified: chrono::Utc::now().timestamp(),
            memory_type: Some("fact".into()),
            ..Default::default()
        })
        .collect(),
    )
    .await
    .unwrap();
    for id in ["mem_release", "mem_release_two"] {
        db.hold_memory(id, "Codex remembers it differently", 100)
            .await
            .unwrap();
    }
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }));
    for (body, limit, held_expected) in [
        (r#"{"query":"merge queue releases","limit":1}"#, 1, 1),
        (r#"{"query":"merge queue releases","limit":10}"#, 10, 2),
    ] {
        let mine = search_as(state.clone(), body, true, None).await;
        let all = mine["results"].as_array().unwrap();
        let held = all.iter().filter(|r| r.get("on_hold").is_some()).count();
        let normal = all.len() - held;
        assert_eq!(held, held_expected, "limit {limit}: {all:?}");
        assert!(held <= limit, "never more than `limit` held: {all:?}");
        assert_eq!(normal, limit.min(2), "limit {limit}: {all:?}");
    }
}

// ---- Corrections and dated details (real-notes proof, run 2) ------------

/// A model that reads the rules in the prompts: without the rule that a
/// correction states what holds now, it calls a "no longer… now…" line
/// expiring, and without the rule on time-bound details it calls a dated
/// line expiring, as the real judge did; with them it keeps the fact the
/// line states now. The match step calls a correction a conflict with the
/// older point only when its prompt says so.
struct RuleJudge {
    prompts: Mutex<Vec<(String, String)>>,
}

const CORRECTION: &str =
    "Releases no longer go out only through the merge queue; now they are cut by hand.";
const DATED: &str =
    "Lore (1,200 stars, release v0.4.2, VERIFIED 2026-11-02) must check the license before borrowing outside code.";

#[async_trait]
impl LlmProvider for RuleJudge {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        let label = request.label.clone().unwrap_or_default();
        let prompt = request.user_prompt.clone();
        self.prompts
            .lock()
            .unwrap()
            .push((label.clone(), prompt.clone()));
        let mut answers = Vec::new();
        match label.as_str() {
            "ai_memory_keep" => {
                let corrections = prompt.contains("it does not expire for saying \"now\"");
                let dated = prompt.contains(
                    "A lasting fact does not expire because the memory also carries time-bound details",
                );
                for (m, text) in lines_with_prefix(&prompt, "M") {
                    let expires = if text.contains("no longer") {
                        !corrections
                    } else if text.contains("stars") {
                        !dated
                    } else {
                        false
                    };
                    answers.push(format!(
                        r#"{{"m": "{m}", "useful": true, "tool": false, "expires": {expires}, "others": false, "id": false, "alone": true, "personal": false}}"#
                    ));
                }
            }
            "ai_memory_match" => {
                let rule = prompt.contains("updates or corrects an earlier fact")
                    && prompt.contains("answer \"conflict\" and name that one, never \"new\"");
                for (m, text) in lines_with_prefix(&prompt, "M") {
                    let older = prompt.lines().find_map(|l| {
                        let l = l.trim_start();
                        let (label, rest) = l.split_once(' ')?;
                        (label.starts_with(&format!("{m}K"))
                            && rest.contains("Releases go out only through the merge queue."))
                        .then(|| label.to_string())
                    });
                    answers.push(match older {
                        Some(with)
                            if rule
                                && text
                                    .contains("no longer go out only through the merge queue") =>
                        {
                            conflict_answer(&prompt, &m, text, &with)
                        }
                        _ => format!(r#"{{"m": "{m}", "verdict": "new"}}"#),
                    });
                }
            }
            _ => return Err(LlmError::NotAvailable),
        }
        Ok(format!(r#"{{"answers": [{}]}}"#, answers.join(",")))
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "rule-judge"
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
}

/// A tool's "X no longer happens; now Y" note is kept and puts the older
/// point on hold, so it is no longer handed out; a dated note is kept for its
/// lasting fact. Both were dropped as "not knowledge" before. Both are kept in
/// the tool's own words.
#[tokio::test]
async fn a_correction_holds_the_older_point_and_a_dated_note_is_kept() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let model = RuleJudge {
        prompts: Mutex::new(Vec::new()),
    };
    let keep = keep(&db);
    let pass = follow(
        &db,
        Some(&model),
        &keep,
        seen(vec![
            memory_in("a.md", CORRECTION),
            memory_in("b.md", DATED),
        ]),
    )
    .await
    .unwrap();
    let c = &pass.counts;
    assert_eq!(c.read, 2, "{c:?}");
    assert_eq!(
        c.not_knowledge, 0,
        "neither is lost as not knowledge: {c:?}"
    );
    assert_eq!(c.conflicts, 1, "{c:?}");
    assert_eq!(c.added, 1, "{c:?}");

    // The correction holds the older point, quoting the tool's own words.
    let older = db.get_memory_detail("mem_release").await.unwrap().unwrap();
    assert_eq!(
        older.on_hold.as_deref(),
        Some(format!("Claude Code remembers it differently: {CORRECTION}").as_str())
    );
    // The dated note is written in its own words, and nothing else is.
    let written = keep.2.lock().unwrap().clone();
    assert_eq!(
        written
            .iter()
            .map(|w| w.content.as_str())
            .collect::<Vec<_>>(),
        vec![DATED]
    );
    // The same note is not asked about again.
    let asked = model.prompts.lock().unwrap().len();
    follow(
        &db,
        Some(&model),
        &keep,
        seen(vec![
            memory_in("a.md", CORRECTION),
            memory_in("b.md", DATED),
        ]),
    )
    .await
    .unwrap();
    assert_eq!(model.prompts.lock().unwrap().len(), asked, "decided once");
}

/// A tool's notes are the person's own: a repository tied to a Space shared
/// with a team does not carry them into that Space. The fact is kept, unsorted.
#[tokio::test]
async fn a_fact_from_a_repository_tied_to_a_team_space_stays_personal() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(
        MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
            .await
            .unwrap(),
    );
    db.create_space("team", None, false).await.unwrap();
    db.create_space("orchard", None, false).await.unwrap();
    let settings = crate::things_intake::tests::share_with_team(dir.path(), &["team"]);
    let team_repo = dir.path().join("team-repo");
    let own_repo = dir.path().join("own-repo");
    std::fs::create_dir_all(&team_repo).unwrap();
    std::fs::create_dir_all(&own_repo).unwrap();
    let mapping = dir.path().join("spaces.toml");
    std::fs::write(
        &mapping,
        format!(
            "[[mapping]]\nprefix = {:?}\nspace = \"team\"\n\n[[mapping]]\nprefix = {:?}\nspace = \"orchard\"\n",
            team_repo.to_string_lossy(),
            own_repo.to_string_lossy()
        ),
    )
    .unwrap();
    let facts = wenlan_core::db::derived_space::SpaceFacts::read(
        &settings,
        &dir.path().join("bindings.json"),
        Some(&mapping),
        Some(dir.path()),
    );
    on(&db).await;
    let mut in_team = memory_in("a.md", "Lore deploys need Node 22 or newer.");
    in_team.cwd = Some(team_repo);
    let mut in_own = memory_in(
        "b.md",
        "Lore requires checking licenses before borrowing outside code.",
    );
    in_own.cwd = Some(own_repo);
    let writer = keep(&db);
    let model = Judge::new(false);
    let pass = follow_with_facts(
        &db,
        Some(model.as_ref()),
        &writer,
        seen(vec![in_team, in_own]),
        &facts,
    )
    .await
    .unwrap();
    assert_eq!(pass.counts.added, 2);
    let written = writer.2.lock().unwrap();
    let space_of = |text: &str| {
        written
            .iter()
            .find(|w| w.content.contains(text))
            .map(|w| w.space.clone())
            .unwrap()
    };
    assert_eq!(space_of("Node 22"), WriteSpaceTarget::Uncategorized);
    assert_eq!(
        space_of("licenses"),
        WriteSpaceTarget::Named("orchard".into())
    );
}

#[tokio::test]
async fn old_rule_holds_are_rejudged() {
    let _one = ONE_AT_A_TIME.lock().await;
    // Unrelated, agreeing, and a real disagreement, each in its own library.
    let pairs = [
        (
            "The repository is licensed under AGPL-3.0.",
            "The MCP server moved into its own crate, wenlan-mcp, last week.",
        ),
        (
            "Rerank uses bge-reranker-v2-m3 with a pool of 10.",
            "Rerank uses bge-reranker-v2-m3 with a pool of 10; measured +4 nDCG.",
        ),
        (
            "The desktop app is tray-first; no main window.",
            "We moved to a full Tauri window as the main surface; the tray-first plan is dropped.",
        ),
    ];
    for (n, (point, note)) in pairs.into_iter().enumerate() {
        let dir = tempfile::tempdir().unwrap();
        let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
            .await
            .unwrap();
        on(&db).await;
        db.upsert_documents(vec![wenlan_core::sources::RawDocument {
            source: "memory".into(),
            source_id: "held".into(),
            title: point.into(),
            content: point.into(),
            last_modified: 1,
            ..Default::default()
        }])
        .await
        .unwrap();
        let item = memory(note);
        db.hold_memory("held", &item.tool.conflict_reason(Some(note)), 1)
            .await
            .unwrap();
        let key = gates::memory_key(&item);
        db.set_ai_memory_decided(
            &key,
            &item.path.to_string_lossy(),
            &Decided::Conflict {
                held: Some("held".into()),
                rule: 0,
            },
        )
        .await
        .unwrap();
        let writer = keep(&db);
        follow(
            &db,
            Some(Judge::new(false).as_ref()),
            &writer,
            seen(vec![item]),
        )
        .await
        .unwrap();
        let on_hold = db.get_memory_detail("held").await.unwrap().unwrap().on_hold;
        let ledger = db.ai_memory_ledger().await.unwrap();
        let decided = &ledger.iter().find(|r| r.key == key).unwrap().decided;
        match n {
            0 => {
                assert!(on_hold.is_none());
                assert!(writer.2.lock().unwrap().iter().any(|r| r.content == note));
            }
            1 => {
                assert!(on_hold.is_none());
                assert!(
                    matches!(decided, Decided::Same { id } if id == "held"),
                    "{decided:?}"
                );
            }
            _ => {
                assert!(on_hold.unwrap().contains(note));
                assert!(
                    matches!(decided, Decided::Conflict { held: Some(id), rule } if id == "held" && *rule == wenlan_core::db::ai_memory_import::HOLD_RULE)
                );
            }
        }
    }
}

#[tokio::test]
async fn old_hold_is_restored_if_no_model_can_decide() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let item = memory("The release process is a manual decision.");
    let key = gates::memory_key(&item);
    let reason = item.tool.conflict_reason(Some(&item.text));
    db.hold_memory("mem_release", &reason, 100).await.unwrap();
    db.set_ai_memory_decided(
        &key,
        "old.md",
        &Decided::Conflict {
            held: Some("mem_release".into()),
            rule: 0,
        },
    )
    .await
    .unwrap();
    let original = db.ai_memory_ledger().await.unwrap();
    follow(&db, None, &keep(&db), seen(vec![item]))
        .await
        .unwrap();
    assert_eq!(db.ai_memory_ledger().await.unwrap(), original);
    assert_eq!(
        db.get_memory_detail("mem_release")
            .await
            .unwrap()
            .unwrap()
            .on_hold
            .as_deref(),
        Some(reason.as_str())
    );
    // A model whose every call fails (an expired sign-in): the hold is not
    // lifted at all and waits for a pass in which the model answers.
    struct SignedOut;
    #[async_trait]
    impl LlmProvider for SignedOut {
        async fn generate(&self, _: LlmRequest) -> Result<String, LlmError> {
            Err(LlmError::NotAvailable)
        }
        fn is_available(&self) -> bool {
            true
        }
        fn name(&self) -> &str {
            "signed out"
        }
        fn backend(&self) -> LlmBackend {
            LlmBackend::Api
        }
    }
    let before = db.get_memory_detail("mem_release").await.unwrap().unwrap();
    follow(
        &db,
        Some(&SignedOut),
        &keep(&db),
        seen(vec![memory("The release process is a manual decision.")]),
    )
    .await
    .unwrap();
    let after = db.get_memory_detail("mem_release").await.unwrap().unwrap();
    assert_eq!(after.version, before.version);
    assert_eq!(db.ai_memory_ledger().await.unwrap(), original);
    // A model that answers but reaches no verdict: the hold comes back,
    // marked as judged once.
    let down = Judge::new(true);
    follow(
        &db,
        Some(down.as_ref()),
        &keep(&db),
        seen(vec![memory("The release process is a manual decision.")]),
    )
    .await
    .unwrap();
    let held = db.get_memory_detail("mem_release").await.unwrap().unwrap();
    assert_eq!(held.on_hold.as_deref(), Some(reason.as_str()));
    assert_eq!(
        db.ai_memory_ledger().await.unwrap()[0].decided,
        Decided::Conflict {
            held: Some("mem_release".into()),
            rule: wenlan_core::db::ai_memory_import::HOLD_RULE,
        }
    );
}

/// Background AI turned off after a look took its model: following does
/// not start by itself, and a pass that is due does not run.
#[tokio::test]
async fn following_neither_starts_nor_runs_once_background_ai_is_off() {
    use wenlan_core::db::ai_memory_import::Following;
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let scratch = crate::skill_grow::tests::Scratch::new(true).await;
    // A note an AI tool keeps on this computer, in the scratch home only.
    let codex = scratch.home.join(".codex");
    std::fs::create_dir_all(codex.join("memories")).unwrap();
    std::fs::write(
        codex.join("memories").join("lore.md"),
        "Lore rule: releases go out only through the merge queue.\n",
    )
    .unwrap();
    let tools = [
        ("CODEX_HOME", Some(codex.clone())),
        ("CLAUDE_CONFIG_DIR", Some(scratch.home.join(".claude"))),
    ];
    let before: Vec<_> = tools
        .iter()
        .map(|(name, _)| (*name, std::env::var_os(name)))
        .collect();
    for (name, value) in &tools {
        std::env::set_var(name, value.as_ref().unwrap());
    }
    wenlan_core::config::save_config_with_background_ai(&wenlan_core::config::load_config(), false)
        .unwrap();
    let db = &scratch.db;
    let model = Judge::new(false);
    let pass = follow_in_background(db, model.as_ref(), &keep(db)).await;
    let undecided = following(db).await;

    start(db).await.unwrap();
    let mut record = db.ai_memory_import().await.unwrap().expect("on");
    record.last_at = 0;
    db.record_ai_memory_import(&record).await.unwrap();
    let due = follow_in_background(db, model.as_ref(), &keep(db)).await;
    for (name, value) in before {
        match value {
            Some(value) => std::env::set_var(name, value),
            None => std::env::remove_var(name),
        }
    }
    assert_eq!(pass.unwrap(), None);
    assert_eq!(undecided, Following::Undecided, "nothing started by itself");
    assert_eq!(due.unwrap(), None, "a due pass does not run");
}

/// Background AI turned off after the model answered a pass's first
/// question: the old holds it then refused to judge again keep their retry.
#[tokio::test]
async fn old_holds_refused_once_background_ai_is_off_wait_for_a_later_pass() {
    /// Answers its first call, then refuses as a background model does once
    /// background AI is off, and from then on reads as unavailable.
    #[derive(Default)]
    struct OffAfterOne(std::sync::atomic::AtomicUsize);
    #[async_trait]
    impl LlmProvider for OffAfterOne {
        async fn generate(&self, _: LlmRequest) -> Result<String, LlmError> {
            match self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                0 => Ok("{}".into()),
                _ => Err(LlmError::BackgroundAiOff),
            }
        }
        fn is_available(&self) -> bool {
            self.0.load(std::sync::atomic::Ordering::SeqCst) == 0
        }
        fn name(&self) -> &str {
            "off after one"
        }
        fn backend(&self) -> LlmBackend {
            LlmBackend::Api
        }
    }
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let item = memory("The release process is a manual decision.");
    let key = gates::memory_key(&item);
    let reason = item.tool.conflict_reason(Some(&item.text));
    db.hold_memory("mem_release", &reason, 100).await.unwrap();
    db.set_ai_memory_decided(
        &key,
        "old.md",
        &Decided::Conflict {
            held: Some("mem_release".into()),
            rule: 0,
        },
    )
    .await
    .unwrap();
    let original = db.ai_memory_ledger().await.unwrap();
    let model = OffAfterOne::default();
    follow(&db, Some(&model), &keep(&db), seen(vec![item]))
        .await
        .unwrap();
    assert!(model.0.load(std::sync::atomic::Ordering::SeqCst) >= 2);
    assert_eq!(db.ai_memory_ledger().await.unwrap(), original);
}

/// Background AI turned off during a pass and back on before it ends: the old
/// holds whose calls were refused still keep their retry.
#[tokio::test]
async fn old_holds_refused_while_background_ai_was_briefly_off_keep_their_retry() {
    /// Answers its first call, refuses the rest, and reads as available again.
    #[derive(Default)]
    struct OffThenOn(std::sync::atomic::AtomicUsize);
    #[async_trait]
    impl LlmProvider for OffThenOn {
        async fn generate(&self, _: LlmRequest) -> Result<String, LlmError> {
            match self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                0 => Ok("{}".into()),
                _ => Err(LlmError::BackgroundAiOff),
            }
        }
        fn is_available(&self) -> bool {
            true
        }
        fn name(&self) -> &str {
            "off then on"
        }
        fn backend(&self) -> LlmBackend {
            LlmBackend::Api
        }
    }
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    on(&db).await;
    let item = memory("The release process is a manual decision.");
    let key = gates::memory_key(&item);
    let reason = item.tool.conflict_reason(Some(&item.text));
    db.hold_memory("mem_release", &reason, 100).await.unwrap();
    db.set_ai_memory_decided(
        &key,
        "old.md",
        &Decided::Conflict {
            held: Some("mem_release".into()),
            rule: 0,
        },
    )
    .await
    .unwrap();
    let original = db.ai_memory_ledger().await.unwrap();
    let model = OffThenOn::default();
    follow(&db, Some(&model), &keep(&db), seen(vec![item]))
        .await
        .unwrap();
    assert!(model.0.load(std::sync::atomic::Ordering::SeqCst) >= 2);
    assert_eq!(db.ai_memory_ledger().await.unwrap(), original);
}

/// With no background AI the conversation the person is in answers the same
/// questions: a secret never reaches it, no page text does either, and one
/// that goes away leaves what it did not decide for the next.
#[tokio::test]
async fn ux_mem_14_a_conversation_reads_the_notes_with_no_background_ai() {
    use crate::ai_memory_session::{unread, NOTES};
    use crate::conversation_model::{ConversationModel, Next};
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use wenlan_types::ai_memory_import::AiMemoryAnswer;

    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db_with_a_point(dir.path()).await;
    let keep = keep(&db);
    on(&db).await;
    assert_eq!(unread(&db, &seen(found()), &[]).await.unwrap(), 3);
    assert_eq!(
        unread(&db, &seen(found()), &["claude-code".into()])
            .await
            .unwrap(),
        0,
        "a tool the person stopped is not read"
    );

    // Nobody answers: nothing is decided on a guess.
    let gone = ConversationModel::new(&NOTES, Duration::from_millis(20));
    let pass = follow(&db, Some(&gone), &keep, seen(found()))
        .await
        .unwrap();
    assert_eq!((pass.counts.added, pass.counts.undecided), (0, 3));
    assert_eq!(unread(&db, &seen(found()), &[]).await.unwrap(), 3);
    assert_eq!(
        pass.waiting_by_tool,
        [("claude-code".to_string(), 3)],
        "what it left is not called read"
    );

    // Taken back while a question is open: it is withdrawn, and no other asked.
    let stopped = ConversationModel::new(&NOTES, Duration::from_secs(30));
    let (pass, ()) = tokio::join!(follow(&db, Some(&stopped), &keep, seen(found())), async {
        while NOTES.question().is_none() {
            tokio::task::yield_now().await;
        }
        NOTES.end();
        assert_eq!(NOTES.question(), None);
    });
    assert_eq!(pass.unwrap().counts.added, 0);

    let judge = Judge::new(false);
    let conversation = ConversationModel::new(&NOTES, Duration::from_secs(30));
    NOTES.running.store(true, Ordering::SeqCst);
    let pass = async {
        let pass = follow(&db, Some(&conversation), &keep, seen(found())).await;
        NOTES.running.store(false, Ordering::SeqCst);
        pass.unwrap()
    };
    let answers = async {
        for label in ["ai_memory_keep", "ai_memory_match"] {
            let Next::Question(question) = NOTES.next(Duration::from_secs(30)).await else {
                panic!("no question");
            };
            assert!(!question.text.contains("ghp_"), "a secret was shown");
            let stale = AiMemoryAnswer {
                id: "another".into(),
                text: "{}".into(),
            };
            assert!(
                NOTES.give(stale).is_err(),
                "only the open question is answered"
            );
            let text = judge
                .generate(LlmRequest {
                    system_prompt: None,
                    user_prompt: question.text,
                    max_tokens: 1,
                    temperature: 0.0,
                    label: Some(label.into()),
                    timeout_secs: None,
                })
                .await
                .unwrap();
            NOTES
                .give(AiMemoryAnswer {
                    id: question.id,
                    text,
                })
                .unwrap();
        }
    };
    let (pass, ()) = tokio::join!(pass, answers);
    assert_eq!((pass.counts.added, pass.counts.undecided), (1, 0));
    assert_eq!(unread(&db, &seen(found()), &[]).await.unwrap(), 0);
}

#[tokio::test]
async fn ux_mem_14_only_claude_code_and_codex_read_the_notes() {
    use crate::ai_memory_session::handle_next;
    use wenlan_types::ai_memory_import::{AiMemorySessionRequest, AiMemorySessionState};

    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    on(&db).await;
    db.undo_ai_memory_import().await.unwrap();
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(Arc::new(db)),
        ..Default::default()
    }));
    let call = |tool: &'static str, space: Option<&'static str>| {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("x-agent-name", tool.parse().unwrap());
        if let Some(space) = space {
            headers.insert(crate::space_header::HEADER_NAME, space.parse().unwrap());
        }
        handle_next(
            axum::extract::State(state.clone()),
            headers,
            axum::Json(AiMemorySessionRequest::default()),
        )
    };
    for (tool, space) in [
        ("cursor", None),
        ("codex@team.ana", None),
        ("codex", Some("wenlan")),
    ] {
        assert!(call(tool, space).await.is_err(), "{tool} {space:?}");
    }
    for tool in ["claude-code", "codex-mcp-client"] {
        let answer = call(tool, None).await.unwrap().0;
        assert_eq!(answer.state, AiMemorySessionState::Off, "{tool}");
    }
}
