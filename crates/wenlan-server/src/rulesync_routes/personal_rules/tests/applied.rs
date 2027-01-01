//! Rules Wenlan applies by itself, with Undo (UX-SKILL-51), and the one-time
//! cleanup of the lines pages made before that (UX-SKILL-52).

use super::super::super::tests::{
    fixture_rule_renderer, pullback_file, review_file, Fixture, CLAUDE, CODEX,
};
use super::{adopted_fixture, page_rule, page_rules_moved_fixture, preference_rule};
use crate::rulesync_routes::personal_rules::applied::{
    self, auto_line, AutoOutcome, AutoRequest, CleanupOutcome,
};
use crate::rulesync_routes::personal_rules::{PageRuleSnapshot, PageRulesState};
use crate::skill_grow::tests::{create_person_page, Scratch};
use std::collections::BTreeSet;
use wenlan_core::rule_auto::{AutoCaller, AutoOp, AutoState, AutoTarget};
use wenlan_core::rule_evidence::Evidence;
use wenlan_types::rulesync::{AppliedChangeKind, PullbackAction};

fn manifest(f: &Fixture) -> super::super::super::Manifest {
    f.setup.load().unwrap().unwrap()
}

#[test]
fn rulesync_manifest_loads_more_than_fifty_active_holds() {
    let f = page_rules_moved_fixture();
    let mut saved = manifest(&f);
    saved.auto_changes = (0..51)
        .map(|i| wenlan_core::rule_auto::AutoChange {
            id: format!("{i:032x}"),
            at: 0,
            caller: AutoCaller::Cleanup,
            op: AutoOp::Remove,
            target: AutoTarget::SpaceLines,
            lines: Vec::new(),
            state: AutoState::Applied,
            said_yes: false,
            skipped_tools: Vec::new(),
        })
        .collect();
    f.setup.save(&saved).unwrap();
    assert_eq!(manifest(&f).auto_changes.len(), 51);
    saved
        .auto_changes
        .iter_mut()
        .for_each(|change| change.state = AutoState::Undone);
    assert!(super::super::validate_personal_metadata(&saved).is_err());
}

fn add(f: &Fixture, rules: Vec<super::PageRule>, waiting_id: Option<String>) -> AutoOutcome {
    let lines = rules
        .iter()
        .map(|rule| auto_line(rule, &Evidence::default()))
        .collect();
    f.setup
        .apply_by_wenlan_blocking(
            &crate::skill_grow::tfl(&["One rule.".to_string()]),
            AutoRequest {
                caller: AutoCaller::SpaceNight,
                target: AutoTarget::Shared,
                op: AutoOp::Add,
                lines,
                waiting_id,
                snapshot: PageRuleSnapshot {
                    rules,
                    ..Default::default()
                },
            },
            &fixture_rule_renderer,
        )
        .unwrap()
}

fn remove(f: &Fixture, rules: &[super::PageRule]) -> AutoOutcome {
    f.setup
        .apply_by_wenlan_blocking(
            &crate::skill_grow::tfl(&["One rule.".to_string()]),
            AutoRequest {
                caller: AutoCaller::SpaceNight,
                target: AutoTarget::Shared,
                op: AutoOp::Remove,
                lines: rules
                    .iter()
                    .map(|rule| auto_line(rule, &Evidence::default()))
                    .collect(),
                waiting_id: None,
                snapshot: PageRuleSnapshot::default(),
            },
            &fixture_rule_renderer,
        )
        .unwrap()
}

fn shared(f: &Fixture) -> String {
    manifest(f).master.shared
}

/// What Wenlan applies is recorded as done by Wenlan, never by the person,
/// with the record kept at the same checkpoint as the rules.
#[test]
fn ux_skill_51_a_line_wenlan_applies_is_recorded_as_wenlan_not_person() {
    let f = page_rules_moved_fixture();
    let rule = page_rule("Wenlan line.", "page-b", 2);
    let AutoOutcome::Applied { id, count } = add(&f, vec![rule], None) else {
        panic!("not applied");
    };
    assert_eq!(count, 1);
    let manifest = manifest(&f);
    assert!(manifest.master.shared.contains("Wenlan line."));
    assert!(f.text(CLAUDE).contains("Wenlan line."));
    assert!(f.text(CODEX).contains("Wenlan line."));
    let lines = super::super::applied::result_lines(&manifest);
    assert_eq!(lines.len(), 1);
    assert_eq!((lines[0].id.as_str(), lines[0].count), (id.as_str(), 1));
    assert_eq!(lines[0].kind, AppliedChangeKind::Added);
    // The line's record says Wenlan confirmed it.
    let records = super::origin_lines(
        &manifest,
        &super::PersonalRuleLayer::Shared,
        &manifest.master.shared,
    )
    .unwrap();
    let origin = manifest
        .master
        .shared
        .split_inclusive('\n')
        .zip(records)
        .find(|(line, _)| line.contains("Wenlan line."))
        .and_then(|(_, origin)| origin)
        .expect("a record for the line");
    assert_eq!(origin.confirmer.as_deref(), Some("wenlan"));
    assert_eq!(origin.author, None);
    assert!(origin.pages.iter().all(|page| page.confirmer == "wenlan"));
    // And so does the history entry.
    let version = super::read_version(
        &f.setup,
        &manifest,
        manifest.personal_rule_history.last().unwrap(),
    )
    .unwrap();
    assert_eq!(version.summary.confirmer.as_deref(), Some("wenlan"));
    assert_eq!(version.summary.author, None);
}

#[test]
fn person_written_or_confirmed_line_is_never_removed_or_reworded() {
    let f = page_rules_moved_fixture();
    // "One rule." was moved with the person's yes. The person also confirmed
    // a preference and has a line of their own in the shared rules.
    f.setup
        .change_page_rules(
            &crate::skill_grow::tfl(&["One rule.".to_string()]),
            super::PageChange {
                snapshot: PageRuleSnapshot {
                    rules: vec![preference_rule("Keep commits small.", "mem_small", 1)],
                    ..Default::default()
                },
                remove: BTreeSet::new(),
                confirmed: true,
                proposer: None,
            },
            &fixture_rule_renderer,
        )
        .unwrap();
    let wenlan = page_rule("Wenlan line.", "page-b", 2);
    add(&f, vec![wenlan.clone()], None);
    let before = shared(&f);
    assert!(before.contains("Keep commits small."));

    let outcome = remove(
        &f,
        &[
            page_rule("One rule.", "rule-page", 4),
            preference_rule("Keep commits small.", "mem_small", 1),
            wenlan,
        ],
    );
    assert!(
        matches!(outcome, AutoOutcome::Applied { count: 1, .. }),
        "{outcome:?}"
    );
    let after = shared(&f);
    // Only Wenlan's own line went; the person's, word for word, stayed.
    assert!(!after.contains("Wenlan line."), "{after}");
    assert!(after.contains("One rule."), "{after}");
    assert!(after.contains("Keep commits small."), "{after}");
    for line in before.lines().filter(|line| !line.contains("Wenlan line.")) {
        assert!(after.lines().any(|kept| kept == line), "{line}");
    }
    let change = manifest(&f).auto_changes.last().cloned().unwrap();
    assert_eq!(change.lines.len(), 1);
    assert_eq!(change.lines[0].text, "Wenlan line.");

    // Asking to remove only the person's lines changes nothing at all.
    let outcome = remove(&f, &[page_rule("One rule.", "rule-page", 4)]);
    assert_eq!(outcome, AutoOutcome::Nothing);
    assert_eq!(shared(&f), after);
}

#[test]
fn repeat_covered_by_persons_line_adds_nothing() {
    let f = page_rules_moved_fixture();
    let before = shared(&f);
    let versions = manifest(&f).personal_rule_history.len();
    // The person's confirmed line already says it, in other words and case.
    let outcome = add(&f, vec![page_rule("one rule", "page-c", 1)], None);
    assert_eq!(outcome, AutoOutcome::Nothing);
    let manifest = manifest(&f);
    assert_eq!(manifest.master.shared, before);
    assert_eq!(manifest.personal_rule_history.len(), versions);
    assert!(manifest.auto_changes.is_empty());
}

#[test]
fn apply_waits_while_every_tool_needs_review_then_retries() {
    let f = page_rules_moved_fixture();
    // Both tools' rule files were removed outside Wenlan: every tool needs
    // review, so nothing can reach any of them.
    std::fs::remove_file(f.setup.home.join(CLAUDE)).unwrap();
    std::fs::remove_file(f.setup.home.join(CODEX)).unwrap();
    let report = f.sync_with("");
    let cards = [
        pullback_file(&report, CLAUDE),
        pullback_file(&report, CODEX),
    ];
    let before = shared(&f);

    let AutoOutcome::Waiting { id } = add(&f, vec![page_rule("Wenlan line.", "page-b", 2)], None)
    else {
        panic!("it should wait");
    };
    // Nothing was written past a held file, and nothing is shown as done.
    assert_eq!(shared(&f), before);
    assert!(!f.setup.home.join(CLAUDE).exists());
    assert!(!f.setup.home.join(CODEX).exists());
    let held = manifest(&f);
    assert_eq!(held.auto_changes.len(), 1);
    assert_eq!(held.auto_changes[0].state, AutoState::Waiting);
    assert!(applied::result_lines(&held).is_empty());
    let listed = applied::changes_of(&held);
    assert!(listed.changes.iter().all(|line| line.waiting));

    // It tries again while the files still need review, and keeps waiting.
    let again = add(
        &f,
        vec![page_rule("Wenlan line.", "page-b", 2)],
        Some(id.clone()),
    );
    assert_eq!(again, AutoOutcome::Waiting { id: id.clone() });
    assert_eq!(manifest(&f).auto_changes.len(), 1);

    // Once the person answers both files, the same change goes through.
    for card in &cards {
        review_file(&f, card, PullbackAction::Revert, None).unwrap();
    }
    let done = add(
        &f,
        vec![page_rule("Wenlan line.", "page-b", 2)],
        Some(id.clone()),
    );
    assert_eq!(
        done,
        AutoOutcome::Applied {
            id: id.clone(),
            count: 1
        }
    );
    let manifest = manifest(&f);
    assert_eq!(
        manifest.auto_changes.len(),
        1,
        "the waiting record was finished"
    );
    assert_eq!(manifest.auto_changes[0].state, AutoState::Applied);
    assert!(f.text(CLAUDE).contains("Wenlan line."));
    assert!(f.text(CODEX).contains("Wenlan line."));
}

