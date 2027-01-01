// SPDX-License-Identifier: Apache-2.0
//! HTTP routes for the refinement queue surface (read + reject).
//!
//! Convergent with daemon-side `synthesis::refinement_queue::resolve_proposal`.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use std::sync::Arc;
use tokio::sync::RwLock;
use wenlan_core::synthesis::refinement_queue::{
    apply_refinement_with_decision, resolve_proposal, RefinementDecision, ResolveStatus,
};
use wenlan_types::requests::AcceptRefinementRequest;
use wenlan_types::responses::{
    AcceptRefinementResponse, ListRefinementsResponse, ProposalAction, RefinementPayload,
    RefinementProposalSummary, RejectRefinementResponse,
};

use crate::error::ServerError;
use crate::memory_routes::extract_agent_name;
use crate::route_registry::{get, post, TrackedRouter};
use crate::state::{ServerState, SharedState};

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/refinery/queue", get(handle_list_refinements))
        .route(
            "/api/refinery/queue/{id}/reject",
            post(handle_reject_refinement),
        )
        .route(
            "/api/refinery/queue/{id}/accept",
            post(handle_accept_refinement),
        )
}

#[derive(Debug, Deserialize)]
pub struct ListRefinementsQuery {
    pub space: Option<String>,
    pub action: Option<String>,
    pub limit: Option<usize>,
    /// Also list what Wenlan found and did not apply (anything that is not a
    /// decision, see `queue_lists`). Off by default: the queue is the person's
    /// decisions. Activity turns it on.
    #[serde(default)]
    pub include_found: bool,
}

pub async fn handle_list_refinements(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Query(q): Query<ListRefinementsQuery>,
) -> Result<Json<ListRefinementsResponse>, ServerError> {
    if let (Some(query), Some(header)) = (q.space.as_deref(), header_space.as_deref()) {
        if query.trim() != header.trim() {
            return Err(ServerError::BadRequest(
                "Review Space and header must agree".into(),
            ));
        }
    }
    let limit = q.limit.unwrap_or(500).min(500);

    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };

    let scope =
        crate::read_scope::effective_read_scope(&db, q.space.as_deref(), header_space.as_deref())
            .await?;
    let registered = registered_spaces(&db, &scope).await?;
    let mut pending = db
        .get_pending_refinements()
        .await
        .map_err(ServerError::from)?;
    keep_cards_in_scope(&db, &scope, &mut pending).await?;
    let bound_repair_reviews = if q.action.is_none() && !q.include_found {
        bound_repair_review_ids(&state).await
    } else {
        std::collections::HashSet::new()
    };

    let mut page_ids = Vec::new();
    for p in &pending {
        if p.status != "awaiting_review" {
            continue;
        }
        if let Some(raw) = p.payload.as_deref() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) {
                for key in ["left_page_id", "right_page_id", "page_id"] {
                    if let Some(id) = v.get(key).and_then(|x| x.as_str()) {
                        page_ids.push(id.to_string());
                    }
                }
            }
        }
    }
    // A card about a page the person stopped still lists, without its title.
    view.keep_open(&db, &mut page_ids, |id| id).await?;
    let page_titles = db
        .page_titles_by_id(&page_ids, &scope)
        .await
        .map_err(ServerError::from)?;

    let proposals: Vec<RefinementProposalSummary> = pending
        .into_iter()
        .filter(|p| p.status == "awaiting_review")
        .filter(|p| match &q.action {
            Some(a) => &p.action == a,
            None => q.include_found || queue_lists(&p.action, &p.id, &bound_repair_reviews),
        })
        .filter_map(|p| {
            let action = match parse_action(&p.action) {
                Some(a) => a,
                None => {
                    tracing::warn!(
                        proposal_id = %p.id,
                        action = %p.action,
                        "refinery: skipping proposal with unknown action variant"
                    );
                    return None;
                }
            };
            let mut payload =
                parse_payload_for_proposal(&p.id, &p.source_ids, p.payload.as_deref(), &p.action);
            fill_page_titles(&mut payload, &page_titles);
            if !crate::research_dispute_routes::scope_research_payload(
                &p.action,
                &mut payload,
                &registered,
            ) {
                return None;
            }
            if matches!(action, ProposalAction::LintRepairReview) && payload.is_none() {
                tracing::warn!(
                    proposal_id = %p.id,
                    "refinery: skipping malformed lint repair review payload"
                );
                return None;
            }
            Some(RefinementProposalSummary {
                action,
                payload,
                id: p.id,
                source_ids: p.source_ids,
                confidence: p.confidence,
                created_at: p.created_at,
            })
        })
        .take(limit)
        .collect();

    Ok(Json(ListRefinementsResponse { proposals }))
}

