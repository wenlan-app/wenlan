// SPDX-License-Identifier: Apache-2.0
//! A page that takes an id an earlier page used starts with nothing of it:
//! not its versions, its sentence proposals, its versions in the reading copy,
//! nor what the notes that relied on it read.

use std::collections::HashSet;
use std::path::Path;

use wenlan_types::authorship::SentenceProposeRequest;

use crate::db::tests::test_db;
use crate::db::MemoryDB;
use crate::reading_copy::{pages_for_copy, write_reading_copy, CopyState};

/// A file page at `id` with `content` as its first version.
async fn file_page(db: &MemoryDB, id: &str, title: &str, content: &str) {
    db.insert_page_with_kind(
        id,
        title,
        None,
        content,
        None,
        None,
        &[],
        "2026-01-01T00:00:00Z",
        "source",
        "confirmed",
        None,
        None,
    )
    .await
    .unwrap();
}

/// The file changed: its next version, through the file path.
async fn file_edit(db: &MemoryDB, id: &str, title: &str, content: &str, by: &str) {
    assert!(db
        .replace_source_page(id, title, None, content, &[], by)
        .await
        .unwrap());
}

/// The file at `old` was renamed, so its page moves to `new`.
async fn rename(db: &MemoryDB, old: &str, new: &str) {
    let conn = db.conn.lock().await;
    conn.execute("BEGIN", ()).await.unwrap();
    MemoryDB::rebind_source_page_in_transaction(&conn, old, new)
        .await
        .unwrap();
    conn.execute("COMMIT", ()).await.unwrap();
}

const SHARED: &str = "Added by AI.";

/// An AI proposal on the sentence [`SHARED`] of page `id`.
async fn propose(db: &MemoryDB, id: &str) {
    let page = db.get_page(id).await.unwrap().unwrap();
    let hash = crate::authorship::sentence_units(&page.content)
        .into_iter()
        .find(|unit| unit.text.trim() == SHARED)
        .unwrap()
        .hash;
    crate::sentences::propose_sentence(
        db,
        id,
        &SentenceProposeRequest {
            sentence_hash: hash,
            text: "Earlier page's wording.".into(),
            why: None,
            reason: None,
            expected_version: None,
        },
        "claude-code",
    )
    .await
    .unwrap();
}

/// Page `id` (title `title`) reaches v3 with an AI sentence, gets a
/// sentence proposal, and page `reader` relies on it.
async fn earlier_page(db: &MemoryDB, id: &str, title: &str, reader: &str) {
    file_page(db, id, title, "Old one.").await;
    file_edit(db, id, title, "Old two.", "fs_edit").await;
    file_edit(
        db,
        id,
        title,
        &format!("Old two. {SHARED}"),
        "agent_refresh",
    )
    .await;
    propose(db, id).await;
    db.mark_page_basis(reader, id, 3, "human").await.unwrap();
}

