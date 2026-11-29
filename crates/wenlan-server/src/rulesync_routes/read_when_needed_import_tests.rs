// SPDX-License-Identifier: Apache-2.0
//! Bring in follows a rule line that points to a Markdown file (UX-SKILL-29).

use super::super::tests::{
    fixture_rule_renderer, fixture_skill_renderer, Fixture, CLAUDE, CODEX, RULE_CREDENTIALS,
    SHARED_RULES,
};
use super::*;
use wenlan_core::rulesync_personal::read_when_needed_pointer;
use wenlan_types::rulesync::AdoptionPlan;

const PR_POINTER: &str = "Before opening a pull request: read `rules/pr-proof.md`";
const DEPLOY_POINTER: &str = "- When deploying: read ~/.claude/rules/deploy.md";

/// The usual fake home: shared rules Claude imports and Codex copies, plus
/// `shared` lines in both and `claude` lines in Claude's file only.
fn pointing_fixture(shared: &str, claude: &str, files: &[(&str, &str)]) -> Fixture {
    let f = Fixture::new();
    let shared = format!("# Shared\n\nOne rule.\n{shared}");
    f.write(SHARED_RULES, &shared);
    f.write(
        CLAUDE,
        &format!("@~/.agents/AGENTS.md\nClaude only.\n{claude}"),
    );
    f.write(CODEX, &format!("{shared}Codex only.\n"));
    for (path, text) in files {
        let path = f.setup.home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    f
}

fn preview(f: &Fixture) -> AdoptionPlan {
    f.setup
        .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
        .unwrap()
}

/// The one confirm: the person approves the previewed plan's token.
fn bring_in(f: &Fixture) -> (AdoptionPlan, Manifest) {
    let plan = preview(f);
    f.setup
        .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
        .unwrap();
    (plan, f.setup.load().unwrap().unwrap())
}

fn skipped<'a>(plan: &'a AdoptionPlan, path: &str) -> &'a str {
    assert!(
        plan.skipped_files.iter().any(|file| file == path),
        "{plan:?}"
    );
    &plan
        .files
        .iter()
        .find(|file| file.path == path)
        .unwrap_or_else(|| panic!("{path} not in {plan:?}"))
        .diff
}

fn assert_kept(f: &Fixture, manifest: &Manifest, line: &str) {
    assert!(
        manifest.master.shared.contains(line),
        "{}",
        manifest.master.shared
    );
    for tool in [CLAUDE, CODEX] {
        assert!(f.text(tool).contains(line), "{tool}: {}", f.text(tool));
    }
}

#[test]
fn ux_skill_29_import_turns_two_pointed_files_into_read_when_needed_items() {
    let f = pointing_fixture(
        &format!("{PR_POINTER}\n"),
        &format!("{DEPLOY_POINTER}\n"),
        &[
            (".agents/rules/pr-proof.md", "Show the test output.\n"),
            (".claude/rules/deploy.md", "Check the dashboard first.\n"),
        ],
    );
    let plan = preview(&f);
    for body in [".wenlan/rules/pr-proof.md", ".wenlan/rules/deploy.md"] {
        let file = plan.files.iter().find(|file| file.path == body);
        assert!(file.is_some_and(|file| file.added > 0), "{plan:?}");
    }
    assert!(plan.skipped_files.is_empty(), "{plan:?}");
    assert!(
        !f.setup.home.join(".wenlan").exists(),
        "a preview writes nothing"
    );

    let (_, manifest) = bring_in(&f);
    let items = &manifest.master.read_when_needed;
    assert_eq!(items.len(), 2, "{items:?}");
    assert_eq!(items["pr-proof"].when, "Before opening a pull request");
    assert_eq!(items["pr-proof"].body, "Show the test output.\n");
    assert!(items["pr-proof"].only.is_empty());
    assert_eq!(items["deploy"].when, "When deploying");
    assert_eq!(
        items["deploy"].only,
        BTreeSet::from(["claudecode".to_owned()])
    );
    // No dead pointer lines: the generated pointer replaces each one.
    let stored = std::iter::once(&manifest.master.shared).chain(manifest.master.overlays.values());
    for text in stored {
        assert!(
            !text.contains("pr-proof.md") && !text.contains("deploy.md"),
            "{text}"
        );
    }
    let claude = f.text(CLAUDE);
    let codex = f.text(CODEX);
    for (text, name, when) in [
        (&claude, "pr-proof", "Before opening a pull request"),
        (&claude, "deploy", "When deploying"),
        (&codex, "pr-proof", "Before opening a pull request"),
    ] {
        let pointer =
            read_when_needed_pointer(when, &f.setup.home.join(read_when_needed_path(name)));
        assert!(text.contains(&pointer), "{text}");
    }
    assert!(!codex.contains("deploy"), "{codex}");
    for text in [&claude, &codex] {
        assert!(
            !text.contains(PR_POINTER) && !text.contains(DEPLOY_POINTER),
            "{text}"
        );
    }
    assert_eq!(
        f.text(".wenlan/rules/pr-proof.md"),
        read_when_needed_file("Show the test output.\n")
    );
    // The pointed files stay where they were.
    assert_eq!(
        f.text(".claude/rules/deploy.md"),
        "Check the dashboard first.\n"
    );

    // The first sync finds everything already in place.
    let report = f.sync_generated(&[]);
    assert!(report.blocked.is_empty(), "{report:?}");
    assert_eq!(f.text(CLAUDE), claude);
    assert_eq!(f.text(CODEX), codex);
}

