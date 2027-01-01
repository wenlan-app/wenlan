// SPDX-License-Identifier: Apache-2.0
//! The nightly trust scan's report, and the one repair it offers by hand.
//!
//! - `GET /api/trust/scan`: the latest report (`report: null` before the
//!   first nightly run). Read only; the scan itself runs in the scheduler.
//! - `GET /api/pages/odd`: the AI-written pages that need a look right now,
//!   named with why; `wenlan lint` prints them.
//! - `POST /api/pages/{id}/citations/requeue`: put one page whose citation
//!   backfill gave up back in the backfill's queue. Never automatic: the
//!   person asks for it after reading the report.

use crate::error::ServerError;
use crate::route_registry::{get, post, TrackedRouter};
use crate::state::SharedState;
use axum::{
    extract::{Path, Query, State},
    response::Json,
};
use wenlan_types::odd_pages::OddPagesResponse;
use wenlan_types::trust_scan::{CitationRequeueResponse, TrustScanResponse};

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/trust/scan", get(handle_trust_scan))
        .route("/api/pages/odd", get(handle_odd_pages))
        .route(
            "/api/pages/{id}/citations/requeue",
            post(handle_requeue_citations),
        )
}

/// GET /api/trust/scan
pub async fn handle_trust_scan(
    State(state): State<SharedState>,
    view: crate::truth_guard::TruthView,
) -> Result<Json<TrustScanResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let mut report = wenlan_core::trust_scan::latest(&db).await?;
    if let Some(report) = &mut report {
        view.keep_open(&db, &mut report.damaged_pages, |row| &row.page.page_id)
            .await?;
        view.keep_open(&db, &mut report.cjk_losses, |row| &row.page.page_id)
            .await?;
        view.keep_open(&db, &mut report.source_mismatches, |row| &row.page.page_id)
            .await?;
        view.keep_open(&db, &mut report.sourceless_pages, |row| &row.page_id)
            .await?;
        view.keep_open(&db, &mut report.dangling_sources.pages, |row| &row.page_id)
            .await?;
        if let Some(rows) = &mut report.outside_edit_false_positives {
            view.keep_open(&db, rows, |row| &row.page.page_id).await?;
        }
        view.keep_open(&db, &mut report.backfill_give_ups, |row| &row.page.page_id)
            .await?;
    }
    Ok(Json(TrustScanResponse { report }))
}

#[derive(serde::Deserialize)]
pub struct OddPagesQuery {
    space: Option<String>,
}

/// GET /api/pages/odd
pub async fn handle_odd_pages(
    State(state): State<SharedState>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Query(query): Query<OddPagesQuery>,
) -> Result<Json<OddPagesResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(
        &db,
        query.space.as_deref(),
        header_space.as_deref(),
    )
    .await?;
    let mut found = wenlan_core::page_check::odd_pages(&db, &scope).await?;
    found.pages =
        wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, found.pages, |page| {
            page.page_id.as_str()
        })
        .await?;
    Ok(Json(found))
}

/// POST /api/pages/{id}/citations/requeue
pub async fn handle_requeue_citations(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<Json<CitationRequeueResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let requeued = db.requeue_citation_backfill(&id).await?;
    Ok(Json(CitationRequeueResponse {
        page_id: id,
        requeued,
    }))
}

#[cfg(test)]
#[path = "trust_scan_routes_test.rs"]
mod tests;
