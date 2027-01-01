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
use crate::plan_answer::AI_TOOL_MARKER;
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

/// The app keeps a place for the card whatever the call did, so a call that
/// changed nothing says so there.
fn assert_nothing_to_show(reply: &Value) {
    let card = &reply["result"]["_meta"]["wenlan/updated"];
    assert_eq!(card["headline"], "No change to show", "{reply}");
    assert_eq!(card["items"], json!([]), "{reply}");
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
async fn ux_chat_14_changing_tools_carry_card_link_in_meta() {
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

/// UX-CHAT-16: the receipt describes only the change, never what the host can draw.
fn assert_receipt_is_only_the_change(reply: &Value) {
    // The receipt and anything said after it.
    let receipt = reply["result"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|block| block["text"].as_str())
        .skip_while(|text| !text.starts_with("Wenlan ·"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!receipt.is_empty(), "no receipt: {reply}");
    let lower = receipt.to_lowercase();
    for forbidden in ["if you only see text", "draw", "render", "widget"] {
        assert!(
            !lower.contains(forbidden),
            "receipt contained {forbidden}: {receipt}"
        );
    }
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
    assert_receipt_is_only_the_change(&skill);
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
    assert_receipt_is_only_the_change(&page);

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
    assert_receipt_is_only_the_change(&captured);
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
    assert_nothing_to_show(&err_res);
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

    // A page that already existed and was left alone is not called a change.
    let page = client
        .call_tool(
            "write_page",
            json!({"title": "Release checklist", "content": "Ship on Tuesdays."}),
        )
        .await;
    assert_eq!(page["result"]["isError"], false);
    assert!(page["result"].get("structuredContent").is_none());
    assert_nothing_to_show(&page);
    assert_eq!(page["result"]["content"].as_array().unwrap().len(), 1);

    task.abort();
}

/// A write that found the page and changed nothing is not told as a change, and
/// the update after it still is (UX-CHAT-7).
#[tokio::test]
async fn ux_chat_7_a_page_left_alone_is_not_told_as_updated() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    for (outcome, attached_to) in [
        ("resolved_existing", None),
        ("attached_existing", Some("p")),
    ] {
        Mock::given(method("POST"))
            .and(path("/api/pages"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "page_old",
                "write_outcome": outcome,
                "attached_to": attached_to,
                "warnings": [],
                "basis": [],
                "code_basis": [],
                "link_targets": []
            })))
            .up_to_n_times(1)
            .mount(&mock)
            .await;
    }
    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;
    let page = json!({
        "title": "Shop",
        "content": "Gift cards never expire.",
        "session": "claude-code:abc-123"
    });
    for _ in 0..2 {
        client.call_tool("write_page", page.clone()).await;
    }
    let asked: Vec<serde_json::Value> = mock
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| request.url.path().ends_with("/saved-in"))
        .map(|request| serde_json::from_slice(&request.body).unwrap())
        .collect();
    let told: Vec<_> = asked.iter().map(|body| body["change"].as_str()).collect();
    assert_eq!(told, [None, Some("updated")]);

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
    assert_nothing_to_show(&attached);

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
        assert_nothing_to_show(&same);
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
    Mock::given(method("GET"))
        .and(path("/api/pages/page_1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(page_body(1, json!({"creation_kind":"generated"}))),
        )
        .mount(&mock)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/pages/page_1"))
        .and(wiremock::matchers::query_param("added_version", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status":"archived", "restorable":true, "version":2, "projection_error":"file is locked"})))
        .mount(&mock).await;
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
    let undone = client
        .call_tool("card_undo", json!({"key": undo_key(&saved)}))
        .await;
    assert_eq!(
        said(&undone),
        "Undone.\nwarning: The page's file could not be updated: file is locked",
        "{undone}"
    );
    task.abort();
}

fn page_body(version: i64, changed: Value) -> Value {
    let mut page = json!({
        "id": "page_1", "title": "Budget", "summary": null, "entity_id": null,
        "space": "Clinic", "content": "We launch on March 3.\n\nAnna writes it.",
        "source_memory_ids": [], "version": version, "status": "active",
        "created_at": "2026-12-01T00:00:00Z", "last_compiled": "2026-12-01T00:00:00Z",
        "last_modified": "2026-12-01T00:00:00Z", "sources_updated_count": 0,
        "stale_reason": null, "user_edited": false,
    });
    for (key, value) in changed.as_object().unwrap() {
        page[key] = value.clone();
    }
    json!({ "page": page })
}

/// The page as it stands before the call, then after it.
async fn page_before_and_after(mock: &MockServer, before: Value, after: Value) {
    Mock::given(method("GET"))
        .and(path("/api/pages/page_1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(before))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/pages/page_1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(after))
        .mount(mock)
        .await;
}

async fn claude_code(mock: &MockServer) -> (McpTestClient, tokio::task::JoinHandle<()>) {
    let (client, _, task) = McpTestClient::connect(
        server(mock.uri()),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;
    (client, task)
}

fn card_of(reply: &Value) -> UpdatedCard {
    serde_json::from_value(reply["result"]["_meta"]["wenlan/updated"].clone())
        .unwrap_or_else(|error| panic!("{error}: {reply}"))
}

fn undo_key(reply: &Value) -> String {
    let key = reply["result"]["_meta"]["wenlan/card-undo"]["key"]
        .as_str()
        .unwrap_or_else(|| panic!("no undo: {reply}"))
        .to_owned();
    // What the model reads never has the key.
    assert!(!reply["result"]["content"].to_string().contains(&key));
    key
}

fn said(reply: &Value) -> &str {
    reply["result"]["content"][0]["text"].as_str().unwrap()
}

#[tokio::test]
async fn ux_chat_29_an_updated_page_shows_its_old_and_new_sentences_and_undoes_that_version() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    page_before_and_after(
        &mock,
        page_body(4, json!({})),
        page_body(
            5,
            json!({"content": "We launch on April 14.\n\nAnna writes it."}),
        ),
    )
    .await;
    Mock::given(method("PUT"))
        .and(path("/api/pages/page_1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true, "write_outcome": "wrote", "version": 5,
            "sentence_proposals": ["sp_1"],
            "edits_not_applied": [
                {"sentence_hash": "a", "before": "Mine.", "after": "Ours.", "proposal_id": "sp_1"},
                {"sentence_hash": "b", "before": "Hi.", "after": "Hello."}
            ]
        })))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages/page_1/restore-version"))
        .and(wiremock::matchers::body_json(
            json!({"version": 4, "expected_version": 5}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"restored_from": 4, "write": {"ok": true, "write_outcome": "wrote"}}),
        ))
        .expect(1)
        .mount(&mock)
        .await;
    let (mut client, task) = claude_code(&mock).await;
    let saved = client
        .call_tool(
            "write_page",
            json!({"page_id": "page_1", "content": "We launch on April 14.", "expected_version": 4}),
        )
        .await;
    let item = card_of(&saved).items.remove(0);
    assert_eq!(item.said.as_deref(), Some("Page updated"));
    let text = item.text.unwrap();
    assert_eq!(text.count, 1);
    assert_eq!(text.shown[0].old.as_deref(), Some("We launch on March 3."));
    assert_eq!(text.shown[0].new.as_deref(), Some("We launch on April 14."));
    // Half done is told as half done.
    assert_eq!(
        item.left_out.as_deref(),
        Some("1 change waits for your OK, 1 change to your own words not made")
    );

    // Another chat has other keys, and a guess undoes nothing.
    let key = undo_key(&saved);
    let (mut other, other_task) = claude_code(&mock).await;
    for (chat, guess) in [(&mut other, key.as_str()), (&mut client, "page_1")] {
        let refused = chat.call_tool("card_undo", json!({"key": guess})).await;
        assert_eq!(refused["result"]["isError"], true, "{refused}");
    }
    let undone = client.call_tool("card_undo", json!({"key": key})).await;
    assert_eq!(said(&undone), "Undone.", "{undone}");
    let again = client.call_tool("card_undo", json!({"key": key})).await;
    assert_eq!(again["result"]["isError"], true, "{again}");
    task.abort();
    other_task.abort();
}

#[tokio::test]
async fn ux_chat_29_an_undo_after_a_later_change_touches_nothing_and_says_so() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    page_before_and_after(
        &mock,
        page_body(4, json!({})),
        page_body(5, json!({"title": "Budget 2027"})),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/api/pages/page_1/rename"))
        .and(wiremock::matchers::body_json(
            json!({"title": "Budget 2027", "expected_version": 4}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"id": "page_1", "title": "Budget 2027", "version": 5, "links_pending_review": 2}),
        ))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages/page_1/rename"))
        .and(wiremock::matchers::body_json(
            json!({"title": "Budget", "expected_version": 5}),
        ))
        .respond_with(ResponseTemplate::new(409).set_body_json(json!({"error": "moved on"})))
        .expect(1)
        .mount(&mock)
        .await;
    let (mut client, task) = claude_code(&mock).await;
    let renamed = client
        .call_tool(
            "rename_page",
            json!({"page_id": "page_1", "title": "Budget 2027", "expected_version": 4}),
        )
        .await;
    let card = card_of(&renamed);
    assert_eq!(card.items[0].title, "Budget 2027");
    assert_eq!(card.items[0].said.as_deref(), Some("Renamed from Budget"));
    assert_eq!(
        card.items[0].left_out.as_deref(),
        Some("2 pages that link here wait for your OK")
    );
    let key = undo_key(&renamed);
    let refused = client.call_tool("card_undo", json!({"key": key})).await;
    assert_eq!(refused["result"]["isError"], true);
    assert_eq!(
        said(&refused),
        "“Budget 2027” changed again since, so it stayed."
    );
    task.abort();
}

