//! Session attribution: the `session` tool argument (or the environment)
//! reaches the daemon as `x-wenlan-session`, after one `POST /api/sessions`.

use rmcp::model::CallToolResult;
use wenlan_mcp::client::WenlanClient;
use wenlan_mcp::tools::{
    CaptureParams, CreateFolderParams, DocFixParams, MovePageParams, PageBasisParams,
    RenamePageParams, SteepAction, SteepParams, TransportMode, UpdateBriefParams, WenlanMcpServer,
    WritePageParams,
};
use wenlan_types::responses::StoreMemoryResponse;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Tests here read and write process environment variables.
static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn clear_env() {
    std::env::remove_var("WENLAN_SESSION");
    std::env::remove_var("CODEX_THREAD_ID");
}

fn server(mock: &MockServer, transport: TransportMode) -> WenlanMcpServer {
    WenlanMcpServer::new(
        WenlanClient::new(mock.uri()),
        transport,
        "test-agent".into(),
        None,
    )
}

fn store_response() -> StoreMemoryResponse {
    serde_json::from_value(serde_json::json!({
        "source_id": "mem_s1",
        "chunks_created": 1,
        "memory_type": "fact",
        "entity_id": null,
        "quality": null,
        "warnings": [],
        "near_duplicate": null,
        "gated": false,
        "extraction_method": "none",
        "enrichment": "",
        "hint": ""
    }))
    .unwrap()
}

async fn mount_daemon(mock: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/api/memory/store"))
        .respond_with(ResponseTemplate::new(200).set_body_json(store_response()))
        .mount(mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/sessions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": "ses_x", "tool": "claude-code", "external_id": "abc-123",
            "first_write_at": 1, "last_write_at": 1
        })))
        .mount(mock)
        .await;
}

fn capture(session: Option<&str>) -> CaptureParams {
    CaptureParams {
        content: "session stamping".into(),
        memory_type: None,
        space: None,
        entity: None,
        entity_type: None,
        entity_id: None,
        confidence: None,
        supersedes: None,
        structured_fields: None,
        retrieval_cue: None,
        session: session.map(str::to_string),
        said: None,
        unasked: None,
    }
}

fn session_header(request: &wiremock::Request) -> Option<String> {
    request
        .headers
        .get("x-wenlan-session")
        .map(|value| value.to_str().unwrap().to_string())
}

/// The requests the tool sent, leaving out the best-effort side reads each
/// reply makes (the steep count, and where the conversation was saved); they
/// are not what these tests stamp or announce.
async fn sent(mock: &MockServer) -> Vec<wiremock::Request> {
    mock.received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|request| {
            let path = request.url.path();
            path != "/api/steep/worklist" && !path.ends_with("/saved-in")
        })
        .collect()
}

fn is_ok(result: &CallToolResult) -> bool {
    result.is_error != Some(true)
}

#[tokio::test]
async fn capture_announces_the_session_once_then_stamps_each_write() {
    let _guard = ENV_LOCK.lock().await;
    clear_env();
    let mock = MockServer::start().await;
    mount_daemon(&mock).await;
    let server = server(&mock, TransportMode::Stdio);

    for _ in 0..2 {
        let result = server
            .capture_impl(capture(Some("claude-code:abc-123")))
            .await
            .unwrap();
        assert!(is_ok(&result));
    }

    let requests = sent(&mock).await;
    let paths: Vec<_> = requests.iter().map(|r| r.url.path().to_string()).collect();
    assert_eq!(
        paths,
        ["/api/sessions", "/api/memory/store", "/api/memory/store"],
        "metadata is posted once, before the first write"
    );
    let announced: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(announced["session"], "claude-code:abc-123");
    assert!(announced["cwd"].is_string());
    assert_eq!(
        session_header(&requests[1]).as_deref(),
        Some("claude-code:abc-123")
    );
    assert_eq!(
        session_header(&requests[2]).as_deref(),
        Some("claude-code:abc-123")
    );
}

#[tokio::test]
async fn no_session_means_no_header_and_no_announcement() {
    let _guard = ENV_LOCK.lock().await;
    clear_env();
    let mock = MockServer::start().await;
    mount_daemon(&mock).await;

    server(&mock, TransportMode::Stdio)
        .capture_impl(capture(None))
        .await
        .unwrap();

    let requests = sent(&mock).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(session_header(&requests[0]), None);
}

