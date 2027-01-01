// SPDX-License-Identifier: Apache-2.0
//! The rules as files in a whole library.

use std::path::PathBuf;
use std::time::Duration;

use super::super::super::tests::{fixture_rule_renderer, Fixture, CLAUDE, CODEX};
use super::super::files::put_in_step;
use super::super::library::rules_here;
use super::adopted_fixture;
use wenlan_core::shared_space::rules::{Part, Texts};
use wenlan_types::personal_rules::PersonalRuleLayer;

const EVERY: &str = "Every AI tool.md";
const SHARED: Part = Part::Layer(PersonalRuleLayer::Shared);

struct Library {
    f: Fixture,
    folder: tempfile::TempDir,
}

impl Library {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let library = Self {
            f: adopted_fixture(),
            folder,
        };
        library.take(&[(SHARED, "# Rules\n\n- First.\n- Second.\n- Third.\n")]);
        assert!(library.round().is_empty());
        library
    }

    /// A change that did not come from the files.
    fn take(&self, parts: &[(Part, &str)]) {
        let texts: Texts = parts
            .iter()
            .map(|(part, text)| (part.clone(), (*text).to_owned()))
            .collect();
        let seen = rules_here(&self.f.setup).unwrap().unwrap();
        let none = crate::skill_grow::tfl(&[]);
        let render = &fixture_rule_renderer;
        let setup = &self.f.setup;
        setup
            .take_library_rules(texts, &seen, &none, render)
            .unwrap();
    }

    fn round_after(&self, quiet: Duration) -> Vec<String> {
        put_in_step(
            &self.f.setup,
            self.folder.path(),
            quiet,
            &crate::skill_grow::tfl(&[]),
            &fixture_rule_renderer,
        )
        .unwrap()
    }

    fn round(&self) -> Vec<String> {
        self.round_after(Duration::ZERO)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join("rules").join(name)
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap()
    }

    fn type_in(&self, name: &str, text: &str) {
        std::fs::write(self.path(name), text).unwrap();
    }

    fn shared(&self) -> String {
        rules_here(&self.f.setup).unwrap().unwrap().0.unwrap()[&SHARED].clone()
    }
}

fn only_codex() -> Part {
    Part::Layer(PersonalRuleLayer::Tool {
        tool: "codexcli".into(),
    })
}

#[test]
fn ux_anywhere_25_an_edit_in_a_rule_file_reaches_every_tool() {
    let l = Library::new();
    assert_eq!(l.file(EVERY), l.shared());
    let edited = l.file(EVERY).replace("- Second.", "- Second, by hand.");
    // Windows editors write their own line endings.
    l.type_in(EVERY, &edited.replace('\n', "\r\n"));

    // An editor may still be writing.
    assert!(l.round_after(Duration::from_secs(60)).is_empty());
    assert!(l.shared().contains("- Second.\n"));

    assert!(l.round().is_empty());
    assert_eq!(l.shared(), edited);
    for tool in [CLAUDE, CODEX] {
        let text = l.f.text(tool);
        assert!(text.contains("- Second, by hand."), "{tool}: {text}");
        assert!(!text.contains("- Second.\n"), "{tool}: {text}");
    }
    // It stands in the history, and going round again changes nothing.
    let history = l.f.setup.load().unwrap().unwrap().personal_rule_history;
    assert!(l.round().is_empty());
    assert!(l.round().is_empty());
    let again = l.f.setup.load().unwrap().unwrap().personal_rule_history;
    assert_eq!(history, again);

    // What changes in Wenlan is in the file after the next round.
    l.take(&[(SHARED, "- Only this.\n")]);
    assert!(l.round().is_empty());
    assert_eq!(l.file(EVERY), "- Only this.\n");
}

#[test]
fn ux_anywhere_25_a_rule_file_gone_or_empty_removes_no_rule() {
    let l = Library::new();
    let rules = l.shared();
    std::fs::remove_file(l.path(EVERY)).unwrap();
    assert!(l.round().is_empty());
    assert_eq!(l.file(EVERY), rules);
    l.type_in(EVERY, "\n");
    assert!(l.round().is_empty());
    assert_eq!((l.file(EVERY), l.shared()), (rules.clone(), rules));
}

#[test]
fn a_tools_own_rules_have_a_file_while_there_are_some() {
    let l = Library::new();
    let name = "Only Codex.md";
    assert!(!l.path(name).exists());
    // A person can start one.
    l.type_in(name, "- Only in Codex.\n");
    assert!(l.round().is_empty());
    assert!(l.f.text(CODEX).contains("- Only in Codex."));
    assert!(!l.f.text(CLAUDE).contains("- Only in Codex."));
    assert!(l.round().is_empty());

    l.take(&[(only_codex(), "")]);
    assert!(l.round().is_empty());
    assert!(!l.path(name).exists());
    assert!(!l.f.text(CODEX).contains("- Only in Codex."));
}

#[test]
fn edits_in_the_file_and_in_wenlan_both_stay_or_the_file_is_left_alone() {
    let l = Library::new();
    let typed = l.file(EVERY).replace("- First.", "- First, by hand.");
    l.type_in(EVERY, &typed);
    let changed = l.shared().replace("- Third.", "- Third, in Wenlan.");
    l.take(&[(SHARED, &changed)]);
    assert!(l.round().is_empty());
    let both = "# Rules\n\n- First, by hand.\n- Second.\n- Third, in Wenlan.\n";
    assert_eq!(l.shared(), both);
    assert!(l.round().is_empty());
    assert_eq!(l.file(EVERY), both);

    // The same line: nobody guesses.
    let typed = both.replace("- Second.", "- Second, by hand.");
    l.type_in(EVERY, &typed);
    let changed = both.replace("- Second.", "- Second, in Wenlan.");
    l.take(&[(SHARED, &changed)]);
    for _ in 0..2 {
        assert_eq!(l.round(), [EVERY]);
        assert_eq!(
            (l.file(EVERY), l.shared()),
            (typed.clone(), changed.clone())
        );
    }
    // The way out the Rules page names.
    l.type_in(EVERY, "");
    assert!(l.round().is_empty());
    assert_eq!(l.file(EVERY), changed);
}

#[test]
fn a_file_wenlan_has_no_record_of_is_not_taken_for_an_edit() {
    let l = Library::new();
    std::fs::remove_file(l.f.setup.data.join("rule-files.json")).unwrap();
    let rules = l.shared();
    assert!(l.round().is_empty());
    std::fs::remove_file(l.f.setup.data.join("rule-files.json")).unwrap();
    l.type_in(EVERY, "- From long ago.\n");
    assert_eq!(l.round(), [EVERY]);
    assert_eq!(l.file(EVERY), "- From long ago.\n");
    assert_eq!(l.shared(), rules);
}

#[test]
fn a_key_typed_in_a_rule_file_goes_nowhere() {
    let l = Library::new();
    let rules = l.shared();
    let key = format!("sk-ant-api03-{}", "a1B2c3D4".repeat(8));
    let typed = format!("{rules}- Use {key}\n");
    l.type_in(EVERY, &typed);
    assert_eq!(l.round(), [EVERY]);
    assert_eq!((l.file(EVERY), l.shared()), (typed, rules));
    for tool in [CLAUDE, CODEX] {
        assert!(!l.f.text(tool).contains(&key), "{tool}");
    }
}
