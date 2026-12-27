// SPDX-License-Identifier: Apache-2.0
//! Config endpoints — read/write the daemon's persistent Config.

use crate::error::ServerError;
use crate::route_registry::{get, post, put, TrackedRouter};
use crate::state::SharedState;
use axum::extract::State;
use axum::response::Json;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use wenlan_core::config;
use wenlan_core::on_device_models::{self, OnDeviceModel};
use wenlan_types::requests::{OnDeviceModelRequest, UpdateConfigRequest};
use wenlan_types::responses::{ConfigResponse, OnDeviceModelEntry, OnDeviceModelResponse};

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route(
            "/api/config",
            get(handle_get_config).put(handle_update_config),
        )
        .route("/api/config/routing", get(handle_get_resolved_routing))
        .route("/api/setup/status", get(handle_get_setup_status))
        .route(
            "/api/setup/anthropic-key",
            put(handle_set_anthropic_key).delete(handle_clear_anthropic_key),
        )
        .route("/api/on-device-model", get(handle_get_on_device_model))
        .route(
            "/api/on-device-model/download",
            post(handle_download_on_device_model),
        )
}

fn config_to_response(cfg: &config::Config) -> ConfigResponse {
    ConfigResponse {
        skip_apps: cfg.skip_apps.clone(),
        skip_title_patterns: cfg.skip_title_patterns.clone(),
        private_browsing_detection: cfg.private_browsing_detection,
        setup_completed: cfg.setup_completed,
        clipboard_enabled: cfg.clipboard_enabled,
        screen_capture_enabled: cfg.screen_capture_enabled,
        remote_access_enabled: false,
        open_in: cfg.open_in().map(|choice| choice.as_str().to_string()),
        routine_model: cfg.routine_model.clone(),
        synthesis_model: cfg.synthesis_model.clone(),
        external_llm_endpoint: cfg.external_llm_endpoint.clone(),
        external_llm_model: cfg.external_llm_model.clone(),
        external_llm_api_key_configured: cfg
            .external_llm_api_key
            .as_deref()
            .map(|k| !k.trim().is_empty())
            .unwrap_or(false),
        everyday_source: cfg.everyday_source.clone(),
        synthesis_source: cfg.synthesis_source.clone(),
        background_ai_enabled: Some(cfg.background_ai_enabled()),
        pages_in_chat: Some(cfg.pages_in_chat()),
        pages_in_chat_beside_model: Some(cfg.pages_in_chat_beside_model()),
        ui_language: cfg.ui_language.clone(),
        page_map_auto_suggest: cfg.page_map_auto_suggest,
        chat_check_enabled: cfg.chat_check_enabled,
        skills_from_library: cfg.skills_from_library,
        weekly_rules_enabled: cfg.weekly_rules_enabled,
        space_folders: cfg.space_folders,
    }
}

/// GET /api/config — return current config.
pub async fn handle_get_config() -> Result<Json<ConfigResponse>, ServerError> {
    let cfg = config::load_config();
    Ok(Json(config_to_response(&cfg)))
}

/// PUT /api/config — update config fields (partial update).
pub async fn handle_update_config(
    State(state): State<SharedState>,
    Json(req): Json<UpdateConfigRequest>,
) -> Result<Json<ConfigResponse>, ServerError> {
    let rules_setting_touched = req.skills_from_library.is_some();
    let external_touched = req.external_llm_endpoint.is_some()
        || req.external_llm_model.is_some()
        || req.external_llm_api_key.is_some();
    // Validated before anything is read, so a bad value 4xxes without saving.
    let everyday_pin = req
        .everyday_source
        .as_deref()
        .map(validate_everyday_source)
        .transpose()?;
    let synthesis_pin = req
        .synthesis_source
        .as_deref()
        .map(validate_synthesis_source)
        .transpose()?;
    let open_in = req.open_in.as_deref().map(validate_open_in).transpose()?;
    // Everything from the read to the save runs under the config file lock, so
    // a concurrent PUT, source add or sync cannot land between them and be
    // undone by this save. Nothing inside awaits.
    let cfg = config::update_config(|cfg| {
        if let Some(v) = req.skip_apps {
            cfg.skip_apps = v;
        }
        if let Some(v) = req.skip_title_patterns {
            cfg.skip_title_patterns = v;
        }
        if let Some(v) = req.private_browsing_detection {
            cfg.private_browsing_detection = v;
        }
        if let Some(v) = req.setup_completed {
            cfg.setup_completed = v;
        }
        if let Some(v) = req.clipboard_enabled {
            cfg.clipboard_enabled = v;
        }
        if let Some(v) = req.screen_capture_enabled {
            cfg.screen_capture_enabled = v;
        }
        if let Some(value) = open_in {
            cfg.open_in = value;
        }
        if let Some(v) = req.routine_model {
            cfg.routine_model = Some(v);
        }
        if let Some(v) = req.synthesis_model {
            cfg.synthesis_model = Some(v);
        }
        if let Some(v) = req.external_llm_endpoint {
            let endpoint = if v.is_empty() { None } else { Some(v) };
            // The saved key belongs to the address it was given for: it is
            // never sent to another one. A key sent with the change is kept.
            // A slash at the end is not another address.
            let address = |e: &Option<String>| {
                e.as_deref()
                    .map(|e| e.trim().trim_end_matches('/').to_string())
            };
            if address(&endpoint) != address(&cfg.external_llm_endpoint) {
                cfg.external_llm_api_key = None;
            }
            cfg.external_llm_endpoint = endpoint;
        }
        if let Some(v) = req.external_llm_model {
            cfg.external_llm_model = if v.is_empty() { None } else { Some(v) };
        }
        // Key lifecycle contract: omitted = preserve; null/"" = clear; value = replace.
        match req.external_llm_api_key {
            None => {}
            Some(None) => cfg.external_llm_api_key = None,
            Some(Some(v)) => {
                let trimmed = v.trim();
                cfg.external_llm_api_key = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
            }
        }
        // Per-job source pins. Validated before save so an invalid value 4xxes
        // without persisting; `""` clears the pin, omitted preserves it.
        //
        // `only_if_unset` scopes these two fields to a job that holds no pin yet.
        // It makes a fill-the-blanks write atomic: the app reads routing, sees a
        // job unpinned and writes it, and a pin the user chose between those two
        // requests survives instead of being overwritten. Validation still runs on
        // a skipped value, so a bad request is a 4xx either way.
        let only_if_unset = req.only_if_unset.unwrap_or(false);
        if let Some(pin) = everyday_pin {
            if !(only_if_unset && (cfg.everyday_source.is_some() || !cfg.background_ai_enabled())) {
                cfg.everyday_source = pin;
            }
        }
        if let Some(pin) = synthesis_pin {
            if !(only_if_unset && (cfg.synthesis_source.is_some() || !cfg.background_ai_enabled()))
            {
                cfg.synthesis_source = pin;
            }
        }
        if let Some(v) = req.page_map_auto_suggest {
            cfg.page_map_auto_suggest = v;
        }
        if let Some(v) = req.chat_check_enabled {
            cfg.chat_check_enabled = v;
        }
        if let Some(v) = req.skills_from_library {
            cfg.skills_from_library = v;
        }
        if let Some(v) = req.weekly_rules_enabled {
            cfg.weekly_rules_enabled = v;
        }
        if let Some(v) = req.space_folders {
            // Once on, pages have moved; turning it off only stops moving more.
            cfg.space_folders = Some(v);
        }
        if let Some(enabled) = req.background_ai_enabled {
            cfg.background_ai_enabled = Some(enabled);
        }
        if let Some(on) = req.pages_in_chat {
            cfg.pages_in_chat = Some(on);
        }
        if let Some(on) = req.pages_in_chat_beside_model {
            cfg.pages_in_chat_beside_model = Some(on);
        }
        if let Some(language) = req.ui_language.as_deref() {
            let language: String = language.trim().chars().take(35).collect();
            cfg.ui_language = (!language.is_empty()).then_some(language);
        }
        Ok(cfg.clone())
    })
    .map_err(|e| ServerError::Internal(e.to_string()))?;
    if external_touched {
        let mut s = state.write().await;
        apply_external_provider(&mut s, &cfg);
    }
    if rules_setting_touched {
        // Off removes the rules files Wenlan wrote; on writes them again.
        let (db, page_root) = {
            let s = state.read().await;
            (
                s.db.clone(),
                s.lint_config.page_root().map(std::path::Path::to_path_buf),
            )
        };
        if let Some(db) = db {
            crate::skill_grow::sync_rules_files_quietly(&db, page_root.as_deref()).await;
        }
    }
    Ok(Json(config_to_response(&cfg)))
}

