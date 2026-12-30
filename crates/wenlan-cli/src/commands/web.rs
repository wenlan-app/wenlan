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

/// What the health check at Wenlan's address found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Probe {
    /// Wenlan answered its health check.
    Running,
    /// Nothing listens there: the connection was refused or never opened.
    Off,
    /// Something listens there but has not answered yet: Wenlan is starting
    /// or busy. Starting it again could restart it.
    Busy,
}

/// What `wenlan open` does about a daemon that may not be running.
#[derive(Debug, PartialEq, Eq)]
enum DaemonStep {
    /// It answers: open the page.
    Open,
    /// It is off, it is the one this computer's service starts, and starting
    /// it is allowed.
    Start,
    /// Something listens but does not answer yet: wait for it, never start it.
    Wait,
    /// It is off and this run must not or cannot start it.
    Refuse,
}

/// `is_service`: the address probed is the one the service starts. Another
/// daemon `WENLAN_HOST` points at is never started by starting the service.
fn daemon_step(probe: Probe, is_service: bool, autostart_allowed: bool) -> DaemonStep {
    match probe {
        Probe::Running => DaemonStep::Open,
        Probe::Busy => DaemonStep::Wait,
        Probe::Off if is_service && autostart_allowed => DaemonStep::Start,
        Probe::Off => DaemonStep::Refuse,
    }
}

const COULD_NOT_START: &str =
    "Wenlan could not start. Run `wenlan start` to see why, or `wenlan doctor`.";

/// Why the start behind `wenlan open` failed, when it is one the person can
/// act on; else where to look.
fn could_not_start(error: &anyhow::Error) -> anyhow::Error {
    let root = wenlan_core::config::data_root();
    if wenlan_core::pages_folder::library_refuses(&root) {
        return anyhow::anyhow!(wenlan_core::pages_folder::locked_line(&root));
    }
    let known = crate::client::plain_line(error, &crate::client::origin_host_from_env());
    known.map_or_else(|| anyhow::anyhow!(COULD_NOT_START), anyhow::Error::msg)
}

fn busy_line(base_url: &str) -> String {
    format!("Wenlan is starting or busy at {base_url}. Try again in a moment.")
}

/// Ask Wenlan's health check at `base_url`. Only a successful answer is
/// `Running`. A failed or slow answer is `Busy` only when something accepts a
/// connection on that address; otherwise it is `Off` (on Windows a closed
/// port can time out instead of refusing).
async fn probe(base_url: &str) -> Probe {
    let health = async {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(2))
            .build()
            .ok()?;
        http.get(format!("{base_url}/api/health"))
            .send()
            .await
            .ok()
            .map(|response| response.status().is_success())
    };
    if health.await == Some(true) {
        return Probe::Running;
    }
    if listens(base_url).await {
        Probe::Busy
    } else {
        Probe::Off
    }
}

/// Whether anything accepts a TCP connection at `base_url`'s host and port.
pub(super) async fn listens(base_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url) else {
        return false;
    };
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    // A slow resolver must not stall `wenlan open`.
    let lookup = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        tokio::net::lookup_host((host, port)),
    );
    let Ok(Ok(addresses)) = lookup.await else {
        return false;
    };
    // Each address gets its own short wait: on Windows `localhost` can try a
    // closed ::1 first, and that must not use up the time for 127.0.0.1.
    for address in addresses {
        let connected = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            tokio::net::TcpStream::connect(address),
        )
        .await;
        if matches!(connected, Ok(Ok(_))) {
            return true;
        }
    }
    false
}

/// Bring the daemon up if it is off, so the page that opens has a Wenlan
/// behind it. Honors `icon.off`: this starts the daemon, never the icon choice.
async fn ensure_running(client: &WenlanClient) -> anyhow::Result<()> {
    let base_url = client.base_url();
    let health = format!("{base_url}/api/health");
    // Waiting would not help: that program is not going to become Wenlan.
    if let Some(another) = crate::client::recovery::another_program_at(base_url).await {
        return Err(another.into());
    }
    let step = daemon_step(
        probe(base_url).await,
        super::service::is_service_url(base_url),
        autostart_allowed_from_env(true),
    );
    follow_step(
        step,
        base_url,
        || async {
            let started = super::service::start_background().await?;
            Ok(matches!(started, super::service::Started::Running { .. }))
        },
        |wait| {
            let health = health.clone();
            async move { poll_health(&health, wait).await.map(|_| ()) }
        },
    )
    .await
}

