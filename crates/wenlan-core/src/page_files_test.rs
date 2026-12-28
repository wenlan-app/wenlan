// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::db::tests::test_db;

fn card(title: &str, paths: &[&Path]) -> String {
    let mut text = format!("Intro.\n\n> [!material] {title}\n> 6 pictures, made with AI\n");
    for path in paths {
        text.push_str(&format!("> `{}`\n", path.display()));
    }
    text
}

async fn states(db: &MemoryDB, content: &str) -> Vec<(PageFileState, Vec<String>)> {
    look_at_page_files(db, "page_1", content)
        .await
        .unwrap()
        .into_iter()
        .map(|file| (file.state, file.changed_files))
        .collect()
}

#[test]
fn only_full_paths_inside_a_material_card_are_originals() {
    let content = "Run `/usr/bin/env`.\n\n> [!note] Not a card\n> `/a/note.mp4`\n\n\
        > [!Material] Water **glints**\n> 30 s video\n> ![Water](_attachments/w.jpg)\n\
        > `/films/water one.mp4` and `h.mp4`, `~/clips/`, `//server/x.mp4`\n>\n\
        > - `/films/water one.mp4`\n> - `C:\\films\\a.mov`\n\n> `/a/quote.mp4`\n\n\
        ```\n> [!material] In code\n> `/a/code.mp4`\n```\n";
    let found: Vec<(String, String)> = named_files(content)
        .into_iter()
        .map(|file| (file.card, file.path))
        .collect();
    let of = |path: &str| ("Water glints".to_owned(), path.to_owned());
    assert_eq!(
        found,
        [
            of("/films/water one.mp4"),
            of("~/clips/"),
            of("C:\\films\\a.mov")
        ]
    );
}

#[tokio::test]
async fn a_changed_file_is_noticed_until_the_card_is_said_to_be_fine() {
    let (db, _dir) = test_db().await;
    let folder = tempfile::tempdir().unwrap();
    let film = folder.path().join("film.mp4");
    std::fs::write(&film, b"first").unwrap();
    let page = card("Film", &[&film]);
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Ok);

    // Saved again with the same content: only the date moved.
    std::fs::write(&film, b"first").unwrap();
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Ok);

    // Same size, other content.
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&film, b"other").unwrap();
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Changed);
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Changed);

    let path = film.to_str().unwrap();
    let settled = settle_page_file(&db, "page_1", &page, path, PageFileAction::Fine)
        .await
        .unwrap();
    assert_eq!(settled.state, PageFileState::Ok);
    assert_eq!(settled.kind, PageFileKind::Video);
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Ok);
}

#[tokio::test]
async fn a_file_that_was_here_goes_missing_and_one_never_seen_is_only_not_here() {
    let (db, _dir) = test_db().await;
    let folder = tempfile::tempdir().unwrap();
    let (film, never) = (folder.path().join("a.mov"), folder.path().join("b.mov"));
    std::fs::write(&film, b"film").unwrap();
    let page = card("Films", &[&film, &never]);
    states(&db, &page).await;
    std::fs::remove_file(&film).unwrap();
    let now = states(&db, &page).await;
    assert_eq!(now[0].0, PageFileState::Missing);
    assert_eq!(now[1].0, PageFileState::NotHere);

    // Nothing to follow, so "fine" is refused and stop is the way out.
    let path = film.to_str().unwrap();
    let refused = settle_page_file(&db, "page_1", &page, path, PageFileAction::Fine).await;
    assert!(matches!(refused, Err(WenlanError::Conflict(_))));
    settle_page_file(&db, "page_1", &page, path, PageFileAction::Stop)
        .await
        .unwrap();
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Stopped);

    // Following again while it is still gone says so, instead of failing.
    let again = settle_page_file(&db, "page_1", &page, path, PageFileAction::Fine).await;
    assert_eq!(again.unwrap().state, PageFileState::Missing);
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Missing);
    settle_page_file(&db, "page_1", &page, path, PageFileAction::Stop)
        .await
        .unwrap();

    // Following again starts from the file as it is.
    std::fs::write(&film, b"new film").unwrap();
    settle_page_file(&db, "page_1", &page, path, PageFileAction::Fine)
        .await
        .unwrap();
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Ok);
    let other = settle_page_file(&db, "page_1", &page, "/etc/hosts", PageFileAction::Fine).await;
    assert!(matches!(other, Err(WenlanError::NotFound(_))));
}