/// For a caller limited to one Space, drop every card that is not wholly about
/// that Space: each item it is about and each Space it names must be in it. A
/// card with no item to check (a word for the shared vocabulary) or one about
/// something with no Space of its own (a relation) is dropped too. Research
/// cards carry their Space and are checked by `scope_research_payload`.
async fn keep_cards_in_scope(
    db: &wenlan_core::db::MemoryDB,
    scope: &wenlan_core::read_scope::ReadScope,
    cards: &mut Vec<wenlan_core::db::RefinementProposal>,
) -> Result<(), ServerError> {
    if *scope == wenlan_core::read_scope::ReadScope::Global {
        return Ok(());
    }
    let ids: Vec<String> = cards.iter().flat_map(|c| c.source_ids.clone()).collect();
    let inside = db.ids_in_scope(&ids, scope).await?;
    cards.retain(|card| {
        if matches!(
            card.action.as_str(),
            "research_dispute" | "source_classification"
        ) {
            return true;
        }
        let names_only_this_space = !matches!(
            parse_payload(card.payload.as_deref(), &card.action),
            Some(RefinementPayload::CrossSpaceDiscovery { spaces, .. })
                if !spaces.iter().all(|space| scope.matches(Some(space)))
        );
        names_only_this_space
            && !card.source_ids.is_empty()
            && card.source_ids.iter().all(|id| inside.contains(id))
    });
    Ok(())
}

#[derive(Default, Deserialize)]
pub struct ReviewMutationQuery {
    pub space: Option<String>,
}
async fn classification_mutation_scope(
    db: &wenlan_core::db::MemoryDB,
    id: &str,
    query: Option<&str>,
    header: Option<&str>,
) -> Result<Option<wenlan_core::read_scope::ReadScope>, ServerError> {
    let proposal = db.get_refinement_proposal(id).await?;
    if proposal.is_none_or(|p| p.action != "source_classification") {
        return Ok(None);
    }
    if query.zip(header).is_some_and(|(a, b)| a.trim() != b.trim()) {
        return Err(ServerError::BadRequest(
            "Review Space and header must agree".into(),
        ));
    }
    let scope = crate::read_scope::effective_read_scope(db, query, header).await?;
    Ok(Some(scope))
}

/// Refuse to dismiss a card the caller's own review list would not show, as if
/// there were no such card.
async fn refuse_card_outside_space(
    db: &wenlan_core::db::MemoryDB,
    header_space: Option<&str>,
    id: &str,
) -> Result<(), ServerError> {
    let scope = crate::read_scope::effective_read_scope(db, None, header_space).await?;
    if scope == wenlan_core::read_scope::ReadScope::Global {
        return Ok(());
    }
    let mut cards: Vec<_> = db.get_refinement_proposal(id).await?.into_iter().collect();
    keep_cards_in_scope(db, &scope, &mut cards).await?;
    let registered = registered_spaces(db, &scope).await?;
    let visible = cards.iter().any(|card| {
        crate::research_dispute_routes::scope_research_payload(
            &card.action,
            &mut parse_payload(card.payload.as_deref(), &card.action),
            &registered,
        )
    });
    if visible {
        Ok(())
    } else {
        Err(ServerError::NotFound(format!("review card {id} not found")))
    }
}

/// The registered Spaces `scope` covers, id to name.
async fn registered_spaces(
    db: &wenlan_core::db::MemoryDB,
    scope: &wenlan_core::read_scope::ReadScope,
) -> Result<std::collections::HashMap<String, String>, ServerError> {
    Ok(db
        .list_spaces()
        .await?
        .into_iter()
        .filter(|space| scope.matches(Some(&space.name)))
        .map(|space| (space.id, space.name))
        .collect())
}

