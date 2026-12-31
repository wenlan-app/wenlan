// SPDX-License-Identifier: Apache-2.0
//! Connection recovery for the CLI's registered daemon service.

use anyhow::{Context, Result};
use std::time::{Duration, Instant};

use crate::commands::service;

pub(crate) const NO_SERVICE_HINT: &str =
    "Wenlan is not running and no background service is set up — run `wenlan start`";

/// Something answers at Wenlan's address on this computer, and it is not
/// Wenlan: another program took the port, so Wenlan itself is not running.
#[derive(Debug)]
pub struct AnotherProgram {
    base_url: String,
}

impl std::fmt::Display for AnotherProgram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Another program is using Wenlan's address, {}, so Wenlan is not running. \
             Stop that program, then run `wenlan start`.",
            self.base_url
        )
    }
}

impl std::error::Error for AnotherProgram {}

/// Wenlan on this computer took the request and closed the connection before
/// it answered, so nobody knows whether a write was done.
#[derive(Debug)]
pub struct StoppedMidway {
    pub reading: bool,
}

impl std::fmt::Display for StoppedMidway {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.reading {
            "Wenlan closed the connection before it answered. `wenlan status` says whether \
             it is running; then try again."
        } else {
            "Wenlan closed the connection before it answered, so this may not have been \
             done. `wenlan status` says whether it is running; check before you try again."
        })
    }
}

impl std::error::Error for StoppedMidway {}

/// Whether the error, or anything under it, is [`AnotherProgram`].
pub fn is_another_program(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| cause.is::<AnotherProgram>())
}

/// Ask what answers at a local `base_url`. `Some` only when something does
/// and it does not speak as Wenlan: every Wenlan answers its health check
/// with JSON that says whether its library is open. No answer, a slow or an
/// empty one, or another host is `None`, so the caller keeps the error it had.
pub(crate) async fn another_program_at(base_url: &str) -> Option<AnotherProgram> {
    if !is_local_daemon_url(base_url) {
        return None;
    }
    let base_url = base_url.trim_end_matches('/');
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        // A proxy's own answer says nothing about this computer.
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let another = match http.get(format!("{base_url}/api/health")).send().await {
        Ok(response) => response.bytes().await.is_ok_and(|body| {
            !body.is_empty() && !wenlan_types::responses::health_is_wenlans(&body)
        }),
        // Nothing there, or too slow to say what it is.
        Err(error) if error.is_connect() || error.is_timeout() => false,
        Err(_) => {
            let address = base_url.to_owned();
            tokio::task::spawn_blocking(move || answers_without_http(&address))
                .await
                .unwrap_or(false)
        }
    };
    another.then(|| AnotherProgram {
        base_url: base_url.to_owned(),
    })
}

/// Whether the first bytes sent back to an HTTP request are not HTTP (an SSH
/// or database server, say). A connection that only closes proves nothing: a
/// Wenlan that is stopping does that too.
fn answers_without_http(base_url: &str) -> bool {
    use std::io::{Read as _, Write as _};
    let Some(address) = reqwest::Url::parse(base_url)
        .ok()
        .and_then(|url| url.socket_addrs(|| None).ok())
        .and_then(|addresses| addresses.into_iter().next())
    else {
        return false;
    };
    let wait = Duration::from_secs(1);
    let Ok(mut stream) = std::net::TcpStream::connect_timeout(&address, wait) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(wait));
    // It may answer before it reads, so a failed write is not the end.
    let _ = stream.write_all(b"GET /api/health HTTP/1.0\r\n\r\n");
    let mut first = [0u8; 5];
    let mut read = 0;
    while read < first.len() {
        match stream.read(&mut first[read..]) {
            Ok(0) | Err(_) => break,
            Ok(count) => read += count,
        }
    }
    read > 0 && !b"HTTP/".starts_with(&first[..read])
}

/// Whether an anyhow error contains the transport-level connection failure.
pub fn is_connect_failure(error: &anyhow::Error) -> bool {
    connect_failure_line(error, &crate::client::origin_host_from_env()).is_some()
}

