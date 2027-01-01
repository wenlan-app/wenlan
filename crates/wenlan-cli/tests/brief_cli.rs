// SPDX-License-Identifier: Apache-2.0

use assert_cmd::Command;
use predicates::prelude::*;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{mpsc, Arc, Mutex},
    thread,
};

#[derive(Debug)]
struct Recorded {
    method: String,
    path: String,
    body: String,
    session_header: Option<String>,
}

fn cli() -> Command {
    let mut command = Command::cargo_bin("wenlan").unwrap();
    command.env("WENLAN_NO_AUTOSTART", "1");
    command.env_remove("WENLAN_SESSION");
    command.env_remove("WENLAN_AGENT_NAME");
    command.env_remove("CODEX_THREAD_ID");
    command
}

fn response(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
}

/// Give `responses` in order. A health request, which a command sends to find
/// the person's key, is answered without taking one or being recorded.
fn spawn_stub(responses: Vec<String>) -> (String, Arc<Mutex<Vec<Recorded>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_for_thread = Arc::clone(&recorded);
    thread::spawn(move || {
        let mut responses = responses.into_iter().peekable();
        while responses.peek().is_some() {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut parts = request_line.split_whitespace();
            let method = parts.next().unwrap().to_string();
            let path = parts.next().unwrap().to_string();
            let mut content_length = 0usize;
            let mut session_header = None;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(value) = line.to_lowercase().strip_prefix("x-wenlan-session:") {
                    session_header = Some(value.trim().to_string());
                }
                if let Some(value) = line
                    .strip_prefix("content-length:")
                    .or_else(|| line.strip_prefix("Content-Length:"))
                {
                    content_length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; content_length];
            reader.read_exact(&mut body).unwrap();
            if path == "/api/health" {
                let answer = response("{}");
                reader.get_mut().write_all(answer.as_bytes()).unwrap();
                continue;
            }
            let answer = responses.next().unwrap();
            recorded_for_thread.lock().unwrap().push(Recorded {
                method,
                path,
                body: String::from_utf8(body).unwrap(),
                session_header,
            });
            reader.get_mut().write_all(answer.as_bytes()).unwrap();
        }
    });
    (host, recorded)
}

fn space_list() -> String {
    serde_json::json!([{
        "id": "space-id",
        "name": "work",
        "description": null,
        "suggested": false,
        "created_at": 1.0,
        "updated_at": 1.0,
        "memory_count": 0,
        "entity_count": 0,
        "sort_order": 0,
        "starred": false,
        "is_default": false
    }])
    .to_string()
}

fn brief_response() -> String {
    serde_json::json!({
        "state": "ready",
        "space": "work",
        "brief": {
            "space_id": "space-machine-id",
            "space": "work",
            "last_session_summary": "finished daemon routes",
            "last_handoff_at": 1,
            "version": 3,
            "active": [{
                "id": "item-machine-id",
                "text": "open the PR",
                "state": "active",
                "added_at": 1,
                "confirmed": false,
                "filled_by_wenlan": true,
                "version": 2
            }],
            "backlog": []
        }
    })
    .to_string()
}

fn session_response() -> String {
    serde_json::json!({
        "id": "ses_test",
        "tool": "claude-code",
        "external_id": "abc-123",
        "first_write_at": 1,
        "last_write_at": 1
    })
    .to_string()
}

