use super::super::{
    routes::{
        route, sensitive_read_routes, Capability, Method, ScopeBinding, SelectionGate,
        SelectorPrecedence, UnknownScopePolicy,
    },
    CHANNEL_EPISODE_ID, CHANNEL_PAGE_ID, OBSERVABILITY_ID, RERANKER_ID, ROUTE_SCOPE_ID,
};
use crate::db::tests::test_db;
use crate::lint::context::{CancellationToken, LintClock};
use crate::lint::runner::LintRunner;
use std::collections::BTreeSet;
use wenlan_types::lint::{
    LintApplicability, LintMetricCode, LintMetricValue, LintOutcome, LintQuery,
};

#[test]
fn route_contract_records_observed_scope_and_trust_semantics() {
    let search = route(Method::Post, "/api/search").expect("search row");
    assert_eq!(
        search.selector_precedence,
        SelectorPrecedence::BodyThenHeader
    );
    assert_eq!(search.capability, Capability::CallerAssertedAgentTrust);
    assert_eq!(search.unknown_scope, UnknownScopePolicy::Rejected);
    assert!(!search.scope_contract_violation());

    let page_search = route(Method::Post, "/api/pages/search").expect("page search row");
    assert_eq!(
        page_search.selector_precedence,
        SelectorPrecedence::BodyThenHeader
    );
    assert!(!page_search.scope_contract_violation());

    for (path, gate) in [
        ("/api/memory/{id}/detail", SelectionGate::SingleId404),
        ("/api/memory/{id}/whole", SelectionGate::SingleId404),
        ("/api/memory/{id}/notes", SelectionGate::SingleId404),
        ("/api/memory/noted-by", SelectionGate::BatchFiltered),
        ("/api/memory/by-ids", SelectionGate::BatchFiltered),
        ("/api/memory/{id}/versions", SelectionGate::SingleId404),
        ("/api/chunks/{source_id}", SelectionGate::SingleId404),
        (
            "/api/webpage-chunks/{source_id}",
            SelectionGate::SingleId404,
        ),
    ] {
        let row = route(Method::Get, path).expect("direct read row");
        assert_eq!(row.selection_gate, gate);
        assert!(!row.scope_contract_violation());
    }

    let snapshot =
        route(Method::Get, "/api/snapshots/{id}/captures-with-content").expect("snapshot read row");
    assert_eq!(
        snapshot.selection_gate,
        SelectionGate::ParentCollectionFiltered
    );
    assert!(!snapshot.scope_contract_violation());
}

