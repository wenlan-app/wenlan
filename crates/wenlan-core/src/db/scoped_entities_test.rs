// SPDX-License-Identifier: Apache-2.0

use super::tests::test_db;
use crate::read_scope::ReadScope;
use crate::sources::RawDocument;
use crate::WenlanError;
use std::collections::HashMap;

fn memory_doc(source_id: &str, space: &str) -> RawDocument {
    RawDocument {
        source: "memory".to_string(),
        source_id: source_id.to_string(),
        title: source_id.to_string(),
        summary: None,
        content: "linked graph memory".to_string(),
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

#[tokio::test]
async fn search_entities_scopes_before_vector_limit() {
    let (db, _tmp) = test_db().await;
    let work_id = db
        .store_entity("Work entity", "project", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    let mut personal_ids = Vec::new();
    for index in 0..8 {
        personal_ids.push(
            db.store_entity(
                &format!("Personal entity {index}"),
                "project",
                Some("personal"),
                None,
                Some(0.9),
            )
            .await
            .unwrap(),
        );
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
    // G6: entity ANN ranks off the shadow page's embedding (PR 2c sub-step 1),
    // and migration 123 dropped `entities`, so the page IS the vector.
    const SET_SHADOW_EMBEDDING: &str = "UPDATE pages SET embedding = vector32(?1) \
         WHERE kind = 'entity' \
           AND id = (SELECT page_id FROM entity_page_map WHERE entity_id = ?2)";
    conn.execute(
        SET_SHADOW_EMBEDDING,
        libsql::params![opposite, work_id.clone()],
    )
    .await
    .unwrap();
    for id in personal_ids {
        conn.execute(SET_SHADOW_EMBEDDING, libsql::params![exact.clone(), id])
            .await
            .unwrap();
    }
    drop(conn);

    let results = db
        .search_entities_by_vector_scoped("quasar nebula", 1, &ReadScope::Space("work".to_string()))
        .await
        .unwrap();

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].entity.id, work_id);
}

#[tokio::test]
async fn graph_memory_fetch_excludes_cross_scope_rows() {
    let (db, _tmp) = test_db().await;
    let entity_id = db
        .create_entity("Shared topic", "topic", Some("work"))
        .await
        .unwrap();
    db.upsert_documents(vec![
        memory_doc("work-memory", "work"),
        memory_doc("personal-memory", "personal"),
    ])
    .await
    .unwrap();
    for source_id in ["work-memory", "personal-memory"] {
        db.link_memory_entities(source_id, &[entity_id.as_str()])
            .await
            .unwrap();
    }

    let results = db
        .get_memories_for_entities_scoped(
            std::slice::from_ref(&entity_id),
            10,
            &ReadScope::Space("work".to_string()),
        )
        .await
        .unwrap();

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].source_id, "work-memory");
}

#[tokio::test]
async fn graph_memory_fetch_excludes_held_points() {
    let (db, _tmp) = test_db().await;
    let entity_id = db
        .create_entity("Held topic", "topic", Some("work"))
        .await
        .unwrap();
    db.upsert_documents(vec![memory_doc("held-memory", "work")])
        .await
        .unwrap();
    db.link_memory_entities("held-memory", &[entity_id.as_str()])
        .await
        .unwrap();
    db.hold_memory("held-memory", "contradicted", 100)
        .await
        .unwrap();
    assert!(db
        .get_memories_for_entities(std::slice::from_ref(&entity_id), 10)
        .await
        .unwrap()
        .is_empty());
    assert!(db
        .get_memories_for_entities_scoped(&[entity_id], 10, &ReadScope::Space("work".into()))
        .await
        .unwrap()
        .is_empty());
}

/// The vector auto-linker, batch linker, reweave and `link-entity` write only
/// `memories.entity_id` (never a `memory_entities` row); the graph readers
/// must still surface such a link (read-side union over both stores).
#[tokio::test]
async fn graph_readers_include_memories_linked_only_via_entity_id() {
    let (db, _tmp) = test_db().await;
    let entity_id = db
        .create_entity("Auto linked topic", "topic", Some("work"))
        .await
        .unwrap();
    db.upsert_documents(vec![memory_doc("auto-linked-memory", "work")])
        .await
        .unwrap();
    let updated = db
        .update_memory_entity_id("auto-linked-memory", &entity_id)
        .await
        .unwrap();
    assert_eq!(updated, 1);

    for scope in [ReadScope::Space("work".to_string()), ReadScope::Global] {
        let graph = db.get_knowledge_graph_scoped(&scope).await.unwrap();
        assert!(
            graph
                .memory_links
                .iter()
                .any(|link| link.memory_id == "auto-linked-memory" && link.entity_id == entity_id),
            "{scope:?}: memory link written only via memories.entity_id must be visible"
        );
        assert!(graph
            .memories
            .iter()
            .any(|memory| memory.source_id == "auto-linked-memory"));

        let results = db
            .get_memories_for_entities_scoped(std::slice::from_ref(&entity_id), 10, &scope)
            .await
            .unwrap();
        assert_eq!(results.len(), 1, "{scope:?}");
        assert_eq!(results[0].source_id, "auto-linked-memory");
    }

    // A memory linked in both stores is still reported once.
    db.link_memory_entities("auto-linked-memory", &[entity_id.as_str()])
        .await
        .unwrap();
    let graph = db
        .get_knowledge_graph_scoped(&ReadScope::Space("work".to_string()))
        .await
        .unwrap();
    assert_eq!(
        graph
            .memory_links
            .iter()
            .filter(|link| link.memory_id == "auto-linked-memory")
            .count(),
        1
    );

    // Unknown memory: no row updated.
    let missing = db
        .update_memory_entity_id("no-such-memory", &entity_id)
        .await
        .unwrap();
    assert_eq!(missing, 0);
}

