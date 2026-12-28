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
        let offers = self.look();
        for offer in &offers {
            self.seen.get_mut(&offer.name).unwrap().there = offer.version.clone();
            if takes {
                self.skills
                    .travel
                    .insert(offer.name.clone(), offer.files.clone());
            }
        }
        assert!(self.look().is_empty());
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

#[test]
fn both_changed_comes_to_rest_on_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac");
    let mut pc = Computer::new(dir.path(), "pc");
    mac.save("notes", "one");
    mac.sync(true);
    pc.sync(true);
    mac.save("notes", "from the Mac");
    pc.save("notes", "from the PC");
    for _ in 0..3 {
        mac.sync(true);
        pc.sync(true);
    }
    assert_eq!(mac.text("notes"), "from the PC");
    assert_eq!(mac.skills.travel, pc.skills.travel);
    assert_eq!((mac.sync(true), pc.sync(true)), (0, 0));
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
