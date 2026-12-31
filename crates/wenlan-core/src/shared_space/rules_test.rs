// SPDX-License-Identifier: Apache-2.0
use super::*;

const SHARED: Part = Part::Layer(PersonalRuleLayer::Shared);

fn when(name: &str) -> Part {
    Part::Layer(PersonalRuleLayer::ReadWhenNeeded { name: name.into() })
}

/// One of the person's computers: its own rules, one folder with the others.
struct Computer {
    settings: ShareSettings,
    folder: std::path::PathBuf,
    rules: Texts,
    held: AllHeld,
    stay: Vec<NotSynced>,
}

impl Computer {
    fn new(folder: &Path, name: &str) -> Self {
        Self {
            settings: serde_json::from_value(serde_json::json!({
                "member_id": name, "member_name": name, "folder": folder,
            }))
            .unwrap(),
            folder: folder.to_path_buf(),
            rules: Texts::new(),
            held: AllHeld::new(),
            stay: Vec::new(),
        }
    }

    fn with(mut self, text: &str) -> Self {
        self.set(SHARED, text);
        self
    }

    fn set(&mut self, part: Part, text: &str) {
        self.rules.insert(part, text.into());
    }

    fn look(&mut self) -> Texts {
        self.stay.clear();
        pass(
            &self.settings,
            &self.folder,
            Some(&self.rules),
            &BTreeSet::new(),
            &mut self.held,
            &mut self.stay,
        )
        .unwrap()
    }

    /// A pass whose changes reach the rules here.
    fn sync(&mut self) {
        let take = self.look();
        self.rules.extend(take);
    }

    fn shared(&self) -> &str {
        self.rules.get(&SHARED).map_or("", String::as_str)
    }
}

/// Every file under `folder`, named from it.
fn all_files(folder: &Path) -> Vec<std::path::PathBuf> {
    let (mut found, mut todo) = (Vec::new(), vec![folder.to_path_buf()]);
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            if entry.path().is_dir() {
                todo.push(entry.path());
            } else {
                found.push(entry.path().strip_prefix(folder).unwrap().to_path_buf());
            }
        }
    }
    found
}

fn files(folder: &Path) -> usize {
    all_files(folder).len()
}

/// Sync both until nothing moves: they must agree, and soon.
fn settle(a: &mut Computer, b: &mut Computer) {
    for _ in 0..3 {
        a.sync();
        b.sync();
    }
    let written = files(&a.folder);
    assert!(a.look().is_empty() && b.look().is_empty(), "still moving");
    assert_eq!(files(&a.folder), written, "a quiet pass writes nothing");
    assert_eq!(a.rules, b.rules);
}

#[test]
fn a_new_computer_gets_every_rule_and_later_edits_and_removals() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with("- Reply in English\n- Use pnpm\n");
    mac.set(when("release"), "When: Before a release\n\nAsk first.\n");
    let mut pc = Computer::new(dir.path(), "pc");
    settle(&mut mac, &mut pc);
    assert_eq!(pc.shared(), "- Reply in English\n- Use pnpm\n");

    pc.set(SHARED, "- Reply in English\n");
    pc.set(when("release"), "");
    settle(&mut mac, &mut pc);
    assert_eq!(mac.shared(), "- Reply in English\n");
    assert_eq!(mac.rules[&when("release")], "");
}

#[test]
fn a_computer_with_rules_of_its_own_keeps_them_beside_the_librarys() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with(
        "# Rules\n- Reply in English\n\n## Work\n\n- Use pnpm\n\n## Home\n\n- Metric units\n",
    );
    let mut pc = Computer::new(dir.path(), "pc")
        .with("- Reply in English\n- No emoji\n\n## Work\n\n- Ask before a push\n\n## Windows\n\nUse PowerShell.\n");
    settle(&mut mac, &mut pc);
    assert_eq!(
        mac.shared(),
        "# Rules\n- Reply in English\n- No emoji\n\n## Work\n\n- Use pnpm\n- Ask before a push\n\n\
         ## Home\n\n- Metric units\n\n## Windows\n\nUse PowerShell.\n"
    );
}

