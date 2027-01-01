// SPDX-License-Identifier: Apache-2.0
//! Automatic mode writes new pages with its own writer through steep's
//! new-page claim and commit. These run on the no-embedder scratch database.
//!
//! Holds are process-wide, so every test uses its own source ids.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::{
    look_for_stall, pages_stalled, release_set_aside, set_aside_groups, write_one_new_page,
    NewPageOutcome, STALL_LOOK_SECS,
};
use crate::db::code_basis_test::test_db;
use crate::db::MemoryDB;
use crate::llm_provider::{LlmBackend, LlmError, LlmProvider, LlmRequest};
use crate::prompts::PromptRegistry;
use crate::read_scope::ReadScope;
use wenlan_types::SteepSetAsideReason;

/// Answers the grouping call with `group`, the subject call with `subject`
/// (empty: no usable answer) and each writing call with the next of `bodies`,
/// the last one again when they run out. Counts the calls.
struct Scripted {
    group: String,
    subject: String,
    /// Words of a memory that does not belong on the page it would go into.
    stray: &'static str,
    bodies: Vec<String>,
    calls: AtomicUsize,
    labels: Mutex<Vec<String>>,
    prompts: Mutex<Vec<String>>,
    /// It may not add to a page that exists.
    only_new_pages: bool,
}

impl Scripted {
    fn new(group: &str, body: &str) -> Arc<Self> {
        Self::with_subject(group, "", &[body])
    }

    fn with_subject(group: &str, subject: &str, bodies: &[&str]) -> Arc<Self> {
        Arc::new(Self {
            group: group.to_string(),
            subject: subject.to_string(),
            stray: "newsletter",
            bodies: bodies.iter().map(|body| body.to_string()).collect(),
            calls: AtomicUsize::new(0),
            labels: Mutex::new(Vec::new()),
            prompts: Mutex::new(Vec::new()),
            only_new_pages: false,
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl LlmProvider for Scripted {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.prompts
            .lock()
            .unwrap()
            .push(request.user_prompt.clone());
        let label = request.label.unwrap_or_default();
        let mut labels = self.labels.lock().unwrap();
        let written = labels.iter().filter(|l| *l == "steep_new_write").count();
        labels.push(label.clone());
        Ok(match label.as_str() {
            "steep_new_group" => self.group.clone(),
            "steep_new_subject" => self.subject.clone(),
            "page_fit" => {
                let memory = request.user_prompt.split("## Memory").nth(1);
                let stray = memory.is_none_or(|memory| memory.contains(self.stray));
                crate::page_fit::answer(&request.user_prompt, !stray)
            }
            _ => self.bodies[written.min(self.bodies.len() - 1)].clone(),
        })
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
        !self.only_new_pages
    }
}

const BREAD_1: &str = "The sourdough starter peaks four to six hours after feeding.";
const BREAD_2: &str = "Below 22 degrees the bulk ferment needs about eight hours.";
const BODY: &str = "The sourdough starter peaks four to six hours after feeding [1]. \
                    Below 22 degrees the bulk ferment needs about eight hours [2].";

async fn row(db: &MemoryDB, id: &str, content: &str, agent: &str, at: i64) {
    let conn = db.test_primary_session().await;
    conn.execute(
        "INSERT INTO memories (id, source_id, title, content, chunk_index, chunk_type, memory_type, space, source_agent, created_at, last_modified, confirmed, stability, source) \
         VALUES (?1, ?1, ?1, ?2, 0, 'text', 'fact', 'test', ?3, ?4, ?4, 1, 'confirmed', 'memory')",
        libsql::params![id, content, agent, at],
    )
    .await
    .unwrap();
}

async fn question_row(db: &MemoryDB, id: &str, content: &str, at: i64) {
    let conn = db.test_primary_session().await;
    conn.execute(
        "INSERT INTO memories (id, source_id, title, content, chunk_index, chunk_type, memory_type, space, source_agent, created_at, last_modified, confirmed, stability, source, is_open_question) \
         VALUES (?1, ?1, ?1, ?2, 0, 'text', 'fact', 'test', 'claude-code', ?3, ?3, 1, 'confirmed', 'memory', 1)",
        libsql::params![id, content, at],
    )
    .await
    .unwrap();
}

/// The one page of a library, last changed at `at`.
async fn page_changed_at(db: &MemoryDB, at: i64) {
    let when = chrono::DateTime::from_timestamp(at, 0)
        .unwrap()
        .to_rfc3339();
    let conn = db.test_primary_session().await;
    conn.execute(
        "INSERT OR REPLACE INTO pages (id, title, content, source_memory_ids, version, status, created_at, last_compiled, last_modified) \
         VALUES ('page_stall', 'Tea', 'Tea.', '[]', 1, 'active', ?1, ?1, ?1)",
        libsql::params![when],
    )
    .await
    .unwrap();
}

async fn page_count(db: &MemoryDB) -> i64 {
    let conn = db.test_primary_session().await;
    conn.query("SELECT COUNT(*) FROM pages", ())
        .await
        .unwrap()
        .next()
        .await
        .unwrap()
        .unwrap()
        .get(0)
        .unwrap()
}

async fn waiting(db: &MemoryDB, prefix: &str) -> Vec<String> {
    crate::steep_new::new_material(db, &ReadScope::Global)
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.item.item_id)
        .filter(|id| id.starts_with(prefix))
        .collect()
}

async fn turn(db: &MemoryDB, model: &Arc<Scripted>) -> Option<super::NewPageTurn> {
    let llm: Arc<dyn LlmProvider> = model.clone();
    write_one_new_page(db, &llm, &PromptRegistry::default(), None)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_folder_import_becomes_a_cited_note_in_one_turn_of_three_calls() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    // Folder documents only: the clustering seed floor never lets these seed
    // a page; the new-page claim takes them.
    row(&db, "fa_1", BREAD_1, "folder", now).await;
    row(&db, "fa_2", BREAD_2, "folder", now).await;
    row(
        &db,
        "fa_other",
        "A note about bicycles.",
        "folder",
        now - 60,
    )
    .await;
    let model = Scripted::new("TOPIC: Sourdough timing\nITEMS: fa_1, fa_2", BODY);

    let done = turn(&db, &model).await.expect("material waits");
    let NewPageOutcome::Written { page_id } = done.outcome else {
        panic!("expected a written note: {done:?}");
    };
    assert!(done.more, "the bicycle note still waits");
    assert_eq!(model.calls(), 3, "group, settle the subject, write");
    let page = db.get_page(&page_id).await.unwrap().unwrap();
    assert_eq!(page.title, "Sourdough timing");
    assert_eq!(page.citations.len(), 2);
    assert_eq!(waiting(&db, "fa_").await, vec!["fa_other".to_string()]);
}

#[tokio::test]
async fn two_open_questions_do_not_call_the_model_or_create_pages() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    question_row(&db, "oq_1", "What makes a sourdough starter rise?", now).await;
    question_row(&db, "oq_2", "How long should dough ferment?", now - 60).await;
    let model = Scripted::new("TOPIC: Sourdough\nITEMS: oq_1, oq_2", BODY);

    assert!(turn(&db, &model).await.is_none());
    assert_eq!(model.calls(), 0);
    assert_eq!(page_count(&db).await, 0);
}

#[tokio::test]
async fn a_short_fact_and_open_questions_are_not_enough_to_write_a_page() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "sq_fact", "A short fact.", "claude-code", now).await;
    question_row(&db, "sq_q1", "Why does this happen?", now - 60).await;
    question_row(&db, "sq_q2", "When does it happen?", now - 120).await;
    let model = Scripted::new(
        "TOPIC: A short fact\nITEMS: sq_fact, sq_q1, sq_q2",
        "A short fact is true [1].",
    );

    assert!(turn(&db, &model).await.is_some());
    assert_eq!(model.calls(), 1, "the short fact is grouped, not written");
    assert_eq!(page_count(&db).await, 0);
}

