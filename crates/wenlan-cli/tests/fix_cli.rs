// SPDX-License-Identifier: Apache-2.0
//! `wenlan fix`: Fix now from the terminal, one test per outcome, against a
//! scripted daemon.
use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::{json, Value};

mod common;

const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const CONTENT: &str = "# Atlas\n\nAtlas ships in Marhc, after the beta.\nThe team is small.";

/// The CLI as the person: no AI tool name, no AI session, no Space, and a
/// data root holding the person key.
fn person(host: &str, data: &std::path::Path) -> Command {
    std::fs::write(data.join("person.key"), KEY).unwrap();
    let mut command = Command::cargo_bin("wenlan").expect("wenlan binary built");
    command
        .env("WENLAN_NO_AUTOSTART", "1")
        .env("WENLAN_DATA_DIR", data)
        .env("WENLAN_HOST", host)
        .env_remove("WENLAN_SESSION")
        .env_remove("CODEX_THREAD_ID")
        .env_remove("WENLAN_SPACE")
        .env_remove("WENLAN_AGENT_NAME");
    command
}

fn health(data: &std::path::Path) -> String {
    json!({"status":"ok","db_initialized":true,"version":"test","data_root":data}).to_string()
}

fn page(content: &str) -> Value {
    json!({
        "id": "page_atlas",
        "title": "Project Atlas",
        "summary": null,
        "content": content,
        "entity_id": null,
        "source_memory_ids": [],
        "version": 4,
        "status": "active",
        "created_at": "2026-01-01T00:00:00Z",
        "last_compiled": "2026-01-01T00:00:00Z",
        "last_modified": "2026-01-01T00:00:00Z",
        "sources_updated_count": 0,
        "stale_reason": null,
        "user_edited": false
    })
}

/// The answer only when the person key came with the request.
fn with_key(payload: String) -> String {
    format!("AUTH403 x-wenlan-person-key {KEY} {payload}")
}

/// The scripted daemon for one run: the routes are served in any order.
fn daemon(
    data: &std::path::Path,
    content: &str,
    fix: Option<String>,
) -> (String, std::sync::mpsc::Receiver<(String, String)>) {
    let health = health(data);
    let mut routes = vec![
        ("GET /api/health", health.clone()),
        ("GET /api/health", health.clone()),
        (
            "GET /api/pages/page_atlas",
            with_key(json!({ "page": page(content) }).to_string()),
        ),
    ];
    if let Some(fix) = fix {
        routes.push(("GET /api/health", health));
        routes.push(("POST /api/pages/page_atlas/fix", fix));
    }
    // The list goes before the read; its rows carry only what lookup needs.
    routes.insert(
        1,
        (
            "GET /api/pages?limit=200&offset=0",
            with_key(json!({ "pages": [page(content)] }).to_string()),
        ),
    );
    common::spawn_stub(routes)
}

fn run(
    content: &str,
    fix: Option<String>,
    text: &str,
) -> (assert_cmd::assert::Assert, Vec<(String, String)>) {
    let data = tempfile::tempdir().unwrap();
    let (host, requests) = daemon(data.path(), content, fix);
    let assert = person(&host, data.path())
        .args([
            "fix",
            "Atlas",
            "--text",
            text,
            "--note",
            "Fix the spelling.",
            "--format",
            "table",
        ])
        .assert();
    (assert, requests.try_iter().collect())
}

#[test]
fn a_fix_sends_the_exact_place_and_prints_both_lines_and_the_undo() {
    let (assert, requests) = run(
        CONTENT,
        Some(with_key(
            json!({"version": 5, "replacement": "March"}).to_string(),
        )),
        "Marhc",
    );
    let code = wenlan_types::undo::undo_code("page", "page_atlas", 5);
    assert.success().stdout(predicate::eq(format!(
        "Fixed \"Project Atlas\".\nBefore: Atlas ships in Marhc, after the beta.\nAfter:  Atlas ships in March, after the beta.\nUndo:   wenlan undo {code}\n"
    )));
    let (_, body) = requests
        .iter()
        .find(|(line, _)| line.starts_with("POST /api/pages/page_atlas/fix"))
        .expect("the fix was asked for");
    let start = CONTENT.find("Marhc").unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(body).unwrap(),
        json!({"expected_version": 4, "start": start, "end": start + 5, "text": "Marhc", "note": "Fix the spelling."})
    );
}

#[test]
fn words_not_on_the_page_are_refused_before_claude_code_is_asked() {
    let (assert, requests) = run(CONTENT, None, "March");
    assert
        .failure()
        .stderr(predicate::str::contains("These words aren't on the page."));
    assert!(requests.iter().all(|(line, _)| !line.contains("/fix")));
}

#[test]
fn words_on_the_page_twice_are_refused_before_claude_code_is_asked() {
    let (assert, requests) = run(CONTENT, None, "Atlas");
    assert.failure().stderr(predicate::str::contains(
        "These words are on the page 2 times, so nothing was changed.",
    ));
    assert!(requests.iter().all(|(line, _)| !line.contains("/fix")));
}

#[test]
fn a_refusal_says_what_the_screen_says() {
    let refusal =
        json!({"error": "daemon sentence", "code": "fix_page_locked", "current_version": 4});
    let (assert, _) = run(CONTENT, Some(format!("422:{refusal}")), "Marhc");
    assert.failure().stderr(predicate::str::contains(
        "This page is locked. Unlock it to fix it.",
    ));
}

#[test]
fn an_ai_tool_or_session_is_refused_and_nothing_is_sent() {
    for (name, value) in [
        ("WENLAN_AGENT_NAME", "claude-code"),
        ("WENLAN_SESSION", "claude-code:abc"),
    ] {
        let data = tempfile::tempdir().unwrap();
        let (host, requests) = common::spawn_stub(vec![]);
        person(&host, data.path())
            .env(name, value)
            .args(["fix", "page_atlas", "--text", "Marhc", "--note", "Fix it."])
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "An AI tool can't run `wenlan fix`.",
            ));
        assert_eq!(requests.try_iter().count(), 0, "{name} sent a request");
    }
}
