// SPDX-License-Identifier: Apache-2.0
#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", feature = "linux-gui")
))]
mod gui;

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", feature = "linux-gui")
))]
fn main() {
    wenlan_types::this_computer::is_reached_without_a_proxy();
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--version")) {
        println!("wenlan-tray {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(e) = gui::run() {
        eprintln!("wenlan-tray: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", feature = "linux-gui")
)))]
fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--version")) {
        println!("wenlan-tray {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    eprintln!("wenlan-tray: GUI support is not enabled for this platform");
    std::process::exit(1);
}
