// SPDX-License-Identifier: Apache-2.0
//! Terminal entry points for saving Space rules and managing personal setup.

mod common;

use assert_cmd::Command;
use common::spawn_stub;
use predicates::prelude::*;
use serde_json::json;
use std::{fs, path::Path};
use wenlan_types::rulesync::{AdoptionPlan, AdoptionSkillOutcome};

fn cli(base: &str) -> Command {
    let mut cmd = Command::cargo_bin("wenlan").unwrap();
    cmd.env("WENLAN_HOST", base)
        .env("WENLAN_NO_AUTOSTART", "1")
        .env_remove("WENLAN_AGENT_NAME")
        .env_remove("WENLAN_SPACE")
        .env_remove("WENLAN_DEFAULT_SPACE");
    common::outside_ai_tools(&mut cmd);
    cmd
}

fn personal_rules_cli(state: &Path) -> Command {
    let home = state.join("ai-tools/home");
    let mut cmd = cli("http://127.0.0.1:1");
    cmd.env("HOME", &home)
        .env("CODEX_HOME", home.join(".codex"))
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("WENLAN_DEV_STATE_DIR", state)
        .env("WENLAN_DATA_DIR", state.join("unused-data-root"))
        .env_remove("WENLAN_RULESYNC")
        .env_remove("WENLAN_SESSION")
        .env_remove("CODEX_THREAD_ID");
    cmd
}

#[cfg(unix)]
fn connected_cursor_cli(state: &Path, base: &str, session: Option<&str>) -> Command {
    connected_tool_cli(state, base, session, "cursor")
}

#[cfg(unix)]
fn connected_tool_cli(state: &Path, base: &str, session: Option<&str>, tool: &str) -> Command {
    fs::create_dir_all(state.join("unused-data-root")).unwrap();
    fs::write(state.join("unused-data-root/person.key"), "a".repeat(64)).unwrap();
    let mut cmd = personal_rules_cli(state);
    cmd.env("WENLAN_HOST", base)
        .env("WENLAN_RULESYNC", "1")
        .current_dir(state)
        .args(["connect", tool]);
    if let Some(session) = session {
        cmd.env("WENLAN_SESSION", session);
    }
    cmd
}

#[cfg(unix)]
fn connect_routes(adopted: bool, sync_response: Option<&str>) -> Vec<(&'static str, String)> {
    connect_routes_with_delivery_state(adopted, sync_response, "delivered")
}

#[cfg(unix)]
fn connect_routes_with_delivery_state(
    adopted: bool,
    sync_response: Option<&str>,
    delivery_state: &str,
) -> Vec<(&'static str, String)> {
    let agent = json!({
        "id":"cursor", "name":"cursor", "agent_type":"other", "description":null,
        "enabled":true, "trust_level":"trusted", "last_seen_at":null,
        "memory_count":0, "created_at":0, "updated_at":0
    });
    // Every field the daemon always sends; a short answer would not parse.
    let status = json!({
        "enabled":true, "adopted":adopted, "can_adopt":!adopted, "can_restore":adopted,
        "in_sync":false, "proposals":[], "review_tools":{}
    });
    // Another tool's blocked row comes first: it is never this tool's answer.
    let delivery = json!({"tools":[{
        "id":"codex", "display_name":"Codex", "connected":true, "method":"file",
        "state":"blocked", "rule_count":1
    },{
        "id":"cursor", "display_name":"Cursor", "connected":true, "method":"file",
        "state":delivery_state, "rule_count":1
    }]});
    // The rules calls ask for health first; spare answers are never asked for.
    let health = json!({"status":"ok","db_initialized":true,"version":"test"}).to_string();
    let mut routes = vec![("GET /api/health", health); 4];
    routes.extend([
        ("POST /api/agents", agent.to_string()),
        ("GET /api/rules/setup/status", status.to_string()),
    ]);
    if let Some(response) = sync_response {
        routes.push(("POST /api/rules/setup/sync", response.to_string()));
        // Asked after every sync: this tool's row decides what is said.
        routes.push(("GET /api/skills/delivery", delivery.to_string()));
    } else if !adopted {
        let delivery = json!({"tools":[{
            "id":"cursor", "display_name":"Cursor", "connected":true, "method":"file",
            "state":"on_request", "rule_count":1
        }]});
        routes.push(("GET /api/skills/delivery", delivery.to_string()));
    }
    routes
}

#[test]
fn rules_switch_persists_and_environment_overrides_it() {
    let state = tempfile::tempdir().unwrap();
    let home = state.path().join("ai-tools/home");
    fs::create_dir_all(home.join(".gemini")).unwrap();
    fs::write(home.join(".gemini/GEMINI.md"), "Gemini rules.\n").unwrap();
    let marker = state.path().join("unused-data-root/rulesync.on");

    personal_rules_cli(state.path())
        .args(["rules", "on"])
        .assert()
        .success();
    assert!(marker.is_file());
    for (override_value, expected) in [(None, true), (Some("0"), false)] {
        let mut command = personal_rules_cli(state.path());
        if let Some(value) = override_value {
            command.env("WENLAN_RULESYNC", value);
        }
        let output = command
            .args(["rules", "adopt", "--dry-run", "--format", "json"])
            .assert()
            .success();
        let plan: AdoptionPlan = serde_json::from_slice(&output.get_output().stdout).unwrap();
        assert_eq!(
            plan.files
                .iter()
                .any(|file| file.path == ".gemini/GEMINI.md"),
            expected
        );
    }
    personal_rules_cli(state.path())
        .args(["rules", "off"])
        .assert()
        .success();
    assert!(!marker.exists());
}

#[cfg(unix)]
#[test]
fn ux_cli_12_connect_sends_adopted_rules_in_the_same_step() {
    let state = tempfile::tempdir().unwrap();
    let report = json!({
        "written":[".cursor/rules/wenlan.mdc"], "blocked":[], "proposals":[], "message":"done"
    });
    let (base, requests) = spawn_stub(connect_routes(true, Some(&report.to_string())));

    let mut cmd = connected_cursor_cli(state.path(), &base, None);
    cmd.env("WENLAN_RULESYNC", "0");
    let output = cmd
        .assert()
        .success()
        .stdout(predicate::str::contains("Your rules are now in Cursor."));

    let requests: Vec<_> = requests
        .try_iter()
        .filter(|(route, _)| route != "GET /api/health")
        .collect();
    assert_eq!(
        requests
            .iter()
            .filter(|(route, _)| route == "POST /api/agents")
            .count(),
        1
    );
    assert_eq!(
        requests
            .iter()
            .filter(|(route, _)| route == "POST /api/rules/setup/sync")
            .count(),
        1
    );
    assert_eq!(
        requests
            .iter()
            .filter(|(route, _)| route == "GET /api/skills/delivery")
            .count(),
        1
    );
    assert_eq!(requests.len(), 4);
    assert!(output.get_output().stderr.is_empty());
}

#[cfg(unix)]
#[test]
fn ux_cli_12_connect_says_when_the_rules_did_not_arrive() {
    let state = tempfile::tempdir().unwrap();
    let report = json!({
        "written":[".cursor/rules/wenlan.mdc"], "blocked":[], "proposals":[], "message":"done"
    });
    let (base, requests) = spawn_stub(connect_routes_with_delivery_state(
        true,
        Some(&report.to_string()),
        "out_of_date",
    ));

    connected_cursor_cli(state.path(), &base, None)
        .assert()
        .success()
        .stdout(
            predicate::str::contains("Your rules are not in Cursor yet")
                .and(predicate::str::contains("`wenlan rules status`")),
        );

    let requests: Vec<_> = requests
        .try_iter()
        .filter(|(route, _)| route != "GET /api/health")
        .collect();
    assert_eq!(
        requests
            .iter()
            .filter(|(route, _)| route == "POST /api/rules/setup/sync")
            .count(),
        1
    );
    assert_eq!(
        requests
            .iter()
            .filter(|(route, _)| route == "GET /api/skills/delivery")
            .count(),
        1
    );
}

#[cfg(unix)]
#[test]
fn ux_cli_12_quiet_connect_syncs_without_output() {
    let state = tempfile::tempdir().unwrap();
    let report = json!({"written":[],"blocked":[],"proposals":[],"message":"done"});
    let (base, requests) = spawn_stub(connect_routes(true, Some(&report.to_string())));
    let mut cmd = connected_cursor_cli(state.path(), &base, None);
    cmd.arg("--quiet");

    let output = cmd.assert().success().get_output().clone();

    let requests: Vec<_> = requests
        .try_iter()
        .filter(|(route, _)| route != "GET /api/health")
        .collect();
    assert_eq!(
        requests
            .iter()
            .filter(|(route, _)| route == "POST /api/rules/setup/sync")
            .count(),
        1
    );
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
}

#[cfg(unix)]
#[test]
fn ux_cli_12_connect_from_an_ai_session_does_not_sync_and_says_who_can() {
    let state = tempfile::tempdir().unwrap();
    let (base, requests) = spawn_stub(connect_routes(true, None));

    connected_cursor_cli(state.path(), &base, Some("codex:fixture"))
        .assert()
        .success()
        .stdout(predicate::str::contains("`wenlan rules sync`"));

    let requests: Vec<_> = requests
        .try_iter()
        .filter(|(route, _)| route != "GET /api/health")
        .collect();
    assert_eq!(
        requests
            .iter()
            .filter(|(route, _)| route == "POST /api/rules/setup/sync")
            .count(),
        0
    );
    assert_eq!(requests.len(), 2);
}

/// An AI tool's own shell counts as an AI session when it gives no name and
/// no session.
#[cfg(unix)]
#[test]
fn ux_cli_12_connect_from_an_ai_tools_shell_does_not_sync() {
    for shell in ["CLAUDECODE", "CODEX_CI", "CURSOR_AGENT", "GEMINI_CLI"] {
        let state = tempfile::tempdir().unwrap();
        let (base, requests) = spawn_stub(connect_routes(true, None));

        connected_cursor_cli(state.path(), &base, None)
            .env(shell, "1")
            .assert()
            .success()
            .stdout(predicate::str::contains("`wenlan rules sync`"));

        assert!(
            requests
                .try_iter()
                .all(|(route, _)| route != "POST /api/rules/setup/sync"),
            "{shell}"
        );
    }
}

#[cfg(unix)]
#[test]
fn ux_cli_12_connect_keeps_the_adopt_note_when_nothing_was_brought_in() {
    let state = tempfile::tempdir().unwrap();
    let (base, requests) = spawn_stub(connect_routes(false, None));

    connected_cursor_cli(state.path(), &base, None)
        .assert()
        .success()
        .stdout(predicate::str::contains("Your rules are not in Cursor yet"));

    let requests: Vec<_> = requests
        .try_iter()
        .filter(|(route, _)| route != "GET /api/health")
        .collect();
    assert_eq!(
        requests
            .iter()
            .filter(|(route, _)| route == "POST /api/rules/setup/sync")
            .count(),
        0
    );
    assert_eq!(requests.len(), 3);
}

#[cfg(unix)]
#[test]
fn ux_cli_12_connect_says_when_this_tools_file_is_blocked() {
    let state = tempfile::tempdir().unwrap();
    let report = json!({
        "written":[], "blocked":["Cursor rules file is read only"], "proposals":[], "message":"blocked"
    });
    let (base, requests) = spawn_stub(connect_routes_with_delivery_state(
        true,
        Some(&report.to_string()),
        "blocked",
    ));

    connected_cursor_cli(state.path(), &base, None)
        .assert()
        .success()
        .stdout(
            predicate::str::contains("Your rules are not in Cursor yet")
                .and(predicate::str::contains("`wenlan rules status`")),
        );

    let requests: Vec<_> = requests
        .try_iter()
        .filter(|(route, _)| route != "GET /api/health")
        .collect();
    assert_eq!(
        requests
            .iter()
            .filter(|(route, _)| route == "POST /api/rules/setup/sync")
            .count(),
        1
    );
}

