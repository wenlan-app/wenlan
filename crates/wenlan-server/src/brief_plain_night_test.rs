// SPDX-License-Identifier: Apache-2.0
use super::*;
use wenlan_core::events::NoopEmitter;
use wenlan_types::{BriefItem, BriefItemState};

/// Renaming a Space marks every note in it as edited just now. An old "it is
/// done" must not become newer than work that came up again since.
#[tokio::test]
async fn ux_space_2_a_renamed_space_does_not_make_an_old_note_new() {
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    let now = chrono::Utc::now().timestamp();
    db.create_space("Trips", None, false).await.unwrap();
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "mem_done".into(),
        title: "Import".into(),
        content: "The import fix was merged.".into(),
        last_modified: now - 1_000,
        space: Some("Trips".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    db.update_space("Trips", "Travel", None).await.unwrap();
    let item = |id: &str, added_at| BriefItem {
        id: id.into(),
        text: "Fix the import".into(),
        details: None,
        state: BriefItemState::Active,
        added_at,
        gate: None,
        version: 1,
        confirmed: true,
        filled_by_wenlan: false,
        updated_at: 0,
    };
    let brief = Brief {
        space_id: "sp1".into(),
        space: "Travel".into(),
        last_session_summary: String::new(),
        last_handoff_at: None,
        version: 1,
        active: vec![item("old", now - 2_000), item("again", now - 500)],
        backlog: vec![],
    };

    let notes = evidence(&db, &brief, now).await;

    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].written_at, now - 1_000);
    let answer = r#"{"items": [], "done": [{"item": "I0", "quote": "import fix was merged"},
        {"item": "I1", "quote": "import fix was merged"}]}"#;
    let parsed = brief_plain::parse_plain(answer, &brief, &notes).unwrap();
    let done: Vec<_> = parsed.done.iter().map(|d| d.item_id.as_str()).collect();
    assert_eq!(done, ["old"]);
}
