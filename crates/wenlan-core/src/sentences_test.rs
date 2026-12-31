// SPDX-License-Identifier: Apache-2.0
//! DB-backed tests for sentence authorship, proposals, the sentence write gate
//! and per-sentence citation checks.

use super::*;
use crate::events::NoopEmitter;
use crate::post_write::{page_write, PageWrite, WriteOutcome, WriteResult};
use std::sync::Arc;
use wenlan_types::authorship::{
    AiEditMode, EvidenceState, SentenceAuthor, SentenceProposalStatus, SentenceProposeRequest,
    WeakReason,
};
use wenlan_types::requests::UpdatePageRequest;

async fn test_db() -> (MemoryDB, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(&dir.path().join("test.db"), Arc::new(NoopEmitter))
        .await
        .unwrap();
    (db, dir)
}

async fn seed_memory(db: &MemoryDB, source_id: &str, content: &str) {
    db.upsert_documents(vec![crate::sources::RawDocument {
        source: "memory".to_string(),
        source_id: source_id.to_string(),
        title: source_id.to_string(),
        content: content.to_string(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some("fact".to_string()),
        source_agent: Some("test".to_string()),
        confidence: Some(0.9),
        ..Default::default()
    }])
    .await
    .unwrap();
}

const AI_BODY: &str = "Tokio runs async tasks. Workers steal queued tasks.";

#[tokio::test]
async fn old_code_citation_records_are_repaired_before_sentence_use() {
    let (db, _dir) = test_db().await;
    let body = "A.[1]\n\n```\nx = a[1]\n```\n\nB.[2]\n\nC.";
    for id in ["source-1", "code-source", "source-2"] {
        seed_memory(&db, id, id).await;
    }
    db.insert_page_with_kind(
        "old-code",
        "Old code",
        None,
        body,
        None,
        None,
        &["source-1", "source-2"],
        &chrono::Utc::now().to_rfc3339(),
        "distilled",
        "confirmed",
        None,
        None,
    )
    .await
    .unwrap();
    let records: Vec<PageCitation> = [
        (1, 1, "source-1"),
        (2, 1, "code-source"),
        (3, 2, "source-2"),
    ]
    .into_iter()
    .map(|(occurrence, marker, locator)| {
        serde_json::from_value(serde_json::json!({
            "occurrence": occurrence, "marker": marker, "source_kind": "memory",
            "locator": locator, "score": 1.0, "status": "verified",
            "cited_version": 1, "cited_digest": "old-digest"
        }))
        .unwrap()
    })
    .collect();
    let json = serde_json::to_string(&records).unwrap();
    let mut mismatched = records.clone();
    mismatched[2].marker = 7;
    crate::citations::repair_code_citations(body, &mut mismatched);
    assert_eq!(mismatched.len(), 3);
    assert_eq!(mismatched[2].marker, 7);
    // Seed the exact pre-rule state without running today's write-time checks.
    db.execute_batch_for_test(&format!(
        "UPDATE pages SET citations = '{}' WHERE id = 'old-code'",
        json.replace('\'', "''")
    ))
    .await;
    assert_eq!(
        db.scalar_for_test("SELECT json_array_length(citations) FROM pages WHERE id='old-code'")
            .await,
        3
    );
    let page = db.get_page("old-code").await.unwrap().unwrap();
    assert!(crate::citations::citations_line_up(
        &page.content,
        &page.citations
    ));
    assert_eq!(
        page.citations
            .iter()
            .map(|c| c.locator.as_str())
            .collect::<Vec<_>>(),
        ["source-1", "source-2"]
    );
    let view = page_sentences(&db, "old-code").await.unwrap();
    let b = view
        .sentences
        .iter()
        .find(|s| s.text.contains("B."))
        .unwrap();
    assert_eq!(b.citations[0].locator, "source-2");
    let c = view.sentences.iter().find(|s| s.text == "C.").unwrap();
    let sources = ["source-1".to_string(), "source-2".to_string()];
    let (_, preserved) =
        body_with_replaced_sentence(&page, &c.hash, "C revised.", &sources, "source-1", &[])
            .unwrap();
    let preserved: Vec<PageCitation> = serde_json::from_str(&preserved.unwrap().0).unwrap();
    assert_eq!(
        preserved
            .iter()
            .map(|c| c.locator.as_str())
            .collect::<Vec<_>>(),
        ["source-1", "source-2"]
    );
    let proposal = propose_sentence(
        &db,
        "old-code",
        &SentenceProposeRequest {
            sentence_hash: c.hash.clone(),
            text: "C revised.".into(),
            why: None,
            reason: Some(WeakReason::Unsupported),
            expected_version: Some(page.version),
        },
        "claude-code",
    )
    .await
    .unwrap();
    accept_sentence_proposal(&db, "old-code", &proposal.id, None, None)
        .await
        .unwrap();
    let saved = db.get_page("old-code").await.unwrap().unwrap();
    assert_eq!(
        db.scalar_for_test("SELECT json_array_length(citations) FROM pages WHERE id='old-code'")
            .await,
        2
    );
    assert_eq!(
        saved
            .citations
            .iter()
            .map(|c| c.locator.as_str())
            .collect::<Vec<_>>(),
        ["source-1", "source-2"]
    );
}

/// A machine-owned page (`create` by `distilled`) cited by one memory.
async fn ai_page(db: &MemoryDB, id: &str, citations: Option<&str>) -> Page {
    seed_memory(
        db,
        "mem-tokio",
        "Tokio runs async tasks and workers steal queued tasks",
    )
    .await;
    db.insert_page_with_kind(
        id,
        "Tokio",
        None,
        AI_BODY,
        None,
        None,
        &["mem-tokio"],
        &chrono::Utc::now().to_rfc3339(),
        "distilled",
        "confirmed",
        None,
        citations,
    )
    .await
    .unwrap();
    db.get_page(id).await.unwrap().unwrap()
}

async fn write(
    db: &MemoryDB,
    id: &str,
    content: &str,
    edited_by: &str,
    expected_version: Option<i64>,
) -> WriteResult {
    page_write(
        db,
        PageWrite::Update {
            page_id: id,
            req: UpdatePageRequest {
                content: content.to_string(),
                source_memory_ids: vec!["mem-tokio".to_string()],
                expected_version,
                caller_id: None,
                operation_id: None,
            },
            edited_by,
            require_stale: false,
            expected_source_revision: None,
            knowledge_path: None,
            citations: None,

            member_scope: None,
            member_projected_body: false,
        },
    )
    .await
    .unwrap()
}

/// The AI page after the person added a sentence of their own.
async fn page_with_my_line(db: &MemoryDB, id: &str) -> Page {
    ai_page(db, id, None).await;
    let mine = format!("{AI_BODY} I prefer the current-thread runtime.");
    let result = write(db, id, &mine, "manual_edit", None).await;
    assert!(result.wrote);
    db.get_page(id).await.unwrap().unwrap()
}

/// The AI page after the person added a cited sentence whose citation was
/// checked and found unsupported: its facts changed.
async fn page_with_my_unsupported_line(db: &MemoryDB, id: &str) -> Page {
    ai_page(db, id, None).await;
    let mine = format!("{AI_BODY} I prefer the current-thread runtime.[1]");
    assert!(write(db, id, &mine, "manual_edit", None).await.wrote);
    let page = db.get_page(id).await.unwrap().unwrap();
    assert!(db
        .set_page_citations_at_page_version(
            id,
            &citation("mem-tokio", "unverified"),
            page.version,
            &[],
            None
        )
        .await
        .unwrap());
    db.get_page(id).await.unwrap().unwrap()
}

fn authors(view: &PageSentencesResponse) -> Vec<SentenceAuthor> {
    view.sentences.iter().map(|s| s.author).collect()
}

#[tokio::test]
async fn sentences_view_tells_the_persons_sentences_from_the_ais() {
    let (db, _dir) = test_db().await;
    page_with_my_line(&db, "p").await;
    let view = page_sentences(&db, "p").await.unwrap();
    assert_eq!(
        authors(&view),
        [
            SentenceAuthor::Ai,
            SentenceAuthor::Ai,
            SentenceAuthor::Person
        ]
    );
    assert_eq!(view.ai_edits, AiEditMode::Propose, "the default is propose");
    assert!(view.sentences[2].protected && !view.sentences[0].protected);
    assert_eq!(
        view.sentences[2].weak,
        [],
        "the person's own words need no citation"
    );
    assert_eq!(
        view.sentences[0].weak,
        [WeakReason::NoCitation],
        "an AI sentence without a citation is weak"
    );
    assert_eq!(view.sentences[0].evidence, EvidenceState::None);
}

#[tokio::test]
async fn a_rewording_of_the_persons_sentence_is_dropped_not_proposed() {
    // 只在事实变了时: the person's sentence has no citation problem, so the
    // AI's rewording of it is not a proposal; the sentence stays as written.
    let (db, _dir) = test_db().await;
    let before = page_with_my_line(&db, "p").await;
    let rewrite = "Tokio runs async tasks on a pool. Workers steal queued tasks. \
                   The multi-thread runtime is better for everyone.";
    let result = write(&db, "p", rewrite, "agent_refresh", Some(before.version)).await;
    assert!(result.wrote, "the AI's own sentence change lands");
    assert!(result.sentence_proposals.is_empty());
    let after = db.get_page("p").await.unwrap().unwrap();
    assert_eq!(
        after.content,
        "Tokio runs async tasks on a pool. Workers steal queued tasks. \
         I prefer the current-thread runtime."
    );
    assert!(page_sentences(&db, "p").await.unwrap().proposals.is_empty());
}

#[tokio::test]
async fn a_version_checked_agent_write_lands_only_on_the_ais_sentences() {
    let (db, _dir) = test_db().await;
    let before = page_with_my_unsupported_line(&db, "p").await;
    let rewrite = "Tokio runs async tasks on a pool. Workers steal queued tasks. \
                   The multi-thread runtime is better for everyone.";
    let result = write(&db, "p", rewrite, "agent_refresh", Some(before.version)).await;
    assert!(result.wrote, "the AI's own sentence change lands");
    assert_eq!(result.sentence_proposals.len(), 1);
    let after = db.get_page("p").await.unwrap().unwrap();
    assert_eq!(
        after.content,
        "Tokio runs async tasks on a pool. Workers steal queued tasks. \
         I prefer the current-thread runtime.[1]"
    );
    assert!(after.user_edited, "the page is still the person's");

    let view = page_sentences(&db, "p").await.unwrap();
    assert_eq!(view.proposals.len(), 1);
    let proposal = &view.proposals[0];
    assert_eq!(proposal.before, "I prefer the current-thread runtime.[1]");
    assert_eq!(
        proposal.reason,
        Some(WeakReason::Unsupported),
        "the facts changed: its source does not back it"
    );
    // UX-FIND-10: a lookup says that the page waits for the answer.
    assert_eq!(
        super::sentences_waiting(&db, "p").await.unwrap(),
        ["I prefer the current-thread runtime.[1]"]
    );
    assert_eq!(
        proposal.after,
        "The multi-thread runtime is better for everyone."
    );
    assert_eq!(proposal.actor.name, "agent_refresh");
    assert_eq!(
        view.sentences[2].proposals,
        std::slice::from_ref(&proposal.id)
    );

    // Retrying the same write stages nothing twice.
    let again = write(&db, "p", rewrite, "agent_refresh", Some(after.version)).await;
    assert_eq!(again.outcome, WriteOutcome::Unchanged);
    assert!(again.sentence_proposals.is_empty());
    assert_eq!(page_sentences(&db, "p").await.unwrap().proposals.len(), 1);
}

#[tokio::test]
async fn ux_who_16_a_suggestion_the_person_said_no_to_is_told_until_the_sentence_changes() {
    let (db, _dir) = test_db().await;
    let page = page_with_my_unsupported_line(&db, "p").await;
    let line = "I prefer the current-thread runtime.[1]";
    let hash = page_sentences(&db, "p").await.unwrap().sentences[2]
        .hash
        .clone();
    let suggest = |text: &str| SentenceProposeRequest {
        sentence_hash: hash.clone(),
        text: text.into(),
        why: None,
        reason: Some(WeakReason::Unsupported),
        expected_version: Some(page.version),
    };
    let told = |changes: Vec<TurnedDownChange>| -> Vec<(String, String)> {
        let tell = |c: TurnedDownChange| (c.sentence, c.suggested);
        changes.into_iter().map(tell).collect()
    };

    let first = propose_sentence(&db, "p", &suggest("I like both."), "codex")
        .await
        .unwrap();
    assert!(turned_down(&db, "p").await.unwrap().is_empty(), "it waits");
    reject_sentence_proposal(&db, "p", &first.id, None)
        .await
        .unwrap();
    // A second one, and the first one again: each is told once, newest first.
    for text in ["", "I like both."] {
        let next = propose_sentence(&db, "p", &suggest(text), "claude-code")
            .await
            .unwrap();
        reject_sentence_proposal(&db, "p", &next.id, None)
            .await
            .unwrap();
    }
    assert_eq!(
        told(turned_down(&db, "p").await.unwrap()),
        [
            (line.into(), "I like both.".into()),
            (line.into(), String::new()),
        ]
    );

    // The person rewrites the sentence: the no was about words that are gone.
    let mine = format!("{AI_BODY} I prefer one thread.");
    assert!(write(&db, "p", &mine, "manual_edit", None).await.wrote);
    assert!(turned_down(&db, "p").await.unwrap().is_empty());
}

#[tokio::test]
async fn a_machine_rewrite_keeps_the_citations_on_the_persons_sentence() {
    let (db, _dir) = test_db().await;
    ai_page(&db, "p", None).await;
    seed_memory(
        &db,
        "mem-x",
        "The current-thread runtime suits small services",
    )
    .await;
    seed_memory(&db, "mem-ai", "Tokio workers are cheap to spawn").await;
    let mine = format!("{AI_BODY} I prefer the current-thread runtime.[1]");
    assert!(write(&db, "p", &mine, "manual_edit", None).await.wrote);
    let before = db.get_page("p").await.unwrap().unwrap();
    assert!(db
        .set_page_citations_at_page_version(
            "p",
            &citation("mem-x", "unverified"),
            before.version,
            &[],
            None
        )
        .await
        .unwrap());

    // The AI changes the person's cited sentence and adds a cited one of its
    // own; its marker [1] is its own source, mem-ai.
    let rewrite = "Tokio runs async tasks. Workers steal queued tasks. \
                   The multi-thread runtime is better for everyone. \
                   Workers are cheap to spawn.[1]";
    let result = page_write(
        &db,
        PageWrite::Update {
            page_id: "p",
            req: UpdatePageRequest {
                content: rewrite.to_string(),
                source_memory_ids: vec!["mem-ai".to_string()],
                expected_version: Some(before.version),
                caller_id: None,
                operation_id: None,
            },
            edited_by: "agent_refresh",
            require_stale: false,
            expected_source_revision: None,
            knowledge_path: None,
            citations: Some((citation("mem-ai", "verified"), "1 cited".to_string())),

            member_scope: None,
            member_projected_body: false,
        },
    )
    .await
    .unwrap();
    assert!(result.wrote);
    assert_eq!(
        result.sentence_proposals.len(),
        1,
        "the change is a proposal"
    );

    let after = db.get_page("p").await.unwrap().unwrap();
    assert_eq!(
        after.content,
        "Tokio runs async tasks. Workers steal queued tasks. \
         I prefer the current-thread runtime.[1] Workers are cheap to spawn.[1]",
        "the person's sentence keeps its marker"
    );
    let by_occurrence: Vec<(u32, &str)> = after
        .citations
        .iter()
        .map(|c| (c.occurrence, c.locator.as_str()))
        .collect();
    assert_eq!(by_occurrence, [(1, "mem-x"), (2, "mem-ai")]);

    let view = page_sentences(&db, "p").await.unwrap();
    assert_eq!(view.sentences[2].author, SentenceAuthor::Person);
    assert_eq!(view.sentences[2].citations[0].locator, "mem-x");
    assert_eq!(view.sentences[3].citations[0].locator, "mem-ai");
    assert_eq!(view.proposals.len(), 1);
    assert_eq!(
        view.proposals[0].after,
        "The multi-thread runtime is better for everyone."
    );
}

#[tokio::test]
async fn proposals_are_accepted_or_rejected_one_by_one() {
    let (db, _dir) = test_db().await;
    let before = page_with_my_unsupported_line(&db, "p").await;
    let units = crate::authorship::sentence_units(&before.content);
    let mine = units[2].hash.clone();
    for (reason, refused) in [
        (None, "reason_required"),
        (Some(WeakReason::Stale), "reason_not_current"),
        (Some(WeakReason::NoCitation), "reason_not_current"),
    ] {
        let result = propose_sentence(
            &db,
            "p",
            &SentenceProposeRequest {
                sentence_hash: mine.clone(),
                text: "I prefer the multi-thread runtime now.".into(),
                why: None,
                reason,
                expected_version: None,
            },
            "claude-code",
        )
        .await;
        assert!(
            matches!(&result, Err(WenlanError::Validation(m)) if m.starts_with(refused)),
            "{reason:?}: {result:?}"
        );
    }
    let first = propose_sentence(
        &db,
        "p",
        &SentenceProposeRequest {
            sentence_hash: mine.clone(),
            text: "I prefer the multi-thread runtime now.".into(),
            why: Some("you said so yesterday".into()),
            reason: Some(WeakReason::Unsupported),
            expected_version: Some(before.version),
        },
        "claude-code",
    )
    .await
    .unwrap();
    let second = propose_sentence(
        &db,
        "p",
        &SentenceProposeRequest {
            sentence_hash: mine.clone(),
            text: String::new(),
            why: None,
            reason: Some(WeakReason::Unsupported),
            expected_version: None,
        },
        "claude-code",
    )
    .await
    .unwrap();
    let stale = propose_sentence(
        &db,
        "p",
        &SentenceProposeRequest {
            sentence_hash: mine.clone(),
            text: "x".into(),
            why: None,
            reason: Some(WeakReason::Unsupported),
            expected_version: Some(before.version - 1),
        },
        "claude-code",
    )
    .await;
    assert!(matches!(stale, Err(WenlanError::Conflict(_))));

    let rejected = reject_sentence_proposal(&db, "p", &second.id, None)
        .await
        .unwrap();
    assert_eq!(rejected.status, SentenceProposalStatus::Rejected);
    assert!(matches!(
        reject_sentence_proposal(&db, "p", &second.id, None).await,
        Err(WenlanError::Conflict(_))
    ));

    let accepted = accept_sentence_proposal(&db, "p", &first.id, None, None)
        .await
        .unwrap();
    assert_eq!(accepted.proposal.status, SentenceProposalStatus::Accepted);
    let page = db.get_page("p").await.unwrap().unwrap();
    assert_eq!(accepted.version, page.version);
    assert!(page
        .content
        .ends_with("I prefer the multi-thread runtime now."));
    let view = page_sentences(&db, "p").await.unwrap();
    let taken = &view.sentences[2];
    assert_eq!(
        taken.author,
        SentenceAuthor::Person,
        "「你點頭的」 counts as yours"
    );
    assert!(taken.accepted);
    assert_eq!(
        taken.origin,
        SentenceAuthor::Ai,
        "and keeps its citation requirement"
    );
    assert!(view.proposals.is_empty());

    let entries = db.list_sentence_history("page", "p").await.unwrap();
    let ops: Vec<&str> = entries.iter().map(|e| e.op.as_str()).collect();
    assert_eq!(
        ops,
        [
            "sentence.propose",
            "sentence.propose",
            "sentence.reject",
            "sentence.accept"
        ]
    );
}

#[tokio::test]
async fn a_flag_marks_the_sentence_until_it_changes() {
    let (db, _dir) = test_db().await;
    let page = ai_page(&db, "p", None).await;
    let hash = crate::authorship::sentence_units(&page.content)[1]
        .hash
        .clone();
    let flagged = flag_sentence(&db, "p", &hash, Some("不對")).await.unwrap();
    assert_eq!(flagged.version, page.version);
    let view = page_sentences(&db, "p").await.unwrap();
    assert!(view.sentences[1].flagged && !view.sentences[0].flagged);
    assert!(matches!(
        flag_sentence(&db, "p", "nope", None).await,
        Err(WenlanError::Conflict(_))
    ));
}

#[tokio::test]
async fn an_accepted_sentence_waits_for_the_person_and_the_lock_makes_everything_wait() {
    // One rule on every page, no "edit directly" mode: the AI updates the
    // sentences it wrote that nobody touched, and a sentence the person
    // accepted from a proposal is theirs from then on.
    let (db, _dir) = test_db().await;
    let page = ai_page(&db, "p", None).await;
    assert_eq!(ai_edit_mode(&page), AiEditMode::Propose);
    let first = crate::authorship::sentence_units(&page.content)[0]
        .hash
        .clone();
    let proposal = propose_sentence(
        &db,
        "p",
        &SentenceProposeRequest {
            sentence_hash: first,
            text: "Tokio runs async tasks on a work-stealing pool.".into(),
            why: None,
            reason: None,
            expected_version: Some(page.version),
        },
        "claude-code",
    )
    .await
    .unwrap();
    accept_sentence_proposal(&db, "p", &proposal.id, None, None)
        .await
        .unwrap();
    let accepted = db.get_page("p").await.unwrap().unwrap();

    let rewrite = "Tokio runs async tasks. Workers steal tasks from each other.";
    let result = write(&db, "p", rewrite, "agent_refresh", Some(accepted.version)).await;
    assert!(result.wrote, "the AI's untouched sentence updates");
    assert!(
        result.sentence_proposals.is_empty(),
        "the accepted one is protected, and a rewording of it is not proposed"
    );
    let after = db.get_page("p").await.unwrap().unwrap();
    assert_eq!(
        after.content,
        "Tokio runs async tasks on a work-stealing pool. Workers steal tasks from each other."
    );

    // The lock makes every AI change wait; unlocking returns to the rule.
    assert!(db.set_page_review_required("p", true).await.unwrap());
    let locked = db.get_page("p").await.unwrap().unwrap();
    assert_eq!(ai_edit_mode(&locked), AiEditMode::Locked);
    // A change to a sentence the page has: no whole-page card, nothing
    // lands, and with no facts-changed reason nothing is proposed either.
    let reworded = "Tokio runs async tasks on a work-stealing pool. Workers trade tasks.";
    let result = write(&db, "p", reworded, "agent_refresh", Some(locked.version)).await;
    assert_eq!(result.outcome, WriteOutcome::Unchanged);
    assert!(result.revision_card_id.is_none() && result.sentence_proposals.is_empty());
    assert_eq!(
        db.get_page("p").await.unwrap().unwrap().content,
        after.content
    );
    // A write that adds a sentence still waits as a whole-page card.
    let grown = format!("{} Tokio has timers.", after.content);
    let result = write(&db, "p", &grown, "agent_refresh", Some(locked.version)).await;
    assert!(result.revision_card_id.is_some(), "{result:?}");
    assert_eq!(
        db.get_page("p").await.unwrap().unwrap().content,
        after.content
    );
    assert_eq!(
        page_sentences(&db, "p").await.unwrap().ai_edits,
        AiEditMode::Locked
    );
    assert!(db.set_page_review_required("p", false).await.unwrap());
    assert_eq!(
        page_sentences(&db, "p").await.unwrap().ai_edits,
        AiEditMode::Propose
    );
}

#[tokio::test]
async fn unknown_origin_is_protected_only_on_a_human_owned_page() {
    let (db, _dir) = test_db().await;
    ai_page(&db, "p", None).await;
    db.execute_batch_for_test(
        "UPDATE page_history SET edited_by = 'migration_87' WHERE page_id = 'p'",
    )
    .await;
    let rewrite = "Tokio schedules everything differently. Workers steal queued tasks.";
    let page = db.get_page("p").await.unwrap().unwrap();
    let result = write(&db, "p", rewrite, "agent_refresh", Some(page.version)).await;
    assert!(result.wrote && result.sentence_proposals.is_empty());
    assert_eq!(db.get_page("p").await.unwrap().unwrap().content, rewrite);

    ai_page(&db, "q", None).await;
    db.execute_batch_for_test(
        "UPDATE page_history SET edited_by = 'migration_87' WHERE page_id = 'q';
         UPDATE pages SET user_edited = 1 WHERE id = 'q';",
    )
    .await;
    let page = db.get_page("q").await.unwrap().unwrap();
    let view = page_sentences(&db, "q").await.unwrap();
    assert!(view
        .sentences
        .iter()
        .all(|s| s.author == SentenceAuthor::Unknown && s.protected));
    let result = write(&db, "q", rewrite, "agent_refresh", Some(page.version)).await;
    assert_eq!(result.outcome, WriteOutcome::Unchanged);
    assert!(
        result.sentence_proposals.is_empty(),
        "protected, and a rewording is not proposed"
    );
    assert_eq!(db.get_page("q").await.unwrap().unwrap().content, AI_BODY);
}

async fn forced_rebuild(db: &MemoryDB, id: &str, content: &str) -> WriteResult {
    let fence = db.try_get_page_fence(id).await.unwrap().unwrap();
    page_write(
        db,
        PageWrite::UserForcedUpdate {
            page_id: id,
            req: UpdatePageRequest {
                content: content.into(),
                source_memory_ids: vec!["mem-tokio".to_string()],
                expected_version: None,
                caller_id: None,
                operation_id: None,
            },
            edited_by: "distill",
            expected_fence: &fence,
            knowledge_path: None,
            citations: None,
        },
    )
    .await
    .unwrap()
}

const REBUILT: &str = "Tokio is an async runtime. Workers steal queued tasks.";

/// A forced rebuild of a page the person edited never rewrites it. The
/// rebuild waits as a card; the page and its owner stay as they were. (No
/// rule id yet: UX-WHO-2 says the AI cannot change the person's sentences,
/// but also "never a whole-page card"; see the proposed rule text.)
#[tokio::test]
async fn a_forced_rebuild_of_a_page_the_person_edited_waits_as_a_card_and_leaves_the_page() {
    let (db, _dir) = test_db().await;
    let before = page_with_my_line(&db, "p").await;
    let result = forced_rebuild(&db, "p", REBUILT).await;

    assert_eq!(result.outcome, WriteOutcome::Gated);
    assert!(!result.wrote);
    let card = result.revision_card_id.clone().expect("a revision card");
    assert_eq!(
        db.open_page_write_card_id("p").await.unwrap().as_deref(),
        Some(card.as_str())
    );
    let after = db.get_page("p").await.unwrap().unwrap();
    assert_eq!(after.content, before.content, "the page is left as it was");
    assert_eq!(after.version, before.version);
    assert!(after.user_edited, "the page is still the person's");
}

/// The person's sentences make the page theirs to decide on even when the
/// page is not marked edited (a sentence they accepted, say). The forced
/// rebuild waits as a card.
#[tokio::test]
async fn a_forced_rebuild_over_the_persons_sentences_waits_as_a_card_and_leaves_the_page() {
    let (db, _dir) = test_db().await;
    let before = page_with_my_line(&db, "p").await;
    db.execute_batch_for_test("UPDATE pages SET user_edited = 0 WHERE id = 'p'")
        .await;
    assert!(!db.get_page("p").await.unwrap().unwrap().user_edited);

    let result = forced_rebuild(&db, "p", REBUILT).await;

    assert_eq!(result.outcome, WriteOutcome::Gated);
    assert!(result.revision_card_id.is_some());
    let after = db.get_page("p").await.unwrap().unwrap();
    assert_eq!(after.content, before.content, "the page is left as it was");
}

/// The open cards of page `id`, from the review queue.
async fn open_cards(db: &MemoryDB, id: &str) -> Vec<wenlan_types::responses::PendingRevisionItem> {
    db.list_pending_revisions(50)
        .await
        .unwrap()
        .into_iter()
        .filter(|item| item.target_source_id == id)
        .collect()
}

/// UX-WHO-2: a page has at most one open card of a kind, and a card id names
/// the one body it was staged with. A second proposal is staged under a new
/// id and retires the first; an Accept of the first id is refused and
/// changes nothing; the first card's content is kept, not deleted.
#[tokio::test]
async fn ux_who_2_a_second_proposal_replaces_the_open_card_and_a_stale_accept_changes_nothing() {
    let (db, _dir) = test_db().await;
    let before = page_with_my_line(&db, "p").await;
    let first = forced_rebuild(&db, "p", REBUILT).await;
    let first_id = first.revision_card_id.clone().expect("a first card");
    let first_body = db
        .get_memory_contents(std::slice::from_ref(&first_id))
        .await
        .unwrap();
    let newer = "Tokio is a runtime for async Rust. Workers steal queued tasks.";
    let second = forced_rebuild(&db, "p", newer).await;

    assert_eq!(second.outcome, WriteOutcome::Gated);
    let second_id = second.revision_card_id.clone().expect("a second card");
    assert_ne!(second_id, first_id, "the newer proposal gets its own id");

    let open = open_cards(&db, "p").await;
    assert_eq!(open.len(), 1, "one open card, not two: {open:?}");
    assert_eq!(open[0].revision_source_id, second_id);
    assert!(
        open[0].revision_content.starts_with(newer),
        "the open card holds the newest content: {}",
        open[0].revision_content
    );
    assert!(db
        .list_duplicate_open_revision_cards()
        .await
        .unwrap()
        .is_empty());

    // The old card is retired, not deleted: its body is still stored.
    let replaced = db
        .replaced_page_card(&first_id)
        .await
        .unwrap()
        .expect("the first card is marked replaced");
    assert_eq!(replaced.page_id, "p");
    assert_eq!(replaced.replaced_by, second_id);
    assert_eq!(
        db.get_memory_contents(std::slice::from_ref(&first_id))
            .await
            .unwrap(),
        first_body,
        "the replaced card keeps its content"
    );
    assert!(first_body[0].starts_with("Tokio is an async runtime."));

    // Accepting the stale id is refused and changes nothing.
    let error = crate::post_write::accept_pending_revision(&db, &first_id, "you")
        .await
        .expect_err("a replaced card cannot be accepted");
    let message = error.to_string();
    assert!(
        matches!(error, WenlanError::Conflict(_)),
        "a conflict: {message}"
    );
    assert!(
        message.contains(wenlan_types::PAGE_REVISION_REPLACED) && message.contains(&second_id),
        "says it was replaced and by which card: {message}"
    );
    let after = db.get_page("p").await.unwrap().unwrap();
    assert_eq!(after.content, before.content, "the page is left as it was");
    assert_eq!(after.version, before.version);
    let open = open_cards(&db, "p").await;
    assert_eq!(open.len(), 1, "the newer card still waits: {open:?}");
    assert_eq!(open[0].revision_source_id, second_id);

    // Dismissing the stale id is refused the same way.
    let error = crate::post_write::dismiss_pending_revision(&db, &first_id, "you")
        .await
        .expect_err("a replaced card cannot be dismissed");
    assert!(error
        .to_string()
        .contains(wenlan_types::PAGE_REVISION_REPLACED));
    assert_eq!(open_cards(&db, "p").await.len(), 1);
}

/// UX-WHO-2: a card whose body the upsert stores in another form (an email
/// address is redacted) is still recognised as untouched, so a newer
/// proposal replaces it instead of adding a second open card.
#[tokio::test]
async fn ux_who_2_a_card_with_redacted_text_is_replaced_not_doubled() {
    let (db, _dir) = test_db().await;
    page_with_my_line(&db, "p").await;
    let with_email = "Tokio is an async runtime. Ask alice@example.com about workers.";
    let first = forced_rebuild(&db, "p", with_email).await;
    let first_id = first.revision_card_id.clone().expect("a first card");
    let stored = db
        .get_memory_contents(std::slice::from_ref(&first_id))
        .await
        .unwrap();
    assert!(
        !stored[0].contains("alice@example.com"),
        "the stored body is redacted: {}",
        stored[0]
    );

    let second = forced_rebuild(&db, "p", REBUILT).await;
    let second_id = second.revision_card_id.clone().expect("a second card");
    assert_ne!(second_id, first_id);
    let open = open_cards(&db, "p").await;
    assert_eq!(open.len(), 1, "one open card, not two: {open:?}");
    assert_eq!(open[0].revision_source_id, second_id);
    assert!(db.replaced_page_card(&first_id).await.unwrap().is_some());
}

/// UX-WHO-2: a forced rebuild that comes back identical, from the same
/// sources, proposes nothing: no card and no write.
#[tokio::test]
async fn ux_who_2_an_identical_forced_rebuild_stages_no_card_and_writes_nothing() {
    let (db, _dir) = test_db().await;
    let before = page_with_my_line(&db, "p").await;
    let result = forced_rebuild(&db, "p", &before.content).await;

    assert_eq!(result.outcome, WriteOutcome::Unchanged, "{result:?}");
    assert!(!result.wrote);
    assert!(result.revision_card_id.is_none());
    assert!(open_cards(&db, "p").await.is_empty());
    let after = db.get_page("p").await.unwrap().unwrap();
    assert_eq!(after.content, before.content);
    assert_eq!(after.version, before.version);
}

/// UX-WHO-2: a rewrite from sources that, once the person's lines are kept,
/// leaves the page exactly as it is proposes nothing: no card, no write.
#[tokio::test]
async fn ux_who_2_a_rewrite_that_equals_the_page_once_kept_lines_return_stages_no_card() {
    let (db, _dir) = test_db().await;
    ai_page(&db, "p", None).await;
    let mine = format!("{AI_BODY}\n\nI prefer the current-thread runtime.");
    assert!(write(&db, "p", &mine, "manual_edit", None).await.wrote);
    let before = db.get_page("p").await.unwrap().unwrap();
    // The AI's rewrite drops the person's line; keeping it gives the page back.
    let result = write(&db, "p", AI_BODY, "distill", None).await;

    assert_eq!(result.outcome, WriteOutcome::Unchanged, "{result:?}");
    assert!(!result.wrote);
    assert!(result.revision_card_id.is_none());
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("proposes no change")),
        "{:?}",
        result.warnings
    );
    assert!(open_cards(&db, "p").await.is_empty());
    let after = db.get_page("p").await.unwrap().unwrap();
    assert_eq!(after.content, before.content);
    assert_eq!(after.version, before.version);
}

