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
        pass(
            &self.settings,
            &self.folder,
            None,
            &self.skills,
            &mut self.seen,
        )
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

    /// The texts kept beside the skills, each after the one in use.
    fn kept(&self) -> Vec<(String, String)> {
        let kept = kept_in(&self.settings, &self.folder, None).unwrap();
        kept.into_iter()
            .map(|one| (one.in_use.unwrap_or_default(), one.text))
            .collect()
    }

    /// The person was shown every kept text, and this one stays.
    fn settle(&mut self, stays: &str) {
        let shown = kept_in(&self.settings, &self.folder, None).unwrap();
        let stays_there = Some(stays.to_owned());
        assert!(settle_in(&self.settings, &self.folder, None, &shown, stays_there).unwrap());
        self.save("notes", stays);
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
    let mut settled = || pass(&pc.settings, &pc.folder, None, &pc.skills, &mut pc.seen);
    assert_eq!(settled().unwrap().settled, ["run"]);
    assert!(settled().unwrap().settled.is_empty());
}

/// A cloud drive can bring another library while a pass is on its way.
#[test]
fn ux_anywhere_14_skills_that_arrive_during_a_pass_wait_for_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let mut late = Computer::new(dir.path(), "late");
    late.save("theirs", "one");
    late.sync(true);
    let mut mac = Computer::new(dir.path(), "mac");
    let known = Members::from(["mac".to_owned()]);
    let mut pass = |only| pass(&mac.settings, dir.path(), only, &mac.skills, &mut mac.seen);
    assert!(pass(Some(&known)).unwrap().offers.is_empty());
    assert_eq!(pass(None).unwrap().offers.len(), 1);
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
fn ux_sign_13_a_skill_never_ends_up_with_only_its_header() {
    let dir = tempfile::tempdir().unwrap();
    let was = "---\nname: notes\n---\nAsk first.\n\nRun the tests.\n\nThen tag it.\n";
    let less = |gone: &str| was.replace(gone, "");
    let mac_text = less("Ask first.\n\nRun the tests.\n\n");
    let pc_text = less("Then tag it.\n");
    let [mac, pc] = changed_on_both(dir.path(), was, &mac_text, &pc_text);
    let [(in_use, other)] = &mac.kept()[..] else {
        panic!("{:?}", mac.kept());
    };
    assert_eq!(
        (mac.text("notes"), pc.text("notes")),
        (&**in_use, &**in_use)
    );
    let both: BTreeSet<&String> = [in_use, other].into();
    assert_eq!(both, [&mac_text, &pc_text].into());
}

#[test]
fn ux_sign_13_the_same_line_changed_on_both_computers_keeps_both_versions() {
    let dir = tempfile::tempdir().unwrap();
    let [mut mac, mut pc] = changed_on_both(dir.path(), "one", "from the Mac", "from the PC");
    // The newest is used, and no AI tool gets the other one as a file.
    assert_eq!(mac.skills.travel["notes"].len(), 1);
    let kept = mac.kept();
    let [(in_use, other)] = &kept[..] else {
        panic!("{kept:?}");
    };
    assert_eq!(in_use, mac.text("notes"));
    let both: BTreeSet<&str> = [in_use.as_str(), other].into();
    assert_eq!(both, ["from the Mac", "from the PC"].into());
    assert_eq!(pc.kept(), kept);

    // It stays through other changes, until the person says which one stays.
    let edited = format!("{in_use}\n\nMore.\n");
    mac.save("notes", &edited);
    mac.sync(true);
    assert_eq!(pc.sync(true), 1);
    assert_eq!(pc.kept(), [(edited.clone(), other.clone())]);
    pc.settle(&edited);
    assert!(mac.kept().is_empty() && pc.kept().is_empty());
    assert_eq!((mac.sync(true), pc.sync(true)), (0, 0));
    assert_eq!((mac.text("notes"), pc.text("notes")), (&*edited, &*edited));
}

#[test]
fn the_kept_text_can_be_the_one_that_stays() {
    let dir = tempfile::tempdir().unwrap();
    let [mut mac, mut pc] = changed_on_both(dir.path(), "one", "from the Mac", "from the PC");
    let [(_, other)] = &mac.kept()[..] else {
        panic!();
    };
    let shown = kept_in(&mac.settings, dir.path(), None).unwrap();
    mac.settle(other);
    // The PC was shown the same two, and answers when it is settled.
    assert!(!settle_in(&pc.settings, dir.path(), None, &shown, Some("late".into())).unwrap());
    mac.sync(true);
    assert_eq!(pc.sync(true), 1);
    assert_eq!(pc.text("notes"), other);
    assert!(mac.kept().is_empty() && pc.kept().is_empty());
    assert_eq!((mac.sync(true), pc.sync(true)), (0, 0));
}

