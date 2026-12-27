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
        pass(
            &self.settings,
            &self.folder,
            Some(&self.rules),
            &BTreeSet::new(),
            &mut self.held,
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
        "- No emoji\n\n# Rules\n- Reply in English\n\n## Work\n\n- Use pnpm\n- Ask before a push\n\n\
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
fn rules_all_gone_at_once_are_not_removed_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let many = "- A\n- B\n- C\n- D\n- E\n- F\n";
    let mut mac = Computer::new(dir.path(), "mac").with(many);
    let mut pc = Computer::new(dir.path(), "pc");
    settle(&mut mac, &mut pc);
    let files_before = files(dir.path());
    mac.set(SHARED, "");
    assert!(mac.look().is_empty());
    assert_eq!(files(dir.path()), files_before);
    pc.sync();
    assert_eq!(pc.shared(), many);
    // No record of rules at all: the library's come back.
    let take = pass(
        &mac.settings,
        &mac.folder,
        None,
        &BTreeSet::new(),
        &mut mac.held,
    )
    .unwrap();
    assert_eq!(take[&SHARED], many);
    // One rule, taken out by the person, goes everywhere.
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac").with("- A\n");
    let mut pc = Computer::new(dir.path(), "pc");
    settle(&mut mac, &mut pc);
    mac.set(SHARED, "");
    settle(&mut mac, &mut pc);
    assert_eq!(pc.shared(), "");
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
