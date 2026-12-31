// SPDX-License-Identifier: Apache-2.0
//! A changed decision reaches the pages that say the old one, one sentence at
//! a time, through the automatic refresh.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::check_next;
use crate::db::derived_space::SpaceFacts;
use crate::db::tests::test_db;
use crate::db::MemoryDB;
use crate::llm_provider::{LlmBackend, LlmError, LlmProvider, LlmRequest};
use crate::prompts::PromptRegistry;
use crate::refinery::run_redistill_page_slice;

const BODY: &str = "Our banner says the living library.\n\n\
    Pages are Markdown files.  They sync  oddly spaced.\n\n- Teams come second [1]\n";
const FIXED: &str = "Our banner says one brain for you.\n\n\
    Pages are Markdown files.  They sync  oddly spaced.\n\n- Teams come second [1]\n";
const ANSWER: &str = r#"{"contradicted": [{"sentence": 0, "point": 0, "now": "one brain", "changes": [{"was": "the living library", "becomes": "one brain for you"}]}]}"#;

/// What it adds to a page when a new memory joins.
const ADDS: &str = "The new banner is blue.";
/// That, as it stands on the page when the page's own first source says it.
const ADDED: &str = "\n\nThe new banner is blue [1].";

/// A model that is set up and does not answer.
const DOWN: &str = "down";
const NOTHING: &str = r#"{"contradicted": []}"#;

/// Answers the sentence check with `reply`, and any other call with a whole
/// new page, so a whole-page rewrite would show.
struct Model {
    reply: &'static str,
    checks: Mutex<Vec<String>>,
    /// Calls to add something, this turn.
    calls: Mutex<usize>,
}

/// Shares the page's words and is about something else.
const STRAY: &str = "The banner printer is out of paper.";

/// Fits only a page that says [`ADDS`].
const FOLLOWS: &str = "Blue banner paint costs nine euros.";

const UNREAD: &str = "The banner came up in a long talk.";

#[async_trait]
impl LlmProvider for Model {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        if matches!(request.label.as_deref(), Some("page_fit" | "add_to_page")) {
            *self.calls.lock().unwrap() += 1;
        }
        if self.reply == DOWN {
            return Err(LlmError::InferenceFailed("rate limited".into()));
        }
        match request.label.as_deref() {
            Some("things_read_page") => {}
            Some("page_fit") => {
                if request.user_prompt.contains(UNREAD) {
                    return Ok("I cannot tell.".into());
                }
                let asked = &request.user_prompt;
                let follows = asked.contains(FOLLOWS) && !asked.contains(ADDS);
                assert!(
                    !(asked.contains(FOLLOWS) && asked.contains(ADDS)),
                    "{asked}"
                );
                let stray = asked.contains(STRAY) || follows;
                return Ok(crate::page_fit::answer(&request.user_prompt, !stray));
            }
            Some("add_to_page") => return Ok(format!("NEW\n{ADDS}")),
            _ => return Ok("A page rewritten whole [1].".into()),
        }
        self.checks.lock().unwrap().push(request.user_prompt);
        if self.reply == SHARES {
            let _ = super::SHARED.try_with(|shared| shared.store(true, Ordering::SeqCst));
            return Ok(TYPED_ANSWER.into());
        }
        Ok(self.reply.into())
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "scripted"
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::OnDevice
    }
    fn corrects_sentences(&self) -> bool {
        true
    }
}

async fn save(db: &MemoryDB, id: &str, text: &str, kind: &str, replaces: Option<&str>) {
    save_in(db, id, text, kind, replaces, Some("wenlan")).await;
}

async fn save_in(
    db: &MemoryDB,
    id: &str,
    text: &str,
    kind: &str,
    replaces: Option<&str>,
    space: Option<&str>,
) {
    db.upsert_documents(vec![crate::sources::RawDocument {
        source: "memory".into(),
        source_id: id.into(),
        title: id.into(),
        content: text.into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some(kind.into()),
        space: space.map(Into::into),
        supersedes: replaces.map(Into::into),
        ..Default::default()
    }])
    .await
    .unwrap();
}

async fn page(db: &MemoryDB) {
    db.create_space("wenlan", None, false).await.unwrap();
    save(
        db,
        "old",
        "The banner says the living library.",
        "decision",
        None,
    )
    .await;
    // Saved before the page was written from it.
    db.age_memories(7200).await;
    let then = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    db.insert_page(
        "page_a",
        "Banner",
        None,
        BODY,
        None,
        Some("wenlan"),
        &["old"],
        &then,
    )
    .await
    .unwrap();
    db.set_page_review_status("page_a", "confirmed")
        .await
        .unwrap();
}

/// Run the automatic refresh until it has nothing more to do.
async fn refresh(db: &MemoryDB, reply: &'static str) -> Vec<String> {
    refresh_as(db, reply, |model| model).await
}

async fn refresh_as(
    db: &MemoryDB,
    reply: &'static str,
    of: impl FnOnce(Arc<dyn LlmProvider>) -> Arc<dyn LlmProvider>,
) -> Vec<String> {
    // With a pages folder, as the daemon runs it: writing the page's file is
    // the deepest call there is.
    let pages = tempfile::tempdir().unwrap();
    let model = Arc::new(Model {
        reply,
        checks: Mutex::default(),
        calls: Mutex::default(),
    });
    let llm = of(model.clone());
    for _ in 0..8 {
        run_redistill_page_slice(
            db,
            Some(&llm),
            &PromptRegistry::default(),
            Some(pages.path()),
        )
        .await
        .unwrap();
        // The background allows one a turn; a second one is refused.
        let calls = std::mem::take(&mut *model.calls.lock().unwrap());
        assert!(calls <= 1, "{calls} calls in one turn");
    }
    let checks = model.checks.lock().unwrap().clone();
    checks
}

#[tokio::test]
async fn ux_hand_7_a_replaced_decision_changes_only_the_sentence_it_contradicts() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;

    let checks = refresh(&db, ANSWER).await;

    assert!(
        checks[0].contains("replaces: The banner says the living library."),
        "{}",
        checks[0]
    );
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, FIXED);
    assert_eq!(after.source_memory_ids, ["new"]);
    assert_eq!(after.stale_reason, None);
    // The old text is kept, so the change can be put back.
    let history = db.list_page_history("page_a", 5).await.unwrap();
    assert!(history.iter().any(|version| version.content == BODY));
}

/// The on-device model, or one behind the person's own address: not seen to
/// tell contradicted sentences apart.
struct Untried(Arc<dyn LlmProvider>);

#[async_trait]
impl LlmProvider for Untried {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        self.0.generate(request).await
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "untried"
    }
    fn backend(&self) -> LlmBackend {
        self.0.backend()
    }
}

#[tokio::test]
async fn ux_hand_7_a_model_not_seen_to_tell_them_apart_changes_no_sentence() {
    // One page cites the decision that was replaced, the other never did.
    for replaces in [Some("old"), None] {
        let (db, _dir) = test_db().await;
        page(&db).await;
        refresh(&db, NOTHING).await; // marks where to start
        let text = "The banner says one brain for you.";
        save(&db, "new", text, "decision", replaces).await;
        said_yes(&db, "new").await;

        let checks = refresh_as(&db, ANSWER, |model| Arc::new(Untried(model))).await;

        assert!(checks.is_empty(), "{checks:?}");
        let after = db.get_page("page_a").await.unwrap().unwrap();
        assert_eq!(after.content, BODY);
        let marked = replaces.map(|_| "source_updated");
        assert_eq!(after.stale_reason.as_deref(), marked);
        assert_eq!(super::waiting(&db).await.unwrap().decisions, 1);

        // It all still waits for one that can.
        refresh(&db, ANSWER).await;
        let after = db.get_page("page_a").await.unwrap().unwrap();
        assert_eq!((after.content.as_str(), after.stale_reason), (FIXED, None));
    }
}

#[tokio::test]
async fn ux_hand_7_a_page_that_waits_is_not_rewritten_when_its_decision_changes_again() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let untried = |model| Arc::new(Untried(model)) as Arc<dyn LlmProvider>;
    let first = "The banner says two brains for you.";
    save(&db, "first", first, "decision", Some("old")).await;
    refresh_as(&db, ANSWER, untried).await;
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("first")).await;

    // The other pass that refreshes outdated pages goes first here.
    let whole = Arc::new(Model {
        reply: ANSWER,
        checks: Mutex::default(),
        calls: Mutex::default(),
    });
    crate::maintenance::run_maintenance_stage_slice(
        &db,
        Some(&untried(whole)),
        &PromptRegistry::default(),
        &crate::maintenance::MaintenanceTickConfig {
            page_match_threshold: 0.85,
            formation_threshold: 0.60,
            page_min_cluster_size: 3,
            token_limit: 3500,
            max_unlinked_cluster_size: 20,
            max_grouped_cluster_size: 20,
        },
        None,
        crate::maintenance::MaintenanceStage::StalePage,
    )
    .await
    .unwrap();
    refresh_as(&db, ANSWER, untried).await;
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);
    assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));

    refresh(&db, ANSWER).await;
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!((after.content.as_str(), after.stale_reason), (FIXED, None));
}

#[tokio::test]
async fn ux_hand_7_a_page_that_waits_does_not_grow_with_a_model_that_may_not_correct_it() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    page(&db).await;
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;
    let able: Arc<dyn LlmProvider> = Arc::new(Model {
        reply: ANSWER,
        checks: Mutex::default(),
        calls: Mutex::default(),
    });
    let untried: Arc<dyn LlmProvider> = Arc::new(Untried(able.clone()));
    let prompts = PromptRegistry::default();
    let grow = async |id: &str, model: &Arc<dyn LlmProvider>| {
        db.record_enrichment_step_at_version(id, "entity_extract", "ok", None, 1)
            .await
            .unwrap();
        let report = crate::post_ingest::run_page_growth_slice(&db, model, &prompts, -1.0, None)
            .await
            .unwrap();
        assert!(report.selected, "{id}");
        report.llm_calls
    };
    // Before a refresh has marked it, and after.
    assert_eq!(grow("new", &untried).await, 0);
    refresh_as(&db, ANSWER, |model| Arc::new(Untried(model))).await;
    save(&db, "near", "The banner is blue.", "fact", None).await;
    assert_eq!(grow("near", &untried).await, 0);
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);

    save(&db, "more", "The banner has a border.", "fact", None).await;
    assert_eq!(grow("more", &able).await, 1);
}

/// The new passage is not a check of the page: the sentence the decision made
/// wrong is still corrected, and only that one.
#[tokio::test]
async fn ux_hand_12_a_page_that_grew_is_still_corrected_sentence_by_sentence() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    page(&db).await;
    save(
        &db,
        "new",
        "The banner says one brain for you.",
        "decision",
        Some("old"),
    )
    .await;
    let writer: Arc<dyn LlmProvider> = Arc::new(Model {
        reply: ANSWER,
        checks: Mutex::default(),
        calls: Mutex::default(),
    });
    let prompts = PromptRegistry::default();
    let grow = async |id: &str| {
        db.record_enrichment_step_at_version(id, "entity_extract", "ok", None, 1)
            .await
            .unwrap();
        crate::post_ingest::run_page_growth_slice(&db, &writer, &prompts, -1.0, None)
            .await
            .unwrap()
            .llm_calls
    };
    // The decision itself reaches the page through the check, not twice.
    assert_eq!(grow("new").await, 0);
    save(&db, "near", ADDS, "fact", None).await;
    assert_eq!(grow("near").await, 1);
    let grown = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(grown.stale_reason.as_deref(), Some("source_updated"));
    let added = "\n\nThe new banner is blue [2].";
    assert_eq!(grown.content.replacen(added, "", 1), BODY);

    refresh(&db, ANSWER).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert!(after.content.contains(added), "{}", after.content);
    assert_eq!(after.content.replacen(added, "", 1), FIXED);
    assert_eq!(after.stale_reason, None);
}

/// 2026-12-26, on a real library: a small on-device model named sentences the
/// decision does not contradict, and Wenlan deleted them. A sentence stays
/// unless the answer quotes what is wrong from the sentence, what is true from
/// the decision, and gives the new sentence.
#[tokio::test]
async fn ux_hand_7_a_sentence_no_decision_contradicts_is_never_deleted_or_changed() {
    for answer in [
        // The replacement empty, left out, or only a marker.
        r#"{"contradicted": [{"sentence": 0, "point": 0, "text": ""}]}"#,
        r#"{"contradicted": [{"sentence": 0, "point": 0}]}"#,
        r#"{"contradicted": [{"sentence": 0, "point": 0, "now": "one brain", "changes": [{"was": "the living library", "becomes": " "}]}]}"#,
        r#"{"contradicted": [{"sentence": 0, "point": 0, "now": "one brain", "changes": [{"was": "the living library", "becomes": "[1]"}]}]}"#,
        r#"{"contradicted": [{"sentence": 0, "point": 0, "now": "one brain", "changes": [{"was": "the living library", "becomes": "..."}]}]}"#,
        r#"{"contradicted": [{"sentence": 0, "point": 0, "now": null, "changes": [{"was": null}]}]}"#,
        // A replacement that quotes nothing, or words that are not there.
        r#"{"contradicted": [{"sentence": 0, "point": 0, "text": "Our banner says nothing."}]}"#,
        r#"{"contradicted": [{"sentence": 0, "point": 0, "now": "one brain", "changes": [{"was": "the banner is red", "becomes": "Our banner says one brain."}]}]}"#,
        r#"{"contradicted": [{"sentence": 0, "point": 0, "now": "no banner", "changes": [{"was": "the living library", "becomes": "no banner"}]}]}"#,
        r#"{"contradicted": [{"sentence": 0, "point": 0, "now": "...", "changes": [{"was": "...", "becomes": "Our banner says one brain."}]}]}"#,
    ] {
        let (db, _dir) = test_db().await;
        page(&db).await;
        let text = "The banner says one brain for you.";
        save(&db, "new", text, "decision", Some("old")).await;

        let checks = refresh(&db, answer).await;

        assert!(!checks.is_empty(), "{answer}");
        let after = db.get_page("page_a").await.unwrap().unwrap();
        assert_eq!(after.content, BODY, "{answer}");
        assert!(proposals(&db).await.is_empty(), "{answer}");
        // Called wrong, with no new words that can be used: the page is not
        // called up to date for that.
        assert!(after.stale_reason.is_some(), "{answer}");
    }
}

#[tokio::test]
async fn ux_hand_7_an_edited_source_changes_only_the_sentence_it_contradicts() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    db.update_memory("old", "The banner says one brain. The new banner is blue.")
        .await
        .unwrap();
    db.age_memories(60).await;
    let stale = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(stale.stale_reason.as_deref(), Some("source_updated"));

    let checks = refresh(&db, ANSWER).await;

    assert_eq!(checks.len(), 1, "{checks:?}");
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content.replacen(ADDED, "", 1), FIXED);
    assert_eq!(after.stale_reason, None);
}

/// The AI sees nothing wrong, but the page still says what its source took
/// back: it is not called up to date.
#[tokio::test]
async fn ux_ask_8_a_page_that_says_what_its_source_took_back_stays_marked() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    db.update_memory("old", "The banner says one brain. The new banner is blue.")
        .await
        .unwrap();
    db.age_memories(60).await;

    refresh(&db, NOTHING).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content.replacen(ADDED, "", 1), BODY);
    assert!(after.stale_reason.is_some());
}

/// A line that rests on two sources, and one of them changed its number.
#[tokio::test]
async fn ux_ask_8_a_line_from_two_sources_with_one_old_number_stays_marked() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    save(
        &db,
        "fee",
        "Members pay a $12 fee by card.",
        "decision",
        None,
    )
    .await;
    save(&db, "ship", "Orders ship within 30 days.", "decision", None).await;
    db.age_memories(7200).await;
    let body = "Members pay a $12 fee by card, and orders ship within 30 days.\n";
    db.update_page_content("page_a", body, &["fee", "ship"], "re_distill")
        .await
        .unwrap();
    db.update_memory("fee", "Members pay a $15 fee by card.")
        .await
        .unwrap();
    db.age_memories(60).await;

    refresh(&db, NOTHING).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert!(after.content.contains("$12"), "{}", after.content);
    assert!(after.stale_reason.is_some());
}

/// 2026-12-27, on a real library: seven memories were put on a page, and it was
/// written anew from its sources. It came out a sixth shorter, without a single
/// old sentence and without two of its sources.
#[tokio::test]
async fn ux_hand_12_memories_put_on_a_page_only_add_to_it() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    page(&db).await;
    put_two_on_the_page(&db).await;

    refresh(&db, NOTHING).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    let added = "\n\nThe new banner is blue [2].";
    assert_eq!(after.content.replacen(added, "", 1), BODY);
    assert_ne!(after.content, BODY);
    assert_eq!(after.source_memory_ids, ["old", "one", "two"]);
    assert_eq!(after.stale_reason, None);
}

async fn put_two_on_the_page(db: &MemoryDB) {
    db.age_memories(7200).await;
    let more = [
        "The new banner is blue and wide.",
        "The new banner is blue at night.",
    ];
    for (id, text) in ["one", "two"].into_iter().zip(more) {
        save(db, id, text, "fact", None).await;
        db.link_page_source("page_a", id, "steep_attach")
            .await
            .unwrap();
    }
}

/// 2026-12-28, on a real library: 17 of 28 added passages were true and about
/// something else, from memories put on the page for a name they shared.
#[tokio::test]
async fn ux_hand_12_a_memory_that_does_not_belong_on_the_page_adds_nothing() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    page(&db).await;
    save(&db, "stray", STRAY, "fact", None).await;
    db.link_page_source("page_a", "stray", "steep_attach")
        .await
        .unwrap();
    for round in ["put on", "edited later"] {
        refresh(&db, NOTHING).await;

        let after = db.get_page("page_a").await.unwrap().unwrap();
        assert_eq!(after.content, BODY, "{round}");
        assert_eq!(after.source_memory_ids, ["old", "stray"]);
        assert_eq!(after.stale_reason, None, "{round}");
        db.age_memories(60).await;
        let text = format!("{STRAY} The new banner is blue.");
        db.update_memory("stray", &text).await.unwrap();
    }
}