#[tokio::test]
async fn selected_khop_keeps_in_scope_neighbor_and_drops_cross_scope_endpoint() {
    let (db, _tmp) = test_db().await;
    let seed = db
        .store_entity("Work seed", "topic", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    let work_neighbor = db
        .store_entity("Work neighbor", "topic", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    let personal_neighbor = db
        .store_entity(
            "Personal neighbor",
            "topic",
            Some("personal"),
            None,
            Some(0.9),
        )
        .await
        .unwrap();
    db.create_relation(&seed, &work_neighbor, "related_to", None, None, None, None)
        .await
        .unwrap();
    db.create_relation(
        &seed,
        &personal_neighbor,
        "related_to",
        None,
        None,
        None,
        None,
    )
    .await
    .unwrap();

    let expanded = db
        .expand_entities_khop_scoped(
            std::slice::from_ref(&seed),
            1,
            64,
            &ReadScope::Space("work".to_string()),
        )
        .await
        .unwrap();

    assert!(expanded.contains(&seed));
    assert!(expanded.contains(&work_neighbor));
    assert!(!expanded.contains(&personal_neighbor));
}

#[tokio::test]
async fn selected_graph_stream_keeps_positive_and_drops_cross_scope_memory() {
    let (db, _tmp) = test_db().await;
    let work_entity = db
        .store_entity("Scoped graph topic", "topic", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    let personal_entity = db
        .store_entity(
            "Scoped graph topic",
            "topic",
            Some("personal"),
            None,
            Some(0.9),
        )
        .await
        .unwrap();
    db.upsert_documents(vec![
        memory_doc("work-graph-memory", "work"),
        memory_doc("personal-graph-memory", "personal"),
    ])
    .await
    .unwrap();
    db.link_memory_entities("work-graph-memory", &[work_entity.as_str()])
        .await
        .unwrap();
    db.link_memory_entities("personal-graph-memory", &[personal_entity.as_str()])
        .await
        .unwrap();

    let results = temp_env::async_with_vars(
        [
            ("WENLAN_GRAPH_MEMORY_STREAM", Some("1")),
            ("WENLAN_GRAPH_SURFACE_NEW", Some("1")),
        ],
        async {
            db.augment_with_graph_gated(
                "Scoped graph topic",
                Vec::new(),
                10,
                true,
                &ReadScope::Space("work".to_string()),
            )
            .await
            .unwrap()
        },
    )
    .await;

    assert!(results
        .iter()
        .any(|row| row.source_id == "work-graph-memory"));
    assert!(results
        .iter()
        .all(|row| row.source_id != "personal-graph-memory"));
}

#[tokio::test]
async fn selected_episode_channel_keeps_only_matching_scope() {
    let (db, _tmp) = test_db().await;
    let mut work = memory_doc("work-episode", "work");
    work.source = "episode".to_string();
    let mut personal = memory_doc("personal-episode", "personal");
    personal.source = "episode".to_string();
    db.upsert_documents(vec![work, personal]).await.unwrap();

    let results = db
        .search_episodes_scoped(
            "linked graph memory",
            10,
            &ReadScope::Space("work".to_string()),
        )
        .await
        .unwrap();

    assert!(results.iter().any(|row| row.source_id == "work-episode"));
    assert!(results
        .iter()
        .all(|row| row.source_id != "personal-episode"));
}

#[tokio::test]
async fn selected_fact_channel_rehydrates_only_matching_scope() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![
        memory_doc("work-fact-parent", "work"),
        memory_doc("personal-fact-parent", "personal"),
    ])
    .await
    .unwrap();
    let embedding = db.get_or_compute_embedding("fact child query").unwrap();
    let vector = super::MemoryDB::vec_to_sql(&embedding);
    let conn = db.conn.lock().await;
    for (id, parent_id) in [
        ("work-child", "work-fact-parent"),
        ("personal-child", "personal-fact-parent"),
    ] {
        conn.execute(
            "INSERT INTO child_vectors (id, parent_kind, parent_id, field, content, embedding) \
             VALUES (?1, 'memory', ?2, 'fact', 'child fact', vector32(?3))",
            libsql::params![id, parent_id, vector.clone()],
        )
        .await
        .unwrap();
    }
    drop(conn);

    let results = db
        .search_facts_channel(
            "fact child query",
            10,
            &ReadScope::Space("work".to_string()),
        )
        .await
        .unwrap();

    assert!(results
        .iter()
        .any(|row| row.source_id == "work-fact-parent"));
    assert!(results
        .iter()
        .all(|row| row.source_id != "personal-fact-parent"));
}

#[tokio::test]
async fn list_entities_scoped_distinguishes_null_from_literal_uncategorized() {
    let (db, _tmp) = test_db().await;
    let work = db
        .store_entity("Scoped list work", "topic", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    let personal = db
        .store_entity(
            "Scoped list personal",
            "topic",
            Some("personal"),
            None,
            Some(0.9),
        )
        .await
        .unwrap();
    let null = db
        .store_entity("Scoped list null", "topic", None, None, Some(0.9))
        .await
        .unwrap();
    let literal = db
        .store_entity(
            "Scoped list literal",
            "topic",
            Some("uncategorized"),
            None,
            Some(0.9),
        )
        .await
        .unwrap();

    let work_rows = db
        .list_entities_scoped(None, &ReadScope::Space("work".to_string()))
        .await
        .unwrap();
    assert_eq!(
        work_rows
            .iter()
            .map(|entity| entity.id.as_str())
            .collect::<Vec<_>>(),
        vec![work.as_str()]
    );
    let null_rows = db
        .list_entities_scoped(None, &ReadScope::Uncategorized)
        .await
        .unwrap();
    assert_eq!(
        null_rows
            .iter()
            .map(|entity| entity.id.as_str())
            .collect::<Vec<_>>(),
        vec![null.as_str()]
    );
    let global = db
        .list_entities_scoped(None, &ReadScope::Global)
        .await
        .unwrap();
    let global_ids = global
        .iter()
        .map(|entity| entity.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    for id in [&work, &personal, &null, &literal] {
        assert!(global_ids.contains(id.as_str()));
    }
}

#[tokio::test]
async fn get_entity_detail_scoped_requires_matching_relation_endpoints() {
    let (db, _tmp) = test_db().await;
    let work = db
        .store_entity("Detail work", "topic", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    let work_peer = db
        .store_entity("Detail work peer", "topic", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    let personal = db
        .store_entity(
            "Detail personal",
            "topic",
            Some("personal"),
            None,
            Some(0.9),
        )
        .await
        .unwrap();
    db.upsert_documents(vec![memory_doc("relation-source", "work")])
        .await
        .unwrap();
    let source = Some("relation-source");
    db.create_relation(&work, &work_peer, "related_to", None, None, None, source)
        .await
        .unwrap();
    db.create_relation(&work, &personal, "related_to", None, None, None, source)
        .await
        .unwrap();
    // G6 Stage 1.2 Trap 2: the reader's relation `id` is now the active
    // edge's edge_id, not create_relation's relations-row uuid return value.
    let visible = crate::provenance::compute_edge_id(
        "relates",
        "entity",
        &work,
        "entity",
        &work_peer,
        "related_to",
    );
    let hidden = crate::provenance::compute_edge_id(
        "relates",
        "entity",
        &work,
        "entity",
        &personal,
        "related_to",
    );

    let detail = db
        .get_entity_detail_scoped(&work, &ReadScope::Space("work".to_string()))
        .await
        .unwrap();
    assert!(detail
        .relations
        .iter()
        .any(|relation| relation.id == visible));
    assert!(detail
        .relations
        .iter()
        .all(|relation| relation.id != hidden));
    assert!(matches!(
        db.get_entity_detail_scoped(&personal, &ReadScope::Space("work".to_string()))
            .await,
        Err(crate::WenlanError::NotFound(message)) if message == "entity not found"
    ));
}

// ===== M3 PR-2 stage c: `scoped_entities` vanguard flip =====
//
// Differential-oracle coverage for the six scoped fns' per-call gate: seed
// a DB, run a fn with the "scoped_entities" consumer OFF (legacy
// `entities`), flip it ON under a clean, current parity watermark
// (`reconcile_entity_page_parity`), run again, and assert the two outputs
// are byte-identical. None of `Entity`/`EntityDetail`/`RelationWithEntity`/
// `SearchResult` derive `PartialEq`
// (they are `wenlan-types` wire types stage c must not touch), so `Debug`
// string equality stands in for full struct equality -- it is exact and
// order-sensitive the same way `assert_eq!` would be. One shared
// gate-closure test (not per-fn) proves a shadow corrupted after the proof
// re-reconciles dirty and the reader transparently falls back to legacy --
// stage b's mirror-image coverage of the same cutover-lever predicate,
// `entity_reader_gate_blocked_by_nonzero_drift`, retired with the gate
// itself in G6 Stage 2 PR 2a (see the retirement note at
// `main_tests.rs:44591`).

/// Seed entities covering the edge shapes the hybrid read must reproduce:
/// a named space + NULL space, confirmed + unconfirmed, and an entity with
/// an added (non-self) alias. Returns (work_id, work_peer_id,
/// uncategorized_id); `work` is confirmed and aliased, `work_peer` and
/// `uncategorized` are not.
async fn stage_c_seed_entities(db: &super::MemoryDB) -> (String, String, String) {
    let work = db
        .store_entity(
            "Stage C Work",
            "person",
            Some("stage_c_work"),
            None,
            Some(0.8),
        )
        .await
        .unwrap();
    db.confirm_entity(&work, true).await.unwrap();
    db.add_entity_alias("stage c nickname", &work, "test")
        .await
        .unwrap();
    let work_peer = db
        .store_entity(
            "Stage C Work Peer",
            "project",
            Some("stage_c_work"),
            None,
            None,
        )
        .await
        .unwrap();
    let uncategorized = db
        .store_entity("Stage C Unfiled", "person", None, None, Some(0.4))
        .await
        .unwrap();
    (work, work_peer, uncategorized)
}

// G6 Stage 1.5b Part 3: the `stage_c_enable_cutover_clean` helper that used
// to flip the "scoped_entities" consumer before a differential read (proving
// the gate actually opened) has no callers left -- every gated hybrid in
// this file collapsed onto an unconditional hard cutover (spec item 9), so
// there is no more gate to flip in a test. Removed rather than left dead:
// this was a test-local helper, so it carried no Stage 2 retirement
// obligation of its own -- the production `reader_uses_entity_pages`/
// `SCOPED_ENTITIES_CONSUMER` surface it used to flip has since been
// deleted outright in G6 Stage 2 PR 2a, completing that retirement.

// G6 Stage 1.5b Part 3: `list_entities_scoped`/`get_entity_detail_scoped`
// collapsed onto an unconditional hard cutover (spec item 9) -- there is no
// more legacy/hybrid branch for these two fns to differ across, so the
// former `*_hybrid_matches_legacy` A/B tests (which called each fn once
// before and once after flipping the now-deleted gate check) retired as
// vacuous: both calls run the identical code path. Coverage that these
// readers produce correct results lives on in
// `list_entities_scoped_distinguishes_null_from_literal_uncategorized` and
// `get_entity_detail_scoped_requires_matching_relation_endpoints`; coverage
// that they read the shadow page rather than legacy `entities` lives on in
// `list_entities_scoped_reads_shadow_page_directly` and
// `get_entity_detail_scoped_reads_shadow_page_directly` below.

/// G6 Stage 1.2 (relations-readers migration,
/// docs/plans/2026-08-05-g6-stage12-relations-readers-spec.md): the scoped
/// variant must read the same `relates` edge fields as its unscoped
/// counterpart -- edge_id as `id`, entity names via the join.
#[tokio::test]
async fn get_entity_detail_scoped_reads_edges() {
    let (db, _tmp) = test_db().await;
    let scope = ReadScope::Space("g6_scoped_space_a".to_string());
    let alice = db
        .create_entity("G6 Scoped Alice", "person", Some("g6_scoped_space_a"))
        .await
        .unwrap();
    let wenlan = db
        .create_entity("G6 Scoped Wenlan", "project", Some("g6_scoped_space_a"))
        .await
        .unwrap();
    db.upsert_documents(vec![memory_doc("relation-source", "g6_scoped_space_a")])
        .await
        .unwrap();
    db.create_relation(
        &alice,
        &wenlan,
        "works_on",
        Some("claude"),
        Some(0.9),
        Some("seen"),
        Some("relation-source"),
    )
    .await
    .unwrap();

    let expected_edge_id = crate::provenance::compute_edge_id(
        "relates", "entity", &alice, "entity", &wenlan, "works_on",
    );

    let detail = db.get_entity_detail_scoped(&alice, &scope).await.unwrap();
    assert_eq!(detail.relations.len(), 1);
    assert_eq!(
        detail.relations[0].id, expected_edge_id,
        "scoped detail relation id must be the active edge's edge_id"
    );
    assert_eq!(detail.relations[0].entity_name, "G6 Scoped Wenlan");
}

// G6 Stage 1.5b Part 3: `search_entities_by_vector_scoped`'s hydration
// overlay collapsed onto an unconditional run (spec item 9) -- there is no
// more legacy/hybrid branch for it to differ across, so the former
// `*_hybrid_matches_legacy` A/B test (which called the fn once before and
// once after flipping the now-deleted gate check) retired as vacuous: both
// calls run the identical code path. Coverage that the overlay reads the
// shadow page rather than legacy `entities` lives on in
// `search_entities_by_vector_scoped_reads_shadow_page_directly` above.

// G6 Stage 1.5b Part 3: the former "THE gate-closure test (one, not per-fn)"
// used `list_entities_scoped` as its representative fn -- that fn collapsed
// onto an unconditional hard cutover (spec item 9) and no longer falls back
// to legacy on drift, so it can no longer stand in for the gate-closure
// contract. The underlying `reader_uses_entity_pages` predicate and its
// `entity_reader_gate_blocked_by_nonzero_drift` coverage both retired
// outright in G6 Stage 2 PR 2a (see the retirement note at
// `main_tests.rs:44591`) -- there is no gate left for any
// scoped_entities.rs consumer to fall back through.

async fn stage_c_query_plan_detail(conn: &libsql::Connection, sql: &str) -> String {
    let mut rows = conn
        .query(&format!("EXPLAIN QUERY PLAN {sql}"), ())
        .await
        .unwrap();
    let mut details = Vec::new();
    while let Some(row) = rows.next().await.unwrap() {
        let detail: String = row.get(3).unwrap_or_default();
        details.push(detail);
    }
    details.join(" | ")
}

/// `list_entities_scoped`'s query must reach the shadow page through the
/// `entity_page_map` UNIQUE index / pages PK, never a bare `SCAN pages`.
#[tokio::test]
async fn list_entities_scoped_flipped_query_uses_index_not_pages_scan() {
    let (db, _tmp) = test_db().await;
    stage_c_seed_entities(&db).await;

    let conn = db.conn.lock().await;
    // Mirrors exactly the SELECT `list_entities_scoped` builds (G6 Stage
    // 1.5b Part 3: unconditional hard cutover, Space scope, no
    // entity_type filter).
    let plan = stage_c_query_plan_detail(
        &conn,
        "SELECT epm.entity_id, p.title, p.entity_type, p.space, p.source_agent, p.confidence, \
                p.entity_confirmed, p.entity_created_at, p.entity_updated_at \
         FROM entity_page_map epm \
         JOIN pages p ON p.id = epm.page_id \
         WHERE p.kind = 'entity' AND p.status = 'active' AND p.space = 'stage_c_work' \
         ORDER BY p.entity_updated_at DESC, epm.entity_id ASC",
    )
    .await;

    for line in plan.split(" | ") {
        let upper = line.to_uppercase();
        if upper.contains(" P ") || upper.contains("PAGES") {
            assert!(
                upper.contains("USING"),
                "pages access must use the entity_page_map UNIQUE index or \
                 the pages PK, not a bare scan: {line} (full plan: {plan})"
            );
        }
    }
    assert!(
        plan.to_uppercase().contains("USING"),
        "the flipped query must use at least one index: {plan}"
    );
}

// ===== M3 PR-2 stage f: tie-safe flipped reads (Sol review fix 3+4) =====
//
// G6 Stage 1.5b Part 3: `search_entities_by_vector_scoped` collapsed onto
// an unconditional hard cutover (spec item 9), so the
// `*_tie_heavy_selection_matches_legacy` A/B tests that used to live here
// (proving the tied LIMIT boundary lands the same row set/order OFF vs ON)
// retired as vacuous for the same reason as the `*_hybrid_matches_legacy`
// tests above: there is only one code path left to run, twice, against
// itself. The fn's `ORDER BY` clause did not change in this migration
// (still an untiebroken `DESC LIMIT`), so no stability coverage was lost --
// SQLite's own tie-break determinism for a fixed query plan is not a G6
// concern.

/// Positive control (G6 Stage 1.5b Part 3): mutating a shadow page's title
/// directly (without touching `entities`) must be visible through
/// `list_entities_scoped`, proving the unconditional hard cutover reads the
/// mirror -- not legacy `entities.name` -- since there is no flip left to
/// stamp a watermark under.
#[tokio::test]
async fn list_entities_scoped_reads_shadow_page_directly() {
    let (db, _tmp) = test_db().await;
    let entity_id = db
        .store_entity(
            "Stage F List Live",
            "person",
            Some("stage_f_list_live"),
            None,
            Some(0.5),
        )
        .await
        .unwrap();
    let scope = ReadScope::Space("stage_f_list_live".to_string());

    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE pages SET title = 'Mutated List Title' \
             WHERE id = (SELECT page_id FROM entity_page_map WHERE entity_id = ?1)",
            libsql::params![entity_id.clone()],
        )
        .await
        .unwrap();
    }

    let entities = db.list_entities_scoped(None, &scope).await.unwrap();
    assert_eq!(entities.len(), 1);
    assert_eq!(
        entities[0].name, "Mutated List Title",
        "list_entities_scoped must read the shadow page's title, not legacy entities.name"
    );
}

/// Positive control for the other migrated fn: same pattern as above, for
/// `get_entity_detail_scoped`'s primary entity row.
#[tokio::test]
async fn get_entity_detail_scoped_reads_shadow_page_directly() {
    let (db, _tmp) = test_db().await;
    let entity_id = db
        .store_entity(
            "Stage F Detail Live",
            "person",
            Some("stage_f_detail_live"),
            None,
            Some(0.5),
        )
        .await
        .unwrap();
    let scope = ReadScope::Space("stage_f_detail_live".to_string());

    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE pages SET title = 'Mutated Detail Title' \
             WHERE id = (SELECT page_id FROM entity_page_map WHERE entity_id = ?1)",
            libsql::params![entity_id.clone()],
        )
        .await
        .unwrap();
    }

    let detail = db
        .get_entity_detail_scoped(&entity_id, &scope)
        .await
        .unwrap();
    assert_eq!(
        detail.entity.name, "Mutated Detail Title",
        "get_entity_detail_scoped must read the shadow page's title, not legacy entities.name"
    );
}

/// Positive control: proves the hydration overlay reads live shadow state
/// for every mirrored field (name/entity_type/confidence/confirmed)
/// unconditionally (G6 Stage 1.5b Part 3 collapsed the gate this overlay
/// used to sit behind -- spec item 9).
#[tokio::test]
async fn search_entities_by_vector_scoped_reads_shadow_page_directly() {
    let (db, _tmp) = test_db().await;
    let entity_id = db
        .store_entity(
            "Stage F Vector Live",
            "project",
            Some("stage_f_vector_live"),
            None,
            Some(0.5),
        )
        .await
        .unwrap();
    let scope = ReadScope::Space("stage_f_vector_live".to_string());

    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE pages SET title = 'Mutated Vector Title', entity_type = 'organization', \
                    confidence = 0.75, entity_confirmed = 1 \
             WHERE id = (SELECT page_id FROM entity_page_map WHERE entity_id = ?1)",
            libsql::params![entity_id.clone()],
        )
        .await
        .unwrap();
    }

    let results = db
        .search_entities_by_vector_scoped("stage f vector live query", 5, &scope)
        .await
        .unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].entity.name, "Mutated Vector Title");
    assert_eq!(results[0].entity.entity_type, "organization");
    assert_eq!(results[0].entity.confidence, Some(0.75));
    assert!(results[0].entity.confirmed);
}

