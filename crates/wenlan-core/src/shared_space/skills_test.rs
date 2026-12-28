// SPDX-License-Identifier: Apache-2.0
use super::*;

/// One of the person's computers. An offer is taken when `takes` says so.
struct Computer {
    settings: ShareSettings,
    folder: std::path::PathBuf,
    skills: Mine,
    seen: AllSeen,
}

impl Computer {
    fn new(folder: &Path, name: &str) -> Self {
        Self {
            settings: serde_json::from_value(serde_json::json!({
                "member_id": name, "member_name": name, "folder": folder, "device_id": name,
            }))
            .unwrap(),
            folder: folder.to_path_buf(),
            skills: Mine::default(),
            seen: AllSeen::new(),
        }
    }

    fn save(&mut self, name: &str, text: &str) {
        let files = SkillTexts::from([("SKILL.md".to_owned(), text.to_owned())]);
        self.skills.travel.insert(name.into(), files);
    }

    fn look(&mut self) -> Vec<Offer> {
        pass(&self.settings, &self.folder, &self.skills, &mut self.seen)
            .unwrap()
            .offers
    }

    /// A pass; the person's list or the tools get what is offered, and a
    /// second pass sees that.
    fn sync(&mut self, takes: bool) -> usize {
        let offered = self.once(takes);
        assert!(self.look().is_empty());
        offered
    }

    fn once(&mut self, takes: bool) -> usize {
        let offers = self.look();
        for offer in &offers {
            self.seen.get_mut(&offer.name).unwrap().there = offer.version.clone();
            if takes {
                self.skills
                    .travel
                    .insert(offer.name.clone(), offer.files.clone());
            }
        }
        offers.len()
    }

    fn text(&self, name: &str) -> &str {
        &self.skills.travel[name]["SKILL.md"]
    }
}

#[test]
fn ux_sign_13_a_skill_reaches_the_other_computer_and_so_do_its_changes() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    mac.save("notes", "one");
    mac.sync(true);
    assert_eq!(pc.sync(true), 1);
    assert_eq!(pc.text("notes"), "one");

    pc.save("notes", "two");
    pc.sync(true);
    assert_eq!(mac.sync(true), 1);
    assert_eq!(mac.text("notes"), "two");
    assert_eq!((mac.sync(true), pc.sync(true)), (0, 0));
}

#[test]
fn an_offer_that_waits_for_the_person_is_made_once_and_never_answered_for_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    mac.save("run", "one");
    mac.sync(true);
    pc.sync(true);
    mac.save("run", "one\n!`make`");
    mac.sync(true);
    // Not passed on yet: offered again.
    assert_eq!((pc.look().len(), pc.look().len()), (1, 1));
    assert_eq!((pc.sync(false), pc.sync(false)), (1, 0));
    // The version still here is not taken for a change made here.
    assert_eq!(mac.sync(true), 0);
    assert_eq!(mac.text("run"), "one\n!`make`");
    assert_eq!(pc.text("run"), "one");
}

#[test]
fn a_skill_taken_out_here_stays_on_the_other_computer_and_does_not_come_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    mac.save("notes", "one");
    mac.sync(true);
    pc.sync(true);
    pc.skills.travel.clear();
    assert_eq!((pc.sync(true), pc.sync(true)), (0, 0));
    assert_eq!(mac.sync(true), 0);
    assert_eq!(mac.text("notes"), "one");
}

#[test]
fn two_skills_of_one_name_both_stay_until_one_changes() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    mac.save("notes", "on the Mac");
    pc.save("notes", "on the PC");
    mac.sync(true);
    assert_eq!((pc.sync(true), mac.sync(true)), (0, 0));
    assert_eq!(pc.text("notes"), "on the PC");
    pc.save("notes", "on the PC, better");
    pc.sync(true);
    assert_eq!(mac.sync(true), 1);
    assert_eq!(mac.text("notes"), "on the PC, better");
}

