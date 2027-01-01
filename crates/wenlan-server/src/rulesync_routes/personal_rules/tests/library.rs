// SPDX-License-Identifier: Apache-2.0
//! The person's rules from their other computers reach the tools here.

use super::super::super::tests::{fixture_rule_renderer, Fixture, CLAUDE, CODEX};
use super::super::library::{count, rules_here, sidebar_order_tick, travels, RulesHere};
use super::{adopted_fixture, origin_lines};
use std::collections::BTreeSet;
use wenlan_core::rulesync_adopt::AdoptedSkill;
use wenlan_core::shared_space::rules::{Part, Texts};
use wenlan_types::account::AccountState;
use wenlan_types::personal_rules::PersonalRuleLayer;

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
fn ux_sign_17_rules_and_skills_stay_here_until_people_can_sign_in() {
    assert!(!travels(None, false));
    assert!(!travels(Some(AccountState::Off), false));
    assert!(travels(Some(AccountState::Off), true));
    assert!(travels(Some(AccountState::SignedOut), false));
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

/// Before people can sign in nothing of this travels, and it counts all the
/// same. What can't be counted is not none.
#[test]
fn ux_anywhere_14_a_computer_with_only_rules_or_skills_is_not_an_empty_one() {
    let (none, f) = (Fixture::new(), adopted_fixture());
    let registry = tempfile::tempdir().unwrap();
    let here = |f: &Fixture| count(&f.setup, registry.path()).unwrap();
    assert!(!here(&none).any);
    assert!(here(&f).any && here(&f).rules > 0);

    let only = |text: &str, skills: Vec<AdoptedSkill>| {
        let mut manifest = f.setup.load().unwrap().unwrap();
        manifest.master.shared = text.into();
        manifest.master.skills = skills;
        manifest.master.read_when_needed.clear();
        manifest.master.overlays.clear();
        f.setup.save(&manifest).unwrap();
        here(&f)
    };
    assert!(!only("", Vec::new()).any, "nothing but the setup itself");
    // A heading counts as no rule, and a skill with a picture stays here.
    let heading = only("# Always reply in French\n", Vec::new());
    assert!(heading.any && heading.rules == 0);
    let skill = AdoptedSkill {
        name: "draw".into(),
        shared: true,
        targets: BTreeSet::from(["claudecode".into()]),
        locations: Default::default(),
        files: [
            (
                "SKILL.md".into(),
                b"---\nname: draw\ndescription: Draws.\n---\n".to_vec(),
            ),
            ("how.png".into(), vec![0x89, 0xff, 0xd8]),
        ]
        .into(),
        upstream: None,
    };
    let picture = only("", vec![skill]);
    assert!(picture.any && picture.skills == 0);
    // Nor is one whose own record can't be read.
    let record = registry.path().join("skills/broken/.wenlan");
    std::fs::create_dir_all(&record).unwrap();
    std::fs::write(record.join("skill.json"), "{").unwrap();
    let broken = only("", Vec::new());
    assert!(broken.any && broken.skills == 0);
    std::fs::remove_dir_all(registry.path().join("skills/broken")).unwrap();

    let mut manifest = f.setup.load().unwrap().unwrap();
    manifest
        .recovery_issues
        .insert("CLAUDE.md".into(), "not finished".into());
    f.setup.save(&manifest).unwrap();
    assert!(count(&f.setup, registry.path()).is_err());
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

#[tokio::test]
async fn ux_sign_17_the_sidebar_order_stays_here_until_people_can_sign_in() {
    use wenlan_core::shared_space::{settings_path, sync_space, Scope, SyncTarget};
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "rulesync_routes::personal_rules::tests::library::ux_sign_17_the_sidebar_order_stays_here_until_people_can_sign_in",
        &[("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }
    let root = scratch.path();
    let state = crate::state::SharedState::default();
    let db = wenlan_core::db::MemoryDB::new(
        &root.join("db"),
        std::sync::Arc::new(wenlan_core::events::NoopEmitter),
    )
    .await
    .unwrap();
    let work = db.create_space("Work", None, false).await.unwrap();
    // A library kept in a cloud folder.
    let drive = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(settings_path().parent().unwrap()).unwrap();
    let target = SyncTarget {
        scope: &Scope::Library,
        folder: drive.path(),
        member_name: "Alex",
        settings_path: &settings_path(),
        knowledge_path: None,
        member_id: None,
        host: None,
        rules_edit_proposals: &[],
    };
    sync_space(&db, target).await.unwrap();
    let order = wenlan_types::sidebar_order::SidebarOrder {
        shown: Some(vec![format!("space:{}", work.id)]),
        ..Default::default()
    };
    wenlan_core::sidebar_order::save(&db, &order).await.unwrap();
    let sent = || {
        let mut folders = vec![drive.path().to_path_buf()];
        let mut orders = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                match entry.path().is_dir() {
                    true => folders.push(entry.path()),
                    false => orders += usize::from(folder.ends_with("order/sidebar")),
                }
            }
        }
        orders
    };

    let account = |url: Option<&str>| {
        match url {
            Some(url) => std::env::set_var("WENLAN_ACCOUNT_URL", url),
            None => std::env::remove_var("WENLAN_ACCOUNT_URL"),
        }
        wenlan_core::account::Account::open(root).unwrap()
    };
    state.write().await.account = Some(account(None));
    sidebar_order_tick(&state, &db).await;
    assert_eq!(sent(), 0);
    state.write().await.account = Some(account(Some("http://127.0.0.1:9")));
    sidebar_order_tick(&state, &db).await;
    assert_eq!(sent(), 1);
}
