// SPDX-License-Identifier: Apache-2.0
//! Axum router construction — wires all HTTP and WebSocket routes.

use crate::lifecycle::ShutdownHandle;
pub use crate::route_registry::AppRouter;
use crate::route_registry::{get, TrackedRouter};
use crate::state::SharedState;
use crate::{
    activity_routes, activity_tag_routes, ambient_routes, brief_routes, briefing_routes,
    check_routes, code_basis_routes, community_routes, config_routes, decisions_routes,
    entity_graph_routes, import_routes, indexed_files_routes, ingest_routes, knowledge_routes,
    lint_routes, memory_detail_routes, memory_revision_routes, memory_routes, onboarding_routes,
    outbox_routes, page_basis_routes, page_files_routes, page_map_routes, page_routes,
    palace_routes, pinned_memory_routes, profile_agents_routes, profile_narrative_routes,
    refinery_routes, repair_read_routes, repair_routes, repo_wiki_routes, routes, security,
    session_routes, skill_grow, snapshot_routes, source_annotation_routes, source_routes,
    spaces_routes, steep_new_routes, steep_routes, telemetry_routes, things_routes, truth_guard,
    websocket,
};
use axum::response::IntoResponse;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use wenlan_core::truth_manifest::Builder;

/// Build the shared application router with all routes.
pub fn build_router(state: SharedState) -> AppRouter {
    let shutdown = {
        state
            .try_read()
            .expect("build_router requires unlocked initial ServerState")
            .shutdown
            .clone()
    };
    build_router_with_shutdown(state, shutdown)
}

/// Build the router with an out-of-band lifecycle handle. The daemon uses this
/// form so `/api/shutdown` never waits behind the workload-state lock.
pub fn build_router_with_shutdown(state: SharedState, shutdown: ShutdownHandle) -> AppRouter {
    // Reflect CORS only for Wenlan's own page and desktop app so they can read
    // responses; every other origin is refused. The real protection
    // is `security::guard_local_only` below — this just stops browsers from
    // exposing responses to other pages. Native clients (app/CLI/MCP over
    // reqwest) send no Origin and are unaffected.
    let cors = CorsLayer::new()
        .allow_origin(allow_wenlan_origin())
        .allow_methods(Any)
        .allow_headers(Any);

    let router = repair_read_routes::register_recovery(repair_routes::register(
        lint_routes::register(TrackedRouter::new(Builder::Main)),
    ));
    let router = routes::register(router);
    let router = ambient_routes::register(router);
    let router = brief_routes::register(router);
    let router = outbox_routes::register(router);
    let router = community_routes::register(router);
    let router = ingest_routes::register(router);
    let router = crate::web_fetch_routes::register(router);
    let router = activity_routes::register(router);
    let router = import_routes::register(router);
    let router = memory_routes::register_core(router);
    let router = entity_graph_routes::register_writes(router);
    let router = profile_agents_routes::register(router);
    let router = entity_graph_routes::register_reads(router);
    let router = spaces_routes::register_core(router);
    let router = page_routes::register(router);
    let router = page_basis_routes::register(router);
    let router = crate::sentence_routes::register(router);
    let router = code_basis_routes::register(router);
    let router = page_files_routes::register(router);
    let router = crate::original_routes::register(router);
    let router = crate::page_look_routes::register(router);
    let router = repo_wiki_routes::register(router);
    let router = steep_routes::register(router);
    let router = steep_new_routes::register(router);

    let router = page_map_routes::register(router);
    let router = palace_routes::register(router);

    let router = memory_revision_routes::register_history(router);
    let router = refinery_routes::register(router);
    let router = source_routes::register(router);
    let router = source_annotation_routes::register(router);
    let router = crate::research_routes::register(router);
    let router = crate::page_export_routes::register(router);
    let router = crate::research_dispute_routes::register(router);
    let router = crate::source_lifecycle_routes::register(router);
    let router = config_routes::register(router);
    let router = indexed_files_routes::register(router);
    let router = entity_graph_routes::register_crud(router);
    let router = spaces_routes::register_extended(router);
    let router = activity_tag_routes::register(router);
    let router = crate::untold_routes::register(router);
    let router = memory_detail_routes::register(router);
    let router = decisions_routes::register(router);
    let router = check_routes::register(router);
    let router = briefing_routes::register(router);
    let router = profile_narrative_routes::register(router);
    let router = pinned_memory_routes::register(router);
    let router = memory_revision_routes::register_pending(router);
    let router = snapshot_routes::register(router);
    let router = page_routes::register_manual_edit(router);
    let router = knowledge_routes::register(router);
    let router = crate::file_bytes::register(router);
    let router = crate::note_routes::register(router);
    let router = onboarding_routes::register(router);
    let router = websocket::register(router);
    let router = session_routes::register(router);
    let router = skill_grow::register(router);
    let router = crate::rulesync_routes::register(router);
    let router = crate::rulesync_checkout::register(router);
    let router = crate::rulesync_settings_routes::register(router);
    let router = crate::skill_registry_routes::register(router);
    let router = crate::rulesync_registry::register(router);
    let router = things_routes::register(router);
    let router = crate::conversation_routes::register(router);
    let router = telemetry_routes::register(router);
    let router = crate::theme_routes::register(router);
    let router = crate::trust_scan_routes::register(router);
    let router = crate::team_routes::register(router);
    let router = crate::person_key::register(router);
    let router = crate::remote_link_routes::register(router);
    let router = crate::folder_check_routes::register(router);
    let router = crate::about_you_routes::register(router);
    let router = crate::github_sign_in_routes::register(router);
    let router = crate::github_folder_routes::register(router);
    let router = crate::github_library_routes::register(router);
    let router = crate::account_routes::register(router);

    router
        .finish()
        // Static files read no user data and therefore do not belong in the
        // data-reading route inventory. The same local-browser guard wraps them.
        .fallback(crate::web_static::handle)
        // Innermost of the three, and `route_layer` rather than `layer`: it
        // resolves the route's marker shape from `MatchedPath`, which only
        // exists after routing.
        .route_layer(axum::middleware::from_fn_with_state(
            truth_guard::TruthGuardState {
                state: state.clone(),
                builder: Builder::Main,
            },
            truth_guard::guard,
        ))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::team_actor::guard_private_memory,
        ))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::space_header::guard_space_id,
        ))
        // Only the person may make a request the table gives to them.
        .route_layer(axum::middleware::from_fn(crate::who_may::gate))
        // After the person gate has said who is asking: a tool the person
        // turned off gets no answer and changes nothing.
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::agent_presence::refuse_a_tool_turned_off,
        ))
        // The person marker counts only next to the person key; the key
        // itself never reaches a handler.
        .layer(axum::middleware::from_fn(crate::person_key::gate))
        .layer(axum::middleware::from_fn(finish_saves))
        .layer(cors)
        // Outermost: reject cross-origin browser traffic before CORS/handlers.
        .layer(axum::middleware::from_fn(security::guard_local_only))
        .layer(axum::Extension(shutdown))
        .with_state(state)
}