#[derive(Debug, Serialize)]
pub struct SuccessResponse {
    pub ok: bool,
}

// ── Setup/status endpoints ─────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct SetupStatusResponse {
    pub setup_completed: bool,
    pub mode: String,
    pub anthropic_key_configured: bool,
    pub local_model_selected: Option<String>,
    pub local_model_loaded: Option<String>,
    pub local_model_cached: bool,
    pub external_llm: ExternalLlmStatus,
}

#[derive(Debug, Serialize)]
pub struct ExternalLlmStatus {
    pub configured: bool,
    pub loaded: bool,
}

#[derive(Debug, Deserialize)]
pub struct AnthropicKeyRequest {
    pub api_key: String,
}

fn has_anthropic_key(cfg: &config::Config) -> bool {
    cfg.anthropic_api_key
        .as_deref()
        .map(|key| !key.trim().is_empty())
        .unwrap_or(false)
}

fn apply_anthropic_provider(state: &mut crate::state::ServerState, cfg: &config::Config) {
    if let Some(ref key) = cfg.anthropic_api_key {
        if !key.trim().is_empty() {
            let routine_model = cfg
                .routine_model
                .clone()
                .unwrap_or_else(|| wenlan_core::llm_provider::DEFAULT_ROUTINE_MODEL.to_string());
            let synthesis_model = cfg
                .synthesis_model
                .clone()
                .unwrap_or_else(|| "claude-sonnet-4-6".to_string());
            state.api_llm = Some(Arc::new(wenlan_core::llm_provider::ApiProvider::new(
                key.clone(),
                routine_model,
            )));
            state.synthesis_llm = Some(Arc::new(wenlan_core::llm_provider::ApiProvider::new(
                key.clone(),
                synthesis_model,
            )));
            return;
        }
    }
    state.api_llm = None;
    state.synthesis_llm = None;
}

/// Validate an `everyday_source` PATCH value. `""` clears the pin; a known
/// source stores; anything else is a 4xx. No vendor is privileged — all three
/// sources are equally valid pins.
fn validate_everyday_source(v: &str) -> Result<Option<String>, ServerError> {
    match v {
        "" => Ok(None),
        "anthropic" | "external" | "on_device" => Ok(Some(v.to_string())),
        other => Err(ServerError::ValidationError(format!(
            "invalid everyday_source '{other}' (expected anthropic | external | on_device)"
        ))),
    }
}

/// Validate a `synthesis_source` PATCH value. `""` clears; a known source
/// stores; anything else is a 4xx. Pins carry no capability restriction —
/// on-device is a first-class synthesis pin. The legacy
/// `WENLAN_PREFER_ON_DEVICE_COMPILE` gate applies only to explicit foreground
/// callers of `synthesis_route`, not to background routing.
fn validate_synthesis_source(v: &str) -> Result<Option<String>, ServerError> {
    match v {
        "" => Ok(None),
        "anthropic" | "external" | "on_device" => Ok(Some(v.to_string())),
        other => Err(ServerError::ValidationError(format!(
            "invalid synthesis_source '{other}' (expected anthropic | external | on_device)"
        ))),
    }
}

/// Validate a link-opening preference. `""` and `"auto"` clear it; invalid
/// values are a bad request because the request's string is not a supported choice.
fn validate_open_in(v: &str) -> Result<Option<String>, ServerError> {
    match v {
        "" | "auto" => Ok(None),
        "app" | "web" => Ok(Some(v.to_string())),
        other => Err(ServerError::BadRequest(format!(
            "invalid open_in '{other}' (expected app | web)"
        ))),
    }
}

/// (Re)build or clear the external OpenAI-compatible provider from config.
/// Mirrors `apply_anthropic_provider` so `PUT /api/config` hot-swaps the slot.
fn apply_external_provider(state: &mut crate::state::ServerState, cfg: &config::Config) {
    match (&cfg.external_llm_endpoint, &cfg.external_llm_model) {
        (Some(endpoint), Some(model)) if !endpoint.is_empty() && !model.is_empty() => {
            state.external_llm = Some(Arc::new(
                wenlan_core::llm_provider::OpenAICompatibleProvider::new_with_key(
                    endpoint.clone(),
                    model.clone(),
                    cfg.external_llm_api_key.clone(),
                ),
            ));
        }
        _ => {
            state.external_llm = None;
        }
    }
}

/// GET /api/setup/status — return setup + model/key status for every client.
pub async fn handle_get_setup_status(
    State(state): State<SharedState>,
) -> Result<Json<SetupStatusResponse>, ServerError> {
    let cfg = config::load_config();
    let selected_model = cfg
        .on_device_model
        .as_deref()
        .map(|id| on_device_models::resolve_or_default(Some(id)));
    let local_model_cached = selected_model
        .map(on_device_models::is_cached)
        .unwrap_or(false);
    let (local_model_loaded, external_loaded) = {
        let s = state.read().await;
        (s.loaded_on_device_model.clone(), s.external_llm.is_some())
    };
    let anthropic_key_configured = has_anthropic_key(&cfg);
    let mode = if anthropic_key_configured {
        "anthropic-key"
    } else if selected_model.is_some() {
        "local-model"
    } else {
        "basic-memory"
    };
    let external_configured = matches!(
        (&cfg.external_llm_endpoint, &cfg.external_llm_model),
        (Some(e), Some(m)) if !e.is_empty() && !m.is_empty()
    );

    Ok(Json(SetupStatusResponse {
        setup_completed: cfg.setup_completed,
        mode: mode.to_string(),
        anthropic_key_configured,
        local_model_selected: selected_model.map(|model| model.id.to_string()),
        local_model_loaded,
        local_model_cached,
        external_llm: ExternalLlmStatus {
            configured: external_configured,
            loaded: external_loaded,
        },
    }))
}

// ── Resolved routing endpoint ───────────────────────────────────────────────

