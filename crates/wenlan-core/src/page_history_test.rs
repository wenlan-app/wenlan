// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::db::tests::test_db;

async fn page(db: &MemoryDB, id: &str, title: &str, content: &str) {
    db.insert_page_with_kind(
        id,
        title,
        None,
        content,
        None,
        Some("sp"),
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

async fn edit(db: &MemoryDB, id: &str, content: &str, edited_by: &str) {
    db.update_page_content(id, content, &[], edited_by)
        .await
        .unwrap();
}

async fn edit_with_changelog(db: &MemoryDB, id: &str, edited_by: &str) {
    let page = db.get_page(id).await.unwrap().unwrap();
    let version = page.version + 1;
    let entry = serde_json::json!({
        "version": version,
        "at": version * 1_000,
        "edited_by": edited_by,
    });
    let existing = db.get_page_changelog(id).await.unwrap();
    let changelog = crate::db::append_changelog_entry(&existing, entry, 20).unwrap();
    assert!(db
        .try_update_page_content_with_changelog(
            id,
            &format!("Text at version {version}"),
            &[],
            edited_by,
            false,
            &changelog,
            None,
            Some(page.version),
            None,
        )
        .await
        .unwrap());
}

async fn history_from_stored_changelog(db: &MemoryDB, id: &str) -> Vec<PageHistoryItem> {
    let note = db.get_page(id).await.unwrap().unwrap();
    let raw = db.get_page_changelog(id).await.unwrap();
    let mut entries = PageChangelogEntry::parse_changelog(&raw).unwrap();
    build_page_history(db, &note, &mut entries, &HashSet::new(), true, None)
        .await
        .unwrap()
}

/// The person's own edits never push an AI tool's out of the history, and
/// neither does what Wenlan notes after it or a save the person makes next.
#[tokio::test]
async fn ux_hist_1_an_ai_edit_stays_listed_among_many_person_edits() {
    let (db, _dir) = test_db().await;
    page(&db, "many", "Many", "Initial text").await;
    for _ in 0..25 {
        edit_with_changelog(&db, "many", "manual_edit").await;
    }
    let own = [
        "manual_edit",
        "fs_edit",
        crate::shared_space::OWN_DEVICE_PERSON,
    ];
    let edits = ["agent_refresh", "agent_refresh", "citation_backfill"]
        .into_iter()
        .chain(own.into_iter().cycle().take(66));
    for (version, by) in (27..).zip(edits) {
        edit_with_changelog(&db, "many", by).await;
        let history = history_from_stored_changelog(&db, "many").await;
        for ai in [27, 28].into_iter().filter(|ai| *ai <= version) {
            let text = format!("Text at version {ai}");
            assert!(
                history.iter().any(|item| {
                    item.version == Some(ai)
                        && item.kind == PageHistoryKind::AiEdit
                        && item.text.as_deref() == Some(text.as_str())
                }),
                "{ai} after {version}: {history:#?}"
            );
        }
    }
}

async fn exec(db: &MemoryDB, sql: &str) {
    let session = db.test_primary_session().await;
    session.execute(sql, ()).await.unwrap();
}

/// The page's changelog as the write paths record it: one entry per
/// version, without the text.
async fn changelog(db: &MemoryDB, id: &str) -> Vec<PageChangelogEntry> {
    let mut rows = db.list_page_history(id, 100).await.unwrap();
    rows.reverse();
    rows.into_iter()
        .map(|row| {
            serde_json::from_value(serde_json::json!({
                "version": row.version,
                "at": row.created_at,
                "edited_by": row.edited_by,
            }))
            .unwrap()
        })
        .collect()
}

#[test]
fn the_person_and_ai_are_told_apart_by_the_writer() {
    for by in ["manual_edit", "fs_edit", "restore"] {
        assert_eq!(kind_of_edit(by), PageHistoryKind::PersonEdit, "{by}");
    }
    for by in [
        "agent_refresh",
        "re_distill",
        "distill",
        "citation_backfill",
        "revision_accept",
    ] {
        assert_eq!(kind_of_edit(by), PageHistoryKind::AiEdit, "{by}");
    }
}

#[tokio::test]
async fn one_list_holds_both_edits_and_a_source_update_with_texts() {
    let (db, _dir) = test_db().await;
    page(&db, "a", "Alpha", "The launch is on 2026-03-01.").await;
    page(&db, "b", "Beta", "Plans built on Alpha.").await;
    db.mark_page_basis("b", "a", 1, "human").await.unwrap();
    // Everything so far happened before the basis was added.
    exec(&db, "UPDATE page_history SET created_at = created_at - 100").await;
    exec(&db, "UPDATE page_basis SET added_at = added_at - 50").await;

    edit(&db, "b", "Plans built on Alpha, refined.", "manual_edit").await;
    edit(
        &db,
        "b",
        "Plans built on Alpha, refined by AI.",
        "agent_refresh",
    )
    .await;
    edit(&db, "a", "The launch moved to 2026-04-01.", "agent_refresh").await;

    let mut entries = changelog(&db, "b").await;
    let visible: HashSet<String> = ["a".to_string()].into();
    let note = db.get_page("b").await.unwrap().unwrap();
    let history = build_page_history(&db, &note, &mut entries, &visible, true, None)
        .await
        .unwrap();
    assert!(entries
        .iter()
        .any(|e| e.text.as_deref() == Some("Plans built on Alpha, refined.")));

    let kinds: Vec<PageHistoryKind> = history.iter().map(|h| h.kind).collect();
    assert!(kinds.contains(&PageHistoryKind::PersonEdit), "{history:#?}");
    assert!(kinds.contains(&PageHistoryKind::AiEdit), "{history:#?}");
    let update = history
        .iter()
        .find(|h| h.kind == PageHistoryKind::SourceUpdate)
        .expect("the source's new version is in the list");
    let source = update.source.as_ref().unwrap();
    assert_eq!(source.page_id, "a");
    assert_eq!(source.title, "Alpha");
    assert_eq!(source.version, 2);
    assert_eq!(source.relied_on_version, 1);
    assert!(source.pending);
    assert_eq!(
        source.text.as_deref(),
        Some("The launch moved to 2026-04-01.")
    );
    // Only the version written after the basis was added is an event.
    assert_eq!(
        kinds
            .iter()
            .filter(|k| **k == PageHistoryKind::SourceUpdate)
            .count(),
        1
    );
    // Newest first.
    assert!(history.windows(2).all(|w| w[0].at >= w[1].at));

    // A source the caller may not see is left out, and no text without asking.
    let hidden = build_page_history(&db, &note, &mut entries, &HashSet::new(), false, None)
        .await
        .unwrap();
    assert!(hidden
        .iter()
        .all(|h| h.kind != PageHistoryKind::SourceUpdate));
    let plain = build_page_history(
        &db,
        &note,
        &mut changelog(&db, "b").await,
        &visible,
        false,
        None,
    )
    .await
    .unwrap();
    assert!(plain
        .iter()
        .all(|h| h.text.is_none() && h.source.as_ref().is_none_or(|s| s.text.is_none())));
}

/// An authored page created by `actor`.
async fn made_by(db: &MemoryDB, id: &str, content: &str, actor: &str) {
    db.insert_page_with_basis(
        id,
        id,
        None,
        content,
        None,
        Some("sp"),
        &[],
        "2026-01-01T00:00:00Z",
        "authored",
        "confirmed",
        None,
        None,
        &[],
        actor,
        None,
        &[],
        None,
    )
    .await
    .unwrap();
}

/// The changelog as the write paths leave it: an entry per edit, none for
/// the version a page was created at.
async fn real_changelog(db: &MemoryDB, id: &str) -> Vec<PageChangelogEntry> {
    assert_eq!(
        db.get_page_changelog(id).await.unwrap(),
        "[]",
        "created empty"
    );
    let mut entries = changelog(db, id).await;
    entries.retain(|entry| entry.version != 1);
    entries
}

#[tokio::test]
async fn the_first_version_is_listed_as_the_pages_birth_with_its_text() {
    let (db, _dir) = test_db().await;
    made_by(&db, "ai", "Day one is Belém.", "claude-code").await;
    let created = real_changelog(&db, "ai").await;
    assert!(created.is_empty());
    edit(
        &db,
        "ai",
        "Day one is Belém. Day two is Sintra.",
        "manual_edit",
    )
    .await;

    let mut entries = changelog(&db, "ai").await;
    entries.retain(|entry| entry.version != 1);
    let note = db.get_page("ai").await.unwrap().unwrap();
    let history = build_page_history(&db, &note, &mut entries, &HashSet::new(), true, None)
        .await
        .unwrap();
    let versions: Vec<_> = history.iter().map(|item| item.version).collect();
    assert_eq!(versions, [Some(2), Some(1)], "{history:#?}");
    let birth = &history[1];
    assert_eq!(birth.kind, PageHistoryKind::AiEdit);
    assert_eq!(birth.edited_by.as_deref(), Some("agent_create"));
    // The tool's own name is kept, so the app says which tool made it.
    assert_eq!(birth.agent.as_deref(), Some("claude-code"));
    assert_eq!(birth.text.as_deref(), Some("Day one is Belém."));
    assert_eq!(birth.changed_sentences, Some(1));
    assert_eq!(history[0].kind, PageHistoryKind::PersonEdit);
    assert_eq!(history[0].changed_sentences, Some(1));

    // A page the person made in the app is theirs from birth.
    // ("unknown" is the actor the app's own create passes.)
    made_by(&db, "mine", "My own note.", "unknown").await;
    let note = db.get_page("mine").await.unwrap().unwrap();
    let history = build_page_history(
        &db,
        &note,
        &mut real_changelog(&db, "mine").await,
        &HashSet::new(),
        false,
        None,
    )
    .await
    .unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].kind, PageHistoryKind::PersonEdit);
    assert_eq!(history[0].edited_by.as_deref(), Some("person_create"));
    assert_eq!(
        history[0].agent, None,
        "the person is never named as a tool"
    );
    assert_eq!(history[0].text, None, "no text without asking");
}