#[test]
fn ux_sign_12_rules_changed_on_both_computers_come_together() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with("- One\n- Two\n- Three\n");
    let mut pc = Computer::new(dir.path(), "pc");
    settle(&mut mac, &mut pc);

    // Each changes another line.
    mac.set(SHARED, "- One, always\n- Two\n- Three\n");
    pc.set(SHARED, "- One\n- Two\n");
    settle(&mut mac, &mut pc);
    assert_eq!(mac.shared(), "- One, always\n- Two\n");

    // Both change the same line, and both add one at the end.
    mac.set(SHARED, "- One, always\n- Two on the Mac\n- Four\n");
    pc.set(SHARED, "- One, always\n- Two on the PC\n- Five\n");
    settle(&mut mac, &mut pc);
    for line in ["always", "on the Mac", "on the PC", "- Four", "- Five"] {
        assert_eq!(
            mac.shared().matches(line).count(),
            1,
            "{line}: {}",
            mac.shared()
        );
    }
    assert!(!mac.shared().contains("- Two\n"));

    // One removes a rule the other changed: the change stays.
    mac.set(when("x"), "When: Now\n\nA.\n");
    settle(&mut mac, &mut pc);
    mac.set(when("x"), "");
    pc.set(when("x"), "When: Now\n\nB.\n");
    settle(&mut mac, &mut pc);
    assert_eq!(mac.rules[&when("x")], "When: Now\n\nB.\n");
}

#[test]
fn the_same_words_under_another_heading_are_another_rule() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with("# Work\n- Ask first\n");
    let mut pc =
        Computer::new(dir.path(), "pc").with("# Work\n- Ask first\n\n# Home\n- Ask first\n");
    settle(&mut mac, &mut pc);
    let text = mac.shared();
    assert_eq!(text.matches("- Ask first").count(), 2, "{text}");
    assert!(text.contains("# Home\n\n- Ask first\n"), "{text}");
}

#[test]
fn a_rule_keeps_all_its_headings_and_a_title_that_says_something_else() {
    let (work, home) = (
        "## Repo A\n### Tests\n- pnpm test\n",
        "\n## Repo B\n### Tests\n",
    );
    let mine = format!("{work}{home}- pnpm test\n- cargo test\n");
    let text = joined(&SHARED, "", work, &mine).unwrap();
    let under_b = text.split_once("## Repo B").unwrap().1;
    for rule in ["### Tests", "- pnpm test", "- cargo test"] {
        assert!(under_b.contains(rule), "{rule}: {text}");
    }
    assert_eq!(text.matches("pnpm").count(), 2, "{text}");
    // A missing heading goes into the section it belongs in.
    let more = "## Repo A\n### Lint\n- clippy\n";
    assert_eq!(
        joined(&SHARED, "", &mine, more).unwrap(),
        "## Repo A\n### Tests\n- pnpm test\n\n### Lint\n\n- clippy\n\n## Repo B\n### Tests\n\
         - pnpm test\n- cargo test\n"
    );
    let text = joined(
        &SHARED,
        "",
        "# On the Mac\n- zsh\n",
        "# On Windows\n- pwsh\n",
    )
    .unwrap();
    assert_eq!(text, "# On the Mac\n- zsh\n\n# On Windows\n\n- pwsh\n");
}

#[test]
fn when_a_rule_applies_and_what_it_says_are_put_together_apart() {
    let when = |applies: &str, text: &str| format!("When: {applies}\n\n{text}\n");
    let (base, theirs) = (when("Now", "PX"), when("Now", "PX, Mac"));
    let text = joined(&self::when("x"), &base, &theirs, &when("Later", "PX, PC")).unwrap();
    assert_eq!(text, "When: Later\n\nPX, Mac\n\nPX, PC\n");
    let theirs = when("Soon", "PX");
    let text = joined(&self::when("x"), &base, &theirs, &when("Later", "PY")).unwrap();
    assert_eq!(text, "When: Later; Soon\n\nPY\n");
}

