// SPDX-License-Identifier: Apache-2.0
use super::*;

/// One of the person's computers. An offer is taken when `takes` says so.
struct Computer {
    settings: ShareSettings,
    folder: std::path::PathBuf,
    skills: BTreeMap<String, SkillTexts>,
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
            skills: BTreeMap::new(),
            seen: AllSeen::new(),
        }
    }

    fn save(&mut self, name: &str, text: &str) {
        let files = SkillTexts::from([("SKILL.md".to_owned(), text.to_owned())]);
        self.skills.insert(name.into(), files);
    }

    fn look(&mut self) -> Vec<Offer> {
        pass(&self.settings, &self.folder, &self.skills, &mut self.seen).unwrap()
    }

    /// A pass; the person's list or the tools get what is offered, and a
    /// second pass sees that.
    fn sync(&mut self, takes: bool) -> usize {
        let offers = self.look();
        for offer in &offers {
            self.seen.get_mut(&offer.name).unwrap().there = offer.version.clone();
            if takes {
                self.skills.insert(offer.name.clone(), offer.files.clone());
            }
        }
        assert!(self.look().is_empty());
        offers.len()
    }

    fn text(&self, name: &str) -> &str {
        &self.skills[name]["SKILL.md"]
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
    pc.skills.clear();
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
    assert_eq!(mac.skills, pc.skills);
    assert_eq!((mac.sync(true), pc.sync(true)), (0, 0));
}