#[tokio::test]
async fn argument_beats_environment_and_invalid_values_are_ignored() {
    let _guard = ENV_LOCK.lock().await;
    clear_env();
    std::env::set_var("WENLAN_SESSION", "cursor:from-env");
    let mock = MockServer::start().await;
    mount_daemon(&mock).await;
    let server = server(&mock, TransportMode::Stdio);

    server
        .capture_impl(capture(Some("claude-code:from-arg")))
        .await
        .unwrap();
    // A malformed argument is ignored, and the environment applies instead.
    let result = server
        .capture_impl(capture(Some("not a session")))
        .await
        .unwrap();
    assert!(is_ok(&result), "a bad session never fails the write");
    clear_env();

    let requests = sent(&mock).await;
    let stamped: Vec<_> = requests
        .iter()
        .filter(|r| r.url.path() == "/api/memory/store")
        .map(session_header)
        .collect();
    assert_eq!(
        stamped,
        [
            Some("claude-code:from-arg".to_string()),
            Some("cursor:from-env".to_string())
        ]
    );
}

#[tokio::test]
async fn codex_thread_id_is_the_last_resort() {
    let _guard = ENV_LOCK.lock().await;
    clear_env();
    std::env::set_var("CODEX_THREAD_ID", "019a-thread");
    let mock = MockServer::start().await;
    mount_daemon(&mock).await;

    server(&mock, TransportMode::Stdio)
        .capture_impl(capture(None))
        .await
        .unwrap();
    clear_env();

    let requests = sent(&mock).await;
    let store = requests
        .iter()
        .find(|r| r.url.path() == "/api/memory/store")
        .unwrap();
    assert_eq!(session_header(store).as_deref(), Some("codex:019a-thread"));
}

#[tokio::test]
async fn a_remote_facing_server_ignores_its_own_environment() {
    let _guard = ENV_LOCK.lock().await;
    clear_env();
    std::env::set_var("WENLAN_SESSION", "cursor:server-env");
    let mock = MockServer::start().await;
    mount_daemon(&mock).await;
    let server = server(&mock, TransportMode::Http);

    server.capture_impl(capture(None)).await.unwrap();
    server
        .capture_impl(capture(Some("claude-code:remote-caller")))
        .await
        .unwrap();
    clear_env();

    let requests = sent(&mock).await;
    let stores: Vec<_> = requests
        .iter()
        .filter(|r| r.url.path() == "/api/memory/store")
        .map(session_header)
        .collect();
    assert_eq!(
        stores,
        [None, Some("claude-code:remote-caller".to_string())]
    );
    // The server's own cwd and repository do not describe a remote caller.
    let announced = requests
        .iter()
        .find(|r| r.url.path() == "/api/sessions")
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&announced.body).unwrap();
    assert_eq!(body["session"], "claude-code:remote-caller");
    assert!(body.get("cwd").is_none());
}

#[tokio::test]
async fn write_page_and_update_brief_carry_the_session() {
    let _guard = ENV_LOCK.lock().await;
    clear_env();
    let mock = MockServer::start().await;
    mount_daemon(&mock).await;
    Mock::given(method("POST"))
        .and(path("/api/pages"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "id": "page_1" })),
        )
        .mount(&mock)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/api/brief"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "space": "work", "brief_version": 1, "applied": [], "conflicts": [],
            "projection_path": null, "warnings": []
        })))
        .mount(&mock)
        .await;
    let server = server(&mock, TransportMode::Stdio);

    server
        .write_page_impl(WritePageParams {
            person_asked: None,
            citation_targets: vec![],
            organize_run_id: None,
            page_id: None,
            title: Some("T".into()),
            content: "body".into(),
            summary: None,
            entity_id: None,
            space: None,
            source_memory_ids: vec![],
            expected_version: None,
            session: Some("claude-code:abc-123".into()),
            basis: Vec::new(),
            code_basis: Vec::new(),
            minor: None,
        })
        .await
        .unwrap();
    server
        .update_brief_impl(UpdateBriefParams {
            space: Some("work".into()),
            operation_id: Some("op-1".into()),
            summary: None,
            mutations: vec![serde_json::from_value(serde_json::json!({
                "kind": "add", "text": "x", "state": "active"
            }))
            .unwrap()],
            session: Some("claude-code:abc-123".into()),
        })
        .await
        .unwrap();

    let requests = sent(&mock).await;
    for wanted in ["/api/pages", "/api/brief"] {
        let request = requests.iter().find(|r| r.url.path() == wanted).unwrap();
        assert_eq!(
            session_header(request).as_deref(),
            Some("claude-code:abc-123"),
            "{wanted}"
        );
    }
    let announcements = requests
        .iter()
        .filter(|r| r.url.path() == "/api/sessions")
        .count();
    assert_eq!(announcements, 1, "one announcement per session per process");
}