#[tokio::test]
async fn ux_chat_29_archive_and_forget_are_told_and_undone() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    page_before_and_after(&mock, page_body(4, json!({})), page_body(4, json!({}))).await;
    Mock::given(method("DELETE"))
        .and(path("/api/pages/page_1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"status": "archived", "restorable": true, "version": 5})),
        )
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages/page_1/restore"))
        .and(wiremock::matchers::body_json(
            json!({"expected_version": 5}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "page_1", "title": "Budget", "version": 6, "status": "active",
            "projection_status": "pending", "projection_error": "file is locked"
        })))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/memory/delete/mem_1"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"deleted": true, "restorable": true, "forgotten_version": 3}),
            ),
        )
        .up_to_n_times(1)
        .mount(&mock)
        .await;
    // Forgotten before this call: nothing of this call's to undo.
    Mock::given(method("DELETE"))
        .and(path("/api/memory/delete/mem_1"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"deleted": true, "restorable": true})),
        )
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/memory/restore/mem_1"))
        .and(wiremock::matchers::query_param("forgotten_version", "3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"restored": true})))
        .expect(1)
        .mount(&mock)
        .await;
    let (mut client, task) = claude_code(&mock).await;

    let archived = client
        .call_tool("delete_page", json!({"page_id": "page_1"}))
        .await;
    let card = card_of(&archived);
    assert_eq!(card.items[0].said.as_deref(), Some("Page archived"));
    assert_eq!(card.items[0].open_url, None, "an archived page is no link");
    let undone = client
        .call_tool("card_undo", json!({"key": undo_key(&archived)}))
        .await;
    assert_eq!(
        said(&undone),
        "Undone.\nwarning: The page's file could not be updated: file is locked",
        "{undone}"
    );

    let forgotten = client
        .call_tool("forget", json!({"memory_id": "mem_1"}))
        .await;
    let card = card_of(&forgotten);
    assert_eq!(card.items[0].said.as_deref(), Some("Memory forgotten"));
    let undone = client
        .call_tool("card_undo", json!({"key": undo_key(&forgotten)}))
        .await;
    assert_eq!(said(&undone), "Undone.", "{undone}");

    let again = client
        .call_tool("forget", json!({"memory_id": "mem_1"}))
        .await;
    assert!(again["result"]["_meta"].get("wenlan/card-undo").is_none());
    task.abort();
}

#[tokio::test]
async fn ux_chat_31_a_refused_archive_says_the_true_reason() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    for (page, why) in [
        (json!({"user_edited": true}), "You edited it"),
        (
            json!({"review_required": true, "user_edited": true}),
            "It is locked",
        ),
        (json!({"creation_kind": "original"}), "You brought it in"),
        (json!({"creation_kind": "authored"}), "Only you can"),
    ] {
        let mock = MockServer::start().await;
        page_before_and_after(&mock, page_body(4, page.clone()), page_body(4, page)).await;
        Mock::given(method("DELETE"))
            .and(path("/api/pages/page_1"))
            .respond_with(ResponseTemplate::new(403).set_body_json(
                json!({"code": "page_is_the_persons", "error": "page_is_the_persons: no"}),
            ))
            .mount(&mock)
            .await;
        let (mut client, task) = claude_code(&mock).await;
        let refused = client
            .call_tool("delete_page", json!({"page_id": "page_1"}))
            .await;
        assert_eq!(refused["result"]["isError"], true);
        let card = card_of(&refused);
        assert_eq!(card.items[0].said.as_deref(), Some("Not archived"));
        assert_eq!(card.items[0].not_done.as_deref(), Some(why));
        assert!(refused["result"]["_meta"].get("wenlan/card-undo").is_none());
        task.abort();
    }
}