#[test]
fn handoff_command_posts_the_same_file_twice_with_one_operation_id() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("handoff.json");
    let request = serde_json::json!({
        "space": "work",
        "caller_id": "handoff-cli",
        "operation_id": "same-operation",
        "mutations": [{"kind": "add", "text": "one line", "state": "active"}]
    });
    std::fs::write(
        &file,
        serde_json::json!({
            "schema": "wenlan.handoff.v1",
            "session": "claude-code:file-session",
            "request": request
        })
        .to_string(),
    )
    .unwrap();
    let receipt = serde_json::json!({
        "space": "work", "brief_version": 1,
        "applied": [{"mutation_index": 0, "kind": "add", "item_id": "item-1", "version": 1}],
        "conflicts": [], "warnings": []
    });
    let (host, recorded) = spawn_stub(vec![
        response(&receipt.to_string()),
        response(&receipt.to_string()),
    ]);

    for _ in 0..2 {
        cli()
            .env("WENLAN_HOST", &host)
            .args(["--space", "work", "handoff", "--file"])
            .arg(&file)
            .assert()
            .success();
    }

    let recorded = recorded.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert!(recorded
        .iter()
        .all(|call| call.method == "POST" && call.path == "/api/handoff"));
    assert_eq!(recorded[0].body, recorded[1].body);
    assert!(recorded
        .iter()
        .all(|call| call.session_header.as_deref() == Some("claude-code:file-session")));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&recorded[0].body).unwrap(),
        request
    );
}

#[test]
fn ux_hand_6_a_refused_change_is_never_reported_as_saved() {
    let refused = serde_json::json!({"mutation_index": 1, "kind": "edit", "item_id": "item-2",
        "reason": "version_mismatch", "current_version": 4});
    let gone = serde_json::json!({"mutation_index": 2, "kind": "edit", "item_id": "item-3",
        "reason": "item_not_found"});
    let added =
        serde_json::json!({"mutation_index": 0, "kind": "add", "item_id": "item-1", "version": 1});
    let request = serde_json::json!({
        "caller_id": "cli", "operation_id": "op-refused", "space": "work",
        "mutations": [{"kind": "add", "text": "One", "state": "active"}],
    });
    let dir = tempfile::tempdir().unwrap();
    let update = dir.path().join("update.json");
    std::fs::write(&update, request.to_string()).unwrap();
    let handoff = dir.path().join("handoff.json");
    let file = serde_json::json!({"schema": "wenlan.handoff.v1", "request": request});
    std::fs::write(&handoff, file.to_string()).unwrap();
    for (applied, said) in [
        (vec![], "was not saved on the Brief for Space 'work'"),
        (vec![added], "was saved only in part (1 saved, 2 not)"),
    ] {
        let receipt = serde_json::json!({
            "space": "work", "brief_version": 7, "applied": applied,
            "conflicts": [refused.clone(), gone.clone()], "warnings": []
        })
        .to_string();
        for command in [
            vec!["handoff", "--file", handoff.to_str().unwrap()],
            vec!["brief", "update", "--file", update.to_str().unwrap()],
        ] {
            for format in ["table", "json"] {
                let (host, _) = spawn_stub(vec![response(&receipt)]);
                let mut cli = cli();
                cli.env("WENLAN_HOST", &host)
                    .args(["--space", "work", "--format", format])
                    .args(&command)
                    .assert()
                    .failure()
                    .stderr(predicate::str::contains(said))
                    .stderr(predicate::str::contains(
                        "change 2, item-2: changed after it was read, now version 4",
                    ))
                    .stderr(predicate::str::contains("item-3: is not on this Brief"))
                    .stderr(predicate::str::contains(
                        "wenlan --space='work' tool call brief item='item-2'",
                    ))
                    .stderr(predicate::str::contains(
                        "put your change into the details it shows now",
                    ))
                    .stdout(predicate::str::contains("Handoff saved").not())
                    .stdout(predicate::str::contains("Updated Brief").not())
                    .stdout(
                        predicate::str::contains("version_mismatch")
                            .count(usize::from(format == "json")),
                    );
            }
        }
    }
}