#[tokio::test]
async fn a_steep_rewrite_carries_the_session() {
    let _guard = ENV_LOCK.lock().await;
    clear_env();
    let mock = MockServer::start().await;
    mount_daemon(&mock).await;
    Mock::given(method("POST"))
        .and(path("/api/steep/commit"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "page_id": "page_1", "outcome": "written", "replayed": false
        })))
        .mount(&mock)
        .await;
    let server = server(&mock, TransportMode::Stdio);

    let result = server
        .steep_impl(SteepParams {
            left_out: None,
            action: SteepAction::Commit,
            page_id: None,
            item_ids: None,
            token: Some("stp_x".into()),
            title: None,
            content: Some("body [1]".into()),
            answers: None,
            limit: None,
            cursor: None,
            space: None,
            session: Some("claude-code:abc-123".into()),
        })
        .await
        .unwrap();
    assert!(is_ok(&result), "{result:?}");

    let requests = sent(&mock).await;
    let commit = requests
        .iter()
        .find(|r| r.url.path() == "/api/steep/commit")
        .unwrap();
    assert_eq!(
        session_header(commit).as_deref(),
        Some("claude-code:abc-123")
    );
}

#[tokio::test]
async fn an_archive_through_delete_page_carries_the_session() {
    let _guard = ENV_LOCK.lock().await;
    clear_env();
    std::env::set_var("WENLAN_SESSION", "claude-code:abc-123");
    let mock = MockServer::start().await;
    mount_daemon(&mock).await;
    Mock::given(method("DELETE"))
        .and(path("/api/pages/page_s1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": "archived", "restorable": true, "version": 3
        })))
        .mount(&mock)
        .await;
    let server = server(&mock, TransportMode::Stdio);

    let result = server.delete_page_impl("page_s1").await.unwrap();
    clear_env();
    assert!(is_ok(&result), "{result:?}");

    let requests = sent(&mock).await;
    let delete = requests
        .iter()
        .find(|r| r.method.as_str() == "DELETE")
        .expect("the archive reached the daemon");
    assert_eq!(
        session_header(delete).as_deref(),
        Some("claude-code:abc-123")
    );
}

#[tokio::test]
async fn forget_and_confirm_carry_the_session() {
    let _guard = ENV_LOCK.lock().await;
    clear_env();
    std::env::set_var("WENLAN_SESSION", "claude-code:abc-123");
    let mock = MockServer::start().await;
    mount_daemon(&mock).await;
    Mock::given(method("DELETE"))
        .and(path("/api/memory/delete/mem_s1"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({"deleted": true})),
        )
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/memory/confirm/mem_s1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"confirmed": true, "updated": true})),
        )
        .mount(&mock)
        .await;
    let server = server(&mock, TransportMode::Stdio);

    let forget = server.forget_impl("mem_s1").await.unwrap();
    let confirm = server.confirm_memory_impl("mem_s1").await.unwrap();
    clear_env();
    assert!(is_ok(&forget), "{forget:?}");
    assert!(is_ok(&confirm), "{confirm:?}");

    let requests = sent(&mock).await;
    for wanted in ["/api/memory/delete/mem_s1", "/api/memory/confirm/mem_s1"] {
        let request = requests
            .iter()
            .find(|r| r.url.path() == wanted)
            .unwrap_or_else(|| panic!("{wanted} reached the daemon"));
        assert_eq!(
            session_header(request).as_deref(),
            Some("claude-code:abc-123"),
            "{wanted}"
        );
    }
}

