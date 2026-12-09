// SPDX-License-Identifier: Apache-2.0
//! UX-SKILL-47: a plain change an AI tool on this computer saved for a skill
//! the person holds goes to every tool by itself, with Undo. Anything else
//! stays one question for each skill.

use super::tests::{fixture_skill_renderer, Fixture};
use crate::rulesync_registry as skills;
use std::fs;
use wenlan_types::rulesync_skill::{
    SaveSkillRequest, SavedSkillFile, SavedSkillScope, SkillProposal,
};

const NAME: &str = "muse-delegate";
const FIRST: &str = "Hand small jobs to a helper.\n";

fn request(body: &str, files: &[(&str, &str)]) -> SaveSkillRequest {
    SaveSkillRequest {
        name: NAME.into(),
        description: "Hand work to a helper.".into(),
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

fn skill_md(body: &str) -> String {
    let files = wenlan_core::rulesync_skill::uploaded_files(&request(body, &[])).unwrap();
    String::from_utf8(files[std::path::Path::new("SKILL.md")].clone()).unwrap()
}

/// A skill Wenlan holds and every tool has, as the owner's `muse-delegate`.
fn held() -> Fixture {
    let f = Fixture::new();
    f.adopt_from_plan();
    let original = format!(".claude/skills/{NAME}/SKILL.md");
    fs::create_dir_all(f.setup.home.join(&original).parent().unwrap()).unwrap();
    f.write(&original, &skill_md(FIRST));
    f.sync_with("");
    let (shared, _) =
        skills::share_tool_skills(&f.setup, vec![NAME.into()], fixture_skill_renderer);
    assert_eq!(shared.imported, [NAME], "{shared:?}");
    let synced = f.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    f
}

fn copy(f: &Fixture) -> String {
    f.text(&format!(".agents/skills/{NAME}/SKILL.md"))
}

fn pending(f: &Fixture) -> Vec<SkillProposal> {
    let enrolled = f.setup.enrolled_target_ids().unwrap();
    skills::pending_skill_reviews(&f.setup.data, &enrolled).unwrap()
}

fn flow(f: &Fixture) -> bool {
    skills::send_tool_edits(&f.setup, fixture_skill_renderer)
        .unwrap()
        .answered
}

fn lines(f: &Fixture) -> Vec<wenlan_types::rulesync::ToolChangeSentLine> {
    skills::sent_edit_lines(&f.setup.data).unwrap()
}

fn save(f: &Fixture, agent: &str, body: &str) {
    skills::propose_for_test(&f.setup, agent, &request(body, &[])).unwrap();
}

#[test]
fn ux_skill_47_five_stacked_saves_are_one_item_and_one_line() {
    let f = held();
    let bodies: Vec<String> = (1..=5).map(|n| format!("Hand job {n} to a helper.\n")).collect();
    let requests: Vec<_> = bodies.iter().map(|body| request(body, &[])).collect();
    let saves: Vec<_> = requests.iter().map(|request| ("wenlan-cli", request)).collect();
    skills::stack_for_test(&f.setup, &saves).unwrap();

    // Every listing sees one card for the skill.
    let waiting = pending(&f);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(
        skills::skill_proposal_ids(&f.setup.data).unwrap().len(),
        1
    );
    let queue = super::review_list::local_queue(&f.setup).unwrap();
    assert_eq!(queue.items.len(), 1, "{:?}", queue.items);

    // It goes on by itself, as one line.
    assert!(flow(&f));
    assert!(pending(&f).is_empty());
    assert!(!skills::has_pending_skill_reviews(&f.setup.data).unwrap());
    assert!(bodies.iter().any(|body| copy(&f).contains(body.as_str())));
    let listed = lines(&f);
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert!(listed[0].from_ai_tool && listed[0].name == NAME);
    // An AI tool's read of the list does not show it.
    let mut queue = super::review_list::local_queue(&f.setup).unwrap();
    queue.sent = listed;
    super::review_list::for_an_ai_tool(&mut queue);
    assert!(queue.sent.is_empty());
}

#[test]
fn ux_skill_47_undo_restores_the_oldest_text_and_the_undone_text_asks() {
    let f = held();
    let (one, two) = ("Hand job one to a helper.\n", "Hand job two to a helper.\n");
    save(&f, "wenlan-cli", one);
    assert!(flow(&f));
    assert!(copy(&f).contains(one));
    save(&f, "wenlan-cli", two);
    assert!(flow(&f));
    assert!(copy(&f).contains(two));
    let listed = lines(&f);
    assert_eq!(listed.len(), 1, "{listed:?}");

    skills::undo_sent_edit(&f.setup, &listed[0].id, fixture_skill_renderer).unwrap();
    assert!(copy(&f).contains(FIRST));
    assert!(lines(&f).is_empty());

    // The same text again is a question, however often it is saved.
    for body in [two, one, two] {
        save(&f, "wenlan-cli", body);
        assert!(!flow(&f));
        assert_eq!(pending(&f).len(), 1);
        assert!(copy(&f).contains(FIRST));
    }
    // A new text still goes on by itself.
    save(&f, "wenlan-cli", "Hand job three to a helper.\n");
    assert!(flow(&f));
    assert_eq!(pending(&f).len(), 0);
}

#[test]
fn ux_skill_47_two_tools_with_the_same_text_are_one_item() {
    let f = held();
    let body = "Hand job one to a helper.\n";
    save(&f, "codex", body);
    save(&f, "claude-code", body);
    let waiting = pending(&f);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert!(waiting[0].also_saved_by.is_empty());
    assert!(flow(&f));
    assert!(copy(&f).contains(body));
    assert_eq!(lines(&f).len(), 1);
}

#[test]
fn ux_skill_47_two_tools_with_different_text_are_one_question() {
    let f = held();
    save(&f, "codex", "Hand job one to a helper.\n");
    save(&f, "claude-code", "Hand job two to a helper.\n");
    let waiting = pending(&f);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].also_saved_by, ["codex"]);
    // The question shows what changes, not the whole text.
    assert!(waiting[0].files.iter().all(|file| file.diff.is_some()));
    assert!(waiting[0].changes.is_some());
    assert!(!flow(&f));
    assert_eq!(pending(&f).len(), 1);
    assert!(copy(&f).contains(FIRST));
    assert!(lines(&f).is_empty());
}