#[test]
fn route_catalog_freezes_exact_global_and_scoped_keys() {
    const GLOBAL: &[(Method, &str)] = &[
        (Method::Get, "/api/remote-link/status"),
        (Method::Post, "/api/import/ai-memory/session/next"),
        (Method::Post, "/api/steep/sentences/next"),
        (Method::Post, "/api/remote-link/notice/take"),
        (Method::Post, "/api/knowledge/folders"),
        (Method::Post, "/api/knowledge/folders/rename"),
        (Method::Post, "/api/knowledge/folders/delete"),
        (Method::Get, "/api/profile"),
        (Method::Get, "/api/agents"),
        (Method::Get, "/api/agents/{name}"),
        (Method::Get, "/api/memory/stats"),
        (Method::Get, "/api/spaces"),
        (Method::Get, "/api/spaces/default"),
        (Method::Get, "/api/sidebar/order"),
        (Method::Get, "/api/zotero/collections"),
        (Method::Get, "/api/zotero/items"),
        (Method::Get, "/api/zotero/sources/{id}/disconnect-preview"),
        (Method::Get, "/api/profile/narrative"),
        (Method::Get, "/api/knowledge/count"),
        (Method::Get, "/api/onboarding/milestones"),
        (Method::Get, "/api/import/state"),
        (Method::Get, "/api/import/batches/active"),
        (Method::Get, "/api/import/batches/{batch_id}/status"),
        (Method::Get, "/api/capture-stats"),
        (Method::Get, "/api/activity"),
        (Method::Get, "/api/trust/scan"),
        (Method::Get, "/api/decisions/domains"),
        (Method::Get, "/api/snapshots"),
        (Method::Get, "/api/palace/layout"),
        (Method::Get, "/api/skills/spaces/suggestions"),
        (Method::Get, "/api/skills/delivery"),
        (Method::Get, "/api/rules/setup/status"),
        (Method::Post, "/api/rules/setup/adopt"),
        (Method::Post, "/api/rules/setup/adopt/preview"),
        (Method::Post, "/api/rules/setup/use-shared-again"),
        (Method::Post, "/api/rules/setup/use-shared-again/preview"),
        (Method::Post, "/api/rules/setup/share"),
        (Method::Post, "/api/rules/setup/share/preview"),
        (Method::Post, "/api/rules/setup/restore"),
        (Method::Post, "/api/rules/setup/skill-updates"),
        (Method::Post, "/api/rules/setup/sync"),
        (Method::Get, "/api/rules/setup/shared-edits"),
        (Method::Post, "/api/rules/setup/shared-edits/decide"),
        (Method::Get, "/api/about-you"),
        (Method::Post, "/api/about-you/change"),
        (Method::Post, "/api/about-you/undo"),
        (Method::Post, "/api/rules/personal/show"),
        (Method::Post, "/api/rules/personal/propose"),
        (Method::Post, "/api/rules/web/suggest"),
        (Method::Post, "/api/rules/web/withdraw"),
        (Method::Get, "/api/rules/personal/overview"),
        (Method::Get, "/api/rules/personal/skills"),
        (Method::Post, "/api/rules/personal/skills/read"),
        (Method::Get, "/api/rules/personal/merge-pages"),
        (Method::Post, "/api/rules/personal/merge-pages"),
        (Method::Get, "/api/rules/personal/plan/{id}"),
        (Method::Post, "/api/rules/personal/apply"),
        (Method::Get, "/api/rules/personal/ai-tool/waiting"),
        (Method::Post, "/api/rules/personal/ai-tool/answer"),
        (Method::Post, "/api/rules/personal/ai-tool/undo"),
        (Method::Post, "/api/changes/told"),
        (Method::Get, "/api/rules/review/ai-tool/waiting"),
        (Method::Post, "/api/rules/review/ai-tool/answer"),
        (Method::Get, "/api/rules/personal/applied"),
        (Method::Post, "/api/rules/personal/applied/{id}/undo"),
        (Method::Get, "/api/rules/personal/history"),
        (Method::Get, "/api/rules/personal/history/{id}"),
        (Method::Post, "/api/rules/personal/history/{id}/propose"),
        (
            Method::Post,
            "/api/rules/personal/history/{id}/undo-bring-in",
        ),
        (Method::Get, "/api/rules/setup/review"),
        (Method::Post, "/api/rules/setup/review/dismiss-update"),
        (Method::Post, "/api/rules/setup/review/update-plan"),
        (Method::Post, "/api/rules/setup/review/take-update"),
        (Method::Post, "/api/rules/setup/review/undo-update"),
        (Method::Post, "/api/rules/setup/review"),
        (Method::Post, "/api/rules/setup/review/preview"),
        (Method::Post, "/api/rules/setup/settings/preview"),
        (Method::Post, "/api/team/ai-tool/question"),
        (Method::Post, "/api/team/ai-tool/answer"),
        (Method::Post, "/api/team/library/terminal"),
        (Method::Get, "/api/team/joined/library"),
        (Method::Get, "/api/team/joined/{team_id}/pages/{page_id}"),
        (Method::Get, "/api/team/library/draft"),
        (Method::Get, "/api/team/library/reach"),
        (Method::Get, "/api/team/library/spaces"),
        (Method::Get, "/api/team/library/sent"),
        (Method::Get, "/api/team/rules/shared"),
        (Method::Get, "/api/team/rules/received"),
        (Method::Post, "/api/team/rules/offer"),
        (Method::Post, "/api/team/rules/offer/{id}/withdraw"),
        (Method::Post, "/api/team/rules/share"),
        (Method::Post, "/api/team/rules/unshare"),
        (Method::Post, "/api/team/rules/locks"),
        (Method::Post, "/api/team/rules/unlock"),
        (Method::Get, "/api/team/skills/shared"),
        (Method::Post, "/api/team/skills/share"),
        (Method::Post, "/api/team/skills/unshare"),
        (Method::Post, "/api/team/skills/offers/{id}/decision"),
        (Method::Post, "/api/team/skills/offer"),
        (Method::Post, "/api/team/skills/offer/{id}/withdraw"),
        (Method::Post, "/api/team/rules/proposals"),
        (Method::Post, "/api/team/rules/propose"),
        (Method::Post, "/api/team/rules/proposals/{id}/decision"),
        (Method::Post, "/api/rules/setup/settings/apply"),
        (Method::Post, "/api/rules/setup/checkout"),
        (Method::Post, "/api/skills/registry/save"),
        (Method::Post, "/api/skills/registry/share"),
        (Method::Post, "/api/skills/registry/share/undo"),
        (Method::Post, "/api/skills/registry/share/dismiss"),
        (Method::Get, "/api/skills/registry/proposals"),
        (Method::Post, "/api/skills/registry/review"),
        (Method::Get, "/api/skills/registry/ai-tool/waiting"),
        (Method::Post, "/api/skills/registry/ai-tool/answer"),
        (Method::Post, "/api/skills/registry/withdraw"),
        (Method::Post, "/api/skills/registry/remove/preview"),
        (Method::Get, "/api/skills/suggestions"),
        (Method::Post, "/api/skills/suggestions/{id}/apply"),
        (Method::Post, "/api/skills/suggestions/{id}/dismiss"),
        (Method::Post, "/api/skills/suggestions/{id}/undo"),
    ];
    const SCOPED: &[(Method, &str)] = &[
        (Method::Post, "/api/spaces/{name}/wiki/rules/team"),
        (
            Method::Post,
            "/api/spaces/{name}/wiki/shared-rules/proposals",
        ),
        (Method::Post, "/api/spaces/{name}/wiki/shared-rules/propose"),
        (
            Method::Post,
            "/api/spaces/{name}/wiki/shared-rules/proposals/{id}/decision",
        ),
        (Method::Post, "/api/spaces/{name}/wiki/rules/proposals"),
        (
            Method::Post,
            "/api/spaces/{name}/wiki/rules/proposals/{id}/accept",
        ),
        (
            Method::Post,
            "/api/spaces/{name}/wiki/rules/proposals/{id}/dismiss",
        ),
        (Method::Get, "/api/refinery/queue"),
        (Method::Get, "/api/skills/rules"),
        (Method::Get, "/api/skills/record"),
        (Method::Post, "/api/pages/{id}/export-capture"),
        (Method::Get, "/api/pages/{id}/export-versions"),
        (Method::Get, "/api/pages/{id}/export-bundles/{bundle_id}"),
        (Method::Post, "/api/memory/relations/preserve"),
        (Method::Get, "/api/knowledge/folders"),
        (Method::Post, "/api/pages/{id}/move"),
        (Method::Post, "/api/search"),
        (Method::Post, "/api/context"),
        (Method::Post, "/api/brief"),
        (Method::Get, "/api/memory/recent"),
        (Method::Get, "/api/memory/unconfirmed"),
        (Method::Post, "/api/memory/search"),
        (Method::Post, "/api/memory/list"),
        (Method::Get, "/api/memory/nurture"),
        (Method::Get, "/api/memory/rejections"),
        (Method::Get, "/api/sources"),
        (Method::Get, "/api/sources/{id}/ai-changes"),
        (Method::Get, "/api/sources/{id}/unreadable-files"),
        (Method::Get, "/api/notes/proposals"),
        (Method::Get, "/api/notes/proposals/{id}"),
        (Method::Get, "/api/memory/pinned"),
        (Method::Get, "/api/retrievals/recent"),
        (Method::Get, "/api/home-stats"),
        (Method::Get, "/api/memory/{source_id}/enrichment-status"),
        (Method::Get, "/api/memory/{id}/revisions"),
        (Method::Get, "/api/indexed-files"),
        (Method::Get, "/api/chunks/{source_id}"),
        (Method::Get, "/api/zotero/documents"),
        (Method::Get, "/api/zotero/pdf"),
        (Method::Get, "/api/zotero/pdf-page"),
        (Method::Get, "/api/webpage-chunks/{source_id}"),
        (Method::Get, "/api/activities"),
        (Method::Get, "/api/tags"),
        (Method::Post, "/api/documents/{source_id}/tags"),
        (Method::Get, "/api/suggest-tags"),
        (Method::Get, "/api/memory/{id}/detail"),
        (Method::Get, "/api/memory/{id}/whole"),
        (Method::Get, "/api/memory/{id}/notes"),
        (Method::Get, "/api/memory/noted-by"),
        (Method::Get, "/api/memory/by-ids"),
        (Method::Get, "/api/memory/{id}/versions"),
        (Method::Get, "/api/decisions"),
        (Method::Post, "/api/check"),
        (Method::Post, "/api/check/context"),
        (Method::Get, "/api/brief/history"),
        (Method::Get, "/api/brief/history/{version}"),
        (Method::Get, "/api/brief/plain"),
        (Method::Get, "/api/sessions/{id}"),
        (Method::Get, "/api/things"),
        (Method::Get, "/api/things/points"),
        (Method::Get, "/api/things/{id}"),
        (Method::Get, "/api/things/{id}/map"),
        (Method::Get, "/api/conversations/search"),
        (Method::Get, "/api/sessions/{id}/lines"),
        (Method::Get, "/api/memories/{source_id}/said"),
        (Method::Get, "/api/briefing"),
        (Method::Get, "/api/memory/pending-revisions"),
        (Method::Get, "/api/memory/pending-revision/{source_id}"),
        (Method::Get, "/api/snapshots/{id}/captures"),
        (Method::Get, "/api/snapshots/{id}/captures-with-content"),
        (Method::Get, "/api/pages/recent"),
        (Method::Get, "/api/pages/recent-changes"),
        (Method::Get, "/api/changes/untold"),
        (Method::Get, "/api/pages"),
        (Method::Get, "/api/pages/odd"),
        (Method::Post, "/api/pages/search"),
        (Method::Post, "/api/pages/export"),
        (Method::Get, "/api/pages/orphan-links"),
        (Method::Get, "/api/pages/{id}"),
        (Method::Post, "/api/pages/drafts/{id}/publish"),
        (Method::Post, "/api/pages/{id}/export"),
        (Method::Post, "/api/pages/{id}/rename"),
        (Method::Post, "/api/pages/{id}/restore"),
        (Method::Post, "/api/pages/{id}/restore-version"),
        (Method::Post, "/api/pages/{id}/fix"),
        (Method::Post, "/api/pages/{id}/fix/source"),
        (Method::Post, "/api/pages/{id}/fix/source/undo"),
        (Method::Post, "/api/pages/{id}/space"),
        (Method::Get, "/api/pages/{id}/sources"),
        (Method::Get, "/api/pages/{id}/links"),
        (Method::Get, "/api/pages/{id}/revisions"),
        (Method::Get, "/api/pages/{id}/sessions"),
        (Method::Get, "/api/pages/basis-pending"),
        (Method::Get, "/api/pages/{id}/basis/{basis_id}/diff"),
        (Method::Get, "/api/pages/{id}/original"),
        (Method::Get, "/api/pages/{id}/look"),
        (Method::Get, "/api/pages/{id}/look/data"),
        (Method::Get, "/api/pages/{id}/files"),
        (Method::Get, "/api/pages/{id}/sentences"),
        (Method::Post, "/api/pages/{id}/sentences/propose"),
        (
            Method::Post,
            "/api/pages/{id}/sentences/proposals/{proposal_id}/accept",
        ),
        (
            Method::Post,
            "/api/pages/{id}/sentences/proposals/{proposal_id}/reject",
        ),
        (Method::Post, "/api/pages/{id}/sentences/recheck"),
        (Method::Post, "/api/pages/code-basis/recheck"),
        (Method::Post, "/api/pages/{id}/code-basis/cited"),
        (Method::Post, "/api/pages/{id}/code-basis/lines"),
        (Method::Get, "/api/steep/worklist"),
        (Method::Post, "/api/steep/claim"),
        (Method::Get, "/api/steep/new"),
        (Method::Post, "/api/steep/new/claim"),
        (Method::Post, "/api/steep/new/tasks"),
        (Method::Get, "/api/steep/new/set-aside"),
        (Method::Get, "/api/pages/{id}/map"),
        (Method::Post, "/api/memory/entities/list"),
        (Method::Post, "/api/memory/entities/query"),
        (Method::Post, "/api/memory/entities/search"),
        (Method::Get, "/api/memory/entities/{entity_id}"),
        (Method::Get, "/api/memory/graph"),
        (Method::Get, "/api/communities"),
        (Method::Get, "/api/communities/members"),
        (Method::Get, "/api/research/source-lifecycle"),
        (Method::Post, "/api/research/source-lifecycle"),
        (Method::Get, "/api/research/source-lifecycle/reference"),
        (Method::Get, "/api/research/disputes/{id}"),
        (Method::Post, "/api/research/disputes"),
        (Method::Post, "/api/research/disputes/{id}/decision"),
        (Method::Get, "/api/research/rules"),
        (Method::Post, "/api/research/rules"),
        (Method::Get, "/api/research/runs"),
        (Method::Post, "/api/research/runs"),
        (Method::Get, "/api/research/runs/{id}"),
        (Method::Post, "/api/research/runs/{id}"),
        (Method::Post, "/api/research/runs/{id}/read-source"),
        (Method::Get, "/api/research/classifications"),
        (Method::Post, "/api/research/classifications"),
        (Method::Post, "/api/research/merge-tags"),
        (Method::Get, "/api/source-annotations"),
        (Method::Post, "/api/source-annotations"),
    ];

    let rows = sensitive_read_routes().collect::<Vec<_>>();
    let keys = rows
        .iter()
        .map(|row| (row.method, row.path))
        .collect::<BTreeSet<_>>();
    let global = rows
        .iter()
        .filter(|row| row.scope_binding == ScopeBinding::Global)
        .map(|row| (row.method, row.path))
        .collect::<BTreeSet<_>>();
    let scoped = rows
        .iter()
        .filter(|row| row.scope_binding != ScopeBinding::Global)
        .map(|row| (row.method, row.path))
        .collect::<BTreeSet<_>>();

    // The GLOBAL/SCOPED set-equality asserts below already pin the exact
    // catalog; a literal row count here only added a second place to edit.
    assert_eq!(keys.len(), rows.len(), "duplicate sensitive route key");
    assert_eq!(global, GLOBAL.iter().copied().collect());
    assert_eq!(scoped, SCOPED.iter().copied().collect());
}

