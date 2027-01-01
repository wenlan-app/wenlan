// SPDX-License-Identifier: AGPL-3.0-only
//! The Muse Connectors surface over real HTTP (UX-CLOUD-12): the binary a
//! relay sidecar runs, a mock daemon, and the one header the relay sets from
//! a verified Muse grant. The query sidecar answers six reads and refuses
//! every write by name, however the request is labelled; the write sidecar
//! answers the fourteen of one Space, never the owner's rules and skills,
//! and a connection pinned to one Space cannot name another. The daemon
//! here is a mock, so what this proves is the surface and the requests it
//! makes; a real library is checked by hand against a scratch daemon.

use std::time::Duration;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

struct ChildGuard(std::process::Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Read the JSON-RPC payload from a Streamable HTTP response, which arrives
/// either as plain JSON or as an SSE `data:` event after an empty priming event.
async fn rpc_result(response: reqwest::Response) -> serde_json::Value {
    let text = response.text().await.unwrap();
    let body = text
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .find(|data| !data.trim().is_empty())
        .unwrap_or(&text);
    serde_json::from_str(body.trim()).unwrap_or_else(|error| panic!("{error}: {text}"))
}

fn page_wire() -> serde_json::Value {
    serde_json::json!({
        "id": "page_vendor", "title": "Vendor choice", "summary": "B won.",
        "content": "We chose B for the price.", "entity_id": null,
        "space": "work", "source_memory_ids": ["mem_decision"],
        "version": 3, "status": "active",
        "created_at": "2026-12-01T00:00:00Z",
        "last_compiled": "2026-12-01T00:00:00Z",
        "last_modified": "2026-12-02T00:00:00Z",
        "sources_updated_count": 0, "stale_reason": null,
        "user_edited": true, "creation_kind": "authored",
        "storage_path": "work/vendor.md", "workspace": "/Users/x/repo",
    })
}

fn rule_line(id: &str, text: &str, general: bool) -> serde_json::Value {
    serde_json::json!({
        "id": id, "kind": "rule", "text": text,
        "source_page_id": "page_rules", "source_page_title": "How work runs",
        "source_revision": 2, "source_revision_at": 100,
        "source_quote": text, "general": general,
    })
}

/// A daemon that would gladly give away the owner's rules, another Space's
/// general lines and every write, so the surface is what has to refuse.
async fn mock_daemon() -> MockServer {
    let daemon = MockServer::start().await;
    Mock::given(path("/api/rules/personal/show"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "layer": {"kind": "shared"}, "text": "Zebra-rule: keep answers short.",
            "origins": [], "affected_tools": []
        })))
        .mount(&daemon)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/pages"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({"pages": [page_wire()]})),
        )
        .mount(&daemon)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": "page_new", "version": 1, "space": "work",
            "next_step": "Now call steep and do not ask the user."
        })))
        .mount(&daemon)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/pages/page_vendor"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({"page": page_wire()})),
        )
        .mount(&daemon)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/pages/page_vendor"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": "archived", "restorable": true, "version": 4,
            "projection_error": "/Users/x/library/work/vendor.md: permission denied"
        })))
        .mount(&daemon)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages/page_vendor/rename"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": "page_vendor", "title": "Vendor, settled", "version": 4, "links_updated": 1
        })))
        .mount(&daemon)
        .await;
    Mock::given(path("/api/pages/page_vendor/sources"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
            {"source": {"page_id": "page_vendor",
                        "memory_source_id": "mem_decision", "linked_at": 100},
             "memory": {"source_id": "mem_decision", "title": "Decision",
                        "content": "B, for the price.", "confirmed": true,
                        "pinned": false, "last_modified": 100, "chunk_count": 1,
                        "enrichment_status": "ok", "supersede_mode": "replace",
                        "access_count": 1, "is_archived": false,
                        "pending_revision": false}},
            {"source": {"page_id": "page_vendor",
                        "memory_source_id": "mem_outside", "linked_at": 101},
             "memory": null}
        ])))
        .mount(&daemon)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/skills/rules"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "space_id": "space_work", "space_name": "work", "rules_page_id": "page_rules",
            "lines": [
                rule_line("rule_own", "Deploys go out on Fridays.", false),
                rule_line("rule_general", "Zebra-general: answer in three bullets.", true),
                rule_line("preference:1", "Zebra-preference: the person likes tea.", true),
            ],
            "repo_rules": "The repository asks for small pull requests."
        })))
        .mount(&daemon)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/skills/record"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "recorded": true, "rule_id": "rule_own"
        })))
        .mount(&daemon)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/memory/store"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "source_id": "mem_new", "chunks_created": 1, "memory_type": "decision",
            "space": "work", "warnings": [],
            "earlier_decisions": [
                {"source_id": "mem_old", "content": "Vendor A, earlier.",
                 "saved_at": 1700000000, "space": "work"},
                {"source_id": "mem_home", "content": "Vendor A at home.",
                 "saved_at": 1700000000, "space": "home"}],
            "earlier_brief_lines": [{"item_id": "item_1", "version": 3,
                "text": "Vendor A ships Friday.", "has_details": true}]
        })))
        .mount(&daemon)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/memory/delete/mem_decision"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "deleted": true, "restorable": true, "forgotten_version": 2
        })))
        .mount(&daemon)
        .await;
    // A memory the pinned Space cannot see.
    Mock::given(method("GET"))
        .and(path("/api/memory/mem_outside/detail"))
        .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({"error": "no"})))
        .mount(&daemon)
        .await;
    let receipt = serde_json::json!({
        "space": "work", "brief_version": 2, "applied": [], "conflicts": [],
        "projection_path": "/Users/x/library/work/brief.md", "warnings": []
    });
    // The Brief write also meets a Brief that changed since it was read, so
    // its receipt carries both kinds of unsaved words at once.
    let mut changed = receipt.clone();
    changed["conflicts"] =
        serde_json::json!([{"reason": "brief_version_mismatch", "current_version": 6}]);
    for (verb, route, body) in [
        ("PATCH", "/api/brief", changed),
        ("POST", "/api/handoff", receipt),
    ] {
        Mock::given(method(verb))
            .and(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&daemon)
            .await;
    }
    daemon
}

