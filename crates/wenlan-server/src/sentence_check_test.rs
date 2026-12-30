// SPDX-License-Identifier: Apache-2.0
use super::*;
use wenlan_core::events::NoopEmitter;
use wenlan_types::ai_memory_import::AiMemoryAnswer;

const BODY: &str = "The launch is in March.\n\nPages are Markdown files.  They sync  oddly.\n";
const NOW: &str = "The launch is in April.\n\nPages are Markdown files.  They sync  oddly.\n";

/// The desk and the settings are one per process.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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

async fn write(db: &MemoryDB, title: &str, body: &str, source: &str) -> String {
    wenlan_core::post_write::create_page(
        db,
        wenlan_types::requests::CreateConceptRequest {
            title: title.into(),
            content: body.into(),
            summary: None,
            entity_id: None,
            space: Some("wenlan".to_string()).into(),
            source_memory_ids: vec![source.into()],
            creation_kind: Some("authored".into()),
            workspace: None,
        },
        "claude-code",
        None,
    )
    .await
    .unwrap()
    .id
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
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let _data = DataDirGuard::new(dir.path());
    switch(|config| config.background_ai_enabled = Some(false));
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    db.create_space("wenlan", None, false).await.unwrap();
    save(
        &db,
        "old",
        "The launch is in March. Pages are Markdown files.",
        None,
    )
    .await;
    let page_id = write(&db, "Launch plan", BODY, "old").await;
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
            axum::Json(SentenceCheckRequest {
                answer,
                decision: None,
                chat: None,
            }),
        )
    };

    assert_eq!(
        waits("codex").await.unwrap().0.state,
        AiMemorySessionState::Done
    );
    save(
        &db,
        "new",
        "The launch is in April. Pages are Markdown files.",
        Some("old"),
    )
    .await;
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
        elsewhere.state,
        AiMemorySessionState::Question,
        "one is at it already"
    );
    let answer = |text: &str| AiMemoryAnswer {
        id: question.id.clone(),
        text: text.into(),
    };
    let done = call(
        "codex",
        Some(answer(
            r#"{"contradicted": [{"sentence": 0, "point": 0, "now": "April", "changes": [{"was": "March", "becomes": "April"}]}]}"#,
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

    // Two pages say it now. What changed is told with the next question, not
    // only at the end, which a conversation may never reach.
    save(
        &db,
        "size",
        "The launch has a month. Pages are Markdown files. They sync oddly.",
        None,
    )
    .await;
    let other = write(&db, "Budget", NOW, "size").await;
    save(
        &db,
        "newer",
        "The launch is in May. Pages are Markdown files.",
        Some("new"),
    )
    .await;
    let may = |question: wenlan_types::ai_memory_import::AiMemoryQuestion| {
        AiMemoryAnswer {
        id: question.id,
        text: r#"{"contradicted": [{"sentence": 0, "point": 0, "now": "May", "changes": [{"was": "April", "becomes": "May"}]}]}"#
            .into(),
    }
    };
    let mut reply = call("claude-code", None).await.unwrap().0;
    // The decision that the launch has a month contradicts nothing.
    while !reply
        .question
        .as_ref()
        .unwrap()
        .text
        .contains("P0: The launch is in May.")
    {
        let none = AiMemoryAnswer {
            id: reply.question.unwrap().id,
            text: r#"{"contradicted": []}"#.into(),
        };
        reply = call("claude-code", Some(none)).await.unwrap().0;
    }
    let reply = call("claude-code", Some(may(reply.question.unwrap())))
        .await
        .unwrap()
        .0;
    assert_eq!(reply.checked.len(), 1);

    // Turned off while a question is open: it is withdrawn, nothing changes.
    let open = reply.question.expect("the other page");
    switch(|config| config.pages_in_chat = Some(false));
    let late = may(open);
    let off = call("claude-code", Some(late)).await.unwrap().0;
    assert_eq!(off.state, AiMemorySessionState::Off);
    assert_eq!(
        waits("codex").await.unwrap().0.state,
        AiMemorySessionState::Off
    );
    // One changed after its conversation left is told to the next.
    switch(|config| config.pages_in_chat = Some(true));
    while SENTENCES.running.load(Ordering::SeqCst) {
        tokio::task::yield_now().await;
    }
    super::checked().told = false;
    let waiting = waits("codex").await.unwrap().0;
    assert_eq!(waiting.state, AiMemorySessionState::Waiting);
    let told = call("codex", None).await.unwrap().0;
    assert_eq!((told.checked.len(), told.question), (1, None));
    assert_eq!(super::checked().untold_count(), 0);

    let mut changed = 0;
    for id in [&page_id, &other] {
        let page = db.get_page(id).await.unwrap().unwrap();
        changed += usize::from(page.content != NOW);
    }
    assert_eq!(changed, 1);

    // With Claude chosen for pages, Wenlan asks no conversation.
    switch(|config| {
        config.background_ai_enabled = Some(true);
        config.synthesis_source = Some("anthropic".into());
    });
    let automatic = call("codex", None).await.unwrap().0;
    assert_eq!(automatic.state, AiMemorySessionState::Automatic);

    // ux_hand_10: with a model that may not correct sentences, or none, only once the
    // person turned that on, whatever the switch for On demand says.
    for own in [Some("on_device"), Some("external"), None] {
        switch(|config| {
            config.synthesis_source = own.map(Into::into);
            config.pages_in_chat = Some(true);
            config.pages_in_chat_beside_model = None;
        });
        let off = waits("codex").await.unwrap().0;
        assert_eq!(off.state, AiMemorySessionState::Off);
        assert_eq!(call("codex", None).await.unwrap().0.state, off.state);
        switch(|config| {
            config.pages_in_chat = Some(false);
            config.pages_in_chat_beside_model = Some(true);
        });
        assert_ne!(waits("codex").await.unwrap().0.state, off.state);
    }
}

/// The conversation that saves the changed decision gets its page with the
/// save, before anything else that waits, and nothing while it is off.
#[tokio::test]
async fn ux_hand_17_a_saved_change_brings_its_page_to_the_same_chat() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let _data = DataDirGuard::new(dir.path());
    switch(|config| config.background_ai_enabled = Some(false));
    let db = MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
        .await
        .unwrap();
    db.create_space("wenlan", None, false).await.unwrap();
    save(&db, "old", "The launch is in March.", None).await;
    let page_id = write(&db, "Launch plan", BODY, "old").await;
    let party = write(&db, "Launch party", BODY, "old").await;
    let state: SharedState = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(Arc::new(db)),
        ..Default::default()
    }));
    let db = state.read().await.db.clone().unwrap();
    let as_chat = |session: &str, answer: Option<AiMemoryAnswer>, decision: Option<&str>| {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("x-agent-name", "codex".parse().unwrap());
        headers.insert(wenlan_types::SESSION_HEADER, session.parse().unwrap());
        handle_next(
            axum::extract::State(state.clone()),
            headers,
            axum::Json(SentenceCheckRequest {
                answer,
                decision: decision.map(Into::into),
                chat: Some(session.to_string()),
            }),
        )
    };
    let call = |answer, decision| as_chat("codex:one", answer, decision);
    save(&db, "new", "The launch is in April.", Some("old")).await;
    let off = call(None, Some("new")).await.unwrap().0;
    assert_eq!((off.state, off.question), (AiMemorySessionState::Off, None));

    switch(|config| config.decision_fixes_pages_in_chat = Some(true));
    // One that replaced nothing asks nothing.
    let none = call(None, Some("old")).await.unwrap().0;
    assert_eq!(none.state, AiMemorySessionState::Done);
    let first = call(None, Some("new")).await.unwrap().0;
    // It may answer the person now, so it is told what is not checked yet.
    assert!(first.waits.iter().any(|page| page.page_id == page_id));
    let question = first.question.unwrap();
    assert!(question.text.contains("S0: The launch is in March."));
    // Another chat is not given this one's question; its pages are put first.
    save(&db, "size", "The launch has a month.", None).await;
    let budget = write(&db, "Budget", "The launch has a month.\n", "size").await;
    save(&db, "longer", "The launch has two months.", Some("size")).await;
    let other = as_chat("codex:two", None, Some("longer")).await.unwrap().0;
    assert_eq!(
        (other.state, &other.question),
        (AiMemorySessionState::Unfinished, &None)
    );
    assert!(
        other
            .waits
            .iter()
            .any(|page| page.page_id == budget && !page.tried),
        "{other:?}"
    );
    // Nor told which pages this one's change left, when it only asks to check.
    let other = as_chat("codex:two", None, None).await.unwrap().0;
    assert!(other.waits.is_empty(), "{other:?}");
    let answer = AiMemoryAnswer {
        id: question.id,
        text: r#"{"contradicted": [{"sentence": 0, "point": 0, "now": "April", "changes": [{"was": "March", "becomes": "April"}]}]}"#.into(),
    };
    // One page is done and the next is asked: the other one still waits.
    let next = call(Some(answer.clone()), None).await.unwrap().0;
    assert_eq!(next.state, AiMemorySessionState::Question);
    assert_eq!((next.checked.len(), next.waits.len()), (1, 1));
    assert_ne!(next.checked[0].page_id, next.waits[0].page_id);
    // Another chat hears of that page as the first one's.
    let other = as_chat("codex:two", None, None).await.unwrap().0;
    assert_eq!(other.checked[0].by.as_deref(), Some("codex:one"));
    let answer = AiMemoryAnswer {
        id: next.question.unwrap().id,
        ..answer
    };
    let done = call(Some(answer), None).await.unwrap().0;
    assert_eq!(done.state, AiMemorySessionState::Done);
    assert_eq!((done.checked.len(), done.waits.len()), (2, 0));
    for id in [&page_id, &party] {
        let page = db.get_page(id).await.unwrap().unwrap();
        assert_eq!((page.content.as_str(), page.stale_reason), (NOW, None));
    }
}

#[test]
fn ux_hand_9_a_page_changed_twice_has_one_way_back() {
    let page = |before: i64| CheckedPage {
        page_id: "page_1".into(),
        title: "Launch plan".into(),
        changed: 1,
        suggested: 0,
        left: 0,
        before,
        version: before + 1,
        own: Vec::new(),
        by: None,
    };
    let mut checked = Checked {
        pages: Vec::new(),
        told: true,
        answered: Some("one".into()),
    };
    checked.add(page(1));
    checked.add(page(2));
    let told = checked.untold();
    assert_eq!(told.len(), 1);
    assert_eq!(
        (told[0].before, told[0].version, told[0].changed),
        (1, 3, 2)
    );
    assert!(checked.untold().is_empty(), "told once");
    // The person wrote version 4: taking back all of it would take that too.
    checked.add(page(4));
    assert_eq!(checked.untold().len(), 2);
    // Another conversation answered: its change is not the first one's.
    checked.answered = Some("two".into());
    checked.add(page(5));
    let by = checked.tell().into_iter().map(|page| page.by.unwrap());
    assert_eq!(by.collect::<Vec<_>>(), ["one", "one", "two"]);
}