/// Every file of a reading copy pass, joined.
async fn reading_copy_pass(db: &MemoryDB, dir: &Path, state: &mut CopyState) -> String {
    let pages = pages_for_copy(db, &HashSet::new(), state, true)
        .await
        .unwrap();
    write_reading_copy(dir, &pages, &HashSet::new(), state, "now", "Unfiled", true).unwrap();
    let mut text = String::new();
    for entry in walk(dir) {
        text.push_str(&std::fs::read_to_string(entry).unwrap_or_default());
    }
    text
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

async fn versions(db: &MemoryDB, id: &str) -> Vec<(i64, String)> {
    db.list_page_history(id, 50)
        .await
        .unwrap()
        .into_iter()
        .map(|entry| (entry.version, entry.content))
        .collect()
}

async fn proposals(db: &MemoryDB, id: &str) -> usize {
    crate::sentences::page_sentences(db, id)
        .await
        .unwrap()
        .proposals
        .len()
}

/// Source updates `basis` adds to `reader`'s history.
async fn source_updates(db: &MemoryDB, reader: &str, basis: &str) -> usize {
    let page = db.get_page(reader).await.unwrap().unwrap();
    let visible = [basis.to_string()].into();
    crate::page_history::build_page_history(db, &page, &mut Vec::new(), &visible, true, None)
        .await
        .unwrap()
        .iter()
        .filter(|item| item.kind == wenlan_types::responses::PageHistoryKind::SourceUpdate)
        .count()
}

async fn basis_ids(db: &MemoryDB, reader: &str) -> Vec<(String, Option<i64>)> {
    db.list_page_basis(reader)
        .await
        .unwrap()
        .into_iter()
        .map(|entry| (entry.basis_page_id, entry.current_version))
        .collect()
}

/// Two ids an earlier page left rows under: `moved` by a rename away on a
/// build that left its versions and proposal behind, `gone` by a delete (its proposal and the
/// note that relied on it, read as deleted, stay). Returns the reading copy text before.
async fn ids_left_by_earlier_pages(
    db: &MemoryDB,
    moved: &str,
    gone: &str,
    dir: &Path,
    state: &mut CopyState,
) -> String {
    file_page(db, "src_reader", "Reader", "Reader one.").await;
    earlier_page(db, moved, "Moved", "src_reader").await;
    earlier_page(db, gone, "Gone", "src_reader").await;
    let before = reading_copy_pass(db, dir, state).await;
    rename(db, moved, "src_moved_away").await;
    for sql in [
        "UPDATE page_history SET page_id = ?1 WHERE page_id = 'src_moved_away'",
        "UPDATE sentence_history SET target_id = ?1 WHERE target_id = 'src_moved_away'",
    ] {
        let conn = db.conn.lock().await;
        conn.execute(sql, libsql::params![moved]).await.unwrap();
    }
    db.delete_page(gone).await.unwrap();
    before
}

#[tokio::test]
async fn a_page_created_at_an_id_an_earlier_page_left_starts_with_nothing_of_it() {
    let (db, dir) = test_db().await;
    let copy = dir.path().join("copy");
    let mut state = CopyState::default();
    let before = ids_left_by_earlier_pages(&db, "src_x1", "src_x2", &copy, &mut state).await;
    assert!(
        before.contains("Old one."),
        "the copy had the earlier versions"
    );

    for id in ["src_x1", "src_x2"] {
        // A search piece of the earlier page, at the version the new page starts at.
        let chunk = format!(
            "INSERT INTO page_chunks (page_id, page_version, chunk_index, content) \
             VALUES ('{id}', 1, 0, 'Old one.')"
        );
        db.conn.lock().await.execute(&chunk, ()).await.unwrap();
        file_page(&db, id, &format!("New {id}"), &format!("New one. {SHARED}")).await;
        let chunks = format!("SELECT COUNT(*) FROM page_chunks WHERE page_id = '{id}'");
        let left = db
            .conn
            .lock()
            .await
            .query(&chunks, ())
            .await
            .unwrap()
            .next()
            .await;
        assert_eq!(left.unwrap().unwrap().get::<i64>(0).unwrap(), 0, "{id}");
        assert_eq!(
            versions(&db, id).await,
            vec![(1, format!("New one. {SHARED}"))],
            "{id}"
        );
        assert_eq!(proposals(&db, id).await, 0, "{id}");
        file_edit(&db, id, &format!("New {id}"), "New two.", "fs_edit").await;
        assert_eq!(db.get_page(id).await.unwrap().unwrap().version, 2, "{id}");
    }
    // The rename took its own note along; the deleted page's note still
    // reads as deleted and brings in nothing of the new page.
    assert_eq!(
        basis_ids(&db, "src_reader").await,
        vec![
            ("src_moved_away".to_string(), Some(3)),
            ("src_x2".to_string(), None)
        ]
    );
    assert_eq!(source_updates(&db, "src_reader", "src_x2").await, 0);
    let after = reading_copy_pass(&db, &copy, &mut state).await;
    assert!(!after.contains("Old one."), "{after}");
}

#[tokio::test]
async fn a_page_renamed_onto_an_id_an_earlier_page_left_starts_with_nothing_of_it() {
    let (db, dir) = test_db().await;
    let copy = dir.path().join("copy");
    let mut state = CopyState::default();
    let before = ids_left_by_earlier_pages(&db, "src_y1", "src_y2", &copy, &mut state).await;
    assert!(
        before.contains("Old one."),
        "the copy had the earlier versions"
    );

    for (from, to) in [("src_p1", "src_y1"), ("src_p2", "src_y2")] {
        let title = format!("Arriving {to}");
        file_page(&db, from, &title, &format!("New one. {SHARED}")).await;
        // The reader relies on the arriving page too, under its old id.
        db.mark_page_basis("src_reader", from, 1, "human")
            .await
            .unwrap();
        rename(&db, from, to).await;
        // Only the arriving page's own version, which follows it.
        let first = (1, format!("New one. {SHARED}"));
        assert_eq!(versions(&db, to).await, vec![first.clone()], "{to}");
        assert_eq!(proposals(&db, to).await, 0, "{to}");
        file_edit(&db, to, &title, "New two.", "fs_edit").await;
        assert_eq!(
            versions(&db, to).await,
            vec![(2, "New two.".to_string()), first],
            "{to}"
        );
    }
    assert_eq!(
        basis_ids(&db, "src_reader").await,
        vec![
            ("src_moved_away".to_string(), Some(3)),
            ("src_y1".to_string(), Some(2)),
            ("src_y2".to_string(), Some(2)),
        ]
    );
    let after = reading_copy_pass(&db, &copy, &mut state).await;
    assert!(!after.contains("Old one."), "{after}");
}

/// A note that relied on an earlier page, at an id a page now holds (also
/// from before this change).
#[tokio::test]
async fn an_older_note_about_an_earlier_page_shows_nothing_of_the_page_that_took_its_id() {
    let (db, _dir) = test_db().await;
    file_page(&db, "src_reader", "Reader", "Reader one.").await;
    file_page(&db, "src_taken", "Taken", "Taken one.").await;
    file_edit(&db, "src_taken", "Taken", "Taken two.", "fs_edit").await;
    db.conn
        .lock()
        .await
        .execute(
            "INSERT INTO page_basis (page_id, basis_page_id, basis_title, confirmed_version,
                 confirmed_digest, confirmed_by, confirmed_at, state, added_by, added_at,
                 basis_incarnation)
             VALUES ('src_reader', 'src_taken', 'Earlier', 1, '', 'human', 1, 'deleted',
                     'human', 1, 'earlier')",
            (),
        )
        .await
        .unwrap();

    assert_eq!(source_updates(&db, "src_reader", "src_taken").await, 0);

    rename(&db, "src_taken", "src_taken_moved").await;
    assert_eq!(
        basis_ids(&db, "src_reader").await,
        vec![("src_taken".to_string(), None)]
    );
}

