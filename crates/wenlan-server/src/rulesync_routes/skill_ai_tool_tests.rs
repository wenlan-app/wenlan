// SPDX-License-Identifier: Apache-2.0
//! UX-CHAT-20: a skill an AI tool proposed, answered in the AI tool's own
//! question box, and only when the question can show all of it.

use super::tests::{allow_fixture_tool_folders, fixture_skill_renderer, Fixture};
use super::*;
use crate::rulesync_registry::{
    hold_for_test, keep_for_test, propose_for_test, save_skill_on, skill_ai_tool, Submitter,
};
use wenlan_types::personal_rules::AiToolAnswerSource;
use wenlan_types::rulesync_skill::{
    AiToolSkillAnswerRequest, AiToolWaitingSkill, SaveSkillRequest, SaveSkillResult,
    SavedSkillFile, SavedSkillScope, SavedSkillTool, SkillDeliveryChange, SkillDeliveryFile,
    SkillDeliveryPreview, SkillFileDigest, SkillProposal, SkillTextChange,
};

const NAME: &str = "run-tests";
/// A realistic new skill: a heading, blank lines and a code block.
const BODY: &str = "# Run tests\n\nBefore you push:\n\n```sh\ncargo test --workspace\n```\n";
/// A skill a change can be shown in place for: no heading, blank line or fence.
const PLAIN: &str = "Run cargo test before you push.\n- Fix what fails first.\n";

/// An adopted setup whose tools take skills.
pub(super) fn skill_fixture() -> Fixture {
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    allow_fixture_tool_folders(&fixture);
    fixture.sync_with("");
    fixture
}

