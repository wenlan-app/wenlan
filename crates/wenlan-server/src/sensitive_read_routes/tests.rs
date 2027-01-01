use super::{
    route, sensitive_read_routes, Capability, Method, ScopeBinding, SelectionGate,
    SelectorPrecedence, UnknownScopePolicy,
};
use std::collections::BTreeSet;

#[test]
fn canonical_matrix_is_unique_and_matches_observed_handler_contracts() {
    let rows = sensitive_read_routes().collect::<Vec<_>>();
    let keys = rows
        .iter()
        .map(|row| (row.method, row.path))
        .collect::<BTreeSet<_>>();
    assert_eq!(keys.len(), rows.len(), "duplicate sensitive read row");

    let search = route(Method::Post, "/api/search").expect("search");
    assert_eq!(
        search.selector_precedence,
        SelectorPrecedence::BodyThenHeader
    );
    assert_eq!(search.capability, Capability::CallerAssertedAgentTrust);
    assert_eq!(search.unknown_scope, UnknownScopePolicy::Rejected);
    assert!(!search.scope_contract_violation());

    let page_search = route(Method::Post, "/api/pages/search").expect("page search");
    assert_eq!(
        page_search.selector_precedence,
        SelectorPrecedence::BodyThenHeader
    );
    assert_eq!(page_search.scope_binding, ScopeBinding::PageWorkspace);
    assert_eq!(page_search.unknown_scope, UnknownScopePolicy::Rejected);
    assert!(!page_search.scope_contract_violation());

    for path in [
        "/api/home-stats",
        "/api/retrievals/recent",
        "/api/activities",
        "/api/tags",
    ] {
        let row = route(Method::Get, path).expect("derived projection row");
        assert_eq!(row.selector_precedence, SelectorPrecedence::HeaderOnly);
        assert_eq!(row.scope_binding, ScopeBinding::MemorySpace);
        assert_eq!(row.unknown_scope, UnknownScopePolicy::Rejected);
        assert!(!row.scope_contract_violation());
    }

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
        (
            "/api/memory/pending-revision/{source_id}",
            SelectionGate::SingleId404,
        ),
    ] {
        let row = route(Method::Get, path).expect("direct row");
        assert_eq!(row.selection_gate, gate);
        assert!(!row.scope_contract_violation());
    }
    for path in [
        "/api/snapshots/{id}/captures",
        "/api/snapshots/{id}/captures-with-content",
    ] {
        let row = route(Method::Get, path).expect("parent collection row");
        assert_eq!(row.selection_gate, SelectionGate::ParentCollectionFiltered);
        assert!(!row.scope_contract_violation());
    }
}

#[test]
fn canonical_matrix_freezes_exact_global_and_scoped_keys() {
    const GLOBAL: &[(Method, &str)] = &[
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
        // Remote Link: the person-key status read and the one-shot notice take.
        (Method::Get, "/api/remote-link/status"),
        (Method::Post, "/api/import/ai-memory/session/next"),
        (Method::Post, "/api/steep/sentences/next"),
        (Method::Post, "/api/remote-link/notice/take"),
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
        (Method::Get, "/api/rules/setup/shared-edits"),
        (Method::Post, "/api/rules/setup/shared-edits/decide"),
        (Method::Post, "/api/rules/setup/sync"),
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
        (Method::Post, "/api/team/ai-tool/question"),
        (Method::Post, "/api/team/ai-tool/answer"),
        (Method::Post, "/api/team/library/terminal"),
        (Method::Get, "/api/team/joined/library"),
        (Method::Get, "/api/team/joined/{team_id}/pages/{page_id}"),
        (Method::Get, "/api/team/library/reach"),
        (Method::Get, "/api/team/library/spaces"),
        (Method::Get, "/api/team/library/sent"),
        (Method::Post, "/api/team/rules/proposals"),
        (Method::Post, "/api/team/rules/propose"),
        (Method::Post, "/api/team/rules/proposals/{id}/decision"),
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
        (Method::Get, "/api/team/library/draft"),
        (Method::Post, "/api/rules/setup/settings/preview"),
        (Method::Post, "/api/rules/setup/settings/apply"),
        (Method::Post, "/api/rules/setup/checkout"),
        (Method::Post, "/api/skills/registry/save"),
        (Method::Post, "/api/skills/registry/withdraw"),
        (Method::Post, "/api/skills/registry/share"),
        (Method::Post, "/api/skills/registry/share/undo"),
        (Method::Post, "/api/skills/registry/share/dismiss"),
        (Method::Get, "/api/skills/registry/proposals"),
        (Method::Post, "/api/skills/registry/review"),
        (Method::Post, "/api/skills/registry/remove/preview"),
        (Method::Get, "/api/skills/registry/ai-tool/waiting"),
        (Method::Post, "/api/skills/registry/ai-tool/answer"),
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
        (Method::Get, "/api/skills/rules"),
        (Method::Get, "/api/skills/record"),
        (Method::Post, "/api/pages/{id}/export-capture"),
        (Method::Get, "/api/pages/{id}/export-versions"),
        (Method::Get, "/api/pages/{id}/export-bundles/{bundle_id}"),
        (Method::Get, "/api/refinery/queue"),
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
        (Method::Post, "/api/pages/{id}/export"),
        (Method::Post, "/api/pages/{id}/rename"),
        (Method::Post, "/api/pages/{id}/restore"),
        (Method::Post, "/api/pages/{id}/restore-version"),
        (Method::Post, "/api/pages/{id}/fix"),
        (Method::Post, "/api/pages/{id}/fix/source"),
        (Method::Post, "/api/pages/{id}/fix/source/undo"),
        (Method::Post, "/api/pages/{id}/space"),
        (Method::Post, "/api/pages/drafts/{id}/publish"),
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

    assert_eq!(keys.len(), rows.len(), "duplicate sensitive route key");
    assert_eq!(global, GLOBAL.iter().copied().collect());
    assert_eq!(scoped, SCOPED.iter().copied().collect());
    assert_eq!(
        rows.iter()
            .filter(|row| row.scope_contract_violation())
            .count(),
        0
    );
}

#[test]
fn every_canonical_sensitive_row_is_bound_by_router_construction() {
    let state = std::sync::Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState::default(),
    ));
    let _: crate::router::AppRouter = crate::router::build_router(state);
}
