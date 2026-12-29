use super::{check, metric, run, run_at, source, NOW, QUEUE, SOURCE_CONFIG};
use crate::db::tests::test_db;
use crate::lint::test_support::assert_no_privacy_canaries;
use wenlan_types::lint::{LintMetricCode, LintOutcome};
use wenlan_types::sources::SyncStatus;

#[tokio::test]
async fn reclaimed_paused_row_retains_retry_diagnostics_and_is_valid() {
    let (db, _tmp) = test_db().await;
    db.enqueue_document("source", "document", Some("hash"))
        .await
        .unwrap();
    db.claim_next_pending().await.unwrap().unwrap();
    db.checkpoint_chunk("source", "document", 2).await.unwrap();
    db.mark_paused("source", "document", "transient", Some(0))
        .await
        .unwrap();
    let reclaimed = db.claim_next_pending().await.unwrap().unwrap();
    assert_eq!(reclaimed.status, "in_progress");
    assert_eq!(reclaimed.next_retry_at, Some(0));
    assert_eq!(reclaimed.error_detail.as_deref(), Some("transient"));

    let report = run_at(&db, &[], chrono::Utc::now().timestamp()).await;

    assert_eq!(check(&report, QUEUE).outcome(), LintOutcome::Pass);
    assert_eq!(
        metric(
            check(&report, QUEUE),
            LintMetricCode::OperationInvalidStates
        ),
        0
    );
}

#[tokio::test]
async fn source_config_failures_are_findings_with_redacted_evidence() {
    // Given
    let (db, _tmp) = test_db().await;
    let sources = vec![
        source(
            "duplicate",
            "/private/source/CANARY_IMPORT_7f31.md",
            SyncStatus::Active,
        ),
        source(
            "duplicate",
            "private-host-7f31.invalid",
            SyncStatus::Error("nested error at /private/CANARY_ERROR_7f31".into()),
        ),
    ];

    // When
    let report = run(&db, &sources).await;

    // Then
    let result = check(&report, SOURCE_CONFIG);
    assert_eq!(result.outcome(), LintOutcome::Finding);
    assert_eq!(
        metric(result, LintMetricCode::SourceInvalidConfigurations),
        2
    );
    assert_eq!(metric(result, LintMetricCode::SourceTerminalFailures), 1);
    assert_no_privacy_canaries(&serde_json::to_string(&report).unwrap());
}

#[tokio::test]
async fn source_snapshot_identity_is_canonical_and_semantically_complete() {
    let (db, _tmp) = test_db().await;
    let mut left = source("b", "", SyncStatus::Active);
    left.last_sync_errors = 1;
    let right = source("a", "/configured", SyncStatus::Paused);

    let first = run(&db, &[left.clone(), right.clone()]).await;
    let reordered = run(&db, &[right.clone(), left.clone()]).await;
    assert_eq!(first.config_fingerprint(), reordered.config_fingerprint());
    assert_eq!(
        check(&first, SOURCE_CONFIG).evidence(),
        check(&reordered, SOURCE_CONFIG).evidence()
    );

    let changed_id = run(&db, &[source("c", "", SyncStatus::Active), right.clone()]).await;
    let changed_path = run(&db, &[left.clone(), source("a", "", SyncStatus::Paused)]).await;
    let changed_status = run(&db, &[left, source("a", "/configured", SyncStatus::Active)]).await;
    for changed in [changed_id, changed_path, changed_status] {
        assert_ne!(first.config_fingerprint(), changed.config_fingerprint());
    }
}

#[tokio::test]
async fn retry_boundary_and_queue_ages_use_closed_buckets() {
    // Given
    let (db, _tmp) = test_db().await;
    let conn = db.test_primary_session().await;
    for (id, retry_at, enqueued_at) in
        [("active", NOW + 1, NOW - 10), ("expired", NOW, NOW - 3_600)]
    {
        conn.execute(
            "INSERT INTO document_enrichment_queue
             (source_id,file_path,status,last_completed_chunk,attempt_count,next_retry_at,error_detail,enqueued_at,updated_at)
             VALUES (?1,?1,'paused',0,1,?2,'CANARY_ENV_VALUE_7f31',?3,?3)",
            libsql::params![id, retry_at, enqueued_at],
        ).await.unwrap();
    }
    conn.execute(
        "INSERT INTO document_enrichment_queue
         (source_id,file_path,status,last_completed_chunk,attempt_count,enqueued_at,updated_at)
         VALUES ('old','old','pending',-1,0,?1,?1)",
        libsql::params![NOW - 604_800],
    )
    .await
    .unwrap();
    drop(conn);

    // When
    let report = run(&db, &[]).await;

    // Then
    let result = check(&report, QUEUE);
    assert_eq!(result.outcome(), LintOutcome::Finding);
    assert_eq!(metric(result, LintMetricCode::OperationActiveRetries), 1);
    assert_eq!(metric(result, LintMetricCode::OperationExpiredRetries), 1);
    assert_eq!(metric(result, LintMetricCode::OperationAgeUnderHour), 1);
    assert_eq!(metric(result, LintMetricCode::OperationAgeOneTo24Hours), 1);
    assert_eq!(
        metric(result, LintMetricCode::OperationAgeSevenDaysOrMore),
        1
    );
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains("\"age_seconds\""));
    assert_no_privacy_canaries(&json);
}