fn save(version: i64, at: i64, by: &str) -> PageHistoryItem {
    PageHistoryItem {
        kind: kind_of_edit(by),
        at,
        version: Some(version),
        edited_by: Some(by.to_string()),
        agent: None,
        delta_summary: None,
        text: None,
        source: None,
        changed_sentences: None,
        person_asked: None,
        restored_from: None,
        left_out: Vec::new(),
        decision: None,
        first_version: None,
    }
}

fn row(version: i64, content: &str) -> PageHistoryEntry {
    PageHistoryEntry {
        version,
        title: None,
        content: content.to_string(),
        source_memory_ids: Vec::new(),
        edited_by: "manual_edit".to_string(),
        created_at: 0,
    }
}

fn listed(items: &[PageHistoryItem]) -> Vec<(Option<i64>, Option<i64>)> {
    items.iter().map(|i| (i.first_version, i.version)).collect()
}

#[test]
fn ux_hist_3_saves_within_ten_minutes_are_one_change_and_every_version_is_kept() {
    let rows = [
        row(1, "One."),
        row(2, "One. Two."),
        row(3, "One. Two. Three."),
        row(4, "One. Two. Three. Four."),
    ];
    let items = vec![
        save(1, 0, "create"),
        save(2, 100, "manual_edit"),
        save(3, 200, "manual_edit"),
        save(4, 100 + SAVE_RUN_SECS, "manual_edit"),
    ];
    let folded = fold_save_runs(items, &rows, &HashSet::new());
    // Versions 2–4 are one change listed under its last version; the birth
    // stays its own entry.
    assert_eq!(listed(&folded), vec![(None, Some(1)), (Some(2), Some(4))]);
    // Counted against the version before the run, not the last save.
    assert_eq!(folded[1].changed_sentences, Some(3));
}

