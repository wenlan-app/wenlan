// SPDX-License-Identifier: Apache-2.0
use std::sync::Once;
use std::time::Duration;

use rmcp::transport::async_rw::AsyncRwTransport;
use rmcp::{ServerHandler, ServiceExt};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::client::{AgentIdentity, WenlanClient};
use crate::tools::{ToolProfile, TransportMode, WenlanMcpServer};
use crate::updated::{
    UpdatedCard, UpdatedKind, UpdatedToolState, MCP_APP_EXTENSION_KEY, MCP_APP_MIME_TYPE,
    UPDATED_CARD_HTML, UPDATED_CARD_NAME, UPDATED_CARD_TOOL_NAMES, UPDATED_CARD_URI,
};

static NO_AUTOSTART: Once = Once::new();

pub(crate) fn disable_autostart() {
    NO_AUTOSTART.call_once(|| {
        std::env::set_var("WENLAN_NO_AUTOSTART", "1");
    });
}

pub(crate) struct McpTestClient {
    reader: BufReader<ReadHalf<DuplexStream>>,
    writer: WriteHalf<DuplexStream>,
    next_id: u64,
}

impl McpTestClient {
    pub(crate) async fn connect(
        server: WenlanMcpServer,
        client_info: Value,
    ) -> (Self, Value, tokio::task::JoinHandle<()>) {
        Self::connect_with(server, client_info, json!({})).await
    }

    /// Connect as a client that advertises `capabilities`.
    pub(crate) async fn connect_with(
        server: WenlanMcpServer,
        client_info: Value,
        capabilities: Value,
    ) -> (Self, Value, tokio::task::JoinHandle<()>) {
        let (client_io, server_io) = tokio::io::duplex(1024 * 1024);
        let (c_read, c_write) = tokio::io::split(client_io);
        let (s_read, s_write) = tokio::io::split(server_io);
        let task = tokio::spawn(async move {
            let service = server
                .serve(AsyncRwTransport::new_server(s_read, s_write))
                .await
                .unwrap();
            let _ = service.waiting().await;
        });
        let mut client = Self {
            reader: BufReader::new(c_read),
            writer: c_write,
            next_id: 1,
        };
        let init_reply = client
            .request(
                "initialize",
                json!({
                    "protocolVersion": "2025-11-25",
                    "capabilities": capabilities,
                    "clientInfo": client_info,
                }),
            )
            .await;
        client.notify("notifications/initialized").await;
        (client, init_reply, task)
    }

    async fn send(&mut self, value: Value) {
        let line = format!("{value}\n");
        self.writer.write_all(line.as_bytes()).await.unwrap();
        self.writer.flush().await.unwrap();
    }

    async fn notify(&mut self, method_name: &str) {
        self.send(json!({
            "jsonrpc": "2.0",
            "method": method_name,
        }))
        .await;
    }

    pub(crate) async fn request(&mut self, method_name: &str, params: Value) -> Value {
        self.request_answering(method_name, params, |_| None).await
    }

    /// Send a request, answering any request the server sends back first
    /// (an `elicitation/create`, say) with `answer`'s result. A server
    /// request `answer` returns `None` for is left unanswered.
    pub(crate) async fn request_answering(
        &mut self,
        method_name: &str,
        params: Value,
        mut answer: impl FnMut(&Value) -> Option<Value>,
    ) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method_name,
            "params": params,
        }))
        .await;
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let mut line = String::new();
                assert_ne!(
                    self.reader.read_line(&mut line).await.unwrap(),
                    0,
                    "server closed before replying to {method_name}"
                );
                let msg: Value = serde_json::from_str(&line).unwrap();
                if msg.get("method").is_some() {
                    if let (Some(server_id), Some(result)) = (msg.get("id"), answer(&msg)) {
                        self.send(json!({"jsonrpc": "2.0", "id": server_id, "result": result}))
                            .await;
                    }
                    continue;
                }
                if msg.get("id") == Some(&json!(id)) {
                    return msg;
                }
            }
        })
        .await
        .expect("bounded MCP response wait")
    }

    pub(crate) async fn call_tool(&mut self, name: &str, arguments: Value) -> Value {
        self.request(
            "tools/call",
            json!({
                "name": name,
                "arguments": arguments,
            }),
        )
        .await
    }
}

pub(crate) fn server(uri: String) -> WenlanMcpServer {
    disable_autostart();
    WenlanMcpServer::new(
        WenlanClient::new(uri),
        TransportMode::Stdio,
        "agent".into(),
        None,
    )
}