#[test]
fn ux_hand_6_a_waiting_handoff_that_was_not_taken_ends_as_a_failure() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join(".git")).unwrap();
    let file = serde_json::json!({"schema": "wenlan.handoff.v1", "request": {
        "caller_id": "cli", "operation_id": "op-late", "space": "work",
        "mutations": [{"kind": "add", "text": "One", "state": "active"}],
    }});
    let pending = temp.path().join(".wenlan-handoff-op-late.json");
    let import = |receipt: serde_json::Value| {
        std::fs::write(&pending, file.to_string()).unwrap();
        let (host, _) = spawn_stub(vec![response(&receipt.to_string())]);
        let mut cli = cli();
        cli.current_dir(temp.path()).env("WENLAN_HOST", host).args([
            "--quiet",
            "--space",
            "work",
            "handoff",
            "import-pending",
        ]);
        cli
    };
    import(serde_json::json!({
        "space": "work", "brief_version": 7, "applied": [], "warnings": [],
        "conflicts": [{"mutation_index": 0, "reason": "version_mismatch"}],
    }))
    .assert()
    .failure()
    .stdout(predicate::str::contains("handoff conflicted"));
    assert!(pending.is_file());
    import(serde_json::json!({
        "space": "work", "brief_version": 7, "applied": [], "conflicts": [],
        "warnings": ["Already on this Brief, so it was not added again: One"],
    }))
    .assert()
    .success();
    assert!(!pending.exists());
}

#[test]
fn ux_hand_6_existing_line_with_details_is_not_saved() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join(".git")).unwrap();
    let request = serde_json::json!({"space":"work", "caller_id":"cli", "operation_id":"op-details",
        "mutations":[{"kind":"add", "text":"One", "details":"new details", "state":"active"},
            {"kind":"edit", "item_id":"item-2", "expected_version":1, "text":"Two"}]});
    let handoff = serde_json::json!({"schema":"wenlan.handoff.v1", "request": request});
    let update = temp.path().join("update.json");
    let file = temp.path().join("handoff.json");
    let pending = temp.path().join(".wenlan-handoff-op-details.json");
    std::fs::write(&update, request.to_string()).unwrap();
    std::fs::write(&file, handoff.to_string()).unwrap();
    std::fs::write(&pending, handoff.to_string()).unwrap();
    let receipt = serde_json::json!({"space":"work", "brief_version":1, "applied":[{"mutation_index":1, "kind":"edit", "item_id":"item-2", "version":2}], "conflicts":[],
        "warnings":["Already on this Brief, so it was not added again: One"]}).to_string();
    for command in [
        vec!["handoff", "--file", file.to_str().unwrap()],
        vec!["brief", "update", "--file", update.to_str().unwrap()],
        vec!["handoff", "import-pending"],
    ] {
        let (host, _) = spawn_stub(vec![response(&receipt)]);
        let output = cli()
            .current_dir(temp.path())
            .env("WENLAN_HOST", host)
            .args(["--space", "work", "--format", "table"])
            .args(&command)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            combined.contains("details were not saved") && combined.contains("One"),
            "{combined}"
        );
        assert!(combined.contains("The details were not saved because the line was already on the Brief: \"One\". Read the item's details, put your change into them, and send an edit."), "{combined}");
        if command != ["handoff", "import-pending"] {
            assert!(
                combined.contains("Send left-out details as an edit, not as an add again."),
                "{combined}"
            );
        }
        assert!(!combined.contains("Handoff saved"), "{combined}");
        assert!(!combined.contains("Updated Brief"), "{combined}");
    }
    assert!(pending.exists());

    // The sentence names three lines; the warnings show the rest.
    let lines = ["First", "Second", "Third", "Fourth", "Fifth"];
    let request = serde_json::json!({"space":"work", "caller_id":"cli", "operation_id":"op-five",
        "mutations": lines.map(|text| serde_json::json!({"kind":"add", "text":text, "details":"new", "state":"active"}))});
    std::fs::write(&update, request.to_string()).unwrap();
    let receipt = serde_json::json!({"space":"work", "brief_version":1, "applied":[], "conflicts":[],
        "warnings": lines.map(|text| format!("Already on this Brief, so it was not added again: {text}"))});
    let (host, _) = spawn_stub(vec![response(&receipt.to_string())]);
    cli()
        .env("WENLAN_HOST", host)
        .args(["--space", "work", "--format", "table", "brief", "update"])
        .args(["--file", update.to_str().unwrap()])
        .assert()
        .failure()
        .stdout(predicate::str::contains("Fifth"))
        .stderr(predicate::str::contains("and 2 more"));
}