#[tokio::test]
async fn a_draft_created_at_an_id_an_earlier_page_left_starts_with_nothing_of_it() {
    let (db, _dir) = test_db().await;
    let id = "page_3f2a1c4e-8b7d-4e6f-9a1b-2c3d4e5f6a7b";
    file_page(&db, "src_reader", "Reader", "Reader one.").await;
    earlier_page(&db, id, "Gone", "src_reader").await;
    db.delete_page(id).await.unwrap();
    let chunk = format!(
        "INSERT INTO page_chunks (page_id, page_version, chunk_index, content) \
         VALUES ('{id}', 1, 0, 'Old one.')"
    );
    db.conn.lock().await.execute(&chunk, ()).await.unwrap();

    db.create_page_draft_with_id(id, "Draft", &format!("Draft one. {SHARED}"), None, None)
        .await
        .unwrap();

    assert!(
        versions(&db, id)
            .await
            .iter()
            .all(|(_, text)| !text.contains("Old")),
        "{:?}",
        versions(&db, id).await
    );
    assert_eq!(proposals(&db, id).await, 0);
    let chunks = format!("SELECT COUNT(*) FROM page_chunks WHERE page_id = '{id}'");
    let left = db
        .conn
        .lock()
        .await
        .query(&chunks, ())
        .await
        .unwrap()
        .next()
        .await;
    assert_eq!(left.unwrap().unwrap().get::<i64>(0).unwrap(), 0);
}

/// A file renamed and renamed back: its page's versions, sentence decisions
/// and look follow it both ways.
#[tokio::test]
async fn a_file_page_renamed_and_renamed_back_keeps_its_own_history() {
    let (db, _dir) = test_db().await;
    file_page(&db, "src_a", "A", "Old one.").await;
    let content = format!("Old one. {SHARED}");
    file_edit(&db, "src_a", "A", &content, "agent_refresh").await;
    propose(&db, "src_a").await;
    // Its look, and one an earlier page left at the id it moves to.
    db.conn
        .lock()
        .await
        .execute(
            "INSERT INTO page_looks (page_id, html, kept_at, active)
             VALUES ('src_a', 'mine', 1, 1), ('src_b', 'earlier', 1, 1)",
            (),
        )
        .await
        .unwrap();
    // No file page to move, so nothing at the id is cleared.
    rename(&db, "src_absent", "src_b").await;
    assert!(db.get_active_page_look("src_b").await.unwrap().is_some());

    let own = versions(&db, "src_a").await;
    for (from, to) in [("src_a", "src_b"), ("src_b", "src_a")] {
        db.capture_page_export(from, &crate::read_scope::ReadScope::Global)
            .await
            .unwrap();
        rename(&db, from, to).await;
        assert_eq!(versions(&db, to).await, own, "{to}");
        assert_eq!(proposals(&db, to).await, 1, "{to}");
        let look = db.get_active_page_look(to).await.unwrap().unwrap();
        assert_eq!(look.html, "mine", "{to}");
    }

    // Deleted for good, nothing it held is left: no stored copy, no sentences.
    let audit = crate::db::PageRemovalAudit {
        agent: "person",
        title: "",
    };
    db.delete_page_recorded("src_a", Some(audit)).await.unwrap();
    let conn = db.conn.lock().await;
    let mut rows = conn
        .query(
            "SELECT (SELECT COUNT(*) FROM app_metadata \
                     WHERE key LIKE 'export_v1:%' AND value LIKE '%Old one.%'), \
                    (SELECT COUNT(*) FROM sentence_history WHERE target_type = 'page')",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 0, "stored copies left");
    assert_eq!(row.get::<i64>(1).unwrap(), 0, "sentence decisions left");
}
