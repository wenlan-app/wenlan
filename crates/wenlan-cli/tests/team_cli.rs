// SPDX-License-Identifier: Apache-2.0
//! `wenlan team`: argument parsing, and what each command asks a daemon for
//! and prints, against a scripted stub. The daemon's own behavior is covered
//! by wenlan-server tests; nothing here reaches a real daemon.

mod common;

use assert_cmd::Command;
use serde_json::json;

const SERVER: &str = "http://team.test:7879";
const LINK: &str = "http://team.test:7879/join#wlt_abc";

fn cli() -> Command {
    let mut command = Command::cargo_bin("wenlan").expect("wenlan binary built");
    command
        .env("WENLAN_NO_AUTOSTART", "1")
        .env_remove("WENLAN_AGENT_NAME")
        .env_remove("WENLAN_SESSION")
        .env_remove("CODEX_THREAD_ID");
    common::outside_ai_tools(&mut command);
    command
}

#[test]
fn team_subcommands_help_exits_zero() {
    for args in [
        &["team", "--help"][..],
        &["team", "status", "--help"][..],
        &["team", "start", "--help"][..],
        &["team", "stop", "--help"][..],
        &["team", "invite", "--help"][..],
        &["team", "leave", "--help"][..],
        // The name `invite` had before; scripts that use it keep working.
        &["team", "add", "--help"][..],
        &["team", "update", "--help"][..],
        &["team", "remove", "--help"][..],
        &["team", "new-key", "--help"][..],
        &["team", "role", "--help"][..],
        &["team", "host", "--help"][..],
        &["team", "join", "--help"][..],
        &["team", "rules", "proposals", "--help"][..],
        &["team", "rules", "propose", "--help"][..],
        &["team", "rules", "proposals", "decide", "--help"][..],
        &["team", "rules", "shared", "--help"][..],
        &["team", "rules", "share", "--help"][..],
        &["team", "rules", "unshare", "--help"][..],
        &["team", "rules", "offer", "--help"][..],
        &["team", "skills", "offer", "--help"][..],
        &["team", "skills", "decide", "--help"][..],
    ] {
        cli().args(args).assert().success();
    }
}

#[test]
fn team_help_points_people_to_publication_commands() {
    let output = cli().args(["team", "--help"]).output().expect("run wenlan");
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout);
    for line in [
        "draft         Prepare a private publication draft.",
        "publish       Review and publish a personal item.",
        "withdraw      Withdraw a team item and its revisions.",
        "create-space  Create a team Space for published pages.",
        "grant         Set a member's team-library access.",
    ] {
        assert!(help.contains(line), "missing {line:?} in {help}");
    }
}

/// PR5 design test 5 (CLI half): an AI tool's terminal is refused before
/// the CLI contacts any daemon (port 1 never answers).
#[test]
fn team_rules_refuse_an_ai_tool_before_the_daemon() {
    let rules = std::env::temp_dir().join("wenlan-team-rules-cli-test.md");
    std::fs::write(&rules, "- A rule").unwrap();
    let rules = rules.to_str().unwrap();
    for (name, value) in [
        ("WENLAN_SESSION", "codex:fixture"),
        ("WENLAN_AGENT_NAME", "codex"),
    ] {
        for args in [
            &["team", "rules", "proposals"][..],
            &["team", "rules", "propose", "--space", "Roadmap", rules][..],
            &["team", "rules", "proposals", "decide", "abc", "--accept"][..],
            &["team", "rules", "shared"][..],
            &["team", "rules", "share", "--rule", "Writing"][..],
            &[
                "team", "rules", "unshare", "--rule", "Writing", "--space", "Roadmap",
            ][..],
        ] {
            let out = cli()
                .env("WENLAN_HOST", "http://127.0.0.1:1")
                .env(name, value)
                .args(args)
                .assert()
                .failure();
            let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
            assert!(
                stderr.contains("Only you can review the team's Rules"),
                "{name} {args:?}: {stderr}"
            );
        }
    }
}

/// The person's list names the Space, the text, who proposed it and when;
/// `propose` sends the Space and the file's whole text.
#[test]
fn team_rules_list_and_propose_use_the_host_routes() {
    let data_root = tempfile::tempdir().unwrap();
    std::fs::write(
        wenlan_types::person_key::path_in(data_root.path()),
        "ab".repeat(32),
    )
    .unwrap();
    let health =
        json!({"status":"ok","db_initialized":true,"version":"test","data_root":data_root.path()});
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", health.to_string()),
        (
            "POST /api/team/rules/proposals",
            json!([{
                "space": "Roadmap",
                "author_name": "Amy",
                "id": "p1",
                "author": "member-1",
                "markdown": "- Ship behind a flag.",
                "base": "b1",
                "proposed_at": "2026-11-27T00:00:00Z"
            }, {
                "space": "everyone",
                "id": "p2",
                "author": "member-2",
                "markdown": "- Write the test first.",
                "base": "b2",
                "proposed_at": "2026-11-27T01:00:00Z"
            }])
            .to_string(),
        ),
    ]);
    let (ok, stdout, stderr) =
        run_with_data_root(&host, &["team", "rules", "proposals"], data_root.path());
    assert!(ok, "{stderr}");
    assert!(
        stdout.contains(
            "p1  Amy offers a change to \"Roadmap\"  2026-11-27T00:00:00Z\n    - Ship behind a flag."
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains("p2  Someone offers a change to Everywhere"),
        "{stdout}"
    );
    assert!(served(&requests)
        .iter()
        .any(|(line, _)| line == "POST /api/team/rules/proposals"));

    let file = data_root.path().join("rules.md");
    std::fs::write(&file, "- Ship behind a flag.\n").unwrap();
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", health.to_string()),
        ("POST /api/team/rules/propose", json!("p3").to_string()),
    ]);
    let (ok, stdout, stderr) = run_with_data_root(
        &host,
        &[
            "team",
            "rules",
            "propose",
            "--space",
            "Roadmap",
            file.to_str().unwrap(),
        ],
        data_root.path(),
    );
    assert!(ok, "{stderr}");
    assert!(stdout.contains("p3"), "{stdout}");
    let sent = served(&requests);
    let (_, body) = sent
        .iter()
        .find(|(line, _)| line == "POST /api/team/rules/propose")
        .expect("propose was sent");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(body).unwrap(),
        json!({"space":"Roadmap","markdown":"- Ship behind a flag.\n"})
    );
}

/// The strict `WENLAN_SPACE` pin refuses every team Rules command before
/// the daemon is asked (port 1 never answers), `propose --space` included.
#[test]
fn team_rules_refuse_a_wenlan_space_pin() {
    let rules = std::env::temp_dir().join("wenlan-team-rules-pin-test.md");
    std::fs::write(&rules, "- A rule").unwrap();
    let rules = rules.to_str().unwrap();
    for args in [
        &["team", "rules", "proposals"][..],
        &["team", "rules", "propose", "--space", "Roadmap", rules][..],
        &["team", "rules", "proposals", "decide", "abc", "--accept"][..],
        &["team", "rules", "shared"][..],
        &["team", "rules", "share", "--rule", "Writing"][..],
        &[
            "team", "rules", "unshare", "--rule", "Writing", "--space", "Roadmap",
        ][..],
    ] {
        let out = cli()
            .env("WENLAN_HOST", "http://127.0.0.1:1")
            .env("WENLAN_SPACE", "Roadmap")
            .args(args)
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(
            stderr.contains("Run without WENLAN_SPACE"),
            "{args:?}: {stderr}"
        );
    }
}

/// `decide` needs a person at a terminal to type yes.
#[test]
fn team_rules_decide_needs_a_terminal() {
    let out = cli()
        .env("WENLAN_HOST", "http://127.0.0.1:1")
        .args(["team", "rules", "proposals", "decide", "abc", "--reject"])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(
        stderr.contains("answer y at its \"Type y to go on\" prompt"),
        "{stderr}"
    );
    let out = cli()
        .args(["team", "rules", "proposals", "decide", "abc"])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("--accept|--not-now"), "{stderr}");
}

/// Sharing and taking back are one yes each, so they need a person at a
/// terminal too; the daemon is never asked (port 1 never answers).
#[test]
fn team_rules_share_needs_a_terminal() {
    for args in [
        &["team", "rules", "share", "--rule", "Writing"][..],
        &[
            "team", "rules", "unshare", "--rule", "Writing", "--space", "Roadmap",
        ][..],
    ] {
        let out = cli()
            .env("WENLAN_HOST", "http://127.0.0.1:1")
            .args(args)
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(
            stderr.contains("answer y at its \"Type y to go on\" prompt"),
            "{args:?}: {stderr}"
        );
    }
}

