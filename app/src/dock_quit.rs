// SPDX-License-Identifier: AGPL-3.0-only
//! Quitting from the Dock or with Cmd+Q closes Wenlan's windows and keeps it in
//! the menu bar.
//!
//! The menu bar icon is drawn by this process, so a real exit takes it away.
//! The background service is a separate launchd job and keeps running either
//! way. People who quit the app from the Dock want the window gone, not the
//! menu bar icon, so those two quits hide the windows and drop the Dock icon
//! instead. The tray panel's Quit stays the one way to turn Wenlan off.
//!
//! Every other quit still exits: logout, restart and shutdown (the Apple
//! event carries a reason), and a quit another program asks for (the
//! installer's `osascript ... to quit`), so neither a logout nor an upgrade is
//! held up by a hidden app.
//!
//! Tao's application delegate does not implement
//! `applicationShouldTerminate:`, so AppKit's `terminate:` goes straight to
//! `applicationWillTerminate:` and the process exits. [`install`] adds that
//! method to the delegate's class. Tauri's own exit (`AppHandle::exit`,
//! `restart`) stops the run loop without `terminate:`, so the full quit is not
//! affected.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

/// What a `terminate:` should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuitAnswer {
    /// Let the process exit.
    Exit,
    /// Close the windows, drop the Dock icon, keep the menu bar icon.
    HideToMenuBar,
}

/// The bundle id of the Dock, the sender of a Dock menu Quit.
pub(crate) const DOCK_BUNDLE_ID: &str = "com.apple.dock";

/// Who asked for the quit, read from the Apple event being handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuitSource<'a> {
    /// No Apple event: Cmd+Q or the app menu's Quit inside Wenlan.
    InApp,
    /// A quit event with a reason: logout, restart or shutdown.
    System,
    /// A quit event from another process, by its bundle id when it has one.
    Sender(Option<&'a str>),
}

