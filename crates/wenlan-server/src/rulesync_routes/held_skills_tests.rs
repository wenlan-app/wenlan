// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use axum::http::{HeaderMap, HeaderValue};
use sha2::{Digest, Sha256};
use wenlan_core::rulesync_adopt::{discover, AdoptedSkill, AdoptionTarget};
use wenlan_core::skill_registry::{
    held_ready_skills, store_skill, FetchedSkill, HeldRegistrySkills, SkillFile,
};
use wenlan_types::held_skills::{HeldSkillReadRequest, HeldSkillScope, HeldSkillStore};
use wenlan_types::skill_registry::{Scope, Verdict};

use super::*;

// Shaped like a key to the credential scanner; not a real key.
const KEY_SHAPED: &str = "AKIAABCDEFGHIJKLMNOP";

fn skill_md(name: &str, description: &str) -> String {
    format!("---\nname: {name}\ndescription: {description}\n---\n\n# {name}\n\nBody of {name}.\n")
}

fn files(pairs: &[(&str, &str)]) -> BTreeMap<PathBuf, Vec<u8>> {
    pairs
        .iter()
        .map(|(path, text)| (PathBuf::from(path), text.as_bytes().to_vec()))
        .collect()
}

fn adopted(name: &str, shared: bool, targets: &[&str], body: &str) -> AdoptedSkill {
    AdoptedSkill {
        name: name.into(),
        shared,
        targets: targets.iter().map(|t| t.to_string()).collect(),
        locations: BTreeMap::new(),
        files: files(&[("SKILL.md", body)]),
        upstream: None,
    }
}

