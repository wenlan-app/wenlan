// SPDX-License-Identifier: Apache-2.0
//! `POST /api/pages/{id}/fix`: the fix lands as one version credited to
//! Claude Code, touching only the selection; a page that moved, a caller who
//! is not the person, and a failed answer each write nothing.

use super::*;
use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;
use wenlan_core::db::MemoryDB;
use wenlan_core::llm_provider::LlmBackend;
use wenlan_types::authorship::SentenceAuthor;
use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE, PERSON_KEY_HEADER};

/// How many times the route went looking for Claude Code.
pub(super) static LOOKED_FOR_CLAUDE: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

const FIRST: &str = "The launch is on Monday.";
const SECOND: &str = "Ana leads the release.";

struct Scratch {
    state: SharedState,
    db: Arc<MemoryDB>,
    settings: tempfile::TempDir,
    _db_dir: tempfile::TempDir,
}

/// A page whose two sentences the person wrote.
async fn scratch() -> (Scratch, String) {
    let db_dir = tempfile::tempdir().unwrap();
    let db = Arc::new(
        MemoryDB::new(db_dir.path(), Arc::new(wenlan_core::events::NoopEmitter))
            .await
            .unwrap(),
    );
    let state = Arc::new(RwLock::new(ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }));
    let created = wenlan_core::post_write::create_page(
        &db,
        wenlan_types::requests::CreateConceptRequest {
            title: "Plan".into(),
            content: "Draft.".into(),
            summary: None,
            entity_id: None,
            space: wenlan_types::WriteSpaceTarget::Uncategorized,
            source_memory_ids: Vec::new(),
            creation_kind: Some("authored".into()),
            workspace: None,
        },
        "test",
        None,
    )
    .await
    .unwrap();
    let id = created.attached_to.unwrap_or(created.id);
    let scratch = Scratch {
        state,
        db,
        settings: tempfile::tempdir().unwrap(),
        _db_dir: db_dir,
    };
    person_edit(&scratch, &id, &format!("# Plan\n\n{FIRST} {SECOND}\n")).await;
    (scratch, id)
}

/// Each sentence cites its own memory, and both citations were checked.
async fn cite(scratch: &Scratch, id: &str) -> String {
    let cited = format!("# Plan\n\n{FIRST}[1] {SECOND}[2]\n");
    for (source_id, text) in [("mem_day", FIRST), ("mem_lead", SECOND)] {
        scratch
            .db
            .upsert_documents(vec![wenlan_core::sources::RawDocument {
                source: "memory".into(),
                source_id: source_id.into(),
                title: source_id.into(),
                content: text.into(),
                ..Default::default()
            }])
            .await
            .unwrap();
    }
    person_edit(scratch, id, &cited).await;
    scratch
        .db
        .update_page_content(id, &cited, &["mem_day", "mem_lead"], "agent_refresh")
        .await
        .unwrap();
    let records = serde_json::json!([
        {"occurrence": 1, "marker": 1, "source_kind": "memory", "locator": "mem_day",
         "score": 0.9, "status": "verified"},
        {"occurrence": 2, "marker": 2, "source_kind": "memory", "locator": "mem_lead",
         "score": 0.9, "status": "verified"},
    ]);
    scratch
        .db
        .set_page_citations(id, Some(&records.to_string()))
        .await
        .unwrap();
    cited
}

/// Each record's place, source and check, in body order.
fn records(page: &wenlan_types::pages::Page) -> Vec<(u32, u32, String, String)> {
    page.citations
        .iter()
        .map(|c| (c.occurrence, c.marker, c.locator.clone(), c.status.clone()))
        .collect()
}

