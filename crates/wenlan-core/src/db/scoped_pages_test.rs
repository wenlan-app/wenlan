// SPDX-License-Identifier: Apache-2.0

use super::tests::test_db;
use crate::pages::Page;
use crate::read_scope::ReadScope;
use crate::sources::RawDocument;
use std::collections::{HashMap, HashSet};

fn memory_doc(source_id: &str, space: &str) -> RawDocument {
    RawDocument {
        source: "memory".to_string(),
        source_id: source_id.to_string(),
        title: source_id.to_string(),
        summary: None,
        content: "deliberately unrelated candidate text".to_string(),
        url: None,
        last_modified: chrono::Utc::now().timestamp(),
        metadata: HashMap::new(),
        memory_type: Some("fact".to_string()),
        space: Some(space.to_string()),
        source_agent: None,
        confidence: Some(0.9),
        confirmed: Some(true),
        supersedes: None,
        pending_revision: false,
        ..Default::default()
    }
}

fn page(id: &str, workspace: Option<&str>) -> Page {
    Page {
        matched_section: None,
        id: id.to_string(),
        title: id.to_string(),
        summary: None,
        content: String::new(),
        entity_id: None,
        space: None,
        source_memory_ids: vec!["work-memory".to_string()],
        version: 1,
        status: "active".to_string(),
        created_at: String::new(),
        last_compiled: String::new(),
        last_modified: String::new(),
        sources_updated_count: 0,
        stale_reason: None,
        pending_rebuild: None,
        refresh_blocked_reason: None,
        review_required: false,
        user_edited: false,
        relevance_score: 1.0,
        last_edited_by: None,
        last_edited_at: None,
        human_edited_at: None,
        last_delta_summary: None,
        changelog: None,
        creation_kind: "distilled".to_string(),
        review_status: "confirmed".to_string(),
        workspace: workspace.map(str::to_string),
        citations: Vec::new(),
        kind: "concept".to_string(),
        truth: None,
    }
}

#[tokio::test]
async fn delete_records_never_shared_page_durably() {
    let (db, _tmp) = test_db().await;
    let id = "never-shared-delete";
    let now = chrono::Utc::now().to_rfc3339();
    db.insert_page(
        id,
        "Private page",
        None,
        "Private content",
        None,
        None,
        &["private-memory"],
        &now,
    )
    .await
    .unwrap();

    let conn = db.conn.lock().await;
    super::MemoryDB::record_shared_page_deletion_on(&conn, id)
        .await
        .unwrap();
    let key = format!("shared_space.deleted:{id}");
    let mut rows = conn
        .query(
            "SELECT value FROM app_metadata WHERE key = ?1",
            [key.as_str()],
        )
        .await
        .unwrap();
    assert!(
        rows.next().await.unwrap().is_some(),
        "every deletion needs a private durable tombstone even when the page was never shared"
    );
}

#[tokio::test]
async fn shared_deletion_archive_binding_is_single_assignment_per_event() {
    let (db, _tmp) = test_db().await;
    let id = "page-delete-cas";
    let key = format!("shared_space.deleted:{id}");
    let value = serde_json::json!({
        "event_id": "deletion-event-a",
        "space": "project",
        "stay": "stay-a",
        "parent_hash": "a".repeat(64),
    })
    .to_string();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "INSERT INTO app_metadata(key, value) VALUES (?1, ?2)",
            libsql::params![key.as_str(), value],
        )
        .await
        .unwrap();
        assert!(super::MemoryDB::shared_page_was_deleted_on(&conn, id)
            .await
            .unwrap());
    }

    let archive = "b".repeat(64);
    assert!(db
        .bind_shared_deletion_archive(id, "deletion-event-a", &archive)
        .await
        .unwrap());
    assert!(!db
        .bind_shared_deletion_archive(id, "deletion-event-a", &"c".repeat(64))
        .await
        .unwrap());
    assert!(!db
        .bind_shared_deletion_archive(id, "stale-event", &"d".repeat(64))
        .await
        .unwrap());

    let conn = db.conn.lock().await;
    let mut rows = conn
        .query(
            "SELECT value FROM app_metadata WHERE key = ?1",
            [key.as_str()],
        )
        .await
        .unwrap();
    let record: serde_json::Value = serde_json::from_str(
        &rows
            .next()
            .await
            .unwrap()
            .unwrap()
            .get::<String>(0)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(record["archive_hash"], archive);
}

#[tokio::test]
async fn search_memory_scopes_before_vector_limit() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc("work-memory", "work")])
        .await
        .unwrap();
    for index in 0..8 {
        db.upsert_documents(vec![memory_doc(&format!("personal-{index}"), "personal")])
            .await
            .unwrap();
    }

    let query_embedding = db.get_or_compute_embedding("quasar nebula").unwrap();
    let exact = super::MemoryDB::vec_to_sql(&query_embedding);
    let opposite = super::MemoryDB::vec_to_sql(
        &query_embedding
            .iter()
            .map(|value| -*value)
            .collect::<Vec<_>>(),
    );
    let conn = db.conn.lock().await;
    conn.execute(
        "UPDATE memories SET embedding = vector32(?1) WHERE source_id = 'work-memory'",
        libsql::params![opposite],
    )
    .await
    .unwrap();
    conn.execute(
        "UPDATE memories SET embedding = vector32(?1) WHERE source_id LIKE 'personal-%'",
        libsql::params![exact],
    )
    .await
    .unwrap();
    drop(conn);

    let results = db
        .search_memory(
            "quasar nebula",
            1,
            None,
            &ReadScope::Space("work".to_string()),
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap();

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].source_id, "work-memory");
}

