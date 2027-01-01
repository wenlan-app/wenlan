// SPDX-License-Identifier: AGPL-3.0-only
#[cfg(target_os = "macos")]
mod native_edit_history;
#[cfg(target_os = "macos")]
#[macro_use]
extern crate objc;

#[cfg(feature = "review-fixtures")]
mod review;
#[cfg(feature = "review-fixtures")]
pub use review::run_review;

// ── App-specific modules (Tauri, sensors, UI) ──
pub mod activity;
mod agent_skills_bundle;
pub mod api;
mod ask_tool;
pub mod config;
mod daemon_start;
mod desktop_codex;
mod dock_quit;
pub mod error;
pub mod events;
mod github;
pub mod global_shortcuts;
#[cfg(target_os = "macos")]
mod handover;
mod helper_agent;
mod home_bin;
mod identity_paths;
mod indexer;
mod lifecycle;
pub mod mcp_config;
mod open_link;
mod page_attachments;
mod page_review;
mod pairing_link;
pub mod plugin_install;
mod source_paths;
// M5 presence-capability minting (D7). The page-review half is live through
// `page_review::review_page`; the claim-attest half has no daemon route yet,
// so its action variant and the test-only verifier are still unconstructed
// outside tests. See the module doc comment.
mod page_export;
#[allow(dead_code)]
mod presence;
mod problem_report;
mod quick_capture;
pub mod remote_access;
pub use wenlan_remote_link::remote_relay;
mod repair;
mod repo_wiki;
mod research;
mod research_disputes;
mod search;
mod skill_registry_commands;
mod skills_install;
mod source_lifecycle;
pub mod sources;
pub mod state;
pub mod system_info;
pub mod telemetry;
#[cfg(test)]
mod test_env;
pub mod themes;
// Public surface consumed by tray_menu (Task 15); suppress dead_code until then.
mod team_firewall;
#[allow(dead_code)]
pub(crate) mod tray_health;
#[cfg(not(feature = "review-fixtures"))]
mod tray_panel;
mod updater;
pub mod wire_state;

use state::AppState;
use std::sync::Arc;
use tokio::sync::RwLock;

// Tauri owns this guard for the lifetime of the app.
#[cfg(not(feature = "review-fixtures"))]
struct AppTrayLock(#[allow(dead_code)] std::fs::File);

#[cfg(target_os = "macos")]
fn activation_policy_for_main_window_visible(_visible: bool) -> tauri::ActivationPolicy {
    tauri::ActivationPolicy::Regular
}

#[cfg(target_os = "macos")]
fn set_main_window_dock_visibility<R: tauri::Runtime>(app: &tauri::AppHandle<R>, visible: bool) {
    // Dock tile comes from the app bundle via IconServices, which applies the
    // standard macOS rounded-rect (squircle) mask. Do NOT re-assert it with
    // setApplicationIconImage_ — a raw bitmap bypasses that mask and renders a
    // square tile while running (round only when parked).
    let _ = app.set_activation_policy(activation_policy_for_main_window_visible(visible));
}

#[cfg(not(target_os = "macos"))]
fn set_main_window_dock_visibility<R: tauri::Runtime>(_app: &tauri::AppHandle<R>, _visible: bool) {}

/// Builds the main window when its config leaves it to the app
/// (`"create": false`), so a link a page's embed opens in a new window, such
/// as a post's author or "View on X", goes to the browser. Without a handler
/// the webview drops the request and the click does nothing.
fn build_main_window(app: &tauri::AppHandle) -> tauri::Result<()> {
    let Some(config) = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == "main" && !window.create)
        .cloned()
    else {
        return Ok(());
    };
    let links = app.clone();
    tauri::WebviewWindowBuilder::from_config(app, &config)?
        .on_new_window(move |url, _features| {
            if matches!(url.scheme(), "http" | "https") {
                use tauri_plugin_shell::ShellExt;
                #[allow(deprecated)]
                if let Err(error) = links.shell().open(url.as_str(), None) {
                    log::warn!("[links] could not open {url} in the browser: {error}");
                }
            }
            tauri::webview::NewWindowResponse::Deny
        })
        .build()?;
    Ok(())
}

/// Shows, restores, and focuses the main window (second launch, pairing link).
pub(crate) fn reveal_main_window<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    use tauri::Manager;
    if let Some(window) = app.get_webview_window("main") {
        set_main_window_dock_visibility(app, true);
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// [`reveal_main_window`] on the main thread. A deep link can arrive on any
/// thread, and AppKit window and activation calls are only safe on the main one.
/// Hop through Tauri's runtime first so the work runs after the current AppKit
/// event returns, as `schedule_main_window_traffic_lights_alignment` does.
pub(crate) fn reveal_main_window_on_main_thread<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    let scheduler = app.clone();
    tauri::async_runtime::spawn(async move {
        let target = scheduler.clone();
        if let Err(error) = scheduler.run_on_main_thread(move || reveal_main_window(&target)) {
            log::warn!("[reveal] could not schedule the window on the main thread: {error}");
        }
    });
}

/// Keep the AppKit traffic lights on the same centreline as Wenlan's header.
///
/// Tao's `trafficLightPosition.y` is an inset used to size and place the
/// titlebar container. AppKit may give the buttons different local frames
/// between window styles and after a resize, so that inset cannot be treated
/// as the visible button centre. Measure the close button in the window's
/// coordinate system, then translate all three controls by the delta to the
/// product target. The correction is idempotent and can safely run after each
/// geometry change.
#[cfg(target_os = "macos")]
#[allow(deprecated)]
pub(crate) fn align_main_window_traffic_lights(window: &tauri::WebviewWindow) {
    use cocoa::appkit::{NSWindow, NSWindowButton};
    use cocoa::base::{id, nil};
    use cocoa::foundation::NSRect;
    use raw_window_handle::HasWindowHandle;

    let Ok(raw_handle) = window.window_handle() else {
        return;
    };
    let raw_window_handle::RawWindowHandle::AppKit(appkit) = raw_handle.as_raw() else {
        return;
    };

    let ns_view = appkit.ns_view.as_ptr() as id;
    unsafe {
        let ns_window: id = objc::msg_send![ns_view, window];
        if ns_window == nil {
            return;
        }

        let close = ns_window.standardWindowButton_(NSWindowButton::NSWindowCloseButton);
        let miniaturize =
            ns_window.standardWindowButton_(NSWindowButton::NSWindowMiniaturizeButton);
        let zoom = ns_window.standardWindowButton_(NSWindowButton::NSWindowZoomButton);
        if close == nil {
            return;
        }

        // `frame` is expressed in the button's superview. Converting the
        // button's bounds avoids applying that origin twice and gives us the
        // actual position in the NSWindow base coordinate system.
        let close_bounds: NSRect = objc::msg_send![close, bounds];
        let close_window_rect: NSRect = objc::msg_send![close, convertRect:close_bounds toView:nil];
        let window_frame: NSRect = objc::msg_send![ns_window, frame];
        let (horizontal_delta, vertical_delta) = traffic_light_deltas(
            window_frame.size.height,
            close_window_rect.origin.x,
            close_window_rect.origin.y,
            close_window_rect.size.height,
        );

        for button in [close, miniaturize, zoom] {
            if button == nil {
                continue;
            }
            let mut frame: NSRect = objc::msg_send![button, frame];
            frame.origin.x += horizontal_delta;
            frame.origin.y += vertical_delta;
            let _: () = objc::msg_send![button, setFrameOrigin:frame.origin];
        }
    }
}

#[cfg(target_os = "macos")]
const MAIN_HEADER_HEIGHT: f64 = 52.0;

#[cfg(target_os = "macos")]
const MAIN_TRAFFIC_LIGHT_X: f64 = 16.0;

#[cfg(target_os = "macos")]
const MAIN_TRAFFIC_LIGHT_CENTER_Y: f64 = MAIN_HEADER_HEIGHT / 2.0;

/// Return the translation in NSWindow base coordinates needed to place the
/// measured button centre on the header target. Keeping this pure makes the
/// coordinate conversion independently testable without launching AppKit.
#[cfg(target_os = "macos")]
fn traffic_light_deltas(
    window_height: f64,
    button_origin_x: f64,
    button_origin_y: f64,
    button_height: f64,
) -> (f64, f64) {
    let current_center_from_top = window_height - (button_origin_y + button_height / 2.0);
    (
        MAIN_TRAFFIC_LIGHT_X - button_origin_x,
        current_center_from_top - MAIN_TRAFFIC_LIGHT_CENTER_Y,
    )
}

#[cfg(target_os = "macos")]
pub(crate) fn schedule_main_window_traffic_lights_alignment(window: &tauri::WebviewWindow) {
    // Window events can already be delivered on AppKit's main thread, where
    // `run_on_main_thread` executes synchronously. Hop through Tauri's runtime
    // first so the correction is dispatched after the current AppKit event
    // returns and any titlebar layout it triggered has settled.
    let scheduler = window.clone();
    tauri::async_runtime::spawn(async move {
        let target = scheduler.clone();
        let _ = scheduler.run_on_main_thread(move || {
            align_main_window_traffic_lights(&target);
        });
    });
}

fn app_log_dir() -> std::path::PathBuf {
    if let Some(state_dir) = crate::identity_paths::isolated_dev_state_dir() {
        return state_dir.join("logs");
    }
    #[cfg(target_os = "macos")]
    {
        dirs::home_dir()
            .map(|home| home.join("Library/Logs/com.wenlan.desktop"))
            .unwrap_or_else(std::env::temp_dir)
    }
    #[cfg(not(target_os = "macos"))]
    {
        dirs::data_local_dir()
            .map(|base| base.join("wenlan").join("logs"))
            .unwrap_or_else(|| std::env::temp_dir().join("wenlan").join("logs"))
    }
}

fn app_log_file_name() -> &'static str {
    "wenlan.log"
}

/// Whether this platform starts the app through a LaunchAgent. macOS only —
/// nothing else here may write a plist or shell out to launchctl.
fn launch_agent_startup_enabled() -> bool {
    cfg!(target_os = "macos")
}

/// Every directory a production install owns, which a debug run must never
/// point its isolated state at. Both roots are arguments so the Windows set
/// can be asserted from a test running on any host.
#[cfg(debug_assertions)]
fn production_runtime_roots(
    home: Option<std::path::PathBuf>,
    local_app_data: Option<std::path::PathBuf>,
) -> Vec<std::path::PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = home {
        roots.extend([
            home.join("Library/Application Support/wenlan"),
            home.join("Library/Application Support/origin"),
            home.join("Library/LaunchAgents"),
            home.join("Library/Logs/com.wenlan.desktop"),
            home.join("Library/Logs/com.origin.desktop"),
            home.join(".config/wenlan-mcp"),
            home.join(".config/origin-mcp"),
            wenlan_types::places::Place::Whole.under(&home),
            home.join(".origin"),
            // Where the app keeps pages today when nothing else is chosen.
            home.join("Wenlan/knowledge"),
        ]);
        roots.extend(wenlan_types::places::library_parts(&home));
    }
    if let Some(local_app_data) = local_app_data {
        roots.extend([local_app_data.join("wenlan"), local_app_data.join("origin")]);
    }
    roots
}

/// Whether one of `dirs`, already resolved, is the visible library folder.
#[cfg(debug_assertions)]
fn is_library(home: &std::path::Path, dirs: &[&std::path::Path]) -> bool {
    std::fs::canonicalize(home.join(wenlan_types::places::LIBRARY))
        .is_ok_and(|library| dirs.contains(&library.as_path()))
}

