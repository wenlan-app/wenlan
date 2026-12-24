// SPDX-License-Identifier: Apache-2.0
//! Kept out of routes.rs: it moves the truth cutover generation, which only
//! `*_test.rs` files may do outside truth_exposure.rs.

use std::sync::Arc;

#[tokio::test]
async fn per_version_recheck_drops_a_page_hidden_after_its_candidates_were_listed() {
    let root = tempfile::tempdir().unwrap();
    let db =
        wenlan_core::db::MemoryDB::new(root.path(), Arc::new(wenlan_core::events::NoopEmitter))
            .await
            .unwrap();
    db.set_truth_cutover_generation(1).await.unwrap();
    db.set_app_metadata("claim_promoter_enforcement", "1")
        .await
        .unwrap();
    let mut ids = Vec::new();
    for title in ["Stays visible", "Hidden after listing"] {
        let page = wenlan_core::post_write::create_page(
            &db,
            wenlan_types::requests::CreateConceptRequest {
                title: title.into(),
                content: "Body".into(),
                summary: None,
                entity_id: None,
                space: None::<String>.into(),
                source_memory_ids: Vec::new(),
                creation_kind: Some("authored".into()),
                workspace: None,
            },
            "test",
            None,
        )
        .await
        .unwrap();
        ids.push(page.id);
    }
    let scope = wenlan_core::read_scope::ReadScope::Global;
    let (changes, _, snapshot) = db
        .list_recent_version_changes_scoped(10, &scope, &ids, false)
        .await
        .unwrap();
    assert_eq!(changes.len(), 2);

    // The truth gate hides the second page after the list was read.
    let hidden = db.get_page(&ids[1]).await.unwrap().unwrap();
    let conn = libsql::Builder::new_local(root.path().join("origin_memory.db"))
        .build()
        .await
        .unwrap()
        .connect()
        .unwrap();
    conn.execute(
        "INSERT INTO page_truth_state(page_id,page_version,support_status,human_reviewed,updated_at,evaluated_at) VALUES(?1,?2,'provisional',0,1,1)",
        libsql::params![hidden.id.as_str(), hidden.version],
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO claim_derivation_markers(page_id,page_version,page_version_digest,extractor_version,inventory_count,created_at) VALUES(?1,?2,?3,1,0,1)",
        libsql::params![hidden.id.as_str(), hidden.version, wenlan_core::provenance::revision_content_digest(&hidden.content)],
    )
    .await
    .unwrap();

    let kept = super::recent_versions_still_visible(
        &db,
        &wenlan_core::truth_contract::TruthGrant::Automatic,
        &scope,
        changes,
        &snapshot,
    )
    .await
    .unwrap();
    assert_eq!(
        kept.iter().map(|c| c.page_id.as_str()).collect::<Vec<_>>(),
        vec![ids[0].as_str()]
    );
}