fn setup_status_body() -> Value {
    json!({
        "enabled": true,
        "adopted": true,
        "can_adopt": false,
        "can_restore": false,
        "in_sync": false,
        "proposals": [],
        "review_tools": {},
        "tools": [
            {
                "id": "claudecode",
                "name": "Claude Code",
                "state": "up_to_date",
                "counts": {"rules": 1, "skills": 0, "commands": 0, "subagents": 0, "mcp": 0}
            },
            {
                "id": "codex",
                "name": "Codex",
                "state": "needs_review",
                "counts": {"rules": 1, "skills": 0, "commands": 0, "subagents": 0, "mcp": 0}
            },
            {
                "id": "cursor",
                "name": "Cursor",
                "state": "not_managed",
                "counts": {"rules": 0, "skills": 0, "commands": 0, "subagents": 0, "mcp": 0}
            }
        ]
    })
}

fn saved_rule_body() -> Value {
    json!({
        "status": "saved",
        "rule_id": "rule0123456789abcdef",
        "space_name": "Clinic",
        "page_id": "page_1",
        "page_title": "Rules I saved — Clinic",
        "saved_from": "Claude Code",
        "message": "Saved. Your AI tools are told this rule from now on."
    })
}

#[tokio::test]
async fn ux_chat_12_connection_advertises_mcp_apps_ui_extension() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    disable_autostart();
    for profile in [
        ToolProfile::Standard,
        ToolProfile::Daily,
        ToolProfile::Plugin,
        ToolProfile::QueryOnly,
        ToolProfile::WebWrite,
    ] {
        let s = WenlanMcpServer::new(
            WenlanClient::new("http://127.0.0.1:1".into()),
            TransportMode::Stdio,
            "agent".into(),
            None,
        )
        .with_tool_profile(profile);
        let caps = serde_json::to_value(s.get_info().capabilities).unwrap();
        assert!(caps["tools"].is_object(), "{profile:?}: {caps}");
        assert!(caps["resources"].is_object(), "{profile:?}: {caps}");
        assert_eq!(
            caps["extensions"][MCP_APP_EXTENSION_KEY]["mimeTypes"],
            json!([MCP_APP_MIME_TYPE]),
            "{profile:?}: {caps}"
        );
    }

    let team_member = WenlanMcpServer::new_with_identity(
        WenlanClient::new("http://127.0.0.1:1".into()),
        TransportMode::Http,
        AgentIdentity::new("remote-mcp".into(), false).for_team_member("member".into()),
        None,
    );
    let team_caps = serde_json::to_value(team_member.get_info().capabilities).unwrap();
    assert!(team_caps["resources"].is_object());
    assert_eq!(
        team_caps["extensions"][MCP_APP_EXTENSION_KEY]["mimeTypes"],
        json!([MCP_APP_MIME_TYPE])
    );

    let (_client, init_reply, task) = McpTestClient::connect(
        server("http://127.0.0.1:1".into()),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;
    assert_eq!(
        init_reply["result"]["capabilities"]["extensions"][MCP_APP_EXTENSION_KEY]["mimeTypes"],
        json!([MCP_APP_MIME_TYPE])
    );
    assert!(init_reply["result"]["capabilities"]["resources"].is_object());
    task.abort();
}

#[tokio::test]
async fn ux_chat_13_serves_updated_card_resource_with_no_network() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let (mut client, _, task) = McpTestClient::connect(
        server("http://127.0.0.1:1".into()),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;

    let list = client.request("resources/list", json!({})).await;
    let resources = list["result"]["resources"].as_array().unwrap();
    assert_eq!(resources.len(), 1);
    assert_eq!(resources[0]["uri"], UPDATED_CARD_URI);
    assert_eq!(resources[0]["name"], UPDATED_CARD_NAME);
    assert_eq!(resources[0]["mimeType"], MCP_APP_MIME_TYPE);

    let read = client
        .request("resources/read", json!({"uri": UPDATED_CARD_URI}))
        .await;
    let contents = read["result"]["contents"].as_array().unwrap();
    assert_eq!(contents.len(), 1);
    assert_eq!(contents[0]["uri"], UPDATED_CARD_URI);
    assert_eq!(contents[0]["mimeType"], MCP_APP_MIME_TYPE);
    let html = contents[0]["text"].as_str().unwrap();
    assert_eq!(html, UPDATED_CARD_HTML);

    for forbidden in [
        "http://",
        "https://",
        "<link",
        "<script src",
        "fetch(",
        "XMLHttpRequest",
        "innerHTML",
        "#5b5bd6",
        "#7b7be8",
        "line-through",
    ] {
        assert!(
            !html.contains(forbidden),
            "HTML must not contain {forbidden}"
        );
    }
    for required in [
        "prefers-color-scheme",
        "--bg: #fff;",
        "--bg: #191c24;",
        "Full text",
        "white-space: pre-wrap",
        "ui/initialize",
        "ui/notifications/initialized",
        "ui/notifications/tool-result",
        "ui/notifications/size-changed",
        "window.openai",
        "textContent",
    ] {
        assert!(html.contains(required), "HTML must contain {required}");
    }

    let missing = client
        .request("resources/read", json!({"uri": "ui://wenlan/missing.html"}))
        .await;
    assert_eq!(missing["error"]["code"], -32002, "{missing}");

    task.abort();
}

