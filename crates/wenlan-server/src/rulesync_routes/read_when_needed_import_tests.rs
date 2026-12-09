// SPDX-License-Identifier: Apache-2.0
//! Bring in follows a rule line that points to a Markdown file (UX-SKILL-29).

use super::super::tests::{
    fixture_rule_renderer, fixture_skill_renderer, Fixture, CLAUDE, CODEX, RULE_CREDENTIALS,
    SHARED_RULES,
};
use super::*;
use wenlan_core::rulesync_personal::read_when_needed_pointer;
use wenlan_types::rulesync::{AdoptionPlan, AdoptionReadWhenNeeded, AdoptionTextDiff};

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
        put(&f, path, text.as_bytes());
    }
    f
}

fn put(f: &Fixture, path: &str, bytes: &[u8]) {
    let path = f.setup.home.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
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

fn pointer_code(code: &Code) -> bool {
    serde_json::to_string(code)
        .unwrap()
        .starts_with("\"pointed_file_")
}

/// The skip row for a pointed file: keyed by its home-relative path, with
/// the reason's own code and the line kept.
fn skipped<'a>(plan: &'a AdoptionPlan, path: &str, code: Code) -> &'a str {
    assert!(
        plan.skipped_files.iter().any(|file| file == path),
        "{path} in {plan:?}"
    );
    let row = plan
        .files
        .iter()
        .find(|file| file.path == path)
        .unwrap_or_else(|| panic!("{path} not in {plan:?}"));
    assert_eq!(row.notice_codes, [code], "{row:?}");
    assert!(row.diff.starts_with("Not brought in: "), "{}", row.diff);
    assert!(row.diff.contains("stays as written"), "{}", row.diff);
    assert!(!row.diff.contains("not managed"), "{}", row.diff);
    &row.diff
}

fn pointer_rows(plan: &AdoptionPlan) -> Vec<&wenlan_types::rulesync::AdoptionChange> {
    plan.files
        .iter()
        .filter(|file| file.notice_codes.iter().any(pointer_code))
        .collect()
}

fn no_pointer_rows(plan: &AdoptionPlan) {
    let rows = pointer_rows(plan);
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
fn ux_skill_29_import_preview_names_each_item_and_its_pointer_from_home() {
    let f = pointing_fixture(&lines(&[PR_POINTER]), "", &[PR_PROOF]);
    let plan = preview(&f);
    assert_eq!(
        plan.read_when_needed,
        [AdoptionReadWhenNeeded {
            name: "pr-proof".into(),
            when: "Before opening a pull request".into(),
            text: "Show the test output.\n".into(),
            path: ".wenlan/rules/pr-proof.md".into(),
        }]
    );
    assert!(
        plan.files
            .iter()
            .any(|file| file.path == plan.read_when_needed[0].path),
        "{plan:?}"
    );
    // The preview shows Wenlan's pointer line with the path from home.
    let home = f.setup.home.display().to_string();
    let shown = "+- Before opening a pull request, read ~/.wenlan/rules/pr-proof.md";
    for tool in [CLAUDE, CODEX] {
        let row = plan.files.iter().find(|file| file.path == tool).unwrap();
        assert!(row.diff.lines().any(|line| line == shown), "{}", row.diff);
        assert!(!row.diff.contains(&home), "{}", row.diff);
    }
    // The tool files still get the full path.
    bring_in(&f);
    let full = read_when_needed_pointer(
        "Before opening a pull request",
        &f.setup.home.join(read_when_needed_path("pr-proof")),
    );
    for tool in [CLAUDE, CODEX] {
        assert!(f.text(tool).contains(&full), "{}", f.text(tool));
    }
}

#[cfg(unix)]
#[test]
fn ux_skill_29_import_preview_shortens_the_pointer_in_a_linked_rule_file() {
    let f = pointing_fixture(&lines(&[PR_POINTER]), "", &[PR_PROOF]);
    let home = &f.setup.home;
    fs::rename(home.join(CLAUDE), home.join(".agents/claude.md")).unwrap();
    std::os::unix::fs::symlink("../.agents/claude.md", home.join(CLAUDE)).unwrap();
    let plan = preview(&f);
    let row = plan.files.iter().find(|file| file.path == CLAUDE).unwrap();
    let Some(AdoptionTextDiff::Extracted { diff }) = &row.text_diff else {
        panic!("a linked rule file shows its text diff: {row:?}");
    };
    let shown = "+- Before opening a pull request, read ~/.wenlan/rules/pr-proof.md";
    let home = home.display().to_string();
    for diff in [diff, &row.diff] {
        assert!(diff.lines().any(|line| line == shown), "{diff}");
        assert!(!diff.contains(&home), "{diff}");
    }
}

/// macOS and Windows homes ignore case: two spellings are one file.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn ux_skill_29_import_treats_two_spellings_of_one_file_as_one() {
    let f = pointing_fixture(
        &lines(&[PR_POINTER, "Before a release: read `rules/Release.md`"]),
        &lines(&[
            "Before opening a pull request: read ~/.agents/rules/PR-Proof.md",
            "Before a release: read ~/.agents/rules/release.md",
        ]),
        &[PR_PROOF],
    );
    let (plan, manifest) = bring_in(&f);
    assert_eq!(
        manifest.master.read_when_needed.keys().collect::<Vec<_>>(),
        ["pr-proof"]
    );
    let rows = pointer_rows(&plan);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].notice_codes, [Code::PointedFileMissing], "{rows:?}");
}