/// What to print when the daemon could not be reached: Wenlan's own sentences
/// (not running, how to start it, why a start failed) on one line, without
/// the request name and the transport error under them ("error sending
/// request", "Connection refused (os error 61)"), which tell a person
/// nothing they can act on. Only for a daemon on this computer: for another
/// host, and for any other error, `None`, so the caller prints the whole
/// chain with its cause.
pub fn connect_failure_line(error: &anyhow::Error, base_url: &str) -> Option<String> {
    let (transport, failed) = error.chain().enumerate().find_map(|(index, cause)| {
        cause
            .downcast_ref::<reqwest::Error>()
            .filter(|error| error.is_connect())
            .map(|error| (index, error))
    })?;
    // Decide from the request that failed: `wenlan login <server>` reaches a
    // team server while the daemon address is still this computer's.
    let local = is_local_daemon_url(base_url)
        && failed
            .url()
            .is_none_or(|url| is_local_daemon_url(url.as_str()));
    if !local {
        return None;
    }
    // Nothing of ours above it, or only the request name.
    if transport <= 1 {
        return Some("Wenlan is not running — `wenlan start` starts it".to_owned());
    }
    // The context right above the transport error names the request.
    let ours = (transport - 1).max(1);
    let line = error
        .chain()
        .take(ours)
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ");
    Some(line)
}

/// The one plain line for a failure that has one: Wenlan cannot be reached, or
/// a file could not be written because the disk is full or the library is not
/// this account's.
pub fn plain_line(error: &anyhow::Error, base_url: &str) -> Option<String> {
    connect_failure_line(error, base_url).or_else(|| {
        error
            .chain()
            .filter_map(|cause| cause.downcast_ref::<std::io::Error>())
            .any(|cause| cause.kind() == std::io::ErrorKind::StorageFull)
            .then(|| wenlan_types::responses::DISK_FULL.to_owned())
            .or_else(|| {
                let failure = format!("{error:#}");
                wenlan_core::pages_folder::was_refused(&failure)
                    .then(wenlan_core::config::data_root)
                    .and_then(|root| locked_library(&failure, &root))
            })
    })
}

/// What to say when `failure` is the system refusing this account a file of
/// the library at `root`.
fn locked_library(failure: &str, root: &std::path::Path) -> Option<String> {
    use wenlan_core::pages_folder::{library_refuses, locked_line, was_refused};
    (was_refused(failure) && (failure.contains(&*root.to_string_lossy()) || library_refuses(root)))
        .then(|| locked_line(root))
}

/// One line for a failure that has one, the whole chain for anything else.
pub(crate) fn display_error(error: &anyhow::Error) -> String {
    display_error_at(error, &crate::client::origin_host_from_env())
}

/// [`display_error`] for a named daemon address.
pub(crate) fn display_error_at(error: &anyhow::Error, base_url: &str) -> String {
    plain_line(error, base_url).unwrap_or_else(|| format!("{error:#}"))
}

pub(crate) fn autostart_allowed(env_no_autostart: Option<&str>, recovery_enabled: bool) -> bool {
    recovery_enabled && matches!(env_no_autostart, None | Some(""))
}

pub(crate) fn autostart_allowed_from_env(recovery_enabled: bool) -> bool {
    let env_no_autostart = std::env::var_os("WENLAN_NO_AUTOSTART")
        .filter(|value| !value.is_empty())
        .map(|_| "set");
    autostart_allowed(env_no_autostart, recovery_enabled)
}

pub(crate) fn is_local_daemon_url(base_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url) else {
        return false;
    };
    matches!(
        url.host_str(),
        Some("127.0.0.1" | "localhost" | "::1" | "[::1]")
    )
}

/// The top line of a connect failure when no automatic start was attempted.
/// The reqwest chain under it ("tcp connect error ... Connection refused")
/// says what happened; this says what to do.
pub(crate) fn connect_failure_hint(base_url: &str) -> String {
    if !is_local_daemon_url(base_url) {
        // The operating-system cause stays in the chain under this line.
        return format!(
            "cannot connect to the Wenlan daemon at {base_url} (from WENLAN_HOST) — \
             check WENLAN_HOST, or that Wenlan is running there"
        );
    }
    let mut hint = format!(
        "Wenlan is not running at {base_url} — `wenlan start` starts it; if that fails, \
         `wenlan doctor` says why"
    );
    if std::env::var_os("WENLAN_NO_AUTOSTART").is_some_and(|value| !value.is_empty()) {
        hint.push_str(" (WENLAN_NO_AUTOSTART is set, so it was not started automatically)");
    }
    hint
}