/// Two chats at once in the Claude app, each with its own server.
#[tokio::test]
async fn ux_chat_30_one_card_tells_all_of_a_message_and_no_other_chat() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    // The page as each of the two writes and the archive left it.
    for (times, version, content) in [
        (1, 4, "We launch on March 3."),
        (1, 5, "We launch on April 14."),
        (9, 5, "We launch on April 14."),
    ] {
        Mock::given(method("GET"))
            .and(path("/api/pages/page_1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(page_body(version, json!({"content": content}))),
            )
            .up_to_n_times(times)
            .mount(&mock)
            .await;
    }
    Mock::given(method("PUT"))
        .and(path("/api/pages/page_1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"ok": true, "write_outcome": "wrote", "version": 5})),
        )
        .mount(&mock)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/pages/page_1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"status": "archived", "restorable": true, "version": 6})),
        )
        .mount(&mock)
        .await;
    // Undo starts with the last change; the first then starts from what that left.
    Mock::given(method("POST"))
        .and(path("/api/pages/page_1/restore"))
        .and(wiremock::matchers::body_json(
            json!({"expected_version": 6}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "page_1", "title": "Budget", "version": 7, "status": "active",
            "projection_status": "synced"
        })))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages/page_1/restore-version"))
        .and(wiremock::matchers::body_json(
            json!({"version": 4, "expected_version": 7}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "restored_from": 4,
            "write": {"ok": true, "write_outcome": "wrote", "version": 8}
        })))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/memory/delete/mem_1"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"deleted": true, "restorable": true, "forgotten_version": 3}),
            ),
        )
        .mount(&mock)
        .await;

    let chat = || async {
        McpTestClient::connect(
            server(mock.uri()).with_entrypoint(Some("claude-desktop")),
            json!({"name": "claude-code", "version": "1.0"}),
        )
        .await
    };
    let (mut client, hello, task) = chat().await;
    let (mut other, _, other_task) = chat().await;
    let instructions = hello["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("call show_changes once"));

    let list = client.request("tools/list", json!({})).await;
    let tools = list["result"]["tools"].as_array().unwrap();
    let with_a_card: Vec<_> = tools
        .iter()
        .filter(|tool| tool["_meta"]["ui"]["resourceUri"].is_string())
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(with_a_card, ["show_changes"]);

    let write =
        json!({"page_id": "page_1", "content": "We launch on April 14.", "expected_version": 4});
    let wrote = client.call_tool("write_page", write).await;
    let archived = client
        .call_tool("delete_page", json!({"page_id": "page_1"}))
        .await;
    for reply in [&wrote, &archived] {
        assert!(reply["result"].get("_meta").is_none(), "{reply}");
        assert!(reply["result"]["content"]
            .to_string()
            .contains("call show_changes once"));
    }
    other
        .call_tool("forget", json!({"memory_id": "mem_1"}))
        .await;

    let shown = client.call_tool("show_changes", json!({})).await;
    let card = card_of(&shown);
    assert_eq!(card.headline.as_deref(), Some("2 changes"));
    let said_of: Vec<_> = card
        .items
        .iter()
        .map(|item| item.said.as_deref().unwrap())
        .collect();
    assert_eq!(said_of, ["Page updated", "Page archived"]);
    let key = undo_key(&shown);
    let undone = client.call_tool("card_undo", json!({"key": key})).await;
    assert_eq!(said(&undone), "Undone.", "{undone}");

    // The next message starts empty; the other chat still has its own.
    let nothing = client.call_tool("show_changes", json!({})).await;
    assert_nothing_to_show(&nothing);
    let theirs = card_of(&other.call_tool("show_changes", json!({})).await);
    assert_eq!(theirs.items.len(), 1);
    assert_eq!(theirs.items[0].said.as_deref(), Some("Memory forgotten"));
    task.abort();
    other_task.abort();
}