#[tokio::test]
async fn questions_are_not_cited_when_a_long_fact_can_write_a_page() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    let fact = "A sourdough starter peaks four to six hours after feeding, when its yeast and bacteria have produced enough gas to expand the mixture. ".repeat(8);
    row(&db, "lq_fact", &fact, "claude-code", now).await;
    question_row(&db, "lq_q1", "Why does the starter peak?", now - 60).await;
    question_row(
        &db,
        "lq_q2",
        "Does room temperature change the timing?",
        now - 120,
    )
    .await;
    let model = Scripted::new(
        "TOPIC: Starter timing\nITEMS: lq_fact",
        "A sourdough starter peaks four to six hours after feeding [1].",
    );

    let done = turn(&db, &model).await.expect("fact is eligible");
    let NewPageOutcome::Written { page_id } = done.outcome else {
        panic!("expected a written note: {done:?}");
    };
    let page = db.get_page(&page_id).await.unwrap().unwrap();
    assert_eq!(page.citations.len(), 1);
    assert_eq!(page.source_memory_ids, vec!["lq_fact"]);
}

#[tokio::test]
async fn a_refused_note_is_set_aside_and_the_next_turn_moves_on() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "rf_1", BREAD_1, "claude-code", now).await;
    row(&db, "rf_2", BREAD_2, "claude-code", now).await;
    // No citation the check can verify: the commit is refused.
    let model = Scripted::new(
        "TOPIC: Sourdough\nITEMS: rf_1, rf_2",
        "Bread is a food people like.",
    );

    let done = turn(&db, &model).await.expect("material waits");
    assert_eq!(done.outcome, NewPageOutcome::Failed);
    assert_eq!(model.calls(), 4, "group, subject, write, one more try");
    // The items are given back (not held) but not tried again as they are.
    let listed = crate::steep_new::new_material(&db, &ReadScope::Global)
        .await
        .unwrap();
    assert!(listed
        .iter()
        .filter(|m| m.item.item_id.starts_with("rf_"))
        .all(|m| !m.item.held));
    assert!(turn(&db, &model).await.is_none());
    assert_eq!(model.calls(), 4, "a set-aside group costs no further call");
}

#[tokio::test]
async fn a_reply_naming_no_group_sets_the_newest_short_item_aside() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "ng_new", "A short line.", "claude-code", now).await;
    row(
        &db,
        "ng_old",
        "Another short line.",
        "claude-code",
        now - 60,
    )
    .await;
    let model = Scripted::new("I am not sure.", BODY);

    let done = turn(&db, &model).await.expect("material waits");
    assert_eq!(done.outcome, NewPageOutcome::Failed);
    assert!(done.more);
    assert_eq!(model.calls(), 1, "nothing to write, so no writing call");
    // The next turn offers only the other item.
    let again = turn(&db, &model).await.expect("one item still waits");
    assert_eq!(again.outcome, NewPageOutcome::Failed);
    assert!(!again.more);
    assert!(turn(&db, &model).await.is_none());
}

fn item_ids(group: &wenlan_types::SteepSetAsideGroup) -> Vec<&str> {
    group.items.iter().map(|i| i.item_id.as_str()).collect()
}

