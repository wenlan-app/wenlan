// SPDX-License-Identifier: Apache-2.0
//! `wenlan tool` and the commands built on it, against a scripted stand-in for
//! `wenlan-mcp`: a shell script that answers each request with the next canned
//! reply and records what it was sent. Unix only (the stand-in is `/bin/sh`);
//! the argument and formatting logic has platform-neutral unit tests.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::{json, Value};

mod common;

/// A stand-in `wenlan-mcp`. Reply `n` (1-based) answers request id `n + 1`,
/// since id 1 is `initialize`.
fn stand_in(dir: &Path, replies: &[Value]) -> PathBuf {
    for (index, reply) in replies.iter().enumerate() {
        std::fs::write(
            dir.join(format!("reply-{}.json", index + 2)),
            reply.to_string(),
        )
        .unwrap();
    }
    let script = dir.join("wenlan-mcp");
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
dir='{dir}'
echo "$@" > "$dir/argv"
echo "${{WENLAN_DEFAULT_SPACE:-}}" > "$dir/space"
echo "${{WENLAN_SESSION:-}}" > "$dir/session"
id=0
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$dir/received"
  case "$line" in
    *'"id":'*) ;;
    *) continue ;;
  esac
  id=$((id + 1))
  if [ "$id" = 1 ]; then
    echo '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":"2025-06-18","capabilities":{{}},"serverInfo":{{"name":"stand-in","version":"0"}}}}}}'
  elif [ -f "$dir/reply-$id.json" ]; then
    echo '{{"jsonrpc":"2.0","method":"notifications/message","params":{{}}}}'
    printf '{{"jsonrpc":"2.0","id":%s,"result":%s}}\n' "$id" "$(cat "$dir/reply-$id.json")"
  else
    printf '{{"jsonrpc":"2.0","id":%s,"error":{{"code":-32602,"message":"tool not found"}}}}\n' "$id"
  fi
done
"#,
            dir = dir.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

fn text(body: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": body }] })
}

fn cli(mcp: &Path) -> Command {
    let mut cmd = Command::cargo_bin("wenlan").unwrap();
    cmd.env("WENLAN_MCP_BIN", mcp)
        .env("WENLAN_NO_AUTOSTART", "1")
        .env("WENLAN_HOST", "http://127.0.0.1:9")
        .env_remove("WENLAN_AGENT_NAME")
        .env_remove("WENLAN_SPACE")
        .env_remove("WENLAN_DEFAULT_SPACE");
    cmd
}

/// The `tools/call` requests the stand-in received, in order.
fn calls(dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(dir.join("received"))
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| message["method"] == "tools/call")
        .map(|message| message["params"].clone())
        .collect()
}

#[test]
fn tool_list_prints_one_line_per_tool_sorted() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(
        dir.path(),
        &[json!({ "tools": [
            { "name": "recall", "description": "Search memories by query. More text." },
            { "name": "capture", "description": "Capture a memory." },
        ] })],
    );
    cli(&mcp)
        .args(["--format", "table", "tool", "list"])
        .assert()
        .success()
        .stdout("capture  Capture a memory.\nrecall   Search memories by query.\n");
}

#[test]
fn ux_cli_1_tool_call_sends_typed_arguments_and_the_daemon_address() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(dir.path(), &[text("{\"count\":0,\"pages\":[]}")]);
    cli(&mcp)
        .args([
            "--format",
            "json",
            "--space",
            "Product",
            "tool",
            "call",
            "list_pages",
            "limit=5",
            "status=active",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"count\": 0"));

    let sent = calls(dir.path());
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["name"], "list_pages");
    assert_eq!(
        sent[0]["arguments"],
        json!({ "limit": 5, "status": "active" })
    );
    let argv = std::fs::read_to_string(dir.path().join("argv")).unwrap();
    assert!(argv.contains("--origin-url http://127.0.0.1:9"), "{argv}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("space"))
            .unwrap()
            .trim(),
        "Product"
    );
}

#[test]
fn tool_call_passes_an_explicit_session_on() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(dir.path(), &[text("done")]);
    cli(&mcp)
        .env_remove("WENLAN_SESSION")
        .env_remove("CODEX_THREAD_ID")
        .args([
            "--session",
            "claude-code:abc-123",
            "tool",
            "call",
            "list_pages",
        ])
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("session"))
            .unwrap()
            .trim(),
        "claude-code:abc-123"
    );
}

