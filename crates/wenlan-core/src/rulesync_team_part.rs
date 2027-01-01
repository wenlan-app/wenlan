// SPDX-License-Identifier: Apache-2.0
//! The team part of a person's tool rule files: the Everywhere rules of
//! each team this person is on, one section per team, written by Wenlan
//! after everything else in the file (UX-RULE-SHARE-3).
//!
//! The part is found by the exact text Wenlan last wrote, section by
//! section, never by a heading alone. Everything else in the file is the
//! person's own, also a line written after the part (it moves above it) or a
//! copy of a team heading. A part a tool changed or partly removed cannot be
//! told apart from the person's own text, so that file is refused and left
//! as it is; the part is never read back as the person's own rules.

/// Which rules win when a team rule and one of the person's own disagree,
/// in their own tool rule files: their own (UX-RULE-SHARE-3). The team part
/// sits after their own text, and this sentence tells the AI tool which to
/// follow. It is also how an older part is found, so it stays as written.
pub const TEAM_RULES_LAYERING: &str = "My own rules above win when they disagree with these.";

/// The same choice for a team's project section in a checkout (UX-SKILL-9),
/// decided 2026-12-09: a member's own line wins over every team rule the
/// team does not lock. Their own rules come first there too, but some are
/// in another file (their own tool rule file), so it names no place. Among
/// the team's own rules (the team-wide part, then each project section)
/// the later one still wins. The groups the team locked are not in these
/// sections: they are written after all of them, in a section of their own
/// that says its rules win ([`TEAM_RULES_LOCKED_WIN`], UX-RULE-SHARE-9).
pub const TEAM_RULES_LOSE_TO_OWN: &str = "My own rules win when they disagree with these. \
     When two of my team's rules disagree, follow the later one.";

/// The rules a team locked (for safety or permissions) win over the
/// person's own and over every other rule in the file (UX-RULE-SHARE-9).
/// Their section is written after every other team section, so it is read
/// last, and this sentence says it wins.
pub const TEAM_RULES_LOCKED_WIN: &str =
    "They win over my own rules above and over every other rule in this file.";

/// The same for a checkout's locked block (UX-SKILL-9): the person's own
/// rules there are partly in another file, so it names no place.
pub const TEAM_RULES_LOCKED_WIN_HERE: &str =
    "They win over my own rules and over every other rule here.";

/// Every team section starts with this heading, then the team's name.
pub const TEAM_PART_HEADING: &str = "## Team rules for ";

/// What ends the heading of a team's section of locked rules, after the
/// team's name.
pub const LOCKED_HEADING_END: &str = " (locked)";

/// The first words under each team section's heading.
pub const TEAM_PART_INTRO: &str = "Kept by Wenlan from my team's approved rules.";

/// Why a tool file whose team part was changed is left alone, and what to
/// do next.
pub const DAMAGED_TEAM_PART: &str = "The team rules Wenlan keeps at the end of this file \
     (locked ones included) were changed or partly removed, so Wenlan cannot tell them apart from your own text. Nothing \
     was written. Put the team rules back as they were, or remove all of them (each \
     \"## Team rules for\" section to its last rule), then sync again. Your own text stays \
     as it is.";

/// The section of one team: its heading, what it is and which rules win,
/// then its rules. `name`, `date` and `body` are already plain text for a
/// tool file; a heading in `body` is put below the section's own heading.
pub fn team_section(name: &str, date: &str, body: &str) -> String {
    let body = lower_headings(body.trim_end_matches('\n'));
    format!(
        "{TEAM_PART_HEADING}{name}\n\n{TEAM_PART_INTRO} Last approved {date}. Wenlan \
         rewrites this part; change these rules with the team, not here. \
         {TEAM_RULES_LAYERING}\n\n{body}\n"
    )
}

/// The section of one team's locked rules (UX-RULE-SHARE-9), written after
/// every other team section: the same heading and first words as
/// [`team_section`], so it is found, checked and taken out the same way,
/// with "(locked)" after the team's name and a sentence that says these
/// rules win.
pub fn locked_section(name: &str, date: &str, body: &str) -> String {
    let body = lower_headings(body.trim_end_matches('\n'));
    format!(
        "{TEAM_PART_HEADING}{name}{LOCKED_HEADING_END}\n\n{TEAM_PART_INTRO} Last approved {date}. \
         Wenlan rewrites this part; change these rules with the team, not here. {name} locked \
         these for safety or permissions. {TEAM_RULES_LOCKED_WIN}\n\n{body}\n"
    )
}