#[cfg(debug_assertions)]
fn validate_debug_runtime_isolation() -> Result<(), String> {
    fn required(name: &str) -> Result<std::ffi::OsString, String> {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("{name} is required"))
    }

    fn required_port(name: &str) -> Result<u16, String> {
        required(name)?
            .to_string_lossy()
            .parse::<u16>()
            .map_err(|_| format!("{name} must be a valid TCP port"))
    }

    let daemon_port = required_port("WENLAN_PORT")?;
    let ui_port = required_port("WENLAN_DEV_UI_PORT")?;
    let remote_port_start = required_port("WENLAN_DEV_REMOTE_PORT_START")?;
    if daemon_port == 7878 {
        return Err("WENLAN_PORT must not use the production port 7878".to_string());
    }
    if ui_port == 1420 {
        return Err("WENLAN_DEV_UI_PORT must not use the production port 1420".to_string());
    }
    if remote_port_start > 65532 {
        return Err(
            "WENLAN_DEV_REMOTE_PORT_START must leave room for a four-port range".to_string(),
        );
    }
    if remote_port_start <= 18083 && remote_port_start.saturating_add(3) >= 18080 {
        return Err(
            "WENLAN_DEV_REMOTE_PORT_START must not overlap production ports 18080-18083"
                .to_string(),
        );
    }

    let app_id = required("WENLAN_DEV_APP_ID")?;
    if !app_id
        .to_string_lossy()
        .starts_with("com.wenlan.desktop.dev.")
    {
        return Err("WENLAN_DEV_APP_ID must use the isolated dev namespace".to_string());
    }

    let state_dir = std::path::PathBuf::from(required("WENLAN_DEV_STATE_DIR")?);
    let data_dir = std::path::PathBuf::from(required("WENLAN_DATA_DIR")?);
    let socket_path = std::path::PathBuf::from(required("WENLAN_DEV_TAURI_MCP_SOCKET")?);
    let state_dir = std::fs::canonicalize(&state_dir)
        .map_err(|error| format!("WENLAN_DEV_STATE_DIR is unavailable: {error}"))?;
    let data_dir = std::fs::canonicalize(&data_dir)
        .map_err(|error| format!("WENLAN_DATA_DIR is unavailable: {error}"))?;
    let socket_parent = socket_path
        .parent()
        .ok_or_else(|| "WENLAN_DEV_TAURI_MCP_SOCKET has no parent directory".to_string())?;
    let socket_parent = std::fs::canonicalize(socket_parent)
        .map_err(|error| format!("WENLAN_DEV_TAURI_MCP_SOCKET parent is unavailable: {error}"))?;
    let socket_path = socket_parent.join(
        socket_path
            .file_name()
            .ok_or_else(|| "WENLAN_DEV_TAURI_MCP_SOCKET has no file name".to_string())?,
    );
    if !data_dir.starts_with(&state_dir) {
        return Err("WENLAN_DATA_DIR must be contained by WENLAN_DEV_STATE_DIR".to_string());
    }
    if !socket_parent.starts_with(&state_dir) {
        return Err(
            "WENLAN_DEV_TAURI_MCP_SOCKET must be contained by WENLAN_DEV_STATE_DIR".to_string(),
        );
    }
    let production_socket_parent =
        std::fs::canonicalize("/tmp").unwrap_or_else(|_| std::path::PathBuf::from("/tmp"));
    if socket_path == production_socket_parent.join("tauri-mcp.sock") {
        return Err("WENLAN_DEV_TAURI_MCP_SOCKET must not use the production socket".to_string());
    }

    // The visible library itself too, but not what else is in there: on a Mac
    // that is ~/wenlan, maybe this checkout.
    if dirs::home_dir().is_some_and(|home| is_library(&home, &[&state_dir, &data_dir])) {
        return Err("WENLAN_DEV_STATE_DIR must not use the library folder".to_string());
    }
    for protected in production_runtime_roots(dirs::home_dir(), dirs::data_local_dir()) {
        if let Ok(protected) = std::fs::canonicalize(protected) {
            if [&state_dir, &data_dir, &socket_path]
                .iter()
                .any(|path| path.starts_with(&protected))
            {
                return Err(
                    "WENLAN_DEV_STATE_DIR must not use a production runtime root".to_string(),
                );
            }
        }
    }

    Ok(())
}

#[cfg(debug_assertions)]
#[cfg_attr(
    any(not(feature = "dev-control"), target_os = "linux"),
    allow(dead_code)
)]
fn resolve_tauri_mcp_socket_path(override_path: Option<&std::ffi::OsStr>) -> std::path::PathBuf {
    override_path
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp/tauri-mcp.sock"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuardedQuitAction {
    RequestFrontendGuard { request_id: u64, delivery_id: u64 },
    AwaitFrontendGuard,
    Force,
}

/// How many refused quits it takes before the next keypress stops asking. Two
/// means the user has already been shown the save-failure banner twice and is
/// still pressing, which is the clearest "let me out" the keyboard can express.
const GUARDED_QUIT_REFUSALS_BEFORE_FORCE: u32 = 2;

/// Refusals only read as insistence while the user is still pressing. A refusal
/// from ten minutes ago says nothing about this quit, so a lapsed tally is
/// dropped — otherwise a session that refused twice at noon would force-quit
/// over unsaved text at five.
const GUARDED_QUIT_REFUSAL_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuardedQuitPhase {
    Idle,
    AwaitingAcknowledgement {
        request_id: u64,
        delivery_id: u64,
    },
    Handling {
        request_id: u64,
        last_acked_delivery_id: u64,
    },
    Forcing,
}

#[derive(Debug)]
struct GuardedQuitCoordinator {
    next_request_id: u64,
    phase: GuardedQuitPhase,
    /// Refusals counted across requests, not within one. A refusal returns the
    /// coordinator to `Idle`, so the tally cannot live on the request state.
    recent_refusals: u32,
    last_refusal_at: Option<std::time::Instant>,
}

impl GuardedQuitCoordinator {
    const fn new() -> Self {
        Self {
            next_request_id: 0,
            phase: GuardedQuitPhase::Idle,
            recent_refusals: 0,
            last_refusal_at: None,
        }
    }

    /// The refusal tally, dropped to zero first if the last one has aged out.
    fn refusals_within_window(&mut self, now: std::time::Instant) -> u32 {
        let still_recent = self
            .last_refusal_at
            .is_some_and(|at| now.duration_since(at) <= GUARDED_QUIT_REFUSAL_WINDOW);
        if !still_recent {
            self.recent_refusals = 0;
            self.last_refusal_at = None;
        }
        self.recent_refusals
    }

    fn request(&mut self) -> GuardedQuitAction {
        self.request_at(std::time::Instant::now())
    }

    fn request_at(&mut self, now: std::time::Instant) -> GuardedQuitAction {
        let (request_id, delivery_id) = match self.phase {
            GuardedQuitPhase::Idle => {
                if self.refusals_within_window(now) >= GUARDED_QUIT_REFUSALS_BEFORE_FORCE {
                    self.phase = GuardedQuitPhase::Forcing;
                    return GuardedQuitAction::Force;
                }
                self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
                (self.next_request_id, 1)
            }
            GuardedQuitPhase::Handling {
                request_id,
                last_acked_delivery_id,
            } => (request_id, last_acked_delivery_id.wrapping_add(1).max(1)),
            GuardedQuitPhase::AwaitingAcknowledgement { .. } | GuardedQuitPhase::Forcing => {
                return GuardedQuitAction::AwaitFrontendGuard;
            }
        };
        self.phase = GuardedQuitPhase::AwaitingAcknowledgement {
            request_id,
            delivery_id,
        };
        GuardedQuitAction::RequestFrontendGuard {
            request_id,
            delivery_id,
        }
    }

    fn acknowledge(&mut self, request_id: u64, delivery_id: u64) -> bool {
        if self.phase
            != (GuardedQuitPhase::AwaitingAcknowledgement {
                request_id,
                delivery_id,
            })
        {
            return false;
        }
        self.phase = GuardedQuitPhase::Handling {
            request_id,
            last_acked_delivery_id: delivery_id,
        };
        true
    }

    /// True when the message names the delivery the coordinator is actually on.
    /// Matching both ids keeps a late message from a superseded delivery from
    /// tearing down the one that replaced it.
    fn addresses_current_delivery(&self, request_id: u64, delivery_id: u64) -> bool {
        match self.phase {
            GuardedQuitPhase::AwaitingAcknowledgement {
                request_id: active_request_id,
                delivery_id: active_delivery_id,
            } => active_request_id == request_id && active_delivery_id == delivery_id,
            GuardedQuitPhase::Handling {
                request_id: active_request_id,
                last_acked_delivery_id,
            } => active_request_id == request_id && last_acked_delivery_id == delivery_id,
            GuardedQuitPhase::Idle | GuardedQuitPhase::Forcing => false,
        }
    }

    /// The frontend refused: it could not persist, and has shown the user the
    /// save-failure banner. Counts toward the keyboard escape hatch.
    fn cancel(&mut self, request_id: u64, delivery_id: u64) -> bool {
        self.cancel_at(request_id, delivery_id, std::time::Instant::now())
    }

    fn cancel_at(&mut self, request_id: u64, delivery_id: u64, now: std::time::Instant) -> bool {
        if !self.addresses_current_delivery(request_id, delivery_id) {
            return false;
        }
        self.phase = GuardedQuitPhase::Idle;
        self.recent_refusals = self.refusals_within_window(now).saturating_add(1);
        self.last_refusal_at = Some(now);
        true
    }

    /// We could not deliver the request at all. The user never saw a banner, so
    /// this must not push them toward the escape hatch.
    fn abandon(&mut self, request_id: u64, delivery_id: u64) -> bool {
        if !self.addresses_current_delivery(request_id, delivery_id) {
            return false;
        }
        self.phase = GuardedQuitPhase::Idle;
        true
    }

    fn expire_unacknowledged(&mut self, request_id: u64, delivery_id: u64) -> bool {
        if self.phase
            != (GuardedQuitPhase::AwaitingAcknowledgement {
                request_id,
                delivery_id,
            })
        {
            return false;
        }
        self.phase = GuardedQuitPhase::Forcing;
        true
    }

    fn force_if_in_flight(&mut self) -> bool {
        match self.phase {
            GuardedQuitPhase::AwaitingAcknowledgement { .. }
            | GuardedQuitPhase::Handling { .. } => {
                self.phase = GuardedQuitPhase::Forcing;
                true
            }
            GuardedQuitPhase::Idle | GuardedQuitPhase::Forcing => false,
        }
    }
}

static QUIT_GUARD: std::sync::Mutex<GuardedQuitCoordinator> =
    std::sync::Mutex::new(GuardedQuitCoordinator::new());

fn with_guarded_quit<T>(f: impl FnOnce(&mut GuardedQuitCoordinator) -> T) -> T {
    let mut guard = QUIT_GUARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut guard)
}

fn guarded_quit_ack_timeout() -> std::time::Duration {
    std::time::Duration::from_secs(2)
}

#[cfg(not(feature = "review-fixtures"))]
#[tauri::command]
fn acknowledge_guarded_quit_request(request_id: u64, delivery_id: u64) -> bool {
    with_guarded_quit(|guard| guard.acknowledge(request_id, delivery_id))
}

#[cfg(not(feature = "review-fixtures"))]
#[tauri::command]
fn cancel_guarded_quit_request(request_id: u64, delivery_id: u64) -> bool {
    let cancelled = with_guarded_quit(|guard| guard.cancel(request_id, delivery_id));
    // A refused quit ends a pending handover too: the user keeps this app to
    // fix the save, and a later quit must not reopen the newer bundle.
    #[cfg(target_os = "macos")]
    if cancelled {
        lifecycle::clear_handover_bundle();
    }
    // Likewise the tray's keep-registration arm: the quit it was armed for is
    // not happening, and a later Cmd+Q must still uninstall the LaunchAgents.
    if cancelled {
        lifecycle::disarm_quit_keep_registration();
    }
    cancelled
}

#[cfg(not(feature = "review-fixtures"))]
fn force_full_quit(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        if let Err(e) = crate::lifecycle::quit_origin(&app).await {
            log::error!("[app] forced quit failed: {e}");
            crate::lifecycle::exit_after_quit(&app, 1);
        }
    });
}

/// The guarded quit's own timer only covers the acknowledgement. Once the
/// frontend has acknowledged, nothing bounds how long it takes to call the
/// full quit, and a hung persist would leave the old app hidden with the user
/// staring at nothing. A handover therefore carries a hard deadline: a quit
/// still in flight when it passes is forced. A guard the frontend refused (it
/// could not save) has already dropped the handover and is left alone.
#[cfg(all(target_os = "macos", not(feature = "review-fixtures")))]
fn arm_handover_deadline(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(handover::QUIT_DEADLINE).await;
        if lifecycle::handover_pending()
            && !lifecycle::is_quitting()
            && with_guarded_quit(GuardedQuitCoordinator::force_if_in_flight)
        {
            log::warn!(
                "[handover] the guarded quit did not finish within {:?}; forcing shutdown",
                handover::QUIT_DEADLINE
            );
            force_full_quit(app);
        }
    });
}

#[cfg(not(feature = "review-fixtures"))]
fn request_full_quit(app: &tauri::AppHandle) -> Result<(), tauri::Error> {
    use tauri::Emitter;
    match with_guarded_quit(GuardedQuitCoordinator::request) {
        GuardedQuitAction::RequestFrontendGuard {
            request_id,
            delivery_id,
        } => {
            let payload = serde_json::json!({
                "requestId": request_id,
                "deliveryId": delivery_id,
            });
            if let Err(error) = app.emit("quit-requested", payload) {
                with_guarded_quit(|guard| guard.abandon(request_id, delivery_id));
                // No quit follows this request; drop any keep-registration
                // arm so it cannot leak into a later plain quit.
                crate::lifecycle::disarm_quit_keep_registration();
                return Err(error);
            }
            let app_for_timeout = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(guarded_quit_ack_timeout()).await;
                if with_guarded_quit(|guard| guard.expire_unacknowledged(request_id, delivery_id)) {
                    log::warn!(
                        "[app] frontend did not acknowledge guarded quit delivery; forcing shutdown"
                    );
                    force_full_quit(app_for_timeout);
                }
            });
        }
        GuardedQuitAction::AwaitFrontendGuard => {}
        GuardedQuitAction::Force => {
            log::warn!(
                "[app] guarded quit refused {GUARDED_QUIT_REFUSALS_BEFORE_FORCE} times in a row; forcing shutdown"
            );
            force_full_quit(app.clone());
        }
    }
    Ok(())
}