#[test]
fn ux_skill_29_import_flags_a_missing_pointed_file_and_keeps_its_line() {
    let f = pointing_fixture(&format!("{PR_POINTER}\n"), "", &[]);
    let (plan, manifest) = bring_in(&f);
    let diff = skipped(&plan, ".agents/rules/pr-proof.md");
    assert!(diff.contains("the pointed file is missing"), "{diff}");
    assert!(manifest.master.read_when_needed.is_empty());
    assert_kept(&f, &manifest, PR_POINTER);
    assert!(!f.setup.home.join(".wenlan/rules").exists());
}

#[test]
fn ux_skill_29_import_refuses_a_link_an_oversized_file_and_a_key_with_a_reason() {
    let (key_line, key) = RULE_CREDENTIALS[1];
    let mut pointers = vec![
        (
            "Before a large change: read `rules/big.md`",
            ".agents/rules/big.md",
        ),
        (
            "Before calling the API: read `rules/api.md`",
            ".agents/rules/api.md",
        ),
        (
            "Before coding: read ~/code/repo/docs/style.md",
            "~/code/repo/docs/style.md",
        ),
        (
            "Before a dotfile: read `.hidden/notes.md`",
            ".agents/.hidden/notes.md",
        ),
    ];
    if cfg!(unix) {
        pointers.push((
            "Before a release: read `rules/linked.md`",
            ".agents/rules/linked.md",
        ));
    }
    let shared: String = pointers
        .iter()
        .map(|(line, _)| format!("{line}\n"))
        .collect();
    let big = "x".repeat(64 * 1024 + 1);
    let api = format!("Call it like this.\n{key_line}\n");
    let f = pointing_fixture(
        &shared,
        "",
        &[
            (".agents/rules/big.md", &big),
            (".agents/rules/api.md", &api),
            (".agents/.hidden/notes.md", "Hidden.\n"),
            (".agents/notes/real.md", "Linked text.\n"),
        ],
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        f.setup.home.join(".agents/notes/real.md"),
        f.setup.home.join(".agents/rules/linked.md"),
    )
    .unwrap();

    let (plan, manifest) = bring_in(&f);
    let preview = serde_json::to_string(&plan).unwrap();
    assert!(!preview.contains(key), "the preview echoes a key");
    let mut expected = vec![
        (".agents/rules/big.md", "is larger than 64 KiB"),
        (".agents/rules/api.md", "looks like a key"),
        (
            "~/code/repo/docs/style.md",
            "outside the folders your rules come from",
        ),
        (
            ".hidden/notes.md",
            "outside the folders your rules come from",
        ),
    ];
    if cfg!(unix) {
        expected.push((".agents/rules/linked.md", "is a link"));
    }
    for (path, reason) in expected {
        let diff = skipped(&plan, path);
        assert!(
            diff.contains(reason) && diff.contains("stays in your rules"),
            "{diff}"
        );
    }
    assert!(manifest.master.read_when_needed.is_empty());
    for (line, _) in &pointers {
        assert_kept(&f, &manifest, line);
    }
    assert!(!f.setup.home.join(".wenlan/rules").exists());
    let stored = fs::read_to_string(f.setup.data.join(storage::MANIFEST)).unwrap();
    assert!(!stored.contains(key), "the store holds a key");
}

#[test]
fn ux_skill_29_import_leaves_no_home_path_in_item_text() {
    let f = pointing_fixture(
        "Before a pull request in ~/work: read `rules/pr-proof.md`\n",
        "",
        &[],
    );
    let body = format!(
        "Run ~/bin/check first.\nNotes live in /Users/ada/notes.md and `/home/ada/x.md`.\nThe proof script is {}/bin/proof.\n",
        f.setup.home.display()
    );
    fs::create_dir_all(f.setup.home.join(".agents/rules")).unwrap();
    f.write(".agents/rules/pr-proof.md", &body);
    let (_, manifest) = bring_in(&f);
    let item = &manifest.master.read_when_needed["pr-proof"];
    let delivered = f.text(".wenlan/rules/pr-proof.md");
    let home = f.setup.home.display().to_string();
    for text in [&item.when, &item.body, &delivered] {
        for leaked in ["~/", "/Users/", "/home/", home.as_str()] {
            assert!(!text.contains(leaked), "{leaked} in {text}");
        }
        assert!(
            text.contains(wenlan_core::rulesync_adopt::SCRUBBED_HOME_PATH),
            "{text}"
        );
    }
    assert!(
        item.body.contains("Run [home path] first."),
        "{}",
        item.body
    );
}

#[test]
fn ux_skill_29_import_follows_pointed_files_one_level_deep() {
    let nested = "Before a release: read `release.md`";
    let f = pointing_fixture(
        &format!("{PR_POINTER}\n"),
        "",
        &[
            (
                ".agents/rules/pr-proof.md",
                &format!("Show the proof.\n{nested}\n"),
            ),
            (".agents/rules/release.md", "Tag it.\n"),
        ],
    );
    let (plan, manifest) = bring_in(&f);
    let items = &manifest.master.read_when_needed;
    assert_eq!(items.keys().collect::<Vec<_>>(), ["pr-proof"]);
    assert!(items["pr-proof"].body.contains(nested), "{items:?}");
    assert!(
        !plan.files.iter().any(|file| file.path.contains("release")),
        "{plan:?}"
    );
    assert!(!f.setup.home.join(".wenlan/rules/release.md").exists());
}
