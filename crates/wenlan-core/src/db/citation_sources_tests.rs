use super::*;
use crate::citations::{check_write_citations, WriteCitations};
use crate::post_write::{page_write_with_citation_snapshot, PageWrite};

const CLAIM: &str = "Neural retrieval calibration improves citation precision through structured contextual evidence";

async fn fixture() -> (MemoryDB, tempfile::TempDir) {
    let (db, dir) = super::super::tests::test_db().await;
    let conn = db.conn.lock().await;
    for (index, text) in [
        "Unrelated background methodology ".repeat(90),
        CLAIM.repeat(12),
    ]
    .into_iter()
    .enumerate()
    {
        conn.execute("INSERT INTO memories (id,source,source_id,title,content,chunk_index,last_modified,space,version,content_hash,source_agent,chunk_type)
            VALUES (?1,'file','zotero::paper','Paper',?2,?3,10,'Research',1,'hash-a','zotero','text')",
            libsql::params![format!("chunk-{index}"),text,index as i64]).await.unwrap();
    }
    drop(conn);
    (db, dir)
}
async fn checked(db: &MemoryDB) -> (String, Vec<CitationSourceSnapshot>) {
    match check_write_citations(
        db,
        &format!("{CLAIM} [1]."),
        &["zotero::paper".into()],
        &ReadScope::Space("Research".into()),
    )
    .await
    .unwrap()
    .unwrap()
    {
        WriteCitations::Checked {
            citations_json,
            snapshots,
            ..
        } => (citations_json, snapshots),
        _ => panic!("expected checked citations"),
    }
}
async fn create(
    db: &MemoryDB,
    id: &str,
    content: &str,
    json: Option<&str>,
    guards: &[CitationSourceSnapshot],
) -> Result<(), WenlanError> {
    db.insert_page_with_basis(
        id,
        id,
        None,
        content,
        None,
        Some("Research"),
        &[],
        "2026-11-04T00:00:00Z",
        "distilled",
        "unconfirmed",
        Some("Research"),
        json,
        &[],
        "test",
        None,
        guards,
        None,
    )
    .await
}
async fn mutate(db: &MemoryDB) {
    db.conn
        .lock()
        .await
        .execute(
            "UPDATE memories SET content='Changed in the same generation' WHERE id='chunk-1'",
            (),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn citation_snapshot_late_body_and_exact_file_kind_are_supported() {
    let (db, _dir) = fixture().await;
    let (json, snapshots) = checked(&db).await;
    let citations: Vec<wenlan_types::pages::PageCitation> = serde_json::from_str(&json).unwrap();
    assert_eq!(citations[0].source_kind, "memory");
    assert_eq!(citations[0].locator, "zotero::paper");
    assert!(citations[0].shares_words());
    assert_eq!(snapshots[0].chunk_count, 2);
    assert_eq!(
        citations[0].cited_digest.as_deref(),
        Some(snapshots[0].text_digest.as_str())
    );
    let sources = db
        .citation_source_metadata(
            &["zotero::paper".into()],
            &ReadScope::Space("Research".into()),
        )
        .await
        .unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].source_id, "zotero::paper");
    // Causal control: the same claim cannot pass using only the old prefix.
    db.conn
        .lock()
        .await
        .execute(
            "UPDATE memories SET content='Unrelated tail' WHERE id='chunk-1'",
            (),
        )
        .await
        .unwrap();
    assert!(check_write_citations(
        &db,
        &format!("{CLAIM} [1]."),
        &["zotero::paper".into()],
        &ReadScope::Space("Research".into())
    )
    .await
    .unwrap()
    .is_err());
}

#[tokio::test]
async fn citation_snapshot_saved_memory_checks_later_chunks_without_borrowing_rows() {
    let (db, _dir) = fixture().await;
    db.conn.lock().await.execute(
        "UPDATE memories SET source='memory',source_agent='codex' WHERE source_id='zotero::paper'",
        (),
    ).await.unwrap();
    let scope = ReadScope::Space("Research".into());
    let body = format!("{CLAIM} [1].");

    let locators = [("zotero::paper", "saved"), ("chunk-1", "row")];
    for (locator, page_id) in locators {
        let WriteCitations::Checked {
            citations_json,
            snapshots,
            ..
        } = check_write_citations(&db, &body, &[locator.into()], &scope)
            .await
            .unwrap()
            .unwrap()
        else {
            panic!("expected checked citations for {locator}")
        };
        let citations: Vec<wenlan_types::pages::PageCitation> =
            serde_json::from_str(&citations_json).unwrap();
        assert_eq!(citations.len(), 1);
        assert!(citations[0].shares_words());
        assert_eq!(citations[0].source_kind, "memory");
        assert_eq!(citations[0].locator, locator);
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].locator, locator);
        assert_eq!(snapshots[0].source, "memory");
        assert_eq!(snapshots[0].chunk_count, 2);
        create(&db, page_id, &body, Some(&citations_json), &snapshots)
            .await
            .unwrap();
        assert_eq!(citations[0].cited_version, Some(snapshots[0].version));
        assert_eq!(
            citations[0].cited_digest.as_deref(),
            Some(snapshots[0].text_digest.as_str())
        );
    }
    assert!(
        check_write_citations(&db, &body, &["chunk-0".into()], &scope)
            .await
            .unwrap()
            .is_err()
    );

    let scattered = CLAIM
        .split_whitespace()
        .map(|word| format!("{word} {}", "irrelevant background ".repeat(50)))
        .collect::<String>();
    db.conn
        .lock()
        .await
        .execute(
            "UPDATE memories SET content=?1 WHERE id='chunk-1'",
            libsql::params![scattered],
        )
        .await
        .unwrap();
    // Recheck sees the same words, but no one passage still supports the claim.
    let hash = crate::authorship::sentence_units(&body)[0].hash.clone();
    for (locator, page_id) in locators {
        assert!(check_write_citations(&db, &body, &[locator.into()], &scope)
            .await
            .unwrap()
            .is_err());
        crate::sentences::recheck_sentence(&db, page_id, &hash, None)
            .await
            .unwrap();
        let page = db.get_page(page_id).await.unwrap().unwrap();
        assert_eq!(page.citations[0].status, "unverified", "{locator}");
    }
}

