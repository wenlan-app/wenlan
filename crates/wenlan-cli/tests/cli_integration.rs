// SPDX-License-Identifier: Apache-2.0
//! Integration tests for the origin CLI. Offline (no daemon required).

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

mod common;

fn cli() -> Command {
    let mut command = Command::cargo_bin("wenlan").expect("origin binary built");
    command.env("WENLAN_NO_AUTOSTART", "1");
    // A session leaking in from the developer's or CI's own agent would stamp
    // (and queue) writes these tests do not expect.
    command.env_remove("WENLAN_SESSION");
    command.env_remove("CODEX_THREAD_ID");
    common::outside_ai_tools(&mut command);
    command
}

fn cli_with_isolated_runtime(runtime: &IsolatedRuntime) -> Command {
    in_isolated_runtime(cli(), runtime)
}

fn in_isolated_runtime(mut cmd: Command, runtime: &IsolatedRuntime) -> Command {
    // Prepend fake_bin to the existing PATH using the platform separator
    // (`:` on Unix, `;` on Windows). `std::env::join_paths` handles both.
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let mut entries: Vec<PathBuf> = vec![runtime.fake_bin.path().to_path_buf()];
    entries.extend(std::env::split_paths(&path_var));
    let joined = std::env::join_paths(entries).expect("join PATH entries");
    cmd.env("HOME", runtime.home.path())
        .env("USERPROFILE", runtime.home.path())
        .env("WENLAN_DATA_DIR", runtime.data.path())
        .env("WENLAN_HOST", "http://127.0.0.1:9")
        .env("WENLAN_NO_AUTOSTART", "1")
        .env_remove("WENLAN_AGENT_NAME")
        .env_remove("WENLAN_SESSION")
        .env_remove("CODEX_THREAD_ID")
        .env("WENLAN_BIND_ADDR", "127.0.0.1:9")
        .env(
            "WENLAN_TEST_TRAY_EXECUTABLE",
            runtime.fake_bin.path().join("wenlan-tray-fake"),
        )
        // Per-OS config roots (`connect claude-desktop` reads them): pin both
        // inside the isolated home so a developer's real APPDATA or
        // XDG_CONFIG_HOME can never receive a test write.
        .env(
            "APPDATA",
            runtime.home.path().join("AppData").join("Roaming"),
        )
        .env("XDG_CONFIG_HOME", runtime.home.path().join(".config"))
        .env("PATH", &joined);
    cmd
}

/// Where `connect claude-desktop` must write under the isolated runtime on
/// the OS running the test (see `cli_with_isolated_runtime` for the env).
fn claude_desktop_config_in(runtime: &IsolatedRuntime) -> PathBuf {
    let home = runtime.home.path();
    match std::env::consts::OS {
        "macos" => home.join("Library/Application Support/Claude/claude_desktop_config.json"),
        "windows" => home.join("AppData/Roaming/Claude/claude_desktop_config.json"),
        _ => home.join(".config/Claude/claude_desktop_config.json"),
    }
}

#[test]
fn background_off_rejects_another_instance_without_sending_shutdown() {
    use std::io::{Read, Write};
    let runtime = IsolatedRuntime::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0u8; 8192];
        let size = stream.read(&mut request).unwrap();
        assert!(String::from_utf8_lossy(&request[..size]).starts_with("GET /api/health "));
        let body = r#"{"status":"ok","db_initialized":true,"version":"test","data_root_identity":"different-instance"}"#;
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        drop(stream);
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
        while std::time::Instant::now() < deadline {
            match listener.accept() {
                Ok(_) => panic!("the other instance must not receive a shutdown request"),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
                Err(error) => panic!("listener failed: {error}"),
            }
        }
    });
    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_BIND_ADDR", address.to_string())
        .args(["background", "off"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "does not prove the selected data root",
        ));
    server.join().unwrap();
    assert!(!runtime.data.path().join("autostart.off").exists());
}

/// The daemon runs the icon itself now, so `stop` never touches the login item
/// an older version registered. It asks that version's helper to quit and
/// reports a clean stop even when the registration was edited by hand.
#[cfg(target_os = "linux")]
#[test]
fn stop_leaves_an_old_icon_registration_alone_and_asks_its_helper_to_quit() {
    use std::io::{Read, Write};

    let runtime = IsolatedRuntime::new();
    let root = std::fs::canonicalize(runtime.data.path()).unwrap();
    let config = runtime.home.path().join(".config/autostart");
    fs::create_dir_all(&config).unwrap();
    let name = format!("{}.desktop", icon_registration_name_for_test(&root));
    let registration = config.join(name);
    fs::write(&registration, b"[Desktop Entry]\nName=modified\n").unwrap();
    fs::write(
        root.join("tray-registration.sha256"),
        b"receipt-for-original\nold desired\n",
    )
    .unwrap();

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let body = wenlan_core::config::data_root_identity(&root).unwrap();
    let server = std::thread::spawn(move || {
        for (expected, response_body, headers) in [
            ("GET /api/health ", format!("{{\"status\":\"ok\",\"db_initialized\":true,\"version\":\"test\",\"data_root_identity\":\"{body}\"}}"), "Content-Type: application/json\r\n"),
            ("POST /api/shutdown ", String::new(), "x-wenlan-process-id: 4294967295\r\n"),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 8192];
            let size = stream.read(&mut request).unwrap();
            assert!(String::from_utf8_lossy(&request[..size]).starts_with(expected));
            write!(stream, "HTTP/1.1 200 OK\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{response_body}", response_body.len()).unwrap();
        }
    });

    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_HOST", format!("http://{address}"))
        .env("WENLAN_BIND_ADDR", address.to_string())
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .args(["stop"])
        .assert()
        .success()
        .stdout("Wenlan is stopped. It starts again with `wenlan open`.\nThere is no tray icon in this session.\n");
    server.join().unwrap();
    assert_eq!(
        fs::read(&registration).unwrap(),
        b"[Desktop Entry]\nName=modified\n"
    );
    assert!(root.join("tray.stop").is_file());
    assert!(root.join("autostart.off").is_file());
}

#[cfg(target_os = "linux")]
fn icon_registration_name_for_test(root: &Path) -> String {
    use sha2::{Digest, Sha256};
    format!(
        "wenlan-tray-{:x}",
        Sha256::digest(root.to_string_lossy().as_bytes())
    )
}

struct IsolatedRuntime {
    root: TempDir,
    home: TempDir,
    data: TempDir,
    fake_bin: TempDir,
}

impl IsolatedRuntime {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("temp root");
        let home = tempfile::tempdir_in(root.path()).expect("temp home");
        let data = tempfile::tempdir_in(root.path()).expect("temp data");
        let fake_bin = tempfile::tempdir_in(root.path()).expect("temp fake bin");
        #[cfg(target_os = "macos")]
        write_fake_launchctl(fake_bin.path());
        #[cfg(unix)]
        write_fake_tray_launcher(fake_bin.path());
        ensure_sibling_origin_server();
        ensure_sibling_origin_mcp();
        Self {
            root,
            home,
            data,
            fake_bin,
        }
    }

    #[cfg(target_os = "macos")]
    fn service_unit_path(&self) -> PathBuf {
        self.home
            .path()
            .join("Library/LaunchAgents/com.wenlan.server.plist")
    }

    #[cfg(target_os = "macos")]
    fn config_path(&self) -> PathBuf {
        self.data.path().join("config.json")
    }

    #[cfg(target_os = "macos")]
    fn root_exists(&self) -> bool {
        self.root.path().exists()
    }
}

#[cfg(unix)]
fn write_fake_tray_launcher(fake_bin: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let path = fake_bin.join("wenlan-tray-fake");
    fs::write(&path, "#!/bin/sh\nexit 0\n").expect("write fake tray launcher");
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions).unwrap();
}

/// `wenlan open` brings Wenlan up first. With autostart off it must not start
/// anything, open nothing and say why in one line.
#[test]
fn open_with_autostart_off_and_no_daemon_prints_one_hint_and_opens_nothing() {
    let runtime = IsolatedRuntime::new();

    let output = cli_with_isolated_runtime(&runtime)
        .arg("open")
        .assert()
        .failure()
        .stdout("")
        .get_output()
        .stderr
        .clone();
    let stderr = String::from_utf8(output).unwrap();
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(
        stderr.contains("`wenlan start` starts it")
            && stderr.contains("WENLAN_NO_AUTOSTART is set"),
        "{stderr}"
    );
    for forbidden in ["os error", "/api/", "reqwest", "Connection refused"] {
        assert!(!stderr.contains(forbidden), "{stderr}");
    }
    assert!(
        !runtime.data.path().join("autostart.off").exists(),
        "a refused open changes nothing in the data root"
    );
}

#[test]
fn ux_cli_4_a_command_wenlan_does_not_have_names_the_one_that_does_it() {
    let tip = |args: &[&str]| {
        let output = cli().args(args).output().unwrap();
        assert!(!output.status.success());
        String::from_utf8(output.stderr).unwrap()
    };
    assert!(tip(&["update"]).contains("tip: to update Wenlan, run `npx -y wenlan setup`"));
    assert!(tip(&["--quiet", "remember", "x"]).contains("`wenlan capture"));
    // A close spelling is still named, the closest first.
    let typo = tip(&["capure"]);
    assert!(typo.contains("'capture', 'curate'"), "{typo}");
    assert!(tip(&["memories", "list"]).contains("`wenlan memories` lists them."));
    for args in [["pages", "show", "Trip"], ["pages", "Trip", "plan"]] {
        assert!(tip(&args).contains("`wenlan pages <TITLE>` opens a page"));
    }
    assert!(!tip(&["pages", "Trip", "--print", "--resolve-id"]).contains("opens a page"));
    assert!(tip(&["backup", "now"]).contains("makes them by itself"));
    // Only the command itself: `pages update` is not an update of Wenlan.
    assert!(!tip(&["pages", "write", "--nothing", "update"]).contains("npx"));
}

#[cfg(unix)]
#[test]
fn ux_cli_4_a_reader_that_stops_early_is_not_a_crash() {
    let runtime = IsolatedRuntime::new();
    let script = runtime.root.path().join("piped.sh");
    fs::write(&script, "\"$1\" doctor | true\n").unwrap();
    in_isolated_runtime(Command::new("sh"), &runtime)
        .arg(&script)
        .arg(assert_cmd::cargo::cargo_bin("wenlan"))
        .assert()
        .success()
        .stderr("");
}

#[test]
fn ux_cli_4_a_damaged_settings_file_is_named() {
    let runtime = IsolatedRuntime::new();
    let config = runtime.data.path().join("config.json");
    fs::write(&config, "{ not json").unwrap();
    let damaged = format!("Wenlan's settings file {} is damaged", config.display());
    for command in ["status", "doctor"] {
        cli_with_isolated_runtime(&runtime)
            .args(["--format", "table", command])
            .assert()
            .success()
            .stdout(predicate::str::contains(&damaged));
    }
    cli_with_isolated_runtime(&runtime)
        .args(["setup", "--basic", "--config-only"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(&damaged));
    assert_eq!(fs::read_to_string(&config).unwrap(), "{ not json");
}

/// Another program on Wenlan's port: every connection gets `answer`.
fn another_program(answer: &'static str) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let _ = stream.read(&mut [0u8; 4096]);
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    address
}

/// What another program says is never shown as Wenlan's, and what the person
/// saves is kept until Wenlan is back.
#[test]
fn ux_cli_4_another_program_on_the_port_is_named_and_a_capture_is_kept() {
    const WEB_APP: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 13\r\nConnection: close\r\n\r\n<html></html>";
    const NOT_FOUND: &str = "HTTP/1.1 404 Not Found\r\nContent-Type: text/html\r\nContent-Length: 13\r\nConnection: close\r\n\r\n<html></html>";
    const NOT_HTTP: &str = "SSH-2.0-OpenSSH_9.6\r\n";
    const JSON_API: &str = "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: 22\r\nConnection: close\r\n\r\n{\"detail\":\"Not Found\"}";
    const JSON_ERROR: &str = "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: 21\r\nConnection: close\r\n\r\n{\"error\":\"Not Found\"}";
    const JSON_LOCKED: &str = "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: 24\r\nConnection: close\r\n\r\n{\"error\":\"Unauthorized\"}";
    const JSON_YES: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}";
    for answer in [
        WEB_APP,
        NOT_FOUND,
        NOT_HTTP,
        JSON_API,
        JSON_ERROR,
        JSON_LOCKED,
        JSON_YES,
    ] {
        let runtime = IsolatedRuntime::new();
        let address = another_program(answer);
        let run = |args: &[&str]| {
            let output = cli_with_isolated_runtime(&runtime)
                .env("WENLAN_HOST", &address)
                .args(["--format", "table"])
                .args(args)
                .output()
                .unwrap();
            let said = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                said.contains("Another program is using Wenlan's address")
                    && said.contains(&address)
                    && said.contains("`wenlan start`"),
                "{args:?} with {answer:?}: {said}"
            );
            assert!(!said.contains("<html>"), "{args:?}: {said}");
            output.status.success()
        };
        for args in [
            &["recall", "x"][..],
            &["memories"],
            &["open"],
            &["setup", "--basic", "--config-only"],
        ] {
            // Writing the settings reads nothing back from a yes.
            if answer == JSON_YES && args[0] == "setup" {
                continue;
            }
            assert!(!run(args), "{args:?} with {answer:?} must fail");
        }
        for args in [&["status"][..], &["doctor"]] {
            assert!(run(args), "{args:?} with {answer:?}");
        }
        assert!(run(&["capture", "Kept while the port was taken"]));
        let queued = fs::read_dir(runtime.data.path().join("outbox"))
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect::<String>();
        assert!(queued.contains("Kept while the port was taken"), "{queued}");
    }
}

#[test]
fn ux_cli_4_a_dash_captures_what_is_piped_in() {
    let runtime = IsolatedRuntime::new();
    cli_with_isolated_runtime(&runtime)
        .args(["capture", "-"])
        .write_stdin("The gate code changes on Monday")
        .assert()
        .success();
    let queued = fs::read_dir(runtime.data.path().join("outbox"))
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect::<String>();
    assert!(
        queued.contains("The gate code changes on Monday"),
        "{queued}"
    );
}

