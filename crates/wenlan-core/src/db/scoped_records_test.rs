use super::tests::test_db;
use super::ActivityOnly;
use crate::read_scope::ReadScope;
use crate::sources::RawDocument;

fn activity_memory(source_id: &str, space: &str) -> RawDocument {
    RawDocument {
        source: "memory".to_string(),
        source_id: source_id.to_string(),
        title: source_id.to_string(),
        content: format!("activity owner {source_id}"),
        space: Some(space.to_string()),
        memory_type: Some("fact".to_string()),
        confirmed: Some(true),
        ..Default::default()
    }
}

#[tokio::test]
async fn webpage_chunks_are_exact_kind_scoped_and_ordered() {
    let (db, _temp) = test_db().await;
    let conn = db.conn.lock().await;
    for (id, source, space, index, pending) in [
        ("memory-collision", "memory", "work", 0, 0),
        ("file-collision", "file", "work", 0, 0),
        ("web-second", "webpage", "work", 1, 0),
        ("web-first", "webpage", "work", 0, 0),
        ("web-other-space", "webpage", "personal", 0, 0),
        ("web-pending", "webpage", "work", 2, 1),
    ] {
        conn.execute(
            "INSERT INTO memories (id, content, source, source_id, title, chunk_index,
                last_modified, chunk_type, space, pending_revision)
             VALUES (?1, ?1, ?2, 'shared', 'Saved excerpt', ?3, 1, 'text', ?4, ?5)",
            libsql::params![id, source, index, space, pending],
        )
        .await
        .unwrap();
    }
    drop(conn);
    let chunks = db
        .get_webpage_chunks_scoped("shared", &ReadScope::Space("work".into()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        chunks
            .iter()
            .map(|chunk| chunk.id.as_str())
            .collect::<Vec<_>>(),
        vec!["web-first", "web-second"]
    );
    assert!(db
        .get_webpage_chunks_scoped("shared", &ReadScope::Uncategorized)
        .await
        .unwrap()
        .is_none());
    assert!(db
        .get_webpage_chunks_scoped("missing", &ReadScope::Global)
        .await
        .unwrap()
        .is_none());
    let legacy = db
        .get_chunks_scoped("shared", &ReadScope::Space("work".into()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(legacy.len(), 1);
    assert_eq!(legacy[0].id, "memory-collision");
}

#[tokio::test]
async fn folder_chunk_locator_reads_sorted_siblings_within_scope() {
    let (db, _temp) = test_db().await;
    let conn = db.conn.lock().await;
    for (id, source, source_id, index, space) in [
        ("folder-chunk-2", "memory", "folder-doc", 2, "work"),
        ("folder-chunk-0", "memory", "folder-doc", 0, "work"),
        ("folder-chunk-1", "memory", "folder-doc", 1, "work"),
        (
            "folder-chunk-personal",
            "memory",
            "folder-doc",
            3,
            "personal",
        ),
        (
            "folder-chunk-private",
            "memory",
            "same-name-doc",
            0,
            "personal",
        ),
        ("same-name-work", "memory", "same-name-doc", 0, "work"),
        ("folder-webpage", "webpage", "folder-doc", 3, "work"),
        ("folder-episode", "episode", "folder-doc", 4, "work"),
    ] {
        conn.execute(
            "INSERT INTO memories (id, content, source, source_id, title, chunk_index,
                last_modified, chunk_type, space)
             VALUES (?1, ?1, ?2, ?3, 'Folder document', ?4, 1, 'text', ?5)",
            libsql::params![id, source, source_id, index, space],
        )
        .await
        .unwrap();
    }
    drop(conn);

    let scope = ReadScope::Space("work".into());
    let chunks = db
        .get_chunks_scoped("folder-chunk-1", &scope)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        chunks
            .iter()
            .map(|chunk| chunk.id.as_str())
            .collect::<Vec<_>>(),
        vec!["folder-chunk-0", "folder-chunk-1", "folder-chunk-2"]
    );
    assert!(
        db.get_chunks_scoped("folder-chunk-private", &scope)
            .await
            .unwrap()
            .is_none(),
        "an out-of-scope chunk locator must not resolve through a same-name in-scope source"
    );
}