#[tokio::test]
async fn the_other_page_writes_carry_the_session() {
    let _guard = ENV_LOCK.lock().await;
    clear_env();
    std::env::set_var("WENLAN_SESSION", "claude-code:abc-123");
    let mock = MockServer::start().await;
    mount_daemon(&mock).await;
    let server = server(&mock, TransportMode::Stdio);

    // The daemon mock answers none of these; only what is sent is checked.
    let params = |value| serde_json::from_value::<RenamePageParams>(value).unwrap();
    let _ = server
        .rename_page_impl(params(serde_json::json!({
            "page_id": "page_s1", "title": "New", "expected_version": 1
        })))
        .await;
    let params = |value| serde_json::from_value::<MovePageParams>(value).unwrap();
    let _ = server
        .move_page_impl(params(serde_json::json!({
            "page_id": "page_s1", "expected_storage_path": "a.md",
            "folder_path": "f", "operation_id": "op_1"
        })))
        .await;
    let params = |value| serde_json::from_value::<CreateFolderParams>(value).unwrap();
    let _ = server
        .create_folder_impl(params(serde_json::json!({ "name": "f" })))
        .await;
    for action in ["mark", "confirm", "remove"] {
        let params = |value| serde_json::from_value::<PageBasisParams>(value).unwrap();
        let _ = server
            .page_basis_impl(params(serde_json::json!({
                "page_id": "page_s1", "basis_page_id": "page_s2",
                "action": action, "version": 1
            })))
            .await;
    }
    let params = |value| serde_json::from_value::<DocFixParams>(value).unwrap();
    let _ = server
        .doc_fix_impl(params(serde_json::json!({
            "action": "unfollow", "page_id": "page_s1", "space": "Work"
        })))
        .await;
    clear_env();

    let writes: Vec<_> = sent(&mock)
        .await
        .into_iter()
        .filter(|r| r.method.as_str() != "GET" && r.url.path() != "/api/sessions")
        .map(|r| (format!("{} {}", r.method, r.url.path()), session_header(&r)))
        .collect();
    let session = || Some("claude-code:abc-123".to_string());
    assert_eq!(
        writes,
        [
            ("POST /api/pages/page_s1/rename".to_string(), session()),
            ("POST /api/pages/page_s1/move".to_string(), session()),
            ("POST /api/knowledge/folders".to_string(), session()),
            (
                "PUT /api/pages/page_s1/basis/page_s2".to_string(),
                session()
            ),
            (
                "POST /api/pages/page_s1/basis/page_s2/confirm".to_string(),
                session()
            ),
            (
                "DELETE /api/pages/page_s1/basis/page_s2".to_string(),
                session()
            ),
            ("POST /api/spaces/Work/wiki/docs".to_string(), session()),
        ]
    );
}

/// A session the AI tool's own environment names goes with every request the
/// stdio server sends: the health handshake, the announcement and the tools
/// that stamp nothing.
#[tokio::test]
async fn the_environment_session_goes_with_every_request() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let mock = MockServer::start().await;
    mount_daemon(&mock).await;
    let home = tempfile::tempdir().unwrap();
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_wenlan-mcp"))
        .args(["--origin-url", &mock.uri()])
        .env("HOME", home.path())
        .env("WENLAN_DATA_DIR", home.path())
        .env("WENLAN_NO_AUTOSTART", "1")
        .env("WENLAN_SESSION", "codex:abc-123")
        .env_remove("CODEX_THREAD_ID")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut answers = BufReader::new(child.stdout.take().unwrap()).lines();
    for message in [
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-03-26", "capabilities": {},
            "clientInfo": {"name": "wenlan-cli", "version": "1"}}}),
        serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "create_entity",
            "arguments": {"name": "Gamma", "entity_type": "concept"}}}),
    ] {
        stdin
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
    }
    loop {
        let line = tokio::time::timeout(std::time::Duration::from_secs(60), answers.next_line())
            .await
            .unwrap()
            .unwrap()
            .expect("the server answers the call");
        if serde_json::from_str::<serde_json::Value>(&line).unwrap()["id"] == 2 {
            break;
        }
    }

    let requests = mock.received_requests().await.unwrap();
    let paths: Vec<_> = requests.iter().map(|r| r.url.path()).collect();
    assert!(paths.contains(&"/api/health"), "{paths:?}");
    assert!(paths.contains(&"/api/memory/entities"), "{paths:?}");
    for request in &requests {
        assert_eq!(
            session_header(request).as_deref(),
            Some("codex:abc-123"),
            "{}",
            request.url.path()
        );
    }
}

