// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;
use wenlan_server::sensitive_read_routes::{
    route, Method, ScopeBinding, SelectionGate, SelectorPrecedence, UnknownScopePolicy,
};

#[derive(Debug, Clone, Copy)]
pub struct ExpectedContract {
    pub method: Method,
    pub path: &'static str,
    pub precedence: SelectorPrecedence,
    pub binding: ScopeBinding,
    pub gate: SelectionGate,
}

pub const WAVE_1: &[ExpectedContract] = &[
    body(Method::Post, "/api/search"),
    body(Method::Post, "/api/context"),
    body(Method::Post, "/api/brief"),
    header(Method::Get, "/api/memory/recent"),
    header(Method::Get, "/api/memory/unconfirmed"),
    body(Method::Post, "/api/memory/search"),
    body(Method::Post, "/api/memory/list"),
    query(Method::Get, "/api/memory/nurture"),
    header(Method::Get, "/api/memory/pinned"),
];

pub const WAVE_2_RECORDS: &[ExpectedContract] = &[
    header_gate(
        Method::Get,
        "/api/memory/{source_id}/enrichment-status",
        SelectionGate::SingleId404,
    ),
    header_gate(
        Method::Get,
        "/api/memory/{id}/revisions",
        SelectionGate::SingleId404,
    ),
    header(Method::Get, "/api/indexed-files"),
    header_gate(
        Method::Get,
        "/api/chunks/{source_id}",
        SelectionGate::SingleId404,
    ),
    header_gate(Method::Get, "/api/suggest-tags", SelectionGate::SingleId404),
    header_gate(
        Method::Get,
        "/api/memory/{id}/detail",
        SelectionGate::SingleId404,
    ),
    header_gate(
        Method::Get,
        "/api/memory/{id}/whole",
        SelectionGate::SingleId404,
    ),
    header_gate(
        Method::Get,
        "/api/memory/{id}/notes",
        SelectionGate::SingleId404,
    ),
    header_gate(
        Method::Get,
        "/api/memory/noted-by",
        SelectionGate::BatchFiltered,
    ),
    header_gate(
        Method::Get,
        "/api/memory/by-ids",
        SelectionGate::BatchFiltered,
    ),
    header_gate(
        Method::Get,
        "/api/memory/{id}/versions",
        SelectionGate::SingleId404,
    ),
    query(Method::Get, "/api/decisions"),
    query(Method::Get, "/api/brief/history"),
    query_gate(
        Method::Get,
        "/api/brief/history/{version}",
        SelectionGate::SingleId404,
    ),
    query(Method::Get, "/api/brief/plain"),
    header(Method::Get, "/api/memory/pending-revisions"),
    header_gate(
        Method::Get,
        "/api/memory/pending-revision/{source_id}",
        SelectionGate::SingleId404,
    ),
];

pub const WAVE_3_PAGES: &[ExpectedContract] = &[
    page_header(Method::Get, "/api/pages/recent"),
    page_header(Method::Get, "/api/pages/recent-changes"),
    page_header(Method::Get, "/api/changes/untold"),
    page_query(Method::Get, "/api/pages"),
    page_query(Method::Get, "/api/pages/odd"),
    page_body(Method::Post, "/api/pages/search"),
    page_header(Method::Post, "/api/pages/export"),
    page_header(Method::Get, "/api/pages/orphan-links"),
    page_header_gate(Method::Get, "/api/pages/{id}", SelectionGate::SingleId404),
    page_header_gate(
        Method::Post,
        "/api/pages/{id}/export",
        SelectionGate::SingleId404,
    ),
    page_header_gate(
        Method::Post,
        "/api/pages/{id}/restore",
        SelectionGate::SingleId404,
    ),
    page_header_gate(
        Method::Post,
        "/api/pages/{id}/restore-version",
        SelectionGate::SingleId404,
    ),
    page_header_gate(
        Method::Post,
        "/api/pages/{id}/fix",
        SelectionGate::SingleId404,
    ),
    page_header_gate(
        Method::Post,
        "/api/pages/{id}/fix/source",
        SelectionGate::SingleId404,
    ),
    page_header_gate(
        Method::Post,
        "/api/pages/{id}/fix/source/undo",
        SelectionGate::SingleId404,
    ),
    page_header_gate(
        Method::Get,
        "/api/pages/{id}/sources",
        SelectionGate::ParentCollectionFiltered,
    ),
    page_header_gate(
        Method::Get,
        "/api/pages/{id}/links",
        SelectionGate::ParentCollectionFiltered,
    ),
    page_header_gate(
        Method::Get,
        "/api/pages/{id}/revisions",
        SelectionGate::ParentCollectionFiltered,
    ),
];