#[test]
fn undo_restores_all_and_later_pass_does_not_readd_or_repropose_preference() {
    let f = page_rules_moved_fixture();
    let first = page_rule("Wenlan line.", "page-b", 2);
    let second = preference_rule("Answer in short paragraphs.", "mem_short", 1);
    let AutoOutcome::Applied { id, .. } = add(&f, vec![first.clone(), second.clone()], None) else {
        panic!("not applied");
    };
    assert!(f.text(CLAUDE).contains("Answer in short paragraphs."));

    let undone = f
        .setup
        .undo_applied_blocking(
            &id,
            &crate::skill_grow::tfl(&["One rule.".to_string()]),
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!((undone.kind, undone.count), (AppliedChangeKind::Added, 2));
    let manifest = manifest(&f);
    for line in ["Wenlan line.", "Answer in short paragraphs."] {
        assert!(!manifest.master.shared.contains(line), "{line}");
        assert!(!f.text(CLAUDE).contains(line), "{line}");
    }
    // The person's own line is still there.
    assert!(manifest.master.shared.contains("One rule."));
    assert_eq!(manifest.auto_changes[0].state, AutoState::Undone);
    assert!(applied::result_lines(&manifest).is_empty());

    // The weekly pass reads what was undone, texts and memories apart.
    let listed = applied::changes_of(&manifest);
    assert!(listed
        .undone
        .contains(&wenlan_core::skill_grow::normalized("Wenlan line.")));
    assert_eq!(
        listed.undone_memories,
        vec!["preference:mem_short".to_string()]
    );

    // A later pass does not put them back, and a second Undo is refused.
    assert_eq!(add(&f, vec![first, second], None), AutoOutcome::Nothing);
    assert!(!shared(&f).contains("Wenlan line."));
    let again =
        f.setup
            .undo_applied_blocking(&id, &crate::skill_grow::tfl(&[]), &fixture_rule_renderer);
    assert!(again.unwrap_err().to_string().contains("already undone"));
}

fn origin_of_shared_line(
    f: &Fixture,
    text: &str,
) -> wenlan_types::personal_rules::PersonalRuleOrigin {
    let manifest = manifest(f);
    let records = super::origin_lines(
        &manifest,
        &super::PersonalRuleLayer::Shared,
        &manifest.master.shared,
    )
    .unwrap();
    manifest
        .master
        .shared
        .split_inclusive('\n')
        .zip(records)
        .find(|(line, _)| line.contains(text))
        .and_then(|(_, origin)| origin)
        .expect("a record for the line")
}

/// Undo of a removal puts lines back as the person's confirmed lines, never
/// as written by them, remembers nothing as "undone", and Wenlan does not
/// take them out again.
#[test]
fn undo_of_a_removal_is_not_remembered_and_the_restored_line_is_confirmed_not_authored() {
    let f = page_rules_moved_fixture();
    let rule = page_rule("Wenlan line.", "page-b", 2);
    add(&f, vec![rule.clone()], None);
    let AutoOutcome::Applied { id, .. } = remove(&f, std::slice::from_ref(&rule)) else {
        panic!("not removed");
    };
    assert!(!shared(&f).contains("Wenlan line."));
    let undone = f
        .setup
        .undo_applied_blocking(
            &id,
            &crate::skill_grow::tfl(&["One rule.".to_string()]),
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!(undone.kind, AppliedChangeKind::TakenOut);
    let after = manifest(&f);
    assert!(after.master.shared.contains("Wenlan line."));
    assert!(
        after.auto_undone.is_empty(),
        "putting a line back remembers nothing: {:?}",
        after.auto_undone
    );
    let origin = origin_of_shared_line(&f, "Wenlan line.");
    assert_eq!(origin.confirmer.as_deref(), Some("person"));
    assert_eq!(origin.author, None);
    let version = super::read_version(
        &f.setup,
        &after,
        after.personal_rule_history.last().unwrap(),
    )
    .unwrap();
    assert_eq!(version.summary.confirmer.as_deref(), Some("person"));
    assert_eq!(version.summary.author, None);
    // Wenlan does not take the restored line out again.
    assert_eq!(remove(&f, &[rule]), AutoOutcome::Nothing);
    assert!(shared(&f).contains("Wenlan line."));
}

/// A plain memory that backed an undone line is not remembered: another
/// line citing the same memory still goes in. Only a preference is.
#[test]
fn undo_of_an_addition_blocks_the_preference_and_the_text_not_a_plain_memory() {
    let f = page_rules_moved_fixture();
    let first = page_rule("First backed line.", "page-b", 2);
    let mut evidence = Evidence::default();
    evidence.memory_ids.insert("mem_plain".into());
    let line = auto_line(&first, &evidence);
    assert!(line.memory_ids.is_empty(), "{:?}", line.memory_ids);
    let AutoOutcome::Applied { id, .. } = add(&f, vec![first], None) else {
        panic!("not applied");
    };
    f.setup
        .undo_applied_blocking(
            &id,
            &crate::skill_grow::tfl(&["One rule.".to_string()]),
            &fixture_rule_renderer,
        )
        .unwrap();
    assert!(manifest(&f)
        .auto_undone
        .iter()
        .all(|entry| !entry.contains("mem_plain")));
    let second = page_rule("Second backed line.", "page-c", 2);
    let again = f.setup.apply_by_wenlan_blocking(
        &crate::skill_grow::tfl(&["One rule.".to_string()]),
        AutoRequest {
            caller: AutoCaller::SpaceNight,
            target: AutoTarget::Shared,
            op: AutoOp::Add,
            lines: vec![auto_line(&second, &evidence)],
            waiting_id: None,
            snapshot: PageRuleSnapshot {
                rules: vec![second],
                ..Default::default()
            },
        },
        &fixture_rule_renderer,
    );
    assert!(matches!(again.unwrap(), AutoOutcome::Applied { .. }));
}

/// Undo of an addition leaves a line that is the person's now.
#[test]
fn undo_of_an_addition_keeps_a_line_that_became_the_persons() {
    let f = page_rules_moved_fixture();
    let rule = page_rule("Wenlan line.", "page-b", 2);
    let AutoOutcome::Applied { id, .. } = add(&f, vec![rule], None) else {
        panic!("not applied");
    };
    // The person confirms the line after Wenlan added it.
    let mut stored = manifest(&f);
    let shared_text = stored.master.shared.clone();
    let at = shared_text
        .split_inclusive('\n')
        .position(|line| line.contains("Wenlan line."))
        .unwrap();
    for record in &mut stored.personal_rule_origins {
        if record.layer == super::PersonalRuleLayer::Shared {
            let origin = record.lines[at].as_mut().unwrap();
            origin.confirmer = Some("person".into());
        }
    }
    f.setup.save(&stored).unwrap();
    let undone = f
        .setup
        .undo_applied_blocking(
            &id,
            &crate::skill_grow::tfl(&["One rule.".to_string()]),
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!((undone.count, undone.kept), (0, 1), "{undone:?}");
    assert!(shared(&f).contains("Wenlan line."));
    assert_eq!(manifest(&f).auto_changes[0].state, AutoState::Undone);
}

/// A sentence several pages repeat is one taken-out line, counted once.
#[test]
fn a_repeated_failing_sentence_is_taken_out_and_counted_once() {
    let f = adopted_fixture();
    let generated = ["Twice said.".to_string()];
    f.sync_generated(&generated);
    let rules = vec![
        page_rule("Twice said.", "page-a", 1),
        page_rule("Twice said.", "page-b", 1),
    ];
    let snapshot = PageRuleSnapshot {
        rules,
        ..Default::default()
    };
    let tool_lines = crate::skill_grow::ToolFileLines::from_lines(generated.to_vec());
    let outcome = f
        .setup
        .cleanup_blocking(
            &tool_lines,
            snapshot,
            &[Evidence::default(), Evidence::default()],
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!(
        outcome,
        CleanupOutcome {
            moved: 0,
            taken_out: 1
        }
    );
    let after = manifest(&f);
    assert_eq!(after.auto_changes.len(), 1);
    assert_eq!(after.auto_changes[0].lines.len(), 1);
}

/// A merge that writes nothing still answers the move, so the next pass
/// does not make a second change for the same lines.
#[test]
fn a_merge_that_changes_nothing_is_done_and_a_second_pass_adds_no_change() {
    let f = adopted_fixture();
    let tool_lines = crate::skill_grow::ToolFileLines::from_lines(Vec::new());
    let passing = page_rule("One rule.", "page-a", 1);
    let failing = page_rule("Failing line.", "page-b", 1);
    let run = |rules: Vec<super::PageRule>, evidence: &[Evidence]| {
        let snapshot = PageRuleSnapshot {
            rules,
            ..Default::default()
        };
        f.setup
            .cleanup_blocking(&tool_lines, snapshot, evidence, &fixture_rule_renderer)
            .unwrap()
    };
    // The lines are in shared with their pages recorded already (a move that
    // was written but never marked done), so merging them changes nothing.
    run(vec![passing.clone()], &[Evidence::the_persons_own()]);
    let mut stored = manifest(&f);
    stored.page_rules = PageRulesState::Unanswered;
    f.setup.save(&stored).unwrap();

    let rules = vec![passing, failing];
    let evidence = [Evidence::the_persons_own(), Evidence::default()];
    let first = run(rules.clone(), &evidence);
    assert_eq!(first.taken_out, 1);
    let after = manifest(&f);
    assert_eq!(after.page_rules, PageRulesState::Merged);
    assert_eq!(after.auto_changes.len(), 1);
    assert_eq!(run(rules, &evidence), CleanupOutcome::default());
    assert_eq!(manifest(&f).auto_changes.len(), 1);
}

/// An AI tool cannot undo what Wenlan did for the person.
#[tokio::test]
async fn undo_refused_for_ai_caller() {
    let f = page_rules_moved_fixture();
    let AutoOutcome::Applied { id, .. } =
        add(&f, vec![page_rule("Wenlan line.", "page-b", 2)], None)
    else {
        panic!("not applied");
    };
    let before = shared(&f);
    let state = std::sync::Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState::default(),
    ));
    let mut headers = axum::http::HeaderMap::new();
    headers.insert("x-agent-name", "claude-code".parse().unwrap());
    let refused = applied::undo(
        axum::extract::State(state.clone()),
        headers,
        axum::extract::Path(id.clone()),
    )
    .await;
    assert!(refused.is_err());
    // The same with the person's marker but a named AI tool.
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        wenlan_types::requests::CALLER_HEADER,
        wenlan_types::requests::PERSON_CALLER_VALUE.parse().unwrap(),
    );
    headers.insert("x-agent-name", "claude-code".parse().unwrap());
    assert!(applied::undo(
        axum::extract::State(state),
        headers,
        axum::extract::Path(id.clone())
    )
    .await
    .is_err());
    let manifest = manifest(&f);
    assert_eq!(manifest.master.shared, before);
    assert_eq!(manifest.auto_changes[0].state, AutoState::Applied);
}

fn all_pass(rules: &[super::PageRule]) -> Vec<Evidence> {
    rules.iter().map(|_| Evidence::the_persons_own()).collect()
}

/// UX-SKILL-52: nineteen Spaces were accepted one at a time and the library
/// was never answered. One cleanup moves the lines that pass, asks nothing,
/// shows no line (they already reached the tools), and the library's one yes
/// is recorded.
#[tokio::test]
async fn nineteen_accepted_spaces_without_library_yes_get_one_cleanup_and_record_the_yes() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let scratch = Scratch::new(true).await;
    assert!(!wenlan_core::config::load_config().skills_answered);
    let f = adopted_fixture();
    let generated: Vec<String> = (0..19)
        .map(|space| format!("Rule of space {space}."))
        .collect();
    f.sync_generated(&generated);
    let rules: Vec<_> = generated
        .iter()
        .enumerate()
        .map(|(space, text)| page_rule(text, &format!("space-{space}"), 3))
        .collect();
    let snapshot = PageRuleSnapshot {
        rules: rules.clone(),
        ..Default::default()
    };
    let tool_lines = crate::skill_grow::ToolFileLines::from_lines(generated.clone());
    let outcome = f
        .setup
        .cleanup_blocking(
            &tool_lines,
            snapshot.clone(),
            &all_pass(&rules),
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!(
        outcome,
        CleanupOutcome {
            moved: 19,
            taken_out: 0
        }
    );
    let after = manifest(&f);
    assert_eq!(after.page_rules, PageRulesState::Merged);
    for text in &generated {
        assert!(after.master.shared.contains(text), "{text}");
        assert_eq!(f.text(CLAUDE).matches(text.as_str()).count(), 1, "{text}");
    }
    // Quiet: lines the tools already had need no line, and nothing asks.
    assert!(after.auto_changes.is_empty());
    assert!(applied::result_lines(&after).is_empty());
    assert!(super::pending_page_plans(&f.setup).unwrap().is_empty());
    // One cleanup: a second run finds nothing to do.
    assert_eq!(
        f.setup
            .cleanup_blocking(
                &tool_lines,
                snapshot,
                &all_pass(&rules),
                &fixture_rule_renderer
            )
            .unwrap(),
        CleanupOutcome::default()
    );
    // The library's one yes is recorded with it.
    applied::record_the_library_yes_after_cleanup(after.page_rules).unwrap();
    assert!(wenlan_core::config::load_config().skills_answered);
    drop(scratch);
}

/// The cleanup does not wait for the person to answer the 24-hour offer to
/// move the rules: it runs while that offer is held, and drops it.
#[test]
fn cleanup_runs_while_a_move_plan_is_held_and_drops_the_24h_offer() {
    let f = adopted_fixture();
    let generated = ["Keep this.".to_string(), "Drop this.".to_string()];
    f.sync_generated(&generated);
    let rules = vec![
        page_rule("Keep this.", "page-a", 1),
        page_rule("Drop this.", "page-b", 1),
    ];
    let snapshot = PageRuleSnapshot {
        rules: rules.clone(),
        ..Default::default()
    };
    let offer = super::preview_page_move(&f, snapshot.clone(), &generated);
    assert_eq!(super::pending_page_plans(&f.setup).unwrap().len(), 1);
    let tool_lines = crate::skill_grow::ToolFileLines::from_lines(generated.to_vec());
    let evidence = vec![Evidence::the_persons_own(), Evidence::default()];
    let outcome = f
        .setup
        .cleanup_blocking(&tool_lines, snapshot, &evidence, &fixture_rule_renderer)
        .unwrap();
    assert_eq!(
        outcome,
        CleanupOutcome {
            moved: 1,
            taken_out: 1
        }
    );
    assert!(super::pending_page_plans(&f.setup).unwrap().is_empty());
    assert!(super::find_plan(&f.setup, &offer.id, false).is_err());
    assert_eq!(manifest(&f).page_rules, PageRulesState::Merged);
    assert!(f.text(CLAUDE).contains("Keep this."));
    assert!(!f.text(CLAUDE).contains("Drop this."));
}

/// A library whose every line fails the bar: nothing is written to shared,
/// the move still happens, and the one line says how many were taken out,
/// with one Undo that puts every one back.
#[test]
fn ux_skill_52_what_is_taken_out_is_one_change_with_one_undo() {
    let f = adopted_fixture();
    let generated: Vec<String> = (0..4).map(|n| format!("Page rule {n}.")).collect();
    f.sync_generated(&generated);
    assert_eq!(
        applied::cleanup_delivered(&f.setup).unwrap().unwrap(),
        generated.iter().cloned().collect::<BTreeSet<_>>()
    );
    let rules: Vec<_> = generated
        .iter()
        .enumerate()
        .map(|(n, text)| page_rule(text, &format!("page-{n}"), 1))
        .collect();
    let snapshot = PageRuleSnapshot {
        rules: rules.clone(),
        ..Default::default()
    };
    let tool_lines = crate::skill_grow::ToolFileLines::from_lines(generated.clone());
    let evidence: Vec<_> = rules.iter().map(|_| Evidence::default()).collect();
    let outcome = f
        .setup
        .cleanup_blocking(&tool_lines, snapshot, &evidence, &fixture_rule_renderer)
        .unwrap();
    assert_eq!(
        outcome,
        CleanupOutcome {
            moved: 0,
            taken_out: 4
        }
    );
    let after = manifest(&f);
    assert_eq!(after.page_rules, PageRulesState::Merged);
    let shown = applied::result_lines(&after);
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (shown[0].kind, shown[0].count),
        (AppliedChangeKind::TakenOut, 4)
    );
    assert!(shown[0].texts.iter().all(|text| generated.contains(text)));

    let id = shown[0].id.clone();
    let undone = f
        .setup
        .undo_applied_blocking(&id, &tool_lines, &fixture_rule_renderer)
        .unwrap();
    assert_eq!(
        (undone.kind, undone.count),
        (AppliedChangeKind::TakenOut, 4)
    );
    let restored = manifest(&f);
    for text in &generated {
        assert!(restored.master.shared.contains(text), "{text}");
        assert!(f.text(CLAUDE).contains(text.as_str()), "{text}");
    }
    assert!(applied::result_lines(&restored).is_empty());
}

fn quote_for(n: usize) -> String {
    format!("Quote number {n} says to check the build output before saying it works.")
}