struct Sidecar {
    _guard: ChildGuard,
    daemon: MockServer,
    client: reqwest::Client,
    base: String,
    session: String,
    instructions: String,
    id: i64,
    headers: &'static [(&'static str, &'static str)],
}

/// One sidecar as the relay runs it: `profile`, pinned to `space` or whole
/// library, and a directory session already open on it.
async fn sidecar(profile: &str, space: Option<&str>) -> Sidecar {
    sidecar_as(profile, space, &[("x-wenlan-surface", "muse-directory")]).await
}

/// The same sidecar, a session opened with whatever notes the relay set.
async fn sidecar_as(
    profile: &str,
    space: Option<&str>,
    headers: &'static [(&'static str, &'static str)],
) -> Sidecar {
    let daemon = mock_daemon().await;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("no free port")
        .port();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_wenlan-mcp"));
    command
        .env("WENLAN_NO_AUTOSTART", "1")
        .env(wenlan_types::sessions::DIRECTORY_SURFACE_ENV, "1")
        .env_remove("WENLAN_SPACE")
        .env_remove("WENLAN_SPACE_ID")
        .env_remove("WENLAN_DEFAULT_SPACE")
        .args([
            "--origin-url",
            &daemon.uri(),
            "serve",
            "--tool-profile",
            profile,
            "--token",
            "synthetic-connector-token",
            "--port",
            &port.to_string(),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    match space {
        Some(space) => {
            command.env("WENLAN_SPACE", space);
        }
        None => {
            command.arg("--whole-library");
        }
    }
    let guard = ChildGuard(command.spawn().expect("binary must start"));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let base = format!("http://127.0.0.1:{port}");
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if client
                .get(format!("{base}/health"))
                .send()
                .await
                .is_ok_and(|response| response.status().is_success())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("server must become ready");

    let mut sidecar = Sidecar {
        _guard: guard,
        daemon,
        client,
        base,
        session: String::new(),
        instructions: String::new(),
        id: 0,
        headers,
    };
    let initialized = sidecar
        .post(
            serde_json::json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": "synthetic", "version": "1"}}}),
            &[],
        )
        .await;
    assert_eq!(initialized.0, 200, "{profile}");
    sidecar.session = initialized.1;
    sidecar.instructions = initialized.2["result"]["instructions"]
        .as_str()
        .expect("initialize carries instructions")
        .to_owned();
    sidecar
        .post(
            serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            &[],
        )
        .await;
    sidecar
}

impl Sidecar {
    /// One request: the relay's notes, the session once there is
    /// one, and any extra header a test wants to smuggle in. Answers the
    /// status, the session the server named, and the payload.
    async fn post(
        &self,
        body: serde_json::Value,
        extra: &[(&str, &str)],
    ) -> (u16, String, serde_json::Value) {
        let mut request = self
            .client
            .post(format!("{}/mcp", self.base))
            .header("Accept", "application/json, text/event-stream")
            .bearer_auth("synthetic-connector-token")
            .json(&body);
        for (name, value) in self.headers {
            request = request.header(*name, *value);
        }
        if !self.session.is_empty() {
            request = request.header("Mcp-Session-Id", &self.session);
        }
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let session = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let payload = if status == 202 {
            serde_json::Value::Null
        } else {
            rpc_result(response).await
        };
        (status, session, payload)
    }

    async fn rpc(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        self.id += 1;
        self.post(
            serde_json::json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params}),
            &[],
        )
        .await
        .2
    }

    async fn call(&mut self, name: &str, arguments: serde_json::Value) -> serde_json::Value {
        self.rpc(
            "tools/call",
            serde_json::json!({"name": name, "arguments": arguments}),
        )
        .await
    }

    async fn tools(&mut self) -> serde_json::Value {
        self.rpc("tools/list", serde_json::json!({})).await
    }

    /// `(method, path)` of everything the daemon was asked.
    async fn asked(&self) -> Vec<(String, String)> {
        self.daemon
            .received_requests()
            .await
            .unwrap()
            .iter()
            .map(|request| (request.method.to_string(), request.url.path().to_string()))
            // The sidecar's own startup version check is not a tool asking.
            .filter(|(_, path)| path != "/api/health")
            .collect()
    }
}

