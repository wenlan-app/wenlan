// SPDX-License-Identifier: Apache-2.0
//! Server state — shared application state for the standalone HTTP daemon.

use crate::ingest_batcher::IngestBatcher;
use crate::lifecycle::ShutdownHandle;
use crate::maintenance_coordinator::MaintenanceCoordinator;
use crate::scheduler::WriteSignal;
use crate::telemetry::Telemetry;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};
use wenlan_core::db::MemoryDB;
use wenlan_core::lint::observation::{LintRunObserver, NoopLintRunObserver};
use wenlan_core::llm_provider::LlmProvider;
use wenlan_core::prompts::PromptRegistry;
use wenlan_core::quality_gate::QualityGate;
use wenlan_core::reranker::Reranker;
use wenlan_core::tuning::TuningConfig;
use wenlan_types::responses::RerankerStatus;
use wenlan_types::sources::Source;

#[derive(Clone, Default)]
pub struct LintServerConfig {
    /// `None` reads the connected folders from the settings at each request:
    /// they change while the daemon runs.
    sources: Option<Vec<Source>>,
    page_root: Option<PathBuf>,
    page_root_is_default: bool,
    clock_epoch_seconds: Option<i64>,
}

impl LintServerConfig {
    pub(crate) const fn new(sources: Vec<Source>, page_root: Option<PathBuf>) -> Self {
        Self {
            sources: Some(sources),
            page_root,
            page_root_is_default: false,
            clock_epoch_seconds: None,
        }
    }

    fn capture() -> Self {
        let config = wenlan_core::config::load_config();
        let page_root_is_default = config.knowledge_path.is_none();
        let page_root = config.knowledge_path_or_default();
        Self {
            page_root: Some(page_root),
            ..Self::default()
        }
        .with_page_root_is_default(page_root_is_default)
        .with_clock_epoch_seconds(
            std::env::var("WENLAN_TEST_LINT_EPOCH")
                .ok()
                .and_then(|value| value.parse().ok()),
        )
    }

    pub(crate) const fn with_page_root_is_default(mut self, value: bool) -> Self {
        self.page_root_is_default = value;
        self
    }

    pub(crate) const fn with_clock_epoch_seconds(mut self, value: Option<i64>) -> Self {
        self.clock_epoch_seconds = value;
        self
    }

    pub(crate) fn clock(&self) -> wenlan_core::lint::context::LintClock {
        self.clock_epoch_seconds.map_or_else(
            wenlan_core::lint::context::LintClock::capture,
            wenlan_core::lint::context::LintClock::fixed_at,
        )
    }

    /// The folders connected now, held still for one request's reports.
    pub(crate) fn at_this_request(&self) -> Self {
        let mut config = self.clone();
        config
            .sources
            .get_or_insert_with(|| wenlan_core::config::load_config().sources);
        config
    }

    pub(crate) fn sources(&self) -> &[Source] {
        self.sources.as_deref().unwrap_or_default()
    }

    pub(crate) fn page_root(&self) -> Option<&std::path::Path> {
        self.page_root.as_deref()
    }

    pub(crate) const fn page_root_is_default(&self) -> bool {
        self.page_root_is_default
    }
}

