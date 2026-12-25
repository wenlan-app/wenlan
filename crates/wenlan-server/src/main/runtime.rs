// SPDX-License-Identifier: Apache-2.0

use super::*;

/// Re-embed memory rows that have no embedding: once at boot, and again each
/// time a big import stored rows without a vector
/// ([`wenlan_server::embedding_backfill::request`]), until shutdown.
/// First wait after a failed background embedding-model load.
const EMBEDDING_MODEL_RETRY_FIRST: std::time::Duration = std::time::Duration::from_secs(30);
/// Longest wait between retries.
const EMBEDDING_MODEL_RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(15 * 60);
const RULES_WATCH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2 * 60);

/// Publish the bound port for whoever is polling `WENLAN_PORT_FILE`.
///
/// The file appears complete or not at all: the port is written beside it and
/// renamed into place. A plain `fs::write` creates the file empty and fills it
/// in a second step, so a poller that reads between the two sees an empty file
/// and takes it for a broken port (`graceful_shutdown` did, on a busy runner).
fn publish_port_file(port_file: &std::path::Path, port: u16) -> std::io::Result<()> {
    let mut staged = port_file.as_os_str().to_owned();
    staged.push(format!(".{}.tmp", std::process::id()));
    let staged = std::path::PathBuf::from(staged);
    std::fs::write(&staged, port.to_string())?;
    std::fs::rename(&staged, port_file).inspect_err(|_| {
        let _ = std::fs::remove_file(&staged);
    })
}

/// Load the embedding model after database open, retrying failures with backoff. The
/// daemon serves meanwhile: pages are written without a vector and searches
/// use their keyword channel. Once loaded, pages get their vectors here and
/// the memory worker is woken for the rest.
async fn load_embedding_model_in_background(
    db: Arc<wenlan_core::db::MemoryDB>,
    data_dir: std::path::PathBuf,
    maintenance: wenlan_server::maintenance_coordinator::MaintenanceCoordinator,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    tracing::warn!(
        "[memory_db] serving without the embedding model; search is keyword-only until it loads"
    );
    let mut delay = std::time::Duration::ZERO;
    loop {
        if lifecycle::sleep_or_shutdown(&mut shutdown, delay).await {
            return;
        }
        let loaded = tokio::select! {
            biased;
            _ = lifecycle::wait_for_shutdown(shutdown.clone()) => return,
            loaded = db.load_embedder(&data_dir) => loaded,
        };
        match loaded {
            Ok(_) => break,
            Err(error) => {
                delay = if delay.is_zero() {
                    EMBEDDING_MODEL_RETRY_FIRST
                } else {
                    (delay * 2).min(EMBEDDING_MODEL_RETRY_MAX)
                };
                tracing::warn!(
                    "[memory_db] embedding model still unavailable, retrying in {}s: {error}",
                    delay.as_secs()
                );
            }
        }
    }
    tracing::info!("[memory_db] embedding model loaded; embedding rows written without it");
    let guard = tokio::select! {
        biased;
        _ = lifecycle::wait_for_shutdown(shutdown.clone()) => return,
        guard = maintenance.begin_background() => guard,
    };
    match db.backfill_page_embeddings().await {
        Ok(count) => tracing::info!("[memory_db] embedded {count} pages written without the model"),
        Err(error) => tracing::warn!("[memory_db] page embedding backfill failed: {error}"),
    }
    drop(guard);
    wenlan_server::embedding_backfill::request();
}

async fn recover_null_memory_embeddings_in_background(
    db: Arc<wenlan_core::db::MemoryDB>,
    maintenance: wenlan_server::maintenance_coordinator::MaintenanceCoordinator,
    shutdown: tokio::sync::watch::Receiver<bool>,
) {
    loop {
        if !recover_null_memory_embeddings_run(&db, &maintenance, &shutdown).await {
            return;
        }
        tokio::select! {
            biased;
            _ = lifecycle::wait_for_shutdown(shutdown.clone()) => return,
            _ = wenlan_server::embedding_backfill::requested() => {}
        }
    }
}

/// How often the page chunk worker looks for pages whose sections are missing
/// or of an older version.
const PAGE_CHUNK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);