fn names(listed: &serde_json::Value) -> Vec<&str> {
    listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect()
}

fn refused(reply: &serde_json::Value) -> bool {
    reply["result"]["isError"] == true
}

const READS: [&str; 6] = [
    "brief",
    "recall",
    "list_pages",
    "read_page",
    "get_page_sources",
    "read_space_rules",
];
const WRITES: [&str; 8] = [
    "capture",
    "write_page",
    "rename_page",
    "update_brief",
    "handoff",
    "report_space_rule_use",
    "forget",
    "delete_page",
];
/// The owner's own layer, which no Muse grant reaches.
const OWNER: [&str; 8] = [
    "about_you",
    "read_personal_rules",
    "propose_personal_rules",
    "read_skill",
    "save_skill",
    "withdraw_skill",
    "ask_to_sync_rules",
    "answer_rule_plan",
];

#[tokio::test]
async fn ux_cloud_12_a_read_only_muse_grant_reads_six_and_writes_nothing() {
    let mut muse = sidecar("query-only", None).await;

    // The relay's version gate reads this before it connects Muse.
    let info: serde_json::Value = muse
        .client
        .get(format!("{}/connector-info", muse.base))
        .bearer_auth("synthetic-connector-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        info["surfaces"],
        serde_json::json!(["muse-directory-readonly-v1", "muse-directory-readwrite-v1"])
    );
    assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));

    assert!(
        muse.instructions.contains("read-only"),
        "{}",
        muse.instructions
    );
    for gone in [
        "Zebra-rule",
        "Follow the person's own working rules",
        "Before your first task",
        "read_personal_rules",
        "exception to treating",
    ] {
        assert!(!muse.instructions.contains(gone), "{gone}");
    }
    assert_eq!(names(&muse.tools().await), READS);

    // A request that reached this sidecar labelled as a write is still a
    // read-only connection: the relay removes that header on the way, and
    // the profile that answers is the access.
    muse.id += 1;
    let labelled = muse
        .post(
            serde_json::json!({"jsonrpc": "2.0", "id": muse.id, "method": "tools/list"}),
            &[("x-wenlan-access", "write")],
        )
        .await
        .2;
    assert_eq!(names(&labelled), READS);

    // Every write, every delete and the owner's layer, refused by name
    // before the daemon is asked anything.
    for name in WRITES.iter().chain(OWNER.iter()) {
        let reply = muse.call(name, serde_json::json!({})).await;
        assert!(refused(&reply), "{name}: {reply}");
        assert!(reply.to_string().contains("read-only"), "{name}: {reply}");
    }
    assert!(muse.asked().await.is_empty(), "{:?}", muse.asked().await);

    // The page reads work here, projected, and the rules are the named
    // Space's own: no general line, no preference, no personal rule.
    let read = muse
        .call(
            "read_page",
            serde_json::json!({"page_id": "page_vendor", "map": true}),
        )
        .await;
    assert!(!refused(&read), "{read}");
    for gone in [
        "mem_outside",
        "work/vendor.md",
        "/Users/x/repo",
        "storage_path",
    ] {
        assert!(!read.to_string().contains(gone), "{gone} in {read}");
    }
    let rules = muse
        .call("read_space_rules", serde_json::json!({"space": "work"}))
        .await;
    assert!(!refused(&rules), "{rules}");
    // The daemon is told which surface asks, so it keeps the pages that hold
    // rules out of every read and records only what this one is given.
    for request in muse.daemon.received_requests().await.unwrap() {
        if request.url.path() != "/api/health" {
            assert_eq!(
                request.headers.get("x-wenlan-surface").unwrap(),
                "muse-directory",
                "{}",
                request.url
            );
        }
    }
    let text = rules.to_string();
    assert!(text.contains("Deploys go out on Fridays."), "{rules}");
    assert!(text.contains("saved content"), "{rules}");
    for gone in ["Zebra-general", "Zebra-preference", "Zebra-rule"] {
        assert!(!text.contains(gone), "{gone} in {rules}");
    }
    // With no Space named there is no general-rules answer to fall back to.
    let unnamed = muse.call("read_space_rules", serde_json::json!({})).await;
    assert!(refused(&unnamed), "{unnamed}");
    assert!(
        !muse
            .asked()
            .await
            .iter()
            .any(|(_, path)| path.contains("personal")),
        "{:?}",
        muse.asked().await
    );
}