/// The release part of a version. Build metadata (`0.17.0+g1234abcd`) never
/// counts as a mismatch on either side: a source build carries it, and so can
/// a published daemon whose binary was built before its tag existed.
///
/// Ungated (unlike its first caller in `run()`): the daemon version
/// self-heal in `daemon_start` shares it in every build.
pub(crate) fn release_part(version: &str) -> &str {
    version.split('+').next().unwrap_or(version)
}

/// Tray menu item ids, for the platforms that show a menu instead of the
/// panel (Linux trays send no clicks). The builder and the menu-event handler
/// both go through these, so the unit test on [`tray_menu_ids::ALL`] pins the
/// contract.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) mod tray_menu_ids {
    pub const SHOW: &str = "show";
    pub const QUIT: &str = "quit";
    #[cfg(test)]
    pub const ALL: [&str; 2] = [SHOW, QUIT];
}

/// The tray's one Quit, from the panel or the Linux menu. It stops Wenlan and
/// its daemon now, and leaves the LaunchAgent registration alone: whether
/// Wenlan comes back at next login is the Run at Login setting's call, which
/// quitting from the tray must not change behind the user's back.
#[cfg(not(feature = "review-fixtures"))]
fn quit_from_tray(app: &tauri::AppHandle) {
    crate::lifecycle::arm_quit_keep_registration();
    if let Err(e) = request_full_quit(app) {
        log::error!("[tray] failed to request guarded quit: {e}");
        // The failed request disarmed; the forced quit that replaces it is
        // still the tray's keep-registration quit.
        crate::lifecycle::arm_quit_keep_registration();
        force_full_quit(app.clone());
    }
}

#[cfg(not(feature = "review-fixtures"))]
fn install_tray_icon(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::{tray::TrayIconEvent, Manager};

    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-icon.png"))?;
    let tray = tauri::tray::TrayIconBuilder::with_id("main")
        .icon(icon)
        .icon_as_template(true)
        .build(app)?;

    let signal = crate::tray_health::spawn_poller(app.clone());
    app.manage(signal);

    #[cfg(target_os = "linux")]
    {
        use tauri::menu::{MenuBuilder, MenuItemBuilder};
        let show_item = MenuItemBuilder::with_id(tray_menu_ids::SHOW, "Show Wenlan").build(app)?;
        let quit_item = MenuItemBuilder::with_id(tray_menu_ids::QUIT, "Quit Wenlan").build(app)?;
        let tray_menu = MenuBuilder::new(app)
            .item(&show_item)
            .item(&quit_item)
            .build()?;
        let _ = tray.set_menu(Some(tray_menu));
        let handle_for_menu = app.clone();
        tray.on_menu_event(move |_tray, event| match event.id().as_ref() {
            id if id == tray_menu_ids::SHOW => {
                let app = handle_for_menu.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) =
                        tray_panel::open_main(app, tray_panel::TrayPanelTarget::Home).await
                    {
                        log::warn!("[tray] could not show Wenlan: {e}");
                    }
                });
            }
            id if id == tray_menu_ids::QUIT => quit_from_tray(&handle_for_menu),
            _ => {}
        });
    }

    let handle_for_tray = app.clone();
    tray.on_tray_icon_event(move |_tray, event| {
        if let TrayIconEvent::Click {
            rect, button_state, ..
        } = event
        {
            if button_state == tauri::tray::MouseButtonState::Up {
                let icon = tray_panel::icon_rect(&handle_for_tray, &rect);
                tray_panel::toggle(&handle_for_tray, Some(icon));
            }
        }
    });
    Ok(())
}

#[cfg(not(feature = "review-fixtures"))]
#[tauri::command]
fn tray_panel_quit(app: tauri::AppHandle) {
    if let Some(win) = tauri::Manager::get_webview_window(&app, tray_panel::LABEL) {
        tray_panel::hide(&win);
    }
    quit_from_tray(&app);
}

#[cfg(target_os = "macos")]
fn startup_reveal_fallback_delay() -> std::time::Duration {
    std::time::Duration::from_millis(1200)
}

#[cfg(target_os = "macos")]
fn startup_reveal_fallback_needed(ready: bool, visible: bool) -> bool {
    !ready || !visible
}

#[cfg(not(feature = "review-fixtures"))]
/// The file log's background writer; dropping it flushes queued lines.
static LOG_FILE_GUARD: std::sync::Mutex<Option<tracing_appender::non_blocking::WorkerGuard>> =
    std::sync::Mutex::new(None);

#[cfg(not(feature = "review-fixtures"))]
/// Flush the file log before the process ends. Lines logged after this still
/// reach stderr but not the file.
fn flush_log_file() {
    drop(
        LOG_FILE_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take(),
    );
}

