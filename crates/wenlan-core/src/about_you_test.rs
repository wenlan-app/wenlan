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
    assert_eq!(store.ask_to_tell().unwrap().untold, untold);
    store.change(&[fact("Lives in Lyon")], &[], WENLAN).unwrap();
    // One a chat, the oldest first; only the one reported is told.
    assert_eq!(store.ask_to_tell().unwrap().untold, untold);
    let left = store.mark_told(&[&untold[0].id]).unwrap().untold;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].added, ["Lives in Lyon"]);
    assert_eq!(store.ask_to_tell().unwrap().untold, left);
}

#[test]
fn ux_you_3_a_line_taken_off_before_a_chat_is_not_told() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store
        .change(&[fact("Lives in Porto")], &[], "codex")
        .unwrap();
    let night = [fact("Lives in Lyon"), fact("New to code")];
    let off = ["Lives in Porto".to_owned()];
    store.change(&night, &off, WENLAN).unwrap();
    let text = store.page().text;
    store
        .save(
            &text
                .replace("- Lives in Lyon\n", "")
                .replace("to code", "to Code!"),
            &text,
        )
        .unwrap();
    let page = store.ask_to_tell().unwrap();
    // The other is told in the page's own words, and not as if it stood in
    // the replaced one's place.
    for change in page.untold.iter().chain(&page.last_change) {
        assert_eq!(change.added, ["New to Code!"]);
        assert!(change.removed.is_empty());
    }
    assert!(page.start_text.contains("now says “New to Code!”."));
}

#[test]
fn ux_you_3_a_line_much_like_the_new_one_is_not_told_in_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    let night = [fact("Writes as alex_smith")];
    store.change(&night, &[], WENLAN).unwrap();
    let text = store.page().text;
    let line = "- Writes as alex_smith";
    let both = text.replace(line, &format!("- Writes as alex.smith\n{line}"));
    store.save(&both, &text).unwrap();
    let page = store.page();
    assert_eq!(page.lines.len(), 2, "{}", page.text);
    assert_eq!(page.untold[0].added, ["Writes as alex_smith"]);
}

#[test]
fn ux_you_3_a_change_no_chat_passed_on_is_asked_for_in_three_chats() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store.change(&[fact("New to code")], &[], WENLAN).unwrap();
    drop(store);
    // Two reads as one chat starts count once, and the next change waits.
    for (at, asked) in [
        (100, "New to code"),
        (200, "New to code"),
        (900, "New to code"),
        (1800, "New to code"),
        (2700, "Lives in Lyon"),
    ] {
        let mut store = open_at(dir.path(), at);
        if at == 900 {
            store.change(&[fact("Lives in Lyon")], &[], WENLAN).unwrap();
        }
        let page = store.ask_to_tell().unwrap();
        assert_eq!(page.untold[0].added, [asked], "{at}");
        assert!(page.start_text.contains(&format!("now says “{asked}”")));
    }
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
fn ux_you_2_a_plan_undo_brings_back_still_ends() {
    let plan = AboutYouFact {
        until: Some("2027-01-10".into()),
        ..fact("At a fair in Berlin")
    };
    let instead = AboutYouFact {
        replaces: Some("At a fair in Berlin".into()),
        ..fact("Likes tea")
    };
    // Taken off, replaced by a fact, reworded, and typed on before it went.
    for how in 0..4 {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open_at(dir.path(), 1);
        store
            .change(std::slice::from_ref(&plan), &[], "codex")
            .unwrap();
        let page = store.page().text;
        match how {
            0 => store.change(&[], &["At a fair in Berlin".into()], "codex"),
            1 => store.change(std::slice::from_ref(&instead), &[], "codex"),
            2 => store.save(&page.replace("a fair", "two fairs"), &page),
            _ => store.save(&format!("{page}\n- Likes tea"), &page),
        }
        .unwrap();
        if how == 3 {
            // Taken off by a second save soon after, kept as one change.
            let page = store.page().text;
            store.save("", &page).unwrap();
        }
        let back = store.undo(None, None).unwrap().page;
        assert_eq!(back.lines, ["At a fair in Berlin"], "{how}");
        drop(store);
        let store = Store::open_in(dir.path(), 2, day("2027-01-10")).unwrap();
        assert_eq!(store.page().lines, ["At a fair in Berlin"], "{how}");
        drop(store);
        let store = Store::open_in(dir.path(), 3, day("2027-01-11")).unwrap();
        assert!(store.page().lines.is_empty(), "{how}");
    }
}

