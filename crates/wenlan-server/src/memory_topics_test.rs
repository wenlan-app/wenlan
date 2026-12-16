// SPDX-License-Identifier: Apache-2.0
use super::*;
use std::sync::Arc;
use wenlan_core::events::NoopEmitter;
use wenlan_core::llm_provider::{LlmBackend, LlmError, LlmRequest};
use wenlan_core::sources::RawDocument;

/// Puts every memory in its one topic, or is down.
struct OneTopic {
    down: bool,
    prompts: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl LlmProvider for OneTopic {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        if self.down {
            return Err(LlmError::InferenceFailed("signed out".into()));
        }
        self.prompts.lock().unwrap().push(request.user_prompt);
        Ok(if request.label.as_deref() == Some("memory_topics_list") {
            r#"[{"name":"Pumps"}]"#.into()
        } else {
            r#"{"1":1,"2":1,"3":1}"#.into()
        })
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "one-topic"
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
}

async fn add(db: &MemoryDB, id: &str, text: &str) {
    db.upsert_documents(vec![RawDocument {
        source: "memory".into(),
        source_id: id.into(),
        title: id.into(),
        content: text.into(),
        last_modified: 100,
        ..Default::default()
    }])
    .await
    .unwrap();
}

#[tokio::test]
async fn ux_mem_12_later_memories_join_the_topics_and_a_failed_sort_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    let (project, sorts) = (MemoryProject::NoProject, TopicSorts::default());
    let model = |down| OneTopic {
        down,
        prompts: Mutex::default(),
    };
    let found = || async {
        let mut projects = memories_by_project(&db, Vec::new()).await.unwrap();
        readable(projects.remove(&project).unwrap_or_default())
    };
    add(&db, "mem_a", "The pump runs at dawn").await;
    run(&db, &model(false), &sorts, &project, &found().await).await;
    let homes = db.memory_topic_homes().await.unwrap();
    assert_eq!(homes[&project]["mem_a"].as_deref(), Some("Pumps"));
    assert_eq!(sorts.of(&project), None);

    add(&db, "mem_b", "The spare pump is in the shed").await;
    add(&db, "mem_held", "The old pump is for sale").await;
    db.hold_memory("mem_held", "Codex remembers it differently", 1)
        .await
        .unwrap();
    let later = model(false);
    file_later_memories(&db, &later, &sorts).await.unwrap();
    let homes = db
        .memory_topic_homes()
        .await
        .unwrap()
        .remove(&project)
        .unwrap();
    assert_eq!(homes["mem_b"].as_deref(), Some("Pumps"));
    assert_eq!(homes.len(), 2);
    let prompts = later.prompts.lock().unwrap().join("\n");
    assert!(!prompts.contains("at dawn") && !prompts.contains("for sale"));

    // An answer that arrives after a newer sort does not bring old topics back.
    let late = [("mem_b".to_string(), Some("Old pumps".to_string()))].into();
    db.set_memory_topic_homes(&project, &late, false)
        .await
        .unwrap();

    run(&db, &model(true), &sorts, &project, &found().await).await;
    let problem = sorts.of(&project).unwrap().problem;
    assert_eq!(problem, Some(MemoryTopicProblem::NoAnswer));
    assert_eq!(db.memory_topic_homes().await.unwrap()[&project], homes);
}