#[cfg(not(feature = "review-fixtures"))]
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(debug_assertions)]
    if let Err(error) = validate_debug_runtime_isolation() {
        panic!("unsafe debug runtime refused: {error}. Start the app with `pnpm dev:all`");
    }

    // Log sinks: stderr (for terminal launches, `pnpm dev:all`) AND a file
    // under the selected app identity. Debug builds write into the worktree
    // state directory; production uses the platform-native log location.
    // GUI launches send stderr to /dev/null, so without the file sink any
    // setup() error — e.g. a sidecar spawn ENOENT — is silent. That is
    // exactly how the origin-server spawn regression hid for ~15 minutes
    // of live debugging before the culprit was found. Keep both sinks.
    use tracing_subscriber::prelude::*;

    let log_dir = app_log_dir();
    let _ = std::fs::create_dir_all(&log_dir);
    let file_appender = tracing_appender::rolling::never(&log_dir, app_log_file_name());
    let (file_writer, guard) = tracing_appender::non_blocking(file_appender);
    // The guard flushes the background worker on drop. It lives for the whole
    // process; `RunEvent::Exit` drops it after the last line, so the exit line
    // reaches the file before the process ends.
    *LOG_FILE_GUARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(guard);

    let env_filter = || {
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
            // Was "warn" plus info-level targets for wenlan_lib::{trigger,router,sensor} —
            // all three modules are gone, so those directives named nothing and the
            // filter was already just "warn" in effect.
            tracing_subscriber::EnvFilter::new("warn")
        })
    };

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_target(true)
                .with_ansi(true)
                .with_writer(std::io::stderr)
                .with_filter(env_filter()),
        )
        .with(
            tracing_subscriber::fmt::layer()
                .with_target(true)
                .with_ansi(false)
                .with_writer(file_writer)
                .with_filter(env_filter()),
        )
        .init();

    tracing::info!(
        log_file = ?log_dir.join(app_log_file_name()),
        "wenlan app starting; logs tee'd to file"
    );

    // A panic's message goes to stderr, which a Finder or Dock launch sends
    // nowhere. Put it in the log file too, so an exit by panic says why.
    let default_panic_hook = std::panic::take_hook();
    // Written straight to the file: the logger's worker may never run again.
    lifecycle::set_log_file_path(log_dir.join(app_log_file_name()));
    std::panic::set_hook(Box::new(move |info| {
        lifecycle::write_log_line_now(&format!("ERROR [app] panic: {info}"));
        default_panic_hook(info);
    }));

    let app_state = AppState::new();

    let builder =
        tauri::Builder::default().plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            // A second launch of a *newer* bundle means the user upgraded and
            // wants the new version, not the old window brought to the front.
            #[cfg(target_os = "macos")]
            {
                let running = app.package_info().version.clone();
                if let Some(newer) = handover::newer_bundle_from_launch(&argv, &running) {
                    log::warn!(
                        "[handover] Wenlan {} was launched while {running} is running; quitting so {} can take over",
                        newer.version,
                        newer.bundle.display()
                    );
                    lifecycle::set_handover_bundle(newer.bundle);
                    match request_full_quit(app) {
                        Ok(()) => arm_handover_deadline(app.clone()),
                        Err(e) => {
                            log::error!("[handover] failed to request guarded quit: {e}");
                            force_full_quit(app.clone());
                        }
                    }
                    return;
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = &argv;
            // A wenlan:// link in argv has already reached the deep-link
            // plugin (the single-instance `deep-link` feature forwards it).
            reveal_main_window(app);
        }));

    // Not on Linux: see the tauri-plugin-mcp entry in app/Cargo.toml.
    #[cfg(all(feature = "dev-control", debug_assertions, not(target_os = "linux")))]
    let builder = {
        let socket_override = std::env::var_os("WENLAN_DEV_TAURI_MCP_SOCKET");
        let socket_path = resolve_tauri_mcp_socket_path(socket_override.as_deref());
        builder.plugin(tauri_plugin_mcp::init_with_config(
            tauri_plugin_mcp::PluginConfig::new("wenlan".to_string())
                .start_socket_server(true)
                .socket_path(socket_path),
        ))
    };

    builder
        // After single-instance, so a second launch forwards its wenlan:// link.
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_clipboard_x::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .manage(Arc::new(RwLock::new(app_state)))
        .manage(pairing_link::PendingPairingLink::default())
        .manage(open_link::PendingOpenLink::default())
        .manage(global_shortcuts::EditorCompositionGuard::default())
        .manage(Arc::new(tokio::sync::Mutex::new(
            None::<indexer::FileWatcher>,
        )))
        .manage(quick_capture::QuickCapturePlacementState(
            std::sync::Mutex::new(Default::default()),
        ))
        .manage(tray_panel::TrayPanelState::default())
        .setup(|app| {
            // Held until the app exits, so the standalone tray can yield to it.
            // Never unlink the lock: another process may already have it open.
            let root = wenlan_core::config::data_root();
            std::fs::create_dir_all(&root)?;
            // Remove a stale handoff request before publishing our app lock.
            // A helper that observes the lock after this point can safely
            // signal the guarded tray quit below.
            let _ = std::fs::remove_file(root.join("tray.quit"));
            let lock = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(root.join("tray-app.lock"))?;
            fs2::FileExt::try_lock_exclusive(&lock)?;
            app.manage(AppTrayLock(lock));
            // The helper owns visibility until it has destroyed its tray icon.
            // Retry in the background so this handoff cannot stall app startup
            // or create two visible icons when the helper is slow to exit.
            let visible_lock = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(root.join("tray-visible.lock"))?;
            let tray_app = app.handle().clone();
            std::thread::Builder::new()
                .name("tray-visibility-handoff".into())
                .spawn(move || loop {
                    match fs2::FileExt::try_lock_exclusive(&visible_lock) {
                        Ok(()) => {
                            let app_for_main = tray_app.clone();
                            if let Err(error) = tray_app.run_on_main_thread(move || {
                                if let Err(error) = install_tray_icon(&app_for_main) {
                                    log::error!("[tray] could not install tray icon after handoff: {error}");
                                }
                                let _ = fs2::FileExt::unlock(&visible_lock);
                            }) {
                                log::error!("[tray] could not schedule tray installation: {error}");
                            }
                            break;
                        }
                        Err(error)
                            if error.kind() == std::io::ErrorKind::WouldBlock
                                || fs2::lock_contended_error()
                                    .raw_os_error()
                                    .is_some_and(|raw| error.raw_os_error() == Some(raw)) =>
                        {
                            std::thread::sleep(std::time::Duration::from_millis(25));
                        }
                        Err(error) => {
                            log::error!("[tray] visibility handoff failed: {error}");
                            break;
                        }
                    }
                })?;
            let handle = app.handle().clone();

            #[cfg(not(feature = "review-fixtures"))]
            {
                let quit_root = root.clone();
                let quit_handle = handle.clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        if quit_root.join("tray.quit").exists() {
                            match std::fs::remove_file(quit_root.join("tray.quit")) {
                                Ok(()) => quit_from_tray(&quit_handle),
                                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                                    log::warn!("[tray] could not consume forwarded Quit: {error}");
                                }
                                Err(_) => {}
                            }
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                });
            }

            #[cfg(target_os = "macos")]
            native_edit_history::install(&handle)?;

            // Dock Quit and Cmd+Q close the windows; the menu bar icon and
            // the background service stay. The tray panel's Quit exits.
            #[cfg(target_os = "macos")]
            dock_quit::install(&handle);

            build_main_window(&handle)?;

            // Tell the Claude Code and Codex plugins where this app's
            // wenlan-mcp is, and point ~/.wenlan/bin at those same binaries
            // when an older copy is what PATH and MCP configs still run.
            tauri::async_runtime::spawn_blocking(|| {
                // Copy first: from an AppImage the recorded path is the copy.
                home_bin::sync_bundled_home_bin();
                mcp_config::record_app_wenlan_mcp_path();
            });

            // Keep the app LaunchServices-friendly: the UI process is a normal
            // Dock app from startup, while close/hide only affects the window.
            #[cfg(target_os = "macos")]
            {
                app.set_activation_policy(activation_policy_for_main_window_visible(false));
            }

            // wenlan://page/{id} and wenlan://memory/{id} open that item;
            // wenlan://pair?code= links come from the relay pairing page. A
            // link that launched the app is in get_current; later ones arrive
            // here.
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                let link_handle = handle.clone();
                app.deep_link().on_open_url(move |event| {
                    let rest = open_link::accept_urls(&link_handle, &event.urls());
                    pairing_link::accept_urls(&link_handle, &rest);
                });
                match app.deep_link().get_current() {
                    Ok(Some(urls)) => {
                        let rest = open_link::accept_urls(&handle, &urls);
                        pairing_link::accept_urls(&handle, &rest);
                    }
                    Ok(None) => {}
                    Err(error) => log::warn!("[pairing-link] could not read launch links: {error}"),
                }
            }

            // Tray-app pattern: red-X on the main window hides instead of closing.
            // Without this handler the default Tauri close-button behavior destroys
            // the window, after which the tray "Show" menu's get_webview_window
            // returns None and silently no-ops — leaving a tray icon with no way
            // to bring the window back. prevent_close + hide() keeps the window
            // alive (cheap — it's just hidden), so subsequent show()+set_focus()
            // calls from the tray work.
            {
                use tauri::{Manager, WindowEvent};
                if let Some(main_window) = app.get_webview_window("main") {
                    let win = main_window.clone();
                    let app_for_close = handle.clone();
                    main_window.on_window_event(move |event| {
                        if let WindowEvent::CloseRequested { api, .. } = event {
                            api.prevent_close();
                            let _ = win.hide();
                            set_main_window_dock_visibility(&app_for_close, false);
                        }

                        // A Dock or Cmd+Q quit drops the Dock icon
                        // (`dock_quit`). Any path that brings the main window
                        // back, including the frontend's own `show()`, gets
                        // it back here.
                        if let WindowEvent::Focused(true) = event {
                            set_main_window_dock_visibility(&app_for_close, true);
                        }

                        #[cfg(target_os = "macos")]
                        if matches!(
                            event,
                            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }
                        ) {
                            // AppKit can rebuild the titlebar controls after
                            // the resize event. Queue the correction after
                            // that layout pass rather than using a fixed y
                            // value that only matches one window style.
                            schedule_main_window_traffic_lights_alignment(&win);
                        }
                    });
                }
            }

            // Repair a stale server plist before daemon selection. The full
            // first-run install can stay async, but an already-running daemon
            // with the wrong data root must not win the port before repair.
            let launch_agent_startup = launch_agent_startup_enabled();
            let daemon_startup_preflight_ok = if launch_agent_startup {
                use tauri::Emitter;
                let launchctl = crate::lifecycle::SystemLaunchctl;
                match crate::lifecycle::prepare_server_plist_for_startup(&launchctl) {
                    Ok(()) => true,
                    Err(e) => {
                        log::warn!("[startup] server plist data-dir preflight failed: {e}");
                        let _ = handle.emit("origin-fallback-mode", ());
                        false
                    }
                }
            } else {
                log::info!("[startup] LaunchAgent preflight is not applicable on this platform");
                true
            };
            // Carry the outcome to the on-demand "Start Wenlan" command, which
            // must not re-run the mutating preflight from a user click.
            crate::daemon_start::set_startup_preflight_ok(daemon_startup_preflight_ok);

            // First-run silent install — H6: run on a blocking task so we
            // don't block setup() (which delays Tauri start by hundreds of ms).
            //
            // The daemon's owner is decided here, once that install has
            // settled: launchd when the server LaunchAgent is in place,
            // otherwise our own sidecar. Spawning the sidecar at once and
            // registering launchd in parallel made the two fight for the port
            // on a fresh Mac (first-run gauntlet finding F16): `wenlan
            // background on` failed against the still-booting sidecar, or
            // launchd's daemon lost the port to it and looped on exit 75.
            if launch_agent_startup {
                use tauri::Emitter;
                let install_handle = handle.clone();
                let pending = crate::daemon_start::LaunchdInstallPending::begin();
                tauri::async_runtime::spawn(async move {
                    let result = tauri::async_runtime::spawn_blocking(|| {
                        let launchctl = crate::lifecycle::SystemLaunchctl;
                        crate::lifecycle::first_run_install_if_needed(&launchctl)
                    })
                    .await;
                    match result {
                        Ok(Ok(())) => {
                            log::info!("[first-run] plist install ok or unnecessary");
                        }
                        Ok(Err(e)) => {
                            log::warn!(
                                "[first-run] plist install failed, fallback mode: {e}"
                            );
                            let _ = install_handle.emit("origin-fallback-mode", ());
                        }
                        Err(e) => {
                            log::warn!("[first-run] install task join error: {e}");
                            let _ = install_handle.emit("origin-fallback-mode", ());
                        }
                    }
                    // The guard moved into this task, so a panic above
                    // releases it too; here it is released under the owner
                    // lock, together with the decision it was protecting.
                    crate::daemon_start::settle_startup_owner(
                        &install_handle,
                        daemon_startup_preflight_ok,
                        pending,
                    )
                    .await;
                });
            }

            // Configure macOS window: rounded corners, hide traffic lights, set bg color
            #[cfg(target_os = "macos")]
            #[allow(deprecated, unexpected_cfgs)]
            {
                use cocoa::appkit::{NSColor, NSWindow};
                use cocoa::base::{id, nil};
                use raw_window_handle::HasWindowHandle;
                use tauri::Manager;

                if let Some(win) = app.get_webview_window("main") {
                    // Size first because AppKit can recalculate titlebar control
                    // frames while the window geometry changes.
                    let _ = win.set_size(tauri::Size::Logical(tauri::LogicalSize::new(
                        1280.0, 720.0,
                    )));
                    let _ = win.center();

                    // The initial Tao inset is only a starting point. Run the
                    // AppKit correction after the titlebar has laid out so
                    // review and installed windows use their actual button
                    // geometry.
                    schedule_main_window_traffic_lights_alignment(&win);

                    if let Ok(raw_handle) = win.window_handle() {
                        if let raw_window_handle::RawWindowHandle::AppKit(appkit) =
                            raw_handle.as_raw()
                        {
                            let ns_view = appkit.ns_view.as_ptr() as id;
                            unsafe {
                                let ns_win: id = objc::msg_send![ns_view, window];
                                let bg = NSColor::colorWithRed_green_blue_alpha_(
                                    nil,
                                    22.0 / 255.0,
                                    33.0 / 255.0,
                                    62.0 / 255.0,
                                    1.0,
                                );
                                ns_win.setBackgroundColor_(bg);
                            }
                        }
                    }
                    // Size the window and keep app-ready as a focus/activation
                    // refinement. The main window is visible from config so launch
                    // cannot depend on a frontend event to appear.
                    {
                        use tauri::Listener;
                        let app_ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
                        let win_for_ready = win.clone();
                        let app_for_ready = handle.clone();
                        let app_ready_for_event = app_ready.clone();
                        // Listen for the frontend "app-ready" event
                        handle.listen("app-ready", move |_| {
                            app_ready_for_event
                                .store(true, std::sync::atomic::Ordering::SeqCst);
                            set_main_window_dock_visibility(&app_for_ready, true);
                            let _ = win_for_ready.show();
                            let _ = win_for_ready.unminimize();
                            let _ = win_for_ready.set_focus();
                        });

                        let win_for_fallback = win.clone();
                        let app_for_fallback = handle.clone();
                        tauri::async_runtime::spawn(async move {
                            tokio::time::sleep(startup_reveal_fallback_delay()).await;
                            let ready = app_ready.load(std::sync::atomic::Ordering::SeqCst);
                            let visible = win_for_fallback.is_visible().unwrap_or(false);
                            if startup_reveal_fallback_needed(ready, visible) {
                                log::warn!(
                                    "[startup] app-ready did not reveal the main window; showing fallback"
                                );
                                set_main_window_dock_visibility(&app_for_fallback, true);
                                let _ = win_for_fallback.show();
                                let _ = win_for_fallback.unminimize();
                                let _ = win_for_fallback.set_focus();
                            }
                        });
                    }
                }
            }

            // Create transparent toast overlay window
            {
                use tauri::{WebviewUrl, WebviewWindowBuilder};

                let toast_win = WebviewWindowBuilder::new(
                    app,
                    "toast",
                    WebviewUrl::App("index.html#toast".into()),
                )
                .title("")
                .inner_size(340.0, 200.0)
                .decorations(false)
                .transparent(true)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .focused(false)
                .visible(false)
                .build()?;

                // GTK only gives a window its GDK surface when it is first
                // shown, and tao unwraps that surface to make the window
                // click-through. On a hidden window that unwrap panics inside
                // the event loop and aborts the app at startup, so realize it
                // first: that creates the surface without putting anything on
                // screen.
                #[cfg(target_os = "linux")]
                {
                    use gtk::prelude::WidgetExt;
                    if let Ok(gtk_window) = toast_win.gtk_window() {
                        gtk_window.realize();
                    }
                }
                toast_win.set_ignore_cursor_events(true)?;

                #[cfg(target_os = "macos")]
                #[allow(deprecated)]
                {
                    use cocoa::appkit::NSColor;
                    use cocoa::base::{id, nil, NO};
                    use raw_window_handle::HasWindowHandle;

                    if let Ok(raw_handle) = toast_win.window_handle() {
                        if let raw_window_handle::RawWindowHandle::AppKit(appkit) =
                            raw_handle.as_raw()
                        {
                            let ns_view = appkit.ns_view.as_ptr() as id;
                            unsafe {
                                let ns_win: id = objc::msg_send![ns_view, window];
                                let clear = NSColor::clearColor(nil);
                                let _: () = msg_send![ns_win, setBackgroundColor: clear];
                                let _: () = msg_send![ns_win, setOpaque: NO];
                                let _: () = msg_send![ns_win, setHasShadow: NO];
                                let style_mask: u64 = msg_send![ns_win, styleMask];
                                let _: () =
                                    msg_send![ns_win, setStyleMask: style_mask | (1u64 << 7)];
                                let _: () = msg_send![ns_win, setLevel: 25_i64];
                            }
                        }
                    }
                }
            }

            // The small panel under the tray icon, hidden until a click.
            {
                use tauri::{WebviewUrl, WebviewWindowBuilder, WindowEvent};

                let panel_win = WebviewWindowBuilder::new(
                    app,
                    tray_panel::LABEL,
                    WebviewUrl::App("index.html#tray-panel".into()),
                )
                .title("Wenlan")
                .inner_size(tray_panel::WIDTH, tray_panel::INITIAL_HEIGHT)
                .decorations(false)
                .transparent(true)
                .always_on_top(true)
                .visible_on_all_workspaces(true)
                .skip_taskbar(true)
                .resizable(false)
                .visible(false)
                .build()?;

                let handle_for_panel = handle.clone();
                panel_win.on_window_event(move |event| {
                    if let WindowEvent::Focused(false) = event {
                        tray_panel::on_focus_lost(&handle_for_panel);
                    }
                });

                #[cfg(target_os = "macos")]
                #[allow(deprecated)]
                {
                    use cocoa::appkit::NSColor;
                    use cocoa::base::{id, nil, NO};
                    use raw_window_handle::HasWindowHandle;

                    if let Ok(raw_handle) = panel_win.window_handle() {
                        if let raw_window_handle::RawWindowHandle::AppKit(appkit) =
                            raw_handle.as_raw()
                        {
                            let ns_view = appkit.ns_view.as_ptr() as id;
                            unsafe {
                                let ns_win: id = objc::msg_send![ns_view, window];
                                let clear = NSColor::clearColor(nil);
                                let _: () = msg_send![ns_win, setBackgroundColor: clear];
                                let _: () = msg_send![ns_win, setOpaque: NO];
                            }
                        }
                    }
                }
            }

            // Create quick-capture popup window
            {
                use tauri::{WebviewUrl, WebviewWindowBuilder};

                let qc_win = WebviewWindowBuilder::new(
                    app,
                    "quick-capture",
                    WebviewUrl::App("index.html#quick-capture".into()),
                )
                .title("Quick Capture")
                .inner_size(quick_capture::QC_WIDTH, quick_capture::QC_HEIGHT)
                .decorations(false)
                .transparent(true)
                .skip_taskbar(true)
                .resizable(false)
                .visible(false)
                .build()?;
                #[cfg(not(target_os = "macos"))]
                let _ = &qc_win;

                #[cfg(target_os = "macos")]
                #[allow(deprecated)]
                {
                    use cocoa::appkit::NSColor;
                    use cocoa::base::{id, nil, NO};
                    use raw_window_handle::HasWindowHandle;

                    if let Ok(raw_handle) = qc_win.window_handle() {
                        if let raw_window_handle::RawWindowHandle::AppKit(appkit) =
                            raw_handle.as_raw()
                        {
                            let ns_view = appkit.ns_view.as_ptr() as id;
                            unsafe {
                                let ns_win: id = objc::msg_send![ns_view, window];
                                let clear = NSColor::clearColor(nil);
                                let _: () = msg_send![ns_win, setBackgroundColor: clear];
                                let _: () = msg_send![ns_win, setOpaque: NO];
                                let _: () = msg_send![ns_win, setHasShadow: NO];
                            }
                        }
                    }
                }
            }

            // Register global shortcuts. The accelerators live in
            // `global_shortcuts::SHORTCUTS`.
            use tauri::Manager;
            use tauri_plugin_global_shortcut::GlobalShortcutExt;

            let state: tauri::State<Arc<RwLock<AppState>>> = app.state();
            let state_clone = state.inner().clone();
            let watcher_state: tauri::State<Arc<tokio::sync::Mutex<Option<indexer::FileWatcher>>>> =
                app.state();
            let watcher_clone = watcher_state.inner().clone();

            // Save app_handle
            {
                let state_for_handle = state_clone.clone();
                let app_handle = handle.clone();
                tauri::async_runtime::block_on(async {
                    let mut s = state_for_handle.write().await;
                    s.app_handle = Some(app_handle);
                });
            }

            // Register the global shortcuts — one at a time, and never fatally.
            //
            // A hotkey belongs to whichever process grabbed it first, desktop
            // wide, so "already registered" is an ordinary answer: another app
            // holds Ctrl+K, or a second Wenlan does. The single-instance plugin
            // does not prevent the second case; it keys on the bundle
            // identifier, so a build with a different identifier is not "the
            // same instance" to it and arrives here with the running app's
            // hotkeys still held.
            //
            // This used to be one `on_shortcuts([..])?` call. That helper stops
            // at the first refusal — so one taken hotkey also cost the other
            // two — and the `?` carried the error out of `setup()`, which Tauri
            // turns into `Failed to setup app: HotKey already registered: ...`
            // and a panic, seconds after the window was already visible.
            //
            // `register_all` owns the keep-going rule and the WARN for each
            // refusal; this closure is only the registrar it drives. See
            // `global_shortcuts` for the whole story and its tests.
            let shortcut_status = {
                use crate::global_shortcuts::ShortcutId;

                global_shortcuts::register_all(&global_shortcuts::SHORTCUTS, |spec| {
                    let handle_for_shortcuts = handle.clone();
                    global_shortcuts::parse(spec).and_then(|shortcut| {
                        app.global_shortcut()
                            .on_shortcut(shortcut, move |_app, _shortcut, event| {
                                use tauri::Emitter;
                                use tauri_plugin_global_shortcut::ShortcutState;
                                if event.state != ShortcutState::Pressed {
                                    return;
                                }
                                // A focused editor window is mid-IME-composition: any
                                // shortcut's focus, hide/show or event would interrupt the
                                // candidate the user is choosing.
                                if global_shortcuts::composition_blocks_shortcuts(&handle_for_shortcuts) {
                                    return;
                                }
                                match spec.id {
                                    ShortcutId::ToggleSearch => {
                                        let _ = handle_for_shortcuts.emit("toggle-spotlight", ());
                                    }
                                    ShortcutId::ShowMemory => {
                                        if let Some(window) = handle_for_shortcuts.get_webview_window("main") {
                                            if window.is_visible().unwrap_or(false) {
                                                let _ = window.hide();
                                                set_main_window_dock_visibility(&handle_for_shortcuts, false);
                                            } else {
                                                set_main_window_dock_visibility(&handle_for_shortcuts, true);
                                                let _ = window.show();
                                                let _ = window.set_focus();
                                                let _ = handle_for_shortcuts.emit("show-memory", ());
                                            }
                                        }
                                    }
                                    ShortcutId::QuickCapture => {
                                        if let Some(window) =
                                            handle_for_shortcuts.get_webview_window("quick-capture")
                                        {
                                            if window.is_visible().unwrap_or(false) {
                                                // Safe on the main thread: `run_on_main_thread`
                                                // executes synchronously when already there
                                                // (see `schedule_main_window_traffic_lights_alignment`).
                                                let _ = crate::quick_capture::hide_quietly(&window);
                                                crate::quick_capture::notify_closed(
                                                    &handle_for_shortcuts,
                                                );
                                            } else {
                                                crate::quick_capture::set_placement(
                                                    &handle_for_shortcuts,
                                                    crate::quick_capture::QuickCapturePlacement::BottomRight,
                                                );
                                                crate::quick_capture::show_floating(&window);
                                                tauri::async_runtime::spawn({
                                                    let h = handle_for_shortcuts.clone();
                                                    async move {
                                                        let _ = crate::search::position_quick_capture(h).await;
                                                    }
                                                });
                                            }
                                        }
                                    }
                                }
                            })
                            .map_err(|e| e.to_string())
                    })
                })
            };
            // Recorded so a surface can answer "why does Ctrl+K do nothing?".
            // Read it with the `global_shortcut_status` command.
            app.manage(shortcut_status);

            // Tray icon and its handlers are installed by the background
            // visibility handoff once the helper has released its icon.

            // Launch wenlan-server daemon as a sidecar process where no
            // LaunchAgent exists (Windows, Linux). If a daemon is already
            // running on the port, the sidecar exits cleanly. The quit flow
            // stops it (`daemon_start::stop_sidecar`); the shell plugin only
            // kills children spawned from its JS `execute` command.
            //
            // On macOS the first-run install task above decides the owner once
            // it has settled, so nothing is spawned here.
            if !launch_agent_startup {
                if let Err(e) = crate::daemon_start::spawn_daemon_sidecar(app.handle()) {
                    log::error!("[init] {e}");
                }
            }

            // SIGTERM (`kill`, logout, a supervisor) ends the process without any
            // Tauri exit event, so stop the app-owned daemon sidecar explicitly.
            // The daemon-owned Remote Link is left to the daemon lifecycle.
            #[cfg(unix)]
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    use tokio::signal::unix::{signal, SignalKind};
                    // A second SIGTERM, or a stop that hangs, must still end the
                    // process: `kill <pid>` has to mean exit.
                    const SIGTERM_STOP_LIMIT: std::time::Duration =
                        std::time::Duration::from_secs(10);
                    match signal(SignalKind::terminate()) {
                        Ok(mut sigterm) => {
                            sigterm.recv().await;
                            crate::lifecycle::record_exit_reason("SIGTERM");
                            log::warn!("[app] SIGTERM received; stopping the sidecar and exiting");
                            tauri::async_runtime::spawn(async move {
                                sigterm.recv().await;
                                log::warn!(
                                    "[app] second SIGTERM; exiting without waiting for the sidecar"
                                );
                                crate::flush_log_file();
                                std::process::exit(1);
                            });
                            // Three-way, not fire-and-forget: a SIGTERM'd app
                            // that leaves its owned daemon sidecar behind is the
                            // shape the next launch meets as a held port.
                            use crate::daemon_start::SidecarStopOutcome;
                            match tokio::time::timeout(
                                SIGTERM_STOP_LIMIT,
                                crate::daemon_start::stop_sidecar(),
                            )
                            .await
                            {
                                Ok(SidecarStopOutcome::Ended) => {
                                    log::info!("[app] the sidecar daemon ended")
                                }
                                Ok(SidecarStopOutcome::NoSidecar) => {
                                    log::info!("[app] this app owned no sidecar")
                                }
                                Ok(SidecarStopOutcome::StillRunning { reason }) => log::error!(
                                    "[app] the sidecar daemon is STILL RUNNING after SIGTERM teardown ({reason})"
                                ),
                                Ok(SidecarStopOutcome::CouldNotMeasure { reason }) => log::error!(
                                    "[app] could not establish whether the sidecar daemon ended ({reason})"
                                ),
                                Err(_) => log::warn!(
                                    "[app] sidecar stop did not finish within {SIGTERM_STOP_LIMIT:?}; exiting anyway"
                                ),
                            }
                            handle.exit(0);
                        }
                        Err(e) => log::warn!("[app] cannot listen for SIGTERM: {e}"),
                    }
                });
            }

            // Wait for daemon health, then initialize local state + file watcher
            if !daemon_startup_preflight_ok {
                log::warn!(
                    "[init] skipping daemon health/config hydration because server plist preflight failed"
                );
            } else {
                let init_state = state_clone.clone();
                let remote_handle = handle.clone();
                let version_heal_app = handle.clone();
                tauri::async_runtime::spawn(async move {
                // Health check the daemon with exponential backoff
                let client = {
                    let s = init_state.read().await;
                    s.client.clone()
                };
                for i in 0..10u32 {
                    match client.health().await {
                        Ok(health) => {
                            log::info!("[init] Daemon healthy (v{})", health.version);
                            // The daemon binary comes from a separate install
                            // path (LaunchAgent, sidecar, or dev checkout) —
                            // a stale one can hold the port and answer health
                            // while breaking newer API calls. The app heals
                            // this itself (CLI restart for a service-manager
                            // daemon, stop+respawn for its own sidecar) and
                            // reports the outcome on `daemon://version`; the
                            // banner renders only when the heal did not land.
                            if release_part(&health.version)
                                != release_part(env!("CARGO_PKG_VERSION"))
                            {
                                log::warn!(
                                    "[init] Daemon version mismatch: daemon v{}, app v{} at {}; attempting a self-heal restart",
                                    health.version,
                                    env!("CARGO_PKG_VERSION"),
                                    client.base_url()
                                );
                                let report =
                                    crate::daemon_start::heal_version_mismatch(
                                        &version_heal_app,
                                        &client,
                                        &health.version,
                                    )
                                    .await;
                                crate::daemon_start::emit_daemon_version(
                                    &version_heal_app,
                                    &report,
                                );
                            }
                            break;
                        }
                        Err(e) => {
                            if i == 9 {
                                log::error!("[init] Daemon not reachable after retries: {}", e);
                                return;
                            }
                            let delay = std::time::Duration::from_millis(200 * (1 << i));
                            log::warn!(
                                "[init] Daemon not ready (attempt {}): {} — retrying in {:?}",
                                i + 1,
                                e,
                                delay
                            );
                            tokio::time::sleep(delay).await;
                        }
                    }
                }

                // The daemon starts the supervisor from the saved profile.
                // Mirror status changes into the existing Tauri event consumed
                // by the settings UI without restarting a live connection.
                crate::remote_access::recover_interrupted_update(remote_handle.clone());
                crate::remote_access::watch_status(remote_handle);

                // Initialize local state (activities, config, file sources)
                let paths = {
                    let mut state = init_state.write().await;
                    match state.initialize_local() {
                        Ok(paths) => paths,
                        Err(e) => {
                            log::error!("Failed to initialize local state: {}", e);
                            return;
                        }
                    }
                };

                // Set up file watcher for configured paths
                if !paths.is_empty() {
                    let mut watcher_guard = watcher_clone.lock().await;
                    if watcher_guard.is_none() {
                        match indexer::create_file_watcher(init_state.clone()) {
                            Ok(w) => *watcher_guard = Some(w),
                            Err(e) => {
                                log::error!("Failed to create file watcher: {}", e);
                                return;
                            }
                        }
                    }
                    if let Some(w) = watcher_guard.as_mut() {
                        for path in &paths {
                            if let Err(e) = indexer::watch_path(w, path) {
                                log::error!("Failed to watch path {}: {}", path.display(), e);
                            }
                        }
                    }
                    drop(watcher_guard);
                }

                // Run initial sync
                if let Err(e) = indexer::sync_source("local_files", &init_state).await {
                    log::error!("Startup sync failed: {}", e);
                }

                });
            }

            // Check for updates on startup; prompt user if one is available
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                crate::updater::check_and_prompt(handle).await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            search::search,
            search::get_index_status,
            search::add_watch_path,
            search::remove_watch_path,
            search::reindex,
            search::connect_source,
            search::disconnect_source,
            search::sync_source,
            search::list_sources,
            search::add_source,
            search::remove_source,
            search::get_zotero_disconnect_preview,
            search::list_registered_sources,
            search::list_zotero_collections,
            search::list_zotero_items,
            search::get_zotero_document,
            search::read_zotero_pdf,
            search::add_zotero_source,
            search::sync_registered_source,
            search::list_unreadable_files,
            search::set_source_follow_changes,
            search::daemon_version,
            problem_report::problem_report,
            search::upload_source_files,
            search::uploads_folder,
            search::delete_uploaded_file,
            search::list_watch_paths,
            search::list_indexed_files,
            search::delete_file_chunks,
            search::delete_by_time_range,
            search::delete_bulk,
            search::open_file,
            search::open_search_result,
            ask_tool::open_tool_with_prompt,
            search::read_source_dir,
            search::detect_obsidian_vaults,
            search::read_text_file,
            search::get_source_annotation,
            search::update_source_annotation,
            search::quick_capture,
            search::ingest_webpage,
            search::fetch_webpage,
            search::distill_review,
            search::redistill_page,
            search::list_new_material,
            search::list_set_aside_material,
            search::release_set_aside_material,
            search::get_api_key,
            search::set_api_key,
            search::get_chunks,
            search::update_chunk,
            search::list_activities,
            search::rebuild_activities,
            search::get_capture_stats,
            search::get_activity,
            search::list_all_tags,
            search::set_document_tags,
            search::patch_document_tag,
            search::delete_tag,
            search::suggest_tags,
            search::dismiss_quick_capture,
            search::position_quick_capture,
            quick_capture::open_quick_capture,
            tray_panel::tray_panel_hide,
            tray_panel::tray_panel_set_height,
            tray_panel::tray_panel_open_main,
            tray_panel::tray_panel_daemon_state,
            search::get_session_snapshots,
            search::get_snapshot_captures,
            search::get_snapshot_captures_with_content,
            search::delete_snapshot,
            search::list_spaces,
            search::get_skills_from_library_enabled,
            search::get_weekly_rules_enabled,
            search::list_space_rules_suggestions,
            search::accept_space_rules,
            search::decline_space_rules,
            search::refresh_skills,
            search::undo_space_rules,
            search::get_rules_delivery,
            search::rules_setup_status,
            search::rules_setup_adopt_preview,
            search::rules_setup_adopt,
            search::rules_setup_undo_bring_in,
            search::rules_setup_use_shared_again_preview,
            search::rules_setup_use_shared_again,
            search::rules_setup_restore,
            search::rules_setup_sync,
            search::rules_setup_skill_updates,
            search::rules_setup_review_list,
            search::rules_setup_personal_overview,
            search::rules_setup_held_skills,
            search::rules_setup_share_skill,
            search::rules_setup_undo_share_skill,
            search::rules_setup_dismiss_share_skill,
            search::rules_setup_apply_personal_plan,
            search::rules_setup_decline_page_merge,
            search::rules_setup_skill_review,
            search::rules_setup_settings_apply,
            search::rules_setup_dismiss_update,
            search::rules_setup_update_plan,
            search::rules_setup_take_update,
            search::rules_setup_undo_update,
            search::rules_applied_undo,
            search::rules_setup_read_held_skill,
            search::rules_setup_review_preview,
            search::rules_setup_review,
            search::get_space_rules,
            search::remove_saved_rule,
            search::list_skill_suggestions,
            search::apply_skill_suggestion,
            search::dismiss_skill_suggestion,
            search::undo_skill_suggestion,
            search::list_skill_borrow_records,
            search::list_working_on,
            search::get_space_brief,
            search::get_space,
            search::create_space,
            search::update_space,
            repo_wiki::get_repo_wiki,
            repo_wiki::suggest_repo_wiki,
            repo_wiki::bind_repo_wiki,
            repo_wiki::unbind_repo_wiki,
            repo_wiki::publish_repo_wiki,
            repo_wiki::dismiss_repo_doc_fix,
            repo_wiki::get_repo_wiki_github,
            repo_wiki::setup_repo_wiki_github,
            search::delete_space,
            search::list_shares,
            search::share_space,
            search::share_page,
            search::team_status,
            search::team_memberships,
            search::team_rename,
            search::team_add_member,
            search::team_update_member,
            search::team_remove_member,
            search::team_set_admin,
            search::team_new_member_key,
            search::team_invite,
            search::team_new_invite_link,
            search::team_approve_member,
            search::team_member_compromised,
            search::team_member_tools,
            search::team_remove_member_tool,
            search::team_host_space,
            search::team_joined_library,
            search::team_joined_page,
            search::team_library_draft,
            search::team_library_spaces,
            search::team_rules_shared,
            search::team_rules_share,
            search::team_rules_unshare,
            search::team_rules_lock,
            search::team_rules_unlock,
            search::team_rules_received,
            search::team_rules_everywhere,
            search::team_rules_proposals,
            search::team_rules_decide,
            search::team_skills_shared,
            search::team_skills_decide,
            search::team_skills_share,
            search::team_skills_unshare,
            search::team_library_sent,
            search::team_library_preview,
            search::team_library_publish,
            search::team_library_create_space,
            search::team_join,
            search::team_start,
            search::team_stop,
            search::team_firewall,
            search::team_firewall_allow,
            search::team_remember_membership,
            search::team_forget_membership,
            search::join_team_space,
            search::stop_sharing_space,
            search::stop_sharing_page,
            search::share_library,
            search::stop_sharing_library,
            search::set_library_main_device,
            search::look_in_shared_folder,
            search::suggest_library_folder,
            search::reveal_shared_folder,
            search::move_space,
            search::confirm_space,
            search::reorder_space,
            search::get_about_you,
            search::save_about_you,
            search::undo_about_you,
            search::get_sidebar_order,
            search::set_sidebar_order,
            search::toggle_space_starred,
            search::set_document_space,
            search::set_traffic_lights_visible,
            // Memory layer commands
            search::store_memory,
            search::import_memories_cmd,
            search::import_batch_status_cmd,
            search::active_import_batches_cmd,
            search::import_chat_export,
            search::list_pending_imports,
            search::list_onboarding_milestones,
            search::acknowledge_onboarding_milestone,
            search::reset_onboarding_milestones,
            search::save_temp_file,
            search::confirm_memory,
            search::set_stability_cmd,
            search::delete_memory,
            search::restore_memory,
            search::create_entity_cmd,
            search::list_entities_cmd,
            search::query_entities_cmd,
            search::archive_entities_cmd,
            search::restore_entities_cmd,
            search::search_entities_cmd,
            search::get_entity_detail_cmd,
            search::get_knowledge_graph_cmd,
            search::update_observation_cmd,
            search::delete_observation_cmd,
            search::delete_entity_cmd,
            search::confirm_entity_cmd,
            search::change_entity_type_cmd,
            search::confirm_observation_cmd,
            search::list_memories_cmd,
            search::get_memory_detail,
            search::get_ai_memory_sources,
            search::get_memory_notes,
            search::get_enrichment_status,
            search::list_memories_by_ids,
            search::get_memory_stats_cmd,
            search::get_home_stats,
            search::update_memory_cmd,
            search::get_version_chain_cmd,
            search::get_memory_revisions,
            search::reclassify_memory_cmd,
            search::add_observation_cmd,
            // Pending revision commands
            search::accept_pending_revision,
            search::dismiss_pending_revision,
            search::get_pending_revision,
            search::list_pending_revisions,
            // Contradiction flag commands
            search::dismiss_contradiction,
            // Profile & agent management commands
            search::get_profile,
            search::update_profile,
            search::list_agents,
            search::get_agent,
            search::update_agent,
            search::delete_agent,
            // Pin/unpin & avatar commands
            search::pin_memory,
            search::unpin_memory,
            search::list_pinned_memories,
            search::set_avatar,
            search::get_avatar_data_url,
            search::remove_avatar,
            // Briefing commands
            search::get_briefing,
            search::get_pending_contradictions,
            // Refinery queue commands
            source_lifecycle::get_source_lifecycle,
            source_lifecycle::set_source_lifecycle,
            source_lifecycle::resolve_source_reference,
            research_disputes::get_research_dispute,
            research_disputes::decide_research_dispute,
            page_export::capture_page_export,
            page_export::list_page_export_versions,
            page_export::get_page_export_bundle,
            research::get_research_rules,
            research::merge_research_tags,
            research::save_research_rules,
            research::list_research_runs,
            research::create_research_run,
            research::get_research_run,
            research::update_research_run,
            research::get_research_classification_decisions,
            research::propose_research_classifications,
            research::accept_research_classification,
            search::list_refinements,
            search::accept_refinement,
            search::reject_refinement,
            // Narrative commands
            search::get_profile_narrative,
            search::regenerate_narrative,
            // Activity feed command
            search::list_agent_activity,
            // Setup wizard commands
            search::get_setup_completed,
            search::set_setup_completed,
            search::get_open_in,
            search::set_open_in,
            search::get_background_ai_enabled,
            search::get_pages_in_chat,
            search::set_pages_in_chat,
            search::get_pages_in_chat_beside_model,
            search::set_pages_in_chat_beside_model,
            search::get_space_folders,
            search::set_space_folders,
            search::set_background_ai_enabled,
            search::set_skills_from_library,
            search::set_weekly_rules,
            search::set_ui_language,
            search::should_show_wizard,
            search::local_setup_completed,
            daemon_start::get_startup_preflight_status,
            search::detect_mcp_clients_cmd,
            search::write_mcp_config,
            search::remove_raw_mcp_entry,
            search::disconnect_client,
            search::remove_legacy_mcp_entry,
            search::get_wenlan_mcp_entry,
            search::install_client_plugin,
            search::install_client_skills,
            skill_registry_commands::skills_search,
            skill_registry_commands::skills_preview,
            skill_registry_commands::skills_install,
            skill_registry_commands::skills_installed,
            skill_registry_commands::skills_set_additions,
            skill_registry_commands::skills_set_scope,
            skill_registry_commands::skills_remove,
            skill_registry_commands::skills_remove_preview,
            skill_registry_commands::skills_refresh,
            skill_registry_commands::skills_scan_local,
            skill_registry_commands::skills_import_local,
            search::register_connected_agent,
            search::wire_state,
            // Remote access commands
            search::toggle_remote_access,
            search::reconnect_remote_access,
            search::get_remote_access_profile,
            search::configure_remote_access,
            search::inspect_remote_pairing,
            search::lookup_remote_pairing,
            search::deny_remote_pairing,
            search::approve_remote_pairing,
            search::renew_remote_access,
            search::take_remote_access_notice,
            search::list_remote_grants,
            search::revoke_remote_grant,
            pairing_link::take_remote_pairing_link,
            open_link::take_open_link,
            search::get_remote_access_status,
            search::test_remote_mcp_connection,
            // Memory nurture commands
            search::get_nurture_cards_cmd,
            search::correct_memory_cmd,
            // Quality gate commands
            repair::repair_validate_manifest,
            repair::repair_lint,
            repair::repair_lint_submit,
            repair::repair_prepare,
            repair::repair_prepare_current,
            repair::repair_prepare_operation,
            repair::repair_prepare_operation_status,
            repair::repair_prepare_operation_cancel,
            repair::repair_recovery,
            repair::repair_resume_runtime,
            repair::repair_operation_status,
            repair::repair_cancel,
            repair::repair_apply,
            repair::repair_verify,
            repair::repair_plan,
            repair::repair_plan_entries,
            // Page commands
            search::get_page,
            search::create_page,
            search::rename_page,
            search::restore_page,
            search::create_page_draft,
            search::knowledge_folders_list,
            search::knowledge_folder_create,
            search::knowledge_folder_rename,
            search::knowledge_folder_delete,
            search::page_move,
            search::page_set_space,
            search::update_page_draft,
            search::publish_page_draft,
            search::discard_page_draft,
            search::get_page_sources,
            search::get_page_links,
            search::get_session_detail,
            search::list_things,
            search::list_thing_night_points,
            search::get_thing,
            search::get_thing_map,
            search::search_conversations,
            search::get_conversation_lines,
            search::get_memory_said,
            search::rename_thing,
            search::hide_thing,
            search::answer_thing_merge,
            search::undo_thing_dream,
            search::undo_thing_tidy,
            search::undo_nights,
            search::get_old_memory_pass,
            search::undo_old_memory_pass,
            search::get_ai_memory_import,
            search::start_ai_memory_import,
            search::stop_ai_memory_import,
            search::undo_ai_memory_tool,
            search::follow_ai_memory_tool,
            search::sort_memory_topics,
            search::tell_ai_memory_import,
            search::answer_thing_map_proposal,
            search::move_session_thing,
            search::get_page_sessions,
            search::get_page_original,
            search::get_page_look,
            search::get_page_look_data,
            search::remove_page_look,
            search::restore_page_look,
            search::report_page_look_error,
            search::set_page_review_required,
            search::get_page_sentences,
            search::accept_sentence_proposal,
            search::reject_sentence_proposal,
            search::revert_page_sentences,
            search::flag_page_sentence,
            search::recheck_page_sentence,
            search::mark_page_basis,
            search::unmark_page_basis,
            search::confirm_page_basis,
            search::get_page_basis_diff,
            search::list_basis_pending,
            search::list_code_basis_pending,
            search::confirm_page_code_basis,
            search::remove_page_code_basis,
            search::get_page_code_basis_lines,
            search::get_page_revisions,
            search::get_page_version,
            search::list_orphan_links,
            search::update_page,
            search::fix_page_range,
            search::fix_page_source,
            search::undo_fix_page_source,
            search::record_page_editor_diagnostic,
            search::archive_page,
            search::delete_page,
            search::list_pages,
            search::search_pages,
            // M5 truth axes: explicit-browse variants (human-initiated wiki browse only)
            search::list_pages_explicit_browse,
            search::get_page_explicit_browse,
            search::get_truth_status,
            search::get_fix_tool,
            telemetry::get_telemetry_status,
            telemetry::set_telemetry_enabled,
            themes::list_themes,
            themes::get_active_theme,
            themes::get_theme,
            themes::create_theme,
            themes::save_theme,
            themes::check_theme_draft,
            themes::set_active_theme,
            themes::active_theme_image,
            themes::import_theme_image,
            themes::theme_image,
            themes::open_themes_folder,
            // Page review (M5 D7). Mints and submits in one backend call so no
            // capability ever crosses into JavaScript.
            page_review::review_page,
            page_review::page_review_supported,
            // Page map commands
            search::get_page_map,
            search::improve_page_map,
            search::create_page_map_node,
            search::patch_page_map_node,
            search::delete_page_map_node,
            search::put_page_map_layout,
            // Community commands (M6 cartography)
            search::list_communities,
            search::list_community_members,
            // Home delta feed commands
            search::list_recent_retrievals,
            search::list_recent_changes,
            search::list_recent_version_changes,
            search::list_recent_memories,
            search::list_unconfirmed_memories,
            search::list_recent_pages,
            search::export_pages_to_obsidian,
            search::export_page_to_obsidian,
            search::export_pages_as_okf,
            search::get_knowledge_path,
            search::get_knowledge_path_info,
            search::set_knowledge_path,
            search::link_obsidian_vault,
            search::list_linked_vaults,
            search::set_linked_vault_ai_edits,
            github::list_folders_on_github,
            github::connect_folder_to_github,
            github::sync_folder_with_github,
            github::github_sign_in,
            github::github_sign_in_start,
            github::github_sign_in_check,
            github::github_sign_out,
            github::library_on_github,
            github::keep_library_on_github,
            github::sync_library_with_github,
            github::wenlan_account,
            github::remove_account_computer,
            github::sign_in_to_account,
            github::delete_account,
            search::get_note_ai_changes,
            search::set_note_ai_changes,
            search::list_note_proposals,
            search::get_note_proposal,
            search::accept_note_proposal,
            search::dismiss_note_proposal,
            search::count_knowledge_files,
            page_attachments::page_attachments_dir,
            page_attachments::attach_file_to_page,
            page_attachments::attach_bytes_to_page,
            page_attachments::attach_image_url_to_page,
            page_attachments::resolve_page_embed,
            page_attachments::list_page_files,
            page_attachments::settle_page_file,
            page_attachments::find_page_file,
            page_attachments::show_page_file,
            // Decision log commands
            search::list_decisions_cmd,
            search::list_decision_domains_cmd,
            // Model choice + system info commands
            search::get_model_choice,
            search::set_model_choice,
            search::get_resolved_routing,
            search::set_source_pin,
            search::get_system_info,
            // External LLM provider commands
            search::get_external_llm,
            search::set_external_llm,
            search::test_external_llm,
            search::list_external_models,
            search::get_external_llm_key_configured,
            // On-device model commands
            search::get_on_device_model,
            search::download_on_device_model,
            search::on_device_model_download_bytes,
            // Lifecycle commands
            search::is_run_at_login_enabled,
            search::set_run_at_login,
            search::quit_wenlan_full,
            acknowledge_guarded_quit_request,
            cancel_guarded_quit_request,
            tray_panel_quit,
            daemon_start::start_daemon_sidecar,
            daemon_start::daemon_version_status,
            daemon_start::restart_daemon,
            daemon_start::restart_daemon_to_move_pages,
            // Which global hotkeys this session actually holds
            global_shortcuts::global_shortcut_status,
            global_shortcuts::set_editor_composing,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| match event {
            tauri::RunEvent::ExitRequested {
                code: None,
                api,
                ..
            } if !lifecycle::is_quitting() => {
                match request_full_quit(app) {
                    Ok(()) => api.prevent_exit(),
                    Err(e) => {
                        log::error!("[app] failed to request guarded quit: {e}");
                        api.prevent_exit();
                        force_full_quit(app.clone());
                    }
                }
            }
            // Orderly exits end here: tray Quit, AppKit `terminate:` (logout,
            // an installer's quit), SIGTERM, the macOS update handover. Paths
            // that end the process directly (`app.restart()`, a second
            // SIGTERM) write their own line before exiting.
            tauri::RunEvent::Exit => {
                lifecycle::log_process_exit();
                flush_log_file();
            }
            tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::Destroyed,
                ..
            } => {
                use tauri::Manager;
                app.state::<global_shortcuts::EditorCompositionGuard>()
                    .clear_window(&label);
                if label == "main"
                    && !lifecycle::is_quitting()
                    && with_guarded_quit(GuardedQuitCoordinator::force_if_in_flight)
                {
                    log::warn!("[app] main window was destroyed during guarded quit; forcing shutdown");
                    force_full_quit(app.clone());
                }
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen {
                has_visible_windows,
                ..
            } => {
                    use tauri::Emitter;
                    use tauri::Manager;
                    if let Some(window) = app.get_webview_window("main") {
                        if !has_visible_windows {
                            let _ = app.emit("show-memory", ());
                        }
                        set_main_window_dock_visibility(app, true);
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
            }
            _ => {}
        });
}