#[tokio::test]
async fn legacy_search_boundary_scopes_before_vector_limit() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc("work-search", "work")])
        .await
        .unwrap();
    for index in 0..8 {
        db.upsert_documents(vec![memory_doc(
            &format!("personal-search-{index}"),
            "personal",
        )])
        .await
        .unwrap();
    }

    let query_embedding = db.get_or_compute_embedding("legacy route query").unwrap();
    let exact = super::MemoryDB::vec_to_sql(&query_embedding);
    let opposite = super::MemoryDB::vec_to_sql(
        &query_embedding
            .iter()
            .map(|value| -*value)
            .collect::<Vec<_>>(),
    );
    let conn = db.conn.lock().await;
    conn.execute(
        "UPDATE memories SET embedding = vector32(?1) WHERE source_id = 'work-search'",
        libsql::params![opposite],
    )
    .await
    .unwrap();
    conn.execute(
        "UPDATE memories SET embedding = vector32(?1) WHERE source_id LIKE 'personal-search-%'",
        libsql::params![exact],
    )
    .await
    .unwrap();
    drop(conn);

    let results = db
        .search(
            "legacy route query",
            1,
            Some("memory"),
            &ReadScope::Space("work".to_string()),
        )
        .await
        .unwrap();

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].source_id, "work-search");
}

#[tokio::test]
async fn search_pages_scopes_before_vector_limit() {
    let (db, _tmp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    db.insert_page_with_kind(
        "work-page",
        "Work page",
        None,
        "deliberately unrelated page text",
        None,
        None,
        &[],
        &now,
        "distilled",
        "confirmed",
        Some("work"),
        None,
    )
    .await
    .unwrap();
    for index in 0..8 {
        db.insert_page_with_kind(
            &format!("personal-page-{index}"),
            "Personal page",
            None,
            "deliberately unrelated page text",
            None,
            None,
            &[],
            &now,
            "distilled",
            "confirmed",
            Some("personal"),
            None,
        )
        .await
        .unwrap();
    }

    let query_embedding = db.get_or_compute_embedding("quasar nebula").unwrap();
    let exact = super::MemoryDB::vec_to_sql(&query_embedding);
    let opposite = super::MemoryDB::vec_to_sql(
        &query_embedding
            .iter()
            .map(|value| -*value)
            .collect::<Vec<_>>(),
    );
    let conn = db.conn.lock().await;
    conn.execute(
        "UPDATE pages SET embedding = vector32(?1) WHERE id = 'work-page'",
        libsql::params![opposite],
    )
    .await
    .unwrap();
    conn.execute(
        "UPDATE pages SET embedding = vector32(?1) WHERE id LIKE 'personal-page-%'",
        libsql::params![exact],
    )
    .await
    .unwrap();
    drop(conn);

    let results = db
        .search_pages_scoped(
            "quasar nebula",
            1,
            None,
            &ReadScope::Space("work".to_string()),
        )
        .await
        .unwrap();

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].id, "work-page");
}

#[tokio::test]
async fn selected_page_search_propagates_total_database_failure() {
    let (db, _tmp) = test_db().await;
    let conn = db.conn.lock().await;
    conn.execute_batch("ALTER TABLE pages RENAME TO pages_unavailable;")
        .await
        .unwrap();
    drop(conn);

    let result = db
        .search_pages_scoped("query", 10, None, &ReadScope::Space("work".to_string()))
        .await;

    assert!(
        result.is_err(),
        "total DB failure must not become a clean 200"
    );
}