#[test]
fn ux_hand_6_import_kept_notes_precede_long_success_output() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join(".git")).unwrap();
    let request = serde_json::json!({"space":"work", "caller_id":"cli", "operation_id":"op-order", "mutations":[]});
    let file = serde_json::json!({"schema":"wenlan.handoff.v1", "request": request}).to_string();
    std::fs::write(temp.path().join(".wenlan-handoff-a.json"), "broken").unwrap();
    for i in 0..20 {
        std::fs::write(
            temp.path().join(format!(".wenlan-handoff-{i:02}.json")),
            &file,
        )
        .unwrap();
    }
    let receipt = serde_json::json!({"space":"work", "brief_version":1, "applied":[], "conflicts":[], "warnings":[]}).to_string();
    let (host, _) = spawn_stub(vec![response(&receipt); 20]);
    let output = cli()
        .current_dir(temp.path())
        .env("WENLAN_HOST", host)
        .args(["--space", "work", "handoff", "import-pending"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let joined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(joined.starts_with("Kept "), "{joined}");
    assert!(joined
        .chars()
        .take(1000)
        .collect::<String>()
        .contains(".wenlan-handoff-a.json"));
    assert!(joined.len() > 1000);
}

#[test]
fn ux_hand_6_daemon_down_saves_one_stable_handoff_file_in_the_project() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join(".git")).unwrap();
    let nested = temp.path().join("work/nested");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::create_dir_all(temp.path().join(".claude")).unwrap();
    std::fs::create_dir_all(temp.path().join(".codex")).unwrap();
    for (relative, content) in [
        ("AGENTS.md", "project rules"),
        (".claude/CLAUDE.md", "claude memory"),
        (".codex/memory.md", "codex memory"),
    ] {
        std::fs::write(temp.path().join(relative), content).unwrap();
    }
    let input = nested.join("input.json");
    std::fs::write(
        &input,
        serde_json::json!({
            "space": "work",
            "caller_id": "handoff-cli",
            "operation_id": "offline-operation",
            "mutations": [{"kind": "add", "text": "offline line", "state": "active"}]
        })
        .to_string(),
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let unavailable = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);

    for _ in 0..2 {
        cli()
            .current_dir(&nested)
            .env("WENLAN_HOST", &unavailable)
            .args(["--space", "work", "handoff", "--file"])
            .arg(&input)
            .assert()
            .success()
            .stdout(predicate::str::contains("\"status\": \"saved_in_project\""));
    }

    let saved = temp.path().join(".wenlan-handoff-offline-operation.json");
    let handoff: wenlan_types::HandoffFile =
        serde_json::from_slice(&std::fs::read(saved).unwrap()).unwrap();
    assert_eq!(handoff.request.operation_id, "offline-operation");
    assert_eq!(
        std::fs::read_to_string(temp.path().join("AGENTS.md")).unwrap(),
        "project rules"
    );
    assert_eq!(
        std::fs::read_to_string(temp.path().join(".claude/CLAUDE.md")).unwrap(),
        "claude memory"
    );
    assert_eq!(
        std::fs::read_to_string(temp.path().join(".codex/memory.md")).unwrap(),
        "codex memory"
    );
}

#[test]
fn brief_update_records_the_session_once_then_stamps_the_write() {
    let temp = tempfile::tempdir().unwrap();
    let update = temp.path().join("update.json");
    std::fs::write(
        &update,
        serde_json::json!({
            "space": "work",
            "caller_id": "handoff",
            "operation_id": "operation-1",
            "mutations": [{"kind": "add", "text": "publish PR", "state": "active"}]
        })
        .to_string(),
    )
    .unwrap();
    let receipt = serde_json::json!({
        "space": "work",
        "brief_version": 1,
        "applied": [],
        "conflicts": [],
        "projection_path": "/tmp/work.md",
        "warnings": []
    })
    .to_string();
    let (host, recorded) = spawn_stub(vec![response(&session_response()), response(&receipt)]);

    cli()
        .env("WENLAN_HOST", host)
        .env("WENLAN_SESSION", "claude-code:abc-123")
        .args([
            "--space",
            "work",
            "brief",
            "update",
            "--file",
            update.to_str().unwrap(),
        ])
        .assert()
        .success();

    let recorded = recorded.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert_eq!(
        (recorded[0].method.as_str(), recorded[0].path.as_str()),
        ("POST", "/api/sessions")
    );
    let announced: serde_json::Value = serde_json::from_str(&recorded[0].body).unwrap();
    assert_eq!(announced["session"], "claude-code:abc-123");
    assert!(announced["cwd"].is_string());
    assert_eq!(
        (recorded[1].method.as_str(), recorded[1].path.as_str()),
        ("PATCH", "/api/brief")
    );
    assert_eq!(
        recorded[1].session_header.as_deref(),
        Some("claude-code:abc-123")
    );
}

