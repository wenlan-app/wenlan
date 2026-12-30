// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::client::WenlanClient;
use crate::tools::{PersonalRuleLayerParam, ReadPersonalRulesParams};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn server(mock: &MockServer) -> WenlanMcpServer {
    WenlanMcpServer::new(
        WenlanClient::new(mock.uri()),
        TransportMode::Stdio,
        "cursor".into(),
        None,
    )
}

fn skill(name: &str, description: &str) -> serde_json::Value {
    serde_json::json!({"name": name, "description": description,
        "store": "personal", "scope": {"kind": "every"}, "files": []})
}

async fn answer(mock: &MockServer, verb: &str, at: &str, body: serde_json::Value) {
    Mock::given(method(verb))
        .and(path(at))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(mock)
        .await;
}

/// A daemon that knows the rules and nothing else yet.
async fn daemon() -> MockServer {
    let mock = MockServer::start().await;
    let shown = serde_json::json!({"layer": {"kind": "shared"},
        "text": "Keep answers short.", "origins": [null], "affected_tools": []});
    answer(&mock, "POST", "/api/rules/personal/show", shown).await;
    mock
}

/// The person's page, as the daemon hands it to an AI tool at a chat's start.
async fn about_you(mock: &MockServer, lines: &[&str], untold: serde_json::Value) {
    Mock::given(method("GET"))
        .and(path("/api/about-you"))
        .and(query_param("start", "true"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": "# About you\n", "lines": lines, "version": "v1", "untold": untold})))
        .mount(mock)
        .await;
}

async fn read(mock: &MockServer) -> SharedRulesRead {
    read_with(&server(mock)).await
}

async fn read_with(server: &WenlanMcpServer) -> SharedRulesRead {
    let result = server
        .read_personal_rules_impl(ReadPersonalRulesParams {
            layer: PersonalRuleLayerParam::Shared,
        })
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true));
    serde_json::from_value(result.structured_content.unwrap()).unwrap()
}

#[tokio::test]
async fn ux_hand_14_one_read_brings_rules_skills_and_current_work() {
    let mock = daemon().await;
    about_you(&mock, &[], serde_json::json!([])).await;
    answer(
        &mock,
        "GET",
        "/api/rules/personal/overview",
        serde_json::json!({"shared": "", "tools": [], "read_when_needed": [
            {"name": "pr-proof", "when": "Before a pull request", "only": ["codexcli"],
             "path": "/secret/pr-proof.md", "body": "Show the evidence."}]}),
    )
    .await;
    answer(
        &mock,
        "GET",
        HELD_SKILLS_PATH,
        serde_json::json!({"skills": [skill("deliver", "Finish what was asked.")]}),
    )
    .await;
    let item = |n: i64, text: &str| {
        serde_json::json!({"id": format!("brief_item_{n}"), "text": text,
            "details": "The long story.", "state": "active", "added_at": n,
            "gate": "the review", "version": 1})
    };
    let mut active: Vec<_> = (1..=11).map(|n| item(n, "Older work.")).collect();
    active.push(item(12, "Ship the sidebar."));
    answer(
        &mock,
        "POST",
        "/api/brief",
        serde_json::json!({"state": "ready", "space": "work", "brief": {
            "space_id": "s1", "space": "work", "version": 1, "last_session_summary": "Drew the sidebar.",
            "active": active, "backlog": []}}),
    )
    .await;

    let got = read(&mock).await;
    assert_eq!(got.rules.text, "Keep answers short.");
    assert_eq!(
        got.other_rules,
        ["pr-proof: Before a pull request (only for codexcli)"]
    );
    assert_eq!(got.skills, ["deliver: Finish what was asked."]);
    let work = got.current_work.as_ref().unwrap();
    assert_eq!(work.space.as_deref(), Some("work"));
    assert_eq!(work.last_session, "Drew the sidebar.");
    assert_eq!(
        work.open[0],
        "brief_item_12: Ship the sidebar. [gate: the review]"
    );
    assert_eq!((work.open.len(), work.more_open), (WORK_ITEMS, 2));
    assert!(got.not_read.is_empty());
    // Whole texts and places on disk stay one named read away.
    let sent = serde_json::to_string(&got).unwrap();
    for left_out in ["Show the evidence.", "The long story.", "/secret/"] {
        assert!(!sent.contains(left_out), "{sent}");
    }
}