#[tokio::test]
async fn ux_chat_14_six_tools_carry_card_link_in_meta() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let (mut client, _, task) = McpTestClient::connect(
        server("http://127.0.0.1:1".into()),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;

    let list = client.request("tools/list", json!({})).await;
    let tools = list["result"]["tools"].as_array().unwrap();
    let expected_meta = json!({
        "ui": {"resourceUri": UPDATED_CARD_URI},
        "openai/outputTemplate": UPDATED_CARD_URI,
    });

    for name in UPDATED_CARD_TOOL_NAMES {
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == *name)
            .unwrap_or_else(|| panic!("tool {name} missing from tools/list"));
        assert_eq!(tool["_meta"], expected_meta, "{name}: {tool}");
    }

    for other_name in ["brief", "recall", "read_page", "list_skills"] {
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == other_name)
            .unwrap_or_else(|| panic!("tool {other_name} missing from tools/list"));
        assert!(tool.get("_meta").is_none(), "{other_name}: {tool}");
    }

    task.abort();
}

#[tokio::test]
async fn ux_chat_15_successful_save_returns_the_card_and_keeps_the_tools_own_output() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/skills/rules"))
        .respond_with(ResponseTemplate::new(200).set_body_json(saved_rule_body()))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/skills/rules/rule0123456789abcdef/remove"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": "removed",
            "id": "rule0123456789abcdef",
            "text": "Ship on Tuesdays",
            "page_id": "page_1",
            "page_title": "Rules I saved — Clinic",
            "message": "Removed.",
            "sent_to": [{"tool": "Claude Code"}]
        })))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/skills/registry/save"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": "proposed",
            "proposal": {
                "id": "card_1",
                "name": "meeting-notes",
                "origin": {"kind": "agent", "agent": "claude-code"},
                "scope": {"kind": "shared"},
                "files": [{"path": "SKILL.md", "text": "body", "cut": false, "marked": 0}]
            }
        })))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/rules/personal/propose"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "plan_1",
            "expires_at": 2_000_000_000,
            "proposer": "claude-code",
            "changes": [
                {
                    "layer": {"kind": "shared"},
                    "before": "Keep unchanged.\nOld shared rule.\n",
                    "after": "Keep unchanged.\nNew shared rule.\n",
                    "diff": "--- shared rules\n+++ shared rules\n@@ -2,1 +2,1 @@\n-Old shared rule.\n+New shared rule.\n",
                    "affected_tools": ["claude-code", "codex"]
                },
                {
                    "layer": {"kind": "tool", "tool": "codex"},
                    "before": "",
                    "after": "Codex rule.",
                    "diff": "+Codex rule.",
                    "affected_tools": ["codex"]
                }
            ],
            "blocked_tools": [],
            "kept_tools": ["claudecode"]
        })))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "page_new",
            "warnings": [],
            "basis": [],
            "code_basis": [],
            "link_targets": []
        })))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/memory/store"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "source_id": "mem_1",
            "chunks_created": 1,
            "memory_type": "fact",
            "entity_id": null,
            "quality": null,
            "warnings": []
        })))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/rules/setup/status"))
        .respond_with(ResponseTemplate::new(200).set_body_json(setup_status_body()))
        // An AI connection cannot read it: the card never asks.
        .expect(0)
        .mount(&mock)
        .await;

    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;

    // 1. add_rule keeps existing fields and adds updated + sent_to (skipping not_managed).
    let added = client
        .call_tool(
            "add_rule",
            json!({
                "text": "Ship on Tuesdays",
                "person_asked": "save rule: ship on Tuesdays"
            }),
        )
        .await;
    let sc = &added["result"]["structuredContent"];
    assert_eq!(sc["rule_id"], "rule0123456789abcdef");
    assert_eq!(sc["space_name"], "Clinic");
    let card: UpdatedCard = serde_json::from_value(sc["updated"].clone()).unwrap();
    assert_eq!(card.count, 1);
    assert_eq!(card.items[0].kind, UpdatedKind::Rule);
    assert_eq!(card.items[0].title, "Ship on Tuesdays");
    assert_eq!(card.items[0].before, None);
    assert_eq!(card.items[0].after.as_deref(), Some("Ship on Tuesdays"));
    assert_eq!(card.items[0].from, "Claude Code chat");
    assert!(card.items[0].sent_to.is_empty());

    // 2. remove_rule names the removed rule without an `after` line.
    let removed = client
        .call_tool(
            "remove_rule",
            json!({
                "rule_id": "rule0123456789abcdef",
                "person_asked": "remove that rule"
            }),
        )
        .await;
    let card: UpdatedCard =
        serde_json::from_value(removed["result"]["_meta"]["wenlan/updated"].clone()).unwrap();
    assert_eq!(card.items[0].kind, UpdatedKind::Rule);
    assert_eq!(card.items[0].title, "Ship on Tuesdays");
    assert_eq!(card.items[0].after, None);
    assert!(!card.items[0].waiting);
    assert_eq!(
        removed["result"]["content"].as_array().unwrap().last().unwrap()["text"].as_str().unwrap(),
        "Wenlan · rule removed\n\"Ship on Tuesdays\" · from Rules I saved — Clinic\n  sent to: ✓ Claude Code"
    );

    // 3. save_skill is a proposal: it waits for the person and reaches no tool yet.
    let skill = client
        .call_tool(
            "save_skill",
            json!({
                "name": "meeting-notes",
                "description": "Turn transcripts into decisions.",
                "body": "Record decisions.",
                "scope": {"kind": "shared"}
            }),
        )
        .await;
    assert_eq!(
        skill["result"]["structuredContent"]["proposal"]["name"],
        "meeting-notes"
    );
    let card: UpdatedCard =
        serde_json::from_value(skill["result"]["_meta"]["wenlan/updated"].clone()).unwrap();
    assert_eq!(card.items[0].kind, UpdatedKind::Skill);
    assert_eq!(card.items[0].title, "meeting-notes");
    assert!(card.items[0].waiting);
    assert!(card.items[0].sent_to.is_empty());
    // The reply gives the Skills page link once, on the receipt's Open line.
    let said = skill["result"]["content"].to_string();
    assert_eq!(said.matches("/#/skills").count(), 1, "{said}");

    // 4. propose_personal_rules produces one Rule item per proposed change,
    // and the receipt counts what it lists.
    let proposed = client
        .call_tool(
            "propose_personal_rules",
            json!({
                "edits": [
                    {"layer": {"kind": "shared"}, "text": "New shared rule."},
                    {"layer": {"kind": "tool", "tool": "codex"}, "text": "Codex rule."}
                ]
            }),
        )
        .await;
    let card: UpdatedCard =
        serde_json::from_value(proposed["result"]["_meta"]["wenlan/updated"].clone()).unwrap();
    assert_eq!(card.count, 2);
    assert_eq!(card.items.len(), 2);
    assert!(
        proposed["result"]["content"]
            .as_array()
            .unwrap()
            .iter()
            .any(|block| block["text"]
                .as_str()
                .is_some_and(|text| text.starts_with("Wenlan · 2 things wait for your OK\n"))),
        "{proposed}"
    );
    assert_eq!(
        card.items[0].before.as_deref(),
        Some("Keep unchanged.\nOld shared rule.\n")
    );
    assert_eq!(
        card.items[0].after.as_deref(),
        Some("Keep unchanged.\nNew shared rule.\n")
    );
    assert_eq!(
        proposed["result"]["_meta"]["wenlan/updated"]["items"][0]["changes"],
        json!(["-Old shared rule.", "+New shared rule."])
    );
    let summary = crate::updated::format_updated_text(&card);
    assert!(!summary.contains("Keep unchanged."));
    assert!(summary.contains("-Old shared rule.\n  +New shared rule."));
    assert_eq!(card.items[1].before, None);
    assert_eq!(card.items[1].after.as_deref(), Some("Codex rule."));
    assert!(card
        .items
        .iter()
        .all(|item| item.waiting && item.sent_to.is_empty()));
    // UX-SKILL-37: the AI reads the text, so the text says which tool the
    // plan leaves alone.
    assert!(
        proposed["result"]["content"]
            .as_array()
            .unwrap()
            .iter()
            .any(|block| block["text"] == "Claude Code keeps its own version and was not changed."),
        "{proposed}"
    );

    // 5. write_page produces a Page item with empty sent_to.
    let page = client
        .call_tool(
            "write_page",
            json!({
                "title": "Release checklist",
                "content": "Ship on Tuesdays."
            }),
        )
        .await;
    let card: UpdatedCard =
        serde_json::from_value(page["result"]["_meta"]["wenlan/updated"].clone()).unwrap();
    assert_eq!(card.items[0].kind, UpdatedKind::Page);
    assert_eq!(card.items[0].title, "Release checklist");
    assert!(!card.items[0].waiting);
    assert!(card.items[0].sent_to.is_empty());
    // A text-only tool gains no structured output: hosts that show the model
    // structured output instead of text would otherwise hide the tool's text.
    assert!(page["result"].get("structuredContent").is_none());
    let blocks = page["result"]["content"].as_array().unwrap();
    assert_eq!(blocks.len(), 2);
    assert!(!blocks[0]["text"].as_str().unwrap().starts_with("Wenlan ·"));

    // 6. capture produces a Memory item truncated to <= 80 chars, empty sent_to.
    let long_line = "a".repeat(100);
    let captured = client
        .call_tool(
            "capture",
            json!({
                "content": format!("{long_line}\nsecond line ignored")
            }),
        )
        .await;
    let card: UpdatedCard =
        serde_json::from_value(captured["result"]["_meta"]["wenlan/updated"].clone()).unwrap();
    assert_eq!(card.items[0].kind, UpdatedKind::Memory);
    assert_eq!(card.items[0].title.chars().count(), 80);
    assert!(card.items[0].title.ends_with('…'));
    assert!(card.items[0].sent_to.is_empty());
    assert!(captured["result"].get("structuredContent").is_none());
    // A tool with structured output of its own carries the card there too.
    assert_eq!(
        removed["result"]["structuredContent"]["updated"],
        removed["result"]["_meta"]["wenlan/updated"]
    );

    task.abort();

    // 7. Failing /api/rules/setup/status leaves sent_to empty and still succeeds;
    //    error results carry no `updated` and no extra text; client names map cleanly.
    for (raw_name, expected_from) in [
        ("codex", "Codex chat"),
        ("codex-mcp-client", "Codex chat"),
        ("openai-mcp", "ChatGPT chat"),
        ("Anthropic/ClaudeAI", "Claude chat"),
        ("cursor", "cursor chat"),
    ] {
        let m = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/skills/rules"))
            .respond_with(ResponseTemplate::new(200).set_body_json(saved_rule_body()))
            .mount(&m)
            .await;

        let (mut c, _, t) =
            McpTestClient::connect(server(m.uri()), json!({"name": raw_name, "version": "1.0"}))
                .await;
        let ok_res = c
            .call_tool(
                "add_rule",
                json!({
                    "text": "Keep PRs small",
                    "person_asked": "save rule"
                }),
            )
            .await;
        assert_eq!(ok_res["result"]["isError"], false);
        let card: UpdatedCard =
            serde_json::from_value(ok_res["result"]["_meta"]["wenlan/updated"].clone()).unwrap();
        assert_eq!(card.items[0].from, expected_from);
        assert!(card.items[0].sent_to.is_empty());
        t.abort();
    }

    let err_mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/skills/rules"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": "rule_save_refused: say which Space"
        })))
        .mount(&err_mock)
        .await;
    let (mut err_client, _, err_task) = McpTestClient::connect(
        server(err_mock.uri()),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;
    let err_res = err_client
        .call_tool(
            "add_rule",
            json!({
                "text": "Keep PRs small",
                "person_asked": "save rule"
            }),
        )
        .await;
    assert_eq!(err_res["result"]["isError"], true);
    assert!(err_res["result"].get("structuredContent").is_none());
    assert!(err_res["result"].get("_meta").is_none());
    let err_blocks = err_res["result"]["content"].as_array().unwrap();
    assert_eq!(err_blocks.len(), 1);
    assert!(!err_blocks[0]["text"].as_str().unwrap().contains("Wenlan ·"));
    err_task.abort();
}

