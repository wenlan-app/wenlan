// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::db::tests::test_db;
use wenlan_types::{SessionRef, UpsertSessionRequest};

const ROOT: &str = "/work/acme-api";
const REMOTE: &str = "https://github.com/me/acme-api.git";

fn project() -> Project {
    Project {
        name: "acme-api".into(),
        root: ROOT.into(),
        remote: Some(REMOTE.into()),
    }
}

/// A memory in no Space, saved in a conversation that ran in `repo_root`.
async fn save(db: &MemoryDB, id: &str, repo_root: &str, remote: Option<&str>) {
    let session = format!("claude-code:{}", repo_root.replace('/', "."));
    let session = SessionRef::parse(&session).unwrap();
    db.upsert_session_metadata(&UpsertSessionRequest {
        session: session.to_string(),
        repo_root: Some(repo_root.into()),
        repo_remote: remote.map(Into::into),
        ..Default::default()
    })
    .await
    .unwrap();
    sql(
        db,
        &format!(
            "INSERT INTO memories
                (id, content, source, source_id, title, chunk_index, last_modified, chunk_type)
             VALUES ('{id}', 'content', 'memory', '{id}', 'title', 0, 1, 'text')"
        ),
    )
    .await;
    db.stamp_memory_session(id, &session, None).await.unwrap();
}

async fn sql(db: &MemoryDB, statement: &str) {
    db.conn.lock().await.execute(statement, ()).await.unwrap();
}

async fn space_of(db: &MemoryDB, id: &str) -> Option<String> {
    db.get_memory_space(id).await.unwrap()
}

#[tokio::test]
async fn ux_cli_5_the_first_save_in_your_repository_makes_its_space() {
    let (db, _temp) = test_db().await;

    let first = db.project_space(&project()).await.unwrap();
    assert!(first.made);
    assert_eq!(first.space.name, "acme-api");
    let again = db.project_space(&project()).await.unwrap();
    assert!(!again.made);
    assert_eq!(again.space.id, first.space.id);
}

#[tokio::test]
async fn ux_cli_5_a_removed_project_space_is_not_made_again() {
    let (db, _temp) = test_db().await;
    save(&db, "m1", ROOT, None).await;
    db.project_space(&project()).await.unwrap();
    db.remove_space("acme-api").await.unwrap();

    let refused = db.project_space(&project()).await.unwrap_err();
    assert!(matches!(refused, WenlanError::Conflict(_)), "{refused}");
    assert_eq!(space_of(&db, "m1").await, None, "the save stays");

    // One the person makes again is theirs to use.
    db.create_space("acme-api", None, false).await.unwrap();
    assert!(!db.project_space(&project()).await.unwrap().made);
}

#[tokio::test]
async fn ux_cli_5_a_renamed_project_space_still_takes_its_saves() {
    // Made by the first save, and made before by hand.
    for by_hand in [false, true] {
        let (db, _temp) = test_db().await;
        if by_hand {
            db.create_space("acme-api", None, false).await.unwrap();
        } else {
            db.project_space(&project()).await.unwrap();
        }
        db.update_space("acme-api", "API", None).await.unwrap();

        let found = db.project_space(&project()).await.unwrap();
        assert!(!found.made);
        assert_eq!(found.space.name, "API");
    }
}

#[tokio::test]
async fn a_renamed_project_space_does_not_take_another_repository_of_its_name() {
    let (db, _temp) = test_db().await;
    db.project_space(&project()).await.unwrap();
    db.update_space("acme-api", "Work API", None).await.unwrap();

    let mut elsewhere = project();
    elsewhere.root = "/personal/acme-api".into();
    let own = db.project_space(&elsewhere).await.unwrap();
    assert!(own.made);
    assert_eq!(own.space.name, "acme-api");
}

#[tokio::test]
async fn a_new_project_space_does_not_take_what_a_removed_one_left() {
    let (db, _temp) = test_db().await;
    save(&db, "m1", "/elsewhere/acme-api", None).await;
    db.create_space("acme-api", None, false).await.unwrap();
    sql(&db, "UPDATE memories SET space = 'acme-api'").await;
    db.remove_space("acme-api").await.unwrap();

    let refused = db.project_space(&project()).await.unwrap_err();
    assert!(matches!(refused, WenlanError::Conflict(_)), "{refused}");
}

#[tokio::test]
async fn ux_cli_5_a_default_space_you_chose_keeps_your_saves() {
    let (db, _temp) = test_db().await;
    let home = db.create_space("home", None, false).await.unwrap();
    db.set_default_space(&home.id).await.unwrap();

    let refused = db.project_space(&project()).await.unwrap_err();
    assert!(matches!(refused, WenlanError::Conflict(_)), "{refused}");
    assert!(db.get_space("acme-api").await.unwrap().is_none());
}

#[tokio::test]
async fn a_space_named_the_same_but_for_case_is_left_alone() {
    let (db, _temp) = test_db().await;
    db.create_space("Acme-API", None, false).await.unwrap();

    let refused = db.project_space(&project()).await.unwrap_err();
    assert!(matches!(refused, WenlanError::Conflict(_)), "{refused}");
}

#[tokio::test]
async fn ux_cli_5_earlier_saves_of_the_repository_come_along() {
    let (db, _temp) = test_db().await;
    for id in ["here", "old", "new", "held", "liked", "cited", "replaced"] {
        save(&db, id, ROOT, None).await;
    }
    save(&db, "worktree", "/elsewhere/fix-1", Some(REMOTE)).await;
    save(&db, "other", "/work/other", None).await;
    save(&db, "replacing", "/work/other", None).await;
    sql(
        &db,
        "UPDATE memories SET supersedes = 'old', supersede_mode = 'hide' WHERE id = 'new'",
    )
    .await;
    // Its newer text stays in no Space, so it does too: moved alone, it would
    // read as current.
    sql(&db, "UPDATE memories SET supersedes = 'replaced', supersede_mode = 'hide' WHERE id = 'replacing'").await;
    sql(
        &db,
        "UPDATE memories SET held_reason = 'conflict' WHERE id = 'held'",
    )
    .await;
    sql(
        &db,
        "UPDATE memories SET memory_type = 'preference' WHERE id = 'liked'",
    )
    .await;
    db.insert_page(
        "page_1",
        "Page",
        None,
        "body",
        None,
        None,
        &["cited"],
        "2026-12-29T00:00:00Z",
    )
    .await
    .unwrap();

    let made = db.project_space(&project()).await.unwrap();

    let mut joined = made.joined.clone();
    joined.sort();
    assert_eq!(joined, ["here", "new", "old", "worktree"]);
    assert_eq!(made.joined_visible, 3, "a replaced save is not counted");
    for id in ["here", "old", "new", "worktree"] {
        assert_eq!(space_of(&db, id).await.as_deref(), Some("acme-api"), "{id}");
    }
    for id in ["held", "liked", "cited", "replaced", "other", "replacing"] {
        assert_eq!(space_of(&db, id).await, None, "{id}");
    }
}
