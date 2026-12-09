// SPDX-License-Identifier: Apache-2.0
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use tao::{
    event::{Event, StartCause},
    event_loop::{ControlFlow, EventLoopBuilder},
};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem},
    Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
};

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

fn open_wenlan(root: &Path, host: &str) -> std::io::Result<()> {
    // The bundled desktop app owns the normal installation. A helper attached
    // to a scratch/custom instance must open that instance's browser instead.
    if launch_installed_app(root, host)? {
        return Ok(());
    }
    open::that_detached(format!("{}/", host.trim_end_matches('/')))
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
    PrimaryClick,
    Tick(bool),
    Exit,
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
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            let _ = proxy.send_event(Message::PrimaryClick);
        }
    }));
    let menu = Menu::new();
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()?;
    let status = MenuItem::new(
        wenlan_tray::status_text(healthy(&client, &host)),
        false,
        None,
    );
    let open = MenuItem::with_id("open", "Open Wenlan", true, None);
    let quit = MenuItem::with_id("quit", "Quit Wenlan", true, None);
    menu.append_items(&[&status, &open, &quit])?;
    let img =
        image::load_from_memory(include_bytes!("../../../app/icons/tray-icon.png"))?.into_rgba8();
    let icon = Icon::from_rgba(img.as_raw().clone(), img.width(), img.height())?;
    // Creation must happen after the native event loop starts (especially on macOS).
    let mut tray: Option<(tray_icon::TrayIcon, std::fs::File)> = None;
    let proxy = event_loop.create_proxy();
    let poll_root = root.clone();
    let poll_host = host.clone();
    std::thread::spawn(move || {
        loop {
            if wenlan_tray::should_exit(&poll_root) {
                break;
            }
            let healthy = healthy(&client, &poll_host);
            if proxy.send_event(Message::Tick(healthy)).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        let _ = proxy.send_event(Message::Exit);
    });
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_secs(10));
        match event {
            Event::NewEvents(StartCause::Init) => {
                reconcile_tray(&root, &menu, &icon, &mut tray);
            }
            Event::UserEvent(Message::Tick(healthy)) => {
                status.set_text(wenlan_tray::status_text(healthy));
                reconcile_tray(&root, &menu, &icon, &mut tray);
            }
            Event::UserEvent(Message::Exit) => *control_flow = ControlFlow::Exit,
            Event::UserEvent(Message::PrimaryClick) => {
                if let Err(e) = open_wenlan(&root, &host) {
                    eprintln!("Cannot open Wenlan: {e}");
                }
            }
            Event::UserEvent(Message::Menu(event)) if event.id.as_ref() == "open" => {
                if let Err(e) = open_wenlan(&root, &host) {
                    eprintln!("Cannot open Wenlan: {e}");
                }
            }
            Event::UserEvent(Message::Menu(event)) if event.id.as_ref() == "quit" => {
                if wenlan_tray::app_running(&root).unwrap_or(true) {
                    if let Err(e) = std::fs::write(root.join("tray.quit"), b"quit\n") {
                        eprintln!("Could not forward Quit to Wenlan: {e}");
                    }
                    *control_flow = ControlFlow::Exit;
                    return;
                }
                match command(&root, &host, "stop").and_then(|mut c| c.wait()) {
                    Ok(status) if status.success() => *control_flow = ControlFlow::Exit,
                    Ok(status) => eprintln!("Could not stop Wenlan: {status}"),
                    Err(e) => eprintln!("Could not stop Wenlan: {e}"),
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
