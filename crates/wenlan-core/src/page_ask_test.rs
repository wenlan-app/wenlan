// SPDX-License-Identifier: Apache-2.0
//! What the question box shows of a page change. The asks and the yes to one
//! are tested with real pages in `sentences_test.rs`.

use super::*;

fn shown(before: &str, after: &str) -> Vec<(Option<String>, Option<String>)> {
    page_changes(before, after)
        .expect("shown")
        .into_iter()
        .map(|c| (c.now, c.new))
        .collect()
}

#[test]
fn a_change_is_shown_sentence_by_sentence_without_source_numbers() {
    let some = |text: &str| Some(text.to_string());
    let before =
        "# Launch\n\nWe launch in March.[1] The price is $12 a month.\n\n- Anna writes it.\n";
    assert_eq!(
        shown(
            before,
            "# Launch\n\nWe launch on April 14.[2] The price is $12 a month. No free plan.\n"
        ),
        [
            (some("We launch in March."), some("We launch on April 14.")),
            (some("- Anna writes it."), some("No free plan.")),
        ]
    );
    // Only a source number moved: nothing a person could judge.
    assert!(shown(before, &before.replace("[1]", "[2]")).is_empty());
    // A line of signs only is in no sentence, so the box would hide it.
    assert_eq!(
        page_changes("One.\n\n```\ntwo\n```\n", "One.\n\ntwo\n"),
        None
    );
}

#[test]
fn a_change_too_long_or_that_a_box_may_hide_is_answered_in_wenlan() {
    let asked = |title: &str, new: &str| {
        let changes = vec![line(Some("One."), Some(new))];
        ask("mem_1", title, AiToolPageAbout::Page, changes, 1, &[new]).is_some()
    };
    assert!(asked("Plan", "Two."));
    assert!(asked("Plan", "Two < three, **now**."));
    for hidden in [
        "Two\u{202e}.",
        "Two <!-- three -->.",
        "Two <b>three</b>.",
        "See [two](https://example.com).",
    ] {
        assert!(!asked("Plan", hidden), "{hidden}");
    }
    assert!(!asked("Pl\u{200b}an", "Two."));
    assert!(!asked("Plan", &"a".repeat(MOST_ASKED_TEXT)));
}
