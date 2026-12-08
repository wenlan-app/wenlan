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
    Icon, TrayIconBuilder,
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
        .env("WENLAN_HOST", host)
        .spawn()
}

fn open_wenlan(host: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    if Command::new("open")
        .args(["-b", "com.wenlan.desktop"])
        .status()
        .is_ok_and(|s| s.success())
    {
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
    let event_loop = EventLoopBuilder::<Message>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(move |event| {
        let _ = proxy.send_event(Message::Menu(event));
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
            Event::UserEvent(Message::Menu(event)) if event.id.as_ref() == "open" => {
                if let Err(e) = open_wenlan(&host) {
                    eprintln!("Cannot open Wenlan: {e}");
                }
            }
            Event::UserEvent(Message::Menu(event)) if event.id.as_ref() == "quit" => {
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