pub async fn handle_reject_refinement(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Query(query): Query<ReviewMutationQuery>,
    Path(id): Path<String>,
) -> Result<Json<RejectRefinementResponse>, ServerError> {
    let agent = extract_agent_name(&headers, None);

    let (db, maintenance_coordinator) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.maintenance_coordinator.clone(),
        )
    };
    // Rejection is a queue mutation. Acquire the immediate background fence
    // before resolving the row so a repair, pending verification, or live
    // analysis cannot race a dismissal through a separate DB connection.
    let _maintenance_guard = maintenance_coordinator
        .try_begin_save()
        .ok_or_else(|| ServerError::Conflict("repair_write_fence_conflict".to_string()))?;

    if let Some(scope) =
        classification_mutation_scope(&db, &id, query.space.as_deref(), header_space.as_deref())
            .await?
    {
        db.reject_research_classification(&id, &scope).await?;
        return Ok(Json(RejectRefinementResponse { id }));
    }
    refuse_card_outside_space(&db, header_space.as_deref(), &id).await?;
    let result = resolve_proposal(&db, &id, ResolveStatus::Dismissed, &agent)
        .await
        .map_err(ServerError::from)?;
    Ok(Json(RejectRefinementResponse { id: result.id }))
}

pub async fn handle_accept_refinement(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Query(query): Query<ReviewMutationQuery>,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<AcceptRefinementResponse>, ServerError> {
    crate::memory_routes::require_person_to_accept(&headers)?;
    let agent = extract_agent_name(&headers, None);

    let (db, maintenance_coordinator) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.maintenance_coordinator.clone(),
        )
    };
    let _maintenance_guard = maintenance_coordinator
        .try_begin_save()
        .ok_or_else(|| ServerError::Conflict("repair_write_fence_conflict".into()))?;

    let classification_scope =
        classification_mutation_scope(&db, &id, query.space.as_deref(), header_space.as_deref())
            .await?;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ClassificationEdit {
        action: String,
        changes: Vec<wenlan_types::research::SourceClassificationChange>,
    }
    if let Ok(edit) = serde_json::from_slice::<ClassificationEdit>(&body) {
        if edit.action != "classification_edit" {
            return Err(ServerError::BadRequest(
                "unknown classification action".into(),
            ));
        }
        db.accept_research_classifications(
            &id,
            &agent,
            Some(edit.changes),
            classification_scope
                .as_ref()
                .ok_or_else(|| ServerError::BadRequest("not a classification proposal".into()))?,
        )
        .await?;
        return Ok(Json(AcceptRefinementResponse {
            id,
            action_applied: "source_classification".into(),
        }));
    }
    let decision = parse_accept_decision(&body)?;
    if let Some(scope) = classification_scope {
        if !matches!(decision, RefinementDecision::Accept { .. }) {
            return Err(ServerError::BadRequest(
                "classification requires accept or edited adoption".into(),
            ));
        }
        db.accept_research_classifications(&id, &agent, None, &scope)
            .await?;
        return Ok(Json(AcceptRefinementResponse {
            id,
            action_applied: "source_classification".into(),
        }));
    }
    let outcome = apply_refinement_with_decision(&db, &id, &agent, decision)
        .await
        .map_err(ServerError::from)?;

    Ok(Json(AcceptRefinementResponse {
        id: outcome.id,
        action_applied: outcome.action_applied,
    }))
}

/// The actions the review queue can list. Shared with `activity_routes` so
/// "ready for review" has one rule.
pub(crate) fn parse_action(s: &str) -> Option<ProposalAction> {
    match s {
        "research_dispute" => Some(ProposalAction::ResearchDispute),
        "source_classification" => Some(ProposalAction::SourceClassification),
        "entity_merge" => Some(ProposalAction::EntityMerge),
        "relation_conflict" => Some(ProposalAction::RelationConflict),
        "detect_contradiction" => Some(ProposalAction::DetectContradiction),
        "suggest_entity" => Some(ProposalAction::SuggestEntity),
        "dedup_merge" => Some(ProposalAction::DedupMerge),
        "page_merge" => Some(ProposalAction::PageMerge),
        "cross_space_discovery" => Some(ProposalAction::CrossSpaceDiscovery),
        "page_keep_or_archive" => Some(ProposalAction::PageKeepOrArchive),
        "lint_repair_review" => Some(ProposalAction::LintRepairReview),
        "vocab_promote" => Some(ProposalAction::VocabPromote),
        _ => None,
    }
}