#[tokio::test]
async fn citation_snapshot_one_memory_cannot_pool_rows_through_an_alias() {
    let (db, _dir) = fixture().await;
    db.conn
        .lock()
        .await
        .execute(
            "UPDATE memories SET source='memory',source_agent='codex', content=CASE chunk_index
            WHEN 0 THEN 'Neural retrieval background material'
            ELSE 'Calibration improves background material' END WHERE source_id='zotero::paper'",
            (),
        )
        .await
        .unwrap();
    let scope = ReadScope::Space("Research".into());
    for (markers, locators) in [
        ("[1]", vec!["zotero::paper".into()]),
        ("[1][2]", vec!["zotero::paper".into(), "chunk-1".into()]),
        ("[1][2]", vec!["chunk-0".into(), "chunk-1".into()]),
    ] {
        let body = format!("Neural retrieval calibration improves citation precision {markers}.");
        assert!(
            check_write_citations(&db, &body, &locators, &scope)
                .await
                .unwrap()
                .is_err(),
            "{locators:?}"
        );
    }
}

#[tokio::test]
async fn replacement_requires_both_endpoints_and_one_current_correction() {
    let (db, _dir) = super::super::tests::test_db().await;
    let conn = db.conn.lock().await;
    conn.execute(
        "INSERT INTO memories (id,source,source_id,title,content,chunk_index,chunk_type,last_modified,space,supersedes,supersede_mode,pending_revision)
         VALUES ('a','memory','old','Old','first',0,'text',1,'A',NULL,'hide',0),
                ('b','memory','new','New','second',0,'text',2,'B','old','hide',0),
                ('c','memory','proposal','Unapproved','third',0,'text',3,'B','old','hide',1)",
        (),
    ).await.unwrap();
    let global = &ReadScope::Global;
    assert_eq!(
        replacement_on(&conn, "old", global)
            .await
            .unwrap()
            .unwrap()
            .source_id,
        "new"
    );
    for space in ["A", "B"] {
        assert!(
            replacement_on(&conn, "old", &ReadScope::Space(space.into()))
                .await
                .unwrap()
                .is_none()
        );
    }
    for change in [
        "UPDATE memories SET held_reason='conflict' WHERE id='b'",
        "UPDATE memories SET pending_revision=0 WHERE id='c'",
        "UPDATE memories SET supersede_mode='evicted' WHERE id='a'",
        "UPDATE memories SET supersedes='new',pending_revision=0 WHERE id='c'",
    ] {
        conn.execute("SAVEPOINT changed", ()).await.unwrap();
        conn.execute(change, ()).await.unwrap();
        assert!(
            replacement_on(&conn, "old", global)
                .await
                .unwrap()
                .is_none(),
            "{change}"
        );
        conn.execute("ROLLBACK TO changed", ()).await.unwrap();
        conn.execute("RELEASE changed", ()).await.unwrap();
    }
}

#[tokio::test]
async fn citation_snapshot_refuses_wrong_space_and_mixed_chunk_generations() {
    for update in [
        "UPDATE memories SET space='Other' WHERE id='chunk-1'",
        "UPDATE memories SET version=2 WHERE id='chunk-1'",
        "UPDATE memories SET content_hash='hash-b' WHERE id='chunk-1'",
        "UPDATE memories SET chunk_index=2 WHERE id='chunk-1'",
        "UPDATE memories SET source='webpage' WHERE id='chunk-1'",
        "INSERT INTO memories (id,source,source_id,title,content,chunk_index,last_modified,supersedes,supersede_mode,pending_revision,chunk_type) VALUES ('hide','memory','replacement','new','hidden',0,11,'zotero::paper','hide',0,'text')",
    ] {
        let (db,_dir)=fixture().await;
        db.conn.lock().await.execute(update,()).await.unwrap();
        assert!(db.citation_sources(&["zotero::paper".into()],&ReadScope::Space("Research".into())).await.unwrap()[0].is_none(),"{update}");
    }
    let (db, _dir) = fixture().await;
    for body in [CLAIM.to_string(), format!("{CLAIM} [1].")] {
        assert!(check_write_citations(
            &db,
            &body,
            &["zotero::paper".into()],
            &ReadScope::Space("Other".into())
        )
        .await
        .is_err());
    }
}

#[tokio::test]
async fn citation_snapshot_distributed_tokens_and_tiny_tail_are_not_evidence() {
    let (db, _dir) = fixture().await;
    let scattered = CLAIM
        .split_whitespace()
        .map(|word| {
            format!(
                "{} {word} ",
                "irrelevant methodology background ".repeat(50)
            )
        })
        .collect::<String>();
    db.conn
        .lock()
        .await
        .execute(
            "UPDATE memories SET content=?1 WHERE id='chunk-1'",
            libsql::params![scattered],
        )
        .await
        .unwrap();
    assert!(check_write_citations(
        &db,
        &format!("{CLAIM} [1]."),
        &["zotero::paper".into()],
        &ReadScope::Space("Research".into())
    )
    .await
    .unwrap()
    .is_err());
}