#[test]
fn two_skills_of_one_name_written_before_the_folders_met_both_stay_too() {
    let (drive, late) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut mac = Computer::new(drive.path(), "mac");
    let mut pc = Computer::new(late.path(), "pc");
    mac.save("notes", "on the Mac");
    mac.sync(true);
    pc.save("notes", "on the PC");
    pc.sync(true);
    // The PC's cloud folder catches up.
    let from = late.path().join("members/pc/skills/notes");
    let to = drive.path().join("members/pc/skills/notes");
    std::fs::create_dir_all(&to).unwrap();
    for file in std::fs::read_dir(from).unwrap() {
        let file = file.unwrap();
        std::fs::copy(file.path(), to.join(file.file_name())).unwrap();
    }
    pc.folder = drive.path().to_path_buf();
    assert_eq!((mac.sync(true), pc.sync(true), mac.sync(true)), (0, 0, 0));
    assert_eq!(mac.text("notes"), "on the Mac");
    assert_eq!(pc.text("notes"), "on the PC");
}

#[test]
fn a_skill_that_stays_here_is_neither_replaced_nor_taken_for_one_taken_out() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    mac.save("notes", "one");
    mac.sync(true);
    pc.sync(true);
    // A new AI tool on the PC does not have it yet.
    let held = pc.skills.travel.remove("notes").unwrap();
    pc.skills.stay.insert("notes".into());
    mac.save("notes", "two");
    mac.sync(true);
    assert_eq!(pc.sync(true), 0);
    pc.skills = Mine::default();
    pc.skills.travel.insert("notes".into(), held);
    assert_eq!(pc.sync(true), 1);
    assert_eq!((pc.text("notes"), mac.sync(true)), ("two", 0));
}

#[test]
fn an_offer_the_other_computer_took_back_is_settled() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    mac.save("run", "one");
    mac.sync(true);
    pc.sync(true);
    mac.save("run", "two");
    mac.sync(true);
    pc.sync(false);
    mac.save("run", "one");
    mac.sync(true);
    let mut settled = || pass(&pc.settings, &pc.folder, &pc.skills, &mut pc.seen);
    assert_eq!(settled().unwrap().settled, ["run"]);
    assert!(settled().unwrap().settled.is_empty());
}

/// Two computers with the same skill `notes`, then changed on both before
/// either saw the other.
fn changed_on_both(dir: &Path, was: &str, mac_text: &str, pc_text: &str) -> [Computer; 2] {
    let mut mac = Computer::new(dir, "mac");
    let mut pc = Computer::new(dir, "pc");
    mac.save("notes", was);
    mac.sync(true);
    pc.sync(true);
    mac.save("notes", mac_text);
    pc.save("notes", pc_text);
    for _ in 0..3 {
        mac.once(true);
        pc.once(true);
    }
    assert_eq!(mac.skills.travel, pc.skills.travel);
    assert_eq!((mac.sync(true), pc.sync(true)), (0, 0));
    [mac, pc]
}

#[test]
fn ux_sign_13_changes_to_one_skill_on_both_computers_come_together() {
    let dir = tempfile::tempdir().unwrap();
    let was = "Ask first.\n\nRun the tests.\n\nThen tag it.\n";
    let [mac, _] = changed_on_both(
        dir.path(),
        was,
        &was.replace("Ask first.", "Ask Sam first."),
        &was.replace("Then tag it.", "Then tag and push it."),
    );
    assert_eq!(
        mac.text("notes"),
        "Ask Sam first.\n\nRun the tests.\n\nThen tag and push it.\n"
    );
    assert_eq!(mac.skills.travel["notes"].len(), 1);
}

#[test]
fn ux_sign_13_the_same_line_changed_on_both_computers_keeps_both_versions() {
    let dir = tempfile::tempdir().unwrap();
    let [mut mac, mut pc] = changed_on_both(dir.path(), "one", "from the Mac", "from the PC");
    let files = &mac.skills.travel["notes"];
    assert_eq!(files.len(), 2);
    let texts: BTreeSet<&str> = files.values().map(String::as_str).collect();
    assert_eq!(texts, ["from the Mac", "from the PC"].into());
    let beside = files.keys().find(|path| *path != "SKILL.md").unwrap();
    assert!(beside.starts_with("SKILL-other-version-") && beside.ends_with(".md"));

    // The next change is an ordinary one.
    mac.save("notes", "settled");
    mac.sync(true);
    assert_eq!(pc.sync(true), 1);
    assert_eq!(pc.skills.travel["notes"].len(), 1);
}