pub(crate) use wenlan_types::responses::is_review_decision;

/// Whether the default queue lists this row: a decision, or the Source repair
/// review a pending repair manifest is bound to (the only way to finish an
/// interrupted repair).
pub(crate) fn queue_lists(
    action: &str,
    id: &str,
    bound_repair_reviews: &std::collections::HashSet<String>,
) -> bool {
    is_review_decision(action)
        || (action == "lint_repair_review" && bound_repair_reviews.contains(id))
}

/// Review ids that a repair manifest awaiting verification is bound to. A
/// repair store that cannot be read counts as none: the row is then found,
/// not applied, rather than a failed listing.
pub(crate) async fn bound_repair_review_ids(
    state: &Arc<RwLock<ServerState>>,
) -> std::collections::HashSet<String> {
    let root = state.read().await.repair_root.clone();
    let Some(root) = root else {
        return Default::default();
    };
    let store = wenlan_core::repair::RepairArtifactStore::new(root);
    let ids = match store.pending_verification_manifest_ids() {
        Ok(ids) => ids,
        Err(error) => {
            tracing::warn!(%error, "refinery: repair store unreadable, no repair review is pending");
            return Default::default();
        }
    };
    ids.iter()
        .filter_map(|id| store.load_manifest(id).ok())
        .filter_map(|m| {
            m.source()
                .review_binding()
                .map(|b| b.review_id().to_string())
        })
        .collect()
}

fn parse_accept_decision(body: &[u8]) -> Result<RefinementDecision, ServerError> {
    if body.is_empty() {
        return Ok(RefinementDecision::Accept { notes: None });
    }
    let parsed: serde_json::Value = serde_json::from_slice(body)
        .map_err(|e| ServerError::BadRequest(format!("invalid accept body: {e}")))?;
    if parsed.as_object().is_some_and(serde_json::Map::is_empty) {
        return Ok(RefinementDecision::Accept { notes: None });
    }
    let request: AcceptRefinementRequest = serde_json::from_value(parsed)
        .map_err(|e| ServerError::BadRequest(format!("invalid accept body: {e}")))?;
    Ok(match request {
        AcceptRefinementRequest::Accept { notes } => RefinementDecision::Accept { notes },
        AcceptRefinementRequest::PickSpace { space, notes } => {
            RefinementDecision::PickSpace { space, notes }
        }
    })
}

/// Convert the raw daemon payload string into the typed wire enum.
///
/// Variant decode rules:
/// - `detect_contradiction` and `dedup_merge`: unit variants, return Some regardless of payload
/// - `suggest_entity`: raw string payload lifted into `name_hint`
/// - `entity_merge`, `relation_conflict`: JSON object payload; inject `action` tag.
///   Returns `None` if payload is malformed JSON or fails to deserialize.
/// - Unknown action: falls through to JSON-decode path; returns `None` for unknown shapes.
fn parse_payload(payload: Option<&str>, action: &str) -> Option<RefinementPayload> {
    match action {
        "detect_contradiction" => return Some(RefinementPayload::DetectContradiction),
        "dedup_merge" => return Some(RefinementPayload::DedupMerge),
        "suggest_entity" => {
            return Some(RefinementPayload::SuggestEntity {
                name_hint: payload.map(|s| s.to_string()),
            });
        }
        "vocab_promote" => {
            let raw = payload?;
            return serde_json::from_str::<RefinementPayload>(raw).ok();
        }
        _ => {}
    }

    let raw = payload?;
    let map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(raw).ok()?;
    let mut tagged = map;
    tagged.insert(
        "action".to_string(),
        serde_json::Value::String(action.to_string()),
    );
    serde_json::from_value(serde_json::Value::Object(tagged)).ok()
}