#[tokio::test]
async fn ux_chat_16_updated_plain_text_describes_only_the_change() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/skills/rules"))
        .respond_with(ResponseTemplate::new(200).set_body_json(saved_rule_body()))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/rules/setup/status"))
        .respond_with(ResponseTemplate::new(200).set_body_json(setup_status_body()))
        // An AI connection cannot read it: the card never asks.
        .expect(0)
        .mount(&mock)
        .await;

    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;

    let added = client
        .call_tool(
            "add_rule",
            json!({
                "text": "Ship on Tuesdays",
                "person_asked": "save rule: ship on Tuesdays"
            }),
        )
        .await;
    let blocks = added["result"]["content"].as_array().unwrap();
    assert_eq!(blocks.len(), 2);
    let summary = blocks[1]["text"].as_str().unwrap();
    assert_eq!(
        summary,
        &format!(
            "Wenlan · rule created\n\"Ship on Tuesdays\" · Space: Clinic\n  Open {}/#/page/page_1",
            mock.uri()
        )
    );
    // Tool chips print only when a reply names the tools that got the change.
    let mut item =
        crate::updated::UpdatedItem::new(UpdatedKind::Rule, "Ship on Tuesdays", "Claude Code chat");
    item.action = Some("created".into());
    item.sent_to = vec![
        crate::updated::UpdatedToolTarget {
            tool: "Claude Code".into(),
            state: UpdatedToolState::UpToDate,
        },
        crate::updated::UpdatedToolTarget {
            tool: "Codex".into(),
            state: UpdatedToolState::NeedsReview,
        },
    ];
    assert_eq!(
        crate::updated::format_updated_text(&UpdatedCard::new(vec![item])),
        "Wenlan · rule created\n\"Ship on Tuesdays\"\n  sent to: ✓ Claude Code, ! Codex needs review"
    );
    let lower = summary.to_lowercase();
    for forbidden in [
        "if you only see text",
        "draw",
        "render",
        "widget",
        "rule0123",
    ] {
        assert!(
            !lower.contains(forbidden),
            "summary contained {forbidden}: {summary}"
        );
    }

    task.abort();
}