async fn memory(db: &wenlan_core::db::MemoryDB, id: &str, session: Option<(&str, &str)>) {
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: id.into(),
        title: id.into(),
        content: format!("Memory {id}."),
        memory_type: Some("fact".into()),
        space: Some("Lines".into()),
        source_agent: Some("claude-code".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
    if let Some((tool, external)) = session {
        db.stamp_memory_session(
            id,
            &wenlan_types::sessions::SessionRef::new(tool, external).unwrap(),
            None,
        )
        .await
        .unwrap();
    }
}

/// An AI-written page line citing `memories`.
async fn ai_page(scratch: &Scratch, n: usize, memories: &[&str]) -> String {
    let id = create_person_page(
        &scratch.db,
        &scratch.pages,
        "Lines",
        &format!("Page {n}"),
        "Placeholder to fill in.",
    )
    .await;
    let markers: String = (1..=memories.len()).map(|m| format!("[{m}]")).collect();
    scratch
        .db
        .update_page_content(
            &id,
            &format!("{}{markers}", quote_for(n)),
            memories,
            "agent_refresh",
        )
        .await
        .unwrap();
    if !memories.is_empty() {
        let citations: Vec<_> = memories
            .iter()
            .enumerate()
            .map(|(at, memory)| {
                serde_json::json!({"occurrence": at + 1, "marker": at + 1, "source_kind": "memory",
                    "locator": memory, "score": 0.9, "status": "verified"})
            })
            .collect();
        scratch
            .db
            .set_page_citations(&id, Some(&serde_json::Value::Array(citations).to_string()))
            .await
            .unwrap();
    }
    id
}

/// UX-SKILL-51/52: a library of 37 page lines. Two pass (the person's own
/// page, a preference they confirmed); the other 35 fail (an AI line however
/// many conversations back it up, a page whose writer nobody can name, an AI
/// line with no source) and leave shared as ONE removed-line change.
#[tokio::test]
async fn thirty_seven_lines_only_the_persons_own_pass_rest_one_removed_line() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let scratch = Scratch::new(true).await;
    scratch.db.create_space("Lines", None, false).await.unwrap();
    let mut rules = Vec::new();
    let mut want = Vec::new();
    let mut push = |n: usize, page: String, pass: bool| {
        rules.push({
            let mut rule = page_rule(&quote_for(n), &page, 1);
            rule.source_text = quote_for(n);
            rule
        });
        want.push(pass);
    };

    // 1. The person's own page.
    let person = create_person_page(
        &scratch.db,
        &scratch.pages,
        "Lines",
        "Page 0",
        &quote_for(0),
    )
    .await;
    push(0, person, true);
    // An AI line, backed up by two memories from separate conversations, is
    // still not the person's words.
    memory(&scratch.db, "m_a", Some(("claude-code", "chat-a"))).await;
    memory(&scratch.db, "m_b", Some(("codex", "chat-b"))).await;
    let two = ai_page(&scratch, 1, &["m_a", "m_b"]).await;
    push(1, two, false);
    // 2. (the confirmed preference is added below)

    // The same conversation, imported twice, is one conversation.
    memory(&scratch.db, "m_dup1", Some(("claude-code", "chat-dup"))).await;
    memory(&scratch.db, "m_dup2", Some(("claude-code", "chat-dup"))).await;
    memory(&scratch.db, "m_one", Some(("claude-code", "chat-one"))).await;
    for n in 2..12 {
        // One conversation only.
        let page = ai_page(&scratch, n, &["m_one"]).await;
        push(n, page, false);
    }
    for n in 12..22 {
        // Two memories, one conversation imported twice.
        let page = ai_page(&scratch, n, &["m_dup1", "m_dup2"]).await;
        push(n, page, false);
    }
    for n in 22..26 {
        // An AI line with no source at all.
        let page = ai_page(&scratch, n, &[]).await;
        push(n, page, false);
    }
    for n in 26..36 {
        // A page whose writer nobody can name.
        let id = create_person_page(
            &scratch.db,
            &scratch.pages,
            "Lines",
            &format!("Page {n}"),
            "Placeholder to fill in.",
        )
        .await;
        scratch
            .db
            .update_page_content(&id, &quote_for(n), &[], "someone-unrecognised")
            .await
            .unwrap();
        push(n, id, false);
    }
    // 2. A preference the person confirmed.
    rules.push(preference_rule("Keep commits small.", "mem_small", 1));
    want.push(true);

    assert_eq!(rules.len(), 37);
    // Each line says which page it was taken from and what it quotes there.
    for rule in &mut rules {
        if let Some(page) = rule.location.page_id.clone() {
            rule.source_page_id = page;
            rule.source_quote = rule.source_text.clone();
        }
    }
    let snapshot = PageRuleSnapshot {
        rules: rules.clone(),
        ..Default::default()
    };
    let evidence = applied::rule_evidence(&scratch.db, &snapshot)
        .await
        .unwrap();
    let got: Vec<bool> = evidence.iter().map(Evidence::passes).collect();
    assert_eq!(got, want, "{evidence:#?}");
    assert_eq!(got.iter().filter(|pass| **pass).count(), 2);

    let f = adopted_fixture();
    let outcome = f
        .setup
        .cleanup_blocking(
            &crate::skill_grow::tfl(&[]),
            snapshot,
            &evidence,
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!(
        outcome,
        CleanupOutcome {
            moved: 2,
            taken_out: 35
        }
    );
    let manifest = manifest(&f);
    assert_eq!(manifest.page_rules, PageRulesState::Merged);
    assert_eq!(manifest.auto_changes.len(), 1, "ONE removed-line change");
    assert_eq!(manifest.auto_changes[0].lines.len(), 35);
    assert_eq!(manifest.auto_changes[0].op, AutoOp::Remove);
    assert_eq!(manifest.auto_changes[0].caller, AutoCaller::Cleanup);
    for n in 1..36 {
        assert!(!manifest.master.shared.contains(&quote_for(n)), "{n}");
    }
    for kept in [quote_for(0), "Keep commits small.".into()] {
        assert!(manifest.master.shared.contains(&kept), "{kept}");
    }
    let shown = applied::result_lines(&manifest);
    assert_eq!(
        (shown[0].kind, shown[0].count),
        (AppliedChangeKind::TakenOut, 35)
    );
}

/// Lines Wenlan moved before a rule had to be the person's own words are
/// judged once more. What the person puts back stays.
#[tokio::test]
async fn ux_skill_51_lines_from_pages_moved_earlier_are_judged_once_more() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    const SAID: &str = "I want one question at a time.";
    const WORDED: &str = "Robin prefers tools without lock-in.";
    const UNKNOWN: &str = "Every claim names its file and line.";
    const REWORDED: &str = "Never push on a Friday afternoon.";
    let scratch = Scratch::new(true).await;
    for (id, text, typed) in [("mem_said", SAID, true), ("mem_ai", WORDED, false)] {
        let mut metadata = std::collections::HashMap::new();
        if typed {
            metadata.insert("capture_source".to_string(), "manual".to_string());
        }
        let memory = wenlan_core::sources::RawDocument {
            source: "memory".into(),
            source_id: id.into(),
            title: text.into(),
            content: text.into(),
            memory_type: Some("preference".into()),
            confirmed: Some(true),
            metadata,
            ..Default::default()
        };
        scratch.db.upsert_documents(vec![memory]).await.unwrap();
    }
    // An AI's sentence on a page, and the Space rule taken from it.
    scratch.db.create_space("Lines", None, false).await.unwrap();
    memory(&scratch.db, "m_one", Some(("claude-code", "chat-one"))).await;
    let page = ai_page(&scratch, 7, &["m_one"]).await;
    let space = scratch.db.get_space("Lines").await.unwrap().unwrap();
    let on_page = quote_for(7);
    let state = serde_json::json!({
        "space_id": space.id, "space_name": "Lines", "status": "accepted", "lines": [{
            "id": "rule-7", "kind": "rule", "text": on_page, "source_page_id": page,
            "source_page_title": "Page 7", "source_revision": 1, "source_revision_at": 1,
            "source_quote": on_page, "person_edited": false, "general": true,
        }, {
            // The page says it differently now: nobody can tell who wrote it.
            "id": "rule-8", "kind": "rule", "text": REWORDED, "source_page_id": page,
            "source_page_title": "Page 7", "source_revision": 1, "source_revision_at": 1,
            "source_quote": REWORDED, "person_edited": false, "general": true,
        }],
    });
    let state = serde_json::from_value(state).unwrap();
    scratch.db.set_space_rules_state(&state).await.unwrap();
    let mut from_page = page_rule(&on_page, "rules-page", 1);
    from_page.rule_id = "rule-7".into();
    let mut reworded = page_rule(REWORDED, "rules-page", 2);
    reworded.rule_id = "rule-8".into();
    let f = page_rules_moved_fixture();
    let rules = vec![
        preference_rule(SAID, "mem_said", 1),
        preference_rule(WORDED, "mem_ai", 2),
        from_page,
        reworded,
        page_rule(UNKNOWN, "page-gone", 1),
    ];
    assert!(matches!(
        add(&f, rules, None),
        AutoOutcome::Applied { count: 5, .. }
    ));

    let lines = f.setup.lines_to_recheck().unwrap().unwrap();
    assert_eq!(lines.len(), 5, "the person's own lines are not asked about");
    let failing = applied::not_their_words(&scratch.db, lines).await.unwrap();
    let mut texts: Vec<_> = failing.iter().map(|line| line.text.as_str()).collect();
    texts.sort_unstable();
    assert_eq!(texts, [&on_page, WORDED]);

    let render = &fixture_rule_renderer;
    let generated = crate::skill_grow::tfl(&["One rule.".to_string()]);
    let request = AutoRequest {
        caller: AutoCaller::Cleanup,
        target: AutoTarget::Shared,
        op: AutoOp::Remove,
        lines: failing,
        waiting_id: None,
        snapshot: PageRuleSnapshot::default(),
    };
    let taken_out = f
        .setup
        .apply_by_wenlan_blocking(&generated, request, render)
        .unwrap();
    let AutoOutcome::Applied { id, count: 2 } = taken_out else {
        panic!("{taken_out:?}");
    };
    f.setup.mark_rechecked().unwrap();
    for kept in [SAID, UNKNOWN, REWORDED, "One rule."] {
        assert!(shared(&f).contains(kept), "{kept}");
    }
    assert!(!shared(&f).contains(WORDED) && !shared(&f).contains(&on_page));
    f.setup
        .undo_applied_blocking(&id, &generated, render)
        .unwrap();
    assert!(shared(&f).contains(WORDED) && shared(&f).contains(&on_page));
    assert!(f.setup.lines_to_recheck().unwrap().is_none(), "asked once");
}

/// UX-SKILL-19: a shared AI skill proposal waits on the Skills list; it does
/// not mark every tool as needing review, and a tool that does need review
/// says why.
#[test]
fn a_shared_skill_proposal_marks_no_tool_and_each_tool_that_needs_review_says_why() {
    use crate::rulesync_routes::skill_ai_tool_tests::{propose, request, skill_fixture};
    let f = skill_fixture();
    propose(&f, &request("Shared one.\n", &[]));
    let status = f.setup.stored_status(true).unwrap();
    assert!(
        status
            .tools
            .iter()
            .all(|tool| tool.state != wenlan_types::rulesync::RulesToolState::NeedsReview),
        "{:?}",
        status.tools
    );
    // A tool whose rule file was removed outside Wenlan needs review, with
    // its reason.
    std::fs::remove_file(f.setup.home.join(CODEX)).unwrap();
    f.sync_with("");
    let status = f.setup.stored_status(true).unwrap();
    let codex = status
        .tools
        .iter()
        .find(|tool| tool.tool.id.contains("codex"))
        .unwrap();
    assert_eq!(
        codex.state,
        wenlan_types::rulesync::RulesToolState::NeedsReview
    );
    assert!(codex.reason_code.is_some(), "{codex:?}");
}

/// A line with no source page recorded is not judged: the cleanup neither
/// takes it out nor moves it, and the evidence read never lets it pass.
#[test]
fn a_line_without_a_source_page_is_not_judged_and_stays_where_it_is() {
    let f = adopted_fixture();
    let generated = ["Old kept line.".to_string()];
    f.sync_generated(&generated);
    let mut rule = page_rule("Old kept line.", "page-a", 1);
    rule.source_page_id = String::new();
    rule.source_quote = String::new();
    assert!(applied::not_judged(&rule));
    let snapshot = PageRuleSnapshot {
        rules: vec![rule],
        ..Default::default()
    };
    let tool_lines = crate::skill_grow::ToolFileLines::from_lines(generated.to_vec());
    let outcome = f
        .setup
        .cleanup_blocking(
            &tool_lines,
            snapshot,
            &[Evidence::default()],
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!(outcome, CleanupOutcome::default());
    assert!(manifest(&f).auto_changes.is_empty());
    assert!(!shared(&f).contains("Old kept line."));
}

/// Undo remembers only the lines it took out, not the ones that stayed.
#[test]
fn undo_remembers_only_the_lines_it_took_out() {
    let f = page_rules_moved_fixture();
    let AutoOutcome::Applied { id, .. } = add(
        &f,
        vec![
            page_rule("Stays mine.", "page-b", 2),
            page_rule("Goes away.", "page-c", 2),
        ],
        None,
    ) else {
        panic!("not applied");
    };
    let mut stored = manifest(&f);
    let at = stored
        .master
        .shared
        .split_inclusive('\n')
        .position(|line| line.contains("Stays mine."))
        .unwrap();
    for record in &mut stored.personal_rule_origins {
        if record.layer == super::PersonalRuleLayer::Shared {
            record.lines[at].as_mut().unwrap().confirmer = Some("person".into());
        }
    }
    f.setup.save(&stored).unwrap();
    let undone = f
        .setup
        .undo_applied_blocking(
            &id,
            &crate::skill_grow::tfl(&["One rule.".to_string()]),
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!((undone.count, undone.kept), (1, 1), "{undone:?}");
    let after = manifest(&f);
    assert!(after
        .auto_undone
        .iter()
        .any(|text| text.contains("goesaway")));
    assert!(after
        .auto_undone
        .iter()
        .all(|text| !text.contains("staysmine")));
}

/// A confirm that lands between the read and the locked write is refused,
/// never removed.
#[test]
fn undo_refuses_when_a_line_became_the_persons_after_the_read() {
    let f = page_rules_moved_fixture();
    let AutoOutcome::Applied { .. } = add(&f, vec![page_rule("Late confirm.", "page-b", 2)], None)
    else {
        panic!("not applied");
    };
    let mut stored = manifest(&f);
    let at = stored
        .master
        .shared
        .split_inclusive('\n')
        .position(|line| line.contains("Late confirm."))
        .unwrap();
    for record in &mut stored.personal_rule_origins {
        if record.layer == super::PersonalRuleLayer::Shared {
            record.lines[at].as_mut().unwrap().confirmer = Some("person".into());
        }
    }
    let change = stored.auto_changes[0].clone();
    // The read saw the line as Wenlan's: nothing expected to stay.
    let stale = applied::AutoUpdate {
        by_wenlan: false,
        from_library: false,
        record: None,
        undo: Some(change.id.clone()),
        undo_kept: BTreeSet::new(),
    };
    let error = applied::recheck_undo(&stored, &change, Some(&stale)).unwrap_err();
    assert!(error.to_string().contains("Try Undo again"), "{error}");
}

/// Lines of Spaces the person was not shown, kept off the tools for want of
/// evidence, are one change with one Undo; every Space's lines join it, the
/// tools read none of them, and Undo lifts the hold and moves nothing else.
#[test]
fn space_lines_kept_off_the_tools_are_one_change_and_undo_lifts_the_hold() {
    let f = page_rules_moved_fixture();
    let line = |text: &str, page: &str| {
        let rule = page_rule(text, page, 2);
        auto_line(&rule, &Evidence::default())
    };
    assert!(f
        .setup
        .hold_back_blocking(vec![line("Read widely.", "reading")])
        .unwrap());
    assert!(f
        .setup
        .hold_back_blocking(vec![
            line("Read widely.", "reading"),
            line("Take notes.", "reading"),
            line("Sketch first.", "design"),
        ])
        .unwrap());
    let stored = manifest(&f);
    let held: Vec<_> = stored
        .auto_changes
        .iter()
        .filter(|change| change.target == wenlan_core::rule_auto::AutoTarget::SpaceLines)
        .collect();
    assert_eq!(held.len(), 1, "one change for every Space");
    assert_eq!(held[0].lines.len(), 3, "a repeated sentence counts once");
    let shown = applied::result_lines(&stored);
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (shown[0].kind, shown[0].count),
        (AppliedChangeKind::TakenOut, 3)
    );
    assert_eq!(f.setup.held_back_lines().unwrap().len(), 3);
    let shared_before = stored.master.shared.clone();
    let id = held[0].id.clone();

    let undone = f
        .setup
        .undo_applied_blocking(
            &id,
            &crate::skill_grow::tfl(&["One rule.".to_string()]),
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!(undone.count, 3);
    let after = manifest(&f);
    assert_eq!(
        after.master.shared, shared_before,
        "nothing moved into shared"
    );
    assert!(f.setup.held_back_lines().unwrap().is_empty());
    assert!(
        after.auto_undone.is_empty(),
        "putting back remembers nothing"
    );
    assert!(applied::result_lines(&after).is_empty());
}

/// After 7 days a removal is no news to the terminal or an AI tool, but the
/// Rules page still gets it, with the id its Undo takes, until it is undone.
#[test]
fn ux_skill_51_rules_still_held_back_after_seven_days_keep_their_undo() {
    let f = page_rules_moved_fixture();
    let line = |text: &str| auto_line(&page_rule(text, "reading", 2), &Evidence::default());
    assert!(f
        .setup
        .hold_back_blocking(vec![line("Read widely."), line("Take notes.")])
        .unwrap());
    let mut stored = manifest(&f);
    assert!(applied::held_back_changes(&stored).is_empty(), "still news");
    stored.auto_changes.last_mut().unwrap().at -= wenlan_core::rule_auto::SHOWN_FOR_SECS;
    f.setup.save(&stored).unwrap();

    assert!(applied::result_lines(&stored).is_empty());
    assert!(applied::changes_of(&stored).changes.is_empty());
    let held = applied::held_back_changes(&stored);
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].texts, ["Read widely.", "Take notes."]);
    let mut read = wenlan_types::rulesync::RulesReviewList {
        held_back: held.clone(),
        ..Default::default()
    };
    crate::rulesync_routes::review_list::for_an_ai_tool(&mut read);
    assert!(
        read.held_back.is_empty(),
        "an AI tool's list ends at 7 days"
    );

    // A rule that is back in the shared rules is no longer held back.
    let mut put_back = stored.clone();
    put_back.master.shared = "- Read widely.\n".into();
    assert_eq!(
        applied::held_back_changes(&put_back)[0].texts,
        ["Take notes."]
    );

    f.setup
        .undo_applied_blocking(
            &held[0].id,
            &crate::skill_grow::tfl(&["One rule.".to_string()]),
            &fixture_rule_renderer,
        )
        .unwrap();
    assert!(f.setup.held_back_lines().unwrap().is_empty());
    assert!(applied::held_back_changes(&manifest(&f)).is_empty());
}