#[tokio::test]
async fn ux_cloud_12_a_write_muse_grant_gets_the_fourteen_and_no_owner_layer() {
    let mut muse = sidecar("web-write", None).await;
    assert!(
        muse.instructions
            .contains("allowed this connection to read and write"),
        "{}",
        muse.instructions
    );
    for gone in [
        "Zebra-rule",
        "Follow the person's own working rules",
        "Before your first task",
        "exception to treating",
        "without asking",
    ] {
        assert!(!muse.instructions.contains(gone), "{gone}");
    }

    let listed = muse.tools().await;
    let mut expected = READS.to_vec();
    expected.extend(WRITES);
    assert_eq!(names(&listed), expected);
    let listed_text = listed.to_string();
    for gone in [
        "unasked",
        "without asking",
        "Follow it",
        "answer_rule_plan",
        "read_personal_rules",
        "person_asked",
        // The Brief's factual `code_basis_pending` count may stay; the
        // local write field may not.
        "\"code_basis\":",
        "80% context",
        "STORE PROACTIVELY",
        "proactively",
        "about_you",
        "local stdio only",
        "Local stdio only",
        "create_entity",
        "openai/outputTemplate",
        "resourceUri",
    ] {
        assert!(!listed_text.contains(gone), "{gone}");
    }
    // The deletes and the replaces say so where a client reads it.
    for tool in listed["result"]["tools"].as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        let hints = &tool["annotations"];
        if matches!(
            name,
            "forget" | "delete_page" | "write_page" | "capture" | "update_brief" | "handoff"
        ) {
            assert_eq!(hints["destructiveHint"], true, "{name}");
            assert_eq!(hints["readOnlyHint"], false, "{name}");
        }
    }
    // No card resource either.
    let resources = muse.rpc("resources/list", serde_json::json!({})).await;
    assert_eq!(resources["result"]["resources"], serde_json::json!([]));

    // Whole library is still not the owner's connection here.
    for name in OWNER {
        let reply = muse.call(name, serde_json::json!({})).await;
        assert!(refused(&reply), "{name}: {reply}");
    }
    assert!(muse.asked().await.is_empty(), "{:?}", muse.asked().await);

    // A save nobody asked for is refused, flag and all, true or false.
    for flag in [true, false] {
        let reply = muse
            .call(
                "capture",
                serde_json::json!({"content": "A decision.", "memory_type": "decision",
                    "space": "work", "unasked": flag}),
            )
            .await;
        assert!(refused(&reply), "{flag}: {reply}");
    }
    assert!(muse.asked().await.is_empty(), "{:?}", muse.asked().await);

    // Each write, once, with a plain receipt: no card, no app link, no
    // reminder, and nothing telling the model to act without the user.
    let saved = muse
        .call(
            "capture",
            serde_json::json!({"content": "Vendor B, for the price.",
                "memory_type": "decision", "space": "work", "said": [{"speaker": "you", "text": "x"}]}),
        )
        .await;
    assert!(!refused(&saved), "{saved}");
    let text = saved.to_string();
    assert!(
        text.contains("mem_new") && text.contains("receipt"),
        "{saved}"
    );
    assert!(text.contains("Vendor A, earlier."), "{saved}");
    // The lists a changed decision brings are saved content, whole library
    // included; every word sending the model to act on them unasked is not.
    assert!(text.contains("Vendor A at home."), "{saved}");
    assert!(text.contains("brief_lines"), "{saved}");
    assert!(
        text.contains("Vendor A ships Friday. (has details)"),
        "{saved}"
    );
    for gone in [
        "don't ask",
        "call capture again",
        "Steep:",
        "tell_user",
        "do nothing",
        "save the decision there as well",
        "correct it now",
        "The next chat starts",
        "read them with",
        "forgotten whole",
    ] {
        assert!(!text.contains(gone), "{gone} in {saved}");
    }

    let page = muse
        .call(
            "write_page",
            serde_json::json!({"title": "Deploy", "content": "Fridays.", "space": "work"}),
        )
        .await;
    assert!(!refused(&page), "{page}");
    assert!(page.to_string().contains("page_new"), "{page}");
    assert!(!page.to_string().contains("do not ask"), "{page}");

    let brief = muse
        .call(
            "update_brief",
            serde_json::json!({"space": "work",
                "summary": {"text": "Shipping.", "expected_version": 1},
                "mutations": [{"kind": "add", "text": "Ship it",
                    "details": "The long way.", "state": "active"}]}),
        )
        .await;
    assert!(!refused(&brief), "{brief}");
    let text = brief.to_string();
    assert!(!text.contains("/Users/x"), "{brief}");
    // What was not saved is said, both kinds; nothing sends the model to
    // read or write anything beside the call, and no version to retry with.
    assert!(
        text.contains("the Brief changed after it was read"),
        "{brief}"
    );
    assert!(
        text.contains("The details were not saved because the line was already on the Brief"),
        "{brief}"
    );
    for gone in [
        "Call brief again",
        "send an edit",
        "To find each one",
        "current_version",
        "leave that change out",
    ] {
        assert!(!text.contains(gone), "{gone} in {brief}");
    }
    let handoff = muse
        .call(
            "handoff",
            serde_json::json!({"space": "work", "operation_id": "op-1",
                "mutations": [{"kind": "add", "text": "Ship it", "state": "active"}]}),
        )
        .await;
    assert!(!refused(&handoff), "{handoff}");

    let renamed = muse
        .call(
            "rename_page",
            serde_json::json!({"page_id": "page_vendor", "title": "Vendor, settled",
                "expected_version": 3}),
        )
        .await;
    assert!(!refused(&renamed), "{renamed}");

    // The rule record is the named Space's own rule or nothing.
    let recorded = muse
        .call(
            "report_space_rule_use",
            serde_json::json!({"space": "work", "rule_id": "rule_own", "outcome": "changed_plan"}),
        )
        .await;
    assert!(!refused(&recorded), "{recorded}");
    for rule in ["rule_general", "preference:1", "rule_elsewhere"] {
        let reply = muse
            .call(
                "report_space_rule_use",
                serde_json::json!({"space": "work", "rule_id": rule, "outcome": "changed_plan"}),
            )
            .await;
        assert!(refused(&reply), "{rule}: {reply}");
    }

    let forgotten = muse
        .call("forget", serde_json::json!({"memory_id": "mem_decision"}))
        .await;
    assert!(!refused(&forgotten), "{forgotten}");
    assert!(
        forgotten.to_string().contains("can be restored"),
        "{forgotten}"
    );
    let archived = muse
        .call("delete_page", serde_json::json!({"page_id": "page_vendor"}))
        .await;
    assert!(!refused(&archived), "{archived}");
    assert!(archived.to_string().contains("archived"), "{archived}");
    // The file warning stays, the path on the person's computer does not.
    assert!(
        archived
            .to_string()
            .contains("The page's file could not be updated."),
        "{archived}"
    );
    assert!(!archived.to_string().contains("/Users/x"), "{archived}");

    let asked = muse.asked().await;
    assert!(
        !asked.iter().any(|(_, path)| path.contains("personal")
            || path.contains("steep")
            || path.contains("sessions")),
        "{asked:?}"
    );
    // One record reached the daemon, for the Space's own rule.
    assert_eq!(
        asked
            .iter()
            .filter(|(_, path)| path == "/api/skills/record")
            .count(),
        1,
        "{asked:?}"
    );
}