/// Resolved route for one job class: the source that serves it, the model, and
/// how it was chosen.
#[derive(Debug, Clone, Serialize)]
pub struct JobRoute {
    /// The RESOLVED source that serves this job.
    /// everyday: "anthropic" | "external" | "on_device" | "basic";
    /// synthesis: "anthropic" | "external" | "on_device" | "none".
    pub source: String,
    pub model: Option<String>,
    /// "pinned" (explicit source pin honored), "pinned_unavailable" (the exact
    /// pinned source is not loaded), or "unconfigured" (no source was approved).
    pub mode: String,
    /// The raw configured source pin for this job, or `null` when unpinned.
    /// On `pinned_unavailable`, `source` remains the exact pinned source while
    /// `model` is null; the daemon never silently crosses to another source.
    /// everyday: "anthropic" | "external" | "on_device"; synthesis: "anthropic"
    /// | "external".
    pub pin: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AnthropicPool {
    pub configured: bool,
    pub everyday_model: Option<String>,
    pub synthesis_model: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ExternalPool {
    pub endpoint: String,
    pub model: String,
}

#[derive(Debug, Serialize)]
pub struct OnDevicePool {
    pub selected: Option<String>,
    pub loaded: bool,
    pub loading: bool,
}

#[derive(Debug, Serialize)]
pub struct RoutingPool {
    pub anthropic: AnthropicPool,
    pub external: Option<ExternalPool>,
    pub on_device: Option<OnDevicePool>,
}

#[derive(Debug, Serialize)]
pub struct ResolvedRoutingResponse {
    pub everyday: JobRoute,
    pub synthesis: JobRoute,
    pub pool: RoutingPool,
}

/// Resolve both job routes from config pins against the live provider slots.
///
/// Shared by `GET /api/config/routing` and `GET /api/activity` so the two
/// routes cannot drift: both run the exact hard-pin resolvers background work
/// runs. Missing pins authorize no inference; an unavailable pin remains
/// pinned and never falls back across sources.
pub(crate) fn resolve_job_routes(
    cfg: &config::Config,
    s: &crate::state::ServerState,
) -> (JobRoute, JobRoute) {
    // Live resolution — the exact hard-pin resolvers background work runs, so
    // display cannot drift from behavior.
    let everyday_pin = wenlan_core::refinery::EverydaySource::parse(cfg.everyday_source.as_deref());
    let everyday_route = wenlan_core::refinery::resolve_everyday(
        everyday_pin,
        s.api_llm.as_ref(),
        s.external_llm.as_ref(),
        s.llm.as_ref(),
    );
    let everyday = JobRoute {
        source: everyday_route.source.as_str().to_string(),
        model: everyday_route.llm.map(|p| p.model_id()),
        mode: everyday_route.mode.as_str().to_string(),
        pin: cfg.everyday_source.clone(),
    };
    let synthesis_pin =
        wenlan_core::refinery::SynthesisSource::parse(cfg.synthesis_source.as_deref());
    let synth_route = wenlan_core::refinery::resolve_synthesis(
        synthesis_pin,
        s.synthesis_llm.as_ref(),
        s.api_llm.as_ref(),
        s.external_llm.as_ref(),
        s.llm.as_ref(),
    );
    let synthesis = JobRoute {
        source: synth_route.source.as_str().to_string(),
        model: synth_route.llm.map(|p| p.model_id()),
        mode: synth_route.mode.as_str().to_string(),
        pin: cfg.synthesis_source.clone(),
    };
    (everyday, synthesis)
}

/// GET /api/config/routing — resolved per-job routing derived at request time
/// from the live provider slots, using the SAME hard-pin resolvers the refinery
/// runs so what the app displays cannot drift from what the daemon does. Never
/// includes key material.
pub async fn handle_get_resolved_routing(
    State(state): State<SharedState>,
) -> Result<Json<ResolvedRoutingResponse>, ServerError> {
    let cfg = config::load_config();
    let s = state.read().await;

    let (everyday, synthesis) = resolve_job_routes(&cfg, &s);

    // Pool — the configuration view (what each lane WOULD use). Anthropic model
    // names come from the live slot when loaded, else the configured default,
    // matching `apply_anthropic_provider`.
    let anthropic_configured = has_anthropic_key(&cfg);
    let anthropic = AnthropicPool {
        configured: anthropic_configured,
        everyday_model: anthropic_configured.then(|| {
            s.api_llm.as_ref().map(|p| p.model_id()).unwrap_or_else(|| {
                cfg.routine_model
                    .clone()
                    .unwrap_or_else(|| wenlan_core::llm_provider::DEFAULT_ROUTINE_MODEL.to_string())
            })
        }),
        synthesis_model: anthropic_configured.then(|| {
            s.synthesis_llm
                .as_ref()
                .map(|p| p.model_id())
                .unwrap_or_else(|| {
                    cfg.synthesis_model
                        .clone()
                        .unwrap_or_else(|| "claude-sonnet-4-6".to_string())
                })
        }),
    };
    let external = match (&cfg.external_llm_endpoint, &cfg.external_llm_model) {
        (Some(endpoint), Some(model)) if !endpoint.is_empty() && !model.is_empty() => {
            Some(ExternalPool {
                endpoint: endpoint.clone(),
                model: model.clone(),
            })
        }
        _ => None,
    };
    let selected = cfg.on_device_model.as_deref().map(|id| {
        on_device_models::resolve_or_default(Some(id))
            .id
            .to_string()
    });
    let on_device = if selected.is_some() || s.loaded_on_device_model.is_some() || s.llm.is_some() {
        Some(OnDevicePool {
            selected,
            loaded: s.loaded_on_device_model.is_some(),
            loading: s
                .startup_model_load_reserved
                .load(std::sync::atomic::Ordering::Acquire),
        })
    } else {
        None
    };

    Ok(Json(ResolvedRoutingResponse {
        everyday,
        synthesis,
        pool: RoutingPool {
            anthropic,
            external,
            on_device,
        },
    }))
}

/// PUT /api/setup/anthropic-key — save and hot-load the Anthropic provider.
pub async fn handle_set_anthropic_key(
    State(state): State<SharedState>,
    Json(req): Json<AnthropicKeyRequest>,
) -> Result<Json<SuccessResponse>, ServerError> {
    let key = req.api_key.trim().to_string();
    if key.is_empty() {
        return Err(ServerError::ValidationError(
            "api_key cannot be empty".into(),
        ));
    }
    let cfg = config::update_config(|cfg| {
        cfg.setup_completed = true;
        cfg.anthropic_api_key = Some(key);
        Ok(cfg.clone())
    })
    .map_err(|e| ServerError::Internal(e.to_string()))?;
    {
        let mut s = state.write().await;
        apply_anthropic_provider(&mut s, &cfg);
    }
    Ok(Json(SuccessResponse { ok: true }))
}

/// DELETE /api/setup/anthropic-key — clear the Anthropic provider.
pub async fn handle_clear_anthropic_key(
    State(state): State<SharedState>,
) -> Result<Json<SuccessResponse>, ServerError> {
    let cfg = config::update_config(|cfg| {
        cfg.anthropic_api_key = None;
        Ok(cfg.clone())
    })
    .map_err(|e| ServerError::Internal(e.to_string()))?;
    {
        let mut s = state.write().await;
        apply_anthropic_provider(&mut s, &cfg);
    }
    Ok(Json(SuccessResponse { ok: true }))
}

// ── On-device model endpoints ──────────────────────────────────────────────

/// This computer's hardware, read once per daemon run: memory and GPUs do
/// not change while it runs. Free disk space is re-read on every call.
fn local_hardware() -> Option<on_device_models::LocalHardware> {
    static HARDWARE: std::sync::OnceLock<Option<on_device_models::LocalHardware>> =
        std::sync::OnceLock::new();
    let fixed = HARDWARE
        .get_or_init(on_device_models::detect_local_hardware)
        .clone()?;
    let fresh = on_device_models::detect_local_hardware();
    Some(on_device_models::LocalHardware {
        free_disk_gb: fresh.and_then(|hw| hw.free_disk_gb),
        ..fixed
    })
}

/// The catalog as this computer sees it: which models fit, which may be
/// slow, and which few are offered before "Show all". Without a hardware
/// reading every model is offered as fitting and none is shortlisted.
fn model_entries(
    hardware: Option<&on_device_models::LocalHardware>,
    cached: impl Fn(&OnDeviceModel) -> bool,
) -> Vec<OnDeviceModelEntry> {
    let shortlist: Vec<&str> = hardware
        .map(|hw| {
            on_device_models::shortlist(hw, &cached)
                .iter()
                .map(|m| m.id)
                .collect()
        })
        .unwrap_or_default();
    on_device_models::MODELS
        .iter()
        .map(|model| {
            let is_cached = cached(model);
            let fit = hardware.map(|hw| on_device_models::model_fit(model, hw, is_cached));
            OnDeviceModelEntry {
                id: model.id.to_string(),
                display_name: model.display_name.to_string(),
                param_count: model.param_count.to_string(),
                ram_required_gb: model.ram_required_gb,
                file_size_gb: model.file_size_gb,
                cached: is_cached,
                fits: fit != Some(on_device_models::ModelFit::TooLarge),
                may_be_slow: fit == Some(on_device_models::ModelFit::MaybeSlow),
                no_disk_space: fit == Some(on_device_models::ModelFit::NoDiskSpace),
                shortlisted: shortlist.contains(&model.id),
            }
        })
        .collect()
}

#[cfg(test)]
mod model_entries_tests {
    use super::*;

    fn pc(vram: Option<f64>) -> on_device_models::LocalHardware {
        on_device_models::LocalHardware {
            total_ram_gb: 16.0,
            unified_memory: false,
            dedicated_vram_gb: vram,
            free_disk_gb: Some(6.0),
        }
    }

    #[test]
    fn a_16_gb_pc_gets_three_offers_and_marks_slow_too_large_and_no_disk() {
        let hw = pc(Some(8.0));
        let entries = model_entries(Some(&hw), |m| m.id == "qwen3-4b");
        let by_id = |id: &str| entries.iter().find(|e| e.id == id).unwrap();
        assert_eq!(entries.iter().filter(|e| e.shortlisted).count(), 3);
        assert!(by_id("qwen3-4b").fits && !by_id("qwen3-4b").may_be_slow);
        assert!(by_id("gemma4-e4b").fits && !by_id("gemma4-e4b").may_be_slow);
        assert!(!by_id("qwen3.6-35b-a3b").fits);
        // 7.1 GB download, 6 GB free.
        assert!(by_id("gemma4-12b").no_disk_space);
        assert!(by_id("qwen3.5-9b").fits && !by_id("qwen3.5-9b").no_disk_space);
        assert!(entries
            .iter()
            .filter(|e| e.shortlisted)
            .all(|e| e.fits && !e.no_disk_space));
    }

    #[test]
    fn without_a_hardware_reading_everything_is_offered_and_nothing_shortlisted() {
        let entries = model_entries(None, |_| false);
        assert!(entries
            .iter()
            .all(|e| e.fits && !e.may_be_slow && !e.no_disk_space && !e.shortlisted));
    }
}

/// GET /api/on-device-model — returns the list of models with cache/load state.
pub async fn handle_get_on_device_model(
    State(state): State<SharedState>,
) -> Result<Json<OnDeviceModelResponse>, ServerError> {
    let cfg = config::load_config();
    let loaded = {
        let s = state.read().await;
        s.loaded_on_device_model.clone()
    };
    let hardware = tokio::task::spawn_blocking(local_hardware)
        .await
        .map_err(|e| ServerError::Internal(format!("hardware read panicked: {e}")))?;
    let total_ram_gb = hardware.as_ref().map(|hw| hw.total_ram_gb);
    let models = model_entries(hardware.as_ref(), on_device_models::is_cached);
    // Resolve selected against registry so stale config values map to the default,
    // but keep local memory distinct from "default local model selected".
    let selected = cfg
        .on_device_model
        .as_deref()
        .map(|id| on_device_models::resolve_or_default(Some(id)))
        .map(|model| model.id.to_string());
    Ok(Json(OnDeviceModelResponse {
        loaded,
        selected,
        models,
        total_ram_gb,
    }))
}

/// The whole config diff the on-device download persists: the selected model,
/// and setup marked complete because choosing a model completes it.
///
/// Extracted from the handler so it can be tested without a real multi-GB
/// download. What the test is for is the negative: this route must not write a
/// routing pin. Downloading a model is not choosing it for a job, and a pin
/// written here would silently overwrite a choice the user made in Settings.
/// Filling an unpinned job is the app's launch-time job, through
/// `PUT /api/config` with `only_if_unset`, where the user's pin always wins.
fn apply_on_device_selection(cfg: &mut config::Config, model_id: &str) {
    cfg.setup_completed = true;
    cfg.on_device_model = Some(model_id.to_string());
}

#[cfg(test)]
mod on_device_selection_tests {
    use super::*;

    #[test]
    fn download_selects_the_model_and_writes_no_routing_pin() {
        let mut cfg = config::Config::default();
        apply_on_device_selection(&mut cfg, "qwen3-4b");
        assert_eq!(cfg.on_device_model.as_deref(), Some("qwen3-4b"));
        assert!(cfg.setup_completed);
        // The point of the test: a download leaves both jobs as it found them.
        assert!(cfg.everyday_source.is_none());
        assert!(cfg.synthesis_source.is_none());
    }

    #[test]
    fn download_leaves_pins_the_user_already_chose_untouched() {
        let mut cfg = config::Config {
            everyday_source: Some("anthropic".to_string()),
            synthesis_source: Some("external".to_string()),
            ..config::Config::default()
        };
        apply_on_device_selection(&mut cfg, "qwen3-4b");
        assert_eq!(cfg.everyday_source.as_deref(), Some("anthropic"));
        assert_eq!(cfg.synthesis_source.as_deref(), Some("external"));
    }
}

/// POST /api/on-device-model/download — download (if needed) and hot-load a model.
///
/// This is a long-running endpoint: the HTTP request stays open until the
/// download + engine init completes. For a 2.7GB model on a fresh laptop this
/// can take minutes. The client should set a generous timeout.
pub async fn handle_download_on_device_model(
    State(state): State<SharedState>,
    Json(req): Json<OnDeviceModelRequest>,
) -> Result<Json<SuccessResponse>, ServerError> {
    // Validate the id against the registry.
    let Some(model) = on_device_models::get_model(&req.model_id) else {
        return Err(ServerError::ValidationError(format!(
            "unknown on-device model id: {}",
            req.model_id
        )));
    };
    let model_id = model.id.to_string();

    // Run the blocking download + engine init on a dedicated thread so the
    // async runtime stays responsive.
    let provider: Arc<dyn wenlan_core::llm_provider::LlmProvider> =
        tokio::task::spawn_blocking(move || {
            let provider =
                wenlan_core::llm_provider::OnDeviceProvider::new_with_model(Some(&model_id))?;
            Ok::<_, wenlan_core::error::WenlanError>(
                Arc::new(provider) as Arc<dyn wenlan_core::llm_provider::LlmProvider>
            )
        })
        .await
        .map_err(|e| ServerError::Internal(format!("download task panicked: {}", e)))?
        .map_err(|e| ServerError::Internal(format!("download failed: {}", e)))?;

    // Persist the selection.
    config::update_config(|cfg| {
        apply_on_device_selection(cfg, &req.model_id);
        Ok(())
    })
    .map_err(|e| ServerError::Internal(e.to_string()))?;

    // Hot-swap the provider in ServerState. The old provider (if any) is
    // dropped here; its worker thread exits when the channel closes.
    {
        let mut s = state.write().await;
        s.llm = Some(provider);
        s.loaded_on_device_model = Some(req.model_id.clone());
    }

    tracing::info!("[on-device] model {} downloaded and loaded", req.model_id);
    Ok(Json(SuccessResponse { ok: true }))
}

#[cfg(test)]
mod setup_status_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::Value;
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    use super::*;
    use crate::state::ServerState;

    struct WenlanDataDirGuard {
        previous: Option<std::ffi::OsString>,
        _tmp: tempfile::TempDir,
    }

    impl WenlanDataDirGuard {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let previous = std::env::var_os("WENLAN_DATA_DIR");
            std::env::set_var("WENLAN_DATA_DIR", tmp.path());
            Self {
                previous,
                _tmp: tmp,
            }
        }
    }