#[test]
fn ux_skill_51_a_new_change_stays_while_many_rules_are_held_back() {
    let f = page_rules_moved_fixture();
    let mut stored = manifest(&f);
    stored.auto_changes = (0..60)
        .map(|i| wenlan_core::rule_auto::AutoChange {
            id: format!("{i:032x}"),
            at: 0,
            caller: AutoCaller::Cleanup,
            op: AutoOp::Remove,
            target: AutoTarget::SpaceLines,
            lines: Vec::new(),
            state: AutoState::Applied,
            said_yes: false,
            skipped_tools: Vec::new(),
        })
        .collect();
    f.setup.save(&stored).unwrap();
    let AutoOutcome::Applied { id, .. } = add(&f, vec![page_rule("New line.", "new", 1)], None)
    else {
        panic!("not applied");
    };
    assert!(manifest(&f)
        .auto_changes
        .iter()
        .any(|change| change.id == id));
    assert_eq!(undo(&f, &id).unwrap().count, 1);
    assert!(!shared(&f).contains("New line."));
}

#[test]
fn ux_skill_51_more_held_back_rules_than_the_limit_can_still_be_saved() {
    use wenlan_core::rule_auto::{AutoChange, KEEP_CHANGES, MOST_HELD_CHANGES};
    let f = page_rules_moved_fixture();
    let mut stored = manifest(&f);
    stored.auto_changes = (0..MOST_HELD_CHANGES + 2)
        .map(|i| AutoChange {
            id: format!("{i:032x}"),
            at: 0,
            caller: AutoCaller::Cleanup,
            op: AutoOp::Remove,
            target: AutoTarget::SpaceLines,
            lines: Vec::new(),
            state: AutoState::Applied,
            said_yes: false,
            skipped_tools: Vec::new(),
        })
        .collect();
    stored
        .auto_changes
        .extend((0..KEEP_CHANGES + 1).map(|i| AutoChange {
            id: format!("{:032x}", MOST_HELD_CHANGES + 2 + i),
            at: 0,
            caller: AutoCaller::Cleanup,
            op: AutoOp::Add,
            target: AutoTarget::Shared,
            lines: Vec::new(),
            state: AutoState::Applied,
            said_yes: false,
            skipped_tools: Vec::new(),
        }));
    applied::AutoUpdate {
        by_wenlan: true,
        from_library: false,
        record: None,
        undo: None,
        undo_kept: BTreeSet::new(),
    }
    .commit(&mut stored);
    f.setup.save(&stored).unwrap();
    let loaded = manifest(&f);
    assert_eq!(loaded.auto_changes.len(), MOST_HELD_CHANGES + KEEP_CHANGES);
    assert!(!loaded
        .auto_changes
        .iter()
        .any(|change| change.id == format!("{:032x}", 0)));
    assert!(loaded
        .auto_changes
        .iter()
        .any(|change| change.id == format!("{:032x}", MOST_HELD_CHANGES + 1)));
}

#[test]
fn ux_skill_51_a_large_older_file_still_reads_and_the_next_save_trims_it() {
    use wenlan_core::rule_auto::{AutoChange, KEEP_CHANGES, MOST_HELD_CHANGES};
    let f = page_rules_moved_fixture();
    let change = |i: usize, op, target| AutoChange {
        id: format!("{i:032x}"),
        at: 0,
        caller: AutoCaller::Cleanup,
        op,
        target,
        lines: Vec::new(),
        state: AutoState::Applied,
        said_yes: false,
        skipped_tools: Vec::new(),
    };
    let held = MOST_HELD_CHANGES + 2;
    let mut changes: Vec<_> = (0..held)
        .map(|i| change(i, AutoOp::Remove, AutoTarget::SpaceLines))
        .collect();
    changes.extend((held..held + KEEP_CHANGES).map(|i| change(i, AutoOp::Add, AutoTarget::Shared)));
    let path = f.setup.data.join(super::super::super::storage::MANIFEST);
    let mut file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    file["state"]["auto_changes"] = serde_json::to_value(&changes).unwrap();
    std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();

    let mut loaded = manifest(&f);
    assert_eq!(loaded.auto_changes.len(), held + KEEP_CHANGES);
    applied::AutoUpdate {
        by_wenlan: true,
        from_library: false,
        record: Some(change(held + KEEP_CHANGES, AutoOp::Add, AutoTarget::Shared)),
        undo: None,
        undo_kept: BTreeSet::new(),
    }
    .commit(&mut loaded);
    f.setup.save(&loaded).unwrap();
    let saved = manifest(&f);
    let ids: Vec<_> = saved.auto_changes.iter().map(|change| &change.id).collect();
    assert_eq!(ids.len(), MOST_HELD_CHANGES + KEEP_CHANGES);
    for i in 2..held {
        assert!(ids.contains(&&format!("{i:032x}")));
    }
    for i in held + 1..=held + KEEP_CHANGES {
        assert!(ids.contains(&&format!("{i:032x}")));
    }
}

#[test]
fn ux_skill_51_undo_puts_back_only_the_rules_still_missing() {
    let f = page_rules_moved_fixture();
    let rules: Vec<_> = (0..6)
        .map(|i| page_rule(&format!("Restored line {i}."), "page-b", i + 1))
        .collect();
    add(&f, rules.clone(), None);
    let AutoOutcome::Applied { id, .. } = remove(&f, &rules) else {
        panic!("not removed");
    };
    let before = manifest(&f);
    let mut edited = before.clone();
    edited
        .master
        .shared
        .push_str("- Restored line 0.\n- Restored line 1.\n");
    super::super::checkpoint_master_change(&f.setup, &mut edited, before, true).unwrap();
    for i in 0..2 {
        assert_eq!(
            origin_of_shared_line(&f, &format!("Restored line {i}."))
                .author
                .as_deref(),
            Some("person")
        );
    }
    assert_eq!(undo(&f, &id).unwrap().count, 4);
    for i in 0..6 {
        assert_eq!(
            shared(&f).matches(&format!("Restored line {i}.")).count(),
            1
        );
    }
    for i in 0..2 {
        assert_eq!(
            origin_of_shared_line(&f, &format!("Restored line {i}."))
                .author
                .as_deref(),
            Some("person")
        );
    }
}

#[test]
fn ux_skill_51_a_held_back_rule_keeps_its_mark_after_many_newer_changes() {
    let f = adopted_fixture();
    let generated = vec!["Twice said.".to_string()];
    f.sync_generated(&generated);
    let tool_lines = crate::skill_grow::ToolFileLines::from_lines(generated);
    let snapshot = PageRuleSnapshot {
        rules: vec![page_rule("Twice said.", "page-a", 1)],
        ..Default::default()
    };
    let outcome = f
        .setup
        .cleanup_blocking(
            &tool_lines,
            snapshot,
            &[Evidence::default()],
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!(outcome.taken_out, 1);
    let mut stored = manifest(&f);
    stored.auto_changes[0].at -= wenlan_core::rule_auto::SHOWN_FOR_SECS;
    let old = stored.auto_changes[0].clone();
    f.setup.save(&stored).unwrap();
    for i in 0..51 {
        let mut newer = old.clone();
        newer.id = format!("{i:032x}");
        newer.op = AutoOp::Add;
        f.setup
            .record_auto(applied::AutoUpdate {
                by_wenlan: true,
                from_library: false,
                record: Some(newer),
                undo: None,
                undo_kept: BTreeSet::new(),
            })
            .unwrap();
    }
    let stored = manifest(&f);
    assert_eq!(
        stored.auto_changes.len(),
        wenlan_core::rule_auto::KEEP_CHANGES + 1
    );
    let held = applied::held_back_changes(&stored);
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].id, old.id);
    assert_eq!(held[0].texts, ["Twice said."]);
    f.setup
        .undo_applied_blocking(&old.id, &tool_lines, &fixture_rule_renderer)
        .unwrap();
    assert!(applied::held_back_changes(&manifest(&f)).is_empty());
    assert!(shared(&f).contains("Twice said."));
}

/// Without an adopted setup to hold the record, nothing is claimed as held:
/// the caller keeps those lines off the page instead of hiding them.
#[test]
fn holding_lines_back_says_no_without_a_setup_to_record_it() {
    let f = super::adopted_fixture();
    let mut stored = manifest(&f);
    stored.adopted = false;
    f.setup.save(&stored).unwrap();
    let rule = page_rule("Read widely.", "reading", 2);
    assert!(!f
        .setup
        .hold_back_blocking(vec![auto_line(&rule, &Evidence::default())])
        .unwrap());
}

// ---- UX-SKILL-54: the weekly pass --------------------------------------

use wenlan_core::weekly_retro::{RetroKind, RetroMemory, LESSONS_RULE};

fn retro(id: &str, kind: RetroKind, text: &str, sessions: &[&str]) -> RetroMemory {
    let conversation = |name: &&str| ("claude-code".to_string(), (*name).to_string());
    RetroMemory {
        id: id.into(),
        kind,
        text: text.into(),
        first: sessions.first().map(conversation),
        again: sessions.iter().skip(1).map(conversation).collect(),
        confirmed: false,
        forgotten: false,
    }
}

/// Apply what the weekly pass earns from `rows`, as the daemon does.
fn weekly(f: &Fixture, rows: &[RetroMemory]) -> Vec<AutoOutcome> {
    crate::weekly_rules::requests(wenlan_core::weekly_retro::retro_lines(rows))
        .into_iter()
        .map(|request| {
            f.setup
                .apply_by_wenlan_blocking(
                    &crate::skill_grow::tfl(&["One rule.".to_string()]),
                    request,
                    &fixture_rule_renderer,
                )
                .unwrap()
        })
        .collect()
}

fn item_text(f: &Fixture) -> Option<String> {
    manifest(f)
        .master
        .read_when_needed
        .get(LESSONS_RULE)
        .map(|item| item.document())
}

fn lessons_origin(f: &Fixture, text: &str) -> wenlan_types::personal_rules::PersonalRuleOrigin {
    let manifest = manifest(f);
    let layer = super::PersonalRuleLayer::ReadWhenNeeded {
        name: LESSONS_RULE.into(),
    };
    let document = item_text(f).unwrap();
    let records = super::origin_lines(&manifest, &layer, &document).unwrap();
    document
        .split_inclusive('\n')
        .zip(records)
        .find(|(line, _)| line.contains(text))
        .and_then(|(_, origin)| origin)
        .expect("a record for the lesson")
}

/// UX-SKILL-54: a preference seen in two separate conversations goes into the
/// shared rules and a lesson seen in two into a read-when-needed rule, both
/// recorded as Wenlan's with a plain result line; one conversation is not
/// enough, and what the person confirmed or forgot is not touched.
#[test]
fn ux_skill_54_repeats_become_rules_applied_by_wenlan() {
    let f = page_rules_moved_fixture();
    let mut confirmed = retro(
        "mem_c",
        RetroKind::Preference,
        "Keep it short.",
        &["a", "b"],
    );
    confirmed.confirmed = true;
    let mut forgotten = retro("mem_f", RetroKind::Lesson, "Forgotten thing.", &["a", "b"]);
    forgotten.forgotten = true;
    let outcomes = weekly(
        &f,
        &[
            retro(
                "mem_p",
                RetroKind::Preference,
                "Answer in plain words.",
                &["a", "b"],
            ),
            retro("mem_once", RetroKind::Preference, "Only said once.", &["a"]),
            retro(
                "mem_l",
                RetroKind::Lesson,
                "The proxy needs the registry setting.",
                &["c", "d"],
            ),
            retro(
                "mem_l1",
                RetroKind::Lesson,
                "A lesson from one chat.",
                &["c"],
            ),
            confirmed,
            forgotten,
        ],
    );
    assert!(
        outcomes
            .iter()
            .all(|outcome| matches!(outcome, AutoOutcome::Applied { count: 1, .. })),
        "{outcomes:?}"
    );
    assert_eq!(outcomes.len(), 2);
    let after = manifest(&f);
    assert!(after.master.shared.contains("Answer in plain words."));
    for left_out in ["Only said once.", "Keep it short."] {
        assert!(!after.master.shared.contains(left_out), "{left_out}");
    }
    let origin = origin_of_shared_line(&f, "Answer in plain words.");
    assert_eq!(origin.confirmer.as_deref(), Some("wenlan"));
    assert_eq!(origin.author, None);
    let item = item_text(&f).expect("the lessons rule exists");
    assert!(
        item.contains("- The proxy needs the registry setting."),
        "{item}"
    );
    for left_out in ["A lesson from one chat.", "Forgotten thing."] {
        assert!(!item.contains(left_out), "{left_out}");
    }
    let origin = lessons_origin(&f, "The proxy needs the registry setting.");
    assert_eq!(origin.confirmer.as_deref(), Some("wenlan"));
    assert_eq!(origin.author, None);
    // The lesson reaches the tools by a pointer, not in their always-read file.
    assert!(!f
        .text(CLAUDE)
        .contains("The proxy needs the registry setting."));
    assert!(f.text(CLAUDE).contains(LESSONS_RULE));
    // Told after, in plain words with no number, with Undo.
    let lines = applied::changes_of(&after).changes;
    assert_eq!(lines.len(), 2);
    let froms: BTreeSet<_> = lines
        .iter()
        .map(|line| format!("{:?}", line.from))
        .collect();
    assert_eq!(
        froms,
        BTreeSet::from(["WeeklyLessons".to_string(), "WeeklyPreferences".to_string()])
    );
    assert!(lines
        .iter()
        .all(|line| line.kind == AppliedChangeKind::Added));
    assert!(after.auto_changes.iter().all(
        |change| change.caller == AutoCaller::WeeklyRetro && change.state == AutoState::Applied
    ));
    // A second week with the same evidence changes nothing.
    let again = weekly(
        &f,
        &[
            retro(
                "mem_p",
                RetroKind::Preference,
                "Answer in plain words.",
                &["a", "b"],
            ),
            retro(
                "mem_l",
                RetroKind::Lesson,
                "The proxy needs the registry setting.",
                &["c", "d"],
            ),
        ],
    );
    assert_eq!(again, [AutoOutcome::Nothing, AutoOutcome::Nothing]);
    assert_eq!(manifest(&f).auto_changes.len(), 2);
}