#[test]
fn choosing_what_is_still_here_counts_while_the_others_waits_for_a_yes() {
    let (dir, away) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut mac = Computer::new(dir.path(), "mac");
    mac.save("notes", "one");
    mac.sync(true);
    let mut pc = apart(away.path(), "pc", &mac);
    pc.save("notes", "from the PC");
    pc.once(true);
    mac.save("notes", "from the Mac");
    mac.once(true);
    meet(&mac, &pc);
    // The PC's may be the newest; the person has not said yes to it here.
    mac.once(false);
    mac.settle("from the Mac");
    for _ in 0..2 {
        mac.once(true);
        meet(&mac, &pc);
        pc.once(true);
    }
    assert_eq!(mac.text("notes"), "from the Mac");
    assert_eq!(pc.text("notes"), "from the Mac");
    assert!(mac.kept().is_empty() && pc.kept().is_empty());
}

#[test]
fn an_answer_never_takes_out_what_makes_it_a_skill() {
    let dir = tempfile::tempdir().unwrap();
    let [mac, _pc] = changed_on_both(dir.path(), "one", "from the Mac", "from the PC");
    let shown = kept_in(&mac.settings, &mac.folder, None).unwrap();
    settle_in(&mac.settings, &mac.folder, None, &shown, None).unwrap_err();
    assert_eq!(kept_in(&mac.settings, &mac.folder, None).unwrap(), shown);
}

#[test]
fn an_answer_and_an_edit_made_at_the_same_time_both_count() {
    let dir = tempfile::tempdir().unwrap();
    let away = tempfile::tempdir().unwrap();
    let [mut mac, mut pc] = changed_on_both(dir.path(), "one", "from the Mac", "from the PC");
    let in_use = mac.kept()[0].0.clone();
    copy(dir.path(), away.path());
    pc.folder = away.path().into();
    mac.settle(&in_use);
    pc.save("notes", "edited meanwhile");
    pc.once(true);
    copy(dir.path(), away.path());
    copy(away.path(), dir.path());
    for _ in 0..3 {
        mac.once(true);
        pc.once(true);
        copy(dir.path(), away.path());
        copy(away.path(), dir.path());
    }
    assert_eq!(mac.text("notes"), "edited meanwhile");
    assert_eq!(mac.skills.travel, pc.skills.travel);
    assert!(mac.kept().is_empty(), "{:?}", mac.kept());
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
        (
            texts(&[("SKILL.md", "s"), ("a.md", "a, changed"), ("x/run", "x")]),
            SkillTexts::new()
        )
    );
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
    let kept = mac.kept();
    let texts: BTreeSet<&str> = kept.iter().flat_map(|(one, two)| [&**one, two]).collect();
    assert_eq!(texts, ["a0\nb\nc1\n", "a\nb\nc2\n"].into());
    assert_eq!(mac.skills.travel, pc.skills.travel);
}

/// A computer with its own copy of the folder, as it has while the others
/// cannot reach it.
fn apart(dir: &Path, name: &str, like: &Computer) -> Computer {
    copy(&like.folder, dir);
    let mut computer = Computer::new(dir, name);
    computer.skills = like.skills.clone();
    computer.seen = like.seen.clone();
    computer
}

fn meet(one: &Computer, other: &Computer) {
    copy(&one.folder, &other.folder);
    copy(&other.folder, &one.folder);
}

#[test]
fn edits_that_crossed_twice_still_come_together() {
    let (dir, away) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut mac = Computer::new(dir.path(), "mac");
    mac.save("notes", "a\n\nb\n\nc\n");
    mac.sync(true);
    let mut pc = apart(away.path(), "pc", &mac);
    pc.save("notes", "a\n\nb\n\nc1\n");
    pc.once(true);
    mac.save("notes", "a1\n\nb\n\nc\n");
    mac.once(true);
    // Each gets the other's edit, and joins it with another one of its own.
    let (from_mac, from_pc) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    copy(dir.path(), from_mac.path());
    copy(away.path(), from_pc.path());
    copy(from_pc.path(), dir.path());
    mac.once(true);
    pc.save("notes", "a\n\nb1\n\nc1\n");
    pc.once(true);
    copy(from_mac.path(), away.path());
    pc.once(true);
    for _ in 0..3 {
        meet(&mac, &pc);
        mac.once(true);
        pc.once(true);
    }
    assert_eq!(mac.text("notes"), "a1\n\nb1\n\nc1\n");
    assert_eq!(mac.skills.travel, pc.skills.travel);
    assert!(mac.kept().is_empty(), "{:?}", mac.kept());
}

