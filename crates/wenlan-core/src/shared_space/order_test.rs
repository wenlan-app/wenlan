// SPDX-License-Identifier: Apache-2.0
use super::super::sync_tests::{library_pair, Member};
use super::*;
use std::path::PathBuf;

impl Member {
    async fn ids(&self) -> Spaces {
        let spaces = self.db.list_spaces().await.unwrap().into_iter();
        Spaces::new(spaces.map(|space| (space.id, space.name)))
    }

    /// The person drags the rows into this order, Spaces by name.
    async fn arrange(&self, shown: &[&str], more: &[&str]) {
        let rows = |rows: &[&str]| rows.iter().map(|row| row.to_string()).collect();
        let order = SidebarOrder {
            shown: Some(rows(shown)),
            more: rows(more),
            ..Default::default()
        };
        let order = looked_up(&order, &self.ids().await.ids);
        sidebar_order::save(&self.db, &order).await.unwrap();
    }

    /// The rows as the person sees them, then the ones under More.
    async fn rows(&self) -> (Vec<String>, Vec<String>) {
        let order = sidebar_order::load(&self.db).await.unwrap();
        let order = looked_up(&order, &self.ids().await.names);
        (order.shown.unwrap_or_default(), order.more)
    }

    async fn shows(&self) -> Vec<String> {
        self.rows().await.0
    }

    /// The person drags the folders inside `parent` into this order.
    async fn arrange_inside(&self, parent: &str, names: &[&str]) {
        let mut order = sidebar_order::load(&self.db).await.unwrap();
        let names = names.iter().map(|name| name.to_string()).collect();
        order.inside.insert(parent.to_string(), names);
        sidebar_order::save(&self.db, &order).await.unwrap();
    }

    async fn inside(&self, parent: &str) -> Vec<String> {
        let mut order = sidebar_order::load(&self.db).await.unwrap();
        order.inside.remove(parent).unwrap_or_default()
    }

    async fn add_spaces(&self, names: &[&str]) {
        for name in names {
            self.db.create_space(name, None, false).await.unwrap();
        }
    }
}

/// Two computers of one person with the Spaces A, B and C.
async fn computers(folder: &Path) -> (Member, Member) {
    let (mac, pc) = library_pair(folder).await;
    mac.add_spaces(&["A", "B", "C"]).await;
    pc.add_spaces(&["C", "B", "A"]).await;
    (mac, pc)
}

async fn pass(one: &Member, folder: &Path) {
    let me = one.library_member_id();
    one.lib_sync(folder, Some(&me)).await.unwrap();
    exchange(&one.db, &one.settings()).await.unwrap();
}

/// The files of the order in the folder.
fn files(folder: &Path) -> Vec<PathBuf> {
    let members = super::super::library::engine_folder(folder).join("members");
    let inside = |dir: PathBuf| std::fs::read_dir(dir).into_iter().flatten().flatten();
    inside(members)
        .flat_map(|member| inside(member.path().join("order/sidebar")))
        .map(|file| file.path())
        .collect()
}

#[tokio::test]
async fn ux_sign_16_an_order_made_on_one_computer_shows_on_the_other() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let (mac, pc) = computers(folder).await;
    pass(&mac, folder).await;
    assert!(files(folder).is_empty(), "nothing was moved yet");

    mac.arrange(&["space:B", "folder:Recipes", "space:A"], &["space:C"])
        .await;
    pass(&mac, folder).await;
    pass(&pc, folder).await;
    assert_eq!(pc.rows().await, mac.rows().await);
    assert_eq!(pc.shows().await, ["space:B", "folder:Recipes", "space:A"]);

    pc.arrange(&["space:A", "space:C", "space:B"], &["folder:Recipes"])
        .await;
    pass(&pc, folder).await;
    pass(&mac, folder).await;
    assert_eq!(mac.rows().await, pc.rows().await);
    assert_eq!(mac.shows().await, ["space:A", "space:C", "space:B"]);
    pass(&pc, folder).await;
    assert_eq!(files(folder).len(), 2, "in step, nothing is written");
}

/// It carries the names of teams and linked folders, so a sync started before
/// people could sign in must not begin to send it by itself.
#[tokio::test]
async fn ux_sign_17_a_sync_by_itself_sends_no_order() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let (mac, _pc) = computers(folder).await;
    mac.arrange(&["space:B", "space:A"], &["space:C"]).await;
    let me = mac.library_member_id();
    mac.lib_sync(folder, Some(&me)).await.unwrap();
    assert!(files(folder).is_empty());
    exchange(&mac.db, &mac.settings()).await.unwrap();
    assert_eq!(files(folder).len(), 1);
}