#[tokio::test]
async fn citation_snapshot_check_to_create_update_and_stage_races_write_nothing() {
    let (db, _dir) = fixture().await;
    let (json, snapshots) = checked(&db).await;
    create(
        &db,
        "existing",
        "Original human-independent body",
        None,
        &[],
    )
    .await
    .unwrap();
    let before = db.get_page("existing").await.unwrap().unwrap();
    let source_revision = db
        .try_get_page_source_revision("existing")
        .await
        .unwrap()
        .unwrap();
    mutate(&db).await; // Not linked to existing, so its source_revision remains unchanged.
    assert_eq!(
        db.try_get_page_source_revision("existing")
            .await
            .unwrap()
            .unwrap(),
        source_revision
    );
    assert!(matches!(
        create(&db, "new", CLAIM, Some(&json), &snapshots).await,
        Err(WenlanError::Conflict(_))
    ));
    assert!(db.get_page("new").await.unwrap().is_none());
    let result = page_write_with_citation_snapshot(
        &db,
        PageWrite::AgentUpdate {
            page_id: "existing",
            req: wenlan_types::requests::UpdatePageRequest {
                content: format!("{CLAIM} [1]."),
                source_memory_ids: vec!["zotero::paper".into()],
                expected_version: Some(before.version),
                caller_id: None,
                operation_id: None,
            },
            agent: Some("test"),
            expected_source_revision: source_revision,
            knowledge_path: None,
            basis: super::super::BasisWrite::default(),
            citations: Some((json, "1 verified".into())),
        },
        &snapshots,
    )
    .await;
    assert!(
        matches!(result, Err(WenlanError::Conflict(_))),
        "{result:?}"
    );
    let after = db.get_page("existing").await.unwrap().unwrap();
    assert_eq!(
        (after.version, after.content),
        (before.version, before.content.clone())
    );
    assert!(matches!(
        db.link_page_sources_with_citation_snapshot(
            "existing",
            &["zotero::paper".into()],
            "same_title",
            &snapshots
        )
        .await,
        Err(WenlanError::Conflict(_))
    ));
    assert!(db
        .get_page("existing")
        .await
        .unwrap()
        .unwrap()
        .source_memory_ids
        .is_empty());
    let pending_before = db
        .scalar_for_test("SELECT COUNT(*) FROM memories WHERE pending_revision=1")
        .await;
    let result = crate::post_write::stage_page_revision_card_with_citation_snapshot(
        &db,
        &before,
        &format!("{CLAIM} [1]."),
        &["zotero::paper".into()],
        source_revision,
        "agent_refresh",
        Some("test"),
        None,
        &[],
        Some(&ReadScope::Space("Research".into())),
        &snapshots,
    )
    .await;
    assert!(
        matches!(result, Err(WenlanError::Conflict(_))),
        "{result:?}"
    );
    assert_eq!(
        db.scalar_for_test("SELECT COUNT(*) FROM memories WHERE pending_revision=1")
            .await,
        pending_before
    );
}

#[tokio::test]
async fn citation_snapshot_accept_rechecks_and_stores_verified_late_body() {
    let (db, _dir) = fixture().await;
    let (_, snapshots) = checked(&db).await;
    create(&db, "existing", "Original body", None, &[])
        .await
        .unwrap();
    let page = db.get_page("existing").await.unwrap().unwrap();
    let revision = db
        .try_get_page_source_revision("existing")
        .await
        .unwrap()
        .unwrap();
    let staged = crate::post_write::stage_page_revision_card_with_citation_snapshot(
        &db,
        &page,
        &format!("{CLAIM} [1]."),
        &["zotero::paper".into()],
        revision,
        "agent_refresh",
        Some("test"),
        None,
        &[],
        Some(&ReadScope::Space("Research".into())),
        &snapshots,
    )
    .await
    .unwrap();
    crate::post_write::accept_pending_revision_with_knowledge_path(
        &db,
        staged.revision_card_id.as_deref().unwrap(),
        "human",
        None,
    )
    .await
    .unwrap();
    let accepted = db.get_page("existing").await.unwrap().unwrap();
    assert_eq!(accepted.citations.len(), 1);
    assert!(accepted.citations[0].shares_words());
    assert_eq!(accepted.citations[0].source_kind, "memory");
}

#[tokio::test]
async fn citation_snapshot_chunk_row_ids_preserve_single_chunk_scope() {
    let (db, _dir) = fixture().await;
    for kind in ["file", "webpage"] {
        db.conn
            .lock()
            .await
            .execute("UPDATE memories SET source=?1", libsql::params![kind])
            .await
            .unwrap();
        let scope = ReadScope::Space("Research".into());
        let sources = db
            .citation_sources(&["chunk-0".into(), "chunk-1".into()], &scope)
            .await
            .unwrap();
        assert!(!sources[0].as_ref().unwrap().text.contains(CLAIM));
        assert!(sources[1].as_ref().unwrap().text.contains(CLAIM));
        assert_eq!(sources[1].as_ref().unwrap().snapshot.locator, "chunk-1");
        assert!(
            check_write_citations(&db, &format!("{CLAIM} [1]."), &["chunk-0".into()], &scope)
                .await
                .unwrap()
                .is_err()
        );
        assert!(
            check_write_citations(&db, &format!("{CLAIM} [1]."), &["chunk-1".into()], &scope)
                .await
                .unwrap()
                .is_ok()
        );
    }
}