#[tokio::test]
async fn a_refused_note_is_listed_by_its_topic_and_a_release_lets_automatic_try_again() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "sa_1", BREAD_1, "claude-code", now).await;
    row(&db, "sa_2", BREAD_2, "claude-code", now).await;
    let model = Scripted::new(
        "TOPIC: Sourdough\nITEMS: sa_1, sa_2",
        "Bread is a food people like.",
    );
    assert_eq!(
        turn(&db, &model).await.unwrap().outcome,
        NewPageOutcome::Failed
    );

    let groups = set_aside_groups(&db, &ReadScope::Global).await.unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].name, "Sourdough");
    assert_eq!(groups[0].reason, SteepSetAsideReason::SourcesDidNotMatch);
    assert_eq!(item_ids(&groups[0]), vec!["sa_1", "sa_2"]);
    assert_eq!(groups[0].items[0].title, "sa_1");
    assert!(groups[0].set_aside_at > 0);
    // The rows live in Space "test": another Space sees no group and cannot
    // give it back.
    let other = ReadScope::Space("elsewhere".into());
    assert!(set_aside_groups(&db, &other).await.unwrap().is_empty());
    let ids = vec!["sa_1".to_string(), "sa_2".to_string()];
    assert_eq!(release_set_aside(&db, &other, &ids).await.unwrap(), 0);
    assert!(turn(&db, &model).await.is_none(), "still set aside");

    let test_space = ReadScope::Space("test".into());
    assert_eq!(set_aside_groups(&db, &test_space).await.unwrap().len(), 1);
    assert_eq!(release_set_aside(&db, &test_space, &ids).await.unwrap(), 2);
    assert!(set_aside_groups(&db, &ReadScope::Global)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(release_set_aside(&db, &test_space, &ids).await.unwrap(), 0);
    // Given back, Automatic tries the group again (and sets it aside again).
    let again = turn(&db, &model).await.expect("the group waits again");
    assert_eq!(again.outcome, NewPageOutcome::Failed);
    assert_eq!(model.calls(), 8);
    assert_eq!(
        set_aside_groups(&db, &ReadScope::Global)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn short_items_are_listed_as_too_short_under_the_item_title_or_the_named_topic() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "ts_new", "A short line.", "claude-code", now).await;
    row(
        &db,
        "ts_old",
        "Another short line.",
        "claude-code",
        now - 60,
    )
    .await;
    // No usable group: the newest short item goes alone, under its title.
    let unsure = Scripted::new("I am not sure.", BODY);
    turn(&db, &unsure).await.expect("material waits");
    // A named one-item group under the floor: the claim refuses it.
    let named = Scripted::new("TOPIC: Lines\nITEMS: ts_old", BODY);
    turn(&db, &named).await.expect("one item waits");
    assert_eq!(named.calls(), 1, "a refused claim costs no writing call");

    let groups = set_aside_groups(&db, &ReadScope::Global).await.unwrap();
    let names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names.len(), 2);
    assert!(names.contains(&"ts_new") && names.contains(&"Lines"));
    assert!(groups
        .iter()
        .all(|g| g.reason == SteepSetAsideReason::TooShort));
}

#[tokio::test]
async fn an_item_that_changes_leaves_the_set_aside_list_and_is_tried_again() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "ch_1", BREAD_1, "claude-code", now - 120).await;
    row(&db, "ch_2", BREAD_2, "claude-code", now - 120).await;
    let model = Scripted::new("TOPIC: Bread\nITEMS: ch_1, ch_2", "Bread is good.");
    turn(&db, &model).await.expect("material waits");
    assert_eq!(
        item_ids(&set_aside_groups(&db, &ReadScope::Global).await.unwrap()[0]),
        vec!["ch_1", "ch_2"]
    );
    // A second chunk of ch_1, later: the item changed.
    row(
        &db,
        "ch_1::1",
        "The crumb sets as it cools.",
        "claude-code",
        now,
    )
    .await;
    let groups = set_aside_groups(&db, &ReadScope::Global).await.unwrap();
    assert_eq!(
        item_ids(&groups[0]),
        vec!["ch_2"],
        "only the unchanged item"
    );
    let again = turn(&db, &model).await.expect("the changed item waits");
    assert_eq!(again.outcome, NewPageOutcome::Failed);
}

/// The panel subtracts held items and set-aside items from what waits, so one
/// item must not be both.
#[tokio::test]
async fn an_item_an_ai_tool_holds_is_not_listed_as_set_aside() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "hd_1", BREAD_1, "claude-code", now).await;
    row(&db, "hd_2", BREAD_2, "claude-code", now).await;
    let model = Scripted::new("TOPIC: Bread\nITEMS: hd_1, hd_2", "Bread is good.");
    turn(&db, &model).await.expect("material waits");
    assert_eq!(
        set_aside_groups(&db, &ReadScope::Global)
            .await
            .unwrap()
            .len(),
        1
    );

    let claim = crate::steep_new::claim_new(
        &db,
        &ReadScope::Global,
        &["hd_1".to_string(), "hd_2".to_string()],
        None,
    )
    .await
    .unwrap();
    assert!(set_aside_groups(&db, &ReadScope::Global)
        .await
        .unwrap()
        .is_empty());

    crate::steep_new::release_new(&claim.token).unwrap();
    assert_eq!(
        set_aside_groups(&db, &ReadScope::Global)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn the_first_set_aside_record_is_read_and_migrated_without_names() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "lg_1", BREAD_1, "claude-code", now).await;
    row(&db, "lg_2", BREAD_2, "claude-code", now).await;
    row(&db, "lg_3", "A third item.", "claude-code", now - 60).await;
    let legacy = serde_json::json!([
        format!("lg_1@{now}"),
        format!("lg_2@{now}"),
        "lg_3@not-a-time",
        "no-at-sign",
        format!("gone@{now}")
    ]);
    db.set_app_metadata(super::LEGACY_FAILED_ITEMS_KEY, &legacy.to_string())
        .await
        .unwrap();
    let groups = set_aside_groups(&db, &ReadScope::Global).await.unwrap();
    let mut names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["lg_1", "lg_2"], "named by their items");
    assert!(groups
        .iter()
        .all(|g| g.reason == SteepSetAsideReason::Other));
    assert!(
        groups.iter().all(|g| g.from_before),
        "migrated groups are from before"
    );

    // A turn skips them and takes the one item the old record did not hold.
    let model = Scripted::new("TOPIC: Third\nITEMS: lg_3", BODY);
    turn(&db, &model).await.expect("lg_3 waits");
    let groups = set_aside_groups(&db, &ReadScope::Global).await.unwrap();
    assert_eq!(groups.len(), 3, "the migrated groups are kept on write");
    assert_eq!(groups[0].name, "Third", "newest first");
    assert!(!groups[0].from_before);
    assert_eq!(groups.iter().filter(|g| g.from_before).count(), 2);
    assert!(turn(&db, &model).await.is_none());

    // An unreadable record is not fatal.
    db.set_app_metadata(super::SET_ASIDE_KEY, "{not json")
        .await
        .unwrap();
    assert!(set_aside_groups(&db, &ReadScope::Global)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_stored_record_without_the_marker_reads_unnamed_groups_as_from_before_and_names_are_plain(
) {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "fb_1", BREAD_1, "claude-code", now).await;
    row(&db, "fb_2", BREAD_2, "claude-code", now).await;
    // The shape already stored on a real library: no `from_before` key, the
    // migrated group unnamed, a named group carrying a change number.
    let stored = serde_json::json!({"groups": [
        {"name": "", "reason": "other", "set_aside_at": now,
         "items": [{"item_id": "fb_1", "last_modified": now}]},
        {"name": "Memories now renew with use: PR #798 and more", "reason": "other", "set_aside_at": now + 5,
         "items": [{"item_id": "fb_2", "last_modified": now}]},
    ]});
    db.set_app_metadata(super::SET_ASIDE_KEY, &stored.to_string())
        .await
        .unwrap();
    let groups = set_aside_groups(&db, &ReadScope::Global).await.unwrap();
    assert_eq!(groups.len(), 2);
    assert!(!groups[0].from_before);
    assert!(!groups[0].name.contains('#'), "{:?}", groups[0].name);
    assert!(groups[1].from_before);
}