/// UX-WHO-2: Original (imported) text alone does not make the page the
/// person's to decide on: a forced rebuild of a page with only AI and
/// Original sentences lands in place, and the Original sentence is kept.
#[tokio::test]
async fn ux_who_2_original_text_alone_does_not_turn_a_forced_rebuild_into_a_card() {
    let (db, _dir) = test_db().await;
    ai_page(&db, "p", None).await;
    let imported = format!("{AI_BODY} The import says hello.");
    assert!(write(&db, "p", &imported, "chat_import", None).await.wrote);
    // No ownership flag: only the sentences can make this page the person's.
    db.execute_batch_for_test("UPDATE pages SET user_edited = 0 WHERE id = 'p'")
        .await;
    let page = db.get_page("p").await.unwrap().unwrap();
    assert!(!crate::post_write::page_is_human_owned(&page));
    let view = page_sentences(&db, "p").await.unwrap();
    assert!(
        authors(&view).contains(&SentenceAuthor::Original),
        "{:?}",
        authors(&view)
    );
    assert!(!authors(&view).contains(&SentenceAuthor::Person));
    assert!(!holds_person_sentences(&db, &page).await.unwrap());

    let result = forced_rebuild(&db, "p", REBUILT).await;
    assert!(result.wrote, "{result:?}");
    assert!(result.revision_card_id.is_none());
    let after = db.get_page("p").await.unwrap().unwrap();
    assert!(
        after.content.contains("The import says hello."),
        "the Original sentence is kept: {}",
        after.content
    );
}