/// Steep and `keep_original` write pages too, so the chat's own card tells them.
#[tokio::test]
async fn ux_chat_30_a_page_steep_wrote_or_that_was_kept_is_on_this_chats_card() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    let pages = [
        ("page_1", 5, "Budget", "authored"),
        ("page_2", 1, "Launch", "distilled"),
        ("page_3", 1, "Drawing", "original"),
    ];
    for (id, version, title, made) in pages {
        let page = json!({
            "id": id, "title": title, "creation_kind": made,
            "content": "We launch on April 14.\n\nAnna writes it.",
        });
        Mock::given(method("GET"))
            .and(path(format!("/api/pages/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(page_body(version, page)))
            .mount(&mock)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/api/pages/page_1/revisions"))
        .and(wiremock::matchers::query_param("version", "4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "version": 4, "text": "We launch on March 3.\n\nAnna writes it."
        })))
        .mount(&mock)
        .await;
    for (at, reply) in [
        (
            "/api/steep/commit",
            json!({"page_id": "page_1", "outcome": "written", "version": 5, "changes_waiting": 1}),
        ),
        (
            "/api/steep/new/commit",
            json!({"page_id": "page_2", "outcome": "created", "title": "Launch"}),
        ),
        (
            "/api/originals",
            json!({"page_id": "page_3", "title": "Drawing", "created": true}),
        ),
    ] {
        Mock::given(method("POST"))
            .and(path(at))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply))
            .mount(&mock)
            .await;
    }
    let calls = [
        (
            "steep",
            json!({"action": "commit", "token": "a", "content": "We launch on April 14. [1]"}),
        ),
        (
            "steep",
            json!({"action": "write", "token": "b", "title": "Launch", "content": "x [1]"}),
        ),
        (
            "keep_original",
            json!({"title": "Drawing", "content": "<svg/>", "format": "svg"}),
        ),
    ];
    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()).with_entrypoint(Some("claude-desktop")),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;
    for (tool, call) in &calls {
        let reply = client.call_tool(tool, call.clone()).await;
        let read = reply["result"]["content"].to_string();
        assert!(read.contains("call show_changes once"), "{reply}");
        // Claude Code hands the model only this part where there is one.
        let only = &reply["result"]["structuredContent"];
        assert_eq!(only.is_object(), *tool == "steep", "{reply}");
        assert_eq!(only["show_changes"].is_string(), *tool == "steep");
    }
    // The AI sends a save again, before the card and after it.
    client.call_tool("steep", calls[1].1.clone()).await;
    let shown = client.call_tool("show_changes", json!({})).await;
    let items = card_of(&shown).items;
    let told: Vec<_> = items
        .iter()
        .map(|item| (item.title.as_str(), item.said.as_deref().unwrap()))
        .collect();
    assert_eq!(
        told,
        [
            ("Budget", "Page updated"),
            ("Launch", "Page added"),
            ("Drawing", "Page added")
        ]
    );
    let text = items[0].text.as_ref().unwrap();
    assert_eq!(text.shown[0].old.as_deref(), Some("We launch on March 3."));
    assert_eq!(text.shown[0].new.as_deref(), Some("We launch on April 14."));
    assert_eq!(
        items[0].left_out.as_deref(),
        Some("1 change waits for your OK")
    );
    // The card says which one Undo leaves: a kept page is the person's to remove.
    let offer = &shown["result"]["_meta"]["wenlan/card-undo"];
    assert!(offer["key"].is_string(), "{shown}");
    assert!(offer.to_string().contains("Drawing"), "{offer}");
    assert_eq!(offer["count"], 2, "{offer}");
    assert!(!offer.to_string().contains("Budget"), "{offer}");
    client.call_tool("steep", calls[1].1.clone()).await;
    let again = client.call_tool("show_changes", json!({})).await;
    assert!(!again.to_string().contains("Page added"), "{again}");
    task.abort();

    // Where each call draws its own card, these two still have none.
    let (mut other, other_task) = claude_code(&mock).await;
    for (tool, call) in calls {
        let reply = other.call_tool(tool, call).await;
        assert!(reply["result"].get("_meta").is_none(), "{reply}");
    }
    other_task.abort();
}

/// A page that couldn't be read after the save may be a kept one, whose Undo
/// Wenlan refuses, so the card offers none.
#[tokio::test]
async fn ux_chat_30_a_kept_page_that_could_not_be_read_has_no_undo() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/originals"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"page_id": "page_3", "title": "Drawing", "created": true})),
        )
        .mount(&mock)
        .await;
    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()).with_entrypoint(Some("claude-desktop")),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;
    let kept = json!({"title": "Drawing", "content": "<svg/>", "format": "svg"});
    client.call_tool("keep_original", kept).await;
    let shown = client.call_tool("show_changes", json!({})).await;
    assert_eq!(card_of(&shown).items[0].title, "Drawing");
    let offer = &shown["result"]["_meta"]["wenlan/card-undo"];
    assert_eq!(offer["count"], 0, "{offer}");
    assert!(offer["key"].is_null(), "{offer}");
    task.abort();
}

/// What no card showed yet is one line, with an Undo of its own, and is told
/// only once the card is made.
#[tokio::test]
async fn ux_ask_9_changes_from_outside_the_chat_are_one_line_on_the_next_card() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    page_before_and_after(
        &mock,
        page_body(4, json!({})),
        page_body(5, json!({"content": "We launch on April 14."})),
    )
    .await;
    Mock::given(method("PUT"))
        .and(path("/api/pages/page_1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"ok": true, "write_outcome": "wrote", "version": 5})),
        )
        .mount(&mock)
        .await;
    let own = wenlan_types::undo::undo_code("page", "page_1", 5);
    // No clear answer to the second: the line still shows, rather than never.
    for (told, status) in [
        (json!({"codes": [own]}), 200),
        (
            json!({"until": 90, "codes": ["aaaaaa", "bbbbbb", "cccccc"]}),
            500,
        ),
    ] {
        Mock::given(method("POST"))
            .and(path("/api/changes/told"))
            .and(wiremock::matchers::header(
                AI_TOOL_MARKER.0,
                AI_TOOL_MARKER.1,
            ))
            .and(wiremock::matchers::body_json(told))
            .respond_with(ResponseTemplate::new(status).set_body_json(json!({"until": 90})))
            .expect(1)
            .mount(&mock)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/api/changes/untold"))
        .and(wiremock::matchers::header(AI_TOOL_MARKER.0, AI_TOOL_MARKER.1))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"until": 90, "pages": [
            {"id": "page_2", "title": "Hiring", "by": "codex", "at": 80, "version": 9, "back_to": 7, "codes": ["aaaaaa"]},
            {"id": "page_3", "title": "Pricing", "at": 70, "version": 3, "codes": ["bbbbbb"]},
            {"id": "page_4", "title": "Old plan", "by": "codex", "at": 60, "archived": true, "version": 6, "back_to": 5, "codes": ["cccccc"]}
        ]})))
        .mount(&mock)
        .await;
    // Pressed on that line: only the page it can take back, and not this chat's.
    Mock::given(method("POST"))
        .and(path("/api/pages/page_2/restore-version"))
        .and(wiremock::matchers::body_json(
            json!({"version": 7, "expected_version": 9}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "restored_from": 7,
            "write": {"ok": true, "write_outcome": "wrote", "version": 10}
        })))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages/page_4/restore"))
        .and(wiremock::matchers::body_partial_json(
            json!({"expected_version": 6}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "page_4", "title": "Old plan", "status": "active", "version": 7, "projection_status": "synced"
        })))
        .expect(1)
        .mount(&mock)
        .await;

    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()).with_entrypoint(Some("claude-desktop")),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;
    let write =
        json!({"page_id": "page_1", "content": "We launch on April 14.", "expected_version": 4});
    client.call_tool("write_page", write).await;
    let shown = client.call_tool("show_changes", json!({})).await;
    let card = card_of(&shown);
    assert_eq!(card.items.len(), 1, "{shown}");
    let earlier = card.earlier.unwrap();
    assert_eq!(earlier.line, "Meanwhile: 2 pages updated, 1 archived");
    assert_eq!(earlier.items[0].title, "Hiring");
    let offer = &shown["result"]["_meta"]["wenlan/card-undo-earlier"];
    assert_eq!(
        (&offer["count"], &offer["stay"]),
        (&json!(2), &json!(["Pricing"]))
    );
    let undone = client
        .call_tool("card_undo", json!({"key": offer["key"]}))
        .await;
    assert_eq!(said(&undone), "Undone.", "{undone}");
    task.abort();
}

