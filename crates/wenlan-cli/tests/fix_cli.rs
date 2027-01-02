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
    common::outside_ai_tools(&mut command);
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

/// Deleting a page they wrote is the person's own act too: typed in their
/// terminal and answered there, it goes with the person key and can be undone.
#[cfg(target_os = "linux")]
#[test]
fn ux_who_2_in_the_persons_terminal_their_own_page_can_be_deleted() {
    for (typed, archived) in [("n\n", false), ("y\n", true)] {
        let data = tempfile::tempdir().unwrap();
        let health = health(data.path());
        let mut routes = vec![("GET /api/health", health); 6];
        routes.extend([
            (
                "GET /api/pages?status=active&knowledge_only=true&limit=200&offset=0",
                with_key(json!({ "pages": [page(CONTENT)] }).to_string()),
            ),
            (
                "GET /api/pages/page_atlas",
                with_key(json!({ "page": page(CONTENT) }).to_string()),
            ),
            (
                "DELETE /api/pages/page_atlas",
                with_key(json!({"status":"archived","restorable":true,"version":5}).to_string()),
            ),
        ]);
        let (host, requests) = common::spawn_stub(routes);
        let text = common::in_terminal(
            &person(&host, data.path()),
            &["pages", "delete", "atlas"],
            typed,
        );
        assert!(
            text.contains("Delete the page \"Project Atlas\"? [y/N]"),
            "{text}"
        );
        let deleted = requests
            .try_iter()
            .any(|(line, _)| line == "DELETE /api/pages/page_atlas");
        assert_eq!(deleted, archived, "{text}");
        if archived {
            let code = wenlan_types::undo::undo_code("page-archived", "page_atlas", 5);
            assert!(text.contains(&format!("wenlan undo {code}")), "{text}");
        } else {
            assert!(text.contains("Nothing deleted."), "{text}");
        }
    }
    for (restorable, expected) in [
        (true, "Page \"Project Atlas\" is already archived."),
        (
            false,
            "Page \"Project Atlas\" is not active; nothing was archived.",
        ),
    ] {
        let data = tempfile::tempdir().unwrap();
        let mut routes = vec![("GET /api/health", health(data.path())); 6];
        routes.extend([
            (
                "GET /api/pages/page_atlas",
                with_key(json!({"page": page(CONTENT)}).to_string()),
            ),
            (
                "DELETE /api/pages/page_atlas",
                with_key(json!({"status":"archived", "restorable":restorable}).to_string()),
            ),
        ]);
        let (host, _) = common::spawn_stub(routes);
        let text = common::in_terminal(
            &person(&host, data.path()),
            &["pages", "delete", "page_atlas"],
            "y\n",
        );
        assert!(text.contains(expected), "{text}");
    }
}

/// A terminal alone is not the person: an AI tool or its session, one Space, or
/// `--yes` never archives with the person key, whatever is typed.
#[cfg(target_os = "linux")]
#[test]
fn ux_who_2_a_terminal_that_is_not_the_persons_own_yes_deletes_nothing_of_theirs() {
    let delete = ["pages", "delete", "page_atlas"];
    for (set, extra) in [
        (Some(("WENLAN_AGENT_NAME", "claude-code")), None),
        (Some(("WENLAN_SESSION", "claude-code:abc")), None),
        (Some(("CODEX_THREAD_ID", "019a-thread")), None),
        (Some(("CLAUDECODE", "1")), None),
        (Some(("CODEX_SANDBOX", "seatbelt")), None),
        (Some(("WENLAN_SPACE", "work")), None),
        (None, Some(vec!["--space", "work"])),
        (None, Some(vec!["--all-spaces"])),
        (None, Some(vec!["--yes"])),
    ] {
        let data = tempfile::tempdir().unwrap();
        let mut routes = vec![("GET /api/health", health(data.path())); 6];
        routes.extend([
            (
                "GET /api/pages/page_atlas",
                with_key(json!({ "page": page(CONTENT) }).to_string()),
            ),
            (
                "DELETE /api/pages/page_atlas",
                with_key(json!({"status":"archived","restorable":true,"version":5}).to_string()),
            ),
        ]);
        let (host, _requests) = common::spawn_stub(routes);
        let mut command = person(&host, data.path());
        if let Some((name, value)) = set {
            command.env(name, value);
        }
        let args: Vec<&str> = delete
            .into_iter()
            .chain(extra.clone().unwrap_or_default())
            .collect();
        let text = common::in_terminal(&command, &args, "y\n");
        // The scripted daemon archives only for the person key.
        assert!(!text.contains("wenlan undo"), "{set:?} {extra:?}: {text}");
    }
}