#[cfg(unix)]
/// A setup run with a stub daemon, a fake home with one rules file and one
/// skill, and no AI tool on PATH. Returns the command, the plan and the home.
fn setup_fixture(
    state: &Path,
    status_adopted: bool,
    plan: &AdoptionPlan,
) -> (Command, std::sync::mpsc::Receiver<(String, String)>) {
    setup_fixture_with(state, status_adopted, plan, &[])
}

#[cfg(unix)]
/// `unmanaged` names the planned tools that the status route reports as not managed.
fn setup_fixture_with(
    state: &Path,
    status_adopted: bool,
    plan: &AdoptionPlan,
    unmanaged: &[&str],
) -> (Command, std::sync::mpsc::Receiver<(String, String)>) {
    setup_fixture_routes(state, status_adopted, plan, unmanaged, vec![])
}

#[cfg(unix)]
/// `extra` are more daemon routes the setup run may ask for.
fn setup_fixture_routes(
    state: &Path,
    status_adopted: bool,
    plan: &AdoptionPlan,
    unmanaged: &[&str],
    extra: Vec<(&'static str, String)>,
) -> (Command, std::sync::mpsc::Receiver<(String, String)>) {
    fs::create_dir_all(state.join("unused-data-root")).unwrap();
    fs::write(state.join("unused-data-root/person.key"), "a".repeat(64)).unwrap();
    let tools: Vec<_> = plan
        .tools
        .iter()
        .map(|tool| {
            let state = if unmanaged.contains(&tool.name.as_str()) {
                "not_managed"
            } else {
                "up_to_date"
            };
            json!({"id":tool.name.to_lowercase(),"name":tool.name,"state":state,"counts":{"rules":tool.rule_files,"skills":tool.skills,"commands":0,"subagents":0,"mcp":0}})
        })
        .collect();
    let status = json!({"enabled":true,"adopted":status_adopted,"can_adopt":true,"can_restore":false,"in_sync":true,"proposals":[],"review_tools":{},"tools":tools});
    let report = json!({"written":[],"blocked":[],"proposals":[],"message":"done"});
    // Every request to the daemon first asks for health.
    let health = json!({"status":"ok","db_initialized":true,"version":"test"}).to_string();
    let mut routes = vec![("GET /api/health", health); 16];
    routes.extend([
        ("GET /api/config", "{}".to_string()),
        ("GET /api/rules/setup/status", status.to_string()),
        ("GET /api/rules/setup/status", status.to_string()),
        (
            "POST /api/rules/setup/adopt/preview",
            serde_json::to_string(plan).unwrap(),
        ),
        ("POST /api/rules/setup/adopt", report.to_string()),
        ("POST /api/rules/setup/sync", report.to_string()),
    ]);
    routes.extend(extra);
    let (base, requests) = spawn_stub(routes);
    let empty_path = state.join("no-tools");
    fs::create_dir_all(&empty_path).unwrap();
    // The only AI tool on PATH, and it does nothing.
    let fake_tool = empty_path.join("claude");
    fs::write(&fake_tool, "#!/bin/sh\nexit 0\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fake_tool, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut cmd = personal_rules_cli(state);
    cmd.env("WENLAN_HOST", base)
        .env("PATH", empty_path)
        .current_dir(state)
        .args(["setup", "--finish"]);
    (cmd, requests)
}

#[cfg(unix)]
fn setup_home(state: &Path) -> AdoptionPlan {
    let home = state.join("ai-tools/home");
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::write(
        home.join(".codex/AGENTS.md"),
        "First fixture rule.\n\nSecond fixture rule.\nThird fixture rule.\n",
    )
    .unwrap();
    let skill = home.join(".codex/skills/example/SKILL.md");
    fs::create_dir_all(skill.parent().unwrap()).unwrap();
    fs::write(
        &skill,
        "---\nname: example\ndescription: Fixture\n---\nBody.\n",
    )
    .unwrap();
    wenlan_core::rulesync_personal::plan_adoption(&home).unwrap()
}

#[cfg(unix)]
fn requested(requests: &std::sync::mpsc::Receiver<(String, String)>) -> Vec<String> {
    requests.try_iter().map(|(path, _)| path).collect()
}

#[cfg(unix)]
#[test]
fn ux_cli_8_setup_turns_sync_on_adopts_and_reports_the_counts() {
    let state = tempfile::tempdir().unwrap();
    let plan = setup_home(state.path());
    let (mut cmd, requests) = setup_fixture(state.path(), false, &plan);
    let output = cmd
        .args(["--format", "table"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(output).unwrap();
    assert!(
        text.contains("Wenlan keeps your 3 rules and 1 skill. An AI tool you add later gets them.\nUndo the sharing: wenlan rules restore\n"),
        "{text}"
    );
    assert!(!text.contains(state.path().to_str().unwrap()), "{text}");
    assert!(state.path().join("unused-data-root/rulesync.on").is_file());
    let seen = requested(&requests);
    for route in [
        "POST /api/rules/setup/adopt/preview",
        "POST /api/rules/setup/adopt",
        "POST /api/rules/setup/sync",
    ] {
        assert!(seen.iter().any(|seen| seen == route), "{route}: {seen:?}");
    }
    assert!(seen.iter().all(|path| !path.contains("/share")), "{seen:?}");
}

#[cfg(unix)]
#[test]
fn setup_report_names_only_tools_that_end_up_managed() {
    let state = tempfile::tempdir().unwrap();
    let mut plan = setup_home(state.path());
    plan.tools.push(wenlan_types::rulesync::AdoptionTool {
        name: "Antigravity".into(),
        rule_files: 1,
        skills: 0,
        other_files: 0,
    });
    let (mut cmd, _requests) = setup_fixture_with(state.path(), false, &plan, &["Antigravity"]);
    let output = cmd
        .args(["--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(output).unwrap();
    assert!(text.contains("\"tools\""), "{text}");
    assert!(!text.contains("Antigravity"), "{text}");
}

#[cfg(unix)]
#[test]
fn setup_in_an_ai_session_adopts_only_the_plan_it_previewed() {
    let state = tempfile::tempdir().unwrap();
    let mut plan = setup_home(state.path());
    plan.plan_id = "0123456789ab".into();
    let (mut cmd, requests) = setup_fixture(state.path(), false, &plan);
    for_agent_session(cmd.args(["--format", "table"]))
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Undo the sharing: wenlan rules restore",
        ));
    let adopt = requests
        .try_iter()
        .find(|(path, _)| path == "POST /api/rules/setup/adopt")
        .expect("setup adopts");
    let request: wenlan_types::rulesync::AdoptRequest = serde_json::from_str(&adopt.1).unwrap();
    assert_eq!(request.confirmed_plan_id.as_deref(), Some("0123456789ab"));
    assert!(requests
        .try_iter()
        .all(|(path, _)| !path.contains("/share")));
}

#[cfg(unix)]
#[test]
fn ux_cli_8_setup_noninteractive_yes_never_requests_share() {
    let state = tempfile::tempdir().unwrap();
    let plan = setup_home(state.path());
    let (mut cmd, requests) = setup_fixture(state.path(), false, &plan);
    cmd.arg("--yes").assert().success();
    let seen = requested(&requests);
    assert!(seen.iter().all(|path| !path.contains("/share")), "{seen:?}");
}

#[cfg(unix)]
#[test]
fn setup_json_carries_the_same_counts() {
    let state = tempfile::tempdir().unwrap();
    let plan = setup_home(state.path());
    let (mut cmd, _requests) = setup_fixture(state.path(), false, &plan);
    let output = cmd.args(["--format", "json"]).assert().success();
    let text = String::from_utf8(output.get_output().stdout.clone()).unwrap();
    let start = text.find("{\n  \"tools\"").expect(&text);
    let value: serde_json::Value = serde_json::Deserializer::from_str(&text[start..])
        .into_iter()
        .next()
        .unwrap()
        .unwrap();
    for field in [
        "tools",
        "rules",
        "skills",
        "following",
        "copied",
        "left_alone",
    ] {
        assert!(value.get(field).is_some(), "{field}: {value}");
    }
    assert_eq!(value["rules"], 3);
}

#[cfg(unix)]
#[test]
fn second_setup_does_not_adopt_again_or_touch_files() {
    let state = tempfile::tempdir().unwrap();
    let plan = setup_home(state.path());
    let rules = state.path().join("ai-tools/home/.codex/AGENTS.md");
    let before = (
        fs::read(&rules).unwrap(),
        fs::metadata(&rules).unwrap().modified().unwrap(),
    );
    let (mut cmd, requests) = setup_fixture(state.path(), true, &plan);
    let output = cmd.assert().success().get_output().stdout.clone();
    assert!(!String::from_utf8(output)
        .unwrap()
        .contains("Undo the sharing"));
    let seen = requested(&requests);
    assert!(seen.iter().all(|path| !path.contains("adopt")), "{seen:?}");
    assert_eq!(
        before,
        (
            fs::read(&rules).unwrap(),
            fs::metadata(&rules).unwrap().modified().unwrap()
        )
    );
}

#[cfg(unix)]
#[test]
fn setup_leaves_a_blocked_plan_alone_and_still_succeeds() {
    let state = tempfile::tempdir().unwrap();
    let mut plan = setup_home(state.path());
    plan.note_codes
        .push(wenlan_types::rulesync::RulesSetupCode::SkillPreviewFailed.into());
    plan.notes.push("preview failed".into());
    let (mut cmd, requests) = setup_fixture(state.path(), false, &plan);
    let output = cmd.assert().success().get_output().stdout.clone();
    let text = String::from_utf8(output).unwrap();
    assert!(
        text.contains("Your tool setup could not be fully set up"),
        "{text}"
    );
    assert!(!text.contains("Undo the sharing"), "{text}");
    let seen = requested(&requests);
    assert!(
        seen.iter()
            .all(|path| path != "POST /api/rules/setup/adopt"),
        "{seen:?}"
    );
}

#[test]
fn personal_rules_dry_run_previews_safe_settings_only_with_the_flag() {
    let state = tempfile::tempdir().unwrap();
    let home = state.path().join("ai-tools/home");
    fs::create_dir_all(home.join(".claude")).unwrap();
    let path = home.join(".claude.json");
    let original = br#"{"mcpServers":{"visible":{"command":"fixture-adopt"},"held":{"command":"fixture-hidden","env":{"MY_LOGIN":"synthetic-only-sentinel"}}}}"#;
    fs::write(&path, original).unwrap();
    for enabled in [false, true] {
        let mut cmd = personal_rules_cli(state.path());
        if enabled {
            cmd.env("WENLAN_RULESYNC", "1");
        }
        let output = cmd
            .args(["rules", "adopt", "--dry-run", "--format", "json"])
            .assert()
            .success();
        let stdout = std::str::from_utf8(&output.get_output().stdout).unwrap();
        let plan: AdoptionPlan = serde_json::from_str(stdout).unwrap();
        assert_eq!(
            plan.files
                .iter()
                .any(|file| file.path == ".claude.json" && file.diff.contains("fixture-adopt")),
            enabled
        );
        assert_eq!(
            plan.kept_in_place,
            if enabled {
                vec![wenlan_types::rulesync::KeptInPlace {
                    tool: "claudecode".into(),
                    count: 1,
                }]
            } else {
                Vec::new()
            }
        );
        assert!(!stdout.contains("synthetic-only-sentinel"));
        assert!(!stdout.contains("fixture-hidden"));
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(!state.path().join("unused-data-root").exists());
    }
}

#[test]
fn personal_rules_dry_run_reads_existing_files_without_daemon_or_data_root() {
    const SKILL: &str = ".agents/skills/only-skill/SKILL.md";
    for files in [
        &[(".claude/CLAUDE.md", "Claude-only rule.\n")][..],
        &[(".codex/AGENTS.md", "Codex-only rule.\n")],
        &[],
        &[(SKILL, "---\nname: only-skill\ndescription: Fixture\n---\n")],
    ] {
        let state = tempfile::tempdir().unwrap();
        let home = state.path().join("ai-tools/home");
        fs::create_dir_all(&home).unwrap();
        let has_skill = files.first().is_some_and(|(path, _)| *path == SKILL);
        if has_skill {
            fs::create_dir(home.join(".codex")).unwrap();
        }
        for (path, body) in files {
            let path = home.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }

        let preview = |format| {
            personal_rules_cli(state.path())
                .env("WENLAN_DEFAULT_SPACE", "Clinic")
                .args(["rules", "adopt", "--dry-run", "--format", format])
                .assert()
                .success()
        };
        let json = preview("json");
        let plan: AdoptionPlan = serde_json::from_slice(&json.get_output().stdout).unwrap();
        assert!(plan.rule_sources.is_empty(), "{plan:?}");
        assert!(plan.new_files.is_empty(), "{plan:?}");
        assert_eq!(
            plan.rule_lines,
            Some(if has_skill { 0 } else { files.len() })
        );
        assert_eq!(plan.skills.len(), usize::from(has_skill));
        for path in plan
            .files
            .iter()
            .map(|file| file.path.as_str())
            .chain(plan.skills.iter().map(|skill| skill.path.as_str()))
        {
            assert!(home.join(path).exists(), "{plan:?}");
        }
        let table = preview("table");
        let table = std::str::from_utf8(&table.get_output().stdout).unwrap();
        assert!(!table.contains("leaves the file in place."), "{table}");
        if has_skill {
            assert!(table.contains(".agents/skills/only-skill"), "{table}");
            assert!(!home.join(".codex/AGENTS.md").exists());
            assert!(!home.join(".agents/AGENTS.md").exists());
        } else {
            assert!(!table.contains(".agents"), "{table}");
            assert!(!home.join(".agents").exists());
        }
        for (path, body) in files {
            assert_eq!(fs::read_to_string(home.join(path)).unwrap(), *body);
        }
        assert!(!state.path().join("unused-data-root").exists());
    }
}

#[test]
fn personal_rules_dry_run_names_the_discovered_source() {
    let state = tempfile::tempdir().unwrap();
    let home = state.path().join("ai-tools/home");
    for (path, text) in [
        (".claude/CLAUDE.md", "@~/notes/team-rules.md\n"),
        ("notes/team-rules.md", "Use the team glossary.\n"),
    ] {
        let path = home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    personal_rules_cli(state.path())
        .args(["rules", "adopt", "--dry-run", "--format", "table"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Wenlan imports ~/notes/team-rules.md once and leaves the file in place.",
        ))
        .stdout(predicate::str::contains(".agents").not());
}

#[test]
fn personal_rules_dry_run_reports_extended_targets_only_with_the_flag() {
    let state = tempfile::tempdir().unwrap();
    let home = state.path().join("ai-tools/home");
    let rules = ".gemini/GEMINI.md";
    fs::create_dir_all(home.join(".gemini")).unwrap();
    fs::write(home.join(rules), "Gemini only.\r\n").unwrap();

    for flag in [None, Some("1")] {
        let mut cmd = personal_rules_cli(state.path());
        if let Some(flag) = flag {
            cmd.env("WENLAN_RULESYNC", flag);
        }
        let output = cmd
            .args(["rules", "adopt", "--dry-run", "--format", "json"])
            .assert()
            .success();
        let plan: AdoptionPlan = serde_json::from_slice(&output.get_output().stdout).unwrap();
        assert_eq!(
            plan.files.iter().any(|file| file.path == rules),
            flag.is_some()
        );
        assert_eq!(
            plan.notes
                .iter()
                .any(|note| note.starts_with("Skipped Antigravity ")),
            flag.is_some()
        );
        if flag.is_some() {
            assert!(plan.notes[0].starts_with("Offline inventory"));
            assert!(plan.token.is_empty());
        }
    }
    assert_eq!(fs::read(home.join(rules)).unwrap(), b"Gemini only.\r\n");
    assert!(!home.join(".gemini/config").exists());
    assert!(!state.path().join("unused-data-root").exists());
}

#[test]
fn ux_skill_18_personal_rules_dry_run_lists_commands_and_agents_only_with_the_flag() {
    let state = tempfile::tempdir().unwrap();
    let home = state.path().join("ai-tools/home");
    let sources = [
        (
            ".claude/commands/check.md",
            "---\ndescription: Check\nallowed-tools: Read\n---\nCheck $ARGUMENTS.\n",
        ),
        (
            ".claude/agents/review.md",
            "---\nname: review\ndescription: Review\nmodel: sonnet\ntools: Read\n---\nReview.\n",
        ),
        (
            ".codex/agents/review.toml",
            "name = \"review\"\ndescription = \"Review\"\ndeveloper_instructions = \"Review.\"\n",
        ),
    ];
    for (path, bytes) in sources {
        let file = home.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }
    fs::write(home.join(".cursorignore"), "project-only\n").unwrap();

    for enabled in [false, true] {
        let mut cmd = personal_rules_cli(state.path());
        if enabled {
            cmd.env("WENLAN_RULESYNC", "1");
        }
        let output = cmd
            .args(["rules", "adopt", "--dry-run", "--format", "json"])
            .assert()
            .success();
        let plan: AdoptionPlan = serde_json::from_slice(&output.get_output().stdout).unwrap();
        for (path, bytes) in sources {
            assert_eq!(
                plan.files.iter().any(|change| change.path == path),
                enabled,
                "{path}"
            );
            assert_eq!(fs::read_to_string(home.join(path)).unwrap(), bytes);
        }
        assert!(!plan
            .files
            .iter()
            .any(|change| change.path == ".cursorignore"));
        assert_eq!(
            plan.notes
                .iter()
                .any(|note| note.contains("Personal ignore: none supported")),
            enabled
        );
    }
    assert!(!state.path().join("unused-data-root").exists());
}

#[test]
fn personal_rules_dry_run_labels_skill_sources() {
    let state = tempfile::tempdir().unwrap();
    let home = state.path().join("ai-tools/home");
    for path in [".agents/skills/locked", ".codex/skills/handmade"] {
        let skill = home.join(path);
        fs::create_dir_all(&skill).unwrap();
        let name = skill.file_name().unwrap().to_str().unwrap();
        fs::write(
            skill.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Fixture skill\n---\nSkill contents\n"),
        )
        .unwrap();
    }
    fs::write(home.join(".agents/.skill-lock.json"), br#"{"skills":{"locked":{
        "sourceType":"github","source":"owner/project","sourceUrl":"https://github.com/owner/project.git",
        "skillPath":"library/locked/SKILL.md"
    }}}"#).unwrap();
    personal_rules_cli(state.path())
        .args(["rules", "adopt", "--dry-run", "--format", "table"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            ".agents/skills/locked — tracked upstream from GitHub owner/project",
        ))
        .stdout(predicate::str::contains(
            ".codex/skills/handmade — plain copy in the personal master",
        ));
    assert!(!state.path().join("unused-data-root").exists());
}

#[test]
fn personal_rules_dry_run_shows_the_rendered_skill() {
    let state = tempfile::tempdir().unwrap();
    let folder = state.path().join("ai-tools/home/.codex/skills/folding");
    fs::create_dir_all(&folder).unwrap();
    let initial = "---\nname: folding\ndescription: A long description with enough words to make the standard formatter wrap it over multiple lines while retaining every word.\n---\n\nBody.\n";
    let path = folder.join("SKILL.md");
    fs::write(&path, initial).unwrap();
    personal_rules_cli(state.path())
        .args(["rules", "adopt", "--dry-run", "--format", "table"])
        .assert()
        .success()
        .stdout(predicate::str::contains("+description: >-\n"))
        .stdout(predicate::str::contains(
            "+  over multiple lines while retaining every word.\n",
        ));
    assert_eq!(fs::read_to_string(path).unwrap(), initial);
    assert!(!state.path().join("unused-data-root").exists());
}

#[test]
fn personal_rules_dry_run_previews_the_generated_codex_header_change() {
    let state = tempfile::tempdir().unwrap();
    let home = state.path().join("ai-tools/home");
    let script = home.join(".agents/scripts/sync-codex-agents.sh");
    let codex = home.join(".codex/AGENTS.md");
    fs::create_dir_all(script.parent().unwrap()).unwrap();
    fs::create_dir_all(codex.parent().unwrap()).unwrap();
    let old = "<!-- Generated by a script. Source: `~/my-rules.md` -->";
    fs::write(home.join("my-rules.md"), "A common rule.\n").unwrap();
    fs::write(&script, "#!/bin/sh\n").unwrap();
    let original = format!("{old}\nKeep my Codex rules.\n");
    fs::write(&codex, &original).unwrap();

    let output = personal_rules_cli(state.path())
        .args(["rules", "adopt", "--dry-run", "--format", "json"])
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&output.get_output().stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.get_output().stderr).into_owned();
    let plan: AdoptionPlan = serde_json::from_str(&stdout)
        .unwrap_or_else(|error| panic!("plan is not JSON ({error}):\n{stdout}\nstderr:\n{stderr}"));
    let paths: Vec<&str> = plan.files.iter().map(|file| file.path.as_str()).collect();
    let context = format!(
        "plan.files paths: {paths:?}\nplan.notes: {:#?}\nfull plan:\n{stdout}\nstderr:\n{stderr}",
        plan.notes
    );
    let diff = &plan
        .files
        .iter()
        .find(|file| file.path == ".codex/AGENTS.md")
        .unwrap_or_else(|| panic!("no .codex/AGENTS.md in the plan\n{context}"))
        .diff;
    assert!(
        diff.lines()
            .any(|line| line.starts_with("+<!-- Managed by Wenlan.")),
        "no managed header added\ndiff:\n{diff:?}\n{context}"
    );
    assert!(
        diff.contains(&format!("-{old}")),
        "legacy header not removed\ndiff:\n{diff:?}\n{context}"
    );
    assert!(
        !diff.contains(&format!("+{old}")),
        "legacy header kept\ndiff:\n{diff:?}\n{context}"
    );
    assert!(
        plan.notes
            .first()
            .is_some_and(|note| note.contains("update the generated header")),
        "header change not announced\n{context}"
    );
    personal_rules_cli(state.path())
        .args(["rules", "adopt", "--dry-run", "--format", "table"])
        .assert()
        .success()
        .stdout(predicate::str::contains("update the generated header"));
    assert_eq!(fs::read_to_string(codex).unwrap(), original);
    assert_eq!(fs::read_to_string(script).unwrap(), "#!/bin/sh\n");
}

#[test]
fn personal_rules_dry_run_leaves_an_oversized_skill_unmanaged() {
    let state = tempfile::tempdir().unwrap();
    let relative = ".codex/skills/video-shotcraft";
    let skill = state.path().join("ai-tools/home").join(relative);
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "An existing skill\n").unwrap();
    let audio = skill.join("audio.mp3");
    let size = 32 * 1024 * 1024;
    // The audio file is within the limit by itself. The whole skill exceeds it.
    fs::File::create(&audio).unwrap().set_len(size).unwrap();

    let output = personal_rules_cli(state.path())
        .args(["rules", "adopt", "--dry-run", "--format", "json"])
        .assert()
        .success();
    let plan: AdoptionPlan = serde_json::from_slice(&output.get_output().stdout).unwrap();
    let item = plan
        .skills
        .iter()
        .find(|item| item.path == relative)
        .unwrap();
    let AdoptionSkillOutcome::Skipped { reason } = &item.outcome else {
        panic!("expected an unmanaged skip, got {:?}", item.outcome);
    };
    assert!(reason.contains("32 MiB total import limit"));
    assert!(reason.contains("audio.mp3"));
    let changes = plan
        .files
        .iter()
        .filter(|file| Path::new(&file.path).starts_with(relative))
        .collect::<Vec<_>>();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, relative);
    assert_eq!((changes[0].added, changes[0].removed), (0, 0));
    assert!(changes[0].diff.contains("Stays where it is, not managed."));
    personal_rules_cli(state.path())
        .args(["rules", "adopt", "--dry-run", "--format", "table"])
        .assert()
        .success()
        .stdout(predicate::str::contains("stays where it is, not managed"));
    assert_eq!(fs::metadata(&audio).unwrap().len(), size);
    assert_eq!(
        fs::read_to_string(skill.join("SKILL.md")).unwrap(),
        "An existing skill\n"
    );
    assert!(!state.path().join("unused-data-root").exists());
}