#[cfg(test)]
mod platform_tests {
    use super::*;

    #[test]
    fn launch_agent_startup_is_macos_only() {
        assert_eq!(launch_agent_startup_enabled(), cfg!(target_os = "macos"));
    }

    // The tray carries one Quit. Two ("Quit Wenlan" and "Quit and stop
    // background service") differed only in whether Wenlan came back at next
    // login, which nobody could tell apart. The builder and the menu-event
    // handler both use these ids, so pinning the set here pins the contract.
    #[test]
    fn tray_menu_carries_one_quit() {
        let mut sorted = tray_menu_ids::ALL;
        sorted.sort_unstable();
        for pair in sorted.windows(2) {
            assert_ne!(
                pair[0], pair[1],
                "tray menu ids must be unique, or menu events misroute"
            );
        }
        assert_eq!(
            tray_menu_ids::ALL,
            [tray_menu_ids::SHOW, tray_menu_ids::QUIT]
        );
    }

    #[test]
    fn unacknowledged_guarded_quit_expires_to_a_forced_shutdown() {
        let mut guard = GuardedQuitCoordinator::new();

        let request = guard.request();
        assert_eq!(
            request,
            GuardedQuitAction::RequestFrontendGuard {
                request_id: 1,
                delivery_id: 1,
            }
        );
        assert_eq!(guard.request(), GuardedQuitAction::AwaitFrontendGuard);
        assert!(guard.expire_unacknowledged(1, 1));
        assert_eq!(guard.request(), GuardedQuitAction::AwaitFrontendGuard);
    }

