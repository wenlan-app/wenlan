use super::*;
use std::sync::Arc;

fn order(json: serde_json::Value) -> SidebarOrder {
    serde_json::from_value(json).unwrap()
}

#[test]
fn a_renamed_or_deleted_folder_is_followed_and_its_neighbour_is_not() {
    let start = order(serde_json::json!({
        "shown": ["space:s1", "folder:Notes", "folder:Notes 2"],
        "more": ["folder:Old"],
        "inside": { "Notes": ["B", "A"], "Notes/A": ["x"], "Notes 2": ["y"] },
    }));
    let mut renamed = start.clone();
    move_folder(&mut renamed, "Notes", Some("Log"));
    assert_eq!(
        renamed,
        order(serde_json::json!({
            "shown": ["space:s1", "folder:Log", "folder:Notes 2"],
            "more": ["folder:Old"],
            "inside": { "Log": ["B", "A"], "Log/A": ["x"], "Notes 2": ["y"] },
        }))
    );
    move_folder(&mut renamed, "Log/A", Some("Log/C"));
    assert_eq!(renamed.inside["Log"], ["B", "C"]);
    assert_eq!(renamed.inside["Log/C"], ["x"]);
    move_folder(&mut renamed, "Log", None);
    assert_eq!(
        renamed,
        order(serde_json::json!({
            "shown": ["space:s1", "folder:Notes 2"],
            "more": ["folder:Old"],
            "inside": { "Notes 2": ["y"] },
        }))
    );
}

#[tokio::test]
async fn an_order_is_saved_and_an_unreadable_one_starts_over() {
    let dir = tempfile::TempDir::new().unwrap();
    let db = MemoryDB::new(
        &dir.path().join("test.db"),
        Arc::new(crate::events::NoopEmitter),
    )
    .await
    .unwrap();
    assert_eq!(load(&db).await.unwrap(), SidebarOrder::default());
    let mine = order(
        serde_json::json!({ "shown": ["folder:B", "space:s1"], "inside": { "Home": ["Z", "A"] } }),
    );
    save(&db, &mine).await.unwrap();
    assert_eq!(load(&db).await.unwrap(), mine);
    follow_folder(&db, "Home", Some("House")).await.unwrap();
    assert_eq!(load(&db).await.unwrap().inside["House"], ["Z", "A"]);
    // Only the capitals of a Space's name changed: its folder is the same.
    follow_folder(&db, "House", Some("House")).await.unwrap();
    assert_eq!(load(&db).await.unwrap().inside["House"], ["Z", "A"]);
    // "B" is gone from the disk, and another folder takes its name.
    let stale = order(serde_json::json!({ "shown": ["folder:B", "folder:A"] }));
    save(&db, &stale).await.unwrap();
    follow_folder(&db, "A", Some("B")).await.unwrap();
    assert_eq!(load(&db).await.unwrap().shown.unwrap(), ["folder:B"]);
    for bad in [
        serde_json::json!({ "shown": ["B"] }),
        serde_json::json!({ "shown": ["folder:B"], "more": ["folder:B"] }),
    ] {
        assert!(matches!(
            save(&db, &order(bad)).await,
            Err(WenlanError::Validation(_))
        ));
    }
    db.set_app_metadata(KEY, "not json").await.unwrap();
    assert_eq!(load(&db).await.unwrap(), SidebarOrder::default());
}