#[test]
fn ux_cli_4_a_tool_that_reports_an_error_fails_with_the_tools_own_sentence() {
    let dir = tempfile::tempdir().unwrap();
    let mut refusal = text("Delete operations are not available over remote connections.");
    refusal["isError"] = json!(true);
    let mcp = stand_in(dir.path(), &[refusal]);
    cli(&mcp)
        .args(["tool", "call", "delete_page", "page_id=page_a"])
        .assert()
        .failure()
        .stdout("")
        .stderr(predicate::str::contains(
            "not available over remote connections",
        ));
}

#[test]
fn an_unknown_tool_says_how_to_list_them() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(dir.path(), &[]);
    cli(&mcp)
        .args(["tool", "call", "nope"])
        .assert()
        .failure()
        .stderr(
            predicate::str::contains("no tool named 'nope'")
                .and(predicate::str::contains("wenlan tool list")),
        );
}

#[test]
fn a_missing_wenlan_mcp_names_the_fix() {
    let dir = tempfile::tempdir().unwrap();
    cli(&dir.path().join("not-there"))
        .args(["tool", "list"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("not-there"));
}

#[test]
fn pages_rename_finds_the_page_by_title_and_sends_its_current_version() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(
        dir.path(),
        &[
            text(&json!({ "count": 2, "pages": [
                { "page_id": "page_a", "title": "Install notes" },
                { "page_id": "page_b", "title": "Team plan" },
            ] }).to_string()),
            text(&json!({ "page": { "id": "page_a", "title": "Install notes", "version": 7 }, "sources": [] }).to_string()),
            text("Renamed page page_a to \"Install guide\" (version 8)."),
        ],
    );
    cli(&mcp)
        .args([
            "--format",
            "table",
            "pages",
            "rename",
            "install",
            "Install guide",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Wenlan · page renamed\n\"Install guide\"\n  before: Install notes\n  Open http://127.0.0.1:9/#/page/page_a"));

    let sent = calls(dir.path());
    let names: Vec<&str> = sent
        .iter()
        .map(|call| call["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["list_pages", "read_page", "rename_page"]);
    assert_eq!(
        sent[2]["arguments"],
        json!({ "page_id": "page_a", "title": "Install guide", "expected_version": 7 })
    );
}

#[test]
fn page_restore_receipt_shows_the_saved_page() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(
        dir.path(),
        &[
            text(
                &json!({"page":{"id":"page_a","title":"Before", "version":2},"sources":[]})
                    .to_string(),
            ),
            text("Restored version 1 of page page_a"),
            text(
                &json!({"page":{"id":"page_a","title":"After", "version":3},"sources":[]})
                    .to_string(),
            ),
        ],
    );
    cli(&mcp)
        .args(["--format", "table", "pages", "restore", "page_a", "1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"After\""));
    let sent = calls(dir.path());
    let names: Vec<_> = sent
        .iter()
        .map(|call| call["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["read_page", "restore_page_version", "read_page"]);
}

#[test]
fn ux_who_19_undo_prints_what_is_saved_after_everything_went_back() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(
        dir.path(),
        &[text(
            "Restored version 1 of page page_a\nwarning: What is saved now: Atlas ships Monday.",
        )],
    );
    let edit = |version: i64| {
        json!({"kind":"ai_edit", "at":1_800_000_000 + version,
        "version":version, "edited_by":"agent_refresh", "text":format!("Text {version}")})
    };
    let revisions = json!({"page_id":"page_a", "current_version":2, "user_edited":false,
        "entries":[], "history":[edit(2), edit(1)]})
    .to_string();
    let (host, _requests) = common::spawn_stub(vec![
        ("GET /api/health", json!({"status":"ok", "db_initialized":true, "version":"test", "data_root":dir.path()}).to_string()),
        ("GET /api/pages/recent-changes?limit=100", json!([{"page_id":"page_a", "title":"Atlas", "change_kind":"revised", "changed_at_ms":1_800_000_002_000_i64}]).to_string()),
        ("GET /api/pages/page_a/revisions?include=text", revisions.clone()),
        ("GET /api/pages/page_a/revisions?include=text", revisions),
        ("GET /api/activities?actions=forget,memory_restore", json!({"activities":[]}).to_string()),
        ("GET /api/rules/setup/review?with_also=true", "{}".into()),
    ]);
    let code = wenlan_types::undo::undo_code("page", "page_a", 2);
    let mut command = cli(&mcp);
    common::outside_ai_tools(&mut command);
    command
        .env("WENLAN_HOST", host)
        .env("WENLAN_DATA_DIR", dir.path())
        .args(["undo", &code])
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "What is saved now: Atlas ships Monday.",
        ));
    assert_eq!(calls(dir.path())[0]["name"], "restore_page_version");
}