#[test]
fn versions_already_in_the_folder_are_joined_the_same_on_every_computer() {
    let dir = tempfile::tempdir().unwrap();
    let away = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    mac.save("notes", "a\nb\nc\n");
    mac.sync(true);
    pc.sync(true);
    // The PC is offline: it writes in its own copy of the folder.
    copy(dir.path(), away.path());
    pc.folder = away.path().into();
    mac.save("notes", "a1\nb\nc\n");
    mac.sync(true);
    pc.save("notes", "a\nb\nc2\n");
    pc.sync(true);
    copy(away.path(), dir.path());
    copy(dir.path(), away.path());
    assert_eq!((mac.sync(true), pc.sync(true)), (1, 1));
    assert_eq!(mac.text("notes"), "a1\nb\nc2\n");
    assert_eq!(mac.skills.travel, pc.skills.travel);
    assert_eq!(mac.seen["notes"].there, pc.seen["notes"].there);
}

fn copy(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let to = to.join(entry.file_name());
        if entry.path().is_dir() {
            std::fs::create_dir_all(&to).unwrap();
            copy(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}

#[test]
fn a_file_one_side_took_out_and_the_other_changed_stays() {
    let texts = |all: &[(&str, &str)]| -> SkillTexts {
        let own = |(path, text): &(&str, &str)| (path.to_string(), text.to_string());
        all.iter().map(own).collect()
    };
    let base = texts(&[("SKILL.md", "s"), ("a.md", "a"), ("b.md", "b")]);
    let newest = texts(&[("SKILL.md", "s"), ("b.md", "b")]);
    let other = texts(&[("SKILL.md", "s"), ("a.md", "a, changed"), ("x/run", "x")]);
    assert_eq!(
        joined(&base, &newest, &other),
        texts(&[("SKILL.md", "s"), ("a.md", "a, changed"), ("x/run", "x")])
    );
    assert!(beside_name("x.y/run", "x", |_| false).starts_with("x.y/run-other-version-"));
}

#[test]
fn a_change_lost_before_it_was_sent_is_written_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    mac.save("notes", "one");
    mac.save("other", "one");
    mac.sync(true);
    pc.sync(true);
    pc.save("notes", "two");
    pc.sync(true);
    mac.sync(true);

    mac.save("notes", "three");
    mac.sync(true);
    let file = dir
        .path()
        .join("members/mac/skills/notes")
        .join(format!("{}.wlv", mac.seen["notes"].there));
    std::fs::remove_file(file).unwrap();
    assert_eq!((mac.sync(true), pc.sync(true)), (0, 1));
    assert_eq!((mac.text("notes"), pc.text("notes")), ("three", "three"));

    // Taken out right after: it does not come back.
    mac.save("other", "two");
    mac.sync(true);
    let file = dir
        .path()
        .join("members/mac/skills/other")
        .join(format!("{}.wlv", mac.seen["other"].there));
    mac.skills.travel.remove("other");
    std::fs::remove_file(file).unwrap();
    assert_eq!(mac.sync(true), 0);
}

#[test]
fn a_change_made_while_an_offer_waits_keeps_what_was_offered() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    mac.save("run", "x\ny\nz\n");
    mac.sync(true);
    pc.sync(true);
    mac.save("run", "x\ny\nz\n!`make`\n");
    mac.sync(true);
    assert_eq!(pc.sync(false), 1);
    pc.save("run", "x2\ny\nz\n");
    pc.once(false);
    mac.once(true);
    assert_eq!(mac.text("run"), "x2\ny\nz\n!`make`\n");
    // Still the person's to answer there.
    pc.once(false);
    assert_eq!(pc.text("run"), "x2\ny\nz\n");
    assert_eq!((mac.sync(true), pc.sync(false)), (0, 0));
}