#[tokio::test]
async fn an_unnamed_too_short_group_is_not_from_before() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "fb_1", BREAD_1, "claude-code", now).await;
    let stored = serde_json::json!({"groups": [
        {"name": "", "reason": "too_short", "set_aside_at": now,
         "items": [{"item_id": "fb_1", "last_modified": now}]},
    ]});
    db.set_app_metadata(super::SET_ASIDE_KEY, &stored.to_string())
        .await
        .unwrap();
    let groups = set_aside_groups(&db, &ReadScope::Global).await.unwrap();
    assert_eq!(groups.len(), 1);
    assert!(!groups[0].from_before);
}

#[test]
fn the_group_reply_is_read_by_short_or_full_id() {
    let item = |id: &str| crate::steep_new::NewMaterial {
        item: wenlan_types::SteepNewItem {
            item_id: id.to_string(),
            kind: "capture".to_string(),
            title: id.to_string(),
            snippet: String::new(),
            space: None,
            chars: 10,
            last_modified: 0,
            held: false,
        },
        source_ids: vec![id.to_string()],
    };
    let a = item("pg_a");
    let b = item("pg_b");
    let c = item("pg_c");
    let offered = vec![&a, &b, &c];
    let reply = format!(
        "**TOPIC:** \"Bread\"\nITEMS: {}, pg_c, unknown",
        wenlan_types::steep_short_id("pg_a")
    );
    let (topic, group) = super::parse_group(&reply, &offered).unwrap();
    assert_eq!(topic, "Bread");
    let ids: Vec<&str> = group.iter().map(|m| m.item.item_id.as_str()).collect();
    assert_eq!(ids, vec!["pg_a", "pg_c"]);
    assert!(super::parse_group("ITEMS: pg_a", &offered).is_none());
    assert!(super::parse_group("TOPIC: Bread\nITEMS: nothing", &offered).is_none());
}

#[tokio::test]
async fn the_paid_page_count_persists_for_the_day_and_starts_again_the_next_day() {
    use super::{note_paid_new_pages, paid_new_pages_on, PAID_NEW_PAGES_PER_DAY};
    let (db, _dir) = test_db().await;
    assert_eq!(paid_new_pages_on(&db, "2026-11-10").await.unwrap(), 0);
    assert_eq!(note_paid_new_pages(&db, "2026-11-10", 5).await.unwrap(), 5);
    // Nothing is held in memory: a restarted daemon reads the same count
    // back from the database.
    assert_eq!(note_paid_new_pages(&db, "2026-11-10", 3).await.unwrap(), 8);
    assert_eq!(
        paid_new_pages_on(&db, "2026-11-10").await.unwrap(),
        PAID_NEW_PAGES_PER_DAY
    );
    // The next local day starts from zero.
    assert_eq!(paid_new_pages_on(&db, "2026-11-11").await.unwrap(), 0);
    assert_eq!(note_paid_new_pages(&db, "2026-11-11", 1).await.unwrap(), 1);
    assert_eq!(paid_new_pages_on(&db, "2026-11-10").await.unwrap(), 0);
    assert_eq!(PAID_NEW_PAGES_PER_DAY, 8);
}

#[tokio::test]
async fn automatic_groups_only_one_space_and_leaves_other_spaces_waiting() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp() + 60;
    row(&db, "sg_a", BREAD_1, "folder", now).await;
    row(&db, "sg_b", BREAD_2, "folder", now - 1).await;
    row(&db, "sg_other", "Other space secret", "folder", now - 2).await;
    db.update_memory_space("sg_other", "other").await.unwrap();
    let model = Scripted::new("TOPIC: Sourdough timing\nITEMS: sg_a, sg_b", BODY);
    let done = turn(&db, &model).await.unwrap();
    assert!(matches!(done.outcome, NewPageOutcome::Written { .. }));
    assert!(done.more);
    assert_eq!(waiting(&db, "sg_").await, vec!["sg_other"]);
    assert!(model
        .prompts
        .lock()
        .unwrap()
        .iter()
        .all(|prompt| !prompt.contains("Other space secret")));

    let next = Scripted::new("TOPIC: Other\nITEMS: sg_other", "");
    let last = turn(&db, &next).await.expect("the other Space gets a turn");
    assert!(!last.more);
    let prompts = next.prompts.lock().unwrap();
    assert!(prompts[0].contains("Other space secret"));
    assert!(!prompts[0].contains("Sourdough timing"));
}

#[tokio::test]
async fn automatic_keeps_only_unfiled_sections_and_ignores_other_space_titles() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp() + 60;
    row(&db, "sgu_doc::1", BREAD_1, "folder", now).await;
    row(&db, "sgu_b", BREAD_2, "folder", now - 1).await;
    row(&db, "sgu_doc::0", "Foreign folded text", "folder", now - 2).await;
    db.update_memory_space("sgu_doc::0", "other").await.unwrap();
    db.update_memory_space_opt("sgu_doc::1", None)
        .await
        .unwrap();
    db.update_memory_space_opt("sgu_b", None).await.unwrap();
    db.insert_page(
        "sgu_page",
        "Sourdough timing",
        None,
        "Other page",
        None,
        Some("other"),
        &[],
        &chrono::Utc::now().to_rfc3339(),
    )
    .await
    .unwrap();
    let model = Scripted::new("TOPIC: Sourdough timing\nITEMS: sgu_doc, sgu_b", BODY);
    let done = turn(&db, &model).await.unwrap();
    assert!(
        matches!(done.outcome, NewPageOutcome::Written { .. }),
        "{done:?}"
    );
    let prompts = model.prompts.lock().unwrap();
    assert!(prompts
        .iter()
        .all(|prompt| !prompt.contains("Foreign folded text")));
    assert!(!prompts[0].contains("Sourdough timing"));
}