/// With a proxy set, as company and VPN tools do, Wenlan on this computer is
/// still asked directly.
#[test]
fn ux_cli_4_a_proxy_does_not_hide_a_wenlan_that_runs() {
    const OK: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 62\r\nConnection: close\r\n\r\n{\"status\":\"ok\",\"db_initialized\":true,\"version\":\"9.9.9-direct\"}";
    let runtime = IsolatedRuntime::new();
    let output = cli_with_isolated_runtime(&runtime)
        .env("WENLAN_HOST", another_program(OK))
        .envs(["HTTP_PROXY", "http_proxy", "ALL_PROXY"].map(|name| (name, "http://127.0.0.1:9")))
        .env_remove("NO_PROXY")
        .env_remove("no_proxy")
        .arg("status")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(said.contains("9.9.9-direct"), "{said}");
}

#[test]
fn ux_cli_4_a_wenlan_that_stops_midway_is_not_a_transport_error() {
    let runtime = IsolatedRuntime::new();
    let address = another_program("");
    let said = |args: &[&str]| {
        let output = cli_with_isolated_runtime(&runtime)
            .env("WENLAN_HOST", &address)
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        String::from_utf8(output.stderr).unwrap().trim().to_string()
    };
    assert_eq!(
        said(&["spaces", "add", "garden"]),
        "Error: Wenlan closed the connection before it answered, so this may not have been \
         done. `wenlan status` says whether it is running; check before you try again."
    );
    // A read has nothing half done.
    assert_eq!(
        said(&["recall", "garden"]),
        "Error: Wenlan closed the connection before it answered. `wenlan status` says whether \
         it is running; then try again."
    );
}

#[test]
fn connect_errors_are_one_plain_line_across_cli_commands() {
    let runtime = IsolatedRuntime::new();
    fs::write(runtime.data.path().join("person.key"), "a".repeat(64)).unwrap();
    let harmless_source = runtime.root.path().join("harmless-source");
    fs::create_dir_all(&harmless_source).unwrap();
    fs::write(harmless_source.join("note.txt"), "harmless").unwrap();
    let table: Vec<(Vec<std::ffi::OsString>, bool, bool)> = vec![
        (vec!["brief".into()], false, true),
        (vec!["recall".into(), "x".into()], false, true),
        // Saved locally instead: its own sentence, still no transport error.
        (vec!["capture".into(), "x".into()], true, false),
        (vec!["pages".into()], false, true),
        (vec!["memories".into()], false, true),
        (
            vec!["rules".into(), "adopt".into(), "--dry-run".into()],
            true,
            false,
        ),
        (vec!["rules".into(), "status".into()], false, true),
        (vec!["skills".into(), "list".into()], false, true),
        (vec!["lint".into()], false, true),
        (vec!["spaces".into(), "list".into()], false, true),
        (
            vec![
                "sources".into(),
                "add".into(),
                harmless_source.as_os_str().into(),
            ],
            false,
            true,
        ),
        (vec!["status".into(), "--quiet".into()], false, true),
        (
            vec!["connect".into(), "claude-code".into(), "--dry-run".into()],
            true,
            false,
        ),
    ];
    let forbidden = [
        "os error",
        "/api/",
        " failed",
        "starting it in the background",
        "Caused by:",
        "error sending request",
        "tcp connect error",
        "connection refused",
        "Connection refused",
    ];

    for (args, should_succeed_offline, should_print_hint) in table {
        let printable_args = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        let output = cli_with_isolated_runtime(&runtime)
            .args(&args)
            .env("WENLAN_RULESYNC", "1")
            .output()
            .expect("run CLI command");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.success(),
            should_succeed_offline,
            "unexpected exit for {printable_args:?}; stdout={stdout:?}; stderr={stderr:?}"
        );
        if should_print_hint {
            assert!(
                stderr.contains("Wenlan is not running") && stderr.contains("wenlan start"),
                "expected the start hint for {printable_args:?}; stderr={stderr:?}"
            );
        }
        if !should_succeed_offline {
            assert_eq!(
                stderr.lines().count(),
                1,
                "connect failure should be one line for {printable_args:?}: {stderr:?}"
            );
        }
        for text in forbidden {
            assert!(
                !stdout.contains(text) && !stderr.contains(text),
                "raw transport detail {text:?} leaked for {printable_args:?}; stdout={stdout:?}; stderr={stderr:?}"
            );
        }
    }
}

#[cfg(target_os = "macos")]
fn write_owned_launch_agent(runtime: &IsolatedRuntime, root: &Path) {
    let path = runtime.service_unit_path();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut environment = plist::Dictionary::new();
    environment.insert(
        "WENLAN_DATA_DIR".into(),
        plist::Value::String(root.to_string_lossy().into_owned()),
    );
    let mut dict = plist::Dictionary::new();
    dict.insert(
        "EnvironmentVariables".into(),
        plist::Value::Dictionary(environment),
    );
    dict.insert(
        "ProgramArguments".into(),
        plist::Value::Array(vec![plist::Value::String("/test/wenlan-server".into())]),
    );
    plist::Value::Dictionary(dict).to_file_xml(path).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn ownership_refusal_never_reaches_any_supervisor_control() {
    for arguments in [
        vec!["background", "off"],
        vec!["restart"],
        vec!["background", "on"],
    ] {
        let runtime = IsolatedRuntime::new();
        write_owned_launch_agent(&runtime, runtime.data.path());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let body = r#"{"status":"ok","db_initialized":true,"version":"test","data_root_identity":"other-root"}"#;
            answer_identity_probe(&listener, body);
        });
        let log = runtime.data.path().join("supervisor.log");
        cli_with_isolated_runtime(&runtime)
            .env("WENLAN_BIND_ADDR", address.to_string())
            .env("WENLAN_TEST_LAUNCHCTL_LOG", &log)
            .args(&arguments)
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "does not prove the selected data root",
            ));
        server.join().unwrap();
        // `background on` reads launchd's job state (`launchctl print`)
        // before the shutdown that refuses here, so a refused install never
        // leaves the service down. Reading is not control: no bootstrap,
        // bootout, kickstart or other launchctl verb may run.
        let calls = fs::read_to_string(&log).unwrap_or_default();
        assert!(
            calls.lines().all(|call| call.starts_with("print ")),
            "{arguments:?} reached launchctl control: {calls}"
        );
        assert!(!runtime.data.path().join("autostart.off").exists());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn legacy_or_foreign_registration_refuses_control_even_without_a_listener() {
    for legacy in [false, true] {
        let runtime = IsolatedRuntime::new();
        let other = tempfile::tempdir().unwrap();
        write_owned_launch_agent(&runtime, other.path());
        if legacy {
            let mut value = plist::Value::from_file(runtime.service_unit_path()).unwrap();
            value
                .as_dictionary_mut()
                .unwrap()
                .remove("EnvironmentVariables");
            value.to_file_xml(runtime.service_unit_path()).unwrap();
        }
        let log = runtime.data.path().join("supervisor.log");
        cli_with_isolated_runtime(&runtime)
            .env("WENLAN_TEST_LAUNCHCTL_LOG", &log)
            .args(["background", "off"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("Refusing lifecycle control"));
        assert!(fs::read_to_string(&log).unwrap_or_default().is_empty());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_refused_start_leaves_the_icon_choice_as_it_was() {
    for already_hidden in [false, true] {
        let runtime = IsolatedRuntime::new();
        let other = tempfile::tempdir().unwrap();
        write_owned_launch_agent(&runtime, other.path());
        let marker = runtime.data.path().join("icon.off");
        if already_hidden {
            fs::write(&marker, "").unwrap();
        }
        for arguments in [vec!["start", "--no-menubar"], vec!["start"]] {
            cli_with_isolated_runtime(&runtime)
                .args(&arguments)
                .assert()
                .failure()
                .stderr(predicate::str::contains("Refusing lifecycle control"));
            assert_eq!(marker.exists(), already_hidden, "{arguments:?}");
        }
    }
}

/// A daemon that answers every health probe for `root`, for as long as the
/// test runs. Returns its base URL.
#[cfg(target_os = "macos")]
fn spawn_health_daemon(root: &Path) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind health daemon");
    let address = listener.local_addr().expect("health daemon address");
    serve_health(root, listener);
    format!("http://{address}")
}

/// A daemon that is not there until `launchctl kickstart` shows in `log`: a
/// start that finds it already answering would be wrong to kickstart anything.
#[cfg(target_os = "macos")]
fn spawn_health_daemon_after_kickstart(root: &Path, log: &Path) -> String {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("reserve a port")
        .local_addr()
        .expect("reserved address")
        .port();
    let (root, log) = (root.to_path_buf(), log.to_path_buf());
    std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while !fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .any(|line| line.starts_with("kickstart gui/"))
        {
            if std::time::Instant::now() > deadline {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", port)) {
            serve_health(&root, listener);
        }
    });
    format!("http://127.0.0.1:{port}")
}

#[cfg(target_os = "macos")]
fn serve_health(root: &Path, listener: std::net::TcpListener) {
    use std::io::{BufRead, BufReader, Write};
    let body = lifecycle_health_body(root);
    std::thread::spawn(move || {
        while let Ok((stream, _)) = listener.accept() {
            let mut reader = BufReader::new(stream);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line == "\r\n" || line.is_empty() {
                    break;
                }
            }
            let _ = reader.get_mut().write_all(
                format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes(),
            );
        }
    });
}

/// `stop` leaves the macOS job loaded and not running, and installing refuses
/// to replace a loaded job. So the next start (the one `wenlan open` runs too)
/// kickstarts that job the way `restart` does, and clears the stop marker.
#[cfg(target_os = "macos")]
#[test]
fn start_after_stop_kickstarts_the_loaded_job_instead_of_replacing_it() {
    let runtime = IsolatedRuntime::new();
    write_owned_launch_agent(&runtime, runtime.data.path());
    fs::write(runtime.data.path().join("autostart.off"), b"").unwrap();
    let log = runtime.data.path().join("start_launchctl.log");
    let base_url = spawn_health_daemon_after_kickstart(runtime.data.path(), &log);

    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_HOST", &base_url)
        .env("WENLAN_BIND_ADDR", bind_addr_from_stub_host(&base_url))
        .env("WENLAN_TEST_LAUNCHCTL_LOG", &log)
        .env("WENLAN_TEST_LAUNCHCTL_LOADED_ROOT", runtime.data.path())
        .arg("start")
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "Wenlan is running at {base_url}"
        )));

    let calls = fs::read_to_string(&log).unwrap_or_default();
    assert!(
        calls.lines().any(|line| line.starts_with("kickstart gui/")),
        "a loaded job is kickstarted; launchctl calls were:\n{calls}"
    );
    for replaced in ["bootstrap ", "bootout ", "unload ", "load "] {
        assert!(
            !calls.lines().any(|line| line.starts_with(replaced)),
            "a loaded job is never replaced ({replaced}); launchctl calls were:\n{calls}"
        );
    }
    assert!(
        !runtime.data.path().join("autostart.off").exists(),
        "an explicit start clears the stop marker"
    );
}

/// `wenlan start` while Wenlan already runs: the registered daemon answers, so
/// it is reported as running at once. Nothing is kickstarted or replaced (a
/// loaded job that runs would fail the wait for it to stop), and the icon the
/// daemon shows is not asked to quit: the test holds the helper lock the way
/// the daemon's own helper does, and a stop request would wait on it.
#[cfg(target_os = "macos")]
#[test]
fn start_while_wenlan_runs_reports_it_at_once_and_leaves_the_icon_alone() {
    let runtime = IsolatedRuntime::new();
    write_owned_launch_agent(&runtime, runtime.data.path());
    let log = runtime.data.path().join("running_launchctl.log");
    let base_url = spawn_health_daemon(runtime.data.path());
    let _helper = hold_icon_lock(&runtime, "tray-helper.lock");

    let output = cli_with_isolated_runtime(&runtime)
        .timeout(std::time::Duration::from_secs(12))
        .env("WENLAN_HOST", &base_url)
        .env("WENLAN_BIND_ADDR", bind_addr_from_stub_host(&base_url))
        .env("WENLAN_TEST_LAUNCHCTL_LOG", &log)
        .env("WENLAN_TEST_LAUNCHCTL_LOADED_ROOT", runtime.data.path())
        .env("WENLAN_TEST_LAUNCHCTL_STATE", "running")
        .env("WENLAN_TEST_LAUNCHCTL_PID", "12345")
        .arg("start")
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "Wenlan is running at {base_url}"
        )))
        .get_output()
        .stderr
        .clone();
    assert_eq!(String::from_utf8(output).unwrap(), "");

    let calls = fs::read_to_string(&log).unwrap_or_default();
    for changed in ["kickstart ", "bootstrap ", "bootout ", "unload ", "load "] {
        assert!(
            !calls.lines().any(|line| line.starts_with(changed)),
            "a running daemon is left as it is ({changed}); launchctl calls were:\n{calls}"
        );
    }
    assert!(!runtime.data.path().join("tray.stop").exists());
}

/// `wenlan open` starts the service, not whatever `WENLAN_HOST` points at: an
/// address other than the configured one gets the connect hint and nothing
/// else, even with autostart allowed.
#[cfg(target_os = "macos")]
#[test]
fn open_does_not_start_the_service_for_a_daemon_on_another_port() {
    let runtime = IsolatedRuntime::new();
    let log = runtime.data.path().join("open_launchctl.log");

    let output = cli_with_isolated_runtime(&runtime)
        .env_remove("WENLAN_NO_AUTOSTART")
        .env("WENLAN_HOST", "http://127.0.0.1:9")
        .env("WENLAN_BIND_ADDR", "127.0.0.1:10")
        .env("WENLAN_TEST_LAUNCHCTL_LOG", &log)
        .arg("open")
        .assert()
        .failure()
        .stdout("")
        .get_output()
        .stderr
        .clone();
    let stderr = String::from_utf8(output).unwrap();
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(
        stderr.contains("Wenlan is not running at http://127.0.0.1:9")
            && stderr.contains("`wenlan start` starts it"),
        "{stderr}"
    );
    assert!(
        fs::read_to_string(&log).unwrap_or_default().is_empty(),
        "nothing was asked of launchd"
    );
    assert!(!runtime.service_unit_path().exists());
}