#[test]
fn going_back_from_the_same_change_made_on_both_stays() {
    let dir = tempfile::tempdir().unwrap();
    let [mut mac, mut pc] = changed_on_both(dir.path(), "one", "two", "two");
    mac.save("notes", "one");
    mac.sync(true);
    pc.sync(true);
    assert_eq!((mac.sync(true), pc.sync(true)), (0, 0));
    assert_eq!((mac.text("notes"), pc.text("notes")), ("one", "one"));
}

#[test]
fn an_edit_keeps_its_place_beside_a_skill_that_never_was_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let away = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    mac.save("notes", "a\nb\nc\n");
    mac.sync(true);
    // Another skill of the same name, from a computer that never saw this one.
    let mut old = Computer::new(away.path(), "old");
    old.save("notes", "unrelated");
    old.sync(true);
    mac.save("notes", "a\nb\nc1\n");
    mac.sync(true);
    copy(away.path(), dir.path());
    let mut pc = Computer::new(dir.path(), "pc");
    pc.skills = mac.skills.clone();
    pc.seen = mac.seen.clone();

    copy(dir.path(), away.path());
    mac.folder = away.path().into();
    mac.save("notes", "a\nb\nc2\n");
    mac.once(true);
    pc.save("notes", "a0\nb\nc1\n");
    pc.once(true);
    copy(away.path(), dir.path());
    mac.folder = dir.path().into();
    for _ in 0..3 {
        mac.once(true);
        pc.once(true);
    }
    // Which line was there before is not known, so both texts stay.
    let texts: BTreeSet<&str> = mac.skills.travel["notes"]
        .values()
        .map(String::as_str)
        .collect();
    assert_eq!(texts, ["a0\nb\nc1\n", "a\nb\nc2\n"].into());
    assert_eq!(mac.skills.travel, pc.skills.travel);
}

#[test]
fn a_kept_text_never_takes_the_place_of_another() {
    let own = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let base = SkillTexts::from([own("SKILL.md", "s")]);
    let beside = beside_name("SKILL.md", "mine", |_| false);
    let newest = SkillTexts::from([own("SKILL.md", "theirs"), own(&beside, "edited since")]);
    let other = SkillTexts::from([own("SKILL.md", "mine")]);
    let all = joined(&base, &newest, &other);
    assert_eq!((all.len(), all[&beside].as_str()), (3, "edited since"));
    assert!(all.values().any(|text| text == "mine"));
    // Nor when the other side holds one, whichever is the newest.
    let newest = SkillTexts::from([own("SKILL.md", "theirs")]);
    let other = SkillTexts::from([own("SKILL.md", "mine"), own(&beside, "edited since")]);
    for (newest, other) in [(&newest, &other), (&other, &newest)] {
        let base = SkillTexts::from([own("SKILL.md", "s"), own(&beside, "theirs")]);
        let all = joined(&base, newest, other);
        for text in ["theirs", "mine", "edited since"] {
            assert!(all.values().any(|held| held == text), "{text}: {all:?}");
        }
    }
}

#[test]
fn a_line_only_one_of_two_same_named_skills_had_is_no_line_taken_out() {
    let skill = |text: &str| SkillTexts::from([("SKILL.md".to_owned(), text.to_owned())]);
    let before = || {
        files_before(vec![
            skill("Ask first.\nRun tests.\n"),
            skill("Ask first.\nTag it.\n"),
        ])
    };
    let mac = skill("Ask Sam first.\nRun tests.\n");
    let pc = skill("Ask first.\nTag and push it.\n");
    for (newest, other) in [(&mac, &pc), (&pc, &mac)] {
        let all = joined(&before(), newest, other);
        for text in [&mac["SKILL.md"], &pc["SKILL.md"]] {
            assert!(all.values().any(|held| held == text), "{all:?}");
        }
    }
}

