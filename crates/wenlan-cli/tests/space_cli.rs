// SPDX-License-Identifier: Apache-2.0
//! Integration tests for `wenlan spaces` subcommands.
//!
//! Daemon behavior is covered by wenlan-server integration tests. These tests
//! keep the process-level CLI contract focused on argument parsing, including
//! the daemon-backed Default clear surface.

use assert_cmd::Command;
use predicates::prelude::PredicateBooleanExt;

mod common;

fn cli() -> Command {
    let mut command = Command::cargo_bin("wenlan").expect("origin binary built");
    command.env("WENLAN_NO_AUTOSTART", "1");
    command
}

// ---------------------------------------------------------------------------
// Argument parsing — all `spaces` subcommands must accept --help
// ---------------------------------------------------------------------------

#[test]
fn spaces_subcommands_help_exits_zero() {
    for args in [
        &["spaces", "--help"][..],
        &["spaces", "list", "--help"][..],
        &["spaces", "add", "--help"][..],
        &["spaces", "default", "--help"][..],
        &["spaces", "move", "--help"][..],
        &["spaces", "show", "--help"][..],
        &["spaces", "share-sync", "--help"][..],
        &["spaces", "delete", "--help"][..],
        // The old name still reaches Delete.
        &["spaces", "remove", "--help"][..],
    ] {
        cli().args(args).assert().success();
    }
}

#[test]
fn spaces_default_clear_conflicts_with_name() {
    cli()
        .args(["spaces", "default", "work", "--clear"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("cannot be used with"));
}

#[test]
fn global_space_and_all_spaces_conflict() {
    cli()
        .args(["--space", "work", "--all-spaces", "recall", "canary"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("cannot be used with"));
}

#[test]
fn global_agent_and_space_options_are_visible() {
    // The short `--help` lists commands only; the options are on `help all`
    // and on every command's own `--help`.
    cli()
        .args(["help", "all"])
        .assert()
        .success()
        .stdout(predicates::str::contains("--agent-name"))
        .stdout(predicates::str::contains("--all-spaces"))
        .stdout(predicates::str::contains("--space"));
    cli()
        .args(["recall", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("--agent-name"))
        .stdout(predicates::str::contains("--all-spaces"))
        .stdout(predicates::str::contains("--space"));
}

#[test]
fn spaces_share_sync_needs_a_folder() {
    // `--name` may be left out: the daemon then uses the profile's display
    // name.
    cli()
        .args(["spaces", "share-sync", "Wedding", "--name", "Ana"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("--folder"));
}

/// The Space argument once shared clap's id with the global `--space` flag, so
/// every real `share-sync` call failed with "--space/--all-spaces are not
/// supported by this command" before reaching the daemon.
#[test]
fn spaces_share_sync_space_argument_is_not_taken_for_the_global_space_flag() {
    cli()
        .env("WENLAN_HOST", "http://127.0.0.1:9")
        .args([
            "spaces",
            "share-sync",
            "Wedding",
            "--folder",
            "/tmp/shared",
            "--name",
            "Ana",
        ])
        .assert()
        .failure()
        .stderr(predicates::str::contains("--space/--all-spaces").not());
}

fn spaces_json(names: &[&str]) -> String {
    serde_json::Value::Array(
        names
            .iter()
            .map(|name| {
                serde_json::json!({
                    "id": format!("id-{name}"), "name": name, "description": null,
                    "suggested": false, "starred": false, "is_default": false,
                    "sort_order": 1, "memory_count": 0, "entity_count": 0,
                    "created_at": 1.0, "updated_at": 1.0
                })
            })
            .collect(),
    )
    .to_string()
}

#[test]
fn spaces_delete_deletes_only_the_exact_name_and_says_what_stays() {
    // "wenlan" and "Wenlan" are two Spaces; only the one named goes.
    let (base, requests) = common::spawn_stub(vec![
        ("GET /api/spaces", spaces_json(&["wenlan", "Wenlan"])),
        ("GET /api/shared", r#"{"shares":[]}"#.to_string()),
        ("DELETE /api/spaces/Wenlan", "{}".to_string()),
    ]);
    cli()
        .env("WENLAN_HOST", &base)
        .args(["spaces", "delete", "Wenlan", "--yes"])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "Deleted the Space 'Wenlan'. The pages in it stay.",
        ));
    let sent: Vec<String> = requests.try_iter().map(|(line, _)| line).collect();
    assert!(
        sent.contains(&"DELETE /api/spaces/Wenlan".to_string()),
        "{sent:?}"
    );
}

#[test]
fn spaces_delete_refuses_an_unknown_name_and_names_the_ones_there_are() {
    let (base, _requests) = common::spawn_stub(vec![("GET /api/spaces", spaces_json(&["wenlan"]))]);
    cli()
        .env("WENLAN_HOST", &base)
        .args(["spaces", "delete", "WENLAN", "--yes"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("No Space named 'WENLAN'"))
        .stderr(predicates::str::contains("(wenlan)"));
}

#[test]
fn spaces_delete_without_a_terminal_or_yes_removes_nothing_and_says_how_to_go_ahead() {
    let (base, requests) = common::spawn_stub(vec![
        ("GET /api/spaces", spaces_json(&["wenlan"])),
        ("GET /api/shared", r#"{"shares":[]}"#.to_string()),
    ]);
    cli()
        .env("WENLAN_HOST", &base)
        .args(["spaces", "delete", "wenlan"])
        .write_stdin("")
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "Pass --yes to delete without being asked.",
        ));
    assert!(requests
        .try_iter()
        .all(|(line, _)| !line.starts_with("DELETE")));
}

#[test]
fn spaces_delete_says_teammates_lose_access_when_this_computer_hosts_the_space() {
    let shared = serde_json::json!({"shares": [{
        "kind": "space", "target": "wenlan", "folder": "/tmp/f", "hosted": true,
        "member_id": "m1", "member_name": "Me", "members": [], "last": null
    }]});
    let (base, requests) = common::spawn_stub(vec![
        ("GET /api/spaces", spaces_json(&["wenlan"])),
        ("GET /api/shared", shared.to_string()),
    ]);
    cli()
        .env("WENLAN_HOST", &base)
        .args(["spaces", "delete", "wenlan"])
        .write_stdin("")
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "Delete the Space 'wenlan'? The pages in it stay. Your teammates lose access to the Space.",
        ));
    assert!(requests
        .try_iter()
        .all(|(line, _)| !line.starts_with("DELETE")));
}