#[test]
fn ux_skill_47_a_web_save_stays_a_question() {
    let f = held();
    let registry = f.setup.home.join("registry");
    let md = skill_md("Hand job one to a helper.\n");
    skills::propose_web_skill(
        &f.setup,
        &registry,
        &Default::default(),
        NAME,
        "Claude web",
        |_| {
            Ok(skills::WebSkillCheck {
                skill_md: md.clone().into_bytes(),
                base_changed: false,
                base_conflict: false,
            })
        },
    )
    .unwrap();
    assert_eq!(pending(&f).len(), 1);
    assert!(!flow(&f));
    assert_eq!(pending(&f).len(), 1);
    assert!(copy(&f).contains(FIRST));
}

/// One refusal for each rare case that must stay a question.
#[test]
fn ux_skill_47_unsafe_saves_stay_questions() {
    let key = "Use Authorization: Bearer Z8sm1sFz7dJ5dKwS9E4nyP2g to call it.\n";
    let cases: [(&str, SaveSkillRequest); 5] = [
        (
            "a command",
            request("Run it:\n\n```sh\nrm -rf build\n```\n", &[]),
        ),
        ("a key", request(key, &[])),
        (
            "an added file",
            request(FIRST, &[("notes.md", "More notes.\n")]),
        ),
        (
            "a script",
            request("Run scripts/go.sh when done.\n", &[]),
        ),
        (
            "a command run by the tool",
            request("Today is !`date`.\n", &[]),
        ),
    ];
    for (what, request) in cases {
        let f = held();
        skills::propose_for_test(&f.setup, "wenlan-cli", &request).unwrap();
        assert!(!flow(&f), "{what} went on by itself");
        assert_eq!(pending(&f).len(), 1, "{what}");
        assert!(copy(&f).contains(FIRST), "{what}");
        assert!(lines(&f).is_empty(), "{what}");
    }
}

#[test]
fn ux_skill_47_a_new_skill_stays_a_question() {
    let f = held();
    let mut new = request("Do the new thing.\n", &[]);
    new.name = "brand-new".into();
    skills::propose_for_test(&f.setup, "wenlan-cli", &new).unwrap();
    assert!(!flow(&f));
    assert_eq!(pending(&f).len(), 1);
}