#[tokio::test]
async fn scoped_chunks_prefer_canonical_source_id_over_a_chunk_id_collision() {
    let (db, _temp) = test_db().await;
    let conn = db.conn.lock().await;
    for (id, source, source_id, index) in [
        ("canonical-file-0", "file", "requested", 0),
        ("requested", "memory", "other-memory", 0),
        ("canonical-file-1", "file", "requested", 1),
    ] {
        conn.execute(
            "INSERT INTO memories (id, content, source, source_id, title, chunk_index,
                last_modified, chunk_type, space)
             VALUES (?1, ?1, ?2, ?3, 'Source', ?4, 1, 'text', 'work')",
            libsql::params![id, source, source_id, index],
        )
        .await
        .unwrap();
    }
    drop(conn);

    let chunks = db
        .get_chunks_scoped("requested", &ReadScope::Space("work".into()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        chunks
            .iter()
            .map(|chunk| chunk.id.as_str())
            .collect::<Vec<_>>(),
        vec!["canonical-file-0", "canonical-file-1"],
        "an exact canonical source_id match must outrank a chunk id match"
    );
}

#[tokio::test]
async fn webpage_chunks_propagate_database_failures() {
    let (db, _temp) = test_db().await;
    db.conn
        .lock()
        .await
        .execute_batch("DROP TABLE memories;")
        .await
        .unwrap();
    assert!(db
        .get_webpage_chunks_scoped("missing", &ReadScope::Global)
        .await
        .is_err());
}

#[tokio::test]
async fn scoped_chunks_propagate_database_failures() {
    let (db, _temp) = test_db().await;
    let conn = db.conn.lock().await;
    conn.execute_batch("DROP TABLE memories;").await.unwrap();
    drop(conn);

    let result = db.get_chunks_scoped("missing", &ReadScope::Global).await;

    assert!(
        result.is_err(),
        "query failure must not become an empty success"
    );
}

#[tokio::test]
async fn scoped_briefing_stats_propagate_database_failures() {
    let (db, _temp) = test_db().await;
    let conn = db.conn.lock().await;
    conn.execute_batch("DROP TABLE memories;").await.unwrap();
    drop(conn);

    let result = db
        .get_briefing_stats_scoped(
            chrono::Utc::now().timestamp() - 3_600,
            &ReadScope::Space("work".to_string()),
        )
        .await;

    assert!(result.is_err(), "query failure must not become empty stats");
}

#[tokio::test]
async fn scoped_activity_searches_past_the_initial_candidate_window() {
    let (db, _temp) = test_db().await;
    db.upsert_documents(vec![
        activity_memory("work-owner", "work"),
        activity_memory("personal-owner", "personal"),
    ])
    .await
    .unwrap();
    let conn = db.conn.lock().await;
    conn.execute_batch(
        "WITH RECURSIVE seq(value) AS (
             SELECT 1 UNION ALL SELECT value + 1 FROM seq WHERE value < 101
         )
         INSERT INTO agent_activity
             (timestamp, agent_name, action, memory_ids, query, detail)
         SELECT 1000 + value, 'codex', 'search', 'personal-owner',
                'personal-query', 'personal-detail'
           FROM seq;
         INSERT INTO agent_activity
             (timestamp, agent_name, action, memory_ids, query, detail)
         VALUES (1, 'codex', 'search', 'work-owner', 'work-query', 'work-detail');",
    )
    .await
    .unwrap();
    drop(conn);
    let scope = ReadScope::Space("work".to_string());

    let retrievals = db.list_recent_retrievals_scoped(1, &scope).await.unwrap();
    let activities = db
        .list_agent_activity_scoped(1, None, None, &scope)
        .await
        .unwrap();

    assert_eq!(retrievals.len(), 1);
    assert_eq!(retrievals[0].query.as_deref(), Some("work-query"));
    assert_eq!(activities.len(), 1);
    assert_eq!(activities[0].query.as_deref(), Some("work-query"));
}