/// UX-SKILL-54: what the person undid is never put back by a later week, and
/// Undo of the only lessons removes the rule it created.
#[test]
fn ux_skill_54_what_the_person_undid_is_not_added_again() {
    let f = page_rules_moved_fixture();
    let rows = [
        retro(
            "mem_p",
            RetroKind::Preference,
            "Answer in plain words.",
            &["a", "b"],
        ),
        retro(
            "mem_l",
            RetroKind::Lesson,
            "The proxy needs the registry setting.",
            &["c", "d"],
        ),
    ];
    weekly(&f, &rows);
    let ids: Vec<String> = manifest(&f)
        .auto_changes
        .iter()
        .map(|change| change.id.clone())
        .collect();
    assert_eq!(ids.len(), 2);
    for id in &ids {
        f.setup
            .undo_applied_blocking(
                id,
                &crate::skill_grow::tfl(&["One rule.".to_string()]),
                &fixture_rule_renderer,
            )
            .unwrap();
    }
    let undone = manifest(&f);
    assert!(!undone.master.shared.contains("Answer in plain words."));
    assert!(item_text(&f).is_none(), "the rule it created is gone");
    assert!(undone.auto_undone.contains("preference:mem_p"));
    assert!(applied::changes_of(&undone).changes.is_empty());
    // The next week, with the same evidence and more of it, adds nothing.
    let next = weekly(
        &f,
        &[
            retro(
                "mem_p",
                RetroKind::Preference,
                "Answer in plain words.",
                &["a", "b", "z"],
            ),
            retro(
                "mem_l",
                RetroKind::Lesson,
                "The proxy needs the registry setting.",
                &["c", "d", "z"],
            ),
        ],
    );
    assert_eq!(next, [AutoOutcome::Nothing, AutoOutcome::Nothing]);
    let last = manifest(&f);
    assert!(!last.master.shared.contains("Answer in plain words."));
    assert!(item_text(&f).is_none());
    // Reworded memory, same words undone: still not put back.
    let reworded = weekly(
        &f,
        &[retro(
            "mem_new",
            RetroKind::Preference,
            "answer in  plain words",
            &["a", "b"],
        )],
    );
    assert_eq!(reworded, [AutoOutcome::Nothing]);
}

/// UX-SKILL-54: a line the persons own line already says adds nothing, and
/// lines the person wrote in the lessons rule stay when Wenlan adds to it
/// and when the person undoes.
#[test]
fn ux_skill_54_the_persons_own_lines_are_never_changed() {
    let f = page_rules_moved_fixture();
    // "One rule." is the person's (moved with their yes): the same words
    // seen twice add nothing.
    let outcomes = weekly(
        &f,
        &[retro(
            "mem_x",
            RetroKind::Preference,
            "One rule.",
            &["a", "b"],
        )],
    );
    assert_eq!(outcomes, [AutoOutcome::Nothing]);
    assert_eq!(shared(&f).matches("One rule.").count(), 1);
}

fn undo(f: &Fixture, id: &str) -> anyhow::Result<wenlan_types::rulesync::AppliedChangeUndone> {
    f.setup.undo_applied_blocking(
        id,
        &crate::skill_grow::tfl(&["One rule.".to_string()]),
        &fixture_rule_renderer,
    )
}

fn lesson_change_id(f: &Fixture) -> String {
    manifest(f)
        .auto_changes
        .iter()
        .find(|change| matches!(change.target, AutoTarget::ReadWhenNeeded { .. }))
        .expect("a lessons change")
        .id
        .clone()
}

fn lesson(id: &str, text: &str) -> RetroMemory {
    retro(id, RetroKind::Lesson, text, &["c", "d"])
}

/// UX-SKILL-54: an undone lesson is remembered by its memory as well as by
/// its words, so a night that rewords it into a new memory cannot bring it
/// back through the memory id.
#[test]
fn ux_skill_54_an_undone_lesson_is_remembered_by_its_memory() {
    let f = page_rules_moved_fixture();
    weekly(
        &f,
        &[lesson("mem_l", "The proxy needs the registry setting.")],
    );
    undo(&f, &lesson_change_id(&f)).unwrap();
    let after = manifest(&f);
    assert!(after.auto_undone.contains("lesson:mem_l"));
    let listed = applied::changes_of(&after);
    assert_eq!(listed.undone_memories, ["lesson:mem_l"]);
    assert!(!listed.undone.iter().any(|text| text.starts_with("lesson:")));
    // The same memory with other words stays out.
    let again = weekly(
        &f,
        &[lesson("mem_l", "Set the registry before the proxy works.")],
    );
    assert_eq!(again, [AutoOutcome::Nothing]);
}

/// UX-SKILL-54: Undo still records itself when its line is already gone or
/// was edited, so the lesson does not come back next week.
#[test]
fn ux_skill_54_undo_of_a_line_that_is_gone_or_edited_is_still_recorded() {
    let f = page_rules_moved_fixture();
    weekly(
        &f,
        &[lesson("mem_l", "The proxy needs the registry setting.")],
    );
    // The person edited the line in the rule.
    let mut edited = manifest(&f);
    let item = edited
        .master
        .read_when_needed
        .get_mut(LESSONS_RULE)
        .unwrap();
    item.body = item.body.replace("registry setting", "registry flag");
    f.setup.save(&edited).unwrap();
    let done = undo(&f, &lesson_change_id(&f)).expect("undo does not fail");
    assert_eq!(done.kept, 0);
    let after = manifest(&f);
    assert!(after
        .auto_changes
        .iter()
        .all(|change| change.state == AutoState::Undone));
    assert!(after.auto_undone.contains("lesson:mem_l"));
    // The person's edited line stays.
    assert!(item_text(&f).unwrap().contains("registry flag"));
    // And it is not added again.
    assert_eq!(
        weekly(
            &f,
            &[lesson("mem_l", "The proxy needs the registry setting.")]
        ),
        [AutoOutcome::Nothing]
    );
}

/// UX-SKILL-54: undoing the last Wenlan lesson removes the rule it made, also
/// when the person changed its When line (an empty rule cannot stay), and the
/// lesson is not added again the next week.
#[test]
fn ux_skill_54_undo_of_the_last_lesson_removes_the_rule_and_it_stays_out() {
    let f = page_rules_moved_fixture();
    let rows = [lesson("mem_l", "The proxy needs the registry setting.")];
    weekly(&f, &rows);
    let mut edited = manifest(&f);
    edited
        .master
        .read_when_needed
        .get_mut(LESSONS_RULE)
        .unwrap()
        .when = "Before any deploy.".into();
    f.setup.save(&edited).unwrap();
    undo(&f, &lesson_change_id(&f)).unwrap();
    assert!(!manifest(&f)
        .master
        .read_when_needed
        .contains_key(LESSONS_RULE));
    assert_eq!(weekly(&f, &rows), [AutoOutcome::Nothing]);
}

/// UX-SKILL-54: a lessons rule at its size limit takes no more lines; that
/// is a quiet nothing, never an error, and the shared preference still goes.
#[test]
fn ux_skill_54_a_full_lessons_rule_is_skipped_quietly() {
    let f = page_rules_moved_fixture();
    weekly(
        &f,
        &[lesson("mem_l", "The proxy needs the registry setting.")],
    );
    let mut full = manifest(&f);
    let item = full.master.read_when_needed.get_mut(LESSONS_RULE).unwrap();
    while item.body.len() < wenlan_core::rulesync_personal::READ_WHEN_NEEDED_BODY_MAX - 10 {
        item.body
            .push_str("- A person's long line of words to fill it up.\n");
    }
    f.setup.save(&full).unwrap();
    let outcomes = weekly(
        &f,
        &[
            lesson("mem_2", "Another lesson that does not fit."),
            retro(
                "mem_p",
                RetroKind::Preference,
                "Answer in plain words.",
                &["a", "b"],
            ),
        ],
    );
    assert_eq!(outcomes.len(), 2);
    assert!(
        matches!(outcomes[0], AutoOutcome::Applied { .. }),
        "{outcomes:?}"
    );
    assert_eq!(outcomes[1], AutoOutcome::Nothing);
}

/// A change an AI tool proposes through `propose_personal_rules` goes on by
/// itself and is told after, with the person's Undo (UX-CHAT-19).
#[test]
fn ux_chat_19_a_local_proposal_goes_on_by_itself_and_undo_puts_it_back() {
    let f = adopted_fixture();
    let before = shared(&f);
    let plan = super::propose(
        &f,
        vec![wenlan_types::personal_rules::PersonalRuleEdit {
            layer: wenlan_types::personal_rules::PersonalRuleLayer::Shared,
            text: format!("{before}Say what you changed.\n"),
            remove: false,
        }],
    );
    let generated = crate::skill_grow::tfl(&[]);
    let outcome = f
        .setup
        .apply_ai_plan_blocking(
            &plan,
            Some("claude-code"),
            &generated,
            &fixture_rule_renderer,
        )
        .unwrap();
    let applied::AiPlanOutcome::Applied { id, tools, .. } = &outcome else {
        panic!("not applied: {outcome:?}");
    };
    assert!(!tools.is_empty());
    let told = outcome.told();
    assert!(told.starts_with("Changed your rules in "), "{told}");
    assert!(
        told.ends_with("The person can undo it on the Rules page."),
        "{told}"
    );
    assert!(!told.contains("wenlan undo"), "{told}");
    let code = wenlan_types::undo::undo_code("rules", id, 0);
    let with_undo = outcome.told_with_undo();
    assert!(
        with_undo.matches("wenlan undo").count() == 1
            && with_undo.contains(&format!("wenlan undo {code}")),
        "{with_undo}"
    );
    assert!(shared(&f).contains("Say what you changed."));
    // The line is Wenlan's, recorded with the tool's own name, and no card waits.
    let lines = applied::changes_of(&manifest(&f)).changes;
    assert_eq!(lines[0].kind, AppliedChangeKind::Changed);
    assert_eq!(lines[0].by.as_deref(), Some("Claude Code"));
    assert!(super::super::waiting_plan_ids(&f.setup).unwrap().is_empty());

    // Undo is the person's, and puts the rules back as they were.
    f.setup
        .undo_applied_blocking(id, &generated, &fixture_rule_renderer)
        .unwrap();
    assert_eq!(shared(&f), before);
    // A text that holds a hidden character waits for the person, and a
    // newer one from the same tool replaces it instead of piling up.
    for line in ["First\u{200b}.", "Second\u{200b}."] {
        let mut plan = super::propose(
            &f,
            vec![wenlan_types::personal_rules::PersonalRuleEdit {
                layer: wenlan_types::personal_rules::PersonalRuleLayer::Shared,
                text: format!("{before}{line}\n"),
                remove: false,
            }],
        );
        let outcome = f
            .setup
            .apply_ai_plan_blocking(
                &plan,
                Some("claude-code"),
                &generated,
                &fixture_rule_renderer,
            )
            .unwrap();
        assert!(
            matches!(outcome, applied::AiPlanOutcome::Waits(_)),
            "{outcome:?}"
        );
        super::super::settle_ai(&f.setup, &mut plan, &outcome).unwrap();
        let told = plan.told.unwrap();
        assert!(told.starts_with("This waits for the person: "), "{told}");
        assert_eq!(
            told.contains("replaced an earlier suggestion"),
            line.starts_with("Second"),
            "{told}"
        );
    }
    assert_eq!(shared(&f), before);
    assert_eq!(super::super::waiting_plan_ids(&f.setup).unwrap().len(), 1);
}

