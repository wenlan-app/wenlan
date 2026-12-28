// SPDX-License-Identifier: Apache-2.0
//! The person's rules from their other computers reach the tools here.

use super::super::super::tests::{fixture_rule_renderer, Fixture, CLAUDE, CODEX};
use super::super::library::{rules_here, why_not, RulesHere};
use super::{adopted_fixture, origin_lines};
use std::collections::BTreeSet;
use wenlan_core::shared_space::rules::{Part, Texts};
use wenlan_types::personal_rules::PersonalRuleLayer;
use wenlan_types::shared_space::NotSyncedWhy;

const SHARED: Part = Part::Layer(PersonalRuleLayer::Shared);

fn when(name: &str) -> Part {
    Part::Layer(PersonalRuleLayer::ReadWhenNeeded { name: name.into() })
}

fn here(f: &Fixture) -> Texts {
    rules_here(&f.setup).unwrap().unwrap().0.unwrap()
}

fn take(f: &Fixture, parts: &[(Part, &str)]) -> anyhow::Result<()> {
    take_after(f, &rules_here(&f.setup).unwrap().unwrap(), parts)
}

fn take_after(f: &Fixture, seen: &RulesHere, parts: &[(Part, &str)]) -> anyhow::Result<()> {
    f.setup.take_library_rules(
        parts
            .iter()
            .map(|(part, text)| (part.clone(), (*text).to_owned()))
            .collect(),
        seen,
        &crate::skill_grow::tfl(&[]),
        &fixture_rule_renderer,
    )
}

#[test]
fn rules_from_another_computer_reach_every_tool_here_and_name_no_author() {
    let f = adopted_fixture();
    let before = here(&f);
    let shared = format!(
        "{}\n- From the other computer.\n",
        before[&SHARED].trim_end()
    );
    let item = "When: Before a release\n\nAsk first.\n";
    take(
        &f,
        &[
            (SHARED, &shared),
            (when("release"), item),
            (Part::Undone, "be\tbrief\n"),
            (when("broken"), "no when line"),
        ],
    )
    .unwrap();

    let now = here(&f);
    assert_eq!(now[&SHARED], shared);
    assert_eq!(now[&when("release")], item);
    assert_eq!(now[&Part::Undone], "be\tbrief\n");
    assert!(!now.contains_key(&when("broken")));
    for tool in [CLAUDE, CODEX] {
        assert!(f.text(tool).contains("From the other computer."), "{tool}");
        assert!(f.text(tool).contains("Before a release, read"), "{tool}");
    }
    // Wenlan never takes such a line out, and does not call it the person's.
    let manifest = f.setup.load().unwrap().unwrap();
    let origins = origin_lines(&manifest, &PersonalRuleLayer::Shared, &shared).unwrap();
    assert_eq!(origins.last().unwrap(), &None);
    // It is told to nobody: the person made it.
    assert!(super::super::applied::result_lines(&manifest).is_empty());

    take(&f, &[(when("release"), "")]).unwrap();
    assert!(!here(&f).contains_key(&when("release")));
    assert!(!f.text(CLAUDE).contains("Before a release"));
}

#[test]
fn a_rule_the_person_changed_meanwhile_is_not_written_over() {
    let f = adopted_fixture();
    let seen = rules_here(&f.setup).unwrap().unwrap();
    take(&f, &[(SHARED, "- The person's own change.\n")]).unwrap();
    take_after(&f, &seen, &[(SHARED, "- From the other computer.\n")]).unwrap();
    assert_eq!(here(&f)[&SHARED], "- The person's own change.\n");
}

#[test]
fn a_line_only_one_tool_has_does_not_hold_back_what_arrives() {
    let f = adopted_fixture();
    let item = "When: Before a release\n\nAsk first.\n";
    take(&f, &[(when("release"), item)]).unwrap();
    let mut manifest = f.setup.load().unwrap().unwrap();
    let base = manifest.master.rule_text("codexcli", &[], &f.setup.home);
    let base = base.unwrap();
    let edited = format!("{base}Only in Codex.\n");
    let only_here = crate::rulesync_routes::LocalText { base, edited };
    let overrides = &mut manifest.master.overrides;
    overrides.insert("codexcli".into(), only_here);
    f.setup.save(&manifest).unwrap();

    let shared = format!("- From the other computer.\n{}", here(&f)[&SHARED]);
    take(&f, &[(SHARED, &shared)]).unwrap();
    assert_eq!(here(&f)[&SHARED], shared);
    assert!(f.text(CODEX).contains("Only in Codex."));
}

#[test]
fn ux_sign_14_what_arrives_waits_for_an_unanswered_edit_and_says_so() {
    let f = adopted_fixture();
    let before = here(&f);
    for path in [CLAUDE, CODEX] {
        f.write(path, &format!("{}- Written in the tool.\n", f.text(path)));
    }
    let shared = format!("- From the other computer.\n{}", before[&SHARED]);
    let refused = take(&f, &[(SHARED, &shared)]).unwrap_err();
    assert_eq!(why_not(&refused), NotSyncedWhy::NeedsAnswer, "{refused:#}");
    assert_eq!(here(&f), before);
    let other = anyhow::anyhow!("the disk is full");
    assert_eq!(why_not(&other), NotSyncedWhy::NotWritten);
}

#[test]
fn a_computer_with_no_rules_yet_says_so_and_keeps_what_arrives() {
    let f = Fixture::new();
    assert_eq!(
        rules_here(&f.setup).unwrap().unwrap(),
        (None, BTreeSet::new())
    );
    let claude = f.text(CLAUDE);
    take(&f, &[(SHARED, "- From the other computer.\n")]).unwrap();
    assert_eq!(here(&f)[&SHARED], "- From the other computer.\n");
    // The tools here were never brought in, so their files are the person's.
    assert_eq!(f.text(CLAUDE), claude);
}

#[test]
fn a_tool_with_its_own_version_is_left_out_of_what_travels() {
    let f = adopted_fixture();
    let mut manifest = f.setup.load().unwrap().unwrap();
    manifest
        .master
        .overlays
        .insert("claudecode".into(), "- Only here.\n".into());
    manifest
        .master
        .kept_own_rule_files
        .insert("claudecode".into());
    f.setup.save(&manifest).unwrap();
    let part = Part::Layer(PersonalRuleLayer::Tool {
        tool: "claudecode".into(),
    });
    let (texts, kept) = rules_here(&f.setup).unwrap().unwrap();
    assert!(!texts.unwrap().contains_key(&part));
    assert_eq!(kept, BTreeSet::from([part]));
}