fn session_rules_read(args: &[&str], sync: bool, named: bool) {
    let state = tempfile::tempdir().unwrap();
    let data = state.path().join("unused-data-root");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("person.key"), "a".repeat(64)).unwrap();
    let mut routes = vec![("GET /api/health", "{}".to_string())];
    if sync {
        routes.push((
            "POST /api/rules/setup/sync",
            json!({"written":[],"blocked":[],"proposals":[],"message":"done"}).to_string(),
        ));
        routes.push(("GET /api/health", "{}".to_string()));
    }
    let (route, payload) = if args.contains(&"review") {
        (
            "GET /api/rules/setup/review?with_also=true",
            serde_json::to_string(&wenlan_types::rulesync::RulesReviewList::default()).unwrap(),
        )
    } else {
        (
            "GET /api/rules/setup/status",
            serde_json::to_string(&wenlan_types::rulesync::RulesSetupStatus::default()).unwrap(),
        )
    };
    routes.push((route, payload));
    let (base, _) = spawn_stub(routes);
    let mut cmd = personal_rules_cli(state.path());
    cmd.env("WENLAN_HOST", base)
        .env("WENLAN_RULESYNC", "1")
        .args(args);
    if named {
        cmd.env("WENLAN_AGENT_NAME", "fixture-agent");
    } else {
        for_agent_session(&mut cmd);
    }
    let assertion = cmd.assert().success();
    if sync {
        assertion.stderr(predicate::str::contains("done"));
    }
}