/// A page only the AI wrote is still rebuilt in place by a forced rebuild.
#[tokio::test]
async fn a_forced_rebuild_of_a_page_only_the_ai_wrote_lands_in_place() {
    let (db, _dir) = test_db().await;
    ai_page(&db, "p", None).await;
    let result = forced_rebuild(&db, "p", REBUILT).await;
    assert!(result.wrote);
    assert!(result.revision_card_id.is_none());
    assert_eq!(db.get_page("p").await.unwrap().unwrap().content, REBUILT);
}

/// UX-CHAT-7: a write that touched the person's sentences says so, edit by
/// edit: a rewording is dropped, a facts-changed edit waits as a proposal.
#[tokio::test]
async fn ux_chat_7_write_page_reports_the_edits_that_touch_the_persons_sentences() {
    let rewrite = "Tokio runs async tasks on a pool. Workers steal queued tasks. \
                   The multi-thread runtime is better for everyone.";

    let (db, _dir) = test_db().await;
    let before = page_with_my_line(&db, "p").await;
    let dropped = write(&db, "p", rewrite, "agent_refresh", Some(before.version)).await;
    assert!(dropped.wrote, "the AI's own sentence change lands");
    assert_eq!(
        dropped.edits_not_applied.len(),
        1,
        "{:?}",
        dropped.edits_not_applied
    );
    let edit = &dropped.edits_not_applied[0];
    assert_eq!(edit.before, "I prefer the current-thread runtime.");
    assert_eq!(
        edit.after,
        "The multi-thread runtime is better for everyone."
    );
    assert_eq!(
        edit.proposal_id, None,
        "a rewording is dropped, not proposed"
    );

    let (db, _dir) = test_db().await;
    let before = page_with_my_unsupported_line(&db, "p").await;
    let proposed = write(&db, "p", rewrite, "agent_refresh", Some(before.version)).await;
    assert_eq!(proposed.edits_not_applied.len(), 1);
    let edit = &proposed.edits_not_applied[0];
    assert_eq!(edit.before, "I prefer the current-thread runtime.[1]");
    assert_eq!(
        edit.proposal_id.as_ref(),
        proposed.sentence_proposals.first()
    );
    assert!(edit.proposal_id.is_some());
}