/// A memory put on hold because another contradicts it is not settled: it adds
/// nothing to a page and changes nothing there. The page says it still waits.
#[tokio::test]
async fn ux_mem_7_a_memory_on_hold_adds_nothing_to_a_page() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    put_two_on_the_page(&db).await;
    for id in ["one", "two"] {
        db.hold_memory(id, "contradicted", 100).await.unwrap();
    }

    let checks = refresh(&db, NOTHING).await;

    assert!(!checks.iter().any(|c| c.contains("blue")), "{checks:?}");
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);
    assert!(after.stale_reason.is_some());
}

/// Once the person says a memory on hold is right, a page written from it is
/// up to date again: nothing it says changed. Another change still counts.
#[tokio::test]
async fn ux_mem_7_a_page_is_current_again_once_a_hold_is_released() {
    for other_change in [false, true] {
        let (db, _dir) = test_db().await;
        page(&db).await;
        let now = chrono::Utc::now().timestamp();
        db.hold_memory("old", "contradicted", now).await.unwrap();
        refresh(&db, NOTHING).await;
        let held = db.get_page("page_a").await.unwrap().unwrap();
        assert!(held.stale_reason.is_some());

        assert!(db.release_hold("old").await.unwrap());
        if other_change {
            db.test_primary_session()
                .await
                .execute(
                    "UPDATE pages SET sources_updated_count = sources_updated_count + 1",
                    (),
                )
                .await
                .unwrap();
        }
        refresh(&db, NOTHING).await;

        let after = db.get_page("page_a").await.unwrap().unwrap();
        assert_eq!(after.content, BODY);
        assert_eq!(after.stale_reason.is_some(), other_change);
    }
}

/// What Wenlan added for one says nothing about the next: a passage about
/// something else would let more of its kind in. Both were put on together.
#[tokio::test]
async fn ux_hand_12_a_page_is_judged_without_what_was_added_to_it() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    page(&db).await;
    save(&db, "one", "The new banner is blue.", "fact", None).await;
    save(&db, "two", FOLLOWS, "fact", None).await;
    for id in ["one", "two"] {
        db.link_page_source("page_a", id, "steep_attach")
            .await
            .unwrap();
    }

    refresh(&db, NOTHING).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    let added = after.content.matches("The new banner is blue").count();
    assert_eq!(added, 1, "{}", after.content);
    let read = crate::page_fit::about(&db, &after).await.unwrap();
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let before = crate::citations::strip_markers(BODY);
    assert_eq!(words(&read), words(&before));
}

/// Nobody could tell whether it belongs there: the page stays marked, for the
/// person's AI tool.
#[tokio::test]
async fn a_memory_that_was_not_read_against_the_page_leaves_it_marked() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    save(&db, "long", UNREAD, "fact", None).await;
    db.link_page_source("page_a", "long", "steep_attach")
        .await
        .unwrap();

    refresh(&db, NOTHING).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);
    assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));
}

/// A model that cannot tell what belongs on a page writes nothing on one that
/// exists. The page says why it waits, and one that can tell goes on from there.
#[tokio::test]
async fn ux_hand_12_a_model_that_may_not_judge_a_page_leaves_it_as_it_is() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    page(&db).await;
    put_two_on_the_page(&db).await;

    for _ in 0..2 {
        refresh_as(&db, NOTHING, |model| Arc::new(Untried(model))).await;
        let after = db.get_page("page_a").await.unwrap().unwrap();
        assert_eq!(after.content, BODY);
        assert_eq!(after.source_memory_ids, ["old", "one", "two"]);
        assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));
        assert_eq!(
            after.refresh_blocked_reason.as_deref(),
            Some(super::WAITS_FOR_AI_TOOL)
        );
    }

    refresh(&db, NOTHING).await;
    refresh(&db, NOTHING).await;
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert!(after.content.contains("The new banner is blue [2]."));
    assert_eq!(after.source_memory_ids, ["old", "one", "two"]);
    assert_eq!(after.stale_reason, None);
}

/// "Update from sources", pressed by a person: the same model may do the same.
#[tokio::test]
async fn ux_hand_12_update_from_sources_keeps_every_sentence() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    put_two_on_the_page(&db).await;
    let press = |llm: Arc<dyn LlmProvider>| {
        let db = &db;
        async move {
            let prompts = PromptRegistry::default();
            crate::synthesis::distill::force_redistill_single(
                db,
                Some(&llm),
                &prompts,
                "page_a",
                None,
            )
            .await
            .unwrap()
        }
    };
    let model = || {
        Arc::new(Model {
            calls: Default::default(),
            reply: NOTHING,
            checks: Mutex::default(),
        })
    };

    let outcome = press(Arc::new(Untried(model()))).await;
    assert!(!outcome.wrote);
    assert_eq!(
        outcome.discard_reason.as_deref(),
        Some(super::WAITS_FOR_AI_TOOL)
    );
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);

    // One press does all of it.
    assert!(press(model()).await.wrote);
    let after = db.get_page("page_a").await.unwrap().unwrap();
    let added = "\n\nThe new banner is blue [2].";
    assert_eq!(after.content.replacen(added, "", 1), BODY);
    assert_ne!(after.content, BODY);
    assert_eq!(after.source_memory_ids, ["old", "one", "two"]);
    assert_eq!(after.stale_reason, None);

    // Nothing is left to do, whichever model asks.
    for llm in [model() as Arc<dyn LlmProvider>, Arc::new(Untried(model()))] {
        let outcome = press(llm).await;
        assert!(!outcome.wrote && outcome.acknowledged, "{outcome:?}");
    }

    // What a deleted memory said is still on the page: the mark stays, also
    // when another source changes or joins later.
    db.set_page_stale("page_a", "source_removed").await.unwrap();
    db.update_memory("old", "The banner says one brain, in white.")
        .await
        .unwrap();
    save(
        &db,
        "three",
        "The new banner is blue in print.",
        "fact",
        None,
    )
    .await;
    db.link_page_source("page_a", "three", "steep_attach")
        .await
        .unwrap();
    refresh(&db, NOTHING).await;
    let outcome = press(model()).await;
    assert!(!outcome.wrote && !outcome.acknowledged, "{outcome:?}");
    assert!(outcome.discard_reason.is_some());
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.stale_reason.as_deref(), Some("source_removed"));

    // While an AI tool or the background is at it, the press says so.
    db.clear_page_staleness("page_a").await.unwrap();
    db.set_page_stale("page_a", "source_updated").await.unwrap();
    let _hold = crate::steep::hold_for_automatic(&db, "page_a").unwrap();
    let llm: Arc<dyn LlmProvider> = model();
    let prompts = PromptRegistry::default();
    let held = crate::synthesis::distill::force_redistill_single(
        &db,
        Some(&llm),
        &prompts,
        "page_a",
        None,
    )
    .await;
    assert!(
        matches!(held, Err(crate::error::WenlanError::Conflict(_))),
        "{held:?}"
    );
}

/// Answers `calls` times, then goes away.
struct GoesAway {
    calls: std::sync::atomic::AtomicUsize,
    model: Model,
}

#[async_trait]
impl LlmProvider for GoesAway {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        use std::sync::atomic::Ordering::SeqCst;
        let left = self
            .calls
            .fetch_update(SeqCst, SeqCst, |n| n.checked_sub(1));
        if left.is_err() {
            return Err(LlmError::InferenceFailed("rate limited".into()));
        }
        self.model.generate(request).await
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "goes away"
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::OnDevice
    }
    fn corrects_sentences(&self) -> bool {
        true
    }
}

/// The source changed and nothing marked the page yet. The model goes away
/// after the first passage: it stays, and so does the mark.
#[tokio::test]
async fn update_from_sources_keeps_what_landed_when_the_model_goes_away() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    put_two_on_the_page(&db).await;
    db.test_primary_session()
        .await
        .execute("UPDATE pages SET stale_reason = NULL", ())
        .await
        .unwrap();
    let llm: Arc<dyn LlmProvider> = Arc::new(GoesAway {
        // Whether it belongs, then the passage.
        calls: 2.into(),
        model: Model {
            calls: Default::default(),
            reply: NOTHING,
            checks: Mutex::default(),
        },
    });
    let outcome = crate::synthesis::distill::force_redistill_single(
        &db,
        Some(&llm),
        &PromptRegistry::default(),
        "page_a",
        None,
    )
    .await
    .unwrap();
    assert!(
        outcome.wrote && outcome.discard_reason.is_some(),
        "{outcome:?}"
    );
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert!(after.content.contains("The new banner is blue [2]."));
    assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));
}

/// The only sentence a newer decision contradicts is the person's own: they
/// get a suggestion, and are not told the page was updated.
#[tokio::test]
async fn update_from_sources_says_when_it_only_made_a_suggestion() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    db.update_page_content("page_a", &theirs(), &["old"], "manual_edit")
        .await
        .unwrap();
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;
    let llm: Arc<dyn LlmProvider> = Arc::new(Model {
        calls: Default::default(),
        reply: NOT_QUOTED,
        checks: Mutex::default(),
    });
    let outcome = crate::synthesis::distill::force_redistill_single(
        &db,
        Some(&llm),
        &PromptRegistry::default(),
        "page_a",
        None,
    )
    .await
    .unwrap();
    assert!(!outcome.wrote && !outcome.acknowledged, "{outcome:?}");
    assert_eq!(outcome.suggested, 1);
}

/// A source is gone: what the page says from it may be wrong now, and nothing
/// says so better than the page's mark.
#[tokio::test]
async fn a_page_with_a_forgotten_source_stays_as_it_is_and_marked() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    save(&db, "one", "The new banner is blue.", "fact", None).await;
    db.link_page_source("page_a", "one", "steep_attach")
        .await
        .unwrap();
    db.test_primary_session()
        .await
        .execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = 'old'",
            (),
        )
        .await
        .unwrap();

    refresh(&db, NOTHING).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert!(after.content.contains("Pages are Markdown files."));
    assert_eq!(after.source_memory_ids, ["old", "one"]);
    assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));
}

/// The same with nothing else changed, and a decision about the same thing for
/// the check to find: the forgotten sentence is still there after it.
#[tokio::test]
async fn a_page_with_only_a_forgotten_source_is_not_called_up_to_date() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let text = "The banner says one brain for you.";
    save(&db, "yes", text, "decision", None).await;
    said_yes(&db, "yes").await;
    db.test_primary_session()
        .await
        .execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = 'old'",
            (),
        )
        .await
        .unwrap();
    db.set_page_stale("page_a", "source_updated").await.unwrap();

    refresh(&db, NOTHING).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);
    assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));
}

/// The person's own words are on the page: what a source adds still lands
/// beside them, and is not a card for the whole page.
#[tokio::test]
async fn ux_hand_12_a_page_the_person_edited_gets_what_its_source_adds() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    db.test_primary_session()
        .await
        .execute("UPDATE pages SET user_edited = 1 WHERE id = 'page_a'", ())
        .await
        .unwrap();
    let text = "The banner says the living library. The new banner is blue.";
    db.update_memory("old", text).await.unwrap();
    db.age_memories(60).await;

    refresh(&db, NOTHING).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content.replacen(ADDED, "", 1), BODY);
    assert_ne!(after.content, BODY);
    assert_eq!(after.stale_reason, None);
    let cards = db.list_pending_revisions(10).await.unwrap();
    assert!(cards.is_empty(), "{cards:?}");
}

/// Answers nothing usable when asked what to add, and counts how often.
struct AddsNothingUsable(Arc<dyn LlmProvider>, Arc<Mutex<usize>>);

#[async_trait]
impl LlmProvider for AddsNothingUsable {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        if request.label.as_deref() != Some("add_to_page") {
            return self.0.generate(request).await;
        }
        *self.1.lock().unwrap() += 1;
        Ok(String::new())
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "adds nothing usable"
    }
    fn backend(&self) -> LlmBackend {
        self.0.backend()
    }
    fn corrects_sentences(&self) -> bool {
        true
    }
}

/// What a source adds did not get onto the page: it stays marked, and the
/// model is not asked the same again at every turn.
#[tokio::test]
async fn a_page_that_could_not_take_the_news_is_not_called_up_to_date() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let text = "The banner says the living library. The new banner is blue.";
    db.update_memory("old", text).await.unwrap();
    db.age_memories(60).await;
    let asked = Arc::new(Mutex::new(0));

    refresh_as(&db, NOTHING, |model| {
        Arc::new(AddsNothingUsable(model, asked.clone()))
    })
    .await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);
    assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));
    assert_eq!(*asked.lock().unwrap(), 2);
}

/// The same for a memory that belongs there and gives no usable passage.
#[tokio::test]
async fn a_memory_that_belongs_and_cannot_be_added_is_tried_twice() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    page(&db).await;
    save(&db, "one", "The new banner is blue.", "fact", None).await;
    db.link_page_source("page_a", "one", "steep_attach")
        .await
        .unwrap();
    let asked = Arc::new(Mutex::new(0));

    refresh_as(&db, NOTHING, |model| {
        Arc::new(AddsNothingUsable(model, asked.clone()))
    })
    .await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);
    assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));
    assert_eq!(*asked.lock().unwrap(), 2);
}

/// A decision that took the place of one this page never had: there is no old
/// answer on it to correct, so its text has to be added.
#[tokio::test]
async fn ux_hand_12_a_decision_put_on_a_page_that_never_had_the_old_one_is_added() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    save(&db, "red", "The new banner is red.", "decision", None).await;
    let text = "The new banner is blue.";
    save(&db, "blue", text, "decision", Some("red")).await;
    db.link_page_source("page_a", "blue", "steep_attach")
        .await
        .unwrap();

    refresh(&db, NOTHING).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(
        after
            .content
            .replacen("\n\nThe new banner is blue [2].", "", 1),
        BODY
    );
    assert_ne!(after.content, BODY);
    assert_eq!(after.stale_reason, None);
}

/// Fails for every page but the one that says "Good".
struct FailsBut(Arc<dyn LlmProvider>);

#[async_trait]
impl LlmProvider for FailsBut {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        if !request.user_prompt.contains("Good") {
            return Err(LlmError::InferenceFailed("rate limited".into()));
        }
        self.0.generate(request).await
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "fails but for one"
    }
    fn backend(&self) -> LlmBackend {
        self.0.backend()
    }
    fn corrects_sentences(&self) -> bool {
        true
    }
}

/// The same for a new memory that is close to a page that is up to date.
#[tokio::test]
async fn ux_hand_12_a_model_that_may_not_judge_a_page_does_not_grow_it() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    save(&db, "near", "The banner is blue.", "fact", None).await;
    db.record_enrichment_step_at_version("near", "entity_extract", "ok", None, 1)
        .await
        .unwrap();
    let model: Arc<dyn LlmProvider> = Arc::new(Untried(Arc::new(Model {
        calls: Default::default(),
        reply: NOTHING,
        checks: Mutex::default(),
    })));
    let prompts = PromptRegistry::default();
    let report = crate::post_ingest::run_page_growth_slice(&db, &model, &prompts, -1.0, None)
        .await
        .unwrap();
    assert!(report.selected && report.committed);
    assert_eq!(report.llm_calls, 0);
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);
    assert_eq!(after.source_memory_ids, ["old"]);
    assert_eq!(after.stale_reason, None);
}

/// Pages whose turn keeps failing do not hold up the next one.
#[tokio::test]
async fn a_page_that_keeps_failing_does_not_hold_up_the_next() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    page(&db).await;
    let then = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    let said = format!("{BODY}\nGood.\n");
    for (id, body) in [("page_b", BODY), ("page_c", said.as_str())] {
        let sources = ["old"];
        db.insert_page(id, id, None, body, None, Some("wenlan"), &sources, &then)
            .await
            .unwrap();
    }
    save(&db, "one", "The new banner is blue.", "fact", None).await;
    for id in ["page_a", "page_b", "page_c"] {
        db.link_page_source(id, "one", "steep_attach")
            .await
            .unwrap();
    }

    refresh_as(&db, NOTHING, |model| Arc::new(FailsBut(model))).await;

    let good = db.get_page("page_c").await.unwrap().unwrap();
    let added = "\n\nThe new banner is blue [2].";
    assert_eq!(good.content.replacen(added, "", 1), said);
    assert_ne!(good.content, said);
    assert_eq!(good.stale_reason, None);
    let bad = db.get_page("page_b").await.unwrap().unwrap();
    assert_eq!(bad.content, BODY);
    assert_eq!(bad.stale_reason.as_deref(), Some("source_updated"));
}

/// A chat that checks sentences finds a held page a memory was put on since:
/// it is not up to date without that text, which the background adds.
#[tokio::test]
async fn a_memory_put_on_a_held_page_still_reaches_it() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    page(&db).await;
    let text = "The banner says the living library. The new banner is blue.";
    db.update_memory("old", text).await.unwrap();
    db.age_memories(60).await;
    refresh_as(&db, NOTHING, |model| Arc::new(Untried(model))).await;
    let held = db.get_page("page_a").await.unwrap().unwrap();
    assert!(held.refresh_blocked_reason.is_some());
    save(&db, "one", "The new banner is blue and wide.", "fact", None).await;
    db.link_page_source("page_a", "one", "steep_attach")
        .await
        .unwrap();
    let chat = Model {
        reply: NOTHING,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    while super::check_next_in_chat(&db, &chat, None)
        .await
        .unwrap()
        .is_some()
    {}
    let waiting = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(waiting.content, held.content);
    assert_eq!(waiting.stale_reason.as_deref(), Some("source_updated"));

    refresh(&db, NOTHING).await;
    while super::check_next_in_chat(&db, &chat, None)
        .await
        .unwrap()
        .is_some()
    {}

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.stale_reason, None);
}

/// Something changed and nothing shows what: only a reader can tell.
#[tokio::test]
async fn a_page_whose_change_cannot_be_found_is_not_called_up_to_date() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    db.test_primary_session()
        .await
        .execute(
            "UPDATE pages SET stale_reason = 'source_updated', sources_updated_count = 1
              WHERE id = 'page_a'",
            (),
        )
        .await
        .unwrap();

    refresh(&db, NOTHING).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);
    assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));
}

#[tokio::test]
async fn ux_hand_7_an_edited_source_leaves_the_page_to_an_ai_tool_when_the_model_may_not_correct_it(
) {
    let (db, _dir) = test_db().await;
    page(&db).await;
    db.update_memory("old", "The banner says one brain. The new banner is blue.")
        .await
        .unwrap();

    refresh_as(&db, ANSWER, |model| Arc::new(Untried(model))).await;
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);
    assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));

    refresh(&db, ANSWER).await;
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content.replacen(ADDED, "", 1), FIXED);
    assert_eq!(after.stale_reason, None);
}

