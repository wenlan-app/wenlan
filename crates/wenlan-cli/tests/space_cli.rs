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
        &["spaces", "order", "--help"][..],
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

fn sidebar_routes(order: &str) -> Vec<(&'static str, String)> {
    let folders = serde_json::json!({"truncated": false, "folders": [
        {"path": "Trips", "parent_path": "", "name": "Trips"},
        {"path": "Work files", "parent_path": "", "name": "Work files", "kept_by": "space", "kept_name": "Work"},
        {"path": "Home", "parent_path": "", "name": "Home"},
        {"path": "Acme", "parent_path": "", "name": "Acme", "kept_by": "team", "kept_name": "Acme"},
        {"path": "Rules", "parent_path": "", "name": "Rules", "kept_by": "section", "kept_name": "Rules"},
    ]});
    vec![
        ("GET /api/spaces", spaces_json(&["Home", "Work"])),
        ("GET /api/knowledge/folders", folders.to_string()),
        ("GET /api/sidebar/order", order.to_string()),
        (
            "PUT /api/sidebar/order",
            r#"{"shown":["folder:Trips","space:id-Work"],"more":["space:id-Home"],"inside":{}}"#
                .to_string(),
        ),
    ]
}

#[test]
fn spaces_order_puts_the_named_rows_first_and_leaves_the_rest_where_they_were() {
    let (base, requests) = common::spawn_stub(sidebar_routes(
        r#"{"shown":["space:id-Home","space:gone","space:id-Work"],"more":["folder:Trips"],"inside":{"Trips":["b","a"]}}"#,
    ));
    cli()
        .env("WENLAN_HOST", &base)
        .args([
            "spaces", "order", "Trips", "--more", "Home", "--format", "table",
        ])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "Trips\nWork\nThen, A to Z: folder:Home\nUnder More: Home\n",
        ));
    let sent = requests
        .try_iter()
        .find(|(line, _)| line == "PUT /api/sidebar/order")
        .expect("the order was saved");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&sent.1).unwrap(),
        serde_json::json!({
            "shown": ["folder:Trips", "space:gone", "space:id-Work"],
            "more": ["space:id-Home"],
            "inside": {"Trips": ["b", "a"]}
        })
    );
}

#[test]
fn spaces_order_starts_an_order_and_tells_a_folder_from_a_space_of_its_name() {
    let (base, requests) = common::spawn_stub(sidebar_routes(r#"{"shown":null}"#));
    cli()
        .env("WENLAN_HOST", &base)
        .args(["spaces", "order", "folder:Home", "Home"])
        .assert()
        .success();
    let sent = requests
        .try_iter()
        .find(|(line, _)| line == "PUT /api/sidebar/order")
        .expect("the order was saved");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&sent.1).unwrap(),
        serde_json::json!({"shown": ["folder:Home", "space:id-Home"], "more": [], "inside": {}})
    );
}

#[test]
fn spaces_order_changes_nothing_for_a_name_it_does_not_know() {
    for args in [
        &["Trips", "Nowhere"][..],
        &["Rules"][..],
        &["Trips", "Trips"][..],
        &["Work files"][..],
        &["Acme"][..],
    ] {
        let (base, requests) = common::spawn_stub(sidebar_routes(r#"{"shown":null}"#));
        cli()
            .env("WENLAN_HOST", &base)
            .args(["spaces", "order"])
            .args(args)
            .assert()
            .failure()
            .stderr(predicates::str::contains("Nothing changed."));
        assert!(requests
            .try_iter()
            .all(|(line, _)| !line.starts_with("PUT")));
    }
}

#[test]
fn spaces_order_without_names_only_reads() {
    let (base, requests) = common::spawn_stub(sidebar_routes(r#"{"shown":null}"#));
    cli()
        .env("WENLAN_HOST", &base)
        .args(["spaces", "order", "--format", "table"])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "Not arranged yet: the sidebar lists the ones used most, A to Z. There are: folder:Home, Home, Trips, Work",
        ));
    // An AI tool gets the names it can use, not ids.
    let (base, more_requests) = common::spawn_stub(sidebar_routes(r#"{"shown":null}"#));
    let read = cli()
        .env("WENLAN_HOST", &base)
        .args(["spaces", "order", "--format", "json"])
        .output()
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&read.stdout).unwrap(),
        serde_json::json!({"shown": [], "more": [], "not_placed": ["folder:Home", "Home", "Trips", "Work"]})
    );
    assert!(requests
        .try_iter()
        .chain(more_requests.try_iter())
        .all(|(line, _)| !line.starts_with("PUT")));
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
            "Delete the Space 'wenlan'? Your own pages in it stay. Pages sent to it leave the team, and your teammates lose access.",
        ));
    assert!(requests
        .try_iter()
        .all(|(line, _)| !line.starts_with("DELETE")));

    // An AI session cannot do it, even with --yes; a Space of one's own it can.
    let (base, requests) = common::spawn_stub(vec![
        ("GET /api/spaces", spaces_json(&["wenlan"])),
        ("GET /api/shared", shared.to_string()),
    ]);
    cli()
        .env("WENLAN_HOST", &base)
        .args([
            "--agent-name",
            "codex",
            "spaces",
            "delete",
            "wenlan",
            "--yes",
        ])
        .assert()
        .failure()
        .stderr(predicates::str::contains("Only you can change your team"));
    assert!(requests
        .try_iter()
        .all(|(line, _)| !line.starts_with("DELETE")));
}