#[test]
fn ux_hist_3_a_run_ends_after_ten_minutes_or_at_another_writer() {
    let items = vec![
        save(2, 0, "manual_edit"),
        save(3, SAVE_RUN_SECS + 1, "manual_edit"),
        save(4, SAVE_RUN_SECS + 2, "agent_refresh"),
        save(5, SAVE_RUN_SECS + 3, "manual_edit"),
        save(6, SAVE_RUN_SECS + 4, "fs_edit"),
        save(7, SAVE_RUN_SECS + 5, "agent_refresh"),
        save(8, SAVE_RUN_SECS + 6, "agent_refresh"),
    ];
    let folded = fold_save_runs(items, &[], &HashSet::new());
    // AI writes are never folded, and a save after an AI write starts over.
    assert_eq!(
        listed(&folded),
        vec![
            (None, Some(2)),
            (None, Some(3)),
            (None, Some(4)),
            (None, Some(5)),
            (None, Some(6)),
            (None, Some(7)),
            (None, Some(8)),
        ]
    );
}

#[test]
fn ux_hist_3_a_version_put_back_is_its_own_change() {
    let mut back = save(4, 20, "manual_edit");
    back.restored_from = Some(1);
    let folded = fold_save_runs(
        vec![
            save(2, 0, "manual_edit"),
            save(3, 10, "manual_edit"),
            back,
            save(5, 30, "manual_edit"),
        ],
        &[],
        &HashSet::new(),
    );
    assert_eq!(
        listed(&folded),
        vec![(Some(2), Some(3)), (None, Some(4)), (None, Some(5))]
    );
}