/// CORS answers for the origins `security::guard_local_only` lets in.
fn allow_wenlan_origin() -> AllowOrigin {
    AllowOrigin::predicate(|origin, parts| {
        let host = parts
            .headers
            .get(axum::http::header::HOST)
            .and_then(|v| v.to_str().ok());
        origin
            .to_str()
            .is_ok_and(|origin| crate::security::origin_is_wenlan(origin, host))
    })
}

/// Runs a save in its own task, so it finishes when the client goes away (a
/// reload during a save, an AI tool that stops waiting). Stopped halfway, the
/// database could hold a page's new text while its file was put back to the
/// old, and the same save sent again would not find the first one. A claim or
/// a wait for the next question is not here: it is for its caller alone.
async fn finish_saves(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let path = req.uri().path();
    let saves = !req.method().is_safe()
        && (path.starts_with("/api/pages")
            || path.ends_with("/update-page")
            || path == "/api/steep/commit"
            || path == "/api/steep/new/commit"
            || path == "/api/steep/new/organize"
            || path == "/api/memory/store"
            || path.starts_with("/api/memory/revision/"));
    if !saves {
        return next.run(req).await;
    }
    match tokio::spawn(next.run(req)).await {
        Ok(response) => response,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Build the fail-closed router used while one exact repair owns the writer
/// fence. Preparation and every ordinary product mutation stay unreachable;
/// the process can only inspect health, rerun lint, apply the approved
/// manifest, and verify its receipts.
pub fn build_repair_router(state: SharedState) -> AppRouter {
    let cors = CorsLayer::new()
        .allow_origin(allow_wenlan_origin())
        .allow_methods(Any)
        .allow_headers(Any);

    repair_read_routes::register_recovery(repair_read_routes::register(
        repair_routes::register_execution(lint_routes::register(TrackedRouter::new(
            Builder::Repair,
        ))),
    ))
    .route("/api/health", get(routes::handle_health))
    .route("/api/status", get(routes::handle_status))
    .route(
        "/api/setup/status",
        get(crate::config_routes::handle_get_setup_status),
    )
    .finish_restricted()
    .route_layer(axum::middleware::from_fn_with_state(
        truth_guard::TruthGuardState {
            state: state.clone(),
            builder: Builder::Repair,
        },
        truth_guard::guard,
    ))
    // A tool the person turned off gets nothing from the repair routes either.
    .route_layer(axum::middleware::from_fn_with_state(
        state.clone(),
        crate::agent_presence::refuse_a_tool_turned_off,
    ))
    .layer(axum::middleware::from_fn(crate::person_key::gate))
    .layer(cors)
    .layer(axum::middleware::from_fn(security::guard_local_only))
    .with_state(state)
}

#[cfg(test)]
mod repair_only_tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Method, Request, StatusCode},
    };
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    async fn status(method: Method, path: &str) -> StatusCode {
        status_with_headers(method, path, &[]).await
    }

    async fn status_with_headers(
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
    ) -> StatusCode {
        let state = Arc::new(RwLock::new(crate::state::ServerState::new()));
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        build_repair_router(state)
            .oneshot(builder.body(Body::from("{}")).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn sec_fetch_site_cross_site_without_origin_is_forbidden() {
        assert_eq!(
            status_with_headers(
                Method::GET,
                "/api/health",
                &[("sec-fetch-site", "cross-site")]
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn sec_fetch_site_cross_site_from_the_desktop_app_passes() {
        assert_eq!(
            status_with_headers(
                Method::GET,
                "/api/health",
                &[
                    ("sec-fetch-site", "cross-site"),
                    ("origin", "tauri://localhost")
                ],
            )
            .await,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn a_page_on_another_local_port_is_refused() {
        for (origin, expected) in [
            ("http://127.0.0.1:7878", StatusCode::OK),
            ("http://127.0.0.1:3000", StatusCode::FORBIDDEN),
        ] {
            assert_eq!(
                status_with_headers(
                    Method::GET,
                    "/api/health",
                    &[("host", "127.0.0.1:7878"), ("origin", origin)],
                )
                .await,
                expected,
                "{origin}"
            );
        }
    }

    #[tokio::test]
    async fn repair_only_router_exposes_only_read_only_diagnostics_and_exact_execution() {
        assert_eq!(status(Method::GET, "/api/health").await, StatusCode::OK);
        assert_eq!(
            status(Method::GET, "/api/setup/status").await,
            StatusCode::OK
        );
        assert_ne!(
            status(Method::GET, "/api/lint").await,
            StatusCode::NOT_FOUND
        );
        assert_ne!(
            status(Method::POST, "/api/repairs/apply").await,
            StatusCode::NOT_FOUND
        );
        assert_ne!(
            status(Method::POST, "/api/repairs/verify").await,
            StatusCode::NOT_FOUND
        );
        for path in [
            "/api/refinery/queue",
            "/api/memory/recovery-memory/detail",
            "/api/pages/recovery-page",
            "/api/repairs/recovery/recovery-review",
        ] {
            assert_ne!(
                status(Method::GET, path).await,
                StatusCode::NOT_FOUND,
                "repair-only router did not expose recovery read {path}"
            );
        }

        for path in [
            "/api/repairs/plan",
            "/api/repairs/prepare",
            "/api/memory/store",
            "/api/pages",
            "/api/config",
            "/api/refinery/queue/recovery-review/reject",
        ] {
            assert_eq!(
                status(Method::POST, path).await,
                StatusCode::NOT_FOUND,
                "repair-only router unexpectedly exposed {path}"
            );
        }
        for path in [
            "/api/memory/recovery-memory/detail",
            "/api/pages/recovery-page",
            "/api/repairs/recovery/recovery-review",
        ] {
            assert_eq!(
                status(Method::POST, path).await,
                StatusCode::METHOD_NOT_ALLOWED,
                "repair-only router unexpectedly exposed a mutation at {path}"
            );
        }
    }
}