#[tokio::test]
async fn a_folder_names_the_files_that_changed_or_left_and_ignores_new_ones() {
    let (db, _dir) = test_db().await;
    let folder = tempfile::tempdir().unwrap();
    for name in ["1.png", "2.png", "3.png"] {
        std::fs::write(folder.path().join(name), name).unwrap();
    }
    let page = card("Paintings", &[folder.path()]);
    let first = look_at_page_files(&db, "page_1", &page).await.unwrap();
    assert_eq!(first[0].kind, PageFileKind::Folder);
    std::fs::write(folder.path().join("4.png"), "new").unwrap();
    std::fs::write(folder.path().join(".DS_Store"), "x").unwrap();
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Ok);
    std::fs::write(folder.path().join("1.png"), "painted over").unwrap();
    std::fs::remove_file(folder.path().join("3.png")).unwrap();
    assert_eq!(
        states(&db, &page).await[0],
        (PageFileState::Changed, vec!["1.png".into(), "3.png".into()])
    );
}

/// Give a file another date, as writing it later would.
fn date(path: &Path, seconds: u64) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap();
}

#[tokio::test]
async fn ux_material_2_a_file_of_a_folder_replaced_by_one_of_the_same_size_is_told() {
    let (db, _dir) = test_db().await;
    let folder = tempfile::tempdir().unwrap();
    let inner = folder.path().join("inner");
    std::fs::create_dir(&inner).unwrap();
    for name in ["1.png", "2.png"] {
        std::fs::write(folder.path().join(name), "one").unwrap();
        date(&folder.path().join(name), 1_000);
    }
    let page = card("Paintings", &[folder.path()]);
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Ok);
    // What is in a folder of the folder is not followed.
    std::fs::write(inner.join("x"), "x").unwrap();
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Ok);
    std::fs::write(folder.path().join("2.png"), "two").unwrap();
    let changed = (PageFileState::Changed, vec!["2.png".into()]);
    assert_eq!(states(&db, &page).await[0], changed);
    let path = folder.path().to_str().unwrap();
    settle_page_file(&db, "page_1", &page, path, PageFileAction::Fine)
        .await
        .unwrap();
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Ok);
}

/// 0.24.6 kept no dates: such a folder is not called changed, and follows them
/// from the next look on.
#[tokio::test]
async fn a_folder_remembered_without_dates_gets_them() {
    let (db, _dir) = test_db().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("1.png");
    std::fs::write(&file, "one").unwrap();
    date(&file, 1_000);
    let page = card("Paintings", &[folder.path()]);
    let old: Seen = serde_json::from_str(r#"{"folder":{"entries":[["1.png",3]]}}"#).unwrap();
    db.settle_page_file_as("page_1", folder.path().to_str().unwrap(), &old)
        .await
        .unwrap();
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Ok);
    date(&file, 2_000);
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Changed);
}

#[tokio::test]
async fn a_moved_or_renamed_file_is_found_nearby_by_its_content() {
    let (db, _dir) = test_db().await;
    let root = tempfile::tempdir().unwrap();
    let old = root.path().join("films/raw");
    let new = root.path().join("films/done/2026");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::create_dir_all(&new).unwrap();
    let film = old.join("a.mp4");
    std::fs::write(&film, b"the film").unwrap();
    let page = card("Film", &[&film]);
    states(&db, &page).await;
    std::fs::write(new.join("a.mp4"), b"not it!!").unwrap();
    std::fs::rename(&film, new.join("final.mp4")).unwrap();
    let found = find_page_file(&db, "page_1", &page, film.to_str().unwrap(), None)
        .await
        .unwrap();
    assert_eq!(found, [new.join("final.mp4").to_str().unwrap()]);
}