#[test]
fn ux_hist_3_a_missing_version_or_a_kept_version_breaks_the_run() {
    // Version 3 is not in the changelog: 2 and 4 are not consecutive.
    let gap = fold_save_runs(
        vec![save(2, 0, "manual_edit"), save(4, 10, "manual_edit")],
        &[],
        &HashSet::new(),
    );
    assert_eq!(listed(&gap), vec![(None, Some(2)), (None, Some(4))]);

    // Version 3 is the one a shared folder's version names: it stays listed.
    let keep: HashSet<i64> = [3].into();
    let kept = fold_save_runs(
        vec![
            save(2, 0, "manual_edit"),
            save(3, 10, "manual_edit"),
            save(4, 20, "manual_edit"),
            save(5, 30, "manual_edit"),
        ],
        &[],
        &keep,
    );
    assert_eq!(
        listed(&kept),
        vec![(None, Some(2)), (None, Some(3)), (Some(4), Some(5))]
    );
    // Texts that are no longer kept give no count rather than a wrong one.
    assert_eq!(kept[2].changed_sentences, None);
}

#[tokio::test]
async fn ux_hist_3_the_history_route_lists_a_burst_of_saves_once() {
    let (db, _dir) = test_db().await;
    page(&db, "a", "Alpha", "One.").await;
    edit(&db, "a", "One. Two.", "manual_edit").await;
    edit(&db, "a", "One. Two. Three.", "manual_edit").await;
    edit(&db, "a", "One. Two. Three. Four.", "manual_edit").await;
    let note = db.get_page("a").await.unwrap().unwrap();
    let history = build_page_history(
        &db,
        &note,
        &mut changelog(&db, "a").await,
        &HashSet::new(),
        false,
        None,
    )
    .await
    .unwrap();
    let edits: Vec<_> = history
        .iter()
        .map(|h| (h.first_version, h.version))
        .collect();
    assert_eq!(edits, vec![(Some(2), Some(4)), (None, Some(1))]);
    // Nothing is deleted: every version can still be read by its number.
    assert_eq!(db.list_page_history("a", 100).await.unwrap().len(), 4);
}

#[tokio::test]
async fn ux_ask_9_only_pages_written_since_the_mark_are_looked_at() {
    use crate::read_scope::ReadScope;
    let (db, _dir) = test_db().await;
    for id in ["old", "gone", "binned", "thing", "first", "last"] {
        page(&db, id, id, "Text.").await;
    }
    // By an AI tool, and by nobody known.
    let version = db.archive_page_versioned("gone").await.unwrap().unwrap();
    db.stamp_page_history_actor("gone", version, "ai:codex")
        .await
        .unwrap();
    db.archive_page("binned").await.unwrap();
    // The way each is written in real libraries.
    for (id, at) in [
        ("gone", "2026-01-02T00:00:00Z"),
        ("binned", "2026-01-02T00:00:00Z"),
        ("thing", "2026-01-02T00:00:00Z"),
        ("first", "2026-01-01T00:00:01.123456789+00:00"),
        ("last", "2026-01-03T00:00:00+00:00"),
    ] {
        let sql = format!("UPDATE pages SET last_modified = '{at}' WHERE id = '{id}'");
        exec(&db, &sql).await;
    }
    exec(&db, "UPDATE pages SET kind = 'entity' WHERE id = 'thing'").await;
    let since = 1_767_225_600; // 2026-01-01T00:00:00Z
    let read = |limit, scope: ReadScope| {
        let db = &db;
        async move { db.pages_changed_since(since, limit, &scope).await.unwrap() }
    };
    let all = [("last", false), ("gone", true), ("first", false)];
    let all = all.map(|(id, archived)| (id.to_string(), archived));
    assert_eq!(read(9, ReadScope::Global).await, all);
    assert_eq!(read(1, ReadScope::Global).await, all[..1]);
    assert_eq!(read(9, ReadScope::Space("sp".into())).await.len(), 3);
    assert!(read(9, ReadScope::Space("other".into())).await.is_empty());
}

