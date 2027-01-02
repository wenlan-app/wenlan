// SPDX-License-Identifier: Apache-2.0
//! The second half of Fix now: which sentence and which sources are asked
//! about, and who may ask.

use super::super::source::{correct, what_to_correct};
use super::*;
use wenlan_types::requests::FixSourceRequest;

const FIXED: &str = "The launch is on Tuesday.";

/// The page with "Monday" fixed to "Tuesday", and the request that follows.
async fn fixed(scratch: &Scratch, id: &str) -> FixSourceRequest {
    let page = scratch.db.get_page(id).await.unwrap().unwrap();
    let start = page.content.find("Monday").unwrap();
    let req = FixPageRangeRequest {
        expected_version: page.version,
        start,
        end: start + "Monday".len(),
        text: "Monday".into(),
        note: "It moved to Tuesday.".into(),
    };
    let done = run(scratch, id, &req, &Fake::answering("Tuesday"))
        .await
        .unwrap();
    FixSourceRequest {
        version: done.version,
        start,
        was: req.text,
        now: done.replacement,
        note: req.note,
    }
}

async fn asked(
    scratch: &Scratch,
    id: &str,
    req: &FixSourceRequest,
) -> Result<wenlan_core::source_correction::SourceCorrection, serde_json::Value> {
    what_to_correct(
        &scratch.state,
        id,
        &crate::truth_guard::TruthView::automatic(),
        &scratch.settings.path().join("shared-spaces.json"),
        req,
        Tool::ClaudeCode,
    )
    .await
    .map_err(error_body)
}

#[tokio::test]
async fn ux_who_19_the_whole_sentence_and_only_the_source_it_cites_are_asked_about() {
    let (scratch, id) = scratch().await;
    cite(&scratch, &id).await;
    let req = fixed(&scratch, &id).await;
    let correction = asked(&scratch, &id, &req).await.unwrap();
    assert!(correction.was.starts_with(FIRST), "{}", correction.was);
    assert!(correction.now.starts_with(FIXED), "{}", correction.now);
    assert!(!correction.now.contains(SECOND), "{}", correction.now);
    assert_eq!(correction.source_ids, ["mem_day"]);

    // Text that fix did not write is not corrected anywhere.
    let other = FixSourceRequest {
        version: req.version,
        start: req.start,
        was: req.was.clone(),
        now: "Sunday!".into(),
        note: req.note.clone(),
    };
    let refused = asked(&scratch, &id, &other).await.unwrap_err();
    assert_eq!(refused["code"], "fix_page_changed");

    // A later edit can change the citations, so the old fix cannot use them.
    person_edit(
        &scratch,
        &id,
        &format!("# Plan\n\nNew line.\n\n{FIXED}[1] {SECOND}[2]\n"),
    )
    .await;
    let refused = asked(&scratch, &id, &req).await.unwrap_err();
    assert_eq!(refused["code"], "fix_page_changed");
}

#[tokio::test]
async fn ux_who_19_a_sentence_without_a_number_asks_about_every_source_of_the_page() {
    let (scratch, id) = scratch().await;
    scratch
        .db
        .update_page_content(
            &id,
            &format!("# Plan\n\n{FIRST} {SECOND}\n"),
            &["mem_day", "mem_lead"],
            "agent_refresh",
        )
        .await
        .unwrap();
    let req = fixed(&scratch, &id).await;
    let correction = asked(&scratch, &id, &req).await.unwrap();
    assert_eq!(correction.source_ids, ["mem_day", "mem_lead"]);
}

#[tokio::test]
async fn ux_who_19_a_page_it_relies_on_is_asked_about_too() {
    let (scratch, id) = scratch().await;
    cite(&scratch, &id).await;
    let facts = new_page(&scratch.db, "Facts").await;
    scratch
        .db
        .mark_page_basis(&id, &facts, 1, "test")
        .await
        .unwrap();
    let req = fixed(&scratch, &id).await;
    let correction = asked(&scratch, &id, &req).await.unwrap();
    assert_eq!(correction.source_ids, ["mem_day", facts.as_str()]);
}

#[tokio::test]
async fn ux_who_19_sources_stay_as_they_were_when_fixed() {
    let (scratch, id) = scratch().await;
    cite(&scratch, &id).await;
    let first = new_page(&scratch.db, "First").await;
    let second = new_page(&scratch.db, "Second").await;
    scratch
        .db
        .mark_page_basis(&id, &first, 1, "test")
        .await
        .unwrap();
    let req = fixed(&scratch, &id).await;
    scratch.db.unmark_page_basis(&id, &first).await.unwrap();
    scratch
        .db
        .mark_page_basis(&id, &second, 1, "test")
        .await
        .unwrap();
    assert_eq!(
        asked(&scratch, &id, &req).await.unwrap().source_ids,
        ["mem_day", &first]
    );
}