#[tokio::test]
async fn citation_snapshot_human_changes_stage_whole_card_and_source_change_blocks_accept() {
    for (locked, change_source) in [(false, false), (false, true), (true, false), (true, true)] {
        let (db, _dir) = fixture().await;
        create(&db, "protected", "Original body", None, &[])
            .await
            .unwrap();
        crate::post_write::update_page(
            &db,
            "protected",
            wenlan_types::requests::UpdatePageRequest {
                content: "A person wrote this protected sentence. [1]".into(),
                source_memory_ids: vec![],
                expected_version: None,
                caller_id: None,
                operation_id: None,
            },
            "manual_edit",
            false,
            None,
            None,
        )
        .await
        .unwrap();
        db.set_page_citations(
            "protected",
            Some(
                &serde_json::json!([{
                    "occurrence":1,"marker":1,"source_kind":"memory","locator":"zotero::paper",
                    "score":0.0,"status":"unverified","scope":"sentence","disproven":true
                }])
                .to_string(),
            ),
        )
        .await
        .unwrap();
        db.set_page_review_required("protected", locked)
            .await
            .unwrap();
        let page = db.get_page("protected").await.unwrap().unwrap();
        let revision = db
            .try_get_page_source_revision("protected")
            .await
            .unwrap()
            .unwrap();
        let (json, snapshots) = checked(&db).await;
        let result = page_write_with_citation_snapshot(
            &db,
            PageWrite::AgentUpdate {
                page_id: "protected",
                req: wenlan_types::requests::UpdatePageRequest {
                    content: format!("{CLAIM} [1]."),
                    source_memory_ids: vec!["zotero::paper".into()],
                    expected_version: Some(page.version),
                    caller_id: None,
                    operation_id: None,
                },
                agent: Some("test"),
                expected_source_revision: revision,
                knowledge_path: None,
                basis: super::super::BasisWrite::default(),
                citations: Some((json, "1 verified".into())),
            },
            &snapshots,
        )
        .await
        .unwrap();
        assert!(
            result.gated && result.revision_card_id.is_some(),
            "{result:?}"
        );
        assert_eq!(
            db.get_page("protected").await.unwrap().unwrap().content,
            page.content
        );
        assert_eq!(
            db.scalar_for_test("SELECT COUNT(*) FROM sentence_history WHERE op='sentence.propose'")
                .await,
            0
        );
        if !change_source {
            crate::post_write::accept_pending_revision_with_knowledge_path(
                &db,
                result.revision_card_id.as_deref().unwrap(),
                "human",
                None,
            )
            .await
            .unwrap();
            let adopted = db.get_page("protected").await.unwrap().unwrap();
            assert_eq!(adopted.content, format!("{CLAIM} [1]."));
            assert_eq!(adopted.citations.len(), 1);
            assert!(adopted.citations[0].shares_words());
            assert!(db
                .pending_memory_revision_payload(result.revision_card_id.as_deref().unwrap())
                .await
                .unwrap()
                .is_none());
            continue;
        }
        mutate(&db).await;
        let accepted = crate::post_write::accept_pending_revision_with_knowledge_path(
            &db,
            result.revision_card_id.as_deref().unwrap(),
            "human",
            None,
        )
        .await;
        assert!(accepted.is_err());
        assert_eq!(
            db.get_page("protected").await.unwrap().unwrap().content,
            page.content
        );
        assert!(db
            .pending_memory_revision_payload(result.revision_card_id.as_deref().unwrap())
            .await
            .unwrap()
            .is_some());
    }
}

#[tokio::test]
async fn citation_snapshot_twenty_long_sources_record_bounded_window_timing() {
    let (db, _dir) = super::super::tests::test_db().await;
    let mut ids = Vec::new();
    let mut body = String::new();
    for i in 0..20 {
        let id = format!("paper-{i}");
        let suffix = char::from(b'a' + i as u8);
        let claim = format!("Study{suffix} retrieval{suffix} calibration{suffix} precision{suffix} evidence{suffix} context{suffix}");
        let text = format!(
            "{}\n{claim}",
            "Unrelated methodological background detail ".repeat(2500)
        );
        db.conn.lock().await.execute("INSERT INTO memories (id,source,source_id,title,content,chunk_index,last_modified,space,version,chunk_type) VALUES (?1,'file',?1,?1,?2,0,10,'Research',1,'text')",libsql::params![id.as_str(),text]).await.unwrap();
        body.push_str(&format!("{claim} [{}].\n\n", i + 1));
        ids.push(id);
    }
    body.push_str("Studya retrievala calibrationa precisiona evidencea contexta Studyb retrievalb calibrationb precisionb evidenceb contextb [1][2].");
    let started = std::time::Instant::now();
    let result = check_write_citations(&db, &body, &ids, &ReadScope::Space("Research".into()))
        .await
        .unwrap();
    eprintln!(
        "citation_snapshot_20_sources_100k_chars_elapsed_ms={}",
        started.elapsed().as_millis()
    );
    let WriteCitations::Checked { citations_json, .. } = result.unwrap() else {
        panic!("checked")
    };
    let citations: Vec<wenlan_types::pages::PageCitation> =
        serde_json::from_str(&citations_json).unwrap();
    assert_eq!(citations.len(), 22);
    assert!(citations.iter().all(|citation| citation.shares_words()));
    for (i, citation) in citations.iter().take(20).enumerate() {
        assert_eq!(citation.locator, ids[i]);
    }
    ids.swap(0, 1);
    let WriteCitations::Checked { citations_json, .. } =
        check_write_citations(&db, &body, &ids, &ReadScope::Space("Research".into()))
            .await
            .unwrap()
            .unwrap()
    else {
        panic!("checked")
    };
    let swapped: Vec<wenlan_types::pages::PageCitation> =
        serde_json::from_str(&citations_json).unwrap();
    assert_eq!(swapped[0].status, "unverified");
    assert_eq!(swapped[1].status, "unverified");
}

#[tokio::test]
async fn citation_snapshot_attach_preserves_indexed_ids_and_chunk_late_body() {
    let (db, _dir) = fixture().await;
    create(&db, "attached", "Existing prose", None, &[])
        .await
        .unwrap();
    let (_, snapshots) = checked(&db).await;
    db.link_page_sources_with_citation_snapshot(
        "attached",
        &["zotero::paper".into()],
        "same_title",
        &snapshots,
    )
    .await
    .unwrap();
    assert_eq!(
        db.get_page("attached")
            .await
            .unwrap()
            .unwrap()
            .source_memory_ids,
        vec!["zotero::paper"]
    );
    let sources = db
        .get_page_sources_scoped("attached", &ReadScope::Space("Research".into()))
        .await
        .unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].memory_source_id, "zotero::paper");
    db.conn
        .lock()
        .await
        .execute(
            "UPDATE memories SET content=?1 WHERE id='chunk-1'",
            libsql::params![format!("{} {CLAIM}", "Unrelated methods ".repeat(150))],
        )
        .await
        .unwrap();
    assert!(check_write_citations(
        &db,
        &format!("{CLAIM} [1]."),
        &["chunk-1".into()],
        &ReadScope::Space("Research".into())
    )
    .await
    .unwrap()
    .is_ok());
}