/// Wenlan was left off on purpose or never set up, so nothing was started.
/// Its sentence names the command that starts it.
#[derive(Debug)]
pub(crate) struct NotStarted(&'static str);

impl std::fmt::Display for NotStarted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for NotStarted {}

pub(crate) async fn recover(base_url: &str) -> Result<()> {
    if !is_local_daemon_url(base_url) {
        anyhow::bail!("recovery is only supported for a loopback daemon");
    }
    if service::autostart_off_marker_exists() {
        return Err(NotStarted(
            "Wenlan was switched off with `wenlan stop` — run `wenlan open` to turn it back on",
        )
        .into());
    }
    // Says so when the service is there but cannot be reached from here.
    #[cfg(target_os = "linux")]
    service::no_service_manager()?;
    if !service::registered() {
        return Err(NotStarted(NO_SERVICE_HINT).into());
    }

    eprintln!(
        "wenlan: Wenlan is not running; starting it in the background ({})…",
        service::SERVICE_LABEL
    );
    service::start_registered(false).context("start registered daemon service")?;

    let health_url = format!("{base_url}/api/health");
    poll_health(&health_url, Duration::from_secs(10)).await
}

pub(crate) async fn poll_health(url: &str, deadline: Duration) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(1))
        .build()
        .context("building daemon recovery client")?;
    let deadline_at = Instant::now() + deadline;
    loop {
        if let Ok(response) = client.get(url).send().await {
            if response.status().is_success() {
                return Ok(());
            }
        }
        let now = Instant::now();
        if now >= deadline_at {
            break;
        }
        tokio::time::sleep((deadline_at - now).min(Duration::from_millis(500))).await;
    }

    anyhow::bail!("daemon did not become healthy within {deadline:?} after start");
}