/// `shared` reads the host's approved Rules as the person, without a
/// terminal, and prints each page under its name.
#[test]
fn team_rules_shared_reads_the_host_route() {
    let data_root = tempfile::tempdir().unwrap();
    std::fs::write(
        wenlan_types::person_key::path_in(data_root.path()),
        "ab".repeat(32),
    )
    .unwrap();
    let health =
        json!({"status":"ok","db_initialized":true,"version":"test","data_root":data_root.path()});
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", health.to_string()),
        (
            "GET /api/team/rules/shared",
            json!({"team":"Fixture team","scopes":[
                {"space":"everyone","markdown":"## Writing\n\n- Keep it short.\n"},
                {"space":"Roadmap","markdown":""}
            ]})
            .to_string(),
        ),
    ]);
    let (ok, stdout, stderr) =
        run_with_data_root(&host, &["team", "rules", "shared"], data_root.path());
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Team: Fixture team"), "{stdout}");
    assert!(
        stdout.contains("everyone\n## Writing\n\n- Keep it short."),
        "{stdout}"
    );
    assert!(stdout.contains("Roadmap"), "{stdout}");
    assert!(served(&requests)
        .iter()
        .any(|(line, _)| line == "GET /api/team/rules/shared"));
}

/// `team skills share` and `unshare` ask once at a terminal, and refuse
/// without one before the daemon is asked (port 1 never answers).
#[test]
fn team_skills_share_needs_a_terminal() {
    for args in [
        &["team", "skills", "share", "ship", "--everywhere"][..],
        &["team", "skills", "share", "ship", "--space", "Roadmap"][..],
        &["team", "skills", "unshare", "ship"][..],
    ] {
        let out = cli()
            .env("WENLAN_HOST", "http://127.0.0.1:1")
            .args(args)
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(
            stderr.contains("answer y at its \"Type y to go on\" prompt"),
            "{args:?}: {stderr}"
        );
    }
}

/// `team skills shared` reads the host's list as the person, without a
/// terminal, and says which skill changed since it was shared.
#[test]
fn team_skills_shared_reads_the_host_route() {
    let data_root = tempfile::tempdir().unwrap();
    std::fs::write(
        wenlan_types::person_key::path_in(data_root.path()),
        "ab".repeat(32),
    )
    .unwrap();
    let health =
        json!({"status":"ok","db_initialized":true,"version":"test","data_root":data_root.path()});
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", health.to_string()),
        (
            "GET /api/team/skills/shared",
            json!({"team":"Fixture team","skills":[
                {"name":"ship","space":"everyone","revision":"a","changed_since_shared":true},
                {"name":"review","space":"Roadmap","revision":"b"},
                {"name":"notes","space":"everyone","revision":"c","changed_since_shared":true,
                 "teammate_change":{"author_name":"Amy","accepted_at":"2026-12-10T09:30:00+00:00"}}
            ]})
            .to_string(),
        ),
    ]);
    let (ok, stdout, stderr) =
        run_with_data_root(&host, &["team", "skills", "shared"], data_root.path());
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Team: Fixture team"), "{stdout}");
    assert!(stdout.contains("ship · everywhere\n  Changed since shared: run wenlan team skills share ship --everywhere to update the team's copy."), "{stdout}");
    assert!(stdout.contains("review · in \"Roadmap\""), "{stdout}");
    assert!(stdout.contains("notes · everywhere\n  The team's copy has a change from Amy you accepted on 2026-12-10, so it differs from your own skill."), "{stdout}");
    assert!(served(&requests)
        .iter()
        .any(|(line, _)| line == "GET /api/team/skills/shared"));
}

/// `received` reads what this computer received as the person, without a
/// terminal, and says where each page applies.
#[test]
fn team_rules_received_reads_the_local_route() {
    let data_root = tempfile::tempdir().unwrap();
    std::fs::write(
        wenlan_types::person_key::path_in(data_root.path()),
        "ab".repeat(32),
    )
    .unwrap();
    let health =
        json!({"status":"ok","db_initialized":true,"version":"test","data_root":data_root.path()});
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", health.to_string()),
        (
            "GET /api/team/rules/received",
            json!({"teams":[{"team":"Fixture team","url":"http://team.test:7879",
                "fetched_at":"2026-12-09T10:00:00Z","reachable":true,"scopes":[
                {"place":{"kind":"everywhere"},"markdown":"- Write the test first.\n"},
                {"place":{"kind":"project","space":"Roadmap","repository":"not_here"},
                 "markdown":"- Ship behind a flag.\n"}
            ]}]})
            .to_string(),
        ),
    ]);
    let (ok, stdout, stderr) =
        run_with_data_root(&host, &["team", "rules", "received"], data_root.path());
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Team: Fixture team"), "{stdout}");
    assert!(
        stdout.contains("Everywhere\n      - Write the test first."),
        "{stdout}"
    );
    assert!(
        stdout.contains("In the project \"Roadmap\" (its repository is not on this computer yet)"),
        "{stdout}"
    );
    assert!(served(&requests)
        .iter()
        .any(|(line, _)| line == "GET /api/team/rules/received"));
}

/// UX-RULE-SHARE-5: `offer` sends the page and the file's whole text as
/// the person from their own terminal, and as their AI tool from one that
/// named an AI tool; a refusal fails with the next step, and `--withdraw`
/// takes an offer back.
#[test]
fn ux_rule_share_5_team_rules_offer_goes_as_the_person_or_their_ai_tool() {
    let data_root = tempfile::tempdir().unwrap();
    std::fs::write(
        wenlan_types::person_key::path_in(data_root.path()),
        "ab".repeat(32),
    )
    .unwrap();
    let file = data_root.path().join("rules.md");
    std::fs::write(&file, "- Write the test first.\n- Keep it short.\n").unwrap();
    let file = file.to_str().unwrap();
    let health =
        json!({"status":"ok","db_initialized":true,"version":"test","data_root":data_root.path()});
    let sent = json!({"team":"Acme","url":SERVER,"by_ai_tool":false,
        "outcome":"sent","id":"offer-1","space":"everyone"});

    // The person's own terminal.
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", health.to_string()),
        (
            "POST /api/team/rules/offer",
            format!("AUTH403 x-wenlan-caller person {sent}"),
        ),
    ]);
    let (ok, stdout, stderr) = run_with_data_root(
        &host,
        &["team", "rules", "offer", "--space", "everyone", file],
        data_root.path(),
    );
    assert!(ok, "{stderr}");
    assert!(
        stdout.starts_with("Sent. Acme's owner or an admin decides; once accepted it reaches your tools with the team's rules.\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains("wenlan team rules offer --withdraw offer-1"),
        "{stdout}"
    );
    let (_, body) = served(&requests)
        .into_iter()
        .find(|(line, _)| line == "POST /api/team/rules/offer")
        .expect("offer sent");
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        body,
        json!({"space":"everyone","markdown":"- Write the test first.\n- Keep it short.\n"})
    );

    // A terminal that named an AI tool: not refused, and it goes as that.
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", health.to_string()),
        (
            "POST /api/team/rules/offer",
            format!("AUTH403 x-agent-name codex {sent}"),
        ),
    ]);
    let output = cli()
        .env("WENLAN_HOST", &host)
        .env("WENLAN_DATA_DIR", data_root.path())
        .env("WENLAN_AGENT_NAME", "codex")
        .args(["--format", "table", "team", "rules", "offer"])
        .args(["--space", "everyone", "--team", "Acme", file])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (_, body) = served(&requests)
        .into_iter()
        .find(|(line, _)| line == "POST /api/team/rules/offer")
        .expect("offer sent");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["team"],
        "Acme"
    );

    // Out of date: nothing was sent, and the next step is the last line.
    let (host, _requests) = common::spawn_stub(vec![
        ("GET /api/health", health.to_string()),
        (
            "POST /api/team/rules/offer",
            json!({"team":"Acme","url":SERVER,"outcome":"refused","code":"stale",
                "error":"The team's rules changed since you read them.",
                "current_markdown":"- The owner's own change.\n"})
            .to_string(),
        ),
    ]);
    let (ok, _, stderr) = run_with_data_root(
        &host,
        &["team", "rules", "offer", "--space", "everyone", file],
        data_root.path(),
    );
    assert!(!ok);
    assert!(
        stderr
            .lines()
            .next()
            .unwrap_or_default()
            .ends_with("Read the current text with: wenlan team rules received"),
        "{stderr}"
    );

    // Taken back.
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", health.to_string()),
        (
            "POST /api/team/rules/offer/offer-1/withdraw",
            json!({"team":"Acme","url":SERVER,"outcome":"withdrawn",
                "id":"offer-1","space":"everyone"})
            .to_string(),
        ),
    ]);
    let (ok, stdout, stderr) = run_with_data_root(
        &host,
        &["team", "rules", "offer", "--withdraw", "offer-1"],
        data_root.path(),
    );
    assert!(ok, "{stderr}");
    assert_eq!(stdout, "Taken back. The team's rules stay as they were.\n");
    assert!(served(&requests)
        .iter()
        .any(|(line, _)| line == "POST /api/team/rules/offer/offer-1/withdraw"));
}

