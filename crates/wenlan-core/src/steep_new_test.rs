// SPDX-License-Identifier: Apache-2.0
//! Steep's new pages: the list of uncited material, the claim, and the commit
//! that writes a note.
//!
//! Holds are process-wide, so every test uses its own source ids.

use super::*;
use crate::db::code_basis_test::test_db;

const BREAD_1: &str = "The sourdough starter peaks four to six hours after feeding.";
const BREAD_2: &str = "Below 22 degrees the bulk ferment needs about eight hours.";
const BODY: &str = "The sourdough starter peaks four to six hours after feeding [1]. \
                    Below 22 degrees the bulk ferment needs about eight hours [2].";

#[allow(clippy::too_many_arguments)]
async fn row(
    db: &MemoryDB,
    id: &str,
    source_id: &str,
    chunk: i64,
    title: &str,
    content: &str,
    agent: &str,
    space: &str,
) {
    let now = chrono::Utc::now().timestamp();
    row_at(db, id, source_id, chunk, title, content, agent, space, now).await;
}

/// [`row`], last changed at `now` (unix seconds).
#[allow(clippy::too_many_arguments)]
async fn row_at(
    db: &MemoryDB,
    id: &str,
    source_id: &str,
    chunk: i64,
    title: &str,
    content: &str,
    agent: &str,
    space: &str,
    now: i64,
) {
    let conn = db.test_primary_session().await;
    conn.execute(
        "INSERT INTO memories (id, source_id, title, content, chunk_index, chunk_type, memory_type, space, source_agent, created_at, last_modified, confirmed, stability, source) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'text', 'fact', ?6, ?7, ?8, ?8, 1, 'confirmed', 'memory')",
        libsql::params![id, source_id, title, content, chunk, space, agent, now],
    )
    .await
    .unwrap();
}

async fn capture(db: &MemoryDB, id: &str, content: &str) {
    row(db, id, id, 0, id, content, "claude-code", "test").await;
}

async fn is_decision(db: &MemoryDB, id: &str) {
    let conn = db.test_primary_session().await;
    conn.execute(
        "UPDATE memories SET memory_type = 'decision' WHERE source_id = ?1",
        [id],
    )
    .await
    .unwrap();
}

fn ids(items: &[NewMaterial]) -> Vec<&str> {
    items.iter().map(|m| m.item.item_id.as_str()).collect()
}

/// The person said "max 25", then "max 20": only the second is new material.
#[tokio::test]
async fn a_decision_another_replaced_is_no_new_material() {
    let (db, _dir) = test_db().await;
    capture(&db, "dec_old", "At most 25 people per slot.").await;
    capture(&db, "dec_new", "At most 20 people per slot.").await;
    let conn = db.test_primary_session().await;
    conn.execute(
        "UPDATE memories SET memory_type = 'decision', supersedes = 'dec_old', supersede_mode = 'archive' \
         WHERE source_id = 'dec_new'",
        (),
    )
    .await
    .unwrap();
    drop(conn);
    let found = new_material(&db, &ReadScope::Global).await.unwrap();
    assert_eq!(ids(&found), ["dec_new"]);
}

#[tokio::test]
async fn the_list_folds_notes_and_chats_and_leaves_out_cited_material() {
    let (db, _dir) = test_db().await;
    row(
        &db,
        "l1",
        "lv::bread.md::0",
        0,
        "Bread > Starter",
        BREAD_1,
        "obsidian",
        "test",
    )
    .await;
    row(
        &db,
        "l2",
        "lv::bread.md::1",
        0,
        "Bread > Proofing",
        BREAD_2,
        "obsidian",
        "test",
    )
    .await;
    row(
        &db,
        "l3",
        "import_chatgpt_lc1",
        0,
        "Kyoto",
        "Plan three days in Kyoto.",
        "",
        "test",
    )
    .await;
    row(
        &db,
        "l4",
        "import_chatgpt_lc1",
        1,
        "Kyoto",
        "Day one: Fushimi Inari.",
        "",
        "test",
    )
    .await;
    capture(&db, "l_cited", "Already in a note.").await;
    capture(&db, "l_doc", "Only the file's own source page cites this.").await;
    let now = chrono::Utc::now().to_rfc3339();
    db.insert_page(
        "l_page",
        "A note",
        None,
        "Already in a note [1].",
        None,
        None,
        &["l_cited"],
        &now,
    )
    .await
    .unwrap();
    db.insert_page_with_kind(
        "l_src",
        "A file",
        None,
        "file body",
        None,
        None,
        &["l_doc"],
        &now,
        "source",
        "confirmed",
        None,
        None,
    )
    .await
    .unwrap();

    let all = new_material(&db, &ReadScope::Global).await.unwrap();
    let mut got = ids(&all);
    got.sort();
    assert_eq!(got, vec!["import_chatgpt_lc1", "l_doc", "lv::bread.md"]);

    let bread = all
        .iter()
        .find(|m| m.item.item_id == "lv::bread.md")
        .unwrap();
    assert_eq!(bread.item.kind, STEEP_NEW_KIND_NOTE);
    assert_eq!(bread.item.title, "Bread");
    assert_eq!(bread.source_ids, vec!["lv::bread.md::0", "lv::bread.md::1"]);
    let chat = all
        .iter()
        .find(|m| m.item.item_id == "import_chatgpt_lc1")
        .unwrap();
    assert_eq!(chat.item.kind, STEEP_NEW_KIND_CHAT);
    assert_eq!(chat.source_ids, vec!["import_chatgpt_lc1"]);
    assert!(chat.item.snippet.starts_with("Plan three days"));

    let other = new_material(&db, &ReadScope::Space("elsewhere".into()))
        .await
        .unwrap();
    assert!(other.is_empty());
}