#[test]
fn ux_sign_12_two_answers_to_when_a_rule_applies_both_stay() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    let rule = |applies: &str| format!("When: {applies}\n\nPX.\n");
    mac.set(when("x"), &rule("Before a merge"));
    settle(&mut mac, &mut pc);
    mac.set(when("x"), &rule("Before a release"));
    pc.set(when("x"), &rule("Before a push to main"));
    settle(&mut mac, &mut pc);
    let both = rule("Before a push to main; Before a release");
    assert_eq!(pc.rules[&when("x")], both);
    // Later each adds one more, and then one takes one out.
    mac.set(
        when("x"),
        &rule("Before a push to main; Before a release; A"),
    );
    pc.set(
        when("x"),
        &rule("Before a push to main; Before a release; B"),
    );
    settle(&mut mac, &mut pc);
    let four = rule("A; B; Before a push to main; Before a release");
    assert_eq!(mac.rules[&when("x")], four);
    pc.set(when("x"), &rule("B"));
    settle(&mut mac, &mut pc);
    assert_eq!(mac.rules[&when("x")], rule("B"));

    // Too long together: each keeps its own, and it is said.
    let long = |word: &str| rule(&word.repeat(60));
    mac.set(when("x"), &long("ab"));
    pc.set(when("x"), &long("cd"));
    mac.sync();
    pc.sync();
    assert_eq!(pc.rules[&when("x")], long("cd"));
    let said: Vec<_> = pc.stay.iter().map(|one| (&*one.name, one.why)).collect();
    assert_eq!(said, [("when-x", NotSyncedWhy::Differs)]);
    pc.set(when("x"), &long("ab"));
    settle(&mut mac, &mut pc);
    assert!(pc.stay.is_empty(), "gone once they are the same");
}

#[test]
fn a_rule_read_when_needed_that_each_side_emptied_by_half_is_gone() {
    let base = "When: Now\nOnly: codexcli\n\nPX.\n\nPY.\n";
    let (theirs, mine) = (
        "When: Now\nOnly: codexcli\n\nPX.\n",
        "When: Now\nOnly: codexcli\n\nPY.\n",
    );
    assert_eq!(joined(&when("x"), base, theirs, mine).unwrap(), "");
}

#[test]
fn a_rule_read_when_needed_that_two_computers_changed_comes_to_rest() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    mac.set(when("x"), "When: Now\n\nPX.\n\nPY.\n");
    let mut pc = Computer::new(dir.path(), "pc");
    settle(&mut mac, &mut pc);
    mac.set(when("x"), "When: Now\n\nPX on the Mac.\n\nPY.\n");
    pc.set(when("x"), "When: Now\n\nPX on the PC.\n");
    settle(&mut mac, &mut pc);
    let text = &mac.rules[&when("x")];
    let kept = ReadWhenNeeded::parse_document(text).unwrap().document();
    assert_eq!(*text, kept, "saving it here changes nothing");
    assert!(text.contains("the Mac") && text.contains("the PC") && !text.contains("PY"));
}

/// `When: Now`, and `Only:` these tools.
fn rule_for(tools: &str, text: &str) -> String {
    let only = if tools.is_empty() {
        String::new()
    } else {
        format!("Only: {tools}\n")
    };
    format!("When: Now\n{only}\n{text}\n")
}

