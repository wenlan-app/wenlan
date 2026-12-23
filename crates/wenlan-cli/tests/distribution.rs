// SPDX-License-Identifier: Apache-2.0
//! Distribution and packaging contract tests for Wenlan's user-facing setup paths.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("wenlan-cli is nested under crates/")
        .to_path_buf()
}

fn read_json(relative: &str) -> Value {
    let path = repo_root().join(relative);
    let raw =
        fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
    serde_json::from_str(&raw).unwrap_or_else(|err| panic!("parse {}: {err}", path.display()))
}

fn assert_file(relative: &str) {
    let path = repo_root().join(relative);
    assert!(path.is_file(), "missing file: {}", path.display());
}

fn json_string<'a>(value: &'a Value, key: &str) -> &'a str {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("missing string field `{key}` in {value}"))
}

#[test]
fn plugin_distribution_contains_required_files() {
    for path in [
        "plugin/.claude-plugin/plugin.json",
        "plugin/README.md",
        "plugin/.mcp.json",
        "plugin/scripts/wenlan-mcp-runner.sh",
        "plugin/hooks/hooks.json",
        "plugin/hooks/check-daemon.sh",
        "plugin/hooks/session-context.sh",
        "plugin/hooks/brief-context.sh",
        "plugin/hooks/handoff-reminder.sh",
        "plugin/hooks/stop-check.sh",
        "plugin/hooks/prompt-context.sh",
        "plugin/skills/brief/SKILL.md",
        "plugin/skills/capture/SKILL.md",
        "plugin/skills/handoff/SKILL.md",
        "plugin/skills/setup/SKILL.md",
        "plugin/skills/steep/SKILL.md",
        "plugin/skills/steep/references/new-material.md",
        "plugin/skills/steep/references/refresh-pages.md",
        "plugin/skills/steep/references/reshape-knowledge.md",
        "plugin/skills/steep/references/rebuild-pages.md",
    ] {
        assert_file(path);
    }
}

#[test]
fn ux_hand_2_stop_reminder_is_wired_to_its_behavioral_test() {
    let hooks = read_json("plugin/hooks/hooks.json");
    let stop = &hooks["hooks"]["Stop"][0]["hooks"];
    assert!(
        stop.as_array()
            .is_some_and(|entries| entries.iter().any(|entry| {
                entry["command"].as_str().is_some_and(|command| {
                    command
                        .trim_end_matches('"')
                        .ends_with("/handoff-reminder.sh")
                })
            })),
        "the 80% reminder must run at end-of-turn through Stop"
    );
    let reminder =
        fs::read_to_string(repo_root().join("plugin/hooks/handoff-reminder.sh")).unwrap();
    assert!(reminder.contains("used < 80"));
    assert!(reminder.contains("O_EXCL"));
    assert_file("plugin/hooks/test-handoff-reminder.sh");
    assert_file("plugin-codex/hooks/handoff-reminder.sh");
}

#[test]
fn ux_hand_5_session_start_brief_is_wired_to_its_behavioral_test() {
    let hooks = read_json("plugin/hooks/hooks.json").to_string();
    assert!(hooks.contains("brief-context.sh"));
    let brief = fs::read_to_string(repo_root().join("plugin/hooks/brief-context.sh")).unwrap();
    assert!(brief.contains("/api/brief"));
    assert!(brief.contains("out[:8000]"));
    assert_file("plugin/hooks/test-brief-context.sh");
    assert_file("plugin-codex/hooks/brief-context.sh");
}