#[tokio::test]
async fn citation_snapshot_adjust_does_not_inherit_staged_verified_status() {
    for edited in [
        "The person chooses to keep this unrelated observation [1].".to_string(),
        format!("{CLAIM} [99] [1]."),
    ] {
        let (db, _dir) = fixture().await;
        let (_, snapshots) = checked(&db).await;
        create(&db, "adjusted", "Original body", None, &[])
            .await
            .unwrap();
        let page = db.get_page("adjusted").await.unwrap().unwrap();
        let revision = db
            .try_get_page_source_revision("adjusted")
            .await
            .unwrap()
            .unwrap();
        let proposed = format!("{CLAIM} [1].");
        let staged = crate::post_write::stage_page_revision_card_with_citation_snapshot(
            &db,
            &page,
            &proposed,
            &["zotero::paper".into()],
            revision,
            "agent_refresh",
            Some("test"),
            None,
            &[],
            Some(&ReadScope::Space("Research".into())),
            &snapshots,
        )
        .await
        .unwrap();
        crate::post_write::accept_pending_revision_edited_with_knowledge_path(
            &db,
            staged.revision_card_id.as_deref().unwrap(),
            "human",
            None,
            &wenlan_types::requests::RevisionAcceptEditRequest {
                expected_content: proposed,
                content: edited.clone(),
            },
        )
        .await
        .unwrap();
        let page = db.get_page("adjusted").await.unwrap().unwrap();
        assert_eq!(page.content, edited);
        assert!(page.citations.is_empty());
    }
}

#[tokio::test]
async fn citation_snapshot_recheck_preserves_legacy_folder_and_page_sources() {
    for page_source in [false, true] {
        let (db, _dir) = fixture().await;
        let locator = if page_source {
            create(&db, "basis-page", CLAIM, None, &[]).await.unwrap();
            "basis-page"
        } else {
            db.conn.lock().await.execute(
                "UPDATE memories SET source='memory',source_agent='folder' WHERE source_id='zotero::paper'", (),
            ).await.unwrap();
            "zotero::paper"
        };
        let body = format!("{CLAIM} [1].");
        let json = serde_json::json!([{"occurrence":1,"marker":1,"source_kind":"external_file",
            "locator":locator,"score":1.0,"status":"verified","scope":"sentence"}])
        .to_string();
        create(&db, "rechecked", &body, Some(&json), &[])
            .await
            .unwrap();
        let hash = crate::authorship::sentence_units(&body)[0].hash.clone();
        crate::sentences::recheck_sentence(&db, "rechecked", &hash, None)
            .await
            .unwrap();
        assert!(db.get_page("rechecked").await.unwrap().unwrap().citations[0].shares_words());
    }
}

#[tokio::test]
async fn citation_snapshot_recheck_uses_actual_document_mode_and_page_space_fence() {
    let (db, _dir) = fixture().await;
    let dispersed = CLAIM
        .split_whitespace()
        .map(|token| format!("{token} {}", "unrelated ".repeat(120)))
        .collect::<Vec<_>>()
        .join(" ");
    db.conn
        .lock()
        .await
        .execute(
            "UPDATE memories SET content=?1 WHERE source_id='zotero::paper'",
            libsql::params![dispersed],
        )
        .await
        .unwrap();
    let body = format!("{CLAIM} [1].");
    let json = serde_json::json!([{"occurrence":1,"marker":1,"source_kind":"memory",
        "locator":"zotero::paper","score":1.0,"status":"verified","scope":"sentence"}])
    .to_string();
    create(&db, "rechecked", &body, Some(&json), &[])
        .await
        .unwrap();
    let hash = crate::authorship::sentence_units(&body)[0].hash.clone();
    crate::sentences::recheck_sentence(&db, "rechecked", &hash, None)
        .await
        .unwrap();
    let page = db.get_page("rechecked").await.unwrap().unwrap();
    assert_eq!(page.citations[0].status, "unverified");
    let snapshots = db
        .citation_sources(
            &["zotero::paper".into()],
            &ReadScope::Space("Research".into()),
        )
        .await
        .unwrap()
        .into_iter()
        .map(|source| source.unwrap().snapshot)
        .collect::<Vec<_>>();
    db.conn
        .lock()
        .await
        .execute("UPDATE pages SET space='Other' WHERE id='rechecked'", ())
        .await
        .unwrap();
    assert!(!db
        .set_page_citations_at_page_version("rechecked", &json, page.version, &snapshots, None)
        .await
        .unwrap());
    assert_eq!(
        db.get_page("rechecked").await.unwrap().unwrap().citations[0].status,
        "unverified"
    );
}

