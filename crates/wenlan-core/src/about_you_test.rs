// SPDX-License-Identifier: Apache-2.0
use super::*;

const DAY: i64 = 86_400;

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn open_at(dir: &Path, now: i64) -> Store {
    Store::open_in(dir, now, day("2027-01-10")).unwrap()
}

fn fact(text: &str) -> AboutYouFact {
    AboutYouFact {
        fact: text.into(),
        said: format!("person: {text}"),
        ..Default::default()
    }
}

fn file(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(FILE_NAME)).unwrap()
}

#[test]
fn ux_you_1_facts_are_kept_in_user_md_with_plans_below() {
    let dir = tempfile::tempdir().unwrap();
    let plan = AboutYouFact {
        until: Some("2027-03-31".into()),
        ..fact("Opening an online shop in March")
    };
    let mut store = open_at(dir.path(), 1);
    assert!(store.is_new());
    store.change(&[plan], &[], "codex").unwrap();
    let changed = store
        .change(
            &[fact("Run a ceramics studio in Porto"), fact("New to code.")],
            &[],
            "codex",
        )
        .unwrap();
    assert_eq!(
        file(dir.path()),
        "# About you\n\n## You\n\n- Run a ceramics studio in Porto\n- New to code\n\n## Right now\n\n- Opening an online shop in March\n"
    );
    assert_eq!(
        changed.told,
        "Your About you page now says “Run a ceramics studio in Porto”, “New to code”."
    );
    assert_eq!(changed.page.lines.len(), 3);
    // What the page already says changes nothing.
    let again = store.change(&[fact("new to code.")], &[], "codex").unwrap();
    assert!(again.change.is_none());
}

#[test]
fn ux_you_2_a_new_fact_takes_the_old_ones_place_and_undo_puts_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store
        .change(&[fact("Live in Porto"), fact("New to code")], &[], "codex")
        .unwrap();
    let moved = AboutYouFact {
        replaces: Some("live in porto".into()),
        ..fact("Live in Lisbon")
    };
    let changed = store.change(&[moved], &[], "claude-code").unwrap();
    assert_eq!(changed.page.lines, ["Live in Lisbon", "New to code"]);
    assert_eq!(
        changed.told,
        "Your About you page now says “Live in Lisbon” instead of “Live in Porto”."
    );
    let id = changed.change.unwrap().id;
    // A later change stays when an earlier one is taken back.
    store
        .change(&[fact("Good with spreadsheets")], &[], "codex")
        .unwrap();
    let back = store.undo(Some(&id), Some("codex")).unwrap();
    assert_eq!(
        back.page.lines,
        ["Live in Porto", "New to code", "Good with spreadsheets"]
    );
    assert!(store.undo(Some(&id), None).is_err());
}

#[test]
fn ux_you_3_a_line_taken_off_does_not_come_back_from_an_old_chat() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store.change(&[fact("New to code")], &[], "codex").unwrap();
    let version = store.page().version;
    store.save("", &version).unwrap();
    assert_eq!(file(dir.path()), "# About you\n");
    assert_eq!(store.taken_off(), ["New to code"]);
    assert!(store.change(&[fact("New to code")], &[], WENLAN).is_err());
    let again = AboutYouFact {
        said_again: true,
        ..fact("New to code")
    };
    store.change(&[again], &[], "codex").unwrap();
    assert!(store.taken_off().is_empty());
}

#[test]
fn ux_you_3_the_persons_typing_is_one_change_and_half_words_are_not_kept() {
    let dir = tempfile::tempdir().unwrap();
    for (now, text) in [(1, "- Li"), (3, "- Live in Li"), (5, "- Live in Lisbon")] {
        let mut store = open_at(dir.path(), now);
        let version = store.page().version;
        store.save(text, &version).unwrap();
    }
    let mut store = open_at(dir.path(), 6);
    assert_eq!(store.record.history.len(), 1);
    assert!(store.taken_off().is_empty());
    assert!(store.save("- Older tab", "0000").is_err());
    let undone = store.undo(None, None).unwrap();
    assert!(undone.page.lines.is_empty());
}