#[tokio::test]
async fn ux_hand_7_a_stuck_page_catches_up_with_a_decision_it_never_cited() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    db.set_page_stale("page_a", "source_updated").await.unwrap();
    db.set_page_refresh_blocked_reason("page_a", "citation verification failed")
        .await
        .unwrap();
    // Nobody settled this one, so it is not checked, however alike it reads.
    save(
        &db,
        "idea",
        "Maybe the banner says one brain.",
        "decision",
        None,
    )
    .await;
    save(
        &db,
        "yes",
        "The banner says one brain for you.",
        "decision",
        None,
    )
    .await;
    said_yes(&db, "yes").await;

    let checks = refresh(&db, ANSWER).await;

    assert!(!checks.iter().any(|asked| asked.contains("Maybe")));
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, FIXED);
    assert_eq!(after.stale_reason, None);
    assert_eq!(after.refresh_blocked_reason, None);
}

#[tokio::test]
async fn ux_hand_7_only_a_settled_decision_reaches_the_pages_close_to_it() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    refresh(&db, ANSWER).await; // marks where to start
    save(
        &db,
        "idea",
        "The banner says one brain for you all.",
        "decision",
        None,
    )
    .await;
    // A question still open settles nothing, whatever it replaced.
    db.upsert_documents(vec![crate::sources::RawDocument {
        source: "memory".into(),
        source_id: "asked".into(),
        title: "asked".into(),
        content: "Should the banner say one brain for you?".into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some("fact".into()),
        space: Some("wenlan".into()),
        supersedes: Some("idea".into()),
        metadata: [("_wenlan_is_open_question".to_string(), "true".to_string())].into(),
        ..Default::default()
    }])
    .await
    .unwrap();
    assert!(refresh(&db, ANSWER).await.is_empty());

    save(
        &db,
        "yes",
        "The banner says one brain for you.",
        "decision",
        None,
    )
    .await;
    said_yes(&db, "yes").await;
    let checks = refresh(&db, ANSWER).await;

    assert_eq!(checks.len(), 1, "asked once: {checks:?}");
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, FIXED);
}

#[tokio::test]
async fn ux_hand_7_a_page_nothing_contradicts_is_checked_once_and_not_rewritten() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let text = "The banner says the living library, in white.";
    save(&db, "new", text, "decision", Some("old")).await;

    assert_eq!(refresh(&db, NOTHING).await.len(), 1);

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);
    assert_eq!(after.stale_reason, None);
}

#[tokio::test]
async fn ux_hand_7_a_yes_to_an_older_decision_still_reaches_the_pages_close_to_it() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    refresh(&db, ANSWER).await; // marks where to start
    let text = "The banner says one brain for you.";
    save(&db, "first", text, "decision", None).await;
    save(&db, "later", "We ship on Fridays.", "decision", None).await;
    said_yes(&db, "later").await;
    refresh(&db, NOTHING).await;

    db.confirm_memory("first").await.unwrap();
    // A model that does not answer loses nothing.
    refresh(&db, DOWN).await;
    let untouched = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(untouched.stale_reason, None);
    assert!(
        refresh(&db, ANSWER).await.is_empty(),
        "waits before it asks again"
    );
    retry_now(&db).await;
    refresh(&db, ANSWER).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, FIXED);
}

#[tokio::test]
async fn a_model_on_this_computer_is_shown_a_long_page_in_parts() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let long: String = (0..60)
        .map(|n| format!("Line {n} says {}.\n\n", "more ".repeat(20)))
        .collect();
    // One no part has room for: the page is not called checked.
    let long = format!("{long}Never shown {}.\n", "at all ".repeat(500));
    let then = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    db.insert_page(
        "page_long",
        "Long",
        None,
        &long,
        None,
        Some("wenlan"),
        &["old"],
        &then,
    )
    .await
    .unwrap();
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;
    let stale = db.get_page("page_long").await.unwrap().unwrap();
    let model = Model {
        reply: NOTHING,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    super::settle_page(&db, &stale.id, &[], &model, None)
        .await
        .unwrap()
        .unwrap();
    let checks = model.checks.lock().unwrap().clone();
    assert_eq!(checks.len(), 3);
    assert!(!checks.iter().any(|c| c.contains("Never shown")));
    assert!((0..60).all(|n| checks.iter().any(|c| c.contains(&format!("Line {n} says")))));
    let after = db.get_page("page_long").await.unwrap().unwrap();
    assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));
}

/// One call to the inner model for each turn, as the background gives.
struct OneCall {
    inner: Arc<Model>,
    spent: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl LlmProvider for OneCall {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        if self.spent.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Err(LlmError::NotAvailable);
        }
        let line = request
            .user_prompt
            .lines()
            .find(|line| line.ends_with("The banner line says the living library."))
            .and_then(|line| line.strip_prefix('S')?.split(':').next())
            .map(str::to_string);
        self.inner.generate(request).await?;
        Ok(line.map_or(NOTHING.into(), |n| {
            format!(
                r#"{{"contradicted": [{{"sentence": {n}, "point": 0, "now": "one brain", "changes": [{{"was": "the living library", "becomes": "one brain"}}]}}]}}"#
            )
        }))
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "one call"
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::OnDevice
    }
    fn corrects_sentences(&self) -> bool {
        true
    }
}

const BANNER: &str = "The banner line says the living library.";

/// A page shown in three parts, with the same sentence first and last, and the
/// decision that replaces it.
async fn long_page(db: &MemoryDB) -> String {
    page(db).await;
    let long: String = (0..60)
        .map(|n| format!("Line {n} says {}.\n\n", "more ".repeat(20)))
        .collect();
    let body = format!("{BANNER}\n\n{long}{BANNER}\n");
    let then = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    db.insert_page(
        "page_long",
        "Long",
        None,
        &body,
        None,
        Some("wenlan"),
        &["old"],
        &then,
    )
    .await
    .unwrap();
    db.set_page_review_status("page_long", "confirmed")
        .await
        .unwrap();
    let text = "The banner says one brain for you.";
    save(db, "new", text, "decision", Some("old")).await;
    body
}

/// Turns of the automatic refresh with one model call each.
async fn turns(db: &MemoryDB, count: usize) -> Vec<String> {
    let inner = Arc::new(Model {
        reply: NOTHING,
        checks: Mutex::default(),
        calls: Mutex::default(),
    });
    for _ in 0..count {
        let llm: Arc<dyn LlmProvider> = Arc::new(OneCall {
            inner: inner.clone(),
            spent: Default::default(),
        });
        run_redistill_page_slice(db, Some(&llm), &PromptRegistry::default(), None)
            .await
            .unwrap();
    }
    let checks = inner.checks.lock().unwrap().clone();
    checks
}

/// With one model call a turn, a page shown in parts was started over each
/// time and never finished.
#[tokio::test]
async fn ux_hand_7_a_long_page_is_checked_over_several_turns() {
    let (db, _dir) = test_db().await;
    let body = long_page(&db).await;

    let checks = turns(&db, 12).await;

    let after = db.get_page("page_long").await.unwrap().unwrap();
    assert_eq!(
        after.content,
        body.replace(BANNER, "The banner line says one brain.")
    );
    assert_eq!(after.stale_reason, None);
    for n in 0..60 {
        let line = format!("Line {n} says");
        let shown = checks.iter().filter(|c| c.contains(&line)).count();
        assert_eq!(shown, 1, "{line}");
    }
}

#[tokio::test]
async fn an_edit_during_a_long_check_starts_it_over() {
    let (db, _dir) = test_db().await;
    let body = long_page(&db).await;
    let mut begun = None;
    while begun.is_none() {
        turns(&db, 1).await;
        let all = super::all_unfinished(&db).await.unwrap();
        begun = all.get("page_long").and_then(|u| u.so_far.clone());
    }
    let half = db.get_page("page_long").await.unwrap().unwrap().content;
    // Nothing is written before the whole page was read against the decision.
    assert_eq!(half, body);
    let edited = half.replace("Line 3 says", "Line three says");
    hand_edit_page(&db, "page_long", &edited).await;

    turns(&db, 12).await;

    let after = db.get_page("page_long").await.unwrap().unwrap();
    assert!(!after.content.contains(BANNER));
    assert!(after.content.contains("Line three says"));
}

/// What an earlier turn asked about and got no answer to still counts when a
/// later one finishes the page.
#[tokio::test]
async fn a_line_without_an_answer_counts_over_several_turns() {
    let (db, _dir) = test_db().await;
    long_page(&db).await;
    let mut all = super::AllUnfinished::default();
    while !all.contains_key("page_long") {
        turns(&db, 1).await;
        all = super::all_unfinished(&db).await.unwrap();
        all.retain(|_, waits| waits.so_far.is_some());
    }
    let waits = all.get_mut("page_long").unwrap();
    let begun = waits.so_far.as_mut().unwrap();
    begun.silent = begun.points.iter().cloned().collect();
    db.set_app_metadata(super::UNFINISHED_KEY, &serde_json::to_string(&all).unwrap())
        .await
        .unwrap();

    turns(&db, 12).await;

    let after = db.get_page("page_long").await.unwrap().unwrap();
    assert!(!after.content.contains(BANNER));
    assert!(after.stale_reason.is_some());
    let open = super::open_points(&db, &after).await.unwrap();
    assert_eq!(open, ["new"]);
}

#[tokio::test]
async fn ux_hand_7_a_page_that_could_not_be_checked_is_tried_again_and_never_rewritten() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;

    // Cut off, then naming a sentence the page does not have.
    for unreadable in [
        r#"{"contradicted": [{"sentence": 0, "po"#,
        r#"{"contradicted": [{"sentence": 90, "point": 0, "text": "x"}]}"#,
    ] {
        assert_eq!(refresh(&db, unreadable).await.len(), 2, "asked once more");
        let after = db.get_page("page_a").await.unwrap().unwrap();
        assert_eq!(after.content, BODY);
        assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));
        retry_now(&db).await;
    }

    refresh(&db, ANSWER).await;
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, FIXED);
    assert_eq!(after.stale_reason, None);
}

/// A page a decision changed does not wait behind pages to rewrite whole.
#[tokio::test]
async fn ux_hand_7_a_changed_decision_goes_ahead_of_whole_rewrites() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;
    save(&db, "other", "The site has a footer.", "fact", None).await;
    let then = chrono::Utc::now().to_rfc3339();
    db.insert_page(
        "page_b",
        "Footer",
        None,
        "The site has a footer [1].",
        None,
        Some("wenlan"),
        &["other"],
        &then,
    )
    .await
    .unwrap();
    // Changed last, so it is first in line for a rewrite.
    db.update_memory("other", "The site has a footer with links.")
        .await
        .unwrap();
    let model = Model {
        reply: ANSWER,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    super::settle_next_replaced_page(&db, &model, None)
        .await
        .unwrap()
        .unwrap();
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, FIXED);
    let rewrite = db.get_page("page_b").await.unwrap().unwrap();
    assert_eq!(rewrite.stale_reason.as_deref(), Some("source_updated"));
    let next = super::settle_next_replaced_page(&db, &model, None).await;
    assert!(next.unwrap().is_none());
}

/// A Fix now on a page that waits for a decision reads no sources, so the
/// decision still reaches the page, and only its own sentence.
#[tokio::test]
async fn ux_hand_7_a_fix_now_does_not_settle_the_decision_the_page_waits_for() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;
    db.age_memories(1800).await;
    let before = db.get_page("page_a").await.unwrap().unwrap();
    let asked = crate::post_write::PageWrite::AgentUpdate {
        page_id: "page_a",
        req: wenlan_types::requests::UpdatePageRequest {
            content: format!("{BODY} It is short."),
            source_memory_ids: before.source_memory_ids.clone(),
            expected_version: Some(before.version),
            caller_id: None,
            operation_id: None,
        },
        agent: Some("claude-code"),
        expected_source_revision: db
            .try_get_page_fence("page_a")
            .await
            .unwrap()
            .unwrap()
            .source_revision,
        knowledge_path: None,
        basis: crate::db::BasisWrite {
            person_fix: true,
            ..Default::default()
        },
        citations: None,
    };
    crate::post_write::page_write_with_citation_snapshot(&db, asked, &[])
        .await
        .unwrap();

    refresh(&db, ANSWER).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, format!("{FIXED} It is short."));
    assert_eq!(after.stale_reason, None);
}

/// The page waits for an edited source and for a decision whose check gets
/// nowhere: the source does not wait for that.
#[tokio::test]
async fn a_check_that_gets_nowhere_holds_up_no_edited_source() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    save(&db, "other", "The banner says one brain.", "decision", None).await;
    said_yes(&db, "other").await;
    db.age_memories(7200).await;
    db.update_memory("old", "The banner says a library.")
        .await
        .unwrap();
    let waits = super::Unfinished {
        points: vec!["other".into()],
        after: Some(0),
        ..Default::default()
    };
    super::set_unfinished(&db, "page_a", Some(waits))
        .await
        .unwrap();
    let model = Model {
        reply: r#"{"contradicted": [{"sentence": 0, "po"#,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    super::settle_next_unfinished_page(&db, &model, None)
        .await
        .unwrap();
    assert!(!model.checks.lock().unwrap().is_empty());
    // The decision is tried again later, not dropped.
    let waiting = super::all_unfinished(&db).await.unwrap();
    assert!(waiting["page_a"].after.is_some());

    let settled = super::settle_page(&db, "page_a", &[], &model, None).await;
    assert!(settled.unwrap().is_none());
}

#[tokio::test]
async fn an_edited_replacement_is_not_settled_as_a_replaced_one() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;
    refresh(&db, ANSWER).await;
    // Saved, and its page brought up to date, a while ago; then edited.
    db.age_memories(7200).await;
    db.update_memory("new", "The banner says one brain for you, with a picture.")
        .await
        .unwrap();

    let stale = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(stale.stale_reason.as_deref(), Some("source_updated"));
    let model = Model {
        reply: NOTHING,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    let settled = super::settle_page(&db, &stale.id, &[], &model, None).await;
    assert!(settled.unwrap().is_none());
}

#[tokio::test]
async fn a_page_others_may_read_takes_only_from_its_own_space() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let page = db.get_page("page_a").await.unwrap().unwrap();
    let private = SpaceFacts::nothing_shared();
    // Nothing is known to be private when the sharing settings are unreadable.
    let shared = SpaceFacts::default();
    assert!(super::may_quote(&db, &private, &page, Some("elsewhere")).await);
    assert!(!super::may_quote(&db, &shared, &page, Some("elsewhere")).await);
    assert!(super::may_quote(&db, &shared, &page, Some("wenlan")).await);
}

/// Make every page that waits for another try due now.
async fn retry_now(db: &MemoryDB) {
    let mut all = super::all_unfinished(db).await.unwrap();
    for (id, mut unfinished) in std::mem::take(&mut all) {
        unfinished.after = unfinished.after.map(|_| 0);
        super::set_unfinished(db, &id, Some(unfinished))
            .await
            .unwrap();
    }
}

async fn said_yes(db: &MemoryDB, id: &str) {
    let line = wenlan_types::conversations::ConversationLine {
        speaker: wenlan_types::conversations::ConversationSpeaker::You,
        text: "Yes, that one.".into(),
        at: None,
    };
    db.keep_memory_said(id, &[line]).await.unwrap();
}

#[tokio::test]
async fn a_deleted_page_that_waited_holds_up_no_other() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;
    let waits = super::Unfinished {
        points: vec!["new".into()],
        ..Default::default()
    };
    super::try_again(&db, "page_gone", waits).await.unwrap();
    let gone = super::Unfinished {
        after: Some(0),
        ..Default::default()
    };
    super::set_unfinished(&db, "page_gone", Some(gone))
        .await
        .unwrap();
    refresh(&db, ANSWER).await;
    assert_eq!(db.get_page("page_a").await.unwrap().unwrap().content, FIXED);
    assert!(super::all_unfinished(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_refused_page_is_checked_against_an_edited_source_too() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    save(&db, "other", "Teams come first.", "decision", None).await;
    db.age_memories(7200).await;
    db.update_memory("old", "The banner says a library.")
        .await
        .unwrap();
    db.set_page_refresh_blocked_reason("page_a", "citation verification failed")
        .await
        .unwrap();
    let model = Model {
        reply: NOTHING,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    let also = [super::SettledPoint {
        memory_id: "other".into(),
        text: "Teams come first.".into(),
        replaced: None,
    }];
    super::settle_page(&db, "page_a", &also, &model, None)
        .await
        .unwrap()
        .unwrap();
    // The background adds what the source says before that is checked too, and
    // the decision the caller brought is not lost over it.
    let checks = model.checks.lock().unwrap().clone();
    assert!(checks[0].contains("Teams come first."), "{}", checks[0]);
    let checks = refresh(&db, NOTHING).await;
    assert!(
        checks.iter().any(|c| c.contains("a library.")),
        "{checks:?}"
    );
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content.replacen(ADDED, "", 1), BODY);
    // Its source took "living" back, and the page still says it.
    assert!(after.stale_reason.is_some());
}

#[tokio::test]
async fn a_decision_that_waited_does_not_follow_a_page_to_another_space() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    db.create_space("elsewhere", None, false).await.unwrap();
    save(&db, "new", "The banner says one brain.", "decision", None).await;
    let waits = super::Unfinished {
        points: vec!["new".into()],
        after: Some(0),
        ..Default::default()
    };
    super::set_unfinished(&db, "page_a", Some(waits))
        .await
        .unwrap();
    let model = Model {
        reply: ANSWER,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    let version = db.get_page("page_a").await.unwrap().unwrap().version;
    db.set_page_space(
        "page_a",
        Some("elsewhere"),
        version,
        &crate::read_scope::ReadScope::Global,
    )
    .await
    .unwrap();
    assert!(super::settle_page(&db, "page_a", &[], &model, None)
        .await
        .unwrap()
        .is_none());
    assert!(model.checks.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_page_that_waited_for_a_forgotten_decision_is_up_to_date_again() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    db.age_memories(7200).await;
    db.set_page_stale("page_a", "source_updated").await.unwrap();
    db.set_page_refresh_blocked_reason("page_a", super::HELD)
        .await
        .unwrap();
    let waits = super::Unfinished {
        points: vec!["forgotten".into()],
        after: Some(0),
        ..Default::default()
    };
    super::set_unfinished(&db, "page_a", Some(waits))
        .await
        .unwrap();
    let model = Model {
        reply: NOTHING,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    super::settle_next_unfinished_page(&db, &model, None)
        .await
        .unwrap();
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.stale_reason, None);
    assert!(model.checks.lock().unwrap().is_empty());
}

/// The page waits for an edited source; a decision it does not cite changes
/// one of its sentences meanwhile.
#[tokio::test]
async fn a_sentence_changed_for_another_decision_leaves_an_edited_source_to_check() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    db.age_memories(7200).await;
    db.update_memory("old", "The banner says a library.")
        .await
        .unwrap();
    save(&db, "other", "The banner says one brain.", "decision", None).await;
    let also = [super::SettledPoint {
        memory_id: "other".into(),
        text: "The banner says one brain.".into(),
        replaced: None,
    }];
    let model = Model {
        reply: ANSWER,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    let report = super::settle_page(&db, "page_a", &also, &model, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.changed, 1);
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, FIXED);
    assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));
    let changed = super::changed_sources(&db, &after, false).await.unwrap();
    assert!(changed.points.iter().any(|p| p.memory_id == "old"));
}