#[tokio::test]
async fn an_item_a_note_drew_on_leaves_the_list_even_with_a_chunk_uncited() {
    let (db, _dir) = test_db().await;
    row(
        &db,
        "p1",
        "pf::notes.md::0",
        0,
        "Notes",
        BREAD_1,
        "folder",
        "test",
    )
    .await;
    row(
        &db,
        "p2",
        "pf::notes.md::1",
        1,
        "Notes",
        "## Links",
        "folder",
        "test",
    )
    .await;
    row(
        &db,
        "p3",
        "pf::other.md::0",
        0,
        "Other",
        BREAD_2,
        "folder",
        "test",
    )
    .await;
    let now = chrono::Utc::now().to_rfc3339();
    db.insert_page(
        "p_page",
        "Starter",
        None,
        "The sourdough starter peaks four to six hours after feeding [1].",
        None,
        None,
        &["pf::notes.md::0"],
        &now,
    )
    .await
    .unwrap();

    let left = new_material(&db, &ReadScope::Global).await.unwrap();
    assert_eq!(ids(&left), vec!["pf::other.md"]);
}

#[tokio::test]
async fn claim_then_write_creates_a_cited_note_and_the_items_leave_the_list() {
    let (db, _dir) = test_db().await;
    capture(&db, "w_a", BREAD_1).await;
    capture(&db, "w_b", BREAD_2).await;
    let items = vec!["w_a".to_string(), "w_b".to_string()];

    let claim = claim_new(&db, &ReadScope::Global, &items, None)
        .await
        .unwrap();
    assert_eq!(claim.sources.len(), 2);
    assert_eq!(claim.sources[0].n, 1);
    assert!(claim.skipped.is_empty());

    // A second run cannot take the same items while the first holds them.
    assert!(claim_new(&db, &ReadScope::Global, &items, None)
        .await
        .is_err());
    let listed = new_material(&db, &ReadScope::Global).await.unwrap();
    assert!(listed
        .iter()
        .filter(|m| items.contains(&m.item.item_id))
        .all(|m| m.item.held));

    let done = commit_new(
        &db,
        &claim.token,
        "Sourdough timing",
        BODY,
        "claude-code",
        None,
    )
    .await
    .unwrap();
    assert_eq!(done.outcome, "created");
    assert!(done.citations.unwrap().starts_with("2 verified"));
    let page = db.get_page(&done.page_id.unwrap()).await.unwrap().unwrap();
    assert_eq!(page.title, "Sourdough timing");
    assert_eq!(page.creation_kind, "distilled");
    assert_eq!(page.citations.len(), 2);
    assert!(page
        .citations
        .iter()
        .all(|c| c.shares_words() && !c.historical));

    let after = new_material(&db, &ReadScope::Global).await.unwrap();
    assert!(after.iter().all(|m| !items.contains(&m.item.item_id)));
    assert!(matches!(
        commit_new(&db, &claim.token, "Again", BODY, "claude-code", None).await,
        Err(SteepError::TokenGone)
    ));
}