/// Keep `page_chunks` (page sections with one vector each, used by page
/// search) in step with pages: every minute, chunk the pages that are new or
/// changed, one bounded batch per background maintenance lease. Covers the
/// first fill after migration 171 the same way. Idle while the embedding
/// model is not loaded or `WENLAN_ENABLE_PAGE_CHUNK_VECTORS` is off.
async fn refresh_page_chunks_in_background(
    db: Arc<wenlan_core::db::MemoryDB>,
    maintenance: wenlan_server::maintenance_coordinator::MaintenanceCoordinator,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    use wenlan_core::db::page_chunks::{page_chunk_vectors_enabled, PAGE_CHUNK_BATCH};
    loop {
        if lifecycle::sleep_or_shutdown(&mut shutdown, PAGE_CHUNK_INTERVAL).await {
            return;
        }
        if !page_chunk_vectors_enabled() || !db.embedder_ready() {
            continue;
        }
        let mut written = 0usize;
        loop {
            let guard = tokio::select! {
                biased;
                _ = lifecycle::wait_for_shutdown(shutdown.clone()) => return,
                guard = maintenance.begin_background() => guard,
            };
            let batch = db.refresh_page_chunks_batch(PAGE_CHUNK_BATCH).await;
            drop(guard);
            match batch {
                // Stop when nothing is left, or when a batch only skipped
                // pages (changed meanwhile, or no vector): the next minute
                // tries them again.
                Ok(batch) if batch.pages == 0 => break,
                Ok(batch) => written += batch.pages,
                Err(error) => {
                    tracing::warn!("[page_chunks] background chunking stopped: {error}");
                    break;
                }
            }
            tokio::task::yield_now().await;
        }
        if written > 0 {
            tracing::info!("[page_chunks] chunked {written} new or changed pages");
        }
    }
}

/// How often the embedding refresh worker looks for memories whose vector is
/// older than their text, and how long it rests between two batches so that
/// searches and saves get their turn.
const EMBEDDING_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);
const EMBEDDING_REFRESH_REST: std::time::Duration = std::time::Duration::from_secs(1);

/// Embed again the memories marked outdated, one small batch per background
/// maintenance lease, while the computer can spare light work (UX-QUIET-1).
/// Stopping at any point loses at most the batch in hand: its rows stay marked
/// and are found again after the next start.
async fn refresh_outdated_embeddings_in_background(
    db: Arc<wenlan_core::db::MemoryDB>,
    maintenance: wenlan_server::maintenance_coordinator::MaintenanceCoordinator,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    use wenlan_core::db::embedding_refresh::EMBEDDING_REFRESH_BATCH;
    if let Err(error) = db.mark_embeddings_from_older_versions().await {
        tracing::warn!("[memory_db] embedding refresh: {error}");
    }
    let mut wait = EMBEDDING_REFRESH_INTERVAL;
    let mut cursor = None;
    loop {
        if lifecycle::sleep_or_shutdown(&mut shutdown, wait).await {
            return;
        }
        wait = EMBEDDING_REFRESH_INTERVAL;
        if !db.embedder_ready() || !wenlan_server::scheduler::local_light_work_may_run_now() {
            continue;
        }
        let guard = tokio::select! {
            biased;
            _ = lifecycle::wait_for_shutdown(shutdown.clone()) => return,
            guard = maintenance.begin_background() => guard,
        };
        let batch = db
            .refresh_outdated_embeddings_batch(EMBEDDING_REFRESH_BATCH, &mut cursor)
            .await;
        drop(guard);
        match batch {
            Ok(_) if cursor.is_some() => wait = EMBEDDING_REFRESH_REST,
            Ok(_) => {}
            Err(error) => tracing::warn!("[memory_db] embedding refresh: {error}"),
        }
    }
}