#[tokio::test]
async fn ux_who_19_only_the_person_may_correct_a_source() {
    let (scratch, id) = scratch().await;
    let person = || {
        vec![
            (CALLER_HEADER, PERSON_CALLER_VALUE.to_string()),
            (PERSON_KEY_HEADER, crate::person_key::test_key().to_string()),
        ]
    };
    let mut agent = person();
    agent.push(("x-agent-name", "claude-code".to_string()));
    let source = format!("/api/pages/{id}/fix/source");
    let ask = serde_json::json!({"version": 1, "start": 0, "was": "a", "now": "b", "note": "c"});
    for headers in [vec![], agent] {
        let (status, json) = call(&scratch.state, &source, ask.clone(), &headers).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{json}");
        assert_eq!(json["code"], "needs_the_person");
    }
}

/// The person's tool, asked about a source: always the same change.
struct Corrects;

struct Paused {
    entered: tokio::sync::Notify,
    resume: tokio::sync::Notify,
}

#[async_trait]
impl LlmProvider for Paused {
    async fn generate(&self, _: LlmRequest) -> Result<String, LlmError> {
        self.entered.notify_one();
        self.resume.notified().await;
        Ok(r#"[{"source":1,"was":"Monday","becomes":"Tuesday"}]"#.into())
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "claude-code"
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
}

#[tokio::test]
async fn ux_who_19_undo_link_exists_before_the_first_source_change() {
    let (scratch, id) = scratch().await;
    cite(&scratch, &id).await;
    let req = fixed(&scratch, &id).await;
    let correction = asked(&scratch, &id, &req).await.unwrap();
    let model = Arc::new(Paused {
        entered: Default::default(),
        resume: Default::default(),
    });
    let state = scratch.state.clone();
    let waiting = model.clone();
    let version = req.version;
    let task = tokio::spawn(async move { correct(&state, correction, version, waiting).await });
    model.entered.notified().await;
    let key = format!("fix_source_undo:{id}:{version}");
    let undo_id = scratch
        .db
        .get_app_metadata(&key)
        .await
        .unwrap()
        .expect("link before source changes");
    let report =
        wenlan_core::source_correction::undo_source_correction(&scratch.db, &undo_id, None)
            .await
            .unwrap();
    assert!(report.left.is_empty());
    model.resume.notify_one();
    task.await.unwrap().unwrap();
    // Asked a second time, the first one's Undo would be lost.
    let refused = asked(&scratch, &id, &req).await.unwrap_err();
    assert_eq!(refused["code"], "fix_page_changed");
}

#[tokio::test]
async fn put_back_waits_for_source_correction() {
    for restore_version in [false, true] {
        let (scratch, id) = scratch().await;
        cite(&scratch, &id).await;
        let before = scratch.db.get_page(&id).await.unwrap().unwrap();
        let req = fixed(&scratch, &id).await;
        let correction = asked(&scratch, &id, &req).await.unwrap();
        let model = Arc::new(Paused {
            entered: Default::default(),
            resume: Default::default(),
        });
        let state = scratch.state.clone();
        let waiting = model.clone();
        let lock = super::super::source::page_lock(&id);
        let version = req.version;
        let task = tokio::spawn(async move {
            let _guard = lock.lock().await;
            correct(&state, correction, version, waiting).await.unwrap()
        });
        model.entered.notified().await;
        let (path, body) = if restore_version {
            (
                format!("/api/pages/{id}/restore-version"),
                serde_json::json!({"version": before.version, "expected_version": req.version, "person_asked": "Put it back"}),
            )
        } else {
            (
                format!("/api/memory/{id}/update-page"),
                serde_json::json!({"content": before.content, "expected_version": req.version, "restored_from": before.version}),
            )
        };
        let stale_state = scratch.state.clone();
        let stale_path = path.clone();
        let mut stale_body = body.clone();
        stale_body["expected_version"] = (req.version - 1).into();
        let mut stale = tokio::spawn(async move {
            call(
                &stale_state,
                &stale_path,
                stale_body,
                &[
                    (CALLER_HEADER, PERSON_CALLER_VALUE.to_string()),
                    (PERSON_KEY_HEADER, crate::person_key::test_key().to_string()),
                ],
            )
            .await
        });
        if restore_version {
            assert_eq!((&mut stale).await.unwrap().0, StatusCode::CONFLICT);
        } else {
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(100), &mut stale)
                    .await
                    .is_err()
            );
        }
        let state = scratch.state.clone();
        let mut restore = tokio::spawn(async move {
            call(
                &state,
                &path,
                body,
                &[
                    (CALLER_HEADER, PERSON_CALLER_VALUE.to_string()),
                    (PERSON_KEY_HEADER, crate::person_key::test_key().to_string()),
                ],
            )
            .await
        });
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), &mut restore)
                .await
                .is_err()
        );
        model.resume.notify_one();
        let corrected = task.await.unwrap();
        if !restore_version {
            assert_eq!(stale.await.unwrap().0, StatusCode::CONFLICT);
        }
        let (status, json) = restore.await.unwrap();
        assert_eq!(status, StatusCode::OK, "{json}");
        assert_eq!(
            scratch.db.get_page(&id).await.unwrap().unwrap().content,
            before.content
        );
        assert!(scratch.db.memory_stands("mem_day").await.unwrap());
        assert!(!scratch
            .db
            .memory_stands(&corrected.corrected[0].id)
            .await
            .unwrap());
    }
}

