// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::shared_space::{self, sync_tests::Member, Scope};
use serde_json::Value;

fn manifest(root: &Path) -> Value {
    serde_json::from_slice(&fs::read(root.join(DIRECTORY).join("snapshot.json")).unwrap()).unwrap()
}

fn entries(root: &Path) -> Vec<Value> {
    let manifest = manifest(root);
    manifest["parts"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|part| {
            let bytes =
                fs::read(root.join(DIRECTORY).join(part["name"].as_str().unwrap())).unwrap();
            serde_json::from_slice::<Vec<Value>>(&bytes).unwrap()
        })
        .collect()
}

fn sample(id: &str, space: Option<&str>, text: &str) -> Entry {
    Entry {
        id: id.into(),
        space_id: space.map(str::to_owned),
        title: Some(id.into()),
        kind: None,
        text: text.into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        version: Some(1),
    }
}

#[tokio::test]
async fn online_snapshot_holds_only_what_sync_sends() {
    let root = tempfile::tempdir().unwrap();
    let separate = tempfile::tempdir().unwrap();
    let a = Member::new("Main").await;
    shared_space::set_online_reading_for_test(&a.settings(), true).unwrap();
    let kept = a
        .write(
            "Kept",
            "A page sent by library sync",
            "Private".to_string().into(),
        )
        .await;
    let outside = a
        .write(
            "Outside",
            "A separately shared page",
            "Wedding".to_string().into(),
        )
        .await;
    a.share(&Scope::Space("Wedding".into()), separate.path())
        .await
        .unwrap();
    a.save_memory("mem_kept", "A memory sent by library sync", Some("Private"))
        .await;
    a.save_memory("mem_outside", "A separately shared memory", Some("Wedding"))
        .await;
    for (source, id) in [
        ("local_files", "document"),
        ("memory", "import_claude_conv1"),
    ] {
        a.db.upsert_documents(vec![crate::sources::RawDocument {
            source: source.into(),
            source_id: id.into(),
            title: "Imported".into(),
            content: "Imported source content that is not a saved memory".into(),
            last_modified: chrono::Utc::now().timestamp(),
            ..Default::default()
        }])
        .await
        .unwrap();
    }
    a.lib_sync(root.path(), None).await.unwrap();
    let all = entries(root.path());
    let ids: Vec<_> = all
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&kept.as_str()));
    assert!(ids.contains(&"mem_kept"));
    assert!(!ids.contains(&outside.as_str()));
    assert!(!ids.contains(&"mem_outside"));
    assert!(!ids.contains(&"document"));
    assert!(!ids.contains(&"import_claude_conv1"));
    assert!(all
        .iter()
        .any(|e| e["id"] == kept && e["text"] == "A page sent by library sync"));

    // A fresh local edit is not represented by the older version in the copy.
    a.edit(&kept, "Still being edited").await;
    let settings = shared_space::share_settings_at(&a.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    let (_, selected) = shared_space::pass(
        &a.db,
        &Scope::Library,
        &settings,
        &a.settings(),
        None,
        (shared_space::Pace::ByItself { turn: None }, Some(120)),
        &[],
    )
    .await
    .unwrap();
    assert_eq!(selected.held_back, 1);
    assert!(!selected.pages.contains_key(&kept));
    after_pass(&a.db, &a.settings(), &settings, selected)
        .await
        .unwrap();
    assert_eq!(manifest(root.path())["held_back"], 1);
    assert!(!entries(root.path()).iter().any(|e| e["id"] == kept));
}

#[test]
fn online_snapshot_is_whole_or_absent() {
    let root = tempfile::tempdir().unwrap();
    write_snapshot(root.path(), &[sample("one", None, "first")], 0, 0).unwrap();
    write_snapshot(root.path(), &[sample("two", None, "second")], 0, 0).unwrap();
    assert_eq!(entries(root.path())[0]["id"], "two");
    assert!(fs::read_dir(root.path()).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(TEMP_PREFIX)));
}

