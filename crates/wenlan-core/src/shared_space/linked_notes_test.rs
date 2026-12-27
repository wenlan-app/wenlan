// SPDX-License-Identifier: Apache-2.0
//! One Obsidian vault linked on both computers of a library.

use super::super::library;
use super::super::sync_tests::{lib_settle, library_pair, tick, titled, Member};
use super::DIR;

thread_local! {
    /// The vault folder linked on every computer of a test.
    pub(crate) static VAULT_FOLDER: std::cell::RefCell<Option<&'static str>> =
        const { std::cell::RefCell::new(None) };
}

fn link(folder: Option<&'static str>) {
    VAULT_FOLDER.with(|linked| *linked.borrow_mut() = folder);
}

/// The vault's note `plan.md`, made a page the way the page watcher does.
async fn vault_note(computer: &Member, text: &str) -> String {
    let id = crate::pages::new_page_id();
    let relative = "brain/plan.md";
    let path = computer.pages().join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let note = format!("---\norigin_id: {id}\n---\n\n{text}\n");
    std::fs::write(&path, &note).unwrap();
    crate::sources::page_watcher::create_adopted_page(
        &computer.db,
        &computer.pages(),
        relative,
        &id,
        &note,
        "plan",
    )
    .await
    .unwrap();
    id
}

async fn active(computer: &Member) -> Vec<(String, String)> {
    let mut pages: Vec<_> = computer
        .db
        .list_pages_by_space("active", None, 1_000_000, 0)
        .await
        .unwrap()
        .into_iter()
        .map(|page| (page.title, page.content))
        .collect();
    pages.sort();
    pages
}

fn one(title: &str, text: &str) -> Vec<(String, String)> {
    vec![(title.to_string(), text.to_string())]
}

#[tokio::test]
async fn a_vault_on_both_computers_gives_each_note_one_page() {
    let chosen = tempfile::tempdir().unwrap();
    let (a, b) = library_pair(chosen.path()).await;
    link(Some("brain"));
    let on_a = vault_note(&a, "Launch in March.").await;
    let on_b = vault_note(&b, "Launch in March.").await;
    lib_settle(&a, &b, chosen.path()).await;
    for computer in [&a, &b] {
        assert_eq!(active(computer).await, one("plan", "Launch in March."));
    }

    // An edit goes through the vault; the library brings nothing beside it.
    tick().await;
    a.edit(&on_a, "Launch in May.").await;
    lib_settle(&a, &b, chosen.path()).await;
    b.edit(&on_b, "Launch in May.").await;
    lib_settle(&a, &b, chosen.path()).await;
    for computer in [&a, &b] {
        assert_eq!(active(computer).await, one("plan", "Launch in May."));
    }

    // A computer without the vault gets the note, once.
    link(None);
    let c = Member::new("Third").await;
    c.lib_sync(chosen.path(), Some(&a.library_member_id()))
        .await
        .unwrap();
    assert_eq!(active(&c).await, one("plan", "Launch in May."));
}

#[tokio::test]
async fn a_note_the_library_brought_first_is_put_away_only_here() {
    let chosen = tempfile::tempdir().unwrap();
    let (a, b) = library_pair(chosen.path()).await;
    link(Some("brain"));
    let on_a = vault_note(&a, "Launch in March.").await;
    lib_settle(&a, &b, chosen.path()).await;
    assert_eq!(b.content(&on_a).await, "Launch in March.");

    let on_b = vault_note(&b, "Launch in March.").await;
    lib_settle(&a, &b, chosen.path()).await;
    assert_eq!(active(&b).await, one("plan", "Launch in March."));
    assert_eq!(b.page(&on_b).await.unwrap().status, "active");
    assert_eq!(b.page(&on_a).await.unwrap().status, "archived");
    assert_eq!(a.page(&on_a).await.unwrap().status, "active");

    // Also once the vault is no longer linked here.
    link(None);
    lib_settle(&b, &b, chosen.path()).await;
    link(Some("brain"));
    lib_settle(&a, &b, chosen.path()).await;
    assert_eq!(a.page(&on_a).await.unwrap().status, "active");
}