/// An offer from a terminal that only carries an AI session goes with that
/// session, never as the person.
#[test]
fn an_offer_from_an_ai_session_goes_with_the_session() {
    let data_root = tempfile::tempdir().unwrap();
    std::fs::write(
        wenlan_types::person_key::path_in(data_root.path()),
        "ab".repeat(32),
    )
    .unwrap();
    let file = data_root.path().join("rules.md");
    std::fs::write(&file, "- Write the test first.\n").unwrap();
    let file = file.to_str().unwrap();
    let health =
        json!({"status":"ok","db_initialized":true,"version":"test","data_root":data_root.path()});
    let sent = json!({"team":"Acme","url":SERVER,"by_ai_tool":true,
        "outcome":"sent","id":"offer-1","name":"ship","space":"everyone"});

    for (route, args) in [
        (
            "POST /api/team/rules/offer",
            &["team", "rules", "offer", "--space", "everyone", file][..],
        ),
        (
            "POST /api/team/skills/offer",
            &["team", "skills", "offer", "ship"][..],
        ),
    ] {
        let (host, requests) = common::spawn_stub(vec![
            ("GET /api/health", health.to_string()),
            (
                route,
                format!("AUTH403 x-wenlan-session codex:fixture {sent}"),
            ),
        ]);
        let output = cli()
            .env("WENLAN_HOST", &host)
            .env("WENLAN_DATA_DIR", data_root.path())
            .env("WENLAN_SESSION", "codex:fixture")
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{route}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(served(&requests).iter().any(|(line, _)| line == route));
    }
}

/// UX-MEM-9: an AI session cannot turn following on.
#[test]
fn ux_mem_9_an_ai_session_does_not_turn_following_on() {
    let (host, requests) = common::spawn_stub(vec![("GET /api/health", "{}".into())]);
    let output = cli()
        .env("WENLAN_HOST", &host)
        .env("WENLAN_SESSION", "codex:fixture")
        .args(["sources", "ai-memory", "start"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(
        said.contains("Only you can change what Wenlan reads"),
        "{said}"
    );
    assert_eq!(requests.try_iter().count(), 0, "{said}");
}

/// The setup commands send their own requests; those name the session too.
#[test]
fn a_setup_request_from_an_ai_session_names_the_session() {
    let data_root = tempfile::tempdir().unwrap();
    let (host, _requests) = common::spawn_stub(vec![(
        "DELETE /api/setup/anthropic-key",
        "AUTH403 x-wenlan-session codex:fixture {}".to_string(),
    )]);
    let output = cli()
        .env("WENLAN_HOST", &host)
        .env("WENLAN_DATA_DIR", data_root.path())
        .env("WENLAN_SESSION", "codex:fixture")
        .args(["keys", "clear", "anthropic"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(said.contains("from the running daemon"), "{said}");
}

/// A refusal stands: the setup commands stop with it and write no config.
/// The run's tool name goes with them, so the daemon can refuse them.
#[test]
fn a_refused_setup_command_writes_no_config() {
    for (route, args) in [
        (
            "PUT /api/setup/anthropic-key",
            &["keys", "set", "anthropic", "--env", "FIXTURE_KEY"][..],
        ),
        (
            "DELETE /api/setup/anthropic-key",
            &["keys", "clear", "anthropic"][..],
        ),
        (
            "GET /api/config",
            &["setup", "--basic", "--config-only"][..],
        ),
        ("GET /api/config", &["models", "clear"][..]),
    ] {
        let data_root = tempfile::tempdir().unwrap();
        let config = data_root.path().join("config.json");
        let before = r#"{"anthropic_api_key":"fixture-kept","background_ai_enabled":true}"#;
        std::fs::write(&config, before).unwrap();
        // The stub refuses a request that lacks a header nothing sends.
        let (host, requests) =
            common::spawn_stub(vec![(route, "AUTH403 x-fixture never {}".to_string())]);
        let output = cli()
            .env("WENLAN_HOST", &host)
            .env("WENLAN_DATA_DIR", data_root.path())
            .env("HOME", data_root.path())
            .env("FIXTURE_KEY", "fixture-new")
            // Anthropic is not asked about the fixture.
            .env("HTTPS_PROXY", "http://127.0.0.1:9")
            .env("https_proxy", "http://127.0.0.1:9")
            .env("NO_PROXY", "")
            .env("no_proxy", "")
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}: {output:?}");
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(said.contains("403"), "{args:?}: {said}");
        assert_eq!(
            std::fs::read_to_string(&config).unwrap(),
            before,
            "{args:?}"
        );
        let (line, _) = requests
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        assert!(line.starts_with(route), "{args:?}: {line}");
    }

    // Nothing answers at all: the command writes the config itself.
    let data_root = tempfile::tempdir().unwrap();
    let config = data_root.path().join("config.json");
    std::fs::write(&config, r#"{"anthropic_api_key":"fixture-kept"}"#).unwrap();
    // A key Anthropic refuses is not saved; one it cannot be asked about is,
    // and says so.
    for (key, saved, says) in [
        ("two\nlines", "fixture-kept", "so it was not saved"),
        ("fixture-new", "fixture-new", "could not check the key"),
    ] {
        let output = cli()
            .env("WENLAN_HOST", "http://127.0.0.1:9")
            .env("WENLAN_DATA_DIR", data_root.path())
            .env("FIXTURE_KEY", key)
            .env("HTTPS_PROXY", "http://127.0.0.1:9")
            .env("https_proxy", "http://127.0.0.1:9")
            .env("NO_PROXY", "")
            .env("no_proxy", "")
            .args(["keys", "set", "anthropic", "--env", "FIXTURE_KEY"])
            .output()
            .unwrap();
        let said = format!("{output:?}");
        assert!(said.contains(says), "{said}");
        let config = std::fs::read_to_string(&config).unwrap();
        assert!(config.contains(saved), "{config}");
    }
    cli()
        .env("WENLAN_HOST", "http://127.0.0.1:9")
        .env("WENLAN_DATA_DIR", data_root.path())
        .args(["keys", "clear", "anthropic"])
        .assert()
        .success();
    assert!(!std::fs::read_to_string(&config)
        .unwrap()
        .contains("fixture-new"));

    let (host, _requests) = common::spawn_stub(vec![(
        "DELETE /api/setup/anthropic-key",
        "AUTH403 x-agent-name codex {}".to_string(),
    )]);
    let output = cli()
        .env("WENLAN_HOST", &host)
        .env("WENLAN_DATA_DIR", data_root.path())
        .env("WENLAN_AGENT_NAME", "codex")
        .args(["keys", "clear", "anthropic"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(said.contains("from the running daemon"), "{said}");
}

/// UX-SKILL-SHARE-4: `team skills offer --from` sends the folder's text
/// files (hidden ones left out) as the person, and as their AI tool from a
/// terminal that named one; a refusal fails with the person's own next
/// step; `--withdraw` takes an offer back; `decide` needs a terminal.
#[test]
fn ux_skill_share_4_team_skills_offer_goes_as_the_person_or_their_ai_tool() {
    let data_root = tempfile::tempdir().unwrap();
    std::fs::write(
        wenlan_types::person_key::path_in(data_root.path()),
        "ab".repeat(32),
    )
    .unwrap();
    let folder = data_root.path().join("ship");
    std::fs::create_dir_all(folder.join("notes")).unwrap();
    std::fs::write(folder.join("SKILL.md"), "---\nname: ship\n---\nShip it.\n").unwrap();
    std::fs::write(folder.join("notes/steps.md"), "1. Tag.\n").unwrap();
    std::fs::write(folder.join(".DS_Store"), "x").unwrap();
    let from = folder.to_str().unwrap();
    let health =
        json!({"status":"ok","db_initialized":true,"version":"test","data_root":data_root.path()});
    let sent = json!({"team":"Acme","url":SERVER,"by_ai_tool":false,
        "outcome":"sent","id":"offer-1","name":"ship","space":"everyone"});

    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", health.to_string()),
        (
            "POST /api/team/skills/offer",
            format!("AUTH403 x-wenlan-caller person {sent}"),
        ),
    ]);
    let (ok, stdout, stderr) = run_with_data_root(
        &host,
        &["team", "skills", "offer", "ship", "--from", from],
        data_root.path(),
    );
    assert!(ok, "{stderr}");
    assert!(stdout.starts_with("Sent. Acme's owner decides"), "{stdout}");
    assert!(
        stdout.contains("wenlan team skills offer --withdraw offer-1"),
        "{stdout}"
    );
    let (_, body) = served(&requests)
        .into_iter()
        .find(|(line, _)| line == "POST /api/team/skills/offer")
        .expect("offer sent");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body).unwrap(),
        json!({"name":"ship","files":[
            {"path":"SKILL.md","text":"---\nname: ship\n---\nShip it.\n"},
            {"path":"notes/steps.md","text":"1. Tag.\n"}
        ]})
    );

    // A terminal that named an AI tool: not refused, and it goes as that.
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", health.to_string()),
        (
            "POST /api/team/skills/offer",
            format!("AUTH403 x-agent-name codex {sent}"),
        ),
    ]);
    let output = cli()
        .env("WENLAN_HOST", &host)
        .env("WENLAN_DATA_DIR", data_root.path())
        .env("WENLAN_AGENT_NAME", "codex")
        .args(["--format", "table", "team", "skills", "offer", "ship"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(served(&requests)
        .iter()
        .any(|(line, _)| line == "POST /api/team/skills/offer"));

    // Refused: nothing was sent, and the last step is the person's own.
    let (host, _requests) = common::spawn_stub(vec![
        ("GET /api/health", health.to_string()),
        (
            "POST /api/team/skills/offer",
            json!({"team":"Acme","url":SERVER,"outcome":"refused","code":"no_copy",
                "error":"This computer has no changed copy of \"ship\" to offer, so nothing was sent."})
            .to_string(),
        ),
    ]);
    let (ok, _, stderr) = run_with_data_root(
        &host,
        &["team", "skills", "offer", "ship"],
        data_root.path(),
    );
    assert!(!ok);
    assert!(
        stderr.contains("Offer it again with: wenlan team skills offer ship"),
        "{stderr}"
    );

    // Taken back.
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", health.to_string()),
        (
            "POST /api/team/skills/offer/offer-1/withdraw",
            json!({"team":"Acme","url":SERVER,"outcome":"withdrawn",
                "id":"offer-1","name":"ship","space":"everyone"})
            .to_string(),
        ),
    ]);
    let (ok, stdout, stderr) = run_with_data_root(
        &host,
        &["team", "skills", "offer", "--withdraw", "offer-1"],
        data_root.path(),
    );
    assert!(ok, "{stderr}");
    assert_eq!(stdout, "Taken back. The team's skill stays as it was.\n");
    assert!(served(&requests)
        .iter()
        .any(|(line, _)| line == "POST /api/team/skills/offer/offer-1/withdraw"));

    // Deciding is the host person's, at their own terminal.
    let out = cli()
        .env("WENLAN_HOST", "http://127.0.0.1:1")
        .args(["team", "skills", "decide", "offer-1", "--accept"])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(
        stderr.contains("answer y at its \"Type y to go on\" prompt"),
        "{stderr}"
    );
}