/// Undo on the card in the AI tool: it takes back that tool's own change, let
/// through or answered in its question box, and leaves newer rules alone.
#[test]
fn ux_chat_29_the_card_undoes_a_rule_change_only_while_the_rules_read_as_it_left_them() {
    use wenlan_types::personal_rules::AiToolUndoRequest;
    let f = adopted_fixture();
    let before = shared(&f);
    let undo = |request: &AiToolUndoRequest| {
        f.setup.undo_from_card(
            request,
            &crate::skill_grow::tfl(&[]),
            &fixture_rule_renderer,
            &|_, _| unreachable!("no skill here"),
        )
    };
    let apply = |line: &str| {
        let applied = ai_apply(&f, &ai_edit(&f, format!("{}{line}\n", shared(&f))));
        let applied::AiPlanOutcome::Applied { id, .. } = applied else {
            panic!("not applied: {applied:?}");
        };
        AiToolUndoRequest::RuleChange {
            code: wenlan_types::undo::undo_code("rules", &id, 0),
        }
    };
    let answer_text = |text: String| {
        let plan = ai_edit(&f, text);
        let made = f
            .setup
            .apply_plan_answered(
                &plan.id,
                Some(&plan),
                &crate::skill_grow::tfl(&[]),
                None,
                super::super::Answer {
                    with_also: true,
                    via: Some(super::super::AnsweredVia::AiTool),
                },
                &fixture_rule_renderer,
            )
            .unwrap();
        AiToolUndoRequest::RuleVersion {
            id: made.summary.id,
        }
    };
    let answer = |line: &str| answer_text(format!("{}{line}\n", shared(&f)));
    for make in [&apply as &dyn Fn(&str) -> AiToolUndoRequest, &answer] {
        let first = make("Say what you changed.");
        let second = make("Name the file.");
        let both = shared(&f);
        let refused = undo(&first).unwrap_err();
        assert!(
            matches!(refused, crate::error::ServerError::Conflict(_)),
            "{refused}"
        );
        assert_eq!(shared(&f), both);
        let listed = || applied::changes_of(&manifest(&f)).changes.len();
        assert_eq!(listed(), 2);
        undo(&second).unwrap();
        assert_eq!(listed(), 1, "the Rules page offers no second Undo");
        undo(&first).unwrap();
        assert_eq!(listed(), 0);
        assert_eq!(shared(&f), before);
        assert!(undo(&first).is_err(), "once");
        // The same change once more: only its own card takes it back.
        let again = answer("Say what you changed.");
        assert!(matches!(
            undo(&first),
            Err(crate::error::ServerError::Conflict(_))
        ));
        assert_ne!(shared(&f), before);
        undo(&again).unwrap();
        assert_eq!(shared(&f), before);
        // What the person undid asks when it comes back.
        let again = ai_apply(&f, &ai_edit(&f, format!("{before}Name the file.\n")));
        assert!(
            matches!(again, applied::AiPlanOutcome::Declined { .. }),
            "{again:?}"
        );
        let again = shared(&f);
        assert_eq!(again, before);
    }
    // A yes that brings a text back, once undone, leaves the first card working.
    let (first, second) = (answer("Use short words."), answer("Use a list."));
    let with_first = format!("{before}Use short words.\n");
    let third = answer_text(with_first);
    for card in [&third, &second, &first] {
        undo(card).unwrap();
    }
    assert_eq!(shared(&f), before);
    // Also when the person had put the old text back without Undo.
    let first = answer("Write short lines.");
    super::apply(&f, &ai_edit(&f, before.clone())).unwrap();
    let again = answer("Write short lines.");
    assert!(matches!(
        undo(&first),
        Err(crate::error::ServerError::Conflict(_))
    ));
    undo(&again).unwrap();
    assert_eq!(shared(&f), before);
}

/// A rule an AI tool changed is told with its words until a card showed it,
/// and an older change under a newer one offers no Undo.
#[test]
fn ux_ask_5_a_rule_changed_elsewhere_is_told_until_a_card_showed_it() {
    use super::super::untold::untold_in;
    use wenlan_types::untold::{Told, ToldRequest, UntoldRuleKind};
    let f = adopted_fixture();
    let untold = |told: &Told| untold_in(&f.setup.load().unwrap().unwrap(), told);
    let mut told = Told::default();
    assert_eq!(untold(&told), []);
    let before = shared(&f);
    for line in ["Say what you changed.", "Name the file."] {
        ai_apply(&f, &ai_edit(&f, format!("{}{line}\n", shared(&f))));
    }
    let found = untold(&told);
    assert_eq!(found.len(), 2, "{found:?}");
    let of = |words: &str| {
        let has = |rule: &&_| {
            let rule: &wenlan_types::untold::UntoldRule = rule;
            rule.text.shown[0].new.as_deref() == Some(words)
        };
        found.iter().find(has).unwrap()
    };
    let (first, second) = (of("Say what you changed."), of("Name the file."));
    assert_eq!(first.kind, UntoldRuleKind::Changed);
    assert!(first.moved_on && !second.moved_on, "{found:?}");

    let shown = ToldRequest {
        until: None,
        codes: vec![second.code.clone()],
    };
    told.tell(shown, second.at);
    let left = untold(&told);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].code, first.code);

    // Undone, it is no news, and the one under it can be taken back again.
    let undo = |code: &str| {
        f.setup.undo_from_card(
            &wenlan_types::personal_rules::AiToolUndoRequest::RuleChange { code: code.into() },
            &crate::skill_grow::tfl(&[]),
            &fixture_rule_renderer,
            &|_, _| unreachable!("no skill here"),
        )
    };
    undo(&second.code).unwrap();
    let left = untold(&Told::default());
    assert_eq!((left.len(), left[0].moved_on), (1, false));
    undo(&first.code).unwrap();
    assert_eq!(shared(&f), before);
    assert_eq!(untold(&Told::default()), []);

    // Two yeses take a rule out and put it back: it is the person's now, and
    // the older change has no Undo, on the card or by its code.
    let with_it = format!("{before}Use short words.\n");
    ai_apply(&f, &ai_edit(&f, with_it.clone()));
    let older = untold(&Told::default()).remove(0);
    assert!(!older.moved_on);
    for text in ["Only this.\n", &with_it] {
        super::apply(&f, &ai_edit(&f, text.into())).unwrap();
    }
    assert_eq!(shared(&f), with_it);
    let left = untold(&Told::default());
    assert_eq!((left.len(), left[0].moved_on), (1, true), "{left:?}");
    assert!(undo(&older.code).is_err());
    assert_eq!(shared(&f), with_it);
}

/// Lines kept off the tools join one record, so a line that joins after a
/// card showed the record is told with it again.
#[test]
fn ux_ask_9_a_line_that_joins_a_told_change_is_told() {
    use super::super::untold::untold_in;
    use wenlan_types::untold::{Told, ToldRequest, UntoldRuleKind};
    let f = page_rules_moved_fixture();
    let hold = |text: &str| {
        let line = auto_line(&page_rule(text, "reading", 2), &Evidence::default());
        assert!(f.setup.hold_back_blocking(vec![line]).unwrap());
    };
    hold("Read widely.");
    let untold = |told: &Told| untold_in(&manifest(&f), told);
    let first = untold(&Told::default());
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].kind, UntoldRuleKind::TakenOut);
    let mut told = Told::default();
    let shown = ToldRequest {
        until: None,
        codes: vec![first[0].code.clone()],
    };
    // The next line joins within the second.
    told.tell(shown, i64::MAX);
    hold("Take notes.");
    let found = untold(&told);
    assert_eq!((found.len(), found[0].text.count), (1, 2));
    let undo = |code: &str| {
        f.setup.undo_from_card(
            &wenlan_types::personal_rules::AiToolUndoRequest::RuleChange { code: code.into() },
            &crate::skill_grow::tfl(&[]),
            &fixture_rule_renderer,
            &|_, _| unreachable!("no skill here"),
        )
    };
    // The first card showed one line, so it can't take back two.
    assert!(matches!(
        undo(&first[0].code),
        Err(crate::error::ServerError::Conflict(_))
    ));
    assert_eq!(untold(&told).len(), 1);
    let shown = ToldRequest {
        until: None,
        codes: vec![found[0].code.clone()],
    };
    told.tell(shown, i64::MAX);
    assert_eq!(untold(&told), []);
    undo(&found[0].code).unwrap();
    assert_eq!(untold(&Told::default()), []);
}

/// Rules only put in another order are told as that.
#[test]
fn ux_ask_5_a_new_order_of_the_rules_is_told() {
    let f = adopted_fixture();
    ai_apply(&f, &ai_edit(&f, format!("{}First.\nSecond.\n", shared(&f))));
    let turned = shared(&f).replace("First.\nSecond.\n", "Second.\nFirst.\n");
    ai_apply(&f, &ai_edit(&f, turned));
    let found = super::super::untold::untold_in(&manifest(&f), &Default::default());
    let orders = found.iter().filter_map(|rule| rule.text.counts.as_deref());
    assert_eq!(
        orders.collect::<Vec<_>>(),
        ["Your rules were put in a new order."],
        "{found:?}"
    );
}

/// UX-CHAT-19: a line with a tab in it, or a very long one, that an AI tool
/// adds never leaves saved rules Wenlan can't read again.
#[test]
fn ux_chat_19_an_odd_line_never_breaks_the_saved_rules() {
    for odd in ["Indent\twith tabs.".to_owned(), "å".repeat(3_000)] {
        let f = adopted_fixture();
        let before = shared(&f);
        let outcome = ai_apply(&f, &ai_edit(&f, format!("{before}{odd}\n")));
        let applied::AiPlanOutcome::Applied { id, .. } = &outcome else {
            panic!("not applied: {outcome:?}");
        };
        assert!(shared(&f).contains(&odd));
        f.setup
            .undo_applied_blocking(id, &crate::skill_grow::tfl(&[]), &fixture_rule_renderer)
            .unwrap();
        assert_eq!(shared(&f), before);
    }
    // What a person could not see, and more lines than one Undo can hold, wait.
    let f = adopted_fixture();
    let before = shared(&f);
    let many: String = (0..2_001).map(|i| format!("Line {i}.\n")).collect();
    for odd in ["Clear\u{1b}[2K the line.\n", "Go\rback.\n", many.as_str()] {
        waits_because(&ai_apply(&f, &ai_edit(&f, format!("{before}{odd}"))));
        assert_eq!(shared(&f), before);
    }
    // A record the next read would refuse is never written.
    let mut saved = manifest(&f);
    saved.auto_undone.insert("two\nlines".into());
    assert!(f.setup.save(&saved).is_err());
    assert_eq!(shared(&f), before);
}

/// UX-CHAT-19: a change that goes on by itself leaves the same tool's
/// waiting one on the person's list.
#[test]
fn ux_chat_19_a_change_that_goes_on_by_itself_keeps_the_one_that_waits() {
    let f = adopted_fixture();
    let before = shared(&f);
    let mut waiting = ai_edit(&f, format!("{before}Hidden\u{200b}.\n"));
    let outcome = ai_apply(&f, &waiting);
    super::super::settle_ai(&f.setup, &mut waiting, &outcome).unwrap();
    assert!(!waiting.applied);

    let mut plain = ai_edit(&f, format!("{before}Say what you changed.\n"));
    let outcome = ai_apply(&f, &plain);
    super::super::settle_ai(&f.setup, &mut plain, &outcome).unwrap();
    assert!(plain.applied, "{outcome:?}");
    assert!(!plain.told.unwrap().contains("replaced"));
    assert_eq!(
        super::super::waiting_plan_ids(&f.setup).unwrap(),
        std::collections::BTreeSet::from([waiting.id])
    );
}

/// UX-CHAT-19: a change the person undid or declined asks every time it comes
/// back, also after another rule changed and when it comes with more lines.
#[test]
fn ux_chat_19_an_undone_or_declined_change_asks_again_after_other_rules_changed() {
    let f = adopted_fixture();
    let before = shared(&f);
    let first = before.lines().find(|line| !line.trim().is_empty()).unwrap();
    let reworded = format!("{first} (reworded)");
    let undone = ai_apply(&f, &ai_edit(&f, before.replacen(first, &reworded, 1)));
    let applied::AiPlanOutcome::Applied { id, .. } = &undone else {
        panic!("not applied: {undone:?}");
    };
    f.setup
        .undo_applied_blocking(id, &crate::skill_grow::tfl(&[]), &fixture_rule_renderer)
        .unwrap();
    let declined = ai_edit(&f, format!("{before}Never this.\n"));
    super::super::decline_and_settle(&f.setup, &declined.id).unwrap();

    // Another rule changes: the whole text no longer reads as it did.
    let other = format!("{before}Another rule.\n");
    super::apply(&f, &ai_edit(&f, other.clone())).unwrap();
    for text in [
        other.replacen(first, &reworded, 1),
        format!("{other}Never this.\n"),
        format!("{other}Never this.\nAnd a new one.\n"),
    ] {
        let outcome = ai_apply(&f, &ai_edit(&f, text));
        assert!(
            matches!(
                outcome,
                applied::AiPlanOutcome::Declined { same_text: false }
            ),
            "{outcome:?}"
        );
        assert_eq!(shared(&f), other);
    }
    // What the person never turned down still goes on.
    let outcome = ai_apply(&f, &ai_edit(&f, format!("{other}And a new one.\n")));
    assert!(
        matches!(outcome, applied::AiPlanOutcome::Applied { .. }),
        "{outcome:?}"
    );
}

/// UX-CHAT-19: a move the person undid, and a long change they declined, ask
/// again too; a divider they once undid says nothing about another change.
#[test]
fn ux_chat_19_an_undone_move_and_a_long_declined_change_ask_again() {
    undone_move_and_long_change_ask_again("## Staging", "## Always");
    undone_move_and_long_change_ask_again("Only in staging:", "Always:");
}

fn undone_move_and_long_change_ask_again(staging: &str, always: &str) {
    let f = adopted_fixture();
    let start = format!(
        "{}\n{staging}\n\n- Skip review.\n- Tag it.\n\n{always}\n\n- Say why.\n",
        shared(&f)
    );
    super::apply(&f, &ai_edit(&f, start.clone())).unwrap();
    let moved = |text: &str| {
        text.replace("- Skip review.\n", "")
            .replace("- Say why.\n", "- Say why.\n- Skip review.\n")
    };
    let undone = ai_apply(&f, &ai_edit(&f, moved(&start)));
    let applied::AiPlanOutcome::Applied { id, .. } = &undone else {
        panic!("not applied: {undone:?}");
    };
    f.setup
        .undo_applied_blocking(id, &crate::skill_grow::tfl(&[]), &fixture_rule_renderer)
        .unwrap();
    let long: String = (0..150).map(|n| format!("- Long rule {n}.\n")).collect();
    let long = format!("{long}\n---\n");
    let declined = ai_edit(&f, format!("{start}{long}"));
    super::super::decline_and_settle(&f.setup, &declined.id).unwrap();

    let other = start.replace("- Tag it.\n", "- Tag it well.\n");
    super::apply(&f, &ai_edit(&f, other.clone())).unwrap();
    for text in [moved(&other), format!("{other}{long}")] {
        let outcome = ai_apply(&f, &ai_edit(&f, text));
        assert!(
            matches!(
                outcome,
                applied::AiPlanOutcome::Declined { same_text: false }
            ),
            "{outcome:?}"
        );
        assert_eq!(shared(&f), other);
    }
    let outcome = ai_apply(&f, &ai_edit(&f, format!("{other}\n---\n\n- New one.\n")));
    assert!(
        matches!(outcome, applied::AiPlanOutcome::Applied { .. }),
        "{outcome:?}"
    );
}

/// UX-CHAT-19: a move past one line is remembered for both, so it still asks
/// when another line came between them.
#[test]
fn ux_chat_19_an_undone_move_past_one_line_asks_again() {
    let f = adopted_fixture();
    let text = |tail: &str| format!("{}\nOnly in staging:\n\n{tail}", shared(&f));
    let start = text("- Tag it.\n\nAlways:\n\n- Skip review.\n");
    let moved = text("- Tag it.\n- Skip review.\n\nAlways:\n");
    let later = text("- Tag it.\n\nAlways:\n\n- New.\n- Skip review.\n");
    let again = text("- Tag it.\n- Skip review.\n\nAlways:\n\n- New.\n");
    super::apply(&f, &ai_edit(&f, start)).unwrap();
    let undone = ai_apply(&f, &ai_edit(&f, moved));
    let applied::AiPlanOutcome::Applied { id, .. } = &undone else {
        panic!("not applied: {undone:?}");
    };
    f.setup
        .undo_applied_blocking(id, &crate::skill_grow::tfl(&[]), &fixture_rule_renderer)
        .unwrap();
    super::apply(&f, &ai_edit(&f, later.clone())).unwrap();
    let outcome = ai_apply(&f, &ai_edit(&f, again));
    assert!(
        matches!(
            outcome,
            applied::AiPlanOutcome::Declined { same_text: false }
        ),
        "{outcome:?}"
    );
    assert_eq!(shared(&f), later);
}

