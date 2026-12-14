// SPDX-License-Identifier: Apache-2.0
//! Route contracts for `/api/check` and `/api/check/context`.

use crate::state::ServerState;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use std::sync::Arc;
use tokio::sync::RwLock;
use tower::ServiceExt;
use wenlan_core::db::MemoryDB;
use wenlan_types::chat_check::{ChatCheckResponse, ChatCheckSkipped, ChatContextResponse};

async fn state_with_db() -> (Arc<RwLock<ServerState>>, Arc<MemoryDB>, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    let db = Arc::new(
        MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
            .await
            .unwrap(),
    );
    let state = ServerState {
        db: Some(db.clone()),
        ..Default::default()
    };
    (Arc::new(RwLock::new(state)), db, tmp)
}

/// The in-chat check is opt-in. Holds the shared data-dir lock and points
/// `WENLAN_DATA_DIR` at a fresh folder whose config has the check set to
/// `enabled`, until dropped.
struct CheckSetting {
    previous: Option<std::ffi::OsString>,
    _tmp: tempfile::TempDir,
    _lock: tokio::sync::MutexGuard<'static, ()>,
}

async fn check_setting(enabled: bool) -> CheckSetting {
    let lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let previous = std::env::var_os("WENLAN_DATA_DIR");
    std::env::set_var("WENLAN_DATA_DIR", tmp.path());
    let config = wenlan_core::config::Config {
        chat_check_enabled: enabled,
        ..Default::default()
    };
    wenlan_core::config::save_config(&config).unwrap();
    CheckSetting {
        previous,
        _tmp: tmp,
        _lock: lock,
    }
}

impl Drop for CheckSetting {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var("WENLAN_DATA_DIR", value),
            None => std::env::remove_var("WENLAN_DATA_DIR"),
        }
    }
}

async fn store(db: &MemoryDB, source_id: &str, memory_type: &str, content: &str) {
    db.upsert_documents(vec![wenlan_types::sources::RawDocument {
        source: "memory".to_string(),
        source_id: source_id.to_string(),
        title: content.chars().take(40).collect(),
        content: content.to_string(),
        last_modified: 1_760_000_000,
        memory_type: Some(memory_type.to_string()),
        confirmed: Some(true),
        enrichment_status: "enriched".to_string(),
        supersede_mode: "archive".to_string(),
        ..Default::default()
    }])
    .await
    .unwrap();
}

async fn call(
    state: &Arc<RwLock<ServerState>>,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let app = crate::router::build_router(state.clone());
    let mut request = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(json) => {
            request = request.header("content-type", "application/json");
            Body::from(json.to_string())
        }
        None => Body::empty(),
    };
    let response = app.oneshot(request.body(body).unwrap()).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