fn for_agent_session(cmd: &mut Command) -> &mut Command {
    cmd.env("WENLAN_SESSION", "codex:fixture")
}

#[test]
fn rules_status_allowed_in_session() {
    session_rules_read(&["rules", "status"], false, false);
    session_rules_read(&["rules", "status"], false, true);
}
#[test]
fn rules_status_sync_allowed_in_session() {
    session_rules_read(&["rules", "status", "--sync"], true, false);
    session_rules_read(&["rules", "status", "--sync"], true, true);
}
#[test]
fn rules_review_list_allowed_in_session() {
    session_rules_read(&["rules", "review"], false, false);
    session_rules_read(&["rules", "review"], false, true);
}

fn session_rules_refused(args: &[&str]) {
    let state = tempfile::tempdir().unwrap();
    for_agent_session(personal_rules_cli(state.path()).args(args)).assert().failure().stderr(predicate::str::contains("Only you can change your personal tool setup. Run this from your own terminal outside an AI session."));
}
#[test]
fn rules_adopt_in_session_needs_confirmed_plan() {
    let state = tempfile::tempdir().unwrap();
    for_agent_session(personal_rules_cli(state.path()).args(["rules", "adopt"]))
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "after they say yes run `wenlan rules adopt --confirm <plan id>`",
        ));
}
#[test]
fn rules_confirmed_adoption_sends_previewed_plan_in_session() {
    let state = tempfile::tempdir().unwrap();
    let home = state.path().join("ai-tools/home");
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::create_dir_all(state.path().join("unused-data-root")).unwrap();
    fs::write(
        state.path().join("unused-data-root/person.key"),
        "a".repeat(64),
    )
    .unwrap();
    fs::write(home.join(".codex/AGENTS.md"), "Fixture rules.\n").unwrap();
    let plan = wenlan_core::rulesync_personal::plan_adoption(&home).unwrap();
    let (base, requests) = spawn_stub(vec![
        ("GET /api/health", "{}".into()),
        (
            "POST /api/rules/setup/adopt/preview",
            serde_json::to_string(&plan).unwrap(),
        ),
        ("GET /api/health", "{}".into()),
        (
            "POST /api/rules/setup/adopt",
            json!({"written":[],"blocked":[],"proposals":[],"message":"done"}).to_string(),
        ),
    ]);
    for_agent_session(
        personal_rules_cli(state.path())
            .env("WENLAN_HOST", base)
            .env("WENLAN_RULESYNC", "1")
            .args(["rules", "adopt", "--confirm", &plan.plan_id]),
    )
    .assert()
    .success();
    let bodies: Vec<_> = requests.try_iter().collect();
    let body = &bodies
        .iter()
        .find(|(path, _)| path == "POST /api/rules/setup/adopt")
        .unwrap()
        .1;
    let request: wenlan_types::rulesync::AdoptRequest = serde_json::from_str(body).unwrap();
    assert_eq!(
        request.confirmed_plan_id.as_deref(),
        Some(plan.plan_id.as_str())
    );
    assert_eq!(request.token, plan.token);
}

#[test]
fn rules_confirmed_adoption_refuses_changed_plan_in_session() {
    let state = tempfile::tempdir().unwrap();
    let home = state.path().join("ai-tools/home");
    let skill = home.join(".codex/skills/example/SKILL.md");
    fs::create_dir_all(skill.parent().unwrap()).unwrap();
    fs::create_dir_all(state.path().join("unused-data-root")).unwrap();
    fs::write(
        state.path().join("unused-data-root/person.key"),
        "a".repeat(64),
    )
    .unwrap();
    fs::write(
        &skill,
        "---\nname: example\ndescription: Fixture\n---\nOld.\n",
    )
    .unwrap();
    let old = wenlan_core::rulesync_personal::plan_adoption(&home).unwrap();
    let changed = "---\nname: example\ndescription: Fixture\n---\nChanged.\n";
    fs::write(&skill, changed).unwrap();
    let fresh = wenlan_core::rulesync_personal::plan_adoption(&home).unwrap();
    assert_ne!(old.plan_id, fresh.plan_id);
    let (base, requests) = spawn_stub(vec![
        ("GET /api/health", "{}".into()),
        (
            "POST /api/rules/setup/adopt/preview",
            serde_json::to_string(&fresh).unwrap(),
        ),
    ]);
    for_agent_session(
        personal_rules_cli(state.path())
            .env("WENLAN_HOST", base)
            .env("WENLAN_RULESYNC", "1")
            .args(["rules", "adopt", "--confirm", &old.plan_id]),
    )
    .assert()
    .failure()
    .stderr(predicate::str::contains(
        "The setup changed since that preview",
    ));
    assert!(requests
        .try_iter()
        .all(|(path, _)| path != "POST /api/rules/setup/adopt"));
    assert_eq!(fs::read_to_string(skill).unwrap(), changed);
    assert!(!state.path().join("unused-data-root/personal.json").exists());
}

const KEY_NOTICE: &str = "billing keeps its key in Claude Code, so it isn't shared. Put the key in an environment variable and refer to it as ${NAME}; then it's shared to the tools that can read an environment reference.";

/// A stub daemon whose share preview returns `plan`, then accepts a share.
fn share_fixture(state: &Path) -> (Command, std::sync::mpsc::Receiver<(String, String)>) {
    fs::create_dir_all(state.join("ai-tools/home")).unwrap();
    fs::create_dir_all(state.join("unused-data-root")).unwrap();
    fs::write(state.join("unused-data-root/person.key"), "a".repeat(64)).unwrap();
    let plan = json!({
        "plan_id": "0123456789ab",
        "token": "fixture-token",
        "tools": [{"tool": "Codex", "skills": [], "commands": ["hello"], "subagents": [], "mcp_servers": ["docs"]}],
        "stays": [
            {"tool": "Claude Code", "item": "an MCP server in .claude.json", "reason": "its name may contain a key"},
            {"tool": "Claude Code", "item": "MCP server billing", "reason": KEY_NOTICE}
        ],
        "already_there": 2,
        "rules": [
            {"number": 1, "line": "Run the release checklist.", "tools": ["Claude Code"], "kept": false},
            {"number": 2, "line": format!("Review {} for changes.", "規".repeat(60)), "tools": ["Claude Code"], "kept": false},
            {"number": 3, "line": "Keep the draft checklist here.", "tools": ["Claude Code"], "kept": true}
        ],
        "rule_stays": [
            {"tool": "Claude Code", "reason": "This line may hold a credential."},
            {"tool": "Codex", "line": "Use Codex for local work.", "reason": "This line names a tool."}
        ]
    });
    let (base, requests) = spawn_stub(vec![
        ("GET /api/health", "{}".into()),
        ("POST /api/rules/setup/share/preview", plan.to_string()),
        ("GET /api/health", "{}".into()),
        (
            "POST /api/rules/setup/share",
            json!({
                "written": [],
                "blocked": [],
                "proposals": [],
                "message": format!("shared\n{KEY_NOTICE}"),
                "kept_in_place": [
                    {"tool": "Claude Code", "count": 2},
                    {"tool": "Codex CLI", "count": 3}
                ]
            })
            .to_string(),
        ),
    ]);
    let mut cmd = personal_rules_cli(state);
    cmd.env("WENLAN_HOST", base).env("WENLAN_RULESYNC", "1");
    (cmd, requests)
}

fn shared(requests: &std::sync::mpsc::Receiver<(String, String)>) -> Option<String> {
    requests
        .try_iter()
        .find(|(path, _)| path == "POST /api/rules/setup/share")
        .map(|(_, body)| body)
}

#[test]
fn ux_skill_27_rules_share_in_session_without_confirm_only_previews() {
    let state = tempfile::tempdir().unwrap();
    let (mut cmd, requests) = share_fixture(state.path());
    // An AI session reads the plan as JSON.
    for_agent_session(cmd.args(["rules", "share", "--dry-run"]))
        .assert()
        .success()
        .stdout(predicate::str::contains("\"plan_id\": \"0123456789ab\""))
        .stdout(predicate::str::contains("its name may contain a key"))
        .stdout(predicate::str::contains(KEY_NOTICE).count(1));
    assert!(shared(&requests).is_none());

    // The person sees the same plan in words.
    let (mut cmd, requests) = share_fixture(state.path());
    cmd.args(["rules", "share", "--dry-run", "--format", "table"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Share with your other tools"))
        .stdout(predicate::str::contains("Codex: 1 command, 1 MCP server"))
        .stdout(predicate::str::contains("  + command hello").not())
        .stdout(predicate::str::contains("2 items already in every tool"))
        .stdout(predicate::str::contains(
            "1 item stays in its own tool: 1 may hold credentials.",
        ))
        .stdout(predicate::str::contains(KEY_NOTICE).count(1))
        .stdout(predicate::str::contains("Add --details to see every item."))
        .stdout(predicate::str::contains(
            "wenlan rules share --confirm 0123456789ab",
        ));
    assert!(shared(&requests).is_none());

    let (mut cmd, requests) = share_fixture(state.path());
    cmd.args([
        "rules",
        "share",
        "--dry-run",
        "--details",
        "--format",
        "table",
    ])
    .assert()
    .success()
    .stdout(predicate::str::contains("  + command hello"))
    .stdout(predicate::str::contains(KEY_NOTICE).count(1))
    .stdout(predicate::str::contains(
        "Stays in Claude Code: an MCP server in .claude.json: its name may contain a key",
    ));
    assert!(shared(&requests).is_none());

    let (mut cmd, requests) = share_fixture(state.path());
    for_agent_session(cmd.args(["rules", "share"]))
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "after they say yes run `wenlan rules share --confirm <plan id>`",
        ));
    assert!(requests.try_iter().next().is_none());
}