#[test]
fn plugin_manifest_and_mcp_launcher_stay_in_sync() {
    let plugin = read_json("plugin/.claude-plugin/plugin.json");
    assert_eq!(json_string(&plugin, "name"), "wenlan");
    assert_eq!(json_string(&plugin, "license"), "Apache-2.0");
    assert_eq!(json_string(&plugin, "displayName"), "Wenlan");
    // `category` lives in marketplace.json; in plugin.json the Claude CLI
    // validator warns, and the directory portal needs a clean validate.
    assert!(
        plugin.get("category").is_none(),
        "plugin.json must not carry `category`"
    );
    // The Claude directory refuses to install a plugin whose folder has a
    // top-level `bin/` directory. In `.claude-plugin/` it accepts plugin.json
    // and the listing icon it asks for (`icon.svg`, square, >= 128px); a
    // README or anything else there fails validation.
    assert!(!repo_root().join("plugin").join("bin").exists());
    let mut manifest_dir_entries = fs::read_dir(repo_root().join("plugin/.claude-plugin"))
        .expect("read plugin/.claude-plugin")
        .map(|entry| entry.expect("dir entry").file_name())
        .collect::<Vec<_>>();
    manifest_dir_entries.sort();
    assert_eq!(manifest_dir_entries, ["icon.svg", "plugin.json"]);

    let keywords = plugin["keywords"].as_array().expect("keywords array");
    for keyword in ["claude-code", "memory", "mcp", "local-first"] {
        assert!(
            keywords.iter().any(|value| value == keyword),
            "missing plugin keyword {keyword}"
        );
    }

    let mcp = read_json("plugin/.mcp.json");
    let server = &mcp["mcpServers"]["wenlan"];
    assert_eq!(
        json_string(server, "command"),
        "${CLAUDE_PLUGIN_ROOT}/scripts/wenlan-mcp-runner.sh"
    );

    // The directory rejects `npx` launchers with a range or `@latest`, so the
    // runner carries one literal exact pin equal to the plugin version.
    let runner = fs::read_to_string(repo_root().join("plugin/scripts/wenlan-mcp-runner.sh"))
        .expect("read Claude MCP runner");
    let pins = runner
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| line.split("npx -y wenlan-mcp@").nth(1))
        .map(|rest| rest.split_whitespace().next().unwrap_or(""))
        .collect::<Vec<_>>();
    assert_eq!(
        pins,
        [json_string(&plugin, "version")],
        "runner must pin exactly plugin.json's version"
    );
    assert!(!runner.contains("wenlan-mcp@latest"));
    assert!(!runner.contains("wenlan-mcp@^"));
    assert!(runner.contains("WENLAN_MCP_AGENT_NAME:-claude-code"));
    assert!(runner.contains("--agent-name \"${agent_name}\""));
}

#[test]
fn plugin_runners_prefer_the_bundled_mcp_binary_to_the_home_install() {
    for relative in [
        "plugin/scripts/wenlan-mcp-runner.sh",
        "plugin-codex/bin/wenlan-mcp-runner.sh",
    ] {
        let runner = fs::read_to_string(repo_root().join(relative)).expect("read MCP runner");
        let bundled = runner
            .find("candidates+=(\"${app_dir}/Wenlan.app/Contents/MacOS/wenlan-mcp\")")
            .expect("bundled candidate");
        let installed = runner
            .find("candidates+=(\"${HOME}/.wenlan/bin/wenlan-mcp\"")
            .expect("home-installed candidate");
        assert!(
            bundled < installed,
            "{relative} must try the app-bundled binary before ~/.wenlan/bin"
        );
    }
}

