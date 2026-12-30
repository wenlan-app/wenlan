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
    let opened = store.page().text;
    store.save("", &opened).unwrap();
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
        let opened = store.page().text;
        store.save(text, &opened).unwrap();
    }
    let mut store = open_at(dir.path(), 6);
    assert_eq!(store.record.history.len(), 1);
    assert!(store.taken_off().is_empty());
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
    // Their own edit needs no line that tells them of it.
    assert!(page.last_change.is_none());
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
    // An app on the web never sends the person's exact words.
    let web = AboutYouFact {
        said: String::new(),
        ..fact("Likes tea")
    };
    let page = store.change_without_words(&[web], &[], "claude.ai");
    assert_eq!(page.unwrap().page.lines, ["Likes tea"]);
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
fn ux_you_4_typing_while_a_tool_writes_loses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store
        .change(&[fact("New to code"), fact("Lives in Porto")], &[], "codex")
        .unwrap();
    // Both add a line at the end of the same section, over an edited line.
    let opened = store.page().text;
    store
        .change(&[fact("Speaks Portuguese")], &[], "codex")
        .unwrap();
    let mine = opened.replace("- Lives in Porto", "- Lives in Braga\n- Likes tea");
    store.save(&mine, &opened).unwrap();
    assert_eq!(
        store.page().lines,
        [
            "New to code",
            "Lives in Braga",
            "Speaks Portuguese",
            "Likes tea"
        ]
    );
    // The answer to that save has not reached the editor yet, and the person
    // typed on: the tool's line still stays.
    let more = mine.replace("Likes tea", "Likes green tea");
    store.save(&more, &mine).unwrap();
    assert_eq!(
        store.page().lines,
        [
            "New to code",
            "Lives in Braga",
            "Speaks Portuguese",
            "Likes green tea"
        ]
    );
    // The same line changed in both places reads as the person typed it.
    let opened = store.page().text;
    let mut moved = fact("Lives in Lisbon");
    moved.replaces = Some("Lives in Braga".into());
    store.change(&[moved], &[], "codex").unwrap();
    store
        .save(&opened.replace("Braga", "Sintra"), &opened)
        .unwrap();
    assert_eq!(store.page().lines[1], "Lives in Sintra");
}

#[test]
fn ux_you_2_undo_keeps_what_came_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store.change(&[fact("New to code")], &[], "codex").unwrap();
    let first = store.change(&[fact("Lives in Porto")], &[], "codex");
    let first = first.unwrap().change.unwrap().id;
    store
        .change(&[fact("Speaks Portuguese")], &[], "cursor")
        .unwrap();
    let page = store.undo(Some(&first), None).unwrap().page;
    assert_eq!(page.lines, ["New to code", "Speaks Portuguese"]);
    // "Undo" in a chat means the tool's change, not what was typed since.
    let typed = page.text.replace("New to code", "Learning to code");
    store.save(&typed, &page.text).unwrap();
    assert_eq!(
        store.page().last_change.unwrap().added,
        ["Speaks Portuguese"]
    );
    let page = store.undo(None, Some("cursor")).unwrap().page;
    assert_eq!(page.lines, ["Learning to code"]);
}

#[test]
fn ux_you_2_undo_of_the_first_fact_keeps_the_heading_of_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    let plan = AboutYouFact {
        until: Some("2027-01-31".into()),
        ..fact("On a trip to Oslo")
    };
    store.change(&[plan], &[], "codex").unwrap();
    let mut add = |line| store.change(&[fact(line)], &[], "codex").unwrap();
    let first = add("Lives in Porto").change.unwrap().id;
    let second = add("Paints birds").change.unwrap().id;
    let page = store.undo(Some(&first), None).unwrap().page;
    let plans = "## Right now\n\n- On a trip to Oslo";
    assert_eq!(page.text, format!("## You\n\n- Paints birds\n\n{plans}"));
    let page = store.undo(Some(&second), None).unwrap().page;
    assert_eq!(page.lines, ["On a trip to Oslo"]);
}