#[tokio::test]
async fn ux_chat_15_a_change_that_waits_or_changed_nothing_is_not_called_updated() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    let mut waiting_rule = saved_rule_body();
    waiting_rule["status"] = json!("waiting");
    waiting_rule.as_object_mut().unwrap().remove("rule_id");
    Mock::given(method("POST"))
        .and(path("/api/skills/rules"))
        .respond_with(ResponseTemplate::new(200).set_body_json(waiting_rule))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/memory/store"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "source_id": "mem_1",
            "chunks_created": 1,
            "memory_type": "fact",
            "entity_id": null,
            "quality": null,
            "warnings": [],
            "gated": true
        })))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "page_old",
            "write_outcome": "resolved_existing",
            "warnings": [],
            "basis": [],
            "code_basis": [],
            "link_targets": []
        })))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/rules/setup/status"))
        .respond_with(ResponseTemplate::new(200).set_body_json(setup_status_body()))
        // An AI connection cannot read it: the card never asks.
        .expect(0)
        .mount(&mock)
        .await;
    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;

    // A rule on a locked page waits for the person: no tool has it yet.
    let added = client
        .call_tool(
            "add_rule",
            json!({"text": "Ship on Tuesdays", "person_asked": "save rule: ship on Tuesdays"}),
        )
        .await;
    let card: UpdatedCard =
        serde_json::from_value(added["result"]["_meta"]["wenlan/updated"].clone()).unwrap();
    assert!(card.items[0].waiting);
    assert!(card.items[0].sent_to.is_empty());
    let text = added["result"]["content"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        text.starts_with("Wenlan · rule waits for your OK\n"),
        "{text}"
    );
    assert!(
        !text.contains("updated") && !text.contains("sent to"),
        "{text}"
    );

    // A memory staged for review waits too.
    let captured = client
        .call_tool("capture", json!({"content": "We ship on Tuesdays."}))
        .await;
    let card: UpdatedCard =
        serde_json::from_value(captured["result"]["_meta"]["wenlan/updated"].clone()).unwrap();
    assert!(card.items[0].waiting);

    // A page that already existed and was left alone gets no card at all.
    let page = client
        .call_tool(
            "write_page",
            json!({"title": "Release checklist", "content": "Ship on Tuesdays."}),
        )
        .await;
    assert_eq!(page["result"]["isError"], false);
    assert!(page["result"].get("structuredContent").is_none());
    assert!(page["result"].get("_meta").is_none());
    assert_eq!(page["result"]["content"].as_array().unwrap().len(), 1);

    task.abort();
}