/// A pointed file brought in is delivered as a rule read when needed, so it
/// goes through the cards path like any other: an edit outside Wenlan waits
/// on a card and is never overwritten, and a line the person writes back into
/// a tool file is a card too, not dropped.
#[test]
fn ux_skill_29_an_imported_rule_edited_outside_wenlan_waits_on_a_card() {
    use super::super::tests::pullback_file;

    let f = pointing_fixture(&lines(&[PR_POINTER]), "", &[PR_PROOF]);
    bring_in(&f);
    let settled = f.sync_generated(&[]);
    assert!(
        settled.proposals.is_empty() && settled.blocked.is_empty(),
        "{settled:?}"
    );

    let body = ".wenlan/rules/pr-proof.md";
    fs::write(f.setup.home.join(body), "Show the evidence.\n").unwrap();
    let claude = f.text(CLAUDE);
    f.write(CLAUDE, &format!("{claude}{PR_POINTER}\n"));
    let report = f.sync_generated(&[]);
    let card = pullback_file(&report, body);
    assert_eq!(card.reason_code, Some(Code::ReadWhenNeededEdit), "{card:?}");
    assert!(card.diff.contains("+Show the evidence."), "{card:?}");
    let line = pullback_file(&report, CLAUDE);
    assert!(line.diff.contains(PR_POINTER), "{line:?}");
    // Nothing the person wrote is overwritten while the cards wait.
    assert_eq!(f.text(body), "Show the evidence.\n");
    assert!(f.text(CLAUDE).contains(PR_POINTER), "{}", f.text(CLAUDE));
    let manifest = f.setup.load().unwrap().unwrap();
    assert_eq!(
        manifest.master.read_when_needed["pr-proof"].body,
        "Show the test output.\n"
    );
}