pub(crate) fn decide(already_quitting: bool, source: QuitSource<'_>) -> QuitAnswer {
    if already_quitting {
        return QuitAnswer::Exit;
    }
    match source {
        QuitSource::InApp => QuitAnswer::HideToMenuBar,
        QuitSource::Sender(Some(id)) if id.eq_ignore_ascii_case(DOCK_BUNDLE_ID) => {
            QuitAnswer::HideToMenuBar
        }
        QuitSource::System | QuitSource::Sender(_) => QuitAnswer::Exit,
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{decide, QuitAnswer, QuitSource};
    use objc::runtime::{class_addMethod, object_getClass, Imp, Object, Sel, NO};
    use std::sync::OnceLock;

    static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

    // NSApplicationTerminateReply
    const NS_TERMINATE_CANCEL: usize = 0;
    const NS_TERMINATE_NOW: usize = 1;
    // kAEQuitReason ('why?') and keySenderPIDAttr ('spid').
    const KAE_QUIT_REASON: u32 = u32::from_be_bytes(*b"why?");
    const KEY_SENDER_PID_ATTR: u32 = u32::from_be_bytes(*b"spid");

    pub fn install(app: &tauri::AppHandle) {
        let _ = APP.set(app.clone());
        // SAFETY: setup() runs on the Cocoa main thread after tao created and
        // set its application delegate.
        unsafe {
            let ns_app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            let delegate: *mut Object = msg_send![ns_app, delegate];
            if delegate.is_null() {
                log::warn!("[quit] no application delegate; Dock Quit will exit the app");
                return;
            }
            let cls = object_getClass(delegate) as *mut objc::runtime::Class;
            let imp: extern "C" fn(&Object, Sel, *mut Object) -> usize = should_terminate;
            let added = class_addMethod(
                cls,
                sel!(applicationShouldTerminate:),
                std::mem::transmute::<extern "C" fn(&Object, Sel, *mut Object) -> usize, Imp>(imp),
                c"Q@:@".as_ptr(),
            );
            if added == NO {
                log::warn!(
                    "[quit] the delegate already answers applicationShouldTerminate:; Dock Quit keeps its default"
                );
            }
        }
    }

    /// Reads the Apple event AppKit is handling, if any.
    ///
    /// # Safety
    /// Main thread only, inside `applicationShouldTerminate:`.
    unsafe fn with_source<T>(f: impl FnOnce(QuitSource<'_>) -> T) -> T {
        let manager: *mut Object = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
        let event: *mut Object = msg_send![manager, currentAppleEvent];
        if event.is_null() {
            return f(QuitSource::InApp);
        }
        let reason: *mut Object = msg_send![event, paramDescriptorForKeyword: KAE_QUIT_REASON];
        if !reason.is_null() {
            return f(QuitSource::System);
        }
        let pid_desc: *mut Object =
            msg_send![event, attributeDescriptorForKeyword: KEY_SENDER_PID_ATTR];
        if pid_desc.is_null() {
            return f(QuitSource::Sender(None));
        }
        let pid: i32 = msg_send![pid_desc, int32Value];
        let running: *mut Object = msg_send![
            class!(NSRunningApplication),
            runningApplicationWithProcessIdentifier: pid
        ];
        let bundle_id: *mut Object = if running.is_null() {
            std::ptr::null_mut()
        } else {
            msg_send![running, bundleIdentifier]
        };
        if bundle_id.is_null() {
            return f(QuitSource::Sender(None));
        }
        let utf8: *const std::os::raw::c_char = msg_send![bundle_id, UTF8String];
        if utf8.is_null() {
            return f(QuitSource::Sender(None));
        }
        let id = std::ffi::CStr::from_ptr(utf8).to_string_lossy();
        f(QuitSource::Sender(Some(&id)))
    }

    extern "C" fn should_terminate(_this: &Object, _sel: Sel, _sender: *mut Object) -> usize {
        // SAFETY: AppKit calls this on the main thread.
        let (answer, label) = unsafe {
            with_source(|source| {
                (
                    decide(crate::lifecycle::is_quitting(), source),
                    format!("{source:?}"),
                )
            })
        };
        match answer {
            QuitAnswer::Exit => {
                crate::lifecycle::record_exit_reason(format!("quit Apple event from {label}"));
                log::warn!("[quit] {label} asked to quit; exiting");
                NS_TERMINATE_NOW
            }
            QuitAnswer::HideToMenuBar => {
                let Some(app) = APP.get().cloned() else {
                    crate::lifecycle::record_exit_reason(format!(
                        "quit Apple event from {label} before the app handle was set"
                    ));
                    log::warn!("[quit] {label} asked to quit before setup finished; exiting");
                    return NS_TERMINATE_NOW;
                };
                log::warn!("[quit] {label} asked to quit; closing windows, menu bar stays");
                // Tauri window calls must not run inside this AppKit callback:
                // queue them for the event loop.
                let target = app.clone();
                if let Err(error) = app.run_on_main_thread(move || super::hide_windows(&target)) {
                    crate::lifecycle::record_exit_reason(format!(
                        "quit Apple event from {label}; closing the windows failed ({error})"
                    ));
                    log::warn!("[quit] could not close the windows ({error}); exiting");
                    return NS_TERMINATE_NOW;
                }
                NS_TERMINATE_CANCEL
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) use mac::install;

/// Hides every Wenlan window and the Dock icon. The process, the menu bar
/// icon and the background service keep running; reopening Wenlan shows the
/// main window again (`RunEvent::Reopen`).
#[cfg(target_os = "macos")]
fn hide_windows(app: &tauri::AppHandle) {
    use tauri::Manager;
    for (label, window) in app.webview_windows() {
        if label == "main" {
            let _ = window.hide();
        } else {
            // The tray panel and floating windows hide without bringing the
            // main window forward.
            let _ = crate::quick_capture::hide_quietly(&window);
        }
    }
    // Unlike the red close button, which keeps the Dock icon on purpose
    // (`activation_policy_for_main_window_visible`), a quit should leave no
    // Dock icon behind. Showing the main window again (`reveal_main_window`,
    // `RunEvent::Reopen`) restores the regular policy.
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmd_q_and_the_dock_keep_the_menu_bar_icon() {
        assert_eq!(decide(false, QuitSource::InApp), QuitAnswer::HideToMenuBar);
        assert_eq!(
            decide(false, QuitSource::Sender(Some(DOCK_BUNDLE_ID))),
            QuitAnswer::HideToMenuBar
        );
    }

    #[test]
    fn logout_installer_and_other_programs_still_exit() {
        assert_eq!(decide(false, QuitSource::System), QuitAnswer::Exit);
        // install-macos-app.sh: `osascript -e 'tell application id ... to quit'`
        assert_eq!(
            decide(false, QuitSource::Sender(Some("com.apple.osascript"))),
            QuitAnswer::Exit
        );
        assert_eq!(decide(false, QuitSource::Sender(None)), QuitAnswer::Exit);
    }

    #[test]
    fn a_full_quit_in_progress_is_never_held() {
        assert_eq!(decide(true, QuitSource::InApp), QuitAnswer::Exit);
        assert_eq!(
            decide(true, QuitSource::Sender(Some(DOCK_BUNDLE_ID))),
            QuitAnswer::Exit
        );
    }
}