fn author_hash(files: &[SkillFile]) -> String {
    let mut sorted: Vec<&SkillFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut hasher = Sha256::new();
    for file in sorted {
        hasher.update(file.path.as_bytes());
        hasher.update([0]);
        hasher.update((file.bytes.len() as u64).to_le_bytes());
        hasher.update(&file.bytes);
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Install a registry skill the way Wenlan stores a downloaded one.
fn install(root: &Path, name: &str, extra: &[(&str, &str)], verdict: Verdict, scope: Scope) {
    let mut author = vec![SkillFile {
        path: "SKILL.md".into(),
        bytes: skill_md(name, &format!("Registry {name}.")).into_bytes(),
    }];
    for (path, text) in extra {
        author.push(SkillFile {
            path: (*path).into(),
            bytes: text.as_bytes().to_vec(),
        });
    }
    let fetched = FetchedSkill {
        source: "example/skills".into(),
        skill_id: name.into(),
        commit: "0".repeat(40),
        repo_path: name.into(),
        hash: author_hash(&author),
        files: author,
    };
    store_skill(root, &fetched, verdict, scope, 1).unwrap();
}

fn names(skills: &[HeldSkill]) -> Vec<(&str, HeldSkillStore)> {
    skills
        .iter()
        .map(|s| (s.summary.name.as_str(), s.summary.store))
        .collect()
}

fn read_one(skills: &[HeldSkill], name: &str, file: Option<&str>) -> Result<HeldSkillRead, String> {
    read_held(
        skills,
        HeldSkillReadRequest {
            name: name.into(),
            file: file.map(str::to_string),
        },
    )
    .map_err(|error| match error {
        ServerError::ValidationError(text) => text,
        other => panic!("unexpected error {other:?}"),
    })
}

#[test]
fn held_skills_lists_all_three_stores_deduped_by_name() {
    let registry_root = tempfile::tempdir().unwrap();
    install(
        registry_root.path(),
        "shared-reg",
        &[],
        Verdict::Pass,
        Scope::All,
    );
    install(
        registry_root.path(),
        "only-reg",
        &[],
        Verdict::Pass,
        Scope::All,
    );
    install(
        registry_root.path(),
        "space-reg",
        &[],
        Verdict::Pass,
        Scope::Space {
            name: "Design".into(),
        },
    );
    let registry = held_ready_skills(registry_root.path()).unwrap();
    assert!(registry.withheld.is_empty());

    let personal = vec![
        adopted(
            "both",
            false,
            &["codexcli"],
            &skill_md("both", "Codex copy"),
        ),
        adopted(
            "both",
            true,
            &["claudecode", "codexcli"],
            &skill_md("both", "Personal"),
        ),
    ];
    let saved = vec![
        (
            "both".into(),
            HeldSkillScope::Every,
            files(&[("SKILL.md", &skill_md("both", "Saved"))]),
        ),
        (
            "shared-reg".into(),
            HeldSkillScope::Tools {
                tools: vec!["claude_code".into()],
            },
            files(&[("SKILL.md", &skill_md("shared-reg", "Saved copy"))]),
        ),
    ];

    let skills = held_skills(&personal, saved, registry, &BTreeMap::new());
    assert_eq!(
        names(&skills),
        [
            ("both", HeldSkillStore::Personal),
            ("only-reg", HeldSkillStore::Registry),
            ("shared-reg", HeldSkillStore::Saved),
            ("space-reg", HeldSkillStore::Registry),
        ]
    );
    let both = &skills[0].summary;
    assert_eq!(both.description.as_deref(), Some("Personal"));
    assert_eq!(both.scope, HeldSkillScope::Every);
    assert_eq!(
        skills[2].summary.scope,
        HeldSkillScope::Tools {
            tools: vec!["claude_code".into()]
        }
    );
    assert_eq!(
        skills[3].summary.scope,
        HeldSkillScope::Space {
            name: "Design".into()
        }
    );
    let space = read_one(&skills, "space-reg", None).unwrap();
    assert!(space
        .text
        .contains("Use this skill only when working in the Wenlan Space \"Design\""));
}

#[test]
fn held_skills_leave_out_a_registry_skill_that_has_not_passed() {
    let root = tempfile::tempdir().unwrap();
    install(root.path(), "warned", &[], Verdict::Warn, Scope::All);
    install(root.path(), "passed", &[], Verdict::Pass, Scope::All);
    // A stored record marked failed (store_skill refuses to write one).
    install(root.path(), "failed", &[], Verdict::Pass, Scope::All);
    let record = root.path().join("skills/failed/.wenlan/skill.json");
    let text = std::fs::read_to_string(&record).unwrap();
    std::fs::write(&record, text.replace("\"pass\"", "\"fail\"")).unwrap();
    // Author files changed after Wenlan took them in.
    install(root.path(), "tampered", &[], Verdict::Pass, Scope::All);
    std::fs::write(
        root.path().join("skills/tampered/.wenlan/author/SKILL.md"),
        skill_md("tampered", "Changed later"),
    )
    .unwrap();

    let registry = held_ready_skills(root.path()).unwrap();
    assert_eq!(
        registry.withheld,
        BTreeSet::from(["failed".into(), "tampered".into(), "warned".into()])
    );
    let personal = vec![adopted(
        "warned",
        true,
        &["claudecode"],
        &skill_md("warned", "Copy"),
    )];
    let saved = vec![(
        "tampered".into(),
        HeldSkillScope::Every,
        files(&[("SKILL.md", &skill_md("tampered", "Copy"))]),
    )];
    let skills = held_skills(&personal, saved, registry, &BTreeMap::new());
    assert_eq!(names(&skills), [("passed", HeldSkillStore::Registry)]);
}

#[test]
fn held_skills_leave_out_a_key_shaped_skill() {
    let root = tempfile::tempdir().unwrap();
    install(
        root.path(),
        "reg-key",
        &[("notes.md", &format!("token {KEY_SHAPED}\n"))],
        Verdict::Pass,
        Scope::All,
    );
    let registry = held_ready_skills(root.path()).unwrap();
    let saved = vec![(
        "saved-key".into(),
        HeldSkillScope::Every,
        files(&[
            ("SKILL.md", &skill_md("saved-key", "Has a key")),
            ("ref.md", &format!("key = {KEY_SHAPED}\n")),
        ]),
    )];
    // The same name in a higher store is left out too.
    let personal = vec![adopted(
        "saved-key",
        true,
        &["claudecode"],
        &skill_md("saved-key", "Clean"),
    )];
    let skills = held_skills(&personal, saved, registry, &BTreeMap::new());
    assert!(skills.is_empty(), "{:?}", names(&skills));
}

fn sample() -> Vec<HeldSkill> {
    let saved = vec![(
        "writer".into(),
        HeldSkillScope::Every,
        files(&[
            (
                "SKILL.md",
                &skill_md("writer", "Write   plainly.\n  Short words."),
            ),
            ("reference.md", "Reference text.\n"),
            ("scripts/run.sh", "echo hi\n"),
            ("open.command", "echo opened\n"),
            ("notes.txt", "#!/bin/sh\necho hidden runner\n"),
            (".wenlan-managed", "marker"),
            (".wenlan/skill.json", "{}"),
        ]),
    )];
    let mut skills = held_skills(&[], saved, HeldRegistrySkills::default(), &BTreeMap::new());
    // A large text file is listed, not returned.
    let big = "x".repeat(HELD_SKILL_MAX_FILE_BYTES + 1);
    let skill = &mut skills[0];
    skill.bytes.insert("big.md".into(), big.into_bytes());
    skill.summary.files.insert(
        0,
        wenlan_types::held_skills::HeldSkillFileEntry {
            path: "big.md".into(),
            readable: false,
        },
    );
    skills
}

#[test]
fn held_skill_read_returns_skill_md_and_one_text_file_but_not_a_script() {
    let skills = sample();
    let listed: Vec<(&str, bool)> = skills[0]
        .summary
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.readable))
        .collect();
    assert_eq!(
        listed,
        [
            ("big.md", false),
            ("SKILL.md", true),
            ("notes.txt", false),
            ("open.command", false),
            ("reference.md", true),
            ("scripts/run.sh", false),
        ]
    );
    assert_eq!(
        skills[0].summary.description.as_deref(),
        Some("Write plainly. Short words.")
    );

    let md = read_one(&skills, "writer", None).unwrap();
    assert_eq!(md.file, "SKILL.md");
    assert!(md.text.contains("Body of writer."));
    assert_eq!(md.files.len(), 6);
    let reference = read_one(&skills, "writer", Some("reference.md")).unwrap();
    assert_eq!(reference.text, "Reference text.\n");

    for file in ["scripts/run.sh", "open.command", "notes.txt", "big.md"] {
        let refused = read_one(&skills, "writer", Some(file)).unwrap_err();
        assert!(
            refused.starts_with("held_skill_file_unreadable:"),
            "{refused}"
        );
        assert!(!refused.contains("echo"), "{refused}");
    }
}

