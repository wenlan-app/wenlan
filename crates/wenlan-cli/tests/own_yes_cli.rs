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
    // An AI tool that runs these tests names itself; here only its shell counts.
    for name in [
        "CODEX_THREAD_ID",
        "WENLAN_SESSION",
        "WENLAN_AGENT_NAME",
        "WENLAN_SPACE",
    ] {
        command.env_remove(name);
    }
    command
}

const OPENED: &str = "An AI tool opened this terminal";

/// A backup to go back to, so that `backup restore` gets as far as its question.
fn one_backup(home: &Path) {
    let dir = home.join("data/backups/daily-1");
    std::fs::create_dir_all(&dir).unwrap();
    let record = json!({"format": 1, "taken_at": 1_800_000_000, "schema": 1, "pages": 1,
                        "memories": 1, "bytes": 1, "parts": []});
    std::fs::write(dir.join("backup.json"), record.to_string()).unwrap();
}

/// Each command that takes the person's yes for rules, skills, a backup, a
/// page's lock, or how far an AI tool is trusted stops before it asks Wenlan
/// for anything, and says why to a person typing.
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
        &["rules", "undo-bring-in", "b1"],
        &["skills", "install", "o/r/notes"],
        &["skills", "import", "notes"],
        &["skills", "remove", "notes"],
        &["skills", "share", "notes"],
        &["skills", "undo-share", "notes"],
        &["skills", "review", "p1", "accept"],
        &["wiki", "rules-review", "p1", "accept"],
        &["backup", "restore"],
        &["pages", "unlock", "page_1"],
        &["agents", "edit", "codex", "--trust", "full"],
        &["sources", "ai-memory", "start"],
        &["sources", "ai-memory", "stop", "--yes"],
        &["sources", "ai-memory", "undo", "codex", "--yes"],
        &["sources", "ai-memory", "follow", "codex"],
    ] {
        let home = tempfile::tempdir().unwrap();
        one_backup(home.path());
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
    for args in [
        &["rules", "review"][..],
        &["skills", "pending"],
        &["team", "status"],
        &["team", "rules", "shared"],
        &["team", "rules", "proposals"],
        &["team", "skills", "shared"],
    ] {
        let (host, requests) =
            common::spawn_stub(vec![("GET /api/health", json!({}).to_string()); 2]);
        let mut command = cli(&host, home.path());
        command.env("CLAUDECODE", "1");
        let said = common::in_terminal(&command, args, "");
        assert!(!said.contains(OPENED), "{args:?}: {said}");
        assert!(requests.try_iter().count() > 0, "{args:?}: {said}");
    }
}

/// The same backup in the person's own terminal gets to the question.
#[test]
fn ux_skill_13_the_persons_terminal_is_asked_about_a_backup() {
    let home = tempfile::tempdir().unwrap();
    one_backup(home.path());
    let said = common::in_terminal(
        &cli("http://127.0.0.1:1", home.path()),
        &["backup", "restore"],
        "n\n",
    );
    assert!(said.contains("Go back? [y/N]"), "{said}");
    assert!(said.contains("Nothing changed."), "{said}");
}

/// The person's own terminal unlocks a page, and one limited to a Space keeps
/// to it. Without a terminal nobody does.
#[test]
fn ux_who_2_only_the_persons_terminal_unlocks_a_page() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        wenlan_types::person_key::path_in(home.path()),
        "ab".repeat(32),
    )
    .unwrap();
    let health =
        json!({"status":"ok","db_initialized":true,"version":"test","data_root":home.path()});
    let unlocked = json!({"page_id":"page_1","review_required":false,"ai_edits":"propose"});
    let unlock = &["pages", "unlock", "page_1"];
    let stub = || {
        common::spawn_stub(vec![
            ("GET /api/health", health.to_string()),
            (
                "PUT /api/pages/page_1/review-required",
                format!("AUTH403 x-wenlan-space Work {unlocked}"),
            ),
        ])
    };
    let (host, _requests) = stub();
    let mut command = cli(&host, home.path());
    command.env("WENLAN_SPACE", "Work");
    let said = common::in_terminal(&command, unlock, "");
    assert!(said.contains("Unlocked page page_1"), "{said}");

    let (host, requests) = stub();
    let mut command = cli(&host, home.path());
    common::outside_ai_tools(&mut command);
    let output = command.args(unlock).output().unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(
        said.contains("only when you run it in a terminal"),
        "{said}"
    );
    assert_eq!(requests.try_iter().count(), 0, "{said}");
}

/// Who is on the team, what it is given, and who is signed in on this
/// computer: none of them change from a terminal an AI tool opened.
#[test]
fn ux_skill_13_a_terminal_an_ai_tool_opened_changes_no_team_or_sign_in() {
    for args in [
        &["team", "start", "Fixture"][..],
        &["team", "stop"],
        &["team", "rename", "Fixture"],
        &["team", "invite", "Amy"],
        &["team", "update", "Amy", "--name", "Ann"],
        &["team", "remove", "Amy"],
        &["team", "role", "Amy", "admin"],
        &["team", "new-key", "Amy"],
        &["team", "share", "Work", "--everyone"],
        &["team", "create-space", "Work"],
        &["team", "revoke-key", "k1"],
        &["team", "join", "https://team.test/join#wlt_abc"],
        &["team", "publish", "page", "page_1", "--space-id", "s1"],
        &["team", "withdraw", "i1"],
        &[
            "team",
            "rules",
            "propose",
            "--space",
            "everyone",
            "/tmp/rules.md",
        ],
        &["team", "rules", "share", "--rule", "Tone"],
        &["team", "rules", "unshare", "--rule", "Tone"],
        &["team", "rules", "everywhere", "off"],
        &[
            "team", "rules", "lock", "Tone", "--space", "everyone", "--reason", "safety",
        ],
        &["team", "rules", "unlock", "Tone", "--space", "everyone"],
        &["team", "rules", "proposals", "decide", "p1", "--accept"],
        &["team", "skills", "share", "ship", "--everywhere"],
        &["team", "skills", "unshare", "ship"],
        &["team", "skills", "decide", "p1", "--accept"],
        &["wiki", "rules-team", "Fixture"],
        &["wiki", "shared-rules-review", "p1", "accept"],
        &["wiki", "shared-rules-propose", "/tmp/rules.md"],
        &["github", "connect", "/tmp"],
        &["github", "library"],
        &["github", "sync", "/tmp"],
        &["github", "stop", "/tmp"],
        &["github", "sign-in"],
        &["github", "sign-out"],
        &["account", "remove", "Laptop"],
        &["account", "delete"],
    ] {
        let home = tempfile::tempdir().unwrap();
        let (host, requests) = common::spawn_stub(vec![("GET /api/health", "{}".into()); 6]);
        let mut command = cli(&host, home.path());
        command.env("CLAUDECODE", "1");
        let said = common::in_terminal(&command, args, "yes\nyes\n");
        // Refused for that alone while nobody can sign in yet (UX-SIGN-17).
        let not_open = matches!(args, ["github", "connect" | "library" | "sign-in", ..])
            && said.contains("Signing in to Wenlan is not open yet.");
        assert!(not_open || said.contains(OPENED), "{args:?}: {said}");
        // Reading who is on the team first is fine; nothing is sent.
        let sent: Vec<_> = requests
            .try_iter()
            .filter(|(line, _)| !line.starts_with("GET "))
            .collect();
        assert!(sent.is_empty(), "{args:?}: {sent:?}");
    }
}