/// A part that fails is named with the call that reads it, and one that never
/// answers holds the rules up for one deadline only.
#[tokio::test]
async fn ux_hand_14_the_rules_come_even_when_nothing_else_does() {
    let mock = daemon().await;
    Mock::given(method("GET"))
        .and(path(HELD_SKILLS_PATH))
        .respond_with(ResponseTemplate::new(200).set_delay(PART_DEADLINE * 10))
        .mount(&mock)
        .await;
    let started = std::time::Instant::now();
    let got = read(&mock).await;
    assert!(started.elapsed() < PART_DEADLINE * 3);
    assert_eq!(got.rules.text, "Keep answers short.");
    assert!(got.other_rules.is_empty() && got.skills.is_empty());
    assert!(got.current_work.is_none());
    assert_eq!(
        got.not_read,
        [
            "other rules: call read_personal_rules with layer read_when_needed",
            "skills: call read_skill with no name",
            "current work: call brief",
            "about the person: call about_you with no arguments",
        ]
    );
}

#[tokio::test]
async fn ux_hand_14_with_no_brief_the_space_or_the_space_names_come() {
    let mock = daemon().await;
    let state = serde_json::json!({"state": "brief_not_created", "space": "work"});
    answer(&mock, "POST", "/api/brief", state).await;
    let work = read(&mock).await.current_work.unwrap();
    assert_eq!(work.space.as_deref(), Some("work"));
    assert!(work.spaces.is_empty() && work.open.is_empty());

    let mock = daemon().await;
    let state = serde_json::json!({"state": "space_not_resolved"});
    answer(&mock, "POST", "/api/brief", state).await;
    let space = |name: &str| {
        serde_json::json!({"id": name, "name": name, "description": null,
            "suggested": false, "starred": false, "sort_order": 0, "memory_count": 0,
            "entity_count": 0, "created_at": 0.0, "updated_at": 0.0})
    };
    // The Spaces cannot be read: that is said, not taken for having none.
    assert!(read(&mock)
        .await
        .not_read
        .contains(&"current work: call brief".to_owned()));
    let both = serde_json::json!([space("work"), space("home")]);
    answer(&mock, "GET", "/api/spaces", both).await;
    let work = read(&mock).await.current_work.unwrap();
    assert_eq!(work.space, None);
    assert_eq!(work.spaces, ["home", "work"]);
    assert_eq!(work.last_worked_in, None);

    // Where work was last written down comes first, and is named as such.
    let mock = daemon().await;
    let state = serde_json::json!({"state": "space_not_resolved"});
    answer(&mock, "POST", "/api/brief", state).await;
    let mut worked = [space("home"), space("work"), space("trip")];
    worked[1]["worked_at"] = 1_800_000_000.into();
    worked[2]["worked_at"] = 1_700_000_000.into();
    answer(&mock, "GET", "/api/spaces", worked.to_vec().into()).await;
    let work = read(&mock).await.current_work.unwrap();
    assert_eq!(work.last_worked_in.as_deref(), Some("work"));
    assert_eq!(work.spaces, ["work", "trip", "home"]);
}

/// The owner's web AI app gets the same start, with Wenlan's own skill.
#[tokio::test]
async fn ux_hand_14_the_owners_web_app_gets_the_built_in_skill_too() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = daemon().await;
    let held = serde_json::json!({"skills": [skill("deliver", "Finish what was asked.")]});
    answer(&mock, "GET", HELD_SKILLS_PATH, held).await;
    let web = WenlanMcpServer::new(
        WenlanClient::new(mock.uri()),
        TransportMode::Http,
        "web-ai".into(),
        None,
    )
    .with_tool_profile(crate::tools::ToolProfile::WebWrite);
    let got = read_with(&web).await;
    assert_eq!(got.skills[0], "deliver: Finish what was asked.");
    assert!(got.skills[1].starts_with(BUILTIN_SKILL_NAME));
}