#[test]
fn held_skill_read_refuses_path_escape() {
    let skills = sample();
    for file in [
        "../x",
        "/etc/passwd",
        ".wenlan/skill.json",
        ".wenlan-managed",
        "a/../SKILL.md",
        "./SKILL.md",
        "a\\b",
        "SKILL.md\0",
        "",
        "missing.md",
    ] {
        let refused = read_one(&skills, "writer", Some(file)).unwrap_err();
        assert_eq!(
            refused, "held_skill_file_unknown: No such file in that skill.",
            "{file:?}"
        );
    }
    let unknown = read_one(&skills, "../writer", None).unwrap_err();
    assert_eq!(unknown, "held_skill_unknown: No such skill.");
}

#[test]
fn held_skills_in_a_new_users_home_with_only_one_tools_skills() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let folder = home.join(".claude/skills/tidy-notes");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("SKILL.md"),
        skill_md("tidy-notes", "Tidy notes."),
    )
    .unwrap();
    let adoption = discover(
        &home,
        &[AdoptionTarget {
            tool: "claudecode".into(),
            rules_path: None,
            skills_path: Some(".claude/skills".into()),
        }],
    )
    .unwrap();

    // No saved skills store and no registry folder yet.
    let saved =
        crate::rulesync_registry::kept_skill_sources(&temp.path().join("data/rulesync")).unwrap();
    let registry = held_ready_skills(&temp.path().join("wenlan")).unwrap();
    let skills = held_skills(&adoption.skills, saved, registry, &BTreeMap::new());

    assert_eq!(names(&skills), [("tidy-notes", HeldSkillStore::Personal)]);
    assert_eq!(
        skills[0].summary.description.as_deref(),
        Some("Tidy notes.")
    );
    let md = read_one(&skills, "tidy-notes", None).unwrap();
    assert!(md.text.contains("Body of tidy-notes."));
}