#[tokio::test]
async fn ux_chat_15_a_rule_kept_from_ai_tools_or_a_pending_change_is_never_claimed_done() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    let mut silenced_rule = saved_rule_body();
    silenced_rule["not_for_ai_tools"] = json!(true);
    Mock::given(method("POST"))
        .and(path("/api/skills/rules"))
        .respond_with(ResponseTemplate::new(200).set_body_json(silenced_rule))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/skills/rules/rule0123456789abcdef/remove"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": "waiting",
            "id": "rule0123456789abcdef",
            "page_id": "page_1",
            "page_title": "Rules I saved — Clinic",
            "revision_card_id": "card_1",
            "message": "Waits."
        })))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "page_old",
            "attached_to": "page_old",
            "write_outcome": "attached_existing",
            "warnings": [],
            "basis": [],
            "code_basis": [],
            "link_targets": []
        })))
        .mount(&mock)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/pages/page_mine"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "write_outcome": "unchanged",
            "sentence_proposals": ["The clinic opens at 9."]
        })))
        .mount(&mock)
        .await;
    // A new summary on an unchanged body, and an older daemon that names no
    // outcome: neither is reported as a change.
    Mock::given(method("PUT"))
        .and(path("/api/pages/page_summary"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "write_outcome": "unchanged"
        })))
        .mount(&mock)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/pages/page_old_daemon"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/rules/setup/status"))
        .respond_with(ResponseTemplate::new(200).set_body_json(setup_status_body()))
        // An AI connection cannot read it: the card never asks.
        .expect(0)
        .mount(&mock)
        .await;
    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;

    let last_text = |reply: &Value| {
        reply["result"]["content"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["text"]
            .as_str()
            .unwrap()
            .to_string()
    };

    // Saved on a page marked not for AI tools: no tool is said to have it.
    let added = client
        .call_tool(
            "add_rule",
            json!({"text": "Ship on Tuesdays", "person_asked": "save rule: ship on Tuesdays"}),
        )
        .await;
    let card: UpdatedCard =
        serde_json::from_value(added["result"]["_meta"]["wenlan/updated"].clone()).unwrap();
    assert!(card.items[0].not_for_ai_tools);
    assert!(card.items[0].sent_to.is_empty());
    let text = last_text(&added);
    assert!(
        !text.contains("  sent to:") && !text.contains('✓'),
        "{text}"
    );
    assert!(text.contains("not sent to AI tools"), "{text}");

    // A removal from a locked page waits: the rule is still there.
    let removed = client
        .call_tool(
            "remove_rule",
            json!({"rule_id": "rule0123456789abcdef", "person_asked": "remove that rule"}),
        )
        .await;
    let card: UpdatedCard =
        serde_json::from_value(removed["result"]["_meta"]["wenlan/updated"].clone()).unwrap();
    assert!(card.items[0].waiting);
    assert_eq!(card.items[0].title, "a rule from Rules I saved — Clinic");
    assert!(last_text(&removed).starts_with(
        "Wenlan · rule removal waits for your OK\na rule from Rules I saved — Clinic"
    ));
    assert!(!last_text(&removed).contains("Removed"));

    // A write that landed on a page already there may have changed nothing.
    let attached = client
        .call_tool(
            "write_page",
            json!({"title": "Release checklist", "content": "Ship on Tuesdays."}),
        )
        .await;
    assert_eq!(attached["result"]["isError"], false);
    assert!(attached["result"].get("structuredContent").is_none());
    assert!(attached["result"].get("_meta").is_none());

    // A proposal for a sentence the person wrote waits, even with nothing else moved.
    let proposed = client
        .call_tool(
            "write_page",
            json!({
                "page_id": "page_mine",
                "content": "The clinic opens at 9.",
                "expected_version": 3,
                "person_asked": "fix the opening hour"
            }),
        )
        .await;
    let card: UpdatedCard =
        serde_json::from_value(proposed["result"]["_meta"]["wenlan/updated"].clone())
            .unwrap_or_else(|e| panic!("{e}: {proposed}"));
    assert!(card.items[0].waiting);
    assert!(
        last_text(&proposed).starts_with("Wenlan · page waits for your OK\n"),
        "{proposed}"
    );

    for page_id in ["page_summary", "page_old_daemon"] {
        let same = client
            .call_tool(
                "write_page",
                json!({
                    "page_id": page_id,
                    "content": "Same body.",
                    "summary": "A new summary",
                    "expected_version": 2
                }),
            )
            .await;
        assert!(same["result"]["_meta"].is_null(), "{page_id}: {same}");
        assert!(!last_text(&same).contains("Wenlan · "), "{page_id}: {same}");
    }

    task.abort();
}

