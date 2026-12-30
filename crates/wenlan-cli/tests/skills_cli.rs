// SPDX-License-Identifier: Apache-2.0
//! `wenlan skills` against a scripted stand-in for the daemon.

mod common;

use assert_cmd::Command;
use common::spawn_stub;
use predicates::prelude::*;
use serde_json::json;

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

fn installed() -> String {
    json!({"skills": [{
        "name": "meeting-notes", "source": "o/r", "skillId": "meeting-notes",
        "repoPath": "skills/meeting-notes", "commit": "c", "hash": "h", "verdict": "pass",
        "scope": {"kind": "all"}, "description": "Turn transcripts into decisions.",
        "installedAt": 1, "updatedAt": 1, "additions": "Use our template.",
    }]})
    .to_string()
}

fn held() -> String {
    json!({"skills": [{
        "name": "meeting-notes", "description": "Turn transcripts into decisions.",
        "store": "registry", "scope": {"kind": "every"}, "files": [],
        "shared": true
    }], "tools": ["claude_code", "codexcli"], "sharedCount": 1})
    .to_string()
}

/// A data root holding a person key, and the health answer that names it, so
/// a command that reads as the person finds the key without the developer's
/// own data root.
fn person_key_health() -> (tempfile::TempDir, String) {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("person.key"),
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n",
    )
    .unwrap();
    let health = json!({
        "status": "ok", "db_initialized": true, "version": "test",
        "data_root": root.path().to_string_lossy(),
    })
    .to_string();
    (root, health)
}

/// The requests a stub received, leaving out the health check that finds the
/// person key.
fn asked(received: &std::sync::mpsc::Receiver<(String, String)>) -> Vec<String> {
    received
        .try_iter()
        .map(|(route, _)| route)
        .filter(|route| route != "GET /api/health")
        .collect()
}

/// UX-SKILL-12: `wenlan skills` and `wenlan skills list` read the same list
/// an AI tool gets from `list_skills`; piped, every field is kept.
#[test]
fn ux_skill_12_skills_list_reads_the_held_skills() {
    let (_root, health) = person_key_health();
    for args in [vec!["skills"], vec!["skills", "list"]] {
        let (base, received) = spawn_stub(vec![
            ("GET /api/health", health.clone()),
            ("GET /api/rules/personal/skills", held()),
            ("GET /api/skills/registry/installed", installed()),
        ]);
        cli(&base)
            .args(["--format", "table"])
            .args(&args)
            .assert()
            .success()
            .stdout(
                "Your skills\n\n1 shared across all tools\n\n\
                 - meeting-notes  All tools, from o/r\n  \
                 Turn transcripts into decisions.\n  with your additions\n",
            );
        assert_eq!(
            asked(&received),
            [
                "GET /api/rules/personal/skills",
                "GET /api/skills/registry/installed"
            ]
        );
    }
    let (base, _received) = spawn_stub(vec![
        ("GET /api/health", health),
        ("GET /api/rules/personal/skills", held()),
        ("GET /api/skills/registry/installed", installed()),
    ]);
    cli(&base)
        .args(["skills", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"name\": \"meeting-notes\""))
        .stdout(predicate::str::contains("\"sharedCount\": 1"));
}