/// A changed skill is never only counted: its words stand on the card, with an
/// Undo of its own. A third one goes on the line.
#[tokio::test]
async fn ux_ask_5_a_skill_changed_elsewhere_stands_on_the_card_with_its_own_undo() {
    let mock = MockServer::start().await;
    let skill = |name: &str, code: &str| {
        json!({"undo": {"code": code, "saves": 1}, "codes": [code], "line": {
            "id": name, "name": name, "tool": "Claude Code", "tools": ["Codex"], "left_out": [], "at": 80,
            "changes": {"count": 1, "shown": [{"old": "Say 80 words.", "new": "Say 120 words."}]}
        }})
    };
    Mock::given(method("GET"))
        .and(path("/api/changes/untold"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"until": 90, "pages": [], "skills": [
                skill("eli5", "aaaaaa"), skill("fp", "bbbbbb"), skill("polish", "cccccc")
            ]}),
        ))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/changes/told"))
        .and(wiremock::matchers::body_json(
            json!({"until": 90, "codes": ["aaaaaa", "bbbbbb", "cccccc"]}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"until": 90})))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/rules/personal/ai-tool/undo"))
        .and(wiremock::matchers::body_partial_json(
            json!({"code": "bbbbbb"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"undone": true})))
        .expect(1)
        .mount(&mock)
        .await;
    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()).with_entrypoint(Some("claude-desktop")),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;
    let shown = client.call_tool("show_changes", json!({})).await;
    let card = card_of(&shown);
    assert_eq!((card.items.len(), card.headline.as_deref()), (0, None));
    let titles: Vec<_> = card.apart.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, ["eli5", "fp"]);
    assert_eq!(
        card.apart[0].said.as_deref(),
        Some("Skill updated meanwhile")
    );
    assert_eq!(
        card.apart[0].note.as_deref(),
        Some("Now the same in all your tools.")
    );
    assert!(card.apart[0].text.is_some());
    assert_eq!(card.earlier.unwrap().line, "Meanwhile: 1 skill updated");
    let key = &shown["result"]["_meta"]["wenlan/card-undo-apart-1"]["key"];
    let undone = client.call_tool("card_undo", json!({"key": key})).await;
    assert_eq!(
        said(&undone),
        "Undone. Claude Code keeps its own edit.",
        "{undone}"
    );
    task.abort();
}

/// A rule stands on the card with its words; the newest two of rules and
/// skills do, and the rest are on the line.
#[tokio::test]
async fn ux_ask_5_a_rule_changed_elsewhere_stands_on_the_card_with_its_own_undo() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    let rule = |code: &str, kind: &str, at: i64, more: Value| {
        let mut rule = json!({"code": code, "kind": kind, "at": at,
            "text": {"count": 1, "shown": [{"new": "Use pnpm, not npm."}]}});
        let more = more.as_object().unwrap().clone();
        rule.as_object_mut().unwrap().extend(more);
        rule
    };
    Mock::given(method("GET"))
        .and(path("/api/changes/untold"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "until": 90, "pages": [], "rules": [
                rule("aaaaaa", "shared", 80, json!({"by": "Codex", "tools": ["Claude Code", "Cursor"]})),
                rule("bbbbbb", "changed", 70, json!({"by": "cursor", "layers": [{"kind": "shared"}], "moved_on": true})),
                rule("cccccc", "taken_out", 60, json!({})),
            ]
        })))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/changes/told"))
        .and(wiremock::matchers::body_json(
            json!({"until": 90, "codes": ["aaaaaa", "bbbbbb", "cccccc"]}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"until": 90})))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/rules/personal/ai-tool/undo"))
        .and(wiremock::matchers::body_partial_json(
            json!({"code": "aaaaaa"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"undone": true})))
        .expect(1)
        .mount(&mock)
        .await;
    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()).with_entrypoint(Some("claude-desktop")),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;
    let shown = client.call_tool("show_changes", json!({})).await;
    let card = card_of(&shown);
    let told: Vec<_> = card
        .apart
        .iter()
        .map(|item| (item.title.as_str(), item.said.as_deref().unwrap()))
        .collect();
    assert_eq!(
        told,
        [
            ("Your rules", "Rule added meanwhile"),
            ("Shared rules", "Rule updated meanwhile")
        ]
    );
    assert_eq!(
        card.apart[0].note.as_deref(),
        Some("Added in Codex. Wenlan shared it with Claude Code and Cursor.")
    );
    assert_eq!(card.apart[1].note.as_deref(), Some("Changed by cursor."));
    assert_eq!(card.earlier.unwrap().line, "Meanwhile: 1 rule removed");
    let meta = &shown["result"]["_meta"];
    assert!(meta["wenlan/card-undo-apart-1"]["key"].is_null(), "{shown}");
    let key = &meta["wenlan/card-undo-apart-0"]["key"];
    let undone = client.call_tool("card_undo", json!({"key": key})).await;
    assert!(said(&undone).starts_with("Undone."), "{undone}");
    task.abort();
}

/// This chat tried the same page and was refused: what another tool did to it
/// is still told, and not as this chat's.
#[tokio::test]
async fn ux_ask_9_a_refused_write_does_not_hide_what_another_tool_changed() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    page_before_and_after(&mock, page_body(5, json!({})), page_body(5, json!({}))).await;
    Mock::given(method("PUT"))
        .and(path("/api/pages/page_1"))
        .respond_with(ResponseTemplate::new(409).set_body_json(json!({"error": "moved on"})))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/changes/untold"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"until": 90, "more": true,
            "pages": [{"id": "page_1", "title": "Plan", "by": "codex", "at": 80, "version": 5, "back_to": 4, "codes": ["aaaaaa"]}]
        })))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/changes/told"))
        .and(wiremock::matchers::body_json(
            json!({"until": 90, "codes": ["aaaaaa"]}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"until": 90})))
        .expect(1)
        .mount(&mock)
        .await;
    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()).with_entrypoint(Some("claude-desktop")),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;
    let write =
        json!({"page_id": "page_1", "content": "We launch on April 14.", "expected_version": 4});
    client.call_tool("write_page", write).await;
    let shown = client.call_tool("show_changes", json!({})).await;
    let card = card_of(&shown);
    assert!(card.items[0].not_done.is_some(), "{shown}");
    let earlier = card.earlier.unwrap();
    assert_eq!(earlier.line, "Meanwhile: 1 page updated, and more");
    assert_eq!(earlier.items[0].from, "codex");
    task.abort();
}

