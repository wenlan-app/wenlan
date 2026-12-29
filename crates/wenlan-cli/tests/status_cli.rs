// SPDX-License-Identifier: Apache-2.0
//! `wenlan status --format json` tells an AI tool what Wenlan holds back.

mod common;

use common::spawn_stub;
use serde_json::{json, Value};

const HEALTH: &str = r#"{"status":"ok","db_initialized":true,"version":"9.9.9"}"#;

fn status(routes: Vec<(&'static str, String)>) -> Value {
    let (base, _requests) = spawn_stub(routes);
    // Found at run time: the Mac tests run on another machine than the build.
    let out = assert_cmd::Command::cargo_bin("wenlan")
        .unwrap()
        .args(["--format", "json", "status"])
        .env("WENLAN_HOST", base)
        .env("WENLAN_NO_AUTOSTART", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn json_status_lists_what_waits_and_says_when_it_could_not_check() {
    let vaults = json!({"notes_added": 0, "vaults": [{"path": "/v", "folder": "travel",
        "linked_at": 1, "conflicts": {"notes": ["Rome, Italy.md"], "since": 1}}]});
    let held = status(vec![
        ("GET /api/health", HEALTH.into()),
        ("GET /api/linked-vaults", vaults.to_string()),
        ("GET /api/sources", "[]".into()),
    ]);
    assert_eq!(held["version"], "9.9.9");
    assert_eq!(held["waiting"][0]["files"], json!(["Rome, Italy.md"]));
    assert_eq!(held["waiting"][0]["folder"], "/v");

    // An older daemon has no such routes: nothing waits, and no failure.
    // A missing route is asked about once more: is this Wenlan at all?
    let older = status(vec![
        ("GET /api/health", HEALTH.into()),
        ("GET /api/health", HEALTH.into()),
        ("GET /api/health", HEALTH.into()),
        (
            "GET /api/linked-vaults",
            r#"404:{"error":"not found"}"#.into(),
        ),
        ("GET /api/sources", r#"404:{"error":"not found"}"#.into()),
    ]);
    assert_eq!(older.get("waiting"), None);
    assert_eq!(older.get("waiting_unknown"), None);

    let refused = status(vec![
        ("GET /api/health", HEALTH.into()),
        ("GET /api/linked-vaults", vaults.to_string()),
        ("GET /api/sources", r#"409:{"error":"busy"}"#.into()),
    ]);
    // What was read is still told.
    assert_eq!(refused["waiting"][0]["folder"], "/v");
    assert_eq!(refused["waiting_unknown"], true);
}

#[test]
fn ux_find_12_status_says_the_search_model_is_missing() {
    let with = |daemon: Value| {
        status(vec![
            ("GET /api/health", HEALTH.into()),
            (
                "GET /api/linked-vaults",
                r#"404:{"error":"not found"}"#.into(),
            ),
            ("GET /api/sources", r#"404:{"error":"not found"}"#.into()),
            ("GET /api/status", daemon.to_string()),
        ])
    };
    let missing =
        with(json!({"embedding_model": {"state": "unavailable", "reason": "no network"}}));
    assert_eq!(
        missing["search_model"],
        "Search model: not loaded. Until then search matches words, not meaning."
    );
    let ready = with(json!({"embedding_model": {"state": "ready"}}));
    assert_eq!(ready.get("search_model"), None);
}
