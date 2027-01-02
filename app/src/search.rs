// SPDX-License-Identifier: AGPL-3.0-only
//! Tauri command surface — thin HTTP client that proxies data operations
//! to the selected daemon (`client.base_url()`; an isolated dev app selects a
//! different port than the installed production runtime).
//!
//! UI-only commands (window positioning, permissions, shortcuts) remain local.
//! Daemon-owned config commands proxy through `state.client`; app-only sensor
//! state mirrors successful daemon config writes where the running process
//! needs an immediate in-memory value.
//! All data/DB commands proxy through `state.client`.

use crate::activity;
use crate::api::percent_encode_path_segment;
use crate::config;
use crate::sources::SourceStatus;
use crate::state::{AppState, IndexStatus};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::RwLock;
use wenlan_types::requests;
use wenlan_types::responses;
use wenlan_types::rulesync::{
    AdoptPreviewRequest, AdoptRequest, AdoptedSkillUpdate, AdoptionPlan, PullbackDecision,
    PullbackPreview, RulesSetupStatus, RulesSyncReport, UseSharedAgainPreviewRequest,
    UseSharedAgainRequest,
};
use wenlan_types::*;

type State = Arc<RwLock<AppState>>;
type WatcherState = Arc<tokio::sync::Mutex<Option<crate::indexer::FileWatcher>>>;

/// Snapshot the daemon client and drop the `AppState` read guard before the
/// caller's HTTP round-trip.
///
/// Holding a `tokio::sync::RwLock` read guard across `.await` is forbidden by
/// AGENTS.md "Repository invariants", and here it can freeze the whole app:
/// tokio's RwLock is write-preferring, so one queued writer — a config write,
/// or `indexer::sync_source` fired by the file watcher — blocks every later
/// reader until the in-flight request finishes, which `api::REQUEST_TIMEOUT`
/// bounds at 600 s. Commands that also need other `AppState` fields use the
/// scoped-block form instead (see `suggest_tags`).
async fn daemon_client(state: &tauri::State<'_, State>) -> crate::api::WenlanClient {
    state.read().await.client.clone()
}

// ── Request types (kept for Tauri IPC deserialization) ─────────────────

#[derive(Debug, Deserialize)]
pub struct QuickCaptureRequest {
    pub title: Option<String>,
    pub content: String,
    pub tags: Option<Vec<String>>,
    pub memory_type: Option<String>,
    pub domain: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct StoreMemoryRequest {
    pub content: String,
    pub memory_type: Option<String>,
    pub domain: Option<String>,
    pub source_agent: Option<String>,
    pub title: Option<String>,
    pub tags: Option<Vec<String>>,
    pub confidence: Option<f32>,
    pub supersedes: Option<String>,
    pub structured_fields: Option<serde_json::Value>,
    pub retrieval_cue: Option<String>,
}

// ── Response types ────────────────────────────────────────────────────

#[derive(Debug, Serialize, Deserialize)]
pub struct StoreMemoryResponse {
    pub source_id: String,
    pub warnings: Vec<String>,
    /// Background-enrichment state from the daemon — `"pending"` when
    /// classify + extract will run asynchronously, `"not_needed"` when
    /// no LLM is available. The frontend uses this to drive live-update
    /// UI (invalidate the stored-memory query once background work lands).
    /// Defaulted so older daemon responses still deserialize cleanly.
    #[serde(default)]
    pub enrichment: String,
    /// Prose nudge for callers — safe to show to the user. Empty when no
    /// enrichment will run.
    #[serde(default)]
    pub hint: String,
}

// ── Window / UI commands (kept as-is) ─────────────────────────────────

#[tauri::command]
pub fn set_traffic_lights_visible(window: tauri::Window, visible: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    #[allow(deprecated)]
    {
        use cocoa::appkit::{NSWindow, NSWindowButton};
        use raw_window_handle::HasWindowHandle;

        let raw_handle = window.window_handle().map_err(|e| e.to_string())?;
        if let raw_window_handle::RawWindowHandle::AppKit(appkit) = raw_handle.as_raw() {
            let ns_view = appkit.ns_view.as_ptr() as cocoa::base::id;
            unsafe {
                let ns_win: cocoa::base::id = objc::msg_send![ns_view, window];
                for button in &[
                    NSWindowButton::NSWindowCloseButton,
                    NSWindowButton::NSWindowMiniaturizeButton,
                    NSWindowButton::NSWindowZoomButton,
                ] {
                    let btn: cocoa::base::id = ns_win.standardWindowButton_(*button);
                    if btn != cocoa::base::nil {
                        let _: () = objc::msg_send![btn, setHidden:!visible];
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (&window, visible);
    Ok(())
}

/// Hide quick-capture and prevent macOS from auto-activating the main window.
/// Called from the quick-capture webview on Esc / Enter save.
#[tauri::command]
pub async fn dismiss_quick_capture(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;

    if let Some(qc) = app.get_webview_window("quick-capture") {
        let _ = crate::quick_capture::hide_quietly(&qc);
    }
    crate::quick_capture::notify_closed(&app);

    Ok(())
}

#[tauri::command]
pub async fn position_quick_capture(app: tauri::AppHandle) -> Result<(), String> {
    crate::quick_capture::apply_placement(&app)
}

#[tauri::command]
pub async fn get_api_key() -> Result<Option<String>, String> {
    let config = config::load_config();
    Ok(config.anthropic_api_key.map(|key| {
        let chars: Vec<char> = key.chars().collect();
        if chars.len() > 12 {
            let prefix: String = chars[..8].iter().collect();
            let suffix: String = chars[chars.len() - 4..].iter().collect();
            format!("{}...{}", prefix, suffix)
        } else {
            "***".to_string()
        }
    }))
}

#[derive(Debug, Serialize)]
struct AnthropicKeyRequest {
    api_key: String,
}

async fn set_anthropic_key_response(
    client: &crate::api::WenlanClient,
    req: &AnthropicKeyRequest,
) -> Result<responses::SuccessResponse, String> {
    client.put_json("/api/setup/anthropic-key", req).await
}

async fn clear_anthropic_key_response(
    client: &crate::api::WenlanClient,
) -> Result<responses::SuccessResponse, String> {
    client.delete_path("/api/setup/anthropic-key").await
}

#[tauri::command]
pub async fn set_api_key(state: tauri::State<'_, State>, key: String) -> Result<(), String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    if key.trim().is_empty() {
        let _resp = clear_anthropic_key_response(&client).await?;
    } else {
        let body = AnthropicKeyRequest { api_key: key };
        let _resp = set_anthropic_key_response(&client, &body).await?;
    }
    log::info!("[settings] API key updated");
    Ok(())
}

#[cfg(test)]
mod setup_key_response_tests {
    use super::*;

    #[allow(dead_code)]
    async fn set_anthropic_key_uses_success_response(client: crate::api::WenlanClient) {
        let req = AnthropicKeyRequest {
            api_key: "sk-ant-test".to_string(),
        };
        let _: Result<responses::SuccessResponse, String> =
            set_anthropic_key_response(&client, &req).await;
    }

    #[allow(dead_code)]
    async fn clear_anthropic_key_uses_success_response(client: crate::api::WenlanClient) {
        let _: Result<responses::SuccessResponse, String> =
            clear_anthropic_key_response(&client).await;
    }

    #[allow(dead_code)]
    async fn public_command_keeps_void_surface(state: tauri::State<'_, State>) {
        let _: Result<(), String> = set_api_key(state, String::new()).await;
    }

    #[test]
    fn anthropic_key_request_serializes_daemon_payload() {
        let req = AnthropicKeyRequest {
            api_key: "sk-ant-test".to_string(),
        };
        let value = serde_json::to_value(req).unwrap();
        assert_eq!(value, serde_json::json!({ "api_key": "sk-ant-test" }));
    }
}

#[cfg(test)]
mod ingest_command_tests {
    use super::*;

    #[allow(dead_code)]
    async fn webpage_ingest_command_uses_shared_response(state: tauri::State<'_, State>) {
        let req = requests::IngestWebpageRequest {
            url: "https://example.com/post".to_string(),
            title: "Example Post".to_string(),
            content: "A durable article body.".to_string(),
            metadata: None,
            create_only: false,
            space: Default::default(),
        };
        let _: Result<responses::IngestResponse, String> = ingest_webpage(state, req).await;
    }

    #[test]
    fn webpage_ingest_command_response_type_is_checked() {}
}

#[tauri::command]
pub async fn get_setup_completed(state: tauri::State<'_, State>) -> Result<bool, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    Ok(client.get_setup_status().await?.setup_completed)
}

#[tauri::command]
pub async fn get_open_in(state: tauri::State<'_, State>) -> Result<Option<String>, String> {
    let client = { state.read().await.client.clone() };
    Ok(client.get_config().await?.open_in)
}

#[tauri::command]
pub async fn set_open_in(state: tauri::State<'_, State>, open_in: String) -> Result<(), String> {
    let client = { state.read().await.client.clone() };
    client.set_open_in(open_in).await
}

#[tauri::command]
pub async fn get_background_ai_enabled(state: tauri::State<'_, State>) -> Result<bool, String> {
    let client = { state.read().await.client.clone() };
    client.background_ai_enabled().await
}

#[tauri::command]
pub async fn set_skills_from_library(
    state: tauri::State<'_, State>,
    on: bool,
) -> Result<(), String> {
    let client = { state.read().await.client.clone() };
    client.set_skills_from_library(on).await
}

#[tauri::command]
pub async fn set_weekly_rules(state: tauri::State<'_, State>, on: bool) -> Result<(), String> {
    let client = { state.read().await.client.clone() };
    client.set_weekly_rules(on).await
}

#[tauri::command]
pub async fn set_background_ai_enabled(
    state: tauri::State<'_, State>,
    enabled: bool,
) -> Result<(), String> {
    let client = { state.read().await.client.clone() };
    client.set_background_ai_enabled(enabled).await
}

/// Conversations keep the pages up to date (UX-HAND-9): `None` = an older daemon.
#[tauri::command]
pub async fn get_pages_in_chat(state: tauri::State<'_, State>) -> Result<Option<bool>, String> {
    let client = { state.read().await.client.clone() };
    client.pages_in_chat().await
}

#[tauri::command]
pub async fn set_pages_in_chat(state: tauri::State<'_, State>, on: bool) -> Result<(), String> {
    let client = { state.read().await.client.clone() };
    client.set_pages_in_chat(on).await
}

/// The same beside a background model that may not correct sentences
/// (UX-HAND-10).
#[tauri::command]
pub async fn get_pages_in_chat_beside_model(
    state: tauri::State<'_, State>,
) -> Result<Option<bool>, String> {
    let client = { state.read().await.client.clone() };
    client.pages_in_chat_beside_model().await
}

#[tauri::command]
pub async fn set_pages_in_chat_beside_model(
    state: tauri::State<'_, State>,
    on: bool,
) -> Result<(), String> {
    let client = { state.read().await.client.clone() };
    client.set_pages_in_chat_beside_model(on).await
}

/// Each Space's pages in a folder of its own: `None` = not asked yet.
#[tauri::command]
pub async fn get_space_folders(state: tauri::State<'_, State>) -> Result<Option<bool>, String> {
    let client = { state.read().await.client.clone() };
    client.space_folders().await
}

#[tauri::command]
pub async fn set_space_folders(state: tauri::State<'_, State>, on: bool) -> Result<(), String> {
    let client = { state.read().await.client.clone() };
    client.set_space_folders(on).await
}

/// The app's language, so what Wenlan writes about conversations follows it.
#[tauri::command]
pub async fn set_ui_language(
    state: tauri::State<'_, State>,
    language: String,
) -> Result<(), String> {
    let client = { state.read().await.client.clone() };
    client.set_ui_language(&language).await
}

#[tauri::command]
pub async fn set_setup_completed(
    state: tauri::State<'_, State>,
    completed: bool,
) -> Result<(), String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.set_setup_completed(completed).await
}

/// Whether this machine's config file already records a finished setup.
///
/// Read straight from disk, so it answers before the daemon does. The launch
/// screen uses it to open a configured user's workspace at once and let the
/// daemon finish starting behind it; `should_show_wizard` still runs and has
/// the final say. A missing or unreadable file reads as not completed, which
/// opens the first-run choices while the daemon starts in the background.
#[tauri::command]
pub fn local_setup_completed() -> bool {
    crate::config::load_config().setup_completed
}

#[tauri::command]
pub async fn should_show_wizard(state: tauri::State<'_, State>) -> Result<bool, String> {
    tokio::time::timeout(std::time::Duration::from_secs(6), async {
        let client = daemon_client(&state).await;
        Ok(!client.get_setup_status().await?.setup_completed)
    })
    .await
    .map_err(|_| "Timed out waiting for the app runtime to answer".to_string())?
}

#[tauri::command]
pub async fn detect_mcp_clients_cmd() -> Result<Vec<crate::mcp_config::McpClient>, String> {
    Ok(crate::mcp_config::detect_mcp_clients())
}

/// The client's config path, or a message naming why it could not be given.
///
/// An `Option` here would collapse two different failures — a client type this
/// app does not know, and a home directory the platform would not report — and
/// report the second as the first ("Unknown client type: claude_code", about a
/// client that plainly exists).
fn client_config_path_or_message(client_type: &str) -> Result<std::path::PathBuf, String> {
    match crate::mcp_config::client_config_path(client_type) {
        crate::mcp_config::ClientConfigPath::Known(path) => Ok(path),
        crate::mcp_config::ClientConfigPath::UnknownClient => {
            Err(format!("Unknown client type: {client_type}"))
        }
        crate::mcp_config::ClientConfigPath::Undetermined(why) => Err(format!(
            "Could not work out where {client_type}'s config file is: {why}. Nothing was changed."
        )),
    }
}

/// Writes the raw `wenlan` MCP entry into `client_type`'s config file.
///
/// `Ok` carries the resolver inputs that could NOT be determined while the
/// command being written was chosen (round 6, D3's boundary defect). An empty
/// vector means every input was read; a non-empty one means the write
/// succeeded off a search that skipped candidates it never built. The two used
/// to be the same `()`, so the UI could only report the first.
///
/// Once the entry is on disk the daemon is told the user connected this tool
/// (`register_connected_agent_best_effort`), so its first search already sees what a
/// trusted tool sees. That call is best-effort: the config file is the
/// deliverable, and a daemon that is down or slow never fails the write. A
/// write that is refused (`PreserveExisting`, unreadable file) returns before
/// it, so nothing is registered for a tool that was not connected.
#[tauri::command]
pub async fn write_mcp_config(
    state: tauri::State<'_, State>,
    client_type: String,
) -> Result<Vec<crate::mcp_config::UndeterminedInput>, String> {
    let config_path = client_config_path_or_message(&client_type)?;
    let undetermined = if client_type == "codex_cli" {
        crate::mcp_config::write_wenlan_entry_toml(&config_path).map_err(|e| e.to_string())?
    } else {
        crate::mcp_config::write_wenlan_entry(&config_path, &client_type)
            .map_err(|e| e.to_string())?
    };
    let client = daemon_client(&state).await;
    register_connected_agent_best_effort(&client, &client_type).await;
    Ok(undetermined)
}

/// How long the connect path waits for the daemon to register a tool. The
/// shared client's request timeout is minutes long; the config write is
/// already done, so the user must not wait on a hung daemon for a courtesy.
const REGISTER_CONNECTED_AGENT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Registers the agent a freshly written `client_type` entry reports as
/// (`--agent-name`) with the daemon, which trusts it from then on: connecting
/// a tool from the app is the user's authorisation. Returns whether the daemon
/// accepted it. Never an error: a client with no agent name, or a daemon that
/// is down, slow or refusing, is logged and the caller carries on.
async fn register_connected_agent_best_effort(
    client: &crate::api::WenlanClient,
    client_type: &str,
) -> bool {
    register_connected_agent_within(client, client_type, REGISTER_CONNECTED_AGENT_TIMEOUT).await
}

/// [`register_connected_agent_best_effort`] with the wait handed in, so a test can pin the
/// timeout branch without waiting out the real bound.
async fn register_connected_agent_within(
    client: &crate::api::WenlanClient,
    client_type: &str,
    timeout: std::time::Duration,
) -> bool {
    let Some(agent_name) = crate::mcp_config::agent_name_for_client(client_type) else {
        return false;
    };
    match tokio::time::timeout(timeout, client.register_agent(agent_name)).await {
        Ok(Ok(_)) => {
            log::info!("[mcp-config] registered connected tool {agent_name}");
            true
        }
        Ok(Err(error)) => {
            log::warn!("[mcp-config] could not register connected tool {agent_name}: {error}");
            false
        }
        Err(_) => {
            log::warn!("[mcp-config] registering connected tool {agent_name} timed out");
            false
        }
    }
}

/// Removes the raw `wenlan`/legacy `origin` MCP entry from `client_type`'s
/// config file — the fix Diagnostics offers for a double registration (a
/// plugin *and* a raw entry for one client). Symmetric with detection: it
/// clears exactly what `has_configured_entry` recognizes, leaving every
/// sibling server and unrelated key intact. A missing file or absent entry
/// is an `Err` the UI surfaces verbatim.
#[tauri::command]
pub async fn remove_raw_mcp_entry(client_type: String) -> Result<(), String> {
    let config_path = client_config_path_or_message(&client_type)?;
    if client_type == "codex_cli" {
        return crate::mcp_config::remove_wenlan_entry_toml(&config_path)
            .map_err(|e| e.to_string());
    }
    crate::mcp_config::remove_wenlan_entry_for(&config_path, &client_type)
        .map_err(|e| e.to_string())
}

/// Turns Wenlan off for one AI tool from its row in Settings. A plugin tool
/// (Claude Code, Codex and the ChatGPT app's Codex) loses the plugin; every
/// tool loses a raw `wenlan` entry if it has one. Something already off is
/// not an error: before, turning off Codex/ChatGPT failed with "No Wenlan MCP
/// entry found to remove" because the plugin, not a raw entry, connected it.
#[tauri::command]
pub async fn disconnect_client(client_type: String) -> Result<(), String> {
    let plugin_client = matches!(client_type.as_str(), "claude_code" | "codex_cli");
    if plugin_client {
        let ct = client_type.clone();
        tokio::task::spawn_blocking(move || crate::plugin_install::uninstall_client_plugin(&ct))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
    }
    match remove_raw_mcp_entry(client_type).await {
        Ok(()) => Ok(()),
        Err(message) if message.contains("No Wenlan MCP entry found") => Ok(()),
        // A plugin tool with no config file at all has no raw entry either.
        Err(_) if plugin_client => Ok(()),
        Err(message) => Err(message),
    }
}

/// Removes ONLY the legacy `origin` MCP entry from `client_type`'s config,
/// keeping the live `wenlan` entry — the fix Diagnostics offers for a raw+raw
/// duplicate (both `wenlan` and `origin` in one config, on a no-plugin client
/// like Cursor). Unlike `remove_raw_mcp_entry`, which drops both keys, this
/// leaves the working connection in place. A missing file or absent `origin`
/// entry is an `Err` the UI surfaces verbatim.
#[tauri::command]
pub async fn remove_legacy_mcp_entry(client_type: String) -> Result<(), String> {
    let config_path = client_config_path_or_message(&client_type)?;
    if client_type == "codex_cli" {
        return crate::mcp_config::remove_legacy_origin_entry_toml(&config_path)
            .map_err(|e| e.to_string());
    }
    crate::mcp_config::remove_legacy_origin_entry_for(&config_path, &client_type)
        .map_err(|e| e.to_string())
}

/// Returns the current `wenlan` MCP server entry (command + args) that Wenlan
/// uses when writing client configs. Prefers a local binary, falls back to
/// `npx -y wenlan-mcp` when none is *measured* to be installed. The frontend
/// uses this to build a copy-pasteable manual-setup JSON snippet with real
/// values instead of `/path/to/wenlan-mcp` placeholder text.
///
/// An `Err` here means the search could not be completed — some candidate
/// could not be looked at — and the string names the path. It is deliberately
/// not an `npx` entry: handing the user a copy-pasteable command that was
/// guessed rather than measured is how defect D reached a shipped config.
#[tauri::command]
/// Round 6, D3's boundary defect: the report carries `undetermined` alongside
/// the entry. A copy-pasteable command chosen by a search that could not
/// determine one of its inputs must not look identical to one chosen by a
/// search that read them all.
pub async fn get_wenlan_mcp_entry() -> Result<crate::mcp_config::WenlanMcpEntryReport, String> {
    crate::mcp_config::wenlan_mcp_entry().map_err(|e| e.to_string())
}

/// Installs the Wenlan plugin for `client_type` (`"claude_code"` /
/// `"codex_cli"`) by shelling out to that client's CLI (marketplace add,
/// then plugin install/add) — see `plugin_install::install_client_plugin`.
/// Idempotent: succeeds if the marketplace or plugin is already present.
/// Runs on a blocking thread since the marketplace step can clone over the
/// network.
///
/// Once the plugin is installed (or found already installed) the daemon is
/// told the user connected this tool (`register_connected_agent_best_effort`), exactly as
/// `write_mcp_config` does for a raw entry: the plugin path never writes an
/// entry, so without this the daemon would never learn the tool was connected.
/// The call is best-effort — the install is the deliverable, and a daemon that
/// is down or slow never fails it. A failed install returns before it, so
/// nothing is registered for a tool that was not connected.
#[tauri::command]
pub async fn install_client_plugin(
    state: tauri::State<'_, State>,
    client_type: String,
) -> Result<(), String> {
    let install_client_type = client_type.clone();
    tokio::task::spawn_blocking(move || {
        crate::plugin_install::install_client_plugin(&install_client_type)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let client = daemon_client(&state).await;
    register_connected_agent_best_effort(&client, &client_type).await;
    Ok(())
}

/// Installs Wenlan's skills into `client_type`'s own skills folder (Cursor,
/// Gemini CLI, Antigravity, GitHub Copilot CLI, VS Code, Windsurf, Kiro, OpenCode,
/// Kimi Code, Kimi)
/// — see `skills_install::install_skills`. Returns the skills folder. Refuses,
/// writing nothing, when a same-named skill folder there was not written by
/// Wenlan. Runs on a blocking thread (it writes a folder tree).
///
/// The "Set up" flow calls this after `write_mcp_config`; "Add skills" calls
/// it alone for a tool that already has its MCP entry. Either way, once the
/// skills are on disk the daemon is told the user connected this tool, with
/// the same best-effort contract as `write_mcp_config` and
/// `install_client_plugin`: a failed install returns before it.
#[tauri::command]
pub async fn install_client_skills(
    state: tauri::State<'_, State>,
    client_type: String,
) -> Result<String, String> {
    let install_client_type = client_type.clone();
    let dir = tokio::task::spawn_blocking(move || {
        crate::skills_install::install_skills(&install_client_type)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let client = daemon_client(&state).await;
    register_connected_agent_best_effort(&client, &client_type).await;
    Ok(dir.to_string_lossy().to_string())
}

/// Tells the daemon the user connected `client_type` when the wizard FOUND it
/// already configured (a raw entry or plugin present), so no write or install
/// ran and nothing else would register it. Same best-effort contract as the
/// write/install commands: returns whether the daemon accepted the row, and
/// `Ok(false)` for a client with no agent name or a daemon that is down, slow
/// or refusing. Never an error.
#[tauri::command]
pub async fn register_connected_agent(
    state: tauri::State<'_, State>,
    client_type: String,
) -> Result<bool, String> {
    let client = daemon_client(&state).await;
    Ok(register_connected_agent_best_effort(&client, &client_type).await)
}

/// The real, resolved wiring of Wenlan on this machine — daemon
/// reachability, the `wenlan-mcp` binary that would actually be written into
/// a client config (with the full candidate trail, missing paths included),
/// and per-client MCP routing. Backs the wizard's "Setting up" step and
/// Settings → Diagnostics. Never rejects on a down daemon — see
/// `wire_state::compute`.
#[tauri::command]
pub async fn wire_state(
    state: tauri::State<'_, State>,
) -> Result<crate::wire_state::WireState, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    Ok(crate::wire_state::compute(&client).await)
}

// ── Activity commands (file-based, local) ─────────────────────────────

#[tauri::command]
pub async fn list_activities(
    state: tauri::State<'_, State>,
) -> Result<Vec<activity::ActivitySummary>, String> {
    let s = state.read().await;
    Ok(s.list_activity_summaries())
}

#[tauri::command]
pub async fn rebuild_activities(state: tauri::State<'_, State>) -> Result<usize, String> {
    // In thin-client mode, we cannot scan the DB for timestamps.
    // Keep the file-based activity rebuild from completed_activities.
    let s = state.read().await;
    Ok(s.completed_activities.len())
}

#[tauri::command]
pub async fn get_capture_stats(
    state: tauri::State<'_, State>,
) -> Result<HashMap<String, u64>, String> {
    let client = daemon_client(&state).await;
    client.get_capture_stats().await
}

#[tauri::command]
pub async fn get_activity(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::activity::ActivityResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.activity().await
}

// ── Remote access commands ────────────────────────────────────────────

#[tauri::command]
pub async fn toggle_remote_access(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, State>,
    enabled: bool,
    expected_revision: Option<String>,
) -> Result<crate::remote_access::RemoteAccessStatus, String> {
    let _transition = crate::remote_access::lock_transition(&state).await;
    crate::daemon_start::ensure_update_spawn_allowed()?;
    let client = daemon_client(&state).await;
    if enabled {
        crate::remote_access::ensure_remote_restart_allowed(state.inner()).await?;
        let revision = expected_revision.ok_or_else(|| {
            "Choose and confirm the remote data scope before enabling access".to_string()
        })?;
        crate::remote_relay::runtime::storage(move |store| store.enable(&revision)).await?;
        Ok(crate::remote_access::reload_after_profile_change(
            &app_handle,
            &client,
            "Access was saved, but the daemon did not reload. Retry reconnect.",
        )
        .await)
    } else {
        crate::remote_access::disable_remote_access(&app_handle, &client).await
    }
}

#[tauri::command]
pub async fn reconnect_remote_access(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, State>,
    expected_revision: String,
) -> Result<crate::remote_access::RemoteAccessStatus, String> {
    let _transition = crate::remote_access::lock_transition(&state).await;
    crate::daemon_start::ensure_update_spawn_allowed()?;
    crate::remote_access::ensure_remote_restart_allowed(state.inner()).await?;
    let client = daemon_client(&state).await;
    crate::remote_access::reconnect_remote_link(&app_handle, &client, expected_revision).await
}

/// Give this computer a fresh 90-day key and reconnect. Apps connected before
/// need to connect again.
#[tauri::command]
pub async fn renew_remote_access(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, State>,
    expected_revision: String,
) -> Result<crate::remote_access::RemoteAccessStatus, String> {
    let _transition = crate::remote_access::lock_transition(&state).await;
    crate::daemon_start::ensure_update_spawn_allowed()?;
    crate::remote_access::ensure_remote_restart_allowed(state.inner()).await?;
    let client = daemon_client(&state).await;
    crate::remote_access::renew_remote_link(&app_handle, &client, expected_revision).await
}

/// The reason Web access stopped on its own, once. The window shows it as a
/// system notification in the person's language.
#[tauri::command]
pub async fn take_remote_access_notice(
    state: tauri::State<'_, State>,
) -> Result<Option<crate::remote_access::RemoteAccessNotice>, String> {
    let slot = { state.read().await.remote_access_notice.clone() };
    let notice = slot.lock().await.take();
    Ok(notice)
}

#[tauri::command]
pub async fn get_remote_access_profile(
) -> Result<Option<crate::remote_relay::store::ProfileView>, String> {
    crate::remote_relay::runtime::storage(|store| Ok(store.load()?.map(|profile| profile.view())))
        .await
}

#[tauri::command]
pub async fn configure_remote_access(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, State>,
    expected_revision: Option<String>,
    scope: crate::remote_relay::ScopeChoice,
) -> Result<crate::remote_relay::store::ProfileView, String> {
    let _transition = crate::remote_access::lock_transition(&state).await;
    crate::daemon_start::ensure_update_spawn_allowed()?;
    let space = scope.saved_space()?.to_string();
    crate::remote_access::ensure_remote_restart_allowed(state.inner()).await?;
    let client = daemon_client(&state).await;
    crate::remote_access::confirm_saved_scope(&client, &space).await?;
    let profile = crate::remote_relay::runtime::storage(move |store| {
        store
            .configure(expected_revision.as_deref(), &space)
            .map(|profile| profile.view())
    })
    .await?;
    crate::remote_access::reload_after_profile_change(
        &app_handle,
        &client,
        "Sharing settings were saved, but the daemon did not reload. Check the connection status.",
    )
    .await;
    Ok(profile)
}

#[tauri::command]
pub async fn get_remote_access_status(
    state: tauri::State<'_, State>,
) -> Result<crate::remote_access::RemoteAccessStatus, String> {
    let client = daemon_client(&state).await;
    crate::remote_access::status_with_pending_stop_warning(&client, state.inner()).await
}

#[tauri::command]
pub async fn inspect_remote_pairing(
    expected_revision: String,
    pairing_id: String,
) -> Result<crate::remote_relay::PairingView, String> {
    let profile = crate::remote_relay::runtime::consent_profile(expected_revision).await?;
    let device = profile
        .device()
        .ok_or_else(|| "Remote device not registered".to_string())?;
    crate::remote_relay::RelayClient::new()
        .map_err(|e| e.to_string())?
        .inspect_pairing(device, &pairing_id)
        .await
        .map_err(|e| e.to_string())
}

/// Find a pending request from the short code the browser page shows.
#[tauri::command]
pub async fn lookup_remote_pairing(
    expected_revision: String,
    code: String,
) -> Result<crate::remote_relay::PairingView, String> {
    let profile = crate::remote_relay::runtime::consent_profile(expected_revision).await?;
    let device = profile
        .device()
        .ok_or_else(|| "Remote device not registered".to_string())?;
    crate::remote_relay::RelayClient::new()
        .map_err(|e| e.to_string())?
        .lookup_pairing(device, &code)
        .await
        .map_err(|e| e.to_string())
}

/// Tell the browser the person declined, so it stops waiting.
#[tauri::command]
pub async fn deny_remote_pairing(
    expected_revision: String,
    pairing_id: String,
) -> Result<(), String> {
    let profile = crate::remote_relay::runtime::consent_profile(expected_revision).await?;
    let device = profile
        .device()
        .ok_or_else(|| "Remote device not registered".to_string())?;
    crate::remote_relay::RelayClient::new()
        .map_err(|e| e.to_string())?
        .deny_pairing(device, &pairing_id)
        .await
        .map_err(|e| e.to_string())
}

/// Allow the inspected app. `access` is the person's choice in the dialog; a
/// frontend that sends none gets search only, the narrower one.
#[tauri::command]
pub async fn approve_remote_pairing(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, State>,
    expected_revision: String,
    inspected: crate::remote_relay::PairingView,
    access: Option<crate::remote_relay::GrantAccess>,
) -> Result<(), String> {
    let _transition = crate::remote_access::lock_transition(&state).await;
    crate::daemon_start::ensure_update_spawn_allowed()?;
    let access = access.unwrap_or_default();
    crate::remote_access::ensure_remote_restart_allowed(state.inner()).await?;
    crate::remote_relay::runtime::approve_inspected(expected_revision, inspected, access).await?;
    if crate::remote_access::approval_changes_saved_profile(access) {
        let client = daemon_client(&state).await;
        crate::remote_access::reload_after_profile_change(
            &app_handle,
            &client,
            "Write access was approved, but the daemon did not reload. Check the connection status.",
        )
        .await;
    }
    Ok(())
}

#[tauri::command]
pub async fn list_remote_grants(
    expected_revision: String,
    cursor: Option<String>,
) -> Result<crate::remote_relay::GrantPage, String> {
    let profile = crate::remote_relay::runtime::consent_profile(expected_revision).await?;
    let device = profile
        .device()
        .ok_or_else(|| "Remote device not registered".to_string())?;
    crate::remote_relay::RelayClient::new()
        .map_err(|e| e.to_string())?
        .grants(device, cursor.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn revoke_remote_grant(
    expected_revision: String,
    grant_id: String,
) -> Result<crate::remote_relay::GrantRevocation, String> {
    let profile = crate::remote_relay::runtime::consent_profile(expected_revision).await?;
    let device = profile
        .device()
        .ok_or_else(|| "Remote device not registered".to_string())?;
    let result = crate::remote_relay::RelayClient::new()
        .map_err(|e| e.to_string())?
        .revoke_grant(device, &grant_id)
        .await
        .map_err(|e| e.to_string())?;
    Ok(result)
}

#[derive(serde::Serialize)]
pub struct RemoteConnectionTest {
    pub ok: bool,
    pub latency_ms: Option<u64>,
    pub error: Option<String>,
}

#[tauri::command]
pub async fn test_remote_mcp_connection(
    state: tauri::State<'_, State>,
) -> Result<RemoteConnectionTest, String> {
    let client = daemon_client(&state).await;
    let start = std::time::Instant::now();
    let result = client.test_remote_link().await;
    let (ok, error) = match result {
        Ok(result) if result.connected => (true, None),
        Ok(result) => (
            false,
            result
                .error
                .map(|error| crate::remote_access::fixed_link_error(error).to_string())
                .or_else(|| Some("Remote Access not connected".to_string())),
        ),
        Err(error) => (false, Some(error)),
    };
    Ok(RemoteConnectionTest {
        ok,
        latency_ms: Some(start.elapsed().as_millis() as u64),
        error,
    })
}

// ── File / open commands ──────────────────────────────────────────────

/// What `open_file` and `open_search_result` will hand to the OS: a web page,
/// a local file, or a bare filesystem path. Everything else is refused.
///
/// `open_file` serves the Sources view, where the value is a path the user is
/// browsing in their own configured folder, or the configured folder itself
/// — not attacker-influenced. Search results are the attacker-influenced
/// value: `POST /api/ingest/webpage` and `/api/ingest/memory` store the
/// caller's `url` verbatim (`crates/wenlan-server/src/ingest_routes.rs`), it
/// rides out on every search result, so any agent or page that can put a
/// memory in the store chooses a string the desktop's scheme handlers will
/// act on. That is why clicking a search result calls `open_search_result`,
/// not `open_file` — see its allowlist-based check.
/// `javascript:`, `data:`, `vbscript:` and the long tail of registered
/// application schemes are all reachable via that route. The other opener in
/// the app, the Tauri shell plugin behind citation links, has been
/// scheme-restricted all along by its default scope; these two were not.
/// `file:` is deliberately absent from both. Whoever sees a `file://` URL
/// strips the prefix before this scheme check runs (`openFile`'s wrapper in
/// `app/ui/lib/tauri.ts` for `open_file`; `refuse_unopenable_search_result`
/// itself for `open_search_result`, since `local_files.rs` stores every
/// local-file source's `url` in that form), so a local file arrives here as a
/// bare path and goes through the filesystem checks below. Accepting the URL
/// form as a scheme in its own right would be a way around them.
const OPENABLE_SCHEMES: [&str; 2] = ["http", "https"];

/// Filename endings this platform treats as something to run rather than
/// something to read. The lists are per-platform on purpose: a `.py` file on
/// macOS opens in an editor and should stay openable, while on Windows the
/// script hosts turn several of these into execution.
#[cfg(target_os = "macos")]
const LAUNCHER_SUFFIXES: [&str; 8] = [
    "app",
    "command",
    "pkg",
    "mpkg",
    "scpt",
    "applescript",
    "workflow",
    "webloc",
];
#[cfg(target_os = "windows")]
const LAUNCHER_SUFFIXES: [&str; 25] = [
    "exe",
    "com",
    "bat",
    "cmd",
    "scr",
    "msi",
    "msp",
    "cpl",
    "hta",
    "pif",
    "ps1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "reg",
    "lnk",
    "msc",
    "jar",
    "url",
    "scf",
    "appref-ms",
    "application",
];
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const LAUNCHER_SUFFIXES: [&str; 1] = ["desktop"];

/// The URL scheme of `target`, lowercased, or `None` when it is a filesystem
/// path.
///
/// A one-character scheme is read as a Windows drive letter (`C:\Users\...`),
/// never as a scheme: RFC 3986 allows a single letter, but nothing registers
/// one, and treating `C:` as a scheme would refuse every Windows path.
fn target_scheme(target: &str) -> Option<String> {
    let (head, _) = target.split_once(':')?;
    if head.len() < 2 || head.contains('/') || head.contains('\\') {
        return None;
    }
    let mut chars = head.chars();
    if !chars.next()?.is_ascii_alphabetic() {
        return None;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.') {
        return None;
    }
    Some(head.to_ascii_lowercase())
}

/// Whether the last extension of `path` is one this platform launches.
///
/// Read off the string rather than the disk, so it holds for a path that does
/// not exist yet and for a macOS `.app`, which is a directory. Trailing `.`
/// and trailing space are trimmed off the extension before comparing, because
/// Win32 strips both before resolving a filename — `evil.exe   ` opens
/// `evil.exe`.
fn has_launcher_suffix(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.trim_end_matches(['.', ' ']).to_ascii_lowercase())
        .is_some_and(|ext| LAUNCHER_SUFFIXES.contains(&ext.as_str()))
}

/// Whether `path` is a regular file carrying an executable bit. Follows
/// symlinks, so the question is asked of what would actually run. Always
/// `false` off Unix, where the extension carries this instead.
#[cfg(unix)]
fn is_executable_file(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}
#[cfg(not(unix))]
fn is_executable_file(_path: &std::path::Path) -> bool {
    false
}

/// `Ok(())` when `open_file` may hand `target` to the OS. This is the whole of
/// the decision, kept out of `open_file` so the tests below exercise the same
/// code the command runs rather than a copy of its reasoning.
///
/// Two gates, because the finding has two shapes. A URL must carry a scheme
/// this app opens. A filesystem path must not be a thing the OS would run:
/// the audit's own example was a memory whose `url` was
/// `/Applications/Utilities/Terminal.app`, which carries no scheme at all and
/// would sail past a scheme check.
///
/// The path is canonicalized before either filesystem check runs, so a
/// symlink whose own name carries no launcher suffix but which resolves to a
/// `.app` bundle (or any other launcher) is judged on what it actually points
/// at, not on its name. Canonicalizing also has the OS resolve a Windows
/// trailing dot or space the way `ShellExecuteExW` would. Canonicalization
/// failing (a path that does not exist, or has just moved) falls back to the
/// raw path rather than refusing outright — this command also serves the
/// Sources view, which can legitimately be handed a path like that.
fn refuse_unopenable_target(target: &str) -> Result<(), String> {
    if target.contains('\0') {
        return Err("Refusing to open a path containing a NUL byte.".to_string());
    }

    if let Some(scheme) = target_scheme(target) {
        if OPENABLE_SCHEMES.contains(&scheme.as_str()) {
            return Ok(());
        }
        return Err(format!(
            "Refusing to open a \"{scheme}:\" link. Wenlan opens web pages and files on this computer."
        ));
    }

    let path = std::path::Path::new(target);
    let canonical = std::fs::canonicalize(path).ok();
    let checked = canonical.as_deref().unwrap_or(path);
    if has_launcher_suffix(checked) || is_executable_file(checked) {
        return Err(format!(
            "Refusing to run \"{target}\". Wenlan opens documents and folders, not programs."
        ));
    }
    Ok(())
}

/// Hand `path` — a filesystem path or a URL, both of which callers pass — to
/// the desktop's default handler via the `open` crate rather than a hand-built
/// per-OS argv: its Windows launcher never routes the path through `cmd.exe`
/// (so a filename containing shell metacharacters cannot inject a second
/// command), and it covers macOS/Linux/BSD the same way. Anything
/// `refuse_unopenable_target` turns down never reaches it.
#[tauri::command]
pub async fn open_file(path: String) -> Result<(), String> {
    refuse_unopenable_target(&path)?;
    open::that_detached(&path).map_err(|e| format!("Failed to open file: {}", e))
}

/// What the daemon's directory ingest actually indexes
/// (`crates/wenlan-core/src/sources/directory.rs`). A search result that
/// points at a local file points at one of these, because that is all that
/// gets indexed — so this can be an allowlist rather than a denylist of
/// everything the OS might run.
const INDEXED_DOCUMENT_SUFFIXES: [&str; 4] = ["md", "txt", "pdf", "docx"];

/// `Ok(())` when `open_search_result` may hand `target` to the OS.
///
/// `target` is a search result's `url`, stored verbatim from whatever an
/// ingest call sent (`POST /api/ingest/webpage`, `/api/ingest/memory`) — any
/// agent or page that can write a memory chooses this string. That rules out
/// the denylist `refuse_unopenable_target` uses for the Sources view: a
/// denylist only refuses what it happens to enumerate, and this input is
/// adversarial. So a filesystem path here is judged by an allowlist instead —
/// it must canonicalize to a regular file whose extension is one of the
/// document types Wenlan actually indexes.
///
/// Canonicalizing resolves symlinks and `..` before either filesystem check
/// runs, so a symlink named to look like a document but pointing at an `.app`
/// bundle is judged on what it resolves to. It also fails outright for a
/// trailing Windows dot/space or an embedded NUL, since none of those name a
/// file that exists — a search result points at something Wenlan indexed, so
/// a path that is not there is not openable anyway. The NUL is also checked
/// explicitly first: canonicalize's behaviour on an interior NUL is not
/// something to depend on.
/// Returns the canonical path the decision was made about, so the caller can
/// hand the OS exactly what was judged rather than the string it started
/// from. A `None` means the target is a URL and goes through unchanged.
///
/// `local_files.rs` stores every local-file source's `url` as
/// `format!("file://{}", path.display())` — no percent-encoding — so a
/// leading `file://` is stripped before the scheme check, right here rather
/// than by the caller: the guard must be complete on its own, so a caller
/// that forgets to strip gets the same answer as one that remembers. What
/// remains after stripping still goes through every filesystem check below
/// (canonicalize, must be a regular file, must be an indexed extension), so
/// `file:///Applications/Utilities/Terminal.app` is still refused — it
/// canonicalizes to a directory.
fn refuse_unopenable_search_result(target: &str) -> Result<Option<std::path::PathBuf>, String> {
    if target.contains('\0') {
        return Err("Refusing to open a path containing a NUL byte.".to_string());
    }

    let target = target.strip_prefix("file://").unwrap_or(target);

    if is_zotero_pdf_link(target) {
        return Ok(None);
    }

    if let Some(scheme) = target_scheme(target) {
        if OPENABLE_SCHEMES.contains(&scheme.as_str()) {
            return Ok(None);
        }
        return Err(format!(
            "Refusing to open a \"{scheme}:\" link. Wenlan opens web pages and files on this computer."
        ));
    }

    let canonical = std::fs::canonicalize(target)
        .map_err(|_| format!("Refusing to open \"{target}\": no such file."))?;

    let is_file = std::fs::metadata(&canonical)
        .map(|meta| meta.is_file())
        .unwrap_or(false);
    if !is_file {
        return Err(format!(
            "Refusing to open \"{target}\". Wenlan opens documents, not folders or applications."
        ));
    }

    let is_indexed_document = canonical
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .is_some_and(|ext| INDEXED_DOCUMENT_SUFFIXES.contains(&ext.as_str()));
    if !is_indexed_document {
        return Err(format!(
            "Refusing to open \"{target}\". Wenlan opens the document types it indexes."
        ));
    }

    Ok(Some(canonical))
}

/// Only Zotero's document-reading action is openable, never arbitrary custom
/// protocol actions supplied by a source document.
fn is_zotero_pdf_link(target: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(target) else {
        return false;
    };
    let key = url.path().strip_prefix("/library/items/").unwrap_or("");
    url.scheme() == "zotero"
        && url.host_str() == Some("open-pdf")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.fragment().is_none()
        && key.len() == 8
        && key
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && url.query_pairs().all(|(name, value)| match name.as_ref() {
            "page" => value.parse::<u32>().is_ok_and(|page| page > 0),
            "annotation" => {
                value.len() == 8
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            }
            _ => false,
        })
}

/// Hand a search result's `url` to the desktop's default handler.
///
/// This is the attacker-influenced twin of `open_file` — see
/// `refuse_unopenable_search_result` — kept as a separate command so the two
/// call sites carry two different trust levels instead of one shared,
/// necessarily looser check.
///
/// A path is handed to the OS in the canonical form the check ran against,
/// not the string it arrived as. Re-resolving the original would leave a
/// window in which a symlink swapped after the check but before the open
/// sends the OS somewhere the check never saw. A URL goes through unchanged.
#[tauri::command]
pub async fn open_search_result(url: String) -> Result<(), String> {
    let opened = match refuse_unopenable_search_result(&url)? {
        Some(canonical) => open::that_detached(&canonical),
        None => open::that_detached(&url),
    };
    opened.map_err(|e| format!("Failed to open: {e}"))
}

#[cfg(test)]
mod open_target_tests {
    use super::{refuse_unopenable_search_result, refuse_unopenable_target, target_scheme};

    fn allowed(target: &str) -> bool {
        refuse_unopenable_target(target).is_ok()
    }

    fn search_result_allowed(target: &str) -> bool {
        refuse_unopenable_search_result(target).is_ok()
    }

    #[test]
    fn only_zotero_pdf_read_links_are_allowed() {
        assert!(search_result_allowed(
            "zotero://open-pdf/library/items/ABC12345?page=2&annotation=DEF67890"
        ));
        for link in [
            "zotero://select/library/items/ABC12345",
            "zotero://open-pdf/library/items/../ABC12345",
            "zotero://open-pdf/library/items/ABC12345?execute=1",
            "zotero://open-pdf/library/items/ABC12345?page=0",
            "zotero://user@open-pdf/library/items/ABC12345",
        ] {
            assert!(!search_result_allowed(link), "{link}");
        }
    }

    #[test]
    fn filesystem_paths_have_no_scheme() {
        for path in [
            "/Users/someone/notes/a.md",
            "./relative/file.txt",
            "C:\\Users\\someone\\a.md",
            "\\\\server\\share\\a.md",
            "/Users/someone/notes/12:30 meeting.md",
        ] {
            assert_eq!(target_scheme(path), None, "{path}");
            assert!(allowed(path), "{path}");
        }
    }

    #[test]
    fn web_urls_are_opened() {
        for url in [
            "https://example.com/a",
            "http://example.com/a",
            "HTTPS://Example.com/A",
            "https://example.com/Terminal.app",
        ] {
            assert!(allowed(url), "{url}");
        }
    }

    #[test]
    fn a_memory_url_cannot_reach_another_scheme() {
        for url in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html;base64,PHNjcmlwdD4=",
            "vbscript:msgbox(1)",
            "smb://attacker.example/share",
            "ftp://example.com/a",
            "mailto:someone@example.com",
            "x-apple-helpbasic://x",
            "ms-msdt:/id",
            // The one caller strips `file://` before invoking, so a local file
            // arrives as a bare path and gets the filesystem checks below.
            // Letting the URL form through would be a way around them.
            "file:///Applications/Utilities/Terminal.app",
            "file:///Users/someone/a.md",
        ] {
            assert!(!allowed(url), "{url}");
        }
    }

    /// The audit's own example: a memory whose `url` is an application, which
    /// carries no scheme and would sail past a scheme check.
    #[test]
    #[cfg(target_os = "macos")]
    fn a_memory_path_cannot_launch_an_application() {
        for path in [
            "/Applications/Utilities/Terminal.app",
            "/Applications/Utilities/TERMINAL.APP",
            "/Users/someone/Downloads/installer.pkg",
            "/Users/someone/Downloads/run-me.command",
            "/Users/someone/Downloads/thing.workflow",
            "/Users/someone/Downloads/redirect.webloc",
        ] {
            assert!(!allowed(path), "{path}");
        }
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn a_memory_path_cannot_launch_a_program() {
        for path in [
            "C:\\Users\\someone\\Downloads\\evil.exe",
            "C:\\Users\\someone\\Downloads\\EVIL.EXE",
            "C:\\Users\\someone\\Downloads\\evil.bat",
            "C:\\Users\\someone\\Downloads\\evil.ps1",
            "C:\\Users\\someone\\Downloads\\evil.lnk",
        ] {
            assert!(!allowed(path), "{path}");
        }
    }

    /// On Unix the extension carries no authority, so the executable bit does.
    /// A shell script a user could be tricked into clicking is refused; the
    /// notes and folders the Sources view opens are not.
    #[test]
    #[cfg(unix)]
    fn an_executable_file_is_refused_and_a_document_is_not() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("payload.sh");
        let note = tmp.path().join("note.md");
        std::fs::write(&script, "#!/bin/sh\necho hi\n").unwrap();
        std::fs::write(&note, "# hi\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&note, std::fs::Permissions::from_mode(0o644)).unwrap();

        assert!(!allowed(script.to_str().unwrap()));
        assert!(allowed(note.to_str().unwrap()));
        // A folder carries the executable bit too, and the Sources view opens
        // folders in the file manager. It must not be caught by this check.
        assert!(allowed(tmp.path().to_str().unwrap()));
    }

    #[test]
    fn a_refused_scheme_says_which_one_and_what_is_allowed() {
        let message = refuse_unopenable_target("JavaScript:alert(1)").unwrap_err();

        assert_eq!(
            message,
            "Refusing to open a \"javascript:\" link. \
             Wenlan opens web pages and files on this computer."
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_refused_program_says_which_one() {
        let message = refuse_unopenable_target("/Applications/Utilities/Terminal.app").unwrap_err();

        assert_eq!(
            message,
            "Refusing to run \"/Applications/Utilities/Terminal.app\". \
             Wenlan opens documents and folders, not programs."
        );
    }

    /// The reviewer's exact bypass: a symlink whose own name carries no
    /// launcher suffix, pointing at a directory that is a macOS app bundle.
    /// `fs::metadata` follows the link and sees a directory, so the old
    /// executable-bit check missed it; canonicalizing first fixes that.
    #[test]
    #[cfg(unix)]
    fn a_symlink_disguised_as_a_document_cannot_launch_the_app_bundle_it_points_at() {
        let tmp = tempfile::tempdir().unwrap();
        let bundle = tmp.path().join("Terminal.app");
        std::fs::create_dir(&bundle).unwrap();
        let link = tmp.path().join("Quarterly Notes");
        std::os::unix::fs::symlink(&bundle, &link).unwrap();

        assert!(!allowed(link.to_str().unwrap()));
    }

    #[test]
    fn a_target_containing_a_nul_byte_is_refused() {
        assert!(!allowed("/tmp/notes\0.md"));
    }

    #[test]
    fn a_real_directory_and_a_real_document_stay_openable_after_canonicalization() {
        let tmp = tempfile::tempdir().unwrap();
        let note = tmp.path().join("note.md");
        std::fs::write(&note, "# hi\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&note, std::fs::Permissions::from_mode(0o644)).unwrap();
        }

        assert!(allowed(tmp.path().to_str().unwrap()));
        assert!(allowed(note.to_str().unwrap()));
    }

    // ── refuse_unopenable_search_result ─────────────────────────────────

    #[test]
    fn an_indexed_document_is_allowed() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["note.md", "note.txt", "note.pdf", "note.docx", "note.DOCX"] {
            let path = tmp.path().join(name);
            std::fs::write(&path, "hi").unwrap();
            assert!(search_result_allowed(path.to_str().unwrap()), "{name}");
        }
    }

    /// The regression test for the CI-caught bug: `local_files.rs` stores
    /// every local-file source's `url` as `file://` plus the path, so a real
    /// search result target is a `file://` URL, not a bare path. It must
    /// still resolve to the allowed canonical file.
    #[test]
    fn a_file_url_naming_a_real_document_is_allowed() {
        let tmp = tempfile::tempdir().unwrap();
        let note = tmp.path().join("note.md");
        std::fs::write(&note, "hi").unwrap();
        let url = format!("file://{}", note.display());

        let canonical = refuse_unopenable_search_result(&url).unwrap();

        assert_eq!(canonical, Some(note.canonicalize().unwrap()));
    }

    #[test]
    fn a_search_result_web_url_is_allowed() {
        for url in ["https://example.com/a", "http://example.com/a"] {
            assert!(search_result_allowed(url), "{url}");
        }
    }

    #[test]
    fn a_search_result_cannot_reach_another_scheme() {
        for url in [
            "file:///Users/someone/a.md",
            "javascript:alert(1)",
            "smb://x/y",
        ] {
            assert!(!search_result_allowed(url), "{url}");
        }
    }

    /// Proves the NUL itself is what stops it: the prefix up to the NUL is a
    /// genuinely allowed file.
    #[test]
    fn a_search_result_with_an_embedded_nul_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let note = tmp.path().join("note.md");
        std::fs::write(&note, "hi").unwrap();
        let with_nul = format!("{}\0{}", note.to_str().unwrap(), ".txt");

        assert!(!search_result_allowed(&with_nul));
    }

    #[test]
    #[cfg(unix)]
    fn a_search_result_executable_script_is_refused() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("payload.sh");
        std::fs::write(&script, "#!/bin/sh\necho hi\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert!(!search_result_allowed(script.to_str().unwrap()));
    }

    /// The allowlist, not the executable bit, is what stops this: a `.exe`
    /// with no execute permission is refused purely for not being an indexed
    /// document type.
    #[test]
    #[cfg(unix)]
    fn a_search_result_windows_executable_is_refused_by_the_allowlist() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("evil.exe");
        std::fs::write(&exe, "MZ").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o644)).unwrap();

        assert!(!search_result_allowed(exe.to_str().unwrap()));
    }

    #[test]
    fn a_search_result_pointing_at_a_directory_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!search_result_allowed(tmp.path().to_str().unwrap()));
    }

    /// `file:///Applications/Utilities/Terminal.app`-shaped input: stripping
    /// the `file://` prefix must not skip the directory check that follows.
    #[test]
    fn a_file_url_naming_a_directory_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("subdir");
        std::fs::create_dir(&dir).unwrap();
        let url = format!("file://{}", dir.display());

        assert!(!search_result_allowed(&url));
    }

    #[test]
    #[cfg(unix)]
    fn a_search_result_symlink_to_an_app_bundle_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let bundle = tmp.path().join("Bundle.app");
        std::fs::create_dir(&bundle).unwrap();
        let link = tmp.path().join("notes");
        std::os::unix::fs::symlink(&bundle, &link).unwrap();

        assert!(!search_result_allowed(link.to_str().unwrap()));
    }

    /// Canonicalization must see through the harmless name: the symlink's own
    /// name ends in `.md`, but it resolves to an executable script.
    #[test]
    #[cfg(unix)]
    fn a_search_result_symlink_disguised_as_markdown_is_refused() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("payload.sh");
        std::fs::write(&script, "#!/bin/sh\necho hi\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = tmp.path().join("notes.md");
        std::os::unix::fs::symlink(&script, &link).unwrap();

        assert!(!search_result_allowed(link.to_str().unwrap()));
    }

    #[test]
    fn a_search_result_pointing_at_a_missing_file_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("does-not-exist.md");
        assert!(!search_result_allowed(missing.to_str().unwrap()));
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntryDto {
    name: String,
    is_directory: bool,
}

/// List the immediate entries of a directory for the Sources browser.
///
/// The webview's fs plugin is unscoped (`fs:default`), so a registered
/// source's path isn't readable there on a fresh launch (only paths the user
/// just picked via the dialog are in scope). The Rust side has no such limit,
/// so it reads the directory directly. Names only — never file contents —
/// which is the same trust level the webview already has via `open_file`.
#[tauri::command]
pub async fn read_source_dir(path: String) -> Result<Vec<DirEntryDto>, String> {
    let rd = std::fs::read_dir(&path).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for entry in rd.flatten() {
        // ponytail: 10k-entry ceiling as a payload safety valve; real sources
        // are far smaller. Raise it if a source ever legitimately exceeds it.
        if out.len() >= 10_000 {
            break;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        // Hide dotfiles (.obsidian, .git, .DS_Store) — the daemon skips them at
        // ingest, so they aren't part of the "foundation" the browser shows.
        if name.starts_with('.') {
            continue;
        }
        let is_directory = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        out.push(DirEntryDto { name, is_directory });
    }
    Ok(out)
}

/// Offer the user's real Obsidian vaults as one-tap chips in the connect
/// flow, read from Obsidian's own vault registry. A convenience, never a
/// dependency: any read/parse failure resolves to an empty list rather than
/// an error (see `sources::obsidian::discover_vaults`).
#[tauri::command]
pub async fn detect_obsidian_vaults() -> Result<Vec<crate::sources::obsidian::ObsidianVault>, String>
{
    Ok(crate::sources::obsidian::discover_vaults(
        &crate::sources::obsidian::obsidian_registry_path(),
    ))
}

/// Read a text file's contents for inline preview in the Sources detail pane.
///
/// Same trust level as `open_file`, which already hands the whole file to the
/// native app; the webview's `fs:default` scope can't reach arbitrary
/// registered paths, so the Rust side reads it. The caller gates this to
/// markdown/plain-text extensions — never PDFs or binaries.
#[tauri::command]
pub async fn read_text_file(path: String) -> Result<String, String> {
    // ponytail: 512 KiB ceiling so a stray huge file can't wedge the webview.
    // Real notes are a few KB; raise it if a legit doc ever exceeds it.
    const MAX_BYTES: u64 = 512 * 1024;
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_BYTES {
        return Err(format!(
            "file is {} KB — too large to preview inline (open it instead)",
            meta.len() / 1024
        ));
    }
    std::fs::read_to_string(&path).map_err(|e| e.to_string())
}

// ── Index / watch path / source commands (local + config) ─────────────

#[tauri::command]
pub async fn get_index_status(state: tauri::State<'_, State>) -> Result<IndexStatus, String> {
    let (client, local) = {
        let state = state.read().await;
        (state.client.clone(), state.index_status.clone())
    };
    let daemon = client.status().await?;
    Ok(merge_daemon_status(local, daemon))
}

fn merge_daemon_status(mut local: IndexStatus, daemon: responses::StatusResponse) -> IndexStatus {
    local.files_indexed = daemon.files_indexed;
    local.sources_connected = daemon.sources_connected;
    local.reranker = daemon.reranker;
    local.reranker_light = daemon.reranker_light;
    local.reranker_mode = daemon.reranker_mode;
    local.daily_backup = daemon.daily_backup;
    local
}

#[tauri::command]
pub async fn list_watch_paths(state: tauri::State<'_, State>) -> Result<Vec<String>, String> {
    let state = state.read().await;
    Ok(state
        .watch_paths
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect())
}

#[tauri::command]
pub async fn add_watch_path(
    state: tauri::State<'_, State>,
    watcher: tauri::State<'_, WatcherState>,
    path: String,
) -> Result<(), String> {
    let path = PathBuf::from(&path);
    if !path.exists() {
        return Err(format!("Path does not exist: {}", path.display()));
    }
    if !path.is_dir() {
        return Err(format!("Path is not a directory: {}", path.display()));
    }
    // The daemon owns the canonical registration and rejects ID collisions.
    // Keep its stored spelling for the matching watcher removal operation.
    let source = register_directory_source_with_daemon(&state, &path, Some(true)).await?;
    let path = source.path;

    {
        let mut app_state = state.write().await;
        if let Some(source) = app_state.sources.get_mut("local_files") {
            if let Some(local) = source
                .as_any_mut()
                .downcast_mut::<crate::sources::local_files::LocalFilesSource>()
            {
                local.add_watch_path(path.clone());
            }
        }
        if !app_state
            .watch_paths
            .iter()
            .any(|existing| crate::source_paths::same_path(existing, &path))
        {
            app_state.watch_paths.push(path.clone());
        }
    }

    let mut watcher_guard = watcher.lock().await;
    if watcher_guard.is_none() {
        let state_arc = state.inner().clone();
        *watcher_guard =
            Some(crate::indexer::create_file_watcher(state_arc).map_err(|e| e.to_string())?);
    }
    if let Some(w) = watcher_guard.as_mut() {
        crate::indexer::watch_path(w, &path).map_err(|e| e.to_string())?;
    }

    // Trigger initial index
    let state_inner = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = crate::indexer::sync_source("local_files", &state_inner).await {
            log::error!("Initial index after add_watch_path failed: {}", e);
        }
    });

    Ok(())
}

#[tauri::command]
pub async fn remove_watch_path(
    state: tauri::State<'_, State>,
    watcher: tauri::State<'_, WatcherState>,
    path: String,
) -> Result<(), String> {
    let path = PathBuf::from(&path);
    let client = daemon_client(&state).await;
    let sources = client.list_sources().await?;
    if let Some(source) = crate::source_paths::source_for_path(&sources, &path)? {
        client.remove_source(&source.id).await?;
        detach_watch_path(&state, &watcher, &source.path).await;
    } else {
        detach_watch_path(&state, &watcher, &path).await;
    }
    Ok(())
}

async fn detach_watch_path(
    state: &tauri::State<'_, State>,
    watcher: &tauri::State<'_, WatcherState>,
    path: &Path,
) {
    let mut registered_paths = vec![path.to_path_buf()];
    {
        let mut app_state = state.write().await;
        registered_paths.extend(
            app_state
                .watch_paths
                .iter()
                .filter(|existing| crate::source_paths::same_path(existing, path))
                .cloned(),
        );
        if let Some(source) = app_state.sources.get_mut("local_files") {
            if let Some(local) = source
                .as_any_mut()
                .downcast_mut::<crate::sources::local_files::LocalFilesSource>()
            {
                for registered in &registered_paths {
                    local.remove_watch_path(registered);
                }
            }
        }
        app_state
            .watch_paths
            .retain(|p| !crate::source_paths::same_path(p, path));
    }

    let mut watcher_guard = watcher.lock().await;
    if let Some(w) = watcher_guard.as_mut() {
        for registered in registered_paths {
            crate::indexer::unwatch_path(w, &registered);
        }
    }
}

#[tauri::command]
pub async fn reindex(state: tauri::State<'_, State>) -> Result<(), String> {
    let state_inner = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = crate::indexer::sync_source("local_files", &state_inner).await {
            log::error!("Reindex failed: {}", e);
        }
    });
    Ok(())
}