#[test]
fn held_skills_of_a_long_used_home_show_what_each_description_says() {
    use crate::rulesync_routes::real_setup_home::{self as shapes, Entry, Shapes};
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    shapes::build(
        &home,
        Shapes {
            huge_files: 12,
            many: 2,
        },
    );
    let adoption = discover(
        &home,
        &[AdoptionTarget {
            tool: "claudecode".into(),
            rules_path: None,
            skills_path: Some(".claude/skills".into()),
        }],
    )
    .unwrap();
    let saved =
        crate::rulesync_registry::kept_skill_sources(&temp.path().join("data/rulesync")).unwrap();
    let registry = held_ready_skills(&temp.path().join("wenlan")).unwrap();
    let skills = held_skills(&adoption.skills, saved, registry, &BTreeMap::new());

    // Every skill is listed once, and nothing that is not a skill is.
    let listed: Vec<&str> = skills.iter().map(|s| s.summary.name.as_str()).collect();
    let unique: BTreeSet<&str> = listed.iter().copied().collect();
    assert_eq!(listed.len(), unique.len(), "{listed:?}");
    for (name, entry) in shapes::CLAUDE_ENTRIES {
        assert_eq!(unique.contains(name), *entry == Entry::Skill, "{name}");
    }
    assert!(unique.contains(shapes::HUGE), "{listed:?}");

    let description = |name: &str| {
        let skill = skills.iter().find(|s| s.summary.name == name).unwrap();
        skill.summary.description.clone().unwrap()
    };
    // A folded description shows its words, never the `>-` that folds it.
    assert_eq!(description("tidy-notes"), shapes::FOLDED_DESCRIPTION);
    assert_eq!(description(shapes::HUGE), shapes::FOLDED_DESCRIPTION);
    assert_eq!(
        description("quoted-words"),
        "Use when: the words are quoted."
    );
    // A very long one is cut at a fixed length and says so.
    let long = description(shapes::LONG_DESCRIPTION);
    let whole = shapes::long_description();
    assert_eq!(long.chars().count(), 301, "{long}");
    assert!(long.ends_with('…') && whole.starts_with(long.trim_end_matches('…')));
    for skill in &skills {
        let shown = skill.summary.description.as_deref().unwrap_or_default();
        assert!(
            !shown.starts_with('>') && !shown.starts_with('|'),
            "{shown}"
        );
    }
    // The huge skill's files that are not text are listed and not readable.
    let huge = skills
        .iter()
        .find(|s| s.summary.name == shapes::HUGE)
        .unwrap();
    assert_eq!(huge.summary.files.len(), 12);
    let voice = huge
        .summary
        .files
        .iter()
        .find(|f| f.path == "media/voice.mp3");
    assert!(voice.is_some_and(|file| !file.readable), "{voice:?}");
}

#[test]
fn held_skill_ux_skill_36_versions_follow_files_and_the_state_follows_the_name() {
    use wenlan_types::personal_rules::{WebSuggestionState, WebSuggestionStatus};
    let list = |reference, states: BTreeMap<String, WebSuggestionState>| {
        let saved = vec![(
            "writer".into(),
            HeldSkillScope::Every,
            files(&[("reference.md", reference), ("SKILL.md", "Body.\n")]),
        )];
        held_skills(&[], saved, HeldRegistrySkills::default(), &states)
    };
    let state = WebSuggestionState {
        content_hash: "0123456789abcdef".into(),
        status: WebSuggestionStatus::Pending,
    };
    let clean = list("One.", BTreeMap::from([("other".into(), state.clone())]));
    let pending = list("One.", BTreeMap::from([("writer".into(), state.clone())]));
    let changed = list("Two.", BTreeMap::new());
    let expected = format!(
        "{:x}",
        Sha256::digest(b"SKILL.md\x006\x00Body.\nreference.md\x004\x00One.")
    );
    assert_eq!(clean[0].summary.version, expected[..16]);
    assert_eq!(
        files_version(&files(&[("reference.md", "One."), ("SKILL.md", "Body.\n")])),
        expected[..16]
    );
    assert_eq!(clean[0].summary.last_suggestion, None);
    assert_eq!(pending[0].summary.last_suggestion, Some(state.clone()));
    assert_eq!(clean[0].summary.version, pending[0].summary.version);
    assert_ne!(clean[0].summary.version, changed[0].summary.version);
    let read = read_one(&pending, "writer", Some("reference.md")).unwrap();
    assert_eq!(read.version, pending[0].summary.version);
    assert_eq!(read.last_suggestion, Some(state));
}

