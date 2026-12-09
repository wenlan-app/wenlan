// SPDX-License-Identifier: Apache-2.0
//! Open the personal daemon's embedded browser UI.

use crate::client::recovery::{autostart_allowed_from_env, connect_failure_hint, poll_health};
use crate::client::WenlanClient;
use anyhow::Context;
use serde::Serialize;
use wenlan_core::browser_open::{self, OpenTarget};

/// Where the menu bar icon opens Wenlan from now on.
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenInTarget {
    App,
    Web,
    Auto,
}

impl OpenInTarget {
    /// The setting only drives the icon's Open item; `wenlan open` always
    /// opens the browser, so the line says whose choice it is.
    fn sentence(self) -> String {
        let icon = wenlan_core::menubar::icon_noun(false);
        let place = match self {
            Self::App => "in the desktop app from now on.",
            Self::Web => "in your browser from now on.",
            Self::Auto => "in the desktop app when it is installed, otherwise in your browser.",
        };
        format!("The {icon} will open Wenlan {place}")
    }
}

#[derive(Serialize)]
struct OpenInOutput {
    open_in: OpenInTarget,
}

/// `wenlan open --default <where>`: save the setting and open nothing.
pub async fn run_default(
    client: &WenlanClient,
    target: OpenInTarget,
    format: crate::output::ResolvedFormat,
    quiet: bool,
) -> anyhow::Result<()> {
    use crate::client::{IconOpenInConfig, IconOpenInPreference, IconOpenInSelection};

    let selection = match target {
        OpenInTarget::App => IconOpenInSelection::App,
        OpenInTarget::Web => IconOpenInSelection::Web,
        OpenInTarget::Auto => IconOpenInSelection::Auto,
    };
    let config: IconOpenInConfig = client.set_icon_open_in(selection).await?;
    let saved = match config.open_in {
        Some(IconOpenInPreference::App) => OpenInTarget::App,
        Some(IconOpenInPreference::Web) => OpenInTarget::Web,
        None => OpenInTarget::Auto,
    };
    if quiet {
        return Ok(());
    }
    match format {
        crate::output::ResolvedFormat::Json => {
            crate::output::print_json(&OpenInOutput { open_in: saved })
        }
        crate::output::ResolvedFormat::Table => {
            println!("{}", saved.sentence());
            Ok(())
        }
    }
}

/// What `wenlan open` does about a daemon that may not be running.
#[derive(Debug, PartialEq, Eq)]
enum DaemonStep {
    /// It answers: open the page.
    Open,
    /// It is off, it is the one this computer's service starts, and starting
    /// it is allowed.
    Start,
    /// It is off and this run must not or cannot start it.
    Refuse,
}

/// `is_service`: the address probed is the one the service starts. Another
/// daemon `WENLAN_HOST` points at is never started by starting the service.
fn daemon_step(answers: bool, is_service: bool, autostart_allowed: bool) -> DaemonStep {
    if answers {
        DaemonStep::Open
    } else if is_service && autostart_allowed {
        DaemonStep::Start
    } else {
        DaemonStep::Refuse
    }
}

const COULD_NOT_START: &str =
    "Wenlan could not start. Run `wenlan start` to see why, or `wenlan doctor`.";

/// Whether Wenlan answers its health check at `base_url`. Only a successful
/// answer counts: a refused, timed-out or failed connection means it is not
/// running (on Windows a closed port can time out instead of refusing).
async fn answers(base_url: &str) -> bool {
    let Ok(http) = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
    else {
        return false;
    };
    match http.get(format!("{base_url}/api/health")).send().await {
        Ok(response) => response.status().is_success(),
        Err(_) => false,
    }
}

/// Bring the daemon up if it is off, so the page that opens has a Wenlan
/// behind it. Honors `icon.off`: this starts the daemon, never the icon choice.
async fn ensure_running(client: &WenlanClient) -> anyhow::Result<()> {
    let base_url = client.base_url();
    match daemon_step(
        answers(base_url).await,
        super::service::is_service_url(base_url),
        autostart_allowed_from_env(true),
    ) {
        DaemonStep::Open => Ok(()),
        DaemonStep::Refuse => anyhow::bail!(connect_failure_hint(base_url)),
        DaemonStep::Start => {
            println!("Starting Wenlan…");
            let started = super::service::start_background()
                .await
                .map_err(|_| anyhow::anyhow!(COULD_NOT_START))?;
            if !matches!(started, super::service::Started::Running { .. }) {
                poll_health(
                    &format!("{base_url}/api/health"),
                    std::time::Duration::from_secs(30),
                )
                .await
                .map_err(|_| anyhow::anyhow!(COULD_NOT_START))?;
            }
            Ok(())
        }
    }
}

pub async fn run(client: &WenlanClient, target: Option<&OpenTarget>) -> anyhow::Result<()> {
    ensure_running(client).await?;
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
    use super::{daemon_step, DaemonStep, OpenInTarget};

    #[test]
    fn open_starts_wenlan_only_when_it_is_off_here_and_starting_is_allowed() {
        // Healthy wins over everything else.
        assert_eq!(daemon_step(true, true, true), DaemonStep::Open);
        assert_eq!(daemon_step(true, false, false), DaemonStep::Open);
        assert_eq!(daemon_step(false, true, true), DaemonStep::Start);
        // WENLAN_NO_AUTOSTART, or a daemon the service does not start (another
        // computer, or another port): never started.
        assert_eq!(daemon_step(false, true, false), DaemonStep::Refuse);
        assert_eq!(daemon_step(false, false, true), DaemonStep::Refuse);
        assert_eq!(daemon_step(false, false, false), DaemonStep::Refuse);
    }

    #[test]
    fn each_saved_default_says_the_icon_opens_wenlan_there() {
        let icon = if cfg!(target_os = "macos") {
            "menu bar icon"
        } else {
            "tray icon"
        };
        assert_eq!(
            OpenInTarget::Web.sentence(),
            format!("The {icon} will open Wenlan in your browser from now on.")
        );
        assert_eq!(
            OpenInTarget::App.sentence(),
            format!("The {icon} will open Wenlan in the desktop app from now on.")
        );
        assert_eq!(
            OpenInTarget::Auto.sentence(),
            format!(
                "The {icon} will open Wenlan in the desktop app when it is installed, otherwise in your browser."
            )
        );
    }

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