/// One run: re-embed rows that have no embedding, one bounded batch per
/// background maintenance lease. A pass walks the rows once in id order; the
/// run makes another pass while the previous one lowered the count (rows a
/// pass skipped because they changed meanwhile), and ends when none are left,
/// a pass embeds nothing more, or a batch fails. Returns `false` when
/// shutdown was requested.
///
/// The lease is taken for each batch and released before the next, so an
/// approved repair waits for at most one in-flight batch and holds every later
/// batch off until it finishes. Once a batch holds its lease it runs to its
/// commit: dropping it between `BEGIN` and `COMMIT` would leave the shared
/// writer connection inside a transaction. Rows still unembedded are counted
/// again on the next run (next import or start).
async fn recover_null_memory_embeddings_run(
    db: &Arc<wenlan_core::db::MemoryDB>,
    maintenance: &wenlan_server::maintenance_coordinator::MaintenanceCoordinator,
    shutdown: &tokio::sync::watch::Receiver<bool>,
) -> bool {
    // No model yet: nothing can be embedded. The model loader requests a run
    // once it loads.
    if !db.embedder_ready() {
        return true;
    }
    // The run's one full count: Activity's live counters start from it, so
    // the route never counts rows without a vector itself.
    let mut pending = match db.count_null_memory_embeddings().await {
        Ok(0) => {
            db.end_embedding_catch_up();
            return true;
        }
        Ok(pending) => pending,
        Err(error) => {
            tracing::warn!("[memory_db] null embedding check failed: {error}");
            db.end_embedding_catch_up();
            return true;
        }
    };
    tracing::warn!("[memory_db] embedding {pending} memories with no embedding in the background");
    db.begin_embedding_catch_up(pending);
    let mut recovered = 0usize;
    let mut skipped = 0usize;
    'run: loop {
        let mut cursor: Option<String> = None;
        loop {
            let guard = tokio::select! {
                biased;
                _ = lifecycle::wait_for_shutdown(shutdown.clone()) => break 'run,
                guard = maintenance.begin_background() => guard,
            };
            if lifecycle::shutdown_requested(shutdown) {
                break 'run;
            }
            let batch = db
                .recover_null_memory_embeddings_batch(
                    cursor.as_deref(),
                    wenlan_core::db::NULL_EMBEDDING_RECOVERY_BATCH,
                )
                .await;
            drop(guard);
            match batch {
                Ok(batch) => {
                    recovered += batch.recovered;
                    skipped += batch.skipped;
                    let Some(next_cursor) = batch.next_cursor else {
                        break;
                    };
                    cursor = Some(next_cursor);
                }
                Err(error) => {
                    tracing::warn!(
                        "[memory_db] background embedding stopped after \
                         {recovered} recovered, {skipped} skipped: {error}"
                    );
                    db.end_embedding_catch_up();
                    return true;
                }
            }
            tokio::task::yield_now().await;
        }
        let left = db.count_null_memory_embeddings().await.unwrap_or(0);
        if left == 0 || left >= pending {
            tracing::info!(
                "[memory_db] background embedding complete: \
                 {recovered} recovered, {skipped} skipped, {left} left"
            );
            db.end_embedding_catch_up();
            return true;
        }
        // The pass's closing count re-anchors the live counters for free.
        db.begin_embedding_catch_up(left);
        pending = left;
    }
    tracing::info!(
        "[memory_db] background embedding paused for shutdown after \
         {recovered} recovered, {skipped} skipped"
    );
    false
}

