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

pub(super) async fn states(db: &MemoryDB, content: &str) -> Vec<(PageFileState, Vec<String>)> {
    look_at_page_files(db, "page_1", content)
        .await
        .unwrap()
        .into_iter()
        .map(|file| (file.state, file.changed_files))
        .collect()
}

#[test]
fn a_card_names_any_full_path_and_the_text_only_media() {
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
            of("C:\\films\\a.mov"),
            ("note.mp4".to_owned(), "/a/note.mp4".to_owned()),
            ("quote.mp4".to_owned(), "/a/quote.mp4".to_owned()),
        ]
    );
}

#[test]
fn a_list_a_table_and_a_sentence_name_media_and_code_stays_code() {
    let content = "- Glints `/f/water glints.mp4`\n- [ ] Mist `~/f/mist.PNG`\n\n\
        | Shot | File |\n| --- | --- |\n| Boat | `C:\\f\\boat.mov` |\n\n\
        Hear `/f/rain.wav`, again `/f/rain.wav`. Call `/api/pages`, see `~/code/main.rs`, \
        `/f/clips/` and `mist.png`.\n\n```\n`/f/fenced.mp4`\n```\n";
    let found: Vec<String> = named_files(content).into_iter().map(|f| f.path).collect();
    assert_eq!(
        found,
        [
            "/f/water glints.mp4",
            "~/f/mist.PNG",
            "C:\\f\\boat.mov",
            "/f/rain.wav"
        ]
    );
    // In a table a `|` in a name is written `\|`; a folder is not a video.
    let odd = named_files("| A |\n| --- |\n| `/f/a\\|b.mp4` |\n\nIn `/f/clip.mp4/`.");
    assert_eq!((odd.len(), odd[0].path.as_str()), (1, "/f/a|b.mp4"));
    // A column called "Dropped" drops nothing.
    let table = "> [!material] A\n> `/f/a.wav`\n>\n> | Dropped | b |\n> | --- | --- |\n> | c | d |";
    assert!(named_files(table)[0].dropped.is_none());
    // A card for the same file speaks for it.
    let both = named_files("See `/f/a.mp4`.\n\n> [!material] A\n> Dropped: dull\n> `/f/a.mp4`");
    assert_eq!((both.len(), both[0].card.as_str()), (1, "A"));
    assert!(both[0].dropped.is_some());
}

#[test]
fn ux_material_10_a_page_says_what_came_of_a_file_in_any_layout() {
    let said = |content: &str| -> Vec<Option<String>> {
        named_files(content).into_iter().map(|f| f.said).collect()
    };
    let words = |text: &str| Some(text.to_owned());
    // On the same line, on the next, in a list under it, in the next cells.
    assert_eq!(
        said(
            "- Glints `/f/a.mp4`, picked: calmer\n- Mist `/f/b.mp4`\n  Dropped for Glints: too dark\n\
             - Boat `/f/c.mp4`\n  - Dropped\n- Rain `/f/d.wav`\n"
        ),
        [
            words("picked: calmer"),
            words("Dropped for Glints: too dark"),
            words("Dropped"),
            None
        ]
    );
    assert_eq!(
        said("| File | Notes | What |\n| --- | --- | --- |\n| `/f/a.mp4` | 4 s | Picked: calm |\n| `/f/b.mp4` | 2 s | |"),
        [words("Picked: calm"), None]
    );
    // Two side by side share the words; the one picked instead does not.
    assert_eq!(
        said("Tried `/f/a.mp4`, `/f/b.mp4`: dropped for `/f/c.mp4`: flat."),
        [
            words("dropped for c.mp4: flat"),
            words("dropped for c.mp4: flat"),
            None
        ]
    );
    // Words that lead to the next file are not about the last one.
    for led in [
        "Picked: `/f/a.mp4`. Dropped: `/f/b.mp4`",
        "Picked:\n`/f/a.mp4`\nDropped:\n`/f/b.mp4`",
        "Kept `/f/a.mp4`, dropped `/f/b.mp4`.",
    ] {
        assert_eq!(said(led), [None, None], "{led}");
    }
    // Any item under a file's own, a new line in a cell, never a code block.
    assert_eq!(
        said("- Boat `/f/c.mp4`\n  - 4 s\n  - Dropped: dull\n- Mist `/f/d.mp4`\n\n  ```\n  Dropped: x\n  ```\n"),
        [words("Dropped: dull"), None]
    );
    assert_eq!(
        said("| File |\n| --- |\n| `/f/a.mp4` 4 s<br>Dropped: dull |"),
        [words("Dropped: dull")]
    );
    // Said of the next file, or of something else.
    assert_eq!(
        said("See `/f/a.mp4` and `/f/b.mp4` (dropped).\n\nDropped: the plan."),
        [None, words("dropped")]
    );
    assert_eq!(
        said("`/f/a.mp4` dropped frames: none\n\n`/f/b.mp4` picked up on set"),
        [None, None]
    );
    assert_eq!(
        said("> [!material] A\n> Picked: calm\n> `/f/a.mp4`"),
        [words("Picked: calm")]
    );
}