    impl Drop for WenlanDataDirGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => std::env::set_var("WENLAN_DATA_DIR", value),
                None => std::env::remove_var("WENLAN_DATA_DIR"),
            }
        }
    }

    async fn response_json(resp: axum::response::Response) -> Value {
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// Minimal provider for seeding routing slots in endpoint tests: a fixed
    /// backend + model id, always available; `generate` is never called.
    struct PinTestProvider {
        backend: wenlan_core::llm_provider::LlmBackend,
        model: &'static str,
    }

    #[async_trait::async_trait]
    impl wenlan_core::llm_provider::LlmProvider for PinTestProvider {
        async fn generate(
            &self,
            _request: wenlan_core::llm_provider::LlmRequest,
        ) -> Result<String, wenlan_core::llm_provider::LlmError> {
            unreachable!("routing endpoint never calls generate()")
        }
        fn is_available(&self) -> bool {
            true
        }
        fn name(&self) -> &str {
            self.model
        }
        fn backend(&self) -> wenlan_core::llm_provider::LlmBackend {
            self.backend
        }
        fn model_id(&self) -> String {
            self.model.to_string()
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn setup_status_defaults_to_basic_memory() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = WenlanDataDirGuard::new();
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/setup/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        let body = response_json(resp).await;
        assert_eq!(body["setup_completed"], false);
        assert_eq!(body["mode"], "basic-memory");
        assert_eq!(body["anthropic_key_configured"], false);
        assert_eq!(body["local_model_selected"], Value::Null);
        assert_eq!(body["external_llm"]["configured"], false);
        assert_eq!(body["external_llm"]["loaded"], false);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn setup_status_reports_external_llm_state() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = WenlanDataDirGuard::new();
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state.clone());

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/setup/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = response_json(resp).await;
        assert_eq!(body["external_llm"]["configured"], false);
        assert_eq!(body["external_llm"]["loaded"], false);

        // Configure via PUT /api/config -> hot-swap makes it configured AND loaded.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/config")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"external_llm_endpoint":"http://localhost:11434/v1","external_llm_model":"llama3"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/setup/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = response_json(resp).await;
        assert_eq!(body["external_llm"]["configured"], true);
        assert_eq!(body["external_llm"]["loaded"], true);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn routing_defaults_to_basic_and_none() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = WenlanDataDirGuard::new();
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/config/routing")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = response_json(resp).await;
        assert_eq!(body["everyday"]["source"], "basic");
        assert_eq!(body["everyday"]["model"], Value::Null);
        assert_eq!(body["everyday"]["mode"], "unconfigured");
        // No pins configured → pin is null on both jobs (present key, null value).
        assert_eq!(body["everyday"]["pin"], Value::Null);
        assert_eq!(body["synthesis"]["source"], "none");
        assert_eq!(body["synthesis"]["mode"], "unconfigured");
        assert_eq!(body["synthesis"]["pin"], Value::Null);
        assert_eq!(body["pool"]["anthropic"]["configured"], false);
        assert_eq!(body["pool"]["anthropic"]["everyday_model"], Value::Null);
        assert_eq!(body["pool"]["external"], Value::Null);
        assert_eq!(body["pool"]["on_device"], Value::Null);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn routing_reports_selected_model_waiting_for_startup_admission() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = WenlanDataDirGuard::new();
        let mut cfg = config::load_config();
        cfg.on_device_model = Some("qwen3-4b".to_string());
        config::save_config(&cfg).unwrap();

        let state = Arc::new(RwLock::new(ServerState::default()));
        state
            .read()
            .await
            .startup_model_load_reserved
            .store(true, std::sync::atomic::Ordering::Release);
        let app = crate::router::build_router(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/config/routing")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = response_json(resp).await;
        assert_eq!(body["pool"]["on_device"]["selected"], "qwen3-4b");
        assert_eq!(body["pool"]["on_device"]["loaded"], false);
        assert_eq!(body["pool"]["on_device"]["loading"], true);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn routing_reports_external_pool_without_using_it_unpinned_and_omits_keys() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = WenlanDataDirGuard::new();
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);

        // Hot-swap an external provider via PUT /api/config, including a key.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/config")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"external_llm_endpoint":"http://localhost:11434/v1","external_llm_model":"llama3","external_llm_api_key":"sk-secret-should-not-leak"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/config/routing")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = response_json(resp).await;
        // Being configured is capability, not consent: neither background job
        // may use the external provider until its source is explicitly pinned.
        assert_eq!(body["everyday"]["source"], "basic");
        assert_eq!(body["everyday"]["model"], Value::Null);
        assert_eq!(body["everyday"]["mode"], "unconfigured");
        assert_eq!(body["synthesis"]["source"], "none");
        assert_eq!(body["synthesis"]["model"], Value::Null);
        assert_eq!(body["synthesis"]["mode"], "unconfigured");
        assert_eq!(body["pool"]["anthropic"]["configured"], false);
        assert_eq!(
            body["pool"]["external"]["endpoint"],
            "http://localhost:11434/v1"
        );
        assert_eq!(body["pool"]["external"]["model"], "llama3");
        // The API key must never appear anywhere in the response.
        assert!(!serde_json::to_string(&body).unwrap().contains("sk-secret"));
    }

    /// THE headline: everyday pinned to on-device while an Anthropic key is
    /// configured — a mix that was unreachable before pins (api_llm always won).
    /// The pin is stored through the real PATCH route, then reflected by GET.
    #[tokio::test(flavor = "current_thread")]
    async fn routing_honors_everyday_on_device_pin_over_anthropic_key() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = WenlanDataDirGuard::new();

        // Seed an Anthropic key on disk so the pool reports it configured.
        let mut cfg = config::load_config();
        cfg.anthropic_api_key = Some("sk-ant-test-key".to_string());
        config::save_config(&cfg).unwrap();

        // Providers can't be built from config alone in a unit test, so seed the
        // live slots directly: an on-device model plus the Anthropic slots.
        let state = Arc::new(RwLock::new(ServerState::default()));
        {
            let mut s = state.write().await;
            s.llm = Some(Arc::new(PinTestProvider {
                backend: wenlan_core::llm_provider::LlmBackend::OnDevice,
                model: "qwen3-4b",
            }));
            s.loaded_on_device_model = Some("qwen3-4b".to_string());
            s.api_llm = Some(Arc::new(PinTestProvider {
                backend: wenlan_core::llm_provider::LlmBackend::Api,
                model: "claude-haiku",
            }));
            s.synthesis_llm = Some(Arc::new(PinTestProvider {
                backend: wenlan_core::llm_provider::LlmBackend::Api,
                model: "claude-sonnet",
            }));
        }
        let app = crate::router::build_router(state.clone());

        // Pin everyday to on-device through the real PATCH route.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/config")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"everyday_source":"on_device"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/config/routing")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = response_json(resp).await;
        // Everyday follows the pin to on-device even though Anthropic is present.
        assert_eq!(body["everyday"]["source"], "on_device");
        assert_eq!(body["everyday"]["mode"], "pinned");
        assert_eq!(body["everyday"]["model"], "qwen3-4b");
        // The raw pin is echoed alongside the resolved source.
        assert_eq!(body["everyday"]["pin"], "on_device");
        // Anthropic is configured but cannot serve unpinned synthesis work.
        assert_eq!(body["pool"]["anthropic"]["configured"], true);
        assert_eq!(body["synthesis"]["source"], "none");
        assert_eq!(body["synthesis"]["model"], Value::Null);
        assert_eq!(body["synthesis"]["mode"], "unconfigured");
        assert_eq!(body["synthesis"]["pin"], Value::Null);
    }

    /// Synthesis counterpart of the headline: pinned to on-device while an
    /// Anthropic key is configured. Proves GET /api/config/routing reports
    /// on_device for synthesis with no compile gate.
    #[tokio::test(flavor = "current_thread")]
    async fn routing_honors_synthesis_on_device_pin() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = WenlanDataDirGuard::new();

        // Seed an Anthropic key so the pool reports it configured.
        let mut cfg = config::load_config();
        cfg.anthropic_api_key = Some("sk-ant-test-key".to_string());
        config::save_config(&cfg).unwrap();

        let state = Arc::new(RwLock::new(ServerState::default()));
        {
            let mut s = state.write().await;
            s.llm = Some(Arc::new(PinTestProvider {
                backend: wenlan_core::llm_provider::LlmBackend::OnDevice,
                model: "qwen3-4b",
            }));
            s.loaded_on_device_model = Some("qwen3-4b".to_string());
            s.api_llm = Some(Arc::new(PinTestProvider {
                backend: wenlan_core::llm_provider::LlmBackend::Api,
                model: "claude-haiku",
            }));
            s.synthesis_llm = Some(Arc::new(PinTestProvider {
                backend: wenlan_core::llm_provider::LlmBackend::Api,
                model: "claude-sonnet",
            }));
        }
        let app = crate::router::build_router(state.clone());

        // Pin synthesis to on-device through the real PATCH route.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/config")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"synthesis_source":"on_device"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/config/routing")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = response_json(resp).await;
        // Synthesis follows the pin to on-device even though Anthropic is present.
        assert_eq!(body["synthesis"]["source"], "on_device");
        assert_eq!(body["synthesis"]["mode"], "pinned");
        assert_eq!(body["synthesis"]["model"], "qwen3-4b");
        assert_eq!(body["synthesis"]["pin"], "on_device");
        // Anthropic is still configured; unpinned everyday inference is disabled.
        assert_eq!(body["pool"]["anthropic"]["configured"], true);
        assert_eq!(body["everyday"]["source"], "basic");
        assert_eq!(body["everyday"]["model"], Value::Null);
        assert_eq!(body["everyday"]["mode"], "unconfigured");
        assert_eq!(body["everyday"]["pin"], Value::Null);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn routing_keeps_unavailable_pins_without_cross_source_fallback() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = WenlanDataDirGuard::new();

        let mut cfg = config::load_config();
        cfg.everyday_source = Some("external".to_string());
        cfg.synthesis_source = Some("external".to_string());
        cfg.anthropic_api_key = Some("sk-ant-test-key".to_string());
        config::save_config(&cfg).unwrap();

        // Anthropic is live, but the explicitly pinned external slot is absent.
        let state = Arc::new(RwLock::new(ServerState::default()));
        {
            let mut s = state.write().await;
            s.api_llm = Some(Arc::new(PinTestProvider {
                backend: wenlan_core::llm_provider::LlmBackend::Api,
                model: "claude-haiku",
            }));
            s.synthesis_llm = Some(Arc::new(PinTestProvider {
                backend: wenlan_core::llm_provider::LlmBackend::Api,
                model: "claude-sonnet",
            }));
        }
        let app = crate::router::build_router(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/config/routing")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = response_json(resp).await;

        for job in ["everyday", "synthesis"] {
            assert_eq!(body[job]["source"], "external");
            assert_eq!(body[job]["model"], Value::Null);
            assert_eq!(body[job]["mode"], "pinned_unavailable");
            assert_eq!(body[job]["pin"], "external");
        }
    }

    /// Divergence case: config on disk has endpoint+model set (so `configured`
    /// is true), but ServerState was built fresh — never hot-swapped by a PUT
    /// /api/config call — so `external_llm` in state is still `None`
    /// (`loaded` is false). This is the case a daemon restart hits: config
    /// persists across restarts, but the in-memory provider slot does not
    /// until something re-loads it.
    #[tokio::test(flavor = "current_thread")]
    async fn setup_status_reports_configured_but_not_loaded_when_state_untouched() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = WenlanDataDirGuard::new();

        // Seed the config file directly — bypass PUT /api/config entirely so
        // no hot-swap ever runs.
        let mut cfg = config::load_config();
        cfg.external_llm_endpoint = Some("http://localhost:11434/v1".to_string());
        cfg.external_llm_model = Some("llama3".to_string());
        config::save_config(&cfg).unwrap();

        // Fresh ServerState: external_llm defaults to None (never hot-swapped).
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/setup/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        let body = response_json(resp).await;
        assert_eq!(body["external_llm"]["configured"], true);
        assert_eq!(body["external_llm"]["loaded"], false);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn set_anthropic_key_marks_setup_completed_and_hot_loads_provider() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = WenlanDataDirGuard::new();
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state.clone());

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/setup/anthropic-key")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"api_key":"sk-ant-test"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let cfg = config::load_config();
        assert!(cfg.setup_completed);
        assert_eq!(cfg.anthropic_api_key.as_deref(), Some("sk-ant-test"));
        {
            let s = state.read().await;
            assert!(s.api_llm.is_some());
            assert!(s.synthesis_llm.is_some());
        }

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/setup/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = response_json(resp).await;
        assert_eq!(body["setup_completed"], true);
        assert_eq!(body["mode"], "anthropic-key");
        assert_eq!(body["anthropic_key_configured"], true);
    }
}