fn citation(locator: &str, status: &str) -> String {
    serde_json::json!([{
        "occurrence": 1, "marker": 1, "source_kind": "memory", "locator": locator,
        "score": 0.9, "status": status, "checked_by": "model"
    }])
    .to_string()
}

async fn set_memory(db: &MemoryDB, source_id: &str, content: &str, version: i64) {
    db.execute_batch_for_test(&format!(
        "UPDATE memories SET content = '{content}', version = {version} \
         WHERE source_id = '{source_id}'"
    ))
    .await;
}

#[tokio::test]
async fn citations_record_the_cited_version_and_go_stale_only_when_the_text_changes() {
    let (db, _dir) = test_db().await;
    seed_memory(&db, "mem-port", "The daemon binds port 7878 by default").await;
    db.insert_page_with_kind(
        "c",
        "Ports",
        None,
        "The daemon binds port 7878 by default.[1] Another uncited claim here.",
        None,
        None,
        &["mem-port"],
        &chrono::Utc::now().to_rfc3339(),
        "distilled",
        "confirmed",
        None,
        Some(&citation("mem-port", "verified")),
    )
    .await
    .unwrap();
    let page = db.get_page("c").await.unwrap().unwrap();
    assert_eq!(
        page.citations[0].cited_version,
        Some(1),
        "stored as mem-port@1"
    );
    assert!(page.citations[0].cited_digest.is_some());

    let view = page_sentences(&db, "c").await.unwrap();
    assert_eq!(view.sentences[0].evidence, EvidenceState::Verified);
    assert_eq!(view.sentences[0].weak, []);
    assert_eq!(view.sentences[1].weak, [WeakReason::NoCitation]);

    // A newer version with the same text still supports the citation.
    set_memory(&db, "mem-port", "The daemon binds port 7878 by default", 2).await;
    let view = page_sentences(&db, "c").await.unwrap();
    let cited = &view.sentences[0].citations[0];
    assert_eq!(
        (cited.cited_version, cited.current_version),
        (Some(1), Some(2))
    );
    assert!(!cited.stale, "unchanged text across versions is not stale");

    // A changed text makes it stale: not disproven, and no longer verified.
    set_memory(&db, "mem-port", "Wenlan listens on a unix socket only", 3).await;
    let view = page_sentences(&db, "c").await.unwrap();
    assert!(view.sentences[0].citations[0].stale);
    assert_eq!(view.sentences[0].weak, [WeakReason::Stale]);
    assert_eq!(view.sentences[0].evidence, EvidenceState::Unevaluated);

    // Rechecking that one sentence against the new text disproves it.
    let hash = view.sentences[0].hash.clone();
    let other_before = page.citations.clone();
    let rechecked = recheck_sentence(&db, "c", &hash, None).await.unwrap();
    assert_eq!(rechecked.sentence.weak, [WeakReason::Disproven]);
    assert_eq!(rechecked.sentence.evidence, EvidenceState::Unverified);
    let stored = db.get_page("c").await.unwrap().unwrap();
    assert_eq!(
        stored.citations[0].cited_version,
        Some(3),
        "rechecked against @3"
    );
    assert!(stored.citations[0].disproven);
    assert_eq!(
        stored.version, page.version,
        "a recheck is not a page version"
    );
    assert_eq!(other_before.len(), stored.citations.len());

    // Once the source says it again, a recheck restores support.
    set_memory(&db, "mem-port", "The daemon binds port 7878 by default", 4).await;
    let restored = recheck_sentence(&db, "c", &hash, None).await.unwrap();
    assert_eq!(restored.sentence.evidence, EvidenceState::Unevaluated);
    assert_eq!(restored.sentence.weak, []);
    let judge = crate::source_check::tests::Reader::new("recheck");
    let restored = recheck_sentence(&db, "c", &hash, Some(&judge))
        .await
        .unwrap();
    assert_eq!(restored.sentence.evidence, EvidenceState::Verified);
    assert_eq!(restored.sentence.weak, []);
}