#[tokio::test]
async fn manual_reference_retention_page_write_preserves_three_targets_unevaluated() {
    for variant in [
        "append", "rewrite", "claim", "marker", "add", "remove", "reorder",
    ] {
        let (db, _dir) = fixture().await;
        let ids = vec![
            "zotero::paper".to_string(),
            "zotero::paper-2".into(),
            "zotero::paper-3".into(),
        ];
        for id in &ids[1..] {
            db.conn.lock().await.execute(
                "INSERT INTO memories (id,source,source_id,title,content,chunk_index,last_modified,space,version,content_hash,source_agent,chunk_type)
                 VALUES (?1,'file',?1,'Paper',?2,0,10,'Research',7,'historical-hash','zotero','text')",
                libsql::params![id.as_str(), CLAIM.repeat(12)],
            ).await.unwrap();
        }
        let body = format!("{CLAIM} [1].\n\n{CLAIM} [2].\n\n{CLAIM} [3].\n\nMy interview plan.");
        let WriteCitations::Checked {
            citations_json,
            snapshots,
            ..
        } = check_write_citations(&db, &body, &ids, &ReadScope::Space("Research".into()))
            .await
            .unwrap()
            .unwrap()
        else {
            panic!("checked")
        };
        create(&db, "manual-ref", &body, Some(&citations_json), &snapshots)
            .await
            .unwrap();
        db.link_page_sources_with_citation_snapshot("manual-ref", &ids, "test", &snapshots)
            .await
            .unwrap();
        // Attaching sources intentionally invalidates the old map; seed the checked
        // complete map only after the fixture has its final source set.
        db.set_page_citations("manual-ref", Some(&citations_json))
            .await
            .unwrap();
        let before = db.get_page("manual-ref").await.unwrap().unwrap();
        assert_eq!(before.citations.len(), 3);
        assert!(before
            .citations
            .iter()
            .all(|citation| citation.shares_words()));
        let edited = match variant {
            "append" => format!("{body}\n\nA new interview question."),
            "rewrite" => body.replace("My interview plan.", "My revised interview plan."),
            "claim" => body.replacen("improves", "harms", 1),
            "add" => format!("{body}\n\nNew claim [1]."),
            "remove" => body.replacen("[1]", "", 1),
            "reorder" => body
                .replace("[1]", "[4]")
                .replace("[2]", "[1]")
                .replace("[4]", "[2]"),
            _ => body.replacen("[1]", "[2]", 1),
        };
        // Even an in-place source change cannot leave a fresh verified claim behind.
        mutate(&db).await;
        let result = crate::post_write::page_write(
            &db,
            PageWrite::UpdatePreservingSources {
                page_id: "manual-ref",
                req: wenlan_types::requests::UpdatePageRequest {
                    content: edited.clone(),
                    source_memory_ids: vec![],
                    expected_version: Some(before.version),
                    caller_id: None,
                    operation_id: None,
                },
                edited_by: "manual_edit",
                knowledge_path: None,
                basis: super::super::BasisWrite::default(),
            },
        )
        .await
        .unwrap();
        assert!(result.wrote);
        let after = db.get_page("manual-ref").await.unwrap().unwrap();
        assert_eq!(after.content, edited);
        assert_eq!(after.source_memory_ids, before.source_memory_ids);
        assert_eq!(db.get_page_sources("manual-ref").await.unwrap().len(), 3);
        if matches!(variant, "append" | "rewrite" | "claim") {
            assert_eq!(after.citations.len(), 3);
            for (old, new) in before.citations.iter().zip(&after.citations) {
                assert_eq!(new.occurrence, old.occurrence);
                assert_eq!(new.marker, old.marker);
                assert_eq!(new.locator, old.locator);
                assert_eq!(new.source_kind, old.source_kind);
                assert_eq!(new.cited_version, old.cited_version);
                assert_eq!(new.cited_digest, old.cited_digest);
                assert_eq!(new.status, "unevaluated");
                assert_eq!(new.score, 0.0);
                assert!(!new.disproven);
            }
            let view = crate::sentences::page_sentences(&db, "manual-ref")
                .await
                .unwrap();
            let cited: Vec<_> = view
                .sentences
                .iter()
                .filter(|sentence| !sentence.citations.is_empty())
                .collect();
            assert_eq!(cited.len(), 3);
            for sentence in &cited {
                assert_eq!(
                    sentence.evidence,
                    wenlan_types::authorship::EvidenceState::Unevaluated
                );
                assert!(!sentence
                    .weak
                    .contains(&wenlan_types::authorship::WeakReason::Unsupported));
                assert!(!sentence
                    .weak
                    .contains(&wenlan_types::authorship::WeakReason::Disproven));
                assert!(sentence
                    .citations
                    .iter()
                    .all(|citation| citation.status == "unevaluated" && !citation.disproven));
            }
            // The source really changed: retaining a target must not suppress true staleness.
            assert!(cited.iter().any(|sentence| sentence
                .weak
                .contains(&wenlan_types::authorship::WeakReason::Stale)));
            assert_eq!(
                db.scalar_for_test("SELECT citations IS NULL FROM pages WHERE id='manual-ref'")
                    .await,
                0
            );
        } else {
            let expected: &[u32] = match variant {
                "marker" => &[2, 2, 3],
                "add" => &[1, 2, 3, 1],
                "remove" => &[2, 3],
                "reorder" => &[2, 1, 3],
                _ => unreachable!(),
            };
            assert_eq!(after.citations.len(), expected.len());
            for (index, (citation, marker)) in after.citations.iter().zip(expected).enumerate() {
                let original = &before.citations[*marker as usize - 1];
                assert_eq!(citation.occurrence, index as u32 + 1);
                assert_eq!(citation.marker, *marker);
                assert_eq!(citation.locator, original.locator);
                assert_eq!(citation.cited_digest, original.cited_digest);
                assert_eq!(citation.status, "unevaluated");
                assert_eq!(citation.score, 0.0);
            }
            assert_eq!(
                db.scalar_for_test("SELECT citations IS NULL FROM pages WHERE id='manual-ref'")
                    .await,
                0
            );
        }
    }
}

#[tokio::test]
async fn a_supported_citation_with_code_is_checked() {
    use crate::citations::check_write_citations_keeping;
    let (db, _dir) = fixture().await;
    let scope = ReadScope::Space("Research".into());
    let conn = db.conn.lock().await;
    conn.execute("INSERT INTO memories (id,source,source_id,title,content,chunk_index,last_modified,space,version,chunk_type) VALUES ('retry','memory','retry','retry','Retry levels.',0,10,'Research',1,'text')", ()).await.unwrap();
    drop(conn);
    let ids = ["retry".to_string()];
    let code_write =
        "Retry levels.[1] See `x = arr[0]`.\n\n```python\nx = arr[0]\nvalues = [1]\n```";
    let Ok(WriteCitations::Checked {
        body,
        citations_json,
        ..
    }) = check_write_citations_keeping(&db, code_write, &ids, &scope, None, false)
        .await
        .unwrap()
    else {
        panic!("supported write with code must be checked");
    };
    assert_eq!(body, code_write);
    let records: Vec<wenlan_types::pages::PageCitation> =
        serde_json::from_str(&citations_json).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].marker, 1);
}