#[test]
fn pages_write_on_an_existing_page_keeps_its_sources_and_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut reply = text("Refreshed page page_a\nwarning: Source missing.\nsentence_proposals: 1 (waiting)\nedits_not_applied: 1 (kept)\n- kept \"old\"; you wanted \"new\"; waits for the person as proposal sp_1\nnext_step: Review.");
    reply["_meta"] = json!({"wenlan/updated": {"count": 1, "items": [{
        "kind": "page", "title": "Install notes", "action": "updated", "from": "Terminal",
        "sent_to": [], "open_line": "Open http://127.0.0.1:9/#/page/page_a"
    }]}});
    let mcp = stand_in(
        dir.path(),
        &[
            text(
                &json!({ "page": {
                "id": "page_a", "title": "Install notes", "version": 3,
                "source_memory_ids": ["mem_1", "mem_2"],
            }, "sources": [] })
                .to_string(),
            ),
            reply,
        ],
    );
    cli(&mcp)
        .args(["--format", "table", "pages", "write", "page_a"])
        .write_stdin("New text.\n")
        .assert()
        .success()
        .stdout("Wenlan · page updated\n\"Install notes\"\n  Open http://127.0.0.1:9/#/page/page_a\nWarning: Source missing.\nSentence changes waiting for your OK: 1.\nChanges not applied: 1. Your sentences were kept.\n- kept \"old\"; you wanted \"new\". Waiting for your OK.\n");

    let sent = calls(dir.path());
    assert_eq!(sent[1]["name"], "write_page");
    assert_eq!(
        sent[1]["arguments"],
        json!({
            "content": "New text.\n",
            "page_id": "page_a",
            "expected_version": 3,
            "source_memory_ids": ["mem_1", "mem_2"],
        })
    );
}

#[test]
fn pages_write_without_a_page_creates_one_in_the_named_space() {
    let dir = tempfile::tempdir().unwrap();
    let mut reply = text("Created page page_n");
    reply["_meta"] = json!({"wenlan/updated": {"unreadable": true}});
    let mcp = stand_in(dir.path(), &[reply]);
    cli(&mcp)
        .args([
            "--format", "table", "--space", "Product", "pages", "write", "--title", "Roadmap",
        ])
        .write_stdin("Body.\n")
        .assert()
        .success()
        .stdout("Created the page.\n");
    assert_eq!(
        calls(dir.path())[0]["arguments"],
        json!({ "content": "Body.\n", "title": "Roadmap", "space": "Product" })
    );

    let empty = tempfile::tempdir().unwrap();
    let mcp = stand_in(empty.path(), &[]);
    cli(&mcp)
        .args(["pages", "write"])
        .write_stdin("Body.\n")
        .assert()
        .failure()
        .stderr(predicate::str::contains("--title"));
}

#[test]
fn pages_delete_without_a_terminal_refuses_unless_yes() {
    let dir = tempfile::tempdir().unwrap();
    let page = text(&json!({ "page": { "id": "page_a", "title": "Install notes", "version": 1 }, "sources": [] }).to_string());
    let mcp = stand_in(dir.path(), std::slice::from_ref(&page));
    cli(&mcp)
        .args(["pages", "delete", "page_a"])
        .assert()
        .failure()
        .stderr(
            predicate::str::contains("\"Install notes\" was not deleted")
                .and(predicate::str::contains("--yes"))
                .and(predicate::str::contains("in your own terminal")),
        );
    assert!(calls(dir.path())
        .iter()
        .all(|call| call["name"] != "delete_page"));

    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(dir.path(), &[page, text("Page page_a archived.")]);
    cli(&mcp)
        .args(["pages", "delete", "page_a", "--yes"])
        .assert()
        .success()
        .stdout(predicate::str::contains("archived"));
    assert_eq!(calls(dir.path())[1]["name"], "delete_page");
    for mode in ["table", "json", "quiet"] {
        let dir = tempfile::tempdir().unwrap();
        let page = text(&json!({ "page": { "id": "page_a", "title": "Install notes", "version": 1 }, "sources": [] }).to_string());
        let warning = "warning: The page's file could not be updated: file is locked";
        let mcp = stand_in(
            dir.path(),
            &[page, text(&format!("Page page_a archived.\n{warning}"))],
        );
        let mut cmd = cli(&mcp);
        cmd.env("HOME", dir.path());
        if mode == "quiet" {
            cmd.arg("--quiet");
        } else {
            cmd.args(["--format", mode]);
        }
        let output = cmd
            .args(["pages", "delete", "page_a", "--yes"])
            .assert()
            .success();
        let stdout = String::from_utf8_lossy(&output.get_output().stdout);
        let stderr = String::from_utf8_lossy(&output.get_output().stderr);
        assert!(!stdout.contains(warning), "{mode}: {stdout}");
        assert_eq!(stderr.matches(warning).count(), 1, "{mode}: {stderr}");
        if mode == "quiet" {
            assert!(stdout.is_empty());
        }
    }
}