/// Names the pages a Review card is about, so the card needs no per-page fetch.
fn fill_page_titles(
    payload: &mut Option<RefinementPayload>,
    titles: &std::collections::HashMap<String, String>,
) {
    match payload {
        Some(RefinementPayload::PageMerge {
            left_page_id,
            right_page_id,
            left_title,
            right_title,
            ..
        }) => {
            *left_title = titles.get(left_page_id.as_str()).cloned();
            *right_title = titles.get(right_page_id.as_str()).cloned();
        }
        Some(RefinementPayload::PageKeepOrArchive {
            page_id,
            page_title,
            ..
        }) => *page_title = titles.get(page_id.as_str()).cloned(),
        _ => {}
    }
}

fn parse_payload_for_proposal(
    id: &str,
    source_ids: &[String],
    payload: Option<&str>,
    action: &str,
) -> Option<RefinementPayload> {
    if action == "lint_repair_review" {
        return wenlan_core::db::validate_lint_review_contract(id, source_ids, payload?).ok();
    }
    parse_payload(payload, action)
}

#[cfg(test)]
mod parse_payload_tests {
    use super::*;

    #[test]
    fn queue_lists_decisions_and_only_a_bound_repair_review() {
        use std::collections::HashSet;
        let none = HashSet::new();
        for decision in [
            "detect_contradiction",
            "relation_conflict",
            "page_merge",
            "page_keep_or_archive",
            "source_classification",
            "research_dispute",
        ] {
            assert!(queue_lists(decision, "x", &none), "{decision}");
        }
        for found in [
            "entity_merge",
            "vocab_promote",
            "suggest_entity",
            "dedup_merge",
            "cross_space_discovery",
            "lint_repair_review",
        ] {
            assert!(!queue_lists(found, "x", &none), "{found}");
        }
        let bound: HashSet<String> = ["lint_review_1".to_string()].into();
        assert!(queue_lists("lint_repair_review", "lint_review_1", &bound));
        assert!(!queue_lists("lint_repair_review", "lint_review_2", &bound));
        assert!(!queue_lists("entity_merge", "lint_review_1", &bound));
    }

    #[test]
    fn parses_entity_merge() {
        let raw = r#"{"existing_id":"e1","new_id":"e2","similarity":0.86}"#;
        let parsed = parse_payload(Some(raw), "entity_merge").unwrap();
        match parsed {
            RefinementPayload::EntityMerge {
                existing_id,
                new_id,
                similarity,
            } => {
                assert_eq!(existing_id, "e1");
                assert_eq!(new_id, "e2");
                assert!((similarity - 0.86).abs() < 1e-9);
            }
            _ => panic!("expected EntityMerge"),
        }
    }

    #[test]
    fn parses_relation_conflict_with_from_to() {
        let raw = r#"{"existing_id":"r1","new_id":"r2","from":"e_a","to":"e_b","old_type":"works_at","new_type":"founded"}"#;
        let parsed = parse_payload(Some(raw), "relation_conflict").unwrap();
        match parsed {
            RefinementPayload::RelationConflict { from, to, .. } => {
                assert_eq!(from, "e_a");
                assert_eq!(to, "e_b");
            }
            _ => panic!("expected RelationConflict"),
        }
    }

    #[test]
    fn detect_contradiction_unit_even_when_payload_none() {
        let parsed = parse_payload(None, "detect_contradiction").unwrap();
        assert!(matches!(parsed, RefinementPayload::DetectContradiction));
    }

    #[test]
    fn suggest_entity_lifts_raw_string_into_name_hint() {
        let parsed = parse_payload(Some("PostgreSQL"), "suggest_entity").unwrap();
        match parsed {
            RefinementPayload::SuggestEntity { name_hint } => {
                assert_eq!(name_hint.as_deref(), Some("PostgreSQL"));
            }
            _ => panic!("expected SuggestEntity"),
        }
    }

    #[test]
    fn dedup_merge_unit_with_no_payload() {
        let parsed = parse_payload(None, "dedup_merge").unwrap();
        assert!(matches!(parsed, RefinementPayload::DedupMerge));
    }