#[test]
fn rules_share_in_session_applies_the_confirmed_plan() {
    let state = tempfile::tempdir().unwrap();
    let (mut cmd, requests) = share_fixture(state.path());
    for_agent_session(cmd.args(["rules", "share", "--confirm", "0123456789ab"]))
        .assert()
        .success();
    let request: wenlan_types::rulesync::ShareRequest =
        serde_json::from_str(&shared(&requests).unwrap()).unwrap();
    assert_eq!(
        request.approval.confirmed_plan_id.as_deref(),
        Some("0123456789ab")
    );
    assert_eq!(request.approval.token, "fixture-token");
    assert_eq!(request.keep_rule, Some(vec![]));
    assert!(serde_json::to_value(request)
        .unwrap()
        .get("include_keys")
        .is_none());

    let (mut cmd, requests) = share_fixture(state.path());
    cmd.args(["rules", "share", "--include-keys"])
        .write_stdin("yes\nyes\n")
        .assert()
        .failure()
        .stderr(predicate::str::contains("--include-keys"));
    assert!(requests.try_iter().next().is_none());
}

#[test]
fn rules_share_short_preview_shows_each_moving_line_at_terminal_width() {
    let state = tempfile::tempdir().unwrap();
    let (mut cmd, requests) = share_fixture(state.path());
    let assertion =
        for_agent_session(cmd.args(["rules", "share", "--dry-run", "--format", "table"]))
            .assert()
            .success();
    let output = std::str::from_utf8(&assertion.get_output().stdout).unwrap();
    let lines: Vec<_> = output.lines().collect();
    assert!(
        lines.contains(&"  1. Run the release checklist."),
        "{output}"
    );
    let long = lines
        .iter()
        .find(|line| line.starts_with("  2. Review "))
        .unwrap();
    assert!(
        long.ends_with('…') && console::measure_text_width(long) <= 100,
        "{long}"
    );
    assert!(
        lines.contains(
            &"2 rule lines stay in their own tools (1 tool-only, 1 with possible credentials)."
        ),
        "{output}"
    );
    assert!(
        !output.contains("Keep the draft checklist here."),
        "{output}"
    );
    assert!(!output.contains("Use Codex for local work."), "{output}");
    assert!(shared(&requests).is_none());
}

#[test]
fn ux_skill_26_rules_share_keep_rule_reaches_preview_and_confirm() {
    let state = tempfile::tempdir().unwrap();
    let (mut cmd, requests) = share_fixture(state.path());
    cmd.args([
        "--session",
        "claude-code:synthetic-rule-share",
        "rules",
        "share",
        "--confirm",
        "0123456789ab",
        "--keep-rule",
        "1,3",
    ])
    .assert()
    .success();
    let requests: Vec<_> = requests.try_iter().collect();
    for endpoint in [
        "POST /api/rules/setup/share/preview",
        "POST /api/rules/setup/share",
    ] {
        let (_, body) = requests.iter().find(|(path, _)| path == endpoint).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(body).unwrap()["keep_rule"],
            json!([1, 3])
        );
    }
}

#[test]
fn rules_share_reports_kept_in_place_counts_once() {
    let state = tempfile::tempdir().unwrap();
    let (mut cmd, requests) = share_fixture(state.path());
    let output = cmd
        .args([
            "--format",
            "table",
            "rules",
            "share",
            "--confirm",
            "0123456789ab",
        ])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        stdout,
        format!("shared\n{KEY_NOTICE}\nKept 5 settings in place in their own tools because they may hold keys or cannot be copied.\n")
    );
    assert!(shared(&requests).is_some());
}

#[test]
fn rules_share_in_session_refuses_a_stale_plan_id() {
    let state = tempfile::tempdir().unwrap();
    let (mut cmd, requests) = share_fixture(state.path());
    for_agent_session(cmd.args(["rules", "share", "--confirm", "ba9876543210"]))
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "Run `wenlan rules share --dry-run` again",
        ));
    assert!(shared(&requests).is_none());
}

#[test]
fn rules_restore_refused_in_session() {
    session_rules_refused(&["rules", "restore"]);
}
#[test]
fn rules_review_answer_refused_in_session() {
    session_rules_refused(&["rules", "review", "card-1", "all-tools"]);
    session_rules_refused(&["rules", "review", "card-1"]);
}
#[test]
fn rules_review_answer_refused_for_a_named_agent() {
    let state = tempfile::tempdir().unwrap();
    for args in [
        &["rules", "review", "card-1"][..],
        &["rules", "review", "card-1", "all-tools"],
    ] {
        personal_rules_cli(state.path())
            .env("WENLAN_AGENT_NAME", "fixture-agent")
            .args(args)
            .assert()
            .failure()
            .stderr(predicate::str::contains("outside an AI session"));
    }
}

#[test]
fn personal_rules_setup_refuses_the_strict_space_pin() {
    let state = tempfile::tempdir().unwrap();
    personal_rules_cli(state.path())
        .env("WENLAN_SPACE", "Clinic")
        .args(["rules", "adopt", "--dry-run"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "WENLAN_SPACE limits this terminal",
        ));
}

#[test]
fn personal_rules_setup_requires_interactive_confirmation() {
    let state = tempfile::tempdir().unwrap();
    for args in [
        &["rules", "adopt"][..],
        &["rules", "share"],
        &["rules", "restore"],
        &["rules", "settings", "local-settings"],
        &["rules", "review", "card-1"],
        &[
            "rules",
            "review",
            "card-1",
            "all-tools",
            "--file",
            "rules.md",
        ],
    ] {
        personal_rules_cli(state.path())
            .args(args)
            .write_stdin("yes\n")
            .assert()
            .failure()
            .stderr(predicate::str::contains("from your own terminal"));
        personal_rules_cli(state.path())
            .args(args)
            .arg("--yes")
            .assert()
            .failure()
            .stderr(predicate::str::contains("unexpected argument '--yes'"));
    }
}

#[test]
fn personal_rule_changes_refuse_piped_or_ai_confirmation() {
    let state = tempfile::tempdir().unwrap();
    for args in [
        &["rules", "shared", "apply", "plan-1"][..],
        &["rules", "tool", "codex", "apply", "plan-1"][..],
        &["rules", "history", "restore", "version-1"][..],
    ] {
        personal_rules_cli(state.path())
            .args(args)
            .write_stdin("yes\n")
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "There is no flag or piped approval",
            ));
        personal_rules_cli(state.path())
            .env("WENLAN_AGENT_NAME", "fixture-agent")
            .args(args)
            .assert()
            .failure()
            .stderr(predicate::str::contains("outside an AI session"));
        let (base, requests) = spawn_stub(vec![(
            "GET /api/health",
            json!({"status":"ok","db_initialized":true,"version":"test"}).to_string(),
        )]);
        for_agent_session(
            personal_rules_cli(state.path())
                .env("WENLAN_HOST", base)
                .args(args),
        )
        .write_stdin("yes\n")
        .assert()
        .failure()
        .stderr(predicate::str::contains("outside an AI session"));
        assert!(requests.try_iter().next().is_none());
    }
    assert!(!state.path().join("unused-data-root").exists());
}

#[test]
fn personal_rules_settings_preview_refuses_non_local_daemon() {
    let state = tempfile::tempdir().unwrap();
    personal_rules_cli(state.path())
        .env("WENLAN_HOST", "http://192.0.2.1:17917")
        .args(["rules", "settings", "local-settings", "--dry-run"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("daemon on this computer"));
    assert!(!state.path().join("unused-data-root").exists());
}

fn saved() -> String {
    json!({
        "status": "saved",
        "rule_id": "rule0123456789abcdef",
        "space_name": "Clinic",
        "page_id": "page_1",
        "page_title": "Rules I saved — Clinic",
        "saved_from": "terminal",
        "message": "Saved for the Space \"Clinic\". Your AI tools are told this rule from now on.",
    })
    .to_string()
}

/// The Spaces the stand-in daemon knows; the CLI asks before every command
/// that works in a Space.
fn spaces() -> (&'static str, String) {
    (
        "GET /api/spaces",
        json!([{
            "id": "space_1", "name": "Clinic", "description": null,
            "suggested": false, "starred": false, "sort_order": 0,
            "memory_count": 0, "entity_count": 0, "created_at": 0.0, "updated_at": 0.0,
        }])
        .to_string(),
    )
}

/// What the command sent, after asking for the Spaces.
fn sent(
    received: &std::sync::mpsc::Receiver<(String, String)>,
) -> Vec<(String, serde_json::Value)> {
    received
        .try_iter()
        .filter(|(route, _)| route != "GET /api/spaces")
        .map(|(route, body)| {
            let body = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
            (route, body)
        })
        .collect()
}

/// UX-CLI-1: `wenlan rules add` sends the daemon the same request on the
/// same route as an AI tool's `add_rule` (its twin test is in
/// `wenlan-mcp/src/rules_tool_tests.rs`). Only the words asked differ, and
/// where the Space travels: here as the connection's Space, like every
/// other command.
#[test]
fn ux_cli_1_rules_add_matches_add_rule() {
    let (base, received) = spawn_stub(vec![spaces(), ("POST /api/skills/rules", saved())]);
    cli(&base)
        .args(["--format", "table", "--space", "Clinic"])
        .args(["rules", "add", "We release on Tuesdays."])
        .assert()
        .success()
        .stdout(format!(
            "Wenlan · rule created\n\"We release on Tuesdays.\" · Space: Clinic\n  \
             Open {base}/#/page/page_1\nSaved for the Space \"Clinic\". Your AI tools are \
             told this rule from now on.\n"
        ));
    assert_eq!(
        sent(&received),
        vec![(
            "POST /api/skills/rules".to_string(),
            json!({
                "text": "We release on Tuesdays.",
                "person_asked": "wenlan rules add \"We release on Tuesdays.\"",
            })
        )]
    );
}

/// UX-SKILL-14: a rule is for every Space only by its own flag, and the
/// flag and a named Space together are refused before anything is sent.
#[test]
fn ux_skill_14_every_space_is_only_ever_explicit() {
    let (base, received) = spawn_stub(vec![spaces(), ("POST /api/skills/rules", saved())]);
    cli(&base)
        .args(["rules", "add", "Answer in plain words.", "--every-space"])
        .assert()
        .success();
    assert_eq!(
        sent(&received),
        vec![(
            "POST /api/skills/rules".to_string(),
            json!({
                "text": "Answer in plain words.",
                "every_space": true,
                "person_asked": "wenlan rules add \"Answer in plain words.\" --every-space",
            })
        )]
    );

    let (base, received) = spawn_stub(vec![spaces(), ("POST /api/skills/rules", saved())]);
    cli(&base)
        .args(["--space", "Clinic"])
        .args(["rules", "add", "Answer in plain words.", "--every-space"])
        .assert()
        .failure();
    assert!(sent(&received).is_empty(), "nothing was sent");
}

/// UX-SKILL-14: `WENLAN_SPACE` limits this terminal to one Space. A rule
/// for every Space is then refused before anything is sent; a rule for that
/// Space goes out under the Space, so the daemon holds it there. Without the
/// limit, a rule for every Space carries no Space at all, whatever Space
/// the folder or the default would give.
#[test]
fn ux_skill_14_every_space_is_refused_under_the_space_lock() {
    let (base, received) = spawn_stub(vec![spaces(), ("POST /api/skills/rules", saved())]);
    cli(&base)
        .env("WENLAN_SPACE", "Clinic")
        .args(["rules", "add", "Answer in plain words.", "--every-space"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "WENLAN_SPACE limits this terminal to the Space 'Clinic'",
        ))
        .stderr(predicate::str::contains("Nothing was saved"));
    assert!(
        received.try_iter().next().is_none(),
        "nothing at all was sent"
    );

    // For its own Space the locked terminal saves, and says which Space.
    let (base, received) = spawn_headers_stub("POST /api/skills/rules", saved());
    cli(&base)
        .env("WENLAN_SPACE", "Clinic")
        .args(["rules", "add", "We release on Tuesdays."])
        .assert()
        .success();
    let headers = received.recv().expect("the save");
    assert!(headers.contains("x-wenlan-space: clinic"), "{headers}");

    // Not locked: every Space carries no Space, even with a default set.
    let (base, received) = spawn_headers_stub("POST /api/skills/rules", saved());
    cli(&base)
        .env("WENLAN_DEFAULT_SPACE", "Clinic")
        .args(["rules", "add", "Answer in plain words.", "--every-space"])
        .assert()
        .success();
    let headers = received.recv().expect("the save");
    assert!(!headers.contains("x-wenlan-space"), "{headers}");
}

/// A stand-in daemon that answers `GET /api/spaces` and one other route,
/// and hands back that other request's headers, lower-cased.
fn spawn_headers_stub(
    route: &'static str,
    payload: String,
) -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind stub");
    let base = format!("http://{}", listener.local_addr().expect("stub address"));
    let (sent, received) = std::sync::mpsc::channel();
    let spaces = spaces().1;
    std::thread::spawn(move || {
        for stream in listener.incoming().take(2).flatten() {
            let mut reader = BufReader::new(stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).expect("request line");
            let (mut headers, mut length) = (String::new(), 0usize);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("header");
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                let line = line.to_lowercase();
                if let Some(value) = line.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
                headers.push_str(&line);
            }
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body).expect("body");
            let is_route = request_line.starts_with(route);
            let payload = if is_route { &payload } else { &spaces };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            if is_route {
                let _ = sent.send(headers);
            }
            reader
                .get_mut()
                .write_all(response.as_bytes())
                .expect("answer");
            if is_route {
                break;
            }
        }
    });
    (base, received)
}