/// UX-SKILL-12: piped JSON keeps the installed registry fields callers already
/// use while adding the held skill's current scope and delivery fields.
#[test]
fn ux_skill_12_skills_list_json_keeps_registry_and_held_fields() {
    let mut registry: serde_json::Value = serde_json::from_str(&installed()).unwrap();
    // A registry entry that did not pass is absent from the readable held set
    // but stays in the piped output.
    let mut registry_only = registry["skills"][0].clone();
    registry_only["name"] = json!("awaiting-check");
    registry_only["verdict"] = json!("warn");
    registry["skills"]
        .as_array_mut()
        .unwrap()
        .push(registry_only);
    let (_root, health) = person_key_health();
    let (base, received) = spawn_stub(vec![
        ("GET /api/health", health),
        ("GET /api/rules/personal/skills", held()),
        ("GET /api/skills/registry/installed", registry.to_string()),
    ]);
    let output = cli(&base)
        .args(["skills", "list", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let skill = &value["skills"][0];
    for original in registry["skills"].as_array().unwrap().iter().take(1) {
        for (key, expected) in original.as_object().unwrap() {
            assert_eq!(&skill[key], expected, "legacy field {key}");
        }
    }
    assert_eq!(value["sharedCount"], 1);
    assert_eq!(skill["store"], "registry");
    assert_eq!(skill["scope"]["kind"], "all");
    assert_eq!(skill["heldScope"]["kind"], "every");
    assert_eq!(skill["shared"], true);
    assert_eq!(skill["held"], true);
    // The entry that did not pass is in no tool and not held: it keeps its
    // registry fields under `registryOnly`, out of the person's skills, so
    // the list names what an AI tool's list_skills and the Skills page name.
    let rows = value["skills"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    let waiting = &value["registryOnly"][0];
    for (key, expected) in registry["skills"][1].as_object().unwrap() {
        assert_eq!(&waiting[key], expected, "registry field {key}");
    }
    assert_eq!(waiting["held"], false);
    assert_eq!(
        asked(&received),
        [
            "GET /api/rules/personal/skills",
            "GET /api/skills/registry/installed"
        ]
    );
}

/// UX-SKILL-12: `wenlan skills search` (and its other name, `find`) asks
/// the daemon with the words encoded and prints one line per skill.
#[test]
fn ux_skill_12_skills_search_and_find_ask_the_same_question() {
    let found = json!({"via": "skills.sh", "rows": [
        {"source": "o/r", "skillId": "meeting-notes", "name": "meeting-notes", "installs": 12, "verdict": "pass"},
        {"source": "o/r", "skillId": "x", "name": "x", "installs": 1, "verdict": "warn"},
    ]})
    .to_string();
    for verb in ["search", "find"] {
        let (base, received) = spawn_stub(vec![(
            "GET /api/skills/registry/search?q=meeting+notes+%26+more",
            found.clone(),
        )]);
        cli(&base)
            .args([
                "--format",
                "table",
                "skills",
                verb,
                "meeting notes",
                "& more",
            ])
            .assert()
            .success()
            .stdout(
                "Skills for \"meeting notes & more\"\n\n  \
                 o/r/meeting-notes  12 installs, safety checks passed\n\n\
                 1 with warnings not shown. Add --warnings to see them.\n\n\
                 Look at one before installing: wenlan skills show <owner/repo/skill>\n",
            );
        assert!(received.try_recv().is_ok());
    }
}

/// UX-SKILL-12: `wenlan skills show` (and `preview`) prints the whole skill.
#[test]
fn ux_skill_12_skills_show_prints_the_files_before_any_install() {
    let preview = json!({
        "source": "o/r", "skillId": "meeting-notes",
        "commit": "0123456789abcdef0123456789abcdef01234567", "repoPath": "skills/meeting-notes",
        "name": "Meeting Notes", "description": "Turn transcripts into decisions.",
        "files": [{"path": "SKILL.md", "text": "# Notes\n"}, {"path": "logo.png", "text": null}],
        "runnable": [], "safety": {"verdict": "pass", "audits": [
            {"provider": "Snyk", "status": "pass", "summary": "ok"}]},
        "sourceUrl": "https://github.com/o/r/tree/0123/skills/meeting-notes",
        "skillsShUrl": "https://skills.sh/o/r/meeting-notes", "installedAs": null,
    })
    .to_string();
    for verb in ["show", "preview"] {
        let (base, _received) = spawn_stub(vec![(
            "GET /api/skills/registry/preview?source=o%2Fr&skillId=meeting-notes",
            preview.clone(),
        )]);
        cli(&base)
            .args(["--format", "table", "skills", verb, "o/r/meeting-notes"])
            .assert()
            .success()
            .stdout(predicate::str::starts_with(
                "Latest on skills.sh, not necessarily the copy Wenlan holds\n\n\
                 Meeting Notes  (o/r/meeting-notes)\nTurn transcripts into decisions.\n\n\
                 Safety: passed 1 safety check\n  Snyk: pass (ok)\nText only, no programs.\n",
            ))
            .stdout(predicate::str::contains(
                "\n----- SKILL.md -----\n# Notes\n\n----- logo.png -----\n(not a text file)\n----- end -----\n",
            ));
    }
    // A bare name is looked up among the skills `skills list` prints: a
    // skill taken from this computer shows its row, an unknown name says how
    // to see the names.
    let local = json!({"skills": [{
        "name": "ship", "source": "local", "skillId": "ship", "repoPath": "", "commit": "",
        "hash": "h", "verdict": "pass", "scope": {"kind": "all"}, "description": null,
        "installedAt": 1, "updatedAt": 1, "additions": "",
    }]})
    .to_string();
    // A held skill shows the copy Wenlan holds (what `read_skill` returns),
    // labelled as such, not the list row or a fresh fetch.
    let copy = json!({
        "name": "ship", "description": "Ship it.", "store": "personal",
        "scope": {"kind": "every"}, "file": "SKILL.md", "text": "# Ship\nRun the checks.\n",
        "files": [{"path": "SKILL.md", "readable": true}, {"path": "notes.md", "readable": true}],
        "version": "v1",
    })
    .to_string();
    let (_root, health) = person_key_health();
    let (base, received) = spawn_stub(vec![
        ("GET /api/skills/registry/installed", local.clone()),
        ("GET /api/health", health),
        ("POST /api/rules/personal/skills/read", copy),
    ]);
    cli(&base)
        .args(["--format", "table", "skills", "show", "ship"])
        .assert()
        .success()
        .stdout(predicate::str::starts_with(
            "Wenlan's copy of ship\nShip it.\n",
        ))
        .stdout(predicate::str::contains("Run the checks."))
        .stdout(predicate::str::contains(
            "Other files in this skill, kept with it by Wenlan: notes.md",
        ));
    assert_eq!(
        asked(&received),
        vec![
            "GET /api/skills/registry/installed",
            "POST /api/rules/personal/skills/read"
        ]
    );
    // When the copy cannot be read, the list row still answers.
    let (base, _received) = spawn_stub(vec![
        ("GET /api/skills/registry/installed", local),
        ("POST /api/rules/personal/skills/read", "404:{}".to_string()),
    ]);
    cli(&base)
        .args(["--format", "table", "skills", "show", "ship"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "- ship  All Spaces, from this computer",
        ));
    let (base, _received) = spawn_stub(vec![("GET /api/skills/registry/installed", installed())]);
    cli(&base)
        .args(["skills", "show", "nope"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "`wenlan skills list` prints the names",
        ));
}

/// `wenlan skills review` is in the help and takes no argument (it lists what
/// is waiting), because both AI tools tell people to run it.
#[test]
fn skills_review_is_listed_and_needs_no_argument() {
    cli("http://127.0.0.1:9")
        .args(["skills", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("review"));
    // It gets past argument parsing: listing what waits needs no terminal,
    // only the person key, so that check is what stops it here. An empty
    // data root keeps a real key on this computer out of the test.
    let empty = tempfile::tempdir().unwrap();
    cli("http://127.0.0.1:9")
        .env("WENLAN_DATA_DIR", empty.path())
        .args(["skills", "review"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("person key"))
        .stderr(predicate::str::contains("Run this from your own account"));
    // Answering one asks the person a question, so without a terminal it
    // stops before any key is read, and says where to run it.
    cli("http://127.0.0.1:9")
        .env("WENLAN_DATA_DIR", empty.path())
        .args(["skills", "review", "abc", "accept"])
        .write_stdin("y\n")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "Run this command in your own terminal",
        ));
}

/// `--tool` and `--shared` only mean something with a proposal to accept.
#[test]
fn skills_review_flags_need_a_proposal_id() {
    for flag in [["--tool", "codex"].as_slice(), ["--shared"].as_slice()] {
        cli("http://127.0.0.1:9")
            .args(["skills", "review"])
            .args(flag)
            .assert()
            .failure()
            .stderr(predicate::str::contains("<ID>"));
    }
}

#[test]
fn skills_scan_lists_what_the_tools_already_have() {
    let found = json!({"skills": [
        {"name": "my-review", "path": "/home/me/.claude/skills/my-review", "description": null},
    ]})
    .to_string();
    let (base, _received) = spawn_stub(vec![("GET /api/skills/registry/local", found)]);
    cli(&base)
        .args(["--format", "table", "skills", "scan"])
        .assert()
        .success()
        .stdout(predicate::str::starts_with(
            "Already on this computer\n\n- my-review  /home/me/.claude/skills/my-review\n",
        ));
}

/// UX-SKILL-13: without the person at a terminal (a test, a pipe, a script,
/// an AI tool's shell) install and import stop before the daemon is asked
/// anything, and no flag answers for the person.
#[test]
fn ux_skill_13_install_import_and_remove_refuse_without_the_person_at_a_terminal() {
    // No route is served: any request at all would fail the stand-in.
    let (base, received) = spawn_stub(Vec::new());
    for args in [
        vec!["skills", "install", "o/r/meeting-notes"],
        vec!["skills", "import"],
        vec!["skills", "import", "my-review"],
        vec!["skills", "remove", "meeting-notes"],
    ] {
        cli(&base)
            .args(&args)
            .write_stdin("yes\nyes\n")
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "only the person can install, take in or remove a skill",
            ))
            // The next step is the exact command, not the app.
            .stderr(predicate::str::contains(format!(
                "`wenlan {}`",
                args.join(" ")
            )))
            .stderr(predicate::str::contains("app").not());
        cli(&base)
            .env("WENLAN_AGENT_NAME", "claude-code")
            .args(&args)
            .assert()
            .failure()
            .stderr(predicate::str::contains("running as an AI tool"));
    }
    assert!(received.try_recv().is_err(), "the daemon was asked nothing");
    for flag in ["--yes", "-y", "--force"] {
        for (action, skill) in [
            ("install", "o/r/meeting-notes"),
            ("remove", "meeting-notes"),
        ] {
            cli(&base)
                .args(["skills", action, skill, flag])
                .assert()
                .failure()
                .stderr(predicate::str::contains("unexpected argument"));
        }
    }
}
