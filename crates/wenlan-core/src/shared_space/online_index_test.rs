// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::events::NoopEmitter;
use crate::shared_space::{self, Scope, SyncTarget};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

static NEXT_PAGE: AtomicUsize = AtomicUsize::new(0);
use wenlan_types::requests::CreateConceptRequest;

struct Fixture {
    dir: tempfile::TempDir,
    db: MemoryDB,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = MemoryDB::new(&dir.path().join("db"), Arc::new(NoopEmitter))
            .await
            .unwrap();
        db.create_space("Work", None, false).await.unwrap();
        Self { dir, db }
    }
    fn settings(&self) -> PathBuf {
        self.dir.path().join("settings.json")
    }
    fn chosen(&self) -> PathBuf {
        self.dir.path().join("library")
    }
    fn engine(&self) -> PathBuf {
        library::engine_folder(&self.chosen())
    }
    fn index(&self) -> PathBuf {
        self.engine().join(FILE)
    }
    async fn page(&self, kind: &str) -> String {
        crate::post_write::create_page(
            &self.db,
            CreateConceptRequest {
                title: format!("Page {}", NEXT_PAGE.fetch_add(1, Ordering::Relaxed)),
                content: "Page content".into(),
                summary: None,
                entity_id: None,
                space: Some("Work".to_string()).into(),
                source_memory_ids: vec![],
                creation_kind: Some(kind.into()),
                workspace: None,
            },
            "fixture",
            None,
        )
        .await
        .unwrap()
        .id
    }
    async fn sync(&self) {
        std::fs::create_dir_all(self.chosen()).unwrap();
        shared_space::sync_space(
            &self.db,
            SyncTarget {
                scope: &Scope::Library,
                folder: &self.chosen(),
                member_name: "Person",
                settings_path: &self.settings(),
                knowledge_path: None,
                member_id: None,
                host: None,
                rules_edit_proposals: &[],
            },
        )
        .await
        .unwrap();
    }
    async fn enable(&self) {
        set_online_reading_for_test(&self.settings(), true).unwrap();
        self.sync().await;
    }
    fn read(&self) -> Index {
        serde_json::from_slice(&std::fs::read(self.index()).unwrap()).unwrap()
    }
    fn change_main(&self, id: &str) {
        let path = self.engine().join(shared_space::SPACE_FILE);
        let mut file: shared_space::SpaceFile =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        file.main_device = id.into();
        std::fs::write(path, serde_json::to_vec(&file).unwrap()).unwrap();
    }
}

// Catches indexes that invent a hash instead of naming the version file.
#[tokio::test]
async fn normal_page_names_its_file() {
    let f = Fixture::new().await;
    let id = f.page("authored").await;
    f.enable().await;
    let index = f.read();
    assert_eq!(index.left_out, 0);
    assert_eq!(index.pages.len(), 1);
    assert_eq!(index.pages[0].id, id);
    let versions = version::read_page(&f.engine(), &id);
    let file = versions.pages[&id]
        .iter()
        .find(|v| v.sha == index.pages[0].version)
        .unwrap();
    let path = f
        .engine()
        .join("members")
        .join(&file.meta.author.member)
        .join("pages")
        .join(&id)
        .join(format!("{}.wlv", file.sha));
    assert_eq!(version::sha256_hex(&std::fs::read(path).unwrap()), file.sha);
    assert_eq!(
        index.pages[0].space,
        f.db.get_space("Work").await.unwrap().unwrap().id
    );
}

// Catches publishing an otherwise unchanged page while a card is open.
#[tokio::test]
async fn open_card_excludes_unchanged_page() {
    let f = Fixture::new().await;
    let id = f.page("authored").await;
    f.enable().await;
    let page = f.db.get_page(&id).await.unwrap().unwrap();
    let rev = f.db.get_page_source_revision(&id).await.unwrap();
    crate::post_write::stage_page_revision_card_proposed_by(
        &f.db,
        &page,
        "Proposed text",
        &[],
        rev,
        "agent_refresh",
        Some("test"),
        None,
        &[],
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        f.db.get_page(&id).await.unwrap().unwrap().version,
        page.version
    );
    assert!(f
        .db
        .open_page_cards()
        .await
        .unwrap()
        .iter()
        .any(|card| card.page_id == id));
    f.sync().await;
    let index = f.read();
    assert!(index.pages.is_empty());
    assert_eq!(index.left_out, 1);
}