/// `--yes` or a Space goes as an AI tool does, which may not delete a page the
/// person wrote: the refusal says which one to leave out.
#[test]
fn a_page_the_person_wrote_says_how_to_delete_it() {
    let page = text(&json!({ "page": { "id": "page_a", "title": "Install notes", "version": 1 }, "sources": [] }).to_string());
    let mut theirs = text("The page may hold the person's writing, so only they can remove it.");
    theirs["isError"] = json!(true);
    for (space, without) in [
        (None, "Run it again without `--yes`, in your own terminal."),
        (
            Some("work"),
            "without `--yes` and without a Space (`--space` or WENLAN_SPACE), in your own terminal.",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mcp = stand_in(dir.path(), &[page.clone(), theirs.clone()]);
        let mut command = cli(&mcp);
        if let Some(space) = space {
            command.args(["--space", space]);
        }
        command
            .args(["pages", "delete", "page_a", "--yes"])
            .assert()
            .failure()
            .stderr(predicate::str::contains(without));
    }
}

#[test]
fn pages_move_makes_the_missing_folder_first() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(
        dir.path(),
        &[
            text(&json!({ "page": { "id": "page_a", "title": "Install notes", "version": 1, "storage_path": "install-notes.md" }, "sources": [] }).to_string()),
            text(&json!({ "folders": [{ "path": "guides" }], "truncated": false }).to_string()),
            text("{\"path\":\"guides/mac\"}"),
            text("{\"storage_path\":\"guides/mac/install-notes.md\"}"),
        ],
    );
    cli(&mcp)
        .args(["--format", "table", "pages", "move", "page_a", "guides/mac"])
        .assert()
        .success()
        .stdout("Wenlan · page moved\n\"Install notes\" · to guides/mac/install-notes.md\n  Open http://127.0.0.1:9/#/page/page_a\n");

    let sent = calls(dir.path());
    let names: Vec<&str> = sent
        .iter()
        .map(|call| call["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["read_page", "list_folders", "create_folder", "move_page"]
    );
    assert_eq!(
        sent[2]["arguments"],
        json!({ "name": "mac", "parent_path": "guides" })
    );
    assert_eq!(sent[3]["arguments"]["folder_path"], "guides/mac");
    assert_eq!(
        sent[3]["arguments"]["expected_storage_path"],
        "install-notes.md"
    );
}

#[test]
fn pages_rename_folder_says_where_the_folder_is_now() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(dir.path(), &[text("{\"path\":\"guides/arm\"}")]);
    cli(&mcp)
        .args([
            "--format",
            "table",
            "pages",
            "rename-folder",
            "/guides/mac/",
            "arm",
        ])
        .assert()
        .success()
        .stdout("Renamed the folder guides/mac to guides/arm.\n");
    let sent = calls(dir.path());
    assert_eq!(sent[0]["name"], "rename_folder");
    assert_eq!(
        sent[0]["arguments"],
        json!({ "path": "guides/mac", "name": "arm" })
    );
}

#[test]
fn unchanged_page_and_folder_moves_and_renames_say_so() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(dir.path(), &[text("{\"path\":\"guides/mac\"}")]);
    cli(&mcp)
        .env("HOME", dir.path())
        .args([
            "--format",
            "table",
            "pages",
            "rename-folder",
            "guides/mac",
            "mac",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("already has that name"));
    let mcp = stand_in(dir.path(), &[
        text(&json!({"page": {"id": "page_a", "title": "Notes", "version": 1, "storage_path": "guides/notes.md"}, "sources": []}).to_string()),
        text("{\"folders\":[{\"path\":\"guides\"}],\"truncated\":false}"),
        text("{\"storage_path\":\"guides/notes.md\"}"),
    ]);
    cli(&mcp)
        .env("HOME", dir.path())
        .args(["--format", "table", "pages", "move", "page_a", "guides"])
        .assert()
        .success()
        .stdout(predicate::str::contains("already there"));
    let mcp = stand_in(
        dir.path(),
        &[
            text(
                &json!({"page": {"id": "page_a", "title": "Notes", "version": 1}, "sources": []})
                    .to_string(),
            ),
            text("Page already has the name \"Notes\". Nothing changed."),
        ],
    );
    cli(&mcp)
        .env("HOME", dir.path())
        .args(["--format", "table", "pages", "rename", "page_a", "Notes"])
        .assert()
        .success()
        .stdout(predicate::str::contains("already has the name"));
}