#[cfg(test)]
mod config_model_fields_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::Value;
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    use super::*;
    use crate::state::ServerState;

    struct DataDirGuard {
        previous: Option<std::ffi::OsString>,
        _tmp: tempfile::TempDir,
    }

    impl DataDirGuard {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let previous = std::env::var_os("WENLAN_DATA_DIR");
            std::env::set_var("WENLAN_DATA_DIR", tmp.path());
            Self {
                previous,
                _tmp: tmp,
            }
        }
    }

    impl Drop for DataDirGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => std::env::set_var("WENLAN_DATA_DIR", value),
                None => std::env::remove_var("WENLAN_DATA_DIR"),
            }
        }
    }

    async fn response_json(resp: axum::response::Response) -> Value {
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn get_config_returns_null_model_fields_by_default() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let state = std::sync::Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/config")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        let body = response_json(resp).await;
        // Optional fields absent when None
        assert_eq!(body["routine_model"], Value::Null);
        assert_eq!(body["synthesis_model"], Value::Null);
        assert_eq!(body["external_llm_endpoint"], Value::Null);
        assert_eq!(body["external_llm_model"], Value::Null);
        assert_eq!(body["background_ai_enabled"], false);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn put_config_round_trips_model_fields() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let state = std::sync::Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);

        let body = serde_json::json!({
            "routine_model": "claude-haiku-4-5-20251001",
            "synthesis_model": "claude-opus-4-6",
            "external_llm_endpoint": "http://localhost:11434/v1",
            "external_llm_model": "llama3"
        });

        let resp = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/config")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_string(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        let resp_body = response_json(resp).await;
        assert_eq!(resp_body["routine_model"], "claude-haiku-4-5-20251001");
        assert_eq!(resp_body["synthesis_model"], "claude-opus-4-6");
        assert_eq!(
            resp_body["external_llm_endpoint"],
            "http://localhost:11434/v1"
        );
        assert_eq!(resp_body["external_llm_model"], "llama3");

        // Verify persisted to disk
        let cfg = config::load_config();
        assert_eq!(
            cfg.routine_model.as_deref(),
            Some("claude-haiku-4-5-20251001")
        );
        assert_eq!(cfg.synthesis_model.as_deref(), Some("claude-opus-4-6"));
        assert_eq!(
            cfg.external_llm_endpoint.as_deref(),
            Some("http://localhost:11434/v1")
        );
        assert_eq!(cfg.external_llm_model.as_deref(), Some("llama3"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn put_config_toggles_page_map_auto_suggest_and_preserves_when_omitted() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let state = std::sync::Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);

        async fn put(app: &crate::router::AppRouter, body: serde_json::Value) -> Value {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("PUT")
                        .uri("/api/config")
                        .header("content-type", "application/json")
                        .body(Body::from(body.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            response_json(resp).await
        }

        // Set true explicitly — response echoes it and it persists.
        let body = put(&app, serde_json::json!({"page_map_auto_suggest": true})).await;
        assert_eq!(body["page_map_auto_suggest"], true);
        assert!(config::load_config().page_map_auto_suggest);

        // Omitting the field preserves the stored value.
        let body = put(&app, serde_json::json!({"clipboard_enabled": true})).await;
        assert_eq!(body["page_map_auto_suggest"], true);
        assert!(config::load_config().page_map_auto_suggest);

        // Flip to false — response echoes it and it persists.
        let body = put(&app, serde_json::json!({"page_map_auto_suggest": false})).await;
        assert_eq!(body["page_map_auto_suggest"], false);
        assert!(!config::load_config().page_map_auto_suggest);
    }

    /// "Lock pages I've written" is gone (per-sentence protection replaced
    /// it): the config route no longer reports it, and an older app that
    /// still sends it gets an ordinary save with the field ignored.
    #[tokio::test(flavor = "current_thread")]
    async fn lock_my_pages_is_no_longer_a_setting() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let state = std::sync::Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);

        async fn send(app: &crate::router::AppRouter, method: &str, body: Option<Value>) -> Value {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri("/api/config")
                        .header("content-type", "application/json")
                        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            response_json(resp).await
        }

        assert!(send(&app, "GET", None).await.get("lock_my_pages").is_none());
        let body = send(
            &app,
            "PUT",
            Some(serde_json::json!({"lock_my_pages": true, "clipboard_enabled": true})),
        )
        .await;
        assert!(body.get("lock_my_pages").is_none(), "{body}");
    }
}