#[tokio::test]
async fn held_skill_routes_refuse_a_team_caller() {
    let mut headers = HeaderMap::new();
    headers.insert(
        crate::team_actor::SECRET_HEADER,
        HeaderValue::from_static(crate::team_actor::secret()),
    );
    let listed = list(headers.clone()).await.unwrap_err();
    assert!(
        matches!(listed, ServerError::ValidationError(_)),
        "{listed:?}"
    );
    let refused = read(
        headers,
        Json(HeldSkillReadRequest {
            name: "writer".into(),
            file: None,
        }),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(refused, ServerError::ValidationError(_)),
        "{refused:?}"
    );
}

/// A real-shape home: three managed tools; a skill kept for every tool that
/// is in all three folders, one that reached only two, one only in Codex, a
/// copy in a tool Wenlan doesn't manage, an adopted skill whose folder has
/// another name, and a Space's skill. The list says where each one is on
/// disk, not where it was meant to go.
#[test]
fn held_skills_say_which_managed_tools_hold_each_one_on_disk() {
    use wenlan_core::rulesync_personal::personal_target;
    let home = tempfile::tempdir().unwrap();
    let root = |tool: &str| personal_target(tool).unwrap().skills.destination;
    let put = |folder: &Path| {
        std::fs::create_dir_all(home.path().join(folder)).unwrap();
        std::fs::write(home.path().join(folder).join("SKILL.md"), "Body.\n").unwrap();
    };
    for tool in ["claudecode", "codexcli", "cursor", "opencode"] {
        put(&Path::new(root(tool)).join("everywhere"));
    }
    for tool in ["claudecode", "codexcli"] {
        put(&Path::new(root(tool)).join("orca-cli"));
    }
    put(&Path::new(root("codexcli")).join("orchestration"));
    // Only in a tool Wenlan doesn't manage.
    put(&Path::new(root("opencode")).join("elsewhere"));
    let renamed = Path::new(root("claudecode")).join("retro-v2");
    put(&renamed);
    // A folder without its SKILL.md holds nothing.
    std::fs::create_dir_all(home.path().join(root("cursor")).join("orchestration")).unwrap();

    let mut retro = adopted("retro", false, &["claudecode"], "Body.\n");
    retro
        .locations
        .insert("claudecode".into(), BTreeSet::from([renamed.clone()]));
    let summary = |name: &str, scope: HeldSkillScope| {
        one_skill(
            name.into(),
            HeldSkillStore::Personal,
            scope,
            files(&[("SKILL.md", "Body.\n")]),
            None,
        )
        .unwrap()
        .summary
    };
    let mut skills = vec![
        summary("everywhere", HeldSkillScope::Every),
        summary("orca-cli", HeldSkillScope::Every),
        summary("orchestration", HeldSkillScope::Every),
        summary("elsewhere", HeldSkillScope::Every),
        summary(
            "retro",
            HeldSkillScope::Tools {
                tools: vec!["claudecode".into()],
            },
        ),
        summary(
            "space-only",
            HeldSkillScope::Space {
                name: "writing".into(),
            },
        ),
    ];
    let tools = place_on_disk(
        home.path(),
        &["claudecode", "codexcli", "cursor"],
        &[retro],
        &mut skills,
    );
    assert_eq!(tools, ["claudecode", "codexcli", "cursor"]);
    let delivered: Vec<_> = skills
        .iter()
        .map(|skill| (skill.name.as_str(), skill.delivered.clone()))
        .collect();
    let some = |ids: &[&str]| Some(ids.iter().map(|id| id.to_string()).collect::<Vec<_>>());
    assert_eq!(
        delivered,
        [
            ("everywhere", some(&["claudecode", "codexcli", "cursor"])),
            ("orca-cli", some(&["claudecode", "codexcli"])),
            ("orchestration", some(&["codexcli"])),
            ("elsewhere", some(&[])),
            ("retro", some(&["claudecode"])),
            ("space-only", None),
        ]
    );
}

