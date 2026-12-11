// SPDX-License-Identifier: Apache-2.0
//! The team owner shares skills with the team from the host's own daemon
//! (UX-SKILL-SHARE-1), and teammates' computers receive them with the
//! team's Rules.

use super::*;
use std::path::PathBuf;
use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE, PERSON_KEY_HEADER};
use wenlan_types::rulesync_skill::{SavedSkillScope, SavedSkillTool};

const SHIP: &str =
    "---\nname: ship\ndescription: Ship a change safely\n---\nRun the checks, then ship.\n";
const REVIEW: &str = "---\nname: review\ndescription: Review a diff\n---\nRead it twice.\n";

fn keep(name: &str, scope: SavedSkillScope, files: &[(&str, &str)]) {
    let setup = crate::rulesync_routes::Setup::system().unwrap();
    crate::rulesync_registry::keep_for_test(
        &setup,
        name,
        scope,
        files
            .iter()
            .map(|(path, text)| (PathBuf::from(path), text.as_bytes().to_vec()))
            .collect(),
    )
    .unwrap();
}

fn as_person(method: Method, uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header(CALLER_HEADER, PERSON_CALLER_VALUE)
        .header(PERSON_KEY_HEADER, crate::person_key::test_key())
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn answer(response: Response) -> (StatusCode, serde_json::Value) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn member_skills(h: &Host, key: &str) -> (String, Vec<(String, Vec<String>)>) {
    let response = member_rules(h, Some(key), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: wenlan_types::team::TeamMemberRules =
        serde_json::from_str(&response_text(response).await).unwrap();
    assert!(
        body.scopes
            .iter()
            .all(|scope| !scope.markdown.trim().is_empty()),
        "a place with skills and no rules is not sent as a Rules page"
    );
    let skills = body
        .skill_scopes
        .iter()
        .map(|scope| {
            (
                scope.space.clone(),
                scope
                    .skills
                    .iter()
                    .map(|skill| skill.name.clone())
                    .collect(),
            )
        })
        .collect();
    (body.etag, skills)
}

/// The owner shares, lists and stops sharing through the host's person
/// routes; a read-only member gets the team-wide skill with the team's
/// Rules and a Space-only member only their Space's; the ETag follows. A
/// one-tool skill and a skill with a script are refused with their codes,
/// and an edit the owner saves through Wenlan reaches the team's copy.
#[tokio::test]
async fn team_skills_share_reaches_members_by_place() {
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::library_rules::skills_share::team_skills_share_reaches_members_by_place",
        &[],
        tempfile::tempdir().unwrap().path(),
    ) {
        return;
    }
    let (f, db) = fixture_in_data_root(HostedMode::Migrated).await;
    let owner = team::ensure_owner(&f.state.team_path, "Owner").unwrap();
    let h = Host { f, db, owner };
    wenlan_core::rulesync_personal::set_enabled(true).unwrap();
    h.create_space("Roadmap").await;
    keep("ship", SavedSkillScope::Shared, &[("SKILL.md", SHIP)]);
    keep("review", SavedSkillScope::Shared, &[("SKILL.md", REVIEW)]);
    keep(
        "local",
        SavedSkillScope::Tool {
            tool: SavedSkillTool::ClaudeCode,
        },
        &[(
            "SKILL.md",
            "---\nname: local\ndescription: Only here\n---\nHere.\n",
        )],
    );
    keep(
        "runner",
        SavedSkillScope::Shared,
        &[
            (
                "SKILL.md",
                "---\nname: runner\ndescription: Runs things\n---\nRun it.\n",
            ),
            ("run.sh", "echo hi\n"),
        ],
    );
    // Shaped like a key to the credential scanner; not a real key.
    keep(
        "keyed",
        SavedSkillScope::Shared,
        &[
            (
                "SKILL.md",
                "---\nname: keyed\ndescription: Has a key\n---\nUse it.\n",
            ),
            ("notes.md", "AKIAABCDEFGHIJKLMNOP\n"),
        ],
    );
    let app = crate::router::build_router(Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState {
            db: Some(h.db.clone()),
            ..Default::default()
        },
    )));
    let call = |method: Method, uri: &'static str, body: serde_json::Value| {
        let app = app.clone();
        async move {
            answer(
                app.oneshot(as_person(method, uri, &body.to_string()))
                    .await
                    .unwrap(),
            )
            .await
        }
    };

    let (status, body) = call(
        Method::GET,
        "/api/team/skills/shared",
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["skills"], serde_json::json!([]));

    let (reader, key) = team::add_member(&h.f.state.team_path, "Reader", &[]).unwrap();
    let (_, guest) = team::invite_with_key(
        &h.f.state.team_path,
        "Guest",
        &[wenlan_types::team::TeamSpaceAccess {
            space: "Roadmap".into(),
            access: TeamAccess::Read,
            id: None,
        }],
    )
    .unwrap();
    let (before, nothing) = member_skills(&h, &key).await;
    assert!(nothing.iter().all(|(_, skills)| skills.is_empty()));

    let share = "/api/team/skills/share";
    let (status, body) = call(
        Method::POST,
        share,
        serde_json::json!({"name": "ship", "space": "everyone"}),
    )
    .await;
    assert_eq!(
        (status, body["outcome"].as_str()),
        (StatusCode::OK, Some("shared")),
        "{body}"
    );
    let (status, body) = call(
        Method::POST,
        share,
        serde_json::json!({"name": "review", "space": "Roadmap"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    for (name, space, expected) in [
        (
            "local",
            "everyone",
            (StatusCode::UNPROCESSABLE_ENTITY, "one_tool_only"),
        ),
        (
            "runner",
            "everyone",
            (StatusCode::UNPROCESSABLE_ENTITY, "runnable_file"),
        ),
        (
            "nobody",
            "everyone",
            (StatusCode::UNPROCESSABLE_ENTITY, "not_your_skill"),
        ),
        (
            "keyed",
            "everyone",
            (StatusCode::UNPROCESSABLE_ENTITY, "looks_like_key"),
        ),
        (
            "ship",
            "Roadmap",
            (StatusCode::CONFLICT, "shared_elsewhere"),
        ),
        (
            "review",
            "Nowhere",
            (StatusCode::NOT_FOUND, "not_team_space"),
        ),
    ] {
        let (status, body) = call(
            Method::POST,
            share,
            serde_json::json!({"name": name, "space": space}),
        )
        .await;
        assert_eq!(
            (status, body["code"].as_str().unwrap_or_default()),
            expected,
            "{name}: {body}"
        );
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| !error.is_empty() && !error.contains("AKIA")),
            "{body}"
        );
    }

    let (shared, places) = member_skills(&h, &key).await;
    assert_ne!(shared, before);
    assert_eq!(
        places,
        [
            ("everyone".to_string(), vec!["ship".to_string()]),
            ("Roadmap".to_string(), vec!["review".to_string()]),
        ]
    );
    let (_, guest_places) = member_skills(&h, &guest).await;
    assert_eq!(
        guest_places,
        [("Roadmap".to_string(), vec!["review".to_string()])],
        "a Space-only member gets no team-wide skills"
    );

    // A copy changed outside Wenlan is listed as changed; the team's copy
    // waits for the owner.
    keep(
        "ship",
        SavedSkillScope::Shared,
        &[("SKILL.md", &SHIP.replace("then ship", "then ship it"))],
    );
    let (_, body) = call(
        Method::GET,
        "/api/team/skills/shared",
        serde_json::json!({}),
    )
    .await;
    let ship = body["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "ship")
        .unwrap()
        .clone();
    assert_eq!(ship["changed_since_shared"], true, "{body}");
    assert_eq!(member_skills(&h, &key).await.0, shared);

    // Saved through Wenlan as the person, the team's copy follows.
    let (status, body) = call(
        Method::POST,
        "/api/skills/registry/save",
        serde_json::json!({
            "name": "ship",
            "description": "Ship a change safely",
            "body": "Run the checks, then ship today.\n",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (followed, _) = member_skills(&h, &key).await;
    assert_ne!(
        followed, shared,
        "the team's copy follows the person's own save"
    );
    let (_, body) = call(
        Method::GET,
        "/api/team/skills/shared",
        serde_json::json!({}),
    )
    .await;
    assert!(
        body["skills"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row.get("changed_since_shared").is_none()),
        "{body}"
    );

    let (status, body) = call(
        Method::POST,
        "/api/team/skills/unshare",
        serde_json::json!({"name": "ship"}),
    )
    .await;
    assert_eq!(
        (status, body["outcome"].as_str(), body["space"].as_str()),
        (StatusCode::OK, Some("stopped"), Some("everyone")),
        "{body}"
    );
    let (status, body) = call(
        Method::POST,
        "/api/team/skills/unshare",
        serde_json::json!({"name": "ship"}),
    )
    .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("not_shared")),
        "{body}"
    );
    let (stopped, places) = member_skills(&h, &key).await;
    assert_ne!(stopped, followed);
    assert_eq!(
        places,
        [("Roadmap".to_string(), vec!["review".to_string()])]
    );
    team::remove_member(&h.f.state.team_path, &reader.id).unwrap();
}

/// `POST /team/v1/library/skills/{path}` as `caller` with a JSON body.
async fn skill_offer_post(
    h: &Host,
    caller: &Caller<'_>,
    path: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(format!("/team/v1/library/skills/{path}"))
        .header(header::CONTENT_TYPE, "application/json");
    request = match caller {
        Caller::Session(token) => request
            .header(header::COOKIE, format!("__Host-wenlan-session={token}"))
            .header(header::ORIGIN, ORIGIN),
        Caller::Key(key) => request.header(header::AUTHORIZATION, format!("Bearer {key}")),
    };
    json_reply(
        team_router(h.f.state.clone())
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap(),
    )
    .await
}

/// UX-SKILL-SHARE-4: a teammate's own member key offers a change to a
/// shared skill, as the person or labelled as their AI tool, and takes it
/// back; a tool key is refused both ways and nothing is written; a copy
/// with a script is refused with its code; the owner's list shows the offer
/// with who sent it and what it changes, and Accept makes it the team's copy.
#[tokio::test]
async fn ux_skill_share_4_a_member_key_offers_a_skill_change_and_the_owner_accepts() {
    use wenlan_core::rulesync_team::skills::{self as team_skills, offers};
    let h = host().await;
    let held = team_skills::HeldSkill {
        scope: wenlan_types::held_skills::HeldSkillScope::Every,
        to_all_tools: team_skills::ToAllTools::SaveAgain,
        files: [("SKILL.md".to_string(), SHIP.as_bytes().to_vec())].into(),
    };
    team_skills::share_skill(h.settings(), rulesync_team::SPACE, "ship", Some(&held)).unwrap();
    let amy = h.teammate("Amy", &[]);
    let rules = read_rules(&h, &amy.key).await;
    let base = rules.skill_scopes[0].skills[0].revision.clone();
    let changed = SHIP.replace("then ship", "tag, then ship");
    let body = |text: &str, ai: bool| {
        serde_json::json!({
            "name": "ship", "base": base, "by_ai_tool": ai,
            "files": [{"path": "SKILL.md", "text": text}],
        })
    };

    let (_, tool) = team::issue_tool_key(&h.f.state.team_path, &amy.member.id, "Cursor").unwrap();
    let (status, _) =
        skill_offer_post(&h, &Caller::Key(&tool), "offers", body(&changed, false)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(offers::host_skill_offers(h.settings()).unwrap().is_empty());

    let (status, receipt) =
        skill_offer_post(&h, &Caller::Key(&amy.key), "offers", body(&changed, false)).await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    let listed = offers::host_skill_offers(h.settings()).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].author_name.as_deref(), Some("Amy"));
    assert!(!listed[0].by_ai_tool);
    let id = receipt["id"].as_str().unwrap().to_string();
    let (status, _) = skill_offer_post(
        &h,
        &Caller::Key(&tool),
        &format!("offers/{id}/withdraw"),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body_back) = skill_offer_post(
        &h,
        &Caller::Key(&amy.key),
        &format!("offers/{id}/withdraw"),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body_back}");
    assert!(offers::host_skill_offers(h.settings()).unwrap().is_empty());

    let (status, refusal) = skill_offer_post(
        &h,
        &Caller::Key(&amy.key),
        "offers",
        serde_json::json!({
            "name": "ship", "base": base,
            "files": [{"path": "SKILL.md", "text": changed}, {"path": "run.sh", "text": "echo hi\n"}],
        }),
    )
    .await;
    assert_eq!(
        (status, refusal["code"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("runnable_file")),
        "{refusal}"
    );

    let (status, receipt) =
        skill_offer_post(&h, &Caller::Key(&amy.key), "offers", body(&changed, true)).await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    let listed = offers::host_skill_offers(h.settings()).unwrap();
    assert!(listed[0].by_ai_tool && listed[0].changes[0].after.contains("tag, then ship"));
    let rules = read_rules(&h, &amy.key).await;
    assert_eq!(rules.skill_offers.len(), 1);

    offers::host_decide_skill_offer(h.settings(), receipt["id"].as_str().unwrap(), true).unwrap();
    let rules = read_rules(&h, &amy.key).await;
    assert!(rules.skill_scopes[0].skills[0].files[0]
        .text
        .contains("tag, then ship"));
    assert_eq!(
        rules.skill_offers[0].state,
        wenlan_types::team::TeamRulesOfferState::Accepted
    );

    // The owner's list names Amy's accepted change; sharing the owner's own
    // copy again is refused as `teammate_change` until the owner says
    // replace, and then the team has the owner's copy again.
    let own = crate::rulesync_routes::TeamHeld {
        skills: [("ship".to_string(), held)].into(),
        key_like: Default::default(),
    };
    let settings = h.settings();
    let listed = crate::team_routes::skills::shared_at(settings, &own).unwrap();
    let change = listed.skills[0].teammate_change.clone().expect("named");
    assert_eq!(change.author_name.as_deref(), Some("Amy"));
    assert!(change.by_ai_tool);
    let request = |replace: bool| wenlan_types::team::TeamSkillShareRequest {
        name: "ship".into(),
        space: Some(rulesync_team::SPACE.into()),
        replace,
    };
    match crate::team_routes::skills::share_at(settings, &own, &request(false)) {
        Err(crate::error::ServerError::Structured { status, body }) => {
            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(body["code"], "teammate_change", "{body}");
        }
        other => panic!("expected the teammate_change refusal, got {other:?}"),
    }
    let rules = read_rules(&h, &amy.key).await;
    assert!(rules.skill_scopes[0].skills[0].files[0]
        .text
        .contains("tag, then ship"));
    let replaced = crate::team_routes::skills::share_at(settings, &own, &request(true)).unwrap();
    assert_eq!(replaced.outcome, "updated");
    let listed = crate::team_routes::skills::shared_at(settings, &own).unwrap();
    assert!(listed.skills[0].teammate_change.is_none());
}
