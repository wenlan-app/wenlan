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
const PR_PROOF: (&str, &str) = (".agents/rules/pr-proof.md", "Show the test output.\n");

/// The usual fake home: shared rules Claude imports and Codex copies, plus
/// `shared` lines in both, `claude` lines in Claude's file only, and `files`.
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
        put(&f, path, text);
    }
    f
}

fn put(f: &Fixture, path: &str, text: &str) {
    let path = f.setup.home.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn lines(lines: &[&str]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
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

/// The skip row for a pointed file: its reason, with the line kept.
fn skipped<'a>(plan: &'a AdoptionPlan, path: &str) -> &'a str {
    assert!(
        plan.skipped_files.iter().any(|file| file == path),
        "{plan:?}"
    );
    let row = plan
        .files
        .iter()
        .find(|file| file.path == path)
        .unwrap_or_else(|| panic!("{path} not in {plan:?}"));
    assert_eq!(row.notice_codes, [Code::PointedFileKept], "{row:?}");
    assert!(row.diff.starts_with("Not brought in: "), "{}", row.diff);
    assert!(!row.diff.contains("not managed"), "{}", row.diff);
    &row.diff
}

fn no_pointer_rows(plan: &AdoptionPlan) {
    let rows: Vec<_> = plan
        .files
        .iter()
        .filter(|file| file.notice_codes.contains(&Code::PointedFileKept))
        .collect();
    assert!(rows.is_empty(), "{rows:?}");
}

fn assert_kept(f: &Fixture, manifest: &Manifest, line: &str, tools: &[&str]) {
    let stored = std::iter::once(&manifest.master.shared).chain(manifest.master.overlays.values());
    assert!(stored.into_iter().any(|text| text.contains(line)), "{line}");
    for tool in tools {
        assert!(f.text(tool).contains(line), "{tool}: {}", f.text(tool));
    }
}

fn assert_no_items(f: &Fixture, manifest: &Manifest) {
    assert!(
        manifest.master.read_when_needed.is_empty(),
        "{:?}",
        manifest.master.read_when_needed
    );
    assert!(!f.setup.home.join(".wenlan/rules").exists());
}

#[test]
fn ux_skill_29_import_turns_two_pointed_files_into_read_when_needed_items() {
    let f = pointing_fixture(
        &lines(&[PR_POINTER]),
        &lines(&[DEPLOY_POINTER]),
        &[
            PR_PROOF,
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
    let f = pointing_fixture(&lines(&[PR_POINTER]), "", &[]);
    let (plan, manifest) = bring_in(&f);
    let diff = skipped(&plan, ".agents/rules/pr-proof.md");
    assert!(diff.contains("the pointed file is missing"), "{diff}");
    assert_no_items(&f, &manifest);
    assert_kept(&f, &manifest, PR_POINTER, &[CLAUDE, CODEX]);
}

#[test]
fn ux_skill_29_import_refuses_a_link_an_oversized_file_and_a_key_with_a_reason() {
    let (key_line, key) = RULE_CREDENTIALS[1];
    let mut cases = vec![
        (
            "Before a large change: read `rules/big.md`",
            ".agents/rules/big.md",
            "is larger than 64 KiB",
        ),
        (
            "Before calling the API: read `rules/api.md`",
            ".agents/rules/api.md",
            "looks like a key",
        ),
        (
            "Before a dotfile: read `.hidden/notes.md`",
            ".hidden/notes.md",
            "hidden",
        ),
        (
            "Before a dot folder: read `.Hidden/notes.md`",
            ".Hidden/notes.md",
            "hidden",
        ),
        (
            "Before a short name: read `HIDDEN~1/notes.md`",
            "HIDDEN~1/notes.md",
            "hidden",
        ),
        (
            "Before a skill: read `SKILLS/review/notes.md`",
            "SKILLS/review/notes.md",
            "belongs to a skill",
        ),
        (
            "Before a Claude skill: read ~/.claude/skills/review/notes.md",
            "~/.claude/skills/review/notes.md",
            "belongs to a skill",
        ),
    ];
    if cfg!(unix) {
        cases.push((
            "Before a release: read `rules/linked.md`",
            ".agents/rules/linked.md",
            "is a link",
        ));
        cases.push((
            "Before a review: read `linked/real.md`",
            ".agents/linked/real.md",
            "inside a linked folder",
        ));
    }
    let shared = lines(&cases.iter().map(|(line, _, _)| *line).collect::<Vec<_>>());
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
            (".claude/skills/review/notes.md", "Skill notes.\n"),
        ],
    );
    #[cfg(unix)]
    {
        let home = &f.setup.home;
        std::os::unix::fs::symlink(
            home.join(".agents/notes/real.md"),
            home.join(".agents/rules/linked.md"),
        )
        .unwrap();
        std::os::unix::fs::symlink(home.join(".agents/notes"), home.join(".agents/linked"))
            .unwrap();
    }

    let (plan, manifest) = bring_in(&f);
    let preview = serde_json::to_string(&plan).unwrap();
    assert!(!preview.contains(key), "the preview echoes a key");
    for (line, path, reason) in &cases {
        let diff = skipped(&plan, path);
        assert!(
            diff.contains(reason) && diff.contains("stays in your rules"),
            "{diff}"
        );
        assert_kept(&f, &manifest, line, &[CLAUDE, CODEX]);
    }
    assert_no_items(&f, &manifest);
    let stored = fs::read_to_string(f.setup.data.join(storage::MANIFEST)).unwrap();
    assert!(!stored.contains(key), "the store holds a key");
}