#[tokio::test]
async fn online_snapshot_goes_when_switched_off() {
    let root = tempfile::tempdir().unwrap();
    let a = Member::new("Main").await;
    shared_space::set_online_reading_for_test(&a.settings(), true).unwrap();
    a.lib_sync(root.path(), None).await.unwrap();
    assert!(root.path().join(DIRECTORY).exists());
    fs::create_dir(root.path().join("wenlan-online.new-interrupted")).unwrap();
    shared_space::set_online_reading_for_test(&a.settings(), false).unwrap();
    a.lib_sync(root.path(), None).await.unwrap();
    assert!(!root.path().join(DIRECTORY).exists());
    assert!(!root.path().join("wenlan-online.new-interrupted").exists());
}

#[tokio::test]
async fn online_snapshot_off_reports_a_read_only_copy() {
    let root = tempfile::tempdir().unwrap();
    let a = Member::new("Main").await;
    shared_space::set_online_reading_for_test(&a.settings(), true).unwrap();
    a.lib_sync(root.path(), None).await.unwrap();
    shared_space::set_online_reading_for_test(&a.settings(), false).unwrap();
    let mut settings = shared_space::share_settings_at(&a.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    settings.read_only = true;
    let error = after_pass(&a.db, &a.settings(), &settings, PassSet::default())
        .await
        .unwrap_err();
    assert!(error.contains("could not remove wenlan-online from a copy that cannot be written"));
    assert!(root.path().join(DIRECTORY).exists());
}

#[cfg(unix)]
#[tokio::test]
async fn online_snapshot_off_reports_a_folder_without_write_permission() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let a = Member::new("Main").await;
    shared_space::set_online_reading_for_test(&a.settings(), true).unwrap();
    a.lib_sync(root.path(), None).await.unwrap();
    shared_space::set_online_reading_for_test(&a.settings(), false).unwrap();
    let settings = shared_space::share_settings_at(&a.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o555)).unwrap();
    let result = after_pass(&a.db, &a.settings(), &settings, PassSet::default()).await;
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(result
        .unwrap_err()
        .contains("could not remove wenlan-online from a copy that cannot be written"));
    assert!(root.path().join(DIRECTORY).exists());
}

#[tokio::test]
async fn online_snapshot_lists_each_space_apart() {
    let root = tempfile::tempdir().unwrap();
    let a = Member::new("Main").await;
    shared_space::set_online_reading_for_test(&a.settings(), true).unwrap();
    let one = a
        .write("One", "First space page", "Private".to_string().into())
        .await;
    let two = a
        .write("Two", "Second space page", "Wedding".to_string().into())
        .await;
    a.lib_sync(root.path(), None).await.unwrap();
    let private = a.db.get_space("Private").await.unwrap().unwrap().id;
    let wedding = a.db.get_space("Wedding").await.unwrap().unwrap().id;
    let snapshot = manifest(root.path());
    assert_eq!(
        snapshot["scopes"][private.as_str()],
        serde_json::json!([one])
    );
    assert_eq!(
        snapshot["scopes"][wedding.as_str()],
        serde_json::json!([two])
    );
    assert_eq!(snapshot["scopes"]["library"].as_array().unwrap().len(), 2);
}

#[cfg(unix)]
#[test]
fn online_snapshot_refuses_a_copy_it_cannot_write() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o555)).unwrap();
    let result = write_snapshot(root.path(), &[sample("one", None, "text")], 0, 0);
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let error = result.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert!(error.to_string().contains("read-only"));
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
}

#[test]
fn online_snapshot_part_hashes_and_sizes_match() {
    let root = tempfile::tempdir().unwrap();
    let large = "x".repeat(600_000);
    write_snapshot(
        root.path(),
        &[sample("one", None, &large), sample("two", None, &large)],
        0,
        0,
    )
    .unwrap();
    let snapshot = manifest(root.path());
    assert!(snapshot["snapshot_id"].as_str().is_some());
    assert!(snapshot.get("revision").is_none());
    assert_eq!(snapshot["left_out"], 0);
    let parts = snapshot["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 2);
    for part in parts {
        let bytes = fs::read(
            root.path()
                .join(DIRECTORY)
                .join(part["name"].as_str().unwrap()),
        )
        .unwrap();
        assert_eq!(part["bytes"].as_u64().unwrap(), bytes.len() as u64);
        assert_eq!(
            part["sha256"].as_str().unwrap(),
            version::sha256_hex(&bytes)
        );
    }
}

#[tokio::test]
async fn online_snapshot_does_not_fail_library_sync() {
    let root = tempfile::tempdir().unwrap();
    let a = Member::new("Main").await;
    a.lib_sync(root.path(), None).await.unwrap();
    fs::write(root.path().join(DIRECTORY), "not a directory").unwrap();
    shared_space::set_online_reading_for_test(&a.settings(), true).unwrap();
    a.write(
        "Kept",
        "Sync still sends this page",
        "Private".to_string().into(),
    )
    .await;
    assert_eq!(a.lib_sync(root.path(), None).await.unwrap().exported, 1);
    assert_eq!(
        fs::read(root.path().join(DIRECTORY)).unwrap(),
        b"not a directory"
    );
    assert!(fs::read_dir(root.path()).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(TEMP_PREFIX)));
}