pub(super) fn request(body: &str, files: &[(&str, &str)]) -> SaveSkillRequest {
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

pub(super) fn propose(fixture: &Fixture, request: &SaveSkillRequest) -> SkillProposal {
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
            pick: None,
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
        ..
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

/// Undo on the card in the AI tool takes a skill save back while it is the
/// newest, and never a later one with it.
#[test]
fn ux_chat_29_the_card_undoes_the_skill_save_it_shows() {
    use crate::rulesync_registry::{flow_agent_save_where, undo_saved_skill};
    let fixture = skill_fixture();
    let before = super::tests::tree(&fixture.setup.home);
    let proposal = propose(&fixture, &request(BODY, &[]));
    let token = listed(&fixture)[0].token.clone();
    let saved = answer(
        &fixture,
        &proposal.id,
        &token,
        AiToolAnswerSource::HostPrompt,
    )
    .unwrap();
    let SaveSkillResult::Saved {
        undo: Some(answered),
        ..
    } = saved
    else {
        panic!("no undo: {saved:?}");
    };
    let undo = |code: &str| undo_saved_skill(&fixture.setup, code, fixture_skill_renderer).unwrap();
    assert_eq!(undo(&answered.code), Some(()));
    let after = super::tests::tree(&fixture.setup.home);
    // Only the empty folders the tools keep skills in may stay behind.
    assert!(
        after
            .iter()
            .all(|(path, (bytes, _))| before.contains_key(path) || bytes.is_none()),
        "{after:?}"
    );
    assert_eq!(undo(&answered.code), None, "once");

    let save = |body: &str| {
        let mut save = request(body, &[]);
        save.name = "fresh".into();
        let proposal = propose(&fixture, &save);
        flow_agent_save_where(&fixture.setup, &proposal.id, true, fixture_skill_renderer)
            .unwrap()
            .expect("saved by itself")
            .undo
    };
    let first = save("Read the notes.\n");
    let second = save("Read all the notes.\n");
    assert_eq!((first.saves, second.saves), (1, 2));
    // `wenlan undo` lists the change under the code the reply gave.
    let listed = crate::rulesync_registry::sent_edit_lines(&fixture.setup.data).unwrap();
    assert_eq!(listed[0].undo_code.as_ref(), Some(&second.code));
    // Each chat's card tells its own save, so the other's is still news.
    let untold = |shown: &[&String]| {
        let mut told = wenlan_types::untold::Told::default();
        let codes = shown.iter().map(|code| code.to_string()).collect();
        let shown = wenlan_types::untold::ToldRequest { until: None, codes };
        told.tell(shown, i64::MAX);
        crate::rulesync_registry::untold_skills(&fixture.setup.data, &told).unwrap()
    };
    let found = untold(&[&second.code]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].codes, [first.code.clone(), second.code.clone()]);
    assert_eq!((found[0].undo.saves, found[0].not_shown), (2, 0));
    // Undo takes back both, so a chat told of one of them hears that.
    assert!(found[0].shown_before && !untold(&[])[0].shown_before);
    assert!(untold(&[&first.code])[0].shown_before);
    assert!(untold(&[&first.code, &second.code]).is_empty());
    assert_eq!(undo(&first.code), None, "a later save joined it");
    assert_eq!(undo(&second.code), Some(()));
}

/// One AI tool adds a skill, then another changes it: the second one's Undo
/// takes back only that change and leaves the skill.
#[test]
fn ux_skill_50_another_tools_save_undoes_by_itself() {
    use crate::rulesync_registry::{flow_agent_save_where, undo_saved_skill};
    let fixture = skill_fixture();
    let save = |agent: &str, body: &str| {
        let mut save = request(body, &[]);
        save.name = "fresh".into();
        let proposal = propose_for_test(&fixture.setup, agent, &save).unwrap();
        flow_agent_save_where(&fixture.setup, &proposal.id, true, fixture_skill_renderer)
            .unwrap()
            .expect("saved by itself")
            .undo
    };
    let added = save("claude-code", "Read the notes.\n");
    let was = super::tests::tree(&fixture.setup.home);
    let changed = save("codex", "Read all the notes.\n");
    assert_eq!((added.saves, changed.saves), (1, 1));

    let mut told = wenlan_types::untold::Told::default();
    let codes = vec![added.code];
    let shown = wenlan_types::untold::ToldRequest { until: None, codes };
    told.tell(shown, 0);
    let found = crate::rulesync_registry::untold_skills(&fixture.setup.data, &told).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(!found[0].shown_before && !found[0].line.added);
    assert!(found[0].line.changes.is_some());

    let undone = undo_saved_skill(&fixture.setup, &changed.code, fixture_skill_renderer);
    assert_eq!(undone.unwrap(), Some(()));
    assert_eq!(super::tests::tree(&fixture.setup.home), was);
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

    // The person saves the skill themselves after it was shown: the old
    // suggestion is set aside (UX-SKILL-50) and a yes for it is refused.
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
    assert!(listed(&fixture).is_empty());
    answer(
        &fixture,
        &proposal.id,
        &token,
        AiToolAnswerSource::HostPrompt,
    )
    .unwrap_err();
    assert!(!still_waiting(&fixture, &proposal.id));

    let stored: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.setup.data.join("skills.json")).unwrap())
            .unwrap();
    assert!(stored["state"]["declined"]
        .as_array()
        .is_none_or(Vec::is_empty));

    let save = || {
        save_skill_on(
            &fixture.setup,
            Submitter::Agent("codex".into()),
            request(BODY, &[]),
            None,
        )
        .unwrap()
    };
    let outdated = |result| match result {
        SaveSkillResult::Proposed { outdated, .. } | SaveSkillResult::Saved { outdated, .. } => {
            outdated
        }
        _ => panic!("save did not return a proposal or saved skill"),
    };
    assert!(outdated(save()));
    assert!(!outdated(save()));
}