    #[test]
    fn acknowledged_guarded_quit_uses_a_liveness_probe_before_forcing() {
        let mut guard = GuardedQuitCoordinator::new();

        assert_eq!(
            guard.request(),
            GuardedQuitAction::RequestFrontendGuard {
                request_id: 1,
                delivery_id: 1,
            }
        );
        assert!(guard.acknowledge(1, 1));
        assert!(!guard.expire_unacknowledged(1, 1));
        assert_eq!(
            guard.request(),
            GuardedQuitAction::RequestFrontendGuard {
                request_id: 1,
                delivery_id: 2,
            }
        );
        assert_eq!(guard.request(), GuardedQuitAction::AwaitFrontendGuard);
        assert!(guard.acknowledge(1, 2));
        assert!(!guard.expire_unacknowledged(1, 2));

        assert!(guard.cancel(1, 2));
        assert_eq!(
            guard.request(),
            GuardedQuitAction::RequestFrontendGuard {
                request_id: 2,
                delivery_id: 1,
            }
        );
    }

    #[test]
    fn lost_liveness_probe_expires_an_acknowledged_guarded_quit() {
        let mut guard = GuardedQuitCoordinator::new();

        assert!(matches!(
            guard.request(),
            GuardedQuitAction::RequestFrontendGuard {
                request_id: 1,
                delivery_id: 1,
            }
        ));
        assert!(guard.acknowledge(1, 1));
        assert!(matches!(
            guard.request(),
            GuardedQuitAction::RequestFrontendGuard {
                request_id: 1,
                delivery_id: 2,
            }
        ));
        assert!(guard.expire_unacknowledged(1, 2));
    }

