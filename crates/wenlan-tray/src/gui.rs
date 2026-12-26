// SPDX-License-Identifier: Apache-2.0
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tao::{
    event::{Event, StartCause},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem},
    Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
};

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[path = "panel.rs"]
mod panel;

fn options() -> Result<(PathBuf, String), String> {
    let mut root = wenlan_tray::data_root();
    let mut host = wenlan_tray::host();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--data-dir") => root = args.next().ok_or("--data-dir requires a path")?.into(),
            Some("--host") => {
                host = args
                    .next()
                    .ok_or("--host requires a URL")?
                    .into_string()
                    .map_err(|_| "--host must be valid UTF-8")?
                    .trim_end_matches('/')
                    .to_string()
            }
            _ => return Err(format!("unknown argument: {}", arg.to_string_lossy())),
        }
    }
    Ok((root, host))
}

fn cli() -> PathBuf {
    let name = if cfg!(windows) {
        "wenlan.exe"
    } else {
        "wenlan"
    };
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.join(name)))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

fn command(root: &Path, host: &str, action: &str) -> std::io::Result<std::process::Child> {
    Command::new(cli())
        .arg(action)
        .env("WENLAN_DATA_DIR", root)
        .env("WENLAN_TRAY_STOP_URL", host)
        .spawn()
}

fn default_data_root() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("wenlan")
}

fn is_default_instance(root: &Path, host: &str) -> bool {
    root == default_data_root() && host == "http://127.0.0.1:7878"
}