#[tokio::test]
async fn change_entity_type_in_scope_updates_only_the_live_type_and_filter_projection() {
    let (db, _tmp) = test_db().await;
    let entity_id = db
        .store_entity("Mira Chen", "concept", Some("work"), None, Some(0.8))
        .await
        .unwrap();
    let peer_id = db
        .store_entity("Design project", "project", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    db.add_observation(
        &entity_id,
        "Prefers concise design reviews",
        None,
        Some(0.9),
    )
    .await
    .unwrap();
    db.upsert_documents(vec![memory_doc("type-change-memory", "work")])
        .await
        .unwrap();
    let source = Some("type-change-memory");
    db.create_relation(&entity_id, &peer_id, "related_to", None, None, None, source)
        .await
        .unwrap();
    db.link_memory_entities("type-change-memory", &[&entity_id])
        .await
        .unwrap();
    // A limited caller reads only facts learnt from its own Space's memories.
    db.conn
        .lock()
        .await
        .execute(
            "UPDATE observations SET source_memory_id = 'type-change-memory'
              WHERE entity_id = ?1",
            libsql::params![entity_id.clone()],
        )
        .await
        .unwrap();
    db.confirm_entity(&entity_id, true).await.unwrap();

    let scope = ReadScope::Space("work".to_string());
    let before = db
        .get_entity_detail_scoped(&entity_id, &scope)
        .await
        .unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE pages SET last_modified = '2001-01-01T00:00:00Z'
             WHERE id = (SELECT page_id FROM entity_page_map WHERE entity_id = ?1)",
            libsql::params![entity_id.clone()],
        )
        .await
        .unwrap();
    }

    db.change_entity_type_in_scope(&scope, &entity_id, "Person")
        .await
        .unwrap();

    let after = db
        .get_entity_detail_scoped(&entity_id, &scope)
        .await
        .unwrap();
    assert_eq!(after.entity.entity_type, "person");
    assert_eq!(after.entity.name, before.entity.name);
    assert_eq!(after.entity.confirmed, before.entity.confirmed);
    assert_eq!(after.entity.status, before.entity.status);
    assert_eq!(after.entity.updated_at, before.entity.updated_at);
    assert_eq!(after.observations.len(), before.observations.len());
    assert_eq!(
        after.observations[0].content,
        before.observations[0].content
    );
    assert_eq!(after.relations.len(), before.relations.len());
    assert_eq!(after.relations[0].entity_id, before.relations[0].entity_id);
    assert_eq!(after.entity.memory_count, 1);

    let old_type = db
        .list_entities_scoped(Some("concept"), &scope)
        .await
        .unwrap();
    assert!(!old_type.iter().any(|entity| entity.id == entity_id));
    let new_type = db
        .list_entities_scoped(Some("person"), &scope)
        .await
        .unwrap();
    assert!(new_type.iter().any(|entity| entity.id == entity_id));

    let conn = db.conn.lock().await;
    let mut rows = conn
        .query(
            "SELECT last_modified FROM pages
             WHERE id = (SELECT page_id FROM entity_page_map WHERE entity_id = ?1)",
            libsql::params![entity_id],
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().expect("entity shadow page");
    assert_ne!(row.get::<String>(0).unwrap(), "2001-01-01T00:00:00Z");
}