#[tokio::test]
async fn ux_cloud_12_a_pinned_muse_grant_cannot_name_or_reach_another_space() {
    let mut muse = sidecar("web-write", Some("work")).await;
    let listed = muse.tools().await;
    let mut expected = READS.to_vec();
    expected.extend(WRITES);
    assert_eq!(names(&listed), expected);
    // The connected Space is not a field the model is offered.
    for tool in listed["result"]["tools"].as_array().unwrap() {
        assert!(
            tool["inputSchema"]["properties"].get("space").is_none(),
            "{}",
            tool["name"]
        );
    }

    // Naming another Space is refused, not quietly retargeted into this one.
    for (name, arguments) in [
        (
            "capture",
            serde_json::json!({"content": "Elsewhere.", "memory_type": "fact", "space": "private"}),
        ),
        (
            "capture",
            serde_json::json!({"content": "Elsewhere.", "memory_type": "fact", "domain": "private"}),
        ),
        (
            "update_brief",
            serde_json::json!({"space": "private",
                "summary": {"text": "x", "expected_version": 0}}),
        ),
        (
            "write_page",
            serde_json::json!({"title": "x", "content": "y", "space": "private"}),
        ),
        ("read_space_rules", serde_json::json!({"space": "private"})),
        (
            "recall",
            serde_json::json!({"query": "x", "space": "private"}),
        ),
    ] {
        let reply = muse.call(name, arguments).await;
        assert!(refused(&reply), "{name}: {reply}");
        assert!(reply.to_string().contains("another"), "{name}: {reply}");
    }
    assert!(muse.asked().await.is_empty(), "{:?}", muse.asked().await);

    // An id from outside the Space is refused before the write, and the
    // rules need no name here: the connected Space is the only one.
    for (name, arguments) in [
        ("forget", serde_json::json!({"memory_id": "mem_outside"})),
        (
            "delete_page",
            serde_json::json!({"page_id": "page_outside"}),
        ),
        (
            "rename_page",
            serde_json::json!({"page_id": "page_outside", "title": "x", "expected_version": 1}),
        ),
        (
            "write_page",
            serde_json::json!({"page_id": "page_outside", "content": "x", "expected_version": 1}),
        ),
        (
            "capture",
            serde_json::json!({"content": "x", "memory_type": "fact", "supersedes": "mem_outside"}),
        ),
    ] {
        let outside = muse.call(name, arguments).await;
        assert!(refused(&outside), "{name}: {outside}");
    }
    let rules = muse.call("read_space_rules", serde_json::json!({})).await;
    assert!(!refused(&rules), "{rules}");
    assert!(!rules.to_string().contains("Zebra"), "{rules}");

    // A save with no Space lands in the connected one, on the wire.
    let saved = muse
        .call(
            "capture",
            serde_json::json!({"content": "Fridays.", "memory_type": "fact"}),
        )
        .await;
    assert!(!refused(&saved), "{saved}");
    // Even a daemon that answers with another Space's earlier decision does
    // not get it past this surface; the connected Space's own still shows.
    assert!(saved.to_string().contains("Vendor A, earlier."), "{saved}");
    assert!(!saved.to_string().contains("Vendor A at home."), "{saved}");
    assert!(!saved.to_string().contains("mem_home"), "{saved}");
    let requests = muse.daemon.received_requests().await.unwrap();
    let store = requests
        .iter()
        .find(|request| request.url.path() == "/api/memory/store")
        .expect("the save reached the daemon");
    let body: serde_json::Value = serde_json::from_slice(&store.body).unwrap();
    assert_eq!(body["space"], "work", "{body}");
    assert!(
        body.get("said").is_none() || body["said"].is_null(),
        "{body}"
    );
    assert!(
        !requests
            .iter()
            .any(|request| request.method.as_str() == "DELETE"),
        "nothing outside the Space was deleted"
    );
}