/// UX-SKILL-14: removing is one command with the id `wenlan rules` prints.
#[test]
fn ux_skill_14_rules_remove_asks_the_daemon_to_remove_that_rule() {
    let removed = json!({
        "status": "removed",
        "id": "rule0123456789abcdef",
        "text": "We release on Tuesdays.",
        "page_id": "page_1",
        "page_title": "Rules I saved — Clinic",
        "message": "Removed. Your AI tools are no longer told this rule.",
    })
    .to_string();
    let (base, received) = spawn_stub(vec![
        spaces(),
        (
            "POST /api/skills/rules/rule0123456789abcdef/remove",
            removed,
        ),
    ]);
    cli(&base)
        .args(["--format", "table"])
        .args(["rules", "remove", "rule0123456789abcdef"])
        .assert()
        .success()
        .stdout(
            "Wenlan · rule removed\n\"We release on Tuesdays.\" · from Rules I saved — Clinic\n\
             Removed. Your AI tools are no longer told this rule.\n",
        );
    assert_eq!(
        sent(&received),
        vec![(
            "POST /api/skills/rules/rule0123456789abcdef/remove".to_string(),
            json!({"person_asked": "wenlan rules remove rule0123456789abcdef"})
        )]
    );

    // Something that is not an id never reaches the daemon.
    let (base, received) = spawn_stub(vec![
        spaces(),
        ("POST /api/skills/rules/x/remove", String::new()),
    ]);
    cli(&base)
        .args(["rules", "remove", "../pages"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("not a rule id"));
    assert!(sent(&received).is_empty(), "nothing was sent");
}

/// Plain `wenlan rules` still reads the rules, and a saved rule says where
/// it was saved from and how to take it out (UX-SKILL-14).
#[test]
fn ux_skill_14_plain_rules_lists_a_saved_rule_with_where_it_came_from() {
    let rules = json!({
        "space_id": "space_1",
        "space_name": "Clinic",
        "lines": [{
            "id": "rule0123456789abcdef",
            "kind": "rule",
            "text": "We release on Tuesdays.",
            "source_page_id": "page_1",
            "source_page_title": "Rules I saved — Clinic",
            "source_revision": 2,
            "source_revision_at": 1_794_000_000,
            "source_quote": "We release on Tuesdays.",
            "saved_from": "Codex",
        }, {
            "id": "rule1123456789abcdef",
            "kind": "rule",
            "text": "Answer in plain words.",
            "source_page_id": "page_2",
            "source_page_title": "Rules I saved",
            "source_revision": 1,
            "source_revision_at": 1_794_000_000,
            "source_quote": "Answer in plain words.",
            "general": true,
            "saved_from": "terminal",
        }],
    })
    .to_string();
    let (base, received) = spawn_stub(vec![spaces(), ("GET /api/skills/rules", rules)]);
    cli(&base)
        .args(["--format", "table", "rules"])
        .assert()
        .success()
        .stdout(
            "Working rules for Clinic\n\n\
             - We release on Tuesdays.\n  \
             saved from Codex, kept in \"Rules I saved — Clinic\"\n  \
             to remove it: wenlan rules remove rule0123456789abcdef\n\
             - Answer in plain words.\n  \
             saved from the terminal, kept in \"Rules I saved\", used in every Space\n  \
             to remove it: wenlan rules remove rule1123456789abcdef\n\n\
             These come from your pages. The rules in your AI tools' own files: run `wenlan rules status`.\n",
        )
        .stdout(predicate::str::contains("written by you").not());
    assert_eq!(sent(&received)[0].0, "GET /api/skills/rules");
}

#[cfg(unix)]
#[test]
fn personal_rules_dry_run_names_git_destinations_and_plans_codex_link_replacement() {
    let state = tempfile::tempdir().unwrap();
    let home = state.path().join("ai-tools/home");
    for repo in [".agents", ".claude"] {
        let folder = home.join(repo).join("skills/sample");
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("SKILL.md"),
            "---\nname: sample\ndescription: Fixture skill\n---\n\nInstructions.\n",
        )
        .unwrap();
    }
    for (root, name) in [(".agents", "agents-harness"), (".claude", "claude-config")] {
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(home.join(root))
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "--quiet"]);
        git(&[
            "remote",
            "add",
            "origin",
            &format!("https://github.com/fixture/{name}.git"),
        ]);
    }
    let codex = home.join(".codex/skills");
    fs::create_dir_all(&codex).unwrap();
    std::os::unix::fs::symlink("../../.agents/skills/sample", codex.join("sample")).unwrap();
    personal_rules_cli(state.path())
        .args(["rules", "adopt", "--dry-run", "--format", "table"])
        .assert()
        .success()
        .stdout(predicate::str::contains("leaves the file in place.").not())
        .stdout(predicate::str::contains(
            "~/.agents/skills is inside the Git repository agents-harness. Wenlan will manage 1 skill folder there, and its writes can appear as changes in that repository.",
        ))
        .stdout(predicate::str::contains(
            "~/.claude/skills is inside the Git repository claude-config. Wenlan will manage 1 skill folder there, and its writes can appear as changes in that repository.",
        ))
        .stdout(predicate::str::contains(
            ".codex/skills/sample — plain copy in the personal master",
        ))
        .stdout(predicate::str::contains("symlink -> ../../.agents/skills/sample"));
    assert!(codex.join("sample").is_symlink());
    assert!(!state.path().join("unused-data-root").exists());
}

#[test]
fn rules_named_agent_refuses_person_changes() {
    for args in [
        &["rules", "adopt"][..],
        &["rules", "restore"][..],
        &["rules", "review", "card", "dismiss"][..],
    ] {
        let state = tempfile::tempdir().unwrap();
        personal_rules_cli(state.path())
            .env("WENLAN_AGENT_NAME", "fixture-agent")
            .args(args)
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "Only you can change your personal tool setup",
            ));
    }
}

/// UX-SKILL-37: only the person uses the shared rules again in a tool that
/// keeps its own version; an AI session or a named agent is refused before
/// anything reaches Wenlan, for the preview too.
#[test]
fn ux_skill_37_an_ai_session_cannot_use_the_shared_rules_again() {
    for args in [
        &["rules", "use-shared-again", "codex"][..],
        &["rules", "use-shared-again", "codexcli", "--dry-run"][..],
    ] {
        for (name, value) in [
            ("WENLAN_SESSION", "codex:fixture"),
            ("WENLAN_AGENT_NAME", "fixture-agent"),
        ] {
            let state = tempfile::tempdir().unwrap();
            personal_rules_cli(state.path())
                .env(name, value)
                .args(args)
                .assert()
                .failure()
                .stderr(predicate::str::contains(
                    "Only you can use the shared rules again in a tool that keeps its own version.",
                ))
                // The command to type names the tool, not `<tool>`.
                .stderr(predicate::str::contains(
                    "Run `wenlan rules use-shared-again codex` from your own terminal",
                ));
        }
    }
}

#[test]
fn rules_status_sends_caller_identity() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;
    for (name, value, expected) in [
        (
            "WENLAN_SESSION",
            "codex:fixture",
            "x-wenlan-session: codex:fixture",
        ),
        (
            "WENLAN_AGENT_NAME",
            "fixture-agent",
            "x-agent-name: fixture-agent",
        ),
    ] {
        let state = tempfile::tempdir().unwrap();
        let data = state.path().join("unused-data-root");
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("person.key"), "a".repeat(64)).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let stream = stream.unwrap();
                let mut reader = BufReader::new(stream);
                let mut headers = String::new();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    headers.push_str(&line);
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                }
                let payload = if headers.starts_with("GET /api/rules/setup/status ") {
                    tx.send(headers.to_lowercase()).unwrap();
                    serde_json::to_string(&wenlan_types::rulesync::RulesSetupStatus::default())
                        .unwrap()
                } else {
                    "{}".to_string()
                };
                write!(reader.get_mut(), "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", payload.len(), payload).unwrap();
            }
        });
        personal_rules_cli(state.path())
            .env("WENLAN_HOST", address)
            .env("WENLAN_RULESYNC", "1")
            .env(name, value)
            .args(["rules", "status"])
            .assert()
            .success();
        let headers = rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
        assert!(headers.contains(expected), "missing {expected}: {headers}");
    }
}

/// UX-SKILL-39: a rules plan that skips a tool says the same sentence as the
/// app and AI tools (the other tools get the change), then the tool's reason
/// and step, and names the affected tools as a person knows them.
#[test]
fn ux_skill_39_a_plan_preview_says_the_other_tools_get_the_change() {
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("shared.md");
    fs::write(&file, "- Keep pull requests small.\n").unwrap();
    let plan = json!({
        "id": "plan0123456789abcdef",
        "expires_at": 0,
        "proposer": null,
        "changes": [{
            "layer": {"kind": "shared"},
            "before": "",
            "after": "- Keep pull requests small.\n",
            "diff": "+- Keep pull requests small.\n",
            "affected_tools": ["antigravity-ide", "copilotcli", "cursor"],
        }],
        "blocked_tools": [],
        "skipped_tools": [{
            "tool": "codexcli",
            "reason": "This rules file was edited outside Wenlan. Answer it with `wenlan rules review`.",
            "reason_code": null,
        }],
        "unmanaged_tools": [],
    })
    .to_string();
    let (base, _received) = spawn_stub(vec![(
        "POST /api/rules/personal/propose?with_also=true",
        plan,
    )]);
    let output = cli(&base)
        .args(["rules", "shared", "propose", "--edit"])
        .arg(format!("shared={}", file.display()))
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let shown = String::from_utf8(output).unwrap();
    assert!(
        shown.contains("Affected tools: Antigravity, GitHub Copilot CLI, Cursor\n"),
        "{shown}"
    );
    assert!(
        shown.contains(
            "Codex is not changed by this: it has something to review. Your other tools get the change.\n  \
             Codex: This rules file was edited outside Wenlan. Answer it with `wenlan rules review`.\n"
        ),
        "{shown}"
    );
    assert!(!shown.contains("antigravity-ide"), "{shown}");
}