/// A saved or removed rule names the AI tools it reached, taken from the
/// daemon's own reply to the save; the person-only status is never read.
#[tokio::test]
async fn ux_chat_18_a_saved_or_removed_rule_names_the_tools_it_reached() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    let reached = json!([
        {"tool": "Claude Code"},
        {"tool": "Codex", "needs_review": true}
    ]);
    let mut saved = saved_rule_body();
    saved["sent_to"] = reached.clone();
    Mock::given(method("POST"))
        .and(path("/api/skills/rules"))
        .respond_with(ResponseTemplate::new(200).set_body_json(saved))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/skills/rules/rule0123456789abcdef/remove"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": "removed",
            "id": "rule0123456789abcdef",
            "page_id": "page_1",
            "page_title": "Rules I saved — Clinic",
            "message": "Removed.",
            "sent_to": [{"tool": "Claude Code"}]
        })))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/rules/setup/status"))
        .respond_with(ResponseTemplate::new(200).set_body_json(setup_status_body()))
        .expect(0)
        .mount(&mock)
        .await;

    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;

    let added = client
        .call_tool(
            "add_rule",
            json!({"text": "Ship on Tuesdays", "person_asked": "save rule: ship on Tuesdays"}),
        )
        .await;
    let card: UpdatedCard =
        serde_json::from_value(added["result"]["_meta"]["wenlan/updated"].clone()).unwrap();
    let chips: Vec<(&str, UpdatedToolState)> = card.items[0]
        .sent_to
        .iter()
        .map(|target| (target.tool.as_str(), target.state))
        .collect();
    assert_eq!(
        chips,
        [
            ("Claude Code", UpdatedToolState::UpToDate),
            ("Codex", UpdatedToolState::NeedsReview)
        ]
    );
    let text = added["result"]["content"][1]["text"].as_str().unwrap();
    assert!(
        text.contains("  sent to: ✓ Claude Code, ! Codex needs review"),
        "{text}"
    );

    let removed = client
        .call_tool(
            "remove_rule",
            json!({"rule_id": "rule0123456789abcdef", "person_asked": "remove that rule"}),
        )
        .await;
    let card: UpdatedCard =
        serde_json::from_value(removed["result"]["_meta"]["wenlan/updated"].clone()).unwrap();
    assert_eq!(card.items[0].sent_to.len(), 1);
    assert_eq!(card.items[0].sent_to[0].tool, "Claude Code");

    task.abort();
}