#[tokio::test]
async fn a_fenced_code_block_cannot_hide_an_unsupported_new_citation() {
    use crate::citations::{check_write_citations_keeping, PageAsItStands};
    let (db, _dir) = fixture().await;
    let scope = ReadScope::Space("Research".into());
    let (paper_json, _) = checked(&db).await;
    let mut moved = serde_json::from_str::<Vec<wenlan_types::pages::PageCitation>>(&paper_json)
        .unwrap()
        .remove(0);
    moved.occurrence = 1;
    moved.marker = 3;
    moved.locator = "moved".into();
    let conn = db.conn.lock().await;
    for (id, text, space) in [
        ("retry", "Retry levels.", "Research"),
        ("three", "Three retry levels.", "Research"),
        (
            "moved",
            "Interview notes say people forget their tags",
            "Other",
        ),
        ("coffee", "Coffee grows in Brazil.", "Research"),
    ] {
        conn.execute(
            "INSERT INTO memories (id,source,source_id,title,content,chunk_index,last_modified,space,version,chunk_type) VALUES (?1,'memory',?1,?1,?2,0,10,?3,1,'text')",
            libsql::params![id, text, space],
        ).await.unwrap();
    }
    drop(conn);
    let ids = ["retry", "three", "moved", "coffee"].map(String::from);
    let old = "Interview notes say people forget their tags [3].";
    let citations = [moved];
    let current = PageAsItStands {
        body: old,
        citations: &citations,
        source_ids: &ids,
        earlier: &[],
        other_spaces: None,
    };
    let edited = format!("{old}\n\n~~~python\n# Defaults\n\nlevels = [1, 2, 3]  # Retry levels.\n~~~\nMars has forests.[4]");
    let result = check_write_citations_keeping(&db, &edited, &ids, &scope, Some(current), false)
        .await
        .unwrap();
    assert!(
        result.is_err(),
        "the unsupported Mars claim must be refused"
    );

    let fenced = format!("~~~python\n\nMars has forests.[3]\n\n~~~\n\n{old}");
    let unwrapped = format!("Mars has forests.[3]\n\n{old}");
    let current = PageAsItStands {
        body: &fenced,
        citations: &citations,
        source_ids: &ids,
        earlier: &[],
        other_spaces: None,
    };
    let refused =
        check_write_citations_keeping(&db, &unwrapped, &ids, &scope, Some(current), false).await;
    assert!(
        matches!(refused, Err(WenlanError::Validation(message)) if message.starts_with("source_read_refused: positions=3 target=space;")),
        "code newly exposed as prose cannot inherit another sentence's citation"
    );
}

#[tokio::test]
async fn a_closing_fence_mark_cannot_hide_an_unsupported_citation() {
    let (db, _dir) = fixture().await;
    let ids = ["zotero::paper".to_string()];
    let scope = ReadScope::Space("Research".into());
    for fence in ["~~~", "```"] {
        let body = format!("{fence}\ncode\n{fence}[1]\n\nMars has forests.[1]");
        let result = check_write_citations(&db, &body, &ids, &scope)
            .await
            .unwrap();
        assert!(
            result.is_err(),
            "unsupported text after {fence} must be checked"
        );
    }
}

/// UX-WHO-2: a rewrite of a page that was read first is not refused because it
/// also cites a source its Space can no longer read, as long as the write
/// leaves the sentence citing it as it was. That sentence keeps its recorded
/// citation; a changed sentence citing the unreadable source is still refused,
/// and so is every other write.
#[tokio::test]
async fn a_rewrite_keeps_unchanged_sentences_citing_an_unreadable_source() {
    use crate::citations::{check_write_citations_keeping, PageAsItStands};
    let (db, _dir) = fixture().await;
    let scope = ReadScope::Space("Research".into());
    let (paper_json, _) = checked(&db).await;
    let paper: Vec<wenlan_types::pages::PageCitation> = serde_json::from_str(&paper_json).unwrap();
    // A second source the page cites, since moved to another Space.
    db.conn
        .lock()
        .await
        .execute(
            "INSERT INTO memories (id,source,source_id,title,content,chunk_index,last_modified,space,version,chunk_type)
             VALUES ('moved-0','memory','moved','Moved','Interview notes say people forget their tags',0,10,'Other',1,'text')",
            (),
        )
        .await
        .unwrap();
    let mut moved = paper[0].clone();
    moved.occurrence = 2;
    moved.marker = 2;
    moved.locator = "moved".into();
    moved.cited_version = Some(1);
    moved.cited_digest = Some("digest-at-v1".into());
    let current_citations = vec![paper[0].clone(), moved.clone()];
    let source_ids: Vec<String> = vec!["zotero::paper".into(), "moved".into()];
    let body = format!(
        "Status: draft.\n\n{CLAIM} [1].\n\nInterview notes say people forget their tags [2]."
    );
    let current = || PageAsItStands {
        body: &body,
        citations: &current_citations,
        source_ids: &source_ids,
        earlier: &[],
        other_spaces: None,
    };
    let asked = body.replace("Status: draft.", "Status: replaced by the new page.");

    // Without the page it replaces, the write is refused.
    let refused = check_write_citations_keeping(&db, &asked, &source_ids, &scope, None, false)
        .await
        .err()
        .expect("refused");
    assert!(refused.to_string().contains("positions=2 "), "{refused}");

    // With it, the one-line change lands, and both cited sentences, which
    // it left as they were, keep their records exactly.
    let Ok(WriteCitations::Checked {
        body: landed,
        citations_json,
        summary,
        snapshots,
    }) = check_write_citations_keeping(&db, &asked, &source_ids, &scope, Some(current()), false)
        .await
        .unwrap()
    else {
        panic!("expected checked citations");
    };
    assert_eq!(landed, asked);
    let citations: Vec<wenlan_types::pages::PageCitation> =
        serde_json::from_str(&citations_json).unwrap();
    assert_eq!(citations.len(), 2);
    assert_eq!(citations[0].locator, "zotero::paper");
    assert!(citations[0].shares_words());
    assert_eq!(
        serde_json::to_value(&citations[1]).unwrap(),
        serde_json::to_value(&moved).unwrap()
    );
    assert!(
        summary.contains("2 unchanged citations were kept"),
        "{summary}"
    );
    assert_eq!(snapshots.len(), 1, "only the readable source is fenced");

    // Changing the sentence that cites the moved source is still refused.
    let reworded = asked.replace("forget their tags", "never use tags");
    let refused =
        check_write_citations_keeping(&db, &reworded, &source_ids, &scope, Some(current()), false)
            .await
            .err()
            .expect("refused");
    assert!(refused.to_string().contains("positions=2 "), "{refused}");

    // So is a new unreadable source the page did not already have.
    let mut extra = source_ids.clone();
    extra.push("moved-elsewhere".into());
    let refused =
        check_write_citations_keeping(&db, &asked, &extra, &scope, Some(current()), false)
            .await
            .err()
            .expect("refused");
    assert!(refused.to_string().contains("positions=3 "), "{refused}");

    // A changed sentence citing a readable source is still checked: one that
    // its source does not support is refused.
    let unsupported = asked.replace(CLAIM, "Bananas grow fastest on the moon");
    assert!(check_write_citations_keeping(
        &db,
        &unsupported,
        &source_ids,
        &scope,
        Some(current()),
        false
    )
    .await
    .unwrap()
    .is_err());
}