#[cfg(target_os = "macos")]
fn write_fake_launchctl(fake_bin: &Path) {
    let path = fake_bin.join("launchctl");
    fs::write(&path, r#"#!/bin/sh
if [ -n "$WENLAN_TEST_LAUNCHCTL_LOG" ]; then printf '%s\n' "$*" >> "$WENLAN_TEST_LAUNCHCTL_LOG"; fi
case "$1" in
  print)
    if [ -n "$WENLAN_TEST_LAUNCHCTL_PRINT_EXIT" ]; then exit "$WENLAN_TEST_LAUNCHCTL_PRINT_EXIT"; fi
    if [ -z "$WENLAN_TEST_LAUNCHCTL_LOADED_ROOT" ]; then exit 113; fi
    printf '%s\n' 'service = {' "state = ${WENLAN_TEST_LAUNCHCTL_STATE:-not running}" 'arguments = {' '/test/wenlan-server' '}' 'environment = {' "WENLAN_DATA_DIR => $WENLAN_TEST_LAUNCHCTL_LOADED_ROOT" '}' '}'
    if [ -n "$WENLAN_TEST_LAUNCHCTL_PID" ]; then printf 'pid = %s\n' "$WENLAN_TEST_LAUNCHCTL_PID"; fi
    ;;
  managername) printf '%s\n' "${WENLAN_TEST_LAUNCHCTL_MANAGER:-Background}" ;;
  *) exit 0 ;;
esac
"#).expect("write fake launchctl");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions).unwrap();
    }
}

#[cfg(unix)]
fn lifecycle_health_body(root: &Path) -> String {
    serde_json::json!({"status":"ok", "db_initialized":true, "version":"test", "data_root_identity":wenlan_core::config::data_root_identity(root).unwrap()}).to_string()
}

#[cfg(unix)]
fn answer_identity_probe(listener: &std::net::TcpListener, body: &str) {
    use std::io::{BufRead, BufReader, Write};
    let (stream, _) = listener.accept().expect("accept instance identity probe");
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    reader.read_line(&mut request).unwrap();
    assert!(request.starts_with("GET /api/health "), "{request}");
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line == "\r\n" || line.is_empty() {
            break;
        }
    }
    reader.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).unwrap();
}

#[cfg(target_os = "macos")]
fn spawn_shutdown_stub(root: &Path) -> (String, std::sync::mpsc::Receiver<String>) {
    spawn_shutdown_stub_response("200 OK", "shutting down", root)
}

#[cfg(target_os = "macos")]
fn spawn_shutdown_failure_stub(root: &Path) -> (String, std::sync::mpsc::Receiver<String>) {
    spawn_shutdown_stub_response("500 Internal Server Error", "", root)
}

#[cfg(target_os = "macos")]
fn spawn_respawning_shutdown_stub(root: &Path) -> String {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    let identity_body = lifecycle_health_body(root);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind respawning shutdown stub");
    let address = listener.local_addr().expect("respawning stub address");
    thread::spawn(move || {
        answer_identity_probe(&listener, &identity_body);
        let (stream, _) = listener.accept().expect("accept shutdown request");
        let mut reader = BufReader::new(stream);
        let mut request_line = String::new();
        reader
            .read_line(&mut request_line)
            .expect("read shutdown request line");
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).expect("read shutdown header");
            if line == "\r\n" || line.is_empty() {
                break;
            }
        }
        reader
            .get_mut()
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\nConnection: close\r\n\r\nshutting down",
            )
            .expect("write shutdown response");
        drop(reader);
        drop(listener);

        thread::sleep(std::time::Duration::from_millis(400));
        let restarted = TcpListener::bind(address).expect("rebind respawned daemon stub");
        let (health, _) = restarted
            .accept()
            .expect("accept health probe after respawn");
        let mut health_reader = BufReader::new(health);
        let mut request_line = String::new();
        health_reader
            .read_line(&mut request_line)
            .expect("read respawned health request line");
        loop {
            let mut line = String::new();
            health_reader
                .read_line(&mut line)
                .expect("read respawned health header");
            if line == "\r\n" || line.is_empty() {
                break;
            }
        }
        health_reader
            .get_mut()
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}",
            )
            .expect("write respawned health response");
    });
    format!("http://{address}")
}

#[cfg(target_os = "macos")]
fn spawn_hanging_health_probe_stub(root: &Path) -> String {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    let identity_body = lifecycle_health_body(root);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind slow-closing shutdown stub");
    let address = listener.local_addr().expect("slow-closing stub address");
    thread::spawn(move || {
        answer_identity_probe(&listener, &identity_body);
        let (stream, _) = listener.accept().expect("accept shutdown request");
        let mut reader = BufReader::new(stream);
        let mut request_line = String::new();
        reader
            .read_line(&mut request_line)
            .expect("read shutdown request line");
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).expect("read shutdown header");
            if line == "\r\n" || line.is_empty() {
                break;
            }
        }
        reader
            .get_mut()
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\nConnection: close\r\n\r\nshutting down",
            )
            .expect("write shutdown response");
        drop(reader);

        // A real server can stop servicing health requests before its socket
        // is fully closed. Hold one accepted probe open long enough for the
        // client's per-request timeout, then close the listener for real.
        let (health, _) = listener.accept().expect("accept transient health probe");
        thread::sleep(std::time::Duration::from_millis(2_200));
        drop(health);
        drop(listener);
    });
    format!("http://{address}")
}

#[cfg(unix)]
fn spawn_keepalive_shutdown_stub(root: &Path) -> (String, std::sync::mpsc::Receiver<bool>) {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    let identity_body = lifecycle_health_body(root);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind keepalive shutdown stub");
    let address = listener.local_addr().expect("keepalive stub address");
    let (close_header_tx, close_header_rx) = mpsc::channel();
    thread::spawn(move || {
        answer_identity_probe(&listener, &identity_body);
        let (stream, _) = listener.accept().expect("accept shutdown request");
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(12)))
            .expect("set keepalive stub timeout");
        let mut reader = BufReader::new(stream);

        let read_request =
            |reader: &mut BufReader<std::net::TcpStream>| -> Option<(String, Vec<String>)> {
                let mut request_line = String::new();
                match reader.read_line(&mut request_line) {
                    Ok(0) => return None,
                    Ok(_) => {}
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::ConnectionReset
                                | std::io::ErrorKind::ConnectionAborted
                                | std::io::ErrorKind::UnexpectedEof
                        ) =>
                    {
                        return None;
                    }
                    Err(error) => panic!("read keepalive request line: {error}"),
                }
                let mut headers = Vec::new();
                loop {
                    let mut line = String::new();
                    reader
                        .read_line(&mut line)
                        .expect("read keepalive request header");
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    headers.push(line);
                }
                Some((request_line, headers))
            };

        let (shutdown, shutdown_headers) = read_request(&mut reader).expect("shutdown request");
        assert_eq!(shutdown, "POST /api/shutdown HTTP/1.1\r\n");
        let close_requested = shutdown_headers.iter().any(|header| {
            header.split_once(':').is_some_and(|(name, value)| {
                name.eq_ignore_ascii_case("connection")
                    && value.trim().eq_ignore_ascii_case("close")
            })
        });
        close_header_tx
            .send(close_requested)
            .expect("report shutdown connection header");

        if close_requested {
            // Hyper 1.x marks an HTTP/1.1 connection non-persistent when the
            // request carries `Connection: close`, then closes it after the
            // response. Model that server contract instead of leaving a raw
            // TCP socket alive in a state Hyper would never expose.
            reader
                .get_mut()
                .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
                .expect("write closing shutdown response");
            drop(reader);
            drop(listener);
            return;
        }

        reader
            .get_mut()
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            .expect("write shutdown response");

        // Model hyper graceful shutdown: stop accepting fresh connections,
        // but keep the already-open HTTP/1.1 connection alive until its client
        // releases it. Reusing this connection for health probes prevents the
        // server from ever reaching its process-exit path.
        drop(listener);
        while let Some((request, _)) = read_request(&mut reader) {
            assert_eq!(request, "GET /api/health HTTP/1.1\r\n");
            reader
                .get_mut()
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\n\r\n{\"status\":\"ok\"}")
                .expect("write keepalive health response");
        }
    });
    (format!("http://{address}"), close_header_rx)
}

#[cfg(target_os = "macos")]
fn spawn_shutdown_stub_response(
    status: &'static str,
    body: &'static str,
    root: &Path,
) -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    let identity_body = lifecycle_health_body(root);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind shutdown stub");
    let base = format!(
        "http://{}",
        listener.local_addr().expect("shutdown stub address")
    );
    let (sent, received) = mpsc::channel();
    thread::spawn(move || {
        answer_identity_probe(&listener, &identity_body);
        let (stream, _) = listener.accept().expect("accept shutdown request");
        let mut reader = BufReader::new(stream);
        let mut request_line = String::new();
        reader
            .read_line(&mut request_line)
            .expect("read shutdown request line");
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).expect("read shutdown header");
            if line == "\r\n" || line.is_empty() {
                break;
            }
        }
        sent.send(request_line).expect("record shutdown request");
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        reader
            .get_mut()
            .write_all(response.as_bytes())
            .expect("write shutdown response");
    });
    (base, received)
}

// A restart-cycle daemon models launchd across `wenlan restart`: it answers the
// shutdown POST, closes its listener, and only re-listens once a start/kickstart
// verb lands in the fake launchctl log after that close -- the same "does not
// come back until told to" behavior a real KeepAlive job has.
#[cfg(target_os = "macos")]
fn spawn_restart_cycle_daemon(log_path: PathBuf, root: &Path) -> String {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    let identity_body = lifecycle_health_body(root);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind restart cycle daemon");
    let address = listener.local_addr().expect("restart cycle daemon address");
    thread::spawn(move || {
        answer_identity_probe(&listener, &identity_body);
        let (stream, _) = listener.accept().expect("accept shutdown request");
        let mut reader = BufReader::new(stream);
        let mut request_line = String::new();
        reader
            .read_line(&mut request_line)
            .expect("read shutdown request line");
        assert!(
            request_line.starts_with("POST /api/shutdown"),
            "expected a shutdown request, got {request_line:?}"
        );
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).expect("read shutdown header");
            if line == "\r\n" || line.is_empty() {
                break;
            }
        }
        reader
            .get_mut()
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\nConnection: close\r\n\r\nshutting down",
            )
            .expect("write shutdown response");
        // Mark how much of the launchctl log exists right now: everything after
        // this point is what restart()'s start step produces, so the daemon
        // must not come back before that.
        let offset = fs::metadata(&log_path).map(|m| m.len()).unwrap_or(0);
        drop(reader);
        drop(listener);

        loop {
            let contents = fs::read_to_string(&log_path).unwrap_or_default();
            if contents.len() as u64 > offset {
                let started = contents[offset as usize..]
                    .lines()
                    .any(|line| line.starts_with("bootstrap ") || line.starts_with("kickstart "));
                if started {
                    break;
                }
            }
            thread::sleep(std::time::Duration::from_millis(20));
        }

        let restarted = TcpListener::bind(address).expect("rebind restart cycle daemon");
        while let Ok((health, _)) = restarted.accept() {
            let mut health_reader = BufReader::new(health);
            let mut request_line = String::new();
            if health_reader.read_line(&mut request_line).is_err() {
                continue;
            }
            loop {
                let mut line = String::new();
                if health_reader.read_line(&mut line).is_err() || line == "\r\n" || line.is_empty()
                {
                    break;
                }
            }
            let _ = health_reader.get_mut().write_all(
                format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", identity_body.len(), identity_body).as_bytes(),
            );
        }
    });
    format!("http://{address}")
}

#[cfg(target_os = "macos")]
fn restart_health_probe_ok(base_url: &str) -> bool {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    let host = bind_addr_from_stub_host(base_url);
    let Ok(mut stream) = TcpStream::connect(host) else {
        return false;
    };
    let request = format!("GET /api/health HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut response = String::new();
    if stream.read_to_string(&mut response).is_err() {
        return false;
    }
    response.starts_with("HTTP/1.1 200")
}

// Every caller is a launchd/unix background-lifecycle test, so on Windows this
// is dead code and `-D warnings` fails the whole `cli_integration` target. CI's
// lint job runs on Linux, so nothing caught it: `cargo clippy --workspace
// --all-targets -- -D warnings` -- what the pre-push hook runs -- could not pass
// on Windows at all.
#[cfg(unix)]
fn bind_addr_from_stub_host(host: &str) -> &str {
    host.strip_prefix("http://")
        .expect("shutdown stub host must use http")
}

fn write_fake_command(fake_bin: &Path, name: &str) {
    #[cfg(unix)]
    {
        let path = fake_bin.join(name);
        fs::write(
            &path,
            "#!/bin/sh\nprintf '%s' \"${0##*/}\" >> \"$WENLAN_TEST_CLI_LOG\"\nfor arg in \"$@\"; do printf '\\t%s' \"$arg\" >> \"$WENLAN_TEST_CLI_LOG\"; done\nprintf '\\n' >> \"$WENLAN_TEST_CLI_LOG\"\nexit 0\n",
        )
        .expect("write fake command");
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&path)
            .expect("fake command metadata")
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms).expect("chmod fake command");
    }
    #[cfg(windows)]
    {
        // Windows PATH lookup honors PATHEXT; .cmd is in the default list.
        // The .cmd file appends `name<TAB>arg1<TAB>arg2...<LF>` to the log so
        // the Unix-side regression assertion keeps comparing the same shape.
        let path = fake_bin.join(format!("{name}.cmd"));
        // %~n0 = batch script basename (without extension). Loop %%i over args.
        let script = format!(
            "@echo off\r\n\
             setlocal enableextensions enabledelayedexpansion\r\n\
             set \"LINE={name}\"\r\n\
             :loop\r\n\
             if \"%~1\"==\"\" goto done\r\n\
             set \"LINE=!LINE!\t%~1\"\r\n\
             shift\r\n\
             goto loop\r\n\
             :done\r\n\
             >>\"%WENLAN_TEST_CLI_LOG%\" echo(!LINE!\r\n\
             exit /b 0\r\n"
        );
        fs::write(&path, script).expect("write fake .cmd");
    }
}

fn ensure_sibling_origin_server() {
    let origin_bin = assert_cmd::cargo::cargo_bin("wenlan");
    let server = origin_bin
        .parent()
        .expect("origin binary has parent")
        .join("wenlan-server");
    if !server.exists() {
        fs::write(&server, "#!/bin/sh\nexit 0\n").expect("write fake origin-server sibling");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&server)
                .expect("fake origin-server metadata")
                .permissions();
            perms.set_mode(0o755);
            fs::set_permissions(server, perms).expect("chmod fake origin-server");
        }
    }
}