#[test]
fn npm_package_allowlists_match_release_generated_files() {
    // `run.js` downloads the release archive for the computer it runs on:
    // macOS arm64, Linux x64/arm64, Windows x64. It ships no binaries itself,
    // so the file allowlist stays narrow.
    let setup_pkg = read_json("crates/wenlan-cli/npm/package.json");
    assert_eq!(json_string(&setup_pkg, "name"), "wenlan");
    assert_eq!(setup_pkg["bin"]["wenlan"], "run.js");
    assert_eq!(setup_pkg["license"], "Apache-2.0");
    assert_eq!(
        setup_pkg["os"],
        serde_json::json!(["darwin", "linux", "win32"])
    );
    assert_eq!(setup_pkg["cpu"], serde_json::json!(["arm64", "x64"]));
    assert_eq!(
        setup_pkg["files"],
        serde_json::json!(["run.js", "README.md", "LICENSE"])
    );

    // wenlan-mcp ships prebuilt binaries for every release-matrix target
    // (darwin arm64, linux arm64/x64, windows x64) via its npm postinstall. The
    // allowlist must include each platform the matrix uploads or `npm
    // install` rejects the package on those hosts.
    let mcp_pkg = read_json("crates/wenlan-mcp/npm/package.json");
    assert_eq!(json_string(&mcp_pkg, "name"), "wenlan-mcp");
    assert_eq!(mcp_pkg["bin"]["wenlan-mcp"], "run.js");
    assert_eq!(mcp_pkg["scripts"]["postinstall"], "node install.js");
    assert_eq!(mcp_pkg["license"], "Apache-2.0");
    assert_eq!(
        mcp_pkg["os"],
        serde_json::json!(["darwin", "linux", "win32"])
    );
    assert_eq!(mcp_pkg["cpu"], serde_json::json!(["arm64", "x64"]));
    assert_eq!(
        mcp_pkg["files"],
        serde_json::json!(["install.js", "run.js", "README.md", "LICENSE"])
    );
}

#[test]
fn release_workflow_promotes_target_inventory_and_publishes_npm_packages() {
    let workflow = fs::read_to_string(repo_root().join(".github/workflows/release.yml"))
        .expect("read release workflow");
    for needle in [
        "Promote exact validated release assets",
        "scripts/release-promotion.py consume-main-receipt",
        "scripts/release-promotion.py download-assets",
        "name: docker-runtime-inputs",
        "Publish wenlan-mcp",
        "Publish wenlan",
        "cp README.md crates/wenlan-mcp/npm/README.md",
        "cp README.md crates/wenlan-cli/npm/README.md",
        "wenlan-mcp-darwin-arm64.tar.gz",
    ] {
        assert!(
            workflow.contains(needle),
            "release workflow missing `{needle}`"
        );
    }

    let inventory = Command::new("python3")
        .arg(repo_root().join("scripts/release_targets.py"))
        .arg("matrix")
        .output()
        .expect("run canonical release-target inventory");
    assert!(
        inventory.status.success(),
        "release-target inventory failed:\n{}",
        String::from_utf8_lossy(&inventory.stderr)
    );
    let matrix: Value =
        serde_json::from_slice(&inventory.stdout).expect("parse canonical release-target matrix");
    let artifact_names = matrix["include"]
        .as_array()
        .expect("release matrix include array")
        .iter()
        .map(|entry| json_string(entry, "artifact_name"))
        .collect::<Vec<_>>();
    assert_eq!(
        artifact_names,
        [
            "wenlan-darwin-arm64",
            "wenlan-linux-arm64",
            "wenlan-linux-x64",
            "wenlan-windows-x64",
        ],
        "canonical release artifact inventory drift"
    );
}

#[test]
#[ignore = "manual smoke: requires real codex CLI and may download wenlan-mcp through npx"]
fn smoke_codex_mcp_add_uses_temp_home() {
    let runtime = TempDir::new().expect("temp home");
    let origin = assert_cmd::cargo::cargo_bin("wenlan");

    let output = Command::new(origin)
        .env("HOME", runtime.path())
        .env("WENLAN_HOST", "http://127.0.0.1:9")
        .args(["mcp", "add", "codex"])
        .output()
        .expect("run origin mcp add codex");

    assert!(
        output.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let config = runtime.path().join(".codex/config.toml");
    assert!(
        config.exists(),
        "expected Codex config at {}",
        config.display()
    );
    let text = fs::read_to_string(config).expect("read Codex config");
    assert!(text.contains("wenlan"), "{text}");
    assert!(text.contains("wenlan-mcp"), "{text}");
}