#[async_trait]
impl LlmProvider for Corrects {
    async fn generate(&self, _request: LlmRequest) -> Result<String, LlmError> {
        Ok(r#"[{"source":1,"was":"Monday","becomes":"Tuesday"}]"#.into())
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "claude-code"
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
}

#[tokio::test]
async fn ux_who_19_the_memory_behind_the_sentence_is_corrected_and_one_undo_brings_it_back() {
    let (scratch, id) = scratch().await;
    cite(&scratch, &id).await;
    let before = scratch.db.get_page(&id).await.unwrap().unwrap();
    let req = fixed(&scratch, &id).await;
    let correction = asked(&scratch, &id, &req).await.unwrap();
    let report = correct(&scratch.state, correction, req.version, Arc::new(Corrects))
        .await
        .unwrap();
    assert_eq!(report.corrected.len(), 1, "{report:?}");
    assert!(report.left.is_empty(), "{report:?}");
    // The page keeps the fix's own version, which its Undo checks.
    let page = scratch.db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(page.version, req.version);
    let new = report.corrected[0].id.clone();
    let says = |id: String| {
        let db = scratch.db.clone();
        async move { db.get_memory_detail(&id).await.unwrap().unwrap().content }
    };
    assert_eq!(says(new.clone()).await, FIXED);
    assert!(page.source_memory_ids.contains(&new), "{page:?}");

    person_edit(&scratch, &id, &format!("{}\nLater edit.\n", page.content)).await;
    let later = scratch.db.get_page(&id).await.unwrap().unwrap();
    let (status, json) = call(
        &scratch.state,
        &format!("/api/memory/{id}/update-page"),
        serde_json::json!({ "content": before.content, "expected_version": later.version, "restored_from": before.version }),
        &[
            (CALLER_HEADER, PERSON_CALLER_VALUE.to_string()),
            (PERSON_KEY_HEADER, crate::person_key::test_key().to_string()),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["sources_put_back"]["left"], serde_json::json!([]));
    assert!(scratch.db.memory_stands("mem_day").await.unwrap());
    let page = scratch.db.get_page(&id).await.unwrap().unwrap();
    assert!(
        page.source_memory_ids.contains(&"mem_day".to_string()),
        "{page:?}"
    );
    assert!(!page.source_memory_ids.contains(&new), "{page:?}");
}

#[tokio::test]
async fn unfinished_source_correction_restores_page_and_sources() {
    let (scratch, id) = scratch().await;
    cite(&scratch, &id).await;
    let before = scratch.db.get_page(&id).await.unwrap().unwrap();
    let req = fixed(&scratch, &id).await;
    let correction = asked(&scratch, &id, &req).await.unwrap();
    let undo_id = correction.undo_id.clone();
    let corrected = correct(&scratch.state, correction, req.version, Arc::new(Corrects))
        .await
        .unwrap();
    let key = format!("source_correction:{undo_id}");
    let raw = scratch.db.get_app_metadata(&key).await.unwrap().unwrap();
    let mut receipt: serde_json::Value = serde_json::from_str(&raw).unwrap();
    receipt["finished"] = false.into();
    scratch
        .db
        .set_app_metadata(&key, &receipt.to_string())
        .await
        .unwrap();
    let (status, json) = call(&scratch.state, &format!("/api/memory/{id}/update-page"),
        serde_json::json!({"content": before.content, "expected_version": req.version, "restored_from": before.version}),
        &[(CALLER_HEADER, PERSON_CALLER_VALUE.to_string()), (PERSON_KEY_HEADER, crate::person_key::test_key().to_string())]).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["sources_put_back"]["left_may_be_incomplete"], true);
    assert_eq!(
        scratch.db.get_page(&id).await.unwrap().unwrap().content,
        before.content
    );
    assert!(scratch.db.memory_stands("mem_day").await.unwrap());
    assert!(!scratch
        .db
        .memory_stands(&corrected.corrected[0].id)
        .await
        .unwrap());

    for restore_version in [false, true] {
        let (scratch, id) = super::scratch().await;
        cite(&scratch, &id).await;
        let before = scratch.db.get_page(&id).await.unwrap().unwrap();
        let req = fixed(&scratch, &id).await;
        scratch
            .db
            .set_app_metadata(
                &format!("fix_source_undo:{id}:{}", req.version),
                "no-receipt",
            )
            .await
            .unwrap();
        let (path, body) = if restore_version {
            (
                format!("/api/pages/{id}/restore-version"),
                serde_json::json!({"version":before.version, "expected_version":req.version, "person_asked":"Put it back"}),
            )
        } else {
            (
                format!("/api/memory/{id}/update-page"),
                serde_json::json!({"content":before.content, "expected_version":req.version, "restored_from":before.version}),
            )
        };
        let (status, json) = call(
            &scratch.state,
            &path,
            body,
            &[
                (CALLER_HEADER, PERSON_CALLER_VALUE.to_string()),
                (PERSON_KEY_HEADER, crate::person_key::test_key().to_string()),
            ],
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{json}");
        if restore_version {
            assert!(json["write"]["warnings"].as_array().unwrap().iter().any(|warning| warning == "The page is back as it was. Wenlan was stopped during the fix, so something else may have changed too. Check pages that say the same."), "{json}");
        } else {
            assert_eq!(json["sources_put_back"]["left_may_be_incomplete"], true);
        }
        assert_eq!(
            scratch.db.get_page(&id).await.unwrap().unwrap().content,
            before.content
        );
    }
}

#[tokio::test]
async fn tool_restores_page_and_names_sources_left_in_place() {
    for (restore_version, unfinished) in
        [(false, false), (true, false), (false, true), (true, true)]
    {
        let (scratch, id) = scratch().await;
        cite(&scratch, &id).await;
        let before = scratch.db.get_page(&id).await.unwrap().unwrap();
        let req = fixed(&scratch, &id).await;
        let correction = asked(&scratch, &id, &req).await.unwrap();
        let undo_id = correction.undo_id.clone();
        let report = correct(&scratch.state, correction, req.version, Arc::new(Corrects))
            .await
            .unwrap();
        let new = &report.corrected[0].id;
        if unfinished {
            let key = format!("source_correction:{undo_id}");
            let mut receipt: serde_json::Value =
                serde_json::from_str(&scratch.db.get_app_metadata(&key).await.unwrap().unwrap())
                    .unwrap();
            receipt["finished"] = false.into();
            scratch
                .db
                .set_app_metadata(&key, &receipt.to_string())
                .await
                .unwrap();
        }
        let (path, body) = if restore_version {
            (
                format!("/api/pages/{id}/restore-version"),
                serde_json::json!({"version": before.version, "expected_version": req.version, "person_asked": "Put it back"}),
            )
        } else {
            (
                format!("/api/memory/{id}/update-page"),
                serde_json::json!({"content": before.content, "expected_version": req.version, "restored_from": before.version}),
            )
        };
        let (status, json) = call(
            &scratch.state,
            &path,
            body,
            &[
                (CALLER_HEADER, PERSON_CALLER_VALUE.to_string()),
                (PERSON_KEY_HEADER, crate::person_key::test_key().to_string()),
                ("x-agent-name", "codex".into()),
            ],
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{json}");
        if restore_version {
            let warnings = json["write"]["warnings"].to_string();
            assert!(
                warnings.contains("Tuesday")
                    && if unfinished {
                        warnings.contains("Wenlan was stopped during the fix, so this may not be all. Check pages that use it too.")
                    } else {
                        warnings.contains("only the person can put it back")
                    },
                "{json}"
            );
        } else {
            assert!(
                json["sources_put_back"]["left"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|item| item["id"] == *new
                        && if unfinished {
                            item["why"] == "stopped"
                        } else {
                            item["why"] == "needs_the_person"
                        }),
                "{json}"
            );
        }
        if !restore_version {
            assert_eq!(
                json["sources_put_back"]["left_may_be_incomplete"],
                unfinished
            );
        }
        assert!(scratch.db.memory_stands(new).await.unwrap());
        assert!(!scratch.db.memory_stands("mem_day").await.unwrap());
        assert_eq!(
            scratch.db.get_page(&id).await.unwrap().unwrap().content,
            before.content
        );
    }
}
