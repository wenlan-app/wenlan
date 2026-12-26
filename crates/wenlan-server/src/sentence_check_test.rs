// SPDX-License-Identifier: Apache-2.0
use super::*;
use wenlan_core::events::NoopEmitter;
use wenlan_types::ai_memory_import::AiMemoryAnswer;

const BODY: &str = "The launch is in March.\n\nPages are Markdown files.  They sync  oddly.\n";
const NOW: &str = "The launch is in April.\n\nPages are Markdown files.  They sync  oddly.\n";

struct DataDirGuard(Option<std::ffi::OsString>);

impl DataDirGuard {
    fn new(dir: &std::path::Path) -> Self {
        let previous = std::env::var_os("WENLAN_DATA_DIR");
        std::env::set_var("WENLAN_DATA_DIR", dir);
        Self(previous)
    }
}

impl Drop for DataDirGuard {
    fn drop(&mut self) {
        match &self.0 {
            Some(value) => std::env::set_var("WENLAN_DATA_DIR", value),
            None => std::env::remove_var("WENLAN_DATA_DIR"),
        }
    }
}

async fn save(db: &MemoryDB, id: &str, text: &str, replaces: Option<&str>) {
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: id.into(),
        title: id.into(),
        content: text.into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some("decision".into()),
        space: Some("wenlan".into()),
        supersedes: replaces.map(Into::into),
        ..Default::default()
    }])
    .await
    .unwrap();
}

fn switch(change: impl FnOnce(&mut wenlan_core::config::Config)) {
    wenlan_core::config::update_config(|config| {
        change(config);
        Ok(())
    })
    .unwrap();
}

/// With automatic Steep off the person's next conversation says which sentence
/// the changed decision contradicts. Wenlan changes that one and nothing else,
/// says how to take it back, and asks nobody once it is turned off.
#[tokio::test]
async fn ux_hand_9_a_conversation_corrects_only_what_a_decision_contradicts() {
    let dir = tempfile::tempdir().unwrap();
    let _data = DataDirGuard::new(dir.path());
    switch(|config| config.background_ai_enabled = Some(false));
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    db.create_space("wenlan", None, false).await.unwrap();
    save(&db, "old", "The launch is in March.", None).await;
    let page_id = wenlan_core::post_write::create_page(
        &db,
        wenlan_types::requests::CreateConceptRequest {
            title: "Launch plan".into(),
            content: BODY.into(),
            summary: None,
            entity_id: None,
            space: Some("wenlan".to_string()).into(),
            source_memory_ids: vec!["old".into()],
            creation_kind: Some("authored".into()),
            workspace: None,
        },
        "claude-code",
        None,
    )
    .await
    .unwrap()
    .id;
    let state: SharedState = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(Arc::new(db)),
        ..Default::default()
    }));
    let db = state.read().await.db.clone().unwrap();
    let headers = |tool: &str| {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("x-agent-name", tool.parse().unwrap());
        headers
    };
    let waits =
        |tool: &'static str| handle_waiting(axum::extract::State(state.clone()), headers(tool));
    let call = |tool: &'static str, answer: Option<AiMemoryAnswer>| {
        handle_next(
            axum::extract::State(state.clone()),
            headers(tool),
            axum::Json(AiMemorySessionRequest { answer }),
        )
    };

    assert_eq!(
        waits("codex").await.unwrap().0.state,
        AiMemorySessionState::Done
    );
    save(&db, "new", "The launch is in April.", Some("old")).await;
    let waiting = waits("codex").await.unwrap().0;
    assert_eq!(
        (waiting.state, waiting.decisions, waiting.pages),
        (AiMemorySessionState::Waiting, 1, 1)
    );
    for tool in ["cursor", "codex@team.ana"] {
        assert!(waits(tool).await.is_err(), "{tool}");
        assert!(call(tool, None).await.is_err(), "{tool}");
    }

    let asked = call("codex", None).await.unwrap().0;
    let question = asked.question.expect("a question");
    assert!(question.text.contains("S0: The launch is in March."));
    assert!(question.text.contains("replaces: The launch is in March."));
    let elsewhere = waits("claude-code").await.unwrap().0;
    assert_eq!(
        elsewhere.decisions + elsewhere.pages,
        0,
        "one is at it already"
    );
    let answer = |text: &str| AiMemoryAnswer {
        id: question.id.clone(),
        text: text.into(),
    };
    let done = call(
        "codex",
        Some(answer(
            r#"{"contradicted": [{"sentence": 0, "point": 0, "text": "The launch is in April."}]}"#,
        )),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(done.state, AiMemorySessionState::Done);
    let page = db.get_page(&page_id).await.unwrap().unwrap();
    assert_eq!(page.content, NOW);
    assert_eq!(page.stale_reason, None);
    let checked = &done.checked[0];
    assert_eq!(
        (checked.title.as_str(), checked.changed, checked.suggested),
        ("Launch plan", 1, 0)
    );
    assert_eq!(checked.version, page.version);
    let before = db.list_page_history(&page_id, 5).await.unwrap();
    assert!(before
        .iter()
        .any(|kept| kept.version == checked.before && kept.content == BODY));
    assert!(
        call("codex", Some(answer("{}"))).await.is_err(),
        "a question is answered once"
    );

    // Turned off while a question is open: it is withdrawn, nothing changes.
    save(&db, "newer", "The launch is in May.", Some("new")).await;
    let open = call("claude-code", None).await.unwrap().0.question.unwrap();
    switch(|config| config.pages_in_chat = Some(false));
    let late = AiMemoryAnswer {
        id: open.id,
        text: r#"{"contradicted": [{"sentence": 0, "point": 0, "text": "The launch is in May."}]}"#
            .into(),
    };
    let off = call("claude-code", Some(late)).await.unwrap().0;
    assert_eq!(off.state, AiMemorySessionState::Off);
    assert_eq!(
        waits("codex").await.unwrap().0.state,
        AiMemorySessionState::Off
    );
    let page = db.get_page(&page_id).await.unwrap().unwrap();
    assert_eq!(page.content, NOW);

    // With a model of its own for pages, Wenlan asks no conversation.
    switch(|config| {
        config.background_ai_enabled = Some(true);
        config.synthesis_source = Some("on_device".into());
    });
    let automatic = call("codex", None).await.unwrap().0;
    assert_eq!(automatic.state, AiMemorySessionState::Automatic);
}