#[test]
fn team_add_accepts_repeated_spaces_with_read_suffix() {
    // Parsing succeeds; the run then fails only because no daemon answers.
    let out = cli()
        .env("WENLAN_HOST", "http://127.0.0.1:1")
        .args([
            "team",
            "add",
            "Ana",
            "--access",
            "Work",
            "--access",
            "Notes:read",
            "--url",
            "https://wenlan.example.com",
        ])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(!stderr.contains("unexpected argument"), "{stderr}");
    assert!(!stderr.contains("invalid value"), "{stderr}");
}

#[test]
fn team_add_rejects_empty_space_name() {
    cli()
        .args(["team", "add", "Ana", "--access", ":read"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("the Space name is empty"));
}

#[test]
fn team_add_and_remove_require_their_arguments() {
    cli().args(["team", "add"]).assert().failure();
    cli().args(["team", "remove"]).assert().failure();
    cli().args(["team", "new-key"]).assert().failure();
    cli().args(["team", "host"]).assert().failure();
    cli().args(["team", "join"]).assert().failure();
}

#[test]
fn team_update_without_changes_is_refused_before_any_call() {
    cli()
        .args(["team", "update", "abc"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("nothing to change"));
}

/// `--access` is all they can use from then on: team-wide access goes with
/// it, the reply says so, and `status` never hides it.
#[test]
fn team_update_access_ends_team_wide_access_and_says_so() {
    let wide = json!({ "id": "m1", "name": "Amy", "spaces": [], "added_at": "2026-11-15T00:00:00Z",
                       "library_access": "read" });
    let mut limited = wide.clone();
    limited["spaces"] = json!([{ "space": "Product", "access": "read" }]);
    limited.as_object_mut().unwrap().remove("library_access");
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", "{}".to_string()),
        ("GET /api/team", team_status(vec![wide.clone()])),
        ("PUT /api/team/members/m1", limited.to_string()),
    ]);
    let (ok, stdout, stderr) = run(
        &host,
        &["team", "update", "Amy", "--access", "Product:read"],
    );
    assert!(ok, "{stderr}");
    assert!(
        stdout.contains("Updated Amy: Product (read).")
            && stdout.contains("no longer have everything open to the team")
            && stdout.contains("wenlan team grant \"Amy\" read"),
        "{stdout}"
    );
    let sent = served(&requests);
    let body: serde_json::Value = serde_json::from_str(&sent.last().unwrap().1).unwrap();
    assert_eq!(body["only_these"], json!(true));

    let (host, _requests) = common::spawn_stub(vec![
        ("GET /api/team", team_status(vec![wide])),
        ("GET /api/team/membership", "[]".to_string()),
        ("GET /api/shared", json!({"shares": []}).to_string()),
    ]);
    let (ok, stdout, stderr) = run(&host, &["team", "status"]);
    assert!(ok, "{stderr}");
    assert!(
        stdout.contains("everything open to the team (read)"),
        "{stdout}"
    );
}