/// UX-SKILL-39: `wenlan rules add` and `wenlan rules remove` print the
/// daemon's sentence, reason and step for a tool held for review, above the
/// tools the change reached.
#[test]
fn ux_skill_39_rules_add_and_remove_say_why_a_tool_was_left_out() {
    let skipped = "Codex is not changed by this: it has something to review. Your other tools get the change. \
                   Codex: This rules file was edited outside Wenlan. Answer it with `wenlan rules review`.";
    let sent_to = json!([
        {"tool": "Codex", "needs_review": true},
        {"tool": "Cursor", "needs_review": false},
    ]);
    let added = json!({
        "status": "saved",
        "rule_id": "rule0123456789abcdef",
        "space_name": "Clinic",
        "page_id": "page_1",
        "page_title": "Rules I saved — Clinic",
        "saved_from": "terminal",
        "message": format!("Saved for the Space \"Clinic\". {skipped}"),
        "sent_to": sent_to,
    })
    .to_string();
    let (base, _received) = spawn_stub(vec![spaces(), ("POST /api/skills/rules", added)]);
    let output = cli(&base)
        .args(["--format", "table", "--space", "Clinic"])
        .args(["rules", "add", "Name each branch after its task."])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let shown = String::from_utf8(output).unwrap();
    assert!(shown.contains(skipped), "{shown}");
    assert!(shown.contains("Codex needs review"), "{shown}");

    let removed = json!({
        "status": "removed",
        "id": "rule0123456789abcdef",
        "page_id": "page_1",
        "page_title": "Rules I saved — Clinic",
        "message": format!("Removed. It was taken off the page \"Rules I saved — Clinic\", whose history keeps it. {skipped}"),
        "sent_to": sent_to,
    })
    .to_string();
    let (base, _received) = spawn_stub(vec![
        spaces(),
        (
            "POST /api/skills/rules/rule0123456789abcdef/remove",
            removed,
        ),
    ]);
    let output = cli(&base)
        .args(["--format", "table"])
        .args(["rules", "remove", "rule0123456789abcdef"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let shown = String::from_utf8(output).unwrap();
    assert!(shown.contains(skipped), "{shown}");
    assert!(shown.contains("Codex needs review"), "{shown}");
}

#[cfg(unix)]
#[test]
fn ux_cli_12_connect_reports_only_this_tools_delivery_row() {
    // The sync report names a block on another tool every time: it must
    // never be reported as Cursor's.
    for (state_name, expected) in [
        ("delivered", Some("Your rules are now in Cursor.")),
        (
            "covered_by_another_file",
            Some("Your rules are now in Cursor."),
        ),
        ("blocked", Some("Your rules are not in Cursor yet")),
        ("out_of_date", Some("Your rules are not in Cursor yet")),
        ("over_limit", Some("Your rules are not in Cursor yet")),
        ("folder_missing", Some("Your rules are not in Cursor yet")),
        ("no_rules", None),
        ("on_request", None),
    ] {
        let state = tempfile::tempdir().unwrap();
        let report = json!({
            "written":[], "blocked":["Harbor rules file is read only"], "proposals":[], "message":"done"
        });
        let (base, requests) = spawn_stub(connect_routes_with_delivery_state(
            true,
            Some(&report.to_string()),
            state_name,
        ));
        let output = connected_cursor_cli(state.path(), &base, None)
            .output()
            .unwrap();
        assert!(output.status.success(), "{state_name}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        match expected {
            Some(expected) => assert!(stdout.contains(expected), "{state_name}: {stdout}"),
            None => assert!(!stdout.contains("rules"), "{state_name}: {stdout}"),
        }
        assert!(output.stderr.is_empty(), "{state_name}");
        assert_eq!(
            requests
                .try_iter()
                .filter(|(route, _)| route == "GET /api/skills/delivery")
                .count(),
            1,
            "{state_name}"
        );
    }
}

#[cfg(unix)]
#[test]
fn ux_cli_12_connecting_a_tool_that_gets_no_rule_file_says_nothing_about_rules() {
    let state = tempfile::tempdir().unwrap();
    let report = json!({"written":[], "blocked":[], "proposals":[], "message":"done"});
    let (base, requests) = spawn_stub(connect_routes(true, Some(&report.to_string())));

    let output = connected_tool_cli(state.path(), &base, None, "vscode")
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(!stdout.contains("rules"), "{stdout}");
    let rules_calls: Vec<_> = requests
        .try_iter()
        .filter(|(route, _)| route.contains("/api/rules/") || route.contains("/api/skills/"))
        .collect();
    assert!(rules_calls.is_empty(), "{rules_calls:?}");
}

#[cfg(unix)]
#[test]
fn ux_cli_12_quiet_connect_says_one_line_on_stderr_when_the_rules_did_not_arrive() {
    let state = tempfile::tempdir().unwrap();
    let report = json!({"written":[], "blocked":[], "proposals":[], "message":"done"});
    let not_yet = "wenlan: your rules are not in Cursor yet. Run `wenlan rules status`.\n";
    // This tool's file is blocked.
    let (base, _) = spawn_stub(connect_routes_with_delivery_state(
        true,
        Some(&report.to_string()),
        "blocked",
    ));
    let output = connected_cursor_cli(state.path(), &base, None)
        .arg("--quiet")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    assert_eq!(String::from_utf8(output.stderr).unwrap(), not_yet);

    // The sync call itself fails: the stub has no answer for it.
    let state = tempfile::tempdir().unwrap();
    let (base, _) = spawn_stub(connect_routes(true, None));
    let output = connected_cursor_cli(state.path(), &base, None)
        .arg("--quiet")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    assert_eq!(String::from_utf8(output.stderr).unwrap(), not_yet);
}

#[test]
fn ux_cli_11_piped_and_ai_review_lists_keep_long_items_whole() {
    use wenlan_types::rulesync::{
        PullbackAction, PullbackCard, PullbackKind, RulesReviewContent, RulesReviewItem,
        RulesReviewList,
    };
    for ai in [false, true] {
        let state = tempfile::tempdir().unwrap();
        let data = state.path().join("unused-data-root");
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("person.key"), "a".repeat(64)).unwrap();
        let reason = "A long rule ".repeat(50);
        let review = RulesReviewList {
            items: vec![RulesReviewItem {
                id: "item1".into(),
                answers: vec![PullbackAction::ToolOnly],
                content: RulesReviewContent::ToolEdit {
                    card: PullbackCard {
                        id: "item1".into(),
                        files: vec![],
                        diff: (0..60).map(|i| format!("line {i}\n")).collect(),
                        reason: reason.clone(),
                        reason_code: None,
                        diff_codes: vec![],
                        kind: PullbackKind::Conflict,
                        leaves_shared: vec![],
                        empties_shared: vec![],
                        changes_own_lines: vec![],
                        only_in_its_tool: vec![],
                        removed: vec![],
                    },
                },
            }],
            ..RulesReviewList::default()
        };
        let (base, _) = spawn_stub(vec![
            ("GET /api/health", "{}".into()),
            (
                "GET /api/rules/setup/review?with_also=true",
                serde_json::to_string(&review).unwrap(),
            ),
        ]);
        let mut cmd = personal_rules_cli(state.path());
        cmd.env("WENLAN_HOST", base)
            .env("WENLAN_RULESYNC", "1")
            // Piped output is JSON unless asked; ask for the text a person reads.
            .args(["--format", "table", "rules", "review"]);
        if ai {
            cmd.env("WENLAN_SESSION", "codex:fixture");
        }
        cmd.assert()
            .success()
            .stdout(predicate::str::contains(reason.trim_end()))
            .stdout(predicate::str::contains("line 59"))
            .stdout(predicate::str::contains("more line").not());
    }
}

#[test]
fn ux_cli_11_one_item_view_is_for_the_persons_own_terminal() {
    use wenlan_types::rulesync::{
        PullbackAction, PullbackCard, PullbackKind, RulesReviewContent, RulesReviewItem,
        RulesReviewList,
    };
    for (ai, refusal) in [
        (false, "Run this command from your own terminal"),
        (
            true,
            "Run this from your own terminal outside an AI session",
        ),
    ] {
        let state = tempfile::tempdir().unwrap();
        let data = state.path().join("unused-data-root");
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("person.key"), "a".repeat(64)).unwrap();
        let review = RulesReviewList {
            items: vec![RulesReviewItem {
                id: "item1".into(),
                answers: vec![PullbackAction::ToolOnly],
                content: RulesReviewContent::ToolEdit {
                    card: PullbackCard {
                        id: "item1".into(),
                        files: vec![],
                        diff: "- old\n".into(),
                        reason: "Removed".into(),
                        reason_code: None,
                        diff_codes: vec![],
                        kind: PullbackKind::Conflict,
                        leaves_shared: vec![],
                        empties_shared: vec![],
                        changes_own_lines: vec![],
                        only_in_its_tool: vec![],
                        removed: vec![],
                    },
                },
            }],
            ..RulesReviewList::default()
        };
        let (base, _) = spawn_stub(vec![
            ("GET /api/health", "{}".into()),
            (
                "GET /api/rules/setup/review?with_also=true",
                serde_json::to_string(&review).unwrap(),
            ),
        ]);
        let mut cmd = personal_rules_cli(state.path());
        cmd.env("WENLAN_HOST", base)
            .env("WENLAN_RULESYNC", "1")
            .args(["rules", "review", "item1"]);
        if ai {
            cmd.env("WENLAN_SESSION", "codex:fixture");
        }
        cmd.assert()
            .failure()
            .stdout(predicate::str::is_empty())
            .stderr(predicate::str::contains(refusal));
    }
}

