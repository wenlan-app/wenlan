// SPDX-License-Identifier: Apache-2.0
use super::compare::compare_tables;
use super::rebuild_tables;
use crate::db::tests::test_db;
use crate::store::export::history::HISTORY_TABLES;
use crate::store::export::records::RECORD_TABLES;
use crate::store::export::run::export_lossless;
use crate::store::export::settings::SETTINGS_FILES;

async fn sql(db: &crate::db::MemoryDB, statement: &str, id: &str) {
    db.export_fixture_sql(statement, id).await;
}

#[tokio::test]
async fn whole_tables_and_history_rebuild_field_for_field() {
    let (db, _db_dir) = test_db().await;
    sql(
        &db,
        "INSERT INTO spaces (id, name, created_at, updated_at) VALUES (?1, 'Work', 1.5, 2)",
        "space_w",
    )
    .await;
    sql(
        &db,
        "INSERT INTO app_metadata (key, value) VALUES (?1, X'00ff')",
        "rebuild_bytes",
    )
    .await;
    sql(
        &db,
        "INSERT INTO source_annotations (source, source_id, context_key, notes, page_ids, \
         version, updated_at) VALUES ('memory', ?1, 'space:sp', 'Check.', '[]', 2, 9)",
        "mem_1",
    )
    .await;
    sql(
        &db,
        "INSERT INTO thing_history (ts, actor, op, thing_id, session_id, data) \
         VALUES (1793404800, 'person', 'thing.rename', ?1, NULL, '{}')",
        "thing_1",
    )
    .await;
    sql(
        &db,
        "INSERT INTO access_log (source_id, accessed_at) VALUES (?1, 1793404801)",
        "mem_1",
    )
    .await;
    sql(
        &db,
        "INSERT INTO rejected_memories (id, content, source_agent, rejection_reason, \
         created_at) VALUES (?1, 'dup', 'codex', 'duplicate', 1793404802)",
        "rej_1",
    )
    .await;

    let out = tempfile::tempdir().unwrap();
    let data_root = tempfile::tempdir().unwrap();
    let target = out.path().join("export");
    export_lossless(
        &db,
        &crate::store::export::run::PagesFolder::default(),
        data_root.path(),
        &target,
    )
    .await
    .unwrap();

    let (fresh, _fresh_dir) = test_db().await;
    let rebuilt = rebuild_tables(&target, &fresh).await.unwrap();
    assert!(rebuilt.problems.is_empty(), "{:?}", rebuilt.problems);

    let mut tables: Vec<&'static str> = SETTINGS_FILES
        .iter()
        .flat_map(|(_, tables)| tables.iter().copied())
        .collect();
    tables.extend(RECORD_TABLES.iter().copied());
    tables.extend(HISTORY_TABLES.iter().map(|spec| spec.table));
    let diffs = compare_tables(&db, &fresh, &tables).await.unwrap();
    assert!(diffs.is_empty(), "{diffs:#?}");
}