#[tokio::test]
async fn a_file_only_the_text_names_is_followed_once_it_was_here() {
    let (db, _tmp) = test_db().await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("glints.mp4");
    let page = format!("- Water glints `{}`", file.display());
    assert!(states(&db, &page).await.is_empty(), "never here: silent");
    std::fs::write(&file, b"one").unwrap();
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Ok);
    std::fs::write(&file, b"another").unwrap();
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Changed);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Missing);
}

#[tokio::test]
async fn a_page_that_names_the_file_in_its_text_uses_it_too() {
    let (db, _tmp) = test_db().await;
    let add = |id: &'static str, content: &'static str| {
        let db = &db;
        async move {
            db.execute_batch_for_test(&format!(
                "INSERT INTO pages (id, title, content, status, created_at, last_compiled, last_modified)
                 VALUES ('{id}', '{id}', '{content}', 'active', '2026-01-01', '2026-01-01', '2026-01-01')"
            ))
            .await;
        }
    };
    add("film", "Tried `/f/clips/a.mp4`. Dropped: too dark").await;
    add("code", "Run `/usr/bin/env`.").await;
    let mut files = look_at_page_files(&db, "lib", "> [!material] Clips\n> `/f/clips/`")
        .await
        .unwrap();
    let others = db.other_card_pages("lib", &files).await.unwrap();
    // `/usr/bin/env` names neither the folder nor anything in it.
    assert_eq!(others.len(), 1);
    compare_with_pages(&mut files, &others);
    assert_eq!(files[0].also_in[0].title, "film");
    assert_eq!(files[0].also_in[0].card, "a.mp4");
    // One film's words are that film's; they drop nothing for the library.
    assert_eq!(
        files[0].also_in[0].said.as_deref(),
        Some("Dropped: too dark")
    );
    assert_eq!(files[0].dropped, None);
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
async fn a_folder_names_the_files_that_changed_or_left_and_the_new_ones() {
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
    let look = |page: String| {
        let db = &db;
        async move {
            look_at_page_files(db, "page_1", &page)
                .await
                .unwrap()
                .remove(0)
        }
    };
    let now = look(page.clone()).await;
    assert_eq!(
        (now.state, now.new_files),
        (PageFileState::Ok, vec!["4.png".to_owned()])
    );
    // One the page names already is not news.
    let named = format!(
        "{page}\n\nAlso `{}`.",
        folder.path().join("4.png").display()
    );
    assert!(look(named).await.new_files.is_empty());
    let path = folder.path().to_str().unwrap();
    let settled = settle_page_file(&db, "page_1", &page, path, PageFileAction::Fine)
        .await
        .unwrap();
    assert_eq!(settled.new_files, ["4.png"], "what was accepted is told");
    assert!(look(page.clone()).await.new_files.is_empty());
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

#[tokio::test]
async fn a_file_still_in_its_place_is_named_as_the_page_writes_it() {
    let (db, _dir) = test_db().await;
    let root = tempfile::tempdir().unwrap();
    let film = root.path().join("a.mp4");
    std::fs::write(&film, b"the film").unwrap();
    let page = card("Film", &[&film]);
    states(&db, &page).await;
    let path = film.to_str().unwrap();
    // A copy beside it is not where the page should point.
    std::fs::copy(&film, root.path().join("copy.mp4")).unwrap();
    assert_eq!(
        find_page_file(&db, "page_1", &page, path, None)
            .await
            .unwrap(),
        [path]
    );
    let home = on_disk("~/Movies/a.mp4").unwrap();
    assert_eq!(as_written("~/Movies/a.mp4", &home, &home), "~/Movies/a.mp4");
    let moved = home.with_file_name("b.mp4");
    assert_eq!(
        as_written("~/Movies/a.mp4", &home, &moved),
        moved.to_str().unwrap()
    );
}

#[tokio::test]
async fn another_file_of_the_same_size_and_date_does_not_hide_the_moved_one() {
    let (db, _dir) = test_db().await;
    let root = tempfile::tempdir().unwrap();
    let film = root.path().join("a.mp4");
    std::fs::write(&film, "one").unwrap();
    date(&film, 1_000);
    let page = card("Film", &[&film]);
    states(&db, &page).await;
    let moved = root.path().join("b.mp4");
    std::fs::rename(&film, &moved).unwrap();
    std::fs::write(&film, "two").unwrap();
    date(&film, 1_000);
    let found = find_page_file(&db, "page_1", &page, film.to_str().unwrap(), None)
        .await
        .unwrap();
    assert_eq!(found, [moved.to_str().unwrap()]);
}

#[tokio::test]
async fn a_folder_replaced_in_its_place_does_not_hide_the_moved_one() {
    let (db, _dir) = test_db().await;
    let root = tempfile::tempdir().unwrap();
    let films = root.path().join("films");
    let fill = |text: &str, at: u64| {
        std::fs::create_dir_all(&films).unwrap();
        std::fs::write(films.join("1.mp4"), text).unwrap();
        date(&films.join("1.mp4"), at);
    };
    fill("one", 1_000);
    let page = card("Films", &[&films]);
    states(&db, &page).await;
    let moved = root.path().join("films-old");
    std::fs::rename(&films, &moved).unwrap();
    fill("two", 2_000);
    let found = find_page_file(&db, "page_1", &page, films.to_str().unwrap(), None)
        .await
        .unwrap();
    assert_eq!(found, [moved.to_str().unwrap()]);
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
async fn ux_material_11_a_folder_that_grew_very_big_names_all_that_came() {
    let (db, _dir) = test_db().await;
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("a.png"), "").unwrap();
    let page = card("Frames", &[folder.path()]);
    assert_eq!(states(&db, &page).await[0].0, PageFileState::Ok);
    for frame in 0..FOLDER_ENTRIES + 10 {
        std::fs::write(folder.path().join(format!("f{frame:05}.png")), "").unwrap();
    }
    let grown = look_at_page_files(&db, "page_1", &page).await.unwrap();
    assert_eq!(grown[0].new_files.len(), FOLDER_ENTRIES + 10);
    assert_eq!(grown[0].not_checked, FOLDER_ENTRIES + 10);
    let path = folder.path().to_str().unwrap();
    let fine = settle_page_file(&db, "page_1", &page, path, PageFileAction::Fine)
        .await
        .unwrap();
    assert_eq!(fine.new_files.len(), FOLDER_ENTRIES + 10);
    let next = look_at_page_files(&db, "page_1", &page).await.unwrap();
    assert_eq!((fine.not_checked, next[0].not_checked), (11, 11));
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

#[test]
fn a_dropped_line_gives_the_reason_and_the_card_picked_instead() {
    let of = |line: &str| {
        let content = format!("> [!material] Hall\n> `/f/hall.png`\n\n> [!material] Act 1: Lake\n\n> [!material] First try\n> Picture\n> {line}\n> `/f/old.png`");
        let files = named_files(&content);
        assert_eq!(files[0].dropped, None, "{line}");
        files[1].dropped.clone().map(|d| (d.picked, d.reason))
    };
    let hall = || Some("Hall".to_owned());
    for (line, picked, reason) in [
        (
            "Dropped for hall: the tail is cut off",
            hall(),
            "the tail is cut off",
        ),
        ("**Dropped:** too dark: twice", None, "too dark: twice"),
        ("### Notes\n> Dropped: old", None, "old"),
        ("Dropped", None, ""),
        ("Dropped for a card that is not here: old", None, "old"),
        ("弃用，改用Hall：尾巴被切掉", hall(), "尾巴被切掉"),
        ("棄用：尾巴被切掉", None, "尾巴被切掉"),
        ("dropped For `Hall`: old", hall(), "old"),
        ("`/f/x.png` Dropped: old", None, "old"),
        (
            "Dropped for Act 1: Lake: too dark: twice",
            Some("Act 1: Lake".into()),
            "too dark: twice",
        ),
        ("Dropped for hall.", hall(), ""),
    ] {
        assert_eq!(of(line), Some((picked, reason.to_owned())), "{line}");
    }
    for line in ["Dropped frames: none", "Not dropped: yes", "droppedout"] {
        assert_eq!(of(line), None, "{line}");
    }
}

#[tokio::test]
async fn other_pages_with_the_same_file_or_its_folder_are_named_and_say_what_was_dropped() {
    let (db, _tmp) = test_db().await;
    let library = CardPage {
        id: "page_l".into(),
        title: "Library".into(),
        content: "> [!material] Gorge\n> `/f/gorge/`\n\n> [!material] Hall\n> `/f/hall.png`\n\n\
                  > [!material] First try\n> Dropped for Hall: cut off\n> `/f/old.png`"
            .into(),
    };
    let look = |content: &'static str, others: Vec<CardPage>| {
        let db = &db;
        async move {
            let mut files = look_at_page_files(db, "page_f", content).await.unwrap();
            compare_with_pages(&mut files, &others);
            files
        }
    };
    let film = "> [!material] A\n> `/f/gorge/1.jpg`\n\n> [!material] B\n> `/f/old.png`\n\n\
                > [!material] C\n> `/f/gorge2/1.jpg`";
    let files = look(film, vec![library.clone()]).await;
    let cards = |file: &PageFile| -> Vec<String> {
        file.also_in.iter().map(|one| one.card.clone()).collect()
    };
    assert_eq!(cards(&files[0]), ["Gorge"]);
    assert_eq!(files[0].dropped, None);
    assert_eq!(cards(&files[1]), ["First try"]);
    assert_eq!(
        files[1].dropped_elsewhere().unwrap(),
        "dropped on \"Library\" for \"Hall\": cut off"
    );
    assert!(cards(&files[2]).is_empty(), "a folder with a longer name");
    assert_eq!(steps("C:\\F\\a.png"), steps("c:/f/A.png"));
    assert_ne!(steps("/F/a.png"), steps("/f/a.png"));

    // Back from the library: the film, and its own line stays its own.
    let film = CardPage {
        id: "page_f".into(),
        title: "Film".into(),
        content: film.into(),
    };
    let files = look(
        "> [!material] Gorge\n> `/f/gorge/`\n\n> [!material] First try\n> Dropped: cut off\n> `/f/old.png`",
        vec![film],
    )
    .await;
    assert_eq!(cards(&files[0]), ["A"]);
    assert_eq!(cards(&files[1]), ["B"]);
    assert_eq!(files[1].dropped.as_ref().unwrap().on, None);
    assert_eq!(files[1].dropped_elsewhere(), None);
}

/// A folder of clips that also holds a sound and a banner with cards of their own.
#[tokio::test]
async fn a_folder_is_not_used_by_a_page_that_uses_a_file_with_its_own_card() {
    let (db, _tmp) = test_db().await;
    let page = |id: &str, content: &str| CardPage {
        id: id.into(),
        title: id.into(),
        content: content.into(),
    };
    let library = page(
        "library",
        "> [!material] Clips\n> Dropped: too dark\n> `/f/loop/`\n\n> [!material] Sound\n> `/f/loop/Loop.flac`",
    );
    let sound = page("sound", "> [!material] S\n> `/f/loop/Loop.flac`");
    let clip = page("clip", "> [!material] C\n> `/f/loop/a.mp4`");
    let whole = page("whole", "> [!material] W\n> `/f/loop`");
    let used = |from: CardPage, others: Vec<CardPage>| {
        let db = &db;
        async move {
            let mut files = look_at_page_files(db, &from.id, &from.content)
                .await
                .unwrap();
            compare_with_pages(&mut files, &others);
            files
                .iter()
                .map(|file| {
                    let uses = file.also_in.iter();
                    let uses = uses.map(|one| format!("{}/{}", one.title, one.card));
                    (uses.collect::<Vec<_>>(), file.dropped_elsewhere().is_some())
                })
                .collect::<Vec<_>>()
        }
    };
    let films = vec![sound.clone(), clip.clone(), whole.clone()];
    let seen = used(library.clone(), films).await;
    assert_eq!(seen[0].0, ["clip/C", "whole/W"], "the clips");
    assert_eq!(seen[1].0, ["sound/S", "whole/W"], "the sound");
    let of = |name: &str, dropped| vec![(vec![format!("library/{name}")], dropped)];
    assert_eq!(used(sound, vec![library.clone()]).await, of("Sound", false));
    assert_eq!(used(clip, vec![library.clone()]).await, of("Clips", true));
    assert_eq!(used(whole, vec![library]).await, of("Clips", true));
}