#[tokio::test]
async fn queue_affected_records_count_unique_rows() {
    let (db, _tmp) = test_db().await;
    db.test_primary_session().await.execute(
        "INSERT INTO document_enrichment_queue
         (source_id,file_path,status,last_completed_chunk,attempt_count,next_retry_at,error_detail,enqueued_at,updated_at)
         VALUES ('one','one','paused',-2,1,?1,'error',?2,?2)",
        libsql::params![NOW, NOW - 10],
    ).await.unwrap();

    let report = run(&db, &[]).await;
    let result = check(&report, QUEUE);
    assert_eq!(metric(result, LintMetricCode::ObservedRecords), 1);
    assert_eq!(metric(result, LintMetricCode::AffectedRecords), 1);
    assert_eq!(metric(result, LintMetricCode::OperationExpiredRetries), 1);
    assert_eq!(metric(result, LintMetricCode::OperationInvalidStates), 1);
}

/// A file too short to read, and files waiting for a model that was never
/// chosen, are how a healthy new library looks.
#[tokio::test]
async fn files_left_out_or_waiting_for_a_model_are_not_findings() {
    let (db, _tmp) = test_db().await;
    for (file, trouble) in [("read.md", None), ("odd.md", Some("no title found"))] {
        db.enqueue_document("source", file, Some("hash"))
            .await
            .unwrap();
        db.claim_next_pending_for_provider(false)
            .await
            .unwrap()
            .unwrap();
        db.defer_document_enrichment_until_provider("source", file, 1, "hash", trouble)
            .await
            .unwrap();
    }
    db.test_primary_session()
        .await
        .execute(
            "INSERT INTO document_enrichment_queue
             (source_id,file_path,status,last_completed_chunk,attempt_count,error_detail,enqueued_at,updated_at)
             VALUES ('source','short.md','done',-1,0,'extracted text too short',?1,?1)",
            libsql::params![NOW],
        )
        .await
        .unwrap();

    let report = run_at(&db, &[], chrono::Utc::now().timestamp()).await;
    let result = check(&report, QUEUE);
    assert_eq!(metric(result, LintMetricCode::ObservedRecords), 3);
    assert_eq!(result.outcome(), LintOutcome::Pass);
}

#[tokio::test]
async fn internal_ledgers_have_owners_but_still_validate_checkpoints() {
    use crate::db::skill_grow::NightlySkillBudget;
    use crate::lint::context::{CancellationToken, LintClock};
    use crate::lint::runner::LintRunner;
    use wenlan_types::lint::{LintProfile, LintQuery};

    let (db, _tmp) = test_db().await;
    db.set_nightly_skill_budget(&NightlySkillBudget {
        local_date: "2026-01-01".into(),
        calls: 1,
    })
    .await
    .unwrap();
    db.set_ai_memory_decided(
        "import",
        "file",
        &crate::db::ai_memory_import::Decided::Already,
    )
    .await
    .unwrap();
    db.upsert_sync_state("skills-extra", "lookalike", 0, "value")
        .await
        .unwrap();
    db.upsert_sync_state("configured", "file", 0, "value")
        .await
        .unwrap();
    for (owner, key, mtime, value) in [
        ("skills", "", 0, "value"),
        ("skills", "bad-mtime", -1, "value"),
        ("ai-memory", "bad-hash", 0, ""),
        ("ai-memory", "future", 0, "value"),
    ] {
        db.upsert_sync_state(owner, key, mtime, value)
            .await
            .unwrap();
    }
    let now = chrono::Utc::now().timestamp();
    db.test_primary_session()
        .await
        .execute(
            "UPDATE source_sync_state SET last_synced_at = ?1 WHERE file_path = 'future'",
            libsql::params![now + 3600],
        )
        .await
        .unwrap();
    let sources = [source("configured", "/configured", SyncStatus::Active)];
    let general = run_at(&db, &sources, now).await;
    let deep = LintRunner::new(LintClock::fixed_at(now), CancellationToken::new())
        .with_sources(&sources)
        .run(
            &db,
            &LintQuery {
                profile: Some(LintProfile::Deep),
                space: None,
            },
            None,
            false,
        )
        .await
        .unwrap();
    let general_check = check(&general, SOURCE_CONFIG);
    let deep_check = check(&deep, "operations.source_lifecycle_residue");
    assert_eq!(
        (
            metric(general_check, LintMetricCode::SourceInvalidConfigurations),
            metric(deep_check, LintMetricCode::DeepLifecycleResidueRecords)
        ),
        (5, 1),
    );
    assert_eq!(
        metric(general_check, LintMetricCode::SourceSyncCheckpoints),
        8
    );
    assert_eq!(deep_check.coverage().denominator(), 4);
    assert_eq!(general_check.outcome(), LintOutcome::Finding);
    assert_eq!(deep_check.outcome(), LintOutcome::Finding);
}