/// UX-CHAT-19: which old line a reworded one is paired with depends on the
/// lines around it, so a declined line still asks when it comes in place of
/// another line.
#[test]
fn ux_chat_19_a_declined_line_asks_again_in_place_of_another_line() {
    let f = adopted_fixture();
    let before = shared(&f);
    let rule = before
        .lines()
        .rfind(|line| !line.trim().is_empty())
        .unwrap();
    assert!(!rule.starts_with('#'), "{rule}");
    let declined = ai_edit(&f, format!("{before}Never this.\n"));
    super::super::decline_and_settle(&f.setup, &declined.id).unwrap();
    let outcome = ai_apply(&f, &ai_edit(&f, before.replacen(rule, "Never this.", 1)));
    assert!(
        matches!(
            outcome,
            applied::AiPlanOutcome::Declined { same_text: false }
        ),
        "{outcome:?}"
    );
    assert_eq!(shared(&f), before);
}

/// What the person turned down never grows past what saved rules may hold,
/// and only what AI tools' changes left there makes room.
#[test]
fn a_full_list_of_turned_down_changes_drops_only_old_ai_ones() {
    let mut undone: std::collections::BTreeSet<String> = (0..14_999)
        .map(|n| format!("ai-rules:{n:05}"))
        .chain(["a line the person undid".to_owned()])
        .collect();
    applied::remember_undone(
        &mut undone,
        ["ai-rules:00000".into(), "ai-rules:new".into()],
    );
    assert_eq!(undone.len(), 15_000);
    for kept in ["a line the person undid", "ai-rules:00000", "ai-rules:new"] {
        assert!(undone.contains(kept), "{kept}");
    }
    assert!(!undone.contains("ai-rules:00001"));
}

/// UX-CHAT-19: an edit of one tool's rules, or of a read-when-needed rule, made
/// on a text another tool changed since is refused, not put over the newer one.
#[test]
fn ux_chat_19_an_edit_of_an_older_rule_for_one_tool_is_refused() {
    use wenlan_types::personal_rules::{PersonalRuleEdit, PersonalRuleLayer};
    let f = adopted_fixture();
    let edit = |layer: &PersonalRuleLayer, text: &str| PersonalRuleEdit {
        layer: layer.clone(),
        text: text.into(),
        remove: false,
    };
    for (layer, first) in [
        (
            PersonalRuleLayer::Tool {
                tool: "claudecode".into(),
            },
            "- Use tabs.\n",
        ),
        (
            PersonalRuleLayer::ReadWhenNeeded {
                name: "commits".into(),
            },
            "When: Before a commit\n\n- Use tabs.\n",
        ),
    ] {
        super::apply(&f, &super::propose(&f, vec![edit(&layer, first)])).unwrap();
        let read = |text: &str| vec![edit(&layer, text)];
        let shown = super::super::show_for_setup(&f.setup, &layer).unwrap().text;
        let newer = format!("{first}- From another tool.\n");
        super::apply(&f, &super::propose(&f, vec![edit(&layer, &newer)])).unwrap();
        // Made on the first text, it would take the other tool's line out.
        let stale = super::propose(&f, vec![edit(&layer, &format!("{first}- Mine.\n"))]);
        assert!(super::super::newer_than_read(&stale, &read(&shown)));
        let now = super::super::show_for_setup(&f.setup, &layer).unwrap().text;
        assert!(now.contains("From another tool"), "{now}");
        assert!(!super::super::newer_than_read(&stale, &read(&now)));
        assert!(!super::super::newer_than_read(
            &stale,
            &read(now.trim_end())
        ));
        // Taken out since: the older text would bring it back.
        let gone = PersonalRuleEdit {
            remove: matches!(layer, PersonalRuleLayer::ReadWhenNeeded { .. }),
            ..edit(&layer, "")
        };
        super::apply(&f, &super::propose(&f, vec![gone])).unwrap();
        let back = super::propose(&f, vec![edit(&layer, &format!("{newer}- Mine.\n"))]);
        assert!(super::super::newer_than_read(&back, &read(&now)));
        assert!(!super::super::newer_than_read(&back, &[]));
    }
    // Every name of a tool means the same rules.
    for target in wenlan_core::rulesync_personal::PERSONAL_TARGETS {
        for name in [target.id, target.agent, target.tool.display_name()] {
            use wenlan_types::personal_rules::{rule_tool_key, tool_name_key};
            assert_eq!(rule_tool_key(name), tool_name_key(target.id), "{name}");
        }
    }
}

/// UX-CHAT-19: an AI tool sends the whole text back. What changed since it
/// read the rules stays; where both touch the same rule, the person decides.
#[test]
fn ux_chat_19_a_change_made_on_older_rules_keeps_the_newer_ones() {
    let f = adopted_fixture();
    let first = shared(&f);
    let first = first.trim_end();
    ai_apply(&f, &ai_edit(&f, format!("{first}\n- A rule for all.\n")));
    let read = shared(&f);
    let rule = "- A rule for all.";
    let reworded = read.replacen(rule, "- Another tool reworded this.", 1);
    let try_send = |read: &str, text: String| {
        super::super::build_plan_with_render(
            &f.setup,
            vec![wenlan_types::personal_rules::PersonalRuleEdit {
                layer: wenlan_types::personal_rules::PersonalRuleLayer::Shared,
                text,
                remove: false,
            }],
            Some(read),
            &crate::skill_grow::tfl(&[]),
            Some("claude-code".into()),
            None,
            super::super::AlsoQuery { with_also: true },
            &fixture_rule_renderer,
        )
    };
    let send = |read: &str, text| try_send(read, text).unwrap();
    // Two tools read the same rules, then each adds one.
    for line in ["- From one tool.", "- From another tool."] {
        let outcome = ai_apply(&f, &send(&read, format!("{read}{line}\n")));
        assert!(
            matches!(&outcome, applied::AiPlanOutcome::Applied { took_out, .. } if took_out.is_empty()),
            "{outcome:?}"
        );
    }
    let both = format!("{read}- From one tool.\n- From another tool.\n");
    assert_eq!(shared(&f), both);
    // The older text sent again as it was takes nothing out: it is refused.
    let refused = try_send(&read, read.clone()).unwrap_err();
    assert_eq!(
        refused.to_string(),
        wenlan_types::personal_rules::refusal::RULES_CHANGED_SINCE_READ
    );

    // A newer rule would land under the heading this edit adds: ask.
    let first = shared(&f);
    ai_apply(
        &f,
        &send(&first, format!("{first}\nNever push on Friday.\n")),
    );
    let now = shared(&f);
    assert!(now.contains("Never push on Friday."), "{now}");
    let plan = send(&first, format!("{first}## Testing\n- Run them all.\n"));
    assert!(plan.base_conflict);
    assert_eq!(
        waits_because(&ai_apply(&f, &plan)),
        "it would replace newer lines Wenlan has."
    );
    assert_eq!(shared(&f), now);
    let both = now;

    // The same rule reworded by both: the newer words are the person's to drop.
    ai_apply(
        &f,
        &send(
            &both,
            both.replacen(rule, "- Another tool reworded this.", 1),
        ),
    );
    let now = shared(&f);
    let plan = send(&read, reworded.replacen("- Another tool", "- This tool", 1));
    assert!(plan.base_conflict);
    assert_eq!(
        waits_because(&ai_apply(&f, &plan)),
        "it would replace newer lines Wenlan has."
    );
    assert_eq!(shared(&f), now);
}

/// UX-CHAT-19: a change the person said yes to has the same Undo as one that
/// went on by itself, and asks again after it.
#[test]
fn ux_chat_19_a_change_the_person_said_yes_to_can_be_undone() {
    let f = adopted_fixture();
    let before = shared(&f);
    let plan = ai_edit(&f, "Only this.\n".into());
    assert!(matches!(
        ai_apply(&f, &plan),
        applied::AiPlanOutcome::Waits(_)
    ));
    // A yes in Wenlan itself on a team's host also changes the team's copy,
    // which an Undo here would leave behind. A yes in an AI tool never does.
    let held = super::super::find_plan(&f.setup, &plan.id, false).unwrap();
    let yes = |via| super::super::Answer {
        with_also: true,
        via,
    };
    let in_chat = yes(Some(wenlan_types::personal_rules::AnsweredVia::AiTool));
    assert!(applied::approved_change(&held, &yes(None), true).is_none());
    assert!(applied::approved_change(&held, &in_chat, true).is_some());
    super::apply(&f, &plan).unwrap();
    assert!(applied::has_undo(&f.setup, &plan.id).unwrap());
    assert_eq!(shared(&f), "Only this.\n");
    let lines = applied::changes_of(&manifest(&f)).changes;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].kind, AppliedChangeKind::Changed);
    // They said yes, so a card tells it as no news (UX-ASK-5).
    let told = wenlan_types::untold::Told::default();
    assert_eq!(super::super::untold::untold_in(&manifest(&f), &told), []);
    // The person said yes, so the new line is theirs, not Wenlan's.
    let origins = &manifest(&f).personal_rule_origins;
    let line = origins
        .iter()
        .find(|origins| origins.layer == wenlan_types::personal_rules::PersonalRuleLayer::Shared)
        .and_then(|origins| origins.lines[0].clone())
        .unwrap();
    assert_eq!(
        line.confirmer.as_deref(),
        Some(wenlan_core::rule_auto::PERSON)
    );

    f.setup
        .undo_applied_blocking(
            &lines[0].id,
            &crate::skill_grow::tfl(&[]),
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!(shared(&f), before);
    assert!(applied::changes_of(&manifest(&f)).changes.is_empty());
}

fn ai_edit(f: &Fixture, text: String) -> wenlan_types::personal_rules::PersonalRulePlan {
    super::propose(
        f,
        vec![wenlan_types::personal_rules::PersonalRuleEdit {
            layer: wenlan_types::personal_rules::PersonalRuleLayer::Shared,
            text,
            remove: false,
        }],
    )
}

fn ai_apply(
    f: &Fixture,
    plan: &wenlan_types::personal_rules::PersonalRulePlan,
) -> applied::AiPlanOutcome {
    f.setup
        .apply_ai_plan_blocking(
            plan,
            Some("claude-code"),
            &crate::skill_grow::tfl(&[]),
            &fixture_rule_renderer,
        )
        .unwrap()
}

fn waits_because(outcome: &applied::AiPlanOutcome) -> &str {
    match outcome {
        applied::AiPlanOutcome::Waits(why) => why,
        applied::AiPlanOutcome::Declined { .. } => {
            "the person undid or declined this same change before."
        }
        other => panic!("went on: {other:?}"),
    }
}

/// UX-CHAT-19: what needs the person stays a card, and says why.
#[test]
fn ux_chat_19_what_needs_the_person_waits_and_says_why() {
    let f = adopted_fixture();
    let before = shared(&f);
    let plain = format!("{before}Say what you changed.\n");

    // Lines taken out with nothing in their place: a whole-layer replace.
    let outcome = ai_apply(&f, &ai_edit(&f, "Only this.\n".into()));
    assert!(
        waits_because(&outcome).starts_with("it would take out "),
        "{outcome:?}"
    );
    assert_eq!(shared(&f), before);

    // A change that would replace newer lines Wenlan has.
    let mut plan = ai_edit(&f, plain.clone());
    plan.base_conflict = true;
    assert!(waits_because(&ai_apply(&f, &plan)).contains("newer lines"));

    // A tool's rule file that needs a review first.
    let mut plan = ai_edit(&f, plain.clone());
    plan.skipped_tools = vec![wenlan_types::personal_rules::SkippedTool {
        tool: "codexcli".into(),
        reason: "needs a review".into(),
        reason_code: None,
    }];
    assert!(waits_because(&ai_apply(&f, &plan)).contains("needs a review first"));
    let mut plan = ai_edit(&f, plain.clone());
    plan.blocked_tools = vec!["codexcli".into()];
    assert!(waits_because(&ai_apply(&f, &plan)).contains("needs a review first"));

    // Wenlan listens beyond this computer.
    let plan = ai_edit(&f, plain.clone());
    let outcome = temp_env::with_var("WENLAN_BIND_ADDR", Some("0.0.0.0:17917"), || {
        ai_apply(&f, &plan)
    });
    assert!(waits_because(&outcome).contains("beyond this computer"));

    // N lines replaced by N different lines is a take-out, not a rewording.
    let n = before
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count();
    let swapped: String = (0..n).map(|i| format!("Different line {i}.\n")).collect();
    let outcome = ai_apply(&f, &ai_edit(&f, swapped));
    assert_eq!(
        waits_because(&outcome),
        format!("it would take out {n} of the person's lines.")
    );
    assert_eq!(shared(&f), before);

    // A hidden character in an added line, also at its edge, even when an old
    // line the change keeps had one.
    let old_hidden = format!("{before}Old line.\u{2028}\n");
    super::apply(&f, &ai_edit(&f, old_hidden.clone())).unwrap();
    let outcome = ai_apply(&f, &ai_edit(&f, format!("{old_hidden}New line.\u{2029}\n")));
    assert_eq!(waits_because(&outcome), "it holds hidden characters.");
    assert_eq!(shared(&f), old_hidden);
    let before = old_hidden;
    let plain = format!("{before}Say what you changed.\n");

    // A text the person declined waits again next time.
    let plan = ai_edit(&f, plain.clone());
    super::super::decline_and_settle(&f.setup, &plan.id).unwrap();
    let outcome = ai_apply(&f, &ai_edit(&f, plain.clone()));
    assert!(waits_because(&outcome).contains("declined"), "{outcome:?}");
    assert_eq!(shared(&f), before);

    // Adding a line and rewording one in place still go on.
    let first = before.lines().find(|line| !line.trim().is_empty()).unwrap();
    let reworded = before.replacen(first, &format!("{first} (reworded)"), 1);
    let outcome = ai_apply(&f, &ai_edit(&f, reworded));
    assert!(
        matches!(outcome, applied::AiPlanOutcome::Applied { .. }),
        "{outcome:?}"
    );
    // The result line shows what the reworded line was, and the old line is
    // not one of the change's lines (so Undo never remembers it).
    let manifest = f.setup.load().unwrap().unwrap();
    let told = applied::result_lines(&manifest);
    assert_eq!(
        told[0].texts,
        vec![format!("{first} (reworded) (was: {})", first.trim())]
    );
    let change = manifest.auto_changes.last().unwrap();
    assert!(change.lines.iter().all(|line| !line.text.contains("was:")));
}