#[tokio::test]
async fn online_snapshot_runs_only_on_main_computer() {
    let root = tempfile::tempdir().unwrap();
    let (main, other) = shared_space::sync_tests::library_pair(root.path()).await;
    shared_space::set_online_reading_for_test(&other.settings(), true).unwrap();
    other
        .lib_sync(root.path(), Some(&main.library_member_id()))
        .await
        .unwrap();
    assert!(!root.path().join(DIRECTORY).exists());
    shared_space::set_online_reading_for_test(&main.settings(), true).unwrap();
    main.lib_sync(root.path(), None).await.unwrap();
    assert!(root.path().join(DIRECTORY).exists());
}

#[tokio::test]
async fn online_snapshot_leaves_out_document_pages_in_the_sync_set() {
    let root = tempfile::tempdir().unwrap();
    let a = Member::new("Main").await;
    let kept = a
        .write("Kept", "Normal page", "Private".to_string().into())
        .await;
    let imported = crate::post_write::create_page(
        &a.db,
        wenlan_types::requests::CreateConceptRequest {
            title: "Imported document".into(),
            content: "Document text".into(),
            summary: None,
            entity_id: None,
            space: "Private".to_string().into(),
            source_memory_ids: Vec::new(),
            creation_kind: Some("imported".into()),
            workspace: None,
        },
        "unknown",
        None,
    )
    .await
    .unwrap();
    shared_space::set_online_reading_for_test(&a.settings(), true).unwrap();
    a.lib_sync(root.path(), None).await.unwrap();
    let all = entries(root.path());
    assert!(all.iter().any(|entry| entry["id"] == kept));
    assert!(!all.iter().any(|entry| entry["id"] == imported.id));
    assert_eq!(manifest(root.path())["left_out"], 1);
}

#[tokio::test]
async fn online_snapshot_leaves_out_a_deleted_page() {
    let root = tempfile::tempdir().unwrap();
    let a = Member::new("Main").await;
    shared_space::set_online_reading_for_test(&a.settings(), true).unwrap();
    let id = a
        .write("Deleted", "Once visible", "Private".to_string().into())
        .await;
    a.lib_sync(root.path(), None).await.unwrap();
    assert!(entries(root.path()).iter().any(|entry| entry["id"] == id));
    a.db.delete_page(&id).await.unwrap();
    a.lib_sync(root.path(), None).await.unwrap();
    assert!(!entries(root.path()).iter().any(|entry| entry["id"] == id));
    let snapshot = manifest(root.path());
    assert_eq!(snapshot["left_out"], 0);
    assert!(snapshot["scopes"]
        .as_object()
        .unwrap()
        .values()
        .all(|scope| !scope
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value.as_str() == Some(id.as_str()))));
}

#[tokio::test]
async fn online_snapshot_leaves_out_an_imported_page_from_another_computer() {
    let root = tempfile::tempdir().unwrap();
    let (main, other) = shared_space::sync_tests::library_pair(root.path()).await;
    let imported = crate::post_write::create_page(
        &other.db,
        wenlan_types::requests::CreateConceptRequest {
            title: "Imported".into(),
            content: "Imported elsewhere".into(),
            summary: None,
            entity_id: None,
            space: "Private".to_string().into(),
            source_memory_ids: Vec::new(),
            creation_kind: Some("imported".into()),
            workspace: None,
        },
        "unknown",
        None,
    )
    .await
    .unwrap();
    other
        .lib_sync(root.path(), Some(&main.library_member_id()))
        .await
        .unwrap();
    shared_space::set_online_reading_for_test(&main.settings(), true).unwrap();
    main.lib_sync(root.path(), None).await.unwrap();
    assert_eq!(
        main.db
            .get_page(&imported.id)
            .await
            .unwrap()
            .unwrap()
            .creation_kind,
        "authored"
    );
    assert!(!entries(root.path())
        .iter()
        .any(|entry| entry["id"] == imported.id));
    assert_eq!(manifest(root.path())["left_out"], 1);
    main.edit(&imported.id, "Edited here").await;
    main.lib_sync(root.path(), None).await.unwrap();
    assert!(!entries(root.path())
        .iter()
        .any(|entry| entry["id"] == imported.id));
    assert_eq!(manifest(root.path())["left_out"], 1);
}