pub(super) async fn register_optional_runtime_workers(
    shared: SharedState,
    repair_recovery_pending: bool,
    deep_bgebase_pending: bool,
    reranker_cache_dir: Option<std::path::PathBuf>,
    config: wenlan_core::config::Config,
    db_arc: Arc<wenlan_core::db::MemoryDB>,
    data_dir: std::path::PathBuf,
) {
    if optional_runtime_workers_allowed(repair_recovery_pending) {
        let shared_for_outbox = shared.clone();
        let mut outbox_shutdown = { shared.read().await.shutdown.subscribe() };
        {
            let shutdown = outbox_shutdown.clone();
            // Both directories are siblings under the selected Wenlan data root.
            let rules_data = data_dir.with_file_name("rulesync");
            let rules_state = shared.clone();
            tokio::spawn(async move {
                let mut watch = wenlan_server::RulesWatch::default();
                let first = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
                let mut interval = tokio::time::interval_at(first, RULES_WATCH_INTERVAL);
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tokio::select! {
                        biased;
                        _ = lifecycle::wait_for_shutdown(shutdown.clone()) => return,
                        _ = interval.tick() => {
                            watch = watch.check(rules_data.clone(), &rules_state).await;
                        }
                    }
                }
            });
        }
        // Things (一件事): sort new conversations into things every minute,
        // so one written through any route lands in a thing without anyone
        // asking.
        let mut things_shutdown = outbox_shutdown.clone();
        let db_for_things = db_arc.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
            loop {
                tokio::select! {
                    _ = interval.tick() => {
                        wenlan_server::things_routes::sort_once(&db_for_things).await;
                    }
                    changed = things_shutdown.changed() => {
                        if changed.is_err() || *things_shutdown.borrow() {
                            return;
                        }
                    }
                }
            }
        });
        tokio::spawn(async move {
            wenlan_server::outbox::drain_once(shared_for_outbox.clone()).await;
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
            // Consume interval's immediate first tick; the startup drain above
            // is the one initial pass.
            interval.tick().await;
            loop {
                tokio::select! {
                    _ = interval.tick() => {
                        wenlan_server::outbox::drain_once(shared_for_outbox.clone()).await;
                    }
                    changed = outbox_shutdown.changed() => {
                        if changed.is_err() || *outbox_shutdown.borrow() {
                            return;
                        }
                    }
                }
            }
        });
    }

    // full mode: load the heavy deep bge-base in the background so startup never
    // blocks on the ~1.1GB download (council fix #3). rerank=true uses plain hybrid
    // until this completes; deep status flips to Active/Failed when the load resolves.
    if optional_runtime_workers_allowed(repair_recovery_pending) && deep_bgebase_pending {
        let shared_for_deep = shared.clone();
        let cache = reranker_cache_dir.clone();
        tokio::spawn(async move {
            use wenlan_types::responses::RerankerStatus;
            tracing::info!(
                "[reranker] full mode: loading deep bge-base in background (~1.1GB first run); \
                 rerank=true uses plain hybrid until ready\u{2026}"
            );
            let loaded = tokio::task::spawn_blocking(move || {
                wenlan_core::reranker::init_cross_encoder_reranker_pick(
                    wenlan_core::reranker::RerankerPick::BgeBase,
                    cache,
                )
            })
            .await;
            match loaded {
                Ok(Ok(r)) => {
                    let model_id = r.model_id().to_string();
                    let mut st = shared_for_deep.write().await;
                    st.reranker_status = RerankerStatus::Active {
                        model_id: model_id.clone(),
                    };
                    st.reranker = Some(r);
                    tracing::info!("[reranker] deep bge-base loaded and active (model={model_id})");
                }
                Ok(Err(e)) => {
                    let mut st = shared_for_deep.write().await;
                    st.reranker_status = RerankerStatus::Failed {
                        reason: e.to_string(),
                    };
                    tracing::warn!(
                        "[reranker] deep bge-base load failed; rerank=true stays on plain hybrid: {e}"
                    );
                }
                Err(e) => {
                    let mut st = shared_for_deep.write().await;
                    st.reranker_status = RerankerStatus::Failed {
                        reason: e.to_string(),
                    };
                    tracing::warn!("[reranker] deep bge-base load task panicked: {e}");
                }
            }
        });
    }

    // Initialize an explicitly selected, already-cached on-device LLM without
    // making daemon restart itself a foreground-heavy event. Selection still
    // supports explicit routes even when background source pins are absent, so
    // we keep preload semantics; the load now waits for two quiet CPU samples
    // and enough free memory for the registry working set *above* the normal
    // scheduler reserve. A reservation also prevents an automatic turn from
    // racing the load after observing the same quiet window.
    //
    // This intentionally does NOT trigger a download — users opt in explicitly
    // via the settings UI (POST /api/on-device-model/download).
    // A restored repair still needs read-only local inference for its Deep
    // verification. Keep all ordinary runtime writers suspended, and use a
    // cache-only constructor here so recovery cannot download or change config.
    {
        let selected_model = config.on_device_model.as_deref().and_then(|id| {
            if repair_recovery_pending {
                wenlan_core::on_device_models::get_model(id)
            } else {
                Some(wenlan_core::on_device_models::resolve_or_default(Some(id)))
            }
        });
        match selected_model {
            None => tracing::info!(
                "[on-device] no local model selected, skipping init (run `wenlan models install` to enable)"
            ),
            // Recovery's cache-only constructor is the authority, including
            // HF_HOME. The normal preload probe scans the default cache and
            // must not reject a selected model in a configured cache root.
            Some(model) if !repair_recovery_pending && !wenlan_core::on_device_models::is_cached(model) => tracing::info!(
                "[on-device] model {} not cached, skipping init (use settings to download)",
                model.id
            ),
            Some(model) => {
                let shared_for_llm = shared.clone();
                let reservation = {
                    let state = shared.read().await;
                    state
                        .startup_model_load_reserved
                        .store(true, std::sync::atomic::Ordering::Release);
                    state.startup_model_load_reserved.clone()
                };
                let mut load_shutdown = {
                    let state = shared.read().await;
                    state.shutdown.subscribe()
                };
                let working_set_bytes = on_device_model_working_set_bytes(model);
                let import_signal = shared.read().await.write_signal.clone();
                tokio::spawn(async move {
                    let _reservation = StartupModelLoadReservation(reservation);
                    // Restore inference for an already approved repair without
                    // the quiet-CPU delay used by optional background preload.
                    if !repair_recovery_pending
                        && !scheduler::wait_for_startup_model_admission(
                            working_set_bytes,
                            &import_signal,
                            &mut load_shutdown,
                        )
                        .await
                    {
                        tracing::info!(
                            "[on-device] shutdown requested before startup load admission"
                        );
                        return;
                    }
                    let model_id = model.id;
                    let result = tokio::task::spawn_blocking(move || {
                        let provider = if repair_recovery_pending {
                            wenlan_core::llm_provider::OnDeviceProvider::new_cached_with_model(model_id)?
                        } else {
                            wenlan_core::llm_provider::OnDeviceProvider::new_with_model(Some(model_id))?
                        };
                        let arc: Arc<dyn wenlan_core::llm_provider::LlmProvider> =
                            Arc::new(provider);
                        Ok::<_, wenlan_core::error::WenlanError>((
                            arc,
                            model_id.to_string(),
                        ))
                    })
                    .await;

                    match result {
                        Ok(Ok((provider, model_id))) => {
                            let mut state = shared_for_llm.write().await;
                            state.llm = Some(provider);
                            state.loaded_on_device_model = Some(model_id.clone());
                            tracing::info!("[on-device] model {} loaded and available", model_id);
                        }
                        Ok(Err(e)) => tracing::error!("[on-device] init failed: {}", e),
                        Err(e) => tracing::error!("[on-device] init task panicked: {}", e),
                    }
                });
            }
        }
    }

    // Register the LLM-readiness hook so that the `intelligence-ready`
    // onboarding milestone fires the first time any LLM provider successfully
    // serves traffic. `mark_llm_ready` is a one-shot per process, so this hook
    // runs at most once regardless of which provider fires first.
    //
    // The on-device `llm-provider-worker` (`crates/wenlan-core/src/llm_provider.rs:142`)
    // runs on a `std::thread`, not a Tokio task — GPU inference is blocking
    // and would starve the async runtime. When it calls `mark_llm_ready()`
    // from that thread, our hook fires synchronously on a thread with no
    // Tokio reactor in thread-local context. Bare `tokio::spawn(...)` would
    // then panic: "there is no reactor running, must be called from the
    // context of a Tokio 1.x runtime" — exactly what killed the worker on
    // 2026-04-16. Capture a `Handle` here (we are inside `#[tokio::main]`)
    // and use `handle.spawn(...)` from the closure instead.
    if optional_runtime_workers_allowed(repair_recovery_pending) {
        let db_for_ready = db_arc.clone();
        let (maintenance_for_ready, shutdown_for_reconcile) = {
            let state = shared.read().await;
            (
                state.maintenance_coordinator.clone(),
                state.shutdown.clone(),
            )
        };
        // Memory rows the database open left without an embedding
        // (`MemoryEmbeddingRecovery::Deferred` in startup.rs) are recovered
        // here, after the daemon serves, by one worker.
        tokio::spawn(recover_null_memory_embeddings_in_background(
            db_arc.clone(),
            maintenance_for_ready.clone(),
            shutdown_for_reconcile.subscribe(),
        ));
        tokio::spawn(refresh_page_chunks_in_background(
            db_arc.clone(),
            maintenance_for_ready.clone(),
            shutdown_for_reconcile.subscribe(),
        ));
        tokio::spawn(refresh_outdated_embeddings_in_background(
            db_arc.clone(),
            maintenance_for_ready.clone(),
            shutdown_for_reconcile.subscribe(),
        ));
        if !db_arc.embedder_ready() {
            tokio::spawn(load_embedding_model_in_background(
                db_arc.clone(),
                data_dir,
                maintenance_for_ready.clone(),
                shutdown_for_reconcile.subscribe(),
            ));
        }
        let maintenance_for_reconcile = maintenance_for_ready.clone();
        let emitter_for_ready: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let handle = tokio::runtime::Handle::current();
        let hook: wenlan_core::llm_provider::ReadinessHook = Arc::new(move || {
            let db = db_for_ready.clone();
            let emitter = emitter_for_ready.clone();
            let maintenance = maintenance_for_ready.clone();
            handle.spawn(async move {
                let _maintenance_guard = maintenance.begin_background().await;
                let ev = wenlan_core::onboarding::MilestoneEvaluator::new(&db, emitter);
                if let Err(e) = ev.check_after_llm_ready().await {
                    tracing::warn!(?e, "onboarding: check_after_llm_ready failed");
                }
            });
        });
        let _ = wenlan_core::llm_provider::LLM_READINESS_HOOK.set(hook);

        // Startup opens only the fail-closed frontier. Continue both data-sized
        // truth jobs here, after the listener can serve: one bounded enqueue
        // sweep and one bounded reconciliation batch per turn, yielding between
        // turns. The same task also runs at most one page-linked truth-promotion
        // job per turn once an eligible on-device provider appears. Queue rows,
        // leases, and the reconciliation cursor are durable, so a restart
        // resumes instead of losing the tail.
        let db_for_reconcile = db_arc.clone();
        let shared_for_reconcile = shared.clone();
        let mut reconcile_shutdown = shutdown_for_reconcile.subscribe();
        tokio::spawn(async move {
            if lifecycle::sleep_or_shutdown(
                &mut reconcile_shutdown,
                std::time::Duration::from_secs(1),
            )
            .await
            {
                return;
            }

            let mut backlog_complete = false;
            let mut completion_logged = false;
            let mut last_error = None;
            // Pages whose citations no model has read yet (`source_check`).
            let mut source_round = wenlan_core::source_check::SourceCheckRound::default();
            let mut next_source_check = std::time::Instant::now();
            if let Err(error) = db_for_reconcile.uncheck_word_matches().await {
                tracing::warn!("[source-check] could not put old citations back: {error}");
            }
            loop {
                // The on-device model may finish loading after this worker has
                // started. Re-snapshot every turn and end the read guard before
                // any database or inference await.
                let truth_provider = if wenlan_core::config::load_config().background_ai_enabled() {
                    let state = shared_for_reconcile.read().await;
                    state.llm.clone()
                } else {
                    None
                };
                let work = async {
                    let _maintenance_guard = maintenance_for_reconcile.begin_background().await;
                    let enqueued = if backlog_complete {
                        0
                    } else {
                        db_for_reconcile
                            .enqueue_stale_derivation_jobs(startup::SUPPORT_RECONCILE_BATCH as i64)
                            .await?
                    };
                    if enqueued == 0 {
                        backlog_complete = true;
                    }
                    let pass = db_for_reconcile
                        .reconcile_supported_pages(startup::SUPPORT_RECONCILE_BATCH)
                        .await?;
                    let promotion = if let Some(provider) = truth_provider
                        .filter(|_| wenlan_core::config::load_config().background_ai_enabled())
                    {
                        let promotion_provider = provider.clone();
                        // Dropping this future on shutdown prevents the worker
                        // from making any later writes. The durable lease is
                        // intentionally left for a later process to reclaim.
                        let promotion = Some(tokio::select! {
                            biased;
                            _ = lifecycle::wait_for_shutdown(reconcile_shutdown.clone()) => {
                                return Ok::<_, wenlan_core::WenlanError>((enqueued, pass, None));
                            }
                            result = db_for_reconcile.run_page_linked_truth_promotion_turn(
                                promotion_provider.as_ref(),
                                "wenlan-server-truth-maintenance",
                            ) => result,
                        }?);
                        if next_source_check <= std::time::Instant::now() {
                            let turn = tokio::select! {
                                biased;
                                _ = lifecycle::wait_for_shutdown(reconcile_shutdown.clone()) => {
                                    return Ok((enqueued, pass, None));
                                }
                                turn = wenlan_core::source_check::run_source_check_turn(
                                    &db_for_reconcile,
                                    provider.as_ref(),
                                    &mut source_round,
                                ) => turn,
                            };
                            match turn {
                                Ok(wenlan_core::source_check::SourceCheckTurn::Worked) => {}
                                Ok(wenlan_core::source_check::SourceCheckTurn::Idle) => {
                                    next_source_check = std::time::Instant::now()
                                        + std::time::Duration::from_secs(30);
                                }
                                Err(error) => {
                                    tracing::warn!("[source-check] {error}");
                                    next_source_check = std::time::Instant::now()
                                        + std::time::Duration::from_secs(30);
                                }
                            }
                        }
                        promotion
                    } else {
                        None
                    };
                    Ok::<_, wenlan_core::WenlanError>((enqueued, pass, promotion))
                }
                .await;
                let next_delay = match work {
                    Ok((enqueued, pass, promotion)) => {
                        if lifecycle::shutdown_requested(&reconcile_shutdown) {
                            return;
                        }
                        if last_error.take().is_some() {
                            tracing::info!("[truth] background truth maintenance resumed");
                        }
                        if backlog_complete && pass.complete && !completion_logged {
                            tracing::info!(
                                "[truth] background derivation backlog and support reconciliation \
                                 completed; {enqueued} page(s) enqueued and {} page(s) demoted in \
                                 the final batch; truth promotion remains available until shutdown",
                                pass.demoted,
                            );
                            completion_logged = true;
                        } else if !pass.complete {
                            completion_logged = false;
                        }
                        if enqueued > 0 || pass.demoted > 0 {
                            tracing::info!(
                                "[truth] background truth maintenance enqueued {enqueued} page(s) \
                                 and demoted {} page(s)",
                                pass.demoted,
                            );
                        }
                        let promotion_idle = matches!(
                            promotion.as_ref(),
                            None | Some(wenlan_core::db::PromotionTurn::Idle)
                                | Some(wenlan_core::db::PromotionTurn::RefusedProvider)
                        );
                        if let Some(wenlan_core::db::PromotionTurn::Completed {
                            page_id,
                            page_version,
                        }) = promotion
                        {
                            tracing::info!(
                                "[truth] promoted page {page_id} version {page_version}"
                            );
                        }
                        if backlog_complete && pass.complete && promotion_idle {
                            std::time::Duration::from_secs(1)
                        } else {
                            std::time::Duration::from_millis(100)
                        }
                    }
                    Err(error) => {
                        let error = error.to_string();
                        if last_error.as_deref() != Some(error.as_str()) {
                            tracing::warn!(
                                "[truth] background truth maintenance backing off after an error; \
                                 unproved pages remain unevaluated and the durable backlog remains \
                                 resumable: {error}"
                            );
                            last_error = Some(error);
                        }
                        std::time::Duration::from_secs(5)
                    }
                };

                if lifecycle::sleep_or_shutdown(&mut reconcile_shutdown, next_delay).await {
                    return;
                }
            }
        });
    }
}

