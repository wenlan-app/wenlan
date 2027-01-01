mod common;

use wenlan_core::db::MemoryDB;
use wenlan_core::events::NoopEmitter;
use wenlan_core::read_scope::ReadScope;
use wenlan_server::error::ServerError;
use wenlan_server::read_scope::effective_read_scope;

async fn test_db() -> (MemoryDB, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = common::open_test_db(dir.path()).await;
    for space in ["work", "personal"] {
        db.create_space(space, None, false).await.unwrap();
    }
    (db, dir)
}

#[tokio::test]
async fn non_empty_primary_wins_over_header() {
    let (db, _dir) = test_db().await;

    assert_eq!(
        effective_read_scope(&db, Some("work"), Some("personal"))
            .await
            .unwrap(),
        ReadScope::Space("work".into())
    );
}

#[tokio::test]
async fn empty_primary_falls_back_to_header() {
    let (db, _dir) = test_db().await;

    assert_eq!(
        effective_read_scope(&db, Some("  "), Some("personal"))
            .await
            .unwrap(),
        ReadScope::Space("personal".into())
    );
}

#[tokio::test]
async fn invalid_primary_does_not_fall_back_to_valid_header() {
    let (db, _dir) = test_db().await;

    let error = effective_read_scope(&db, Some("missing"), Some("work"))
        .await
        .expect_err("invalid primary must fail closed");
    assert!(matches!(error, ServerError::ValidationError(_)));
}

#[tokio::test]
async fn unknown_header_is_validation_error() {
    let (db, _dir) = test_db().await;

    let error = effective_read_scope(&db, None, Some("missing"))
        .await
        .expect_err("unknown header must fail closed");
    assert!(matches!(error, ServerError::ValidationError(_)));
}

#[tokio::test]
async fn registered_uncategorized_collision_is_validation_error() {
    let (db, _dir) = test_db().await;
    db.create_space("uncategorized", None, false).await.unwrap();

    let error = effective_read_scope(&db, None, Some("uncategorized"))
        .await
        .expect_err("collision must fail closed");
    assert!(matches!(error, ServerError::ValidationError(_)));
}

/// Schema version, every schema object, and each table's row count.
async fn shape(dir: &std::path::Path) -> Vec<String> {
    let db = libsql::Builder::new_local(dir.join("origin_memory.db"))
        .build()
        .await
        .unwrap();
    let conn = db.connect().unwrap();
    let mut rows = conn.query("PRAGMA user_version", ()).await.unwrap();
    let version: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
    let mut shape = vec![format!("user_version {version}")];
    let mut rows = conn
        .query(
            "SELECT type, name, COALESCE(sql, '') FROM sqlite_master ORDER BY type, name",
            (),
        )
        .await
        .unwrap();
    while let Some(row) = rows.next().await.unwrap() {
        let kind: String = row.get(0).unwrap();
        let name: String = row.get(1).unwrap();
        shape.push(format!("{kind} {name} {}", row.get::<String>(2).unwrap()));
        if kind == "table" {
            let sql = format!("SELECT COUNT(*) FROM \"{name}\"");
            let mut count = conn.query(&sql, ()).await.unwrap();
            let count: i64 = count.next().await.unwrap().unwrap().get(0).unwrap();
            shape.push(format!("rows {name} {count}"));
        }
    }
    shape
}

#[tokio::test]
async fn the_copied_test_database_matches_a_new_one() {
    let new = tempfile::tempdir().unwrap();
    let copied = tempfile::tempdir().unwrap();
    drop(
        MemoryDB::new(new.path(), std::sync::Arc::new(NoopEmitter))
            .await
            .unwrap(),
    );
    drop(common::open_test_db(copied.path()).await);
    assert_eq!(shape(copied.path()).await, shape(new.path()).await);
}
