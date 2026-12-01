// SPDX-License-Identifier: Apache-2.0
//! UX-CHAT-20: a skill an AI tool proposed, answered in the AI tool's own
//! question box, and only when the question can show all of it.

use super::tests::{allow_fixture_tool_folders, fixture_skill_renderer, Fixture};
use super::*;
use crate::rulesync_registry::{keep_for_test, propose_for_test, skill_ai_tool};
use wenlan_types::personal_rules::AiToolAnswerSource;
use wenlan_types::rulesync_skill::{
    AiToolSkillAnswerRequest, AiToolWaitingSkill, SaveSkillRequest, SaveSkillResult,
    SavedSkillFile, SavedSkillScope, SkillProposal, SkillTextChange,
};

const NAME: &str = "run-tests";
/// A realistic new skill: a heading, blank lines and a code block.
const BODY: &str = "# Run tests\n\nBefore you push:\n\n```sh\ncargo test --workspace\n```\n";
/// A skill a change can be shown in place for: no heading, blank line or fence.
const PLAIN: &str = "Run cargo test before you push.\n- Fix what fails first.\n";

/// An adopted setup whose tools take skills.
fn skill_fixture() -> Fixture {
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    allow_fixture_tool_folders(&fixture);
    fixture.sync_with("");
    fixture
}

fn request(body: &str, files: &[(&str, &str)]) -> SaveSkillRequest {
    SaveSkillRequest {
        name: NAME.into(),
        description: "Run the tests.".into(),
        body: body.into(),
        files: files
            .iter()
            .map(|(path, text)| SavedSkillFile {
                path: (*path).into(),
                text: (*text).into(),
            })
            .collect(),
        scope: SavedSkillScope::Shared,
    }
}

fn propose(fixture: &Fixture, request: &SaveSkillRequest) -> SkillProposal {
    propose_for_test(&fixture.setup, "codex", request).unwrap()
}

fn listed(fixture: &Fixture) -> Vec<AiToolWaitingSkill> {
    skill_ai_tool::waiting_skills(&fixture.setup, |_| Ok(()), fixture_skill_renderer).unwrap()
}

fn answer(
    fixture: &Fixture,
    id: &str,
    token: &str,
    source: AiToolAnswerSource,
) -> Result<SaveSkillResult, ServerError> {
    skill_ai_tool::answer_shown(
        &fixture.setup,
        &AiToolSkillAnswerRequest {
            id: id.into(),
            token: token.into(),
            source,
        },
        |_| Ok(()),
        fixture_skill_renderer,
    )
}

fn still_waiting(fixture: &Fixture, id: &str) -> bool {
    crate::rulesync_registry::skill_proposal_ids(&fixture.setup.data)
        .unwrap()
        .contains(id)
}

/// The proposal is answered in Wenlan only: not listed, a yes for it is
/// refused, and it stays waiting.
fn in_wenlan_only(fixture: &Fixture, proposal: &SkillProposal) {
    assert!(
        listed(fixture).iter().all(|skill| skill.id != proposal.id),
        "{proposal:?}"
    );
    let error = answer(
        fixture,
        &proposal.id,
        &"0".repeat(64),
        AiToolAnswerSource::HostPrompt,
    )
    .unwrap_err();
    assert!(matches!(error, ServerError::ValidationError(_)), "{error}");
    assert!(error.to_string().contains("answer it in Wenlan"), "{error}");
    assert!(still_waiting(fixture, &proposal.id));
}

fn skill_md(body: &str) -> String {
    format!("---\nname: {NAME}\ndescription: \"Run the tests.\"\n---\n{body}")
}