#[test]
fn ux_you_2_undo_leaves_the_persons_own_lines_and_headings() {
    // The page before, what a tool adds, what the page says then, and after Undo.
    let cases = [
        // The person wrote the same line, or nearly the same, higher up.
        (
            "## You\n\n- Paints birds",
            &["Likes tea"][..],
            "## You\n\n- Likes tea\n- Paints birds\n- Likes tea",
            "## You\n\n- Likes tea\n- Paints birds",
        ),
        (
            "## You\n\n- Paints birds",
            &["Likes tea"],
            "## You\n\n- Likes tea?\n- Paints birds\n- Likes tea",
            "## You\n\n- Likes tea?\n- Paints birds",
        ),
        // A heading the person wrote stays, also with nothing under it.
        (
            "## You\n\n- Paints birds",
            &["Likes tea"],
            "## You\n\n- Paints birds\n## Things to ask Mum\n- Likes tea",
            "## You\n\n- Paints birds\n## Things to ask Mum",
        ),
        (
            "## You\n\n- Paints birds",
            &["Likes tea"],
            "## You\n\n- Paints birds\n## Right now\n\n- Likes tea\n\n### Travel\n- Oslo",
            "## You\n\n- Paints birds\n## Right now\n\n\n### Travel\n- Oslo",
        ),
        (
            "",
            &["Likes tea"],
            "## You\n\n- Likes tea\n\n## You",
            "## You",
        ),
        // The heading made for the first facts stays for a line since.
        (
            "",
            &["Likes tea", "Runs"],
            "## You\n\n- Runs\n- Reads",
            "## You\n\n- Reads",
        ),
        (
            "",
            &["Likes tea"],
            "Hello\n\n## You\n\n- Reads\n- Likes tea\n\n## Notes\n\n- Reads",
            "Hello\n\n## You\n\n- Reads\n\n## Notes\n\n- Reads",
        ),
        (
            "",
            &["Likes tea"],
            "## You\n\n- Likes tea\n- Runs\n\n\n## Notes\n- Reads",
            "## You\n\n- Runs\n\n\n## Notes\n- Reads",
        ),
        // Laid out by hand, the page is left as the merge has it.
        (
            "",
            &["Likes tea"],
            "## You\n- Reads\n\n- Likes tea",
            "- Reads",
        ),
        (
            "",
            &["Likes tea"],
            "## You\n\n- Likes tea\n  ## Notes\n- Reads",
            "  ## Notes\n- Reads",
        ),
    ];
    for (before, added, since, left) in cases {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open_at(dir.path(), 1);
        store.save(before, "").unwrap();
        let facts: Vec<_> = added.iter().map(|line| fact(line)).collect();
        let step = store.change(&facts, &[], "codex").unwrap();
        store.save(since, &step.page.text).unwrap();
        let page = store.undo(Some(&step.change.unwrap().id), None);
        assert_eq!(page.unwrap().page.text, left, "after {since:?}");
    }
}

#[test]
fn ux_you_2_undo_of_a_save_takes_back_every_line_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    let first = "## You\n\n- Likes tea";
    store.change(&[fact("Likes tea")], &[], "codex").unwrap();
    let saved = store.save("## You\n\n- Likes tea!\n- Runs", first);
    let saved = saved.unwrap().change.unwrap().id;
    store.change(&[fact("Reads")], &[], "codex").unwrap();
    let page = store.undo(Some(&saved), None).unwrap().page;
    assert_eq!(page.text, format!("{first}\n- Reads"));
    drop(store);

    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    let first = "## You\n- Paints birds\n## Notes\n- Reads";
    store.save(first, "").unwrap();
    drop(store);
    // Saves far apart are two changes.
    let mut store = open_at(dir.path(), 10_000);
    let trip = "## You\n- Paints birds\n\n## Right now\n\n- Trip\n## Notes\n- Reads";
    let saved = store.save(trip, first).unwrap().change.unwrap().id;
    store.change(&[fact("Runs")], &[], "codex").unwrap();
    let page = store.undo(Some(&saved), None).unwrap().page;
    let left = "## You\n- Paints birds\n- Runs\n## Notes\n- Reads";
    assert_eq!(page.text, left);
    drop(store);

    // Nothing was written since, so the page is as it was before the save.
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    let first = "## Notes\n- Reads";
    store.save(first, "").unwrap();
    drop(store);
    let mut store = open_at(dir.path(), 10_000);
    store.save("## You\n- Reads\n- Runs", first).unwrap();
    assert_eq!(store.undo(None, None).unwrap().page.text, first);
}

#[test]
fn ux_you_2_undo_takes_back_only_what_still_stands() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store.change(&[fact("New to code")], &[], "codex").unwrap();
    store.change(&[fact("Likes tea")], &[], "codex").unwrap();
    let off = store.change(&[], &["New to code".into()], "codex").unwrap();
    // The person put the line back themself: there is nothing to put back.
    let opened = store.page().text;
    let typed = format!("{opened}\n- New to code");
    store.save(&typed, &opened).unwrap();
    assert!(store.undo(Some(&off.change.unwrap().id), None).is_err());
    let page = store.undo(None, Some("codex")).unwrap().page;
    assert_eq!(page.lines, ["New to code"]);
}

