// SPDX-License-Identifier: Apache-2.0
use super::*;

fn amy(heading: &str, before: &str, after: &str) -> AcceptedChange {
    AcceptedChange {
        author_name: Some("Amy".into()),
        accepted_at: "2025-12-09T12:00:00Z".into(),
        changes: vec![TeamRuleGroupChange {
            heading: Some(heading.into()),
            before: before.into(),
            after: after.into(),
        }],
    }
}

/// The question shows the team's copy going and the owner's text coming,
/// and names the teammate whose accepted change the text would drop.
#[test]
fn replace_shows_the_change_and_the_accepted_change_it_drops() {
    let copy = "- Keep it short.\n- Name the owner of each step.";
    let accepted = [amy(
        "Writing",
        "- Keep it short.",
        "- Keep it short.\n- Name the owner of each step.",
    )];
    let said = replace("Writing", copy, "- Keep it shorter.", &accepted);
    assert_eq!(said.heading, "Writing");
    assert_eq!(said.text, "- Keep it shorter.");
    assert!(said.diff.contains("\n-- Keep it short.\n"), "{}", said.diff);
    assert!(
        said.diff.contains("\n-- Name the owner of each step.\n"),
        "{}",
        said.diff
    );
    assert!(
        said.diff.contains("\n+- Keep it shorter.\n"),
        "{}",
        said.diff
    );
    assert!(!said.diff.contains("No newline"), "{}", said.diff);
    assert_eq!(
        said.undoes,
        [TeamRuleUndone {
            author_name: Some("Amy".into()),
            accepted_at: "2025-12-09T12:00:00Z".into(),
        }]
    );
    // The date is the accept's own day where this computer is.
    let sentence = undone_sentence(&said.undoes[0]);
    assert!(
        sentence.starts_with("This undoes Amy's change you accepted on Dec ")
            && sentence.ends_with(", 2025."),
        "{sentence}"
    );

    // Text that keeps Amy's line drops nothing of hers.
    let kept = replace(
        "Writing",
        copy,
        "- Keep it shorter.\n- Name the owner of each step.",
        &accepted,
    );
    assert!(kept.undoes.is_empty(), "{kept:?}");
    // A line she took out, brought back, undoes her change too.
    let took_out = [amy(
        "Writing",
        "- Old line.\n- Keep it short.",
        "- Keep it short.",
    )];
    assert_eq!(
        replace(
            "Writing",
            "- Keep it short.",
            "- Old line.\n- Keep it short.",
            &took_out
        )
        .undoes
        .len(),
        1
    );
    // A change that only moved lines, still as it left the copy, is named.
    let moved = [amy("Writing", "- B\n- A", "- A\n- B")];
    assert_eq!(
        replace("Writing", "- A\n- B", "- B\n- A", &moved)
            .undoes
            .len(),
        1
    );
    // A change to another rule, or one the team's copy no longer holds,
    // is not undone.
    assert!(replace("Review", copy, "- x", &accepted).undoes.is_empty());
    assert!(replace("Writing", "- Keep it short.", "- x", &accepted)
        .undoes
        .is_empty());
}

/// No teammate recorded, or a time that cannot be read, still reads as one
/// plain line.
#[test]
fn undone_sentence_without_a_name_or_a_date() {
    let undone = TeamRuleUndone {
        author_name: None,
        accepted_at: "not a time".into(),
    };
    assert_eq!(
        undone_sentence(&undone),
        "This undoes a teammate's change you accepted earlier."
    );
}

/// Only the person's own rules the team's page has once, with other text,
/// are listed.
#[test]
fn replacing_lists_only_rules_the_team_has_with_other_text() {
    let scope = HostSharedScope {
        space: super::super::SPACE.into(),
        markdown:
            "## Writing\n- Team text.\n\n## Review\n- Same.\n\n## Twice\n- a\n## Twice\n- b\n"
                .into(),
        head: None,
        unreadable: false,
        accepted: Vec::new(),
        locked: Vec::new(),
        inactive: Vec::new(),
    };
    let personal = "## Writing\n- Mine.\n\n## Review\n- Same.\n\n## Twice\n- c\n\n## New\n- n\n";
    let listed = replacing(&scope, personal);
    assert_eq!(
        listed
            .iter()
            .map(|entry| entry.heading.as_str())
            .collect::<Vec<_>>(),
        ["Writing"]
    );
    assert_eq!(listed[0].text, "- Mine.");
}