#[tokio::test]
async fn route_scope_result_is_derived_from_canonical_contract() {
    let (db, _tmp) = test_db().await;
    let report = run(&db, None).await;
    let result = check(&report, ROUTE_SCOPE_ID);
    let violations = super::super::routes::scope_contract_violations().collect::<Vec<_>>();
    let defects = violations.len() as u64;
    assert!(violations.is_empty());
    assert_eq!(defects, 0);
    assert_eq!(metric(result, LintMetricCode::AffectedRecords), defects);
}

#[tokio::test]
async fn page_serving_uses_retrieval_flag_not_projection_flag() {
    let (db, _tmp) = test_db().await;
    insert_memory(&db, "page-eligible", "work").await;
    let disabled = temp_env::async_with_vars(
        [("WENLAN_ENABLE_PAGE_CHANNEL", Some("0"))],
        run_with_projection(&db, false),
    )
    .await;
    let report = temp_env::async_with_vars(
        [("WENLAN_ENABLE_PAGE_CHANNEL", Some("1"))],
        run_with_projection(&db, false),
    )
    .await;
    let page = check(&report, CHANNEL_PAGE_ID);
    assert_eq!(page.outcome(), LintOutcome::Finding);
    assert_eq!(page.applicability(), LintApplicability::Applicable);
    assert_ne!(disabled.config_fingerprint(), report.config_fingerprint());
}