/// An AI tool that opens a terminal of its own and types yes is not the
/// person. Someone typing in a terminal such a tool opened is told why.
#[cfg(target_os = "linux")]
#[test]
fn ux_who_2_a_terminal_an_ai_tool_opened_is_not_the_persons() {
    use wenlan_types::rulesync::{RulesReviewList, ToolChangeSentLine};
    let review = RulesReviewList {
        sent: vec![ToolChangeSentLine {
            id: "sent:skill:save:standup".into(),
            undo_code: None,
            name: "standup".into(),
            tool: String::new(),
            tools: vec!["Codex".into()],
            from_ai_tool: true,
            from_library: false,
            added: false,
            answer: None,
            changes: None,
            all_changes: Vec::new(),
            earlier: false,
            other_files: Vec::new(),
            left_out: None,
            at: 4_000_000_000,
        }],
        ..RulesReviewList::default()
    };
    let code = wenlan_types::undo::undo_code("memory", "mem_1", 0);
    for (args, tool, said, opened) in [
        // The same list for the person, to show the skill is there.
        (vec!["undo"], "", "standup", false),
        (
            vec!["undo", code.as_str()],
            "1",
            "Only you can undo this change",
            true,
        ),
        (
            vec!["fix", "Atlas", "--text", "Marhc", "--note", "Fix it."],
            "1",
            "Only you can ask for a fix",
            true,
        ),
        // What only the person may undo is not listed as if this could.
        (vec!["undo"], "1", "only you can undo those", true),
    ] {
        let data = tempfile::tempdir().unwrap();
        let mut routes = vec![("GET /api/health", health(data.path())); 6];
        routes.extend([
            ("GET /api/pages/recent-changes?limit=100", "[]".to_string()),
            (
                "GET /api/activities?actions=forget,memory_restore",
                json!({"activities": [{
                    "id": 1, "timestamp": 1_800_000_000, "agent_name": "codex",
                    "action": "forget", "memory_ids": "mem_1", "query": null,
                    "detail": "forgot \"Atlas date\"", "memory_titles": []
                }]})
                .to_string(),
            ),
            (
                "GET /api/rules/setup/review?with_also=true",
                with_key(serde_json::to_string(&review).unwrap()),
            ),
        ]);
        let (host, _requests) = common::spawn_stub(routes);
        let mut command = person(&host, data.path());
        command.env("CLAUDECODE", tool);
        let text = common::in_terminal(&command, &args, "yes\n");
        assert!(text.contains(said), "{args:?}: {text}");
        assert_eq!(
            text.contains("An AI tool opened this terminal (CLAUDECODE is set)"),
            opened,
            "{args:?}: {text}"
        );
        assert!(
            tool.is_empty() || !text.contains("standup"),
            "{args:?}: {text}"
        );
    }
}