fn ensure_sibling_origin_mcp() {
    let path = origin_mcp_sibling();
    if !path.exists() {
        fs::write(&path, "#!/bin/sh\nexit 0\n").expect("write fake origin-mcp sibling");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&path)
                .expect("fake origin-mcp metadata")
                .permissions();
            perms.set_mode(0o755);
            fs::set_permissions(path, perms).expect("chmod fake origin-mcp");
        }
    }
}

fn origin_mcp_sibling() -> PathBuf {
    let origin_bin = assert_cmd::cargo::cargo_bin("wenlan");
    origin_bin
        .parent()
        .expect("origin binary has parent")
        .join("wenlan-mcp")
}

fn origin_mcp_sibling_arg() -> String {
    origin_mcp_sibling().display().to_string()
}

#[test]
fn top_level_help() {
    cli()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Tell one agent, and the others know it.",
        ))
        .stdout(predicate::str::contains("\nStart:\n"))
        .stdout(predicate::str::contains("\nDaily:\n"))
        .stdout(predicate::str::contains("\nTeam:\n"))
        .stdout(predicate::str::contains(
            "\nEverything else: wenlan help all\n",
        ))
        .stdout(predicate::str::contains("\n  setup "))
        .stdout(predicate::str::contains("\n  init "))
        .stdout(predicate::str::contains("\n  start ").not())
        .stdout(predicate::str::contains("\nOptions:").not())
        .stdout(predicate::str::contains("\n  steep ").not())
        .stdout(predicate::str::contains("\n  search ").not())
        .stdout(predicate::str::contains("\n  sweep ").not())
        .stdout(predicate::str::contains("\n  agents ").not());
}

/// The short help fits a window of 80 by 24, with a line left for the prompt.
#[test]
fn ux_cli_2_the_short_help_fits_one_screen() {
    let out = cli().arg("--help").assert().success();
    let help = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    let long: Vec<&str> = help.lines().filter(|l| l.chars().count() > 80).collect();
    assert!(long.is_empty(), "{long:?}");
    assert!(help.lines().count() < 24, "{help}");
}

/// UX-CLI-14: `open` is the first command `wenlan --help` lists.
#[test]
fn ux_cli_14_open_is_the_first_command_in_the_short_help() {
    let out = cli()
        .arg("--help")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let help = String::from_utf8(out).unwrap();
    let first = help
        .lines()
        .find(|line| line.starts_with("  ") && !line.trim().is_empty())
        .expect("the short help lists commands");
    assert_eq!(first.split_whitespace().next(), Some("open"), "{help}");
}

#[test]
fn version_flag() {
    cli()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains("wenlan"));
}

#[test]
fn each_subcommand_has_help() {
    for sub in [
        "status",
        "recall",
        "brief",
        "capture",
        "memories",
        "about-you",
        "agents",
        "setup",
        "tool",
        "start",
        "stop",
        "background",
        "restart",
        "doctor",
        "models",
        "keys",
        "connect",
        "sources",
        "outbox",
        "entities",
        "export",
        "wiki",
    ] {
        cli().args([sub, "--help"]).assert().success();
    }
}

#[test]
fn memories_help_shows_pending_filter() {
    cli()
        .args(["memories", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--pending"));
}

#[test]
fn removed_top_level_commands_are_not_advertised() {
    let output = cli()
        .arg("--help")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let help = String::from_utf8(output).expect("help is utf8");
    for removed in [
        "install",
        "uninstall",
        "mcp",
        "store",
        "list",
        "space",
        "model",
        "key",
        "reranker",
        "ingest",
    ] {
        let advertised: Vec<&str> = help
            .lines()
            .filter_map(|line| line.strip_prefix("  "))
            .filter_map(|line| line.split_whitespace().next())
            .collect();
        assert!(
            !advertised.contains(&removed),
            "removed command advertised: {removed}\n{help}"
        );
    }
}

#[test]
fn connect_command_has_help() {
    for args in [
        &["connect", "--help"][..],
        &["connect", "claude-code", "--help"][..],
    ] {
        cli().args(args).assert().success();
    }
}

#[test]
fn entities_subcommands_have_help() {
    for args in [
        &["entities", "merge", "--help"][..],
        &["entities", "alias", "--help"][..],
        &["entities", "list", "--help"][..],
        &["entities", "archive", "--help"][..],
        &["entities", "restore", "--help"][..],
    ] {
        cli().args(args).assert().success();
    }
}

#[test]
fn entities_commands_require_arguments() {
    cli()
        .args(["entities", "merge", "Alicia"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--into"));

    cli()
        .args(["entities", "alias", "Alicia"])
        .assert()
        .failure();

    cli().args(["entities", "archive"]).assert().failure();
    cli().args(["entities", "restore"]).assert().failure();
    cli()
        .args(["entities", "list", "--status", "bogus"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "detected, established, or archived",
        ));
}

#[test]
fn entities_list_posts_the_filters_and_prints_a_table() {
    let body = serde_json::json!({
        "entities": [{
            "id": "ent_1",
            "name": "Alicia",
            "entity_type": "person",
            "confirmed": true,
            "created_at": 1,
            "updated_at": 2,
            "memory_count": 4,
            "status": "established"
        }],
        "total": 1
    })
    .to_string();
    let (host, requests) = common::spawn_stub(vec![("POST /api/memory/entities/query", body)]);

    let output = cli()
        .env("WENLAN_HOST", &host)
        .args([
            "entities",
            "list",
            "--type",
            "person",
            "--status",
            "established",
            "--query",
            "ali",
            "--limit",
            "5",
            "--format",
            "table",
        ])
        .output()
        .expect("run entities list");
    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("ent_1"), "{stdout}");
    assert!(stdout.contains("Alicia"), "{stdout}");
    assert!(stdout.contains("person"), "{stdout}");
    assert!(stdout.contains("established"), "{stdout}");

    let (_, sent) = requests.recv().expect("one request");
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent["entity_type"], "person");
    assert_eq!(sent["status"], "established");
    assert_eq!(sent["query"], "ali");
    assert_eq!(sent["limit"], 5);
}

#[test]
fn entities_archive_dry_run_names_what_would_change() {
    let body = serde_json::json!({
        "count": 1,
        "entity_ids": ["ent_1"],
        "dry_run": true
    })
    .to_string();
    let (host, requests) = common::spawn_stub(vec![("POST /api/memory/entities/archive", body)]);

    let output = cli()
        .env("WENLAN_HOST", &host)
        .args([
            "entities",
            "archive",
            "ent_1",
            "ent_2",
            "--dry-run",
            "--format",
            "table",
        ])
        .output()
        .expect("run entities archive");
    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Would archive ent_1"), "{stdout}");
    assert!(stdout.contains("Skipped ent_2"), "{stdout}");
    assert!(stdout.contains("Would archive 1 entity."), "{stdout}");

    let (_, sent) = requests.recv().expect("one request");
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent["ids"], serde_json::json!(["ent_1", "ent_2"]));
    assert_eq!(sent["dry_run"], true);
}

#[test]
fn ux_cli_4_a_refused_entity_command_shows_only_wenlans_sentence() {
    let entity = serde_json::json!({
        "entity": {
            "id": "ent_1",
            "name": "Alicia",
            "entity_type": "person",
            "space": null,
            "source_agent": null,
            "confidence": null,
            "confirmed": true,
            "created_at": 1,
            "updated_at": 1
        },
        "observations": [],
        "relations": []
    })
    .to_string();
    let (host, _requests) = common::spawn_stub(vec![
        ("GET /api/memory/entities/ent_1", entity),
        (
            "POST /api/memory/entities/ent_1/aliases",
            "409:{\"error\":\"alias ali is already owned by entity ent_2\"}".to_string(),
        ),
    ]);

    cli()
        .env("WENLAN_HOST", &host)
        .args(["entities", "alias", "ent_1", "ali"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "alias ali is already owned by entity ent_2",
        ))
        .stderr(predicate::str::contains("409").not())
        .stderr(predicate::str::contains(&host).not());
}

#[test]
fn connect_claude_code_dry_run_explains_tools_only() {
    let runtime = IsolatedRuntime::new();

    cli_with_isolated_runtime(&runtime)
        .args(["connect", "claude-code", "--dry-run"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "claude mcp add -s user wenlan -- {} --agent-name claude-code --tool-profile daily --origin-url http://127.0.0.1:9",
            origin_mcp_sibling_arg()
        )))
        .stdout(predicate::str::contains("claude mcp remove -s user origin"))
        .stdout(predicate::str::contains("MCP tools only"))
        .stdout(predicate::str::contains("/brief"))
        .stdout(predicate::str::contains("/handoff"))
        .stdout(predicate::str::contains("/wenlan"))
        // `/distill` was folded into `/wenlan steep`; the note names no
        // command that no longer exists.
        .stdout(predicate::str::contains("/distill").not());
}

/// Each native client gets `wenlan` added with its own `--agent-name`, and
/// only THEN the pre-rename `origin` entry removed, in the scope the old CLI
/// added it to. The `wenlan` entry itself is never removed (a remove-then-add
/// would leave nothing behind if the add failed).
#[test]
fn connect_native_clients_add_named_entry_then_retire_legacy_origin() {
    let wenlan_mcp = origin_mcp_sibling_arg();
    let cases = [
        (
            "claude-code",
            "claude",
            format!(
                "claude\tmcp\tadd\t-s\tuser\twenlan\t--\t{wenlan_mcp}\t--agent-name\tclaude-code\t--tool-profile\tdaily\t--origin-url\thttp://127.0.0.1:9\n\
                 claude\tmcp\tremove\t-s\tuser\torigin\n"
            ),
        ),
        (
            "codex",
            "codex",
            format!(
                "codex\tmcp\tadd\twenlan\t--\t{wenlan_mcp}\t--agent-name\tcodex\t--tool-profile\tdaily\t--origin-url\thttp://127.0.0.1:9\n\
                 codex\tmcp\tremove\torigin\n"
            ),
        ),
        (
            "gemini",
            "gemini",
            format!(
                "gemini\tmcp\tadd\t-s\tuser\twenlan\t{wenlan_mcp}\t--agent-name\tgemini-cli\t--tool-profile\tdaily\t--origin-url\thttp://127.0.0.1:9\n\
                 gemini\tmcp\tremove\t-s\tuser\torigin\n"
            ),
        ),
    ];

    for (client, binary, expected_log) in cases {
        let runtime = IsolatedRuntime::new();
        write_fake_command(runtime.fake_bin.path(), binary);
        let log = runtime.root.path().join(format!("{client}.log"));

        cli_with_isolated_runtime(&runtime)
            .env("WENLAN_TEST_CLI_LOG", &log)
            .args(["connect", client])
            .assert()
            .success()
            .stdout(predicate::str::contains("Configured Wenlan MCP"));

        // .cmd shells on Windows write CRLF line endings; the Unix shell
        // script writes LF. Normalize before the byte-for-byte compare.
        let actual = fs::read_to_string(log)
            .expect("fake client log")
            .replace("\r\n", "\n");
        assert_eq!(actual, expected_log.as_str());
    }
}

/// A fake AI tool whose `mcp add` says the entry is already there, as
/// `claude mcp add` does the second time.
#[cfg(unix)]
fn write_fake_command_that_already_has_it(fake_bin: &Path, name: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = fake_bin.join(name);
    fs::write(
        &path,
        "#!/bin/sh\nif [ \"$2\" = add ]; then echo 'MCP server wenlan already exists in user config' >&2; exit 1; fi\nexit 0\n",
    )
    .expect("write fake command");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake command");
}

#[cfg(unix)]
#[test]
fn connecting_a_tool_that_already_has_wenlan_is_not_an_error() {
    let runtime = IsolatedRuntime::new();
    write_fake_command_that_already_has_it(runtime.fake_bin.path(), "claude");

    cli_with_isolated_runtime(&runtime)
        .args(["connect", "claude-code"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Wenlan MCP already configured for claude-code.",
        ));
}

#[cfg(unix)]
#[test]
fn quiet_setup_preserves_explicit_session_for_nested_connect() {
    let runtime = IsolatedRuntime::new();
    write_fake_command(runtime.fake_bin.path(), "claude");
    let log = runtime.root.path().join("setup-connect.log");
    fs::write(runtime.data.path().join("person.key"), "a".repeat(64)).unwrap();
    let agent = serde_json::json!({
        "id":"claude-code", "name":"claude-code", "agent_type":"other", "description":null,
        "enabled":true, "trust_level":"trusted", "last_seen_at":null,
        "memory_count":0, "created_at":0, "updated_at":0
    });
    // A whole status answer: with a short one the connect step could not
    // read it and would skip the sync for any caller.
    let status = serde_json::json!({
        "enabled":true, "adopted":true, "can_adopt":false, "can_restore":true,
        "in_sync":false, "proposals":[], "review_tools":{}
    });
    let health = serde_json::json!({"status":"ok","db_initialized":true,"version":"test"});
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/agents", "[]".into()),
        ("POST /api/agents", agent.to_string()),
        ("GET /api/rules/setup/status", status.to_string()),
        ("GET /api/health", health.to_string()),
        ("GET /api/health", health.to_string()),
        ("GET /api/health", health.to_string()),
        ("GET /api/health", health.to_string()),
        ("GET /api/health", health.to_string()),
        ("GET /api/health", health.to_string()),
    ]);

    cli_with_isolated_runtime(&runtime)
        .env("PATH", only_fake_tools_on_path(&runtime))
        .env("WENLAN_TEST_CLI_LOG", log)
        .env("WENLAN_RULESYNC", "1")
        .env("WENLAN_HOST", host)
        .args(["--quiet", "--session", "codex:fixture", "setup", "--finish"])
        .assert()
        .success();

    let requests: Vec<_> = requests.try_iter().collect();
    assert_eq!(
        requests
            .iter()
            .filter(|(route, _)| route == "POST /api/rules/setup/sync")
            .count(),
        0,
        "the explicit session must reach the nested quiet connect",
    );
    assert_eq!(
        requests
            .iter()
            .filter(|(route, _)| route == "GET /api/rules/setup/status")
            .count(),
        1,
    );
}