async fn verified_port_page(db: &MemoryDB) {
    seed_memory(db, "mem-port", "The daemon binds port 7878 by default").await;
    db.insert_page_with_kind(
        "c",
        "Ports",
        None,
        "The daemon binds port 7878 by default.[1]",
        None,
        None,
        &["mem-port"],
        &chrono::Utc::now().to_rfc3339(),
        "distilled",
        "confirmed",
        None,
        Some(&citation("mem-port", "verified")),
    )
    .await
    .unwrap();
    let view = page_sentences(db, "c").await.unwrap();
    assert_eq!(view.sentences[0].evidence, EvidenceState::Verified);
}

#[tokio::test]
async fn ux_who_5_a_citation_to_a_superseded_hidden_memory_goes_stale() {
    let (db, _dir) = test_db().await;
    verified_port_page(&db).await;
    // A correction replaces and hides the cited memory. Its old text never
    // changed, so a digest-only check would keep calling it verified.
    seed_memory(&db, "mem-port-v2", "The daemon binds port 7979 by default").await;
    db.execute_batch_for_test(
        "UPDATE memories SET supersedes = 'mem-port', supersede_mode = 'hide', \
         pending_revision = 0 WHERE source_id = 'mem-port-v2'",
    )
    .await;
    let view = page_sentences(&db, "c").await.unwrap();
    assert!(view.sentences[0].citations[0].stale);
    assert_eq!(view.sentences[0].weak, [WeakReason::Stale]);
    assert_eq!(view.sentences[0].evidence, EvidenceState::Unevaluated);
}

#[tokio::test]
async fn ux_who_5_a_verified_citation_without_its_cited_version_is_not_shown_verified() {
    let (db, _dir) = test_db().await;
    verified_port_page(&db).await;
    // Records written before versions were stamped: a later edit to the
    // source could never show as out of date, so the verdict is unconfirmed.
    db.execute_batch_for_test(&format!(
        "UPDATE pages SET citations = '{}' WHERE id = 'c'",
        citation("mem-port", "verified")
    ))
    .await;
    let view = page_sentences(&db, "c").await.unwrap();
    assert_eq!(view.sentences[0].citations[0].cited_version, None);
    assert_eq!(view.sentences[0].evidence, EvidenceState::Unevaluated);
}

#[tokio::test]
async fn ux_who_5_one_unsupported_source_beside_a_supporting_one_is_weak_not_failing() {
    let (db, _dir) = test_db().await;
    seed_memory(&db, "mem-port", "The daemon binds port 7878 by default").await;
    seed_memory(
        &db,
        "mem-garden",
        "Completely unrelated text about gardening",
    )
    .await;
    let citations = serde_json::json!([
        {"occurrence": 1, "marker": 1, "source_kind": "memory", "locator": "mem-port",
         "score": 0.9, "status": "verified", "checked_by": "model"},
        {"occurrence": 2, "marker": 2, "source_kind": "memory", "locator": "mem-garden",
         "score": 0.0, "status": "unverified", "checked_by": "model"}
    ])
    .to_string();
    db.insert_page_with_kind(
        "m",
        "Mixed",
        None,
        "The daemon binds port 7878 by default.[1][2]",
        None,
        None,
        &["mem-port", "mem-garden"],
        &chrono::Utc::now().to_rfc3339(),
        "distilled",
        "confirmed",
        None,
        Some(&citations),
    )
    .await
    .unwrap();
    let view = page_sentences(&db, "m").await.unwrap();
    assert_eq!(view.sentences[0].evidence, EvidenceState::Verified);
    assert_eq!(view.sentences[0].weak, [WeakReason::Unsupported]);
}

#[tokio::test]
async fn an_unverified_citation_is_weak_and_a_marker_without_a_check_is_unevaluated() {
    let (db, _dir) = test_db().await;
    seed_memory(
        &db,
        "mem-x",
        "Completely unrelated source text about gardening",
    )
    .await;
    db.insert_page_with_kind(
        "u",
        "U",
        None,
        "The daemon binds port 7878 by default.[1] Second claim cites nothing stored.[2]",
        None,
        None,
        &["mem-x"],
        &chrono::Utc::now().to_rfc3339(),
        "distilled",
        "confirmed",
        None,
        Some(&citation("mem-x", "unverified")),
    )
    .await
    .unwrap();
    let view = page_sentences(&db, "u").await.unwrap();
    assert_eq!(view.sentences[0].weak, [WeakReason::Unsupported]);
    assert_eq!(view.sentences[0].evidence, EvidenceState::Unverified);
    assert_eq!(view.sentences[1].citations[0].status, "unevaluated");
    assert_eq!(view.sentences[1].evidence, EvidenceState::Unevaluated);
}

#[tokio::test]
async fn migration_145_is_idempotent_on_an_upgraded_database() {
    let (db, dir) = crate::db::tests::test_db_at(144).await;
    drop(db);
    for _ in 0..2 {
        let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
            .await
            .unwrap();
        let found = db
            .scalar_for_test(
                "SELECT
                    (SELECT COUNT(*) FROM sqlite_master WHERE name = 'sentence_history')
                  + (SELECT user_version FROM pragma_user_version)",
            )
            .await;
        assert_eq!(found, 1 + i64::from(crate::db::SCHEMA_VERSION));
    }
}

#[tokio::test]
async fn an_authored_note_no_person_touched_is_the_ais() {
    // A note an agent writes with no sources lands as `authored`; until a
    // person edits it, its sentences are the agent's, so a version-checked
    // agent write lands on them.
    let (db, _dir) = test_db().await;
    seed_memory(&db, "mem-tokio", "Tokio runs async tasks").await;
    db.insert_page_with_kind(
        "agent_note",
        "Agent note",
        None,
        AI_BODY,
        None,
        None,
        &[],
        &chrono::Utc::now().to_rfc3339(),
        "authored",
        "confirmed",
        None,
        None,
    )
    .await
    .unwrap();
    let page = db.get_page("agent_note").await.unwrap().unwrap();
    assert!(!page.user_edited);
    let view = page_sentences(&db, "agent_note").await.unwrap();
    assert!(view
        .sentences
        .iter()
        .all(|s| s.author == SentenceAuthor::Ai && !s.protected));

    // This older `create` row does not say who made the page, and an edit
    // says only that the person edited it: their own line is theirs, the rest
    // stays unattributed (and protected, the page now being theirs).
    let mine = format!("{AI_BODY} I keep this line.");
    assert!(
        write(&db, "agent_note", &mine, "manual_edit", None)
            .await
            .wrote
    );
    let view = page_sentences(&db, "agent_note").await.unwrap();
    assert_eq!(
        authors(&view),
        [
            SentenceAuthor::Unknown,
            SentenceAuthor::Unknown,
            SentenceAuthor::Person
        ]
    );
    assert!(view.sentences.iter().all(|s| s.protected));
}

/// An authored page created by `actor` (`unknown` is the person in the app).
async fn authored_page(db: &MemoryDB, id: &str, actor: &str) -> Page {
    db.insert_page_with_basis(
        id,
        "Authored",
        None,
        AI_BODY,
        None,
        None,
        &[],
        &chrono::Utc::now().to_rfc3339(),
        "authored",
        "confirmed",
        None,
        None,
        &[],
        actor,
        None,
        &[],
        None,
    )
    .await
    .unwrap();
    db.get_page(id).await.unwrap().unwrap()
}