/// `WENLAN_SPACE` limits this terminal to one Space, so no command shows or
/// changes an item of another one. The stub refuses a request without the Space.
#[test]
fn a_terminal_limited_to_one_space_keeps_to_it() {
    let run = |routes: Vec<(&'static str, String)>, space: Option<&str>, args: &[&str]| {
        let (base, _requests) = common::spawn_stub(routes);
        let mut command = cli();
        command.env("WENLAN_HOST", &base).args(args);
        match space {
            Some(space) => command.env("WENLAN_SPACE", space),
            None => command.env_remove("WENLAN_SPACE"),
        };
        let output = command.output().unwrap();
        let text = [output.stdout, output.stderr].concat();
        (
            output.status.success(),
            String::from_utf8_lossy(&text).into_owned(),
        )
    };
    let spaces = || vec![("GET /api/spaces", spaces_json(&["Work", "Clinic"]))];

    let (ok, text) = run(spaces(), Some("Work"), &["spaces", "list"]);
    assert!(
        ok && text.contains("Work") && !text.contains("Clinic"),
        "{text}"
    );
    let (ok, text) = run(spaces(), None, &["spaces", "list"]);
    assert!(
        ok && text.contains("Work") && text.contains("Clinic"),
        "{text}"
    );
    let (ok, text) = run(vec![], Some("Work"), &["spaces", "show", "Clinic"]);
    assert!(!ok && text.contains("limits this terminal"), "{text}");

    let scoped = |body: &str| format!("AUTH403 x-wenlan-space Work {body}");
    let entities = vec![(
        "POST /api/memory/entities/query",
        scoped(r#"{"entities":[]}"#),
    )];
    let (ok, text) = run(entities, Some("Work"), &["entities", "list"]);
    assert!(ok, "{text}");
    let lock = vec![(
        "PUT /api/pages/page_x/review-required",
        scoped(r#"{"page_id":"page_x","review_required":true,"ai_edits":"locked"}"#),
    )];
    let (ok, text) = run(lock, Some("Work"), &["pages", "lock", "page_x"]);
    assert!(ok, "{text}");
    let curate = vec![("GET /api/memory/pending-revisions?limit=20", scoped("[]"))];
    let (ok, text) = run(curate, Some("Work"), &["curate"]);
    assert!(ok, "{text}");

    for command in [
        &["activity"][..],
        &["undo"],
        &["spaces", "delete", "Clinic", "--yes"],
        &["spaces", "delete", "nope", "--yes"],
        &["spaces", "default"],
        &["spaces", "default", "Clinic"],
        &["spaces", "add", "New"],
        &["spaces", "move", "Clinic", "Work"],
        &["spaces", "share-sync", "Clinic", "--folder", "/tmp/f"],
    ] {
        let (ok, text) = run(spaces(), Some("Work"), command);
        assert!(
            !ok && text.contains("WENLAN_SPACE limits this terminal to one Space."),
            "{text}"
        );
    }
}