    #[test]
    fn parses_cross_space_discovery_payload() {
        let raw = r#"{"memory_count":3,"spaces":["personal","work"],"allowed_actions":["dismiss","pick_space"]}"#;
        let parsed = parse_payload(Some(raw), "cross_space_discovery").unwrap();
        match parsed {
            RefinementPayload::CrossSpaceDiscovery {
                memory_count,
                spaces,
                ..
            } => {
                assert_eq!(memory_count, 3);
                assert_eq!(spaces, vec!["personal".to_string(), "work".to_string()]);
            }
            _ => panic!("expected CrossSpaceDiscovery"),
        }
    }

    #[test]
    fn queue_payloads_carry_page_titles() {
        let titles: std::collections::HashMap<String, String> =
            [("pa".to_string(), "Alpha".to_string())].into();
        let mut merge = parse_payload(
            Some(
                r#"{"left_page_id":"pa","right_page_id":"pb","source_overlap":1,"source_overlap_ratio":0.5}"#,
            ),
            "page_merge",
        );
        fill_page_titles(&mut merge, &titles);
        let v = serde_json::to_value(&merge).unwrap();
        assert_eq!(v["left_title"], "Alpha");
        assert!(v.get("right_title").is_none());
        let mut keep = parse_payload(
            Some(r#"{"page_id":"pa","source_count":1,"allowed_actions":["dismiss"]}"#),
            "page_keep_or_archive",
        );
        fill_page_titles(&mut keep, &titles);
        assert_eq!(serde_json::to_value(&keep).unwrap()["page_title"], "Alpha");
    }

    #[test]
    fn parses_page_keep_or_archive_payload() {
        let raw =
            r#"{"page_id":"page_stub","source_count":1,"allowed_actions":["dismiss","accept"]}"#;
        let parsed = parse_payload(Some(raw), "page_keep_or_archive").unwrap();
        match parsed {
            RefinementPayload::PageKeepOrArchive {
                page_id,
                page_title,
                source_count,
                allowed_actions,
            } => {
                assert_eq!(page_id, "page_stub");
                assert_eq!(page_title, None);
                assert_eq!(source_count, 1);
                assert_eq!(
                    allowed_actions,
                    vec![
                        wenlan_types::responses::RefinementCardAction::Dismiss,
                        wenlan_types::responses::RefinementCardAction::Accept
                    ]
                );
            }
            _ => panic!("expected PageKeepOrArchive"),
        }
    }

    #[test]
    fn parses_lint_repair_review_action_and_payload() {
        assert_eq!(
            parse_action("lint_repair_review"),
            Some(ProposalAction::LintRepairReview)
        );

        let occurrence = wenlan_types::repair::RepairDigest::parse(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        )
        .unwrap();
        let source_ids = vec!["page-a".to_string()];
        let owner_binding_digest = wenlan_types::repair::RepairDigest::parse(
            "9564fbd4194ceeb40ff8305b376a6263acb872733009ce606dfd896d1c747d25",
        )
        .unwrap();
        let raw = serde_json::json!({
            "action": "lint_repair_review",
            "check_id": "pages.links.orphan_labels",
            "occurrence_digest": occurrence,
            "owner_binding_digest": owner_binding_digest,
            "issue": "Review the ambiguous target.",
            "choices": ["keep", "retarget", "remove"],
            "suggested_research_queries": ["Find the canonical page"]
        })
        .to_string();
        let parsed = parse_payload_for_proposal(
            "lint_review_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            &source_ids,
            Some(&raw),
            "lint_repair_review",
        )
        .unwrap();
        match parsed {
            RefinementPayload::LintRepairReview {
                check_id,
                owner_binding_digest,
                choices,
                suggested_research_queries,
                ..
            } => {
                assert_eq!(check_id, "pages.links.orphan_labels");
                assert_eq!(
                    owner_binding_digest.as_str(),
                    "9564fbd4194ceeb40ff8305b376a6263acb872733009ce606dfd896d1c747d25"
                );
                assert_eq!(choices, vec!["keep", "retarget", "remove"]);
                assert_eq!(suggested_research_queries, vec!["Find the canonical page"]);
            }
            _ => panic!("expected LintRepairReview"),
        }
    }

    #[test]
    fn lint_repair_review_payload_must_bind_id_and_source_owners_before_surfacing() {
        let occurrence = wenlan_types::repair::RepairDigest::parse(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        )
        .unwrap();
        let bound_source_ids = vec!["page-a".to_string()];
        let raw = serde_json::json!({
            "action": "lint_repair_review",
            "check_id": "pages.links.orphan_labels",
            "occurrence_digest": occurrence,
            "owner_binding_digest":
                "9564fbd4194ceeb40ff8305b376a6263acb872733009ce606dfd896d1c747d25",
            "issue": "Review the ambiguous target.",
            "choices": ["keep", "retarget", "remove"],
            "suggested_research_queries": []
        })
        .to_string();

        assert!(parse_payload_for_proposal(
            "lint_review_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            &bound_source_ids,
            Some(&raw),
            "lint_repair_review",
        )
        .is_none());
        assert!(parse_payload_for_proposal(
            "lint_review_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            &["page-b".to_string()],
            Some(&raw),
            "lint_repair_review",
        )
        .is_none());
        assert!(parse_payload_for_proposal(
            "lint_review_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            &bound_source_ids,
            Some(
                r#"{"action":"lint_repair_review","occurrence_digest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#,
            ),
            "lint_repair_review",
        )
        .is_none());
    }

    #[test]
    fn parses_pick_space_accept_body() {
        let decision = parse_accept_decision(
            br#"{"action":"pick_space","space":"work","notes":"keep it with engineering"}"#,
        )
        .unwrap();
        match decision {
            RefinementDecision::PickSpace { space, notes } => {
                assert_eq!(space, "work");
                assert_eq!(notes.as_deref(), Some("keep it with engineering"));
            }
            _ => panic!("expected PickSpace decision"),
        }
    }

    #[test]
    fn malformed_json_returns_none() {
        let parsed = parse_payload(Some("not json"), "entity_merge");
        assert!(
            parsed.is_none(),
            "malformed payload should decode to None, not crash"
        );
    }

    #[test]
    fn parse_action_unknown_returns_none() {
        assert!(super::parse_action("entity_split_v2").is_none());
        assert!(super::parse_action("").is_none());
    }
}

#[cfg(test)]
mod research_scope_tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    #[tokio::test]
    async fn classification_known_foreign_id_cannot_be_rejected() {
        let root = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(root.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        let a = db.create_space("A", None, false).await.unwrap();
        db.create_space("B", None, false).await.unwrap();
        let payload=serde_json::json!({"action":"source_classification","space_id":a.id,"run_id":"unused","rules_digest":"rules","changes":[]}).to_string();
        db.insert_refinement_proposal("foreign", "source_classification", &[], Some(&payload), 1.0)
            .await
            .unwrap();
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..Default::default()
        }));
        state.read().await.maintenance_coordinator.finish_recovery();
        let router = crate::router::build_router(state);
        for (action, body) in [
            ("reject", "{}"),
            ("accept", "{}"),
            ("accept", r#"{"action":"classification_edit","changes":[]}"#),
        ] {
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/refinery/queue/foreign/{action}"))
                        // The person's marker, so the lookup (not the
                        // person-only accept gate) answers.
                        .header(
                            wenlan_types::requests::CALLER_HEADER,
                            wenlan_types::requests::PERSON_CALLER_VALUE,
                        )
                        .header(
                            wenlan_types::requests::PERSON_KEY_HEADER,
                            crate::person_key::test_key(),
                        )
                        .header("x-wenlan-space", "B")
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                axum::http::StatusCode::NOT_FOUND,
                "known foreign ID {action} must be unavailable"
            );
            assert_ne!(
                db.get_refinement_proposal("foreign")
                    .await
                    .unwrap()
                    .unwrap()
                    .status,
                "dismissed"
            );
        }
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/refinery/queue/foreign/reject?space=A")
                    .header("x-wenlan-space", "B")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        let response = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/refinery/queue/foreign/reject?space=A")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert_eq!(
            db.get_refinement_proposal("foreign")
                .await
                .unwrap()
                .unwrap()
                .status,
            "dismissed"
        );
    }
}