#[test]
fn brief_update_without_a_session_sends_no_header_and_no_announcement() {
    let temp = tempfile::tempdir().unwrap();
    let update = temp.path().join("update.json");
    std::fs::write(
        &update,
        serde_json::json!({
            "space": "work",
            "caller_id": "handoff",
            "operation_id": "operation-2",
            "mutations": [{"kind": "add", "text": "publish PR", "state": "active"}]
        })
        .to_string(),
    )
    .unwrap();
    let receipt = serde_json::json!({
        "space": "work",
        "brief_version": 1,
        "applied": [],
        "conflicts": [],
        "projection_path": "/tmp/work.md",
        "warnings": []
    })
    .to_string();
    let (host, recorded) = spawn_stub(vec![response(&receipt)]);

    cli()
        .env("WENLAN_HOST", host)
        .args([
            "--space",
            "work",
            "brief",
            "update",
            "--file",
            update.to_str().unwrap(),
        ])
        .assert()
        .success();

    let recorded = recorded.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].path, "/api/brief");
    assert_eq!(recorded[0].session_header, None);
}

#[test]
fn brief_read_posts_topic_and_json_keeps_machine_ids() {
    let (host, recorded) = spawn_stub(vec![response(&space_list()), response(&brief_response())]);

    cli()
        .env("WENLAN_HOST", host)
        .args([
            "--space",
            "work",
            "--format",
            "json",
            "brief",
            "release gate",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("item-machine-id"))
        .stdout(predicate::str::contains("space-machine-id"));

    let recorded = recorded.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert_eq!(
        (recorded[1].method.as_str(), recorded[1].path.as_str()),
        ("POST", "/api/brief")
    );
    let body: serde_json::Value = serde_json::from_str(&recorded[1].body).unwrap();
    assert_eq!(body["topic"], "release gate");
}

#[test]
fn brief_human_output_omits_machine_ids() {
    let (host, _recorded) = spawn_stub(vec![response(&space_list()), response(&brief_response())]);

    cli()
        .env("WENLAN_HOST", host)
        .args(["--space", "work", "--format", "table", "brief"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "open the PR [filled in by Wenlan, not confirmed]",
        ))
        .stdout(predicate::str::contains("item-machine-id").not())
        .stdout(predicate::str::contains("space-machine-id").not());
}

#[test]
fn brief_update_uses_patch_with_the_typed_file() {
    let temp = tempfile::tempdir().unwrap();
    let update = temp.path().join("update.json");
    std::fs::write(
        &update,
        serde_json::json!({
            "space": "work",
            "caller_id": "handoff",
            "operation_id": "operation-1",
            "mutations": [{
                "kind": "add",
                "text": "publish PR",
                "state": "active"
            }]
        })
        .to_string(),
    )
    .unwrap();
    let receipt = serde_json::json!({
        "space": "work",
        "brief_version": 1,
        "applied": [],
        "conflicts": [],
        "projection_path": "/tmp/work.md",
        "warnings": []
    })
    .to_string();
    let (host, recorded) = spawn_stub(vec![response(&receipt)]);

    cli()
        .env("WENLAN_HOST", host)
        .args([
            "--space",
            "work",
            "brief",
            "update",
            "--file",
            update.to_str().unwrap(),
        ])
        .assert()
        .success();

    let recorded = recorded.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        (recorded[0].method.as_str(), recorded[0].path.as_str()),
        ("PATCH", "/api/brief")
    );
    let body: serde_json::Value = serde_json::from_str(&recorded[0].body).unwrap();
    assert_eq!(body["operation_id"], "operation-1");
}

