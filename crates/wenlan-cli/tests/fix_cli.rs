// SPDX-License-Identifier: Apache-2.0
//! `wenlan fix`: Fix now from the terminal, against a scripted daemon. What
//! each outcome says is tested in `commands/fix.rs`; here, who may run it.
use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::{json, Value};

mod common;

const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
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

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn health(data: &std::path::Path) -> String {
    json!({"status":"ok","db_initialized":true,"version":"test","data_root":data}).to_string()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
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

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
/// The answer only when the person key came with the request.
fn with_key(payload: String) -> String {
    format!("AUTH403 x-wenlan-person-key {KEY} {payload}")
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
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
        // The tool is named before the fix is sent, and that tool is sent.
        routes.push((
            "GET /api/status",
            json!({ "is_running": true, "fix_tool": "claude-code" }).to_string(),
        ));
        routes.push(("GET /api/health", health.clone()));
        routes.push(("GET /api/health", health));
        routes.push(("POST /api/pages/page_atlas/fix?tool=claude-code", fix));
    }
    // The list goes before the read; its rows carry only what lookup needs.
    routes.insert(
        1,
        (
            "GET /api/pages?status=active&knowledge_only=true&limit=200&offset=0",
            with_key(json!({ "pages": [page(content)] }).to_string()),
        ),
    );
    common::spawn_stub(routes)
}

/// The person types the command in their own terminal: the fix is asked for
/// and both lines and the undo are printed. Only Linux has `script -qec`.
#[cfg(target_os = "linux")]
#[test]
fn in_the_persons_terminal_a_fix_prints_both_lines_and_the_undo() {
    use std::process::Stdio;
    let data = tempfile::tempdir().unwrap();
    let (host, requests) = daemon(
        data.path(),
        CONTENT,
        Some(with_key(
            json!({"version": 5, "replacement": "March"}).to_string(),
        )),
    );
    let cmd = person(&host, data.path());
    let quote = |text: &std::ffi::OsStr| format!("'{}'", text.to_string_lossy());
    let mut line = String::from(
        "env -u WENLAN_SESSION -u CODEX_THREAD_ID -u WENLAN_SPACE -u WENLAN_AGENT_NAME ",
    );
    for (key, value) in cmd.get_envs() {
        if let Some(value) = value {
            line.push_str(&format!("{}={} ", key.to_string_lossy(), quote(value)));
        }
    }
    line.push_str(&quote(cmd.get_program()));
    for arg in [
        "fix",
        "Atlas",
        "--text",
        "Marhc",
        "--note",
        "-ish, fix the spelling",
    ] {
        line.push_str(&format!(" '{arg}'"));
    }
    let output = std::process::Command::new("script")
        .args(["-qec", &line, "/dev/null"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    let code = wenlan_types::undo::undo_code("page", "page_atlas", 5);
    assert!(
        text.contains("After:  Atlas ships in March, after the beta.")
            && text.contains(&format!(
                "Undo:   wenlan undo {code} (with WENLAN_HOST set to {host})"
            )),
        "{text}"
    );
    let requests: Vec<_> = requests.try_iter().collect();
    let (_, body) = requests
        .iter()
        .find(|(line, _)| line == "POST /api/pages/page_atlas/fix?tool=claude-code")
        .expect("the fix was asked for");
    assert_eq!(
        serde_json::from_str::<Value>(body).unwrap()["note"],
        "-ish, fix the spelling"
    );
}

#[test]
fn an_ai_tool_session_or_pipe_is_refused_and_nothing_is_sent() {
    // An AI tool's shell that names no tool still has no terminal.
    let ai = "An AI tool can't run `wenlan fix`.";
    let pipe = "Run it again without a pipe or redirect.";
    for (name, value, said) in [
        ("WENLAN_AGENT_NAME", "claude-code", ai),
        ("WENLAN_SESSION", "claude-code:abc", ai),
        ("WENLAN_NO_AUTOSTART", "1", pipe),
    ] {
        let data = tempfile::tempdir().unwrap();
        let (host, requests) = common::spawn_stub(vec![]);
        person(&host, data.path())
            .env(name, value)
            .args(["fix", "page_atlas", "--text", "Marhc", "--note", "Fix it."])
            .assert()
            .failure()
            .stderr(predicate::str::contains(said));
        assert_eq!(requests.try_iter().count(), 0, "{name} sent a request");
    }
}

#[test]
fn a_wenlan_on_another_computer_is_refused() {
    let data = tempfile::tempdir().unwrap();
    person("http://192.0.2.1:7878", data.path())
        .args(["fix", "page_atlas", "--text", "Marhc", "--note", "Fix it."])
        .assert()
        .failure()
        .stderr(predicate::eq(
            "Error: `wenlan fix` works only with the Wenlan on this computer. Run it there, or clear WENLAN_HOST.\n",
        ));
}