#[tokio::test]
async fn ux_who_2_a_forced_rebuild_of_an_authored_page_waits_only_when_the_person_wrote_it() {
    let (db, _dir) = test_db().await;
    seed_memory(&db, "mem-tokio", "Tokio runs async tasks").await;
    authored_page(&db, "codex_note", "codex").await;
    let result = forced_rebuild(&db, "codex_note", REBUILT).await;
    assert!(
        result.wrote && result.revision_card_id.is_none(),
        "{result:?}"
    );
    assert_eq!(
        db.get_page("codex_note").await.unwrap().unwrap().content,
        REBUILT
    );

    // The person made it, an older row does not say who did, or a member's AI
    // tool did: the page waits for the person.
    for (id, actor, sql) in [
        ("mine", "unknown", ""),
        (
            "older",
            "codex",
            "UPDATE page_history SET edited_by = 'create' WHERE page_id = 'older'",
        ),
        (
            "member",
            "codex",
            "UPDATE page_history SET edited_by = 'shared_ai:ben' WHERE page_id = 'member'",
        ),
        (
            "seeded",
            "codex",
            "UPDATE page_history SET edited_by = 'migration_87' WHERE page_id = 'seeded'",
        ),
        // The person's own note file, as older Wenlans recorded it.
        (
            "note_file",
            "codex",
            "UPDATE page_history SET actor = 'fs_edit' WHERE page_id = 'note_file'",
        ),
        ("terminal", "wenlan-cli", ""),
        // A Space's rules, which Wenlan writes once the person accepts them.
        ("accepted_rules", "wenlan-skills", ""),
        (
            "unnamed",
            "codex",
            "UPDATE page_history SET actor = NULL WHERE page_id = 'unnamed'",
        ),
    ] {
        authored_page(&db, id, actor).await;
        db.execute_batch_for_test(sql).await;
        let result = forced_rebuild(&db, id, REBUILT).await;
        assert!(
            !result.wrote && result.revision_card_id.is_some(),
            "{id}: {result:?}"
        );
        assert_eq!(db.get_page(id).await.unwrap().unwrap().content, AI_BODY);
    }

    // A member's AI tool changed the AI's own page: only the change log names
    // the member, and the page still waits.
    for (id, tool, waits) in [("ours", "codex", false), ("bens", "claude@team.ben", true)] {
        authored_page(&db, id, "codex").await;
        let edited = "Tokio runs async tasks. Ben's tool wrote this.";
        let page = db.get_page(id).await.unwrap().unwrap();
        let source_revision = db.get_page_source_revision(id).await.unwrap();
        let landed = page_write(
            &db,
            PageWrite::AgentUpdate {
                page_id: id,
                req: UpdatePageRequest {
                    content: edited.to_string(),
                    source_memory_ids: page.source_memory_ids.clone(),
                    expected_version: Some(page.version),
                    caller_id: None,
                    operation_id: None,
                },
                agent: Some(tool),
                expected_source_revision: source_revision,
                knowledge_path: None,
                basis: Default::default(),
                citations: None,
            },
        )
        .await
        .unwrap();
        assert!(landed.wrote, "{id}: {landed:?}");
        let result = forced_rebuild(&db, id, REBUILT).await;
        assert_eq!(result.revision_card_id.is_some(), waits, "{id}: {result:?}");
    }

    // Taking text out leaves only the AI's sentences: the log says who did it.
    for (writer, agent, waits) in [
        ("agent_refresh", "codex", false),
        ("agent_refresh", "wenlan-cli", true),
        ("agent_refresh", "", true),
        ("own_device", "", true),
        ("shared_person:ben", "", true),
        (crate::post_write::PERSON_ASKED, "codex", true),
        (crate::skill_grow::RULE_SAVE, "codex", true),
        ("revision_accept", "", true),
    ] {
        let id = format!("cut_{}_{agent}", writer.replace(':', "_"));
        authored_page(&db, &id, "codex").await;
        db.execute_batch_for_test(&format!(
            "UPDATE pages SET changelog = \
             '[{{\"version\":2,\"at\":1,\"edited_by\":\"{writer}\",\"agent\":\"{agent}\"}}]' WHERE id = '{id}'"
        ))
        .await;
        let result = forced_rebuild(&db, &id, REBUILT).await;
        assert_eq!(
            result.revision_card_id.is_some(),
            waits,
            "{writer} {agent}: {result:?}"
        );
    }
}

#[tokio::test]
async fn an_ai_tools_page_stays_the_ais_after_the_person_edits_one_line() {
    // Seeing a page does not make it yours: the person's first edit makes
    // only what they changed theirs.
    let (db, _dir) = test_db().await;
    seed_memory(&db, "mem-tokio", "Tokio runs async tasks").await;
    authored_page(&db, "codex_note", "codex").await;
    let rows = db.list_page_history("codex_note", 10).await.unwrap();
    assert_eq!(rows[0].edited_by, "agent_create");
    let edited = "Tokio runs many async tasks. Workers steal queued tasks.";
    assert!(
        write(&db, "codex_note", edited, "manual_edit", None)
            .await
            .wrote
    );
    let view = page_sentences(&db, "codex_note").await.unwrap();
    assert_eq!(
        authors(&view),
        [SentenceAuthor::Person, SentenceAuthor::Ai],
        "the untouched sentence is still the AI tool's"
    );
    assert!(
        !view.sentences[1].protected,
        "so the AI can still update it"
    );
}

#[tokio::test]
async fn a_page_the_person_creates_in_the_app_is_theirs_from_birth() {
    let (db, _dir) = test_db().await;
    authored_page(&db, "my_note", "unknown").await;
    let rows = db.list_page_history("my_note", 10).await.unwrap();
    assert_eq!(rows[0].edited_by, "person_create");
    assert_eq!(
        crate::page_history::kind_of_edit(&rows[0].edited_by),
        wenlan_types::responses::PageHistoryKind::PersonEdit
    );
    let view = page_sentences(&db, "my_note").await.unwrap();
    assert!(view
        .sentences
        .iter()
        .all(|s| s.author == SentenceAuthor::Person && s.protected));
}

