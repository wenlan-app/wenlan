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
    let before = manifest(root.path());
    let too_large = "x".repeat(PART_LIMIT + 1);
    assert!(write_snapshot(root.path(), &[sample("large", None, &too_large)], 0, 0).is_err());
    assert_eq!(manifest(root.path()), before);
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