// Isolates status from the version check.
#[tokio::test]
async fn archived_page_is_excluded() {
    let f = Fixture::new().await;
    let id = f.page("authored").await;
    f.enable().await;
    let entry = f.read().pages.remove(0);
    f.db.archive_page(&id).await.unwrap();
    let page = f.db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(page.status, "archived");
    assert!(version::read_page(&f.engine(), &id).pages.contains_key(&id));
    let (pages, count) = select_pages(
        &f.db,
        &f.engine(),
        [(id, (entry.version, page.version))].into(),
    )
    .await
    .unwrap();
    assert!(pages.is_empty());
    assert_eq!(count, 1);
}

// Catches publishing a page protected by its review lock.
#[tokio::test]
async fn locked_page_is_excluded() {
    let f = Fixture::new().await;
    let id = f.page("authored").await;
    f.db.set_page_review_required(&id, true).await.unwrap();
    f.enable().await;
    let index = f.read();
    assert!(index.pages.is_empty());
    assert_eq!(index.left_out, 1);
}

// Catches publication of an imported page with an ordinary page ID.
#[tokio::test]
async fn imported_page_is_excluded() {
    let f = Fixture::new().await;
    f.page("imported").await;
    f.enable().await;
    let index = f.read();
    assert!(index.pages.is_empty());
    assert_eq!(index.left_out, 1);
}

// Catches rewriting the index and changing made_at when nothing changed.
#[tokio::test]
async fn unchanged_index_keeps_its_bytes() {
    let f = Fixture::new().await;
    f.page("authored").await;
    f.enable().await;
    let mut index = f.read();
    index.made_at = 1;
    std::fs::write(f.index(), serde_json::to_vec(&index).unwrap()).unwrap();
    let before = std::fs::read(f.index()).unwrap();
    f.sync().await;
    assert_eq!(std::fs::read(f.index()).unwrap(), before);
}

// Catches overwriting an unrelated file with the reserved name.
#[tokio::test]
async fn foreign_index_is_untouched() {
    let f = Fixture::new().await;
    f.sync().await;
    let foreign = b"{\"someone_else\":1}";
    std::fs::write(f.index(), foreign).unwrap();
    f.enable().await;
    assert_eq!(std::fs::read(f.index()).unwrap(), foreign);
}

// Catches deleting a foreign file or retaining ours when switched off.
#[tokio::test]
async fn disabling_removes_only_our_index() {
    let f = Fixture::new().await;
    f.enable().await;
    assert!(f.index().exists());
    std::fs::write(f.engine().join(TEMP), b"{half").unwrap();
    set_online_reading_for_test(&f.settings(), false).unwrap();
    f.sync().await;
    assert!(!f.engine().join(TEMP).exists());
    assert!(!f.index().exists());
    std::fs::write(f.index(), b"foreign").unwrap();
    f.sync().await;
    assert_eq!(std::fs::read(f.index()).unwrap(), b"foreign");
}

// Catches treating an empty main designation as permission to publish.
#[tokio::test]
async fn no_main_does_nothing() {
    let f = Fixture::new().await;
    f.sync().await;
    f.change_main("");
    f.enable().await;
    assert!(!f.index().exists());
}

// Catches the non-main computer writing an index.
#[tokio::test]
async fn another_main_does_nothing() {
    let f = Fixture::new().await;
    f.sync().await;
    f.change_main("other");
    f.enable().await;
    assert!(!f.index().exists());
}

// Catches a non-main computer changing existing index files in either setting.
#[tokio::test]
async fn another_main_leaves_existing_files_alone() {
    let f = Fixture::new().await;
    f.enable().await;
    let index = std::fs::read(f.index()).unwrap();
    let temp = f.engine().join(TEMP);
    std::fs::write(&temp, b"existing temp").unwrap();
    f.change_main("other");
    f.sync().await;
    assert_eq!(std::fs::read(f.index()).unwrap(), index);
    assert_eq!(std::fs::read(&temp).unwrap(), b"existing temp");
    set_online_reading_for_test(&f.settings(), false).unwrap();
    f.sync().await;
    assert_eq!(std::fs::read(f.index()).unwrap(), index);
    assert_eq!(std::fs::read(&temp).unwrap(), b"existing temp");
}