#[tokio::test]
async fn activity_opens_keep_page_ids_when_titles_change() {
    let (db, _temp) = test_db().await;
    let mut memory_b = activity_memory("mem-b", "work");
    memory_b.title = "Memory B".into();
    let mut memory_a = activity_memory("mem-a", "work");
    memory_a.title = "Memory A".into();
    db.upsert_documents(vec![memory_b, memory_a]).await.unwrap();
    let created = chrono::Utc::now();
    let now = created.to_rfc3339();
    for (id, title) in [
        ("created-page", "Created page"),
        ("archived-page", "Archived page"),
        ("other-page", "Other page"),
    ] {
        db.insert_page_with_kind(
            id,
            title,
            None,
            "activity opens test",
            None,
            None,
            &[],
            &now,
            "authored",
            "confirmed",
            Some("work"),
            None,
        )
        .await
        .unwrap();
    }
    let conn = db.conn.lock().await;
    for (id, source, title, space) in [
        ("file-work", "file", "File work", "work"),
        ("web-work", "webpage", "Web work", "work"),
        ("file-personal", "file", "File personal", "personal"),
        ("episode-work", "episode", "Episode work", "work"),
        ("forgotten", "memory", "Forgotten", "work"),
    ] {
        conn.execute(
            "INSERT INTO memories
                 (id, content, source, source_id, title, chunk_index, last_modified,
                  chunk_type, space, pending_revision)
             VALUES (?1, ?1, ?2, ?1, ?3, 0, 1, 'text', ?4, 0)",
            libsql::params![id, source, title, space],
        )
        .await
        .unwrap();
    }
    conn.execute(
        "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = 'forgotten'",
        (),
    )
    .await
    .unwrap();
    // A different page takes the title recorded by the earlier activity.
    conn.execute(
        "UPDATE pages SET title = 'Renamed page' WHERE id = 'created-page'",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "UPDATE pages SET title = 'Created page' WHERE id = 'other-page'",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
         VALUES (?1, 'codex', 'page_create', 'mem-a', 'earlier-page', 'title=Created page, sources=0')",
        libsql::params![created.timestamp() - 60],
    )
    .await
    .unwrap();
    // Three rules read from one page at once, and one from another.
    for page in [
        "created-page",
        "created-page",
        "created-page",
        "archived-page",
    ] {
        conn.execute(
            "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
             VALUES (12, 'codex', 'skill_read', ?1, NULL, '{}')",
            libsql::params![page],
        )
        .await
        .unwrap();
    }
    conn.execute(
        "UPDATE pages SET status = 'archived' WHERE id = 'archived-page'",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
         VALUES (?1, 'codex', 'page_create',
                 'created-page,mem-b,file-work,forgotten,missing,mem-a,web-work,file-personal,episode-work', 'global-case',
                 'title=Created page, sources=2')",
        libsql::params![created.timestamp()],
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
         VALUES (?1, 'codex', 'page_create', 'created-page,mem-b,file-work,mem-a,web-work', 'scoped-case',
                 'title=Created page, sources=2')",
        libsql::params![created.timestamp()],
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
         VALUES (9, 'codex', 'search', 'archived-page', NULL, NULL)",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
         VALUES (8, 'codex', 'search', NULL, NULL, NULL)",
        (),
    )
    .await
    .unwrap();
    drop(conn);

    let global = db.list_agent_activity(10, None, None).await.unwrap();
    let scoped = db
        .list_agent_activity_scoped(10, None, None, &ReadScope::Space("work".into()))
        .await
        .unwrap();
    let filtered = db
        .list_agent_activity_filtered_scoped(
            usize::MAX,
            None,
            None,
            &ReadScope::Space("work".into()),
            Some(&["search".to_owned()]),
            ActivityOnly::All,
        )
        .await
        .unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].action, "search");
    assert!(filtered[0].memory_titles.is_empty());
    assert!(filtered[0].opens.is_empty());
    let global_filtered = db
        .list_agent_activity_filtered_scoped(
            usize::MAX,
            None,
            None,
            &ReadScope::Global,
            Some(&["search".to_owned()]),
            ActivityOnly::All,
        )
        .await
        .unwrap();
    assert_eq!(global_filtered.len(), 2);
    assert!(global_filtered.iter().all(|row| row.opens.is_empty()));
    let expected = vec![
        wenlan_types::ActivityOpenItem {
            kind: wenlan_types::ActivityOpenKind::Page,
            id: "created-page".into(),
            title: "Renamed page".into(),
        },
        wenlan_types::ActivityOpenItem {
            kind: wenlan_types::ActivityOpenKind::Memory,
            id: "mem-b".into(),
            title: "Memory B".into(),
        },
        wenlan_types::ActivityOpenItem {
            kind: wenlan_types::ActivityOpenKind::Memory,
            id: "mem-a".into(),
            title: "Memory A".into(),
        },
    ];
    let global_missing = global
        .iter()
        .find(|row| row.query.as_deref() == Some("global-case"))
        .unwrap();
    let scoped_create = scoped
        .iter()
        .find(|row| row.query.as_deref() == Some("scoped-case"))
        .unwrap();
    let earlier = global
        .iter()
        .find(|row| row.query.as_deref() == Some("earlier-page"))
        .unwrap();
    assert!(
        earlier
            .opens
            .iter()
            .all(|item| item.kind != wenlan_types::ActivityOpenKind::Page),
        "{:?}",
        earlier.opens
    );
    let rules_read = global.iter().filter(|row| row.action == "skill_read");
    assert_eq!(rules_read.count(), 2);
    assert_eq!(global_missing.opens, expected);
    assert_eq!(scoped_create.opens, expected);
    let global_archived = global.iter().find(|row| row.action == "search").unwrap();
    assert!(global_archived.opens.is_empty());
    if let Some(scoped_archived) = scoped.iter().find(|row| row.action == "search") {
        assert!(scoped_archived.opens.is_empty());
    }
}

