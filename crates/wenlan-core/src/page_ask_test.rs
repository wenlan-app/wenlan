// SPDX-License-Identifier: Apache-2.0
//! What the question box shows of a page change. The asks and the yes to one
//! are tested with real pages in `sentences_test.rs`.

use super::*;

fn shown(before: &str, after: &str) -> Vec<(Option<String>, Option<String>)> {
    page_changes(before, after)
        .expect("shown")
        .lines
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
}

/// The box shows sentences only: whatever else changes beside them is not
/// asked about, except sources, which the question names.
#[test]
fn a_change_the_sentences_would_not_show_is_never_beside_one_they_do() {
    let before = "Teh plan. Ship it. ✅\n\n```\na\n  b\n```\n\nEnd here.[1]\n";
    let typo = before.replace("Teh", "The");
    let changes = page_changes(before, &typo).unwrap();
    assert_eq!((changes.lines.len(), changes.sources), (1, false));
    let changes = page_changes(before, &typo.replace("[1]", "[2]")).unwrap();
    assert_eq!((changes.lines.len(), changes.sources), (1, true));
    // A changed sentence that loses its source, and Windows line ends.
    for less in ["We launch in April. Ok.", "Nothing else is left. Ok."] {
        let changes = page_changes("We launch in March.[1] Ok.", less).unwrap();
        assert_eq!((changes.lines.len(), changes.sources), (1, true), "{less}");
    }
    let windows = before.replace('\n', "\r\n");
    assert_eq!(page_changes(&windows, &typo).unwrap().lines.len(), 1);
    assert_eq!(page_changes("a.\n\nb.\n  c.\n", "a.\n\nc.\n"), None);
    for (was, is) in [
        ("✅", "❌"),
        ("\n  b", "\nb"),
        ("```\n\nEnd here.[1]\n", "\nEnd here.[1]\n```\n"),
        ("```\n\nEnd", "Added.\n```\n\nEnd"),
        ("✅\n\n```", "✅\n```"),
    ] {
        assert_eq!(page_changes(before, &typo.replace(was, is)), None, "{is}");
    }
}

#[test]
fn a_change_too_long_or_that_a_box_may_hide_is_answered_in_wenlan() {
    let asked = |title: &str, new: &str| {
        let changes = PageChanges {
            lines: vec![line(Some("One."), Some(new))],
            sources: false,
        };
        ask("mem_1", title, AiToolPageAbout::Page, changes, 1, &[new]).is_some()
    };
    assert!(asked("Plan", "Two."));
    assert!(asked("Plan", "Two < three & four; **now**."));
    for hidden in [
        "Two\u{202e}.",
        "Two <!-- three -->.",
        "Two <b>three</b>.",
        "Two&zwnj; three.",
        "See [two](https://example.com).",
    ] {
        assert!(!asked("Plan", hidden), "{hidden}");
    }
    assert!(!asked("Pl\u{200b}an", "Two."));
    assert!(!asked("Plan", &"a".repeat(MOST_ASKED_TEXT)));
}