#[cfg(unix)]
#[test]
fn ux_cli_12_ai_run_setup_names_rules_sync_for_a_newly_connected_tool() {
    let runtime = IsolatedRuntime::new();
    write_fake_command(runtime.fake_bin.path(), "claude");
    let log = runtime.root.path().join("setup-connect.log");
    fs::write(runtime.data.path().join("person.key"), "a".repeat(64)).unwrap();
    let agent = serde_json::json!({
        "id":"claude-code", "name":"claude-code", "agent_type":"other", "description":null,
        "enabled":true, "trust_level":"trusted", "last_seen_at":null,
        "memory_count":0, "created_at":0, "updated_at":0
    });
    // A whole status answer: with a short one the connect step could not
    // read it and would skip the sync for any caller.
    let status = serde_json::json!({
        "enabled":true, "adopted":true, "can_adopt":false, "can_restore":true,
        "in_sync":false, "proposals":[], "review_tools":{}
    });
    let health = serde_json::json!({"status":"ok","db_initialized":true,"version":"test"});
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/agents", "[]".into()),
        ("POST /api/agents", agent.to_string()),
        ("GET /api/rules/setup/status", status.to_string()),
        ("GET /api/health", health.to_string()),
        ("GET /api/health", health.to_string()),
        ("GET /api/health", health.to_string()),
        ("GET /api/health", health.to_string()),
        ("GET /api/health", health.to_string()),
        ("GET /api/health", health.to_string()),
    ]);

    cli_with_isolated_runtime(&runtime)
        .env("PATH", only_fake_tools_on_path(&runtime))
        .env("WENLAN_TEST_CLI_LOG", log)
        .env("WENLAN_RULESYNC", "1")
        .env("WENLAN_HOST", host)
        .args(["--session", "codex:fixture", "setup", "--finish"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "If your rules are not in Claude Code yet, run `wenlan rules sync` from your own terminal.",
        ));

    let requests: Vec<_> = requests.try_iter().collect();
    assert_eq!(
        requests
            .iter()
            .filter(|(route, _)| route == "POST /api/rules/setup/sync")
            .count(),
        0,
        "an AI session never syncs the person's tools",
    );
    assert_eq!(
        requests
            .iter()
            .filter(|(route, _)| route == "GET /api/rules/setup/status")
            .count(),
        1,
    );
}

/// PATH with only the fake tools, so a developer's real `claude` or `codex`
/// is never found, plus the folders the shell scripts themselves need.
#[cfg(unix)]
fn only_fake_tools_on_path(runtime: &IsolatedRuntime) -> std::ffi::OsString {
    std::env::join_paths([
        runtime.fake_bin.path(),
        Path::new("/usr/bin"),
        Path::new("/bin"),
    ])
    .expect("join PATH entries")
}

#[cfg(unix)]
#[test]
fn ux_cli_6_setup_connects_every_ai_tool_it_finds_and_says_what_is_left() {
    let runtime = IsolatedRuntime::new();
    write_fake_command(runtime.fake_bin.path(), "claude");
    write_fake_command(runtime.fake_bin.path(), "codex");
    let log = runtime.root.path().join("setup.log");
    let outside = tempfile::tempdir().expect("a folder outside any repository");

    cli_with_isolated_runtime(&runtime)
        .env("PATH", only_fake_tools_on_path(&runtime))
        .env("WENLAN_TEST_CLI_LOG", &log)
        .current_dir(outside.path())
        .args(["setup", "--basic"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Connected: Claude Code, Codex.",
        ))
        .stdout(predicate::str::contains(
            "Restart Claude Code and Codex to finish.\nCodex is missing Wenlan's hooks. `wenlan setup --finish --yes` adds them.",
        ))
        // Nobody to ask and Wenlan not running: the folder is named, not asked.
        .stdout(predicate::str::contains(
            "`wenlan sources add <folder>` brings a folder of notes or docs in.",
        ))
        .stdout(predicate::str::contains("See it: wenlan open"))
        .stdout(predicate::str::contains("wenlan init").not());

    let calls = fs::read_to_string(log).expect("fake tool log");
    assert!(
        calls.contains("claude\tmcp\tadd\t-s\tuser\twenlan"),
        "{calls}"
    );
    assert!(calls.contains("codex\tmcp\tadd\twenlan"), "{calls}");
}

/// Setup is also the update, so it runs many times: a folder that is already
/// connected ends the talk about bringing one in.
#[cfg(unix)]
#[test]
fn ux_cli_6_setup_does_not_ask_for_a_folder_again() {
    for (sources, offered) in [("[]", true), (NOTES_SOURCE, false)] {
        let runtime = IsolatedRuntime::new();
        let health = serde_json::json!({"status":"ok","db_initialized":true,"version":"99.0.0"});
        let mut routes = vec![("GET /api/health", health.to_string()); 12];
        routes.push(("GET /api/sources", sources.into()));
        let (host, _requests) = common::spawn_stub(routes);
        let output = cli_with_isolated_runtime(&runtime)
            .env("PATH", only_fake_tools_on_path(&runtime))
            .env("WENLAN_HOST", host)
            .args(["setup", "--finish"])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(said.contains("wenlan sources add"), offered, "{said}");
    }
}

#[cfg(unix)]
const NOTES_SOURCE: &str =
    r#"[{"id":"directory-notes","source_type":"directory","path":"/notes","last_sync":null}]"#;