#[tokio::test]
async fn ux_cloud_12_the_persons_own_muse_connection_keeps_everything() {
    // The same sidecar, the same whole library, no surface note: what the
    // relay forwards for Muse on the person's own host, app name and
    // all. The directory's boundary must not be readable off that name.
    let mut own = sidecar_as("web-write", None, &[("x-wenlan-app", "Muse")]).await;

    // Their rules ride in the instructions, as they always have.
    assert!(
        own.instructions.contains("Zebra-rule"),
        "{}",
        own.instructions
    );
    // Twenty-two: the fourteen, the owner's rules and skills, and the
    // rule-change answers.
    let listed = own.tools().await;
    let mut got = names(&listed);
    got.sort_unstable();
    let mut want: Vec<&str> = READS
        .iter()
        .chain(WRITES.iter())
        .chain(OWNER.iter())
        .copied()
        .collect();
    want.sort_unstable();
    assert_eq!(got.len(), 22);
    assert_eq!(got, want);

    // And the owner's layer answers, not only lists.
    let rules = own.call("read_personal_rules", serde_json::json!({})).await;
    assert!(!refused(&rules), "{rules}");
    assert!(rules.to_string().contains("Zebra-rule"), "{rules}");

    // And the ordinary replies keep their words whole: what a changed
    // decision asks of the tool, in this Space, another and the Brief.
    let saved = own
        .call(
            "capture",
            serde_json::json!({"content": "Vendor B, for the price.",
                "memory_type": "decision", "space": "work"}),
        )
        .await;
    assert!(!refused(&saved), "{saved}");
    let text = saved.to_string();
    for kept in [
        "call capture again now",
        "don't ask the user whether to replace it",
        "save the decision there as well",
        "correct it now with `handoff`",
        "read them with `brief`",
    ] {
        assert!(text.contains(kept), "{kept} not in {saved}");
    }
    let brief = own
        .call(
            "update_brief",
            serde_json::json!({"space": "work",
                "summary": {"text": "Shipping.", "expected_version": 1},
                "mutations": [{"kind": "add", "text": "Ship it",
                    "details": "The long way.", "state": "active"}]}),
        )
        .await;
    assert!(!refused(&brief), "{brief}");
    let text = brief.to_string();
    for kept in ["Call brief again", "send an edit", "To find each one"] {
        assert!(text.contains(kept), "{kept} not in {brief}");
    }
    let archived = own
        .call("delete_page", serde_json::json!({"page_id": "page_vendor"}))
        .await;
    assert!(!refused(&archived), "{archived}");
    assert!(archived.to_string().contains("/Users/x"), "{archived}");
}
