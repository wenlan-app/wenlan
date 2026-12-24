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
            let all: std::collections::HashMap<_, _> = (1..=40).map(|n| (n, 1)).collect();
            serde_json::to_string(&all).unwrap()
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
    add_in(db, None, id, text).await;
}

async fn add_in(db: &MemoryDB, space: Option<&str>, id: &str, text: &str) {
    db.upsert_documents(vec![RawDocument {
        source: "memory".into(),
        source_id: id.into(),
        title: id.into(),
        content: text.into(),
        last_modified: 100,
        space: space.map(Into::into),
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
        let (mut projects, ..) = memories_by_project(&db, Vec::new()).await.unwrap();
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
    sort_in_background(&db, &later, &sorts, &|| true)
        .await
        .unwrap();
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

#[tokio::test]
async fn ux_mem_12_projects_are_sorted_one_after_another_without_being_asked() {
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    let (loose, sorts) = (MemoryProject::NoProject, TopicSorts::default());
    let shop = MemoryProject::Named("shop".into());
    // One pass an hour later, with the AI there or down: what is sorted then.
    let pass = |down: bool| {
        let (db, sorts) = (&db, &sorts);
        async move {
            *sorts.passed_at.lock().await = None;
            let model = OneTopic {
                down,
                prompts: Mutex::default(),
            };
            sort_in_background(db, &model, sorts, &|| true)
                .await
                .unwrap();
            // The same hour brings nothing more.
            sort_in_background(db, &model, sorts, &|| true)
                .await
                .unwrap();
            let homes = db.memory_topic_homes().await.unwrap();
            homes.into_keys().collect::<Vec<_>>()
        }
    };
    for n in 0..19 {
        let text = format!("Till {n} opens at nine");
        add_in(&db, Some("shop"), &format!("mem_shop_{n}"), &text).await;
        add(&db, &format!("mem_{n}"), &format!("Pump {n} runs at dawn")).await;
    }
    // Twenty, but the AI may read only nineteen.
    add(&db, "mem_held", "The old pump is for sale").await;
    db.hold_memory("mem_held", "Codex remembers it differently", 1)
        .await
        .unwrap();
    assert!(pass(false).await.is_empty());

    add_in(&db, Some("shop"), "mem_shop_19", "Till 19 opens at ten").await;
    add(&db, "mem_19", "Pump 19 runs at dusk").await;
    add(&db, "mem_20", "Pump 20 runs at noon").await;
    // Turned off by the person since the pass began: nothing is sorted.
    *sorts.passed_at.lock().await = None;
    let model = OneTopic {
        down: false,
        prompts: Mutex::default(),
    };
    sort_in_background(&db, &model, &sorts, &|| false)
        .await
        .unwrap();
    assert!(model.prompts.lock().unwrap().is_empty());
    // The largest goes first; when it fails, the pass ends.
    assert!(pass(true).await.is_empty());
    let problem = sorts.of(&loose).unwrap().problem;
    assert_eq!(problem, Some(MemoryTopicProblem::NoAnswer));
    assert_eq!(sorts.of(&shop), None);
    // Turned off after the first project: the pass stops there, and a sort
    // the person is running is left to them.
    *sorts.passed_at.lock().await = None;
    let model = OneTopic {
        down: false,
        prompts: Mutex::default(),
    };
    sort_in_background(&db, &model, &sorts, &|| {
        model.prompts.lock().unwrap().is_empty()
    })
    .await
    .unwrap();
    let homes = db.memory_topic_homes().await.unwrap();
    assert_eq!(homes.into_keys().collect::<Vec<_>>(), vec![shop]);
    // The next pass sorts the one left, the one that failed before.
    assert_eq!(pass(false).await.len(), 2);
    assert_eq!(sorts.of(&loose), None);
}

#[tokio::test]
async fn ux_mem_12_on_demand_only_the_person_starts_a_sort() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let scratch = crate::skill_grow::tests::Scratch::new(true).await;
    scratch.shared.write().await.api_llm = Some(Arc::new(OneTopic {
        down: false,
        prompts: Mutex::default(),
    }));
    for (automatic, wait) in [(true, None), (false, Some(MemoryTopicProblem::OnDemand))] {
        let config = wenlan_core::config::Config {
            synthesis_source: Some("anthropic".into()),
            ..Default::default()
        };
        wenlan_core::config::save_config_with_background_ai(&config, automatic).unwrap();
        let background = crate::things_intake::group_model(&scratch.shared).await;
        assert_eq!(background.is_some(), automatic);
        assert!(crate::things_intake::asked_group_model(&scratch.shared)
            .await
            .is_some());
        assert_eq!(waits_for(&scratch.shared).await, wait);
    }
}

/// Refuses as a background model does once background AI is off.
struct Off;

#[async_trait::async_trait]
impl LlmProvider for Off {
    async fn generate(&self, _request: LlmRequest) -> Result<String, LlmError> {
        Err(LlmError::BackgroundAiOff)
    }
    fn is_available(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        "off"
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
}

#[tokio::test]
async fn a_sort_refused_once_background_ai_is_off_is_no_failure() {
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    let (loose, sorts) = (MemoryProject::NoProject, TopicSorts::default());
    for n in 0..20 {
        add(&db, &format!("mem_{n}"), &format!("Pump {n} runs at dawn")).await;
    }
    sort_in_background(&db, &Off, &sorts, &|| true)
        .await
        .unwrap();
    assert_eq!(sorts.of(&loose), None);
    assert_eq!(sorts.failures(&loose), Some(0));
    assert!(db.memory_topic_homes().await.unwrap().is_empty());
}