#[tokio::test]
async fn cross_space_superseder_does_not_hide_selected_memory() {
    let (db, _tmp) = test_db().await;
    let mut target = memory_doc("work-target", "work");
    target.content = "deliberately unrelated candidate text work target".to_string();
    let mut superseder = memory_doc("personal-superseder", "personal");
    superseder.content = "deliberately unrelated candidate text personal superseder".to_string();
    superseder.supersedes = Some("work-target".to_string());
    superseder.supersede_mode = "hide".to_string();
    let mut archive_target = memory_doc("work-archive-target", "work");
    archive_target.content =
        "deliberately unrelated candidate text work archive target".to_string();
    let mut archive_superseder = memory_doc("personal-archive-superseder", "personal");
    archive_superseder.content =
        "deliberately unrelated candidate text personal archive superseder".to_string();
    archive_superseder.supersedes = Some("work-archive-target".to_string());
    archive_superseder.supersede_mode = "archive".to_string();
    db.upsert_documents(vec![target, superseder, archive_target, archive_superseder])
        .await
        .unwrap();
    assert_eq!(
        db.get_memory_space("personal-archive-superseder")
            .await
            .unwrap()
            .as_deref(),
        Some("personal")
    );
    let scope = ReadScope::Space("work".to_string());

    let ranked = db
        .search_memory(
            "deliberately unrelated candidate text",
            10,
            None,
            &scope,
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap();
    let generic = db
        .search(
            "deliberately unrelated candidate text",
            10,
            Some("memory"),
            &scope,
        )
        .await
        .unwrap();
    let listed = db
        .list_memories_scoped(&scope, None, None, None, 10)
        .await
        .unwrap();
    let typed = db
        .load_memories_by_type_scoped("fact", 10, &scope)
        .await
        .unwrap();
    let filtered = db
        .list_filtered_scoped(Some("memory"), None, &scope, 10)
        .await
        .unwrap();

    assert!(
        ranked
            .iter()
            .any(|memory| memory.source_id == "work-target"),
        "a personal superseder must not alter work search visibility"
    );
    assert!(
        generic
            .iter()
            .any(|memory| memory.source_id == "work-target"),
        "the generic ranked path must share scoped superseder isolation"
    );
    assert!(
        listed
            .iter()
            .any(|memory| memory.source_id == "work-target"),
        "a personal superseder must not alter work collection visibility"
    );
    assert!(
        typed.iter().any(|memory| memory.source_id == "work-target"),
        "typed collections must share scoped superseder isolation"
    );
    assert!(
        filtered
            .iter()
            .any(|memory| memory.source_id == "work-target"),
        "filtered collections must share scoped superseder isolation"
    );
    assert!(
        ranked
            .iter()
            .find(|memory| memory.source_id == "work-archive-target")
            .is_some_and(|memory| !memory.is_archived),
        "a personal archive superseder must not mark a work result archived: {ranked:#?}"
    );

    db.set_stability("work-target", "new").await.unwrap();
    let nurture = db.get_nurture_cards_scoped(10, &scope).await.unwrap();
    assert!(
        nurture
            .iter()
            .any(|memory| memory.source_id == "work-target"),
        "nurture collections must share scoped superseder isolation"
    );
}

#[tokio::test]
async fn selected_page_visibility_requires_matching_workspace() {
    let (db, _tmp) = test_db().await;
    let source_ids = HashSet::from(["work-memory".to_string()]);
    let visible = db
        .select_visible_pages_scoped(
            vec![
                page("work", Some("work")),
                page("personal", Some("personal")),
            ],
            &ReadScope::Space("work".to_string()),
            &source_ids,
            "full",
            10,
        )
        .await;

    assert_eq!(
        visible
            .iter()
            .map(|page| page.id.as_str())
            .collect::<Vec<_>>(),
        vec!["work"]
    );
}

#[tokio::test]
async fn search_pages_route_helpers_bind_by_scope() {
    let (db, _tmp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    // Single-axis (spec §1): a page's scope is one honest column. `workspace`
    // wins when present; otherwise `space` is the scope. An uncategorized page
    // has NEITHER set (both resolve to 'unfiled'). The former "category
    // independent of workspace" premise is exactly what M1 deletes -- so
    // null-page-route seeds no scope at all rather than a leftover category.
    for (id, space, workspace) in [
        ("work-page-route", None, Some("work")),
        ("personal-page-route", None, Some("personal")),
        ("null-page-route", None, None),
    ] {
        db.insert_page_with_kind(
            id,
            id,
            None,
            "page route scope canary",
            None,
            space,
            &[],
            &now,
            "authored",
            "confirmed",
            workspace,
            None,
        )
        .await
        .unwrap();
    }

    let scope = ReadScope::Space("work".to_string());
    let listed = db.list_pages_scoped("active", 10, 0, &scope).await.unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|page| page.id.as_str())
            .collect::<Vec<_>>(),
        vec!["work-page-route"]
    );

    let recent = db
        .list_recent_pages_with_badges_scoped(10, None, &scope)
        .await
        .unwrap();
    assert_eq!(
        recent
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        vec!["work-page-route"]
    );

    let changes = db.list_recent_changes_scoped(10, &scope).await.unwrap();
    assert_eq!(
        changes
            .iter()
            .map(|change| change.page_id.as_str())
            .collect::<Vec<_>>(),
        vec!["work-page-route"]
    );

    assert!(db
        .get_page_scoped("work-page-route", &scope)
        .await
        .unwrap()
        .is_some());
    assert!(db
        .get_page_scoped("personal-page-route", &scope)
        .await
        .unwrap()
        .is_none());
    assert!(matches!(
        db.get_page_changelog_scoped("personal-page-route", &scope).await,
        Err(crate::WenlanError::NotFound(message)) if message == "page not found"
    ));

    let null_pages = db
        .list_pages_scoped("active", 10, 0, &ReadScope::Uncategorized)
        .await
        .unwrap();
    assert_eq!(
        null_pages
            .iter()
            .map(|page| page.id.as_str())
            .collect::<Vec<_>>(),
        vec!["null-page-route"]
    );
}