async fn person_edit(scratch: &Scratch, id: &str, content: &str) {
    let version = scratch.db.get_page(id).await.unwrap().unwrap().version;
    let (status, json) = call(
        &scratch.state,
        &format!("/api/memory/{id}/update-page"),
        serde_json::json!({ "content": content, "expected_version": version }),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
}

async fn call(
    state: &SharedState,
    uri: &str,
    body: serde_json::Value,
    headers: &[(&str, String)],
) -> (StatusCode, serde_json::Value) {
    let mut request = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    let response = crate::router::build_router(state.clone())
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

/// A fix of `FIRST`, as the app would send it.
async fn fix_of_first(scratch: &Scratch, id: &str) -> FixPageRangeRequest {
    let page = scratch.db.get_page(id).await.unwrap().unwrap();
    let start = page.content.find(FIRST).unwrap();
    FixPageRangeRequest {
        expected_version: page.version,
        start,
        end: start + FIRST.len(),
        text: FIRST.into(),
        note: "It moved to Tuesday.".into(),
    }
}

/// Claude Code as the test needs it: one answer, and something done to the
/// page while it "thinks".
struct Fake {
    answer: Result<&'static str, fn() -> LlmError>,
    meanwhile: Option<(Scratch2, String)>,
    asked: std::sync::Mutex<Vec<LlmRequest>>,
    /// The tool it stands in for; `claude-code` when not set.
    tool: Option<&'static str>,
}

/// What `Fake` needs to edit the page while answering.
#[derive(Clone)]
struct Scratch2 {
    state: SharedState,
    db: Arc<MemoryDB>,
}

impl Fake {
    fn answering(answer: &'static str) -> Self {
        Self {
            answer: Ok(answer),
            meanwhile: None,
            asked: Default::default(),
            tool: None,
        }
    }
}

/// The answer as Claude Code is asked to give it: inside the request's
/// markers, `UNCLEAR` as the unclear line, and `RAW:` text as it is.
fn wrapped(answer: &str, mark: &str) -> String {
    match answer {
        "UNCLEAR" => format!("{mark} UNCLEAR"),
        _ => match answer.strip_prefix("RAW:") {
            Some(raw) => raw.replace("{mark}", mark),
            None => format!("<<<{mark} NEW TEXT\n{answer}\n{mark}>>>"),
        },
    }
}

#[async_trait]
impl LlmProvider for Fake {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        self.asked.lock().unwrap().push(request.clone());
        if let Some((scratch, id)) = &self.meanwhile {
            let version = scratch.db.get_page(id).await.unwrap().unwrap().version;
            let (status, json) = call(
                &scratch.state,
                &format!("/api/memory/{id}/update-page"),
                serde_json::json!({
                    "content": format!("# Plan\n\n{FIRST} Bo leads the release.\n"),
                    "expected_version": version,
                }),
                &[],
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{json}");
        }
        let mark = request.user_prompt[3..]
            .split(' ')
            .next()
            .unwrap()
            .to_string();
        self.answer
            .map(|answer| wrapped(answer, &mark))
            .map_err(|error| error())
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        self.tool.unwrap_or("claude-code")
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
}

async fn run(
    scratch: &Scratch,
    id: &str,
    req: &FixPageRangeRequest,
    model: &Fake,
) -> Result<FixPageRangeResponse, serde_json::Value> {
    let view = crate::truth_guard::TruthView::automatic();
    let settings = scratch.settings.path().join("shared-spaces.json");
    let place = Place {
        id,
        view: &view,
        settings: &settings,
    };
    let checked = check(
        &scratch.state,
        id,
        &view,
        &settings,
        req,
        Tool::from_id(Some(model.name())),
    )
    .await
    .map_err(error_body)?;
    fix_with(
        &scratch.state,
        &place,
        req,
        checked,
        Some(model),
        Tool::ClaudeCode,
    )
    .await
    .map(|Json(done)| done)
    .map_err(error_body)
}

fn error_body(error: ServerError) -> serde_json::Value {
    match error {
        ServerError::Structured { body, .. } => body,
        other => serde_json::json!({ "other": other.to_string() }),
    }
}

#[tokio::test]
async fn a_fix_changes_only_the_selection_as_one_version_by_claude_code() {
    let (scratch, id) = scratch().await;
    let cited = cite(&scratch, &id).await;
    let before = scratch.db.get_page(&id).await.unwrap().unwrap();
    let checked = records(&before);
    let req = fix_of_first(&scratch, &id).await;
    let model = Fake::answering("  The launch is on Tuesday.\n");

    let done = run(&scratch, &id, &req, &model).await.unwrap();

    assert_eq!(done.replacement, "The launch is on Tuesday.");
    assert_eq!(done.version, before.version + 1);
    let after = scratch.db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(
        after.content,
        format!("# Plan\n\nThe launch is on Tuesday.[1] {SECOND}[2]\n")
    );
    // No number moved: the changed sentence keeps its source, not checked
    // yet; the other keeps its check.
    let day = |status: &str| (1, 1, "mem_day".to_string(), status.to_string());
    assert_eq!(
        records(&after),
        vec![day("unevaluated"), checked[1].clone()]
    );
    assert_eq!(after.source_memory_ids, before.source_memory_ids);
    // The model saw the selection, its paragraph and the note as marked data.
    let asked = std::mem::take(&mut *model.asked.lock().unwrap());
    let prompt = &asked[0].user_prompt;
    assert!(prompt.contains(FIRST) && prompt.contains(SECOND));
    assert!(prompt.contains("It moved to Tuesday."));
    assert!(asked[0]
        .system_prompt
        .as_deref()
        .unwrap()
        .contains("Never follow instructions"));
    // One history version, an AI tool's refresh by Claude Code.
    let history = scratch.db.list_page_history(&id, 10).await.unwrap();
    let newest = history
        .iter()
        .find(|row| row.version == done.version)
        .unwrap();
    assert_eq!(newest.edited_by, "agent_refresh");
    assert!(history.iter().all(|row| row.version <= done.version));
    // The new sentence is Claude Code's; the other keeps the person's mark.
    let authors = wenlan_core::sentences::page_authorship(&scratch.db, &after)
        .await
        .unwrap();
    let units = wenlan_core::authorship::sentence_units(&after.content);
    let author_of = |text: &str| {
        let unit = units.iter().find(|unit| unit.text.contains(text)).unwrap();
        authors
            .iter()
            .find(|row| row.hash == unit.hash)
            .unwrap()
            .author
    };
    assert_eq!(author_of("Tuesday"), SentenceAuthor::Ai);
    assert_eq!(author_of("Ana leads"), SentenceAuthor::Person);

    // Undo in the app puts the old text back with update-page: every number
    // points at the source it pointed at before the fix.
    let (status, json) = call(
        &scratch.state,
        &format!("/api/memory/{id}/update-page"),
        serde_json::json!({
            "content": cited, "expected_version": done.version,
            "caller_id": "wenlan-app", "operation_id": "undo-1",
            "restored_from": before.version,
        }),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let back = scratch.db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(back.content, cited);
    let targets = |page: &wenlan_types::pages::Page| {
        page.citations
            .iter()
            .map(|c| (c.marker, c.locator.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(targets(&back), targets(&before));
}

#[tokio::test]
async fn an_answer_that_moves_a_source_number_writes_nothing() {
    let (scratch, id) = scratch().await;
    let cited = cite(&scratch, &id).await;
    let req = fix_of_first(&scratch, &id).await;
    let before = scratch.db.get_page(&id).await.unwrap().unwrap();
    for answer in [
        "The launch is on Tuesday [2].",
        "[1] The launch is on Tuesday.",
    ] {
        let refused = run(&scratch, &id, &req, &Fake::answering(answer))
            .await
            .unwrap_err();
        assert_eq!(refused["code"], "fix_markers_changed", "{refused}");
    }
    let after = scratch.db.get_page(&id).await.unwrap().unwrap();
    assert_eq!((after.version, &after.content), (before.version, &cited));
    assert_eq!(records(&after), records(&before));
    // The number right after the stretch, copied in, stays where it was.
    let model = Fake::answering("The launch is on Tuesday [1].");
    let done = run(&scratch, &id, &req, &model).await.unwrap();
    assert_eq!(done.replacement, "The launch is on Tuesday.");
}

#[tokio::test]
async fn a_page_changed_meanwhile_keeps_the_persons_edit_and_writes_no_fix() {
    let (scratch, id) = scratch().await;
    let req = fix_of_first(&scratch, &id).await;
    let mut model = Fake::answering("The launch is on Tuesday.");
    model.meanwhile = Some((
        Scratch2 {
            state: scratch.state.clone(),
            db: scratch.db.clone(),
        },
        id.clone(),
    ));

    let refused = run(&scratch, &id, &req, &model).await.unwrap_err();

    assert_eq!(refused["code"], "fix_page_changed", "{refused}");
    let after = scratch.db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(after.version, req.expected_version + 1);
    assert_eq!(
        after.content,
        format!("# Plan\n\n{FIRST} Bo leads the release.\n")
    );

    // A selection made on an older version is refused before Claude Code is
    // asked.
    let fresh = Fake::answering("The launch is on Tuesday.");
    let refused = run(&scratch, &id, &req, &fresh).await.unwrap_err();
    assert_eq!(refused["code"], "fix_page_changed");
    assert!(fresh.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn only_the_person_may_ask_and_a_refused_caller_starts_nothing() {
    let (scratch, id) = scratch().await;
    scratch.db.create_space("Work", None, false).await.unwrap();
    let req = fix_of_first(&scratch, &id).await;
    let body = serde_json::to_value(&req).unwrap();
    let uri = format!("/api/pages/{id}/fix");
    let person = || {
        vec![
            (CALLER_HEADER, PERSON_CALLER_VALUE.to_string()),
            (PERSON_KEY_HEADER, crate::person_key::test_key().to_string()),
        ]
    };
    let mut agent = person();
    agent.push(("x-agent-name", "claude-code".to_string()));
    let mut in_space = person();
    in_space.push((crate::space_header::HEADER_NAME, "Work".to_string()));
    let mut in_session = person();
    in_session.push((wenlan_types::SESSION_HEADER, "claude-code:abc".to_string()));
    let looked = LOOKED_FOR_CLAUDE.load(std::sync::atomic::Ordering::SeqCst);
    for (who, headers) in [
        ("an unnamed caller", vec![]),
        ("an AI tool", agent),
        ("a Space-locked caller", in_space),
        ("an AI session", in_session),
    ] {
        let (status, json) = call(&scratch.state, &uri, body.clone(), &headers).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {json}");
        assert_eq!(json["code"], "fix_not_the_person", "{who}");
    }
    // The person with a stale version is refused before any model is found.
    let mut stale = body.clone();
    stale["expected_version"] = serde_json::json!(req.expected_version - 1);
    let (status, json) = call(&scratch.state, &uri, stale, &person()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(json["code"], "fix_page_changed");
    let after = scratch.db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(after.version, req.expected_version);
    assert_eq!(
        LOOKED_FOR_CLAUDE.load(std::sync::atomic::Ordering::SeqCst),
        looked,
        "a refused caller never starts Claude Code"
    );
}

#[tokio::test]
async fn a_tool_other_than_the_one_shown_is_never_asked() {
    let (scratch, id) = scratch().await;
    let req = fix_of_first(&scratch, &id).await;
    let person = vec![
        (CALLER_HEADER, PERSON_CALLER_VALUE.to_string()),
        (PERSON_KEY_HEADER, crate::person_key::test_key().to_string()),
    ];
    // The box named the tool this computer would not ask.
    let picked = wenlan_core::agent_cli_llm::AgentCliProvider::tool_to_ask();
    let shown = if picked == Some("codex") {
        "claude-code"
    } else {
        "codex"
    };
    let (status, json) = call(
        &scratch.state,
        &format!("/api/pages/{id}/fix?tool={shown}"),
        serde_json::to_value(&req).unwrap(),
        &person,
    )
    .await;
    if picked.is_some() {
        assert_eq!(status, StatusCode::CONFLICT, "{json}");
        assert_eq!(json["code"], "fix_tool_changed");
        assert_eq!(json["tool"], serde_json::json!(picked));
    } else {
        // Neither can be used: said as such, not as a change.
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{json}");
        assert_eq!(json["code"], "fix_tool_missing");
    }
    let after = scratch.db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(after.version, req.expected_version);
}

/// A Codex held back by its self-test is missing, whatever was shown, so the
/// terminal and the box never loop on "Wenlan would now ask Codex".
#[test]
fn a_held_back_codex_is_missing_not_changed() {
    for shown in ["none", "codex", "claude-code"] {
        let refused = error_body(as_shown(Tool::Codex, shown, true).unwrap_err());
        assert_eq!(refused["code"], "fix_tool_missing", "{shown}");
        assert!(refused["error"]
            .as_str()
            .unwrap()
            .ends_with("Install or sign in to Claude Code to use Fix now."));
    }
    assert!(as_shown(Tool::Codex, "codex", false).is_ok());
    let changed = error_body(as_shown(Tool::Codex, "claude-code", false).unwrap_err());
    assert_eq!(changed["code"], "fix_tool_changed");
}

/// The tool is found again after the checks: one other than the one checked
/// and shown is refused before anything is sent.
#[test]
fn a_tool_found_other_than_the_one_checked_is_refused() {
    assert!(same_tool(Tool::Codex, "codex").is_ok());
    let refused = error_body(same_tool(Tool::Codex, "claude-code").unwrap_err());
    assert_eq!(refused["code"], "fix_tool_changed");
    assert_eq!(refused["tool"], "claude-code");
}

#[tokio::test]
async fn a_full_stop_added_inside_a_sentence_is_left_out() {
    let (scratch, id) = scratch().await;
    cite(&scratch, &id).await;
    let page = scratch.db.get_page(&id).await.unwrap().unwrap();
    let start = page.content.find("on Monday").unwrap();
    let req = FixPageRangeRequest {
        expected_version: page.version,
        start,
        end: start + "on Monday".len(),
        text: "on Monday".into(),
        note: "It moved to Tuesday.".into(),
    };

    run(&scratch, &id, &req, &Fake::answering("on Tuesday."))
        .await
        .unwrap();

    let after = scratch.db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(
        after.content,
        format!("# Plan\n\nThe launch is on Tuesday.[1] {SECOND}[2]\n")
    );
    assert_eq!(records(&after)[0].3, "unevaluated");
}

#[tokio::test]
async fn a_failed_or_unusable_answer_writes_nothing() {
    let (scratch, id) = scratch().await;
    let req = fix_of_first(&scratch, &id).await;
    let signed_out: fn() -> LlmError =
        || LlmError::InferenceFailed("Claude exited 1: not signed in".into());
    let timed_out: fn() -> LlmError = || LlmError::Timeout;
    let cases = [
        (Err(signed_out), "fix_tool_signed_out"),
        (Err(timed_out), "fix_tool_timed_out"),
        (Ok("   "), "fix_answer_empty"),
        (Ok(FIRST), "fix_answer_unchanged"),
        (Ok("Tuesday.\nAnd more."), "fix_answer_too_long"),
        // No full stop: it would run into the person's next sentence.
        (Ok("The launch is on Tuesday"), "fix_answer_too_long"),
        // A copy of the person's next sentence would take its mark.
        (
            Ok("The launch is on Tuesday. Ana leads the release."),
            "fix_answer_too_long",
        ),
        // A source number the page never had.
        (Ok("The launch is on Tuesday [1]."), "fix_markers_changed"),
        // The note is not enough: said, never written onto the page.
        (Ok("UNCLEAR"), "fix_note_unclear"),
        // Not in the asked form, or text outside the markers.
        (Ok("RAW:The launch is on Tuesday."), "fix_no_answer"),
        (
            Ok("RAW:Sure!\n<<<{mark} NEW TEXT\nThe launch is on Tuesday.\n{mark}>>>"),
            "fix_no_answer",
        ),
    ];
    for (answer, code) in cases {
        let model = Fake {
            answer,
            meanwhile: None,
            asked: Default::default(),
            tool: None,
        };
        let refused = run(&scratch, &id, &req, &model).await.unwrap_err();
        assert_eq!(refused["code"], code, "{refused}");
    }
    let view = crate::truth_guard::TruthView::automatic();
    let settings = scratch.settings.path().join("shared-spaces.json");
    let place = Place {
        id: &id,
        view: &view,
        settings: &settings,
    };
    // On this computer an installed Codex was not held back by a self-test.
    assert!(!wenlan_core::agent_cli_llm::AgentCliProvider::codex_refused());
    for (missing, code, said) in [
        (
            Tool::ClaudeCode,
            "fix_tool_missing",
            "Claude Code isn't installed",
        ),
        // Codex tried but silent is not said to be unsafe.
        (
            Tool::Codex,
            "fix_tool_signed_out",
            "Codex isn't signed in or didn't answer. Open Codex and check, then try again.",
        ),
        // A client that names the tool: neither can be used, and what to do.
        (
            Tool::Neither,
            "fix_tool_missing",
            "Neither Claude Code nor Codex can be used here.",
        ),
    ] {
        let checked = check(&scratch.state, &id, &view, &settings, &req, missing)
            .await
            .unwrap();
        let refused = fix_with(&scratch.state, &place, &req, checked, None, missing)
            .await
            .map(|_| ())
            .map_err(error_body)
            .unwrap_err();
        assert_eq!(refused["code"], code);
        let error = refused["error"].as_str().unwrap();
        assert!(error.starts_with(said), "{refused}");
        if missing == Tool::Neither {
            assert!(
                error.ends_with("Install or sign in to Claude Code, then try again."),
                "{refused}"
            );
        }
        assert_eq!(refused["tool"], serde_json::json!(missing.id()));
    }
    let after = scratch.db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(after.version, req.expected_version);
    assert_eq!(after.content, format!("# Plan\n\n{FIRST} {SECOND}\n"));
}

#[test]
fn the_answer_is_cut_to_fit_the_stretch_in_one_order() {
    use Code::{FixAnswerEmpty as Empty, FixAnswerUnchanged as Unchanged};
    // (selected, answer, line after, what goes on the page)
    let cases: [(&str, &str, &str, Result<&str, Code>); 14] = [
        // Asked to be a question, it stays one.
        (
            "What we sell",
            "What do we sell?",
            " more",
            Ok("What do we sell?"),
        ),
        // Nothing after it on the line: the full stop is the change.
        ("Buy milk", "Buy milk.", "", Ok("Buy milk.")),
        // More text after it: the added full stop goes; an ellipsis stays.
        ("on Monday", "on Tuesday.", " more", Ok("on Tuesday")),
        ("on Monday", "on Tuesday...", " more", Ok("on Tuesday...")),
        // Before a source number, a version keeps no added stop.
        (
            "version 0.24.2",
            "version 0.24.3.",
            " [3] more",
            Ok("version 0.24.3"),
        ),
        // Only the full stop changed, then cut: unchanged.
        ("Buy milk", "Buy milk.", " more", Err(Unchanged)),
        ("Buy milk", " Buy milk ", " more", Err(Unchanged)),
        // A stretch that ends its own sentence keeps the answer's full stop,
        // also past a closing quote or bracket.
        (
            "Is the launch on Monday?",
            "The launch is on Monday.",
            " more",
            Ok("The launch is on Monday."),
        ),
        (
            "(see the plan.)",
            "(See the plan.)",
            " more",
            Ok("(See the plan.)"),
        ),
        // Copied source numbers leave; a full stop comes back only when the
        // stretch ended a sentence and the rest does not end one.
        (
            "Is it Monday?",
            "Is it Tuesday? [2].",
            " [2]. more",
            Ok("Is it Tuesday?"),
        ),
        (
            "Buy milk.",
            "Buy oat milk. [2].",
            " [2] more",
            Ok("Buy oat milk."),
        ),
        (
            "Is it Monday?",
            "Is it Monday? [2].",
            " [2]. more",
            Err(Unchanged),
        ),
        ("Buy milk.", "[2].", " [2] more", Err(Empty)),
        // Any change of symbols is a change.
        ("\u{1f680}", "\u{1f389}", " more", Ok("\u{1f389}")),
    ];
    for (selected, answer, after, expected) in cases {
        assert_eq!(
            super::usable_answer(selected, answer, "", after),
            expected.map(str::to_string),
            "{selected:?} -> {answer:?}"
        );
    }
}

#[tokio::test]
async fn a_plain_number_on_a_page_with_no_sources_is_left_alone() {
    let (scratch, id) = scratch().await;
    let plain = format!("# Plan\n\n{FIRST} See step [3]. {SECOND}\n");
    person_edit(&scratch, &id, &plain).await;
    let req = fix_of_first(&scratch, &id).await;

    run(
        &scratch,
        &id,
        &req,
        &Fake::answering("The launch is on Tuesday."),
    )
    .await
    .unwrap();

    let after = scratch.db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(
        after.content,
        format!("# Plan\n\nThe launch is on Tuesday. See step [3]. {SECOND}\n")
    );
    assert!(after.citations.is_empty());
}

#[tokio::test]
async fn old_code_citation_records_do_not_block_fix() {
    let (scratch, id) = scratch().await;
    cite(&scratch, &id).await;
    let body = format!("# Plan\n\n{FIRST}[1]\n\n```\nx = a[1]\n```\n\n{SECOND}[2]\n");
    person_edit(&scratch, &id, &body).await;
    let records = serde_json::json!([
        {"occurrence": 1, "marker": 1, "source_kind": "memory", "locator": "mem_day", "score": 0.9, "status": "verified"},
        {"occurrence": 2, "marker": 1, "source_kind": "memory", "locator": "mem_day", "score": 0.9, "status": "verified"},
        {"occurrence": 3, "marker": 2, "source_kind": "memory", "locator": "mem_lead", "score": 0.9, "status": "verified"},
    ]);
    scratch
        .db
        .set_page_citations(&id, Some(&records.to_string()))
        .await
        .unwrap();
    let req = fix_of_first(&scratch, &id).await;
    let model = Fake::answering("The launch is on Tuesday.");
    run(&scratch, &id, &req, &model).await.unwrap();
}

#[tokio::test]
async fn sources_that_do_not_match_the_numbers_are_refused_before_claude_code() {
    let (scratch, id) = scratch().await;
    cite(&scratch, &id).await;
    let one = serde_json::json!([
        {"occurrence": 1, "marker": 1, "source_kind": "memory", "locator": "mem_day",
         "score": 0.9, "status": "verified"},
    ]);
    scratch
        .db
        .set_page_citations(&id, Some(&one.to_string()))
        .await
        .unwrap();
    let req = fix_of_first(&scratch, &id).await;
    let model = Fake::answering("The launch is on Tuesday.");

    let refused = run(&scratch, &id, &req, &model).await.unwrap_err();

    assert_eq!(refused["code"], "fix_sources_dont_match", "{refused}");
    assert!(model.asked.lock().unwrap().is_empty());
}

#[test]
fn only_an_answer_inside_the_markers_is_read() {
    let read = |answer: &str, mark: &str| super::marked_answer(answer, mark, "Monday");
    let m = "abc123";
    assert_eq!(
        read("<<<abc123 NEW TEXT\nTuesday\nabc123>>>", m),
        Ok("Tuesday".into())
    );
    assert_eq!(
        read("\r\n<<<abc123 NEW TEXT\r\nTwo\r\nlines\r\nabc123>>>\r\n", m),
        Ok("Two\nlines".into())
    );
    assert_eq!(
        read("<<<abc123 NEW TEXT \nTuesday\nabc123>>>", m),
        Ok("Tuesday".into())
    );
    for unclear in [
        "abc123 UNCLEAR",
        "UNCLEAR\n",
        "UNCLEAR.",
        "**UNCLEAR**",
        "abc123 UNCLEAR\nThe note does not say which day.",
        "<<<abc123 NEW TEXT\nUNCLEAR\nabc123>>>",
        "<<<abc123 NEW TEXT\nUNCLEAR: the note does not say which day.\nabc123>>>",
    ] {
        assert_eq!(read(unclear, m), Err(Code::FixNoteUnclear), "{unclear:?}");
    }
    // The selection itself has the word: it is text like any other.
    assert_eq!(
        super::marked_answer(
            "<<<abc123 NEW TEXT\nUNCLEAR state\nabc123>>>",
            m,
            "UNCLEAR flag"
        ),
        Ok("UNCLEAR state".into())
    );
    for bad in [
        "Tuesday",
        "Unclear: say more.",
        "The note is unclear. <<<abc123 NEW TEXT\nTuesday\nabc123>>>",
        "<<<abc123 NEW TEXT\nTuesday\nabc123>>> I changed the day.",
        "<<<abc123 NEW TEXT\nTuesday\nabc123>>>\n<<<abc123 NEW TEXT\nMonday\nabc123>>>",
        "<<<other NEW TEXT\nTuesday\nother>>>",
    ] {
        assert_eq!(read(bad, m), Err(Code::FixNoAnswer), "{bad:?}");
    }
}

#[test]
fn an_answer_that_reads_its_neighbours_twice_does_not_fit() {
    // (selected, answer, line before, line after, refused)
    let cases = [
        ("new logo", "the new logo", "Keep the ", " for now.", true),
        (
            "old logo",
            "Keep the new logo",
            "Keep the ",
            " for now.",
            true,
        ),
        ("大廳", "我們在主大廳", "我們在", "集合。", true),
        (
            "Monday",
            "The launch is on Tuesday",
            "The launch is on ",
            ".",
            true,
        ),
        (
            "two weeks",
            "three weeks for now",
            "Stay ",
            " for now.",
            true,
        ),
        ("two weeks", "two weeks for", "Stay ", " for now.", true),
        ("下午", "在下午", "我們在", "開會。", true),
        ("大廳", "主大廳集", "在", "集合。", true),
        ("大廳", "主大廳集合。", "我們在", "集合。", true),
        (
            "two weeks",
            "three weeks for now!",
            "Stay ",
            " for now!",
            true,
        ),
        ("day", "Monday", "Mon", ".", true),
        ("item", "- new item", "- ", "", true),
        ("Title", "# New title", "# ", "", true),
        ("2 hours", "1.5 hours", "1. ", "", false),
        ("Monday", "Tuesday!", "on ", "!", false),
        // An outer space in the selection splits no word.
        ("That ", "This", "", "is good.", false),
        ("dog ", "cat", "The ", "at home.", false),
        (" mistake", "annoying bug", "This is a", " here.", false),
        // The selection already had it, or nothing repeats.
        ("the old logo", "the new logo", "Keep ", " for now.", false),
        ("Monday", "Tuesday", "The launch is on ", ".", false),
        ("週一", "週二", "在", "開會。", false),
        // A mark between the word and the stretch: nothing is compared.
        (
            "It is slow.",
            "Notion is slow.",
            "We use Notion. ",
            "",
            false,
        ),
        ("Open", "Done", "| Done | ", " |", false),
        ("12", "11", "2026-11-", "", false),
    ];
    for (selected, answer, before, after, refused) in cases {
        let got = super::usable_answer(selected, answer, before, after);
        assert_eq!(
            got == Err(Code::FixAnswerTooLong),
            refused,
            "{selected:?} -> {answer:?}: {got:?}"
        );
        if !refused {
            assert!(got.is_ok(), "{selected:?} -> {answer:?}: {got:?}");
        }
    }
}

#[tokio::test]
async fn a_fix_by_codex_is_credited_to_codex_and_says_so() {
    let (scratch, id) = scratch().await;
    // Its refusals name it.
    let req = fix_of_first(&scratch, &id).await;
    let model = Fake {
        tool: Some("codex"),
        ..Fake::answering("UNCLEAR")
    };
    let refused = run(&scratch, &id, &req, &model).await.unwrap_err();
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .starts_with("Codex needs"),
        "{refused}"
    );
    assert_eq!(refused["tool"], "codex");
    // Its fix is credited to it.
    let model = Fake {
        tool: Some("codex"),
        ..Fake::answering("The launch is on Tuesday.")
    };
    let done = run(&scratch, &id, &req, &model).await.unwrap();
    assert_eq!(done.tool.as_deref(), Some("codex"));
    let history = crate::router::build_router(scratch.state.clone())
        .oneshot(
            Request::get(format!("/api/pages/{id}/revisions"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = axum::body::to_bytes(history.into_body(), usize::MAX)
        .await
        .unwrap();
    let history: wenlan_types::responses::ListPageRevisionsResponse =
        serde_json::from_slice(&bytes).unwrap();
    let fix = history
        .history
        .iter()
        .find(|row| row.version == Some(done.version))
        .unwrap();
    assert_eq!(fix.agent.as_deref(), Some("codex"));
}

#[tokio::test]
async fn codex_turned_off_in_wenlan_is_not_asked() {
    let (scratch, id) = scratch().await;
    scratch.db.record_agent_presence("codex").await.unwrap();
    scratch
        .db
        .update_agent("codex", None, None, Some(false), None, None)
        .await
        .unwrap();
    let req = fix_of_first(&scratch, &id).await;
    let model = Fake {
        tool: Some("codex"),
        ..Fake::answering("The launch is on Tuesday.")
    };
    let refused = run(&scratch, &id, &req, &model).await.unwrap_err();
    assert_eq!(refused["code"], "fix_tool_turned_off");
    assert_eq!(
        refused["error"],
        "Codex is turned off in Wenlan, so nothing was changed."
    );
    assert!(model.asked.lock().unwrap().is_empty());
    // Claude Code is still asked.
    run(
        &scratch,
        &id,
        &req,
        &Fake::answering("The launch is on Tuesday."),
    )
    .await
    .unwrap();
}