/// An AI tool that got no answer sends the same page again, sometimes while the
/// first save still runs: one page, and the first answer both times.
#[tokio::test]
async fn the_same_page_sent_again_is_saved_once() {
    let (db, _dir) = test_db().await;
    capture(&db, "w_a", BREAD_1).await;
    capture(&db, "w_b", BREAD_2).await;
    let items = ["w_a".into(), "w_b".into()];
    let claim = claim_new(&db, &ReadScope::Global, &items, None)
        .await
        .unwrap();
    let send = || commit_new(&db, &claim.token, "Bread", BODY, "claude-code", None);

    let (first, second) = tokio::join!(send(), send());
    let later = send().await.unwrap();
    let first = first.unwrap();
    assert_eq!(first.outcome, "created");
    for again in [second.unwrap(), later] {
        assert_eq!(again.outcome, "created");
        assert_eq!(again.page_id, first.page_id);
    }
    assert_eq!(db.list_pages("active", 10, 0).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_new_note_refuses_citations_that_would_be_historical_on_arrival() {
    let (db, _dir) = test_db().await;
    capture(&db, "mixed_a", BREAD_1).await;
    row(
        &db, "mixed_b", "mixed_b", 0, "Bread", BREAD_2, "folder", "other",
    )
    .await;
    let ids = ["mixed_a".into(), "mixed_b".into()];
    let held = claim_new(&db, &ReadScope::Global, &ids, None)
        .await
        .unwrap();
    let result = commit_new(&db, &held.token, "Bread", BODY, "test", None).await;
    let err = result.unwrap_err();
    assert!(err.to_string().contains("source_read_refused"), "{err:?}");
    assert!(db.list_pages("active", 10, 0).await.unwrap().is_empty());
    let again = claim_new(&db, &ReadScope::Global, &ids, None)
        .await
        .unwrap();
    release_new(&again.token).unwrap();
}

#[tokio::test]
async fn a_citation_out_of_range_is_refused_and_the_hold_kept() {
    let (db, _dir) = test_db().await;
    capture(&db, "r_a", BREAD_1).await;
    capture(&db, "r_b", BREAD_2).await;
    let claim = claim_new(&db, &ReadScope::Global, &["r_a".into(), "r_b".into()], None)
        .await
        .unwrap();
    let bad = format!("{BODY} It is also great toast [7].");
    assert!(matches!(
        commit_new(&db, &claim.token, "Bread", &bad, "claude-code", None).await,
        Err(SteepError::CitationGate(_))
    ));
    let done = commit_new(&db, &claim.token, "Bread", BODY, "claude-code", None)
        .await
        .unwrap();
    assert_eq!(done.outcome, "created");
}

#[tokio::test]
async fn a_source_edited_after_the_claim_refuses_the_commit() {
    let (db, _dir) = test_db().await;
    capture(&db, "e_a", BREAD_1).await;
    capture(&db, "e_b", BREAD_2).await;
    let claim = claim_new(&db, &ReadScope::Global, &["e_a".into(), "e_b".into()], None)
        .await
        .unwrap();
    {
        let conn = db.test_primary_session().await;
        conn.execute(
            "UPDATE memories SET content = 'The starter peaks after two hours.' WHERE id = 'e_a'",
            (),
        )
        .await
        .unwrap();
    }
    assert!(matches!(
        commit_new(&db, &claim.token, "Bread", BODY, "claude-code", None).await,
        Err(SteepError::Changed(_))
    ));
    // The refused claim let go of its items: they can be claimed again.
    assert!(
        claim_new(&db, &ReadScope::Global, &["e_a".into(), "e_b".into()], None)
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_source_marked_open_after_the_claim_refuses_the_commit() {
    let (db, _dir) = test_db().await;
    capture(&db, "open_claim_a", BREAD_1).await;
    capture(&db, "open_claim_b", BREAD_2).await;
    let claim = claim_new(
        &db,
        &ReadScope::Global,
        &["open_claim_a".into(), "open_claim_b".into()],
        None,
    )
    .await
    .unwrap();
    {
        let conn = db.test_primary_session().await;
        conn.execute(
            "UPDATE memories SET is_open_question = 1 WHERE id = 'open_claim_a'",
            (),
        )
        .await
        .unwrap();
    }
    assert!(matches!(
        commit_new(&db, &claim.token, "Bread", BODY, "claude-code", None).await,
        Err(SteepError::Changed(_))
    ));
    assert!(db.list_pages("active", 100, 0).await.unwrap().is_empty());
}

#[tokio::test]
async fn release_gives_the_items_back() {
    let (db, _dir) = test_db().await;
    capture(&db, "x_a", BREAD_1).await;
    capture(&db, "x_b", BREAD_2).await;
    let items = vec!["x_a".to_string(), "x_b".to_string()];
    let claim = claim_new(&db, &ReadScope::Global, &items, None)
        .await
        .unwrap();
    assert_eq!(release_new(&claim.token).unwrap().outcome, "released");
    assert!(claim_new(&db, &ReadScope::Global, &items, None)
        .await
        .is_ok());
}

/// A compact list names items by short id; a claim takes it, and the same
/// item named twice (short and full) is claimed once.
#[tokio::test]
async fn a_claim_takes_the_short_ids_a_compact_list_shows() {
    let (db, _dir) = test_db().await;
    capture(&db, "short_a", BREAD_1).await;
    capture(&db, "short_b", BREAD_2).await;
    let claim = claim_new(
        &db,
        &ReadScope::Global,
        &[
            wenlan_types::steep_short_id("short_a"),
            wenlan_types::steep_short_id("short_b"),
            "short_b".to_string(),
        ],
        None,
    )
    .await
    .unwrap();
    assert_eq!(claim.sources.len(), 2);
    assert!(claim.skipped.is_empty(), "{:?}", claim.skipped);
    release_new(&claim.token).unwrap();
}

#[tokio::test]
async fn one_short_item_is_too_little_for_a_note_but_one_long_one_is_enough() {
    let (db, _dir) = test_db().await;
    capture(&db, "t_short", BREAD_1).await;
    let Err(SteepError::Invalid(message)) =
        claim_new(&db, &ReadScope::Global, &["t_short".into()], None).await
    else {
        panic!("one short item must be refused as too little");
    };
    assert!(
        !message.contains("  "),
        "the refusal must read with single spaces: {message:?}"
    );
    capture(&db, "t_long", &BREAD_1.repeat(20)).await;
    assert!(claim_new(&db, &ReadScope::Global, &["t_long".into()], None)
        .await
        .is_ok());
}

async fn page(db: &MemoryDB, id: &str, title: &str) {
    let now = chrono::Utc::now().to_rfc3339();
    db.insert_page(id, title, None, "A page.", None, None, &[], &now)
        .await
        .unwrap();
}

#[tokio::test]
async fn ux_hand_15_one_short_item_joins_its_page_but_makes_none() {
    let (db, _dir) = test_db().await;
    page(&db, "p_bread", "Sourdough starter").await;
    let conn = db.test_primary_session().await;
    conn.execute("UPDATE pages SET space = 'test', workspace = 'test'", ())
        .await
        .unwrap();
    drop(conn);
    capture(&db, "j_a", BREAD_1).await;
    is_decision(&db, "j_a").await;
    let item = ["j_a".to_string()];
    let unattended = claim_unattended(&db, &ReadScope::Global, &item, Some("Sourdough starter"));
    assert!(
        unattended.await.is_err(),
        "Automatic leaves it to an AI tool"
    );
    let claim = claim_new_on(
        &db,
        &ReadScope::Global,
        &item,
        None,
        Some("Sourdough starter"),
    )
    .await
    .unwrap();
    assert!(claim.joins_only);
    let near = claim_new_on(
        &db,
        &ReadScope::Global,
        &item,
        None,
        Some("Sourdough starters and bread"),
    );
    assert!(near.await.is_err(), "only the exact title");
    let own = commit_new(&db, &claim.token, "Feeding times", BODY, "test", None).await;
    assert!(matches!(own, Err(SteepError::Invalid(_))));
    attach_new(&db, &claim.token, "test").await.unwrap();
    let saved = db.get_page("p_bread").await.unwrap().unwrap();
    assert!(saved.source_memory_ids.contains(&item[0]));
}

/// Nothing would write a plain fact in (UX-ASK-10), so adding it would only mark
/// a page that is right, and take the fact off the list.
#[tokio::test]
async fn ux_hand_15_what_no_update_would_write_in_marks_no_page() {
    let (db, _dir) = test_db().await;
    page(&db, "p_bread", "Sourdough starter").await;
    let conn = db.test_primary_session().await;
    conn.execute("UPDATE pages SET space = 'test', workspace = 'test'", ())
        .await
        .unwrap();
    drop(conn);
    let before = db.get_page("p_bread").await.unwrap().unwrap();
    let scope = ReadScope::Global;
    let title = Some("Sourdough starter");
    capture(&db, "f_a", BREAD_1).await;
    let short = claim_new_on(&db, &scope, &["f_a".into()], None, title).await;
    assert!(
        matches!(short, Err(SteepError::Invalid(why)) if why.contains("only a saved decision"))
    );
    capture(&db, "f_b", &BREAD_2.repeat(20)).await;
    let both = ["f_a".to_string(), "f_b".to_string()];
    for write in [false, true] {
        let claim = claim_new_on(&db, &scope, &both, None, title).await.unwrap();
        let done = if write {
            commit_new(&db, &claim.token, "Sourdough starter", BODY, "test", None).await
        } else {
            attach_new(&db, &claim.token, "test").await
        };
        assert!(matches!(done, Err(SteepError::Invalid(_))));
        release_new(&claim.token).unwrap();
    }
    let after = db.get_page("p_bread").await.unwrap().unwrap();
    assert_eq!(after.stale_reason, before.stale_reason);
    assert_eq!(after.source_memory_ids, before.source_memory_ids);
    assert_eq!(new_material_count(&db, &scope).await.unwrap(), 2);
    // Long enough to stand alone, and still no reason to pay for another run.
    let list = list_new(&db, &scope, 50, None).await.unwrap();
    let token = read_by_a_run(&db, &list.items).await.unwrap().unwrap();
    release_new_or_list(&db, &token).await.unwrap();
    assert_eq!(worth_a_run(&db, &scope).await.unwrap(), 0);
}

#[tokio::test]
async fn ux_hand_15_short_items_a_run_left_start_no_run_until_something_is_new() {
    let (db, _dir) = test_db().await;
    let scope = ReadScope::Global;
    let worth = || async { worth_a_run(&db, &scope).await.unwrap() };
    let run_reads_list = || async {
        let list = list_new(&db, &scope, 50, None).await.unwrap();
        assert!(list.total > 0, "asked for, the list always shows them");
        let token = read_by_a_run(&db, &list.items).await.unwrap().unwrap();
        release_new_or_list(&db, &token).await.unwrap();
    };
    capture(&db, "r_a", BREAD_1).await;
    list_new(&db, &scope, 50, None).await.unwrap();
    assert_eq!(worth().await, 1, "a person looking at the list is no run");
    run_reads_list().await;
    assert_eq!(worth().await, 0);
    assert!(list_new(&db, &scope, 1, None).await.unwrap().all_left);
    let space = ReadScope::Space("test".into());
    assert_eq!(worth_a_run(&db, &space).await.unwrap(), 0, "in every scope");
    page(&db, "p_tax", "Tax return").await;
    assert_eq!(worth().await, 1, "a new page may be where it belongs");
    run_reads_list().await;
    capture(&db, "r_b", BREAD_2).await;
    assert_eq!(worth().await, 2, "a new item may go with it");
    run_reads_list().await;
    assert_eq!(worth().await, 0);
    capture(&db, "r_long", &BREAD_1.repeat(20)).await;
    run_reads_list().await;
    assert_eq!(worth().await, 3, "a long one can stand alone");
}

/// A run that dies before it is done leaves the short facts to the next one.
#[tokio::test]
async fn ux_hand_15_only_a_run_that_finished_marks_what_it_left() {
    let (db, _dir) = test_db().await;
    let scope = ReadScope::Global;
    let worth = || async { worth_a_run(&db, &scope).await.unwrap() };
    let reads = || async {
        let list = list_new(&db, &scope, 50, None).await.unwrap();
        read_by_a_run(&db, &list.items).await.unwrap().unwrap()
    };
    capture(&db, "d_a", BREAD_1).await;
    let died = reads().await;
    assert_eq!(worth().await, 1, "it died: another may start");
    let done = reads().await;
    assert_eq!(worth().await, 1, "one right after says no more");
    // A page came since: what it left may belong there, so it looks once more.
    page(&db, "p_tax", "Tax return").await;
    let changed = release_new_or_list(&db, &done).await.unwrap();
    assert_eq!(changed.outcome, PAGES_CHANGED);
    assert_eq!(worth().await, 1);
    let done = reads().await;
    let said = release_new_or_list(&db, &done).await.unwrap();
    assert_eq!((said.outcome, worth().await), ("released", 0));
    let again = release_new_or_list(&db, &done).await;
    assert!(matches!(again, Err(SteepError::TokenGone)));

    // A tool that never says it is done: the second run that reads the same
    // counts, once the first must be over.
    capture(&db, "d_b", BREAD_2).await;
    reads().await;
    let raw = db
        .get_app_metadata(READ_BY_RUNS_KEY)
        .await
        .unwrap()
        .unwrap();
    let mut read: ReadByRuns = serde_json::from_str(&raw).unwrap();
    assert!(read.open.iter().any(|open| open.token == died));
    for open in &mut read.open {
        open.at -= RUN_OVER_SECS;
    }
    let raw = serde_json::to_string(&read).unwrap();
    db.set_app_metadata(READ_BY_RUNS_KEY, &raw).await.unwrap();
    assert_eq!(worth().await, 2);
    reads().await;
    assert_eq!(worth().await, 0);
}

#[tokio::test]
async fn a_space_locked_claim_cannot_take_material_from_another_space() {
    let (db, _dir) = test_db().await;
    capture(&db, "s_a", &BREAD_1.repeat(20)).await;
    assert!(claim_new(
        &db,
        &ReadScope::Space("other".into()),
        &["s_a".into()],
        None
    )
    .await
    .is_err());
}

#[tokio::test]
async fn a_scoped_claim_skips_a_split_source_without_losing_other_items() {
    let (db, _dir) = test_db().await;
    capture(&db, "split_id", BREAD_1).await;
    row(
        &db,
        "split_part",
        "split_id",
        1,
        "Other",
        "Other text",
        "",
        "other",
    )
    .await;
    capture(&db, "split_ok_a", BREAD_1).await;
    capture(&db, "split_ok_b", BREAD_2).await;
    let items = ["split_id".into(), "split_ok_a".into(), "split_ok_b".into()];
    let scoped = claim_new(&db, &ReadScope::Space("test".into()), &items, None)
        .await
        .unwrap();
    assert_eq!(
        scoped
            .sources
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>(),
        [BREAD_1, BREAD_2]
    );
    assert_eq!(scoped.skipped, ["split_id"]);
    release_new(&scoped.token).unwrap();

    let global = claim_new(&db, &ReadScope::Global, &items, None)
        .await
        .unwrap();
    assert_eq!(global.sources.len(), 3);
    assert_eq!(global.sources[0].text, format!("{BREAD_1}\n\nOther text"));
    release_new(&global.token).unwrap();
}

#[tokio::test]
async fn a_scoped_claim_rechecks_the_space_even_when_the_text_did_not_change() {
    let (db, _dir) = test_db().await;
    capture(&db, "scope_move_a", BREAD_1).await;
    capture(&db, "scope_move_b", BREAD_2).await;
    let claim = claim_new(
        &db,
        &ReadScope::Space("test".into()),
        &["scope_move_a".into(), "scope_move_b".into()],
        None,
    )
    .await
    .unwrap();
    db.update_memory_space("scope_move_b", "other")
        .await
        .unwrap();
    assert!(matches!(
        commit_new(&db, &claim.token, "Bread", BODY, "claude-code", None).await,
        Err(SteepError::Changed(_))
    ));
    assert!(matches!(
        release_new(&claim.token),
        Err(SteepError::TokenGone)
    ));
}

#[tokio::test]
async fn a_scoped_claim_pins_source_versions_for_the_create_transaction() {
    let (db, _dir) = test_db().await;
    capture(&db, "scope_pin_a", BREAD_1).await;
    capture(&db, "scope_pin_b", BREAD_2).await;
    let claim = claim_new(
        &db,
        &ReadScope::Space("test".into()),
        &["scope_pin_a".into(), "scope_pin_b".into()],
        None,
    )
    .await
    .unwrap();
    // The text and current Space match again, but the source version changed.
    db.update_memory_space("scope_pin_b", "other")
        .await
        .unwrap();
    db.update_memory_space("scope_pin_b", "test").await.unwrap();
    let result = commit_new(&db, &claim.token, "Bread", BODY, "claude-code", None).await;
    assert!(
        matches!(result, Err(SteepError::Db(WenlanError::Conflict(_)))),
        "{result:?}"
    );
    assert!(db.list_paged_memory_sources().await.unwrap().is_empty());
}

/// One run groups only the newest page of the list: `limit` items, newest
/// first, each with a short snippet, and `total` counts everything left for
/// the next run.
#[tokio::test]
async fn a_limited_list_is_the_newest_items_with_short_snippets() {
    let (db, _dir) = test_db().await;
    let long = "The kiln cools for eight hours before anyone opens it. ".repeat(20);
    for i in 0..5_i64 {
        let id = format!("lim_{i}");
        row_at(
            &db,
            &id,
            &id,
            0,
            &id,
            &long,
            "claude-code",
            "test",
            1_700_000_000 + i,
        )
        .await;
    }
    let list = list_new(&db, &ReadScope::Global, 2, None).await.unwrap();
    assert_eq!(list.total, 5);
    let got: Vec<&str> = list.items.iter().map(|i| i.item_id.as_str()).collect();
    assert_eq!(got, vec!["lim_4", "lim_3"], "newest first");
    assert_eq!(list.next_cursor.as_deref(), Some("2"));
    assert_eq!(SNIPPET_CHARS, 120);
    for item in &list.items {
        assert!(
            item.snippet.chars().count() <= SNIPPET_CHARS + 1,
            "{}",
            item.snippet
        );
    }
}

/// A claim finds the items a list handed out by short id without reading
/// every item again; a short id no list handed out is no such item.
#[tokio::test]
async fn a_claim_reads_only_its_listed_items() {
    let (db, _dir) = test_db().await;
    capture(&db, "only_a", BREAD_1).await;
    capture(&db, "only_b", BREAD_2).await;
    let unlisted = vec![wenlan_types::steep_short_id("only_a")];
    // Another test may have listed it already; the full id always reads.
    let full = material_of(&db, &ReadScope::Global, &["only_a".to_string()])
        .await
        .unwrap()
        .expect("a full item id is read directly");
    assert_eq!(ids(&full), vec!["only_a"]);
    new_material(&db, &ReadScope::Global).await.unwrap();
    let listed = material_of(&db, &ReadScope::Global, &unlisted)
        .await
        .unwrap()
        .expect("a listed short id is read directly");
    assert_eq!(ids(&listed), vec!["only_a"]);
    assert!(
        material_of(&db, &ReadScope::Global, &["0000000000".to_string()])
            .await
            .unwrap()
            .is_none(),
        "an id that names nothing sends the claim to the full list"
    );
}

/// Notes written from vault notes the claimed notes link to, or that link to
/// them, lead the link targets, before a note the text only names. The
/// claim's existing page is never one.
#[tokio::test]
async fn vault_links_lead_the_link_targets() {
    let (db, _dir) = test_db().await;
    let studio = "Mira fires the kiln every Sunday and keeps notes on [[Kiln|the kiln]]. \
                  Her starter recipe sits under Sourdough in the pantry book.";
    row(
        &db,
        "vl1",
        "vl::/v/Studio/Mira studio.md::0",
        0,
        "Mira studio",
        studio,
        "obsidian",
        "test",
    )
    .await;
    row(
        &db,
        "vl2",
        "vl::/v/Studio/Mira studio.md::1",
        1,
        "Mira studio",
        BREAD_1,
        "obsidian",
        "test",
    )
    .await;
    row(
        &db,
        "vl3",
        "vl::/v/Kiln.md::0",
        0,
        "Kiln",
        "Eight hours to cool.",
        "obsidian",
        "test",
    )
    .await;
    row(
        &db,
        "vl4",
        "vl::/v/Glaze.md::0",
        0,
        "Glaze",
        "Glazes for [[Studio/Mira Studio#Tiles]].",
        "obsidian",
        "test",
    )
    .await;
    row(
        &db,
        "vl5",
        "vl::/v/Bread.md::0",
        0,
        "Bread",
        BREAD_2,
        "obsidian",
        "test",
    )
    .await;
    let now = chrono::Utc::now().to_rfc3339();
    for (id, title, source) in [
        ("vl_sour", "Sourdough", "vl::/v/Bread.md::0"),
        ("vl_kiln", "Kiln care", "vl::/v/Kiln.md::0"),
        ("vl_glaze", "Glaze recipes", "vl::/v/Glaze.md::0"),
    ] {
        db.insert_page(
            id,
            title,
            None,
            "A note [1].",
            None,
            Some("test"),
            &[source],
            &now,
        )
        .await
        .unwrap();
    }
    let claim = claim_new(
        &db,
        &ReadScope::Global,
        &["vl::/v/Studio/Mira studio.md".to_string()],
        None,
    )
    .await
    .unwrap();
    assert_eq!(claim.sources.len(), 2);
    assert_eq!(claim.link_targets.len(), 3, "{:?}", claim.link_targets);
    let mut linked = claim.link_targets[..2].to_vec();
    linked.sort();
    assert_eq!(linked, vec!["Glaze recipes", "Kiln care"]);
    assert_eq!(claim.link_targets[2], "Sourdough");

    let sources: Vec<(String, String)> = claim
        .sources
        .iter()
        .map(|s| (s.memory_id.clone(), s.text.clone()))
        .collect();
    let without = link_targets(
        &crate::truth_contract::TruthGrant::Automatic,
        &db,
        &ReadScope::Global,
        None,
        &sources,
        Some("vl_kiln"),
    )
    .await;
    assert!(!without.contains(&"Kiln care".to_string()), "{without:?}");
    release_new(&claim.token).unwrap();

    // A note in a Space shared with other people is offered no title from
    // another Space; one in a Space only the person reads still is.
    let root = tempfile::tempdir().unwrap();
    crate::shared_space::join_at(
        &root.path().join("shared-spaces.json"),
        &crate::shared_space::Scope::Space("team".into()),
        &root.path().join("team"),
        "me",
    )
    .unwrap();
    temp_env::async_with_vars([("WENLAN_DATA_DIR", Some(root.path()))], async {
        for (space, offered) in [("team", 0), ("solo", 3), ("test", 3)] {
            let targets = link_targets(
                &crate::truth_contract::TruthGrant::Automatic,
                &db,
                &ReadScope::Global,
                Some(space),
                &sources,
                None,
            )
            .await;
            assert_eq!(targets.len(), offered, "{space}: {targets:?}");
        }
    })
    .await;
}

#[test]
fn vault_note_names_come_from_the_file_and_the_link() {
    assert_eq!(
        vault_note_name("vl::/v/Studio/Mira studio.md::3"),
        Some("Mira studio")
    );
    assert_eq!(vault_note_name("vl::C:\\v\\Kiln.MD::0"), Some("Kiln"));
    assert_eq!(vault_note_name("import_chatgpt_x"), None);
    assert_eq!(vault_note_name("capture_1"), None);
    assert_eq!(
        linked_note_names(
            "See [[Kiln|the kiln]], [[Studio/Mira studio#Tiles]] and [[kiln]]. ![[pic.png]]"
        ),
        vec!["Kiln".to_string(), "Mira studio".to_string()]
    );
}

#[tokio::test]
async fn getting_started_follows_a_new_library_from_adding_to_asking() {
    use wenlan_types::GettingStartedStep as Step;
    let (db, _dir) = test_db().await;
    let step = |s: &wenlan_types::GettingStarted| (s.pages, s.waiting, s.held, s.next);

    let empty = getting_started(&db, &crate::truth_contract::TruthGrant::Automatic)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(step(&empty), (0, 0, 0, Step::AddMaterial));

    capture(&db, "gs_a", BREAD_1).await;
    capture(&db, "gs_b", BREAD_2).await;
    let waiting = getting_started(&db, &crate::truth_contract::TruthGrant::Automatic)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(step(&waiting), (0, 2, 0, Step::WritePages));

    let items = vec!["gs_a".to_string(), "gs_b".to_string()];
    let claim = claim_new(&db, &ReadScope::Global, &items, None)
        .await
        .unwrap();
    let writing = getting_started(&db, &crate::truth_contract::TruthGrant::Automatic)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(step(&writing), (0, 2, 2, Step::Writing));

    commit_new(
        &db,
        &claim.token,
        "Sourdough timing",
        BODY,
        "claude-code",
        None,
    )
    .await
    .unwrap();
    let written = getting_started(&db, &crate::truth_contract::TruthGrant::Automatic)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(step(&written), (1, 0, 0, Step::Ask));

    // Asking about the pages is the last step: the next step goes away.
    db.record_milestone(crate::onboarding::MilestoneId::FirstRecall, None)
        .await
        .unwrap();
    assert!(
        getting_started(&db, &crate::truth_contract::TruthGrant::Automatic)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn tool_attach_to_stopped_page_refuses_before_writing() {
    let (db, _dir) = test_db().await;
    page(&db, "p_stop_attach", "Sourdough starter").await;
    let conn = db.test_primary_session().await;
    conn.execute("UPDATE pages SET space = 'test', workspace = 'test', content = '#not-for-ai-tools' WHERE id = 'p_stop_attach'", ()).await.unwrap();
    drop(conn);
    capture(&db, "stop_attach_source", BREAD_1).await;
    is_decision(&db, "stop_attach_source").await;
    let claim = claim_new_on(
        &db,
        &ReadScope::Global,
        &["stop_attach_source".into()],
        None,
        Some("Sourdough starter"),
    )
    .await
    .unwrap();
    let before = db.get_page("p_stop_attach").await.unwrap().unwrap();
    let result = attach_new_for(
        &crate::truth_contract::TruthGrant::Automatic.for_tool(),
        &db,
        &claim.token,
        "test",
    )
    .await;
    assert!(result.is_err());
    let after = db.get_page("p_stop_attach").await.unwrap().unwrap();
    assert_eq!(before.content, after.content);
    assert_eq!(before.version, after.version);
    assert_eq!(before.source_memory_ids, after.source_memory_ids);
    release_new(&claim.token).unwrap();
}

#[tokio::test]
async fn retried_tool_save_does_not_return_a_page_stopped_since_the_write() {
    let (db, _dir) = test_db().await;
    capture(&db, "retry_stop_a", BREAD_1).await;
    capture(&db, "retry_stop_b", BREAD_2).await;
    let claim = claim_new(
        &db,
        &ReadScope::Global,
        &["retry_stop_a".into(), "retry_stop_b".into()],
        None,
    )
    .await
    .unwrap();
    let grant = crate::truth_contract::TruthGrant::Automatic.for_tool();
    let first = commit_new_for(&grant, &db, &claim.token, "Bread", BODY, "test", None)
        .await
        .unwrap();
    let id = first.page_id.unwrap();
    page(&db, "retry_target", "Hidden target").await;
    let cached = holds().saves.get(&claim.token).unwrap().done.clone();
    cached
        .lock()
        .await
        .as_mut()
        .unwrap()
        .1
        .link_targets
        .push("Hidden target".into());
    db.update_page_content("retry_target", "#not-for-ai-tools\nprivate", &[], "person")
        .await
        .unwrap();
    assert!(
        commit_new_for(&grant, &db, &claim.token, "Bread", BODY, "test", None)
            .await
            .is_err()
    );
    cached.lock().await.as_mut().unwrap().1.link_targets.clear();
    db.update_page_content(&id, "#not-for-ai-tools\nprivate", &[], "person")
        .await
        .unwrap();
    let before = db.get_page(&id).await.unwrap().unwrap();
    assert!(
        commit_new_for(&grant, &db, &claim.token, "Bread", BODY, "test", None)
            .await
            .is_err()
    );
    let after = db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(before.version, after.version);
    assert_eq!(before.content, after.content);
}

/// The exact line a cut source is handed out with (UX-MEM-13).
const GOES_ON: &str = " [This source goes on. Read the rest with read_memory before you write.]";

#[tokio::test]
async fn ux_mem_13_a_long_source_says_it_goes_on_and_is_stored_whole() {
    let (db, _dir) = test_db().await;
    // One source, so its share is the whole claim cap, and it runs past it.
    let whole = format!("{}tail", "a".repeat(CLAIM_CHAR_CAP));
    capture(&db, "ux13_whole", &whole).await;
    let claim = claim_new(&db, &ReadScope::Global, &["ux13_whole".into()], None)
        .await
        .unwrap();
    assert_eq!(
        claim.sources[0].text,
        format!("{}{GOES_ON}", "a".repeat(CLAIM_CHAR_CAP))
    );
    let stored = holds().by_token.get(&claim.token).unwrap().sources.clone();
    assert_eq!(stored, [("ux13_whole".to_string(), whole)]);
    assert!(!stored[0].1.contains("This source goes on"));
    release_new(&claim.token).unwrap();
}

#[tokio::test]
async fn ux_mem_13_a_cut_never_splits_a_multi_byte_character() {
    let (db, _dir) = test_db().await;
    // Two sources of a 20,000-character share each, and no share left over:
    // the second is exactly its share.
    capture(&db, "ux13_cjk", &"界".repeat(25_000)).await;
    capture(&db, "ux13_cjk_beside", &"b".repeat(20_000)).await;
    let items = vec!["ux13_cjk".to_string(), "ux13_cjk_beside".to_string()];
    let claim = claim_new(&db, &ReadScope::Global, &items, None)
        .await
        .unwrap();
    let handed = &claim.sources[0].text;
    assert_eq!(handed, &format!("{}{GOES_ON}", "界".repeat(20_000)));
    // Every handed-out character is the whole three-byte character.
    assert_eq!(handed.len(), 20_000 * 3 + GOES_ON.len());
    assert_eq!(claim.sources[1].text, "b".repeat(20_000));
    release_new(&claim.token).unwrap();
}

#[tokio::test]
async fn ux_mem_13_a_long_source_takes_a_short_ones_unused_share() {
    let (db, _dir) = test_db().await;
    capture(&db, "ux13_long", &"l".repeat(50_000)).await;
    capture(&db, "ux13_short", &"s".repeat(1_000)).await;
    // The long one first: counted whole it would fill the claim by itself
    // and keep the short one out.
    let items = vec!["ux13_long".to_string(), "ux13_short".to_string()];
    let claim = claim_new(&db, &ReadScope::Global, &items, None)
        .await
        .unwrap();
    assert_eq!(claim.sources.len(), 2);
    // Shares of 20,000: the short source leaves 19,000 unused, and the long
    // one is handed out to 39,000.
    assert_eq!(
        claim.sources[0].text,
        format!("{}{GOES_ON}", "l".repeat(39_000))
    );
    assert_eq!(claim.sources[1].text, "s".repeat(1_000));
    release_new(&claim.token).unwrap();
}

#[tokio::test]
async fn ux_mem_13_several_long_sources_each_say_they_go_on() {
    let (db, _dir) = test_db().await;
    let mut items = Vec::new();
    for (id, letter) in [
        ("ux13_many_a", "a"),
        ("ux13_many_b", "b"),
        ("ux13_many_c", "c"),
    ] {
        capture(&db, id, &letter.repeat(15_000)).await;
        items.push(id.to_string());
    }
    let claim = claim_new(&db, &ReadScope::Global, &items, None)
        .await
        .unwrap();
    // 40,000 over three sources, none of them short enough to leave any.
    let share = CLAIM_CHAR_CAP / 3;
    for (source, letter) in claim.sources.iter().zip(["a", "b", "c"]) {
        assert_eq!(source.text, format!("{}{GOES_ON}", letter.repeat(share)));
    }
    release_new(&claim.token).unwrap();
}

/// With many sources every share is the floor, and the shares together pass
/// the cap: short sources then leave only the room the cap really has.
#[test]
fn ux_mem_13_many_short_sources_do_not_lift_a_claim_over_its_cap() {
    let counted = |lengths: &[usize]| -> Vec<usize> {
        let sources: Vec<(String, String)> = lengths
            .iter()
            .enumerate()
            .map(|(i, length)| (format!("s{i}"), "m".repeat(*length)))
            .collect();
        texts_handed_out(&sources)
            .iter()
            .map(|text| text.trim_end_matches(GOES_ON).chars().count())
            .collect()
    };
    // One long chat beside 23 short passages of one note.
    let mut lengths = vec![60_000];
    lengths.extend([300; 23]);
    let handed = counted(&lengths);
    assert_eq!(handed[0], CLAIM_CHAR_CAP - 23 * 300);
    assert_eq!(handed.iter().sum::<usize>(), CLAIM_CHAR_CAP);
    // The floor alone fills the cap: nothing is passed on, and every long
    // source still gets the floor.
    let mut lengths = vec![40_000; 14];
    lengths.extend([50; 10]);
    let handed = counted(&lengths);
    assert_eq!(handed[..14], [SOURCE_CHAR_CAP; 14]);
    assert_eq!(handed[14..], [50; 10]);
}

#[tokio::test]
async fn ux_mem_13_an_unchanged_long_source_is_not_refused() {
    let (db, _dir) = test_db().await;
    let whole = format!("{}tail", "u".repeat(CLAIM_CHAR_CAP));
    capture(&db, "ux13_unchanged", &whole).await;
    let claim = claim_new(&db, &ReadScope::Global, &["ux13_unchanged".into()], None)
        .await
        .unwrap();
    // It really was cut and told to read on, so the line is there to cause a
    // false refusal if it had reached the stored text.
    assert!(claim.sources[0].text.ends_with(GOES_ON));
    let held = holds().by_token.get(&claim.token).unwrap().clone();
    assert_eq!(
        sources_as_claimed(&db, &claim.token, &held).await.unwrap(),
        ["ux13_unchanged"]
    );
    release_new(&claim.token).unwrap();
}