#[tokio::test]
async fn undoing_an_ai_write_puts_back_only_its_untouched_sentences_as_the_ais() {
    let (db, _dir) = test_db().await;
    let mine = page_with_my_line(&db, "p").await;
    assert!(
        mine.human_edited_at.is_some(),
        "the person's save counts as their edit"
    );
    // The AI rewrites its first sentence, drops its second, and adds one.
    let rewrite = "Tokio runs async tasks on a pool. I prefer the current-thread runtime. \
                   Tokio has timers.";
    let result = write(&db, "p", rewrite, "agent_refresh", Some(mine.version)).await;
    assert!(result.wrote);
    let ai = db.get_page("p").await.unwrap().unwrap();
    assert_eq!(ai.content, rewrite);
    assert_eq!(
        ai.human_edited_at, mine.human_edited_at,
        "an AI write is not the person's edit"
    );
    let view = page_sentences(&db, "p").await.unwrap();
    let last = view.last_ai_update.expect("the AI wrote last");
    assert_eq!(last.version, ai.version);
    assert_eq!(
        last.changed_sentences, 3,
        "changed one, removed one, added one"
    );
    assert_eq!(last.changes.len(), 3, "one entry per counted sentence");
    let changed: Vec<_> = last
        .changes
        .iter()
        .filter(|c| c.kind == wenlan_types::authorship::SentenceChangeKind::Changed)
        .collect();
    assert!(!changed.is_empty(), "{:?}", last.changes);
    for change in &changed {
        assert!(
            view.sentences
                .iter()
                .any(|s| Some(&s.hash) == change.hash.as_ref()),
            "a changed sentence is found in the sentences list: {change:?}"
        );
        assert!(change.before.is_some());
    }
    let rows = db.list_page_history("p", 10).await.unwrap();
    assert_eq!(
        crate::page_history::changed_sentences_at(&rows, ai.version),
        Some(3)
    );

    // The person touches the AI's new sentence; the undo leaves it alone.
    let touched = "Tokio runs async tasks on a pool. I prefer the current-thread runtime. \
                   Tokio has timers and intervals.";
    assert!(write(&db, "p", touched, "manual_edit", None).await.wrote);
    let person_version = db.get_page("p").await.unwrap().unwrap().version;

    let undone = revert_ai_write(&db, "p", ai.version, None).await.unwrap();
    assert_eq!((undone.reverted, undone.skipped), (2, 1));
    let after = db.get_page("p").await.unwrap().unwrap();
    assert_eq!(undone.version, after.version);
    assert_eq!(
        after.content,
        "Tokio runs async tasks. Workers steal queued tasks. I prefer the current-thread runtime. \
         Tokio has timers and intervals."
    );
    let view = page_sentences(&db, "p").await.unwrap();
    assert_eq!(
        authors(&view),
        [
            SentenceAuthor::Ai,
            SentenceAuthor::Ai,
            SentenceAuthor::Person,
            SentenceAuthor::Person
        ],
        "what the undo put back stays the AI's; undoing never makes text yours"
    );
    let ops: Vec<String> = db
        .list_sentence_history("page", "p")
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.op)
        .collect();
    assert!(ops.iter().any(|op| op == "sentence.revert"));

    assert!(matches!(
        revert_ai_write(&db, "p", person_version, None).await,
        Err(WenlanError::Conflict(m)) if m.starts_with("not_an_ai_write")
    ));
    assert!(matches!(
        revert_ai_write(&db, "p", 9_999, None).await,
        Err(WenlanError::NotFound(_))
    ));
    assert!(matches!(
        revert_ai_write(&db, "nope", 1, None).await,
        Err(WenlanError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_page_only_the_ai_wrote_has_no_person_edit_time() {
    let (db, _dir) = test_db().await;
    let page = ai_page(&db, "p", None).await;
    assert_eq!(page.human_edited_at, None);
    let view = page_sentences(&db, "p").await.unwrap();
    let last = view.last_ai_update.expect("the AI wrote the page");
    assert_eq!(last.version, page.version);
    assert_eq!(last.changed_sentences, 2, "both sentences are new");
    // Undoing the write that made the page would empty it, so it is marked
    // and the app offers no Undo there.
    assert!(revert_ai_write(&db, "p", page.version, None).await.is_err());
    assert!(last.created_page, "the AI made this page");

    // The oldest row kept is not version 1: earlier versions are missing,
    // so this AI write did not make the page.
    ai_page(&db, "q", None).await;
    db.execute_batch_for_test(
        "UPDATE page_history SET version = 3 WHERE page_id = 'q';
         UPDATE pages SET version = 3 WHERE id = 'q';",
    )
    .await;
    let view = page_sentences(&db, "q").await.unwrap();
    let last = view.last_ai_update.expect("the AI wrote version 3");
    assert_eq!(last.version, 3);
    assert!(!last.created_page, "older versions are only missing");
}

#[tokio::test]
async fn migration_148_keeps_every_sentence_history_row_and_admits_revert() {
    let (db, dir) = crate::db::tests::test_db_at(147).await;
    let page = ai_page(&db, "p", None).await;
    let hash = crate::authorship::sentence_units(&page.content)[0]
        .hash
        .clone();
    flag_sentence(&db, "p", &hash, Some("不對")).await.unwrap();
    drop(db);
    for _ in 0..2 {
        let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
            .await
            .unwrap();
        let entries = db.list_sentence_history("page", "p").await.unwrap();
        assert_eq!(entries.len(), 1, "the flag survives the rebuild");
        assert_eq!(entries[0].op, "sentence.flag");
        db.append_sentence_history(NewHistoryEntry {
            ts: 1,
            tx: "tx_m148",
            actor: &person(),
            op: OP_SENTENCE_REVERT,
            target: &page_target("q"),
            version: Some(1),
            why: None,
            text: None,
            digest_before: None,
            digest_after: None,
            data: &serde_json::json!({}),
        })
        .await
        .unwrap();
    }
}

// ---------------------------------------------------------------------------
// 「不對」 → ask the AI (UX-WHO-3): the AI's fix is still a proposal.
// ---------------------------------------------------------------------------

/// A model that answers one fixed text and keeps every prompt it was sent.
struct FixModel {
    answer: Option<String>,
    prompts: std::sync::Mutex<Vec<String>>,
}

impl FixModel {
    fn answering(answer: &str) -> Self {
        Self {
            answer: Some(answer.to_string()),
            prompts: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> usize {
        self.prompts.lock().unwrap().len()
    }
}

#[async_trait::async_trait]
impl crate::llm_provider::LlmProvider for FixModel {
    async fn generate(
        &self,
        request: crate::llm_provider::LlmRequest,
    ) -> Result<String, crate::llm_provider::LlmError> {
        self.prompts.lock().unwrap().push(request.user_prompt);
        self.answer
            .clone()
            .ok_or_else(|| crate::llm_provider::LlmError::InferenceFailed("boom".into()))
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "fix-model"
    }
    fn backend(&self) -> crate::llm_provider::LlmBackend {
        crate::llm_provider::LlmBackend::OnDevice
    }
}

/// An AI page whose first sentence cites a verified memory.
async fn cited_ai_page(db: &MemoryDB, id: &str) -> Page {
    seed_memory(db, "mem-port", "The daemon binds port 7878 by default").await;
    db.insert_page_with_kind(
        id,
        "Ports",
        None,
        "The daemon binds port 7979 by default.[1] It starts at login.",
        None,
        None,
        &["mem-port"],
        &chrono::Utc::now().to_rfc3339(),
        "distilled",
        "confirmed",
        None,
        Some(&citation("mem-port", "verified")),
    )
    .await
    .unwrap();
    db.get_page(id).await.unwrap().unwrap()
}

fn pending_for<'a>(view: &'a PageSentencesResponse, hash: &str) -> Vec<&'a SentenceProposal> {
    view.proposals
        .iter()
        .filter(|p| p.sentence_hash == hash && p.status == SentenceProposalStatus::Pending)
        .collect()
}

#[tokio::test]
async fn asking_the_ai_files_one_pending_proposal_grounded_in_the_cited_source() {
    let (db, _dir) = test_db().await;
    let page = cited_ai_page(&db, "p").await;
    let hash = crate::authorship::sentence_units(&page.content)[0]
        .hash
        .clone();
    flag_sentence(&db, "p", &hash, Some("wrong port"))
        .await
        .unwrap();
    let model = FixModel::answering(
        "<think>check</think>```json\n{\"action\":\"rewrite\",\
         \"text\":\"The daemon binds port 7878 by default.\"}\n```",
    );

    let outcome = ask_ai_to_fix(&db, &model, "p", &hash, Some("wrong port"))
        .await
        .unwrap();
    assert!(
        matches!(outcome, FlagFixOutcome::Proposed(_)),
        "{outcome:?}"
    );
    let prompt = model.prompts.lock().unwrap()[0].clone();
    assert!(
        prompt.contains("The daemon binds port 7878 by default"),
        "{prompt}"
    );
    assert!(prompt.contains("wrong port"), "{prompt}");
    assert!(
        !prompt.contains("[1]"),
        "markers stay out of the prompt: {prompt}"
    );

    let view = page_sentences(&db, "p").await.unwrap();
    let pending = pending_for(&view, &hash);
    assert_eq!(pending.len(), 1, "{:?}", view.proposals);
    let proposal = pending[0];
    assert_eq!(proposal.after, "The daemon binds port 7878 by default.[1]");
    assert_eq!(proposal.why.as_deref(), Some("wrong port"));
    assert_eq!(proposal.actor.kind, ActorKind::Ai);
    assert_eq!(proposal.reason, None);
    // Nothing landed: the page is as it was until the person accepts.
    assert_eq!(view.version, page.version);
    assert_eq!(
        view.sentences[0].text,
        "The daemon binds port 7979 by default.[1]"
    );
    assert!(view.sentences[0].flagged);

    // Asking again for the same fix files nothing twice.
    let again = ask_ai_to_fix(&db, &model, "p", &hash, Some("wrong port"))
        .await
        .unwrap();
    assert_eq!(again, FlagFixOutcome::Skipped("already_proposed"));
    assert_eq!(
        pending_for(&page_sentences(&db, "p").await.unwrap(), &hash).len(),
        1
    );

    // Accepting it lands the fix with its citation kept.
    let accepted = accept_sentence_proposal(&db, "p", &proposal.id, None, None)
        .await
        .unwrap();
    let page = db.get_page("p").await.unwrap().unwrap();
    assert!(accepted.version > view.version);
    assert!(page
        .content
        .starts_with("The daemon binds port 7878 by default.[1] "));
}

#[tokio::test]
async fn the_fix_uses_a_fixed_why_when_the_person_gave_none_and_may_propose_deleting() {
    let (db, _dir) = test_db().await;
    let page = cited_ai_page(&db, "p").await;
    let hash = crate::authorship::sentence_units(&page.content)[0]
        .hash
        .clone();
    flag_sentence(&db, "p", &hash, None).await.unwrap();
    let model = FixModel::answering("{\"action\":\"delete\"}");
    let outcome = ask_ai_to_fix(&db, &model, "p", &hash, None).await.unwrap();
    assert!(
        matches!(outcome, FlagFixOutcome::ProposedDeletion(_)),
        "{outcome:?}"
    );
    let view = page_sentences(&db, "p").await.unwrap();
    let pending = pending_for(&view, &hash);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].after, "");
    assert_eq!(pending[0].why.as_deref(), Some(fix::DEFAULT_FIX_WHY));
}

#[tokio::test]
async fn no_model_or_no_supported_fix_leaves_only_the_flag() {
    let (db, _dir) = test_db().await;
    let page = cited_ai_page(&db, "p").await;
    let hash = crate::authorship::sentence_units(&page.content)[0]
        .hash
        .clone();
    flag_sentence(&db, "p", &hash, Some("wrong port"))
        .await
        .unwrap();

    // No model configured: the route finds no provider at all.
    assert!(fix_provider(None, None, None, None).is_none());
    // A model that is there but not available, one that fails, one that says
    // the sources show no fix, and one that answers nonsense.
    let unavailable = crate::llm_provider::MockProvider::unavailable();
    assert_eq!(
        ask_ai_to_fix(&db, &unavailable, "p", &hash, None)
            .await
            .unwrap(),
        FlagFixOutcome::Skipped("model_unavailable")
    );
    let failing = FixModel {
        answer: None,
        prompts: std::sync::Mutex::new(Vec::new()),
    };
    assert_eq!(
        ask_ai_to_fix(&db, &failing, "p", &hash, None)
            .await
            .unwrap(),
        FlagFixOutcome::Skipped("model_error")
    );
    let none = FixModel::answering("{\"action\":\"none\"}");
    assert_eq!(
        ask_ai_to_fix(&db, &none, "p", &hash, None).await.unwrap(),
        FlagFixOutcome::NoFix
    );
    let two = FixModel::answering(
        "{\"action\":\"rewrite\",\"text\":\"Port 7878.\\nIt also says hello.\"}",
    );
    assert_eq!(
        ask_ai_to_fix(&db, &two, "p", &hash, None).await.unwrap(),
        FlagFixOutcome::Skipped("unusable_answer")
    );
    let view = page_sentences(&db, "p").await.unwrap();
    assert!(view.proposals.is_empty(), "{:?}", view.proposals);
    assert!(view.sentences[0].flagged, "the flag stays as it is");

    // An uncited sentence flagged with no note gives the model nothing to
    // ground a fix on, so it is not asked.
    let other = crate::authorship::sentence_units(&page.content)[1]
        .hash
        .clone();
    flag_sentence(&db, "p", &other, None).await.unwrap();
    let model = FixModel::answering("{\"action\":\"rewrite\",\"text\":\"It starts at boot.\"}");
    assert_eq!(
        ask_ai_to_fix(&db, &model, "p", &other, None).await.unwrap(),
        FlagFixOutcome::Skipped("nothing_to_ground")
    );
    assert_eq!(model.calls(), 0);
}

#[tokio::test]
async fn a_flagged_sentence_of_the_persons_gets_the_fix_without_a_facts_changed_reason() {
    let (db, _dir) = test_db().await;
    let page = page_with_my_line(&db, "p").await;
    let mine = crate::authorship::sentence_units(&page.content)[2]
        .hash
        .clone();
    let model = FixModel::answering(
        "{\"action\":\"rewrite\",\"text\":\"I prefer the multi-thread runtime.\"}",
    );
    let note = "I switched to the multi-thread runtime";

    // Not flagged yet: no fix is asked for, and a reasonless proposal from an
    // agent is still refused.
    assert_eq!(
        ask_ai_to_fix(&db, &model, "p", &mine, Some(note))
            .await
            .unwrap(),
        FlagFixOutcome::Skipped("not_flagged")
    );
    assert_eq!(model.calls(), 0);
    let agent_ask = SentenceProposeRequest {
        sentence_hash: mine.clone(),
        text: "I prefer the multi-thread runtime.".into(),
        why: None,
        reason: None,
        expected_version: None,
    };
    assert!(matches!(
        propose_sentence(&db, "p", &agent_ask, "claude-code").await,
        Err(WenlanError::Validation(m)) if m.starts_with("reason_required")
    ));

    flag_sentence(&db, "p", &mine, Some(note)).await.unwrap();
    // The flag opens the way for the AI's fix only, never for any agent.
    assert!(matches!(
        propose_sentence(&db, "p", &agent_ask, "claude-code").await,
        Err(WenlanError::Validation(m)) if m.starts_with("reason_required")
    ));
    let outcome = ask_ai_to_fix(&db, &model, "p", &mine, Some(note))
        .await
        .unwrap();
    assert!(
        matches!(outcome, FlagFixOutcome::Proposed(_)),
        "{outcome:?}"
    );
    let view = page_sentences(&db, "p").await.unwrap();
    let sentence = &view.sentences[2];
    assert!(sentence.protected && sentence.author == SentenceAuthor::Person);
    let pending = pending_for(&view, &mine);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].after, "I prefer the multi-thread runtime.");
    assert_eq!(pending[0].why.as_deref(), Some(note));
    assert_eq!(view.version, page.version, "nothing lands before accept");

    // Once the sentence changes, the old flag no longer stands.
    let edited = format!("{AI_BODY} I prefer no runtime at all.");
    assert!(write(&db, "p", &edited, "manual_edit", None).await.wrote);
    let changed = crate::authorship::sentence_units(&edited)[2].hash.clone();
    assert_eq!(
        ask_ai_to_fix(&db, &model, "p", &changed, Some(note))
            .await
            .unwrap(),
        FlagFixOutcome::Skipped("not_flagged")
    );
}

