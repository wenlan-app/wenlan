// SPDX-License-Identifier: Apache-2.0

use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;

use super::{correct_at_source, undo_source_correction, LeftReason, SourceCorrection};
use crate::db::tests::test_db;
use crate::db::MemoryDB;
use crate::llm_provider::{LlmBackend, LlmError, LlmProvider, LlmRequest};
use crate::sources::RawDocument;

const BEFORE: &str = "Mira keeps the blue kite.\nThe ribbon is still yellow.";
const AFTER: &str = "Mira keeps the green kite.\nThe ribbon is still yellow.";
const LATER: &str = "Mira keeps the green kite.\nThe ribbon is now silver.";

struct Model {
    reply: &'static str,
    calls: AtomicUsize,
}

#[async_trait]
impl LlmProvider for Model {
    async fn generate(&self, _request: LlmRequest) -> Result<String, LlmError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.reply.into())
    }

    fn is_available(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "source-correction-test"
    }

    fn backend(&self) -> LlmBackend {
        LlmBackend::OnDevice
    }
}

fn model(reply: &'static str) -> Model {
    Model {
        reply,
        calls: AtomicUsize::new(0),
    }
}

/// Says when it was asked and answers only once let go.
#[derive(Default)]
struct SlowModel {
    asked: tokio::sync::Notify,
    answer: tokio::sync::Notify,
}

#[async_trait]
impl LlmProvider for SlowModel {
    async fn generate(&self, _request: LlmRequest) -> Result<String, LlmError> {
        self.asked.notify_one();
        self.answer.notified().await;
        Ok(REPLY.into())
    }

    fn is_available(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "slow-source-correction-test"
    }

    fn backend(&self) -> LlmBackend {
        LlmBackend::OnDevice
    }
}

fn request(id: &str) -> SourceCorrection {
    SourceCorrection {
        page_id: "kite-page".into(),
        was: "blue kite".into(),
        now: "green kite".into(),
        source_ids: vec![id.into()],
        note: "The kite was repainted.".into(),
    }
}