/// A page in no Space, with a sentence the person wrote: the suggestion is
/// filed instead of failing again and again.
#[tokio::test]
async fn a_page_in_no_space_gets_its_suggestion() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let version = db.get_page("page_a").await.unwrap().unwrap().version;
    db.set_page_space(
        "page_a",
        None,
        version,
        &crate::read_scope::ReadScope::Global,
    )
    .await
    .unwrap();
    db.set_page_review_required("page_a", true).await.unwrap();
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;
    let model = Model {
        reply: ANSWER,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    let report = super::settle_page(&db, "page_a", &[], &model, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((report.proposed, report.left), (1, 0));
}

/// The old sentence stands until the person answers, so a lookup keeps saying
/// that the page waits.
#[tokio::test]
async fn ux_find_10_a_page_waits_until_its_suggestion_is_answered() {
    use crate::sentences::{reject_sentence_proposal, sentences_waiting};
    let (db, _dir) = test_db().await;
    page(&db).await;
    db.set_page_review_required("page_a", true).await.unwrap();
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;
    refresh(&db, ANSWER).await;
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!((after.content.as_str(), after.stale_reason), (BODY, None));
    let old = ["Our banner says the living library."];
    let none: [&str; 0] = [];
    assert_eq!(sentences_waiting(&db, "page_a").await.unwrap(), old);
    // Gone with the sentence and back with it.
    hand_edit(&db, FIXED).await;
    assert_eq!(sentences_waiting(&db, "page_a").await.unwrap(), none);
    hand_edit(&db, BODY).await;
    assert_eq!(sentences_waiting(&db, "page_a").await.unwrap(), old);
    // Still, once another decision replaced the one it names.
    let text = "The banner says one brain for your team.";
    save(&db, "newer", text, "decision", Some("new")).await;
    refresh(&db, ANSWER).await;
    assert_eq!(sentences_waiting(&db, "page_a").await.unwrap(), old);
    let id = proposals(&db).await[0].id.clone();
    reject_sentence_proposal(&db, "page_a", &id, None)
        .await
        .unwrap();
    assert_eq!(sentences_waiting(&db, "page_a").await.unwrap(), none);
}

/// The person's own save of the whole page.
async fn hand_edit(db: &MemoryDB, content: &str) {
    hand_edit_page(db, "page_a", content).await;
}

async fn hand_edit_page(db: &MemoryDB, id: &str, content: &str) {
    let version = db.get_page(id).await.unwrap().unwrap().version;
    let req = super::UpdatePageRequest {
        content: content.into(),
        source_memory_ids: vec![],
        expected_version: Some(version),
        caller_id: None,
        operation_id: None,
    };
    crate::post_write::update_page_preserving_sources(db, id, req, "manual_edit", None)
        .await
        .unwrap();
}

/// Check the page against this decision again, as a page that still waited.
async fn check_again(db: &MemoryDB) -> Vec<String> {
    let waits = super::Unfinished {
        points: vec!["new".into()],
        after: Some(0),
        ..Default::default()
    };
    super::set_unfinished(db, "page_a", Some(waits))
        .await
        .unwrap();
    refresh(db, ANSWER).await
}

async fn proposals(db: &MemoryDB) -> Vec<wenlan_types::authorship::SentenceProposal> {
    let sentences = crate::sentences::page_sentences(db, "page_a").await;
    sentences.unwrap().proposals
}

/// Someone puts the old text back while the page still waits to be checked
/// against the same decision again.
#[tokio::test]
async fn ux_hand_7_a_change_that_was_undone_is_not_made_again() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;
    refresh(&db, ANSWER).await;
    let changed = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(changed.content, FIXED);
    hand_edit(&db, BODY).await;

    assert!(check_again(&db).await.is_empty());

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);
    assert!(proposals(&db).await.is_empty());
    assert!(super::all_unfinished(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn ux_find_10_an_undone_correction_names_the_decision_that_still_stands() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;
    refresh(&db, ANSWER).await;
    hand_edit(&db, BODY).await;

    let restored = db.get_page("page_a").await.unwrap().unwrap();
    let undone = super::undone_changes(&db, &restored).await.unwrap();
    assert_eq!(undone.len(), 1);
    assert_eq!(undone[0].sentence, "Our banner says the living library.");
    assert_eq!(undone[0].memory_id, "new");
    assert_eq!(undone[0].decision, text);

    hand_edit(&db, FIXED).await;
    let fixed = db.get_page("page_a").await.unwrap().unwrap();
    assert!(super::undone_changes(&db, &fixed).await.unwrap().is_empty());
    hand_edit(&db, BODY).await;
    let newer = "The banner says hello.";
    save(&db, "next", newer, "decision", Some("new")).await;
    let restored = db.get_page("page_a").await.unwrap().unwrap();
    let undone = super::undone_changes(&db, &restored).await.unwrap();
    assert!(undone.is_empty());
}

/// A locked page keeps every word: the person gets one suggestion to decide.
#[tokio::test]
async fn ux_hand_7_a_locked_page_only_gets_a_suggestion() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    db.set_page_review_required("page_a", true).await.unwrap();
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;

    refresh(&db, ANSWER).await;

    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);
    assert_eq!(proposals(&db).await.len(), 1);
}

/// A replacement that still waits for the person's OK changes no page, and
/// their OK does.
#[tokio::test]
async fn ux_hand_7_a_replacement_waiting_for_an_ok_changes_no_page_until_then() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    db.upsert_documents(vec![crate::sources::RawDocument {
        source: "memory".into(),
        source_id: "new".into(),
        title: "new".into(),
        content: "The banner says one brain for you.".into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some("decision".into()),
        space: Some("wenlan".into()),
        supersedes: Some("old".into()),
        pending_revision: true,
        ..Default::default()
    }])
    .await
    .unwrap();

    let asked = refresh(&db, NOTHING).await;
    assert!(!asked.iter().any(|check| check.contains("one brain")));
    let waiting = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(waiting.content, BODY);

    crate::post_write::accept_pending_revision(&db, "new", "person")
        .await
        .unwrap();
    refresh(&db, ANSWER).await;
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, FIXED);
}

/// The same for a sentence of the person's own, changed with their yes.
#[tokio::test]
async fn an_accepted_suggestion_that_was_undone_is_not_made_again() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let mine = BODY.replace("Our banner", "So our banner");
    hand_edit(&db, &mine).await;
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;
    check_again(&db).await;
    let waiting = proposals(&db).await;
    assert_eq!(waiting.len(), 1);
    let untouched = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(untouched.content, mine);
    crate::sentences::accept_sentence_proposal(&db, "page_a", &waiting[0].id, None, None)
        .await
        .unwrap();
    let accepted = db.get_page("page_a").await.unwrap().unwrap();
    let now = FIXED.replace("Our banner", "So our banner");
    assert_eq!(accepted.content, now);
    hand_edit(&db, &mine).await;

    check_again(&db).await;

    assert!(proposals(&db).await.is_empty());
}

/// The daemon runs these refreshes on a worker thread with 2 MB of stack, below
/// frames of its own. A debug build once ran out there while it changed a page.
#[test]
fn fixing_a_page_leaves_room_on_a_worker_threads_stack() {
    std::thread::Builder::new()
        .stack_size(1400 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let (db, _dir) = test_db().await;
                    page(&db).await;
                    let text = "The banner says one brain for you.";
                    save(&db, "new", text, "decision", Some("old")).await;
                    refresh(&db, ANSWER).await;
                    let after = db.get_page("page_a").await.unwrap().unwrap();
                    assert_eq!(after.content, FIXED);
                })
        })
        .unwrap()
        .join()
        .unwrap();
}

#[tokio::test]
async fn ux_hand_7_a_corrected_sentence_cites_the_decision_and_its_file_is_current() {
    let (db, _dir) = test_db().await;
    db.create_space("wenlan", None, false).await.unwrap();
    let old = "The banner says the living library.";
    save(&db, "old", old, "decision", None).await;
    save(&db, "teams", "Teams come second.", "decision", None).await;
    // Written in the second its sources were saved.
    let saved = db.get_memory_detail("teams").await.unwrap().unwrap();
    let then = chrono::DateTime::from_timestamp(saved.last_modified, 0)
        .unwrap()
        .to_rfc3339();
    let body =
        "Teams come second [2].\n\nOur banner says the living library [1]. It is blue [1].\n";
    db.insert_page(
        "page_a",
        "Banner",
        None,
        body,
        None,
        Some("wenlan"),
        &["old", "teams"],
        &then,
    )
    .await
    .unwrap();
    db.set_page_review_status("page_a", "confirmed")
        .await
        .unwrap();
    let records: Vec<_> = [(2, "teams"), (1, "old"), (1, "old")]
        .into_iter()
        .zip(1..)
        .map(|((marker, locator), occurrence)| {
            serde_json::json!({
                "occurrence": occurrence, "marker": marker, "source_kind": "memory",
                "locator": locator, "score": 1.0, "status": "verified"
            })
        })
        .collect();
    db.set_page_citations_for_test("page_a", &serde_json::to_string(&records).unwrap())
        .await
        .unwrap();
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;
    let pages = tempfile::tempdir().unwrap();
    let model: Arc<dyn LlmProvider> = Arc::new(Model {
        reply: r#"{"contradicted": [{"sentence": 1, "point": 0, "now": "one brain", "changes": [{"was": "the living library", "becomes": "one brain for you"}]}]}"#,
        checks: Mutex::default(),
        calls: Mutex::default(),
    });

    let prompts = PromptRegistry::default();
    run_redistill_page_slice(&db, Some(&model), &prompts, Some(pages.path()))
        .await
        .unwrap();

    let after = db.get_page("page_a").await.unwrap().unwrap();
    let fixed =
        "Teams come second [2].\n\nOur banner says one brain for you [1]. It is blue [1].\n";
    assert_eq!((after.content.as_str(), after.stale_reason), (fixed, None));
    assert_eq!(after.source_memory_ids, ["new", "teams"]);
    // The other sentence still cites what the decision replaced.
    let cited: Vec<_> = after.citations.iter().map(|c| c.locator.as_str()).collect();
    assert_eq!(cited, ["teams", "new", "old"]);
    let file = walk(pages.path());
    assert!(file.contains("one brain for you [1]"), "{file}");
    assert!(file.contains("status: stable"), "{file}");
}

/// The page files under `dir`, as one text.
fn walk(dir: &std::path::Path) -> String {
    let mut out = String::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out += &walk(&path);
        } else if path.extension().is_some_and(|e| e == "md") {
            out += &std::fs::read_to_string(path).unwrap();
        }
    }
    out
}

