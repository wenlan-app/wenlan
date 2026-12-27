// SPDX-License-Identifier: Apache-2.0
use std::{
    path::Path,
    time::{Duration, Instant},
};

use serde::Deserialize;
use tao::{
    dpi::{PhysicalPosition, PhysicalSize},
    event_loop::{EventLoopProxy, EventLoopWindowTarget},
    window::{Window, WindowBuilder},
};
use wry::{PageLoadEvent, WebContext, WebView, WebViewBuilder};

use crate::gui::Message;

pub const WIDTH: f64 = 320.0;
pub const INITIAL_HEIGHT: f64 = 360.0;
pub const MIN_HEIGHT: f64 = 80.0;
pub const MAX_HEIGHT: f64 = 560.0;
const GAP: f64 = 6.0;
const EDGE: f64 = 8.0;
const REOPEN_GUARD: Duration = Duration::from_millis(350);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Target {
    Home,
    Page {
        #[serde(rename = "pageId")]
        page_id: String,
    },
    Review,
    Search,
    Memories,
    Activity,
}

#[derive(Debug, PartialEq)]
pub enum Ipc {
    Open(Option<Target>),
    Height(f64),
    Ready,
    Hide,
    Quit,
    Capture,
    Restart,
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
enum IpcMessage {
    Open { target: Option<Target> },
    Height { height: f64 },
    Ready,
    Hide,
    Quit,
    Capture,
    Restart,
}

pub fn parse_ipc(body: &str) -> Option<Ipc> {
    match serde_json::from_str::<IpcMessage>(body).ok()? {
        IpcMessage::Open { target } => {
            let target = match target {
                Some(Target::Page { page_id }) if !valid_page_id(&page_id) => None,
                target => target,
            };
            Some(Ipc::Open(target))
        }
        IpcMessage::Height { height } if height.is_finite() => {
            Some(Ipc::Height(height.clamp(MIN_HEIGHT, MAX_HEIGHT)))
        }
        IpcMessage::Height { .. } => None,
        IpcMessage::Ready => Some(Ipc::Ready),
        IpcMessage::Hide => Some(Ipc::Hide),
        IpcMessage::Quit => Some(Ipc::Quit),
        IpcMessage::Capture => Some(Ipc::Capture),
        IpcMessage::Restart => Some(Ipc::Restart),
    }
}

fn same_origin(url: &str, origin: &str) -> bool {
    url == origin.trim_end_matches('/') || url.starts_with(origin)
}

pub fn valid_page_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Port of `app/src/tray_panel.rs::panel_origin`; all coordinates are physical.
pub fn panel_origin(icon: Rect, area: Rect, w: f64, h: f64, gap: f64, edge: f64) -> (f64, f64) {
    let min_x = area.x + edge;
    let max_x = (area.x + area.w - w - edge).max(min_x);
    let x = (icon.x + icon.w / 2.0 - w / 2.0).clamp(min_x, max_x);
    let opens_below = icon.y + icon.h / 2.0 < area.y + area.h / 2.0;
    let y = if opens_below {
        icon.y + icon.h + gap
    } else {
        icon.y - gap - h
    };
    let min_y = area.y;
    let max_y = (area.y + area.h - h - edge).max(min_y);
    (x, y.clamp(min_y, max_y))
}

pub struct TrayPanel {
    pub window: Window,
    webview: WebView,
    _web_context: WebContext,
    host: String,
    anchor: Option<Rect>,
    height: f64,
    hidden_on_blur_at: Option<Instant>,
    last_health: Option<bool>,
    page_ready: bool,
    frontend_ready: bool,
    opened_pending: bool,
}

impl TrayPanel {
    pub fn new(
        target: &EventLoopWindowTarget<Message>,
        proxy: EventLoopProxy<Message>,
        root: &Path,
        host: &str,
        initially_healthy: bool,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let builder = WindowBuilder::new()
            .with_title("Wenlan")
            .with_decorations(false)
            .with_resizable(false)
            .with_always_on_top(true)
            .with_transparent(true)
            .with_visible(false)
            .with_inner_size(PhysicalSize::new(WIDTH as u32, INITIAL_HEIGHT as u32));
        #[cfg(target_os = "windows")]
        let builder = {
            use tao::platform::windows::WindowBuilderExtWindows;
            builder.with_skip_taskbar(true)
        };
        let window = builder.build(target)?;
        let ipc_proxy = proxy.clone();
        let load_proxy = proxy.clone();
        let origin = format!("{}/", host.trim_end_matches('/'));
        let ipc_origin = origin.clone();
        let data_dir = root.join("tray-webview");
        std::fs::create_dir_all(&data_dir)?;
        let mut web_context = WebContext::new(Some(data_dir));
        let webview = WebViewBuilder::new_with_web_context(&mut web_context)
            .with_url(format!("{}/#tray-panel", host.trim_end_matches('/')))
            // The panel only ever shows the daemon's own page; it never
            // navigates elsewhere, so no other site can reach the IPC bridge.
            .with_navigation_handler(move |url| same_origin(&url, &origin))
            .with_transparent(true)
            .with_background_color((0, 0, 0, 0))
            .with_ipc_handler(move |request| {
                // Only the daemon's own page may talk to the helper.
                if same_origin(&request.uri().to_string(), &ipc_origin) {
                    let _ = ipc_proxy.send_event(Message::Panel(request.body().clone()));
                }
            })
            .with_on_page_load_handler(move |event, _url| {
                if matches!(event, PageLoadEvent::Finished) {
                    let _ = load_proxy.send_event(Message::PanelReady);
                }
            })
            .build(&window)?;
        Ok(Self {
            window,
            webview,
            _web_context: web_context,
            host: host.trim_end_matches('/').to_owned(),
            anchor: None,
            height: INITIAL_HEIGHT,
            hidden_on_blur_at: None,
            last_health: Some(initially_healthy),
            page_ready: false,
            frontend_ready: false,
            opened_pending: false,
        })
    }