#[tokio::test]
async fn change_entity_type_in_scope_rejects_noncanonical_after_normalization() {
    let (db, _tmp) = test_db().await;
    let entity_id = db
        .store_entity("Type candidate", "concept", Some("work"), None, Some(0.8))
        .await
        .unwrap();
    let scope = ReadScope::Space("work".to_string());
    let before = db
        .get_entity_detail_scoped(&entity_id, &scope)
        .await
        .unwrap();

    let normalized_legacy_alias = db
        .change_entity_type_in_scope(&scope, &entity_id, "event")
        .await;
    assert!(normalized_legacy_alias.is_ok());
    assert_eq!(
        db.get_entity_detail_scoped(&entity_id, &scope)
            .await
            .unwrap()
            .entity
            .entity_type,
        "concept",
        "legacy event alias normalizes to its existing canonical type"
    );

    let before_invalid = db
        .get_entity_detail_scoped(&entity_id, &scope)
        .await
        .unwrap();
    let invalid = db
        .change_entity_type_in_scope(&scope, &entity_id, "custom-unregistered-type")
        .await;
    assert!(matches!(invalid, Err(WenlanError::Validation(_))));
    let after_invalid = db
        .get_entity_detail_scoped(&entity_id, &scope)
        .await
        .unwrap();
    assert_eq!(
        after_invalid.entity.entity_type,
        before_invalid.entity.entity_type
    );
    assert_eq!(after_invalid.entity.status, before.entity.status);

    // A canonical promoted later by vocabulary review is still outside this
    // control's fixed built-in options and must not become an editable type.
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "INSERT INTO entity_type_vocabulary (canonical, aliases, category, count)
             VALUES ('custom-reviewed-type', '[]', 'general', 1)",
            (),
        )
        .await
        .unwrap();
    }
    let custom = db
        .change_entity_type_in_scope(&scope, &entity_id, "custom-reviewed-type")
        .await;
    assert!(matches!(custom, Err(WenlanError::Validation(_))));
    assert_eq!(
        db.get_entity_detail_scoped(&entity_id, &scope)
            .await
            .unwrap()
            .entity
            .entity_type,
        before_invalid.entity.entity_type
    );
}