/// A full changelog drops its oldest AI entries and keeps the person's. A
/// dropped AI edit is still listed in its place, with its text and how much
/// it changed.
#[tokio::test]
async fn ux_hist_1_an_ai_edit_the_changelog_dropped_is_still_listed() {
    let (db, _dir) = test_db().await;
    page(&db, "n", "Log", "Day 1.").await;
    for day in 2..=26 {
        let by = if day % 2 == 0 {
            "agent_refresh"
        } else {
            "manual_edit"
        };
        edit(&db, "n", &format!("Day 1. Day {day}."), by).await;
    }
    let mut entries = changelog(&db, "n").await;
    entries.retain(|entry| entry.version > 10 || entry.version % 2 == 1);
    entries.retain(|entry| entry.version != 1);
    assert_eq!(entries.len(), crate::db::PAGE_CHANGELOG_CAP);

    let note = db.get_page("n").await.unwrap().unwrap();
    let history = build_page_history(&db, &note, &mut entries, &HashSet::new(), true, None)
        .await
        .unwrap();
    let versions: Vec<_> = history.iter().filter_map(|item| item.version).collect();
    assert_eq!(versions, (1..=26).rev().collect::<Vec<_>>(), "{history:#?}");
    let old = history.iter().find(|item| item.version == Some(4)).unwrap();
    assert_eq!(old.kind, PageHistoryKind::AiEdit);
    assert_eq!(old.edited_by.as_deref(), Some("agent_refresh"));
    assert_eq!(old.text.as_deref(), Some("Day 1. Day 4."));
    assert_eq!(old.changed_sentences, Some(1));
    assert_eq!(entries.len(), 20, "the raw log is as it was");

    // A page published from a draft keeps no version 1. Where it began is
    // the person's, and is not listed as an AI edit.
    exec(&db, "DELETE FROM page_history WHERE version = 1").await;
    exec(
        &db,
        "UPDATE page_history SET edited_by = 'publish' WHERE version = 2",
    )
    .await;
    let history = build_page_history(&db, &note, &mut entries, &HashSet::new(), false, None)
        .await
        .unwrap();
    let versions: Vec<_> = history.iter().filter_map(|item| item.version).collect();
    assert_eq!(versions, (3..=26).rev().collect::<Vec<_>>());
}

/// A rename reaches a team member as a rename, so their screen can leave it
/// out as the owner's does.
#[test]
fn ux_hist_1_a_member_is_told_a_rename_is_a_rename() {
    for by in ["title_rename", "space_move"] {
        assert_eq!(crate::member_view::writer(by).as_deref(), Some(by));
    }
}

#[tokio::test]
async fn a_forgotten_decision_leaves_the_page_history() {
    let (db, _dir) = test_db().await;
    page(&db, "a", "Alpha", "The launch is on 2026-03-01.").await;
    for id in ["mem_live", "mem_forgotten"] {
        db.upsert_documents(vec![crate::sources::RawDocument {
            source: "memory".into(),
            source_id: id.into(),
            title: id.into(),
            content: format!("The kestrel launch moved, says {id}."),
            space: Some("sp".into()),
            ..Default::default()
        }])
        .await
        .unwrap();
    }
    exec(
        &db,
        "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = 'mem_forgotten'",
    )
    .await;
    let entries: Vec<PageChangelogEntry> = ["mem_live", "mem_forgotten"]
        .iter()
        .map(|id| {
            serde_json::from_value(serde_json::json!({
                "version": 2, "at": 1, "edited_by": "distill", "decision": id,
            }))
            .unwrap()
        })
        .collect();
    let alpha = db.get_page("a").await.unwrap().unwrap();
    let found = decisions_of(&db, &alpha, &entries).await.unwrap();
    assert_eq!(found.keys().collect::<Vec<_>>(), ["mem_live"]);
}