    pub fn show(&mut self, icon: Option<Rect>, target: &EventLoopWindowTarget<Message>) {
        self.show_with_focus(icon, target, true);
    }

    /// Shows the panel without taking focus from the app in front. Only the
    /// automated test hook uses this, so a check never steals the keyboard.
    pub fn show_without_focus(&mut self, target: &EventLoopWindowTarget<Message>) {
        self.show_with_focus(None, target, false);
    }

    fn show_with_focus(
        &mut self,
        icon: Option<Rect>,
        target: &EventLoopWindowTarget<Message>,
        focus: bool,
    ) {
        if let Some(icon) = icon {
            self.anchor = Some(icon);
        }
        self.place(target);
        self.window.set_visible(true);
        if focus {
            self.window.set_focus();
        }
        if self.page_ready && self.frontend_ready {
            self.opened_pending = false;
            self.emit("tray-panel-opened", None);
        } else {
            self.opened_pending = true;
        }
    }

    fn place(&self, target: &EventLoopWindowTarget<Message>) {
        let Some(monitor) = self.monitor_for_anchor(target) else {
            return;
        };
        let scale = monitor.scale_factor();
        let area = work_area(&monitor);
        let icon = self.anchor.unwrap_or(Rect {
            x: area.x + area.w - EDGE * scale,
            y: area.y,
            w: 0.0,
            h: 24.0 * scale,
        });
        let width = WIDTH * scale;
        let height = self.height * scale;
        let (x, y) = panel_origin(icon, area, width, height, GAP * scale, EDGE * scale);
        self.window.set_inner_size(PhysicalSize::new(
            width.round() as u32,
            height.round() as u32,
        ));
        self.window
            .set_outer_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
    }

    fn monitor_for_anchor(
        &self,
        target: &EventLoopWindowTarget<Message>,
    ) -> Option<tao::monitor::MonitorHandle> {
        let Some(anchor) = self.anchor else {
            return target.primary_monitor();
        };
        target
            .monitor_from_point(anchor.x + anchor.w / 2.0, anchor.y + anchor.h / 2.0)
            .or_else(|| target.primary_monitor())
    }