#[tokio::test]
async fn state_seeds_put_back_the_columns_no_file_holds() {
    use super::apply_states;

    let (db, _db_dir) = test_db().await;
    db.insert_page_with_kind(
        "p1",
        "Alpha",
        None,
        "Text.",
        None,
        Some("sp"),
        &[],
        "2026-10-31T00:00:00Z",
        "authored",
        "confirmed",
        None,
        None,
    )
    .await
    .unwrap();
    sql(
        &db,
        "UPDATE pages SET version = 4, user_edited = 1, incarnation = 2, \
         changelog = 'edited twice' WHERE id = ?1",
        "p1",
    )
    .await;
    for chunk in [0, 1] {
        sql(
            &db,
            &format!(
                "INSERT INTO memories (id, source_id, chunk_index, title, last_modified, \
                 chunk_type, source, content, version, access_count) VALUES \
                 ('m#{chunk}', ?1, {chunk}, '', 0, 'text', 'memory', 'part', 3, 7)"
            ),
            "mem_1",
        )
        .await;
    }

    let out = tempfile::tempdir().unwrap();
    let data_root = tempfile::tempdir().unwrap();
    let target = out.path().join("export");
    export_lossless(
        &db,
        &crate::store::export::run::PagesFolder::default(),
        data_root.path(),
        &target,
    )
    .await
    .unwrap();

    // The rows as the file rebuild leaves them: everything but history.
    let (fresh, _fresh_dir) = test_db().await;
    for table in ["pages", "memories"] {
        let copied = db.export_table(table).await.unwrap().unwrap();
        fresh
            .rebuild_replace_table(table, &copied.columns, &copied.rows)
            .await
            .unwrap();
    }
    sql(
        &fresh,
        "UPDATE pages SET version = 1, user_edited = 0, incarnation = 0, changelog = NULL \
         WHERE id = ?1",
        "p1",
    )
    .await;
    sql(
        &fresh,
        "UPDATE memories SET version = 1, access_count = 0 WHERE source_id = ?1",
        "mem_1",
    )
    .await;
    assert!(!compare_tables(&db, &fresh, &["pages", "memories"])
        .await
        .unwrap()
        .is_empty());

    let (set, problems) = apply_states(&target, &fresh).await.unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(set, 2);
    let diffs = compare_tables(&db, &fresh, &["pages", "memories"])
        .await
        .unwrap();
    assert!(diffs.is_empty(), "{diffs:#?}");
}

#[tokio::test]
async fn pages_and_entities_rebuild_from_their_files() {
    use super::compare::compare_keyed;
    use crate::store::export::DEFERRED_COLUMNS;

    let (db, _db_dir) = test_db().await;
    let page = |id: &'static str, title: &'static str, content: &'static str| {
        let db = &db;
        async move {
            db.insert_page_with_kind(
                id,
                title,
                None,
                content,
                None,
                Some("sp"),
                &[],
                "2026-10-31T00:00:00Z",
                "authored",
                "confirmed",
                None,
                None,
            )
            .await
            .unwrap();
        }
    };
    page(
        "p1",
        "Alpha",
        "The launch moved [1]. Again [1], and see [2].",
    )
    .await;
    sql(
        &db,
        "UPDATE pages SET summary = 'Short.', version = 3, user_edited = 1, \
         citations = '[{\"occurrence\":1,\"marker\":1,\"source_kind\":\"memory\",\"locator\":\"mem_1\",\
         \"score\":0.8,\"status\":\"verified\",\"scope\":\"sentence\",\"cited_version\":2},\
         {\"occurrence\":2,\"marker\":1,\"source_kind\":\"memory\",\"locator\":\"mem_1\",\
         \"score\":0.5,\"status\":\"verified\",\"scope\":\"sentence\",\"cited_version\":2},\
         {\"occurrence\":3,\"marker\":2,\"source_kind\":\"url\",\"locator\":\"https://a.example/x\",\
         \"score\":0.1,\"status\":\"unverified\",\"scope\":\"paragraph\"}]' WHERE id = ?1",
        "p1",
    )
    .await;
    page("p2", "Beta", "About Bob.").await;
    sql(
        &db,
        "UPDATE pages SET entity_id = 'ent_bob', status = 'archived' WHERE id = ?1",
        "p2",
    )
    .await;
    page("p3", "Gamma", "Odd status.").await;
    sql(
        &db,
        "UPDATE pages SET status = 'failed' WHERE id = ?1",
        "p3",
    )
    .await;
    page("shadow", "Bob", "Bob runs the launch.").await;
    sql(
        &db,
        "UPDATE pages SET kind = 'entity', entity_id = 'ent_bob', entity_type = 'person', \
         entity_confirmed = 1, aliases = '[\"Robert\"]', established_by = 'human', \
         entity_created_at = 1793404800, entity_updated_at = 1793404900 WHERE id = ?1",
        "shadow",
    )
    .await;
    // An entity page whose id only entity_page_map holds, with an empty
    // alias list stored as text.
    page("mapped", "Carol", "Carol joined.").await;
    sql(
        &db,
        "UPDATE pages SET kind = 'entity', aliases = '[]' WHERE id = ?1",
        "mapped",
    )
    .await;
    sql(
        &db,
        "INSERT INTO entity_page_map (entity_id, page_id, created_at) \
         VALUES ('ent_carol', ?1, 't0')",
        "mapped",
    )
    .await;

    let out = tempfile::tempdir().unwrap();
    let data_root = tempfile::tempdir().unwrap();
    let target = out.path().join("export");
    export_lossless(
        &db,
        &crate::store::export::run::PagesFolder::default(),
        data_root.path(),
        &target,
    )
    .await
    .unwrap();

    let (fresh, _fresh_dir) = test_db().await;
    let rebuilt = super::rebuild(&target, &fresh).await.unwrap();
    assert!(rebuilt.problems.is_empty(), "{:?}", rebuilt.problems);
    assert_eq!(rebuilt.tables["pages"], 5);

    let cache: Vec<&str> = DEFERRED_COLUMNS
        .iter()
        .filter(|(table, to, _)| *table == "pages" && *to == "cache")
        .flat_map(|(_, _, columns)| columns.iter().copied())
        .collect();
    let diff = compare_keyed(&db, &fresh, "pages", &["id"], &cache)
        .await
        .unwrap();
    assert!(diff.is_empty(), "{diff:#?}");
}