#[tokio::test]
async fn the_newest_move_wins_whichever_computer_syncs_first() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let (mac, pc) = computers(folder).await;
    mac.arrange(&["space:A", "space:B", "space:C"], &[]).await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    pc.arrange(&["space:C", "space:B", "space:A"], &[]).await;
    pass(&pc, folder).await;
    pass(&mac, folder).await;
    pass(&pc, folder).await;
    let newest = ["space:C", "space:B", "space:A"];
    assert_eq!(
        (mac.shows().await, pc.shows().await),
        (
            newest.map(String::from).to_vec(),
            newest.map(String::from).to_vec()
        )
    );
}

#[tokio::test]
async fn a_space_deleted_or_renamed_on_one_computer_undoes_no_move_on_the_other() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let (mac, pc) = computers(folder).await;
    mac.arrange(&["space:A", "space:B", "folder:Recipes"], &["space:C"])
        .await;
    pass(&mac, folder).await;
    pass(&pc, folder).await;

    // Both before the other computer's next pass.
    mac.arrange(&["folder:Recipes", "space:B", "space:A"], &["space:C"])
        .await;
    pass(&mac, folder).await;
    pc.db.delete_space("B", "keep").await.unwrap();
    sidebar_order::follow_folder(&pc.db, "Recipes", Some("Cooking"))
        .await
        .unwrap();
    pass(&pc, folder).await;
    pass(&mac, folder).await;
    assert_eq!(mac.shows().await, ["folder:Recipes", "space:B", "space:A"]);
    // The folder's own name here keeps the place it had.
    assert_eq!(
        pc.shows().await,
        ["folder:Recipes", "space:A", "folder:Cooking"]
    );
}

#[tokio::test]
async fn a_space_still_to_arrive_keeps_its_place_also_when_a_row_is_moved_before_that() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let (mac, pc) = computers(folder).await;
    mac.add_spaces(&["New"]).await;
    mac.arrange(&["space:A", "space:New", "space:B", "space:C"], &[])
        .await;
    pass(&mac, folder).await;
    pass(&pc, folder).await;
    assert_eq!(pc.shows().await, ["space:A", "space:B", "space:C"]);

    pc.arrange(&["space:C", "space:A", "space:B"], &[]).await;
    pass(&pc, folder).await;
    pass(&mac, folder).await;
    let all = ["space:C", "space:A", "space:New", "space:B"];
    assert_eq!(mac.shows().await, all);
    pc.add_spaces(&["New"]).await;
    pass(&pc, folder).await;
    assert_eq!(pc.shows().await, all);
}

#[tokio::test]
async fn a_space_that_arrives_with_a_move_not_sent_yet_keeps_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let (mac, pc) = computers(folder).await;
    mac.add_spaces(&["New"]).await;
    mac.arrange(&["space:A", "space:New", "space:B", "space:C"], &[])
        .await;
    pass(&mac, folder).await;
    // The person moves a row here, then the pass brings the Space.
    pc.arrange(&["space:C", "space:A", "space:B"], &[]).await;
    pc.add_spaces(&["New"]).await;
    pass(&pc, folder).await;
    pass(&mac, folder).await;
    pass(&pc, folder).await;
    let all = ["space:C", "space:A", "space:New", "space:B"];
    assert_eq!(mac.shows().await, all);
    assert_eq!(pc.shows().await, all);
}

#[tokio::test]
async fn a_new_space_placed_before_a_newer_move_arrived_reaches_the_other_computer_too() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let (mac, pc) = computers(folder).await;
    mac.add_spaces(&["New"]).await;
    mac.arrange(&["space:A", "space:New", "space:B", "space:C"], &[])
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    pc.arrange(&["space:C", "space:A", "space:B"], &[]).await;
    pass(&pc, folder).await;
    pass(&mac, folder).await;
    pc.add_spaces(&["New"]).await;
    pass(&mac, folder).await;
    pass(&pc, folder).await;
    let all = ["space:C", "space:A", "space:New", "space:B"];
    assert_eq!(mac.shows().await, all);
    assert_eq!(pc.shows().await, all);
    let written = files(folder).len();
    pass(&mac, folder).await;
    pass(&pc, folder).await;
    assert_eq!(files(folder).len(), written, "in step, nothing is written");
}