/// An edit by somebody else between Wenlan's reads is neither shown nor undone
/// as this change, and an answer that never came is not called "nothing changed".
#[tokio::test]
async fn ux_chat_29_somebody_elses_edit_is_never_shown_or_undone_as_this_change() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    for (before, wrote, after, text, undo) in [
        (4, 5, 5, true, true),
        // Theirs landed after the write: undo still names this write alone,
        // and Wenlan refuses it because the page has moved on.
        (4, 5, 6, false, true),
        // Theirs landed before it: going back to 4 would take theirs too.
        (4, 6, 6, false, false),
    ] {
        let mock = MockServer::start().await;
        page_before_and_after(
            &mock,
            page_body(before, json!({})),
            page_body(after, json!({"content": "We launch on April 14."})),
        )
        .await;
        Mock::given(method("PUT"))
            .and(path("/api/pages/page_1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"ok": true, "write_outcome": "wrote", "version": wrote})),
            )
            .mount(&mock)
            .await;
        let (mut client, task) = claude_code(&mock).await;
        let write = json!({"page_id": "page_1", "content": "We launch on April 14."});
        let saved = client.call_tool("write_page", write).await;
        assert_eq!(card_of(&saved).items[0].text.is_some(), text, "{saved}");
        let offered = saved["result"]["_meta"]["wenlan/card-undo"]["key"].is_string();
        assert_eq!(offered, undo, "{before} {wrote} {after}");
        task.abort();
    }

    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/pages/page_1/rename"))
        .respond_with(ResponseTemplate::new(500).set_body_json(json!({"error": "disk"})))
        .mount(&mock)
        .await;
    let (mut client, task) = claude_code(&mock).await;
    let renamed = client
        .call_tool(
            "rename_page",
            json!({"page_id": "page_1", "title": "Plan", "expected_version": 4}),
        )
        .await;
    let card = card_of(&renamed);
    assert_eq!(card.items[0].said.as_deref(), Some("No clear answer"));
    task.abort();
}

/// Text written on the person's own words goes back as their ask, which their
/// press is; a rule goes back through the route for this AI tool's own changes.
#[tokio::test]
async fn ux_chat_29_undo_of_own_words_and_rules_is_asked_the_way_wenlan_takes_it() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    page_before_and_after(
        &mock,
        page_body(4, json!({})),
        page_body(5, json!({"content": "We launch on April 14."})),
    )
    .await;
    Mock::given(method("PUT"))
        .and(path("/api/pages/page_1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"ok": true, "write_outcome": "wrote", "version": 5})),
        )
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages/page_1/restore-version"))
        .and(wiremock::matchers::body_json(json!({
            "version": 4, "expected_version": 5,
            "person_asked": "Undo, pressed on Wenlan's card"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "restored_from": 4, "write": {"ok": true, "write_outcome": "wrote", "version": 6}
        })))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/rules/personal/propose"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "plan", "expires_at": 1, "applied": true, "undo_code": "he3sjn",
            "changes": [
                {"layer": {"kind": "shared"}, "before": "- A.\n", "after": "- B.\n",
                 "diff": "", "affected_tools": []},
                {"layer": {"kind": "tool", "tool": "claudecode"}, "before": "- C.\n",
                 "after": "- D.\n", "diff": "", "affected_tools": []}
            ],
            "blocked_tools": [], "unmanaged_tools": [], "base_changed": false
        })))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/rules/personal/ai-tool/undo"))
        .and(wiremock::matchers::body_json(
            json!({"kind": "rule_change", "code": "he3sjn"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"undone": true})))
        .expect(1)
        .mount(&mock)
        .await;
    let (mut client, task) = claude_code(&mock).await;
    let write = json!({
        "page_id": "page_1", "content": "We launch on April 14.", "expected_version": 4,
        "person_asked": "make it April 14"
    });
    let edits = json!({"edits": [{"layer": "shared", "text": "- B.\n"}]});
    for (tool, call) in [("write_page", write), ("propose_personal_rules", edits)] {
        let reply = client.call_tool(tool, call).await;
        let key = undo_key(&reply);
        // One rule change that reached two places is undone once.
        let undone = client.call_tool("card_undo", json!({"key": key})).await;
        assert_eq!(said(&undone), "Undone.", "{undone}");
    }
    task.abort();
}

/// A skill the person already has under another name was not updated: nothing
/// is told as a change (UX-SKILL-50).
#[tokio::test]
async fn ux_chat_29_a_skill_they_already_have_is_not_told_as_updated() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    for (held, told) in [("notes", true), ("meeting-notes", false)] {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/skills/registry/save"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": "saved", "name": held, "delivery": null
            })))
            .mount(&mock)
            .await;
        let (mut client, task) = claude_code(&mock).await;
        let saved = client
            .call_tool(
                "save_skill",
                json!({
                    "name": "notes", "description": "Take notes.",
                    "body": "Record decisions.", "scope": {"kind": "shared"}
                }),
            )
            .await;
        let card = &saved["result"]["_meta"]["wenlan/updated"];
        assert_eq!(card["count"], u64::from(told), "{saved}");
        task.abort();
    }
}