#[tokio::test]
async fn ux_find_9_personal_reads_only_show_without_a_space() {
    let (db, _temp) = test_db().await;
    let conn = db.conn.lock().await;
    for action in ["held_skill_read", "personal_rules_read"] {
        conn.execute(
            "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids) VALUES (1, 'codex', ?1, '')",
            libsql::params![action],
        )
        .await
        .unwrap();
    }
    drop(conn);
    let global = db.list_agent_activity(10, None, None).await.unwrap();
    let scoped = db
        .list_agent_activity_scoped(10, None, None, &ReadScope::Space("work".into()))
        .await
        .unwrap();
    assert_eq!(global.len(), 2);
    assert!(scoped.is_empty());
}

#[tokio::test]
async fn malformed_activity_owner_is_a_controlled_error() {
    let (db, _temp) = test_db().await;
    db.upsert_documents(vec![activity_memory("corrupt-owner", "work")])
        .await
        .unwrap();
    let conn = db.conn.lock().await;
    conn.execute(
        "UPDATE memories SET space = x'FF' WHERE source_id = 'corrupt-owner'",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO agent_activity
             (timestamp, agent_name, action, memory_ids, query, detail)
         VALUES (1, 'codex', 'search', 'corrupt-owner', 'corrupt-query', 'corrupt-detail')",
        (),
    )
    .await
    .unwrap();
    drop(conn);

    let result = db
        .list_agent_activity_scoped(1, None, None, &ReadScope::Space("work".to_string()))
        .await;

    assert!(result.is_err(), "malformed owner storage must fail safely");
}