#[tokio::test]
async fn an_order_inside_a_folder_reaches_the_other_computer_also_past_a_newer_move() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let (mac, pc) = computers(folder).await;
    mac.arrange_inside("Recipes", &["Soup", "Bread"]).await;
    pass(&mac, folder).await;
    pass(&pc, folder).await;
    assert_eq!(pc.inside("Recipes").await, ["Soup", "Bread"]);

    // One made on each computer before either sees the other's.
    mac.arrange_inside("Trips", &["Japan", "Alps"]).await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    pc.arrange_inside("Recipes", &["Bread", "Soup"]).await;
    pc.arrange_inside("Work", &["Plans", "Notes"]).await;
    for one in [&pc, &mac, &pc, &mac, &pc] {
        pass(one, folder).await;
    }
    for one in [&mac, &pc] {
        assert_eq!(one.inside("Recipes").await, ["Bread", "Soup"]);
        assert_eq!(one.inside("Trips").await, ["Japan", "Alps"]);
        assert_eq!(one.inside("Work").await, ["Plans", "Notes"]);
    }
    let written = files(folder).len();
    pass(&mac, folder).await;
    pass(&pc, folder).await;
    assert_eq!(files(folder).len(), written, "in step, nothing is written");
}

#[tokio::test]
async fn a_damaged_file_and_a_second_folder_from_google_drive_lose_no_order() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let (mac, pc) = computers(folder).await;
    mac.arrange(&["space:B", "space:A"], &["space:C"]).await;
    pass(&mac, folder).await;
    // Drive kept what the Mac wrote in a second folder.
    let sidebar = files(folder)[0].parent().unwrap().to_path_buf();
    let order = sidebar.parent().unwrap();
    std::fs::rename(order, order.with_file_name("order (1)")).unwrap();
    std::fs::create_dir_all(&sidebar).unwrap();
    let damaged = format!("{}.wlv", "0".repeat(64));
    std::fs::write(sidebar.join(damaged), "{").unwrap();
    pass(&pc, folder).await;
    assert_eq!(pc.shows().await, ["space:B", "space:A"]);
}

#[tokio::test]
async fn a_clock_that_is_ahead_stops_no_later_move_and_equal_times_still_agree() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let (mac, pc) = computers(folder).await;
    mac.arrange(&["space:A", "space:B", "space:C"], &[]).await;
    let mut ahead = sidebar_order::load_moved(&mac.db).await.unwrap();
    let seen = ahead.clone();
    ahead.at += 3_600_000;
    sidebar_order::take(&mac.db, &seen, &ahead).await.unwrap();
    pass(&mac, folder).await;
    pass(&pc, folder).await;

    // Both take the time right after the one that is ahead.
    mac.arrange(&["space:B", "space:C", "space:A"], &[]).await;
    pc.arrange(&["space:C", "space:A", "space:B"], &[]).await;
    pass(&mac, folder).await;
    pass(&pc, folder).await;
    pass(&mac, folder).await;
    assert_eq!(mac.shows().await, pc.shows().await);
    assert_ne!(mac.shows().await, ["space:A", "space:B", "space:C"]);

    // An order worked out from one that changed since is not taken.
    let now = mac.shows().await;
    sidebar_order::take(&mac.db, &seen, &ahead).await.unwrap();
    assert_eq!(mac.shows().await, now);
}

#[test]
fn a_row_the_library_lacks_stays_behind_the_nearest_one_that_is_left() {
    let order = |rows: &[&str]| SidebarOrder {
        shown: Some(rows.iter().map(|row| row.to_string()).collect()),
        ..Default::default()
    };
    let mut taken = order(&["folder:D", "folder:A", "folder:E"]);
    let here = order(&["folder:A", "space:gone", "folder:Cooking", "folder:D"]);
    keep_places(&mut taken, &here, |key| key.starts_with("folder:"));
    let kept = ["folder:D", "folder:A", "folder:Cooking", "folder:E"];
    assert_eq!(taken.shown.unwrap(), kept);
}

/// One computer gave the Space `plan` the folder `plan 2`, the other `plan`.
#[test]
fn ux_anywhere_25_a_folder_in_a_space_keeps_its_order_where_the_space_has_another_folder() {
    let given = crate::space_names::Given {
        spaces: [("Plan", "Plan"), ("plan", "plan 2")]
            .map(|(space, folder)| (space.to_string(), folder.to_string()))
            .into(),
        ..Default::default()
    };
    let spaces = Spaces::new(std::iter::empty()).in_folders(&given);
    let order = |path: &str| SidebarOrder {
        inside: [(path.to_string(), vec!["b".into(), "a".into()])].into(),
        ..Default::default()
    };
    let here = order("plan 2/Drafts");
    let sent = spaces.as_library(&here, &SidebarOrder::default());
    assert_eq!(sent, order("plan/Drafts"));
    assert!(!spaces.has_more(&here, &sent));
    let moved = |order| Moved {
        order,
        at: 1,
        ..Default::default()
    };
    let taken = spaces.as_here(&moved(sent), &Moved::default());
    assert_eq!(taken.inside, here.inside);
}