    pub fn toggle(&mut self, icon: Option<Rect>, target: &EventLoopWindowTarget<Message>) {
        if self.window.is_visible() {
            self.hide();
            return;
        }
        if let Some(icon) = icon {
            self.anchor = Some(icon);
        }
        if self
            .hidden_on_blur_at
            .take()
            .is_some_and(|at| at.elapsed() < REOPEN_GUARD)
        {
            return;
        }
        self.show(None, target);
    }

    pub fn hide(&mut self) {
        self.window.set_visible(false);
    }

    pub fn focus_lost(&mut self) {
        if self.window.is_visible() {
            self.hidden_on_blur_at = Some(Instant::now());
            self.hide();
        }
    }

    pub fn update_health(&mut self, healthy: bool) {
        if self.last_health == Some(healthy) {
            return;
        }
        if healthy && self.last_health == Some(false) {
            self.page_ready = false;
            self.frontend_ready = false;
            self.opened_pending = self.window.is_visible();
            let _ = self.webview.load_url(&format!("{}/#tray-panel", self.host));
        }
        self.last_health = Some(healthy);
        self.emit("tray-state-changed", Some(if healthy { 1 } else { 2 }));
    }

    pub fn set_height(&mut self, height: f64, target: &EventLoopWindowTarget<Message>) {
        if !height.is_finite() {
            return;
        }
        self.height = height.clamp(MIN_HEIGHT, MAX_HEIGHT);
        if self.window.is_visible() {
            self.place(target);
        }
    }

    pub fn page_loaded(&mut self) {
        self.page_ready = true;
        self.emit_opened_if_ready();
    }

    pub fn frontend_ready(&mut self) {
        self.frontend_ready = true;
        if let Some(healthy) = self.last_health {
            self.emit("tray-state-changed", Some(if healthy { 1 } else { 2 }));
        }
        self.emit_opened_if_ready();
    }

    fn emit_opened_if_ready(&mut self) {
        if self.page_ready && self.frontend_ready && self.opened_pending && self.window.is_visible()
        {
            self.opened_pending = false;
            self.emit("tray-panel-opened", None);
        }
    }