#[test]
fn deleting_folder_reports_drafts_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(
        dir.path(),
        &[text(
            "{\"path\":\"guides\",\"archived_pages\":0,\"drafts\":2}",
        )],
    );
    cli(&mcp)
        .env("HOME", dir.path())
        .args([
            "--format",
            "table",
            "pages",
            "delete-folder",
            "guides",
            "--yes",
        ])
        .assert()
        .success()
        .stdout(
            "Deleted the folder guides. 2 pages still being written stay, outside the folder.\n",
        );
}

#[test]
fn unsuccessful_page_delete_and_memory_confirm_fail_even_when_quiet() {
    for mode in ["table", "json", "quiet"] {
        let dir = tempfile::tempdir().unwrap();
        let replies = if mode == "table" {
            vec![text("missing"), text("Memory mem_missing not found.")]
        } else {
            vec![text("Memory mem_missing not found.")]
        };
        let mcp = stand_in(dir.path(), &replies);
        let mut cmd = cli(&mcp);
        cmd.env("HOME", dir.path());
        if mode == "quiet" {
            cmd.arg("--quiet");
        } else {
            cmd.args(["--format", mode]);
        }
        let output = cmd
            .args(["memories", "confirm", "mem_missing"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("Memory mem_missing not found."));
        let stdout = output.get_output().stdout.as_slice();
        if mode == "json" {
            let _: serde_json::Value = serde_json::from_slice(stdout).unwrap();
        } else {
            assert!(stdout.is_empty());
        }
        let mcp = stand_in(
            dir.path(),
            &[
                text(
                    &json!({"page":{"id":"page_a","title":"Notes","version":1},"sources":[]})
                        .to_string(),
                ),
                text("Page \"Notes\nwarning: test\" is not active; nothing was archived."),
            ],
        );
        let mut cmd = cli(&mcp);
        cmd.env("HOME", dir.path());
        if mode == "quiet" {
            cmd.arg("--quiet");
        } else {
            cmd.args(["--format", mode]);
        }
        let output = cmd
            .args(["pages", "delete", "page_a", "--yes"])
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "is not active; nothing was archived",
            ));
        let stdout = output.get_output().stdout.as_slice();
        if mode == "json" {
            let _: serde_json::Value = serde_json::from_slice(stdout).unwrap();
        } else {
            assert!(stdout.is_empty());
        }
        let mcp = stand_in(
            dir.path(),
            &[
                text(
                    &json!({"page":{"id":"page_a","title":"Notes","version":1},"sources":[]})
                        .to_string(),
                ),
                text("The page is already archived."),
            ],
        );
        let mut cmd = cli(&mcp);
        cmd.env("HOME", dir.path());
        if mode == "quiet" {
            cmd.arg("--quiet");
        } else {
            cmd.args(["--format", mode]);
        }
        let output = cmd
            .args(["pages", "delete", "page_a", "--yes"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("already archived"));
        let stdout = output.get_output().stdout.as_slice();
        if mode == "json" {
            let _: serde_json::Value = serde_json::from_slice(stdout).unwrap();
        } else {
            assert!(stdout.is_empty());
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let title = "is not active; nothing was archived";
    let mcp = stand_in(dir.path(), &[
        text(&json!({"page":{"id":"page_a","title":title,"version":1},"sources":[]}).to_string()),
        text(&format!("Page \"{title}\" archived. Its history is kept, and the person can restore it from the archive.")),
    ]);
    cli(&mcp)
        .env("HOME", dir.path())
        .args(["--format", "table", "pages", "delete", "page_a", "--yes"])
        .assert()
        .success();
    for format in ["table", "json", "quiet"] {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let _ = stream.read(&mut request).unwrap();
            let body = r#"{"applied":0,"duplicate":0,"failed":1,"remaining":0,"details":[{"file":"entry","kind":"memory","outcome":"failed","error":"refused"}]}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let mcp = stand_in(dir.path(), &[]);
        let mut cmd = cli(&mcp);
        cmd.env("HOME", dir.path())
            .env("WENLAN_DATA_DIR", dir.path())
            .env("WENLAN_HOST", format!("http://{address}"));
        if format == "quiet" {
            cmd.arg("--quiet");
        } else {
            cmd.args(["--format", format]);
        }
        let output =
            cmd.args(["outbox", "drain"]).assert().failure().stderr(
                predicate::str::contains("failed: 1").and(predicate::str::contains("refused")),
            );
        if format == "json" {
            output.stdout(predicate::str::contains("\"failed\": 1"));
        }
        server.join().unwrap();
    }
}

#[test]
fn pages_delete_folder_asks_and_says_where_its_pages_went() {
    // An empty folder goes without a question.
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(
        dir.path(),
        &[text("{\"path\":\"guides\",\"archived_pages\":0}")],
    );
    cli(&mcp)
        .args(["--format", "table", "pages", "delete-folder", "guides"])
        .assert()
        .success()
        .stdout("Deleted the folder guides. It held no pages.\n");
    assert_eq!(
        calls(dir.path())[0]["arguments"],
        json!({ "path": "guides", "archive_pages": false })
    );

    // One with pages asks, with their number.
    let dir = tempfile::tempdir().unwrap();
    let mut held = text("The folder was not deleted. “guides” holds pages (2). Deleting it moves them to Archived pages.");
    held["isError"] = json!(true);
    let mcp = stand_in(dir.path(), &[held]);
    cli(&mcp)
        .args(["pages", "delete-folder", "guides"])
        .assert()
        .failure()
        .stderr(
            predicate::str::contains("Its 2 pages move to Archived pages.")
                .and(predicate::str::contains("--yes")),
        );
    assert_eq!(calls(dir.path()).len(), 1);

    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(
        dir.path(),
        &[text("{\"path\":\"guides\",\"archived_pages\":2}")],
    );
    cli(&mcp)
        .args([
            "--format",
            "table",
            "pages",
            "delete-folder",
            "guides/",
            "-y",
        ])
        .assert()
        .success()
        .stdout("Deleted the folder guides. 2 pages are in Archived pages.\n");
    assert_eq!(
        calls(dir.path())[0]["arguments"],
        json!({ "path": "guides", "archive_pages": true })
    );
}

#[test]
fn memories_forget_asks_and_confirm_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(dir.path(), &[]);
    cli(&mcp)
        .args(["memories", "forget", "mem_1"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--yes"));

    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(dir.path(), &[text("Memory mem_1 confirmed.")]);
    cli(&mcp)
        .args(["memories", "confirm", "mem_1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("confirmed"));
    assert_eq!(
        calls(dir.path())[0]["arguments"],
        json!({ "memory_id": "mem_1" })
    );

    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(
        dir.path(),
        &[
            text("A memory\n\nA memory body"),
            text("Memory mem_1 confirmed."),
        ],
    );
    cli(&mcp)
        .args(["--format", "table", "memories", "confirm", "mem_1"])
        .assert()
        .success()
        .stdout(
            "Wenlan · memory confirmed\n\"A memory\"\n  Open http://127.0.0.1:9/#/memory/mem_1\n",
        );
    let sent = calls(dir.path());
    assert_eq!(sent[0]["name"], "read_memory");
    assert_eq!(sent[1]["name"], "confirm_memory");
}

#[test]
fn sources_read_needs_a_space_and_sends_the_kind() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(dir.path(), &[text("the text")]);
    cli(&mcp)
        .args(["sources", "read", "src_1"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--space"));

    cli(&mcp)
        .args([
            "--space", "Product", "sources", "read", "src_1", "--kind", "webpage", "--limit", "100",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("the text"));
    assert_eq!(
        calls(dir.path())[0]["arguments"],
        json!({ "source": "webpage", "source_id": "src_1", "space": "Product", "offset": 0, "limit": 100 })
    );
}

#[test]
fn ux_cli_2_help_keeps_advanced_commands_on_a_second_page() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = stand_in(dir.path(), &[]);
    cli(&mcp).arg("--help").assert().success().stdout(
        predicate::str::contains("wenlan help all")
            .and(predicate::str::contains("\n  init "))
            .and(predicate::str::contains("\n  start ").not())
            .and(predicate::str::contains("\n  models ").not()),
    );
    cli(&mcp).args(["help", "all"]).assert().success().stdout(
        predicate::str::contains("\n  models ")
            .and(predicate::str::contains("\n  tool "))
            .and(predicate::str::contains("\n  start "))
            .and(predicate::str::contains("\nOptions:")),
    );
    // Earlier names keep working after a rename.
    cli(&mcp)
        .args(["team", "host", "--help"])
        .assert()
        .success();
    cli(&mcp)
        .args(["wiki", "status", "--help"])
        .assert()
        .success();
    cli(&mcp)
        .args(["background", "on", "--help"])
        .assert()
        .success();
    cli(&mcp)
        .args(["team", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\n  share "));
}

/// A page the person stopped AI tools from reading: the undo they type in
/// their own terminal goes on as theirs.
#[cfg(target_os = "linux")]
#[test]
fn in_the_persons_terminal_undo_puts_a_stopped_page_back() {
    const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("person.key"), KEY).unwrap();
    let mut refusal = text(wenlan_types::responses::PAGE_STOPPED);
    refusal["isError"] = json!(true);
    let mcp = stand_in(dir.path(), &[refusal]);
    let edit = |version: i64| {
        json!({"kind": "ai_edit", "at": 1_800_000_000 + version, "version": version,
               "edited_by": "agent_refresh", "text": format!("Text {version}")})
    };
    let revisions = json!({"page_id": "page_a", "current_version": 2, "user_edited": false,
                           "entries": [], "history": [edit(2), edit(1)]})
    .to_string();
    let theirs = |body: Value| format!("AUTH403 x-wenlan-person-key {KEY} {body}");
    let (host, requests) = common::spawn_stub(vec![
        (
            "GET /api/health",
            json!({"status": "ok", "db_initialized": true, "version": "test",
                   "data_root": dir.path()})
            .to_string(),
        ),
        (
            "GET /api/pages/recent-changes?limit=100",
            json!([{"page_id": "page_a", "title": "Atlas", "change_kind": "revised",
                    "changed_at_ms": 1_800_000_002_000_i64}])
            .to_string(),
        ),
        (
            "GET /api/pages/page_a/revisions?include=text",
            revisions.clone(),
        ),
        ("GET /api/pages/page_a/revisions?include=text", revisions),
        (
            "GET /api/activities?actions=forget,memory_restore",
            json!({"activities": []}).to_string(),
        ),
        ("GET /api/rules/setup/review?with_also=true", "{}".into()),
        (
            "POST /api/pages/page_a/restore-version",
            theirs(
                json!({"restored_from": 1, "write": {"ok": true, "write_outcome": "wrote", "warnings": [
                    "The page is back as it was, but this couldn't be put back: \"Atlas ships Monday\" (it changed or could not be put back)"
                ]}}),
            ),
        ),
    ]);
    let mut command = cli(&mcp);
    command
        .env("WENLAN_HOST", host)
        .env("WENLAN_DATA_DIR", dir.path());
    let code = wenlan_types::undo::undo_code("page", "page_a", 2);
    let said = common::in_terminal(&command, &["undo", &code], "");
    let calls: Vec<_> = requests.try_iter().map(|(line, _)| line).collect();
    assert!(
        calls
            .iter()
            .any(|line| line == "POST /api/pages/page_a/restore-version"),
        "{calls:?}"
    );
    assert!(said.contains("Atlas ships Monday"), "{said}");
    assert!(
        said.contains("Atlas") && said.contains("version 1"),
        "{said}"
    );
}

#[test]
fn ux_who_19_piped_page_undo_leaves_sources_for_a_terminal() {
    const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("person.key"), KEY).unwrap();
    let warning = "The page is back as it was, but this couldn't be put back: \"Atlas ships Monday\" (only the person can put it back)";
    let mcp = stand_in(
        dir.path(),
        &[text(&format!(
            "Restored version 1 of page page_a\nwarning: {warning}"
        ))],
    );
    let edit = |version: i64| {
        json!({"kind": "ai_edit", "at": 1_800_000_000 + version,
        "version": version, "edited_by": "agent_refresh", "text": format!("Text {version}")})
    };
    let revisions = json!({"page_id":"page_a", "current_version":2, "user_edited":false,
        "entries":[], "history":[edit(2), edit(1)]})
    .to_string();
    let (host, requests) = common::spawn_stub(vec![
        ("GET /api/health", json!({"status":"ok", "db_initialized":true, "version":"test", "data_root":dir.path()}).to_string()),
        ("GET /api/pages/recent-changes?limit=100", json!([{"page_id":"page_a", "title":"Atlas", "change_kind":"revised", "changed_at_ms":1_800_000_002_000_i64}]).to_string()),
        ("GET /api/pages/page_a/revisions?include=text", revisions.clone()),
        ("GET /api/pages/page_a/revisions?include=text", revisions),
        ("GET /api/activities?actions=forget,memory_restore", json!({"activities":[]}).to_string()),
        ("GET /api/rules/setup/review?with_also=true", "{}".into()),
    ]);
    let code = wenlan_types::undo::undo_code("page", "page_a", 2);
    let mut command = cli(&mcp);
    common::outside_ai_tools(&mut command);
    let output = command
        .env("WENLAN_HOST", host)
        .env("WENLAN_DATA_DIR", dir.path())
        .env_remove("WENLAN_SESSION")
        .env_remove("CODEX_THREAD_ID")
        .args(["undo", &code])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let calls: Vec<_> = requests.try_iter().map(|(line, _)| line).collect();
    let sent = self::calls(dir.path());
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["name"], "restore_page_version");
    assert_eq!(
        sent[0]["arguments"],
        json!({"page_id":"page_a", "version":1, "expected_version":2})
    );
    assert!(
        !calls
            .iter()
            .any(|line| line == "POST /api/memory/page_a/update-page"),
        "{calls:?}"
    );
    let said = String::from_utf8_lossy(&output.stdout).to_string()
        + &String::from_utf8_lossy(&output.stderr);
    assert!(said.contains(warning), "{said}");
}

/// Run with no terminal at all, as a program does, a page request is not the
/// person's even when nothing names an AI tool.
#[cfg(target_os = "linux")]
#[test]
fn with_no_terminal_a_page_request_is_not_the_persons() {
    const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("person.key"), KEY).unwrap();
    let mcp = stand_in(dir.path(), &[]);
    let (host, _requests) = common::spawn_stub(vec![
        (
            "GET /api/health",
            json!({"status": "ok", "db_initialized": true, "version": "test",
                   "data_root": dir.path()})
            .to_string(),
        ),
        (
            "GET /api/pages/recent-changes?limit=100",
            format!("AUTH403 x-wenlan-person-key {KEY} []"),
        ),
    ]);
    let mut command = cli(&mcp);
    command
        .env("WENLAN_HOST", host)
        .env("WENLAN_DATA_DIR", dir.path());
    for name in [
        "WENLAN_SESSION",
        "CODEX_THREAD_ID",
        "CLAUDECODE",
        "CODEX_SANDBOX",
        "CODEX_CI",
        "CURSOR_AGENT",
        "GEMINI_CLI",
    ] {
        command.env_remove(name);
    }
    command.arg("undo").assert().failure();
    // The same request from the person's terminal is answered.
    let said = common::in_terminal(&command, &["undo"], "");
    assert!(!said.contains("requires auth"), "{said}");
}

#[test]
fn ux_cli_18_json_receipts_carry_the_undo() {
    let page = text(&json!({ "page": { "id": "page_a", "title": "Install notes", "version": 1 }, "sources": [] }).to_string());
    let archived = "Page page_a archived.\nUndo wenlan undo abc123";
    let forgotten = "Memory forgotten: it can be restored\nUndo wenlan undo def456";
    let mut written = text("Refreshed page page_a");
    written["_meta"] = json!({"wenlan/updated": {"count": 1, "items": [{
        "kind": "page", "title": "Install notes", "action": "updated", "from": "Terminal",
        "sent_to": [], "undo_code": "ghi789"
    }]}});
    for (replies, args, said, code) in [
        (
            vec![page.clone(), text(archived)],
            &["pages", "delete", "page_a", "--yes"][..],
            archived,
            "abc123",
        ),
        (
            vec![text(forgotten)],
            &["memories", "forget", "mem_1", "--yes"][..],
            forgotten,
            "def456",
        ),
        (
            vec![page, written],
            &["pages", "write", "page_a"][..],
            "Refreshed page page_a",
            "ghi789",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mcp = stand_in(dir.path(), &replies);
        let output = cli(&mcp)
            .args(["--format", "json"])
            .args(args)
            .write_stdin("Body.\n")
            .output()
            .unwrap();
        let shown: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            shown,
            json!({ "text": said, "undo": format!("wenlan undo {code}") })
        );
    }
}