#[tokio::test]
async fn automatic_checks_the_source_again_before_attaching_by_title() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "moved_a", BREAD_1, "folder", now).await;
    row(&db, "moved_b", BREAD_2, "folder", now).await;
    db.insert_page(
        "moved_page",
        "Starter",
        None,
        "Original",
        None,
        Some("test"),
        &[],
        &chrono::Utc::now().to_rfc3339(),
    )
    .await
    .unwrap();
    let scope = ReadScope::Space("test".into());
    let ids = ["moved_a".into(), "moved_b".into()];
    let claim = crate::steep_new::claim_new_on(&db, &scope, &ids, None, Some("Starter"))
        .await
        .unwrap();
    assert!(claim.existing_page.is_some());
    // Move out and back so both the text and the Space still match.
    // Only the transaction's snapshot check can catch the new version.
    db.update_memory_space("moved_b", "other").await.unwrap();
    db.update_memory_space("moved_b", "test").await.unwrap();
    let result = crate::steep_new::attach_new(&db, &claim.token, "steep").await;
    assert!(
        matches!(
            result,
            Err(crate::steep::SteepError::Db(crate::WenlanError::Conflict(
                _
            )))
        ),
        "{result:?}"
    );
    assert!(db.get_page_evidence("moved_page").await.unwrap().is_empty());
}

/// Two notes grouped under an existing page's name: which are on the page
/// after one turn, and how it ended.
async fn put_on_a_page_by_name(tag: &str, texts: [&str; 2]) -> (Vec<String>, NewPageOutcome) {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    let now = chrono::Utc::now().timestamp();
    let ids = [1, 2].map(|n| format!("{tag}_{n}"));
    for (id, text) in ids.iter().zip(texts) {
        row(&db, id, text, "claude-code", now).await;
    }
    let page = format!("{tag}_page");
    db.insert_page(
        &page,
        "Starter",
        None,
        "The starter is fed at eight.",
        None,
        Some("test"),
        &[],
        &chrono::Utc::now().to_rfc3339(),
    )
    .await
    .unwrap();
    let group = format!("TOPIC: Starter\nITEMS: {}", ids.join(", "));
    let done = turn(&db, &Scripted::new(&group, BODY)).await.unwrap();
    let edges = db.get_page_evidence(&page).await.unwrap();
    let on_page = edges.into_iter().filter_map(|edge| edge.locator).collect();
    (on_page, done.outcome)
}

#[tokio::test]
async fn ux_hand_12_only_what_belongs_on_a_page_of_that_name_is_put_on_it() {
    let news = "The Starter newsletter goes out on Mondays.";
    let (on_page, done) = put_on_a_page_by_name("fits_one", [BREAD_1, news]).await;
    assert_eq!(on_page, ["fits_one_1"]);
    assert!(matches!(done, NewPageOutcome::Attached { .. }), "{done:?}");
    let old = "The Starter newsletter had two readers.";
    let (on_page, done) = put_on_a_page_by_name("fits_none", [old, news]).await;
    assert!(on_page.is_empty(), "{on_page:?}");
    assert!(matches!(done, NewPageOutcome::Failed), "{done:?}");
}

/// What a model that may not change pages finds a page for is left to an AI
/// tool. That is no fault of the writer, and no second page is written.
#[tokio::test]
async fn ux_hand_12_a_model_that_may_not_judge_a_page_puts_nothing_on_it() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "op_1", BREAD_1, "claude-code", now).await;
    row(&db, "op_2", BREAD_2, "claude-code", now).await;
    let at = chrono::Utc::now().to_rfc3339();
    db.insert_page(
        "op_page",
        "Sourdough timing",
        None,
        "Original",
        None,
        Some("test"),
        &[],
        &at,
    )
    .await
    .unwrap();
    let model = Scripted::new("TOPIC: Sourdough timing\nITEMS: op_1, op_2", BODY);
    let model = Arc::new(Scripted {
        only_new_pages: true,
        ..Arc::into_inner(model).unwrap()
    });

    let done = turn(&db, &model).await.expect("material waits");
    assert_eq!(done.outcome, NewPageOutcome::Failed);
    let page = db.get_page("op_page").await.unwrap().unwrap();
    assert_eq!(page.content, "Original");
    assert!(page.source_memory_ids.is_empty());
    assert_eq!(page.stale_reason, None);
    assert_eq!(page_count(&db).await, 1);
    let groups = set_aside_groups(&db, &ReadScope::Global).await.unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].reason, SteepSetAsideReason::PageExists);
    // An AI tool is still offered them.
    assert_eq!(waiting(&db, "op_").await.len(), 2);

    // The same when only the commit finds the page.
    let scope = ReadScope::Space("test".into());
    let ids = ["op_1".into(), "op_2".into()];
    let claim = crate::steep_new::claim_new_on(&db, &scope, &ids, None, None)
        .await
        .unwrap();
    super::only_a_new_page(&claim.token);
    let result =
        super::commit_new(&db, &claim.token, "Sourdough timing", BODY, "steep", None).await;
    assert!(
        matches!(result, Err(crate::steep::SteepError::PageExists(_))),
        "{result:?}"
    );
    let page = db.get_page("op_page").await.unwrap().unwrap();
    assert!(page.source_memory_ids.is_empty());
    let _ = super::release_new(&claim.token);

    // A model that may add to pages, set up later, takes them.
    let able = Scripted::new("TOPIC: Sourdough timing\nITEMS: op_1, op_2", BODY);
    let done = turn(&db, &able).await.expect("they are offered again");
    assert!(
        matches!(done.outcome, NewPageOutcome::Attached { .. }),
        "{done:?}"
    );
}