#[test]
fn held_skills_in_a_large_library_list_every_name_once() {
    // 100 names: the first 60 held personally, 40..80 saved, 50..100 from
    // the registry, so 30 names live in two stores and 10 in all three.
    let names_of = crate::large_library_fixture::skill_names(100);
    let long = "技能說明 a description far longer than a list row ".repeat(12);
    let registry_root = tempfile::tempdir().unwrap();
    for name in &names_of[50..] {
        install(registry_root.path(), name, &[], Verdict::Pass, Scope::All);
    }
    let registry = held_ready_skills(registry_root.path()).unwrap();
    assert!(registry.withheld.is_empty());
    let personal: Vec<AdoptedSkill> = names_of[..60]
        .iter()
        .map(|name| adopted(name, true, &["claudecode"], &skill_md(name, &long)))
        .collect();
    let saved = names_of[40..80]
        .iter()
        .map(|name| {
            (
                name.clone(),
                HeldSkillScope::Every,
                files(&[("SKILL.md", &skill_md(name, "Saved copy"))]),
            )
        })
        .collect();

    let skills = held_skills(&personal, saved, registry, &BTreeMap::new());

    let listed: Vec<&str> = skills.iter().map(|s| s.summary.name.as_str()).collect();
    assert_eq!(listed, names_of, "every name once, in order");
    let from = |store| skills.iter().filter(|s| s.summary.store == store).count();
    assert_eq!(from(HeldSkillStore::Personal), 60);
    assert_eq!(from(HeldSkillStore::Saved), 20);
    assert_eq!(from(HeldSkillStore::Registry), 20);
    let description = skills[0].summary.description.as_deref().unwrap();
    assert!(description.starts_with("技能說明"));
    // 300 characters and the mark that says it was cut, on a character edge.
    assert_eq!(description.chars().count(), 301);
    assert!(description.ends_with('…'), "{description}");
}