/// UX-WHO-2: a page most of whose sentences don't match their sources can be
/// corrected one sentence at a time, as long as no more of them are left so.
#[tokio::test]
async fn a_page_with_many_weak_sentences_can_be_corrected_one_at_a_time() {
    use crate::citations::{check_write_citations_keeping, PageAsItStands};
    let (db, _dir) = fixture().await;
    let scope = ReadScope::Space("Research".into());
    let (paper_json, _) = checked(&db).await;
    let paper: Vec<wenlan_types::pages::PageCitation> = serde_json::from_str(&paper_json).unwrap();
    let source_ids: Vec<String> = vec!["zotero::paper".into()];
    // `Some(old)`: the writer read the page first. Returns how many citations
    // the page is left with that don't match, or `None` when refused.
    let write = |old: Option<&str>, text: &str| {
        let old = old.map(str::to_owned);
        let text = text.to_owned();
        let (db, ids, scope, paper) = (&db, &source_ids, &scope, &paper);
        async move {
            let count = old.as_ref().map_or(0, |old| old.matches("[1]").count());
            let records: Vec<_> = (1..=count)
                .map(|occurrence| wenlan_types::pages::PageCitation {
                    occurrence: occurrence as u32,
                    ..paper[0].clone()
                })
                .collect();
            let current = old.as_ref().map(|body| PageAsItStands {
                body,
                citations: &records,
                source_ids: ids,
                earlier: &[],
                other_spaces: None,
            });
            let result = check_write_citations_keeping(db, &text, ids, scope, current, false)
                .await
                .unwrap();
            match result {
                Ok(WriteCitations::Checked { citations_json, .. }) => {
                    let landed: Vec<wenlan_types::pages::PageCitation> =
                        serde_json::from_str(&citations_json).unwrap();
                    Some(landed.iter().filter(|c| !c.shares_words()).count())
                }
                Ok(_) => panic!("expected checked citations"),
                Err(_) => None,
            }
        }
    };
    let weak = "Bananas grow fastest on the moon [1].\n\nViolins need rosin in winter [1].\n\n\
                Trams run all night in Porto [1].";
    let (_, removed) = weak.split_once("\n\n").unwrap();
    let corrected = weak.replace("Bananas grow fastest on the moon", CLAIM);
    assert_eq!(write(Some(weak), removed).await, Some(2));
    assert_eq!(write(Some(weak), &corrected).await, Some(2));

    // Not for a writer that never read the page, nor with one more sentence
    // that doesn't match, nor with a number that points nowhere.
    assert_eq!(write(None, &corrected).await, None);
    let more = format!("{weak}\n\nCats sleep all day in Rome [1].");
    assert_eq!(write(Some(weak), &more).await, None);
    let nowhere = format!("{corrected}\n\nCats sleep [9].");
    assert_eq!(write(Some(weak), &nowhere).await, None);
    // Nor one that takes off the only sentence that does match.
    assert_eq!(write(Some(&corrected), removed).await, None);
    // A page above the bar has to stay above it, by its paragraphs too.
    let good = format!("{CLAIM}. That is a loose remark [1].");
    assert_eq!(write(Some(&good), "Bananas grow [1].").await, None);
    // Nor when a source the page cites is left out: how it stood is unknown.
    let other = "Bananas grow fastest on the moon [1].\n\nTrams run all night [2].";
    let records = [1, 2].map(|n| wenlan_types::pages::PageCitation {
        occurrence: n,
        marker: n,
        locator: ["zotero::paper", "gone"][n as usize - 1].into(),
        ..paper[0].clone()
    });
    let current = PageAsItStands {
        body: other,
        citations: &records,
        source_ids: &source_ids,
        earlier: &[],
        other_spaces: None,
    };
    let left_out = "Bananas grow fastest on the moon [1].";
    let result =
        check_write_citations_keeping(&db, left_out, &source_ids, &scope, Some(current), false);
    assert!(result.await.unwrap().is_err());
}