#[test]
fn ux_sign_12_a_rule_kept_to_one_ai_tool_reaches_no_other_by_a_sync() {
    let joined = |base: &str, theirs: &str, mine: &str| {
        let base = if base == "new" {
            String::new()
        } else {
            rule_for(base, "PX.")
        };
        let text = |tools| rule_for(tools, "PX.");
        super::joined(&when("x"), &base, &text(theirs), &text(mine))
    };
    for (base, one, other, both) in [
        // One side changed it, also to more tools.
        ("", "", "codexcli", "codexcli"),
        ("codexcli", "codexcli", "", ""),
        ("codexcli", "codexcli", "claudecode", "claudecode"),
        // Both did, or each had one of its own.
        ("new", "", "codexcli", "codexcli"),
        ("codexcli", "", "claudecode", "claudecode"),
        ("codexcli", "", "claudecode, codexcli", ""),
        // What either side added stays, and what either took out goes.
        (
            "codexcli",
            "claudecode, codexcli",
            "codexcli, geminicli",
            "claudecode, codexcli, geminicli",
        ),
        (
            "claudecode, codexcli",
            "claudecode, codexcli, geminicli",
            "codexcli",
            "codexcli, geminicli",
        ),
        (
            "new",
            "claudecode, codexcli",
            "codexcli, geminicli",
            "codexcli",
        ),
    ] {
        let want = Some(rule_for(both, "PX."));
        assert_eq!(joined(base, one, other), want, "{base:?} {one:?} {other:?}");
        assert_eq!(joined(base, other, one), want, "{base:?} {other:?} {one:?}");
    }
    assert_eq!(joined("new", "claudecode", "codexcli"), None);
    assert_eq!(joined("", "claudecode", "codexcli"), None);

    // One computer keeps it to a tool while the other says when it applies.
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    mac.set(when("x"), &rule_for("", "PX."));
    settle(&mut mac, &mut pc);
    mac.set(when("x"), &rule_for("codexcli", "PX."));
    pc.set(when("x"), "When: Later\n\nPX.\n");
    pc.sync();
    settle(&mut mac, &mut pc);
    assert_eq!(pc.rules[&when("x")], "When: Later\nOnly: codexcli\n\nPX.\n");
}

#[test]
fn a_rule_for_no_ai_tool_in_common_stays_apart_until_the_person_edits_it() {
    let (codex, claude) = (rule_for("codexcli", "PX."), rule_for("claudecode", "PY."));
    for at_once in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut mac = Computer::new(dir.path(), "mac");
        let mut pc = Computer::new(dir.path(), "pc");
        mac.set(when("x"), &codex);
        pc.set(when("x"), &claude);
        if at_once {
            // The Mac's version arrives only after the PC wrote its own.
            mac.sync();
            let new = dir.path().join(&all_files(dir.path())[0]);
            let away = dir.path().join("away");
            std::fs::rename(&new, &away).unwrap();
            pc.sync();
            std::fs::rename(&away, &new).unwrap();
        }
        for _ in 0..3 {
            pc.sync();
            mac.sync();
        }
        let written = files(dir.path());
        assert!(mac.look().is_empty() && pc.look().is_empty());
        assert_eq!(files(dir.path()), written, "a quiet pass writes nothing");
        assert_eq!(mac.rules[&when("x")], codex);
        assert_eq!(pc.rules[&when("x")], claude);

        pc.set(when("x"), &codex);
        settle(&mut mac, &mut pc);
        assert_eq!(mac.rules[&when("x")], codex, "{at_once}");
    }
}

#[test]
fn a_version_that_arrives_before_the_ones_it_replaces_waits_for_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with("- One\n- Two\n");
    let mut pc = Computer::new(dir.path(), "pc");
    settle(&mut mac, &mut pc);
    let (mut late, mut before) = (None, all_files(dir.path()));
    for text in ["- One\n- Two, later\n", "- One\n"] {
        mac.set(SHARED, text);
        mac.sync();
        let now = all_files(dir.path());
        late.get_or_insert_with(|| now.iter().find(|f| !before.contains(f)).unwrap().clone());
        before = now;
    }
    let (late, away) = (dir.path().join(late.unwrap()), dir.path().join("away"));
    std::fs::rename(&late, &away).unwrap();
    assert!(pc.look().is_empty());
    assert_eq!(pc.shared(), "- One\n- Two\n");
    std::fs::rename(&away, &late).unwrap();
    settle(&mut mac, &mut pc);
    assert_eq!(pc.shared(), "- One\n");
}