/// Shared state for the HTTP daemon.
///
/// This mirrors the subset of `AppState` (from the Tauri app) that HTTP route
/// handlers actually need. It does NOT include Tauri-specific fields (app_handle,
/// sensors, triggers, ambient overlay, etc.).
pub struct ServerState {
    /// A new identity for every daemon incarnation, independent of PID reuse.
    pub runtime_instance_id: String,
    /// Sticky daemon-lifecycle signal shared by HTTP and background workers.
    pub shutdown: ShutdownHandle,
    /// Port of this daemon's bound listener for loopback durable workers.
    pub bound_port: u16,
    pub db: Option<Arc<MemoryDB>>,
    /// Internal only until an online service is ready to use the snapshot.
    pub online_snapshot_enabled: crate::online_snapshot::SnapshotSetting,
    pub topic_sorts: Arc<crate::memory_topics::TopicSorts>,
    /// Team questions live only for this daemon's lifetime.
    pub team_questions: Arc<crate::team_routes::TeamQuestions>,
    /// Fires when a tool is turned off, so its open WebSockets close.
    pub tool_switched_off: Arc<tokio::sync::watch::Sender<()>>,
    /// One-way, human-readable projection of the daemon-owned Space Brief.
    /// `None` disables projection without affecting the authoritative DB state.
    pub brief_status_root: Option<PathBuf>,
    // Serializes the read-and-replace receipt projection so a stale handler
    // cannot overwrite a newer committed Brief projection.
    pub brief_projection_lock: Arc<Mutex<()>>,
    /// Prevent concurrent manual and scheduled outbox drains.
    pub outbox_drain_lock: Arc<Mutex<()>>,
    /// On-device LLM provider (Qwen via llama-cpp).
    pub llm: Option<Arc<dyn LlmProvider>>,
    /// Registry id of the currently-loaded on-device model (e.g. "qwen3-4b").
    /// Set whenever `llm` is populated with an `OnDeviceProvider`. `None` when
    /// the daemon has no on-device model loaded.
    pub loaded_on_device_model: Option<String>,
    /// Sticky reservation spanning the two-sample admission window and the
    /// blocking startup model load. The scheduler observes it so no automatic
    /// heavy turn can race the load after both sampled the same quiet window.
    pub startup_model_load_reserved: Arc<std::sync::atomic::AtomicBool>,
    /// API-based LLM provider for routine tasks (Anthropic Haiku by default).
    pub api_llm: Option<Arc<dyn LlmProvider>>,
    /// API-based LLM provider for synthesis tasks (Anthropic Sonnet by default).
    /// Falls back to api_llm when not set.
    pub synthesis_llm: Option<Arc<dyn LlmProvider>>,
    /// External LLM provider (Ollama, LM Studio, etc.)
    pub external_llm: Option<Arc<dyn LlmProvider>>,
    /// Cross-encoder reranker for retrieval candidates. Wired by the daemon at
    /// startup via `wenlan_core::reranker::init_cross_encoder_reranker`. `None`
    /// means search falls back to embedding+FTS ordering with no rerank pass.
    pub reranker: Option<Arc<dyn Reranker>>,
    /// Observable reranker state for `/api/status`. Distinguishes "never
    /// enabled" (`Disabled`) from "requested but init failed" (`Failed`) —
    /// both leave `reranker == None`. This tracks the DEEP path
    /// (`/api/memory/search` rerank=true); for `full` mode it flips to `Active`
    /// once the background bge-base load completes.
    pub reranker_status: RerankerStatus,
    /// Cross-encoder for the LIGHT paths — quick (`/api/search`) + context
    /// (`/api/context`). Wired (turbo) when `WENLAN_RERANKER_MODE` is
    /// `lite`/`full`. `None` => those paths use plain hybrid ordering.
    pub reranker_light: Option<Arc<dyn Reranker>>,
    /// Observable light-path reranker state for `/api/status`.
    pub reranker_light_status: RerankerStatus,
    /// Resolved `WENLAN_RERANKER_MODE` string ("off"|"lite"|"full") for `/api/status`.
    pub reranker_mode: String,
    /// Intelligence prompt templates.
    pub prompts: PromptRegistry,
    /// Intelligence tuning parameters.
    pub tuning: TuningConfig,
    /// Pre-store quality gate.
    pub quality_gate: QualityGate,
    /// Write-event tracker for the event-driven steep scheduler.
    pub write_signal: WriteSignal,
    /// Excludes daemon-owned background writers from an approved apply-to-verify window.
    pub maintenance_coordinator: MaintenanceCoordinator,
    /// Coalescing batcher for concurrent `/api/memory/store` calls. Groups
    /// requests that arrive within a short window into a single batched
    /// upsert (one FastEmbed call, one libSQL transaction) instead of N
    /// independent ones. `None` when the DB is not initialized — handlers
    /// fall back to the direct per-request upsert path in that case.
    pub ingest_batcher: Option<IngestBatcher>,
    /// Durable, private artifacts for workflow-approved lint repairs.
    /// Core rejects repair operations on platforms without the required
    /// owner-only permissions and directory-sync durability.
    pub repair_root: Option<PathBuf>,
    /// Where the app's per-install presence secret lives — the same data
    /// directory the app passes this process as `WENLAN_DATA_DIR`. The daemon
    /// only ever reads it. `None`, or a directory with no secret in it, means
    /// presence cannot be checked, which refuses every presence-requiring
    /// mutation rather than waving it through (threat model §5).
    pub presence_root: Option<PathBuf>,
    /// Folder of the memory palace layout (`palace.json`). `None` means
    /// `<data root>/layout`; tests point it at a scratch folder.
    pub palace_root: Option<PathBuf>,
    /// The person's own GitHub sign-in (`wenlan_core::github_sign_in`). `None`
    /// until the daemon opens it, and in tests that do not need it.
    pub github_sign_in: Option<Arc<wenlan_core::github_sign_in::GithubSignIn>>,
    /// The person's Wenlan account (`wenlan_core::account`), `None` as above.
    pub account: Option<Arc<wenlan_core::account::Account>>,
    /// True only while startup recovery intentionally suppresses optional
    /// providers, rerankers, and background runtime workers.
    pub optional_runtime_workers_suspended: bool,
    pub lint_config: LintServerConfig,
    pub lint_observer: Arc<dyn LintRunObserver>,
    /// Latest resource/host-activity admission the background ambient
    /// scheduler tick observed, published each tick so `GET
    /// /api/ambient/status` can report the idle gate's current state without
    /// independently re-sampling CPU/host-activity (a fresh sampler would
    /// always disagree during its own warm-up window). `None` before the
    /// scheduler's first post-startup tick.
    pub ambient_gate: Arc<std::sync::Mutex<Option<crate::scheduler::AmbientGateSnapshot>>>,
    /// Mutual exclusion between `POST /api/ambient/sweep` and the
    /// scheduler's own passive ambient-lane execution. Both sides run the
    /// same nine ambient jobs against the same on-device LLM and DB rows;
    /// letting them run at once would double LLM contention and risks two
    /// callers claiming the same document/page. The force-sweep endpoint
    /// holds this for its entire lap; the scheduler tick only `try_lock`s it
    /// and skips its whole ambient section for that tick if held — it must
    /// never block its other duties waiting for a multi-minute sweep.
    pub ambient_run_lock: Arc<Mutex<()>>,
    /// Process-local, opt-in anonymous product telemetry. The default is inert
    /// so router/unit tests never persist consent or issue network requests.
    pub telemetry: Arc<Telemetry>,
    /// Daemon-owned remote-link supervisor. `None` when an explicit scratch
    /// data root disabled remote-link storage or its sidecar is unavailable.
    pub remote_link: Option<Arc<wenlan_remote_link::supervisor::RemoteLinkSupervisor>>,
    /// Fixed local startup condition shown when no supervisor could be
    /// constructed (scratch root or missing adjacent sidecar).
    pub remote_link_startup_status: Option<wenlan_types::remote_link::RemoteLinkStatus>,
    /// Serializes reload/stop, including the updater handoff inhibit.
    pub remote_link_control: Arc<Mutex<RemoteLinkControl>>,
    /// Once-per-window gate for the best-effort "agent seen" write the search
    /// routes make (`agent_presence`). In-memory only; a restart just allows
    /// one more write per agent.
    pub agent_presence: Arc<crate::agent_presence::AgentPresenceThrottle>,
    /// The thing each conversation was last told it is saved in (UX-CHAT-7),
    /// so the AI tool's "Saved in Wenlan" line shows once per thing. In-memory
    /// only; a restart just lets each conversation hear it once more.
    pub saved_in_reported: Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
    /// Page changes each conversation has already been told about
    /// (`session|page|change`), so an update or a suggestion is mentioned
    /// once (UX-CHAT-7).
    pub saved_in_pages: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    /// The bar a remembered fact must pass to come with a prompt, and how
    /// many may come (UX-MEM-8). Always the measured
    /// [`wenlan_core::chat_check::FACT_FLOOR`] and `FACTS_PER_PROMPT`; route
    /// tests loosen it for their library of a few memories.
    pub fact_floor: wenlan_core::chat_check::FactFloor,
    pub facts_per_prompt: usize,
}