#[tokio::test]
async fn a_lock_set_here_goes_over_to_the_note_that_stays() {
    // The second time, the lock is the other vault's own: its notes wait for
    // the person's yes to AI changes, which this computer already has.
    for by_the_person_here in [true, false] {
        let chosen = tempfile::tempdir().unwrap();
        let (a, b) = library_pair(chosen.path()).await;
        link(Some("brain"));
        let on_a = vault_note(&a, "Launch in March.").await;
        if !by_the_person_here {
            a.db.set_page_review_required(&on_a, true).await.unwrap();
        }
        lib_settle(&a, &b, chosen.path()).await;
        if by_the_person_here {
            b.db.set_page_review_required(&on_a, true).await.unwrap();
        }
        assert!(b.page(&on_a).await.unwrap().review_required);

        let on_b = vault_note(&b, "Launch in March.").await;
        lib_settle(&a, &b, chosen.path()).await;
        assert_eq!(b.page(&on_a).await.unwrap().status, "archived");
        let stays = b.page(&on_b).await.unwrap();
        assert_eq!(
            (stays.status.as_str(), stays.review_required),
            ("active", by_the_person_here)
        );
    }
}

#[tokio::test]
async fn different_notes_at_one_path_are_both_kept() {
    let chosen = tempfile::tempdir().unwrap();
    let (a, b) = library_pair(chosen.path()).await;
    link(Some("brain"));
    vault_note(&a, "The wedding.").await;
    vault_note(&b, "The kitchen.").await;
    lib_settle(&a, &b, chosen.path()).await;
    for computer in [&a, &b] {
        assert_eq!(active(computer).await.len(), 2);
        assert!(titled(computer, "plan").await.is_some());
    }
}

/// Passes with the vault linked only where `on_a` and `on_b` say so.
async fn settle_linked(a: &Member, on_a: bool, b: &Member, on_b: bool, chosen: &std::path::Path) {
    let me = a.library_member_id();
    for _ in 0..4 {
        link(on_a.then_some("brain"));
        a.lib_sync(chosen, None).await.unwrap();
        link(on_b.then_some("brain"));
        b.lib_sync(chosen, Some(&me)).await.unwrap();
    }
}

#[tokio::test]
async fn a_page_that_went_on_after_its_vault_was_unlinked_comes_over() {
    let chosen = tempfile::tempdir().unwrap();
    let (a, b) = library_pair(chosen.path()).await;
    link(Some("brain"));
    let on_a = vault_note(&a, "Launch in March.").await;
    let on_b = vault_note(&b, "Launch in March.").await;
    lib_settle(&a, &b, chosen.path()).await;

    // Unlinked on A only: still the same note, so nothing changes.
    settle_linked(&a, false, &b, true, chosen.path()).await;
    assert_eq!(active(&b).await, one("plan", "Launch in March."));

    // Edited there since, which no vault brings here.
    tick().await;
    a.edit(&on_a, "Launch in June.").await;
    settle_linked(&a, false, &b, true, chosen.path()).await;
    assert_eq!(b.content(&on_a).await, "Launch in June.");
    assert_eq!(b.content(&on_b).await, "Launch in March.");
}

#[tokio::test]
async fn a_page_put_away_comes_back_when_the_note_here_is_gone() {
    let chosen = tempfile::tempdir().unwrap();
    let (a, b) = library_pair(chosen.path()).await;
    link(Some("brain"));
    let on_a = vault_note(&a, "Launch in March.").await;
    lib_settle(&a, &b, chosen.path()).await;
    let on_b = vault_note(&b, "Launch in March.").await;
    lib_settle(&a, &b, chosen.path()).await;
    assert_eq!(b.page(&on_a).await.unwrap().status, "archived");

    // B leaves the vault and deletes its page; A goes on with the note.
    let page = b.page(&on_b).await.unwrap();
    b.db.archive_page_at_version(&on_b, page.version)
        .await
        .unwrap()
        .unwrap();
    tick().await;
    a.edit(&on_a, "Launch in June.").await;
    settle_linked(&a, true, &b, false, chosen.path()).await;
    for computer in [&a, &b] {
        assert_eq!(active(computer).await, one("plan", "Launch in June."));
    }
}