#[tokio::test]
async fn ux_chat_22_only_the_key_on_a_card_opens_that_cards_page() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/pages"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id": "page_1", "write_outcome": "created"})),
        )
        .mount(&mock)
        .await;
    let opened = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen = opened.clone();
    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()).opening_with(std::sync::Arc::new(move |url: &str| {
            seen.lock().unwrap().push(url.to_owned());
            Ok(())
        })),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;

    let list = client.request("tools/list", json!({})).await;
    let tool = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "card_click")
        .unwrap()
        .clone();
    assert_eq!(tool["_meta"]["ui"]["visibility"], json!(["app"]));

    let saved = client
        .call_tool("write_page", json!({"title": "Plan", "content": "Launch."}))
        .await;
    let result = &saved["result"];
    let url = result["_meta"]["wenlan/updated"]["items"][0]["open_url"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(url, format!("{}/#/page/page_1", mock.uri()));
    let key = result["_meta"]["wenlan/card-keys"][&url]
        .as_str()
        .unwrap()
        .to_owned();
    // What the model reads never has the key.
    assert!(!result["content"].to_string().contains(&key), "{result}");
    assert!(result.get("structuredContent").is_none(), "{result}");
    assert!(opened.lock().unwrap().is_empty(), "a card opens nothing");

    for guess in ["", "page_1", url.as_str(), "https://example.com"] {
        let refused = client.call_tool("card_click", json!({"key": guess})).await;
        assert_eq!(refused["result"]["isError"], true, "{refused}");
        // The card reads these words to know nobody said no.
        let words = refused["result"]["content"][0]["text"].as_str().unwrap();
        assert!(UPDATED_CARD_HTML.contains(words), "{words}");
    }
    assert!(opened.lock().unwrap().is_empty());

    let clicked = client.call_tool("card_click", json!({"key": key})).await;
    assert_ne!(clicked["result"]["isError"], true, "{clicked}");
    assert_eq!(*opened.lock().unwrap(), [url]);
    task.abort();
}
