// SPDX-License-Identifier: Apache-2.0
use super::*;

/// One of the person's computers: its own ids for the same Spaces.
struct Computer {
    name: &'static str,
    folder: std::path::PathBuf,
    spaces: Vec<&'static str>,
    order: SidebarOrder,
    held: Held,
}

impl Computer {
    fn new(folder: &Path, name: &'static str, spaces: &[&'static str]) -> Self {
        Self {
            name,
            folder: folder.to_path_buf(),
            spaces: spaces.to_vec(),
            order: SidebarOrder::default(),
            held: None,
        }
    }

    /// `rows` as the person sees them, Spaces by name.
    fn arrange(&mut self, rows: &[&str]) {
        let own = |row: &&str| match row.strip_prefix(SPACE) {
            Some(space) => format!("{SPACE}{}-{space}", self.name),
            None => row.to_string(),
        };
        self.order.shown = Some(rows.iter().map(own).collect());
    }

    fn shows(&self) -> Vec<String> {
        let own = format!("{SPACE}{}-", self.name);
        let rows = self.order.shown.iter().flatten();
        rows.map(|row| row.replace(&own, SPACE)).collect()
    }

    /// A pass; `true` when the order here changed.
    fn sync(&mut self) -> bool {
        let settings: ShareSettings = serde_json::from_value(serde_json::json!({
            "member_id": self.name, "member_name": self.name, "folder": self.folder,
            "device_id": self.name,
        }))
        .unwrap();
        let ids = self.spaces.iter();
        let spaces =
            Spaces::new(ids.map(|space| (format!("{}-{space}", self.name), space.to_string())));
        let take = pass(
            &settings,
            &self.folder,
            &spaces,
            &self.order,
            &mut self.held,
        )
        .unwrap();
        let changed = take.is_some();
        self.order = take.unwrap_or_else(|| self.order.clone());
        changed
    }
}

fn versions(folder: &Path) -> usize {
    let known = |id: &str| (id == SIDEBAR).then_some(());
    let read = read_versions(folder, ORDER_DIR, known).unwrap();
    read.parts.get(&()).map_or(0, Vec::len)
}

#[test]
fn ux_sign_14_an_order_made_on_one_computer_shows_on_the_other() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac", &["Work", "Home"]);
    let mut pc = Computer::new(dir.path(), "pc", &["Home", "Work"]);
    // Never arranged: nothing to send.
    assert_eq!(
        (mac.sync(), pc.sync(), versions(dir.path())),
        (false, false, 0)
    );

    mac.arrange(&["space:Work", "folder:Recipes", "space:Home"]);
    mac.sync();
    assert!(pc.sync());
    assert_eq!(pc.shows(), ["space:Work", "folder:Recipes", "space:Home"]);

    pc.arrange(&["folder:Recipes", "space:Home"]);
    pc.order.more = vec!["space:pc-Work".into()];
    pc.sync();
    assert!(mac.sync());
    assert_eq!(mac.shows(), ["folder:Recipes", "space:Home"]);
    assert_eq!(mac.order.more, ["space:mac-Work"]);
    // In step: nothing more moves or is written.
    assert_eq!(
        (mac.sync(), pc.sync(), versions(dir.path())),
        (false, false, 2)
    );
}

#[test]
fn a_space_still_to_arrive_keeps_its_place_even_when_the_list_is_moved_before_that() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac", &["A", "B", "C"]);
    let mut pc = Computer::new(dir.path(), "pc", &["A", "C"]);
    mac.arrange(&["space:A", "space:B", "space:C"]);
    mac.sync();
    pc.sync();
    assert_eq!(pc.shows(), ["space:A", "space:C"]);
    assert_eq!((pc.sync(), versions(dir.path())), (false, 1));

    pc.arrange(&["space:C", "space:A"]);
    pc.sync();
    mac.sync();
    assert_eq!(mac.shows(), ["space:C", "space:A", "space:B"]);
    pc.spaces.push("B");
    assert!(pc.sync());
    assert_eq!(pc.shows(), ["space:C", "space:A", "space:B"]);
}

#[test]
fn a_computer_that_joins_takes_the_librarys_order_and_the_last_to_arrive_wins() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac", &["A", "B"]);
    let mut pc = Computer::new(dir.path(), "pc", &["A", "B"]);
    mac.arrange(&["space:A", "space:B"]);
    mac.sync();
    pc.arrange(&["space:B", "space:A"]);
    assert!(pc.sync());
    assert_eq!(pc.shows(), ["space:A", "space:B"]);

    mac.arrange(&["space:B", "space:A"]);
    pc.arrange(&["folder:X", "space:A", "space:B"]);
    mac.sync();
    pc.sync();
    assert!(mac.sync());
    assert_eq!(mac.shows(), pc.shows());
    assert_eq!(mac.shows(), ["folder:X", "space:A", "space:B"]);
}

#[test]
fn a_renamed_space_keeps_its_place_and_a_deleted_one_goes() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac", &["A", "B"]);
    mac.arrange(&["space:B", "space:A"]);
    mac.sync();
    let mut pc = Computer::new(dir.path(), "pc", &["A", "B", "C"]);
    pc.sync();
    // The same Space, renamed from B to C: its id stays.
    let spaces = Spaces::new([("1".to_owned(), "C".to_owned())].into_iter());
    let order = SidebarOrder {
        shown: Some(vec!["space:1".into(), "space:gone".into()]),
        ..Default::default()
    };
    assert_eq!(spaces.as_library(&order).shown.unwrap(), ["space:C"]);

    pc.spaces.retain(|space| *space != "A");
    pc.sync();
    // The one deleted on one computer is still on the other, and stays there.
    assert!(!mac.sync());
    assert_eq!(mac.shows(), ["space:B", "space:A"]);
}

#[test]
fn an_order_waits_while_a_version_is_not_whole() {
    let dir = tempfile::tempdir().unwrap();
    let mut mac = Computer::new(dir.path(), "mac", &["A", "B"]);
    mac.arrange(&["space:B", "space:A"]);
    mac.sync();
    let kept = dir.path().join("members/mac/order/sidebar");
    let file = std::fs::read_dir(&kept)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::write(&file, "{").unwrap();
    let mut pc = Computer::new(dir.path(), "pc", &["A", "B"]);
    pc.arrange(&["space:A", "space:B"]);
    assert!(!pc.sync());
    assert_eq!(pc.shows(), ["space:A", "space:B"]);
}