#[tokio::test]
async fn online_snapshot_a_computer_that_is_not_main_never_removes_it() {
    let root = tempfile::tempdir().unwrap();
    let (main, other) = shared_space::sync_tests::library_pair(root.path()).await;
    shared_space::set_online_reading_for_test(&main.settings(), true).unwrap();
    main.lib_sync(root.path(), None).await.unwrap();
    assert!(root.path().join(DIRECTORY).exists());
    shared_space::set_online_reading_for_test(&other.settings(), false).unwrap();
    let mut settings = shared_space::share_settings_at(&other.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    after_pass(&other.db, &other.settings(), &settings, PassSet::default())
        .await
        .unwrap();
    assert!(root.path().join(DIRECTORY).exists());
    settings.read_only = true;
    after_pass(&other.db, &other.settings(), &settings, PassSet::default())
        .await
        .unwrap();
    assert!(root.path().join(DIRECTORY).exists());
    other
        .lib_sync(root.path(), Some(&main.library_member_id()))
        .await
        .unwrap();
    assert!(root.path().join(DIRECTORY).exists());
}

#[tokio::test]
async fn online_snapshot_one_bad_item_is_left_out_not_fatal() {
    let root = tempfile::tempdir().unwrap();
    let a = Member::new("Main").await;
    shared_space::set_online_reading_for_test(&a.settings(), true).unwrap();
    let good = a
        .write("Good", "Present", "Private".to_string().into())
        .await;
    let bad = a
        .write("Bad", "Unreadable", "Private".to_string().into())
        .await;
    a.save_memory(
        "missing_space",
        "Memory in a removed Space",
        Some("Wedding"),
    )
    .await;
    a.lib_sync(root.path(), None).await.unwrap();
    let settings = shared_space::share_settings_at(&a.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    let engine = library::engine_folder(root.path());
    let pages = version::read_folder(&engine);
    let memories = memories::read_folder(&engine);
    let mut selected = PassSet::default();
    for id in [&good, &bad] {
        let page = a.db.get_page(id).await.unwrap().unwrap();
        let v = pages.pages.get(id).unwrap().last().unwrap();
        selected
            .pages
            .insert(id.to_string(), (v.sha.clone(), page.version));
    }
    let memory = &memories.memories["missing_space"][0];
    selected
        .memories
        .insert("missing_space".into(), memory.sha.clone());
    let bad_sha = &selected.pages[&bad].0;
    let bad_path = engine
        .join(version::MEMBERS_DIR)
        .join(&settings.member_id)
        .join(version::PAGES_DIR)
        .join(&bad)
        .join(version::version_file_name(bad_sha));
    fs::write(bad_path, "unreadable version").unwrap();
    a.db.delete_space("Wedding", "keep").await.unwrap();
    after_pass(&a.db, &a.settings(), &settings, selected)
        .await
        .unwrap();
    assert_eq!(manifest(root.path())["left_out"], 2);
    assert_eq!(entries(root.path()).len(), 1);
    assert_eq!(entries(root.path())[0]["id"], good);

    let huge = "x".repeat(PART_LIMIT + 1);
    write_snapshot(
        root.path(),
        &[
            sample("good", None, "ok"),
            sample("huge", Some("space"), &huge),
        ],
        0,
        2,
    )
    .unwrap();
    assert_eq!(manifest(root.path())["left_out"], 3);
    assert_eq!(entries(root.path()).len(), 1);
    assert!(manifest(root.path())["scopes"].get("space").is_none());
}

#[tokio::test]
async fn online_snapshot_needs_a_named_main_computer() {
    let root = tempfile::tempdir().unwrap();
    let a = Member::new("Main").await;
    a.lib_sync(root.path(), None).await.unwrap();
    shared_space::set_online_reading_for_test(&a.settings(), true).unwrap();
    let settings = shared_space::share_settings_at(&a.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    let engine = library::engine_folder(root.path());
    let mut file = read_space_file(&engine).unwrap().unwrap();
    file.main_device.clear();
    fs::write(
        engine.join(shared_space::SPACE_FILE),
        serde_json::to_vec(&file).unwrap(),
    )
    .unwrap();
    after_pass(&a.db, &a.settings(), &settings, PassSet::default())
        .await
        .unwrap();
    assert!(!root.path().join(DIRECTORY).exists());
}

#[test]
fn online_snapshot_backup_publish_restores_on_failure_and_cleans_leftovers() {
    let root = tempfile::tempdir().unwrap();
    write_snapshot(root.path(), &[sample("old", None, "old")], 0, 0).unwrap();
    let dest = root.path().join(DIRECTORY);
    assert!(publish_with_backup(&root.path().join("missing"), &dest).is_err());
    assert_eq!(entries(root.path())[0]["id"], "old");
    let new = root.path().join("prepared");
    fs::create_dir(&new).unwrap();
    fs::write(new.join("content"), "new").unwrap();
    publish_with_backup(&new, &dest).unwrap();
    assert_eq!(fs::read(dest.join("content")).unwrap(), b"new");
    fs::create_dir(root.path().join("wenlan-online.old-interrupted")).unwrap();
    fs::create_dir(root.path().join("wenlan-online.new-interrupted")).unwrap();
    clean_leftovers(root.path()).unwrap();
    assert!(!root.path().join("wenlan-online.old-interrupted").exists());
    assert!(!root.path().join("wenlan-online.new-interrupted").exists());
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn online_snapshot_folder_read_does_not_block_the_async_runtime() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::mpsc;
    use std::time::Duration;

    let root = tempfile::tempdir().unwrap();
    let a = Member::new("Main").await;
    a.lib_sync(root.path(), None).await.unwrap();
    shared_space::set_online_reading_for_test(&a.settings(), true).unwrap();
    let settings = shared_space::share_settings_at(&a.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    let folder = library::engine_folder(root.path())
        .join(version::MEMBERS_DIR)
        .join(&settings.member_id)
        .join(version::PAGES_DIR)
        .join("slow-page");
    fs::create_dir_all(&folder).unwrap();
    let pipe = folder.join(version::version_file_name(&"a".repeat(64)));
    let name = CString::new(pipe.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (tx, rx) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        let runtime_progressed = rx.recv_timeout(Duration::from_secs(2)).is_ok();
        for _ in 0..200 {
            if let Ok(mut file) = fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&pipe)
            {
                file.write_all(b"invalid").unwrap();
                return runtime_progressed;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    });
    let path = a.settings();
    let (result, ()) = tokio::join!(
        after_pass(&a.db, &path, &settings, PassSet::default()),
        async {
            tokio::task::yield_now().await;
            tx.send(()).unwrap();
        }
    );
    assert!(
        writer.join().unwrap(),
        "folder read blocked the async runtime"
    );
    result.unwrap();
}

#[tokio::test]
async fn online_snapshot_off_removes_it_even_when_the_pass_fails() {
    let root = tempfile::tempdir().unwrap();
    let a = Member::new("Main").await;
    shared_space::set_online_reading_for_test(&a.settings(), true).unwrap();
    a.lib_sync(root.path(), None).await.unwrap();
    shared_space::set_online_reading_for_test(&a.settings(), false).unwrap();
    let settings = shared_space::share_settings_at(&a.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    a.db.execute_batch_for_test("PRAGMA foreign_keys = OFF; DROP TABLE pages;")
        .await;
    let result = shared_space::run_pass(
        &a.db,
        &Scope::Library,
        settings,
        &a.settings(),
        None,
        shared_space::Pace::Asked,
        &[],
    )
    .await;
    assert!(result.is_err());
    assert!(!root.path().join(DIRECTORY).exists());
}

#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
#[test]
fn online_snapshot_exchange_errno_decision() {
    for code in [libc::ENOSYS, libc::EINVAL, libc::ENOTSUP, libc::EOPNOTSUPP] {
        assert!(exchange_not_supported(Some(code)));
    }
    assert!(!exchange_not_supported(Some(libc::EACCES)));
    assert!(!exchange_not_supported(None));
}

#[test]
fn online_snapshot_leaves_a_folder_that_is_not_ours() {
    let root = tempfile::tempdir().unwrap();
    let main = root.path().join(DIRECTORY);
    let new = root.path().join("wenlan-online.new-other");
    let old = root.path().join("wenlan-online.old-other");
    for path in [&main, &new, &old] {
        fs::create_dir(path).unwrap();
        fs::write(path.join("personal.txt"), "keep").unwrap();
    }
    fs::write(main.join("snapshot.json"), "{}").unwrap();
    remove_disabled(root.path(), false).unwrap();
    clean_leftovers(root.path()).unwrap();
    write_snapshot(root.path(), &[sample("one", None, "text")], 0, 0).unwrap();
    for path in [&main, &new, &old] {
        assert_eq!(fs::read(path.join("personal.txt")).unwrap(), b"keep");
    }
    let partial = root.path().join("wenlan-online.new-partial");
    fs::create_dir(&partial).unwrap();
    fs::write(partial.join("part-00001.json"), "[]").unwrap();
    clean_leftovers(root.path()).unwrap();
    assert!(!partial.exists());
}

#[tokio::test]
async fn online_snapshot_leaves_out_a_forgotten_or_replaced_memory() {
    let root = tempfile::tempdir().unwrap();
    let a = Member::new("Main").await;
    shared_space::set_online_reading_for_test(&a.settings(), true).unwrap();
    for id in [
        "mem_forgotten",
        "mem_edited",
        "mem_replaced",
        "mem_archived",
        "mem_kept",
    ] {
        a.save_memory(id, "Original memory", None).await;
    }
    a.db.upsert_documents(vec![crate::sources::RawDocument {
        source: "memory".into(),
        source_id: "mem_decision".into(),
        title: "Decision".into(),
        content: "An active decision".into(),
        memory_type: Some("decision".into()),
        supersede_mode: "archive".into(),
        last_modified: chrono::Utc::now().timestamp(),
        ..Default::default()
    }])
    .await
    .unwrap();
    a.lib_sync(root.path(), None).await.unwrap();
    let settings = shared_space::share_settings_at(&a.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    let versions = memories::read_folder(&library::engine_folder(root.path()));
    let mut selected = PassSet::default();
    for id in [
        "mem_forgotten",
        "mem_edited",
        "mem_replaced",
        "mem_archived",
        "mem_kept",
        "mem_decision",
    ] {
        selected
            .memories
            .insert(id.into(), versions.memories[id][0].sha.clone());
    }
    a.db.forget_memory("mem_forgotten", "person", "test")
        .await
        .unwrap();
    a.save_memory("mem_edited", "Changed memory", None).await;
    a.db.execute_batch_for_test(
        "UPDATE memories SET supersede_mode = 'archive' WHERE source_id = 'mem_archived'",
    )
    .await;
    a.db.upsert_documents(vec![crate::sources::RawDocument {
        source: "memory".into(),
        source_id: "mem_new".into(),
        title: "Replacement".into(),
        content: "Replacement memory".into(),
        supersedes: Some("mem_replaced".into()),
        last_modified: chrono::Utc::now().timestamp(),
        ..Default::default()
    }])
    .await
    .unwrap();
    after_pass(&a.db, &a.settings(), &settings, selected)
        .await
        .unwrap();
    let ids: Vec<_> = entries(root.path())
        .into_iter()
        .map(|entry| entry["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, ["mem_decision", "mem_kept"]);
}

#[test]
fn online_snapshot_is_not_rewritten_when_nothing_changed() {
    let root = tempfile::tempdir().unwrap();
    let data = [sample("one", None, "first")];
    write_snapshot(root.path(), &data, 0, 0).unwrap();
    let path = root.path().join(DIRECTORY).join("snapshot.json");
    let before = fs::read(&path).unwrap();
    write_snapshot(root.path(), &data, 0, 0).unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
    write_snapshot(root.path(), &data, 1, 0).unwrap();
    assert_ne!(fs::read(&path).unwrap(), before);
}