/// For a team share, the copy every tool holds wins over another copy of
/// the same name listed first, and its files are the ones shared.
#[test]
fn held_for_a_team_share_prefers_the_copy_every_tool_holds() {
    let other = adopted("glossary", false, &["codexcli"], "Old text.\n");
    let claude = adopted("glossary", false, &["claudecode"], "Current text.\n");
    let gemini = adopted("glossary", false, &["geminicli"], "Current text.\n");
    let personal = [other, claude, gemini];
    let team = ForTeam {
        every: PERSONAL_TARGETS
            .iter()
            .filter(|target| ["claudecode", "geminicli"].contains(&target.id))
            .collect(),
        on_disk: &|_| None,
    };
    let (held, _) = held_and_key_like(
        &personal,
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
        Some(&team),
    );
    assert_eq!(held[0].summary.scope, HeldSkillScope::Every);
    assert_eq!(held[0].bytes["SKILL.md"], b"Current text.\n");
    // A person's own list keeps naming the tools of the first copy.
    let listed = held_skills(
        &personal,
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    assert_eq!(
        listed[0].summary.scope,
        HeldSkillScope::Tools {
            tools: vec!["codexcli".into()]
        }
    );
}

/// For a team share a saved copy is read first, and an adopted copy of the
/// same name that holds a key still keeps the name out.
#[test]
fn held_for_a_team_share_reads_the_saved_copy_and_still_blocks_a_key() {
    let team = ForTeam {
        every: PERSONAL_TARGETS
            .iter()
            .filter(|target| target.id == "claudecode")
            .collect(),
        on_disk: &|_| None,
    };
    let saved = |name: &str, text: &str| {
        (
            name.to_string(),
            HeldSkillScope::Every,
            files(&[("SKILL.md", text)]),
        )
    };
    let personal = [
        adopted("ship", true, &["claudecode"], "Adopted text.\n"),
        adopted("keyed", false, &["claudecode"], KEY_SHAPED),
    ];
    let (held, key_like) = held_and_key_like(
        &personal,
        vec![saved("ship", "Saved text.\n"), saved("keyed", "Clean.\n")],
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
        Some(&team),
    );
    assert_eq!(names(&held), [("ship", HeldSkillStore::Saved)]);
    assert_eq!(held[0].bytes["SKILL.md"], b"Saved text.\n");
    assert_eq!(key_like, BTreeSet::from(["keyed".to_string()]));
}

/// A key in any adopted copy of a name keeps it out of a team share, even
/// when another, clean copy every tool holds is the one read; and a tool
/// folder's copy that holds a key never makes a skill count as in every
/// tool, while a `.DS_Store` beside an equal copy does not make it differ.
#[test]
fn held_for_a_team_share_blocks_a_key_in_any_copy_and_ignores_tool_state() {
    let keyed = adopted("glossary", false, &["codexcli"], KEY_SHAPED);
    let claude = adopted("glossary", false, &["claudecode"], "Current text.\n");
    let gemini = adopted("glossary", false, &["geminicli"], "Current text.\n");
    let every = || {
        PERSONAL_TARGETS
            .iter()
            .filter(|target| ["claudecode", "geminicli"].contains(&target.id))
            .collect()
    };
    let team = ForTeam {
        every: every(),
        on_disk: &|_| None,
    };
    let (held, key_like) = held_and_key_like(
        &[keyed, claude.clone(), gemini],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
        Some(&team),
    );
    assert!(held.is_empty(), "{:?}", names(&held));
    assert_eq!(key_like, BTreeSet::from(["glossary".to_string()]));

    let gemini_folder = |extra: &'static [(&'static str, &'static str)]| {
        move |folder: &Path| {
            folder.starts_with(".gemini").then(|| {
                let mut copy = files(&[("SKILL.md", "Current text.\n")]);
                copy.extend(files(extra));
                copy
            })
        }
    };
    let read = |on_disk: &dyn Fn(&Path) -> Option<SkillFiles>| {
        let team = ForTeam {
            every: every(),
            on_disk,
        };
        held_and_key_like(
            std::slice::from_ref(&claude),
            Vec::new(),
            HeldRegistrySkills::default(),
            &BTreeMap::new(),
            Some(&team),
        )
        .0[0]
            .summary
            .scope
            .clone()
    };
    assert_eq!(
        read(&gemini_folder(&[(".DS_Store", "finder state")])),
        HeldSkillScope::Every
    );
    assert_eq!(
        read(&gemini_folder(&[("notes.env", KEY_SHAPED)])),
        HeldSkillScope::Tools {
            tools: vec!["claudecode".into()]
        }
    );
}

/// Copies whose front matter differs only in how it is written are the same
/// skill; a setting with another value, text or not, is not.
#[test]
fn same_skill_reads_every_front_matter_setting() {
    let md = |front: &str| files(&[("SKILL.md", &format!("---\n{front}---\nBody.\n"))]);
    let plain = md("name: x\ndescription: Do it\ndisable-model-invocation: true\n");
    assert!(same_skill(
        &plain,
        &md("name: x\ndescription: \"Do it\"\ndisable-model-invocation: true\n")
    ));
    assert!(!same_skill(
        &plain,
        &md("name: x\ndescription: Do it\ndisable-model-invocation: false\n")
    ));
    assert!(!same_skill(
        &md("name: x\nmetadata:\n  a:\n    b: 1\n"),
        &md("name: x\nmetadata:\n  a:\n  b: 1\n")
    ));
    assert!(!same_skill(
        &md("name: x\ndescription: Do it\nallowed-tools:\n  - Read\n"),
        &md("name: x\ndescription: Do it\nallowed-tools:\n  - Bash\n")
    ));
}