/// While only decisions are added to a page that exists, plain facts about one
/// are asked about once, not on every turn (UX-ASK-10).
#[tokio::test]
async fn ux_hand_15_facts_a_page_may_not_take_are_asked_about_once() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "st_1", BREAD_1, "claude-code", now).await;
    row(&db, "st_2", BREAD_2, "claude-code", now).await;
    let at = chrono::Utc::now().to_rfc3339();
    let (title, space) = ("Sourdough timing", Some("test"));
    db.insert_page("st_page", title, None, "Original", None, space, &[], &at)
        .await
        .unwrap();
    let model = Scripted::new("TOPIC: Sourdough timing\nITEMS: st_1, st_2", BODY);
    let done = turn(&db, &model).await.expect("material waits");
    assert_eq!(done.outcome, NewPageOutcome::Failed);
    assert!(turn(&db, &model).await.is_none(), "not asked again");
    let page = db.get_page("st_page").await.unwrap().unwrap();
    assert!(page.source_memory_ids.is_empty());
    assert_eq!(page.stale_reason, None);
    assert_eq!(waiting(&db, "st_").await.len(), 2, "an AI tool sees them");
    crate::page_waits::open_all(&db).await;
    let done = turn(&db, &model).await.expect("offered again");
    assert!(matches!(done.outcome, NewPageOutcome::Attached { .. }));
}

#[tokio::test]
async fn an_item_about_something_else_is_left_out_and_keeps_waiting() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "mx_1", BREAD_1, "claude-code", now).await;
    row(&db, "mx_2", BREAD_2, "claude-code", now).await;
    row(
        &db,
        "mx_3",
        "The bicycle has a flat tyre.",
        "claude-code",
        now,
    )
    .await;
    let model = Scripted::with_subject(
        "TOPIC: Sourdough timing\nITEMS: mx_1, mx_2, mx_3",
        "", // set below, once the claim's numbering is known
        &[BODY],
    );
    // Numbers follow the order the items are offered, so name them by text.
    let model = Arc::new(Scripted {
        subject: {
            let listed = waiting(&db, "mx_").await;
            let numbers: Vec<String> = listed
                .iter()
                .enumerate()
                .filter(|(_, id)| *id != "mx_3")
                .map(|(at, _)| (at + 1).to_string())
                .collect();
            format!("SOURCES: {}", numbers.join(", "))
        },
        ..Arc::into_inner(model).unwrap()
    });

    let done = turn(&db, &model).await.expect("material waits");
    let NewPageOutcome::Written { page_id } = done.outcome else {
        panic!("expected a written note: {done:?}");
    };
    assert!(done.more, "the bicycle still waits");
    let page = db.get_page(&page_id).await.unwrap().unwrap();
    assert_eq!(page.title, "Sourdough timing");
    assert_eq!(page.source_memory_ids.len(), 2);
    assert_eq!(waiting(&db, "mx_").await, vec!["mx_3".to_string()]);
}

#[tokio::test]
async fn ux_mem_13_a_padded_text_is_sent_back_once_and_the_fixed_one_is_saved() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "pd_1", BREAD_1, "claude-code", now).await;
    row(&db, "pd_2", BREAD_2, "claude-code", now).await;
    let padded = format!("{BODY} Good timing brings lasting confidence. ").repeat(10);
    let group = "TOPIC: Sourdough timing\nITEMS: pd_1, pd_2";
    let model = Scripted::with_subject(group, "", &[&padded, BODY]);

    let done = turn(&db, &model).await.expect("material waits");
    assert!(
        matches!(done.outcome, NewPageOutcome::Written { .. }),
        "{done:?}"
    );
    assert_eq!(model.calls(), 4);
    let prompts = model.prompts.lock().unwrap();
    assert!(prompts[3].contains("much longer than its sources"));
    assert!(
        !prompts[3].contains("lasting confidence"),
        "a model copies it"
    );
}

#[tokio::test]
async fn two_copies_of_one_line_wait_instead_of_becoming_a_page() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "cp_1", BREAD_1, "claude-code", now).await;
    row(&db, "cp_2", BREAD_1, "codex", now).await;
    let model = Scripted::new("TOPIC: Sourdough timing\nITEMS: cp_1, cp_2", BODY);

    let done = turn(&db, &model).await.expect("material waits");
    assert_eq!(done.outcome, NewPageOutcome::Failed);
    assert_eq!(model.calls(), 1, "nothing is written");
    assert_eq!(page_count(&db).await, 0);
    let groups = set_aside_groups(&db, &ReadScope::Global).await.unwrap();
    assert_eq!(groups[0].reason, SteepSetAsideReason::TooShort);
}

#[tokio::test]
async fn a_group_with_nothing_on_its_title_is_set_aside_unwritten() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "no_1", BREAD_1, "claude-code", now).await;
    row(&db, "no_2", BREAD_2, "claude-code", now).await;
    let model = Scripted::with_subject(
        "TOPIC: Choosing a database\nITEMS: no_1, no_2",
        "SOURCES: none",
        &[BODY],
    );
    let done = turn(&db, &model).await.expect("material waits");
    assert_eq!(done.outcome, NewPageOutcome::Failed);
    assert_eq!(model.calls(), 2, "nothing is written");
    assert!(turn(&db, &model).await.is_none(), "it does not start over");
}

#[tokio::test]
async fn a_short_item_set_aside_is_written_with_the_one_that_arrives_later() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "lt_1", BREAD_1, "claude-code", now).await;
    let alone = Scripted::new("TOPIC: Sourdough timing\nITEMS: lt_1", BODY);
    let done = turn(&db, &alone).await.expect("material waits");
    assert_eq!(done.outcome, NewPageOutcome::Failed);
    assert!(turn(&db, &alone).await.is_none(), "alone it stays aside");

    row(&db, "lt_2", BREAD_2, "claude-code", now + 1).await;
    let both = Scripted::new("TOPIC: Sourdough timing\nITEMS: lt_1, lt_2", BODY);
    let done = turn(&db, &both).await.expect("material waits");
    let NewPageOutcome::Written { page_id } = done.outcome else {
        panic!("expected a written note: {done:?}");
    };
    let page = db.get_page(&page_id).await.unwrap().unwrap();
    assert_eq!(page.source_memory_ids.len(), 2);
    assert!(set_aside_groups(&db, &ReadScope::Global)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_failed_text_about_older_items_only_still_moves_the_new_one_on() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    for (id, text) in [("lp_1", BREAD_1), ("lp_2", BREAD_2)] {
        row(&db, id, text, "claude-code", now).await;
        let alone = Scripted::new(&format!("TOPIC: Sourdough timing\nITEMS: {id}"), BODY);
        let done = turn(&db, &alone).await.expect("material waits");
        assert_eq!(done.outcome, NewPageOutcome::Failed);
    }
    row(
        &db,
        "lp_3",
        "The bicycle has a flat tyre.",
        "codex",
        now + 1,
    )
    .await;
    // The new item is offered first, so the older two are not source 1.
    let model = Scripted::with_subject(
        "TOPIC: Sourdough timing\nITEMS: lp_1, lp_2, lp_3",
        "SOURCES: 2, 3",
        &["Bakers value consistency. It supports planning in many ways."],
    );
    let done = turn(&db, &model).await.expect("material waits");
    assert_eq!(done.outcome, NewPageOutcome::Failed);
    assert!(!done.more);
    assert!(turn(&db, &model).await.is_none(), "it does not start over");
}