/// export(rebuild(export(db))) == export(db), file by file, and the tables
/// copied whole or kept in history are equal row by row.
#[tokio::test]
async fn an_export_of_the_rebuild_is_the_same_export() {
    use super::{compare_exports, export_again, rebuild};

    let (db, _db_dir) = crate::store::export::tests::fixture().await;
    let memory = |id: &'static str, chunk: i64, columns: &'static str, values: String| {
        let db = &db;
        async move {
            sql(
                db,
                &format!(
                    "INSERT INTO memories (id, source_id, chunk_index, title, last_modified, \
                     chunk_type, source, content{columns}) VALUES ('{id}#{chunk}', ?1, {chunk}, \
                     '', 1793404900, 'text'{values})"
                ),
                id,
            )
            .await;
        }
    };
    // 2026-10-31T00:00:00Z
    let at = 1_793_404_800;
    memory(
        "mem_cap",
        0,
        ", created_at, pinned, memory_type, structured_fields, space, origin_class, retrieval_cue, held_reason, held_at",
        format!(
            ", 'memory', 'My own note', {at}, 1, 'preference', '{{\"a\":\"x\",\"b\":1}}', 'sp', \
             'human_capture', 'window seat', 'contradicted', 100"
        ),
    )
    .await;
    sql(
        &db,
        "INSERT INTO enrichment_origin (source_id, memory_type_explicit, \
         structured_fields_explicit, space_rejected) VALUES (?1, 1, 1, 1)",
        "mem_cap",
    )
    .await;
    // A revision waiting for the person's yes, over mem_cap.
    memory(
        "mem_pending",
        0,
        ", created_at, supersedes, pending_revision",
        format!(", 'memory', 'My revised note', {at}, 'mem_cap', 1"),
    )
    .await;
    // A classified type and extracted fields are cache: not in the file.
    memory(
        "mem_auto",
        0,
        ", memory_type, structured_fields, created_at",
        format!(", 'memory', 'Auto typed', 'fact', '{{\"k\":2}}', {at}"),
    )
    .await;
    sql(
        &db,
        "INSERT INTO enrichment_origin (source_id, memory_type_explicit, \
         structured_fields_explicit, space_rejected) VALUES (?1, 0, 0, 0)",
        "mem_auto",
    )
    .await;
    memory("clipboard_1", 0, "", ", 'clipboard', 'copied'".to_string()).await;
    memory(
        "mem_question",
        0,
        ", is_open_question",
        ", 'memory', 'Which route should we take?', 1".to_string(),
    )
    .await;
    for (chunk, text) in [(0, "Hello?"), (1, "Hi there.")] {
        memory(
            "import_chatgpt_conv1",
            chunk,
            ", title, created_at, space",
            format!(", 'memory', '{text}', 'A chat', {}, 'sp'", at + chunk),
        )
        .await;
    }
    for (chunk, text) in [(0, "Saved page."), (1, "Part two.")] {
        memory(
            "https://example.com/post",
            chunk,
            ", url",
            format!(", 'webpage', '{text}', 'https://example.com/post'"),
        )
        .await;
    }
    memory("docs::README.md", 0, "", ", 'file', '# Notes'".to_string()).await;
    // Typed by the person; the tidied text is cache.
    memory(
        "mem_typed",
        0,
        ", authored_content, source_text, created_at",
        format!(", 'memory', 'Tidied text.', 'typed text', 'typed text', {at}"),
    )
    .await;
    // A record that names a page: written before pages by the rebuild.
    sql(
        &db,
        "INSERT INTO entity_page_map (entity_id, page_id, created_at) \
         VALUES ('ent_123456789', ?1, 't0')",
        "shadow",
    )
    .await;
    // A supported verdict on a page whose version the state seeds set: the
    // edit trigger must not demote it in the rebuild.
    sql(&db, "UPDATE pages SET version = 3 WHERE id = ?1", "a").await;
    sql(
        &db,
        "INSERT INTO page_truth_state (page_id, page_version, support_status, updated_at, \
         evaluated_at) VALUES (?1, 3, 'supported', 1785725589, 1785725589)",
        "a",
    )
    .await;
    // A float that a default JSON parser reads one bit off.
    sql(
        &db,
        "INSERT INTO rejected_memories (id, content, rejection_reason, similarity_score, \
         created_at) VALUES (?1, 'dup', 'duplicate', 0.9083196446299553, 1785725589)",
        "rej_1",
    )
    .await;
    // A copy migrated with foreign keys off can name a page that is gone;
    // the rebuild keeps the row, and the check does not count it as a loss.
    db.rebuild_foreign_keys(false).await.unwrap();
    sql(
        &db,
        "INSERT INTO entity_page_map (entity_id, page_id, created_at) \
         VALUES ('ent_orphan', ?1, 't0')",
        "page_that_is_gone",
    )
    .await;
    db.rebuild_foreign_keys(true).await.unwrap();
    sql(
        &db,
        "INSERT INTO memory_entities (memory_id, entity_id) VALUES (?1, 'ent_123456789')",
        "mem_cap",
    )
    .await;
    sql(
        &db,
        "INSERT INTO spaces (id, name, created_at, updated_at) VALUES (?1, 'Work', 0, 0)",
        "space_123456789",
    )
    .await;
    sql(
        &db,
        "INSERT INTO briefs (space_id, last_session_summary, last_handoff_at, version, \
         updated_at) VALUES (?1, 'Left off here.', 1793404800, 7, 1793404900)",
        "space_123456789",
    )
    .await;
    for (id, state, gate) in [
        ("item_a", "active", "NULL"),
        ("item_b", "backlog", "'after the export'"),
    ] {
        sql(
            &db,
            &format!(
                "INSERT INTO brief_items (id, space_id, text, state, added_at, gate, version, \
                 updated_at) VALUES ('{id}', ?1, 'Do {id}', '{state}', 5, {gate}, 2, 9)"
            ),
            "space_123456789",
        )
        .await;
    }
    for page_id in ["a", "shadow"] {
        sql(
            &db,
            "INSERT INTO page_maps (page_id, revision, map_schema, viewport, generated_at, \
             created_at, updated_at) VALUES (?1, 4, 1, '{\"zoom\":1.5}', NULL, \
             '2026-01-01 00:00:00', '2026-01-02 00:00:00')",
            page_id,
        )
        .await;
    }
    for (id, status, coordinates, parent) in [
        ("n_placed", "active", "12.5, -40, 300, 80", "NULL"),
        ("n_unplaced", "active", "NULL, 7, NULL, NULL", "'n_placed'"),
        ("n_suggested", "suggested", "1, 2, 3, 4", "NULL"),
        // Sorts before its parent: the rebuild must not need parents first.
        ("n_child", "active", "5, 6, 7, 8", "'n_unplaced'"),
    ] {
        sql(
            &db,
            &format!(
                "INSERT INTO page_map_nodes (id, page_id, parent_id, rank, ref_kind, ref_id, \
                 label, status, pinned, placed, collapsed, x, y, width, height, fingerprint, \
                 provenance, created_at, updated_at) VALUES ('{id}', ?1, {parent}, 2, \
                 'memory', 'mem:{id}', 'Label {id}', '{status}', 1, 0, 1, {coordinates}, \
                 'fp_{id}', 'agent', 't0', 't1')"
            ),
            "a",
        )
        .await;
    }
    // No label: drawn as the file of what it stands for.
    sql(
        &db,
        "UPDATE page_map_nodes SET label = NULL, ref_kind = 'page', ref_id = 'b' \
         WHERE id = ?1",
        "n_unplaced",
    )
    .await;
    sql(
        &db,
        "UPDATE page_map_nodes SET label = NULL, ref_kind = 'memory', ref_id = 'gone_memory' \
         WHERE id = ?1",
        "n_suggested",
    )
    .await;
    for (id, to, status) in [
        ("e_shown", "n_unplaced", "active"),
        ("e_hidden", "n_suggested", "suggested"),
    ] {
        sql(
            &db,
            &format!(
                "INSERT INTO page_map_edges (id, page_id, from_node, to_node, kind, label, \
                 status, provenance, created_at) VALUES ('{id}', ?1, 'n_placed', '{to}', \
                 'link', 'why', '{status}', NULL, 't0')"
            ),
            "a",
        )
        .await;
    }

    let out = tempfile::tempdir().unwrap();
    let data_root = tempfile::tempdir().unwrap();
    let first = out.path().join("first");
    export_lossless(
        &db,
        &crate::store::export::run::PagesFolder::default(),
        data_root.path(),
        &first,
    )
    .await
    .unwrap();

    let (fresh, _fresh_dir) = test_db().await;
    let rebuilt = rebuild(&first, &fresh).await.unwrap();
    assert_eq!(
        rebuilt.problems.len(),
        1,
        "only the violation the source already had: {:?}",
        rebuilt.problems
    );
    assert!(rebuilt.problems[0].starts_with("foreign key: entity_page_map -> pages"));

    let second = out.path().join("second");
    export_again(&fresh, &first, &second).await.unwrap();
    let diff = compare_exports(&first, &second).unwrap();
    assert!(diff.is_empty(), "{diff:#?}");

    let mut tables: Vec<&'static str> = vec![
        "briefs",
        "brief_items",
        "page_maps",
        "page_map_nodes",
        "page_map_edges",
    ];
    tables.extend(
        SETTINGS_FILES
            .iter()
            .flat_map(|(_, tables)| tables.iter().copied()),
    );
    tables.extend(RECORD_TABLES.iter().copied());
    tables.extend(HISTORY_TABLES.iter().map(|spec| spec.table));
    let diffs = compare_tables(&db, &fresh, &tables).await.unwrap();
    assert!(diffs.is_empty(), "{diffs:#?}");

    // The one-call check agrees, and reports nothing.
    let report = super::check::check_export(&db, &first, &out.path().join("work"))
        .await
        .unwrap();
    assert!(report.is_clean(), "{}", report.summary());
    assert!(report.summary().starts_with("CLEAN"));
    // Every memory the export wrote is compared, the typed one included.
    assert!(report.memories.rows >= 8, "{}", report.summary());
    let rows = fresh.export_memory_rows().await.unwrap();
    let pending = rows
        .iter()
        .find(|row| row.source_id == "mem_pending")
        .unwrap();
    assert!(pending.pending_revision, "a pending revision stays pending");
    let held = rows.iter().find(|row| row.source_id == "mem_cap").unwrap();
    assert_eq!(held.held_reason.as_deref(), Some("contradicted"));
    assert_eq!(held.held_at, Some(100));
    let question = rows
        .iter()
        .find(|row| row.source_id == "mem_question")
        .unwrap();
    assert!(
        question.is_open_question,
        "export and rebuild retain the marker"
    );
    sql(
        &fresh,
        "UPDATE memories SET is_open_question = 0 WHERE source_id = ?1",
        "mem_question",
    )
    .await;
    let written = std::collections::HashSet::from(["mem_question".to_string()]);
    let diff = super::compare::compare_memories(&db, &fresh, &written)
        .await
        .unwrap();
    assert_eq!(diff.columns.get("is_open_question").unwrap().rows, 1);

    // The rebuild never writes into a database that has pages or memories.
    let refused = rebuild(&first, &db).await;
    assert!(refused.is_err());
}