#[test]
fn ux_skill_29_import_leaves_urls_project_files_and_other_folders_as_text() {
    let text_lines = [
        "Tip: read CONTRIBUTING.md",
        "Before a PR: read https://example.com/guide.md",
        "Before coding: read ~/code/repo/docs/style.md",
        "Before notes: read `../../Documents/notes.md`",
        "Before more notes: read `rules/../../Documents/notes.md`",
        "Before the tool file: read ~/.CLAUDE/claude.md",
    ];
    let f = pointing_fixture(
        &lines(&text_lines),
        "",
        &[
            ("code/repo/docs/style.md", "Repo style.\n"),
            ("Documents/notes.md", "Private notes.\n"),
        ],
    );
    let (plan, manifest) = bring_in(&f);
    no_pointer_rows(&plan);
    assert_no_items(&f, &manifest);
    for line in text_lines {
        assert_kept(&f, &manifest, line, &[CLAUDE, CODEX]);
    }
}

#[test]
fn ux_skill_29_import_does_not_open_the_folder_of_a_claude_import() {
    // An `@~/Documents/…` import is read, but Documents is no rule folder.
    let f = pointing_fixture("", "", &[("Documents/other.md", "Other notes.\n")]);
    let pointers = [
        "Before notes: read `other.md`",
        "Before more: read ~/Documents/other.md",
    ];
    put(
        &f,
        "Documents/notes.md",
        &lines(&["Imported rule.", pointers[0]]),
    );
    f.write(
        CLAUDE,
        &format!(
            "@~/.agents/AGENTS.md\n@~/Documents/notes.md\nClaude only.\n{}",
            lines(&pointers[1..])
        ),
    );
    let (plan, manifest) = bring_in(&f);
    no_pointer_rows(&plan);
    assert_no_items(&f, &manifest);
    for line in pointers {
        assert_kept(&f, &manifest, line, &[CLAUDE]);
    }
}

#[test]
fn ux_skill_29_import_resolves_an_imported_files_pointer_from_that_files_folder() {
    let f = pointing_fixture(
        "",
        "@rules/extra.md\n",
        &[
            (
                ".claude/rules/extra.md",
                "Before deploying: read `deploy.md`\n",
            ),
            (".claude/rules/deploy.md", "Deploy from the rules folder.\n"),
            (".claude/deploy.md", "The wrong file.\n"),
        ],
    );
    let (_, manifest) = bring_in(&f);
    let item = &manifest.master.read_when_needed["deploy"];
    assert_eq!(item.body, "Deploy from the rules folder.\n");
    assert_eq!(item.when, "Before deploying");
    assert!(
        !f.text(CLAUDE).contains("read `deploy.md`"),
        "{}",
        f.text(CLAUDE)
    );
}

#[test]
fn ux_skill_29_import_brings_in_a_file_pointed_from_shared_and_a_tool_once() {
    let f = pointing_fixture(
        &lines(&[PR_POINTER]),
        "Before opening a pull request: read ~/.agents/rules/pr-proof.md\n",
        &[PR_PROOF],
    );
    let (plan, manifest) = bring_in(&f);
    no_pointer_rows(&plan);
    let items = &manifest.master.read_when_needed;
    assert_eq!(items.keys().collect::<Vec<_>>(), ["pr-proof"]);
    assert!(items["pr-proof"].only.is_empty(), "{items:?}");
    let claude = f.text(CLAUDE);
    assert!(
        !claude.contains(PR_POINTER) && !claude.contains("~/.agents/rules"),
        "{claude}"
    );
}