#[test]
fn a_subject_reply_may_name_ranges_or_none_and_nothing_loose() {
    let parse = |reply: &str| super::parse_sources(reply, 5);
    assert_eq!(parse("SOURCES: 1-3, 5"), Some(vec![1, 2, 3, 5]));
    assert_eq!(parse("**SOURCES:** [2], [4]"), Some(vec![2, 4]));
    assert_eq!(parse("SOURCES: none"), Some(vec![]));
    assert_eq!(parse("SOURCES: 1, 2 (3 is unrelated)"), Some(vec![1, 2]));
    assert_eq!(parse("1, 2, 4"), Some(vec![1, 2, 4]));
    assert_eq!(parse("SOURCES: 9"), None);
    assert_eq!(parse("I would keep them all."), None);
}

/// The scheduler's looks from `from`, for `hours` with the computer awake.
async fn look_through(db: &MemoryDB, from: i64, hours: i64) -> i64 {
    let looks = hours * 3600 / STALL_LOOK_SECS;
    for look in 0..=looks {
        look_for_stall(db, true, from + look * STALL_LOOK_SECS)
            .await
            .unwrap();
    }
    from + looks * STALL_LOOK_SECS
}

/// The panel says pages stand still only after a day with none changed, eight
/// hours of it with Automatic running and material waiting.
#[tokio::test]
async fn pages_are_stalled_only_after_a_day_with_material_waiting() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    row(&db, "st_1", BREAD_1, "claude-code", now).await;
    look_through(&db, now, 25).await;
    let later = now + 25 * 3600;
    // A new library has no page yet.
    assert_eq!(pages_stalled(&db, later).await.unwrap(), None);

    page_changed_at(&db, now).await;
    // A busy day: nothing written yet, but not for a day.
    let busy = look_through(&db, now, 23).await;
    assert_eq!(pages_stalled(&db, busy).await.unwrap(), None);
    let late = look_through(&db, busy, 2).await;
    let stalled = pages_stalled(&db, late).await.unwrap().unwrap();
    assert_eq!((stalled.since, stalled.waiting), (now, 1));
    // A page changed since the last look: no longer stalled.
    page_changed_at(&db, late).await;
    assert_eq!(pages_stalled(&db, late + 60).await.unwrap(), None);
}

/// Monday morning, a fresh import of old memories, or Automatic just turned
/// on: Wenlan has not had its chance yet.
#[tokio::test]
async fn time_automatic_could_not_run_is_not_a_stall() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    let day = 24 * 60 * 60;
    page_changed_at(&db, now - 3 * day).await;
    row(&db, "ti_1", BREAD_1, "claude-code", now - 400 * day).await;
    look_for_stall(&db, true, now - 3 * day).await.unwrap();
    let morning = look_through(&db, now, 7).await;
    assert_eq!(pages_stalled(&db, morning).await.unwrap(), None);
    let evening = look_through(&db, morning, 1).await;
    assert!(pages_stalled(&db, evening).await.unwrap().is_some());

    look_for_stall(&db, false, evening + 60).await.unwrap();
    assert_eq!(pages_stalled(&db, evening + 60).await.unwrap(), None);
}

/// Old pages are fine when Automatic tried what waits and set it aside for what
/// it says, however often.
#[tokio::test]
async fn set_aside_material_is_not_a_stall() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    page_changed_at(&db, now - 3 * 24 * 60 * 60).await;
    for n in 0..3 {
        let (a, b) = (format!("sn_{n}_a"), format!("sn_{n}_b"));
        row(&db, &a, BREAD_1, "claude-code", now).await;
        row(&db, &b, BREAD_2, "claude-code", now).await;
        let group = format!("TOPIC: Sourdough {n}\nITEMS: {a}, {b}");
        turn(&db, &Scripted::new(&group, "Bread is food.")).await;
    }
    for n in 0..3 {
        row(&db, &format!("ts_{n}"), "A short line.", "claude-code", now).await;
        turn(&db, &Scripted::new("I am not sure.", BODY)).await;
    }
    let reasons: Vec<_> = set_aside_groups(&db, &ReadScope::Global)
        .await
        .unwrap()
        .iter()
        .map(|group| group.reason)
        .collect();
    let count = |reason| reasons.iter().filter(|r| **r == reason).count();
    assert_eq!(count(SteepSetAsideReason::SourcesDidNotMatch), 3);
    assert_eq!(count(SteepSetAsideReason::TooShort), 3);
    let late = look_through(&db, now, 10).await;
    assert_eq!(pages_stalled(&db, late).await.unwrap(), None);
}

/// A paid writer that wrote its pages for the day is waiting on purpose.
#[tokio::test]
async fn the_daily_limit_of_a_paid_writer_is_not_a_stall() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    page_changed_at(&db, now - 3 * 24 * 60 * 60).await;
    row(&db, "dl_1", BREAD_1, "claude-code", now).await;
    super::note_paid_new_pages(&db, &super::local_day(), super::PAID_NEW_PAGES_PER_DAY)
        .await
        .unwrap();
    let late = look_through(&db, now, 10).await;
    assert_eq!(pages_stalled(&db, late).await.unwrap(), None);
}