/// The graph, the judge's scores, the person's feedback and which AI steps
/// each memory had come back from the files; the support edges, which name claims, do not: the claims are
/// derived again, and their edges with them.
#[tokio::test]
async fn what_the_ai_worked_out_comes_back_without_its_support_edges() {
    let (db, _db_dir) = test_db().await;
    // Edges that no longer pass the space fence: their endpoints are gone,
    // as when a page was deleted or moved after the edge was written.
    sql(&db, "DROP TRIGGER edges_space_fence", "").await;
    let statements = [
        "INSERT INTO provenance_roots (root_id, identity_version, identity_digest, root_kind, \
         independence_group_id, status, created_at) VALUES (?1, 1, 'd1', 'document_ingest', \
         'g1', 'active', 5)",
        "INSERT INTO edges (edge_id, src_id, src_kind, dst_id, dst_kind, edge_type, lineage, \
         grounded, root_id, space, weight, payload, created_at) VALUES ('edge_relates', \
         'ent_a', 'entity', 'ent_b', 'entity', 'relates', 'assertion', 0, NULL, 'sp', 0.5, \
         '{\"relation_type\":\"works_with\"}', 6)",
        "INSERT INTO edges (edge_id, src_id, src_kind, dst_id, dst_kind, edge_type, lineage, \
         grounded, root_id, space, payload, created_at) VALUES ('edge_supports', 'rev_1', \
         'claim_revision', 'mem_1', 'memory', 'supports', 'evidence', 0, ?1, 'sp', '{}', 7)",
        "INSERT INTO entailment_cache (claim_text_digest, source_span_digest, model_id, \
         model_version, prompt_version, score, threshold_at_write, backend, scored_at) \
         VALUES ('c1', 's1', 'qwen3-4b', 'v1', ?1, 0.875, 0.75, 'llama', 8)",
        "INSERT INTO eval_signals (id, signal_type, memory_id, query_context, rank_position, \
         created_at, metadata) VALUES ('sig_1', 'pin', ?1, NULL, NULL, 9, NULL)",
        "INSERT INTO observations (id, entity_id, content, source_memory_id, source_agent, \
         confidence, confirmed, created_at) VALUES ('obs_1', 'ent_a', 'Prefers Rust.', ?1, \
         'claude', 0.9, 1, 10)",
        "INSERT INTO relations (id, from_entity, to_entity, relation_type, source_agent, \
         created_at) VALUES ('rel_1', 'ent_a', 'ent_b', 'works_with', ?1, 11)",
        "INSERT INTO enrichment_steps (source_id, step_name, status, attempts, updated_at, \
         input_version) VALUES (?1, 'entity_extract', 'ok', 1, 12, 3)",
    ];
    let ids = [
        "root_1", "", "root_1", "p1", "mem_1", "mem_1", "claude", "mem_1",
    ];
    for (statement, id) in statements.iter().zip(ids) {
        sql(&db, statement, id).await;
    }

    let out = tempfile::tempdir().unwrap();
    let data_root = tempfile::tempdir().unwrap();
    let target = out.path().join("export");
    export_lossless(
        &db,
        &crate::store::export::run::PagesFolder::default(),
        data_root.path(),
        &target,
    )
    .await
    .unwrap();
    let edges = std::fs::read_to_string(target.join("backstage/records/edges.json")).unwrap();
    assert!(edges.contains("edge_relates"), "{edges}");
    assert!(!edges.contains("edge_supports"), "{edges}");

    let (fresh, _fresh_dir) = test_db().await;
    let rebuilt = rebuild_tables(&target, &fresh).await.unwrap();
    assert!(rebuilt.problems.is_empty(), "{:?}", rebuilt.problems);
    for (table, rows) in [
        ("edges", 1),
        ("provenance_roots", 1),
        ("entailment_cache", 1),
        ("eval_signals", 1),
        ("observations", 1),
        ("relations", 1),
        ("enrichment_steps", 1),
    ] {
        let copied = fresh.export_table(table).await.unwrap().unwrap();
        assert_eq!(copied.rows.len(), rows, "{table}");
    }
    let diffs = compare_tables(&db, &fresh, RECORD_TABLES).await.unwrap();
    assert!(diffs.is_empty(), "{diffs:#?}");
    // The fence is back for the edges the daemon writes next.
    let refused = fresh
        .export_fixture_sql_result(
            "INSERT INTO edges (edge_id, src_id, src_kind, dst_id, dst_kind, edge_type, \
             lineage, grounded, space, created_at) VALUES (?1, 'ent_x', 'entity', 'ent_y', \
             'entity', 'relates', 'assertion', 0, 'sp', 13)",
            "edge_new",
        )
        .await;
    assert!(refused.is_err(), "{refused:?}");
}