#[tokio::test]
async fn a_page_waits_for_the_list_of_the_computer_it_comes_from() {
    let chosen = tempfile::tempdir().unwrap();
    let (a, b) = library_pair(chosen.path()).await;
    let me = a.library_member_id();
    link(Some("brain"));
    let on_a = vault_note(&a, "Launch in March.").await;
    vault_note(&b, "Launch in March.").await;
    a.lib_sync(chosen.path(), None).await.unwrap();
    // The cloud drive has not brought A's list yet.
    let lists = library::engine_folder(chosen.path()).join(DIR);
    let away = chosen.path().join("away");
    std::fs::rename(&lists, &away).unwrap();
    b.lib_sync(chosen.path(), Some(&me)).await.unwrap();
    assert!(b.page(&on_a).await.is_none());
    assert_eq!(active(&b).await, one("plan", "Launch in March."));
}

#[tokio::test]
async fn a_page_put_away_and_deleted_since_stays_deleted() {
    let chosen = tempfile::tempdir().unwrap();
    let (a, b) = library_pair(chosen.path()).await;
    link(Some("brain"));
    let on_a = vault_note(&a, "Launch in March.").await;
    lib_settle(&a, &b, chosen.path()).await;
    let on_b = vault_note(&b, "Launch in March.").await;
    lib_settle(&a, &b, chosen.path()).await;
    assert_eq!(b.page(&on_a).await.unwrap().status, "archived");

    tick().await;
    for (computer, id) in [(&a, &on_a), (&b, &on_b)] {
        let page = computer.page(id).await.unwrap();
        computer
            .db
            .archive_page_at_version(id, page.version)
            .await
            .unwrap()
            .unwrap();
    }
    settle_linked(&a, true, &b, false, chosen.path()).await;
    for computer in [&a, &b] {
        assert!(active(computer).await.is_empty());
    }
}

#[tokio::test]
async fn an_edit_after_the_other_computer_left_the_vault_is_shared() {
    let chosen = tempfile::tempdir().unwrap();
    let (a, b) = library_pair(chosen.path()).await;
    link(Some("brain"));
    vault_note(&a, "Launch in March.").await;
    let on_b = vault_note(&b, "Launch in March.").await;
    lib_settle(&a, &b, chosen.path()).await;
    settle_linked(&a, false, &b, true, chosen.path()).await;

    tick().await;
    b.edit(&on_b, "Launch in June.").await;
    settle_linked(&a, false, &b, true, chosen.path()).await;
    assert_eq!(a.content(&on_b).await, "Launch in June.");
}

#[tokio::test]
async fn a_page_put_away_and_deleted_for_good_here_stays_on_the_other_computer() {
    let chosen = tempfile::tempdir().unwrap();
    let (a, b) = library_pair(chosen.path()).await;
    link(Some("brain"));
    let on_a = vault_note(&a, "Launch in March.").await;
    lib_settle(&a, &b, chosen.path()).await;
    let on_b = vault_note(&b, "Launch in March.").await;
    lib_settle(&a, &b, chosen.path()).await;

    tick().await;
    b.delete_for_good(&on_a).await;
    b.edit(&on_b, "Launch in June.").await;
    settle_linked(&a, false, &b, true, chosen.path()).await;
    assert_eq!(a.page(&on_a).await.unwrap().status, "active");
    assert_eq!(a.content(&on_b).await, "Launch in June.");
    assert!(b.page(&on_a).await.is_none());
}