/// `body` with every Markdown heading outside a code block put under its
/// team's own `##` heading: a rule's `##` heading lands at `###`, deeper
/// ones one level lower (at most six), and a page title (`#`) at `###` too,
/// so none can start a section of its own. Lines inside a fenced code block
/// (a `# comment` in a shell snippet) are left as they are.
fn lower_headings(body: &str) -> String {
    let mut fence: Option<(char, usize)> = None;
    body.split('\n')
        .map(|line| {
            let marker = fence_marker(line);
            if let Some((mark, length)) = fence {
                if marker.is_some_and(|(found, count)| found == mark && count >= length) {
                    fence = None;
                }
                return line.to_owned();
            }
            if marker.is_some() {
                fence = marker;
                return line.to_owned();
            }
            let hashes = line.len() - line.trim_start_matches('#').len();
            let heading =
                (1..=6).contains(&hashes) && line[hashes..].starts_with([' ', '\t', '\r']);
            if heading {
                let lowered = (hashes + 1).clamp(3, 6);
                format!("{}{}", "#".repeat(lowered), &line[hashes..])
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The run of three or more backticks or tildes (after at most three
/// spaces) that opens or closes a fenced code block.
fn fence_marker(line: &str) -> Option<(char, usize)> {
    let rest = line.trim_start_matches(' ');
    if line.len() - rest.len() > 3 {
        return None;
    }
    let first = rest.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let count = rest.chars().take_while(|c| *c == first).count();
    (count >= 3).then_some((first, count))
}

/// Where each section of a team part Wenlan wrote starts, in `part`: its
/// heading line, a blank line and the section's first words.
fn section_starts(part: &str) -> Vec<usize> {
    let mut lines = Vec::new();
    let mut at = 0;
    for line in part.split_inclusive('\n') {
        lines.push((at, line.trim_end_matches(['\n', '\r'])));
        at += line.len();
    }
    lines
        .windows(3)
        .filter_map(|window| {
            let [(start, heading), (_, blank), (_, intro)] = window else {
                return None;
            };
            (heading.starts_with(TEAM_PART_HEADING)
                && blank.trim().is_empty()
                && intro.starts_with(TEAM_PART_INTRO))
            .then_some(*start)
        })
        .collect()
}

/// The team part at the end of `generated`, the text Wenlan itself wrote
/// after the person's own (never the person's text, which may hold a copy
/// of a team heading).
pub fn part_of_generated(generated: &str) -> Option<&str> {
    section_starts(generated)
        .first()
        .map(|start| &generated[*start..])
}

/// The sections of a team part Wenlan wrote.
fn sections(part: &str) -> Vec<&str> {
    let starts = section_starts(part);
    starts
        .iter()
        .enumerate()
        .map(|(index, start)| &part[*start..starts.get(index + 1).copied().unwrap_or(part.len())])
        .collect()
}

/// A tool file with the team part Wenlan last wrote put where Wenlan writes
/// it, or why it cannot be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placed {
    /// The file with every line of the person's own kept, those found after
    /// or between the team sections moved above them, and the team part
    /// last, as delivered. The first `own_len` bytes are the person's own
    /// text, with the blank line Wenlan writes before the team part.
    Last { text: String, own_len: usize },
    /// A tool changed, translated or removed part of the team part: what is
    /// left of it cannot be told apart from the person's own text.
    Damaged,
}

impl Placed {
    /// The person's own part of a placed file: everything before the team
    /// part.
    pub fn own(&self) -> Option<&str> {
        match self {
            Self::Last { text, own_len } => Some(&text[..*own_len]),
            Self::Damaged => None,
        }
    }
}

/// `live` with `part` (the team part Wenlan last wrote into it) found by its
/// exact text, section by section, and put last. Text before, between and
/// after the sections is the person's own and is all kept, in its order,
/// before the part. A part the file no longer holds at all is put back
/// (nothing of the person's is lost); one only partly there, or with any
/// of its heading, first words or sentence on which rules win left, is
/// [`Placed::Damaged`].
pub fn place_last(live: &str, part: &str) -> Placed {
    let crlf = live.contains("\r\n");
    let newline = if crlf { "\r\n" } else { "\n" };
    let sections = sections(part);
    // Wenlan writes its part last: search from the end, so a copy of a
    // section higher up stays the person's.
    let mut end = live.len();
    let mut found = Vec::new();
    for section in sections.iter().rev() {
        let crlf_section = section.replace("\r\n", "\n").replace('\n', "\r\n");
        let at = live[..end]
            .rfind(section)
            .map(|at| at..at + section.len())
            .or_else(|| {
                crlf.then(|| live[..end].rfind(&crlf_section))
                    .flatten()
                    .map(|at| at..at + crlf_section.len())
            });
        match at {
            Some(span) => {
                end = span.start;
                found.push(span);
            }
            None => break,
        }
    }
    found.reverse();
    let written = if found.len() == sections.len() && !sections.is_empty() {
        found
            .iter()
            .map(|span| &live[span.clone()])
            .collect::<String>()
    } else if found.is_empty() && !has_trace(live, part) {
        // The whole part is gone: every line left is the person's.
        found.clear();
        if crlf {
            part.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            part.to_owned()
        }
    } else {
        return Placed::Damaged;
    };
    let first = found.first().map_or(live.len(), |span| span.start);
    let mut own = live[..first].to_owned();
    // The blank line Wenlan writes before the team part.
    for blank in ["\r\n", "\n"] {
        if own == blank || own.ends_with(&format!("{blank}{blank}")) {
            own.truncate(own.len() - blank.len());
            break;
        }
    }
    let after: String = found
        .iter()
        .enumerate()
        .map(|(index, span)| {
            let next = found.get(index + 1).map_or(live.len(), |next| next.start);
            &live[span.end..next]
        })
        .collect();
    if !after.trim().is_empty() {
        if !own.is_empty() && !own.ends_with('\n') {
            own.push_str(newline);
        }
        own.push_str(&after);
    }
    if !own.is_empty() && !own.ends_with('\n') {
        own.push_str(newline);
    }
    own.push_str(newline);
    let own_len = own.len();
    Placed::Last {
        text: own + &written,
        own_len,
    }
}

/// `live` without `part` (the team part Wenlan last wrote into it), every
/// other line kept, for a computer whose tool sync went off
/// (UX-RULE-SHARE-9). `None` when the file holds nothing of the part, or not
/// all of it as written ([`Placed::Damaged`]).
pub fn taken_out(live: &str, part: &str) -> Option<String> {
    if !has_trace(live, part) {
        return None;
    }
    let placed = place_last(live, part);
    let own = placed.own()?;
    // The blank line before the part goes with it.
    let own = own
        .strip_suffix("\r\n")
        .or_else(|| own.strip_suffix('\n'))
        .unwrap_or(own);
    Some(own.to_owned())
}

/// Whether `text` still holds a line only a team section has: one of
/// `part`'s headings, its first words or the sentence on which rules win.
fn has_trace(text: &str, part: &str) -> bool {
    let headings: Vec<&str> = part
        .lines()
        .filter(|line| line.starts_with(TEAM_PART_HEADING))
        .collect();
    text.lines()
        .map(|line| line.trim_end_matches('\r'))
        .any(|line| {
            line.starts_with(TEAM_PART_INTRO)
                || line.contains(TEAM_RULES_LAYERING)
                || line.contains(TEAM_RULES_LOCKED_WIN)
                || headings.contains(&line)
        })
}

/// Whether `line` (without its line end) is a Markdown heading of level one
/// or two. A team section's own rules never hold one: their headings are
/// put two levels lower.
fn top_heading(line: &str) -> bool {
    let hashes = line.len() - line.trim_start_matches('#').len();
    (1..=2).contains(&hashes) && (line.len() == hashes || line[hashes..].starts_with([' ', '\t']))
}

/// The lines of `text`, each with where it starts and its text without the
/// line end.
fn lines_at(text: &str) -> Vec<(usize, &str)> {
    let mut at = 0;
    text.split_inclusive('\n')
        .map(|line| {
            let start = at;
            at += line.len();
            (start, line.trim_end_matches(['\n', '\r']))
        })
        .collect()
}

/// Whether the lines from `index` start a section Wenlan wrote, of any
/// version: a team heading, a blank line, then the first words with the
/// sentence on which rules win.
fn wenlan_section_at(lines: &[(usize, &str)], index: usize) -> bool {
    matches!(
        lines.get(index..index + 3),
        Some([(_, heading), (_, blank), (_, intro)])
            if heading.starts_with(TEAM_PART_HEADING)
                && blank.trim().is_empty()
                && intro.starts_with(TEAM_PART_INTRO)
                && (intro.contains(TEAM_RULES_LAYERING) || intro.contains(TEAM_RULES_LOCKED_WIN))
    )
}

/// `text` (a whole rule text Wenlan built, or a tool's own version of one)
/// split into the text before its team part and the team part, of any
/// version, that ends it. The part is the run of Wenlan's team sections
/// after the last other heading of level one or two; the blank line Wenlan
/// writes before it is left out of both.
pub fn split_part(text: &str) -> (&str, Option<&str>) {
    let lines = lines_at(text);
    let mut start = None;
    for (index, (_, line)) in lines.iter().enumerate() {
        if wenlan_section_at(&lines, index) {
            start.get_or_insert(index);
        } else if top_heading(line) {
            start = None;
        }
    }
    let Some(start) = start else {
        return (text, None);
    };
    let at = lines[start].0;
    let own = &text[..at];
    let own = ["\r\n", "\n"]
        .iter()
        .find_map(|blank| {
            (own == *blank).then_some("").or_else(|| {
                own.ends_with(&format!("{blank}{blank}"))
                    .then(|| &own[..own.len() - blank.len()])
            })
        })
        .unwrap_or(own);
    (own, Some(&text[at..]))
}

/// `text` with every section that is recognizably one Wenlan wrote (its team
/// heading, first words and sentence on which rules win, of any version)
/// taken out, with the blank line before it. Such a section runs to the next
/// heading of level one or two. Team text never becomes the person's own.
pub fn without_wenlan_sections(text: &str) -> String {
    let lines = lines_at(text);
    let mut kept: Vec<&str> = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if wenlan_section_at(&lines, index) {
            if kept.last().is_some_and(|line| line.trim().is_empty()) {
                kept.pop();
            }
            let first = index + 3;
            index = first;
            while index < lines.len() && !top_heading(lines[index].1) {
                index += 1;
            }
            // The blank lines before the next heading stay, in place of the
            // one taken before the section.
            while index > first && lines[index - 1].1.trim().is_empty() {
                index -= 1;
            }
            continue;
        }
        let end = lines.get(index + 1).map_or(text.len(), |next| next.0);
        kept.push(&text[lines[index].0..end]);
        index += 1;
    }
    kept.concat()
}

/// The person's own text of a tool file Wenlan did not write in this setup
/// (brought in, perhaps from another computer, or kept): `live` without the
/// team part Wenlan writes now (`part`, found by its exact text and with the
/// lines around it kept) and without any older team section. `earlier` is
/// the team part Wenlan last wrote into the file, when that is on record:
/// found by its exact text, every line outside it is the person's, also
/// one written after it. With no record, an older section runs to the next
/// heading of level one or two, and the lines after it go with it. `None`
/// when what is left of a team part cannot be told apart from the person's
/// own text, or a section with a current heading and date holds other
/// rules (the person's edit): that file is refused ([`DAMAGED_TEAM_PART`]).
pub fn own_of_brought_in(live: &str, part: Option<&str>, earlier: Option<&str>) -> Option<String> {
    let earlier = earlier.filter(|earlier| has_trace(live, earlier));
    let earlier_own = earlier.map(|earlier| place_last(live, earlier).own().map(str::to_owned));
    if let Some(None) = earlier_own {
        // The part Wenlan wrote earlier is on record but no longer there as
        // written: only the current part, found whole with nothing else of
        // the team's around it, tells the person's lines apart. Anything
        // else would drop what they edited or added, so it is refused.
        let own = place_last(live, part?).own()?.to_owned();
        return (without_wenlan_sections(&own) == own && !edited_current_section(&own, part))
            .then_some(own);
    }
    if let Some(Some(own)) = earlier_own {
        // The earlier part is found whole and left out; the current part,
        // when the file holds it, is found whole too. Any team section
        // still left (an edited or older one) cannot be told apart from
        // the person's lines after it, so the file is refused.
        let own = match part.filter(|part| has_trace(&own, part)) {
            Some(part) => place_last(&own, part).own()?.to_owned(),
            None => own,
        };
        return (without_wenlan_sections(&own) == own).then_some(own);
    }
    let Some(part) = part else {
        return Some(without_wenlan_sections(live));
    };
    if let Some(own) = place_last(live, part).own() {
        return (!edited_current_section(own, Some(part))).then(|| without_wenlan_sections(own));
    }
    if edited_current_section(live, Some(part)) {
        return None;
    }
    let cleaned = without_wenlan_sections(live);
    place_last(&cleaned, part).own().map(str::to_owned)
}

/// Whether `text` holds a section with the heading and first line (its
/// "Last approved" date) of one of `part`'s sections but other rules: the
/// person changed it, so it is not an old section to drop.
fn edited_current_section(text: &str, part: Option<&str>) -> bool {
    let Some(part) = part else {
        return false;
    };
    let current: Vec<(&str, &str, &str)> = sections(part)
        .into_iter()
        .filter_map(|section| {
            let mut lines = section.lines();
            let heading = lines.next()?;
            lines.next()?;
            Some((heading, lines.next()?, section))
        })
        .collect();
    let lines = lines_at(text);
    (0..lines.len())
        .filter(|index| wenlan_section_at(&lines, *index))
        .any(|index| {
            let mut end = index + 3;
            while end < lines.len() && !top_heading(lines[end].1) {
                end += 1;
            }
            while end > index + 3 && lines[end - 1].1.trim().is_empty() {
                end -= 1;
            }
            let stop = lines.get(end).map_or(text.len(), |next| next.0);
            let found = text[lines[index].0..stop].replace("\r\n", "\n");
            current.iter().any(|(heading, intro, section)| {
                *heading == lines[index].1
                    && *intro == lines[index + 2].1
                    && found.trim_end() != section.trim_end()
            })
        })
}

/// `text` without the team part Wenlan wrote at its end, when it ends with
/// exactly `part` (Wenlan's own text, such as what it delivered).
pub fn without_part<'a>(text: &'a str, part: &str) -> &'a str {
    text.strip_suffix(part).unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A checkout's project section and the team part of the person's own
    /// files say the same thing: the person's own rules win.
    #[test]
    fn team_rules_lose_to_the_persons_own_in_both_places() {
        let own_win = TEAM_RULES_LAYERING.replace(" above", "");
        assert!(TEAM_RULES_LOSE_TO_OWN.starts_with(&own_win));
    }

    fn part() -> String {
        format!(
            "{}{}",
            team_section("Fixture team", "2026-12-09", "- Write the test first.\n"),
            team_section("Other team", "2026-12-08", "## Review\n- Read the diff.\n"),
        )
    }

    fn file(own: &str) -> String {
        format!("{own}\n{}", part())
    }

    fn placed(live: &str) -> String {
        match place_last(live, &part()) {
            Placed::Last { text, .. } => text,
            Placed::Damaged => panic!("damaged: {live}"),
        }
    }

    /// UX-RULE-SHARE-9: with tool sync off the whole part goes, the locked
    /// section too, and every line of the person's own stays as it was.
    #[test]
    fn the_team_part_is_taken_out_whole_or_not_at_all() {
        let part = format!(
            "{}\n{}",
            part(),
            locked_section("Fixture team", "2026-12-11", "- Never push to main.\n")
        );
        for own in ["", "# Mine\n- One.\n", "- One.\n\n"] {
            let live = format!("{own}\n{part}");
            assert_eq!(taken_out(&live, &part).as_deref(), Some(own), "{live}");
            let crlf = live.replace('\n', "\r\n");
            let own = own.replace('\n', "\r\n");
            assert_eq!(taken_out(&crlf, &part), Some(own), "{crlf}");
        }
        let after = format!("- One.\n\n{part}- Added after.\n");
        assert_eq!(
            taken_out(&after, &part).as_deref(),
            Some("- One.\n- Added after.\n")
        );
        assert_eq!(taken_out("- One.\n", &part), None, "nothing to take out");
        let changed = format!("- One.\n\n{part}").replace("Never push", "Always push");
        assert_eq!(taken_out(&changed, &part), None, "changed by hand");
    }

    /// UX-RULE-SHARE-9: a team's locked rules are a section of the part
    /// like any other: found by its exact text, damaged when changed, split
    /// off a kept version and taken out of a brought-in file.
    #[test]
    fn a_locked_section_is_part_of_the_team_part() {
        let open = team_section("Acme", "2026-12-11", "## Style\n- Short.\n");
        let locked = locked_section(
            "Acme",
            "2026-12-11",
            "## Never push to main\n- Open a pull request.\n",
        );
        assert!(
            locked.starts_with("## Team rules for Acme (locked)\n\nKept by Wenlan from my team's approved rules. Last approved 2026-12-11."),
            "{locked}"
        );
        assert!(locked.contains("Acme locked these for safety or permissions. They win over my own rules above and over every other rule in this file.\n\n### Never push to main\n- Open a pull request.\n"), "{locked}");
        let part = format!("{open}{locked}");
        let own = "# Mine\n\n- Keep it short.\n";
        let delivered = format!("{own}\n{part}");
        assert_eq!(part_of_generated(&delivered), Some(part.as_str()));
        assert_eq!(
            place_last(&delivered, &part),
            Placed::Last {
                text: delivered.clone(),
                own_len: own.len() + 1
            }
        );
        // A line written after it moves above the whole part.
        assert_eq!(
            place_last(&format!("{delivered}- mine\n"), &part).own(),
            Some(format!("{own}- mine\n\n").as_str())
        );
        // Edited or deleted by hand: refused, like any team section.
        for live in [
            delivered.replace("Open a pull request", "Push when sure"),
            delivered.replace(&locked, ""),
        ] {
            assert_eq!(place_last(&live, &part), Placed::Damaged, "{live}");
        }
        assert_eq!(split_part(&delivered), (own, Some(part.as_str())));
        assert_eq!(without_wenlan_sections(&delivered), format!("{own}"));
        assert_eq!(
            own_of_brought_in(&delivered, Some(&part), None).as_deref(),
            Some(format!("{own}\n").as_str())
        );
    }

    #[test]
    fn the_team_part_is_found_by_its_exact_text() {
        let part = part();
        let delivered = file("# Mine\n\n- Keep it short.\n");
        assert!(part.contains(TEAM_RULES_LAYERING), "{part}");
        assert_eq!(part.matches(TEAM_PART_HEADING).count(), 2, "{part}");
        assert_eq!(part_of_generated(&delivered), Some(part.as_str()));
        // Untouched stays exactly the same, and so does its own text.
        let placed_file = place_last(&delivered, &part);
        assert_eq!(placed_file.own(), Some("# Mine\n\n- Keep it short.\n\n"));
        assert_eq!(placed(&delivered), delivered);
        // CRLF files too.
        let crlf = delivered.replace('\n', "\r\n");
        assert_eq!(placed(&crlf), crlf);
        // A heading of the person's own that only starts the same way is theirs.
        let own = "## Team rules for lunch\n\nBring your own.\n";
        assert_eq!(part_of_generated(own), None);
        assert_eq!(placed(&file(own)), file(own));
    }

    #[test]
    fn a_heading_inside_a_team_page_sits_below_the_team_heading() {
        let section = team_section(
            "T",
            "2026-12-09",
            "# Big\n## Team rules for X\n### Deep\n###### Six\n#tag\n- r\n",
        );
        assert!(
            section.contains("\n### Big\n### Team rules for X\n#### Deep\n###### Six\n#tag\n- r\n"),
            "{section}"
        );
        let headings = section
            .lines()
            .filter(|line| line.starts_with(TEAM_PART_HEADING));
        assert_eq!(headings.count(), 1, "{section}");
        // A shared rule's `##` heading lands one level under the section's
        // own heading, not two.
        let section = team_section("T", "2026-12-09", "## Reviews\n\n- r\n\n### Detail\n- d\n");
        assert!(
            section.ends_with("\n\n### Reviews\n\n- r\n\n#### Detail\n- d\n"),
            "{section}"
        );
        // Text with no heading is left as it is.
        assert!(team_section("T", "2026-12-09", "- r\n").ends_with("\n\n- r\n"));
        // A `# comment` inside a code block neither moves the rules' level
        // nor changes, and a page title lands beside the rules, not above.
        let fenced =
            "# Team title\n\n## Reviews\n\n```sh\n# install deps\n```\n\n### Detail\n- d\n";
        assert!(
            team_section("T", "2026-12-09", fenced).ends_with(
                "\n\n### Team title\n\n### Reviews\n\n```sh\n# install deps\n```\n\n#### Detail\n- d\n"
            ),
            "{}",
            team_section("T", "2026-12-09", fenced)
        );
    }

    #[test]
    fn the_persons_lines_around_the_team_part_stay_theirs() {
        let delivered = file("# Mine\n\n- Keep it short.\n");
        // A line after the part, and one between two teams' sections: both
        // move above the part, in their order; the part stays last and whole.
        let live = format!("{delivered}- Added after.\n").replacen(
            "## Team rules for Other team",
            "- Added between.\n## Team rules for Other team",
            1,
        );
        assert_eq!(
            placed(&live),
            file("# Mine\n\n- Keep it short.\n- Added between.\n- Added after.\n")
        );
        // A copy of a team heading and its first words above the person's
        // own lines does not take them.
        let copied = format!(
            "# Mine\n\n{TEAM_PART_HEADING}Fixture team\n\n{TEAM_PART_INTRO}\n\n- Mine under it.\n"
        );
        assert_eq!(placed(&file(&copied)), file(&copied));
        assert_eq!(
            place_last(&file(&copied), &part()).own(),
            Some(format!("{copied}\n").as_str())
        );
        // Even a copy of a whole section higher up stays the person's.
        let whole = format!(
            "# Mine\n\n{}\n- Mine below.\n",
            team_section("Fixture team", "2026-12-09", "- Write the test first.\n")
        );
        assert_eq!(placed(&file(&whole)), file(&whole));
        // The whole part removed: it is put back, the rest kept.
        assert_eq!(placed("# Mine\n\n- Keep it short.\n"), delivered);
        assert_eq!(placed("# Mine\n\n- Keep it short."), delivered);
    }

    #[test]
    fn a_changed_team_part_is_damaged_with_one_or_two_teams() {
        let one = team_section("Fixture team", "2026-12-09", "- Write the test first.\n");
        let one_file = format!("# Mine\n\n{one}");
        let two_file = file("# Mine\n");
        for (live, part) in [
            // A rule rewritten.
            (
                one_file.replace("Write the test", "Skip the test"),
                one.as_str(),
            ),
            // The first words translated.
            (
                one_file.replace(TEAM_PART_INTRO, "Von Wenlan."),
                one.as_str(),
            ),
            // Only the heading left.
            (
                format!("# Mine\n\n{TEAM_PART_HEADING}Fixture team\n"),
                one.as_str(),
            ),
        ] {
            assert_eq!(place_last(&live, part), Placed::Damaged, "{live}");
        }
        let part = part();
        for live in [
            // One team's rule rewritten, the other whole.
            two_file.replace("Read the diff", "Skip the diff"),
            // One team's section deleted, the other whole.
            two_file.replace(
                &team_section("Other team", "2026-12-08", "## Review\n- Read the diff.\n"),
                "",
            ),
            // The sentence on which rules win taken out of one.
            two_file.replacen(&format!(" {TEAM_RULES_LAYERING}"), "", 1),
        ] {
            assert_eq!(place_last(&live, &part), Placed::Damaged, "{live}");
        }
    }

    #[test]
    fn a_tool_only_version_is_split_from_its_team_part_of_any_version() {
        let own = "# Mine\n\n- Keep it short.\n";
        assert_eq!(split_part(&file(own)), (own, Some(part().as_str())));
        assert_eq!(split_part(own), (own, None));
        let old = team_section("Fixture team", "2026-11-01", "- An older rule.\n");
        assert_eq!(
            split_part(&format!("{own}\n{old}")),
            (own, Some(old.as_str()))
        );
        // A team heading of the person's own, or a later heading of theirs,
        // ends no team part.
        let after = format!("{own}\n{old}\n## Mine again\n- Last.\n");
        assert_eq!(split_part(&after), (after.as_str(), None));
        let lunch = "## Team rules for lunch\n\nBring your own.\n";
        assert_eq!(split_part(lunch), (lunch, None));
        // Wenlan writes the part alone too.
        assert_eq!(split_part(&format!("\n{old}")), ("", Some(old.as_str())));
    }

    #[test]
    fn a_brought_in_file_keeps_no_team_section_of_any_version() {
        let own = "# Mine\n\n- Keep it short.\n";
        let stale = team_section("Fixture team", "2026-11-01", "- An older rule.\n");
        let gone = team_section("Gone team", "2026-10-01", "### Old\n- Gone rule.\n");
        let current = part();
        for live in [
            format!("{own}\n{stale}"),
            format!("{own}\n{stale}\n{gone}"),
            format!("{own}\n{stale}\n{current}"),
            format!("{own}\n{current}"),
            own.to_owned(),
        ] {
            let mine = own_of_brought_in(&live, Some(&current), None).expect("not damaged");
            assert_eq!(mine, format!("{own}\n"), "{live}");
            assert_eq!(
                own_of_brought_in(&live, None, None).as_deref(),
                Some(own),
                "{live}"
            );
        }
        // The person's lines after a section and a copied heading stay.
        let live = format!(
            "{own}\n{stale}\n## Mine after\n- Kept.\n\n{TEAM_PART_HEADING}X\n\n{TEAM_PART_INTRO} By hand.\n"
        );
        let mine = own_of_brought_in(&live, None, None).unwrap();
        assert_eq!(
            mine,
            format!("{own}\n## Mine after\n- Kept.\n\n{TEAM_PART_HEADING}X\n\n{TEAM_PART_INTRO} By hand.\n")
        );
        // A part whose first words a tool translated is damaged: what is
        // left of it cannot be told apart from the person's own text.
        let damaged = format!("{own}\n{current}").replace(TEAM_PART_INTRO, "Von Wenlan.");
        assert_eq!(own_of_brought_in(&damaged, Some(&current), None), None);
    }

    #[test]
    fn a_kept_file_with_its_earlier_part_on_record_keeps_the_lines_after_it() {
        let own = "# Mine\n\n- Keep it short.\n";
        let earlier = team_section("Fixture team", "2026-11-01", "- An older rule.\n");
        let current = part();
        let live = format!("{own}\n{earlier}- my line\n");
        // With no record, the line cannot be told apart from the old section.
        assert_eq!(
            own_of_brought_in(&live, Some(&current), None).as_deref(),
            Some(format!("{own}\n").as_str())
        );
        // With the earlier part on record, it stays the person's, once.
        let mine = own_of_brought_in(&live, Some(&current), Some(&earlier)).unwrap();
        assert_eq!(mine, format!("{own}- my line\n\n"));
        // A file that no longer holds the earlier part exactly falls back.
        let other = format!("{own}\n{current}");
        assert_eq!(
            own_of_brought_in(&other, Some(&current), Some(&earlier)).as_deref(),
            Some(format!("{own}\n").as_str())
        );
    }

    #[test]
    fn an_edited_current_section_beside_the_earlier_part_on_record_is_refused() {
        let own = "# Mine\n\n- Keep it short.\n";
        let part = team_section("A", "2026-12-09", "- Read the diff.\n");
        let earlier = team_section("A", "2026-12-01", "- Write the test first.\n");
        let edited = team_section("A", "2026-12-09", "- Mine instead.\n");
        let live = format!("{own}\n{edited}\n## M\n\n{earlier}");
        assert_eq!(own_of_brought_in(&live, Some(&part), Some(&earlier)), None);
        // An older section on record while the file holds only a stale one
        // is refused too: what follows it may be the person's.
        let stale = team_section("A", "2026-11-01", "- Old rule.\n");
        let live = format!("{own}\n{stale}- my line\n");
        assert_eq!(own_of_brought_in(&live, Some(&part), Some(&earlier)), None);
        // An older section just above the current part: the line after the
        // part could be read as that section's, so the file is refused.
        let gone = team_section("B", "2026-11-20", "- Gone rule.\n");
        for live in [
            format!("{own}\n{stale}\n{part}- my line\n\n{earlier}"),
            format!("{own}\n{earlier}\n{gone}\n{part}- my line\n"),
        ] {
            assert_eq!(
                own_of_brought_in(&live, Some(&part), Some(&earlier)),
                None,
                "{live}"
            );
        }
        // The team stopped sharing: a team section left beside the earlier
        // part is never taken as the person's.
        let live = format!("{own}\n{part}\n{earlier}");
        assert_eq!(own_of_brought_in(&live, None, Some(&earlier)), None);
        // Both parts exact, with the person's line after the current one:
        // that line is theirs, not an edit of the team's section.
        for live in [
            format!("{own}\n{part}- my line\n\n{earlier}"),
            format!("{own}\n{earlier}\n{part}- my line\n"),
        ] {
            let kept = own_of_brought_in(&live, Some(&part), Some(&earlier)).expect(&live);
            assert!(
                kept.contains("- my line") && kept.contains("- Keep it short."),
                "{kept}"
            );
            assert!(
                !kept.contains("Read the diff") && !kept.contains("Write the test"),
                "{kept}"
            );
        }
    }

    #[test]
    fn a_current_section_with_a_changed_body_is_the_persons_edit_and_refused() {
        let own = "# Mine\n\n- Keep it short.\n";
        let current = part();
        // Same heading and date as a current section, another rule: refused.
        let edited = format!("{own}\n{current}").replace("Read the diff", "Skip the diff");
        assert_eq!(own_of_brought_in(&edited, Some(&current), None), None);
        // Also above an exact current part.
        let copy = team_section("Fixture team", "2026-12-09", "- Mine instead.\n");
        let above = format!("{own}\n{copy}\n## Mine again\n\n{current}");
        assert_eq!(own_of_brought_in(&above, Some(&current), None), None);
        // An older date with another body is an old section, dropped.
        let stale = team_section("Fixture team", "2026-11-01", "- Mine instead.\n");
        assert_eq!(
            own_of_brought_in(&format!("{own}\n{stale}"), Some(&current), None).as_deref(),
            Some(format!("{own}\n").as_str())
        );
    }
}