/// With every call failing, short items are not "too short": nobody read them.
#[tokio::test]
async fn a_model_that_never_answers_is_a_stall_and_its_items_come_back() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    page_changed_at(&db, now - 3 * 24 * 60 * 60).await;
    for n in 0..3 {
        // The last one is long enough to stand alone, so writing it is tried.
        let text = if n == 2 {
            BREAD_1.to_string() + &" It also slows down in a cold kitchen.".repeat(30)
        } else {
            BREAD_1.to_string()
        };
        row(&db, &format!("na_{n}"), &text, "claude-code", now + n).await;
    }
    while turn(&db, &Scripted::new("", "")).await.is_some() {}
    let late = look_through(&db, now, 9).await;
    let seen = pages_stalled(&db, late).await.unwrap().unwrap();
    assert_eq!((seen.waiting, seen.failed), (0, 3));
    // It answers again: a new item brings the others back, the long one too.
    row(&db, "na_new", BREAD_2, "claude-code", now + 9).await;
    let model = Scripted::new("TOPIC: Sourdough\nITEMS: na_2, na_new", BODY);
    let done = turn(&db, &model).await.unwrap();
    assert!(matches!(done.outcome, NewPageOutcome::Written { .. }));
}

/// A broken writer sets everything aside, so nothing is left untried. That is
/// the stall the person most needs to hear about; one failure is not.
#[tokio::test]
async fn a_writer_that_fails_every_time_is_a_stall() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    page_changed_at(&db, now - 3 * 24 * 60 * 60).await;
    let mut at = now;
    for (tries, stalled) in [(1, None), (2, Some((0, 6)))] {
        for n in 0..tries {
            let (a, b) = (format!("fw_{tries}{n}_a"), format!("fw_{tries}{n}_b"));
            row(&db, &a, BREAD_1, "claude-code", now).await;
            row(&db, &b, BREAD_2, "claude-code", now).await;
            // An empty page text is what a refused or timed out call leaves.
            let model = Scripted::new(&format!("TOPIC: Bread {n}\nITEMS: {a}, {b}"), "");
            let done = turn(&db, &model).await.unwrap();
            assert_eq!(done.outcome, NewPageOutcome::Failed);
        }
        // Too little to say in between does not show that writing works.
        row(
            &db,
            &format!("fw_s{tries}"),
            "A short line.",
            "claude-code",
            now,
        )
        .await;
        turn(&db, &Scripted::new("I am not sure.", BODY)).await;
        at = look_through(&db, at, 9).await;
        let seen = pages_stalled(&db, at).await.unwrap();
        assert_eq!(seen.map(|s| (s.waiting, s.failed)), stalled);
    }
}

/// A text refused for its sources was written, so the writer works.
#[tokio::test]
async fn a_written_text_ends_a_run_of_failures() {
    let (db, _dir) = test_db().await;
    let now = chrono::Utc::now().timestamp();
    page_changed_at(&db, now - 3 * 24 * 60 * 60).await;
    let mut at = now;
    for (n, body) in ["", "", "", "Bread is food."].into_iter().enumerate() {
        let (a, b) = (format!("wt_{n}_a"), format!("wt_{n}_b"));
        row(&db, &a, BREAD_1, "claude-code", now).await;
        row(&db, &b, BREAD_2, "claude-code", now).await;
        let group = format!("TOPIC: Bread {n}\nITEMS: {a}, {b}");
        turn(&db, &Scripted::new(&group, body)).await;
        if n >= 2 {
            at = look_through(&db, at, 9).await;
            let stalled = pages_stalled(&db, at).await.unwrap().is_some();
            assert_eq!(stalled, n == 2, "after {} turns", n + 1);
        }
    }
}

/// Any answer shows the model reads again, so what it never read no longer
/// counts: neither one failed text nor one short item is a stall.
#[tokio::test]
async fn a_model_that_answers_again_ends_the_stall() {
    for reply in ["TOPIC: Bread\nITEMS: aa_new, aa_0", "I am not sure."] {
        let (db, _dir) = test_db().await;
        let now = chrono::Utc::now().timestamp();
        page_changed_at(&db, now - 3 * 24 * 60 * 60).await;
        for n in 0..3 {
            row(&db, &format!("aa_{n}"), BREAD_1, "claude-code", now + n).await;
        }
        while turn(&db, &Scripted::new("", "")).await.is_some() {}
        let late = look_through(&db, now, 9).await;
        assert!(pages_stalled(&db, late).await.unwrap().is_some());
        row(&db, "aa_new", BREAD_2, "claude-code", now + 5).await;
        turn(&db, &Scripted::new(reply, "")).await;
        let later = look_through(&db, late, 9).await;
        assert_eq!(pages_stalled(&db, later).await.unwrap(), None, "{reply}");
    }
}

/// A claim now hands out a long source well past 3,000 characters, with a
/// line saying it goes on. Wenlan's own writer reads what it always read, so
/// the prompt it is given is the one it was given before, byte for byte.
#[test]
fn ux_mem_13_the_own_writers_prompt_for_a_long_source_is_as_before() {
    use super::super::NewPageClaim;
    use wenlan_types::steep::SteepSource;

    let source = |n, text: String| SteepSource {
        n,
        memory_id: format!("ux13_auto_{n}"),
        text,
    };
    let claim = NewPageClaim {
        token: "ux13".into(),
        held_until: 0,
        sources: vec![
            source(
                1,
                format!(
                    "{} [This source goes on. Read the rest with read_memory before you write.]",
                    "x".repeat(20_000)
                ),
            ),
            source(2, BREAD_2.to_string()),
        ],
        skipped: Vec::new(),
        organize: None,
        link_targets: vec!["Sourdough".into()],
        existing_page: None,
        thin_group: false,
        joins_only: false,
        page_stays: false,
    };
    assert_eq!(
        super::write_prompt(&claim, "Bread"),
        format!(
            "Topic: Bread\n\nNumbered sources (cite only these numbers):\n\
             [1] {}\n\n[2] {BREAD_2}\n\n\
             Existing pages you may link as [[Title]] where relevant:\n- Sourdough\n",
            "x".repeat(3_000)
        )
    );
    assert_eq!(
        super::sources_prompt("Planned title", &claim, "Bread"),
        format!(
            "Planned title: Bread\n\nNumbered sources (cite only these numbers):\n\
             [1] {}\n\n[2] {BREAD_2}\n\n",
            "x".repeat(3_000)
        )
    );
}