/// The person types the command in their own terminal: the fix is asked for
/// and both lines and the undo are printed.
#[cfg(target_os = "linux")]
#[test]
fn in_the_persons_terminal_a_fix_prints_both_lines_and_the_undo() {
    let data = tempfile::tempdir().unwrap();
    let (host, requests) = daemon(
        data.path(),
        CONTENT,
        Some(with_key(
            json!({"version": 5, "replacement": "March"}).to_string(),
        )),
    );
    let text = common::in_terminal(
        &person(&host, data.path()),
        &[
            "fix",
            "Atlas",
            "--text",
            "Marhc",
            "--note",
            "-ish, fix the spelling",
        ],
        "",
    );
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

/// A page with sources: the terminal corrects where the words came from too,
/// with the same tool, and says what was left.
#[cfg(target_os = "linux")]
#[test]
fn ux_who_19_the_terminals_fix_reaches_the_source_and_says_so() {
    let report = json!({
        "corrected": [{"kind": "memory", "id": "mem_1", "title": "Atlas ships in Marhc."}],
        "left": [
            {"kind": "memory", "id": "mem_2", "title": "Old chat", "why": "original"},
            {"kind": "memory", "id": "mem_3", "title": "Team size", "why": "never_said_it"}
        ],
        "pages_to_check": [{"kind": "page", "id": "page_2", "title": "Roadmap"}]
    });
    for (answer, said) in [
        (
            with_key(report.to_string()),
            "Also fixed where it came from: \"Atlas ships in Marhc\"\r\n\
             1 other page that may say the same is checked next.\r\n\
             Left as is, so it still says the old thing: \"Old chat\"\r\n\
             Undo:",
        ),
        (
            "409:{\"error\":\"no\"}".to_string(),
            "Couldn't check where this came from, so it may still say the old thing.\r\nUndo:",
        ),
    ] {
        let data = tempfile::tempdir().unwrap();
        let health = health(data.path());
        let mut sourced = page(CONTENT);
        sourced["source_memory_ids"] = json!(["mem_1", "mem_2", "mem_3"]);
        let mut routes = vec![("GET /api/health", health); 6];
        routes.extend([
            (
                "GET /api/pages?status=active&knowledge_only=true&limit=200&offset=0",
                with_key(json!({ "pages": [sourced] }).to_string()),
            ),
            (
                "GET /api/pages/page_atlas",
                with_key(json!({ "page": sourced }).to_string()),
            ),
            (
                "GET /api/status",
                json!({ "is_running": true, "fix_tool": "claude-code" }).to_string(),
            ),
            (
                "POST /api/pages/page_atlas/fix?tool=claude-code",
                with_key(json!({"version": 5, "replacement": "March"}).to_string()),
            ),
            (
                "POST /api/pages/page_atlas/fix/source?tool=claude-code",
                answer,
            ),
        ]);
        let (host, requests) = common::spawn_stub(routes);
        let text = common::in_terminal(
            &person(&host, data.path()),
            &["fix", "Atlas", "--text", "Marhc", "--note", "spelling"],
            "",
        );
        assert!(text.contains(said), "{text}");
        let (_, body) = requests
            .try_iter()
            .find(|(line, _)| line == "POST /api/pages/page_atlas/fix/source?tool=claude-code")
            .expect("the source was asked about");
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap(),
            json!({"version": 5, "start": 24, "was": "Marhc", "now": "March", "note": "spelling"})
        );
    }
}

#[test]
fn an_ai_tool_session_or_pipe_is_refused_and_nothing_is_sent() {
    // An AI tool's shell that names no tool still has no terminal.
    let ai = "An AI tool can't run `wenlan fix`.";
    let pipe = "Run it again without a pipe or redirect.";
    for (name, value, said) in [
        ("WENLAN_AGENT_NAME", "claude-code", ai),
        ("WENLAN_SESSION", "claude-code:abc", ai),
        ("CLAUDECODE", "1", ai),
        ("CODEX_SANDBOX", "seatbelt", ai),
        ("CODEX_CI", "1", ai),
        ("CURSOR_AGENT", "1", ai),
        ("GEMINI_CLI", "1", ai),
        // Empty is as good as not set.
        ("CLAUDECODE", "", pipe),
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