/// Carry out `step`. `start` starts Wenlan and says whether it already
/// answers; `wait_healthy` waits up to the given time for a health answer.
async fn follow_step<S, SF, W, WF>(
    step: DaemonStep,
    base_url: &str,
    start: S,
    wait_healthy: W,
) -> anyhow::Result<()>
where
    S: FnOnce() -> SF,
    SF: std::future::Future<Output = anyhow::Result<bool>>,
    W: Fn(std::time::Duration) -> WF,
    WF: std::future::Future<Output = anyhow::Result<()>>,
{
    match step {
        DaemonStep::Open => Ok(()),
        DaemonStep::Refuse => anyhow::bail!(connect_failure_hint(base_url)),
        DaemonStep::Wait => wait_healthy(std::time::Duration::from_secs(10))
            .await
            .map_err(|_| anyhow::anyhow!(busy_line(base_url))),
        DaemonStep::Start => {
            println!("Starting Wenlan…");
            let running = start().await.map_err(|error| could_not_start(&error))?;
            if !running {
                wait_healthy(std::time::Duration::from_secs(30))
                    .await
                    .map_err(|error| could_not_start(&error))?;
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
    use super::{busy_line, daemon_step, follow_step, probe, DaemonStep, OpenInTarget, Probe};

    #[tokio::test]
    async fn a_busy_wenlan_that_stays_busy_says_so_and_is_never_started() {
        let base = "http://127.0.0.1:17999";
        let error = follow_step(
            daemon_step(Probe::Busy, true, true),
            base,
            || async { panic!("a busy Wenlan must never be started again") },
            |_| async { anyhow::bail!("still busy") },
        )
        .await
        .unwrap_err();
        assert_eq!(error.to_string(), busy_line(base));
    }

    #[tokio::test]
    async fn a_busy_wenlan_that_answers_in_time_opens() {
        follow_step(
            DaemonStep::Wait,
            "http://127.0.0.1:17999",
            || async { panic!("a busy Wenlan must never be started again") },
            |_| async { Ok(()) },
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn localhost_finds_a_listener_on_127_0_0_1() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let _keep = std::thread::spawn(move || {
            let mut held = Vec::new();
            for stream in listener.incoming().flatten() {
                held.push(stream);
            }
        });
        assert_eq!(
            probe(&format!("http://localhost:{port}")).await,
            Probe::Busy
        );
    }

    #[test]
    fn open_starts_wenlan_only_when_it_is_off_here_and_starting_is_allowed() {
        // Healthy wins over everything else.
        assert_eq!(daemon_step(Probe::Running, true, true), DaemonStep::Open);
        assert_eq!(daemon_step(Probe::Running, false, false), DaemonStep::Open);
        assert_eq!(daemon_step(Probe::Off, true, true), DaemonStep::Start);
        // WENLAN_NO_AUTOSTART, or a daemon the service does not start (another
        // computer, or another port): never started.
        assert_eq!(daemon_step(Probe::Off, true, false), DaemonStep::Refuse);
        assert_eq!(daemon_step(Probe::Off, false, true), DaemonStep::Refuse);
        assert_eq!(daemon_step(Probe::Off, false, false), DaemonStep::Refuse);
    }

    #[test]
    fn a_busy_wenlan_is_waited_for_and_never_started_again() {
        for is_service in [true, false] {
            for allowed in [true, false] {
                assert_eq!(
                    daemon_step(Probe::Busy, is_service, allowed),
                    DaemonStep::Wait
                );
            }
        }
    }

    #[tokio::test]
    async fn a_listener_that_does_not_answer_in_time_is_busy_not_off() {
        // Accepts connections and never replies, like a daemon stuck on work.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let _keep = std::thread::spawn(move || {
            let mut held = Vec::new();
            for stream in listener.incoming().flatten() {
                held.push(stream);
            }
        });
        assert_eq!(
            probe(&format!("http://127.0.0.1:{port}")).await,
            Probe::Busy
        );
    }

    #[tokio::test]
    async fn nothing_listening_is_off() {
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        assert_eq!(probe(&format!("http://127.0.0.1:{port}")).await, Probe::Off);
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