pub const WAVE_4_KNOWLEDGE: &[ExpectedContract] = &[
    entity_body(Method::Post, "/api/memory/entities/list"),
    entity_body(Method::Post, "/api/memory/entities/search"),
    entity_header_gate(
        Method::Get,
        "/api/memory/entities/{entity_id}",
        SelectionGate::SingleId404,
    ),
    entity_header(Method::Get, "/api/memory/graph"),
];

const fn body(method: Method, path: &'static str) -> ExpectedContract {
    expected(method, path, SelectorPrecedence::BodyThenHeader)
}

const fn query(method: Method, path: &'static str) -> ExpectedContract {
    expected(method, path, SelectorPrecedence::QueryThenHeader)
}

const fn query_gate(method: Method, path: &'static str, gate: SelectionGate) -> ExpectedContract {
    let mut contract = query(method, path);
    contract.gate = gate;
    contract
}

const fn header(method: Method, path: &'static str) -> ExpectedContract {
    expected(method, path, SelectorPrecedence::HeaderOnly)
}

const fn header_gate(method: Method, path: &'static str, gate: SelectionGate) -> ExpectedContract {
    let mut contract = header(method, path);
    contract.gate = gate;
    contract
}

const fn expected(
    method: Method,
    path: &'static str,
    precedence: SelectorPrecedence,
) -> ExpectedContract {
    ExpectedContract {
        method,
        path,
        precedence,
        binding: ScopeBinding::MemorySpace,
        gate: SelectionGate::NotApplicable,
    }
}

const fn page_body(method: Method, path: &'static str) -> ExpectedContract {
    page_expected(method, path, SelectorPrecedence::BodyThenHeader)
}

const fn page_query(method: Method, path: &'static str) -> ExpectedContract {
    page_expected(method, path, SelectorPrecedence::QueryThenHeader)
}

const fn page_header(method: Method, path: &'static str) -> ExpectedContract {
    page_expected(method, path, SelectorPrecedence::HeaderOnly)
}

const fn page_header_gate(
    method: Method,
    path: &'static str,
    gate: SelectionGate,
) -> ExpectedContract {
    let mut contract = page_header(method, path);
    contract.gate = gate;
    contract
}

const fn page_expected(
    method: Method,
    path: &'static str,
    precedence: SelectorPrecedence,
) -> ExpectedContract {
    ExpectedContract {
        method,
        path,
        precedence,
        binding: ScopeBinding::PageWorkspace,
        gate: SelectionGate::NotApplicable,
    }
}

const fn entity_body(method: Method, path: &'static str) -> ExpectedContract {
    entity_expected(method, path, SelectorPrecedence::BodyThenHeader)
}

const fn entity_header(method: Method, path: &'static str) -> ExpectedContract {
    entity_expected(method, path, SelectorPrecedence::HeaderOnly)
}

const fn entity_header_gate(
    method: Method,
    path: &'static str,
    gate: SelectionGate,
) -> ExpectedContract {
    let mut contract = entity_header(method, path);
    contract.gate = gate;
    contract
}

const fn entity_expected(
    method: Method,
    path: &'static str,
    precedence: SelectorPrecedence,
) -> ExpectedContract {
    ExpectedContract {
        method,
        path,
        precedence,
        binding: ScopeBinding::EntitySpace,
        gate: SelectionGate::NotApplicable,
    }
}

