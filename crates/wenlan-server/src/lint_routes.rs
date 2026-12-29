use crate::error::ServerError;
use crate::route_registry::{get, TrackedRouter};
use crate::runtime_observation::RuntimeObservationInput;
use crate::state::SharedState;
use axum::extract::{Query, State};
use axum::Json;
use std::{path::PathBuf, sync::Arc};
use wenlan_core::lint::context::CancellationToken;
use wenlan_core::lint::runner::{LintRunError, LintRunner};
use wenlan_core::repair::RepairArtifactStore;
use wenlan_types::lint::{
    LintAgentSubmission, LintProfile, LintQuery, LintReport, LintRequestQuery,
};
use wenlan_types::repair::{RepairLintScope, RepairManifest};
use wenlan_types::repair_current::PrepareCurrentRepairRequest;

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router.route("/api/lint", get(handle_lint).post(handle_lint_submission))
}

async fn handle_lint(
    State(state): State<SharedState>,
    Query(request): Query<LintRequestQuery>,
) -> Result<Json<LintReport>, ServerError> {
    run_lint(state, request, None).await.map(Json)
}

async fn handle_lint_submission(
    State(state): State<SharedState>,
    Query(request): Query<LintRequestQuery>,
    Json(submission): Json<LintAgentSubmission>,
) -> Result<Json<LintReport>, ServerError> {
    if !request.agent_assist() {
        return Err(ServerError::ValidationError(
            "agent_assist_required_for_submission".to_string(),
        ));
    }
    run_lint(state, request, Some(submission)).await.map(Json)
}

async fn run_lint(
    state: SharedState,
    request: LintRequestQuery,
    submission: Option<LintAgentSubmission>,
) -> Result<LintReport, ServerError> {
    let query = request.lint();
    let deep = query.applied_profile() == wenlan_types::lint::LintProfile::Deep;
    if request.external_egress() && !deep {
        return Err(ServerError::ValidationError(
            "external_egress_requires_deep".to_string(),
        ));
    }
    if request.external_egress() && !external_egress_allowed_for_bind() {
        return Err(ServerError::AgentDisabled(
            "external_egress_requires_loopback_bind".to_string(),
        ));
    }
    if request.agent_assist() && !deep {
        return Err(ServerError::ValidationError(
            "agent_assist_requires_deep".to_string(),
        ));
    }
    let (db, config, runtime, lint_observer, semantic_provider, maintenance) = {
        let state = state.read().await;
        let db = state.db.clone().ok_or(ServerError::DbNotInitialized)?;
        (
            db,
            state.lint_config.at_this_request(),
            RuntimeObservationInput::capture(&state),
            Arc::clone(&state.lint_observer),
            select_semantic_provider(&state, query, request.external_egress()),
            state.maintenance_coordinator.clone(),
        )
    };
    let _analysis_guard = maintenance.begin_analysis().await;
    run_lint_with_context(
        &db,
        &config,
        runtime,
        lint_observer,
        semantic_provider,
        query,
        request.external_egress(),
        request.agent_assist(),
        submission,
    )
    .await
}

/// Fresh reports plus the exact state they were produced against. Keeping the
/// analysis guard in this value extends the single writer exclusion through
/// the caller's preparation operation, closing the report-to-plan freshness
/// gap.
pub(crate) struct FreshRepairReports {
    pub(crate) db: Arc<wenlan_core::db::MemoryDB>,
    pub(crate) store: RepairArtifactStore,
    pub(crate) page_root: Option<PathBuf>,
    pub(crate) general: LintReport,
    pub(crate) deep: Option<LintReport>,
    _analysis_guard: crate::maintenance_coordinator::AnalysisGuard,
}

pub(crate) async fn fresh_repair_reports(
    state: SharedState,
    scope: &RepairLintScope,
    include_deep: bool,
) -> Result<FreshRepairReports, ServerError> {
    let (
        db,
        config,
        general_runtime,
        deep_runtime,
        lint_observer,
        semantic_provider,
        maintenance,
        repair_root,
    ) = {
        let state = state.read().await;
        let db = state.db.clone().ok_or(ServerError::DbNotInitialized)?;
        let repair_root = state.repair_root.clone().ok_or_else(|| {
            ServerError::Internal("repair artifact root not configured".to_string())
        })?;
        (
            db,
            state.lint_config.at_this_request(),
            RuntimeObservationInput::capture(&state),
            RuntimeObservationInput::capture(&state),
            Arc::clone(&state.lint_observer),
            select_semantic_provider(&state, &lint_query(scope, LintProfile::Deep), false),
            state.maintenance_coordinator.clone(),
            repair_root,
        )
    };

    let analysis_guard = maintenance.begin_analysis().await;
    let general_query = lint_query(scope, LintProfile::General);
    let general = run_lint_with_context(
        &db,
        &config,
        general_runtime,
        Arc::clone(&lint_observer),
        None,
        &general_query,
        false,
        false,
        None,
    )
    .await?;
    let deep = if include_deep {
        let deep_query = lint_query(scope, LintProfile::Deep);
        Some(
            run_lint_with_context(
                &db,
                &config,
                deep_runtime,
                lint_observer,
                semantic_provider,
                &deep_query,
                false,
                false,
                None,
            )
            .await?,
        )
    } else {
        None
    };

    let page_root = config.page_root().map(std::path::Path::to_path_buf);
    Ok(FreshRepairReports {
        db,
        store: RepairArtifactStore::new(repair_root),
        page_root,
        general,
        deep,
        _analysis_guard: analysis_guard,
    })
}