/// A refusal as a person reads it in a terminal: Wenlan's own sentence, without
/// the status and the code before it. A script, which reads no terminal, keeps
/// both, and so does a refusal that is only a code.
pub fn for_a_person(error: anyhow::Error, in_a_terminal: bool) -> anyhow::Error {
    let said = format!("{error:#}");
    let sentence = said
        .strip_prefix("Wenlan daemon returned HTTP ")
        .and_then(|rest| rest.split_once(": "))
        .and_then(|(_, reason)| reason.split_once(": "))
        .filter(|(code, _)| code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        .map(|(_, sentence)| sentence);
    match sentence {
        Some(sentence) if in_a_terminal => anyhow::anyhow!("{sentence}"),
        _ => error,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        autostart_allowed, connect_failure_hint, for_a_person, is_local_daemon_url, poll_health,
        NO_SERVICE_HINT,
    };

    #[test]
    fn ux_cli_4_a_person_reads_a_refusal_without_its_code() {
        let read = |said: &'static str, terminal| {
            for_a_person(anyhow::anyhow!(said), terminal).to_string()
        };
        let refused = "Wenlan daemon returned HTTP 403: confirm_needs_person: only the person can \
                       confirm this: on its card.";
        assert_eq!(
            read(refused, true),
            "only the person can confirm this: on its card."
        );
        // A script goes by the code, and a bare code is all there is to say.
        assert_eq!(read(refused, false), refused);
        for kept in [
            "Wenlan daemon returned HTTP 422: too_short. Not done.",
            "No page: x",
        ] {
            assert_eq!(read(kept, true), kept);
        }
    }

    /// A real refused connection, as `WenlanClient::send` gets it.
    async fn refused() -> anyhow::Error {
        anyhow::Error::new(
            reqwest::get("http://127.0.0.1:1/api/example")
                .await
                .unwrap_err(),
        )
    }

    const LOCAL: &str = "http://127.0.0.1:1";
    const GENERIC: &str = "Wenlan is not running — `wenlan start` starts it";
    const WHAT: &str = "GET http://127.0.0.1:1/api/example failed";

    fn assert_plain(line: &str) {
        for forbidden in ["os error", "/api/", " failed", "error sending request"] {
            assert!(!line.contains(forbidden), "{line}");
        }
        assert_eq!(line.lines().count(), 1, "{line}");
    }

    /// Needs no real locked folder: a refusal that names a file of the library.
    #[test]
    fn ux_cli_4_a_library_of_another_account_is_named() {
        let root = std::path::Path::new("/home/me/.wenlan");
        // What Windows says, and what the others say.
        let refused = |path| format!("creating {path}: (os error 5) (os error 13)");
        let said = super::locked_library(&refused("/home/me/.wenlan/outbox"), root).unwrap();
        assert!(said.contains("/home/me/.wenlan. If") && said.contains("`wenlan start`"));
        assert_plain(&said);
        assert_eq!(
            super::locked_library(&refused("/home/me/notes"), root),
            None
        );
        assert_eq!(
            super::locked_library("creating /home/me/.wenlan", root),
            None
        );
    }

    #[tokio::test]
    async fn ux_cli_4_connect_failure_line_for_each_chain_send_builds() {
        // No automatic start: hint, request name, transport error.
        let hint = connect_failure_hint(LOCAL);
        let no_start = refused().await.context(WHAT).context(hint.clone());
        let line = super::connect_failure_line(&no_start, LOCAL).unwrap();
        assert_eq!(line, hint);
        assert_plain(&line);

        // The start failed: what to do, why, request name, transport error.
        let did_not_come_up = refused()
            .await
            .context(WHAT)
            .context(NO_SERVICE_HINT)
            .context("the daemon did not come up on its own — run `wenlan doctor` to see why");
        let line = super::connect_failure_line(&did_not_come_up, LOCAL).unwrap();
        assert_eq!(
            line,
            format!(
                "the daemon did not come up on its own — run `wenlan doctor` to see why: {NO_SERVICE_HINT}"
            )
        );
        assert_plain(&line);

        // Started, still no answer: one sentence, request name, transport error.
        let no_answer = refused().await.context(WHAT).context(
            "the daemon was started but http://127.0.0.1:1 still does not answer — run `wenlan doctor`",
        );
        let line = super::connect_failure_line(&no_answer, LOCAL).unwrap();
        assert!(line.starts_with("the daemon was started but"), "{line}");
        assert_plain(&line);

        for error in [no_start, did_not_come_up, no_answer] {
            assert!(super::connect_failure_line(&error, "https://example.invalid").is_none());
        }
    }

    #[tokio::test]
    async fn ux_cli_4_a_bare_or_only_named_transport_error_gets_the_generic_line() {
        let bare = refused().await;
        let named = refused().await.context(WHAT);
        for error in [bare, named] {
            let line = super::connect_failure_line(&error, LOCAL).unwrap();
            assert_eq!(line, GENERIC);
            // Another host: never "Wenlan is not running"; the cause stays.
            assert!(super::connect_failure_line(&error, "https://example.invalid").is_none());
            let shown = super::display_error_at(&error, "https://example.invalid");
            assert!(!shown.contains("Wenlan is not running"), "{shown}");
            assert!(shown.contains("error sending request"), "{shown}");
        }
    }

    /// `wenlan login <server>` reaches a team server while the daemon address
    /// is still this computer's: an unreachable server is not "Wenlan is not
    /// running", and its own sentence stays.
    #[tokio::test]
    async fn ux_cli_4_a_failed_request_to_another_host_keeps_its_own_sentence() {
        // The name is pinned to a local port whose listener was just closed,
        // so the connect is refused at once with no lookup and no network,
        // while the request still names the other host. (A port that is bound
        // but never listens is not refused on macOS: the connect times out.)
        // Another test may take the freed port in between, so a request that
        // reached something is tried again on a fresh port.
        let mut error = None;
        for _ in 0..3 {
            let refused = {
                let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
                listener.local_addr().unwrap()
            };
            let result = reqwest::Client::builder()
                .no_proxy()
                .resolve("team.invalid", refused)
                .timeout(std::time::Duration::from_secs(5))
                .build()
                .unwrap()
                .post(format!(
                    "http://team.invalid:{}/auth/device",
                    refused.port()
                ))
                .send()
                .await;
            match result {
                Err(failed) if failed.is_connect() => {
                    error = Some(failed);
                    break;
                }
                other => error = other.err(),
            }
        }
        let error = error.expect("nothing listens on that port");
        assert!(error.is_connect(), "{error:?}");
        let error = anyhow::Error::new(error).context("https://team.example cannot be reached");
        assert!(super::connect_failure_line(&error, LOCAL).is_none());
        let shown = super::display_error_at(&error, LOCAL);
        assert!(
            shown.starts_with("https://team.example cannot be reached"),
            "{shown}"
        );
        assert!(!shown.contains("Wenlan is not running"), "{shown}");
    }

    #[test]
    fn ux_cli_4_a_file_that_does_not_fit_names_the_full_disk() {
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        let error = anyhow::Error::from(wenlan_core::WenlanError::from(full)).context("saving");
        assert_eq!(
            super::display_error_at(&error, LOCAL),
            wenlan_types::responses::DISK_FULL
        );
    }

    #[test]
    fn ux_cli_4_an_error_that_is_not_a_connect_failure_keeps_its_chain() {
        let error = anyhow::anyhow!("refused by Wenlan").context("saving the rule");
        assert!(super::connect_failure_line(&error, LOCAL).is_none());
        assert_eq!(
            super::display_error_at(&error, LOCAL),
            "saving the rule: refused by Wenlan"
        );
    }

    #[test]
    fn ux_cli_4_connect_failure_hint_names_the_next_command_for_a_loopback_daemon() {
        let hint = connect_failure_hint("http://127.0.0.1:1");
        assert!(
            hint.starts_with("Wenlan is not running at http://127.0.0.1:1"),
            "{hint}"
        );
        assert!(hint.contains("`wenlan start`"), "{hint}");
        let remote = connect_failure_hint("http://wenlan.example:7878");
        assert!(remote.contains("WENLAN_HOST"), "{remote}");
        assert!(remote.contains("that Wenlan is running there"), "{remote}");
        assert!(!remote.contains("wenlan start"), "{remote}");
    }
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn autostart_requires_recovery_and_no_non_empty_opt_out() {
        assert!(autostart_allowed(None, true));
        assert!(autostart_allowed(Some(""), true));
        assert!(!autostart_allowed(Some("1"), true));
        assert!(!autostart_allowed(None, false));
    }

    #[test]
    fn no_service_hint_is_actionable() {
        assert_eq!(
            NO_SERVICE_HINT,
            "Wenlan is not running and no background service is set up — run `wenlan start`"
        );
    }

    #[test]
    fn local_daemon_url_accepts_only_loopback_hosts() {
        assert!(is_local_daemon_url("http://127.0.0.1:7878"));
        assert!(is_local_daemon_url("https://localhost/api/health"));
        assert!(is_local_daemon_url("http://[::1]:7878"));
        assert!(!is_local_daemon_url("http://example.com:7878"));
        assert!(!is_local_daemon_url("http://127.0.0.1.example.com:7878"));
        assert!(!is_local_daemon_url("not a URL"));
    }

    #[tokio::test]
    async fn poll_health_respects_deadline_for_unhealthy_server() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind health stub");
        listener
            .set_nonblocking(true)
            .expect("make health stub nonblocking");
        let url = format!(
            "http://{}/api/health",
            listener.local_addr().expect("health stub address")
        );
        let stop = Arc::new(AtomicBool::new(false));
        let stop_server = Arc::clone(&stop);
        let server = thread::spawn(move || {
            while !stop_server.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream
                            .write_all(
                                b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .expect("write unhealthy response");
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("health stub accept failed: {error}"),
                }
            }
        });

        let deadline = Duration::from_secs(1);
        let started = Instant::now();
        let result = poll_health(&url, deadline).await;
        let elapsed = started.elapsed();
        stop.store(true, Ordering::Relaxed);
        server.join().expect("health stub thread");

        assert!(result.is_err(), "503 health responses must not pass");
        assert!(
            elapsed < deadline + Duration::from_secs(1),
            "poll_health exceeded its bound: {elapsed:?}"
        );
    }
}
