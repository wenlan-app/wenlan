// SPDX-License-Identifier: Apache-2.0
//! Open the personal daemon's embedded browser UI.

use crate::client::WenlanClient;
use anyhow::Context;
use wenlan_core::browser_open::{self, OpenTarget};

pub async fn run(client: &WenlanClient, target: Option<&OpenTarget>) -> anyhow::Result<()> {
    let plain = browser_open::browser_url(client.base_url(), target);
    // Only the person's own terminal asks for a pass; anything else opens
    // the page as an unnamed caller, which can do all but the person's
    // own actions.
    let agent = client.names_an_agent();
    let pass = if agent {
        None
    } else {
        client.browser_pass_as_person().await.ok()
    };
    println!("{}", running_line(&plain));
    let version = std::fs::read_to_string("/proc/version").unwrap_or_default();
    if !can_open_a_browser(
        |name| std::env::var_os(name).is_some_and(|value| !value.is_empty()),
        &version,
    ) {
        println!("{NO_DESKTOP}");
        return Ok(());
    }
    match pass {
        Some(answer) => {
            let opened = browser_open::open_with_pass(
                &browser_open::browser_url_with_pass(client.base_url(), &answer.pass, target),
                |path| browser_open::open_launcher(path, |p| open::that_detached(p)),
            )
            .with_context(|| format!("open {plain} in the default browser"))?;
            println!("{}", if opened { OPENED } else { NOT_OPENED });
        }
        None => {
            open::that_detached(&plain)
                .with_context(|| format!("open {plain} in the default browser"))?;
            println!("{OPENED}");
            println!(
                "{}",
                if agent {
                    MAY_NOT_BE_CONNECTED
                } else {
                    NOT_CONNECTED
                }
            );
        }
    }
    Ok(())
}

/// The first line, like any local dev server prints.
fn running_line(plain: &str) -> String {
    format!("Wenlan is running at {plain}")
}
const OPENED: &str = "Opened it in your browser.";
const NOT_OPENED: &str = "No browser opened it. Run `wenlan open` again once a browser is open.";
const NO_DESKTOP: &str =
    "No desktop session was found here, so no browser was opened. Open the address above in a browser.";
/// The person's own terminal, but Wenlan gave no pass for the tab. There
/// are no accounts: the fix is opening it from Wenlan, never signing in.
const NOT_CONNECTED: &str = "Wenlan could not connect that tab, so installing skills and \
     accepting cards stay in the Wenlan app.";
/// An AI tool ran it: the browser may already be connected from an earlier
/// `wenlan open`, so this only says what to do if it is not.
const MAY_NOT_BE_CONNECTED: &str = "If that tab says it isn't connected, run `wenlan open` \
     in your own terminal.";

/// Whether a browser can be started from here. On Linux that needs a display
/// or a `BROWSER` command, or WSL (where opening goes through Windows);
/// elsewhere the system always has one to try.
fn can_open_a_browser(has_var: impl Fn(&str) -> bool, version_text: &str) -> bool {
    !cfg!(target_os = "linux")
        || ["DISPLAY", "WAYLAND_DISPLAY", "BROWSER", "WSL_DISTRO_NAME"]
            .iter()
            .any(|name| has_var(name))
        || version_text.to_ascii_lowercase().contains("microsoft")
}

#[cfg(test)]
mod tests {
    #[test]
    fn ux_cli_9_a_headless_linux_session_opens_no_browser() {
        let none = |_: &str| false;
        let display = |name: &str| name == "DISPLAY";
        if cfg!(target_os = "linux") {
            assert!(!super::can_open_a_browser(none, "Linux version 6.1 (gcc)"));
            assert!(super::can_open_a_browser(display, ""));
            // WSL opens the page through Windows.
            assert!(super::can_open_a_browser(
                none,
                "Linux ... microsoft-standard-WSL2"
            ));
            assert!(super::can_open_a_browser(
                |name| name == "WSL_DISTRO_NAME",
                ""
            ));
        } else {
            assert!(super::can_open_a_browser(none, ""));
        }
    }

    /// `wenlan open` reads like a local dev server, and nothing it prints
    /// talks about signing in: there are no accounts here.
    #[test]
    fn open_prints_like_a_dev_server_and_never_says_sign_in() {
        assert_eq!(
            super::running_line("http://127.0.0.1:7878/"),
            "Wenlan is running at http://127.0.0.1:7878/"
        );
        for line in [
            super::OPENED,
            super::NOT_OPENED,
            super::NO_DESKTOP,
            super::NOT_CONNECTED,
            super::MAY_NOT_BE_CONNECTED,
        ] {
            let lower = line.to_ascii_lowercase();
            for word in ["sign", "log in", "login", "account"] {
                assert!(!lower.contains(word), "{line}");
            }
        }
    }
}