#[cfg(unix)]
#[test]
fn ux_cli_6_setup_leaves_a_tool_that_has_the_wenlan_plugin_alone() {
    let runtime = IsolatedRuntime::new();
    write_fake_command(runtime.fake_bin.path(), "claude");
    let log = runtime.root.path().join("setup.log");
    let settings = runtime.home.path().join(".claude/settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(&settings, r#"{"enabledPlugins":{"wenlan@7xuanlu":true}}"#).unwrap();

    cli_with_isolated_runtime(&runtime)
        .env("PATH", only_fake_tools_on_path(&runtime))
        .env("WENLAN_TEST_CLI_LOG", &log)
        .args(["setup", "--basic"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Connected: Claude Code."))
        .stdout(predicate::str::contains("Restart").not());

    assert!(
        !log.exists(),
        "the plugin's tool was connected a second time"
    );
}

/// `setup --finish` records that setup is done and keeps what was saved, but
/// writes no config when the daemon refuses this tool.
#[cfg(unix)]
#[test]
fn setup_finish_records_setup_unless_the_daemon_refuses() {
    for refused in [false, true] {
        let runtime = IsolatedRuntime::new();
        let before = r#"{"anthropic_api_key":"fixture-kept"}"#;
        let config = runtime.data.path().join("config.json");
        fs::write(&config, before).unwrap();
        let mut finish = cli_with_isolated_runtime(&runtime);
        if refused {
            let (host, _requests) = common::spawn_stub(vec![(
                "GET /api/config",
                "AUTH403 x-fixture never {}".to_string(),
            )]);
            finish.env("WENLAN_HOST", host);
        }
        finish
            .env("PATH", only_fake_tools_on_path(&runtime))
            .args(["setup", "--finish"])
            .assert()
            .success();
        let after = fs::read_to_string(&config).unwrap();
        if refused {
            assert_eq!(after, before);
        } else {
            assert!(after.contains(r#""setup_completed": true"#), "{after}");
            assert!(after.contains("fixture-kept"), "{after}");
        }
    }
}

#[cfg(unix)]
#[test]
fn setup_config_only_connects_nothing() {
    let runtime = IsolatedRuntime::new();
    write_fake_command(runtime.fake_bin.path(), "claude");
    let log = runtime.root.path().join("setup.log");

    cli_with_isolated_runtime(&runtime)
        .env("PATH", only_fake_tools_on_path(&runtime))
        .env("WENLAN_TEST_CLI_LOG", &log)
        .args(["setup", "--basic", "--config-only"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Connected").not());

    assert!(!log.exists(), "config-only ran an AI tool");
}

#[test]
fn connect_cursor_preserves_existing_servers_and_backs_up_changed_wenlan() {
    let runtime = IsolatedRuntime::new();
    let config_path = runtime.home.path().join(".cursor/mcp.json");
    fs::create_dir_all(config_path.parent().expect("cursor config parent")).unwrap();
    fs::write(
        &config_path,
        r#"{"mcpServers":{"wenlan":{"command":"old-wenlan"},"other":{"command":"other-cmd"}}}"#,
    )
    .unwrap();

    cli_with_isolated_runtime(&runtime)
        .args(["connect", "cursor"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Updated"));

    let updated = fs::read_to_string(&config_path).expect("updated cursor config");
    assert!(updated.contains(r#""other""#), "{updated}");
    // serde_json escapes backslashes in path strings (Windows `\` → `\\`).
    // Mirror the same transform on the expected fragment.
    let expected_command_json = origin_mcp_sibling_arg().replace('\\', "\\\\");
    assert!(
        updated.contains(&format!(r#""command": "{expected_command_json}""#)),
        "{updated}"
    );
    assert!(updated.contains("wenlan-mcp"), "{updated}");

    let backups: Vec<_> = fs::read_dir(config_path.parent().unwrap())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("mcp.json.bak.")
        })
        .collect();
    assert_eq!(backups.len(), 1, "expected one backup");
    let backup = fs::read_to_string(backups[0].path()).expect("backup content");
    assert!(backup.contains("old-wenlan"), "{backup}");
}

#[test]
fn connect_cursor_dry_run_prints_only_wenlan_block() {
    let runtime = IsolatedRuntime::new();
    let config_path = runtime.home.path().join(".cursor/mcp.json");
    fs::create_dir_all(config_path.parent().expect("cursor config parent")).unwrap();
    fs::write(
        &config_path,
        r#"{"mcpServers":{"private":{"command":"secret-tool","env":{"API_KEY":"SECRET_TOKEN"}}}}"#,
    )
    .unwrap();

    cli_with_isolated_runtime(&runtime)
        .args(["connect", "cursor", "--dry-run"])
        .assert()
        .success()
        .stdout(predicate::str::contains("mcpServers.wenlan"))
        .stdout(predicate::str::contains("wenlan-mcp"))
        .stdout(predicate::str::contains("SECRET_TOKEN").not())
        .stdout(predicate::str::contains("secret-tool").not());

    let unchanged = fs::read_to_string(&config_path).expect("cursor config unchanged");
    assert!(unchanged.contains("SECRET_TOKEN"), "{unchanged}");
}

/// The `args` of the `wenlan` entry in `section` of the JSON file at `path`.
fn wenlan_entry_args(path: &Path, section: &str) -> Vec<String> {
    let config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(path).expect("config written"))
            .expect("config is JSON");
    config[section]["wenlan"]["args"]
        .as_array()
        .unwrap_or_else(|| panic!("no args in {}: {config}", path.display()))
        .iter()
        .map(|arg| arg.as_str().expect("string arg").to_string())
        .collect()
}

/// The test address is not the usual one, so each entry names it too.
/// Every JSON client's entry names that client, so the daemon does not
/// record its searches under the stdio default (`claude-code`).
#[test]
fn connect_json_clients_name_the_client() {
    let runtime = IsolatedRuntime::new();

    cli_with_isolated_runtime(&runtime)
        .args(["connect", "cursor"])
        .assert()
        .success();
    cli_with_isolated_runtime(&runtime)
        .args(["connect", "claude-desktop"])
        .assert()
        .success();
    cli_with_isolated_runtime(&runtime)
        .current_dir(runtime.root.path())
        .args(["connect", "vscode"])
        .assert()
        .success();

    for (path, section, name) in [
        (
            runtime.home.path().join(".cursor/mcp.json"),
            "mcpServers",
            "cursor",
        ),
        (
            claude_desktop_config_in(&runtime),
            "mcpServers",
            "claude-desktop",
        ),
        (
            runtime.root.path().join(".vscode/mcp.json"),
            "servers",
            "vscode",
        ),
    ] {
        assert_eq!(
            wenlan_entry_args(&path, section),
            [
                "--agent-name",
                name,
                "--tool-profile",
                "daily",
                "--origin-url",
                "http://127.0.0.1:9"
            ],
            "{}",
            path.display()
        );
    }
}

/// A config the pre-rename CLI wrote holds `origin`; connecting replaces it
/// with `wenlan` instead of leaving both launches configured.
#[test]
fn connect_json_client_replaces_the_legacy_origin_entry() {
    let runtime = IsolatedRuntime::new();
    let config_path = runtime.home.path().join(".cursor/mcp.json");
    fs::create_dir_all(config_path.parent().expect("cursor config parent")).unwrap();
    fs::write(
        &config_path,
        r#"{"mcpServers":{"origin":{"command":"npx","args":["-y","origin-mcp"]},"other":{"command":"other-cmd"}}}"#,
    )
    .unwrap();

    cli_with_isolated_runtime(&runtime)
        .args(["connect", "cursor", "--dry-run"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Would remove the pre-rename `mcpServers.origin` entry",
        ));
    assert!(fs::read_to_string(&config_path)
        .unwrap()
        .contains("origin-mcp"));

    cli_with_isolated_runtime(&runtime)
        .args(["connect", "cursor"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Replaced the pre-rename `origin` entry",
        ));

    let config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&config_path).unwrap()).unwrap();
    assert!(config["mcpServers"]["origin"].is_null(), "{config}");
    assert_eq!(config["mcpServers"]["other"]["command"], "other-cmd");
    assert_eq!(
        wenlan_entry_args(&config_path, "mcpServers"),
        [
            "--agent-name",
            "cursor",
            "--tool-profile",
            "daily",
            "--origin-url",
            "http://127.0.0.1:9"
        ]
    );

    // Once replaced, a second connect has nothing to do.
    cli_with_isolated_runtime(&runtime)
        .args(["connect", "cursor"])
        .assert()
        .success()
        .stdout(predicate::str::contains("already configured"));
}

#[test]
fn connect_json_clients_write_expected_config_shapes() {
    let runtime = IsolatedRuntime::new();

    cli_with_isolated_runtime(&runtime)
        .args(["connect", "claude-desktop"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Claude Desktop"));
    let claude = fs::read_to_string(claude_desktop_config_in(&runtime))
        .expect("claude desktop config at the per-OS path");
    assert!(claude.contains(r#""mcpServers""#), "{claude}");
    assert!(claude.contains("wenlan-mcp"), "{claude}");

    cli_with_isolated_runtime(&runtime)
        .current_dir(runtime.root.path())
        .args(["connect", "vscode"])
        .assert()
        .success();
    let vscode = fs::read_to_string(runtime.root.path().join(".vscode/mcp.json"))
        .expect("vscode workspace config");
    assert!(vscode.contains(r#""servers""#), "{vscode}");
    assert!(vscode.contains("wenlan-mcp"), "{vscode}");
}

#[test]
fn connect_claude_desktop_follows_the_per_os_config_root() {
    let runtime = IsolatedRuntime::new();
    let custom = runtime.root.path().join("custom-config-root");
    fs::create_dir_all(&custom).unwrap();

    // Point BOTH overrides at one custom root. Windows (APPDATA) and Linux
    // (XDG_CONFIG_HOME) must follow it; macOS has no such override and must
    // keep using ~/Library/Application Support.
    cli_with_isolated_runtime(&runtime)
        .env("APPDATA", &custom)
        .env("XDG_CONFIG_HOME", &custom)
        .args(["connect", "claude-desktop"])
        .assert()
        .success();

    let custom_file = custom.join("Claude").join("claude_desktop_config.json");
    if std::env::consts::OS == "macos" {
        let mac_file = runtime
            .home
            .path()
            .join("Library/Application Support/Claude/claude_desktop_config.json");
        assert!(mac_file.is_file(), "macOS must write under Library");
        assert!(!custom_file.exists(), "macOS must ignore APPDATA/XDG");
    } else {
        assert!(
            custom_file.is_file(),
            "{} must follow the config-root override",
            std::env::consts::OS
        );
        assert!(
            !claude_desktop_config_in(&runtime).exists(),
            "the default location must stay untouched when the override is set"
        );
    }
}

#[test]
fn connect_invalid_json_fails_without_modifying_file() {
    let runtime = IsolatedRuntime::new();
    let config_path = runtime.home.path().join(".cursor/mcp.json");
    fs::create_dir_all(config_path.parent().expect("cursor config parent")).unwrap();
    fs::write(&config_path, "{not json").unwrap();

    cli_with_isolated_runtime(&runtime)
        .args(["connect", "cursor"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid JSON"));

    assert_eq!(
        fs::read_to_string(&config_path).expect("cursor config still exists"),
        "{not json"
    );
}

#[test]
fn setup_subcommands_have_help() {
    for args in [
        &["setup", "--help"][..],
        &["models", "list", "--help"][..],
        &["models", "install", "--help"][..],
        &["models", "status", "--help"][..],
        &["models", "reranker", "--help"][..],
        &["keys", "status", "--help"][..],
        &["keys", "set", "--help"][..],
        &["keys", "clear", "--help"][..],
        &["steep", "status", "--help"][..],
        &["steep", "configure", "--help"][..],
        &["steep", "disable", "--help"][..],
    ] {
        cli().args(args).assert().success();
    }
}

#[test]
fn invalid_subcommand_fails() {
    cli().arg("nonexistent-command").assert().failure();
}

#[test]
fn capture_text_and_file_conflict_bails_before_daemon_access() {
    // Invalid local syntax must be rejected before Space resolution contacts the daemon.
    cli()
        .env("WENLAN_HOST", "http://127.0.0.1:9")
        .args(["capture", "some text", "--file", "/dev/null"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn unreachable_capture_and_brief_update_are_queued_and_status_is_offline() {
    let runtime = IsolatedRuntime::new();
    let capture = cli_with_isolated_runtime(&runtime)
        .args(["capture", "hello outbox integration", "--format", "json"])
        .output()
        .expect("run capture");
    assert!(
        capture.status.success(),
        "capture stderr: {:?}",
        capture.stderr
    );
    let capture_json: serde_json::Value = serde_json::from_slice(&capture.stdout).unwrap();
    assert_eq!(capture_json["status"], "queued");
    assert_eq!(capture_json["operation_id"].as_str().unwrap().len(), 36);

    let update_path = runtime.root.path().join("brief-update.json");
    fs::write(
        &update_path,
        serde_json::json!({
            "space": "demo",
            "caller_id": "wenlan-cli",
            "operation_id": "brief-integration",
            "summary": {"text": "queued handoff summary", "expected_version": 0},
            "mutations": []
        })
        .to_string(),
    )
    .unwrap();
    let update = cli_with_isolated_runtime(&runtime)
        .args([
            "--space",
            "demo",
            "brief",
            "update",
            "--file",
            update_path.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .expect("run brief update");
    assert!(update.status.success(), "brief stderr: {:?}", update.stderr);
    let update_json: serde_json::Value = serde_json::from_slice(&update.stdout).unwrap();
    assert_eq!(update_json["status"], "queued");
    assert_eq!(update_json["operation_id"], "brief-integration");

    let status = cli_with_isolated_runtime(&runtime)
        .args(["outbox", "status", "--format", "json"])
        .output()
        .expect("run outbox status");
    assert!(
        status.status.success(),
        "status stderr: {:?}",
        status.stderr
    );
    let status_json: serde_json::Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status_json["queued"], 2);
    assert_eq!(status_json["failed"], 0);

    // A file Wenlan refused after it started says why.
    let failed = runtime.data.path().join("outbox/failed");
    fs::create_dir_all(&failed).unwrap();
    fs::write(failed.join("1.json"), "{}").unwrap();
    fs::write(
        failed.join("1.json.receipt.json"),
        r#"{"status":"failed","http_status":422,"body":{"error":"Space 'x' is not registered"}}"#,
    )
    .unwrap();
    let refused = cli_with_isolated_runtime(&runtime)
        .args(["outbox", "status", "--format", "table"])
        .output()
        .expect("run outbox status");
    let refused = String::from_utf8(refused.stdout).unwrap();
    assert!(
        refused.contains("Not saved: Space 'x' is not registered"),
        "{refused}"
    );

    let files = fs::read_dir(runtime.data.path().join("outbox"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 2);
    assert!(files.iter().all(|path| !path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with(".tmp-")));
    assert!(files
        .iter()
        .any(|path| path.to_string_lossy().contains("memory_store")));
}

fn queued_memory_envelope(runtime: &IsolatedRuntime) -> serde_json::Value {
    let file = fs::read_dir(runtime.data.path().join("outbox"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.to_string_lossy().contains("memory_store"))
        .expect("a queued memory_store envelope");
    serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
}

#[test]
fn queued_capture_keeps_its_session_for_replay() {
    // `--session` wins over the environment.
    let runtime = IsolatedRuntime::new();
    let output = cli_with_isolated_runtime(&runtime)
        .env("WENLAN_SESSION", "cursor:from-env")
        .args([
            "--session",
            "claude-code:from-flag",
            "capture",
            "queued with an explicit session",
            "--format",
            "json",
        ])
        .output()
        .expect("run capture");
    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    assert_eq!(
        queued_memory_envelope(&runtime)["session"],
        "claude-code:from-flag"
    );

    // Codex's thread id is the last resort.
    let runtime = IsolatedRuntime::new();
    let output = cli_with_isolated_runtime(&runtime)
        .env("CODEX_THREAD_ID", "019a-thread")
        .args(["capture", "queued from a codex thread", "--format", "json"])
        .output()
        .expect("run capture");
    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    assert_eq!(
        queued_memory_envelope(&runtime)["session"],
        "codex:019a-thread"
    );
}

#[test]
fn queued_capture_without_a_session_has_no_session_key() {
    let runtime = IsolatedRuntime::new();
    let output = cli_with_isolated_runtime(&runtime)
        .args(["capture", "queued with no session", "--format", "json"])
        .output()
        .expect("run capture");
    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    assert!(queued_memory_envelope(&runtime).get("session").is_none());
}

#[test]
fn invalid_session_is_ignored_with_a_warning() {
    let runtime = IsolatedRuntime::new();
    let output = cli_with_isolated_runtime(&runtime)
        .args([
            "--session",
            "not a session",
            "capture",
            "queued despite a bad session",
            "--format",
            "json",
        ])
        .output()
        .expect("run capture");
    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    assert!(String::from_utf8_lossy(&output.stderr).contains("ignoring invalid session"));
    assert!(queued_memory_envelope(&runtime).get("session").is_none());
}

#[test]
fn agents_edit_no_flags_bails() {
    cli()
        .args(["agents", "edit", "dummy-agent-name"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("No fields to update"));
}

#[test]
fn status_json_prints_unreachable_but_exits_non_zero_when_daemon_is_unreachable() {
    cli()
        .env("WENLAN_HOST", "http://127.0.0.1:9")
        .env("WENLAN_NO_AUTOSTART", "1")
        .args(["status", "--format", "json"])
        .assert()
        .failure()
        .stdout(predicate::str::contains("\"status\": \"unreachable\""))
        .stdout(predicate::str::contains("\"host\": \"http://127.0.0.1:9\""))
        .stdout(predicate::str::contains("Wenlan is not running"))
        .stdout(predicate::str::contains("wenlan start"))
        .stdout(predicate::str::contains("os error").not())
        .stderr("");
}

#[cfg(unix)]
#[test]
fn autostart_reports_missing_service_without_starting_it() {
    let home = tempfile::tempdir().expect("temp home");
    let data = tempfile::tempdir().expect("temp data");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("reserve loopback port");
    let host = format!(
        "http://{}",
        listener.local_addr().expect("loopback address")
    );
    drop(listener);

    let started = std::time::Instant::now();
    cli()
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("WENLAN_DATA_DIR", data.path())
        .env("WENLAN_HOST", &host)
        .env_remove("WENLAN_NO_AUTOSTART")
        .arg("memories")
        .assert()
        .failure()
        .stderr(predicate::str::contains("no background service is set up"))
        .stderr(predicate::str::contains("starting it in the background").not());
    assert!(
        started.elapsed() < std::time::Duration::from_secs(3),
        "missing-service recovery stalled: {:?}",
        started.elapsed()
    );
}

#[cfg(unix)]
#[test]
fn autostart_honours_background_off_marker_without_starting_it() {
    let home = tempfile::tempdir().expect("temp home");
    let data = tempfile::tempdir().expect("temp data");
    fs::write(data.path().join("autostart.off"), b"").expect("write autostart marker");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("reserve loopback port");
    let host = format!(
        "http://{}",
        listener.local_addr().expect("loopback address")
    );
    drop(listener);

    cli()
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("WENLAN_DATA_DIR", data.path())
        .env("WENLAN_HOST", &host)
        .env_remove("WENLAN_NO_AUTOSTART")
        .arg("memories")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "Wenlan was switched off with `wenlan stop` — run `wenlan open` to turn it back on",
        ))
        .stderr(predicate::str::contains("starting it in the background").not());
}

#[test]
fn status_table_uses_origin_host_for_health_probe() {
    let runtime = IsolatedRuntime::new();

    cli_with_isolated_runtime(&runtime)
        .args(["status", "--format", "table"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Health: not running (http://127.0.0.1:9/api/health)",
        ))
        .stdout(predicate::str::contains("holds back").not());
}

#[test]
fn doctor_uses_origin_host_for_health_probe() {
    cli()
        .env("WENLAN_HOST", "http://127.0.0.1:9")
        .arg("doctor")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Daemon: not reachable on http://127.0.0.1:9/api/health",
        ));
}

#[test]
fn doctor_help_offers_a_home_bin_repair() {
    cli()
        .args(["doctor", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--repair"))
        .stdout(predicate::str::contains(".wenlan/bin"));
}

/// A regular file left behind by an older `install.sh` / `npx wenlan` is what
/// PATH and `mcp.json` execute. Repair renames it aside and links the name at
/// the app bundle.
#[cfg(unix)]
#[test]
fn doctor_reports_a_stale_home_bin_and_repair_keeps_a_backup() {
    let runtime = IsolatedRuntime::new();
    let home = runtime.home.path();
    let bin = home.join(".wenlan/bin");
    fs::create_dir_all(&bin).expect("bin dir");
    let bundle = runtime.root.path().join("Wenlan.app/Contents/MacOS");
    fs::create_dir_all(&bundle).expect("bundle dir");
    let current = env!("CARGO_PKG_VERSION");
    for name in ["wenlan", "wenlan-server", "wenlan-mcp"] {
        write_version_script(&bin.join(name), "0.0.1");
        write_version_script(&bundle.join(name), current);
    }
    fs::write(bundle.join("wenlan-app"), b"app").expect("app marker");
    fs::write(bin.join("notes.txt"), b"keep").expect("notes");

    let wenlan = bin.join("wenlan");
    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_BUNDLE_DIR", &bundle)
        .arg("doctor")
        .assert()
        .success()
        .stdout(predicate::str::contains("0.0.1"))
        .stdout(predicate::str::contains(
            "PATH and MCP configs that run ~/.wenlan/bin",
        ))
        .stdout(predicate::str::contains("doctor --repair"));
    let before = fs::symlink_metadata(&wenlan).expect("wenlan metadata");
    assert!(
        before.is_file(),
        "doctor without --repair must not replace the file"
    );
    assert!(!before.file_type().is_symlink());

    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_BUNDLE_DIR", &bundle)
        .args(["doctor", "--repair"])
        .assert()
        .success()
        .stdout(predicate::str::contains("moved the previous file"));

    assert!(fs::symlink_metadata(&wenlan)
        .expect("linked wenlan")
        .file_type()
        .is_symlink());
    assert_eq!(
        fs::canonicalize(&wenlan).expect("canonicalize link"),
        fs::canonicalize(bundle.join("wenlan")).expect("canonicalize bundle")
    );
    let backup = fs::read_dir(&bin)
        .expect("read bin")
        .filter_map(Result::ok)
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("wenlan.bak.")
        })
        .expect("backup of the old wenlan");
    let kept = fs::read_to_string(backup.path()).expect("read backup");
    assert!(kept.contains("0.0.1"), "{kept}");
    assert_eq!(fs::read(bin.join("notes.txt")).expect("notes"), b"keep");

    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_BUNDLE_DIR", &bundle)
        .arg("doctor")
        .assert()
        .success()
        .stdout(predicate::str::contains("PATH and MCP configs that run ~/.wenlan/bin").not());
}

#[cfg(unix)]
fn write_version_script(path: &Path, version: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(
        path,
        format!("#!/bin/sh\nprintf '%s\\n' 'wenlan {version}'\n"),
    )
    .expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

/// `install.sh` tells people to run `wenlan setup`, so that alone must leave
/// Wenlan running. One turned off on purpose stays off.
#[cfg(target_os = "linux")]
#[test]
fn ux_cli_6_setup_starts_wenlan_unless_it_was_turned_off() {
    use std::os::unix::fs::PermissionsExt;
    let runtime = IsolatedRuntime::new();
    let bin = runtime.fake_bin.path();
    fs::copy(assert_cmd::cargo::cargo_bin("wenlan"), bin.join("wenlan")).expect("copy wenlan");
    for (name, script) in [
        ("systemctl", "#!/bin/sh\nexit 1\n"),
        ("wenlan-server", "#!/bin/sh\necho started\nexit 3\n"),
    ] {
        let path = bin.join(name);
        fs::write(&path, script).expect("write script");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod script");
    }
    // The person's own data folder, in the test's home: a run on another one
    // starts nothing by itself. Named outright, because a build for tests has
    // another default.
    let share = runtime.home.path().join(".local/share");
    let root = share.join("wenlan");
    let output = root.join("logs/wenlan-server.out.log");
    let address = {
        let free = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        free.local_addr().expect("address").to_string()
    };
    let setup = |args: &[&str]| {
        let _ = fs::remove_file(&output);
        let mut command = in_isolated_runtime(Command::new(bin.join("wenlan")), &runtime);
        command
            .env("PATH", bin)
            .env("XDG_DATA_HOME", &share)
            .env("WENLAN_BIND_ADDR", &address)
            .env("WENLAN_HOST", format!("http://{address}"))
            .env("WENLAN_DATA_DIR", &root)
            .env_remove("WENLAN_NO_AUTOSTART")
            .args(args)
            .assert()
            .success()
    };

    for args in [&["setup", "--basic"][..], &["setup", "--finish"]] {
        setup(args)
            .stdout(predicate::str::contains("Starting Wenlan").not())
            .stdout(predicate::str::contains("Wenlan did not start."))
            .stdout(predicate::str::contains("Run `wenlan start` to try again."));
        assert!(output.exists(), "{args:?} did not start Wenlan");
    }

    setup(&["setup", "--basic", "--config-only"]);
    assert!(!output.exists(), "--config-only started Wenlan");

    fs::write(root.join("autostart.off"), "").expect("turn Wenlan off");
    setup(&["setup", "--basic"]).stdout(predicate::str::contains(
        "Wenlan is stopped (`wenlan stop`). `wenlan open` turns it back on.",
    ));
    assert!(!output.exists(), "setup started a Wenlan turned off");
}

/// With no systemd user session `wenlan start` starts the daemon itself: it
/// registers no unit, and it says where the output is when the daemon stops.
#[cfg(target_os = "linux")]
#[test]
fn start_without_a_systemd_user_session_runs_the_daemon_and_registers_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let runtime = IsolatedRuntime::new();
    let bin = runtime.fake_bin.path();
    fs::copy(assert_cmd::cargo::cargo_bin("wenlan"), bin.join("wenlan")).expect("copy wenlan");
    for (name, script) in [
        ("systemctl", "#!/bin/sh\nexit 1\n"),
        (
            "wenlan-server",
            "#!/bin/sh\necho \"root $WENLAN_DATA_DIR\"\nexit 3\n",
        ),
    ] {
        let path = bin.join(name);
        fs::write(&path, script).expect("write script");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod script");
    }
    in_isolated_runtime(Command::new(bin.join("wenlan")), &runtime)
        .arg("start")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "Wenlan stopped right after it started",
        ))
        .stderr(predicate::str::contains("wenlan-server.out.log"));
    assert!(!runtime
        .home
        .path()
        .join(".config/systemd/user/wenlan-server.service")
        .exists());
    let log = fs::read_to_string(runtime.data.path().join("logs/wenlan-server.out.log"))
        .expect("the daemon's output is kept");
    assert_eq!(
        log.trim(),
        format!("root {}", runtime.data.path().display())
    );

    // A daemon still getting ready holds its address before it answers: a
    // second start leaves it and its output alone.
    let busy = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = busy.local_addr().expect("address").to_string();
    in_isolated_runtime(Command::new(bin.join("wenlan")), &runtime)
        .env("WENLAN_BIND_ADDR", &address)
        .env("WENLAN_HOST", format!("http://{address}"))
        .args(["start", "--no-menubar"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("it may still be getting ready"));
    assert!(!runtime.data.path().join("icon.off").exists());
    assert_eq!(
        fs::read_to_string(runtime.data.path().join("logs/wenlan-server.out.log")).unwrap(),
        log
    );
}

#[cfg(not(target_os = "windows"))]
#[test]
fn service_unit_path_resolves_per_os() {
    let path =
        wenlan_cli::commands::service_unit_path().expect("service_unit_path should not fail");

    // The path must match the on-disk file `service-manager` 0.11 actually
    // writes. See `crates/origin-cli/src/commands/service.rs` for the rules
    // we mirror.
    #[cfg(target_os = "macos")]
    assert!(path
        .to_string_lossy()
        .ends_with("Library/LaunchAgents/com.wenlan.server.plist"));

    #[cfg(target_os = "linux")]
    assert!(path
        .to_string_lossy()
        .ends_with(".config/systemd/user/wenlan-server.service"));
}

#[cfg(target_os = "macos")]
#[test]
fn restart_after_install_succeeds_isolated() {
    let runtime = IsolatedRuntime::new();

    // Not installed yet → restart should fail with a helpful hint.
    cli_with_isolated_runtime(&runtime)
        .arg("restart")
        .assert()
        .failure()
        .stderr(predicate::str::contains("background process is not set up"));

    cli_with_isolated_runtime(&runtime)
        .args(["background", "on"])
        .assert()
        .success();

    let log = runtime.data.path().join("restart_launchctl.log");
    let base_url = spawn_restart_cycle_daemon(log.clone(), runtime.data.path());
    let bind_addr = bind_addr_from_stub_host(&base_url);

    // Installed → restart gracefully stops the daemon, waits for it to exit,
    // starts it, and only reports success once health answers again.
    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_BIND_ADDR", bind_addr)
        .env("WENLAN_TEST_LAUNCHCTL_LOG", &log)
        .env("WENLAN_TEST_LAUNCHCTL_LOADED_ROOT", runtime.data.path())
        .arg("restart")
        .assert()
        .success()
        .stdout(predicate::str::contains("Restarted com.wenlan.server"));

    let calls = fs::read_to_string(&log).unwrap_or_default();
    assert!(
        !calls.lines().any(|l| l.starts_with("stop ")),
        "restart must use the graceful HTTP shutdown, not `launchctl stop`; launchctl calls were:\n{calls}"
    );
    assert!(calls.lines().any(|line| line.starts_with("kickstart gui/")));
    assert!(!calls.contains("kickstart -k"));
    assert!(
        calls
            .lines()
            .any(|l| l.starts_with("bootstrap ") || l.starts_with("kickstart ")),
        "restart must start the service after the graceful stop; launchctl calls were:\n{calls}"
    );

    assert!(
        restart_health_probe_ok(&base_url),
        "daemon must answer /api/health after `wenlan restart` returns"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn restart_without_a_daemon_fails_loud_after_starting_the_service() {
    let runtime = IsolatedRuntime::new();

    cli_with_isolated_runtime(&runtime)
        .args(["background", "on"])
        .assert()
        .success();

    let log = runtime.data.path().join("restart_no_daemon_launchctl.log");

    // Nothing answers on the isolated port: restart must still issue the start
    // (loud failure, no racy stop) and only fail once its 30s health deadline
    // elapses.
    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_TEST_LAUNCHCTL_LOG", &log)
        .arg("restart")
        .assert()
        .failure()
        .stderr(predicate::str::contains("did not become healthy"))
        .stderr(predicate::str::contains("http://127.0.0.1:9/api/health"))
        .stderr(predicate::str::contains("wenlan status"));

    let calls = fs::read_to_string(&log).unwrap_or_default();
    assert!(
        calls
            .lines()
            .any(|l| l.starts_with("bootstrap ") || l.starts_with("kickstart ")),
        "restart must still attempt to start the service even when health never answers; launchctl calls were:\n{calls}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn background_on_replaces_only_an_unloaded_registration() {
    let runtime = IsolatedRuntime::new();
    write_owned_launch_agent(&runtime, runtime.data.path());
    let log = runtime.data.path().join("launchctl.log");
    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_TEST_LAUNCHCTL_LOG", &log)
        .args(["background", "on"])
        .assert()
        .success();
    let calls = fs::read_to_string(&log).unwrap_or_default();
    assert!(calls.lines().any(|line| line.starts_with("bootstrap ")));
    assert!(!calls
        .lines()
        .any(|line| ["stop ", "remove ", "unload ", "bootout "]
            .iter()
            .any(|verb| line.starts_with(verb))));
}

#[cfg(target_os = "macos")]
#[test]
fn background_off_keeps_inactive_job_without_force_stop() {
    let runtime = IsolatedRuntime::new();
    let log = runtime.data.path().join("launchctl.log");

    cli_with_isolated_runtime(&runtime)
        .args(["background", "on"])
        .assert()
        .success();

    let _ = fs::remove_file(&log);
    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_TEST_LAUNCHCTL_LOG", &log)
        .args(["background", "off"])
        .assert()
        .success();

    let calls = fs::read_to_string(&log).unwrap_or_default();
    assert!(
        !calls.lines().any(|line| line.starts_with("bootout ")),
        "background off must preserve the inactive registration without force-stop; launchctl calls were:\n{calls}"
    );
    assert!(
        !calls.lines().any(|line| line.starts_with("stop ")),
        "stopping a KeepAlive job before removal can spawn an orphan replacement; launchctl calls were:\n{calls}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn rules_switch_survives_a_service_reinstall() {
    let runtime = IsolatedRuntime::new();
    let rules = |args: &[&str]| {
        cli_with_isolated_runtime(&runtime)
            .env_remove("WENLAN_RULESYNC")
            .env_remove("WENLAN_SESSION")
            .env_remove("CODEX_THREAD_ID")
            .args(args)
            .assert()
            .success();
    };
    rules(&["rules", "on"]);
    rules(&["background", "on"]);
    rules(&["background", "on"]);
    let plist = fs::read_to_string(runtime.service_unit_path()).expect("plist written");
    assert!(!plist.contains("RULESYNC"), "{plist}");
    assert!(runtime.data.path().join("rulesync.on").is_file());
}

#[cfg(target_os = "macos")]
#[test]
fn setup_background_status_roundtrip_isolated() {
    let runtime = IsolatedRuntime::new();

    cli_with_isolated_runtime(&runtime)
        .args(["setup", "--basic", "--config-only"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Wenlan is set up for local memory",
        ));

    let config = fs::read_to_string(runtime.config_path()).expect("config written");
    assert!(config.contains(r#""setup_completed": true"#));
    assert!(config.contains(r#""on_device_model": null"#));
    assert!(config.contains(r#""anthropic_api_key": null"#));

    // The fake launchctl never starts a daemon, so `background on` must not
    // claim one started: it reports the install and that the daemon is still
    // starting, with the health URL it waited on.
    cli_with_isolated_runtime(&runtime)
        .args(["background", "on"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Wenlan is still starting."))
        .stdout(predicate::str::contains("Daemon not answering yet at"))
        .stdout(predicate::str::contains("Wenlan is running at").not())
        .stdout(predicate::str::contains("Menu bar icon").not());
    assert!(!runtime.data.path().join("autostart.off").exists());

    let plist = fs::read_to_string(runtime.service_unit_path()).expect("plist written");
    assert!(plist.contains("<string>com.wenlan.server</string>"));
    assert!(plist.contains("wenlan-server"));
    assert!(!plist.contains("origin</string>"));
    // The daemon owns bounded file logging. launchd must not append an
    // unbounded second copy of stdout/stderr across every restart.
    assert!(
        plist.contains("<key>StandardOutPath</key>"),
        "missing StandardOutPath in plist: {plist}"
    );
    assert!(
        plist.contains("<string>/dev/null</string>"),
        "launchd stdout/stderr must be discarded after daemon-owned logging: {plist}"
    );
    assert!(
        plist.contains("<key>StandardErrorPath</key>"),
        "missing StandardErrorPath in plist: {plist}"
    );
    assert!(
        !plist.contains("wenlan-server.stdout.log") && !plist.contains("wenlan-server.stderr.log"),
        "unbounded legacy launchd log paths remain in plist: {plist}"
    );
    assert!(
        plist.contains("<key>EnvironmentVariables</key>"),
        "missing EnvironmentVariables in plist: {plist}"
    );
    assert!(
        plist.contains("<key>RUST_LOG</key>"),
        "RUST_LOG not propagated through launchd plist: {plist}"
    );
    assert!(
        plist.contains("<key>WENLAN_DATA_DIR</key>"),
        "WENLAN_DATA_DIR ownership marker missing from launchd plist: {plist}"
    );
    assert!(
        plist.contains(&format!(
            "<string>{}</string>",
            runtime.data.path().display()
        )),
        "selected data root not propagated through launchd plist: {plist}"
    );

    cli_with_isolated_runtime(&runtime)
        .args(["status", "--format", "json"])
        .assert()
        .failure()
        .stdout(predicate::str::contains("\"status\": \"unreachable\""));

    let launchctl_log = runtime.data.path().join("background-off-launchctl.log");
    let (host, shutdown_requests) = spawn_shutdown_stub(runtime.data.path());
    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_TEST_LAUNCHCTL_LOG", &launchctl_log)
        .env("WENLAN_BIND_ADDR", bind_addr_from_stub_host(&host))
        .args(["background", "off"])
        .assert()
        .success()
        .stdout("Wenlan is stopped. It starts again with `wenlan open` or at your next login.\nThere is no menu bar icon in this session.\n");

    assert!(runtime.data.path().join("autostart.off").is_file());
    assert!(
        runtime.service_unit_path().exists(),
        "background off preserves the launchd plist"
    );
    let calls = fs::read_to_string(&launchctl_log).unwrap_or_default();
    assert!(
        !calls.lines().any(|line| line.starts_with("bootout ")),
        "graceful shutdown must not boot out the registered LaunchAgent; calls were:\n{calls}"
    );
    assert_eq!(
        shutdown_requests
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("CLI must request graceful daemon shutdown"),
        "POST /api/shutdown HTTP/1.1\r\n"
    );
    assert!(
        runtime.root_exists(),
        "temp runtime remains alive until test end"
    );
}

/// `start --no-menubar` hides the icon until a plain `start`, and either way
/// the start itself does not need the icon helper to exist.
#[cfg(target_os = "macos")]
#[test]
fn start_no_menubar_writes_the_hide_marker_and_plain_start_clears_it() {
    let runtime = IsolatedRuntime::new();

    cli_with_isolated_runtime(&runtime)
        .args(["start", "--no-menubar"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Menu bar icon is hidden. `wenlan start` shows it again.",
        ));
    assert!(runtime.data.path().join("icon.off").is_file());

    cli_with_isolated_runtime(&runtime)
        .arg("start")
        .assert()
        .success()
        .stdout(predicate::str::contains("hidden").not());
    assert!(!runtime.data.path().join("icon.off").exists());
}

/// While the desktop app shows its own icon, hiding the helper's says so.
#[cfg(target_os = "macos")]
#[test]
fn start_no_menubar_says_the_app_still_shows_its_own_icon() {
    let runtime = IsolatedRuntime::new();
    let _app = hold_icon_lock(&runtime, "tray-app.lock");

    cli_with_isolated_runtime(&runtime)
        .args(["start", "--no-menubar"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Menu bar icon is hidden. The Wenlan app still shows its own while it is open.",
        ));
    assert!(runtime.data.path().join("icon.off").is_file());
}

/// Hold a coordination lock in the data root the way the helper or the app
/// does, until the returned file is dropped.
#[cfg(unix)]
fn hold_icon_lock(runtime: &IsolatedRuntime, name: &str) -> fs::File {
    use fs2::FileExt;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(runtime.data.path().join(name))
        .unwrap();
    file.lock_exclusive().unwrap();
    file
}

/// `wenlan status` names who shows the icon, from the locks the helper and the
/// app hold, whether or not a daemon answers. ("Not installed" is covered by
/// the pure unit test: the harness always points at a stand-in helper.)
#[cfg(unix)]
#[test]
fn status_reports_who_shows_the_icon() {
    let runtime = IsolatedRuntime::new();
    let noun = if cfg!(target_os = "macos") {
        "Menu bar icon"
    } else {
        "Tray icon"
    };
    let status = |runtime: &IsolatedRuntime, word: &str| {
        cli_with_isolated_runtime(runtime)
            .args(["status", "--format", "table"])
            .assert()
            .stdout(predicate::str::contains(format!("{noun}: {word}")));
    };

    // Nothing holds a lock and nothing hid the icon: Wenlan is not showing one.
    status(&runtime, "off");

    let visible = hold_icon_lock(&runtime, "tray-visible.lock");
    status(&runtime, "on");
    drop(visible);

    let app = hold_icon_lock(&runtime, "tray-app.lock");
    status(&runtime, "shown by the Wenlan app");
    drop(app);

    fs::write(runtime.data.path().join("icon.off"), b"").unwrap();
    status(&runtime, "hidden");
}

#[cfg(target_os = "macos")]
#[test]
fn background_off_without_registration_is_a_successful_noop() {
    let runtime = IsolatedRuntime::new();

    cli_with_isolated_runtime(&runtime)
        .args(["background", "off"])
        .assert()
        .success()
        .stdout(
            "Wenlan was already stopped. It starts again with `wenlan open`.\nThere is no menu bar icon in this session.\n",
        );

    assert!(!runtime.service_unit_path().exists());
}

/// The icon line of `wenlan stop` comes from what is true, not a fixed
/// sentence: a desktop session with the icon gone, and the app still showing
/// its own.
#[cfg(target_os = "macos")]
#[test]
fn stop_says_what_is_true_of_the_icon() {
    let runtime = IsolatedRuntime::new();
    let stop = |runtime: &IsolatedRuntime| {
        let output = cli_with_isolated_runtime(runtime)
            .env("WENLAN_TEST_LAUNCHCTL_MANAGER", "Aqua")
            .args(["background", "off"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        String::from_utf8(output).unwrap()
    };

    assert_eq!(
        stop(&runtime),
        "Wenlan was already stopped. It starts again with `wenlan open`.\nMenu bar icon is off.\n"
    );

    let _app = hold_icon_lock(&runtime, "tray-app.lock");
    assert_eq!(
        stop(&runtime),
        "Wenlan was already stopped. It starts again with `wenlan open`.\nThe Wenlan app still shows its own menu bar icon while it is open.\n"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn background_off_with_inactive_registration_preserves_it_without_force_stop() {
    let runtime = IsolatedRuntime::new();
    let plist = runtime.service_unit_path();
    fs::create_dir_all(plist.parent().expect("launch agent directory"))
        .expect("create fake launch agent directory");
    write_owned_launch_agent(&runtime, runtime.data.path());

    // Reserve an ephemeral address, then release it immediately so the shutdown
    // request deterministically takes the connection-refused path. The fake
    // manager explicitly reports that this job is absent.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("reserve unused port");
    let bind_addr = listener.local_addr().expect("reserved loopback address");
    drop(listener);

    let launchctl_log = runtime.data.path().join("unreachable-background-off.log");
    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_TEST_LAUNCHCTL_LOG", &launchctl_log)
        .env("WENLAN_BIND_ADDR", bind_addr.to_string())
        .args(["background", "off"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Wenlan was already stopped."))
        .stdout(predicate::str::contains("com.wenlan.server").not());

    let calls = fs::read_to_string(&launchctl_log).unwrap_or_default();
    assert!(
        !calls.lines().any(|line| line.starts_with("bootout ")),
        "a proven inactive registration must remain untouched; calls were:\n{calls}"
    );
    assert!(
        plist.exists(),
        "the inactive registration must remain available"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn background_off_without_registration_stops_reachable_daemon() {
    let runtime = IsolatedRuntime::new();
    let (host, requests) = spawn_shutdown_stub(runtime.data.path());

    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_BIND_ADDR", bind_addr_from_stub_host(&host))
        .args(["background", "off"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Wenlan is stopped."))
        .stdout(predicate::str::contains("No background registration").not());

    assert_eq!(
        requests
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("CLI must request daemon shutdown"),
        "POST /api/shutdown HTTP/1.1\r\n"
    );
    assert!(!runtime.service_unit_path().exists());
}

/// The icon's Quit item runs `wenlan stop` from inside the daemon's own
/// process group, which can end as soon as the daemon exits. The "stays off"
/// marker is therefore on disk before the shutdown is asked for.
#[cfg(target_os = "macos")]
#[test]
fn stop_writes_the_stays_off_marker_before_it_asks_the_daemon_to_shut_down() {
    use std::io::{BufRead, BufReader, Write};

    let runtime = IsolatedRuntime::new();
    let marker = runtime.data.path().join("autostart.off");
    let identity_body = lifecycle_health_body(runtime.data.path());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind shutdown stub");
    let address = listener.local_addr().expect("shutdown stub address");
    let (seen, marker_seen) = std::sync::mpsc::channel();
    let stub_marker = marker.clone();
    std::thread::spawn(move || {
        answer_identity_probe(&listener, &identity_body);
        let (stream, _) = listener.accept().expect("accept shutdown request");
        let mut reader = BufReader::new(stream);
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).expect("read shutdown header");
            if line == "\r\n" || line.is_empty() {
                break;
            }
        }
        seen.send(stub_marker.exists())
            .expect("record marker state");
        reader
            .get_mut()
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\nConnection: close\r\n\r\nshutting down",
            )
            .expect("write shutdown response");
    });

    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_BIND_ADDR", address.to_string())
        .arg("stop")
        .assert()
        .success()
        .stdout(predicate::str::contains("Wenlan is stopped."));

    assert!(
        marker_seen
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("CLI must request daemon shutdown"),
        "the marker must exist when the daemon is asked to shut down"
    );
    assert!(marker.is_file());
}

#[cfg(target_os = "macos")]
#[test]
fn background_off_rejects_daemon_that_respawns_after_initial_disconnect() {
    let runtime = IsolatedRuntime::new();
    let host = spawn_respawning_shutdown_stub(runtime.data.path());

    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_BIND_ADDR", bind_addr_from_stub_host(&host))
        .args(["background", "off"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("daemon remained reachable"));
}

#[cfg(target_os = "macos")]
#[test]
fn background_off_tolerates_transient_probe_timeout_before_socket_closes() {
    let runtime = IsolatedRuntime::new();
    let host = spawn_hanging_health_probe_stub(runtime.data.path());

    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_BIND_ADDR", bind_addr_from_stub_host(&host))
        .args(["background", "off"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Wenlan is stopped."));
}

#[cfg(unix)]
#[test]
fn background_off_does_not_keep_graceful_shutdown_connection_alive() {
    let runtime = IsolatedRuntime::new();
    let (host, close_header) = spawn_keepalive_shutdown_stub(runtime.data.path());

    let assertion = cli_with_isolated_runtime(&runtime)
        .env("WENLAN_BIND_ADDR", bind_addr_from_stub_host(&host))
        .args(["background", "off"])
        .assert();
    assert!(
        close_header
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("shutdown stub must report the request header"),
        "shutdown POST must request connection close"
    );
    assertion
        .success()
        .stdout(predicate::str::contains("Wenlan is stopped."));
}

#[cfg(target_os = "macos")]
#[test]
fn background_off_ignores_remote_wenlan_host_for_local_lifecycle() {
    let runtime = IsolatedRuntime::new();
    let (local_host, local_requests) = spawn_shutdown_stub(runtime.data.path());
    let (remote_host, remote_requests) = spawn_shutdown_stub(runtime.data.path());

    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_HOST", remote_host)
        .env("WENLAN_BIND_ADDR", bind_addr_from_stub_host(&local_host))
        .args(["background", "off"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Wenlan is stopped."));

    assert_eq!(
        local_requests
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("CLI must shut down the local bind address"),
        "POST /api/shutdown HTTP/1.1\r\n"
    );
    assert!(
        remote_requests
            .recv_timeout(std::time::Duration::from_millis(100))
            .is_err(),
        "background lifecycle must never target remote WENLAN_HOST"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn background_off_succeeds_when_launchd_job_is_already_absent() {
    let runtime = IsolatedRuntime::new();
    write_owned_launch_agent(&runtime, runtime.data.path());
    let log = runtime.data.path().join("already-absent-launchctl.log");
    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_TEST_LAUNCHCTL_LOG", &log)
        .args(["background", "off"])
        .assert()
        .success();
    let calls = fs::read_to_string(&log).unwrap();
    assert!(calls.lines().any(|line| line.starts_with("print gui/")));
    assert!(!calls
        .lines()
        .any(|line| line.starts_with("bootout ") || line.starts_with("stop ")));
    assert!(runtime.service_unit_path().exists());
}

#[cfg(target_os = "macos")]
#[test]
fn background_off_http_failure_never_reaches_supervisor() {
    let runtime = IsolatedRuntime::new();
    write_owned_launch_agent(&runtime, runtime.data.path());
    let (host, requests) = spawn_shutdown_failure_stub(runtime.data.path());
    let log = runtime.data.path().join("http-failure-launchctl.log");
    cli_with_isolated_runtime(&runtime)
        .env("WENLAN_TEST_LAUNCHCTL_LOG", &log)
        .env("WENLAN_BIND_ADDR", bind_addr_from_stub_host(&host))
        .args(["background", "off"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("daemon returned an error"));
    assert!(requests
        .recv_timeout(std::time::Duration::from_secs(2))
        .is_ok());
    assert!(fs::read_to_string(&log).unwrap_or_default().is_empty());
    assert!(!runtime.data.path().join("autostart.off").exists());
}

#[cfg(target_os = "macos")]
#[test]
fn stale_plist_cannot_control_a_loaded_foreign_or_running_job() {
    for running in [false, true] {
        let runtime = IsolatedRuntime::new();
        write_owned_launch_agent(&runtime, runtime.data.path());
        let other = tempfile::tempdir().unwrap();
        let log = runtime.data.path().join("runtime-ownership.log");
        cli_with_isolated_runtime(&runtime)
            .env("WENLAN_TEST_LAUNCHCTL_LOG", &log)
            .env(
                "WENLAN_TEST_LAUNCHCTL_LOADED_ROOT",
                if running {
                    runtime.data.path()
                } else {
                    other.path()
                },
            )
            .env(
                "WENLAN_TEST_LAUNCHCTL_PID",
                if running { "123" } else { "" },
            )
            .args(["background", "off"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("Refusing lifecycle control"));
        let calls = fs::read_to_string(log).unwrap_or_default();
        assert!(!calls.lines().any(|line| !line.starts_with("print ")));
        assert!(!runtime.data.path().join("autostart.off").exists());
    }
}

#[test]
fn ux_graph_8_terminal_prints_topic_names() {
    let body = serde_json::json!({"changes": [{
        "id": 7, "memory_id": "memory", "old_topic_id": "old-id",
        "old_topic_name": "Alpha", "new_topic_id": "new-id", "new_topic_name": "Beta",
        "writer": "link_entity_route", "reason": "linked", "created_at": 0, "undone": false
    }]})
    .to_string();
    let (host, requests) = common::spawn_stub(vec![("GET /api/memory/memory/topic-changes", body)]);
    cli()
        .env("WENLAN_HOST", host)
        .env_remove("WENLAN_SPACE")
        .env_remove("WENLAN_DEFAULT_SPACE")
        .args(["entities", "topic-changes", "memory", "--format", "table"])
        .assert()
        .success()
        .stdout(predicate::str::contains("7  Alpha → Beta"))
        .stdout(predicate::str::contains("A person or tool"))
        .stdout(predicate::str::contains("linked to a topic"))
        .stdout(predicate::str::contains("old-id").not())
        .stdout(predicate::str::contains("new-id").not());
    assert_eq!(
        requests.recv().unwrap().0,
        "GET /api/memory/memory/topic-changes"
    );
}

#[test]
fn ux_graph_8_terminal_undoes_a_move_or_says_why_not() {
    let undo = |body: &str| {
        let (host, requests) = common::spawn_stub(vec![(
            "POST /api/memory/topic-changes/7/undo",
            body.to_string(),
        )]);
        let assert = cli()
            .env("WENLAN_HOST", host)
            .env_remove("WENLAN_SPACE")
            .env_remove("WENLAN_DEFAULT_SPACE")
            .args(["entities", "undo-topic-change", "7", "--format", "table"])
            .assert();
        assert_eq!(
            requests.recv().unwrap().0,
            "POST /api/memory/topic-changes/7/undo"
        );
        assert
    };
    undo(r#"{"undo_id":8}"#)
        .success()
        .stdout(predicate::str::contains(
            "Topic move 7 undone. The undo is move 8.",
        ));
    undo(r#"409:{"error":"the earlier topic is archived; restore it to put its memories back"}"#)
        .failure()
        .stderr(predicate::str::contains("archived; restore it"));
}