#[tokio::test]
async fn page_links_scoped_gate_parent_and_filter_source_pages() {
    let (db, _tmp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    for (id, workspace) in [
        ("work-target", "work"),
        ("work-source", "work"),
        ("personal-source", "personal"),
        ("personal-parent", "personal"),
    ] {
        db.insert_page_with_kind(
            id,
            id,
            None,
            "page link scope canary",
            None,
            Some("decision"),
            &[],
            &now,
            "authored",
            "confirmed",
            Some(workspace),
            None,
        )
        .await
        .unwrap();
    }
    db.replace_page_links(
        "work-source",
        &[
            crate::synthesis::wikilinks::Wikilink {
                target_page_id: Some("work-target".to_string()),
                label: "Work target".to_string(),
            },
            crate::synthesis::wikilinks::Wikilink {
                target_page_id: None,
                label: "Work orphan".to_string(),
            },
        ],
    )
    .await
    .unwrap();
    db.replace_page_links(
        "personal-source",
        &[
            crate::synthesis::wikilinks::Wikilink {
                target_page_id: Some("work-target".to_string()),
                label: "Work target".to_string(),
            },
            crate::synthesis::wikilinks::Wikilink {
                target_page_id: None,
                label: "Personal orphan".to_string(),
            },
        ],
    )
    .await
    .unwrap();

    let scope = ReadScope::Space("work".to_string());
    let outbound = db
        .get_page_outbound_links_scoped("work-source", &scope)
        .await
        .unwrap();
    assert_eq!(outbound.len(), 2);
    let work_target_link = outbound
        .iter()
        .find(|link| link.label == "Work target")
        .unwrap();
    assert_eq!(
        work_target_link.target_title.as_deref(),
        Some("work-target")
    );
    let personal_outbound = db
        .get_page_outbound_links_scoped("personal-source", &ReadScope::Global)
        .await
        .unwrap();
    let cross_scope_link = personal_outbound
        .iter()
        .find(|link| link.label == "Work target")
        .unwrap();
    assert_eq!(
        cross_scope_link.target_page_id.as_deref(),
        Some("work-target")
    );
    assert_eq!(cross_scope_link.target_title, None);
    let inbound = db
        .get_page_inbound_links_scoped("work-target", &scope)
        .await
        .unwrap();
    assert_eq!(
        inbound,
        vec![("work-source".to_string(), "Work target".to_string())]
    );
    let orphans = db.list_orphan_link_labels_scoped(1, &scope).await.unwrap();
    assert_eq!(orphans, vec![("Work orphan".to_string(), 1)]);
    assert!(matches!(
        db.get_page_outbound_links_scoped("personal-parent", &scope).await,
        Err(crate::WenlanError::NotFound(message)) if message == "page not found"
    ));
    assert!(matches!(
        db.get_page_sources_scoped("personal-parent", &scope).await,
        Err(crate::WenlanError::NotFound(message)) if message == "page not found"
    ));
}

#[tokio::test]
async fn orphan_sweep_skips_old_literal_links_and_keeps_real_ones() {
    let (db, _dir) = test_db().await;
    let body =
        r#"An example `[[Table]]` and \[[Skip]]. `[[Next]]` then [[NEXT|real]]. `[[Import]]`"#;
    let now = chrono::Utc::now().to_rfc3339();
    for (id, title, content) in [
        ("source", "Source", body),
        ("table", "Table", "A target with the example's title"),
        ("next", "Next", "Real target"),
    ] {
        db.insert_page(id, title, None, content, None, Some("work"), &[], &now)
            .await
            .unwrap();
    }
    // Reproduce an older index, including one independently imported link.
    db.conn
        .lock()
        .await
        .execute_batch(
            "INSERT INTO page_links (source_page_id,label_key,label) VALUES
          ('source','table','Table'), ('source','skip','Skip'), ('source','import','Import');
         INSERT INTO okf_concept_links VALUES ('source','Import','import');",
        )
        .await
        .unwrap();
    assert_eq!(db.resolve_orphan_page_links().await.unwrap(), 1);
    assert_eq!(db.resolve_orphan_page_links().await.unwrap(), 0);
    let links = db
        .get_page_outbound_links_scoped("source", &ReadScope::Global)
        .await
        .unwrap();
    assert_eq!(
        links
            .iter()
            .map(|l| (l.label.as_str(), l.target_page_id.as_deref()))
            .collect::<Vec<_>>(),
        vec![("Import", None), ("NEXT", Some("next"))]
    );
    let source = db.get_page("source").await.unwrap().unwrap();
    assert_eq!((source.content.as_str(), source.version), (body, 1));
}

#[tokio::test]
async fn page_links_scoped_outbound_merges_edges_and_orphans_by_label_key() {
    let (db, _tmp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    for (id, title) in [
        ("outbound-source", "Outbound source"),
        ("outbound-alpha", "Alpha"),
        ("outbound-zulu", "Zulu"),
    ] {
        db.insert_page_with_kind(
            id,
            title,
            None,
            "outbound label ordering",
            None,
            Some("work"),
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
    db.replace_page_links(
        "outbound-source",
        &[
            crate::synthesis::wikilinks::Wikilink {
                target_page_id: Some("outbound-zulu".to_string()),
                label: "zUlU".to_string(),
            },
            crate::synthesis::wikilinks::Wikilink {
                target_page_id: Some("outbound-alpha".to_string()),
                label: "ALPHA".to_string(),
            },
            crate::synthesis::wikilinks::Wikilink {
                target_page_id: None,
                label: "Bravo".to_string(),
            },
        ],
    )
    .await
    .unwrap();

    let links = db
        .get_page_outbound_links_scoped("outbound-source", &ReadScope::Global)
        .await
        .unwrap();
    assert_eq!(
        links
            .iter()
            .map(|link| {
                (
                    link.target_page_id.as_deref(),
                    link.label.as_str(),
                    link.target_title.as_deref(),
                )
            })
            .collect::<Vec<_>>(),
        vec![
            (Some("outbound-alpha"), "ALPHA", Some("Alpha")),
            (None, "Bravo", None),
            (Some("outbound-zulu"), "zUlU", Some("Zulu")),
        ]
    );
}

#[tokio::test]
async fn page_links_scoped_inbound_reads_edges_orders_and_filters_sources() {
    let (db, _tmp) = test_db().await;
    for (id, workspace, modified) in [
        ("inbound-target", "work", "2026-08-04T00:00:00Z"),
        ("inbound-new", "work", "2026-08-04T03:00:00Z"),
        ("inbound-old", "work", "2026-08-04T02:00:00Z"),
        ("inbound-other-space", "personal", "2026-08-04T01:00:00Z"),
    ] {
        db.insert_page_with_kind(
            id,
            id,
            None,
            "inbound edge ordering",
            None,
            Some(workspace),
            &[],
            modified,
            "authored",
            "confirmed",
            Some(workspace),
            None,
        )
        .await
        .unwrap();
    }
    for (source, label) in [
        ("inbound-new", "New label"),
        ("inbound-old", "Old label"),
        ("inbound-other-space", "Other label"),
    ] {
        db.replace_page_links(
            source,
            &[crate::synthesis::wikilinks::Wikilink {
                target_page_id: Some("inbound-target".to_string()),
                label: label.to_string(),
            }],
        )
        .await
        .unwrap();
    }

    assert_eq!(
        db.get_page_inbound_links_scoped("inbound-target", &ReadScope::Global)
            .await
            .unwrap(),
        vec![
            ("inbound-new".to_string(), "New label".to_string()),
            ("inbound-old".to_string(), "Old label".to_string()),
            ("inbound-other-space".to_string(), "Other label".to_string()),
        ]
    );
    assert_eq!(
        db.get_page_inbound_links_scoped("inbound-target", &ReadScope::Space("work".to_string()),)
            .await
            .unwrap(),
        vec![
            ("inbound-new".to_string(), "New label".to_string()),
            ("inbound-old".to_string(), "Old label".to_string()),
        ]
    );
}

#[tokio::test]
async fn page_links_scoped_outbound_reads_edges_not_resolved_page_links() {
    let (db, _tmp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    for id in [
        "reader-swap-source",
        "reader-swap-legacy-target",
        "reader-swap-edge-target",
    ] {
        db.insert_page_with_kind(
            id,
            id,
            None,
            "reader swap control",
            None,
            Some("work"),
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
    conn.execute(
        "INSERT INTO page_links (source_page_id, target_page_id, label_key, label)
         VALUES ('reader-swap-source', 'reader-swap-legacy-target',
                 'legacy-only', 'Legacy only')",
        (),
    )
    .await
    .unwrap();
    let edge_id = crate::provenance::compute_edge_id(
        "links",
        "page",
        "reader-swap-source",
        "page",
        "reader-swap-edge-target",
        "edge-only",
    );
    conn.execute(
        "INSERT INTO edges (
             edge_id, src_id, src_kind, dst_id, dst_kind, edge_type,
             lineage, grounded, space, payload, created_at
         ) VALUES (?1, 'reader-swap-source', 'page', 'reader-swap-edge-target',
                   'page', 'links', 'synthesis', 0, 'work', ?2, 0)",
        libsql::params![edge_id, r#"{"label":"Edge only"}"#],
    )
    .await
    .unwrap();
    drop(conn);

    let links = db
        .get_page_outbound_links_scoped("reader-swap-source", &ReadScope::Global)
        .await
        .unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(
        links[0].target_page_id.as_deref(),
        Some("reader-swap-edge-target")
    );
    assert_eq!(links[0].label, "Edge only");
    assert_eq!(
        links[0].target_title.as_deref(),
        Some("reader-swap-edge-target")
    );
}

#[tokio::test]
async fn outbound_link_title_tracks_current_target_without_changing_stored_label() {
    let (db, _tmp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    for (id, title) in [
        ("live-title-source", "Source"),
        ("live-title-target", "Before rename"),
    ] {
        db.insert_page_with_kind(
            id,
            title,
            None,
            "page link current-title lookup",
            None,
            Some("work"),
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
    db.replace_page_links(
        "live-title-source",
        &[crate::synthesis::wikilinks::Wikilink {
            target_page_id: Some("live-title-target".to_string()),
            label: "Before rename".to_string(),
        }],
    )
    .await
    .unwrap();

    let before = db
        .get_page_outbound_links_scoped("live-title-source", &ReadScope::Global)
        .await
        .unwrap();
    assert_eq!(
        before[0].target_page_id.as_deref(),
        Some("live-title-target")
    );
    assert_eq!(before[0].label, "Before rename");
    assert_eq!(before[0].target_title.as_deref(), Some("Before rename"));

    db.conn
        .lock()
        .await
        .execute(
            "UPDATE pages SET title = 'After rename' WHERE id = 'live-title-target'",
            (),
        )
        .await
        .unwrap();
    let after = db
        .get_page_outbound_links_scoped("live-title-source", &ReadScope::Global)
        .await
        .unwrap();
    assert_eq!(
        after[0].target_page_id.as_deref(),
        Some("live-title-target")
    );
    assert_eq!(after[0].label, "Before rename");
    assert_eq!(after[0].target_title.as_deref(), Some("After rename"));

    db.conn
        .lock()
        .await
        .execute(
            "UPDATE pages SET workspace = 'private-workspace' WHERE id = 'live-title-target'",
            (),
        )
        .await
        .unwrap();
    let hidden = db
        .get_page_outbound_links_scoped("live-title-source", &ReadScope::Global)
        .await
        .unwrap();
    assert_eq!(
        hidden[0].target_page_id.as_deref(),
        Some("live-title-target")
    );
    assert_eq!(hidden[0].target_title, None);
}

#[tokio::test]
async fn selected_summary_requires_nonempty_all_matching_sources() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![
        memory_doc("work-summary-source", "work"),
        memory_doc("personal-summary-source", "personal"),
    ])
    .await
    .unwrap();
    let embedding = db.get_or_compute_embedding("summary scope query").unwrap();
    db.insert_summary_node(
        "work-summary",
        0,
        Some("work"),
        "Work summary",
        "summary scope query",
        &embedding,
        1,
        1,
        &["work-summary-source".to_string()],
    )
    .await
    .unwrap();
    db.insert_summary_node(
        "mixed-summary",
        0,
        Some("mixed"),
        "Mixed summary",
        "summary scope query",
        &embedding,
        2,
        1,
        &[
            "work-summary-source".to_string(),
            "personal-summary-source".to_string(),
        ],
    )
    .await
    .unwrap();
    db.insert_summary_node(
        "empty-summary",
        0,
        Some("empty"),
        "Empty summary",
        "summary scope query",
        &embedding,
        0,
        1,
        &[],
    )
    .await
    .unwrap();

    let results = db
        .search_summary_nodes_scoped(
            "summary scope query",
            10,
            &ReadScope::Space("work".to_string()),
        )
        .await
        .unwrap();

    assert_eq!(
        results
            .iter()
            .map(|node| node.id.as_str())
            .collect::<Vec<_>>(),
        vec!["work-summary"]
    );
}

// ---- fold_orphan_labels ----
//
// Pure and DB-free: these assert that the Rust fold reproduces the SQL
// aggregate it replaced (`GROUP BY label_key HAVING n >= ? ORDER BY n DESC,
// display_label ASC LIMIT 100`). That equivalence is the load-bearing claim --
// the truth adapter can only filter orphan rows before the fold if the fold is
// the same grouping the aggregate did.

use super::scoped_pages::OrphanLinkRow;
use crate::db::MemoryDB;

fn orphan_row(label_key: &str, label: &str, source_page_id: &str) -> OrphanLinkRow {
    OrphanLinkRow {
        label_key: label_key.to_string(),
        label: label.to_string(),
        source_page_id: source_page_id.to_string(),
    }
}

#[test]
fn fold_orphan_labels_applies_the_min_count_threshold() {
    let rows = vec![
        orphan_row("rust", "Rust", "page_a"),
        orphan_row("rust", "Rust", "page_b"),
        orphan_row("zig", "Zig", "page_a"),
    ];

    assert_eq!(
        MemoryDB::fold_orphan_labels(rows.clone(), 2),
        vec![("Rust".to_string(), 2)]
    );
    // Below the threshold the single-source label comes back too, ordered
    // after the 2-source one.
    assert_eq!(
        MemoryDB::fold_orphan_labels(rows, 1),
        vec![("Rust".to_string(), 2), ("Zig".to_string(), 1)]
    );
}

#[test]
fn fold_orphan_labels_picks_the_lexicographic_min_label_like_sql_min() {
    // Same key, three casings. `MIN(pl.label)` under BINARY collation is byte
    // order, so uppercase wins over lowercase.
    let rows = vec![
        orphan_row("rust", "rust", "page_a"),
        orphan_row("rust", "Rust", "page_b"),
        orphan_row("rust", "RUST", "page_c"),
    ];

    assert_eq!(
        MemoryDB::fold_orphan_labels(rows, 1),
        vec![("RUST".to_string(), 3)]
    );
}

#[test]
fn fold_orphan_labels_orders_by_count_desc_then_label_asc() {
    let rows = vec![
        orphan_row("beta", "Beta", "page_a"),
        orphan_row("alpha", "Alpha", "page_a"),
        orphan_row("alpha", "Alpha", "page_b"),
        orphan_row("gamma", "Gamma", "page_a"),
        orphan_row("gamma", "Gamma", "page_b"),
    ];

    // Alpha and Gamma tie at 2 and break on label ASC; Beta trails at 1.
    assert_eq!(
        MemoryDB::fold_orphan_labels(rows, 1),
        vec![
            ("Alpha".to_string(), 2),
            ("Gamma".to_string(), 2),
            ("Beta".to_string(), 1),
        ]
    );
}

#[test]
fn fold_orphan_labels_counts_distinct_source_pages() {
    // A repeated (source_page_id, label_key) pair cannot exist under the
    // `page_links` primary key, but the count is DISTINCT regardless of it.
    let rows = vec![
        orphan_row("rust", "Rust", "page_a"),
        orphan_row("rust", "Rust", "page_a"),
        orphan_row("rust", "Rust", "page_b"),
    ];

    assert_eq!(
        MemoryDB::fold_orphan_labels(rows, 2),
        vec![("Rust".to_string(), 2)]
    );
}

#[tokio::test]
async fn orphan_link_rows_scoped_agrees_with_the_aggregate_twin() {
    // The rows query exists so a reader can filter by source page BEFORE the
    // grouping happens. That only holds if rows + fold == the aggregate, so
    // assert the equivalence against a real DB on both scope arms.
    let (db, _tmp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    for (id, workspace) in [
        ("work-a", "work"),
        ("work-b", "work"),
        ("personal-a", "personal"),
    ] {
        db.insert_page_with_kind(
            id,
            id,
            None,
            "orphan row canary",
            None,
            Some("decision"),
            &[],
            &now,
            "authored",
            "confirmed",
            Some(workspace),
            None,
        )
        .await
        .unwrap();
    }
    let conn = db.conn.lock().await;
    conn.execute(
        "INSERT INTO page_links (source_page_id, target_page_id, label, label_key)
         VALUES ('work-a', NULL, 'Shared topic', 'shared topic'),
                ('work-b', NULL, 'shared topic', 'shared topic'),
                ('personal-a', NULL, 'Shared topic', 'shared topic'),
                ('work-a', NULL, 'Lone topic', 'lone topic')",
        (),
    )
    .await
    .unwrap();
    drop(conn);

    for scope in [ReadScope::Global, ReadScope::Space("work".to_string())] {
        for min_count in [1, 2, 3] {
            let rows = db.list_orphan_link_rows_scoped(&scope).await.unwrap();
            assert_eq!(
                MemoryDB::fold_orphan_labels(rows, min_count),
                db.list_orphan_link_labels_scoped(min_count, &scope)
                    .await
                    .unwrap(),
                "rows+fold diverged from the aggregate at {scope:?} min_count={min_count}"
            );
        }
    }
}

#[tokio::test]
async fn a_root_that_fails_to_decode_empties_the_channel() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc("root-probe-source", "work")])
        .await
        .unwrap();
    let embedding = db.get_or_compute_embedding("root probe").unwrap();
    for (id, level, bucket) in [("root", 1, None), ("bucket", 0, Some("work"))] {
        db.insert_summary_node(
            id,
            level,
            bucket,
            "Summary",
            "root probe",
            &embedding,
            1,
            1,
            &["root-probe-source".to_string()],
        )
        .await
        .unwrap();
    }

    let scope = ReadScope::Space("work".to_string());
    let healthy = db
        .search_summary_nodes_scoped("root probe", 10, &scope)
        .await
        .unwrap();
    assert!(
        healthy.iter().any(|n| n.id == "root"),
        "control: the root must be returned"
    );
    assert!(
        healthy.iter().any(|n| n.id == "bucket"),
        "control: the bucket must be returned"
    );

    // Rebuild summary_nodes without the generated_at NOT NULL constraint and
    // null out only the root row. The root query still succeeds and the
    // bucket row still decodes, so an empty result can only come from the
    // root-decode failure emptying the whole channel — a whole-table
    // breakage would be a false positive (the bucket arms swallow their own
    // query errors and would go empty for the wrong reason).
    db.test_secondary_session()
        .unwrap()
        .execute_batch(
            "ALTER TABLE summary_nodes RENAME TO summary_nodes_orig;
             CREATE TABLE summary_nodes (
                 id TEXT PRIMARY KEY,
                 level INTEGER NOT NULL,
                 bucket_key TEXT,
                 title TEXT NOT NULL,
                 body TEXT NOT NULL,
                 embedding F32_BLOB(768),
                 source_count INTEGER NOT NULL DEFAULT 0,
                 generated_at INTEGER,
                 status TEXT NOT NULL DEFAULT 'active'
             );
             INSERT INTO summary_nodes SELECT * FROM summary_nodes_orig;
             UPDATE summary_nodes SET generated_at = NULL WHERE level = 1;",
        )
        .await
        .unwrap();

    let degraded = db
        .search_summary_nodes_scoped("root probe", 10, &scope)
        .await
        .unwrap();
    assert!(
        degraded.is_empty(),
        "an undecodable root must empty the whole channel, not error and not degrade to buckets"
    );
}

/// PR A ruling 5: every search arm reads the review lock, so a locked page
/// comes back with `review_required = true` from the global and the scoped
/// search. The vector arm also still decodes its distance from the shifted
/// column (a scoped vector decode error would fail the scoped search).
#[tokio::test]
async fn search_reports_the_review_lock_globally_and_scoped() {
    let (db, _tmp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    db.insert_page(
        "locked-search-page",
        "Quasar Nebula Survey",
        Some("Notes on quasar nebula observations"),
        "Quasar nebula observations from the survey telescope",
        None,
        None,
        &["mem-locked-search"],
        &now,
    )
    .await
    .unwrap();
    assert!(db
        .set_page_review_required("locked-search-page", true)
        .await
        .unwrap());

    let global = db.search_pages("quasar nebula", 10, None).await.unwrap();
    let hit = global
        .iter()
        .find(|page| page.id == "locked-search-page")
        .expect("global search finds the locked page");
    assert!(hit.review_required, "global search reports the lock");

    for scope in [ReadScope::Global, ReadScope::Uncategorized] {
        let scoped = db
            .search_pages_scoped("quasar nebula", 10, None, &scope)
            .await
            .unwrap();
        let hit = scoped
            .iter()
            .find(|page| page.id == "locked-search-page")
            .unwrap_or_else(|| panic!("{scope:?} search finds the locked page"));
        assert!(hit.review_required, "{scope:?} search reports the lock");
    }

    let browse = db
        .search_pages_scoped_browse("quasar nebula", 10, None, &ReadScope::Global)
        .await
        .unwrap();
    assert!(browse
        .iter()
        .any(|page| page.id == "locked-search-page" && page.review_required));
}

#[tokio::test]
async fn a_link_resolved_into_another_space_reads_as_an_orphan_to_a_scoped_reader() {
    // `[[Personal/Plan]]` resolves across Spaces whatever the writer's lock.
    // For a reader held to Work it must read like a dangling link, or the
    // orphan feed would tell it which titles exist in Personal.
    let (db, _tmp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    for (id, workspace) in [
        ("work-a", "work"),
        ("work-b", "work"),
        ("personal-plan", "personal"),
    ] {
        db.insert_page_with_kind(
            id,
            id,
            None,
            "orphan scope canary",
            None,
            Some("decision"),
            &[],
            &now,
            "authored",
            "confirmed",
            Some(workspace),
            None,
        )
        .await
        .unwrap();
    }
    // Through the real writer: a resolved link is stored only as a `links`
    // edge, an unresolved one only as a `page_links` row.
    let link = |target: Option<&str>, label: &str| crate::synthesis::wikilinks::Wikilink {
        target_page_id: target.map(str::to_string),
        label: label.to_string(),
    };
    db.replace_page_links(
        "work-a",
        &[
            link(Some("personal-plan"), "Personal/Plan"),
            link(None, "Personal/Nothing"),
            link(Some("work-b"), "work-b"),
        ],
    )
    .await
    .unwrap();

    let keys = |rows: Vec<OrphanLinkRow>| {
        let mut keys: Vec<String> = rows.into_iter().map(|row| row.label_key).collect();
        keys.sort();
        keys
    };
    let work = ReadScope::Space("work".to_string());
    assert_eq!(
        keys(db.list_orphan_link_rows_scoped(&work).await.unwrap()),
        vec!["personal/nothing".to_string(), "personal/plan".to_string()]
    );
    assert_eq!(
        db.list_orphan_link_labels_scoped(1, &work)
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        keys(
            db.list_orphan_link_rows_scoped(&ReadScope::Global)
                .await
                .unwrap()
        ),
        vec!["personal/nothing".to_string()]
    );
}

#[tokio::test]
async fn ux_find_1_pages_containing_text_finds_a_word_inside_chinese_text() {
    let (db, _tmp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    for (id, title, content, workspace) in [
        (
            "kyoto",
            "京都住宿",
            "京都之旅決定住在祇園附近，晚上散步方便。",
            Some("trips"),
        ),
        ("gion", "祇園散步", "晚上散步路線。", Some("trips")),
        (
            "lisbon",
            "Lisbon itinerary",
            "Five nights in Alfama.",
            Some("trips"),
        ),
        ("elsewhere", "祇園筆記", "另一個空間。", Some("work")),
    ] {
        db.insert_page_with_kind(
            id,
            title,
            None,
            content,
            None,
            None,
            &[],
            &now,
            "distilled",
            "confirmed",
            workspace,
            None,
        )
        .await
        .unwrap();
    }
    let ids = |pages: Vec<Page>| pages.into_iter().map(|p| p.id).collect::<Vec<_>>();
    let trips = ReadScope::Space("trips".to_string());
    // Title matches first; another Space's page stays out.
    assert_eq!(
        ids(db.pages_containing_text("祇園", 10, &trips).await.unwrap()),
        vec!["gion", "kyoto"]
    );
    assert_eq!(
        ids(db
            .pages_containing_text("祇園 散步", 10, &trips)
            .await
            .unwrap()),
        vec!["gion", "kyoto"]
    );
    assert_eq!(
        ids(db
            .pages_containing_text("ALFAMA", 10, &trips)
            .await
            .unwrap()),
        vec!["lisbon"]
    );
    assert_eq!(
        db.pages_containing_text("祇園", 10, &ReadScope::Global)
            .await
            .unwrap()
            .len(),
        3
    );
    assert!(db
        .pages_containing_text("  ", 10, &trips)
        .await
        .unwrap()
        .is_empty());
}

/// A natural question almost never has every one of its words on a page.
/// Page search must still let a rare word late on a page count, through the
/// any-word fallback, on both the global and the Space-scoped path.
#[tokio::test]
async fn search_pages_any_word_fallback_lifts_late_rare_word() {
    let (db, _tmp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    let opening = "Release notes and the routine checklist for each week. ".repeat(40);
    for (id, tail) in [
        (
            "with-word",
            "The zirconium ledger lives in the shared drive.",
        ),
        ("without-word", "The archive lives in the shared drive."),
    ] {
        db.insert_page_with_kind(
            id,
            "Weekly release routine",
            None,
            &format!("{opening}\n\n{tail}"),
            None,
            None,
            &[],
            &now,
            "distilled",
            "confirmed",
            Some("work"),
            None,
        )
        .await
        .unwrap();
    }
    // Same vector for both, so only the keyword channel can tell them apart.
    let same = super::MemoryDB::vec_to_sql(&db.get_or_compute_embedding("weekly release").unwrap());
    let conn = db.conn.lock().await;
    conn.execute(
        "UPDATE pages SET embedding = vector32(?1)",
        libsql::params![same],
    )
    .await
    .unwrap();
    drop(conn);

    // Not every word of the question is on either page.
    let question = "where do we keep the zirconium ledger";
    for scope in [ReadScope::Global, ReadScope::Space("work".to_string())] {
        let results = db
            .search_pages_scoped(question, 10, None, &scope)
            .await
            .unwrap();
        let score = |id: &str| {
            results
                .iter()
                .find(|page| page.id == id)
                .map(|page| page.relevance_score)
                .unwrap_or_else(|| panic!("{id} missing for {scope:?}: {results:?}"))
        };
        assert_eq!(results[0].id, "with-word", "{scope:?}");
        assert!(
            score("with-word") > score("without-word") + 0.1,
            "{scope:?}: {} vs {}",
            score("with-word"),
            score("without-word")
        );
    }
}

#[test]
fn fold_orphan_labels_keeps_only_real_topics() {
    let labels = [
        "1",
        "2",
        "3",
        "10",
        "42",
        "2026",
        "P0",
        "Topic Name",
        "vault::/Users/a/2026-03-19-0755-origin.md::0",
        "obsidian::/Users/a/notes/b.md::1",
        "Packing",
        "Kyoto trip",
        "CI/CD",
        "Rust",
        "Zig",
        "Release process",
        "Sleep",
        "Node.js",
        "Next.js",
        "ASP.NET",
        "Socket.IO",
        "S3",
        "EC2",
        "M1",
        "H1",
    ];
    let mut rows = Vec::new();
    for label in labels {
        for page in ["page_a", "page_b"] {
            rows.push(orphan_row(&label.to_lowercase(), label, page));
        }
    }
    let kept: Vec<String> = MemoryDB::fold_orphan_labels(rows, 2)
        .into_iter()
        .map(|(label, _)| label)
        .collect();
    assert_eq!(kept.len(), 15, "{kept:?}");
    for real in [
        "Packing",
        "Kyoto trip",
        "CI/CD",
        "Rust",
        "Zig",
        "Release process",
        "Sleep",
        "Node.js",
        "Next.js",
        "ASP.NET",
        "Socket.IO",
        "S3",
        "EC2",
        "M1",
        "H1",
    ] {
        assert!(kept.iter().any(|k| k == real), "{real} missing");
    }
    for bad in [
        "notes.md",
        "report.pdf",
        "Q4",
        "p12",
        "v2",
        "v1.2.3",
        "0f4c2b7e-9d3a-4c1e-8b5f-2a6d7e8f9a0b",
    ] {
        let rows = vec![orphan_row("k", bad, "a"), orphan_row("k", bad, "b")];
        assert!(MemoryDB::fold_orphan_labels(rows, 2).is_empty(), "{bad}");
    }
}

#[tokio::test]
async fn page_titles_by_id_stays_in_scope_and_skips_entity_and_archived_pages() {
    let (db, _tmp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    for (id, workspace) in [("work-p", Some("work")), ("personal-p", Some("personal"))] {
        db.insert_page_with_kind(
            id,
            id,
            None,
            "body",
            None,
            None,
            &[],
            &now,
            "authored",
            "confirmed",
            workspace,
            None,
        )
        .await
        .unwrap();
    }
    db.test_seed_entity_shadow_page(crate::db::TestEntity::new("ent-1", "Shadow", "concept"))
        .await
        .unwrap();
    let ids: Vec<String> = ["work-p", "personal-p", "ent-1"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let work = db
        .page_titles_by_id(&ids, &ReadScope::Space("work".to_string()))
        .await
        .unwrap();
    assert_eq!(work.keys().collect::<Vec<_>>(), vec!["work-p"], "{work:?}");
    let all = db
        .page_titles_by_id(&ids, &ReadScope::Global)
        .await
        .unwrap();
    assert!(all.contains_key("work-p") && all.contains_key("personal-p"));
    assert!(
        !all.contains_key("ent-1"),
        "entity shadow page leaked: {all:?}"
    );
}