#[test]
fn a_file_only_one_of_two_same_named_skills_had_is_no_file_taken_out() {
    let dir = tempfile::tempdir().unwrap();
    let late = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(late.path(), "pc");
    let own = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let write = |it: &mut Computer, files: SkillTexts| {
        it.skills.travel.insert("notes".into(), files);
        it.look();
    };
    write(
        &mut mac,
        SkillTexts::from([own("SKILL.md", "m"), own("a.md", "a")]),
    );
    write(
        &mut pc,
        SkillTexts::from([own("SKILL.md", "p"), own("b.md", "b")]),
    );
    // Each sees the other's skill, and is edited before the edits meet.
    copy(dir.path(), late.path());
    copy(late.path(), dir.path());
    write(
        &mut mac,
        SkillTexts::from([own("SKILL.md", "m2"), own("a.md", "a")]),
    );
    write(
        &mut pc,
        SkillTexts::from([own("SKILL.md", "p2"), own("b.md", "b")]),
    );
    copy(late.path(), dir.path());
    mac.sync(true);
    let all = &mac.skills.travel["notes"];
    for text in ["m2", "p2", "a", "b"] {
        assert!(all.values().any(|held| held == text), "{text}: {all:?}");
    }
}

#[test]
fn ux_sign_14_edits_that_do_not_fit_in_one_skill_are_said_and_come_together_later() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    let skill = |name: &str, text: &str| {
        let own = |path: &str, text: &str| (path.to_owned(), text.to_owned());
        SkillTexts::from([own("SKILL.md", "s"), own(name, text)])
    };
    let apart = |it: &mut Computer| {
        let found = pass(&it.settings, &it.folder, &it.skills, &mut it.seen);
        found.unwrap().apart
    };
    mac.skills
        .travel
        .insert("notes".into(), skill("a.md", "one\n"));
    mac.sync(true);
    pc.sync(true);
    // One gives the file a new name that differs only in capitals, which not
    // every computer can hold beside the old one.
    mac.skills
        .travel
        .insert("notes".into(), skill("A.md", "one\n"));
    pc.skills
        .travel
        .insert("notes".into(), skill("a.md", "one\ntwo\n"));
    let late = tempfile::tempdir().unwrap();
    copy(dir.path(), late.path());
    pc.folder = late.path().into();
    assert!(apart(&mut mac).is_empty() && apart(&mut pc).is_empty());
    copy(late.path(), dir.path());
    pc.folder = dir.path().into();
    assert_eq!(apart(&mut mac), ["notes"]);
    assert_eq!(apart(&mut pc), ["notes"]);
    // The old name again: now both fit, and the line that waited is there.
    mac.once(true);
    mac.skills
        .travel
        .insert("notes".into(), skill("a.md", "zero\none\n"));
    for _ in 0..3 {
        mac.once(true);
        pc.once(true);
    }
    assert!(apart(&mut mac).is_empty());
    assert!(mac.skills.travel["notes"]["a.md"].contains("two"));
    assert_eq!(mac.skills.travel, pc.skills.travel);
}

#[test]
fn a_yes_to_an_older_offer_is_no_change_made_here() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    mac.save("run", "one");
    mac.sync(true);
    pc.sync(true);
    mac.save("run", "!`make`");
    mac.sync(true);
    assert_eq!(pc.sync(false), 1);
    // The Mac goes on before the person says yes on the PC.
    mac.save("run", "!`make all`");
    mac.sync(true);
    pc.save("run", "!`make`");
    assert_eq!(pc.sync(true), 1);
    assert_eq!(mac.sync(true), 0);
    assert_eq!(pc.skills.travel, mac.skills.travel);
    assert_eq!(pc.skills.travel["run"].len(), 1);
}

#[test]
fn ux_sign_14_a_skill_that_stays_says_why() {
    let why = |bytes: &[u8]| {
        let files = SkillFiles::from([("SKILL.md".into(), bytes.to_vec())]);
        why_not(&files, true)
    };
    assert_eq!(why(b"\xff"), Some(NotSyncedWhy::NotText));
    assert_eq!(why(&[b'a'; 70_000]), Some(NotSyncedWhy::TooLarge));
    assert_eq!(
        why("a\u{200B}b".as_bytes()),
        Some(NotSyncedWhy::HiddenCharacters)
    );
    assert_eq!(why(b"plain"), Some(NotSyncedWhy::Unsupported));
    let plain = SkillFiles::from([("SKILL.md".into(), b"plain".to_vec())]);
    assert_eq!(why_not(&plain, false), None);
}