pub(super) async fn serve_and_drain(
    repair_recovery_pending: bool,
    shared: SharedState,
    shutdown: lifecycle::ShutdownHandle,
    scheduler_task: tokio::task::JoinHandle<()>,
    listener: tokio::net::TcpListener,
) -> anyhow::Result<()> {
    if repair_recovery_pending {
        tracing::warn!("repair-only startup: optional runtime workers are disabled");
    } else if wenlan_core::db::entity_sweep_enabled() {
        tracing::info!(
            "Ambient entity enrichment is ON: the shared quiet/cooldown-gated scheduler \
             backfills knowledge-graph links over existing memories. Set \
             WENLAN_ENABLE_ENTITY_SWEEP=0 to disable."
        );
    } else {
        tracing::info!("Ambient entity enrichment is OFF (WENLAN_ENABLE_ENTITY_SWEEP).");
    }

    let shared_for_team = shared.clone();
    let shared_for_link_shutdown = shared.clone();
    // Build router
    let app = if repair_recovery_pending {
        router::build_repair_router(shared)
    } else {
        router::build_router_with_shutdown(shared, shutdown.clone())
    };

    // Advertise the bound port before accepting requests.
    // `addr` may be `127.0.0.1:0`; `local_addr()` gives the real ephemeral port.
    let local_addr = listener.local_addr()?;
    tracing::info!("Listening on http://{}", local_addr);

    // Eval harness reads this stdout line to discover the bound port even when
    // WENLAN_BIND_ADDR=127.0.0.1:0. Format MUST stay stable — see
    // crates/wenlan-core/src/eval/http_harness.rs in the P2 plan.
    println!("WENLAN_LISTENING_ON={}", local_addr);
    let _ = std::io::stdout().flush();

    // Alternate signal: write the port to a file if WENLAN_PORT_FILE is set.
    // Eval harness uses this when stdout is captured by tracing-appender.
    if let Ok(port_file) = std::env::var("WENLAN_PORT_FILE") {
        if let Err(e) = publish_port_file(std::path::Path::new(&port_file), local_addr.port()) {
            tracing::error!("failed to write WENLAN_PORT_FILE={}: {}", port_file, e);
            return Err(anyhow::anyhow!("WENLAN_PORT_FILE write failed: {}", e));
        }
    }

    // The team listener, only when WENLAN_TEAM_ADDR is set and never in a
    // repair-only start: a separate listener with the team routes alone.
    if !repair_recovery_pending {
        tokio::spawn(wenlan_server::team_routes::serve_team_listener(
            shared_for_team,
            shutdown.clone(),
        ));
    }

    // Serve until HTTP shutdown or an OS termination signal. Axum stops
    // accepting new connections and drains in-flight requests; the scheduler
    // finishes its currently awaited item without starting another. A hard
    // deadline remains necessary because Tokio cannot cancel arbitrary
    // spawn_blocking work during runtime drop.
    let server = axum::serve(listener, app.into_make_service_with_peer())
        .with_graceful_shutdown(lifecycle::wait_for_shutdown(shutdown.subscribe()))
        .into_future();
    tokio::pin!(server);
    let server_completed = tokio::select! {
        result = &mut server => Some(result),
        _ = lifecycle::wait_for_shutdown(shutdown.subscribe()) => None,
    };

    if let Some(result) = server_completed {
        shutdown.request();
        match tokio::time::timeout(SHUTDOWN_DRAIN_TIMEOUT, scheduler_task).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!("scheduler join failed: {error}"),
            Err(_) => tracing::warn!("scheduler did not stop within the drain deadline"),
        }
        stop_remote_link(&shared_for_link_shutdown).await;
        match result {
            Ok(()) => {
                tracing::info!("HTTP server stopped; daemon lifecycle complete");
                exit_daemon(0);
            }
            Err(error) => {
                tracing::error!("HTTP server failed: {error}");
                exit_daemon(1);
            }
        }
    }

    tracing::info!(
        "shutdown requested — draining for at most {}ms",
        SHUTDOWN_DRAIN_TIMEOUT.as_millis()
    );
    let drained = tokio::time::timeout(SHUTDOWN_DRAIN_TIMEOUT, async {
        let server_result = (&mut server).await;
        let scheduler_result = scheduler_task.await;
        (server_result, scheduler_result)
    })
    .await;
    stop_remote_link(&shared_for_link_shutdown).await;
    match drained {
        Ok((server_result, scheduler_result)) => {
            if let Err(error) = scheduler_result {
                tracing::warn!("scheduler join failed during shutdown: {error}");
            }
            server_result?;
            // `#[tokio::main]` waits indefinitely for already-started
            // `spawn_blocking` work while dropping the runtime. The HTTP
            // server and scheduler above are the daemon-owned drain boundary;
            // exit explicitly once both have stopped so shutdown remains
            // bounded even if an inference worker is still blocked.
            tracing::info!("graceful shutdown complete");
            exit_daemon(0);
        }
        Err(_) => {
            tracing::warn!(
                "graceful shutdown exceeded {}ms — forcing clean exit",
                SHUTDOWN_DRAIN_TIMEOUT.as_millis()
            );
            exit_daemon(0);
        }
    }
}

async fn stop_remote_link(shared: &SharedState) {
    let supervisor = shared.read().await.remote_link.clone();
    if let Some(supervisor) = supervisor {
        if !matches!(
            tokio::time::timeout(std::time::Duration::from_secs(16), supervisor.stop()).await,
            Ok(Ok(()))
        ) {
            tracing::warn!("remote link shutdown was not confirmed");
        }
    }
}

#[cfg(test)]
mod port_file_tests {
    use super::publish_port_file;

    #[test]
    fn the_port_file_is_renamed_into_place_and_replaces_an_older_one() {
        let dir = tempfile::tempdir().unwrap();
        let port_file = dir.path().join("daemon.port");
        std::fs::write(&port_file, "1").unwrap();

        publish_port_file(&port_file, 48_213).unwrap();

        assert_eq!(std::fs::read_to_string(&port_file).unwrap(), "48213");
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, ["daemon.port"], "the staged file must not remain");
    }
}
