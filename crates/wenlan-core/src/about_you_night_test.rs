// SPDX-License-Identifier: Apache-2.0
use super::*;

fn conv(said: &[&str], on_behalf: bool) -> FoundConversation {
    FoundConversation {
        tool: "claude-code".into(),
        external_id: "a".into(),
        path: Default::default(),
        len: 0,
        cwd: None,
        branch: None,
        said: said.iter().map(|line| (*line).to_owned()).collect(),
        last_reply: String::new(),
        last_content: String::new(),
        first_at: 10,
        last_content_at: 0,
        last_at: 10,
        automated: false,
        on_behalf,
        touched: Vec::new(),
    }
}

fn store(dir: &std::path::Path) -> Store {
    Store::open_in(dir, 1, "2027-01-10".parse().unwrap()).unwrap()
}

fn written(fact: &str) -> AboutYouFact {
    AboutYouFact {
        fact: fact.into(),
        said: fact.into(),
        ..Default::default()
    }
}

#[test]
fn ux_you_3_a_night_adds_only_what_the_person_typed_themself() {
    let dir = tempfile::tempdir().unwrap();
    let mut page = store(dir.path());
    page.change(&[written("Lives in Porto")], &[], "codex")
        .unwrap();
    let night = NightPage::of(&page, vec!["ignored: the page is written".into()]);
    let chats = [
        conv(&["we moved to Lisbon last week", "ok"], false),
        conv(&["I am the owner of a bakery"], true),
    ];
    let facts = night.facts(
        r#"{"points": [], "about": [
            {"fact": "Owns a bakery", "kind": "other", "line": "L2"},
            {"fact": "No line"},
            {"fact": "A guess", "kind": "other", "line": "L9"},
            {"fact": "From before", "kind": "other", "line": "B0"},
            {"fact": "Lives in Lisbon", "kind": "other", "line": "L0", "replaces": "A0"},
            {"fact": "Lives in Sintra", "kind": "other", "line": "L0", "replaces": "A0"}
        ]}"#,
        &chats,
    );
    assert_eq!(facts.len(), 1, "{facts:?}");
    assert_eq!(facts[0].said, "we moved to Lisbon last week");
    keep(&mut page, facts);
    assert_eq!(page.page().lines, ["Lives in Lisbon"]);
    // Told once, by the next AI tool the person talks to.
    assert_eq!(page.page().untold.len(), 1);
}

/// The model is told to leave these out; this holds when it does not.
#[test]
fn ux_you_3_a_private_or_unlabeled_fact_stays_off_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let mut page = store(dir.path());
    let night = NightPage::of(&page, vec!["My daughter has asthma".into()]);
    let chats = [conv(
        &["I have asthma", "I am a nurse", "I earn 40k"],
        false,
    )];
    assert!(night
        .question("English", &chats)
        .contains("private facts are thrown away"));
    let facts = night.facts(
        r#"{"about": [
            {"fact": "Has asthma", "kind": "private", "line": "L0"},
            {"fact": "Has a daughter with asthma", "kind": "private", "line": "B0"},
            {"fact": "Works as a nurse", "kind": "work", "line": "L1"},
            {"fact": "Earns 40k", "line": "L2"},
            {"fact": "Earns 40k a year", "kind": "money", "line": "L2"}
        ]}"#,
        &chats,
    );
    keep(&mut page, facts);
    assert_eq!(page.page().lines, ["Works as a nurse"]);
}

#[test]
fn ux_you_3_a_line_taken_off_is_shown_as_never_again_and_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut page = store(dir.path());
    page.change(&[written("Lives in Porto")], &[], "codex")
        .unwrap();
    page.change(&[], &["Lives in Porto".into()], "codex")
        .unwrap();
    let night = NightPage::of(&page, Vec::new());
    let asked = night.question("English", &[]);
    assert!(asked.contains("never write these again, in any words:\n- Lives in Porto"));
    let chats = [conv(&["I live in Porto", "I am new to code"], false)];
    let facts = night.facts(
        r#"{"about": [{"fact": "Lives in Porto", "kind": "other", "line": "L0"}, {"fact": "New to code", "kind": "other", "line": "L1"}]}"#,
        &chats,
    );
    keep(&mut page, facts);
    assert_eq!(page.page().lines, ["New to code"]);
}

#[test]
fn ux_you_3_an_empty_page_starts_from_what_the_person_said_before() {
    let dir = tempfile::tempdir().unwrap();
    let mut page = store(dir.path());
    let night = NightPage::of(&page, vec!["I run a ceramics studio".into()]);
    assert!(night
        .question("English", &[])
        .contains("B0: I run a ceramics studio"));
    let facts = night.facts(
        r#"{"about": [{"fact": "Runs a ceramics studio", "kind": "other", "line": "B0"}]}"#,
        &[],
    );
    keep(&mut page, facts);
    assert_eq!(page.page().lines, ["Runs a ceramics studio"]);
    let next = NightPage::of(&page, vec!["I run a ceramics studio".into()]);
    assert!(!next.question("English", &[]).contains("B0"));
}

#[test]
fn ux_you_3_an_older_chat_does_not_replace_a_newer_line() {
    let dir = tempfile::tempdir().unwrap();
    let mut page = Store::open_in(dir.path(), 11, "2027-01-10".parse().unwrap()).unwrap();
    page.save("- Lives in Lisbon", "").unwrap();
    let night = NightPage::of(&page, Vec::new());
    let answer = r#"{"about": [{"fact": "Lives in Porto", "kind": "other", "line": "L0", "replaces": "A0"}]}"#;
    assert!(night
        .facts(answer, &[conv(&["I live in Porto"], false)])
        .is_empty());
}

#[test]
fn ux_you_3_what_was_true_before_can_be_true_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut page = store(dir.path());
    page.change(&[written("Lives in Porto")], &[], "codex")
        .unwrap();
    let moved = AboutYouFact {
        replaces: Some("Lives in Porto".into()),
        ..written("Lives in Lisbon")
    };
    page.change(&[moved], &[], "codex").unwrap();
    let night = NightPage::of(&page, Vec::new());
    let back = conv(&["we are back in Porto for good"], false);
    let asked = night.question("English", std::slice::from_ref(&back));
    assert!(asked.contains("in any words:\n(none)"), "{asked}");
    assert!(asked.contains("- Lives in Porto (until 1970-01-01)"));
    let answer = r#"{"about": [{"fact": "Lives in Porto", "kind": "other", "line": "L0", "replaces": "A0"}]}"#;
    // Said before the move: it does not undo it.
    let mut old = back.clone();
    old.first_at = 0;
    keep(&mut page, night.facts(answer, &[old]));
    assert_eq!(page.page().lines, ["Lives in Lisbon"]);
    keep(&mut page, night.facts(answer, &[back]));
    assert_eq!(page.page().lines, ["Lives in Porto"]);
    // A line taken off beside a new fact was not replaced by it.
    page.change(&[written("New to code")], &[], "codex")
        .unwrap();
    page.change(&[written("Likes tea")], &["New to code".into()], "codex")
        .unwrap();
    let night = NightPage::of(&page, Vec::new());
    assert_eq!(night.taken_off, ["New to code"]);
    page.undo(None, Some("codex")).unwrap();
    // Undo says the change was wrong, so its line does not come back.
    page.change(&[written("Knows Rust")], &[], "codex").unwrap();
    page.undo(None, Some("codex")).unwrap();
    let night = NightPage::of(&page, Vec::new());
    assert_eq!(night.taken_off, ["Knows Rust", "Likes tea"]);
}