#[tokio::test]
async fn check_and_context_stay_off_until_the_person_turns_them_on() {
    let _off = check_setting(false).await;
    let (state, db, _tmp) = state_with_db().await;
    store(
        &db,
        "mem_storage",
        "decision",
        "Use libSQL instead of a dedicated graph database.",
    )
    .await;
    let (status, json) = call(
        &state,
        "POST",
        "/api/check",
        Some(serde_json::json!({"reply": "Let's switch to a dedicated graph database."})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let response: ChatCheckResponse = serde_json::from_value(json.clone()).unwrap();
    assert!(response.reminders.is_empty(), "{json}");
    assert_eq!(response.skipped, Some(ChatCheckSkipped::Off));
    assert!(db.list_chat_reminder_entries().await.unwrap().is_empty());

    let (status, json) = call(
        &state,
        "POST",
        "/api/check/context",
        Some(serde_json::json!({"prompt": "Should we use a graph database?"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let context: ChatContextResponse = serde_json::from_value(json.clone()).unwrap();
    assert!(context.decisions.is_empty(), "{json}");
    assert_eq!(context.skipped, Some(ChatCheckSkipped::Off));
}

#[tokio::test]
async fn check_returns_a_reminder_with_date_and_source_and_logs_it() {
    let _on = check_setting(true).await;
    let (state, db, _tmp) = state_with_db().await;
    store(
        &db,
        "mem_storage",
        "decision",
        "Use libSQL instead of a dedicated graph database.",
    )
    .await;
    let (status, json) = call(
        &state,
        "POST",
        "/api/check",
        Some(serde_json::json!({
            "reply": "Let's switch to a dedicated graph database.",
            "session": "claude-code:abc",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let response: ChatCheckResponse = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(response.reminders.len(), 1, "{json}");
    let reminder = &response.reminders[0];
    assert_eq!(reminder.source.memory_id, "mem_storage");
    assert!(reminder.source.link.starts_with("wenlan://"));
    assert!(!reminder.decided_on.is_empty());
    assert!(reminder.text.contains(&reminder.decided_on));
    assert_eq!(response.remaining_today, 4);
    let log = db.list_chat_reminder_entries().await.unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0]["op"], "chat.reminder");
    assert_eq!(log[0]["actor"]["session"], "claude-code:abc");
}

/// UX-CHAT-2: nothing conflicts, nothing is said.
#[tokio::test]
async fn ux_chat_2_check_is_silent_when_nothing_conflicts() {
    let _on = check_setting(true).await;
    let (state, db, _tmp) = state_with_db().await;
    store(
        &db,
        "mem_storage",
        "decision",
        "Use libSQL instead of a dedicated graph database.",
    )
    .await;
    let (status, json) = call(
        &state,
        "POST",
        "/api/check",
        Some(serde_json::json!({"reply": "I renamed the helper and ran the tests."})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json,
        serde_json::json!({"reminders": [], "remaining_today": 5})
    );
    assert!(db.list_chat_reminder_entries().await.unwrap().is_empty());
}

#[tokio::test]
async fn check_rejects_an_unknown_space() {
    let _on = check_setting(true).await;
    let (state, _db, _tmp) = state_with_db().await;
    let (status, _) = call(
        &state,
        "POST",
        "/api/check",
        Some(serde_json::json!({"reply": "x y z", "space": "no-such-space"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn check_context_hands_back_relevant_decisions() {
    let _on = check_setting(true).await;
    let (state, db, _tmp) = state_with_db().await;
    store(
        &db,
        "mem_storage",
        "decision",
        "Use libSQL instead of a dedicated graph database for entity storage.",
    )
    .await;
    let (status, json) = call(
        &state,
        "POST",
        "/api/check/context",
        Some(serde_json::json!({"prompt": "Should entity storage move to a graph database?"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let response: ChatContextResponse = serde_json::from_value(json).unwrap();
    assert_eq!(response.decisions.len(), 1);
    assert_eq!(response.decisions[0].source.memory_id, "mem_storage");
    assert!(response
        .context
        .starts_with("Past decisions in Wenlan that bear on this"));
    assert!(response
        .context
        .contains(&response.decisions[0].source.link));

    let (_, empty) = call(
        &state,
        "POST",
        "/api/check/context",
        Some(serde_json::json!({"prompt": "   "})),
    )
    .await;
    let empty: ChatContextResponse = serde_json::from_value(empty).unwrap();
    assert_eq!(empty.skipped, Some(ChatCheckSkipped::Empty));
}

/// UX-CHAT-6: the rules live in Wenlan, so every AI tool gets the same result.
#[tokio::test]
async fn ux_chat_6_every_ai_tool_gets_the_same_reminder_from_wenlan() {
    let _on = check_setting(true).await;
    let (state, db, _tmp) = state_with_db().await;
    store(
        &db,
        "mem_storage",
        "decision",
        "Use libSQL instead of a dedicated graph database.",
    )
    .await;
    // The Claude Code hook and Codex's check_reply tool both only forward the
    // reply; the rules that decide live in the daemon, so the answer is the same.
    let mut answers = Vec::new();
    for session in ["claude-code:abc", "codex:019a-77b"] {
        let (status, json) = call(
            &state,
            "POST",
            "/api/check",
            Some(serde_json::json!({
                "reply": "Let's switch to a dedicated graph database.",
                "session": session,
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{json}");
        let response: ChatCheckResponse = serde_json::from_value(json).unwrap();
        assert_eq!(response.reminders.len(), 1);
        answers.push(response.reminders[0].clone());
    }
    assert_eq!(answers[0].text, answers[1].text);
    assert_eq!(answers[0].source.memory_id, answers[1].source.memory_id);
    assert_eq!(answers[0].decided_on, answers[1].decided_on);
}

#[tokio::test]
async fn held_pinned_decision_remains_listed_but_leaves_context() {
    let _on = check_setting(true).await;
    let (state, db, _tmp) = state_with_db().await;
    store(
        &db,
        "held_decision",
        "decision",
        "Use libSQL for entity storage.",
    )
    .await;
    db.pin_memory("held_decision").await.unwrap();
    db.hold_memory("held_decision", "A tool disagrees", 100)
        .await
        .unwrap();
    let pinned = db.list_pinned_memories().await.unwrap();
    assert!(pinned
        .iter()
        .any(|m| m.source_id == "held_decision" && m.on_hold.is_some()));
    let (status, json) = call(
        &state,
        "POST",
        "/api/check/context",
        Some(serde_json::json!({"prompt": "Should entity storage use libSQL?"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let context: ChatContextResponse = serde_json::from_value(json).unwrap();
    assert!(context.decisions.is_empty());
}

async fn store_in(db: &MemoryDB, source_id: &str, memory_type: &str, content: &str, space: &str) {
    db.upsert_documents(vec![wenlan_types::sources::RawDocument {
        source: "memory".to_string(),
        source_id: source_id.to_string(),
        title: content.chars().take(40).collect(),
        content: content.to_string(),
        last_modified: 1_760_000_000,
        memory_type: Some(memory_type.to_string()),
        space: Some(space.to_string()),
        confirmed: Some(true),
        enrichment_status: "enriched".to_string(),
        supersede_mode: "archive".to_string(),
        ..Default::default()
    }])
    .await
    .unwrap();
}

/// Drops the score floor of the fact bar, keeping the measured word bar and
/// most per prompt: recall's score in a library of a few memories is far
/// below one on a real library, so the plumbing is tested apart from it.
async fn loosen_fact_bar(state: &Arc<RwLock<ServerState>>) {
    let mut s = state.write().await;
    s.fact_floor = wenlan_core::chat_check::FactFloor {
        score: 0.0,
        ..wenlan_core::chat_check::FACT_FLOOR
    };
}

/// UX-MEM-8: the per-prompt call hands out the remembered facts of the
/// project's Space without the in-chat check (which keeps the decisions),
/// never another project's, and records what it served (UX-MEM-5). The route
/// applies the measured bar, so a weak match is not handed out by default.
#[tokio::test]
async fn ux_mem_8_prompt_gets_the_projects_facts_with_the_check_off() {
    let _off = check_setting(false).await;
    let (state, db, _tmp) = state_with_db().await;
    db.create_space("work", None, false).await.unwrap();
    db.create_space("other", None, false).await.unwrap();
    store_in(
        &db,
        "mem_sidecar",
        "fact",
        "The sidecar build on Windows runners needs the Windows SDK installed.",
        "work",
    )
    .await;
    store_in(
        &db,
        "mem_sidecar_decision",
        "decision",
        "Use the Windows SDK for the sidecar build instead of MinGW.",
        "work",
    )
    .await;
    store_in(
        &db,
        "mem_other",
        "fact",
        "The sidecar build on Windows runners in the other project uses MSVC.",
        "other",
    )
    .await;
    let prompt = "Why does the sidecar build fail on the Windows runners?";
    let body = serde_json::json!({
        "prompt": prompt,
        "space": "work",
        "session": "codex:019a-77b",
    });

    // The daemon's own bar: the measured floor and most per prompt. In this
    // tiny library recall scores the matching fact far under the floor, so
    // it is a weak match and nothing is handed out.
    {
        let s = state.read().await;
        assert_eq!(s.fact_floor, wenlan_core::chat_check::FACT_FLOOR);
        assert_eq!(
            s.facts_per_prompt,
            wenlan_core::chat_check::FACTS_PER_PROMPT
        );
    }
    let (status, json) = call(&state, "POST", "/api/check/context", Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let response: ChatContextResponse = serde_json::from_value(json.clone()).unwrap();
    assert!(
        response.facts.is_empty() && response.context.is_empty(),
        "{json}"
    );

    loosen_fact_bar(&state).await;
    let before = chrono::Utc::now().timestamp_millis();
    let (status, json) = call(&state, "POST", "/api/check/context", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let response: ChatContextResponse = serde_json::from_value(json.clone()).unwrap();
    assert!(response.decisions.is_empty(), "{json}");
    assert_eq!(response.skipped, Some(ChatCheckSkipped::Off));
    let ids: Vec<&str> = response
        .facts
        .iter()
        .map(|f| f.source.memory_id.as_str())
        .collect();
    assert!(ids.contains(&"mem_sidecar"), "{json}");
    // A remembered decision is a fact like any other: with the check off it
    // comes under the facts, not as a reminder.
    assert!(ids.contains(&"mem_sidecar_decision"), "{json}");
    assert!(!ids.contains(&"mem_other"), "{json}");
    assert!(response
        .context
        .starts_with("Wenlan remembers (from your earlier work):\n- "));
    assert!(response.context.contains("wenlan://memory/mem_sidecar"));
    let after = chrono::Utc::now().timestamp_millis() + 1;
    assert!(db
        .served_before("mem_sidecar", "codex", after)
        .await
        .unwrap());
    assert!(!db
        .served_before("mem_sidecar", "codex", before)
        .await
        .unwrap());

    // No Space: the project is unknown, so no fact (UX-MEM-6).
    let (_, json) = call(
        &state,
        "POST",
        "/api/check/context",
        Some(serde_json::json!({"prompt": prompt})),
    )
    .await;
    let response: ChatContextResponse = serde_json::from_value(json.clone()).unwrap();
    assert!(
        response.facts.is_empty() && response.context.is_empty(),
        "{json}"
    );
}

/// With the check on, a memory given as a decision is not given again as a
/// fact, and the block holds both parts.
#[tokio::test]
async fn ux_mem_8_decisions_and_facts_are_each_given_once() {
    let _on = check_setting(true).await;
    let (state, db, _tmp) = state_with_db().await;
    loosen_fact_bar(&state).await;
    db.create_space("work", None, false).await.unwrap();
    store_in(
        &db,
        "mem_sidecar",
        "fact",
        "The sidecar build on Windows runners needs the Windows SDK installed.",
        "work",
    )
    .await;
    store_in(
        &db,
        "mem_sidecar_decision",
        "decision",
        "Use the Windows SDK for the sidecar build instead of MinGW.",
        "work",
    )
    .await;
    let (status, json) = call(
        &state,
        "POST",
        "/api/check/context",
        Some(serde_json::json!({
            "prompt": "Should the sidecar build on Windows runners switch to MinGW?",
            "space": "work",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let response: ChatContextResponse = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(response.skipped, None, "{json}");
    let decisions: Vec<&str> = response
        .decisions
        .iter()
        .map(|d| d.source.memory_id.as_str())
        .collect();
    let facts: Vec<&str> = response
        .facts
        .iter()
        .map(|f| f.source.memory_id.as_str())
        .collect();
    assert_eq!(decisions, vec!["mem_sidecar_decision"], "{json}");
    assert!(facts.contains(&"mem_sidecar"), "{json}");
    assert!(!facts.contains(&"mem_sidecar_decision"), "{json}");
    assert!(response.context.starts_with("Past decisions in Wenlan"));
    assert!(response
        .context
        .contains("\n\nWenlan remembers (from your earlier work):\n"));
}