#[test]
fn a_search_never_covers_the_whole_home_folder() {
    let home = tempfile::tempdir().unwrap();
    let elsewhere = home.path().join("pictures");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("a.png"), b"a").unwrap();
    let path = home.path().join("films/a.png");
    let seen = see(
        &elsewhere.join("a.png"),
        &std::fs::metadata(elsewhere.join("a.png")).unwrap(),
    )
    .unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    assert!(find_near(&path, &seen, Some(home.path()), until).is_empty());
    assert_eq!(
        find_near(&path, &seen, None, until),
        [elsewhere.join("a.png")]
    );
}

#[test]
fn a_big_file_is_told_apart_by_its_blocks() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("big.mov");
    let mut bytes = vec![7u8; (BLOCK * SAMPLE_BLOCKS * 2) as usize];
    std::fs::write(&path, &bytes).unwrap();
    let before = digest(&path, bytes.len() as u64).unwrap();
    *bytes.last_mut().unwrap() = 8;
    std::fs::write(&path, &bytes).unwrap();
    assert_ne!(before, digest(&path, bytes.len() as u64).unwrap());
}

#[test]
fn only_media_the_page_names_can_be_shown() {
    let page = card(
        "Set",
        &[Path::new("/films/a.mp4"), Path::new("/films/set/")],
    );
    assert!(showable(&page, "/films/a.mp4", None).is_some());
    assert!(showable(&page, "/films/set/", Some("1.png")).is_some());
    for (path, name) in [
        ("/films/b.mp4", None),
        ("/films/set/", None),
        ("/films/set/", Some("../a.png")),
        ("/films/set/", Some("key.pem")),
    ] {
        assert!(showable(&page, path, name).is_none(), "{path} {name:?}");
    }
}

#[test]
fn a_network_share_is_never_a_full_path_however_its_slashes_are_written() {
    for share in [
        r"\\server\share\x.png",
        "//server/share/x.png",
        r"/\server\share\x.png",
        r"~/\\server\share\x.png",
        "~//server/share/x.png",
    ] {
        assert!(!is_full_path(share), "{share}");
    }
    for full in ["/f/x.png", "~/Movies/x.png", r"C:\f\x.png", "D:/f/x.png"] {
        assert!(is_full_path(full), "{full}");
    }
}

#[tokio::test]
async fn a_new_file_in_a_very_big_folder_pushes_no_remembered_one_out() {
    let (db, _dir) = test_db().await;
    let folder = tempfile::tempdir().unwrap();
    for frame in 0..FOLDER_ENTRIES {
        std::fs::write(folder.path().join(format!("f{frame:05}.png")), "").unwrap();
    }
    let page = card("Frames", &[folder.path()]);
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Ok);
    std::fs::write(folder.path().join("a-first.png"), "").unwrap();
    let over = look_at_page_files(&db, "page_1", &page).await.unwrap();
    assert_eq!((over[0].state, over[0].not_checked), (PageFileState::Ok, 1));
    let first_seen = look_at_page_files(&db, "page_2", &page).await.unwrap();
    assert_eq!(first_seen[0].not_checked, 1);
    let path = folder.path().to_str().unwrap();
    let fine = settle_page_file(&db, "page_2", &page, path, PageFileAction::Fine).await;
    assert_eq!(
        fine.unwrap().not_checked,
        1,
        "and saying it is fine tells so"
    );
    std::fs::remove_file(folder.path().join("f04999.png")).unwrap();
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Changed);
}

#[tokio::test]
async fn a_typed_place_is_checked_and_only_a_full_path_counts() {
    let (db, _dir) = test_db().await;
    let folder = tempfile::tempdir().unwrap();
    let here = folder.path().join("here.png");
    std::fs::write(&here, "x").unwrap();
    let gone = folder.path().join("gone.png");
    let page = card("Hall", &[&gone]);
    let at = |place: String| {
        let (db, page, gone) = (&db, &page, gone.to_str().unwrap());
        async move {
            find_page_file(db, "page_1", page, gone, Some(&place))
                .await
                .unwrap()
        }
    };
    let here = here.to_str().unwrap().to_owned();
    assert_eq!(at(here.clone()).await, [here]);
    assert!(at(gone.to_str().unwrap().into()).await.is_empty());
    assert!(at("Cargo.toml".into()).await.is_empty());
}