/// UX-LOOK-6: a page's looks, every version, are exported to a backstage
/// settings file and come back in a rebuilt database; the file holding the
/// pages never carries them.
#[tokio::test]
async fn ux_look_6_a_pages_looks_and_their_versions_survive_export_and_rebuild() {
    let (db, _db_dir) = test_db().await;
    db.insert_page_with_kind(
        "pg1",
        "Trip",
        None,
        "Body text.",
        None,
        Some("sp"),
        &[],
        "2026-10-31T00:00:00Z",
        "authored",
        "confirmed",
        None,
        None,
    )
    .await
    .unwrap();
    db.set_page_look("pg1", "<h1>first look</h1>", 1, Some("claude-code:s1"))
        .await
        .unwrap();
    db.set_page_look("pg1", "<h1>second look</h1>", 1, None)
        .await
        .unwrap();
    db.record_page_look_error("pg1", "ReferenceError: x")
        .await
        .unwrap();

    let out = tempfile::tempdir().unwrap();
    let data_root = tempfile::tempdir().unwrap();
    let target = out.path().join("export");
    export_lossless(
        &db,
        &crate::store::export::run::PagesFolder::default(),
        data_root.path(),
        &target,
    )
    .await
    .unwrap();

    // In a backstage settings file, and in no file of the pages.
    let looks = std::fs::read_to_string(target.join("backstage/settings/looks.json")).unwrap();
    assert!(looks.contains("first look") && looks.contains("second look"));
    let mut stack = vec![target.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if !path.ends_with("backstage/settings/looks.json") {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    assert!(
                        !text.contains("first look") && !text.contains("second look"),
                        "a look leaked into {}",
                        path.display()
                    );
                }
            }
        }
    }

    let (fresh, _fresh_dir) = test_db().await;
    let rebuilt = rebuild_tables(&target, &fresh).await.unwrap();
    assert!(rebuilt.problems.is_empty(), "{:?}", rebuilt.problems);
    let diffs = compare_tables(&db, &fresh, &["page_looks"]).await.unwrap();
    assert!(diffs.is_empty(), "{diffs:#?}");

    let active = fresh.get_active_page_look("pg1").await.unwrap().unwrap();
    assert_eq!(active.html, "<h1>second look</h1>");
    assert_eq!(active.last_error.as_deref(), Some("ReferenceError: x"));
    let versions = fresh.list_page_look_versions("pg1").await.unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(
        versions
            .iter()
            .filter(|v| v.session.as_deref() == Some("claude-code:s1"))
            .count(),
        1
    );
    // The earlier version can still be put back.
    assert!(fresh
        .restore_page_look("pg1", Some(versions[1].id))
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        fresh
            .get_active_page_look("pg1")
            .await
            .unwrap()
            .unwrap()
            .html,
        "<h1>first look</h1>"
    );
}