#[tauri::command]
#[expect(
    clippy::await_holding_invalid_type,
    reason = "the only source, local folders, answers from memory and never waits"
)]
pub async fn connect_source(
    state: tauri::State<'_, State>,
    source_name: String,
) -> Result<(), String> {
    {
        let mut s = state.write().await;
        let source = s
            .sources
            .get_mut(&source_name)
            .ok_or_else(|| format!("Unknown source: {}", source_name))?;
        source.connect().await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
#[expect(
    clippy::await_holding_invalid_type,
    reason = "the only source, local folders, answers from memory and never waits"
)]
pub async fn disconnect_source(
    state: tauri::State<'_, State>,
    source_name: String,
) -> Result<(), String> {
    {
        let mut s = state.write().await;
        let source = s
            .sources
            .get_mut(&source_name)
            .ok_or_else(|| format!("Unknown source: {}", source_name))?;
        source.disconnect().await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub async fn sync_source(
    state: tauri::State<'_, State>,
    source_name: String,
) -> Result<(), String> {
    let state_inner = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = crate::indexer::sync_source(&source_name, &state_inner).await {
            log::error!("Sync failed for {}: {}", source_name, e);
        }
    });
    Ok(())
}

#[tauri::command]
#[expect(
    clippy::await_holding_invalid_type,
    reason = "the only source, local folders, answers from memory and never waits"
)]
pub async fn list_sources(state: tauri::State<'_, State>) -> Result<Vec<SourceStatus>, String> {
    let state = state.read().await;
    Ok(state.list_sources().await)
}

// ═══════════════════════════════════════════════════════════════════════
// DATA COMMANDS — proxied through the daemon via WenlanClient
// ═══════════════════════════════════════════════════════════════════════

// ── Search ────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn search(
    state: tauri::State<'_, State>,
    query: String,
    limit: Option<usize>,
    source_filter: Option<String>,
) -> Result<Vec<SearchResult>, String> {
    let client = daemon_client(&state).await;
    let req = requests::SearchRequest {
        query,
        limit: limit.unwrap_or(10),
        source_filter,
        space: None,
    };
    // As the person: their own search also finds memories on hold, marked
    // (UX-MEM-7), which no AI tool is given.
    let resp: responses::SearchResponse = client.post_json_as_person("/api/search", &req).await?;
    Ok(search_results_from_response(resp))
}

fn append_supplemental_pages(
    mut results: Vec<SearchResult>,
    supplemental_pages: Option<Vec<SearchResult>>,
) -> Vec<SearchResult> {
    if let Some(mut pages) = supplemental_pages {
        results.append(&mut pages);
    }
    results
}

fn search_results_from_response(resp: responses::SearchResponse) -> Vec<SearchResult> {
    append_supplemental_pages(resp.results, resp.supplemental_pages)
}

// ── Memory CRUD ───────────────────────────────────────────────────────

#[tauri::command]
pub async fn ingest_webpage(
    state: tauri::State<'_, State>,
    req: requests::IngestWebpageRequest,
) -> Result<responses::IngestResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.ingest_webpage(req).await
}

#[tauri::command]
pub async fn fetch_webpage(
    state: tauri::State<'_, State>,
    url: String,
) -> Result<responses::FetchWebpageResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.fetch_webpage(&url).await
}

#[tauri::command]
pub async fn distill_review(
    state: tauri::State<'_, State>,
) -> Result<crate::api::DistillReviewResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.distill_review().await
}

/// The Wiki home's "Ask AI to write pages" card: material no page uses yet.
#[tauri::command]
pub async fn list_new_material(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::SteepNewListResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.steep_new_list().await
}

/// Home's "not written yet" line: groups Automatic set aside.
#[tauri::command]
pub async fn list_set_aside_material(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::SteepSetAsideListResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.steep_set_aside_list().await
}

/// Home's "Try again": give set-aside items back to Automatic.
#[tauri::command]
pub async fn release_set_aside_material(
    state: tauri::State<'_, State>,
    item_ids: Vec<String>,
) -> Result<wenlan_types::SteepSetAsideReleaseResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.steep_set_aside_release(item_ids).await
}

#[tauri::command]
pub async fn redistill_page(
    state: tauri::State<'_, State>,
    page_id: String,
) -> Result<crate::api::PageRedistillResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.redistill_page(&page_id).await
}

#[tauri::command]
pub async fn store_memory(
    state: tauri::State<'_, State>,
    req: StoreMemoryRequest,
) -> Result<StoreMemoryResponse, String> {
    let client = daemon_client(&state).await;
    let daemon_req = requests::StoreMemoryRequest {
        content: req.content,
        memory_type: req.memory_type,
        space: req.domain.into(),
        source_agent: req.source_agent,
        title: req.title,
        confidence: req.confidence,
        supersedes: req.supersedes,
        entity: None,
        entity_type: None,
        entity_id: None,
        structured_fields: req.structured_fields,
        retrieval_cue: req.retrieval_cue,
        said: None,
    };
    let resp: responses::StoreMemoryResponse =
        client.post_json("/api/memory/store", &daemon_req).await?;
    Ok(StoreMemoryResponse {
        source_id: resp.source_id,
        warnings: resp.warnings,
        enrichment: resp.enrichment,
        hint: resp.hint,
    })
}

#[tauri::command]
pub async fn confirm_memory(
    state: tauri::State<'_, State>,
    source_id: String,
    confirmed: bool,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let req = requests::ConfirmRequest { confirmed };
    let resp: responses::ConfirmResponse = client
        .post_json_as_person(
            &format!(
                "/api/memory/confirm/{}",
                percent_encode_path_segment(&source_id)
            ),
            &req,
        )
        .await?;
    // The daemon 404s an unknown id; an older daemon answers 200 without
    // `updated`, which defaults to `true` so that response still reads as
    // success. Branch on the flag so an explicit `false` reports a no-op.
    if !resp.updated {
        return Err(format!("memory {} not found", source_id));
    }
    Ok(())
}

#[tauri::command]
pub async fn set_stability_cmd(
    state: tauri::State<'_, State>,
    source_id: String,
    stability: String,
) -> Result<(), String> {
    // "confirmed" goes through the confirm endpoint (it also flips the confirmed flag);
    // every other stability value is a direct PUT to /api/memory/{id}/stability.
    let client = daemon_client(&state).await;
    let encoded_id = percent_encode_path_segment(&source_id);
    if stability == "confirmed" {
        let req = requests::ConfirmRequest { confirmed: true };
        let resp: responses::ConfirmResponse = client
            .post_json_as_person(&format!("/api/memory/confirm/{}", encoded_id), &req)
            .await?;
        if !resp.updated {
            return Err(format!("memory {} not found", source_id));
        }
    } else {
        let req = requests::SetStabilityRequest { stability };
        let _resp: responses::SuccessResponse = client
            .put_json_as_person(&format!("/api/memory/{}/stability", encoded_id), &req)
            .await?;
    }
    Ok(())
}