/// Setup's "N items need review" is the list `wenlan rules review` shows, which
/// holds a skill update and a settings change, not only the edits in the share
/// report. Needs a terminal: setup shares only for a person at one.
#[cfg(target_os = "linux")]
#[test]
fn setup_share_review_count_is_what_rules_review_lists() {
    use wenlan_types::rulesync::{
        AdoptedSkillUpdate, RulesReviewContent, RulesReviewItem, RulesReviewList,
        SkillUpdateStatus, SkillUpstream,
    };
    let state = tempfile::tempdir().unwrap();
    let plan = setup_home(state.path());
    let review = RulesReviewList {
        items: vec![
            RulesReviewItem {
                id: "update1".into(),
                answers: vec![],
                content: RulesReviewContent::SkillUpdate {
                    update: AdoptedSkillUpdate {
                        name: "example".into(),
                        upstream: SkillUpstream::GitHub {
                            repository: "acme/skills".into(),
                            directory: String::new(),
                            revision: None,
                            checkout: None,
                        },
                        status: SkillUpdateStatus::Current,
                    },
                    can_update: false,
                },
            },
            RulesReviewItem {
                id: "update2".into(),
                answers: vec![],
                content: RulesReviewContent::SkillUpdate {
                    update: AdoptedSkillUpdate {
                        name: "other".into(),
                        upstream: SkillUpstream::GitHub {
                            repository: "acme/other".into(),
                            directory: String::new(),
                            revision: None,
                            checkout: None,
                        },
                        status: SkillUpdateStatus::Current,
                    },
                    can_update: false,
                },
            },
        ],
        ..RulesReviewList::default()
    };
    let waiting = review.items.len();
    let share_plan = json!({
        "plan_id": "0123456789ab", "token": "t",
        "tools": [{"tool": "Codex", "skills": [], "commands": ["hello"], "subagents": [], "mcp_servers": []}],
        "stays": [], "already_there": 0,
        "rules": [], "rule_stays": []
    });
    // The share report has no edit of its own: the old count would say 0.
    let applied = json!({"written": [], "blocked": [], "proposals": [], "message": "shared"});
    let health = json!({"status":"ok","db_initialized":true,"version":"test"}).to_string();
    let mut extra = vec![("GET /api/health", health); 6];
    extra.extend([
        (
            "POST /api/rules/setup/share/preview",
            share_plan.to_string(),
        ),
        ("POST /api/rules/setup/share", applied.to_string()),
        (
            "GET /api/rules/setup/review?with_also=true",
            serde_json::to_string(&review).unwrap(),
        ),
    ]);
    let (cmd, _requests) = setup_fixture_routes(state.path(), true, &plan, &[], extra);
    // Enter to the folder question: sharing asks nothing.
    let text = typed_in_a_terminal(&cmd, state.path(), "\n");
    assert!(
        text.contains(&format!(
            "{waiting} items need review. Run `wenlan rules review`."
        )),
        "{text}"
    );
}

/// What a command prints in a terminal of its own, with `typed` as the
/// person's answers: a command that asks the person refuses a pipe.
#[cfg(target_os = "linux")]
fn typed_in_a_terminal(cmd: &Command, dir: &Path, typed: &str) -> String {
    use std::io::Write;
    use std::process::Stdio;
    let quote = |text: &std::ffi::OsStr| format!("'{}'", text.to_string_lossy());
    let mut line = String::from("env ");
    for (key, _) in cmd.get_envs().filter(|(_, value)| value.is_none()) {
        line.push_str(&format!("-u {} ", key.to_string_lossy()));
    }
    for (key, value) in cmd.get_envs() {
        if let Some(value) = value {
            line.push_str(&format!("{}={} ", key.to_string_lossy(), quote(value)));
        }
    }
    line.push_str(&quote(cmd.get_program()));
    for arg in cmd.get_args() {
        line.push(' ');
        line.push_str(&quote(arg));
    }
    let mut child = std::process::Command::new("script")
        .args(["-qec", &line, "/dev/null"])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(typed.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// UX-CLI-11: no to a rule change an AI tool suggested turns it down, the same
/// way No does on the Rules page. Enter leaves it waiting.
#[cfg(target_os = "linux")]
#[test]
fn ux_cli_11_no_in_the_terminal_sends_the_refusal() {
    use wenlan_types::rulesync::RulesReviewList;
    for (typed, said, refused) in [
        ("no\n", "Turned down. Your rules are unchanged.", 1),
        ("\n", "Nothing was changed.", 0),
    ] {
        let state = tempfile::tempdir().unwrap();
        let data = state.path().join("unused-data-root");
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("person.key"), "a".repeat(64)).unwrap();
        let mut review = serde_json::to_value(RulesReviewList::default()).unwrap();
        review["items"] = json!([{
            "id": "plan123", "answers": [], "kind": "personal_plan",
            "plan": {
                "id": "plan123", "expires_at": 0, "proposer": "codex", "blocked_tools": [],
                "changes": [{
                    "layer": {"kind": "shared"}, "before": "", "after": "Be brief.\n",
                    "diff": "+ Be brief.\n", "affected_tools": ["codexcli"],
                }],
            },
        }]);
        let (base, received) = spawn_stub(vec![
            (
                "GET /api/rules/setup/review?with_also=true",
                review.to_string(),
            ),
            ("POST /api/rules/personal/merge-pages", "null".into()),
        ]);
        let mut cmd = personal_rules_cli(state.path());
        cmd.env("WENLAN_HOST", base)
            .env("WENLAN_RULESYNC", "1")
            .args(["rules", "review", "plan123"]);
        let text = typed_in_a_terminal(&cmd, state.path(), typed);
        assert!(text.contains("no to turn it down"), "{text}");
        assert!(text.contains(said), "{text}");
        let answers: Vec<_> = sent(&received)
            .into_iter()
            .filter(|(route, _)| route.starts_with("POST "))
            .collect();
        assert_eq!(answers.len(), refused, "{answers:?}");
        for (route, body) in answers {
            assert_eq!(route, "POST /api/rules/personal/merge-pages");
            assert_eq!(body["plan_id"], "plan123");
        }
    }
}

/// UX-SKILL-50: the reply to an AI tool's save prints `wenlan rules review
/// <id> undo`. Typed as printed, it asks the person and undoes the save.
#[cfg(target_os = "linux")]
#[test]
fn ux_skill_50_the_printed_undo_command_undoes_an_ai_tools_save() {
    use wenlan_types::rulesync::{RulesReviewList, ToolChangeSentLine};
    let state = tempfile::tempdir().unwrap();
    let data = state.path().join("unused-data-root");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("person.key"), "a".repeat(64)).unwrap();
    let id = "sent:skill:save:standup";
    let review = RulesReviewList {
        sent: vec![ToolChangeSentLine {
            id: id.into(),
            undo_code: None,
            name: "standup".into(),
            tool: String::new(),
            tools: vec!["Codex".into(), "Cursor".into()],
            from_ai_tool: true,
            from_library: false,
            added: false,
            answer: None,
            changes: None,
            all_changes: Vec::new(),
            earlier: false,
            other_files: Vec::new(),
            left_out: None,
            at: 0,
        }],
        ..RulesReviewList::default()
    };
    let health = json!({"status":"ok","db_initialized":true,"version":"test"}).to_string();
    let mut routes = vec![("GET /api/health", health); 4];
    routes.extend([
        (
            "GET /api/rules/setup/review?with_also=true",
            serde_json::to_string(&review).unwrap(),
        ),
        (
            "POST /api/rules/setup/review/undo-update",
            json!({"name": "standup", "to": "", "tools": ["Codex", "Cursor"]}).to_string(),
        ),
    ]);
    let (base, received) = spawn_stub(routes);
    let mut cmd = personal_rules_cli(state.path());
    cmd.env("WENLAN_HOST", base)
        .env("WENLAN_RULESYNC", "1")
        .args(["rules", "review", id, "undo"]);
    let text = typed_in_a_terminal(&cmd, state.path(), "yes\n");
    assert!(
        text.contains("Put standup back to the text from before an AI tool changed it"),
        "{text}"
    );
    assert!(
        text.contains("standup is back to the earlier text in Codex and Cursor."),
        "{text}"
    );
    let undone: Vec<_> = sent(&received)
        .into_iter()
        .filter(|(route, _)| route == "POST /api/rules/setup/review/undo-update")
        .collect();
    assert_eq!(undone.len(), 1, "{text}");
    assert_eq!(undone[0].1["id"], id);
}

/// Plain `wenlan setup` is the same run: a model or a key has its own flag and is
/// never asked for in a menu.
#[test]
fn ux_cli_6_plain_setup_shows_no_menu() {
    let state = tempfile::tempdir().unwrap();
    let mut cmd = personal_rules_cli(state.path());
    let output = cmd.args(["setup", "--config-only"]).assert().success();
    let text = String::from_utf8(output.get_output().stdout.clone()).unwrap();
    assert!(
        text.starts_with("Wenlan is set up for local memory."),
        "{text}"
    );
    assert!(!text.contains("Choose") && !text.contains('?'), "{text}");
}

/// A person at a terminal answers a folder and Codex's hooks, each with Enter,
/// before anything is reported (UX-CLI-6).
#[cfg(target_os = "linux")]
#[test]
fn ux_cli_6_setup_in_a_terminal_asks_two_things_and_says_what_you_got() {
    let state = tempfile::tempdir().unwrap();
    let plan = setup_home(state.path());
    let nothing = json!({"plan_id": "", "token": "t"});
    let extra = vec![
        ("GET /api/agents", "[]".to_string()),
        ("GET /api/sources", "[]".to_string()),
        ("POST /api/rules/setup/share/preview", nothing.to_string()),
    ];
    let (finish, _requests) = setup_fixture_routes(state.path(), false, &plan, &[], extra);
    // Plain `wenlan setup`, as a person types it, not the installer's `--finish`.
    let mut cmd = Command::new(finish.get_program());
    for (key, value) in finish.get_envs() {
        if let Some(value) = value {
            cmd.env(key, value);
        }
    }
    common::outside_ai_tools(&mut cmd);
    cmd.arg("setup");
    let tools = state.path().join("no-tools");
    fs::copy(tools.join("claude"), tools.join("codex")).unwrap();
    let text = typed_in_a_terminal(&cmd, state.path(), "\n\n").replace('\r', "");
    let said: Vec<_> = text.lines().filter(|line| !line.is_empty()).collect();
    let after = said
        .iter()
        .position(|line| line.starts_with("Connected: "))
        .unwrap_or_else(|| panic!("{text}"));
    let asked = said[..after].join(" ");
    assert_eq!(asked.matches('?').count(), 2, "{text}");
    assert!(asked.starts_with("Bring a folder"), "{text}");
    assert!(
        asked.contains("Bring a folder of notes or docs in?"),
        "{text}"
    );
    assert!(
        asked.contains("Codex: add 3 Wenlan hooks (session start, each prompt, stop)."),
        "{text}"
    );
    assert!(
        asked.contains("Add Wenlan's hooks to Codex? [Y/n]:"),
        "{text}"
    );
    assert_eq!(
        said[after..],
        [
            "Connected: Claude Code, Codex.",
            "Wenlan keeps your 3 rules and 1 skill. An AI tool you add later gets them.",
            "Undo the sharing: wenlan rules restore",
            "Restart Claude Code and Codex to finish.",
            "In Codex, type /hooks once and trust Wenlan.",
            "See it: wenlan open",
        ],
        "{text}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn ux_cli_8_setup_shares_without_asking_unless_there_are_hooks() {
    // An AI tool that opened this terminal can't answer, so it shares nothing.
    for (hooks, ai_tool) in [
        (vec![], ""),
        (vec!["Stop: say done"], ""),
        (vec![], "1"),
        (vec!["Stop: say done"], "1"),
    ] {
        let state = tempfile::tempdir().unwrap();
        let plan = setup_home(state.path());
        let share = json!({
            "plan_id": "0123456789ab", "token": "t",
            "tools": [{"tool": "Codex", "commands": ["hello"], "hooks": hooks}],
        });
        let applied = json!({"written": [], "blocked": [], "proposals": [], "message": "shared"});
        let extra = vec![
            ("GET /api/sources", "[]".to_string()),
            ("POST /api/rules/setup/share/preview", share.to_string()),
            ("POST /api/rules/setup/share", applied.to_string()),
        ];
        let (mut cmd, requests) = setup_fixture_routes(state.path(), true, &plan, &[], extra);
        cmd.env("CLAUDECODE", ai_tool);
        let typed = if ai_tool.is_empty() { "\nn\n" } else { "\ny\n" };
        let text = typed_in_a_terminal(&cmd, state.path(), typed);
        let asked = text.contains("Type y to go on");
        let shared = requested(&requests)
            .iter()
            .any(|route| route == "POST /api/rules/setup/share");
        assert_eq!(asked, !hooks.is_empty() && ai_tool.is_empty(), "{text}");
        assert_eq!(shared, hooks.is_empty() && ai_tool.is_empty(), "{text}");
        assert_eq!(
            text.contains("Codex has 1 of your commands."),
            shared,
            "{text}"
        );
    }
}