// Catches serving a version whose header names a different Space.
#[tokio::test]
async fn different_header_space_is_excluded() {
    let f = Fixture::new().await;
    let id = f.page("authored").await;
    f.enable().await;
    let sha = f.read().pages[0].version.clone();
    f.db.create_space("Other", None, false).await.unwrap();
    let page = f.db.get_page(&id).await.unwrap().unwrap();
    f.db.set_page_space(
        &id,
        Some("Other"),
        page.version,
        &crate::read_scope::ReadScope::Global,
    )
    .await
    .unwrap();
    let moved = f.db.get_page(&id).await.unwrap().unwrap();
    let settings = shared_space::share_settings_at(&f.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    make_index(
        &f.db,
        &f.settings(),
        &settings,
        [(id, (sha, moved.version))].into(),
    )
    .await
    .unwrap();
    let index = f.read();
    assert!(index.pages.is_empty());
    assert_eq!(index.left_out, 1);
}

// A real pass for a library with a host must not publish an index.
#[tokio::test]
async fn hosted_library_does_nothing() {
    let f = Fixture::new().await;
    f.page("authored").await;
    f.sync().await;
    set_online_reading_for_test(&f.settings(), true).unwrap();
    shared_space::change_settings(&f.settings(), |store| {
        store.library.as_mut().unwrap().host = Some(shared_space::HostLink {
            url: "https://example.invalid".into(),
            key: "key".into(),
            space: "team".into(),
            space_id: None,
        });
        (true, ())
    })
    .unwrap();
    let settings = shared_space::share_settings_at(&f.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    let (_, pages) = shared_space::pass(
        &f.db,
        &Scope::Library,
        &settings,
        &f.settings(),
        None,
        shared_space::Pace::Asked,
        &[],
    )
    .await
    .unwrap();
    assert!(!pages.is_empty());
    after_pass(&f.db, &f.settings(), &settings, pages).await;
    assert!(!f.index().exists());
}

// Catches publication from a library this computer hosts for others.
#[tokio::test]
async fn library_hosted_for_others_does_nothing() {
    let f = Fixture::new().await;
    f.page("authored").await;
    f.sync().await;
    set_online_reading_for_test(&f.settings(), true).unwrap();
    let own = shared_space::share_settings_at(&f.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    let (_, pages) = shared_space::pass(
        &f.db,
        &Scope::Library,
        &own,
        &f.settings(),
        None,
        shared_space::Pace::Asked,
        &[],
    )
    .await
    .unwrap();
    assert!(!pages.is_empty());
    shared_space::change_settings(&f.settings(), |store| {
        store.library.as_mut().unwrap().hosted = true;
        (true, ())
    })
    .unwrap();
    let hosted = shared_space::share_settings_at(&f.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    after_pass(&f.db, &f.settings(), &hosted, pages).await;
    assert!(!f.index().exists());
}

// Catches a page edited after the temporary file is prepared being published.
#[tokio::test]
async fn edited_page_is_dropped_on_recheck() {
    let f = Fixture::new().await;
    let id = f.page("authored").await;
    f.enable().await;
    let page = f.db.get_page(&id).await.unwrap().unwrap();
    let entry = f.read().pages.remove(0);
    let settings = shared_space::share_settings_at(&f.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    std::fs::remove_file(f.index()).unwrap();
    assert!(prepare_index(
        &f.settings(),
        &settings,
        &f.engine(),
        vec![entry.clone()],
        0
    )
    .unwrap());
    f.db.update_page_content(&id, "A later edit", &[], "fixture")
        .await
        .unwrap();
    let mut left_out = 0;
    let pages = recheck_pages(
        &f.db,
        &f.engine(),
        vec![(entry, page.version)],
        &mut left_out,
    )
    .await
    .unwrap();
    finish_index(&f.settings(), &settings, &f.engine(), pages, left_out).unwrap();
    let index = f.read();
    assert!(index.pages.is_empty());
    assert_eq!(index.left_out, 1);
}

// A pass result can contain an older held version beside a normal one.
#[tokio::test]
async fn held_back_edit_is_counted() {
    let f = Fixture::new().await;
    let held = f.page("authored").await;
    let normal = f.page("authored").await;
    f.enable().await;
    let mut candidates = BTreeMap::new();
    for entry in f.read().pages {
        let page = f.db.get_page(&entry.id).await.unwrap().unwrap();
        candidates.insert(entry.id, (entry.version, page.version));
    }
    f.db.update_page_content(&held, "Still typing", &[], "fixture")
        .await
        .unwrap();
    let (pages, count) = select_pages(&f.db, &f.engine(), candidates).await.unwrap();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].0.id, normal);
    assert_eq!(count, 1);
}

async fn recheck_after_change(open_card: bool) {
    let f = Fixture::new().await;
    let id = f.page("authored").await;
    f.enable().await;
    let entry = f.read().pages.remove(0);
    let page = f.db.get_page(&id).await.unwrap().unwrap();
    let settings = shared_space::share_settings_at(&f.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    std::fs::remove_file(f.index()).unwrap();
    assert!(prepare_index(
        &f.settings(),
        &settings,
        &f.engine(),
        vec![entry.clone()],
        0
    )
    .unwrap());
    if open_card {
        let rev = f.db.get_page_source_revision(&id).await.unwrap();
        crate::post_write::stage_page_revision_card_proposed_by(
            &f.db,
            &page,
            "Proposed",
            &[],
            rev,
            "agent_refresh",
            Some("test"),
            None,
            &[],
            None,
        )
        .await
        .unwrap();
    } else {
        f.db.set_page_review_required(&id, true).await.unwrap();
    }
    assert_eq!(
        f.db.get_page(&id).await.unwrap().unwrap().version,
        page.version
    );
    let mut count = 0;
    let pages = recheck_pages(&f.db, &f.engine(), vec![(entry, page.version)], &mut count)
        .await
        .unwrap();
    finish_index(&f.settings(), &settings, &f.engine(), pages, count).unwrap();
    assert!(f.read().pages.is_empty());
    assert_eq!(f.read().left_out, 1);
}

// Catches a page locked after the temporary index was prepared.
#[tokio::test]
async fn locked_between_checks_is_dropped() {
    recheck_after_change(false).await;
}

// Catches a card opened after the temporary index was prepared.
#[tokio::test]
async fn card_opened_between_checks_is_dropped() {
    recheck_after_change(true).await;
}

// Catches an abandoned temporary file blocking the next index write.
#[tokio::test]
async fn half_written_temp_does_not_block_write() {
    let f = Fixture::new().await;
    f.sync().await;
    std::fs::write(f.engine().join(TEMP), b"{half").unwrap();
    f.page("authored").await;
    f.enable().await;
    assert_eq!(f.read().pages.len(), 1);
    assert!(!f.engine().join(TEMP).exists());
}

// Catches writing through a temp file that is a second name of another file
// (a hard link, which every system has), during either index write.
#[tokio::test]
async fn temp_link_does_not_modify_target() {
    let f = Fixture::new().await;
    f.sync().await;
    let target = f.dir.path().join("other");
    let temp = f.engine().join(TEMP);
    std::fs::write(&target, b"other bytes").unwrap();
    std::fs::hard_link(&target, &temp).unwrap();
    f.page("authored").await;
    f.enable().await;
    assert_eq!(std::fs::read(&target).unwrap(), b"other bytes");
    let entry = f.read().pages.remove(0);
    let settings = shared_space::share_settings_at(&f.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    std::fs::remove_file(f.index()).unwrap();
    assert!(prepare_index(&f.settings(), &settings, &f.engine(), vec![entry], 0).unwrap());
    let prepared = std::fs::read(&temp).unwrap();
    std::fs::write(&target, &prepared).unwrap();
    std::fs::remove_file(&temp).unwrap();
    std::fs::hard_link(&target, &temp).unwrap();
    finish_index(&f.settings(), &settings, &f.engine(), vec![], 1).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), prepared);
    assert!(f.read().pages.is_empty());
    assert_eq!(f.read().left_out, 1);
}

// Catches temporary files left behind after a cancelled or failed finish.
#[tokio::test]
async fn finish_cleans_up_on_early_return_and_error() {
    let f = Fixture::new().await;
    f.enable().await;
    let settings = shared_space::share_settings_at(&f.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    std::fs::remove_file(f.index()).unwrap();
    assert!(prepare_index(&f.settings(), &settings, &f.engine(), vec![], 0).unwrap());
    set_online_reading_for_test(&f.settings(), false).unwrap();
    finish_index(&f.settings(), &settings, &f.engine(), vec![], 0).unwrap();
    assert!(!f.engine().join(TEMP).exists());

    set_online_reading_for_test(&f.settings(), true).unwrap();
    assert!(prepare_index(&f.settings(), &settings, &f.engine(), vec![], 0).unwrap());
    std::fs::write(f.engine().join(TEMP), b"invalid").unwrap();
    assert!(finish_index(&f.settings(), &settings, &f.engine(), vec![], 0).is_err());
    assert!(!f.engine().join(TEMP).exists());
}

// Catches stale indexes adding pages after a failed pass.
#[tokio::test]
async fn failed_pass_prunes_without_adding() {
    let f = Fixture::new().await;
    let old = f.page("authored").await;
    let keep = f.page("authored").await;
    f.enable().await;
    f.db.archive_page(&old).await.unwrap();
    let new = f.page("authored").await;
    let settings = shared_space::share_settings_at(&f.settings(), &Scope::Library)
        .unwrap()
        .unwrap();
    prune_index(&f.db, &f.settings(), &settings).await.unwrap();
    let index = f.read();
    assert_eq!(index.pages.len(), 1);
    assert_eq!(index.pages[0].id, keep);
    assert!(!index.pages.iter().any(|page| page.id == new));
    assert_eq!(index.left_out, 1);
    let before = std::fs::read(f.index()).unwrap();
    prune_index(&f.db, &f.settings(), &settings).await.unwrap();
    assert_eq!(std::fs::read(f.index()).unwrap(), before);
}

// Catches a source-shaped ID being published regardless of its kind.
#[tokio::test]
async fn source_page_is_left_out() {
    let f = Fixture::new().await;
    let id = crate::document_enrichment::source_page_id("fixture", "/private.md");
    f.db.insert_page_with_kind(
        &id,
        "Source",
        None,
        "text",
        None,
        Some("Work"),
        &[],
        "2026-01-01T00:00:00Z",
        "authored",
        "confirmed",
        None,
        None,
    )
    .await
    .unwrap();
    f.sync().await;
    let read = version::read_page(&f.engine(), &id);
    let sha = read.pages[&id][0].sha.clone();
    let page = f.db.get_page(&id).await.unwrap().unwrap();
    let (pages, count) = select_pages(&f.db, &f.engine(), [(id, (sha, page.version))].into())
        .await
        .unwrap();
    assert!(pages.is_empty());
    assert_eq!(count, 1);
}

// Catches publishing a source-kind page with an ordinary ID.
#[tokio::test]
async fn source_kind_with_ordinary_id_is_left_out() {
    let f = Fixture::new().await;
    let id = "ordinary_source".to_string();
    f.db.insert_page_with_kind(
        &id,
        "Source",
        None,
        "text",
        None,
        Some("Work"),
        &[],
        "2026-01-01T00:00:00Z",
        "source",
        "confirmed",
        None,
        None,
    )
    .await
    .unwrap();
    assert!(!crate::document_enrichment::is_source_page_id(&id));
    f.sync().await;
    let read = version::read_page(&f.engine(), &id);
    let sha = read.pages[&id][0].sha.clone();
    let page = f.db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(page.creation_kind, "source");
    let (pages, count) = select_pages(&f.db, &f.engine(), [(id, (sha, page.version))].into())
        .await
        .unwrap();
    assert!(pages.is_empty());
    assert_eq!(count, 1);
}

// Catches accepting a version file with stale content when the local counter matches.
#[tokio::test]
async fn stale_file_state_is_left_out() {
    let f = Fixture::new().await;
    let id = f.page("authored").await;
    f.enable().await;
    let sha = f.read().pages[0].version.clone();
    f.db.update_page_content(&id, "New content", &[], "fixture")
        .await
        .unwrap();
    let page = f.db.get_page(&id).await.unwrap().unwrap();
    let (pages, count) = select_pages(&f.db, &f.engine(), [(id, (sha, page.version))].into())
        .await
        .unwrap();
    assert!(pages.is_empty());
    assert_eq!(count, 1);
}

// Catches losing the empty Space marker for unfiled pages.
#[tokio::test]
async fn unfiled_page_has_empty_space() {
    let f = Fixture::new().await;
    f.db.insert_page_with_kind(
        "unfiled_page",
        "Unfiled",
        None,
        "text",
        None,
        None,
        &[],
        "2026-01-01T00:00:00Z",
        "authored",
        "confirmed",
        None,
        None,
    )
    .await
    .unwrap();
    f.enable().await;
    assert_eq!(f.read().pages[0].space, "");
}

// Catches index entries being emitted in a different order from their IDs.
#[tokio::test]
async fn pages_are_sorted_by_id() {
    let f = Fixture::new().await;
    for (id, title) in [("z_page", "Last"), ("a_page", "First")] {
        f.db.insert_page_with_kind(
            id,
            title,
            None,
            "text",
            None,
            Some("Work"),
            &[],
            "2026-01-01T00:00:00Z",
            "authored",
            "confirmed",
            None,
            None,
        )
        .await
        .unwrap();
    }
    f.enable().await;
    assert_eq!(
        f.read()
            .pages
            .iter()
            .map(|page| page.id.as_str())
            .collect::<Vec<_>>(),
        vec!["a_page", "z_page"]
    );
}