#[tokio::test]
async fn change_entity_type_in_scope_rejects_missing_out_of_scope_and_archived_entities() {
    let (db, _tmp) = test_db().await;
    let work_id = db
        .store_entity("Work topic", "concept", Some("work"), None, Some(0.8))
        .await
        .unwrap();
    let personal_id = db
        .store_entity(
            "Personal topic",
            "concept",
            Some("personal"),
            None,
            Some(0.8),
        )
        .await
        .unwrap();
    let scope = ReadScope::Space("work".to_string());

    assert!(matches!(
        db.change_entity_type_in_scope(&scope, "missing-entity", "person")
            .await,
        Err(WenlanError::NotFound(_))
    ));
    assert!(matches!(
        db.change_entity_type_in_scope(&scope, &personal_id, "person")
            .await,
        Err(WenlanError::NotFound(_))
    ));

    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE pages SET status = 'archived'
             WHERE id = (SELECT page_id FROM entity_page_map WHERE entity_id = ?1)",
            libsql::params![work_id.clone()],
        )
        .await
        .unwrap();
    }
    assert!(matches!(
        db.change_entity_type_in_scope(&scope, &work_id, "person")
            .await,
        Err(WenlanError::NotFound(_))
    ));
    let archived = db
        .get_entity_detail(&work_id)
        .await
        .expect("archived entity remains readable for assertion");
    assert_eq!(archived.entity.entity_type, "concept");
    assert_eq!(archived.entity.status, wenlan_types::EntityStatus::Archived);
}