pub fn assert_wave_1_catalog_contract() {
    let keys = WAVE_1
        .iter()
        .map(|case| (case.method, case.path))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        keys.len(),
        9,
        "Wave 1 registry must contain nine unique keys"
    );

    for expected in WAVE_1 {
        let actual = route(expected.method, expected.path).expect("cataloged Wave 1 route");
        assert_eq!(
            actual.selector_precedence, expected.precedence,
            "{}",
            expected.path
        );
        assert_eq!(actual.scope_binding, expected.binding, "{}", expected.path);
        assert_eq!(actual.selection_gate, expected.gate, "{}", expected.path);
        assert_eq!(
            actual.unknown_scope,
            UnknownScopePolicy::Rejected,
            "{}",
            expected.path
        );
        assert!(!actual.scope_contract_violation(), "{}", expected.path);
    }
}

pub fn assert_wave_1_executed_keys(executed: impl IntoIterator<Item = (Method, &'static str)>) {
    let expected = WAVE_1
        .iter()
        .map(|case| (case.method, case.path))
        .collect::<BTreeSet<_>>();
    let executed = executed.into_iter().collect::<Vec<_>>();
    let unique = executed.iter().copied().collect::<BTreeSet<_>>();
    assert_eq!(
        unique.len(),
        executed.len(),
        "duplicate executed Wave 1 key"
    );
    assert_eq!(unique, expected, "executed Wave 1 key set drifted");
}

pub fn assert_wave_2_records_catalog_contract() {
    let keys = WAVE_2_RECORDS
        .iter()
        .map(|case| (case.method, case.path))
        .collect::<BTreeSet<_>>();
    assert_eq!(keys.len(), 17, "Wave 2 records must contain 17 unique keys");

    for expected in WAVE_2_RECORDS {
        let actual = route(expected.method, expected.path).expect("cataloged Wave 2 route");
        assert_eq!(
            actual.selector_precedence, expected.precedence,
            "{}",
            expected.path
        );
        assert_eq!(actual.scope_binding, expected.binding, "{}", expected.path);
        assert_eq!(actual.selection_gate, expected.gate, "{}", expected.path);
        assert_eq!(
            actual.unknown_scope,
            UnknownScopePolicy::Rejected,
            "{}",
            expected.path
        );
        assert!(!actual.scope_contract_violation(), "{}", expected.path);
    }
}

pub fn assert_wave_2_records_executed_keys(
    executed: impl IntoIterator<Item = (Method, &'static str)>,
) {
    let expected = WAVE_2_RECORDS
        .iter()
        .map(|case| (case.method, case.path))
        .collect::<BTreeSet<_>>();
    let executed = executed.into_iter().collect::<Vec<_>>();
    let unique = executed.iter().copied().collect::<BTreeSet<_>>();
    assert_eq!(unique.len(), executed.len(), "duplicate Wave 2 record key");
    assert_eq!(unique, expected, "executed Wave 2 record key set drifted");
}

pub fn assert_wave_3_pages_catalog_contract() {
    let keys = WAVE_3_PAGES
        .iter()
        .map(|case| (case.method, case.path))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        keys.len(),
        18,
        "Wave 3 Pages must contain eighteen unique keys"
    );

    for expected in WAVE_3_PAGES {
        let actual = route(expected.method, expected.path).expect("cataloged Wave 3 Page route");
        assert_eq!(
            actual.selector_precedence, expected.precedence,
            "{}",
            expected.path
        );
        assert_eq!(actual.scope_binding, expected.binding, "{}", expected.path);
        assert_eq!(actual.selection_gate, expected.gate, "{}", expected.path);
        assert_eq!(
            actual.unknown_scope,
            UnknownScopePolicy::Rejected,
            "{}",
            expected.path
        );
        assert!(!actual.scope_contract_violation(), "{}", expected.path);
    }
}

pub fn assert_wave_3_pages_executed_keys(
    executed: impl IntoIterator<Item = (Method, &'static str)>,
) {
    let expected = WAVE_3_PAGES
        .iter()
        .map(|case| (case.method, case.path))
        .collect::<BTreeSet<_>>();
    let executed = executed.into_iter().collect::<Vec<_>>();
    let unique = executed.iter().copied().collect::<BTreeSet<_>>();
    assert_eq!(unique.len(), executed.len(), "duplicate Wave 3 Page key");
    assert_eq!(unique, expected, "executed Wave 3 Page key set drifted");
}

pub fn assert_wave_4_knowledge_catalog_contract() {
    let keys = WAVE_4_KNOWLEDGE
        .iter()
        .map(|case| (case.method, case.path))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        keys.len(),
        4,
        "Wave 4 Knowledge must contain four unique keys"
    );

    for expected in WAVE_4_KNOWLEDGE {
        let actual = route(expected.method, expected.path).expect("cataloged Wave 4 route");
        assert_eq!(
            actual.selector_precedence, expected.precedence,
            "{}",
            expected.path
        );
        assert_eq!(actual.scope_binding, expected.binding, "{}", expected.path);
        assert_eq!(actual.selection_gate, expected.gate, "{}", expected.path);
        assert_eq!(
            actual.unknown_scope,
            UnknownScopePolicy::Rejected,
            "{}",
            expected.path
        );
        assert!(!actual.scope_contract_violation(), "{}", expected.path);
    }

    let rows = wenlan_server::sensitive_read_routes::sensitive_read_routes().collect::<Vec<_>>();
    // The source-annotation GET and POST routes add two PageWorkspace-scoped readers,
    // the basis-pending list and basis diff add two more, the code basis
    // recheck and cited-blob reads two, the session detail and page
    // sessions reads two, the steep worklist and claim two, and steep's new
    // material list, claim and organize tasks three. The vault note setting
    // and the note proposal list and detail add three Global readers. Page
    // restore adds one PageWorkspace-scoped single-id route. The palace
    // layout read adds one Global reader. The sentence view, proposal,
    // accept, reject and recheck routes add five more. The in-chat
    // decision check and its context read add two scoped readers, and a
    // kept original's provenance (`/api/pages/{id}/original`) one more.
    // The thing list and thing detail add two scoped readers, and a
    // thing's map one more. Conversation search and a conversation's
    // lines add two more. Protected relation creation adds one EntitySpace-scoped
    // route; the organization MCP integration covers its endpoint and source gates.
    // Zotero discovery adds one Global reader; document metadata, PDF and
    // atomic tagging add three MemorySpace readers. Night points adds one more.
    // Research adds 20 scoped contracts and two Global Zotero discovery /
    // disconnect-metadata contracts; their exact identities are enumerated.
    // Refinery queue is scoped for research payloads while preserving legacy
    // generic proposals; this moves one existing key from Global to scoped.
    // The conversation lines a memory was said in adds one more scoped reader.
    // The nightly trust scan report adds one Global reader. Moving a page
    // into a Space adds one PageWorkspace-scoped single-id route.
    // Restoring an earlier page version adds one PageWorkspace-scoped
    // single-id route. The list of note groups Automatic set aside adds one
    // more scoped reader. A Space's plain Brief lines add one more. A page's
    // look and the data it is drawn from add two more scoped readers.
    // A source's unreadable files add one Global reader. Existing-skill
    // suggestions (list, apply, dismiss, undo) stay Global; approved Space
    // rules and their borrowing record add two Space-scoped readers. How the
    // rules reach each AI tool adds one Global reader. The personal rules and
    // skills setup (adopt, preview, restore, skill updates, sync, review,
    // settings preview and apply, checkout, skill save, proposals, review,
    // review preview and status) adds fourteen Global routes; project and team rule proposals add seven
    // Space-scoped routes. Draft publish adds one PageWorkspace-scoped
    // single-id route. Reading the setup review list and dismissing a
    // skill-update card add two more Global routes. The person-key-gated team
    // publication review adds one more Global route. Sharing what a person
    // already has across tools (share and its preview) adds two more Global
    // routes. A code basis' lines then and now add one PageWorkspace-scoped
    // single-id route. Personal-rule plans and history add seven Global routes.
    // Previewing and declining the one-time page-rule move add two more.
    // Listing and deciding tool-file team edits add two more Global routes;
    // the person-key-gated team-library draft and Spaces reads add two more;
    // a member's person-only joined-team library and page reads add two more;
    // the team host's own Rules review (list, propose, decide) adds three more;
    // the read-only personal rules overview for the Rules page adds one more;
    // listing and reading the person's held skills add two more Global routes;
    // a web app's rule and skill suggestions add one more;
    // where the owner sent a personal page on its team adds one more;
    // one tool using the shared rules again (preview, apply) adds two more;
    // answering a waiting personal-rule offer inside the AI tool (waiting and
    // answer) adds two more Global routes; answering an AI tool's saved
    // skill there (waiting and answer) adds two more; showing and taking an
    // adopted skill's new version adds two more; undoing one Wenlan took adds one more;
    // the changes Wenlan made by itself and Undo of one (UX-SKILL-51) add two more;
    // the daemon-owned Remote Link status and control routes add two more;
    // the team owner's shared Rules read, share and take back add three more;
    // the team Rules a teammate's computer received adds one more;
    // previewing what removing a skill would take adds one more;
    // a teammate's offer to a team's Rules and taking one back add two more;
    // the team owner's shared skills read, share and stop add three more;
    // a teammate's skill offer, taking one back and the owner's decision
    // add three more. Sharing a skill across tools adds three Global
    // routes, and Undo of a Bring in adds one more; locking and unlocking a team rule add two. An AI tool and a web app taking
    // back their own waiting skill suggestions add two more. A rule review
    // listed and answered in the AI tool's question box adds two more.
    // Reading one memory whole adds one scoped reader. The Spaces the team
    // host's library holds, for its owner's status, add one more Global route.
    // The odd pages lint names add one scoped reader.
    // Fix now on a selected stretch of a page adds one scoped writer.
    // A conversation reading the AI tools' notes adds one more Global route.
    // The person's own order of the sidebar adds one more Global route.
    // Undo of an AI tool's own rule or skill change adds one more Global route.
    // The About you page read, change and undo add three more.
    // A page's originals, with the other pages that use them, add one scoped reader.
    // The question about a team change, and its answer, add two more Global routes.
    // What a fixed sentence came from, and its undo, add two scoped writers.
    assert_eq!(rows.len(), 257);
    assert_eq!(
        rows.iter()
            .filter(|row| row.scope_binding == ScopeBinding::Global)
            .count(),
        119
    );
    assert_eq!(
        rows.iter()
            .filter(|row| row.scope_binding != ScopeBinding::Global)
            .count(),
        138
    );
    assert_eq!(
        rows.iter()
            .filter(|row| row.scope_contract_violation())
            .count(),
        0
    );
}

pub fn assert_wave_4_knowledge_executed_keys(
    executed: impl IntoIterator<Item = (Method, &'static str)>,
) {
    let expected = WAVE_4_KNOWLEDGE
        .iter()
        .map(|case| (case.method, case.path))
        .collect::<BTreeSet<_>>();
    let executed = executed.into_iter().collect::<Vec<_>>();
    let unique = executed.iter().copied().collect::<BTreeSet<_>>();
    assert_eq!(
        unique.len(),
        executed.len(),
        "duplicate Wave 4 Knowledge key"
    );
    assert_eq!(
        unique, expected,
        "executed Wave 4 Knowledge key set drifted"
    );
}

pub fn assert_global_executed_keys(executed: impl IntoIterator<Item = (Method, &'static str)>) {
    let expected = wenlan_server::sensitive_read_routes::sensitive_read_routes()
        .filter(|row| row.scope_binding == ScopeBinding::Global)
        .map(|row| (row.method, row.path))
        .collect::<BTreeSet<_>>();
    let executed = executed.into_iter().collect::<Vec<_>>();
    let unique = executed.iter().copied().collect::<BTreeSet<_>>();

    assert_eq!(expected.len(), 119, "Global route catalog count drifted");
    assert_eq!(
        unique.len(),
        executed.len(),
        "duplicate Global behavior key"
    );
    assert_eq!(unique, expected, "executed Global behavior key set drifted");
}