#[tokio::test]
async fn episode_liveness_uses_episode_specific_eligibility() {
    let (db, _tmp) = test_db().await;
    insert_memory_with_content(&db, "short", "work", "too short", 2).await;
    let conn = db.test_primary_session().await;
    conn.execute(
        "UPDATE memories SET source_text='one two three four five six seven eight' WHERE source_id='short'",
        (),
    )
    .await
    .expect("source text");
    drop(conn);
    let report = temp_env::async_with_vars(
        [("WENLAN_ENABLE_EPISODE_CHANNEL", Some("1"))],
        run(&db, None),
    )
    .await;
    let episode = check(&report, CHANNEL_EPISODE_ID);
    assert_eq!(metric(episode, LintMetricCode::EligibleRecords), 1);
    assert_eq!(episode.outcome(), LintOutcome::Finding);
}

#[tokio::test]
async fn telemetry_and_reranker_inventory_reports_observed_configuration() {
    let (db, _tmp) = test_db().await;
    let conn = db.test_primary_session().await;
    conn.execute(
        "INSERT INTO access_log (source_id,accessed_at) VALUES ('m',1)",
        (),
    )
    .await
    .expect("access row");
    conn.execute("INSERT INTO agent_activity (timestamp,agent_name,action,memory_ids,query,detail) VALUES (1,'agent','search','[]',NULL,'one')", ())
        .await
        .expect("activity row");
    drop(conn);
    let report =
        temp_env::async_with_vars([("WENLAN_RERANKER_MODE", Some("lite"))], run(&db, None)).await;
    let telemetry = check(&report, OBSERVABILITY_ID);
    assert_eq!(metric(telemetry, LintMetricCode::AccessTelemetryRows), 1);
    assert_eq!(
        metric(telemetry, LintMetricCode::AgentActivityTelemetryRows),
        1
    );
    assert_eq!(
        metric(telemetry, LintMetricCode::UnattributedServingChannels),
        2
    );
    let reranker = check(&report, RERANKER_ID);
    assert_eq!(metric(reranker, LintMetricCode::RerankerConfiguredPaths), 2);
    assert_eq!(
        metric(
            reranker,
            LintMetricCode::RerankerRuntimeReadinessUnavailable
        ),
        1
    );
}