/// UX-SKILL-50: an AI tool sends a skill's whole text. One that read it
/// before another tool's change is told to read it again, so that change stays.
#[test]
fn ux_skill_50_a_save_on_an_older_copy_never_drops_a_newer_change() {
    let fixture = skill_fixture();
    let files =
        |body: &str| wenlan_core::rulesync_skill::uploaded_files(&request(body, &[])).unwrap();
    let kept = |body: &str| super::held_skills::files_version(&files(body));
    keep_for_test(&fixture.setup, NAME, SavedSkillScope::Shared, files(PLAIN)).unwrap();
    let save = |body: &str, read: &str| {
        save_skill_on(
            &fixture.setup,
            Submitter::Agent("codex".into()),
            request(body, &[]),
            Some(read),
        )
    };
    // Another tool changed it after this one read `BODY`.
    let refused = save("Push at once.\n", &kept(BODY)).unwrap_err();
    assert!(
        refused
            .to_string()
            .contains(wenlan_types::rulesync_skill::SKILL_CHANGED_SINCE_READ),
        "{refused}"
    );
    // On today's text, or with today's text, it goes on.
    save(PLAIN, &kept(BODY)).unwrap();
    save("Push at once.\n", &kept(PLAIN)).unwrap();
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

/// UX-CHAT-20: only `wenlan-mcp` on this computer gets past the door,
/// through the daemon's own router.
#[tokio::test]
async fn ux_chat_20_router_refuses_everyone_but_the_local_mcp_server() {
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
            "/api/skills/registry/ai-tool/waiting"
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

/// UX-CHAT-20: one tool's own version of a skill that is shared already
/// would replace the shared copy in that tool's folder, which a question
/// showing a new file does not say, so it is answered in Wenlan only.
#[test]
fn ux_chat_20_a_tool_version_over_a_shared_skill_is_answered_in_wenlan() {
    let fixture = skill_fixture();
    let shared = propose(&fixture, &request("Shared one.\n", &[]));
    let token = listed(&fixture)[0].token.clone();
    answer(&fixture, &shared.id, &token, AiToolAnswerSource::HostPrompt).unwrap();

    let mut own = request("Tool one.\n", &[]);
    own.scope = SavedSkillScope::Tool {
        tool: SavedSkillTool::ClaudeCode,
    };
    let proposal = propose(&fixture, &own);
    in_wenlan_only(&fixture, &proposal);
}

fn delivered(path: &str, before: Option<(&str, bool)>, after: (&str, bool)) -> SkillDeliveryChange {
    let file = |(permissions, directory): (&str, bool)| SkillDeliveryFile {
        digest: SkillFileDigest {
            bytes: 1,
            sha256: "0".repeat(64),
        },
        permissions: permissions.into(),
        directory,
    };
    SkillDeliveryChange {
        path: path.into(),
        renamed_from: None,
        before: before.map(file),
        after: Some(file(after)),
    }
}

/// UX-CHAT-20: each delivery guard on its own. A blocked path, a cleared
/// tool version, no tool reached, a rename, a removal, a runnable file, a
/// permission change, and an overwrite of a file the question shows as new
/// or does not show each leave it to Wenlan.
#[test]
fn ux_chat_20_each_delivery_guard_leaves_it_to_wenlan() {
    use skill_ai_tool::plain_delivery;

    let new_md = SkillTextChange {
        path: "SKILL.md".into(),
        before: String::new(),
        after: "x".into(),
    };
    let changed_md = SkillTextChange {
        before: "y".into(),
        ..new_md.clone()
    };
    let skill_md = format!(".claude/skills/{NAME}/SKILL.md");
    let preview = SkillDeliveryPreview {
        token: "0".repeat(64),
        files: vec![
            delivered(&format!(".claude/skills/{NAME}"), None, ("0755", true)),
            delivered(&skill_md, None, ("0644", false)),
        ],
        blocked: Vec::new(),
        blocked_own_copy: Vec::new(),
        cleared_overrides: Vec::new(),
    };
    let new = std::slice::from_ref(&new_md);
    assert!(plain_delivery(&preview, 1, NAME, new));

    let mut blocked = preview.clone();
    blocked.blocked.push(skill_md.clone());
    assert!(!plain_delivery(&blocked, 1, NAME, new));

    let mut cleared = preview.clone();
    cleared.cleared_overrides.push(SavedSkillTool::Codex);
    assert!(!plain_delivery(&cleared, 1, NAME, new));

    assert!(!plain_delivery(&preview, 0, NAME, new));

    let mut renamed = preview.clone();
    renamed.files[1].renamed_from = Some(format!(".claude/skills/{NAME}/skill.md"));
    assert!(!plain_delivery(&renamed, 1, NAME, new));

    let mut removed = preview.clone();
    removed.files[1].after = None;
    assert!(!plain_delivery(&removed, 1, NAME, new));

    let mut runnable = preview.clone();
    runnable.files[1] = delivered(&skill_md, None, ("0755", false));
    assert!(!plain_delivery(&runnable, 1, NAME, new));

    // Overwriting SKILL.md: only when the question shows it as changed, and
    // with the same permissions.
    let mut overwrite = preview.clone();
    overwrite.files[1] = delivered(&skill_md, Some(("0644", false)), ("0644", false));
    assert!(!plain_delivery(&overwrite, 1, NAME, new));
    assert!(!plain_delivery(&overwrite, 1, NAME, &[]));
    assert!(plain_delivery(
        &overwrite,
        1,
        NAME,
        std::slice::from_ref(&changed_md)
    ));
    overwrite.files[1] = delivered(&skill_md, Some(("0600", false)), ("0644", false));
    assert!(!plain_delivery(
        &overwrite,
        1,
        NAME,
        std::slice::from_ref(&changed_md)
    ));
}

/// A skill the question can't show is still told as waiting, by name only.
#[test]
fn ux_chat_23_a_skill_the_box_cannot_show_is_listed_without_its_files() {
    let fixture = skill_fixture();
    let script = propose(&fixture, &request(BODY, &[("run.sh", "echo hi\n")]));
    let mut plain = request(BODY, &[]);
    plain.name = "retro".into();
    let plain = propose(&fixture, &plain);
    let shown = listed(&fixture);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].id, plain.id);
    let unshown = skill_ai_tool::unshown_skills(&fixture.setup, &shown).unwrap();
    assert_eq!(unshown.len(), 1);
    assert_eq!(unshown[0].id, script.id);
    assert!(unshown[0].files.is_empty() && unshown[0].token.is_empty());
    // One whose answer was cut off half way stays the person's: still told.
    hold_for_test(&fixture.setup, &plain.id).unwrap();
    let shown = listed(&fixture);
    assert!(shown.is_empty());
    let unshown = skill_ai_tool::unshown_skills(&fixture.setup, &shown).unwrap();
    assert_eq!(unshown.len(), 2);
}