    #[test]
    fn stale_guarded_quit_messages_cannot_mutate_a_later_request() {
        let mut guard = GuardedQuitCoordinator::new();

        assert_eq!(
            guard.request(),
            GuardedQuitAction::RequestFrontendGuard {
                request_id: 1,
                delivery_id: 1,
            }
        );
        assert!(guard.acknowledge(1, 1));
        assert!(guard.cancel(1, 1));
        assert_eq!(
            guard.request(),
            GuardedQuitAction::RequestFrontendGuard {
                request_id: 2,
                delivery_id: 1,
            }
        );

        assert!(!guard.acknowledge(1, 1));
        assert!(!guard.cancel(1, 1));
        assert!(!guard.expire_unacknowledged(1, 1));
        assert!(guard.acknowledge(2, 1));
    }

    #[test]
    fn cancel_ignores_a_superseded_delivery_of_the_same_request() {
        let mut guard = GuardedQuitCoordinator::new();

        assert!(matches!(
            guard.request(),
            GuardedQuitAction::RequestFrontendGuard {
                request_id: 1,
                delivery_id: 1,
            }
        ));
        assert!(guard.acknowledge(1, 1));
        assert!(matches!(
            guard.request(),
            GuardedQuitAction::RequestFrontendGuard {
                request_id: 1,
                delivery_id: 2,
            }
        ));
        assert!(guard.acknowledge(1, 2));

        // Delivery 1 is superseded; its late cancel must not tear down delivery 2.
        assert!(!guard.cancel(1, 1));
        assert!(guard.cancel(1, 2));
    }

    /// Three presses: refuse, refuse, out. Without this the user has no keyboard
    /// way past an editor that always reports a failed save.
    #[test]
    fn a_third_press_after_two_refusals_forces_the_quit() {
        let mut guard = GuardedQuitCoordinator::new();
        let start = std::time::Instant::now();

        for expected_request_id in 1..=2 {
            assert_eq!(
                guard.request_at(start),
                GuardedQuitAction::RequestFrontendGuard {
                    request_id: expected_request_id,
                    delivery_id: 1,
                }
            );
            assert!(guard.acknowledge(expected_request_id, 1));
            assert!(guard.cancel_at(expected_request_id, 1, start));
        }

        assert_eq!(guard.request_at(start), GuardedQuitAction::Force);
        // Forcing is terminal: the shutdown is already spawned.
        assert_eq!(
            guard.request_at(start),
            GuardedQuitAction::AwaitFrontendGuard
        );
    }

    #[test]
    fn refusals_that_have_aged_out_do_not_force_a_later_quit() {
        let mut guard = GuardedQuitCoordinator::new();
        let start = std::time::Instant::now();

        for expected_request_id in 1..=2 {
            assert!(matches!(
                guard.request_at(start),
                GuardedQuitAction::RequestFrontendGuard { .. }
            ));
            assert!(guard.acknowledge(expected_request_id, 1));
            assert!(guard.cancel_at(expected_request_id, 1, start));
        }

        let later = start + GUARDED_QUIT_REFUSAL_WINDOW + std::time::Duration::from_secs(1);
        assert_eq!(
            guard.request_at(later),
            GuardedQuitAction::RequestFrontendGuard {
                request_id: 3,
                delivery_id: 1,
            }
        );
    }

    #[test]
    fn a_quit_the_frontend_never_refuses_does_not_escalate() {
        let mut guard = GuardedQuitCoordinator::new();
        let start = std::time::Instant::now();

        // One refusal, then two quits the frontend accepts. Acceptance leaves no
        // refusal behind, so the tally never reaches the escape hatch.
        assert!(matches!(
            guard.request_at(start),
            GuardedQuitAction::RequestFrontendGuard { .. }
        ));
        assert!(guard.acknowledge(1, 1));
        assert!(guard.cancel_at(1, 1, start));

        for expected_request_id in 2..=3 {
            assert_eq!(
                guard.request_at(start),
                GuardedQuitAction::RequestFrontendGuard {
                    request_id: expected_request_id,
                    delivery_id: 1,
                }
            );
            assert!(guard.acknowledge(expected_request_id, 1));
            // The frontend persisted and is quitting; nothing cancels. A window
            // destroyed mid-quit is the only way back out.
            assert!(guard.force_if_in_flight());
            guard.phase = GuardedQuitPhase::Idle;
        }
    }

    #[test]
    fn an_undeliverable_request_does_not_count_as_a_refusal() {
        let mut guard = GuardedQuitCoordinator::new();
        let start = std::time::Instant::now();

        // Two emit failures in a row: the user never saw a banner, so the next
        // press must still ask rather than force.
        for expected_request_id in 1..=2 {
            assert!(matches!(
                guard.request_at(start),
                GuardedQuitAction::RequestFrontendGuard { .. }
            ));
            assert!(guard.abandon(expected_request_id, 1));
        }

        assert_eq!(
            guard.request_at(start),
            GuardedQuitAction::RequestFrontendGuard {
                request_id: 3,
                delivery_id: 1,
            }
        );
    }

    #[cfg(not(feature = "review-fixtures"))]
    #[test]
    fn daemon_build_metadata_is_not_a_version_mismatch() {
        assert_eq!(release_part("0.17.0+gf240c141"), "0.17.0");
        assert_eq!(release_part("0.17.0"), "0.17.0");
        assert_eq!(release_part(""), "");
        // A prerelease survives, and app-side metadata strips the same way.
        assert_eq!(release_part("0.18.0-rc.1+g1"), "0.18.0-rc.1");
        assert_eq!(
            release_part("0.18.0+app1"),
            release_part("0.18.0+gf240c141")
        );
    }