/// Bring in syncs in the same request (UX-SKILL-38). The tool files it
/// writes carry the brought-in rule's pointer once and the part of rules for
/// one project once; when that sync fails, the next one catches up with no
/// card.
#[test]
fn ux_skill_29_bring_in_then_sync_keeps_the_pointer_and_the_space_part() {
    const RULE: &str = "Run the release checklist before tagging a version.";
    let generated = [wenlan_core::skill_grow::space_part_entry(&format!(
        "## Rules for one project\n\nProject Origin:\n- {RULE}\n"
    ))];
    for sync_fails in [false, true] {
        let f = pointing_fixture(&lines(&[PR_POINTER]), "", &[PR_PROOF]);
        let plan = preview(&f);
        let report = f
            .setup
            .adopt_then_sync(
                true,
                || {
                    f.setup
                        .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
                },
                || {
                    if sync_fails {
                        Err(anyhow::anyhow!("the tool folder is busy"))
                    } else {
                        Ok(f.sync_generated(&generated))
                    }
                },
            )
            .unwrap();
        if sync_fails {
            assert!(report.adopted_sync_pending().is_some(), "{report:?}");
            let later = f.sync_generated(&generated);
            assert!(
                later.blocked.is_empty() && later.proposals.is_empty(),
                "{later:?}"
            );
        } else {
            assert!(report.blocked.is_empty(), "{report:?}");
        }
        let pointer = read_when_needed_pointer(
            "Before opening a pull request",
            &f.setup.home.join(read_when_needed_path("pr-proof")),
        );
        for tool in [CLAUDE, CODEX] {
            let text = f.text(tool);
            assert_eq!(text.matches(&pointer).count(), 1, "{tool}: {text}");
            assert!(!text.contains(PR_POINTER), "{tool}: {text}");
        }
        assert_eq!(f.text(CODEX).matches(RULE).count(), 1, "{}", f.text(CODEX));
        assert_eq!(
            f.text(".wenlan/rules/pr-proof.md"),
            read_when_needed_file("Show the test output.\n")
        );
        assert!(f.setup.status().unwrap().proposals.is_empty());
    }
}

#[test]
fn ux_skill_29_import_follows_markdown_links_and_see_lines() {
    let pointers = [
        "Before a review: read [the review notes](rules/review.md)",
        "Before a release: see `rules/release.md` first.",
    ];
    let f = pointing_fixture(
        &lines(&pointers),
        "",
        &[
            (".agents/rules/review.md", "Check the diff.\n"),
            (".agents/rules/release.md", "Tag it.\n"),
        ],
    );
    let (plan, manifest) = bring_in(&f);
    no_pointer_rows(&plan);
    let items = &manifest.master.read_when_needed;
    assert_eq!(items.keys().collect::<Vec<_>>(), ["release", "review"]);
    assert_eq!(items["review"].when, "Before a review");
    assert_eq!(items["release"].when, "Before a release");
    for line in pointers {
        assert!(!f.text(CODEX).contains(line), "{}", f.text(CODEX));
    }
}

#[test]
fn ux_skill_29_import_flags_a_missing_pointed_file_and_keeps_its_line() {
    let f = pointing_fixture(&lines(&[PR_POINTER]), "", &[]);
    // An absolute pointer is still listed by its home-relative path.
    let absolute = format!(
        "Before a release: read {}",
        f.setup.home.join(".claude/rules/release.md").display()
    );
    f.write(
        CLAUDE,
        &format!("@~/.agents/AGENTS.md\nClaude only.\n{absolute}\n"),
    );
    let (plan, manifest) = bring_in(&f);
    let diff = skipped(&plan, ".agents/rules/pr-proof.md", Code::PointedFileMissing);
    assert!(diff.contains("the pointed file is missing"), "{diff}");
    skipped(&plan, ".claude/rules/release.md", Code::PointedFileMissing);
    let home = f.setup.home.display().to_string();
    for row in pointer_rows(&plan) {
        assert!(
            !row.path.starts_with('/') && !row.path.contains(&home),
            "{row:?}"
        );
        assert!(!row.diff.contains(&home), "{row:?}");
    }
    assert_no_items(&f, &manifest);
    assert_kept(&f, &manifest, PR_POINTER, &[CLAUDE, CODEX]);
    assert_kept(&f, &manifest, &absolute, &[CLAUDE]);
}