/// UX-CHAT-20: a new skill whose SKILL.md the question shows whole is
/// listed with every line and the tools it reaches, and the question box's
/// yes, bound to its token, accepts it as the person's review would, once.
#[test]
fn ux_chat_20_ai_tool_lists_and_accepts_a_new_skill_md() {
    let fixture = skill_fixture();
    let proposal = propose(&fixture, &request(BODY, &[]));
    let waiting = listed(&fixture);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    let skill = &waiting[0];
    assert_eq!(skill.id, proposal.id);
    assert_eq!(skill.name, NAME);
    assert!(skill.new_skill);
    assert_eq!(skill.tools, ["Claude Code", "Codex"]);
    assert_eq!(skill.token.len(), 64);
    assert_eq!(
        skill.files,
        [SkillTextChange {
            path: "SKILL.md".into(),
            before: String::new(),
            after: skill_md(BODY),
        }]
    );
    let before = super::tests::tree(&fixture.setup.home);

    let saved = answer(
        &fixture,
        &skill.id,
        &skill.token,
        AiToolAnswerSource::HostPrompt,
    )
    .unwrap();
    let SaveSkillResult::Saved {
        name,
        delivery: Some(report),
    } = saved
    else {
        panic!("expected a saved skill: {saved:?}");
    };
    assert_eq!(name, NAME);
    assert!(report.blocked.is_empty(), "{report:?}");
    let after = super::tests::tree(&fixture.setup.home);
    let written: Vec<_> = after
        .iter()
        .filter(|(path, entry)| before.get(*path) != Some(*entry))
        .filter(|(path, _)| path.ends_with(Path::new(NAME).join("SKILL.md")))
        .collect();
    assert!(!written.is_empty(), "{report:?}");
    // Each tool's copy is rendered from the skill, body and all.
    for (path, (bytes, _)) in written {
        let text = String::from_utf8(bytes.clone().unwrap()).unwrap();
        assert!(text.ends_with(BODY), "{path:?}: {text}");
    }

    // Counts once.
    assert!(!still_waiting(&fixture, &skill.id));
    let again = answer(
        &fixture,
        &skill.id,
        &skill.token,
        AiToolAnswerSource::HostPrompt,
    )
    .unwrap_err();
    assert!(matches!(again, ServerError::NotFound(_)), "{again}");
}

/// UX-CHAT-20: the card's button or an answer naming no source never
/// answers a skill, a token from another delivery is refused as not the one
/// shown, and a skill saved again since it was shown is answered in Wenlan.
/// Each leaves the proposal waiting.
#[test]
fn ux_chat_20_ai_tool_answer_is_refused_unless_it_is_the_skill_shown() {
    let fixture = skill_fixture();
    let proposal = propose(&fixture, &request(BODY, &[]));
    let token = listed(&fixture)[0].token.clone();

    let pressed = answer(
        &fixture,
        &proposal.id,
        &token,
        AiToolAnswerSource::CardButton,
    )
    .unwrap_err();
    assert!(
        matches!(pressed, ServerError::ValidationError(_)),
        "{pressed}"
    );
    let unnamed: AiToolSkillAnswerRequest =
        serde_json::from_value(serde_json::json!({"id": proposal.id, "token": token})).unwrap();
    assert_eq!(unnamed.source, AiToolAnswerSource::CardButton);

    let stale = answer(
        &fixture,
        &proposal.id,
        &"0".repeat(64),
        AiToolAnswerSource::HostPrompt,
    )
    .unwrap_err();
    assert!(matches!(stale, ServerError::Conflict(_)), "{stale}");
    assert!(stale.to_string().contains("not the one that was shown"));
    assert!(still_waiting(&fixture, &proposal.id));

    // The person saves the skill themselves after it was shown.
    keep_for_test(
        &fixture.setup,
        NAME,
        SavedSkillScope::Shared,
        BTreeMap::from([(
            PathBuf::from("SKILL.md"),
            skill_md("Theirs.\n").into_bytes(),
        )]),
    )
    .unwrap();
    in_wenlan_only(&fixture, &proposal);
}

/// UX-CHAT-20: a script or other file that is not Markdown, a change too
/// long to read whole, text the question cannot show, and a file taken out
/// are answered in Wenlan only.
#[test]
fn ux_chat_20_ai_tool_cannot_answer_a_script_a_long_or_unshowable_skill() {
    let script = skill_fixture();
    let proposal = propose(
        &script,
        &request(BODY, &[("scripts/run.sh", "cargo test\n")]),
    );
    in_wenlan_only(&script, &proposal);

    let long = skill_fixture();
    let body: String = (0..120)
        .map(|n| format!("- Check step {n} before you go on.\n"))
        .collect();
    let proposal = propose(&long, &request(&body, &[]));
    assert!(SkillTextChange {
        path: "SKILL.md".into(),
        before: String::new(),
        after: skill_md(&body),
    }
    .shown_lines()
    .is_some());
    in_wenlan_only(&long, &proposal);

    let tag = skill_fixture();
    let proposal = propose(
        &tag,
        &request("<details>\nRun cargo test.\n</details>\n", &[]),
    );
    in_wenlan_only(&tag, &proposal);

    let open_fence = skill_fixture();
    let proposal = propose(&open_fence, &request("```sh\ncargo test\n", &[]));
    in_wenlan_only(&open_fence, &proposal);

    let removed = skill_fixture();
    keep_for_test(
        &removed.setup,
        NAME,
        SavedSkillScope::Shared,
        BTreeMap::from([
            (PathBuf::from("SKILL.md"), skill_md(PLAIN).into_bytes()),
            (PathBuf::from("notes.md"), b"Old notes.\n".to_vec()),
        ]),
    )
    .unwrap();
    let proposal = propose(&removed, &request(PLAIN, &[]));
    in_wenlan_only(&removed, &proposal);
}