#[test]
fn ux_you_2_undo_is_not_spent_on_a_plan_that_ended() {
    let dir = tempfile::tempdir().unwrap();
    let plan = AboutYouFact {
        until: Some("2027-01-10".into()),
        ..fact("At a fair in Berlin")
    };
    let mut store = open_at(dir.path(), 1);
    store.change(&[plan], &[], "codex").unwrap();
    store.change(&[fact("Likes tea")], &[], "codex").unwrap();
    drop(store);
    let mut store = Store::open_in(dir.path(), 2, day("2027-02-01")).unwrap();
    assert_eq!(store.page().lines, ["Likes tea"]);
    assert!(store
        .undo(None, Some("codex"))
        .unwrap()
        .page
        .lines
        .is_empty());
}

#[test]
fn ux_you_2_a_plan_already_over_is_refused_and_not_told_as_added() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    let until = |last: &str| AboutYouFact {
        until: Some(last.into()),
        ..fact("At a fair in Berlin")
    };
    let refused = store.change(&[until("2027-01-09")], &[], "codex").err();
    assert!(refused.unwrap().to_string().contains(refusal::OVER));
    assert!(store.page().lines.is_empty());
    store.change(&[until("2027-01-10")], &[], "codex").unwrap();
    assert_eq!(store.page().lines, ["At a fair in Berlin"]);
}

#[test]
fn ux_you_4_a_save_sent_twice_is_one_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store.save("- Potter\n- Lives in Po", "").unwrap();
    let base = store.page().text;
    store.change(&[fact("Likes tea")], &[], "codex").unwrap();
    // The person took a line off and the answer never came, so the same save
    // is sent again, after a restart too.
    store.save_once("s1", "- Potter", &base).unwrap();
    drop(store);
    let mut store = open_at(dir.path(), 2);
    store.save_once("s1", "- Potter", &base).unwrap();
    assert_eq!(store.page().lines, ["Potter", "Likes tea"]);
    store
        .save_once("s2", "- Potter in Porto", "- Potter")
        .unwrap();
    assert_eq!(store.page().lines, ["Potter in Porto", "Likes tea"]);
}

#[test]
fn ux_you_3_a_night_line_the_person_took_off_is_not_told() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store.change(&[fact("Likes tea")], &[], WENLAN).unwrap();
    let opened = store.page();
    assert_eq!(opened.untold.len(), 1);
    store.save("", &opened.text).unwrap();
    assert!(store.page().untold.is_empty());
    assert!(store.page().last_change.is_none());
}

#[test]
fn ux_you_3_a_line_stays_off_after_many_changes() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store.change(&[fact("Likes tea")], &[], "codex").unwrap();
    store.change(&[], &["Likes tea".into()], "codex").unwrap();
    for n in 0..KEPT_STEPS {
        store
            .change(&[fact(&format!("Fact {n}"))], &[], "codex")
            .unwrap();
    }
    assert_eq!(store.record.history.len(), KEPT_STEPS);
    assert_eq!(store.taken_off(), ["Likes tea"]);
    store.record.history.remove(0);
    // Its change is no longer kept, so it is not taken for an old line.
    assert!(store.written_at().iter().all(|at| *at == 1));
}

#[test]
fn c_and_c_plus_plus_are_two_facts() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store.change(&[fact("Knows C")], &[], "codex").unwrap();
    store.change(&[fact("Knows C++.")], &[], "codex").unwrap();
    assert_eq!(store.page().lines, ["Knows C", "Knows C++"]);
}

#[test]
fn a_plan_the_person_reworded_no_longer_ends() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    let plan = AboutYouFact {
        until: Some("2027-01-20".into()),
        ..fact("At a fair in Berlin")
    };
    store.change(&[plan], &[], "codex").unwrap();
    let opened = store.page().text;
    let typed = opened.replace("At a fair in Berlin", "Works in Berlin");
    store.save(&typed, &opened).unwrap();
    assert!(store.record.until.is_empty());
}

#[test]
fn a_record_that_cannot_be_read_is_refused_without_its_words() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE_NAME), "\u{feff}- Painter\r\n").unwrap();
    std::fs::write(dir.path().join(RECORD_NAME), r#"{"history": "Painter"}"#).unwrap();
    let refused = Store::open_in(dir.path(), 1, day("2027-01-10")).err();
    assert!(refused
        .unwrap()
        .to_string()
        .contains(refusal::RECORD_BROKEN));
    std::fs::remove_file(dir.path().join(RECORD_NAME)).unwrap();
    assert_eq!(open_at(dir.path(), 1).page().lines, ["Painter"]);
}