#[tokio::test]
async fn the_fix_follows_a_pinned_everyday_source_and_never_crosses_it() {
    use crate::llm_provider::{LlmProvider, MockProvider};
    use crate::refinery::EverydaySource;
    let api: Arc<dyn LlmProvider> = Arc::new(MockProvider::new("api"));
    let local: Arc<dyn LlmProvider> = Arc::new(MockProvider::new("local"));
    let down: Arc<dyn LlmProvider> = Arc::new(MockProvider::unavailable());
    let picked = fix_provider(None, Some(&down), None, Some(&local)).unwrap();
    assert!(Arc::ptr_eq(picked, &local), "no pin: first available");
    let picked = fix_provider(None, Some(&api), None, Some(&local)).unwrap();
    assert!(Arc::ptr_eq(picked, &api));
    let picked = fix_provider(
        Some(EverydaySource::OnDevice),
        Some(&api),
        None,
        Some(&local),
    );
    assert!(Arc::ptr_eq(picked.unwrap(), &local), "the pin wins");
    assert!(
        fix_provider(
            Some(EverydaySource::External),
            Some(&api),
            None,
            Some(&local)
        )
        .is_none(),
        "a pinned source that is not there means no fix"
    );
}

/// An agent's version-checked write naming itself, as the refresh route
/// sends it (`x-agent-name`).
async fn named_agent_write(db: &MemoryDB, id: &str, content: &str, agent: &str) {
    let revision = db.get_page_source_revision(id).await.unwrap();
    let version = db.get_page(id).await.unwrap().unwrap().version;
    let result = crate::post_write::page_write(
        db,
        crate::post_write::PageWrite::AgentUpdate {
            page_id: id,
            req: UpdatePageRequest {
                content: content.to_string(),
                source_memory_ids: vec!["mem-tokio".to_string()],
                expected_version: Some(version),
                caller_id: None,
                operation_id: None,
            },
            agent: Some(agent),
            expected_source_revision: revision,
            knowledge_path: None,
            basis: crate::db::BasisWrite {
                actor: agent.to_string(),
                ..crate::db::BasisWrite::default()
            },
            citations: None,
        },
    )
    .await
    .unwrap();
    assert!(result.wrote);
}

#[tokio::test]
async fn ux_who_9_each_ai_sentence_names_the_tool_that_last_wrote_it() {
    let (db, _dir) = test_db().await;
    seed_memory(&db, "mem-tokio", "Tokio runs async tasks").await;
    authored_page(&db, "p", "codex").await;
    named_agent_write(
        &db,
        "p",
        "Tokio runs async tasks. Workers steal many queued tasks.",
        "claude-code",
    )
    .await;
    let view = page_sentences(&db, "p").await.unwrap();
    let tools: Vec<Option<&str>> = view
        .sentences
        .iter()
        .map(|s| s.writer_tool.as_deref())
        .collect();
    assert_eq!(
        tools,
        [Some("codex"), Some("claude-code")],
        "the untouched sentence keeps the tool that made the page"
    );
    // The person's own line names no tool.
    write(
        &db,
        "p",
        "Tokio runs async tasks for me. Workers steal many queued tasks.",
        "manual_edit",
        None,
    )
    .await;
    let view = page_sentences(&db, "p").await.unwrap();
    assert_eq!(view.sentences[0].author, SentenceAuthor::Person);
    assert_eq!(view.sentences[0].writer_tool, None);
    assert_eq!(
        view.sentences[1].writer_tool.as_deref(),
        Some("claude-code")
    );
}

#[tokio::test]
async fn ux_who_9_an_ai_sentence_whose_tool_was_not_kept_names_none() {
    let (db, _dir) = test_db().await;
    // Written in the background with no AI tool behind it.
    ai_page(&db, "p", None).await;
    let view = page_sentences(&db, "p").await.unwrap();
    assert!(view
        .sentences
        .iter()
        .all(|s| s.author == SentenceAuthor::Ai && s.writer_tool.is_none()));
}

/// When the new decision took the old one's place in the page's sources, it has
/// the old one's number, also where another sentence still cites the old one.
#[tokio::test]
async fn ux_hand_7_a_corrected_sentence_takes_the_replaced_decisions_number() {
    let (db, _dir) = test_db().await;
    let mut page = ai_page(&db, "page_shared_cite", None).await;
    page.content = "Launch is in March [1]. Tickets are free [1].".into();
    page.citations = [1, 2]
        .map(|occurrence: u32| {
            serde_json::from_value(serde_json::json!({
                "occurrence": occurrence, "marker": 1, "source_kind": "memory",
                "locator": "march", "score": 1.0, "status": "verified"
            }))
            .unwrap()
        })
        .into();
    let hash = authorship::sentence_units(&page.content)[0].hash.clone();
    let corrected = |sources: &[&str], replaced: &[&str]| {
        let owned = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        body_with_replaced_sentence(
            &page,
            &hash,
            "Launch is in April.",
            &owned(sources),
            "april",
            &owned(replaced),
        )
        .unwrap()
    };

    let (body, citations) = corrected(&["april"], &["march"]);
    assert_eq!(body, "Launch is in April [1]. Tickets are free [1].");
    let records: Vec<PageCitation> = serde_json::from_str(&citations.unwrap().0).unwrap();
    let seen: Vec<_> = records
        .iter()
        .map(|c| (c.occurrence, c.marker, c.locator.as_str()))
        .collect();
    assert_eq!(seen, [(1, 1, "april"), (2, 1, "march")]);

    // Another source that is gone keeps its number to itself.
    let (body, _) = corrected(&["april"], &[]);
    assert_eq!(body, "Launch is in April. Tickets are free [1].");
}

/// A decision the page did not cite yet joins its sources at the end, and the
/// corrected sentence cites it there; the others keep their records.
#[tokio::test]
async fn ux_hand_7_a_corrected_sentence_cites_a_decision_new_to_the_page() {
    let (db, _dir) = test_db().await;
    let mut page = ai_page(&db, "page_new_cite", None).await;
    page.content = "Tea is green [2]. Launch is in March [1]. Tea is hot [2].".into();
    let record = |occurrence: u32, marker: u32, locator: &str| -> PageCitation {
        serde_json::from_value(serde_json::json!({
            "occurrence": occurrence, "marker": marker, "source_kind": "memory",
            "locator": locator, "score": 1.0, "status": "verified"
        }))
        .unwrap()
    };
    page.citations = vec![
        record(1, 2, "tea"),
        record(2, 1, "march"),
        record(3, 2, "tea"),
    ];
    let sources = ["march", "tea", "april"].map(String::from);
    let hash = authorship::sentence_units(&page.content)[1].hash.clone();

    let after = "Launch is in April.";
    let (body, citations) =
        body_with_replaced_sentence(&page, &hash, after, &sources, "april", &[]).unwrap();

    assert_eq!(
        body,
        "Tea is green [2]. Launch is in April [3]. Tea is hot [2]."
    );
    let records: Vec<PageCitation> = serde_json::from_str(&citations.unwrap().0).unwrap();
    let seen: Vec<_> = records
        .iter()
        .map(|c| {
            (
                c.occurrence,
                c.marker,
                c.locator.as_str(),
                c.status.as_str(),
            )
        })
        .collect();
    let expected = [
        (1, 2, "tea", "verified"),
        (2, 3, "april", "unevaluated"),
        (3, 2, "tea", "verified"),
    ];
    assert_eq!(seen, expected);

    // Without records nothing says which source [1] means here.
    page.citations = Vec::new();
    let sources = ["april", "tea"].map(String::from);
    page.content = "Tea is hot [1]. Launch is in March [2].".into();
    let hash = authorship::sentence_units(&page.content)[1].hash.clone();
    let (body, _) =
        body_with_replaced_sentence(&page, &hash, after, &sources, "april", &[]).unwrap();
    assert_eq!(body, "Tea is hot [1]. Launch is in April.");
}
