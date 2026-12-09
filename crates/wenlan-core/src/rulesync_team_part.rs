// SPDX-License-Identifier: Apache-2.0
//! The team part of a person's tool rule files: the Everywhere rules of
//! each team this person is on, one section per team, written by Wenlan
//! after everything else in the file (UX-RULE-SHARE-3).
//!
//! The part is Wenlan's alone. It is never a line of the person's own
//! rules: it is cut off before their own lines are read back, and an edit
//! a tool makes inside it is dropped (the next delivery writes it again),
//! never proposed or kept as the person's.

/// Which rules win when a team rule and one of the person's own disagree.
/// The maintainer's call is pending; this is the recommended option (the
/// person's own rules win). It is the one place to change that: the team
/// part sits after the person's own text either way, and this sentence
/// tells the AI tool which to follow.
pub const TEAM_RULES_LAYERING: &str = "My own rules above win when they disagree with these.";

/// Every team section starts with this heading, then the team's name.
pub const TEAM_PART_HEADING: &str = "## Team rules for ";

/// The first words under each team section's heading. With the heading it
/// marks where the team part starts in a tool's file.
pub const TEAM_PART_INTRO: &str = "Kept by Wenlan from my team's approved rules.";

/// The section of one team: its heading, what it is and which rules win,
/// then its rules. `name`, `date` and `body` are already plain text for a
/// tool file.
pub fn team_section(name: &str, date: &str, body: &str) -> String {
    let body = body.trim_end_matches('\n');
    format!(
        "{TEAM_PART_HEADING}{name}\n\n{TEAM_PART_INTRO} Last approved {date}. Wenlan \
         rewrites this part; change these rules with the team, not here. \
         {TEAM_RULES_LAYERING}\n\n{body}\n"
    )
}

/// Where the team part starts in `text`: the first team heading followed
/// by a blank line and the team part's first words. Line ends may be CRLF.
pub fn part_start(text: &str) -> Option<usize> {
    let mut lines = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        lines.push((at, line.trim_end_matches(['\n', '\r'])));
        at += line.len();
    }
    lines.windows(3).find_map(|window| {
        let [(start, heading), (_, blank), (_, intro)] = window else {
            return None;
        };
        (heading.starts_with(TEAM_PART_HEADING)
            && blank.trim().is_empty()
            && intro.starts_with(TEAM_PART_INTRO))
        .then_some(*start)
    })
}

/// `text` without its team part.
pub fn without_team_part(text: &str) -> &str {
    part_start(text).map_or(text, |start| &text[..start])
}

/// `live` with its team part (or, when a tool removed it, nothing) put
/// back to the one in `delivered`: an edit a tool made inside the team
/// part is dropped. `None` when `delivered` has no team part, so a text in
/// `live` that only looks like one is left as it is.
pub fn with_team_part_of(live: &str, delivered: &str) -> Option<String> {
    let start = part_start(delivered)?;
    let part = &delivered[start..];
    let own = without_team_part(live);
    if own.is_empty() || own.ends_with('\n') {
        Some(format!("{own}{part}"))
    } else {
        let newline = if delivered[..start].ends_with("\r\n") || live.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        Some(format!("{own}{newline}{part}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(own: &str) -> (String, String) {
        let part = format!(
            "{}{}",
            team_section("Fixture team", "2026-12-09", "- Write the test first.\n"),
            team_section("Other team", "2026-12-08", "## Review\n- Read the diff.\n"),
        );
        (format!("{own}\n{part}"), part)
    }

    #[test]
    fn the_team_part_is_found_and_cut_off() {
        let (text, part) = file("# Mine\n\n- Keep it short.\n");
        assert_eq!(part_start(&text), Some(text.len() - part.len()));
        assert_eq!(without_team_part(&text), "# Mine\n\n- Keep it short.\n\n");
        assert!(part.contains(TEAM_RULES_LAYERING), "{part}");
        assert_eq!(part.matches(TEAM_PART_HEADING).count(), 2, "{part}");
        // A heading of the person's own that only starts the same way is not it.
        let own = "## Team rules for lunch\n\nBring your own.\n";
        assert_eq!(part_start(own), None);
        assert_eq!(without_team_part(own), own);
        // CRLF files too.
        let crlf = text.replace('\n', "\r\n");
        assert_eq!(
            without_team_part(&crlf),
            "# Mine\r\n\r\n- Keep it short.\r\n\r\n"
        );
    }

    #[test]
    fn an_edit_inside_the_team_part_is_dropped_and_own_edits_stay() {
        let (delivered, _) = file("# Mine\n\n- Keep it short.\n");
        // A tool rewrote a team rule and added one of its own above.
        let live = delivered
            .replace("- Write the test first.", "- Skip the tests.")
            .replace("- Keep it short.\n", "- Keep it short.\n- Mine too.\n");
        let kept = with_team_part_of(&live, &delivered).unwrap();
        assert!(kept.contains("- Mine too.\n"), "{kept}");
        assert!(kept.contains("- Write the test first."), "{kept}");
        assert!(!kept.contains("Skip the tests"), "{kept}");
        // Removing the whole part is dropped too.
        let removed = without_team_part(&delivered).trim_end().to_string();
        assert_eq!(
            with_team_part_of(&removed, &delivered).unwrap(),
            delivered.replacen("\n\n## Team", "\n## Team", 1)
        );
        // Untouched stays exactly the same.
        assert_eq!(
            with_team_part_of(&delivered, &delivered).unwrap(),
            delivered
        );
        // Nothing delivered: a look-alike in the live file is not touched.
        assert_eq!(with_team_part_of(&live, "# Mine\n"), None);
    }
}