#[test]
fn an_emoji_travels_and_hidden_characters_do_not() {
    for text in ["- ⚠️ Careful\n", "- 👩🏽‍💻 1️⃣ ❤️‍🔥 ok\n"] {
        assert!(!has_hidden_character(text), "{text}");
    }
    for text in [
        "a\u{FE0F}",
        "a\u{200D}b",
        "1\u{200D}",
        "⚠\u{FE0F}\u{FE0F}",
        "x\u{200B}",
        "x\u{1B}[2K",
    ] {
        assert!(has_hidden_character(text), "{text:?}");
    }
}

#[test]
fn page_rules_are_left_only_to_a_main_computer_that_writes_rules() {
    let dir = tempfile::tempdir().unwrap();
    let engine = super::super::library::engine_folder(dir.path());
    std::fs::create_dir_all(&engine).unwrap();
    let space = serde_json::json!({
        "format": super::super::FORMAT, "space": "Library",
        "members": [], "library": true, "main_device": "main",
        "devices": [{ "id": "main", "name": "Mac" }, { "id": "second", "name": "PC" }],
    });
    std::fs::write(engine.join(super::super::SPACE_FILE), space.to_string()).unwrap();
    let settings = dir.path().join("shared-spaces.json");
    let share = serde_json::json!({
        "member_id": "me", "member_name": "Me", "folder": dir.path(), "device_id": "second",
    });
    std::fs::write(
        &settings,
        serde_json::json!({ "library": share }).to_string(),
    )
    .unwrap();
    let write = |from: &str| {
        let file = Written {
            parents: Vec::new(),
            text: format!("- From {from}\n"),
            at: now_ts(),
            from: from.into(),
            kept: Vec::new(),
            settled: Vec::new(),
        };
        let file = serde_json::to_string(&file).unwrap();
        write_version_under(&engine, RULES_DIR, "me", "shared", &file).unwrap();
    };
    write("third");
    assert!(!left_to_main_at(&settings));
    write("main");
    assert!(left_to_main_at(&settings));
}

#[test]
fn versions_written_before_either_saw_the_other_are_joined_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with("- One\n");
    let mut pc = Computer::new(dir.path(), "pc");
    settle(&mut mac, &mut pc);
    // The folder reaches each computer late: both write over the same version.
    let late = tempfile::tempdir().unwrap();
    pc.folder = late.path().to_path_buf();
    pc.held.clear();
    pc.set(SHARED, "- One\n- From the PC\n");
    mac.set(SHARED, "- One\n- From the Mac\n");
    mac.look();
    pc.look();
    for file in all_files(late.path()) {
        let into = dir.path().join(&file);
        std::fs::create_dir_all(into.parent().unwrap()).unwrap();
        std::fs::copy(late.path().join(file), into).unwrap();
    }
    pc.folder = dir.path().to_path_buf();
    settle(&mut mac, &mut pc);
    assert_eq!(mac.shared().lines().count(), 3, "{}", mac.shared());
}

#[test]
fn a_change_that_could_not_be_written_here_is_offered_again_and_never_undone() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with("- One\n");
    let mut pc = Computer::new(dir.path(), "pc");
    settle(&mut mac, &mut pc);
    mac.set(SHARED, "- One\n- Two\n");
    mac.sync();
    // A tool's file on the PC waits for a review: nothing is written there.
    for _ in 0..2 {
        assert_eq!(pc.look()[&SHARED], "- One\n- Two\n");
    }
    assert!(mac.look().is_empty());
    settle(&mut mac, &mut pc);
}