#[test]
fn team_join_as_requires_space() {
    cli()
        .args(["team", "join", "https://x#wlt_a", "--as", "Local"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("--server-space"));
}

fn member(id: &str, name: &str) -> serde_json::Value {
    json!({ "id": id, "name": name, "spaces": [], "added_at": "2026-11-15T00:00:00Z" })
}

fn team_status(members: Vec<serde_json::Value>) -> String {
    json!({
        "team": { "id": "t1", "name": "Acme" },
        "members": members,
        "spaces": ["Product"],
        "listening": "0.0.0.0:7879",
        "url": SERVER,
    })
    .to_string()
}

fn me(spaces: serde_json::Value) -> serde_json::Value {
    json!({
        "member_id": "m1",
        "name": "Amy",
        "spaces": spaces,
        "team": { "id": "t1", "name": "Acme" },
    })
}

fn joined_library() -> String {
    json!({
        "teams": [{
            "team": { "id": "t1", "name": "Acme" },
            "library": {
                "state": "ready",
                "spaces": [{
                    "space": { "id": "roadmap", "name": "Roadmap", "restricted": false },
                    "pages": [{
                        "id": "page-1",
                        "title": "Launch plan",
                        "space": "Roadmap",
                        "published_by": null,
                        "published_at": null
                    }]
                }]
            }
        }]
    })
    .to_string()
}

fn space(name: &str) -> serde_json::Value {
    json!({
        "id": name, "name": name, "description": null, "suggested": false,
        "starred": false, "is_default": false, "sort_order": 0,
        "memory_count": 0, "entity_count": 0, "created_at": 0.0, "updated_at": 0.0,
    })
}

fn share(target: &str) -> serde_json::Value {
    json!({
        "kind": "space", "target": target, "folder": "/tmp/f", "host": SERVER,
        "team": { "id": "t1", "name": "Acme" },
        "member_id": "m1", "member_name": "Amy", "members": [], "last": null,
    })
}

const COUNTS: &str = r#"{"exported":0,"applied":2,"conflicts":0,"skipped":0}"#;

fn run(host: &str, args: &[&str]) -> (bool, String, String) {
    let output = cli()
        .env("WENLAN_HOST", host)
        .args(["--format", "table"])
        .args(args)
        .output()
        .expect("run wenlan");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn scratch_person_key() -> tempfile::TempDir {
    let data = tempfile::tempdir().expect("scratch data dir");
    std::fs::write(
        wenlan_types::person_key::path_in(data.path()),
        "ab".repeat(32),
    )
    .expect("person key");
    data
}

fn run_with_data(host: &str, data: &std::path::Path, args: &[&str]) -> (bool, String, String) {
    let output = cli()
        .env("WENLAN_HOST", host)
        .env("WENLAN_DATA_DIR", data)
        .args(["--format", "table"])
        .args(args)
        .output()
        .expect("run wenlan");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn run_with_data_root(
    host: &str,
    args: &[&str],
    data_root: &std::path::Path,
) -> (bool, String, String) {
    let output = cli()
        .env("WENLAN_HOST", host)
        .env("WENLAN_DATA_DIR", data_root)
        .args(["--format", "table"])
        .args(args)
        .output()
        .expect("run wenlan");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn served(requests: &std::sync::mpsc::Receiver<(String, String)>) -> Vec<(String, String)> {
    requests.try_iter().collect()
}

#[test]
fn team_draft_uses_the_shared_daemon_draft_route() {
    let data_root = tempfile::tempdir().unwrap();
    let key = "0123456789abcdef".repeat(4);
    std::fs::write(
        wenlan_types::person_key::path_in(data_root.path()),
        format!("{key}\n"),
    )
    .unwrap();
    let draft = json!({
        "item": {
            "original": {"kind":"page","id":"page-1","revision":3},
            "text": {"title":"Release page","body":"Reviewed body"}
        },
        "sources": [{
            "original": {"kind":"memory","id":"memory-1","revision":2},
            "text": {"title":"Source","body":"Source body"}
        }],
        "omitted_sources": true,
        "authorship": "human"
    });
    let (host, requests) = common::spawn_stub(vec![
        (
            "GET /api/health",
            json!({
                "status": "ok",
                "db_initialized": true,
                "version": "test",
                "data_root": data_root.path(),
            })
            .to_string(),
        ),
        (
            "GET /api/team/library/draft?kind=page&id=page-1",
            draft.to_string(),
        ),
    ]);
    let (ok, stdout, stderr) = run_with_data_root(
        &host,
        &["team", "draft", "page", "page-1"],
        data_root.path(),
    );
    assert!(ok, "{stderr}");
    let output: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(output["item"]["text"]["title"], "Release page");
    assert_eq!(output["sources"].as_array().unwrap().len(), 1);
    assert_eq!(served(&requests).len(), 2);
}

#[test]
fn team_draft_restores_specific_missing_memory_error() {
    let data_root = tempfile::tempdir().unwrap();
    let key = "0123456789abcdef".repeat(4);
    std::fs::write(
        wenlan_types::person_key::path_in(data_root.path()),
        format!("{key}\n"),
    )
    .unwrap();
    let (host, _requests) = common::spawn_stub(vec![
        (
            "GET /api/health",
            json!({ "status": "ok", "db_initialized": true, "version": "test" }).to_string(),
        ),
        (
            "GET /api/team/library/draft?kind=memory&id=missing-memory",
            "404:{\"error\":\"Personal memory not found.\"}".to_string(),
        ),
    ]);
    let (ok, _stdout, stderr) = run_with_data_root(
        &host,
        &["team", "draft", "memory", "missing-memory"],
        data_root.path(),
    );
    assert!(!ok);
    assert!(stderr.contains("Personal memory not found."), "{stderr}");
}

#[test]
fn team_draft_restores_specific_inactive_page_error() {
    let data_root = tempfile::tempdir().unwrap();
    let key = "0123456789abcdef".repeat(4);
    std::fs::write(
        wenlan_types::person_key::path_in(data_root.path()),
        format!("{key}\n"),
    )
    .unwrap();
    let (host, _requests) = common::spawn_stub(vec![
        (
            "GET /api/health",
            json!({ "status": "ok", "db_initialized": true, "version": "test" }).to_string(),
        ),
        (
            "GET /api/team/library/draft?kind=page&id=inactive-page",
            "422:{\"error\":\"The personal page must be active.\"}".to_string(),
        ),
    ]);
    let (ok, _stdout, stderr) = run_with_data_root(
        &host,
        &["team", "draft", "page", "inactive-page"],
        data_root.path(),
    );
    assert!(!ok);
    assert!(
        stderr.contains("The personal page must be active."),
        "{stderr}"
    );
}

#[test]
fn start_sends_the_team_and_says_what_comes_next() {
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", "{}".to_string()),
        ("POST /api/team/start", team_status(vec![])),
        ("GET /api/team/firewall", "null".to_string()),
    ]);
    let (ok, stdout, stderr) = run(&host, &["team", "start", "Acme", "--as", "Qi"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Started the team Acme"), "{stdout}");
    assert!(
        stdout.contains(&format!("Invite links use: {SERVER}")),
        "{stdout}"
    );
    assert!(stdout.contains("wenlan team invite <NAME>"), "{stdout}");
    let sent = served(&requests);
    let body: serde_json::Value = serde_json::from_str(&sent[1].1).unwrap();
    assert_eq!(body, json!({ "name": "Acme", "person": "Qi" }));
}

#[test]
fn start_reports_a_blocking_windows_firewall() {
    let (host, _requests) = common::spawn_stub(vec![
        ("GET /api/health", "{}".to_string()),
        ("POST /api/team/start", team_status(vec![])),
        (
            "GET /api/team/firewall",
            json!({ "program": "wenlan-server.exe", "open": false, "public_network": true })
                .to_string(),
        ),
    ]);
    let (ok, stdout, stderr) = run(&host, &["team", "start", "Acme", "--as", "Qi"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Windows Firewall"), "{stdout}");
}

#[test]
fn ux_cli_4_a_daemon_refusal_is_shown_as_its_own_sentence() {
    // The stub answers an unknown route with 404 {"error":"no such route"}.
    let (host, _requests) = common::spawn_stub(vec![
        ("GET /api/health", "{}".to_string()),
        ("GET /nothing", String::new()),
    ]);
    let (ok, _stdout, stderr) = run(&host, &["team", "rename", "Acme"]);
    assert!(!ok);
    assert!(stderr.contains("no such route"), "{stderr}");
    assert!(!stderr.contains("daemon returned"), "{stderr}");
    assert!(!stderr.contains("/api/team"), "{stderr}");
}

/// The owner's member management and `team role` answer only the person:
/// an AI tool's terminal is refused before any daemon is asked (port 1
/// never answers), and `team role` also needs a terminal for its yes.
#[test]
fn team_member_changes_refuse_an_ai_tool_before_the_daemon() {
    for (name, value) in [
        ("WENLAN_SESSION", "codex:fixture"),
        ("WENLAN_AGENT_NAME", "codex"),
    ] {
        for (args, said) in [
            (&["team", "join", LINK][..], "Only you can join a team"),
            (
                &["team", "invite", "Amy"][..],
                "Only you can change your team",
            ),
            (
                &["team", "update", "Amy", "--name", "Amy B"][..],
                "Only you can change your team",
            ),
            (
                &["team", "remove", "Amy"][..],
                "Only you can change your team",
            ),
            (
                &["team", "new-key", "Amy"][..],
                "Only you can change your team",
            ),
            (
                &["team", "role", "Amy", "admin"][..],
                "Only you can make someone an admin",
            ),
            (
                &["team", "role", "Amy", "member"][..],
                "Only you can make someone an admin",
            ),
        ] {
            let out = cli()
                .env("WENLAN_HOST", "http://127.0.0.1:1")
                .env(name, value)
                .args(args)
                .assert()
                .failure();
            let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
            assert!(stderr.contains(said), "{name} {args:?}: {stderr}");
        }
    }
    // Without a terminal there is nobody to say yes.
    let out = cli()
        .env("WENLAN_HOST", "http://127.0.0.1:1")
        .args(["team", "role", "Amy", "admin"])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(
        stderr.contains("Run this command in your own terminal"),
        "{stderr}"
    );
    // Only `admin` or `member`.
    cli()
        .args(["team", "role", "Amy", "owner"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("invalid value"));
}

/// The owner's list says who is an admin.
#[test]
fn status_names_the_team_s_admins() {
    let mut amy = member("m1", "Amy");
    amy["admin"] = json!(true);
    let (host, _requests) = common::spawn_stub(vec![
        ("GET /api/team", team_status(vec![amy, member("m2", "Bo")])),
        ("GET /api/team/membership", "[]".to_string()),
        ("GET /api/shared", json!({"shares": []}).to_string()),
    ]);
    let (ok, stdout, stderr) = run(&host, &["team", "status"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Amy · admin"), "{stdout}");
    assert!(!stdout.contains("Bo · admin"), "{stdout}");
}

#[test]
fn invite_says_which_spaces_the_person_gets() {
    let mut status: serde_json::Value = serde_json::from_str(&team_status(vec![])).unwrap();
    status["everyone"] = json!([{ "space": "Product", "access": "read" }]);
    let data = scratch_person_key();
    let health =
        json!({"status":"ok","db_initialized":true,"version":"test","data_root":data.path()});
    // The member is added as the person: with the person key, or refused.
    let added = format!(
        "AUTH403 {} {} {}",
        wenlan_types::requests::PERSON_KEY_HEADER,
        "ab".repeat(32),
        json!({ "member": member("m1", "Amy"), "key": "wlt_abc", "join_code": LINK })
    );
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/team", status.to_string()),
        ("GET /api/health", health.to_string()),
        ("POST /api/team/members", added),
    ]);
    let (ok, stdout, stderr) = run_with_data(&host, data.path(), &["team", "invite", "Amy"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains(&format!("Invite link: {LINK}")), "{stdout}");
    assert!(stdout.contains("They can use: Product (read)"), "{stdout}");
    // The id is never something to read or type.
    assert!(!stdout.contains("m1"), "{stdout}");
    assert_eq!(served(&requests).len(), 3);
}

/// Spaces made in the team library are not hosted Spaces: `team status` and
/// `team invite` count them too, and never say "none" when they were not told.
#[test]
fn library_spaces_count_as_open_to_people() {
    let data = scratch_person_key();
    let health =
        json!({"status":"ok","db_initialized":true,"version":"test","data_root":data.path()})
            .to_string();
    let reach = format!(
        "AUTH403 {} {} {}",
        wenlan_types::requests::PERSON_KEY_HEADER,
        "ab".repeat(32),
        json!({
            "spaces": ["Product"],
            "members": { "m1": [{ "space": "Product", "access": "read", "id": "s1" }] }
        })
    );
    let hosted_none = |members| {
        let mut status: serde_json::Value = serde_json::from_str(&team_status(members)).unwrap();
        status["spaces"] = json!([]);
        status.to_string()
    };
    let listed = || {
        vec![
            ("GET /api/team", hosted_none(vec![member("m1", "Amy")])),
            ("GET /api/shared", json!({ "shares": [] }).to_string()),
            ("GET /api/team/membership", "[]".to_string()),
            ("GET /api/health", health.clone()),
            ("GET /api/team/library/reach", reach.clone()),
        ]
    };
    let (host, _requests) = common::spawn_stub(listed());
    let (ok, stdout, stderr) = run_with_data(&host, data.path(), &["team", "status"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Hosted Spaces: Product"), "{stdout}");
    let amy = stdout.lines().find(|line| line.starts_with("Amy")).unwrap();
    assert!(amy.contains("Product (read)"), "{stdout}");

    // Without the person's key the list is not told, and nothing is made up.
    let no_key = tempfile::tempdir().expect("data dir without a key");
    let mut routes = listed();
    for (route, answer) in &mut routes {
        if *route == "GET /api/health" {
            *answer = json!({"status":"ok","db_initialized":true,"version":"test","data_root":no_key.path()})
                .to_string();
        }
    }
    let (host, _requests) = common::spawn_stub(routes);
    let (ok, stdout, stderr) = run_with_data(&host, no_key.path(), &["team", "status"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Hosted Spaces: not shown here"), "{stdout}");
    assert!(!stdout.contains("no Spaces"), "{stdout}");

    let (host, _requests) = common::spawn_stub(vec![
        ("GET /api/team", hosted_none(vec![])),
        ("GET /api/health", health.clone()),
        (
            "POST /api/team/members",
            json!({ "member": member("m1", "Amy"), "key": "wlt_abc", "join_code": LINK })
                .to_string(),
        ),
        ("GET /api/team/library/reach", reach.clone()),
        ("GET /nothing", String::new()),
    ]);
    let (ok, stdout, stderr) = run_with_data(&host, data.path(), &["team", "invite", "Amy"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("They can use: Product (read)"), "{stdout}");
}

/// UX-TEAM-MEMBER-8
#[test]
fn a_link_that_stopped_working_is_said_with_the_way_back() {
    let (host, _requests) = common::spawn_stub(vec![
        (
            "GET /api/team",
            json!({ "members": [], "spaces": [] }).to_string(),
        ),
        ("GET /api/shared", json!({ "shares": [] }).to_string()),
        (
            "GET /api/team/membership",
            json!([{
                "url": SERVER,
                "team": { "id": "t1", "name": "Acme" },
                "library_spaces": [{ "space": "Product", "access": "read" }],
                "link_ended": true
            }])
            .to_string(),
        ),
    ]);
    let (ok, stdout, stderr) = run(&host, &["team", "status"]);
    assert!(ok, "{stderr}");
    assert!(
        stdout.contains("Your link to this team stopped working. Ask the team's owner"),
        "{stdout}"
    );
    assert!(!stdout.contains("Product"), "{stdout}");
}

#[test]
fn invite_refuses_a_name_already_on_the_team() {
    let (host, requests) = common::spawn_stub(vec![(
        "GET /api/team",
        team_status(vec![member("m1", "Amy")]),
    )]);
    let (ok, _stdout, stderr) = run(&host, &["team", "invite", "amy"]);
    assert!(!ok);
    assert!(stderr.contains("already on the team"), "{stderr}");
    assert!(stderr.contains("wenlan team new-key"), "{stderr}");
    // Nothing was added.
    assert_eq!(served(&requests).len(), 1);
}

#[test]
fn remove_takes_a_name_and_removes_that_member() {
    let data = scratch_person_key();
    let health =
        json!({"status":"ok","db_initialized":true,"version":"test","data_root":data.path()});
    let (host, requests) = common::spawn_stub(vec![
        (
            "GET /api/team",
            team_status(vec![member("m1", "Amy"), member("m2", "Bo")]),
        ),
        ("GET /api/health", health.to_string()),
        (
            "DELETE /api/team/members/m2",
            format!(
                "AUTH403 {} {} {}",
                wenlan_types::requests::PERSON_KEY_HEADER,
                "ab".repeat(32),
                member("m2", "Bo")
            ),
        ),
    ]);
    let (ok, stdout, stderr) = run_with_data(&host, data.path(), &["team", "remove", "bo"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Removed Bo"), "{stdout}");
    assert_eq!(served(&requests)[2].0, "DELETE /api/team/members/m2");
}

/// A refusal because Wenlan cannot tell this is the person (no key here)
/// says so, and how to do it instead.
#[test]
fn a_member_change_wenlan_cannot_tell_is_the_person_s_says_so() {
    let (host, _requests) = common::spawn_stub(vec![
        (
            "GET /api/team",
            team_status(vec![member("m1", "Amy"), member("m2", "Bo")]),
        ),
        (
            "GET /api/health",
            json!({"status":"ok","db_initialized":true,"version":"test"}).to_string(),
        ),
        (
            "DELETE /api/team/members/m2",
            "422:{\"error\":\"Only the person can change who is on the team\"}".to_string(),
        ),
    ]);
    let data = tempfile::tempdir().unwrap();
    let (ok, _stdout, stderr) = run_with_data(&host, data.path(), &["team", "remove", "bo"]);
    assert!(!ok);
    assert!(
        stderr.contains("Wenlan cannot tell this is you"),
        "{stderr}"
    );
}

#[test]
fn remove_never_picks_between_two_people_with_one_name() {
    let (host, requests) = common::spawn_stub(vec![(
        "GET /api/team",
        team_status(vec![member("m1", "Amy"), member("m2", "Amy")]),
    )]);
    let (ok, _stdout, stderr) = run(&host, &["team", "remove", "Amy"]);
    assert!(!ok);
    assert!(stderr.contains("2 people"), "{stderr}");
    assert!(stderr.contains("m1") && stderr.contains("m2"), "{stderr}");
    assert_eq!(served(&requests).len(), 1);
}

/// The daemon's health answer naming the data root the person key is in.
fn health(root: &std::path::Path) -> (&'static str, String) {
    (
        "GET /api/health",
        json!({ "status": "ok", "db_initialized": true, "version": "test", "data_root": root })
            .to_string(),
    )
}

#[test]
fn join_keeps_the_membership_and_syncs_every_open_space() {
    let data = scratch_person_key();
    let spaces = json!([
        { "space": "Product", "access": "write" },
        { "space": "Notes", "access": "read" },
    ]);
    // Answers only a call that carries the person key.
    let as_person =
        |answer: &str| format!("AUTH403 x-wenlan-person-key {} {answer}", "ab".repeat(32));
    let (host, requests) = common::spawn_stub(vec![
        (
            "POST /api/team/join",
            json!({ "url": SERVER, "me": me(spaces.clone()) }).to_string(),
        ),
        // The command proves the person with the key from this data root.
        health(data.path()),
        (
            "POST /api/team/membership",
            as_person(&me(spaces).to_string()),
        ),
        // A Space of this person's own is already called Product here.
        ("GET /api/spaces", json!([space("Product")]).to_string()),
        ("GET /api/shared", json!({ "shares": [] }).to_string()),
        health(data.path()),
        (
            "POST /api/spaces/Product%20(Acme)/shared/sync",
            COUNTS.to_string(),
        ),
        health(data.path()),
        ("POST /api/spaces/Notes/shared/sync", as_person(COUNTS)),
        health(data.path()),
        ("GET /api/team/joined/library", joined_library()),
    ]);
    let (ok, stdout, stderr) = run_with_data(&host, data.path(), &["team", "join", LINK]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Joined Acme as Amy."), "{stdout}");
    // The team's copy goes beside the person's own Space, never into it.
    assert!(stdout.contains("here as \"Product (Acme)\""), "{stdout}");
    assert!(
        stdout.contains("Notes (read only): 2 pages taken"),
        "{stdout}"
    );
    assert!(stdout.contains("Roadmap: 1 page"), "{stdout}");
    assert!(
        stdout.contains("Connect your AI tool too: `wenlan login"),
        "{stdout}"
    );
    let sent = served(&requests);
    assert_eq!(sent.len(), 11, "{sent:?}");
    assert_eq!(sent[2].0, "POST /api/team/membership");
    let sync: serde_json::Value = serde_json::from_str(&sent[6].1).unwrap();
    assert_eq!(sync["host"]["space"], "Product");
    assert_eq!(sync["host"]["code"], LINK);
}

#[test]
fn joining_again_reuses_the_space_that_already_syncs_with_the_team() {
    let data = scratch_person_key();
    let spaces = json!([{ "space": "Product", "access": "write" }]);
    let (host, requests) = common::spawn_stub(vec![
        (
            "POST /api/team/join",
            json!({ "url": SERVER, "me": me(spaces.clone()) }).to_string(),
        ),
        // The command proves the person with the key from this data root.
        health(data.path()),
        ("POST /api/team/membership", me(spaces).to_string()),
        ("GET /api/spaces", json!([space("Product")]).to_string()),
        (
            "GET /api/shared",
            json!({ "shares": [share("Product")] }).to_string(),
        ),
        health(data.path()),
        ("POST /api/spaces/Product/shared/sync", COUNTS.to_string()),
        health(data.path()),
        ("GET /api/team/joined/library", joined_library()),
    ]);
    let (ok, stdout, stderr) = run_with_data(&host, data.path(), &["team", "join", LINK]);
    assert!(ok, "{stderr}");
    assert!(!stdout.contains("here as"), "{stdout}");
    let sent = served(&requests);
    assert_eq!(sent.len(), 9, "{sent:?}");
}

#[test]
fn team_join_library_failure_still_sends_the_scratch_person_key() {
    let data = tempfile::tempdir().expect("scratch data dir");
    let key = "ab".repeat(32);
    std::fs::write(wenlan_types::person_key::path_in(data.path()), &key).expect("person key");
    let (host, requests) = common::spawn_stub(vec![
        (
            "POST /api/team/join",
            json!({ "url": SERVER, "me": me(json!([])) }).to_string(),
        ),
        // The command proves the person with the key from this data root.
        health(data.path()),
        ("POST /api/team/membership", me(json!([])).to_string()),
        ("GET /api/spaces", json!([]).to_string()),
        ("GET /api/shared", json!({ "shares": [] }).to_string()),
        health(data.path()),
        (
            "GET /api/team/joined/library",
            format!("AUTHFAIL x-wenlan-person-key {key}"),
        ),
    ]);
    let output = cli()
        .env("WENLAN_HOST", host)
        .env("WENLAN_DATA_DIR", data.path())
        .args(["--format", "table", "team", "join", LINK])
        .output()
        .expect("run wenlan");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(
            "Published pages will show in the Wenlan app when the team server is reachable."
        ),
        "{stdout}"
    );
    assert!(stdout.contains("Connect your AI tool too"), "{stdout}");
    let sent = served(&requests);
    assert!(
        sent.iter().any(|(path, _)| path == "GET /api/health"),
        "{sent:?}"
    );
    assert!(
        sent.iter()
            .any(|(path, _)| path == "GET /api/team/joined/library"),
        "{sent:?}"
    );
}

#[test]
fn team_join_summary_includes_whole_team_library_pages() {
    let data = scratch_person_key();
    let library = json!({
        "teams": [{
            "team": { "id": "t1", "name": "Acme" },
            "library": {
                "state": "ready",
                "team_pages": [{ "id": "p1", "title": "Announcement", "space": null, "published_by": null, "published_at": null }],
                "spaces": []
            }
        }]
    });
    let (host, _requests) = common::spawn_stub(vec![
        (
            "POST /api/team/join",
            json!({ "url": SERVER, "me": me(json!([])) }).to_string(),
        ),
        // The command proves the person with the key from this data root.
        health(data.path()),
        ("POST /api/team/membership", me(json!([])).to_string()),
        ("GET /api/spaces", json!([]).to_string()),
        ("GET /api/shared", json!({ "shares": [] }).to_string()),
        health(data.path()),
        ("GET /api/team/joined/library", library.to_string()),
    ]);
    let (ok, stdout, stderr) = run_with_data(&host, data.path(), &["team", "join", LINK]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Whole team: 1 page"), "{stdout}");
}

#[test]
fn join_list_joins_nothing() {
    let spaces = json!([{ "space": "Product", "access": "write" }]);
    let (host, requests) = common::spawn_stub(vec![(
        "POST /api/team/join",
        json!({ "url": SERVER, "me": me(spaces) }).to_string(),
    )]);
    let (ok, stdout, stderr) = run(&host, &["team", "join", LINK, "--list"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Product (read and write)"), "{stdout}");
    assert_eq!(served(&requests).len(), 1);
}

#[test]
fn leave_stops_every_space_of_the_team_then_forgets_it() {
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", "{}".to_string()),
        (
            "GET /api/shared",
            json!({ "shares": [share("Product")] }).to_string(),
        ),
        (
            "GET /api/team/membership",
            json!([{ "url": SERVER, "team": { "id": "t1", "name": "Acme" } }]).to_string(),
        ),
        (
            "DELETE /api/spaces/Product/shared",
            json!({ "success": true }).to_string(),
        ),
        (
            "DELETE /api/team/membership?url=http%3A%2F%2Fteam.test%3A7879",
            json!({ "left": true }).to_string(),
        ),
    ]);
    let (ok, stdout, stderr) = run(&host, &["team", "leave"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Left Acme"), "{stdout}");
    assert!(
        stdout.contains("The pages already on this computer stay"),
        "{stdout}"
    );
    let sent = served(&requests);
    assert_eq!(sent.len(), 5, "{sent:?}");
    assert!(sent[3].0.starts_with("DELETE /api/team/membership?url="));
}

#[test]
fn leave_with_no_team_changes_nothing() {
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/shared", json!({ "shares": [] }).to_string()),
        ("GET /api/team/membership", "[]".to_string()),
    ]);
    let (ok, _stdout, stderr) = run(&host, &["team", "leave"]);
    assert!(!ok);
    assert!(stderr.contains("has not joined a team"), "{stderr}");
    assert_eq!(served(&requests).len(), 2);
}

#[test]
fn status_on_a_computer_with_no_team_says_how_to_get_one() {
    let (host, _requests) = common::spawn_stub(vec![
        (
            "GET /api/team",
            json!({ "members": [], "spaces": [] }).to_string(),
        ),
        ("GET /api/shared", json!({ "shares": [] }).to_string()),
        ("GET /api/team/membership", "[]".to_string()),
    ]);
    let (ok, stdout, stderr) = run(&host, &["team", "status"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("wenlan team start <NAME>"), "{stdout}");
    assert!(
        stdout.contains("wenlan team join <INVITE LINK>"),
        "{stdout}"
    );
    assert!(!stdout.contains("WENLAN_TEAM_ADDR"), "{stdout}");
}

#[test]
fn status_on_a_members_computer_shows_the_team_it_joined() {
    let (host, _requests) = common::spawn_stub(vec![
        (
            "GET /api/team",
            json!({ "members": [], "spaces": [] }).to_string(),
        ),
        (
            "GET /api/shared",
            json!({ "shares": [share("Product")] }).to_string(),
        ),
        // A daemon from before the list route: the Space still names its team.
        ("GET /nothing", String::new()),
    ]);
    let (ok, stdout, stderr) = run(&host, &["team", "status"]);
    assert!(ok, "{stderr}");
    assert!(
        stdout.contains(&format!("Joined: Acme ({SERVER})")),
        "{stdout}"
    );
    assert!(stdout.contains("  Product"), "{stdout}");
}

#[test]
fn status_names_the_owner_apart_from_the_people_invited() {
    let mut owner = member("o1", "Qi");
    owner["role"] = json!("owner");
    let (host, _requests) = common::spawn_stub(vec![
        ("GET /api/team", team_status(vec![owner.clone()])),
        ("GET /api/shared", json!({ "shares": [] }).to_string()),
        ("GET /api/team/membership", "[]".to_string()),
    ]);
    let (ok, stdout, stderr) = run(&host, &["team", "status"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Owner: Qi"), "{stdout}");
    assert!(stdout.contains("No one invited yet"), "{stdout}");

    let (host, _requests) = common::spawn_stub(vec![
        (
            "GET /api/team",
            team_status(vec![owner, member("m1", "Amy")]),
        ),
        ("GET /api/shared", json!({ "shares": [] }).to_string()),
        ("GET /api/team/membership", "[]".to_string()),
    ]);
    let (ok, stdout, stderr) = run(&host, &["team", "status"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Owner: Qi"), "{stdout}");
    assert!(stdout.contains("Amy"), "{stdout}");
    assert!(!stdout.contains("\nQi "), "{stdout}");
}

#[test]
fn a_refused_model_install_downloads_nothing_itself() {
    let data_root = tempfile::tempdir().unwrap();
    let config = data_root.path().join("config.json");
    let before = r#"{"anthropic_api_key":"fixture-kept"}"#;
    std::fs::write(&config, before).unwrap();
    let install = |host: &str| {
        cli()
            .env("WENLAN_HOST", host)
            .env("WENLAN_DATA_DIR", data_root.path())
            .env("HOME", data_root.path())
            // A download the command starts itself goes to a closed port.
            .env("HTTPS_PROXY", "http://127.0.0.1:9")
            .env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            .args(["models", "install", "--yes"])
            .output()
            .unwrap()
    };

    let route = "POST /api/on-device-model/download";
    let (host, requests) =
        common::spawn_stub(vec![(route, "AUTH403 x-fixture never {}".to_string())]);
    let output = install(&host);
    assert!(!output.status.success(), "{output:?}");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("403"), "{output:?}");
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(!printed.contains("Downloading directly"), "{output:?}");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), before);
    let (line, _) = requests
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    assert!(line.starts_with(route), "{line}");

    // Nothing answers at all: the command downloads the model itself.
    let output = install("http://127.0.0.1:9");
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(printed.contains("Downloading directly"), "{output:?}");
}

#[test]
fn a_handoff_file_session_does_not_stand_in_for_the_caller() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("handoff.json");
    std::fs::write(
        &file,
        json!({
            "schema": "wenlan.handoff.v1",
            "session": "claude-code:other",
            "request": {
                "space": "work",
                "caller_id": "handoff-cli",
                "operation_id": "other-session",
                "mutations": [{"kind": "add", "text": "one line", "state": "active"}]
            }
        })
        .to_string(),
    )
    .unwrap();
    let handoff = |health_accepts: &str| {
        let health = json!({"status": "ok", "db_initialized": true, "version": "0.0.0"});
        let receipt = json!({
            "space": "work", "brief_version": 1,
            "applied": [], "conflicts": [], "warnings": []
        });
        let (host, requests) = common::spawn_stub(vec![
            (
                "GET /api/health",
                format!("AUTH403 x-wenlan-session {health_accepts} {health}"),
            ),
            (
                "POST /api/handoff",
                format!("AUTH403 x-wenlan-session claude-code:other {receipt}"),
            ),
        ]);
        let output = cli()
            .env("WENLAN_HOST", host)
            .env("WENLAN_SESSION", "codex:sess-1")
            .args(["--space", "work", "handoff", "--file"])
            .arg(&file)
            .output()
            .unwrap();
        let lines: Vec<String> = requests.try_iter().map(|(line, _)| line).collect();
        (output, lines)
    };

    // The daemon refuses the caller: nothing is sent under the file's session.
    let (output, lines) = handoff("claude-code:other");
    assert!(!output.status.success(), "{output:?}");
    let said = String::from_utf8_lossy(&output.stderr);
    // The stub's refusal sentence, shown to the caller as it is.
    assert!(said.contains("the stub requires auth"), "{output:?}");
    assert_eq!(lines, ["GET /api/health"]);

    // It accepts the caller: the write is credited to the file's session.
    let (output, lines) = handoff("codex:sess-1");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(lines, ["GET /api/health", "POST /api/handoff"]);
}

/// UX-SKILL-SHARE-4: an offer from a shell an AI tool runs, though it gave no
/// name, does not carry the person's key. The stub takes only that key.
#[test]
fn ux_skill_share_4_an_offer_from_an_ai_tools_shell_is_the_ai_tools() {
    let data_root = tempfile::tempdir().unwrap();
    std::fs::write(
        wenlan_types::person_key::path_in(data_root.path()),
        "ab".repeat(32),
    )
    .unwrap();
    let health =
        json!({"status":"ok","db_initialized":true,"version":"test","data_root":data_root.path()});
    let sent = json!({"team":"Acme","url":SERVER,"by_ai_tool":false,
        "outcome":"sent","id":"offer-1","name":"ship","space":"everyone"});
    for (tool, as_the_person) in [("", true), ("1", false)] {
        let (host, requests) = common::spawn_stub(vec![
            ("GET /api/health", health.to_string()),
            (
                "POST /api/team/skills/offer",
                format!("AUTH403 x-wenlan-caller person {sent}"),
            ),
        ]);
        let output = cli()
            .env("WENLAN_HOST", &host)
            .env("WENLAN_DATA_DIR", data_root.path())
            .env("CLAUDECODE", tool)
            .args(["team", "skills", "offer", "ship"])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.success(), as_the_person, "{said}");
        assert!(served(&requests)
            .iter()
            .any(|(line, _)| line == "POST /api/team/skills/offer"));
    }
}

#[test]
fn ux_cli_20_what_a_team_published_is_only_for_the_persons_own_terminal() {
    let data_root = tempfile::tempdir().unwrap();
    std::fs::write(
        wenlan_types::person_key::path_in(data_root.path()),
        "ab".repeat(32),
    )
    .unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    let run = |in_a_tool: bool, hosts: bool| {
        let team = json!({"id": "crew", "name": "Harbour crew"});
        // A computer that hosts a team has no membership of it.
        let (hosted, joined) = if hosts {
            (
                json!({"team": team, "members": [], "spaces": []}),
                json!([]),
            )
        } else {
            (
                json!({"members": [], "spaces": []}),
                json!([{"url": SERVER, "team": team}]),
            )
        };
        let health = json!({"status":"ok","db_initialized":true,"version":"test","data_root":data_root.path()});
        let mut routes = vec![
            ("GET /api/health", health.to_string()),
            ("GET /api/team", hosted.to_string()),
            ("GET /api/activities*", json!({"activities": []}).to_string()),
            (
                "GET /api/team/membership",
                joined.to_string(),
            ),
            (
                "GET /api/team/joined/library",
                json!({"teams":[{"team":{"id":"crew","name":"Harbour crew"},"library":{"state":"ready","spaces":[],
                    "team_pages":[{"id":"t","title":"Tide times","space":null,"published_at":now,
                        "published_by":{"id":"ana","name":"Ana"}}]}}]})
                .to_string(),
            ),
        ];
        // One request each, and the ones this list does not answer.
        routes.resize(40, ("GET /unused", String::new()));
        let (host, requests) = common::spawn_stub(routes);
        let mut command = cli();
        if in_a_tool {
            // No tool or session is named: only its shell gives it away.
            command.env("CURSOR_AGENT", "1");
        }
        let output = command
            .env("WENLAN_HOST", host)
            .env("WENLAN_DATA_DIR", data_root.path())
            .args(["--format", "table", "activity", "--days", "2"])
            .output()
            .expect("run wenlan");
        let library = served(&requests)
            .iter()
            .any(|(line, _)| line == "GET /api/team/joined/library");
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            library,
        )
    };
    let (mine, _) = run(false, false);
    assert!(
        mine.contains("page published · Ana\n      \"Tide times\"\n      To Harbour crew"),
        "{mine}"
    );
    for hosts in [false, true] {
        let (tools, asked) = run(true, hosts);
        assert!(!asked && !tools.contains("Tide times"), "{tools}");
        assert!(
            tools.contains(
                "Could not read pages published to a team: they show only in your own terminal"
            ),
            "hosts: {hosts} {tools}"
        );
    }
}

#[test]
fn ux_cli_20_an_unread_team_prevents_a_claim_of_nothing_today() {
    let data = scratch_person_key();
    let team = json!({"id": "crew", "name": "Harbour crew"});
    let run = |days, teams| {
        let mut routes = vec![
            ("GET /api/health", json!({"status":"ok","db_initialized":true,"version":"test","data_root":data.path()}).to_string()),
            ("GET /api/team", json!({"members": [], "spaces": []}).to_string()),
            ("GET /api/activities*", json!({"activities": []}).to_string()),
            ("GET /api/team/membership", json!([{"url": SERVER, "team": team}]).to_string()),
            ("GET /api/team/joined/library", json!({"teams": teams}).to_string()),
        ];
        routes.resize(40, ("GET /unused", String::new()));
        let (host, _) = common::spawn_stub(routes);
        let (ok, out, err) = run_with_data(&host, data.path(), &["activity", "--days", days]);
        assert!(ok, "{err}");
        out
    };
    let down = json!({"state": "unreachable", "reason": "timed out"});
    let out = run("1", json!([{"team": team, "library": down}]));
    assert!(
        out.contains("Could not read the pages published to Harbour crew"),
        "{out}"
    );
    assert!(!out.contains("Nothing"), "{out}");
    let out = run("30", json!([]));
    assert!(out.contains("Nothing"), "{out}");
    assert!(
        out.contains("every older change to rules and skills"),
        "{out}"
    );
}