#[test]
fn ux_skill_29_import_refuses_a_link_an_oversized_file_and_a_key_with_a_reason() {
    let (key_line, key) = RULE_CREDENTIALS[1];
    let skills = if cfg!(any(target_os = "macos", windows)) {
        Code::PointedFileSkill
    } else {
        // Linux homes tell case apart: `SKILLS` is no skill folder.
        Code::PointedFileMissing
    };
    // macOS and Windows homes fold case: `.Hidden` and `.hidden` are one
    // folder, so both lines share the one row, under the spelling seen first.
    let dot_folder = if cfg!(any(target_os = "macos", windows)) {
        ".agents/.hidden/notes.md"
    } else {
        ".agents/.Hidden/notes.md"
    };
    let mut cases = vec![
        (
            "Before a large change: read `rules/big.md`",
            ".agents/rules/big.md",
            Code::PointedFileTooLarge,
        ),
        (
            "Before calling the API: read `rules/api.md`",
            ".agents/rules/api.md",
            Code::PointedFileKey,
        ),
        (
            "Before a dotfile: read `.hidden/notes.md`",
            ".agents/.hidden/notes.md",
            Code::PointedFileHidden,
        ),
        (
            "Before a dot folder: read `.Hidden/notes.md`",
            dot_folder,
            Code::PointedFileHidden,
        ),
        (
            "Before a short name: read `HIDDEN~1/notes.md`",
            ".agents/HIDDEN~1/notes.md",
            Code::PointedFilePathUnsupported,
        ),
        (
            "Before v2: read `rules/notes~v2.md`",
            ".agents/rules/notes~v2.md",
            Code::PointedFilePathUnsupported,
        ),
        (
            "Before a user: read ~user/x.md",
            ".agents/~user/x.md",
            Code::PointedFilePathUnsupported,
        ),
        (
            "Before a skill: read `SKILLS/review/notes.md`",
            ".agents/SKILLS/review/notes.md",
            skills,
        ),
        (
            "Before a Claude skill: read ~/.claude/skills/review/notes.md",
            ".claude/skills/review/notes.md",
            Code::PointedFileSkill,
        ),
    ];
    if cfg!(unix) {
        cases.push((
            "Before a release: read `rules/linked.md`",
            ".agents/rules/linked.md",
            Code::PointedFileLink,
        ));
        cases.push((
            "Before a review: read `linked/real.md`",
            ".agents/linked/real.md",
            Code::PointedFileLink,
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
            (".agents/HIDDEN~1/notes.md", "Short.\n"),
            (".agents/rules/notes~v2.md", "Version two.\n"),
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
    for (line, path, code) in &cases {
        skipped(&plan, path, *code);
        assert_kept(&f, &manifest, line, &[CLAUDE, CODEX]);
    }
    assert_no_items(&f, &manifest);
    let stored = fs::read_to_string(f.setup.data.join(storage::MANIFEST)).unwrap();
    assert!(!stored.contains(key), "the store holds a key");
}

#[test]
fn ux_skill_29_import_refuses_a_file_it_cannot_turn_into_an_item() {
    let long_when = "x".repeat(201);
    let long = format!("{long_when}: read `rules/long.md`");
    let cases = [
        (
            "Before nothing: read `rules/empty.md`",
            ".agents/rules/empty.md",
            Code::PointedFileEmpty,
        ),
        (
            "Before blank lines: read `rules/blank.md`",
            ".agents/rules/blank.md",
            Code::PointedFileEmpty,
        ),
        (
            long.as_str(),
            ".agents/rules/long.md",
            Code::PointedFileWhenTooLong,
        ),
        (
            "Before\ta tab: read `rules/tab.md`",
            ".agents/rules/tab.md",
            Code::PointedFileWhenControl,
        ),
        (
            "Before bytes: read `rules/binary.md`",
            ".agents/rules/binary.md",
            Code::PointedFileNotText,
        ),
        (
            "Before a folder: read `rules/folder.md`",
            ".agents/rules/folder.md",
            Code::PointedFileNotFile,
        ),
        (
            "Before notes: read `rules/笔记.md`",
            ".agents/rules/笔记.md",
            Code::PointedFileNameUnusable,
        ),
    ];
    let f = pointing_fixture(
        &lines(&cases.iter().map(|(line, _, _)| *line).collect::<Vec<_>>()),
        "",
        &[
            (".agents/rules/empty.md", ""),
            (".agents/rules/blank.md", "\n\n  \n"),
            (".agents/rules/long.md", "Long when.\n"),
            (".agents/rules/tab.md", "Tab when.\n"),
            (".agents/rules/笔记.md", "Notes.\n"),
        ],
    );
    put(&f, ".agents/rules/binary.md", b"\xff\xfe not text\n");
    fs::create_dir_all(f.setup.home.join(".agents/rules/folder.md")).unwrap();
    let (plan, manifest) = bring_in(&f);
    for (line, path, code) in cases {
        let diff = skipped(&plan, path, code);
        assert!(!diff.contains("`When:`") && !diff.contains(".."), "{diff}");
        assert_kept(&f, &manifest, line, &[CLAUDE, CODEX]);
    }
    assert_no_items(&f, &manifest);
}

#[test]
fn ux_skill_29_import_leaves_urls_project_files_and_other_folders_as_text() {
    let text_lines = [
        "Tip: read CONTRIBUTING.md",
        "Before a PR: read https://example.com/guide.md",
        "Before coding: read ~/code/repo/docs/style.md",
        "Before notes: read `../../Documents/notes.md`",
        "Before more notes: read `rules/../../Documents/notes.md`",
        "Before the tool file: read ~/.claude/CLAUDE.md",
        "Before a release: read ~/.claude/commands/release.md",
        "Before a review: read ~/.claude/agents/reviewer.md",
    ];
    let f = pointing_fixture(
        &lines(&text_lines),
        "",
        &[
            ("code/repo/docs/style.md", "Repo style.\n"),
            ("Documents/notes.md", "Private notes.\n"),
            (".claude/commands/release.md", "Release steps.\n"),
            (
                ".claude/agents/reviewer.md",
                "---\nname: reviewer\n---\nReview.\n",
            ),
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
        lines(&["Imported rule.", pointers[0]]).as_bytes(),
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
    // The file is brought in under the first line; the second stays valid.
    no_pointer_rows(&plan);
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
    skipped(&plan, ".claude/notes.md", Code::PointedFileNameTaken);
    skipped(&plan, ".agents/rules/pr-proof.md", Code::PointedFileExists);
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
    put(&f, gemini, lines(&["Gemini only.", pointer]).as_bytes());
    put(&f, ".gemini/rules/review.md", b"Review notes.\n");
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

/// Claude keeps its own version of its rule file (UX-SKILL-37) with a rule
/// line pointing to a Markdown file that exists. Returns Claude's bytes.
fn keep_claude_with_a_pointer(f: &Fixture) -> Vec<u8> {
    use super::super::tests::{pullback_file, review_file};
    use wenlan_types::rulesync::PullbackAction;

    put(
        f,
        ".claude/rules/deploy.md",
        b"Check the dashboard first.\n",
    );
    let own = lines(&["@~/.agents/AGENTS.md", "Claude only.", DEPLOY_POINTER]);
    f.write(CLAUDE, &own);
    let card = pullback_file(&f.sync_generated(&[]), CLAUDE);
    let kept = review_file(f, &card, PullbackAction::ToolOnly, None).unwrap();
    assert!(kept.blocked.is_empty(), "{kept:?}");
    let manifest = f.setup.load().unwrap().unwrap();
    assert!(
        manifest.master.kept_own_rule_files.contains("claudecode"),
        "{:?}",
        manifest.master.kept_own_rule_files
    );
    assert_eq!(f.text(CLAUDE), own);
    fs::read(f.setup.home.join(CLAUDE)).unwrap()
}

/// A full Bring in after the first one (here, for a tool added later) never
/// reads a file a tool keeps as its own version, so its pointer lines are
/// not followed.
#[test]
fn ux_skill_29_a_tool_keeping_its_own_file_is_never_scanned_for_pointers() {
    let f = pointing_fixture("", "", &[]);
    bring_in(&f);
    let claude = keep_claude_with_a_pointer(&f);
    let gemini = personal_target("geminicli").unwrap().rules.destination;
    put(&f, gemini, b"Gemini only.\n");

    let plan = preview(&f);
    assert!(plan.read_when_needed.is_empty(), "{plan:?}");
    no_pointer_rows(&plan);
    assert!(
        !plan
            .files
            .iter()
            .any(|file| file.path == CLAUDE || file.path.starts_with(".wenlan")),
        "{plan:?}"
    );
    f.setup
        .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
        .unwrap();
    let manifest = f.setup.load().unwrap().unwrap();
    assert_no_items(&f, &manifest);
    assert!(manifest.master.kept_own_rule_files.contains("claudecode"));
    assert_eq!(fs::read(f.setup.home.join(CLAUDE)).unwrap(), claude);
}

/// "Use the shared rules again" reads the kept file with the saved shared
/// rules, as a later Bring in does: its pointer line stays a rule as written.
#[test]
fn ux_skill_29_using_the_shared_rules_again_does_not_follow_pointers() {
    let f = pointing_fixture("", "", &[]);
    bring_in(&f);
    keep_claude_with_a_pointer(&f);
    let only = ("claudecode", &crate::skill_grow::tfl(&[]));

    let plan = f
        .setup
        .preview_adoption_of(Some(only), fixture_rule_renderer, fixture_skill_renderer)
        .unwrap();
    assert!(plan.read_when_needed.is_empty(), "{plan:?}");
    no_pointer_rows(&plan);
    assert_eq!(plan.files.len(), 1, "only Claude's rule file: {plan:?}");
    assert_eq!(plan.files[0].path, CLAUDE, "{plan:?}");
    f.setup
        .adopt_of(
            Some(only),
            &plan.token,
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    let manifest = f.setup.load().unwrap().unwrap();
    assert!(manifest.master.kept_own_rule_files.is_empty());
    assert_no_items(&f, &manifest);
    assert_kept(&f, &manifest, DEPLOY_POINTER, &[CLAUDE]);
    assert_eq!(
        f.text(".claude/rules/deploy.md"),
        "Check the dashboard first.\n"
    );
}

/// "Use the shared rules again" shows a saved item's pointer from home too.
#[test]
fn ux_skill_29_using_the_shared_rules_again_shortens_a_saved_pointer() {
    let f = pointing_fixture("", "", &[]);
    bring_in(&f);
    keep_claude_with_a_pointer(&f);
    // A read-when-needed item saved later, which Claude's own file lacks.
    let mut manifest = f.setup.load().unwrap().unwrap();
    manifest.master.read_when_needed.insert(
        "pr-proof".into(),
        wenlan_core::rulesync_personal::ReadWhenNeeded::parse_document(
            "When: Before opening a pull request\n\nShow the test output.\n",
        )
        .unwrap(),
    );
    {
        let _lock = f.setup.lock().unwrap();
        f.setup.save(&manifest).unwrap();
    }
    let only = ("claudecode", &crate::skill_grow::tfl(&[]));

    let plan = f
        .setup
        .preview_adoption_of(Some(only), fixture_rule_renderer, fixture_skill_renderer)
        .unwrap();
    let row = plan.files.iter().find(|file| file.path == CLAUDE).unwrap();
    let shown = "+- Before opening a pull request, read ~/.wenlan/rules/pr-proof.md";
    assert!(row.diff.lines().any(|line| line == shown), "{}", row.diff);
    assert!(
        !row.diff.contains(&f.setup.home.display().to_string()),
        "{}",
        row.diff
    );
}

#[test]
fn ux_skill_29_import_leaves_no_home_path_in_item_text() {
    let f = pointing_fixture(
        "Before a pull request in /Users/ada/work: read `rules/pr-proof.md`\n",
        "",
        &[],
    );
    let body = format!(
        "Run ~/bin/check first.\nNotes live in /Users/ada/notes.md and `/home/ada/x.md`.\nWSL: /mnt/c/Users/ada/y and file:///Users/ada/z.md, -I/root/include.\nThe proof script is {}/bin/proof.\nThe guide is https://example.com/home/ada/guide.\n",
        f.setup.home.display()
    );
    put(&f, ".agents/rules/pr-proof.md", body.as_bytes());
    let (_, manifest) = bring_in(&f);
    let item = &manifest.master.read_when_needed["pr-proof"];
    let delivered = f.text(".wenlan/rules/pr-proof.md");
    let home = f.setup.home.display().to_string();
    // The fixture home is `<temp>/home`: ada's folders are someone else's.
    assert_eq!(
        item.when,
        "Before a pull request in [another home folder]/work"
    );
    for text in [&item.body, &delivered] {
        for leaked in ["/Users/", "/home/ada/x", "/root", home.as_str()] {
            assert!(!text.contains(leaked), "{leaked} in {text}");
        }
        for kept in [
            "Run ~/bin/check first.",
            "Notes live in [another home folder]/notes.md and `[another home folder]/x.md`.",
            "WSL: [another home folder]/y and [another home folder]/z.md, -I[another home folder]/include.",
            "The proof script is ~/bin/proof.",
            "https://example.com/home/ada/guide",
        ] {
            assert!(text.contains(kept), "{kept} in {text}");
        }
    }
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

/// The shapes people write in an "on-demand" section: a comma before
/// "read", two pointers on one line, and a sentence after the pointer.
#[test]
fn ux_skill_29_import_follows_comma_lines_every_pointer_on_a_line_and_keeps_other_sentences() {
    let comma = "- Before multi-step work, unattended work, or a new check, read `rules/loop.md`.";
    let two = "- Before picking a team, read `rules/routing.md`. Before a cross-family route, read `rules/acpx.md`.";
    let trailing = "- Before shell pipelines: read `rules/evidence.md`. Reading an exit-code field alone does not need it.";
    let after_comma =
        "- Before a merge review, read `rules/review.md`. Small edits reuse the last direction.";
    let f = pointing_fixture(
        &lines(&[comma, two, trailing, after_comma]),
        "",
        &[
            (".agents/rules/loop.md", "Prove it first.\n"),
            (".agents/rules/routing.md", "Pick the cheapest lane.\n"),
            (".agents/rules/acpx.md", "Run it unsandboxed.\n"),
            (".agents/rules/evidence.md", "Check each exit status.\n"),
            (".agents/rules/review.md", "Look at the render.\n"),
        ],
    );
    let (plan, manifest) = bring_in(&f);
    no_pointer_rows(&plan);
    let items = &manifest.master.read_when_needed;
    assert_eq!(
        items.keys().collect::<Vec<_>>(),
        ["acpx", "evidence", "loop", "review", "routing"],
        "{items:?}"
    );
    assert_eq!(
        items["loop"].when,
        "Before multi-step work, unattended work, or a new check"
    );
    assert_eq!(items["routing"].when, "Before picking a team");
    assert_eq!(items["acpx"].when, "Before a cross-family route");
    assert_eq!(items["evidence"].when, "Before shell pipelines");
    assert_eq!(items["review"].when, "Before a merge review");
    // The sentences after a pointer stay where the person wrote them.
    assert_kept(
        &f,
        &manifest,
        "- Reading an exit-code field alone does not need it.\n",
        &[CLAUDE, CODEX],
    );
    assert_kept(
        &f,
        &manifest,
        "- Small edits reuse the last direction.\n",
        &[CLAUDE, CODEX],
    );
    let stored = std::iter::once(&manifest.master.shared).chain(manifest.master.overlays.values());
    for text in stored {
        assert!(!text.contains("rules/"), "{text}");
        assert!(!text.contains("Before picking a team"), "{text}");
    }
}

#[test]
fn ux_skill_29_import_leaves_ordinary_comma_sentences_as_text() {
    let lines_kept = [
        "The guide says, read `rules/pr-proof.md` later.",
        "Before a PR, read the proof notes in rules/pr-proof.md.",
        "Invoke it only when asked; then read `rules/pr-proof.md`.",
    ];
    let f = pointing_fixture(&lines(&lines_kept), "", &[PR_PROOF]);
    let (plan, manifest) = bring_in(&f);
    no_pointer_rows(&plan);
    assert_no_items(&f, &manifest);
    for line in lines_kept {
        assert_kept(&f, &manifest, line, &[CLAUDE, CODEX]);
    }
}

#[test]
fn ux_skill_29_import_keeps_the_sentence_after_a_followed_pointer() {
    let line = "- Before shell pipelines: read `rules/evidence.md`. Reading an exit-code field alone does not need it.";
    let f = pointing_fixture(
        &lines(&[line]),
        "",
        &[(".agents/rules/evidence.md", "Check each exit status.\n")],
    );
    let (plan, manifest) = bring_in(&f);
    no_pointer_rows(&plan);
    assert_eq!(
        manifest.master.read_when_needed["evidence"].when,
        "Before shell pipelines"
    );
    assert_kept(
        &f,
        &manifest,
        "\n- Reading an exit-code field alone does not need it.\n",
        &[CLAUDE, CODEX],
    );
}

/// Rules brought in before pointed files were followed kept their pointer
/// lines as text. Status names each line whose file a tool cannot find, and
/// says when Wenlan already keeps that file, so the person can act.
#[test]
fn ux_skill_29_status_names_saved_pointer_lines_that_lead_nowhere() {
    let kept_line = "- Before a design review: read `rules/design-review.md`.";
    let lost_line = "- Before shell pipelines: read `rules/evidence.md`.";
    // Claude's own folder has the evidence file; Codex's does not.
    let f = pointing_fixture(
        &lines(&[kept_line, lost_line]),
        "",
        &[(".claude/rules/evidence.md", "Check each exit status.\n")],
    );
    let (_, mut manifest) = bring_in(&f);
    assert_kept(&f, &manifest, kept_line, &[CLAUDE, CODEX]);
    assert_kept(&f, &manifest, lost_line, &[CLAUDE, CODEX]);
    let quiet = f.setup.status().unwrap();
    let notes = quiet.notes.join("\n");
    assert!(
        notes.contains("`rules/design-review.md` (for Claude Code, Codex)")
            && notes.contains("`rules/evidence.md` (for Codex)")
            && notes.contains("ask your AI tool to bring it in as a rule read when needed"),
        "{notes}"
    );
    assert!(!notes.contains("already keeps"), "{notes}");

    // An item of that name was added by hand later: the line is a leftover.
    manifest.master.read_when_needed.insert(
        "design-review".into(),
        wenlan_core::rulesync_personal::ReadWhenNeeded::parse_document(
            "When: Before a design review\n\nLook at the render.\n",
        )
        .unwrap(),
    );
    f.setup.save(&manifest).unwrap();
    let notes = f.setup.status().unwrap().notes;
    let leftover = notes
        .iter()
        .find(|note| note.contains("already keeps"))
        .unwrap_or_else(|| panic!("{notes:?}"));
    assert!(leftover.contains("`rules/design-review.md`"), "{leftover}");
    assert!(!leftover.contains("evidence"), "{leftover}");
    // Only the person's own status says it; nothing changes on disk.
    let ai = f.setup.status_for_caller(false).unwrap().notes.join("\n");
    assert!(!ai.contains("point to a file"), "{ai}");

    // Once the files are there for every tool, the notes are gone.
    put(&f, ".codex/rules/evidence.md", b"Check each exit status.\n");
    put(&f, ".claude/rules/design-review.md", b"Look.\n");
    put(&f, ".codex/rules/design-review.md", b"Look.\n");
    let notes = f.setup.status().unwrap().notes.join("\n");
    assert!(!notes.contains("point to a file"), "{notes}");
}