#[test]
fn a_line_taken_out_stays_out_when_what_it_was_made_on_is_lost_too() {
    let (dir, away) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut mac = Computer::new(dir.path(), "mac");
    mac.save("notes", "a\n\nb\n\nc\n");
    mac.sync(true);
    let mut pc = apart(away.path(), "pc", &mac);
    mac.save("notes", "a1\n\nb\n\nc\n");
    mac.once(true);
    pc.save("notes", "a\n\nb\n\nc1\n");
    pc.once(true);
    copy(away.path(), dir.path());
    let sent = tempfile::tempdir().unwrap();
    copy(dir.path(), sent.path());
    // The Mac joins the two, takes its own change back, and loses both.
    mac.sync(true);
    assert_eq!(mac.text("notes"), "a1\n\nb\n\nc1\n");
    mac.save("notes", "a\n\nb\n\nc1\n");
    mac.sync(true);
    std::fs::remove_dir_all(dir.path().join("members")).unwrap();
    copy(sent.path(), dir.path());
    pc.save("notes", "a\n\nb1\n\nc1\n");
    pc.once(true);
    for _ in 0..3 {
        meet(&mac, &pc);
        mac.once(true);
        pc.once(true);
    }
    assert_eq!(mac.text("notes"), "a\n\nb1\n\nc1\n");
    assert_eq!(pc.text("notes"), mac.text("notes"));
}

#[test]
fn a_settled_text_is_not_kept_again_by_another_computers_join() {
    let (dir, away) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut mac = Computer::new(dir.path(), "mac");
    mac.save("notes", "one");
    mac.sync(true);
    let mut pc = apart(away.path(), "pc", &mac);
    pc.save("notes", "from the PC");
    pc.once(true);
    mac.save("notes", "from the Mac");
    mac.once(true);
    let from_mac = tempfile::tempdir().unwrap();
    copy(dir.path(), from_mac.path());
    copy(away.path(), dir.path());
    mac.once(true);
    // Made in the same second, either one can be the newest.
    let (chosen, _) = mac.kept().remove(0);
    mac.settle(&chosen);
    assert!(mac.kept().is_empty());
    // Meanwhile the PC adds a file, and joins what it has.
    let files = pc.skills.travel.get_mut("notes").unwrap();
    files.insert("more.md".into(), "more".into());
    pc.once(true);
    copy(from_mac.path(), away.path());
    pc.once(true);
    assert_eq!(pc.kept().len(), 1);
    for _ in 0..3 {
        meet(&mac, &pc);
        mac.once(true);
        pc.once(true);
    }
    assert!(mac.kept().is_empty(), "{:?}", mac.kept());
    assert_eq!(mac.text("notes"), chosen);
    assert_eq!(mac.skills.travel["notes"]["more.md"], "more");
    assert_eq!(mac.skills.travel, pc.skills.travel);
}

/// Edits in one millisecond have no newest.
fn a_moment_later() {
    std::thread::sleep(std::time::Duration::from_millis(5));
}

#[test]
fn a_text_that_was_in_use_for_a_while_is_kept_when_another_takes_its_place() {
    let (dir, away) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut mac = Computer::new(dir.path(), "mac");
    mac.save("notes", "one");
    mac.sync(true);
    let mut pc = apart(away.path(), "pc", &mac);
    pc.save("notes", "from the PC");
    pc.once(true);
    a_moment_later();
    mac.save("notes", "from the Mac");
    mac.once(true);
    let from_mac = tempfile::tempdir().unwrap();
    copy(dir.path(), from_mac.path());
    copy(away.path(), dir.path());
    mac.sync(true);
    assert_eq!(
        mac.kept(),
        [("from the Mac".to_owned(), "from the PC".to_owned())]
    );

    // The PC adds a file, then joins the Mac's edit, then the Mac's join.
    a_moment_later();
    let files = pc.skills.travel.get_mut("notes").unwrap();
    files.insert("more.md".into(), "more".into());
    pc.once(true);
    copy(from_mac.path(), away.path());
    pc.sync(true);
    copy(dir.path(), away.path());
    pc.sync(true);
    assert_eq!(
        pc.kept(),
        [("from the PC".to_owned(), "from the Mac".to_owned())]
    );

    a_moment_later();
    mac.save("notes", "from the Mac, again");
    mac.once(true);
    for _ in 0..3 {
        meet(&mac, &pc);
        mac.once(true);
        pc.once(true);
    }
    assert_eq!(mac.text("notes"), "from the Mac, again");
    assert_eq!(mac.skills.travel, pc.skills.travel);
    // No one was asked, so nothing is gone.
    let kept = mac.kept();
    assert!(
        kept.iter().any(|(_, text)| text == "from the PC"),
        "{kept:?}"
    );
    assert_eq!(pc.kept(), kept);
}