/// Undo of a saved memory forgets it only while it reads as saved and the
/// person has not confirmed it since, and is not
/// offered where an older memory took the replaced one's place. A folder that
/// was already there is no change, so nothing can take it away.
#[tokio::test]
async fn ux_chat_29_undo_never_takes_what_was_there_before() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    for (now, confirmed, outcome, forgets) in [
        ("Launch Friday.", false, "created", 1),
        ("Launch Sunday.", false, "created", 0),
        ("Launch Friday.", true, "created", 0),
        ("Launch Friday.", false, "resolved_existing", 0),
    ] {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/memory/store"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "source_id": "mem_1", "chunks_created": 1, "memory_type": "fact",
                "entity_id": null, "quality": null, "warnings": [], "write_outcome": outcome
            })))
            .mount(&mock)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/memory/mem_1/whole"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "memory": {
                    "source_id": "mem_1", "title": "Launch", "content": now, "summary": null,
                    "memory_type": "fact", "source_agent": null, "confidence": null,
                    "confirmed": confirmed, "pinned": false, "supersedes": null, "last_modified": 1,
                    "chunk_count": 1, "enrichment_status": "enriched",
                    "supersede_mode": "archive", "access_count": 0
                },
                "note": null
            })))
            .mount(&mock)
            .await;
        Mock::given(method("DELETE"))
            .and(path("/api/memory/delete/mem_1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"deleted": true, "restorable": true})),
            )
            .expect(forgets)
            .mount(&mock)
            .await;
        let (mut client, task) = claude_code(&mock).await;
        let saved = client
            .call_tool("capture", json!({"content": "Launch Friday."}))
            .await;
        if outcome == "created" {
            let key = undo_key(&saved);
            let undone = client.call_tool("card_undo", json!({"key": key})).await;
            assert_eq!(said(&undone) == "Undone.", forgets == 1, "{undone}");
        } else {
            assert!(saved["result"]["_meta"]["wenlan/card-undo"]["key"].is_null());
        }
        task.abort();
    }

    for existed in [false, true] {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/knowledge/folders"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"path": "Clients", "existed": existed})),
            )
            .mount(&mock)
            .await;
        let (mut client, task) = claude_code(&mock).await;
        let made = client
            .call_tool(
                "create_folder",
                json!({"parent_path": "", "name": "Clients"}),
            )
            .await;
        let undo = &made["result"]["_meta"]["wenlan/card-undo"]["key"];
        assert_eq!(undo.is_string(), !existed, "{made}");
        task.abort();
    }
}

/// A folder renamed there, back and there again in one message goes all the
/// way back, though its first and last renames are the same step.
#[tokio::test]
async fn ux_chat_30_the_same_change_made_twice_is_undone_twice() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    for (was, now) in [("Crew", "Team"), ("Team", "Crew")] {
        Mock::given(method("POST"))
            .and(path("/api/knowledge/folders/rename"))
            .and(wiremock::matchers::body_json(
                json!({"path": was, "name": now}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"path": now})))
            .expect(3)
            .mount(&mock)
            .await;
    }
    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()).with_entrypoint(Some("claude-desktop")),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;
    for (was, now) in [("Team", "Crew"), ("Crew", "Team"), ("Team", "Crew")] {
        client
            .call_tool("rename_folder", json!({"path": was, "name": now}))
            .await;
    }
    let shown = client.call_tool("show_changes", json!({})).await;
    let key = undo_key(&shown);
    let undone = client.call_tool("card_undo", json!({"key": key})).await;
    assert_eq!(said(&undone), "Undone.", "{undone}");
    task.abort();
}

/// An id is one name: it can't carry the query that only the card's Undo sends.
#[tokio::test]
async fn ux_chat_29_a_page_id_never_reaches_the_undo_of_an_added_page() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    let (mut client, task) = claude_code(&mock).await;
    client
        .call_tool("delete_page", json!({"page_id": "page_1?added_version=1"}))
        .await;
    let elsewhere = "../../pages/page_1?added_version=1";
    client
        .call_tool("forget", json!({"memory_id": elsewhere}))
        .await;
    let asked = mock.received_requests().await.unwrap();
    let removals: Vec<_> = asked
        .iter()
        .filter(|request| request.method.as_str() == "DELETE")
        .collect();
    assert_eq!(removals.len(), 2);
    for removal in &removals {
        assert_eq!(removal.url.query(), None, "{}", removal.url);
    }
    assert!(removals[1].url.path().starts_with("/api/memory/delete/"));
    task.abort();
}

/// Three changes to one page go back in turn, each from where the last left it.
#[tokio::test]
async fn ux_chat_29_a_card_undoes_three_changes_to_one_page() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    // The page as it stands, whoever reads it and however often.
    let now = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(1));
    let standing = now.clone();
    Mock::given(method("GET"))
        .and(path("/api/pages/page_1"))
        .respond_with(move |_: &wiremock::Request| {
            let version = standing.load(std::sync::atomic::Ordering::SeqCst);
            let changed = match version {
                1 => json!({}),
                2 => json!({"content": "We launch on April 14."}),
                _ => json!({"content": "We launch on April 14.", "title": "Plan"}),
            };
            ResponseTemplate::new(200).set_body_json(page_body(version, changed))
        })
        .mount(&mock)
        .await;
    let renamed = |title: &str, version: i64| {
        ResponseTemplate::new(200)
            .set_body_json(json!({"id": "page_1", "title": title, "version": version}))
    };
    let moved = |space: &str, version: i64| {
        ResponseTemplate::new(200).set_body_json(json!({
            "page_id": "page_1", "space": space, "version": version,
            "projection_status": "synced"
        }))
    };
    let wrote = json!({"ok": true, "write_outcome": "wrote", "version": 2});
    for (verb, at, body, reply) in [
        (
            "PUT",
            "",
            None,
            ResponseTemplate::new(200).set_body_json(wrote),
        ),
        (
            "POST",
            "/rename",
            Some(json!({"title": "Plan", "expected_version": 2})),
            renamed("Plan", 3),
        ),
        (
            "POST",
            "/space",
            Some(json!({"space": "Work", "expected_version": 3})),
            moved("Work", 4),
        ),
        (
            "POST",
            "/space",
            Some(json!({"space": "Clinic", "expected_version": 4})),
            moved("Clinic", 5),
        ),
        (
            "POST",
            "/rename",
            Some(json!({"title": "Budget", "expected_version": 5})),
            renamed("Budget", 6),
        ),
        (
            "POST",
            "/restore-version",
            Some(json!({"version": 1, "expected_version": 6})),
            ResponseTemplate::new(200).set_body_json(json!({
                "restored_from": 1, "write": {"ok": true, "write_outcome": "wrote", "version": 7}
            })),
        ),
    ] {
        let mut mounted = Mock::given(method(verb)).and(path(format!("/api/pages/page_1{at}")));
        if let Some(body) = body {
            mounted = mounted.and(wiremock::matchers::body_json(body));
        }
        let now = now.clone();
        mounted
            .respond_with(move |_: &wiremock::Request| {
                now.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                reply.clone()
            })
            .expect(1)
            .mount(&mock)
            .await;
    }
    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()).with_entrypoint(Some("claude-desktop")),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;
    for (tool, arguments) in [
        (
            "write_page",
            json!({"page_id": "page_1", "content": "We launch on April 14."}),
        ),
        (
            "rename_page",
            json!({"page_id": "page_1", "title": "Plan", "expected_version": 2}),
        ),
        (
            "set_page_space",
            json!({"page_id": "page_1", "space": "Work", "expected_version": 3}),
        ),
    ] {
        let reply = client.call_tool(tool, arguments).await;
        assert_ne!(reply["result"]["isError"], true, "{reply}");
    }
    let shown = client.call_tool("show_changes", json!({})).await;
    assert_eq!(
        shown["result"]["_meta"]["wenlan/card-undo"]["count"], 3,
        "{shown}"
    );
    let key = undo_key(&shown);
    let undone = client.call_tool("card_undo", json!({"key": key})).await;
    assert_eq!(said(&undone), "Undone.", "{undone}");
    task.abort();
}