#[test]
fn ux_sign_12_rules_all_gone_at_once_are_not_removed_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let many = "- A\n- B\n";
    let mut mac = Computer::new(dir.path(), "mac").with(many);
    let mut pc = Computer::new(dir.path(), "pc");
    settle(&mut mac, &mut pc);
    let files_before = files(dir.path());
    mac.set(SHARED, "");
    assert!(mac.look().is_empty());
    assert_eq!(files(dir.path()), files_before);
    let said: Vec<_> = mac.stay.iter().map(|one| one.why).collect();
    assert_eq!(said, [NotSyncedWhy::AllGone]);
    pc.sync();
    assert_eq!(pc.shared(), many);
    // A heading alone is no rule.
    mac.set(SHARED, "# Rules\n");
    assert!(mac.look().is_empty());
    assert_eq!(files(dir.path()), files_before);
    // A new one here comes beside the ones that were lost.
    let mut again = Computer::new(dir.path(), "again");
    again.held = mac.held.clone();
    again.set(SHARED, "- New\n");
    settle(&mut again, &mut pc);
    let mut lines: Vec<_> = pc.shared().lines().collect();
    lines.sort_unstable();
    assert_eq!(lines, ["- A", "- B", "- New"]);
    pc.set(SHARED, many);
    pc.sync();
    // No record of rules at all: the library's come back.
    let take = pass(
        &mac.settings,
        &mac.folder,
        None,
        &BTreeSet::new(),
        &mut mac.held,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(take[&SHARED], many);
    // The last one, taken out by the person, goes everywhere.
    for (part, text) in [
        (SHARED, "# Rules\n\n- A\n"),
        (when("x"), "When: Now\n\nPX.\n\nPY.\n\nPZ.\n"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut mac = Computer::new(dir.path(), "mac");
        let mut pc = Computer::new(dir.path(), "pc");
        mac.set(part.clone(), text);
        settle(&mut mac, &mut pc);
        mac.set(part.clone(), "");
        settle(&mut mac, &mut pc);
        assert_eq!(pc.rules[&part], "");
    }
}

#[test]
fn ux_sign_12_rules_taken_out_one_by_one_go_from_a_computer_that_was_off() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with("- A\n- B\n");
    let mut pc = Computer::new(dir.path(), "pc");
    settle(&mut mac, &mut pc);
    for text in ["- B\n", ""] {
        mac.set(SHARED, text);
        mac.sync();
    }
    pc.sync();
    assert_eq!(pc.shared(), "");
    // Before its next look, a new one is there.
    mac.set(SHARED, "- C\n");
    mac.sync();
    pc.sync();
    assert_eq!(pc.shared(), "- C\n");
    assert!(pc.stay.is_empty());
}

#[test]
fn a_key_or_hidden_text_goes_neither_way() {
    let dir = tempfile::tempdir().unwrap();
    let key = format!("- Use ghp_{}\n", "a1B2".repeat(9));
    let mut mac = Computer::new(dir.path(), "mac").with(&key);
    assert!(mac.look().is_empty());
    assert_eq!(files(dir.path()), 0);
    // Someone put it in the folder by hand.
    for text in [key.as_str(), "- Do it\u{200b}\n"] {
        let file = serde_json::to_string(&Written {
            parents: Vec::new(),
            text: text.into(),
            at: now_ts(),
            from: String::new(),
            kept: Vec::new(),
            settled: Vec::new(),
        })
        .unwrap();
        write_version_under(dir.path(), RULES_DIR, "other", "shared", &file).unwrap();
    }
    write_version_under(dir.path(), RULES_DIR, "other", "tool-nosuchtool", "{}").unwrap();
    let mut pc = Computer::new(dir.path(), "pc");
    assert!(pc.look().is_empty());
}

#[test]
fn what_the_person_undid_is_only_ever_added_to() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with("- One\n");
    let mut pc = Computer::new(dir.path(), "pc").with("- One\n");
    mac.set(Part::Undone, "be brief\n");
    pc.set(Part::Undone, "use tabs\n");
    settle(&mut mac, &mut pc);
    assert_eq!(mac.rules[&Part::Undone], "be brief\nuse tabs\n");
}