#[cfg(test)]
mod external_llm_lifecycle_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::Value;
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    use super::*;
    use crate::state::ServerState;

    struct DataDirGuard {
        previous: Option<std::ffi::OsString>,
        _tmp: tempfile::TempDir,
    }

    impl DataDirGuard {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let previous = std::env::var_os("WENLAN_DATA_DIR");
            std::env::set_var("WENLAN_DATA_DIR", tmp.path());
            Self {
                previous,
                _tmp: tmp,
            }
        }
    }

    impl Drop for DataDirGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => std::env::set_var("WENLAN_DATA_DIR", value),
                None => std::env::remove_var("WENLAN_DATA_DIR"),
            }
        }
    }

    async fn response_json(resp: axum::response::Response) -> Value {
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn put_config(
        app: &crate::router::AppRouter,
        body: serde_json::Value,
    ) -> (StatusCode, Value) {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/config")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        (status, response_json(resp).await)
    }

    async fn get_config(app: &crate::router::AppRouter) -> Value {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/config")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        response_json(resp).await
    }

    #[tokio::test(flavor = "current_thread")]
    async fn background_ai_toggle_persists_without_clearing_pins_or_autofilling_while_off() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let app =
            crate::router::build_router(std::sync::Arc::new(RwLock::new(ServerState::default())));
        assert_eq!(get_config(&app).await["background_ai_enabled"], false);

        let (status, body) = put_config(
            &app,
            serde_json::json!({
                "background_ai_enabled": true,
                "everyday_source": "on_device"
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["background_ai_enabled"], true);
        assert_eq!(body["everyday_source"], "on_device");

        let (status, body) =
            put_config(&app, serde_json::json!({"background_ai_enabled": false})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["everyday_source"], "on_device");
        assert!(!config::load_config().background_ai_enabled());

        let (status, body) = put_config(
            &app,
            serde_json::json!({
                "synthesis_source": "anthropic", "only_if_unset": true
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["synthesis_source"], Value::Null);

        let (status, body) =
            put_config(&app, serde_json::json!({"background_ai_enabled": true})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["background_ai_enabled"], true);
        assert_eq!(body["everyday_source"], "on_device");
        assert!(config::load_config().background_ai_enabled());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn background_ai_off_survives_delayed_source_or_provider_config_save() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let app =
            crate::router::build_router(std::sync::Arc::new(RwLock::new(ServerState::default())));
        let (status, _) = put_config(
            &app,
            serde_json::json!({
                "background_ai_enabled": true, "everyday_source": "on_device"
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        // The source/key handlers load this snapshot before asynchronous work.
        let mut delayed = config::load_config();
        let (status, body) =
            put_config(&app, serde_json::json!({"background_ai_enabled": false})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["background_ai_enabled"], false);
        delayed.anthropic_api_key = Some("test-only-key".into());
        config::save_config(&delayed).unwrap();
        assert_eq!(get_config(&app).await["background_ai_enabled"], false);
        assert_eq!(get_config(&app).await["everyday_source"], "on_device");
        assert_eq!(
            config::load_config().anthropic_api_key.as_deref(),
            Some("test-only-key")
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn background_ai_legacy_config_exposes_effective_preference_to_clients() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        std::fs::write(
            _env._tmp.path().join("config.json"),
            r#"{"everyday_source":"on_device"}"#,
        )
        .unwrap();
        let app =
            crate::router::build_router(std::sync::Arc::new(RwLock::new(ServerState::default())));
        let response = get_config(&app).await;
        assert_eq!(response["background_ai_enabled"], true);
        assert!(config::load_config().background_ai_enabled.is_none());
        let (status, response) =
            put_config(&app, serde_json::json!({"background_ai_enabled":false})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response["background_ai_enabled"], false);
        assert_eq!(response["everyday_source"], "on_device");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn external_key_lifecycle_and_hot_swap() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let state = std::sync::Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state.clone());

        // 1. Set endpoint + model + key: hot-swap ON, flag true, value never echoed.
        let (status, body) = put_config(
            &app,
            serde_json::json!({
                "external_llm_endpoint": "http://localhost:11434/v1",
                "external_llm_model": "llama3",
                "external_llm_api_key": "sk-secret-123"
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["external_llm_api_key_configured"], true);
        assert!(
            !body.to_string().contains("sk-secret-123"),
            "key value must never be serialized"
        );
        assert!(
            state.read().await.external_llm.is_some(),
            "hot-swap must load the slot"
        );

        // 2. Omitted field preserves the stored key.
        let (_, body) = put_config(&app, serde_json::json!({"clipboard_enabled": true})).await;
        assert_eq!(body["external_llm_api_key_configured"], true);
        assert_eq!(
            config::load_config().external_llm_api_key.as_deref(),
            Some("sk-secret-123")
        );

        // 3. Explicit null clears the key (endpoint+model remain -> slot stays loaded, keyless).
        let (_, body) = put_config(&app, serde_json::json!({"external_llm_api_key": null})).await;
        assert_eq!(body["external_llm_api_key_configured"], false);
        assert!(config::load_config().external_llm_api_key.is_none());
        assert!(state.read().await.external_llm.is_some());

        // 4. Empty string also clears.
        put_config(&app, serde_json::json!({"external_llm_api_key": "sk-2"})).await;
        let (_, body) = put_config(&app, serde_json::json!({"external_llm_api_key": ""})).await;
        assert_eq!(body["external_llm_api_key_configured"], false);

        // 4b. A pasted key with trailing whitespace/newline is stored trimmed.
        put_config(&app, serde_json::json!({"external_llm_api_key": "sk-x\n"})).await;
        assert_eq!(
            config::load_config().external_llm_api_key.as_deref(),
            Some("sk-x"),
            "stored key must be trimmed of pasted whitespace"
        );

        // 4c. The key stays with its address: sending the same one keeps it, a new
        // one drops it, and a key sent with the new address is kept.
        let same = serde_json::json!({"external_llm_endpoint": "http://localhost:11434/v1/"});
        let (_, body) = put_config(&app, same).await;
        assert_eq!(body["external_llm_api_key_configured"], true);
        let other = serde_json::json!({"external_llm_endpoint": "https://other.example/v1"});
        let (_, body) = put_config(&app, other).await;
        assert_eq!(body["external_llm_api_key_configured"], false);
        assert!(config::load_config().external_llm_api_key.is_none());
        let both = serde_json::json!({
            "external_llm_endpoint": "https://third.example/v1",
            "external_llm_api_key": "sk-third"
        });
        let (_, body) = put_config(&app, both).await;
        assert_eq!(body["external_llm_api_key_configured"], true);

        // 5. Clearing the endpoint clears the slot.
        let (_, body) = put_config(&app, serde_json::json!({"external_llm_endpoint": ""})).await;
        assert_eq!(body["external_llm_endpoint"], Value::Null);
        assert!(state.read().await.external_llm.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn patch_stores_valid_source_pins_and_rejects_unknown() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let state = std::sync::Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);

        // Valid pins persist. No vendor is privileged — on_device is a first-
        // class everyday pin.
        let (status, body) = put_config(
            &app,
            serde_json::json!({"everyday_source": "on_device", "synthesis_source": "external"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let cfg = config::load_config();
        assert_eq!(cfg.everyday_source.as_deref(), Some("on_device"));
        assert_eq!(cfg.synthesis_source.as_deref(), Some("external"));
        // The PUT response (ConfigResponse) echoes the stored pins.
        assert_eq!(body["everyday_source"], "on_device");
        assert_eq!(body["synthesis_source"], "external");

        // GET /api/config also echoes the pins (the app reads them here).
        let cfg_body = get_config(&app).await;
        assert_eq!(cfg_body["everyday_source"], "on_device");
        assert_eq!(cfg_body["synthesis_source"], "external");

        // Empty string clears a pin — the cleared pin reads null via GET.
        let (status, _) = put_config(&app, serde_json::json!({"everyday_source": ""})).await;
        assert_eq!(status, StatusCode::OK);
        assert!(config::load_config().everyday_source.is_none());
        let cfg_body = get_config(&app).await;
        assert_eq!(cfg_body["everyday_source"], Value::Null);
        assert_eq!(cfg_body["synthesis_source"], "external");

        // Unknown value is a 4xx and does not persist.
        let (status, _) = put_config(&app, serde_json::json!({"everyday_source": "gpt4"})).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(config::load_config().everyday_source.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn open_in_config_accepts_app_web_clears_and_rejects_unknown() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let state = std::sync::Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);

        let (status, body) = put_config(&app, serde_json::json!({"open_in": "app"})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(config::load_config().open_in(), Some(config::OpenIn::App));
        assert_eq!(body["open_in"], "app");
        assert_eq!(get_config(&app).await["open_in"], "app");

        let (status, body) = put_config(&app, serde_json::json!({"open_in": "web"})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(config::load_config().open_in(), Some(config::OpenIn::Web));
        assert_eq!(body["open_in"], "web");

        // Omission preserves the stored choice.
        let (status, _) = put_config(&app, serde_json::json!({"clipboard_enabled": true})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(config::load_config().open_in(), Some(config::OpenIn::Web));

        let (status, body) = put_config(&app, serde_json::json!({"open_in": ""})).await;
        assert_eq!(status, StatusCode::OK);
        assert!(config::load_config().open_in.is_none());
        assert!(body["open_in"].is_null());

        let (status, _) = put_config(&app, serde_json::json!({"open_in": "web"})).await;
        assert_eq!(status, StatusCode::OK);
        let (status, body) = put_config(&app, serde_json::json!({"open_in": "auto"})).await;
        assert_eq!(status, StatusCode::OK);
        assert!(config::load_config().open_in.is_none());
        assert!(body["open_in"].is_null());

        let (status, _) = put_config(&app, serde_json::json!({"open_in": "unsupported"})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(config::load_config().open_in.is_none());

        // Values written by an older or hand-edited config file fail closed to
        // "unset" for both GET and the UPDATE response.
        config::update_config(|cfg| {
            cfg.open_in = Some("unsupported".into());
            Ok(())
        })
        .unwrap();
        assert!(get_config(&app).await["open_in"].is_null());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn only_if_unset_fills_a_blank_pin_and_never_overwrites_one() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let state = std::sync::Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);

        // Pin autofill is meaningful only after explicit AI consent. A new
        // installation stays Off; the separate Off regression checks no fill.
        let (status, _) =
            put_config(&app, serde_json::json!({"background_ai_enabled": true})).await;
        assert_eq!(status, StatusCode::OK);

        // Blank pins: the flagged write fills both, like a plain write would.
        let (status, body) = put_config(
            &app,
            serde_json::json!({
                "everyday_source": "on_device",
                "synthesis_source": "on_device",
                "only_if_unset": true
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["everyday_source"], "on_device");
        assert_eq!(body["synthesis_source"], "on_device");

        // A second flagged write leaves both alone. This is the whole point:
        // the app reads routing, then writes what it saw unset, and a pin the
        // user chose in between must survive.
        let (status, body) = put_config(
            &app,
            serde_json::json!({
                "everyday_source": "anthropic",
                "synthesis_source": "external",
                "only_if_unset": true
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["everyday_source"], "on_device");
        assert_eq!(body["synthesis_source"], "on_device");
        let cfg = config::load_config();
        assert_eq!(cfg.everyday_source.as_deref(), Some("on_device"));
        assert_eq!(cfg.synthesis_source.as_deref(), Some("on_device"));

        // It scopes the two pins only. Another field in the same request is
        // written normally.
        let (status, body) = put_config(
            &app,
            serde_json::json!({
                "everyday_source": "anthropic",
                "clipboard_enabled": false,
                "only_if_unset": true
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["everyday_source"], "on_device");
        assert_eq!(body["clipboard_enabled"], false);

        // One job pinned, the other blank: only the blank one is filled.
        let (status, _) = put_config(&app, serde_json::json!({"synthesis_source": ""})).await;
        assert_eq!(status, StatusCode::OK);
        let (status, body) = put_config(
            &app,
            serde_json::json!({
                "everyday_source": "anthropic",
                "synthesis_source": "external",
                "only_if_unset": true
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["everyday_source"], "on_device");
        assert_eq!(body["synthesis_source"], "external");

        // An invalid value is still a 4xx, flag or not, and persists nothing.
        let (status, _) = put_config(
            &app,
            serde_json::json!({"everyday_source": "gpt4", "only_if_unset": true}),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            config::load_config().everyday_source.as_deref(),
            Some("on_device")
        );

        // Omitting the flag keeps the overwrite behavior every older client
        // relies on.
        let (status, body) =
            put_config(&app, serde_json::json!({"everyday_source": "anthropic"})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["everyday_source"], "anthropic");
    }

    /// `""` clears a pin. Under the flag it must not, or a fill racing the
    /// user's own clear could erase the pin they just set instead of leaving
    /// it. "Only if unset" has to mean every write to a pinned job is skipped,
    /// including the destructive one.
    #[tokio::test(flavor = "current_thread")]
    async fn only_if_unset_never_clears_a_pin() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let state = std::sync::Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);

        let (status, _) = put_config(
            &app,
            serde_json::json!({"everyday_source": "on_device", "synthesis_source": "anthropic"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        // The clear is skipped on both pinned jobs.
        let (status, body) = put_config(
            &app,
            serde_json::json!({
                "everyday_source": "",
                "synthesis_source": "",
                "only_if_unset": true
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["everyday_source"], "on_device");
        assert_eq!(body["synthesis_source"], "anthropic");
        let cfg = config::load_config();
        assert_eq!(cfg.everyday_source.as_deref(), Some("on_device"));
        assert_eq!(cfg.synthesis_source.as_deref(), Some("anthropic"));

        // Without the flag `""` still clears, which is what Settings relies on.
        let (status, body) = put_config(&app, serde_json::json!({"everyday_source": ""})).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["everyday_source"].is_null());

        // On a job that is already unpinned the flagged clear is a no-op, not
        // an error, and leaves it unpinned.
        let (status, body) = put_config(
            &app,
            serde_json::json!({"everyday_source": "", "only_if_unset": true}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["everyday_source"].is_null());
        assert!(config::load_config().everyday_source.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn patch_accepts_synthesis_on_device_pin() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        // On-device synthesis is a first-class pin — accepted and persisted even
        // with the legacy foreground fallback gate unset.
        std::env::remove_var("WENLAN_PREFER_ON_DEVICE_COMPILE");
        let state = std::sync::Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);

        let (status, body) =
            put_config(&app, serde_json::json!({"synthesis_source": "on_device"})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            config::load_config().synthesis_source.as_deref(),
            Some("on_device")
        );
        assert_eq!(body["synthesis_source"], "on_device");
    }
}