/// The connector as Codex starts it: over stdio, with no `CODEX_THREAD_ID`.
struct Codex {
    _child: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    answers: tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
}

impl Codex {
    fn start(mock: &MockServer, home: &std::path::Path) -> Self {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_wenlan-mcp"))
            .args(["--origin-url", &mock.uri()])
            .env("HOME", home)
            .env("WENLAN_DATA_DIR", home)
            .env("WENLAN_NO_AUTOSTART", "1")
            .env_remove("WENLAN_SESSION")
            .env_remove("CODEX_THREAD_ID")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        Self {
            stdin: child.stdin.take().unwrap(),
            answers: BufReader::new(child.stdout.take().unwrap()).lines(),
            _child: child,
        }
    }

    async fn tell(&mut self, message: serde_json::Value) {
        use tokio::io::AsyncWriteExt;
        let line = format!("{message}\n");
        self.stdin.write_all(line.as_bytes()).await.unwrap();
    }

    async fn ask(&mut self, message: serde_json::Value) -> serde_json::Value {
        self.tell(message).await;
        let wait = std::time::Duration::from_secs(60);
        let answer = tokio::time::timeout(wait, self.answers.next_line()).await;
        serde_json::from_str(&answer.unwrap().unwrap().expect("an answer")).unwrap()
    }

    async fn initialize(&mut self) -> serde_json::Value {
        self.ask(
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-03-26", "capabilities": {},
            "clientInfo": {"name": "codex-mcp-client", "version": "1"}}}),
        )
        .await
    }
}

/// On 2026-12-30 nothing a real Codex chat saved named its conversation, so
/// Wenlan could not see that the person had typed the decision.
#[tokio::test]
async fn ux_ask_7_codex_names_its_conversation_in_each_call() {
    let mock = MockServer::start().await;
    mount_daemon(&mock).await;
    let home = tempfile::tempdir().unwrap();
    let mut codex = Codex::start(&mock, home.path());
    codex.initialize().await;
    codex
        .tell(serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .await;
    for (id, thread) in [(2, "019a-one"), (3, "019a-two")] {
        let call = serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
            "name": "capture", "arguments": {"content": "The launch is in April."},
            "_meta": {"threadId": thread, "x-codex-turn-metadata": {"thread_id": thread}}}});
        let answer = codex.ask(call).await;
        assert!(answer["result"].is_object(), "{answer}");
        assert_ne!(answer["result"]["isError"], true, "{answer}");
    }
    let saved: Vec<_> = sent(&mock)
        .await
        .iter()
        .filter(|request| request.url.path() == "/api/memory/store")
        .filter_map(session_header)
        .collect();
    assert_eq!(saved, ["codex:019a-one", "codex:019a-two"]);
}

/// A client with no configured name says who it is at `initialize`, so the
/// startup rules are asked for only then, under that name.
#[tokio::test]
async fn startup_rules_wait_until_the_client_says_who_it_is() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/skills/rules"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "space_id": "", "space_name": "",
            "lines": [{"id": "preference:mem_pnpm", "kind": "rule",
                "text": "Use pnpm, not npm.", "source_page_id": "",
                "source_page_title": "", "source_revision": 0,
                "source_revision_at": 0, "source_quote": "",
                "person_edited": false, "general": true}]
        })))
        .mount(&mock)
        .await;
    let home = tempfile::tempdir().unwrap();
    let mut codex = Codex::start(&mock, home.path());
    let answer = codex.initialize().await;
    let instructions = answer["result"]["instructions"].as_str().unwrap();
    assert!(
        instructions.contains("Use pnpm, not npm."),
        "{instructions}"
    );

    let requests = mock.received_requests().await.unwrap();
    let asked: Vec<_> = requests
        .iter()
        .filter(|r| r.url.path() == "/api/skills/rules")
        .map(|r| r.headers.get("x-agent-name").unwrap().to_str().unwrap())
        .collect();
    assert_eq!(asked, ["codex-mcp-client"]);
}