/// An AI tool takes back its own waiting suggestions (`withdraw_skill`, or
/// `save_skill` with `replaces`): only its own, and only ones still waiting.
#[test]
fn ux_skill_57_an_ai_tool_withdraws_only_its_own_waiting_skills() {
    let fixture = skill_fixture();
    let mut older = request(BODY, &[]);
    older.name = "retro".into();
    let retro = propose(&fixture, &older);
    let mut theirs = request(BODY, &[]);
    theirs.name = "improve-harness".into();
    let other = propose_for_test(&fixture.setup, "claude-code", &theirs).unwrap();

    // Another tool's card and a name nobody suggested are left alone.
    let answer = crate::rulesync_registry::withdraw_ai_skills(
        &fixture.setup,
        "codex",
        false,
        &["retro".into(), "improve-harness".into(), "nothing".into()],
    )
    .unwrap();
    assert_eq!(answer.withdrawn, vec!["retro".to_string()]);
    assert_eq!(
        answer.not_waiting,
        vec!["improve-harness".to_string(), "nothing".to_string()]
    );
    assert!(!still_waiting(&fixture, &retro.id));
    assert!(still_waiting(&fixture, &other.id));

    // A web app of the same name never takes back a local tool's card.
    let again = crate::rulesync_registry::withdraw_ai_skills(
        &fixture.setup,
        "claude-code",
        true,
        &["improve-harness".into()],
    )
    .unwrap();
    assert!(again.withdrawn.is_empty());
    assert!(still_waiting(&fixture, &other.id));

    // A card whose review the person left half done stays theirs.
    crate::rulesync_registry::hold_for_test(&fixture.setup, &other.id).unwrap();
    let held = crate::rulesync_registry::withdraw_ai_skills(
        &fixture.setup,
        "claude-code",
        false,
        &["improve-harness".into()],
    )
    .unwrap();
    assert!(held.withdrawn.is_empty());
    assert!(still_waiting(&fixture, &other.id));
}

/// UX-SKILL-57: when one tool takes back its card, another tool's version
/// parked beside it becomes the card.
#[test]
fn ux_skill_57_another_tools_version_takes_the_withdrawn_cards_place() {
    let fixture = skill_fixture();
    let theirs = propose_for_test(&fixture.setup, "claude-code", &request(BODY, &[])).unwrap();
    let ours = propose(&fixture, &request(PLAIN, &[]));
    assert!(still_waiting(&fixture, &ours.id));
    assert!(!still_waiting(&fixture, &theirs.id));

    let done = crate::rulesync_registry::withdraw_ai_skills(
        &fixture.setup,
        "codex",
        false,
        &[NAME.into()],
    )
    .unwrap();
    assert_eq!(done.withdrawn, vec![NAME.to_string()]);
    assert!(!still_waiting(&fixture, &ours.id));
    assert!(still_waiting(&fixture, &theirs.id));
}