async fn save(db: &MemoryDB, source: &str, id: &str, content: &str) {
    db.create_documents(vec![RawDocument {
        source: source.into(),
        source_id: id.into(),
        title: "Mira's kite".into(),
        content: content.into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some("fact".into()),
        confirmed: Some(true),
        stability: Some("confirmed".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
}

const REPLY: &str = r#"{"was":"blue kite","becomes":"green kite"}"#;

#[tokio::test]
async fn ux_who_18_memory_corrects_only_the_wrong_words() {
    let (db, _dir) = test_db().await;
    save(&db, "memory", "kite", BEFORE).await;
    let model = model(REPLY);
    let report = correct_at_source(&db, request("kite"), &model)
        .await
        .unwrap();
    assert_eq!(model.calls.load(Ordering::SeqCst), 1);
    assert_eq!(report.corrected.len(), 1);
    assert!(report.left.is_empty());
    let new = db
        .get_memory_detail(&report.corrected[0].id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(new.content, AFTER);
    assert_eq!(new.supersedes.as_deref(), Some("kite"));
    assert!(new.confirmed);
    assert_eq!(new.memory_type.as_deref(), Some("fact"));
    assert_eq!(
        db.get_memory_detail("kite").await.unwrap().unwrap().content,
        BEFORE
    );
}

#[tokio::test]
async fn ux_who_18_source_that_never_said_it_is_left() {
    let (db, _dir) = test_db().await;
    let text = "Mira keeps the orange kite.";
    save(&db, "memory", "kite", text).await;
    let model = model(r#"{"none":true}"#);
    let report = correct_at_source(&db, request("kite"), &model)
        .await
        .unwrap();
    assert!(report.corrected.is_empty());
    assert_eq!(report.left.len(), 1);
    assert_eq!(report.left[0].why, LeftReason::NeverSaidIt);
    assert_eq!(
        super::replacement(REPLY, "Mira keeps the orange kite.").unwrap_err(),
        LeftReason::Unsure
    );
    assert_eq!(
        super::replacement(r#"{"was":"10","becomes":"12"}"#, "The number is 100.").unwrap_err(),
        LeftReason::Unsure
    );
    assert_eq!(
        super::replacement(r#"{"was":"..","becomes":"!"}"#, "Wait...").unwrap_err(),
        LeftReason::Unsure
    );
    assert_eq!(
        db.get_memory_detail("kite").await.unwrap().unwrap().content,
        text
    );
}

#[tokio::test]
async fn ux_who_18_persons_file_is_left() {
    let (db, _dir) = test_db().await;
    save(&db, "local_files", "kite-file", BEFORE).await;
    let model = model(REPLY);
    let report = correct_at_source(&db, request("kite-file"), &model)
        .await
        .unwrap();
    assert!(report.corrected.is_empty());
    assert_eq!(report.left.len(), 1);
    assert_eq!(model.calls.load(Ordering::SeqCst), 0);
    assert_eq!(report.left[0].why, LeftReason::Original);
    assert_eq!(
        db.get_memory_detail("kite-file")
            .await
            .unwrap()
            .unwrap()
            .content,
        BEFORE
    );
}

#[tokio::test]
async fn ux_who_18_undo_restores_the_memory() {
    let (db, _dir) = test_db().await;
    save(&db, "memory", "kite", BEFORE).await;
    db.age_memories(7200).await;
    let first = db.get_memory_detail("kite").await.unwrap().unwrap();
    let report = correct_at_source(&db, request("kite"), &model(REPLY))
        .await
        .unwrap();
    let new_id = &report.corrected[0].id;
    undo_source_correction(&db, &report.undo_id).await.unwrap();
    assert!(db.memory_stands("kite").await.unwrap());
    let old = db.get_memory_detail("kite").await.unwrap().unwrap();
    assert_eq!(old.content, BEFORE);
    assert!(old.confirmed);
    assert_eq!(old.last_modified, first.last_modified);
    assert_eq!(old.stability.as_deref(), Some("confirmed"));
    assert!(!db.memory_stands(new_id).await.unwrap());
}

#[tokio::test]
async fn ux_who_18_undo_does_not_wait_for_another_correction() {
    let (db, _dir) = test_db().await;
    save(&db, "memory", "kite", BEFORE).await;
    save(&db, "memory", "second-kite", "Noor keeps the blue kite.").await;
    let report = correct_at_source(&db, request("kite"), &model(REPLY))
        .await
        .unwrap();
    let slow = SlowModel::default();
    let mut other = Box::pin(correct_at_source(&db, request("second-kite"), &slow));
    tokio::select! {
        _ = &mut other => panic!("answered before it was let go"),
        _ = slow.asked.notified() => {}
    }
    let limit = std::time::Duration::from_secs(30);
    let undo = tokio::time::timeout(limit, undo_source_correction(&db, &report.undo_id))
        .await
        .expect("Undo waited for the other correction's answer")
        .unwrap();
    assert_eq!(undo.put_back.len(), 1);
    slow.answer.notify_one();
    assert_eq!(other.await.unwrap().corrected.len(), 1);
}

#[tokio::test]
async fn ux_who_18_undo_leaves_a_later_edit() {
    let (db, _dir) = test_db().await;
    save(&db, "memory", "kite", BEFORE).await;
    let report = correct_at_source(&db, request("kite"), &model(REPLY))
        .await
        .unwrap();
    let new_id = &report.corrected[0].id;
    db.update_document_content(new_id, LATER).await.unwrap();
    let undo = undo_source_correction(&db, &report.undo_id).await.unwrap();
    assert_eq!(undo.left.len(), 1);
    assert_eq!(undo.left[0].why, LeftReason::ChangedSince);
    assert_eq!(
        db.get_memory_detail(new_id).await.unwrap().unwrap().content,
        LATER
    );
    assert!(!db.memory_stands("kite").await.unwrap());
}

#[tokio::test]
async fn ux_who_18_undo_twice_is_safe() {
    let (db, _dir) = test_db().await;
    save(&db, "memory", "kite", BEFORE).await;
    let report = correct_at_source(&db, request("kite"), &model(REPLY))
        .await
        .unwrap();
    let record = db
        .get_app_metadata(&format!("source_correction:{}", report.undo_id))
        .await
        .unwrap()
        .unwrap();
    assert!(!record.contains("Mira") && !record.contains("ribbon"));
    undo_source_correction(&db, &report.undo_id).await.unwrap();
    let second = undo_source_correction(&db, &report.undo_id).await.unwrap();
    assert!(second.put_back.is_empty());
    assert!(second.left.is_empty());
    assert!(db.memory_stands("kite").await.unwrap());
    assert_eq!(
        db.get_memory_detail("kite").await.unwrap().unwrap().content,
        BEFORE
    );
}

#[tokio::test]
async fn ux_who_18_corrected_page_follows_without_a_new_version_or_waiting() {
    let (db, _dir) = test_db().await;
    db.create_space("kites", None, false).await.unwrap();
    save(&db, "memory", "kite", BEFORE).await;
    db.age_memories(7200).await;
    let then = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    db.insert_page(
        "kite-page",
        "Kites",
        None,
        AFTER,
        None,
        Some("kites"),
        &["kite"],
        &then,
    )
    .await
    .unwrap();
    db.insert_page(
        "other-page",
        "More kites",
        None,
        BEFORE,
        None,
        None,
        &["kite"],
        &then,
    )
    .await
    .unwrap();
    db.set_page_review_status("other-page", "confirmed")
        .await
        .unwrap();
    db.set_page_citations_for_test("kite-page", r#"[{"occurrence":1,"marker":1,"source_kind":"memory","locator":"kite","score":1.0,"status":"verified"}]"#).await.unwrap();
    let before = db.get_page("kite-page").await.unwrap().unwrap();
    let report = correct_at_source(&db, request("kite"), &model(REPLY))
        .await
        .unwrap();
    let new_id = &report.corrected[0].id;
    let page = db.get_page("kite-page").await.unwrap().unwrap();
    assert_eq!(report.page_version, None);
    assert_eq!(page.version, before.version);
    assert_eq!(page.stale_reason, before.stale_reason);
    assert!(page.source_memory_ids.contains(new_id));
    assert_eq!(page.citations[0].locator, *new_id);
    assert!(!db.has_page_sources_changed(&page).await.unwrap());
    let changed = crate::contradiction_fix::changed_sources(&db, &page, false)
        .await
        .unwrap();
    assert!(changed.points.is_empty());
    assert!(!changed.incomplete());
    let to_check: Vec<_> = report.pages_to_check.iter().map(|p| &p.id).collect();
    assert_eq!(to_check, ["other-page"]);
    let waits = db
        .get_app_metadata("contradiction_fix_unfinished_v1")
        .await
        .unwrap();
    if let Some(waits) = waits {
        let waits: serde_json::Value = serde_json::from_str(&waits).unwrap();
        assert!(waits.get("kite-page").is_none());
    }
    undo_source_correction(&db, &report.undo_id).await.unwrap();
    let restored = db.get_page("kite-page").await.unwrap().unwrap();
    assert_eq!(restored.version, before.version);
    assert_eq!(restored.citations[0].locator, "kite");
    assert!(restored.source_memory_ids.contains(&"kite".to_string()));
    assert!(!db.has_page_sources_changed(&restored).await.unwrap());
}