#[test]
fn a_block_that_is_not_whole_yet_waits() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with("- One\n");
    mac.sync();
    let part = dir.path().join("members/mac/rules/shared");
    std::fs::write(part.join(format!("{}.wlv", "0".repeat(64))), "{").unwrap();
    let mut pc = Computer::new(dir.path(), "pc").with("- Two\n");
    assert!(pc.look().is_empty());
    assert!(!dir.path().join("members/pc").exists());
}

#[test]
fn blocks_keep_a_rule_and_its_lines_together() {
    let text =
        "Intro\nmore\n\n- a\n  still a\n- b\n\n```sh\n# not a heading\n\nx\n```\n\n1. c\n## H\nend";
    assert_eq!(
        blocks(text),
        [
            "Intro\nmore\n",
            "- a\n  still a\n",
            "- b\n",
            "```sh\n# not a heading\n\nx\n```\n",
            "1. c\n",
            "## H\n",
            "end"
        ]
    );
}

#[test]
fn a_second_folder_google_drive_made_of_the_rules_is_read_too() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "me").with("- Be brief.\n");
    mac.sync();
    let rules = dir.path().join("members/me/rules");
    std::fs::rename(&rules, rules.with_file_name("rules (1)")).unwrap();
    std::fs::create_dir(&rules).unwrap();
    let mut pc = Computer::new(dir.path(), "me");
    pc.sync();
    assert_eq!(pc.shared(), "- Be brief.\n");
}

#[test]
fn ux_sign_14_rules_that_stay_say_which_and_why() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with("- Reply\u{200B} in English\n");
    mac.set(
        when("deploy"),
        "When: Deploying\n\npassword = \"hunter2hunter2hunter2\"\n",
    );
    mac.look();
    let said: Vec<_> = mac
        .stay
        .iter()
        .map(|one| (one.name.as_str(), one.why))
        .collect();
    assert_eq!(
        said,
        [
            ("shared", NotSyncedWhy::HiddenCharacters),
            ("when-deploy", NotSyncedWhy::LooksLikeKey),
        ]
    );
    mac.set(SHARED, "- Reply in English\n");
    mac.set(when("deploy"), "When: Deploying\n\nAsk first.\n");
    mac.look();
    assert!(mac.stay.is_empty());
}

/// The versions in the folder that came after `before`, gone before they were
/// sent, as after a power cut.
fn lose_all_but(folder: &Path, before: &[std::path::PathBuf]) {
    for file in all_files(folder) {
        if !before.contains(&file) {
            std::fs::remove_file(folder.join(file)).unwrap();
        }
    }
}

#[test]
fn ux_sign_12_a_removed_rule_stays_removed_when_the_removal_was_lost() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with("- One\n- Two\n- Three\n");
    mac.set(when("release"), "When: Before a release\n\nAsk first.\n");
    let mut pc = Computer::new(dir.path(), "pc");
    settle(&mut mac, &mut pc);
    let sent = all_files(dir.path());

    // Two changes in a row, neither sent.
    mac.set(SHARED, "- One\n- Two\n");
    mac.set(when("release"), "");
    mac.sync();
    mac.set(SHARED, "- One, in full\n");
    mac.sync();
    lose_all_but(dir.path(), &sent);
    // What the other computer adds meanwhile still arrives.
    pc.set(SHARED, "- One\n- Two\n- Three\n- Four\n");
    pc.sync();
    settle(&mut mac, &mut pc);
    assert_eq!(mac.shared(), "- One, in full\n- Four\n");
    assert_eq!(mac.rules[&when("release")], "");
}