#[test]
fn ux_you_2_undo_gives_a_plan_the_last_day_it_had_when_it_went() {
    let until = |last: &str| AboutYouFact {
        until: Some(last.into()),
        ..fact("At a fair in Berlin")
    };
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store.change(&[until("2027-01-10")], &[], "codex").unwrap();
    // A longer plan, told between two saves that count as one change.
    let page = store.page().text;
    store.save(&format!("{page}\n- Likes tea"), &page).unwrap();
    store.change(&[until("2027-01-31")], &[], "codex").unwrap();
    store.save("- Likes tea", &store.page().text).unwrap();
    store.undo(None, None).unwrap();
    drop(store);
    let store = Store::open_in(dir.path(), 2, day("2027-01-31")).unwrap();
    assert_eq!(store.page().lines, ["At a fair in Berlin"]);
    drop(store);
    let store = Store::open_in(dir.path(), 3, day("2027-02-01")).unwrap();
    assert!(store.page().lines.is_empty());
}

#[test]
fn ux_you_2_a_fact_undo_brings_back_gets_no_last_day() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store
        .change(&[fact("Works in Berlin")], &[], "codex")
        .unwrap();
    // One change that gives the fact a last day and then replaces it.
    let soon = AboutYouFact {
        until: Some("2027-01-31".into()),
        ..fact("Works in Berlin")
    };
    let instead = AboutYouFact {
        replaces: Some("Works in Berlin".into()),
        ..fact("Works in Paris")
    };
    store.change(&[soon, instead], &[], "codex").unwrap();
    // Nothing on disk says otherwise, wherever the write stopped.
    assert!(store
        .record
        .history
        .iter()
        .all(|step| step.until.is_empty()));
    store.undo(None, None).unwrap();
    drop(store);
    let store = Store::open_in(dir.path(), 2, day("2027-02-01")).unwrap();
    assert_eq!(store.page().lines, ["Works in Berlin"]);
}

#[test]
fn ux_you_2_a_fact_that_was_a_plan_once_stays() {
    let plan = AboutYouFact {
        until: Some("2027-01-10".into()),
        said_again: true,
        ..fact("Works in Berlin")
    };
    let gone = ["Works in Berlin".to_owned()];
    // The person types a plan back as a fact.
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store
        .change(std::slice::from_ref(&plan), &[], "codex")
        .unwrap();
    store.change(&[], &gone, "codex").unwrap();
    store.save("## You\n\n- Works in Berlin", "").unwrap();
    drop(store);
    let store = Store::open_in(dir.path(), 2, day("2027-01-11")).unwrap();
    assert_eq!(store.page().lines, gone);
    drop(store);

    // A fact is taken off, added as a plan, and both are taken back.
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store.change(&[fact(&gone[0])], &[], "codex").unwrap();
    store.change(&[], &gone, "codex").unwrap();
    store.change(&[plan], &[], "codex").unwrap();
    store.undo(None, None).unwrap();
    store.undo(None, None).unwrap();
    drop(store);
    let store = Store::open_in(dir.path(), 2, day("2027-01-11")).unwrap();
    assert_eq!(store.page().lines, gone);
}

#[test]
fn ux_you_2_a_fact_typed_back_loses_the_last_day_it_had() {
    let soon = AboutYouFact {
        until: Some("2027-01-10".into()),
        ..fact("Works in Berlin")
    };
    let both = "## You\n\n- Works in Berlin\n- Likes tea";
    // Taken off, typed back and taken off again, all as one change.
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store
        .change(&[fact("Works in Berlin")], &[], "codex")
        .unwrap();
    store.save(both, &store.page().text).unwrap();
    store
        .change(std::slice::from_ref(&soon), &[], "codex")
        .unwrap();
    for text in ["- Likes tea", both, "- Likes tea"] {
        store.save(text, &store.page().text).unwrap();
    }
    store.undo(None, None).unwrap();
    drop(store);
    let store = Store::open_in(dir.path(), 2, day("2027-01-11")).unwrap();
    assert_eq!(store.page().lines, ["Works in Berlin"]);
    drop(store);

    // Typing that ends where it began leaves the change before it alone.
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_at(dir.path(), 1);
    store
        .change(&[fact("Works in Berlin")], &[], "codex")
        .unwrap();
    let off = store
        .change(&[], &["Works in Berlin".into()], "codex")
        .unwrap();
    store.save("## You\n\n- Works in Berlin", "").unwrap();
    let again = AboutYouFact {
        said_again: true,
        ..soon
    };
    store.change(&[again], &[], "codex").unwrap();
    store.save("", &store.page().text).unwrap();
    store.undo(Some(&off.change.unwrap().id), None).unwrap();
    drop(store);
    let store = Store::open_in(dir.path(), 2, day("2027-01-11")).unwrap();
    assert_eq!(store.page().lines, ["Works in Berlin"]);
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
    drop(store);
    let store = Store::open_in(dir.path(), 2, day("2027-01-21")).unwrap();
    assert_eq!(store.page().lines, ["Works in Berlin"]);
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
