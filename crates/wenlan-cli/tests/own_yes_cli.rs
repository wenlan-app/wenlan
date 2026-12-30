// SPDX-License-Identifier: Apache-2.0
//! The commands that take the person's own yes, in a terminal an AI tool
//! opened by itself.
#![cfg(target_os = "linux")]

mod common;

use assert_cmd::Command;
use serde_json::json;
use std::path::Path;

fn cli(host: &str, home: &Path) -> Command {
    let mut command = Command::cargo_bin("wenlan").unwrap();
    command
        .env("HOME", home)
        .env("CODEX_HOME", home.join(".codex"))
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("WENLAN_HOST", host)
        .env("WENLAN_NO_AUTOSTART", "1")
        .env("WENLAN_DATA_DIR", home.join("data"))
        .env("WENLAN_DEV_STATE_DIR", home.join("state"));
    command
}

const OPENED: &str = "An AI tool opened this terminal";

/// Every command that changes rules, skills or the library on a typed yes
/// stops before it asks Wenlan for anything, and says why to a person typing.
#[test]
fn ux_skill_13_a_terminal_an_ai_tool_opened_answers_no_rule_or_skill() {
    for args in [
        &["rules", "review", "plan1"][..],
        &["rules", "review", "plan1", "all-tools"],
        &["rules", "adopt"],
        &["rules", "share"],
        &["rules", "restore"],
        &["rules", "on"],
        &["rules", "off"],
        &["rules", "weekly", "off"],
        &["rules", "settings", "folder"],
        &["rules", "use-shared-again", "codex"],
        &["rules", "shared-edits"],
        &["rules", "shared", "apply", "plan1"],
        &["rules", "history", "restore", "v1"],
        &["skills", "install", "o/r/notes"],
        &["skills", "import", "notes"],
        &["skills", "remove", "notes"],
        &["skills", "share", "notes"],
        &["skills", "undo-share", "notes"],
        &["skills", "review", "p1", "accept"],
        &["wiki", "rules-review", "p1", "accept"],
    ] {
        let home = tempfile::tempdir().unwrap();
        let (host, requests) = common::spawn_stub(vec![("GET /api/health", "{}".into()); 2]);
        let mut command = cli(&host, home.path());
        command.env("CLAUDECODE", "1");
        let said = common::in_terminal(&command, args, "yes\nyes\n");
        assert!(said.contains(OPENED), "{args:?}: {said}");
        assert_eq!(requests.try_iter().count(), 0, "{args:?}: {said}");
    }
}

/// Without a terminal the refusal still says whose command it is.
#[test]
fn ux_skill_13_an_ai_tools_pipe_saves_no_skill_as_the_person() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("body.md"), "Take notes.").unwrap();
    let body = home.path().join("body.md");
    let save = |tool: Option<&str>| {
        let (host, requests) = common::spawn_stub(vec![("GET /api/health", "{}".into()); 2]);
        let mut command = cli(&host, home.path());
        common::outside_ai_tools(&mut command);
        if let Some(tool) = tool {
            command.env(tool, "1");
        }
        let output = command
            .args([
                "skills",
                "save",
                "notes",
                "--description",
                "Notes",
                "--body",
            ])
            .arg(&body)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        (said, requests.try_iter().count())
    };
    let (said, asked) = save(Some("CODEX_CI"));
    assert!(said.contains("save_skill"), "{said}");
    assert_eq!(asked, 0, "{said}");
    let (said, asked) = save(None);
    assert!(!said.contains("save_skill") && asked > 0, "{said}");
}

/// What an AI tool may do in its own shell stays open: reading what waits.
#[test]
fn ux_skill_13_an_ai_tools_terminal_still_reads_what_waits() {
    let home = tempfile::tempdir().unwrap();
    for args in [&["rules", "review"][..], &["skills", "pending"]] {
        let (host, requests) =
            common::spawn_stub(vec![("GET /api/health", json!({}).to_string()); 2]);
        let mut command = cli(&host, home.path());
        command.env("CLAUDECODE", "1");
        let said = common::in_terminal(&command, args, "");
        assert!(!said.contains(OPENED), "{args:?}: {said}");
        assert!(requests.try_iter().count() > 0, "{args:?}: {said}");
    }
}