#[test]
fn ux_you_3_an_edit_of_the_file_itself_stands_and_can_be_undone() {
    let dir = tempfile::tempdir().unwrap();
    open_at(dir.path(), 1)
        .change(&[fact("New to code"), fact("Live in Porto")], &[], "codex")
        .unwrap();
    std::fs::write(
        dir.path().join(FILE_NAME),
        "# About you\r\n\r\nI live in Lisbon.\r\n",
    )
    .unwrap();
    let mut store = open_at(dir.path(), DAY);
    let page = store.page();
    assert_eq!(page.lines, ["I live in Lisbon."]);
    assert_eq!(page.last_change.unwrap().by, None);
    assert_eq!(store.taken_off(), ["Live in Porto", "New to code"]);
    assert_eq!(store.undo(None, None).unwrap().page.lines.len(), 2);
    // Their own first heading is their words, not the page's title.
    drop(store);
    std::fs::write(dir.path().join(FILE_NAME), "# Me\n- Potter\n").unwrap();
    assert_eq!(open_at(dir.path(), DAY).page().text, "# Me\n- Potter");
}

#[test]
fn ux_you_4_a_past_plan_drops_off_with_its_heading() {
    let dir = tempfile::tempdir().unwrap();
    let plan = AboutYouFact {
        until: Some("2027-03-31".into()),
        ..fact("Opening an online shop in March")
    };
    open_at(dir.path(), 1)
        .change(&[fact("New to code"), plan], &[], "codex")
        .unwrap();
    let on = |today| Store::open_in(dir.path(), 2, day(today)).unwrap().page();
    assert_eq!(on("2027-03-31").lines.len(), 2);
    let after = on("2027-04-01");
    assert_eq!(after.text, "## You\n\n- New to code");
    assert_eq!(after.last_change.unwrap().by.as_deref(), Some(WENLAN));
}

#[test]
fn ux_you_1_only_one_plain_sentence_in_the_persons_words_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    let unsaid = AboutYouFact {
        said: " ".into(),
        ..fact("Likes tea")
    };
    let gone = AboutYouFact {
        replaces: Some("Not there".into()),
        ..fact("Likes tea")
    };
    let long = "long ".repeat(80);
    for bad in [
        unsaid,
        gone,
        fact(""),
        fact("two\nlines"),
        fact("hidden\u{200b}mark"),
        fact(&long),
    ] {
        assert!(store.change(&[bad], &[], "codex").is_err());
    }
    // All or none.
    assert!(store
        .change(&[fact("Likes tea")], &["Not there".into()], "codex")
        .is_err());
    assert!(!dir.path().join(FILE_NAME).exists());
}

#[test]
fn ux_you_5_a_change_made_in_the_night_is_told_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store.change(&[fact("New to code")], &[], WENLAN).unwrap();
    let untold = store.page().untold;
    assert_eq!(untold[0].added, ["New to code"]);
    store.mark_told(&[untold[0].id.clone()]).unwrap();
    drop(store);
    assert!(open_at(dir.path(), 2).page().untold.is_empty());
}

#[test]
fn something_else_named_user_md_is_refused_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(FILE_NAME)).unwrap();
    assert!(Store::open_in(dir.path(), 1, day("2027-01-10")).is_err());
    assert!(dir.path().join(FILE_NAME).is_dir());
}

#[test]
fn ux_you_4_typing_while_a_tool_adds_a_line_keeps_both() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store
        .change(&[fact("New to code"), fact("Lives in Porto")], &[], "codex")
        .unwrap();
    let opened = store.page();
    store
        .change(&[fact("Speaks Portuguese")], &[], "codex")
        .unwrap();
    let mine = opened.text.replace("New to code", "Learning to code");
    store.save(&mine, &opened.version).unwrap();
    assert_eq!(
        store.page().lines,
        ["Learning to code", "Lives in Porto", "Speaks Portuguese"]
    );
    // The same line changed in both places is for the person to settle.
    let theirs = store.page();
    let mut moved = fact("Lives in Lisbon");
    moved.replaces = Some("Lives in Porto".into());
    store.change(&[moved], &[], "codex").unwrap();
    let mine = theirs.text.replace("Lives in Porto", "Lives in Braga");
    let refused = store.save(&mine, &theirs.version).unwrap_err();
    assert!(matches!(refused, WenlanError::Conflict(_)));
    assert!(store.page().lines.contains(&"Lives in Lisbon".to_owned()));
}