#[tokio::test]
async fn malformed_page_activity_owner_fails_both_scoped_feeds_safely() {
    let (db, _temp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    db.insert_page_with_kind(
        "corrupt-page-owner",
        "Corrupt page owner",
        None,
        "page activity owner canary",
        None,
        None,
        &[],
        &now,
        "authored",
        "confirmed",
        Some("work"),
        None,
    )
    .await
    .unwrap();
    let conn = db.conn.lock().await;
    conn.execute(
        "UPDATE pages SET workspace = x'FF' WHERE id = 'corrupt-page-owner'",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO agent_activity
             (timestamp, agent_name, action, memory_ids, query, detail)
         VALUES (1, 'codex', 'search', 'corrupt-page-owner', 'corrupt-query', 'corrupt-detail')",
        (),
    )
    .await
    .unwrap();
    drop(conn);
    let scope = ReadScope::Space("work".to_string());

    let retrievals = db.list_recent_retrievals_scoped(1, &scope).await;
    let activities = db.list_agent_activity_scoped(1, None, None, &scope).await;

    assert!(retrievals.is_err(), "retrieval feed must fail safely");
    assert!(activities.is_err(), "activity feed must fail safely");
}

#[tokio::test]
async fn memory_item_readers_fold_unfiled_sentinel_to_none() {
    let (db, _temp) = test_db().await;
    let mut unfiled = activity_memory("unfiled-owner", "work");
    unfiled.source_id = "unfiled-memory".to_string();
    unfiled.space = None;
    db.upsert_documents(vec![unfiled, activity_memory("work-memory", "work")])
        .await
        .unwrap();

    let listed = db
        .list_memories_scoped(&ReadScope::Global, None, None, None, 10)
        .await
        .unwrap();
    let unfiled_listed = listed
        .iter()
        .find(|item| item.source_id == "unfiled-memory")
        .expect("unfiled memory listed");
    assert_eq!(unfiled_listed.space, None);
    let work_listed = listed
        .iter()
        .find(|item| item.source_id == "work-memory")
        .expect("named-space memory listed");
    assert_eq!(work_listed.space.as_deref(), Some("work"));

    let unfiled_detail = db
        .get_memory_detail("unfiled-memory")
        .await
        .unwrap()
        .expect("unfiled memory detail");
    assert_eq!(unfiled_detail.space, None);
    let work_detail = db
        .get_memory_detail("work-memory")
        .await
        .unwrap()
        .expect("named-space memory detail");
    assert_eq!(work_detail.space.as_deref(), Some("work"));
}

#[tokio::test]
async fn indexed_file_readers_fold_unfiled_sentinel_to_none() {
    let (db, _temp) = test_db().await;
    let mut unfiled = activity_memory("unfiled-owner", "work");
    unfiled.source_id = "unfiled-file".to_string();
    unfiled.space = None;
    db.upsert_documents(vec![unfiled, activity_memory("work-file", "work")])
        .await
        .unwrap();

    for listed in [
        db.list_indexed_files_scoped(&ReadScope::Global)
            .await
            .unwrap(),
        db.list_filtered_confirmed_scoped(None, None, &ReadScope::Global, None, 10)
            .await
            .unwrap(),
    ] {
        let unfiled_listed = listed
            .iter()
            .find(|item| item.source_id == "unfiled-file")
            .expect("unfiled file listed");
        assert_eq!(unfiled_listed.space, None);
        let work_listed = listed
            .iter()
            .find(|item| item.source_id == "work-file")
            .expect("named-space file listed");
        assert_eq!(work_listed.space.as_deref(), Some("work"));
    }
}

#[tokio::test]
async fn filtered_file_scopes_partition_unfiled_and_named_spaces() {
    let (db, _temp) = test_db().await;
    let mut unfiled = activity_memory("unfiled-owner", "work");
    unfiled.source_id = "unfiled-scoped".to_string();
    unfiled.space = None;
    db.upsert_documents(vec![
        unfiled,
        activity_memory("work-scoped", "work"),
        activity_memory("personal-scoped", "personal"),
    ])
    .await
    .unwrap();

    let work_scope = ReadScope::Space("work".to_string());
    for work in [
        db.list_filtered_confirmed_scoped(None, None, &work_scope, None, 10)
            .await
            .unwrap(),
        db.list_indexed_files_scoped(&work_scope).await.unwrap(),
    ] {
        assert_eq!(work.len(), 1);
        assert_eq!(work[0].source_id, "work-scoped");
        assert_eq!(work[0].space.as_deref(), Some("work"));
    }

    for uncategorized in [
        db.list_filtered_confirmed_scoped(None, None, &ReadScope::Uncategorized, None, 10)
            .await
            .unwrap(),
        db.list_indexed_files_scoped(&ReadScope::Uncategorized)
            .await
            .unwrap(),
    ] {
        assert_eq!(uncategorized.len(), 1);
        assert_eq!(uncategorized[0].source_id, "unfiled-scoped");
        assert_eq!(uncategorized[0].space, None);
    }
}

#[tokio::test]
async fn indexed_inventory_keeps_cross_kind_metadata_within_read_scope() {
    let (db, _temp) = test_db().await;
    let conn = db.conn.lock().await;
    for (id, source, title, summary, url, space) in [
        (
            "agent-collision",
            "memory",
            "ZZ Agent note",
            "ZZ Agent summary",
            "https://z.example/private",
            "work",
        ),
        (
            "web-collision",
            "webpage",
            "AA Saved article",
            "AA Web summary",
            "https://a.example/article",
            "work",
        ),
        (
            "personal-web",
            "webpage",
            "Personal article",
            "Personal summary",
            "https://personal.example",
            "personal",
        ),
    ] {
        conn.execute(
            "INSERT INTO memories (id, content, source, source_id, title, summary, url,
                chunk_index, last_modified, chunk_type, space)
             VALUES (?1, ?1, ?2, 'shared-url', ?3, ?4, ?5, 0, 1, 'text', ?6)",
            libsql::params![id, source, title, summary, url, space],
        )
        .await
        .unwrap();
    }
    drop(conn);
    let files = db
        .list_indexed_files_scoped(&ReadScope::Space("work".into()))
        .await
        .unwrap();
    assert_eq!(files.len(), 2);
    let web = files.iter().find(|file| file.source == "webpage").unwrap();
    assert_eq!(web.source_id, "shared-url");
    assert_eq!(web.title, "AA Saved article");
    assert_eq!(web.summary.as_deref(), Some("AA Web summary"));
    assert_eq!(web.url.as_deref(), Some("https://a.example/article"));
    assert_eq!(web.chunk_count, 1);
    let memory = files.iter().find(|file| file.source == "memory").unwrap();
    assert_eq!(memory.title, "ZZ Agent note");
    assert_eq!(memory.summary.as_deref(), Some("ZZ Agent summary"));
    assert_eq!(memory.url.as_deref(), Some("https://z.example/private"));
    let chunks = db
        .get_webpage_chunks_scoped("shared-url", &ReadScope::Space("work".into()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(chunks[0].content, "web-collision");
    let personal = db
        .list_indexed_files_scoped(&ReadScope::Space("personal".into()))
        .await
        .unwrap();
    assert_eq!(personal.len(), 1);
    assert_eq!(personal[0].summary.as_deref(), Some("Personal summary"));
    assert!(db
        .list_indexed_files_scoped(&ReadScope::Uncategorized)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn changes_only_fills_the_limit_with_changes_and_keeps_their_titles() {
    let (db, _temp) = test_db().await;
    let mut memory = activity_memory("mem-a", "work");
    memory.title = "Memory A".into();
    db.upsert_documents(vec![memory]).await.unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    db.insert_page_with_kind(
        "the-page",
        "The page",
        None,
        "changes only test",
        None,
        None,
        &[],
        &now,
        "authored",
        "confirmed",
        Some("work"),
        None,
    )
    .await
    .unwrap();
    let conn = db.conn.lock().await;
    let insert =
        "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
                  VALUES (?1, 'codex', ?2, ?3, NULL, NULL)";
    for at in 0..100i64 {
        let (action, id) = if at % 2 == 0 {
            ("page_update", "the-page")
        } else {
            ("store", "mem-a")
        };
        conn.execute(insert, libsql::params![1_000 + at, action, id])
            .await
            .unwrap();
    }
    conn.execute(insert, libsql::params![1_100, "skill_reported", "the-page"])
        .await
        .unwrap();
    let reads = [
        "search",
        "read",
        "page_read",
        "skill_read",
        "personal_rules_read",
        "held_skill_read",
    ];
    for at in 0..300i64 {
        let action = reads[at as usize % reads.len()];
        conn.execute(insert, libsql::params![2_000 + at, action, "the-page"])
            .await
            .unwrap();
    }
    drop(conn);

    let everything = db
        .list_agent_activity_filtered_scoped(
            100,
            None,
            None,
            &ReadScope::Global,
            None,
            ActivityOnly::All,
        )
        .await
        .unwrap();
    assert!(everything
        .iter()
        .all(|row| reads.contains(&row.action.as_str())));

    for scope in [ReadScope::Global, ReadScope::Space("work".into())] {
        let changes = db
            .list_agent_activity_filtered_scoped(
                100,
                None,
                None,
                &scope,
                None,
                ActivityOnly::Changes,
            )
            .await
            .unwrap();
        assert_eq!(changes.len(), 100, "{scope:?}");
        assert_eq!(changes[0].action, "skill_reported");
        assert!(changes
            .iter()
            .all(|row| !reads.contains(&row.action.as_str())));
        for row in &changes {
            let (kind, id, title) = if row.action == "store" {
                (wenlan_types::ActivityOpenKind::Memory, "mem-a", "Memory A")
            } else {
                (wenlan_types::ActivityOpenKind::Page, "the-page", "The page")
            };
            assert_eq!(
                row.opens,
                vec![wenlan_types::ActivityOpenItem {
                    kind,
                    id: id.into(),
                    title: title.into(),
                }],
                "{scope:?} {}",
                row.action
            );
        }
    }
}

#[tokio::test]
async fn reads_only_fills_the_limit_with_reads_and_keeps_their_titles() {
    let (db, _temp) = test_db().await;
    db.upsert_documents(vec![activity_memory("mem-a", "work")])
        .await
        .unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    db.insert_page_with_kind(
        "the-page",
        "The page",
        None,
        "reads only test",
        None,
        None,
        &[],
        &now,
        "authored",
        "confirmed",
        Some("work"),
        None,
    )
    .await
    .unwrap();
    db.insert_page_with_kind(
        "other-page",
        "Other page",
        None,
        "reads only test",
        None,
        None,
        &[],
        &now,
        "authored",
        "confirmed",
        Some("other"),
        None,
    )
    .await
    .unwrap();
    let conn = db.conn.lock().await;
    let insert =
        "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
                  VALUES (?1, 'codex', ?2, ?3, NULL, NULL)";
    // 120 reads, so the oldest 20 fall outside the limit.
    for at in 0..120i64 {
        conn.execute(insert, libsql::params![1_000 + at, "page_read", "the-page"])
            .await
            .unwrap();
    }
    // Newer reads of a page in another Space.
    for at in 0..10i64 {
        conn.execute(
            insert,
            libsql::params![1_500 + at, "page_read", "other-page"],
        )
        .await
        .unwrap();
    }
    // Newer changes, three times as many as the limit.
    for at in 0..300i64 {
        conn.execute(insert, libsql::params![2_000 + at, "store", "mem-a"])
            .await
            .unwrap();
    }
    drop(conn);

    // Global: the 10 other-Space reads plus the newest 90 of this page.
    // Space "work": the newest 100 of this page, none from "other".
    for (scope, other, oldest) in [
        (ReadScope::Global, 10, 1_030),
        (ReadScope::Space("work".into()), 0, 1_020),
    ] {
        let reads = db
            .list_agent_activity_filtered_scoped(100, None, None, &scope, None, ActivityOnly::Reads)
            .await
            .unwrap();
        assert_eq!(reads.len(), 100, "{scope:?}");
        let others = reads
            .iter()
            .filter(|row| row.memory_ids.as_deref() == Some("other-page"))
            .count();
        assert_eq!(others, other, "{scope:?}");
        let oldest_here = reads.iter().map(|row| row.timestamp).min().unwrap();
        assert_eq!(oldest_here, oldest, "{scope:?}");
        for row in reads
            .iter()
            .filter(|row| row.memory_ids.as_deref() == Some("the-page"))
        {
            assert_eq!(row.action, "page_read", "{scope:?}");
            assert_eq!(
                row.opens,
                vec![wenlan_types::ActivityOpenItem {
                    kind: wenlan_types::ActivityOpenKind::Page,
                    id: "the-page".into(),
                    title: "The page".into(),
                }],
                "{scope:?}"
            );
        }
    }
}

#[tokio::test]
async fn paging_and_skipping_give_the_same_rows_as_one_unpaged_read() {
    let (db, _temp) = test_db().await;
    db.upsert_documents(vec![
        activity_memory("mem-work", "work"),
        activity_memory("mem-home", "home"),
    ])
    .await
    .unwrap();
    let conn = db.conn.lock().await;
    let insert =
        "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
                  VALUES (?1, 'codex', ?2, ?3, NULL, NULL)";
    let ids = ["mem-work", "mem-home", "mem-work,mem-home", "elsewhere", ""];
    let actions = ["store", "search", "skill_read", "skill_read"];
    // Three rows share each timestamp, so batch edges fall inside a timestamp.
    for at in 0..60i64 {
        conn.execute(
            insert,
            libsql::params![
                1_000 + at / 3,
                actions[at as usize % actions.len()],
                ids[at as usize % ids.len()]
            ],
        )
        .await
        .unwrap();
    }
    drop(conn);

    let work = ReadScope::Space("work".into());
    let home = ReadScope::Space("home".into());
    for scopes in [vec![work.clone()], vec![work, home]] {
        for only in [ActivityOnly::All, ActivityOnly::Changes] {
            let read = |skip: bool, batch: Option<i64>| {
                db.list_agent_activity_in_scopes_with(
                    100, None, None, &scopes, None, only, skip, batch,
                )
            };
            let ids_of = |rows: Vec<wenlan_types::AgentActivityRow>| {
                rows.into_iter().map(|row| row.id).collect::<Vec<_>>()
            };
            let unpaged = ids_of(read(false, Some(10_000)).await.unwrap());
            assert!(!unpaged.is_empty(), "{scopes:?} {only:?}");
            for skip in [false, true] {
                for batch in [1, 2, 4] {
                    let paged = ids_of(read(skip, Some(batch)).await.unwrap());
                    assert_eq!(
                        paged, unpaged,
                        "{scopes:?} {only:?} skip {skip} batch {batch}"
                    );
                }
            }
        }
    }
}

#[tokio::test]
async fn ux_act_5_an_event_in_two_of_a_teams_spaces_is_on_its_side() {
    let (db, _temp) = test_db().await;
    db.upsert_documents(vec![
        activity_memory("mem-plan", "plan"),
        activity_memory("mem-design", "design"),
        activity_memory("mem-private", "private"),
    ])
    .await
    .unwrap();
    let conn = db.conn.lock().await;
    conn.execute(
        "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
         VALUES (3, 'codex', 'search', 'mem-plan,mem-design', 'both', NULL),
                (2, 'codex', 'search', 'mem-plan,mem-private', 'one is private', NULL),
                (1, 'codex', 'search', 'mem-plan', 'one', NULL)",
        (),
    )
    .await
    .unwrap();
    drop(conn);

    let team = [
        ReadScope::Space("plan".into()),
        ReadScope::Space("design".into()),
    ];
    let shown = db
        .list_agent_activity_in_scopes(10, None, None, &team, None, ActivityOnly::All)
        .await
        .unwrap();
    let asked: Vec<_> = shown.iter().map(|row| row.query.as_deref()).collect();
    assert_eq!(asked, [Some("both"), Some("one")]);
    assert_eq!(shown[0].memory_titles.len(), 2);
    assert_eq!(shown[0].opens.len(), 2);

    let plan = db
        .list_agent_activity_in_scopes(10, None, None, &team[..1], None, ActivityOnly::All)
        .await
        .unwrap();
    let asked: Vec<_> = plan.iter().map(|row| row.query.as_deref()).collect();
    assert_eq!(asked, [Some("one")]);
}

#[tokio::test]
async fn a_text_time_at_a_batch_edge_is_a_controlled_error() {
    let (db, _temp) = test_db().await;
    db.upsert_documents(vec![activity_memory("mem-work", "work")])
        .await
        .unwrap();
    let conn = db.conn.lock().await;
    conn.execute(
        "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
         VALUES ('soon', 'codex', 'store', 'mem-work', NULL, NULL),
                (5, 'codex', 'store', 'elsewhere', NULL, NULL)",
        (),
    )
    .await
    .unwrap();
    drop(conn);

    let result = db
        .list_agent_activity_in_scopes_with(
            10,
            None,
            None,
            &[ReadScope::Space("work".into())],
            None,
            ActivityOnly::All,
            false,
            Some(1),
        )
        .await;

    let error = result.expect_err("a cursor that is not a number must fail safely");
    assert!(
        !error.to_string().contains("soon"),
        "the error must not carry the row's value: {error}"
    );
}

#[tokio::test]
async fn a_time_that_is_not_utf8_at_a_batch_edge_is_a_controlled_error() {
    let (db, _temp) = test_db().await;
    db.upsert_documents(vec![activity_memory("mem-work", "work")])
        .await
        .unwrap();
    let conn = db.conn.lock().await;
    conn.execute(
        "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
         VALUES (CAST(X'FF' AS TEXT), 'codex', 'store', 'mem-work', NULL, NULL),
                (5, 'codex', 'store', 'elsewhere', NULL, NULL)",
        (),
    )
    .await
    .unwrap();
    drop(conn);

    let result = db
        .list_agent_activity_in_scopes_with(
            10,
            None,
            None,
            &[ReadScope::Space("work".into())],
            None,
            ActivityOnly::All,
            false,
            Some(1),
        )
        .await;

    let error = result.expect_err("a cursor that is not a number must fail safely");
    assert!(
        !error.to_string().contains('\u{fffd}'),
        "the error must not carry the row's value: {error}"
    );
}