#[derive(Default)]
pub struct RemoteLinkControl {
    /// Set by the updater stop request; only explicit recovery or daemon
    /// restart may release it.
    pub update_inhibited: bool,
    /// Loopback URL for this daemon's actual listener, retained for reloads.
    pub daemon_origin_url: String,
}

impl Default for ServerState {
    fn default() -> Self {
        Self {
            shutdown: ShutdownHandle::default(),
            runtime_instance_id: uuid::Uuid::new_v4().to_string(),
            bound_port: 0,
            db: None,
            online_snapshot_enabled: crate::online_snapshot::SnapshotSetting::default(),
            topic_sorts: Arc::default(),
            team_questions: Arc::default(),
            tool_switched_off: Arc::default(),
            brief_status_root: None,
            brief_projection_lock: Arc::new(Mutex::new(())),
            outbox_drain_lock: Arc::new(Mutex::new(())),
            llm: None,
            loaded_on_device_model: None,
            startup_model_load_reserved: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            api_llm: None,
            synthesis_llm: None,
            external_llm: None,
            reranker: None,
            reranker_status: RerankerStatus::Disabled,
            reranker_light: None,
            reranker_light_status: RerankerStatus::Disabled,
            reranker_mode: String::from("off"),
            prompts: PromptRegistry::default(),
            tuning: TuningConfig::default(),
            quality_gate: QualityGate::new(wenlan_core::tuning::GateConfig::default()),
            write_signal: WriteSignal::new(),
            maintenance_coordinator: MaintenanceCoordinator::default(),
            ingest_batcher: None,
            repair_root: None,
            presence_root: None,
            palace_root: None,
            github_sign_in: None,
            account: None,
            optional_runtime_workers_suspended: false,
            lint_config: LintServerConfig::new(Vec::new(), None),
            lint_observer: Arc::new(NoopLintRunObserver),
            ambient_gate: Arc::new(std::sync::Mutex::new(None)),
            ambient_run_lock: Arc::new(Mutex::new(())),
            telemetry: Arc::new(Telemetry::disabled()),
            remote_link: None,
            remote_link_startup_status: None,
            remote_link_control: Arc::new(Mutex::new(RemoteLinkControl::default())),
            agent_presence: Arc::default(),
            saved_in_reported: Arc::default(),
            saved_in_pages: Arc::default(),
            fact_floor: wenlan_core::chat_check::FACT_FLOOR,
            facts_per_prompt: wenlan_core::chat_check::FACTS_PER_PROMPT,
        }
    }
}