/// Run the reports needed by the compact current-repair request and prepare
/// its manifest while a single analysis fence is held. The existing lint
/// endpoint remains on its original one-report path; this function is the
/// atomic seam used by `POST /api/repairs/prepare-current`.
pub(crate) async fn prepare_current_repair(
    state: SharedState,
    request: PrepareCurrentRepairRequest,
    now_epoch: i64,
) -> Result<RepairManifest, ServerError> {
    let include_deep = matches!(
        request.choice(),
        wenlan_types::repair_current::CurrentRepairChoice::ReclassifyMemory { .. }
            | wenlan_types::repair_current::CurrentRepairChoice::EntityRelation { .. }
    );
    let mut fresh = fresh_repair_reports(state, request.lint_scope(), include_deep).await?;
    wenlan_core::repair::current::prepare_current_repair_with_pages(
        &fresh.db,
        &fresh.store,
        request,
        fresh.general,
        fresh.deep.take(),
        fresh.page_root.as_deref(),
        now_epoch,
    )
    .await
    .map_err(ServerError::from)
}

fn lint_query(scope: &RepairLintScope, profile: LintProfile) -> LintQuery {
    let space = match scope {
        RepairLintScope::Global => None,
        RepairLintScope::Registered { space } => Some(space.clone()),
        RepairLintScope::Uncategorized => Some("uncategorized".to_string()),
    };
    LintQuery::new(Some(profile), space)
}

// Both entry points pass their frozen inputs explicitly; this helper must not
// re-read shared state between the reports in a repair preparation.
#[allow(clippy::too_many_arguments)]
async fn run_lint_with_context(
    db: &wenlan_core::db::MemoryDB,
    config: &crate::state::LintServerConfig,
    runtime: RuntimeObservationInput,
    lint_observer: Arc<dyn wenlan_core::lint::observation::LintRunObserver>,
    semantic_provider: Option<Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    query: &LintQuery,
    external_egress: bool,
    agent_assist: bool,
    submission: Option<LintAgentSubmission>,
) -> Result<LintReport, ServerError> {
    let observation = runtime.observe().await;
    let runner = LintRunner::new(config.clock(), CancellationToken::new())
        .with_observer(lint_observer)
        .with_sources(config.sources())
        .with_runtime_observation(observation)
        .with_semantic_external_egress_enabled(external_egress)
        .with_semantic_provider(semantic_provider);
    let runner = if config.page_root_is_default() {
        runner.with_default_page_root()
    } else {
        runner
    };
    let runner = match submission {
        Some(submission) => runner.with_semantic_agent_submission(submission),
        None if agent_assist => runner.with_semantic_agent_assist(),
        None => runner,
    };
    runner
        .run(db, query, config.page_root(), config.page_root().is_some())
        .await
        .map_err(map_lint_error)
}

fn external_egress_allowed_for_bind() -> bool {
    external_egress_allowed_for_bind_value(wenlan_core::env_compat::var_compat("WENLAN_BIND_ADDR"))
}

fn external_egress_allowed_for_bind_value(bind: Option<std::ffi::OsString>) -> bool {
    use crate::security::BindScope;
    matches!(
        crate::security::bind_scope(bind),
        BindScope::Unset | BindScope::Loopback
    )
}

fn select_semantic_provider(
    state: &crate::state::ServerState,
    query: &LintQuery,
    external_egress: bool,
) -> Option<Arc<dyn wenlan_core::llm_provider::LlmProvider>> {
    if query.applied_profile() != wenlan_types::lint::LintProfile::Deep {
        return None;
    }
    if external_egress {
        for provider in [
            &state.synthesis_llm,
            &state.api_llm,
            &state.external_llm,
            &state.llm,
        ] {
            if provider
                .as_deref()
                .is_some_and(|provider| provider.is_available())
            {
                return provider.clone();
            }
        }
        None
    } else {
        state.llm.clone()
    }
}

fn map_lint_error(error: LintRunError) -> ServerError {
    match error {
        LintRunError::InvalidScope => ServerError::ValidationError(error.to_string()),
        LintRunError::CatalogMismatch
        | LintRunError::Snapshot(_)
        | LintRunError::PageScan(_)
        | LintRunError::Contract(_) => ServerError::Internal(error.to_string()),
    }
}

#[cfg(test)]
mod bind_tests {
    use super::external_egress_allowed_for_bind_value;

    #[test]
    fn external_egress_bind_policy_is_fail_closed() {
        for (bind, allowed) in [
            (None, true),
            (Some("127.0.0.1:7878"), true),
            (Some("[::1]:7878"), true),
            (Some("0.0.0.0:7878"), false),
            (Some("192.168.1.5:7878"), false),
            (Some("not-a-socket"), false),
        ] {
            assert_eq!(
                external_egress_allowed_for_bind_value(bind.map(Into::into)),
                allowed,
                "bind={bind:?}"
            );
        }
    }
}