    fn emit(&self, event: &str, payload: Option<u8>) {
        let script = match payload {
            Some(payload) => format!(
                "window.__TAURI_PREVIEW_EMIT__?.({}, {});",
                serde_json::to_string(event).unwrap(),
                payload
            ),
            None => format!(
                "window.__TAURI_PREVIEW_EMIT__?.({});",
                serde_json::to_string(event).unwrap()
            ),
        };
        let _ = self.webview.evaluate_script(&script);
    }
}

#[cfg(target_os = "macos")]
fn work_area(monitor: &tao::monitor::MonitorHandle) -> Rect {
    use objc2_app_kit::NSScreen;
    use tao::{
        dpi::{LogicalPosition, LogicalSize},
        platform::macos::MonitorHandleExtMacOS,
    };

    let full = monitor.position();
    let full_size = monitor.size();
    let scale = monitor.scale_factor();
    let Some(raw_screen) = monitor.ns_screen() else {
        return Rect {
            x: full.x as f64,
            y: full.y as f64,
            w: full_size.width as f64,
            h: full_size.height as f64,
        };
    };
    let screen: &NSScreen = unsafe { &*raw_screen.cast() };
    let frame = screen.frame();
    let visible = screen.visibleFrame();
    let mut position = full.to_logical::<f64>(scale);
    position.x += visible.origin.x - frame.origin.x;
    position.y += frame.origin.y + frame.size.height - visible.origin.y - visible.size.height;
    let physical_position = LogicalPosition::new(position.x, position.y).to_physical::<i32>(scale);
    let physical_size =
        LogicalSize::new(visible.size.width, visible.size.height).to_physical::<u32>(scale);
    Rect {
        x: physical_position.x as f64,
        y: physical_position.y as f64,
        w: physical_size.width as f64,
        h: physical_size.height as f64,
    }
}

#[cfg(target_os = "windows")]
fn work_area(monitor: &tao::monitor::MonitorHandle) -> Rect {
    use tao::{
        dpi::{PhysicalPosition, PhysicalSize},
        platform::windows::MonitorHandleExtWindows,
    };
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};

    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let ok = unsafe { GetMonitorInfoW(HMONITOR(monitor.hmonitor() as _), &mut info) }.as_bool();
    let (position, size) = if ok {
        (
            PhysicalPosition::new(info.rcWork.left, info.rcWork.top),
            PhysicalSize::new(
                (info.rcWork.right - info.rcWork.left) as u32,
                (info.rcWork.bottom - info.rcWork.top) as u32,
            ),
        )
    } else {
        (monitor.position(), monitor.size())
    };
    Rect {
        x: position.x as f64,
        y: position.y as f64,
        w: size.width as f64,
        h: size.height as f64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_placement_matches_tray_anchor_math() {
        let area = Rect {
            x: 0.0,
            y: 50.0,
            w: 3024.0,
            h: 1914.0,
        };
        let icon = Rect {
            x: 2400.0,
            y: 0.0,
            w: 44.0,
            h: 48.0,
        };
        assert_eq!(
            panel_origin(icon, area, 640.0, 720.0, 12.0, 16.0),
            (2102.0, 60.0)
        );
    }

    #[test]
    fn panel_stays_inside_right_edge_and_opens_above_bottom_taskbar() {
        let area = Rect {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1040.0,
        };
        let right_icon = Rect {
            x: 1890.0,
            y: 0.0,
            w: 30.0,
            h: 48.0,
        };
        assert_eq!(
            panel_origin(right_icon, area, 320.0, 360.0, 6.0, 8.0).0,
            1592.0
        );
        let taskbar_icon = Rect {
            x: 1700.0,
            y: 1048.0,
            w: 24.0,
            h: 24.0,
        };
        assert_eq!(
            panel_origin(taskbar_icon, area, 320.0, 360.0, 6.0, 8.0).1,
            672.0
        );
    }

    #[test]
    fn ipc_accepts_only_bounded_ascii_page_ids_and_clamps_height() {
        assert_eq!(parse_ipc(r#"{"cmd":"ready"}"#), Some(Ipc::Ready));
        assert_eq!(parse_ipc(r#"{"cmd":"restart"}"#), Some(Ipc::Restart));
        assert_eq!(
            parse_ipc(r#"{"cmd":"open","target":{"kind":"page","pageId":"abc-1.x_y"}}"#),
            Some(Ipc::Open(Some(Target::Page {
                page_id: "abc-1.x_y".into()
            })))
        );
        assert_eq!(
            parse_ipc(r#"{"cmd":"open","target":{"kind":"page","pageId":"a/b"}}"#),
            Some(Ipc::Open(None))
        );
        assert_eq!(
            parse_ipc(&format!(
                r#"{{"cmd":"open","target":{{"kind":"page","pageId":"{}"}}}}"#,
                "a".repeat(129)
            )),
            Some(Ipc::Open(None))
        );
        assert_eq!(
            parse_ipc(r#"{"cmd":"height","height":900}"#),
            Some(Ipc::Height(MAX_HEIGHT))
        );
        assert_eq!(
            parse_ipc(r#"{"cmd":"height","height":-1}"#),
            Some(Ipc::Height(MIN_HEIGHT))
        );
    }

    #[test]
    fn navigation_stays_on_the_daemon_origin() {
        let origin = "http://127.0.0.1:7878/";
        assert!(same_origin("http://127.0.0.1:7878/#tray-panel", origin));
        assert!(same_origin("http://127.0.0.1:7878", origin));
        assert!(!same_origin("http://127.0.0.1:78789/", origin));
        assert!(!same_origin("https://example.com/", origin));
    }

    #[test]
    fn page_ids_are_ascii_and_between_one_and_128_bytes() {
        assert!(!valid_page_id(""));
        assert!(valid_page_id(&"a".repeat(128)));
        assert!(!valid_page_id(&"a".repeat(129)));
        assert!(!valid_page_id("頁"));
        assert!(!valid_page_id("a?b"));
    }
}