#[test]
fn invalid_update_fails_before_any_network_request() {
    let temp = tempfile::tempdir().unwrap();
    let update = temp.path().join("invalid.json");
    std::fs::write(&update, "{not json").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());

    cli()
        .env("WENLAN_HOST", host)
        .args(["brief", "update", "--file", update.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid Brief update JSON"));

    let (sent, received) = mpsc::channel();
    thread::spawn(move || {
        thread::sleep(std::time::Duration::from_millis(100));
        sent.send(listener.accept().is_ok()).unwrap();
    });
    assert!(!received.recv().unwrap(), "invalid JSON sent a request");
}

#[test]
fn recall_uses_memory_search_instead_of_legacy_context() {
    let search = serde_json::json!({
        "results": [],
        "took_ms": 1.0
    })
    .to_string();
    let (host, recorded) = spawn_stub(vec![response(&space_list()), response(&search)]);

    let data = tempfile::tempdir().unwrap();
    cli()
        .env("WENLAN_HOST", host)
        .env("WENLAN_DATA_DIR", data.path())
        .args(["--space", "work", "recall", "release gate"])
        .assert()
        .success();

    let recorded = recorded.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[1].path, "/api/memory/search");
    assert!(recorded
        .iter()
        .all(|request| request.path != "/api/context"));
}

fn history_response() -> String {
    serde_json::json!({
        "space": "work",
        "entries": [{
            "version": 2,
            "created_at": 1_700_000_100,
            "caller_id": "handoff",
            "operation_id": "op-2",
            "summary": "second summary",
            "mutation_count": 1,
            "mutations": [{"mutation_index": 0, "kind": "add", "item_id": "item-x", "version": 1}]
        }]
    })
    .to_string()
}

#[test]
fn brief_history_gets_the_limited_list_in_the_resolved_space() {
    let (host, recorded) = spawn_stub(vec![response(&space_list()), response(&history_response())]);

    cli()
        .env("WENLAN_HOST", host)
        .args([
            "--space", "work", "--format", "table", "brief", "history", "-l", "5",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("second summary"))
        .stdout(predicate::str::contains("handoff"));

    let recorded = recorded.lock().unwrap();
    assert_eq!(
        (recorded[1].method.as_str(), recorded[1].path.as_str()),
        ("GET", "/api/brief/history?limit=5")
    );
}

#[test]
fn brief_history_json_keeps_the_typed_entries() {
    let (host, _recorded) =
        spawn_stub(vec![response(&space_list()), response(&history_response())]);

    cli()
        .env("WENLAN_HOST", host)
        .args(["--space", "work", "--format", "json", "brief", "history"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"operation_id\": \"op-2\""));
}

#[test]
fn brief_show_gets_one_version_and_prints_the_brief_layout() {
    let body = serde_json::json!({
        "entry": {
            "version": 1,
            "created_at": 1_700_000_000,
            "caller_id": "handoff",
            "operation_id": "op-1",
            "summary": "old summary",
            "mutation_count": 1,
            "mutations": []
        },
        "brief": serde_json::from_str::<serde_json::Value>(&brief_response()).unwrap()["brief"].clone()
    })
    .to_string();
    let (host, recorded) = spawn_stub(vec![response(&space_list()), response(&body)]);

    cli()
        .env("WENLAN_HOST", host)
        .args([
            "--space",
            "work",
            "--format",
            "table",
            "brief",
            "show",
            "--version",
            "1",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Version 1"))
        .stdout(predicate::str::contains("open the PR"))
        .stdout(predicate::str::contains("item-machine-id").not());

    let recorded = recorded.lock().unwrap();
    assert_eq!(
        (recorded[1].method.as_str(), recorded[1].path.as_str()),
        ("GET", "/api/brief/history/1")
    );
}