pub(super) async fn run(
    db: &crate::db::MemoryDB,
    space: Option<&str>,
) -> wenlan_types::lint::LintReport {
    run_with_projection_and_space(db, false, space).await
}

async fn run_with_projection(
    db: &crate::db::MemoryDB,
    projection: bool,
) -> wenlan_types::lint::LintReport {
    run_with_projection_and_space(db, projection, None).await
}

async fn run_with_projection_and_space(
    db: &crate::db::MemoryDB,
    projection: bool,
    space: Option<&str>,
) -> wenlan_types::lint::LintReport {
    LintRunner::new(LintClock::fixed(), CancellationToken::new())
        .run(
            db,
            &LintQuery {
                profile: None,
                space: space.map(str::to_string),
            },
            None,
            projection,
        )
        .await
        .expect("lint report")
}

pub(super) fn check<'a>(
    report: &'a wenlan_types::lint::LintReport,
    id: &str,
) -> &'a wenlan_types::lint::LintCheckResult {
    report
        .checks()
        .iter()
        .find(|check| check.check_id() == id)
        .expect("check")
}

pub(super) fn metric(check: &wenlan_types::lint::LintCheckResult, code: LintMetricCode) -> u64 {
    check
        .metrics()
        .iter()
        .find_map(|metric| {
            (metric.code() == code).then(|| match metric.value() {
                LintMetricValue::Count { value } => *value,
                _ => 0,
            })
        })
        .expect("metric")
}

pub(super) async fn insert_memory(db: &crate::db::MemoryDB, id: &str, space: &str) {
    insert_memory_with_content(db, id, space, "one two three four five six seven eight", 8).await;
}

async fn insert_memory_with_content(
    db: &crate::db::MemoryDB,
    id: &str,
    space: &str,
    content: &str,
    words: i64,
) {
    let conn = db.test_primary_session().await;
    conn.execute(
        "INSERT INTO memories (id,content,source,source_id,title,chunk_index,last_modified,chunk_type,stability,supersede_mode,needs_reembed,memory_type,word_count,space,pending_revision,is_recap) VALUES (?1,?3,'memory',?1,?1,0,1,'text','new','hide',1,'fact',?4,?2,0,0)",
        libsql::params![id, space, content, words],
    ).await.expect("memory");
}