#[test]
fn ux_skill_29_import_keeps_a_second_pointer_with_a_different_when() {
    let other = "Before a release: read ~/.agents/rules/pr-proof.md";
    let f = pointing_fixture(&lines(&[PR_POINTER]), &lines(&[other]), &[PR_PROOF]);
    let (plan, manifest) = bring_in(&f);
    let diff = skipped(&plan, ".agents/rules/pr-proof.md");
    assert!(diff.contains("different \"when\""), "{diff}");
    let items = &manifest.master.read_when_needed;
    assert_eq!(items["pr-proof"].when, "Before opening a pull request");
    assert_kept(&f, &manifest, other, &[CLAUDE]);
}

#[test]
fn ux_skill_29_import_refuses_a_name_taken_by_another_file_or_already_on_disk() {
    let pointers = [
        "Before a note: read `rules/notes.md`",
        "Before another note: read ~/.claude/notes.md",
        PR_POINTER,
    ];
    let f = pointing_fixture(
        &lines(&[pointers[0], pointers[2]]),
        &lines(&[pointers[1]]),
        &[
            (".agents/rules/notes.md", "Shared notes.\n"),
            (".claude/notes.md", "Claude notes.\n"),
            PR_PROOF,
            (".wenlan/rules/pr-proof.md", "Someone else's file.\n"),
        ],
    );
    let (plan, manifest) = bring_in(&f);
    let diff = skipped(&plan, ".claude/notes.md");
    assert!(diff.contains("same name as another pointed file"), "{diff}");
    let diff = skipped(&plan, ".agents/rules/pr-proof.md");
    assert!(diff.contains("already at its Wenlan path"), "{diff}");
    let items = &manifest.master.read_when_needed;
    assert_eq!(items.keys().collect::<Vec<_>>(), ["notes"]);
    assert_eq!(items["notes"].body, "Shared notes.\n");
    assert_kept(&f, &manifest, pointers[1], &[CLAUDE]);
    assert_kept(&f, &manifest, PR_POINTER, &[CLAUDE, CODEX]);
    assert_eq!(
        f.text(".wenlan/rules/pr-proof.md"),
        "Someone else's file.\n"
    );
}

#[test]
fn ux_skill_29_import_adding_a_tool_later_keeps_its_pointer_lines() {
    let f = pointing_fixture("", "", &[]);
    bring_in(&f);
    let gemini = personal_target("geminicli").unwrap().rules.destination;
    let pointer = "Before a review: read `rules/review.md`";
    put(&f, gemini, &lines(&["Gemini only.", pointer]));
    put(&f, ".gemini/rules/review.md", "Review notes.\n");
    let plan = preview(&f);
    assert!(
        !plan
            .files
            .iter()
            .any(|file| file.path.starts_with(".wenlan")),
        "{plan:?}"
    );
    no_pointer_rows(&plan);
    f.setup
        .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
        .unwrap();
    let manifest = f.setup.load().unwrap().unwrap();
    assert_no_items(&f, &manifest);
    assert_kept(&f, &manifest, pointer, &[gemini]);
}

#[test]
fn ux_skill_29_import_leaves_no_home_path_in_item_text() {
    let f = pointing_fixture(
        "Before a pull request in ~/work: read `rules/pr-proof.md`\n",
        "",
        &[],
    );
    let body = format!(
        "Run ~/bin/check first.\nNotes live in /Users/ada/notes.md and `/home/ada/x.md`.\nWSL: /mnt/c/Users/ada/y and file:///Users/ada/z.md, -I/root/include.\nThe proof script is {}/bin/proof.\n",
        f.setup.home.display()
    );
    put(&f, ".agents/rules/pr-proof.md", &body);
    let (_, manifest) = bring_in(&f);
    let item = &manifest.master.read_when_needed["pr-proof"];
    let delivered = f.text(".wenlan/rules/pr-proof.md");
    let home = f.setup.home.display().to_string();
    for text in [&item.when, &item.body, &delivered] {
        for leaked in ["~/", "/Users/", "/home/", "/root", "ada", home.as_str()] {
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
        &lines(&[PR_POINTER]),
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