    #[test]
    fn an_acknowledged_guard_that_never_resolves_is_still_in_flight_for_the_handover_deadline() {
        let mut guard = GuardedQuitCoordinator::new();
        assert!(matches!(
            guard.request(),
            GuardedQuitAction::RequestFrontendGuard { .. }
        ));
        assert!(guard.acknowledge(1, 1));
        assert!(
            guard.force_if_in_flight(),
            "acknowledged but never resolved: the deadline may force"
        );
        assert!(!guard.force_if_in_flight(), "forcing once is enough");

        let mut guard = GuardedQuitCoordinator::new();
        assert!(matches!(
            guard.request(),
            GuardedQuitAction::RequestFrontendGuard { .. }
        ));
        assert!(guard.cancel(1, 1));
        assert!(
            !guard.force_if_in_flight(),
            "a refused quit is not in flight; the deadline leaves it alone"
        );
    }

    #[test]
    fn destroyed_window_forces_only_an_in_flight_guarded_quit() {
        let mut guard = GuardedQuitCoordinator::new();

        assert!(!guard.force_if_in_flight());
        assert!(matches!(
            guard.request(),
            GuardedQuitAction::RequestFrontendGuard { .. }
        ));
        assert!(guard.force_if_in_flight());
        assert!(!guard.force_if_in_flight());
    }

    /// `production_runtime_roots` is unconditional now, so this runs on every
    /// host — a Linux dev run that resolves to `~/.local/share/wenlan` needs
    /// this list to protect it exactly as much as a Windows one does.
    #[test]
    #[cfg(debug_assertions)]
    fn windows_production_roots_include_local_app_data() {
        let fake_home = std::path::PathBuf::from(r"C:\fake-home");
        let fake_local_app_data = std::path::PathBuf::from(r"C:\fake-local-app-data");

        let roots = production_runtime_roots(Some(fake_home), Some(fake_local_app_data.clone()));

        assert!(roots.contains(&fake_local_app_data.join("wenlan")));
        assert!(roots.contains(&fake_local_app_data.join("origin")));
    }

    #[test]
    #[cfg(debug_assertions)]
    fn ux_anywhere_25_a_dev_run_is_never_the_library_folder_itself() {
        let home = tempfile::tempdir().unwrap();
        let library = home.path().join("Wenlan");
        let checkout = library.join("target/dev");
        std::fs::create_dir_all(&checkout).unwrap();
        let [library, checkout] = [library, checkout].map(|dir| dir.canonicalize().unwrap());
        assert!(is_library(home.path(), &[&checkout, &library]));
        assert!(!is_library(home.path(), &[&checkout]));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::test_env::EnvGuard;

    #[test]
    fn traffic_light_delta_targets_the_main_header_centerline() {
        // Review geometry observed a 14px button centred at y=22; the
        // installed geometry observed a 12px button centred at y=30. Both
        // should converge on x=16 and y=MAIN_HEADER_HEIGHT / 2.
        assert_eq!(MAIN_TRAFFIC_LIGHT_CENTER_Y, 26.0);
        assert_eq!(traffic_light_deltas(760.0, 22.0, 731.0, 14.0), (-6.0, -4.0));
        assert_eq!(traffic_light_deltas(720.0, 22.0, 684.0, 12.0), (-6.0, 4.0));
    }

    /// Every variable `validate_debug_runtime_isolation` reads, plus the home
    /// directory the protected production roots hang off.
    #[cfg(debug_assertions)]
    const RUNTIME_ENV_KEYS: &[&str] = &[
        "HOME",
        "WENLAN_PORT",
        "WENLAN_DEV_UI_PORT",
        "WENLAN_DEV_REMOTE_PORT_START",
        "WENLAN_DEV_APP_ID",
        "WENLAN_DEV_TAURI_MCP_SOCKET",
        "WENLAN_DATA_DIR",
        "WENLAN_DEV_STATE_DIR",
    ];

    #[test]
    fn visible_main_window_uses_regular_activation_policy() {
        assert!(matches!(
            activation_policy_for_main_window_visible(true),
            tauri::ActivationPolicy::Regular
        ));
    }

    #[test]
    fn hidden_main_window_stays_regular_activation_policy() {
        assert!(matches!(
            activation_policy_for_main_window_visible(false),
            tauri::ActivationPolicy::Regular
        ));
    }

    #[test]
    fn info_plist_does_not_make_main_app_an_agent() {
        let info_plist = include_str!("../Info.plist");

        assert!(!info_plist.contains("<key>LSUIElement</key>\n    <true/>"));
    }

    #[test]
    #[serial_test::serial]
    fn app_log_identity_uses_wenlan() {
        let _env = EnvGuard::capture(&["WENLAN_DEV_STATE_DIR"]);
        std::env::remove_var("WENLAN_DEV_STATE_DIR");

        assert!(app_log_dir().ends_with("Library/Logs/com.wenlan.desktop"));
        assert_eq!(app_log_file_name(), "wenlan.log");
    }

    #[test]
    #[cfg(debug_assertions)]
    #[serial_test::serial]
    fn dev_app_log_is_scoped_to_the_worktree_state() {
        let _env = EnvGuard::capture(&["WENLAN_DEV_STATE_DIR"]);
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("WENLAN_DEV_STATE_DIR", tmp.path());

        assert_eq!(app_log_dir(), tmp.path().join("logs"));
    }

    #[test]
    #[cfg(debug_assertions)]
    fn dev_tauri_mcp_socket_accepts_a_worktree_override() {
        assert_eq!(
            resolve_tauri_mcp_socket_path(Some(std::ffi::OsStr::new(
                "/tmp/worktree/tauri-mcp.sock"
            ))),
            std::path::PathBuf::from("/tmp/worktree/tauri-mcp.sock")
        );
        assert_eq!(
            resolve_tauri_mcp_socket_path(None),
            std::path::PathBuf::from("/tmp/tauri-mcp.sock")
        );
    }

    #[test]
    #[cfg(debug_assertions)]
    #[serial_test::serial]
    fn debug_app_fails_closed_without_an_isolated_runtime_identity() {
        let _env = EnvGuard::capture(RUNTIME_ENV_KEYS);
        for key in RUNTIME_ENV_KEYS.iter().filter(|key| **key != "HOME") {
            std::env::remove_var(key);
        }

        assert_eq!(
            validate_debug_runtime_isolation(),
            Err("WENLAN_PORT is required".to_string())
        );
    }

    #[test]
    #[cfg(debug_assertions)]
    #[serial_test::serial]
    fn debug_app_accepts_a_complete_worktree_scoped_runtime_identity() {
        let _env = EnvGuard::capture(RUNTIME_ENV_KEYS);
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        let data = state.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::env::set_var("WENLAN_PORT", "17777");
        std::env::set_var("WENLAN_DEV_UI_PORT", "18777");
        std::env::set_var("WENLAN_DEV_REMOTE_PORT_START", "22000");
        std::env::set_var("WENLAN_DEV_APP_ID", "com.wenlan.desktop.dev.123");
        std::env::set_var("WENLAN_DEV_TAURI_MCP_SOCKET", state.join("tauri-mcp.sock"));
        std::env::set_var("WENLAN_DATA_DIR", &data);
        std::env::set_var("WENLAN_DEV_STATE_DIR", &state);

        assert_eq!(validate_debug_runtime_isolation(), Ok(()));
    }

    #[test]
    #[cfg(debug_assertions)]
    #[serial_test::serial]
    fn debug_app_rejects_complete_but_production_touching_runtime_identities() {
        // Each case starts from an identity the guard accepts and changes one
        // field, so only the rule the case names can reject it, and each
        // assertion pins that rule's own message. Bare `is_err()` on a
        // multi-field mutation proves nothing here: the data-dir containment
        // rule runs ahead of most others and fires first or not depending on
        // where this machine puts TMPDIR.
        let _env = EnvGuard::capture(RUNTIME_ENV_KEYS);
        let tmp = tempfile::tempdir().unwrap();
        let fake_home = tmp.path().join("home");
        let state = fake_home.join("state");
        let data = state.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::env::set_var("HOME", &fake_home);

        let set_valid_identity = || {
            std::env::set_var("WENLAN_PORT", "17777");
            std::env::set_var("WENLAN_DEV_UI_PORT", "18777");
            std::env::set_var("WENLAN_DEV_REMOTE_PORT_START", "22000");
            std::env::set_var("WENLAN_DEV_APP_ID", "com.wenlan.desktop.dev.123");
            std::env::set_var("WENLAN_DEV_STATE_DIR", &state);
            std::env::set_var("WENLAN_DATA_DIR", &data);
            std::env::set_var("WENLAN_DEV_TAURI_MCP_SOCKET", state.join("tauri-mcp.sock"));
        };

        set_valid_identity();
        assert_eq!(
            validate_debug_runtime_isolation(),
            Ok(()),
            "the baseline identity must pass, or every case below proves nothing"
        );

        for (key, value, expected) in [
            (
                "WENLAN_PORT",
                "7878",
                "WENLAN_PORT must not use the production port 7878",
            ),
            (
                "WENLAN_DEV_UI_PORT",
                "1420",
                "WENLAN_DEV_UI_PORT must not use the production port 1420",
            ),
            (
                "WENLAN_DEV_REMOTE_PORT_START",
                "65533",
                "WENLAN_DEV_REMOTE_PORT_START must leave room for a four-port range",
            ),
            (
                "WENLAN_DEV_REMOTE_PORT_START",
                "18080",
                "WENLAN_DEV_REMOTE_PORT_START must not overlap production ports 18080-18083",
            ),
            (
                "WENLAN_DEV_APP_ID",
                "com.wenlan.desktop",
                "WENLAN_DEV_APP_ID must use the isolated dev namespace",
            ),
        ] {
            set_valid_identity();
            std::env::set_var(key, value);
            assert_eq!(
                validate_debug_runtime_isolation(),
                Err(expected.to_string()),
                "{key}={value} must be rejected by its own rule"
            );
        }

        set_valid_identity();
        std::env::set_var("WENLAN_DATA_DIR", tmp.path());
        assert_eq!(
            validate_debug_runtime_isolation(),
            Err("WENLAN_DATA_DIR must be contained by WENLAN_DEV_STATE_DIR".to_string())
        );

        set_valid_identity();
        std::env::set_var("WENLAN_DEV_TAURI_MCP_SOCKET", fake_home.join("dev.sock"));
        assert_eq!(
            validate_debug_runtime_isolation(),
            Err(
                "WENLAN_DEV_TAURI_MCP_SOCKET must be contained by WENLAN_DEV_STATE_DIR".to_string()
            )
        );

        // The production socket lives directly in /tmp and the socket must sit
        // inside the state dir, so /tmp is the only anchor from which this rule
        // is reachable without tripping containment first.
        set_valid_identity();
        std::env::set_var("WENLAN_DEV_STATE_DIR", "/tmp");
        std::env::set_var("WENLAN_DATA_DIR", "/tmp");
        std::env::set_var("WENLAN_DEV_TAURI_MCP_SOCKET", "/tmp/tauri-mcp.sock");
        assert_eq!(
            validate_debug_runtime_isolation(),
            Err("WENLAN_DEV_TAURI_MCP_SOCKET must not use the production socket".to_string())
        );

        // Driven off the same list the guard itself consults, so a root added
        // to one cannot go unchecked by the other.
        for root in production_runtime_roots(Some(fake_home.clone()), None) {
            std::fs::create_dir_all(&root).unwrap();
            set_valid_identity();
            std::env::set_var("WENLAN_DEV_STATE_DIR", &fake_home);
            std::env::set_var("WENLAN_DATA_DIR", &root);
            std::env::set_var("WENLAN_DEV_TAURI_MCP_SOCKET", fake_home.join("dev.sock"));
            assert_eq!(
                validate_debug_runtime_isolation(),
                Err("WENLAN_DEV_STATE_DIR must not use a production runtime root".to_string()),
                "a data dir inside {} must be rejected",
                root.display()
            );
        }
    }

    #[test]
    fn startup_reveal_fallback_is_short_but_not_immediate() {
        let delay = startup_reveal_fallback_delay();

        assert!(delay >= std::time::Duration::from_millis(500));
        assert!(delay <= std::time::Duration::from_secs(2));
    }

    #[test]
    fn startup_fallback_only_reveals_when_ready_or_visibility_is_missing() {
        assert!(!startup_reveal_fallback_needed(true, true));
        assert!(startup_reveal_fallback_needed(false, true));
        assert!(startup_reveal_fallback_needed(true, false));
        assert!(startup_reveal_fallback_needed(false, false));
    }
}

/// Windows-only identity checks. They never run on the macOS dev host, so the
/// platform-shaped half of the log path and of the production-root list is
/// proved by CI on Windows rather than by inspection here.
#[cfg(all(test, target_os = "windows"))]
mod windows_tests {
    use super::*;

    #[test]
    #[serial_test::serial]
    fn app_log_identity_uses_windows_local_app_data() {
        let previous = std::env::var_os("WENLAN_DEV_STATE_DIR");
        std::env::remove_var("WENLAN_DEV_STATE_DIR");

        assert!(app_log_dir().ends_with("wenlan/logs"));
        assert_eq!(app_log_file_name(), "wenlan.log");

        match previous {
            Some(value) => std::env::set_var("WENLAN_DEV_STATE_DIR", value),
            None => std::env::remove_var("WENLAN_DEV_STATE_DIR"),
        }
    }
}