fn configure_app_environment(command: &mut Command, root: &Path, host: &str) {
    if is_default_instance(root, host) {
        command
            .env_remove("WENLAN_DATA_DIR")
            .env_remove("WENLAN_HOST");
    } else {
        command
            .env("WENLAN_DATA_DIR", root)
            .env("WENLAN_HOST", host);
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn app_candidates(current_exe: Option<&Path>) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(current_exe) = current_exe {
        candidates.push(sibling_app_path(current_exe, cfg!(windows)));
    }
    #[cfg(windows)]
    {
        let roots = ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        candidates.extend(windows_installed_app_candidates(&roots));
    }
    #[cfg(target_os = "linux")]
    candidates.extend([
        PathBuf::from("/usr/bin/wenlan-app"),
        PathBuf::from("/usr/local/bin/wenlan-app"),
    ]);
    candidates
}

#[cfg(any(windows, target_os = "linux", test))]
fn sibling_app_path(current_exe: &Path, windows: bool) -> PathBuf {
    current_exe.with_file_name(if windows {
        "wenlan-app.exe"
    } else {
        "wenlan-app"
    })
}

#[cfg(any(windows, test))]
fn windows_installed_app_candidates(roots: &[PathBuf]) -> Vec<PathBuf> {
    roots
        .iter()
        .flat_map(|directory| {
            [
                directory.join("Programs/Wenlan/wenlan-app.exe"),
                directory.join("Wenlan/wenlan-app.exe"),
            ]
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn desktop_entry_candidates() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        directories.push(xdg.join("applications"));
    } else if let Some(home) = dirs::home_dir() {
        directories.push(home.join(".local/share/applications"));
    }
    directories.extend([
        PathBuf::from("/usr/local/share/applications"),
        PathBuf::from("/usr/share/applications"),
    ]);
    desktop_entry_paths(&directories)
}

#[cfg(any(target_os = "linux", test))]
fn desktop_entry_paths(directories: &[PathBuf]) -> Vec<PathBuf> {
    directories
        .iter()
        .flat_map(|directory| {
            ["com.wenlan.desktop.desktop", "wenlan.desktop"]
                .into_iter()
                .map(move |name| directory.join(name))
        })
        .collect()
}

fn launch_installed_app(root: &Path, host: &str) -> std::io::Result<bool> {
    if !is_default_instance(root, host) {
        return Ok(false);
    }
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("open");
        command.args(["-b", "com.wenlan.desktop"]);
        configure_app_environment(&mut command, root, host);
        return Ok(command.status().is_ok_and(|status| status.success()));
    }
    #[cfg(any(windows, target_os = "linux"))]
    for app in app_candidates(std::env::current_exe().ok().as_deref())
        .into_iter()
        .filter(|p| p.is_file())
    {
        let mut command = Command::new(app);
        configure_app_environment(&mut command, root, host);
        if command.spawn().is_ok() {
            return Ok(true);
        }
    }
    #[cfg(target_os = "linux")]
    for desktop_entry in desktop_entry_candidates()
        .into_iter()
        .filter(|path| path.is_file())
    {
        if Command::new("gio")
            .arg("launch")
            .arg(desktop_entry)
            .status()
            .is_ok_and(|status| status.success())
        {
            return Ok(true);
        }
    }
    #[allow(unreachable_code)]
    Ok(false)
}

/// The "Open in" setting (`open_in` in daemon config): "web" sends Open Wenlan
/// and the panel's links to the browser even when the app is installed.
/// Unset or "app" keeps the default: the app when installed, else the browser.
fn prefers_web(host: &str) -> bool {
    let Ok(client) = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
    else {
        return false;
    };
    client
        .get(format!("{}/api/config", host.trim_end_matches('/')))
        .send()
        .ok()
        .filter(|response| response.status().is_success())
        .and_then(|response| response.json::<serde_json::Value>().ok())
        .is_some_and(|config| open_in_is_web(&config))
}

fn open_in_is_web(config: &serde_json::Value) -> bool {
    config.get("open_in").and_then(|value| value.as_str()) == Some("web")
}

fn open_wenlan(root: &Path, host: &str) -> std::io::Result<()> {
    open_wenlan_in(root, host, prefers_web(host), None)
}

/// Opens the browser through `wenlan open`, the same signed-in launch the
/// terminal uses, so the tab can do what the person can do. Falls back to the
/// plain address if the command cannot run.
fn open_in_browser(root: &Path, host: &str, target: Option<&str>) -> std::io::Result<()> {
    let mut command = Command::new(cli());
    command.arg("open");
    if let Some(target) = target {
        command.args(["--target", target]);
    }
    let opened = command
        .env("WENLAN_DATA_DIR", root)
        .env("WENLAN_HOST", host)
        .status()
        .is_ok_and(|status| status.success());
    if opened {
        return Ok(());
    }
    open::that_detached(format!(
        "{}/{}",
        host.trim_end_matches('/'),
        target.map_or_else(String::new, target_fragment)
    ))
}

/// The installed app opens as it is; only the browser goes to `target`.
fn open_wenlan_in(root: &Path, host: &str, web: bool, target: Option<&str>) -> std::io::Result<()> {
    if web {
        return open_in_browser(root, host, target);
    }
    // The bundled desktop app owns the normal installation. A helper attached
    // to a scratch/custom instance must open that instance's browser instead.
    if launch_installed_app(root, host)? {
        return Ok(());
    }
    open::that_detached(format!(
        "{}/{}",
        host.trim_end_matches('/'),
        target.map_or_else(String::new, target_fragment)
    ))
}

fn target_fragment(target: &str) -> String {
    format!("#/{target}")
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn cli_target(target: Option<&panel::Target>) -> Option<String> {
    match target? {
        panel::Target::Home => None,
        panel::Target::Page { page_id } if panel::valid_page_id(page_id) => {
            Some(format!("page/{page_id}"))
        }
        panel::Target::Page { .. } => None,
        panel::Target::Review => Some("review".into()),
        panel::Target::Search => Some("search".into()),
        panel::Target::Memories => Some("memories".into()),
        panel::Target::Activity => Some("activity".into()),
    }
}

fn spawn_open(root: &Path, host: &str) {
    let (root, host) = (root.to_owned(), host.to_owned());
    std::thread::spawn(move || {
        if let Err(e) = open_wenlan(&root, &host) {
            eprintln!("Cannot open Wenlan: {e}");
        }
    });
}

#[cfg(target_os = "macos")]
fn open_page(root: &Path, host: &str, page_id: &str) -> std::io::Result<bool> {
    if !is_default_instance(root, host) || !panel::valid_page_id(page_id) {
        return Ok(false);
    }
    let url = format!("wenlan://page/{page_id}");
    let mut command = Command::new("open");
    command.args(["-b", "com.wenlan.desktop", &url]);
    configure_app_environment(&mut command, root, host);
    Ok(command.status().is_ok_and(|status| status.success()))
}

#[cfg(target_os = "macos")]
fn open_panel_target(
    root: &Path,
    host: &str,
    target: Option<panel::Target>,
) -> std::io::Result<()> {
    let web = prefers_web(host);
    if let Some(panel::Target::Page { page_id }) = &target {
        if !web && open_page(root, host, page_id)? {
            return Ok(());
        }
    }
    open_wenlan_in(root, host, web, cli_target(target.as_ref()).as_deref())
}

#[cfg(target_os = "windows")]
fn open_panel_target(
    root: &Path,
    host: &str,
    target: Option<panel::Target>,
) -> std::io::Result<()> {
    let target = cli_target(target.as_ref());
    open_wenlan_in(root, host, prefers_web(host), target.as_deref())
}

fn quit_wenlan(
    root: &Path,
    host: &str,
    control_flow: &mut ControlFlow,
    proxy: &EventLoopProxy<Message>,
    quitting: &Arc<AtomicBool>,
) {
    if wenlan_tray::app_running(root).unwrap_or(true) {
        if let Err(e) = std::fs::write(root.join("tray.quit"), b"quit\n") {
            eprintln!("Could not forward Quit to Wenlan: {e}");
        }
        *control_flow = ControlFlow::Exit;
        return;
    }
    if quitting.swap(true, Ordering::SeqCst) {
        return;
    }
    let (root, host, proxy, quitting) = (
        root.to_owned(),
        host.to_owned(),
        proxy.clone(),
        Arc::clone(quitting),
    );
    std::thread::spawn(move || {
        match command(&root, &host, "stop").and_then(|mut c| c.wait()) {
            Ok(status) if status.success() => {
                let _ = proxy.send_event(Message::StopComplete);
                return;
            }
            Ok(status) => eprintln!("Could not stop Wenlan: {status}"),
            Err(e) => eprintln!("Could not stop Wenlan: {e}"),
        }
        quitting.store(false, Ordering::SeqCst);
    });
}

fn healthy(client: &reqwest::blocking::Client, host: &str) -> bool {
    client
        .get(format!("{host}/api/health"))
        .send()
        .is_ok_and(|r| r.status().is_success())
}

fn reconcile_tray(
    root: &Path,
    menu: &Menu,
    icon: &Icon,
    tray: &mut Option<(tray_icon::TrayIcon, std::fs::File)>,
) {
    if wenlan_tray::app_running(root).unwrap_or(true) {
        if let Some((existing, visible_lock)) = tray.take() {
            drop(existing);
            drop(visible_lock);
        }
        return;
    }
    if tray.is_some() {
        return;
    }
    let Ok(Some(visible_lock)) = wenlan_tray::try_lock(root, "tray-visible.lock") else {
        return;
    };
    // The app may have claimed its lock while we were acquiring the visibility lock.
    if wenlan_tray::app_running(root).unwrap_or(true) {
        return;
    }
    match TrayIconBuilder::new()
        .with_tooltip("Wenlan")
        .with_menu(Box::new(menu.clone()))
        .with_menu_on_left_click(false)
        .with_icon(icon.clone())
        // Same monochrome image as the app's own icon, so macOS tints it
        // for light and dark menu bars.
        .with_icon_as_template(true)
        .build()
    {
        Ok(created) => *tray = Some((created, visible_lock)),
        Err(e) => eprintln!("Cannot create Wenlan tray icon: {e}"),
    }
}

enum Message {
    Menu(MenuEvent),
    PrimaryClick(Option<ClickRect>),
    Tick(bool),
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    Panel(String),
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    PanelReady,
    Exit,
    StopComplete,
}

#[derive(Clone, Copy)]
#[cfg_attr(target_os = "linux", allow(dead_code))]
struct ClickRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let (root, host) = options().map_err(std::io::Error::other)?;
    let Some(_helper_lock) = wenlan_tray::try_lock(&root, "tray-helper.lock")? else {
        return Ok(());
    };
    if wenlan_tray::should_exit(&root) {
        return Ok(());
    }
    #[allow(unused_mut)]
    let mut event_loop = EventLoopBuilder::<Message>::with_user_event().build();
    // A menu-bar-only helper: no Dock icon and no app menu on macOS.
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }
    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(move |event| {
        let _ = proxy.send_event(Message::Menu(event));
    }));
    let proxy = event_loop.create_proxy();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            rect,
            ..
        } = event
        {
            let rect = Some(ClickRect {
                x: rect.position.x,
                y: rect.position.y,
                w: rect.size.width as f64,
                h: rect.size.height as f64,
            });
            let _ = proxy.send_event(Message::PrimaryClick(rect));
        }
    }));
    let menu = Menu::new();
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()?;
    // No health check before the icon exists: a slow daemon must not hold
    // the icon back. The poll thread below reports health right away.
    let status = MenuItem::new(wenlan_tray::CHECKING_TEXT, false, None);
    let open = MenuItem::with_id("open", "Open Wenlan", true, None);
    let quit = MenuItem::with_id("quit", "Quit Wenlan", true, None);
    menu.append_items(&[&status, &open, &quit])?;
    let img =
        image::load_from_memory(include_bytes!("../../../app/icons/tray-icon.png"))?.into_rgba8();
    let icon = Icon::from_rgba(img.as_raw().clone(), img.width(), img.height())?;
    // Creation must happen after the native event loop starts (especially on macOS).
    let mut tray: Option<(tray_icon::TrayIcon, std::fs::File)> = None;
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let mut tray_panel: Option<panel::TrayPanel> = None;
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let mut last_health = false;
    let quitting = Arc::new(AtomicBool::new(false));
    let poll_quitting = Arc::clone(&quitting);
    let proxy = event_loop.create_proxy();
    let poll_root = root.clone();
    let poll_host = host.clone();
    let owned_by_daemon = wenlan_tray::owned_by_daemon();
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let panel_proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        let mut missed = wenlan_tray::MissedHealth::default();
        loop {
            // No break: an Exit dropped while a Quit was stopping Wenlan is
            // sent again on the next round if that Quit failed. The loop ends
            // when the event loop is gone.
            if wenlan_tray::should_exit(&poll_root)
                && !poll_quitting.load(Ordering::SeqCst)
                && proxy.send_event(Message::Exit).is_err()
            {
                return;
            }
            let healthy = healthy(&client, &poll_host);
            // A daemon that crashed cannot stop its icon; the icon goes when
            // the daemon has stayed away. The daemon starts a new one if it
            // comes back.
            if missed.observe(healthy, owned_by_daemon)
                && !poll_quitting.load(Ordering::SeqCst)
                && proxy.send_event(Message::Exit).is_err()
            {
                return;
            }
            if proxy.send_event(Message::Tick(healthy)).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
    let quit_proxy = event_loop.create_proxy();
    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_secs(10));
        match event {
            Event::NewEvents(StartCause::Init) => {
                reconcile_tray(&root, &menu, &icon, &mut tray);
            }
            Event::UserEvent(Message::Tick(healthy)) => {
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                {
                    last_health = healthy;
                }
                status.set_text(wenlan_tray::status_text(healthy));
                reconcile_tray(&root, &menu, &icon, &mut tray);
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                {
                    let app_running = wenlan_tray::app_running(&root).unwrap_or(true);
                    if let Some(panel) = tray_panel.as_mut() {
                        panel.update_health(healthy);
                        if app_running {
                            panel.hide();
                        }
                    }
                    let debug_path = root.join("tray.show-panel");
                    if !app_running && debug_path.exists() {
                        match std::fs::remove_file(&debug_path) {
                            Ok(()) => {
                                if tray_panel.is_none() {
                                    match panel::TrayPanel::new(
                                        target,
                                        panel_proxy.clone(),
                                        &root,
                                        &host,
                                        healthy,
                                    ) {
                                        Ok(created) => tray_panel = Some(created),
                                        Err(e) => eprintln!("Cannot create Wenlan tray panel: {e}"),
                                    }
                                }
                                if let Some(panel) = tray_panel.as_mut() {
                                    if wenlan_tray::app_running(&root).unwrap_or(true) {
                                        panel.hide();
                                    } else {
                                        panel.show_without_focus(target);
                                    }
                                }
                            }
                            Err(e) => eprintln!("Could not consume tray panel debug hook: {e}"),
                        }
                    }
                }
            }
            Event::UserEvent(Message::Exit) if !quitting.load(Ordering::SeqCst) => {
                *control_flow = ControlFlow::Exit
            }
            Event::UserEvent(Message::StopComplete) => *control_flow = ControlFlow::Exit,
            Event::UserEvent(Message::PrimaryClick(rect)) => {
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                {
                    if wenlan_tray::app_running(&root).unwrap_or(true) {
                        if let Some(panel) = tray_panel.as_mut() {
                            panel.hide();
                        }
                        spawn_open(&root, &host);
                    } else if last_health {
                        if tray_panel.is_none() {
                            match panel::TrayPanel::new(
                                target,
                                panel_proxy.clone(),
                                &root,
                                &host,
                                last_health,
                            ) {
                                Ok(created) => tray_panel = Some(created),
                                Err(e) => eprintln!("Cannot create Wenlan tray panel: {e}"),
                            }
                        }
                        if let Some(panel) = tray_panel.as_mut() {
                            let icon = rect.map(|r| panel::Rect {
                                x: r.x,
                                y: r.y,
                                w: r.w,
                                h: r.h,
                            });
                            panel.toggle(icon, target);
                        } else {
                            spawn_open(&root, &host);
                        }
                    } else {
                        spawn_open(&root, &host);
                    }
                }
                #[cfg(target_os = "linux")]
                {
                    let _ = (rect, target);
                    spawn_open(&root, &host);
                }
            }
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Event::UserEvent(Message::PanelReady) => {
                if let Some(panel) = tray_panel.as_mut() {
                    panel.page_loaded();
                }
            }
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Event::UserEvent(Message::Panel(raw)) => {
                let Some(panel) = tray_panel.as_mut() else {
                    return;
                };
                match panel::parse_ipc(&raw) {
                    Some(panel::Ipc::Open(target)) => {
                        panel.hide();
                        // Opening may wait on the daemon and on `open`; keep
                        // the icon responsive.
                        let (root, host) = (root.clone(), host.clone());
                        std::thread::spawn(move || {
                            if let Err(e) = open_panel_target(&root, &host, target) {
                                eprintln!("Cannot open Wenlan: {e}");
                            }
                        });
                    }
                    Some(panel::Ipc::Restart) => {
                        let (root, host) = (root.clone(), host.clone());
                        std::thread::spawn(move || {
                            if let Err(e) =
                                command(&root, &host, "start").and_then(|mut child| child.wait())
                            {
                                eprintln!("Cannot start Wenlan: {e}");
                            }
                        });
                    }
                    Some(panel::Ipc::Height(height)) => panel.set_height(height, target),
                    Some(panel::Ipc::Ready) => panel.frontend_ready(),
                    Some(panel::Ipc::Hide) => panel.hide(),
                    Some(panel::Ipc::Quit) => {
                        quit_wenlan(&root, &host, control_flow, &quit_proxy, &quitting)
                    }
                    Some(panel::Ipc::Capture) => {
                        panel.hide();
                        let (root, host) = (root.clone(), host.clone());
                        std::thread::spawn(move || {
                            let result = if prefers_web(&host) {
                                open_in_browser(&root, &host, Some("capture"))
                            } else {
                                open_wenlan_in(&root, &host, false, None)
                            };
                            if let Err(e) = result {
                                eprintln!("Cannot open Wenlan: {e}");
                            }
                        });
                    }
                    None => eprintln!("Ignoring invalid tray panel IPC message"),
                }
            }
            Event::UserEvent(Message::Menu(event)) if event.id.as_ref() == "open" => {
                spawn_open(&root, &host);
            }
            Event::UserEvent(Message::Menu(event)) if event.id.as_ref() == "quit" => {
                quit_wenlan(&root, &host, control_flow, &quit_proxy, &quitting);
            }
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Event::WindowEvent {
                window_id,
                event: tao::event::WindowEvent::Focused(false),
                ..
            } if tray_panel
                .as_ref()
                .is_some_and(|panel| panel.window.id() == window_id) =>
            {
                if let Some(panel) = tray_panel.as_mut() {
                    panel.focus_lost();
                }
            }
            _ => (),
        }
        let _keep_lock = &_helper_lock;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn targets_map_to_cli_and_fragments() {
        assert_eq!(cli_target(None), None);
        assert_eq!(cli_target(Some(&panel::Target::Home)), None);
        assert_eq!(
            cli_target(Some(&panel::Target::Review)).as_deref(),
            Some("review")
        );
        assert_eq!(
            cli_target(Some(&panel::Target::Search)).as_deref(),
            Some("search")
        );
        assert_eq!(
            cli_target(Some(&panel::Target::Page {
                page_id: "abc-1".into()
            }))
            .as_deref(),
            Some("page/abc-1")
        );
        assert_eq!(
            cli_target(Some(&panel::Target::Page {
                page_id: "a/b".into()
            })),
            None
        );
        assert_eq!(
            cli_target(Some(&panel::Target::Memories)).as_deref(),
            Some("memories")
        );
        for value in ["review", "search", "capture", "memories", "page/abc-1"] {
            assert_eq!(target_fragment(value), format!("#/{value}"));
        }
    }

    #[test]
    fn open_in_web_only_when_config_says_web() {
        assert!(open_in_is_web(&serde_json::json!({"open_in": "web"})));
        assert!(!open_in_is_web(&serde_json::json!({"open_in": "app"})));
        assert!(!open_in_is_web(&serde_json::json!({"open_in": null})));
        assert!(!open_in_is_web(&serde_json::json!({})));
    }

    #[test]
    fn app_resolution_uses_the_normal_instance_only() {
        let root = default_data_root();
        assert!(is_default_instance(&root, "http://127.0.0.1:7878"));
        assert!(!is_default_instance(
            Path::new("/tmp/wenlan-scratch"),
            "http://127.0.0.1:7878"
        ));
        assert!(!is_default_instance(&root, "http://127.0.0.1:17917"));
    }

    #[test]
    fn opening_default_app_clears_inherited_isolation_environment() {
        let mut command = Command::new("wenlan-app");
        configure_app_environment(&mut command, &default_data_root(), "http://127.0.0.1:7878");
        let env = command
            .get_envs()
            .map(|(key, value)| (key.to_string_lossy().into_owned(), value))
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(env.get("WENLAN_DATA_DIR"), Some(&None));
        assert_eq!(env.get("WENLAN_HOST"), Some(&None));
    }

    #[test]
    fn app_resolution_checks_beside_a_separately_installed_helper() {
        let helper = Path::new("/home/test/.wenlan/bin/wenlan-tray");
        assert_eq!(
            sibling_app_path(helper, false),
            Path::new("/home/test/.wenlan/bin/wenlan-app")
        );
        assert_eq!(
            sibling_app_path(helper, true),
            Path::new("/home/test/.wenlan/bin/wenlan-app.exe")
        );
    }

    #[test]
    fn windows_resolution_checks_the_documented_user_install_location() {
        let candidates =
            windows_installed_app_candidates(&[PathBuf::from("C:/Users/me/AppData/Local")]);
        assert!(candidates.contains(&PathBuf::from(
            "C:/Users/me/AppData/Local/Programs/Wenlan/wenlan-app.exe"
        )));
    }

    #[test]
    fn linux_resolution_checks_installed_desktop_entries() {
        let entries = desktop_entry_paths(&[PathBuf::from("/home/me/.local/share/applications")]);
        assert!(entries.contains(&PathBuf::from(
            "/home/me/.local/share/applications/com.wenlan.desktop.desktop"
        )));
    }
}