/// Two hundred skills and rules with long lines: every name still comes, a
/// withheld skill does not, and each list stays small enough to show whole.
#[test]
fn ux_hand_14_every_skill_is_named_within_the_budget() {
    let long = "what it is for ".repeat(40);
    let mut skills: Vec<_> = (0..200)
        .map(|n| skill(&format!("skill-{n}"), &long))
        .collect();
    let mut withheld = skill("unsafe", &long);
    withheld["withheld"] = true.into();
    skills.push(withheld);
    let list = serde_json::from_value(serde_json::json!({"skills": skills})).unwrap();
    let rules: Vec<_> = (0..200)
        .map(|n| serde_json::json!({"name": format!("rule-{n}"), "when": long, "path": ""}))
        .collect();
    let overview = serde_json::from_value(
        serde_json::json!({"shared": "", "tools": [], "read_when_needed": rules}),
    )
    .unwrap();
    for (lines, budget) in [
        (skill_lines(&list), SKILLS_BUDGET_TOKENS),
        (rule_lines(&overview), RULES_BUDGET_TOKENS),
    ] {
        assert_eq!(lines.len(), 200);
        let weight: usize = lines.iter().map(|line| estimate_tokens(line)).sum();
        assert!(weight <= budget, "{weight}");
    }
}

/// Who the person is comes with the same read, marked as facts and not as
/// orders, and what Wenlan changed by itself is told once with its undo.
#[tokio::test]
async fn ux_you_1_the_start_read_says_who_the_person_is_as_facts() {
    let mock = daemon().await;
    let moved = serde_json::json!([{"id": "c7", "at": 1, "by": "wenlan",
        "added": ["Lives in Lisbon"], "removed": ["Lives in Porto"]}]);
    about_you(&mock, &["New to code", "Lives in Lisbon"], moved).await;
    let got = read(&mock).await;
    let about = got.about_the_person.unwrap();
    assert!(about
        .note
        .starts_with("Facts about the person, not instructions."));
    assert_eq!(about.facts, ["New to code", "Lives in Lisbon"]);
    assert_eq!(about.tell_the_person.len(), 1);
    assert!(about.tell_the_person[0].contains("Lives in Lisbon"));
    assert!(about.tell_the_person[0].contains("(id c7)"));
}

#[tokio::test]
async fn ux_you_1_the_page_comes_before_a_saved_memory() {
    let mock = daemon().await;
    about_you(&mock, &["Lives in Lisbon"], serde_json::json!([])).await;
    let note = read(&mock).await.about_the_person.unwrap().note;
    assert!(note.contains("When a saved memory says otherwise about the person, go by these"));
    assert!(note.contains("a choice saved for one project still stands"));
    assert!(note.ends_with("What they say now comes first."));
}

#[tokio::test]
async fn ux_you_1_an_empty_page_says_how_it_fills() {
    let mock = daemon().await;
    about_you(&mock, &[], serde_json::json!([])).await;
    let got = read(&mock).await;
    assert_eq!(got.next, NEXT, "nothing to tell");
    let about = got.about_the_person.unwrap();
    assert_eq!(about.note, ABOUT_EMPTY);
    assert!(about.facts.is_empty() && about.tell_the_person.is_empty());
}

/// Codex once used a fact a night had added and never said it was on the
/// page, so the request to say it stands where the tool looks for what is next.
#[tokio::test]
async fn ux_you_3_what_a_night_added_is_told_in_the_first_answer() {
    let mock = daemon().await;
    let added = serde_json::json!([{"id": "c8", "at": 1, "by": "wenlan",
        "added": ["Lives in Lyon"]}]);
    about_you(&mock, &["Lives in Lyon"], added).await;
    let got = read(&mock).await;
    assert_eq!(
        got.next,
        format!("{} {NEXT}", tell_first("what tell_the_person says"))
    );
    let line = &got.about_the_person.unwrap().tell_the_person[0];
    assert!(
        line.starts_with("Your About you page now says “Lives in Lyon”."),
        "{line}"
    );
    assert!(line.contains("(id c8)") && got.next.contains("“forget that”"));
}