impl ServerState {
    #[cfg(test)]
    pub(crate) fn set_online_snapshot_for_test(&self, enabled: bool) {
        self.online_snapshot_enabled.set_for_test(enabled);
    }

    pub fn new() -> Self {
        Self {
            lint_config: LintServerConfig::capture(),
            ..Self::default()
        }
    }

    /// Override the Page projection root for an isolated server instance.
    pub fn with_page_root(mut self, page_root: PathBuf) -> Self {
        self.lint_config.page_root = Some(page_root);
        self.lint_config.page_root_is_default = false;
        self
    }

    /// Override the human-readable Brief receipt root for an isolated server.
    pub fn with_brief_status_root(mut self, root: PathBuf) -> Self {
        self.brief_status_root = Some(root);
        self
    }

    pub fn with_bound_port(mut self, port: u16) -> Self {
        self.bound_port = port;
        self
    }

    /// Install a telemetry owner for an isolated daemon/test instance.
    pub fn with_telemetry(mut self, telemetry: Arc<Telemetry>) -> Self {
        self.telemetry = telemetry;
        self
    }
}

/// The shared state type threaded through all Axum handlers.
pub type SharedState = Arc<RwLock<ServerState>>;

#[cfg(test)]
mod page_root_tests {
    use super::*;

    #[test]
    fn explicit_page_root_clears_default_flag() {
        let mut state = ServerState::default();
        state.lint_config = state.lint_config.with_page_root_is_default(true);
        let root = PathBuf::from("explicit-pages");
        let state = state.with_page_root(root.clone());
        assert_eq!(state.lint_config.page_root(), Some(root.as_path()));
        assert!(!state.lint_config.page_root_is_default());
    }
}