#[tokio::test]
async fn change_entity_type_in_scope_rolls_back_a_failed_page_write() {
    let (db, _tmp) = test_db().await;
    let entity_id = db
        .store_entity(
            "Trigger protected",
            "concept",
            Some("work"),
            None,
            Some(0.8),
        )
        .await
        .unwrap();
    let scope = ReadScope::Space("work".to_string());
    {
        let conn = db.conn.lock().await;
        conn.execute_batch(
            "CREATE TRIGGER reject_entity_type_change
             BEFORE UPDATE OF entity_type ON pages
             WHEN OLD.kind = 'entity'
             BEGIN SELECT RAISE(ABORT, 'rejected entity type'); END;",
        )
        .await
        .unwrap();
    }

    assert!(db
        .change_entity_type_in_scope(&scope, &entity_id, "person")
        .await
        .is_err());
    let detail = db.get_entity_detail(&entity_id).await.unwrap();
    assert_eq!(detail.entity.entity_type, "concept");
    let conn = db.conn.lock().await;
    assert!(
        conn.is_autocommit(),
        "a failed update must roll back its transaction"
    );
}

/// The bulk Graph-view read: one request must return the scope's whole graph.
/// Seeded shape — 3 in-scope entities, 2 in-scope relations plus one whose
/// far endpoint sits in another space, 2 linked memories (one of them linked
/// to two entities) plus one in-scope memory with no link at all.
#[tokio::test]
async fn get_knowledge_graph_scoped_returns_whole_scope_and_drops_out_of_scope_rows() {
    let (db, _tmp) = test_db().await;
    let work_a = db
        .store_entity("Graph work A", "topic", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    let work_b = db
        .store_entity("Graph work B", "topic", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    let work_c = db
        .store_entity("Graph work C", "topic", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    let personal = db
        .store_entity("Graph personal", "topic", Some("personal"), None, Some(0.9))
        .await
        .unwrap();

    db.upsert_documents(vec![
        memory_doc("graph-memory-unlinked", "work"),
        memory_doc("graph-memory-personal", "personal"),
    ])
    .await
    .unwrap();
    let source = Some("graph-memory-unlinked");
    db.create_relation(&work_a, &work_b, "related_to", None, None, None, source)
        .await
        .unwrap();
    db.create_relation(&work_b, &work_c, "related_to", None, None, None, source)
        .await
        .unwrap();
    // Far endpoint is in another space: scoping must drop this relation
    // entirely rather than surfacing a dangling endpoint.
    db.create_relation(&work_a, &personal, "related_to", None, None, None, source)
        .await
        .unwrap();

    db.upsert_documents(vec![
        memory_doc("graph-memory-linked-two", "work"),
        memory_doc("graph-memory-linked-one", "work"),
    ])
    .await
    .unwrap();
    // Between two topics of this Space, but learnt from another Space's memory
    // or from nobody knows where: for a caller with no limit only.
    for (from, to, source) in [
        (&work_a, &work_c, Some("graph-memory-personal")),
        (&work_c, &work_a, None),
    ] {
        db.create_relation(from, to, "related_to", None, None, None, source)
            .await
            .unwrap();
    }
    let everything = db
        .get_knowledge_graph_scoped(&ReadScope::Global)
        .await
        .unwrap();
    assert_eq!(everything.relations.len(), 5);
    for (scope, seen) in [
        (ReadScope::Global, 4),
        (ReadScope::Space("work".to_string()), 1),
    ] {
        let detail = db.get_entity_detail_scoped(&work_a, &scope).await.unwrap();
        assert_eq!(detail.relations.len(), seen, "{scope:?}");
    }
    db.link_memory_entities(
        "graph-memory-linked-two",
        &[work_a.as_str(), work_b.as_str()],
    )
    .await
    .unwrap();
    db.link_memory_entities("graph-memory-linked-one", &[work_c.as_str()])
        .await
        .unwrap();

    let graph = db
        .get_knowledge_graph_scoped(&ReadScope::Space("work".to_string()))
        .await
        .unwrap();

    assert_eq!(graph.entities.len(), 3);
    assert!(!graph.entities.iter().any(|entity| entity.id == personal));

    assert_eq!(graph.relations.len(), 2);
    assert!(!graph
        .relations
        .iter()
        .any(|relation| relation.from_entity == personal || relation.to_entity == personal));

    let mut memory_ids: Vec<&str> = graph
        .memories
        .iter()
        .map(|memory| memory.source_id.as_str())
        .collect();
    memory_ids.sort_unstable();
    assert_eq!(
        memory_ids,
        vec!["graph-memory-linked-one", "graph-memory-linked-two"]
    );
    assert_eq!(graph.memory_links.len(), 3);
    let two_way: Vec<&str> = graph
        .memory_links
        .iter()
        .filter(|link| link.memory_id == "graph-memory-linked-two")
        .map(|link| link.entity_id.as_str())
        .collect();
    assert_eq!(two_way.len(), 2);
    assert!(two_way.contains(&work_a.as_str()));
    assert!(two_way.contains(&work_b.as_str()));
    // Every link's memory and entity are both present in the response.
    for link in &graph.memory_links {
        assert!(graph
            .memories
            .iter()
            .any(|memory| memory.source_id == link.memory_id));
        assert!(graph
            .entities
            .iter()
            .any(|entity| entity.id == link.entity_id));
    }
}

/// A self-loop `relates` row stored before the writers refused them must not
/// be drawn (mirrors the page->page self-link drop).
#[tokio::test]
async fn get_knowledge_graph_scoped_drops_stored_self_loop_relations() {
    let (db, _tmp) = test_db().await;
    let a = db
        .store_entity("Self loop A", "topic", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    let b = db
        .store_entity("Self loop B", "topic", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    db.upsert_documents(vec![memory_doc("relation-source", "work")])
        .await
        .unwrap();
    let source = Some("relation-source");
    db.create_relation(&a, &b, "related_to", None, None, None, source)
        .await
        .unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "INSERT INTO edges (edge_id,src_id,src_kind,dst_id,dst_kind,edge_type,lineage,grounded,space,created_at,semantic_type)
             VALUES ('self-loop-edge',?1,'entity',?1,'entity','relates','assertion',0,'work',1,'related_to')",
            libsql::params![a.clone()],
        )
        .await
        .unwrap();
    }

    let graph = db
        .get_knowledge_graph_scoped(&ReadScope::Space("work".to_string()))
        .await
        .unwrap();
    assert_eq!(graph.entities.len(), 2);
    assert_eq!(graph.relations.len(), 1);
    assert_eq!(graph.relations[0].from_entity, a);
    assert_eq!(graph.relations[0].to_entity, b);
}

/// The same seed read unscoped: the cross-space relation is a real relation
/// between two visible entities, so Global keeps it (and the other space's
/// memory too). Pins that the drops above come from scoping, not from the
/// query silently losing rows.
#[tokio::test]
async fn get_knowledge_graph_scoped_global_keeps_cross_space_relation() {
    let (db, _tmp) = test_db().await;
    let work = db
        .store_entity("Global graph work", "topic", Some("work"), None, Some(0.9))
        .await
        .unwrap();
    let personal = db
        .store_entity(
            "Global graph personal",
            "topic",
            Some("personal"),
            None,
            Some(0.9),
        )
        .await
        .unwrap();
    db.create_relation(&work, &personal, "related_to", None, None, None, None)
        .await
        .unwrap();
    db.upsert_documents(vec![memory_doc("global-graph-memory", "personal")])
        .await
        .unwrap();
    db.link_memory_entities("global-graph-memory", &[personal.as_str()])
        .await
        .unwrap();

    let graph = db
        .get_knowledge_graph_scoped(&ReadScope::Global)
        .await
        .unwrap();

    assert_eq!(graph.entities.len(), 2);
    assert_eq!(graph.relations.len(), 1);
    assert_eq!(graph.relations[0].from_entity, work);
    assert_eq!(graph.relations[0].to_entity, personal);
    assert_eq!(graph.memories.len(), 1);
    assert_eq!(graph.memories[0].source_id, "global-graph-memory");
    assert_eq!(graph.memory_links.len(), 1);

    let scoped = db
        .get_knowledge_graph_scoped(&ReadScope::Space("work".to_string()))
        .await
        .unwrap();
    assert_eq!(scoped.entities.len(), 1);
    assert!(scoped.relations.is_empty());
    assert!(scoped.memories.is_empty());
    assert!(scoped.memory_links.is_empty());
}

/// The page half of the bulk Graph-view read. Seeded shape -- 2 wiki pages
/// (A links to B, A is *about* entity E1, A also carries a legacy wikilink to
/// E2's shadow page and one dangling `[[link]]`), A cites M1, B cites M1 and
/// M2, plus an archived page that links to B. Expected: the two wiki pages
/// (never an entity shadow), six typed links, both cited memories, and no
/// trace of the archived page or the dangling link.
#[tokio::test]
async fn get_knowledge_graph_scoped_returns_wiki_pages_and_typed_page_links() {
    let (db, _tmp) = test_db().await;
    let now = chrono::Utc::now().to_rfc3339();
    let entity_one = db
        .store_entity("Graph page entity one", "topic", Some("work"), None, None)
        .await
        .unwrap();
    let entity_two = db
        .store_entity("Graph page entity two", "topic", Some("work"), None, None)
        .await
        .unwrap();
    let shadow_two: String = {
        let conn = db.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT page_id FROM entity_page_map WHERE entity_id = ?1",
                libsql::params![entity_two.clone()],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        row.get::<String>(0).unwrap()
    };

    db.upsert_documents(vec![
        memory_doc("graph-page-cited-one", "work"),
        memory_doc("graph-page-cited-two", "work"),
    ])
    .await
    .unwrap();

    db.insert_page_with_kind(
        "graph-page-a",
        "Graph page A",
        None,
        "body a",
        Some(entity_one.as_str()),
        Some("work"),
        &["graph-page-cited-one"],
        &now,
        "authored",
        "confirmed",
        Some("work"),
        None,
    )
    .await
    .unwrap();
    db.insert_page_with_kind(
        "graph-page-b",
        "Graph page B",
        None,
        "body b",
        None,
        Some("work"),
        &["graph-page-cited-one", "graph-page-cited-two"],
        &now,
        "distilled",
        "confirmed",
        Some("work"),
        None,
    )
    .await
    .unwrap();
    db.insert_page_with_kind(
        "graph-page-archived",
        "Graph page archived",
        None,
        "body archived",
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

    // Resolved wikilinks are `edges` rows (page_links keeps orphans only).
    let seed_link = |src: &'static str, dst: String, label: &'static str| {
        let db = &db;
        async move {
            let edge_id =
                crate::provenance::compute_edge_id("links", "page", src, "page", &dst, label);
            let conn = db.conn.lock().await;
            conn.execute(
                "INSERT INTO edges (
                     edge_id, src_id, src_kind, dst_id, dst_kind, edge_type,
                     lineage, grounded, space, payload, created_at
                 ) VALUES (?1, ?2, 'page', ?3, 'page', 'links',
                           'synthesis', 0, 'work', ?4, 0)",
                libsql::params![edge_id, src, dst, format!(r#"{{"label":"{label}"}}"#)],
            )
            .await
            .unwrap();
        }
    };
    seed_link("graph-page-a", "graph-page-b".to_string(), "graph page b").await;
    seed_link("graph-page-a", shadow_two.clone(), "graph page entity two").await;
    seed_link(
        "graph-page-archived",
        "graph-page-b".to_string(),
        "graph page b",
    )
    .await;

    {
        let conn = db.conn.lock().await;
        // A dangling `[[link]]`: an orphan row, no edge, reaches nothing.
        conn.execute(
            "INSERT INTO page_links (source_page_id, target_page_id, label_key, label) \
             VALUES ('graph-page-a', NULL, 'nowhere', 'Nowhere')",
            (),
        )
        .await
        .unwrap();
        conn.execute(
            "UPDATE pages SET status = 'archived' WHERE id = 'graph-page-archived'",
            (),
        )
        .await
        .unwrap();
    }

    let graph = db
        .get_knowledge_graph_scoped(&ReadScope::Space("work".to_string()))
        .await
        .unwrap();

    let mut page_ids: Vec<&str> = graph.pages.iter().map(|page| page.id.as_str()).collect();
    page_ids.sort_unstable();
    assert_eq!(
        page_ids,
        vec!["graph-page-a", "graph-page-b"],
        "wiki pages only: no entity shadow page, no archived page"
    );
    let page_a = graph
        .pages
        .iter()
        .find(|page| page.id == "graph-page-a")
        .unwrap();
    assert_eq!(page_a.title, "Graph page A");
    assert_eq!(page_a.creation_kind, "authored");
    assert_eq!(page_a.entity_id.as_deref(), Some(entity_one.as_str()));
    assert_eq!(page_a.space.as_deref(), Some("work"));

    let mut links: Vec<(String, String, String)> = graph
        .page_links
        .iter()
        .map(|link| {
            (
                format!("{}:{}", link.from.kind, link.from.id),
                format!("{}:{}", link.to.kind, link.to.id),
                link.link_type.clone(),
            )
        })
        .collect();
    links.sort();
    let mut expected: Vec<(String, String, String)> = vec![
        (
            "page:graph-page-a".to_string(),
            "page:graph-page-b".to_string(),
            "wikilink".to_string(),
        ),
        (
            "page:graph-page-a".to_string(),
            format!("entity:{entity_one}"),
            "about".to_string(),
        ),
        (
            "page:graph-page-a".to_string(),
            format!("entity:{entity_two}"),
            "wikilink".to_string(),
        ),
        (
            "page:graph-page-a".to_string(),
            "memory:graph-page-cited-one".to_string(),
            "cites".to_string(),
        ),
        (
            "page:graph-page-b".to_string(),
            "memory:graph-page-cited-one".to_string(),
            "cites".to_string(),
        ),
        (
            "page:graph-page-b".to_string(),
            "memory:graph-page-cited-two".to_string(),
            "cites".to_string(),
        ),
    ];
    expected.sort();
    assert_eq!(links, expected);

    let mut memory_ids: Vec<&str> = graph
        .memories
        .iter()
        .map(|memory| memory.source_id.as_str())
        .collect();
    memory_ids.sort_unstable();
    assert_eq!(
        memory_ids,
        vec!["graph-page-cited-one", "graph-page-cited-two"],
        "a cited memory joins the map even with no entity link"
    );

    // Every endpoint resolves inside the collection its kind names.
    for link in &graph.page_links {
        for endpoint in [&link.from, &link.to] {
            let present = match endpoint.kind.as_str() {
                "page" => graph.pages.iter().any(|page| page.id == endpoint.id),
                "entity" => graph.entities.iter().any(|entity| entity.id == endpoint.id),
                "memory" => graph
                    .memories
                    .iter()
                    .any(|memory| memory.source_id == endpoint.id),
                other => panic!("unknown endpoint kind {other}"),
            };
            assert!(
                present,
                "dangling endpoint {}:{}",
                endpoint.kind, endpoint.id
            );
        }
    }
}

/// A topic page shows a caller limited to its Space only the facts learnt
/// from that Space's memories; a caller with no limit still sees them all.
#[tokio::test]
async fn topic_facts_from_another_space_stay_out_of_a_scoped_read() {
    let (db, _tmp) = test_db().await;
    let topic = db
        .create_entity("Shared topic", "topic", Some("work"))
        .await
        .unwrap();
    db.upsert_documents(vec![
        memory_doc("work-memory", "work"),
        memory_doc("personal-memory", "personal"),
    ])
    .await
    .unwrap();
    for (fact, source) in [
        ("launches in May", Some("work-memory")),
        ("saw a doctor in May", Some("personal-memory")),
        ("has no known source", None),
    ] {
        let id = db.add_observation(&topic, fact, None, None).await.unwrap();
        db.conn
            .lock()
            .await
            .execute(
                "UPDATE observations SET source_memory_id = ?1 WHERE id = ?2",
                libsql::params![source, id],
            )
            .await
            .unwrap();
    }
    for source in ["work-memory", "personal-memory"] {
        db.link_memory_entities(source, &[topic.as_str()])
            .await
            .unwrap();
    }

    let work = ReadScope::Space("work".to_string());
    for (scope, facts, memories) in [(&work, 1, 1), (&ReadScope::Global, 3, 2)] {
        let detail = db.get_entity_detail_scoped(&topic, scope).await.unwrap();
        assert_eq!(detail.observations.len(), facts, "{scope:?}");
        assert_eq!(detail.entity.memory_count, memories, "{scope:?}");
        let listed = db
            .get_observations_for_entities_scoped(std::slice::from_ref(&topic), 10, scope)
            .await
            .unwrap();
        assert_eq!(listed.len(), facts, "{scope:?}");
    }
    let seen = db.get_entity_detail_scoped(&topic, &work).await.unwrap();
    assert_eq!(seen.observations[0].content, "launches in May");

    // A fact the extraction saved with no source gets one when a memory of
    // this Space says it again, not from another Space's memory. One that was
    // typed stays without.
    for (fact, agent) in [("opens at nine", "post_ingest"), ("is run by Ana", "codex")] {
        db.add_observation(&topic, fact, Some(agent), None)
            .await
            .unwrap();
    }
    for (source, facts) in [("personal-memory", 1), ("work-memory", 2)] {
        for fact in ["Opens at nine", "is run by Ana"] {
            let (_, created) = db
                .add_observation_dedup(&topic, fact, Some("post_ingest"), None, Some(source))
                .await
                .unwrap();
            assert!(!created);
        }
        let seen = db.get_entity_detail_scoped(&topic, &work).await.unwrap();
        assert_eq!(seen.observations.len(), facts, "{source}");
    }
}