#[test]
fn the_text_that_stays_is_kept_when_a_third_computers_takes_its_place() {
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let mut mac = Computer::new(dirs[0].path(), "mac");
    mac.save("notes", "one");
    mac.sync(true);
    let mut pc = apart(dirs[1].path(), "pc", &mac);
    let mut phone = apart(dirs[2].path(), "phone", &mac);
    pc.save("notes", "from the PC");
    pc.once(true);
    a_moment_later();
    mac.save("notes", "from the Mac");
    mac.once(true);
    a_moment_later();
    phone.save("notes", "from the phone");
    phone.once(true);
    copy(&mac.folder, &phone.folder);
    phone.sync(true);
    assert_eq!(
        phone.kept(),
        [("from the phone".to_owned(), "from the Mac".to_owned())]
    );

    a_moment_later();
    pc.save("notes", "from the PC, again");
    pc.once(true);
    copy(&pc.folder, &mac.folder);
    mac.sync(true);
    assert_eq!(
        mac.kept(),
        [("from the PC, again".to_owned(), "from the Mac".to_owned())]
    );
    a_moment_later();
    mac.settle("from the Mac");
    mac.once(true);
    assert!(mac.kept().is_empty());

    for _ in 0..3 {
        meet(&mac, &pc);
        meet(&mac, &phone);
        copy(&mac.folder, &pc.folder);
        mac.once(true);
        pc.once(true);
        phone.once(true);
    }
    assert_eq!(mac.text("notes"), "from the phone");
    assert_eq!(mac.skills.travel, pc.skills.travel);
    assert_eq!(mac.skills.travel, phone.skills.travel);
    // The one the person chose still waits; the one they let go does not.
    assert_eq!(
        mac.kept(),
        [("from the phone".to_owned(), "from the Mac".to_owned())]
    );
}

#[test]
fn a_line_taken_out_stays_out_when_three_edits_meet() {
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let mut mac = Computer::new(dirs[0].path(), "mac");
    mac.save("notes", "a\n\nb\n\nc\n");
    mac.sync(true);
    let mut old = apart(dirs[2].path(), "old", &mac);
    mac.save("notes", "a\n\nb\n\nc\n\nmore\n");
    mac.sync(true);
    let mut pc = apart(dirs[1].path(), "pc", &mac);
    pc.save("notes", "a1\n\nb\n\nc\n\nmore\n");
    pc.once(true);
    mac.save("notes", "a\n\nb\n\nc\n");
    mac.once(true);
    old.save("notes", "a\n\nb1\n\nc\n");
    old.once(true);
    copy(&pc.folder, &mac.folder);
    copy(&old.folder, &mac.folder);
    for _ in 0..3 {
        mac.once(true);
    }
    assert_eq!(mac.text("notes"), "a1\n\nb1\n\nc\n");
}

#[test]
fn a_line_only_one_of_two_same_named_skills_had_is_no_line_taken_out() {
    let dir = tempfile::tempdir().unwrap();
    let late = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(late.path(), "pc");
    mac.save("notes", "Ask first.\nRun tests.\n");
    mac.look();
    pc.save("notes", "Ask first.\nTag it.\n");
    pc.look();
    meet(&mac, &pc);
    mac.save("notes", "Ask Sam first.\nRun tests.\n");
    mac.look();
    pc.save("notes", "Ask first.\nTag and push it.\n");
    pc.look();
    meet(&mac, &pc);
    mac.sync(true);
    let kept = mac.kept();
    let texts: BTreeSet<&str> = kept.iter().flat_map(|(one, two)| [&**one, two]).collect();
    let both = [
        "Ask Sam first.\nRun tests.\n",
        "Ask first.\nTag and push it.\n",
    ];
    assert_eq!(texts, both.into());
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
    let kept = mac.kept();
    for text in ["m2", "p2", "a", "b"] {
        let held = all.values().chain(kept.iter().map(|(_, text)| text));
        assert!(
            held.into_iter().any(|held| held == text),
            "{text}: {all:?} {kept:?}"
        );
    }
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