/// Nothing that did not happen is told as done, even when Wenlan's words about
/// the page never came.
#[tokio::test]
async fn ux_chat_31_what_did_not_happen_is_never_told_as_done() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    let refused = json!({"error": "page_is_the_persons: this page is theirs",
        "code": "page_is_the_persons"});
    let half = json!({"error": "“Old” is still there. Pages already archived stay in Archived pages.",
        "code": "folder_busy"});
    let same = json!({"restored_from": 2, "write": {"ok": true, "write_outcome": "unchanged"}});
    for (verb, at, status, body) in [
        ("DELETE", "/api/pages/page_1", 403, refused),
        ("POST", "/api/knowledge/folders/delete", 409, half),
        ("POST", "/api/pages/page_1/restore-version", 200, same),
        ("POST", "/api/pages", 500, json!({"error": "disk"})),
    ] {
        Mock::given(method(verb))
            .and(path(at))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(&mock)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/api/knowledge/folders/rename"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"path":"guides"})))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages/page_1/move"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"storage_path":"guides/notes.md"})),
        )
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages/page_1/rename"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id":"page_1", "title":"Budget", "version":4})),
        )
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages/page_1/space"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page_id":"page_1", "space":"work", "version":4,
            "unreadable_source_positions":[], "projection_status":"pending"
        })))
        .mount(&mock)
        .await;
    let (mut client, task) = claude_code(&mock).await;
    for (tool, arguments, why) in [
        (
            "delete_page",
            json!({"page_id": "page_1"}),
            Some("Only you can"),
        ),
        (
            "delete_folder",
            json!({"path": "Old", "archive_pages": true}),
            Some("The folder is still there, some of its pages may be archived"),
        ),
        (
            "write_page",
            json!({"title": "Plan", "content": "We launch."}),
            Some("It may or may not have happened"),
        ),
        (
            "restore_page_version",
            json!({"page_id": "page_1", "version": 2, "expected_version": 3}),
            None,
        ),
    ] {
        let reply = client.call_tool(tool, arguments).await;
        let card = card_of(&reply);
        let told = card.items.first().and_then(|item| item.not_done.as_deref());
        assert_eq!(told, why, "{tool}: {reply}");
        assert_eq!(card.items.len(), usize::from(why.is_some()), "{tool}");
    }
    for (tool, args) in [
        ("rename_folder", json!({"path":"guides", "name":"guides"})),
        (
            "move_page",
            json!({"page_id":"page_1", "expected_storage_path":"guides/notes.md", "folder_path":"guides", "operation_id":"op"}),
        ),
        (
            "rename_page",
            json!({"page_id":"page_1", "title":"Budget", "expected_version":4}),
        ),
        (
            "set_page_space",
            json!({"page_id":"page_1", "space":"work", "expected_version":4}),
        ),
    ] {
        let reply = client.call_tool(tool, args).await;
        assert_eq!(reply["result"]["isError"], false, "{tool}: {reply}");
        if tool == "set_page_space" {
            assert_eq!(
                said(&reply),
                "The page is already in that Space. Nothing changed. The page's Markdown file has not caught up yet."
            );
        }
        assert_eq!(
            reply["result"]["_meta"]["wenlan/updated"]["items"],
            json!([]),
            "{tool}: {reply}"
        );
    }
    task.abort();
}

/// A page put in a folder goes back to the one it came from, and what the card
/// cannot take back it names.
#[tokio::test]
async fn ux_chat_29_a_folder_move_is_undone_and_a_saved_source_says_it_has_no_undo() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/pages/page_1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page_body(4, json!({}))))
        .mount(&mock)
        .await;
    for (from, to, now) in [
        ("Money/budget.md", "Old", "Old/budget.md"),
        ("Old/budget.md", "Money", "Money/budget.md"),
    ] {
        Mock::given(method("POST"))
            .and(path("/api/pages/page_1/move"))
            .and(wiremock::matchers::body_partial_json(
                json!({"expected_storage_path": from, "folder_path": to}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"storage_path": now})))
            .expect(1)
            .mount(&mock)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/api/ingest/webpage"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"chunks_created": 1, "document_id": "doc_1"})),
        )
        .mount(&mock)
        .await;
    let (mut client, _, task) = McpTestClient::connect(
        server(mock.uri()).with_entrypoint(Some("claude-desktop")),
        json!({"name": "claude-code", "version": "1.0"}),
    )
    .await;
    client
        .call_tool(
            "move_page",
            json!({"page_id": "page_1", "expected_storage_path": "Money/budget.md",
                   "folder_path": "Old", "operation_id": "op_1"}),
        )
        .await;
    client
        .call_tool(
            "save_source",
            json!({"url": "https://example.com/a", "title": "Press note", "content": "We moved."}),
        )
        .await;
    let shown = client.call_tool("show_changes", json!({})).await;
    let told: Vec<_> = card_of(&shown)
        .items
        .into_iter()
        .map(|item| (item.title, item.said.unwrap()))
        .collect();
    let line = |title: &str, said: &str| (title.to_owned(), said.to_owned());
    assert_eq!(
        told,
        [
            line("Budget", "Moved to Old"),
            line("Press note", "Source saved")
        ]
    );
    let offer = &shown["result"]["_meta"]["wenlan/card-undo"];
    assert_eq!(offer["stay"], json!(["Press note"]), "{offer}");
    let key = undo_key(&shown);
    let undone = client.call_tool("card_undo", json!({"key": key})).await;
    assert_eq!(said(&undone), "Undone.", "{undone}");
    task.abort();
}