/// Without the search model nobody knows which other pages are close, but the
/// page that cites the replaced decision is corrected all the same.
#[tokio::test]
async fn a_page_that_cites_a_replaced_decision_does_not_wait_for_the_search_model() {
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new_with_embedding_recovery(
        dir.path(),
        Arc::new(crate::events::NoopEmitter),
        crate::db::MemoryEmbeddingRecovery::Deferred,
    )
    .await
    .unwrap();
    page(&db).await;
    let model = Model {
        reply: ANSWER,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    // Marks where to start.
    assert!(check_next(&db, &model, None).await.unwrap().is_none());
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;

    let report = check_next(&db, &model, None).await.unwrap().unwrap();
    assert_eq!(report.changed, 1);
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert!(after
        .content
        .starts_with("Our banner says one brain for you"));
    // The decision itself still waits for the model, and says so.
    assert!(check_next(&db, &model, None).await.is_err());
    assert_eq!(super::waiting(&db).await.unwrap().decisions, 1);
}

/// The tool that saved the new decision never said that it replaces the old
/// one: the model is asked once, and the pages follow in the same pass.
#[tokio::test]
async fn ux_who_15_a_decision_nobody_named_is_asked_about_once() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let model = |reply| Model {
        reply,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    let none = model(r#"{"replaced": []}"#);
    assert!(super::check_next(&db, &none, None).await.unwrap().is_none());

    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", None).await;
    db.set_created_at_for_test("old", 1).await;
    let near = |text: &str| {
        MemoryDB::reads_like(
            text,
            vec![wenlan_types::responses::EarlierDecision {
                source_id: "old".into(),
                content: "The banner says the living library.".into(),
                saved_at: 0,
                space: None,
            }],
        )
        .len()
    };
    assert_eq!((near(text), near("Ines runs the gate on Fridays.")), (1, 0));
    // A wrong quote, one it was not shown, no answer at all or a no: nothing
    // changes, and it is not asked again.
    for answer in [
        r#"{"replaced": [{"decision": "D0", "was": "a red wall", "now": "one brain"}]}"#,
        r#"{"replaced": [{"decision": "D7", "was": "living library", "now": "one brain"}]}"#,
        "no idea",
        r#"{"replaced": []}"#,
    ] {
        db.note_unnamed_decision("new").await.unwrap();
        assert_eq!(super::waiting(&db).await.unwrap().decisions, 1);
        let asked = super::telling(|_| {}, super::check_next_in_chat(&db, &model(answer), None))
            .await
            .unwrap();
        assert!(asked.is_some());
        assert_eq!(super::waiting(&db).await.unwrap().decisions, 0);
        let new = db.get_memory_detail("new").await.unwrap().unwrap();
        assert_eq!(new.supersedes, None);
    }

    let yes =
        model(r#"{"replaced": [{"decision": "D0", "was": "living library", "now": "one brain"}]}"#);
    // One saved since is never the one replaced.
    db.set_created_at_for_test("old", i64::MAX).await;
    db.note_unnamed_decision("new").await.unwrap();
    super::telling(|_| {}, super::check_next_in_chat(&db, &yes, None))
        .await
        .unwrap()
        .unwrap();
    assert!(yes.checks.lock().unwrap().is_empty());
    db.set_created_at_for_test("old", 1).await;

    db.note_unnamed_decision("new").await.unwrap();
    let report = super::telling(|_| {}, super::check_next_in_chat(&db, &yes, None))
        .await
        .unwrap()
        .unwrap();
    let (saved, old, space) = report.replaced.expect("it replaced one");
    assert_eq!((saved.as_str(), old.as_str()), ("new", "old"));
    // What else may still say it is for the conversation to correct.
    save(
        &db,
        "copy",
        "The banner says the living library now.",
        "fact",
        None,
    )
    .await;
    // Never one saved since, which may be the newest answer.
    let shown = || async {
        let said = db.still_said(&saved, &old, &space).await.unwrap();
        said.memories.len()
    };
    db.set_created_at_for_test("copy", i64::MAX).await;
    assert_eq!(shown().await, 0);
    db.set_created_at_for_test("copy", 1).await;
    assert_eq!(shown().await, 1);
    // Nor anything once the new one was forgotten.
    db.forget_memory("new", "person", "test").await.unwrap();
    assert_eq!(shown().await, 0);
    db.restore_forgotten_memory("new", "person").await.unwrap();
    assert_eq!(shown().await, 1);
    // Nor one the person said yes to: that is theirs to forget.
    db.confirm_memory("copy").await.unwrap();
    assert_eq!(shown().await, 0);
    assert!(!db.replace_with_saved("new", "copy").await.unwrap());
    let new = db.get_memory_detail("new").await.unwrap().unwrap();
    assert_eq!(new.supersedes.as_deref(), Some("old"));
    // It counts as settled now, so its pages are next.
    let waiting = super::waiting(&db).await.unwrap();
    assert!(waiting.decisions + waiting.pages >= 1);
}

/// The banner sentence as the person wrote it.
const THEIRS: &str = "My banner says the living library.";
const TYPED: &str = "the banner should say one brain from now on";
const TYPED_ANSWER: &str = r#"{"contradicted": [{"sentence": 0, "point": 0, "now": "one brain", "changes": [{"was": "the living library", "becomes": "one brain"}], "typed": "one brain"}]}"#;

/// That, without the words of theirs that decide it.
const NOT_QUOTED: &str = r#"{"contradicted": [{"sentence": 0, "point": 0, "now": "one brain", "changes": [{"was": "the living library", "becomes": "one brain"}]}]}"#;

/// Answers as [`TYPED_ANSWER`], and the page is shared while it does.
const SHARES: &str = "shares";

/// A chat with the person: what they typed, and how many seconds from now.
fn typed_turn(text: &str, seconds: i64) -> String {
    let at = chrono::Utc::now() + chrono::Duration::seconds(seconds);
    serde_json::json!({
        "type": "user", "sessionId": "s1", "timestamp": at.to_rfc3339(),
        "message": {"role": "user", "content": text},
    })
    .to_string()
}

struct Try {
    transcript: String,
    reply: &'static str,
    /// The folder under the test's own that holds the transcript.
    folder: &'static str,
    edited_by: &'static str,
    locked: bool,
    shared: bool,
}

impl Try {
    fn new(transcript: String) -> Self {
        Self {
            transcript,
            reply: TYPED_ANSWER,
            folder: ".claude/projects/-work",
            edited_by: "manual_edit",
            locked: false,
            shared: false,
        }
    }
}

struct Came {
    db: MemoryDB,
    dir: tempfile::TempDir,
    told: Vec<super::CheckedPage>,
    content: String,
    asked: String,
}

/// The page's body with the person's sentence on it.
fn theirs() -> String {
    BODY.replace("Our banner says the living library.", THEIRS)
}

fn roots(dir: &tempfile::TempDir) -> wenlan_types::session_context::TranscriptRoots {
    wenlan_types::session_context::TranscriptRoots {
        claude_dir: Some(dir.path().join(".claude")),
        codex_dir: None,
    }
}

async fn check(
    db: &MemoryDB,
    dir: &tempfile::TempDir,
    reply: &'static str,
) -> (Vec<super::CheckedPage>, String) {
    let model = Model {
        reply,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    let told: Arc<Mutex<Vec<super::CheckedPage>>> = Arc::default();
    super::ROOTS
        .scope(roots(dir), async {
            for _ in 0..4 {
                let told = told.clone();
                let tell = move |page| told.lock().unwrap().push(page);
                super::telling(tell, super::check_next_in_chat(db, &model, None))
                    .await
                    .unwrap();
            }
        })
        .await;
    let told = told.lock().unwrap().clone();
    let asked = model.checks.lock().unwrap().join("\n");
    (told, asked)
}

/// What a conversation makes of a page with the person's sentence on it, once
/// a decision the AI tool says they said replaced what the page says.
async fn change_theirs(how: Try) -> Came {
    let (db, dir) = test_db().await;
    page(&db).await;
    db.update_page_content("page_a", &theirs(), &["old"], how.edited_by)
        .await
        .unwrap();
    if how.locked {
        db.set_page_review_required("page_a", true).await.unwrap();
    }
    std::fs::create_dir_all(dir.path().join(".claude/projects")).unwrap();
    let folder = dir.path().join(how.folder);
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("s1.jsonl");
    std::fs::write(&path, how.transcript).unwrap();
    save(
        &db,
        "new",
        "The banner says one brain.",
        "decision",
        Some("old"),
    )
    .await;
    db.upsert_session_metadata(&wenlan_types::sessions::UpsertSessionRequest {
        session: "claude-code:s1".into(),
        transcript_path: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    })
    .await
    .unwrap();
    let session = wenlan_types::sessions::SessionRef::parse("claude-code:s1").unwrap();
    db.stamp_memory_session("new", &session, Some("wenlan"))
        .await
        .unwrap();
    // The AI tool says the person said it, true or not.
    let said = wenlan_types::conversations::ConversationLine {
        speaker: wenlan_types::conversations::ConversationSpeaker::You,
        text: TYPED.into(),
        at: Some(1),
    };
    db.keep_memory_said("new", &[said]).await.unwrap();
    let (told, asked) = super::SHARED
        .scope(
            Arc::new(AtomicBool::new(how.shared)),
            check(&db, &dir, how.reply),
        )
        .await;
    let content = db.get_page("page_a").await.unwrap().unwrap().content;
    Came {
        db,
        dir,
        told,
        content,
        asked,
    }
}

#[tokio::test]
async fn ux_ask_5_a_decision_the_person_typed_changes_their_own_sentence() {
    let line = format!("ok, {TYPED}. Fix the site too.");
    let came = change_theirs(Try::new(typed_turn(&line, 60))).await;
    let now = theirs().replace(THEIRS, "My banner says one brain.");
    assert_eq!(came.content, now);
    // The whole line, so a "don't" would show.
    assert!(came.asked.contains(&format!("(the user typed: {line})")));
    let told = &came.told;
    assert_eq!((told.len(), told[0].changed, told[0].suggested), (1, 1, 0));
    assert_eq!(
        told[0].own,
        [wenlan_types::steep::OwnSentenceChange {
            before: THEIRS.into(),
            after: "My banner says one brain.".into(),
            said: line,
        }]
    );
    let db = &came.db;
    let history = db.list_page_history("page_a", 5).await.unwrap();
    assert_eq!(history[0].edited_by, crate::post_write::PERSON_ASKED);
    // The version to go back to has their old words, and once they are back
    // the same decision leaves them alone (UX-ASK-2).
    let kept = history.iter().find(|h| h.version == told[0].before);
    assert_eq!(kept.unwrap().content, theirs());
    db.update_page_content("page_a", &theirs(), &["old", "new"], "restore")
        .await
        .unwrap();
    db.set_page_stale("page_a", "source_updated").await.unwrap();
    let (told, _) = check(db, &came.dir, TYPED_ANSWER).await;
    assert!(told.is_empty(), "{told:?}");
    let page = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(page.content, theirs());
}

#[tokio::test]
async fn ux_ask_7_their_sentence_stays_when_they_did_not_type_the_decision() {
    let typed = typed_turn(TYPED, 60);
    let for_them = typed.replacen('{', r#"{"projectsUserTurn":{"id":1},"#, 1);
    let attached = typed.replace(
        &format!("\"{TYPED}\""),
        &format!(r#"[{{"type":"text","text":"see file"}},{{"type":"text","text":"{TYPED}"}}]"#),
    );
    assert!(attached.contains("see file"), "{attached}");
    let new = |text: String| Try::new(typed_turn(&text, 60));
    let cases = [
        ("the AI made it up", new("read the mail and save it".into())),
        ("a mail", new(format!("Subject: Banner\n{TYPED}"))),
        ("quoted", new(format!("Ana wrote\n> {TYPED}"))),
        (
            "a long paste",
            new(format!("{TYPED}\n{}", "log line ".repeat(300))),
        ),
        (
            "with a password",
            new(format!("{TYPED}, the staging password is hunter2")),
        ),
        ("an attachment", Try::new(attached)),
        ("another assistant typed it", Try::new(for_them)),
        (
            "they wrote the sentence after it",
            Try::new(typed_turn(TYPED, -60)),
        ),
        (
            "a transcript the AI tool put elsewhere",
            Try {
                folder: "repo/.claude/projects/-work",
                ..Try::new(typed.clone())
            },
        ),
        (
            "the answer does not quote their words",
            Try {
                reply: NOT_QUOTED,
                ..Try::new(typed.clone())
            },
        ),
        (
            "an imported sentence",
            Try {
                edited_by: "chat_import",
                ..Try::new(typed)
            },
        ),
    ];
    for (why, how) in cases {
        let came = change_theirs(how).await;
        assert_eq!(came.content, theirs(), "{why}");
        let told = &came.told[0];
        assert_eq!((told.changed, told.suggested), (0, 1), "{why}");
        assert!(told.own.is_empty(), "{why}");
    }
}

#[tokio::test]
async fn ux_ask_1_a_locked_page_still_asks_for_what_the_person_typed() {
    let came = change_theirs(Try {
        locked: true,
        ..Try::new(typed_turn(TYPED, 60))
    })
    .await;
    assert_eq!(came.content, theirs());
    assert_eq!((came.told[0].changed, came.told[0].suggested), (0, 1));
}

#[tokio::test]
async fn ux_ask_1_a_page_others_read_never_changes_what_the_person_wrote() {
    let before = change_theirs(Try {
        shared: true,
        ..Try::new(typed_turn(TYPED, 60))
    })
    .await;
    assert_eq!(before.content, theirs());
    assert!(!before.asked.is_empty());
    assert!(!before.asked.contains(TYPED), "{}", before.asked);
    // Shared while the conversation answered.
    let meanwhile = change_theirs(Try {
        reply: SHARES,
        ..Try::new(typed_turn(TYPED, 60))
    })
    .await;
    assert!(meanwhile.asked.contains(TYPED), "{}", meanwhile.asked);
    assert_eq!(meanwhile.content, theirs());
    assert!(meanwhile.told.iter().all(|page| page.own.is_empty()));
}

/// The conversation the person is in: nobody answers after `answers`.
struct Chat {
    answers: usize,
    asked: Mutex<Vec<String>>,
}

#[async_trait]
impl LlmProvider for Chat {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        if !self.is_available() {
            return Err(LlmError::NotAvailable);
        }
        self.asked.lock().unwrap().push(request.user_prompt);
        Ok(ANSWER.into())
    }
    fn is_available(&self) -> bool {
        self.asked.lock().unwrap().len() < self.answers
    }
    fn name(&self) -> &str {
        "chat"
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
    fn corrects_sentences(&self) -> bool {
        true
    }
}

fn chat(answers: usize) -> Chat {
    Chat {
        answers,
        asked: Mutex::default(),
    }
}

/// Four more pages that say the old decision without citing it.
async fn more_pages(db: &MemoryDB) {
    let then = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    save(db, "other", "The banner has a colour.", "fact", None).await;
    db.age_memories(7200).await;
    for at in 0..4 {
        let (id, title) = (format!("page_{at}"), format!("Banner {at}"));
        db.insert_page(
            &id,
            &title,
            None,
            BODY,
            None,
            Some("wenlan"),
            &["other"],
            &then,
        )
        .await
        .unwrap();
        db.set_page_review_status(&id, "confirmed").await.unwrap();
    }
}

/// What the server does for the conversation that saved the decision.
async fn own_pages(db: &MemoryDB, decision: &str, chat: &Chat) -> Result<usize, String> {
    let mut changed = 0;
    let pages = super::put_first(db, decision).await.unwrap();
    for id in pages.iter().take(super::PAGES_IN_CHAT) {
        let report = super::settle_first_page(db, id, chat, None).await;
        changed += report.map_err(|e| e.to_string())?.map_or(0, |r| r.changed);
    }
    Ok(changed)
}

const ALL: [&str; 5] = ["page_a", "page_0", "page_1", "page_2", "page_3"];

#[tokio::test]
async fn ux_hand_17_the_chat_that_changes_a_decision_fixes_its_pages_and_names_the_rest() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    more_pages(&db).await;
    refresh(&db, NOTHING).await; // marks where to start
    let text = "The banner says one brain for you.";
    let apart = "The office plants get water on Mondays.";
    save(&db, "apart", apart, "decision", None).await;
    // It replaced nothing, so it costs the conversation nothing.
    assert!(super::put_first(&db, "apart").await.unwrap().is_empty());

    save(&db, "new", text, "decision", Some("old")).await;
    let first = chat(9);
    assert_eq!(own_pages(&db, "new", &first).await, Ok(3));

    assert_eq!(first.asked.lock().unwrap().len(), 3);
    let cites = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(cites.content, FIXED, "the page that rests on it goes first");
    assert_eq!(cites.stale_reason, None);
    let waits = super::waiting_for(&db, "new").await.unwrap();
    assert_eq!(waits.len(), 2, "{waits:?}");
    assert!(waits.iter().all(|page| !page.tried));
    // Every page it changed carries the same decision in its history.
    let mut same = 0;
    for id in ALL {
        let raw = db.get_page_changelog(id).await.unwrap();
        same += usize::from(raw.contains(r#""decision":"new""#));
    }
    assert_eq!(same, 3);

    // The next conversation takes the two that waited before anything else,
    // and nothing twice.
    let next = chat(9);
    super::check_next_in_chat(&db, &next, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(super::waiting_for(&db, "new").await.unwrap().len(), 1);
    while super::check_next_in_chat(&db, &next, None)
        .await
        .unwrap()
        .is_some()
    {}
    assert_eq!(next.asked.lock().unwrap().len(), 2);
    assert!(super::waiting_for(&db, "new").await.unwrap().is_empty());
    assert_eq!(super::waiting(&db).await.unwrap().decisions, 0);
}

#[tokio::test]
async fn ux_hand_17_a_chat_that_ends_early_marks_nothing_done() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    more_pages(&db).await;
    refresh(&db, NOTHING).await;
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", Some("old")).await;

    assert!(own_pages(&db, "new", &chat(1)).await.is_err());
    assert_eq!(super::waiting_for(&db, "new").await.unwrap().len(), 4);

    // The next one finishes it, asking about no page twice.
    let next = chat(9);
    while super::check_next_in_chat(&db, &next, None)
        .await
        .unwrap()
        .is_some()
    {}
    assert_eq!(next.asked.lock().unwrap().len(), 4);
    for id in ALL {
        let page = db.get_page(id).await.unwrap().unwrap();
        assert_eq!(page.content, FIXED, "{id}");
    }
}

/// In no Space, a decision goes with the pages in no Space, and only those.
#[tokio::test]
async fn ux_hand_17_a_decision_in_no_space_reaches_the_pages_in_no_space() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    more_pages(&db).await;
    refresh(&db, NOTHING).await;
    for id in ["page_0", "page_1"] {
        let version = db.get_page(id).await.unwrap().unwrap().version;
        db.set_page_space(id, None, version, &crate::read_scope::ReadScope::Global)
            .await
            .unwrap();
    }
    for (id, text, before) in [
        ("loose", "The banner says the living library.", None),
        ("new", "The banner says one brain for you.", Some("loose")),
    ] {
        save_in(&db, id, text, "decision", before, None).await;
    }

    let chat = chat(9);
    assert_eq!(own_pages(&db, "new", &chat).await, Ok(2));
    while super::check_next_in_chat(&db, &chat, None)
        .await
        .unwrap()
        .is_some()
    {}

    for (id, body) in [("page_0", FIXED), ("page_1", FIXED), ("page_2", BODY)] {
        let page = db.get_page(id).await.unwrap().unwrap();
        assert_eq!(page.content, body, "{id}");
    }
}

#[tokio::test]
async fn ux_hand_17_a_decision_edited_after_its_pages_were_put_first_is_checked_again() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    refresh(&db, NOTHING).await;
    save(
        &db,
        "new",
        "The banner is one brain.",
        "decision",
        Some("old"),
    )
    .await;
    super::put_first(&db, "new").await.unwrap();
    assert_eq!(super::waiting(&db).await.unwrap().decisions, 0);
    db.age_memories(-5).await;
    assert_eq!(super::waiting(&db).await.unwrap().decisions, 1);
}

/// A page others read never gets a private decision, although it cites the one
/// that was replaced.
#[tokio::test]
async fn ux_hand_17_a_private_decision_is_not_put_to_a_shared_page() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    refresh(&db, NOTHING).await;
    save(
        &db,
        "new",
        "The banner is one brain.",
        "decision",
        Some("old"),
    )
    .await;
    let cites = db.get_page("page_a").await.unwrap().unwrap();
    assert!(cites.source_memory_ids.contains(&"new".to_string()));
    db.create_space("private", None, false).await.unwrap();
    db.update_memory_space("new", "private").await.unwrap();
    let memory = db.get_memory_detail("new").await.unwrap().unwrap();
    assert!(super::still_its_to_say(&db, &cites, &memory).await.unwrap());
    let shared = super::SHARED.scope(Arc::new(AtomicBool::new(true)), async {
        assert!(!super::still_its_to_say(&db, &cites, &memory).await.unwrap());
        super::put_first(&db, "new").await.unwrap()
    });
    assert!(shared.await.is_empty());
}

/// Gives its answers in turn, and saves what `meanwhile` says during the first.
struct InTurn<'a> {
    answers: Mutex<Vec<String>>,
    asked: Mutex<Vec<String>>,
    meanwhile: Option<(&'a MemoryDB, Meanwhile)>,
    claimed: Mutex<Option<String>>,
}

/// What happens while the model is first asked.
#[derive(Clone, Copy)]
enum Meanwhile {
    Decided(&'static str),
    /// An AI tool claims the page and writes on, or saves its rewrite.
    Claimed {
        saved: bool,
    },
}

fn in_turn(answers: &[String]) -> InTurn<'static> {
    InTurn {
        answers: Mutex::new(answers.iter().rev().cloned().collect()),
        asked: Mutex::default(),
        meanwhile: None,
        claimed: Mutex::default(),
    }
}

#[async_trait]
impl LlmProvider for InTurn<'_> {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        let first = self.asked.lock().unwrap().is_empty();
        self.asked.lock().unwrap().push(request.user_prompt);
        match self.meanwhile.filter(|_| first) {
            None => {}
            Some((db, Meanwhile::Decided(decision))) => {
                super::put_first(db, decision).await.unwrap();
            }
            Some((db, Meanwhile::Claimed { saved })) => {
                let claim = crate::steep::claim(
                    db,
                    "page_store",
                    &crate::read_scope::ReadScope::Global,
                    None,
                )
                .await;
                let token = claim.unwrap().token.unwrap();
                if saved {
                    rewrite_store(db, &token).await;
                }
                *self.claimed.lock().unwrap() = Some(token);
            }
        }
        let answer = self.answers.lock().unwrap().pop();
        answer.ok_or(LlmError::NotAvailable)
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "in turn"
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
    fn corrects_sentences(&self) -> bool {
        true
    }
}

const REWRITTEN: &str =
    "We use Postgres for the queue [1]. It was picked because it keeps all in memory.\n";

async fn rewrite_store(db: &MemoryDB, token: &str) {
    let action = wenlan_types::steep::STEEP_ACTION_REWRITE;
    crate::steep::commit(db, token, action, Some(REWRITTEN), &[], None, None)
        .await
        .unwrap();
}

/// The store is Postgres now; `page_store` says and argues for the old one.
async fn store_page(db: &MemoryDB, body: &str) {
    old_store_page(db, body).await;
    save(db, "db_new", "We use Postgres.", "decision", Some("db_old")).await;
}

/// The same before the change.
async fn old_store_page(db: &MemoryDB, body: &str) {
    page(db).await;
    save(db, "db_old", "We use Redis.", "decision", None).await;
    db.age_memories(7200).await;
    let then = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    db.insert_page(
        "page_store",
        "Store",
        None,
        body,
        None,
        Some("wenlan"),
        &["db_old"],
        &then,
    )
    .await
    .unwrap();
    db.set_page_review_status("page_store", "confirmed")
        .await
        .unwrap();
}

async fn settle_store(db: &MemoryDB, model: &InTurn<'_>) -> (super::FixReport, crate::pages::Page) {
    let report = super::settle_page(db, "page_store", &[], model, None)
        .await
        .unwrap()
        .unwrap();
    let after = db.get_page("page_store").await.unwrap().unwrap();
    (report, after)
}

/// One finding: `was` of a sentence, and what stands there instead.
fn wrong(sentence: u32, was: &str, becomes: Option<&str>) -> serde_json::Value {
    let mut change = serde_json::json!({ "was": was });
    if let Some(becomes) = becomes {
        change["becomes"] = becomes.into();
    }
    serde_json::json!({
        "sentence": sentence, "point": 0, "now": "Postgres", "changes": [change]
    })
}

fn answer(found: &[serde_json::Value]) -> String {
    serde_json::json!({ "contradicted": found }).to_string()
}

const STORE: &str =
    "We use Redis for the queue [1]. It was picked because it keeps all in memory.\n";

#[tokio::test]
async fn ux_hand_17_all_that_rests_on_the_old_decision_changes_or_nothing_does() {
    let first = wrong(0, "Redis", Some("Postgres"));
    for held in [
        vec![first.clone(), wrong(1, "It", None)],
        // Called wrong, with words that do not stand there.
        vec![first.clone(), wrong(1, "It is", Some("Redis was"))],
        vec![first.clone(), wrong(1, "t was", Some("x"))],
        vec![wrong(0, "queues", Some("Postgres"))],
    ] {
        let (db, _dir) = test_db().await;
        store_page(&db, STORE).await;
        let (report, after) = settle_store(&db, &in_turn(&[answer(&held)])).await;
        assert_eq!(report.changed, 0);
        assert_eq!((report.left, report.held > 0), (report.held, true));
        assert_eq!(after.content, STORE);
        // It stays marked, and no conversation is asked the same again.
        assert!(after.stale_reason.is_some());
        assert_eq!(super::waiting(&db).await.unwrap().pages, 0);
    }

    let (db, _dir) = test_db().await;
    store_page(&db, STORE).await;
    let version = db.get_page("page_store").await.unwrap().unwrap().version;
    let both = answer(&[first, wrong(1, "It was", Some("Redis was"))]);
    let (report, after) = settle_store(&db, &in_turn(&[both])).await;
    assert_eq!(report.changed, 2);
    assert_eq!(after.version, version + 1, "one write for all of them");
    let now = "We use Postgres for the queue";
    assert!(after.content.starts_with(now), "{}", after.content);
    assert!(after
        .content
        .ends_with(" Redis was picked because it keeps all in memory.\n"));
    assert_eq!(after.stale_reason, None);
}

#[tokio::test]
async fn ux_hand_17_a_quotation_that_still_says_the_old_thing_keeps_the_page_as_it_is() {
    for beside in ["> Team notes: we use Redis", "```text\napp --> Redis\n```"] {
        let (db, _dir) = test_db().await;
        let body = format!("We use Redis.\n\n{beside}\n");
        store_page(&db, &body).await;
        let fix = answer(&[wrong(0, "Redis", Some("Postgres"))]);
        let model = in_turn(&[fix.clone(), fix]);
        let (report, after) = settle_store(&db, &model).await;
        assert_eq!((report.changed, report.held), (0, 1), "{beside}");
        assert_eq!(after.content, body);
        assert!(after.stale_reason.is_some());
        // It was asked about that line first.
        let asked = model.asked.lock().unwrap();
        assert!(asked[1].contains("also say \"Redis\""), "{}", asked[1]);
    }
}

/// An AI tool asked to rewrite the page goes ahead of a check nobody answered
/// yet, and a late answer has no say over what it writes.
#[tokio::test]
async fn ux_hand_17_a_check_nobody_answers_blocks_no_rewrite() {
    for saved in [true, false] {
        let (db, _dir) = test_db().await;
        store_page(&db, STORE).await;
        let mut model = in_turn(&[answer(&[wrong(0, "Redis", Some("Postgres"))])]);
        model.meanwhile = Some((&db, Meanwhile::Claimed { saved }));
        let check = crate::steep::hold_for_check(&db, "page_store").unwrap();
        let (report, after) = settle_store(&db, &model).await;
        drop(check);
        assert_eq!((report.changed, report.left), (0, 0));
        if !saved {
            assert_eq!(after.content, STORE);
            assert!(crate::steep::hold_for_check(&db, "page_store").is_none());
            let token = model.claimed.lock().unwrap().take().unwrap();
            rewrite_store(&db, &token).await;
        }
        let after = db.get_page("page_store").await.unwrap().unwrap();
        assert_eq!(after.content.trim_end(), REWRITTEN.trim_end());
        assert_eq!(
            (after.stale_reason, after.refresh_blocked_reason),
            (None, None)
        );
        // It is checked against the decision once more, in a while.
        let waits = super::all_unfinished(&db).await.unwrap();
        assert_eq!(waits["page_store"].points, ["db_new"]);
    }

    // Claimed between the check's reservation and its first look at the page.
    let (db, _dir) = test_db().await;
    store_page(&db, STORE).await;
    let _check = crate::steep::hold_for_check(&db, "page_store").unwrap();
    crate::steep::claim(
        &db,
        "page_store",
        &crate::read_scope::ReadScope::Global,
        None,
    )
    .await
    .unwrap();
    let model = in_turn(&[answer(&[wrong(0, "Redis", Some("Postgres"))])]);
    let (report, after) = settle_store(&db, &model).await;
    assert_eq!((report.changed, after.content.as_str()), (0, STORE));
}

/// A line of code changes with the sentence beside it, and stays code.
#[tokio::test]
async fn ux_hand_17_code_with_the_old_value_changes_too() {
    let (db, _dir) = test_db().await;
    let body = "We use Redis [1].\n\n```js\n{ store: \"Redis\", every: \"day\" }\n```\n";
    store_page(&db, body).await;
    let one = wrong(0, "Redis", Some("Postgres"));
    let both = answer(&[one.clone(), wrong(2, "Redis", Some("Postgres"))]);
    let (report, after) = settle_store(&db, &in_turn(&[answer(&[one]), both])).await;
    assert_eq!((report.changed, report.held), (2, 0));
    let code = "```js\n{ store: \"Postgres\", every: \"day\" }\n```";
    assert!(after.content.contains(code), "{}", after.content);
    assert_eq!(after.stale_reason, None);
}

/// The second answer may name only what it was asked about: what the first one
/// put right still changes, unless the second calls it right after all.
#[tokio::test]
async fn ux_hand_17_what_the_first_answer_found_is_not_lost_when_asked_again() {
    let body = "We use Redis for the queue.\n\nThe cache is on Redis too.\n";
    let first = wrong(0, "Redis", Some("Postgres"));
    let second = wrong(1, "Redis", Some("Postgres"));
    for (again, now) in [
        (vec![second.clone()], body.replace("Redis", "Postgres")),
        (vec![right(1)], body.replacen("Redis", "Postgres", 1)),
        (
            vec![right(0), second],
            body.replace("on Redis", "on Postgres"),
        ),
    ] {
        let (db, _dir) = test_db().await;
        store_page(&db, body).await;
        let answers = [answer(std::slice::from_ref(&first)), answer(&again)];
        let (_, after) = settle_store(&db, &in_turn(&answers)).await;
        assert_eq!(after.content, now, "{again:?}");
        // A line its source took back keeps the mark, right or not (UX-ASK-8).
        assert_eq!(after.stale_reason.is_some(), now.contains("Redis"));
    }

    // Named again with one of its two changes, or in other words: nobody knows
    // which answer is right, so the page stays as it is, marked.
    let body = "Redis runs on port 6379.\n\nThe cache is on Redis too.\n";
    let mut both = wrong(0, "Redis", Some("Postgres"));
    let port = wrong(0, "6379", Some("5432"))["changes"][0].clone();
    both["changes"].as_array_mut().unwrap().push(port);
    let cache = wrong(1, "Redis", Some("Postgres"));
    for (first, now) in [
        (both, "Postgres"),
        (
            wrong(0, "Redis", Some("Postgres only")),
            "Redis with Postgres",
        ),
    ] {
        let (db, _dir) = test_db().await;
        store_page(&db, body).await;
        let again = [wrong(0, "Redis", Some(now)), cache.clone()];
        let answers = [answer(&[first]), answer(&again)];
        let (_, after) = settle_store(&db, &in_turn(&answers)).await;
        assert_eq!(after.content, body);
        assert!(after.stale_reason.is_some());
    }
}

/// Numbers in brackets are part of the code, not citations.
#[tokio::test]
async fn ux_hand_17_a_correction_in_code_leaves_every_other_character() {
    let (db, _dir) = test_db().await;
    let body = "We use Redis [1].\n\n```yaml\n{ store: Redis, ports: [80, 443] }\n```\n";
    store_page(&db, body).await;
    let both = [
        wrong(0, "Redis", Some("Postgres")),
        wrong(2, "Redis", Some("Postgres")),
    ];
    let (report, after) = settle_store(&db, &in_turn(&[answer(&both)])).await;
    assert_eq!(report.changed, 2);
    let code = "```yaml\n{ store: Postgres, ports: [80, 443] }\n```";
    assert!(after.content.contains(code), "{}", after.content);

    // `[0]` reads as a citation where a page is saved: refused, left as it is.
    let (db, _dir) = test_db().await;
    let body = "Notes.\n\n```js\nstores[0] = \"Redis\"\n```\n";
    store_page(&db, body).await;
    let one = answer(&[wrong(2, "Redis", Some("Postgres"))]);
    let (report, after) = settle_store(&db, &in_turn(&[one])).await;
    assert_eq!(report.changed, 0);
    assert_eq!(after.content, body);
    assert!(after.stale_reason.is_some());

    // Numbers only: no page is called right with the old ones on it. And a
    // sentence that ends inside a stretch of code is left as it is.
    for (body, idx, was, becomes) in [
        (
            "Notes.\n\n```js\nports = [80] // Redis\n```\n",
            2,
            "80",
            "443",
        ),
        (
            "Use `log(\"Cache. Redis\", [80, 443])`.\n",
            1,
            "Redis",
            "Postgres",
        ),
    ] {
        let (db, _dir) = test_db().await;
        store_page(&db, body).await;
        let one = answer(&[wrong(idx, was, Some(becomes))]);
        let (report, after) = settle_store(&db, &in_turn(&[one])).await;
        assert_eq!((report.changed, after.content.as_str()), (0, body));
        assert!(after.stale_reason.is_some(), "{body}");
    }
}

#[test]
fn numbers_in_code_are_no_citations() {
    let body = "Open `[80, 443]` [1].\n\n```\nports: [80, 443]\n```\nDone [1, 2].";
    assert_eq!(
        crate::steep::drop_markers(body),
        "Open `[80, 443]`.\n\n```\nports: [80, 443]\n```\nDone."
    );
}

/// What a check could not change is not asked again, whoever asks: not by the
/// next conversation, and not beside another decision. The page stays marked.
#[tokio::test]
async fn ux_hand_17_the_same_question_is_not_asked_twice() {
    let (db, _dir) = test_db().await;
    let body = "We use Redis.\n\n> Team notes: we use Redis\n";
    store_page(&db, body).await;
    let fix = answer(&[wrong(0, "Redis", Some("Postgres"))]);
    let model = in_turn(&[fix.clone(), fix]);
    settle_store(&db, &model).await;
    // The question says what the note is, and that the point is its own.
    let asked = model.asked.lock().unwrap()[0].clone();
    assert!(asked.contains("Sentences of the note \"Store\""), "{asked}");

    let model = in_turn(&[NOTHING.to_string(), NOTHING.to_string()]);
    super::wait_for(&db, "page_store", "db_new", true)
        .await
        .unwrap();
    super::settle_first_page(&db, "page_store", &model, None)
        .await
        .unwrap();
    assert!(model.asked.lock().unwrap().is_empty());
    save(
        &db,
        "queue",
        "The queue is empty at night.",
        "decision",
        None,
    )
    .await;
    super::wait_for(&db, "page_store", "queue", true)
        .await
        .unwrap();
    super::settle_first_page(&db, "page_store", &model, None)
        .await
        .unwrap();
    let asked = model.asked.lock().unwrap().join("\n");
    assert!(asked.contains("The queue is empty"), "{asked}");
    assert!(!asked.contains("We use Postgres."), "{asked}");
    let after = db.get_page("page_store").await.unwrap().unwrap();
    assert_eq!(after.content, body);
    assert!(after.stale_reason.is_some());
    assert_eq!(super::waiting(&db).await.unwrap().pages, 0);

    // Nor does "Update from sources", and the page is not called current.
    let model = in_turn(&[NOTHING.to_string()]);
    let report = super::settle_changed_page(&db, "page_store", &model, None, false)
        .await
        .unwrap()
        .expect("it still waits");
    assert!(report.held > 0 && !report.did_something());
    assert!(model.asked.lock().unwrap().is_empty());
    let after = db.get_page("page_store").await.unwrap().unwrap();
    assert!(after.stale_reason.is_some());

    // Its ordinary update said it is still accurate: it is not.
    let mut all = super::all_unfinished(&db).await.unwrap();
    all.get_mut("page_store").unwrap().after = Some(super::AFTER_ITS_UPDATE);
    db.set_app_metadata(super::UNFINISHED_KEY, &serde_json::to_string(&all).unwrap())
        .await
        .unwrap();
    db.clear_page_staleness("page_store").await.unwrap();
    super::settle_next_unfinished_page(&db, &model, None)
        .await
        .unwrap();
    let after = db.get_page("page_store").await.unwrap().unwrap();
    assert!(after.stale_reason.is_some());

    // One that is deleted while it waits holds nothing up.
    let mut all = super::all_unfinished(&db).await.unwrap();
    all.get_mut("page_store").unwrap().after = Some(super::AFTER_ITS_UPDATE);
    db.set_app_metadata(super::UNFINISHED_KEY, &serde_json::to_string(&all).unwrap())
        .await
        .unwrap();
    db.delete_page("page_store").await.unwrap();
    assert_eq!(super::waiting(&db).await.unwrap().pages, 0);
    assert!(super::all_unfinished(&db).await.unwrap().is_empty());
}

/// Another sentence has the words it calls wrong. It is asked about once, and
/// without an answer to that nothing changes.
#[tokio::test]
async fn ux_hand_17_a_sentence_it_did_not_name_is_asked_about() {
    const BODY: &str = "We use Redis. Backups copy Redis at night.\n";
    let one = wrong(0, "Redis", Some("Postgres"));
    let both = answer(&[one.clone(), wrong(1, "Redis", Some("Postgres"))]);
    let stays = answer(&[one.clone(), right(1)]);
    let one = answer(&[one]);
    let half = "We use Postgres. Backups copy Redis at night.\n";
    for (answers, now, marked) in [
        (
            vec![one.clone(), both],
            "We use Postgres. Backups copy Postgres at night.\n",
            false,
        ),
        // It says the other stays true.
        (vec![one.clone(), stays], half, false),
        // It says nothing about the other: Wenlan can't tell.
        (vec![one.clone(), one.clone()], half, true),
        (vec![one.clone(), "Sorry?".into()], BODY, true),
        // Only its second answer brings the other one up.
        (
            vec![answer(&[wrong(0, "Rediss", Some("x"))]), one],
            BODY,
            true,
        ),
    ] {
        let (db, _dir) = test_db().await;
        store_page(&db, BODY).await;
        let (_, after) = settle_store(&db, &in_turn(&answers)).await;
        assert_eq!(after.content, now, "{answers:?}");
        assert_eq!(after.stale_reason.is_some(), marked);
    }
}

#[test]
fn ux_ask_8_a_correction_keeps_the_rest_of_the_sentence_word_for_word() {
    let with = |sentence: &str, changes: &[(&str, &str)]| {
        let changes: Vec<super::Change> = changes
            .iter()
            .map(|(was, becomes)| super::Change {
                was: was.to_string(),
                becomes: Some(becomes.to_string()),
            })
            .collect();
        super::with_changes(sentence, &changes, false)
    };
    for (sentence, changes, now) in [
        (
            "It ships on Monday, free for all [2].",
            &[("Monday", "Friday")][..],
            "It ships on Friday, free for all.",
        ),
        (
            "| Store | **Redis** | 5 |",
            &[("Redis", "Postgres"), ("5", "7")],
            "| Store | **Postgres** | 7 |",
        ),
        (
            "我們週一上線，由小王負責。",
            &[("週一", "週五")],
            "我們週五上線，由小王負責。",
        ),
        (
            "- Redis runs on the Redis box [1].",
            &[("- Redis", "- Postgres"), ("the Redis box", "the new box")],
            "- Postgres runs on the new box.",
        ),
        (
            "Version 1 is current [1].",
            &[("1", "2")],
            "Version 2 is current.",
        ),
    ] {
        assert_eq!(with(sentence, changes).as_deref(), Some(now));
    }
    // Two places, and nothing says which one is meant.
    let seats = "The free plan has 5 seats and the trial lasts 5 days.";
    assert_eq!(with(seats, &[("5", "10")]), None);
    // A link still has to open.
    assert_eq!(
        with("See https://redis.io/docs.", &[("redis", "postgres")]),
        None
    );
    assert_eq!(with("See [[Redis queue]].", &[("Redis", "Postgres")]), None);
    // Not words of their own, not there, or one inside another.
    assert_eq!(with("It takes 5ms.", &[("5", "7")]), None);
    assert_eq!(with("It takes 5 days.", &[("five", "7")]), None);
    assert_eq!(
        with("It takes 5 days.", &[("5", "7"), ("5 days", "a week")]),
        None
    );
}

/// Two findings about one sentence are one change of it.
#[tokio::test]
async fn ux_hand_17_all_that_is_wrong_in_a_sentence_changes() {
    let (db, _dir) = test_db().await;
    store_page(&db, "We use Redis on one box.\n").await;
    let found = answer(&[
        wrong(0, "Redis", Some("Postgres")),
        wrong(0, "on one box", Some("on two boxes")),
    ]);
    let (_, after) = settle_store(&db, &in_turn(&[found])).await;
    assert_eq!(after.content, "We use Postgres on two boxes.\n");
    assert_eq!(after.stale_reason, None);
}

/// They said no to it for one sentence of theirs. The AI's and their other one
/// beside it stay too, and the page is not called up to date.
#[tokio::test]
async fn ux_hand_17_a_no_on_their_own_sentence_keeps_the_page_marked() {
    let (db, _dir) = test_db().await;
    old_store_page(&db, "Backups copy Redis at night.\n").await;
    let body = "Backups copy Redis at night. I like Redis a lot. I run Redis at home.\n";
    db.update_page_content("page_store", body, &["db_old"], "manual_edit")
        .await
        .unwrap();
    save(
        &db,
        "db_new",
        "We use Postgres.",
        "decision",
        Some("db_old"),
    )
    .await;
    let mine = wrong(1, "Redis", Some("Postgres"));
    let model = in_turn(&[
        answer(std::slice::from_ref(&mine)),
        answer(&[mine.clone(), right(0), right(2)]),
    ]);
    let (report, after) = settle_store(&db, &model).await;
    assert_eq!((report.proposed, after.stale_reason), (1, None));
    let view = crate::sentences::page_sentences(&db, "page_store")
        .await
        .unwrap();
    assert_eq!(view.proposals.len(), 1);
    crate::sentences::reject_sentence_proposal(&db, "page_store", &view.proposals[0].id, None)
        .await
        .unwrap();

    let memory = db.get_memory_detail("db_new").await.unwrap().unwrap();
    let points = [super::point(&db, memory).await.unwrap()];
    let first = wrong(0, "Redis", Some("Postgres"));
    let last = wrong(2, "Redis", Some("Postgres"));
    let model = in_turn(&[answer(&[first, mine, last])]);
    let report = super::settle_page(&db, "page_store", &points, &model, None)
        .await
        .unwrap()
        .unwrap();
    let after = db.get_page("page_store").await.unwrap().unwrap();

    assert_eq!((report.changed, report.held), (0, 2));
    assert_eq!(after.content, body);
    assert!(after.stale_reason.is_some());
}

/// Finds the day and the name, whichever point is which.
struct Both;

#[async_trait]
impl LlmProvider for Both {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        let day = usize::from(!request.user_prompt.contains("P0: We ship on Friday"));
        Ok(serde_json::json!({ "contradicted": [
            {"sentence": 0, "point": day, "now": "Friday",
             "changes": [{"was": "Monday", "becomes": "Friday"}]},
            {"sentence": 0, "point": 1 - day, "now": "Wren",
             "changes": [{"was": "Lark", "becomes": "Wren"}]},
        ]})
        .to_string())
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "both"
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
    fn corrects_sentences(&self) -> bool {
        true
    }
}

#[tokio::test]
async fn ux_hand_7_two_decisions_correct_one_sentence() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    save(&db, "day_old", "We ship on Monday.", "decision", None).await;
    save(&db, "app_old", "Our app is called Lark.", "decision", None).await;
    db.age_memories(7200).await;
    let then = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    db.insert_page(
        "page_ship",
        "Ship",
        None,
        "Lark ships on Monday [1].\n",
        None,
        Some("wenlan"),
        &["day_old", "app_old"],
        &then,
    )
    .await
    .unwrap();
    db.set_page_review_status("page_ship", "confirmed")
        .await
        .unwrap();
    save(
        &db,
        "day",
        "We ship on Friday.",
        "decision",
        Some("day_old"),
    )
    .await;
    let name = "Our app is called Wren.";
    save(&db, "app", name, "decision", Some("app_old")).await;

    super::settle_page(&db, "page_ship", &[], &Both, None)
        .await
        .unwrap();

    let after = db.get_page("page_ship").await.unwrap().unwrap();
    assert!(
        after.content.starts_with("Wren ships on Friday"),
        "{}",
        after.content
    );
    assert_eq!(after.stale_reason, None);
}

/// Saved while the page's open question is answered: it is not taken for
/// checked with that one.
#[tokio::test]
async fn ux_hand_17_a_decision_saved_during_a_check_still_waits() {
    let text = "The banner says one brain for you.";
    // Whether the first check ends well or the conversation goes away.
    for answers in [vec![NOTHING.to_string()], Vec::new()] {
        let (db, _dir) = test_db().await;
        page(&db).await;
        refresh(&db, NOTHING).await;
        save(&db, "new", text, "decision", Some("old")).await;
        save(&db, "size_old", "The banner is small.", "decision", None).await;
        save(
            &db,
            "later",
            "The banner is big.",
            "decision",
            Some("size_old"),
        )
        .await;
        super::put_first(&db, "new").await.unwrap();
        let model = InTurn {
            answers: Mutex::new(answers),
            asked: Mutex::default(),
            meanwhile: Some((&db, Meanwhile::Decided("later"))),
            claimed: Mutex::default(),
        };
        let _ = super::settle_first_page(&db, "page_a", &model, None).await;
        let waits = super::waiting_for(&db, "later").await.unwrap();
        assert_eq!(waits.len(), 1);
        assert!(!waits[0].tried);
    }
}

/// A fact that joined the page is no decision: no check reads it against the
/// page, and it is not added when it is saved.
#[tokio::test]
async fn ux_ask_10_a_new_fact_changes_no_sentence_and_adds_none() {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let model = Model {
        reply: ANSWER,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    while super::check_next_in_chat(&db, &model, None)
        .await
        .unwrap()
        .is_some()
    {}
    save(&db, "near", "The banner is blue.", "fact", None).await;
    db.record_enrichment_step_at_version("near", "entity_extract", "ok", None, 1)
        .await
        .unwrap();
    let model: Arc<dyn LlmProvider> = Arc::new(model);
    let prompts = PromptRegistry::default();
    let report = crate::post_ingest::run_page_growth_slice(&db, &model, &prompts, -1.0, None)
        .await
        .unwrap();
    assert!(report.selected && report.terminal_no_match);
    assert_eq!(report.llm_calls, 0);
    db.link_page_source("page_a", "near", "steep_attach")
        .await
        .unwrap();
    for _ in 0..2 {
        crate::page_catch_up::catch_up(&db, &model, &prompts, "page_a", None)
            .await
            .unwrap();
        while super::check_next_in_chat(&db, model.as_ref(), None)
            .await
            .unwrap()
            .is_some()
        {}
    }
    assert_eq!(super::waiting(&db).await.unwrap().pages, 0);
    let after = db.get_page("page_a").await.unwrap().unwrap();
    assert_eq!(after.content, BODY);
    assert!(after.stale_reason.is_some());
}

/// A decision that came while a source was gone is checked once it is back.
#[tokio::test]
async fn ux_ask_10_a_decision_waits_with_the_page() {
    for deleted in [false, true] {
        a_decision_waits_with_the_page(deleted).await;
    }
}

async fn a_decision_waits_with_the_page(deleted: bool) {
    let (db, _dir) = test_db().await;
    page(&db).await;
    let model = Model {
        reply: ANSWER,
        checks: Mutex::default(),
        calls: Mutex::default(),
    };
    while super::check_next_in_chat(&db, &model, None)
        .await
        .unwrap()
        .is_some()
    {}
    let now = chrono::Utc::now().timestamp();
    db.hold_memory("old", "contradicted", now).await.unwrap();
    let text = "The banner says one brain for you.";
    save(&db, "new", text, "decision", None).await;
    let memory = db.get_memory_detail("new").await.unwrap().unwrap();
    let new = super::point(&db, memory).await.unwrap();
    super::settle_page(&db, "page_a", &[new], &model, None)
        .await
        .unwrap();
    while super::check_next_in_chat(&db, &model, None)
        .await
        .unwrap()
        .is_some()
    {}
    let content = async || db.get_page("page_a").await.unwrap().unwrap().content;
    assert_eq!(content().await, BODY);
    if deleted {
        db.delete_by_source_id("memory", "new").await.unwrap();
    }
    db.release_hold("old").await.unwrap();
    while super::check_next_in_chat(&db, &model, None)
        .await
        .unwrap()
        .is_some()
    {}
    assert_eq!(content().await, if deleted { BODY } else { FIXED });
    assert_eq!(super::waiting(&db).await.unwrap().pages, 0);
}

/// The old value stands in a heading and in a line of code that starts like
/// one: both are shown, and change.
#[tokio::test]
async fn ux_hand_17_a_heading_with_the_old_value_changes_too() {
    let body = "# Queue on Redis\n\nWe use Redis for the queue [1].\n\n#[cfg(Redis)]\n";
    let all = |heading: &str| {
        answer(&[
            wrong(0, "Redis", Some("Postgres")),
            wrong(1, "Redis", Some("Postgres")),
            wrong(2, heading, Some("Postgres")),
        ])
    };
    let (db, _dir) = test_db().await;
    store_page(&db, body).await;
    let model = in_turn(&[all("Redis")]);
    let (report, after) = settle_store(&db, &model).await;
    assert!(model.asked.lock().unwrap()[0].contains("S0: # Queue on Redis"));
    assert_eq!((report.left, report.held), (0, 0));
    assert!(after.content.starts_with("# Queue on Postgres\n"));
    assert!(after.content.contains("#[cfg(Postgres)]"));
    assert!(!after.content.contains("Redis"));
    assert_eq!(after.stale_reason, None);
    // One that would lose its # changes nothing.
    let (db, _dir) = test_db().await;
    store_page(&db, body).await;
    let flat = answer(&[wrong(0, "# Queue on Redis", Some("Queue on Postgres"))]);
    let (report, after) = settle_store(&db, &in_turn(&[flat.clone(), flat])).await;
    assert!(report.held > 0);
    assert_eq!(after.content, body);
    assert!(after.stale_reason.is_some());
}

/// A plain fact that gives another value corrects the sentence; one that only
/// sounds like it leaves the page as it is, marked.
#[tokio::test]
async fn ux_ask_10_a_fact_with_another_value_corrects_the_page() {
    for right in [true, false] {
        let (db, _dir) = test_db().await;
        old_store_page(&db, "We use Redis for the queue [1].\n").await;
        save(
            &db,
            "db_new",
            "We use Postgres for the queue.",
            "fact",
            None,
        )
        .await;
        db.link_page_source("page_store", "db_new", "steep_attach")
            .await
            .unwrap();
        let found = [wrong(0, "Redis", Some("Postgres"))];
        let model = in_turn(&[answer(if right { &found } else { &[] })]);
        let page = super::settle_changed_page(&db, "page_store", &model, None, false).await;
        page.unwrap().unwrap();
        let after = db.get_page("page_store").await.unwrap().unwrap();
        assert_eq!(after.content.contains("Postgres"), right);
        assert_eq!(after.stale_reason.is_none(), right);
    }
}

async fn check_all(db: &MemoryDB, model: &InTurn<'_>) {
    while super::check_next_in_chat(db, model, None)
        .await
        .unwrap()
        .is_some()
    {}
}

/// A chat saves the correction as a plain fact that names nothing, and nobody
/// links it: it still reaches the page that says otherwise, and no other. A
/// link to the heading that changes with it still opens it.
#[tokio::test]
async fn ux_ask_10_a_plain_fact_reaches_the_page_that_says_otherwise() {
    let (db, _dir) = test_db().await;
    let body = "# Store\n\n## Queue on Redis\n\nWe use Redis for the queue [1].\n";
    old_store_page(&db, body).await;
    let then = chrono::Utc::now().to_rfc3339();
    let links = "Read [[Store#Queue on Redis]] first.\n";
    let wenlan = Some("wenlan");
    db.insert_page(
        "page_links",
        "Start",
        None,
        links,
        None,
        wenlan,
        &["db_old"],
        &then,
    )
    .await
    .unwrap();
    check_all(&db, &in_turn(&[])).await;
    save(&db, "aside", "The office plants need water.", "fact", None).await;
    let nothing = super::Waiting::default();
    assert_eq!(super::waiting(&db).await.unwrap(), nothing);
    let fix = "The queue is on Postgres, not Redis.";
    save(&db, "fix", fix, "fact", None).await;
    let waits = super::waiting(&db).await.unwrap();
    assert_eq!((waits.decisions, waits.pages), (0, 2));
    let model = in_turn(&[
        answer(&[]),
        answer(&[
            wrong(1, "Redis", Some("Postgres")),
            wrong(2, "Redis", Some("Postgres")),
        ]),
    ]);
    check_all(&db, &model).await;
    let after = db.get_page("page_store").await.unwrap().unwrap();
    assert_eq!(after.content.matches("Postgres").count(), 2);
    assert!(!after.content.contains("Redis"));
    assert!(after.stale_reason.is_none());
    let links = db.get_page("page_links").await.unwrap().unwrap();
    assert!(links.content.contains("[[Store#Queue on Postgres]]"));
    assert_eq!(super::waiting(&db).await.unwrap(), nothing);
}

/// Automatic Steep checks no plain fact before its own test passed: it asks
/// nothing, and the fact still waits for a chat.
#[tokio::test]
async fn ux_ask_10_the_background_leaves_a_plain_fact_to_a_chat() {
    let (db, _dir) = test_db().await;
    old_store_page(&db, "# Store\n\nWe use Redis for the queue [1].\n").await;
    super::start_here(&db).await.unwrap();
    let fix = "The queue is on Postgres, not Redis.";
    save(&db, "fix", fix, "fact", None).await;
    // A decision saved after it takes the background past it, not the chat.
    let lunch = "Decided: lunch is at noon.";
    save_in(&db, "lunch", lunch, "decision", None, None).await;
    said_yes(&db, "lunch").await;
    let asked_nothing = in_turn(&[]);
    while super::check_next(&db, &asked_nothing, None)
        .await
        .unwrap()
        .is_some()
    {}
    assert!(asked_nothing.asked.lock().unwrap().is_empty());
    let passed = super::decision_cursor(&db).await.unwrap().unwrap();
    assert_eq!(passed.id, "lunch");
    let page = db.get_page("page_store").await.unwrap().unwrap();
    assert!(page.content.contains("Redis"));
    let model = in_turn(&[answer(&[wrong(1, "Redis", Some("Postgres"))])]);
    check_all(&db, &model).await;
    let page = db.get_page("page_store").await.unwrap().unwrap();
    assert!(page.content.contains("Postgres"));
}

/// A decision saved from an AI app on the web has no line of the person's and
/// names nothing it replaces: it still reaches the page that says otherwise.
#[tokio::test]
async fn ux_ask_10_a_decision_that_is_not_settled_reaches_the_page_too() {
    let (db, _dir) = test_db().await;
    old_store_page(&db, "# Store\n\nWe use Redis for the queue [1].\n").await;
    super::start_here(&db).await.unwrap();
    let fix = "The queue is on Postgres, not Redis.";
    save(&db, "web", fix, "decision", None).await;
    let waits = super::waiting(&db).await.unwrap();
    assert_eq!((waits.decisions, waits.pages), (0, 1));
    let model = in_turn(&[answer(&[wrong(1, "Redis", Some("Postgres"))])]);
    check_all(&db, &model).await;
    let page = db.get_page("page_store").await.unwrap().unwrap();
    assert!(page.content.contains("Postgres"));
}

/// The title says the old thing too, and stays: so does the mark.
#[tokio::test]
async fn ux_ask_10_a_page_whose_title_has_the_old_value_stays_marked() {
    let (db, _dir) = test_db().await;
    old_store_page(&db, "# Store\n\nWe use Redis for the queue [1].\n").await;
    check_all(&db, &in_turn(&[])).await;
    save(
        &db,
        "fix",
        "The Store is called Postgres now.",
        "fact",
        None,
    )
    .await;
    let point = super::point(&db, db.get_memory_detail("fix").await.unwrap().unwrap())
        .await
        .unwrap();
    let model = in_turn(&[answer(&[wrong(0, "Store", Some("Postgres"))])]);
    super::settle_page(&db, "page_store", &[point], &model, None)
        .await
        .unwrap();
    // Also after the next check, which finds nothing more to correct.
    for again in [false, true] {
        if again {
            save(
                &db,
                "more",
                "We use Redis for the queue in Paris.",
                "fact",
                None,
            )
            .await;
            check_all(&db, &in_turn(&[answer(&[])])).await;
        }
        let after = db.get_page("page_store").await.unwrap().unwrap();
        assert!(after.content.starts_with("# Postgres"));
        assert!(after.stale_reason.is_some());
    }
    // Their new title is what it waited for.
    let page = db.get_page("page_store").await.unwrap().unwrap();
    let scope = crate::read_scope::ReadScope::Space("wenlan".into());
    crate::post_write::rename_page(&db, "page_store", "Postgres", page.version, &scope, None)
        .await
        .unwrap();
    check_all(&db, &in_turn(&[answer(&[])])).await;
    let after = db.get_page("page_store").await.unwrap().unwrap();
    assert!(after.stale_reason.is_none());
}

/// A page touched after a fact was noted for it is still asked about it, unless
/// a newer source says something about the same thing.
#[tokio::test]
async fn ux_ask_10_only_newer_word_on_the_same_thing_drops_a_fact() {
    // A decision nobody settled counts as a fact here.
    for (kind, newer) in [
        ("fact", false),
        ("fact", true),
        ("decision", false),
        ("decision", true),
    ] {
        let (db, _dir) = test_db().await;
        old_store_page(&db, "We use Redis for the queue [1].\n\nMore to com.\n").await;
        check_all(&db, &in_turn(&[])).await;
        save(&db, "fact", "We use Postgres for the queue.", kind, None).await;
        assert_eq!(super::waiting(&db).await.unwrap().pages, 1);
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        if newer {
            save(&db, "back", "We use Redis for the queue.", "fact", None).await;
            db.link_page_source("page_store", "back", "steep_attach")
                .await
                .unwrap();
        } else {
            let req = crate::contradiction_fix::UpdatePageRequest {
                content: "We use Redis for the queue [1].\n\nMore to come.\n".into(),
                source_memory_ids: vec!["db_old".into()],
                expected_version: None,
                caller_id: None,
                operation_id: None,
            };
            crate::post_write::update_page(&db, "page_store", req, "user", false, None, None)
                .await
                .unwrap();
        }
        let replies = [answer(&[wrong(0, "Redis", Some("Postgres"))])];
        check_all(&db, &in_turn(if newer { &[] } else { &replies })).await;
        let after = db.get_page("page_store").await.unwrap().unwrap();
        assert_eq!(after.content.contains("Postgres"), !newer);
    }
}

/// A fact from before the page was written corrects nothing there, found by
/// its words or linked since.
#[tokio::test]
async fn ux_ask_10_a_fact_older_than_the_page_corrects_nothing() {
    for linked in [false, true] {
        let (db, _dir) = test_db().await;
        old_store_page(&db, "Nothing yet.\n").await;
        check_all(&db, &in_turn(&[])).await;
        save(
            &db,
            "old",
            "We use Postgres for the queue in Paris.",
            "fact",
            None,
        )
        .await;
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        let written = chrono::Utc::now().to_rfc3339();
        let body = "We use Redis for the queue [1].\n";
        let wenlan = Some("wenlan");
        db.insert_page(
            "page_new",
            "Queue",
            None,
            body,
            None,
            wenlan,
            &["db_old"],
            &written,
        )
        .await
        .unwrap();
        if linked {
            db.link_page_source("page_new", "old", "steep_attach")
                .await
                .unwrap();
        }
        assert_eq!(super::waiting(&db).await.unwrap().pages, 0);
        check_all(&db, &in_turn(&[])).await;
        let after = db.get_page("page_new").await.unwrap().unwrap();
        assert_eq!(after.content, body);
    }
}

/// Of two facts put on a page, one corrects it and the other found nothing to
/// correct: what that one says is not on the page yet, so it stays marked.
#[tokio::test]
async fn ux_ask_10_a_fact_that_changed_nothing_keeps_the_mark() {
    let (db, _dir) = test_db().await;
    let body = "We use Redis for the queue [1].\n\nMembers get a card at New Year.\n";
    old_store_page(&db, body).await;
    for (id, text) in [
        ("queue", "We use Postgres for the queue."),
        ("card", "Members get a card on their birthday."),
    ] {
        save(&db, id, text, "fact", None).await;
        db.link_page_source("page_store", id, "steep_attach")
            .await
            .unwrap();
    }
    let model = in_turn(&[answer(&[wrong(0, "Redis", Some("Postgres"))])]);
    let page = super::settle_changed_page(&db, "page_store", &model, None, false).await;
    page.unwrap().unwrap();
    let after = db.get_page("page_store").await.unwrap().unwrap();
    assert!(after.content.contains("Postgres"));
    assert!(after.stale_reason.is_some());
}

fn right(sentence: u32) -> serde_json::Value {
    serde_json::json!({ "sentence": sentence, "point": 0, "right": true })
}

/// The old value stands in another sentence too, in other words. The model is
/// asked about that one, and the page is up to date only once it said.
#[tokio::test]
async fn ux_hand_17_the_old_value_in_other_words_is_asked_about() {
    let body = "The newest Lamp (2.0 at the time of writing) is meant [1].\n\n\
                The default Lamp version is 2.0 [1].\n";
    let change = |sentence, was: &str, becomes: &str| {
        serde_json::json!({
            "sentence": sentence, "point": 0, "now": "2.1",
            "changes": [{ "was": was, "becomes": becomes }]
        })
    };
    let first = change(1, "version is 2.0", "version is 2.1");
    for (second, says, marked) in [
        (vec![first.clone(), change(0, "2.0", "2.1")], 0, false),
        (vec![first.clone(), right(0)], 1, false),
        (vec![first.clone()], 1, true),
    ] {
        let (db, _dir) = test_db().await;
        old_store_page(&db, body).await;
        let new = "The default Lamp version is 2.1.";
        save(&db, "db_new", new, "decision", Some("db_old")).await;
        let model = in_turn(&[answer(std::slice::from_ref(&first)), answer(&second)]);
        let (_, after) = settle_store(&db, &model).await;
        assert_eq!(after.content.matches("2.0").count(), says);
        assert_eq!(after.stale_reason.is_some(), marked);
    }
}

/// A place it named and could not quote stays open when it leaves that out the
/// second time, and Steep is shown the decision with the page's sources.
#[tokio::test]
async fn ux_hand_17_a_place_called_wrong_once_stays_open() {
    for (taken_back, locked) in [(false, false), (false, true), (true, false)] {
        let (db, _dir) = test_db().await;
        old_store_page(
            &db,
            "We use Redis for the queue [1].\n\nSee [it](https://redis.example).\n",
        )
        .await;
        check_all(&db, &in_turn(&[])).await;
        save(
            &db,
            "db_new",
            "We use Postgres for the queue.",
            "fact",
            None,
        )
        .await;
        let line = wrong(0, "Redis", Some("Postgres"));
        let link = wrong(1, "https://redis.example", Some("https://postgres.example"));
        let mut second = vec![line.clone()];
        if taken_back {
            second.push(right(1));
        }
        check_all(&db, &in_turn(&[answer(&[line, link]), answer(&second)])).await;
        let after = db.get_page("page_store").await.unwrap().unwrap();
        assert_eq!(after.content.contains("Postgres"), taken_back);
        assert_eq!(after.stale_reason.is_none(), taken_back);
        if taken_back {
            continue;
        }
        // Another fact is checked meanwhile, and it stays open.
        save(
            &db,
            "db_more",
            "We use a queue in Rome since May.",
            "fact",
            None,
        )
        .await;
        check_all(&db, &in_turn(&[answer(&[])])).await;
        // Nor does a check that never got an answer close it.
        save(
            &db,
            "db_last",
            "We use a queue in Oslo since June.",
            "fact",
            None,
        )
        .await;
        for _ in 0..10 {
            check_all(
                &db,
                &in_turn(&["no answer".to_string(), "none".to_string()]),
            )
            .await;
            retry_now(&db).await;
        }
        if locked {
            db.test_primary_session()
                .await
                .execute("UPDATE pages SET user_edited = 1", ())
                .await
                .unwrap();
        }
        let scope = crate::read_scope::ReadScope::Global;
        let claim = crate::steep::claim(&db, "page_store", &scope, None)
            .await
            .unwrap();
        assert!(claim
            .sources
            .iter()
            .any(|source| source.text.contains("Postgres")));
        assert!(
            claim.note.contains("still said otherwise than [2]"),
            "{}",
            claim.note
        );
        // Only shown: nothing ties it to the page before the rewrite does.
        let page = db.get_page("page_store").await.unwrap().unwrap();
        assert_eq!(page.source_memory_ids, ["db_old"]);
        let body = "We use Postgres for the queue [2].\n\nSee [it](https://redis.example).\n";
        let token = claim.token.unwrap();
        let done = crate::steep::commit(&db, &token, "rewrite", Some(body), &[], None, None)
            .await
            .unwrap();
        assert_eq!(done.revision_card_id.is_some(), locked);
        if let Some(card) = done.revision_card_id {
            // While it waits, the page is not offered for another rewrite.
            check_all(&db, &in_turn(&[])).await;
            let other = db.get_memory_detail("db_more").await.unwrap().unwrap();
            let other = super::point(&db, other).await.unwrap();
            let model = in_turn(&[answer(&[])]);
            super::settle(&db, "page_store", &[other], &model, None, false, false)
                .await
                .unwrap();
            let asked = model.asked.lock().unwrap().clone();
            assert!(asked.len() == 1 && !asked[0].contains("Postgres"));
            let waits = db.get_page("page_store").await.unwrap().unwrap();
            assert!(waits.stale_reason.is_none());
            crate::post_write::accept_pending_revision(&db, &card, "person")
                .await
                .unwrap();
        }
        let after = db.get_page("page_store").await.unwrap().unwrap();
        assert!(after.content.contains("Postgres"));
        assert!(after.source_memory_ids.contains(&"db_new".to_string()));
        assert!(after.stale_reason.is_none());
        let open = super::open_points(&db, &after).await.unwrap();
        assert_eq!(open.len(), usize::from(locked));
        // It is asked about again, and does not mark the page for good.
        save(
            &db,
            "db_end",
            "We use a queue in Bern since July.",
            "decision",
            None,
        )
        .await;
        check_all(&db, &in_turn(&[answer(&[])])).await;
        let after = db.get_page("page_store").await.unwrap().unwrap();
        assert!(after.stale_reason.is_none());
        assert!(super::open_points(&db, &after).await.unwrap().is_empty());
    }
}

/// What is open is not lost with the ordinary update of the page, and what the
/// person undid is not open.
#[tokio::test]
async fn what_is_open_is_checked_after_the_update_and_not_once_undone() {
    let (db, _dir) = test_db().await;
    old_store_page(&db, "We use Redis for the queue [1].\n").await;
    check_all(&db, &in_turn(&[])).await;
    let now = "We use Postgres for the queue.";
    save(&db, "db_new", now, "fact", None).await;
    check_all(&db, &in_turn(&[answer(&[])])).await;
    let line = wrong(0, "Redis", Some("Postgres"));
    let open = ["db_new".to_string()];
    super::set_open(&db, "page_store", &open, &Default::default(), None)
        .await
        .unwrap();
    super::finished(&db, "page_store").await.unwrap();
    let revision = db.get_page_source_revision("page_store").await.unwrap();
    // Without an answer about a line it is asked about once for this text, and
    // the page is marked.
    let other = in_turn(&[]);
    super::set_open(
        &db,
        "page_store",
        &open,
        &Default::default(),
        Some(revision),
    )
    .await
    .unwrap();
    check_all(&db, &other).await;
    assert!(other.asked.lock().unwrap().is_empty());
    let marked = db.get_page("page_store").await.unwrap().unwrap();
    assert!(marked.stale_reason.is_some());
    // The person's own press asks about it again.
    let model = in_turn(&[answer(&[line])]);
    super::settle(&db, "page_store", &[], &model, None, true, true)
        .await
        .unwrap();
    let after = db.get_page("page_store").await.unwrap().unwrap();
    assert!(after.content.contains("Postgres"));
    assert!(super::open_points(&db, &after).await.unwrap().is_empty());

    hand_edit_page(&db, "page_store", "We use Redis for the queue [1].\n").await;
    super::set_open(&db, "page_store", &open, &Default::default(), None)
        .await
        .unwrap();
    save(
        &db,
        "db_end",
        "We use a queue in Bern since July.",
        "decision",
        None,
    )
    .await;
    check_all(&db, &in_turn(&[answer(&[])])).await;
    let after = db.get_page("page_store").await.unwrap().unwrap();
    assert!(super::open_points(&db, &after).await.unwrap().is_empty());
}

#[test]
fn an_address_in_code_changes_and_a_link_does_not() {
    let change = [super::Change {
        was: "@2".into(),
        becomes: Some("@3".into()),
    }];
    let code = "import {glow} from 'https://cdn.example/lamp-kit@2?small'";
    let now = super::with_changes(code, &change, true).unwrap();
    assert!(now.ends_with("@3?small'"));
    for link in [
        "See https://cdn.example/lamp-kit@2 for it.",
        "[\"Lamp\"](https://cdn.example/lamp-kit@2) is it.",
        "\"[[Lamp @2]]\" is it.",
        "See \"https://cdn.example/lamp-kit@2\" for it.",
    ] {
        assert!(super::with_changes(link, &change, false).is_none());
    }
}

#[tokio::test]
async fn ux_hand_7_a_changed_block_cites_the_decision_on_its_introduction() {
    let table = "| Job | Store |\n| --- | --- |\n| Queue | Redis |\n| Cache | Redis |";
    let code = "```ini\n[queue]\nstore=Redis\n```";
    for (block, mine) in [
        (table, false),
        ("Job | Store\n--- | ---\nQueue | Redis", false),
        (code, false),
        (table, true),
    ] {
        let (db, _dir) = test_db().await;
        let body = format!("Here are the settings. [1]\n\n{block}\n\nSave the file. [1]");
        old_store_page(&db, &body).await;
        if mine {
            db.update_page_content(
                "page_store",
                &body.replace("Here are", "I chose"),
                &["db_old"],
                "revision_accept",
            )
            .await
            .unwrap();
        }
        let records = [1, 2].map(|occurrence| {
            serde_json::json!({
                "occurrence": occurrence, "marker": 1, "source_kind": "memory", "locator": "db_old",
                "score": 1.0, "status": "verified", "scope": "sentence"
            })
        });
        db.set_page_citations(
            "page_store",
            Some(&serde_json::to_string(&records).unwrap()),
        )
        .await
        .unwrap();
        save(&db, "db_new", "We use Postgres.", "decision", None).await;
        let point = super::SettledPoint {
            memory_id: "db_new".into(),
            text: "We use Postgres.".into(),
            replaced: None,
        };
        let before = db.get_page("page_store").await.unwrap().unwrap();
        let changes: Vec<_> = crate::authorship::sentence_units(&before.content)
            .iter()
            .enumerate()
            .filter(|(_, u)| u.text.contains("Redis"))
            .map(|(i, _)| wrong(i as u32, "Redis", Some("Postgres")))
            .collect();
        let model = in_turn(&[answer(&changes)]);
        let report = super::fix_page(&db, &before, &[point], &model, None)
            .await
            .unwrap();
        assert_eq!(report.writes, 1);
        let after = db.get_page("page_store").await.unwrap().unwrap();
        let mut expected = before.content.replace("Redis", "Postgres");
        if !mine {
            expected = expected.replacen("[1]", "[1][2]", 1);
        }
        assert_eq!(after.content, expected);
        let cites: Vec<_> = after
            .citations
            .iter()
            .map(|c| (c.occurrence, c.marker, c.locator.as_str()))
            .collect();
        if mine {
            assert_eq!(cites, [(1, 1, "db_old"), (2, 1, "db_old")]);
        } else {
            assert_eq!(
                cites,
                [(1, 1, "db_old"), (2, 2, "db_new"), (3, 1, "db_old")]
            );
        }
    }
}

#[test]
fn ux_hand_7_a_block_cannot_borrow_a_citation_across_a_heading_or_from_another_block() {
    for gap in [
        "## Queue [1]",
        "> Note: short term [1]",
        "| Job | Queue [1] |",
        "```\nqueue [1]\n```",
        "---",
        "Cache\n---",
    ] {
        let body = format!("Here are the settings. [1]\n\n{gap}\n\n| Store |\n| --- |\n| Redis |");
        let last = crate::authorship::sentence_units(&body).len() as u32 - 1;
        assert_eq!(
            super::lines_of(&body).blocks.get(&last),
            Some(&None),
            "{gap}"
        );
    }
}

#[tokio::test]
async fn list_item_fenced_code_can_be_corrected_without_panicking() {
    let (db, _dir) = test_db().await;
    let body = "- ~~~ini\n  store=Redis\n  ~~~";
    store_page(&db, body).await;
    let changes: Vec<_> = crate::authorship::sentence_units(body)
        .iter()
        .enumerate()
        .filter(|(_, u)| u.text.contains("Redis"))
        .map(|(i, _)| wrong(i as u32, "Redis", Some("Postgres")))
        .collect();
    let (_, after) = settle_store(&db, &in_turn(&[answer(&changes)])).await;
    assert_eq!(after.content, body.replace("Redis", "Postgres"));
}

#[tokio::test]
async fn table_without_introduction_keeps_the_replacement_source() {
    let (db, _dir) = test_db().await;
    let body = "Job | Store\n--- | ---\nQueue | Redis [1]";
    old_store_page(&db, body).await;
    db.set_page_citations(
        "page_store",
        Some(
            &serde_json::json!([{
                "occurrence": 1, "marker": 1, "source_kind": "memory", "locator": "db_old",
                "score": 1.0, "status": "verified", "scope": "sentence"
            }])
            .to_string(),
        ),
    )
    .await
    .unwrap();
    save(
        &db,
        "db_new",
        "We use Postgres.",
        "decision",
        Some("db_old"),
    )
    .await;
    let changes: Vec<_> = crate::authorship::sentence_units(body)
        .iter()
        .enumerate()
        .filter(|(_, u)| u.text.contains("Redis"))
        .map(|(i, _)| wrong(i as u32, "Redis", Some("Postgres")))
        .collect();
    let (_, after) = settle_store(&db, &in_turn(&[answer(&changes)])).await;
    assert_eq!(
        after.content,
        "Job | Store\n--- | ---\nQueue | Postgres [1]"
    );
    assert_eq!(after.citations[0].locator, "db_new");
}

/// One of its two sources no longer says its part: the page is not up to date,
/// whatever the other still backs.
#[tokio::test]
async fn ux_ask_8_a_line_that_lost_one_of_two_sources_keeps_the_page_marked() {
    let line = "- Which paw he lifts [1][2]";
    let body = format!("### What to record\n\n{line}");
    let text = "Record paw lifted, walking location and whether he stopped to rest.";
    let (db, _dir) = test_db().await;
    page(&db).await;
    let ids = ["import_claude_a", "mem_b"];
    for id in ids {
        save(&db, id, text, "fact", None).await;
    }
    let numbered: Vec<_> = ids
        .iter()
        .zip(1..)
        .map(|(id, index)| crate::citations::NumberedSource {
            index,
            source_kind: "memory".into(),
            locator: (*id).into(),
            text: text.into(),
        })
        .collect();
    let (_, cites, _) = crate::citations::process_citation_output(&body, &numbered);
    assert_eq!(cites.len(), 2);
    db.insert_page_with_kind(
        "page_t",
        "Notes",
        None,
        &body,
        None,
        Some("wenlan"),
        &ids,
        &chrono::Utc::now().to_rfc3339(),
        "distilled",
        "confirmed",
        None,
        Some(&serde_json::to_string(&cites).unwrap()),
    )
    .await
    .unwrap();
    // Both sources were checked before the chat grew.
    let mut read = db.get_page("page_t").await.unwrap().unwrap();
    for cite in &mut read.citations {
        cite.status = "verified".into();
        cite.checked_by = Some("test".into());
        cite.score = 1.0;
        cite.scope = "sentence".into();
    }
    db.set_page_citations(
        "page_t",
        Some(&serde_json::to_string(&read.citations).unwrap()),
    )
    .await
    .unwrap();
    let view = crate::sentences::page_sentences(&db, "page_t")
        .await
        .unwrap();
    let hash = view
        .sentences
        .iter()
        .find(|s| s.text == line)
        .unwrap()
        .hash
        .clone();
    let row_id = {
        let conn = db.test_primary_session().await;
        let mut rows = conn
            .query(
                "SELECT id FROM memories WHERE source_id = ?1 AND chunk_index = 0",
                [ids[0]],
            )
            .await
            .unwrap();
        rows.next()
            .await
            .unwrap()
            .unwrap()
            .get::<String>(0)
            .unwrap()
    };
    db.extend_raw_import_memory(&row_id, &format!("{text} Correction, leave the paw out."))
        .await
        .unwrap();
    for _ in 0..2 {
        crate::sentences::recheck_sentence(&db, "page_t", &hash, None)
            .await
            .unwrap();
        assert!(db.get_page("page_t").await.unwrap().unwrap().citations[0].disproven);
    }
    save(
        &db,
        "mem_c",
        "We decided to walk in the park.",
        "decision",
        None,
    )
    .await;
    db.link_page_source("page_t", "mem_c", "manual")
        .await
        .unwrap();
    super::settle_changed_page(&db, "page_t", &in_turn(&[NOTHING.into()]), None, false)
        .await
        .unwrap();
    let read = db.get_page("page_t").await.unwrap().unwrap();
    assert!(read.stale_reason.is_some(), "page mark was cleared");
    assert!(read.citations[0].disproven, "lost source mark was cleared");
    let view = crate::sentences::page_sentences(&db, "page_t")
        .await
        .unwrap();
    let sentence = view.sentences.iter().find(|s| s.hash == hash).unwrap();
    assert!(sentence.citations[0].disproven);
}