#[tauri::command]
pub async fn delete_memory(
    state: tauri::State<'_, State>,
    source_id: String,
    permanent: Option<bool>,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    // The delete dialog asks for permanent removal. Neither only forgets.
    let resp: responses::ForgetMemoryResponse = client
        .delete_path_as_person(&format!(
            "/api/memory/delete/{}{}",
            percent_encode_path_segment(&source_id),
            if permanent.unwrap_or(true) {
                "?permanent=true"
            } else {
                ""
            }
        ))
        .await?;
    if permanent == Some(false) && !(resp.deleted && resp.restorable) {
        return Err("Could not forget this memory.".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn restore_memory(
    state: tauri::State<'_, State>,
    source_id: String,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let resp: responses::RestoreMemoryResponse = client
        .post_empty_as_person(&format!(
            "/api/memory/restore/{}",
            percent_encode_path_segment(&source_id)
        ))
        .await?;
    if !resp.restored {
        return Err("Could not restore this memory.".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn reclassify_memory_cmd(
    state: tauri::State<'_, State>,
    source_id: String,
    memory_type: String,
) -> Result<String, String> {
    let client = daemon_client(&state).await;
    let req = requests::ReclassifyMemoryRequest { memory_type };
    let resp: responses::ReclassifyMemoryResponse = client
        .post_json(
            &format!(
                "/api/memory/reclassify/{}",
                percent_encode_path_segment(&source_id)
            ),
            &req,
        )
        .await?;
    Ok(resp.memory_type)
}

// ── Memory detail / list ──────────────────────────────────────────────

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn list_memories_cmd(
    state: tauri::State<'_, State>,
    domain: Option<String>,
    memory_type: Option<String>,
    confirmed: Option<bool>,
    limit: Option<usize>,
    held: Option<bool>,
    noted_by: Option<requests::NotedBy>,
    project: Option<requests::MemoryProject>,
    topic: Option<requests::MemoryTopic>,
) -> Result<Vec<MemoryItem>, String> {
    let client = daemon_client(&state).await;
    let daemon_req = requests::ListMemoriesRequest {
        memory_type,
        space: domain,
        limit: limit.unwrap_or(200),
        confirmed,
        held: held.unwrap_or(false),
        noted_by,
        project,
        topic,
    };
    // The filters by AI tool and by project are the person's own reads.
    let own = daemon_req.noted_by.is_some() || daemon_req.project.is_some();
    let resp: responses::ListMemoriesResponse = if own {
        client
            .post_json_as_person("/api/memory/list", &daemon_req)
            .await?
    } else {
        client.post_json("/api/memory/list", &daemon_req).await?
    };

    // The daemon returns IndexedFileInfo; the UI expects MemoryItem.
    // Keep the client-side filter as a defensive fallback for older daemons.
    let items: Vec<MemoryItem> = resp
        .memories
        .into_iter()
        .filter(|info| match confirmed {
            Some(want) => info.confirmed == Some(want),
            None => true,
        })
        .map(memory_item_from_list_info)
        .collect();
    Ok(items)
}

/// One daemon list row as the UI's `MemoryItem`. Most fields overlap; extras
/// like entity_id and quality aren't surfaced by the list endpoint and aren't
/// needed for the list view.
fn memory_item_from_list_info(info: wenlan_types::memory::IndexedFileInfo) -> MemoryItem {
    MemoryItem {
        source_id: info.source_id.clone(),
        title: info.title,
        content: info.content,
        summary: info.summary,
        memory_type: info.memory_type,
        space: info.space,
        source_agent: info.source_agent,
        confidence: info.confidence,
        confirmed: info.confirmed.unwrap_or(false),
        stability: info.stability,
        pinned: info.pinned,
        supersedes: None,
        last_modified: info.last_modified,
        chunk_count: info.chunk_count,
        entity_id: None,
        quality: None,
        is_archived: info.is_archived,
        is_recap: info.source_id.starts_with("recap_"),
        enrichment_status: String::from("raw"),
        supersede_mode: String::from("hide"),
        structured_fields: None,
        retrieval_cue: None,
        source_text: None,
        access_count: 0,
        version: 1,
        changelog: None,
        pending_revision: false,
        merged_from: None,
        session_id: None,
        // Carries the imported-chat-turn flag so the list shows the chat
        // label and no confirm control (UX-ADD-4).
        conversation_text: info.conversation_text,
        on_hold: info.on_hold,
    }
}

#[cfg(test)]
mod list_memory_item_tests {
    use super::*;

    #[test]
    fn ux_add_4_list_rows_keep_the_conversation_text_flag() {
        let info = |conversation_text: bool| wenlan_types::memory::IndexedFileInfo {
            source_lifecycle: Default::default(),
            source_id: "import_claude_c1".into(),
            title: "Tea".into(),
            source: "memory".into(),
            url: None,
            chunk_count: 1,
            last_modified: 1,
            summary: None,
            processing: false,
            memory_type: Some("preference".into()),
            space: None,
            source_agent: None,
            confidence: None,
            confirmed: Some(false),
            stability: None,
            pinned: false,
            created_at: 1,
            content: "User: I prefer tea".into(),
            is_archived: false,
            conversation_text,
            on_hold: None,
        };
        assert!(memory_item_from_list_info(info(true)).conversation_text);
        assert!(!memory_item_from_list_info(info(false)).conversation_text);
    }
}

#[tauri::command]
pub async fn get_ai_memory_sources(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::ai_memory_import::AiMemorySources, String> {
    let client = daemon_client(&state).await;
    client.get_json_as_person("/api/memory/noted-by").await
}

#[tauri::command]
pub async fn get_memory_notes(
    state: tauri::State<'_, State>,
    source_id: String,
) -> Result<responses::MemoryNotesResponse, String> {
    let client = daemon_client(&state).await;
    client
        .get_json_as_person(&format!(
            "/api/memory/{}/notes",
            percent_encode_path_segment(&source_id)
        ))
        .await
}

#[tauri::command]
pub async fn get_memory_detail(
    state: tauri::State<'_, State>,
    source_id: String,
) -> Result<Option<MemoryItem>, String> {
    let client = state.read().await.client.clone();
    get_memory_detail_response(&client, &source_id).await
}

async fn get_memory_detail_response(
    client: &crate::api::WenlanClient,
    source_id: &str,
) -> Result<Option<MemoryItem>, String> {
    let response: Option<responses::MemoryDetailResponse> = client
        .get_optional_json(&format!(
            "/api/memory/{}/detail",
            percent_encode_path_segment(source_id)
        ))
        .await?;
    Ok(response.and_then(|response| response.memory))
}

#[tauri::command]
pub async fn get_enrichment_status(
    state: tauri::State<'_, State>,
    source_id: String,
) -> Result<wenlan_types::EnrichmentStatusResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.get_enrichment_status(&source_id).await
}

#[tauri::command]
pub async fn get_memory_revisions(
    state: tauri::State<'_, State>,
    source_id: String,
) -> Result<responses::ListMemoryRevisionsResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.get_memory_revisions(&source_id).await
}

#[tauri::command]
pub async fn list_memories_by_ids(
    state: tauri::State<'_, State>,
    ids: Vec<String>,
) -> Result<Vec<MemoryItem>, String> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let client = state.read().await.client.clone();
    let ids_param = ids
        .iter()
        .map(|id| percent_encode_path_segment(id))
        .collect::<Vec<_>>()
        .join(",");
    let resp: responses::PinnedMemoriesResponse = client
        .get_json(&format!("/api/memory/by-ids?ids={}", ids_param))
        .await?;
    Ok(resp.memories)
}

#[tauri::command]
pub async fn get_memory_stats_cmd(state: tauri::State<'_, State>) -> Result<MemoryStats, String> {
    let client = daemon_client(&state).await;
    let resp: responses::MemoryStatsResponse = client.get_json("/api/memory/stats").await?;
    Ok(resp.stats)
}

#[tauri::command]
pub async fn get_home_stats(state: tauri::State<'_, State>) -> Result<HomeStats, String> {
    let client = daemon_client(&state).await;
    client.get_json::<HomeStats>("/api/home-stats").await
}

#[tauri::command]
pub async fn update_memory_cmd(
    state: tauri::State<'_, State>,
    source_id: String,
    content: Option<String>,
    expected_content: Option<String>,
    domain: Option<String>,
    confirmed: Option<bool>,
    memory_type: Option<String>,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let req = requests::UpdateMemoryRequest {
        content,
        expected_content,
        space: domain,
        confirmed,
        memory_type,
    };
    // Every caller is a gesture of the person (confirm, move to a Space, edit
    // in the memory editor), so it carries the person marker: an unmarked
    // change to a memory read from the person's own note is refused.
    let _resp: responses::SuccessResponse = client
        .put_json_as_person(
            &format!(
                "/api/memory/{}/update",
                percent_encode_path_segment(&source_id)
            ),
            &req,
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn get_version_chain_cmd(
    state: tauri::State<'_, State>,
    source_id: String,
) -> Result<Vec<MemoryVersionItem>, String> {
    let client = daemon_client(&state).await;
    let resp: responses::VersionChainResponse = client
        .get_json(&format!(
            "/api/memory/{}/versions",
            percent_encode_path_segment(&source_id)
        ))
        .await?;
    Ok(resp.versions)
}

// ── Indexed files / chunks ────────────────────────────────────────────

#[tauri::command]
pub async fn list_indexed_files(
    state: tauri::State<'_, State>,
    space: Option<String>,
) -> Result<Vec<IndexedFileInfo>, String> {
    let client = daemon_client(&state).await;
    let resp: responses::IndexedFilesResponse = client
        .get_json_scoped("/api/indexed-files", space.as_deref())
        .await?;
    Ok(resp.files)
}

#[tauri::command]
pub async fn get_chunks(
    state: tauri::State<'_, State>,
    source: String,
    source_id: String,
    space: Option<String>,
) -> Result<Vec<MemoryDetail>, String> {
    let client = daemon_client(&state).await;
    let chunks: Vec<MemoryDetail> = client
        .get_json_scoped(&chunks_request_path(&source, &source_id), space.as_deref())
        .await?;
    Ok(chunks)
}

#[tauri::command]
pub async fn get_source_annotation(
    state: tauri::State<'_, State>,
    source: String,
    source_id: String,
    space: Option<String>,
) -> Result<wenlan_types::source_annotations::SourceAnnotation, String> {
    let client = daemon_client(&state).await;
    client
        .get_json_scoped_with_query(
            "/api/source-annotations",
            &[
                ("source", source.as_str()),
                ("source_id", source_id.as_str()),
            ],
            space.as_deref(),
        )
        .await
}

#[tauri::command]
pub async fn update_source_annotation(
    state: tauri::State<'_, State>,
    req: wenlan_types::source_annotations::UpdateSourceAnnotationRequest,
) -> Result<wenlan_types::source_annotations::SourceAnnotation, String> {
    let client = daemon_client(&state).await;
    client.post_json("/api/source-annotations", &req).await
}

fn chunks_request_path(source: &str, source_id: &str) -> String {
    let route = if source == "webpage" {
        "webpage-chunks"
    } else {
        "chunks"
    };
    format!("/api/{route}/{}", percent_encode_path_segment(source_id))
}

#[cfg(test)]
mod chunks_request_tests {
    use super::chunks_request_path;

    #[test]
    fn webpage_request_encodes_url_as_one_path_segment() {
        assert_eq!(
            chunks_request_path("webpage", "https://example.com/post?q=a&lang=zh#part"),
            "/api/webpage-chunks/https%3A%2F%2Fexample.com%2Fpost%3Fq%3Da%26lang%3Dzh%23part"
        );
    }

    #[test]
    fn legacy_sources_keep_the_queryless_path() {
        for source in ["memory", "file", "obsidian"] {
            assert_eq!(chunks_request_path(source, "a/b"), "/api/chunks/a%2Fb");
        }
    }
}

#[tauri::command]
pub async fn update_chunk(
    state: tauri::State<'_, State>,
    id: String,
    content: String,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let req = requests::UpdateChunkRequest { content };
    let _resp: responses::SuccessResponse = client
        .put_json_as_person(
            &format!("/api/chunks/{}/update", percent_encode_path_segment(&id)),
            &req,
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn delete_file_chunks(
    state: tauri::State<'_, State>,
    source: String,
    source_id: String,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let _resp: responses::DeleteResponse = client
        .delete_path_as_person(&format!(
            "/api/documents/{}/{}",
            percent_encode_path_segment(&source),
            percent_encode_path_segment(&source_id)
        ))
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn delete_by_time_range(
    state: tauri::State<'_, State>,
    start: i64,
    end: i64,
) -> Result<(), String> {
    // Remove from in-memory activity list
    {
        let mut s = state.write().await;
        s.completed_activities
            .retain(|a| !(a.started_at <= end && a.ended_at >= start));
        s.save_all_activities();
    }
    let client = daemon_client(&state).await;
    let req = requests::DeleteByTimeRangeRequest { start, end };
    let resp: responses::DeleteCountResponse = client
        .delete_json_as_person("/api/chunks/time-range", &req)
        .await?;
    if resp.kept_on_hold > 0 {
        return Err(format!(
            "Deleted {}. {} kept because they are on hold.",
            resp.deleted, resp.kept_on_hold
        ));
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct BulkDeleteItem {
    pub source: String,
    pub source_id: String,
}

#[tauri::command]
pub async fn delete_bulk(
    state: tauri::State<'_, State>,
    items: Vec<BulkDeleteItem>,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let req = requests::BulkDeleteRequest {
        items: items
            .into_iter()
            .map(|i| requests::BulkDeleteItem {
                source: i.source,
                source_id: i.source_id,
            })
            .collect(),
    };
    let resp: responses::DeleteCountResponse = client
        .post_json_as_person("/api/chunks/delete-bulk", &req)
        .await?;
    if resp.kept_on_hold > 0 {
        return Err(format!(
            "Deleted {}. {} kept because they are on hold.",
            resp.deleted, resp.kept_on_hold
        ));
    }
    Ok(())
}

// ── Quick capture / ingest ────────────────────────────────────────────

fn quick_capture_source_id() -> String {
    // Every submission is a new document. Ingest replaces all chunks with the
    // same source ID, so a wall-clock timestamp can silently lose another note.
    format!("manual_{}", uuid::Uuid::new_v4())
}

/// Refreshes the other windows only once the daemon has stored the capture.
/// The event names the namespace the document was stored in (`memory`, see
/// `build_quick_capture_ingest_request`), so a listener that looks the
/// document up by source finds it.
fn complete_quick_capture(
    result: Result<responses::IngestResponse, String>,
    summary: String,
    emit: impl FnOnce(crate::state::CaptureEvent),
) -> Result<usize, String> {
    let response = result?;
    if response.chunks_created > 0 {
        emit(crate::state::CaptureEvent {
            source: "memory".into(),
            source_id: response.document_id,
            summary,
            chunks: response.chunks_created,
            processing: false,
        });
    }
    Ok(response.chunks_created)
}

// Native captures belong in the memory inventory. The manual_ ID prefix
// identifies the producer without changing the record's source class, and the
// `capture_source` metadata asks the daemon to keep the body exactly as typed.
fn build_quick_capture_ingest_request(
    req: QuickCaptureRequest,
    source_id: String,
) -> requests::IngestMemoryRequest {
    let title = req.title.unwrap_or_else(|| {
        let first_line = req
            .content
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("Untitled");
        if first_line.chars().count() > 60 {
            format!("{}...", first_line.chars().take(60).collect::<String>())
        } else {
            first_line.to_string()
        }
    });

    let mut metadata = HashMap::new();
    metadata.insert("capture_source".to_string(), "manual".to_string());
    if let Some(tags) = &req.tags {
        metadata.insert("tags".to_string(), tags.join(","));
    }
    // IngestMemoryRequest doesn't have typed memory_type/domain fields, so
    // forward them via metadata. The daemon's post-ingest enrichment can
    // pick them up as hints; otherwise they stay as searchable metadata.
    if let Some(ref mt) = req.memory_type {
        metadata.insert("memory_type".to_string(), mt.clone());
    }
    if let Some(ref d) = req.domain {
        metadata.insert("domain".to_string(), d.clone());
    }

    requests::IngestMemoryRequest {
        source: "memory".to_string(),
        source_id,
        title,
        content: req.content,
        url: None,
        tags: req.tags,
        metadata: Some(metadata),
    }
}

#[tauri::command]
pub async fn quick_capture(
    state: tauri::State<'_, State>,
    req: QuickCaptureRequest,
) -> Result<usize, String> {
    let source_id = quick_capture_source_id();
    let client = daemon_client(&state).await;
    let ingest_req = build_quick_capture_ingest_request(req, source_id);
    let result = client.post_json("/api/ingest/memory", &ingest_req).await;
    // The write has finished before the state lock is taken, and the lock is
    // not held across any await.
    let state = state.read().await;
    complete_quick_capture(result, ingest_req.title, |event| {
        state.emit_capture_event(event)
    })
}

#[cfg(test)]
mod quick_capture_reliability_tests {
    #[test]
    fn rapid_captures_get_distinct_document_ids() {
        let ids: std::collections::HashSet<_> =
            (0..128).map(|_| super::quick_capture_source_id()).collect();
        assert_eq!(ids.len(), 128);
        for id in ids {
            let uuid = uuid::Uuid::parse_str(id.strip_prefix("manual_").unwrap()).unwrap();
            assert_eq!(uuid.get_version_num(), 4);
        }
    }

    #[test]
    fn capture_request_uses_visible_memory_namespace_and_keeps_input_fields() {
        let request = super::build_quick_capture_ingest_request(
            super::QuickCaptureRequest {
                title: Some("My note".into()),
                content: "Keep **Markdown**.".into(),
                tags: Some(vec!["work".into()]),
                memory_type: Some("decision".into()),
                domain: Some("project".into()),
            },
            super::quick_capture_source_id(),
        );
        assert_eq!(request.source, "memory");
        assert!(request.source_id.starts_with("manual_"));
        assert_eq!(request.title, "My note");
        assert_eq!(request.content, "Keep **Markdown**.");
        assert_eq!(request.tags, Some(vec!["work".into()]));
        let metadata = request.metadata.unwrap();
        assert_eq!(metadata["capture_source"], "manual");
        assert_eq!(metadata["tags"], "work");
        assert_eq!(metadata["memory_type"], "decision");
        assert_eq!(metadata["domain"], "project");
    }

    #[test]
    fn capture_title_skips_blank_opening_lines_without_changing_the_body() {
        let body = "\n   \n  A useful heading  \n\nKeep the trailing newline.\n";
        let request = super::build_quick_capture_ingest_request(
            super::QuickCaptureRequest {
                title: None,
                content: body.into(),
                tags: None,
                memory_type: None,
                domain: None,
            },
            super::quick_capture_source_id(),
        );
        assert_eq!(request.title, "A useful heading");
        assert_eq!(request.content, body);
    }

    #[test]
    fn capture_event_is_emitted_once_only_after_a_successful_write() {
        let mut events = Vec::new();
        let count = super::complete_quick_capture(
            Ok(wenlan_types::responses::IngestResponse {
                chunks_created: 2,
                document_id: "manual_saved".into(),
                space: None,
            }),
            "Saved title".into(),
            |event| events.push(event),
        )
        .unwrap();
        assert_eq!(count, 2);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].source, "memory");
        assert_eq!(events[0].source_id, "manual_saved");
        assert_eq!(events[0].summary, "Saved title");
        assert_eq!(events[0].chunks, 2);
        assert!(!events[0].processing);
        assert!(super::complete_quick_capture(
            Err("write failed".into()),
            "Failed".into(),
            |event| events.push(event)
        )
        .is_err());
        assert_eq!(
            events.len(),
            1,
            "failed writes must not refresh as successful captures"
        );
    }
}

#[cfg(test)]
mod quick_capture_tests {
    use super::*;

    #[test]
    fn quick_capture_builds_memory_classified_ingest_request() {
        let req = QuickCaptureRequest {
            title: Some("Atlas R61 launch decision".to_string()),
            content: "Atlas R61 launch decision body with enough length.".to_string(),
            tags: Some(vec!["launch".to_string(), "atlas".to_string()]),
            memory_type: Some("decision".to_string()),
            domain: Some("work".to_string()),
        };
        let source_id = "manual_1789970419".to_string();
        let built = build_quick_capture_ingest_request(req, source_id.clone());

        assert_eq!(built.source, "memory");
        assert_eq!(built.source_id, source_id);
        assert!(built.source_id.starts_with("manual_"));
        assert_eq!(built.title, "Atlas R61 launch decision");
        assert_eq!(
            built.content,
            "Atlas R61 launch decision body with enough length."
        );
        assert_eq!(
            built.tags,
            Some(vec!["launch".to_string(), "atlas".to_string()])
        );
        let metadata = built.metadata.expect("metadata is always set");
        assert_eq!(
            metadata.get("tags").map(String::as_str),
            Some("launch,atlas")
        );
        assert_eq!(
            metadata.get("memory_type").map(String::as_str),
            Some("decision")
        );
        assert_eq!(metadata.get("domain").map(String::as_str), Some("work"));
        assert_eq!(built.url, None);
    }

    #[test]
    fn quick_capture_derives_title_from_first_line() {
        let req = QuickCaptureRequest {
            title: None,
            content: "First line title\nSecond line body here.".to_string(),
            tags: None,
            memory_type: None,
            domain: None,
        };
        let built = build_quick_capture_ingest_request(req, "manual_1".to_string());
        assert_eq!(built.source, "memory");
        assert_eq!(built.source_id, "manual_1");
        assert_eq!(built.title, "First line title");
        assert_eq!(built.content, "First line title\nSecond line body here.");
    }
}

// A Tauri command takes its arguments flat and by name, so the three
// chunk fields cannot be folded into a struct without changing what
// the frontend passes to `invoke`.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn import_memories_cmd(
    state: tauri::State<'_, State>,
    app_handle: tauri::AppHandle,
    source: String,
    content: String,
    _label: Option<String>,
    batch_id: Option<String>,
    chunk_index: Option<u32>,
    chunk_total: Option<u32>,
) -> Result<responses::ImportMemoriesResponse, String> {
    let client = daemon_client(&state).await;
    let req = requests::ImportMemoriesRequest {
        source,
        content,
        label: _label,
        space: Default::default(),
        batch_id,
        chunk_index,
        chunk_total,
    };
    let result: responses::ImportMemoriesResponse =
        client.post_json("/api/import/memories", &req).await?;

    // Emit event for UI refresh
    use tauri::Emitter;
    let _ = app_handle.emit("import-complete", &result);

    Ok(result)
}

#[tauri::command]
pub async fn import_batch_status_cmd(
    state: tauri::State<'_, State>,
    batch_id: String,
) -> Result<wenlan_types::import::ImportBatchStatus, String> {
    let client = daemon_client(&state).await;
    client
        .get_json(&format!(
            "/api/import/batches/{}/status",
            percent_encode_path_segment(&batch_id)
        ))
        .await
}

#[tauri::command]
pub async fn active_import_batches_cmd(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::import::ActiveImportBatchesResponse, String> {
    let client = daemon_client(&state).await;
    client.get_json("/api/import/batches/active").await
}

#[tauri::command]
pub async fn import_chat_export(
    state: tauri::State<'_, State>,
    path: String,
) -> Result<wenlan_types::import::ImportChatExportResponse, String> {
    let client = daemon_client(&state).await;
    let result = client.import_chat_export(&path).await;
    // A dropped file was copied for this import only (`save_temp_file`). The
    // daemon has read it by now, whether the import worked or not; a retry
    // makes a new copy.
    let copy = std::path::Path::new(&path);
    if copy.parent() == Some(chat_import_temp_dir().as_path()) {
        if let Err(e) = std::fs::remove_file(copy) {
            log::warn!("[chat_import] temporary copy not removed: {e}");
        }
    }
    result
}

/// Where a chat export dropped onto the window is copied for its import.
fn chat_import_temp_dir() -> std::path::PathBuf {
    std::env::temp_dir().join("origin-chat-import")
}

#[tauri::command]
pub async fn list_pending_imports(
    state: tauri::State<'_, State>,
) -> Result<Vec<wenlan_types::import::PendingImport>, String> {
    let client = daemon_client(&state).await;
    client.list_pending_imports().await
}

// ── Onboarding milestones ───────────────────────────────────────────

#[tauri::command]
pub async fn list_onboarding_milestones(
    state: tauri::State<'_, State>,
) -> Result<Vec<wenlan_types::onboarding::MilestoneRecord>, String> {
    // Snapshot the client out of the guard so we never hold the RwLock across
    // the HTTP .await — holding it would block all writers for the duration
    // of the request. `WenlanClient` is `Clone` and cheap to clone.
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.list_onboarding_milestones().await
}

#[tauri::command]
pub async fn acknowledge_onboarding_milestone(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<(), String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.acknowledge_onboarding_milestone(&id).await
}

#[tauri::command]
pub async fn reset_onboarding_milestones(state: tauri::State<'_, State>) -> Result<(), String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.reset_onboarding_milestones().await
}

#[tauri::command]
pub async fn save_temp_file(bytes: Vec<u8>, filename: String) -> Result<String, String> {
    let dir = chat_import_temp_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("mkdir temp: {e}"))?;
    let safe: String = filename
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '.' || *c == '-' || *c == '_')
        .collect();
    // Prevent path traversal: ".." passes the char filter since "." is allowed.
    // Also reject empty filenames (e.g., input was all slashes).
    if safe.is_empty() || safe == "." || safe == ".." {
        return Err("Invalid filename".to_string());
    }
    // Add UUID prefix to prevent overwrites between concurrent imports.
    let unique_name = format!("{}_{}", uuid::Uuid::new_v4(), safe);
    let path = dir.join(&unique_name);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes))
        .map_err(|e| {
            let _ = std::fs::remove_file(&path);
            format!("write temp: {e}")
        })?;
    Ok(path.to_string_lossy().into_owned())
}

// ── Knowledge graph / entities ────────────────────────────────────────

#[tauri::command]
pub async fn create_entity_cmd(
    state: tauri::State<'_, State>,
    name: String,
    entity_type: String,
    domain: Option<String>,
) -> Result<String, String> {
    let client = daemon_client(&state).await;
    let req = requests::CreateEntityRequest {
        name,
        entity_type,
        space: domain.into(),
        source_agent: None,
        confidence: None,
    };
    let resp: responses::CreateEntityResponse =
        client.post_json("/api/memory/entities", &req).await?;
    Ok(resp.id)
}

#[tauri::command]
pub async fn list_entities_cmd(
    state: tauri::State<'_, State>,
    entity_type: Option<String>,
    domain: Option<String>,
) -> Result<Vec<Entity>, String> {
    let client = daemon_client(&state).await;
    let req = requests::ListEntitiesRequest {
        entity_type,
        space: domain,
        ..Default::default()
    };
    let resp: responses::ListEntitiesResponse =
        client.post_json("/api/memory/entities/list", &req).await?;
    Ok(resp.entities)
}

/// The Entities view's reader (#708): all three lifecycle states, filtered and
/// paged, with the unpaged match count so the view can say how many more there
/// are. `list_entities_cmd` above stays as it is, because it feeds the Wiki,
/// which only ever wants live entities.
#[tauri::command]
pub async fn query_entities_cmd(
    state: tauri::State<'_, State>,
    filter: requests::ListEntitiesRequest,
) -> Result<responses::ListEntitiesResponse, String> {
    let client = daemon_client(&state).await;
    client
        .post_json("/api/memory/entities/query", &filter)
        .await
}

/// Bulk archive (#708). The selection is either explicit ids or the same
/// filter the view is showing, so "archive everything I am looking at" does not
/// have to round-trip every id first. `dry_run` previews the count.
#[tauri::command]
pub async fn archive_entities_cmd(
    state: tauri::State<'_, State>,
    req: requests::ArchiveEntitiesRequest,
) -> Result<responses::EntityBulkResponse, String> {
    let client = daemon_client(&state).await;
    client.post_json("/api/memory/entities/archive", &req).await
}

/// The exact inverse of `archive_entities_cmd`, so an archive taken by mistake
/// is one action to undo.
#[tauri::command]
pub async fn restore_entities_cmd(
    state: tauri::State<'_, State>,
    req: requests::RestoreEntitiesRequest,
) -> Result<responses::EntityBulkResponse, String> {
    let client = daemon_client(&state).await;
    client.post_json("/api/memory/entities/restore", &req).await
}

#[tauri::command]
pub async fn search_entities_cmd(
    state: tauri::State<'_, State>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<EntitySearchResult>, String> {
    let client = daemon_client(&state).await;
    let req = requests::SearchEntitiesRequest {
        query,
        limit: limit.unwrap_or(20),
    };
    let resp: responses::SearchEntitiesResponse = client
        .post_json("/api/memory/entities/search", &req)
        .await?;
    Ok(resp.results)
}

#[tauri::command]
pub async fn get_entity_detail_cmd(
    state: tauri::State<'_, State>,
    entity_id: String,
) -> Result<EntityDetail, String> {
    let client = daemon_client(&state).await;
    client
        .get_json(&format!(
            "/api/memory/entities/{}",
            percent_encode_path_segment(&entity_id)
        ))
        .await
}

/// One bulk read of the whole knowledge graph for the current space scope.
///
/// The Graph view used to fan out one `get_entity_detail_cmd` per entity and
/// could only afford the first 20, which drew every other connected entity as
/// an isolate. This returns entities, relations, memory nodes and memory links
/// in a single typed response.
#[tauri::command]
pub async fn get_knowledge_graph_cmd(
    state: tauri::State<'_, State>,
) -> Result<KnowledgeGraphResponse, String> {
    let client = daemon_client(&state).await;
    client.get_json("/api/memory/graph").await
}

#[tauri::command]
pub async fn update_observation_cmd(
    state: tauri::State<'_, State>,
    observation_id: String,
    content: String,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let req = requests::UpdateObservationRequest { content };
    let _resp: responses::SuccessResponse = client
        .put_json(
            &format!(
                "/api/memory/observations/{}",
                percent_encode_path_segment(&observation_id)
            ),
            &req,
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn delete_observation_cmd(
    state: tauri::State<'_, State>,
    observation_id: String,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let _resp: responses::SuccessResponse = client
        .delete_path_as_person(&format!(
            "/api/memory/observations/{}",
            percent_encode_path_segment(&observation_id)
        ))
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn delete_entity_cmd(
    state: tauri::State<'_, State>,
    entity_id: String,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let _resp: responses::SuccessResponse = client
        .delete_path_as_person(&format!(
            "/api/memory/entities/{}/delete",
            percent_encode_path_segment(&entity_id)
        ))
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn confirm_entity_cmd(
    state: tauri::State<'_, State>,
    entity_id: String,
    confirmed: bool,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let req = requests::ConfirmEntityRequest { confirmed };
    let _resp: responses::SuccessResponse = client
        .put_json(
            &format!(
                "/api/memory/entities/{}/confirm",
                percent_encode_path_segment(&entity_id)
            ),
            &req,
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn change_entity_type_cmd(
    state: tauri::State<'_, State>,
    entity_id: String,
    entity_type: String,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let req = requests::ChangeEntityTypeRequest { entity_type };
    let _resp: responses::SuccessResponse = client
        .put_json(
            &format!(
                "/api/memory/entities/{}/type",
                percent_encode_path_segment(&entity_id)
            ),
            &req,
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn confirm_observation_cmd(
    state: tauri::State<'_, State>,
    observation_id: String,
    confirmed: bool,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let req = requests::ConfirmObservationRequest { confirmed };
    let _resp: responses::SuccessResponse = client
        .put_json(
            &format!(
                "/api/memory/observations/{}/confirm",
                percent_encode_path_segment(&observation_id)
            ),
            &req,
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn add_observation_cmd(
    state: tauri::State<'_, State>,
    entity_id: String,
    content: String,
    source_agent: Option<String>,
    confidence: Option<f32>,
) -> Result<String, String> {
    let client = daemon_client(&state).await;
    let req = requests::AddObservationRequest {
        entity_id,
        content,
        source_agent,
        confidence,
    };
    let resp: responses::AddObservationResponse =
        client.post_json("/api/memory/observations", &req).await?;
    Ok(resp.id)
}

// ── Profile & agents ──────────────────────────────────────────────────

#[tauri::command]
pub async fn get_profile(state: tauri::State<'_, State>) -> Result<Option<Profile>, String> {
    let client = daemon_client(&state).await;
    match client
        .get_json::<responses::ProfileResponse>("/api/profile")
        .await
    {
        Ok(resp) => Ok(Some(Profile {
            id: resp.id,
            name: resp.name,
            display_name: resp.display_name,
            email: resp.email,
            bio: resp.bio,
            avatar_path: resolve_profile_avatar_path(resp.avatar_path),
            created_at: resp.created_at,
            updated_at: resp.updated_at,
        })),
        Err(_) => Ok(None),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn update_profile(
    state: tauri::State<'_, State>,
    _id: String,
    name: Option<String>,
    display_name: Option<String>,
    email: Option<String>,
    bio: Option<String>,
    avatar_path: Option<String>,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let req = requests::UpdateProfileRequest {
        name,
        display_name,
        email,
        bio,
        avatar_path,
    };
    let _resp: responses::ProfileResponse = client.put_json("/api/profile", &req).await?;
    Ok(())
}

#[tauri::command]
pub async fn list_agents(state: tauri::State<'_, State>) -> Result<Vec<AgentConnection>, String> {
    let client = daemon_client(&state).await;
    let agents: Vec<responses::AgentResponse> = client.get_json("/api/agents").await?;
    Ok(agents
        .into_iter()
        .map(|a| AgentConnection {
            id: a.id,
            name: a.name,
            display_name: a.display_name,
            agent_type: a.agent_type,
            description: a.description,
            enabled: a.enabled,
            trust_level: a.trust_level,
            last_seen_at: a.last_seen_at,
            memory_count: a.memory_count,
            created_at: a.created_at,
            updated_at: a.updated_at,
        })
        .collect())
}

#[tauri::command]
pub async fn get_agent(
    state: tauri::State<'_, State>,
    name: String,
) -> Result<Option<AgentConnection>, String> {
    let client = daemon_client(&state).await;
    match client
        .get_json::<responses::AgentResponse>(&format!(
            "/api/agents/{}",
            percent_encode_path_segment(&name)
        ))
        .await
    {
        Ok(a) => Ok(Some(AgentConnection {
            id: a.id,
            name: a.name,
            display_name: a.display_name,
            agent_type: a.agent_type,
            description: a.description,
            enabled: a.enabled,
            trust_level: a.trust_level,
            last_seen_at: a.last_seen_at,
            memory_count: a.memory_count,
            created_at: a.created_at,
            updated_at: a.updated_at,
        })),
        Err(_) => Ok(None),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn update_agent(
    state: tauri::State<'_, State>,
    name: String,
    agent_type: Option<String>,
    description: Option<String>,
    enabled: Option<bool>,
    trust_level: Option<String>,
    display_name: Option<String>,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let req = requests::UpdateAgentRequest {
        agent_type,
        description,
        enabled,
        trust_level,
        display_name,
    };
    let _resp = update_agent_response(&client, &name, &req).await?;
    Ok(())
}

/// Turning a tool on or off and renaming it are the person's alone.
async fn update_agent_response(
    client: &crate::api::WenlanClient,
    name: &str,
    req: &requests::UpdateAgentRequest,
) -> Result<responses::AgentResponse, String> {
    client
        .put_json_as_person(
            &format!("/api/agents/{}", percent_encode_path_segment(name)),
            req,
        )
        .await
}

#[derive(Debug, Deserialize)]
struct DeleteAgentResponse {
    deleted: String,
}

async fn delete_agent_response(
    client: &crate::api::WenlanClient,
    name: &str,
) -> Result<DeleteAgentResponse, String> {
    client
        .delete_path_as_person(&format!(
            "/api/agents/{}",
            percent_encode_path_segment(name)
        ))
        .await
}

#[tauri::command]
pub async fn delete_agent(state: tauri::State<'_, State>, name: String) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let DeleteAgentResponse { deleted: _deleted } = delete_agent_response(&client, &name).await?;
    Ok(())
}

// ── Avatar commands ───────────────────────────────────────────────────

fn avatar_storage_dir() -> PathBuf {
    crate::identity_paths::app_data_dir().join("avatars")
}

fn legacy_avatar_storage_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(custom) = std::env::var_os("ORIGIN_DATA_DIR") {
        dirs.push(PathBuf::from(custom).join("avatars"));
    }
    dirs.push(crate::identity_paths::legacy_app_data_dir().join("avatars"));
    dirs
}

fn resolve_profile_avatar_path(avatar_path: Option<String>) -> Option<String> {
    let avatar_path = avatar_path?;
    if avatar_path.is_empty() {
        return None;
    }

    let path = PathBuf::from(&avatar_path);
    if path.exists() {
        return Some(avatar_path);
    }

    let parent = path.parent()?;
    if !legacy_avatar_storage_dirs()
        .iter()
        .any(|legacy_dir| legacy_dir == parent)
    {
        return None;
    }

    let filename = path.file_name()?;
    let migrated = avatar_storage_dir().join(filename);
    if migrated.exists() {
        return Some(migrated.to_string_lossy().to_string());
    }

    None
}

#[tauri::command]
pub async fn set_avatar(
    state: tauri::State<'_, State>,
    source_path: String,
) -> Result<String, String> {
    let source = std::path::Path::new(&source_path);
    if !source.exists() {
        return Err(format!("Source file not found: {}", source_path));
    }

    let ext = source.extension().and_then(|e| e.to_str()).unwrap_or("png");

    let avatars_dir = avatar_storage_dir();
    std::fs::create_dir_all(&avatars_dir)
        .map_err(|e| format!("Failed to create avatars directory: {}", e))?;

    let filename = format!("{}.{}", uuid::Uuid::new_v4(), ext);
    let dest = avatars_dir.join(&filename);

    std::fs::copy(source, &dest).map_err(|e| format!("Failed to copy avatar file: {}", e))?;

    let dest_str = dest.to_string_lossy().to_string();

    // Update profile via daemon
    let client = daemon_client(&state).await;
    let req = requests::UpdateProfileRequest {
        name: None,
        display_name: None,
        email: None,
        bio: None,
        avatar_path: Some(dest_str.clone()),
    };
    let _resp: responses::ProfileResponse = client.put_json("/api/profile", &req).await?;

    Ok(dest_str)
}

#[tauri::command]
pub async fn get_avatar_data_url(state: tauri::State<'_, State>) -> Result<Option<String>, String> {
    let client = daemon_client(&state).await;
    let profile = match client
        .get_json::<responses::ProfileResponse>("/api/profile")
        .await
    {
        Ok(p) => p,
        Err(_) => return Ok(None),
    };
    let Some(avatar_path) = resolve_profile_avatar_path(profile.avatar_path) else {
        return Ok(None);
    };

    let path = std::path::Path::new(&avatar_path);
    if !path.exists() {
        return Ok(None);
    }

    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("png");
    let mime = match ext {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => "image/png",
    };

    let bytes = std::fs::read(path).map_err(|e| format!("Failed to read avatar: {}", e))?;
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(Some(format!("data:{};base64,{}", mime, b64)))
}

#[tauri::command]
pub async fn remove_avatar(state: tauri::State<'_, State>) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let profile = match client
        .get_json::<responses::ProfileResponse>("/api/profile")
        .await
    {
        Ok(p) => p,
        Err(_) => return Ok(()),
    };

    if let Some(avatar_path) = resolve_profile_avatar_path(profile.avatar_path) {
        let _ = std::fs::remove_file(avatar_path);
    }

    let req = requests::UpdateProfileRequest {
        name: None,
        display_name: None,
        email: None,
        bio: None,
        avatar_path: Some(String::new()),
    };
    let _resp: responses::ProfileResponse = client.put_json("/api/profile", &req).await?;
    Ok(())
}

// ── Pin/unpin ─────────────────────────────────────────────────────────

#[tauri::command]
pub async fn pin_memory(state: tauri::State<'_, State>, source_id: String) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let _resp: responses::SuccessResponse = client
        .post_empty(&format!(
            "/api/memory/{}/pin",
            percent_encode_path_segment(&source_id)
        ))
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn unpin_memory(state: tauri::State<'_, State>, source_id: String) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let _resp: responses::SuccessResponse = client
        .post_empty(&format!(
            "/api/memory/{}/unpin",
            percent_encode_path_segment(&source_id)
        ))
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn list_pinned_memories(
    state: tauri::State<'_, State>,
) -> Result<Vec<MemoryItem>, String> {
    let client = daemon_client(&state).await;
    let resp: responses::PinnedMemoriesResponse = client.get_json("/api/memory/pinned").await?;
    Ok(resp.memories)
}

// ── Pending revisions ─────────────────────────────────────────────────

#[tauri::command]
pub async fn accept_pending_revision(
    state: tauri::State<'_, State>,
    source_id: String,
    edit: Option<wenlan_types::requests::RevisionAcceptEditRequest>,
) -> Result<responses::RevisionAcceptResponse, String> {
    let client = daemon_client(&state).await;
    let path = format!(
        "/api/memory/revision/{}/accept",
        percent_encode_path_segment(&source_id)
    );
    match edit {
        Some(edit) => client.post_json_as_person(&path, &edit).await,
        None => client.post_empty_as_person(&path).await,
    }
}

#[tauri::command]
pub async fn dismiss_pending_revision(
    state: tauri::State<'_, State>,
    source_id: String,
) -> Result<responses::RevisionDismissResponse, String> {
    let client = daemon_client(&state).await;
    client
        .post_empty_as_person(&format!(
            "/api/memory/revision/{}/dismiss",
            percent_encode_path_segment(&source_id)
        ))
        .await
}

// ── Contradiction flags ────────────────────────────────────────────────

#[tauri::command]
pub async fn dismiss_contradiction(
    state: tauri::State<'_, State>,
    source_id: String,
) -> Result<responses::ContradictionDismissResponse, String> {
    let client = daemon_client(&state).await;
    client
        .post_empty_as_person(&format!(
            "/api/memory/contradiction/{}/dismiss",
            percent_encode_path_segment(&source_id)
        ))
        .await
}

// ── Refinery queue ──────────────────────────────────────────────────────

#[tauri::command]
pub async fn list_refinements(
    state: tauri::State<'_, State>,
    limit: Option<usize>,
    include_found: Option<bool>,
) -> Result<responses::ListRefinementsResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client
        .list_refinements(limit, include_found.unwrap_or(false))
        .await
}

#[tauri::command]
pub async fn accept_refinement(
    state: tauri::State<'_, State>,
    id: String,
    space: Option<String>,
) -> Result<responses::AcceptRefinementResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.accept_refinement(&id, space.as_deref()).await
}

#[tauri::command]
pub async fn reject_refinement(
    state: tauri::State<'_, State>,
    id: String,
    space: Option<String>,
) -> Result<responses::RejectRefinementResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.reject_refinement(&id, space.as_deref()).await
}

#[tauri::command]
pub async fn get_pending_revision(
    state: tauri::State<'_, State>,
    source_id: String,
) -> Result<Option<PendingRevision>, String> {
    let client = daemon_client(&state).await;
    let revision: Option<PendingRevision> = client
        .get_json(&format!(
            "/api/memory/pending-revision/{}",
            percent_encode_path_segment(&source_id)
        ))
        .await?;
    Ok(revision)
}

#[tauri::command]
pub async fn list_pending_revisions(
    state: tauri::State<'_, State>,
    limit: Option<usize>,
) -> Result<Vec<responses::PendingRevisionItem>, String> {
    let client = daemon_client(&state).await;
    let path = match limit {
        Some(limit) => format!("/api/memory/pending-revisions?limit={limit}"),
        None => "/api/memory/pending-revisions".to_string(),
    };
    client.get_json(&path).await
}

// ── Briefing / narrative ──────────────────────────────────────────────

#[tauri::command]
pub async fn get_briefing(state: tauri::State<'_, State>) -> Result<BriefingResponse, String> {
    let client = daemon_client(&state).await;
    let resp: BriefingResponse = client.get_json("/api/briefing").await?;
    Ok(resp)
}

#[tauri::command]
pub async fn get_pending_contradictions(
    _state: tauri::State<'_, State>,
) -> Result<Vec<ContradictionItem>, String> {
    Ok(vec![])
}

#[tauri::command]
pub async fn get_profile_narrative(
    state: tauri::State<'_, State>,
) -> Result<NarrativeResponse, String> {
    let client = daemon_client(&state).await;
    let resp: NarrativeResponse = client.get_json("/api/profile/narrative").await?;
    Ok(resp)
}

#[tauri::command]
pub async fn regenerate_narrative(
    state: tauri::State<'_, State>,
) -> Result<NarrativeResponse, String> {
    let client = daemon_client(&state).await;
    let resp: NarrativeResponse = client
        .post_empty("/api/profile/narrative/regenerate")
        .await?;
    Ok(resp)
}

// ── Agent activity ────────────────────────────────────────────────────

#[tauri::command]
pub async fn list_agent_activity(
    state: tauri::State<'_, State>,
    limit: Option<usize>,
    agent_name: Option<String>,
    since: Option<i64>,
    changes_only: Option<bool>,
    reads_only: Option<bool>,
    spaces: Option<Vec<String>>,
) -> Result<Vec<AgentActivityRow>, String> {
    let client = daemon_client(&state).await;
    let mut path = format!("/api/activities?limit={}", limit.unwrap_or(50));
    // Only these Spaces' events; an empty list lists none.
    let asked_spaces = spaces.is_some();
    if let Some(spaces) = spaces {
        let names: Vec<String> = spaces
            .iter()
            .map(|space| percent_encode_path_segment(space))
            .collect();
        path.push_str(&format!("&spaces={}", names.join(",")));
    }
    if changes_only == Some(true) {
        path.push_str("&changes_only=true");
    }
    if reads_only == Some(true) {
        path.push_str("&reads_only=true");
    }
    if let Some(name) = agent_name {
        path.push_str(&format!(
            "&agent_name={}",
            percent_encode_path_segment(&name)
        ));
    }
    if let Some(since_val) = since {
        path.push_str(&format!("&since={}", since_val));
    }
    let resp: responses::ActivityResponse = client.get_json(&path).await?;
    // An older daemon ignores `spaces` and lists the whole library: show none.
    if asked_spaces && resp.spaces.is_none() {
        return Ok(Vec::new());
    }
    Ok(resp.activities)
}

// ── Spaces ────────────────────────────────────────────────────────────

// ── Sharing a Space or a page with people ────────────────────────────

/// Everything this Wenlan shares with people, with member names and the
/// last sync pass of each.
#[tauri::command]
pub async fn list_shares(
    state: tauri::State<'_, State>,
) -> Result<shared_space::SharedListResponse, String> {
    let client = daemon_client(&state).await;
    client.get_json("/api/shared").await
}

/// Shares a Space through `folder` (or syncs it now when it is shared).
/// The name the others see is the profile's display name.
#[tauri::command]
pub async fn share_space(
    state: tauri::State<'_, State>,
    space: String,
    folder: String,
) -> Result<shared_space::SharedSyncCounts, String> {
    let client = daemon_client(&state).await;
    let request = shared_space::SharedSyncRequest {
        bring_together: None,
        folder,
        member_name: None,
        host: None,
        member_id: None,
    };
    client
        .post_json(
            &format!(
                "/api/spaces/{}/shared/sync",
                percent_encode_path_segment(&space)
            ),
            &request,
        )
        .await
}

/// Shares one page through `folder`, or joins the page a folder shares.
#[tauri::command]
pub async fn share_page(
    state: tauri::State<'_, State>,
    id: String,
    folder: String,
) -> Result<shared_space::SharedSyncCounts, String> {
    let client = daemon_client(&state).await;
    let request = shared_space::SharedSyncRequest {
        bring_together: None,
        folder,
        member_name: None,
        host: None,
        member_id: None,
    };
    client
        .post_json(
            &format!(
                "/api/pages/{}/shared/sync",
                percent_encode_path_segment(&id)
            ),
            &request,
        )
        .await
}

/// Stops sharing a Space from here; pages and the folder stay.
#[tauri::command]
pub async fn stop_sharing_space(
    state: tauri::State<'_, State>,
    space: String,
) -> Result<responses::SuccessResponse, String> {
    let client = daemon_client(&state).await;
    client
        .delete_path_as_person(&format!(
            "/api/spaces/{}/shared",
            percent_encode_path_segment(&space)
        ))
        .await
}

/// Stops sharing one page from here; the page and the folder stay.
#[tauri::command]
pub async fn stop_sharing_page(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<responses::SuccessResponse, String> {
    let client = daemon_client(&state).await;
    client
        .delete_path(&format!(
            "/api/pages/{}/shared",
            percent_encode_path_segment(&id)
        ))
        .await
}

/// Syncs the whole library with `folder`, between this person's own
/// computers. `member_id` joins a library the folder already holds as that
/// member (this person's other computer); left out, the folder is made.
#[tauri::command]
pub async fn share_library(
    state: tauri::State<'_, State>,
    folder: String,
    member_id: Option<String>,
    bring_together: Option<String>,
) -> Result<shared_space::SharedSyncCounts, String> {
    let client = daemon_client(&state).await;
    let request = shared_space::SharedSyncRequest {
        bring_together,
        folder,
        member_name: None,
        host: None,
        member_id,
    };
    client
        .post_json_as_person("/api/library/shared/sync", &request)
        .await
}

/// Stops syncing the library from here; pages and the folder stay.
#[tauri::command]
pub async fn stop_sharing_library(
    state: tauri::State<'_, State>,
) -> Result<responses::SuccessResponse, String> {
    let client = daemon_client(&state).await;
    client.delete_path_as_person("/api/library/shared").await
}

/// Makes one of the library's computers the main one.
#[tauri::command]
pub async fn set_library_main_device(
    state: tauri::State<'_, State>,
    device_id: String,
) -> Result<shared_space::SharedSyncStatus, String> {
    let client = daemon_client(&state).await;
    client
        .post_json(
            "/api/library/shared/main",
            &shared_space::SetMainDeviceRequest { device_id },
        )
        .await
}

/// The folder syncing goes to when the person turns it on: this
/// computer's Google Drive (or iCloud Drive), found by itself.
#[derive(serde::Serialize)]
pub struct SuggestedLibraryFolder {
    pub folder: Option<String>,
    /// `google_drive` or `icloud`.
    pub cloud: Option<&'static str>,
}

#[tauri::command]
pub async fn suggest_library_folder() -> Result<SuggestedLibraryFolder, String> {
    use wenlan_core::shared_space::library::{suggested_folder_here, CloudDrive};
    let found = tokio::task::spawn_blocking(suggested_folder_here)
        .await
        .map_err(|error| error.to_string())?;
    Ok(match found {
        Some((cloud, folder)) => SuggestedLibraryFolder {
            folder: Some(folder.to_string_lossy().into_owned()),
            cloud: Some(match cloud {
                CloudDrive::GoogleDrive => "google_drive",
                CloudDrive::ICloud => "icloud",
            }),
        },
        None => SuggestedLibraryFolder {
            folder: None,
            cloud: None,
        },
    })
}

/// What a folder shares, before joining it.
#[tauri::command]
pub async fn look_in_shared_folder(
    state: tauri::State<'_, State>,
    folder: String,
) -> Result<shared_space::SharedFolderResponse, String> {
    let client = daemon_client(&state).await;
    client
        .post_json_as_person(
            "/api/shared/folder",
            &shared_space::SharedFolderRequest { folder },
        )
        .await
}

// ── Team server ───────────────────────────────────────────────────────

/// The team server's people and hosted Spaces, and whether it listens.
#[tauri::command]
pub async fn team_status(state: tauri::State<'_, State>) -> Result<team::TeamStatus, String> {
    let client = daemon_client(&state).await;
    client.get_json("/api/team").await
}

/// The teams this computer has joined, including memberships with no legacy
/// shared Space.
#[tauri::command]
pub async fn team_memberships(
    state: tauri::State<'_, State>,
) -> Result<Vec<team::TeamMembershipInfo>, String> {
    let client = daemon_client(&state).await;
    client.get_json("/api/team/membership").await
}

/// Names the team; every member sees the name.
#[tauri::command]
pub async fn team_rename(
    state: tauri::State<'_, State>,
    name: String,
) -> Result<team::TeamInfo, String> {
    let client = daemon_client(&state).await;
    client
        .put_json_as_person("/api/team", &team::TeamRenameRequest { name })
        .await
}

/// Adds a person; the answer holds their one-time join code.
#[tauri::command]
pub async fn team_add_member(
    state: tauri::State<'_, State>,
    name: String,
    spaces: Vec<team::TeamSpaceAccess>,
    url: Option<String>,
) -> Result<team::TeamMemberKey, String> {
    let client = daemon_client(&state).await;
    client
        .post_json_as_person(
            "/api/team/members",
            &team::TeamAddMemberRequest { name, spaces, url },
        )
        .await
}

/// Renames a person or changes the Spaces they use.
#[tauri::command]
pub async fn team_update_member(
    state: tauri::State<'_, State>,
    id: String,
    name: Option<String>,
    spaces: Option<Vec<team::TeamSpaceAccess>>,
) -> Result<team::TeamMember, String> {
    let client = daemon_client(&state).await;
    client
        .put_json_as_person(
            &format!("/api/team/members/{}", percent_encode_path_segment(&id)),
            &team::TeamUpdateMemberRequest {
                name,
                spaces,
                only_these: false,
            },
        )
        .await
}

/// Makes a person an admin of the team, or an ordinary member again.
#[tauri::command]
pub async fn team_set_admin(
    state: tauri::State<'_, State>,
    id: String,
    admin: bool,
) -> Result<team::TeamMember, String> {
    let client = daemon_client(&state).await;
    client
        .put_json_as_person(
            &format!(
                "/api/team/members/{}/admin",
                percent_encode_path_segment(&id)
            ),
            &team::TeamAdminRequest { admin },
        )
        .await
}

/// Removes a person: their key stops working at once.
#[tauri::command]
pub async fn team_remove_member(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<team::TeamMember, String> {
    let client = daemon_client(&state).await;
    client
        .delete_path_as_person(&format!(
            "/api/team/members/{}",
            percent_encode_path_segment(&id)
        ))
        .await
}

/// Gives a person a new key (and join code when `url` is given).
#[tauri::command]
pub async fn team_new_member_key(
    state: tauri::State<'_, State>,
    id: String,
    url: Option<String>,
) -> Result<team::TeamMemberKey, String> {
    let client = daemon_client(&state).await;
    let mut path = format!("/api/team/members/{}/key", percent_encode_path_segment(&id));
    if let Some(url) = url.filter(|u| !u.trim().is_empty()) {
        path.push_str(&format!("?url={}", percent_encode_path_segment(&url)));
    }
    client.post_empty_as_person(&path).await
}

/// Invites a person to sign in with their own Google or GitHub account; the
/// answer holds their one-time invite link.
#[tauri::command]
pub async fn team_invite(
    state: tauri::State<'_, State>,
    name: String,
    email: Option<String>,
    spaces: Vec<team::TeamSpaceAccess>,
) -> Result<team::TeamInviteLink, String> {
    let client = daemon_client(&state).await;
    client
        .post_json_as_person(
            "/api/team/invites",
            &team::TeamInviteRequest {
                name,
                email,
                spaces,
            },
        )
        .await
}

/// A new sign-in invite link for a person; the old one stops working.
#[tauri::command]
pub async fn team_new_invite_link(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<team::TeamInviteLink, String> {
    let client = daemon_client(&state).await;
    client
        .post_empty_as_person(&format!(
            "/api/team/members/{}/invite",
            percent_encode_path_segment(&id)
        ))
        .await
}

/// Lets in the account waiting for the owner on a person's invite.
#[tauri::command]
pub async fn team_approve_member(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<team::TeamMember, String> {
    let client = daemon_client(&state).await;
    client
        .post_empty_as_person(&format!(
            "/api/team/members/{}/approve",
            percent_encode_path_segment(&id)
        ))
        .await
}

/// A person's account was taken over: every sign-in, AI tool key and linked
/// account ends, and a new key is made (in the answer, shown once).
#[tauri::command]
pub async fn team_member_compromised(
    state: tauri::State<'_, State>,
    id: String,
    url: Option<String>,
) -> Result<team::TeamMemberKey, String> {
    let client = daemon_client(&state).await;
    let mut path = format!(
        "/api/team/members/{}/compromised",
        percent_encode_path_segment(&id)
    );
    if let Some(url) = url.filter(|u| !u.trim().is_empty()) {
        path.push_str(&format!("?url={}", percent_encode_path_segment(&url)));
    }
    client.post_empty_as_person(&path).await
}

/// A person's AI tools (their tool keys, never the keys), for the owner.
#[tauri::command]
pub async fn team_member_tools(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<Vec<team::TeamToolKey>, String> {
    let client = daemon_client(&state).await;
    client
        .get_json(&format!(
            "/api/team/members/{}/keys",
            percent_encode_path_segment(&id)
        ))
        .await
}

/// Removes one of a person's AI tools; it is refused at its next request.
/// Answers the tools left.
#[tauri::command]
pub async fn team_remove_member_tool(
    state: tauri::State<'_, State>,
    id: String,
    key: String,
) -> Result<Vec<team::TeamToolKey>, String> {
    let client = daemon_client(&state).await;
    client
        .delete_path_as_person(&format!(
            "/api/team/members/{}/keys/{}",
            percent_encode_path_segment(&id),
            percent_encode_path_segment(&key)
        ))
        .await
}

/// Hosts a local Space for the team.
#[tauri::command]
pub async fn team_host_space(
    state: tauri::State<'_, State>,
    space: String,
    everyone: Option<team::TeamEveryone>,
) -> Result<shared_space::SharedSyncCounts, String> {
    let client = daemon_client(&state).await;
    client
        .post_json_as_person(
            "/api/team/spaces",
            &team::TeamHostSpaceRequest {
                space,
                everyone,
                rename_to: None,
            },
        )
        .await
}

/// Reads every joined team's library for the member app. The daemon keeps the
/// member keys and proxies them only to their matching team servers.
#[tauri::command]
pub async fn team_joined_library(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::team_library::JoinedTeamLibraries, String> {
    daemon_client(&state).await.team_joined_library().await
}

/// Reads one joined team page, including its server-filtered sources.
#[tauri::command]
pub async fn team_joined_page(
    state: tauri::State<'_, State>,
    team_id: String,
    page_id: String,
) -> Result<wenlan_types::team_library::JoinedTeamPage, String> {
    daemon_client(&state)
        .await
        .team_joined_page(&team_id, &page_id)
        .await
}

/// Builds the personal publication draft on the daemon, shared with the CLI.
#[tauri::command]
pub async fn team_library_draft(
    state: tauri::State<'_, State>,
    kind: wenlan_types::team_library::TeamItemKind,
    id: String,
) -> Result<wenlan_types::team_library::TeamDraft, String> {
    daemon_client(&state)
        .await
        .team_library_draft(kind, &id)
        .await
}

/// Where the person sent one personal page or memory on the team this
/// computer hosts. Person-only like the other team-library reads.
#[tauri::command]
pub async fn team_library_sent(
    state: tauri::State<'_, State>,
    kind: wenlan_types::team_library::TeamItemKind,
    id: String,
) -> Result<wenlan_types::team_library::TeamSent, String> {
    daemon_client(&state)
        .await
        .team_library_sent(kind, &id)
        .await
}

#[tauri::command]
pub async fn team_rules_shared(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::team::TeamRulesShared, String> {
    daemon_client(&state).await.team_rules_shared().await
}

/// The team Rules this computer received, on a teammate's computer.
#[tauri::command]
pub async fn team_rules_received(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::team::TeamRulesReceived, String> {
    daemon_client(&state).await.team_rules_received().await
}

/// Keeps one team's Everywhere rules in this computer's AI tools, or out.
#[tauri::command]
pub async fn team_rules_everywhere(
    state: tauri::State<'_, State>,
    team: String,
    on: bool,
) -> Result<wenlan_types::team::TeamRulesEverywhereAnswer, String> {
    daemon_client(&state)
        .await
        .team_rules_everywhere(&wenlan_types::team::TeamRulesEverywhereRequest {
            team: Some(team),
            on,
        })
        .await
}

/// The changes waiting on the team's Rules this computer hosts.
#[tauri::command]
pub async fn team_rules_proposals(
    state: tauri::State<'_, State>,
) -> Result<Vec<wenlan_types::team::TeamRulesHostProposal>, String> {
    daemon_client(&state).await.team_rules_proposals().await
}

/// Accepts or sets aside one waiting change, as the person.
#[tauri::command]
pub async fn team_rules_decide(
    state: tauri::State<'_, State>,
    id: String,
    accept: bool,
) -> Result<wenlan_types::team::TeamRulesHostDecision, String> {
    daemon_client(&state)
        .await
        .team_rules_decide(&id, accept)
        .await
}

#[tauri::command]
pub async fn team_rules_share(
    state: tauri::State<'_, State>,
    space: String,
    heading: String,
    head: Option<String>,
    text: String,
) -> Result<wenlan_types::team::TeamRulesHostDecision, String> {
    daemon_client(&state)
        .await
        .team_rules_share(
            "share",
            &wenlan_types::team::TeamRulesShareRequest {
                space,
                heading,
                head,
                text: Some(text),
            },
        )
        .await
}

#[tauri::command]
pub async fn team_rules_unshare(
    state: tauri::State<'_, State>,
    space: String,
    heading: String,
    head: Option<String>,
) -> Result<wenlan_types::team::TeamRulesHostDecision, String> {
    daemon_client(&state)
        .await
        .team_rules_share(
            "unshare",
            &wenlan_types::team::TeamRulesShareRequest {
                space,
                heading,
                head,
                text: None,
            },
        )
        .await
}

/// Locks one rule on a team's Rules, for safety or permissions, as the
/// person (UX-RULE-SHARE-8). `undo` is the lock the person saw: when it was
/// set, or empty for none.
#[tauri::command]
pub async fn team_rules_lock(
    state: tauri::State<'_, State>,
    space: String,
    heading: String,
    reason: wenlan_types::team::TeamLockReason,
    head: String,
    team: Option<String>,
    undo: String,
) -> Result<wenlan_types::team::TeamRuleLockAnswer, String> {
    daemon_client(&state)
        .await
        .team_rules_lock(&wenlan_types::team::TeamRuleLockRequest {
            team,
            space,
            heading,
            reason,
            head,
            undo,
        })
        .await
}

/// Takes the lock off one team rule, as the person; `undo` as for a lock.
/// `copies`: on the team's host, every copy the person saw of a rule the
/// team's list of locks holds more than once.
#[tauri::command]
pub async fn team_rules_unlock(
    state: tauri::State<'_, State>,
    space: String,
    heading: String,
    team: Option<String>,
    undo: String,
    copies: Vec<String>,
) -> Result<wenlan_types::team::TeamRuleLockAnswer, String> {
    daemon_client(&state)
        .await
        .team_rules_unlock(&wenlan_types::team::TeamRuleUnlockRequest {
            team,
            space,
            heading,
            undo,
            copies,
        })
        .await
}

/// The skills the owner shares with the team this computer hosts.
#[tauri::command]
pub async fn team_skills_shared(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::team::TeamSkillsShared, String> {
    daemon_client(&state).await.team_skills_shared().await
}

/// Accepts or sets aside a teammate's offered change to a shared skill, as
/// the person (UX-SKILL-SHARE-4).
#[tauri::command]
pub async fn team_skills_decide(
    state: tauri::State<'_, State>,
    id: String,
    accept: bool,
) -> Result<wenlan_types::team::TeamSkillOfferDecision, String> {
    daemon_client(&state)
        .await
        .team_skills_decide(&id, accept)
        .await
}

/// Shares one of the person's skills with the team, Everywhere or in one
/// team Space; again, it sends their current copy.
#[tauri::command]
pub async fn team_skills_share(
    state: tauri::State<'_, State>,
    name: String,
    space: String,
    replace: Option<bool>,
) -> Result<wenlan_types::team::TeamSkillShareAnswer, String> {
    daemon_client(&state)
        .await
        .team_skills_share(
            "share",
            &wenlan_types::team::TeamSkillShareRequest {
                name,
                space: Some(space),
                replace: replace.unwrap_or(false),
            },
        )
        .await
}

/// Stops sharing one skill with the team.
#[tauri::command]
pub async fn team_skills_unshare(
    state: tauri::State<'_, State>,
    name: String,
) -> Result<wenlan_types::team::TeamSkillShareAnswer, String> {
    daemon_client(&state)
        .await
        .team_skills_share(
            "unshare",
            &wenlan_types::team::TeamSkillShareRequest {
                name,
                space: None,
                replace: false,
            },
        )
        .await
}

/// Lists the team-library Spaces available to the person choosing a publish
/// destination. This is a read, but it remains person-only because the local
/// daemon must not expose the host library to an AI caller.
#[tauri::command]
pub async fn team_library_spaces(
    state: tauri::State<'_, State>,
) -> Result<Vec<wenlan_types::team_library::TeamGroup>, String> {
    daemon_client(&state).await.team_library_spaces().await
}

/// The person reviewed the exact text and selected personal sources in the app.
#[tauri::command]
pub async fn team_library_preview(
    state: tauri::State<'_, State>,
    draft: wenlan_types::team_library::TeamPublication,
    originals: Vec<wenlan_types::team_library::TeamOriginal>,
) -> Result<wenlan_types::team_library::TeamTerminalReply, String> {
    daemon_client(&state)
        .await
        .team_library_terminal(&wenlan_types::team_library::TeamTerminalAction::Preview {
            draft,
            originals,
        })
        .await
}

/// Publishes a preview after the person's explicit confirmation click.
#[tauri::command]
pub async fn team_library_publish(
    state: tauri::State<'_, State>,
    preview_id: String,
) -> Result<wenlan_types::team_library::TeamTerminalReply, String> {
    daemon_client(&state)
        .await
        .team_library_terminal(&wenlan_types::team_library::TeamTerminalAction::Publish {
            preview_id,
        })
        .await
}

/// Creates a team-library Space after the person's explicit app action.
#[tauri::command]
pub async fn team_library_create_space(
    state: tauri::State<'_, State>,
    name: String,
    restricted: bool,
) -> Result<wenlan_types::team_library::TeamTerminalReply, String> {
    daemon_client(&state)
        .await
        .team_library_terminal(
            &wenlan_types::team_library::TeamTerminalAction::CreateSpace { name, restricted },
        )
        .await
}

/// Reads a join code: the server's Spaces this person can use.
#[tauri::command]
pub async fn team_join(
    state: tauri::State<'_, State>,
    code: String,
    key: Option<String>,
) -> Result<team::TeamJoinResponse, String> {
    let client = daemon_client(&state).await;
    client
        .post_json("/api/team/join", &team::TeamJoinRequest { code, key })
        .await
}

/// Makes this computer the team's server: names the team and its owner,
/// and turns the team listener on (kept across restarts).
#[tauri::command]
pub async fn team_start(
    state: tauri::State<'_, State>,
    name: String,
    person: String,
    url: Option<String>,
) -> Result<team::TeamStatus, String> {
    let client = daemon_client(&state).await;
    client
        .post_json_as_person(
            "/api/team/start",
            &team::TeamStartRequest {
                name,
                person,
                url,
                port: None,
            },
        )
        .await
}

/// On Windows, whether other computers get through Windows Firewall to this
/// computer's team listener; `None` elsewhere.
#[tauri::command]
pub async fn team_firewall(
    state: tauri::State<'_, State>,
) -> Result<Option<team::TeamFirewall>, String> {
    let client = daemon_client(&state).await;
    client.get_json("/api/team/firewall").await
}

/// Lets teammates through Windows Firewall to this computer's team, with
/// one Windows administrator prompt (see `team_firewall.rs`).
#[tauri::command]
pub async fn team_firewall_allow(program: String, public_network: bool) -> Result<(), String> {
    crate::team_firewall::allow(&program, public_network).await
}

/// Turns the team listener off; the team and its Spaces stay.
#[tauri::command]
pub async fn team_stop(state: tauri::State<'_, State>) -> Result<team::TeamStatus, String> {
    let client = daemon_client(&state).await;
    client.post_empty_as_person("/api/team/stop").await
}

/// Keeps the team an invite link is for, even before a Space is open.
#[tauri::command]
pub async fn team_remember_membership(
    state: tauri::State<'_, State>,
    code: String,
) -> Result<team::TeamMe, String> {
    let client = daemon_client(&state).await;
    client
        .post_json_as_person(
            "/api/team/membership",
            &team::TeamMembershipRequest { code },
        )
        .await
}

/// Forgets the team at `url` on this computer (this person left it).
#[tauri::command]
pub async fn team_forget_membership(
    state: tauri::State<'_, State>,
    url: String,
) -> Result<serde_json::Value, String> {
    let client = daemon_client(&state).await;
    client
        .delete_path_as_person(&format!(
            "/api/team/membership?url={}",
            percent_encode_path_segment(&url)
        ))
        .await
}

/// Joins one of the server's Spaces into the local Space `local_space`.
#[tauri::command]
pub async fn join_team_space(
    state: tauri::State<'_, State>,
    local_space: String,
    code: String,
    server_space: String,
) -> Result<shared_space::SharedSyncCounts, String> {
    let client = daemon_client(&state).await;
    let request = shared_space::SharedSyncRequest {
        bring_together: None,
        folder: String::new(),
        member_name: None,
        member_id: None,
        host: Some(shared_space::SharedHost {
            code,
            key: None,
            space: Some(server_space),
        }),
    };
    client
        .post_json_as_person(
            &format!(
                "/api/spaces/{}/shared/sync",
                percent_encode_path_segment(&local_space)
            ),
            &request,
        )
        .await
}

/// Shows a shared folder in Finder (Explorer, the file manager), so the
/// person can share it from there.
#[tauri::command]
pub async fn reveal_shared_folder(folder: String) -> Result<(), String> {
    let path = std::path::PathBuf::from(&folder);
    if !path.is_absolute() || !path.is_dir() {
        return Err(format!("{folder} is not a folder"));
    }
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg("-R").arg(&path);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = std::process::Command::new("explorer");
        command.arg(format!("/select,{}", path.display()));
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(path.parent().unwrap_or(&path));
        command
    };
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("could not show {folder}: {error}"))
}

#[tauri::command]
pub async fn list_spaces(state: tauri::State<'_, State>) -> Result<Vec<Space>, String> {
    let client = daemon_client(&state).await;
    client.get_json("/api/spaces").await
}

/// Whether the person turned on library-derived working rules. Keep this
/// narrow instead of sending the whole daemon config through the webview.
#[tauri::command]
pub async fn get_skills_from_library_enabled(
    state: tauri::State<'_, State>,
) -> Result<bool, String> {
    let client = daemon_client(&state).await;
    let config: responses::ConfigResponse = client.get_json("/api/config").await?;
    Ok(config.skills_from_library)
}

/// The weekly pass that turns repeats into rules (UX-SKILL-54), on or off.
#[tauri::command]
pub async fn get_weekly_rules_enabled(state: tauri::State<'_, State>) -> Result<bool, String> {
    let client = daemon_client(&state).await;
    let config: responses::ConfigResponse = client.get_json("/api/config").await?;
    Ok(config.weekly_rules_enabled)
}

/// Pending one-time asks for Spaces. The route itself requires the person
/// marker because only the app's review surface may show or act on them.
#[tauri::command]
pub async fn list_space_rules_suggestions(
    state: tauri::State<'_, State>,
) -> Result<Vec<SpaceRulesSuggestion>, String> {
    let client = daemon_client(&state).await;
    client
        .get_json_as_person("/api/skills/spaces/suggestions")
        .await
}

#[tauri::command]
pub async fn accept_space_rules(
    state: tauri::State<'_, State>,
    space_id: String,
    this_space_only: Option<bool>,
) -> Result<SpaceRulesActionResponse, String> {
    let client = daemon_client(&state).await;
    client
        .post_empty_as_person(&format!(
            "/api/skills/spaces/{}/accept{}",
            crate::api::percent_encode_path_segment(&space_id),
            if this_space_only == Some(true) {
                "?this_space_only=true"
            } else {
                ""
            }
        ))
        .await
}

#[tauri::command]
pub async fn decline_space_rules(
    state: tauri::State<'_, State>,
    space_id: String,
    this_space_only: Option<bool>,
) -> Result<SpaceRulesActionResponse, String> {
    let client = daemon_client(&state).await;
    client
        .post_empty_as_person(&format!(
            "/api/skills/spaces/{}/decline{}",
            crate::api::percent_encode_path_segment(&space_id),
            if this_space_only == Some(true) {
                "?this_space_only=true"
            } else {
                ""
            }
        ))
        .await
}

/// Tool by tool, whether the rules used in every Space reached each
/// connected AI tool (UX-SKILL-8). It says what Wenlan wrote, never whether
/// the AI follows it.
#[tauri::command]
pub async fn get_rules_delivery(
    state: tauri::State<'_, State>,
) -> Result<RulesDeliveryResponse, String> {
    let client = daemon_client(&state).await;
    client.get_json_as_person("/api/skills/delivery").await
}

#[tauri::command]
pub async fn rules_setup_status(
    state: tauri::State<'_, State>,
) -> Result<RulesSetupStatus, String> {
    daemon_client(&state)
        .await
        .get_json_as_person("/api/rules/setup/status")
        .await
}

fn rules_setup_home() -> Result<PathBuf, String> {
    wenlan_core::rulesync_personal::system_home()
        .and_then(|home| Ok(home.canonicalize()?))
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn rules_setup_adopt_preview(
    state: tauri::State<'_, State>,
) -> Result<AdoptionPlan, String> {
    let request = AdoptPreviewRequest {
        home: rules_setup_home()?,
    };
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/setup/adopt/preview", &request)
        .await
}

#[tauri::command]
pub async fn rules_setup_adopt(
    state: tauri::State<'_, State>,
    token: String,
) -> Result<RulesSyncReport, String> {
    let request = AdoptRequest {
        confirmed_plan_id: None,
        token,
        home: Some(rules_setup_home()?),
    };
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/setup/adopt", &request)
        .await
}

#[tauri::command]
pub async fn rules_setup_undo_bring_in(
    state: tauri::State<'_, State>,
    previous_version: String,
) -> Result<wenlan_types::personal_rules::PersonalRuleVersion, String> {
    daemon_client(&state)
        .await
        .post_empty_as_person(&format!(
            "/api/rules/personal/history/{}/undo-bring-in",
            percent_encode_path_segment(&previous_version)
        ))
        .await
}

#[tauri::command]
pub async fn rules_setup_use_shared_again_preview(
    state: tauri::State<'_, State>,
    tool: String,
) -> Result<AdoptionPlan, String> {
    let request = UseSharedAgainPreviewRequest {
        home: rules_setup_home()?,
        tool,
    };
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/setup/use-shared-again/preview", &request)
        .await
}

#[tauri::command]
pub async fn rules_setup_use_shared_again(
    state: tauri::State<'_, State>,
    tool: String,
    token: String,
) -> Result<RulesSyncReport, String> {
    let request = UseSharedAgainRequest {
        home: rules_setup_home()?,
        tool,
        token,
    };
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/setup/use-shared-again", &request)
        .await
}

#[tauri::command]
pub async fn rules_setup_restore(
    state: tauri::State<'_, State>,
) -> Result<RulesSyncReport, String> {
    daemon_client(&state)
        .await
        .post_empty_as_person("/api/rules/setup/restore")
        .await
}

#[tauri::command]
pub async fn rules_setup_sync(state: tauri::State<'_, State>) -> Result<RulesSyncReport, String> {
    daemon_client(&state)
        .await
        .post_empty_as_person("/api/rules/setup/sync")
        .await
}

#[tauri::command]
pub async fn rules_setup_skill_updates(
    state: tauri::State<'_, State>,
) -> Result<Vec<AdoptedSkillUpdate>, String> {
    daemon_client(&state)
        .await
        .post_empty_as_person("/api/rules/setup/skill-updates")
        .await
}

#[tauri::command]
pub async fn rules_setup_review_list(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::rulesync::RulesReviewList, String> {
    daemon_client(&state)
        .await
        // The app shows each plan's "Also does" steps (UX-SKILL-40).
        .get_json_as_person("/api/rules/setup/review?with_also=true")
        .await
}

#[tauri::command]
pub async fn rules_setup_personal_overview(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::personal_rules::PersonalRulesOverview, String> {
    daemon_client(&state)
        .await
        .get_json_as_person("/api/rules/personal/overview")
        .await
}

/// Every skill the person holds (adopted from their tools, saved, or
/// installed), merged by name; the Skills page lists and counts these.
#[tauri::command]
pub async fn rules_setup_held_skills(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::held_skills::HeldSkillsList, String> {
    daemon_client(&state)
        .await
        .get_json_as_person("/api/rules/personal/skills")
        .await
}

#[tauri::command]
pub async fn rules_setup_share_skill(
    state: tauri::State<'_, State>,
    name: String,
) -> Result<wenlan_types::skill_registry::SkillShareResult, String> {
    daemon_client(&state)
        .await
        .post_json_as_person(
            "/api/skills/registry/share",
            &wenlan_types::skill_registry::SkillShareRequest { name },
        )
        .await
}

#[tauri::command]
pub async fn rules_setup_undo_share_skill(
    state: tauri::State<'_, State>,
    name: String,
) -> Result<wenlan_types::skill_registry::SkillShareUndoResult, String> {
    daemon_client(&state)
        .await
        .post_json_as_person(
            "/api/skills/registry/share/undo",
            &wenlan_types::skill_registry::SkillShareUndoRequest { name },
        )
        .await
}

#[tauri::command]
pub async fn rules_setup_dismiss_share_skill(
    state: tauri::State<'_, State>,
    name: String,
) -> Result<(), String> {
    daemon_client(&state)
        .await
        .post_json_as_person(
            "/api/skills/registry/share/dismiss",
            &wenlan_types::skill_registry::SkillShareUndoRequest { name },
        )
        .await
}

#[tauri::command]
pub async fn rules_setup_apply_personal_plan(
    state: tauri::State<'_, State>,
    plan_id: String,
    expected_plan: Option<wenlan_types::personal_rules::PersonalRulePlan>,
    with_also: Option<bool>,
) -> Result<wenlan_types::personal_rules::PersonalRuleVersion, String> {
    let request = wenlan_types::personal_rules::PersonalRuleApplyRequest {
        plan_id,
        // Sent when the person saw the plan's "Also does" steps (UX-SKILL-40).
        with_also: with_also.unwrap_or(false),
        expected_plan,
    };
    // The version says what the change did to the team's copies (`team`).
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/personal/apply", &request)
        .await
}

#[tauri::command]
pub async fn rules_setup_decline_page_merge(
    state: tauri::State<'_, State>,
    plan_id: String,
) -> Result<(), String> {
    let request = wenlan_types::personal_rules::PersonalRuleApplyRequest {
        plan_id,
        with_also: false,
        expected_plan: None,
    };
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/personal/merge-pages", &request)
        .await
}

#[tauri::command]
pub async fn rules_setup_skill_review(
    state: tauri::State<'_, State>,
    request: wenlan_types::rulesync_skill::SkillReviewRequest,
) -> Result<wenlan_types::rulesync_skill::SaveSkillResult, String> {
    daemon_client(&state)
        .await
        .post_json_as_person("/api/skills/registry/review", &request)
        .await
}

#[tauri::command]
pub async fn rules_setup_settings_apply(
    state: tauri::State<'_, State>,
    token: String,
) -> Result<RulesSyncReport, String> {
    let request = wenlan_types::rulesync_settings::SettingsApplyRequest {
        source: None,
        token,
    };
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/setup/settings/apply", &request)
        .await
}

#[tauri::command]
pub async fn rules_setup_dismiss_update(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<(), String> {
    let request = wenlan_types::rulesync::DismissSkillUpdate { id };
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/setup/review/dismiss-update", &request)
        .await
}

/// What taking an adopted skill's new version changes (UX-SKILL-41). The
/// daemon downloads the version, so the app asks only on the person's press.
#[tauri::command]
pub async fn rules_setup_update_plan(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<wenlan_types::rulesync::SkillUpdatePlan, String> {
    let request = wenlan_types::rulesync::DismissSkillUpdate { id };
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/setup/review/update-plan", &request)
        .await
}

/// The person's yes to the update plan they were shown.
#[tauri::command]
pub async fn rules_setup_take_update(
    state: tauri::State<'_, State>,
    id: String,
    token: String,
) -> Result<wenlan_types::rulesync::SkillUpdateTaken, String> {
    let request = wenlan_types::rulesync::TakeSkillUpdate { id, token };
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/setup/review/take-update", &request)
        .await
}

/// The person's undo of a skill update Wenlan took by itself.
#[tauri::command]
pub async fn rules_setup_undo_update(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<wenlan_types::rulesync::SkillUpdateTaken, String> {
    let request = wenlan_types::rulesync::DismissSkillUpdate { id };
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/setup/review/undo-update", &request)
        .await
}

/// The person's undo of a rule change Wenlan made by itself (UX-SKILL-51).
#[tauri::command]
pub async fn rules_applied_undo(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<wenlan_types::rulesync::AppliedChangeUndone, String> {
    daemon_client(&state)
        .await
        .post_json_as_person(
            &format!("/api/rules/personal/applied/{id}/undo"),
            &serde_json::json!({}),
        )
        .await
}

/// One held skill's text, for the Skills page's detail of that skill.
#[tauri::command]
pub async fn rules_setup_read_held_skill(
    state: tauri::State<'_, State>,
    name: String,
    file: Option<String>,
) -> Result<wenlan_types::held_skills::HeldSkillRead, String> {
    let request = wenlan_types::held_skills::HeldSkillReadRequest { name, file };
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/personal/skills/read", &request)
        .await
}

#[tauri::command]
pub async fn rules_setup_review_preview(
    state: tauri::State<'_, State>,
    decision: PullbackDecision,
) -> Result<PullbackPreview, String> {
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/setup/review/preview", &decision)
        .await
}

#[tauri::command]
pub async fn rules_setup_review(
    state: tauri::State<'_, State>,
    decision: PullbackDecision,
) -> Result<RulesSyncReport, String> {
    daemon_client(&state)
        .await
        .post_json_as_person("/api/rules/setup/review", &decision)
        .await
}

/// The rules AI tools are told in `space` (none: the rules for every Space),
/// read as the person so the app can say, rule by rule, where each came from
/// and whether the person wrote it (UX-SKILL-11). The daemon records only a
/// tool's read, never this one.
#[tauri::command]
pub async fn get_space_rules(
    state: tauri::State<'_, State>,
    space: Option<String>,
) -> Result<SpaceRulesResponse, String> {
    let client = daemon_client(&state).await;
    let path = match space
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        Some(name) => format!(
            "/api/skills/rules?space={}",
            crate::api::percent_encode_path_segment(name)
        ),
        None => "/api/skills/rules".to_string(),
    };
    client.get_json_as_person(&path).await
}

/// The person pressed Remove on a rule they had asked to be saved
/// (UX-SKILL-14). Sent as the person with no quoted words: the press is the
/// ask, and the daemon records it as made in the app. The daemon refuses a
/// team member and any caller while it listens beyond this computer.
#[tauri::command]
pub async fn remove_saved_rule(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<wenlan_types::RemoveRuleResponse, String> {
    let client = daemon_client(&state).await;
    remove_saved_rule_response(&client, &id).await
}

/// The press as it goes to the daemon: the person marker, no tool name and
/// no quoted words.
async fn remove_saved_rule_response(
    client: &crate::api::WenlanClient,
    id: &str,
) -> Result<wenlan_types::RemoveRuleResponse, String> {
    client
        .post_json_as_person(
            &format!(
                "/api/skills/rules/{}/remove",
                crate::api::percent_encode_path_segment(id)
            ),
            &wenlan_types::RemoveRuleRequest::default(),
        )
        .await
}

#[tauri::command]
pub async fn refresh_skills(
    state: tauri::State<'_, State>,
) -> Result<SkillsRefreshResponse, String> {
    let client = daemon_client(&state).await;
    client.post_empty("/api/skills/refresh").await
}

#[tauri::command]
pub async fn undo_space_rules(
    state: tauri::State<'_, State>,
    space_id: String,
) -> Result<SpaceRulesActionResponse, String> {
    let client = daemon_client(&state).await;
    client
        .post_empty_as_person(&format!(
            "/api/skills/spaces/{}/undo",
            crate::api::percent_encode_path_segment(&space_id)
        ))
        .await
}

#[tauri::command]
pub async fn list_skill_suggestions(
    state: tauri::State<'_, State>,
) -> Result<Vec<SkillSuggestion>, String> {
    let client = daemon_client(&state).await;
    client
        .get_json_as_person("/api/skills/suggestions?with_applied=true")
        .await
}

#[tauri::command]
pub async fn apply_skill_suggestion(
    state: tauri::State<'_, State>,
    suggestion_id: String,
) -> Result<SkillSuggestionActionResponse, String> {
    skill_suggestion_action(&state, &suggestion_id, "apply").await
}

#[tauri::command]
pub async fn dismiss_skill_suggestion(
    state: tauri::State<'_, State>,
    suggestion_id: String,
) -> Result<SkillSuggestionActionResponse, String> {
    skill_suggestion_action(&state, &suggestion_id, "dismiss").await
}

#[tauri::command]
pub async fn undo_skill_suggestion(
    state: tauri::State<'_, State>,
    suggestion_id: String,
) -> Result<SkillSuggestionActionResponse, String> {
    skill_suggestion_action(&state, &suggestion_id, "undo").await
}

async fn skill_suggestion_action(
    state: &tauri::State<'_, State>,
    suggestion_id: &str,
    action: &str,
) -> Result<SkillSuggestionActionResponse, String> {
    let client = daemon_client(state).await;
    client
        .post_empty_as_person(&format!(
            "/api/skills/suggestions/{}/{}",
            crate::api::percent_encode_path_segment(suggestion_id),
            action
        ))
        .await
}

#[tauri::command]
pub async fn list_skill_borrow_records(
    state: tauri::State<'_, State>,
    space: String,
) -> Result<Vec<SkillBorrowRecord>, String> {
    let client = daemon_client(&state).await;
    client
        .get_json(&format!(
            "/api/skills/record?space={}",
            crate::api::percent_encode_path_segment(&space)
        ))
        .await
}

/// One active item of a Space Brief. Home lists these under "what you're
/// working on" until things have a record of their own (docs/ux/spec.md,
/// UX-HOME-1). `added_at` is in seconds.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WorkingOnItem {
    pub space: String,
    pub id: String,
    pub text: String,
    pub added_at: i64,
}

/// Active Brief items across every Space the person kept, newest first. A
/// Space whose Brief cannot be read is skipped so one bad Space does not empty
/// the home; AI-suggested Spaces nobody accepted are left out.
#[tauri::command]
pub async fn list_working_on(state: tauri::State<'_, State>) -> Result<Vec<WorkingOnItem>, String> {
    let client = daemon_client(&state).await;
    let spaces: Vec<Space> = client.get_json("/api/spaces").await?;
    let mut briefs = Vec::new();
    for space in spaces.into_iter().filter(|space| !space.suggested) {
        let request = BriefReadRequest {
            space: Some(space.name.clone()),
            ..Default::default()
        };
        match client
            .post_json::<_, BriefReadResponse>("/api/brief", &request)
            .await
        {
            Ok(response) => briefs.extend(response.brief),
            Err(error) => log::warn!("[home] Brief for {}: {error}", space.name),
        }
    }
    Ok(working_on_items(briefs))
}

/// One Space's Brief as its page shows it (UX-SPACE-1): where the work
/// stands and the items in progress, each in the night's plain line when it
/// has one. `handed_off_at` is in seconds.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SpaceBriefView {
    pub summary: Option<String>,
    pub handed_off_at: Option<i64>,
    pub active: Vec<SpaceBriefLine>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SpaceBriefLine {
    pub id: String,
    pub line: String,
    /// The night has not written this one in plain words yet.
    pub raw: bool,
    pub filled_by_wenlan: bool,
}

/// `None` when the Space has no Brief, or nothing in it to show.
#[tauri::command]
pub async fn get_space_brief(
    state: tauri::State<'_, State>,
    name: String,
) -> Result<Option<SpaceBriefView>, String> {
    let client = daemon_client(&state).await;
    let request = BriefReadRequest {
        space: Some(name.clone()),
        ..Default::default()
    };
    let response: BriefReadResponse = client.post_json("/api/brief", &request).await?;
    let Some(brief) = response.brief else {
        return Ok(None);
    };
    let path = format!(
        "/api/brief/plain?space={}",
        crate::api::percent_encode_path_segment(&name)
    );
    let plain = match client.get_json::<BriefPlainView>(&path).await {
        Ok(plain) => plain,
        Err(error) => {
            log::warn!("[space] plain Brief for {name}: {error}");
            BriefPlainView::default()
        }
    };
    Ok(space_brief_view(brief, plain))
}

/// The first sentence of an item an AI wrote, cleaned of ids and cut short,
/// until the night writes its plain line. The page shows it as given.
fn first_sentence(text: &str) -> String {
    wenlan_core::brief_text::plain_fallback(text, 80)
}

fn space_brief_view(brief: Brief, plain: BriefPlainView) -> Option<SpaceBriefView> {
    // The daemon already serves only the lines and summary that still fit
    // the Brief as it is now.
    let summary = plain
        .summary
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            Some(wenlan_core::brief_text::plain_summary(
                brief.last_session_summary.trim(),
            ))
        })
        .filter(|s| !s.is_empty());
    let mut active: Vec<_> = brief.active.into_iter().collect();
    active.sort_by(|a, b| b.added_at.cmp(&a.added_at).then_with(|| a.id.cmp(&b.id)));
    let active: Vec<SpaceBriefLine> = active
        .into_iter()
        .map(|item| match plain.lines.get(&item.id) {
            Some(line) => SpaceBriefLine {
                id: item.id,
                line: line.clone(),
                raw: false,
                filled_by_wenlan: item.filled_by_wenlan,
            },
            None => SpaceBriefLine {
                line: plain
                    .fallback
                    .get(&item.id)
                    .cloned()
                    .unwrap_or_else(|| first_sentence(&item.text)),
                id: item.id,
                raw: true,
                filled_by_wenlan: item.filled_by_wenlan,
            },
        })
        .filter(|line| !line.line.is_empty())
        .collect();
    if summary.is_none() && active.is_empty() {
        return None;
    }
    Some(SpaceBriefView {
        summary,
        handed_off_at: brief.last_handoff_at,
        active,
    })
}

fn working_on_items(briefs: Vec<Brief>) -> Vec<WorkingOnItem> {
    let mut items: Vec<WorkingOnItem> = briefs
        .into_iter()
        .flat_map(|brief| {
            let space = brief.space;
            brief.active.into_iter().map(move |item| WorkingOnItem {
                space: space.clone(),
                id: item.id,
                text: item.text,
                added_at: item.added_at,
            })
        })
        .collect();
    items.sort_by(|a, b| b.added_at.cmp(&a.added_at).then_with(|| a.id.cmp(&b.id)));
    items
}

#[tauri::command]
pub async fn get_space(
    state: tauri::State<'_, State>,
    name: String,
) -> Result<Option<Space>, String> {
    // No direct get-by-name endpoint, but we can list and filter
    let client = daemon_client(&state).await;
    let spaces: Vec<Space> = client.get_json("/api/spaces").await?;
    Ok(spaces.into_iter().find(|sp| sp.name == name))
}

#[derive(Debug, Deserialize)]
struct DeleteSpaceResponse {
    deleted: String,
}

#[derive(Debug, Deserialize)]
struct ToggleSpaceStarredResponse {
    starred: bool,
}

async fn delete_space_response(
    client: &crate::api::WenlanClient,
    name: &str,
) -> Result<DeleteSpaceResponse, String> {
    client
        .delete_path_as_person(&format!(
            "/api/spaces/{}",
            percent_encode_path_segment(name)
        ))
        .await
}

async fn toggle_space_starred_response(
    client: &crate::api::WenlanClient,
    name: &str,
) -> Result<ToggleSpaceStarredResponse, String> {
    client
        .post_empty(&format!(
            "/api/spaces/{}/star",
            percent_encode_path_segment(name)
        ))
        .await
}

#[tauri::command]
pub async fn create_space(
    state: tauri::State<'_, State>,
    name: String,
    description: Option<String>,
) -> Result<Space, String> {
    let client = daemon_client(&state).await;
    let req = requests::CreateSpaceRequest {
        name,
        description,
        project: None,
    };
    client.post_json("/api/spaces", &req).await
}

#[tauri::command]
pub async fn update_space(
    state: tauri::State<'_, State>,
    name: String,
    new_name: String,
    description: Option<String>,
) -> Result<Space, String> {
    let client = daemon_client(&state).await;
    let req = requests::UpdateSpaceRequest {
        new_name: Some(new_name),
        description,
    };
    client
        .put_json_as_person(
            &format!("/api/spaces/{}", percent_encode_path_segment(&name)),
            &req,
        )
        .await
}

#[tauri::command]
pub async fn delete_space(state: tauri::State<'_, State>, name: String) -> Result<(), String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    let DeleteSpaceResponse { deleted: _deleted } = delete_space_response(&client, &name).await?;
    Ok(())
}

#[tauri::command]
pub async fn move_space(
    state: tauri::State<'_, State>,
    from: String,
    to: String,
) -> Result<crate::api::MoveSpaceResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.move_space(&from, &to).await
}

#[tauri::command]
pub async fn confirm_space(state: tauri::State<'_, State>, name: String) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let _resp: responses::SuccessResponse = client
        .post_empty(&format!(
            "/api/spaces/{}/confirm",
            percent_encode_path_segment(&name)
        ))
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn reorder_space(
    state: tauri::State<'_, State>,
    name: String,
    new_order: i64,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let req = requests::ReorderSpaceRequest { name, new_order };
    let _resp: responses::SuccessResponse = client.post_json("/api/spaces/reorder", &req).await?;
    Ok(())
}

#[tauri::command]
pub async fn get_about_you(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::about_you::AboutYou, String> {
    daemon_client(&state)
        .await
        .get_json_as_person("/api/about-you")
        .await
}

#[tauri::command]
pub async fn save_about_you(
    state: tauri::State<'_, State>,
    text: String,
    base: String,
    id: String,
) -> Result<wenlan_types::about_you::AboutYouChanged, String> {
    let request = wenlan_types::about_you::AboutYouSaveRequest { text, base, id };
    daemon_client(&state)
        .await
        .put_json_as_person("/api/about-you", &request)
        .await
}

#[tauri::command]
pub async fn undo_about_you(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<wenlan_types::about_you::AboutYouChanged, String> {
    let request = wenlan_types::about_you::AboutYouUndoRequest { id: Some(id) };
    daemon_client(&state)
        .await
        .post_json_as_person("/api/about-you/undo", &request)
        .await
}

#[tauri::command]
pub async fn get_sidebar_order(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::sidebar_order::SidebarOrder, String> {
    daemon_client(&state)
        .await
        .get_json("/api/sidebar/order")
        .await
}

#[tauri::command]
pub async fn set_sidebar_order(
    state: tauri::State<'_, State>,
    order: wenlan_types::sidebar_order::SidebarOrder,
) -> Result<wenlan_types::sidebar_order::SidebarOrder, String> {
    daemon_client(&state)
        .await
        .put_json("/api/sidebar/order", &order)
        .await
}

#[tauri::command]
pub async fn toggle_space_starred(
    state: tauri::State<'_, State>,
    name: String,
) -> Result<bool, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    let resp = toggle_space_starred_response(&client, &name).await?;
    Ok(resp.starred)
}

// Legacy space commands (local SpaceStore — these are being superseded by daemon spaces)
#[tauri::command]
pub async fn set_document_space(
    state: tauri::State<'_, State>,
    _source: String,
    source_id: String,
    space_id: String,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let req = requests::SetDocumentSpaceRequest {
        space_name: space_id,
    };
    let _resp: responses::SuccessResponse = client
        .post_json(
            &format!(
                "/api/documents/{}/space",
                percent_encode_path_segment(&source_id)
            ),
            &req,
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod space_command_type_tests {
    use super::*;

    #[allow(dead_code)]
    async fn delete_space_response_uses_typed_deleted_envelope(client: crate::api::WenlanClient) {
        let _: Result<DeleteSpaceResponse, String> = delete_space_response(&client, "space").await;
    }

    #[allow(dead_code)]
    async fn toggle_space_starred_response_uses_typed_starred_envelope(
        client: crate::api::WenlanClient,
    ) {
        let _: Result<ToggleSpaceStarredResponse, String> =
            toggle_space_starred_response(&client, "space").await;
    }

    #[allow(dead_code)]
    async fn move_space_command_uses_typed_affected_envelope(state: tauri::State<'_, State>) {
        let _: Result<crate::api::MoveSpaceResponse, String> =
            move_space(state, "Inbox".to_string(), "Archive".to_string()).await;
    }

    #[allow(dead_code)]
    async fn distill_review_command_uses_typed_review_envelope(state: tauri::State<'_, State>) {
        let _: Result<crate::api::DistillReviewResponse, String> = distill_review(state).await;
    }

    #[allow(dead_code)]
    async fn redistill_page_command_uses_typed_response(state: tauri::State<'_, State>) {
        let _: Result<crate::api::PageRedistillResponse, String> =
            redistill_page(state, "page_1".to_string()).await;
    }

    #[test]
    fn space_response_envelopes_deserialize_daemon_payloads() {
        let deleted: DeleteSpaceResponse = serde_json::from_value(serde_json::json!({
            "deleted": "Engineering"
        }))
        .unwrap();
        assert_eq!(deleted.deleted, "Engineering");

        let starred: ToggleSpaceStarredResponse = serde_json::from_value(serde_json::json!({
            "starred": true
        }))
        .unwrap();
        assert!(starred.starred);
    }
}

// ── Tags ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct TagData {
    pub tags: Vec<String>,
    pub document_tags: HashMap<String, Vec<String>>,
    pub categories: Vec<String>,
    pub document_categories: HashMap<String, String>,
}

#[derive(Debug, Serialize)]
struct SetDocumentTagsRequest {
    source: String,
    tags: Vec<String>,
}

#[tauri::command]
pub async fn list_all_tags(state: tauri::State<'_, State>) -> Result<TagData, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    let inventory = client.list_tag_inventory().await?;
    Ok(tag_data_from_inventory(inventory))
}

fn tag_data_from_inventory(inventory: crate::api::TagInventoryResponse) -> TagData {
    TagData {
        tags: inventory.tags,
        document_tags: inventory.document_tags,
        categories: vec![],
        document_categories: HashMap::new(),
    }
}

#[tauri::command]
pub async fn set_document_tags(
    state: tauri::State<'_, State>,
    source: String,
    source_id: String,
    tags: Vec<String>,
) -> Result<Vec<String>, String> {
    let client = state.read().await.client.clone();
    let req = SetDocumentTagsRequest { source, tags };
    let resp: responses::TagsResponse = client
        .put_json(
            &format!(
                "/api/documents/{}/tags",
                percent_encode_path_segment(&source_id)
            ),
            &req,
        )
        .await?;
    Ok(resp.tags)
}

#[tauri::command]
pub async fn patch_document_tag(
    state: tauri::State<'_, State>,
    source: String,
    source_id: String,
    tag: String,
    action: requests::DocumentTagAction,
) -> Result<(), String> {
    let client = state.read().await.client.clone();
    let req = requests::PatchDocumentTagRequest {
        source,
        tag,
        action,
    };
    let _: responses::SuccessResponse = client
        .post_json(
            &format!(
                "/api/documents/{}/tags",
                percent_encode_path_segment(&source_id)
            ),
            &req,
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn delete_tag(state: tauri::State<'_, State>, name: String) -> Result<(), String> {
    let client = state.read().await.client.clone();
    let _resp: responses::SuccessResponse = client
        .delete_path(&format!("/api/tags/{}", percent_encode_path_segment(&name)))
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn suggest_tags(
    state: tauri::State<'_, State>,
    source: String,
    source_id: String,
    last_modified: i64,
) -> Result<Vec<String>, String> {
    // Snapshot everything we need from AppState inside a scoped block so
    // the read guard is dropped before the HTTP call. Holding a
    // `tokio::sync::RwLock` read guard across `.await` would block any
    // writer (config updates, sensor toggles, etc.) for the full
    // duration of the round-trip. See AGENTS.md "Repository invariants".
    //
    // Local signal: the app that was active at the document's timestamp.
    // Activities are tracked in-process by the Tauri app (the daemon has
    // no view of them), so look the app name up here and pass it to the
    // daemon as a merge hint.
    let (client, activity_app): (crate::api::WenlanClient, Option<String>) = {
        let s = state.read().await;
        let activity_app = s
            .list_activity_summaries()
            .into_iter()
            .find(|a| last_modified >= a.started_at && last_modified <= a.ended_at)
            .and_then(|a| a.app_names.first().cloned());
        (s.client.clone(), activity_app)
    }; // guard dropped here

    // Build the query string with percent-encoded values —
    // source/source_id are usually simple ASCII identifiers but may contain
    // spaces or slashes, and the app name commonly has spaces.
    let mut path = String::from("/api/suggest-tags?source=");
    path.push_str(&percent_encode_path_segment(&source));
    path.push_str("&source_id=");
    path.push_str(&percent_encode_path_segment(&source_id));
    if let Some(ref app) = activity_app {
        path.push_str("&activity_app=");
        path.push_str(&percent_encode_path_segment(app));
    }

    let resp: responses::TagsResponse = client.get_json(&path).await?;
    Ok(resp.tags)
}

// ── Sessions ───────────────────────────────────────────────────────────

#[tauri::command]
pub async fn get_session_snapshots(
    state: tauri::State<'_, State>,
    limit: Option<usize>,
) -> Result<Vec<wenlan_types::SessionSnapshot>, String> {
    let client = daemon_client(&state).await;
    let path = format!("/api/snapshots?limit={}", limit.unwrap_or(10));
    client.get_json(&path).await
}

#[tauri::command]
pub async fn get_snapshot_captures(
    state: tauri::State<'_, State>,
    snapshot_id: String,
) -> Result<Vec<wenlan_types::SnapshotCapture>, String> {
    let client = daemon_client(&state).await;
    client
        .get_json(&format!(
            "/api/snapshots/{}/captures",
            percent_encode_path_segment(&snapshot_id)
        ))
        .await
}

#[tauri::command]
pub async fn get_snapshot_captures_with_content(
    state: tauri::State<'_, State>,
    snapshot_id: String,
) -> Result<Vec<wenlan_types::SnapshotCaptureWithContent>, String> {
    let client = daemon_client(&state).await;
    client
        .get_json(&format!(
            "/api/snapshots/{}/captures-with-content",
            percent_encode_path_segment(&snapshot_id)
        ))
        .await
}

#[tauri::command]
pub async fn delete_snapshot(
    state: tauri::State<'_, State>,
    snapshot_id: String,
) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let _resp: responses::SuccessResponse = client
        .post_empty_as_person(&format!(
            "/api/snapshots/{}/delete",
            percent_encode_path_segment(&snapshot_id)
        ))
        .await?;
    Ok(())
}

// ── Memory nurture ────────────────────────────────────────────────────

#[tauri::command]
pub async fn get_nurture_cards_cmd(
    state: tauri::State<'_, State>,
    _limit: Option<usize>,
    _domain: Option<String>,
) -> Result<Vec<MemoryItem>, String> {
    let client = daemon_client(&state).await;
    let resp: responses::NurtureCardsResponse = client.get_json("/api/memory/nurture").await?;
    Ok(resp.cards)
}

#[tauri::command]
pub async fn correct_memory_cmd(
    state: tauri::State<'_, State>,
    source_id: String,
    correction_prompt: String,
) -> Result<String, String> {
    let client = daemon_client(&state).await;
    let req = requests::CorrectMemoryRequest { correction_prompt };
    let CorrectMemoryResponse {
        corrected,
        source_id: _source_id,
    } = correct_memory_response(&client, &source_id, &req).await?;
    Ok(corrected)
}

#[derive(Debug, Deserialize)]
struct CorrectMemoryResponse {
    corrected: String,
    source_id: String,
}

async fn correct_memory_response(
    client: &crate::api::WenlanClient,
    source_id: &str,
    req: &requests::CorrectMemoryRequest,
) -> Result<CorrectMemoryResponse, String> {
    client
        .post_json_as_person(
            &format!(
                "/api/memory/{}/correct",
                percent_encode_path_segment(source_id)
            ),
            req,
        )
        .await
}

#[cfg(test)]
mod remaining_json_command_type_tests {
    use super::*;

    #[allow(dead_code)]
    async fn delete_agent_response_uses_typed_deleted_envelope(client: crate::api::WenlanClient) {
        let _: Result<DeleteAgentResponse, String> = delete_agent_response(&client, "agent").await;
    }

    #[allow(dead_code)]
    async fn correct_memory_response_uses_typed_correction_envelope(
        client: crate::api::WenlanClient,
    ) {
        let req = requests::CorrectMemoryRequest {
            correction_prompt: "fix it".to_string(),
        };
        let _: Result<CorrectMemoryResponse, String> =
            correct_memory_response(&client, "mem", &req).await;
    }

    #[allow(dead_code)]
    async fn public_commands_keep_existing_surfaces(state: tauri::State<'_, State>) {
        let _: Result<(), String> = delete_agent(state.clone(), String::new()).await;
        let _: Result<String, String> =
            correct_memory_cmd(state, String::new(), String::new()).await;
    }

    #[test]
    fn remaining_response_envelopes_deserialize_daemon_payloads() {
        let deleted: DeleteAgentResponse = serde_json::from_value(serde_json::json!({
            "deleted": "agent-name"
        }))
        .unwrap();
        assert_eq!(deleted.deleted, "agent-name");

        let corrected: CorrectMemoryResponse = serde_json::from_value(serde_json::json!({
            "corrected": "updated memory text",
            "source_id": "mem_123"
        }))
        .unwrap();
        assert_eq!(corrected.corrected, "updated memory text");
        assert_eq!(corrected.source_id, "mem_123");
    }
}

// ── Pages ──────────────────────────────────────────────────────────

/// Extract the `page` object from the daemon's `{ "page": {...} }` wrapper.
/// Raw-JSON passthrough: the pinned wenlan-types structs would silently drop
/// fields the daemon added after 0.9.2 (e.g. `citations`); the Rust layer
/// consumes no Page fields on this path, so TypeScript types the response.
///
/// A note's bases ride beside the page object on the wire (`basis`, and
/// `code_basis` for lines of code). They belong to the note, so they are folded
/// into the page the UI receives; the page's own fields win.
fn page_from_wire(mut wire: serde_json::Value) -> Option<serde_json::Value> {
    let impacts = wire
        .get_mut("selection_impacts")
        .map(serde_json::Value::take);
    let basis = wire.get_mut("basis").map(serde_json::Value::take);
    // The lines of code a note relies on ride beside it the same way.
    let code_basis = wire.get_mut("code_basis").map(serde_json::Value::take);
    let mut page = match wire.get_mut("page") {
        Some(v) if !v.is_null() => v.take(),
        _ => return None,
    };
    if let Some(fields) = page.as_object_mut() {
        if let Some(impacts) = impacts.filter(|v| !v.is_null()) {
            fields.entry("selection_impacts").or_insert(impacts);
        }
        if let Some(basis) = basis.filter(|b| !b.is_null()) {
            fields.entry("basis").or_insert(basis);
        }
        if let Some(code_basis) = code_basis.filter(|b| !b.is_null()) {
            fields.entry("code_basis").or_insert(code_basis);
        }
    }
    Some(page)
}

#[tauri::command]
pub async fn get_page(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<Option<serde_json::Value>, String> {
    let client = state.read().await.client.clone();
    // The daemon returns 404 when the page doesn't exist, which reqwest
    // turns into an error. Distinguish "not found" from real errors so the
    // frontend sees None for the former and a real error for the latter —
    // rather than the previous silent `Err(_) => Ok(None)` which hid
    // wrapper/deserialization bugs behind a "not found" UI.
    match client
        .get_json::<serde_json::Value>(&format!("/api/pages/{}", percent_encode_path_segment(&id)))
        .await
    {
        Ok(wire) => Ok(page_from_wire(wire)),
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("404") || msg.to_lowercase().contains("not found") {
                Ok(None)
            } else {
                Err(format!("get_page failed: {}", msg))
            }
        }
    }
}

#[cfg(test)]
mod get_page_tests {
    use super::*;

    #[test]
    fn page_from_wire_extracts_page_object_with_unknown_fields() {
        let wire = serde_json::json!({
            "page": { "id": "p1", "citations": [{ "occurrence": 1, "marker": 1 }] }
        });
        let page = page_from_wire(wire).expect("page present");
        assert_eq!(page["id"], "p1");
        assert_eq!(page["citations"][0]["occurrence"], 1);
    }

    #[test]
    fn page_from_wire_folds_selection_impacts() {
        let wire = serde_json::json!({"page":{"id":"p1"},"selection_impacts":[{"reason":"selection_removed","titles":["Study A"],"unavailable":false}]});
        let page = page_from_wire(wire).unwrap();
        assert_eq!(page["selection_impacts"][0]["titles"][0], "Study A");
        assert!(page_from_wire(serde_json::json!({"page":{"id":"p2"}}))
            .unwrap()
            .get("selection_impacts")
            .is_none());
    }

    #[test]
    fn page_from_wire_folds_the_bases_into_the_page() {
        let wire = serde_json::json!({
            "page": { "id": "p1" },
            "basis": [{ "page_id": "b1", "state": "pending" }]
        });
        let page = page_from_wire(wire).expect("page present");
        assert_eq!(page["basis"][0]["page_id"], "b1");

        let plain = page_from_wire(serde_json::json!({ "page": { "id": "p2" } })).unwrap();
        assert!(plain.get("basis").is_none());
        assert!(plain.get("code_basis").is_none());
    }

    #[test]
    fn page_from_wire_folds_the_code_bases_into_the_page() {
        let wire = serde_json::json!({
            "page": { "id": "p1" },
            "code_basis": [{ "path": "src/lib.rs", "state": "pending" }]
        });
        let page = page_from_wire(wire).expect("page present");
        assert_eq!(page["code_basis"][0]["path"], "src/lib.rs");

        let null = page_from_wire(serde_json::json!({
            "page": { "id": "p3" },
            "code_basis": null
        }))
        .unwrap();
        assert!(null.get("code_basis").is_none());

        let own = page_from_wire(serde_json::json!({
            "page": { "id": "p4", "code_basis": [] },
            "code_basis": [{ "path": "a.rs" }]
        }))
        .unwrap();
        assert_eq!(own["code_basis"], serde_json::json!([]));
    }

    #[test]
    fn page_from_wire_maps_null_and_missing_page_to_none() {
        assert!(page_from_wire(serde_json::json!({ "page": null })).is_none());
        assert!(page_from_wire(serde_json::json!({})).is_none());
    }
}

fn authored_page_request(
    title: String,
    content: String,
    space: Option<String>,
) -> requests::CreateConceptRequest {
    requests::CreateConceptRequest {
        title: title.trim().to_string(),
        content: content.trim().to_string(),
        summary: None,
        entity_id: None,
        space: space
            .and_then(|value| {
                let normalized = value.trim();
                (!normalized.is_empty()).then(|| normalized.to_string())
            })
            .into(),
        source_memory_ids: Vec::new(),
        creation_kind: Some("authored".to_string()),
        workspace: None,
    }
}

#[tauri::command]
pub async fn create_page(
    state: tauri::State<'_, State>,
    title: String,
    content: String,
    space: Option<String>,
) -> Result<responses::CreatePageResponse, String> {
    let client = state.read().await.client.clone();
    let request = authored_page_request(title, content, space);
    client.post_json("/api/pages", &request).await
}

/// Rename an existing active knowledge page without changing its body.
#[tauri::command]
pub async fn rename_page(
    state: tauri::State<'_, State>,
    id: String,
    title: String,
    expected_version: i64,
) -> Result<responses::RenamePageResponse, String> {
    let client = daemon_client(&state).await;
    let request = requests::RenamePageRequest {
        title,
        expected_version,
    };
    client
        .post_json(
            &format!("/api/pages/{}/rename", percent_encode_path_segment(&id)),
            &request,
        )
        .await
}

/// Restore an archived page, optionally under a new title. The daemon owns
/// every rule (version, title collision, Space); refusals come back with a
/// typed `code` in the error text.
#[tauri::command]
pub async fn restore_page(
    state: tauri::State<'_, State>,
    id: String,
    expected_version: i64,
    title: Option<String>,
) -> Result<responses::RestorePageResponse, String> {
    let client = daemon_client(&state).await;
    client
        .post_json_explicit_browse(
            &format!("/api/pages/{}/restore", percent_encode_path_segment(&id)),
            &requests::RestorePageRequest {
                expected_version,
                title,
            },
        )
        .await
}

#[derive(Debug, Serialize)]
struct DraftWriteRequest {
    draft_id: String,
    title: String,
    content: String,
    space: Option<String>,
    folder_path: Option<String>,
}

#[derive(Debug, Serialize)]
struct DraftUpdateRequest {
    expected_version: i64,
    title: String,
    content: String,
    space: Option<String>,
}

#[derive(Debug, Serialize)]
struct DraftVersionRequest {
    expected_version: i64,
}

#[derive(Debug, Deserialize)]
struct DraftPageResponse {
    page: serde_json::Value,
    #[serde(default)]
    folder_path: String,
    #[serde(default)]
    projection_status: Option<responses::PageProjectionStatus>,
    #[serde(default)]
    storage_path: Option<String>,
    #[serde(default)]
    projection_error: Option<String>,
}
impl DraftPageResponse {
    fn into_page(mut self) -> serde_json::Value {
        self.page["folder_path"] = self.folder_path.into();
        if let Some(status) = self.projection_status {
            self.page["projection_status"] = serde_json::json!(status);
            self.page["storage_path"] = serde_json::json!(self.storage_path);
            self.page["projection_error"] = serde_json::json!(self.projection_error);
        }
        self.page
    }
}

#[derive(Debug, Deserialize)]
struct DraftDiscardResponse {
    status: String,
}

fn normalize_draft_space(space: Option<String>) -> Option<String> {
    space.and_then(|value| {
        let normalized = value.trim();
        (!normalized.is_empty()).then(|| normalized.to_string())
    })
}

async fn create_page_draft_response(
    client: &crate::api::WenlanClient,
    request: DraftWriteRequest,
) -> Result<serde_json::Value, String> {
    let response: DraftPageResponse = client.post_json("/api/pages/drafts", &request).await?;
    Ok(response.into_page())
}

async fn update_page_draft_response(
    client: &crate::api::WenlanClient,
    id: &str,
    request: DraftUpdateRequest,
) -> Result<serde_json::Value, String> {
    let response: DraftPageResponse = client
        .put_json(
            &format!("/api/pages/drafts/{}", percent_encode_path_segment(id)),
            &request,
        )
        .await?;
    Ok(response.into_page())
}

async fn publish_page_draft_response(
    client: &crate::api::WenlanClient,
    id: &str,
    request: DraftVersionRequest,
) -> Result<serde_json::Value, String> {
    let response: DraftPageResponse = client
        .post_json(
            &format!(
                "/api/pages/drafts/{}/publish",
                percent_encode_path_segment(id)
            ),
            &request,
        )
        .await?;
    Ok(response.into_page())
}

async fn discard_page_draft_response(
    client: &crate::api::WenlanClient,
    id: &str,
    request: DraftVersionRequest,
) -> Result<(), String> {
    let response: DraftDiscardResponse = client
        .delete_json(
            &format!("/api/pages/drafts/{}", percent_encode_path_segment(id)),
            &request,
        )
        .await?;
    if response.status == "deleted" {
        Ok(())
    } else {
        Err(format!(
            "discard_page_draft returned unexpected status: {}",
            response.status
        ))
    }
}

#[tauri::command]
pub async fn create_page_draft(
    state: tauri::State<'_, State>,
    client_draft_id: String,
    title: String,
    content: String,
    space: Option<String>,
    folder_path: Option<String>,
) -> Result<serde_json::Value, String> {
    let client = state.read().await.client.clone();
    create_page_draft_response(
        &client,
        DraftWriteRequest {
            draft_id: client_draft_id,
            title,
            content,
            space: normalize_draft_space(space),
            folder_path,
        },
    )
    .await
}

#[tauri::command]
pub async fn update_page_draft(
    state: tauri::State<'_, State>,
    id: String,
    expected_version: i64,
    title: String,
    content: String,
    space: Option<String>,
) -> Result<serde_json::Value, String> {
    let client = state.read().await.client.clone();
    update_page_draft_response(
        &client,
        &id,
        DraftUpdateRequest {
            expected_version,
            title,
            content,
            space: normalize_draft_space(space),
        },
    )
    .await
}

#[tauri::command]
pub async fn publish_page_draft(
    state: tauri::State<'_, State>,
    id: String,
    expected_version: i64,
) -> Result<serde_json::Value, String> {
    let client = state.read().await.client.clone();
    publish_page_draft_response(&client, &id, DraftVersionRequest { expected_version }).await
}

#[tauri::command]
pub async fn discard_page_draft(
    state: tauri::State<'_, State>,
    id: String,
    expected_version: i64,
) -> Result<(), String> {
    let client = state.read().await.client.clone();
    discard_page_draft_response(&client, &id, DraftVersionRequest { expected_version }).await
}

#[cfg(test)]
mod create_page_command_tests {
    use super::*;

    #[test]
    fn authored_page_request_normalizes_the_optional_space_and_sets_the_contract() {
        let request = authored_page_request(
            "  Durable note  ".to_string(),
            "  Source-backed body  ".to_string(),
            Some("  Wenlan  ".to_string()),
        );
        let value = serde_json::to_value(request).unwrap();

        assert_eq!(value["title"], "Durable note");
        assert_eq!(value["content"], "Source-backed body");
        assert_eq!(value["space"], "Wenlan");
        assert_eq!(value["creation_kind"], "authored");
        assert_eq!(value["source_memory_ids"], serde_json::json!([]));
        assert!(value["summary"].is_null());
        assert!(value["entity_id"].is_null());
        assert!(value["workspace"].is_null());
    }

    #[test]
    fn authored_page_request_maps_a_blank_space_to_none() {
        let request = authored_page_request(
            "Title".to_string(),
            "Body".to_string(),
            Some("   ".to_string()),
        );
        let value = serde_json::to_value(request).unwrap();

        assert!(value["space"].is_null());
    }
}

#[cfg(test)]
mod page_draft_command_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn serve_once(
        response_body: &'static str,
    ) -> (crate::api::WenlanClient, tokio::task::JoinHandle<String>) {
        serve_status_once("200 OK", response_body).await
    }

    async fn serve_status_once(
        status: &'static str,
        response_body: &'static str,
    ) -> (crate::api::WenlanClient, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = vec![0_u8; 8192];
            let size = stream.read(&mut bytes).await.unwrap();
            let request = String::from_utf8_lossy(&bytes[..size]).to_string();
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                response_body.len(),
                response_body,
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            request
        });
        (
            crate::api::WenlanClient::with_base_url(format!("http://{address}")),
            handle,
        )
    }

    #[test]
    fn draft_space_normalization_maps_blank_to_none_without_touching_meaningful_names() {
        assert_eq!(normalize_draft_space(Some("   ".to_string())), None);
        assert_eq!(
            normalize_draft_space(Some("  Wenlan  ".to_string())),
            Some("Wenlan".to_string())
        );
    }

    #[tokio::test]
    async fn create_draft_preserves_whitespace_and_uses_the_drafts_collection() {
        let (client, request) =
            serve_once(r#"{"page":{"id":"draft-1","version":1,"status":"draft"}}"#).await;
        let page = create_page_draft_response(
            &client,
            DraftWriteRequest {
                draft_id: "page_client-1".to_string(),
                folder_path: Some("Writing".into()),
                title: "  title  ".to_string(),
                content: "  body  \n".to_string(),
                space: None,
            },
        )
        .await
        .unwrap();
        let request = request.await.unwrap();

        assert_eq!(page["id"], "draft-1");
        assert!(request.starts_with("POST /api/pages/drafts HTTP/1.1\r\n"));
        assert!(request.contains(r#""draft_id":"page_client-1""#));
        assert!(request.contains(r#""folder_path":"Writing""#));
        assert!(request.contains(r#""title":"  title  ""#));
        assert!(request.contains(r#""content":"  body  \n""#));
        assert!(request.contains(r#""space":null"#));
    }

    #[tokio::test]
    async fn update_draft_uses_put_and_snake_case_version_payload() {
        let (client, request) =
            serve_once(r#"{"page":{"id":"draft-1","version":4,"status":"draft"}}"#).await;
        let page = update_page_draft_response(
            &client,
            "draft-1",
            DraftUpdateRequest {
                expected_version: 3,
                title: "Title".to_string(),
                content: "Body".to_string(),
                space: Some("Wenlan".to_string()),
            },
        )
        .await
        .unwrap();
        let request = request.await.unwrap();

        assert_eq!(page["version"], 4);
        assert!(request.starts_with("PUT /api/pages/drafts/draft-1 HTTP/1.1\r\n"));
        assert!(request.contains(r#""expected_version":3"#));
        assert!(request.contains(r#""space":"Wenlan""#));
    }

    #[tokio::test]
    async fn publish_draft_posts_the_version_and_unwraps_the_page() {
        let (client, request) =
            serve_once(r#"{"page":{"id":"draft-1","version":4,"status":"active"},"folder_path":"Writing","projection_status":"pending","projection_error":"Folder unavailable"}"#).await;
        let page = publish_page_draft_response(
            &client,
            "draft-1",
            DraftVersionRequest {
                expected_version: 3,
            },
        )
        .await
        .unwrap();
        let request = request.await.unwrap();

        assert_eq!(page["status"], "active");
        assert_eq!(page["folder_path"], "Writing");
        assert_eq!(page["projection_status"], "pending");
        assert_eq!(page["projection_error"], "Folder unavailable");
        assert!(request.starts_with("POST /api/pages/drafts/draft-1/publish HTTP/1.1\r\n"));
        assert!(request.contains(r#""expected_version":3"#));
    }

    #[tokio::test]
    async fn discard_draft_sends_a_versioned_delete_body() {
        let (client, request) = serve_once(r#"{"status":"deleted"}"#).await;
        discard_page_draft_response(
            &client,
            "draft-1",
            DraftVersionRequest {
                expected_version: 4,
            },
        )
        .await
        .unwrap();
        let request = request.await.unwrap();

        assert!(request.starts_with("DELETE /api/pages/drafts/draft-1 HTTP/1.1\r\n"));
        assert!(request.contains(r#""expected_version":4"#));
    }

    #[tokio::test]
    async fn structured_daemon_conflict_json_survives_the_tauri_string_boundary() {
        let body = r#"{"code":"page_title_conflict","error":"exists","existing_page_id":"page-9","existing_page_title":"Existing"}"#;
        let (client, request) = serve_status_once("409 Conflict", body).await;
        let error = publish_page_draft_response(
            &client,
            "draft-1",
            DraftVersionRequest {
                expected_version: 3,
            },
        )
        .await
        .unwrap_err();
        request.await.unwrap();

        assert!(error.contains(body));
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum UpdatePageOutcome {
    Saved {
        #[serde(rename = "sourcesPutBack", skip_serializing_if = "Option::is_none")]
        sources_put_back: Option<serde_json::Value>,
        /// Present only when the save carried `confirm_basis`.
        #[serde(rename = "basisConfirm", skip_serializing_if = "Option::is_none")]
        basis_confirm: Option<wenlan_types::page_basis::BasisConfirmOutcome>,
        /// AI tools this save's rule change left as they are (UX-SKILL-39).
        #[serde(rename = "skippedTools", skip_serializing_if = "Vec::is_empty")]
        skipped_tools: Vec<wenlan_types::personal_rules::SkippedTool>,
    },
    UpgradeRequired {
        #[serde(rename = "reportedVersion")]
        reported_version: String,
        #[serde(rename = "requiredFloor")]
        required_floor: String,
    },
    Conflict {
        message: String,
    },
    Failure {
        kind: UpdatePageFailureKind,
        status: u16,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePageFailureKind {
    NotFound,
    AuthRequired,
    PayloadTooLarge,
    Validation,
    RateLimited,
    Server,
    Other,
}

#[derive(Deserialize)]
struct DaemonErrorEnvelope {
    error: String,
}

fn page_update_error_message(status: u16, body: &str) -> String {
    if let Ok(envelope) = serde_json::from_str::<DaemonErrorEnvelope>(body) {
        if !envelope.error.trim().is_empty() {
            return envelope.error;
        }
    }

    if status == 409 {
        return "Page changed while you were editing.".to_string();
    }

    let body = body.trim();
    if body.is_empty() {
        format!("HTTP {status}")
    } else {
        body.to_string()
    }
}

fn map_page_update_result(
    result: Result<responses::ManualPageWriteResponse, crate::api::PageUpdateRequestError>,
) -> Result<UpdatePageOutcome, String> {
    match result {
        Ok(response) if response.ok => Ok(UpdatePageOutcome::Saved {
            sources_put_back: response
                .sources_put_back
                .map(|report| serde_json::to_value(report).expect("source report serializes")),
            basis_confirm: response.basis_confirm,
            skipped_tools: response.skipped_tools,
        }),
        Ok(_) => Ok(UpdatePageOutcome::Failure {
            kind: UpdatePageFailureKind::Other,
            status: 200,
            message: "Daemon did not confirm the page update.".to_string(),
        }),
        Err(crate::api::PageUpdateRequestError::TransportOrDecode(message)) => Err(message),
        Err(crate::api::PageUpdateRequestError::Http { status, body }) => {
            let message = page_update_error_message(status, &body);
            if status == 409 {
                return Ok(UpdatePageOutcome::Conflict { message });
            }

            let kind = match status {
                404 => UpdatePageFailureKind::NotFound,
                401 | 403 => UpdatePageFailureKind::AuthRequired,
                413 => UpdatePageFailureKind::PayloadTooLarge,
                400 | 422 => UpdatePageFailureKind::Validation,
                429 => UpdatePageFailureKind::RateLimited,
                500..=599 => UpdatePageFailureKind::Server,
                _ => UpdatePageFailureKind::Other,
            };
            Ok(UpdatePageOutcome::Failure {
                kind,
                status,
                message,
            })
        }
    }
}

// Stable v0.14.1 is the first released artifact proven to preserve exact page
// source while retaining the v0.14.0 CAS/idempotency contract.
const PAGE_EDIT_DAEMON_FLOOR: &str = "0.14.1";

/// Parse `major.minor.patch`, rejecting any pre-release: a `-rc` build has not
/// shipped the contract yet, so gating on it must not unlock behavior tied to
/// that contract. Build metadata (`+sha`) does not affect precedence and is
/// ignored.
///
/// Hand-rolled rather than pulled from the `semver` crate because adding a
/// dependency means editing `app/Cargo.toml`, which the release-please guard
/// hook blocks. Shared by every daemon-floor gate in this crate — page edits
/// (`daemon_version_supports_page_edit` below) and page reviews
/// (`crate::page_review::daemon_version_supports_review`) both parse the
/// version they read from `/api/health` through this one function.
pub(crate) fn parse_release_version(version: &str) -> Option<(u64, u64, u64)> {
    let core = version.split('+').next()?;
    if core.contains('-') {
        return None;
    }
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn daemon_version_supports_page_edit(version: &str) -> bool {
    let Some(candidate) = parse_release_version(version) else {
        return false;
    };
    let floor = parse_release_version(PAGE_EDIT_DAEMON_FLOOR)
        .expect("page editor daemon floor is a static valid release version");

    candidate >= floor
}

fn page_edit_upgrade_required(reported_version: &str) -> Option<UpdatePageOutcome> {
    (!daemon_version_supports_page_edit(reported_version)).then(|| {
        UpdatePageOutcome::UpgradeRequired {
            reported_version: reported_version.to_string(),
            required_floor: PAGE_EDIT_DAEMON_FLOOR.to_string(),
        }
    })
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageEditorDiagnosticEvent {
    DaemonFloorBlocked,
    EditorFallback,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageEditorFallbackReason {
    Load,
    Construction,
}

fn page_editor_diagnostic_message(
    event: PageEditorDiagnosticEvent,
    reported_version: Option<&str>,
    required_floor: Option<&str>,
    reason: Option<PageEditorFallbackReason>,
) -> Result<String, String> {
    match event {
        PageEditorDiagnosticEvent::DaemonFloorBlocked => {
            if reason.is_some() {
                return Err("daemon floor diagnostic cannot contain a fallback reason".to_string());
            }
            let required_floor =
                required_floor.ok_or_else(|| "required floor is missing".to_string())?;
            Ok(format!(
                "[page-editor] daemon_floor_blocked reported_version={} required_floor={required_floor}",
                reported_version.unwrap_or("unavailable"),
            ))
        }
        PageEditorDiagnosticEvent::EditorFallback => {
            if reported_version.is_some() || required_floor.is_some() {
                return Err("editor fallback diagnostic cannot contain daemon fields".to_string());
            }
            let reason = match reason.ok_or_else(|| "fallback reason is missing".to_string())? {
                PageEditorFallbackReason::Load => "load",
                PageEditorFallbackReason::Construction => "construction",
            };
            Ok(format!("[page-editor] editor_fallback reason={reason}"))
        }
    }
}

#[tauri::command]
pub fn record_page_editor_diagnostic(
    event: PageEditorDiagnosticEvent,
    reported_version: Option<String>,
    required_floor: Option<String>,
    reason: Option<PageEditorFallbackReason>,
) -> Result<(), String> {
    let message = page_editor_diagnostic_message(
        event,
        reported_version.as_deref(),
        required_floor.as_deref(),
        reason,
    )?;
    log::warn!("{message}");
    Ok(())
}

#[cfg(test)]
mod update_page_outcome_tests {
    use super::*;
    use crate::api::PageUpdateRequestError;

    #[test]
    fn successful_page_write_maps_to_saved() {
        let result = map_page_update_result(Ok(responses::ManualPageWriteResponse {
            sources_put_back: None,
            ok: true,
            projection_status: responses::PageProjectionStatus::Synced,
            projection_error: None,
            basis_confirm: None,
            skipped_tools: Vec::new(),
        }));

        assert_eq!(
            result,
            Ok(UpdatePageOutcome::Saved {
                sources_put_back: None,
                basis_confirm: None,
                skipped_tools: Vec::new(),
            })
        );
    }

    #[test]
    fn a_save_that_confirmed_a_basis_reports_what_became_of_it() {
        use wenlan_types::page_basis::BasisConfirmOutcome;
        for outcome in [
            BasisConfirmOutcome::Confirmed,
            BasisConfirmOutcome::MovedOn,
            BasisConfirmOutcome::NotSaved,
        ] {
            let result = map_page_update_result(Ok(responses::ManualPageWriteResponse {
                sources_put_back: None,
                ok: true,
                projection_status: responses::PageProjectionStatus::Synced,
                projection_error: None,
                basis_confirm: Some(outcome),
                skipped_tools: Vec::new(),
            }));
            assert_eq!(
                result,
                Ok(UpdatePageOutcome::Saved {
                    sources_put_back: None,
                    basis_confirm: Some(outcome),
                    skipped_tools: Vec::new(),
                })
            );
        }
    }

    #[test]
    fn the_saved_outcome_serializes_with_camel_case_basis_confirm_only_when_present() {
        let plain = serde_json::to_value(UpdatePageOutcome::Saved {
            sources_put_back: None,
            basis_confirm: None,
            skipped_tools: Vec::new(),
        })
        .unwrap();
        assert_eq!(plain, serde_json::json!({ "outcome": "saved" }));
        let confirmed = serde_json::to_value(UpdatePageOutcome::Saved {
            sources_put_back: None,
            basis_confirm: Some(wenlan_types::page_basis::BasisConfirmOutcome::MovedOn),
            skipped_tools: Vec::new(),
        })
        .unwrap();
        assert_eq!(
            confirmed,
            serde_json::json!({ "outcome": "saved", "basisConfirm": "moved_on" })
        );
        let skipped = serde_json::to_value(UpdatePageOutcome::Saved {
            sources_put_back: None,
            basis_confirm: None,
            skipped_tools: vec![wenlan_types::personal_rules::SkippedTool {
                tool: "codexcli".into(),
                reason: "Edited outside Wenlan.".into(),
                reason_code: None,
            }],
        })
        .unwrap();
        assert_eq!(
            skipped,
            serde_json::json!({ "outcome": "saved", "skippedTools": [
                { "tool": "codexcli", "reason": "Edited outside Wenlan." }
            ] })
        );
    }

    #[test]
    fn conflict_envelope_maps_to_typed_conflict() {
        let result = map_page_update_result(Err(PageUpdateRequestError::Http {
            status: 409,
            body: r#"{"error":"expected version 7, found 8"}"#.to_string(),
        }));

        assert_eq!(
            result,
            Ok(UpdatePageOutcome::Conflict {
                message: "expected version 7, found 8".to_string(),
            })
        );
    }
}

#[cfg(test)]
mod page_editor_diagnostic_tests {
    use super::*;

    #[test]
    fn daemon_floor_log_contains_versions_but_no_page_or_source_field() {
        let message = page_editor_diagnostic_message(
            PageEditorDiagnosticEvent::DaemonFloorBlocked,
            Some("0.13.9"),
            Some("0.14.0"),
            None,
        )
        .unwrap();

        assert_eq!(
            message,
            "[page-editor] daemon_floor_blocked reported_version=0.13.9 required_floor=0.14.0"
        );
        assert!(!message.contains("page_id"));
        assert!(!message.contains("content"));
    }
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn update_page(
    state: tauri::State<'_, State>,
    id: String,
    content: String,
    expected_version: i64,
    caller_id: String,
    operation_id: String,
    confirm_basis: Option<wenlan_types::page_basis::ConfirmBasisInput>,
    restored_from: Option<i64>,
) -> Result<UpdatePageOutcome, String> {
    if caller_id != "wenlan-app" {
        return Err("Unsupported page-update caller identity".to_string());
    }
    if operation_id.trim().is_empty() {
        return Err("Page-update operation identity is required".to_string());
    }

    let client = state.read().await.client.clone();
    let health = client.health().await?;
    if let Some(outcome) = page_edit_upgrade_required(&health.version) {
        log::warn!(
            "[page-editor] blocked save: daemon_version={} required_floor={}",
            health.version,
            PAGE_EDIT_DAEMON_FLOOR,
        );
        return Ok(outcome);
    }

    let req = requests::ManualPageEditRequest {
        edit: requests::UpdatePageRequest {
            content,
            source_memory_ids: Vec::new(),
            expected_version: Some(expected_version),
            caller_id: Some("wenlan-app".to_string()),
            operation_id: Some(operation_id),
        },
        minor: None,
        confirm_basis,
        restored_from,
    };
    map_page_update_result(client.post_page_update(&id, &req).await)
}

/// Fix now: the person's Claude Code rewrites one selected stretch of a page.
#[tauri::command]
pub async fn fix_page_range(
    state: tauri::State<'_, State>,
    id: String,
    request: requests::FixPageRangeRequest,
    tool: Option<String>,
) -> Result<responses::FixPageRangeResponse, String> {
    let client = daemon_client(&state).await;
    client
        .post_json_as_person(&fix_page_range_path(&id, tool.as_deref()), &request)
        .await
}

/// Fix now, second half: correct the memory or page the fixed sentence came from.
#[tauri::command]
pub async fn fix_page_source(
    state: tauri::State<'_, State>,
    id: String,
    request: requests::FixSourceRequest,
    tool: Option<String>,
) -> Result<responses::FixSourceReport, String> {
    let client = daemon_client(&state).await;
    client
        .post_json_as_person(&fix_source_path(&id, tool.as_deref()), &request)
        .await
}

fn fix_source_path(id: &str, tool: Option<&str>) -> String {
    fix_page_range_path(id, tool).replacen("/fix", "/fix/source", 1)
}

/// The fix route for page `id`, saying which tool the box named, so the
/// daemon never asks another one. Without a tool, Claude Code alone.
fn fix_page_range_path(id: &str, tool: Option<&str>) -> String {
    let path = format!(
        "/api/pages/{}/fix",
        crate::api::percent_encode_path_segment(id)
    );
    match tool {
        Some(tool @ ("claude-code" | "codex")) => {
            format!("{path}?{}={tool}", requests::FIX_TOOL_QUERY)
        }
        _ => path,
    }
}

/// The tool Fix now would ask (`claude-code`, `codex` or `none`), for the
/// box to name before the person presses Fix; `held-back` for none because
/// an installed Codex failed its self-test; `None` from an older Wenlan.
#[tauri::command]
pub async fn get_fix_tool(state: tauri::State<'_, State>) -> Result<Option<String>, String> {
    let client = state.read().await.client.clone();
    let status = client.status().await?;
    Ok(match status.fix_tool.as_deref() {
        Some("none") if status.fix_codex_held_back => Some("held-back".to_string()),
        _ => status.fix_tool,
    })
}

#[tauri::command]
pub async fn archive_page(state: tauri::State<'_, State>, id: String) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let _: responses::PageRemovalResponse = archive_page_response(&client, &id).await?;
    Ok(())
}

#[tauri::command]
pub async fn delete_page(state: tauri::State<'_, State>, id: String) -> Result<(), String> {
    let client = daemon_client(&state).await;
    let _: responses::PageRemovalResponse = delete_page_response(&client, &id).await?;
    Ok(())
}

/// The person archives a page from the app. It carries the person marker, so
/// the daemon lets the person archive a page they wrote.
async fn archive_page_response(
    client: &crate::api::WenlanClient,
    id: &str,
) -> Result<responses::PageRemovalResponse, String> {
    client
        .post_empty_as_person(&format!(
            "/api/pages/{}/archive",
            percent_encode_path_segment(id)
        ))
        .await
}

/// The person deletes a page for good from the app (the confirmation says it
/// cannot be undone). Without `permanent=true` and the person marker the
/// daemon would only archive it.
async fn delete_page_response(
    client: &crate::api::WenlanClient,
    id: &str,
) -> Result<responses::PageRemovalResponse, String> {
    client
        .delete_path_as_person(&format!(
            "/api/pages/{}?permanent=true",
            percent_encode_path_segment(id)
        ))
        .await
}

#[cfg(test)]
mod page_status_command_type_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn serve_status_once(
        status: &'static str,
        response_body: &'static str,
    ) -> (crate::api::WenlanClient, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = vec![0_u8; 8192];
            let size = stream.read(&mut bytes).await.unwrap();
            let request = String::from_utf8_lossy(&bytes[..size]).to_string();
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                response_body.len(),
                response_body,
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            request
        });
        (
            crate::api::WenlanClient::with_base_url(format!("http://{address}")),
            handle,
        )
    }

    #[allow(dead_code)]
    async fn archive_page_response_uses_typed_status_envelope(client: crate::api::WenlanClient) {
        let _: Result<responses::PageRemovalResponse, String> =
            archive_page_response(&client, "page").await;
    }

    #[allow(dead_code)]
    async fn delete_page_response_uses_typed_status_envelope(client: crate::api::WenlanClient) {
        let _: Result<responses::PageRemovalResponse, String> =
            delete_page_response(&client, "page").await;
    }

    #[allow(dead_code)]
    async fn page_commands_keep_void_tauri_surface(state: tauri::State<'_, State>) {
        let _: Result<(), String> = archive_page(state.clone(), String::new()).await;
        let _: Result<(), String> = delete_page(state, String::new()).await;
    }

    #[test]
    fn page_status_response_deserializes_daemon_payloads() {
        let archived: responses::PageRemovalResponse = serde_json::from_value(serde_json::json!({
            "status": "archived", "restorable": true, "version": 3
        }))
        .unwrap();
        assert_eq!(archived.status, responses::PageRemovalStatus::Archived);
        assert!(archived.restorable);

        let deleted: responses::PageRemovalResponse = serde_json::from_value(serde_json::json!({
            "status": "deleted", "restorable": false
        }))
        .unwrap();
        assert_eq!(deleted.status, responses::PageRemovalStatus::Deleted);
    }

    #[tokio::test]
    async fn delete_page_uses_the_permanent_delete_route() {
        let (client, request) =
            serve_status_once("200 OK", r#"{"status":"deleted","restorable":false}"#).await;

        let response = delete_page_response(&client, "page-delete-me")
            .await
            .unwrap();
        let request = request.await.unwrap();

        assert_eq!(response.status, responses::PageRemovalStatus::Deleted);
        assert!(
            request.starts_with("DELETE /api/pages/page-delete-me?permanent=true HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(
            request
                .to_ascii_lowercase()
                .contains("x-wenlan-caller: person\r\n"),
            "{request}"
        );
    }

    #[tokio::test]
    async fn archive_page_carries_the_person_marker() {
        let (client, request) = serve_status_once(
            "200 OK",
            r#"{"status":"archived","restorable":true,"version":2}"#,
        )
        .await;

        archive_page_response(&client, "page-archive-me")
            .await
            .unwrap();
        let request = request.await.unwrap();

        assert!(request.starts_with("POST /api/pages/page-archive-me/archive HTTP/1.1\r\n"));
        assert!(
            request
                .to_ascii_lowercase()
                .contains("x-wenlan-caller: person\r\n"),
            "{request}"
        );
    }

    /// UX-SKILL-14: Remove pressed in the app goes out as the person's own
    /// press, with the person marker and no tool name.
    #[tokio::test]
    async fn ux_skill_14_remove_saved_rule_carries_the_person_marker_and_no_tool_name() {
        let (client, request) = serve_status_once(
            "200 OK",
            r#"{"status":"removed","id":"rule-1","page_id":"page-1","page_title":"Rules I saved","message":"Removed."}"#,
        )
        .await;

        let response = remove_saved_rule_response(&client, "rule 1").await.unwrap();
        let request = request.await.unwrap();

        assert_eq!(response.status, wenlan_types::SavedRuleStatus::Removed);
        assert!(
            request.starts_with("POST /api/skills/rules/rule%201/remove HTTP/1.1\r\n"),
            "{request}"
        );
        let lower = request.to_ascii_lowercase();
        assert!(lower.contains("x-wenlan-caller: person\r\n"), "{request}");
        assert!(!lower.contains("x-agent-name"), "{request}");
    }

    /// Turning a tool on or off, renaming it and removing it go out as the
    /// person's own press, with the person marker and no tool name.
    #[tokio::test]
    async fn turning_a_tool_on_or_off_and_removing_it_carry_the_person_marker() {
        let (client, request) = serve_status_once(
            "200 OK",
            r#"{"id":"a1","name":"off-bot","agent_type":"api","description":null,"enabled":true,"trust_level":"full","last_seen_at":null,"memory_count":0,"created_at":1,"updated_at":2}"#,
        )
        .await;
        let req = requests::UpdateAgentRequest {
            agent_type: None,
            description: None,
            enabled: Some(true),
            trust_level: None,
            display_name: Some("Off Bot".into()),
        };
        update_agent_response(&client, "off bot", &req)
            .await
            .unwrap();
        let request = request.await.unwrap();
        assert!(
            request.starts_with("PUT /api/agents/off%20bot HTTP/1.1\r\n"),
            "{request}"
        );
        let lower = request.to_ascii_lowercase();
        assert!(lower.contains("x-wenlan-caller: person\r\n"), "{request}");
        assert!(!lower.contains("x-agent-name"), "{request}");

        let (client, request) = serve_status_once("200 OK", r#"{"deleted":"off-bot"}"#).await;
        delete_agent_response(&client, "off bot").await.unwrap();
        let request = request.await.unwrap();
        assert!(
            request.starts_with("DELETE /api/agents/off%20bot HTTP/1.1\r\n"),
            "{request}"
        );
        let lower = request.to_ascii_lowercase();
        assert!(lower.contains("x-wenlan-caller: person\r\n"), "{request}");
        assert!(!lower.contains("x-agent-name"), "{request}");
    }

    #[tokio::test]
    async fn delete_page_forwards_daemon_failures() {
        let (client, request) =
            serve_status_once("503 Service Unavailable", r#"{"error":"offline"}"#).await;

        let error = delete_page_response(&client, "page-delete-me")
            .await
            .unwrap_err();
        let request = request.await.unwrap();

        assert!(request.starts_with("DELETE /api/pages/page-delete-me?permanent=true HTTP/1.1\r\n"));
        assert!(error.contains("HTTP DELETE /api/pages/page-delete-me?permanent=true returned 503"));
    }
}

#[cfg(test)]
mod search_response_type_tests {
    use super::*;

    fn search_result(source: &str, source_id: &str) -> SearchResult {
        SearchResult {
            waiting_for_update: false,
            open_question: false,
            on_hold: None,
            basis: Vec::new(),
            code_basis: Vec::new(),
            matched_section: None,
            id: format!("{source_id}-hit"),
            content: format!("{source} content"),
            source: source.to_string(),
            source_id: source_id.to_string(),
            title: format!("{source} hit"),
            url: None,
            chunk_index: 0,
            last_modified: 0,
            score: 0.9,
            chunk_type: None,
            language: None,
            semantic_unit: None,
            memory_type: if source == "memory" {
                Some("fact".to_string())
            } else {
                None
            },
            space: None,
            source_agent: None,
            confidence: None,
            confirmed: None,
            stability: None,
            supersedes: None,
            summary: None,
            entity_id: None,
            entity_name: None,
            quality: None,
            importance: None,
            event_date: None,
            is_archived: false,
            is_recap: false,
            structured_fields: None,
            retrieval_cue: None,
            source_text: None,
            content_hash: None,
            raw_score: 0.0,
            version: 1,
            pending_revision: false,
            merged_from: None,
            last_delta_summary: None,
        }
    }

    #[test]
    fn search_results_include_supplemental_pages() {
        let resp = responses::SearchResponse {
            results: vec![],
            took_ms: 1.0,
            supplemental_pages: Some(vec![search_result("page", "page_1")]),
        };

        let results = search_results_from_response(resp);

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].source, "page");
        assert_eq!(results[0].source_id, "page_1");
    }
}

/// Build the `/api/pages` query string. Shared by `list_pages` and
/// `list_pages_explicit_browse`, which differ only in the client verb they
/// dispatch to.
fn pages_query_path(
    status: Option<String>,
    domain: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> String {
    let mut params: Vec<String> = Vec::new();
    if let Some(s) = status {
        params.push(format!("status={}", percent_encode_path_segment(&s)));
    }
    if let Some(d) = domain {
        params.push(format!("domain={}", percent_encode_path_segment(&d)));
    }
    if let Some(l) = limit {
        params.push(format!("limit={}", l));
    }
    if let Some(o) = offset {
        params.push(format!("offset={}", o));
    }
    if params.is_empty() {
        "/api/pages".to_string()
    } else {
        format!("/api/pages?{}", params.join("&"))
    }
}

#[tauri::command]
pub async fn list_pages(
    state: tauri::State<'_, State>,
    status: Option<String>,
    domain: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<Vec<responses::PageInventoryEntry>, String> {
    let client = state.read().await.client.clone();
    let path = pages_query_path(status, domain, limit, offset);
    let resp: responses::PageInventoryResponse = client.get_json(&path).await?;
    Ok(resp.pages)
}

#[tauri::command]
pub async fn search_pages(
    state: tauri::State<'_, State>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<Page>, String> {
    let client = state.read().await.client.clone();
    let req = requests::SearchPagesRequest {
        query,
        limit,
        page_type: None,
        space: None,
    };
    let resp: responses::SearchPagesResponse = client.post_json("/api/pages/search", &req).await?;
    Ok(resp.pages)
}

// ── M5 truth axes: explicit-browse variants ─────────────────────────────
// Same requests as `list_pages`/`search_pages`/`get_page` above, but carrying
// the two-header marker the daemon's truth guard requires before it will
// attach `Page.truth` to a Collection- or NamedPage-shaped response
// (`crates/wenlan-core/src/truth_manifest.rs`). Call these only from a
// human-initiated wiki browse (the pages list, search results, or a page
// detail view a person navigated to) — never from a background poll or an
// agent-driven read, since the daemon durably records every marked call.

#[tauri::command]
pub async fn list_pages_explicit_browse(
    state: tauri::State<'_, State>,
    status: Option<String>,
    domain: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<Vec<responses::PageInventoryEntry>, String> {
    let client = state.read().await.client.clone();
    let path = pages_query_path(status, domain, limit, offset);
    let resp: responses::PageInventoryResponse = client.get_json_explicit_browse(&path).await?;
    Ok(resp.pages)
}

#[tauri::command]
pub async fn get_page_explicit_browse(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<Option<serde_json::Value>, String> {
    let client = state.read().await.client.clone();
    match client
        .get_json_explicit_browse::<serde_json::Value>(&format!(
            "/api/pages/{}",
            percent_encode_path_segment(&id)
        ))
        .await
    {
        Ok(wire) => Ok(page_from_wire(wire)),
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("404") || msg.to_lowercase().contains("not found") {
                Ok(None)
            } else {
                Err(format!("get_page_explicit_browse failed: {}", msg))
            }
        }
    }
}

#[tauri::command]
pub async fn get_truth_status(
    state: tauri::State<'_, State>,
) -> Result<Option<crate::api::TruthStatus>, String> {
    let client = state.read().await.client.clone();
    client.truth_status().await
}

#[tauri::command]
pub async fn get_page_sources(
    state: tauri::State<'_, State>,
    page_id: String,
) -> Result<Vec<wenlan_types::PageSourceWithMemory>, String> {
    let client = { state.read().await.client.clone() };
    client.get_page_sources(&page_id).await
}

#[tauri::command]
pub async fn get_session_detail(
    state: tauri::State<'_, State>,
    session_id: String,
) -> Result<Option<wenlan_types::SessionDetailResponse>, String> {
    let client = { state.read().await.client.clone() };
    client.get_session_detail(&session_id).await
}

/// Things with the newest activity first (UX-HOME-1).
#[tauri::command]
pub async fn list_things(
    state: tauri::State<'_, State>,
) -> Result<Vec<wenlan_types::ThingSummary>, String> {
    let client = { state.read().await.client.clone() };
    Ok(client.list_things().await?.things)
}

/// Each thing with the points its nights wrote that still stand, so the big
/// map draws them around the thing (UX-CHAT-5).
#[tauri::command]
pub async fn list_thing_night_points(
    state: tauri::State<'_, State>,
) -> Result<Vec<wenlan_types::ThingNightPoints>, String> {
    let client = { state.read().await.client.clone() };
    Ok(client.list_thing_night_points().await?.things)
}

#[tauri::command]
pub async fn get_thing(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<wenlan_types::ThingDetailResponse, String> {
    let client = { state.read().await.client.clone() };
    client.get_thing(&id).await
}

#[tauri::command]
pub async fn get_thing_map(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<wenlan_types::ThingMapResponse, String> {
    let client = { state.read().await.client.clone() };
    client.get_thing_map(&id).await
}

/// Sentences from conversations, for search (UX-FIND-1).
#[tauri::command]
pub async fn search_conversations(
    state: tauri::State<'_, State>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<wenlan_types::conversations::ConversationHit>, String> {
    let client = { state.read().await.client.clone() };
    Ok(client
        .search_conversations(&query, limit.unwrap_or(5))
        .await?
        .hits)
}

/// The whole conversation, for "show all" (UX-FIND-2).
#[tauri::command]
pub async fn get_conversation_lines(
    state: tauri::State<'_, State>,
    session_id: String,
) -> Result<wenlan_types::conversations::ConversationLinesResponse, String> {
    let client = { state.read().await.client.clone() };
    client.conversation_lines(&session_id).await
}

/// The lines of its conversation a memory came from (UX-WHO-6).
#[tauri::command]
pub async fn get_memory_said(
    state: tauri::State<'_, State>,
    source_id: String,
) -> Result<wenlan_types::conversations::MemorySaidResponse, String> {
    let client = { state.read().await.client.clone() };
    client.memory_said(&source_id).await
}

#[tauri::command]
pub async fn rename_thing(
    state: tauri::State<'_, State>,
    id: String,
    title: String,
) -> Result<wenlan_types::ThingSummary, String> {
    let client = { state.read().await.client.clone() };
    client.rename_thing(&id, title).await
}

/// Take a thing off "what you're working on" until its next conversation
/// (UX-HOME-5).
#[tauri::command]
pub async fn hide_thing(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<wenlan_types::ThingSummary, String> {
    let client = { state.read().await.client.clone() };
    client.hide_thing(&id).await
}

/// Answer a merge proposal on a thing's page (UX-THING-3): merge `other_id`
/// into `id`, or keep the two apart.
#[tauri::command]
pub async fn answer_thing_merge(
    state: tauri::State<'_, State>,
    id: String,
    other_id: String,
    merge: bool,
) -> Result<wenlan_types::ThingSummary, String> {
    let client = { state.read().await.client.clone() };
    client.answer_thing_merge(&id, &other_id, merge).await
}

/// The person answers a proposal on a thing's map (UX-WHO-2): `accept`
/// lands the change, otherwise it is dropped.
#[tauri::command]
pub async fn answer_thing_map_proposal(
    state: tauri::State<'_, State>,
    id: String,
    revision: i64,
    proposal_id: String,
    accept: bool,
) -> Result<wenlan_types::ThingMapOpsResponse, String> {
    let client = { state.read().await.client.clone() };
    let op = if accept {
        wenlan_types::ThingMapOp::Accept { proposal_id }
    } else {
        wenlan_types::ThingMapOp::Reject { proposal_id }
    };
    client
        .answer_thing_map_proposal(
            &id,
            wenlan_types::ThingMapOpsRequest {
                expected_revision: revision,
                ops: vec![op],
            },
        )
        .await
}

/// Take back the newest night that steeped a thing's points into long-term
/// memory (UX-CHAT-5).
#[tauri::command]
pub async fn undo_thing_dream(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<wenlan_types::ThingSummary, String> {
    let client = { state.read().await.client.clone() };
    client.undo_thing_dream(&id).await
}

/// Take back one tidy a night made on a thing (UX-GRAPH-7).
#[tauri::command]
pub async fn undo_thing_tidy(
    state: tauri::State<'_, State>,
    id: String,
    memory_id: String,
) -> Result<wenlan_types::ThingSummary, String> {
    let client = { state.read().await.client.clone() };
    client.undo_thing_tidy(&id, &memory_id).await
}

/// Take back the whole night on the big map (UX-GRAPH-5): every thing whose
/// newest night ran at or after `since`, Unix seconds.
#[tauri::command]
pub async fn undo_nights(
    state: tauri::State<'_, State>,
    since: i64,
) -> Result<wenlan_types::NightsUndo, String> {
    let client = { state.read().await.client.clone() };
    client.undo_nights(since).await
}

/// The one-time pass over old memories while it stands, for the big map's
/// line (UX-GRAPH-7); `None` when it never ran or was taken back.
#[tauri::command]
pub async fn get_old_memory_pass(
    state: tauri::State<'_, State>,
) -> Result<Option<wenlan_types::OldMemoryPass>, String> {
    let client = { state.read().await.client.clone() };
    Ok(client.get_old_memory_pass().await?.pass)
}

/// Take the whole pass over old memories back (UX-GRAPH-7).
#[tauri::command]
pub async fn undo_old_memory_pass(
    state: tauri::State<'_, State>,
) -> Result<Option<wenlan_types::OldMemoryPass>, String> {
    let client = { state.read().await.client.clone() };
    Ok(client.undo_old_memory_pass().await?.pass)
}

/// What AI tools remember on this computer, and following, if it is on.
#[tauri::command]
pub async fn get_ai_memory_import(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::ai_memory_import::AiMemoryImportStatus, String> {
    let client = { state.read().await.client.clone() };
    client.get_ai_memory_import().await
}

/// The person turns following AI tools' memory on.
#[tauri::command]
pub async fn start_ai_memory_import(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::ai_memory_import::AiMemoryImportSummary, String> {
    let client = { state.read().await.client.clone() };
    client.start_ai_memory_import().await
}

/// The person turns following AI tools' memory off.
#[tauri::command]
pub async fn stop_ai_memory_import(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::ai_memory_import::AiMemoryImportUndo, String> {
    let client = { state.read().await.client.clone() };
    client.stop_ai_memory_import().await
}

/// The person takes back what following brought in from one AI tool.
#[tauri::command]
pub async fn undo_ai_memory_tool(
    state: tauri::State<'_, State>,
    tool: String,
) -> Result<wenlan_types::ai_memory_import::AiMemoryToolUndo, String> {
    let client = { state.read().await.client.clone() };
    client.undo_ai_memory_tool(&tool).await
}

/// Asks whether this window tells the person, once, that following
/// brought something in (the daemon gives the notice to one asker only).
#[tauri::command]
pub async fn tell_ai_memory_import(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::ai_memory_import::AiMemoryTold, String> {
    let client = { state.read().await.client.clone() };
    client.tell_ai_memory_import().await
}

/// The person follows an AI tool they stopped following again.
#[tauri::command]
pub async fn follow_ai_memory_tool(
    state: tauri::State<'_, State>,
    tool: String,
) -> Result<wenlan_types::ai_memory_import::AiMemoryImportSummary, String> {
    let client = { state.read().await.client.clone() };
    client.follow_ai_memory_tool(&tool).await
}

/// The person has a project's memories sorted into topics (UX-MEM-12).
#[tauri::command]
pub async fn sort_memory_topics(
    state: tauri::State<'_, State>,
    project: requests::MemoryProject,
) -> Result<wenlan_types::ai_memory_import::MemoryTopicSort, String> {
    let client = { state.read().await.client.clone() };
    client.sort_memory_topics(project).await
}

/// Move a conversation between things (UX-THING-1): into `to_thing_id`, or
/// into a new thing named `new_title`.
#[tauri::command]
pub async fn move_session_thing(
    state: tauri::State<'_, State>,
    session_id: String,
    from_thing_id: String,
    to_thing_id: Option<String>,
    new_title: Option<String>,
) -> Result<wenlan_types::ThingSummary, String> {
    let client = { state.read().await.client.clone() };
    client
        .move_session_thing(
            &session_id,
            wenlan_types::ThingMoveRequest {
                from_thing_id,
                to_thing_id,
                new_title,
            },
        )
        .await
}

/// Where a page that keeps an original came from (UX-ART-2).
#[tauri::command]
pub async fn get_page_original(
    state: tauri::State<'_, State>,
    page_id: String,
) -> Result<Option<wenlan_types::originals::PageOriginalResponse>, String> {
    let client = { state.read().await.client.clone() };
    client.get_page_original(&page_id).await
}

/// A page's look and its versions (UX-LOOK-1).
#[tauri::command]
pub async fn get_page_look(
    state: tauri::State<'_, State>,
    page_id: String,
) -> Result<wenlan_types::page_look::PageLookResponse, String> {
    let client = { state.read().await.client.clone() };
    client.get_page_look(&page_id).await
}

/// `window.wenlan` for one page's look (UX-LOOK-4).
#[tauri::command]
pub async fn get_page_look_data(
    state: tauri::State<'_, State>,
    page_id: String,
) -> Result<wenlan_types::page_look::LookData, String> {
    let client = { state.read().await.client.clone() };
    client.get_page_look_data(&page_id).await
}

/// The person takes a page's look off; every version stays (UX-LOOK-5).
#[tauri::command]
pub async fn remove_page_look(
    state: tauri::State<'_, State>,
    page_id: String,
) -> Result<wenlan_types::page_look::RemovePageLookResponse, String> {
    let client = { state.read().await.client.clone() };
    client.remove_page_look(&page_id).await
}

/// The person puts a look version back (UX-LOOK-5).
#[tauri::command]
pub async fn restore_page_look(
    state: tauri::State<'_, State>,
    page_id: String,
    version: Option<i64>,
) -> Result<wenlan_types::page_look::SetPageLookResponse, String> {
    let client = { state.read().await.client.clone() };
    client.restore_page_look(&page_id, version).await
}

/// What went wrong while showing a page's look, kept for the AI to read.
#[tauri::command]
pub async fn report_page_look_error(
    state: tauri::State<'_, State>,
    page_id: String,
    message: String,
) -> Result<wenlan_types::page_look::PageLookErrorResponse, String> {
    let client = { state.read().await.client.clone() };
    client.report_page_look_error(&page_id, &message).await
}

#[tauri::command]
pub async fn get_page_sessions(
    state: tauri::State<'_, State>,
    page_id: String,
) -> Result<wenlan_types::PageSessionsResponse, String> {
    let client = { state.read().await.client.clone() };
    client.get_page_sessions(&page_id).await
}

#[tauri::command]
pub async fn get_page_links(
    state: tauri::State<'_, State>,
    page_id: String,
) -> Result<responses::PageLinksResponse, String> {
    let client = { state.read().await.client.clone() };
    client.get_page_links(&page_id).await
}

#[tauri::command]
pub async fn set_page_review_required(
    state: tauri::State<'_, State>,
    page_id: String,
    required: bool,
) -> Result<responses::PageReviewRequiredResponse, String> {
    let client = { state.read().await.client.clone() };
    client.set_page_review_required(&page_id, required).await
}

#[tauri::command]
pub async fn get_page_sentences(
    state: tauri::State<'_, State>,
    page_id: String,
) -> Result<wenlan_types::authorship::PageSentencesResponse, String> {
    let client = { state.read().await.client.clone() };
    client.get_page_sentences(&page_id).await
}

#[tauri::command]
pub async fn accept_sentence_proposal(
    state: tauri::State<'_, State>,
    page_id: String,
    proposal_id: String,
) -> Result<wenlan_types::authorship::SentenceAcceptResponse, String> {
    let client = { state.read().await.client.clone() };
    client
        .accept_sentence_proposal(&page_id, &proposal_id)
        .await
}

#[tauri::command]
pub async fn reject_sentence_proposal(
    state: tauri::State<'_, State>,
    page_id: String,
    proposal_id: String,
) -> Result<wenlan_types::authorship::SentenceProposalResponse, String> {
    let client = { state.read().await.client.clone() };
    client
        .reject_sentence_proposal(&page_id, &proposal_id)
        .await
}

#[tauri::command]
pub async fn revert_page_sentences(
    state: tauri::State<'_, State>,
    page_id: String,
    version: i64,
) -> Result<wenlan_types::authorship::SentenceRevertResponse, String> {
    let client = { state.read().await.client.clone() };
    client.revert_page_sentences(&page_id, version).await
}

#[tauri::command]
pub async fn flag_page_sentence(
    state: tauri::State<'_, State>,
    page_id: String,
    sentence_hash: String,
    ask_ai: bool,
    why: Option<String>,
) -> Result<wenlan_types::authorship::SentenceFlagResponse, String> {
    let client = { state.read().await.client.clone() };
    client
        .flag_page_sentence(&page_id, &sentence_hash, ask_ai, why)
        .await
}

#[tauri::command]
pub async fn recheck_page_sentence(
    state: tauri::State<'_, State>,
    page_id: String,
    sentence_hash: String,
) -> Result<wenlan_types::authorship::SentenceRecheckResponse, String> {
    let client = { state.read().await.client.clone() };
    client.recheck_page_sentence(&page_id, &sentence_hash).await
}

#[tauri::command]
pub async fn mark_page_basis(
    state: tauri::State<'_, State>,
    page_id: String,
    basis_page_id: String,
) -> Result<wenlan_types::page_basis::BasisRef, String> {
    let client = { state.read().await.client.clone() };
    client.mark_page_basis(&page_id, &basis_page_id).await
}

#[tauri::command]
pub async fn unmark_page_basis(
    state: tauri::State<'_, State>,
    page_id: String,
    basis_page_id: String,
) -> Result<wenlan_types::page_basis::BasisRemoveResponse, String> {
    let client = { state.read().await.client.clone() };
    client.unmark_page_basis(&page_id, &basis_page_id).await
}

#[tauri::command]
pub async fn confirm_page_basis(
    state: tauri::State<'_, State>,
    page_id: String,
    basis_page_id: String,
    version: i64,
) -> Result<crate::api::BasisConfirmResult, String> {
    let client = { state.read().await.client.clone() };
    client
        .confirm_page_basis(&page_id, &basis_page_id, version)
        .await
}

#[tauri::command]
pub async fn get_page_basis_diff(
    state: tauri::State<'_, State>,
    page_id: String,
    basis_page_id: String,
) -> Result<crate::api::BasisDiffResult, String> {
    let client = { state.read().await.client.clone() };
    client.get_page_basis_diff(&page_id, &basis_page_id).await
}

#[tauri::command]
pub async fn list_basis_pending(
    state: tauri::State<'_, State>,
    space: Option<String>,
) -> Result<Vec<wenlan_types::page_basis::BasisPendingEntry>, String> {
    let client = { state.read().await.client.clone() };
    client.list_basis_pending(space.as_deref()).await
}

#[tauri::command]
pub async fn list_code_basis_pending(
    state: tauri::State<'_, State>,
    space: Option<String>,
) -> Result<Vec<wenlan_types::CodeBasisRecheckEntry>, String> {
    let client = { state.read().await.client.clone() };
    client.list_code_basis_pending(space.as_deref()).await
}

#[tauri::command]
pub async fn confirm_page_code_basis(
    state: tauri::State<'_, State>,
    page_id: String,
    locator: wenlan_types::CodeBasisLocator,
) -> Result<crate::api::CodeBasisConfirmResult, String> {
    let client = { state.read().await.client.clone() };
    client.confirm_page_code_basis(&page_id, &locator).await
}

#[tauri::command]
pub async fn remove_page_code_basis(
    state: tauri::State<'_, State>,
    page_id: String,
    locator: wenlan_types::CodeBasisLocator,
) -> Result<wenlan_types::BasisRemoveResponse, String> {
    let client = { state.read().await.client.clone() };
    client.remove_page_code_basis(&page_id, &locator).await
}

#[tauri::command]
pub async fn get_page_code_basis_lines(
    state: tauri::State<'_, State>,
    page_id: String,
    locator: wenlan_types::CodeBasisLocator,
    extra: u32,
) -> Result<wenlan_types::CodeBasisLinesResponse, String> {
    let client = { state.read().await.client.clone() };
    client
        .get_page_code_basis_lines(&page_id, &locator, extra)
        .await
}

#[tauri::command]
pub async fn get_page_revisions(
    state: tauri::State<'_, State>,
    page_id: String,
    include_text: Option<bool>,
) -> Result<serde_json::Value, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client
        .get_page_revisions(&page_id, include_text.unwrap_or(false))
        .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_page_version(
    state: tauri::State<'_, State>,
    page_id: String,
    version: i64,
) -> Result<serde_json::Value, String> {
    let client = daemon_client(&state).await;
    client.get_page_version(&page_id, version).await
}

#[tauri::command]
pub async fn list_orphan_links(
    state: tauri::State<'_, State>,
    min_count: Option<usize>,
) -> Result<responses::OrphanLinksResponse, String> {
    let client = { state.read().await.client.clone() };
    client.list_orphan_links(min_count).await
}

#[tauri::command]
pub async fn get_page_map(
    state: tauri::State<'_, State>,
    page_id: String,
) -> Result<serde_json::Value, String> {
    let client = { state.read().await.client.clone() };
    client.get_page_map(&page_id).await
}

#[tauri::command]
pub async fn improve_page_map(
    state: tauri::State<'_, State>,
    page_id: String,
) -> Result<serde_json::Value, String> {
    let client = { state.read().await.client.clone() };
    client.improve_page_map(&page_id).await
}

#[tauri::command]
pub async fn create_page_map_node(
    state: tauri::State<'_, State>,
    page_id: String,
    body: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let client = { state.read().await.client.clone() };
    client.create_page_map_node(&page_id, body).await
}

#[tauri::command]
pub async fn patch_page_map_node(
    state: tauri::State<'_, State>,
    page_id: String,
    node_id: String,
    body: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let client = { state.read().await.client.clone() };
    client.patch_page_map_node(&page_id, &node_id, body).await
}

#[tauri::command]
pub async fn delete_page_map_node(
    state: tauri::State<'_, State>,
    page_id: String,
    node_id: String,
    body: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let client = { state.read().await.client.clone() };
    client.delete_page_map_node(&page_id, &node_id, body).await
}

#[tauri::command]
pub async fn put_page_map_layout(
    state: tauri::State<'_, State>,
    page_id: String,
    body: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let client = { state.read().await.client.clone() };
    client.put_page_map_layout(&page_id, body).await
}

// ── Communities (M6 cartography) ────────────────────────────────────────

#[tauri::command]
pub async fn list_communities(
    state: tauri::State<'_, State>,
    space: String,
    cursor: Option<String>,
    limit: Option<usize>,
) -> Result<crate::api::CommunityListResponse, String> {
    let client = { state.read().await.client.clone() };
    client
        .list_communities(&space, cursor.as_deref(), limit)
        .await
}

#[tauri::command]
pub async fn list_community_members(
    state: tauri::State<'_, State>,
    space: String,
    cursor: Option<crate::api::CommunityMemberCursor>,
    limit: Option<usize>,
) -> Result<crate::api::CommunityMembersResponse, String> {
    let client = { state.read().await.client.clone() };
    client
        .list_community_members(&space, cursor.as_ref(), limit)
        .await
}

#[tauri::command]
pub async fn export_pages_to_obsidian(
    state: tauri::State<'_, State>,
    vault_path: String,
) -> Result<ExportStats, String> {
    // Delegate bulk export to the daemon (POST /api/pages/export).
    // The daemon has direct FS access and owns the ObsidianExporter.
    let client = state.read().await.client.clone();
    let req = requests::ExportPagesRequest {
        vault_path: Some(vault_path),
        format: None,
    };
    client.post_json("/api/pages/export", &req).await
}

/// First release whose daemon honors `format: "okf"` on
/// `POST /api/pages/export` (#760). The CLI keeps its own copy in
/// `crates/wenlan-cli/src/client.rs`.
const OKF_EXPORT_DAEMON_FLOOR: &str = "0.18.9";

/// Typed rejection from `export_pages_as_okf` when the daemon predates the
/// OKF format. The Settings export row maps it to localized copy.
pub const OKF_EXPORT_ERROR_DAEMON_TOO_OLD: &str = "okf-export:daemon-too-old";

fn daemon_version_supports_okf_export(version: &str) -> bool {
    let Some(candidate) = parse_release_version(version) else {
        return false;
    };
    let floor = parse_release_version(OKF_EXPORT_DAEMON_FLOOR)
        .expect("OKF export daemon floor is a static valid release version");

    candidate >= floor
}

/// Check the daemon version before exporting. An older daemon ignores
/// `format`, writes an Obsidian export into the folder and reports success,
/// so it gets no export request at all.
async fn export_pages_okf_checked(
    client: &crate::api::WenlanClient,
    target_dir: String,
) -> Result<ExportStats, String> {
    let health = client.health().await?;
    if !daemon_version_supports_okf_export(&health.version) {
        log::warn!(
            "[export] blocked OKF export: daemon_version={} required_floor={}",
            health.version,
            OKF_EXPORT_DAEMON_FLOOR,
        );
        return Err(OKF_EXPORT_ERROR_DAEMON_TOO_OLD.to_string());
    }
    client.export_pages_okf(target_dir).await
}

#[tauri::command]
pub async fn export_pages_as_okf(
    state: tauri::State<'_, State>,
    target_dir: String,
) -> Result<ExportStats, String> {
    let client = state.read().await.client.clone();
    export_pages_okf_checked(&client, target_dir).await
}

#[cfg(test)]
mod okf_export_floor_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn the_floor_is_the_first_release_with_the_okf_format() {
        assert!(daemon_version_supports_okf_export("0.18.9"));
        assert!(daemon_version_supports_okf_export("0.19.0"));
        assert!(!daemon_version_supports_okf_export("0.18.8"));
        assert!(!daemon_version_supports_okf_export("0.18.9-rc.1"));
        assert!(!daemon_version_supports_okf_export("not-a-version"));
    }

    /// A daemon reporting `version` on `/api/health` and fixed stats on any
    /// other path, one request per connection, recording each request line.
    async fn serve_daemon(
        version: &'static str,
    ) -> (
        crate::api::WenlanClient,
        std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let mut bytes = vec![0_u8; 8192];
                let size = stream.read(&mut bytes).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&bytes[..size]).to_string();
                let line = request.lines().next().unwrap_or_default().to_string();
                let body = if line.starts_with("GET /api/health ") {
                    format!(r#"{{"status":"ok","db_initialized":true,"version":"{version}"}}"#)
                } else {
                    r#"{"exported":2,"skipped":0,"failed":0}"#.to_string()
                };
                recorded.lock().unwrap().push(line);
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len(),
                );
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });
        (
            crate::api::WenlanClient::with_base_url(format!("http://{address}")),
            seen,
        )
    }

    #[tokio::test]
    async fn an_older_daemon_gets_no_export_request() {
        let (client, seen) = serve_daemon("0.18.8").await;

        let error = export_pages_okf_checked(&client, "/Users/someone/okf".to_string())
            .await
            .expect_err("a 0.18.8 daemon would write an Obsidian export");

        assert_eq!(error, OKF_EXPORT_ERROR_DAEMON_TOO_OLD);
        assert_eq!(*seen.lock().unwrap(), vec!["GET /api/health HTTP/1.1"]);
    }

    #[tokio::test]
    async fn a_daemon_at_the_floor_exports() {
        let (client, seen) = serve_daemon("0.18.9").await;

        let stats = export_pages_okf_checked(&client, "/Users/someone/okf".to_string())
            .await
            .expect("a 0.18.9 daemon writes the bundle");

        assert_eq!(stats.exported, 2);
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                "GET /api/health HTTP/1.1",
                "POST /api/pages/export HTTP/1.1"
            ]
        );
    }
}

#[tauri::command]
pub async fn export_page_to_obsidian(
    state: tauri::State<'_, State>,
    page_id: String,
    vault_path: String,
) -> Result<responses::ExportPageResponse, String> {
    let client = state.read().await.client.clone();
    let path = format!(
        "/api/pages/{}/export",
        percent_encode_path_segment(&page_id)
    );
    let req = requests::ExportPageRequest { vault_path };
    client.post_json(&path, &req).await
}

#[cfg(test)]
mod export_command_type_tests {
    use super::*;

    #[allow(dead_code)]
    async fn export_page_to_obsidian_uses_daemon_export_response(state: tauri::State<'_, State>) {
        let _: Result<responses::ExportPageResponse, String> =
            export_page_to_obsidian(state, String::new(), String::new()).await;
    }

    #[test]
    fn export_page_to_obsidian_response_type_is_checked() {}
}

#[tauri::command]
pub async fn get_knowledge_path(state: tauri::State<'_, State>) -> Result<String, String> {
    let client = state.read().await.client.clone();
    let resp: responses::KnowledgePathResponse = client.get_json("/api/knowledge/path").await?;
    Ok(resp.path)
}

/// The pages folder, a move the person asked for, and why the last one
/// stopped.
#[tauri::command]
pub async fn get_knowledge_path_info(
    state: tauri::State<'_, State>,
) -> Result<responses::KnowledgePathResponse, String> {
    let client = state.read().await.client.clone();
    client.get_json("/api/knowledge/path").await
}

/// Ask for the pages folder to move to `path` at the daemon's next start.
#[tauri::command]
pub async fn set_knowledge_path(
    state: tauri::State<'_, State>,
    path: String,
) -> Result<responses::KnowledgePathResponse, String> {
    let client = state.read().await.client.clone();
    client
        .post_json(
            "/api/knowledge/path",
            &wenlan_types::requests::SetKnowledgePathRequest { path },
        )
        .await
}

/// Link an Obsidian vault into the Wiki: each note becomes a page the
/// person edits directly, and nothing is added to the vault.
#[tauri::command]
pub async fn link_obsidian_vault(
    state: tauri::State<'_, State>,
    path: String,
) -> Result<responses::LinkedVaultsResponse, String> {
    let client = state.read().await.client.clone();
    client
        .post_json(
            "/api/linked-vaults",
            &wenlan_types::requests::LinkVaultRequest { path },
        )
        .await
}

/// The Obsidian vaults linked into the Wiki.
#[tauri::command]
pub async fn list_linked_vaults(
    state: tauri::State<'_, State>,
) -> Result<responses::LinkedVaultsResponse, String> {
    let client = state.read().await.client.clone();
    client.get_json("/api/linked-vaults").await
}

/// The person's answer to "may the AI change this vault's notes directly?".
#[tauri::command]
pub async fn set_linked_vault_ai_edits(
    state: tauri::State<'_, State>,
    path: String,
    allow: bool,
) -> Result<responses::LinkedVaultsResponse, String> {
    let client = state.read().await.client.clone();
    client
        .post_json_as_person(
            "/api/linked-vaults/ai-edits",
            &wenlan_types::requests::LinkedVaultAiEditsRequest { path, allow },
        )
        .await
}

// ── The person's own vault notes ──────────────────────────────────────

#[tauri::command]
pub async fn get_note_ai_changes(
    state: tauri::State<'_, State>,
    source_id: String,
    path: String,
) -> Result<wenlan_types::sources::NoteAiChanges, String> {
    let client = state.read().await.client.clone();
    client
        .get_json(&format!(
            "/api/sources/{}/ai-changes?path={}",
            percent_encode_path_segment(&source_id),
            percent_encode_path_segment(&path)
        ))
        .await
}

#[tauri::command]
pub async fn set_note_ai_changes(
    state: tauri::State<'_, State>,
    source_id: String,
    path: String,
    value: Option<wenlan_types::sources::AiChanges>,
) -> Result<wenlan_types::sources::NoteAiChanges, String> {
    let client = state.read().await.client.clone();
    client
        .put_json_as_person(
            &format!(
                "/api/sources/{}/ai-changes",
                percent_encode_path_segment(&source_id)
            ),
            &requests::SetNoteAiChangesRequest { path, value },
        )
        .await
}

#[tauri::command]
pub async fn list_note_proposals(
    state: tauri::State<'_, State>,
    source_id: Option<String>,
) -> Result<Vec<wenlan_types::sources::NoteProposal>, String> {
    let client = state.read().await.client.clone();
    let path = match source_id {
        Some(id) => format!(
            "/api/notes/proposals?source_id={}",
            percent_encode_path_segment(&id)
        ),
        None => "/api/notes/proposals".to_string(),
    };
    let resp: responses::NoteProposalsResponse = client.get_json(&path).await?;
    Ok(resp.proposals)
}

#[tauri::command]
pub async fn get_note_proposal(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<responses::NoteProposalView, String> {
    let client = state.read().await.client.clone();
    client
        .get_json(&format!(
            "/api/notes/proposals/{}",
            percent_encode_path_segment(&id)
        ))
        .await
}

#[tauri::command]
pub async fn accept_note_proposal(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<responses::AcceptNoteProposalResponse, String> {
    let client = state.read().await.client.clone();
    client
        .post_empty_as_person(&format!(
            "/api/notes/proposals/{}/accept",
            percent_encode_path_segment(&id)
        ))
        .await
}

#[tauri::command]
pub async fn dismiss_note_proposal(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<(), String> {
    let client = state.read().await.client.clone();
    let _: serde_json::Value = client
        .delete_path(&format!(
            "/api/notes/proposals/{}",
            percent_encode_path_segment(&id)
        ))
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn count_knowledge_files(state: tauri::State<'_, State>) -> Result<u64, String> {
    let client = state.read().await.client.clone();
    let resp: responses::KnowledgeCountResponse = client.get_json("/api/knowledge/count").await?;
    Ok(resp.count)
}

// ── Decision log ──────────────────────────────────────────────────────

#[tauri::command]
pub async fn list_decisions_cmd(
    state: tauri::State<'_, State>,
    domain: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<MemoryItem>, String> {
    let client = daemon_client(&state).await;
    let mut path = format!("/api/decisions?limit={}", limit.unwrap_or(200));
    if let Some(d) = domain {
        path.push_str(&format!("&domain={}", percent_encode_path_segment(&d)));
    }
    let resp: responses::DecisionsResponse = client.get_json(&path).await?;
    Ok(resp.decisions)
}

#[tauri::command]
pub async fn list_decision_domains_cmd(
    state: tauri::State<'_, State>,
) -> Result<Vec<String>, String> {
    let client = daemon_client(&state).await;
    let resp: responses::DecisionDomainsResponse =
        client.get_json("/api/decisions/domains").await?;
    Ok(resp.domains)
}

// ── Registered source management ──────────────────────────────────────

pub use crate::sources::sync::SyncStats;

/// The daemon dedupes sources by path; a repeat POST returns this string. The
/// app treats it as success (check-or-ignore), not an error path (§2).
fn already_registered(err: &str) -> bool {
    err.contains("Source already registered")
}

/// Register a directory (folder in place, or the managed uploads dir) with the
/// daemon, which owns ingestion (§1, §6). On repeat registration the daemon
/// returns "Source already registered" — resolve the existing source instead
/// of erroring. `follow_changes: Some(false)` registers it as import-once.
async fn register_directory_source_with_daemon(
    state: &tauri::State<'_, State>,
    path: &std::path::Path,
    follow_changes: Option<bool>,
) -> Result<crate::sources::Source, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    let path_str = path.to_string_lossy().to_string();
    match client
        .add_source("directory".to_string(), path_str, follow_changes)
        .await
    {
        Ok(source) => Ok(source),
        Err(e) if already_registered(&e) => client
            .list_sources()
            .await?
            .into_iter()
            .find(|s| crate::source_paths::same_path(&s.path, path))
            .ok_or_else(|| "source registered but not returned by daemon".to_string()),
        Err(e) => Err(e),
    }
}

#[tauri::command]
pub async fn add_source(
    state: tauri::State<'_, State>,
    _watcher: tauri::State<'_, WatcherState>,
    source_type: String,
    path: String,
    follow_changes: Option<bool>,
) -> Result<crate::sources::Source, String> {
    let path_buf = PathBuf::from(&path);
    if !path_buf.exists() {
        return Err(format!("Path does not exist: {}", path));
    }
    if !path_buf.is_dir() {
        return Err(format!("Path is not a directory: {}", path));
    }

    match source_type.as_str() {
        "obsidian" => {
            // Accept any folder of markdown files, Obsidian vault or not.
            // Frontend detects .obsidian/ for cosmetic badge purposes.
            // `has_any_markdown` short-circuits on the first match instead
            // of walking the entire vault, so very large vaults don't
            // stall the Tauri executor at registration time.
            if !crate::sources::obsidian::has_any_markdown(&path_buf) {
                return Err(format!("No markdown files found in: {}", path));
            }
            let client = {
                let s = state.read().await;
                s.client.clone()
            };
            client
                .add_source("obsidian".to_string(), path, follow_changes)
                .await
        }
        "directory" => {
            register_directory_source_with_daemon(&state, &path_buf, follow_changes).await
        }
        "logseq" => {
            // Only pages/ and journals/ are read; the daemon validates the
            // same way, this just fails fast without a round trip.
            if !wenlan_core::sources::logseq::has_any_page(&path_buf) {
                return Err(format!("No Logseq pages found in: {}", path));
            }
            let client = {
                let s = state.read().await;
                s.client.clone()
            };
            client
                .add_source("logseq".to_string(), path, follow_changes)
                .await
        }
        other => Err(format!("Unknown source_type: {}", other)),
    }
}

#[cfg(test)]
mod already_registered_tests {
    #[test]
    fn already_registered_matches_daemon_dedupe_string() {
        assert!(super::already_registered("Source already registered"));
        assert!(super::already_registered(
            "ValidationError: Source already registered for path"
        ));
        assert!(!super::already_registered("Path does not exist"));
        assert!(!super::already_registered("connection refused"));
    }
}

/// Blobs to delete on removal. Only the app-managed uploads dir holds copies;
/// in-place folder sources are never copied, so nothing to clean (§4).
fn managed_blob_paths(
    sources_dir: &std::path::Path,
    source: &crate::sources::Source,
) -> Vec<std::path::PathBuf> {
    if source.path == sources_dir {
        vec![sources_dir.to_path_buf()]
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod managed_blob_paths_tests {
    #[test]
    fn managed_blob_paths_targets_only_the_managed_dir() {
        let sources_dir = std::path::Path::new("/home/u/.wenlan/sources");
        let managed = crate::sources::Source {
            display_name: None,
            id: "directory-sources".into(),
            source_type: crate::sources::SourceType::Directory,
            path: sources_dir.to_path_buf(),
            status: crate::sources::SyncStatus::Active,
            last_sync: None,
            file_count: 0,
            memory_count: 0,
            last_sync_errors: 0,
            last_sync_error_detail: None,
            space: None,
            queued_files: 0,
            waiting_files: 0,
            is_file: false,
        };
        // The managed dir itself is cleaned; an in-place folder source is not.
        assert_eq!(
            super::managed_blob_paths(sources_dir, &managed),
            vec![sources_dir.to_path_buf()]
        );

        let in_place = crate::sources::Source {
            path: "/home/u/Documents/Books".into(),
            ..managed.clone()
        };
        assert!(super::managed_blob_paths(sources_dir, &in_place).is_empty());
    }
}

/// Switch a registered source between following changes and import-once.
#[tauri::command]
pub async fn set_source_follow_changes(
    state: tauri::State<'_, State>,
    id: String,
    follow_changes: bool,
) -> Result<crate::sources::Source, String> {
    let client = daemon_client(&state).await;
    client.set_source_follow_changes(&id, follow_changes).await
}

#[tauri::command]
pub async fn get_zotero_disconnect_preview(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<wenlan_types::zotero::ZoteroDisconnectPreview, String> {
    daemon_client(&state)
        .await
        .get_zotero_disconnect_preview(&id)
        .await
}

#[tauri::command]
pub async fn remove_source(
    state: tauri::State<'_, State>,
    watcher: tauri::State<'_, WatcherState>,
    id: String,
    expected_zotero_preview: Option<wenlan_types::zotero::ZoteroDisconnectPreview>,
) -> Result<(), String> {
    let local_source = config::load_config()
        .sources
        .iter()
        .find(|s| s.id == id)
        .cloned();

    if let Some(source) = local_source {
        if source.source_type == crate::sources::SourceType::Directory {
            if expected_zotero_preview.is_some() {
                return Err("The source connection changed; reload before disconnecting".into());
            }
            return remove_directory_source(&state, &watcher, &id, source).await;
        }
    }

    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    if let Some(preview) = expected_zotero_preview {
        client
            .remove_zotero_source_at_preview(&id, &preview)
            .await?;
    } else {
        client.remove_source(&id).await?;
    }
    if id == "directory-sources" {
        let dir = crate::sources::uploads::sources_dir();
        let _ = std::fs::remove_dir_all(&dir); // managed uploads only, best-effort
    }
    Ok(())
}

async fn remove_directory_source(
    state: &tauri::State<'_, State>,
    watcher: &tauri::State<'_, WatcherState>,
    id: &str,
    source: crate::sources::Source,
) -> Result<(), String> {
    // Complete the daemon's ambiguity check and canonical config mutation
    // before touching local state, watchers, or managed files.
    daemon_client(state).await.remove_source(id).await?;

    let sources_dir = crate::sources::uploads::sources_dir();
    for blob in managed_blob_paths(&sources_dir, &source) {
        let _ = std::fs::remove_dir_all(&blob); // best-effort; missing dir is fine
    }

    // Pruning `watch_paths` does not stop ingestion — the debouncer callback
    // never consults it. The live watcher must be told, or files under a
    // disconnected folder keep flowing into the daemon until the app restarts.
    detach_watch_path(state, watcher, &source.path).await;
    Ok(())
}

#[tauri::command]
pub async fn list_zotero_collections(
    state: tauri::State<'_, State>,
) -> Result<wenlan_types::zotero::ZoteroCollectionsResponse, String> {
    let client = daemon_client(&state).await;
    client.list_zotero_collections().await
}

#[tauri::command]
pub async fn list_zotero_items(
    state: tauri::State<'_, State>,
    collection_key: String,
    expected_server_id: String,
) -> Result<wenlan_types::zotero::ZoteroItemsResponse, String> {
    daemon_client(&state)
        .await
        .list_zotero_items(&collection_key, &expected_server_id)
        .await
}

#[tauri::command]
pub async fn get_zotero_document(
    state: tauri::State<'_, State>,
    source_id: String,
    space: Option<String>,
    attachment_key: Option<String>,
    expected_digest: Option<String>,
    allow_retained: Option<bool>,
) -> Result<wenlan_types::zotero::ZoteroDocumentResponse, String> {
    daemon_client(&state)
        .await
        .zotero_document(
            &source_id,
            space.as_deref(),
            attachment_key.as_deref(),
            expected_digest.as_deref(),
            allow_retained.unwrap_or(false),
        )
        .await
}

#[tauri::command]
pub async fn read_zotero_pdf(
    state: tauri::State<'_, State>,
    source_id: String,
    attachment_key: String,
    space: Option<String>,
    expected_digest: Option<String>,
    allow_retained: Option<bool>,
) -> Result<tauri::ipc::Response, String> {
    let bytes = daemon_client(&state)
        .await
        .zotero_pdf(
            &source_id,
            &attachment_key,
            space.as_deref(),
            expected_digest.as_deref(),
            allow_retained.unwrap_or(false),
        )
        .await?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub async fn add_zotero_source(
    state: tauri::State<'_, State>,
    collection_key: String,
    expected_server_id: Option<String>,
    space: String,
    item_keys: Option<Vec<String>>,
) -> Result<crate::sources::Source, String> {
    let client = daemon_client(&state).await;
    client
        .add_zotero_source(&wenlan_types::zotero::AddZoteroSourceRequest {
            item_keys,
            collection_key,
            expected_server_id,
            space,
        })
        .await
}

#[tauri::command]
pub async fn list_registered_sources(
    state: tauri::State<'_, State>,
) -> Result<Vec<crate::sources::Source>, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    let daemon_sources = client.list_sources().await?;
    let local_sources = config::load_config().sources;
    Ok(merge_registered_sources_with_local_directories(
        daemon_sources,
        local_sources,
    ))
}

fn merge_registered_sources_with_local_directories(
    mut daemon_sources: Vec<crate::sources::Source>,
    local_sources: Vec<crate::sources::Source>,
) -> Vec<crate::sources::Source> {
    for source in local_sources
        .into_iter()
        .filter(|s| s.source_type == crate::sources::SourceType::Directory)
    {
        if daemon_sources
            .iter()
            .any(|existing| existing.id == source.id || existing.path == source.path)
        {
            continue;
        }
        daemon_sources.push(source);
    }
    daemon_sources
}

#[tauri::command]
pub async fn sync_registered_source(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<SyncStats, String> {
    sync_registered_source_for_state(&state, &id).await
}

/// Files in a source that Wenlan could not read or make a page of, and why, so
/// the folder view says so instead of showing them as still being indexed.
#[tauri::command]
pub async fn list_unreadable_files(
    state: tauri::State<'_, State>,
    id: String,
) -> Result<Vec<wenlan_types::sources::UnreadableFile>, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.list_unreadable_files(&id).await
}

/// The whole body of `sync_registered_source`, kept apart from the Tauri
/// wrapper so a test drives the command path with a Directory source
/// registered in local config. It must not branch on the local source type.
async fn sync_registered_source_for_state(state: &State, id: &str) -> Result<SyncStats, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    sync_registered_source_response(&client, id).await
}

/// Every registered source syncs through the daemon. For a Directory source
/// the daemon queues changed files and gives newly queued ones the import
/// lane, so a folder added in the setup wizard does not wait for the idle gate.
async fn sync_registered_source_response(
    client: &crate::api::WenlanClient,
    id: &str,
) -> Result<SyncStats, String> {
    let stats = client.sync_source(id).await?;
    Ok(SyncStats {
        files_found: stats.files_found,
        ingested: stats.ingested,
        skipped: stats.skipped,
        errors: stats.errors,
        error_detail: stats.error_detail,
        skipped_files: stats.skipped_files,
        left_out: stats.left_out,
    })
}

#[cfg(test)]
mod sync_registered_source_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn serve_status_once(
        status: &'static str,
        response_body: &'static str,
    ) -> (crate::api::WenlanClient, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = vec![0_u8; 8192];
            let size = stream.read(&mut bytes).await.unwrap();
            let request = String::from_utf8_lossy(&bytes[..size]).to_string();
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                response_body.len(),
                response_body,
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            request
        });
        (
            crate::api::WenlanClient::with_base_url(format!("http://{address}")),
            handle,
        )
    }

    #[tokio::test]
    async fn directory_source_sync_forwards_to_the_daemon_sync_route() {
        let (client, request) = serve_status_once(
            "200 OK",
            r#"{"files_found":2,"ingested":2,"skipped":0,"errors":0}"#,
        )
        .await;

        let stats = sync_registered_source_response(&client, "directory-notes")
            .await
            .expect("a folder source sync must reach the daemon");
        let request = request.await.unwrap();

        assert!(request.starts_with("POST /api/sources/directory-notes/sync HTTP/1.1\r\n"));
        assert_eq!(stats.files_found, 2);
        assert_eq!(stats.ingested, 2);
    }

    #[tokio::test]
    async fn source_sync_retains_individual_failures_for_the_ui() {
        let (client, request) = serve_status_once(
            "200 OK",
            r#"{"files_found":20,"ingested":19,"skipped":0,"errors":1,"error_detail":"partial import","left_out":60,"skipped_files":[{"path":"Missing paper","reason":"PDF unavailable"}]}"#,
        ).await;
        let stats = sync_registered_source_response(&client, "zotero-test")
            .await
            .unwrap();
        request.await.unwrap();
        assert_eq!(stats.error_detail.as_deref(), Some("partial import"));
        assert_eq!(stats.left_out, Some(60));
        assert_eq!(stats.skipped_files[0].path, "Missing paper");
        assert_eq!(stats.skipped_files[0].reason, "PDF unavailable");
    }

    /// Drives the command's own path with a Directory source registered in
    /// local config, so a restored "only Obsidian sources sync" early return
    /// fails here instead of silently skipping the daemon sync.
    #[tokio::test]
    #[serial_test::serial]
    async fn directory_source_sync_command_path_reaches_the_daemon() {
        use wenlan_types::sources::{Source, SourceType, SyncStatus};

        let _env = crate::test_env::EnvGuard::capture(&["WENLAN_DATA_DIR", "ORIGIN_DATA_DIR"]);
        let data_dir = tempfile::tempdir().unwrap();
        std::env::set_var("WENLAN_DATA_DIR", data_dir.path());
        std::env::remove_var("ORIGIN_DATA_DIR");
        config::save_config(&config::Config {
            sources: vec![Source {
                display_name: None,
                id: "directory-notes".to_string(),
                source_type: SourceType::Directory,
                path: data_dir.path().join("notes"),
                status: SyncStatus::Active,
                last_sync: None,
                file_count: 0,
                memory_count: 0,
                last_sync_errors: 0,
                last_sync_error_detail: None,
                space: None,
                queued_files: 0,
                waiting_files: 0,
                is_file: false,
            }],
            ..config::Config::default()
        })
        .unwrap();
        assert!(
            config::load_config()
                .sources
                .iter()
                .any(|source| source.id == "directory-notes"
                    && source.source_type == SourceType::Directory),
            "precondition: local config registers the id as a Directory source"
        );

        let (client, request) = serve_status_once(
            "200 OK",
            r#"{"files_found":3,"ingested":3,"skipped":0,"errors":0}"#,
        )
        .await;
        let state: State = Arc::new(RwLock::new(AppState {
            client,
            ..AppState::default()
        }));

        let stats = sync_registered_source_for_state(&state, "directory-notes")
            .await
            .expect("the wizard's folder sync must reach the daemon");
        let request = request.await.unwrap();

        assert!(request.starts_with("POST /api/sources/directory-notes/sync HTTP/1.1\r\n"));
        assert_eq!(stats.files_found, 3);
        assert_eq!(stats.ingested, 3);
    }
}

#[tauri::command]
pub async fn daemon_version(state: tauri::State<'_, State>) -> Result<String, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    Ok(client.health().await?.version)
}

/// Stage everything picked in one go (documents and zips), then register the
/// uploads folder with the daemon once. The outcome lets the app say what
/// happened in a single notice.
#[tauri::command]
pub async fn upload_source_files(
    state: tauri::State<'_, State>,
    paths: Vec<String>,
) -> Result<crate::sources::uploads::UploadOutcome, String> {
    let picked: Vec<std::path::PathBuf> = paths.iter().map(std::path::PathBuf::from).collect();
    let dir = crate::sources::uploads::sources_dir();
    let staging_dir = dir.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        crate::sources::uploads::stage_uploads(&staging_dir, &picked)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    if !outcome.added.is_empty() || !outcome.already.is_empty() {
        register_directory_source_with_daemon(&state, &dir, None).await?;
    }
    Ok(outcome)
}

/// Where files added with "Add your material" are kept, so the app can offer
/// to delete exactly those (and never a file in one of the person's folders).
#[tauri::command]
pub fn uploads_folder() -> String {
    crate::sources::uploads::sources_dir()
        .to_string_lossy()
        .into_owned()
}

/// Delete one uploaded file, then sync the uploads source so its text leaves
/// the library too (the daemon reaps a file that vanished from a live folder).
#[tauri::command]
pub async fn delete_uploaded_file(
    state: tauri::State<'_, State>,
    path: String,
) -> Result<(), String> {
    let dir = crate::sources::uploads::sources_dir();
    // The daemon names a file under its knowledge home relative to it
    // (`sources/paper.pdf`); the uploads folder sits in that home.
    let given = std::path::PathBuf::from(&path);
    let file = if given.is_absolute() {
        given
    } else {
        dir.parent().map(|home| home.join(&given)).unwrap_or(given)
    };
    crate::sources::uploads::remove_upload(&dir, &file).map_err(|e| e.to_string())?;
    let source = register_directory_source_with_daemon(&state, &dir, None).await?;
    sync_registered_source_for_state(&state, &source.id).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// External LLM provider commands (Ollama, LM Studio, etc.)
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_model_choice(
    state: tauri::State<'_, State>,
) -> Result<(Option<String>, Option<String>), String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.get_model_choice().await
}

#[tauri::command]
pub async fn set_model_choice(
    state: tauri::State<'_, State>,
    routine_model: Option<String>,
    synthesis_model: Option<String>,
) -> Result<(), String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client
        .set_model_choice(routine_model, synthesis_model)
        .await?;
    log::info!("[settings] Model choice updated — restart daemon to apply");
    Ok(())
}

/// Proxy for `GET /api/config/routing` (daemon ≥ PR #357). `None` means the
/// daemon predates the endpoint (404) — the caller renders LEGACY mode.
#[tauri::command]
pub async fn get_resolved_routing(
    state: tauri::State<'_, State>,
) -> Result<Option<crate::api::ResolvedRouting>, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.get_resolved_routing().await
}

/// Patch the per-job source pins (daemon ≥ PR #357). Each arg: `null` leaves the
/// pin untouched, `""` clears it, a source name pins. Only call once
/// `get_resolved_routing` returned `Some` — never at an old daemon.
///
/// `onlyIfUnset` is how a fill-the-blanks caller keeps its read and its write
/// from racing the user: the daemon writes a named pin only for a job that has
/// none. Omitted or false overwrites, which is what an explicit choice means.
#[tauri::command]
pub async fn set_source_pin(
    state: tauri::State<'_, State>,
    everyday_source: Option<String>,
    synthesis_source: Option<String>,
    only_if_unset: Option<bool>,
) -> Result<(), String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client
        .set_source_pin(
            everyday_source,
            synthesis_source,
            only_if_unset.unwrap_or(false),
        )
        .await?;
    log::info!("[settings] Source pin updated — restart daemon to apply");
    Ok(())
}

#[tauri::command]
pub async fn get_system_info() -> Result<wenlan_types::system_info::SystemInfo, String> {
    Ok(crate::system_info::detect_system_info())
}

#[tauri::command]
pub async fn get_external_llm(
    state: tauri::State<'_, State>,
) -> Result<(Option<String>, Option<String>), String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.get_external_llm().await
}

#[tauri::command]
pub async fn set_external_llm(
    state: tauri::State<'_, State>,
    endpoint: Option<String>,
    model: Option<String>,
    api_key: Option<String>,
) -> Result<(), String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.set_external_llm(endpoint, model, api_key).await?;
    log::info!("[settings] External LLM config updated");
    Ok(())
}

#[tauri::command]
pub async fn test_external_llm(
    state: tauri::State<'_, State>,
    endpoint: String,
    model: String,
    api_key: Option<String>,
) -> Result<requests::TestLlmResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.test_llm(endpoint, model, api_key).await
}

#[tauri::command]
pub async fn get_external_llm_key_configured(
    state: tauri::State<'_, State>,
) -> Result<bool, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.external_llm_key_configured().await
}

/// Parse an OpenAI-compatible `GET {endpoint}/models` body into model IDs.
pub(crate) fn parse_models_response(body: &serde_json::Value) -> Vec<String> {
    body.get("data")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(|id| id.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Model auto-discovery for the Any-provider card (spec §1, §6). Talks to the
/// provider directly (not the daemon) so discovery works before saving.
#[tauri::command]
pub async fn list_external_models(
    endpoint: String,
    api_key: Option<String>,
) -> Result<Vec<String>, String> {
    let base = endpoint.trim_end_matches('/');
    if !(base.starts_with("http://") || base.starts_with("https://")) {
        return Err("Endpoint must start with http:// or https://".to_string());
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| format!("http client: {e}"))?;
    let mut req = client.get(format!("{base}/models"));
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("{} from {base}/models", resp.status()));
    }
    let body: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    Ok(parse_models_response(&body))
}

#[cfg(test)]
mod external_llm_command_type_tests {
    use super::*;

    #[allow(dead_code)]
    async fn test_external_llm_uses_daemon_response_envelope(state: tauri::State<'_, State>) {
        let _: Result<requests::TestLlmResponse, String> =
            test_external_llm(state, String::new(), String::new(), None).await;
    }

    #[test]
    fn test_external_llm_response_type_is_checked() {}

    #[allow(dead_code)]
    async fn get_external_llm_key_configured_uses_typed_response(state: tauri::State<'_, State>) {
        let _: Result<bool, String> = get_external_llm_key_configured(state).await;
    }
}

/// Proxy for `GET /api/on-device-model` — returns per-model cache/load state.
#[tauri::command]
pub async fn get_on_device_model(
    state: tauri::State<'_, State>,
) -> Result<crate::api::OnDeviceModelResponse, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.get_on_device_model().await
}

/// Proxy for `POST /api/on-device-model/download` — triggers download + hot-load.
/// This is a long-running call (minutes for a 2.7GB download).
#[tauri::command]
pub async fn download_on_device_model(
    state: tauri::State<'_, State>,
    model_id: String,
) -> Result<(), String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.download_on_device_model(model_id).await
}

#[cfg(test)]
mod on_device_model_command_type_tests {
    use super::*;

    #[allow(dead_code)]
    async fn get_on_device_model_uses_typed_response(state: tauri::State<'_, State>) {
        let _: Result<crate::api::OnDeviceModelResponse, String> = get_on_device_model(state).await;
    }

    #[test]
    fn on_device_model_command_response_type_is_checked() {}
}

/// Bytes downloaded so far for an in-flight on-device model download.
///
/// The daemon's `/api/on-device-model/download` is one blocking HTTP call
/// that reports nothing until it finishes, so there is no progress endpoint
/// to poll. But the daemon downloads via hf-hub's sync API, which streams
/// each blob into `<blob-etag>.part` with `OpenOptions::append(true)` and no
/// preallocation, renaming it to `<blob-etag>` only on completion. That
/// means the `.part` file's size on disk is the true number of bytes
/// downloaded so far, even though we don't know the file's final size.
///
/// This walks the whole hub cache rather than resolving the exact repo id
/// for the model being downloaded: `OnDeviceModelEntry` carries no repo_id,
/// and hardcoding the daemon's model registry here would duplicate it. This
/// is safe because exactly one on-device model download is ever in flight
/// during the setup wizard.
fn largest_part_file(hub_dir: &Path) -> Option<u64> {
    let mut largest: Option<u64> = None;
    for model_dir in std::fs::read_dir(hub_dir).ok()?.flatten() {
        let blobs_dir = model_dir.path().join("blobs");
        let Ok(blob_entries) = std::fs::read_dir(&blobs_dir) else {
            continue;
        };
        for blob_entry in blob_entries.flatten() {
            let path = blob_entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("part") {
                continue;
            }
            let Ok(metadata) = blob_entry.metadata() else {
                continue;
            };
            let size = metadata.len();
            largest = Some(largest.map_or(size, |current: u64| current.max(size)));
        }
    }
    largest
}

/// Returns bytes downloaded so far for an in-flight on-device model
/// download, or `None` if no download is in progress (or the hf-hub cache
/// layout has changed). See [`largest_part_file`] for why this is honest
/// about the numerator (bytes so far) but says nothing about a total.
#[tauri::command]
pub fn on_device_model_download_bytes() -> Option<u64> {
    let hub_dir = dirs::home_dir()?.join(".cache/huggingface/hub");
    largest_part_file(&hub_dir)
}

#[cfg(test)]
mod on_device_model_download_bytes_tests {
    use super::*;

    #[test]
    fn returns_none_for_empty_hub_dir() {
        let hub = tempfile::tempdir().unwrap();
        assert_eq!(largest_part_file(hub.path()), None);
    }

    #[test]
    fn returns_none_when_no_part_files_exist() {
        let hub = tempfile::tempdir().unwrap();
        let blobs = hub.path().join("models--org--model").join("blobs");
        std::fs::create_dir_all(&blobs).unwrap();
        std::fs::write(blobs.join("completed-etag"), vec![0u8; 999_999]).unwrap();

        assert_eq!(largest_part_file(hub.path()), None);
    }

    #[test]
    fn returns_size_of_largest_part_file_across_models() {
        let hub = tempfile::tempdir().unwrap();
        let blobs_a = hub.path().join("models--org--model-a").join("blobs");
        let blobs_b = hub.path().join("models--org--model-b").join("blobs");
        std::fs::create_dir_all(&blobs_a).unwrap();
        std::fs::create_dir_all(&blobs_b).unwrap();
        std::fs::write(blobs_a.join("abc123.part"), vec![0u8; 100]).unwrap();
        std::fs::write(blobs_b.join("def456.part"), vec![0u8; 500]).unwrap();
        // A completed blob (no `.part` suffix) must never be counted.
        std::fs::write(blobs_b.join("completed-etag"), vec![0u8; 999_999]).unwrap();

        assert_eq!(largest_part_file(hub.path()), Some(500));
    }

    #[test]
    fn on_device_model_download_bytes_returns_option_u64() {
        let _: Option<u64> = on_device_model_download_bytes();
    }
}

// ── Home delta feed ─────────────────────────────────────────────────────

#[tauri::command]
pub async fn list_recent_retrievals(
    state: tauri::State<'_, State>,
    limit: Option<i64>,
) -> Result<Vec<wenlan_types::RetrievalEvent>, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.list_recent_retrievals(limit.unwrap_or(10)).await
}

#[tauri::command]
pub async fn list_recent_changes(
    state: tauri::State<'_, State>,
    limit: Option<i64>,
    space: Option<String>,
) -> Result<Vec<wenlan_types::PageChange>, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client
        .list_recent_changes(limit.unwrap_or(10), space.as_deref())
        .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn list_recent_version_changes(
    state: tauri::State<'_, State>,
    limit: i64,
) -> Result<Vec<wenlan_types::memory::PageVersionChange>, String> {
    let client = daemon_client(&state).await;
    client.list_recent_version_changes(limit).await
}

#[tauri::command]
pub async fn list_recent_memories(
    state: tauri::State<'_, State>,
    limit: Option<i64>,
    since_ms: Option<i64>,
) -> Result<Vec<wenlan_types::RecentActivityItem>, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client
        .list_recent_memories(limit.unwrap_or(10), since_ms)
        .await
}

#[tauri::command]
pub async fn list_unconfirmed_memories(
    state: tauri::State<'_, State>,
    limit: Option<i64>,
) -> Result<Vec<wenlan_types::RecentActivityItem>, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client.list_unconfirmed_memories(limit.unwrap_or(6)).await
}

#[tauri::command]
pub async fn list_recent_pages(
    state: tauri::State<'_, State>,
    limit: Option<i64>,
    since_ms: Option<i64>,
) -> Result<Vec<wenlan_types::RecentActivityItem>, String> {
    let client = {
        let s = state.read().await;
        s.client.clone()
    };
    client
        .list_recent_pages(limit.unwrap_or(10), since_ms)
        .await
}

// ── Lifecycle commands ─────────────────────────────────────────────────────

/// Whether Run at Login is on. A platform without the feature is a measured
/// `false`; a launchctl that could not be read is an `Err`, never `false` —
/// the toggle rendering "off" for an unread state is the shipped bug this
/// guards (the user sees the feature disabled while launchd still starts
/// Wenlan every boot). The Settings row surfaces the error instead of
/// painting the toggle.
#[tauri::command]
pub async fn is_run_at_login_enabled() -> Result<bool, String> {
    if crate::lifecycle::run_at_login_capability(std::env::consts::OS).is_err() {
        return Ok(false);
    }
    use crate::lifecycle::{run_at_login_state, LabelState, SystemLaunchctl};
    match run_at_login_state(&SystemLaunchctl) {
        LabelState::Loaded => Ok(true),
        LabelState::NotLoaded => Ok(false),
        LabelState::Unknown => Err(RUN_AT_LOGIN_UNREADABLE.to_string()),
    }
}

/// Returned when launchctl could not be measured. The frontend shows it
/// verbatim on the Run at Login row.
pub(crate) const RUN_AT_LOGIN_UNREADABLE: &str =
    "Could not read the Run at Login state: launchctl did not answer.";

#[tauri::command]
pub async fn set_run_at_login(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    crate::lifecycle::run_at_login_capability(std::env::consts::OS).map_err(str::to_string)?;
    use crate::lifecycle::{set_run_at_login as inner, SystemLaunchctl};
    let result = inner(enabled, &SystemLaunchctl).await;
    if enabled && result.is_err() {
        // Turning the toggle on stops an app-owned sidecar before the launchd
        // handover; a handover that then fails must not leave the user with
        // no daemon at all, so start one again unless something owns it.
        let outcome =
            crate::daemon_start::start_daemon_if_unowned(&app, &crate::api::WenlanClient::new())
                .await;
        log::warn!("[run-at-login] launchd handover failed; daemon fallback: {outcome:?}");
    }
    result.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn quit_wenlan_full(app_handle: tauri::AppHandle) -> Result<(), String> {
    crate::lifecycle::quit_origin(&app_handle)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod status_response_tests {
    use super::*;

    #[test]
    fn daemon_status_updates_count_and_reranker_without_forcing_indexing_state() {
        let local = IndexStatus {
            is_running: false,
            files_indexed: 3,
            files_total: 7,
            last_error: Some("local watcher error".to_string()),
            sources_connected: vec!["local".to_string()],
            reranker: wenlan_types::responses::RerankerStatus::Disabled,
            reranker_light: wenlan_types::responses::RerankerStatus::Disabled,
            reranker_mode: "off".to_string(),
            daily_backup: None,
        };
        let daemon = responses::StatusResponse {
            is_running: true,
            fix_tool: None,
            fix_codex_held_back: false,
            files_indexed: 42,
            files_total: 0,
            sources_connected: vec!["daemon".to_string()],
            queue: Default::default(),
            compile_queue: Default::default(),
            reranker: wenlan_types::responses::RerankerStatus::Failed {
                reason: "model missing".to_string(),
            },
            reranker_light: wenlan_types::responses::RerankerStatus::Active {
                model_id: "bge-reranker".to_string(),
            },
            reranker_mode: "lite".to_string(),
            on_device_inference: Default::default(),
            embedding_model: Default::default(),
            capabilities: Vec::new(),
            truth: None,
            files_mirror: None,
            daily_backup: Some(wenlan_types::responses::DailyBackupStatus {
                last_taken_at: Some(1_798_632_000),
                failure: "not enough free disk space".to_string(),
            }),
        };

        let merged = merge_daemon_status(local, daemon);

        assert!(!merged.is_running);
        assert_eq!(merged.files_indexed, 42);
        assert_eq!(merged.files_total, 7);
        assert_eq!(merged.last_error.as_deref(), Some("local watcher error"));
        assert_eq!(merged.sources_connected, vec!["daemon".to_string()]);
        assert_eq!(merged.reranker_mode, "lite");
        assert_eq!(
            merged.daily_backup,
            Some(wenlan_types::responses::DailyBackupStatus {
                last_taken_at: Some(1_798_632_000),
                failure: "not enough free disk space".to_string(),
            }),
            "Settings reads the backup failure off this status"
        );
        assert_eq!(
            merged.reranker,
            wenlan_types::responses::RerankerStatus::Failed {
                reason: "model missing".to_string()
            }
        );
        assert_eq!(
            merged.reranker_light,
            wenlan_types::responses::RerankerStatus::Active {
                model_id: "bge-reranker".to_string()
            }
        );
    }
}

#[cfg(test)]
mod tag_data_tests {
    use super::*;

    #[test]
    fn set_document_tags_request_serializes_source_and_tags() {
        let request = SetDocumentTagsRequest {
            source: "manual".to_string(),
            tags: vec!["rust".to_string()],
        };

        let value = serde_json::to_value(&request).unwrap();

        assert_eq!(value["source"], "manual");
        assert_eq!(value["tags"], serde_json::json!(["rust"]));
    }

    #[test]
    fn tag_data_from_inventory_preserves_document_tags() {
        let mut document_tags = HashMap::new();
        document_tags.insert("memory::mem1".to_string(), vec!["rust".to_string()]);

        let tag_data = tag_data_from_inventory(crate::api::TagInventoryResponse {
            tags: vec!["rust".to_string()],
            document_tags,
        });

        assert_eq!(tag_data.tags, vec!["rust"]);
        assert_eq!(
            tag_data.document_tags.get("memory::mem1"),
            Some(&vec!["rust".to_string()])
        );
        assert!(tag_data.categories.is_empty());
        assert!(tag_data.document_categories.is_empty());
    }
}

#[cfg(test)]
mod avatar_path_tests {
    use super::*;
    use crate::test_env::EnvGuard;

    const AVATAR_ENV_KEYS: &[&str] = &["WENLAN_DATA_DIR", "ORIGIN_DATA_DIR"];

    #[test]
    #[serial_test::serial]
    fn avatar_storage_dir_prefers_wenlan_data_dir() {
        let _env = EnvGuard::capture(AVATAR_ENV_KEYS);
        let tmp = tempfile::tempdir().unwrap();

        std::env::set_var("WENLAN_DATA_DIR", tmp.path());
        std::env::set_var("ORIGIN_DATA_DIR", "/tmp/legacy-origin-avatar-root");

        assert_eq!(avatar_storage_dir(), tmp.path().join("avatars"));
    }

    #[test]
    #[serial_test::serial]
    fn avatar_storage_dir_prefers_wenlan_data_dir_when_both_are_set() {
        let _env = EnvGuard::capture(AVATAR_ENV_KEYS);
        let current = tempfile::tempdir().unwrap();
        let legacy = tempfile::tempdir().unwrap();

        std::env::set_var("WENLAN_DATA_DIR", current.path());
        std::env::set_var("ORIGIN_DATA_DIR", legacy.path());

        assert_eq!(avatar_storage_dir(), current.path().join("avatars"));
    }

    #[test]
    #[serial_test::serial]
    fn avatar_storage_dir_falls_back_to_legacy_origin_data_dir() {
        let _env = EnvGuard::capture(AVATAR_ENV_KEYS);
        let tmp = tempfile::tempdir().unwrap();

        std::env::remove_var("WENLAN_DATA_DIR");
        std::env::set_var("ORIGIN_DATA_DIR", tmp.path());

        assert_eq!(avatar_storage_dir(), tmp.path().join("avatars"));
    }

    #[test]
    #[serial_test::serial]
    fn resolves_missing_legacy_avatar_to_wenlan_copy() {
        let _env = EnvGuard::capture(AVATAR_ENV_KEYS);
        // `legacy_avatar_storage_dirs()` also probes `legacy_app_data_dir()`,
        // which neither *_DATA_DIR override moves.
        let roots = tempfile::tempdir().unwrap();
        let _roots = crate::test_env::isolate_app_roots(roots.path());
        let current = tempfile::tempdir().unwrap();
        let legacy = tempfile::tempdir().unwrap();
        let filename = "57515813-4419-4116-bea6-21bc66e1a511.jpg";

        std::env::set_var("WENLAN_DATA_DIR", current.path());
        std::env::set_var("ORIGIN_DATA_DIR", legacy.path());
        std::fs::create_dir_all(current.path().join("avatars")).unwrap();
        std::fs::write(current.path().join("avatars").join(filename), b"avatar").unwrap();

        let legacy_path = legacy.path().join("avatars").join(filename);

        assert_eq!(
            resolve_profile_avatar_path(Some(legacy_path.to_string_lossy().to_string())),
            Some(
                current
                    .path()
                    .join("avatars")
                    .join(filename)
                    .to_string_lossy()
                    .to_string()
            )
        );
    }

    #[test]
    #[serial_test::serial]
    fn does_not_resolve_arbitrary_missing_path_to_avatar_copy() {
        let _env = EnvGuard::capture(AVATAR_ENV_KEYS);
        // See `resolves_missing_legacy_avatar_to_wenlan_copy`.
        let roots = tempfile::tempdir().unwrap();
        let _roots = crate::test_env::isolate_app_roots(roots.path());
        let current = tempfile::tempdir().unwrap();
        let filename = "same-name.jpg";

        std::env::set_var("WENLAN_DATA_DIR", current.path());
        std::env::remove_var("ORIGIN_DATA_DIR");
        std::fs::create_dir_all(current.path().join("avatars")).unwrap();
        std::fs::write(current.path().join("avatars").join(filename), b"avatar").unwrap();

        let arbitrary_path = current.path().join("downloads").join(filename);

        assert_eq!(
            resolve_profile_avatar_path(Some(arbitrary_path.to_string_lossy().to_string())),
            None
        );
    }

    #[test]
    #[serial_test::serial]
    fn does_not_resolve_non_origin_avatar_dir_to_wenlan_copy() {
        let _env = EnvGuard::capture(AVATAR_ENV_KEYS);
        // See `resolves_missing_legacy_avatar_to_wenlan_copy`.
        let roots = tempfile::tempdir().unwrap();
        let _roots = crate::test_env::isolate_app_roots(roots.path());
        let current = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let filename = "same-name.jpg";

        std::env::set_var("WENLAN_DATA_DIR", current.path());
        std::env::remove_var("ORIGIN_DATA_DIR");
        std::fs::create_dir_all(current.path().join("avatars")).unwrap();
        std::fs::write(current.path().join("avatars").join(filename), b"avatar").unwrap();

        let non_origin_avatar_path = other
            .path()
            .join("not-origin")
            .join("avatars")
            .join(filename);

        assert_eq!(
            resolve_profile_avatar_path(Some(non_origin_avatar_path.to_string_lossy().to_string())),
            None
        );
    }
}

#[cfg(test)]
mod registered_source_tests {
    use super::*;

    fn source(
        id: &str,
        source_type: crate::sources::SourceType,
        path: &str,
    ) -> crate::sources::Source {
        crate::sources::Source {
            display_name: None,
            id: id.to_string(),
            source_type,
            path: PathBuf::from(path),
            status: crate::sources::SyncStatus::Active,
            last_sync: None,
            file_count: 0,
            memory_count: 0,
            last_sync_errors: 0,
            last_sync_error_detail: None,
            space: None,
            queued_files: 0,
            waiting_files: 0,
            is_file: false,
        }
    }

    #[test]
    fn registered_source_listing_keeps_local_directory_sources_only() {
        let daemon_sources = vec![source(
            "obsidian-daemon",
            crate::sources::SourceType::Obsidian,
            "/Users/test/vault",
        )];
        let local_sources = vec![
            source(
                "directory-local",
                crate::sources::SourceType::Directory,
                "/Users/test/docs",
            ),
            source(
                "obsidian-stale-local",
                crate::sources::SourceType::Obsidian,
                "/Users/test/old-vault",
            ),
        ];

        let merged = merge_registered_sources_with_local_directories(daemon_sources, local_sources);

        assert_eq!(merged.len(), 2);
        assert!(merged.iter().any(|s| s.id == "obsidian-daemon"));
        assert!(merged.iter().any(|s| s.id == "directory-local"));
        assert!(!merged.iter().any(|s| s.id == "obsidian-stale-local"));
    }
}

#[cfg(test)]
mod list_external_models_tests {
    use super::*;

    #[test]
    fn parses_openai_models_shape() {
        let body = serde_json::json!({
            "object": "list",
            "data": [
                {"id": "llama3.2:3b", "object": "model"},
                {"id": "qwen2.5-coder", "object": "model"}
            ]
        });
        assert_eq!(
            parse_models_response(&body),
            vec!["llama3.2:3b".to_string(), "qwen2.5-coder".to_string()]
        );
    }

    #[test]
    fn missing_or_malformed_data_yields_empty() {
        assert!(parse_models_response(&serde_json::json!({})).is_empty());
        assert!(parse_models_response(&serde_json::json!({"data": "nope"})).is_empty());
        assert!(
            parse_models_response(&serde_json::json!({"data": [{"name": "no-id"}]})).is_empty()
        );
    }
}

#[tauri::command]
pub async fn knowledge_folders_list(
    state: tauri::State<'_, State>,
) -> Result<responses::KnowledgeFoldersResponse, String> {
    let client = state.read().await.client.clone();
    client.get_json("/api/knowledge/folders").await
}
#[tauri::command]
pub async fn knowledge_folder_create(
    state: tauri::State<'_, State>,
    parent_path: String,
    name: String,
) -> Result<responses::CreateKnowledgeFolderResponse, String> {
    let client = state.read().await.client.clone();
    client
        .post_json(
            "/api/knowledge/folders",
            &requests::CreateKnowledgeFolderRequest { parent_path, name },
        )
        .await
}
#[tauri::command]
pub async fn knowledge_folder_rename(
    state: tauri::State<'_, State>,
    path: String,
    name: String,
) -> Result<responses::RenameKnowledgeFolderResponse, String> {
    let client = state.read().await.client.clone();
    client
        .post_json(
            "/api/knowledge/folders/rename",
            &requests::RenameKnowledgeFolderRequest { path, name },
        )
        .await
}
#[tauri::command]
pub async fn knowledge_folder_delete(
    state: tauri::State<'_, State>,
    path: String,
    shown_pages: Option<Vec<String>>,
) -> Result<responses::DeleteKnowledgeFolderResponse, String> {
    let client = state.read().await.client.clone();
    client
        .post_json_as_person(
            "/api/knowledge/folders/delete",
            &requests::DeleteKnowledgeFolderRequest {
                path,
                archive_pages: shown_pages.is_some(),
                ask_first: shown_pages.is_none(),
                shown_pages,
                yes: None,
            },
        )
        .await
}
#[tauri::command]
pub async fn page_set_space(
    state: tauri::State<'_, State>,
    id: String,
    space: Option<String>,
    expected_version: i64,
) -> Result<responses::SetPageSpaceResponse, String> {
    let client = state.read().await.client.clone();
    client
        .post_json(
            &format!("/api/pages/{}/space", percent_encode_path_segment(&id)),
            &requests::SetPageSpaceRequest {
                space,
                expected_version,
            },
        )
        .await
}
#[tauri::command]
pub async fn page_move(
    state: tauri::State<'_, State>,
    id: String,
    expected_storage_path: String,
    folder_path: String,
    operation_id: String,
) -> Result<responses::MovePageResponse, String> {
    let client = state.read().await.client.clone();
    client
        .post_json(
            &format!("/api/pages/{}/move", percent_encode_path_segment(&id)),
            &requests::MovePageRequest {
                expected_storage_path,
                folder_path,
                operation_id,
            },
        )
        .await
}

#[cfg(test)]
mod register_connected_agent_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const AGENT_JSON: &str = r#"{"id":"a-1","name":"x","agent_type":"api","description":null,"enabled":true,"trust_level":"full","last_seen_at":null,"memory_count":0,"created_at":1,"updated_at":1}"#;

    async fn serve_status_once(
        status: &'static str,
        response_body: &'static str,
    ) -> (crate::api::WenlanClient, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = vec![0_u8; 8192];
            let size = stream.read(&mut bytes).await.unwrap();
            let request = String::from_utf8_lossy(&bytes[..size]).to_string();
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                response_body.len(),
                response_body,
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            request
        });
        (
            crate::api::WenlanClient::with_base_url(format!("http://{address}")),
            handle,
        )
    }

    fn body_of(request: &str) -> serde_json::Value {
        let (_, body) = request.split_once("\r\n\r\n").expect("request has a body");
        serde_json::from_str(body).expect("request body is JSON")
    }

    #[tokio::test]
    async fn every_client_with_an_agent_name_registers_that_exact_name() {
        for (client_type, agent_name) in [
            ("claude_code", "claude-code"),
            ("codex_cli", "codex"),
            ("claude_desktop", "claude-desktop"),
            ("cursor", "cursor"),
            ("gemini_cli", "gemini-cli"),
            ("muse_code", "muse-code"),
            ("antigravity", "antigravity"),
            ("copilot_cli", "copilot-cli"),
            ("vscode", "vscode"),
            ("windsurf", "windsurf"),
            ("kiro", "kiro"),
            ("opencode", "opencode"),
            ("kimi_code", "kimi-code"),
            ("kimi_desktop", "kimi-desktop"),
        ] {
            // The name sent is the one the written entry reports with
            // `--agent-name`, or the daemon would trust a row the tool never uses.
            assert_eq!(
                crate::mcp_config::agent_name_for_client(client_type),
                Some(agent_name)
            );
            let (client, request) = serve_status_once("200 OK", AGENT_JSON).await;

            assert!(register_connected_agent_best_effort(&client, client_type).await);

            let request = request.await.unwrap();
            assert_eq!(
                request.lines().next().unwrap_or_default(),
                "POST /api/agents HTTP/1.1"
            );
            assert_eq!(body_of(&request), serde_json::json!({"name": agent_name}));
        }
    }

    #[tokio::test]
    async fn a_client_without_an_agent_name_sends_nothing() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = crate::api::WenlanClient::with_base_url(format!(
            "http://{}",
            listener.local_addr().unwrap()
        ));

        assert!(!register_connected_agent_best_effort(&client, "some_other_client").await);

        let connection =
            tokio::time::timeout(std::time::Duration::from_millis(150), listener.accept()).await;
        assert!(connection.is_err(), "no request may reach the daemon");
    }

    #[tokio::test]
    async fn a_refusing_or_unreachable_daemon_is_not_an_error() {
        let (client, _request) = serve_status_once("500 Internal Server Error", "{}").await;
        assert!(!register_connected_agent_best_effort(&client, "cursor").await);

        let (client, _request) = serve_status_once("400 Bad Request", r#"{"error":"bad"}"#).await;
        assert!(!register_connected_agent_best_effort(&client, "cursor").await);

        // Nothing is listening: bind to learn a free port, then drop it.
        let port = {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            listener.local_addr().unwrap().port()
        };
        let client = crate::api::WenlanClient::with_base_url(format!("http://127.0.0.1:{port}"));
        assert!(!register_connected_agent_best_effort(&client, "cursor").await);
    }

    #[tokio::test]
    async fn a_daemon_that_never_answers_does_not_hold_the_connect_up() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = crate::api::WenlanClient::with_base_url(format!(
            "http://{}",
            listener.local_addr().unwrap()
        ));
        // Accept and hold the connection open without ever replying.
        let held = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            drop(stream);
        });

        let started = std::time::Instant::now();
        let registered = register_connected_agent_within(
            &client,
            "cursor",
            std::time::Duration::from_millis(200),
        )
        .await;
        assert!(!registered);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        held.abort();
    }

    /// Goes through Tauri's IPC, which expects camelCase argument keys unless
    /// the command says otherwise; `updateAgent` in tauri.ts sends snake_case.
    #[tokio::test(flavor = "multi_thread")]
    async fn update_agent_receives_the_snake_case_arguments_the_frontend_sends() {
        let (client, request) = serve_status_once("200 OK", AGENT_JSON).await;
        let state: State = Arc::new(RwLock::new(AppState {
            client,
            ..AppState::default()
        }));
        let app = tauri::test::mock_builder()
            .manage(state)
            .invoke_handler(tauri::generate_handler![super::update_agent])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let origin = if cfg!(windows) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        };

        tauri::test::get_ipc_response(
            &webview,
            tauri::webview::InvokeRequest {
                cmd: "update_agent".into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: origin.parse().unwrap(),
                body: tauri::ipc::InvokeBody::Json(serde_json::json!({
                    "name": "x",
                    "agent_type": "cli",
                    "trust_level": "review",
                    "display_name": "My agent",
                })),
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_string(),
            },
        )
        .expect("update_agent succeeds");

        let sent = body_of(&request.await.unwrap());
        assert_eq!(sent["agent_type"], "cli");
        assert_eq!(sent["trust_level"], "review");
        assert_eq!(sent["display_name"], "My agent");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn update_profile_receives_the_snake_case_arguments_the_frontend_sends() {
        let (client, request) = serve_status_once(
            "200 OK",
            r#"{"id":"p1","name":"x","display_name":null,"email":null,"bio":null,"avatar_path":null,"created_at":1,"updated_at":1}"#,
        )
        .await;
        let state: State = Arc::new(RwLock::new(AppState {
            client,
            ..AppState::default()
        }));
        let app = tauri::test::mock_builder()
            .manage(state)
            .invoke_handler(tauri::generate_handler![super::update_profile])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let origin = if cfg!(windows) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        };

        tauri::test::get_ipc_response(
            &webview,
            tauri::webview::InvokeRequest {
                cmd: "update_profile".into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: origin.parse().unwrap(),
                body: tauri::ipc::InvokeBody::Json(serde_json::json!({
                    "id": "p1",
                    "display_name": "Lux",
                    "avatar_path": "/tmp/me.png",
                })),
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_string(),
            },
        )
        .expect("update_profile succeeds");

        let request = request.await.unwrap();
        assert_eq!(
            request.lines().next().unwrap_or_default(),
            "PUT /api/profile HTTP/1.1"
        );
        let sent = body_of(&request);
        assert_eq!(sent["display_name"], "Lux");
        assert_eq!(sent["avatar_path"], "/tmp/me.png");
    }
}

#[cfg(test)]
mod working_on_tests {
    use super::*;

    fn item(id: &str, text: &str, added_at: i64) -> BriefItem {
        BriefItem {
            id: id.to_string(),
            text: text.to_string(),
            details: None,
            state: BriefItemState::Active,
            added_at,
            updated_at: added_at,
            gate: None,
            version: 1,
            confirmed: true,
            filled_by_wenlan: false,
        }
    }

    #[test]
    fn ux_space_1_brief_view_prefers_plain_lines_and_falls_back_to_a_first_sentence() {
        let mut b = brief(
            "wenlan",
            vec![
                item("a", "Windows signing is unresolved. PR #794 closed.", 10),
                item("b", "Merge PR #1210 (head 967c4c6)", 20),
            ],
        );
        b.active[0].filled_by_wenlan = true;
        b.last_session_summary = "Trust fixes merged (#1236).".into();
        b.last_handoff_at = Some(99);
        let mut plain = BriefPlainView {
            brief_version: Some(b.version),
            summary: Some("可信度修正都合併了。".into()),
            ..Default::default()
        };
        plain.lines.insert("b".into(), "合併共用空間".into());
        let view = space_brief_view(b.clone(), plain).unwrap();
        assert_eq!(view.summary.as_deref(), Some("可信度修正都合併了。"));
        assert_eq!(view.handed_off_at, Some(99));
        assert_eq!(
            view.active[0],
            SpaceBriefLine {
                id: "b".into(),
                line: "合併共用空間".into(),
                raw: false,
                filled_by_wenlan: false
            }
        );
        assert_eq!(
            view.active[1],
            SpaceBriefLine {
                id: "a".into(),
                line: "Windows signing is unresolved.".into(),
                raw: true,
                filled_by_wenlan: true
            }
        );
        let raw = space_brief_view(b, BriefPlainView::default()).unwrap();
        assert_eq!(raw.summary.as_deref(), Some("Trust fixes merged."));
        assert!(raw.active.iter().all(|line| line.raw));

        // The daemon's cleaned words win over the local cut for an item without a plain line.
        let mut later = brief(
            "wenlan",
            vec![item(
                "a",
                "PR #1444 (branch x/y, head 16e25880): import split",
                10,
            )],
        );
        later.version = 2;
        let mut served = BriefPlainView {
            brief_version: Some(1),
            ..Default::default()
        };
        served.fallback.insert("a".into(), "import split".into());
        let view = space_brief_view(later, served).unwrap();
        assert_eq!(view.active[0].line, "import split");
        assert!(view.active[0].raw);
        let mut empty = brief("x", vec![]);
        empty.last_session_summary = " ".into();
        assert!(space_brief_view(empty, BriefPlainView::default()).is_none());
    }

    #[test]
    fn ux_space_1_a_long_summary_shows_its_first_two_sentences() {
        for (summary, shown) in [
            (
                "Trust fixes merged (#1236). Signing, e.g. on Windows, waits. Next is the docs.",
                "Trust fixes merged. Signing, e.g. on Windows, waits.",
            ),
            (
                "修正都合併了。Windows 簽章還沒好！接下來寫文件。",
                "修正都合併了。Windows 簽章還沒好！",
            ),
        ] {
            let mut b = brief("wenlan", vec![]);
            b.last_session_summary = summary.into();
            let view = space_brief_view(b, BriefPlainView::default()).unwrap();
            assert_eq!(view.summary.as_deref(), Some(shown));
        }
    }

    fn brief(space: &str, active: Vec<BriefItem>) -> Brief {
        Brief {
            space_id: format!("{space}-id"),
            space: space.to_string(),
            last_session_summary: String::new(),
            last_handoff_at: None,
            version: 1,
            active,
            backlog: vec![item("later", "not now", 999)],
        }
    }

    #[test]
    fn ux_home_1_lists_active_items_across_spaces_newest_first() {
        let items = working_on_items(vec![
            brief(
                "wenlan",
                vec![item("a", "New tagline", 10), item("b", "Storage", 30)],
            ),
            brief("wenlan-site", vec![item("c", "Launch page", 20)]),
        ]);
        let order: Vec<(&str, &str)> = items
            .iter()
            .map(|item| (item.space.as_str(), item.text.as_str()))
            .collect();
        assert_eq!(
            order,
            vec![
                ("wenlan", "Storage"),
                ("wenlan-site", "Launch page"),
                ("wenlan", "New tagline"),
            ]
        );
    }
}