/// UX-CHAT-20: a delivery that would change a file's permissions in a
/// tool's folder is answered in Wenlan only.
#[cfg(unix)]
#[test]
fn ux_chat_20_ai_tool_cannot_answer_a_permission_change() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = skill_fixture();
    let first = propose(&fixture, &request(PLAIN, &[]));
    let token = listed(&fixture)[0].token.clone();
    answer(&fixture, &first.id, &token, AiToolAnswerSource::HostPrompt).unwrap();
    let delivered: Vec<PathBuf> = super::tests::tree(&fixture.setup.home)
        .into_keys()
        .filter(|path| path.ends_with(Path::new(NAME).join("SKILL.md")))
        .collect();
    assert!(!delivered.is_empty());
    for path in &delivered {
        std::fs::set_permissions(
            fixture.setup.home.join(path),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }
    let second = propose(&fixture, &request(&format!("{PLAIN}- Then push.\n"), &[]));
    // Shown in place it could be asked; only the permission change stops it.
    assert!(SkillTextChange {
        path: "SKILL.md".into(),
        before: skill_md(PLAIN),
        after: skill_md(&format!("{PLAIN}- Then push.\n")),
    }
    .shown_lines()
    .is_some());
    in_wenlan_only(&fixture, &second);
}

/// UX-CHAT-20: only a caller that asks for skills is listed any, so an
/// older `wenlan-mcp` never sees one; and only `wenlan-mcp` on this
/// computer gets past the door, through the daemon's own router.
#[tokio::test]
async fn ux_chat_20_router_lists_skills_only_on_request_and_only_to_the_local_mcp_server() {
    use axum::body::Body;
    use axum::extract::connect_info::ConnectInfo;
    use axum::http::Request as HttpRequest;
    use tower::ServiceExt;
    use wenlan_types::requests::{
        CALLER_HEADER, MCP_CALLER_VALUE, PERSON_CALLER_VALUE, PERSON_KEY_HEADER,
    };

    let state = std::sync::Arc::new(tokio::sync::RwLock::new(crate::state::ServerState::new()));
    let peer = ConnectInfo::<std::net::SocketAddr>("127.0.0.1:50000".parse().unwrap());
    let send = |method: &str, uri: &str, caller: &str, key: Option<&str>, with_peer: bool| {
        let mut request = HttpRequest::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header(CALLER_HEADER, caller);
        if let Some(key) = key {
            request = request.header(PERSON_KEY_HEADER, key);
        }
        let body = if method == "GET" {
            String::new()
        } else {
            serde_json::json!({"id": "x", "token": "0".repeat(64), "source": "host_prompt"})
                .to_string()
        };
        let mut request = request.body(Body::from(body)).unwrap();
        if with_peer {
            request.extensions_mut().insert(peer);
        }
        let router = crate::router::build_router(state.clone());
        async move {
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .unwrap();
            (
                status,
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
            )
        }
    };

    // An older `wenlan-mcp` does not ask for skills and is listed none.
    let (status, listed) = send(
        "GET",
        "/api/skills/registry/ai-tool/waiting",
        MCP_CALLER_VALUE,
        None,
        true,
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{listed}");
    assert_eq!(listed, serde_json::json!([]));

    let refused = [
        ("GET", MCP_CALLER_VALUE, None, false),
        ("POST", MCP_CALLER_VALUE, None, false),
        (
            "POST",
            PERSON_CALLER_VALUE,
            Some(crate::person_key::test_key()),
            true,
        ),
    ];
    for (method, caller, key, with_peer) in refused {
        let uri = if method == "GET" {
            "/api/skills/registry/ai-tool/waiting?with_skills=true"
        } else {
            "/api/skills/registry/ai-tool/answer"
        };
        let (status, answer) = send(method, uri, caller, key, with_peer).await;
        assert_eq!(status, axum::http::StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            answer["error"]
                .as_str()
                .unwrap_or_default()
                .contains("Only the person's AI tool"),
            "{method} {caller}: {answer}"
        );
    }
}