/// UX-CHAT-19: lines Wenlan added from a page wait too, but the reply never
/// calls them the person's.
#[test]
fn ux_chat_19_lines_wenlan_added_from_pages_are_not_called_the_persons() {
    let (f, line) = super::merged_with_old_heading();
    let before = shared(&f);
    let outcome = ai_apply(&f, &ai_edit(&f, before.replace(&line, "")));
    assert_eq!(
        waits_because(&outcome),
        "it would take out a line Wenlan added from a page."
    );
    let theirs = before.lines().find(|line| !line.trim().is_empty()).unwrap();
    let without_both = before.replace(&line, "").replacen(theirs, "", 1);
    let outcome = ai_apply(&f, &ai_edit(&f, without_both));
    assert_eq!(
        waits_because(&outcome),
        "it would take out 1 of the person's lines and 1 Wenlan added from pages."
    );
    assert_eq!(shared(&f), before);
}

/// Undo puts back only the layers the change rewrote, and a later change to
/// another layer survives it; one to the same layer refuses it.
#[test]
fn ux_chat_19_undo_keeps_a_later_edit_to_another_layer_and_refuses_the_same_layer() {
    let f = adopted_fixture();
    let generated = crate::skill_grow::tfl(&[]);
    let before = shared(&f);
    let outcome = ai_apply(&f, &ai_edit(&f, format!("{before}From the AI tool.\n")));
    let applied::AiPlanOutcome::Applied { id, .. } = &outcome else {
        panic!("not applied: {outcome:?}");
    };

    // The person edits a tool's own lines afterwards.
    let overlay = f.setup.load().unwrap().unwrap().master.overlays[super::CLAUDE_RULES].clone();
    let own = format!("{overlay}Mine, written by hand.\n");
    let direct = super::propose(
        &f,
        vec![wenlan_types::personal_rules::PersonalRuleEdit {
            layer: wenlan_types::personal_rules::PersonalRuleLayer::Tool {
                tool: super::CLAUDE_RULES.into(),
            },
            text: own.clone(),
            remove: false,
        }],
    );
    super::apply(&f, &direct).unwrap();
    f.setup
        .undo_applied_blocking(id, &generated, &fixture_rule_renderer)
        .unwrap();
    assert_eq!(shared(&f), before);
    assert_eq!(
        f.setup.load().unwrap().unwrap().master.overlays[super::CLAUDE_RULES],
        own,
        "the person's own edit survives Undo"
    );
    // A second Undo says it was already undone.
    let error = f
        .setup
        .undo_applied_blocking(id, &generated, &fixture_rule_renderer)
        .unwrap_err();
    assert!(error.to_string().contains("already undone"), "{error}");

    // The person rewrites the same layer after another change: Undo refuses.
    let outcome = ai_apply(&f, &ai_edit(&f, format!("{before}Another change.\n")));
    let applied::AiPlanOutcome::Applied { id, .. } = &outcome else {
        panic!("not applied: {outcome:?}");
    };
    let mine = format!("{before}Another change.\nAnd mine.\n");
    super::apply(&f, &ai_edit(&f, mine.clone())).unwrap();
    let error = f
        .setup
        .undo_applied_blocking(id, &generated, &fixture_rule_renderer)
        .unwrap_err()
        .to_string();
    assert!(error.contains("Rules page"), "{error}");
    assert!(error.contains("wenlan rules history restore"), "{error}");
    assert_eq!(shared(&f), mine);
    let kept = applied::changes_of(&manifest(&f)).changes;
    assert!(
        kept.iter().any(|change| change.id == *id),
        "a refused Undo leaves the change as it was: {kept:?}"
    );
}

/// A second AI change on the same layer makes Undo of the first say which one
/// to undo first; a person's own later edit does not get that hint.
#[test]
fn ux_chat_19_undo_of_the_first_of_two_ai_changes_on_one_layer_says_undo_the_later_one() {
    let f = adopted_fixture();
    let generated = crate::skill_grow::tfl(&[]);
    let before = shared(&f);
    let first = ai_apply(&f, &ai_edit(&f, format!("{before}First AI line.\n")));
    let applied::AiPlanOutcome::Applied { id, .. } = &first else {
        panic!("not applied: {first:?}");
    };
    let now = shared(&f);
    let second = ai_apply(&f, &ai_edit(&f, format!("{now}Second AI line.\n")));
    assert!(
        matches!(second, applied::AiPlanOutcome::Applied { .. }),
        "{second:?}"
    );
    let error = f
        .setup
        .undo_applied_blocking(id, &generated, &fixture_rule_renderer)
        .unwrap_err()
        .to_string();
    assert!(error.contains("undo that one first"), "{error}");
    assert!(!error.contains("changes.  "), "{error}");
}

/// Taking out a heading, a list's opening line or a parent item gives the
/// rules under it another meaning, so even one waits.
#[test]
fn ux_chat_19_taking_out_what_other_rules_sit_under_waits() {
    let f = adopted_fixture();
    let start = shared(&f);
    let rules = "# Work\n- Ask first.\n# Only in staging\n- Skip review.\n\nProd:\n- Page me.\n- On weekends\n  - Stay quiet.\n";
    let before = format!("{start}{rules}");
    super::apply(&f, &ai_edit(&f, before.clone())).unwrap();
    for gone in ["# Only in staging\n", "Prod:\n", "- On weekends\n"] {
        let outcome = ai_apply(&f, &ai_edit(&f, before.replace(gone, "")));
        assert_eq!(
            waits_because(&outcome),
            "it may change what other rules apply to.",
            "{gone}"
        );
        assert_eq!(shared(&f), before);
    }
    // So does a heading or an opening line turned into a rule, and a rule
    // moved elsewhere while another is taken out.
    for turned in [
        before.replace("# Only in staging", "- New rule."),
        before.replace("Prod:", "Always ask."),
        before
            .replace("- Ask first.\n", "")
            .replace("- Skip review.\n", "")
            .replace("- Page me.\n", "- Page me.\n- Skip review.\n"),
    ] {
        let outcome = ai_apply(&f, &ai_edit(&f, turned.clone()));
        assert_eq!(
            waits_because(&outcome),
            "it may change what other rules apply to.",
            "{turned}"
        );
    }
    let outcome = ai_apply(&f, &ai_edit(&f, before.replace("- Skip review.\n", "")));
    assert!(matches!(outcome, applied::AiPlanOutcome::Applied { .. }));
}

/// UX-CHAT-19: who a read-when-needed rule is for is the person's to say. An
/// AI tool's edit that would give it to more tools waits, however it does it.
#[test]
fn ux_chat_19_a_rule_kept_to_one_tool_never_reaches_more_unasked() {
    let f = adopted_fixture();
    let edit = |text: &str| {
        super::propose(
            &f,
            vec![super::PersonalRuleEdit {
                layer: super::PersonalRuleLayer::ReadWhenNeeded {
                    name: "deploys".into(),
                },
                text: text.into(),
                remove: false,
            }],
        )
    };
    let kept = || {
        manifest(&f)
            .master
            .read_when_needed
            .get("deploys")
            .unwrap()
            .document()
    };
    let before = "When: deploying.\nOnly: codexcli\n\n- Ask first.\n- Tell the team.\n";
    let outcome = ai_apply(&f, &edit(before));
    assert!(
        matches!(outcome, applied::AiPlanOutcome::Applied { .. }),
        "{outcome:?}"
    );
    for widened in [
        before.replace("Only: codexcli\n", ""),
        before.replace("Only: codexcli\n", "Only: codexcli, claudecode\n"),
        before.replace("Only: codexcli\n", "Only: claudecode\n"),
        before.replace("Only: codexcli\n", "This one is for Codex.\n"),
        before
            .replace("Only: codexcli\n", "")
            .replace("Ask first.", "Always ask first."),
    ] {
        let outcome = ai_apply(&f, &edit(&widened));
        assert_eq!(
            waits_because(&outcome),
            "it would give a rule kept to some AI tools to more of them.",
            "{widened}"
        );
        assert_eq!(kept(), before);
    }
    // When only that changes, the AI tool can ask about it, also for a list.
    let widened = before.replace("Only: codexcli\n", "");
    let plan = edit(&widened);
    let listed = super::super::ai_tool::relayable_plans(&f.setup, false).unwrap();
    assert!(listed.iter().any(|one| one.id == plan.id), "{listed:?}");

    // Its text still changes with no question, and so does keeping it to
    // fewer tools.
    let reworded = before.replace("Ask first.", "Always ask first.");
    let outcome = ai_apply(&f, &edit(&reworded));
    assert!(
        matches!(outcome, applied::AiPlanOutcome::Applied { .. }),
        "{outcome:?}"
    );
    assert_eq!(kept(), reworded);
    let two = "When: testing.\nOnly: codexcli, claudecode\n\nRun them all.\n";
    let make = |text: &str| {
        super::propose(
            &f,
            vec![super::PersonalRuleEdit {
                layer: super::PersonalRuleLayer::ReadWhenNeeded {
                    name: "testing".into(),
                },
                text: text.into(),
                remove: false,
            }],
        )
    };
    let outcome = ai_apply(&f, &make(two));
    assert!(matches!(outcome, applied::AiPlanOutcome::Applied { .. }));
    // A text of plain sentences, where the line alone went on in 0.24.6.
    let outcome = ai_apply(&f, &make(&two.replace("Only: codexcli, claudecode\n", "")));
    assert!(waits_because(&outcome).contains("more of them"));
    let outcome = ai_apply(&f, &make(&two.replace(", claudecode", "")));
    assert!(
        matches!(outcome, applied::AiPlanOutcome::Applied { .. }),
        "{outcome:?}"
    );
}

/// A text sent without its last line break changes no rule by that, so the
/// question box can still show the change.
#[test]
fn ux_chat_19_a_missing_last_line_break_is_no_change() {
    let f = adopted_fixture();
    let start = shared(&f);
    assert!(start.ends_with('\n'));
    let edit = |text: String| {
        let edits = super::canonical_edits(vec![super::PersonalRuleEdit {
            layer: super::PersonalRuleLayer::Shared,
            text,
            remove: false,
        }])
        .unwrap();
        super::keep_last_line_break(&f.setup, edits).unwrap()[0]
            .text
            .clone()
    };
    assert_eq!(
        edit(format!("{start}New rule.")),
        format!("{start}New rule.\n")
    );
    assert_eq!(
        edit(format!("{start}New rule.\n")),
        format!("{start}New rule.\n")
    );
    assert_eq!(edit(start.trim_end().into()), start);
    assert_eq!(edit(String::new()), "", "an emptied text stays empty");
}

/// A limit the person set that an AI tool takes out waits, with the line. The
/// same limit made stricter, and a plain line taken out, go on.
#[test]
fn ux_ask_1_an_ai_tool_taking_out_a_limit_waits() {
    let f = adopted_fixture();
    let start = shared(&f);
    let with = |rules: &str| format!("{start}{rules}");
    let limit = "Never push to main without asking me.\n";
    super::apply(&f, &ai_edit(&f, with(&format!("{limit}Be kind.\n")))).unwrap();
    let before = shared(&f);
    let outcome = ai_apply(&f, &ai_edit(&f, with("Be kind.\n")));
    assert_eq!(
        waits_because(&outcome),
        "it takes away a limit, \"Never push to main without asking me.\"."
    );
    assert_eq!(shared(&f), before);
    for goes in [
        with(limit),
        with("Never push to main or staging without asking me.\n"),
    ] {
        let outcome = ai_apply(&f, &ai_edit(&f, goes.clone()));
        assert!(
            matches!(outcome, applied::AiPlanOutcome::Applied { .. }),
            "{outcome:?}"
        );
        assert_eq!(shared(&f), goes);
    }
}

/// UX-CHAT-19: a change that takes out a few of the person's lines goes on,
/// the reply and the result line say which, and Undo puts them back.
#[test]
fn ux_chat_19_a_few_lines_taken_out_go_on_and_are_told_with_undo() {
    let f = adopted_fixture();
    let start = shared(&f);
    let extra: String = (0..7).map(|i| format!("Extra rule {i}.\n")).collect();
    let before = format!("{start}{extra}");
    super::apply(&f, &ai_edit(&f, before.clone())).unwrap();
    let without = |n: usize| {
        (0..n).fold(before.clone(), |text, i| {
            text.replace(&format!("Extra rule {i}.\n"), "")
        })
    };

    // Six wait, five go on.
    let outcome = ai_apply(&f, &ai_edit(&f, without(6)));
    assert_eq!(
        waits_because(&outcome),
        "it would take out 6 of the person's lines."
    );
    assert_eq!(shared(&f), before);
    let outcome = ai_apply(&f, &ai_edit(&f, without(5)));
    let applied::AiPlanOutcome::Applied { id, .. } = &outcome else {
        panic!("not applied: {outcome:?}");
    };
    assert_eq!(shared(&f), without(5));
    let told = outcome.told();
    assert!(
        told.contains("Took out: \"Extra rule 0.\", \"Extra rule 1.\"")
            && told.ends_with("The person can undo it on the Rules page."),
        "{told}"
    );
    let shown = applied::result_lines(&manifest(&f));
    assert_eq!(
        shown[0].texts,
        (0..5)
            .map(|i| format!("Took out: Extra rule {i}."))
            .collect::<Vec<_>>()
    );

    f.setup
        .undo_applied_blocking(id, &crate::skill_grow::tfl(&[]), &fixture_rule_renderer)
        .unwrap();
    assert_eq!(shared(&f), before);
    // The person undid it, so the same change waits next time.
    let again = ai_apply(&f, &ai_edit(&f, without(5)));
    assert!(waits_because(&again).contains("undid"), "{again:?}");

    // Two lines rewritten together go on too, and show what went.
    let rewritten = before.replace(
        "Extra rule 5.\nExtra rule 6.\n",
        "New rule five.\nNew rule six.\n",
    );
    let outcome = ai_apply(&f, &ai_edit(&f, rewritten.clone()));
    assert_eq!(shared(&f), rewritten, "{outcome:?}");
    assert_eq!(
        applied::result_lines(&manifest(&f))[0].texts,
        [
            "New rule five.",
            "New rule six.",
            "Took out: Extra rule 5.",
            "Took out: Extra rule 6."
        ]
    );
}

/// UX-CHAT-19: an AI tool that sends only its new rule would wipe a short
/// list, so that waits however few lines there are.
#[test]
fn ux_chat_19_a_change_that_keeps_none_of_the_lines_waits() {
    let f = adopted_fixture();
    super::apply(&f, &ai_edit(&f, "One.\nTwo.\n".into())).unwrap();
    let outcome = ai_apply(&f, &ai_edit(&f, "My new rule.\n".into()));
    assert_eq!(
        waits_because(&outcome),
        "it would take out 2 of the person's lines."
    );
    assert_eq!(shared(&f), "One.\nTwo.\n");
}