#[test]
fn ux_sign_12_the_last_rule_taken_out_stays_out_when_the_other_computer_added_one() {
    for lost in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut mac = Computer::new(dir.path(), "mac").with("- One\n");
        mac.set(when("release"), "When: Before a release\n\nAsk first.\n");
        let mut pc = Computer::new(dir.path(), "pc");
        settle(&mut mac, &mut pc);
        let sent = all_files(dir.path());
        mac.set(SHARED, "");
        mac.sync();
        if lost {
            lose_all_but(dir.path(), &sent);
            pc.set(SHARED, "- One\n- Two\n");
            pc.sync();
        } else {
            // The other computer was off, and writes its own beside it.
            pc.set(SHARED, "- One\n- Two\n");
        }
        settle(&mut mac, &mut pc);
        assert_eq!(mac.shared().trim(), "- Two", "lost: {lost}");
        assert_eq!(pc.shared(), mac.shared());
    }
}

#[test]
fn ux_sign_12_a_rule_added_beside_the_last_one_keeps_its_heading() {
    let bullet = "# Work\n- Old\n";
    let number = "# Work\n1) Old\n";
    let numbers = "# Work\n## Mail\n1) Old\n2) New\n";
    for (base, added, stays) in [
        (number, numbers, vec!["# Work", "## Mail", "2) New"]),
        (
            "Staging:\n1) Old\n",
            "Staging:\n1) Old\n2) New\n",
            vec!["Staging:", "2) New"],
        ),
        (bullet, "# Work\n- Old\n- New\n", vec!["# Work", "- New"]),
        (bullet, "# Work\n- New\n- Old\n", vec!["# Work", "- New"]),
        (
            bullet,
            "# Work\n- Old\n# Home\n- New\n",
            vec!["# Home", "- New"],
        ),
        (
            bullet,
            "# Job\n- Old\n\n## Mail\n- New\n",
            vec!["# Job", "## Mail", "- New"],
        ),
    ] {
        for (theirs, mine) in [("", added), (added, "")] {
            let text = joined_texts(base, theirs, mine);
            let lines: Vec<_> = text.lines().filter(|line| !line.is_empty()).collect();
            assert_eq!(lines, stays, "{theirs:?} {mine:?}");
        }
    }
}

#[test]
fn ux_sign_12_the_same_rule_under_two_labels_stays_under_both() {
    let staging = "Staging:\n1) Run tests\n";
    let production = "Production:\n1) Run tests\n\nBe kind.\n";
    let text = joined_texts("", staging, production);
    let lines: Vec<_> = text.lines().filter(|line| !line.is_empty()).collect();
    let runs = "1) Run tests";
    assert_eq!(
        lines,
        ["Be kind.", "Staging:", runs, "Production:", runs],
        "{text:?}"
    );
    // Both added one to the same list, and a label with plain text is that text.
    let list = "Staging:\n- Run tests\n";
    let text = joined_texts("", &format!("{list}- One\n"), &format!("{list}- Two\n"));
    assert_eq!(text, "Staging:\n- Run tests\n- One\n- Two\n");
    assert_eq!(blocks("Always:\nask first.\n").len(), 1);
}

#[test]
fn a_removal_lost_right_after_two_versions_came_together_stays() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with("- One\n");
    let mut pc = Computer::new(dir.path(), "pc");
    settle(&mut mac, &mut pc);
    let first = all_files(dir.path());
    mac.set(SHARED, "- One\n- Mac\n");
    mac.sync();
    let both: Vec<_> = all_files(dir.path());
    let of_mac = both.iter().find(|file| !first.contains(file)).unwrap();
    let bytes = std::fs::read(dir.path().join(of_mac)).unwrap();
    std::fs::remove_file(dir.path().join(of_mac)).unwrap();
    pc.set(SHARED, "- One\n- PC\n");
    pc.sync();
    std::fs::write(dir.path().join(of_mac), bytes).unwrap();
    let sent = all_files(dir.path());

    // The daemon looks again as soon as it has taken what arrived.
    mac.sync();
    mac.sync();
    assert_eq!(mac.shared().lines().count(), 3);
    mac.set(SHARED, "- One\n- Mac\n");
    mac.sync();
    lose_all_but(dir.path(), &sent);
    settle(&mut mac, &mut pc);
    assert_eq!(pc.shared(), "- One\n- Mac\n");
}
